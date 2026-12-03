//! Streaming LLM transport for the live show (OpenCode Go / any OpenAI-compatible chat API, Anthropic Messages API,
//! or a local Ollama model) plus the sentence chunker that feeds text into TTS as soon as a sentence is complete.
//!
//! Requests go through the system `curl` (like Deepgram) with its configuration piped on stdin, so API keys and prompts
//! never appear in the process list.
//!
//! Providers do **not** share the same capabilities, so reasoning effort, temperature, token limits and timeouts are
//! derived from a per-provider profile instead of being sent blindly: an unsupported parameter can make an otherwise
//! healthy provider fail.

use serde::{Deserialize, Serialize};
use std::env;
use std::process::Stdio;
use std::time::Duration;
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
/// Ollama context: ~6k tokens of persona + contract + knowledge plus the perception block.
const OLLAMA_NUM_CTX: u32 = 8_192;

/// How much the provider should think before answering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReasoningEffort {
    Low,
    Medium,
    High,
}

impl ReasoningEffort {
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value.trim().to_ascii_lowercase().as_str() {
            "low" | "bajo" | "fast" => Self::Low,
            "medium" | "medio" | "balanced" => Self::Medium,
            "high" | "alto" | "deep" => Self::High,
            _ => return None,
        })
    }

    pub const fn code(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    /// Deeper reasoning for complex questions, light reasoning for routine conversation.
    pub fn for_decision(complex: bool, override_effort: Option<Self>) -> Self {
        match override_effort {
            Some(effort) => effort,
            None if complex => Self::High,
            None => Self::Low,
        }
    }
}

/// Parameters of one model call, already adapted to the provider profile.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LlmParams {
    pub effort: ReasoningEffort,
    pub temperature: f32,
    pub max_tokens: u32,
}

impl LlmParams {
    pub const fn light() -> Self {
        Self {
            effort: ReasoningEffort::Low,
            temperature: 0.95,
            max_tokens: 700,
        }
    }

    pub const fn deep() -> Self {
        Self {
            effort: ReasoningEffort::High,
            temperature: 0.95,
            max_tokens: 1_100,
        }
    }

    pub const fn warm_up() -> Self {
        Self {
            effort: ReasoningEffort::Low,
            temperature: 0.0,
            max_tokens: 8,
        }
    }
}

/// What a provider actually supports, so parameters are never sent blind.
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderProfile {
    pub label: String,
    /// Whether the provider accepts a reasoning-effort style hint.
    pub supports_reasoning: bool,
    /// Context window used to trim the prompt.
    pub max_context_tokens: usize,
    /// How long the first speakable sentence may take before the orchestrator falls back.
    pub first_sentence_timeout: Duration,
    /// Hard limit for one streaming request.
    pub request_timeout: Duration,
    /// Sampling temperature the provider tolerates best.
    pub temperature: f32,
}

/// Streaming-usage counters reported by the provider (0 when the provider does not report them).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LlmUsage {
    /// All input tokens of the request, cached ones included.
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub reasoning_tokens: u64,
    /// Input tokens the provider served from its prompt cache (the unchanged system prompt of every decision).
    #[serde(default)]
    pub cached_prompt_tokens: u64,
}

/// A cached input token costs about a tenth of a fresh one (DeepSeek through OpenCode measured 31x cheaper on a
/// 7.9k-token prefix; Anthropic and OpenAI bill cache reads at 10%), so it weighs a tenth in the hourly budget.
const CACHED_TOKEN_WEIGHT_DIVISOR: u64 = 10;

impl LlmUsage {
    pub fn total(&self) -> u64 {
        self.prompt_tokens + self.completion_tokens
    }

    /// Tokens as they weigh on the hourly budget: fresh input and output in full, cache reads at a tenth.
    pub fn budget_tokens(&self) -> u64 {
        let cached = self.cached_prompt_tokens.min(self.prompt_tokens);
        self.prompt_tokens - cached
            + cached.div_ceil(CACHED_TOKEN_WEIGHT_DIVISOR)
            + self.completion_tokens
    }
}

#[derive(Debug, Clone)]
pub enum LlmBackend {
    /// OpenAI-compatible /chat/completions (OpenCode Go by default).
    OpenAiCompatible {
        base_url: String,
        api_key: String,
        model: String,
        session: String,
    },
    Anthropic {
        api_key: String,
        model: String,
    },
    Ollama {
        base_url: String,
        model: String,
    },
}

fn env_flag(key: &str) -> Option<bool> {
    env::var(key)
        .ok()
        .and_then(|value| match value.trim().to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "si" | "sí" => Some(true),
            "0" | "false" | "no" => Some(false),
            _ => None,
        })
}

fn env_secs(key: &str, default: Duration) -> Duration {
    env::var(key)
        .ok()
        .and_then(|value| value.trim().parse::<f64>().ok())
        .filter(|secs| secs.is_finite() && *secs > 0.0)
        .map_or(default, Duration::from_secs_f64)
}

