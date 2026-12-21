// Noctivue UI engine for the browser.
//  - loadEngine(): the WASM core (HTML/ARIA target, a11y audit, events, animation, scroll)
//  - CanvasKitRenderer: Skia-on-WASM renderer for the same display list the native
//    backends draw. Op objects use the same fields as `skia_backend::Op`
//    (all coordinates are logical pixels; colors are [r,g,b] or [r,g,b,a] 0..255).

export async function loadEngine(wasmBytes) {
  const { instance } = await WebAssembly.instantiate(wasmBytes, {});
  const x = instance.exports;
  const enc = new TextEncoder(), dec = new TextDecoder();
  const withString = (s, f) => {
    const bytes = enc.encode(s);
    const ptr = x.nv_alloc(bytes.length);
    new Uint8Array(x.memory.buffer, ptr, bytes.length).set(bytes);
    try { return f(ptr, bytes.length); } finally { x.nv_dealloc(ptr, bytes.length); }
  };
  const out = () => dec.decode(new Uint8Array(x.memory.buffer, x.nv_out_ptr(), x.nv_out_len()).slice());
  const checked = (code, what) => { if (code !== 0) throw new Error(`${what} failed (${code})`); };
  return {
    exports: x,
    renderHtml(tree) {
      checked(withString(JSON.stringify(tree), (p, n) => x.nv_render_html(p, n)), 'renderHtml');
      return out();
    },
    renderDocument(tree, title) {
      checked(withString(JSON.stringify(tree), (p, n) => withString(title, (tp, tn) => x.nv_render_document(p, n, tp, tn))), 'renderDocument');
      return out();
    },
    auditA11y(tree) {
      checked(withString(JSON.stringify(tree), (p, n) => x.nv_a11y_audit(p, n)), 'auditA11y');
      return JSON.parse(out());
    },
    translateEvent({ kind, controlId = -1, x: px = 0, y = 0, button = 0, keyCode = 0, wheelDelta = 0 }) {
      withString(kind, (p, n) => x.nv_translate_event(p, n, controlId, px, y, button, keyCode, wheelDelta));
      return JSON.parse(out());
    },
    contrastRatio: (a, b) => x.nv_contrast_ratio(a[0], a[1], a[2], b[0], b[1], b[2]),
    animation: {
      createSpring: (from, to, stiffness, damping, reduced = 0) => x.noctivue_gui_animation_create_spring(from, to, stiffness, damping, reduced),
      createBezier: (from, to, ms, x1, y1, x2, y2, reduced = 0) => x.noctivue_gui_animation_create_bezier(from, to, BigInt(ms), x1, y1, x2, y2, reduced),
      tickAll: (seconds) => x.noctivue_gui_animation_tick_all(seconds),
      value: (id) => x.noctivue_gui_animation_value(id),
      isComplete: (id) => x.noctivue_gui_animation_is_complete(id) === 1,
      destroy: (id) => x.noctivue_gui_animation_destroy(id),
    },
    gesture: {
      /** profile: 0 default, 1 apple, 2 android, 3 windows, 4 linux */
      create: (profile = 0) => x.noctivue_gui_gesture_create(profile),
      destroy: (id) => x.noctivue_gui_gesture_destroy(id),
      setOption: (id, key, value) => x.noctivue_gui_gesture_set_option(id, key, value),
      pointer: (id, pointerId, phase, kind, px, py, timeMs) => x.noctivue_gui_gesture_pointer(id, pointerId, phase, kind, px, py, timeMs),
      tick: (id, timeMs) => x.noctivue_gui_gesture_tick(id, timeMs),
      /** Time (ms) of the next timer-driven gesture, or NaN. */
      nextDeadline: (id) => x.noctivue_gui_gesture_next_deadline(id),
      /** Pops the next gesture as a plain object, or null. */
      poll(id) {
        const code = x.noctivue_gui_gesture_poll(id);
        if (code <= 0) return null;
        const v = (i) => x.noctivue_gui_gesture_value(id, i);
        switch (code) {
          case 1: return { type: 'tap', x: v(0), y: v(1), count: v(2) };
          case 2: return { type: 'longpress', x: v(0), y: v(1) };
          case 3: return { type: 'panstart', x: v(0), y: v(1) };
          case 4: return { type: 'pan', x: v(0), y: v(1), dx: v(2), dy: v(3), totalDx: v(4), totalDy: v(5) };
          case 5: return { type: 'panend', x: v(0), y: v(1), vx: v(2), vy: v(3), fling: v(4) === 1 };
          case 6: return { type: 'pinchstart', cx: v(0), cy: v(1), span: v(2) };
          case 7: return { type: 'pinch', cx: v(0), cy: v(1), scale: v(2), deltaScale: v(3), rotation: v(4), deltaRotation: v(5) };
          case 8: return { type: 'pinchend', cx: v(0), cy: v(1), scale: v(2), rotation: v(3) };
          case 9: return { type: 'twofingertap', x: v(0), y: v(1) };
          default: return null;
        }
      },
      /** Pan -> scroll2d with finger tracking and measured fling; other gestures stay queued. */
      driveScroll2d: (gestureId, scrollId) => x.noctivue_gui_gesture_drive_scroll2d(gestureId, scrollId),
    },
    scroll2d: {
      fling: (id, vx, vy) => x.noctivue_gui_scroll2d_fling(id, vx, vy),
      create: (parent, cw, ch, vw, vh) => x.noctivue_gui_scroll2d_create(parent, cw, ch, vw, vh),
      by: (id, dx, dy, seconds) => x.noctivue_gui_scroll2d_by(id, dx, dy, seconds),
      tick: (id, seconds) => x.noctivue_gui_scroll2d_tick(id, seconds),
      setProfile: (id, profile) => x.noctivue_gui_scroll2d_set_profile(id, profile),
      offset: (id) => [x.noctivue_gui_scroll2d_offset_x(id), x.noctivue_gui_scroll2d_offset_y(id)],
      destroy: (id) => x.noctivue_gui_scroll2d_destroy(id),
    },
  };
}

