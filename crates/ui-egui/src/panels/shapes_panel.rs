//! The More shapes tab, on boards: the sets of shapes with text (basic, flowchart, architecture
//! and network, UML diagrams, journey and site map) as tiles under a search field. A
//! click places the shape in the middle of the view; dragging a tile onto the board places it
//! where it is let go (`board.shape`). The sets and their search come from the engine
//! (`figcraft_doc::ShapeSet`, as `board.shapes` lists them); the names are also searched as the
//! interface shows them.

use egui::{Align2, CornerRadius, Id, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use figcraft_doc::{BoardShape, ShapeSet};
use serde_json::json;

use crate::FigApp;
use crate::a11y;
use crate::board_bar::{Mark, paint_choice};
use crate::i18n::{tr, trf};
use crate::theme::{Tokens, semibold};
use crate::widgets;

const PAD: f32 = 16.0;
/// The smallest tile (points); tiles grow to fill a row.
const TILE: f32 = 48.0;
const GAP: f32 = 4.0;
/// The outline drawn in a tile, and under the pointer while one is dragged (points).
const GLYPH: f32 = 26.0;

/// The panel's search words, kept between frames.
fn query_id() -> Id {
    Id::unique("more_shapes_query")
}

/// The shape being dragged out of the panel.
pub(crate) fn drag_id() -> Id {
    Id::unique("more_shapes_drag")
}

pub fn show(app: &mut FigApp, ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    if !app.session.doc().is_ok_and(figcraft_engine::board::is_board) {
        widgets::note(ui, tr("Shapes with text go on boards. Open a board to place them."), t.text_secondary);
        return;
    }
    let mut query: String = ui.data(|d| d.get_temp(query_id())).unwrap_or_default();
    let w = ui.available_width();
    let (row, _) = ui.allocate_exact_size(vec2(w, 40.0), Sense::hover());
    let field = Rect::from_min_max(pos2(row.min.x + 12.0, row.min.y + 8.0), pos2(row.max.x - 12.0, row.max.y - 4.0));
    let r = widgets::search_box(ui, field, Id::unique("more_shapes_search"), &mut query, tr("Search shapes"));
    a11y::text(&r, tr("Search shapes"), &query);
    if r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        query.clear();
    }
    let sets = found(&query);
    if sets.is_empty() {
        widgets::note(ui, tr("No shapes match the search."), t.text_secondary);
    }
    let mut placed = None;
    egui::ScrollArea::vertical().id_salt("more_shapes_tiles").auto_shrink(false).show(ui, |ui| {
        for (set, shapes) in &sets {
            if let Some(p) = set_tiles(ui, *set, shapes) {
                placed = Some(p);
            }
        }
    });
    ui.data_mut(|d| d.insert_temp(query_id(), query));
    let fresh = matches!(placed, Some(Pick::Drag(_)));
    match placed {
        Some(Pick::Click(shape)) => {
            let at = app.to_page(app.canvas.rect.center());
            place(app, shape, at.x, at.y);
        }
        Some(Pick::Drag(shape)) => ui.data_mut(|d| {
            d.insert_temp(drag_id(), shape);
        }),
        None => {}
    }
    drag_feedback(app, ui, fresh);
}

/// What was done with a tile this frame.
enum Pick {
    Click(BoardShape),
    Drag(BoardShape),
}

/// The sets with the shapes in them `query` finds: by their English names and other words or the
/// set's English name ([`ShapeSet::finds`]), or by the name the interface shows for them or the set.
pub(crate) fn found(query: &str) -> Vec<(ShapeSet, Vec<BoardShape>)> {
    let q = query.trim().to_lowercase();
    let shown = |label: &str| !q.is_empty() && q.split_whitespace().all(|w| tr(label).to_lowercase().contains(w));
    ShapeSet::ALL
        .into_iter()
        .map(|set| {
            let shapes = set
                .shapes()
                .iter()
                .copied()
                .filter(|b| set.finds(*b, &q) || shown(b.label()) || shown(set.label()) || set.search_alias(*b).is_some_and(shown))
                .collect::<Vec<_>>();
            (set, shapes)
        })
        .filter(|(_, shapes)| !shapes.is_empty())
        .collect()
}

