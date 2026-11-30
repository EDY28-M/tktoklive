mod llm;

use commercial_brain::{
    build_llm_system_prompt, idle_direction_text, viewer_turn_text, ConsultativeResponder, IdleDirection, LiveComment,
    LiveEventQueue, QueuedQuestion, ShowPlanner, IGNORE_SENTINEL,
};
use director_protocol::{BroadcastScene, SalesStage};
use llm::{ChatTurn, LlmBackend, MoodTag, SentenceChunker};
use std::collections::VecDeque;
use director_protocol::{AvatarEmotion, AvatarGesture, DirectorCue, GazeTarget};
use serde::{Deserialize, Serialize};
use std::env;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, mpsc, Mutex};
use tracing::{error, info, warn};
use viseme_engine::{ArkitFrame, DeepgramFluxConfig, SpeechVisemeAnalyzer};

/// Operating mode controlled from the Supervisor Control Dashboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperatingMode {
    Automatic,
    Manual,
    Paused,
}

/// Complete broadcast telemetry and state snapshot served to the Control Dashboard, SSE stream, and 3D Renderer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BroadcastTurnPacket {
    pub mode: OperatingMode,
    pub voice_model: String,
    pub voice_speed: f32,
    pub voice_expressivity: i8,
    pub active_expression: Option<String>,
    pub cue: DirectorCue,
    pub active_route: String,
    pub viseme_frames: Vec<ArkitFrame>,
    pub audio_wav_base64: Option<String>,
    pub pending_queue: Vec<QueuedQuestion>,
    pub stats: BroadcastStats,
    /// Monotonic turn id; streamed audio chunks carry it so clients drop chunks of superseded turns.
    #[serde(default)]
    pub turn_id: u64,
    /// True when the audio follows as `audio_chunk` SSE events instead of `audio_wav_base64`.
    #[serde(default)]
    pub streaming: bool,
}

/// One slice of a streamed turn: raw `linear16` mono PCM plus the ARKit frames for (roughly) the same span.
/// Frame times are relative to the start of the turn, in the same clock as the concatenated audio.
#[derive(Debug, Clone, Serialize)]
pub struct AudioChunkEvent {
    pub kind: &'static str,
    pub turn_id: u64,
    pub seq: u32,
    pub sample_rate: u32,
    pub pcm_base64: String,
    pub frames: Vec<ArkitFrame>,
    pub r#final: bool,
    /// Full subtitle so far; set on the first chunk of each sentence.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BroadcastStats {
    pub questions_answered: u64,
    pub idle_segments_spoken: u64,
    pub interested_leads: u64,
}

pub struct AppState {
    pub mode: OperatingMode,
    pub flux_config: DeepgramFluxConfig,
    pub deepgram_api_key: Option<String>,
    pub queue: LiveEventQueue,
    pub responder: ConsultativeResponder,
    pub last_packet: Option<BroadcastTurnPacket>,
    pub stats: BroadcastStats,
    pub event_tx: broadcast::Sender<String>,
    /// Id of the turn currently allowed to stream audio; a new turn supersedes (and cancels) the previous one.
    pub turn_seq: u64,
    /// Free-form reply model; `None` keeps the scripted answers.
    pub llm: Option<LlmBackend>,
    /// Static persona + rules + `knowledge/` (byte-stable so providers reuse its cache).
    pub llm_system: Arc<String>,
    /// Rolling memory of the live conversation (viewer comments and Valentina's answers).
    pub chat_memory: VecDeque<ChatTurn>,
    /// Bumped per show job; a newer job cancels an older one still waiting for its first sentence.
    pub job_seq: u64,
    /// The job in charge of the show until its audio is fully streamed.
    pub active_job: Option<(u64, TurnKind)>,
    /// When the last streamed turn finishes playing on the clients (estimate).
    pub speaking_until: Instant,
    /// Kind of the turn currently heard.
    pub audible_kind: TurnKind,
    /// Random, non-repeating monologue picker (work stories, free talk, audience questions, offer).
    pub planner: ShowPlanner,
}

/// A viewer answer or one of Valentina's own monologues.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnKind {
    Reply,
    Monologue,
}

enum ShowJob {
    Reply(QueuedQuestion),
    Monologue,
}

/// Loads `.env` key-value pairs without external crate bloat.
fn load_dotenv(path: &Path) {
    if let Ok(content) = std::fs::read_to_string(path) {
        for line in content.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            if let Some((k, v)) = trimmed.split_once('=') {
                let key = k.trim();
                let val = v.trim();
                if env::var(key).is_err() && !val.is_empty() {
                    env::set_var(key, val);
                }
            }
        }
    }
}

/// Base64 encoder (RFC 4648) without external crate dependencies.
fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((input.len() + 2) / 3 * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;

        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Maps the 6 Spanish character-sheet expression presets to verified `DirectorCue` traits and sample lines.
pub fn map_expression_preset(
    name: &str,
) -> Option<(AvatarEmotion, AvatarGesture, GazeTarget, &'static str)> {
    match name.trim().to_ascii_lowercase().as_str() {
        "alegre" => Some((
            AvatarEmotion::Enthusiastic,
            AvatarGesture::WelcomeWave,
            GazeTarget::Camera,
            "¡Qué alegría saludarte! Mira qué fácil es ordenar tu negocio y facturar a SUNAT sin estrés.",
        )),
        "pensativa" => Some((
            AvatarEmotion::Thoughtful,
            AvatarGesture::HeadTiltListen,
            GazeTarget::ThoughtfulUpRight,
            "Déjame analizar bien tu caso... si manejas varios almacenes y compras a crédito, esto te va a ahorrar horas.",
        )),
        "sorprendida" => Some((
            AvatarEmotion::Surprised,
            AvatarGesture::OpenHandExplain,
            GazeTarget::Camera,
            "¡Wow, dos mil productos en Excel! No te preocupes, nuestra plantilla oficial los importa todos en segundos.",
        )),
        "confiada" => Some((
            AvatarEmotion::Attentive,
            AvatarGesture::NodAffirmative,
            GazeTarget::Camera,
            "Cuenta con total seguridad: cada comprobante valida el RUC y cumple las normas vigentes de SUNAT.",
        )),
        "preocupada" => Some((
            AvatarEmotion::Understanding,
            AvatarGesture::HeadTiltListen,
            GazeTarget::Camera,
            "Te entiendo perfectamente, perder el control del inventario o recibir una multa de SUNAT genera mucho agobio.",
        )),
        "carismatica" => Some((
            AvatarEmotion::Friendly,
            AvatarGesture::OpenHandExplain,
            GazeTarget::Camera,
            "¡Claro que sí! Te enseño en vivo cómo funciona el sistema paso a paso para que lo pruebes hoy mismo.",
        )),
        _ => None,
    }
}

/// Maps an `AvatarEmotion` back to its canonical Spanish expression card key.
fn default_expression_for_emotion(emotion: AvatarEmotion) -> &'static str {
    match emotion {
        AvatarEmotion::Enthusiastic => "alegre",
        AvatarEmotion::Thoughtful => "pensativa",
        AvatarEmotion::Surprised => "sorprendida",
        AvatarEmotion::Attentive => "confiada",
        AvatarEmotion::Understanding => "preocupada",
        AvatarEmotion::Friendly => "carismatica",
    }
}

