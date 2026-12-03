//! The compact decision frame Valentina emits before speaking, and its strict validation.
//!
//! Every cognitive turn starts with **one** header line, so the orchestrator can validate the intended action and
//! start the avatar/voice pipeline before the full text exists:
//!
//! ```text
//! #V1 i=reply t=inventario m=carismatica mod=kardex sc=demo st=demo to=Rosa n=conecta_con_su_bodega
//! Rosa, eso del kardex te va a sonar...
//! ```
//!
//! Header keys are short on purpose (~30 tokens): they sit between the model's reasoning and the first synthesized
//! sentence, so every extra token costs voice latency. Unknown keys are ignored, invalid enum values are dropped and
//! reported as warnings, and a model that ignores the protocol still gets to speak (headerless fallback).

use director_protocol::{
    AvatarEmotion, AvatarGesture, BroadcastScene, DemoAction, DemoModule, DirectorCue, GazeTarget,
    SalesStage,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Tag that opens the decision frame.
pub const PROTOCOL_TAG: &str = "#V1";
/// A decision frame is one short line; anything longer is treated as ordinary speech.
pub const MAX_HEADER_CHARS: usize = 420;
/// Longest free-form intent slug accepted from the model.
pub const MAX_INTENT_CHARS: usize = 40;
/// Longest topic slug kept in the agent state.
pub const MAX_TOPIC_CHARS: usize = 48;
/// Longest operator-facing note kept in telemetry.
pub const MAX_NOTE_CHARS: usize = 120;
/// Viewers a single turn may address.
pub const MAX_ADDRESSED_VIEWERS: usize = 4;

/// Conversational capability the model chose. These are available actions, never a required sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    /// Start a conversation or a new thread.
    Initiate,
    /// Keep developing the current topic.
    Continue,
    /// Answer a viewer comment.
    Reply,
    /// Answer several related comments together.
    GroupReplies,
    /// Ask the audience something that adds value.
    Ask,
    /// Develop an explanation.
    Explain,
    /// Reflect out loud about something.
    Reflect,
    /// State a reasoned personal perspective.
    Opine,
    /// Contextual joke.
    Joke,
    /// Change the topic.
    ChangeTopic,
    /// Pick up a thread that was left open.
    Resume,
    /// Show a system feature on screen.
    ShowFeature,
    /// Present the offer when it makes sense.
    Offer,
    /// Acknowledge a mistake or correct a previous answer.
    AcknowledgeError,
    /// Observe the chat without speaking.
    Observe,
    /// Stay silent.
    Silence,
    /// Ignore inappropriate content silently.
    Ignore,
    /// Wait for a better moment.
    Wait,
    /// Any other conversational intent the model proposes (executed through authorized actions only).
    Other,
}

impl Capability {
    pub const ALL: [Self; 19] = [
        Self::Initiate,
        Self::Continue,
        Self::Reply,
        Self::GroupReplies,
        Self::Ask,
        Self::Explain,
        Self::Reflect,
        Self::Opine,
        Self::Joke,
        Self::ChangeTopic,
        Self::Resume,
        Self::ShowFeature,
        Self::Offer,
        Self::AcknowledgeError,
        Self::Observe,
        Self::Silence,
        Self::Ignore,
        Self::Wait,
        Self::Other,
    ];

    /// Compact protocol code.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Initiate => "init",
            Self::Continue => "continue",
            Self::Reply => "reply",
            Self::GroupReplies => "group",
            Self::Ask => "ask",
            Self::Explain => "explain",
            Self::Reflect => "reflect",
            Self::Opine => "opine",
            Self::Joke => "joke",
            Self::ChangeTopic => "topic",
            Self::Resume => "resume",
            Self::ShowFeature => "feature",
            Self::Offer => "offer",
            Self::AcknowledgeError => "apology",
            Self::Observe => "observe",
            Self::Silence => "silence",
            Self::Ignore => "ignore",
            Self::Wait => "wait",
            Self::Other => "other",
        }
    }

    pub fn parse(code: &str) -> Option<Self> {
        Some(match code.trim().to_ascii_lowercase().as_str() {
            "init" | "iniciar" => Self::Initiate,
            "continue" | "continuar" => Self::Continue,
            "reply" | "responder" => Self::Reply,
            "group" | "agrupar" => Self::GroupReplies,
            "ask" | "preguntar" => Self::Ask,
            "explain" | "explicar" => Self::Explain,
            "reflect" | "reflexionar" => Self::Reflect,
            "opine" | "opinar" => Self::Opine,
            "joke" | "broma" => Self::Joke,
            "topic" | "cambiar_tema" => Self::ChangeTopic,
            "resume" | "retomar" => Self::Resume,
            "feature" | "mostrar" => Self::ShowFeature,
            "offer" | "oferta" => Self::Offer,
            "apology" | "disculpa" => Self::AcknowledgeError,
            "observe" | "observar" => Self::Observe,
            "silence" | "silencio" => Self::Silence,
            "ignore" | "ignorar" => Self::Ignore,
            "wait" | "esperar" => Self::Wait,
            "other" | "otro" => Self::Other,
            _ => return None,
        })
    }

    /// Spanish label for the operator dashboard.
    pub const fn label_es(self) -> &'static str {
        match self {
            Self::Initiate => "iniciar conversación",
            Self::Continue => "continuar tema",
            Self::Reply => "responder comentario",
            Self::GroupReplies => "agrupar comentarios",
            Self::Ask => "formular pregunta",
            Self::Explain => "desarrollar explicación",
            Self::Reflect => "reflexionar",
            Self::Opine => "expresar perspectiva",
            Self::Joke => "broma contextual",
            Self::ChangeTopic => "cambiar de tema",
            Self::Resume => "retomar conversación",
            Self::ShowFeature => "mostrar funcionalidad",
            Self::Offer => "presentar oferta",
            Self::AcknowledgeError => "reconocer error",
            Self::Observe => "observar el chat",
            Self::Silence => "permanecer en silencio",
            Self::Ignore => "ignorar contenido inapropiado",
            Self::Wait => "esperar un mejor momento",
            Self::Other => "otra intención",
        }
    }

    /// Whether the capability implies a spoken intervention (counts against the consecutive-intervention cap).
    pub const fn speaks(self) -> bool {
        !matches!(
            self,
            Self::Observe | Self::Silence | Self::Ignore | Self::Wait
        )
    }
}

