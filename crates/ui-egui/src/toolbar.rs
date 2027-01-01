//! The floating bottom toolbar (UI3): tool groups with flyouts, comments, actions.

use crate::controls::EditorUi as _;
use egui::{Align2, Color32, CornerRadius, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use figcraft_engine::ToolId;
use figcraft_engine::vectoredit::VTool;
use serde_json::json;

use crate::FigApp;
use crate::a11y::{self, Nav, Region, Tip};
use crate::i18n::{tr, tr_noop, trf};
use crate::icons::{self, Icon};
use crate::theme::{Tokens, regular};

/// Every mark in the toolbar row is painted in a box this size, so they share one optical size
/// and one stroke width (#737, #738).
const GLYPH: f32 = 18.0;
/// The flyout carets: smaller than the marks, but on a box whose stroke rounds to the same width
/// as theirs at 1×, 1.5× and 2× (a 10-point box drew them one physical pixel thinner).
const CARET: f32 = 14.0;
/// A flyout caret's button: wide enough to hit, a little clear of its tool's (#988).
const FLYOUT_W: f32 = 16.0;
const FLYOUT_GAP: f32 = 2.0;

// The pill's grid: every state of it (the tools, the vector and shape builder ones) is laid out on
// one 32 pt cell, PAD in from its ends and GAP between its top-level items. Parts (the tools and a
// badge, a hint or Done) are set apart by space alone, no line (#543).
/// A toolbar button's size: the cell everything in the pill is placed on.
const TOOL_CELL: f32 = 32.0;
/// The pill's left and right padding.
const PAD: f32 = 8.0;
/// Between the pill's top-level items.
const GAP: f32 = 8.0;
/// The extra space between two parts of a pill (with a GAP after it).
const DIVIDER: f32 = 1.0;
/// The mode switcher's marks: smaller than the tools' (13–14 pt).
const MODE_GLYPH: f32 = 14.0;

/// Where a pill's items go: laid out from its start edge, its left, and mirrored across the pill
/// in a right-to-left window, so the first tool is at its right end.
#[derive(Clone, Copy)]
struct Row {
    pill: Rect,
    rtl: bool,
}

impl Row {
    fn new(app: &FigApp, pill: Rect) -> Row {
        Row { pill, rtl: app.ui.mirrored }
    }
    /// `r`, laid out from the pill's left, where it goes on screen.
    fn place(self, r: Rect) -> Rect {
        crate::widgets::flip_rect(self.rtl, self.pill, r)
    }
}

/// A flyout `w` wide over the button `anchor`: its left edge on the button's, or mirrored its right
/// edge on the button's, opening over the tools that follow.
fn flyout_x(anchor: Rect, w: f32, rtl: bool) -> f32 {
    if rtl { anchor.max.x - w } else { anchor.min.x }
}

/// `GLYPH`'s box centred in `r`.
fn glyph_rect(r: Rect) -> Rect {
    Rect::from_center_size(r.center(), vec2(GLYPH, GLYPH))
}

pub(crate) struct Group {
    key: &'static str,
    /// The flyout button's name for screen readers.
    name: &'static str,
    tools: &'static [(ToolId, Icon)],
    /// What a one-tool group's flyout offers instead of tools (boards: colours, shapes, stamps).
    options: Options,
    /// Drawn as a picture of its tool standing in the pill (Draw mode's Pen and Pencil).
    stand: bool,
}

/// The choices a board tool's flyout shows.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Options {
    None,
    Colors,
    Shapes,
    Stamps,
    Tapes,
}

impl Group {
    const fn tools(key: &'static str, name: &'static str, tools: &'static [(ToolId, Icon)]) -> Group {
        Group { key, name, tools, options: Options::None, stand: false }
    }
    /// A one-tool group drawn as its tool standing in the pill, its point up.
    const fn standing(key: &'static str, name: &'static str, tools: &'static [(ToolId, Icon)]) -> Group {
        Group { key, name, tools, options: Options::None, stand: true }
    }
    fn has_flyout(&self) -> bool {
        self.tools.len() > 1 || self.options != Options::None
    }
}

const MOVE: Group =
    Group::tools("move", tr_noop("Move tools"), &[(ToolId::Move, Icon::Move), (ToolId::Hand, Icon::Hand), (ToolId::Scale, Icon::Scale)]);
const FRAME: Group =
    Group::tools("frame", tr_noop("Frame tools"), &[(ToolId::Frame, Icon::Frame), (ToolId::Section, Icon::Section), (ToolId::Slice, Icon::Slice)]);
const SHAPE: Group = Group::tools(
    "shape",
    tr_noop("Shape tools"),
    &[
        (ToolId::Rectangle, Icon::Rectangle),
        (ToolId::Line, Icon::Line),
        (ToolId::Arrow, Icon::Arrow),
        (ToolId::Ellipse, Icon::Ellipse),
        (ToolId::Polygon, Icon::Polygon),
        (ToolId::Star, Icon::Star),
    ],
);
const TEXT: Group =
    Group::tools("text", tr_noop("Text"), &[(ToolId::Text, Icon::Text), (ToolId::TextOnPath, Icon::TextOnPath), (ToolId::Document, Icon::Page)]);
const COMMENT: Group = Group::tools("comment", tr_noop("Comment"), &[(ToolId::Comment, Icon::Comment)]);
const PEN: Group = Group::tools(
    "pen",
    tr_noop("Drawing tools"),
    &[(ToolId::Pen, Icon::Pen), (ToolId::Pencil, Icon::Pencil), (ToolId::ShapeBuilder, Icon::ShapeBuilder)],
);

const GROUPS: &[Group] = &[MOVE, FRAME, SHAPE, PEN, TEXT, COMMENT];

/// Developer Mode's toolbar: the design file's, with the Annotation tool after Comment.
const DEV_GROUPS: &[Group] =
    &[MOVE, FRAME, SHAPE, PEN, TEXT, COMMENT, Group::tools("annotation", tr_noop("Annotation"), &[(ToolId::Annotation, Icon::Annotate)])];

/// Draw mode's toolbar: the drawing tools each a button of their own right after Move, one click
/// apart instead of behind a flyout, drawn as the tools themselves standing in the pill.
const DRAW_GROUPS: &[Group] = &[
    MOVE,
    Group::standing("draw_pen", tr_noop("Pen"), &[(ToolId::Pen, Icon::Pen)]),
    Group::standing("draw_pencil", tr_noop("Pencil"), &[(ToolId::Pencil, Icon::Pencil)]),
    FRAME,
    SHAPE,
    TEXT,
    COMMENT,
];

/// A board's toolbar: moving around, ink, stickies, shapes, connectors, text and code, sections, stamps.
const BOARD_GROUPS: &[Group] = &[
    Group::tools("bmove", tr_noop("Move tools"), &[(ToolId::Move, Icon::Move), (ToolId::Hand, Icon::Hand)]),
    Group::tools(
        "ink",
        tr_noop("Drawing tools"),
        &[(ToolId::Marker, Icon::Marker), (ToolId::Highlighter, Icon::Highlighter), (ToolId::Eraser, Icon::Eraser), (ToolId::InkLasso, Icon::Lasso)],
    ),
    Group { key: "sticky", name: tr_noop("Sticky note colors"), tools: &[(ToolId::Sticky, Icon::Board)], options: Options::Colors, stand: false },
    Group {
        key: "bshape",
        name: tr_noop("Shapes"),
        tools: &[(ToolId::BoardShape, Icon::Shapes), (ToolId::MindMap, Icon::MindMap)],
        options: Options::Shapes,
        stand: false,
    },
    Group::tools("connector", tr_noop("Connector"), &[(ToolId::Connector, Icon::Connector)]),
    // Its own key: a design file's text group remembers other tools.
    Group::tools("btext", tr_noop("Text tools"), &[(ToolId::Text, Icon::Text), (ToolId::CodeBlock, Icon::Code)]),
    Group::tools("section", tr_noop("Section"), &[(ToolId::Section, Icon::Section)]),
    Group { key: "stamp", name: tr_noop("Stamps"), tools: &[(ToolId::Stamp, Icon::Stamp)], options: Options::Stamps, stand: false },
    Group { key: "tape", name: tr_noop("Washi tape patterns"), tools: &[(ToolId::Tape, Icon::Tape)], options: Options::Tapes, stand: false },
    Group::tools("comment", tr_noop("Comment"), &[(ToolId::Comment, Icon::Comment)]),
];

