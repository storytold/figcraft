//! Design tokens (UI3 light and dark) and fonts.

use std::sync::{Arc, OnceLock};

use egui::epaint::text::VariationCoords;
use egui::{Color32, Context, FontData, FontDefinitions, FontFamily, FontId, FontTweak, Stroke, TextStyle, Visuals};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tokens {
    pub dark: bool,
    /// The enhanced-contrast set (Preferences ▸ Enhanced contrast): text at least 4.5:1, controls
    /// and dividers at least 3:1, on the panels, fields and rows.
    pub contrast: bool,
    pub bg: Color32,
    pub panel: Color32,
    pub canvas: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub text: Color32,
    pub text_secondary: Color32,
    /// Dim text: disabled controls, placeholders, hints. At least 3:1 against the panels, fields
    /// and selected rows, yet dimmer than `text_secondary`.
    pub text_tertiary: Color32,
    pub icon: Color32,
    pub icon_secondary: Color32,
    pub hover: Color32,
    pub pressed: Color32,
    pub field: Color32,
    pub field_hover_border: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub accent_on: Color32,
    pub accent_text: Color32,
    pub selected_row: Color32,
    pub selected_row_child: Color32,
    /// Component, variant and instance names and icons in the panels: at least 4.5:1 (WCAG AA
    /// for text) on the panel, on a hovered row and on `component_row`. The canvas keeps
    /// [`COMPONENT`] for its outlines and labels.
    pub component: Color32,
    /// A selected component's row in the Layers panel.
    pub component_row: Color32,
    /// The rows inside a selected component: a tone of its row (`selected_row_child` is the plain
    /// selection's).
    pub component_row_child: Color32,
    pub danger: Color32,
    pub success: Color32,
    pub warning: Color32,
    pub guide: Color32,
    /// Auto layout padding grips on the canvas.
    pub padding_grip: Color32,
    /// Contrasting edge around padding grips, including their dimmed state.
    pub padding_grip_border: Color32,
    pub tab_bar: Color32,
    pub tab_active: Color32,
    pub shadow: Color32,
    pub menu: Color32,
    pub menu_text: Color32,
    pub menu_hover: Color32,
    pub menu_dim: Color32,
    /// The ring around the control with the keyboard (keyboard navigation): at least 3:1 against
    /// the panels and the canvas.
    pub focus: Color32,
}

/// FigCraft's brand green for solid surfaces.
pub const BRAND: Color32 = Color32::from_rgb(0x02, 0xDA, 0x96);
/// Contrast-safe green for thin selection outlines and white-on-green labels.
/// It reaches 4.5:1 on white and 3:1 on the dark canvas.
pub const ACCENT: Color32 = Color32::from_rgb(0x00, 0x87, 0x5F);
/// Ink on the bright green brand surface (white would not have enough contrast).
pub const ACCENT_ON: Color32 = Color32::from_rgb(0x07, 0x35, 0x2A);
/// Id of the canvas overlays' green for this frame ([`set_canvas_page`]).
const CANVAS_ACCENT: &str = "figcraft-canvas-accent";

/// Remember the page colour the canvas shows. Its overlays (outlines, handles, arrows) take
/// whichever green contrasts more with it: the bright one on a dark page, the darker on a light one.
pub fn set_canvas_page(ctx: &Context, page: Color32) {
    let pick = if c(BRAND).contrast(c(page)) > c(ACCENT).contrast(c(page)) { BRAND } else { ACCENT };
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(CANVAS_ACCENT), pick));
}

/// `x` (opaque) as a document colour, for its contrast with another.
fn c(x: Color32) -> figcraft_color::Color {
    figcraft_color::Color::new(f32::from(x.r()) / 255.0, f32::from(x.g()) / 255.0, f32::from(x.b()) / 255.0, 1.0)
}

/// The green for overlays drawn on the page ([`set_canvas_page`]); [`ACCENT`] before a page shows.
pub fn canvas_accent(ctx: &Context) -> Color32 {
    ctx.data(|d| d.get_temp(egui::Id::unique(CANVAS_ACCENT))).unwrap_or(ACCENT)
}

/// A fill under white text: the darker green stands in for the bright one.
pub fn under_white(c: Color32) -> Color32 {
    if c == BRAND { ACCENT } else { c }
}

/// An AI agent attached over MCP: its avatar and the outline of the layers it works on (none of
/// the people colours, so it never looks like someone in a live session).
pub const AGENT: Color32 = Color32::from_rgb(0xF5, 0x9E, 0x0B);

pub const COMPONENT: Color32 = Color32::from_rgb(0x97, 0x47, 0xFF);
/// Handoff status badges (white text on these, in both themes).
pub const DEV_READY: Color32 = Color32::from_rgb(0x08, 0x7D, 0x4F);
pub const DEV_CHANGED: Color32 = Color32::from_rgb(0xA7, 0x5B, 0x00);
pub const DEV_COMPLETED: Color32 = Color32::from_rgb(0x6E, 0x6E, 0x73);

impl Tokens {
    pub fn light() -> Self {
        Self {
            dark: false,
            contrast: false,
            bg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
            panel: Color32::from_rgb(0xFF, 0xFF, 0xFF),
            canvas: Color32::from_rgb(0xF5, 0xF5, 0xF5),
            border: Color32::from_rgb(0xE6, 0xE6, 0xE6),
            border_strong: Color32::from_rgb(0xD9, 0xD9, 0xD9),
            text: Color32::from_rgb(0x1E, 0x1E, 0x1E),
            // 4.7:1 on fields and hovered rows (#F5F5F5), 4.6:1 on selected rows: WCAG AA.
            text_secondary: Color32::from_rgb(0x6E, 0x6E, 0x6E),
            // Dim text: 3.2:1 on the selected component row (#F1E9FF, the tightest of the
            // rows it lands on; #8A8A8A was 2.93:1 there), still dimmer than secondary text.
            text_tertiary: Color32::from_rgb(0x84, 0x84, 0x84),
            icon: Color32::from_rgb(0x1E, 0x1E, 0x1E),
            icon_secondary: Color32::from_rgb(0x75, 0x75, 0x75),
            hover: Color32::from_rgb(0xF5, 0xF5, 0xF5),
            pressed: Color32::from_rgb(0xE6, 0xE6, 0xE6),
            field: Color32::from_rgb(0xF5, 0xF5, 0xF5),
            field_hover_border: Color32::from_rgb(0xE6, 0xE6, 0xE6),
            accent: BRAND,
            accent_hover: Color32::from_rgb(0x00, 0xAD, 0x78),
            accent_on: ACCENT_ON,
            // Darker green keeps links and labels legible on white and selected rows.
            accent_text: Color32::from_rgb(0x00, 0x7A, 0x56),
            selected_row: Color32::from_rgb(0xE0, 0xFB, 0xF1),
            selected_row_child: Color32::from_rgb(0xF1, 0xFC, 0xF7),
            // A shade darker than the canvas purple: 5.5:1 on white, 4.7:1 on the selected
            // component row and 5.0:1 on a hovered row (the canvas purple reaches 3.8:1 and 4.1:1).
            component: Color32::from_rgb(0x86, 0x38, 0xF0),
            component_row: Color32::from_rgb(0xF1, 0xE9, 0xFF),
            component_row_child: Color32::from_rgb(0xF8, 0xF4, 0xFF),
            danger: Color32::from_rgb(0xF2, 0x48, 0x22),
            success: DEV_READY,
            warning: Color32::from_rgb(0xFF, 0xCD, 0x29),
            guide: Color32::from_rgb(0xF2, 0x48, 0x22),
            padding_grip: Color32::from_rgb(0xF2, 0x48, 0x8C),
            padding_grip_border: Color32::WHITE,
            tab_bar: Color32::from_rgb(0xE8, 0xE8, 0xE8),
            tab_active: Color32::from_rgb(0xFF, 0xFF, 0xFF),
            shadow: Color32::from_black_alpha(40),
            menu: Color32::from_rgb(0x1E, 0x1E, 0x1E),
            menu_text: Color32::from_rgb(0xFF, 0xFF, 0xFF),
            menu_hover: ACCENT,
            menu_dim: Color32::from_rgb(0x9A, 0x9A, 0x9A),
            focus: Color32::from_rgb(0x00, 0x7A, 0x56),
        }
    }

