//! Valentina live orchestrator: HTTP/SSE control surface, Deepgram Flux TTS streaming, 60 FPS ARKit viseme
//! generation, the avatar/dashboard event bus and the cognitive agent loop.
//!
//! The director no longer decides what Valentina says. It owns the technical execution (audio, visemes, demo routes,
//! operator commands) while [`agent`] runs the perception -> decision -> action -> memory loop that decides **what to do
//! next**, one validated decision frame per turn.

pub mod agent;
pub mod llm;
pub mod settings;

use agent::{AgentEvent, AgentRuntime, AgentTelemetry};
use cognitive_core::prompt::{build_system_prompt, CommercialConfig};
use cognitive_core::scheduler::SchedulerConfig;
use cognitive_core::timeutil::unix_now;
use commercial_brain::{ConsultativeResponder, LiveComment, LiveEventQueue, QueuedQuestion};
use director_protocol::{
    AvatarEmotion, AvatarGesture, BroadcastScene, DirectorCue, GazeTarget, SalesStage,
};
use llm::{LlmBackend, ReasoningEffort};
use serde::{Deserialize, Serialize};
use settings::{RuntimeSettings, SettingsUpdate};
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

impl OperatingMode {
    pub const fn label_es(self) -> &'static str {
        match self {
            Self::Automatic => "automático",
            Self::Manual => "manual",
            Self::Paused => "pausado",
        }
    }
}

/// What the scheduler is currently allowed to do with a comment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnKind {
    Reply,
    Monologue,
}

/// Complete broadcast telemetry and state snapshot served to the Control Dashboard, the SSE stream and the 3D renderer.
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
    /// Operational telemetry of the cognitive loop (intent, memory, tokens, provider state).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentTelemetry>,
    /// Screen event that already carried this turn's route and live actions to the portal mirror (it must not run
    /// them a second time).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen_seq: Option<u64>,
}

/// Longest the voice waits for the portal mirror to show the turn's new screen (pages are usable in ~0.2-0.6 s).
const SCREEN_WAIT: Duration = Duration::from_millis(1500);
/// A mirror that has not reported for this long is treated as stopped: the voice no longer waits for it.
const MIRROR_STALE: Duration = Duration::from_secs(90);
/// Live action results kept for the perception (the latest steps of the demo on screen).
const SCREEN_FACTS: usize = 6;
/// Longest the next decision waits for the result of a live action still running on screen.
pub const ACTION_RESULT_WAIT: Duration = Duration::from_secs(20);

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
    pub decisions: u64,
    pub silences: u64,
    pub llm_failures: u64,
    pub commercial_mentions: u64,
}

/// Audio bookkeeping of the turn being played, used to cut a monologue at a sentence boundary instead of mid-word.
#[derive(Debug, Clone)]
pub struct TurnAudio {
    pub turn_id: u64,
    /// When the first PCM chunk reached the clients (None until then).
    pub first_audio_at: Option<Instant>,
    /// End of each synthesized sentence, in milliseconds from the start of the turn.
    pub sentence_ends_ms: Vec<u64>,
    /// True when the turn is an explanation/demo worth not interrupting for a greeting.
    pub useful: bool,
}

pub struct AppState {
    pub mode: OperatingMode,
    pub flux_config: DeepgramFluxConfig,
    pub deepgram_api_key: Option<String>,
    pub queue: LiveEventQueue,
    /// Deterministic, verified answers used only as contingency when the model fails.
    pub responder: ConsultativeResponder,
    pub last_packet: Option<BroadcastTurnPacket>,
    pub stats: BroadcastStats,
    pub event_tx: broadcast::Sender<String>,
    /// Id of the turn currently allowed to stream audio; a new turn supersedes (and cancels) the previous one.
    pub turn_seq: u64,
    /// Free-form decision model; `None` keeps the scripted contingencies.
    pub llm: Option<LlmBackend>,
    /// Static persona + rules + protocol + `knowledge/` (byte-stable so providers reuse its cache).
    pub llm_system: Arc<String>,
    /// Bumped per show job; a newer job cancels an older one still waiting for its first sentence.
    pub job_seq: u64,
    /// The turn whose audio is streaming (set when it starts speaking, cleared by `finish_job`).
    pub active_job: Option<(u64, TurnKind)>,
    /// A decision is being generated (perception -> model -> first sentence) but is not speaking yet.
    pub deciding: bool,
    /// What kind of turn is being prepared (a comment may preempt a prepared monologue).
    pub deciding_kind: Option<TurnKind>,
    /// When the last streamed turn finishes playing on the clients (estimate).
    pub speaking_until: Instant,
    /// Kind of the turn currently heard.
    pub audible_kind: TurnKind,
    /// Cognitive runtime: memory, scheduler, agent state, provider health and telemetry.
    pub agent: AgentRuntime,
    /// Wakes the agent loop on comments, operator commands and turn completions.
    pub agent_tx: Option<mpsc::UnboundedSender<AgentEvent>>,
    /// Sentence boundaries of the turn being played.
    pub turn_audio: Option<TurnAudio>,
    pub live_started_unix: u64,
    /// Operator-tunable overrides persisted in `.valentina/config.json`.
    pub settings: RuntimeSettings,
    pub settings_path: std::path::PathBuf,
    /// Effective reasoning override (settings or `LLM_REASONING`); `None` keeps the per-decision heuristic.
    pub reasoning: Option<ReasoningEffort>,
    /// Demo route currently requested by the show (agent decision or operator).
    pub demo_route: String,
    /// Screen handshake with the portal mirror: sequence of the last screen sent, the last one it reported ready,
    /// and when it last reported (a mirror that has not reported recently is not waited for).
    pub screen_seq: u64,
    pub screen_ready: tokio::sync::watch::Sender<u64>,
    pub mirror_seen: Option<Instant>,
    /// What the latest live actions really did on screen, as the mirror read it back (newest last).
    pub screen_facts: std::collections::VecDeque<(u64, String)>,
    /// Screen event whose live actions are still running (seq, sent at): the next decision waits for their result.
    pub pending_action: Option<(u64, Instant)>,
    /// Short-lived cache of the provider model catalogs (configuration page).
    pub models_cache: std::collections::HashMap<String, (Instant, serde_json::Value)>,
}

impl AppState {
    /// Records which demo route is on screen (agent decision or operator command).
    pub fn set_demo_route(&mut self, route: &str) {
        if self.demo_route != route {
            self.agent.state.route_since_unix = Some(cognitive_core::timeutil::unix_now());
        }
        self.demo_route = route.to_string();
        if let Some(packet) = self.last_packet.as_mut() {
            packet.active_route = route.to_string();
        }
    }

    pub fn notify_agent(&self, event: AgentEvent) {
        if let Some(tx) = &self.agent_tx {
            let _ = tx.send(event);
        }
    }

    /// Next sentence boundary of the turn being played, if any.
    pub fn next_sentence_boundary(&self, now: Instant) -> Option<Instant> {
        let audio = self.turn_audio.as_ref()?;
        let first = audio.first_audio_at?;
        audio
            .sentence_ends_ms
            .iter()
            .map(|end_ms| first + Duration::from_millis(*end_ms))
            .find(|at| *at > now)
    }
}

