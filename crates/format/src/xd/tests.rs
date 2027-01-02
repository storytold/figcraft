use std::io::{Cursor, Write};

use figcraft_doc::geom::Point;
use figcraft_doc::{Document, Node, NodeKind};
use serde_json::{Value, json};
use zip::write::SimpleFileOptions;

use super::import;

/// An `.xd` archive (built here, from our own made-up content) with `members` besides `mimetype`.
pub(crate) fn archive(members: &[(&str, Value)]) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    z.start_file("mimetype", SimpleFileOptions::default()).unwrap();
    z.write_all(b"application/vnd.adobe.sparkler.project+dcxucf").unwrap();
    for (name, v) in members {
        z.start_file(*name, SimpleFileOptions::default()).unwrap();
        z.write_all(v.to_string().as_bytes()).unwrap();
    }
    z.finish().unwrap().into_inner()
}

/// One artboard named "Home" at `(x, y)`, 400 × 300, holding `layers` (in document coordinates).
pub(crate) fn one_board(x: f64, y: f64, layers: Value, resources: Value) -> Vec<u8> {
    let manifest = json!({"children": [{"path": "artwork", "children": [
        {"path": "pasteboard"},
        {"path": "artboard-a1", "name": "Home", "uxdesign#bounds": {"x": x, "y": y, "width": 400, "height": 300}}
    ]}]});
    let board = json!({"children": [{"type": "artboard", "artboard": {"children": layers},
        "style": {"fill": {"type": "solid", "color": {"mode": "RGB", "value": {"r": 255, "g": 255, "b": 255}}}}}]});
    archive(&[
        ("manifest", manifest),
        ("artwork/pasteboard/graphics/graphicContent.agc", json!({"children": []})),
        ("artwork/artboard-a1/graphics/graphicContent.agc", board),
        ("resources/graphics/graphicContent.agc", json!({"resources": resources})),
    ])
}

fn at(tx: f64, ty: f64) -> Value {
    json!({"a": 1, "b": 0, "c": 0, "d": 1, "tx": tx, "ty": ty})
}

fn solid(r: u8, g: u8, b: u8) -> Value {
    json!({"type": "solid", "color": {"mode": "RGB", "value": {"r": r, "g": g, "b": b}}})
}

fn named<'d>(doc: &'d Document, name: &str) -> &'d Node {
    doc.nodes().find(|n| n.name == name).unwrap_or_else(|| panic!("no layer {name}"))
}

fn origin(doc: &Document, name: &str) -> Point {
    doc.world_transform(named(doc, name).id) * Point::ORIGIN
}

#[test]
fn artboards_become_frames_with_their_layers_inside() {
    let layers = json!([
        {"type": "shape", "name": "Card", "transform": at(1020.0, 540.0), "style": {"fill": solid(200, 10, 10)},
         "shape": {"type": "rect", "x": 0, "y": 0, "width": 100, "height": 50, "r": [8, 8, 0, 0]}},
        {"type": "group", "name": "Icons", "transform": at(1100.0, 600.0), "group": {"children": [
            {"type": "shape", "name": "Dot", "transform": at(10.0, 0.0), "style": {"fill": solid(0, 0, 255)},
             "shape": {"type": "circle", "cx": 8, "cy": 8, "r": 8}},
            {"type": "shape", "name": "Chevron", "transform": at(40.0, 0.0),
             "style": {"stroke": {"type": "solid", "color": {"mode": "RGB", "value": {"r": 0, "g": 0, "b": 0}}, "width": 2}},
             "shape": {"type": "path", "path": "M 2 2 L 8 6 L 2 10"}}
        ]}}
    ]);
    let (doc, warnings) = import(&one_board(1000.0, 500.0, layers, json!({})), "Design").unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let home = named(&doc, "Home");
    assert!(home.kind.is_frame_like() && home.clip, "artboards are clipping frames");
    let card = named(&doc, "Card");
    assert_eq!(card.parent, Some(home.id));
    // Placed inside the frame where the document coordinates put it.
    let (frame, c) = (origin(&doc, "Home"), origin(&doc, "Card"));
    assert!((c.x - frame.x - 20.0).abs() < 1e-6 && (c.y - frame.y - 40.0).abs() < 1e-6, "{c:?} in {frame:?}");
    assert!(card.corners.radii[0] > 0.0 && card.corners.radii[2] == 0.0, "per-corner radii kept: {:?}", card.corners.radii);
    assert!(matches!(named(&doc, "Icons").kind, NodeKind::Group));
    assert!(matches!(named(&doc, "Dot").kind, NodeKind::Ellipse { .. }));
    let chevron = named(&doc, "Chevron");
    assert!(matches!(chevron.kind, NodeKind::Vector { .. }) && !chevron.strokes.is_empty() && chevron.fills.is_empty());
    // The group's offset carries to its layers, and the vector's box starts where its path does.
    let (dot, chev) = (origin(&doc, "Dot"), origin(&doc, "Chevron"));
    assert!((chev.x - dot.x - 32.0).abs() < 1e-6 && (chev.y - dot.y - 2.0).abs() < 1e-6, "{chev:?} vs {dot:?}");
}

