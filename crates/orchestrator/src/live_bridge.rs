//! Operator-controlled lifecycle of the Node live-chat bridge (live-bridge/).
//!
//! The Rust orchestrator never speaks platform protocols: it only spawns, watches and reports the local bridge process.
//! Sources come from the operator settings page (persisted in .valentina/config.json) and fall back to the .env values,
//! so one configuration drives both the admin panel and scripts/up.sh.
//!
//! The child is started with kill_on_drop, so a crashed orchestrator never leaves an orphan bridge behind.

use crate::settings::RuntimeSettings;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::time::Duration;

const BRIDGE_SCRIPT: &str = "live-bridge/src/index.mjs";
const NODE_MODULES: &str = "live-bridge/node_modules";
const LOG_PATH: &str = ".valentina/live-bridge.log";
const MAX_LOG_TAIL: usize = 10;
const START_GRACE: Duration = Duration::from_millis(700);

/// Where the bridge should read the sources from. Empty lists disable that platform.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct BridgeSources {
    pub tiktok: Vec<String>,
    pub twitch: Vec<String>,
}

impl BridgeSources {
    pub fn from_settings(settings: &RuntimeSettings) -> Self {
        let tiktok = settings
            .live_tiktok_user
            .clone()
            .unwrap_or_else(|| std::env::var("LIVE_TIKTOK_USER").unwrap_or_default());
        let twitch = settings
            .live_twitch_channel
            .clone()
            .unwrap_or_else(|| std::env::var("LIVE_TWITCH_CHANNEL").unwrap_or_default());
        Self {
            tiktok: split_list(&tiktok),
            twitch: split_list(&twitch),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.tiktok.is_empty() && self.twitch.is_empty()
    }

    pub fn summary(&self) -> String {
        format!(
            "tiktok=[{}] twitch=[{}]",
            self.tiktok.join(","),
            self.twitch.join(",")
        )
    }
}

fn split_list(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(|entry| {
            entry
                .trim()
                .trim_start_matches('@')
                .trim_start_matches('#')
                .to_string()
        })
        .filter(|entry| !entry.is_empty())
        .collect()
}

/// True when the operator did not disable automatic start (default: on).
pub fn auto_start(settings: &RuntimeSettings) -> bool {
    settings.live_auto_start.unwrap_or(true)
}

/// Loopback URL the bridge must post to. Derived from ORCHESTRATOR_BIND so a custom port keeps working.
pub fn orchestrator_url() -> String {
    if let Ok(url) = std::env::var("ORCHESTRATOR_URL") {
        if !url.trim().is_empty() {
            return url.trim().to_string();
        }
    }
    let bind = std::env::var("ORCHESTRATOR_BIND").unwrap_or_else(|_| "127.0.0.1:7878".to_string());
    let port = bind
        .rsplit_once(':')
        .map(|(_, port)| port)
        .unwrap_or("7878");
    format!("http://127.0.0.1:{port}")
}

pub fn dependencies_installed() -> bool {
    Path::new(NODE_MODULES).is_dir()
}

pub fn token_required() -> bool {
    std::env::var("LIVE_BRIDGE_TOKEN").is_ok_and(|value| !value.trim().is_empty())
}

/// The bridge process plus its last observable state.
#[derive(Debug, Default)]
pub struct LiveBridge {
    child: Option<tokio::process::Child>,
    started_unix: Option<u64>,
    last_error: Option<String>,
}

impl LiveBridge {
    /// Refreshes the process handle. Returns true only while the child is alive.
    pub async fn running(&mut self) -> bool {
        let Some(child) = self.child.as_mut() else {
            return false;
        };
        match child.try_wait() {
            Ok(None) => true,
            Ok(Some(status)) => {
                self.child = None;
                self.started_unix = None;
                self.last_error = Some(format!("el puente terminó: {status}"));
                false
            }
            Err(error) => {
                self.last_error = Some(format!("no se pudo leer el proceso del puente: {error}"));
                false
            }
        }
    }

    /// Starts the bridge with the given sources. Fails fast (with the log tail) when node or the dependencies are absent.
    pub async fn start(&mut self, sources: &BridgeSources) -> Result<(), String> {
        if self.running().await {
            return Err("el puente ya está en ejecución".to_string());
        }
        if sources.is_empty() {
            return Err("configura un usuario de TikTok o un canal de Twitch".to_string());
        }
        if !dependencies_installed() {
            return Err(
                "faltan las dependencias del puente: npm --prefix live-bridge install".to_string(),
            );
        }
        if let Some(parent) = Path::new(LOG_PATH).parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("no se pudo preparar la carpeta de registros: {error}"))?;
        }
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(LOG_PATH)
            .map_err(|error| format!("no se pudo abrir {LOG_PATH}: {error}"))?;
        let stderr = log
            .try_clone()
            .map_err(|error| format!("no se pudo duplicar el registro: {error}"))?;

