//! The pointer on the canvas: each engine cursor ([`figcraft_engine::tools::Cursor`]) as one of
//! the system's cursors, or as a small glyph FigCraft draws at the pointer with the system's
//! hidden (a rotate cursor turned to its corner, the pen's states, the eyedropper, the comment
//! pin, the crosshair of the shape and Text tools, the ink tools' round tip). The glyphs are original, drawn from lines and the code-drawn icons: no cursor images.

use egui::{Color32, CursorIcon, Painter, Pos2, Shape, Stroke, pos2, vec2};
use figcraft_engine::tools::{Cursor, PenCursor};

use crate::icons::{self, Icon};

/// A cursor FigCraft draws.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Glyph {
    /// A curved double arrow about the direction (degrees, 0 = right, 90 = down) from the box's
    /// centre to the corner.
    Rotate(f32),
    Pen(PenCursor),
    /// An arrow over a Bezier handle: filled for the handle and the one across its point, outlined
    /// (`one`, Alt) for this handle alone.
    Handle {
        one: bool,
    },
    Eyedropper,
    Comment,
    /// A plus open at the centre, for the shape and Text tools (the system's follows the
    /// system's pointer colour, and a white one is lost on a white frame).
    Crosshair,
    /// The ink tools' tip: a dot of `radius` in the ink's colour, ringed light and dark so it
    /// shows on any page; no colour (the Eraser) draws just the ring.
    Dot {
        color: Option<Color32>,
        radius: f32,
    },
}

/// What the pointer shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shown {
    System(CursorIcon),
    Drawn(Glyph),
}

/// The system's two-headed arrow nearest a resize along `degrees` (0 = horizontal, 90 = vertical;
/// screen angles, so 45 runs from the top left to the bottom right).
pub fn resize_icon(degrees: f64) -> CursorIcon {
    let a = degrees.rem_euclid(180.0);
    if !(22.5..157.5).contains(&a) {
        CursorIcon::ResizeHorizontal
    } else if a < 67.5 {
        CursorIcon::ResizeNwSe
    } else if a < 112.5 {
        CursorIcon::ResizeVertical
    } else {
        CursorIcon::ResizeNeSw
    }
}

/// What shows for the engine's `cursor`.
pub fn of(cursor: Cursor) -> Shown {
    use Shown::{Drawn, System};
    match cursor {
        Cursor::Default => System(CursorIcon::Default),
        Cursor::Crosshair => Drawn(Glyph::Crosshair),
        Cursor::Move => System(CursorIcon::Move),
        Cursor::Resize(a) if a.is_finite() => System(resize_icon(a)),
        Cursor::Resize(_) => System(CursorIcon::Default),
        Cursor::Rotate(a) => Drawn(Glyph::Rotate(if a.is_finite() { a.rem_euclid(360.0) as f32 } else { 0.0 })),
        Cursor::Grab => System(CursorIcon::Grab),
        Cursor::Grabbing => System(CursorIcon::Grabbing),
        Cursor::Text => System(CursorIcon::Text),
        Cursor::Pen(p) => Drawn(Glyph::Pen(p)),
        Cursor::Copy => System(CursorIcon::Copy),
        Cursor::Pointer => System(CursorIcon::PointingHand),
        Cursor::Eyedropper => Drawn(Glyph::Eyedropper),
        Cursor::Comment => Drawn(Glyph::Comment),
        // The canvas gives it the tool's colour and width (`ink_tip`).
        Cursor::Ink => ink((Some(figcraft_color::Color::BLACK), 0.0)),
        Cursor::NotAllowed => System(CursorIcon::NotAllowed),
        Cursor::Handle { one } => Drawn(Glyph::Handle { one }),
    }
}

