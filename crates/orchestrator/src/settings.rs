//! Operator-tunable runtime settings, persisted in `.valentina/config.json`.
//!
//! Separation of concerns:
//!
//! - `.env` holds **secrets and deployment endpoints** (API keys, bind address, memory path). It is never written by
//!   the application.
//! - `.valentina/config.json` holds what the operator may change live from the configuration page: provider, model,
//!   reasoning effort, Deepgram voice, commercial cooldown and pacing/limits.
//!
//! The file is optional; missing values inherit the environment defaults. Every value is range-validated before it is
//! applied, and the file is written atomically.

use crate::llm::ReasoningEffort;
use cognitive_core::scheduler::SchedulerConfig;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;
use viseme_engine::DeepgramFluxConfig;

/// Default operator settings file (git-ignored with the rest of `.valentina/`).
pub const DEFAULT_PATH: &str = ".valentina/config.json";
const MAX_FILE_BYTES: u64 = 256 * 1024;
const MAX_MODEL_CHARS: usize = 64;

/// Values the operator can override at runtime. Every field is optional: `None` means "inherit the environment".
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RuntimeSettings {
    /// `opencode` | `anthropic` | `ollama` | `rules`.
    pub provider: Option<String>,
    /// Model name for the selected provider (empty = provider default).
    pub model: Option<String>,
    /// `auto` | `low` | `medium` | `high`.
    pub reasoning: Option<String>,
    pub voice_model: Option<String>,
    pub voice_speed: Option<f32>,
    pub voice_expressivity: Option<i8>,
    pub commercial_cooldown_secs: Option<u64>,
    pub idle_min_secs: Option<f64>,
    pub idle_max_secs: Option<f64>,
    pub max_consecutive: Option<u32>,
    pub silence_hold_secs: Option<f64>,
    pub llm_calls_per_min: Option<u32>,
    pub token_budget_hour: Option<u64>,
    /// Live chat sources for the operator-managed bridge (empty clears the source).
    pub live_tiktok_user: Option<String>,
    pub live_twitch_channel: Option<String>,
    /// Start the live bridge with the orchestrator when a source is configured.
    pub live_auto_start: Option<bool>,
    /// Unix seconds of the last accepted update (informational).
    #[serde(default)]
    pub updated_unix: u64,
}

/// Partial update coming from the configuration page.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct SettingsUpdate {
    /// Wipes every override and returns to the environment defaults.
    pub reset: bool,
    #[serde(flatten)]
    pub settings: RuntimeSettings,
}

impl RuntimeSettings {
    /// Loads the overrides (missing/unreadable file is not an error: it just means "use the environment").
    pub fn load(path: impl AsRef<Path>) -> (Self, Option<String>) {
        let path = path.as_ref();
        let metadata = match std::fs::metadata(path) {
            Ok(metadata) => metadata,
            Err(_) => return (Self::default(), None),
        };
        if metadata.len() > MAX_FILE_BYTES {
            return (
                Self::default(),
                Some(format!(
                    "{} es demasiado grande ({} bytes); se ignora",
                    path.display(),
                    metadata.len()
                )),
            );
        }
        match std::fs::read_to_string(path) {
            Ok(raw) => match serde_json::from_str::<Self>(&raw) {
                Ok(settings) => (settings, None),
                Err(error) => (
                    Self::default(),
                    Some(format!("{} ilegible: {error}", path.display())),
                ),
            },
            Err(error) => (
                Self::default(),
                Some(format!("no se pudo leer {}: {error}", path.display())),
            ),
        }
    }

