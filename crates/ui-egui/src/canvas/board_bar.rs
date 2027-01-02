//! Boards in the UI: the small bar floating over a board's selection (colour, shape, text size,
//! connector style; boards hide the Design panel until asked for), and the swatches it and the
//! board tools' flyouts share.

use crate::controls::EditorUi as _;
use egui::{Color32, CornerRadius, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use figcraft_doc::{
    BOARD_COLORS, BoardItem, BoardShape, CodeLanguage, NodeId, NodeKind, Routing, StackLayout, Stamp, Sticker, StrokeCap, TapePattern,
};
use figcraft_engine::ToolId;
use figcraft_engine::board::{BoardTool, MindSides, STICKY_SIZES, TEXT_SIZES};
use figcraft_engine::board_grid::GridStyle;
use serde_json::{Value, json};

use crate::FigApp;
use crate::a11y;
use crate::i18n::{tr, tr_noop};
use crate::icons::{self, Icon};
use crate::theme::{Tokens, semibold};
use crate::toolbar::Options;

/// What a swatch shows.
pub(crate) enum Mark {
    Color(figcraft_color::Color),
    Shape(BoardShape),
    Stamp(Stamp),
    Sticker(Sticker),
    Tape(TapePattern, figcraft_color::Color),
    Icon(Icon),
}

/// One choice of a board tool's flyout: its name, the tool's params, whether it is the tool's now.
pub(crate) struct Choice {
    pub label: &'static str,
    pub params: Value,
    pub on: bool,
    pub mark: Mark,
    /// The tool the choice picks when it isn't the group's own.
    pub tool: Option<ToolId>,
    /// The command it runs instead of picking a tool (More shapes opens its panel).
    pub run: Option<&'static str>,
}

/// The choices a board tool's flyout offers.
pub(crate) fn choices(options: Options, board: &BoardTool, current: ToolId) -> Vec<Choice> {
    match options {
        Options::Colors => BOARD_COLORS
            .iter()
            .map(|(n, c)| Choice {
                label: color_label(n),
                params: json!({"color": n}),
                on: board.sticky == *c,
                mark: Mark::Color(*c),
                tool: None,
                run: None,
            })
            .collect(),
        Options::Shapes => BoardShape::ALL
            .iter()
            .map(|b| Choice {
                label: b.label(),
                params: json!({"shape": b.id()}),
                on: current != ToolId::MindMap && board.shape == *b,
                mark: Mark::Shape(*b),
                tool: None,
                run: None,
            })
            .chain([Choice {
                label: ToolId::MindMap.label(),
                params: json!({}),
                on: current == ToolId::MindMap,
                mark: Mark::Icon(Icon::MindMap),
                tool: Some(ToolId::MindMap),
                run: None,
            }])
            // The further sets, in a panel beside the board.
            .chain([Choice {
                label: tr_noop("More shapes"),
                params: json!({}),
                on: false,
                mark: Mark::Icon(Icon::Dots),
                tool: None,
                run: Some("board.moreShapes"),
            }])
            .collect(),
        // The stamps, then the stickers the same tool places.
        Options::Stamps => Stamp::ALL
            .iter()
            .map(|b| Choice {
                label: b.label(),
                params: json!({"stamp": b.id()}),
                on: board.sticker.is_none() && board.stamp == *b,
                mark: Mark::Stamp(*b),
                tool: None,
                run: None,
            })
            .chain(Sticker::ALL.iter().map(|k| Choice {
                label: k.label(),
                params: json!({"sticker": k.id()}),
                on: board.sticker == Some((*k).into()),
                mark: Mark::Sticker(*k),
                tool: None,
                run: None,
            }))
            .collect(),
        Options::Tapes => TapePattern::ALL
            .iter()
            .map(|t| Choice {
                label: t.label(),
                params: json!({"pattern": t.id()}),
                on: board.tape == *t,
                mark: Mark::Tape(*t, board.tape_color),
                tool: None,
                run: None,
            })
            .collect(),
        Options::None => Vec::new(),
    }
}

/// A board or ink colour's name as the UI says it.
pub(crate) fn color_label(name: &str) -> &'static str {
    match name {
        "black" => tr_noop("Black"),
        "yellow" => tr_noop("Yellow"),
        "orange" => tr_noop("Orange"),
        "red" => tr_noop("Red"),
        "pink" => tr_noop("Pink"),
        "violet" => tr_noop("Violet"),
        "blue" => tr_noop("Blue"),
        "green" => tr_noop("Green"),
        _ => tr_noop("Gray"),
    }
}

/// Paint `mark` in `r`: a colour chip, a shape's outline in `ink`, a stamp badge or a sticker.
pub(crate) fn paint_choice(p: &egui::Painter, r: Rect, mark: &Mark, ink: Color32) {
    match mark {
        Mark::Color(c) => {
            p.rect_filled(r, CornerRadius::same(4), c32(*c));
            p.rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, Color32::from_black_alpha(40)), StrokeKind::Inside);
        }
        Mark::Shape(s) => {
            let path = s.path(14.0, 14.0);
            let path = figcraft_geom::Affine::translate((1.0, 1.0)) * path;
            icons::paint_outlines(p, r, 16.0, &[(&path, false)], ink, 1.2);
        }
        Mark::Icon(icon) => icons::paint(p, r, *icon, ink),
        Mark::Tape(t, c) => {
            // A short strip of the tape, as the canvas draws it, across the swatch.
            let (len, w) = (64.0, figcraft_doc::TAPE_WIDTH);
            let at = figcraft_geom::Affine::translate((0.0, (len - w) / 2.0));
            let (outline, print) = (at * figcraft_doc::tape_outline(len, w), at * t.path(len, w));
            icons::paint_outlines(p, r, len, &[(&outline, true)], c32(*c), 1.0);
            icons::paint_outlines(p, r, len, &[(&print, true)], Color32::from_black_alpha(70), 1.0);
            icons::paint_outlines(p, r, len, &[(&outline, false)], ink, 2.0);
        }
        Mark::Stamp(s) => {
            p.circle_filled(r.center(), r.width().min(r.height()) / 2.0, c32(s.color()));
            let parts: Vec<(figcraft_geom::BezPath, bool)> =
                s.mark().iter().filter_map(|m| figcraft_geom::BezPath::from_svg(m.d).ok().map(|b| (b, m.filled))).collect();
            let refs: Vec<(&figcraft_geom::BezPath, bool)> = parts.iter().map(|(b, f)| (b, *f)).collect();
            icons::paint_outlines(p, r, figcraft_doc::STAMP_SIZE, &refs, Color32::WHITE, 3.0);
        }
        Mark::Sticker(k) => {
            // Its parts in their own colours, bottom first, as the canvas draws them.
            for part in k.parts() {
                if let Ok(path) = figcraft_geom::BezPath::from_svg(part.d) {
                    icons::paint_outlines(p, r, figcraft_doc::STICKER_SIZE, &[(&path, true)], c32(part.color), 1.0);
                }
            }
        }
    }
}