/// Resolves a static asset URL path strictly under `web/{css,js,vendor,assets}/...`, rejecting any traversal.
pub fn resolve_safe_web_path(url_path: &str) -> Option<PathBuf> {
    let clean = url_path.split('?').next().unwrap_or(url_path);
    let rel = clean.strip_prefix('/')?;
    let allowed_prefixes = ["css/", "js/", "vendor/", "assets/"];
    if !allowed_prefixes.iter().any(|p| rel.starts_with(p)) {
        return None;
    }
    if rel.contains('\0') {
        return None;
    }

    let candidate = Path::new(rel);
    for comp in candidate.components() {
        match comp {
            Component::Normal(_) => {}
            _ => return None,
        }
    }

    Some(Path::new("web").join(candidate))
}

fn mime_type_for_path(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "application/javascript; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "glb" => "model/gltf-binary",
        "gltf" => "model/gltf+json",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "svg" => "image/svg+xml",
        _ => "application/octet-stream",
    }
}

/// Executes a conversational turn: validates `DirectorCue`, broadcasts it at once to the 3D Avatar + Control Dashboard +
/// Stage SSE, then (with a Deepgram key) streams the Flux Valentina voice and 60 FPS ARKit frames as `audio_chunk` events.
async fn execute_turn(
    state: &Arc<Mutex<AppState>>,
    cue: DirectorCue,
    is_question: bool,
    explicit_expression: Option<String>,
    job: Option<u64>,
) -> BroadcastTurnPacket {
    let (tx, rx) = mpsc::unbounded_channel();
    for sentence in split_sentences(&cue.speech) {
        let _ = tx.send(sentence);
    }
    drop(tx);
    begin_turn(state, cue, is_question, explicit_expression, rx, job).await
}

/// Starts a turn whose speech arrives sentence by sentence on `sentences` (closed when the speech is complete).
async fn begin_turn(
    state: &Arc<Mutex<AppState>>,
    cue: DirectorCue,
    is_question: bool,
    explicit_expression: Option<String>,
    sentences: mpsc::UnboundedReceiver<String>,
    job: Option<u64>,
) -> BroadcastTurnPacket {
    if let Err(err) = cue.validate() {
        warn!(error = %err, "DirectorCue validation failed");
    }

    let (flux_cfg, api_key, mode, pending_queue, mut stats) = {
        let mut guard = state.lock().await;
        if is_question {
            guard.stats.questions_answered += 1;
            if matches!(
                cue.sales_stage,
                director_protocol::SalesStage::TrialInvitation
                    | director_protocol::SalesStage::MigrationAdvisory
            ) {
                guard.stats.interested_leads += 1;
            }
        } else {
            guard.stats.idle_segments_spoken += 1;
        }
        (
            guard.flux_config.clone(),
            guard.deepgram_api_key.clone(),
            guard.mode,
            guard.queue.snapshot(),
            guard.stats.clone(),
        )
    };

    let active_route = cue
        .actions
        .iter()
        .find_map(|a| match a {
            director_protocol::DemoAction::OpenDemoModule { module } => {
                Some(module.tenant_path().to_string())
            }
            _ => None,
        })
        .unwrap_or_else(|| "/dashboard".to_string());

    let base_smile = match cue.emotion {
        AvatarEmotion::Friendly | AvatarEmotion::Enthusiastic => 0.42,
        AvatarEmotion::Understanding => 0.20,
        _ => 0.12,
    };

    // With a Deepgram key the audio is streamed after the cue packet; otherwise a short synthetic envelope.
    let streaming = api_key.is_some();
    let viseme_frames = if streaming {
        Vec::new()
    } else {
        let synth: Vec<i16> = (0..24_000)
            .map(|i| ((i as f32 * 0.09).sin() * 11_000.0) as i16)
            .collect();
        SpeechVisemeAnalyzer::new(flux_cfg.sample_rate).analyze(&synth, base_smile)
    };
    let flux_cfg_for_stream = flux_cfg.clone();
    let active_expression = explicit_expression
        .or_else(|| Some(default_expression_for_emotion(cue.emotion).to_string()));

    let packet = BroadcastTurnPacket {
        mode,
        voice_model: flux_cfg.model,
        voice_speed: flux_cfg.speed,
        voice_expressivity: flux_cfg.expressivity,
        active_expression,
        cue,
        active_route,
        viseme_frames,
        audio_wav_base64: None,
        pending_queue,
        stats: std::mem::take(&mut stats),
        turn_id: 0,
        streaming,
    };

    // The cue goes out first (same broadcast channel, so SSE clients see it before any chunk of this turn).
    let packet = {
        let mut guard = state.lock().await;
        guard.turn_seq += 1;
        guard.audible_kind = if is_question { TurnKind::Reply } else { TurnKind::Monologue };
        if !streaming {
            // no audio stream will report the end of this turn
            guard.speaking_until = Instant::now() + Duration::from_secs(2);
            if let Some(job) = job {
                finish_job(&mut guard, job);
            }
        }
        let mut packet = packet;
        packet.turn_id = guard.turn_seq;
        guard.last_packet = Some(packet.clone());
        if let Ok(serialized) = serde_json::to_string(&packet) {
            let _ = guard.event_tx.send(serialized);
        }
        packet
    };

    if let Some(key) = api_key {
        tokio::spawn(stream_turn_audio(
            Arc::clone(state),
            packet.turn_id,
            flux_cfg_for_stream,
            key,
            sentences,
            base_smile,
            job,
        ));
    }

    packet
}

/// Rolling memory of the live: the last 12 exchanges (viewer comments and show directions with Valentina's lines).
const CHAT_MEMORY_TURNS: usize = 24;
/// Turns stop at the first sentence end past these word counts, even if the model keeps going.
/// Replies can carry a short story when the viewer asks for one; monologue budgets come from `IdleDirection::max_words`.
const MAX_REPLY_WORDS: usize = 55;
/// Past this, the scripted line plays instead of waiting on a slow model.
const FIRST_SENTENCE_TIMEOUT: Duration = Duration::from_secs(12);
/// Breath between two of Valentina's turns (the next one's voice adds ~1 s of synthesis + pre-roll on top).
const TURN_GAP: Duration = Duration::from_millis(150);
/// Audio the browser buffers before playing a streamed turn (`STREAM_PREROLL_S` in web/js/avatar-stage.js).
const CLIENT_PREROLL: Duration = Duration::from_millis(300);

/// Puts a new job in charge of the show; an older job still generating its first sentence gives way.
fn start_job(guard: &mut AppState, kind: TurnKind) -> u64 {
    guard.job_seq += 1;
    guard.active_job = Some((guard.job_seq, kind));
    guard.job_seq
}

