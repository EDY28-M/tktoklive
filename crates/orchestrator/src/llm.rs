//! Streaming LLM turns for the live show (OpenCode Go / any OpenAI-compatible chat API, Anthropic Messages API,
//! or a local Ollama model) and the
//! sentence chunker that feeds them into TTS as soon as each sentence is complete.
//!
//! Requests go through the system `curl` (like Deepgram) with its configuration piped on stdin,
//! so API keys and prompts never appear in the process list.

use serde::Serialize;
use std::env;
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc;

const ANTHROPIC_URL: &str = "https://api.anthropic.com/v1/messages";
const ANTHROPIC_VERSION: &str = "2026-10-21";
const DEFAULT_ANTHROPIC_MODEL: &str = "claude-opus-5-5";
const DEFAULT_OPENCODE_URL: &str = "https://opencode.ai/inference/go/openai/v1";
const DEFAULT_OPENCODE_MODEL: &str = "deepseek-v4.1-flash";
const DEFAULT_OLLAMA_URL: &str = "http://127.0.0.1:11434";
const DEFAULT_OLLAMA_MODEL: &str = "qwen2.5:7b";
/// Ollama context: ~5.5k tokens of system prompt plus the rolling chat memory.
const OLLAMA_NUM_CTX: u32 = 8192;

#[derive(Debug, Clone)]
pub enum LlmBackend {
    /// OpenAI-compatible `/chat/completions` (OpenCode Go by default).
    OpenAiCompatible { base_url: String, api_key: String, model: String, session: String },
    Anthropic { api_key: String, model: String },
    Ollama { base_url: String, model: String },
}

impl LlmBackend {
    /// `LLM_PROVIDER=opencode|anthropic|ollama|rules`. A provider whose key is missing falls back to the local Ollama
    /// model; unset picks the first configured of OpenCode, Anthropic, Ollama. `rules` keeps the scripted answers.
    pub fn from_env() -> Option<Self> {
        let var = |k: &str| env::var(k).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
        let provider = var("LLM_PROVIDER").unwrap_or_default().to_ascii_lowercase();
        let opencode = || {
            var("OPENCODE_API_KEY").map(|api_key| LlmBackend::OpenAiCompatible {
                base_url: var("OPENCODE_BASE_URL").unwrap_or_else(|| DEFAULT_OPENCODE_URL.into()),
                api_key,
                model: var("OPENCODE_MODEL").unwrap_or_else(|| DEFAULT_OPENCODE_MODEL.into()),
                // OpenCode Go asks for one stable session header per conversation: one per live session here
                session: format!("valentina-live-{}-{}", std::process::id(), chrono_like_now()),
            })
        };
        let anthropic = || {
            var("ANTHROPIC_API_KEY").map(|api_key| LlmBackend::Anthropic {
                api_key,
                model: var("LLM_MODEL").unwrap_or_else(|| DEFAULT_ANTHROPIC_MODEL.into()),
            })
        };
        let ollama = || LlmBackend::Ollama {
            base_url: var("OLLAMA_URL").unwrap_or_else(|| DEFAULT_OLLAMA_URL.into()),
            model: var("OLLAMA_MODEL").unwrap_or_else(|| DEFAULT_OLLAMA_MODEL.into()),
        };
        match provider.as_str() {
            "rules" | "none" => None,
            "ollama" => Some(ollama()),
            "opencode" => Some(opencode().unwrap_or_else(ollama)),
            "anthropic" => Some(anthropic().unwrap_or_else(ollama)),
            _ => Some(opencode().or_else(anthropic).unwrap_or_else(ollama)),
        }
    }

    pub fn label(&self) -> String {
        match self {
            LlmBackend::OpenAiCompatible { model, base_url, .. } if base_url.contains("opencode.ai") => format!("opencode/{model}"),
            LlmBackend::OpenAiCompatible { model, .. } => format!("openai-compatible/{model}"),
            LlmBackend::Anthropic { model, .. } => format!("anthropic/{model}"),
            LlmBackend::Ollama { model, .. } => format!("ollama/{model}"),
        }
    }
}