    pub fn dark() -> Self {
        Self {
            dark: true,
            contrast: false,
            bg: Color32::from_rgb(0x2C, 0x2C, 0x2C),
            panel: Color32::from_rgb(0x2C, 0x2C, 0x2C),
            canvas: Color32::from_rgb(0x1E, 0x1E, 0x1E),
            border: Color32::from_rgb(0x44, 0x44, 0x44),
            border_strong: Color32::from_rgb(0x55, 0x55, 0x55),
            text: Color32::from_rgb(0xFF, 0xFF, 0xFF),
            // Labels and secondary icons: 7:1 or more (WCAG AAA) on panels, fields, hovered and
            // selected rows (#B3B3B3 was 5.4:1 on a selected row, #3071), still greyer than text.
            text_secondary: Color32::from_rgb(0xD0, 0xD0, 0xD0),
            text_tertiary: Color32::from_rgb(0x88, 0x88, 0x88),
            // White, as the text beside them.
            icon: Color32::WHITE,
            icon_secondary: Color32::from_rgb(0xD0, 0xD0, 0xD0),
            hover: Color32::from_rgb(0x38, 0x38, 0x38),
            pressed: Color32::from_rgb(0x44, 0x44, 0x44),
            field: Color32::from_rgb(0x38, 0x38, 0x38),
            field_hover_border: Color32::from_rgb(0x4D, 0x4D, 0x4D),
            accent: BRAND,
            accent_hover: Color32::from_rgb(0x52, 0xE9, 0xB7),
            accent_on: ACCENT_ON,
            accent_text: Color32::from_rgb(0x52, 0xE9, 0xB7),
            selected_row: Color32::from_rgb(0x16, 0x42, 0x36),
            selected_row_child: Color32::from_rgb(0x12, 0x37, 0x2D),
            // 5.4:1 on the panel, 4.6:1 on the selected component row, 4.5:1 on a hovered row
            // (the canvas purple reaches 3.1:1 and 2.7:1, #1903).
            component: Color32::from_rgb(0xD2, 0x7C, 0xFF),
            component_row: Color32::from_rgb(0x3E, 0x30, 0x52),
            component_row_child: Color32::from_rgb(0x36, 0x2B, 0x47),
            danger: Color32::from_rgb(0xF2, 0x48, 0x22),
            success: DEV_READY,
            warning: Color32::from_rgb(0xFF, 0xCD, 0x29),
            guide: Color32::from_rgb(0xF2, 0x48, 0x22),
            padding_grip: Color32::from_rgb(0xF2, 0x48, 0x8C),
            padding_grip_border: Color32::WHITE,
            tab_bar: Color32::from_rgb(0x1E, 0x1E, 0x1E),
            tab_active: Color32::from_rgb(0x2C, 0x2C, 0x2C),
            shadow: Color32::from_black_alpha(90),
            menu: Color32::from_rgb(0x1E, 0x1E, 0x1E),
            menu_text: Color32::from_rgb(0xFF, 0xFF, 0xFF),
            menu_hover: ACCENT,
            menu_dim: Color32::from_rgb(0x9A, 0x9A, 0x9A),
            focus: BRAND,
        }
    }

    /// The light theme with enhanced contrast: darker dividers, control edges, secondary and dim
    /// text and icons (the surfaces stay the light theme's).
    pub fn light_contrast() -> Self {
        let ink = Color32::from_rgb(0x47, 0x47, 0x47);
        let green = Color32::from_rgb(0x00, 0x66, 0x4A);
        Self {
            contrast: true,
            // Dividers 3.2:1 on fields and hovered rows; strong ones and hovered field edges 4.6:1 and more.
            border: Color32::from_rgb(0x85, 0x85, 0x85),
            border_strong: Color32::from_rgb(0x6B, 0x6B, 0x6B),
            text: Color32::BLACK,
            // 7.8:1 or more on every row; dim text 5.2:1, still dimmer.
            text_secondary: ink,
            text_tertiary: Color32::from_rgb(0x61, 0x61, 0x61),
            icon: Color32::BLACK,
            icon_secondary: ink,
            hover: Color32::from_rgb(0xF0, 0xF0, 0xF0),
            pressed: Color32::from_rgb(0xE0, 0xE0, 0xE0),
            field: Color32::from_rgb(0xF0, 0xF0, 0xF0),
            field_hover_border: Color32::from_rgb(0x5C, 0x5C, 0x5C),
            accent_text: green,
            component: Color32::from_rgb(0x70, 0x29, 0xD6),
            tab_bar: Color32::from_rgb(0xF0, 0xF0, 0xF0),
            menu_dim: Color32::from_rgb(0xB3, 0xB3, 0xB3),
            focus: green,
            // Status text (errors, warnings, "In use") reads 4.5:1 on panels, fields and rows.
            danger: Color32::from_rgb(0xB4, 0x2D, 0x0A),
            warning: Color32::from_rgb(0x80, 0x53, 0x00),
            success: Color32::from_rgb(0x00, 0x70, 0x4A),
            ..Self::light()
        }
    }

    /// The dark theme with enhanced contrast: lighter dividers, control edges, secondary and dim
    /// text and icons (the surfaces stay the dark theme's).
    pub fn dark_contrast() -> Self {
        let ink = Color32::from_rgb(0xE6, 0xE6, 0xE6);
        Self {
            contrast: true,
            border: Color32::from_rgb(0x8F, 0x8F, 0x8F),
            border_strong: Color32::from_rgb(0xA6, 0xA6, 0xA6),
            text_secondary: ink,
            text_tertiary: Color32::from_rgb(0xB8, 0xB8, 0xB8),
            icon_secondary: ink,
            field_hover_border: Color32::from_rgb(0xBD, 0xBD, 0xBD),
            accent_text: Color32::from_rgb(0x5C, 0xF0, 0xC0),
            component: Color32::from_rgb(0xDC, 0x9A, 0xFF),
            menu_dim: Color32::from_rgb(0xB3, 0xB3, 0xB3),
            danger: Color32::from_rgb(0xFF, 0x9C, 0x87),
            success: Color32::from_rgb(0x4C, 0xD4, 0x9A),
            ..Self::dark()
        }
    }

    /// The tokens of the light or dark theme, with enhanced contrast or without.
    pub fn new(dark: bool, contrast: bool) -> Self {
        match (dark, contrast) {
            (false, false) => Self::light(),
            (true, false) => Self::dark(),
            (false, true) => Self::light_contrast(),
            (true, true) => Self::dark_contrast(),
        }
    }

    /// The colour of a value or note drawn dim on a menu row: on a hovered row (the green highlight)
    /// enhanced contrast draws it as the row's text, which reads on the highlight.
    pub fn menu_dim_on(&self, hovered: bool) -> Color32 {
        if hovered && self.contrast { self.menu_text } else { self.menu_dim }
    }

