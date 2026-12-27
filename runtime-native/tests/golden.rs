//! Golden-image tests for the Skia backend.
//!
//! Each scene is rendered headless and compared with `tests/golden/<name>.png`.
//! Regenerate after an intentional change with `UPDATE_GOLDEN=1 cargo test
//! --features skia --test golden`. On mismatch the actual output is written to
//! `target/golden-actual/<name>.png` for inspection (CI uploads that folder).
#![cfg(feature = "skia")]

use runtime_native::skia_backend::{Op, SkiaRenderer};
use skia_safe::{AlphaType, ColorType, Data, Image, ImageInfo};
use std::path::{Path, PathBuf};

const DEJAVU: &[u8] = include_bytes!("fonts/DejaVuSans.ttf");
const DEJAVU_BOLD: &[u8] = include_bytes!("fonts/DejaVuSans-Bold.ttf");

/// Per-channel tolerance and the share of pixels allowed to exceed it.
const CHANNEL_TOLERANCE: i32 = 6;
const MAX_BAD_PIXEL_RATIO: f64 = 0.002;

fn renderer() -> SkiaRenderer {
    let mut r = SkiaRenderer::new();
    r.register_font(1, DEJAVU, 0, 14.0, 400, false).unwrap();
    r.register_font(2, DEJAVU_BOLD, 0, 20.0, 700, false)
        .unwrap();
    r.register_font(3, DEJAVU, 0, 14.0, 400, true).unwrap();
    r
}

fn golden_dir() -> PathBuf {
    let platform = if cfg!(windows) { "windows" } else { "" };
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(platform)
}

fn decode(bytes: &[u8]) -> (i32, i32, Vec<u8>) {
    let image = Image::from_encoded(Data::new_copy(bytes)).expect("decodable PNG");
    let (w, h) = (image.width(), image.height());
    let info = ImageInfo::new((w, h), ColorType::RGBA8888, AlphaType::Unpremul, None);
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    assert!(image.read_pixels(
        &info,
        &mut pixels,
        (w * 4) as usize,
        (0, 0),
        skia_safe::image::CachingHint::Allow
    ));
    (w, h, pixels)
}

fn check(name: &str, r: &mut SkiaRenderer) {
    let actual_png = r.encode_png().expect("png");
    let path = golden_dir().join(format!("{name}.png"));
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(golden_dir()).unwrap();
        std::fs::write(&path, &actual_png).unwrap();
        return;
    }
    let expected_png = std::fs::read(&path).unwrap_or_else(|_| {
        panic!("missing golden {path:?}; run with UPDATE_GOLDEN=1 to create it")
    });
    let (aw, ah, actual) = decode(&actual_png);
    let (ew, eh, expected) = decode(&expected_png);
    let fail = |why: String| -> ! {
        let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/golden-actual");
        let _ = std::fs::create_dir_all(&out);
        let _ = std::fs::write(out.join(format!("{name}.png")), &actual_png);
        panic!("golden `{name}`: {why} (actual written to target/golden-actual/{name}.png)");
    };
    if (aw, ah) != (ew, eh) {
        fail(format!("size {aw}x{ah} != golden {ew}x{eh}"));
    }
    let bad = actual
        .chunks(4)
        .zip(expected.chunks(4))
        .filter(|(a, e)| {
            a.iter()
                .zip(e.iter())
                .any(|(x, y)| (i32::from(*x) - i32::from(*y)).abs() > CHANNEL_TOLERANCE)
        })
        .count();
    let ratio = bad as f64 / f64::from(aw * ah);
    if ratio > MAX_BAD_PIXEL_RATIO {
        fail(format!(
            "{bad} pixels ({:.3}%) differ beyond tolerance",
            ratio * 100.0
        ));
    }
}

#[test]
fn golden_controls() {
    let mut r = renderer();
    let ops = [
        Op::FillRect((0, 0, 240, 36), [40, 110, 220]),
        Op::Text {
            x: 10,
            baseline: 25,
            text: "Controls",
            color: [255, 255, 255],
            font: 2,
        },
        Op::FillRect((10, 48, 220, 30), [48, 52, 60]),
        Op::FillRect((10, 48, 220, 1), [100, 110, 125]),
        Op::Text {
            x: 16,
            baseline: 68,
            text: "text input value",
            color: [235, 238, 242],
            font: 1,
        },
        Op::FillRect((140, 56, 1, 14), [235, 238, 242]),
        Op::PushClip((10, 90, 90, 24)),
        Op::FillRect((0, 90, 400, 24), [60, 90, 60]),
        Op::Text {
            x: 14,
            baseline: 107,
            text: "clipped clipped clipped",
            color: [255, 255, 255],
            font: 1,
        },
        Op::PopClip,
    ];
    r.render_raster(240, 130, &ops, 1.0, [24, 26, 30], None)
        .unwrap();
    check("controls", &mut r);
}