/// Return the last tool index remembered for a toolbar group, falling back to `default`.
fn remembered(ui: &Ui, key: &str, default: ToolId) -> ToolId {
    ui.data(|d| d.get_temp::<u8>(egui::Id::unique(("tb_last", key)))).and_then(|i| ToolId::ALL.get(i as usize).copied()).unwrap_or(default)
}

/// The pill the toolbar shows. Taken once a frame, before the sidebars make room for it, so they and
/// the toolbar agree on it even when the canvas changes the mode under it (a double-click that ends
/// vector edit): the new pill shows the next frame.
#[derive(Clone, Copy)]
pub(crate) enum Kind {
    /// A file you can't edit now (view only, or on its way to a server), and why: moving around only.
    ViewOnly(&'static str),
    /// Vector edit mode swaps the tools for the edit tools, with the one in use.
    Edit(VTool),
    /// So does the shape builder, for its merge/remove modes.
    Builder,
    /// The main tools: these groups, and whether the file is a board.
    Main(&'static [Group], bool),
}

/// The pill the toolbar shows for the app as it is now.
pub(crate) fn kind(app: &FigApp) -> Kind {
    if let Some(why) = app.session.active_read_only() {
        Kind::ViewOnly(why)
    } else if let Some(tool) = app.session.ds().ok().and_then(|d| d.vector_edit.as_ref()).map(|v| v.tool) {
        Kind::Edit(tool)
    } else if app.session.tool.tool == ToolId::ShapeBuilder {
        Kind::Builder
    } else {
        let board = app.session.doc().is_ok_and(figcraft_engine::board::is_board);
        Kind::Main(groups_for(app, board), board)
    }
}

/// Whether `drawn` is still the pill for the app as it is now.
fn current(app: &FigApp, drawn: Kind) -> bool {
    match (drawn, kind(app)) {
        (Kind::ViewOnly(a), Kind::ViewOnly(b)) => a == b,
        (Kind::Edit(a), Kind::Edit(b)) => a == b,
        (Kind::Builder, Kind::Builder) => true,
        (Kind::Main(a, x), Kind::Main(b, y)) => std::ptr::eq(a, b) && x == y,
        _ => false,
    }
}

/// Draws the pill `kind` (the frame's [`kind`]), and another frame when the app has moved on from it.
pub(crate) fn show(app: &mut FigApp, ui: &mut Ui, kind: Kind) {
    let t = Tokens::get(ui.ctx());
    let canvas = app.canvas.rect;
    app.ui.actions_rect = None;
    match kind {
        Kind::ViewOnly(why) => view_only_toolbar(app, ui, why),
        Kind::Edit(tool) => edit_toolbar(app, ui, tool),
        Kind::Builder => builder_toolbar(app, ui),
        Kind::Main(groups, board) => main_toolbar(app, ui, canvas, &t, groups, board),
    }
    if !current(app, kind) {
        ui.ctx().request_repaint();
    }
}

/// How wide the pill `kind` asks to be, measured before it draws.
fn width(kind: Kind, app: &FigApp, ctx: &egui::Context) -> f32 {
    match kind {
        Kind::ViewOnly(why) => {
            let (tools, label, _) = view_only_parts(why);
            view_only_width(tools.len(), badge_text(ctx, label).size().x)
        }
        Kind::Edit(_) => edit_width(),
        Kind::Builder => builder_width(builder_hint(ctx, app).size().x),
        Kind::Main(groups, board) => main_width(groups, board),
    }
}

/// Whether the toolbar is in Draw mode: chosen in the mode switcher, and only while designing.
fn drawing(app: &FigApp) -> bool {
    app.ui.draw_mode && app.ui.right_tab == crate::RightTab::Design
}

/// The main toolbar's tool groups for the active file and mode.
fn groups_for(app: &FigApp, board: bool) -> &'static [Group] {
    if board {
        BOARD_GROUPS
    } else if drawing(app) {
        DRAW_GROUPS
    } else if app.ui.right_tab == crate::RightTab::Inspect {
        DEV_GROUPS
    } else {
        GROUPS
    }
}

/// The top of what the pill `kind` covers on the canvas at `canvas`: the pill's top edge, or with the
/// main toolbar's standing drawing tools shown (Draw mode), the top of the room they take above it.
pub(crate) fn covered_top(kind: Kind, canvas: Rect) -> f32 {
    let pill = pill_rect(canvas, canvas, 0.0);
    let stands = matches!(kind, Kind::Main(groups, _) if groups.iter().any(|g| g.stand));
    if stands { stand_rect(pill).min.y } else { pill.min.y }
}

/// What the pill `kind` covers under the canvas at `canvas` in the window `ctx` shows, over the canvas
/// and the sidebars it reaches across, up to [`covered_top`]. Measured, so it works before the
/// toolbar draws, for the canvas's place this frame.
pub(crate) fn covered(kind: Kind, app: &FigApp, ctx: &egui::Context, canvas: Rect) -> Rect {
    let pill = pill_rect(canvas, ctx.content_rect(), width(kind, app, ctx));
    pill.with_min_y(covered_top(kind, canvas).min(pill.min.y))
}

/// How far above its `bottom` a sidebar spanning `x` ends its content so it comes clear of what the
/// toolbar `covered` (8 pt above it); 0 where it doesn't reach, or isn't shown.
pub(crate) fn clearance(covered: Option<Rect>, x: egui::Rangef, bottom: f32) -> f32 {
    covered.filter(|c| c.x_range().intersects(x)).map_or(0.0, |c| (bottom - c.min.y + 8.0).max(0.0))
}

/// The main toolbar pill's width for the active file: the Actions palette matches it so the two
/// read as one bar.
pub(crate) fn bar_width(app: &FigApp) -> f32 {
    let board = app.session.doc().is_ok_and(figcraft_engine::board::is_board);
    main_width(groups_for(app, board), board)
}

/// The main toolbar pill's width: the tool groups with their flyout carets, Actions and the mode
/// switcher (boards: the templates and the Design panel's buttons instead).
fn main_width(groups: &[Group], board: bool) -> f32 {
    let tools: f32 = groups.iter().map(|g| TOOL_CELL + if g.has_flyout() { FLYOUT_GAP + FLYOUT_W } else { 0.0 }).sum();
    // The end, and the gaps that aren't a group's own: after Actions (and between a board's two
    // buttons, which the end counts as one item).
    let (end, gaps) = if board { (2.0 * TOOL_CELL, 2.0) } else { (5.0 * TOOL_CELL, 1.0) };
    PAD * 2.0 + tools + (groups.len() as f32 + gaps) * GAP + TOOL_CELL + end
}

/// The main toolbar pill: the tool groups with their flyouts, Actions, then the
/// Draw · Design · Prototype · Animation · Inspect mode switcher (on a board, its two buttons).
fn main_toolbar(app: &mut FigApp, ui: &mut Ui, canvas: Rect, t: &Tokens, groups: &'static [Group], board: bool) {
    let width = main_width(groups, board);
    let rect = pill(ui, &mut app.ui.nav, canvas, width, t);
    let row = Row::new(app, rect);
    let cy = rect.center().y;
    let scroll = pill_scroll(ui, rect, width, groups, row.rtl);
    let outer_clip = ui.clip_rect();
    ui.set_clip_rect(rect.intersect(outer_clip));
    // Laid out from the pill's left; `row` mirrors every item in a right-to-left window.
    let mut x = rect.min.x + PAD - scroll;
    for g in groups {
        x = group_cell(app, ui, g, pos2(x, cy), row, t);
    }
    // No line between Actions and the mode switcher: the switcher's own field sets it apart.
    x = actions_button(app, ui, x, cy, row, t);
    if board {
        // Boards have no prototypes or Dev Mode; the Design panel is hidden until asked for.
        let templates = row.place(Rect::from_min_size(pos2(x, cy - TOOL_CELL / 2.0), vec2(TOOL_CELL, TOOL_CELL)));
        crate::board_picker::button(app, ui, pos2(templates.min.x, cy), rect.min.y, t);
        x += TOOL_CELL + GAP;
        let r = row.place(Rect::from_center_size(pos2(x + TOOL_CELL / 2.0, cy), vec2(TOOL_CELL, TOOL_CELL)));
        let tip = crate::shortcuts::tip(tr("Design panel"), "view.design");
        if tool_cell(ui, t, r, "board_panel", Icon::Panels, app.ui.board_panel, tip).clicked() {
            app.run("view.design", json!({}));
        }
    } else {
        mode_switcher(app, ui, x, cy, row, t);
    }
    ui.set_clip_rect(outer_clip);
    // The ink bar clears the drawing tools standing above the pill.
    let stands = groups.iter().any(|g| g.stand);
    let above = if stands { stand_rect(rect) } else { rect };
    crate::canvas::ink_bar::show(app, ui, above);
    return_button(app, ui, above, t);
    help_button(app, ui, canvas, above, t);
}

/// "Return to instance" above the toolbar pill at `pill`, after Go to main component while the main
/// is still the selection (`component.returnToInstance`): back to the instance, selected and zoomed
/// to. Not while the ink bar or a tool flyout has that place.
fn return_button(app: &mut FigApp, ui: &Ui, pill: Rect, t: &Tokens) {
    let tool = app.session.tool.tool;
    let ink_bar = tool == ToolId::Eraser || app.session.tool.ink(tool).is_some();
    if ink_bar || app.ui.tool_flyout.is_some() || !app.session.can_return_to_instance() {
        return;
    }
    let label = tr("Return to instance");
    let back = egui::Area::new(egui::Id::unique("return_to_instance"))
        .order(egui::Order::Middle)
        .pivot(Align2::CENTER_BOTTOM)
        .fixed_pos(pos2(pill.center().x, pill.min.y - 8.0))
        .show(ui.ctx(), |ui| {
            egui::Frame::NONE
                .fill(t.panel)
                .stroke(Stroke::new(1.0, t.border))
                .corner_radius(CornerRadius::same(8))
                .shadow(egui::epaint::Shadow { offset: [0, 2], blur: 12, spread: 0, color: t.shadow })
                .inner_margin(egui::Margin::same(6))
                .show(ui, |ui| crate::widgets::button(ui, label, false, true))
                .inner
        });
    a11y::area(&mut app.ui.nav, Region::Toolbar, back.response.rect);
    if back.inner.clicked() {
        app.run("component.returnToInstance", json!({}));
    }
}

/// How far the buttons of a pill `width` wide drawn at `rect` are scrolled: wider than the pill (a
/// phone), they slide sideways under a drag or the wheel. `groups`' standing tools take drags of
/// their own (so one doesn't reach the canvas): a drag that starts on one slides them too. Mirrored
/// (`rtl`), the buttons go on to the left: a drag to the right brings the later ones in.
fn pill_scroll(ui: &Ui, rect: Rect, width: f32, groups: &[Group], rtl: bool) -> f32 {
    let scroll_id = ui.scope_id().with("tb_scroll");
    let max_scroll = (width - rect.width()).max(0.0);
    let mut scroll = 0.0;
    if max_scroll > 0.0 {
        let dragged = |id: egui::Id| ui.ctx().read_response(id).map_or(0.0, |r| r.drag_delta().x);
        let stands: f32 = groups.iter().filter(|g| g.stand).map(|g| dragged(ui.scope_id().with(("tool", g.key)))).sum();
        let drag = (dragged(ui.scope_id().with("pill")) + stands) * if rtl { -1.0 } else { 1.0 };
        // A sideways scroll moves the buttons as a drag would, mirrored too; the wheel's up and
        // down keep their way.
        let sideways = if rtl { -1.0 } else { 1.0 };
        let wheel = if ui.rect_contains_pointer(rect) { ui.input(|i| i.smooth_scroll_delta.x * sideways + i.smooth_scroll_delta.y) } else { 0.0 };
        scroll = (ui.data(|d| d.get_temp::<f32>(scroll_id)).unwrap_or(0.0) - drag - wheel).clamp(0.0, max_scroll);
    }
    ui.data_mut(|d| d.insert_temp(scroll_id, scroll));
    scroll
}

/// Tool group `g` at `at` (its start edge in `row`, the pill's middle): the shown tool's button, its
/// flyout caret and, while open, its flyout above the pill. Where the next starts.
fn group_cell(app: &mut FigApp, ui: &mut Ui, g: &Group, at: egui::Pos2, row: Row, t: &Tokens) -> f32 {
    let current = app.session.tool.tool;
    let in_group = g.tools.iter().any(|(tid, _)| *tid == current);
    let shown = if in_group { current } else { remembered(ui, g.key, g.tools.first().map(|x| x.0).unwrap_or(ToolId::Move)) };
    let icon = g.tools.iter().find(|(tid, _)| *tid == shown).map(|(_, i)| *i).unwrap_or(Icon::Move);
    let r = row.place(Rect::from_center_size(pos2(at.x + TOOL_CELL / 2.0, at.y), vec2(TOOL_CELL, TOOL_CELL)));
    let tip = format!("{}  {}", tr(shown.label()), pretty_shortcut(shown.shortcut()));
    let resp = if g.stand {
        // The Pencil's lead shows its ink: its own colour, or both of the automatic one's.
        let point =
            if shown == ToolId::Pencil { Point::Lead(app.session.tool.ink(shown).and_then(|i| i.color).map(crate::theme::c32)) } else { Point::Nib };
        standing_cell(ui, t, r, ("tool", g.key), in_group, &tip, point)
    } else {
        tool_cell(ui, t, r, ("tool", g.key), icon, in_group, &tip)
    };
    if in_group {
        a11y::prefer(&mut app.ui.nav, Region::Toolbar, resp.id);
    }
    if resp.clicked() {
        // Enter (a keyboard click) on the shape or frame tool already chosen places one; the
        // canvas takes the keyboard.
        // In Dev Mode the tool goes through `choose`, which returns to the design first.
        if in_group && shown.draws_shape() && app.ui.right_tab != crate::RightTab::Inspect && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            app.run("tool.place", json!({}));
            app.ui.nav.go(Region::Canvas);
        } else {
            choose(app, shown);
        }
    }
    let mut x = at.x + TOOL_CELL;
    if g.has_flyout() {
        flyout_caret(app, ui, g, pos2(x, at.y), row, t);
        x += FLYOUT_GAP + FLYOUT_W;
    }
    if app.ui.tool_flyout == Some(g.key) {
        let bottom = row.pill.min.y - 8.0;
        if g.options == Options::None {
            flyout(app, ui, g, r, bottom);
        } else {
            options_flyout(app, ui, g, r, bottom);
        }
    }
    x + GAP
}