/// Avatar expression preset chosen by the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mood {
    Alegre,
    Carismatica,
    Confiada,
    Pensativa,
    Sorprendida,
    Preocupada,
}

impl Mood {
    pub const ALL: [Self; 6] = [
        Self::Alegre,
        Self::Carismatica,
        Self::Confiada,
        Self::Pensativa,
        Self::Sorprendida,
        Self::Preocupada,
    ];

    pub const fn code(self) -> &'static str {
        match self {
            Self::Alegre => "alegre",
            Self::Carismatica => "carismatica",
            Self::Confiada => "confiada",
            Self::Pensativa => "pensativa",
            Self::Sorprendida => "sorprendida",
            Self::Preocupada => "preocupada",
        }
    }

    pub fn parse(code: &str) -> Option<Self> {
        Some(match code.trim().to_ascii_lowercase().as_str() {
            "alegre" => Self::Alegre,
            "carismatica" | "carismática" => Self::Carismatica,
            "confiada" => Self::Confiada,
            "pensativa" => Self::Pensativa,
            "sorprendida" => Self::Sorprendida,
            "preocupada" => Self::Preocupada,
            _ => return None,
        })
    }

    pub const fn emotion(self) -> AvatarEmotion {
        match self {
            Self::Alegre => AvatarEmotion::Enthusiastic,
            Self::Carismatica => AvatarEmotion::Friendly,
            Self::Confiada => AvatarEmotion::Attentive,
            Self::Pensativa => AvatarEmotion::Thoughtful,
            Self::Sorprendida => AvatarEmotion::Surprised,
            Self::Preocupada => AvatarEmotion::Understanding,
        }
    }

    pub const fn default_gesture(self) -> AvatarGesture {
        match self {
            Self::Alegre => AvatarGesture::WelcomeWave,
            Self::Carismatica => AvatarGesture::OpenHandExplain,
            Self::Confiada => AvatarGesture::NodAffirmative,
            Self::Pensativa => AvatarGesture::HeadTiltListen,
            Self::Sorprendida => AvatarGesture::OpenHandExplain,
            Self::Preocupada => AvatarGesture::HeadTiltListen,
        }
    }

    pub const fn default_gaze(self) -> GazeTarget {
        match self {
            Self::Pensativa => GazeTarget::ThoughtfulUpRight,
            _ => GazeTarget::Camera,
        }
    }
}

/// How strongly the turn pushes the commercial offer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum OfferIntent {
    #[default]
    None,
    /// Mention the trial/WhatsApp only if it fits the conversation.
    Soft,
    /// Explicit call to action (subject to the commercial cooldown).
    Direct,
}

impl OfferIntent {
    pub const fn code(self) -> &'static str {
        match self {
            Self::None => "0",
            Self::Soft => "soft",
            Self::Direct => "direct",
        }
    }

    pub fn parse(code: &str) -> Self {
        match code.trim().to_ascii_lowercase().as_str() {
            "soft" | "suave" | "1" | "si" | "sí" | "true" => Self::Soft,
            "direct" | "directa" | "fuerte" | "2" | "cta" => Self::Direct,
            _ => Self::None,
        }
    }

    pub const fn is_offer(self) -> bool {
        !matches!(self, Self::None)
    }
}

/// Where the decision came from (operational telemetry, not model reasoning).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionSource {
    /// Full model decision with a valid header.
    Model,
    /// Model spoke without a header; defaults were applied and the context was kept.
    ModelPlain,
    /// Deterministic contingency line (provider failed or rules-only mode).
    Contingency,
    /// Operator action from the dashboard.
    Operator,
    /// Scheduler/validation forced silence.
    Silence,
}

impl DecisionSource {
    pub const fn label_es(self) -> &'static str {
        match self {
            Self::Model => "modelo",
            Self::ModelPlain => "modelo (sin metadatos)",
            Self::Contingency => "contingencia",
            Self::Operator => "operador",
            Self::Silence => "silencio",
        }
    }
}

/// One validated decision of the cognitive loop.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Decision {
    pub capability: Capability,
    /// Intent slug, either one of the known codes or a free-form proposal from the model.
    pub intent: String,
    pub speak: bool,
    pub topic: Option<String>,
    pub mood: Option<Mood>,
    pub energy: f32,
    pub module: Option<DemoModule>,
    /// Screen of the verified portal catalog to open (validated by the orchestrator against the catalog).
    #[serde(default)]
    pub route: Option<String>,
    /// One live action on the open screen (search, RUC lookup, tab, click, POS sale).
    #[serde(default)]
    pub action: Option<DemoAction>,
    pub scene: Option<BroadcastScene>,
    pub sales_stage: Option<SalesStage>,
    pub offer: OfferIntent,
    pub reply_to: Vec<String>,
    /// Short operational note shown to the operator (never the model's private reasoning).
    pub note: Option<String>,
    pub source: DecisionSource,
    /// Why the orchestrator adjusted or silenced this decision.
    pub reason: Option<String>,
    pub warnings: Vec<String>,
}

impl Decision {
    /// A decision that produces no speech and no avatar movement.
    pub fn silence(source: DecisionSource, reason: impl Into<String>) -> Self {
        Self {
            capability: Capability::Silence,
            intent: "silence".to_string(),
            speak: false,
            topic: None,
            mood: None,
            energy: 0.4,
            module: None,
            route: None,
            action: None,
            scene: None,
            sales_stage: None,
            offer: OfferIntent::None,
            reply_to: Vec::new(),
            note: None,
            source,
            reason: Some(reason.into()),
            warnings: Vec::new(),
        }
    }

    /// Whether this decision is a spoken intervention.
    pub fn is_intervention(&self) -> bool {
        self.speak && self.capability.speaks()
    }

