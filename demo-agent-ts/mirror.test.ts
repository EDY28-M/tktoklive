import assert from 'node:assert/strict';
import { test } from 'node:test';
import { actionsFromPacket, clampViewport, isAllowedRoute, screenFromPacket, isSameOrigin, parseSse, parseViewport, routeFromPacket } from './mirror.ts';

test('only the verified tenant routes are followed', () => {
  assert.ok(isAllowedRoute('/dashboard'));
  assert.ok(isAllowedRoute('/reports/kardex'));
  for (const bad of ['/settings', '/dashboard/../users', 'https://evil.example/', '//evil.example', '/documents?x=1', '']) {
    assert.equal(isAllowedRoute(bad), false, bad);
  }
});

test('route comes from route events and turn packets only', () => {
  assert.equal(routeFromPacket({ kind: 'route', route: '/pos' }), '/pos');
  assert.equal(routeFromPacket({ cue: {}, active_route: '/items' }), '/items');
  assert.equal(routeFromPacket({ kind: 'audio_chunk', pcm_base64: 'AAAA' }), null);
  assert.equal(routeFromPacket({ kind: 'route', route: 7 }), null);
  assert.equal(routeFromPacket(null), null);
});

test('navigation guard compares full origins', () => {
  const base = 'https://net.facturador.sistemavirtual.online';
  assert.ok(isSameOrigin(base + '/documents', base));
  assert.equal(isSameOrigin('https://net.facturador.sistemavirtual.online.evil.example/', base), false);
  assert.equal(isSameOrigin('http://net.facturador.sistemavirtual.online/documents', base), false);
  assert.equal(isSameOrigin('not a url', base), false);
});

test('SSE parsing keeps partial events for the next chunk', () => {
  const first = parseSse('data: {"kind":"route","route":"/pos"}\n\ndata: {"kind":"ro');
  assert.deepEqual(first.events, ['{"kind":"route","route":"/pos"}']);
  const second = parseSse(first.rest + 'ute","route":"/cash"}\r\n\r\n');
  assert.deepEqual(second.events, ['{"kind":"route","route":"/cash"}']);
  assert.equal(second.rest, '');
});

test('viewport parsing falls back to 1366x768', () => {
  assert.deepEqual(parseViewport('1600x900'), { width: 1600, height: 900 });
  assert.deepEqual(parseViewport('huge'), { width: 1366, height: 768 });
  assert.deepEqual(parseViewport(undefined), { width: 1366, height: 768 });
});

test('studio viewport requests are clamped to a desktop range', () => {
  assert.deepEqual(clampViewport(1340.4, 870), { width: 1340, height: 870 });
  assert.deepEqual(clampViewport(300, 9000), { width: 1100, height: 1440 });
  assert.deepEqual(clampViewport(9000, 100), { width: 2560, height: 620 });
  assert.equal(clampViewport(NaN, 800), null);
});

test('the whole crawled portal catalog is followed, not only the main modules', () => {
  for (const route of ['/ecommerce/configuration', '/purchases/create', '/treasury/cash-flow', '/list-settings', '/reports/sire/rce']) {
    assert.ok(isAllowedRoute(route), route);
  }
});

test('live actions come from turn packets, without navigation and without unknown shapes', () => {
  const packet = {
    turn_id: 42,
    cue: { actions: [{ tool: 'open_route', route: '/pos' }, { tool: 'pos_sale', query: 'cable' }, 'bad', { nope: 1 }] },
  };
  assert.deepEqual(actionsFromPacket(packet), { turn: '42', actions: [{ tool: 'pos_sale', query: 'cable' }] });
  assert.equal(actionsFromPacket({ turn_id: 1, cue: { actions: [{ tool: 'open_route', route: '/pos' }] } }), null);
  assert.equal(actionsFromPacket({ kind: 'route', route: '/pos' }), null);
  assert.equal(actionsFromPacket({ cue: { actions: [{ tool: 'pos_pay' }] } }), null, 'no turn id: never executed');
});

test('screen events carry the turn route and actions; their turn packet is not executed again', () => {
  assert.deepEqual(screenFromPacket({ kind: 'screen', seq: 7, route: '/pos', actions: [{ tool: 'pos_sale', query: 'cable' }, { tool: 'open_route', route: '/pos' }] }),
    { seq: 7, route: '/pos', actions: [{ tool: 'pos_sale', query: 'cable' }] });
  assert.equal(screenFromPacket({ kind: 'route', route: '/pos' }), null);
  assert.equal(screenFromPacket({ kind: 'screen', seq: '7', route: '/pos' }), null);
  assert.equal(actionsFromPacket({ turn_id: 9, screen_seq: 7, cue: { actions: [{ tool: 'pos_pay' }] } }), null);
});
