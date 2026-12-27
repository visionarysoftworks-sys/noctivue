// Node test for the browser target: WASM core + CanvasKit renderer, compared
// against the native Skia goldens in runtime-native/tests/golden.
import fs from 'node:fs';
import path from 'node:path';
import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import { loadEngine, CanvasKitRenderer, GestureAdapter } from '../noctivue_web.js';

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, '../../..');
const wasmPath = path.join(root, 'target/wasm32-unknown-unknown/release/noctivue_web.wasm');
const fontsDir = path.join(root, 'runtime-native/tests/fonts');
const goldenDir = path.join(root, 'runtime-native/tests/golden');
const require = createRequire(import.meta.url);
const CanvasKitInit = require('canvaskit-wasm/bin/full/canvaskit.js');
const ck = await CanvasKitInit({ locateFile: (f) => path.join(here, '../node_modules/canvaskit-wasm/bin/full', f) });

let passed = 0;
const test = async (name, fn) => { await fn(); passed++; console.log(`ok   ${name}`); };

// ---------------------------------------------------------------- WASM core
const engine = await loadEngine(fs.readFileSync(wasmPath));

await test('widget tree renders escaped, semantic HTML', () => {
  const html = engine.renderHtml({ kind: 'column', children: [
    { kind: 'heading', text: 'Hi', heading_level: 1 },
    { kind: 'button', text: '<img src=x onerror=alert(1)>', id: 4 },
    { kind: 'switch', text: 'Dark', checked: true },
    { kind: 'image', src: 'javascript:alert(1)', label: 'Logo' },
  ] });
  assert.match(html, /<h1>Hi<\/h1>/);
  assert.ok(!html.includes('<img src=x'), 'markup escaped');
  assert.match(html, /&lt;img src=x onerror=alert\(1\)&gt;/);
  assert.match(html, /role="switch" aria-checked="true"/);
  assert.match(html, /data-nv-id="4"/);
  assert.ok(!html.includes('javascript:'), 'unsafe URL dropped');
});

await test('document wraps tokens and escapes the title', () => {
  const doc = engine.renderDocument({ kind: 'label', text: 'x' }, 'A & B');
  assert.match(doc, /<title>A &amp; B<\/title>/);
  assert.match(doc, /--nv-accent: rgb\(40, 110, 220\)/);
});

await test('errors surface for bad input', () => {
  assert.throws(() => engine.renderHtml({ kind: 'marquee' }), /-2/);
  assert.throws(() => engine.renderHtml({ kind: 'label', role: 'nope' }), /-3/);
});

await test('accessibility audit finds real problems', () => {
  const issues = engine.auditA11y({ kind: 'column', children: [
    { kind: 'heading', text: 'A', heading_level: 1 }, { kind: 'heading', text: 'B', heading_level: 3 },
    { kind: 'button' }, { kind: 'image' } ] });
  const kinds = issues.map((i) => i.issue).sort();
  assert.deepEqual(kinds, ['heading_skip', 'missing_name', 'missing_name']);
  assert.deepEqual(engine.auditA11y({ kind: 'button', text: 'OK' }), []);
});

await test('DOM events translate to native codes', () => {
  assert.deepEqual(engine.translateEvent({ kind: 'click', controlId: 7 }), [5, 7, 0, 0]);
  assert.deepEqual(engine.translateEvent({ kind: 'pointerdown', x: 3, y: 4, button: 1 }), [21, 3, 4, 1]);
  assert.deepEqual(engine.translateEvent({ kind: 'wheel', x: 1, y: 2, wheelDelta: -120 }), [24, 1, 2, -120]);
  assert.deepEqual(engine.translateEvent({ kind: 'contextmenu' }), []);
  assert.deepEqual(engine.translateEvent({ kind: 'click' }), []);
});

await test('WCAG contrast matches reference values', () => {
  assert.ok(Math.abs(engine.contrastRatio([0, 0, 0], [255, 255, 255]) - 21) < 1e-9);
  assert.ok(engine.contrastRatio([0x76, 0x76, 0x76], [255, 255, 255]) > 4.5);
});

