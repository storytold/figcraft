//! Icon libraries without the network: an archive shaped like the real one is unpacked into this
//! crate's own icons folder, where downloading was never turned on.

use figcraft_color::PaintKind;
use serde_json::json;

use super::{LIBRARIES, dir, downloads_allowed, unpack};
use crate::automation::file_access as fa;
use crate::{EngineError, Session};

const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256" fill="currentColor"><path d="M0,0H256V256H0Z"/></svg>"#;

/// A gzipped tar of `files` (path, contents), as npm packs one.
fn tgz(files: &[(&str, &str)]) -> Vec<u8> {
    let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
    for (path, text) in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(text.len() as u64);
        header.set_cksum();
        tar.append_data(&mut header, path, text.as_bytes()).unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap()
}

#[test]
fn archive_paths_map_to_variants_and_names_and_nothing_else_gets_out() {
    let [phosphor, bootstrap, hugeicons, tabler, lucide] = &LIBRARIES;
    assert_eq!((phosphor.place)("package/assets/regular/star.svg").as_deref(), Some("regular/star.svg"));
    assert_eq!((phosphor.place)("package/assets/bold/star-four-bold.svg").as_deref(), Some("bold/star-four.svg"));
    assert_eq!((bootstrap.place)("package/icons/heart.svg").as_deref(), Some("regular/heart.svg"));
    assert_eq!((bootstrap.place)("package/icons/heart-fill.svg").as_deref(), Some("fill/heart.svg"));
    assert_eq!((hugeicons.place)("package/dist/esm/ArrowDownAZIcon.js").as_deref(), Some("regular/arrow-down-az.svg"));
    assert_eq!((hugeicons.place)("package/dist/esm/Grid2x2Icon.js").as_deref(), Some("regular/grid-2x2.svg"));
    assert_eq!((tabler.place)("package/icons/filled/mail.svg").as_deref(), Some("fill/mail.svg"));
    assert_eq!((lucide.place)("package/icons/mail.svg").as_deref(), Some("regular/mail.svg"));
    for outside in [
        "package/icons/filled/sub/mail.svg",
        "package/icons/outline/../mail.svg",
        "package/assets/bold/../../evil-bold.svg",
        "package/assets/heavy/star-heavy.svg",
        "package/assets/bold/star.svg",
        "package/dist/index.mjs",
        "package/icons/sub/x.svg",
        "package/icons/Upper.svg",
        "package/dist/esm/../EvilIcon.js",
        "package/dist/esm/StarIcon.js.map",
        "package/dist/esm/index.js",
        "package/dist/cjs/StarIcon.js",
    ] {
        assert!(LIBRARIES.iter().all(|lib| (lib.place)(outside).is_none()), "{outside}");
    }
}

#[test]
fn svg_packs_keep_style_folders_separate_and_literal_fill_suffixes_intact() {
    let tabler = super::library("tabler").unwrap();
    let lucide = super::library("lucide").unwrap();
    let archive = tgz(&[
        ("package/LICENSE", "test licence"),
        ("package/icons/outline/box.svg", SQUARE),
        ("package/icons/filled/box.svg", SQUARE),
        ("package/categories/outline/Shapes/box.svg", SQUARE),
        ("package/icons/unknown/box.svg", SQUARE),
        ("package/icons/paint-fill.svg", SQUARE),
        ("package/font/sprite.svg", SQUARE),
    ]);
    let folder = dir().unwrap();
    assert_eq!(unpack(tabler, &archive, &folder), Ok(2));
    assert_eq!(unpack(lucide, &archive, &folder), Ok(1));
    let mut s = Session::new();
    for (library, variant, name) in [("tabler", "regular", "box"), ("tabler", "fill", "box"), ("lucide", "regular", "paint-fill")] {
        let p = json!({"library": library, "variant": variant});
        let found = s.execute("icons.search", &p).unwrap();
        assert_eq!(found["icons"], json!([{"library": library, "variant": variant, "name": name}]));
        let inserted = s.execute("icons.insert", &found["icons"][0]).unwrap();
        assert_eq!(json!(s.selection()), json!([inserted["id"]]));
    }
}