/// Seconds since the Unix epoch (enough to make the session id unique per run).
fn chrono_like_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[derive(Debug, Clone, Serialize)]
pub struct ChatTurn {
    pub role: &'static str, // "user" | "assistant"
    pub content: String,
}

/// Quotes a value for a curl config file (`--config -`).
fn curl_quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Spawns `curl` for a streaming POST; the returned child has stdout piped and is killed when dropped.
/// `error_body`: on HTTP errors keep the body on stdout (JSON APIs); off for binary audio, so error JSON never reaches the PCM stream.
pub async fn spawn_curl_post(
    url: &str,
    headers: &[String],
    body: &str,
    error_body: bool,
) -> Result<tokio::process::Child, String> {
    let mut config = format!("url = {}\nrequest = \"POST\"\n", curl_quote(url));
    for h in headers {
        config.push_str(&format!("header = {}\n", curl_quote(h)));
    }
    config.push_str(&format!("data-binary = {}\n", curl_quote(body)));
    let mut child = Command::new("curl")
        .args(["-sS", "--no-buffer", if error_body { "--fail-with-body" } else { "--fail" }, "--config", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("failed to spawn curl: {e}"))?;
    let mut stdin = child.stdin.take().ok_or("curl stdin unavailable")?;
    stdin.write_all(config.as_bytes()).await.map_err(|e| format!("curl config write failed: {e}"))?;
    drop(stdin);
    Ok(child)
}

fn request(backend: &LlmBackend, system: &str, history: &[ChatTurn], max_new_tokens: u32) -> (String, Vec<String>, String) {
    match backend {
        LlmBackend::OpenAiCompatible { base_url, api_key, model, session } => {
            let mut messages = vec![serde_json::json!({ "role": "system", "content": system })];
            messages.extend(history.iter().map(|t| serde_json::json!({ "role": t.role, "content": t.content })));
            let body = serde_json::json!({
                "model": model,
                "stream": true,
                "messages": messages,
                // reasoning tokens count against max_tokens; low effort keeps the first sentence fast
                "reasoning_effort": "low",
                "max_tokens": 1200 + max_new_tokens,
                "temperature": 0.95, // varied stories; facts are pinned by the system prompt
            });
            (
                format!("{}/chat/completions", base_url.trim_end_matches('/')),
                vec![
                    format!("Authorization: Bearer {api_key}"),
                    "Content-Type: application/json".to_string(),
                    format!("x-opencode-session: {session}"),
                    "User-Agent: valentina-orchestrator/0.1".to_string(),
                ],
                body.to_string(),
            )
        }
        LlmBackend::Anthropic { api_key, model } => {
            let mut body = serde_json::json!({
                "model": model,
                "max_tokens": 2048,
                "stream": true,
                // live chat: answer fast; thinking stays adaptive (it cannot be disabled on current models)
                "output_config": { "effort": "low" },
                "system": [{ "type": "text", "text": system, "cache_control": { "type": "ephemeral" } }],
                "messages": history,
            });
            let mut headers = vec![
                format!("x-api-key: {api_key}"),
                format!("anthropic-version: {ANTHROPIC_VERSION}"),
                "content-type: application/json".to_string(),
            ];
            // server-side refusal fallback (not offered on Haiku models)
            if !model.contains("haiku") {
                body["fallbacks"] = serde_json::json!("default");
                headers.push("anthropic-beta: server-side-fallback-2026-07-01".to_string());
            }
            (ANTHROPIC_URL.to_string(), headers, body.to_string())
        }
        LlmBackend::Ollama { base_url, model } => {
            let mut messages = vec![serde_json::json!({ "role": "system", "content": system })];
            messages.extend(history.iter().map(|t| serde_json::json!({ "role": t.role, "content": t.content })));
            let body = serde_json::json!({
                "model": model,
                "stream": true,
                "keep_alive": "3h",
                "options": { "num_ctx": OLLAMA_NUM_CTX, "num_predict": max_new_tokens, "temperature": 0.5 },
                "messages": messages,
            });
            (
                format!("{}/api/chat", base_url.trim_end_matches('/')),
                vec!["content-type: application/json".to_string()],
                body.to_string(),
            )
        }
    }
}

/// Streams the reply text deltas into `tx`. Returns an error for transport/API failures and refusals.
pub async fn stream_reply(
    backend: &LlmBackend,
    system: &str,
    history: &[ChatTurn],
    tx: mpsc::UnboundedSender<String>,
) -> Result<(), String> {
    let (url, headers, body) = request(backend, system, history, 220);
    let mut child = spawn_curl_post(&url, &headers, &body, true).await?;
    let stdout = child.stdout.take().ok_or("curl stdout unavailable")?;
    let mut lines = BufReader::new(stdout).lines();
    let mut unparsed = String::new();
    let mut api_error: Option<String> = None;

    while let Some(line) = lines.next_line().await.map_err(|e| format!("LLM stream read failed: {e}"))? {
        let line = line.trim();
        if line.is_empty() || line.starts_with("event:") || line.starts_with(':') || line == "data: [DONE]" {
            continue;
        }
        let json = line.strip_prefix("data:").map(str::trim).unwrap_or(line);
        let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else {
            if unparsed.len() < 2000 {
                unparsed.push_str(line);
            }
            continue;
        };
        let delta = match backend {
            LlmBackend::OpenAiCompatible { .. } => {
                if let Some(err) = v["error"]["message"].as_str().or(v["error"].as_str()) {
                    api_error = Some(err.to_string());
                }
                // `reasoning_content` deltas are the model thinking: never spoken
                v["choices"][0]["delta"]["content"].as_str()
            }
            LlmBackend::Ollama { .. } => {
                if let Some(err) = v["error"].as_str() {
                    api_error = Some(err.to_string());
                }
                v["message"]["content"].as_str()
            }
            LlmBackend::Anthropic { .. } => match v["type"].as_str() {
                Some("content_block_delta") if v["delta"]["type"] == "text_delta" => v["delta"]["text"].as_str(),
                Some("message_delta") if v["delta"]["stop_reason"] == "refusal" => {
                    api_error = Some("refusal".into());
                    None
                }
                Some("error") => {
                    api_error = Some(v["error"]["message"].as_str().unwrap_or("unknown API error").to_string());
                    None
                }
                _ => None,
            },
        };
        if let Some(text) = delta.filter(|t| !t.is_empty()) {
            if tx.send(text.to_string()).is_err() {
                return Ok(()); // the turn was superseded; dropping `child` kills curl
            }
        }
    }

    let output = child.wait_with_output().await.map_err(|e| format!("curl wait failed: {e}"))?;
    if let Some(err) = api_error {
        return Err(err);
    }
    if !output.status.success() {
        return Err(format!(
            "LLM HTTP error: {} {}",
            String::from_utf8_lossy(&output.stderr).trim(),
            unparsed.trim()
        ));
    }
    Ok(())
}

/// Loads the model and its system-prompt KV cache before the first viewer comment (a cold local model takes ~1 min).
pub async fn warm_up(backend: &LlmBackend, system: &str) -> Result<(), String> {
    let LlmBackend::Ollama { .. } = backend else {
        return Ok(()); // hosted models need no warm-up; the prompt cache fills on the first real request
    };
    let history = [ChatTurn { role: "user", content: "Hola".into() }];
    let (url, headers, body) = request(backend, system, &history, 1);
    let child = spawn_curl_post(&url, &headers, &body, true).await?;
    let output = child.wait_with_output().await.map_err(|e| format!("curl wait failed: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!("{} {}", String::from_utf8_lossy(&output.stderr).trim(), String::from_utf8_lossy(&output.stdout).trim()))
    }
}

/// Splits the leading mood tag (`[alegre] ...`) off a streamed reply. Text before the decision is held back.
#[derive(Default)]
pub struct MoodTag {
    held: String,
    decided: bool,
    pub mood: Option<String>,
}

impl MoodTag {
    /// Returns the text to pass on (empty while the tag is still undecided).
    pub fn push(&mut self, delta: &str) -> String {
        if self.decided {
            return delta.to_string();
        }
        self.held.push_str(delta);
        let trimmed = self.held.trim_start();
        if trimmed.is_empty() {
            return String::new();
        }
        if !trimmed.starts_with('[') {
            self.decided = true;
            return std::mem::take(&mut self.held);
        }
        if let Some(end) = trimmed.find(']') {
            let tag = trimmed[1..end].trim().to_lowercase();
            let rest = trimmed[end + 1..].to_string();
            self.decided = true;
            self.held.clear();
            if !tag.is_empty() && tag.chars().all(|c| c.is_alphabetic() || c == ' ' || c == 'á' || c == 'é') {
                self.mood = Some(tag.replace('á', "a").replace('é', "e"));
            }
            return rest;
        }
        if trimmed.chars().count() > 24 {
            self.decided = true; // not a tag after all
            return std::mem::take(&mut self.held);
        }
        String::new()
    }

    /// Flushes held text at the end of the stream.
    pub fn finish(&mut self) -> String {
        self.decided = true;
        std::mem::take(&mut self.held)
    }
}

/// Spoken form of phone numbers: TTS would read "973601133" as a nine-digit amount.
/// Any run of 9 digits (optionally grouped by spaces) is read digit by digit in groups of three.
pub fn for_voice(text: &str) -> String {
    const DIGITS: [&str; 10] = ["cero", "uno", "dos", "tres", "cuatro", "cinco", "seis", "siete", "ocho", "nueve"];
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len() + 32);
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_digit() && (i == 0 || !chars[i - 1].is_ascii_digit()) {
            // collect digits allowing single spaces between groups
            let (mut j, mut digits) = (i, Vec::new());
            while j < chars.len() {
                if chars[j].is_ascii_digit() {
                    digits.push(chars[j]);
                    j += 1;
                } else if chars[j] == ' ' && j + 1 < chars.len() && chars[j + 1].is_ascii_digit() && digits.len() < 9 {
                    j += 1;
                } else {
                    break;
                }
            }
            if digits.len() == 9 {
                let words: Vec<String> = digits
                    .chunks(3)
                    .map(|g| g.iter().map(|d| DIGITS[d.to_digit(10).unwrap() as usize]).collect::<Vec<_>>().join(" "))
                    .collect();
                out.push_str(&words.join(", "));
                i = j;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// True for text in a script the Spanish voice cannot read (small local models sometimes drift into Chinese).
pub fn is_foreign_script(text: &str) -> bool {
    text.chars().any(|c| {
        matches!(c as u32,
            0x0400..=0x052F      // Cyrillic
            | 0x0590..=0x06FF    // Hebrew, Arabic
            | 0x0E00..=0x0E7F    // Thai
            | 0x3040..=0x30FF    // Hiragana, Katakana
            | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF // CJK
            | 0xAC00..=0xD7AF    // Hangul
            | 0xFF00..=0xFFEF)   // full-width forms
    })
}

/// "S/ 99", "S/.99" -> "99 soles" (the voice would otherwise read the currency symbol letter by letter).
fn spell_soles(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find("S/") {
        out.push_str(&rest[..pos]);
        let after = rest[pos + 2..].trim_start_matches('.').trim_start();
        let amount_len = after
            .char_indices()
            .take_while(|&(_, c)| c.is_ascii_digit() || c == ',' || c == '.')
            .map(|(i, c)| i + c.len_utf8())
            .last()
            .unwrap_or(0);
        let amount = after[..amount_len].trim_end_matches(['.', ',']);
        if amount.is_empty() {
            out.push_str("soles");
            rest = &rest[pos + 2..];
        } else {
            out.push_str(amount);
            out.push_str(" soles");
            rest = &after[amount.len()..];
        }
    }
    out.push_str(rest);
    out
}

/// Removes what a TTS voice should not read (markdown, emojis, stray symbols) and collapses whitespace.
pub fn speakable(text: &str) -> String {
    let mut text = spell_soles(text);
    // drop any bracketed stage tag the model repeats mid-answer ("[alegre]")
    while let (Some(a), Some(b)) = (text.find('['), text.find(']')) {
        if b < a || b - a > 24 {
            break;
        }
        text.replace_range(a..=b, "");
    }
    let cleaned: String = text
        .chars()
        .filter(|&c| {
            !matches!(c, '*' | '#' | '`' | '_' | '~' | '|' | '<' | '>' | '[' | ']' | '{' | '}')
                && !matches!(c as u32, 0x1F000..=0x1FAFF | 0x2600..=0x27BF | 0xFE0F | 0x200D)
        })
        .collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Cuts streamed text into speakable sentences. The first piece may end at a comma so the voice starts sooner.
#[derive(Default)]
pub struct SentenceChunker {
    buf: String,
    emitted_any: bool,
}

impl SentenceChunker {
    const FIRST_PIECE_MIN_CHARS: usize = 28;
    const FIRST_PIECE_COMMA_AFTER: usize = 60;

    pub fn push(&mut self, delta: &str) -> Vec<String> {
        self.buf.push_str(delta);
        let mut out = Vec::new();
        loop {
            let chars: Vec<(usize, char)> = self.buf.char_indices().collect();
            let mut cut = None;
            for (i, &(pos, c)) in chars.iter().enumerate() {
                let next_is_space = chars.get(i + 1).is_some_and(|&(_, n)| n.is_whitespace());
                if matches!(c, '.' | '!' | '?' | '…' | ';' | ':') && next_is_space {
                    cut = Some(pos + c.len_utf8());
                    break;
                }
            }
            if cut.is_none() && !self.emitted_any && chars.len() >= Self::FIRST_PIECE_COMMA_AFTER {
                cut = self.buf.match_indices(", ").map(|(p, _)| p + 1).filter(|&p| p >= Self::FIRST_PIECE_MIN_CHARS).last();
            }
            let Some(at) = cut else { break };
            let piece = speakable(&self.buf[..at]);
            self.buf = self.buf[at..].to_string();
            if !piece.is_empty() {
                self.emitted_any = true;
                out.push(piece);
            }
        }
        out
    }

    pub fn finish(&mut self) -> Option<String> {
        let piece = speakable(&std::mem::take(&mut self.buf));
        (!piece.is_empty()).then_some(piece)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunks_sentences_and_cuts_a_long_first_clause_at_a_comma() {
        let mut c = SentenceChunker::default();
        let mut got = Vec::new();
        for d in ["Hola Ana, ", "qué gusto ", "verte por aquí", " en el live, cuéntame tu rubro", " por favor. Te ", "**muestro** el POS 😊! Y", " listo"] {
            got.extend(c.push(d));
        }
        got.extend(c.finish());
        assert_eq!(got, vec![
            "Hola Ana, qué gusto verte por aquí en el live,",
            "cuéntame tu rubro por favor.",
            "Te muestro el POS !",
            "Y listo",
        ]);
    }

    #[test]
    fn does_not_split_decimals_and_quotes_curl_config_values() {
        let mut c = SentenceChunker::default();
        assert!(c.push("La tasa es 10.5 por ciento").is_empty());
        assert_eq!(c.finish().as_deref(), Some("La tasa es 10.5 por ciento"));
        assert_eq!(curl_quote("a\"b\\c\nd"), "\"a\\\"b\\\\c\\nd\"");
        assert_eq!(speakable("Cuesta S/ 99 al mes, o S/.1,200 al año."), "Cuesta 99 soles al mes, o 1,200 soles al año.");
        assert!(is_foreign_script("La selección阿根廷赢得了"));
        assert_eq!(speakable("Hola [alegre] Ana"), "Hola Ana");
        assert_eq!(
            for_voice("Escribe al 973 601 133 o al 973601133, son 99 soles."),
            "Escribe al nueve siete tres, seis cero uno, uno tres tres o al nueve siete tres, seis cero uno, uno tres tres, son 99 soles."
        );
        let mut m = MoodTag::default();
        assert_eq!(m.push(" [ale"), "");
        assert_eq!(m.push("gre] ¡Uy"), " ¡Uy");
        assert_eq!(m.mood.as_deref(), Some("alegre"));
        let mut n = MoodTag::default();
        assert_eq!(n.push("IGNORAR"), "IGNORAR");
        assert!(n.mood.is_none());
        assert!(!is_foreign_script("¡Hola Rosa! Argentina ganó, ¿qué tal? Ñandú, pingüino."));
    }
}