/// Voice configuration derived from the environment (operator overrides are applied on top by the settings page).
fn flux_config_from_env() -> DeepgramFluxConfig {
    let mut config = DeepgramFluxConfig::default();
    if let Ok(model) = env::var("DEEPGRAM_VOICE_MODEL") {
        if !model.trim().is_empty() {
            config.model = model;
        }
    }
    if let Ok(speed) = env::var("DEEPGRAM_VOICE_SPEED") {
        if let Ok(value) = speed.trim().parse::<f32>() {
            config.speed = value;
        }
    }
    if let Ok(expressivity) = env::var("DEEPGRAM_VOICE_EXPRESSIVITY") {
        if let Ok(value) = expressivity.trim().parse::<i8>() {
            config.expressivity = value;
        }
    }
    if let Some(endpoint) = env::var("DEEPGRAM_TTS_ENDPOINT")
        .ok()
        .filter(|value| value.starts_with("https://"))
    {
        config.rest_endpoint = endpoint;
    }
    if let Some(endpoint) = env::var("DEEPGRAM_TTS_WS_ENDPOINT")
        .ok()
        .filter(|value| value.starts_with("wss://"))
    {
        config.ws_endpoint = endpoint;
    }
    config.sanitized()
}

/// Reads one query-string parameter from the raw request target.
fn query_param(raw_target: &str, key: &str) -> Option<String> {
    let query = raw_target.split_once('?')?.1;
    query.split('&').find_map(|pair| {
        let (name, value) = pair.split_once('=')?;
        if name != key {
            return None;
        }
        let decoded = value.replace('+', " ");
        Some(decoded.replace("%20", " "))
    })
}

/// Demo billing-system base URL used by the live browser panel and the operator links.
fn demo_base_url() -> String {
    env::var("DEMO_APP_BASE_URL")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| value.starts_with("http://") || value.starts_with("https://"))
        .unwrap_or_else(|| "http://net.localhost:8080".to_string())
        .trim_end_matches('/')
        .to_string()
}

/// Live MJPEG mirror of the demo portal (`demo-agent-ts/mirror.ts`), shown when the portal cannot be embedded.
fn demo_mirror_url() -> String {
    env::var("DEMO_MIRROR_URL")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| value.starts_with("http://") || value.starts_with("https://"))
        .unwrap_or_else(|| "http://127.0.0.1:7879".to_string())
        .trim_end_matches('/')
        .to_string()
}

/// Starts the portal mirror (`demo-agent-ts/mirror.ts`) next to the orchestrator so the live page shows the portal
/// without a manual step. Skipped when `DEMO_MIRROR_AUTOSTART=0`, when `DEMO_MIRROR_URL` points elsewhere than
/// this machine, when dependencies are not installed or when something already listens on the mirror port.
async fn spawn_portal_mirror() -> Option<tokio::process::Child> {
    if env::var("DEMO_MIRROR_AUTOSTART").is_ok_and(|v| v.trim() == "0") {
        return None;
    }
    let url = demo_mirror_url();
    let local_port = ["http://127.0.0.1:", "http://localhost:"]
        .iter()
        .find_map(|prefix| url.strip_prefix(prefix))
        .and_then(|port| port.parse::<u16>().ok());
    let Some(port) = local_port else {
        info!(mirror = %url, "Portal mirror is external; not starting a local one");
        return None;
    };
    let dir = env::var("DEMO_AGENT_DIR").unwrap_or_else(|_| "demo-agent-ts".to_string());
    if !std::path::Path::new(&dir).join("node_modules").is_dir() {
        warn!(dir = %dir, "Portal mirror not started: run `npm --prefix {dir} install` first");
        return None;
    }
    if TcpStream::connect(("127.0.0.1", port)).await.is_ok() {
        info!(port, "Portal mirror already running");
        return None;
    }
    let log_path = env::var("DEMO_MIRROR_LOG").unwrap_or_else(|_| ".valentina/mirror.log".to_string());
    let log = std::fs::OpenOptions::new().create(true).append(true).open(&log_path).ok()?;
    let log_err = log.try_clone().ok()?;
    match tokio::process::Command::new("node")
        .arg("mirror.ts")
        .current_dir(&dir)
        .env("DEMO_MIRROR_PORT", port.to_string())
        .stdin(std::process::Stdio::null())
        .stdout(log)
        .stderr(log_err)
        .kill_on_drop(true)
        .spawn()
    {
        Ok(child) => {
            info!(port, log = %log_path, "Portal mirror started");
            Some(child)
        }
        Err(e) => {
            warn!(error = %e, "Portal mirror failed to start (is `node` on PATH?)");
            None
        }
    }
}

/// Whether the demo portal allows being embedded in the live page. Laravel sends `X-Frame-Options: SAMEORIGIN`,
/// which makes a cross-origin iframe render blank: the page then shows the live mirror instead.
async fn demo_embeddability() -> serde_json::Value {
    let url = demo_base_url();
    let mirror = demo_mirror_url();
    let output = tokio::process::Command::new("curl")
        .args(["-sSI", "--max-time", "3", &url])
        .stdin(std::process::Stdio::null())
        .output()
        .await;
    match output {
        Ok(output) => {
            let headers = String::from_utf8_lossy(&output.stdout).to_lowercase();
            let frame_option = headers
                .lines()
                .find(|line| line.starts_with("x-frame-options:"))
                .map(|line| line.trim().to_string());
            let csp_blocks = headers
                .lines()
                .find(|line| line.starts_with("content-security-policy:"))
                .is_some_and(|line| line.contains("frame-ancestors"));
            let embeddable = frame_option.is_none() && !csp_blocks;
            serde_json::json!({
                "url": url,
                "mirror": mirror,
                "reachable": output.status.success() || !output.stdout.is_empty(),
                "embeddable": embeddable,
                "frame_option": frame_option,
                "reason": if embeddable { None } else { Some("El portal envía X-Frame-Options/CSP y no permite vista embebida.") },
            })
        }
        Err(error) => serde_json::json!({
            "url": url,
            "mirror": mirror,
            "reachable": false,
            "embeddable": false,
            "frame_option": serde_json::Value::Null,
            "reason": format!("No se pudo contactar el portal: {error}"),
        }),
    }
}

/// Provider key of the active backend, for the configuration page (`opencode`, `anthropic`, `ollama`, `rules`).
fn provider_key(label: &str) -> &'static str {
    if label.starts_with("opencode/") {
        "opencode"
    } else if label.starts_with("anthropic/") {
        "anthropic"
    } else if label.starts_with("ollama/") {
        "ollama"
    } else if label.starts_with("openai-compatible/") {
        "openai-compatible"
    } else {
        "rules"
    }
}

