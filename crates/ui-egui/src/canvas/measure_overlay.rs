//! Smart guides and measurements on the canvas: red lines (dashed extension lines), a marker on a
//! point snapped onto, the outline of the layer measured to, and distance labels placed so they
//! never overlap one another and stay the same size at every zoom.

use egui::{Color32, CornerRadius, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2, pos2, vec2};

use crate::FigApp;
use crate::dev_mode::LineOf;
use crate::theme::{Tokens, semibold};

/// Space between a label and the line it labels (or another label), in screen pixels.
const GAP: f32 = 4.0;
/// Padding inside a label's pill.
const PAD: Vec2 = vec2(4.0, 2.0);

/// Draw the tool overlay's guides, measurement labels and measured box, and in Dev Mode the
/// measurements kept on the canvas; labels keep clear of `avoid` (the selection's size label) and
/// of one another.
pub fn draw(app: &FigApp, painter: &egui::Painter, t: &Tokens, avoid: Option<Rect>) {
    let ov = &app.session.tool.overlay;
    let line = Stroke::new(1.0, t.guide);
    if let Some([x0, y0, x1, y1]) = ov.measure_box {
        painter.rect_stroke(Rect::from_two_pos(app.to_screen(x0, y0), app.to_screen(x1, y1)), CornerRadius::ZERO, line, StrokeKind::Middle);
    }
    // Only what is on screen is drawn and labelled: a line dragged far off the layers, or seen
    // zoomed in, can run millions of pixels.
    let view = painter.clip_rect().expand(GAP);
    let mut labels: Vec<(Pos2, Pos2, String, Option<LineOf>)> = Vec::new();
    // The kept measurements' labelled lines as drawn, for the pointer.
    let mut lines_drawn = Vec::new();
    let kept = crate::dev_mode::saved_lines(app).map(|(l, g)| (Some(l), g));
    for (owner, g) in ov.guides.iter().map(|g| (None, g)).chain(kept) {
        // Projected and cut in `f64`: far off screen, `f32` would round both ends to one point.
        let (a, b) = (app.to_screen_f64(g.x0, g.y0), app.to_screen_f64(g.x1, g.y1));
        let Some((a, b)) = clip_segment(a, b, view) else { continue };
        if g.x0 == g.x1 && g.y0 == g.y1 {
            for d in [vec2(4.0, 4.0), vec2(4.0, -4.0)] {
                painter.line_segment([a - d, a + d], Stroke::new(1.5, t.guide));
            }
        } else if g.dashed {
            painter.extend(Shape::dashed_line(&[a, b], line, 3.0, 2.0));
        } else {
            painter.line_segment([a, b], line);
        }
        if let Some(l) = &g.label {
            labels.push((a, b, l.clone(), owner));
            if let Some(o) = owner {
                lines_drawn.push((a, b, o));
            }
        }
    }
    // A label (a custom one runs to 200 characters) is cut short with an ellipsis to fit the canvas
    // across: its whole text is in the label editor (a double-click, or Enter on its stop) and in
    // its accessible name.
    let clip = painter.clip_rect();
    let fit = (clip.width() - 2.0 * (PAD.x + GAP)).max(PAD.x);
    let galleys: Vec<_> = labels
        .iter()
        .map(|(_, _, l, _)| {
            let mut job = egui::text::LayoutJob::simple_singleline(l.clone(), semibold(10.0), Color32::WHITE);
            job.wrap = egui::text::TextWrapping::truncate_at_width(fit);
            painter.layout_job(job)
        })
        .collect();
    let lines: Vec<(Pos2, Pos2, Vec2)> = labels.iter().zip(&galleys).map(|((a, b, ..), g)| (*a, *b, g.size() + PAD * 2.0)).collect();
    let mut hits = Vec::new();
    for ((r, g), (a, b, text, owner)) in place_labels(&lines, avoid.as_slice(), clip).into_iter().zip(galleys).zip(&labels) {
        painter.rect_filled(r, CornerRadius::same(3), t.guide);
        painter.galley(r.min + PAD, g, Color32::WHITE);
        if let Some(l) = owner
            && let Some(shown) = shown_part(r, *a, *b, clip)
        {
            hits.push((shown, *l, text.clone()));
        }
    }
    crate::dev_mode::labels_drawn(app, hits, lines_drawn);
}

