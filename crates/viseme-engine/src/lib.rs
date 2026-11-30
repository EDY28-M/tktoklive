use serde::{Deserialize, Serialize};

/// Deepgram Flux TTS (`/v2/speak`) model and prosody configuration.
/// Reference: `wss://api.deepgram.com/v2/speak?model=flux-valentina-es&encoding=linear16&sample_rate=24000&speed=0.8&expressivity=0`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeepgramFluxConfig {
    pub model: String,
    pub sample_rate: u32,
    pub encoding: String,
    /// Speaking rate multiplier (`0.5 ..= 1.5` in `0.05` increments). Reference setup: `0.8` (0.8x).
    pub speed: f32,
    /// Prosodic expressivity register (`-2 ..= 2`; `0` = normal, negative calmer, positive more animated).
    /// Reference setup: `0`.
    pub expressivity: i8,
    pub rest_endpoint: String,
    pub ws_endpoint: String,
}

impl Default for DeepgramFluxConfig {
    fn default() -> Self {
        Self {
            model: "flux-valentina-es".to_string(),
            sample_rate: 24_000,
            encoding: "linear16".to_string(),
            speed: 0.8,
            expressivity: 0,
            rest_endpoint: "https://api.deepgram.com/v2/speak".to_string(),
            ws_endpoint: "wss://api.deepgram.com/v2/speak".to_string(),
        }
    }
}

impl DeepgramFluxConfig {
    /// Clamps `speed` (`0.5 ..= 1.5`) and `expressivity` (`-2 ..= 2`) to Deepgram Flux specification bounds.
    pub fn sanitized(&self) -> Self {
        let mut copy = self.clone();
        copy.speed = ((copy.speed * 20.0).round() / 20.0).clamp(0.5, 1.5);
        copy.expressivity = copy.expressivity.clamp(-2, 2);
        copy
    }

    /// Builds the full `/v2/speak` REST URL for raw 16-bit PCM synthesis (`container=none`).
    pub fn rest_url(&self) -> String {
        let c = self.sanitized();
        format!(
            "{}?model={}&encoding={}&sample_rate={}&container=none&speed={:.1}&expressivity={}",
            c.rest_endpoint, c.model, c.encoding, c.sample_rate, c.speed, c.expressivity
        )
    }

    /// Builds the full `/v2/speak` WebSocket URL for turn-based streaming synthesis.
    pub fn ws_url(&self) -> String {
        let c = self.sanitized();
        format!(
            "{}?model={}&encoding={}&sample_rate={}&speed={:.1}&expressivity={}",
            c.ws_endpoint, c.model, c.encoding, c.sample_rate, c.speed, c.expressivity
        )
    }
}

/// Client-to-server JSON control frames for Deepgram Flux WebSocket (`/v2/speak`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum FluxClientMessage {
    /// Streams text tokens into the active conversational turn.
    Speak { text: String },
    /// Signals the end of the current turn and flushes remaining audio.
    Flush,
    /// Barge-in interruption: halts active speech synthesis and requests `text_spoken` reconciliation.
    Interrupt,
    /// Dynamically adjusts speaking speed (0.5 ..= 1.5) mid-session without reconnecting.
    Configure { speed: f32 },
    /// Gracefully terminates the WebSocket session.
    Close,
}

/// Server-to-client JSON lifecycle events from Deepgram Flux WebSocket (`/v2/speak`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum FluxServerEvent {
    SpeechStarted {
        speech_id: Option<String>,
    },
    Flushed {
        speech_id: Option<String>,
    },
    Interrupted {
        speech_id: Option<String>,
        text_spoken: Option<String>,
    },
    SpeechInterrupted {
        speech_id: Option<String>,
        text_spoken: Option<String>,
    },
    SpeechMetadata {
        speech_id: Option<String>,
    },
    SessionMetadata,
    #[serde(other)]
    Unknown,
}

mod analyzer;
pub use analyzer::{ArkitFrame, SpeechVisemeAnalyzer, CHANNELS, CHANNEL_COUNT};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_flux_valentina_es_v2_endpoint() {
        let cfg = DeepgramFluxConfig::default();
        assert_eq!(cfg.model, "flux-valentina-es");
        assert!((cfg.speed - 0.8).abs() < f32::EPSILON);
        assert_eq!(cfg.expressivity, 0);
        assert_eq!(
            cfg.ws_url(),
            "wss://api.deepgram.com/v2/speak?model=flux-valentina-es&encoding=linear16&sample_rate=24000&speed=0.8&expressivity=0"
        );
        // the REST stream used by the orchestrator must carry the same prosody
        assert!(
            cfg.rest_url().contains("speed=0.8&expressivity=0"),
            "{}",
            cfg.rest_url()
        );
    }

    #[test]
    fn serializes_flux_v2_client_control_messages() {
        let speak = serde_json::to_string(&FluxClientMessage::Speak {
            text: "Hola Carlos".into(),
        })
        .unwrap();
        assert_eq!(speak, r#"{"type":"Speak","text":"Hola Carlos"}"#);

        let flush = serde_json::to_string(&FluxClientMessage::Flush).unwrap();
        assert_eq!(flush, r#"{"type":"Flush"}"#);

        let interrupt = serde_json::to_string(&FluxClientMessage::Interrupt).unwrap();
        assert_eq!(interrupt, r#"{"type":"Interrupt"}"#);
    }
}
