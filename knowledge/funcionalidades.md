# Módulos y Funcionalidades Verificadas del Sistema

## 1. Facturación Electrónica SUNAT (`app/CoreFacturalo`, `/documents`)
- **Comprobantes de Pago Electrónicos (CPE) en estándar UBL 2.1:**
  - **Facturas Electrónicas (`01`, serie `F001`)** y **Boletas de Venta (`03`, serie `B001`)**: Al contado (`01`) o al crédito (`02` con cuotas).
  - **Notas de Crédito (`07`, series `FC01`/`BC01`)** y **Notas de Débito (`08`, series `FD01`/`BD01`)** vinculadas al comprobante origen.
  - **Guías de Remisión Electrónica — GRE (`09`, serie `T001`, `/dispatches`)**: Remitente y Transportista, con catálogos de conductores (`/drivers`), transportistas (`/dispatchers`) y órdenes de pedido (`/order-forms`).
  - **Comprobantes de Retención — CRE (`20`, serie `R001`, `/retentions`)**: Retención de IGV (3%).
  - **Comprobantes de Percepción — CPE (`40`, serie `P001`, `/perceptions`)**: Percepción de IGV (2%, 1%, 0.5%).
  - **Resúmenes Diarios de Boletas (`RC`, `/summaries`)** y **Comunicaciones de Baja (`RA`, `/voided`)**.
  - **Comprobantes de Contingencia (`/contingencies`)**.
- **Operaciones Tributarias soportadas:** Gravadas (18% y 10.5% MYPE), Exoneradas, Inafectas, Exportación, Gratuitas, Anticipos y deducción de anticipos, ICBPER (impuesto a bolsas plásticas), ISC, Detracciones SPOT (Catálogo 54, leyenda 2006, tipos de operación `1001` y `1004`), descuentos globales y por ítem.
- **Formatos de impresión:** PDF A4, Ticket térmico 80mm / 58mm, A5, envío por correo electrónico y WhatsApp, más portal público de consulta (`/search` o `/buscar`) para que el cliente final descargue su XML, PDF y CDR.
- **Control y rectificación SUNAT:** Paneles de comprobantes no enviados (`/documents/not-sent`), pendientes de rectificación (`/documents/regularize-shipping`), validador de documentos (`/reports/validate-documents`) y consistencia de numeración (`/reports/consistency-documents`).

## 2. Punto de Venta (POS) y Caja Chica (`/pos`, `/cash`)
- **Terminal POS de alta velocidad (`/pos` y `/pos_full`):**
  - Búsqueda instantánea por lector de código de barras (switch dedicado) o por nombre, código interno, marca y categoría.
  - Tres vistas intercambiables en vivo: cuadrícula de categorías con fotos, barra horizontal de categorías o tabla compacta.
  - Selección de hasta **3 listas de precios por presentación** (`Precio 1`, `Precio 2`, `Precio 3`), cambio rápido de moneda (`S/` PEN a `$` USD), cálculo inverso de cantidad a partir del monto total (ideal para grifos o venta a granel) y guardado automático de borrador en `localStorage` por usuario (`pos_draft`).
  - Emite Factura, Boleta o **Nota de Venta interna (`80`, serie `NV01`)** con pagos mixtos (efectivo, Yape/Plin, tarjeta, transferencia).
- **Caja Chica POS (`/cash`):** Apertura y cierre de turnos por cajero, ingresos/egresos de efectivo y reportes de cierre en PDF, Ticket térmico y Excel con desglose de productos vendidos.

## 3. Inventario, Multi-Almacén y Kardex (`/inventory`, `/items`)
- **Multi-almacén por sucursal (`/warehouses`, `/establishments`):** Control de stock independiente por cada tienda o almacén.
- **Movimientos y Traslados:** Ingresos, salidas, ajustes de stock (`/inventory`), órdenes formales de traslado entre almacenes (`/transfers`) y devoluciones a proveedores (`/devolutions`).
- **Trazabilidad avanzada:**
  - **Lotes y fechas de vencimiento (`lots_group`, `/reports/kardex_lots`)**: Control de caducidad para farmacias, alimentos e insumos químicos.
  - **Series únicas (`item_lots`, `/item-lots`, `/reports/kardex_series`)**: Control por número de serie o IMEI para tiendas de tecnología, celulares, maquinaria y electrodomésticos.
  - **Packs / Kits / Promociones (`/item-sets`)**: Productos compuestos que descuentan automáticamente el stock de sus componentes individuales.
- **Kardex Físico y Valorizado SUNAT:** Kardex por producto/lote/serie (`/reports/kardex`), reporte general de stock (`/reports/inventory`) y **Kardex Valorizado oficial Formato 13.1 SUNAT** (`/reports/valued-kardex`).

