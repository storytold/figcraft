//! Colour emoji in the UI (#649): a layer name or comment with emoji loads the system's colour
//! emoji face, which then draws ahead of egui's monochrome emoji.

use egui::{FontId, ImageData, RawInput};

use crate::cjk::{EMOJI, scripts};

/// Emoji in a name ask for the emoji face; plain text and the arrows names often hold do not.
#[test]
fn emoji_in_names_ask_for_the_emoji_face() {
    for name in ["🎯 Goal", "Done ✅", "Flag 🇫🇷", "⚡️ Fast"] {
        assert_ne!(scripts(name) & EMOJI, 0, "{name}");
    }
    for name in ["Frame 1", "Back → next", "Größe", "日本"] {
        assert_eq!(scripts(name) & EMOJI, 0, "{name}");
    }
}

/// Whether some pixel of the font atlas uploads `ctx` made this frame is neither grey nor white:
/// monochrome glyphs are uploaded as white coverage, colour glyphs with their colours.
fn atlas_has_colour(ctx: &egui::Context, text: &str) -> bool {
    let mut out = ctx.run_ui(RawInput::default(), |ui| {
        ui.label(egui::RichText::new(text).font(FontId::proportional(24.0)));
    });
    let colour = out.textures_delta.set.values().flatten().any(|delta| match &delta.image {
        ImageData::Color(img) => img.pixels.iter().any(|p| p.r() != p.g() || p.g() != p.b()),
    });
    out.textures_delta.clear();
    colour
}

/// With the emoji bit, an emoji draws from the system's colour face rather than the monochrome
/// one. A machine with no colour emoji face skips the check (CI has few fonts).
#[test]
fn the_emoji_face_draws_emoji_in_colour() {
    figcraft_text::scan_system_fonts();
    if figcraft_text::face_with_char('\u{1F600}', &figcraft_text::EMOJI_FAMILIES).is_none() {
        eprintln!("no colour emoji face on this system; skipping");
        return;
    }
    let ctx = egui::Context::default();
    crate::theme::install_fonts(&ctx, true, 0);
    assert!(!atlas_has_colour(&ctx, "😀🎯"), "without the bit, emoji stay monochrome");
    crate::theme::install_fonts(&ctx, true, EMOJI);
    ctx.run_ui(RawInput::default(), |_| {}).textures_delta.clear();
    assert!(atlas_has_colour(&ctx, "😀🎯"), "the colour face draws them");
}