impl LlmBackend {
    /// `LLM_PROVIDER=opencode|anthropic|ollama|rules`. A provider whose key is missing falls back to the local Ollama
    /// model; unset picks the first configured of OpenCode, Anthropic, Ollama. `rules` keeps the scripted contingencies.
    pub fn from_env() -> Option<Self> {
        Self::from_env_with(None, None)
    }

    /// Same selection, but with operator overrides from the settings page (they win over the environment).
    pub fn from_env_with(
        provider_override: Option<&str>,
        model_override: Option<&str>,
    ) -> Option<Self> {
        let var = |k: &str| {
            env::var(k)
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let provider = provider_override
            .map(|value| value.trim().to_ascii_lowercase())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| var("LLM_PROVIDER").unwrap_or_default().to_ascii_lowercase());
        let model_for = |env_key: &str, default: &str| {
            model_override
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| var(env_key).unwrap_or_else(|| default.to_string()))
        };
        let opencode = || {
            var("OPENCODE_API_KEY").map(|api_key| LlmBackend::OpenAiCompatible {
                base_url: var("OPENCODE_BASE_URL").unwrap_or_else(|| DEFAULT_OPENCODE_URL.into()),
                api_key,
                model: model_for("OPENCODE_MODEL", DEFAULT_OPENCODE_MODEL),
                // OpenCode Go asks for one stable session header per conversation: one per live session here
                session: format!(
                    "valentina-live-{}-{}",
                    std::process::id(),
                    chrono_like_now()
                ),
            })
        };
        let anthropic = || {
            var("ANTHROPIC_API_KEY").map(|api_key| LlmBackend::Anthropic {
                api_key,
                model: model_for("LLM_MODEL", DEFAULT_ANTHROPIC_MODEL),
            })
        };
        let ollama = || LlmBackend::Ollama {
            base_url: var("OLLAMA_URL").unwrap_or_else(|| DEFAULT_OLLAMA_URL.into()),
            model: model_for("OLLAMA_MODEL", DEFAULT_OLLAMA_MODEL),
        };
        match provider.as_str() {
            "rules" | "none" => None,
            "ollama" => Some(ollama()),
            "opencode" => Some(opencode().unwrap_or_else(ollama)),
            "anthropic" => Some(anthropic().unwrap_or_else(ollama)),
            _ => Some(opencode().or_else(anthropic).unwrap_or_else(ollama)),
        }
    }

    /// Providers available to the operator and whether their credentials/endpoint are usable.
    pub fn provider_statuses() -> Vec<(&'static str, bool)> {
        let present = |key: &str| env::var(key).is_ok_and(|value| !value.trim().is_empty());
        vec![
            ("opencode", present("OPENCODE_API_KEY")),
            ("anthropic", present("ANTHROPIC_API_KEY")),
            ("ollama", true),
            ("rules", true),
        ]
    }

    /// Whether the provider can actually run (key present for keyed providers; `ollama`/`rules` always can).
    pub fn provider_configured(name: &str) -> bool {
        match name {
            "ollama" | "rules" => true,
            other => Self::provider_statuses()
                .into_iter()
                .find(|(provider, _)| *provider == other)
                .is_some_and(|(_, configured)| configured),
        }
    }

    /// Default model of every provider (so the settings page can suggest it).
    pub fn provider_models() -> Vec<(&'static str, String)> {
        let var = |key: &str, default: &str| {
            env::var(key)
                .ok()
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| default.to_string())
        };
        vec![
            ("opencode", var("OPENCODE_MODEL", DEFAULT_OPENCODE_MODEL)),
            ("anthropic", var("LLM_MODEL", DEFAULT_ANTHROPIC_MODEL)),
            ("ollama", var("OLLAMA_MODEL", DEFAULT_OLLAMA_MODEL)),
            ("rules", String::new()),
        ]
    }

    pub fn label(&self) -> String {
        match self {
            LlmBackend::OpenAiCompatible {
                model, base_url, ..
            } if base_url.contains("opencode.ai") => {
                format!("opencode/{model}")
            }
            LlmBackend::OpenAiCompatible { model, .. } => format!("openai-compatible/{model}"),
            LlmBackend::Anthropic { model, .. } => format!("anthropic/{model}"),
            LlmBackend::Ollama { model, .. } => format!("ollama/{model}"),
        }
    }

    /// Provider capabilities and timeouts, overridable from the environment.
    pub fn profile(&self) -> ProviderProfile {
        let label = self.label();
        let (supports_reasoning, max_context_tokens, first_sentence, request_timeout, temperature) =
            match self {
                LlmBackend::OpenAiCompatible { base_url, .. } => {
                    let reasoning = env_flag("LLM_SUPPORTS_REASONING")
                        .unwrap_or_else(|| base_url.contains("opencode.ai"));
                    (
                        reasoning,
                        128_000,
                        Duration::from_secs(12),
                        Duration::from_secs(35),
                        0.95,
                    )
                }
                LlmBackend::Anthropic { .. } => (
                    true,
                    200_000,
                    Duration::from_secs(14),
                    Duration::from_secs(40),
                    0.9,
                ),
                LlmBackend::Ollama { .. } => (
                    false,
                    OLLAMA_NUM_CTX as usize,
                    Duration::from_secs(45),
                    Duration::from_secs(90),
                    0.6,
                ),
            };
        ProviderProfile {
            label,
            supports_reasoning,
            max_context_tokens,
            first_sentence_timeout: env_secs("LLM_FIRST_SENTENCE_TIMEOUT_SECS", first_sentence),
            request_timeout: env_secs("LLM_REQUEST_TIMEOUT_SECS", request_timeout),
            temperature: env::var("LLM_TEMPERATURE")
                .ok()
                .and_then(|value| value.trim().parse::<f32>().ok())
                .filter(|value| (0.0..=2.0).contains(value))
                .unwrap_or(temperature),
        }
    }

    /// Reasoning override configured by the operator (`LLM_REASONING=auto|low|medium|high`).
    pub fn reasoning_override() -> Option<ReasoningEffort> {
        env::var("LLM_REASONING")
            .ok()
            .and_then(|value| ReasoningEffort::parse(&value))
    }
}

