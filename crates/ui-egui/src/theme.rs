//! Design tokens (UI3 light and dark) and fonts.

use std::sync::{Arc, OnceLock};

use egui::epaint::text::VariationCoords;
use egui::{Color32, Context, FontData, FontDefinitions, FontFamily, FontId, FontTweak, Stroke, TextStyle, Visuals};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tokens {
    pub dark: bool,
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
    /// The accent (Preferences ▸ Accent color; [`BRAND`] by default) for solid surfaces.
    pub accent: Color32,
    /// A deeper shade of the accent for thin outlines, markers and fills under white text: at
    /// least 4.5:1 against white ([`ACCENT`] for the built-in green).
    pub accent_strong: Color32,
    pub accent_hover: Color32,
    pub accent_on: Color32,
    /// Foreground for Share and active tool buttons.
    pub tool_foreground: Color32,
    pub accent_text: Color32,
    /// A 1 px edge around accent-filled buttons, drawn when a custom accent is too close to the
    /// panel to show the button's shape (transparent otherwise).
    pub accent_edge: Color32,
    /// The translucent fill behind selected text.
    pub text_selection: Color32,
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
    /// Tab group colours, in the order of `figcraft_engine::tab_groups::COLORS`: at least 3:1
    /// against the tab bar and the tab in front.
    pub tab_groups: [Color32; 8],
}

/// FigCraft's brand green for solid surfaces.
pub const BRAND: Color32 = Color32::from_rgb(0x02, 0xDA, 0x96);
/// Contrast-safe green for thin selection outlines and white-on-green labels.
/// It reaches 4.5:1 on white and 3:1 on the dark canvas.
pub const ACCENT: Color32 = Color32::from_rgb(0x00, 0x87, 0x5F);
/// Ink on the bright green brand surface (white would not have enough contrast).
pub const ACCENT_ON: Color32 = Color32::from_rgb(0x07, 0x35, 0x2A);
/// Id of the canvas overlays' accent for this frame ([`set_canvas_page`]).
const CANVAS_ACCENT: &str = "figcraft-canvas-accent";

/// Remember the page colour the canvas shows. Its overlays (outlines, handles, arrows) take
/// whichever shade of the accent contrasts more with it: the bright one on a dark page, the deeper
/// one on a light page; one that still reads under 3:1 there (a black accent on a black page) is
/// lightened or deepened until it does.
pub fn set_canvas_page(ctx: &Context, page: Color32) {
    let t = Tokens::get(ctx);
    let pick = if c(t.accent).contrast(c(page)) > c(t.accent_strong).contrast(c(page)) { t.accent } else { t.accent_strong };
    ctx.data_mut(|d| {
        d.insert_temp(egui::Id::unique(CANVAS_ACCENT), readable(pick, page));
        d.insert_temp(egui::Id::unique(CANVAS_PAGE), page);
    });
}

/// Id of the page colour the canvas shows this frame ([`set_canvas_page`]).
const CANVAS_PAGE: &str = "figcraft-canvas-page";

/// The page colour the canvas shows ([`set_canvas_page`]); the theme's canvas before a page shows.
/// Markers and labels drawn on the page take the accent against it ([`accent_over`],
/// [`accent_fill`]).
pub fn canvas_page(ctx: &Context) -> Color32 {
    ctx.data(|d| d.get_temp(egui::Id::unique(CANVAS_PAGE))).unwrap_or_else(|| Tokens::get(ctx).canvas)
}

/// The accent as a fill with white on it (a selected label, a pin, a send button) drawn on
/// `ground`: the deeper shade ([`Tokens::accent_strong`], 4.5:1 under white), or the nearest
/// shade of it that also stands out from `ground` at 3:1 while white keeps 4.5:1 on it. On a
/// mid-dark ground (a dark field, a mid-grey page) no colour does both: white stays readable then.
pub fn accent_fill(t: &Tokens, ground: Color32) -> Color32 {
    highlight(t.accent_strong, ground, Color32::WHITE)
}

/// The least the accent's outlines and markers contrast with what they are drawn on (WCAG's 3:1
/// for graphical objects).
const MARK_CONTRAST: f32 = 3.0;

/// `x` (opaque), or the first shade of it toward white or black (whichever stands out more on
/// `ground`) that contrasts at least [`MARK_CONTRAST`] with `ground`.
fn readable(x: Color32, ground: Color32) -> Color32 {
    if ratio(x, ground) >= MARK_CONTRAST {
        return x;
    }
    let away = if ratio(Color32::WHITE, ground) >= ratio(Color32::BLACK, ground) { Color32::WHITE } else { Color32::BLACK };
    shade(x, away, |s| ratio(s, ground) >= MARK_CONTRAST)
}

/// A highlight fill for the hovered or keyboard-selected row of a menu on `ground` with `text` on
/// it: `x`, or the nearest shade of it toward white or black, that stands out from `ground` at
/// [`MARK_CONTRAST`] while `text` keeps 4.5:1 on it. The band can be narrow (white text on a near
/// black menu), so the steps are fine; failing every shade of `x`, the first grey that does.
fn highlight(x: Color32, ground: Color32, text: Color32) -> Color32 {
    let ok = |s: Color32| ratio(s, ground) >= MARK_CONTRAST && ratio(text, s) >= 4.5;
    let steps = |to: Color32| (0..=64).map(move |i| mix(x, to, i as f32 / 64.0));
    steps(Color32::WHITE).chain(steps(Color32::BLACK)).chain((0..=255u8).map(Color32::from_gray)).find(|s| ok(*s)).unwrap_or(x)
}

/// The accent for a selection outline or marker drawn on `ground` (a panel, a menu): the deeper
/// shade ([`Tokens::accent_strong`]), else the accent itself, whichever first reads at 3:1 there;
/// failing both, the one that stands out more, lightened or deepened until it does.
pub fn accent_over(t: &Tokens, ground: Color32) -> Color32 {
    [t.accent_strong, t.accent].into_iter().find(|x| ratio(*x, ground) >= MARK_CONTRAST).unwrap_or_else(|| {
        let best = if ratio(t.accent, ground) > ratio(t.accent_strong, ground) { t.accent } else { t.accent_strong };
        readable(best, ground)
    })
}

/// The accent for an outline or marker that crosses several `grounds` (a line drawn across the
/// edge of two fills): the deeper shade, else the accent itself, whichever first reads at 3:1 on
/// each; failing both, the deeper shade lightened or deepened until it does.
pub fn accent_over_all(t: &Tokens, grounds: &[Color32]) -> Color32 {
    let ok = |x: Color32| grounds.iter().all(|g| ratio(x, *g) >= MARK_CONTRAST);
    [t.accent_strong, t.accent].into_iter().find(|x| ok(*x)).unwrap_or_else(|| {
        let first = grounds.first().copied().unwrap_or(t.panel);
        let away = if ratio(Color32::WHITE, first) >= ratio(Color32::BLACK, first) { Color32::WHITE } else { Color32::BLACK };
        shade(t.accent_strong, away, ok)
    })
}

/// The accent for a mark that alone shows a state (a selection ring, a current-item dot, a
/// selected keyframe) on `ground`: the accent itself while it stands out there as well as the
/// built-in green does (the green always does), else the shade [`accent_over`] picks, so an
/// accent in the panel's own colour still shows.
pub fn accent_mark(t: &Tokens, ground: Color32) -> Color32 {
    if ratio(t.accent, ground) >= ratio(BRAND, ground).min(MARK_CONTRAST) { t.accent } else { accent_over(t, ground) }
}

