import assert from 'node:assert/strict';
import { test } from 'node:test';
import { bestCardIndex, describeCart, isDestructiveLabel, isLiveAction, parseCart, parseSaleQueries } from './actions.ts';

test('destructive labels are recognised whatever the casing', () => {
  for (const label of ['Eliminar', 'ANULAR', 'Inhabilitar', 'Cerrar sesión', 'Pasar a producción', 'Dar de baja']) {
    assert.ok(isDestructiveLabel(label), label);
  }
  for (const label of ['Nuevo', 'Buscar', 'Cobrar', 'Exportar', 'Pagos con tarjeta']) {
    assert.equal(isDestructiveLabel(label), false, label);
  }
});

test('navigation is not a live action', () => {
  assert.equal(isLiveAction({ tool: 'open_route', route: '/pos' }), false);
  assert.equal(isLiveAction({ tool: 'open_demo_module', module: 'pos' }), false);
  assert.ok(isLiveAction({ tool: 'search_product', query: 'x' }));
});

test('a sale takes up to five comma-separated products', () => {
  assert.deepEqual(parseSaleQueries('adaptador, cable hdmi ,,ssd'), ['adaptador', 'cable hdmi', 'ssd']);
  assert.deepEqual(parseSaleQueries(''), []);
  assert.equal(parseSaleQueries('a,b,c,d,e,f,g').length, 5);
  assert.ok(isLiveAction({ tool: 'send_receipt_email', email: 'rosa@gmail.com' }));
});

test('the cart is read exactly as the POS shows it', () => {
  const panel = '99999999 - CLIENTES VARIOS\n1\nAdaptador USB-C a HDMI 4K - Anker\nS/ 59.90\n1\nAdaptador de Audio Bluetooth 5.0 USB - TP-Link\nS/ 35.90\n\nSUBTOTAL\n\nS/ 81.18\n\nIGV\n\nS/ 14.62\n\nTOTAL\n\nS/ 95.80';
  const cart = parseCart(panel);
  assert.equal(cart.lines.length, 2);
  assert.deepEqual(cart.lines[0], { qty: '1', name: 'Adaptador USB-C a HDMI 4K - Anker', amount: 'S/ 59.90' });
  assert.equal(cart.total, 'S/ 95.80');
  assert.equal(cart.igv, 'S/ 14.62');
  assert.match(describeCart(cart), /total a cobrar S\/ 95\.80 \(subtotal S\/ 81\.18, IGV S\/ 14\.62\)/);
  assert.equal(describeCart(parseCart('')), 'carrito vacío');
});

test('the product that matches every word of the request wins over the first search hit', () => {
  const titles = ['Adaptador USB-C a HDMI 4K - Anker', 'Adaptador VGA a HDMI', 'Cable HDMI 2.0 de 1.8 m - Anker'];
  assert.equal(bestCardIndex(titles, 'cable hdmi'), 2);
  assert.equal(bestCardIndex(titles, 'audífonos'), 0, 'no match keeps the first card');
  assert.equal(bestCardIndex(['Audífonos Bluetooth'], 'audifonos'), 0);
  assert.equal(bestCardIndex(titles, ''), 0);
});