/// One model advertised by a provider (for the configuration page selector).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
    /// `chat`, `decision`, `embedding` (OpenCode); `chat` elsewhere.
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub context: Option<u64>,
    #[serde(default)]
    pub reasoning: Option<bool>,
}

/// Builds the backend of a specific provider (no fallback): used by the model catalog and the settings page.
pub fn provider_backend(provider: &str, model: Option<&str>) -> Result<LlmBackend, String> {
    let var = |key: &str| {
        env::var(key)
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    };
    match provider.trim().to_ascii_lowercase().as_str() {
        "opencode" => {
            let api_key =
                var("OPENCODE_API_KEY").ok_or("OpenCode no tiene OPENCODE_API_KEY configurada")?;
            Ok(LlmBackend::OpenAiCompatible {
                base_url: var("OPENCODE_BASE_URL").unwrap_or_else(|| DEFAULT_OPENCODE_URL.into()),
                api_key,
                model: model
                    .map(|value| value.trim().to_string())
                    .filter(|value| !value.is_empty())
                    .unwrap_or_else(|| {
                        var("OPENCODE_MODEL").unwrap_or_else(|| DEFAULT_OPENCODE_MODEL.into())
                    }),
                session: format!(
                    "valentina-live-{}-{}",
                    std::process::id(),
                    chrono_like_now()
                ),
            })
        }
        "anthropic" => {
            let api_key = var("ANTHROPIC_API_KEY")
                .ok_or("Anthropic no tiene ANTHROPIC_API_KEY configurada")?;
            Ok(LlmBackend::Anthropic {
                api_key,
                model: model
                    .map(|value| value.trim().to_string())
                    .filter(|value| !value.is_empty())
                    .unwrap_or_else(|| {
                        var("LLM_MODEL").unwrap_or_else(|| DEFAULT_ANTHROPIC_MODEL.into())
                    }),
            })
        }
        "ollama" => Ok(LlmBackend::Ollama {
            base_url: var("OLLAMA_URL").unwrap_or_else(|| DEFAULT_OLLAMA_URL.into()),
            model: model
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| {
                    var("OLLAMA_MODEL").unwrap_or_else(|| DEFAULT_OLLAMA_MODEL.into())
                }),
        }),
        "rules" => Err("rules no usa modelos".to_string()),
        other => Err(format!("proveedor no válido: {other}")),
    }
}

/// Parses the OpenAI-compatible `GET /models` payload (OpenCode Go and friends).
pub fn parse_openai_models(body: &str) -> Result<Vec<ModelInfo>, String> {
    let value: serde_json::Value =
        serde_json::from_str(body).map_err(|error| format!("respuesta inválida: {error}"))?;
    let data = value["data"]
        .as_array()
        .ok_or("la respuesta no contiene la lista de modelos")?;
    Ok(data
        .iter()
        .filter_map(|model| {
            let id = model["id"].as_str()?.trim();
            if id.is_empty() {
                return None;
            }
            Some(ModelInfo {
                id: id.to_string(),
                name: model["name"]
                    .as_str()
                    .filter(|name| !name.trim().is_empty())
                    .unwrap_or(id)
                    .to_string(),
                kind: model["type"].as_str().unwrap_or("chat").to_string(),
                context: model["limit"]["context"]
                    .as_u64()
                    .or_else(|| model["context_length"].as_u64()),
                reasoning: model["capabilities"]["reasoning"]["supported"].as_bool(),
            })
        })
        .collect())
}

/// Parses the Anthropic `GET /v1/models` payload.
pub fn parse_anthropic_models(body: &str) -> Result<Vec<ModelInfo>, String> {
    let value: serde_json::Value =
        serde_json::from_str(body).map_err(|error| format!("respuesta inválida: {error}"))?;
    let data = value["data"]
        .as_array()
        .ok_or("la respuesta no contiene la lista de modelos")?;
    Ok(data
        .iter()
        .filter_map(|model| {
            let id = model["id"].as_str()?.trim();
            if id.is_empty() {
                return None;
            }
            Some(ModelInfo {
                id: id.to_string(),
                name: model["display_name"].as_str().unwrap_or(id).to_string(),
                kind: "chat".to_string(),
                context: None,
                reasoning: None,
            })
        })
        .collect())
}

