/**
 * Real Chrome demo driver.
 *
 * The billing portal sends `X-Frame-Options: SAMEORIGIN`, so it cannot be embedded in another page. This service
 * launches **Google Chrome as a real window** (app mode, dedicated profile) on the demo portal, logs in, follows the
 * orchestrator's route changes and runs the live actions of each turn, so the audience sees a pure Chrome window
 * — never a character or a scaled screenshot inside it.
 *
 * The 3D presenter lives in a separate macOS app (`companion/`), not here. A low-rate CDP screencast is available
 * only while an operator preview actually asks for it (`/mirror.mjpeg`), so the normal live setup runs one renderer.
 *
 * Safety: the page only ever goes to the routes of the verified catalog (`knowledge/portal_routes.json`, crawled from
 * the portal's own menu); any navigation that leaves the portal's origin is sent back, and popups are closed.
 * Credentials (optional) come from `.env` and are never logged.
 *
 *   npm --prefix demo-agent-ts run mirror          real Chrome window; logs in with DEMO_ACCOUNT_USER / DEMO_ACCOUNT_PASS
 *   npm --prefix demo-agent-ts run mirror:login    headed window to log in by hand once (the profile keeps the session)
 *
 * Endpoints (127.0.0.1:DEMO_MIRROR_PORT, default 7879): /status, /focus, /mirror.mjpeg (optional preview), /frame.jpg
 */
import http from 'node:http';
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { VERIFIED_DOM_SELECTORS, VERIFIED_TENANT_ROUTES } from './demo_tools.ts';
import { type DemoAction, describeAction, isLiveAction, runAction } from './actions.ts';
import { ConversationJournal } from './journal.ts';
import type { BrowserContext, Page } from 'playwright-core';

/**
 * Keeps Chrome's password manager and its «Cambia tu contraseña» leak bubble out of the demo profile. The demo
 * passwords are strong, but the profile had saved the old demo one; disabling the service and deleting the saved
 * logins avoids a browser dialog covering the portal on stage.
 */
function disableChromePasswordManager(profile: string): void {
  const defaultDir = path.join(profile, 'Default');
  try {
    mkdirSync(defaultDir, { recursive: true });
  } catch {
    // best effort: the profile is recreated by Chrome if it is missing
  }
  const prefsPath = path.join(defaultDir, 'Preferences');
  let prefs: Record<string, unknown> = {};
  try {
    prefs = JSON.parse(readFileSync(prefsPath, 'utf8')) as Record<string, unknown>;
  } catch {
    prefs = {};
  }
  prefs.credentials_enable_service = false;
  prefs.password_manager_leak_detection = false;
  const profilePrefs = prefs.profile && typeof prefs.profile === 'object' ? (prefs.profile as Record<string, unknown>) : {};
  profilePrefs.password_manager_enabled = false;
  profilePrefs.password_manager_leak_detection = false;
  profilePrefs.background_password_check = false;
  prefs.profile = profilePrefs;
  try {
    writeFileSync(prefsPath, JSON.stringify(prefs));
  } catch {
    // Chrome still starts; this only suppresses an optional browser bubble
  }
  for (const file of ['Login Data', 'Login Data For Account', 'Login Data For Account-journal', 'Login Data-journal']) {
    try {
      rmSync(path.join(defaultDir, file), { force: true });
    } catch {
      // profile files may be locked by a still-closing Chrome; a later restart cleans them
    }
  }
}

/** Verified catalog routes (crawled) plus the Stage 2 module routes. */
function loadAllowedRoutes(): Set<string> {
  const routes = new Set<string>(Object.values(VERIFIED_TENANT_ROUTES));
  const catalog = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', 'knowledge', 'portal_routes.json');
  try {
    const parsed = JSON.parse(readFileSync(catalog, 'utf8')) as { routes?: { route?: unknown }[] };
    for (const item of parsed.routes ?? []) {
      if (typeof item.route === 'string' && /^\/[a-z0-9/_-]*$/.test(item.route) && !item.route.includes('//')) routes.add(item.route);
    }
  } catch {
    // no catalog: the Stage 2 module routes still work
  }
  return routes;
}

