//! Show usage charts each listed component, style and variable week by week over the period chosen:
//! insertions above the middle line, detachments below, one column a week in order, the week
//! pointed at labelled with its counts, and a row with no history says so instead.

use egui::{Color32, Event, Pos2, Rect, Shape, pos2};
use serde_json::{Value, json};

use crate::live_tests::{flat, has_text};
use crate::panels::assets_panel::usage_answer;
use crate::panels::usage_chart::{Week, series};
use crate::theme::Tokens;

const WEEK: u64 = 7 * 86_400;
/// A Monday (2025-12-01, 00:00 UTC).
const MONDAY: u64 = 1_764_547_200;

/// The Mondays of `n` weeks ending with [`MONDAY`].
fn period(n: u64) -> Vec<u64> {
    (0..n).map(|i| MONDAY - (n - 1 - i) * WEEK).collect()
}

/// A Show usage answer over `weeks` weeks, its one component and style counted in the last week
/// and the one `back` weeks before it, its variable never.
fn answer(weeks: u64, back: u64) -> Value {
    let counted = json!([
        {"week": MONDAY - back * WEEK, "insertions": 4, "detachments": 0},
        {"week": MONDAY, "insertions": 3, "detachments": 1},
    ]);
    json!({
        "days": weeks * 7,
        "files": [{}],
        "instances": 2,
        "actionsKnown": true,
        "assetActionsKnown": true,
        "assetsKnown": true,
        "periodWeeks": period(weeks),
        "components": [{"name": "Button", "instances": 2, "files": 1, "insertions": 7, "detachments": 1, "weeks": counted}],
        "styles": [{"name": "Brand", "layers": 2, "files": 1, "insertions": 7, "detachments": 1, "weeks": counted}],
        "variables": [{"name": "Accent", "layers": 1, "files": 1, "insertions": 0, "detachments": 0, "weeks": []}],
    })
}

/// What Show usage draws for `v` with the Type choice at `kind`, with the pointer at `pointer`
/// (a frame to lay out, then one with the pointer there).
fn drawn(v: &Value, kind: usize, pointer: Option<Pos2>) -> (Vec<Shape>, Tokens) {
    let ctx = egui::Context::default();
    let id = egui::Id::unique("usage_chart_tests");
    ctx.data_mut(|d| d.insert_temp(id.with("kind"), kind));
    ctx.run_ui(egui::RawInput::default(), |ui| usage_answer(ui, 260.0, id, v)).textures_delta.clear();
    let events = pointer.map(|p| vec![Event::PointerMoved(p)]).unwrap_or_default();
    let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| usage_answer(ui, 260.0, id, v));
    out.textures_delta.clear();
    (flat(&out.shapes), Tokens::get(&ctx))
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

#[test]
fn a_rows_weeks_lie_over_the_periods_with_the_others_at_zero() {
    let v = answer(5, 2);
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
    // Past 30 days, 90 days and a year.
    for (weeks, back) in [(5, 3), (14, 12), (53, 50)] {
        let v = answer(weeks, back);
        for kind in [0, 1] {
            let (shapes, t) = drawn(&v, kind, None);
            assert!(has_text(&shapes, "Inserted") && has_text(&shapes, "Detached"), "the key, {weeks} weeks");
            let (up, down) = (bars(&shapes, t.accent), bars(&shapes, t.danger));
            // Two weeks inserted (the key's swatch is one more), one detached (and its swatch).
            assert_eq!((up.len(), down.len()), (3, 2), "{weeks} weeks, kind {kind}");
            let (older, latest) = (up[1], up[2]);
            assert!(older.max.x < latest.min.x, "the earlier week is to the left");
            let gap = (latest.min.x - older.min.x) / back as f32;
            assert!(gap > 0.0 && gap * (weeks as f32) < 260.0, "{weeks} weeks fit the row");
            assert!(older.height() > latest.height(), "4 insertions stand taller than 3");
            let detached = down[1];
            assert!(detached.min.y >= latest.max.y - 0.5, "detachments hang below the insertions' line");
            assert!((detached.center().x - latest.center().x).abs() < 0.5, "in the same week's column");
        }
    }
}

#[test]
fn a_row_with_no_history_shows_an_empty_state() {
    let (shapes, t) = drawn(&answer(5, 1), 2, None);
    assert!(has_text(&shapes, "No insertions or detachments in this period"));
    assert!(bars(&shapes, t.accent).is_empty() && bars(&shapes, t.danger).is_empty(), "no chart");
    assert!(!has_text(&shapes, "Inserted"));
}

#[test]
fn pointing_at_a_week_labels_it_with_its_counts() {
    let v = answer(14, 12);
    let (shapes, t) = drawn(&v, 0, None);
    let (older, latest) = (bars(&shapes, t.accent)[1], bars(&shapes, t.accent)[2]);
    let (shapes, _) = drawn(&v, 0, Some(latest.center()));
    assert!(has_text(&shapes, "Week of 2025-12-01: 3 inserted · 1 detached"), "the week pointed at");
    assert!(!has_text(&shapes, "Inserted"), "its label stands in for the key");
    let (shapes, _) = drawn(&v, 0, Some(pos2(older.center().x, older.max.y)));
    assert!(has_text(&shapes, "Week of 2025-09-08: 4 inserted · 0 detached"));
}

#[test]
fn an_older_server_without_weekly_counts_has_no_chart() {
    let mut v = answer(5, 1);
    v["actionsKnown"] = json!(false);
    v["assetActionsKnown"] = json!(false);
    let (shapes, _) = drawn(&v, 0, None);
    assert!(!has_text(&shapes, "Inserted") && !has_text(&shapes, "No insertions or detachments in this period"));
}
