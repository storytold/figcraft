//! Show usage's period line sums the list the Type choice shows, so it never reads 0 above a list
//! with counts, and a server that doesn't count a kind says so for that kind alone. The answer draws
//! its totals, its period and the rows of the list chosen.

use egui::{Event, PointerButton, Shape};
use figcraft_engine::Session;
use figcraft_engine::figcraft_collab::message::{AssetUsage, ClientMsg, LibraryReply, LibraryReq, WeekActions};
use figcraft_engine::live::{Event as LiveEvent, HostOptions, LiveLink, Presence, SessionInfo};
use serde_json::{Value, json};

use crate::live_tests::{flat, has_text, text_center, texts};
use crate::panels::assets_panel::{period_totals, usage_answer};

fn totals(v: &Value, kind: &str) -> Option<(u64, u64)> {
    period_totals(v, kind, v[kind].as_array().into_iter().flatten())
}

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
    assert_eq!(totals(&v, "components"), Some((0, 0)));
    assert_eq!(totals(&v, "styles"), Some((5, 1)));
    assert_eq!(totals(&v, "variables"), Some((1, 4)));
}

#[test]
fn a_server_that_doesnt_count_a_kind_has_no_totals_for_it() {
    let v = json!({"actionsKnown": true, "components": [{"insertions": 2, "detachments": 1}], "styles": [{"layers": 3}]});
    assert_eq!(totals(&v, "components"), Some((2, 1)));
    assert_eq!(totals(&v, "styles"), None, "a server from before them");
    assert_eq!(totals(&json!({}), "components"), None);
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

#[test]
fn a_collection_with_only_past_insertions_stays_selected_in_a_shorter_period() {
    let ctx = egui::Context::default();
    let id = egui::Id::unique("usage_period_change");
    ctx.data_mut(|d| {
        d.insert_temp(id.with("kind"), 2usize);
        d.insert_temp(id.with(("collection", "variables")), "Brand".to_string());
    });
    let recent = json!({"collection": "Product", "name": "Active", "layers": 1, "insertions": 3});
    let mut report = json!({"days": 90, "assetsKnown": true, "assetActionsKnown": true, "variables": [
        recent, {"collection": "Brand", "name": "Historical", "layers": 0, "insertions": 1}
    ]});
    let frame = |v: &Value| {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| usage_answer(ui, 600.0, id, v));
        out.textures_delta.clear();
        flat(&out.shapes)
    };
    let long = frame(&report);
    assert!(has_text(&long, "Historical"));
    assert!(has_text(&long, "Past 90 days: 1 inserted · 0 detached"));

    report["days"] = json!(30);
    report["variables"] = json!([recent]);
    let short = frame(&report);
    for text in ["Brand", "Nothing counted yet", "Past 30 days: 0 inserted · 0 detached"] {
        assert!(has_text(&short, text), "{text}");
    }
    assert!(!has_text(&short, "Active"));
}

/// Keep one consumer's reports in memory. Its Brand binding predates the selected period.
struct UsageLink {
    archive: Vec<u8>,
    brand: String,
    assets: Vec<AssetUsage>,
    actions: Vec<WeekActions<String>>,
}

impl LiveLink for UsageLink {
    fn host(&mut self, _: u64, _: HostOptions) -> Result<SessionInfo, String> {
        Err("usage test link only serves libraries".into())
    }
    fn join(&mut self, _: u64, _: &str, _: &str) -> Result<(), String> {
        Err("usage test link only serves libraries".into())
    }
    fn leave(&mut self, _: u64) {}
    fn presence(&mut self, _: u64, _: &Presence) {}
    fn send(&mut self, _: u64, _: ClientMsg) {}
    fn poll(&mut self) -> Vec<(u64, LiveEvent)> {
        Vec::new()
    }
    fn library(&mut self, _: &str, req: LibraryReq) -> Result<LibraryReply, String> {
        Ok(match req {
            LibraryReq::Fetch { .. } => LibraryReply::Library { version: 1, archive: self.archive.clone() },
            LibraryReq::Usage => LibraryReply::Usage(vec![]),
            LibraryReq::Detached => LibraryReply::Detached(vec![]),
            LibraryReq::Actions => LibraryReply::Actions(vec![]),
            LibraryReq::Assets => LibraryReply::Assets(self.assets.clone()),
            LibraryReq::AssetActions => LibraryReply::AssetActions(self.actions.clone()),
            other => return Err(format!("unexpected request {other:?}")),
        })
    }
    fn library_background(&mut self, jobs: Vec<(String, LibraryReq)>) -> bool {
        for (_, req) in jobs {
            match req {
                LibraryReq::ReportAssets(report) => self.assets = vec![report],
                LibraryReq::ReportAssetActions(report) => {
                    let monday = chrono::Utc::now().date_naive().week(chrono::Weekday::Mon).first_day();
                    let this_week = monday.and_time(chrono::NaiveTime::MIN).and_utc().timestamp() as u64;
                    self.actions = report
                        .inserted
                        .into_iter()
                        .map(|(component, insertions)| {
                            let week = if component == self.brand { 0 } else { this_week };
                            WeekActions { week, component, insertions, detachments: 0 }
                        })
                        .collect();
                }
                _ => {}
            }
        }
        true
    }
}

