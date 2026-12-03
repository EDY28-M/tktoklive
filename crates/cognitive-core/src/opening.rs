//! Opening demonstration of the live show.
//!
//! Instead of starting on whatever module the model likes (it used to open the kardex first), every broadcast opens
//! with the same short, verified flow: dashboard, a real POS sale (cart, charge, receipt), and then billing/SUNAT.
//! Only screens and actions that already exist in the catalog are used; this module just knows the order and the line
//! each step should say, the model still writes the speech.

use director_protocol::DemoAction;

/// One step of the opening. The route and action are forced by the agent for voluntary turns; a viewer question pauses
/// the plan without losing its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpeningStep {
    /// The panel: what the business sees when it opens the system.
    Dashboard,
    /// Point of sale: open it and add the demo products to the cart.
    PosSale,
    /// Charge the sale: the demo issues the test receipt against SUNAT beta.
    PosPay,
    /// The "Venta exitosa" window: explain the receipt (nota de venta / boleta).
    Receipt,
    /// Close the receipt and leave the register ready.
    CloseSale,
    /// Billing: emit an electronic invoice or receipt.
    Invoice,
    /// The list of issued documents and their SUNAT status.
    InvoiceList,
    /// Purchases and their SUNAT validation (the other half of a biller's day).
    PurchasesSunat,
    /// SIRE reports for the accountant.
    Sire,
}

/// The opening flow, in order. Every route is in knowledge/portal_routes.json.
pub const OPENING: &[OpeningStep] = &[
    OpeningStep::Dashboard,
    OpeningStep::PosSale,
    OpeningStep::PosPay,
    OpeningStep::Receipt,
    OpeningStep::CloseSale,
    OpeningStep::Invoice,
    OpeningStep::InvoiceList,
    OpeningStep::PurchasesSunat,
    OpeningStep::Sire,
];

impl OpeningStep {
    pub const fn code(self) -> &'static str {
        match self {
            Self::Dashboard => "panel",
            Self::PosSale => "venta_pos",
            Self::PosPay => "cobrar",
            Self::Receipt => "comprobante",
            Self::CloseSale => "nueva_venta",
            Self::Invoice => "emitir_comprobante",
            Self::InvoiceList => "lista_comprobantes",
            Self::PurchasesSunat => "compras_sunat",
            Self::Sire => "sire",
        }
    }

    /// Screen this step opens, when it does not rely on the action to navigate.
    pub const fn route(self) -> Option<&'static str> {
        match self {
            Self::Dashboard => Some("/dashboard"),
            Self::Invoice => Some("/documents/create"),
            Self::InvoiceList => Some("/documents"),
            Self::PurchasesSunat => Some("/purchases"),
            Self::Sire => Some("/reports/sire/rvie"),
            Self::PosSale | Self::PosPay | Self::Receipt | Self::CloseSale => Some("/pos"),
        }
    }

    /// Action the agent performs on this step, if any. The POS sale uses the demo catalog products passed in.
    pub fn action(self, products: &[String]) -> Option<DemoAction> {
        match self {
            Self::PosSale => Some(DemoAction::PosSale {
                query: sale_query(products),
            }),
            Self::PosPay => Some(DemoAction::PosPay),
            Self::CloseSale => Some(DemoAction::CloseDialog),
            _ => None,
        }
    }

    /// What the presenter should say while the step is on screen. Verified facts only.
    pub const fn guidance_es(self) -> &'static str {
        match self {
            Self::Dashboard => "APERTURA DE LA DEMO, paso 1: la pantalla ya está en el panel. Saluda, preséntate en una frase y di que empiezas por el panel: ventas del día, comprobantes emitidos y lo que queda pendiente, todo de un vistazo. Anuncia que ahora vas a hacer una venta real en el punto de venta.",
            Self::PosSale => "APERTURA DE LA DEMO, paso 2: la acción abre el punto de venta y agrega los productos de la demo al carrito. Habla del POS de mostrador (venta rápida, efectivo, Yape o tarjeta) y de los productos que se ven; di que vas a cobrar.",
            Self::PosPay => "APERTURA DE LA DEMO, paso 3: se cobra la venta y el sistema emite la boleta de prueba contra SUNAT beta. Di el total y los productos exactamente como figuran en LO QUE PASÓ EN PANTALLA; el entorno es DEMO, sin riesgo tributario.",
            Self::Receipt => "APERTURA DE LA DEMO, paso 4: en pantalla está la ventana Venta exitosa con el comprobante emitido (la nota de venta / boleta). Explica qué es, que se imprime en ticket, A4 o A5 y que el cliente la recibe por correo o la descarga en el portal de consulta. Invita al chat a escribir su correo si quiere recibir esa boleta de prueba; no cierres la ventana.",
            Self::CloseSale => "APERTURA DE LA DEMO, paso 5: se cierra el comprobante y la caja queda lista para el siguiente cliente. Di en una frase que la venta quedó registrada y que ahora vas al módulo de facturación.",
            Self::Invoice => "APERTURA DE LA DEMO, paso 6: emisión de una factura o boleta electrónica. Explica en una o dos frases los datos del cliente, las series de numeración, el comprobante que se genera y que en DEMO se envía a SUNAT beta. Puedes responder con naturalidad cualquier duda de facturación o SUNAT usando solo lo verificado.",
            Self::InvoiceList => "APERTURA DE LA DEMO, paso 7: la lista de comprobantes emitidos con su estado en SUNAT (aceptada, observada, pendiente). Explica los filtros, cómo descargar PDF/XML/CDR y que la nota de venta y las boletas quedan archivadas ahí.",
            Self::PurchasesSunat => "APERTURA DE LA DEMO, paso 8: las compras a proveedores y su validación en SUNAT. Explica qué pasa con una factura de compra, el crédito fiscal y por qué conviene validarlas antes de registrarlas.",
            Self::Sire => "APERTURA DE LA DEMO, paso 9: los reportes SIRE RVIE y RCE para el contador. Explica en una o dos frases que el sistema arma la propuesta y la compara con SUNAT; di que si quieren ver más módulos te lo pidan por el chat.",
        }
    }
}