/// A translucent tint of the accent (`k`: its opacity) for a bar or line drawn on `ground`: the
/// accent's own while, painted there, it stands off `ground` as far as the built-in green's tint
/// does (the green's always does), else the tint of a shade that does: the mark shade
/// ([`accent_mark`]), the focus colour, then black or white.
pub fn accent_tint(t: &Tokens, ground: Color32, k: f32) -> Color32 {
    let ground = Color32::from_rgb(ground.r(), ground.g(), ground.b());
    let step = |x: Color32| ratio(over(x.gamma_multiply(k), ground), ground);
    let want = step(BRAND).min(TINT_STEP);
    let toward = if ratio(Color32::BLACK, ground) > ratio(Color32::WHITE, ground) { Color32::BLACK } else { Color32::WHITE };
    [t.accent, accent_mark(t, ground), t.focus, toward].into_iter().find(|x| step(*x) >= want).unwrap_or(toward).gamma_multiply(k)
}

/// How far an accent tint ([`accent_tint`]) stands off its ground, at the least (contrast ratio).
const TINT_STEP: f32 = 1.2;

/// The ink of a glyph (a "+", a "−", a count) on a canvas handle filled with `fill` (an accent
/// shade): white or black, whichever contrasts more with it (at least 4.58:1 on any fill).
pub fn ink_on(fill: Color32) -> Color32 {
    let fill = Color32::from_rgb(fill.r(), fill.g(), fill.b());
    let (white, black) = (Color32::WHITE, Color32::BLACK);
    if ratio(white, fill) >= ratio(black, fill) { white } else { black }
}

/// Text ink on `bg` (opaque, as painted): `preferred` while it reads there at 4.5:1, else the
/// better of white and black ([`ink_on`]).
pub fn text_ink(preferred: Color32, bg: Color32) -> Color32 {
    if ratio(preferred, bg) >= 4.5 { preferred } else { ink_on(bg) }
}

/// A progress bar's fill on its `track`: the accent's deeper shade (the darker green by default)
/// while it shows there as well as that green does, else the shade [`accent_over`] picks.
pub fn progress(t: &Tokens, track: Color32) -> Color32 {
    if ratio(t.accent_strong, track) >= ratio(ACCENT, track).min(MARK_CONTRAST) { t.accent_strong } else { accent_over(t, track) }
}

/// The fill of a selected vector point or handle, drawn in the canvas accent `col` beside the white
/// fill of the unselected ones: `col` while it stands apart from white (the greens do), else a
/// deeper shade of it at 3:1 on white, so a white or near-white accent still tells them apart.
pub fn selected_point(col: Color32) -> Color32 {
    let col = Color32::from_rgb(col.r(), col.g(), col.b());
    if ratio(col, Color32::WHITE) >= POINT_STEP { col } else { shade(col, Color32::BLACK, |x| ratio(x, Color32::WHITE) >= MARK_CONTRAST) }
}

/// How far a selected point's fill stands from the white of an unselected one, at the least (the
/// bright green is 1.8:1).
const POINT_STEP: f32 = 1.5;

/// An accent fill that marks a state (an active tool, a checked box, a toggle that is on) or a
/// primary button at `r`, with [`Tokens::accent_edge`] around it so it keeps its shape when the
/// accent is the panel's own colour.
pub fn accent_box(painter: &egui::Painter, t: &Tokens, r: egui::Rect, corner: egui::CornerRadius, fill: Color32) {
    painter.rect_filled(r, corner, fill);
    painter.rect_stroke(r, corner, egui::Stroke::new(1.0, t.accent_edge), egui::StrokeKind::Inside);
}

/// `x` (opaque) as a document colour, for its contrast with another.
fn c(x: Color32) -> figcraft_color::Color {
    figcraft_color::Color::new(f32::from(x.r()) / 255.0, f32::from(x.g()) / 255.0, f32::from(x.b()) / 255.0, 1.0)
}

/// The accent for overlays drawn on the page ([`set_canvas_page`]); the deeper shade
/// ([`Tokens::accent_strong`]) before a page shows.
pub fn canvas_accent(ctx: &Context) -> Color32 {
    ctx.data(|d| d.get_temp(egui::Id::unique(CANVAS_ACCENT))).unwrap_or_else(|| Tokens::get(ctx).accent_strong)
}

/// A fill under white text: the accent's deeper shade stands in for the bright one, and any other
/// colour (the canvas accent lightened to show on a dark page) is deepened until white reads on
/// it at 4.5:1.
pub fn under_white(t: &Tokens, c: Color32) -> Color32 {
    let c = Color32::from_rgb(c.r(), c.g(), c.b());
    if c == t.accent { t.accent_strong } else { shade(c, Color32::BLACK, |x| ratio(Color32::WHITE, x) >= 4.5) }
}

/// The accent the preferences keep (`#RRGGBB`, `pref.accentColor`); empty or anything else: the
/// built-in green ([`BRAND`]).
pub fn accent_color(hex: &str) -> Color32 {
    let hex = hex.strip_prefix('#').unwrap_or(hex);
    let channel = |i: usize| hex.get(i..i + 2).and_then(|h| u8::from_str_radix(h, 16).ok());
    match (hex.len(), channel(0), channel(2), channel(4)) {
        (6, Some(r), Some(g), Some(b)) => Color32::from_rgb(r, g, b),
        _ => BRAND,
    }
}

/// `a` moved toward `b` by `k` (0: `a`, 1: `b`), opaque.
fn mix(a: Color32, b: Color32, k: f32) -> Color32 {
    let m = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * k).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

/// The first of the steps from `from` to `to` that is `ok` (`to` itself when none is). `to` is
/// black or white, or a colour `ok` accepts, so the result always reads.
fn shade(from: Color32, to: Color32, ok: impl Fn(Color32) -> bool) -> Color32 {
    (0..=20).map(|i| mix(from, to, i as f32 / 20.0)).find(|x| ok(*x)).unwrap_or(to)
}

/// `fill` (premultiplied, maybe translucent) painted over the opaque `bg`.
pub(crate) fn over(fill: Color32, bg: Color32) -> Color32 {
    let k = 1.0 - f32::from(fill.a()) / 255.0;
    let mix = |f: u8, b: u8| (f32::from(f) + f32::from(b) * k).round().min(255.0) as u8;
    Color32::from_rgb(mix(fill.r(), bg.r()), mix(fill.g(), bg.g()), mix(fill.b(), bg.b()))
}

/// The contrast ratio of two opaque colours.
pub(crate) fn ratio(a: Color32, b: Color32) -> f32 {
    c(a).contrast(c(b))
}