/// Where label `label` of the line from `a` to `b` can be pointed at or focused within `clip`: the
/// part of the label that shows, else (the label placed wholly out of view) the part of its line
/// that shows, widened to be found; none when neither shows (a line just past the edge is cut
/// away however close it runs).
fn shown_part(label: Rect, a: Pos2, b: Pos2, clip: Rect) -> Option<Rect> {
    let shown = |r: Rect| Some(r.intersect(clip)).filter(|r| r.is_positive());
    // What is painted of the line: its stroke, or a marker's cross around its point.
    let painted = if a == b { Rect::from_center_size(a, vec2(8.0, 8.0)) } else { Rect::from_two_pos(a, b) };
    shown(label).or_else(|| painted.intersects(clip).then(|| shown(painted.expand(GAP))).flatten())
}

/// The part of the segment from `a` to `b` (screen points in `f64`) inside `r`, if any.
fn clip_segment(a: (f64, f64), b: (f64, f64), r: Rect) -> Option<(Pos2, Pos2)> {
    let d = (b.0 - a.0, b.1 - a.1);
    let (x0, x1, y0, y1) = (f64::from(r.min.x), f64::from(r.max.x), f64::from(r.min.y), f64::from(r.max.y));
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for (p, q) in [(-d.0, a.0 - x0), (d.0, x1 - a.0), (-d.1, a.1 - y0), (d.1, y1 - a.1)] {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
        } else if p < 0.0 {
            t0 = t0.max(q / p);
        } else {
            t1 = t1.min(q / p);
        }
    }
    let at = |t: f64| pos2((a.0 + d.0 * t) as f32, (a.1 + d.1 * t) as f32);
    (t0 <= t1).then(|| (at(t0), at(t1)))
}

