//! Live demo of the portal access: close the demo session, show the login and sign back in.
//!
//! When the chat asks how the system works or how somebody enters it, the model starts the demo (`act=sesion`). The
//! agent turns that into one live action (the mirror logs out and the login stays on screen) and the next turn runs
//! `act=entrar`; the model still writes both turns. This module only knows which step is next, so the perception can
//! name it and the agent can fill in the step when the model narrated it but forgot the action. A stray navigation
//! ends the demo: the mirror signs in again by itself when it has to navigate anywhere.

use crate::decision::Decision;
use director_protocol::DemoAction;

/// Starts the access demo when the model wrote `act=sesion`: its first step logs out and leaves the login on screen.
/// Returns true when the demo started in this turn.
pub fn start(decision: &mut Decision) -> bool {
    if decision.action != Some(DemoAction::StartSessionDemo) {
        return false;
    }
    decision.action = Some(DemoAction::LogoutDemo);
    decision.route = None;
    decision.module = None;
    true
}

/// Performs the pending sign-in when the model narrated it without writing the action: the login can only happen on
/// the login screen, and leaving the panel on the login strands the live demo.
pub fn fill_missing(decision: &mut Decision, session_next: bool) -> bool {
    if !session_next || !decision.speak {
        return false;
    }
    let untouched =
        decision.action.is_none() && decision.route.is_none() && decision.module.is_none();
    if !untouched {
        return false;
    }
    decision.action = Some(DemoAction::LoginDemo);
    decision
        .warnings
        .push("paso de acceso completado: iniciar sesión".to_string());
    true
}

/// Whether the access demo waits for the sign-in after this turn. `screen_changed` ends it: navigating away makes
/// the mirror sign in again on its own.
pub fn after_turn(current: bool, action: Option<&DemoAction>, screen_changed: bool) -> bool {
    if matches!(
        action,
        Some(DemoAction::StartSessionDemo | DemoAction::LogoutDemo)
    ) {
        return true;
    }
    if matches!(action, Some(DemoAction::LoginDemo)) {
        return false;
    }
    if screen_changed {
        return false;
    }
    current
}

/// Perception line for the turn that must sign back in.
pub fn guidance_es() -> &'static str {
    "DEMOSTRACIÓN DE ACCESO EN CURSO: el login del sistema está en pantalla. En este turno act=entrar: se escriben el correo y la contraseña de la cuenta demo y se entra al panel. No pidas ni digas la contraseña; comenta que cada negocio entra con su propio usuario y que el sistema lo lleva al panel. Nada de pg= en este turno."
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
    fn the_start_logs_out_and_waits_for_the_sign_in() {
        let mut started = decision(Some(DemoAction::StartSessionDemo));
        assert!(start(&mut started));
        assert_eq!(started.action, Some(DemoAction::LogoutDemo));
        assert!(after_turn(false, started.action.as_ref(), false));
        assert!(
            !after_turn(true, None, true),
            "navigating away ends the demo"
        );
    }

    #[test]
    fn the_forgotten_sign_in_is_filled_in() {
        let mut walked = decision(None);
        assert!(fill_missing(&mut walked, true));
        assert_eq!(walked.action, Some(DemoAction::LoginDemo));
        assert!(!after_turn(true, walked.action.as_ref(), false));
        assert!(guidance_es().contains("act=entrar"));
        assert!(guidance_es().contains("contraseña"));
    }

    #[test]
    fn it_does_not_hijack_another_screen_or_action() {
        let mut elsewhere = decision(None);
        elsewhere.route = Some("/pos".into());
        assert!(!fill_missing(&mut elsewhere, true));
        assert_eq!(elsewhere.action, None);

        let mut other = decision(Some(DemoAction::SearchProduct {
            query: "cable".into(),
        }));
        assert!(!fill_missing(&mut other, true));
        assert_eq!(
            other.action,
            Some(DemoAction::SearchProduct {
                query: "cable".into()
            })
        );
    }
}