/// How strongly the selection highlight behind selected text shows the accent.
const SELECTION_TINT: f32 = 0.3;
/// How far a selected row (and a selected layer's child) stands off the panel, and the text
/// selection highlight off the panels and fields, at the least (contrast ratios).
const ROW_STEP: f32 = 1.06;
const CHILD_ROW_STEP: f32 = 1.03;
const SELECTION_STEP: f32 = 1.1;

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
            accent_strong: ACCENT,
            accent_hover: Color32::from_rgb(0x00, 0xAD, 0x78),
            accent_on: ACCENT_ON,
            tool_foreground: ACCENT_ON,
            // Darker green keeps links and labels legible on white and selected rows.
            accent_text: Color32::from_rgb(0x00, 0x7A, 0x56),
            accent_edge: Color32::TRANSPARENT,
            text_selection: BRAND.gamma_multiply(SELECTION_TINT),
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
            tab_groups: [
                Color32::from_rgb(0x6E, 0x6E, 0x6E),
                Color32::from_rgb(0x1F, 0x63, 0xD6),
                Color32::from_rgb(0x7A, 0x3F, 0xD8),
                Color32::from_rgb(0xC2, 0x28, 0x7A),
                Color32::from_rgb(0xC9, 0x30, 0x2C),
                Color32::from_rgb(0xB3, 0x54, 0x00),
                Color32::from_rgb(0x8A, 0x6D, 0x00),
                Color32::from_rgb(0x00, 0x87, 0x5F),
            ],
        }
    }

    pub fn dark() -> Self {
        Self {
            dark: true,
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
            accent_strong: ACCENT,
            accent_hover: Color32::from_rgb(0x52, 0xE9, 0xB7),
            accent_on: ACCENT_ON,
            tool_foreground: ACCENT_ON,
            accent_text: Color32::from_rgb(0x52, 0xE9, 0xB7),
            accent_edge: Color32::TRANSPARENT,
            text_selection: BRAND.gamma_multiply(SELECTION_TINT),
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
            tab_groups: [
                Color32::from_rgb(0xA0, 0xA0, 0xA0),
                Color32::from_rgb(0x6E, 0xA8, 0xFF),
                Color32::from_rgb(0xB8, 0x8C, 0xFF),
                Color32::from_rgb(0xFF, 0x7A, 0xB8),
                Color32::from_rgb(0xFF, 0x7A, 0x70),
                Color32::from_rgb(0xFF, 0xA2, 0x4D),
                Color32::from_rgb(0xF5, 0xD0, 0x4A),
                Color32::from_rgb(0x3D, 0xDC, 0x97),
            ],
        }
    }

    /// These tokens with `accent` (opaque) in place of the built-in green: each theme takes its own
    /// shades of it, chosen so that text, outlines and the focus ring keep their contrast
    /// ([`BRAND`]: the tokens as they are).
    pub fn with_accent(self, accent: Color32) -> Self {
        let base = Color32::from_rgb(accent.r(), accent.g(), accent.b());
        if base == BRAND {
            return self;
        }
        let (white, black) = (Color32::WHITE, Color32::BLACK);
        let mut t = self;
        t.accent = base;
        // Thin outlines and white labels: deep enough for 4.5:1 on white (the dark menus too).
        t.accent_strong = shade(base, black, |x| ratio(x, white) >= 4.5);
        t.menu_hover = highlight(t.accent_strong, self.menu, self.menu_text);
        // Ink on the accent (primary buttons, checked boxes): white, else a deep shade of it, at
        // 4.5:1; a mid-tone that neither reaches takes black or white, whichever reads better.
        let deep = mix(base, black, 0.75);
        let ink = |x: Color32| ratio(x, base) >= 4.5;
        t.accent_on = [white, deep].into_iter().find(|x| ink(*x)).unwrap_or(if ratio(white, base) >= ratio(black, base) { white } else { black });
        t.tool_foreground = t.accent_on;
        // Selected rows: a tint of the accent that keeps the dim and secondary text readable.
        let (ground, away) = if self.dark { (self.canvas, self.canvas) } else { (white, white) };
        let row = |k: f32| {
            shade(mix(ground, base, k), away, |x| {
                ratio(self.text_tertiary, x) >= 3.0 && ratio(self.text_secondary, x) >= 4.5 && ratio(self.text, x) >= 4.5
            })
        };
        (t.selected_row, t.selected_row_child) = if self.dark { (row(0.2), row(0.14)) } else { (row(0.12), row(0.06)) };
        // An accent close to the panel (white, the dark grey) tints the rows into it, and the row
        // is the Layers panel's only sign of the selection: such rows take a grey step off the
        // panel, in whichever direction keeps the text readable.
        let readable_row = |x: Color32| ratio(self.text_tertiary, x) >= 3.0 && ratio(self.text_secondary, x) >= 4.5 && ratio(self.text, x) >= 4.5;
        let apart = |x: Color32, step: f32| {
            if ratio(x, self.panel) >= step {
                return x;
            }
            [black, white]
                .into_iter()
                .flat_map(|to| (1..=40).map(move |i| mix(x, to, i as f32 * 0.01)))
                .find(|y| ratio(*y, self.panel) >= step && readable_row(*y))
                .unwrap_or(x)
        };
        t.selected_row = apart(t.selected_row, ROW_STEP);
        t.selected_row_child = apart(t.selected_row_child, CHILD_ROW_STEP);
        // The focus ring (and a focused field's border) at 3:1 on the panels, the canvas and the
        // fields.
        let toward = if self.dark { white } else { black };
        t.focus = shade(base, toward, |x| [self.panel, self.canvas, self.field, self.hover].iter().all(|g| ratio(x, *g) >= MARK_CONTRAST));
        // Selected text: a tint of the accent that shows on the panels and the fields and keeps
        // the text on it readable; an accent too close to them tints with a shade of it instead.
        let shows =
            |h: Color32| [self.panel, self.field].iter().all(|g| ratio(over(h, *g), *g) >= SELECTION_STEP && ratio(self.text, over(h, *g)) >= 4.5);
        t.text_selection = [base, t.accent_strong, t.focus, toward]
            .into_iter()
            .map(|x| x.gamma_multiply(SELECTION_TINT))
            .find(|h| shows(*h))
            .unwrap_or(toward.gamma_multiply(SELECTION_TINT));
        // Links and accent labels on the panels, the rows and the selection highlight.
        let grounds = [
            self.panel,
            self.field,
            self.hover,
            t.selected_row,
            t.selected_row_child,
            over(t.text_selection, self.panel),
            over(t.text_selection, self.field),
        ];
        t.accent_text = shade(base, toward, |x| grounds.iter().all(|g| ratio(x, *g) >= 4.5));
        // Primary buttons: an accent that sits as close to the panel as the built-in green or
        // closer takes a 1 px edge that reads on the panel, so the button keeps its shape.
        let edge = |x: Color32| ratio(x, self.panel) >= ratio(BRAND, self.panel).min(MARK_CONTRAST);
        t.accent_edge = if edge(base) { Color32::TRANSPARENT } else { accent_over(&t, self.panel) };
        // A hovered primary button: lighter in the dark theme, deeper in the light one; the other
        // way when that shows no change (black, white) or costs its label's contrast; failing
        // both, a step away from the label's colour, which only adds contrast.
        let (lighter, deeper) = (mix(base, white, 0.3), mix(base, black, 0.2));
        let ways = if self.dark { [lighter, deeper] } else { [deeper, lighter] };
        let away = if ratio(t.accent_on, white) > ratio(t.accent_on, black) { white } else { black };
        t.accent_hover = ways.into_iter().find(|x| *x != base && ratio(t.accent_on, *x) >= 4.5).unwrap_or_else(|| mix(base, away, 0.2));
        t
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
    v.selection.bg_fill = t.text_selection;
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
    v.widgets.inactive.bg_stroke = Stroke::NONE;
    v.widgets.hovered.bg_fill = t.hover;
    v.widgets.hovered.weak_bg_fill = t.hover;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, t.field_hover_border);
    v.widgets.active.bg_fill = t.pressed;
    v.widgets.active.weak_bg_fill = t.pressed;
    // A pressed or focused stock control's outline: on the panel and on the pressed fill alike.
    v.widgets.active.bg_stroke = Stroke::new(1.0, accent_over_all(&t, &[t.panel, t.pressed]));
    v.popup_shadow = egui::Shadow { offset: [0, 4], blur: 16, spread: 0, color: t.shadow };
    v.window_shadow = egui::Shadow { offset: [0, 8], blur: 24, spread: 0, color: t.shadow };
    // The caret sits in a focused field: the focus colour, which reads on the fields.
    v.text_cursor.stroke = Stroke::new(1.0, t.focus);
    // Every glyph starts on a whole pixel. egui otherwise draws each letter at one of four
    // quarter-pixel offsets, so a letter's stems land on one pixel column in one place and smear
    // over two in the next: a line of 11 px text reads ragged, worst as light text on the dark
    // theme at 100% scale.
    v.text_options.subpixel_binning = false;
    v
}