/// Step index after this one, or None when the opening is complete.
pub fn next(index: usize) -> Option<usize> {
    let next = index + 1;
    (next < OPENING.len()).then_some(next)
}

/// Perception guidance for the current step (step numbers included so the model knows where it is).
pub fn guidance_es(index: usize) -> Option<String> {
    let step = OPENING.get(index)?;
    Some(format!(
        "{} (paso {} de {})",
        step.guidance_es(),
        index + 1,
        OPENING.len()
    ))
}

/// Action and route the agent should force for a step.
pub fn forced(
    step: OpeningStep,
    products: &[String],
) -> (Option<&'static str>, Option<DemoAction>) {
    (step.route(), step.action(products))
}

/// Query for the POS sale: up to two real catalog products, shortest first, kept under the 64-character action limit.
pub fn sale_query(products: &[String]) -> String {
    const MAX_QUERY_CHARS: usize = 56;
    let mut candidates: Vec<&String> = products
        .iter()
        .filter(|product| !product.trim().is_empty())
        .collect();
    candidates.sort_by_key(|product| product.chars().count());
    let mut query = String::new();
    for product in candidates {
        let candidate = if query.is_empty() {
            product.clone()
        } else {
            format!("{query},{product}")
        };
        if candidate.chars().count() <= MAX_QUERY_CHARS {
            query = candidate;
        }
        if query.contains(',') {
            break; // two products are enough for the demo sale
        }
    }
    query
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_opening_starts_on_the_dashboard_and_sells_before_billing() {
        assert_eq!(OPENING[0], OpeningStep::Dashboard);
        assert_eq!(OPENING[1], OpeningStep::PosSale);
        assert_eq!(OPENING[2], OpeningStep::PosPay);
        assert_eq!(OPENING[3], OpeningStep::Receipt);
        assert!(OPENING.contains(&OpeningStep::Invoice));
        assert!(OPENING.len() >= 8);
        for (index, step) in OPENING.iter().enumerate() {
            assert!(!step.guidance_es().is_empty());
            assert!(guidance_es(index).unwrap().contains("paso"));
        }
    }

    #[test]
    fn the_sale_steps_use_only_existing_actions_and_products() {
        let products = vec!["Cable HDMI".to_string(), "Adaptador USB-C".to_string()];
        let (route, action) = forced(OpeningStep::PosSale, &products);
        assert_eq!(route, Some("/pos"));
        assert_eq!(
            action,
            Some(DemoAction::PosSale {
                query: "Cable HDMI,Adaptador USB-C".into()
            })
        );
        assert_eq!(forced(OpeningStep::PosPay, &[]).1, Some(DemoAction::PosPay));
        assert_eq!(
            forced(OpeningStep::CloseSale, &[]).1,
            Some(DemoAction::CloseDialog)
        );
        let (route, action) = forced(OpeningStep::Invoice, &[]);
        assert_eq!(route, Some("/documents/create"));
        assert_eq!(action, None);
    }

    #[test]
    fn the_sale_query_uses_short_catalog_products_under_the_action_limit() {
        let products = vec![
            "Access Point Empotrable PoE - TP-Link".to_string(),
            "Cable de Red UTP Cat6 de 3 m - TP-Link".to_string(),
            "Cable HDMI 2.0 de 1.8 m - Anker".to_string(),
        ];
        let query = sale_query(&products);
        assert!(query.chars().count() <= 56, "{query}");
        assert!(query.contains("Cable HDMI"), "{query}");
        assert!(query.chars().filter(|c| *c == ',').count() <= 1, "{query}");
        assert!(!sale_query(&[]).contains(','));
    }

    #[test]
    fn the_demo_routes_are_verified_in_the_portal_catalog() {
        let catalog = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../knowledge/portal_routes.json"
        ))
        .expect("portal catalog");
        for step in OPENING {
            if let Some(route) = step.route() {
                assert!(
                    catalog.contains(&format!("\"route\": \"{}\"", route)),
                    "{route} not in the portal catalog"
                );
            }
        }
    }

    #[test]
    fn next_walks_to_the_end_and_stops() {
        let mut index = Some(0);
        let mut seen = 0;
        while let Some(current) = index {
            seen += 1;
            index = next(current);
        }
        assert_eq!(seen, OPENING.len());
        assert_eq!(next(OPENING.len()), None);
        assert!(guidance_es(OPENING.len()).is_none());
    }
}