/// What shows on the canvas: panning (Space or the middle button: the open hand, closed while a
/// button is down) and the zoom tool (Z; `Some(true)`: Alt, zooming out) come before the tool's
/// cursor.
pub fn on_canvas(panning: bool, button_down: bool, zoom_out: Option<bool>, cursor: Cursor) -> Shown {
    match (panning, zoom_out) {
        (true, _) => Shown::System(if button_down { CursorIcon::Grabbing } else { CursorIcon::Grab }),
        (false, Some(out)) => Shown::System(if out { CursorIcon::ZoomOut } else { CursorIcon::ZoomIn }),
        (false, None) => of(cursor),
    }
}

impl Shown {
    /// The system cursor to ask for (none under a drawn one).
    pub fn icon(self) -> CursorIcon {
        match self {
            Shown::System(i) => i,
            Shown::Drawn(_) => CursorIcon::None,
        }
    }

    /// A name for it (`ui.inspect`): the CSS cursor names where there is one ("default",
    /// "nwse-resize", "copy"), and "rotate" (with its angle), "pen", "pen-close", "pen-add",
    /// "pen-bend", "pen-delete", "handle", "handle-one", "eyedropper", "comment", "crosshair" and
    /// "ink" for the drawn ones.
    pub fn name(self) -> String {
        match self {
            Shown::System(i) => match i {
                CursorIcon::Default => "default",
                CursorIcon::Crosshair => "crosshair",
                CursorIcon::Move => "move",
                CursorIcon::ResizeHorizontal => "ew-resize",
                CursorIcon::ResizeVertical => "ns-resize",
                CursorIcon::ResizeNwSe => "nwse-resize",
                CursorIcon::ResizeNeSw => "nesw-resize",
                CursorIcon::Grab => "grab",
                CursorIcon::Grabbing => "grabbing",
                CursorIcon::Text => "text",
                CursorIcon::Copy => "copy",
                CursorIcon::PointingHand => "pointer",
                CursorIcon::NotAllowed => "not-allowed",
                CursorIcon::ZoomIn => "zoom-in",
                CursorIcon::ZoomOut => "zoom-out",
                _ => "other",
            }
            .to_string(),
            Shown::Drawn(Glyph::Rotate(a)) => format!("rotate {}", a.round()),
            Shown::Drawn(Glyph::Pen(PenCursor::New)) => "pen".into(),
            Shown::Drawn(Glyph::Pen(PenCursor::Close)) => "pen-close".into(),
            Shown::Drawn(Glyph::Pen(PenCursor::Add)) => "pen-add".into(),
            Shown::Drawn(Glyph::Pen(PenCursor::Bend)) => "pen-bend".into(),
            Shown::Drawn(Glyph::Pen(PenCursor::Delete)) => "pen-delete".into(),
            Shown::Drawn(Glyph::Handle { one: false }) => "handle".into(),
            Shown::Drawn(Glyph::Handle { one: true }) => "handle-one".into(),
            Shown::Drawn(Glyph::Eyedropper) => "eyedropper".into(),
            Shown::Drawn(Glyph::Comment) => "comment".into(),
            Shown::Drawn(Glyph::Crosshair) => "crosshair".into(),
            Shown::Drawn(Glyph::Dot { .. }) => "ink".into(),
        }
    }

    /// Ask for the system cursor and draw the glyph, if it is one, at `at` over everything else.
    /// Without `hide_pointer` the system's arrow stays under the glyph.
    pub fn show(self, ctx: &egui::Context, at: Pos2, hide_pointer: bool) {
        let icon = self.icon();
        ctx.set_cursor_icon(if icon == CursorIcon::None && !hide_pointer { CursorIcon::Default } else { icon });
        if let Shown::Drawn(g) = self {
            paint(&ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("canvas_cursor"))), at, g);
        }
    }
}

/// The smallest and largest dot the ink cursor draws (radius, points): a hairline still shows, and
/// a wide stroke zoomed in doesn't cover the view.
const MIN_DOT: f32 = 1.5;
const MAX_DOT: f32 = 128.0;

