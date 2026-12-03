//! Guided demo of the company configuration (`/companies/create`).
//!
//! When the chat asks about the company profile, the digital certificate, SUNAT or the API credentials, the model
//! starts it with `act=empresa`. From there the agent walks one tab/selector per turn (Datos generales, Imágenes,
//! SUNAT y certificado con sus dos selectores, certificado, Credenciales API) while the model writes the explanation
//! from the perception line. The model never chooses Producción and never saves: this flow is read-only.

use crate::decision::Decision;
use director_protocol::DemoAction;

/// One turn of the company walkthrough. The index is the position in `STEPS`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompanyStep {
    General,
    Images,
    Sunat,
    SoapType,
    SoapSend,
    Ose,
    SoapSendAgain,
    SunatSend,
    Certificate,
    CloseCertificate,
    ApiCredentials,
    Closing,
}

/// The walkthrough, in order. Each step has at most one live action.
pub const STEPS: &[CompanyStep] = &[
    CompanyStep::General,
    CompanyStep::Images,
    CompanyStep::Sunat,
    CompanyStep::SoapType,
    CompanyStep::SoapSend,
    CompanyStep::Ose,
    CompanyStep::SoapSendAgain,
    CompanyStep::SunatSend,
    CompanyStep::Certificate,
    CompanyStep::CloseCertificate,
    CompanyStep::ApiCredentials,
    CompanyStep::Closing,
];

impl CompanyStep {
    /// Live action of the step (`None` only for the closing turn).
    pub fn action(&self) -> Option<DemoAction> {
        match self {
            Self::General => Some(DemoAction::OpenTab {
                label: "Datos generales".into(),
            }),
            Self::Images => Some(DemoAction::OpenTab {
                label: "Imágenes".into(),
            }),
            Self::Sunat => Some(DemoAction::OpenTab {
                label: "SUNAT y certificado".into(),
            }),
            Self::SoapType => Some(DemoAction::OpenSelect {
                label: "SOAP Tipo".into(),
            }),
            Self::SoapSend => Some(DemoAction::OpenSelect {
                label: "SOAP Envío".into(),
            }),
            // Safe option that reveals the OSE URL field; never Producción.
            Self::Ose => Some(DemoAction::ChooseOption { text: "Ose".into() }),
            Self::SoapSendAgain => Some(DemoAction::OpenSelect {
                label: "SOAP Envío".into(),
            }),
            Self::SunatSend => Some(DemoAction::ChooseOption {
                text: "Sunat".into(),
            }),
            Self::Certificate => Some(DemoAction::ClickText {
                text: "Subir certificado".into(),
            }),
            Self::CloseCertificate => Some(DemoAction::CloseDialog),
            Self::ApiCredentials => Some(DemoAction::OpenTab {
                label: "Credenciales API".into(),
            }),
            Self::Closing => None,
        }
    }

    pub const fn code(&self) -> &'static str {
        match self {
            Self::General => "empresa_datos_generales",
            Self::Images => "empresa_imagenes",
            Self::Sunat => "empresa_sunat",
            Self::SoapType => "empresa_soap_tipo",
            Self::SoapSend => "empresa_soap_envio",
            Self::Ose => "empresa_ose",
            Self::SoapSendAgain => "empresa_soap_envio_otra_vez",
            Self::SunatSend => "empresa_sunat_directo",
            Self::Certificate => "empresa_certificado",
            Self::CloseCertificate => "empresa_cerrar_certificado",
            Self::ApiCredentials => "empresa_credenciales_api",
            Self::Closing => "empresa_cierre",
        }
    }

    /// Perception line: what is on screen now and what to explain next.
    pub fn guidance_es(&self) -> &'static str {
        match self {
            Self::General => "CONFIGURACIÓN DE LA EMPRESA (paso 1 de 11): la ficha está en Datos generales. Explica en una o dos frases: RUC y razón social son los datos fiscales de la empresa, el nombre comercial es el que ve el cliente, la cuenta de detracciones se usa para depósitos SPOT y el registro MTC es obligatorio para guías de remisión transportista. No cambies nada.",
            Self::Images => "EMPRESA (paso 2 de 11): pestaña Imágenes. Explica que aquí se sube el logo (comprobantes y sistema), la rúbrica o firma digital (se imprime en los comprobantes) y el favicon (pestaña del navegador).",
            Self::Sunat => "EMPRESA (paso 3 de 11): pestaña SUNAT y certificado. Explica que aquí vive el entorno tributario: SOAP Tipo (Demo/Producción/Interno), SOAP Envío (Sunat u Ose), usuario y clave SOL/OSE y el certificado digital (.pfx/.p12). Di que ahora abrimos los selectores para ver las opciones.",
            Self::SoapType => "EMPRESA (paso 4 de 11): el selector SOAP Tipo está desplegado. Explica las opciones: Demo emite contra SUNAT beta para probar sin riesgo tributario; Producción es la emisión real con certificado y usuario SOL/OSE; Interno es para uso interno y no envía a SUNAT. Aclara que en el live no se elige Producción.",
            Self::SoapSend => "EMPRESA (paso 5 de 11): el selector SOAP Envío está desplegado. Explica Sunat (envío directo a SUNAT) y Ose (Operador de Servicios Electrónicos): con OSE el comprobante pasa por el operador y se configura su URL. Di que elegimos Ose para mostrar ese campo.",
            Self::Ose => "EMPRESA (paso 6 de 11): SOAP Envío quedó en Ose y apareció el campo SOAP Url. Explica que es la dirección del operador OSE y que en el siguiente turno volvemos a Sunat para dejar el entorno de prueba.",
            Self::SoapSendAgain => "EMPRESA (paso 7 de 11): vuelve a abrir el selector SOAP Envío. Explica que para dejar el entorno de prueba se elige Sunat y que eso lo haces en el siguiente turno.",
            Self::SunatSend => "EMPRESA (paso 8 de 11): el selector está abierto; elige Sunat y confirma que queda el envío directo a SUNAT y que el tipo sigue en Demo.",
            Self::Certificate => "EMPRESA (paso 9 de 11): se abrió la ventana del certificado digital. Explica que se carga un archivo .pfx o .p12 con su contraseña para firmar electrónicamente cada comprobante; menciona que tiene vencimiento y hay que renovarlo. No subas archivos ni guardes; se cierra en el siguiente turno.",
            Self::CloseCertificate => "EMPRESA (paso 10 de 11): cierra la ventana del certificado y recuerda que el vencimiento del certificado se controla en esta misma pestaña.",
            Self::ApiCredentials => "EMPRESA (paso 11 de 11): pestaña Credenciales API. Explica que solo se activan con SOAP Tipo Producción: Client ID y Client Secret para GRE (guías), SIRE (RVIE/RCE) y consulta de validez de comprobantes. En Demo no hacen falta.",
            Self::Closing => "EMPRESA (cierre): sin acción. Resume en una frase que todo esto se guarda recién con «Guardar cambios» (que en el live no se pulsa) e invita a preguntar por una pestaña, el certificado o las credenciales.",
        }
    }
}

