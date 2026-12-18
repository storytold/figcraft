//! Show usage's period line sums the list the Type choice shows, so it never reads 0 above a list
//! with counts, and a server that doesn't count a kind says so for that kind alone. The answer draws
//! its totals, its period and the rows of the list chosen.

use serde_json::json;

use crate::live_tests::{flat, has_text};
use crate::panels::assets_panel::{period_totals, usage_answer, usage_collections, usage_listed};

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

/// What Show usage draws for the variables of `v` filtered to `collection` in the order at `order`
/// (0 most used, 1 most inserted, 2 fewest inserted).
fn variables_drawn(v: &serde_json::Value, collection: Option<&str>, order: usize) -> Vec<egui::Shape> {
    let ctx = egui::Context::default();
    let id = egui::Id::unique("usage_summary_tests");
    ctx.data_mut(|d| {
        d.insert_temp(id.with("kind"), 2usize);
        d.insert_temp(id.with(("order", "variables")), order);
        if let Some(c) = collection {
            d.insert_temp(id.with(("collection", "variables")), c.to_string());
        }
    });
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| usage_answer(ui, 600.0, id, v));
    out.textures_delta.clear();
    flat(&out.shapes)
}

/// Two collections with a variable named Accent each, used differently: Brand's on the most
/// layers, Product's the most inserted, and ten more of Product's in between, so Product's list is
/// longer than the rows shown at first.
fn two_collections() -> serde_json::Value {
    let mut variables = vec![json!({"name": "Accent", "collection": "Brand", "layers": 100, "files": 5, "insertions": 0})];
    variables.extend((0..10).map(|i| json!({"name": format!("P{i}"), "collection": "Product", "layers": 20 - i, "files": 1, "insertions": 20 - i})));
    variables.push(json!({"name": "Accent", "collection": "Product", "layers": 2, "files": 2, "insertions": 50}));
    json!({"days": 30, "files": [{}], "instances": 0, "assetActionsKnown": true, "assetsKnown": true, "components": [], "variables": variables})
}

#[test]
fn variables_filter_to_one_collection_and_sort_by_insertions_before_the_first_rows() {
    let v = two_collections();
    let rows = v["variables"].as_array().unwrap();
    assert_eq!(usage_collections(rows), ["Brand", "Product"]);
    let listed = |collection, order| -> Vec<(String, u64)> {
        let row = |r: &serde_json::Value| (r["name"].as_str().unwrap_or_default().to_string(), r["insertions"].as_u64().unwrap_or(0));
        usage_listed(rows, collection, order).into_iter().map(|(_, r)| row(r)).collect()
    };
    assert_eq!(listed(Some("Product"), 0).len(), 11, "Brand's Accent is left out");
    assert_eq!(listed(Some("Brand"), 0), [("Accent".to_string(), 0)]);
    let (most, fewest) = (listed(Some("Product"), 1), listed(Some("Product"), 2));
    assert!(most.windows(2).all(|p| p[0].1 >= p[1].1) && fewest.windows(2).all(|p| p[0].1 <= p[1].1));
    assert_eq!(most[0], ("Accent".to_string(), 50));

    let brand_accent = "100 layers in 5 files";
    let product_accent = "2 layers in 2 files · 50 inserted";
    let drawn = variables_drawn(&v, Some("Product"), 1);
    assert!(has_text(&drawn, product_accent) && has_text(&drawn, "P6") && !has_text(&drawn, "P7"), "the most inserted first");
    assert!(!has_text(&drawn, brand_accent), "only Product's rows");
    let drawn = variables_drawn(&v, Some("Product"), 2);
    assert!(has_text(&drawn, "P9") && has_text(&drawn, "P2") && !has_text(&drawn, "P1"), "the fewest inserted first");
    assert!(!has_text(&drawn, product_accent) && !has_text(&drawn, brand_accent));
    assert!(has_text(&drawn, "Show all"), "Product's eleven rows are more than the first");
    let drawn = variables_drawn(&v, Some("Brand"), 1);
    assert!(has_text(&drawn, brand_accent) && !has_text(&drawn, product_accent));
    assert!(!has_text(&drawn, "Show all"), "Brand's one row needs no Show all");
    let drawn = variables_drawn(&v, None, 0);
    assert!(has_text(&drawn, brand_accent) && has_text(&drawn, "All collections"), "everything until a collection is chosen");
}