fn c32(c: figcraft_color::Color) -> Color32 {
    let [r, g, b, a] = c.to_rgba8();
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

/// What the selection has that the bar can change.
#[derive(Default)]
struct Has {
    /// Two or more stickies selected, with nothing else but stamps and stickers on them: the
    /// stickies, for the sort menu (empty for none).
    sort: Vec<NodeId>,
    color: bool,
    shape: Option<BoardShape>,
    text: bool,
    /// The first selected sticky's text size: stickies take a size menu (not the S/M/L/XL cells)
    /// when they are the only text-bearing objects selected.
    sticky: Option<f64>,
    connector: Option<Line>,
    /// Every selected board object is a connector: the colour part offers any colour too.
    only_lines: bool,
    table: bool,
    /// The first selected code block's language: the bar ends in the language menu.
    code: Option<CodeLanguage>,
    /// One link card selected: the bar offers to open its page and to refresh its preview.
    link: Option<NodeId>,
    /// One layer with an image fill selected: the bar offers to crop it (`image.crop`).
    crop: Option<NodeId>,
    /// The sides the first selected mind map node's map grows on: the bar ends in the layout menu.
    mind: Option<MindSides>,
    /// The first selected strip of tape's pattern, and the selected strips: the pattern menu.
    tape: Option<(TapePattern, Vec<NodeId>)>,
    /// One sticky stack selected, and how it lies: the bar ends in the stack menu.
    stack: Option<StackLayout>,
}

/// The selected connectors' line as the bar shows it (the first one's), and their ids.
struct Line {
    routing: Routing,
    start: StrokeCap,
    end: StrokeCap,
    weight: f64,
    dashed: bool,
    /// Every selected connector is a mind map's branch: no line types.
    branch: bool,
    /// The first connector's start lies to the right of its end on the canvas, so the bar shows its
    /// end point's menu first (#1744).
    start_right: bool,
    ids: Vec<NodeId>,
}

/// What the selected board objects take from the bar (layers that aren't board objects, a section
/// say, are left out); `None` when none takes anything.
fn has(app: &FigApp) -> Option<Has> {
    let ds = app.session.ds().ok()?;
    let mut h = Has::default();
    let mut stickies = Vec::new();
    let mut others = false;
    for n in ds.selection.iter().filter_map(|id| ds.doc.node(*id)) {
        others |= n.board.is_some() && !matches!(n.board, Some(BoardItem::Connector(_)));
        match &n.board {
            Some(BoardItem::Sticky { .. }) => {
                stickies.push(n.id);
                h.color = true;
                let size = figcraft_engine::board::text_of(&ds.doc, n.id)
                    .and_then(|t| ds.doc.node(t))
                    .and_then(|t| t.kind.text())
                    .map_or(figcraft_engine::board::STICKY_TEXT_SIZE, |t| t.style.font_size);
                h.sticky.get_or_insert(size);
            }
            Some(BoardItem::Ink) => h.color = true,
            Some(BoardItem::Shape { shape, .. }) => {
                h.color = true;
                h.text = true;
                h.shape = Some(*shape);
            }
            Some(BoardItem::Connector(c)) => {
                h.color = true;
                let s = &n.stroke;
                let line = h.connector.get_or_insert_with(|| Line {
                    routing: c.routing,
                    start: s.cap_start,
                    end: s.cap_end,
                    weight: s.weight,
                    dashed: !s.dashes.is_empty(),
                    branch: true,
                    start_right: start_right(&ds.doc, c),
                    ids: Vec::new(),
                });
                line.branch &= c.branch;
                line.ids.push(n.id);
            }
            Some(BoardItem::MindNode { .. }) => {
                // A node's text takes the board colours as its colour.
                h.color = true;
                h.text = true;
                h.mind = h.mind.or_else(|| figcraft_engine::board::mind_sides(&ds.doc, n.id));
            }
            Some(BoardItem::Label { .. }) => h.text = true,
            Some(BoardItem::Table) => {
                h.table = true;
                h.color = true;
            }
            Some(BoardItem::CodeBlock { language }) => {
                h.code.get_or_insert(*language);
            }
            Some(BoardItem::Link { .. }) if ds.selection.len() == 1 => h.link = Some(n.id),
            Some(BoardItem::Tape { pattern, .. }) => {
                h.color = true;
                h.tape.get_or_insert_with(|| (*pattern, Vec::new())).1.push(n.id);
            }
            Some(BoardItem::Stack { layout }) => {
                // A stack's colour is its stickies'.
                h.color = true;
                if ds.selection.len() == 1 {
                    h.stack = Some(*layout);
                }
            }
            None if ds.selection.len() == 1 && n.kind.is_shape() && figcraft_engine::cmd::image::top_image_fill(n).is_some() => h.crop = Some(n.id),
            Some(BoardItem::Stamp { .. } | BoardItem::Sticker { .. } | BoardItem::Link { .. } | BoardItem::StackCount) | None => {}
        }
    }
    // A marquee over stamped stickies takes their stamps too.
    if stickies.len() >= 2 {
        let set: std::collections::HashSet<NodeId> = stickies.iter().copied().collect();
        let on_sticky = |id: &NodeId| ds.doc.node(*id).and_then(|n| n.board.as_ref()?.stuck_on()?).is_some_and(|on| set.contains(&on));
        if ds.selection.iter().all(|id| set.contains(id) || on_sticky(id)) {
            h.sort = stickies;
        }
    }
    h.only_lines = h.connector.is_some() && !others;
    (h.color
        || h.text
        || h.connector.is_some()
        || h.table
        || h.code.is_some()
        || h.link.is_some()
        || h.crop.is_some()
        || h.mind.is_some()
        || h.tape.is_some()
        || h.stack.is_some())
    .then_some(h)
}

const CELL: f32 = 28.0;
pub(crate) const SWATCH: f32 = 20.0;
pub(crate) const GAP: f32 = 4.0;
/// The room each part takes after its controls (the divider and the gap around it).
pub(crate) const PART_END: f32 = 8.0;
/// The width of the colours part, without the wheel.
pub(crate) const COLOR_PART_W: f32 = BOARD_COLORS.len() as f32 * (SWATCH + GAP) + PART_END;
/// The sticky size menu's width: its name ("Extra large") and the chevron.
const STICKY_W: f32 = 96.0;
/// The language menu's width: its name ("JavaScript") and the chevron.
const LANGUAGE_W: f32 = 104.0;
/// The Open link button's width.
pub(crate) const OPEN_W: f32 = 88.0;
/// The Refresh preview button's width.
const REFRESH_W: f32 = 116.0;
/// The mind map layout menu's width: its name ("Both sides") and the chevron.
const MIND_W: f32 = 92.0;
/// The tape pattern menu's width: its name ("Striped tape") and the chevron.
const TAPE_W: f32 = 104.0;
/// The stack menu's width: its name ("Fan out") and the chevron.
const STACK_W: f32 = 84.0;

impl Has {
    /// The bar's width for these parts.
    fn width(&self) -> f32 {
        let mut w = 8.0;
        if self.color {
            w += COLOR_PART_W;
            if self.only_lines {
                w += SWATCH + GAP;
            }
        }
        if self.shape.is_some() {
            w += CELL + 12.0 + GAP + PART_END;
        }
        if self.sticky.is_some() && !self.text {
            w += STICKY_W + PART_END;
        }
        if self.text {
            w += TEXT_SIZES.len() as f32 * (CELL + 2.0) + PART_END;
        }
        if self.connector.is_some() {
            w += LINE_W - if self.connector.as_ref().is_some_and(|l| l.branch) { ROUTING_W } else { 0.0 };
        }
        if self.table {
            w += crate::board_picker::TABLE_PART_W;
        }
        if self.code.is_some() {
            w += LANGUAGE_W + PART_END;
        }
        if self.link.is_some() || self.crop.is_some() {
            w += OPEN_W;
        }
        if self.link.is_some() {
            w += REFRESH_W;
        }
        if self.mind.is_some() {
            w += MIND_W + PART_END;
        }
        if self.tape.is_some() {
            w += TAPE_W + PART_END;
        }
        if !self.sort.is_empty() {
            w += SORT_W + PART_END;
        }
        if self.stack.is_some() {
            w += STACK_W + PART_END;
        }
        w
    }
}

/// Where a bar `size` big goes for the selection's screen box `sel`: centred above it, below it
/// when there is no room above, inside the canvas.
pub(crate) fn place(sel: Rect, size: egui::Vec2, canvas: Rect) -> Pos2 {
    let w = size.x;
    let cx = sel.center().x.clamp(canvas.min.x + w / 2.0 + 8.0, (canvas.max.x - w / 2.0 - 8.0).max(canvas.min.x + w / 2.0 + 8.0));
    let above = sel.min.y - 14.0 - size.y;
    let y = if above > canvas.min.y + 8.0 { above } else { (sel.max.y + 14.0).min(canvas.max.y - size.y - 80.0) };
    pos2(cx - w / 2.0, y)
}

/// The bar above a board's selection, while nothing is being dragged (a "+" handle included) and
/// the file can be edited.
pub fn show(app: &mut FigApp, ctx: &egui::Context) {
    let editable = app.session.active_read_only().is_none();
    if app.session.tool.busy() || !editable || !app.session.doc().is_ok_and(figcraft_engine::board::is_board) || crate::board_connect::dragging(ctx) {
        return;
    }
    let Some(h) = has(app) else { return };
    let Some(b) = app.session.ds().ok().and_then(|ds| ds.doc.bounds_of(&ds.selection)) else { return };
    let mut sel = Rect::from_two_pos(app.to_screen(b.x0, b.y0), app.to_screen(b.x1, b.y1));
    // Clear of the "+" handles above and below a sticky or shape.
    if crate::board_connect::shown(app) {
        sel = sel.expand2(vec2(0.0, crate::board_connect::REACH));
    }
    // Clear of the "+" below an org chart's node too.
    if crate::mind_handles::below(app) {
        sel.max.y += crate::board_connect::REACH;
    }
    let size = vec2(h.width(), 40.0);
    let at = place(sel, size, app.canvas.rect);
    let t = Tokens::get(ctx);
    egui::Area::new(egui::Id::unique("board_bar")).fixed_pos(at).order(egui::Order::Middle).show(ctx, |ui| {
        let rect = bar(ui, size, &t);
        let cy = rect.center().y;
        let mut x = rect.min.x + 8.0;
        if h.color {
            let lines = h.connector.as_ref().filter(|_| h.only_lines).map(|l| l.ids.as_slice());
            x = color_part(app, ui, x, cy, &t, lines);
        }
        if let Some(shape) = h.shape {
            x = shape_part(app, ui, shape, pos2(x, cy), &t);
        }
        if h.text {
            x = size_part(app, ui, x, cy, &t);
        } else if let Some(size) = h.sticky {
            x = sticky_size_part(app, ui, size, pos2(x, cy), &t);
        }
        if h.table {
            x = crate::board_picker::table_part(app, ui, x, cy, &t);
        }
        if let Some(language) = h.code {
            x = language_part(app, ui, language, pos2(x, cy), &t);
        }
        if let Some(sides) = h.mind {
            x = mind_part(app, ui, sides, pos2(x, cy), &t);
        }
        if let Some((pattern, ids)) = &h.tape {
            x = tape_part(app, ui, *pattern, ids, pos2(x, cy), &t);
        }
        if !h.sort.is_empty() {
            x = sort_part(app, ui, &h.sort, pos2(x, cy), &t);
        }
        if let Some(layout) = h.stack {
            x = stack_part(app, ui, layout, pos2(x, cy), &t);
        }
        if let Some(line) = &h.connector {
            line_part(app, ui, line, pos2(x, cy), &t);
        }
        if let Some(id) = h.link {
            button_part(app, ui, ("bb_open_link", tr("Open link")), ("board.openLink", json!({"id": id})), pos2(x, cy), &t);
            refresh_part(app, ui, id, pos2(x + OPEN_W, cy), &t);
        }
        if let Some(id) = h.crop {
            button_part(app, ui, ("bb_crop", tr("Crop image")), ("image.crop", json!({"ids": [id]})), pos2(x, cy), &t);
        }
    });
}

/// A floating bar `size` big where `ui` starts (its shadow, panel and border); its rect.
pub(crate) fn bar(ui: &mut Ui, size: egui::Vec2, t: &Tokens) -> Rect {
    let (rect, _) = ui.allocate_exact_size(size, Sense::click());
    a11y::container_bounds(ui, rect);
    let p = ui.painter();
    p.rect_filled(rect.expand(2.0).translate(vec2(0.0, 1.0)), CornerRadius::same(crate::theme::PANEL_RADIUS + 2), Color32::from_black_alpha(18));
    p.rect_filled(rect, CornerRadius::same(crate::theme::PANEL_RADIUS), t.panel);
    p.rect_stroke(rect, CornerRadius::same(crate::theme::PANEL_RADIUS), Stroke::new(1.0, t.border), StrokeKind::Inside);
    rect
}

/// The board colours from `x` (`board.setColor`), and for connectors `lines` any colour in the
/// colour picker; where the next part starts.
fn color_part(app: &mut FigApp, ui: &mut Ui, mut x: f32, cy: f32, t: &Tokens, lines: Option<&[NodeId]>) -> f32 {
    for (i, (name, c)) in BOARD_COLORS.iter().enumerate() {
        let r = Rect::from_center_size(pos2(x + SWATCH / 2.0, cy), vec2(SWATCH, SWATCH));
        let resp = ui.interact(r, ui.scope_id().with(("bb_color", i)), Sense::click()).on_hover_text(tr(color_label(name)));
        a11y::button(&resp, tr(color_label(name)));
        if resp.hovered() {
            ui.painter().rect_filled(r.expand(2.0), CornerRadius::same(6), t.hover);
        }
        paint_choice(ui.painter(), r, &Mark::Color(*c), t.icon);
        if resp.clicked() {
            let cells = figcraft_engine::board_table::active_cells(&app.session);
            app.run("board.setColor", if cells.is_empty() { json!({"color": name}) } else { json!({"ids": cells, "color": name}) });
        }
        x += SWATCH + GAP;
    }
    if let Some(ids) = lines {
        let r = Rect::from_center_size(pos2(x + SWATCH / 2.0, cy), vec2(SWATCH, SWATCH));
        let resp = ui.interact(r, ui.scope_id().with("bb_color_any"), Sense::click()).on_hover_text(tr("Edit colour"));
        a11y::button(&resp, tr("Edit colour"));
        if resp.hovered() {
            ui.painter().rect_filled(r.expand(2.0), CornerRadius::same(6), t.hover);
        }
        paint_wheel(ui.painter(), r.center(), SWATCH / 2.0 - 1.0);
        app.picker_control(crate::colorpicker::PickerTarget::Paint { fills: false, index: 0, ids: ids.to_vec() }, &resp);
        x += SWATCH + GAP;
    }
    divider(x)
}

/// A small colour wheel: the button for any colour.
pub(crate) fn paint_wheel(p: &egui::Painter, c: Pos2, r: f32) {
    const STEPS: usize = 12;
    let at = |i: usize| {
        let a = i as f32 / STEPS as f32 * std::f32::consts::TAU;
        c + vec2(a.cos(), a.sin()) * r
    };
    for i in 0..STEPS {
        let hue = egui::ecolor::Hsva::new(i as f32 / STEPS as f32, 0.75, 0.95, 1.0);
        p.add(egui::Shape::convex_polygon(vec![c, at(i), at(i + 1)], Color32::from(hue), Stroke::NONE));
    }
    p.circle_filled(c, r * 0.4, Color32::WHITE);
}

/// Shapes in a row of the shape menu.
const SHAPE_COLUMNS: usize = 6;

/// The shape menu at `at` (its left edge and middle), showing `shape`; where the next part starts.
fn shape_part(app: &mut FigApp, ui: &mut Ui, shape: BoardShape, at: Pos2, t: &Tokens) -> f32 {
    let r = Rect::from_min_size(pos2(at.x, at.y - CELL / 2.0), vec2(CELL + 12.0, CELL));
    let resp = ui.interact(r, ui.scope_id().with("bb_shape"), Sense::click()).on_hover_text(tr("Shape"));
    a11y::menu_button(&resp, tr("Shape"), a11y::menu_open(&resp));
    if resp.hovered() {
        ui.painter().rect_filled(r, CornerRadius::same(5), t.hover);
    }
    paint_choice(ui.painter(), Rect::from_center_size(pos2(r.min.x + CELL / 2.0, at.y), vec2(18.0, 18.0)), &Mark::Shape(shape), t.icon);
    icons::paint(ui.painter(), Rect::from_center_size(pos2(r.max.x - 7.0, at.y), vec2(12.0, 12.0)), Icon::Chevron, t.icon_secondary);
    crate::right::menu_popup(&resp).show(|ui| {
        // A grid of outlines, named on hover (a list of them all would run off the screen).
        egui::Grid::new("bb_shapes").spacing(vec2(2.0, 2.0)).show(ui, |ui| {
            for (i, b) in BoardShape::ALL.into_iter().enumerate() {
                let (r, cell) = ui.allocate_exact_size(vec2(CELL, CELL), Sense::click());
                let cell = cell.on_hover_text(tr(b.label()));
                a11y::menu_item(&cell, tr(b.label()), "", Some(b == shape));
                let lit = b == shape || cell.hovered();
                if lit {
                    ui.painter().rect_filled(r, CornerRadius::same(5), t.menu_hover);
                }
                // The menu is the theme's popup (white in the light theme): the theme's icon
                // colour, white only on the green highlight.
                paint_choice(ui.painter(), r.shrink(6.0), &Mark::Shape(b), if lit { t.menu_text } else { t.icon });
                if cell.clicked() {
                    app.run("board.setStyle", json!({"shape": b.id()}));
                    ui.close();
                }
                if i % SHAPE_COLUMNS == SHAPE_COLUMNS - 1 {
                    ui.end_row();
                }
            }
        });
    });
    divider(at.x + CELL + 12.0 + GAP)
}

/// The text sizes from `x` (`board.setStyle {fontSize}`); where the next part starts.
fn size_part(app: &mut FigApp, ui: &mut Ui, mut x: f32, cy: f32, t: &Tokens) -> f32 {
    for (label, size) in TEXT_SIZES {
        let r = Rect::from_center_size(pos2(x + CELL / 2.0, cy), vec2(CELL, CELL));
        let resp = ui.interact(r, ui.scope_id().with(("bb_size", label)), Sense::click()).on_hover_text(tr("Text size"));
        a11y::button(&resp, &format!("{} {label}", tr("Text size")));
        if resp.hovered() {
            ui.painter().rect_filled(r, CornerRadius::same(5), t.hover);
        }
        ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, label, semibold(11.0), t.text);
        if resp.clicked() {
            app.run("board.setStyle", json!({"fontSize": size}));
        }
        x += CELL + 2.0;
    }
    divider(x)
}