    /// Writes the overrides atomically (temp file + rename).
    pub fn save(&mut self, path: impl AsRef<Path>) -> std::io::Result<()> {
        let path = path.as_ref();
        self.updated_unix = cognitive_core::timeutil::unix_now();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let json = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, json.as_bytes())?;
        std::fs::rename(&tmp, path)
    }

    /// Merges a partial update onto the current overrides (only `Some` fields replace values).
    pub fn apply_patch(&mut self, patch: &Self) {
        macro_rules! take {
            ($($field:ident),+ $(,)?) => {
                $( if let Some(value) = patch.$field.clone() { self.$field = Some(value); } )+
            };
        }
        take!(
            provider,
            model,
            reasoning,
            voice_model,
            voice_speed,
            voice_expressivity,
            commercial_cooldown_secs,
            idle_min_secs,
            idle_max_secs,
            max_consecutive,
            silence_hold_secs,
            llm_calls_per_min,
            token_budget_hour,
            live_tiktok_user,
            live_twitch_channel,
            live_auto_start,
        );
    }

    /// Validates ranges and allowed values. Returns the operator-facing error message.
    pub fn validate(&self) -> Result<(), String> {
        if let Some(provider) = self.provider.as_deref() {
            if !matches!(provider, "opencode" | "anthropic" | "ollama" | "rules") {
                return Err(format!("proveedor no válido: {provider}"));
            }
        }
        if let Some(model) = self.model.as_deref() {
            validate_model_name(model, "modelo del LLM")?;
        }
        if let Some(reasoning) = self.reasoning.as_deref() {
            if !matches!(reasoning, "auto" | "low" | "medium" | "high") {
                return Err(format!("razonamiento no válido: {reasoning}"));
            }
        }
        if let Some(model) = self.voice_model.as_deref() {
            validate_model_name(model, "modelo de voz")?;
        }
        if let Some(speed) = self.voice_speed {
            if !(0.5..=1.5).contains(&speed) {
                return Err(format!(
                    "velocidad de voz fuera de rango (0.5–1.5): {speed}"
                ));
            }
        }
        if let Some(expressivity) = self.voice_expressivity {
            if !(-2..=2).contains(&expressivity) {
                return Err(format!(
                    "expresividad fuera de rango (−2…2): {expressivity}"
                ));
            }
        }
        if let Some(cooldown) = self.commercial_cooldown_secs {
            if !(30..=3_600).contains(&cooldown) {
                return Err(format!(
                    "enfriamiento comercial fuera de rango (30–3600 s): {cooldown}"
                ));
            }
        }
        if let Some(idle_min) = self.idle_min_secs {
            if !(1.0..=300.0).contains(&idle_min) {
                return Err(format!(
                    "silencio mínimo fuera de rango (1–300 s): {idle_min}"
                ));
            }
        }
        if let Some(idle_max) = self.idle_max_secs {
            if !(1.0..=900.0).contains(&idle_max) {
                return Err(format!(
                    "silencio máximo fuera de rango (1–900 s): {idle_max}"
                ));
            }
        }
        if let (Some(min), Some(max)) = (self.idle_min_secs, self.idle_max_secs) {
            if max < min {
                return Err("el silencio máximo no puede ser menor que el mínimo".to_string());
            }
        }
        if let Some(max_consecutive) = self.max_consecutive {
            if !(1..=50).contains(&max_consecutive) {
                return Err(format!(
                    "intervenciones consecutivas fuera de rango (1–50): {max_consecutive}"
                ));
            }
        }
        if let Some(silence_hold) = self.silence_hold_secs {
            if !(2.0..=120.0).contains(&silence_hold) {
                return Err(format!(
                    "espera de silencio fuera de rango (2–120 s): {silence_hold}"
                ));
            }
        }
        if let Some(calls) = self.llm_calls_per_min {
            if !(1..=60).contains(&calls) {
                return Err(format!(
                    "llamadas por minuto fuera de rango (1–60): {calls}"
                ));
            }
        }
        if let Some(user) = self.live_tiktok_user.as_deref() {
            validate_live_handle(user, "usuario de TikTok")?;
        }
        if let Some(channel) = self.live_twitch_channel.as_deref() {
            validate_live_handle(channel, "canal de Twitch")?;
        }
        if let Some(budget) = self.token_budget_hour {
            if !(10_000..=10_000_000).contains(&budget) {
                return Err(format!(
                    "presupuesto de tokens fuera de rango (10k–10M): {budget}"
                ));
            }
        }
        Ok(())
    }

    /// Reasoning override: `None` (or `auto`) keeps the per-decision heuristic.
    pub fn reasoning_effort(&self) -> Option<ReasoningEffort> {
        match self.reasoning.as_deref() {
            None | Some("auto") => None,
            Some(value) => ReasoningEffort::parse(value),
        }
    }

    /// Applies the voice overrides on top of the environment-derived configuration.
    pub fn voice_config(&self, base: &DeepgramFluxConfig) -> DeepgramFluxConfig {
        let mut config = base.clone();
        if let Some(model) = &self.voice_model {
            config.model = model.clone();
        }
        if let Some(speed) = self.voice_speed {
            config.speed = speed;
        }
        if let Some(expressivity) = self.voice_expressivity {
            config.expressivity = expressivity;
        }
        config.sanitized()
    }

    /// Applies the pacing/limit overrides on top of the environment-derived scheduler configuration.
    pub fn scheduler_config(&self, base: &SchedulerConfig) -> SchedulerConfig {
        let mut config = base.clone();
        if let Some(value) = self.commercial_cooldown_secs {
            config.commercial_cooldown = Duration::from_secs(value);
        }
        if let Some(value) = self.idle_min_secs {
            config.idle_min = Duration::from_secs_f64(value);
        }
        if let Some(value) = self.idle_max_secs {
            config.idle_max = Duration::from_secs_f64(value);
        }
        if config.idle_max < config.idle_min {
            config.idle_max = config.idle_min;
        }
        if let Some(value) = self.max_consecutive {
            config.max_consecutive = value;
        }
        if let Some(value) = self.silence_hold_secs {
            config.silence_hold = Duration::from_secs_f64(value);
        }
        if let Some(value) = self.llm_calls_per_min {
            config.llm_calls_per_min = value;
        }
        if let Some(value) = self.token_budget_hour {
            config.token_budget_per_hour = value;
        }
        config
    }

    /// Path helper used by the boot code and the HTTP handlers.
    pub fn path_from_env() -> PathBuf {
        std::env::var("VALENTINA_SETTINGS_PATH")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_PATH))
    }
}