#[test]
fn gradients_images_clips_shadows_and_ranged_text_come_across() {
    let layers = json!([
        {"type": "shape", "name": "Banner", "transform": at(0.0, 0.0),
         "style": {"fill": {"type": "gradient", "gradient": {"x1": 0, "y1": 0.5, "x2": 1, "y2": 0.5, "units": "objectBoundingBox", "ref": "g1"}},
                   "filters": [{"type": "dropShadow", "params": {"dropShadows": [{"dx": 0, "dy": 3, "r": 6,
                       "color": {"mode": "RGB", "value": {"r": 0, "g": 0, "b": 0}, "alpha": 0.2}}]}}]},
         "shape": {"type": "rect", "x": 0, "y": 0, "width": 200, "height": 40}},
        {"type": "shape", "name": "Photo", "transform": at(0.0, 50.0),
         "style": {"fill": {"type": "pattern", "pattern": {"width": 10, "height": 10, "meta": {"ux": {"scaleBehavior": "fill", "uid": "abc123"}}}}},
         "shape": {"type": "rect", "x": 0, "y": 0, "width": 100, "height": 100}},
        {"type": "group", "name": "Grid", "transform": at(0.0, 200.0), "style": {"clipPath": {"ref": "c1"}}, "group": {"children": [
            {"type": "shape", "name": "Cell", "transform": at(0.0, 0.0), "style": {"fill": solid(1, 2, 3)},
             "shape": {"type": "rect", "x": 0, "y": 0, "width": 300, "height": 300}}
        ]}},
        {"type": "text", "name": "Title", "transform": at(200.0, 100.0),
         "meta": {"ux": {"rangedStyles": [
             {"length": 4, "fontFamily": "Sans", "fontStyle": "Bold", "fontSize": 20, "charSpacing": 0, "fill": {"value": 4294901760_u64}},
             {"length": 6, "fontFamily": "Sans", "fontStyle": "Regular", "fontSize": 20, "charSpacing": 0, "fill": {"value": 4278190080_u64}}
         ]}},
         "style": {"fill": solid(0, 0, 0), "font": {"family": "Sans", "style": "Regular", "size": 20}, "textAttributes": {"paragraphAlign": "center", "letterSpacing": 50}},
         "text": {"frame": {"type": "positioned"}, "paragraphs": [{"lines": [[{"x": -50, "y": 0, "from": 0, "to": 10}]]}], "rawText": "Big plain\n"}},
        {"type": "text", "name": "Link", "transform": at(0.0, 300.0),
         "meta": {"ux": {"rangedStyles": [{"length": 4, "fontFamily": "Sans", "fontSize": 12, "underline": true, "fill": {"value": 4278190080_u64}}]}},
         "style": {"fill": solid(0, 0, 0), "font": {"family": "Sans", "style": "Regular", "size": 12}},
         "text": {"frame": {"type": "area", "width": 100, "height": 20}, "paragraphs": [], "rawText": "Docs"}}
    ]);
    let resources = json!({
        "gradients": {"g1": {"type": "linear", "stops": [
            {"offset": 0, "color": {"mode": "RGB", "value": {"r": 255, "g": 0, "b": 0}}},
            {"offset": 1, "color": {"mode": "RGB", "value": {"r": 0, "g": 0, "b": 255}}}]}},
        "clipPaths": {"c1": {"type": "clipPath", "children": [{"type": "shape", "shape": {"type": "rect", "x": 0, "y": 0, "width": 50, "height": 50}}]}}
    });
    let (doc, _) = import(&one_board(0.0, 0.0, layers, resources), "Design").unwrap();
    let banner = named(&doc, "Banner");
    assert!(matches!(banner.fills[0].kind, figcraft_doc::color::PaintKind::Gradient(_)));
    assert_eq!(banner.effects.len(), 1);
    // The image isn't in the archive: the layer still has its image fill (shown as missing).
    assert!(matches!(named(&doc, "Photo").fills[0].kind, figcraft_doc::color::PaintKind::Image(_)));
    let grid = named(&doc, "Grid");
    let first = doc.node(grid.children[0]).unwrap();
    assert!(first.is_mask && first.fills.iter().any(|f| f.visible && f.opacity > 0.0), "the clip path masks the group's layers, opaque");
    assert!(grid.height < 300.0, "the group takes the clip's bounds, not the cell's");
    let title = named(&doc, "Title");
    let NodeKind::Text(t) = &title.kind else { panic!("not text") };
    assert_eq!(t.characters, "Big plain", "the closing line break is dropped");
    assert!(t.runs.len() >= 2, "each styled range keeps its style: {:?}", t.runs);
    assert!(t.style.letter_spacing.resolve(20.0) > 0.0, "character spacing is a share of the size");
    // One range over the whole text keeps what only ranges carry.
    let NodeKind::Text(link) = &named(&doc, "Link").kind else { panic!("not text") };
    let underlined = |st: &figcraft_doc::TextStyle| st.decoration == figcraft_doc::TextDecoration::Underline;
    assert!(underlined(&link.style) || link.runs.iter().any(|r| underlined(&r.style)), "{link:?}");
    // Centred point text sits centred on its anchor.
    let o = origin(&doc, "Title");
    assert!((o.x + title.width / 2.0 - 200.0).abs() < 1e-6 && o.y < 100.0, "{o:?} width {}", title.width);
}

#[test]
fn pasteboard_layers_and_unknown_kinds() {
    let manifest = json!({"children": [{"path": "artwork", "children": [{"path": "pasteboard"}, {"path": "../evil", "name": "Bad"}]}]});
    let paste = json!({"children": [
        {"type": "shape", "name": "Loose", "transform": at(-50.0, -60.0), "style": {"fill": solid(9, 9, 9)},
         "shape": {"type": "rect", "x": 0, "y": 0, "width": 10, "height": 10}},
        {"type": "widget", "name": "Odd"}
    ]});
    let bytes = archive(&[("manifest", manifest), ("artwork/pasteboard/graphics/graphicContent.agc", paste)]);
    let (doc, warnings) = import(&bytes, "Loose").unwrap();
    let o = origin(&doc, "Loose");
    assert!((o.x + 50.0).abs() < 1e-6 && (o.y + 60.0).abs() < 1e-6);
    assert!(warnings.iter().any(|w| w.contains("widget")), "{warnings:?}");
    assert!(warnings.iter().any(|w| w.contains("folder")), "{warnings:?}");
}