/// The caret after group `g`'s button (at `at`, its start edge in `row` and middle): opens or
/// closes its flyout.
fn flyout_caret(app: &mut FigApp, ui: &mut Ui, g: &Group, at: egui::Pos2, row: Row, t: &Tokens) {
    let cr = row.place(Rect::from_min_size(pos2(at.x + FLYOUT_GAP, at.y - TOOL_CELL / 2.0), vec2(FLYOUT_W, TOOL_CELL)));
    let cresp = ui.interact(cr, ui.scope_id().with(("flyout", g.key)), Sense::click());
    let open = app.ui.tool_flyout == Some(g.key);
    a11y::menu_button(&cresp, tr(g.name), open);
    if open {
        a11y::popup(&mut app.ui.nav, cresp.id, flyout_id(g.key));
    }
    if cresp.hovered() {
        ui.painter().rect_filled(cr, CornerRadius::same(4), t.hover);
    }
    icons::paint(ui.painter(), Rect::from_center_size(cr.center(), vec2(CARET, CARET)), Icon::Chevron, t.icon_secondary);
    if cresp.clicked() {
        app.ui.tool_flyout = if open { None } else { Some(g.key) };
    }
}

/// The Actions palette's button, from `x` in `row`. Where the next part starts.
fn actions_button(app: &mut FigApp, ui: &mut Ui, x: f32, cy: f32, row: Row, t: &Tokens) -> f32 {
    let r = row.place(Rect::from_center_size(pos2(x + TOOL_CELL / 2.0, cy), vec2(TOOL_CELL, TOOL_CELL)));
    let resp = ui.interact(r, ui.scope_id().with("actions"), Sense::click()).tip(crate::shortcuts::tip(tr("Actions"), "app.actions"));
    app.ui.actions_rect = Some(r);
    // The Actions button reads on while its panel is open; clicking it again closes it.
    let open = app.ui.palette.is_some();
    if open {
        crate::theme::accent_box(ui.painter(), t, r, CornerRadius::same(5), t.accent);
    } else if resp.hovered() {
        ui.painter().rect_filled(r, CornerRadius::same(5), t.hover);
    }
    icons::paint(ui.painter(), glyph_rect(r), Icon::Actions, if open { crate::theme::text_ink(t.tool_foreground, t.accent) } else { t.icon });
    if resp.clicked() {
        crate::menus::toggle_palette(&mut app.ui);
    }
    x + TOOL_CELL + GAP
}