    /// The colour that marks a control's active state where the accent alone would be too faint (a
    /// chosen constraint pin, a slider's filled part, a custom shortcut's keycap): the accent, or
    /// with enhanced contrast the focus colour, 3:1 or more on the panels, fields and rows.
    pub fn indicator(&self) -> Color32 {
        if self.contrast { self.focus } else { self.accent }
    }

    /// The colour of a small mark that picks a position (Auto layout's alignment grid): the darker
    /// [`ACCENT`] green, or with enhanced contrast the [`Tokens::indicator`], 3:1 or more on the field.
    pub fn mark(&self) -> Color32 {
        if self.contrast { self.indicator() } else { ACCENT }
    }

    /// A slider's track beyond its value: the divider colour, or with enhanced contrast the pressed
    /// fill, which the [`Tokens::indicator`] part stands 3:1 apart from.
    pub fn slider_rest(&self) -> Color32 {
        if self.contrast { self.pressed } else { self.border }
    }

    /// The edge of a control filled with the accent (a primary button): none, or with enhanced
    /// contrast the focus colour, which stands 3:1 apart from the panel around the fill.
    pub fn filled_edge(&self) -> Option<Color32> {
        self.contrast.then_some(self.focus)
    }

    pub fn get(ctx: &Context) -> Tokens {
        ctx.data(|d| d.get_temp::<Tokens>(tokens_id())).unwrap_or_else(Tokens::light)
    }
}

/// Stable id for temporary theme tokens.
fn tokens_id() -> egui::Id {
    egui::Id::unique("figcraft_tokens")
}

/// egui's default for how long hover fades and openings animate.
const ANIMATION_TIME: f32 = 0.2;

/// Install tokens and egui visuals.
pub fn apply(ctx: &Context, t: Tokens) {
    apply_with(ctx, t, false);
}

/// [`apply`], with egui's own animations (hover fades, openings, smooth scrolling to a target) off
/// when the system or the preferences ask for reduced motion. Prototype transitions still play.
pub fn apply_with(ctx: &Context, t: Tokens, reduce_motion: bool) {
    ctx.data_mut(|d| d.insert_temp(tokens_id(), t));
    ctx.set_visuals(visuals(t));
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.button_padding = egui::vec2(8.0, 4.0);
        s.spacing.interact_size = egui::vec2(24.0, 24.0);
        s.spacing.menu_margin = egui::Margin::same(8);
        s.spacing.window_margin = egui::Margin::same(12);
        s.text_styles = [
            (TextStyle::Small, FontId::new(10.0, FontFamily::Proportional)),
            (TextStyle::Body, FontId::new(11.0, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(11.0, FontFamily::Proportional)),
            (TextStyle::Heading, FontId::new(13.0, FontFamily::Name("semibold".into()))),
            (TextStyle::Monospace, FontId::new(11.0, FontFamily::Monospace)),
        ]
        .into();
        s.interaction.tooltip_delay = 0.4;
        s.animation_time = if reduce_motion { 0.0 } else { ANIMATION_TIME };
        s.scroll_animation = if reduce_motion { egui::style::ScrollAnimation::none() } else { egui::style::ScrollAnimation::default() };
        // Scroll bars: a handle in a tone of the text colour over the panel, never a bright
        // full-strength bar across the panels' controls. (egui's width: the window's resize edge
        // covers the outer 5 points of the bar.)
        s.spacing.scroll.active_handle_opacity = SCROLL_HANDLE_OPACITY;
        s.spacing.scroll.interact_handle_opacity = SCROLL_HANDLE_HOVER_OPACITY;
    });
}

/// How strongly a scroll bar's handle shows over its panel, and while hovered or dragged.
pub(crate) const SCROLL_HANDLE_OPACITY: f32 = 0.5;
pub(crate) const SCROLL_HANDLE_HOVER_OPACITY: f32 = 0.7;

/// Corner radius of windows, dialogs and the floating bars over the canvas: a subtle rounding,
/// not a capsule.
pub(crate) const PANEL_RADIUS: u8 = 8;
/// Corner radius of menus, popups and flyouts.
pub(crate) const MENU_RADIUS: u8 = 6;
/// Corner radius of buttons, fields and the rows inside menus.
pub(crate) const CONTROL_RADIUS: u8 = 5;

/// egui visuals for tokens `t`.
fn visuals(t: Tokens) -> Visuals {
    let mut v = if t.dark { Visuals::dark() } else { Visuals::light() };
    v.panel_fill = t.panel;
    v.window_fill = t.panel;
    v.extreme_bg_color = t.field;
    v.faint_bg_color = t.hover;
    v.override_text_color = Some(t.text);
    v.window_stroke = Stroke::new(1.0, t.border);
    v.window_corner_radius = egui::CornerRadius::same(PANEL_RADIUS);
    v.menu_corner_radius = egui::CornerRadius::same(MENU_RADIUS);
    v.selection.bg_fill = t.accent.gamma_multiply(0.3);
    // Also the colour of selected text on that highlight (and a focused text box's outline): the
    // theme's readable green, not the darker one that sinks into the dark theme's highlight.
    v.selection.stroke = Stroke::new(1.0, t.accent_text);
    v.hyperlink_color = t.accent_text;
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open, &mut v.widgets.noninteractive] {
        w.corner_radius = egui::CornerRadius::same(CONTROL_RADIUS);
        w.fg_stroke = Stroke::new(1.0, t.text);
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, t.border);
    v.widgets.noninteractive.bg_fill = t.panel;
    v.widgets.inactive.bg_fill = t.field;
    v.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    // Enhanced contrast outlines egui's own buttons and fields at rest as well.
    v.widgets.inactive.bg_stroke = if t.contrast { Stroke::new(1.0, t.border) } else { Stroke::NONE };
    v.widgets.hovered.bg_fill = t.hover;
    v.widgets.hovered.weak_bg_fill = t.hover;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, t.field_hover_border);
    v.widgets.active.bg_fill = t.pressed;
    v.widgets.active.weak_bg_fill = t.pressed;
    // Enhanced contrast edges a pressed or edited control in the focus colour, 3:1 on the pressed fill.
    v.widgets.active.bg_stroke = Stroke::new(1.0, if t.contrast { t.focus } else { ACCENT });
    // An open combo box or menu button too.
    if t.contrast {
        v.widgets.open.bg_fill = t.pressed;
        v.widgets.open.weak_bg_fill = t.pressed;
        v.widgets.open.bg_stroke = Stroke::new(1.0, t.focus);
    }
    v.popup_shadow = egui::Shadow { offset: [0, 4], blur: 16, spread: 0, color: t.shadow };
    v.window_shadow = egui::Shadow { offset: [0, 8], blur: 24, spread: 0, color: t.shadow };
    v.text_cursor.stroke = Stroke::new(1.0, t.mark());
    v
}

/// White or black on `fill`, whichever stands further apart from it: 4.58:1 or more on any opaque
/// colour (enhanced contrast's ink on colours it doesn't choose, such as a translucent clip).
pub fn ink_max(fill: Color32) -> Color32 {
    if c(Color32::BLACK).contrast(c(fill)) > c(Color32::WHITE).contrast(c(fill)) { Color32::BLACK } else { Color32::WHITE }
}

/// White or near-black text on `fill`, whichever reads better (a badge's label).
pub fn ink_on(fill: Color32) -> Color32 {
    let (white, black) = (Color32::WHITE, Color32::from_rgb(0x1E, 0x1E, 0x1E));
    if c(white).contrast(c(fill)) >= c(black).contrast(c(fill)) { white } else { black }
}

