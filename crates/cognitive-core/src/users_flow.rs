//! Guided demo of users, roles and permissions.
//!
//! When the chat asks about users, accounts, roles or permissions, the model starts it with `act=usuarios`. The agent
//! opens Usuarios, creates a demo seller with the minimum permissions, saves it, signs in as that seller to show the
//! reduced menu, then returns to the administrator. Everything is visual; the generated password is never spoken or
//! logged. The plan of this demo has unlimited users, so creating one is safe.

use crate::decision::Decision;
use director_protocol::DemoAction;

/// One turn of the user/permission walkthrough.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsersStep {
    Open,
    Prepare,
    Permissions,
    Save,
    LogoutAdmin,
    LoginSeller,
    SellerView,
    LogoutSeller,
    LoginAdmin,
    BackUsers,
    Closing,
}

pub const STEPS: &[UsersStep] = &[
    UsersStep::Open,
    UsersStep::Prepare,
    UsersStep::Permissions,
    UsersStep::Save,
    UsersStep::LogoutAdmin,
    UsersStep::LoginSeller,
    UsersStep::SellerView,
    UsersStep::LogoutSeller,
    UsersStep::LoginAdmin,
    UsersStep::BackUsers,
    UsersStep::Closing,
];

impl UsersStep {
    pub fn action(&self) -> Option<DemoAction> {
        match self {
            Self::Open => Some(DemoAction::ClickText {
                text: "Nuevo".into(),
            }),
            Self::Prepare => Some(DemoAction::PrepareDemoUser),
            Self::Permissions => Some(DemoAction::GrantDemoUserPermissions),
            Self::Save => Some(DemoAction::SaveDemoUser),
            Self::LogoutAdmin | Self::LogoutSeller => Some(DemoAction::LogoutDemo),
            Self::LoginSeller => Some(DemoAction::LoginDemoSeller),
            Self::SellerView => None,
            Self::LoginAdmin => Some(DemoAction::LoginDemo),
            Self::BackUsers => Some(DemoAction::OpenRoute {
                route: "/users".into(),
            }),
            Self::Closing => None,
        }
    }

    pub const fn code(&self) -> &'static str {
        match self {
            Self::Open => "usuarios_listado",
            Self::Prepare => "usuarios_crear_datos",
            Self::Permissions => "usuarios_permisos",
            Self::Save => "usuarios_guardar",
            Self::LogoutAdmin => "usuarios_salir_admin",
            Self::LoginSeller => "usuarios_entrar_vendedor",
            Self::SellerView => "usuarios_vista_vendedor",
            Self::LogoutSeller => "usuarios_salir_vendedor",
            Self::LoginAdmin => "usuarios_volver_admin",
            Self::BackUsers => "usuarios_listado_creado",
            Self::Closing => "usuarios_cierre",
        }
    }

    pub fn guidance_es(&self) -> &'static str {
        match self {
            Self::Open => "USUARIOS Y PERMISOS (paso 1 de 10): estás en Usuarios, el listado de cuentas del negocio. Explica que en el plan actual los usuarios son ilimitados (no se paga por cuenta), que el administrador crea usuarios y que cada uno recibe un rol y permisos por módulo. La ventana «Nuevo Usuario» se abre en este turno y completamos los datos en el siguiente.",
            Self::Prepare => "USUARIOS (paso 2 de 10): la ventana «Nuevo Usuario» está abierta. Explica que estás creando un vendedor de demo: nombre, correo, contraseña y perfil Vendedor. La contraseña se escribe oculta (no la leas ni la muestres); menciona que el correo es solo de demo.",
            Self::Permissions => "USUARIOS (paso 3 de 10): permisos mínimos del vendedor. Explica cada permiso: Dashboard (su panel), Nuevo comprobante y L. Comprobantes dentro de Ventas, Punto de venta (POS) y Clientes. Aclara que NO tendrá Configuración, Compras, Inventario, Finanzas, Reportes ni Usuarios; justo lo necesario para vender.",
            Self::Save => "USUARIOS (paso 4 de 10): guarda el usuario y explica que queda creado en el listado; los usuarios son ilimitados en este plan, así que se pueden crear más cuentas sin costo adicional.",
            Self::LogoutAdmin => "USUARIOS (paso 5 de 10): cierra la sesión del administrador para entrar como el vendedor; di que así compruebas que los permisos de verdad limitan el menú.",
            Self::LoginSeller => "USUARIOS (paso 6 de 10): inicia sesión con el vendedor demo. No leas la contraseña; comenta que entra con las credenciales de demo que se crearon.",
            Self::SellerView => "USUARIOS (paso 7 de 10): el vendedor ya está dentro. Mira y explica su menú reducido —solo Dashboard, Ventas (comprobantes), POS y Clientes— y que no ve configuración, compras, inventario, finanzas, reportes ni usuarios. Es el mismo sistema, pero cada rol ve solo lo que necesita.",
            Self::LogoutSeller => "USUARIOS (paso 8 de 10): cierra la sesión del vendedor; vamos a volver a la cuenta administradora.",
            Self::LoginAdmin => "USUARIOS (paso 9 de 10): vuelve a iniciar sesión como administrador para seguir con la explicación y el siguiente módulo.",
            Self::BackUsers => "USUARIOS (paso 10 de 10): abre otra vez Usuarios y muestra en la lista la cuenta «Vendedor Demo» recién creada; recuerda que los usuarios son ilimitados y que los permisos se ajustan desde aquí.",
            Self::Closing => "USUARIOS (cierre): sin acción. Resume en una frase: el administrador crea usuarios, define permisos y puede entrar como vendedor para comprobar que ve solo lo necesario. Invita a preguntar por otro módulo (clientes, inventario, compras, ventas).",
        }
    }
}