export class CanvasKitRenderer {
  constructor(CanvasKit) {
    this.ck = CanvasKit;
    this.provider = CanvasKit.TypefaceFontProvider.Make();
    this.fonts = new Map();
    this.images = new Map();
  }

  registerFont(id, arrayBuffer, size, weight = 400, italic = false) {
    const alias = `noctivue-font-${id}`;
    this.provider.registerFont(arrayBuffer, alias);
    this.fonts.set(id, { alias, size, weight, italic });
  }

  registerImageRgba(id, width, height, rgba) {
    const ck = this.ck;
    const image = ck.MakeImage(
      { width, height, alphaType: ck.AlphaType.Unpremul, colorType: ck.ColorType.RGBA_8888, colorSpace: ck.ColorSpace.SRGB },
      rgba, width * 4);
    if (!image) return false;
    this.images.set(id, image);
    return true;
  }

  color(c) { return this.ck.Color(c[0], c[1], c[2], (c.length > 3 ? c[3] : 255) / 255); }

  paragraph(font, scale, text, color) {
    const ck = this.ck, f = this.fonts.get(font);
    if (!f) return null;
    const style = new ck.ParagraphStyle({
      textStyle: {
        color: this.color(color), fontFamilies: [f.alias], fontSize: Math.max(1, f.size * scale),
        fontStyle: { weight: { value: f.weight }, slant: f.italic ? ck.FontSlant.Italic : ck.FontSlant.Upright },
      },
    });
    const builder = ck.ParagraphBuilder.MakeFromFontProvider(style, this.provider);
    builder.addText(text);
    const p = builder.build();
    builder.delete();
    p.layout(1e7);
    return p;
  }

  measureText(font, text) {
    const p = this.paragraph(font, 1, text, [0, 0, 0]);
    if (!p) return null;
    const m = { width: p.getMaxIntrinsicWidth(), height: p.getHeight(), baseline: p.getAlphabeticBaseline() };
    p.delete();
    return m;
  }