/// The mode switcher from `x` in `row`: Draw · Design · Prototype · Animation · Inspect (code).
fn mode_switcher(app: &mut FigApp, ui: &mut Ui, x: f32, cy: f32, row: Row, t: &Tokens) {
    let modes = [
        (Icon::Draw, tr("Draw")),
        (Icon::Design, tr("Design")),
        (Icon::Prototype, tr("Prototype")),
        (Icon::Timer, tr("Animation")),
        (Icon::Code, tr("Inspect")),
    ];
    // Animation opens the Motion timeline under the canvas; while it is open it is the mode shown.
    let active = if app.ui.motion_open {
        3
    } else {
        match app.ui.right_tab {
            crate::RightTab::Design if drawing(app) => 0,
            crate::RightTab::Design => 1,
            crate::RightTab::Prototype => 2,
            crate::RightTab::Inspect => 4,
        }
    };
    let seg = Rect::from_min_size(pos2(x, cy - TOOL_CELL / 2.0), vec2(modes.len() as f32 * TOOL_CELL, TOOL_CELL));
    ui.painter().rect_filled(row.place(seg), CornerRadius::same(5), t.field);
    for (i, (icon, tip)) in modes.iter().enumerate() {
        let r = row.place(Rect::from_min_size(pos2(seg.min.x + i as f32 * TOOL_CELL, seg.min.y), vec2(TOOL_CELL, TOOL_CELL)));
        let resp = ui.interact(r, ui.scope_id().with(("mode", i)), Sense::click()).on_hover_text(*tip);
        a11y::toggle(&resp, tip, i == active);
        if i == active {
            // The current mode lifts with a plain inset, no outline.
            ui.painter().rect_filled(r.shrink(2.0), CornerRadius::same(3), t.panel);
        } else if resp.hovered() {
            ui.painter().rect_filled(r, CornerRadius::same(5), t.hover);
        }
        icons::paint(
            ui.painter(),
            Rect::from_center_size(r.center(), vec2(MODE_GLYPH, MODE_GLYPH)),
            *icon,
            if i == active { t.accent_text } else { t.icon_secondary },
        );
        if resp.clicked() {
            pick_mode(app, i);
        }
    }
}

/// Mode `i` of the switcher chosen.
fn pick_mode(app: &mut FigApp, i: usize) {
    app.ui.draw_mode = i == 0;
    match i {
        0 => {
            crate::motion::set_open(app, false);
            app.ui.right_tab = crate::RightTab::Design;
            app.run("tool.set", json!({"tool": "pencil"}));
        }
        1 => {
            crate::motion::set_open(app, false);
            app.ui.right_tab = crate::RightTab::Design;
            if app.session.tool.tool == ToolId::Pencil {
                app.run("tool.set", json!({"tool": "move"}));
            }
        }
        2 => {
            // Prototype keeps its own tab: Motion is a timeline over the canvas, not a replacement
            // for the prototype panel.
            crate::motion::set_open(app, false);
            app.ui.right_tab = crate::RightTab::Prototype;
        }
        3 => {
            // Animation toggles the Motion timeline. Opening it also moves the right panel off
            // Prototype and ends a pen path: `set_open` does both, so the control channel's
            // `ui.set {motion: true}` lands in the same state as this chip.
            crate::motion::set_open(app, !app.ui.motion_open);
        }
        _ => {
            crate::motion::set_open(app, false);
            app.ui.right_tab = crate::RightTab::Inspect;
        }
    }
}

/// The floating help button at the bottom right of the canvas, clear of what the toolbar covers
/// at `covered` (the pill, and Draw mode's standing tools above it).
fn help_button(app: &mut FigApp, ui: &mut Ui, canvas: Rect, covered: Rect, t: &Tokens) {
    let mut hr = Rect::from_center_size(pos2(canvas.max.x - 32.0, canvas.max.y - 32.0), vec2(32.0, 32.0));
    // Above them when they'd overlap (a narrow window), as far above as it is above the canvas's
    // bottom edge otherwise.
    if hr.intersects(covered) {
        hr = hr.translate(vec2(0.0, covered.min.y - 16.0 - hr.max.y));
    }
    let hresp = ui.interact(hr, ui.scope_id().with("help"), Sense::click()).tip(tr("Help and resources"));
    ui.painter().circle_filled(hr.center() + vec2(0.0, 1.0), 17.0, Color32::from_black_alpha(20));
    ui.painter().circle_filled(hr.center(), 16.0, t.panel);
    ui.painter().text(hr.center(), Align2::CENTER_CENTER, "?", crate::theme::regular(15.0), t.text);
    crate::right::menu_popup(&hresp).show(|ui| {
        // The Nightly has no update check: the Launcher keeps it on the version it installed.
        let checks = !crate::channel::is_nightly();
        for (l, c) in [
            (tr("Getting started"), "help.gettingStarted"),
            (tr("Keyboard shortcuts"), "help.shortcuts"),
            (tr("Help page"), "help.page"),
            (tr("Check for updates…"), "help.checkForUpdates"),
            (tr("About FigCraft"), "help.about"),
        ] {
            if c == "help.checkForUpdates" && !checks {
                continue;
            }
            if crate::right::menu_item(ui, l, crate::shortcuts::shortcut(c).unwrap_or("")) {
                crate::menus::invoke(app, c);
                ui.close();
            }
        }
    });
}

/// The pill shown for a file you can't edit now: Move and Hand (and Comment with a comment link),
/// and a badge saying why ("View only", "Can comment", or "Publishing…" until the file is on the
/// server).
/// A file you can't edit's pill, by `why`: its tools (Move and Hand, and Comment with a comment
/// link), and its badge's words and mark.
fn view_only_parts(why: &str) -> (&'static [(ToolId, Icon)], &'static str, Icon) {
    const MOVING: [(ToolId, Icon); 3] = [(ToolId::Move, Icon::Move), (ToolId::Hand, Icon::Hand), (ToolId::Comment, Icon::Comment)];
    match why {
        figcraft_engine::live::PUBLISHING => (&MOVING[..2], tr("Publishing…"), Icon::Eye),
        figcraft_engine::live::COMMENT_ONLY => (&MOVING[..], tr("Can comment"), Icon::Comment),
        _ => (&MOVING[..2], tr("View only"), Icon::Eye),
    }
}

/// A file you can't edit's badge words, `label`.
fn badge_text(ctx: &egui::Context, label: &str) -> std::sync::Arc<egui::Galley> {
    let t = Tokens::get(ctx);
    ctx.fonts_mut(|f| f.layout_no_wrap(label.to_string(), crate::theme::semibold(11.5), t.text))
}

/// A file you can't edit's badge, around its words `words` wide.
fn badge_width(words: f32) -> f32 {
    12.0 + 14.0 + 6.0 + words + 12.0
}

/// A file you can't edit's pill: `tools` and the badge around its words `words` wide.
fn view_only_width(tools: usize, words: f32) -> f32 {
    PAD * 2.0 + tools as f32 * (TOOL_CELL + GAP) + DIVIDER + GAP + badge_width(words)
}