/// Effective configuration served to the operator page: live values, available providers and credential presence
/// (never the secrets themselves).
fn config_snapshot(state: &mut AppState) -> serde_json::Value {
    let now = Instant::now();
    let scheduler_snapshot = state.agent.scheduler.snapshot(now);
    let scheduler = state.agent.scheduler.config().clone();
    let provider_label = state
        .llm
        .as_ref()
        .map(LlmBackend::label)
        .unwrap_or_else(|| "rules".to_string());
    let models: std::collections::HashMap<&'static str, String> =
        LlmBackend::provider_models().into_iter().collect();
    let providers: Vec<serde_json::Value> = LlmBackend::provider_statuses()
        .into_iter()
        .map(|(name, configured)| {
            serde_json::json!({
                "name": name,
                "configured": configured,
                "default_model": models.get(name).cloned().unwrap_or_default(),
            })
        })
        .collect();
    let configured = |name: &str| {
        providers
            .iter()
            .find(|provider| provider["name"] == name)
            .is_some_and(|provider| provider["configured"].as_bool().unwrap_or(false))
    };
    serde_json::json!({
        "settings": state.settings,
        "effective": {
            "provider": {
                "selected": provider_key(&provider_label),
                "label": provider_label,
                "state": state.agent.provider.state.label_es(),
            },
            "reasoning": state.reasoning.map(|effort| effort.code()).unwrap_or("auto"),
            "voice": {
                "model": state.flux_config.model,
                "speed": state.flux_config.speed,
                "expressivity": state.flux_config.expressivity,
                "rest_endpoint": state.flux_config.rest_endpoint,
                "ws_endpoint": state.flux_config.ws_endpoint,
            },
            "pacing": {
                "idle_min_secs": scheduler.idle_min.as_secs_f64(),
                "idle_max_secs": scheduler.idle_max.as_secs_f64(),
                "max_consecutive": scheduler.max_consecutive,
                "silence_hold_secs": scheduler.silence_hold.as_secs_f64(),
                "commercial_cooldown_secs": scheduler.commercial_cooldown.as_secs(),
            },
            "limits": {
                "llm_calls_per_min": scheduler.llm_calls_per_min,
                "token_budget_hour": scheduler.token_budget_per_hour,
                "calls_last_minute": scheduler_snapshot.calls_last_minute,
                "tokens_last_hour": scheduler_snapshot.tokens_last_hour,
            },
        },
        "providers": providers,
        "secrets": {
            "deepgram": env::var("DEEPGRAM_API_KEY").is_ok_and(|value| !value.trim().is_empty()),
            "opencode": configured("opencode"),
            "anthropic": configured("anthropic"),
        },
        "paths": {
            "settings": state.settings_path.display().to_string(),
            "memory": env::var("VALENTINA_MEMORY_PATH").unwrap_or_else(|_| ".valentina/memory.json".to_string()),
        },
    })
}

/// Loads `.env` from the current directory (public for the offline evaluation binaries).
pub fn load_environment() {
    load_dotenv(Path::new(".env"));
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
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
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
pub fn default_expression_for_emotion(emotion: AvatarEmotion) -> &'static str {
    match emotion {
        AvatarEmotion::Enthusiastic => "alegre",
        AvatarEmotion::Thoughtful => "pensativa",
        AvatarEmotion::Surprised => "sorprendida",
        AvatarEmotion::Attentive => "confiada",
        AvatarEmotion::Understanding => "preocupada",
        AvatarEmotion::Friendly => "carismatica",
    }
}

/// Maps the operator-facing pages to their HTML file (`/` live studio, `/config` controls, `/stage` OBS).
pub fn html_page(path: &str) -> Option<&'static str> {
    match path.split('?').next().unwrap_or(path) {
        "/" | "/index.html" => Some("web/index.html"),
        "/config" | "/config.html" => Some("web/config.html"),
        "/stage" | "/stage.html" => Some("web/stage.html"),
        _ => None,
    }
}

/// Demo routes the operator may force from the configuration page (same whitelist the model can request).
pub fn is_allowed_demo_route(route: &str) -> bool {
    use director_protocol::DemoModule;
    const MODULES: [DemoModule; 15] = [
        DemoModule::Dashboard,
        DemoModule::NewInvoice,
        DemoModule::DocumentsList,
        DemoModule::Pos,
        DemoModule::CashRegister,
        DemoModule::ProductsMigration,
        DemoModule::CustomersSunat,
        DemoModule::InventoryKardex,
        DemoModule::PurchasesSunat,
        DemoModule::TreasuryCompliance,
        DemoModule::SireAccounting,
        DemoModule::QuotationsRecurring,
        DemoModule::WaybillsGre,
        DemoModule::HotelsVertical,
        DemoModule::EcommerceStore,
    ];
    let clean = route.split('?').next().unwrap_or(route);
    clean == "/dashboard"
        || MODULES.iter().any(|module| module.tenant_path() == clean)
        || portal_catalog().contains(clean)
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

/// Splits speech into sentences so each one can be synthesized concurrently.
fn split_sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        current.push(c);
        let boundary = matches!(c, '.' | '!' | '?' | '…' | ';')
            && chars.peek().is_none_or(|n| n.is_whitespace());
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

/// Allocates the next job id; a newer job cancels an older one still generating its first sentence.
pub(crate) fn start_job(guard: &mut AppState) -> u64 {
    guard.job_seq += 1;
    guard.job_seq
}

pub(crate) fn finish_job(guard: &mut AppState, job: u64) {
    if guard.active_job.is_some_and(|(id, _)| id == job) {
        guard.active_job = None;
    }
}

/// Verified route catalog of the demo portal (`knowledge/portal_routes.json`, built by
/// `demo-agent-ts/crawl_routes.ts`). Loaded once; an absent or broken file leaves only the legacy modules.
pub fn portal_catalog() -> &'static cognitive_core::PortalCatalog {
    static PORTAL: std::sync::OnceLock<cognitive_core::PortalCatalog> = std::sync::OnceLock::new();
    PORTAL.get_or_init(|| {
        let loaded = std::fs::read_to_string("knowledge/portal_routes.json")
            .map_err(|e| e.to_string())
            .and_then(|json| cognitive_core::PortalCatalog::from_json(&json).map_err(|e| e.to_string()));
        match loaded {
            Ok(catalog) => {
                info!(routes = catalog.routes.len(), "Portal route catalog loaded");
                catalog
            }
            Err(error) => {
                warn!(%error, "Portal route catalog missing; only the main modules can be shown");
                cognitive_core::PortalCatalog::default()
            }
        }
    })
}

/// Reads the verified knowledge base the model answers from.
pub fn load_knowledge_prompt(commercial: &CommercialConfig) -> String {
    let docs: Vec<(&str, String)> = ["producto", "funcionalidades", "migracion_y_planes"]
        .into_iter()
        .filter_map(|name| match std::fs::read_to_string(format!("knowledge/{name}.md")) {
            Ok(body) => Some((name, body)),
            Err(e) => {
                warn!(file = name, error = %e, "Knowledge file missing; the model will not know its content");
                None
            }
        })
        .collect();
    let refs: Vec<(&str, &str)> = docs.iter().map(|(n, b)| (*n, b.as_str())).collect();
    build_system_prompt(commercial, &refs, &portal_catalog().render_es())
}

