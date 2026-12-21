//! Skia rendering backend (UI engine generation 1).
//!
//! Platform-neutral: it consumes the same five-command display list the
//! software rasterizer consumes (`PushClip`, `PopClip`, `FillRect`, `Text`,
//! `Image`) and draws it onto any Skia canvas -- a CPU raster surface (used by
//! the softbuffer path and the tests) or a GPU surface (see `skia_gl`).
//!
//! All coordinates in [`Op`] are logical pixels; the renderer applies the
//! window scale factor. Rectangles and clips are snapped to device pixels
//! (matching the legacy rasterizer); text is shaped by Skia's paragraph layer
//! (HarfBuzz + ICU bidi), which gives ligatures, complex scripts and font
//! fallback.

use std::collections::HashMap;

use skia_safe::canvas::SaveLayerRec;
use skia_safe::font_arguments::{variation_position::Coordinate, VariationPosition};
use skia_safe::font_style::{Slant, Weight, Width};
use skia_safe::gradient::{
    shaders as gradient_shaders, Colors, Gradient as GradientSpec, Interpolation,
};
use skia_safe::textlayout::{
    FontCollection, Paragraph, ParagraphBuilder, ParagraphStyle, TextStyle, TypefaceFontProvider,
};
use skia_safe::FourByteTag;
use skia_safe::{
    image_filters, AlphaType, BlurStyle, Canvas, ClipOp, Color, Color4f, ColorType, Data,
    FilterMode, FontArguments, FontMgr, FontStyle, Image, ImageInfo, MaskFilter, MipmapMode, Paint,
    PaintStyle, Path, RRect, Rect, SamplingOptions, Surface, TileMode,
};

/// Integer logical rectangle: x, y, width, height.
pub type IRect = (i64, i64, i64, i64);

/// One display-list operation.
#[derive(Clone, Debug)]
pub enum Op<'a> {
    PushClip(IRect),
    PopClip,
    FillRect(IRect, [u8; 3]),
    /// `x` is the pen origin, `baseline` the alphabetic baseline (logical px).
    Text {
        x: i64,
        baseline: i64,
        text: &'a str,
        color: [u8; 3],
        font: i32,
    },
    /// Like `Text`, but `y` is the top of the text box (GDI-style origin).
    TextTop {
        x: i64,
        y: i64,
        text: &'a str,
        color: [u8; 3],
        font: i32,
    },
    Image(IRect, i32),
    /// Filled rounded rectangle; `color` is straight-alpha RGBA.
    RoundRect {
        rect: IRect,
        radius: f32,
        color: [u8; 4],
    },
    /// Rounded-rectangle outline of `width` logical px, drawn inside the rect.
    Stroke {
        rect: IRect,
        radius: f32,
        width: f32,
        color: [u8; 4],
    },
    /// Two-stop linear gradient across the rect (top→bottom if `vertical`,
    /// else left→right), with optional corner radius.
    Gradient {
        rect: IRect,
        from: [u8; 4],
        to: [u8; 4],
        vertical: bool,
        radius: f32,
    },
    /// Blurred drop shadow of a rounded rect, offset by `(dx, dy)`, drawn
    /// only outside the rect itself (the rect's interior stays untouched).
    Shadow {
        rect: IRect,
        radius: f32,
        blur: f32,
        dx: f32,
        dy: f32,
        color: [u8; 4],
    },
    /// SVG path data (`M..L..C..Z`) in logical px; fills, or strokes when
    /// `stroke_width > 0`. Invalid path data is ignored.
    Path {
        x: i64,
        y: i64,
        svg: &'a str,
        color: [u8; 4],
        stroke_width: f32,
    },
    /// Blurs what is already drawn beneath `rect` (frosted-glass effect).
    BackdropBlur {
        rect: IRect,
        radius: f32,
        sigma: f32,
    },
}

#[derive(Debug)]
pub enum SkiaError {
    InvalidFont,
    SurfaceCreation,
    ReadPixels,
}

struct FontEntry {
    alias: String,
    size: f32,
    weight: i32,
    italic: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextMetrics {
    pub width: f32,
    pub height: f32,
    pub baseline: f32,
}

/// Paragraph (shaped text) cache counters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CacheStats {
    pub hits: u64,
    pub misses: u64,
    /// Entries dropped by LRU eviction.
    pub evicted: u64,
}

type ParaKey = (i32, u32, [u8; 3], String);

pub struct SkiaRenderer {
    provider: TypefaceFontProvider,
    collection: FontCollection,
    fonts: HashMap<i32, FontEntry>,
    images: HashMap<i32, Image>,
    paragraphs: HashMap<ParaKey, (Paragraph, u64)>,
    tick: u64,
    stats: CacheStats,
    surface: Option<Surface>,
    surface_size: (i32, i32),
}

fn rgba(c: [u8; 4]) -> Color {
    Color::from_argb(c[3], c[0], c[1], c[2])
}

fn rrect(rect: Rect, radius: f64) -> RRect {
    let r = radius.max(0.0) as f32;
    RRect::new_rect_xy(rect, r, r)
}

pub const PARAGRAPH_CACHE_LIMIT: usize = 1024;

impl Default for SkiaRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl SkiaRenderer {
    pub fn new() -> Self {
        let provider = TypefaceFontProvider::new();
        let mut collection = FontCollection::new();
        collection.set_asset_font_manager(Some(FontMgr::from(provider.clone())));
        // System fonts act as the fallback chain for glyphs the registered
        // typefaces lack (CJK, emoji, ...).
        collection.set_default_font_manager(FontMgr::default(), None);
        Self {
            provider,
            collection,
            fonts: HashMap::new(),
            images: HashMap::new(),
            paragraphs: HashMap::new(),
            tick: 0,
            stats: CacheStats::default(),
            surface: None,
            surface_size: (0, 0),
        }
    }