/// Draw `f` with the dark tokens and visuals: controls on the dark popovers (the style browser's
/// style editor), whichever theme the app shows.
pub fn on_dark<R>(ui: &mut egui::Ui, f: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let ctx = ui.ctx().clone();
    let saved = Tokens::get(&ctx);
    let dark = Tokens::dark().with_accent(saved.accent);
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

/// The weight of the semibold family (headings, titles) on a variable face: Figtree's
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
    let (mut regular, mut semi, mut primary_bytes) = (Vec::new(), Vec::new(), None);
    for family in ["Figtree", "Inter"] {
        let Some(r) = find(family, "Regular") else { continue };
        if primary_bytes.is_none() {
            primary_bytes = Some(r);
        }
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
    let mut key_symbol_keys: Vec<String> = Vec::new();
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
        // Pick shortcut-symbol faces in KEY_FAMILIES's own order so a broader script face
        // (e.g. DejaVu Sans, taken for Georgian/Armenian) cannot preempt Lucida Grande or
        // Segoe UI Symbol, sit them on the UI font's baseline rather than centering, scale
        // their cap height to match the primary UI font, and disable hinting so TrueType
        // hinting cannot lift ⌘ above ⌥ or letters.
        let primary_cap = primary_cap_ratio(primary_bytes);
        let mut key_taken = Vec::new();
        for (key, mut data) in key_symbol_fallbacks(&embedded, &mut key_taken) {
            let scale =
                key_taken.iter().find(|f| format!("system-{}-{}", f.family, f.style) == key).map_or(1.0, |f| key_symbol_scale(primary_cap, f));
            data.tweak.set_baseline_fallback(true);
            data.tweak.scale *= scale;
            data.tweak.hinting = Some(false);
            key_symbol_keys.push(key.clone());
            if let Some(pos) = extra.iter().position(|(k, _)| k == &key) {
                let (_, mut existing) = extra.remove(pos);
                existing.tweak.set_baseline_fallback(true);
                existing.tweak.scale *= scale;
                existing.tweak.hinting = Some(false);
                extra.push((key, existing));
            } else {
                extra.push((key, data));
            }
        }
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
                // Colour emoji ahead of egui's monochrome ones; key-symbol faces ahead of
                // `emoji-icon-font` (whose oversized ⌘ has negative sidebearings); the rest at the end.
                let at = if emoji_key.as_deref() == Some(key.as_str()) {
                    list.iter().position(|n| n == "NotoEmoji-Regular")
                } else if key_symbol_keys.iter().any(|k| k == &key) {
                    list.iter().position(|n| n == "emoji-icon-font")
                } else {
                    None
                };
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

/// Cap-height / em ratio of the leading UI font in `Proportional` (Figtree or Inter when
/// embedded via `craft-fonts`, read directly from the embedded bytes so a user-loaded face in
/// the global font database cannot skew UI scaling; else egui's bundled Ubuntu-Light whose OS/2
/// cap height is 693 / 1000 em).
fn primary_cap_ratio(primary_bytes: Option<&'static [u8]>) -> f32 {
    const UBUNTU_LIGHT_CAP_RATIO: f32 = 693.0 / 1000.0;
    primary_bytes
        .and_then(|bytes| figcraft_text::Face::from_bytes(figcraft_text::fontdb::FontBytes::Static(bytes), 0, None, None))
        .filter(|f| f.upem > 0.0 && f.cap_height > 0.0)
        .map_or(UBUNTU_LIGHT_CAP_RATIO, |f| (f.cap_height / f.upem) as f32)
}

/// Scale factor that matches a key-symbol fallback face's cap height to the primary UI font.
fn key_symbol_scale(primary_cap: f32, face: &figcraft_text::Face) -> f32 {
    if face.upem > 0.0 && face.cap_height > 0.0 {
        let ratio = primary_cap / (face.cap_height / face.upem) as f32;
        if ratio.is_finite() {
            return ratio.clamp(0.8, 1.25);
        }
    }
    1.0
}

/// System faces for the shortcut glyphs the UI's own fonts lack (egui's `emoji-icon-font` has
/// an oversized ⌘ with negative sidebearings, so these faces are inserted ahead of it);
/// `taken` as for [`system_fallbacks`].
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

/// Regular text for compact layer, action and tab labels.
pub(crate) fn compact_label_font() -> FontId {
    regular(11.0)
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
        let t = Tokens::light();
        assert_eq!(under_white(&t, BRAND), ACCENT);
        assert_eq!(under_white(&t, COMPONENT), COMPONENT);
    }

    #[test]
    fn disabled_and_selected_text_stay_readable_in_both_themes() {
        for t in [Tokens::light(), Tokens::dark()] {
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

    /// Custom accents at the edges: white (the light panel), black, the menus' and the dark
    /// panel's own colours, dark ones, a light one and a mid grey.
    const EDGE_ACCENTS: [Color32; 10] = [
        Color32::WHITE,
        Color32::BLACK,
        Color32::from_rgb(0x1E, 0x1E, 0x1E),
        Color32::from_rgb(0x2C, 0x2C, 0x2C),
        Color32::from_rgb(0x11, 0x11, 0x11),
        Color32::from_rgb(0x10, 0x18, 0x30),
        Color32::from_rgb(0x3A, 0x00, 0x00),
        Color32::from_rgb(0xFF, 0xFF, 0x00),
        Color32::from_rgb(0x00, 0x00, 0xFF),
        Color32::from_gray(0x80),
    ];

    #[test]
    fn canvas_overlays_read_on_any_page_whatever_the_accent() {
        let pages =
            [Color32::BLACK, Color32::WHITE, Color32::from_rgb(0x1E, 0x1E, 0x1E), Color32::from_rgb(0xF5, 0xF5, 0xF5), Color32::from_gray(0x80)];
        for base in [Tokens::light(), Tokens::dark()] {
            for accent in EDGE_ACCENTS.into_iter().chain([BRAND]) {
                let ctx = Context::default();
                apply(&ctx, base.with_accent(accent));
                for page in pages {
                    set_canvas_page(&ctx, page);
                    let mark = canvas_accent(&ctx);
                    assert!(ratio(mark, page) >= 3.0, "accent {accent:?}: outlines and handles {mark:?} on the page {page:?}");
                }
            }
        }
    }

    #[test]
    fn a_focused_field_draws_its_border_and_caret_in_a_colour_that_reads_on_it() {
        let field = egui::Rect::from_min_max(egui::pos2(20.0, 20.0), egui::pos2(140.0, 44.0));
        for base in [Tokens::light(), Tokens::dark()] {
            for accent in EDGE_ACCENTS.into_iter().chain([BRAND, accent_color("#0D99FF")]) {
                let t = base.with_accent(accent);
                let ctx = Context::default();
                apply(&ctx, t);
                let mut text = String::from("Hello");
                let mut shapes = Vec::new();
                for events in
                    [vec![], vec![egui::Event::PointerMoved(field.center())], press(field.center(), true), press(field.center(), false), vec![]]
                {
                    let input = egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0))),
                        events,
                        ..Default::default()
                    };
                    let mut out = ctx.run_ui(input, |ui| {
                        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(field));
                        crate::widgets::text_input(&mut child, egui::Id::unique("accent_field"), &mut text, 120.0, "");
                    });
                    out.textures_delta.clear();
                    shapes = out.shapes;
                }
                let what = format!("{} theme, accent {accent:?}", if t.dark { "dark" } else { "light" });
                let border = shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Rect(r) if r.rect == field && r.stroke.width > 0.0 => Some(r.stroke.color),
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("{what}: the focused field draws a border"));
                assert_eq!(border, t.focus, "{what}: the border is the focus colour");
                assert!(ratio(border, t.field) >= 3.0, "{what}: the border on the field");
                let caret = ctx.global_style().visuals.text_cursor.stroke.color;
                assert!(ratio(caret, t.field) >= 3.0, "{what}: the caret {caret:?} on the field");
            }
        }
    }

    fn press(at: egui::Pos2, pressed: bool) -> Vec<egui::Event> {
        vec![egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }]
    }

    #[test]
    fn any_accent_keeps_text_outlines_and_focus_readable_in_both_themes() {
        let presets = figcraft_engine::ACCENT_PRESETS.map(|(_, hex)| accent_color(hex));
        for base in [Tokens::light(), Tokens::dark()] {
            assert_eq!(base.with_accent(BRAND), base, "the built-in green leaves the tokens as they are");
            for accent in presets.into_iter().chain(EDGE_ACCENTS) {
                let t = base.with_accent(accent);
                let what = format!("{} theme, accent {accent:?}", if t.dark { "dark" } else { "light" });
                if accent != BRAND {
                    assert_eq!(t.accent, accent, "{what}: the accent itself fills solid surfaces");
                    assert_ne!(t.selected_row, base.selected_row, "{what}: selected rows take the accent");
                }
                assert!(ratio(t.accent_strong, Color32::WHITE) >= 4.5, "{what}: white labels on the deep shade");
                if accent != BRAND {
                    // A primary button's label, resting and hovered.
                    assert!(ratio(t.accent_on, t.accent) >= 4.5, "{what}: the label on a primary button");
                    assert!(ratio(t.accent_on, t.accent_hover) >= 4.5, "{what}: the label on a hovered primary button");
                    assert_ne!(t.accent_hover, t.accent, "{what}: hovering shows");
                }
                for g in [t.panel, t.field, t.hover, t.selected_row, t.selected_row_child] {
                    assert!(ratio(t.accent_text, g) >= 4.5, "{what}: accent text on {g:?}");
                }
                for g in [t.selected_row, t.selected_row_child] {
                    assert!(ratio(t.text_secondary, g) >= 4.5 && ratio(t.text_tertiary, g) >= 3.0, "{what}: text on the selected row {g:?}");
                }
                for g in [t.panel, t.canvas, t.field, t.hover] {
                    assert!(ratio(t.focus, g) >= 3.0, "{what}: the focus ring and a focused field's border on {g:?}");
                }
                let grounds = [t.panel, t.menu, t.field, t.hover, t.canvas, t.tab_bar, t.tab_active, t.selected_row, Color32::WHITE, Color32::BLACK];
                for g in grounds {
                    assert!(ratio(accent_over(&t, g), g) >= 3.0, "{what}: a selection outline or marker on {g:?}");
                }
                // A selected frame label, a comment pin, a send button: white on a fill that
                // stands out from the panel, the canvas or the page around it.
                let pages = [Color32::WHITE, Color32::from_rgb(0xF5, 0xF5, 0xF5), Color32::from_rgb(0x1E, 0x1E, 0x1E), Color32::BLACK];
                for g in [t.panel, t.canvas].into_iter().chain(pages) {
                    let fill = accent_fill(&t, g);
                    assert!(ratio(fill, g) >= 3.0, "{what}: the fill {fill:?} on {g:?}");
                    assert!(ratio(Color32::WHITE, fill) >= 4.5, "{what}: white on the fill {fill:?}");
                }
                // The hovered or keyboard-selected menu row: seen on the menu, its label readable.
                assert!(ratio(t.menu_hover, t.menu) >= 3.0, "{what}: the menu highlight {:?} on the menu", t.menu_hover);
                assert!(ratio(t.menu_text, t.menu_hover) >= 4.5, "{what}: a menu label on the highlight");
                let v = visuals(t);
                for bg in [t.panel, t.field] {
                    assert!(ratio(v.selection.stroke.color, over(v.selection.bg_fill, bg)) >= 3.0, "{what}: selected text");
                }
            }
        }
    }

    #[test]
    fn outlines_across_two_fills_read_on_both_whatever_the_accent() {
        let presets = figcraft_engine::ACCENT_PRESETS.map(|(_, hex)| accent_color(hex));
        for base in [Tokens::light(), Tokens::dark()] {
            for accent in [BRAND].into_iter().chain(presets).chain(EDGE_ACCENTS) {
                let t = base.with_accent(accent);
                let what = format!("{} theme, accent {accent:?}", if t.dark { "dark" } else { "light" });
                let v = visuals(t);
                // A pressed or focused stock button's outline, on the panel and on its own fill.
                for bg in [t.panel, t.pressed] {
                    assert!(ratio(v.widgets.active.bg_stroke.color, bg) >= 3.0, "{what}: a focused control's outline on {bg:?}");
                }
                // A line across the edge of several fills (a tab being dropped) reads on each.
                let fills = [t.tab_bar, t.tab_active, over(t.hover, t.tab_bar)];
                let line = accent_over_all(&t, &fills);
                assert!(fills.iter().all(|g| ratio(line, *g) >= 3.0), "{what}: a line across {fills:?}");
            }
        }
    }

    #[test]
    fn selections_and_primary_buttons_show_on_the_panel_whatever_the_accent() {
        let presets = figcraft_engine::ACCENT_PRESETS.map(|(_, hex)| accent_color(hex));
        for base in [Tokens::light(), Tokens::dark()] {
            // White, black, and the theme's own panel, field and hover colours.
            let matching = [base.panel, base.field, base.hover, base.bg];
            for accent in [BRAND].into_iter().chain(presets).chain(EDGE_ACCENTS).chain(matching) {
                let t = base.with_accent(accent);
                let what = format!("{} theme, accent {accent:?}", if t.dark { "dark" } else { "light" });
                // A selected layer, and its children, stand off the unselected rows.
                assert!(ratio(t.selected_row, t.panel) >= ROW_STEP, "{what}: the selected row {:?} on the panel", t.selected_row);
                assert!(ratio(t.selected_row_child, t.panel) >= CHILD_ROW_STEP, "{what}: a selected layer's child {:?}", t.selected_row_child);
                for g in [t.selected_row, t.selected_row_child] {
                    assert!(ratio(t.text, g) >= 4.5 && ratio(t.text_tertiary, g) >= 3.0, "{what}: text on the selected row {g:?}");
                }
                // Selected text: the highlight shows on the panel and the fields, its text reads.
                let v = visuals(t);
                for g in [t.panel, t.field] {
                    let lit = over(v.selection.bg_fill, g);
                    assert!(ratio(lit, g) >= SELECTION_STEP, "{what}: the text selection {lit:?} on {g:?}");
                    assert!(ratio(t.text, lit) >= 4.5, "{what}: text on the selection {lit:?}");
                }
                // A primary button: its fill, or else its edge, shows on the panel, and its label
                // reads on the fill.
                let fill_shows = ratio(t.accent, t.panel) >= ratio(BRAND, t.panel).min(MARK_CONTRAST);
                assert!(fill_shows || ratio(t.accent_edge, t.panel) >= MARK_CONTRAST, "{what}: the button's edge {:?}", t.accent_edge);
                assert!(ratio(t.accent_on, t.accent) >= 4.5 || accent == BRAND, "{what}: the button's label");
            }
        }
    }

    #[test]
    fn a_canvas_readout_keeps_white_text_readable_whatever_the_accent_and_page() {
        // A black accent on a mid-grey page: the outline is lightened to show on the page, the
        // readout under it is not.
        let ctx = Context::default();
        apply(&ctx, Tokens::light().with_accent(Color32::BLACK));
        let t = Tokens::get(&ctx);
        set_canvas_page(&ctx, Color32::from_rgb(0x50, 0x50, 0x50));
        let outline = canvas_accent(&ctx);
        assert!(ratio(outline, Color32::from_rgb(0x50, 0x50, 0x50)) >= MARK_CONTRAST, "the outline shows on the page");
        let fill = under_white(&t, outline);
        assert!(ratio(Color32::WHITE, fill) >= 4.5, "white on the readout {fill:?}");
        // Any accent, any page.
        let presets = figcraft_engine::ACCENT_PRESETS.map(|(_, hex)| accent_color(hex));
        let pages = [
            Color32::WHITE,
            Color32::from_rgb(0xF5, 0xF5, 0xF5),
            Color32::from_rgb(0x50, 0x50, 0x50),
            Color32::from_rgb(0x1E, 0x1E, 0x1E),
            Color32::BLACK,
        ];
        for base in [Tokens::light(), Tokens::dark()] {
            for accent in presets.into_iter().chain(EDGE_ACCENTS) {
                apply(&ctx, base.with_accent(accent));
                let t = Tokens::get(&ctx);
                for page in pages {
                    set_canvas_page(&ctx, page);
                    let fill = under_white(&t, canvas_accent(&ctx));
                    assert!(ratio(Color32::WHITE, fill) >= 4.5, "accent {accent:?} on {page:?}: white on {fill:?}");
                }
            }
        }
    }

    #[test]
    fn state_marks_show_on_their_ground_and_the_green_keeps_its_own() {
        let presets = figcraft_engine::ACCENT_PRESETS.map(|(_, hex)| accent_color(hex));
        for base in [Tokens::light(), Tokens::dark()] {
            for g in [base.panel, base.field, base.selected_row] {
                assert_eq!(accent_mark(&base, g), BRAND, "the built-in green draws its marks as before");
            }
            let matching = [base.panel, base.field, base.hover, base.bg];
            for accent in presets.into_iter().chain(EDGE_ACCENTS).chain(matching) {
                let t = base.with_accent(accent);
                for g in [t.panel, t.field, t.selected_row] {
                    let m = accent_mark(&t, g);
                    assert!(ratio(m, g) >= ratio(BRAND, g).min(MARK_CONTRAST), "accent {accent:?}: the mark {m:?} on {g:?}");
                }
            }
        }
    }

    #[test]
    fn selected_vector_points_stand_apart_from_the_white_ones_whatever_the_accent() {
        // The greens draw as before.
        assert_eq!(selected_point(BRAND), BRAND);
        assert_eq!(selected_point(ACCENT), ACCENT);
        let ctx = Context::default();
        let presets = figcraft_engine::ACCENT_PRESETS.map(|(_, hex)| accent_color(hex));
        let near_white = [Color32::from_rgb(0xF5, 0xF5, 0xF5), Color32::from_rgb(0xEE, 0xFF, 0xEE)];
        let pages = [
            Color32::WHITE,
            Color32::from_rgb(0xF5, 0xF5, 0xF5),
            Color32::from_rgb(0x50, 0x50, 0x50),
            Color32::from_rgb(0x1E, 0x1E, 0x1E),
            Color32::BLACK,
        ];
        for base in [Tokens::light(), Tokens::dark()] {
            for accent in presets.into_iter().chain(EDGE_ACCENTS).chain(near_white) {
                apply(&ctx, base.with_accent(accent));
                for page in pages {
                    set_canvas_page(&ctx, page);
                    let on = selected_point(canvas_accent(&ctx));
                    assert!(ratio(on, Color32::WHITE) >= POINT_STEP, "accent {accent:?} on {page:?}: a selected point {on:?} beside a white one");
                }
            }
        }
    }

    #[test]
    fn accent_tints_show_on_their_ground_and_the_green_keeps_its_own() {
        let presets = figcraft_engine::ACCENT_PRESETS.map(|(_, hex)| accent_color(hex));
        for base in [Tokens::light(), Tokens::dark()] {
            for k in [0.35, 0.45] {
                assert_eq!(accent_tint(&base, base.panel, k), BRAND.gamma_multiply(k), "the green's tint as before");
                for accent in presets.into_iter().chain(EDGE_ACCENTS).chain([base.panel, base.field, base.hover, base.bg]) {
                    let t = base.with_accent(accent);
                    let lit = over(accent_tint(&t, t.panel, k), t.panel);
                    let want = ratio(over(BRAND.gamma_multiply(k), t.panel), t.panel).min(TINT_STEP);
                    assert!(ratio(lit, t.panel) >= want, "accent {accent:?} at {k}: the tint {lit:?} on the panel");
                }
            }
        }
    }

    #[test]
    fn a_timeline_clip_label_reads_on_its_tinted_bar_with_every_preset() {
        let presets = figcraft_engine::ACCENT_PRESETS.map(|(_, hex)| accent_color(hex));
        for base in [Tokens::light(), Tokens::dark()] {
            for accent in presets.into_iter().chain(EDGE_ACCENTS) {
                let t = base.with_accent(accent);
                // As motion::timeline paints a clip: its label on a 36 % tint over the panel.
                let bg = over(accent_tint(&t, t.panel, 0.36), t.panel);
                let ink = text_ink(t.accent_on, bg);
                assert!(ratio(ink, bg) >= 4.5, "dark {} accent {accent:?}: {ink:?} on {bg:?}", t.dark);
            }
        }
    }

    #[test]
    fn glyphs_on_accent_handles_read_whatever_the_accent() {
        let ctx = Context::default();
        let presets = figcraft_engine::ACCENT_PRESETS.map(|(_, hex)| accent_color(hex));
        let light = [Color32::from_rgb(0xF5, 0xF5, 0xF5), Color32::from_rgb(0xEE, 0xFF, 0xEE), Color32::from_rgb(0xFF, 0xFF, 0x00)];
        let pages = [Color32::WHITE, Color32::from_rgb(0x50, 0x50, 0x50), Color32::from_rgb(0x1E, 0x1E, 0x1E), Color32::BLACK];
        for base in [Tokens::light(), Tokens::dark()] {
            for accent in presets.into_iter().chain(EDGE_ACCENTS).chain(light) {
                apply(&ctx, base.with_accent(accent));
                for page in pages {
                    set_canvas_page(&ctx, page);
                    let fill = canvas_accent(&ctx);
                    let ink = ink_on(fill);
                    assert!(ratio(ink, fill) >= 4.5, "accent {accent:?} on {page:?}: {ink:?} on {fill:?}");
                }
            }
        }
    }

    #[test]
    fn a_progress_bar_shows_on_its_track_and_the_green_keeps_its_shade() {
        for base in [Tokens::light(), Tokens::dark()] {
            assert_eq!(progress(&base, base.hover), ACCENT, "the darker green as before");
            let presets = figcraft_engine::ACCENT_PRESETS.map(|(_, hex)| accent_color(hex));
            for accent in presets.into_iter().chain(EDGE_ACCENTS).chain([base.hover, base.panel]) {
                let t = base.with_accent(accent);
                let p = progress(&t, t.hover);
                assert!(ratio(p, t.hover) >= ratio(ACCENT, t.hover).min(MARK_CONTRAST), "accent {accent:?}: the bar {p:?} on its track");
            }
        }
    }

    /// The strokes of the shapes a frame drew.
    fn strokes(out: &egui::FullOutput) -> Vec<Color32> {
        out.shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.stroke.width > 0.0 => Some(r.stroke.color),
                egui::Shape::Circle(c) if c.stroke.width > 0.0 => Some(c.stroke.color),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn an_active_tool_and_checked_controls_in_the_panel_colour_keep_an_edge_that_reads() {
        for base in [Tokens::light(), Tokens::dark()] {
            let t = base.with_accent(base.panel);
            let ctx = Context::default();
            ctx.data_mut(|d| d.insert_temp(tokens_id(), t));
            let r = egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(32.0, 32.0));
            for control in 0..3 {
                let mut out = ctx.run_ui(egui::RawInput::default(), |ui| match control {
                    0 => {
                        crate::toolbar::tool_cell(ui, &t, r, "tool", crate::icons::Icon::Frame, true, "Frame");
                    }
                    1 => {
                        crate::widgets::checkbox_tri(ui, Some(true), "Clip content");
                    }
                    _ => {
                        crate::widgets::radio(ui, true, "Fixed");
                    }
                });
                out.textures_delta.clear();
                let what = format!("{} theme, control {control}", if t.dark { "dark" } else { "light" });
                assert!(strokes(&out).iter().any(|e| ratio(*e, t.panel) >= MARK_CONTRAST), "{what}: no edge reads on the panel");
            }
        }
    }

    #[test]
    fn a_primary_button_in_the_panel_colour_draws_an_edge_that_reads() {
        for base in [Tokens::light(), Tokens::dark()] {
            let t = base.with_accent(base.panel);
            let ctx = Context::default();
            ctx.data_mut(|d| d.insert_temp(tokens_id(), t));
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                crate::widgets::button(ui, "Export", true, true);
            });
            out.textures_delta.clear();
            let edges = out.shapes.iter().filter_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.stroke.width > 0.0 => Some(r.stroke.color),
                _ => None,
            });
            assert!(edges.into_iter().any(|e| ratio(e, t.panel) >= MARK_CONTRAST), "{}: the edge of a panel-coloured button", t.dark);
        }
    }

    #[test]
    fn a_saved_accent_reads_back_and_anything_else_is_the_green() {
        assert_eq!(accent_color("#0D99FF"), Color32::from_rgb(0x0D, 0x99, 0xFF));
        for junk in ["", "#12345", "#GGGGGG", "0D99FF00", "é9FF00", "#0D99F"] {
            assert_eq!(accent_color(junk), BRAND, "{junk:?}");
        }
        // On the canvas, a custom accent still picks the shade that stands out on the page.
        let ctx = Context::default();
        apply(&ctx, Tokens::light().with_accent(accent_color("#0D99FF")));
        let t = Tokens::get(&ctx);
        set_canvas_page(&ctx, Color32::WHITE);
        assert_eq!(canvas_accent(&ctx), t.accent_strong);
        set_canvas_page(&ctx, Color32::from_rgb(0x1E, 0x1E, 0x1E));
        assert_eq!(canvas_accent(&ctx), t.accent);
        assert_eq!(under_white(&t, t.accent), t.accent_strong);
    }

    #[test]
    fn dark_theme_labels_and_icons_stand_out() {
        let t = Tokens::dark();
        // Secondary labels and icons reach AAA on every surface they sit on, and stay a step
        // below primary text so the hierarchy still reads.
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
    fn mac_shortcut_glyphs_use_system_face_with_spacing() {
        figcraft_text::scan_system_fonts();
        let init = |defs: Option<FontDefinitions>| {
            let ctx = Context::default();
            match defs {
                Some(fonts) => craft_ui::fonts::load(&ctx, fonts),
                None => install_fonts(&ctx, true, 0),
            }
            let input =
                egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(100.0, 100.0))), ..Default::default() };
            ctx.run_ui(input, |_| {}).textures_delta.clear();
            ctx
        };
        let embedded_has = |c: char| {
            ["Figtree", "Inter"]
                .into_iter()
                .filter_map(|fam| figcraft_text::CRAFT_FONTS.iter().find(|f| f.family == fam && f.style == "Regular"))
                .filter_map(|f| figcraft_text::Face::from_bytes(figcraft_text::fontdb::FontBytes::Static(f.bytes), 0, None, None))
                .any(|f| f.has_char(c))
        };
        let embedded_covers_shortcut = embedded_has('⌥') && embedded_has('⌘');
        let mut key_taken = Vec::new();
        if !embedded_covers_shortcut {
            let _ = key_symbol_fallbacks(&embedded_has, &mut key_taken);
        }
        let selected = key_taken.iter().find(|f| f.has_char('⌥') && f.has_char('⌘')).cloned();
        if !embedded_covers_shortcut && selected.is_none() {
            eprintln!("no system face here draws both ⌥ and ⌘; skipping");
            return;
        }
        let ctx_sys = init(None);
        // Default egui fonts always draw ⌘ from `emoji-icon-font`, even when `craft-fonts` embeds Inter.
        let ctx_emoji = init(Some(FontDefinitions::default()));
        let primary_bytes = ["Figtree", "Inter"]
            .into_iter()
            .find_map(|fam| figcraft_text::CRAFT_FONTS.iter().find(|f| f.family == fam && f.style == "Regular").map(|f| f.bytes));
        let expected_cap = primary_cap_ratio(primary_bytes);
        if let Some(ref preferred) = selected {
            let pref_key = format!("system-{}-{}", preferred.family, preferred.style);
            ctx_sys.fonts(|f| {
                let defs = f.definitions();
                for fam in [FontFamily::Proportional, FontFamily::Name("semibold".into())] {
                    let chain = defs.families.get(&fam).expect("font family chain");
                    let pref_pos = chain.iter().position(|n| n == &pref_key).expect("preferred key-symbol face is installed");
                    let emoji_pos = chain.iter().position(|n| n == "emoji-icon-font").expect("emoji-icon-font is installed");
                    assert!(pref_pos < emoji_pos, "{fam:?}: {pref_key} ({pref_pos}) precedes emoji-icon-font ({emoji_pos})");
                }
                let data = defs.font_data.get(&pref_key).expect("preferred key-symbol font data");
                assert_eq!(data.tweak.hinting, Some(false), "{pref_key} disables hinting so TrueType hinting does not lift ⌘");
                let expected_scale = key_symbol_scale(expected_cap, preferred);
                assert!(
                    (data.tweak.scale - expected_scale).abs() <= 1e-4,
                    "key-symbol scale {} matches expected cap-height scale {expected_scale}",
                    data.tweak.scale
                );
            });
            if preferred.family == "Lucida Grande" {
                ctx_sys.fonts_mut(|f| {
                    let g = f.layout_no_wrap("⌥⌘K".into(), regular(64.0), Color32::WHITE);
                    let [opt, _, k] = g.rows[0].row.glyphs.as_slice() else {
                        panic!("expected 3 glyphs for ⌥⌘K, got {}", g.rows[0].row.glyphs.len());
                    };
                    let opt_top = opt.pos.y + opt.uv_rect.offset.y;
                    let k_top = k.pos.y + k.uv_rect.offset.y;
                    assert!((opt_top - k_top).abs() <= 1.0, "⌥ top ({opt_top}) aligns with K top ({k_top}) at 64 pt");
                });
            }
        }
        for font in [regular(11.0), semibold(11.0)] {
            ctx_sys.fonts_mut(|f| {
                let g = f.layout_no_wrap("⌥⌘K".into(), font.clone(), Color32::WHITE);
                let [opt, cmd, k] = g.rows[0].row.glyphs.as_slice() else {
                    panic!("expected 3 glyphs for ⌥⌘K, got {}", g.rows[0].row.glyphs.len());
                };
                assert_eq!(opt.font_face_ascent, cmd.font_face_ascent, "{font:?}: ⌥ and ⌘ share the same face ascent");
                assert_eq!(opt.font_face_height, cmd.font_face_height, "{font:?}: ⌥ and ⌘ share the same face height");
                assert_eq!(opt.pos.y, cmd.pos.y, "{font:?}: ⌥ and ⌘ share the same baseline");
                if selected.is_some() {
                    assert_eq!(opt.pos.y, k.pos.y, "{font:?}: ⌥ shares baseline with K");
                    assert_eq!(cmd.pos.y, k.pos.y, "{font:?}: ⌘ shares baseline with K");
                }
            });
        }
        let bounds = |g: &egui::epaint::text::Glyph| {
            let left = g.pos.x + g.uv_rect.offset.x;
            (left, left + g.uv_rect.size.x)
        };
        let sidebearings = |g: &egui::epaint::text::Glyph| (g.uv_rect.offset.x, g.advance_width - (g.uv_rect.offset.x + g.uv_rect.size.x));
        // Measure rasterized uv_rect spacing at 32 pt to avoid 1 px `control_box().expand()` rounding
        // noise at 1x scale while exercising the exact same fallback chain.
        for font in [regular(32.0), semibold(32.0)] {
            let emoji_cmd = ctx_emoji.fonts_mut(|f| {
                let g = f.layout_no_wrap("⌘".into(), FontId::proportional(32.0), Color32::WHITE);
                g.rows[0].row.glyphs[0]
            });
            let (emoji_cmd_lsb, emoji_cmd_rsb) = sidebearings(&emoji_cmd);
            ctx_sys.fonts_mut(|f| {
                let g = f.layout_no_wrap("⌥⌘K".into(), font.clone(), Color32::WHITE);
                let [opt, cmd, k] = g.rows[0].row.glyphs.as_slice() else {
                    panic!("expected 3 glyphs for ⌥⌘K, got {}", g.rows[0].row.glyphs.len());
                };
                let (cmd_lsb, cmd_rsb) = sidebearings(cmd);
                assert!(cmd_lsb > 0.0 && cmd_rsb > 0.0, "{font:?}: ⌘ has positive sidebearings ({cmd_lsb}, {cmd_rsb})");
                assert!(
                    cmd_lsb > emoji_cmd_lsb && cmd_rsb > emoji_cmd_rsb,
                    "{font:?}: ⌘ has wider sidebearings ({cmd_lsb}, {cmd_rsb}) than emoji-icon-font ({emoji_cmd_lsb}, {emoji_cmd_rsb})"
                );
                let (_, opt_right) = bounds(opt);
                let (cmd_left, cmd_right) = bounds(cmd);
                let (k_left, _) = bounds(k);
                assert!(cmd_left > opt_right, "{font:?}: ⌘ ({cmd_left}) sits clear of ⌥ ({opt_right})");
                assert!(k_left > cmd_right, "{font:?}: K ({k_left}) sits clear of ⌘ ({cmd_right})");
            });
        }
    }

    /// A letter is drawn from the same pixels wherever it falls on a line, in both themes: its stems
    /// are as sharp at the end of a label as at the start, not smeared over two pixel columns there.
    #[test]
    fn a_letter_looks_the_same_wherever_it_falls_on_a_line() {
        for t in [Tokens::light(), Tokens::dark()] {
            let ctx = Context::default();
            install_fonts(&ctx, false, 0);
            apply(&ctx, t);
            let input =
                egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 100.0))), ..Default::default() };
            ctx.run_ui(input.clone(), |_| {}).textures_delta.clear();
            // Forty letters at a size whose advance is not a whole pixel, so they fall at many
            // fractions of a pixel along the line.
            let mut out = ctx.run_ui(input, |ui| {
                ui.painter().text(egui::pos2(0.0, 0.0), egui::Align2::LEFT_TOP, "l".repeat(40), regular(11.0), Color32::WHITE);
            });
            out.textures_delta.clear();
            let text: Vec<_> = out.shapes.into_iter().filter(|s| matches!(s.shape, egui::Shape::Text(_))).collect();
            let mut glyphs = 0;
            let mut drawn = std::collections::HashSet::new();
            for p in ctx.tessellate(text, 1.0) {
                let egui::epaint::Primitive::Mesh(mesh) = p.primitive else { continue };
                for quad in mesh.vertices.chunks_exact(4) {
                    glyphs += 1;
                    drawn.insert((quad[0].uv.x.to_bits(), quad[0].uv.y.to_bits()));
                }
            }
            let theme = if t.dark { "dark" } else { "light" };
            assert_eq!(glyphs, 40, "{theme}: every letter is drawn");
            assert_eq!(drawn.len(), 1, "{theme}: the same letter comes from one image in the font atlas");
        }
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