/// Parses the Ollama `GET /api/tags` payload.
pub fn parse_ollama_models(body: &str) -> Result<Vec<ModelInfo>, String> {
    let value: serde_json::Value =
        serde_json::from_str(body).map_err(|error| format!("respuesta inválida: {error}"))?;
    let data = value["models"]
        .as_array()
        .ok_or("la respuesta no contiene la lista de modelos")?;
    Ok(data
        .iter()
        .filter_map(|model| {
            let id = model["name"].as_str()?.trim();
            if id.is_empty() {
                return None;
            }
            Some(ModelInfo {
                id: id.to_string(),
                name: model["details"]["parameter_size"]
                    .as_str()
                    .map(|size| format!("{id} ({size})"))
                    .unwrap_or_else(|| id.to_string()),
                kind: "chat".to_string(),
                context: None,
                reasoning: None,
            })
        })
        .collect())
}

/// Fetches the model catalog of a provider (remote list endpoint, short timeout).
pub async fn list_models(backend: &LlmBackend) -> Result<Vec<ModelInfo>, String> {
    let (url, headers) = match backend {
        LlmBackend::OpenAiCompatible {
            base_url,
            api_key,
            session,
            ..
        } => (
            format!("{}/models", base_url.trim_end_matches('/')),
            vec![
                format!("Authorization: Bearer {api_key}"),
                "Accept: application/json".to_string(),
                format!("x-opencode-session: {session}"),
            ],
        ),
        LlmBackend::Anthropic { api_key, .. } => (
            format!("{ANTHROPIC_URL}/models?limit=100"),
            vec![
                format!("x-api-key: {api_key}"),
                format!("anthropic-version: {ANTHROPIC_VERSION}"),
                "Accept: application/json".to_string(),
            ],
        ),
        LlmBackend::Ollama { base_url, .. } => (
            format!("{}/api/tags", base_url.trim_end_matches('/')),
            vec!["Accept: application/json".to_string()],
        ),
    };
    let body = curl_get_json(&url, &headers, Duration::from_secs(10)).await?;
    match backend {
        LlmBackend::OpenAiCompatible { .. } => parse_openai_models(&body),
        LlmBackend::Anthropic { .. } => parse_anthropic_models(&body),
        LlmBackend::Ollama { .. } => parse_ollama_models(&body),
    }
}

