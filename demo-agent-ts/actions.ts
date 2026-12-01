/**
 * Live demo actions on the portal page the audience sees (executed by the mirror after each navigation).
 *
 * Selectors were measured on the hosted demo portal (Facturador PRO 4, "Nodara" theme): POS search box and product
 * cards, the "Cobrar" bar and `button.pp-pay` of the payment screen, the "Nuevo Cliente" dialog with its "Número"
 * field and "SUNAT" button, Element UI tabs. Typing is visible on screen (per-key delay) so viewers can follow.
 *
 * Safety: destructive labels are never clicked, links that leave the portal are never followed, and a DNI is never
 * looked up (only an 11-digit RUC, which is public company data).
 */
import type { Page } from 'playwright-core';

export interface DemoAction {
  tool: string;
  [key: string]: unknown;
}

const DESTRUCTIVE = /eliminar|borrar|anular|inhabilitar|deshabilitar|desactivar|dar de baja|cerrar sesi|salir|logout|restablecer|resetear|vaciar|producci/i;
// Live demo pace: viewers can follow every keystroke and every step, without dead time.
const TYPE_DELAY_MS = 80;
const STEP_PAUSE_MS = 1400;
const MAX_SALE_PRODUCTS = 5;
const EMAIL = /^[a-z0-9._+-]{1,64}@[a-z0-9-]+(\.[a-z0-9-]+)*\.[a-z]{2,}$/i;
const STEP_TIMEOUT_MS = 6000;
const VISIBLE_DIALOG = '.el-dialog__wrapper:visible';

export function isDestructiveLabel(text: string): boolean {
  return DESTRUCTIVE.test(text);
}

/** Navigation actions are handled by the route follower; everything else is a live action. */
export function isLiveAction(action: DemoAction): boolean {
  return action.tool !== 'open_route' && action.tool !== 'open_demo_module';
}

export function describeAction(action: DemoAction): string {
  const arg = String(action.query ?? action.number ?? action.label ?? action.text ?? (action.down === undefined ? '' : action.down ? 'abajo' : 'arriba'));
  return arg ? `${action.tool}(${arg})` : action.tool;
}

const text = (value: unknown, max = 64) => String(value ?? '').replace(/\s+/g, ' ').trim().slice(0, max);

async function ensureRoute(page: Page, base: string, route: string): Promise<void> {
  if (new URL(page.url()).pathname !== route) {
    await page.goto(base + route, { waitUntil: 'domcontentloaded', timeout: 30_000 });
  }
}

async function typeVisibly(page: Page, selector: string, value: string): Promise<void> {
  const input = page.locator(selector).first();
  await input.waitFor({ state: 'visible', timeout: STEP_TIMEOUT_MS });
  await input.click();
  await input.fill('');
  await input.pressSequentially(value, { delay: TYPE_DELAY_MS });
}

/** Products of a `pos_sale` (comma separated, at most MAX_SALE_PRODUCTS). */
export function parseSaleQueries(value: unknown): string[] {
  return String(value ?? '')
    .split(',')
    .map((part) => text(part))
    .filter(Boolean)
    .slice(0, MAX_SALE_PRODUCTS);
}

const fold = (value: string) => value.normalize('NFD').replace(/[\u0300-\u036f]/g, '').toLowerCase();

/**
 * Index of the card that best matches the query: the first whose title has every word of it ("cable hdmi" must not
 * pick "Adaptador USB-C a HDMI" just because the search lists it first), else the one with most words, else 0.
 */
export function bestCardIndex(titles: string[], query: string): number {
  const words = fold(query).split(/\s+/).filter((w) => w.length > 1);
  if (!words.length) return 0;
  let best = 0;
  let bestScore = -1;
  titles.forEach((title, index) => {
    const folded = fold(title);
    const score = words.filter((w) => folded.includes(w.replace(/s$/, ''))).length;
    if (score > bestScore) {
      best = index;
      bestScore = score;
    }
  });
  return best;
}

/** Adds the product card that best matches `query` to the cart (the card title adds it; its buttons do other things). */
async function addBestCard(page: Page, query: string): Promise<void> {
  const cards = page.locator('section.card:visible');
  await cards.first().waitFor({ state: 'visible', timeout: STEP_TIMEOUT_MS });
  const titles = (await cards.evaluateAll((all) => all.slice(0, 24).map((c) => (c as HTMLElement).innerText.split('\n')[0] || ''))) as string[];
  const card = cards.nth(bestCardIndex(titles, query));
  await card.locator('h1, h2, h3, h4, h5, h6, .card-title, p, img').first().click({ timeout: STEP_TIMEOUT_MS });
}

