//! Show usage charts each listed component, style and variable week by week over the period chosen:
//! insertions above the middle line, detachments below, one column a week in order, the week
//! pointed at labelled with its date and both counts (wrapped, never cut short), a row with no
//! history saying so instead, and every row of a long list reachable with Show all.

use egui::{Color32, Event, Modifiers, PointerButton, Pos2, Rect, Shape, pos2};
use serde_json::{Value, json};

use crate::live_tests::{flat, has_text, text_center, texts};
use crate::panels::assets_panel::usage_answer;
use crate::panels::usage_chart::{Week, series};
use crate::theme::Tokens;

const WEEK: u64 = 7 * 86_400;
/// A Monday (2025-12-01, 00:00 UTC).
const MONDAY: u64 = 1_764_547_200;
/// The panel width the charts are drawn at, unless a test narrows it.
const W: f32 = 260.0;
/// The periods Show usage offers, in days, with the weeks each overlaps.
const PERIODS: [(u64, u64); 3] = [(30, 5), (90, 14), (365, 53)];

/// The Mondays of `n` weeks ending with [`MONDAY`].
fn period(n: u64) -> Vec<u64> {
    (0..n).map(|i| MONDAY - (n - 1 - i) * WEEK).collect()
}

/// Counts in the last week and the one `back` weeks before it.
fn counted(back: u64) -> Value {
    json!([
        {"week": MONDAY - back * WEEK, "insertions": 4, "detachments": 0},
        {"week": MONDAY, "insertions": 3, "detachments": 1},
    ])
}

/// A Show usage answer over `days` (`weeks` weeks): one component, style and variable counted in
/// the last week and the one `back` weeks before it, and a second variable never counted.
fn answer(days: u64, weeks: u64, back: u64) -> Value {
    let c = counted(back);
    json!({
        "days": days,
        "files": [{}],
        "instances": 2,
        "actionsKnown": true,
        "assetActionsKnown": true,
        "assetsKnown": true,
        "periodWeeks": period(weeks),
        "components": [{"name": "Button", "instances": 2, "files": 1, "insertions": 7, "detachments": 1, "weeks": c}],
        "styles": [{"name": "Brand", "layers": 2, "files": 1, "insertions": 7, "detachments": 1, "weeks": c}],
        "variables": [
            {"name": "Accent", "layers": 1, "files": 1, "insertions": 7, "detachments": 1, "weeks": c},
            {"name": "Muted", "layers": 1, "files": 1, "insertions": 0, "detachments": 0, "weeks": []},
        ],
    })
}

/// What Show usage draws for `v`, `w` wide, with the Type choice at `kind`, after a frame to lay
/// out and one frame per entry of `frames` with its events.
fn drawn_after(v: &Value, kind: usize, w: f32, frames: Vec<Vec<Event>>) -> (Vec<Shape>, Tokens) {
    let ctx = egui::Context::default();
    let id = egui::Id::unique("usage_chart_tests");
    ctx.data_mut(|d| d.insert_temp(id.with("kind"), kind));
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| usage_answer(ui, w, id, v));
    for events in frames {
        out.textures_delta.clear();
        out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| usage_answer(ui, w, id, v));
    }
    out.textures_delta.clear();
    (flat(&out.shapes), Tokens::get(&ctx))
}

/// What Show usage draws for `v` with the pointer at `pointer`.
fn drawn(v: &Value, kind: usize, pointer: Option<Pos2>) -> (Vec<Shape>, Tokens) {
    drawn_after(v, kind, W, vec![pointer.map(|p| vec![Event::PointerMoved(p)]).unwrap_or_default()])
}

/// The filled rectangles painted in `color`, left to right.
fn bars(shapes: &[Shape], color: Color32) -> Vec<Rect> {
    let mut out: Vec<Rect> = shapes
        .iter()
        .filter_map(|s| match s {
            Shape::Rect(r) if r.fill == color => Some(r.rect),
            _ => None,
        })
        .collect();
    out.sort_by(|a, b| a.min.x.total_cmp(&b.min.x));
    out
}

fn click(p: Pos2) -> Vec<Vec<Event>> {
    let button = |pressed| Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    vec![vec![Event::PointerMoved(p), button(true)], vec![button(false)], vec![]]
}

#[test]
fn a_rows_weeks_lie_over_the_periods_with_the_others_at_zero() {
    let v = answer(30, 5, 2);
    let weeks = series(&v["periodWeeks"], &v["components"][0]);
    assert_eq!(weeks.len(), 5, "every week of the period");
    assert_eq!(weeks.last(), Some(&Week { start: MONDAY, inserted: 3, detached: 1 }));
    assert_eq!(weeks[2], Week { start: MONDAY - 2 * WEEK, inserted: 4, detached: 0 });
    assert_eq!(weeks.iter().filter(|w| w.inserted + w.detached == 0).count(), 3);
    // An answer without the period's weeks charts the row's own.
    assert_eq!(series(&Value::Null, &v["components"][0]).len(), 2);
}