export const ALLOWED_ROUTES: ReadonlySet<string> = loadAllowedRoutes();
export const DEFAULT_ROUTE = '/dashboard';
const BOUNDARY = 'valentinaframe';
const MIN_FRAME_GAP_MS = 66;        // at most ~15 frames per second to the studio
const HEARTBEAT_MS = 10_000;        // resend the last frame so idle connections and late clients stay painted
const MAX_CLIENT_BACKLOG = 4 << 20; // skip frames for a client that cannot keep up

// ------------------------------------------------------------------ pure helpers (tested)
export function routeFromPacket(packet: unknown): string | null {
  if (!packet || typeof packet !== 'object') return null;
  const p = packet as Record<string, unknown>;
  if (p.kind === 'route' && typeof p.route === 'string') return p.route;
  if (typeof p.active_route === 'string' && p.active_route) return p.active_route;
  return null;
}

/** Live actions of a turn packet (navigation excluded), with the turn id used to run each turn once. */
export function actionsFromPacket(packet: unknown): { turn: string; actions: DemoAction[] } | null {
  if (!packet || typeof packet !== 'object') return null;
  const p = packet as { turn_id?: unknown; screen_seq?: unknown; cue?: { actions?: unknown } };
  if (p.turn_id === undefined || p.turn_id === null || !p.cue || !Array.isArray(p.cue.actions)) return null;
  // The orchestrator already sent this turn's screen and actions as a `screen` event (screen before voice).
  if (p.screen_seq !== undefined && p.screen_seq !== null) return null;
  const actions = (p.cue.actions as unknown[]).filter(
    (a): a is DemoAction => !!a && typeof a === 'object' && typeof (a as DemoAction).tool === 'string' && isLiveAction(a as DemoAction),
  );
  return actions.length ? { turn: String(p.turn_id), actions } : null;
}

/** `{kind:"screen"}` event: the turn's screen and live actions, sent before its voice starts. */
export function screenFromPacket(packet: unknown): { seq: number; route: string; actions: DemoAction[] } | null {
  if (!packet || typeof packet !== 'object') return null;
  const p = packet as { kind?: unknown; seq?: unknown; route?: unknown; actions?: unknown };
  if (p.kind !== 'screen' || typeof p.seq !== 'number' || typeof p.route !== 'string') return null;
  const actions = Array.isArray(p.actions)
    ? (p.actions as unknown[]).filter((a): a is DemoAction => !!a && typeof a === 'object' && typeof (a as DemoAction).tool === 'string' && isLiveAction(a as DemoAction))
    : [];
  return { seq: p.seq, route: p.route, actions };
}

export function isAllowedRoute(route: string): boolean {
  return ALLOWED_ROUTES.has(route);
}

export function isSameOrigin(url: string, base: string): boolean {
  try {
    return new URL(url).origin === new URL(base).origin;
  } catch {
    return false;
  }
}

/** Splits a text/event-stream buffer into complete `data:` payloads and the unfinished rest. */
export function parseSse(buffer: string): { events: string[]; rest: string } {
  const normalized = buffer.replace(/\r\n/g, '\n');
  const blocks = normalized.split('\n\n');
  const rest = blocks.pop() ?? '';
  const events = blocks
    .map((block) => block.split('\n').filter((line) => line.startsWith('data:')).map((line) => line.slice(5).replace(/^ /, '')).join('\n'))
    .filter((data) => data.length > 0);
  return { events, rest };
}

export function parseViewport(value: string | undefined): { width: number; height: number } {
  const match = /^(\d{3,4})x(\d{3,4})$/.exec((value ?? '').trim());
  if (!match) return { width: 1366, height: 768 };
  return { width: Number(match[1]), height: Number(match[2]) };
}