/// Original test geometry, in the per-icon module format of @hugeicons/core-free-icons 4.5.0.
const MARK: &str = r#"const Mark01Icon = [
  ["path", { d: "M5 4L13 12L5 20", stroke: "currentColor", strokeLinecap: "round", strokeLinejoin: "round", strokeWidth: "1.5", key: "0" }],
  ["circle", { cx: "19", cy: "12", r: "2", fill: "currentColor", key: "1" }]
];

export { Mark01Icon as default };
//# sourceMappingURL=Mark01Icon.js.map
"#;

#[test]
fn hugeicons_places_round_strokes_and_fills_in_the_chosen_colour() {
    let lib = super::library("hugeicons").unwrap();
    let old = format!("/** @deprecated Use Mark01Icon. */\n{}", MARK.replace("Mark01Icon", "OldMarkIcon"));
    let archive = tgz(&[
        ("package/LICENSE.md", "MIT"),
        ("package/dist/esm/Mark01Icon.js", MARK),
        ("package/dist/esm/OldMarkIcon.js", &old),
        ("package/dist/esm/index.js", "export {}"),
    ]);
    let root = dir().unwrap();
    assert_eq!(unpack(lib, &archive, &root), Ok(2));
    assert_eq!(fa::read_capped(root.join(lib.id).join("LICENSE"), 100).unwrap(), b"MIT");
    assert!(super::preview(lib, "regular", "old-mark", figcraft_color::Color::BLACK).is_some(), "old names still have a tile");
    let mut s = Session::new();
    let found = s.execute("icons.search", &json!({"library": lib.id, "query": "mark 01"})).unwrap();
    let name = &found["icons"][0]["name"];
    assert_eq!(name, "mark-01");
    let r = s.execute("icons.insert", &json!({"library": lib.id, "name": name, "color": "#1256AB"})).unwrap();
    let id = serde_json::from_value(r["id"].clone()).unwrap();
    let doc = s.doc().unwrap();
    let nodes = doc.subtree(id);
    let colour = figcraft_color::Color::from_hex("#1256AB");
    let line = nodes.iter().filter_map(|i| doc.node(*i)).find(|n| !n.strokes.is_empty()).unwrap();
    assert!(line.fills.is_empty(), "the open line has no implicit SVG fill");
    assert_eq!(line.strokes[0].solid_color(), colour);
    assert_eq!(line.stroke.cap_start, figcraft_doc::StrokeCap::Round);
    assert_eq!(line.stroke.join, figcraft_doc::StrokeJoin::Round);
    assert!(nodes.iter().filter_map(|i| doc.node(*i)).any(|n| n.fills.iter().any(|f| f.solid_color() == colour)), "the dot keeps its fill");
}

#[test]
fn hugeicons_refuses_incomplete_data_and_anything_other_than_static_shapes() {
    let data = MARK.as_bytes();
    for i in 0..data.len() {
        assert!(super::hugeicons::svg(&data[..i]).is_none(), "accepted a cut at {i}");
    }
    for invalid in [
        MARK.replace("circle", "script"),
        MARK.replace("strokeWidth", "onload"),
        MARK.replace("currentColor", "url(remote)"),
        MARK.replace("M5 4", "M5 4\" href=\"other"),
        MARK.replace("\"1.5\"", "width()"),
    ] {
        assert!(super::hugeicons::svg(invalid.as_bytes()).is_none(), "{invalid}");
    }
}