    /// Applies the decision metadata onto a DirectorCue; the spoken text is filled from the stream.
    pub fn apply_to_cue(&self, cue: &mut DirectorCue) {
        cue.intent = if self.intent.is_empty() {
            self.capability.code().to_string()
        } else {
            self.intent.clone()
        };
        if let Some(mood) = self.mood {
            cue.emotion = mood.emotion();
            cue.emotion_intensity = self.energy.clamp(0.0, 1.0);
            if cue.actions.is_empty() {
                cue.gesture = mood.default_gesture();
                cue.gaze = mood.default_gaze();
            }
        }
        // Authorized environment control comes only from this decision: a catalog route (or a legacy module), then at
        // most one live action. A pre-filled cue (the keyword responder guesses a module for replies) must not move
        // the screen on its own, or the demo jumps to pages nobody chose.
        cue.actions.clear();
        if let Some(route) = &self.route {
            cue.actions.push(DemoAction::OpenRoute {
                route: route.clone(),
            });
        } else if let Some(module) = self.module {
            cue.actions.push(DemoAction::OpenDemoModule { module });
        }
        if let Some(action) = &self.action {
            cue.actions.push(action.clone());
        }
        if self.route.is_some() || self.module.is_some() || self.action.is_some() {
            cue.gaze = GazeTarget::Screen;
            cue.scene = BroadcastScene::SoftwareDemo;
        }
        if let Some(scene) = self.scene {
            cue.scene = scene;
        }
        if let Some(stage) = self.sales_stage {
            cue.sales_stage = stage;
        }
    }

    /// Compact operator label: "mostrar funcionalidad · kardex · oferta soft".
    pub fn action_label(&self) -> String {
        let mut parts = vec![self.capability.label_es().to_string()];
        if let Some(route) = &self.route {
            parts.push(route.clone());
        } else if let Some(module) = self.module {
            parts.push(module_code(module).to_string());
        }
        if let Some(action) = &self.action {
            parts.push(action_label_es(action));
        }
        if let Some(scene) = self.scene {
            parts.push(format!("escena {}", scene_code(scene)));
        }
        if self.offer.is_offer() {
            parts.push(format!("oferta {}", self.offer.code()));
        }
        parts.join(" · ")
    }
}

/// Compact short code of a demo module (protocol + telemetry).
pub const fn module_code(module: DemoModule) -> &'static str {
    match module {
        DemoModule::Dashboard => "dashboard",
        DemoModule::NewInvoice => "facturar",
        DemoModule::DocumentsList => "documentos",
        DemoModule::Pos => "pos",
        DemoModule::CashRegister => "caja",
        DemoModule::ProductsMigration => "productos",
        DemoModule::CustomersSunat => "clientes",
        DemoModule::InventoryKardex => "kardex",
        DemoModule::PurchasesSunat => "compras",
        DemoModule::TreasuryCompliance => "tesoreria",
        DemoModule::SireAccounting => "sire",
        DemoModule::QuotationsRecurring => "cotizaciones",
        DemoModule::WaybillsGre => "gre",
        DemoModule::HotelsVertical => "hoteles",
        DemoModule::EcommerceStore => "tienda",
    }
}

/// All demo modules, used as the documented whitelist in the prompt.
pub const ALL_MODULE_CODES: [&str; 15] = [
    "dashboard",
    "facturar",
    "documentos",
    "pos",
    "caja",
    "productos",
    "clientes",
    "kardex",
    "compras",
    "tesoreria",
    "sire",
    "cotizaciones",
    "gre",
    "hoteles",
    "tienda",
];

pub fn parse_module(code: &str) -> Option<DemoModule> {
    Some(match code.trim().to_ascii_lowercase().as_str() {
        "dashboard" | "inicio" => DemoModule::Dashboard,
        "facturar" | "factura" => DemoModule::NewInvoice,
        "documentos" | "docs" => DemoModule::DocumentsList,
        "pos" => DemoModule::Pos,
        "caja" => DemoModule::CashRegister,
        "productos" | "productos_excel" => DemoModule::ProductsMigration,
        "clientes" => DemoModule::CustomersSunat,
        "kardex" | "inventario" => DemoModule::InventoryKardex,
        "compras" => DemoModule::PurchasesSunat,
        "tesoreria" | "tesorería" => DemoModule::TreasuryCompliance,
        "sire" | "contabilidad" => DemoModule::SireAccounting,
        "cotizaciones" => DemoModule::QuotationsRecurring,
        "gre" | "guias" | "guías" => DemoModule::WaybillsGre,
        "hoteles" => DemoModule::HotelsVertical,
        "tienda" | "ecommerce" => DemoModule::EcommerceStore,
        _ => return None,
    })
}

/// Button/link labels the live demo never clicks, whatever the chat or the model asks: they delete, disable,
/// log out or move the portal out of SUNAT demo mode.
const DESTRUCTIVE_LABELS: &[&str] = &[
    "eliminar",
    "borrar",
    "anular",
    "inhabilitar",
    "deshabilitar",
    "desactivar",
    "dar de baja",
    "cerrar sesion",
    "cerrar sesión",
    "salir",
    "logout",
    "restablecer",
    "resetear",
    "vaciar",
    "produccion",
    "producción",
];

pub fn is_destructive_label(text: &str) -> bool {
    let lower = text.to_lowercase();
    DESTRUCTIVE_LABELS.iter().any(|word| lower.contains(word))
}