#[test]
fn damaged_and_hostile_files_fail_cleanly() {
    assert!(import(b"not a zip", "x").is_err());
    // A ZIP without the XD project type.
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    z.start_file("manifest", SimpleFileOptions::default()).unwrap();
    z.write_all(b"{}").unwrap();
    assert!(import(&z.finish().unwrap().into_inner(), "x").is_err());
    // No manifest, a broken one, and an artboard whose layers are not JSON.
    assert!(import(&archive(&[]), "x").is_err());
    let manifest = json!({"children": [{"path": "artwork", "children": [{"path": "artboard-b", "name": "B", "uxdesign#bounds": {"x": 0, "y": 0, "width": 1, "height": 1}}]}]});
    let mut bytes = archive(&[("manifest", manifest)]);
    let (_, warnings) = import(&bytes, "x").unwrap();
    assert!(!warnings.is_empty());
    bytes.truncate(bytes.len() / 2);
    assert!(import(&bytes, "x").is_err());
    // Nesting deeper than the JSON reader follows: that artboard is skipped with a note.
    let mut deep = json!({"type": "shape", "shape": {"type": "rect", "width": 1, "height": 1}});
    for _ in 0..400 {
        deep = json!({"type": "group", "group": {"children": [deep]}});
    }
    let (_, warnings) = import(&one_board(0.0, 0.0, json!([deep]), json!({})), "x").unwrap();
    assert!(warnings.iter().any(|w| w.contains("damaged")), "{warnings:?}");
    // Odd values and wrong types everywhere.
    let junk = json!([
        {"type": "shape", "transform": {"a": "x", "tx": f64::MAX}, "shape": {"type": "rect", "width": -5, "height": null, "r": "big"}},
        {"type": "shape", "shape": {"type": "path", "path": "M 1 1 L nonsense"}},
        {"type": "shape", "shape": {"type": "circle"}},
        {"type": "text", "text": {"rawText": 5, "paragraphs": "no"}, "meta": {"ux": {"rangedStyles": [{"length": 1e30}, {"length": -1}]}}},
        {"type": "text", "text": {"rawText": "ab"}, "meta": {"ux": {"rangedStyles": [{"length": 99}, {"length": 99}]}}},
        {"type": "group", "style": {"clipPath": {"ref": "missing"}}, "group": {"children": 3}},
        {"type": "shape", "style": {"fill": {"type": "gradient", "gradient": {"ref": "nope"}}, "filters": [{"type": "x"}, 3]},
         "shape": {"type": "rect", "width": 1, "height": 1}},
        {"type": "shape", "style": {"fill": {"type": "pattern", "pattern": {"meta": {"ux": {"uid": "../../manifest"}}}}},
         "shape": {"type": "rect", "width": 1, "height": 1}},
        null, 7, "text"
    ]);
    let (doc, warnings) = import(&one_board(0.0, 0.0, junk, json!({"clipPaths": 4})), "x").unwrap();
    assert!(warnings.iter().any(|w| w.contains("path data")), "{warnings:?}");
    assert!(doc.nodes().count() > 1);
    // A clip path whose group is clipped by that same clip path doesn't recurse.
    let looped = json!({"type": "group", "style": {"clipPath": {"ref": "c"}}, "group": {"children": [
        {"type": "shape", "shape": {"type": "rect", "width": 5, "height": 5}}]}});
    let clips = json!({"clipPaths": {"c": {"children": [looped.clone(), {"type": "shape", "shape": {"type": "rect", "width": 2, "height": 2}}]}}});
    let (doc, warnings) = import(&one_board(0.0, 0.0, json!([looped]), clips), "x").unwrap();
    assert!(warnings.iter().any(|w| w.contains("anything but shapes")), "{warnings:?}");
    assert!(doc.nodes().any(|n| n.is_mask), "the clip path's own shape still clips");
}

/// Two artboards, "Home" (holding a "Go" button, id `go`) and "Detail" (holding "Back", id
/// `back`), with `interactions` as `interactions/interactions.json`.
fn linked(interactions: Value) -> Vec<u8> {
    let manifest = json!({"children": [{"path": "artwork", "children": [
        {"path": "artboard-a1", "id": "a1", "name": "Home", "uxdesign#bounds": {"x": 0, "y": 0, "width": 400, "height": 300}},
        {"path": "artboard-b2", "id": "b2", "name": "Detail", "uxdesign#bounds": {"x": 500, "y": 0, "width": 400, "height": 300}}
    ]}]});
    let button = json!({"type": "shape", "id": "go", "name": "Go", "transform": at(10.0, 10.0), "style": {"fill": solid(0, 0, 255)},
        "shape": {"type": "rect", "x": 0, "y": 0, "width": 80, "height": 30}});
    let back = json!({"type": "shape", "id": "back", "name": "Back", "transform": at(510.0, 10.0), "style": {"fill": solid(0, 0, 0)},
        "shape": {"type": "rect", "x": 0, "y": 0, "width": 30, "height": 30}});
    let board = |id: &str, kids: Value| json!({"children": [{"type": "artboard", "id": id, "artboard": {"children": kids}}]});
    archive(&[
        ("manifest", manifest),
        ("artwork/artboard-a1/graphics/graphicContent.agc", board("a1", json!([button]))),
        ("artwork/artboard-b2/graphics/graphicContent.agc", board("b2", json!([back]))),
        ("interactions/interactions.json", interactions),
    ])
}

fn flows(doc: &Document) -> Vec<figcraft_doc::proto::Flow> {
    let NodeKind::Page { flows, .. } = &doc.node(doc.pages[0]).unwrap().kind else { panic!("not a page") };
    flows.clone()
}