/// Draw `f` with the dark tokens and visuals (with enhanced contrast when it is on): controls on the
/// dark popovers (the style browser's style editor), whichever theme the app shows.
pub fn on_dark<R>(ui: &mut egui::Ui, f: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let ctx = ui.ctx().clone();
    let saved = Tokens::get(&ctx);
    let dark = Tokens::new(true, saved.contrast);
    ctx.data_mut(|d| d.insert_temp(tokens_id(), dark));
    let r = ui
        .scope(|ui| {
            *ui.visuals_mut() = visuals(dark);
            f(ui)
        })
        .inner;
    ctx.data_mut(|d| d.insert_temp(tokens_id(), saved));
    r
}

/// The weight of the semibold family (headings, titles, layer names) on a variable face: Figtree's
/// SemiBold (600) reads heavy at the panels' 11–13 px.
const HEADING_WEIGHT: f32 = 550.0;

/// UI fonts: Figtree (Inter for the letters it lacks, or in its place) and the Archivo wordmark
/// (from the craft-fonts build input) when present;
/// otherwise egui's defaults. With
/// `system`, also system faces for scripts those lack (Hebrew, joined Arabic, Ethiopic, the Indic
/// scripts and the others [`crate::bidi::script_fallbacks`] names) so names in them show,
/// and faces for the CJK scripts in `cjk` ([`crate::cjk`]), and the colour emoji face with its
/// [`crate::cjk::EMOJI`] bit, ahead of egui's monochrome emoji.
///
/// The craft-fonts set embeds Noto Sans Arabic and Noto Sans Hebrew; with `system` off those
/// built-in faces are the whole RTL fallback, so tests and releases do not depend on installed fonts.
pub fn install_fonts(ctx: &Context, system: bool, cjk: u8) {
    let mut fonts = FontDefinitions::default();
    let find = |family: &str, style: &str| figcraft_text::CRAFT_FONTS.iter().find(|f| f.family == family && f.style == style).map(|f| f.bytes);
    // Figtree first; Inter after it draws the letters Figtree lacks (Cyrillic, Greek, Vietnamese)
    // and the whole UI with a craft-fonts checkout that has no Figtree.
    let (mut regular, mut semi) = (Vec::new(), Vec::new());
    for family in ["Figtree", "Inter"] {
        let Some(r) = find(family, "Regular") else { continue };
        let key = family.to_lowercase();
        fonts.font_data.insert(key.clone(), Arc::new(FontData::from_static(r)));
        // A variable face draws the semibold family at HEADING_WEIGHT; else its static SemiBold (or Bold).
        let variable = find(family, "Variable").map(|bytes| {
            let coords = VariationCoords::new([(b"wght", HEADING_WEIGHT)]);
            FontData::from_static(bytes).tweak(FontTweak { coords, ..FontTweak::default() })
        });
        semi.push(match variable.or_else(|| find(family, "SemiBold").or_else(|| find(family, "Bold")).map(FontData::from_static)) {
            Some(data) => {
                let sb_key = format!("{key}-semibold");
                fonts.font_data.insert(sb_key.clone(), Arc::new(data));
                sb_key
            }
            None => key.clone(),
        });
        regular.push(key);
    }
    if let Some(list) = fonts.families.get_mut(&FontFamily::Proportional) {
        list.splice(0..0, regular);
    }
    semi.extend(fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default());
    fonts.families.insert(FontFamily::Name("semibold".into()), semi);
    // Keep the logo's typeface independent of UI text. System Archivo is used when available;
    // releases with craft-fonts embed it so the wordmark does not depend on installation.
    let archivo = find("Archivo", "SemiBold").map(FontData::from_static).or_else(|| {
        system.then(|| figcraft_text::find_face("Archivo", "SemiBold")).flatten().filter(|face| face.family == "Archivo").map(|face| font_data(&face))
    });
    let mut brand = Vec::new();
    if let Some(data) = archivo {
        fonts.font_data.insert("archivo".into(), Arc::new(data));
        brand.push("archivo".into());
    }
    brand.extend(fonts.families.get(&FontFamily::Name("semibold".into())).cloned().unwrap_or_default());
    fonts.families.insert(FontFamily::Name("brand".into()), brand);
    // CJK and other scripts from craft-fonts as fallbacks after Figtree and Inter, which lack them
    // (Noto Sans CJK only with FIGCRAFT_EMBED_CJK; web builds keep the other scripts by request).
    const BUILT_IN: [&str; 17] = [
        "Inter",
        "BIZ UDPGothic",
        "Noto Sans CJK SC",
        "Noto Sans Arabic",
        "Noto Sans Hebrew",
        "Noto Sans Georgian",
        "Noto Sans Thai",
        "Noto Sans Lao",
        "Noto Sans Devanagari",
        "Noto Sans Bengali",
        "Noto Sans Gurmukhi",
        "Noto Sans Gujarati",
        "Noto Sans Oriya",
        "Noto Sans Tamil",
        "Noto Sans Telugu",
        "Noto Sans Kannada",
        "Noto Sans Malayalam",
    ];
    let lang = crate::i18n::current().map_or("en", |l| l.code);
    // A Chinese UI draws Han in a Chinese face: the built-in Japanese one goes after the system faces.
    let late = |family: &str| family == "BIZ UDPGothic" && crate::cjk::language(lang) == crate::cjk::HAN;
    let craft = |last: bool| {
        figcraft_text::CRAFT_FONTS
            .iter()
            .filter(move |f| f.family != "Inter" && f.style == "Regular" && BUILT_IN.contains(&f.family) && late(f.family) == last)
            .map(|f| (format!("craft-{}", f.family), crate::cjk::ui_font(f.family, FontData::from_static(f.bytes))))
    };
    let mut extra: Vec<(String, FontData)> = craft(false).collect();
    if system {
        // What the built-in faces above already draw.
        let embedded = |c: char| {
            BUILT_IN
                .into_iter()
                .filter(|f| !late(f) && figcraft_text::CRAFT_FONTS.iter().any(|cf| cf.family == *f))
                .filter_map(|f| figcraft_text::find_face(f, "Regular"))
                .any(|x| x.has_char(c))
        };
        let mut taken = Vec::new();
        extra.extend(crate::bidi::script_fallbacks(&embedded, &mut taken));
        extra.extend(key_symbol_fallbacks(&embedded, &mut taken));
        extra.extend(crate::cjk::faces(cjk, lang, &embedded).iter().map(|f| {
            let (key, data) = system_font(f);
            (key, crate::cjk::ui_font(&f.family, data))
        }));
    }
    extra.extend(craft(true));
    let emoji = (system && cjk & crate::cjk::EMOJI != 0).then(color_emoji).flatten();
    let emoji_key = emoji.as_ref().map(|(key, _)| key.clone());
    for (key, data) in emoji.into_iter().chain(extra) {
        fonts.font_data.insert(key.clone(), Arc::new(data));
        for fam in [FontFamily::Proportional, FontFamily::Name("semibold".into())] {
            if let Some(list) = fonts.families.get_mut(&fam) {
                // Colour emoji ahead of egui's monochrome ones; the other faces after everything.
                let at = emoji_key.as_ref().filter(|k| **k == key).and_then(|_| list.iter().position(|n| n == "NotoEmoji-Regular"));
                list.insert(at.unwrap_or(list.len()), key.clone());
            }
        }
    }
    // Through the runtime's font loader: it records what framework text reads of the definitions
    // (the semibold family FigCraft defines above), and a pass that installs them is laid out again.
    craft_ui::fonts::load(ctx, fonts);
}