fn finish_job(guard: &mut AppState, job: u64) {
    if guard.active_job.is_some_and(|(id, _)| id == job) {
        guard.active_job = None;
    }
}

/// A new comment starts right away unless another answer is already being prepared. It replaces a monologue
/// (playing or prepared); if another viewer's answer is still playing, it waits for it inside `run_show_job`.
fn comment_can_start_now(guard: &AppState) -> bool {
    !matches!(guard.active_job, Some((_, TurnKind::Reply)))
}

/// Keeps the live going: answers queued comments first, otherwise (in automatic mode) Valentina carries the show.
/// The next job starts generating as soon as the previous one has streamed its audio, while that audio still plays,
/// so it is ready the moment she finishes (see the wait in `run_show_job`).
async fn run_director(state: Arc<Mutex<AppState>>) {
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    loop {
        tick.tick().await;
        let next = {
            let mut guard = state.lock().await;
            let idle = guard.active_job.is_none();
            if guard.mode == OperatingMode::Paused || !idle {
                None
            } else if let Some(item) = guard.queue.pop_next() {
                Some((start_job(&mut guard, TurnKind::Reply), ShowJob::Reply(item)))
            } else if guard.mode == OperatingMode::Automatic {
                Some((start_job(&mut guard, TurnKind::Monologue), ShowJob::Monologue))
            } else {
                None
            }
        };
        if let Some((job, show_job)) = next {
            tokio::spawn(run_show_job(Arc::clone(&state), job, show_job));
        }
    }
}

/// The model answered only the moderation sentinel (it may arrive split across deltas).
fn is_ignore_reply(reply: &str) -> bool {
    reply
        .trim_start_matches(|c: char| !c.is_alphabetic())
        .to_uppercase()
        .starts_with(IGNORE_SENTINEL)
}

/// Today's date in Peru (UTC-5), spelled out, so the model never invents what day it is.
fn peru_today() -> String {
    const DAYS: [&str; 7] = ["jueves", "viernes", "sábado", "domingo", "lunes", "martes", "miércoles"]; // 1970-01-01 was a Thursday
    const MONTHS: [&str; 12] = [
        "enero", "febrero", "marzo", "abril", "mayo", "junio", "julio", "agosto", "septiembre", "octubre", "noviembre", "diciembre",
    ];
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64) - 5 * 3600;
    let days = secs.div_euclid(86_400);
    // civil-from-days (H. Hinnant)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{} {} de {} de {}", DAYS[days.rem_euclid(7) as usize], day, MONTHS[(month - 1) as usize], year)
}

/// The cue (screen, scene, fallback line) and the LLM prompt for one job.
/// A prepared job: its cue (screen, scene, fallback line), the LLM prompt, the spoken word budget, and the quiet
/// moment to leave before it (monologues only: she "reads the chat" between her own lines).
struct JobPlan {
    cue: DirectorCue,
    prompt: String,
    max_words: usize,
    rest: Duration,
}

fn prepare_job(guard: &mut AppState, job: &ShowJob) -> JobPlan {
    match job {
        ShowJob::Reply(item) => JobPlan {
            cue: guard.responder.respond_to_question(item),
            prompt: format!("{}\n(Hoy es {} en Perú.)", viewer_turn_text(item), peru_today()),
            max_words: MAX_REPLY_WORDS,
            rest: Duration::ZERO,
        },
        ShowJob::Monologue => {
            let direction = guard.planner.next_direction();
            // after answering someone she picks up again sooner than after her own line
            let rest = match guard.audible_kind {
                TurnKind::Reply => guard.planner.rest_ms(2_500, 5_000),
                TurnKind::Monologue => guard.planner.rest_ms(6_000, 14_000),
            };
            let plan = |cue: DirectorCue, prompt: String| JobPlan {
                cue,
                prompt: format!("{prompt} Hoy es {} en Perú.", peru_today()),
                max_words: direction.max_words(),
                rest: Duration::from_millis(rest),
            };
            if direction.uses_module() {
                // only stories and tips advance the on-screen module rotation, so they show different modules
                let module = guard.responder.next_idle_segment();
                let prompt = idle_direction_text(&direction, &module.speech);
                return plan(module, prompt);
            }
            let prompt = idle_direction_text(&direction, "");
            let offer = matches!(direction, IdleDirection::Offer { .. });
            // free talk keeps the current screen; this line only plays if the model fails
            let cue = DirectorCue {
                viewer: None,
                intent: "idle_free_talk".into(),
                speech: "Cuéntenme en el chat qué negocio tienen y desde qué ciudad me ven. Y si quieren probar el sistema, escriban al WhatsApp 973 601 133: tienen descuento y un mes gratis.".into(),
                emotion: AvatarEmotion::Friendly,
                emotion_intensity: 0.8,
                gesture: AvatarGesture::OpenHandExplain,
                gaze: GazeTarget::Camera,
                scene: if offer { BroadcastScene::LeadCapture } else { BroadcastScene::Presenter },
                actions: Vec::new(),
                sales_stage: if offer { SalesStage::TrialInvitation } else { SalesStage::Discovery },
            };
            plan(cue, prompt)
        }
    }
}