fn view_only_toolbar(app: &mut FigApp, ui: &mut Ui, why: &'static str) {
    let t = Tokens::get(ui.ctx());
    // The editing tools are off: the tool falls back to moving around.
    // Still can't: the pill is the frame's, from before the canvas's input.
    if app.session.active_read_only() == Some(why) && !figcraft_engine::live::tool_left(why, app.session.tool.tool) {
        app.run("tool.set", json!({"tool": "move"}));
    }
    let (tools, label, badge_icon) = view_only_parts(why);
    let text = badge_text(ui.ctx(), label);
    let badge_w = badge_width(text.size().x);
    let width = view_only_width(tools.len(), text.size().x);
    let rect = pill(ui, &mut app.ui.nav, app.canvas.rect, width, &t);
    let row = Row::new(app, rect);
    let cy = rect.center().y;
    let mut x = rect.min.x + PAD;
    for &(tool, icon) in tools {
        let r = row.place(Rect::from_center_size(pos2(x + TOOL_CELL / 2.0, cy), vec2(TOOL_CELL, TOOL_CELL)));
        let active = app.session.tool.tool == tool;
        let resp = tool_cell(ui, &t, r, ("tool", tool.id()), icon, active, &format!("{}  {}", tr(tool.label()), pretty_shortcut(tool.shortcut())));
        if active {
            a11y::prefer(&mut app.ui.nav, Region::Toolbar, resp.id);
        }
        if resp.clicked() {
            app.run("tool.set", json!({"tool": tool.id()}));
        }
        x += TOOL_CELL + GAP;
    }
    let badge = Rect::from_min_size(pos2(x + DIVIDER + GAP, cy - 13.0), vec2(badge_w, 26.0));
    // The badge's mark and words read from its start too: mirrored, the mark at its right end.
    let mark = row.place(Rect::from_center_size(pos2(badge.min.x + 12.0 + 7.0, cy), vec2(14.0, 14.0)));
    let words = row.place(Rect::from_min_size(pos2(badge.min.x + 12.0 + 14.0 + 6.0, cy - text.size().y / 2.0), text.size()));
    let badge = row.place(badge);
    let resp = ui.interact(badge, ui.scope_id().with("view_only"), Sense::hover()).on_hover_text(why);
    a11y::status(&resp, label, why);
    ui.painter().rect_filled(badge, CornerRadius::same(13), t.field);
    icons::paint(ui.painter(), mark, badge_icon, t.icon_secondary);
    ui.painter().galley(words.min, text, t.text);
    // Going back to an instance only moves around, so a file you can't edit offers it too.
    return_button(app, ui, rect, &t);
}

/// The vector edit pill's width: the edit tools and Done.
fn edit_width() -> f32 {
    VTool::ALL.len() as f32 * (TOOL_CELL + GAP) + PAD * 2.0 + DIVIDER + GAP + DONE_W
}

/// The pill shown in vector edit mode: the edit tools and Done.
fn edit_toolbar(app: &mut FigApp, ui: &mut Ui, current: VTool) {
    let t = Tokens::get(ui.ctx());
    let canvas = app.canvas.rect;
    let rect = pill(ui, &mut app.ui.nav, canvas, edit_width(), &t);
    let row = Row::new(app, rect);
    let cy = rect.center().y;
    let mut x = rect.min.x + PAD;
    // Holding Cmd with the Move tool bends: show it.
    let held = current == VTool::Move && ui.input(|i| i.modifiers.command);
    for tool in VTool::ALL {
        let r = row.place(Rect::from_center_size(pos2(x + TOOL_CELL / 2.0, cy), vec2(TOOL_CELL, TOOL_CELL)));
        let tip = if tool == VTool::Bend {
            trf("{tool}  hold {key}", &[("tool", &tr(tool.label())), ("key", &pretty_shortcut(tool.shortcut()))])
        } else {
            format!("{}  {}", tr(tool.label()), pretty_shortcut(tool.shortcut()))
        };
        let active = tool == current && !held || held && tool == VTool::Bend;
        let icon = match tool {
            VTool::Move => Icon::Move,
            VTool::Pen => Icon::Pen,
            VTool::Bend => Icon::Bend,
            VTool::Paint => Icon::PaintBucket,
            VTool::Lasso => Icon::Lasso,
            VTool::Cut => Icon::Cut,
            VTool::Eraser => Icon::Eraser,
            VTool::Width => Icon::VariableWidth,
        };
        let resp = tool_cell(ui, &t, r, ("vtool", tool.id()), icon, active, &tip);
        if active {
            a11y::prefer(&mut app.ui.nav, Region::Toolbar, resp.id);
        }
        if resp.clicked() {
            app.run("vector.edit.tool", json!({"tool": tool.id()}));
        }
        x += TOOL_CELL + GAP;
    }
    if done_button(ui, &t, pos2(x, cy), row, &format!("{}  Esc", tr("Done editing"))) {
        app.run("vector.edit.end", json!({}));
    }
}

/// The shape builder pill's hint: what a click or drag does now.
fn builder_hint(ctx: &egui::Context, app: &FigApp) -> std::sync::Arc<egui::Galley> {
    let t = Tokens::get(ctx);
    let has_regions = figcraft_engine::shapebuilder::current(&app.session).is_some_and(|a| !a.regions.is_empty());
    let alt = pretty_shortcut("Alt");
    let hint = if !has_regions {
        tr("Select overlapping shapes").to_string()
    } else if app.session.tool.builder_remove {
        trf("Click or drag to remove · {alt} merges", &[("alt", &alt)])
    } else {
        trf("Click or drag to merge · {alt} removes", &[("alt", &alt)])
    };
    ctx.fonts_mut(|f| f.layout_no_wrap(hint, regular(12.0), t.text_secondary))
}

/// The shape builder pill's width: Merge and Remove, a hint `hint` wide and Done.
fn builder_width(hint: f32) -> f32 {
    PAD * 2.0 + 2.0 * (TOOL_CELL + GAP) + 2.0 * (DIVIDER + GAP) + hint + GAP + DONE_W
}

/// The pill shown while the shape builder is active: Merge and Remove modes, a hint and Done.
fn builder_toolbar(app: &mut FigApp, ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    let remove = app.session.tool.builder_remove;
    let galley = builder_hint(ui.ctx(), app);
    let rect = pill(ui, &mut app.ui.nav, app.canvas.rect, builder_width(galley.size().x), &t);
    let row = Row::new(app, rect);
    let cy = rect.center().y;
    let mut x = rect.min.x + PAD;
    for (mode, icon, tip) in [("merge", Icon::ShapeBuilder, tr("Merge regions")), ("remove", Icon::ShapeBuilderRemove, tr("Remove regions"))] {
        let r = row.place(Rect::from_center_size(pos2(x + TOOL_CELL / 2.0, cy), vec2(TOOL_CELL, TOOL_CELL)));
        let active = (mode == "remove") == remove;
        let resp = tool_cell(ui, &t, r, ("sbmode", mode), icon, active, tip);
        if active {
            a11y::prefer(&mut app.ui.nav, Region::Toolbar, resp.id);
        }
        if resp.clicked() {
            app.run("shapeBuilder.mode", json!({"mode": mode}));
        }
        x += TOOL_CELL + GAP;
    }
    x += DIVIDER + GAP;
    let w = galley.size().x;
    let hint = row.place(Rect::from_min_size(pos2(x, cy - galley.size().y / 2.0), galley.size()));
    ui.painter().galley(hint.min, galley, t.text_secondary);
    x += w + GAP;
    if done_button(ui, &t, pos2(x, cy), row, &format!("{}  {}", tr("Done"), pretty_shortcut("Enter"))) {
        app.run("tool.set", json!({"tool": "move"}));
    }
}

/// Where a toolbar pill `width` wide sits: centred 12 px above the canvas's bottom edge. A canvas
/// narrower than the pill doesn't shrink it: it reaches over the sidebars, moved along to stay 8 px
/// inside the `window`. (Never wider than the window less that margin: on a phone the main toolbar
/// scrolls inside it.)
pub(crate) fn pill_rect(canvas: Rect, window: Rect, width: f32) -> Rect {
    let width = width.min((window.width() - 16.0).max(0.0));
    let half = width / 2.0;
    // `max` then `min`, not `clamp`: a window under 16 px wide has its bounds crossed.
    let x = canvas.center().x.max(window.min.x + 8.0 + half).min(window.max.x - 8.0 - half);
    Rect::from_center_size(pos2(x, canvas.max.y - 12.0 - PILL_H / 2.0), vec2(width, PILL_H))
}

/// The main toolbar pill's rect for the active file in the window `ctx` shows.
pub(crate) fn bar_rect(app: &FigApp, ctx: &egui::Context) -> Rect {
    pill_rect(app.canvas.rect, ctx.content_rect(), bar_width(app))
}

/// The toolbar pill's height.
const PILL_H: f32 = 48.0;

/// The floating pill (shadow, panel, border) `width` wide at the bottom centre of the canvas: the
/// toolbar region keyboard navigation moves through.
fn pill(ui: &Ui, nav: &mut Nav, canvas: Rect, width: f32, t: &Tokens) -> Rect {
    let rect = pill_rect(canvas, ui.ctx().content_rect(), width);
    // The pill takes the press and the drag over it: its buttons sense clicks only, and egui gives
    // a drag the canvas under them would sense to the canvas, so the pen placed an anchor there.
    // Not focusable: the keyboard walks the buttons, not the pill.
    ui.interact(rect, ui.scope_id().with("pill"), Sense::CLICK | Sense::DRAG);
    a11y::area(nav, Region::Toolbar, rect);
    a11y::container_bounds(ui, rect);
    let painter = ui.painter();
    for (i, a) in [(6.0, 10u8), (3.0, 16), (1.0, 24)] {
        painter.rect_filled(
            rect.expand(i).translate(vec2(0.0, i * 0.5)),
            CornerRadius::same(crate::theme::PANEL_RADIUS + i as u8),
            Color32::from_black_alpha(a),
        );
    }
    painter.rect_filled(rect, CornerRadius::same(crate::theme::PANEL_RADIUS), t.panel);
    painter.rect_stroke(rect, CornerRadius::same(crate::theme::PANEL_RADIUS), Stroke::new(1.0, t.border), StrokeKind::Inside);
    rect
}