/// Live handles may be a comma-separated list; empty entries are tolerated so a source can be cleared.
fn validate_live_handle(value: &str, what: &str) -> Result<(), String> {
    if value.chars().count() > 200 {
        return Err(format!("{what} es demasiado largo (máximo 200 caracteres)"));
    }
    for entry in value.split(',') {
        let name = entry.trim().trim_start_matches('@').trim_start_matches('#');
        if name.is_empty() {
            continue;
        }
        if name.chars().count() > 64 {
            return Err(format!("{what} debe tener entre 1 y 64 caracteres: {name}"));
        }
        let valid = name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
        if !valid {
            return Err(format!("{what} contiene caracteres no permitidos: {name}"));
        }
    }
    Ok(())
}

fn validate_model_name(value: &str, what: &str) -> Result<(), String> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.chars().count() > MAX_MODEL_CHARS {
        return Err(format!(
            "{what} debe tener entre 1 y {MAX_MODEL_CHARS} caracteres"
        ));
    }
    let valid = trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':' | '/'));
    if !valid {
        return Err(format!(
            "{what} contiene caracteres no permitidos: {trimmed}"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("valentina-settings-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("config.json")
    }

    #[test]
    fn missing_file_means_environment_defaults() {
        let path = temp_path("missing");
        let (settings, warning) = RuntimeSettings::load(&path);
        assert_eq!(settings, RuntimeSettings::default());
        assert!(warning.is_none());
    }

    #[test]
    fn persists_and_reloads_atomically() {
        let path = temp_path("roundtrip");
        let mut settings = RuntimeSettings {
            provider: Some("opencode".into()),
            model: Some("deepseek-v4.1-flash".into()),
            reasoning: Some("high".into()),
            voice_speed: Some(0.8),
            voice_expressivity: Some(0),
            commercial_cooldown_secs: Some(300),
            idle_min_secs: Some(5.0),
            idle_max_secs: Some(45.0),
            max_consecutive: Some(6),
            silence_hold_secs: Some(10.0),
            llm_calls_per_min: Some(10),
            token_budget_hour: Some(400_000),
            ..Default::default()
        };
        settings.save(&path).expect("save");
        let (loaded, warning) = RuntimeSettings::load(&path);
        assert!(warning.is_none());
        assert_eq!(loaded, settings);
        // the temp file never survives the rename
        assert!(!path.with_extension("json.tmp").exists());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn partial_updates_only_replace_provided_fields() {
        let mut current = RuntimeSettings {
            provider: Some("opencode".into()),
            model: Some("deepseek-v4.1-flash".into()),
            reasoning: Some("auto".into()),
            ..Default::default()
        };
        let patch = RuntimeSettings {
            reasoning: Some("high".into()),
            voice_speed: Some(0.8),
            ..Default::default()
        };
        current.apply_patch(&patch);
        assert_eq!(current.provider.as_deref(), Some("opencode"));
        assert_eq!(current.model.as_deref(), Some("deepseek-v4.1-flash"));
        assert_eq!(current.reasoning.as_deref(), Some("high"));
        assert_eq!(current.voice_speed, Some(0.8));
        assert_eq!(current.voice_expressivity, None);
    }

    #[test]
    fn validates_ranges_and_allowed_values() {
        let ok = RuntimeSettings {
            provider: Some("ollama".into()),
            model: Some("qwen2.5:7b".into()),
            reasoning: Some("auto".into()),
            voice_model: Some("flux-valentina-es".into()),
            voice_speed: Some(0.8),
            voice_expressivity: Some(0),
            commercial_cooldown_secs: Some(240),
            idle_min_secs: Some(6.0),
            idle_max_secs: Some(55.0),
            max_consecutive: Some(7),
            silence_hold_secs: Some(9.0),
            llm_calls_per_min: Some(12),
            token_budget_hour: Some(500_000),
            ..Default::default()
        };
        assert!(ok.validate().is_ok());

        for broken in [
            RuntimeSettings {
                provider: Some("skynet".into()),
                ..Default::default()
            },
            RuntimeSettings {
                model: Some("modelo con espacios".into()),
                ..Default::default()
            },
            RuntimeSettings {
                reasoning: Some("ultra".into()),
                ..Default::default()
            },
            RuntimeSettings {
                voice_speed: Some(2.0),
                ..Default::default()
            },
            RuntimeSettings {
                voice_expressivity: Some(5),
                ..Default::default()
            },
            RuntimeSettings {
                commercial_cooldown_secs: Some(5),
                ..Default::default()
            },
            RuntimeSettings {
                idle_min_secs: Some(60.0),
                idle_max_secs: Some(10.0),
                ..Default::default()
            },
            RuntimeSettings {
                max_consecutive: Some(0),
                ..Default::default()
            },
            RuntimeSettings {
                silence_hold_secs: Some(0.5),
                ..Default::default()
            },
            RuntimeSettings {
                llm_calls_per_min: Some(0),
                ..Default::default()
            },
            RuntimeSettings {
                token_budget_hour: Some(1),
                ..Default::default()
            },
        ] {
            assert!(broken.validate().is_err(), "{broken:?} should be rejected");
        }
    }

    #[test]
    fn applies_voice_and_scheduler_overrides() {
        let base_voice = DeepgramFluxConfig::default();
        let base_scheduler = SchedulerConfig::default();
        let settings = RuntimeSettings {
            voice_speed: Some(0.8),
            voice_expressivity: Some(0),
            voice_model: Some("flux-valentina-es".into()),
            commercial_cooldown_secs: Some(180),
            idle_min_secs: Some(4.0),
            idle_max_secs: Some(30.0),
            max_consecutive: Some(5),
            silence_hold_secs: Some(6.0),
            llm_calls_per_min: Some(8),
            token_budget_hour: Some(250_000),
            ..Default::default()
        };
        let voice = settings.voice_config(&base_voice);
        assert_eq!(voice.speed, 0.8);
        assert_eq!(voice.expressivity, 0);
        assert!(voice.rest_url().contains("speed=0.8&expressivity=0"));

        let scheduler = settings.scheduler_config(&base_scheduler);
        assert_eq!(scheduler.commercial_cooldown, Duration::from_secs(180));
        assert_eq!(scheduler.idle_min, Duration::from_secs(4));
        assert_eq!(scheduler.idle_max, Duration::from_secs(30));
        assert_eq!(scheduler.max_consecutive, 5);
        assert_eq!(scheduler.silence_hold, Duration::from_secs(6));
        assert_eq!(scheduler.llm_calls_per_min, 8);
        assert_eq!(scheduler.token_budget_per_hour, 250_000);
        // bounds are still enforced on the resolved configuration
        assert!(settings.voice_config(&base_voice).speed <= 1.5);
    }

    #[test]
    fn reasoning_auto_keeps_the_per_decision_heuristic() {
        assert_eq!(RuntimeSettings::default().reasoning_effort(), None);
        assert_eq!(
            RuntimeSettings {
                reasoning: Some("auto".into()),
                ..Default::default()
            }
            .reasoning_effort(),
            None
        );
        assert_eq!(
            RuntimeSettings {
                reasoning: Some("high".into()),
                ..Default::default()
            }
            .reasoning_effort(),
            Some(ReasoningEffort::High)
        );
    }

    #[test]
    fn update_wrapper_supports_reset_and_flat_fields() {
        let update: SettingsUpdate =
            serde_json::from_str(r#"{ "reset": true, "provider": "ollama", "voice_speed": 0.8 }"#)
                .expect("update");
        assert!(update.reset);
        assert_eq!(update.settings.provider.as_deref(), Some("ollama"));
        assert_eq!(update.settings.voice_speed, Some(0.8));
        let plain: SettingsUpdate =
            serde_json::from_str(r#"{ "reasoning": "high" }"#).expect("plain");
        assert!(!plain.reset);
        assert_eq!(plain.settings.reasoning.as_deref(), Some("high"));
    }
}