#[test]
fn tap_links_navigate_to_their_artboard_and_home_starts_the_flow() {
    use figcraft_doc::proto::{Action, Direction, Easing, Transition, Trigger};
    let interactions = json!({"version": "1.0.0", "homeArtboard": "b2", "interactions": {
        "go": [{"id": "i1", "enabled": true, "valid": true, "data": {"interaction": {"triggerEvent": "tap", "action": "artboard-transition",
            "properties": {"destination": "b2", "transition": "slideLeft", "duration": 0.4, "easing": "ease-in-out", "preserveScrollPosition": true}}}}],
        "back": [{"data": {"triggerEvent": "tap", "action": "previous-artboard", "properties": {}}},
            {"data": {"triggerEvent": "tap", "action": "artboard-transition",
                "properties": {"destination": "a1", "transition": "auto-animate", "duration": 0.6, "easing": "snap"}}}],
        "b2": [{"data": {"interaction": {"triggerEvent": "time", "action": "auto-animate", "properties": {"destination": "a1", "delay": 1.5}}}}]
    }});
    let (doc, warnings) = import(&linked(interactions), "Proto").unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let detail = named(&doc, "Detail").id;
    let go = &named(&doc, "Go").interactions;
    assert_eq!(go.len(), 1, "{go:?}");
    assert_eq!(go[0].trigger, Trigger::OnClick);
    assert!(matches!(go[0].actions[..], [Action::Navigate { dest, preserve_scroll: true }] if dest == detail), "{go:?}");
    assert_eq!(go[0].transition, Transition::SlideIn { direction: Direction::Left });
    assert_eq!((go[0].duration_ms, go[0].easing), (400, Easing::EaseInOut));
    let back = &named(&doc, "Back").interactions;
    assert!(matches!(back[0].actions[..], [Action::Back]), "{back:?}");
    // A transition spelled `auto-animate` keeps its duration and easing.
    assert_eq!((back[1].transition, back[1].duration_ms, back[1].easing), (Transition::SmartAnimate, 600, Easing::Quick), "{back:?}");
    // The archive keeps a time link's delay in seconds.
    let timed = &named(&doc, "Detail").interactions;
    assert_eq!(timed[0].trigger, Trigger::AfterDelay { ms: 1500 }, "{timed:?}");
    assert_eq!(timed[0].transition, Transition::SmartAnimate);
    let flows = flows(&doc);
    assert_eq!(flows.len(), 1);
    assert_eq!(flows[0].start, detail, "the home artboard starts the flow");
}

#[test]
fn plugin_style_links_and_the_first_artboard_as_default_home() {
    use figcraft_doc::proto::{Direction, Transition, Trigger};
    let interactions = json!({"interactions": {
        "go": [{"trigger": {"type": "tap"},
            "action": {"type": "goToArtboard", "destination": "b2", "transition": {"type": "push", "fromSide": "B", "duration": 0.2, "easing": "linear"}}}],
        "b2": [{"trigger": {"type": "time", "delay": 2000}, "action": {"type": "autoAnimate", "destination": "a1"}}]
    }});
    let (doc, warnings) = import(&linked(interactions), "Proto").unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let go = &named(&doc, "Go").interactions;
    assert_eq!(go[0].transition, Transition::Push { direction: Direction::Top }, "{go:?}");
    assert_eq!(go[0].duration_ms, 200);
    // A time link on an artboard goes back after its delay.
    let timed = &named(&doc, "Detail").interactions;
    assert_eq!(timed[0].trigger, Trigger::AfterDelay { ms: 2000 }, "{timed:?}");
    assert_eq!(timed[0].transition, Transition::SmartAnimate);
    assert_eq!(flows(&doc)[0].start, named(&doc, "Home").id, "without a home artboard named, the first one is home");
}

#[test]
fn links_without_an_equivalent_are_reported_not_fatal() {
    let link = |trigger: &str, action: &str, dest: &str| json!({"data": {"interaction": {"triggerEvent": trigger, "action": action, "properties": {"destination": dest, "transition": "warp"}}}});
    let interactions = json!({"interactions": {
        "go": [link("voice", "transition", "b2"), link("tap", "speak", "b2"), link("tap", "overlay", "b2"),
               link("tap", "transition", "nowhere"), link("tap", "transition", "b2"), {"enabled": false}, 7, null],
        "back": "junk"
    }});
    let (doc, warnings) = import(&linked(interactions), "Proto").unwrap();
    for w in ["voice triggers", "speak actions", "overlay actions", "aren't in the file", "play instantly", "without a trigger", "aren't a list"] {
        assert!(warnings.iter().any(|x| x.contains(w)), "{w}: {warnings:?}");
    }
    let go = &named(&doc, "Go").interactions;
    assert_eq!(go.len(), 1, "only the link with an equivalent stays: {go:?}");
    assert_eq!(go[0].transition, figcraft_doc::proto::Transition::Instant);
    assert!(named(&doc, "Back").interactions.is_empty());
}

#[test]
fn links_on_layers_that_were_not_imported_are_reported() {
    let interactions = json!({"interactions": {
        "go": [{"data": {"triggerEvent": "tap", "action": "goBack"}}],
        "ghost": [{"data": {"triggerEvent": "voice", "action": "speak"}}],
        "empty": []
    }});
    let (doc, warnings) = import(&linked(interactions), "Proto").unwrap();
    assert!(warnings.iter().any(|w| w.contains("on 1 layer(s) that weren't imported")), "{warnings:?}");
    assert_eq!(named(&doc, "Go").interactions.len(), 1);
}

#[test]
fn a_links_file_of_the_wrong_shape_is_a_note() {
    for bad in [json!({"interactions": [1, 2]}), json!([1]), json!("links"), json!(null)] {
        let (doc, warnings) = import(&linked(bad.clone()), "Proto").unwrap();
        assert!(warnings.iter().any(|w| w.contains("file is damaged")), "{bad}: {warnings:?}");
        named(&doc, "Go");
    }
    let (_, warnings) = import(&linked(json!({"version": "1.0.0"})), "Proto").unwrap();
    assert!(warnings.is_empty(), "a links file without links is fine: {warnings:?}");
}

