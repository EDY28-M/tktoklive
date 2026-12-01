/**
 * Builds the verified route catalog of the demo portal from its own navigation menu.
 *
 * Logs in (DEMO_ACCOUNT_USER / DEMO_ACCOUNT_PASS from .env), expands every sidebar group, collects every same-origin
 * link with its section and group labels, then opens each page and records its heading and tabs. The result is
 * `knowledge/portal_routes.json`: the single whitelist the orchestrator, the brain prompt and the mirror share.
 *
 * It also records the product names the POS offers, so the brain demonstrates sales with products that exist.
 *
 *   node demo-agent-ts/crawl_routes.ts                   routes + products
 *   node demo-agent-ts/crawl_routes.ts --products-only   refresh only the product list
 */
import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { VERIFIED_DOM_SELECTORS } from './demo_tools.ts';

export interface PortalRoute {
  route: string;
  label: string;
  section: string;
  group: string;
  title: string;
  tabs: string[];
}

// Never part of the catalog: leaving the session, or pages whose only purpose is destructive/administrative.
const EXCLUDED = /^\/(logout|login|password|register)(\/|$)|\/(delete|destroy|remove)(\/|$)/i;

export function normalizeRoute(href: string, base: string): string | null {
  try {
    const url = new URL(href, base);
    if (url.origin !== new URL(base).origin) return null;
    const route = url.pathname.replace(/\/+$/, '') || '/';
    if (route === '/' || EXCLUDED.test(route)) return null;
    if (/\.(pdf|xlsx?|csv|zip|png|jpe?g|svg)$/i.test(route)) return null;
    return route;
  } catch {
    return null;
  }
}