/// Held by the tests that install Phosphor into this crate's icons folder, one at a time.
static PHOSPHOR: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn a_downloaded_library_is_searched_and_its_icons_placed_at_any_size_colour_and_variant() {
    let _one = PHOSPHOR.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let lib = &LIBRARIES[0];
    let archive = tgz(&[
        ("package/LICENSE", "MIT"),
        ("package/assets/regular/star.svg", SQUARE),
        ("package/assets/regular/star-four.svg", SQUARE),
        ("package/assets/regular/house.svg", SQUARE),
        ("package/assets/bold/star-bold.svg", SQUARE),
        ("package/dist/index.mjs", "export {}"),
    ]);
    assert_eq!(unpack(lib, &archive, &dir().unwrap()), Ok(4));
    assert!(fa::exists(dir().unwrap().join("phosphor/LICENSE")), "the licence travels with the icons");

    let mut s = Session::new();
    let found = s.execute("icons.search", &json!({"library": "phosphor", "query": "Star"})).unwrap();
    assert_eq!(found["total"], 2, "{found}");
    let bold = s.execute("icons.search", &json!({"library": "phosphor", "variant": "bold", "query": "star"})).unwrap();
    assert_eq!(bold["icons"], json!([{"library": "phosphor", "variant": "bold", "name": "star"}]));
    let one = s.execute("icons.search", &json!({"library": "phosphor", "limit": 1})).unwrap();
    assert!(one["icons"].as_array().unwrap().len() < one["total"].as_u64().unwrap() as usize, "a limit shortens the list, not the total");

    let r = s
        .execute("icons.insert", &json!({"library": "phosphor", "name": "star", "variant": "bold", "size": 48, "color": "red", "x": 100, "y": 100}))
        .unwrap();
    let id = serde_json::from_value(r["id"].clone()).unwrap();
    assert_eq!(s.selection(), [id]);
    let doc = s.doc().unwrap();
    let icon = doc.node(id).unwrap();
    assert_eq!((icon.width, icon.height), (48.0, 48.0));
    assert_eq!(icon.name, "star");
    let red = doc
        .subtree(id)
        .iter()
        .filter_map(|i| doc.node(*i)?.fills.first().cloned())
        .any(|p| matches!(p.kind, PaintKind::Solid { color } if color.r > 0.99 && color.g < 0.01 && color.b < 0.01));
    assert!(red, "drawn in the colour asked for");

    for bad in [
        json!({"library": "phosphor", "name": "../../secret"}),
        json!({"library": "phosphor", "name": "missing"}),
        json!({"library": "phosphor", "name": "star", "variant": "heavy"}),
        json!({"library": "phosphor", "name": "star", "size": 0}),
        json!({"library": "phosphor", "name": "star", "color": "not a colour"}),
        json!({"library": "nope", "name": "star"}),
        json!({"name": "star"}),
    ] {
        assert!(matches!(s.execute("icons.insert", &bad), Err(EngineError::BadParams { .. })), "{bad}");
    }
}

#[test]
fn library_display_settings_survive_reopening_without_changing_library_identity() {
    let mut s = Session::new();
    let alias = json!({"library":"phosphor", "displayName":"  Toolbar  ", "hidden":true});
    s.execute("icons.configure", &alias).unwrap();
    let mut reopened = Session::new();
    reopened.prefs = serde_json::from_value(serde_json::to_value(&s.prefs).unwrap()).unwrap();
    let info = |s: &mut Session| {
        let list = s.execute("icons.libraries", &json!({})).unwrap();
        list["libraries"].as_array().unwrap().iter().find(|l| l["id"] == "phosphor").unwrap().clone()
    };
    let pack = info(&mut reopened);
    assert_eq!(pack["name"], "Phosphor Icons");
    assert_eq!(pack["displayName"], "Toolbar");
    assert_eq!(pack["hidden"], true);
    for name in ["toolbar", "Phosphor Icons", "a\nb"] {
        assert!(reopened.execute("icons.configure", &json!({"library":"bootstrap","displayName":name})).is_err());
    }
    assert!(reopened.execute("icons.configure", &json!({"library":"phosphor","displayName":"New","hidden":"no"})).is_err());
    assert_eq!(info(&mut reopened)["displayName"], "Toolbar", "invalid edits apply nothing");
    assert_eq!(info(&mut reopened)["hidden"], true);
    reopened.execute("icons.configure", &json!({"library":"phosphor","hidden":false})).unwrap();
    assert_eq!(info(&mut reopened)["displayName"], "Toolbar");
    reopened.execute("icons.configure", &json!({"library":"phosphor","displayName":""})).unwrap();
    let reset = info(&mut reopened);
    assert_eq!(reset["displayName"], reset["name"]);
    assert_eq!(reset["hidden"], false);
}

#[test]
fn nothing_downloads_until_the_user_turns_downloading_on() {
    let mut s = Session::new();
    assert!(!downloads_allowed(), "off by default");
    let refused = s.execute("icons.download", &json!({"library": "bootstrap"})).unwrap_err();
    assert!(matches!(&refused, EngineError::Disabled(cmd, _) if cmd == "icons.download"), "{refused}");
    let listed = s.execute("icons.libraries", &json!({})).unwrap();
    assert_eq!(listed["allowed"], false);
    assert!(listed["libraries"].as_array().unwrap().iter().all(|l| l.get("state").is_none()), "no download started: {listed}");
}