/// A square tool button: accent when active, tinted on hover; `tip` is its tooltip and name.
pub(crate) fn tool_cell(ui: &mut Ui, t: &Tokens, r: Rect, id: impl egui::AsIdSalt, icon: Icon, active: bool, tip: &str) -> egui::Response {
    let resp = ui.interact(r, ui.scope_id().with(id), Sense::click()).on_hover_ui(|ui| {
        ui.caption(tip);
    });
    a11y::toggle(&resp, tip, active);
    if active {
        crate::theme::accent_box(ui.painter(), t, r, CornerRadius::same(5), t.accent);
    } else if resp.hovered() {
        ui.painter().rect_filled(r, CornerRadius::same(5), t.hover);
    }
    icons::paint(ui.painter(), glyph_rect(r), icon, if active { crate::theme::text_ink(t.tool_foreground, t.accent) } else { t.icon });
    resp
}

/// How far a standing drawing tool reaches above the pill's top edge: at rest, hovered and chosen.
const STAND_REST: f32 = 8.0;
const STAND_HOVER: f32 = 12.0;
const STAND_UP: f32 = 20.0;
/// A standing tool's outline, which reads against the pill as a control's edge should (3:1) where
/// the body's own fill doesn't (the faint field colour, or the accent on a light pill): the icon
/// colour when chosen, else the secondary icon colour.
pub(crate) fn stand_edge(t: &Tokens, active: bool) -> Color32 {
    if active { t.icon } else { t.icon_secondary }
}

/// What a standing tool has at its point.
#[derive(Clone, Copy)]
enum Point {
    /// A pen's nib.
    Nib,
    /// A pencil's lead in its ink colour; `None` for the automatic ink, black or white by what it
    /// draws on, so the lead shows both, as the ink bar's automatic swatch does.
    Lead(Option<Color32>),
}

/// The pill at `pill` with the room its standing tools take above it.
fn stand_rect(pill: Rect) -> Rect {
    Rect::from_min_max(pos2(pill.min.x, pill.min.y - STAND_UP), pill.max)
}

/// A drawing tool in the pill's cell `r`, drawn as the tool itself standing in the pill with its
/// point up: the chosen one stands tallest, in the accent, and a hovered one rises a little. Its
/// `point` makes it a pen or a pencil. The button reaches up to the tallest point, and takes drags
/// too, so one there doesn't draw on the canvas.
fn standing_cell(ui: &mut Ui, t: &Tokens, r: Rect, id: impl egui::AsIdSalt, active: bool, tip: &str, point: Point) -> egui::Response {
    // The pill's top: its cells sit in its middle.
    let top = r.center().y - PILL_H / 2.0;
    let hit = Rect::from_min_max(pos2(r.min.x, top - STAND_UP), r.max);
    // The pill's clip (it scrolls sideways on a phone), opened upwards for the parts above it and
    // closed a little above its bottom edge, so the tools stand in it. The hit area is clipped too,
    // so it is opened for the button as well as for the painting. The painter is taken while it is
    // open: a painter's `with_clip_rect` only narrows its clip, never opens it.
    let clip = ui.clip_rect();
    let stand_clip = Rect::from_min_max(pos2(clip.min.x, top - STAND_UP - 2.5), pos2(clip.max.x, r.max.y + 4.0));
    ui.set_clip_rect(stand_clip);
    let resp = ui.interact(hit, ui.scope_id().with(id), Sense::click_and_drag()).on_hover_ui(|ui| {
        ui.caption(tip);
    });
    let painter = ui.painter().clone();
    ui.set_clip_rect(clip);
    a11y::toggle(&resp, tip, active);
    let rise = if active {
        STAND_UP
    } else if resp.hovered() {
        STAND_HOVER
    } else {
        STAND_REST
    };
    let (cx, tip_y) = (r.center().x, top - rise);
    standing_art(&painter, t, cx, tip_y, r.max.y + 4.0, active, point);
    resp
}

/// A sprung fountain nib and a faceted wood pencil. The end sits at the clip line of the pill.
fn standing_art(p: &egui::Painter, t: &Tokens, cx: f32, y: f32, end: f32, active: bool, point: Point) {
    use egui::{Pos2, Shape};
    let width = icons::ICON_STROKE;
    let outline = stand_edge(t, active);
    let edge = Stroke::new(width, outline);
    let body = if active { t.accent } else { t.field };
    let at = |dx: f32, dy: f32| pos2(cx + dx, y + dy);
    let quad = |a: Pos2, b: Pos2, c: Pos2| {
        (0..=6).map(move |i| {
            let v = i as f32 / 6.0;
            a + (b - a) * (2.0 * v * (1.0 - v)) + (c - a) * (v * v)
        })
    };
    let fill = |pts: Vec<Pos2>, color| {
        p.add(Shape::convex_polygon(pts, color, Stroke::NONE));
    };
    let line = |pts: Vec<Pos2>| {
        p.add(Shape::line(pts, edge));
    };
    // Above the pill the canvas may have any colour. Pair the white silhouette with a
    // dark inner line on active tips; muted tools keep the editor's theme.
    let rim = if active { Tokens::light().icon } else { outline };
    let head = Stroke::new(width, rim);
    let halo = |path: &[Pos2]| {
        if active {
            p.add(Shape::line(path.to_vec(), Stroke::new(width + 2.2, Color32::WHITE)));
        }
    };
    let h = end - y;
    match point {
        Point::Nib => {
            // The ink channel runs into a circular vent. Its collar bridges the nib and barrel.
            let mut nib = vec![at(-4.65, 17.0), at(-6.48, 10.1)];
            nib.extend(quad(at(-6.48, 10.1), at(-6.9, 8.5), at(-5.95, 7.25)).skip(1));
            nib.extend(quad(at(-0.88, 1.02), at(0.0, -0.07), at(0.88, 1.02)));
            nib.extend(quad(at(5.95, 7.25), at(6.9, 8.5), at(6.48, 10.1)));
            nib.push(at(4.65, 17.0));
            halo(&nib);
            fill(nib.clone(), if active { Color32::WHITE } else { t.panel });
            p.add(Shape::line(nib, head));
            p.line_segment([at(0.0, 0.9), at(0.0, 9.95)], head);
            p.circle_filled(at(0.0, 9.95), 1.92, rim);
            let mut barrel = vec![at(-6.8, h)];
            barrel.extend(quad(at(-6.8, 24.2), at(-6.8, 21.3), at(-5.65, 19.0)));
            barrel.extend(quad(at(5.65, 19.0), at(6.8, 21.3), at(6.8, 24.2)));
            barrel.push(at(6.8, h));
            fill(barrel.clone(), body);
            line(barrel);
            let mut band: Vec<_> = quad(at(-5.45, 16.0), at(-7.3, 16.0), at(-7.3, 17.85)).collect();
            band.extend(quad(at(-7.3, 17.85), at(-7.3, 19.7), at(-5.45, 19.7)).skip(1));
            band.extend(quad(at(5.45, 19.7), at(7.3, 19.7), at(7.3, 17.85)));
            band.extend(quad(at(7.3, 17.85), at(7.3, 16.0), at(5.45, 16.0)).skip(1));
            if active {
                p.add(Shape::closed_line(band.clone(), Stroke::new(2.2, Color32::WHITE)));
            }
            fill(band, rim);
        }
        Point::Lead(ink) => {
            let (left, right) = match ink {
                Some(c) => (c, c),
                None => (crate::theme::c32(figcraft_engine::tools::PENCIL_STROKE.0), Color32::WHITE),
            };
            let wood = t.panel.lerp_to_gamma(Color32::from_rgb(0xe4, 0xb7, 0x7d), if t.dark { 0.76 } else { 0.54 });
            let flank = body.lerp_to_gamma(Color32::BLACK, if active { 0.16 } else { 0.11 });
            let mut contour = vec![at(-6.35, h), at(-6.35, 16.35)];
            contour.extend(quad(at(-0.81, 1.53), at(0.0, -0.55), at(0.81, 1.53)));
            contour.extend([at(6.35, 16.35), at(6.35, h)]);
            halo(&contour[1..contour.len() - 1]);
            fill(contour.clone(), wood);
            // One shallow arc separates the sharpened wood from each of the two lacquer facets.
            let mut front = vec![at(-6.35, h)];
            front.extend(quad(at(-6.35, 16.35), at(-2.2, 12.35), at(2.15, 16.35)));
            front.push(at(2.15, h));
            let mut side = vec![at(2.15, h)];
            side.extend(quad(at(2.15, 16.35), at(4.25, 13.95), at(6.35, 16.35)));
            side.push(at(6.35, h));
            fill(front.clone(), body);
            fill(side.clone(), flank);
            let mut cut = front[1..front.len() - 1].to_vec();
            cut.extend_from_slice(&side[2..side.len() - 1]);
            p.add(Shape::line(cut, head));
            // Keep the automatic black/white split. A selected colour fills the entire lead.
            fill(vec![at(-2.90, 7.2), at(-0.78, 1.4), at(0.0, 0.65), at(0.0, 7.2)], left);
            fill(vec![at(0.0, 7.2), at(0.0, 0.65), at(0.78, 1.4), at(2.90, 7.2)], right);
            p.add(Shape::line(vec![at(-2.90, 7.2), at(2.90, 7.2)], head));
            p.add(Shape::line(contour[1..contour.len() - 1].to_vec(), head));
            line(contour[..2].to_vec());
            line(contour[contour.len() - 2..].to_vec());
        }
    }
}