/// Parses `act=kind:argument` (spaces written as `_`): buscar:texto, ruc:20123456789, tab:Texto, clic:Texto,
/// venta:producto, pagar, cerrar, bajar, subir.
pub fn parse_action(value: &str) -> Result<DemoAction, String> {
    let (kind, arg) = value.split_once(':').unwrap_or((value, ""));
    let text = keep_chars(arg, director_protocol::MAX_ACTION_TEXT, true)
        .replace('_', " ")
        .trim()
        .to_string();
    let needs_text = |action: DemoAction| {
        if text.is_empty() {
            Err(format!("acción sin texto: {value}"))
        } else {
            Ok(action)
        }
    };
    match kind.trim().to_lowercase().as_str() {
        "buscar" | "search" => needs_text(DemoAction::SearchProduct {
            query: text.clone(),
        }),
        "ruc" => {
            let digits: String = arg.chars().filter(|c| c.is_ascii_digit()).collect();
            if digits.len() == 11 && (digits.starts_with("10") || digits.starts_with("20")) {
                Ok(DemoAction::LookupRucOrDni { number: digits })
            } else {
                Err(format!("RUC inválido: {arg}"))
            }
        }
        // A DNI shows a private person's full name on a public stream: never looked up live.
        "dni" => Err("consulta de DNI no permitida en vivo".to_string()),
        "tab" | "pestana" | "pestaña" => needs_text(DemoAction::OpenTab {
            label: text.clone(),
        }),
        "clic" | "click" => {
            if is_destructive_label(&text) {
                Err(format!("clic bloqueado (destructivo): {text}"))
            } else {
                needs_text(DemoAction::ClickText { text: text.clone() })
            }
        }
        "selector" | "select" | "desplegar" | "abrir_selector" => {
            needs_text(DemoAction::OpenSelect {
                label: text.clone(),
            })
        }
        "opcion" | "opción" | "elegir" | "option" => {
            if is_destructive_label(&text) {
                Err(format!("opción bloqueada (destructiva): {text}"))
            } else {
                needs_text(DemoAction::ChooseOption { text: text.clone() })
            }
        }
        "venta" | "vender" => Ok(DemoAction::PosSale {
            query: text.clone(),
        }),
        "pagar" | "cobrar" => Ok(DemoAction::PosPay),
        "cerrar" | "nueva_venta" | "nuevaventa" => Ok(DemoAction::CloseDialog),
        "recorrido" | "tour" | "modulos" | "módulos" => Ok(DemoAction::StartSystemTour),
        "sesion" | "sesión" | "acceso" => Ok(DemoAction::StartSessionDemo),
        "empresa" | "configuracion_empresa" | "configurar_empresa" | "compania" | "compañia" => {
            Ok(DemoAction::StartCompanyConfig)
        }
        "usuarios" | "usuario" | "permisos" | "roles" | "vendedor" | "usuarios_locales" => {
            Ok(DemoAction::StartUsersDemo)
        }
        "entrar" | "ingresar" | "iniciar_sesion" | "iniciar_sesión" | "login" => {
            Ok(DemoAction::LoginDemo)
        }
        // The address is checked on the raw argument (the text filter above drops '@'); the agent also requires it to
        // come from a viewer's own comment.
        "correo" | "email" | "enviar_correo" => director_protocol::normalize_email(arg)
            .map(|email| DemoAction::SendReceiptEmail { email })
            .ok_or_else(|| format!("correo inválido: {arg}")),
        "bajar" => Ok(DemoAction::Scroll { down: true }),
        "subir" => Ok(DemoAction::Scroll { down: false }),
        _ => Err(format!("acción desconocida: {value}")),
    }
}

/// Spanish label of a live action for the operator dashboard.
pub fn action_label_es(action: &DemoAction) -> String {
    match action {
        DemoAction::SearchProduct { query } => format!("buscar «{query}»"),
        DemoAction::LookupRucOrDni { number } => format!("consulta SUNAT {number}"),
        DemoAction::OpenTab { label } => format!("pestaña «{label}»"),
        DemoAction::ClickText { text } => format!("clic «{text}»"),
        DemoAction::OpenSelect { label } => format!("abrir selector «{label}»"),
        DemoAction::ChooseOption { text } => format!("elegir «{text}»"),
        DemoAction::PosSale { query } if query.is_empty() => "venta POS".to_string(),
        DemoAction::PosSale { query } => format!("venta POS «{query}»"),
        DemoAction::PosPay => "cobrar venta".to_string(),
        DemoAction::CloseDialog => "cerrar ventana".to_string(),
        DemoAction::SendReceiptEmail { .. } => "enviar comprobante por correo".to_string(),
        DemoAction::StartSystemTour => "recorrido del sistema".to_string(),
        DemoAction::StartSessionDemo => "demostración de acceso".to_string(),
        DemoAction::StartCompanyConfig => "configuración de la empresa".to_string(),
        DemoAction::StartUsersDemo => "usuarios y permisos".to_string(),
        DemoAction::PrepareDemoUser => "preparar usuario vendedor".to_string(),
        DemoAction::GrantDemoUserPermissions => "asignar permisos del vendedor".to_string(),
        DemoAction::SaveDemoUser => "guardar usuario vendedor".to_string(),
        DemoAction::LoginDemoSeller => "entrar como vendedor demo".to_string(),
        DemoAction::LogoutDemo => "cerrar la sesión demo y mostrar el login".to_string(),
        DemoAction::LoginDemo => "iniciar sesión en la demo".to_string(),
        DemoAction::Scroll { down: true } => "bajar".to_string(),
        DemoAction::Scroll { down: false } => "subir".to_string(),
        DemoAction::OpenRoute { route } => route.clone(),
        DemoAction::OpenDemoModule { module } => module_code(*module).to_string(),
        DemoAction::HighlightSelector { selector_key } => format!("resaltar {selector_key}"),
        DemoAction::ResetDemo => "reiniciar demo".to_string(),
    }
}

pub const fn scene_code(scene: BroadcastScene) -> &'static str {
    match scene {
        BroadcastScene::Presenter => "presenter",
        BroadcastScene::SoftwareDemo => "demo",
        BroadcastScene::Consulting => "consulting",
        BroadcastScene::LeadCapture => "lead",
    }
}

pub const ALL_SCENE_CODES: [&str; 4] = ["presenter", "demo", "consulting", "lead"];

pub fn parse_scene(code: &str) -> Option<BroadcastScene> {
    Some(match code.trim().to_ascii_lowercase().as_str() {
        "presenter" | "presentadora" => BroadcastScene::Presenter,
        "demo" | "software" => BroadcastScene::SoftwareDemo,
        "consulting" | "consultoria" | "consultoría" => BroadcastScene::Consulting,
        "lead" | "oferta" => BroadcastScene::LeadCapture,
        _ => return None,
    })
}

pub const fn sales_code(stage: SalesStage) -> &'static str {
    match stage {
        SalesStage::Discovery => "discovery",
        SalesStage::ValueAdvisory => "value",
        SalesStage::ProductDemonstration => "demo",
        SalesStage::ObjectionHandling => "objection",
        SalesStage::TrialInvitation => "trial",
        SalesStage::MigrationAdvisory => "migration",
    }
}

