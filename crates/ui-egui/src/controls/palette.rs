//! Share FigCraft’s active colour tokens with the Craft widgets.
use crate::theme::Tokens;
use craft_theme::{ColorToken as C, Pins, Rgba, ThemeId};
use craft_ui::runtime::env::RootEnv;
use std::sync::Arc;

/// Cache per application context. Rebuilding the sizes allocation every frame
/// invalidates the runtime's theme cache even while the preferences are unchanged.
pub(crate) fn environment(ctx: &egui::Context, dark: bool, accent: egui::Color32) -> RootEnv {
    let id = egui::Id::unique("figcraft.controls.palette");
    if let Some((was_dark, previous, root)) = ctx.data(|d| d.get_temp::<(bool, egui::Color32, RootEnv)>(id))
        && dark == was_dark
        && previous == accent
    {
        return root;
    }
    let (t, mode) = if dark { (Tokens::dark(), craft_theme::Mode::Dark) } else { (Tokens::light(), craft_theme::Mode::Light) };
    let t = t.with_accent(accent);
    let mut root = RootEnv::new().density(craft_theme::Size::Compact).mode(mode);
    // The surrounding inspector uses 11-point labels and 24-point fields.
    root.sizes = Arc::new(craft_theme::AppSizes::parse_or_default(
        br#"{
            "compact": {
                "size.control.md": 24,
                "size.control.sm": 18,
                "size.row.menu": 24,
                "typography.label.size": 11,
                "typography.body.size": 11,
                "typography.caption.size": 10
            }
          }"#,
    ));
    root.values.set(craft_ui::buttons::LinkLook::Plain);
    root.values.set(craft_ui::buttons::PushButtonLook::Outline);
    root.values.set(craft_ui::style::DisabledSolidLook::Neutral);
    root.values.set(craft_ui::controls::disclosure::DropdownArrow::Triangle);
    root.values.set(craft_ui::buttons::TextToggleLook::new(craft_ui::buttons::ActiveLook::Pressed).flat());
    root.values.set(craft_ui::choice::ChoiceLook::Well);
    root.values.set(craft_ui::text::NumberLook::Inline);
    root.values.set(craft_ui::text::NumberPrecision::Stepped);
    if let Some(mut theme) = craft_theme::builtins().iter().find(|theme| theme.id == ThemeId::suite_default()).cloned()
        && let Ok(id) = ThemeId::parse("figcraft.interface")
    {
        let pins: Pins = [
            (C::SurfaceControl, t.field),
            (C::SurfaceSunken, t.field),
            (C::LineDivider, t.border),
            (C::TextNormal, t.text),
            (C::TextMuted, t.text_secondary),
            (C::TextFaint, t.text_secondary),
            (C::TextOnSelected, t.text),
            (C::LineFocus, t.focus),
            (C::LineControlEdge, t.border),
            (C::AccentFill, t.accent),
            (C::AccentText, t.accent_text),
            (C::AccentSoft, t.selected_row),
            (C::AccentBorder, t.accent),
            (C::StateSelected, t.selected_row),
            (C::StatePressed, t.selected_row),
            (C::StateTextSelection, t.text_selection),
            (C::StateTextSelectionInk, t.accent_text),
        ]
        .into_iter()
        .map(|(key, color)| (key, Rgba(color.to_srgba_unmultiplied())))
        .collect();
        theme
            .shape
            .get_or_insert(craft_theme::ShapeSeed { radius: None, radius_offset: None, edge: None, knob: None, wells: None })
            .radius
            .get_or_insert_default()
            .button = Some(5.0);
        theme.id = id;
        theme.name = "FigCraft".into();
        let mode = if !dark { &mut theme.pins.light } else { &mut theme.pins.dark };
        for (key, color) in pins.colors {
            mode.refs.remove(&key);
            mode.colors.insert(key, color);
        }
        root = root.library_theme(Arc::new(theme));
    }

    ctx.data_mut(|d| d.insert_temp(id, (dark, accent, root.clone())));
    root
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_inspector_control_sizes_load() {
        let ctx = egui::Context::default();
        assert!(!super::environment(&ctx, false, crate::theme::Tokens::light().accent).sizes.is_empty());
    }
}