/// A sticky size's name as the UI says it (`None` when no entry has that size).
fn sticky_size_label(size: f64) -> Option<&'static str> {
    STICKY_SIZES.iter().find(|(_, s)| (*s - size).abs() < 0.01).map(|(name, _)| match *name {
        "Small" => tr_noop("Small"),
        "Medium" => tr_noop("Medium"),
        "Large" => tr_noop("Large"),
        "Extra large" => tr_noop("Extra large"),
        _ => tr_noop("Huge"),
    })
}

/// The sticky text size menu at `at` (its left edge and middle), showing `size` by name, or as a
/// number when no entry has it; `board.setStyle {fontSize}`; where the next part starts.
fn sticky_size_part(app: &mut FigApp, ui: &mut Ui, size: f64, at: Pos2, t: &Tokens) -> f32 {
    let tip = tr("Text size");
    let name = sticky_size_label(size).map_or_else(|| format!("{}", (size * 100.0).round() / 100.0), |l| tr(l).to_string());
    let resp = menu_button(ui, (at, STICKY_W), "bb_sticky_size", (tip, tip), &name, t);
    crate::right::menu_popup(&resp).show(|ui| {
        for (name, value) in STICKY_SIZES {
            let label = sticky_size_label(value).unwrap_or(name);
            if crate::right::menu_check(ui, (value - size).abs() < 0.01, tr(label), "") {
                app.run("board.setStyle", json!({"fontSize": value}));
                ui.close();
            }
        }
    });
    divider(at.x + STICKY_W)
}