/// A set's name and its shapes as tiles; what was done with one.
fn set_tiles(ui: &mut Ui, set: ShapeSet, shapes: &[BoardShape]) -> Option<Pick> {
    let t = Tokens::get(ui.ctx());
    let w = ui.available_width();
    let rtl = widgets::rtl(ui);
    let (head, _) = ui.allocate_exact_size(vec2(w, 32.0), Sense::hover());
    let x = widgets::flip_x(rtl, head, head.min.x + PAD);
    let align = if rtl { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER };
    ui.painter().text(pos2(x, head.center().y + 4.0), align, tr(set.label()), semibold(11.0), t.text);
    let cols = (((w - PAD * 2.0 + GAP) / (TILE + GAP)).floor() as usize).max(1);
    let tile_w = ((w - PAD * 2.0 - GAP * (cols - 1) as f32) / cols as f32).max(TILE);
    let mut pick = None;
    for row in shapes.chunks(cols) {
        let (r, _) = ui.allocate_exact_size(vec2(w, tile_w + GAP), Sense::hover());
        for (k, &shape) in row.iter().enumerate() {
            let tile = Rect::from_min_size(pos2(r.min.x + PAD + k as f32 * (tile_w + GAP), r.min.y), vec2(tile_w, tile_w));
            let tile = widgets::flip_rect(rtl, r, tile);
            let resp = ui.interact(tile, Id::unique(("more_shape", set.id(), shape.id())), Sense::click_and_drag());
            let name = tr(shape.label());
            a11y::button(&resp, name);
            a11y::ring_around(ui, tile, &resp);
            if resp.hovered() || resp.has_focus() {
                ui.painter().rect_filled(tile, CornerRadius::same(6), t.hover);
            }
            paint_choice(ui.painter(), Rect::from_center_size(tile.center(), vec2(GLYPH, GLYPH)), &Mark::Shape(shape), t.icon);
            let resp = resp.on_hover_text(trf("{name}\nClick to place it in the middle of the view, or drag it onto the board.", &[("name", &name)]));
            if resp.drag_started_by(egui::PointerButton::Primary) {
                pick = Some(Pick::Drag(shape));
            } else if resp.clicked() {
                pick = Some(Pick::Click(shape));
            }
        }
    }
    ui.add_space(4.0);
    pick
}

/// Shape `shape` made at its new size, centred on page point (`x`, `y`).
fn place(app: &mut FigApp, shape: BoardShape, x: f64, y: f64) {
    let half = figcraft_engine::board::SHAPE / 2.0;
    app.run("board.shape", json!({"shape": shape.id(), "x": x - half, "y": y - half}));
}

/// How a drag out of the panel goes on in a frame.
#[derive(Debug, PartialEq)]
enum Gesture {
    /// Still dragging.
    Going,
    /// The primary button was let go here.
    Dropped(Pos2),
    /// Ended without a drop.
    Cancelled,
}

/// A finger on the screen.
type Finger = (egui::TouchDeviceId, egui::TouchId);

/// The finger that `events` leave pressing the primary button, from `held` (the one pressing it
/// before them); `down`: the primary button is down after them, `touching`: a finger is on the
/// screen. A touch that starts while no finger is held and the button is down is the one pressing
/// it, whether its start comes before the press made for it (as the native shell sends them) or
/// after it (as the browser does, which can leave the start for the next frame). While a finger is
/// held, other fingers (and the presses the browser makes for them) don't take it over; it is let
/// go with its touch's end or cancel, or a press with no finger on the screen (the mouse's).
fn pressing_finger(events: &[egui::Event], mut held: Option<Finger>, down: bool, touching: bool, fresh: bool) -> Option<Finger> {
    use egui::{Event, PointerButton, TouchPhase};
    for e in events {
        match e {
            Event::Touch { device_id, id, phase, .. } => {
                let this = Some((*device_id, *id));
                match phase {
                    // A browser cancel leaves the primary button down. Keep the finger for
                    // `gesture` to cancel the drag if that press also started it this frame.
                    TouchPhase::Cancel if fresh => {}
                    TouchPhase::End | TouchPhase::Cancel if held == this => held = None,
                    TouchPhase::Start if held.is_none() && down => held = this,
                    _ => {}
                }
            }
            Event::PointerButton { button: PointerButton::Primary, pressed: true, .. } if !touching => held = None,
            _ => {}
        }
    }
    held
}