/** Cart of the POS as the screen shows it: one line per product, and the totals. */
export interface CartView {
  lines: { qty: string; name: string; amount: string }[];
  subtotal?: string;
  igv?: string;
  total?: string;
}

/** Parses the POS cart panel text (`.tn-pos-receipt`): «qty / name / S/ amount» groups, then SUBTOTAL, IGV, TOTAL. */
export function parseCart(panel: string): CartView {
  const rows = panel.split('\n').map((l) => l.trim()).filter(Boolean);
  const money = (label: string) => {
    const at = rows.findIndex((r) => r.toUpperCase() === label);
    return at >= 0 && /^S\/\s*[\d.,]+$/.test(rows[at + 1] ?? '') ? rows[at + 1].replace(/\s+/g, ' ') : undefined;
  };
  const end = rows.findIndex((r) => r.toUpperCase() === 'SUBTOTAL');
  const lines: CartView['lines'] = [];
  const stop = end >= 0 ? end : rows.length;
  for (let i = 0; i + 2 < stop; i++) {
    if (/^\d+([.,]\d+)?$/.test(rows[i]) && /^S\/\s*[\d.,]+$/.test(rows[i + 2])) {
      lines.push({ qty: rows[i], name: rows[i + 1], amount: rows[i + 2].replace(/\s+/g, ' ') });
      i += 2;
    }
  }
  return { lines, subtotal: money('SUBTOTAL'), igv: money('IGV'), total: money('TOTAL') };
}

export function describeCart(cart: CartView): string {
  if (!cart.lines.length) return 'carrito vacío';
  const items = cart.lines.map((l) => `${l.qty} × ${l.name} (${l.amount})`).join('; ');
  const totals = cart.total ? `; total a cobrar ${cart.total}${cart.subtotal && cart.igv ? ` (subtotal ${cart.subtotal}, IGV ${cart.igv})` : ''}` : '';
  return `carrito: ${items}${totals}`;
}

async function readCart(page: Page): Promise<CartView> {
  const panel = await page.locator('.tn-pos-receipt:visible').first().innerText({ timeout: 2000 }).catch(() => '');
  return parseCart(panel);
}

/** «Monto a cobrar» of the charge screen, as shown (e.g. "S/ 95.80"). */
async function chargeAmount(page: Page): Promise<string | undefined> {
  const block = await page.locator('.pp-charge-total:visible').first().innerText({ timeout: 2000 }).catch(() => '');
  return block.match(/S\/\s*[\d.,]+/)?.[0].replace(/\s+/g, ' ');
}

/** The "Venta exitosa" dialog a POS charge leaves open (print tabs, e-mail and WhatsApp fields, «Nueva venta»). */
const receiptDialog = (page: Page) => page.locator(VISIBLE_DIALOG).filter({ hasText: 'Venta exitosa' }).first();

/** Closes a finished sale's receipt with «Nueva venta», leaving an empty POS. Never presses «Enviar». */
async function startNewSale(page: Page): Promise<string | null> {
  const receipt = receiptDialog(page);
  if (!(await receipt.count())) return null;
  const number = (await receipt.innerText().catch(() => '')).match(/\b[BF][A-Z0-9]{3}-\d+\b/)?.[0];
  await receipt.locator('button', { hasText: /^\s*Nueva venta\s*$/ }).first().click({ timeout: STEP_TIMEOUT_MS });
  await receipt.waitFor({ state: 'hidden', timeout: STEP_TIMEOUT_MS }).catch(() => {});
  return number ? `cerró el comprobante ${number}: nueva venta` : 'cerró el comprobante: nueva venta';
}

const SEARCH_BOX ='input[placeholder^="Buscar"]:visible:not(.tn-search-input), input[type="search"]:visible:not(.tn-search-input)';

/**
 * Runs one action. `base` is the portal origin. Returns a short result for the log; throws on failure (the mirror
 * logs it and keeps streaming).
 */