/// The code language menu at `at` (its left edge and middle), showing `language`:
/// `board.setLanguage` on the selected blocks; where the next part starts.
fn language_part(app: &mut FigApp, ui: &mut Ui, language: CodeLanguage, at: Pos2, t: &Tokens) -> f32 {
    let (tip, name) = (tr("Language"), tr(language.label()));
    let resp = menu_button(ui, (at, LANGUAGE_W), "bb_language", (tip, &format!("{tip} {name}")), name, t);
    crate::right::menu_popup(&resp).show(|ui| {
        for l in CodeLanguage::ALL {
            if crate::right::menu_check(ui, l == language, tr(l.label()), "") {
                app.run("board.setLanguage", json!({"language": l.id()}));
                ui.close();
            }
        }
    });
    divider(at.x + LANGUAGE_W)
}

/// A text button of the bar at `at` (its left edge and middle), named `label`: runs `cmd` with
/// `params` (Open link on a card, Crop image on an image); whether it ran.
pub(crate) fn button_part(
    app: &mut FigApp,
    ui: &mut Ui,
    (key, label): (&str, &str),
    (cmd, params): (&str, serde_json::Value),
    at: Pos2,
    t: &Tokens,
) -> bool {
    text_button(ui, (at, OPEN_W), key, label, t) && app.run(cmd, params).is_some()
}