/// What this frame's `events` do to a drag held with the primary button (`fresh`: it started this
/// frame, whose press began it).
///
/// A mouse drag (`finger` none) ends at the point its primary release carries. The button found
/// up without a release seen, or a new primary press (the drag's release was missed), end it
/// without a drop; other buttons don't end it.
///
/// A touch drag follows only `finger`, the touch whose press began it, and ends where that touch
/// ends: the release made for it carries the last point it moved to (or another finger's lift,
/// in the browser), which can lie elsewhere, and the pointer then goes. Its cancel, or the same
/// touch starting again (its end was missed), end it without a drop; the presses and releases
/// other fingers make don't end it.
///
/// Either ends without a drop when the window loses focus or Escape is pressed.
fn gesture(events: &[egui::Event], fresh: bool, finger: Option<Finger>, down: bool) -> Gesture {
    use egui::{Event, PointerButton, TouchPhase};
    let mut released = None;
    for e in events {
        match e {
            Event::Touch { device_id, id, phase, pos, .. } if finger == Some((*device_id, *id)) => match phase {
                TouchPhase::End => return Gesture::Dropped(*pos),
                TouchPhase::Cancel => return Gesture::Cancelled,
                TouchPhase::Start if !fresh => return Gesture::Cancelled,
                _ => {}
            },
            Event::WindowFocused(false) if released.is_none() => return Gesture::Cancelled,
            Event::Key { key: egui::Key::Escape, pressed: true, .. } if released.is_none() => return Gesture::Cancelled,
            _ if finger.is_some() => {}
            Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, .. } => {
                released = released.or(Some(*pos));
            }
            Event::PointerButton { button: PointerButton::Primary, pressed: true, .. } if !fresh && released.is_none() => {
                return Gesture::Cancelled;
            }
            _ => {}
        }
    }
    match released {
        Some(p) => Gesture::Dropped(p),
        None if finger.is_some() || down => Gesture::Going,
        None => Gesture::Cancelled,
    }
}

/// The finger whose press may begin a drag, or is dragging a shape.
fn finger_id() -> Id {
    Id::unique("more_shapes_drag_finger")
}

/// While a shape is dragged out with the primary button: its outline under the pointer. Let go of
/// that button (or lift the finger dragging it) over the board, it is placed there; over the
/// floating toolbar, a panel or outside the window, nothing is. Anything that ends the drag
/// otherwise ([`gesture`]) places nothing.
fn drag_feedback(app: &mut FigApp, ui: &mut Ui, fresh: bool) {
    let shape = ui.data(|d| d.get_temp::<BoardShape>(drag_id()));
    // Until a drag goes on, the finger pressing is kept, for the drag it may begin. Once it has
    // begun, its finger stays until the drag sees that finger's end (which can come in the frame
    // the drag begins).
    let held = ui.data(|d| d.get_temp::<Finger>(finger_id()));
    if shape.is_none() || (fresh && held.is_none()) {
        match ui.input(|i| pressing_finger(&i.events, held, i.pointer.primary_down(), i.any_touches(), fresh)) {
            Some(f) => ui.data_mut(|d| {
                d.insert_temp(finger_id(), f);
            }),
            None => ui.data_mut(|d| {
                d.remove::<Finger>(finger_id());
            }),
        }
    }
    let Some(shape) = shape else { return };
    let finger = ui.data(|d| d.get_temp::<Finger>(finger_id()));
    let (pointer, end) =
        ui.input(|i| (i.pointer.hover_pos().or(i.pointer.latest_pos()), gesture(&i.events, fresh, finger, i.pointer.primary_down())));
    match end {
        Gesture::Going => {
            if let Some(p) = pointer {
                ghost(ui, p, shape);
            }
            ui.ctx().request_repaint();
        }
        Gesture::Dropped(p) => {
            end_drag(ui);
            if on_board(app, ui.ctx(), p) {
                let at = app.to_page(p);
                place(app, shape, at.x, at.y);
            }
        }
        _ => end_drag(ui),
    }
}

/// Forgets the shape being dragged and its finger.
fn end_drag(ui: &Ui) {
    ui.data_mut(|d| {
        d.remove::<BoardShape>(drag_id());
        d.remove::<Finger>(finger_id());
    });
}

/// Whether screen point `p` is on the board: on the canvas, with no toolbar, bar over the
/// selection or other floating layer in front of it there.
pub(crate) fn on_board(app: &FigApp, ctx: &egui::Context, p: Pos2) -> bool {
    let canvas = crate::a11y::canvas_id(ctx).and_then(|id| ctx.read_response(id)).map(|r| r.layer_id);
    app.canvas.rect.contains(p) && canvas.is_some() && ctx.layer_id_at(p) == canvas && !crate::toolbar::bar_rect(app, ctx).contains(p)
}

/// The dragged shape's outline on the tooltip layer at `p`.
fn ghost(ui: &Ui, p: Pos2, shape: BoardShape) {
    let t = Tokens::get(ui.ctx());
    let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::unique("more_shapes_ghost")));
    let r = Rect::from_center_size(p, vec2(48.0, 48.0));
    painter.rect_filled(r, CornerRadius::same(6), t.panel.gamma_multiply(0.9));
    painter.rect_stroke(r, CornerRadius::same(6), Stroke::new(1.0, t.border_strong), StrokeKind::Inside);
    paint_choice(&painter, Rect::from_center_size(p, vec2(GLYPH, GLYPH)), &Mark::Shape(shape), t.icon);
}