pub const ALL_SALES_CODES: [&str; 6] = [
    "discovery",
    "value",
    "demo",
    "objection",
    "trial",
    "migration",
];

pub fn parse_sales(code: &str) -> Option<SalesStage> {
    Some(match code.trim().to_ascii_lowercase().as_str() {
        "discovery" | "descubrir" => SalesStage::Discovery,
        "value" | "valor" => SalesStage::ValueAdvisory,
        "demo" | "demostrar" => SalesStage::ProductDemonstration,
        "objection" | "objecion" | "objeción" => SalesStage::ObjectionHandling,
        "trial" | "prueba" => SalesStage::TrialInvitation,
        "migration" | "migracion" | "migración" => SalesStage::MigrationAdvisory,
        _ => return None,
    })
}

/// Parsed header line before it becomes a Decision.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DecisionHeader {
    pub speak: Option<bool>,
    pub capability: Option<Capability>,
    pub intent_raw: Option<String>,
    pub topic: Option<String>,
    pub mood: Option<Mood>,
    pub energy: Option<f32>,
    pub module: Option<DemoModule>,
    pub route: Option<String>,
    pub action: Option<DemoAction>,
    pub scene: Option<BroadcastScene>,
    pub sales_stage: Option<SalesStage>,
    pub offer: Option<OfferIntent>,
    pub reply_to: Vec<String>,
    pub note: Option<String>,
    pub warnings: Vec<String>,
}

impl DecisionHeader {
    /// Turns the header into a decision, applying protocol defaults for omitted fields.
    pub fn into_decision(self, source: DecisionSource) -> Decision {
        let capability = self.capability.unwrap_or(Capability::Other);
        let intent = self
            .intent_raw
            .filter(|i| !i.is_empty())
            .unwrap_or_else(|| capability.code().to_string());
        Decision {
            capability,
            intent,
            speak: self.speak.unwrap_or(true),
            topic: self.topic,
            mood: self.mood,
            energy: self.energy.unwrap_or(0.7).clamp(0.0, 1.0),
            module: self.module,
            route: self.route,
            action: self.action,
            scene: self.scene,
            sales_stage: self.sales_stage,
            offer: self.offer.unwrap_or_default(),
            reply_to: self.reply_to,
            note: self.note,
            source,
            reason: None,
            warnings: self.warnings,
        }
    }
}

/// Why a candidate header line was rejected.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum HeaderError {
    #[error("la línea no empieza con el protocolo del encabezado")]
    NotAFrame,
    #[error("el encabezado de decisión no tiene campos")]
    Empty,
    #[error("el encabezado de decisión es demasiado largo")]
    TooLong,
}

fn keep_chars(value: &str, max: usize, spaces_as_underscore: bool) -> String {
    let mut out = String::with_capacity(value.len().min(max));
    let mut count = 0_usize;
    for c in value.chars() {
        if count >= max {
            break;
        }
        let mapped = if spaces_as_underscore && c.is_whitespace() {
            '_'
        } else if c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ',' | ':' | '\'') {
            c
        } else {
            continue;
        };
        out.push(mapped);
        count += 1;
    }
    out.trim_matches('_').to_string()
}

fn parse_viewers(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(|name| {
            keep_chars(name, 24, true)
                .replace('_', " ")
                .trim()
                .to_string()
        })
        .filter(|name| !name.is_empty())
        .take(MAX_ADDRESSED_VIEWERS)
        .collect()
}

/// Parses one protocol line into a header. Unknown keys are ignored; invalid values become warnings.
pub fn parse_header_line(line: &str) -> Result<DecisionHeader, HeaderError> {
    let trimmed = line.trim();
    if trimmed.chars().count() > MAX_HEADER_CHARS {
        return Err(HeaderError::TooLong);
    }
    let rest = trimmed
        .strip_prefix(PROTOCOL_TAG)
        .ok_or(HeaderError::NotAFrame)?
        .trim();
    let mut header = DecisionHeader::default();
    let mut fields = 0_u32;
    for token in rest.split_whitespace() {
        let Some((key, value)) = token.split_once('=') else {
            continue;
        };
        if value.is_empty() {
            continue;
        }
        fields += 1;
        match key.to_ascii_lowercase().as_str() {
            "s" | "speak" => {
                header.speak = Some(!matches!(
                    value.to_ascii_lowercase().as_str(),
                    "0" | "no" | "false"
                ));
            }
            "i" | "intent" => {
                let slug = keep_chars(value, MAX_INTENT_CHARS, true).to_ascii_lowercase();
                match Capability::parse(&slug) {
                    Some(capability) => {
                        header.capability = Some(capability);
                        header.intent_raw = Some(slug);
                    }
                    None => {
                        header.capability = Some(Capability::Other);
                        if slug.is_empty() {
                            header.warnings.push(format!("intención inválida: {value}"));
                        } else {
                            header.intent_raw = Some(slug);
                        }
                    }
                }
            }
            "t" | "topic" => {
                let topic = keep_chars(value, MAX_TOPIC_CHARS, true).replace('_', " ");
                if !topic.is_empty() {
                    header.topic = Some(topic);
                }
            }
            "m" | "mood" => match Mood::parse(value) {
                Some(mood) => header.mood = Some(mood),
                None => header.warnings.push(format!("ánimo desconocido: {value}")),
            },
            "e" | "energy" => match value.parse::<f32>() {
                Ok(energy) => header.energy = Some(energy.clamp(0.0, 1.0)),
                Err(_) => header.warnings.push(format!("energía inválida: {value}")),
            },
            "mod" | "module" => match parse_module(value) {
                Some(module) => header.module = Some(module),
                None => header
                    .warnings
                    .push(format!("módulo no autorizado: {value}")),
            },
            "pg" | "page" | "ruta" => {
                let route = value.trim_end_matches('/').to_ascii_lowercase();
                if director_protocol::is_route_shape(&route) {
                    header.route = Some(route);
                } else {
                    header.warnings.push(format!("ruta inválida: {value}"));
                }
            }
            "act" | "action" | "accion" => match parse_action(value) {
                Ok(action) => header.action = Some(action),
                Err(reason) => header.warnings.push(reason),
            },
            "sc" | "scene" => match parse_scene(value) {
                Some(scene) => header.scene = Some(scene),
                None => header
                    .warnings
                    .push(format!("escena no autorizada: {value}")),
            },
            "st" | "sales" => match parse_sales(value) {
                Some(stage) => header.sales_stage = Some(stage),
                None => header
                    .warnings
                    .push(format!("etapa comercial inválida: {value}")),
            },
            "o" | "offer" => header.offer = Some(OfferIntent::parse(value)),
            "to" | "reply_to" => header.reply_to = parse_viewers(value),
            "n" | "note" => {
                let note = keep_chars(value, MAX_NOTE_CHARS, true).replace('_', " ");
                if !note.is_empty() {
                    header.note = Some(note);
                }
            }
            _ => {}
        }
    }
    if fields == 0 {
        return Err(HeaderError::Empty);
    }
    Ok(header)
}

