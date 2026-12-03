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
// Login screen of the portal (verified selectors, same form the mirror logs in with).
const LOGIN_EMAIL = 'input#email[name="email"]';
const LOGIN_PASSWORD = 'input#password[name="password"]';

/** Demo credentials for the access demo. They come from .env and are never logged or returned. */
function demoCredentials(): { user: string; pass: string } {
  const user = (process.env.DEMO_ACCOUNT_USER || '').trim();
  const pass = process.env.DEMO_ACCOUNT_PASS || '';
  // Logging out without a way back would leave the live screen on the login form.
  if (!user || !pass) throw new Error('la demo no tiene credenciales de acceso configuradas');
  return { user, pass };
}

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

/**
 * Submits the portal login form natively. The portal ignores a synthesized click on its «Ingresar» button right after
 * the logout redirect (measured), while the form itself posts correctly; the CSRF token travels in its hidden input.
 */
async function submitLoginForm(page: Page): Promise<boolean> {
  const navigation = page
    .waitForURL((url) => !url.pathname.startsWith('/login'), { timeout: 20_000 })
    .then(() => true, () => false);
  await page.evaluate(() => {
    const email = document.getElementById('email') as HTMLInputElement | null;
    const form = email?.closest('form') ?? document.querySelector('form');
    if (form) HTMLFormElement.prototype.submit.call(form as HTMLFormElement);
  });
  return navigation;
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
 * Marks (and scrolls to) the visible select whose form group carries the given label. Element UI selects are matched by
 * their surrounding label; native <select> elements are supported as a fallback. Returns how it was found.
 */
async function locateSelectByLabel(page: Page, label: string): Promise<'element' | 'native' | 'disabled' | 'missing'> {
  return page.evaluate((rawLabel) => {
    const normalize = (value: string) =>
      (value || '').normalize('NFD').replace(/[\u0300-\u036f]/g, '').toLowerCase().replace(/\s+/g, ' ').trim();
    const wanted = normalize(rawLabel);
    document.querySelectorAll('[data-valentina-select]').forEach((node) => node.removeAttribute('data-valentina-select'));
    const labels = Array.from(document.querySelectorAll('label, .control-label, .el-form-item__label'));
    const visible = labels.filter((node) => (node as HTMLElement).offsetParent !== null);
    const labelNode =
      visible.find((node) => normalize(node.textContent || '') === wanted) ||
      visible.find((node) => normalize(node.textContent || '').startsWith(wanted)) ||
      visible.find((node) => normalize(node.textContent || '').includes(wanted));

    let select: Element | null = null;
    if (labelNode) {
      // The select belongs to the label's own form group; never mix it with a sibling field of the same row.
      const group = labelNode.closest('.form-group, .el-form-item, .system-field') || labelNode.parentElement;
      if (group) {
        select = Array.from(group.querySelectorAll('.el-select, select')).find((element) => (element as HTMLElement).offsetParent !== null) || null;
      }
      if (!select) {
        let sibling = labelNode.nextElementSibling;
        while (sibling && !select) {
          select = sibling.matches?.('.el-select, select')
            ? sibling
            : sibling.querySelector?.('.el-select, select') || null;
          sibling = sibling.nextElementSibling;
        }
      }
    }
    if (!select) {
      // Many portal filters have no <label>: the caption ("Filtrar por:") sits next to the select. Walk up from each
      // visible select to the nearest container whose text includes the requested caption.
      const selects = Array.from(document.querySelectorAll('.el-select, select')).filter((element) => (element as HTMLElement).offsetParent !== null);
      for (const element of selects) {
        let container: Element | null = element.parentElement;
        for (let depth = 0; depth < 4 && container; depth++) {
          if (normalize(container.textContent || '').includes(wanted)) {
            select = element;
            break;
          }
          container = container.parentElement;
        }
        if (select) break;
      }
    }
    if (!select) return 'missing';
    if (select.tagName.toLowerCase() === 'select') {
      select.setAttribute('data-valentina-select', 'native');
      (select as HTMLElement).scrollIntoView({ block: 'center' });
      return 'native';
    }
    if (select.classList.contains('is-disabled')) return 'disabled';
    select.setAttribute('data-valentina-select', '1');
    (select as HTMLElement).scrollIntoView({ block: 'center' });
    return 'element';
  }, label);
}

/** Options of the open Element UI dropdown, read from the DOM (the popper that is actually laid out). */
async function readElementSelectOptions(page: Page): Promise<string[]> {
  return page.evaluate(() => {
    const dropdowns = Array.from(document.querySelectorAll('.el-select-dropdown')).filter((dropdown) => (dropdown as HTMLElement).offsetWidth > 0);
    const dropdown = dropdowns[dropdowns.length - 1];
    if (!dropdown) return [];
    return Array.from(dropdown.querySelectorAll('.el-select-dropdown__item'))
      .filter((item) => (item as HTMLElement).offsetParent !== null)
      .map((item) => (item.textContent || '').trim())
      .filter(Boolean);
  });
}

/** Clicks the visible option whose label matches exactly, then by containment. Element UI or native select. */
async function chooseVisibleOption(page: Page, option: string): Promise<string | null> {
  const chosen = await page.evaluate((rawOption) => {
    const normalize = (value: string) =>
      (value || '').normalize('NFD').replace(/[\u0300-\u036f]/g, '').toLowerCase().replace(/\s+/g, ' ').trim();
    const wanted = normalize(rawOption);
    const dropdowns = Array.from(document.querySelectorAll('.el-select-dropdown')).filter((dropdown) => (dropdown as HTMLElement).offsetWidth > 0);
    const dropdown = dropdowns[dropdowns.length - 1];
    if (!dropdown) return null;
    const items = Array.from(dropdown.querySelectorAll('.el-select-dropdown__item')).filter((item) => (item as HTMLElement).offsetParent !== null);
    const match = items.find((item) => normalize(item.textContent || '') === wanted) || items.find((item) => normalize(item.textContent || '').includes(wanted));
    if (!match) return null;
    (match as HTMLElement).click();
    return (match.textContent || '').trim();
  }, option);
  if (chosen) {
    await page.waitForTimeout(350);
    return chosen;
  }
  const native = page.locator('select[data-valentina-select="native"]').first();
  if (await native.count()) {
    await native.selectOption({ label: option });
    await page.waitForTimeout(250);
    return option;
  }
  return null;
}


/** Credentials of the seller created in the live demo. Kept only in this mirror process; never logged nor spoken. */
let demoSeller: { name: string; email: string; password: string } | null = null;

/** Marks the visible input/textarea that belongs to the form group of the given label; returns false when missing. */
async function markFieldByLabel(page: Page, label: string): Promise<boolean> {
  return page.evaluate((rawLabel) => {
    const normalize = (value: string) =>
      (value || '').normalize('NFD').replace(/[\u0300-\u036f]/g, '').toLowerCase().replace(/\s+/g, ' ').trim();
    const wanted = normalize(rawLabel);
    document.querySelectorAll('[data-valentina-field]').forEach((node) => node.removeAttribute('data-valentina-field'));
    const dialogs = Array.from(document.querySelectorAll('.el-dialog__wrapper')).filter((dialog) => (dialog as HTMLElement).offsetWidth > 0);
    const root: ParentNode = dialogs.length ? dialogs[dialogs.length - 1] : document;
    const labels = Array.from(root.querySelectorAll('label, .control-label, .el-form-item__label')).filter((node) => (node as HTMLElement).offsetParent !== null);
    const labelNode =
      labels.find((node) => normalize(node.textContent || '') === wanted) ||
      labels.find((node) => normalize(node.textContent || '').startsWith(wanted)) ||
      labels.find((node) => normalize(node.textContent || '').includes(wanted));
    if (!labelNode) return false;
    const group = labelNode.closest('.form-group, .el-form-item, .system-field') || labelNode.parentElement;
    const field = group?.querySelector('input:not([readonly]):not([disabled]), textarea:not([readonly]):not([disabled])');
    if (!field || (field as HTMLElement).offsetParent === null) return false;
    field.setAttribute('data-valentina-field', '1');
    (field as HTMLElement).scrollIntoView({ block: 'center' });
    return true;
  }, label);
}

/** Fills a visible form field located by its label. Passwords are forced to a masked input before typing. */
async function fillFieldByLabel(page: Page, label: string, value: string, masked = false): Promise<void> {
  if (!(await markFieldByLabel(page, label))) throw new Error(`no encontré el campo «${label}» en la ventana`);
  await page.waitForTimeout(200);
  const field = page.locator('[data-valentina-field="1"]').first();
  if (masked) {
    await field.evaluate((element) => {
      const input = element as HTMLInputElement;
      if (input.tagName === 'INPUT') input.type = 'password';
    });
  }
  await field.fill('');
  await field.fill(value);
  await field.evaluate((element) => element.removeAttribute('data-valentina-field')).catch(() => {});
}

/** Selects an option of a labeled Element UI select inside the visible dialog (no Escape: it would close it). */
async function pickLabeledOption(page: Page, label: string, option: string): Promise<void> {
  const kind = await locateSelectByLabel(page, label);
  if (kind !== 'element') throw new Error(`no encontré el selector «${label}»`);
  await page.waitForTimeout(250);
  await page.locator('[data-valentina-select="1"] input').first().evaluate((element) => (element as HTMLInputElement).click());
  await page.waitForTimeout(500);
  const chosen = await chooseVisibleOption(page, option);
  await page.locator('[data-valentina-select="1"]').evaluate((element) => element.removeAttribute('data-valentina-select')).catch(() => {});
  if (!chosen) throw new Error(`no pude elegir «${option}» en «${label}»`);
}

/** Names of permissions for the demo seller: the minimum to sell, without administration. */
const DEMO_SELLER_PERMISSIONS = ['Dashboard', 'Nuevo comprobante', 'L. Comprobantes', 'Punto de venta (POS)', 'Clientes'];

/** Creates the in-page demo seller values (unique e-mail, password hidden from the stream). */
function newDemoSeller(): { name: string; email: string; password: string } {
  const configured = (process.env.DEMO_SELLER_PASS || '').trim();
  const password = configured.length >= 6 ? configured : 'Vd-' + Math.random().toString(36).slice(2, 10);
  const email = `vendedor.demo.${Date.now()}@gmail.com`;
  return { name: 'Vendedor Demo', email, password };
}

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
      // Element UI tabs answer to a synthetic click on some pages where a pointer click is swallowed; the tab still
      // visibly switches for the audience.
      await tab.dispatchEvent('click');
      return `pestaña «${label}»`;
    }

    case 'open_select': {
      const label = text(action.label);
      if (!label) return 'selector sin etiqueta';
      // A dropdown left open from a previous turn would make the option read belong to the wrong field.
      await page.keyboard.press('Escape').catch(() => {});
      await page.waitForTimeout(120);
      const kind = await locateSelectByLabel(page, label);
      if (kind === 'missing') throw new Error(`no encontré el selector «${label}» en esta pantalla`);
      if (kind === 'disabled') return `el selector «${label}» está deshabilitado en esta pantalla`;
      if (kind === 'native') {
        const options = (await page.locator('select[data-valentina-select="native"] option').allInnerTexts()).map((option) => option.trim()).filter(Boolean);
        await page.locator('select[data-valentina-select="native"]').evaluate((element) => element.removeAttribute('data-valentina-select')).catch(() => {});
        return `selector «${label}»; opciones: ${options.slice(0, 15).join(' · ')}`;
      }
      await page.waitForTimeout(350);
      await page.locator('[data-valentina-select="1"] input').first().evaluate((input) => (input as HTMLInputElement).click());
      await page
        .waitForFunction(
          () =>
            Array.from(document.querySelectorAll('.el-select-dropdown')).some(
              (dropdown) =>
                (dropdown as HTMLElement).offsetWidth > 0 &&
                Array.from(dropdown.querySelectorAll('.el-select-dropdown__item')).some((item) => (item as HTMLElement).offsetParent !== null),
            ),
          null,
          { timeout: 4000, polling: 50 },
        )
        .catch(() => {});
      let options = await readElementSelectOptions(page);
      if (!options.length) {
        // Some Element UI builds open on the wrapper instead of the inner input; retry only if nothing is open, since
        // a second click on an open select would close it.
        const open = await page.evaluate(() =>
          Array.from(document.querySelectorAll('.el-select-dropdown')).some((dropdown) => (dropdown as HTMLElement).offsetWidth > 0),
        );
        if (!open) {
          await page.locator('[data-valentina-select="1"]').first().evaluate((element) => (element as HTMLElement).click()).catch(() => {});
          await page.waitForTimeout(500);
          options = await readElementSelectOptions(page);
        }
      }
      await page.locator('[data-valentina-select="1"]').evaluate((element) => element.removeAttribute('data-valentina-select')).catch(() => {});
      if (!options.length) throw new Error(`no se abrieron las opciones del selector «${label}»`);
      return `selector «${label}» abierto; opciones: ${options.slice(0, 15).join(' · ')}`;
    }

    case 'choose_option': {
      const option = text(action.text);
      if (!option) return 'opción sin texto';
      if (isDestructiveLabel(option)) return `opción rechazada: «${option}» (no se cambia a producción ni se borra nada)`;
      const chosen = await chooseVisibleOption(page, option);
      if (!chosen) throw new Error(`no encontré la opción «${option}»: abre el selector primero con act=selector:Etiqueta`);
      return `eligió «${chosen}»`;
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
      // Synthetic click: a few portal screens ignore a synthesized pointer click, while their Vue handler still runs.
      await target.evaluate((element) => (element as HTMLElement).click());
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
      if (!(await dialog.count())) {
        // A select dropdown stays open after showing its options; Escape closes it without changing the form.
        await page.keyboard.press('Escape').catch(() => {});
        return 'cerró el selector o la ventana';
      }
      await dialog.locator('.el-dialog__headerbtn').first().evaluate((element) => (element as HTMLElement).click());
      return 'cerró la ventana';
    }

    case 'scroll': {
      await page.mouse.move(700, 450);
      await page.mouse.wheel(0, action.down === false ? -650 : 650);
      return action.down === false ? 'subió' : 'bajó';
    }

    case 'logout_demo': {
      // The access demo: close the demo session so the login is on screen, and leave it there for the next turn.
      // It refuses to log out unless the credentials to get back in exist (checked by the calls, not spoken).
      demoCredentials();
      if (!(await page.locator('#logout-form').count())) throw new Error('no se encontró el cierre de sesión en esta pantalla');
      await Promise.all([
        page.waitForURL((url) => url.pathname.startsWith('/login'), { timeout: 20_000 }).catch(() => {}),
        page.evaluate(() => (document.getElementById('logout-form') as HTMLFormElement | null)?.submit()),
      ]);
      await page.locator(LOGIN_EMAIL).waitFor({ state: 'visible', timeout: 15_000 });
      await page.waitForLoadState('load').catch(() => {});
      return 'cerró la sesión de la demo; el login está en pantalla';
    }

    case 'login_demo': {
      const { user, pass } = demoCredentials();
      if (!new URL(page.url()).pathname.startsWith('/login')) return 'la sesión ya estaba iniciada';
      await page.waitForLoadState('load').catch(() => {});
      await page.locator(LOGIN_EMAIL).waitFor({ state: 'visible', timeout: 15_000 });
      // The login page hydrates its form after load; typing into it before that re-render would lose the characters.
      await page.waitForLoadState('networkidle', { timeout: 5000 }).catch(() => {});
      await page.waitForTimeout(600);
      let signedIn = false;
      // One visible attempt is what the audience sees; the retry only exists so a slow login page never strands the demo.
      for (let attempt = 0; attempt < 2 && !signedIn; attempt++) {
        await typeVisibly(page, LOGIN_EMAIL, user);
        await typeVisibly(page, LOGIN_PASSWORD, pass);
        // If a late re-render cleared the fields, fill them once more so the submit never posts empty credentials.
        const typed = await page
          .evaluate(() => document.getElementById('email')?.value.length && document.getElementById('password')?.value.length)
          .catch(() => 0);
        if (!typed) {
          await page.fill(LOGIN_EMAIL, user);
          await page.fill(LOGIN_PASSWORD, pass);
        }
        signedIn = await submitLoginForm(page);
        if (!signedIn) await page.reload({ waitUntil: 'load' }).catch(() => {});
      }
      if (!signedIn) throw new Error('el portal no aceptó las credenciales de la demo');
      await page.waitForLoadState('load').catch(() => {});
      return 'inició sesión con la cuenta demo; el panel está en pantalla';
    }

    case 'prepare_demo_user': {
      if (!(await page.locator('.el-dialog__wrapper:visible').count())) {
        const nuevo = page.locator('button:visible').filter({ hasText: /^\s*Nuevo\s*$/ }).first();
        await nuevo.waitFor({ state: 'visible', timeout: STEP_TIMEOUT_MS });
        await nuevo.evaluate((element) => (element as HTMLElement).click());
        await page.locator('.el-dialog__wrapper:visible').first().waitFor({ state: 'visible', timeout: STEP_TIMEOUT_MS });
      }
      const seller = newDemoSeller();
      await fillFieldByLabel(page, 'Nombre', seller.name);
      await fillFieldByLabel(page, 'Correo Electrónico', seller.email);
      await fillFieldByLabel(page, 'Contraseña', seller.password, true);
      await fillFieldByLabel(page, 'Confirmar Contraseña', seller.password, true);
      await pickLabeledOption(page, 'Perfil', 'Vendedor');
      demoSeller = seller;
      return 'usuario preparado: «Vendedor Demo», perfil Vendedor; credenciales de demo guardadas y contraseña oculta';
    }

    case 'grant_demo_user_permissions': {
      const result = await page.evaluate((wantedNames) => {
        const tree = document.getElementById('treeview') as (HTMLElement & { ej2_instances?: Array<Record<string, unknown>> }) | null;
        const instance = tree?.ej2_instances?.[0] as { fields?: { dataSource?: Array<{ id?: unknown; name?: unknown }> }; checkedNodes?: string[]; dataBind?: () => void } | undefined;
        if (!instance) return { ok: false, error: 'el árbol de permisos no está visible' };
        const datasource = instance.fields?.dataSource || [];
        const byName: Record<string, string> = {};
        datasource.forEach((node) => {
          const name = String(node.name ?? '');
          if (name) byName[name] = String(node.id ?? '');
        });
        const ids = wantedNames.map((name) => byName[name]).filter(Boolean);
        const missing = wantedNames.filter((name) => !byName[name]);
        instance.checkedNodes = Array.from(new Set([...(instance.checkedNodes || []), ...ids]));
        instance.dataBind?.();
        return { ok: true, ids, missing };
      }, DEMO_SELLER_PERMISSIONS);
      if (!result.ok) throw new Error(result.error || 'no pude marcar los permisos');
      await page.waitForTimeout(500);
      if (result.missing?.length) throw new Error(`no encontré permisos: ${result.missing.join(', ')}`);
      return `permisos asignados: ${DEMO_SELLER_PERMISSIONS.join(' · ')}`;
    }

    case 'save_demo_user': {
      const dialog = page.locator('.el-dialog__wrapper:visible').last();
      if (!(await dialog.count())) throw new Error('la ventana de usuario no está abierta');
      const save = dialog.locator('button', { hasText: /^\s*Guardar\s*$/ }).first();
      await save.evaluate((element) => (element as HTMLElement).click());
      const closed = await page
        .waitForFunction(() => !Array.from(document.querySelectorAll('.el-dialog__wrapper')).some((element) => (element as HTMLElement).offsetWidth > 0), null, { timeout: 15_000, polling: 100 })
        .then(() => true)
        .catch(() => false);
      if (!closed) {
        const error = await page.locator('.el-form-item__error:visible, .el-message--error:visible').allInnerTexts().catch(() => []);
        throw new Error(error.filter(Boolean).join(' · ') || 'el portal no confirmó la creación del usuario');
      }
      return 'usuario creado y visible en el listado';
    }

    case 'login_demo_seller': {
      if (!demoSeller) throw new Error('todavía no hay un vendedor demo creado en esta sesión');
      if (!new URL(page.url()).pathname.startsWith('/login')) {
        const logout = page.locator('#logout-form');
        if (!(await logout.count())) throw new Error('no hay una sesión para cerrar antes de entrar como vendedor');
        await Promise.all([
          page.waitForURL((url) => url.pathname.startsWith('/login'), { timeout: 20_000 }).catch(() => {}),
          page.evaluate(() => (document.getElementById('logout-form') as HTMLFormElement | null)?.submit()),
        ]);
      }
      await page.locator('input#email[name="email"]').waitFor({ state: 'visible', timeout: 15_000 });
      await page.waitForTimeout(600);
      await page.fill('input#email[name="email"]', demoSeller.email);
      await page.fill('input#password[name="password"]', demoSeller.password);
      const navigation = page.waitForURL((url) => !url.pathname.startsWith('/login'), { timeout: 25_000 }).then(() => true, () => false);
      await page.evaluate(() => {
        const email = document.getElementById('email') as HTMLInputElement | null;
        const form = email?.closest('form') ?? document.querySelector('form');
        if (form) HTMLFormElement.prototype.submit.call(form as HTMLFormElement);
      });
      if (!(await navigation)) throw new Error('el portal no aceptó las credenciales del vendedor demo');
      await page.waitForLoadState('load').catch(() => {});
      return 'sesión iniciada como Vendedor Demo; el menú muestra solo sus permisos';
    }

    case 'reset_demo':
      await page.goto(base + '/dashboard', { waitUntil: 'domcontentloaded', timeout: 30_000 });
      return 'volvió al dashboard';

    default:
      return `acción no soportada: ${action.tool}`;
  }
}
