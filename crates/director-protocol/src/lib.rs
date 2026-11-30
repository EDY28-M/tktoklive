use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Strict whitelist of demo modules verified in `/Volumes/Mac/juniorbardales/Downloads/sunat`.
/// Viewer chat messages can NEVER navigate to arbitrary URLs; the LLM must choose from this enum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DemoModule {
    Dashboard,
    NewInvoice,
    DocumentsList,
    Pos,
    CashRegister,
    ProductsMigration,
    CustomersSunat,
    InventoryKardex,
    PurchasesSunat,
    TreasuryCompliance,
    SireAccounting,
    QuotationsRecurring,
    WaybillsGre,
    HotelsVertical,
    EcommerceStore,
}

impl DemoModule {
    /// Returns the verified relative tenant path on the isolated demo instance (e.g. `http://net.localhost:8080`).
    pub const fn tenant_path(self) -> &'static str {
        match self {
            Self::Dashboard => "/dashboard",
            Self::NewInvoice => "/documents/create",
            Self::DocumentsList => "/documents",
            Self::Pos => "/pos",
            Self::CashRegister => "/cash",
            Self::ProductsMigration => "/items",
            Self::CustomersSunat => "/persons/customers",
            Self::InventoryKardex => "/reports/kardex",
            Self::PurchasesSunat => "/purchases",
            Self::TreasuryCompliance => "/treasury",
            Self::SireAccounting => "/reports/sire/rvie",
            Self::QuotationsRecurring => "/quotations",
            Self::WaybillsGre => "/dispatches",
            Self::HotelsVertical => "/hotels/reception",
            Self::EcommerceStore => "/ecommerce",
        }
    }
}

/// Emotional state targets mapped to ARKit 52 blendshape presets on the 3D humanoid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AvatarEmotion {
    Attentive,
    Friendly,
    Thoughtful,
    Surprised,
    Understanding,
    Enthusiastic,
}

/// Skeletal body/hand gesture clips triggered alongside speech.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AvatarGesture {
    IdleBreath,
    OpenHandExplain,
    NodAffirmative,
    HeadTiltListen,
    PointToScreen,
    CountOnFingers,
    WelcomeWave,
}

/// Target for procedural eye saccades and head look-at constraints.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GazeTarget {
    Camera,
    Screen,
    ChatFeed,
    ThoughtfulUpRight,
}

/// OBS Studio broadcast scene layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BroadcastScene {
    Presenter,
    SoftwareDemo,
    Consulting,
    LeadCapture,
}

/// Commercial consultative stage in the viewer conversion funnel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SalesStage {
    Discovery,
    ValueAdvisory,
    ProductDemonstration,
    ObjectionHandling,
    TrialInvitation,
    MigrationAdvisory,
}

/// Whitelisted action that the Playwright Demo Executor is allowed to perform.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "tool", rename_all = "snake_case")]
pub enum DemoAction {
    OpenDemoModule { module: DemoModule },
    SearchProduct { query: String },
    LookupRucOrDni { number: String },
    HighlightSelector { selector_key: String },
    ResetDemo,
}

/// Structured instruction emitted by the Commercial Brain LLM for every turn.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DirectorCue {
    pub viewer: Option<String>,
    pub intent: String,
    pub speech: String,
    pub emotion: AvatarEmotion,
    pub emotion_intensity: f32,
    pub gesture: AvatarGesture,
    pub gaze: GazeTarget,
    pub scene: BroadcastScene,
    pub actions: Vec<DemoAction>,
    pub sales_stage: SalesStage,
}

#[derive(Debug, Error)]
pub enum ValidationError {
    #[error("speech text must not be empty")]
    EmptySpeech,
    #[error("emotion_intensity ({0}) must be between 0.0 and 1.0")]
    InvalidEmotionIntensity(f32),
    #[error("RUC/DNI lookup must contain only digits (8 or 11 digits), got: {0}")]
    InvalidTaxIdentifier(String),
    #[error("search query exceeds maximum safe length of 64 characters")]
    QueryTooLong,
}

impl DirectorCue {
    /// Enforces security and bounds invariants before dispatching to Deepgram, OBS, Avatar, or Playwright.
    pub fn validate(&self) -> Result<(), ValidationError> {
        if self.speech.trim().is_empty() {
            return Err(ValidationError::EmptySpeech);
        }
        if !(0.0..=1.0).contains(&self.emotion_intensity) {
            return Err(ValidationError::InvalidEmotionIntensity(
                self.emotion_intensity,
            ));
        }
        for action in &self.actions {
            match action {
                DemoAction::LookupRucOrDni { number } => {
                    let is_valid_len = number.len() == 8 || number.len() == 11;
                    if !is_valid_len || !number.chars().all(|c| c.is_ascii_digit()) {
                        return Err(ValidationError::InvalidTaxIdentifier(number.clone()));
                    }
                }
                DemoAction::SearchProduct { query } => {
                    if query.chars().count() > 64 {
                        return Err(ValidationError::QueryTooLong);
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_validates_ferreteria_inventory_cue() {
        let raw_json = r#"{
            "viewer": "Carlos",
            "intent": "inventory_and_excel_migration",
            "speech": "Carlos, qué bueno que ya lleves control en Excel. Te muestro cómo importar tus productos en un clic.",
            "emotion": "friendly",
            "emotion_intensity": 0.65,
            "gesture": "open_hand_explain",
            "gaze": "screen",
            "scene": "software_demo",
            "actions": [
                { "tool": "open_demo_module", "module": "products_migration" }
            ],
            "sales_stage": "product_demonstration"
        }"#;

        let cue: DirectorCue = serde_json::from_str(raw_json).expect("valid director cue JSON");
        assert!(cue.validate().is_ok());
        assert_eq!(
            DemoModule::ProductsMigration.tenant_path(),
            "/items"
        );
    }

    #[test]
    fn rejects_prompt_injection_in_ruc_lookup() {
        let cue = DirectorCue {
            viewer: Some("Attacker".into()),
            intent: "injection".into(),
            speech: "Revisemos este RUC.".into(),
            emotion: AvatarEmotion::Attentive,
            emotion_intensity: 0.5,
            gesture: AvatarGesture::IdleBreath,
            gaze: GazeTarget::Camera,
            scene: BroadcastScene::Presenter,
            actions: vec![DemoAction::LookupRucOrDni {
                number: "20100070970; rm -rf /".into(),
            }],
            sales_stage: SalesStage::Discovery,
        };

        assert!(matches!(
            cue.validate(),
            Err(ValidationError::InvalidTaxIdentifier(_))
        ));
    }
}