fn published_usage() -> Value {
    let mut owner = Session::new();
    let mut bindings = Vec::new();
    for collection in ["Brand", "Product"] {
        let c = owner.execute("variable.createCollection", &json!({"name": collection})).unwrap();
        let count = if collection == "Brand" { 1 } else { 10 };
        for i in 1..=count {
            let name = if i == count { "Accent".to_string() } else { format!("P{i}") };
            let v = owner.execute("variable.create", &json!({"collection": c["id"], "type": "color", "name": name, "value": "#123456"})).unwrap();
            bindings.push((v["id"].as_str().unwrap().to_string(), i));
        }
    }
    owner.execute("library.publish", &json!({})).unwrap();
    let archive = figcraft_engine::library_server::archive(owner.doc().unwrap().published.as_ref().unwrap()).unwrap();
    let mut user = Session::new();
    user.live.install(Box::new(UsageLink { archive, brand: bindings[0].0.clone(), assets: vec![], actions: vec![] }));
    let lib = user.execute("library.add", &json!({"path": "ws://127.0.0.1:9/?file=f&token=t"})).unwrap();
    for (key, count) in bindings {
        let layers: Vec<_> =
            (0..count).map(|x| user.execute("shape.rectangle", &json!({"x": x, "y": 0, "width": 10, "height": 10})).unwrap()["id"].clone()).collect();
        user.execute("library.bindVariable", &json!({"library": lib["id"], "variable": key, "ids": layers, "field": "fill"})).unwrap();
        // Product's Accent was inserted the most but is now used on only one layer.
        if count == 10 {
            user.execute("edit.delete", &json!({"ids": layers[1..]})).unwrap();
        }
    }
    user.refresh_server_libraries();
    user.execute("library.usage", &json!({"library": lib["id"]})).unwrap()
}

#[test]
fn variables_filter_to_one_collection_and_sort_by_insertions_before_the_first_rows() {
    let v = published_usage();
    let ctx = egui::Context::default();
    let id = egui::Id::unique("usage_summary_tests");
    let frame = |events| {
        let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| usage_answer(ui, 600.0, id, &v));
        out.textures_delta.clear();
        flat(&out.shapes)
    };
    let click = |label| {
        let pos = text_center(&frame(vec![]), label);
        for pressed in [true, false] {
            frame(vec![
                Event::PointerMoved(pos),
                Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() },
            ]);
        }
    };
    let names = |shapes: &[Shape]| {
        texts(shapes)
            .into_iter()
            .map(|(s, _, _)| s)
            .filter(|s| s == "Accent" || s.strip_prefix('P').is_some_and(|n| n.parse::<u32>().is_ok()))
            .collect::<Vec<_>>()
    };
    click("Components");
    click("Variables");
    click("All collections");
    click("Product");
    click("Most used");
    click("Most inserted");
    let most = frame(vec![]);
    assert_eq!(names(&most), ["Accent", "P9", "P8", "P7", "P6", "P5", "P4", "P3"]);
    assert!(has_text(&most, "1 layer in 1 file · 10 inserted"));
    assert!(has_text(&most, "Past 30 days: 55 inserted · 0 detached"));
    assert!(has_text(&most, "Show all"));

    click("Most inserted");
    click("Fewest inserted");
    let fewest = frame(vec![]);
    assert_eq!(names(&fewest), ["P1", "P2", "P3", "P4", "P5", "P6", "P7", "P8"]);
    assert!(has_text(&fewest, "Past 30 days: 55 inserted · 0 detached"));

    click("Product");
    click("Brand");
    let brand = frame(vec![]);
    assert_eq!(names(&brand), ["Accent"]);
    assert!(has_text(&brand, "1 layer in 1 file"));
    assert!(has_text(&brand, "Past 30 days: 0 inserted · 0 detached"));
    assert!(!has_text(&brand, "Show all"));

    click("Brand");
    click("All collections");
    let all = frame(vec![]);
    assert_eq!(names(&all), ["Accent", "P1", "P2", "P3", "P4", "P5", "P6", "P7"]);
    assert!(has_text(&all, "Past 30 days: 55 inserted · 0 detached"));
}
