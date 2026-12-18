//! Text shaping and measurement support.
//!
//! The `skia` feature uses Skia's paragraph engine for shaping and metrics.
//! The default implementation provides estimates only.

#[cfg(feature = "skia")]
use skia_safe::{
    textlayout::{FontCollection, ParagraphBuilder, ParagraphStyle, TextStyle},
    FontMgr,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextMetrics {
    pub width: i64,
    pub height: i64,
    pub glyph_count: i64,
}

#[cfg(feature = "skia")]
pub fn analyze(text: &str) -> TextMetrics {
    skia_safe::icu::init();
    let mut fonts = FontCollection::new();
    fonts.set_default_font_manager(FontMgr::new(), None);
    let mut text_style = TextStyle::new();
    text_style.set_font_size(14.0);
    let mut paragraph_style = ParagraphStyle::new();
    paragraph_style.set_text_style(&text_style);
    let mut builder = ParagraphBuilder::new(&paragraph_style, fonts);
    builder.push_style(&text_style).add_text(text);
    let mut paragraph = builder.build();
    paragraph.layout(1_000_000.0);

    let mut glyph_count = 0i64;
    paragraph.extended_visit(|_, run| {
        if let Some(run) = run {
            glyph_count =
                glyph_count.saturating_add(i64::try_from(run.count()).unwrap_or(i64::MAX));
        }
    });
    TextMetrics {
        width: paragraph.max_intrinsic_width().ceil().max(0.0) as i64,
        height: paragraph.height().ceil().max(0.0) as i64,
        glyph_count,
    }
}

#[cfg(not(feature = "skia"))]
pub fn analyze(text: &str) -> TextMetrics {
    let grapheme_count = text
        .chars()
        .scan(false, |pending, c| {
            let is_space = c.is_whitespace();
            if is_space {
                *pending = true;
            } else if *pending {
                *pending = false;
            }
            Some(c)
        })
        .count();
    TextMetrics {
        width: text
            .chars()
            .map(|c| if c.is_ascii() { 10 } else { 16 })
            .sum::<i64>(),
        height: 16,
        glyph_count: grapheme_count as i64,
    }
}

#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_text_measure_width(text: *const u8, font_id: i32) -> i64 {
    let _ = font_id;
    let text = unsafe { crate::read_str(text) };
    analyze(text).width
}

#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_text_measure_height(text: *const u8, font_id: i32) -> i64 {
    let _ = font_id;
    let text = unsafe { crate::read_str(text) };
    analyze(text).height
}

#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_text_glyph_count(text: *const u8, font_id: i32) -> i64 {
    let _ = font_id;
    let text = unsafe { crate::read_str(text) };
    analyze(text).glyph_count
}

#[no_mangle]
pub extern "C" fn noctivue_gui_text_shaping_status() -> i32 {
    #[cfg(feature = "skia")]
    {
        1
    }
    #[cfg(not(feature = "skia"))]
    {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unicode_text_has_metrics() {
        let metrics = analyze("مرحبا");
        assert!(metrics.width > 0);
        assert!(metrics.height > 0);
        assert!(metrics.glyph_count > 0);
    }

    #[cfg(feature = "skia")]
    #[test]
    fn skia_paragraph_layout_accounts_for_multiple_lines() {
        let single_line = analyze("Noctivue");
        let two_lines = analyze("Noctivue\nNoctivue");

        assert!(single_line.width > 0);
        assert!(single_line.height > 0);
        assert!(two_lines.height > single_line.height);
    }

    #[test]
    fn shaping_status_reports_feature() {
        #[cfg(feature = "skia")]
        assert_eq!(noctivue_gui_text_shaping_status(), 1);
        #[cfg(not(feature = "skia"))]
        assert_eq!(noctivue_gui_text_shaping_status(), 0);
    }
}