#[test]
fn an_archive_without_icons_installs_nothing() {
    let into = dir().unwrap().join("empty-archive");
    let refused = unpack(&LIBRARIES[1], &tgz(&[("package/LICENSE", "MIT"), ("package/README.md", "hi")]), &into);
    assert!(refused.is_err());
    assert!(!fa::exists(into.join("bootstrap")));
}

#[test]
fn an_icon_archive_without_its_licence_is_never_installed() {
    let into = dir().unwrap().join("missing-licence");
    let lib = super::library("hugeicons").unwrap();
    let archive = tgz(&[("package/dist/esm/Mark01Icon.js", MARK)]);
    let error = unpack(lib, &archive, &into).unwrap_err();
    assert!(error.contains("licence"), "{error}");
    assert!(!fa::exists(into.join(lib.id)));
}

#[test]
fn a_drawing_finds_the_downloaded_icon_of_its_shape() {
    let _one = PHOSPHOR.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let svg = |body: &str| format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256" fill="currentColor">{body}</svg>"#);
    let (square, circle, minus) =
        (svg(r#"<path d="M40,40H216V216H40Z"/>"#), svg(r#"<circle cx="128" cy="128" r="96"/>"#), svg(r#"<path d="M24,120H232V136H24Z"/>"#));
    let archive = tgz(&[
        ("package/LICENSE", "MIT"),
        ("package/assets/regular/square.svg", &square),
        ("package/assets/regular/circle.svg", &circle),
        ("package/assets/regular/minus.svg", &minus),
    ]);
    assert_eq!(unpack(&LIBRARIES[0], &archive, &dir().unwrap()), Ok(3));

    // The interface never waits for the shapes: they build on a thread of their own.
    let ready = || super::sketch::shapes_ready(&LIBRARIES[0], "regular");
    let started = std::time::Instant::now();
    let built = loop {
        if let Some(built) = ready() {
            break built;
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(60), "the shapes never got built");
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    assert_eq!(built.len(), 3);
    assert_eq!(super::sketch::shapes_ready(&LIBRARIES[0], "bold").map(|s| s.len()), Some(0), "a variant without icons has no shapes to wait for");

    let mut s = Session::new();
    let round: Vec<[f64; 2]> =
        (0..=40).map(|k| f64::from(k) / 40.0 * std::f64::consts::TAU).map(|a| [300.0 + 50.0 * a.cos(), 80.0 + 50.0 * a.sin()]).collect();
    let found = s.execute("icons.sketch", &json!({"library": "phosphor", "strokes": [round]})).unwrap();
    assert_eq!(found["total"], 3, "{found}");
    assert_eq!(found["icons"][0]["name"], "circle", "{found}");
    let boxy = json!([[[0, 0], [20, 0], [20, 20], [0, 20], [0, 0]]]);
    let found = s.execute("icons.sketch", &json!({"strokes": boxy, "limit": 1})).unwrap();
    assert_eq!(found["icons"].as_array().map(Vec::len), Some(1), "a limit shortens the list: {found}");
    assert_eq!(found["icons"][0]["name"], "square", "{found}");
    assert!(found["icons"][0]["score"].as_f64().is_some_and(|v| v > 0.0 && v <= 1.0), "{found}");
}

/// A variant whose icons all fail to render is built once and comes back empty, rather than being
/// built again every time the interface asks.
#[test]
fn icons_that_dont_render_are_shaped_once_not_forever() {
    let _one = PHOSPHOR.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let blank = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256"></svg>"#;
    let archive = tgz(&[
        ("package/LICENSE", "MIT"),
        ("package/assets/regular/star.svg", SQUARE),
        ("package/assets/thin/blank-thin.svg", blank),
        ("package/assets/thin/broken-thin.svg", "<svg"),
    ]);
    assert_eq!(unpack(&LIBRARIES[0], &archive, &dir().unwrap()), Ok(3));
    let ready = || super::sketch::shapes_ready(&LIBRARIES[0], "thin");
    let started = std::time::Instant::now();
    let built = loop {
        if let Some(built) = ready() {
            break built;
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(60), "the shapes kept being built");
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    assert!(built.is_empty(), "no icon had a shape");
    assert!(ready().is_some_and(|s| s.is_empty()), "the empty result is kept");
}