/// Turns `act=empresa` into the first screen and step. Returns true when the walkthrough starts in this turn.
pub fn start(decision: &mut Decision) -> bool {
    if decision.action != Some(DemoAction::StartCompanyConfig) {
        return false;
    }
    decision.module = None;
    decision.route = Some("/companies/create".into());
    decision.action = Some(STEPS[0].action().unwrap_or(DemoAction::OpenTab {
        label: "Datos generales".into(),
    }));
    true
}

/// The turn belongs to a running walkthrough: put the step's one action on screen (the model still writes the words).
pub fn force(decision: &mut Decision, next: usize) {
    decision.module = None;
    decision.route = None;
    decision.action = STEPS.get(next).and_then(CompanyStep::action);
}

/// Next step after the turn. A new viewer question stops the walkthrough so it does not hijack the reply.
pub fn after_turn(current: Option<usize>, started: bool, is_reply: bool) -> Option<usize> {
    if started {
        return Some(1);
    }
    let next = current?;
    if is_reply {
        return Some(next); // a viewer question pauses the walkthrough instead of losing it
    }
    if next + 1 >= STEPS.len() {
        None
    } else {
        Some(next + 1)
    }
}

/// Guidance for the next step, or the closing line.
pub fn guidance_es(next: usize) -> &'static str {
    STEPS.get(next).map_or("", CompanyStep::guidance_es)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decision::{Capability, Decision, DecisionSource, OfferIntent};

    fn decision(action: Option<DemoAction>) -> Decision {
        Decision {
            capability: Capability::Reply,
            intent: "reply".into(),
            speak: true,
            topic: None,
            mood: None,
            energy: 0.7,
            module: None,
            route: None,
            action,
            scene: None,
            sales_stage: None,
            offer: OfferIntent::None,
            reply_to: Vec::new(),
            note: None,
            source: DecisionSource::Model,
            reason: None,
            warnings: Vec::new(),
        }
    }

    #[test]
    fn starts_on_the_company_form_and_walks_to_the_closing() {
        let mut started = decision(Some(DemoAction::StartCompanyConfig));
        assert!(start(&mut started));
        assert_eq!(started.route.as_deref(), Some("/companies/create"));
        assert!(matches!(started.action, Some(DemoAction::OpenTab { .. })));
        let mut next = after_turn(None, true, false);
        assert_eq!(next, Some(1));
        while let Some(index) = next {
            if let Some(action) = STEPS[index].action() {
                // Every step is safe: never Producción, never saving.
                assert!(
                    !matches!(&action, DemoAction::ChooseOption { text } if crate::decision::is_destructive_label(text))
                );
            }
            next = after_turn(next, false, false);
        }
        assert_eq!(STEPS.last(), Some(&CompanyStep::Closing));
        assert!(guidance_es(STEPS.len() - 1).contains("Guardar cambios"));
    }

    #[test]
    fn a_new_question_pauses_the_walkthrough_and_actions_are_forced() {
        let mut keyed = decision(None);
        force(&mut keyed, 3);
        assert!(matches!(keyed.action, Some(DemoAction::OpenSelect { .. })));
        assert_eq!(after_turn(Some(3), false, true), Some(3));
        assert!(guidance_es(3).contains("SOAP Tipo"));
        assert!(guidance_es(8).contains("certificado"));
    }
}