#[test]
fn each_period_charts_insertions_above_and_detachments_below_week_by_week() {
    for (days, weeks) in PERIODS {
        let back = weeks - 2;
        let v = answer(days, weeks, back);
        // Components, styles and variables.
        for kind in 0..3 {
            let (shapes, t) = drawn(&v, kind, None);
            assert!(has_text(&shapes, "Inserted") && has_text(&shapes, "Detached"), "the key, {days} days");
            let (up, down) = (bars(&shapes, t.accent), bars(&shapes, t.danger));
            // Two weeks inserted (the key's swatch is one more), one detached (and its swatch).
            assert_eq!((up.len(), down.len()), (3, 2), "{days} days, kind {kind}");
            let (older, latest) = (up[1], up[2]);
            assert!(older.max.x < latest.min.x, "the earlier week is to the left");
            let gap = (latest.min.x - older.min.x) / back as f32;
            assert!(gap > 0.0 && gap * (weeks as f32) < W, "{days} days fit the row");
            assert!(older.height() > latest.height(), "4 insertions stand taller than 3");
            let detached = down[1];
            assert!(detached.min.y >= latest.max.y - 0.5, "detachments hang below the insertions' line");
            assert!((detached.center().x - latest.center().x).abs() < 0.5, "in the same week's column");
        }
    }
}

#[test]
fn a_row_with_no_history_shows_an_empty_state() {
    let (shapes, t) = drawn(&answer(30, 5, 1), 2, None);
    assert!(has_text(&shapes, "No insertions or detachments in this period"), "Muted's history is empty");
    // Accent's chart is the only one: the key once, and its own two weeks.
    assert_eq!(bars(&shapes, t.accent).len(), 3);
    assert_eq!(texts(&shapes).iter().filter(|(s, _, _)| s == "Inserted").count(), 1);
}

#[test]
fn pointing_at_a_week_labels_it_with_its_counts() {
    let v = answer(90, 14, 12);
    let (shapes, t) = drawn(&v, 0, None);
    let (older, latest) = (bars(&shapes, t.accent)[1], bars(&shapes, t.accent)[2]);
    let (shapes, _) = drawn(&v, 0, Some(latest.center()));
    assert!(has_text(&shapes, "Week of 2025-12-01: 3 inserted · 1 detached"), "the week pointed at");
    let (shapes, _) = drawn(&v, 0, Some(pos2(older.center().x, older.max.y)));
    assert!(has_text(&shapes, "Week of 2025-09-08: 4 inserted · 0 detached"));
}

#[test]
fn a_weeks_label_keeps_both_counts_whole_in_a_narrow_panel() {
    let w = 150.0;
    let mut v = answer(365, 53, 10);
    v["components"][0]["weeks"] = json!([{"week": MONDAY, "insertions": 1_234_567, "detachments": 7_654_321}]);
    let (shapes, t) = drawn_after(&v, 0, w, vec![vec![]]);
    let bar = *bars(&shapes, t.accent).last().unwrap();
    let (shapes, _) = drawn_after(&v, 0, w, vec![vec![Event::PointerMoved(bar.center())]]);
    let label = "Week of 2025-12-01: 1234567 inserted · 7654321 detached";
    let (_, pos, size) = texts(&shapes).into_iter().find(|(s, _, _)| s == label).expect("the whole label");
    assert!(pos.x >= 0.0 && pos.x + size.x <= w, "it wraps inside the panel: {pos:?} {size:?}");
    assert!(size.y > 14.0, "on more than one line");
}

#[test]
fn a_long_list_shows_every_row_and_chart_with_show_all() {
    let mut v = answer(30, 5, 1);
    let rows: Vec<Value> = (0..11)
        .map(|i| json!({"name": format!("Part {i}"), "instances": 1, "files": 1, "insertions": 3, "detachments": 1, "weeks": [{"week": MONDAY, "insertions": 3, "detachments": 1}]}))
        .collect();
    v["components"] = json!(rows);
    let (shapes, _) = drawn(&v, 0, None);
    assert!(has_text(&shapes, "Part 0") && !has_text(&shapes, "Part 10"), "a long list starts short");
    // Each chart has one key, so its "Inserted" counts the charts.
    let charts = |s: &[Shape]| texts(s).iter().filter(|(s, _, _)| s == "Inserted").count();
    assert_eq!(charts(&shapes), 8);
    let (shapes, _) = drawn_after(&v, 0, W, click(text_center(&shapes, "Show all")));
    assert!(has_text(&shapes, "Part 10") && has_text(&shapes, "Show fewer"), "every row after Show all");
    assert_eq!(charts(&shapes), 11, "and each its chart");
}

#[test]
fn variable_modes_keep_their_insertions_alone_without_a_chart() {
    let mut v = answer(30, 5, 1);
    v["modes"] = json!([{"name": "Dark", "collection": "Theme", "layers": 2, "files": 1, "insertions": 3}]);
    // Components, styles, variables, then modes.
    let (shapes, t) = drawn(&v, 3, None);
    assert!(has_text(&shapes, "Theme · Dark"), "the mode is listed");
    assert!(!has_text(&shapes, "Inserted") && !has_text(&shapes, "No insertions or detachments in this period"), "no chart");
    assert!(bars(&shapes, t.danger).is_empty(), "nothing detached is drawn");
}

#[test]
fn an_older_server_without_weekly_counts_has_no_chart() {
    let mut v = answer(30, 5, 1);
    v["actionsKnown"] = json!(false);
    v["assetActionsKnown"] = json!(false);
    let (shapes, _) = drawn(&v, 0, None);
    assert!(!has_text(&shapes, "Inserted") && !has_text(&shapes, "No insertions or detachments in this period"));
}
