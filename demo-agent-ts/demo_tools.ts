/**
 * Isolated Playwright Demo Executor & OBS WebSocket v5 Director (`Stage 6`).
 * Strictly executes whitelisted `DemoTools` against the isolated tenant demo domain
 * (`http://net.localhost:8080`) verified in `/Volumes/Mac/juniorbardales/Downloads/sunat`.
 */

export type DemoModuleId =
  | "dashboard"
  | "new_invoice"
  | "documents_list"
  | "pos"
  | "cash_register"
  | "products_migration"
  | "customers_sunat"
  | "inventory_kardex"
  | "purchases_sunat"
  | "treasury_compliance"
  | "sire_accounting"
  | "quotations_recurring"
  | "waybills_gre"
  | "hotels_vertical"
  | "ecommerce_store";

export const VERIFIED_TENANT_ROUTES: Record<DemoModuleId, string> = {
  dashboard: "/dashboard",
  new_invoice: "/documents/create",
  documents_list: "/documents",
  pos: "/pos",
  cash_register: "/cash",
  products_migration: "/items",
  customers_sunat: "/persons/customers",
  inventory_kardex: "/reports/kardex",
  purchases_sunat: "/purchases",
  treasury_compliance: "/treasury",
  sire_accounting: "/reports/sire/rvie",
  quotations_recurring: "/quotations",
  waybills_gre: "/dispatches",
  hotels_vertical: "/hotels/reception",
  ecommerce_store: "/ecommerce",
};

export const VERIFIED_DOM_SELECTORS: Record<string, string> = {
  login_email: 'input#email[name="email"]',
  login_password: 'input#password[name="password"]',
  login_submit: 'button.btn-signin[type="submit"]',
  invoice_doc_type: '[dusk="document_type_id"]',
  invoice_customer: '[dusk="customer_id"]',
  invoice_add_product: 'button:has-text("+ Agregar Producto")',
  invoice_submit: 'button.submit[type="submit"]',
  pos_root: ".tn-pos",
  pos_search: 'input[placeholder*="Buscar por nombre, código"]',
  items_import_btn: 'button:has-text("Importar")',
  items_modal_name: '[dusk="description"]',
  person_doc_type: '[dusk="identity_document_type_id"]',
  person_doc_number: '[dusk="number"]',
  person_sunat_lookup: '.el-input-group__append button:has-text("SUNAT")',
};

export interface DemoExecutionResult {
  ok: boolean;
  targetUrl: string;
  selectorUsed?: string;
  elapsedMs: number;
}

export class IsolatedDemoBrowserAgent {
  private readonly baseUrl: string;

  constructor(baseUrl = process.env.DEMO_APP_BASE_URL || "http://net.localhost:8080") {
    const parsed = new URL(baseUrl);
    if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
      throw new Error(`Invalid DEMO_APP_BASE_URL protocol: ${parsed.protocol}`);
    }
    this.baseUrl = baseUrl.replace(/\/+$/, "");
  }

  /**
   * Resolves a whitelisted `DemoModuleId` to its full tenant URL on the isolated demo environment.
   * Never accepts raw URLs from viewer chat.
   */
  public resolveModuleUrl(module: DemoModuleId): string {
    const path = VERIFIED_TENANT_ROUTES[module];
    if (!path) {
      throw new Error(`Disallowed demo module requested: ${String(module)}`);
    }
    return `${this.baseUrl}${path}`;
  }

  /**
   * Validates that a tax number is strictly an 8-digit DNI or 11-digit RUC before typing into `[dusk="number"]`.
   */
  public validatePeruvianTaxId(taxId: string): boolean {
    return /^\d{8}$|^\d{11}$/.test(taxId);
  }
}
