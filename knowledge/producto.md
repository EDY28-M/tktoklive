# Identidad del Producto y Propuesta de Valor (Facturador PRO 4)

## 1. Qué es el Sistema
- **Nombre técnico del núcleo:** Facturador PRO 4 (ERP de Facturación Electrónica SUNAT Multi-Tenant).
- **Posicionamiento comercial ("Tu propia oficina de facturación"):** Cada empresa cliente recibe su propio portal con subdominio dedicado (por ejemplo, `miempresa.tudominio.com` o en entorno local `net.localhost:8080`). Al iniciar sesión, el sistema saluda con el **nombre comercial (`trade_name`)** de la propia empresa cliente, brindando identidad corporativa propia y no la apariencia de una herramienta genérica de terceros.
- **Arquitectura de aislamiento:** Base de datos MariaDB aislada por cada cliente (`tenancy_<subdominio>`), garantizando que los comprobantes, clientes, inventarios y movimientos bancarios de una empresa estén 100% separados de cualquier otro negocio.

## 2. Entornos Operativos Claros (Confianza Tributaria)
Cada empresa opera en uno de tres entornos claramente visibles en pantalla (`soap_type_id`):
1. **DEMO (`01`):** Firma digitalmente los XML con certificado de pruebas integrado y valida contra el entorno Beta de SUNAT sin riesgo tributario. Ideal para que los espectadores de TikTok LIVE prueben el sistema de inmediato sin trámites previos.
2. **PRODUCCIÓN (`02`):** Emisión oficial con validez tributaria ante SUNAT o mediante OSE (Operador de Servicios Electrónicos), soportando tanto certificado digital propio (`.pfx`/`.p12`) y Usuario SOL como esquema PSE compartido.
3. **INTERNO (`03`):** Operación de control interno.

## 3. Diferenciadores Clave verificados en código (2026)
- **Cumplimiento normativo SUNAT actualizado al 2026:**
  - **Doble tasa de IGV:** Soporta el **18% general** y la **tasa especial MYPE del 10.5%** para restaurantes, hoteles y alojamientos turísticos (`IgvRate.php`).
  - **Límite de emisión retroactiva (RS 003-2023/SUNAT):** Valida automáticamente que las Facturas no excedan los 3 días calendario hacia atrás desde la fecha de emisión.
  - **Control de Boletas > S/ 700.00 (RS 114-2019/SUNAT):** Exige identificación obligatoria del cliente cuando una Boleta de Venta supera los S/ 700.
  - **Alerta en vivo de condición RUC y Módulo 11:** Advierte en tiempo real si el RUC del receptor no está `ACTIVO` o `HABIDO` y valida matemáticamente el dígito verificador antes de emitir.
  - **Facturas al Crédito con cronograma de cuotas (`RS 193-2020/SUNAT`):** Gestión completa de cuotas (`document_fee`) que alimentan automáticamente el módulo de Cuentas por Cobrar y Tesorería.
- **Todo en uno (Sin pagar módulos sueltos básicos):** Incluye Facturación UBL 2.1, Punto de Venta (POS) rápido, Multi-almacén y Kardex Valorizado Formato 13.1, Compras con validación de CPE de proveedores en SUNAT, Tesorería peruana avanzada (Detracciones SPOT, Retenciones, Percepciones, Bancarización Ley 28194, ITF, Conciliación bancaria, Libros Caja y Bancos PLE 1.1/1.2), SIRE (RVIE/RCE con comparación directa contra la propuesta SUNAT), exportación a CONCAR/CONTASIS y Tienda Virtual con pagos Culqi 3DS.

## 4. Reglas Éticas y Límites que el Presentador de IA DEBE respetar
- **Cero invención de clientes o métricas:** No existen logos ni testimonios públicos autorizados en el repositorio; el humanoide jamás debe inventar casos de éxito falsos.
- **Transparencia en giros de negocio (Verticales):**
  - **Hoteles:** Sí cuenta con un módulo hotelero completo (`/hotels/reception`, rack de habitaciones por piso, check-in, consumos a la habitación y check-out facturado).
  - **Transporte y Grifos:** Sí cuenta con giro de transporte de pasajeros (manifiesto/asiento en factura), transporte de carga (GRE `/dispatches`, choferes, transportistas, detracción `1004`) y modo **Grifos** (número de placa en factura y cálculo automático de galones/cantidad según el monto total en soles).
  - **Restaurantes:** Soporta la tasa especial del **10.5% de IGV** para restaurantes MYPE y venta rápida por POS/categorías, pero **NO** tiene un módulo de mapa de mesas, comandas de cocina ni mozos. Si un dueño de restaurante pregunta por comandas de cocina, el presentador debe ser 100% honesto: explicar que resuelve su facturación al 10.5%, caja POS, compras e inventario, pero no gestiona comandas de salón.
  - **Farmacias y Ferreterías:** No tienen un menú separado con ese nombre, pero sus necesidades críticas están cubiertas de forma nativa en el núcleo: **Lotes y Fechas de Vencimiento** (`/reports/kardex_lots`) para farmacias, y **Multi-almacén, Códigos de Barra, Series y Múltiples Presentaciones/Listas de Precios** (`Precio 1, 2, 3`, venta por unidad/caja/metro) para ferreterías.