/// The ink cursor for tip `(color, width on screen)` ([`figcraft_engine::Session::ink_tip`]).
pub fn ink(tip: (Option<figcraft_color::Color>, f64)) -> Shown {
    let radius = if tip.1.is_finite() { (tip.1 as f32 / 2.0).clamp(MIN_DOT, MAX_DOT) } else { MIN_DOT };
    Shown::Drawn(Glyph::Dot { color: tip.0.map(crate::theme::c32), radius })
}

pub fn sampled_swatch(ctx: &egui::Context, at: Pos2, color: Color32) {
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("canvas_cursor_swatch")));
    let centre = at + vec2(SWATCH_OFFSET, SWATCH_OFFSET);
    painter.circle_filled(centre, SWATCH_RADIUS + 2.0, INK);
    painter.circle_filled(centre, SWATCH_RADIUS + 1.0, EDGE);
    painter.circle_filled(centre, SWATCH_RADIUS, color);
}

pub(crate) const SWATCH_OFFSET: f32 = 16.0;
pub(crate) const SWATCH_RADIUS: f32 = 8.0;

/// How far the crosshair's arms reach from the pointer, and the clear gap they leave around it
/// (points).
pub(crate) const CROSSHAIR_REACH: f32 = 11.0;
pub(crate) const CROSSHAIR_GAP: f32 = 3.0;

/// Dark lines over a light edge: readable on any page and artwork.
pub(crate) const INK: Color32 = Color32::from_rgb(0x1E, 0x1E, 0x1E);
const EDGE: Color32 = Color32::WHITE;

/// A line through `pts` with the light edge under it.
fn line(painter: &Painter, pts: &[Pos2]) {
    painter.add(Shape::line(pts.to_vec(), Stroke::new(3.5, EDGE)));
    painter.add(Shape::line(pts.to_vec(), Stroke::new(1.5, INK)));
}

/// `icon` in a 16 px box at `min`, with the light edge around it.
fn icon(painter: &Painter, min: Pos2, icon: Icon) {
    let r = egui::Rect::from_min_size(min, vec2(16.0, 16.0));
    for d in [vec2(-1.0, 0.0), vec2(1.0, 0.0), vec2(0.0, -1.0), vec2(0.0, 1.0)] {
        icons::paint(painter, r.translate(d), icon, EDGE);
    }
    icons::paint(painter, r, icon, INK);
}

/// Points of the arc of radius `r` about `c` from angle `a0` to `a1` (radians).
fn arc(c: Pos2, r: f32, a0: f32, a1: f32) -> Vec<Pos2> {
    (0..=12).map(|i| a0 + (a1 - a0) * i as f32 / 12.0).map(|a| c + vec2(a.cos(), a.sin()) * r).collect()
}

