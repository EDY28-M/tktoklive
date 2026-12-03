//! Guided POS sale on the live demo.
//!
//! A sale takes several turns, one action each: build it (`venta:`, one or more products), charge it (`pagar`),
//! explain the «Venta exitosa» dialog and invite the chat to leave an e-mail, send the receipt to the address a viewer
//! wrote (`correo:`) and start a new sale (`cerrar`). The model still writes every turn; this state machine only says
//! which step comes next, so the perception can name it, the scheduler paces the steps and the agent can fill in an
//! action the model forgot.

use director_protocol::DemoAction;
use serde::{Deserialize, Serialize};

/// Next step of a POS sale that is in progress on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SaleStep {
    /// The charge screen shows the total: charge it.
    Charge,
    /// The «Venta exitosa» dialog is open: explain it and invite the chat to write an e-mail.
    ExplainReceipt,
    /// The receipt is open waiting for a viewer's e-mail; without one, it is closed.
    AwaitEmail,
    /// The receipt was explained (and sent): close it with «Nueva venta».
    NewSale,
}

impl SaleStep {
    /// Step that follows a spoken turn. `left_pos`: the turn opened a screen other than the POS.
    pub fn after_turn(
        current: Option<Self>,
        action: Option<&DemoAction>,
        left_pos: bool,
    ) -> Option<Self> {
        match action {
            Some(DemoAction::PosSale { .. }) => return Some(Self::Charge),
            Some(DemoAction::PosPay) => return Some(Self::ExplainReceipt),
            Some(DemoAction::SendReceiptEmail { .. }) => return Some(Self::NewSale),
            // Scrolling keeps the sale on screen; any other action means the demo moved on.
            Some(DemoAction::Scroll { .. }) | None => {}
            Some(_) => return None,
        }
        if left_pos {
            return None;
        }
        match current {
            Some(Self::ExplainReceipt) => Some(Self::AwaitEmail),
            other => other,
        }
    }

    /// Whether the receipt dialog is on screen (an e-mail can be sent from it).
    pub fn receipt_open(self) -> bool {
        !matches!(self, Self::Charge)
    }

    /// Action that performs this step on a turn of her own (`None`: nothing to do without the chat).
    /// While waiting for an e-mail, a turn of her own means nobody wrote one: the receipt is closed.
    pub fn action(self) -> Option<DemoAction> {
        match self {
            Self::Charge => Some(DemoAction::PosPay),
            Self::ExplainReceipt => None,
            Self::AwaitEmail | Self::NewSale => Some(DemoAction::CloseDialog),
        }
    }

    pub const fn code(self) -> &'static str {
        match self {
            Self::Charge => "cobrar",
            Self::ExplainReceipt => "explicar_comprobante",
            Self::AwaitEmail => "esperar_correo",
            Self::NewSale => "nueva_venta",
        }
    }

    /// Perception line that tells the model what to do in this turn.
    pub const fn guidance_es(self) -> &'static str {
        match self {
            Self::Charge => {
                "VENTA EN CURSO en el punto de venta: la pantalla de cobro muestra el total. SIGUIENTE PASO, en este turno: act=pagar. Di los productos y el total exactamente como figuran en LO QUE PASÓ EN PANTALLA (si se agregó otro producto que el pedido porque la demo no lo tiene, dilo), que se cobra en efectivo y que al pagar se emite la boleta."
            }
            Self::ExplainReceipt => {
                "VENTA EN CURSO: la venta ya se cobró y en pantalla está la ventana «Venta exitosa» con el número de comprobante. SIGUIENTE PASO, en este turno y sin act=: explica esa ventana: el comprobante ya está emitido (su número y monto son los de LO QUE PASÓ EN PANTALLA), se imprime en ticket, A4 o A5, y se le envía al cliente por correo o por WhatsApp (WhatsApp abre la aplicación externa, por eso en el live lo mostramos con correo). Invita al chat a escribir su correo si quiere recibir esta boleta de prueba. No la cierres todavía."
            }
            Self::AwaitEmail => {
                "VENTA EN CURSO: la ventana del comprobante sigue abierta esperando un correo del chat. Si un comentario trae un correo, act=correo:direccion_exacta_del_comentario (se escribe en la ventana y se pulsa Enviar) y dile a esa persona que le llegó, sin leer la dirección completa en voz alta. Si nadie escribió uno, act=cerrar pulsa «Nueva venta» y deja la caja lista."
            }
            Self::NewSale => {
                "VENTA EN CURSO: el comprobante ya se mostró y se envió. SIGUIENTE PASO, en este turno: act=cerrar, que pulsa «Nueva venta» y deja la caja lista para el siguiente cliente; dilo en una frase."
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walks_a_sale_from_cart_to_new_sale() {
        let sale = DemoAction::PosSale {
            query: "adaptador,cable".into(),
        };
        let step = SaleStep::after_turn(None, Some(&sale), false);
        assert_eq!(step, Some(SaleStep::Charge));
        let step = SaleStep::after_turn(step, Some(&DemoAction::PosPay), false);
        assert_eq!(step, Some(SaleStep::ExplainReceipt));
        // the explanation turn has no action and leaves the receipt open for an e-mail
        let step = SaleStep::after_turn(step, None, false);
        assert_eq!(step, Some(SaleStep::AwaitEmail));
        let email = DemoAction::SendReceiptEmail {
            email: "rosa@gmail.com".into(),
        };
        let step = SaleStep::after_turn(step, Some(&email), false);
        assert_eq!(step, Some(SaleStep::NewSale));
        assert_eq!(
            step.and_then(SaleStep::action),
            Some(DemoAction::CloseDialog)
        );
        assert_eq!(
            SaleStep::after_turn(step, Some(&DemoAction::CloseDialog), false),
            None
        );
    }

    #[test]
    fn without_an_email_the_receipt_is_closed() {
        assert_eq!(SaleStep::AwaitEmail.action(), Some(DemoAction::CloseDialog));
        assert_eq!(
            SaleStep::after_turn(
                Some(SaleStep::AwaitEmail),
                Some(&DemoAction::CloseDialog),
                false
            ),
            None
        );
    }

    #[test]
    fn a_step_without_its_action_stays_pending() {
        assert_eq!(
            SaleStep::after_turn(Some(SaleStep::Charge), None, false),
            Some(SaleStep::Charge)
        );
        assert_eq!(
            SaleStep::after_turn(
                Some(SaleStep::Charge),
                Some(&DemoAction::Scroll { down: true }),
                false
            ),
            Some(SaleStep::Charge)
        );
    }

    #[test]
    fn leaving_the_pos_or_another_action_ends_the_sale() {
        assert_eq!(
            SaleStep::after_turn(Some(SaleStep::Charge), None, true),
            None
        );
        let other = DemoAction::SearchProduct {
            query: "cable".into(),
        };
        assert_eq!(
            SaleStep::after_turn(Some(SaleStep::NewSale), Some(&other), false),
            None
        );
    }

    #[test]
    fn the_receipt_is_explained_before_it_is_closed() {
        assert_eq!(SaleStep::ExplainReceipt.action(), None);
        assert!(SaleStep::ExplainReceipt.guidance_es().contains("correo"));
        assert!(SaleStep::ExplainReceipt.guidance_es().contains("WhatsApp"));
        assert!(!SaleStep::Charge.receipt_open());
        assert!(SaleStep::AwaitEmail.receipt_open());
    }
}