  draw(canvas, ops, scale, background, dirty = null) {
    const ck = this.ck;
    const dev = ([x, y, w, h]) => ck.LTRBRect(
      Math.floor(x * scale), Math.floor(y * scale), Math.ceil((x + w) * scale), Math.ceil((y + h) * scale));
    const rrect = (r, radius) => ck.RRectXY(r, Math.max(0, radius), Math.max(0, radius));
    const base = canvas.getSaveCount();
    canvas.save();
    if (dirty) {
      const r = dev(dirty);
      canvas.clipRect(r, ck.ClipOp.Intersect, false);
      const bg = new ck.Paint(); bg.setAntiAlias(false); bg.setColor(this.color(background));
      canvas.drawRect(r, bg); bg.delete();
    } else {
      canvas.clear(this.color(background));
    }
    let depth = 0;
    for (const op of ops) {
      const paint = new ck.Paint();
      paint.setAntiAlias(true);
      try {
        switch (op.type) {
          case 'push_clip': canvas.save(); canvas.clipRect(dev(op.rect), ck.ClipOp.Intersect, false); depth++; break;
          case 'pop_clip': if (depth > 0) { canvas.restore(); depth--; } break;
          case 'fill_rect': paint.setAntiAlias(false); paint.setColor(this.color(op.color)); canvas.drawRect(dev(op.rect), paint); break;
          case 'round_rect': paint.setColor(this.color(op.color)); canvas.drawRRect(rrect(dev(op.rect), op.radius * scale), paint); break;
          case 'stroke': {
            const w = Math.max(1, op.width * scale);
            paint.setStyle(ck.PaintStyle.Stroke); paint.setStrokeWidth(w); paint.setColor(this.color(op.color));
            const r = dev(op.rect);
            const inset = ck.LTRBRect(r[0] + w / 2, r[1] + w / 2, r[2] - w / 2, r[3] - w / 2);
            canvas.drawRRect(rrect(inset, Math.max(0, op.radius * scale - w / 2)), paint);
            break;
          }
          case 'gradient': {
            const r = dev(op.rect);
            const end = op.vertical ? [r[0], r[3]] : [r[2], r[1]];
            paint.setShader(ck.Shader.MakeLinearGradient([r[0], r[1]], end,
              [this.color(op.from), this.color(op.to)], null, ck.TileMode.Clamp));
            canvas.drawRRect(rrect(r, (op.radius || 0) * scale), paint);
            break;
          }
          case 'shadow': {
            const r = dev(op.rect);
            const moved = ck.LTRBRect(r[0] + op.dx * scale, r[1] + op.dy * scale, r[2] + op.dx * scale, r[3] + op.dy * scale);
            paint.setColor(this.color(op.color));
            paint.setMaskFilter(ck.MaskFilter.MakeBlur(ck.BlurStyle.Normal, Math.max(0.1, op.blur * scale / 2), true));
            canvas.save();
            canvas.clipRRect(rrect(r, op.radius * scale), ck.ClipOp.Difference, true);
            canvas.drawRRect(rrect(moved, op.radius * scale), paint);
            canvas.restore();
            break;
          }
          case 'path': {
            const path = ck.Path.MakeFromSVGString(op.svg);
            if (path) {
              paint.setColor(this.color(op.color));
              if (op.stroke_width > 0) { paint.setStyle(ck.PaintStyle.Stroke); paint.setStrokeWidth(op.stroke_width * scale); }
              canvas.save(); canvas.scale(scale, scale); canvas.drawPath(path, paint); canvas.restore();
              path.delete();
            }
            break;
          }
          case 'backdrop_blur': {
            const r = dev(op.rect), s = op.sigma * scale;
            const filter = ck.ImageFilter.MakeBlur(s, s, ck.TileMode.Clamp, null);
            canvas.save();
            canvas.clipRRect(rrect(r, op.radius * scale), ck.ClipOp.Intersect, true);
            canvas.saveLayer(null, r, filter, 0);
            canvas.restore(); canvas.restore();
            filter.delete();
            break;
          }
          case 'image': {
            const image = this.images.get(op.image);
            if (image) {
              const r = dev(op.rect);
              canvas.drawImageRectOptions(image, ck.LTRBRect(0, 0, image.width(), image.height()), r,
                ck.FilterMode.Linear, ck.MipmapMode.None, paint);
            }
            break;
          }
          case 'text': {
            if (!op.text) break;
            const p = this.paragraph(op.font, scale, op.text, op.color);
            if (p) {
              canvas.drawParagraph(p, Math.round(op.x * scale), Math.round(op.baseline * scale) - p.getAlphabeticBaseline());
              p.delete();
            }
            break;
          }
        }
      } finally { paint.delete(); }
    }
    while (depth-- > 0) canvas.restore();
    canvas.restoreToCount(base);
  }
}