/// Incremental parser that separates the decision frame from the streamed speech.
///
/// The orchestrator feeds text deltas as they arrive; anything returned is speech that can go to TTS immediately.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum ParserState {
    #[default]
    Undecided,
    Header,
    Plain,
}

#[derive(Debug, Default)]
pub struct FrameParser {
    buf: String,
    state: ParserState,
    header: Option<DecisionHeader>,
    header_error: Option<HeaderError>,
}

impl FrameParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds a streamed delta and returns the speakable text available now.
    pub fn push(&mut self, delta: &str) -> String {
        match self.state {
            ParserState::Plain => delta.to_string(),
            ParserState::Header => {
                if self.buf.is_empty() {
                    delta.to_string()
                } else {
                    let mut out = std::mem::take(&mut self.buf);
                    out.push_str(delta);
                    out
                }
            }
            ParserState::Undecided => {
                self.buf.push_str(delta);
                let trimmed = self.buf.trim_start();
                if trimmed.is_empty() {
                    return String::new();
                }
                if !trimmed.starts_with('#') {
                    self.state = ParserState::Plain;
                    return std::mem::take(&mut self.buf);
                }
                let trimmed_owned = trimmed.to_string();
                if let Some(newline) = trimmed_owned.find('\n') {
                    let line = &trimmed_owned[..newline];
                    let rest = trimmed_owned[newline + 1..].to_string();
                    match parse_header_line(line) {
                        Ok(header) => {
                            self.header = Some(header);
                            self.state = ParserState::Header;
                            self.buf.clear();
                            return rest;
                        }
                        Err(err) => {
                            self.header_error = Some(err);
                            // Not our protocol: speak everything as-is (headerless fallback).
                            self.state = ParserState::Plain;
                            return std::mem::take(&mut self.buf);
                        }
                    }
                }
                // A model that forgets the newline after the frame can be recognised as soon as a complete
                // speech token follows the k=v fields; otherwise wait for the newline or the size cap.
                if let Some((header, rest)) = split_inline_header(&trimmed_owned) {
                    self.header = Some(header);
                    self.state = ParserState::Header;
                    self.buf.clear();
                    return rest;
                }
                if trimmed_owned.chars().count() > MAX_HEADER_CHARS {
                    self.state = ParserState::Plain;
                    return std::mem::take(&mut self.buf);
                }
                String::new()
            }
        }
    }

    /// Flushes whatever was still buffered at the end of the stream.
    pub fn finish(&mut self) -> String {
        match self.state {
            ParserState::Plain | ParserState::Header => std::mem::take(&mut self.buf),
            ParserState::Undecided => {
                let buffered = std::mem::take(&mut self.buf);
                let trimmed = buffered.trim_start().to_string();
                if !trimmed.starts_with('#') {
                    return buffered;
                }
                // A silence decision is often the whole reply with no trailing newline ("#V1 s=0 i=silence").
                if let Ok(header) = parse_header_line(&trimmed) {
                    self.header = Some(header);
                    self.state = ParserState::Header;
                    return String::new();
                }
                if let Some((header, rest)) = split_inline_header(&trimmed) {
                    self.header = Some(header);
                    self.state = ParserState::Header;
                    return rest;
                }
                self.header_error = Some(HeaderError::NotAFrame);
                String::new()
            }
        }
    }

    pub fn header(&self) -> Option<&DecisionHeader> {
        self.header.as_ref()
    }

    pub fn take_header(&mut self) -> Option<DecisionHeader> {
        self.header.take()
    }

    /// True when no protocol frame was found and the stream is plain speech.
    pub fn is_headerless(&self) -> bool {
        self.state == ParserState::Plain
            || (self.state == ParserState::Undecided && self.header.is_none())
    }

    pub fn header_error(&self) -> Option<&HeaderError> {
        self.header_error.as_ref()
    }
}