/** Studio-requested viewport: kept inside a sane desktop range so the portal always renders its full layout. */
export function clampViewport(width: number, height: number): { width: number; height: number } | null {
  if (!Number.isFinite(width) || !Number.isFinite(height)) return null;
  return {
    width: Math.min(2560, Math.max(1100, Math.round(width))),
    height: Math.min(1440, Math.max(620, Math.round(height))),
  };
}

// ------------------------------------------------------------------ service
type MirrorStatus = 'starting' | 'live' | 'login_required' | 'login_failed' | 'error';

class FrameHub {
  latest: Buffer | null = null;
  frames = 0;
  lastFrameAt = 0;
  private clients = new Set<http.ServerResponse>();
  private pending: NodeJS.Timeout | null = null;
  private lastSent = 0;

  /** While a page loads, its half-painted frames are not shown: the previous screen stays until the new one is ready. */
  hold = false;

  push(jpeg: Buffer): void {
    if (this.hold) return;
    this.latest = jpeg;
    this.frames += 1;
    this.lastFrameAt = Date.now();
    if (this.pending) return;
    const wait = Math.max(0, MIN_FRAME_GAP_MS - (Date.now() - this.lastSent));
    this.pending = setTimeout(() => {
      this.pending = null;
      this.broadcast();
    }, wait);
  }

  attach(res: http.ServerResponse): void {
    res.writeHead(200, {
      'Content-Type': `multipart/x-mixed-replace; boundary=${BOUNDARY}`,
      'Cache-Control': 'no-store, no-cache, must-revalidate',
      Pragma: 'no-cache',
      Connection: 'keep-alive',
    });
    res.write(`--${BOUNDARY}\r\n`);
    this.clients.add(res);
    res.on('close', () => this.clients.delete(res));
    if (this.latest) this.writeFrame(res, this.latest);
  }

  broadcast(): void {
    if (!this.latest) return;
    this.lastSent = Date.now();
    for (const res of this.clients) {
      if (res.writableLength > MAX_CLIENT_BACKLOG) continue;
      this.writeFrame(res, this.latest);
    }
  }

  get clientCount(): number {
    return this.clients.size;
  }

  private writeFrame(res: http.ServerResponse, jpeg: Buffer): void {
    // Each part is closed by the next boundary right away, so the browser paints it without waiting for more.
    res.write(`Content-Type: image/jpeg\r\nContent-Length: ${jpeg.length}\r\n\r\n`);
    res.write(jpeg);
    res.write(`\r\n--${BOUNDARY}\r\n`);
  }
}

function log(message: string): void {
  console.log(`${new Date().toISOString()} [mirror] ${message}`);
}

const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