async function main(): Promise<void> {
  const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
  const envFile = path.join(root, '.env');
  if (existsSync(envFile)) process.loadEnvFile(envFile);
  const base = (process.env.DEMO_APP_BASE_URL || 'http://net.localhost:8080').replace(/\/+$/, '');
  const user = process.env.DEMO_ACCOUNT_USER || '';
  const pass = process.env.DEMO_ACCOUNT_PASS || '';
  if (!user || !pass) throw new Error('DEMO_ACCOUNT_USER / DEMO_ACCOUNT_PASS are required to crawl the portal');

  const { chromium } = await import('playwright-core');
  const browser = await chromium.launch({ headless: true });
  const context = await browser.newContext({ viewport: { width: 1366, height: 900 }, locale: 'es-PE' });
  const page = await context.newPage();
  await page.goto(base + '/login', { waitUntil: 'domcontentloaded' });
  await page.fill(VERIFIED_DOM_SELECTORS.login_email, user);
  await page.fill(VERIFIED_DOM_SELECTORS.login_password, pass);
  await Promise.all([
    page.waitForURL((u) => !u.pathname.startsWith('/login'), { timeout: 30_000 }),
    page.click(VERIFIED_DOM_SELECTORS.login_submit),
  ]);
  // Product names offered by the POS (first screens of the grid, scrolled to load more).
  await page.goto(base + '/pos', { waitUntil: 'networkidle' }).catch(() => {});
  const names = new Set<string>();
  for (let round = 0; round < 6 && names.size < 80; round++) {
    const batch = await page.evaluate(() => Array.from(document.querySelectorAll('section.card')).map((card) => {
      const title = card.querySelector('h1, h2, h3, h4, h5, h6, .card-title, p');
      return (title?.textContent || '').replace(/\s+/g, ' ').trim();
    }));
    for (const name of batch) if (name && name.length < 90) names.add(name);
    await page.mouse.move(650, 500);
    await page.mouse.wheel(0, 1800);
    await page.waitForTimeout(900);
  }
  const products = [...names].slice(0, 80);
  console.log(`products: ${products.length}`);
  const out = path.join(root, 'knowledge', 'portal_routes.json');
  if (process.argv.includes('--products-only')) {
    const current = JSON.parse(readFileSync(out, 'utf8'));
    current.products = products;
    writeFileSync(out, JSON.stringify(current, null, 2) + '\n');
    console.log(`updated products in ${path.relative(root, out)}`);
    await browser.close();
    return;
  }
  await page.goto(base + '/dashboard', { waitUntil: 'networkidle' });

  // Expand every collapsible sidebar group so nested links are in the DOM and visible.
  const sidebar = 'aside, nav, .sidebar, #sidebar, [class*="sidebar"]';
  for (let pass_ = 0; pass_ < 3; pass_++) {
    const toggles = await page.$$(`${sidebar} :is(a, button, li, div)[aria-expanded="false"], ${sidebar} a[href="#"], ${sidebar} a[data-toggle], ${sidebar} .has-sub > a, ${sidebar} .nav-dropdown > a`);
    for (const toggle of toggles) await toggle.click({ timeout: 1500 }).catch(() => {});
    await page.waitForTimeout(400);
  }

  const raw = await page.evaluate((sel) => {
    const out: { href: string; label: string; section: string; group: string }[] = [];
    const roots = Array.from(document.querySelectorAll(sel));
    const scope = roots.length ? roots : [document.body];
    const clean = (s: string | null | undefined) => (s || '').replace(/\s+/g, ' ').trim();
    for (const r of scope) {
      for (const a of Array.from(r.querySelectorAll('a[href]')) as HTMLAnchorElement[]) {
        const href = a.getAttribute('href') || '';
        if (!href || href.startsWith('#') || href.startsWith('javascript:')) continue;
        // group = label of the closest parent menu item that has its own toggle; section = closest heading above
        let group = '';
        let node: Element | null = a.parentElement;
        while (node && node !== r) {
          const head = node.querySelector(':scope > a, :scope > button, :scope > span, :scope > div > span');
          if (head && head !== a && !head.contains(a)) { group = clean(head.textContent); break; }
          node = node.parentElement;
        }
        let section = '';
        let prev: Element | null = a.closest('li') || a;
        while (prev && !section) {
          let sib = prev.previousElementSibling;
          while (sib) {
            const cls = (sib.className || '').toString();
            if (/header|title|heading|caption|label/i.test(cls) && !sib.querySelector('a')) { section = clean(sib.textContent); break; }
            sib = sib.previousElementSibling;
          }
          prev = prev.parentElement;
        }
        out.push({ href: a.href, label: clean(a.textContent) || clean(a.getAttribute('title')), section, group });
      }
    }
    return out;
  }, sidebar);

  const seen = new Map<string, PortalRoute>();
  for (const link of raw) {
    const route = normalizeRoute(link.href, base);
    if (!route || seen.has(route)) continue;
    const label = route === '/dashboard' ? 'Dashboard' : link.label;
    seen.set(route, { route, label, section: link.section, group: link.group, title: '', tabs: [] });
  }
  console.log(`menu links: ${raw.length}, unique routes: ${seen.size}`);

  // Hub pages (Configuración, Reportes) list many more screens as cards/links in their content.
  for (const [hub, group] of [['/list-settings', 'Configuración'], ['/list-reports', 'Reportes']] as const) {
    await page.goto(base + hub, { waitUntil: 'networkidle' }).catch(() => {});
    const links = await page.evaluate(() => {
      const clean = (s: string | null | undefined) => (s || '').replace(/\s+/g, ' ').trim();
      const main = document.querySelector('main, .content, #main, .page-content, .content-wrapper') || document.body;
      return (Array.from(main.querySelectorAll('a[href]')) as HTMLAnchorElement[]).map((a) => {
        const card = a.closest('.card, .list-group, section, .col, li');
        const heading = card?.querySelector('h1, h2, h3, h4, h5, .card-title, .card-header');
        return { href: a.href, label: clean(a.textContent) || clean(a.getAttribute('title')), section: clean(heading?.textContent).slice(0, 60) };
      });
    });
    let added = 0;
    for (const link of links) {
      const route = normalizeRoute(link.href, base);
      if (!route || seen.has(route)) continue;
      seen.set(route, { route, label: link.label, section: link.section, group, title: '', tabs: [] });
      added++;
    }
    console.log(`${hub}: +${added} routes`);
  }

  // Screens verified in the Stage 2 audit that are not in this tenant's menu (kept only if they load).
  for (const [route, label] of [['/reports/sire/rvie', 'SIRE RVIE'], ['/hotels/reception', 'Recepción hotel'], ['/ecommerce', 'Tienda virtual (vista cliente)']]) {
    if (!seen.has(route)) seen.set(route, { route, label, section: '', group: 'Otros', title: '', tabs: [] });
  }

  // Visit each page for its heading and tabs; 4 pages at a time.
  const routes = [...seen.values()];
  const workers = await Promise.all([0, 1, 2, 3].map(() => context.newPage()));
  let next = 0;
  await Promise.all(workers.map(async (w) => {
    while (next < routes.length) {
      const item = routes[next++];
      try {
        await w.goto(base + item.route, { waitUntil: 'domcontentloaded', timeout: 30_000 });
        await w.waitForTimeout(1200);
        if (new URL(w.url()).pathname !== item.route) item.title = `(redirige a ${new URL(w.url()).pathname})`;
        else {
          const info = await w.evaluate(() => {
            const clean = (s: string | null | undefined) => (s || '').replace(/\s+/g, ' ').trim();
            const main = document.querySelector('main, .content, #main, .page-content, .content-wrapper') || document.body;
            const h = main.querySelector('h1, h2, h3, .card-title, .page-title');
            const tabs = Array.from(main.querySelectorAll('[role="tab"], .el-tabs__item, .nav-tabs .nav-link'))
              .map((t) => clean(t.textContent)).filter(Boolean).slice(0, 12);
            return { title: clean(h?.textContent).slice(0, 80), tabs };
          });
          item.title = info.title;
          item.tabs = info.tabs;
        }
      } catch (error) {
        item.title = '(no cargó)';
      }
      process.stdout.write('.');
    }
  }));
  console.log();
  await browser.close();

  const ok = routes.filter((r) => !r.title.startsWith('(')).sort((a, b) => a.route.localeCompare(b.route));
  writeFileSync(out, JSON.stringify({ portal: base, crawled_at: new Date().toISOString(), routes: ok, products }, null, 2) + '\n');
  console.log(`wrote ${ok.length} routes to ${path.relative(root, out)} (${routes.length - ok.length} skipped: redirect or failed)`);
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch((error) => {
    console.error(error);
    process.exit(1);
  });
}