#[test]
fn a_damaged_links_file_is_a_note() {
    let manifest = json!({"children": [{"path": "artwork", "children": [
        {"path": "artboard-a1", "name": "Home", "uxdesign#bounds": {"x": 0, "y": 0, "width": 4, "height": 3}}]}]});
    let board = json!({"children": [{"type": "artboard", "artboard": {"children": []}}]});
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, body) in [
        ("mimetype", "application/vnd.adobe.sparkler.project+dcxucf".to_string()),
        ("manifest", manifest.to_string()),
        ("artwork/artboard-a1/graphics/graphicContent.agc", board.to_string()),
        ("interactions/interactions.json", "{not json".to_string()),
    ] {
        z.start_file(name, SimpleFileOptions::default()).unwrap();
        z.write_all(body.as_bytes()).unwrap();
    }
    let (doc, warnings) = import(&z.finish().unwrap().into_inner(), "x").unwrap();
    assert!(warnings.iter().any(|w| w.contains("prototype links")), "{warnings:?}");
    assert!(flows(&doc).is_empty(), "no links and no home named: no flow");
    named(&doc, "Home");
}

#[test]
fn a_links_file_over_the_budget_is_a_note() {
    let (doc, warnings) = import(&linked(json!({"pad": vec![0; super::MAX_JSON_VALUES]})), "Proto").unwrap();
    assert!(warnings.iter().any(|w| w.contains("prototype links") && w.contains("value budget")), "{warnings:?}");
    assert!(warnings.iter().any(|w| w == super::OVER_BUDGET_NOTE), "{warnings:?}");
    named(&doc, "Go");
}

/// An asset panel (`documentLibrary`) holding `elements`, as the resources' `meta`.
fn library(elements: Value) -> Value {
    json!({"meta": {"ux": {"colorSwatches": [], "documentLibrary": {"version": 1, "elements": elements}}}})
}

fn style<'d>(doc: &'d Document, id: &str) -> &'d figcraft_doc::Style {
    doc.styles.iter().find(|s| s.id == id).unwrap_or_else(|| panic!("no style {id}"))
}

/// Bold `family` text at `size` with text attributes `attrs` and styled ranges `ranges`.
fn text_layer(name: &str, family: &str, size: f64, attrs: Value, ranges: Value) -> Value {
    json!({"type": "text", "name": name, "transform": at(10.0, 10.0), "meta": {"ux": {"rangedStyles": ranges}},
        "style": {"fill": solid(0, 0, 0), "font": {"family": family, "style": "Bold", "postscriptName": "Sans-Bold", "size": size},
                  "textAttributes": attrs},
        "text": {"frame": {"type": "area", "width": 200, "height": 40}, "paragraphs": [], "rawText": "Heading"}})
}

#[test]
fn asset_colours_and_character_styles_become_styles() {
    use figcraft_doc::StyleKind;
    use figcraft_doc::color::PaintKind;
    let elements = json!([
        {"id": "c1", "name": "Brand blue", "type": "application/vnd.adobe.element.color+dcx",
         "content": {"data": {"mode": "RGB", "value": {"r": 0, "g": 102, "b": 255}, "type": "process"}}},
        {"id": "c2", "type": "application/vnd.adobe.element.color+dcx",
         "content": {"data": {"mode": "RGB", "value": {"r": 255, "g": 0, "b": 16}, "alpha": 0.5}}},
        {"id": "t1", "name": "Heading", "type": "application/vnd.adobe.element.characterstyle+dcx",
         "content": {"data": {"characterStyle": {"fontFamily": "Sans", "fontStyle": "Bold", "postscriptName": "Sans-Bold",
             "fontSize": 24, "charSpacing": 20, "lineSpacing": 32}}}},
        {"id": "t2", "type": "application/vnd.adobe.element.characterstyle+dcx",
         "content": {"data": {"characterStyle": {"fontFamily": "Sans", "fontStyle": "Regular", "fontSize": 14}}}},
        {"id": "g1", "type": "application/vnd.adobe.element.gradient+dcx", "content": {"data": {}}}
    ]);
    let attrs = json!({"letterSpacing": 20, "lineHeight": 32});
    let layers = json!([
        text_layer(
            "Linked",
            "Sans",
            24.0,
            attrs.clone(),
            json!([{"length": 7, "fontFamily": "Sans", "fontStyle": "Bold", "fontSize": 24,
            "charSpacing": 20, "fill": {"value": 4278190335_u64}}])
        ),
        text_layer("Bigger", "Sans", 30.0, attrs.clone(), json!([])),
        text_layer("Mixed", "Sans", 24.0, attrs, json!([{"length": 3, "fontSize": 24}, {"length": 4, "fontSize": 12}])),
        text_layer("Loose", "Sans", 24.0, json!({"letterSpacing": 0}), json!([]))
    ]);
    let (doc, warnings) = import(&one_board(0.0, 0.0, layers, library(elements)), "Assets").unwrap();
    assert!(warnings.iter().any(|w| w.contains("gradient assets")), "{warnings:?}");
    let names: Vec<&str> = doc.styles.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["Brand blue", "#FF0010", "Heading", "Sans Regular 14"], "the panel's order, unnamed ones named by value");
    let StyleKind::Paint { paints } = &style(&doc, "xd-color-0").kind else { panic!("not a colour style") };
    let PaintKind::Solid { color: c } = &paints[0].kind else { panic!("not solid: {paints:?}") };
    assert!(c.r.abs() < 1e-6 && (c.g - 0.4).abs() < 1e-6 && (c.b - 1.0).abs() < 1e-6, "{c:?}");
    let StyleKind::Text { style: heading, .. } = &style(&doc, "xd-text-2").kind else { panic!("not a text style") };
    assert_eq!((heading.font_family.as_str(), heading.font_style.as_str(), heading.font_size), ("Sans", "Bold", 24.0));
    assert!((heading.letter_spacing.resolve(24.0) - 0.48).abs() < 1e-6, "character spacing is a share of the size");
    assert_eq!(heading.line_height, figcraft_doc::LineHeight::Pixels(32.0), "line spacing in pixels");
    // Text with the style's typography uses it; other sizes, mixed ranges and other spacing don't.
    assert_eq!(named(&doc, "Linked").styles.text.as_deref(), Some("xd-text-2"));
    for other in ["Bigger", "Mixed", "Loose"] {
        assert_eq!(named(&doc, other).styles.text, None, "{other}");
    }
}