/// Executes a turn with an already complete speech (operator previews and contingencies): validates the cue,
/// broadcasts it to the avatar/dashboard/SSE, then streams the voice and visemes when a Deepgram key exists.
pub(crate) async fn execute_turn(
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
    begin_turn(state, cue, is_question, explicit_expression, rx, job, false).await
}

/// Starts a turn whose speech arrives sentence by sentence on `sentences` (closed when the speech is complete).
pub(crate) async fn begin_turn(
    state: &Arc<Mutex<AppState>>,
    cue: DirectorCue,
    is_question: bool,
    explicit_expression: Option<String>,
    sentences: mpsc::UnboundedReceiver<String>,
    job: Option<u64>,
    useful: bool,
) -> BroadcastTurnPacket {
    if let Err(err) = cue.validate() {
        warn!(error = %err, "DirectorCue validation failed");
    }

    let (flux_cfg, api_key, mode, pending_queue, mut stats, telemetry) = {
        let now = Instant::now();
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
        if cue.sales_stage == director_protocol::SalesStage::TrialInvitation {
            guard.stats.commercial_mentions += 1;
        }
        guard.stats.decisions += 1;
        let (mode_label, live_started, queued) =
            (guard.mode, guard.live_started_unix, guard.queue.len());
        let telemetry = guard.agent.telemetry(now, mode_label, live_started, queued);
        (
            guard.flux_config.clone(),
            guard.deepgram_api_key.clone(),
            guard.mode,
            guard.queue.snapshot(),
            guard.stats.clone(),
            telemetry,
        )
    };

    // A turn without a screen change keeps the current screen: going back to the dashboard on every turn made the
    // demo jump between unrelated pages.
    let current_route = state.lock().await.demo_route.clone();
    let active_route = cue
        .actions
        .iter()
        .find_map(|a| match a {
            director_protocol::DemoAction::OpenRoute { route } => Some(route.clone()),
            director_protocol::DemoAction::OpenDemoModule { module } => {
                Some(module.tenant_path().to_string())
            }
            _ => None,
        })
        .unwrap_or(if current_route.is_empty() { "/dashboard".to_string() } else { current_route.clone() });

    // Screen first, voice second: the portal mirror opens the turn's screen (and starts its live action) before the
    // first word is heard, so Valentina never talks about a page that is not on screen yet.
    let live_actions: Vec<director_protocol::DemoAction> = cue
        .actions
        .iter()
        .filter(|a| {
            !matches!(
                a,
                director_protocol::DemoAction::OpenRoute { .. }
                    | director_protocol::DemoAction::OpenDemoModule { .. }
            )
        })
        .cloned()
        .collect();
    let screen_changes = active_route != current_route;
    let screen_seq = if screen_changes || !live_actions.is_empty() {
        let (seq, mut ready, mirror_alive) = {
            let mut guard = state.lock().await;
            guard.screen_seq += 1;
            let seq = guard.screen_seq;
            let alive = guard.mirror_seen.is_some_and(|seen| seen.elapsed() < MIRROR_STALE);
            if alive && !live_actions.is_empty() {
                guard.pending_action = Some((seq, Instant::now()));
            }
            let event = serde_json::json!({
                "kind": "screen",
                "seq": seq,
                "route": active_route,
                "actions": live_actions,
            });
            let _ = guard.event_tx.send(event.to_string());
            (seq, guard.screen_ready.subscribe(), alive)
        };
        if mirror_alive && screen_changes {
            let started = Instant::now();
            let shown = tokio::time::timeout(SCREEN_WAIT, ready.wait_for(|done| *done >= seq))
                .await
                .is_ok();
            info!(seq, route = %active_route, shown, waited_ms = started.elapsed().as_millis() as u64, "Screen before voice");
        }
        Some(seq)
    } else {
        None
    };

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
        agent: Some(telemetry),
        screen_seq,
    };

    // The cue goes out first (same broadcast channel, so SSE clients see it before any chunk of this turn).
    let packet = {
        let mut guard = state.lock().await;
        guard.turn_seq += 1;
        guard.audible_kind = if is_question {
            TurnKind::Reply
        } else {
            TurnKind::Monologue
        };
        if let Some(job) = job {
            guard.active_job = Some((job, guard.audible_kind));
            guard.deciding = false;
        }
        guard.turn_audio = if streaming {
            Some(TurnAudio {
                turn_id: guard.turn_seq,
                first_audio_at: None,
                sentence_ends_ms: Vec::new(),
                useful,
            })
        } else {
            None
        };
        if !streaming {
            // no audio stream will report the end of this turn
            guard.speaking_until = Instant::now() + Duration::from_secs(2);
            if let Some(job) = job {
                finish_job(&mut guard, job);
            }
        }
        let mut packet = packet;
        packet.turn_id = guard.turn_seq;
        guard.set_demo_route(&packet.active_route);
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
    } else {
        // Silent fallback (no TTS key): the packet alone is enough for the stage to animate an expression.
        let mut guard = state.lock().await;
        if guard.turn_seq == packet.turn_id {
            if let Some(job) = job {
                finish_job(&mut guard, job);
            }
            if let Some(tx) = &guard.agent_tx {
                let _ = tx.send(AgentEvent::TurnFinished);
            }
        }
    }

    packet
}

