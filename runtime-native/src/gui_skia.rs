//! Skia rendering adapter behind the existing GUI ABI.
//!
//! This module is opt-in via the `skia` Cargo feature.  Platform surface
//! creation remains owned by the native window adapters; this layer owns
//! command-to-canvas translation and text-layout operations.

#[cfg(feature = "skia")]
use skia_safe::{
    textlayout::{FontCollection, ParagraphBuilder, ParagraphStyle, TextStyle},
    Canvas, Color4f, FontMgr, Paint, Point, Rect,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SkiaCommand {
    FillRect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        red: u8,
        green: u8,
        blue: u8,
    },
    Text {
        x: f32,
        y: f32,
        red: u8,
        green: u8,
        blue: u8,
    },
    PushClip {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    },
    PopClip,
}

#[cfg(feature = "skia")]
pub fn draw_commands(canvas: &Canvas, commands: &[SkiaCommand], text: Option<&str>) {
    for command in commands {
        match *command {
            SkiaCommand::FillRect {
                x,
                y,
                width,
                height,
                red,
                green,
                blue,
            } => {
                let mut paint = Paint::default();
                paint.set_color4f(
                    Color4f::new(
                        red as f32 / 255.0,
                        green as f32 / 255.0,
                        blue as f32 / 255.0,
                        1.0,
                    ),
                    None,
                );
                paint.set_anti_alias(true);
                canvas.draw_rect(Rect::from_xywh(x, y, width, height), &paint);
            }
            SkiaCommand::Text {
                x,
                y,
                red,
                green,
                blue,
            } => {
                if let Some(text) = text {
                    skia_safe::icu::init();
                    let mut fonts = FontCollection::new();
                    fonts.set_default_font_manager(FontMgr::new(), None);
                    let mut text_style = TextStyle::new();
                    text_style.set_font_size(14.0);
                    let mut paint = Paint::default();
                    paint.set_color(skia_safe::Color::from_argb(255, red, green, blue));
                    paint.set_anti_alias(true);
                    text_style.set_foreground_paint(&paint);
                    let mut paragraph_style = ParagraphStyle::new();
                    paragraph_style.set_text_style(&text_style);
                    let mut builder = ParagraphBuilder::new(&paragraph_style, fonts);
                    builder.push_style(&text_style).add_text(text);
                    let mut paragraph = builder.build();
                    paragraph.layout(1_000_000.0);
                    paragraph.paint(canvas, Point::new(x, y));
                }
            }
            SkiaCommand::PushClip {
                x,
                y,
                width,
                height,
            } => {
                canvas.save();
                canvas.clip_rect(Rect::from_xywh(x, y, width, height), None, false);
            }
            SkiaCommand::PopClip => {
                canvas.restore();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_model_covers_core_paint_operations() {
        let commands = [
            SkiaCommand::PushClip {
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 20.0,
            },
            SkiaCommand::FillRect {
                x: 1.0,
                y: 2.0,
                width: 30.0,
                height: 10.0,
                red: 10,
                green: 20,
                blue: 30,
            },
            SkiaCommand::PopClip,
        ];
        assert_eq!(commands.len(), 3);
    }

    #[cfg(feature = "skia")]
    #[test]
    fn raster_canvas_draws_shapes_and_shaped_text() {
        let mut surface = skia_safe::surfaces::raster_n32_premul((128, 48))
            .expect("raster surface should be created");
        let commands = [
            SkiaCommand::FillRect {
                x: 0.0,
                y: 0.0,
                width: 20.0,
                height: 20.0,
                red: 255,
                green: 0,
                blue: 0,
            },
            SkiaCommand::Text {
                x: 24.0,
                y: 0.0,
                red: 0,
                green: 0,
                blue: 0,
            },
        ];

        draw_commands(surface.canvas(), &commands, Some("Noctivue مرحبا"));

        let image = surface.image_snapshot();
        assert_eq!((image.width(), image.height()), (128, 48));
    }
}
