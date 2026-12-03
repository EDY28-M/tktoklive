//! Guided tour of the whole system.
//!
//! When the chat asks what the system is, how it works or which modules it has, one screen is not an answer: the
//! model starts the tour (`act=recorrido`) and every following turn opens the next main screen of the portal and says
//! what it solves, until a closing turn that invites to the free trial. The model writes each turn; this module only
//! knows the stops, so the perception can name the next one, the scheduler keeps the stops close together and the
//! agent can open a stop the model forgot.

use director_protocol::DemoAction;

/// One stop of the tour: a route of the verified portal catalog and what the screen is for (verified knowledge only).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TourStop {
    pub route: &'static str,
    pub about: &'static str,
}

/// The main screens, in the order a business would use them. Every route is in `knowledge/portal_routes.json`.
pub const SYSTEM_TOUR: &[TourStop] = &[
    TourStop { route: "/dashboard", about: "el panel: ventas del día, comprobantes emitidos y lo pendiente, todo de un vistazo" },
    TourStop { route: "/list-settings", about: "la configuración del negocio, agrupada en General (bancos, cuentas, monedas, tarjetas), Empresa, SUNAT (atributos, detracciones, unidades), Ingresos/Egresos, Plantillas PDF, Avanzado (tareas, numeración, contabilidad, inventarios) y Visual" },
    TourStop { route: "/companies/create", about: "la ficha de la empresa con sus pestañas y selectores: razón social y RUC, logo, SUNAT y certificado (.pfx/.p12), credenciales API y el paso del entorno DEMO de pruebas al de PRODUCCIÓN" },
    TourStop { route: "/series-configurations", about: "la numeración de facturación: las series de factura, boleta, notas, guía, retención y percepción, cada una con su correlativo" },
    TourStop { route: "/configurations/pdf_templates", about: "las plantillas PDF: el formato A4, ticket de 80 y 58 milímetros y A5 con el que sale cada comprobante" },
    TourStop { route: "/tasks", about: "las tareas programadas: resúmenes diarios y envíos automáticos a SUNAT que corren solos" },
    TourStop { route: "/documents/create", about: "emitir una factura o boleta electrónica que va a SUNAT" },
    TourStop { route: "/pos", about: "el punto de venta para vender rápido en mostrador, con efectivo, Yape o tarjeta, y su boleta" },
    TourStop { route: "/items", about: "el catálogo de productos y servicios con precios y stock, que se puede cargar desde Excel" },
    TourStop { route: "/inventory", about: "el inventario: stock por almacén, traslados, ajustes y devoluciones" },
    TourStop { route: "/reports/kardex", about: "el kardex: entradas y salidas de cada producto por almacén" },
    TourStop { route: "/persons/customers", about: "los clientes, con los datos del RUC traídos de SUNAT" },
    TourStop { route: "/purchases", about: "las compras a proveedores y su validación en SUNAT" },
    TourStop { route: "/users", about: "usuarios y permisos: cuentas ilimitadas en el plan, roles administrador o vendedor y los módulos que ve cada uno" },
    TourStop { route: "/establishments", about: "locales y series: sucursales, almacenes y la numeración de cada punto de venta" },
    TourStop { route: "/finances/unpaid", about: "las cuentas por cobrar: quién te debe y cuánto" },
    TourStop { route: "/ecommerce/configuration", about: "la tienda virtual para vender también por internet" },
    TourStop { route: "/list-reports", about: "los reportes de ventas, compras y SIRE para el contador" },
];

/// Progress of the tour after a spoken turn. `tour_next` is the index of the next stop to open (`SYSTEM_TOUR.len()`
/// means only the closing turn is left); `None` is no tour.
pub fn after_turn(
    tour_next: Option<usize>,
    route: Option<&str>,
    action: Option<&DemoAction>,
) -> Option<usize> {
    if matches!(action, Some(DemoAction::StartSystemTour)) {
        return Some(1); // the turn that starts it opens the first stop
    }
    let next = tour_next?;
    if next >= SYSTEM_TOUR.len() {
        return None; // the closing turn was spoken
    }
    if matches!(action, Some(action) if !matches!(action, DemoAction::Scroll { .. })) {
        return None; // a live action (a sale, a search...) means the conversation went somewhere else
    }
    match route {
        Some(route) if route == SYSTEM_TOUR[next].route => Some(next + 1),
        Some(_) => None,    // another screen: the tour is over
        None => Some(next), // a reply without a screen change keeps the tour where it was
    }
}

/// Route the agent opens for a stop the model forgot (`None` for the closing turn).
pub fn next_route(tour_next: usize) -> Option<&'static str> {
    SYSTEM_TOUR.get(tour_next).map(|stop| stop.route)
}

/// Perception line for the turn: the screen to open now and what to say about it, or the closing.
pub fn guidance_es(tour_next: usize) -> String {
    let total = SYSTEM_TOUR.len();
    match SYSTEM_TOUR.get(tour_next) {
        Some(stop) => format!(
            "RECORRIDO DEL SISTEMA EN CURSO (pantalla {} de {}): en este turno abre pg={} y en una o dos frases, con entusiasmo de vendedora, di qué resuelve: {}. Habla de lo que se ve, conéctalo con cualquier negocio y no repitas lo de las pantallas anteriores.",
            tour_next + 1,
            total,
            stop.route,
            stop.about
        ),
        None => "RECORRIDO DEL SISTEMA: ya mostraste las pantallas principales. En este turno, sin pg= ni act=, cierra con energía: todo esto en un solo sistema, sirve para cualquier negocio, y se empieza con la prueba gratuita de la OFERTA VIGENTE escribiendo al WhatsApp de la configuración.".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walks_every_stop_then_closes() {
        let mut next = after_turn(
            None,
            Some(SYSTEM_TOUR[0].route),
            Some(&DemoAction::StartSystemTour),
        );
        assert_eq!(next, Some(1));
        for stop in &SYSTEM_TOUR[1..] {
            next = after_turn(next, Some(stop.route), None);
        }
        assert_eq!(next, Some(SYSTEM_TOUR.len()));
        assert!(guidance_es(SYSTEM_TOUR.len()).contains("prueba gratuita"));
        assert_eq!(next_route(SYSTEM_TOUR.len()), None);
        assert_eq!(
            after_turn(next, None, None),
            None,
            "the closing turn ends the tour"
        );
    }

    #[test]
    fn a_reply_keeps_the_tour_and_another_screen_ends_it() {
        assert_eq!(after_turn(Some(3), None, None), Some(3));
        assert_eq!(after_turn(Some(3), Some("/treasury"), None), None);
        let sale = DemoAction::PosSale {
            query: "cable".into(),
        };
        assert_eq!(after_turn(Some(3), None, Some(&sale)), None);
    }

    #[test]
    fn every_stop_is_a_portal_route_and_named_in_the_guidance() {
        for (index, stop) in SYSTEM_TOUR.iter().enumerate() {
            assert!(
                director_protocol::is_route_shape(stop.route),
                "{}",
                stop.route
            );
            assert!(guidance_es(index).contains(stop.route));
        }
        let catalog = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../knowledge/portal_routes.json"
        ))
        .expect("portal catalog");
        for stop in SYSTEM_TOUR {
            assert!(
                catalog.contains(&format!("\"route\": \"{}\"", stop.route)),
                "{} not in the portal catalog",
                stop.route
            );
        }
    }
}