/// Streams one Deepgram Flux REST synthesis: forwards PCM bytes as curl receives them.
async fn fetch_flux_pcm_stream(
    cfg: DeepgramFluxConfig,
    api_key: String,
    text: String,
    tx: mpsc::UnboundedSender<Result<Vec<u8>, String>>,
) {
    let payload = serde_json::json!({ "text": llm::for_voice(&text) }).to_string();
    let headers = [
        format!("Authorization: Token {api_key}"),
        "Content-Type: application/json".to_string(),
    ];
    // A long sentence at 0.8x can take a while; the timeout only guards against a stalled connection.
    let mut child = match llm::spawn_curl_post(
        &cfg.rest_url(),
        &headers,
        &payload,
        false,
        Duration::from_secs(120),
    )
    .await
    {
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
#[allow(clippy::too_many_arguments)] // audio hot path: explicit scalars avoid a per-chunk struct allocation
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

async fn broadcast_if_current(
    state: &Arc<Mutex<AppState>>,
    turn_id: u64,
    event: &AudioChunkEvent,
) -> bool {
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
                tokio::spawn(fetch_flux_pcm_stream(
                    cfg.clone(),
                    api_key.clone(),
                    sentence.clone(),
                    tx,
                ));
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
                pcm.extend(std::iter::repeat_n(0_i16, pause));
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
                &analyzer,
                &pcm,
                hop,
                sent_frames,
                frames_to,
                turn_offset,
                sample_rate,
                base_smile,
            );
            let bytes: Vec<u8> = pcm[sent_samples..]
                .iter()
                .flat_map(|s| s.to_le_bytes())
                .collect();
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
                let mut guard = state.lock().await;
                if let Some(audio) = guard
                    .turn_audio
                    .as_mut()
                    .filter(|audio| audio.turn_id == turn_id)
                {
                    audio.first_audio_at = first_audio_at;
                }
                info!(
                    turn_id,
                    first_audio_ms = started.elapsed().as_millis() as u64,
                    "First Valentina audio chunk streamed"
                );
            }
            seq += 1;
            sent_samples = pcm.len();
            sent_frames = sent_frames.max(frames_to);
            if done {
                break;
            }
        }
        turn_offset += pcm.len();
        // remember where this sentence ends so an important question can cut the monologue at a boundary
        let end_ms = (turn_offset * 1000 / sample_rate) as u64;
        {
            let mut guard = state.lock().await;
            if let Some(audio) = guard
                .turn_audio
                .as_mut()
                .filter(|audio| audio.turn_id == turn_id)
            {
                audio.sentence_ends_ms.push(end_ms);
            }
        }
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
            guard.speaking_until =
                first_audio_at.map_or_else(Instant::now, |t| t + CLIENT_PREROLL + audio);
        }
        if let Some(job) = job {
            finish_job(&mut guard, job);
        }
        if let Some(tx) = &guard.agent_tx {
            let _ = tx.send(AgentEvent::TurnFinished);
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

/// Audio the browser buffers before playing a streamed turn (`STREAM_PREROLL_S` in web/js/avatar-stage.js).
const CLIENT_PREROLL: Duration = Duration::from_millis(300);

#[derive(Debug, Deserialize)]
struct IncomingCommentRequest {
    username: String,
    text: String,
}

#[derive(Debug, Deserialize)]
struct RouteChangeRequest {
    route: String,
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

/// Streams real-time `BroadcastTurnPacket` and agent telemetry JSON frames over Server-Sent Events (`GET /api/events`).
async fn stream_sse_events(mut stream: TcpStream, state: Arc<Mutex<AppState>>) {
    let header = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-cache\r\nConnection: keep-alive\r\nAccess-Control-Allow-Origin: *\r\n\r\n";
    if stream.write_all(header.as_bytes()).await.is_err() {
        return;
    }

    let (initial_json, mut rx) = {
        let mut guard = state.lock().await;
        let mut payload = guard
            .last_packet
            .as_ref()
            .and_then(|p| serde_json::to_string(p).ok());
        if payload.is_none() {
            let (mode_hint, live_started, queued) =
                (guard.mode, guard.live_started_unix, guard.queue.len());
            let telemetry = guard
                .agent
                .telemetry(Instant::now(), mode_hint, live_started, queued);
            payload =
                serde_json::to_string(&serde_json::json!({ "kind": "agent", "agent": telemetry }))
                    .ok();
        }
        let rx = guard.event_tx.subscribe();
        (payload, rx)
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

/// HTTP server serving the 3D Avatar Studio, frameless OBS `/stage`, static ES modules/GLB, SSE `/api/events`,
/// the control APIs and the agent telemetry.
async fn handle_http_client(mut stream: TcpStream, state: Arc<Mutex<AppState>>) {
    let mut reader = BufReader::new(&mut stream);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).await.is_err() || request_line.is_empty() {
        return;
    }

    let parts: Vec<&str> = request_line.split_whitespace().collect();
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
        ("GET", path) if html_page(path).is_some() => {
            let page = html_page(path).unwrap_or_default();
            match tokio::fs::read(page).await {
                Ok(bytes) => {
                    write_response(&mut stream, "200 OK", "text/html; charset=utf-8", &bytes).await
                }
                Err(_) => {
                    let body = format!("{page} not found");
                    write_response(&mut stream, "404 Not Found", "text/plain", body.as_bytes())
                        .await
                }
            }
        }
        ("GET", _) if resolve_safe_web_path(clean_path).is_some() => {
            let Some(file_path) = resolve_safe_web_path(clean_path) else {
                write_response(
                    &mut stream,
                    "404 Not Found",
                    "text/plain",
                    b"Asset not found",
                )
                .await;
                return;
            };
            match tokio::fs::read(&file_path).await {
                Ok(bytes) => {
                    let mime = mime_type_for_path(&file_path);
                    write_response(&mut stream, "200 OK", mime, &bytes).await;
                }
                Err(_) => {
                    write_response(
                        &mut stream,
                        "404 Not Found",
                        "text/plain",
                        b"Asset not found",
                    )
                    .await
                }
            }
        }
        ("GET", "/api/state") => {
            let mut guard = state.lock().await;
            let now = Instant::now();
            let (mode_hint, live_started, queued) =
                (guard.mode, guard.live_started_unix, guard.queue.len());
            let mut telemetry = guard.agent.telemetry(now, mode_hint, live_started, queued);
            let body = if let Some(ref pkt) = guard.last_packet {
                let mut packet = pkt.clone();
                packet.mode = guard.mode;
                packet.stats = guard.stats.clone();
                packet.pending_queue = guard.queue.snapshot();
                packet.agent = Some(telemetry);
                serde_json::to_vec(&packet).unwrap_or_default()
            } else {
                telemetry.mode = guard.mode.label_es().to_string();
                serde_json::to_vec(&serde_json::json!({
                    "mode": guard.mode,
                    "voice_model": guard.flux_config.model,
                    "voice_speed": guard.flux_config.speed,
                    "voice_expressivity": guard.flux_config.expressivity,
                    "active_route": guard.demo_route,
                    "pending_queue": guard.queue.snapshot(),
                    "stats": guard.stats,
                    "agent": telemetry,
                }))
                .unwrap_or_default()
            };
            write_response(&mut stream, "200 OK", "application/json", &body).await;
        }
        ("GET", "/api/memory") => {
            let guard = state.lock().await;
            let body = serde_json::to_vec(&guard.agent.memory_summary()).unwrap_or_default();
            write_response(&mut stream, "200 OK", "application/json", &body).await;
        }
        ("GET", "/api/models") => {
            let requested = query_param(raw_target, "provider");
            let (provider, default_model) = {
                let guard = state.lock().await;
                let current = guard
                    .llm
                    .as_ref()
                    .map(LlmBackend::label)
                    .unwrap_or_else(|| "rules".to_string());
                let active = provider_key(&current).to_string();
                let provider = requested
                    .clone()
                    .filter(|value| {
                        matches!(
                            value.as_str(),
                            "opencode" | "anthropic" | "ollama" | "rules"
                        )
                    })
                    .or_else(|| guard.settings.provider.clone())
                    .unwrap_or(active);
                let default_model = LlmBackend::provider_models()
                    .into_iter()
                    .find(|(name, _)| *name == provider)
                    .map(|(_, model)| model)
                    .unwrap_or_default();
                (provider, default_model)
            };
            let cached = {
                let guard = state.lock().await;
                guard
                    .models_cache
                    .get(&provider)
                    .filter(|(at, _)| at.elapsed() < Duration::from_secs(120))
                    .map(|(_, value)| value.clone())
            };
            let payload = match cached {
                Some(value) => value,
                None => {
                    let payload = match llm::provider_backend(&provider, None) {
                        Err(error) => serde_json::json!({
                            "provider": provider,
                            "source": "unconfigured",
                            "default_model": default_model,
                            "models": [],
                            "error": error,
                        }),
                        Ok(backend) => match llm::list_models(&backend).await {
                            Ok(models) => serde_json::json!({
                                "provider": provider,
                                "source": "remote",
                                "default_model": default_model,
                                "models": models,
                                "error": serde_json::Value::Null,
                            }),
                            Err(error) => serde_json::json!({
                                "provider": provider,
                                "source": "unavailable",
                                "default_model": default_model,
                                "models": [],
                                "error": error,
                            }),
                        },
                    };
                    let mut guard = state.lock().await;
                    guard
                        .models_cache
                        .insert(provider.clone(), (Instant::now(), payload.clone()));
                    payload
                }
            };
            let body = serde_json::to_vec(&payload).unwrap_or_default();
            write_response(&mut stream, "200 OK", "application/json", &body).await;
        }
        ("GET", "/api/demo") => {
            let body = serde_json::to_vec(&demo_embeddability().await).unwrap_or_default();
            write_response(&mut stream, "200 OK", "application/json", &body).await;
        }
        ("GET", "/api/config") => {
            let mut guard = state.lock().await;
            let body = serde_json::to_vec(&config_snapshot(&mut guard)).unwrap_or_default();
            write_response(&mut stream, "200 OK", "application/json", &body).await;
        }
        ("POST", "/api/config") => {
            let Ok(update) = serde_json::from_slice::<SettingsUpdate>(&body_bytes) else {
                write_response(
                    &mut stream,
                    "400 Bad Request",
                    "application/json",
                    b"{\"ok\":false,\"error\":\"invalid JSON\"}",
                )
                .await;
                return;
            };
            let (status, payload) = {
                let mut guard = state.lock().await;
                let mut next = if update.reset {
                    RuntimeSettings::default()
                } else {
                    guard.settings.clone()
                };
                if !update.reset {
                    next.apply_patch(&update.settings);
                }
                let provider_error = next.provider.as_deref().and_then(|provider| {
                    if LlmBackend::provider_configured(provider) {
                        None
                    } else {
                        Some(format!(
                            "el proveedor {provider} no tiene credenciales configuradas"
                        ))
                    }
                });
                let validation = match provider_error {
                    Some(error) => Err(error),
                    None => next.validate(),
                };
                match validation {
                    Err(error) => (400, serde_json::json!({ "ok": false, "error": error })),
                    Ok(()) => {
                        // persist first: a change is never applied unless it survives a restart
                        let persisted = if update.reset {
                            match std::fs::remove_file(&guard.settings_path) {
                                Ok(()) => Ok(()),
                                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                                    Ok(())
                                }
                                Err(error) => Err(error),
                            }
                        } else {
                            next.save(&guard.settings_path)
                        };
                        match persisted {
                            Err(error) => (
                                500,
                                serde_json::json!({
                                    "ok": false,
                                    "error": format!("no se pudo guardar la configuración: {error}"),
                                }),
                            ),
                            Ok(()) => {
                                guard.flux_config = next.voice_config(&flux_config_from_env());
                                let scheduler = next.scheduler_config(&SchedulerConfig::from_env());
                                guard.agent.scheduler.set_config(scheduler);
                                guard.reasoning = next
                                    .reasoning_effort()
                                    .or_else(LlmBackend::reasoning_override);
                                let provider_changed = update.reset
                                    || update.settings.provider.is_some()
                                    || update.settings.model.is_some();
                                if provider_changed {
                                    match LlmBackend::from_env_with(
                                        next.provider.as_deref(),
                                        next.model.as_deref(),
                                    ) {
                                        Some(backend) => {
                                            let label = backend.label();
                                            guard.llm = Some(backend.clone());
                                            guard.agent.provider =
                                                agent::ProviderHealth::new(Some(label.clone()));
                                            guard.agent.last_error = None;
                                            let system = Arc::clone(&guard.llm_system);
                                            tokio::spawn(async move {
                                                if let Err(error) =
                                                    llm::warm_up(&backend, &system).await
                                                {
                                                    warn!(error = %error, "warm-up after the provider switch failed");
                                                }
                                            });
                                        }
                                        None => {
                                            guard.llm = None;
                                            guard.agent.provider = agent::ProviderHealth::new(None);
                                        }
                                    }
                                }
                                guard.settings = next;
                                let snapshot = config_snapshot(&mut guard);
                                (200, serde_json::json!({ "ok": true, "config": snapshot }))
                            }
                        }
                    }
                }
            };
            let out = serde_json::to_vec(&payload).unwrap_or_default();
            let status_text = match status {
                200 => "200 OK",
                400 => "400 Bad Request",
                _ => "500 Internal Server Error",
            };
            write_response(&mut stream, status_text, "application/json", &out).await;
        }
        ("POST", "/api/demo/ready") => {
            // The portal mirror reports that a screen is on show (seq > 0) or that it is alive (seq 0).
            #[derive(Deserialize)]
            struct ScreenReady {
                #[serde(default)]
                seq: u64,
            }
            let ready = serde_json::from_slice::<ScreenReady>(&body_bytes).map(|r| r.seq).unwrap_or(0);
            {
                let mut guard = state.lock().await;
                guard.mirror_seen = Some(Instant::now());
                if ready > 0 {
                    guard.screen_ready.send_modify(|done| *done = (*done).max(ready));
                }
            }
            write_response(&mut stream, "200 OK", "application/json", b"{\"ok\":true}").await;
        }
        ("POST", "/api/demo/result") => {
            // The portal mirror reports what a live action really did (cart, totals, receipt number, or failure).
            #[derive(Deserialize)]
            struct ActionResult {
                #[serde(default)]
                seq: u64,
                #[serde(default)]
                ok: bool,
                #[serde(default)]
                result: String,
            }
            if let Ok(report) = serde_json::from_slice::<ActionResult>(&body_bytes) {
                // Loopback-only service, but the text still reaches the prompt: keep it plain and short.
                let text = cognitive_core::perception::sanitize_untrusted(&report.result, 400);
                let mut guard = state.lock().await;
                guard.mirror_seen = Some(Instant::now());
                if !text.is_empty() {
                    let fact = if report.ok { text } else { format!("no salió bien: {text}") };
                    guard.screen_facts.push_back((unix_now(), fact));
                    while guard.screen_facts.len() > SCREEN_FACTS {
                        guard.screen_facts.pop_front();
                    }
                }
                if guard.pending_action.is_some_and(|(seq, _)| report.seq >= seq) {
                    guard.pending_action = None;
                }
            }
            write_response(&mut stream, "200 OK", "application/json", b"{\"ok\":true}").await;
        }
        ("POST", "/api/route") => {
            let Ok(request) = serde_json::from_slice::<RouteChangeRequest>(&body_bytes) else {
                write_response(
                    &mut stream,
                    "400 Bad Request",
                    "application/json",
                    b"{\"ok\":false,\"error\":\"invalid JSON\"}",
                )
                .await;
                return;
            };
            if !is_allowed_demo_route(&request.route) {
                let body = serde_json::to_vec(&serde_json::json!({
                    "ok": false,
                    "error": format!("ruta no autorizada: {}", request.route),
                }))
                .unwrap_or_default();
                write_response(&mut stream, "400 Bad Request", "application/json", &body).await;
                return;
            }
            let route = {
                let mut guard = state.lock().await;
                guard.set_demo_route(&request.route);
                let payload =
                    serde_json::json!({ "kind": "route", "route": guard.demo_route }).to_string();
                let _ = guard.event_tx.send(payload);
                guard.demo_route.clone()
            };
            let body = serde_json::to_vec(&serde_json::json!({ "ok": true, "route": route }))
                .unwrap_or_default();
            write_response(&mut stream, "200 OK", "application/json", &body).await;
        }
        ("POST", "/api/expression") => {
            let Ok(req) = serde_json::from_slice::<ExpressionChangeRequest>(&body_bytes) else {
                write_response(
                    &mut stream,
                    "400 Bad Request",
                    "application/json",
                    b"{\"error\":\"invalid JSON\"}",
                )
                .await;
                return;
            };
            let Some((emotion, gesture, gaze, preview_text)) =
                map_expression_preset(&req.expression)
            else {
                write_response(
                    &mut stream,
                    "400 Bad Request",
                    "application/json",
                    b"{\"error\":\"unknown expression preset\"}",
                )
                .await;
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
                            scene: BroadcastScene::Presenter,
                            actions: vec![],
                            sales_stage: SalesStage::Discovery,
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
                    let mut pkt =
                        guard
                            .last_packet
                            .clone()
                            .unwrap_or_else(|| BroadcastTurnPacket {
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
                                    scene: BroadcastScene::Presenter,
                                    actions: vec![],
                                    sales_stage: SalesStage::Discovery,
                                },
                                active_route: "/dashboard".to_string(),
                                viseme_frames: vec![],
                                audio_wav_base64: None,
                                pending_queue: guard.queue.snapshot(),
                                stats: guard.stats.clone(),
                                turn_id: 0,
                                streaming: false,
                                agent: None,
                                screen_seq: None,
                            });
                    pkt.active_expression = Some(expr_key);
                    pkt.cue.emotion = emotion;
                    pkt.cue.emotion_intensity = intensity;
                    pkt.cue.gesture = gesture;
                    pkt.cue.gaze = gaze;
                    pkt.audio_wav_base64 = None;
                    pkt.viseme_frames.clear();
                    pkt.streaming = false;
                    guard.agent.set_expression(&pkt.active_expression);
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
                let now_unix = unix_now();
                let (accepted, queued, budget_wait) = {
                    let mut guard = state.lock().await;
                    let comment_id = format!("c-{}", guard.agent.comments_seen() + 1);
                    let accepted = guard.queue.push_comment(LiveComment {
                        id: comment_id,
                        username: req.username.clone(),
                        text: req.text.clone(),
                        timestamp_ms: now_unix * 1000,
                    });
                    if accepted {
                        guard
                            .agent
                            .observe_comment(now_unix, &req.username, &req.text);
                        guard.notify_agent(AgentEvent::CommentArrived);
                    }
                    // The hourly token budget is spent: the comment waits in the queue until it resets.
                    let budget_wait = guard.agent.scheduler.tokens_reset_in(Instant::now());
                    (accepted, guard.queue.len(), budget_wait)
                };
                if !accepted {
                    let err_body = serde_json::to_vec(&serde_json::json!({
                        "accepted": false,
                        "reason": "Blocked by prompt-injection / moderation filter or queue capacity"
                    }))
                    .unwrap_or_default();
                    write_response(
                        &mut stream,
                        "400 Bad Request",
                        "application/json",
                        &err_body,
                    )
                    .await;
                    return;
                }
                // The turn streams over SSE; the request returns at once and the agent decides what to do with it.
                let out = serde_json::to_vec(&serde_json::json!({
                    "accepted": true,
                    "queued": queued,
                    "budget_exhausted": budget_wait.is_some(),
                    "resume_in_secs": budget_wait.map_or(0, |left| left.as_secs()),
                }))
                .unwrap_or_default();
                write_response(&mut stream, "200 OK", "application/json", &out).await;
            } else {
                write_response(
                    &mut stream,
                    "400 Bad Request",
                    "application/json",
                    b"{\"error\":\"invalid JSON\"}",
                )
                .await;
            }
        }
        ("POST", "/api/next-turn") => {
            // operator nudge: the agent decides right now what Valentina should do
            let accepted = {
                let guard = state.lock().await;
                if guard.mode == OperatingMode::Paused {
                    false
                } else {
                    guard.notify_agent(AgentEvent::OperatorNext);
                    true
                }
            };
            let body = serde_json::to_vec(&serde_json::json!({ "accepted": accepted }))
                .unwrap_or_default();
            let status = if accepted { "200 OK" } else { "409 Conflict" };
            write_response(&mut stream, status, "application/json", &body).await;
        }
        ("POST", "/api/agent/cancel") => {
            let guard = state.lock().await;
            guard.notify_agent(AgentEvent::OperatorCancel);
            drop(guard);
            write_response(
                &mut stream,
                "200 OK",
                "application/json",
                b"{\"accepted\":true}",
            )
            .await;
        }
        ("POST", "/api/mode") => {
            if let Ok(req) = serde_json::from_slice::<ModeChangeRequest>(&body_bytes) {
                let updated = {
                    let mut guard = state.lock().await;
                    guard.mode = req.mode;
                    guard.notify_agent(AgentEvent::ModeChanged);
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
                write_response(
                    &mut stream,
                    "400 Bad Request",
                    "application/json",
                    b"{\"error\":\"invalid mode\"}",
                )
                .await;
            }
        }
        _ => {
            write_response(
                &mut stream,
                "404 Not Found",
                "application/json",
                b"{\"error\":\"not found\"}",
            )
            .await;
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

/// Boots the orchestrator: configuration, LLM, knowledge, cognitive runtime, HTTP/SSE server.
pub async fn run() {
    tracing_subscriber::fmt().with_env_filter("info").init();

    load_dotenv(Path::new(".env"));

    let mut flux_config = flux_config_from_env();
    // Operator overrides from the configuration page (optional file; missing values inherit the environment).
    let settings_path = RuntimeSettings::path_from_env();
    let (settings, settings_warning) = RuntimeSettings::load(&settings_path);
    if let Some(warning) = settings_warning {
        warn!(warning = %warning, "Operator settings ignored; using the environment defaults");
    }
    flux_config = settings.voice_config(&flux_config);
    let deepgram_api_key = env::var("DEEPGRAM_API_KEY").ok().filter(|k| !k.is_empty());

    let commercial = CommercialConfig::from_env();
    let scheduler_config = settings.scheduler_config(&SchedulerConfig::from_env());
    let llm_backend =
        LlmBackend::from_env_with(settings.provider.as_deref(), settings.model.as_deref());
    let reasoning = settings
        .reasoning_effort()
        .or_else(LlmBackend::reasoning_override);
    let llm_system = Arc::new(load_knowledge_prompt(&commercial));
    match &llm_backend {
        Some(b) => {
            let profile = b.profile();
            info!(
                llm = %profile.label,
                reasoning = profile.supports_reasoning,
                context = profile.max_context_tokens,
                first_sentence_timeout_ms = profile.first_sentence_timeout.as_millis() as u64,
                system_prompt_chars = llm_system.len(),
                "Autonomous decision brain enabled"
            );
        }
        None => info!("LLM_PROVIDER=rules: deterministic contingency answers only"),
    }
    if let Some(backend) = llm_backend.clone() {
        let system = Arc::clone(&llm_system);
        tokio::spawn(async move {
            let t = Instant::now();
            match llm::warm_up(&backend, &system).await {
                Ok(()) => {
                    info!(llm = %backend.label(), ms = t.elapsed().as_millis() as u64, "LLM ready (model and prompt cache warm)")
                }
                Err(e) => {
                    warn!(llm = %backend.label(), error = %e, "LLM warm-up failed; contingencies will cover the show")
                }
            }
        });
    }

    let memory_path =
        env::var("VALENTINA_MEMORY_PATH").unwrap_or_else(|_| ".valentina/memory.json".to_string());
    let agent_runtime = AgentRuntime::new(
        llm_backend.as_ref().map(LlmBackend::label),
        commercial,
        scheduler_config,
        Some(PathBuf::from(memory_path)),
    );
    if let Some(warning) = agent_runtime.memory_warning() {
        warn!(warning = %warning, "Memory snapshot could not be fully restored");
    }

    let (event_tx, _) = broadcast::channel(2048);
    let (agent_tx, agent_rx) = mpsc::unbounded_channel();
    let now = Instant::now();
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
        job_seq: 0,
        active_job: None,
        deciding: false,
        deciding_kind: None,
        speaking_until: now,
        audible_kind: TurnKind::Monologue,
        agent: agent_runtime,
        agent_tx: Some(agent_tx),
        turn_audio: None,
        live_started_unix: unix_now(),
        settings,
        settings_path,
        reasoning,
        demo_route: "/dashboard".to_string(),
        screen_seq: 0,
        screen_ready: tokio::sync::watch::channel(0).0,
        mirror_seen: None,
        screen_facts: std::collections::VecDeque::new(),
        pending_action: None,
        models_cache: std::collections::HashMap::new(),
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

    tokio::spawn(agent::run_agent_loop(Arc::clone(&state), agent_rx));

    let bind_addr = env::var("ORCHESTRATOR_BIND").unwrap_or_else(|_| "127.0.0.1:7878".to_string());
    let listener = TcpListener::bind(&bind_addr)
        .await
        .expect("failed to bind orchestrator HTTP port");
    info!(address = %bind_addr, "Valentina AI Presenter Studio & Control Center listening");

    // Held for the life of the server: dropping it (the orchestrator exiting cleanly) stops the mirror.
    let _portal_mirror = spawn_portal_mirror().await;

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
    fn splits_speech_into_sentences_for_parallel_synthesis() {
        assert_eq!(
            split_sentences("Hola Carlos. ¿Cuántos usuarios? Son 99 soles al mes; sin límite"),
            vec![
                "Hola Carlos.",
                "¿Cuántos usuarios?",
                "Son 99 soles al mes;",
                "sin límite"
            ]
        );
        assert_eq!(
            split_sentences("Versión 4.5 lista."),
            vec!["Versión 4.5 lista."]
        );
        assert!(split_sentences("   ").is_empty());
    }

    #[test]
    fn maps_all_six_spanish_expression_presets() {
        for key in [
            "alegre",
            "pensativa",
            "sorprendida",
            "confiada",
            "preocupada",
            "carismatica",
        ] {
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

    #[test]
    fn maps_the_operator_pages_and_keeps_only_authorized_demo_routes() {
        assert_eq!(html_page("/"), Some("web/index.html"));
        assert_eq!(html_page("/index.html"), Some("web/index.html"));
        assert_eq!(html_page("/config"), Some("web/config.html"));
        assert_eq!(html_page("/config.html?tab=brain"), Some("web/config.html"));
        assert_eq!(html_page("/stage"), Some("web/stage.html"));
        assert_eq!(html_page("/api/state"), None);
        assert_eq!(html_page("/etc/passwd"), None);

        assert!(is_allowed_demo_route("/dashboard"));
        assert!(is_allowed_demo_route("/pos"));
        assert!(is_allowed_demo_route("/reports/kardex?x=1"));
        assert!(is_allowed_demo_route("/hotels/reception"));
        assert!(!is_allowed_demo_route("/admin"));
        assert!(!is_allowed_demo_route("http://evil.example/"));
        assert!(!is_allowed_demo_route("/../.env"));
        assert!(!is_allowed_demo_route("/dashboard/../../etc"));
    }

    #[test]
    fn encodes_base64_without_external_crates() {
        assert_eq!(encode_base64(b""), "");
        assert_eq!(encode_base64(b"f"), "Zg==");
        assert_eq!(encode_base64(b"fo"), "Zm8=");
        assert_eq!(encode_base64(b"foo"), "Zm9v");
        assert_eq!(encode_base64(b"foob"), "Zm9vYg==");
        assert_eq!(encode_base64(b"fooba"), "Zm9vYmE=");
        assert_eq!(encode_base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn reports_the_next_sentence_boundary_for_graceful_interruption() {
        let now = Instant::now();
        let state = AppState {
            mode: OperatingMode::Automatic,
            flux_config: DeepgramFluxConfig::default(),
            deepgram_api_key: None,
            queue: LiveEventQueue::new(8),
            responder: ConsultativeResponder::new(),
            last_packet: None,
            stats: BroadcastStats::default(),
            event_tx: broadcast::channel(8).0,
            turn_seq: 1,
            llm: None,
            llm_system: Arc::new(String::new()),
            job_seq: 0,
            active_job: None,
            deciding: false,
            deciding_kind: None,
            speaking_until: now,
            audible_kind: TurnKind::Monologue,
            agent: AgentRuntime::in_memory_for_tests(),
            agent_tx: None,
            turn_audio: Some(TurnAudio {
                turn_id: 1,
                first_audio_at: Some(now),
                sentence_ends_ms: vec![400, 1_200, 2_400],
                useful: true,
            }),
            live_started_unix: unix_now(),
            settings: RuntimeSettings::default(),
            settings_path: PathBuf::from(".valentina/config.json"),
            reasoning: None,
            demo_route: "/dashboard".to_string(),
        screen_seq: 0,
        screen_ready: tokio::sync::watch::channel(0).0,
        mirror_seen: None,
        screen_facts: std::collections::VecDeque::new(),
        pending_action: None,
            models_cache: std::collections::HashMap::new(),
        };
        assert_eq!(
            state.next_sentence_boundary(now + Duration::from_millis(100)),
            Some(now + Duration::from_millis(400))
        );
        assert_eq!(
            state.next_sentence_boundary(now + Duration::from_millis(1_300)),
            Some(now + Duration::from_millis(2_400))
        );
        assert_eq!(
            state.next_sentence_boundary(now + Duration::from_millis(5_000)),
            None
        );
    }
}