    // ----- fonts ---------------------------------------------------------

    /// Register a font face under `id`. `size` is in logical pixels, `weight`
    /// is 100..=900. Variable fonts get their `wght` axis set; static fonts
    /// rely on Skia's synthetic emboldening / skew for missing styles.
    pub fn register_font(
        &mut self,
        id: i32,
        data: &[u8],
        collection_index: u32,
        size: f32,
        weight: i32,
        italic: bool,
    ) -> Result<(), SkiaError> {
        let mgr = FontMgr::default();
        let mut typeface = mgr
            .new_from_data(Data::new_copy(data), collection_index)
            .ok_or(SkiaError::InvalidFont)?;
        if let Some(axes) = typeface.variation_design_parameters() {
            let tag = FourByteTag::from_chars('w', 'g', 'h', 't');
            if let Some(axis) = axes.iter().find(|axis| axis.tag == tag) {
                let value = (weight as f32).clamp(axis.min, axis.max);
                let coordinates = [Coordinate { axis: tag, value }];
                let position = VariationPosition {
                    coordinates: &coordinates,
                };
                let arguments = FontArguments::new().set_variation_design_position(position);
                if let Some(clone) = typeface.clone_with_arguments(&arguments) {
                    typeface = clone;
                }
            }
        }
        let alias = format!("noctivue-font-{id}");
        self.provider
            .register_typeface(typeface, Some(alias.as_str()));
        self.fonts.insert(
            id,
            FontEntry {
                alias,
                size,
                weight,
                italic,
            },
        );
        self.paragraphs.clear();
        Ok(())
    }

    /// Register an installed system font by family name (DirectWrite on
    /// Windows, CoreText on macOS, fontconfig on Linux). Fails when the family
    /// does not exist, rather than silently substituting another face.
    pub fn register_system_font(
        &mut self,
        id: i32,
        family: &str,
        size: f32,
        weight: i32,
        italic: bool,
    ) -> Result<(), SkiaError> {
        let style = FontStyle::new(
            Weight::from(weight),
            Width::NORMAL,
            if italic {
                Slant::Italic
            } else {
                Slant::Upright
            },
        );
        let typeface = FontMgr::default()
            .match_family_style(family, style)
            .ok_or(SkiaError::InvalidFont)?;
        let alias = format!("noctivue-font-{id}");
        self.provider
            .register_typeface(typeface, Some(alias.as_str()));
        self.fonts.insert(
            id,
            FontEntry {
                alias,
                size,
                weight,
                italic,
            },
        );
        self.paragraphs.clear();
        Ok(())
    }

    pub fn unregister_font(&mut self, id: i32) {
        self.fonts.remove(&id);
        self.paragraphs.retain(|key, _| key.0 != id);
    }

    pub fn has_font(&self, id: i32) -> bool {
        self.fonts.contains_key(&id)
    }

    // ----- images --------------------------------------------------------

    /// Register straight-alpha RGBA8 pixels under `id`.
    pub fn register_image_rgba(&mut self, id: i32, width: u32, height: u32, rgba: &[u8]) -> bool {
        if width == 0 || height == 0 || rgba.len() < (width as usize) * (height as usize) * 4 {
            return false;
        }

        let info = ImageInfo::new(
            (width as i32, height as i32),
            ColorType::RGBA8888,
            AlphaType::Unpremul,
            None,
        );
        let data = Data::new_copy(&rgba[..(width as usize) * (height as usize) * 4]);
        match skia_safe::images::raster_from_data(&info, data, (width as usize) * 4) {
            Some(image) => {
                self.images.insert(id, image);
                true
            }
            None => false,
        }
    }

    pub fn has_image(&self, id: i32) -> bool {
        self.images.contains_key(&id)
    }

    /// Register an encoded image (PNG, JPEG, GIF, BMP, WebP, ...) under `id`;
    /// returns its pixel size. Used by hosts that load files themselves.
    pub fn register_image_encoded(&mut self, id: i32, bytes: &[u8]) -> Option<(i32, i32)> {
        let image = Image::from_encoded(Data::new_copy(bytes))?;
        let size = (image.width(), image.height());
        // Decode once up front so painting never decodes.
        let image = image.make_raster_image(None, None)?;
        self.images.insert(id, image);
        Some(size)
    }

    pub fn unregister_image(&mut self, id: i32) {
        self.images.remove(&id);
    }

    // ----- text ----------------------------------------------------------

    fn paragraph(
        &mut self,
        font: i32,
        scale: f32,
        text: &str,
        color: [u8; 3],
    ) -> Option<&Paragraph> {
        let entry = self.fonts.get(&font)?;
        let size_px = (entry.size * scale).max(1.0);
        let key: ParaKey = (font, size_px.to_bits(), color, text.to_owned());
        self.tick += 1;
        if let Some(slot) = self.paragraphs.get_mut(&key) {
            slot.1 = self.tick;
            self.stats.hits += 1;
        } else {
            self.stats.misses += 1;
            if self.paragraphs.len() >= PARAGRAPH_CACHE_LIMIT {
                // LRU: drop the least recently used half in one pass, so a
                // working set slightly larger than the cache does not thrash.
                let mut ages: Vec<u64> = self.paragraphs.values().map(|(_, used)| *used).collect();
                ages.sort_unstable();
                let cutoff = ages[ages.len() / 2];
                let before = self.paragraphs.len();
                self.paragraphs.retain(|_, (_, used)| *used > cutoff);
                self.stats.evicted += (before - self.paragraphs.len()) as u64;
            }
            let entry = self.fonts.get(&font)?;
            let mut style = TextStyle::new();
            style.set_font_size(size_px);
            style.set_font_families(&[entry.alias.as_str()]);
            style.set_color(Color::from_rgb(color[0], color[1], color[2]));
            style.set_font_style(FontStyle::new(
                Weight::from(entry.weight),
                Width::NORMAL,
                if entry.italic {
                    Slant::Italic
                } else {
                    Slant::Upright
                },
            ));
            let mut builder =
                ParagraphBuilder::new(&ParagraphStyle::new(), self.collection.clone());
            builder.push_style(&style);
            builder.add_text(text);
            builder.pop();
            let mut paragraph = builder.build();
            paragraph.layout(f32::MAX / 4.0);
            self.paragraphs.insert(key.clone(), (paragraph, self.tick));
        }
        self.paragraphs.get(&key).map(|(paragraph, _)| paragraph)
    }