/// The system's colour emoji face. Desktop only: the web build draws no colour glyphs, and Noto
/// Color Emoji has no outlines to fall back on.
fn color_emoji() -> Option<(String, FontData)> {
    if cfg!(target_arch = "wasm32") {
        return None;
    }
    figcraft_text::face_with_char('\u{1F600}', &figcraft_text::EMOJI_FAMILIES).map(|f| system_font(&f))
}

/// A system face's egui font name and data.
fn system_font(face: &figcraft_text::Face) -> (String, FontData) {
    (format!("system-{}-{}", face.family, face.style), font_data(face))
}

/// The glyphs macOS shortcuts are written with ([`figcraft_engine::keymap::display`]).
const KEY_SYMBOLS: &str = "⌃⌥⇧⌘⌫↵⇥⇞⇟←→↑↓";
/// System families that have them, in order of preference.
const KEY_FAMILIES: [&str; 6] = ["Lucida Grande", "Apple Symbols", "Segoe UI Symbol", "DejaVu Sans", "Noto Sans Symbols 2", "FreeSans"];

/// System faces for the shortcut glyphs the UI's own fonts lack (egui's default face has ⌘ but
/// not ⌥ or ↵); `taken` as for [`system_fallbacks`].
fn key_symbol_fallbacks(have: &dyn Fn(char) -> bool, taken: &mut Vec<Arc<figcraft_text::Face>>) -> Vec<(String, FontData)> {
    system_fallbacks(KEY_SYMBOLS.chars(), &KEY_FAMILIES, have, taken)
}

/// System faces, the first of `families` that has each, for the `samples` neither the UI's own
/// fonts (`have`) nor the faces already `taken` draw. Each face found joins `taken`, so a face that
/// several lists name is added once.
pub(crate) fn system_fallbacks(
    samples: impl IntoIterator<Item = char>,
    families: &[&str],
    have: &dyn Fn(char) -> bool,
    taken: &mut Vec<Arc<figcraft_text::Face>>,
) -> Vec<(String, FontData)> {
    let mut out = Vec::new();
    for c in samples {
        if have(c) || taken.iter().any(|f| f.has_char(c)) {
            continue;
        }
        let Some(face) = figcraft_text::face_with_char(c, families) else { continue };
        out.push(system_font(&face));
        taken.push(face);
    }
    out
}

/// egui font data over a face's bytes, without copying them (CJK faces are 10–20 MB). Font
/// database faces are never dropped, so a system face's shared bytes are kept for good: leaking
/// one more reference to them costs a pointer and gives egui the `'static` slice it needs.
pub fn font_data(face: &figcraft_text::Face) -> FontData {
    let bytes: &'static [u8] = match &face.bytes {
        figcraft_text::fontdb::FontBytes::Static(b) => b,
        figcraft_text::fontdb::FontBytes::Shared(v) => Box::leak(Box::new(v.clone())).as_slice(),
    };
    let mut data = FontData::from_static(bytes);
    data.index = face.index;
    data
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

pub fn brand(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("brand".into()))
}

/// The two-tone Archivo wordmark used in the home sidebar and About window.
pub fn paint_wordmark(painter: &egui::Painter, left_center: egui::Pos2, size: f32, t: &Tokens) {
    let font = brand(size);
    let fig = painter.layout_no_wrap("Fig".into(), font.clone(), t.text);
    let fig_width = fig.size().x;
    painter.galley(egui::pos2(left_center.x, left_center.y - fig.size().y / 2.0), fig, t.text);
    painter.text(egui::pos2(left_center.x + fig_width, left_center.y), egui::Align2::LEFT_CENTER, "Craft", font, t.accent_text);
}

/// Paint the owner's original chameleon icon from the existing app asset.
pub fn paint_app_icon(ui: &egui::Ui, rect: egui::Rect) {
    static ICON: OnceLock<Option<egui::ColorImage>> = OnceLock::new();
    let image = ICON.get_or_init(|| {
        let rgba = image::load_from_memory(include_bytes!("../../../assets/app-icon/figcraft-64.png")).ok()?.to_rgba8();
        Some(egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw()))
    });
    let Some(image) = image else {
        ui.painter().rect_filled(rect, egui::CornerRadius::same(5), BRAND);
        crate::icons::paint(ui.painter(), rect.shrink(rect.width() * 0.22), crate::icons::Icon::Logo, ACCENT_ON);
        return;
    };
    let id = egui::Id::unique("figcraft_original_app_icon");
    let texture = ui.ctx().data(|data| data.get_temp::<egui::TextureHandle>(id)).unwrap_or_else(|| {
        let texture = ui.ctx().load_texture("figcraft-original-app-icon", image.clone(), egui::TextureOptions::LINEAR);
        ui.ctx().data_mut(|data| data.insert_temp(id, texture.clone()));
        texture
    });
    ui.painter().image(texture.id(), rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
}