const DONE_W: f32 = 56.0;

/// The space between parts at `at` (its x in `row`, the pill's middle) and the accent Done button
/// after it; true when clicked.
fn done_button(ui: &mut Ui, t: &Tokens, at: egui::Pos2, row: Row, tip: &str) -> bool {
    let done = row.place(Rect::from_min_size(pos2(at.x + DIVIDER + GAP, at.y - 14.0), vec2(DONE_W, 28.0)));
    let resp = ui.interact(done, ui.scope_id().with("tool_done"), Sense::click()).tip(tip);
    crate::theme::accent_box(ui.painter(), t, done, CornerRadius::same(6), if resp.hovered() { t.accent_hover } else { t.accent });
    ui.painter().text(done.center(), Align2::CENTER_CENTER, tr("Done"), crate::theme::semibold(11.5), t.accent_on);
    resp.clicked()
}

/// A board tool's flyout over its button `anchor`, its bottom at `bottom`: the colours, shapes or
/// stamps it places, in rows of up to eight, from the right in a mirrored window. The Stamp tool's
/// has its sticker search, Recents and library stickers above them. A pick chooses the tool with
/// it.
fn options_flyout(app: &mut FigApp, ui: &mut Ui, g: &Group, anchor: Rect, bottom: f32) {
    let t = Tokens::get(ui.ctx());
    let Some(&(tool, _)) = g.tools.first() else { return };
    let mut items = crate::board_bar::choices(g.options, &app.session.tool.board, app.session.tool.tool);
    let (cell, pad) = (32.0, 8.0);
    let cols = items.len().clamp(1, 8);
    // The search filters the built-in stickers as well.
    let stickers = (g.options == Options::Stamps).then(|| crate::canvas::sticker_picker::Stickers::read(app, ui.ctx()));
    if let Some(s) = &stickers {
        items.retain(|c| !matches!(c.mark, crate::board_bar::Mark::Sticker(_)) || s.shows(tr(c.label)));
    }
    let builtin = items.iter().filter(|c| matches!(c.mark, crate::board_bar::Mark::Sticker(_))).count();
    let top = stickers.as_ref().map_or(0.0, |s| s.height(cols, builtin));
    let rows = items.len().div_ceil(cols);
    let size = vec2(cols as f32 * (cell + 4.0) - 4.0 + 2.0 * pad, rows as f32 * (cell + 4.0) - 4.0 + 2.0 * pad + top);
    let rtl = app.ui.mirrored;
    let (mut chosen, mut dropped) = (None, None);
    let corner = pos2(flyout_x(anchor, size.x, rtl), bottom - size.y);
    egui::Area::new(flyout_id(g.key)).fixed_pos(corner).order(egui::Order::Foreground).show(ui.ctx(), |ui| {
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        ui.painter().rect_filled(rect, CornerRadius::same(crate::theme::MENU_RADIUS), t.menu);
        if let Some(s) = &stickers {
            use crate::canvas::sticker_picker::Pick;
            let part = Rect::from_min_size(rect.min + vec2(pad, pad), vec2(size.x - 2.0 * pad, top));
            match s.show(app, ui, part, cols, builtin) {
                Some(Pick::Choose(params)) => chosen = Some((format!("tool.{}", tool.id()), params)),
                Some(Pick::Drop(params)) => dropped = Some(params),
                None => {}
            }
        }
        for (i, c) in items.iter().enumerate() {
            let at = vec2((i % cols) as f32, (i / cols) as f32) * (cell + 4.0) + vec2(0.0, top);
            let r = crate::widgets::flip_rect(rtl, rect, Rect::from_min_size(rect.min + vec2(pad, pad) + at, vec2(cell, cell)));
            let resp = ui.interact(r, ui.scope_id().with(("opt", g.key, i)), Sense::click()).on_hover_text(tr(c.label));
            a11y::menu_item(&resp, tr(c.label), "", Some(c.on));
            a11y::own_focus(&resp);
            if c.on || resp.hovered() || resp.has_focus() {
                ui.painter().rect_filled(r, CornerRadius::same(5), t.menu_hover);
            }
            crate::board_bar::paint_choice(ui.painter(), r.shrink(5.0), &c.mark, t.menu_text);
            if resp.clicked() {
                chosen = Some(match c.run {
                    Some(cmd) => (cmd.to_string(), c.params.clone()),
                    None => (format!("tool.{}", c.tool.unwrap_or(tool).id()), c.params.clone()),
                });
            }
        }
    });
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        app.ui.tool_flyout = None;
    }
    if let Some((cmd, params)) = chosen {
        app.run(&cmd, params);
        app.ui.tool_flyout = None;
    }
    // A sticker dragged out of the flyout is placed where it was let go.
    if let Some(params) = dropped {
        app.run("board.sticker", params);
        app.ui.tool_flyout = None;
    }
}

/// Draw a tool group's flyout above its button `anchor` (its bottom at `bottom`), with
/// keyboard/hover highlighting, remembered selection when a tool is clicked, and Escape to close.
/// Mirrored, it opens leftwards from the button and its rows read from the right.
fn flyout(app: &mut FigApp, ui: &mut Ui, g: &Group, anchor: Rect, bottom: f32) {
    let t = Tokens::get(ui.ctx());
    let item_h = 32.0;
    let w = 220.0;
    let h = item_h * g.tools.len() as f32 + 16.0;
    let rtl = app.ui.mirrored;
    let mut chosen = None;
    egui::Area::new(flyout_id(g.key)).fixed_pos(pos2(flyout_x(anchor, w, rtl), bottom - h)).order(egui::Order::Foreground).show(ui.ctx(), |ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
        ui.painter().rect_filled(rect, CornerRadius::same(crate::theme::MENU_RADIUS), t.menu);
        let mut y = rect.min.y + 8.0;
        for (tid, icon) in g.tools {
            let r = Rect::from_min_size(pos2(rect.min.x + 8.0, y), vec2(w - 16.0, item_h));
            let resp = ui.interact(r, ui.scope_id().with(("fly", tid.id())), Sense::click());
            a11y::menu_item(&resp, tr(tid.label()), tid.shortcut(), Some(*tid == app.session.tool.tool));
            // The keyboard's item is highlighted like the hovered one.
            a11y::own_focus(&resp);
            if resp.hovered() || resp.has_focus() {
                ui.painter().rect_filled(r, CornerRadius::same(5), t.menu_hover);
            }
            // The check, the mark and the name from the row's start, the shortcut at its end.
            let x = |x: f32| crate::widgets::flip_x(rtl, r, x);
            let (start, end) = if rtl { (Align2::RIGHT_CENTER, Align2::LEFT_CENTER) } else { (Align2::LEFT_CENTER, Align2::RIGHT_CENTER) };
            if *tid == app.session.tool.tool {
                icons::paint(ui.painter(), Rect::from_center_size(pos2(x(r.min.x + 10.0), r.center().y), vec2(12.0, 12.0)), Icon::Check, t.menu_text);
            }
            icons::paint(ui.painter(), Rect::from_center_size(pos2(x(r.min.x + 32.0), r.center().y), vec2(16.0, 16.0)), *icon, t.menu_text);
            ui.painter().text(pos2(x(r.min.x + 48.0), r.center().y), start, tr(tid.label()), regular(12.0), t.menu_text);
            ui.painter().text(pos2(x(r.max.x - 8.0), r.center().y), end, pretty_shortcut(tid.shortcut()), regular(12.0), t.menu_dim);
            if resp.clicked() {
                chosen = Some(*tid);
            }
            y += item_h;
        }
    });
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        app.ui.tool_flyout = None;
    }
    if let Some(tid) = chosen {
        if let Some(i) = ToolId::ALL.iter().position(|x| *x == tid) {
            ui.data_mut(|d| d.insert_temp(egui::Id::unique(("tb_last", g.key)), i as u8));
        }
        choose(app, tid);
        app.ui.tool_flyout = None;
    }
}

