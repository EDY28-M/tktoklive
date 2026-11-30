# Migración desde Excel, Planes y Condiciones Comerciales

## 1. Procedimiento de Migración desde Excel (Sin perder datos ni empezar de cero)
Muchos emprendedores usan Excel o tienen otro facturador y temen que cambiar de sistema les tome semanas. El sistema cuenta con **6 plantillas oficiales de Excel descargables** (`public/formats/`) y **8 motores de importación masiva**:

1. **Productos y Stock Inicial (`POST /items/import` — plantilla `items.xlsx`):**
   - Importa miles de productos de una sola vez usando el Código Interno (`internal_id`).
   - **Auto-creación inteligente:** Si la Categoría o la Marca escrita en el Excel no existe en el sistema, el importador la crea automáticamente (`Category::updateOrCreate`, `Brand::updateOrCreate`).
   - Carga el stock inicial directamente en el almacén indicado, precios en Soles o Dólares, tipo de afectación de IGV, código de barras, código SUNAT y **lote con fecha de vencimiento** (`lot_code`, `date_of_due`).
2. **Presentaciones y Listas de Precios (`POST /items/import/item-price-lists` — plantilla `item_price_lists.xlsx`):**
   - Ideal para mayoristas y ferreterías: carga unidades equivalentes (unidad, docena, caja, saco) con su factor de conversión y hasta 3 niveles de precio (`Precio 1`, `Precio 2`, `Precio 3`).
3. **Packs y Promociones Compuestas (`item_sets.xlsx` + `item_sets_individual.xlsx`):**
   - Carga cabeceras de kits/packs y sus productos componentes.
4. **Clientes y Proveedores (`POST /persons/import` — plantilla `persons.xlsx`):**
   - Importa toda la cartera de clientes y proveedores con RUC, DNI, Carnet de Extranjería o Pasaporte, razón social, nombre comercial, código de **Ubigeo de 6 dígitos** (el sistema separa automáticamente Departamento, Provincia y Distrito), dirección, correo y teléfono, evitando duplicados.
5. **Comprobantes Históricos / Externos (`POST /documents/import` y `import_second_format`):**
   - Permite migrar lotes de facturas y boletas desde plantillas Excel estructuradas.
6. **Estados de Cuenta Bancarios (`/treasury/reconciliation`):**
   - Importa archivos CSV o Excel de bancos peruanos (BCP, BBVA, Interbank, Scotiabank, Banco de la Nación) guardando la plantilla de columnas de cada banco para conciliar en segundos.

## 2. Planes, Ciclo de Facturación y Prueba Gratuita (DEMO)
- **Aprovisionamiento automático en segundos:** Cuando se registra una empresa, el sistema crea su subdominio exclusivo, su base de datos aislada, su establecimiento principal (`Oficina Principal`), su almacén inicial y **10 series listas para operar**:
  - `F001` (Factura), `B001` (Boleta), `FC01`/`BC01` (Notas de Crédito), `FD01`/`BD01` (Notas de Débito), `T001` (Guía de Remisión), `R001` (Retención), `P001` (Percepción) y `NV01` (Nota de Venta).
- **Modo DEMO inmediato (`soap_type_id = 01`):**
  - El usuario puede probar absolutamente todos los módulos emitiendo comprobantes de prueba con certificado demo preconfigurado sin riesgo ante SUNAT.
  - Cuando decide quedarse y pasar a **PRODUCCIÓN (`soap_type_id = 02`)**, solo se carga su Certificado Digital (`.pfx`/`.p12`) y su Usuario SOL secundario (o se activa con certificado PSE), manteniendo intactos los productos, clientes y configuraciones que ya probó o migró.
- **Estructura de Planes en el Sistema (`App\Models\System\Plan`):**
  - Los planes se configuran por límite de usuarios (`limit_users`, donde `0` = ilimitado), límite de comprobantes mensuales (`limit_documents`, donde `0` = ilimitado) y módulos habilitados.
  - **Plan base de referencia en el sistema (`DatabaseSeeder`):** Plan **Ilimitado** a **S/ 99 / mes** (usuarios y comprobantes ilimitados, incluyendo Facturas, Boletas, Notas, Guías de Remisión, Retenciones y Percepciones).
  - **Autogestión de suscripción (`/cuenta/configuration`):** El propio cliente puede revisar su consumo mensual de comprobantes y pagar su suscripción en línea con tarjeta mediante **Culqi con autenticación 3DS**.

## 3. Manejo de Objeciones Frecuentes en Vivo (Guía para el Consultor de IA)
- *"Yo llevo todo en Excel y me da flojera pasar mis 2,000 productos uno por uno"*:
  - **Respuesta consultiva:** Validar que Excel fue un gran primer paso, y mostrarle en pantalla (`/items` → botón `Importar`) cómo ese mismo archivo Excel se sube con la plantilla `items.xlsx` y el sistema crea las marcas, categorías y stock automáticamente en menos de un minuto.
- *"Mi contador usa CONCAR / CONTASIS y siempre me pide los archivos a fin de mes"*:
  - **Respuesta consultiva:** Mostrar `/account` y `/reports/sire/rvie`: el sistema exporta el archivo exacto para CONCAR, CONTASIS, ADSOFT, FOXCONT o SUMERIUS y además compara el RVIE directamente con la propuesta del SIRE de SUNAT.
- *"¿Qué pasa si vendo a crédito o con detracción?"*:
  - **Respuesta consultiva:** Mostrar en `/documents/create` el switch `Contado / Crédito` con cuotas y cómo esas cuotas aparecen automáticamente en `/treasury/receivables-payables` y `/treasury/detractions` con alerta del 5to día hábil.
