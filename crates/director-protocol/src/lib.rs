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
    /// Every module in canonical order: the screen-rotation policy uses it to cover the whole product.
    pub const ALL: [Self; 15] = [
        Self::Dashboard,
        Self::NewInvoice,
        Self::DocumentsList,
        Self::Pos,
        Self::CashRegister,
        Self::ProductsMigration,
        Self::CustomersSunat,
        Self::InventoryKardex,
        Self::PurchasesSunat,
        Self::TreasuryCompliance,
        Self::SireAccounting,
        Self::QuotationsRecurring,
        Self::WaybillsGre,
        Self::HotelsVertical,
        Self::EcommerceStore,
    ];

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
    OpenDemoModule {
        module: DemoModule,
    },
    /// Any screen of the verified portal route catalog (`knowledge/portal_routes.json`).
    OpenRoute {
        route: String,
    },
    SearchProduct {
        query: String,
    },
    LookupRucOrDni {
        number: String,
    },
    /// Opens a tab of the current page by its visible label.
    OpenTab {
        label: String,
    },
    /// Clicks a visible button or link by its text (destructive labels are refused by the brain and the executor).
    ClickText {
        text: String,
    },
    /// Opens a select/dropdown of the current screen by its visible label and reports the options (read-only).
    OpenSelect {
        label: String,
    },
    /// Clicks one visible option of the open select by its text (destructive options such as «Producción» are refused).
    ChooseOption {
        text: String,
    },
    /// POS: searches a product and adds it to the cart, then opens the charge screen.
    PosSale {
        query: String,
    },
    /// POS: confirms the charge on the payment screen (emits a demo receipt against SUNAT beta).
    PosPay,
    /// Closes the open dialog: the receipt of a finished POS sale through «Nueva venta» (the POS is left ready for the
    /// next sale), any other dialog through its close button. It never presses «Enviar» (e-mail / WhatsApp).
    CloseDialog,
    /// Receipt dialog of a finished POS sale: types this address in its e-mail field and presses its «Enviar».
    /// The address must be one a viewer wrote in the chat (checked by the agent); WhatsApp is never used live.
    SendReceiptEmail {
        email: String,
    },
    /// Agent-only: starts the guided tour of the system's main screens (`cognitive_core::tour`). The agent turns it
    /// into the first stop's route; it is never sent to the portal mirror.
    StartSystemTour,
    /// Agent-only: starts the live demo of the portal access (logout → login → sign in). The agent turns it into the
    /// first live step; it is never sent to the portal mirror.
    StartSessionDemo,
    /// Agent-only: starts the guided walkthrough of the company configuration (tabs, SOAP selectors, certificate,
    /// API credentials). The agent turns it into the first tab and paces the steps; it never reaches the mirror.
    StartCompanyConfig,
    /// Agent-only: starts the user/role/permission walkthrough (`cognitive_core::users_flow`).
    StartUsersDemo,
    /// Live: fills the new-user dialog with a generated demo seller (password hidden) and selects the Seller role.
    PrepareDemoUser,
    /// Live: grants the demo seller the minimum permission tree (Ventas levels, POS, Clientes, Dashboard).
    GrantDemoUserPermissions,
    /// Live: saves the prepared demo user and closes the dialog.
    SaveDemoUser,
    /// Live: signs in with the demo seller created in this session (credentials stay inside the mirror).
    LoginDemoSeller,
    /// Closes the demo tenant's session and leaves the portal login on screen. Only runs when the demo credentials are
    /// configured; it never reads or logs the password.
    LogoutDemo,
    /// Signs back in with the configured demo credentials, returning to the panel. The e-mail/password are typed in the
    /// portal form by the mirror, never spoken.
    LoginDemo,
    /// Scrolls the current page.
    Scroll {
        down: bool,
    },
    HighlightSelector {
        selector_key: String,
    },
    ResetDemo,
}

/// Longest free text a demo action may carry (search terms, tab or button labels).
pub const MAX_ACTION_TEXT: usize = 64;

/// Normalizes a plain e-mail address (`local@domain.tld`, ASCII, at most 100 characters), or `None`.
pub fn normalize_email(value: &str) -> Option<String> {
    let value = value
        .trim()
        .trim_end_matches(['.', ',', ';', ')'])
        .to_ascii_lowercase();
    if value.len() > 100 {
        return None;
    }
    let (local, domain) = value.split_once('@')?;
    let local_ok = !local.is_empty()
        && local.len() <= 64
        && !local.starts_with('.')
        && !local.ends_with('.')
        && local
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '+'));
    let labels: Vec<&str> = domain.split('.').collect();
    let domain_ok = labels.len() >= 2
        && labels.iter().all(|label| {
            !label.is_empty()
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
        && labels
            .last()
            .is_some_and(|tld| tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphabetic()));
    (local_ok && domain_ok).then_some(value)
}

/// First e-mail address written in a text (a viewer's chat comment), normalized.
pub fn find_email(text: &str) -> Option<String> {
    text.split(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '(' | '«' | '»' | '"' | '\''))
        .filter(|word| word.contains('@'))
        .find_map(|word| normalize_email(word.trim_start_matches(':')))
}

/// Whether a route has the shape of a portal path (`/segment/segment`), without query, scheme or traversal.
pub fn is_route_shape(route: &str) -> bool {
    route.starts_with('/')
        && !route.starts_with("//")
        && route.len() <= 80
        && !route.contains("..")
        && route
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '/' | '-' | '_'))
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
    #[error("route {0} is not a portal path")]
    InvalidRoute(String),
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
                DemoAction::SearchProduct { query }
                | DemoAction::PosSale { query }
                | DemoAction::OpenTab { label: query }
                | DemoAction::ClickText { text: query }
                | DemoAction::OpenSelect { label: query }
                | DemoAction::ChooseOption { text: query }
                    if query.chars().count() > MAX_ACTION_TEXT =>
                {
                    return Err(ValidationError::QueryTooLong);
                }
                DemoAction::OpenRoute { route } if !is_route_shape(route) => {
                    return Err(ValidationError::InvalidRoute(route.clone()));
                }
                _ => {}
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::DemoModule;

    #[test]
    fn every_module_has_a_unique_verified_path() {
        let mut paths: Vec<&str> = DemoModule::ALL
            .iter()
            .map(|module| module.tenant_path())
            .collect();
        let total = paths.len();
        assert_eq!(
            total, 15,
            "the canonical module list must cover the whole product"
        );
        paths.sort_unstable();
        paths.dedup();
        assert_eq!(paths.len(), total, "two modules share a tenant path");
    }

    #[test]
    fn finds_only_well_formed_email_addresses() {
        use super::{find_email, normalize_email};
        assert_eq!(
            find_email("mi correo es Rosa.Q@Gmail.com, gracias"),
            Some("rosa.q@gmail.com".into())
        );
        assert_eq!(
            find_email("escríbeme a (luis_88@empresa.com.pe)."),
            Some("luis_88@empresa.com.pe".into())
        );
        assert_eq!(find_email("@valentina hola"), None);
        assert_eq!(normalize_email("a@b"), None);
        assert_eq!(normalize_email("x@-bad.com"), None);
        assert_eq!(normalize_email(".x@ok.com"), None);
        assert_eq!(normalize_email("javascript:alert(1)@x.com"), None);
    }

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
        assert_eq!(DemoModule::ProductsMigration.tenant_path(), "/items");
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