/// The Refresh preview button at `at` (its left edge and middle) for link card `id`:
/// `board.linkPreview` read again in the background, like a paste's.
fn refresh_part(app: &mut FigApp, ui: &mut Ui, id: NodeId, at: Pos2, t: &Tokens) {
    if text_button(ui, (at, REFRESH_W), "bb_refresh_link", tr("Refresh preview"), t)
        && let Err(e) = app.session.start_background_each("board.linkPreview", json!({"id": id}))
    {
        app.failed("board.linkPreview", &e);
    }
}

/// A text button `w` wide at `at` (its left edge and middle) saying `label`; whether it was clicked.
fn text_button(ui: &mut Ui, (at, w): (Pos2, f32), key: &str, label: &str, t: &Tokens) -> bool {
    let r = Rect::from_min_size(pos2(at.x, at.y - CELL / 2.0), vec2(w - 8.0, CELL));
    let resp = ui.interact(r, ui.scope_id().with(key), Sense::click());
    a11y::button(&resp, label);
    if resp.hovered() {
        ui.painter().rect_filled(r, CornerRadius::same(5), t.hover);
    }
    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, label, semibold(11.0), t.text);
    resp.clicked()
}

/// The tape pattern menu at `at` (its left edge and middle), showing `pattern`:
/// `board.setTapePattern` on the selected strips `ids`, a picture from a file too; where the next
/// part starts.
fn tape_part(app: &mut FigApp, ui: &mut Ui, pattern: TapePattern, ids: &[NodeId], at: Pos2, t: &Tokens) -> f32 {
    let (tip, name) = (tr("Pattern"), tr(pattern.label()));
    let resp = menu_button(ui, (at, TAPE_W), "bb_tape_pattern", (tip, &format!("{tip} {name}")), name, t);
    crate::right::menu_popup(&resp).show(|ui| {
        for p in TapePattern::ALL {
            if crate::right::menu_check(ui, p == pattern, tr(p.label()), "") {
                app.run("board.setTapePattern", json!({"ids": ids, "pattern": p.id()}));
                ui.close();
            }
        }
        ui.rule();
        if crate::right::menu_check(ui, pattern == TapePattern::Image, tr("Image…"), "") {
            let ids = ids.to_vec();
            app.pick_file(tr("Choose image"), &crate::colorpicker::IMAGE_FILES, true, move |app, file| {
                let mut params = json!({"ids": ids, "pattern": TapePattern::Image.id()});
                for key in ["path", "data"] {
                    if let Some(v) = file.get(key) {
                        params[key] = v.clone();
                    }
                }
                app.run("board.setTapePattern", params);
            });
            ui.close();
        }
    });
    divider(at.x + TAPE_W)
}

/// The mind map layout menu at `at` (its left edge and middle), showing the sides `sides` the map
/// grows on: `board.mindMapLayout` on the selected node's map; where the next part starts.
fn mind_part(app: &mut FigApp, ui: &mut Ui, sides: MindSides, at: Pos2, t: &Tokens) -> f32 {
    let (tip, name) = (tr("Layout"), tr(sides.label()));
    let resp = menu_button(ui, (at, MIND_W), "bb_mind_layout", (tip, &format!("{tip} {name}")), name, t);
    crate::right::menu_popup(&resp).show(|ui| {
        for m in MindSides::ALL {
            if crate::right::menu_check(ui, m == sides, tr(m.label()), "") {
                app.run("board.mindMapLayout", json!({"layout": m.id()}));
                ui.close();
            }
        }
        ui.rule();
        // The map's outline is a section of the board's side panel.
        if crate::right::menu_check(ui, app.ui.board_panel, tr("Outline"), "") {
            app.run("view.design", json!({}));
            ui.close();
        }
        if let Some(node) = figcraft_engine::board::mind_node_target(&app.session) {
            crate::right::submenu(ui, tr("Branch colour"), |ui| {
                for (name, color) in BOARD_COLORS {
                    if crate::right::menu_item_with(ui, tr(color_label(name)), "", SWATCH, |p, r, _| {
                        let at = pos2(r.right() - SWATCH, r.center().y);
                        paint_choice(p, Rect::from_center_size(at, vec2(SWATCH, SWATCH)), &Mark::Color(color), t.icon);
                    }) {
                        app.run("board.mindMapBranchColor", json!({"id": node, "color": name}));
                        ui.close();
                    }
                }
            });
        }
        mind_image_items(app, ui);
    });
    divider(at.x + MIND_W)
}

const SORT_W: f32 = 68.0;