    /// Shaped-text cache counters since creation.
    pub fn cache_stats(&self) -> CacheStats {
        self.stats
    }

    /// Measure `text` in logical pixels at the font's configured size.
    pub fn measure_text(&mut self, font: i32, text: &str) -> Option<TextMetrics> {
        let paragraph = self.paragraph(font, 1.0, text, [0, 0, 0])?;
        Some(TextMetrics {
            width: paragraph.max_intrinsic_width(),
            height: paragraph.height(),
            baseline: paragraph.alphabetic_baseline(),
        })
    }

    // ----- drawing -------------------------------------------------------

    /// Draw `ops` onto `canvas` (device space, no pre-applied transform).
    /// `dirty`, when given, restricts drawing to that logical rectangle.
    pub fn draw_ops(
        &mut self,
        canvas: &Canvas,
        ops: &[Op<'_>],
        scale: f64,
        background: [u8; 3],
        dirty: Option<IRect>,
    ) {
        self.draw_ops_with_offset(canvas, ops, scale, background, dirty, (0.0, 0.0));
    }

    pub fn draw_ops_with_offset(
        &mut self,
        canvas: &Canvas,
        ops: &[Op<'_>],
        scale: f64,
        background: [u8; 3],
        dirty: Option<IRect>,
        offset: (f64, f64),
    ) {
        let device = |r: IRect| -> Rect {
            Rect::new(
                (r.0 as f64 * scale).floor() as f32,
                (r.1 as f64 * scale).floor() as f32,
                ((r.0 + r.2) as f64 * scale).ceil() as f32,
                ((r.1 + r.3) as f64 * scale).ceil() as f32,
            )
        };
        let base_count = canvas.save_count();
        canvas.save();
        match dirty {
            Some(region) => {
                let rect = device(region);
                canvas.clip_rect(rect, ClipOp::Intersect, false);
                let mut paint = Paint::default();
                paint.set_anti_alias(false);
                paint.set_color(Color::from_rgb(background[0], background[1], background[2]));
                canvas.draw_rect(rect, &paint);
            }
            None => {
                canvas.clear(Color::from_rgb(background[0], background[1], background[2]));
            }
        }
        canvas.save();
        canvas.translate(((offset.0 * scale) as f32, (offset.1 * scale) as f32));
        let mut depth = 0usize;
        for op in ops {
            match op {
                Op::PushClip(rect) => {
                    canvas.save();
                    canvas.clip_rect(device(*rect), ClipOp::Intersect, false);
                    depth += 1;
                }
                Op::PopClip => {
                    if depth > 0 {
                        canvas.restore();
                        depth -= 1;
                    }
                }
                Op::FillRect(rect, color) => {
                    let mut paint = Paint::default();
                    paint.set_anti_alias(false);
                    paint.set_color(Color::from_rgb(color[0], color[1], color[2]));
                    canvas.draw_rect(device(*rect), &paint);
                }
                Op::RoundRect {
                    rect,
                    radius,
                    color,
                } => {
                    let mut paint = Paint::default();
                    paint.set_anti_alias(true);
                    paint.set_color(rgba(*color));
                    canvas.draw_rrect(rrect(device(*rect), *radius as f64 * scale), &paint);
                }
                Op::Stroke {
                    rect,
                    radius,
                    width,
                    color,
                } => {
                    let w = (*width as f64 * scale).max(1.0) as f32;
                    let mut paint = Paint::default();
                    paint.set_anti_alias(true);
                    paint.set_style(PaintStyle::Stroke);
                    paint.set_stroke_width(w);
                    paint.set_color(rgba(*color));
                    // Inset by half the stroke so the outline sits inside `rect`.
                    let inset = device(*rect).with_inset((w / 2.0, w / 2.0));
                    canvas.draw_rrect(
                        rrect(inset, (*radius as f64 * scale - w as f64 / 2.0).max(0.0)),
                        &paint,
                    );
                }
                Op::Gradient {
                    rect,
                    from,
                    to,
                    vertical,
                    radius,
                } => {
                    let r = device(*rect);
                    let end = if *vertical {
                        (r.left, r.bottom)
                    } else {
                        (r.right, r.top)
                    };
                    let colors = [Color4f::from(rgba(*from)), Color4f::from(rgba(*to))];
                    let spec = GradientSpec::new(
                        Colors::new_evenly_spaced(&colors, TileMode::Clamp, None),
                        Interpolation::default(),
                    );
                    let shader =
                        gradient_shaders::linear_gradient(((r.left, r.top), end), &spec, None);
                    let mut paint = Paint::default();
                    paint.set_anti_alias(true);
                    paint.set_shader(shader);
                    canvas.draw_rrect(rrect(r, *radius as f64 * scale), &paint);
                }
                Op::Shadow {
                    rect,
                    radius,
                    blur,
                    dx,
                    dy,
                    color,
                } => {
                    let r = device(*rect);
                    let moved = r.with_offset((
                        ((*dx as f64) * scale) as f32,
                        ((*dy as f64) * scale) as f32,
                    ));
                    let mut paint = Paint::default();
                    paint.set_anti_alias(true);
                    paint.set_color(rgba(*color));
                    paint.set_mask_filter(MaskFilter::blur(
                        BlurStyle::Normal,
                        (*blur as f64 * scale / 2.0).max(0.1) as f32,
                        true,
                    ));
                    canvas.save();
                    // Keep the shadow outside the caster: cut its own rect out.
                    canvas.clip_rrect(rrect(r, *radius as f64 * scale), ClipOp::Difference, true);
                    canvas.draw_rrect(rrect(moved, *radius as f64 * scale), &paint);
                    canvas.restore();
                }
                Op::Path {
                    x,
                    y,
                    svg,
                    color,
                    stroke_width,
                } => {
                    if let Some(path) = Path::from_svg(svg) {
                        let mut paint = Paint::default();
                        paint.set_anti_alias(true);
                        paint.set_color(rgba(*color));
                        if *stroke_width > 0.0 {
                            paint.set_style(PaintStyle::Stroke);
                            paint.set_stroke_width((*stroke_width as f64 * scale) as f32);
                        }
                        canvas.save();
                        canvas.scale((scale as f32, scale as f32));
                        canvas.translate((*x as f32, *y as f32));
                        canvas.draw_path(&path, &paint);
                        canvas.restore();
                    }
                }
                Op::BackdropBlur {
                    rect,
                    radius,
                    sigma,
                } => {
                    let r = device(*rect);
                    if let Some(filter) = image_filters::blur(
                        (
                            (*sigma as f64 * scale) as f32,
                            (*sigma as f64 * scale) as f32,
                        ),
                        TileMode::Clamp,
                        None,
                        None,
                    ) {
                        canvas.save();
                        canvas.clip_rrect(
                            rrect(r, *radius as f64 * scale),
                            ClipOp::Intersect,
                            true,
                        );
                        canvas.save_layer(&SaveLayerRec::default().bounds(&r).backdrop(&filter));
                        canvas.restore();
                        canvas.restore();
                    }
                }
                Op::Image(rect, id) => {
                    if let Some(image) = self.images.get(id) {
                        let mut paint = Paint::default();
                        paint.set_anti_alias(true);
                        canvas.draw_image_rect_with_sampling_options(
                            image,
                            None,
                            device(*rect),
                            SamplingOptions::new(FilterMode::Linear, MipmapMode::None),
                            &paint,
                        );
                    }
                }
                Op::TextTop {
                    x,
                    y,
                    text,
                    color,
                    font,
                } => {
                    if text.is_empty() {
                        continue;
                    }
                    if let Some(paragraph) = self.paragraph(*font, scale as f32, text, *color) {
                        paragraph.paint(
                            canvas,
                            (
                                (*x as f64 * scale).round() as f32,
                                (*y as f64 * scale).round() as f32,
                            ),
                        );
                    }
                }
                Op::Text {
                    x,
                    baseline,
                    text,
                    color,
                    font,
                } => {
                    if text.is_empty() {
                        continue;
                    }
                    if let Some(paragraph) = self.paragraph(*font, scale as f32, text, *color) {
                        let top = (*baseline as f64 * scale).round() as f32
                            - paragraph.alphabetic_baseline();
                        paragraph.paint(canvas, ((*x as f64 * scale).round() as f32, top));
                    }
                }
            }
        }
        while depth > 0 {
            canvas.restore();
            depth -= 1;
        }
        canvas.restore();
        canvas.restore_to_count(base_count);
    }

    // ----- CPU raster target ---------------------------------------------

    /// Render to the renderer's persistent CPU surface of `width` x `height`
    /// device pixels. The surface is retained between frames so dirty-region
    /// redraws keep untouched pixels.
    pub fn render_raster(
        &mut self,
        width: u32,
        height: u32,
        ops: &[Op<'_>],
        scale: f64,
        background: [u8; 3],
        dirty: Option<IRect>,
    ) -> Result<(), SkiaError> {
        self.render_raster_with_offset(width, height, ops, scale, background, dirty, (0.0, 0.0))
    }

    pub fn render_raster_with_offset(
        &mut self,
        width: u32,
        height: u32,
        ops: &[Op<'_>],
        scale: f64,
        background: [u8; 3],
        dirty: Option<IRect>,
        offset: (f64, f64),
    ) -> Result<(), SkiaError> {
        let size = (width as i32, height as i32);
        let mut dirty = dirty;
        if self.surface.is_none() || self.surface_size != size {
            self.surface = Some(
                skia_safe::surfaces::raster_n32_premul(size).ok_or(SkiaError::SurfaceCreation)?,
            );
            self.surface_size = size;
            dirty = None;
        }
        let mut surface = self.surface.take().ok_or(SkiaError::SurfaceCreation)?;
        self.draw_ops_with_offset(surface.canvas(), ops, scale, background, dirty, offset);
        self.surface = Some(surface);
        Ok(())
    }

    /// Copy the raster surface into `out` as `0x00RRGGBB` words (the layout
    /// softbuffer expects). `out.len()` must equal `width * height`.
    pub fn read_xrgb(&mut self, out: &mut [u32]) -> Result<(), SkiaError> {
        let (width, height) = self.surface_size;
        let surface = self.surface.as_mut().ok_or(SkiaError::SurfaceCreation)?;
        if out.len() != (width as usize) * (height as usize) {
            return Err(SkiaError::ReadPixels);
        }
        let info = ImageInfo::new(
            (width, height),
            ColorType::BGRA8888,
            AlphaType::Premul,
            None,
        );
        // SAFETY: u32 has no padding and alignment >= u8; length is len * 4.
        let bytes =
            unsafe { std::slice::from_raw_parts_mut(out.as_mut_ptr() as *mut u8, out.len() * 4) };
        if !surface.read_pixels(&info, bytes, (width as usize) * 4, (0, 0)) {
            return Err(SkiaError::ReadPixels);
        }
        for pixel in out.iter_mut() {
            *pixel &= 0x00ff_ffff;
        }
        Ok(())
    }

    /// Copy a device-pixel sub-rectangle of the raster surface into `out`
    /// (`w * h` words, row-major, `0x00RRGGBB`), e.g. to blit only a damaged
    /// region into a window DC.
    pub fn read_xrgb_rect(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        out: &mut [u32],
    ) -> Result<(), SkiaError> {
        let (sw, sh) = self.surface_size;
        if w <= 0
            || h <= 0
            || x < 0
            || y < 0
            || x + w > sw
            || y + h > sh
            || out.len() != (w as usize) * (h as usize)
        {
            return Err(SkiaError::ReadPixels);
        }
        let surface = self.surface.as_mut().ok_or(SkiaError::SurfaceCreation)?;
        let info = ImageInfo::new((w, h), ColorType::BGRA8888, AlphaType::Premul, None);
        // SAFETY: u32 slice reinterpreted as bytes, length * 4.
        let bytes =
            unsafe { std::slice::from_raw_parts_mut(out.as_mut_ptr() as *mut u8, out.len() * 4) };
        if !surface.read_pixels(&info, bytes, (w as usize) * 4, (x, y)) {
            return Err(SkiaError::ReadPixels);
        }
        for pixel in out.iter_mut() {
            *pixel &= 0x00ff_ffff;
        }
        Ok(())
    }

    /// Encode the raster surface as PNG (diagnostics, golden tests).
    pub fn encode_png(&mut self) -> Option<Vec<u8>> {
        let surface = self.surface.as_mut()?;
        let image = surface.image_snapshot();
        let data = image.encode(None, skia_safe::EncodedImageFormat::PNG, 100)?;
        Some(data.as_bytes().to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEJAVU: &[u8] = include_bytes!("../tests/fonts/DejaVuSans.ttf");
    const DEJAVU_BOLD: &[u8] = include_bytes!("../tests/fonts/DejaVuSans-Bold.ttf");

    fn render(renderer: &mut SkiaRenderer, w: u32, h: u32, ops: &[Op<'_>]) -> Vec<u32> {
        renderer
            .render_raster(w, h, ops, 1.0, [10, 20, 30], None)
            .unwrap();
        let mut out = vec![0u32; (w * h) as usize];
        renderer.read_xrgb(&mut out).unwrap();
        out
    }

    fn lit_pixels(pixels: &[u32], background: u32) -> usize {
        pixels.iter().filter(|p| **p != background).count()
    }

    #[test]
    fn fill_rect_is_exact_and_background_cleared() {
        let mut r = SkiaRenderer::new();
        let px = render(
            &mut r,
            20,
            20,
            &[Op::FillRect((5, 6, 4, 3), [200, 100, 50])],
        );
        assert_eq!(px[0], 0x000a141e);
        assert_eq!(px[6 * 20 + 5], 0x00c86432);
        assert_eq!(px[8 * 20 + 8], 0x00c86432);
        assert_eq!(px[9 * 20 + 8], 0x000a141e);
        assert_eq!(px[6 * 20 + 9], 0x000a141e);
    }

    #[test]
    fn clip_restricts_drawing_and_pop_restores() {
        let mut r = SkiaRenderer::new();
        let px = render(
            &mut r,
            20,
            10,
            &[
                Op::PushClip((0, 0, 5, 10)),
                Op::FillRect((0, 0, 20, 2), [255, 0, 0]),
                Op::PopClip,
                Op::FillRect((0, 5, 20, 2), [0, 255, 0]),
            ],
        );
        assert_eq!(px[4], 0x00ff0000);
        assert_eq!(px[5], 0x000a141e); // clipped away
        assert_eq!(px[5 * 20 + 19], 0x0000ff00); // clip popped
    }

    #[test]
    fn scale_factor_scales_rects_to_device_pixels() {
        let mut r = SkiaRenderer::new();
        r.render_raster(
            40,
            40,
            &[Op::FillRect((2, 2, 3, 3), [255, 255, 255])],
            2.0,
            [0, 0, 0],
            None,
        )
        .unwrap();
        let mut out = vec![0u32; 1600];
        r.read_xrgb(&mut out).unwrap();
        assert_eq!(out[4 * 40 + 4], 0x00ffffff);
        assert_eq!(out[9 * 40 + 9], 0x00ffffff);
        assert_eq!(out[10 * 40 + 10], 0);
        assert_eq!(out[3 * 40 + 3], 0);
    }

    #[test]
    fn dirty_region_only_redraws_inside_region() {
        let mut r = SkiaRenderer::new();
        r.render_raster(
            20,
            10,
            &[Op::FillRect((0, 0, 20, 10), [255, 0, 0])],
            1.0,
            [0, 0, 0],
            None,
        )
        .unwrap();
        r.render_raster(
            20,
            10,
            &[Op::FillRect((0, 0, 20, 10), [0, 0, 255])],
            1.0,
            [0, 0, 0],
            Some((0, 0, 10, 10)),
        )
        .unwrap();
        let mut out = vec![0u32; 200];
        r.read_xrgb(&mut out).unwrap();
        assert_eq!(out[5], 0x000000ff);
        assert_eq!(out[15], 0x00ff0000);
    }

    #[test]
    fn render_offset_moves_content_but_keeps_clip_stationary() {
        let mut r = SkiaRenderer::new();
        let ops = [
            Op::PushClip((2, 0, 2, 1)),
            Op::FillRect((0, 0, 4, 1), [255, 0, 0]),
            Op::PopClip,
        ];
        r.render_raster_with_offset(6, 1, &ops, 1.0, [0, 0, 0], Some((0, 0, 6, 1)), (2.0, 0.0))
            .unwrap();
        let mut pixels = vec![0; 6];
        r.read_xrgb(&mut pixels).unwrap();
        assert_eq!(pixels, [0, 0, 0, 0, 0x00ff0000, 0x00ff0000]);
    }

    #[test]
    fn first_dirty_render_initializes_pixels_outside_damage() {
        let mut r = SkiaRenderer::new();
        r.render_raster(
            4,
            1,
            &[Op::FillRect((0, 0, 1, 1), [255, 0, 0])],
            1.0,
            [0, 0, 255],
            Some((0, 0, 1, 1)),
        )
        .unwrap();
        let mut pixels = vec![0; 4];
        r.read_xrgb(&mut pixels).unwrap();
        assert_eq!(pixels, [0x00ff0000, 0x000000ff, 0x000000ff, 0x000000ff]);
    }

    #[test]
    fn text_renders_antialiased_pixels() {
        let mut r = SkiaRenderer::new();
        r.register_font(1, DEJAVU, 0, 16.0, 400, false).unwrap();
        let px = render(
            &mut r,
            120,
            30,
            &[Op::Text {
                x: 4,
                baseline: 20,
                text: "Hello",
                color: [255, 255, 255],
                font: 1,
            }],
        );
        let lit = lit_pixels(&px, 0x000a141e);
        assert!(lit > 60, "text should light pixels, got {lit}");
        // Anti-aliasing: some pixels must be partial blends.
        assert!(px.iter().any(|p| {
            let g = (p >> 8) & 0xff;
            g > 0x20 && g < 0xf0
        }));
    }

    #[test]
    fn measurement_scales_with_text_and_style() {
        let mut r = SkiaRenderer::new();
        r.register_font(1, DEJAVU, 0, 16.0, 400, false).unwrap();
        r.register_font(2, DEJAVU_BOLD, 0, 16.0, 700, false)
            .unwrap();
        r.register_font(3, DEJAVU, 0, 32.0, 400, false).unwrap();
        let short = r.measure_text(1, "ab").unwrap();
        let long = r.measure_text(1, "abcdef").unwrap();
        let big = r.measure_text(3, "ab").unwrap();
        let bold = r.measure_text(2, "abcdef").unwrap();
        assert!(long.width > short.width * 2.0);
        assert!(big.width > short.width * 1.8);
        assert!(big.height > short.height * 1.8);
        assert!(bold.width > long.width, "bold face is wider");
        assert!(r.measure_text(99, "x").is_none());
    }

    #[test]
    fn arabic_text_is_shaped_not_naively_concatenated() {
        let mut r = SkiaRenderer::new();
        r.register_font(1, DEJAVU, 0, 24.0, 400, false).unwrap();
        // Connected Arabic letters: shaped width must differ from the sum of
        // isolated-letter widths because joining forms are substituted.
        let word = "بسم";
        let whole = r.measure_text(1, word).unwrap().width;
        let sum: f32 = word
            .chars()
            .map(|c| r.measure_text(1, &c.to_string()).unwrap().width)
            .sum();
        assert!(whole > 0.0);
        assert!((whole - sum).abs() > 0.5, "whole={whole} sum={sum}");
        let px = render(
            &mut r,
            100,
            40,
            &[Op::Text {
                x: 4,
                baseline: 28,
                text: word,
                color: [255, 255, 255],
                font: 1,
            }],
        );
        assert!(lit_pixels(&px, 0x000a141e) > 50);
    }

    #[test]
    fn latin_ligature_free_font_still_measures_empty_string_zero() {
        let mut r = SkiaRenderer::new();
        r.register_font(1, DEJAVU, 0, 16.0, 400, false).unwrap();
        assert_eq!(r.measure_text(1, "").unwrap().width, 0.0);
    }

    #[test]
    fn image_draws_scaled_with_alpha() {
        let mut r = SkiaRenderer::new();
        // 2x2: red, green / blue, half-transparent white
        let rgba = [
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 128,
        ];
        assert!(r.register_image_rgba(7, 2, 2, &rgba));
        let px = render(&mut r, 40, 40, &[Op::Image((0, 0, 40, 40), 7)]);
        assert_eq!(px[2 * 40 + 2] >> 16 & 0xff, 255); // red quadrant
        assert!(px[2 * 40 + 38] >> 8 & 0xff > 200); // green quadrant
        let white = px[38 * 40 + 38];
        let (rr, gg) = ((white >> 16) & 0xff, (white >> 8) & 0xff);
        assert!(
            rr > 100 && rr < 200 && gg > 100 && gg < 200,
            "blended: {white:06x}"
        );
        r.unregister_image(7);
        let px = render(&mut r, 40, 40, &[Op::Image((0, 0, 40, 40), 7)]);
        assert_eq!(px[0], 0x000a141e);
        assert!(!r.register_image_rgba(8, 0, 2, &[]));
    }

    #[test]
    fn bad_font_data_is_rejected() {
        let mut r = SkiaRenderer::new();
        assert!(r
            .register_font(1, b"not a font", 0, 12.0, 400, false)
            .is_err());
        assert!(!r.has_font(1));
    }

    #[test]
    fn png_encoding_produces_png_signature() {
        let mut r = SkiaRenderer::new();
        render(&mut r, 8, 8, &[]);
        let png = r.encode_png().unwrap();
        assert_eq!(&png[1..4], b"PNG");
    }

    fn px_at(px: &[u32], w: u32, x: u32, y: u32) -> u32 {
        px[(y * w + x) as usize]
    }

    #[test]
    fn round_rect_rounds_corners_and_blends_alpha() {
        let mut r = SkiaRenderer::new();
        let px = render(
            &mut r,
            60,
            60,
            &[Op::RoundRect {
                rect: (10, 10, 40, 40),
                radius: 12.0,
                color: [255, 255, 255, 255],
            }],
        );
        assert_eq!(px_at(&px, 60, 30, 30), 0x00ffffff);
        assert_eq!(
            px_at(&px, 60, 10, 10),
            0x000a141e,
            "sharp corner pixel stays background"
        );
        assert!(
            px_at(&px, 60, 30, 10) != 0x000a141e,
            "edge midpoint is filled"
        );
        let half = render(
            &mut r,
            20,
            20,
            &[Op::RoundRect {
                rect: (0, 0, 20, 20),
                radius: 0.0,
                color: [255, 255, 255, 128],
            }],
        );
        let g = (half[210] >> 8) & 0xff;
        assert!(
            (120..=145).contains(&g),
            "alpha blend over background, got {g}"
        );
    }

    #[test]
    fn stroke_draws_outline_only() {
        let mut r = SkiaRenderer::new();
        let px = render(
            &mut r,
            50,
            50,
            &[Op::Stroke {
                rect: (5, 5, 40, 40),
                radius: 0.0,
                width: 2.0,
                color: [255, 0, 0, 255],
            }],
        );
        assert_eq!(px_at(&px, 50, 25, 5) >> 16 & 0xff, 255, "top edge");
        assert_eq!(px_at(&px, 50, 25, 25), 0x000a141e, "interior untouched");
        assert_eq!(
            px_at(&px, 50, 25, 2),
            0x000a141e,
            "nothing outside the rect"
        );
    }

    #[test]
    fn gradients_interpolate_in_both_directions() {
        let mut r = SkiaRenderer::new();
        let v = render(
            &mut r,
            20,
            100,
            &[Op::Gradient {
                rect: (0, 0, 20, 100),
                from: [0, 0, 0, 255],
                to: [255, 255, 255, 255],
                vertical: true,
                radius: 0.0,
            }],
        );
        let (top, mid, bottom) = (
            px_at(&v, 20, 10, 2) & 0xff,
            px_at(&v, 20, 10, 50) & 0xff,
            px_at(&v, 20, 10, 97) & 0xff,
        );
        assert!(
            top < 20 && (110..=145).contains(&mid) && bottom > 235,
            "{top} {mid} {bottom}"
        );
        let h = render(
            &mut r,
            100,
            20,
            &[Op::Gradient {
                rect: (0, 0, 100, 20),
                from: [255, 0, 0, 255],
                to: [0, 0, 255, 255],
                vertical: false,
                radius: 0.0,
            }],
        );
        assert!(px_at(&h, 100, 2, 10) >> 16 & 0xff > 220);
        assert!(px_at(&h, 100, 97, 10) & 0xff > 220);
        let (left_red, right_red) = (
            px_at(&h, 100, 2, 10) >> 16 & 0xff,
            px_at(&h, 100, 97, 10) >> 16 & 0xff,
        );
        assert!(left_red > right_red);
    }

    #[test]
    fn shadow_darkens_outside_but_not_under_the_caster() {
        let mut r = SkiaRenderer::new();
        r.render_raster(
            100,
            100,
            &[
                Op::FillRect((0, 0, 100, 100), [200, 200, 200]),
                Op::Shadow {
                    rect: (30, 30, 40, 40),
                    radius: 4.0,
                    blur: 12.0,
                    dx: 0.0,
                    dy: 6.0,
                    color: [0, 0, 0, 180],
                },
            ],
            1.0,
            [200, 200, 200],
            None,
        )
        .unwrap();
        let mut px = vec![0u32; 10000];
        r.read_xrgb(&mut px).unwrap();
        let below = px_at(&px, 100, 50, 76) & 0xff;
        assert!(below < 190, "shadow visible below the box, got {below}");
        assert_eq!(
            px_at(&px, 100, 50, 50) & 0xff,
            200,
            "caster interior untouched"
        );
        assert_eq!(px_at(&px, 100, 2, 2) & 0xff, 200, "far corner untouched");
        assert!(
            px_at(&px, 100, 50, 76) & 0xff < px_at(&px, 100, 50, 92) & 0xff,
            "fades with distance"
        );
    }

    #[test]
    fn svg_path_fills_and_strokes_and_ignores_garbage() {
        let mut r = SkiaRenderer::new();
        let tri = "M10 10 L50 10 L30 50 Z";
        let px = render(
            &mut r,
            60,
            60,
            &[Op::Path {
                x: 0,
                y: 0,
                svg: tri,
                color: [0, 255, 0, 255],
                stroke_width: 0.0,
            }],
        );
        assert_eq!(px_at(&px, 60, 30, 20), 0x0000ff00);
        assert_eq!(px_at(&px, 60, 5, 55), 0x000a141e);
        let outline = render(
            &mut r,
            60,
            60,
            &[Op::Path {
                x: 0,
                y: 0,
                svg: tri,
                color: [0, 255, 0, 255],
                stroke_width: 2.0,
            }],
        );
        assert_eq!(
            px_at(&outline, 60, 30, 20),
            0x000a141e,
            "stroked, not filled"
        );
        let bad = render(
            &mut r,
            60,
            60,
            &[Op::Path {
                x: 0,
                y: 0,
                svg: "not a path!!",
                color: [255, 0, 0, 255],
                stroke_width: 0.0,
            }],
        );
        assert_eq!(lit_pixels(&bad, 0x000a141e), 0);
    }

    #[test]
    fn backdrop_blur_softens_content_beneath() {
        let mut r = SkiaRenderer::new();
        let ops_sharp = [Op::FillRect((0, 0, 50, 100), [255, 255, 255])];
        let sharp = render(&mut r, 100, 100, &ops_sharp);
        assert_eq!(px_at(&sharp, 100, 49, 50) & 0xff, 255);
        assert_eq!(px_at(&sharp, 100, 50, 50) & 0xff, 30);
        let blurred = render(
            &mut r,
            100,
            100,
            &[
                Op::FillRect((0, 0, 50, 100), [255, 255, 255]),
                Op::BackdropBlur {
                    rect: (20, 20, 60, 60),
                    radius: 0.0,
                    sigma: 6.0,
                },
            ],
        );
        let edge = px_at(&blurred, 100, 50, 50) & 0xff;
        assert!(edge > 60 && edge < 230, "edge softened, got {edge}");
        assert_eq!(
            px_at(&blurred, 100, 5, 5) & 0xff,
            255,
            "outside rect unchanged"
        );
    }

    #[test]
    fn paragraph_cache_hits_when_repeated_and_evicts_lru_beyond_limit() {
        let mut r = SkiaRenderer::new();
        r.register_font(1, DEJAVU, 0, 12.0, 400, false).unwrap();
        let ops = [Op::Text {
            x: 1,
            baseline: 12,
            text: "cached",
            color: [255, 255, 255],
            font: 1,
        }];
        render(&mut r, 60, 20, &ops);
        render(&mut r, 60, 20, &ops);
        let s = r.cache_stats();
        assert_eq!((s.misses, s.hits), (1, 1));
        // Overflow the cache with distinct strings while keeping one hot.
        for i in 0..(PARAGRAPH_CACHE_LIMIT + 200) {
            let text = format!("line {i}");
            r.measure_text(1, &text);
            r.measure_text(1, "hot");
        }
        let s = r.cache_stats();
        assert!(s.evicted > 0, "LRU eviction happened");
        assert!(
            s.hits >= (PARAGRAPH_CACHE_LIMIT + 199) as u64,
            "hot entry survives eviction: {s:?}"
        );
    }

    #[test]
    fn text_top_anchors_at_box_top_not_baseline() {
        let mut r = SkiaRenderer::new();
        r.register_font(1, DEJAVU, 0, 16.0, 400, false).unwrap();
        let top = render(
            &mut r,
            80,
            60,
            &[Op::TextTop {
                x: 4,
                y: 10,
                text: "Hxg",
                color: [255, 255, 255],
                font: 1,
            }],
        );
        let first_row = (0..60)
            .find(|y| (0..80).any(|x| px_at(&top, 80, x, *y) != 0x000a141e))
            .unwrap();
        assert!(
            (10..=16).contains(&first_row),
            "ink starts near the box top, got row {first_row}"
        );
        let m = r.measure_text(1, "Hxg").unwrap();
        let base = render(
            &mut r,
            80,
            60,
            &[Op::Text {
                x: 4,
                baseline: 10 + m.baseline.round() as i64,
                text: "Hxg",
                color: [255, 255, 255],
                font: 1,
            }],
        );
        assert_eq!(top, base, "TextTop(y) == Text(baseline = y + ascent)");
    }

    #[test]
    fn system_fonts_resolve_by_family_or_fail_cleanly() {
        let mut r = SkiaRenderer::new();
        assert!(r
            .register_system_font(1, "No Such Family 7f3a9", 14.0, 400, false)
            .is_err());
        assert!(!r.has_font(1));
        if r.register_system_font(2, "DejaVu Sans", 14.0, 400, false)
            .is_err()
        {
            eprintln!("skipping: no DejaVu Sans installed on this machine");
            return;
        }
        let px = render(
            &mut r,
            100,
            30,
            &[Op::Text {
                x: 4,
                baseline: 20,
                text: "System font",
                color: [255, 255, 255],
                font: 2,
            }],
        );
        assert!(lit_pixels(&px, 0x000a141e) > 60);
    }

    #[test]
    fn encoded_images_decode_and_draw() {
        let mut r = SkiaRenderer::new();
        let png = include_bytes!("../tests/golden/images.png");
        assert_eq!(r.register_image_encoded(5, png), Some((180, 90)));
        assert!(r
            .register_image_encoded(6, b"definitely not an image")
            .is_none());
        let px = render(&mut r, 180, 90, &[Op::Image((0, 0, 180, 90), 5)]);
        assert!(lit_pixels(&px, 0x000a141e) > 1000);
    }

    #[test]
    fn rect_readback_matches_full_readback() {
        let mut r = SkiaRenderer::new();
        let full = render(
            &mut r,
            40,
            30,
            &[
                Op::FillRect((5, 5, 10, 10), [255, 0, 0]),
                Op::FillRect((20, 12, 8, 8), [0, 255, 0]),
            ],
        );
        let mut sub = vec![0u32; 12 * 10];
        r.read_xrgb_rect(18, 10, 12, 10, &mut sub).unwrap();
        for y in 0..10u32 {
            for x in 0..12u32 {
                assert_eq!(
                    sub[(y * 12 + x) as usize],
                    full[((y + 10) * 40 + x + 18) as usize]
                );
            }
        }
        assert!(
            r.read_xrgb_rect(35, 0, 10, 5, &mut vec![0; 50]).is_err(),
            "out of bounds rejected"
        );
        assert!(
            r.read_xrgb_rect(0, 0, 4, 4, &mut vec![0; 3]).is_err(),
            "wrong buffer size rejected"
        );
    }
}