/// Turns `act=usuarios` into the users list and the «Nuevo» dialog. Returns true when the walkthrough starts.
pub fn start(decision: &mut Decision) -> bool {
    if decision.action != Some(DemoAction::StartUsersDemo) {
        return false;
    }
    decision.module = None;
    decision.route = Some("/users".into());
    decision.action = Some(DemoAction::ClickText {
        text: "Nuevo".into(),
    });
    true
}

/// Applies the step's one action while the walkthrough runs.
pub fn force(decision: &mut Decision, next: usize) {
    decision.module = None;
    decision.route = None;
    decision.action = STEPS.get(next).and_then(UsersStep::action);
}

/// Next step after the turn. A new viewer question pauses the walkthrough without losing it.
pub fn after_turn(current: Option<usize>, started: bool, is_reply: bool) -> Option<usize> {
    if started {
        return Some(1);
    }
    let next = current?;
    if is_reply {
        return current;
    }
    if next + 1 >= STEPS.len() {
        None
    } else {
        Some(next + 1)
    }
}

pub fn guidance_es(next: usize) -> &'static str {
    STEPS.get(next).map_or("", UsersStep::guidance_es)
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
    fn starts_in_users_and_reaches_the_closing_step() {
        let mut started = decision(Some(DemoAction::StartUsersDemo));
        assert!(start(&mut started));
        assert_eq!(started.route.as_deref(), Some("/users"));
        let mut next = after_turn(None, true, false);
        assert_eq!(next, Some(1));
        while let Some(index) = next {
            if let Some(DemoAction::ChooseOption { text }) = STEPS[index].action() {
                assert!(!crate::decision::is_destructive_label(&text));
            }
            next = after_turn(next, false, false);
        }
        assert!(guidance_es(STEPS.len() - 1).contains("permisos"));
    }

    #[test]
    fn a_new_question_pauses_instead_of_losing_the_step() {
        assert_eq!(after_turn(Some(4), false, true), Some(4));
        let mut forced = decision(None);
        force(&mut forced, 3);
        assert_eq!(forced.action, Some(DemoAction::SaveDemoUser));
        assert!(guidance_es(2).contains("POS"));
    }
}
