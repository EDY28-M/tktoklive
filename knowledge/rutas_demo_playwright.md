# Mapa Verificado de Rutas y Selectores para Demostraciones en Vivo (Playwright)

Todas las demostraciones de Playwright se ejecutan exclusivamente contra una instancia **DEMO** en el subdominio del tenant (por ejemplo, `http://net.localhost:8080` en entorno local o `https://net.facturador.sistemavirtual.online` alojada). Una instancia es DEMO cuando su modo de envío a SUNAT está configurado en demo (beta); el agente nunca cambia ese modo a producción.

## 1. Reglas de Seguridad de Ejecución (`DemoTools`)
- Playwright **SOLO** puede navegar a rutas dentro de `DEMO_APP_BASE_URL`.
- Ningún comando enviado desde el chat de TikTok LIVE puede inyectar URLs externas, ejecutar JavaScript arbitrario ni modificar la configuración de credenciales del sistema.
- Antes de iniciar una transmisión o cuando el operador lo solicite (`resetDemo`), el navegador vuelve a `/dashboard`.

## 2. Catálogo Oficial de Módulos Demostrables (`open_demo_module`)

| Identificador (`module`) | Ruta del Tenant | Qué demuestra en pantalla | Selectores DOM Verificados (`dusk` / `class` / texto) |
|---|---|---|---|
| `dashboard` | `/dashboard` | Panel ejecutivo con indicadores de ventas, notas de venta, cobros y saldos. | `a[data-tip="Dashboard"]`, `#main-wrapper` |
| `new_invoice` | `/documents/create` | Emisión de Factura (`01`) o Boleta (`03`) al contado o crédito, detracción, IGV 18% o 10.5% y validación RUC en vivo. | `[dusk="document_type_id"]`, `[dusk="customer_id"]`, `button:has-text("+ Agregar Producto")`, `.el-switch`, `button.submit[type="submit"]` |
| `documents_list` | `/documents` | Listado de CPE emitidos, estado SUNAT (Aceptado/Por enviar), descarga de XML, PDF A4, Ticket 80mm y CDR. | Tabla de comprobantes, filtros por fecha/serie/estado |
| `pos` | `/pos` | Punto de venta rápido con lector de código de barras, tarjetas de categorías, 3 listas de precios y cobro multimoneda. | `.tn-pos`, `input[placeholder*="Buscar por nombre, código"]`, `.tn-pos-cat`, `.tn-pos-cart`, `table.tn-pos-totals` |
| `cash_register` | `/cash` | Apertura y cierre de Caja Chica POS con reporte de turno en PDF, Ticket y Excel. | `button:has-text("Aperturar caja chica")` |
| `products_migration` | `/items` | Catálogo de productos, presentaciones, lotes, series e **Importación/Exportación masiva desde Excel**. | `button:has-text("Nuevo")`, `button:has-text("Importar")`, `button:has-text("Exportar")`, `.pf-dialog`, `[dusk="description"]`, `[dusk="sale_unit_price"]` |
| `customers_sunat` | `/persons/customers` | Cartera de clientes, importación Excel y búsqueda automática por RUC (SUNAT) o DNI (RENIEC). | `button:has-text("Nuevo")`, `button:has-text("Importar")`, `[dusk="identity_document_type_id"]`, `[dusk="number"]`, `button:has-text("SUNAT")` |
| `inventory_kardex` | `/reports/kardex` | Kardex físico por almacén, lotes (`/reports/kardex_lots`), series (`/reports/kardex_series`) y Kardex Valorizado 13.1 (`/reports/valued-kardex`). | Filtros de almacén y producto, exportación PDF/Excel |
| `purchases_sunat` | `/purchases` | Registro de compras, actualización automática de stock y **validación de facturas de proveedores ante SUNAT**. | `a[href$="/purchases/create"]`, botón de validación SUNAT |
| `treasury_compliance` | `/treasury` | Tesorería peruana: saldos en bancos y Banco de la Nación, ITF, Bancarización Ley 28194, Detracciones SPOT (`/treasury/detractions`), Conciliación (`/treasury/reconciliation`) y Libros Caja y Bancos PLE 1.1/1.2 (`/treasury/cash-book`). | Navegación de submódulos `/treasury/*` |
| `sire_accounting` | `/reports/sire/rvie` | Generación de SIRE (RVIE y RCE), comparación con propuesta SUNAT y exportación contable a CONCAR/CONTASIS (`/account`). | Pestañas RVIE/RCE y selector de período |
| `quotations_recurring` | `/quotations` | Cotizaciones comerciales convertibles en 1 clic a Factura/Boleta y Contratos de facturación recurrente (`/contracts/recurrent`). | Listado de cotizaciones y botón de generación de CPE |
| `waybills_gre` | `/dispatches` | Emisión de Guías de Remisión Electrónica (GRE Remitente y Transportista), choferes y vehículos. | Listado y formulario de GRE |
| `hotels_vertical` | `/hotels/reception` | Rack visual de recepción hotelera por pisos, estado de habitaciones, check-in, consumos a la habitación y check-out facturado. | Filtros por piso y tarjetas de habitación |
| `ecommerce_store` | `/ecommerce` | Tienda virtual integrada con carrito de compras, pasarela Culqi 3DS y panel de pedidos (`/orders`). | Catálogo público y carrito |