/// Splits "k=v k=v ... rest of the speech" when the model forgets the newline after the frame.
///
/// Only splits when the speech token that follows the fields is already complete (followed by whitespace), so a
/// partially streamed token is never misread as speech.
fn split_inline_header(text: &str) -> Option<(DecisionHeader, String)> {
    if !text.starts_with(PROTOCOL_TAG) {
        return None;
    }
    let mut cursor = PROTOCOL_TAG.len();
    let mut fields_end = cursor;
    let mut fields = 0_usize;
    let mut speech_start: Option<usize> = None;
    while cursor < text.len() {
        while let Some(c) = text[cursor..].chars().next() {
            if c.is_whitespace() {
                cursor += c.len_utf8();
            } else {
                break;
            }
        }
        if cursor >= text.len() {
            break;
        }
        let start = cursor;
        while let Some(c) = text[cursor..].chars().next() {
            if c.is_whitespace() {
                break;
            }
            cursor += c.len_utf8();
        }
        let token = &text[start..cursor];
        let is_field = match token.split_once('=') {
            Some((key, value)) => {
                !value.is_empty()
                    && matches!(
                        key.to_ascii_lowercase().as_str(),
                        "s" | "i"
                            | "t"
                            | "m"
                            | "e"
                            | "mod"
                            | "sc"
                            | "st"
                            | "o"
                            | "to"
                            | "n"
                            | "speak"
                            | "intent"
                            | "topic"
                            | "mood"
                            | "energy"
                            | "module"
                            | "scene"
                            | "sales"
                            | "offer"
                            | "reply_to"
                            | "note"
                            | "pg"
                            | "page"
                            | "ruta"
                            | "act"
                            | "action"
                            | "accion"
                    )
            }
            None => false,
        };
        if !is_field {
            let terminated = cursor < text.len();
            if terminated {
                speech_start = Some(start);
            }
            break;
        }
        fields += 1;
        fields_end = cursor;
    }
    let speech_start = speech_start?;
    if fields == 0 {
        return None;
    }
    let header = parse_header_line(&text[..fields_end]).ok()?;
    Some((header, text[speech_start..].trim_start().to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_cue() -> DirectorCue {
        DirectorCue {
            viewer: None,
            intent: String::new(),
            speech: "x".into(),
            emotion: AvatarEmotion::Friendly,
            emotion_intensity: 0.5,
            gesture: AvatarGesture::IdleBreath,
            gaze: GazeTarget::Camera,
            scene: BroadcastScene::Presenter,
            actions: vec![],
            sales_stage: SalesStage::Discovery,
        }
    }

    #[test]
    fn parses_a_full_decision_frame() {
        let line = "#V1 i=reply s=1 t=inventario_de_ferreteria m=carismatica e=0.8 mod=kardex sc=demo st=demo o=soft to=Rosa,Luis n=conecta_con_su_bodega";
        let header = parse_header_line(line).expect("frame");
        assert_eq!(header.capability, Some(Capability::Reply));
        assert_eq!(header.topic.as_deref(), Some("inventario de ferreteria"));
        assert_eq!(header.mood, Some(Mood::Carismatica));
        assert_eq!(header.module, Some(DemoModule::InventoryKardex));
        assert_eq!(header.scene, Some(BroadcastScene::SoftwareDemo));
        assert_eq!(header.offer, Some(OfferIntent::Soft));
        assert_eq!(
            header.reply_to,
            vec!["Rosa".to_string(), "Luis".to_string()]
        );
        assert_eq!(header.note.as_deref(), Some("conecta con su bodega"));
        let decision = header.into_decision(DecisionSource::Model);
        assert!(decision.is_intervention());
        assert_eq!(decision.energy, 0.8);
    }

    #[test]
    fn rejects_non_frames_and_unknown_actions_without_failing_the_turn() {
        assert_eq!(
            parse_header_line("Hola Rosa, ¿cómo estás?"),
            Err(HeaderError::NotAFrame)
        );
        assert_eq!(parse_header_line("#V1"), Err(HeaderError::Empty));
        let header = parse_header_line("#V1 i=reply mod=terminal sc=hack m=euforico e=nope t=x")
            .expect("frame");
        assert!(header.module.is_none());
        assert!(header.scene.is_none());
        assert_eq!(header.mood, None);
        assert!(header.energy.is_none());
        assert_eq!(header.warnings.len(), 4);
        assert_eq!(header.capability, Some(Capability::Reply));
    }

    #[test]
    fn stream_parser_splits_frame_from_speech_and_handles_headerless_models() {
        let mut framed = FrameParser::new();
        assert_eq!(framed.push("#V1 i=reply m=alegre"), "");
        assert!(framed.header().is_none());
        let speech = framed.push(" n=saludo\n¡Hola Carlos! ");
        assert_eq!(speech, "¡Hola Carlos! ");
        assert_eq!(framed.header().expect("header").mood, Some(Mood::Alegre));
        assert_eq!(
            framed.push("¿Cómo va la ferretería?"),
            "¿Cómo va la ferretería?"
        );

        let mut plain = FrameParser::new();
        assert_eq!(plain.push("Hola"), "Hola");
        assert!(plain.is_headerless());
        assert_eq!(plain.finish(), "");

        let mut inline = FrameParser::new();
        let text = inline.push("#V1 i=explain t=excel mod=productos Rosa, mira esto.");
        assert_eq!(text, "Rosa, mira esto.");
        assert_eq!(
            inline.header().expect("inline").module,
            Some(DemoModule::ProductsMigration)
        );

        let mut broken = FrameParser::new();
        assert_eq!(
            broken.push("#V1 esto no es un encabezado\n"),
            "#V1 esto no es un encabezado\n"
        );
        assert!(broken.is_headerless());
    }

    #[test]
    fn keeps_the_frame_short_and_immediately_releases_the_first_sentence() {
        let line = "#V1 i=reply t=inventario m=carismatica mod=kardex sc=demo to=Rosa";
        assert!(line.len() < 90, "frame must stay compact: {line}");
        let mut parser = FrameParser::new();
        assert_eq!(parser.push(line), "");
        assert_eq!(parser.push("\nRosa, "), "Rosa, ");
        assert!(parser.header().is_some());
    }

    #[test]
    fn applies_metadata_to_a_director_cue_within_authorized_values() {
        let header =
            parse_header_line("#V1 i=feature m=sorprendida e=0.9 mod=pos sc=demo st=objection")
                .unwrap();
        let mut cue = base_cue();
        header
            .into_decision(DecisionSource::Model)
            .apply_to_cue(&mut cue);
        assert_eq!(cue.emotion, AvatarEmotion::Surprised);
        assert_eq!(cue.scene, BroadcastScene::SoftwareDemo);
        assert_eq!(cue.gaze, GazeTarget::Screen);
        assert_eq!(cue.sales_stage, SalesStage::ObjectionHandling);
        assert_eq!(
            cue.actions,
            vec![DemoAction::OpenDemoModule {
                module: DemoModule::Pos
            }]
        );
        assert_eq!(cue.intent, "feature");
        assert_eq!(cue.emotion_intensity, 0.9);
    }

    #[test]
    fn parses_any_portal_screen_and_one_live_action() {
        let header =
            parse_header_line("#V1 i=feature pg=/reports/kardex/ act=buscar:cable_hdmi to=Rosa")
                .unwrap();
        assert_eq!(header.route.as_deref(), Some("/reports/kardex"));
        assert_eq!(
            header.action,
            Some(DemoAction::SearchProduct {
                query: "cable hdmi".into()
            })
        );
        let mut cue = DirectorCue {
            viewer: None,
            intent: String::new(),
            speech: "x".into(),
            emotion: AvatarEmotion::Attentive,
            emotion_intensity: 0.5,
            gesture: AvatarGesture::IdleBreath,
            gaze: GazeTarget::Camera,
            scene: BroadcastScene::Presenter,
            actions: vec![],
            sales_stage: SalesStage::Discovery,
        };
        header
            .into_decision(DecisionSource::Model)
            .apply_to_cue(&mut cue);
        assert_eq!(
            cue.actions,
            vec![
                DemoAction::OpenRoute {
                    route: "/reports/kardex".into()
                },
                DemoAction::SearchProduct {
                    query: "cable hdmi".into()
                },
            ]
        );
        assert_eq!(cue.scene, BroadcastScene::SoftwareDemo);
        assert!(cue.validate().is_ok());

        for bad in [
            "pg=https://evil.example",
            "pg=//evil",
            "pg=/a/../users",
            "pg=/Pos?x=1",
        ] {
            let header = parse_header_line(&format!("#V1 i=feature {bad}")).unwrap();
            assert!(header.route.is_none(), "{bad}");
            assert!(!header.warnings.is_empty(), "{bad}");
        }
    }

    #[test]
    fn streamed_frame_with_screen_and_action_never_leaks_into_speech() {
        // Regression: the inline-frame detector did not know pg=/act=, so "pg=/pos ..." was spoken aloud.
        let mut parser = FrameParser::new();
        let mut spoken = String::new();
        for chunk in [
            "#V1 i=reply m=carismatica ",
            "pg=/persons/customers act=ruc:20131312955 ",
            "sc=demo st=demo to=Luis o=soft n=consulta_ruc\nSí, Luis. ",
            "En clientes lo consultas directo.",
        ] {
            spoken.push_str(&parser.push(chunk));
        }
        spoken.push_str(&parser.finish());
        assert_eq!(spoken.trim(), "Sí, Luis. En clientes lo consultas directo.");
        let header = parser.header().unwrap();
        assert_eq!(header.route.as_deref(), Some("/persons/customers"));
        assert_eq!(
            header.action,
            Some(DemoAction::LookupRucOrDni {
                number: "20131312955".into()
            })
        );
    }

    #[test]
    fn live_actions_refuse_private_and_destructive_requests() {
        assert_eq!(
            parse_action("ruc:20123456789"),
            Ok(DemoAction::LookupRucOrDni {
                number: "20123456789".into()
            })
        );
        assert!(parse_action("ruc:123").is_err());
        assert!(parse_action("dni:12345678").is_err());
        for label in [
            "Eliminar",
            "anular_comprobante",
            "Cerrar_sesión",
            "Pasar_a_producción",
            "Inhabilitar",
        ] {
            assert!(parse_action(&format!("clic:{label}")).is_err(), "{label}");
        }
        assert_eq!(
            parse_action("clic:Nuevo"),
            Ok(DemoAction::ClickText {
                text: "Nuevo".into()
            })
        );
        assert_eq!(
            parse_action("tab:Pagos_con_tarjeta"),
            Ok(DemoAction::OpenTab {
                label: "Pagos con tarjeta".into()
            })
        );
        assert_eq!(
            parse_action("selector:SOAP_Tipo"),
            Ok(DemoAction::OpenSelect {
                label: "SOAP Tipo".into()
            })
        );
        assert_eq!(
            parse_action("opcion:Ose"),
            Ok(DemoAction::ChooseOption { text: "Ose".into() })
        );
        assert!(parse_action("opcion:Producción").is_err());
        assert!(parse_action("opcion:Pasar_a_produccion").is_err());
        assert!(parse_action("selector:").is_err());
        assert_eq!(parse_action("empresa"), Ok(DemoAction::StartCompanyConfig));
        assert_eq!(parse_action("usuarios"), Ok(DemoAction::StartUsersDemo));
        assert_eq!(
            parse_action("venta:adaptador"),
            Ok(DemoAction::PosSale {
                query: "adaptador".into()
            })
        );
        assert_eq!(parse_action("pagar"), Ok(DemoAction::PosPay));
        assert_eq!(parse_action("cerrar"), Ok(DemoAction::CloseDialog));
        assert_eq!(parse_action("nueva_venta"), Ok(DemoAction::CloseDialog));
        assert_eq!(parse_action("recorrido"), Ok(DemoAction::StartSystemTour));
        assert_eq!(
            parse_action("correo:Rosa.Q@Gmail.com"),
            Ok(DemoAction::SendReceiptEmail {
                email: "rosa.q@gmail.com".into()
            })
        );
        assert!(parse_action("correo:rosa").is_err());
        assert!(parse_action("correo:a@b").is_err());
        assert_eq!(
            parse_action("venta:adaptador,cable_hdmi"),
            Ok(DemoAction::PosSale {
                query: "adaptador,cable hdmi".into()
            })
        );
        assert!(parse_action("buscar:").is_err());
        assert!(parse_action("shell:rm").is_err());
    }

    #[test]
    fn maps_every_capability_and_mood_code_round_trip() {
        for capability in Capability::ALL {
            assert_eq!(Capability::parse(capability.code()), Some(capability));
        }
        for mood in Mood::ALL {
            assert_eq!(Mood::parse(mood.code()), Some(mood));
        }
        for code in ALL_MODULE_CODES {
            assert!(parse_module(code).is_some(), "module {code}");
            assert_eq!(module_code(parse_module(code).unwrap()), code);
        }
        for code in ALL_SCENE_CODES {
            assert_eq!(scene_code(parse_scene(code).unwrap()), code);
        }
        for code in ALL_SALES_CODES {
            assert_eq!(sales_code(parse_sales(code).unwrap()), code);
        }
    }

    #[test]
    fn commits_a_silence_frame_that_ends_without_a_newline() {
        let mut parser = FrameParser::new();
        assert_eq!(parser.push("#V1 s=0 i=silence"), "");
        assert_eq!(parser.finish(), "");
        let header = parser.header().expect("silence header");
        assert_eq!(header.speak, Some(false));
        let decision = header.clone().into_decision(DecisionSource::Model);
        assert!(!decision.capability.speaks());
        assert!(!decision.is_intervention());
    }
}