export async function runAction(page: Page, base: string, action: DemoAction): Promise<string> {
  switch (action.tool) {
    case 'search_product': {
      const query = text(action.query);
      if (!query) return 'sin texto';
      if (!(await page.locator(SEARCH_BOX).count())) return 'esta pantalla no tiene buscador';
      await typeVisibly(page, SEARCH_BOX, query);
      await page.keyboard.press('Enter');
      return `buscó «${query}»`;
    }

    case 'lookup_ruc_or_dni': {
      const number = String(action.number ?? '');
      if (!/^(10|20)\d{9}$/.test(number)) return 'solo RUC de 11 dígitos';
      await ensureRoute(page, base, '/persons/customers');
      await page.locator('button:visible', { hasText: /^\s*Nuevo\s*$/ }).first().click({ timeout: STEP_TIMEOUT_MS });
      // "Número" is an Element UI input group: the 11-char input with the SUNAT button appended to it.
      const group = page.locator('.el-input-group--append:visible').filter({ has: page.locator('button', { hasText: 'SUNAT' }) }).first();
      await group.waitFor({ state: 'visible', timeout: STEP_TIMEOUT_MS });
      const field = group.locator('input').first();
      await field.click({ timeout: STEP_TIMEOUT_MS });
      await field.pressSequentially(number, { delay: TYPE_DELAY_MS });
      await group.locator('button', { hasText: 'SUNAT' }).first().click({ timeout: STEP_TIMEOUT_MS });
      // SUNAT answers in 1-4 s and the dialog fills name and address by itself. It stays open (never saved).
      await page
        .waitForFunction(() => Array.from(document.querySelectorAll('.el-dialog input')).some((i) => (i as HTMLInputElement).value.length > 12 && !/^\d+$/.test((i as HTMLInputElement).value)), null, { timeout: 5000, polling: 100 })
        .catch(() => {});
      return `consultó RUC ${number}`;
    }

    case 'open_tab': {
      const label = text(action.label);
      const tab = page
        .locator('[role="tab"]:visible, .el-tabs__item:visible, .nav-tabs .nav-link:visible, .el-collapse-item__header:visible')
        .filter({ hasText: label })
        .first();
      await tab.click({ timeout: STEP_TIMEOUT_MS });
      return `pestaña «${label}»`;
    }

    case 'click_text': {
      const label = text(action.text);
      if (!label || isDestructiveLabel(label)) return `clic rechazado: «${label}»`;
      const target = page
        .locator('button:visible, a:visible, [role="button"]:visible, [role="tab"]:visible, .el-tabs__item:visible')
        .filter({ hasText: label })
        .first();
      await target.waitFor({ state: 'visible', timeout: STEP_TIMEOUT_MS });
      const href = await target.getAttribute('href');
      if (href && !href.startsWith('#') && !href.startsWith('javascript:')) {
        const url = new URL(href, page.url());
        if (url.origin !== new URL(base).origin) return `clic rechazado: enlace externo`;
      }
      const shown = (await target.textContent()) || '';
      if (isDestructiveLabel(shown)) return `clic rechazado: «${text(shown)}»`;
      await target.click({ timeout: STEP_TIMEOUT_MS });
      return `clic «${label}»`;
    }

    case 'pos_sale': {
      // One or more products, comma separated ("adaptador,cable hdmi"); each one is searched and added in turn.
      const queries = parseSaleQueries(action.query);
      await ensureRoute(page, base, '/pos');
      // A receipt left open by an earlier sale would cover the product grid.
      await startNewSale(page);
      const search = 'input[placeholder^="Buscar por nombre"]:visible';
      const added: string[] = [];
      const missing: string[] = [];
      for (const query of queries.length ? queries : ['']) {
        if (query) {
          await typeVisibly(page, search, query);
          await page.waitForTimeout(STEP_PAUSE_MS);
          if (!(await page.locator('section.card:visible').count())) {
            missing.push(query);
            continue;
          }
        }
        await addBestCard(page, query);
        added.push(query || 'producto');
        // Leave the cart with the new line and its total on screen before the next step.
        await page.waitForTimeout(STEP_PAUSE_MS);
      }
      // None of the requested products exists in the demo: sell the first product of the full grid instead.
      if (!added.length) {
        await page.locator(search).first().fill('');
        await page.keyboard.press('Enter');
        await page.waitForTimeout(STEP_PAUSE_MS);
        await addBestCard(page, '');
        await page.waitForTimeout(STEP_PAUSE_MS);
      }
      await page.getByText('Cobrar').locator('visible=true').first().click({ timeout: STEP_TIMEOUT_MS });
      await page.locator('button.pp-pay:visible').first().waitFor({ state: 'visible', timeout: STEP_TIMEOUT_MS }).catch(() => {});
      // What the screen really holds (names, prices, total), so the voice never quotes other products or figures.
      const cart = await readCart(page);
      const charge = await chargeAmount(page);
      const missingNote = missing.length ? `; la demo no tiene ${missing.map((m) => `«${m}»`).join(', ')}${added.length ? '' : ', se agregó otro producto'}` : '';
      return `pantalla de cobro abierta, ${describeCart(cart)}${charge && charge !== cart.total ? `; monto a cobrar ${charge}` : ''}${missingNote}`;
    }

    case 'send_receipt_email': {
      // Only from the receipt of a sale just charged, only its e-mail field and only its e-mail «Enviar».
      const email = String(action.email ?? '').trim().toLowerCase();
      if (!EMAIL.test(email)) return 'correo inválido';
      const receipt = receiptDialog(page);
      if (!(await receipt.count())) return 'no hay comprobante abierto para enviar';
      const field = receipt.locator('input.el-input__inner:visible').first();
      const current = await field.inputValue().catch(() => '');
      // The first field of the receipt is the e-mail one (it carries the customer's address, the second the phone).
      if (current && !current.includes('@')) return 'no se encontró el campo de correo';
      await field.click({ timeout: STEP_TIMEOUT_MS });
      await field.fill('');
      await field.pressSequentially(email, { delay: TYPE_DELAY_MS });
      await page.waitForTimeout(600);
      const sent = page
        .waitForResponse((response) => response.request().method() === 'POST', { timeout: 15_000 })
        .then((response) => response.ok(), () => false);
      await receipt.locator('button', { hasText: /^\s*Enviar\s*$/ }).first().click({ timeout: STEP_TIMEOUT_MS });
      return (await sent) ? 'envió el comprobante por correo' : 'el portal no confirmó el envío del correo';
    }

    case 'pos_pay': {
      // Completes whatever step is missing: product in the cart, then the charge screen, then "Pagar".
      await ensureRoute(page, base, '/pos');
      const pay = page.locator('button.pp-pay:visible').first();
      if (!(await pay.count())) {
        const charge = page.getByText('Cobrar').locator('visible=true').first();
        const chargeBar = (await charge.count()) ? await charge.locator('xpath=..').innerText().catch(() => '') : '';
        // Empty cart ("Cobrar S/ 0.00"): add a product first.
        if (!(await charge.count()) || /S\/\s*0[.,]00\b/.test(chargeBar)) {
          const card = page.locator('section.card:visible').first();
          await card.waitFor({ state: 'visible', timeout: STEP_TIMEOUT_MS });
          await card.locator('h1, h2, h3, h4, h5, h6, .card-title, p, img').first().click({ timeout: STEP_TIMEOUT_MS });
          await page.waitForTimeout(STEP_PAUSE_MS);
        }
        await page.getByText('Cobrar').locator('visible=true').first().click({ timeout: STEP_TIMEOUT_MS });
        await pay.waitFor({ state: 'visible', timeout: STEP_TIMEOUT_MS });
      }
      // Let viewers read the amount, the cash payment and the change before charging. This pause also covers the
      // charge screen's entrance animation: a click during it is silently lost (measured on the hosted portal).
      await page.waitForTimeout(STEP_PAUSE_MS);
      const charged = await chargeAmount(page);
      let posted = false;
      for (let attempt = 0; attempt < 2 && !posted; attempt++) {
        const sale = page
          .waitForRequest((request) => request.method() === 'POST', { timeout: 3000 })
          .then(() => true, () => false);
        await pay.click({ timeout: STEP_TIMEOUT_MS });
        // No POST means the click did not register and no sale exists yet, so clicking again cannot double-charge.
        posted = await sale;
      }
      if (!posted) throw new Error('el botón Pagar no respondió');
      const receipt = receiptDialog(page);
      await receipt.waitFor({ state: 'visible', timeout: 10_000 });
      const number = (await receipt.innerText().catch(() => '')).match(/\b[BF][A-Z0-9]{3}-\d+\b/)?.[0];
      const amount = charged ? ` por ${charged}` : '';
      return number
        ? `venta cobrada en efectivo; ventana «Venta exitosa» abierta con la boleta ${number}${amount}`
        : `venta cobrada en efectivo${amount}; ventana «Venta exitosa» abierta`;
    }

    case 'close_dialog': {
      const closed = await startNewSale(page);
      if (closed) return closed;
      const dialog = page.locator(VISIBLE_DIALOG).last();
      if (!(await dialog.count())) return 'no hay ventana abierta';
      await dialog.locator('.el-dialog__headerbtn').first().click({ timeout: STEP_TIMEOUT_MS });
      return 'cerró la ventana';
    }

    case 'scroll': {
      await page.mouse.move(700, 450);
      await page.mouse.wheel(0, action.down === false ? -650 : 650);
      return action.down === false ? 'subió' : 'bajó';
    }

    case 'reset_demo':
      await page.goto(base + '/dashboard', { waitUntil: 'domcontentloaded', timeout: 30_000 });
      return 'volvió al dashboard';

    default:
      return `acción no soportada: ${action.tool}`;
  }
}