/// Runs one show job with the LLM. The voice starts on the first complete sentence while the rest streams in; the
/// scripted line plays if the model fails or is slow; a comment the model flags is dropped silently. The mood tag
/// the model opens with drives the avatar's expression; demo screens and scenes stay deterministic.
async fn run_show_job(state: Arc<Mutex<AppState>>, job: u64, show_job: ShowJob) {
    let kind = match show_job {
        ShowJob::Reply(_) => TurnKind::Reply,
        ShowJob::Monologue => TurnKind::Monologue,
    };
    let is_question = kind == TurnKind::Reply;
    let (JobPlan { cue: scripted, prompt, max_words, rest }, backend, system, mut history) = {
        let mut guard = state.lock().await;
        (
            prepare_job(&mut guard, &show_job),
            guard.llm.clone(),
            Arc::clone(&guard.llm_system),
            guard.chat_memory.iter().cloned().collect::<Vec<_>>(),
        )
    };
    let viewer = match &show_job {
        ShowJob::Reply(item) => item.primary_viewer.clone(),
        ShowJob::Monologue => String::new(),
    };
    let Some(backend) = backend else {
        execute_turn(&state, scripted, is_question, None, Some(job)).await;
        return;
    };
    let user_turn = ChatTurn { role: "user", content: prompt };
    history.push(user_turn.clone());

    let started = Instant::now();
    let (delta_tx, mut deltas) = mpsc::unbounded_channel();
    let mut llm_task = {
        let (backend, system) = (backend.clone(), Arc::clone(&system));
        tokio::spawn(async move { llm::stream_reply(&backend, &system, &history, delta_tx).await })
    };
    let mut llm_finished = false;
    let mut mood = MoodTag::default();
    let mut chunker = SentenceChunker::default();
    let mut reply = String::new();

    enum Start {
        Speak(Vec<String>),
        Drop(&'static str),
        Fallback(String),
    }
    let deadline = tokio::time::Instant::now() + FIRST_SENTENCE_TIMEOUT;
    let start = loop {
        let next = tokio::time::timeout_at(deadline, deltas.recv()).await;
        if state.lock().await.job_seq != job {
            llm_task.abort(); // a newer job took over before this one started speaking
            return;
        }
        match next {
            Ok(Some(delta)) => {
                let text = mood.push(&delta);
                reply.push_str(&text);
                let pieces = chunker.push(&text);
                if is_ignore_reply(&reply) {
                    break if is_question { Start::Drop("rude comment") } else { Start::Fallback("model refused".into()) };
                }
                if !pieces.is_empty() {
                    break Start::Speak(pieces);
                }
            }
            Ok(None) => {
                let result = (&mut llm_task).await.unwrap_or_else(|e| Err(format!("LLM task failed: {e}")));
                llm_finished = true;
                let rest = mood.finish();
                reply.push_str(&rest);
                let mut pieces = chunker.push(&rest);
                pieces.extend(chunker.finish());
                break match result {
                    _ if is_ignore_reply(&reply) && is_question => Start::Drop("rude comment"),
                    Ok(()) if !pieces.is_empty() && !is_ignore_reply(&reply) => Start::Speak(pieces),
                    Ok(()) => Start::Fallback("empty answer".into()),
                    Err(e) => Start::Fallback(e),
                };
            }
            Err(_) => break Start::Fallback("first sentence timed out".into()),
        }
    };
    let first = match start {
        Start::Speak(pieces) if !pieces.first().is_some_and(|p| llm::is_foreign_script(p)) => pieces,
        Start::Speak(_) => {
            llm_task.abort();
            warn!(llm = %backend.label(), "LLM answered outside Spanish; using the scripted line");
            execute_turn(&state, scripted, is_question, None, Some(job)).await;
            return;
        }
        Start::Drop(why) => {
            llm_task.abort();
            info!(viewer = %viewer, why, "Not answering this comment");
            finish_job(&mut *state.lock().await, job);
            return;
        }
        Start::Fallback(why) => {
            llm_task.abort();
            warn!(llm = %backend.label(), why = %why, "LLM turn failed; using the scripted line");
            execute_turn(&state, scripted, is_question, None, Some(job)).await;
            return;
        }
    };

    let generated_ms = started.elapsed().as_millis() as u64;
    // Ready to speak. A comment interrupting a monologue goes on air now; anything else waits for the turn still
    // playing (it was generated ahead of time while that turn played).
    loop {
        let guard = state.lock().await;
        if guard.job_seq != job {
            drop(guard);
            llm_task.abort();
            return;
        }
        let interrupting = is_question && guard.audible_kind == TurnKind::Monologue;
        if interrupting || Instant::now() >= guard.speaking_until + TURN_GAP + rest {
            break;
        }
        drop(guard);
        tokio::time::sleep(Duration::from_millis(40)).await;
    }

    let (sentence_tx, sentence_rx) = mpsc::unbounded_channel();
    let mut spoken = String::new();
    let say = |piece: String, spoken: &mut String| -> bool {
        if llm::is_foreign_script(&piece) {
            warn!("LLM drifted out of Spanish; cutting the turn there");
            return false;
        }
        if !spoken.is_empty() {
            spoken.push(' ');
        }
        spoken.push_str(&piece);
        let ends_sentence = piece.ends_with(['.', '!', '?', '…', '"', '»']);
        let _ = sentence_tx.send(piece);
        // stop only at a real sentence end (never on "me dijo:"), with a hard ceiling for run-on answers
        let words = spoken.split_whitespace().count();
        !(words >= max_words && ends_sentence || words >= max_words + 30)
    };
    let mut keep_going = true;
    for piece in first {
        keep_going = keep_going && say(piece, &mut spoken);
    }

    let mut cue = scripted;
    cue.speech = spoken.clone();
    let expression = mood.mood.as_deref().and_then(|m| {
        let (emotion, gesture, gaze, _) = map_expression_preset(m)?;
        cue.emotion = emotion;
        if cue.actions.is_empty() {
            cue.gesture = gesture; // with a demo screen open she keeps pointing at it
            cue.gaze = gaze;
        }
        Some(m.to_string())
    });
    let packet = begin_turn(&state, cue, is_question, expression.clone(), sentence_rx, Some(job)).await;
    info!(
        turn_id = packet.turn_id,
        kind = ?kind,
        mood = expression.as_deref().unwrap_or("-"),
        llm = %backend.label(),
        first_sentence_ms = generated_ms,
        waited_for_previous_ms = started.elapsed().as_millis() as u64 - generated_ms,
        "Valentina started speaking"
    );

    if !llm_finished && keep_going {
        'stream: while let Some(delta) = deltas.recv().await {
            let text = mood.push(&delta);
            reply.push_str(&text);
            for piece in chunker.push(&text) {
                if !say(piece, &mut spoken) {
                    keep_going = false;
                    break 'stream;
                }
            }
            if state.lock().await.turn_seq != packet.turn_id {
                keep_going = false; // interrupted by a newer turn
                break;
            }
        }
        if keep_going {
            if let Ok(Err(err)) = (&mut llm_task).await {
                warn!(llm = %backend.label(), error = %err, "LLM stream ended with an error");
            }
            let rest = mood.finish();
            for piece in chunker.push(&rest).into_iter().chain(chunker.finish()) {
                if !say(piece, &mut spoken) {
                    break;
                }
            }
        }
    }
    llm_task.abort(); // stops a model that keeps talking past the word cap
    drop(sentence_tx);

    info!(
        turn_id = packet.turn_id,
        total_ms = started.elapsed().as_millis() as u64,
        words = spoken.split_whitespace().count(),
        text = %spoken,
        "Valentina turn text complete"
    );
    let mut guard = state.lock().await;
    guard.chat_memory.push_back(user_turn);
    guard.chat_memory.push_back(ChatTurn { role: "assistant", content: spoken });
    while guard.chat_memory.len() > CHAT_MEMORY_TURNS {
        guard.chat_memory.pop_front(); // pairs: memory always starts with a user turn
        guard.chat_memory.pop_front();
    }
}

/// Reads the verified knowledge base the LLM answers from.
fn load_knowledge_prompt() -> String {
    let docs: Vec<(&str, String)> = ["producto", "funcionalidades", "migracion_y_planes"]
        .into_iter()
        .filter_map(|name| match std::fs::read_to_string(format!("knowledge/{name}.md")) {
            Ok(body) => Some((name, body)),
            Err(e) => {
                warn!(file = name, error = %e, "Knowledge file missing; the LLM will not know its content");
                None
            }
        })
        .collect();
    let refs: Vec<(&str, &str)> = docs.iter().map(|(n, b)| (*n, b.as_str())).collect();
    build_llm_system_prompt(&refs)
}

