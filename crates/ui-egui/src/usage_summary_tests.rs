//! Show usage's period line sums the list the Type choice shows, so it never reads 0 above a list
//! with counts, and a server that doesn't count a kind says so for that kind alone. The answer draws
//! its totals, its period and the rows of the list chosen.

use serde_json::json;

use crate::live_tests::{flat, has_text};
use crate::panels::assets_panel::{period_totals, usage_answer};

#[test]
fn the_period_line_sums_the_list_shown() {
    let v = json!({
        "actionsKnown": true,
        "assetActionsKnown": true,
        "insertions": 0,
        "detachments": 0,
        "components": [],
        "styles": [{"insertions": 3, "detachments": 1}, {"insertions": 2, "detachments": 0}],
        "variables": [{"insertions": 1, "detachments": 4}],
    });
    assert_eq!(period_totals(&v, "components"), Some((0, 0)));
    assert_eq!(period_totals(&v, "styles"), Some((5, 1)));
    assert_eq!(period_totals(&v, "variables"), Some((1, 4)));
}

#[test]
fn a_server_that_doesnt_count_a_kind_has_no_totals_for_it() {
    let v = json!({"actionsKnown": true, "components": [{"insertions": 2, "detachments": 1}], "styles": [{"layers": 3}]});
    assert_eq!(period_totals(&v, "components"), Some((2, 1)));
    assert_eq!(period_totals(&v, "styles"), None, "a server from before them");
    assert_eq!(period_totals(&json!({}), "components"), None);
}

/// The texts Show usage draws for the answer `v` with the Type choice at `kind` (0 components,
/// 1 styles, 2 variables, 3 variable modes).
fn drawn(v: &serde_json::Value, kind: usize) -> Vec<egui::Shape> {
    let ctx = egui::Context::default();
    let id = egui::Id::unique("usage_summary_tests");
    ctx.data_mut(|d| d.insert_temp(id.with("kind"), kind));
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| usage_answer(ui, 600.0, id, v));
    out.textures_delta.clear();
    flat(&out.shapes)
}

#[test]
fn show_usage_draws_the_totals_the_period_and_the_list_chosen() {
    let v = json!({
        "days": 90,
        "files": [{}, {}],
        "instances": 5,
        "detachesKnown": true,
        "detached": 3,
        "actionsKnown": true,
        "assetActionsKnown": true,
        "assetsKnown": true,
        "components": [
            {"name": "Button", "instances": 4, "files": 2, "detached": 2, "insertions": 6, "detachments": 2},
            {"name": "Gone", "instances": 0, "files": 0, "detached": 3},
        ],
        "styles": [{"name": "Brand", "layers": 7, "files": 3, "insertions": 2, "detachments": 0}],
        "variables": [],
    });
    let components = drawn(&v, 0);
    for text in [
        "Used in 2 files · 5 instances · 3 detached",
        "Past 90 days: 6 inserted · 2 detached",
        "4 instances in 2 files · 2 detached · 6 inserted",
        "3 detached",
    ] {
        assert!(has_text(&components, text), "{text}");
    }
    let styles = drawn(&v, 1);
    assert!(has_text(&styles, "Past 90 days: 2 inserted · 0 detached"));
    assert!(has_text(&styles, "7 layers in 3 files · 2 inserted"));
    assert!(has_text(&drawn(&v, 2), "Nothing counted yet"), "an empty list says so");
}

#[test]
fn show_usage_lists_unused_variants_and_instances_with_unknown_variant() {
    let v = json!({"files": [{}, {}], "instances": 4, "components": [{
        "name": "Chip", "instances": 4, "files": 2, "unknownVariantInstances": 3, "variantsComplete": false,
        "variants": [{"name": "Default", "instances": 1}, {"name": "Pressed", "instances": 0}]
    }]});
    let shapes = drawn(&v, 0);
    for label in ["Chip", "Default", "At least 1 instance", "Pressed", "At least 0 instances", "Unknown variant", "3 instances"] {
        assert!(has_text(&shapes, label), "{label}");
    }
    assert!(!has_text(&shapes, "0 instances"), "a partial count never reads as an exact zero");
}

#[test]
fn show_usage_gives_exact_variant_counts_when_every_report_has_variant_detail() {
    let v = json!({"files": [{}], "instances": 1, "components": [{
        "name": "Chip", "instances": 1, "files": 1, "unknownVariantInstances": 0, "variantsComplete": true,
        "variants": [{"name": "Default", "instances": 1}, {"name": "Pressed", "instances": 0}]
    }]});
    let shapes = drawn(&v, 0);
    for label in ["1 instance", "0 instances"] {
        assert!(has_text(&shapes, label), "{label}");
    }
    assert!(!has_text(&shapes, "At least 0 instances"));
    assert!(!has_text(&shapes, "Unknown variant"));
}

#[test]
fn unused_inventory_rows_distinguish_zero_from_unavailable_reporting() {
    for (kind, list) in [(1, "styles"), (2, "variables")] {
        for (known, count, expected, absent) in
            [(true, Some(0), "0 layers in 0 files", "Usage unavailable"), (false, None, "Usage unavailable", "0 layers in 0 files")]
        {
            let shapes = drawn(&json!({"assetsKnown": known, (list): [{"name": "Muted", "layers": count, "files": count}]}), kind);
            assert!(has_text(&shapes, "Muted"));
            assert!(has_text(&shapes, expected));
            assert!(!has_text(&shapes, absent));
        }
    }
}

#[test]
fn show_usage_from_an_older_server_says_what_it_doesnt_count() {
    let shapes = drawn(&json!({"files": [{}, {}], "instances": 5, "components": []}), 0);
    for text in [
        "Used in 2 files · 5 instances",
        "This server doesn't count detached instances",
        "This server doesn't count styles and variables",
        "This server doesn't count insertions",
    ] {
        assert!(has_text(&shapes, text), "{text}");
    }
}

#[test]
fn variable_modes_are_named_with_their_collection_and_count_insertions_alone() {
    let v = json!({
        "days": 30,
        "files": [{}],
        "instances": 0,
        "assetActionsKnown": true,
        "assetsKnown": true,
        "components": [],
        "modes": [{"name": "Dark", "collection": "Theme", "layers": 2, "files": 1, "insertions": 3}, {"layers": 1, "files": 1}],
    });
    let modes = drawn(&v, 3);
    for text in ["Theme · Dark", "2 layers in 1 file · 3 inserted", "Past 30 days: 3 inserted", "(no longer published)"] {
        assert!(has_text(&modes, text), "{text}");
    }
    assert!(!has_text(&modes, "Past 30 days: 3 inserted · 0 detached"), "a mode is never detached");
}