#[test]
fn legacy_swatches_and_odd_assets() {
    let resources = json!({"meta": {"ux": {"colorSwatches": [
        {"mode": "RGB", "value": {"r": 0, "g": 0, "b": 0}},
        {"color": {"mode": "RGB", "value": {"r": 255, "g": 255, "b": 255}}},
        {"value": 7}
    ]}}});
    let (doc, warnings) = import(&one_board(0.0, 0.0, json!([]), resources), "x").unwrap();
    let names: Vec<&str> = doc.styles.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["#000000", "#FFFFFF"]);
    assert!(warnings.iter().any(|w| w.contains("readable value")), "{warnings:?}");
    // Wrong types and missing or out-of-range values never fail the import.
    let elements = json!([
        null, 3, {"type": 5},
        {"type": "application/vnd.adobe.element.characterstyle+dcx", "content": {"data": {"fontFamily": "Sans", "fontSize": -1}}},
        {"type": "application/vnd.adobe.element.characterstyle+dcx", "content": {"data": {"fontFamily": "Sans", "fontSize": 1e300, "charSpacing": 1e300}}},
        {"type": "application/vnd.adobe.element.color+dcx", "name": 4, "content": "red"},
        // Colours without all three channels, or in another mode, don't turn into black.
        {"type": "application/vnd.adobe.element.color+dcx", "content": {"data": {"mode": "RGB", "value": {}}}},
        {"type": "application/vnd.adobe.element.color+dcx", "content": {"data": {"mode": "RGB", "value": {"r": "x", "g": 0, "b": 0}}}},
        {"type": "application/vnd.adobe.element.color+dcx", "content": {"data": {"mode": "CMYK", "value": {"r": 0, "g": 0, "b": 0}}}}
    ]);
    let (doc, warnings) = import(&one_board(0.0, 0.0, json!([]), library(elements)), "x").unwrap();
    assert_eq!(doc.styles.len(), 1, "{:?}", doc.styles);
    assert!(warnings.iter().any(|w| w.contains("readable value")), "{warnings:?}");
}

#[test]
fn styles_sharing_typography_leave_text_unlinked() {
    let heading = |name: &str| {
        json!({"name": name, "type": "application/vnd.adobe.element.characterstyle+dcx",
            "content": {"data": {"characterStyle": {"fontFamily": "Sans", "fontStyle": "Bold", "fontSize": 24}}}})
    };
    let layers = json!([text_layer("Title", "Sans", 24.0, json!({}), json!([]))]);
    let (doc, _) = import(&one_board(0.0, 0.0, layers, library(json!([heading("Heading"), heading("Title copy")]))), "x").unwrap();
    assert_eq!(doc.styles.len(), 2, "both styles come in");
    assert_eq!(named(&doc, "Title").styles.text, None, "which of the two the text uses can't be told");
}

#[test]
fn assets_past_the_limit_are_reported() {
    let swatch = json!({"mode": "RGB", "value": {"r": 1, "g": 2, "b": 3}});
    let resources = json!({"meta": {"ux": {"colorSwatches": vec![swatch; super::MAX_ASSETS + 1]}}});
    let (doc, warnings) = import(&one_board(0.0, 0.0, json!([]), resources), "x").unwrap();
    assert_eq!(doc.styles.len(), super::MAX_ASSETS);
    assert!(warnings.iter().any(|w| w.contains("more than")), "{warnings:?}");
}

#[test]
fn a_skipped_twin_past_the_limit_still_leaves_text_unlinked() {
    let heading = |name: &str, size: f64| {
        json!({"name": name, "type": "application/vnd.adobe.element.characterstyle+dcx",
            "content": {"data": {"characterStyle": {"fontFamily": "Sans", "fontStyle": "Bold", "fontSize": size}}}})
    };
    let colour = json!({"type": "application/vnd.adobe.element.color+dcx", "content": {"data": {"mode": "RGB", "value": {"r": 1, "g": 2, "b": 3}}}});
    // Two styles within the limit (one used by "Body"), colours up to it, then a twin of "Heading".
    let mut elements = vec![heading("Heading", 24.0), heading("Body", 14.0)];
    elements.extend(std::iter::repeat_n(colour, super::MAX_ASSETS - 2));
    elements.push(heading("Heading copy", 24.0));
    let layers = json!([text_layer("Title", "Sans", 24.0, json!({}), json!([])), text_layer("Text", "Sans", 14.0, json!({}), json!([]))]);
    let (doc, warnings) = import(&one_board(0.0, 0.0, layers, library(Value::Array(elements))), "x").unwrap();
    assert_eq!(doc.styles.len(), super::MAX_ASSETS);
    assert!(warnings.iter().any(|w| w.contains("more than")), "{warnings:?}");
    assert_eq!(named(&doc, "Title").styles.text, None, "the skipped twin makes the match ambiguous");
    assert_eq!(named(&doc, "Text").styles.text.as_deref(), Some("xd-text-1"), "unique matches still link");
}

/// Regular 16 px text with `frame`, `raw` text and styled ranges `ranges`, its first baseline 13 px down.
fn plain_text(name: &str, frame: Value, raw: &str, ranges: Value) -> Value {
    json!({"type": "text", "name": name, "transform": at(20.0, 30.0), "meta": {"ux": {"rangedStyles": ranges}},
        "style": {"fill": solid(0, 0, 0), "font": {"family": "Sans", "style": "Regular", "size": 16}},
        "text": {"frame": frame, "paragraphs": [{"lines": [[{"x": 0, "y": 13, "from": 0, "to": 1}]]}], "rawText": raw}})
}