/// Label boxes for lines `(a, b, label size)` in screen space: centred on the line when it is long
/// enough to show around the label, else (or when that spot is taken) slid along it, then beside it
/// (below a horizontal line, right of a vertical one, then the other side, further out each time),
/// then wherever on `within` is free nearest it, until it clears `avoid` and every label
/// placed before it; each moved the least way into `within` (the canvas) before that is checked,
/// so none is cut at its edge or moved back onto another. With no room left on `within`, one goes
/// below everything placed, past its edge if need be: never onto another.
pub fn place_labels(lines: &[(Pos2, Pos2, Vec2)], avoid: &[Rect], within: Rect) -> Vec<Rect> {
    let mut placed: Vec<Rect> = avoid.to_vec();
    let mut no_room: Vec<Vec2> = Vec::new();
    for (a, b, size) in lines {
        let mid = pos2((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
        let d = *b - *a;
        let horizontal = d.x.abs() >= d.y.abs();
        // Along the line and out from it: the unit direction and one label's step.
        let (dir, out) = if horizontal { (vec2(1.0, 0.0), vec2(0.0, 1.0)) } else { (vec2(0.0, 1.0), vec2(1.0, 0.0)) };
        let (along, across) = if horizontal { (size.x, size.y) } else { (size.y, size.x) };
        let room = (d.length() - along) / 2.0 - GAP;
        let mut centres: Vec<Pos2> = Vec::new();
        if room >= 0.0 {
            centres.push(mid);
            // Slid along the line, both ways, while it still lies on the line.
            let mut n = 1.0;
            while n * (along + GAP) <= room && centres.len() < 32 {
                centres.extend([mid + dir * n * (along + GAP), mid - dir * n * (along + GAP)]);
                n += 1.0;
            }
        }
        for n in 0..32 {
            let off = across / 2.0 + GAP + n as f32 * (across + GAP);
            centres.extend([mid + out * off, mid - out * off]);
        }
        let free = |r: &Rect| !placed.iter().any(|p| p.expand(GAP / 2.0).intersects(*r));
        // Past every candidate (beside it all moved back onto one spot by the canvas edge, say):
        // the free spot on the canvas nearest the line. With none (the canvas full), below
        // everything placed: on the canvas where that is free, else past its edge (its line is
        // then what the pointer finds), never on another label.
        let r = centres
            .into_iter()
            .map(|c| inside(Rect::from_center_size(c, *size), within))
            .find(free)
            .or_else(|| {
                // A label at least as large as one that found no room finds none either.
                if no_room.iter().any(|s| size.x >= s.x && size.y >= s.y) {
                    return None;
                }
                let r = spots(*size, within, &placed, mid).into_iter().find(free);
                if r.is_none() {
                    no_room.push(*size);
                }
                r
            })
            .unwrap_or_else(|| {
                let bottom = placed.iter().map(|p| p.max.y).fold(mid.y, f32::max);
                let below = Rect::from_min_size(pos2(mid.x - size.x / 2.0, bottom + GAP), *size);
                Some(inside(below, within)).filter(free).unwrap_or(below)
            });
        placed.push(r);
    }
    placed.split_off(avoid.len())
}

/// Boxes of `size` on `within`, nearest `near` first: each with its sides on `within`'s or a gap
/// clear of a placed box's, across and down. Where `within` has room for one a gap clear of
/// everything `placed`, slid up and left until it is stopped it lands on one of these, so one is
/// free. None when `within` is unbounded.
fn spots(size: Vec2, within: Rect, placed: &[Rect], near: Pos2) -> Vec<Rect> {
    if !within.is_finite() {
        return Vec::new();
    }
    let xs = edges(within.min.x, within.max.x, size.x, placed.iter().map(|p| (p.min.x, p.max.x)));
    let ys = edges(within.min.y, within.max.y, size.y, placed.iter().map(|p| (p.min.y, p.max.y)));
    let mut out: Vec<Rect> = ys.iter().flat_map(|y| xs.iter().map(move |x| Rect::from_min_size(pos2(*x, *y), size))).collect();
    out.sort_by(|a, b| a.center().distance_sq(near).total_cmp(&b.center().distance_sq(near)));
    out
}

/// Where a box `len` long can start on the span `lo..hi` of one axis: at either end, or just
/// past either end of one of `sides` (spans of boxes placed), only where it stays on the span
/// (one longer than it: at `lo`).
fn edges(lo: f32, hi: f32, len: f32, sides: impl Iterator<Item = (f32, f32)>) -> Vec<f32> {
    let last = (hi - len).max(lo);
    let mut out: Vec<f32> =
        [lo, last].into_iter().chain(sides.flat_map(|(a, b)| [b + GAP, a - GAP - len])).filter(|v| (lo..=last).contains(v)).collect();
    out.sort_by(f32::total_cmp);
    out.dedup();
    out
}

/// Box `r` moved the least way into `within` (one wider or taller than it: to its left or top).
fn inside(r: Rect, within: Rect) -> Rect {
    let shift = |lo: f32, hi: f32, min: f32, max: f32| {
        if lo < min || hi - lo > max - min {
            min - lo
        } else if hi > max {
            max - hi
        } else {
            0.0
        }
    };
    r.translate(vec2(shift(r.min.x, r.max.x, within.min.x, within.max.x), shift(r.min.y, r.max.y, within.min.y, within.max.y)))
}

#[cfg(test)]
mod tests {
    use super::{clip_segment, place_labels, shown_part};
    use egui::{Pos2, Rect, pos2, vec2};

    #[test]
    fn a_label_out_of_view_is_found_on_its_line() {
        let view = Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 100.0));
        // Half shown: only that half.
        let half = shown_part(Rect::from_min_max(pos2(90.0, 40.0), pos2(110.0, 50.0)), pos2(95.0, 0.0), pos2(95.0, 30.0), view).unwrap();
        assert!(view.contains_rect(half) && half.width() > 0.0, "{half:?}");
        // Placed wholly past the right edge, beside a short line at it: the line's shown part.
        let past = Rect::from_min_max(pos2(104.0, 40.0), pos2(130.0, 54.0));
        let on_line = shown_part(past, pos2(99.0, 40.0), pos2(99.0, 50.0), view).unwrap();
        assert!(view.contains_rect(on_line) && on_line.contains(pos2(99.0, 45.0)), "{on_line:?}");
        // Neither shows: nothing to focus, even with the line just past the edge (inside the view
        // the lines are cut to, which reaches a little beyond it).
        assert!(shown_part(past, pos2(120.0, 40.0), pos2(120.0, 50.0), view).is_none());
        assert!(shown_part(past, pos2(102.0, 40.0), pos2(102.0, 50.0), view).is_none());
    }

    #[test]
    fn lines_are_cut_to_the_view() {
        let view = Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 100.0));
        // Dragged far off, or zoomed far in: only the part on screen is left to dash.
        let (a, b) = clip_segment((-1e7, 50.0), (1e7, 50.0), view).unwrap();
        assert!(view.expand(2.0).contains(a) && view.expand(2.0).contains(b) && b.x - a.x > 90.0, "{a:?} {b:?}");
        assert!(clip_segment((-50.0, 200.0), (500.0, 200.0), view).is_none());
        assert_eq!(clip_segment((10.0, 10.0), (20.0, 30.0), view), Some((pos2(10.0, 10.0), pos2(20.0, 30.0))));
    }

    #[test]
    fn a_line_far_off_both_ends_still_crosses_the_view() {
        // Ends a hundred billion pixels out either side: what crosses the view is still there.
        let view = Rect::from_min_max(pos2(-4.0, 0.0), pos2(804.0, 600.0));
        let (a, b) = clip_segment((-1.024e11, 300.0), (1.024e11, 300.0), view).expect("on screen");
        assert!(b.x - a.x > 800.0, "{a:?} {b:?}");
        // So does a slanted one.
        let (a, b) = clip_segment((-1.024e11, -1.024e11 + 300.0), (1.024e11, 1.024e11 + 300.0), view).expect("on screen");
        assert!((b - a).length() > 100.0, "{a:?} {b:?}");
    }

    const SIZE: egui::Vec2 = vec2(24.0, 14.0);

    fn no_overlaps(r: &[Rect]) -> bool {
        r.iter().enumerate().all(|(i, a)| r.iter().skip(i + 1).all(|b| !a.intersects(*b)))
    }

    #[test]
    fn long_lines_carry_their_label_in_the_middle() {
        let r = place_labels(&[(pos2(0.0, 50.0), pos2(200.0, 50.0), SIZE), (pos2(50.0, 0.0), pos2(50.0, 300.0), SIZE)], &[], Rect::EVERYTHING);
        assert_eq!(r[0].center(), pos2(100.0, 50.0));
        assert_eq!(r[1].center(), pos2(50.0, 150.0));
    }

    #[test]
    fn short_lines_put_the_label_beside_them() {
        let r = place_labels(&[(pos2(0.0, 50.0), pos2(10.0, 50.0), SIZE), (pos2(50.0, 0.0), pos2(50.0, 6.0), SIZE)], &[], Rect::EVERYTHING);
        assert!(r[0].min.y > 50.0, "below a short horizontal line: {:?}", r[0]);
        assert!(r[1].min.x > 50.0, "right of a short vertical line: {:?}", r[1]);
    }

    #[test]
    fn labels_never_overlap_even_when_crowded() {
        // Zoomed far out: every line collapses onto one spot.
        let crowd: Vec<(Pos2, Pos2, egui::Vec2)> =
            (0..100).map(|i| (pos2(10.0, 10.0), pos2(10.0 + (i % 2) as f32 * 0.5, 10.0 + (i % 3) as f32 * 0.5), SIZE)).collect();
        assert!(no_overlaps(&place_labels(&crowd, &[], Rect::EVERYTHING)));
        // Parallel lines a few pixels apart.
        let close: Vec<(Pos2, Pos2, egui::Vec2)> = (0..6).map(|i| (pos2(0.0, i as f32 * 3.0), pos2(100.0, i as f32 * 3.0), SIZE)).collect();
        let r = place_labels(&close, &[], Rect::EVERYTHING);
        assert!(no_overlaps(&r));
        assert_eq!(r[0].center(), pos2(50.0, 0.0), "the first keeps its place");
    }

    #[test]
    fn long_labels_by_the_canvas_edges_stay_whole_on_it() {
        let canvas = Rect::from_min_max(pos2(0.0, 0.0), pos2(400.0, 300.0));
        let long = vec2(300.0, 14.0);
        // A short level line by the left edge, an upright one by the right, a line by the bottom.
        let lines = [
            (pos2(4.0, 100.0), pos2(14.0, 100.0), long),
            (pos2(396.0, 40.0), pos2(396.0, 50.0), long),
            (pos2(200.0, 296.0), pos2(210.0, 296.0), long),
        ];
        let r = place_labels(&lines, &[], canvas);
        assert!(r.iter().all(|r| canvas.contains_rect(*r)), "{r:?}");
        assert!(no_overlaps(&r), "{r:?}");
        // Wider than the canvas: from its left edge.
        let r = place_labels(&[(pos2(200.0, 100.0), pos2(210.0, 100.0), vec2(500.0, 14.0))], &[], canvas);
        assert_eq!(r[0].min.x, canvas.min.x);
    }

    #[test]
    fn labels_moved_back_onto_the_canvas_do_not_land_on_one_another() {
        let canvas = Rect::from_min_max(pos2(0.0, 0.0), pos2(400.0, 300.0));
        let long = vec2(300.0, 14.0);
        // Two short upright lines by the bottom-right corner: beside them is off the canvas.
        let lines = [(pos2(360.0, 289.0), pos2(360.0, 297.0), long), (pos2(390.0, 290.0), pos2(390.0, 298.0), long)];
        let r = place_labels(&lines, &[], canvas);
        assert!(r.iter().all(|r| canvas.contains_rect(*r)), "{r:?}");
        assert!(no_overlaps(&r), "{r:?}");
        // Beside it and past its ends all taken: wherever on the canvas is free.
        let taken = [Rect::from_min_max(pos2(300.0, 0.0), pos2(400.0, 300.0)), Rect::from_min_max(pos2(0.0, 260.0), pos2(400.0, 300.0))];
        let r = place_labels(&[(pos2(390.0, 290.0), pos2(390.0, 298.0), vec2(60.0, 14.0))], &taken, canvas);
        assert!(canvas.contains_rect(r[0]) && !taken.iter().any(|t| r[0].intersects(*t)), "{r:?}");
    }

    #[test]
    fn crowded_labels_find_the_free_room_left_between_others() {
        let canvas = Rect::from_min_max(pos2(0.0, 0.0), pos2(400.0, 300.0));
        let long = vec2(300.0, 14.0);
        // Eight short upright lines down the right edge, then two by the bottom-right corner: the
        // last two find the rows left free between the first eight's labels.
        let upright = |x: f32, y: f32| (pos2(x, y - 4.0), pos2(x, y + 4.0), long);
        let lines: Vec<_> = (0..8).map(|i| upright(360.0, 16.0 + 36.0 * i as f32)).chain([upright(360.0, 293.0), upright(390.0, 294.0)]).collect();
        let r = place_labels(&lines, &[], canvas);
        assert!(r.iter().all(|r| canvas.contains_rect(*r)), "{r:?}");
        assert!(no_overlaps(&r), "{r:?}");
        // No room left at all: the rest go past the edge, still on none of the others.
        let full: Vec<_> = (0..20).map(|i| upright(360.0, 15.0 * i as f32)).collect();
        let r = place_labels(&full, &[], canvas);
        assert!(no_overlaps(&r), "{r:?}");
        assert!(r.iter().any(|r| !canvas.contains_rect(*r)), "{r:?}");
    }

    #[test]
    fn labels_keep_clear_of_the_size_label() {
        let size = Rect::from_center_size(pos2(50.0, 100.0), vec2(60.0, 16.0));
        // A long line slides its label along itself, past the size label.
        let r = place_labels(&[(pos2(50.0, 80.0), pos2(50.0, 200.0), SIZE)], &[size], Rect::EVERYTHING);
        assert_eq!(r.len(), 1);
        assert!(!r[0].intersects(size) && r[0].center().x == 50.0, "{:?}", r[0]);
        // A short one moves beside it.
        let r = place_labels(&[(pos2(50.0, 90.0), pos2(50.0, 110.0), SIZE)], &[size], Rect::EVERYTHING);
        assert!(!r[0].intersects(size), "{:?}", r[0]);
    }
}