async function main(): Promise<void> {
  const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
  const envFile = path.join(root, '.env');
  if (existsSync(envFile)) process.loadEnvFile(envFile);

  const base = (process.env.DEMO_APP_BASE_URL || 'http://net.localhost:8080').trim().replace(/\/+$/, '');
  if (!/^https?:\/\//.test(base)) throw new Error(`Invalid DEMO_APP_BASE_URL: ${base}`);
  const port = Number(process.env.DEMO_MIRROR_PORT || 7879);
  const orchestrator = (process.env.ORCHESTRATOR_URL || 'http://127.0.0.1:7878').replace(/\/+$/, '');
  let viewport = parseViewport(process.env.DEMO_MIRROR_VIEWPORT);
  const headless = process.env.DEMO_CHROME_HEADLESS === '1' || process.argv.includes('--headless');
  const chromeExecutable = process.env.DEMO_CHROME_EXECUTABLE || '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome';
  const useChrome = !headless && existsSync(chromeExecutable);
  const windowPosition = (process.env.DEMO_CHROME_POSITION || '72,96').trim();
  const windowSize = (process.env.DEMO_CHROME_SIZE || '1366,860').trim();
  // App mode hides the tab/address bar (clean window for the show). DEMO_CHROME_APP=0 opens a normal Chrome window.
  const chromeAppMode = process.env.DEMO_CHROME_APP !== '0';
  const [windowWidth, windowHeight] = windowSize.split(',').map((part) => Number(part.trim()));
  if (Number.isFinite(windowWidth) && Number.isFinite(windowHeight)) {
    viewport = clampViewport(windowWidth, windowHeight) ?? viewport;
  }
  const headed = !headless;
  let browserKind: 'chrome' | 'chromium' = useChrome ? 'chrome' : 'chromium';
  const user = process.env.DEMO_ACCOUNT_USER || '';
  const pass = process.env.DEMO_ACCOUNT_PASS || '';
  const autoLogin = Boolean(user && pass);

  const hub = new FrameHub();
  // Local observability: tail the orchestrator's NDJSON journal into SQLite and serve it to the monitor page.
  const journal = new ConversationJournal({
    jsonlPath: process.env.VALENTINA_CONVERSATIONS_PATH || path.join(root, '.valentina', 'conversations.jsonl'),
    dbPath: process.env.VALENTINA_CONVERSATIONS_DB || path.join(root, '.valentina', 'conversations.db'),
  });
  journal.start();
  log(`journal: ${journal.dbPath}`);
  // Changes on every start: a studio page whose stream belongs to an older mirror reconnects (a restart ends the
  // MJPEG response without an `error` event on the <img>, which would otherwise stay blank).
  const boot = `${process.pid}-${Date.now()}`;
  let status: MirrorStatus = 'starting';
  let lastError = '';
  let route = DEFAULT_ROUTE;
  // Filled once Chrome exists. Declared before the HTTP server so a focus request that arrives while the browser is
  // still starting answers cleanly instead of hitting an uninitialized binding.
  let page = undefined as unknown as Page;

  // --- HTTP (loopback only)
  const server = http.createServer((req, res) => {
    const url = new URL(req.url || '/', 'http://127.0.0.1');
    // The demo is a real Chrome window now: its size belongs to Chrome and the operator, never to a studio pane.
    // Older studio builds may still announce their pane size; acknowledge it without touching the window.
    if (url.pathname === '/viewport') {
      const cors = { 'Access-Control-Allow-Origin': '*', 'Access-Control-Allow-Methods': 'POST, OPTIONS' };
      if (req.method === 'OPTIONS') {
        res.writeHead(204, cors);
        return res.end();
      }
      if (req.method === 'POST') {
        res.writeHead(202, { 'Content-Type': 'application/json', ...cors });
        res.end(JSON.stringify({ ignored: true }));
        return;
      }
    }
    if (url.pathname.startsWith('/journal/')) {
      const cors = { 'Access-Control-Allow-Origin': '*', 'Access-Control-Allow-Methods': 'GET, OPTIONS' };
      if (req.method === 'OPTIONS') {
        res.writeHead(204, cors);
        return res.end();
      }
      try {
        if (url.pathname === '/journal/stats') {
          res.writeHead(200, { 'Content-Type': 'application/json', ...cors, 'Cache-Control': 'no-store' });
          return res.end(
            JSON.stringify({ ...journal.stats(), jsonlPath: journal.jsonlPath, dbPath: journal.dbPath }),
          );
        }
        if (url.pathname === '/journal/events') {
          const limit = Number(url.searchParams.get('limit') || 200);
          const offset = Number(url.searchParams.get('offset') || 0);
          const kind = url.searchParams.get('kind') || '';
          const errors = url.searchParams.get('errors') === '1';
          const q = url.searchParams.get('q') || '';
          const page = journal.events({ limit, offset, kind, errors, q });
          res.writeHead(200, { 'Content-Type': 'application/json', ...cors, 'Cache-Control': 'no-store' });
          return res.end(JSON.stringify(page));
        }
        if (url.pathname === '/journal/export') {
          const lines = journal.exportLines();
          res.writeHead(200, {
            'Content-Type': 'application/x-ndjson; charset=utf-8',
            'Content-Disposition': 'attachment; filename="valentina-conversations.jsonl"',
            ...cors,
            'Cache-Control': 'no-store',
          });
          return res.end(lines);
        }
      } catch (error) {
        res.writeHead(500, { 'Content-Type': 'application/json', ...cors });
        return res.end(JSON.stringify({ error: error instanceof Error ? error.message : String(error) }));
      }
      res.writeHead(404, { 'Content-Type': 'text/plain', ...cors });
      return res.end('journal endpoint not found');
    }
    if (url.pathname === '/focus') {
      const cors = { 'Access-Control-Allow-Origin': '*', 'Access-Control-Allow-Methods': 'POST, OPTIONS' };
      if (req.method === 'OPTIONS') {
        res.writeHead(204, cors);
        return res.end();
      }
      if (req.method === 'POST') {
        if (!page) {
          res.writeHead(503, { 'Content-Type': 'application/json', ...cors });
          return res.end(JSON.stringify({ ok: false, error: 'el navegador demo todavía se está abriendo' }));
        }
        page
          .bringToFront()
          .then(() => {
            res.writeHead(200, { 'Content-Type': 'application/json', ...cors });
            res.end(JSON.stringify({ ok: true }));
          })
          .catch((error) => {
            res.writeHead(500, { 'Content-Type': 'application/json', ...cors });
            res.end(JSON.stringify({ ok: false, error: error instanceof Error ? error.message : String(error) }));
          });
        return;
      }
    }
    if (req.method === 'GET' && url.pathname === '/mirror.mjpeg') return hub.attach(res);
    if (req.method === 'GET' && url.pathname === '/frame.jpg') {
      if (!hub.latest) {
        res.writeHead(503, { 'Content-Type': 'text/plain' });
        return res.end('no frame yet');
      }
      res.writeHead(200, { 'Content-Type': 'image/jpeg', 'Cache-Control': 'no-store' });
      return res.end(hub.latest);
    }
    if (req.method === 'GET' && url.pathname === '/status') {
      res.writeHead(200, { 'Content-Type': 'application/json', 'Access-Control-Allow-Origin': '*', 'Cache-Control': 'no-store' });
      return res.end(JSON.stringify({
        status, boot, route, portal: base, login: autoLogin ? 'auto' : 'manual',
        browser: browserKind, headed,
        window: { position: windowPosition, size: windowSize },
        viewport,
        frames: hub.frames, clients: hub.clientCount,
        last_frame_ms_ago: hub.lastFrameAt ? Date.now() - hub.lastFrameAt : null,
        error: lastError || null,
      }));
    }
    res.writeHead(404, { 'Content-Type': 'text/plain' });
    res.end('not found');
  });
  await new Promise<void>((resolve, reject) => {
    server.once('error', reject);
    server.listen(port, '127.0.0.1', () => resolve());
  });
  log(`driving ${base} in ${browserKind === 'chrome' ? 'a real Chrome window' : 'a Chromium window'} (${windowSize} at ${windowPosition}, login ${autoLogin ? 'auto' : 'manual'}); status on http://127.0.0.1:${port}/status`);

  // --- browser: the demo runs in a real Chrome window, never inside another page or behind a scaled screenshot.
  const { chromium } = await import('playwright-core');
  const launch = (kind: 'chrome' | 'chromium') => {
    const profile = path.join(root, '.valentina', kind === 'chrome' ? 'chrome-demo' : 'demo-browser');
    if (!headless) disableChromePasswordManager(profile);
    return chromium.launchPersistentContext(profile, {
      // The full Chrome build (not the headless shell) keeps the PDF viewer the POS receipt preview embeds.
      ...(kind === 'chrome' ? { channel: 'chrome' as const } : { channel: 'chromium' as const }),
      headless,
      // Headed: leave the viewport alone, the window owns its size. Headless (tests): a fixed emulated viewport.
      viewport: headless ? viewport : null,
      ...(headless ? { deviceScaleFactor: 1 } : {}),
      locale: 'es-PE',
      timezoneId: 'America/Lima',
      args: kind === 'chrome' && !headless
        ? [
            ...(chromeAppMode ? [`--app=${base}${DEFAULT_ROUTE}`] : []),
            `--window-position=${windowPosition}`,
            `--window-size=${windowSize}`,
            '--no-first-run',
            '--no-default-browser-check',
            '--autoplay-policy=no-user-gesture-required',
            '--disable-save-password-bubble',
          ]
        : [],
    });
  };
  let context: BrowserContext;
  try {
    context = await launch(browserKind);
  } catch (error) {
    if (browserKind === 'chrome') {
      const reason = error instanceof Error ? error.message.split('\n')[0] : String(error);
      log(`real Chrome could not start (${reason}); falling back to Chromium`);
      browserKind = 'chromium';
      context = await launch('chromium');
    } else {
      throw error;
    }
  }
  page = context.pages()[0] ?? (await context.newPage());
  // Browser-side errors also feed the local journal (de-duplicated for 15 s so a repeating portal warning does not
  // flood SQLite). They are visible in /monitor under Errores together with the agent's own failures.
  const recentBrowserErrors = new Map<string, number>();
  const recordBrowserError = (category: string, message: string): void => {
    const text = (message || '').slice(0, 1000);
    if (!text) return;
    const key = category + ':' + text;
    const now = Date.now();
    if ((recentBrowserErrors.get(key) || 0) > now - 15_000) return;
    recentBrowserErrors.set(key, now);
    if (recentBrowserErrors.size > 80) recentBrowserErrors.clear();
    try {
      journal.record({ kind: 'error', category, message: text, url: page.url() });
    } catch {
      // observability must never stop the demo
    }
  };
  page.on('pageerror', (error) => recordBrowserError('browser_page', error.message));
  page.on('console', (message) => {
    if (message.type() === 'error') recordBrowserError('browser_console', message.text());
  });
  page.on('crash', () => recordBrowserError('browser_crash', 'la pestaña de Chrome se cerró inesperadamente'));
  await page.bringToFront().catch(() => {});
  context.on('page', (popup) => {
    if (popup !== page) popup.close().catch(() => {});
  });
  context.on('close', () => {
    log('browser closed; exiting');
    process.exit(1);
  });

  const onLoginPage = () => {
    try {
      return new URL(page.url()).pathname.startsWith('/login');
    } catch {
      return false;
    }
  };

  async function login(): Promise<void> {
    await page.fill(VERIFIED_DOM_SELECTORS.login_email, user);
    await page.fill(VERIFIED_DOM_SELECTORS.login_password, pass);
    await Promise.all([
      page.waitForURL((u) => !u.pathname.startsWith('/login'), { timeout: 30_000 }).catch(() => {}),
      page.click(VERIFIED_DOM_SELECTORS.login_submit),
    ]);
  }

  // The portal is a server-rendered page whose Vue app fills the content after DOMContentLoaded (~0.2-0.6 s).
  async function waitUsable(): Promise<void> {
    await page
      .waitForFunction(() => {
        const main = document.querySelector('main, .content, .content-wrapper, #main, .page-content') || document.body;
        const loading = Array.from(document.querySelectorAll('.el-loading-mask')).some((m) => (m as HTMLElement).offsetParent !== null);
        return (main.textContent || '').replace(/\s+/g, '').length > 200 && !loading;
      }, null, { timeout: 2500, polling: 50 })
      .catch(() => {});
  }

  async function freshFrame(): Promise<void> {
    try {
      hub.push(await page.screenshot({ type: 'jpeg', quality: 72 }));
    } catch {
      // the screencast will paint the next frame anyway
    }
  }

  // The access demo logs out and signs back in one turn later. If that turn never comes (model failure, interruption),
  // recover the session instead of leaving the live screen stranded on the login form.
  let loginRecovery: NodeJS.Timeout | null = null;
  const clearLoginRecovery = () => {
    if (loginRecovery) {
      clearTimeout(loginRecovery);
      loginRecovery = null;
    }
  };
  const scheduleLoginRecovery = () => {
    clearLoginRecovery();
    loginRecovery = setTimeout(async () => {
      loginRecovery = null;
      if (!onLoginPage()) return;
      try {
        const result = await runAction(page, base, { tool: 'login_demo' });
        log('access demo auto-recovery: ' + result);
        await freshFrame();
      } catch (error) {
        const reason = error instanceof Error ? error.message.split('\n')[0] : String(error);
        log('access demo auto-recovery failed: ' + reason);
      }
    }, 60_000);
  };

  async function show(target: string): Promise<void> {
    clearLoginRecovery();
    hub.hold = true;
    try {
      await showPage(target);
    } finally {
      hub.hold = false;
      await freshFrame();
    }
  }

  async function showPage(target: string): Promise<void> {
    try {
      await page.goto(base + target, { waitUntil: 'domcontentloaded', timeout: 45_000 });
      if (onLoginPage()) {
        if (!autoLogin) {
          status = 'login_required';
          log('portal asks for login: run `npm --prefix demo-agent-ts run mirror:login` once, or set DEMO_ACCOUNT_USER/PASS');
          return;
        }
        await login();
        if (onLoginPage()) {
          status = 'login_failed';
          log('automatic login failed (check DEMO_ACCOUNT_USER/PASS)');
          return;
        }
        await page.goto(base + target, { waitUntil: 'domcontentloaded', timeout: 45_000 });
      }
      await waitUsable();
      status = 'live';
      lastError = '';
      log(`showing ${target}`);
    } catch (error) {
      status = 'error';
      lastError = error instanceof Error ? error.message.split('\n')[0] : String(error);
      log(`navigation to ${target} failed: ${lastError}`);
    }
  }

  // Navigations run one at a time; a newer route replaces any that has not started yet.
  let queue: Promise<void> = Promise.resolve();
  let wanted = route;
  function request(target: string): Promise<void> {
    wanted = target;
    queue = queue.then(() => (wanted === target ? show(target) : undefined));
    return queue;
  }

  // Screen handshake: the orchestrator holds the voice until the mirror reports the screen (seq 0 = alive).
  async function reportReady(seq: number): Promise<void> {
    await fetch(`${orchestrator}/api/demo/ready`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ seq, route }),
    }).catch(() => {});
  }
  setInterval(() => reportReady(0), 20_000).unref();

  // What each live action really did on screen (cart lines, totals, receipt number, or the failure), so Valentina
  // speaks about what the audience sees instead of figures she imagined. `seq` 0: an action outside a screen event.
  async function reportResult(seq: number, tool: string, ok: boolean, result: string): Promise<void> {
    await fetch(`${orchestrator}/api/demo/result`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ seq, tool, ok, result }),
    }).catch(() => {});
  }

  // Live actions run after the navigation queued before them, and only if their screen is still the one on show.
  const doneTurns = new Set<string>();
  function perform(turn: string, actions: DemoAction[], onRoute: string, seq = 0): void {
    if (doneTurns.has(turn)) return;
    doneTurns.add(turn);
    if (doneTurns.size > 200) doneTurns.delete(doneTurns.values().next().value as string);
    for (const action of actions) {
      queue = queue.then(async () => {
        if (route !== onRoute) {
          await reportResult(seq, action.tool, false, `no se ejecutó: la pantalla cambió a ${route}`);
          return;
        }
        try {
          const result = await runAction(page, base, action);
          log(`action ${describeAction(action)}: ${result}`);
          if (action.tool === 'logout_demo') scheduleLoginRecovery();
          else if (action.tool === 'login_demo') clearLoginRecovery();
          await reportResult(seq, action.tool, true, result);
        } catch (error) {
          const reason = error instanceof Error ? error.message.split('\n')[0] : String(error);
          log(`action ${describeAction(action)} failed: ${reason}`);
          await reportResult(seq, action.tool, false, `falló: ${reason.slice(0, 160)}`);
        }
      });
    }
  }

  page.on('framenavigated', (frame) => {
    if (frame !== page.mainFrame()) return;
    const url = frame.url();
    if (url.startsWith('about:') || url.startsWith('chrome-error:')) return;
    if (!isSameOrigin(url, base)) {
      log('navigation left the portal; going back');
      request(route);
      return;
    }
    // A manual login in the headed window finishes on the portal: continue to the wanted screen.
    if (status === 'login_required' && !onLoginPage()) {
      status = 'live';
      request(route);
    }
  });

  // --- optional operator preview: the CDP screencast only runs while somebody is actually watching it, so the
  // normal live setup (companion app + real Chrome window) does not pay for a second encoded video stream.
  const cdp = await context.newCDPSession(page);
  cdp.on('Page.screencastFrame', (frame: { data: string; sessionId: number }) => {
    hub.push(Buffer.from(frame.data, 'base64'));
    cdp.send('Page.screencastFrameAck', { sessionId: frame.sessionId }).catch(() => {});
  });
  let screencastOn = false;
  const ensurePreview = async () => {
    const wanted = hub.clientCount > 0;
    if (wanted && !screencastOn) {
      try {
        await cdp.send('Page.startScreencast', {
          format: 'jpeg', quality: 70, maxWidth: viewport.width, maxHeight: viewport.height, everyNthFrame: 1,
        });
        screencastOn = true;
      } catch (error) {
        const reason = error instanceof Error ? error.message.split('\n')[0] : String(error);
        log(`preview start failed: ${reason}`);
      }
    } else if (!wanted && screencastOn) {
      screencastOn = false;
      await cdp.send('Page.stopScreencast').catch(() => {});
    }
  };
  setInterval(() => {
    ensurePreview().catch(() => {});
  }, 1000).unref();
  setInterval(() => hub.broadcast(), HEARTBEAT_MS).unref();

  request(route);

  // --- follow the orchestrator's route changes
  const accept = (candidate: string | null): Promise<void> | null => {
    if (!candidate || candidate === route) return null;
    if (!isAllowedRoute(candidate)) {
      log(`ignored route outside the whitelist: ${JSON.stringify(candidate).slice(0, 80)}`);
      return null;
    }
    route = candidate;
    return request(route);
  };
  (async () => {
    for (;;) {
      try {
        accept(routeFromPacket(await (await fetch(`${orchestrator}/api/state`)).json()));
        const response = await fetch(`${orchestrator}/api/events`, { headers: { Accept: 'text/event-stream' } });
        if (!response.ok || !response.body) throw new Error(`events HTTP ${response.status}`);
        log(`following ${orchestrator}/api/events`);
        reportReady(0);
        const reader = response.body.getReader();
        const decoder = new TextDecoder();
        let buffer = '';
        // The first event of a connection replays the last turn: its actions already ran (or are stale).
        let replay = true;
        for (;;) {
          const { value, done } = await reader.read();
          if (done) break;
          buffer += decoder.decode(value, { stream: true });
          const { events, rest } = parseSse(buffer);
          buffer = rest;
          for (const data of events) {
            let packet: unknown;
            try {
              packet = JSON.parse(data);
            } catch {
              continue; // not JSON
            }
            const screen = screenFromPacket(packet);
            if (screen) {
              if (!replay) {
                const navigation = accept(screen.route);
                if (screen.actions.length) perform(`screen:${screen.seq}`, screen.actions, isAllowedRoute(screen.route) ? screen.route : route, screen.seq);
                (navigation ?? Promise.resolve()).then(() => reportReady(screen.seq));
              }
              replay = false;
              continue;
            }
            accept(routeFromPacket(packet));
            const live = actionsFromPacket(packet);
            if (live && replay) doneTurns.add(live.turn);
            else if (live) perform(live.turn, live.actions, route);
            replay = false;
          }
        }
        log('orchestrator event stream ended; reconnecting');
      } catch (error) {
        log(`orchestrator unavailable (${error instanceof Error ? error.message : error}); retrying`);
      }
      await sleep(3000);
    }
  })();

  const shutdown = async () => {
    log('stopping');
    server.close();
    journal.close();
    await context.close().catch(() => {});
    process.exit(0);
  };
  process.on('SIGINT', shutdown);
  process.on('SIGTERM', shutdown);
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch((error) => {
    console.error(error);
    process.exit(1);
  });
}