pub fn regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn c32(c: figcraft_color::Color) -> Color32 {
    let [r, g, b, a] = c.to_rgba8();
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

/// Stable id for the current document-to-screen colour conversion.
fn screen_conversion_id() -> egui::Id {
    egui::Id::unique("figcraft_screen_conversion")
}

/// Remember the colour profile of the document on screen (once per frame): document colours drawn
/// by the UI ([`doc_c32`]) go from it to the screen's sRGB.
pub fn set_doc_profile(ctx: &Context, profile: figcraft_color::ColorProfile) {
    let conv = profile.conversion_to(figcraft_color::ColorProfile::Srgb);
    ctx.data_mut(|d| d.insert_temp(screen_conversion_id(), conv));
}

/// A document colour (a paint, swatch, background) for the screen: converted from the document's
/// colour profile to sRGB. UI chrome colours use [`c32`].
pub fn doc_c32(ctx: &Context, c: figcraft_color::Color) -> Color32 {
    let conv = ctx.data(|d| d.get_temp::<figcraft_color::ProfileConversion>(screen_conversion_id()));
    c32(conv.map_or(c, |k| k.apply(c)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canvas_overlays_take_the_green_that_stands_out_on_the_page() {
        let ctx = Context::default();
        assert_eq!(canvas_accent(&ctx), ACCENT, "before any page shows");
        set_canvas_page(&ctx, Color32::from_rgb(0x1E, 0x1E, 0x1E));
        assert_eq!(canvas_accent(&ctx), BRAND, "the bright green on a dark page");
        set_canvas_page(&ctx, Color32::WHITE);
        assert_eq!(canvas_accent(&ctx), ACCENT, "the darker green on a light page");
        set_canvas_page(&ctx, Color32::from_rgb(0xF5, 0xF5, 0xF5));
        assert_eq!(canvas_accent(&ctx), ACCENT);
        // White text never sits on the bright green.
        assert_eq!(under_white(BRAND), ACCENT);
        assert_eq!(under_white(COMPONENT), COMPONENT);
    }

    /// `fill` (premultiplied, maybe translucent) painted over the opaque `bg`.
    fn over(fill: Color32, bg: Color32) -> Color32 {
        let k = 1.0 - f32::from(fill.a()) / 255.0;
        let mix = |f: u8, b: u8| (f32::from(f) + f32::from(b) * k).round().min(255.0) as u8;
        Color32::from_rgb(mix(fill.r(), bg.r()), mix(fill.g(), bg.g()), mix(fill.b(), bg.b()))
    }

    /// Every token set: light and dark, with enhanced contrast and without.
    fn all_sets() -> [Tokens; 4] {
        [Tokens::light(), Tokens::dark(), Tokens::light_contrast(), Tokens::dark_contrast()]
    }

    #[test]
    fn enhanced_contrast_reaches_aa_for_text_and_3_to_1_for_controls() {
        for t in [Tokens::light_contrast(), Tokens::dark_contrast()] {
            let theme = if t.dark { "dark" } else { "light" };
            let rows =
                [t.panel, t.field, t.hover, t.pressed, t.tab_bar, t.selected_row, t.selected_row_child, t.component_row, t.component_row_child];
            let pairs = [
                ("text", t.text, &rows[..]),
                ("secondary text", t.text_secondary, &rows[..]),
                ("dim text", t.text_tertiary, &rows[..]),
                ("green text", t.accent_text, &[t.panel, t.field, t.hover, t.selected_row, t.selected_row_child][..]),
                ("component text", t.component, &[t.panel, t.hover, t.component_row, t.component_row_child][..]),
                ("menu text", t.menu_text, &[t.menu, t.menu_hover][..]),
                ("dim menu text", t.menu_dim, &[t.menu][..]),
                // Errors, warnings and "In use" notes on the panels and fields they show in.
                ("error text", t.danger, &[t.panel, t.field, t.hover, t.pressed, t.tab_bar][..]),
                ("warning text", t.warning, &[t.panel, t.field, t.hover, t.pressed, t.tab_bar][..]),
                ("success text", t.success, &[t.panel, t.field, t.hover, t.pressed, t.tab_bar][..]),
            ];
            for (name, fg, bgs) in pairs {
                for bg in bgs {
                    let ratio = c(fg).contrast(c(*bg));
                    assert!(ratio >= 4.5, "{theme}: {name} {fg:?} on {bg:?} is {ratio:.2}:1");
                }
            }
            // Dividers, control edges, the focus ring and icons, on what they edge or sit on.
            let surfaces = [t.panel, t.field, t.hover, t.tab_bar];
            for (name, fg) in [
                ("divider", t.border),
                ("strong divider", t.border_strong),
                ("hovered field edge", t.field_hover_border),
                ("focus ring", t.focus),
                ("icon", t.icon),
                ("secondary icon", t.icon_secondary),
            ] {
                for bg in surfaces {
                    let ratio = c(fg).contrast(c(bg));
                    assert!(ratio >= 3.0, "{theme}: {name} {fg:?} on {bg:?} is {ratio:.2}:1");
                }
            }
            // Stronger than the theme it enhances, and still a hierarchy.
            let base = Tokens::new(t.dark, false);
            for (name, now, was) in [
                ("divider", t.border, base.border),
                ("strong divider", t.border_strong, base.border_strong),
                ("secondary text", t.text_secondary, base.text_secondary),
                ("dim text", t.text_tertiary, base.text_tertiary),
            ] {
                assert!(c(now).contrast(c(t.panel)) > c(was).contrast(c(base.panel)), "{theme}: {name} stands out more than without");
            }
            assert!(c(t.text_tertiary).contrast(c(t.panel)) < c(t.text_secondary).contrast(c(t.panel)), "{theme}: dim text dimmer");
            assert!(visuals(t).widgets.inactive.bg_stroke.width > 0.0, "{theme}: egui's controls are outlined at rest");
            assert_eq!(visuals(base).widgets.inactive.bg_stroke, Stroke::NONE);
        }
    }

    /// The outline drawn around each field (number field, text field, dropdown) when `t` is applied
    /// and the pointer is at `pointer`: one entry per field filled with `t.field`, `None` when none
    /// is drawn.
    fn field_outlines(t: Tokens, pointer: Option<egui::Pos2>) -> Vec<Option<Color32>> {
        let ctx = crate::framework::headless_context();
        apply_with(&ctx, t, true);
        let mut text = String::new();
        let mut draw = |events: Vec<egui::Event>| {
            let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                crate::widgets::number_field(ui, egui::Id::unique("x"), crate::widgets::Lead::Text("X"), Some(1.0), "", 80.0, 1.0);
                crate::widgets::text_input(ui, egui::Id::unique("name"), &mut text, 120.0, "Name");
                crate::widgets::dropdown(ui, "Fill", 120.0, None);
            });
            out.textures_delta.clear();
            crate::live_tests::flat(&out.shapes)
        };
        draw(Vec::new());
        let shapes = draw(pointer.map(|p| vec![egui::Event::PointerMoved(p)]).unwrap_or_default());
        let rect = |s: &egui::Shape| match s {
            egui::Shape::Rect(r) => Some(r.clone()),
            _ => None,
        };
        let fields: Vec<egui::Rect> = shapes.iter().filter_map(rect).filter(|r| r.fill == t.field).map(|r| r.rect).collect();
        fields.iter().map(|f| shapes.iter().filter_map(rect).find(|r| r.rect == *f && r.stroke.width > 0.0).map(|r| r.stroke.color)).collect()
    }

    #[test]
    fn enhanced_contrast_outlines_fields_at_rest_hovered_and_edited() {
        for t in [Tokens::light_contrast(), Tokens::dark_contrast()] {
            let theme = if t.dark { "dark" } else { "light" };
            let stands_out = |edge: Color32, state: &str| {
                for bg in [t.panel, t.field] {
                    let ratio = c(edge).contrast(c(bg));
                    assert!(ratio >= 3.0, "{theme}: a {state} field's edge {edge:?} on {bg:?} is {ratio:.2}:1");
                }
            };
            let idle = field_outlines(t, None);
            assert_eq!(idle.len(), 3, "{theme}: the three fields drawn");
            for edge in idle {
                stands_out(edge.unwrap_or_else(|| panic!("{theme}: a field outlined at rest")), "resting");
            }
            // The pointer over the first field (the number field, at the top left).
            let hovered = field_outlines(t, Some(egui::pos2(60.0, 12.0)));
            stands_out(hovered[0].expect("the hovered field outlined"), "hovered");
            assert_ne!(hovered[0], hovered[1], "{theme}: hovering shows");
            for editing in [false, true] {
                stands_out(crate::widgets::field_edge(&t, editing, !editing).expect("an edge"), "edited");
            }
            // Without enhanced contrast a field at rest is only its fill, as before.
            assert!(field_outlines(Tokens::new(t.dark, false), None).iter().all(Option::is_none), "{theme}: plain fields unoutlined");
        }
    }

    /// What a primary button paints with `t` applied and the pointer at `pointer`: its fill and edge.
    fn primary_button(t: Tokens, pointer: Option<egui::Pos2>) -> (Color32, Option<Color32>) {
        let ctx = crate::framework::headless_context();
        apply_with(&ctx, t, true);
        let draw = |events: Vec<egui::Event>| {
            let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                crate::widgets::button(ui, "Save", true, true);
            });
            out.textures_delta.clear();
            crate::live_tests::flat(&out.shapes)
        };
        draw(Vec::new());
        let shapes = draw(pointer.map(|p| vec![egui::Event::PointerMoved(p)]).unwrap_or_default());
        let rects: Vec<_> = shapes
            .iter()
            .filter_map(|s| match s {
                egui::Shape::Rect(r) => Some(r.clone()),
                _ => None,
            })
            .collect();
        let fill = rects.iter().find(|r| r.fill == t.accent || r.fill == t.accent_hover).expect("the button's fill");
        (fill.fill, rects.iter().find(|r| r.rect == fill.rect && r.stroke.width > 0.0).map(|r| r.stroke.color))
    }

    /// The edges painted around a checked checkbox and a selected radio with `t` applied and the
    /// pointer at `pointer`: one entry per accent-filled box or dot, `None` when it has no edge.
    fn checked_edges(t: Tokens, pointer: Option<egui::Pos2>) -> Vec<Option<Color32>> {
        let ctx = crate::framework::headless_context();
        apply_with(&ctx, t, true);
        let draw = |events: Vec<egui::Event>| {
            let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                crate::widgets::checkbox(ui, true, "Enhanced contrast");
                crate::widgets::radio(ui, true, "Light");
            });
            out.textures_delta.clear();
            crate::live_tests::flat(&out.shapes)
        };
        draw(Vec::new());
        let shapes = draw(pointer.map(|p| vec![egui::Event::PointerMoved(p)]).unwrap_or_default());
        let mut edges = Vec::new();
        for s in &shapes {
            match s {
                egui::Shape::Rect(r) if r.fill == t.accent => edges.push(shapes.iter().find_map(|e| match e {
                    egui::Shape::Rect(e) if e.rect == r.rect && e.stroke.width > 0.0 => Some(e.stroke.color),
                    _ => None,
                })),
                egui::Shape::Circle(c) if c.fill == t.accent => edges.push(shapes.iter().find_map(|e| match e {
                    egui::Shape::Circle(e) if e.center == c.center && e.stroke.width > 0.0 => Some(e.stroke.color),
                    _ => None,
                })),
                _ => {}
            }
        }
        edges
    }

    /// A slider's filled part, painted with `t` applied: its colour and the rest of the track's.
    /// A slider at `value` (0 to 1) painted with `t` applied: its filled part's colour (none at the
    /// minimum), the rest of the track's, and the track's outline when it has one.
    fn slider_track(t: Tokens, value: f64) -> (Option<Color32>, Color32, Option<Color32>) {
        let ctx = crate::framework::headless_context();
        apply_with(&ctx, t, true);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            crate::widgets::slider(ui, egui::Id::unique("opacity"), 0.0..=1.0, None, Some(value), 160.0, "Opacity");
        });
        out.textures_delta.clear();
        let rects: Vec<_> = crate::live_tests::flat(&out.shapes)
            .into_iter()
            .filter_map(|s| match s {
                egui::Shape::Rect(r) if r.rect.height() <= 4.0 => Some(r),
                _ => None,
            })
            .collect();
        let filled: Vec<_> = rects.iter().filter(|r| r.fill != Color32::TRANSPARENT).collect();
        let whole = filled.iter().max_by(|a, b| a.rect.width().total_cmp(&b.rect.width())).expect("the track");
        let part = filled.iter().find(|r| r.rect.width() > 0.5 && r.rect.width() < whole.rect.width()).map(|r| r.fill);
        let outline = rects.iter().find(|r| r.rect == whole.rect && r.stroke.width > 0.0).map(|r| r.stroke.color);
        (part, whole.fill, outline)
    }

    #[test]
    fn enhanced_contrast_active_indicators_stand_out() {
        for t in [Tokens::light_contrast(), Tokens::dark_contrast()] {
            let theme = if t.dark { "dark" } else { "light" };
            let at_least = |fg: Color32, bg: Color32, what: &str| {
                let ratio = c(fg).contrast(c(bg));
                assert!(ratio >= 3.0, "{theme}: {what} {fg:?} on {bg:?} is {ratio:.2}:1");
            };
            // A slider's filled part on the panel and against the rest of its track.
            let (filled, rest, outline) = slider_track(t, 0.5);
            let filled = filled.expect("a filled part halfway");
            at_least(filled, t.panel, "a slider's filled part");
            at_least(filled, rest, "a slider's filled part against the rest");
            // The track's reach shows at the minimum too (a muted volume), and halfway.
            for value in [0.0, 0.5] {
                let (_, _, outline_here) = slider_track(t, value);
                at_least(outline_here.expect("the track is outlined"), t.panel, "a slider track's outline");
            }
            assert!(outline.is_some());
            // A custom or recording keycap's edge on its field fill and the (hovered) row, and the
            // custom-shortcut dot on the row.
            for bg in [t.field, t.hover, t.panel] {
                at_least(t.indicator(), bg, "an active indicator");
            }
            // A position mark (the alignment grid, a prototype's easing curve and its dot) on the
            // field it is drawn in, and a hovered layer's outline on the panel.
            for bg in [t.field, t.panel] {
                at_least(t.mark(), bg, "a position mark");
            }
        }
        // The plain themes keep their accent indicators.
        for t in [Tokens::light(), Tokens::dark()] {
            assert_eq!(slider_track(t, 0.5), (Some(t.accent), t.border, None));
            assert_eq!(t.mark(), ACCENT);
        }
    }

    #[test]
    fn enhanced_contrast_edges_checked_boxes_and_selected_radios() {
        for t in [Tokens::light_contrast(), Tokens::dark_contrast()] {
            let theme = if t.dark { "dark" } else { "light" };
            // At rest, and with the pointer on the checkbox.
            for pointer in [None, Some(egui::pos2(7.0, 12.0))] {
                let edges = checked_edges(t, pointer);
                assert_eq!(edges.len(), 2, "{theme}: the checked box and the selected dot");
                for edge in edges {
                    let edge = edge.unwrap_or_else(|| panic!("{theme}: a checked control is edged"));
                    let ratio = c(edge).contrast(c(t.panel));
                    assert!(ratio >= 3.0, "{theme}: a checked control's edge {edge:?} on the panel is {ratio:.2}:1");
                }
            }
        }
        for t in [Tokens::light(), Tokens::dark()] {
            assert!(checked_edges(t, None).iter().all(Option::is_none), "the plain themes keep their look");
        }
    }

    #[test]
    fn enhanced_contrast_edges_filled_and_pressed_controls_and_keeps_badges_and_menus_readable() {
        for t in [Tokens::light_contrast(), Tokens::dark_contrast()] {
            let theme = if t.dark { "dark" } else { "light" };
            let at_least = |fg: Color32, bg: Color32, min: f32, what: &str| {
                let ratio = c(fg).contrast(c(bg));
                assert!(ratio >= min, "{theme}: {what} {fg:?} on {bg:?} is {ratio:.2}:1");
            };
            // A primary button at rest and under the pointer: its fill, or the edge drawn around
            // it, stands 3:1 apart from the panel.
            for pointer in [None, Some(egui::pos2(20.0, 12.0))] {
                let (fill, edge) = primary_button(t, pointer);
                let edge = edge.expect("a primary button is edged");
                at_least(edge, t.panel, 3.0, "primary button edge");
                at_least(t.accent_on, fill, 4.5, "primary button text");
            }
            // egui's own controls (the Preferences number inputs) at rest, hovered and pressed or
            // edited, against their fill and the panel.
            let v = visuals(t);
            for (what, w) in
                [("resting", v.widgets.inactive), ("hovered", v.widgets.hovered), ("pressed", v.widgets.active), ("open", v.widgets.open)]
            {
                for bg in [w.bg_fill, t.panel] {
                    at_least(w.bg_stroke.color, bg, 3.0, &format!("{what} control edge"));
                }
            }
            // The Connected badge's label on its fill, and a variable's value on a hovered picker row.
            at_least(ink_on(t.success), t.success, 4.5, "badge text");
            at_least(t.menu_dim_on(true), t.menu_hover, 4.5, "value on a hovered menu row");
            at_least(t.menu_dim_on(false), t.menu, 4.5, "value on a menu row");
            // The caret where typing lands, on the field being edited and on a panel's own text box.
            for bg in [t.field, t.panel] {
                at_least(visuals(t).text_cursor.stroke.color, bg, 3.0, "text caret");
            }
        }
        // The plain themes keep their look: primary buttons unedged, badges white.
        for t in [Tokens::light(), Tokens::dark()] {
            assert_eq!(primary_button(t, None).1, None);
            assert_eq!(ink_on(t.success), Color32::WHITE);
            assert_eq!(visuals(t).widgets.active.bg_stroke.color, ACCENT);
            assert_eq!(visuals(t).text_cursor.stroke.color, ACCENT);
        }
    }

    #[test]
    fn disabled_and_selected_text_stay_readable_in_both_themes() {
        for t in all_sets() {
            let theme = if t.dark { "dark" } else { "light" };
            // Disabled text (a disabled button's label, placeholders) on panels, fields and
            // selected rows, still dimmer than secondary text.
            for bg in [t.panel, t.field, t.hover, t.selected_row, t.selected_row_child, t.component_row, t.component_row_child] {
                let ratio = c(t.text_tertiary).contrast(c(bg));
                assert!(ratio >= 3.0, "{theme}: dim text {:?} on {bg:?} is {ratio:.2}:1", t.text_tertiary);
                assert!(ratio < c(t.text_secondary).contrast(c(bg)), "{theme}: dim text reads dimmer than secondary text");
            }
            // Selected text (renaming a page or layer, any text box) on the selection highlight.
            let v = visuals(t);
            for bg in [t.panel, t.field] {
                let highlight = over(v.selection.bg_fill, bg);
                let ratio = c(v.selection.stroke.color).contrast(c(highlight));
                assert!(ratio >= 3.0, "{theme}: selected text on {highlight:?} is {ratio:.2}:1");
            }
        }
    }

    #[test]
    fn dark_theme_labels_and_icons_stand_out() {
        // Secondary labels and icons reach AAA on every surface they sit on, and stay a step
        // below primary text so the hierarchy still reads.
        for t in [Tokens::dark(), Tokens::dark_contrast()] {
            for bg in [t.panel, t.field, t.hover, t.selected_row, t.selected_row_child, t.component_row, t.component_row_child] {
                for (name, fg) in [("secondary text", t.text_secondary), ("secondary icon", t.icon_secondary)] {
                    let ratio = c(fg).contrast(c(bg));
                    assert!(ratio >= 7.0, "{name} {fg:?} on {bg:?} is {ratio:.2}:1");
                    assert!(ratio < c(t.text).contrast(c(bg)), "{name} reads dimmer than text");
                }
                // Primary icons are as bright as primary text.
                assert!(c(t.icon).contrast(c(bg)) >= c(t.text).contrast(c(bg)), "icons on {bg:?} match the text");
            }
        }
    }

    #[test]
    fn ui_font_draws_every_mac_shortcut_glyph() {
        figcraft_text::scan_system_fonts();
        let lacking: String = KEY_SYMBOLS.chars().filter(|c| figcraft_text::face_with_char(*c, &KEY_FAMILIES).is_none()).collect();
        if !lacking.is_empty() {
            eprintln!("no system face here draws {lacking}; skipping");
            return;
        }
        let ctx = Context::default();
        install_fonts(&ctx, true, 0);
        let input =
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(100.0, 100.0))), ..Default::default() };
        ctx.run_ui(input, |_| {}).textures_delta.clear();
        ctx.fonts_mut(|f| {
            for c in KEY_SYMBOLS.chars() {
                for font in [regular(11.0), semibold(11.0)] {
                    assert!(f.has_glyphs(&font, &c.to_string()), "UI font draws {c:?}");
                }
            }
        });
    }

    #[test]
    fn ui_font_draws_thai_with_the_built_in_thai_face() {
        // The web build has no system fonts: Thai layer names, frame labels and field text are drawn
        // by craft-fonts' Noto Sans Thai, a built-in fallback, when the build embeds it.
        if !figcraft_text::CRAFT_FONTS.iter().any(|f| f.family == "Noto Sans Thai") {
            eprintln!("built without craft-fonts' Noto Sans Thai; skipping");
            return;
        }
        let ctx = Context::default();
        install_fonts(&ctx, false, 0);
        let input =
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(100.0, 100.0))), ..Default::default() };
        ctx.run_ui(input, |_| {}).textures_delta.clear();
        // "ภาษาไทย" (the Thai language) and "น้ำ" (water: a tone mark over SARA AM).
        let thai = "\u{0E20}\u{0E32}\u{0E29}\u{0E32}\u{0E44}\u{0E17}\u{0E22} \u{0E19}\u{0E49}\u{0E33}";
        ctx.fonts_mut(|f| {
            for font in [regular(11.0), semibold(11.0)] {
                assert!(f.has_glyphs(&font, thai), "UI font draws {thai:?}");
            }
        });
    }

    /// Lao and the Indic scripts other than Devanagari draw in craft-fonts' Noto faces, not system
    /// ones, like Thai and Hindi: each embedded face is a built-in UI fallback.
    #[test]
    fn ui_font_draws_lao_and_indic_scripts_with_their_built_in_noto_faces() {
        let samples = [
            ("Noto Sans Lao", "ພາສາລາວ"),
            ("Noto Sans Bengali", "বাংলা"),
            ("Noto Sans Gurmukhi", "ਪੰਜਾਬੀ"),
            ("Noto Sans Gujarati", "ગુજરાતી"),
            ("Noto Sans Oriya", "ଓଡ଼ିଆ"),
            ("Noto Sans Tamil", "தமிழ்"),
            ("Noto Sans Telugu", "తెలుగు"),
            ("Noto Sans Kannada", "ಕನ್ನಡ"),
            ("Noto Sans Malayalam", "മലയാളം"),
        ];
        let ctx = Context::default();
        install_fonts(&ctx, false, 0);
        let input =
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(100.0, 100.0))), ..Default::default() };
        ctx.run_ui(input, |_| {}).textures_delta.clear();
        ctx.fonts_mut(|f| {
            for (family, text) in samples.iter().filter(|(family, _)| figcraft_text::CRAFT_FONTS.iter().any(|c| c.family == *family)) {
                for font in [regular(11.0), semibold(11.0)] {
                    assert!(f.has_glyphs(&font, text), "UI font draws {text:?} with {family}");
                }
            }
        });
    }

    #[test]
    fn ui_font_draws_hindi_with_the_built_in_devanagari_face() {
        // The web offers Hindi only when the build embeds Noto Sans Devanagari
        // (FIGCRAFT_EMBED_SCRIPTS=Deva, see cjk::shows); without system fonts that face draws the UI.
        if !figcraft_text::CRAFT_FONTS.iter().any(|f| f.family == "Noto Sans Devanagari") {
            eprintln!("built without craft-fonts' Noto Sans Devanagari; skipping");
            return;
        }
        let ctx = Context::default();
        install_fonts(&ctx, false, 0);
        let input =
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(100.0, 100.0))), ..Default::default() };
        ctx.run_ui(input, |_| {}).textures_delta.clear();
        // "हिन्दी" (Hindi: a conjunct and vowel signs) and "स्थिति" (position: a reordered i-sign).
        let hindi = "\u{0939}\u{093F}\u{0928}\u{094D}\u{0926}\u{0940} \u{0938}\u{094D}\u{0925}\u{093F}\u{0924}\u{093F}";
        ctx.fonts_mut(|f| {
            for font in [regular(11.0), semibold(11.0)] {
                assert!(f.has_glyphs(&font, hindi), "UI font draws {hindi:?}");
            }
        });
    }
}