/// Draw `glyph` with its hot spot at `at`.
pub fn paint(painter: &Painter, at: Pos2, glyph: Glyph) {
    match glyph {
        Glyph::Rotate(degrees) => {
            // A quarter turn through the pointer. Draw both light tips before the dark stroke.
            use std::f32::consts::FRAC_PI_4;

            let dir = degrees.to_radians();
            let radius = 8.0;
            let centre = at - vec2(dir.cos(), dir.sin()) * radius;
            let (a, b) = (dir - FRAC_PI_4, dir + FRAC_PI_4);
            let curve = arc(centre, radius, a, b);
            let (tip, back, half) = (2.3_f32, 1.65, 2.55);
            let length = tip + back;
            let side = length.hypot(half);
            for (colour, halo) in [(EDGE, 0.9), (INK, 0.0)] {
                painter.add(Shape::line(curve.clone(), Stroke::new(1.65 + 2.0 * halo, colour)));
                // Offset all three edges equally, including the two sloping sides.
                let reach = tip + halo * side / half;
                let spread = half + halo * (side + half) / length;
                for (angle, sign) in [(a, -1.0), (b, 1.0)] {
                    let normal = vec2(angle.cos(), angle.sin());
                    let tangent = vec2(-normal.y, normal.x) * sign;
                    let end = centre + normal * radius;
                    let base = end - tangent * (back + halo);
                    let points = vec![end + tangent * reach, base + normal * spread, base - normal * spread];
                    painter.add(Shape::convex_polygon(points, colour, Stroke::NONE));
                }
            }
        }
        Glyph::Crosshair => {
            // A plus centred on the pointer, open at the centre so its pixel stays visible; the
            // light edge goes under both arms of each line first, then the dark line on top. It
            // stands in for the system's pointer, so it is about as large, and its dark line is
            // wide enough to read beside the edge on the dark canvas, where it matches the page.
            let (gap, reach) = (CROSSHAIR_GAP, CROSSHAIR_REACH);
            let arms = [
                (vec2(-reach, 0.0), vec2(-gap, 0.0)),
                (vec2(gap, 0.0), vec2(reach, 0.0)),
                (vec2(0.0, -reach), vec2(0.0, -gap)),
                (vec2(0.0, gap), vec2(0.0, reach)),
            ];
            for (a, b) in arms {
                painter.add(Shape::line_segment([at + a, at + b], Stroke::new(4.0, EDGE)));
            }
            for (a, b) in arms {
                painter.add(Shape::line_segment([at + a, at + b], Stroke::new(1.5, INK)));
            }
        }
        Glyph::Pen(state) => {
            // A cross open at the centre (the point it lands on stays visible), and what a click
            // does at its lower right.
            for (a, b) in [
                (vec2(-8.0, 0.0), vec2(-2.5, 0.0)),
                (vec2(2.5, 0.0), vec2(8.0, 0.0)),
                (vec2(0.0, -8.0), vec2(0.0, -2.5)),
                (vec2(0.0, 2.5), vec2(0.0, 8.0)),
            ] {
                line(painter, &[at + a, at + b]);
            }
            let b = at + vec2(10.0, 10.0);
            match state {
                PenCursor::New => {}
                PenCursor::Close => {
                    let mut ring = arc(b, 3.0, 0.0, std::f32::consts::TAU);
                    ring.push(pos2(b.x + 3.0, b.y));
                    line(painter, &ring);
                }
                PenCursor::Add => {
                    line(painter, &[b - vec2(3.5, 0.0), b + vec2(3.5, 0.0)]);
                    line(painter, &[b - vec2(0.0, 3.5), b + vec2(0.0, 3.5)]);
                }
                PenCursor::Bend => line(painter, &arc(b + vec2(-3.5, 3.5), 7.0, -std::f32::consts::FRAC_PI_2, 0.0)),
                PenCursor::Delete => line(painter, &[b - vec2(3.5, 0.0), b + vec2(3.5, 0.0)]),
            }
        }
        Glyph::Handle { one } => {
            // A triangle with its tip on the pointer, leaning left; filled dark, or outlined.
            let arrow: Vec<Pos2> = [vec2(0.0, 0.0), vec2(0.0, 13.5), vec2(9.5, 9.5)].iter().map(|d| at + *d).collect();
            let fill = if one { EDGE } else { INK };
            painter.add(Shape::convex_polygon(arrow.clone(), fill, Stroke::new(2.5, EDGE)));
            let mut outline = arrow;
            outline.push(at);
            painter.add(Shape::line(outline, Stroke::new(1.0, INK)));
        }
        // The dropper's tip and the pin's tail, at the bottom left of their icons, are the hot spots.
        Glyph::Dot { color: Some(c), radius } => {
            painter.circle_filled(at, radius, c);
            painter.circle_stroke(at, radius + 0.5, Stroke::new(1.0, EDGE));
            painter.circle_stroke(at, radius + 1.5, Stroke::new(1.0, INK));
        }
        Glyph::Dot { color: None, radius } => {
            painter.circle_stroke(at, radius, Stroke::new(3.0, EDGE));
            painter.circle_stroke(at, radius, Stroke::new(1.0, INK));
        }
        Glyph::Eyedropper => icon(painter, at - vec2(2.5, 13.5), Icon::Eyedropper),
        Glyph::Comment => icon(painter, at - vec2(2.5, 13.5), Icon::Comment),
    }
}