await test('spring and bezier animations run in WASM', () => {
  const a = engine.animation;
  const spring = a.createSpring(0, 100, 400, 0.4);
  assert.ok(spring > 0);
  let peak = 0;
  for (let i = 0; i < 600 && !a.isComplete(spring); i++) { a.tickAll(0.01); peak = Math.max(peak, a.value(spring)); }
  assert.ok(peak > 105, `under-damped spring overshoots (peak ${peak})`);
  assert.ok(a.isComplete(spring) && a.value(spring) === 100);
  const bez = a.createBezier(0, 10, 200, 0.42, 0, 0.58, 1);
  a.tickAll(0.1);
  assert.ok(Math.abs(a.value(bez) - 5) < 0.01, 'ease-in-out midpoint');
  a.destroy(spring); a.destroy(bez);
});

await test('2-D scroll physics with platform profile run in WASM', () => {
  const s = engine.scroll2d, id = s.create(0, 500, 900, 100, 300);
  assert.ok(id > 0);
  s.by(id, 30, 50, 0.016);
  assert.deepEqual(s.offset(id), [30, 50]);
  s.setProfile(id, 2); // android: axis lock
  s.by(id, 5, 60, 0.016);
  assert.deepEqual(s.offset(id), [30, 110]);
  s.destroy(id);
});


await test('gesture recognizer runs in WASM: tap, long press, pan+fling drive a scroller', () => {
  const g = engine.gesture, s = engine.scroll2d;
  const id = g.create(2); // android
  g.pointer(id, 1, 0, 0, 10, 20, 0); g.pointer(id, 1, 2, 0, 10, 20, 60);
  assert.deepEqual(g.poll(id), { type: 'tap', x: 10, y: 20, count: 1 });
  assert.equal(g.poll(id), null);
  g.pointer(id, 2, 0, 0, 1, 1, 1000);
  assert.equal(g.nextDeadline(id), 1400, 'android long press is 400 ms');
  g.tick(id, 1410);
  assert.equal(g.poll(id).type, 'longpress');
  g.pointer(id, 2, 2, 0, 1, 1, 1500);
  // Swipe up at 1000 px/s: content scrolls with the finger, then coasts.
  const sc = s.create(0, 1e6, 1e6, 100, 100); s.setProfile(sc, 1);
  let t = 2000; g.pointer(id, 3, 0, 0, 50, 600, t);
  for (let i = 0; i < 20; i++) { t += 16; g.pointer(id, 3, 1, 0, 50, 600 - (t - 2000), t); g.driveScroll2d(id, sc); }
  assert.ok(Math.abs(s.offset(sc)[1] - 320) < 1e-6);
  t += 4; g.pointer(id, 3, 2, 0, 50, 600 - (t - 2000), t); g.driveScroll2d(id, sc);
  for (let i = 0; i < 1500; i++) s.tick(sc, 0.016);
  const coast = s.offset(sc)[1] - 324;
  assert.ok(Math.abs(coast - 500) < 20, `coasts v/k = 500 px, got ${coast}`);
  s.destroy(sc); g.destroy(id);
  assert.equal(g.pointer(id, 1, 0, 0, 0, 0, 0), -1, 'destroyed recognizer rejects input');
});

