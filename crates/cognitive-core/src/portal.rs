//! Verified route catalog of the demo portal (`knowledge/portal_routes.json`, built by `demo-agent-ts/crawl_routes.ts`
//! from the portal's own menu). It is the whitelist of screens Valentina can open and the map she uses to explain a
//! module page by page.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortalRoute {
    pub route: String,
    pub label: String,
    #[serde(default)]
    pub section: String,
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub tabs: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortalCatalog {
    #[serde(default)]
    pub portal: String,
    #[serde(default)]
    pub routes: Vec<PortalRoute>,
    /// Product names the demo POS really offers (the brain demonstrates sales with these, never invented ones).
    #[serde(default)]
    pub products: Vec<String>,
}

impl PortalCatalog {
    pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
        let mut catalog: Self = serde_json::from_str(json)?;
        catalog
            .routes
            .retain(|r| director_protocol::is_route_shape(&r.route));
        Ok(catalog)
    }

    pub fn get(&self, route: &str) -> Option<&PortalRoute> {
        self.routes.iter().find(|r| r.route == route)
    }

    pub fn contains(&self, route: &str) -> bool {
        self.get(route).is_some()
    }

    /// "Inventario › Reporte Kardex (pestañas: General, Por Lotes)" for the perception line.
    pub fn describe(&self, route: &str) -> Option<String> {
        let r = self.get(route)?;
        let mut out = if r.group.is_empty() || r.group == r.label {
            r.label.clone()
        } else {
            format!("{} › {}", r.group, r.label)
        };
        if !r.tabs.is_empty() {
            out.push_str(&format!(" (pestañas: {})", r.tabs.join(", ")));
        }
        Some(out)
    }

    /// Other screens of the same group: the natural next steps while explaining a module.
    pub fn siblings(&self, route: &str) -> Vec<&PortalRoute> {
        let Some(current) = self.get(route) else {
            return Vec::new();
        };
        if current.group.is_empty() {
            return Vec::new();
        }
        self.routes
            .iter()
            .filter(|r| r.group == current.group && r.route != route)
            .collect()
    }

    /// Compact catalog for the system prompt, grouped like the portal menu: "Inventario: /inventory Movimientos ·
    /// /reports/kardex Reporte Kardex [General, Por Lotes, Por series]".
    pub fn render_es(&self) -> String {
        let mut groups: Vec<(String, Vec<&PortalRoute>)> = Vec::new();
        for route in &self.routes {
            let group = if route.group.is_empty() {
                "General".to_string()
            } else {
                route.group.clone()
            };
            match groups.iter_mut().find(|(g, _)| *g == group) {
                Some((_, list)) => list.push(route),
                None => groups.push((group, vec![route])),
            }
        }
        let mut out = String::with_capacity(self.routes.len() * 48);
        for (group, list) in groups {
            out.push_str(&group);
            out.push_str(": ");
            let items: Vec<String> = list
                .iter()
                .map(|r| {
                    let mut item = format!("{} {}", r.route, r.label);
                    if !r.tabs.is_empty() {
                        item.push_str(&format!(" [{}]", r.tabs.join(", ")));
                    }
                    item
                })
                .collect();
            out.push_str(&items.join(" · "));
            out.push('\n');
        }
        if !self.products.is_empty() {
            let names: Vec<&str> = self.products.iter().take(60).map(|p| p.as_str()).collect();
            out.push_str(&format!(
                "\nPRODUCTOS DEL SISTEMA DEMO (son los únicos que existen; para buscar: o venta: usa una palabra clave de uno de ellos, ej. adaptador, cable, ssd, audífonos, archivador; nunca inventes productos de otro rubro): {}\n",
                names.join(" · ")
            ));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{"portal":"https://x","routes":[
      {"route":"/reports/kardex","label":"Reporte Kardex","group":"Inventario","tabs":["General","Por Lotes"]},
      {"route":"/inventory","label":"Movimientos","group":"Inventario"},
      {"route":"/pos","label":"Punto de venta","group":"POS"},
      {"route":"https://evil.example/x","label":"bad","group":"X"},
      {"route":"/a/../b","label":"bad","group":"X"}
    ]}"#;

    #[test]
    fn loads_only_portal_paths_and_describes_screens() {
        let catalog = PortalCatalog::from_json(SAMPLE).unwrap();
        assert_eq!(catalog.routes.len(), 3);
        assert!(catalog.contains("/pos"));
        assert!(!catalog.contains("/a/../b"));
        assert_eq!(
            catalog.describe("/reports/kardex").unwrap(),
            "Inventario › Reporte Kardex (pestañas: General, Por Lotes)"
        );
        assert_eq!(catalog.siblings("/reports/kardex")[0].route, "/inventory");
        let rendered = catalog.render_es();
        assert!(rendered.contains("Inventario: /reports/kardex Reporte Kardex [General, Por Lotes] · /inventory Movimientos"));
        assert!(rendered.contains("POS: /pos Punto de venta"));
    }

    #[test]
    fn the_shipped_catalog_parses_and_covers_the_main_modules() {
        let json = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../knowledge/portal_routes.json"
        ))
        .expect("knowledge/portal_routes.json");
        let catalog = PortalCatalog::from_json(&json).unwrap();
        assert!(
            catalog.routes.len() > 100,
            "{} routes",
            catalog.routes.len()
        );
        assert!(
            catalog.products.len() >= 20,
            "{} products",
            catalog.products.len()
        );
        assert!(catalog.render_es().contains("PRODUCTOS DEL SISTEMA DEMO"));
        for route in [
            "/pos",
            "/documents/create",
            "/persons/customers",
            "/purchases",
            "/reports/kardex",
            "/ecommerce/configuration",
            "/list-settings",
        ] {
            assert!(catalog.contains(route), "missing {route}");
        }
    }
}