/// Choose `tool` from the toolbar. Dev Mode only inspects: a tool that edits leaves it for the
/// design.
pub(crate) fn choose(app: &mut FigApp, tool: ToolId) {
    if app.ui.right_tab == crate::RightTab::Inspect && !tool.works_in_dev_mode() {
        app.ui.right_tab = crate::RightTab::Design;
    }
    app.run("tool.set", json!({"tool": tool.id()}));
}

/// A tool group's flyout (an egui area).
fn flyout_id(key: &str) -> egui::Id {
    egui::Id::unique(("flyout_area", key))
}

/// "Shift+Cmd+K" → "⇧⌘K" on macOS, "Ctrl+Shift+K" elsewhere.
pub fn pretty_shortcut(s: &str) -> String {
    figcraft_engine::keymap::display(s, crate::shortcuts::platform())
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Shape;

    #[test]
    fn pill_never_outgrows_a_phone_canvas() {
        let full = main_width(GROUPS, false);
        let phone = Rect::from_min_size(pos2(0.0, 0.0), vec2(375.0, 700.0));
        let pill = pill_rect(phone, phone, full);
        assert!(pill.width() <= phone.width() - 16.0 && pill.min.x >= 8.0 && pill.max.x <= phone.max.x - 8.0, "{pill:?}");
        // Narrower than its items, so it scrolls under a drag or the wheel (#1209).
        assert!(full > pill.width(), "{full} in {}", pill.width());
        // A desktop canvas keeps the full width, and a degenerate one doesn't go negative.
        let wide = Rect::from_min_size(pos2(0.0, 0.0), vec2(1400.0, 800.0));
        assert_eq!(pill_rect(wide, wide, full).width(), full);
        let tiny = Rect::from_min_size(pos2(0.0, 0.0), vec2(4.0, 4.0));
        assert_eq!(pill_rect(tiny, tiny, full).width(), 0.0);
    }

    /// A canvas narrower than the pill between two sidebars doesn't shrink it: it reaches over
    /// them, centred on the canvas, and is moved along only as far as keeps it inside the window.
    #[test]
    fn the_pill_reaches_over_the_sidebars() {
        let full = main_width(GROUPS, false);
        let window = Rect::from_min_size(pos2(0.0, 0.0), vec2(full + 100.0, 800.0));
        let between = Rect::from_x_y_ranges(300.0..=full - 100.0, 40.0..=800.0);
        assert!(between.width() < full, "the canvas is narrower than the pill");
        let pill = pill_rect(between, window, full);
        assert_eq!(pill.width(), full, "full width over the sidebars");
        assert!(pill.min.x < between.min.x && pill.max.x > between.max.x, "{pill:?} over both sides of {between:?}");
        assert!(window.shrink(8.0).x_range().contains(pill.min.x) && window.shrink(8.0).x_range().contains(pill.max.x), "{pill:?} inside the window");
        // A canvas off to one side: the pill moves in rather than leaving the window.
        let off = Rect::from_x_y_ranges(window.max.x - 200.0..=window.max.x, 40.0..=800.0);
        let pill = pill_rect(off, window, full);
        assert!(pill.max.x <= window.max.x - 8.0 && pill.center().x < off.center().x, "{pill:?}");
    }

    /// The width the pill asks for is the width its items take — the groups, Actions and the end (the mode switcher, or a board's two buttons), PAD in from either end and one
    /// GAP apart — so its last item ends exactly PAD from its right edge.
    #[test]
    fn the_pill_is_as_wide_as_its_items() {
        let canvas = Rect::from_min_size(pos2(0.0, 0.0), vec2(1400.0, 800.0));
        for (groups, board) in [(GROUPS, false), (DEV_GROUPS, false), (BOARD_GROUPS, true)] {
            let pill = pill_rect(canvas, canvas, main_width(groups, board));
            let mut x = pill.min.x + PAD;
            for g in groups {
                x += TOOL_CELL + if g.has_flyout() { FLYOUT_GAP + FLYOUT_W } else { 0.0 } + GAP;
            }
            x += TOOL_CELL + GAP; // Actions
            let end = if board { 2.0 * TOOL_CELL + GAP } else { 5.0 * TOOL_CELL };
            assert!((x + end - (pill.max.x - PAD)).abs() < 0.01, "board {board}: {} vs {}", x + end, pill.max.x - PAD);
        }
    }

    /// The stroke widths `icon` paints with in a `size` box at `ppp` pixels per point.
    fn widths(ppp: f32, icon: Icon, size: f32) -> Vec<f32> {
        let ctx = egui::Context::default();
        let input = || {
            let mut i = egui::RawInput::default();
            i.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(ppp);
            i
        };
        ctx.run_ui(input(), |_| {}).textures_delta.clear();
        let mut out =
            ctx.run_ui(input(), |ui| icons::paint(ui.painter(), Rect::from_center_size(pos2(50.0, 50.0), vec2(size, size)), icon, Color32::WHITE));
        out.textures_delta.clear();
        assert_eq!(ctx.pixels_per_point(), ppp);
        let mut w: Vec<f32> = out
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                Shape::LineSegment { stroke, .. } => Some(stroke.width),
                Shape::Path(p) => Some(p.stroke.width),
                Shape::Rect(r) => Some(r.stroke.width),
                Shape::Mesh(mesh) => {
                    // Rounded strokes have four vertices across the strip. At the first
                    // full section the two antialias fringes span one pixel each.
                    let (inner, outer) = mesh
                        .vertices
                        .chunks_exact(4)
                        .map(|v| (v[1].pos.distance(v[2].pos), v[0].pos.distance(v[3].pos)))
                        .find(|(inner, outer)| (outer - inner - 2.0 / ppp).abs() < 0.0001)
                        .expect("full stroke cross section");
                    // Discard floating-point noise from measuring the painted vertices.
                    let width = (inner + outer) * 0.5;
                    Some((width * 10_000.0).round() / 10_000.0)
                }
                _ => None,
            })
            .filter(|w| *w > 0.0)
            .collect();
        w.dedup();
        w
    }

    /// The tool marks, their flyout carets and the smaller mode marks share one stroke
    /// width at the sizes the toolbar actually uses (#737, #738).
    #[test]
    fn toolbar_marks_share_one_stroke_width() {
        // At 1.75×, rounding to whole pixels gave the caret one pixel and the tool two.
        for ppp in [1.0, 1.5, 1.75, 2.0] {
            let mark = widths(ppp, Icon::Rectangle, GLYPH);
            assert_eq!(mark.len(), 1, "one width at {ppp}×: {mark:?}");
            assert_eq!(widths(ppp, Icon::Chevron, CARET), mark, "caret at {ppp}×");
            assert_eq!(widths(ppp, Icon::Code, GLYPH), mark, "mode mark at {ppp}×");
            for icon in [Icon::Draw, Icon::Design, Icon::Prototype, Icon::Timer, Icon::Code] {
                assert_eq!(widths(ppp, icon, MODE_GLYPH), mark, "{icon:?} at {ppp}×");
            }
            for icon in [Icon::Frame, Icon::Text, Icon::Annotate] {
                assert_eq!(widths(ppp, icon, GLYPH), mark, "{icon:?} at {ppp}×");
            }
        }
    }
}
