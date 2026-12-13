//! Scroll bars over the panels (#557): the handle reads against its panel in both themes (3:1, as
//! a control) without becoming a full-strength bar of the text colour.

use egui::Color32;

use crate::theme::{self, Tokens};

fn color(x: Color32) -> figcraft_color::Color {
    figcraft_color::Color::new(f32::from(x.r()) / 255.0, f32::from(x.g()) / 255.0, f32::from(x.b()) / 255.0, 1.0)
}

/// Premultiplied `src` painted over the opaque `bg`.
fn over(src: Color32, bg: Color32) -> Color32 {
    let k = 1.0 - f32::from(src.a()) / 255.0;
    let mix = |s: u8, b: u8| (f32::from(s) + f32::from(b) * k).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(mix(src.r(), bg.r()), mix(src.g(), bg.g()), mix(src.b(), bg.b()))
}

#[test]
fn scroll_handles_read_on_the_panel_without_glaring() {
    for t in [Tokens::light(), Tokens::dark()] {
        let ctx = egui::Context::default();
        theme::apply(&ctx, t);
        let style = ctx.global_style();
        let scroll = style.spacing.scroll;
        let panel = color(t.panel);
        let text = color(t.text).contrast(panel);
        for (widget, opacity) in
            [(&style.visuals.widgets.inactive, scroll.active_handle_opacity), (&style.visuals.widgets.hovered, scroll.interact_handle_opacity)]
        {
            let handle = if scroll.foreground_color { widget.fg_stroke.color } else { widget.bg_fill };
            let shown = color(over(handle.gamma_multiply(opacity), t.panel)).contrast(panel);
            assert!(shown >= 3.0, "dark {}: a handle at {opacity} shows at {shown:.2}:1 on the panel", t.dark);
            assert!(shown < text, "dark {}: a handle at {opacity} is as strong as the text ({shown:.2}:1)", t.dark);
        }
    }
}