await test('GestureAdapter turns DOM pointer events into gestures, with timer-driven long press', () => {
  const el = new EventTarget();
  el.getBoundingClientRect = () => ({ left: 100, top: 50 });
  let clock = 0; const timers = [];
  const scheduler = {
    setTimeout: (fn, ms) => { timers.push({ fn, at: clock + ms }); return timers.length; },
    clearTimeout: (h) => { if (timers[h - 1]) timers[h - 1].fn = null; },
  };
  const run = (to) => { clock = to; for (const t of timers) if (t.fn && t.at <= to) { const f = t.fn; t.fn = null; f(); } };
  const seen = [];
  const a = new GestureAdapter(engine, el, { profile: 0, onGesture: (g) => seen.push(g), now: () => clock, scheduler });
  const fire = (type, o) => {
    clock = o.timeStamp;
    const ev = new Event(type);
    for (const [k, v] of Object.entries({ pointerType: 'touch', pointerId: 1, buttons: 1, ...o })) Object.defineProperty(ev, k, { value: v });
    el.dispatchEvent(ev);
  };
  fire('pointerdown', { clientX: 130, clientY: 80, timeStamp: 0 });
  fire('pointerup', { clientX: 130, clientY: 80, timeStamp: 50 });
  assert.deepEqual(seen.splice(0), [{ type: 'tap', x: 30, y: 30, count: 1 }], 'coordinates are element-relative');
  fire('pointerdown', { clientX: 200, clientY: 200, timeStamp: 1000 });
  assert.equal(seen.length, 0);
  run(1499); assert.equal(seen.length, 0, 'not yet');
  run(1501); assert.equal(seen.splice(0)[0].type, 'longpress', 'fires from the timer with no further input');
  fire('pointerup', { clientX: 200, clientY: 200, timeStamp: 1600 });
  assert.equal(seen.length, 0);
  // Mouse hover (no buttons) is ignored; a mouse drag pans using the small slop.
  fire('pointermove', { pointerType: 'mouse', buttons: 0, clientX: 5, clientY: 5, timeStamp: 2000 });
  assert.equal(seen.length, 0);
  fire('pointerdown', { pointerType: 'mouse', pointerId: 7, clientX: 100, clientY: 50, timeStamp: 3000 });
  fire('pointermove', { pointerType: 'mouse', pointerId: 7, buttons: 1, clientX: 110, clientY: 50, timeStamp: 3016 });
  assert.deepEqual(seen.map((g) => g.type), ['panstart', 'pan']);
  a.destroy();
  fire('pointerdown', { clientX: 1, clientY: 1, timeStamp: 9000 });
  assert.equal(seen.length, 2, 'detached after destroy');
});

// ------------------------------------------------------- CanvasKit renderer
const DEJAVU = fs.readFileSync(path.join(fontsDir, 'DejaVuSans.ttf'));
const DEJAVU_BOLD = fs.readFileSync(path.join(fontsDir, 'DejaVuSans-Bold.ttf'));
const ab = (b) => b.buffer.slice(b.byteOffset, b.byteOffset + b.byteLength);

function makeRenderer() {
  const r = new CanvasKitRenderer(ck);
  r.registerFont(1, ab(DEJAVU), 14, 400, false);
  r.registerFont(2, ab(DEJAVU_BOLD), 20, 700, false);
  r.registerFont(3, ab(DEJAVU), 14, 400, true);
  return r;
}

function renderScene(r, w, h, ops, scale, bg) {
  const surface = ck.MakeSurface(w, h);
  r.draw(surface.getCanvas(), ops, scale, bg);
  surface.flush();
  const image = surface.makeImageSnapshot();
  const pixels = image.readPixels(0, 0, { width: w, height: h, colorType: ck.ColorType.RGBA_8888, alphaType: ck.AlphaType.Unpremul, colorSpace: ck.ColorSpace.SRGB });
  image.delete(); surface.delete();
  return { w, h, pixels };
}

function loadGolden(name) {
  const image = ck.MakeImageFromEncoded(fs.readFileSync(path.join(goldenDir, `${name}.png`)));
  const w = image.width(), h = image.height();
  const pixels = image.readPixels(0, 0, { width: w, height: h, colorType: ck.ColorType.RGBA_8888, alphaType: ck.AlphaType.Unpremul, colorSpace: ck.ColorSpace.SRGB });
  image.delete();
  return { w, h, pixels };
}

function compare(a, b, tol) {
  assert.equal(`${a.w}x${a.h}`, `${b.w}x${b.h}`, 'size');
  let bad = 0;
  for (let i = 0; i < a.pixels.length; i += 4) {
    for (let c = 0; c < 3; c++) if (Math.abs(a.pixels[i + c] - b.pixels[i + c]) > tol) { bad++; break; }
  }
  return bad / (a.w * a.h);
}