/// Splits speech into sentences so each one can be synthesized concurrently.
fn split_sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        current.push(c);
        let boundary = matches!(c, '.' | '!' | '?' | '…' | ';')
            && chars.peek().map_or(true, |n| n.is_whitespace());
        if boundary {
            let s = current.trim();
            if !s.is_empty() {
                out.push(s.to_string());
            }
            current.clear();
        }
    }
    let s = current.trim();
    if !s.is_empty() {
        out.push(s.to_string());
    }
    out
}

/// Streams one Deepgram Flux REST synthesis: forwards PCM bytes as curl receives them.
async fn fetch_flux_pcm_stream(
    cfg: DeepgramFluxConfig,
    api_key: String,
    text: String,
    tx: mpsc::UnboundedSender<Result<Vec<u8>, String>>,
) {
    let payload = serde_json::json!({ "text": llm::for_voice(&text) }).to_string();
    let headers = [format!("Authorization: Token {api_key}"), "Content-Type: application/json".to_string()];
    let mut child = match llm::spawn_curl_post(&cfg.rest_url(), &headers, &payload, false).await {
        Ok(c) => c,
        Err(e) => {
            let _ = tx.send(Err(format!("Deepgram Flux: {e}")));
            return;
        }
    };
    let Some(mut stdout) = child.stdout.take() else {
        return;
    };
    let mut buf = vec![0_u8; 8192];
    loop {
        match stdout.read(&mut buf).await {
            Ok(0) => break,
            Ok(n) => {
                if tx.send(Ok(buf[..n].to_vec())).is_err() {
                    return; // turn superseded: dropping `child` kills curl
                }
            }
            Err(e) => {
                let _ = tx.send(Err(format!("Deepgram Flux read error: {e}")));
                return;
            }
        }
    }
    match child.wait_with_output().await {
        Ok(out) if !out.status.success() => {
            let _ = tx.send(Err(format!(
                "Deepgram Flux HTTP error: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            )));
        }
        Err(e) => {
            let _ = tx.send(Err(format!("curl wait failed: {e}")));
        }
        _ => {}
    }
}

/// Silence after a sentence, like a person taking a breath: longer after a question or a trailing "...".
fn pause_after(sentence: &str) -> Duration {
    let s = sentence.trim_end();
    let ms = if s.ends_with("...") || s.ends_with('…') {
        650
    } else if s.ends_with('?') {
        500
    } else if s.ends_with(['.', '!']) {
        320
    } else {
        140 // a clause cut at a comma: keep the flow
    };
    Duration::from_millis(ms)
}

/// Emit roughly every 250 ms of received audio.
const STREAM_CHUNK_MS: usize = 250;
/// Frames need this much audio after them: lip lead (2 frames) + closure detection span (10 frames) + margin.
const STREAM_LOOKAHEAD_FRAMES: usize = 14;
/// Audio before the emitted span that is re-analysed so loudness normalisation and smoothing settle.
const STREAM_CONTEXT_FRAMES: usize = 90;

/// Analyses `pcm` with trailing context and returns sentence frames `[from, to)` shifted to turn time.
fn analyze_span(
    analyzer: &SpeechVisemeAnalyzer,
    pcm: &[i16],
    hop: usize,
    from: usize,
    to: usize,
    turn_offset_samples: usize,
    sample_rate: usize,
    base_smile: f32,
) -> Vec<ArkitFrame> {
    if to <= from {
        return Vec::new();
    }
    let ctx = from.saturating_sub(STREAM_CONTEXT_FRAMES);
    let frames = analyzer.analyze(&pcm[(ctx * hop).min(pcm.len())..], base_smile);
    frames
        .into_iter()
        .enumerate()
        .filter_map(|(j, mut f)| {
            let idx = ctx + j;
            if idx < from || idx >= to {
                return None;
            }
            f.t_ms = ((turn_offset_samples + idx * hop) as u64 * 1000 / sample_rate as u64) as u32;
            Some(f)
        })
        .collect()
}

async fn broadcast_if_current(state: &Arc<Mutex<AppState>>, turn_id: u64, event: &AudioChunkEvent) -> bool {
    let guard = state.lock().await;
    if guard.turn_seq != turn_id {
        return false;
    }
    if let Ok(serialized) = serde_json::to_string(event) {
        let _ = guard.event_tx.send(serialized);
    }
    true
}

/// Synthesizes every sentence concurrently and streams them in order as `audio_chunk` SSE events,
/// so playback starts as soon as Deepgram returns the first few hundred milliseconds.
async fn stream_turn_audio(
    state: Arc<Mutex<AppState>>,
    turn_id: u64,
    cfg: DeepgramFluxConfig,
    api_key: String,
    mut sentences: mpsc::UnboundedReceiver<String>,
    base_smile: f32,
    job: Option<u64>,
) {
    let started = Instant::now();
    let mut first_audio_at: Option<Instant> = None;
    // Every sentence starts synthesizing as soon as it arrives; audio is emitted strictly in order.
    let (pending_tx, mut pending) = mpsc::unbounded_channel();
    {
        let (cfg, api_key) = (cfg.clone(), api_key.clone());
        tokio::spawn(async move {
            while let Some(sentence) = sentences.recv().await {
                let (tx, rx) = mpsc::unbounded_channel();
                tokio::spawn(fetch_flux_pcm_stream(cfg.clone(), api_key.clone(), sentence.clone(), tx));
                if pending_tx.send((sentence, rx)).is_err() {
                    break;
                }
            }
        });
    }

    let sample_rate = cfg.sample_rate.max(8_000) as usize;
    let hop = (sample_rate / 60).max(1);
    let chunk_samples = sample_rate * STREAM_CHUNK_MS / 1000;
    let analyzer = SpeechVisemeAnalyzer::new(cfg.sample_rate);
    let mut sentence_count = 0_usize;
    let mut turn_offset = 0_usize;
    let mut seq = 0_u32;
    let mut first_audio_logged = false;
    let mut subtitle = String::new();

    while let Some((sentence, mut rx)) = pending.recv().await {
        let index = sentence_count;
        sentence_count += 1;
        if !subtitle.is_empty() {
            subtitle.push(' ');
        }
        subtitle.push_str(&sentence);
        let mut sentence_subtitle = Some(subtitle.clone());
        let mut pcm: Vec<i16> = Vec::new();
        let mut odd_byte: Option<u8> = None;
        let mut sent_samples = 0_usize;
        let mut sent_frames = 0_usize;
        loop {
            let done = match rx.recv().await {
                Some(Ok(bytes)) => {
                    let mut it = bytes.into_iter();
                    if let Some(lo) = odd_byte.take() {
                        if let Some(hi) = it.next() {
                            pcm.push(i16::from_le_bytes([lo, hi]));
                        } else {
                            odd_byte = Some(lo);
                        }
                    }
                    let rest: Vec<u8> = it.collect();
                    let mut pairs = rest.chunks_exact(2);
                    pcm.extend(pairs.by_ref().map(|b| i16::from_le_bytes([b[0], b[1]])));
                    if let [b] = pairs.remainder() {
                        odd_byte = Some(*b);
                    }
                    false
                }
                Some(Err(err)) => {
                    warn!(error = %err, sentence = index, "Deepgram Flux sentence failed; skipping it");
                    true
                }
                None => true,
            };
            if done && !pcm.is_empty() {
                // a real breath after the sentence; the analyzer closes the mouth over it
                let pause = pause_after(&sentence).as_millis() as usize * sample_rate / 1000;
                pcm.extend(std::iter::repeat(0_i16).take(pause));
            }

            if !done && pcm.len() - sent_samples < chunk_samples {
                continue;
            }
            let frames_to = if done {
                pcm.len().div_ceil(hop)
            } else {
                (pcm.len() / hop).saturating_sub(STREAM_LOOKAHEAD_FRAMES)
            };
            let frames = analyze_span(
                &analyzer, &pcm, hop, sent_frames, frames_to, turn_offset, sample_rate, base_smile,
            );
            let bytes: Vec<u8> = pcm[sent_samples..].iter().flat_map(|s| s.to_le_bytes()).collect();
            let event = AudioChunkEvent {
                kind: "audio_chunk",
                turn_id,
                seq,
                sample_rate: cfg.sample_rate,
                pcm_base64: encode_base64(&bytes),
                frames,
                r#final: false,
                subtitle: sentence_subtitle.take(),
            };
            if !broadcast_if_current(&state, turn_id, &event).await {
                return; // superseded by a newer turn; dropping receivers cancels the remaining syntheses
            }
            if !first_audio_logged && !bytes.is_empty() {
                first_audio_logged = true;
                first_audio_at = Some(Instant::now());
                info!(turn_id, first_audio_ms = started.elapsed().as_millis() as u64, "First Valentina audio chunk streamed");
            }
            seq += 1;
            sent_samples = pcm.len();
            sent_frames = sent_frames.max(frames_to);
            if done {
                break;
            }
        }
        turn_offset += pcm.len();
    }

    let end = AudioChunkEvent {
        kind: "audio_chunk",
        turn_id,
        seq,
        sample_rate: cfg.sample_rate,
        pcm_base64: String::new(),
        frames: Vec::new(),
        r#final: true,
        subtitle: None,
    };
    if !broadcast_if_current(&state, turn_id, &end).await {
        return;
    }
    {
        let mut guard = state.lock().await;
        if guard.turn_seq == turn_id {
            // late joiners (/api/state, new SSE clients) see the whole answer
            if let Some(pkt) = guard.last_packet.as_mut() {
                pkt.cue.speech = subtitle.clone();
            }
            let audio = Duration::from_millis((turn_offset * 1000 / sample_rate) as u64);
            guard.speaking_until = first_audio_at.map_or_else(Instant::now, |t| t + CLIENT_PREROLL + audio);
        }
        if let Some(job) = job {
            finish_job(&mut guard, job);
        }
    }
    info!(
        turn_id,
        sentences = sentence_count,
        audio_ms = (turn_offset * 1000 / sample_rate) as u64,
        total_ms = started.elapsed().as_millis() as u64,
        model = %cfg.model,
        "Deepgram Flux Valentina turn streamed with 60fps ARKit visemes"
    );
}

#[derive(Debug, Deserialize)]
struct IncomingCommentRequest {
    username: String,
    text: String,
}

#[derive(Debug, Deserialize)]
struct ModeChangeRequest {
    mode: OperatingMode,
}

#[derive(Debug, Deserialize)]
struct ExpressionChangeRequest {
    expression: String,
    intensity: Option<f32>,
    speak_preview: Option<bool>,
}

/// Streams real-time `BroadcastTurnPacket` JSON frames over Server-Sent Events (`GET /api/events`).
async fn stream_sse_events(mut stream: TcpStream, state: Arc<Mutex<AppState>>) {
    let header = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-cache\r\nConnection: keep-alive\r\nAccess-Control-Allow-Origin: *\r\n\r\n";
    if stream.write_all(header.as_bytes()).await.is_err() {
        return;
    }

    let (initial_json, mut rx) = {
        let guard = state.lock().await;
        let json = guard
            .last_packet
            .as_ref()
            .and_then(|p| serde_json::to_string(p).ok());
        (json, guard.event_tx.subscribe())
    };

    if let Some(payload) = initial_json {
        let frame = format!("data: {payload}\n\n");
        if stream.write_all(frame.as_bytes()).await.is_err() {
            return;
        }
    }

    let mut keepalive = tokio::time::interval(Duration::from_secs(15));
    loop {
        tokio::select! {
            _ = keepalive.tick() => {
                if stream.write_all(b": keepalive\n\n").await.is_err() {
                    break;
                }
            }
            msg = rx.recv() => {
                match msg {
                    Ok(payload) => {
                        let frame = format!("data: {payload}\n\n");
                        if stream.write_all(frame.as_bytes()).await.is_err() {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    }
}

/// HTTP server serving the 3D Avatar Studio, frameless OBS `/stage`, static ES modules/GLB, SSE `/api/events`, and control APIs.
async fn handle_http_client(mut stream: TcpStream, state: Arc<Mutex<AppState>>) {
    let mut reader = BufReader::new(&mut stream);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).await.is_err() || request_line.is_empty() {
        return;
    }

    let parts: Vec<&str> = request_line.trim().split_whitespace().collect();
    if parts.len() < 2 {
        return;
    }
    let method = parts[0];
    let raw_target = parts[1];
    let clean_path = raw_target.split('?').next().unwrap_or(raw_target);

    let mut content_length = 0_usize;
    loop {
        let mut header_line = String::new();
        if reader.read_line(&mut header_line).await.is_err() || header_line.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = header_line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse::<usize>().unwrap_or(0);
            }
        }
    }

    let mut body_bytes = vec![0_u8; content_length];
    if content_length > 0 && reader.read_exact(&mut body_bytes).await.is_err() {
        return;
    }

    if method == "OPTIONS" {
        let resp = "HTTP/1.1 204 No Content\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type\r\n\r\n";
        let _ = stream.write_all(resp.as_bytes()).await;
        return;
    }

    if method == "GET" && clean_path == "/api/events" {
        drop(reader);
        stream_sse_events(stream, state).await;
        return;
    }

    match (method, clean_path) {
        ("GET", "/") | ("GET", "/index.html") => {
            match tokio::fs::read("web/index.html").await {
                Ok(bytes) => write_response(&mut stream, "200 OK", "text/html; charset=utf-8", &bytes).await,
                Err(_) => write_response(&mut stream, "404 Not Found", "text/plain", b"web/index.html not found").await,
            }
        }
        ("GET", "/stage") | ("GET", "/stage.html") => {
            match tokio::fs::read("web/stage.html").await {
                Ok(bytes) => write_response(&mut stream, "200 OK", "text/html; charset=utf-8", &bytes).await,
                Err(_) => write_response(&mut stream, "404 Not Found", "text/plain", b"web/stage.html not found").await,
            }
        }
        ("GET", _) if resolve_safe_web_path(clean_path).is_some() => {
            let file_path = resolve_safe_web_path(clean_path).unwrap();
            match tokio::fs::read(&file_path).await {
                Ok(bytes) => {
                    let mime = mime_type_for_path(&file_path);
                    write_response(&mut stream, "200 OK", mime, &bytes).await;
                }
                Err(_) => write_response(&mut stream, "404 Not Found", "text/plain", b"Asset not found").await,
            }
        }
        ("GET", "/api/state") => {
            let guard = state.lock().await;
            let body = if let Some(ref pkt) = guard.last_packet {
                serde_json::to_vec(pkt).unwrap_or_default()
            } else {
                serde_json::to_vec(&serde_json::json!({
                    "mode": guard.mode,
                    "voice_model": guard.flux_config.model,
                    "voice_speed": guard.flux_config.speed,
                    "voice_expressivity": guard.flux_config.expressivity,
                    "pending_queue": guard.queue.snapshot(),
                    "stats": guard.stats,
                }))
                .unwrap_or_default()
            };
            write_response(&mut stream, "200 OK", "application/json", &body).await;
        }
        ("POST", "/api/expression") => {
            let Ok(req) = serde_json::from_slice::<ExpressionChangeRequest>(&body_bytes) else {
                write_response(&mut stream, "400 Bad Request", "application/json", b"{\"error\":\"invalid JSON\"}").await;
                return;
            };
            let Some((emotion, gesture, gaze, preview_text)) = map_expression_preset(&req.expression) else {
                write_response(&mut stream, "400 Bad Request", "application/json", b"{\"error\":\"unknown expression preset\"}").await;
                return;
            };
            let intensity = req.intensity.unwrap_or(0.85).clamp(0.0, 1.0);
            let speak_preview = req.speak_preview.unwrap_or(false);
            let expr_key = req.expression.trim().to_ascii_lowercase();

            if speak_preview {
                let mut cue = {
                    let guard = state.lock().await;
                    guard
                        .last_packet
                        .as_ref()
                        .map(|p| p.cue.clone())
                        .unwrap_or_else(|| DirectorCue {
                            viewer: None,
                            intent: "expression_preview".into(),
                            speech: preview_text.to_string(),
                            emotion,
                            emotion_intensity: intensity,
                            gesture,
                            gaze,
                            scene: director_protocol::BroadcastScene::Presenter,
                            actions: vec![],
                            sales_stage: director_protocol::SalesStage::Discovery,
                        })
                };
                cue.speech = preview_text.to_string();
                cue.emotion = emotion;
                cue.emotion_intensity = intensity;
                cue.gesture = gesture;
                cue.gaze = gaze;

                let pkt = execute_turn(&state, cue, false, Some(expr_key), None).await;
                let out = serde_json::to_vec(&pkt).unwrap_or_default();
                write_response(&mut stream, "200 OK", "application/json", &out).await;
            } else {
                let updated = {
                    let mut guard = state.lock().await;
                    let mut pkt = guard.last_packet.clone().unwrap_or_else(|| BroadcastTurnPacket {
                        mode: guard.mode,
                        voice_model: guard.flux_config.model.clone(),
                        voice_speed: guard.flux_config.speed,
                        voice_expressivity: guard.flux_config.expressivity,
                        active_expression: Some(expr_key.clone()),
                        cue: DirectorCue {
                            viewer: None,
                            intent: "expression_update".into(),
                            speech: preview_text.to_string(),
                            emotion,
                            emotion_intensity: intensity,
                            gesture,
                            gaze,
                            scene: director_protocol::BroadcastScene::Presenter,
                            actions: vec![],
                            sales_stage: director_protocol::SalesStage::Discovery,
                        },
                        active_route: "/dashboard".to_string(),
                        viseme_frames: vec![],
                        audio_wav_base64: None,
                        pending_queue: guard.queue.snapshot(),
                        stats: guard.stats.clone(),
                        turn_id: 0,
                        streaming: false,
                    });
                    pkt.active_expression = Some(expr_key);
                    pkt.cue.emotion = emotion;
                    pkt.cue.emotion_intensity = intensity;
                    pkt.cue.gesture = gesture;
                    pkt.cue.gaze = gaze;
                    pkt.audio_wav_base64 = None;
                    pkt.viseme_frames.clear();
                    pkt.streaming = false;
                    guard.last_packet = Some(pkt.clone());
                    if let Ok(serialized) = serde_json::to_string(&pkt) {
                        let _ = guard.event_tx.send(serialized);
                    }
                    pkt
                };
                let out = serde_json::to_vec(&updated).unwrap_or_default();
                write_response(&mut stream, "200 OK", "application/json", &out).await;
            }
        }
        ("POST", "/api/comment") => {
            if let Ok(req) = serde_json::from_slice::<IncomingCommentRequest>(&body_bytes) {
                let accepted = {
                    let mut guard = state.lock().await;
                    let comment_id = format!("c-{}", guard.stats.questions_answered + 1);
                    guard.queue.push_comment(LiveComment {
                        id: comment_id,
                        username: req.username,
                        text: req.text,
                        timestamp_ms: 0,
                    })
                };
                if !accepted {
                    let err_body = serde_json::to_vec(&serde_json::json!({
                        "accepted": false,
                        "reason": "Blocked by prompt-injection / moderation filter or queue capacity"
                    }))
                    .unwrap_or_default();
                    write_response(&mut stream, "400 Bad Request", "application/json", &err_body).await;
                    return;
                }

                // The answer streams over SSE; the request returns at once. A comment interrupts a monologue,
                // but waits (queued) while Valentina answers someone else; the director picks it up next.
                let (start, queued) = {
                    let mut guard = state.lock().await;
                    let start = if guard.mode != OperatingMode::Paused && comment_can_start_now(&guard) {
                        guard.queue.pop_next().map(|item| (start_job(&mut guard, TurnKind::Reply), item))
                    } else {
                        None
                    };
                    (start, guard.queue.len())
                };
                let answering = start.is_some();
                if let Some((job, item)) = start {
                    tokio::spawn(run_show_job(Arc::clone(&state), job, ShowJob::Reply(item)));
                }
                let out = serde_json::to_vec(&serde_json::json!({
                    "accepted": true,
                    "answering": answering,
                    "queued": queued,
                }))
                .unwrap_or_default();
                write_response(&mut stream, "200 OK", "application/json", &out).await;
            } else {
                write_response(&mut stream, "400 Bad Request", "application/json", b"{\"error\":\"invalid JSON\"}").await;
            }
        }
        ("POST", "/api/next-turn") => {
            // operator skip: start the next comment, or a new monologue, right now
            let (job, show_job) = {
                let mut guard = state.lock().await;
                match guard.queue.pop_next() {
                    Some(item) => (start_job(&mut guard, TurnKind::Reply), ShowJob::Reply(item)),
                    None => (start_job(&mut guard, TurnKind::Monologue), ShowJob::Monologue),
                }
            };
            tokio::spawn(run_show_job(Arc::clone(&state), job, show_job));
            write_response(&mut stream, "200 OK", "application/json", b"{\"accepted\":true}").await;
        }
        ("POST", "/api/mode") => {
            if let Ok(req) = serde_json::from_slice::<ModeChangeRequest>(&body_bytes) {
                let updated = {
                    let mut guard = state.lock().await;
                    guard.mode = req.mode;
                    if let Some(ref mut pkt) = guard.last_packet {
                        pkt.mode = req.mode;
                        pkt.audio_wav_base64 = None;
                        pkt.viseme_frames.clear();
                        if let Ok(serialized) = serde_json::to_string(pkt) {
                            let _ = guard.event_tx.send(serialized);
                        }
                    }
                    serde_json::json!({ "mode": guard.mode })
                };
                let out = serde_json::to_vec(&updated).unwrap_or_default();
                write_response(&mut stream, "200 OK", "application/json", &out).await;
            } else {
                write_response(&mut stream, "400 Bad Request", "application/json", b"{\"error\":\"invalid mode\"}").await;
            }
        }
        _ => {
            write_response(&mut stream, "404 Not Found", "application/json", b"{\"error\":\"not found\"}").await;
        }
    }
}

async fn write_response(stream: &mut TcpStream, status: &str, content_type: &str, body: &[u8]) {
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n",
        body.len()
    );
    if let Err(e) = stream.write_all(header.as_bytes()).await {
        error!(error = %e, "Failed writing HTTP header");
        return;
    }
    let _ = stream.write_all(body).await;
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt().with_env_filter("info").init();

    load_dotenv(Path::new(".env"));

    let mut flux_config = DeepgramFluxConfig::default();
    if let Ok(model) = env::var("DEEPGRAM_VOICE_MODEL") {
        if !model.trim().is_empty() {
            flux_config.model = model;
        }
    }
    if let Ok(speed_str) = env::var("DEEPGRAM_VOICE_SPEED") {
        if let Ok(speed) = speed_str.trim().parse::<f32>() {
            flux_config.speed = speed;
        }
    }
    if let Ok(exp_str) = env::var("DEEPGRAM_VOICE_EXPRESSIVITY") {
        if let Ok(exp) = exp_str.trim().parse::<i8>() {
            flux_config.expressivity = exp;
        }
    }
    flux_config = flux_config.sanitized();
    let deepgram_api_key = env::var("DEEPGRAM_API_KEY").ok().filter(|k| !k.is_empty());

    let llm_backend = LlmBackend::from_env();
    let llm_system = Arc::new(load_knowledge_prompt());
    match &llm_backend {
        Some(b) => info!(llm = %b.label(), system_prompt_chars = llm_system.len(), "Free-form replies enabled"),
        None => info!("LLM_PROVIDER=rules: scripted replies only"),
    }
    if let Some(backend) = llm_backend.clone() {
        let system = Arc::clone(&llm_system);
        tokio::spawn(async move {
            let t = Instant::now();
            match llm::warm_up(&backend, &system).await {
                Ok(()) => info!(llm = %backend.label(), ms = t.elapsed().as_millis() as u64, "LLM ready (model and prompt cache warm)"),
                Err(e) => warn!(llm = %backend.label(), error = %e, "LLM warm-up failed; replies fall back to scripted answers"),
            }
        });
    }

    let (event_tx, _) = broadcast::channel(1024);
    let state = Arc::new(Mutex::new(AppState {
        mode: OperatingMode::Automatic,
        flux_config: flux_config.clone(),
        deepgram_api_key,
        queue: LiveEventQueue::new(200),
        responder: ConsultativeResponder::new(),
        last_packet: None,
        stats: BroadcastStats::default(),
        event_tx,
        turn_seq: 0,
        llm: llm_backend,
        llm_system,
        chat_memory: VecDeque::new(),
        job_seq: 0,
        active_job: None,
        speaking_until: Instant::now(),
        audible_kind: TurnKind::Monologue,
        planner: ShowPlanner::new(
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(7, |d| d.as_nanos() as u64),
        ),
    }));

    info!(
        voice_model = %flux_config.model,
        speed = flux_config.speed,
        expressivity = flux_config.expressivity,
        "Valentina voice configured"
    );
    if env::args().any(|a| a == "--once") {
        return;
    }
    // the show never goes silent: comments first, otherwise Valentina carries the live
    tokio::spawn(run_director(Arc::clone(&state)));

    let bind_addr = env::var("ORCHESTRATOR_BIND").unwrap_or_else(|_| "127.0.0.1:7878".to_string());
    let listener = TcpListener::bind(&bind_addr)
        .await
        .expect("failed to bind orchestrator HTTP port");
    info!(address = %bind_addr, "Valentina AI Presenter Studio & Control Center listening");

    loop {
        match listener.accept().await {
            Ok((stream, _)) => {
                let st = Arc::clone(&state);
                tokio::spawn(async move {
                    handle_http_client(stream, st).await;
                });
            }
            Err(e) => error!(error = %e, "TCP accept error"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pauses_longer_after_questions_and_ellipses() {
        assert!(pause_after("¿Y tú?") > pause_after("Listo."));
        assert!(pause_after("Bueno...") > pause_after("¿Y tú?"));
        assert!(pause_after("mira,") < pause_after("Listo."));
    }

    #[test]
    fn spells_todays_date_in_spanish() {
        let today = peru_today();
        eprintln!("peru_today = {today}");
        assert!(today.contains(" de 20"), "{today}");
        assert!(["lunes", "martes", "miércoles", "jueves", "viernes", "sábado", "domingo"].iter().any(|d| today.starts_with(d)));
    }

    #[test]
    fn splits_speech_into_sentences_for_parallel_synthesis() {
        assert_eq!(
            split_sentences("Hola Carlos. ¿Cuántos usuarios? Son 99 soles al mes; sin límite"),
            vec!["Hola Carlos.", "¿Cuántos usuarios?", "Son 99 soles al mes;", "sin límite"]
        );
        assert_eq!(split_sentences("Versión 4.5 lista."), vec!["Versión 4.5 lista."]);
        assert!(split_sentences("   ").is_empty());
    }

    #[test]
    fn maps_all_six_spanish_expression_presets() {
        for key in ["alegre", "pensativa", "sorprendida", "confiada", "preocupada", "carismatica"] {
            assert!(map_expression_preset(key).is_some(), "missing preset {key}");
        }
        assert!(map_expression_preset("invalid").is_none());
    }

    #[test]
    fn sanitizes_static_web_paths_against_traversal() {
        assert_eq!(
            resolve_safe_web_path("/assets/valentina_avatar.glb?v=1"),
            Some(PathBuf::from("web/assets/valentina_avatar.glb"))
        );
        assert_eq!(
            resolve_safe_web_path("/vendor/three/build/three.module.js"),
            Some(PathBuf::from("web/vendor/three/build/three.module.js"))
        );
        assert!(resolve_safe_web_path("/assets/../../.env").is_none());
        assert!(resolve_safe_web_path("/.env").is_none());
        assert!(resolve_safe_web_path("/crates/orchestrator/src/main.rs").is_none());
    }
}