fn sort_part(app: &mut FigApp, ui: &mut Ui, ids: &[NodeId], at: Pos2, t: &Tokens) -> f32 {
    let tip = tr("Sort stickies");
    let resp = menu_button(ui, (at, SORT_W), "bb_sort", (tip, tip), tr("Sort"), t);
    crate::right::menu_popup(&resp).show(|ui| {
        for (key, label) in [("color", tr("Color")), ("author", tr("Author")), ("stamps", tr("Stamp count"))] {
            if crate::right::menu_item(ui, label, "") {
                app.run("board.sort", json!({"by": key, "ids": ids}));
                ui.close();
            }
        }
    });
    divider(at.x + SORT_W)
}

/// The name the stack menu shows for `layout`.
fn stack_label(layout: StackLayout) -> &'static str {
    match layout {
        StackLayout::Pile => tr_noop("Piled"),
        StackLayout::Fan => tr_noop("Fan out"),
    }
}

/// The sticky stack menu at `at` (its left edge and middle), showing how the selected stack lies:
/// pile it up or fan it out (`board.stackLayout`), or spread it into a grid of loose stickies
/// (`board.spreadStack`); where the next part starts.
fn stack_part(app: &mut FigApp, ui: &mut Ui, layout: StackLayout, at: Pos2, t: &Tokens) -> f32 {
    let (tip, name) = (tr("Stack"), tr(stack_label(layout)));
    let resp = menu_button(ui, (at, STACK_W), "bb_stack", (tip, &format!("{tip} {name}")), name, t);
    crate::right::menu_popup(&resp).show(|ui| {
        for l in [StackLayout::Pile, StackLayout::Fan] {
            if crate::right::menu_check(ui, l == layout, tr(stack_label(l)), "") {
                app.run("board.stackLayout", json!({"layout": l.id()}));
                ui.close();
            }
        }
        ui.rule();
        if crate::right::menu_check(ui, false, tr("Spread into a grid"), "") {
            app.run("board.spreadStack", json!({}));
            ui.close();
        }
    });
    divider(at.x + STACK_W)
}

/// The layout menu's picture entries for the selected mind map node: a picture from a file above
/// its text (`board.mindMapImage`, in place of the one it has), and Remove image when it has one.
fn mind_image_items(app: &mut FigApp, ui: &mut Ui) {
    let Some(node) = figcraft_engine::board::mind_node_target(&app.session) else { return };
    let has = app.session.doc().is_ok_and(|d| figcraft_engine::board::mind_has_image(d, node));
    ui.rule();
    if crate::right::menu_check(ui, false, tr("Image…"), "") {
        app.pick_file(tr("Choose image"), &crate::colorpicker::IMAGE_FILES, true, move |app, file| {
            let mut params = json!({"id": node});
            for key in ["path", "data"] {
                if let Some(v) = file.get(key) {
                    params[key] = v.clone();
                }
            }
            app.run("board.mindMapImage", params);
        });
        ui.close();
    }
    if has && crate::right::menu_check(ui, false, tr("Remove image"), "") {
        app.run("board.mindMapRemoveImage", json!({"id": node}));
        ui.close();
    }
}

/// A menu button of the bar at `at` (its left edge and middle) and that wide, named `tip` on hover
/// and `spoken` to a screen reader (which starts with `tip`), showing `name` and a chevron.
pub(crate) fn menu_button(ui: &mut Ui, (at, w): (Pos2, f32), key: &str, (tip, spoken): (&str, &str), name: &str, t: &Tokens) -> egui::Response {
    let r = Rect::from_min_size(pos2(at.x, at.y - CELL / 2.0), vec2(w, CELL));
    let resp = ui.interact(r, ui.scope_id().with(key), Sense::click()).on_hover_text(tip);
    a11y::menu_button(&resp, spoken, a11y::menu_open(&resp));
    if resp.hovered() {
        ui.painter().rect_filled(r, CornerRadius::same(5), t.hover);
    }
    ui.painter().text(pos2(r.min.x + 8.0, at.y), egui::Align2::LEFT_CENTER, name, semibold(11.0), t.text);
    icons::paint(ui.painter(), Rect::from_center_size(pos2(r.max.x - 9.0, at.y), vec2(12.0, 12.0)), Icon::Chevron, t.icon_secondary);
    resp
}

/// A start or end point menu's width: the end's picture and the menu's chevron.
const CAP_W: f32 = 62.0;
/// The line style menu's width.
const STYLE_W: f32 = CELL + 12.0;
/// The connector part's width: the three routings, the two ends and the line style.
const LINE_W: f32 = ROUTING_W + 2.0 * CAP_W + 2.0 + 8.0 + STYLE_W + PART_END;
/// The three routing cells and the divider after them (a mind map's branch has none).
const ROUTING_W: f32 = 3.0 * (CELL + 2.0) + 8.0;
/// The weights the line style menu offers.
const WEIGHTS: [f64; 4] = [1.0, 2.0, 4.0, 6.0];
/// A dashed connector's dashes and gaps.
const DASHES: [f64; 2] = [8.0, 6.0];