const R = (type, o) => ({ type, ...o });
const scenes = {
  controls: { size: [240, 130], scale: 1, bg: [24, 26, 30], maxBad: 0.005, ops: [
    R('fill_rect', { rect: [0, 0, 240, 36], color: [40, 110, 220] }),
    R('text', { x: 10, baseline: 25, text: 'Controls', color: [255, 255, 255], font: 2 }),
    R('fill_rect', { rect: [10, 48, 220, 30], color: [48, 52, 60] }),
    R('fill_rect', { rect: [10, 48, 220, 1], color: [100, 110, 125] }),
    R('text', { x: 16, baseline: 68, text: 'text input value', color: [235, 238, 242], font: 1 }),
    R('fill_rect', { rect: [140, 56, 1, 14], color: [235, 238, 242] }),
    R('push_clip', { rect: [10, 90, 90, 24] }),
    R('fill_rect', { rect: [0, 90, 400, 24], color: [60, 90, 60] }),
    R('text', { x: 14, baseline: 107, text: 'clipped clipped clipped', color: [255, 255, 255], font: 1 }),
    R('pop_clip', {}) ] },
  shaping: { size: [300, 140], scale: 1, bg: [24, 26, 30], maxBad: 0.005, ops: [
    R('text', { x: 8, baseline: 22, text: 'Ligatures: fi ffl office', color: [235, 238, 242], font: 1 }),
    R('text', { x: 8, baseline: 48, text: 'العربية: بسم الله الرحمن الرحيم', color: [120, 220, 160], font: 1 }),
    R('text', { x: 8, baseline: 74, text: 'Mixed: abc عربى 123', color: [235, 238, 242], font: 1 }),
    R('text', { x: 8, baseline: 100, text: 'Ελληνικά, Кириллица', color: [230, 200, 120], font: 1 }),
    R('text', { x: 8, baseline: 126, text: 'Synthetic italic style', color: [200, 160, 240], font: 3 }) ] },
  rich_shapes: { size: [260, 180], scale: 1, bg: [226, 229, 236], maxBad: 0.005, ops: [
    R('fill_rect', { rect: [0, 0, 260, 180], color: [226, 229, 236] }),
    R('shadow', { rect: [20, 20, 90, 60], radius: 10, blur: 14, dx: 0, dy: 6, color: [0, 0, 0, 90] }),
    R('round_rect', { rect: [20, 20, 90, 60], radius: 10, color: [255, 255, 255, 255] }),
    R('stroke', { rect: [20, 20, 90, 60], radius: 10, width: 2, color: [40, 110, 220, 255] }),
    R('gradient', { rect: [130, 20, 110, 60], from: [255, 94, 98, 255], to: [255, 195, 113, 255], vertical: false, radius: 12 }),
    R('path', { svg: 'M30 150 L60 100 L90 150 Z', color: [34, 139, 94, 255], stroke_width: 0 }),
    R('path', { svg: 'M110 150 C 130 90, 170 90, 190 150', color: [40, 40, 60, 255], stroke_width: 3 }),
    R('backdrop_blur', { rect: [200, 100, 50, 70], radius: 8, sigma: 3 }),
    R('stroke', { rect: [200, 100, 50, 70], radius: 8, width: 1, color: [255, 255, 255, 200] }) ] },
};

for (const [name, s] of Object.entries(scenes)) {
  await test(`CanvasKit "${name}" matches the native Skia golden`, () => {
    const r = makeRenderer();
    const actual = renderScene(r, s.size[0], s.size[1], s.ops, s.scale, s.bg);
    const bad = compare(actual, loadGolden(name), 16);
    console.log(`       differing pixels: ${(bad * 100).toFixed(3)}% (limit ${(s.maxBad * 100).toFixed(1)}%)`);
    assert.ok(bad <= s.maxBad, `${name}: ${(bad * 100).toFixed(2)}% pixels differ`);
  });
}

await test('CanvasKit measures text like the native shaper', () => {
  const r = makeRenderer();
  const a = r.measureText(1, 'abcdef').width, b = r.measureText(1, 'ab').width;
  assert.ok(a > b * 2);
  const arabic = 'بسم';
  const whole = r.measureText(1, arabic).width;
  const parts = [...arabic].reduce((sum, c) => sum + r.measureText(1, c).width, 0);
  assert.ok(Math.abs(whole - parts) > 0.5, 'Arabic is shaped (joined), not concatenated');
});

console.log(`\n${passed} tests passed`);
process.exit(0);