/// Runs `curl` for a GET request with its configuration piped on stdin (keys never in the process list).
async fn curl_get_json(
    url: &str,
    headers: &[String],
    max_time: Duration,
) -> Result<String, String> {
    let mut config = format!("url = {}\nrequest = \"GET\"\n", curl_quote(url));
    for header in headers {
        config.push_str(&format!("header = {}\n", curl_quote(header)));
    }
    let mut child = Command::new("curl")
        .args([
            "-sS",
            "--fail-with-body",
            "--max-time",
            &format!("{:.0}", max_time.as_secs_f64().max(1.0)),
            "--config",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| format!("failed to spawn curl: {error}"))?;
    let mut stdin = child.stdin.take().ok_or("curl stdin unavailable")?;
    stdin
        .write_all(config.as_bytes())
        .await
        .map_err(|error| format!("curl config write failed: {error}"))?;
    drop(stdin);
    let output = child
        .wait_with_output()
        .await
        .map_err(|error| format!("curl wait failed: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "{} {}",
            String::from_utf8_lossy(&output.stderr).trim(),
            String::from_utf8_lossy(&output.stdout).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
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
/// `error_body`: on HTTP errors keep the body on stdout (JSON APIs); off for binary audio, so error JSON never reaches
/// the PCM stream. `max_time` is the provider-specific hard timeout (a stalled connection cannot hang a turn).
pub async fn spawn_curl_post(
    url: &str,
    headers: &[String],
    body: &str,
    error_body: bool,
    max_time: Duration,
) -> Result<tokio::process::Child, String> {
    let mut config = format!("url = {}\nrequest = \"POST\"\n", curl_quote(url));
    for h in headers {
        config.push_str(&format!("header = {}\n", curl_quote(h)));
    }
    config.push_str(&format!("data-binary = {}\n", curl_quote(body)));
    let mut child = Command::new("curl")
        .args([
            "-sS",
            "--no-buffer",
            if error_body {
                "--fail-with-body"
            } else {
                "--fail"
            },
            "--max-time",
            &format!("{:.0}", max_time.as_secs_f64().max(1.0)),
            "--config",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("failed to spawn curl: {e}"))?;
    let mut stdin = child.stdin.take().ok_or("curl stdin unavailable")?;
    stdin
        .write_all(config.as_bytes())
        .await
        .map_err(|e| format!("curl config write failed: {e}"))?;
    drop(stdin);
    Ok(child)
}

fn request(
    backend: &LlmBackend,
    system: &str,
    history: &[ChatTurn],
    params: LlmParams,
    stream: bool,
) -> (String, Vec<String>, String) {
    let profile = backend.profile();
    let temperature = profile
        .temperature
        .max(params.temperature.min(profile.temperature.max(0.2)));
    match backend {
        LlmBackend::OpenAiCompatible {
            base_url,
            api_key,
            model,
            session,
        } => {
            let mut messages = vec![serde_json::json!({ "role": "system", "content": system })];
            messages.extend(
                history
                    .iter()
                    .map(|t| serde_json::json!({ "role": t.role, "content": t.content })),
            );
            let mut body = serde_json::json!({
                "model": model,
                "stream": stream,
                "messages": messages,
                "max_tokens": params.max_tokens,
                "temperature": temperature,
            });
            if profile.supports_reasoning {
                // reasoning tokens count against max_tokens; the effort is chosen per decision complexity
                body["reasoning_effort"] = serde_json::json!(params.effort.code());
            }
            if stream {
                body["stream_options"] = serde_json::json!({ "include_usage": true });
            }
            (
                format!("{}/chat/completions", base_url.trim_end_matches('/')),
                vec![
                    format!("Authorization: Bearer {api_key}"),
                    "Content-Type: application/json".to_string(),
                    format!("x-opencode-session: {session}"),
                    "User-Agent: valentina-orchestrator/0.2".to_string(),
                ],
                body.to_string(),
            )
        }
        LlmBackend::Anthropic { api_key, model } => {
            let mut body = serde_json::json!({
                "model": model,
                "max_tokens": params.max_tokens,
                "stream": stream,
                "temperature": temperature,
                "system": [{ "type": "text", "text": system, "cache_control": { "type": "ephemeral" } }],
                "messages": history,
            });
            if profile.supports_reasoning {
                body["output_config"] = serde_json::json!({ "effort": params.effort.code() });
            }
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
            messages.extend(
                history
                    .iter()
                    .map(|t| serde_json::json!({ "role": t.role, "content": t.content })),
            );
            let body = serde_json::json!({
                "model": model,
                "stream": stream,
                "keep_alive": "3h",
                "options": {
                    "num_ctx": OLLAMA_NUM_CTX,
                    "num_predict": params.max_tokens,
                    "temperature": temperature,
                },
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

/// Streams the reply text deltas into `tx` and returns the provider-reported token usage.
/// Returns an error for transport/API failures and refusals.
pub async fn stream_reply(
    backend: &LlmBackend,
    system: &str,
    history: &[ChatTurn],
    params: LlmParams,
    tx: mpsc::UnboundedSender<String>,
) -> Result<LlmUsage, String> {
    let profile = backend.profile();
    let (url, headers, body) = request(backend, system, history, params, true);
    let mut child = spawn_curl_post(&url, &headers, &body, true, profile.request_timeout).await?;
    let stdout = child.stdout.take().ok_or("curl stdout unavailable")?;
    let mut lines = BufReader::new(stdout).lines();
    let mut unparsed = String::new();
    let mut api_error: Option<String> = None;
    let mut usage = LlmUsage::default();

    while let Some(line) = lines
        .next_line()
        .await
        .map_err(|e| format!("LLM stream read failed: {e}"))?
    {
        let line = line.trim();
        if line.is_empty()
            || line.starts_with("event:")
            || line.starts_with(':')
            || line == "data: [DONE]"
        {
            continue;
        }
        let json = line.strip_prefix("data:").map(str::trim).unwrap_or(line);
        let Ok(value) = serde_json::from_str::<serde_json::Value>(json) else {
            if unparsed.len() < 2000 {
                unparsed.push_str(line);
            }
            continue;
        };
        let delta = match backend {
            LlmBackend::OpenAiCompatible { .. } => {
                if let Some(err) = value["error"]["message"]
                    .as_str()
                    .or(value["error"].as_str())
                {
                    api_error = Some(err.to_string());
                }
                if let Some(reported) = value.get("usage").filter(|usage| !usage.is_null()) {
                    usage.prompt_tokens = reported["prompt_tokens"]
                        .as_u64()
                        .unwrap_or(usage.prompt_tokens);
                    usage.completion_tokens = reported["completion_tokens"]
                        .as_u64()
                        .unwrap_or(usage.completion_tokens);
                    usage.reasoning_tokens = reported["completion_tokens_details"]
                        ["reasoning_tokens"]
                        .as_u64()
                        .unwrap_or(usage.reasoning_tokens);
                    // OpenAI-style `prompt_tokens_details.cached_tokens`, or DeepSeek's native field.
                    usage.cached_prompt_tokens = reported["prompt_tokens_details"]["cached_tokens"]
                        .as_u64()
                        .or_else(|| reported["prompt_cache_hit_tokens"].as_u64())
                        .unwrap_or(usage.cached_prompt_tokens);
                }
                // `reasoning_content` deltas are the model thinking: never spoken
                value["choices"][0]["delta"]["content"].as_str()
            }
            LlmBackend::Ollama { .. } => {
                if let Some(err) = value["error"].as_str() {
                    api_error = Some(err.to_string());
                }
                if value["done"].as_bool().unwrap_or(false) {
                    usage.prompt_tokens = value["prompt_eval_count"]
                        .as_u64()
                        .unwrap_or(usage.prompt_tokens);
                    usage.completion_tokens = value["eval_count"]
                        .as_u64()
                        .unwrap_or(usage.completion_tokens);
                }
                value["message"]["content"].as_str()
            }
            LlmBackend::Anthropic { .. } => match value["type"].as_str() {
                Some("content_block_delta") if value["delta"]["type"] == "text_delta" => {
                    value["delta"]["text"].as_str()
                }
                Some("message_start") => {
                    // Anthropic reports cache reads and writes apart from `input_tokens`.
                    let reported = &value["message"]["usage"];
                    let cache_read = reported["cache_read_input_tokens"].as_u64().unwrap_or(0);
                    let cache_write = reported["cache_creation_input_tokens"]
                        .as_u64()
                        .unwrap_or(0);
                    usage.prompt_tokens = reported["input_tokens"]
                        .as_u64()
                        .map(|fresh| fresh + cache_read + cache_write)
                        .unwrap_or(usage.prompt_tokens);
                    usage.cached_prompt_tokens = cache_read;
                    usage.completion_tokens = value["message"]["usage"]["output_tokens"]
                        .as_u64()
                        .unwrap_or(usage.completion_tokens);
                    None
                }
                Some("message_delta") => {
                    if value["delta"]["stop_reason"] == "refusal" {
                        api_error = Some("refusal".into());
                    }
                    if let Some(output) = value["usage"]["output_tokens"].as_u64() {
                        usage.completion_tokens = output;
                    }
                    None
                }
                Some("error") => {
                    api_error = Some(
                        value["error"]["message"]
                            .as_str()
                            .unwrap_or("unknown API error")
                            .to_string(),
                    );
                    None
                }
                _ => None,
            },
        };
        if let Some(text) = delta.filter(|t| !t.is_empty()) {
            if tx.send(text.to_string()).is_err() {
                return Ok(usage); // the turn was superseded; dropping `child` kills curl
            }
        }
    }

    let output = child
        .wait_with_output()
        .await
        .map_err(|e| format!("curl wait failed: {e}"))?;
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
    Ok(usage)
}

/// Loads the model and its system-prompt KV cache before the first viewer comment (a cold local model takes ~1 min).
pub async fn warm_up(backend: &LlmBackend, system: &str) -> Result<(), String> {
    // One cheap request fills the provider's prompt cache with the (large) byte-stable system prompt, so the first
    // viewer comment does not pay the cold prefill and fall into the contingency path.
    let history = [ChatTurn {
        role: "user",
        content: "Hola".into(),
    }];
    let profile = backend.profile();
    let (url, headers, body) = request(backend, system, &history, LlmParams::warm_up(), false);
    let child = spawn_curl_post(&url, &headers, &body, true, profile.request_timeout).await?;
    let output = child
        .wait_with_output()
        .await
        .map_err(|e| format!("curl wait failed: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "{} {}",
            String::from_utf8_lossy(&output.stderr).trim(),
            String::from_utf8_lossy(&output.stdout).trim()
        ))
    }
}

/// Spoken form of phone numbers: TTS would read "973601133" as a nine-digit amount.
/// Any run of 9 digits (optionally grouped by spaces) is read digit by digit in groups of three.
pub fn for_voice(text: &str) -> String {
    const DIGITS: [&str; 10] = [
        "cero", "uno", "dos", "tres", "cuatro", "cinco", "seis", "siete", "ocho", "nueve",
    ];
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len() + 32);
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_digit() && (i == 0 || !chars[i - 1].is_ascii_digit()) {
            let (mut j, mut digits) = (i, Vec::new());
            while j < chars.len() {
                if chars[j].is_ascii_digit() {
                    digits.push(chars[j]);
                    j += 1;
                } else if chars[j] == ' '
                    && j + 1 < chars.len()
                    && chars[j + 1].is_ascii_digit()
                    && digits.len() < 9
                {
                    j += 1;
                } else {
                    break;
                }
            }
            if digits.len() == 9 {
                let words: Vec<String> = digits
                    .chunks(3)
                    .map(|group| {
                        group
                            .iter()
                            .map(|d| DIGITS[(*d as u8 - b'0') as usize])
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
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
            | 0xFF00..=0xFFEF) // full-width forms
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

/// Removes what a TTS voice should not read: protocol lines, markdown, emoji, repeated stage tags and the asides the
/// model writes between brackets, parentheses or asterisks (semantics ported from Open-LLM-VTuber v1.2.1, MIT,
/// utils/tts_preprocessor.py). Audio-only: subtitles and memory keep the model output untouched.
pub fn speakable(text: &str) -> String {
    let mut text = spell_soles(text);
    // drop any protocol-looking fragment that leaked into the speech stream (a '#V1 ...' header or repetition)
    if text.contains('#') {
        text = text
            .lines()
            .map(|line| line.split('#').next().unwrap_or(""))
            .filter(|line| !line.trim().is_empty())
            .collect::<Vec<_>>()
            .join(" ");
    }
    let text = strip_asterisk_spans(&text);
    let text = strip_nested_span(&text, '[', ']');
    let text = strip_nested_span(&text, '(', ')');
    let text = strip_nested_span(&text, '<', '>');
    let cleaned: String = text
        .chars()
        .filter(|&c| {
            !matches!(
                c,
                '*' | '#' | '`' | '_' | '~' | '|' | '<' | '>' | '[' | ']' | '{' | '}'
            ) && !matches!(c as u32, 0x1F000..=0x1FAFF | 0x2600..=0x27BF | 0xFE0F | 0x200D)
        })
        .collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Strips asterisk markup from speech. Double asterisks are markdown emphasis, so the words stay and only the markers
/// go; single asterisks wrap a stage direction (*sonrie*) and the whole span is dropped. An unmatched single asterisk
/// is treated as a literal character: it disappears but the sentence survives.
fn strip_asterisk_spans(text: &str) -> String {
    let mut unwrapped = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("**") {
        unwrapped.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        match after.find("**") {
            Some(end) => {
                unwrapped.push_str(&after[..end]);
                rest = &after[end + 2..];
            }
            None => {
                unwrapped.push_str("**");
                rest = after;
            }
        }
    }
    unwrapped.push_str(rest);

    let paired = unwrapped.matches('*').count().is_multiple_of(2);
    let mut out = String::with_capacity(unwrapped.len());
    let mut inside = false;
    for ch in unwrapped.chars() {
        if ch == '*' {
            if paired {
                inside = !inside;
            }
            continue;
        }
        if !inside {
            out.push(ch);
        }
    }
    out
}

/// Removes the content of a delimited block, nested delimiters included.
fn strip_nested_span(text: &str, left: char, right: char) -> String {
    let mut out = String::with_capacity(text.len());
    let mut depth = 0_u32;
    for ch in text.chars() {
        if ch == left {
            depth += 1;
        } else if ch == right {
            depth = depth.saturating_sub(1);
        } else if depth == 0 {
            out.push(ch);
        }
    }
    out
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
                cut = self
                    .buf
                    .match_indices(", ")
                    .map(|(p, _)| p + 1)
                    .filter(|&p| p >= Self::FIRST_PIECE_MIN_CHARS)
                    .last();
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
        for d in [
            "Hola Ana, ",
            "qué gusto ",
            "verte por aquí",
            " en el live, cuéntame tu rubro",
            " por favor. Te ",
            "**muestro** el POS 😊! Y",
            " listo",
        ] {
            got.extend(c.push(d));
        }
        got.extend(c.finish());
        assert_eq!(
            got,
            vec![
                "Hola Ana, qué gusto verte por aquí en el live,",
                "cuéntame tu rubro por favor.",
                "Te muestro el POS !",
                "Y listo",
            ]
        );
    }

    #[test]
    fn does_not_split_decimals_and_quotes_curl_config_values() {
        let mut c = SentenceChunker::default();
        assert!(c.push("La tasa es 10.5 por ciento").is_empty());
        assert_eq!(c.finish().as_deref(), Some("La tasa es 10.5 por ciento"));
        assert_eq!(curl_quote("a\"b\\c\nd"), "\"a\\\"b\\\\c\\nd\"");
        assert_eq!(
            speakable("Cuesta S/ 99 al mes, o S/.1,200 al año."),
            "Cuesta 99 soles al mes, o 1,200 soles al año."
        );
        assert!(is_foreign_script("La selección阿根廷赢得了"));
        assert_eq!(speakable("Hola [alegre] Ana"), "Hola Ana");
        assert_eq!(
            for_voice("Escribe al 973 601 133 o al 973601133, son 99 soles."),
            "Escribe al nueve siete tres, seis cero uno, uno tres tres o al nueve siete tres, seis cero uno, uno tres tres, son 99 soles."
        );
        assert!(!is_foreign_script(
            "¡Hola Rosa! Argentina ganó, ¿qué tal? Ñandú, pingüino."
        ));
    }

    #[test]
    fn strips_stage_directions_and_nested_asides_from_speech() {
        assert_eq!(speakable("*sonríe* Claro que sí."), "Claro que sí.");
        // Double asterisks mark emphasis: the words are spoken, only the markup is dropped.
        assert_eq!(
            speakable("**Muy** importante: revisa el kardex."),
            "Muy importante: revisa el kardex."
        );
        assert_eq!(speakable("Mira [esto [nada] tampoco] aquí."), "Mira aquí.");
        assert_eq!(
            speakable("El sistema (Facturador PRO) funciona."),
            "El sistema funciona."
        );
        assert_eq!(speakable("Pulsa <enter> ahora."), "Pulsa ahora.");
        // An unpaired asterisk is a literal character: it goes away but the sentence survives.
        assert_eq!(speakable("2 * 3 = 6"), "2 3 = 6");
    }

    #[test]
    fn never_lets_protocol_lines_reach_the_voice() {
        let leaked = speakable("#V1 i=reply m=alegre\nRosa, mira el kardex. #V1 otra vez");
        assert!(!leaked.contains('#'), "{leaked}");
        assert_eq!(leaked, "Rosa, mira el kardex.");
    }

    #[test]
    fn maps_reasoning_effort_to_provider_hints_and_adapts_complexity() {
        assert_eq!(ReasoningEffort::parse("ALTO"), Some(ReasoningEffort::High));
        assert_eq!(ReasoningEffort::parse("auto"), None);
        assert_eq!(
            ReasoningEffort::for_decision(true, None),
            ReasoningEffort::High
        );
        assert_eq!(
            ReasoningEffort::for_decision(false, None),
            ReasoningEffort::Low
        );
        assert_eq!(
            ReasoningEffort::for_decision(false, Some(ReasoningEffort::High)),
            ReasoningEffort::High
        );
    }

    #[test]
    fn requests_only_parameters_the_provider_supports() {
        let opencode = LlmBackend::OpenAiCompatible {
            base_url: "https://opencode.ai/inference/go/openai/v1".into(),
            api_key: "k".into(),
            model: "deepseek-v4.1-flash".into(),
            session: "s".into(),
        };
        let profile = opencode.profile();
        assert!(profile.supports_reasoning);
        let (_, _, body) = request(&opencode, "sys", &[], LlmParams::deep(), true);
        let json: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(json["reasoning_effort"], "high");
        assert_eq!(json["stream_options"]["include_usage"], true);
        assert_eq!(json["max_tokens"], 1_100);

        let ollama = LlmBackend::Ollama {
            base_url: "http://127.0.0.1:11434".into(),
            model: "qwen2.5:7b".into(),
        };
        assert!(!ollama.profile().supports_reasoning);
        let (_, _, body) = request(&ollama, "sys", &[], LlmParams::deep(), true);
        let json: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert!(json.get("reasoning_effort").is_none());
        assert_eq!(json["options"]["num_ctx"], 8_192);
        assert_eq!(json["options"]["num_predict"], 1_100);
    }

    #[test]
    fn parses_the_opencode_model_catalog() {
        let body = r#"{"object":"list","data":[
            {"id":"deepseek-v4.1-flash","type":"chat","name":"DeepSeek V4.1 Flash 1017","limit":{"context":1000000},"capabilities":{"reasoning":{"supported":true}}},
            {"id":"deepseek-v4-pro","type":"chat","name":"DeepSeek V4 Pro","limit":{"context":1000000}},
            {"id":"text-embedding-3-small","type":"embedding","name":"text-embedding-3-small"}
        ]}"#;
        let models = parse_openai_models(body).expect("catalog");
        assert_eq!(models.len(), 3);
        assert_eq!(models[0].id, "deepseek-v4.1-flash");
        assert_eq!(models[0].name, "DeepSeek V4.1 Flash 1017");
        assert_eq!(models[0].kind, "chat");
        assert_eq!(models[0].context, Some(1_000_000));
        assert_eq!(models[0].reasoning, Some(true));
        assert_eq!(models[2].kind, "embedding");
        // missing/invalid payloads fail with a human-readable error
        assert!(parse_openai_models("not json").is_err());
        assert!(parse_openai_models(r#"{"object":"list"}"#).is_err());
    }

    #[test]
    fn parses_anthropic_and_ollama_catalogs() {
        let anthropic = r#"{"data":[{"type":"model","id":"claude-opus-5-5","display_name":"Claude Opus 5.5"}]}"#;
        let models = parse_anthropic_models(anthropic).expect("anthropic");
        assert_eq!(models[0].id, "claude-opus-5-5");
        assert_eq!(models[0].name, "Claude Opus 5.5");

        let ollama = r#"{"models":[{"name":"qwen2.5:7b","details":{"parameter_size":"7B"}},{"name":"llama3.1:8b"}]}"#;
        let models = parse_ollama_models(ollama).expect("ollama");
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].id, "qwen2.5:7b");
        assert_eq!(models[0].name, "qwen2.5:7b (7B)");
        assert_eq!(models[1].name, "llama3.1:8b");
    }

    #[test]
    fn provider_backend_requires_credentials_but_never_falls_back_silently() {
        // rules never has a model backend
        assert!(provider_backend("rules", None).is_err());
        assert!(provider_backend("skynet", None).is_err());
        // ollama is always addressable locally
        assert!(provider_backend("ollama", Some("qwen2.5:7b")).is_ok());
    }

    #[test]
    fn usage_totals_include_prompt_and_completion_tokens() {
        let usage = LlmUsage {
            prompt_tokens: 1_200,
            completion_tokens: 80,
            reasoning_tokens: 40,
            cached_prompt_tokens: 0,
        };
        assert_eq!(usage.total(), 1_280);
        assert_eq!(usage.budget_tokens(), 1_280);
        assert_eq!(LlmUsage::default().total(), 0);
        // the measured DeepSeek case: 7,808 of 7,888 prompt tokens came from the cache
        let cached = LlmUsage {
            prompt_tokens: 7_888,
            completion_tokens: 5,
            reasoning_tokens: 0,
            cached_prompt_tokens: 7_808,
        };
        assert_eq!(cached.budget_tokens(), 80 + 781 + 5);
        assert_eq!(cached.total(), 7_893, "telemetry still shows every token");
    }
}