/// The connector types, as the bar and the "+" picker offer them: icon, translated name, routing.
pub(crate) fn routings() -> [(Icon, &'static str, Routing); 3] {
    [
        (Icon::Line, tr("Straight"), Routing::Straight),
        (Icon::Connector, tr("Elbow"), Routing::Elbow),
        (Icon::CurvedConnector, tr("Curved"), Routing::Curved),
    ]
}

/// A connector's routing (straight, elbow, curved), its start and end points and its line style at
/// `at`, as they are now (`line`): `board.setStyle`, and the stroke's dashes and weight.
fn line_part(app: &mut FigApp, ui: &mut Ui, line: &Line, at: Pos2, t: &Tokens) {
    let mut x = at.x;
    if !line.branch {
        for (i, (icon, tip, routing)) in routings().into_iter().enumerate() {
            let r = Rect::from_center_size(pos2(x + CELL / 2.0, at.y), vec2(CELL, CELL));
            if crate::toolbar::tool_cell(ui, t, r, ("bb_line", i), icon, line.routing == routing, tip).clicked() {
                app.run("board.setStyle", json!({"style": routing.id()}));
            }
            x += CELL + 2.0;
        }
        x = divider(x - 2.0);
    }
    // Each end's menu sits on the side where that end lies on the canvas, so the left menu sets
    // the left end whichever way the connector was drawn (#1744).
    let ends = if line.start_right { [(false, line.end), (true, line.start)] } else { [(true, line.start), (false, line.end)] };
    for (i, (start, cap)) in ends.into_iter().enumerate() {
        cap_menu(app, ui, t, pos2(x, at.y), start, cap, i == 0);
        x += CAP_W + 2.0;
    }
    x = divider(x - 2.0);
    style_menu(app, ui, t, pos2(x, at.y), line);
}

/// Whether connector `c`'s start lies to the right of its end on the canvas.
fn start_right(doc: &figcraft_doc::Document, c: &figcraft_doc::Connector) -> bool {
    let points = figcraft_engine::board::route(doc, c).unwrap_or_default();
    matches!((points.first(), points.last()), (Some(a), Some(b)) if a.x > b.x)
}

/// The menu of a connector's start (`start`) or end point at `at` (its left edge and middle),
/// showing `cap`, its pictures pointing left when it is the left one of the two (`left`).
fn cap_menu(app: &mut FigApp, ui: &mut Ui, t: &Tokens, at: Pos2, start: bool, cap: StrokeCap, left: bool) {
    let r = Rect::from_min_size(pos2(at.x, at.y - CELL / 2.0), vec2(CAP_W, CELL));
    let label = if start { tr("Start point") } else { tr("End point") };
    let resp = ui.interact(r, ui.scope_id().with(("bb_cap", start)), Sense::click()).on_hover_text(label);
    a11y::menu_button(&resp, label, a11y::menu_open(&resp));
    if resp.hovered() {
        ui.painter().rect_filled(r, CornerRadius::same(5), t.hover);
    }
    // The picture ends 14 before the rectangle it is given: 4 in from this cell's left edge.
    let art = Rect::from_min_max(pos2(r.min.x, r.min.y), pos2(r.min.x + 62.0, r.max.y));
    crate::right::cap_art(ui.painter(), art, t.icon, cap, left);
    icons::paint(ui.painter(), Rect::from_center_size(pos2(r.max.x - 7.0, at.y), vec2(12.0, 12.0)), Icon::Chevron, t.icon_secondary);
    let key = if start { "startCap" } else { "endCap" };
    crate::right::menu_popup(&resp).show(|ui| {
        for c in StrokeCap::ALL {
            let art = |p: &egui::Painter, row: Rect, ink: Color32| crate::right::cap_art(p, row, ink, c, left);
            if crate::right::menu_item_with(ui, tr(c.label()), "", crate::right::CAP_ART_W, art) {
                app.run("board.setStyle", json!({key: c}));
                ui.close();
            }
        }
    });
}

/// A line `weight` thick, dashed or not, across `r`'s middle.
fn paint_line(p: &egui::Painter, r: Rect, ink: Color32, weight: f64, dashed: bool) {
    let w = (weight as f32).clamp(1.0, 5.0);
    let ends = [pos2(r.min.x, r.center().y), pos2(r.max.x, r.center().y)];
    if dashed {
        p.extend(egui::Shape::dashed_line(&ends, Stroke::new(w, ink), 5.0, 3.0));
    } else {
        p.line_segment(ends, Stroke::new(w, ink));
    }
}

/// The menu of the selected connectors' line style at `at`: solid or dashed, and its weight.
fn style_menu(app: &mut FigApp, ui: &mut Ui, t: &Tokens, at: Pos2, line: &Line) {
    let r = Rect::from_min_size(pos2(at.x, at.y - CELL / 2.0), vec2(STYLE_W, CELL));
    let label = tr("Stroke style");
    let resp = ui.interact(r, ui.scope_id().with("bb_line_style"), Sense::click()).on_hover_text(label);
    a11y::menu_button(&resp, label, a11y::menu_open(&resp));
    if resp.hovered() {
        ui.painter().rect_filled(r, CornerRadius::same(5), t.hover);
    }
    let sample = Rect::from_min_max(pos2(r.min.x + 5.0, at.y), pos2(r.max.x - 15.0, at.y));
    paint_line(ui.painter(), sample, t.icon, line.weight, line.dashed);
    icons::paint(ui.painter(), Rect::from_center_size(pos2(r.max.x - 7.0, at.y), vec2(12.0, 12.0)), Icon::Chevron, t.icon_secondary);
    let ids = line.ids.clone();
    crate::right::menu_popup(&resp).show(|ui| {
        let art = |dashed: bool, weight: f64| {
            move |p: &egui::Painter, row: Rect, ink: Color32| {
                let r = Rect::from_min_max(pos2(row.max.x - 44.0, row.center().y), pos2(row.max.x - 12.0, row.center().y));
                paint_line(p, r, ink, weight, dashed);
            }
        };
        for (dashed, name) in [(false, tr("Solid")), (true, tr("Dash"))] {
            if crate::right::menu_item_with(ui, name, "", 48.0, art(dashed, 2.0)) {
                let dashes: &[f64] = if dashed { &DASHES } else { &[] };
                app.set_props(&ids, json!({"dashes": dashes}));
                ui.close();
            }
        }
        ui.rule();
        for w in WEIGHTS {
            if crate::right::menu_item_with(ui, &format!("{} {w}", tr("Stroke weight")), "", 48.0, art(false, w)) {
                app.set_props(&ids, json!({"strokeWeight": w}));
                ui.close();
            }
        }
    });
}

/// The gap between two parts of a bar after `x`; where the next part starts. No line is drawn in
/// it: the space alone sets the parts apart (#543).
pub(crate) fn divider(x: f32) -> f32 {
    x + 8.0
}

/// The closest the grid's marks come on screen (points): zoomed out, every second, fourth… mark
/// stays (graph paper: every strong line), the ones going fading out first. Lines read at a
/// smaller gap than dots.
const DOT_MIN_GAP: f64 = 14.0;
const LINE_MIN_GAP: f64 = 10.0;

/// A board page's grid on its background `bg` as the preferences set it (`board.grid`), for the
/// canvas render to draw under the layers: dark marks on a light page, light ones on a dark page,
/// in the theme's ink. `None` on design files and with the grid off.
pub fn dots(app: &FigApp, bg: Color32, t: &Tokens) -> Option<figcraft_render::Dots> {
    let ds = app.session.ds().ok()?;
    if !figcraft_engine::board::is_board(&ds.doc) {
        return None;
    }
    let g = app.session.prefs.board_grid.clone().sanitized();
    let lines = match g.style {
        GridStyle::None => return None,
        GridStyle::Dots => false,
        GridStyle::Lines | GridStyle::Graph => true,
    };
    // Dots and plain lines thin out by halves; graph paper keeps its strong lines.
    let major = if g.style == GridStyle::Graph { g.major } else { 2 };
    let zoom = ds.view.zoom;
    let min_gap = if lines { LINE_MIN_GAP } else { DOT_MIN_GAP };
    let (step, fade) = grid_spacing(zoom, g.spacing, major, min_gap)?;
    let dark_page = 0.2126 * f32::from(bg.r()) + 0.7152 * f32::from(bg.g()) + 0.0722 * f32::from(bg.b()) < 128.0;
    let ink = if dark_page == t.dark { t.text } else { t.bg };
    // Lines cover more of the page than dots, so they start fainter.
    let base = if dark_page { 0.22 } else { 0.18 } * if lines { 0.6 } else { 1.0 };
    let alpha = (base * g.contrast as f32).clamp(0.0, 1.0);
    // Graph paper's in-between lines stay fainter than its strong ones even zoomed in.
    let faded = alpha * fade * if g.style == GridStyle::Graph { 0.5 } else { 1.0 };
    let color = |a: f32| figcraft_color::Color::from_rgba8(ink.r(), ink.g(), ink.b(), (a * 255.0).round() as u8);
    // Dots are about a point and a half across on screen, growing a little zoomed in, scaled by
    // the size setting (1, the default, keeps the usual dots).
    let k = g.size;
    let size = if lines { k.max(0.5) / zoom } else { (1.5 * zoom.sqrt()).clamp(1.0, 3.0) * k / zoom };
    Some(figcraft_render::Dots { step, size, color: color(alpha), faded: color(faded), lines, major })
}

/// The grid's spacing on the page at `zoom`, starting from `base` and multiplied by `major` until
/// the marks are at least `min_gap` apart on screen, and how strongly the marks the next step
/// drops still show (0 to 1).
pub(crate) fn grid_spacing(zoom: f64, base: f64, major: u32, min_gap: f64) -> Option<(f64, f32)> {
    let ok = |v: f64| v.is_finite() && v > 0.0;
    if !(ok(zoom) && ok(base) && ok(min_gap)) {
        return None;
    }
    let factor = f64::from(major.max(2));
    // Bounded: past about 1000 multiplications the step is no longer finite, and there is no grid.
    let mut step = base;
    for _ in 0..1100 {
        if step * zoom >= min_gap {
            break;
        }
        step *= factor;
    }
    let gap = step * zoom;
    // From one to two minimum gaps apart, the in-between marks fade in.
    (gap.is_finite() && gap >= min_gap).then(|| (step, ((gap - min_gap) / min_gap).clamp(0.0, 1.0) as f32))
}

/// The Preferences dialog's board grid settings (`board.grid`): its style, then (with a grid)
/// how far apart, how large and how strong its marks are, and graph paper's cells per strong line.
pub(crate) fn grid_settings(app: &mut FigApp, ui: &mut Ui) {
    let g = app.session.prefs.board_grid.clone().sanitized();
    let mut set = None;
    ui.horizontal_wrapped(|ui| {
        ui.caption(tr("Board grid"));
        let styles = [
            (GridStyle::Dots, tr_noop("Dots")),
            (GridStyle::Lines, tr_noop("Lines")),
            (GridStyle::Graph, tr_noop("Graph paper")),
            (GridStyle::None, tr_noop("None")),
        ];
        for (style, label) in styles {
            if ui.choice(g.style == style, tr(label)).clicked() {
                set = Some(json!({"style": style.id()}));
            }
        }
    });
    if g.style != GridStyle::None {
        let narrow = ui.available_width() < 340.0;
        let (mut spacing, mut major) = (g.spacing, g.major);
        let draw_spacing = |ui: &mut Ui, spacing: &mut f64, set: &mut Option<serde_json::Value>| {
            ui.caption(tr("Spacing"));
            let (lo, hi) = figcraft_engine::board_grid::SPACING;
            if crate::controls::number(ui, tr("Spacing"), spacing, lo..=hi, 1.0).changed() {
                *set = Some(json!({"spacing": *spacing}));
            }
        };
        let draw_major = |ui: &mut Ui, major: &mut u32, set: &mut Option<serde_json::Value>| {
            ui.caption(tr("Strong line every"));
            let (lo, hi) = figcraft_engine::board_grid::MAJOR;
            if crate::controls::number(ui, tr("Strong line every"), major, lo..=hi, 0.25).changed() {
                *set = Some(json!({"major": *major}));
            }
        };
        if narrow {
            ui.horizontal_wrapped(|ui| draw_spacing(ui, &mut spacing, &mut set));
            if g.style == GridStyle::Graph {
                ui.horizontal_wrapped(|ui| draw_major(ui, &mut major, &mut set));
            }
        } else {
            ui.horizontal(|ui| {
                draw_spacing(ui, &mut spacing, &mut set);
                if g.style == GridStyle::Graph {
                    draw_major(ui, &mut major, &mut set);
                }
            });
        }
        let (mut size, mut contrast) = (g.size, g.contrast);
        let draw_size = |ui: &mut Ui, size: &mut f64, set: &mut Option<serde_json::Value>| {
            ui.caption(tr("Size"));
            let (lo, hi) = figcraft_engine::board_grid::SIZE;
            if crate::controls::slider(ui, tr("Size"), size, lo..=hi).changed() {
                *set = Some(json!({"size": *size}));
            }
        };
        let draw_contrast = |ui: &mut Ui, contrast: &mut f64, set: &mut Option<serde_json::Value>| {
            ui.caption(tr("Contrast"));
            let (lo, hi) = figcraft_engine::board_grid::CONTRAST;
            if crate::controls::slider(ui, tr("Contrast"), contrast, lo..=hi).changed() {
                *set = Some(json!({"contrast": *contrast}));
            }
        };
        let narrow_sliders = ui.available_width() < 410.0;
        if narrow_sliders {
            ui.horizontal_wrapped(|ui| draw_size(ui, &mut size, &mut set));
            ui.horizontal_wrapped(|ui| draw_contrast(ui, &mut contrast, &mut set));
        } else {
            ui.horizontal(|ui| {
                draw_size(ui, &mut size, &mut set);
                draw_contrast(ui, &mut contrast, &mut set);
            });
        }
        if g != Default::default() && crate::widgets::button(ui, tr("Reset grid"), false, true).clicked() {
            set = Some(json!({"reset": true}));
        }
    }
    if let Some(p) = set {
        app.run("board.grid", p);
    }
}

/// The name of the person who placed the stamp or sticker under the pointer, beside it.
pub fn stamp_author(app: &FigApp, painter: &egui::Painter, pointer: Option<Pos2>) {
    let (Some(at), Ok(ds)) = (pointer, app.session.ds()) else { return };
    let Some(n) = ds.hover.and_then(|h| ds.doc.node(h)) else { return };
    let Some(BoardItem::Stamp { author, .. } | BoardItem::Sticker { author, .. }) = &n.board else { return };
    // A library sticker is an instance of its component.
    if author.is_empty() || !matches!(n.kind, NodeKind::Frame | NodeKind::Instance { .. }) {
        return;
    }
    let t = Tokens::get(painter.ctx());
    let galley = painter.layout_no_wrap(author.clone(), semibold(11.0), t.text);
    let r = Rect::from_min_size(at + vec2(14.0, 14.0), galley.size() + vec2(12.0, 6.0));
    painter.rect_filled(r, CornerRadius::same(4), t.menu);
    painter.galley(r.min + vec2(6.0, 3.0), galley, t.menu_text);
}