        let mut command = tokio::process::Command::new("node");
        command
            .arg(BRIDGE_SCRIPT)
            .env("ORCHESTRATOR_URL", orchestrator_url())
            .stdin(std::process::Stdio::null())
            .stdout(log)
            .stderr(stderr)
            .kill_on_drop(true);
        apply_list_env(&mut command, "LIVE_TIKTOK_USER", &sources.tiktok);
        apply_list_env(&mut command, "LIVE_TWITCH_CHANNEL", &sources.twitch);
        if token_required() {
            if let Ok(token) = std::env::var("LIVE_BRIDGE_TOKEN") {
                command.env("LIVE_BRIDGE_TOKEN", token);
            }
        }

        let child = command
            .spawn()
            .map_err(|error| format!("no se pudo ejecutar node: {error}"))?;
        self.child = Some(child);
        self.started_unix = Some(cognitive_core::timeutil::unix_now());
        self.last_error = None;
        tokio::time::sleep(START_GRACE).await;
        if !self.running().await {
            let error = self
                .last_error
                .clone()
                .unwrap_or_else(|| "el puente terminó al arrancar".to_string());
            return Err(format!("{error}. Registro: {}", log_tail(4).join(" | ")));
        }
        Ok(())
    }

    pub async fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
        self.started_unix = None;
        self.last_error = None;
    }

    /// Snapshot for the admin page and for GET /api/live/bridge.
    pub async fn status(&mut self, settings: &RuntimeSettings) -> serde_json::Value {
        let running = self.running().await;
        let sources = BridgeSources::from_settings(settings);
        serde_json::json!({
            "running": running,
            "pid": self.child.as_ref().and_then(|child| child.id()),
            "started_unix": self.started_unix,
            "auto_start": auto_start(settings),
            "sources": sources,
            "dependencies": dependencies_installed(),
            "token_required": token_required(),
            "error": self.last_error,
            "log_tail": log_tail(MAX_LOG_TAIL),
        })
    }
}

fn apply_list_env(command: &mut tokio::process::Command, key: &str, values: &[String]) {
    if values.is_empty() {
        command.env(key, "");
    } else {
        command.env(key, values.join(","));
    }
}

/// Last lines of the bridge log for diagnostics (bounded, newest last).
pub fn log_tail(lines: usize) -> Vec<String> {
    let path = PathBuf::from(LOG_PATH);
    let Ok(content) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    let mut tail: Vec<String> = content
        .lines()
        .rev()
        .take(lines)
        .map(|line| {
            let mut line: String = line.chars().take(240).collect();
            if line.is_empty() {
                line = "(línea vacía)".to_string();
            }
            line
        })
        .collect();
    tail.reverse();
    tail
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_and_normalizes_source_lists() {
        let sources = BridgeSources {
            tiktok: split_list(" @rosa, luis ,, "),
            twitch: split_list("#MiCanal"),
        };
        assert_eq!(sources.tiktok, vec!["rosa", "luis"]);
        assert_eq!(sources.twitch, vec!["MiCanal"]);
        assert!(!sources.is_empty());
        assert!(sources.summary().contains("rosa,luis"));
    }

    #[test]
    fn settings_override_the_environment_sources() {
        let settings = RuntimeSettings {
            live_tiktok_user: Some("cuenta".to_string()),
            live_twitch_channel: Some("canal".to_string()),
            ..RuntimeSettings::default()
        };
        let sources = BridgeSources::from_settings(&settings);
        assert_eq!(sources.tiktok, vec!["cuenta"]);
        assert_eq!(sources.twitch, vec!["canal"]);
        assert!(auto_start(&settings));
        let disabled = RuntimeSettings {
            live_auto_start: Some(false),
            ..RuntimeSettings::default()
        };
        assert!(!auto_start(&disabled));
    }

    #[test]
    fn empty_sources_disable_the_bridge() {
        let settings = RuntimeSettings {
            live_tiktok_user: Some(String::new()),
            live_twitch_channel: Some("  ".to_string()),
            ..RuntimeSettings::default()
        };
        assert!(BridgeSources::from_settings(&settings).is_empty());
    }

    #[tokio::test]
    async fn status_reports_a_stopped_bridge_without_starting_anything() {
        let mut bridge = LiveBridge::default();
        let settings = RuntimeSettings::default();
        let status = bridge.status(&settings).await;
        assert_eq!(status["running"], false);
        assert_eq!(status["pid"], serde_json::Value::Null);
        assert_eq!(status["auto_start"], true);
        assert!(status["log_tail"].is_array());
    }

    #[tokio::test]
    async fn start_refuses_an_empty_source_list() {
        let mut bridge = LiveBridge::default();
        let error = bridge
            .start(&BridgeSources::default())
            .await
            .expect_err("empty sources must be rejected");
        assert!(
            error.contains("TikTok") || error.contains("Twitch"),
            "{error}"
        );
    }
}