/**
 * Feeds DOM Pointer Events to the engine's gesture recognizer and delivers
 * recognized gestures to `onGesture`. Coordinates are CSS pixels relative to
 * the element. Long press and delayed taps are driven by a timer.
 */
export class GestureAdapter {
  /**
   * @param engine   result of loadEngine()
   * @param element  anything with addEventListener (and optionally getBoundingClientRect)
   * @param opts.now        clock in the same timebase as event.timeStamp (default performance.now)
   * @param opts.scheduler  {setTimeout, clearTimeout} (injectable for tests)
   */
  constructor(engine, element, { profile = 0, onGesture, options = {}, now = () => performance.now(), scheduler = globalThis } = {}) {
    this.engine = engine; this.element = element; this.onGesture = onGesture; this.now = now; this.sched = scheduler;
    this.id = engine.gesture.create(profile);
    if (this.id < 0) throw new Error(`bad gesture profile ${profile}`);
    for (const [key, value] of Object.entries(options)) engine.gesture.setOption(this.id, Number(key), value);
    this.timer = null;
    const phases = { pointerdown: 0, pointermove: 1, pointerup: 2, pointercancel: 3 };
    this.handlers = {};
    for (const [type, phase] of Object.entries(phases)) {
      this.handlers[type] = (e) => this.feed(phase, e);
      element.addEventListener(type, this.handlers[type]);
    }
  }
  origin() { return this.element.getBoundingClientRect ? this.element.getBoundingClientRect() : { left: 0, top: 0 }; }
  feed(phase, e) {
    const kind = e.pointerType === 'mouse' ? 1 : e.pointerType === 'pen' ? 2 : 0;
    if (kind === 1 && phase === 1 && e.buttons === 0) return; // mouse hover is not a gesture
    const o = this.origin();
    const t = e.timeStamp ?? this.now();
    this.engine.gesture.pointer(this.id, e.pointerId, phase, kind, e.clientX - o.left, e.clientY - o.top, t);
    this.engine.gesture.tick(this.id, t);
    this.pump();
    this.arm();
  }
  pump() { for (let g; (g = this.engine.gesture.poll(this.id)); ) this.onGesture?.(g); }
  /** Sleep until the next long-press / delayed-tap deadline, if any. */
  arm() {
    if (this.timer != null) { this.sched.clearTimeout(this.timer); this.timer = null; }
    const deadline = this.engine.gesture.nextDeadline(this.id);
    if (!Number.isFinite(deadline)) return;
    this.timer = this.sched.setTimeout(() => {
      this.timer = null;
      this.engine.gesture.tick(this.id, this.now());
      this.pump();
      this.arm();
    }, Math.max(0, deadline - this.now()));
  }
  destroy() {
    for (const [type, h] of Object.entries(this.handlers)) this.element.removeEventListener(type, h);
    if (this.timer != null) this.sched.clearTimeout(this.timer);
    this.engine.gesture.destroy(this.id);
  }
}
