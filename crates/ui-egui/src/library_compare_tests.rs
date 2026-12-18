//! Compare libraries lays two team libraries' Show usage answers side by side: each week a row,
//! each library's component insertions in that week's row, and the weeks kept in step when the
//! two answers' periods don't start on the same Monday.

use serde_json::{Value, json};

use crate::live_tests::{flat, has_text};
use crate::panels::assets_panel::{compare_answer, compared_weeks};

const WEEK: u64 = 7 * 86_400;
/// A Monday, 2026-11-30 00:00 UTC.
const MONDAY: u64 = 1_795_996_800;

fn answer(name: &str, days: u64, period: &[u64], weeks: &[(u64, u64)]) -> Value {
    json!({
        "name": name,
        "days": days,
        "actionsKnown": true,
        "insertions": weeks.iter().map(|w| w.1).sum::<u64>(),
        "periodWeeks": period,
        "weeks": weeks.iter().map(|(week, n)| json!({"week": week, "insertions": n, "detachments": 1})).collect::<Vec<_>>(),
    })
}

#[test]
fn each_library_counts_in_its_own_column_of_the_same_week() {
    let period = [MONDAY, MONDAY + WEEK, MONDAY + 2 * WEEK];
    let old = answer("Old kit", 30, &period, &[(MONDAY + WEEK, 9)]);
    let new = answer("New kit", 30, &period, &[(MONDAY + WEEK, 2), (MONDAY + 2 * WEEK, 5)]);
    assert_eq!(compared_weeks(&old, &new), vec![(MONDAY, 0, 0), (MONDAY + WEEK, 9, 2), (MONDAY + 2 * WEEK, 0, 5)]);
    assert_eq!(compared_weeks(&new, &old)[1], (MONDAY + WEEK, 2, 9), "the columns follow the order chosen");
}

#[test]
fn periods_that_start_on_different_mondays_stay_aligned_by_date() {
    // The second answer came after a Monday passed: its period has moved on a week.
    let old = answer("Old kit", 90, &[MONDAY, MONDAY + WEEK], &[(MONDAY, 4), (MONDAY + WEEK, 3)]);
    let new = answer("New kit", 90, &[MONDAY + WEEK, MONDAY + 2 * WEEK], &[(MONDAY + WEEK, 6), (MONDAY + 2 * WEEK, 1)]);
    assert_eq!(compared_weeks(&old, &new), vec![(MONDAY, 4, 0), (MONDAY + WEEK, 3, 6), (MONDAY + 2 * WEEK, 0, 1)]);
    // Without the period's weeks (an older answer), the counted weeks still line up.
    let bare = |v: &Value| json!({"weeks": v["weeks"]});
    assert_eq!(compared_weeks(&bare(&old), &bare(&new)), compared_weeks(&old, &new));
}

fn drawn(pair: &[Value; 2]) -> Vec<egui::Shape> {
    let ctx = egui::Context::default();
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| compare_answer(ui, 600.0, egui::Id::unique("library_compare_tests"), pair));
    out.textures_delta.clear();
    flat(&out.shapes)
}

#[test]
fn the_comparison_names_both_libraries_and_their_counts_for_the_week() {
    let period = [MONDAY, MONDAY + WEEK];
    let pair = [answer("Old kit", 90, &period, &[(MONDAY + WEEK, 9)]), answer("New kit", 90, &period, &[(MONDAY + WEEK, 2)])];
    let shapes = drawn(&pair);
    for text in ["Past 90 days", "Old kit: 9 inserted", "New kit: 2 inserted", "Week of", "Old kit", "New kit", "2026-12-07", "9", "2"] {
        assert!(has_text(&shapes, text), "{text}");
    }
}

#[test]
fn a_server_without_weekly_counts_says_so_for_its_library() {
    let pair = [answer("Old kit", 30, &[MONDAY], &[]), json!({"name": "New kit"})];
    let shapes = drawn(&pair);
    assert!(has_text(&shapes, "New kit: this server doesn't count insertions"));
    assert!(!has_text(&shapes, "Week of"), "no table with one side missing");
}