## 4. Compras, Proveedores, Gastos y Activos Fijos (`/purchases`, `/expenses`)
- **Registro de compras (`/purchases/create`):** Alimenta automáticamente el stock del almacén seleccionado y genera cuentas por pagar.
- **Validación real de CPE de proveedores en SUNAT:** Permite verificar con un clic si la factura que entregó un proveedor es realmente válida ante SUNAT, tanto individualmente como por período completo (`PurchaseSunatValidationController`).
- **Órdenes de compra y cotizaciones a proveedores:** `/purchase-orders` y `/purchase-quotations`.
- **Gastos diversos (`/expenses`) y Activos Fijos (`/fixed-asset/items`, `/fixed-asset/purchases`)**.

## 5. Finanzas y Tesorería Peruana Avanzada (`/finances/*`, `/treasury/*`)
- **Módulo de Tesorería Peruana (`modules/Treasury`, `/treasury`):**
  - **Saldos consolidados (`/treasury`, `/treasury/accounts`):** Posición en tiempo real de cuentas bancarias en Soles (PEN), Dólares (USD), cuenta de detracciones del **Banco de la Nación (`detraction_bn`)** y cajas chicas abiertas.
  - **Movimientos y Transferencias con ITF y Bancarización (`/treasury/movements`, `/treasury/transfers`):** Cálculo automático del **ITF (0.005%)** y alerta/verificación de **Bancarización Ley 28194** (operaciones desde S/ 2,000 o US$ 500) con respaldo documental (`payment_evidences`).
  - **Cronograma FIFO de Cuentas por Cobrar y Pagar (`/treasury/receivables-payables`)**: Antigüedad de deuda (vigente, 1-30, 31-60, 61-90, >90 días).
  - **Control de Detracciones SPOT (`/treasury/detractions`) y Retenciones/Percepciones (`/treasury/withholdings`):** Control del vencimiento al 5to día hábil del mes siguiente con calendario de feriados peruanos (`/treasury/holidays`), registro de número de constancia del Banco de la Nación y liberación de fondos (Formulario 1697).
  - **Conciliación Bancaria (`/treasury/reconciliation`):** Importación de estados de cuenta bancarios en CSV/Excel con mapeo de columnas configurable por banco, cruce automático/manual y cierre de período.
  - **Flujo de Caja y Libros Caja y Bancos PLE (`/treasury/cash-flow`, `/treasury/cash-book`):** Exportación oficial de **Formato 1.1 (010100 Caja Efectivo)** y **Formato 1.2 (010200 Cuenta Corriente)** en Excel, PDF y archivo **`.TXT`/`.ZIP` para el PLE de SUNAT**.
  - **Cheques y Letras de Cambio (`/treasury/instruments`)** con alertas legales (Ley de Títulos Valores 27287) y **Arqueo de Caja por denominaciones (`/treasury/cash-counts`)**.

## 6. Ciclo Comercial, Contratos Recurrentes y Servicio Técnico (`/quotations`, `/contracts`)
- **Oportunidades de Venta (`/sale-opportunities`)** y **Cotizaciones (`/quotations`)** convertibles en 1 clic a Factura, Boleta, Nota de Venta o Contrato.
- **Facturación Recurrente Automatizada (`/contracts`, `/contracts/recurrent`):** Ideal para empresas de servicios, alquileres, gimnasios, colegios o proveedores de internet; emite automáticamente los comprobantes recurrentes todos los días a las 06:00 AM (`contracts:bill-recurrent`).
- **Servicio Técnico (`/technical-services`):** Órdenes de recepción y reparación de equipos con seguimiento, costos, repuestos y comprobante de entrega.
- **Comisiones de vendedores (`/user-commissions`, `/incentives`)**.

## 7. Contabilidad, SIRE SUNAT y Tienda Virtual (`/reports/sire/*`, `/account`, `/ecommerce`)
- **SIRE SUNAT (`/reports/sire/rvie` y `/reports/sire/rce`):** Generación de archivos RVIE (Ventas) y RCE (Compras) y **comparación en vivo contra la propuesta oficial de SUNAT** (`/reports/sire/rvie/sunat`).
- **Exportación Contable Directa (`/account`):** Formatos nativos para **CONCAR, CONTASIS, ADSOFT, FOXCONT y SUMERIUS**, ahorrando horas de digitación al contador.
- **Tienda Virtual integrada (`/ecommerce`, `/orders`):** Catálogo web público con carrito de compras, pago con tarjeta mediante **Culqi con seguridad 3DS** o contraentrega, y conversión del pedido web en Factura o Boleta electrónica en un clic.