#[test]
fn golden_shaping() {
    let mut r = renderer();
    let ops = [
        Op::Text {
            x: 8,
            baseline: 22,
            text: "Ligatures: fi ffl office",
            color: [235, 238, 242],
            font: 1,
        },
        Op::Text {
            x: 8,
            baseline: 48,
            text: "العربية: بسم الله الرحمن الرحيم",
            color: [120, 220, 160],
            font: 1,
        },
        Op::Text {
            x: 8,
            baseline: 74,
            text: "Mixed: abc عربى 123",
            color: [235, 238, 242],
            font: 1,
        },
        Op::Text {
            x: 8,
            baseline: 100,
            text: "Ελληνικά, Кириллица",
            color: [230, 200, 120],
            font: 1,
        },
        Op::Text {
            x: 8,
            baseline: 126,
            text: "Synthetic italic style",
            color: [200, 160, 240],
            font: 3,
        },
    ];
    r.render_raster(300, 140, &ops, 1.0, [24, 26, 30], None)
        .unwrap();
    check("shaping", &mut r);
}

#[test]
fn golden_rich_shapes() {
    let mut r = renderer();
    let ops = [
        Op::FillRect((0, 0, 260, 180), [226, 229, 236]),
        Op::Shadow {
            rect: (20, 20, 90, 60),
            radius: 10.0,
            blur: 14.0,
            dx: 0.0,
            dy: 6.0,
            color: [0, 0, 0, 90],
        },
        Op::RoundRect {
            rect: (20, 20, 90, 60),
            radius: 10.0,
            color: [255, 255, 255, 255],
        },
        Op::Stroke {
            rect: (20, 20, 90, 60),
            radius: 10.0,
            width: 2.0,
            color: [40, 110, 220, 255],
        },
        Op::Gradient {
            rect: (130, 20, 110, 60),
            from: [255, 94, 98, 255],
            to: [255, 195, 113, 255],
            vertical: false,
            radius: 12.0,
        },
        Op::Path {
            x: 0,
            y: 0,
            svg: "M30 150 L60 100 L90 150 Z",
            color: [34, 139, 94, 255],
            stroke_width: 0.0,
        },
        Op::Path {
            x: 0,
            y: 0,
            svg: "M110 150 C 130 90, 170 90, 190 150",
            color: [40, 40, 60, 255],
            stroke_width: 3.0,
        },
        Op::BackdropBlur {
            rect: (200, 100, 50, 70),
            radius: 8.0,
            sigma: 3.0,
        },
        Op::Stroke {
            rect: (200, 100, 50, 70),
            radius: 8.0,
            width: 1.0,
            color: [255, 255, 255, 200],
        },
    ];
    r.render_raster(260, 180, &ops, 1.0, [226, 229, 236], None)
        .unwrap();
    check("rich_shapes", &mut r);
}

#[test]
fn golden_hidpi_fractional_scale() {
    let mut r = renderer();
    let ops = [
        Op::FillRect((4, 4, 100, 30), [48, 52, 60]),
        Op::Text {
            x: 10,
            baseline: 24,
            text: "1.5x scale",
            color: [235, 238, 242],
            font: 1,
        },
        Op::RoundRect {
            rect: (4, 44, 60, 24),
            radius: 6.0,
            color: [40, 110, 220, 255],
        },
        Op::Stroke {
            rect: (70, 44, 60, 24),
            radius: 6.0,
            width: 1.0,
            color: [235, 238, 242, 255],
        },
    ];
    r.render_raster(210, 120, &ops, 1.5, [24, 26, 30], None)
        .unwrap();
    check("hidpi_1_5x", &mut r);
}

#[test]
fn golden_images_with_alpha() {
    let mut r = renderer();
    let rgba: Vec<u8> = (0..16 * 16)
        .flat_map(|i| {
            let (x, y) = (i % 16, i / 16);
            [
                (x * 16) as u8,
                (y * 16) as u8,
                160,
                if (x / 4 + y / 4) % 2 == 0 { 255 } else { 110 },
            ]
        })
        .collect();
    assert!(r.register_image_rgba(1, 16, 16, &rgba));
    let ops = [
        Op::Image((8, 8, 64, 64), 1),
        Op::PushClip((100, 8, 40, 40)),
        Op::Image((90, 0, 80, 80), 1),
        Op::PopClip,
    ];
    r.render_raster(180, 90, &ops, 1.0, [24, 26, 30], None)
        .unwrap();
    check("images", &mut r);
}
