//! Chinese, Japanese and Korean UI text draws a pixel larger than the Latin text beside it, so
//! ideographs don't read faint at the UI's 11 px (#936); the Latin text keeps its size.

use egui::{Color32, FontId, RawInput};

use crate::cjk::{HAN, faces};

/// How wide `text` lays out at the 11 px body size with the fonts installed for `scripts`.
fn width(scripts: u8, text: &str) -> f32 {
    let ctx = egui::Context::default();
    crate::theme::install_fonts(&ctx, true, scripts);
    ctx.run_ui(RawInput::default(), |_| {}).textures_delta.clear();
    ctx.fonts_mut(|f| f.layout_no_wrap(text.into(), FontId::proportional(11.0), Color32::BLACK).size().x)
}

/// A machine with no Chinese face skips the check (CI has few fonts).
#[test]
fn ideographs_draw_larger_than_the_text_size_and_latin_does_not_change() {
    figcraft_text::scan_system_fonts();
    if faces(HAN, "zh-Hans", &|_| false).is_empty() {
        eprintln!("no Chinese face on this system; skipping");
        return;
    }
    // Ideographs advance one em each, so four take four times the text size, unscaled.
    assert!(width(HAN, "设计原型") > 4.0 * 11.0, "Han text draws larger than the 11 px it is set in");
    assert_eq!(width(HAN, "Frame 1"), width(0, "Frame 1"), "Latin text keeps its size");
}