fn text_of<'d>(doc: &'d Document, name: &str) -> &'d figcraft_doc::TextData {
    let NodeKind::Text(t) = &named(doc, name).kind else { panic!("not text") };
    t
}

#[test]
fn auto_height_text_keeps_its_width() {
    let layers = json!([plain_text("Body", json!({"type": "autoHeight", "width": 120}), "A paragraph that wraps", json!([]))]);
    let (doc, _) = import(&one_board(0.0, 0.0, layers, json!({})), "x").unwrap();
    assert_eq!(text_of(&doc, "Body").auto_resize, figcraft_doc::TextAutoResize::Height);
    assert_eq!(named(&doc, "Body").width, 120.0);
}

#[test]
fn line_breaks_and_raised_text_keep_their_ranges() {
    use figcraft_doc::TextPosition::{None, Subscript, Superscript};
    let range = |length: u32, script: &str| json!({"length": length, "fontFamily": "Sans", "fontSize": 16, "textScript": script});
    let ranges = json!([range(6, "none"), range(1, "superscript"), range(1, "none"), range(1, "subscript")]);
    let layers = json!([plain_text("Note", json!({"type": "area", "width": 200, "height": 60}), "One\rTw1H2", ranges)]);
    let (doc, _) = import(&one_board(0.0, 0.0, layers, json!({})), "x").unwrap();
    let t = text_of(&doc, "Note");
    assert_eq!(t.characters, "One\nTw1H2");
    let positions: Vec<_> = (0..t.char_count()).map(|i| t.style_at(i).position).collect();
    assert_eq!(positions, [None, None, None, None, None, None, Superscript, None, Subscript]);
}

#[test]
fn cropped_images_keep_their_zoom_and_offset() {
    let photo = |name: &str, scale: f64, offset: f64, flip: bool| {
        json!({"type": "shape", "name": name, "transform": at(0.0, 0.0),
            "style": {"fill": {"type": "pattern", "pattern": {"width": 100, "height": 100, "meta": {"ux": {
                "scaleBehavior": "cover", "uid": "abc123", "scale": scale, "offsetX": offset, "offsetY": 0, "flipX": flip}}}}},
            "shape": {"type": "rect", "x": 0, "y": 0, "width": 200, "height": 100}})
    };
    let layers = json!([
        photo("Zoomed", 2.0, 0.25, false),
        photo("Whole", 1.0, 0.0, false),
        photo("Flipped", 2.0, 0.25, true),
        photo("Flipped whole", 1.0, 0.0, true)
    ]);
    let (doc, _) = import(&one_board(0.0, 0.0, layers, json!({})), "x").unwrap();
    let image = |name: &str| {
        let figcraft_doc::color::PaintKind::Image(i) = &named(&doc, name).fills[0].kind else { panic!("not an image") };
        i.clone()
    };
    // Covering 200 × 100 makes the square image 200 px wide, 400 zoomed. Centred it starts at -100;
    // the offset moves it a quarter of the 200 px, not of the zoomed 400: the box shows it from 50 to 250.
    let [a, b, c, d, e, f] = image("Zoomed").crop.expect("a crop");
    assert_eq!((e * 400.0, (a + e) * 400.0), (50.0, 250.0));
    // Down, it is centred: 150 to 250 of 400.
    assert_eq!((f * 400.0, (d + f) * 400.0), (150.0, 250.0));
    assert_eq!((b, c), (0.0, 0.0));
    assert_eq!(image("Whole").scale_mode, figcraft_doc::color::ImageScaleMode::Fill, "an image that isn't cropped still fills any box");
    // Flipped, the image is mirrored where it stands: the box shows it from 350 back to 150.
    let [a, _, _, d2, e, f2] = image("Flipped").crop.expect("a crop");
    assert_eq!((e * 400.0, (a + e) * 400.0), (350.0, 150.0));
    assert_eq!((d2, f2), (d, f), "nothing changes down");
    let [a, _, _, _, e, _] = image("Flipped whole").crop.expect("a crop");
    assert_eq!((e, a + e), (1.0, 0.0));
}

#[test]
fn gradients_kept_in_the_layer_come_across() {
    let stops = json!([{"offset": 0, "color": {"mode": "RGB", "value": {"r": 255, "g": 0, "b": 0}}},
        {"offset": 1, "color": {"mode": "RGB", "value": {"r": 255, "g": 0, "b": 0}, "alpha": 0}}]);
    let layers = json!([{"type": "shape", "name": "Fade", "transform": at(0.0, 0.0),
        "style": {"fill": {"type": "gradient", "gradient": {"x1": 0, "y1": 0, "x2": 1, "y2": 0,
            "meta": {"ux": {"gradientResources": {"type": "linear", "stops": stops}}}}}},
        "shape": {"type": "rect", "x": 0, "y": 0, "width": 200, "height": 40}}]);
    let (doc, warnings) = import(&one_board(0.0, 0.0, layers, json!({})), "x").unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let figcraft_doc::color::PaintKind::Gradient(g) = &named(&doc, "Fade").fills[0].kind else { panic!("not a gradient") };
    assert!(g.stops[0].color.a > g.stops[1].color.a, "{:?}", g.stops);
}

#[test]
fn filled_open_paths_are_closed() {
    let path = |name: &str, style: Value| {
        // Two open outlines, the first ending just off its start.
        json!({"type": "shape", "name": name, "transform": at(0.0, 0.0), "style": style,
            "shape": {"type": "path", "path": "M 40 0 L 0 0 L 0 40 L 40.01 0 M 60 0 L 80 0 L 80 20"}})
    };
    let line = json!({"type": "solid", "color": {"mode": "RGB", "value": {"r": 0, "g": 0, "b": 0}}, "width": 2});
    let loops = |layer: Value| {
        let (doc, warnings) = import(&one_board(0.0, 0.0, json!([layer]), json!({})), "x").unwrap();
        let NodeKind::Vector { network } = &named(&doc, "P").kind else { panic!("not a vector") };
        (network.regions.iter().map(|r| r.loops.len()).sum::<usize>(), warnings.iter().any(|w| w.contains("closing edge")))
    };
    assert_eq!(loops(path("P", json!({"fill": solid(0, 0, 0)}))), (2, false), "both outlines fill");
    assert_eq!(loops(path("P", json!({"stroke": line}))), (0, false), "a path without a fill stays open");
    assert_eq!(loops(path("P", json!({"fill": solid(0, 0, 0), "stroke": line}))), (2, true), "the extra stroke is reported");
}

#[test]
fn only_the_closing_paragraph_break_is_dropped() {
    let layer = |raw: &str| json!([plain_text("Note", json!({"type": "area", "width": 200, "height": 60}), raw, json!([]))]);
    for raw in ["One\r", "One\r\n"] {
        let (doc, _) = import(&one_board(0.0, 0.0, layer(raw), json!({})), "x").unwrap();
        assert_eq!(text_of(&doc, "Note").characters, "One\n", "{raw:?}");
    }
}

#[test]
fn a_skipped_fill_leaves_its_path_open() {
    let layer = json!([{"type": "shape", "name": "P", "transform": at(0.0, 0.0),
        "style": {"fill": {"type": "gradient", "gradient": {"meta": {"ux": {"gradientResources": {"type": "radial", "stops": []}}}}},
                  "stroke": {"type": "solid", "color": {"mode": "RGB", "value": {"r": 0, "g": 0, "b": 0}}, "width": 2}},
        "shape": {"type": "path", "path": "M 0 0 L 40 0 L 40 40"}}]);
    let (doc, warnings) = import(&one_board(0.0, 0.0, layer, json!({})), "x").unwrap();
    let NodeKind::Vector { network } = &named(&doc, "P").kind else { panic!("not a vector") };
    assert_eq!(network.segments.len(), 2, "no closing edge");
    assert!(warnings.iter().any(|w| w.contains("gradients other than linear")), "{warnings:?}");
    assert!(!warnings.iter().any(|w| w.contains("closing edge")), "{warnings:?}");
}

#[test]
fn a_member_with_too_many_json_values_is_refused() {
    let dense = format!("[{}0]", "0,".repeat(super::MAX_JSON_VALUES));
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    z.start_file("mimetype", SimpleFileOptions::default()).unwrap();
    z.write_all(b"application/vnd.adobe.sparkler.project+dcxucf").unwrap();
    z.start_file("manifest", SimpleFileOptions::default()).unwrap();
    z.write_all(dense.as_bytes()).unwrap();
    let bytes = z.finish().unwrap().into_inner();
    let err = import(&bytes, "dense.xd").unwrap_err().to_string();
    assert!(err.contains("value budget"), "{err}");
}

/// An archive whose manifest, shared resources and `artboard-a1` each carry that many extra JSON
/// values: every member fits the budget alone, together they can pass it.
fn padded_archive(manifest_pad: usize, resources_pad: usize, board_pad: usize) -> Vec<u8> {
    let pad = |n: usize| format!(r#""pad": [{}0]"#, "0,".repeat(n));
    let bounds = r#"{"x": 0, "y": 0, "width": 400, "height": 300}"#;
    let board_entry = format!(r#"{{"path": "artboard-a1", "name": "Home", "uxdesign#bounds": {bounds}}}"#);
    let artwork = format!(r#"{{"path": "artwork", "children": [{{"path": "pasteboard"}}, {board_entry}]}}"#);
    let manifest = format!(r#"{{"children": [{artwork}], {}}}"#, pad(manifest_pad));
    let resources = format!(r#"{{"resources": {{}}, {}}}"#, pad(resources_pad));
    let board = format!(r#"{{"children": [{{"type": "artboard", "artboard": {{"children": []}}}}], {}}}"#, pad(board_pad));
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    z.start_file("mimetype", SimpleFileOptions::default()).unwrap();
    z.write_all(b"application/vnd.adobe.sparkler.project+dcxucf").unwrap();
    for (name, body) in [
        ("manifest", manifest),
        ("resources/graphics/graphicContent.agc", resources),
        ("artwork/pasteboard/graphics/graphicContent.agc", r#"{"children": []}"#.to_string()),
        ("artwork/artboard-a1/graphics/graphicContent.agc", board),
    ] {
        z.start_file(name, SimpleFileOptions::default()).unwrap();
        z.write_all(body.as_bytes()).unwrap();
    }
    z.finish().unwrap().into_inner()
}

#[test]
fn shared_resources_over_the_budget_are_skipped_with_a_note() {
    let part = super::MAX_JSON_VALUES * 3 / 8;
    let (doc, warnings) = import(&padded_archive(part * 2, part, 0), "design.xd").unwrap();
    assert!(warnings.iter().any(|w| w.contains("shared colors")), "{warnings:?}");
    assert!(warnings.iter().any(|w| w == super::OVER_BUDGET_NOTE), "{warnings:?}");
    assert!(doc.nodes().any(|n| n.name == "Home"), "the artboards still open");
}

#[test]
fn json_members_draw_on_one_budget() {
    let part = super::MAX_JSON_VALUES * 3 / 8;
    let (doc, warnings) = import(&padded_archive(part, part, part), "design.xd").unwrap();
    assert!(!warnings.iter().any(|w| w.contains("shared colors")), "{warnings:?}");
    assert!(warnings.iter().any(|w| w.contains("damaged were skipped")), "the artboard past the shared budget is skipped: {warnings:?}");
    assert!(!doc.nodes().any(|n| n.name == "Home"));
    assert!(warnings.iter().any(|w| w == super::OVER_BUDGET_NOTE), "{warnings:?}");
    let (_, warnings) = import(&padded_archive(part, part, 0), "design.xd").unwrap();
    assert!(!warnings.iter().any(|w| w == super::OVER_BUDGET_NOTE), "{warnings:?}");
}
