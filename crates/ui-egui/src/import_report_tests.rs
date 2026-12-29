use figcraft_engine::Session;
use serde_json::json;

use crate::import_report::{MAX_NOTE_CHARS, MAX_NOTES, Report, note_text};
use crate::{FigApp, NoServices};

#[test]
fn import_results_with_warnings_become_reports_with_counts() {
    let result =
        json!({"warnings": ["layers without a type were skipped"], "summary": {"name": "Synthetic design", "pages": 2, "layers": 12, "images": 3}});
    let report = Report::from_result("file.import", &json!({}), &result).unwrap();
    assert_eq!(report.name, "Synthetic design");
    assert_eq!((report.pages, report.layers, report.images), (Some(2), Some(12), Some(3)));
    assert_eq!(report.notes, ["layers without a type were skipped"]);
    assert_eq!(report.note_count, 1);
}

#[test]
fn only_import_commands_with_warnings_create_reports() {
    // A warning-free `.fig` or REST open still has a summary to show.
    let report = Report::from_result("file.open", &json!({}), &json!({"warnings": [], "summary": {"name": "Local", "pages": 1}})).unwrap();
    assert!(!report.appended && report.notes.is_empty());
    // A native file's repairs have their own message; an SVG without notes has no `warnings`.
    assert!(Report::from_result("file.open", &json!({}), &json!({"repairs": ["Repaired parent"]})).is_none());
    assert!(Report::from_result("file.open", &json!({}), &json!({"index": 0})).is_none());
    assert!(Report::from_result("file.export", &json!({}), &json!({"warnings": ["Export warning"]})).is_none());
    assert!(Report::from_result("shape.rectangle", &json!({}), &json!({})).is_none());
    // File ▸ Open recent opens by path and reports like File ▸ Open.
    let recent = json!({"warnings": ["layers without a type were skipped"], "summary": {"name": "Recent", "pages": 1}});
    assert!(Report::from_result("file.openRecent", &json!({"path": "Recent.json"}), &recent).is_some());
    assert!(Report::from_result("file.openRecent", &json!({"path": "Clean.svg"}), &json!({"warnings": []})).is_none());
}

#[test]
fn svg_placements_are_not_reported_as_appended_pages() {
    assert!(Report::from_result("file.import", &json!({}), &json!({"id": 7})).is_none());
    let report = Report::from_result("file.import", &json!({}), &json!({"id": 7, "warnings": ["Filter skipped"]})).unwrap();
    assert!(!report.appended);
    assert!(Report::from_result("file.import", &json!({}), &json!({"pages": [1], "summary": {"pages": 1}, "warnings": []})).unwrap().appended);
}

#[test]
fn report_retention_is_bounded_and_truncates_only_at_character_boundaries() {
    let long_note = "🦎".repeat(MAX_NOTE_CHARS + 20);
    let notes: Vec<_> = std::iter::repeat_n(long_note, MAX_NOTES + 37).collect();
    let report = Report::from_result("file.open", &json!({}), &json!({"warnings": notes})).unwrap();
    assert_eq!(report.note_count, MAX_NOTES + 37);
    assert_eq!(report.notes.len(), MAX_NOTES);
    assert!(report.notes.iter().all(|note| note.chars().count() == MAX_NOTE_CHARS + 1 && note.ends_with('…')));
}

#[test]
fn an_export_with_only_advice_still_gets_a_report_that_counts_nothing_as_left_out() {
    let advice = "text in a font the file doesn't carry falls back to another font in Figma";
    let result = json!({"warnings": [], "notes": [advice]});
    let report = Report::from_export("Synthetic.fig", &result).expect("advice alone is worth a report");
    assert_eq!(report.notes.len(), 1);
    assert_eq!(report.note_count, 0, "nothing was left out");
    assert_eq!(report.inspect()["warningCount"], 0);
    // The inspected state keeps advice apart from what was left out.
    let inspected = report.inspect();
    assert_eq!((inspected["warnings"].as_array().map(Vec::len), inspected["advice"].as_array().map(Vec::len)), (Some(0), Some(1)));
    assert!(report.exported);
    // Neither warnings nor advice: no report.
    assert!(Report::from_export("Synthetic.fig", &json!({"warnings": [], "notes": []})).is_none());
    assert!(Report::from_export("Synthetic.fig", &json!({})).is_none());
}

#[test]
fn advice_alone_does_not_replace_a_report_that_says_what_was_left_out() {
    let mut app = FigApp::new(Session::new(), Box::new(NoServices));
    let left_out = json!({"warnings": ["blend modes were dropped"]});
    crate::import_report::capture_export(&mut app, "First.fig", &left_out);
    let advice = json!({"warnings": [], "notes": ["text falls back to another font"]});
    crate::import_report::capture_export(&mut app, "Second.fig", &advice);
    let kept = app.ui.import_report.as_ref().expect("a report");
    assert_eq!((kept.name.as_str(), kept.note_count), ("First.fig", 1));
    // The advice isn't lost: it waits for the report to close.
    assert_eq!(app.ui.queued_reports.len(), 1);
    // With nothing open and nothing waiting the advice shows at once.
    app.ui.import_report = None;
    app.ui.queued_reports.clear();
    crate::import_report::capture_export(&mut app, "Second.fig", &advice);
    assert_eq!(app.ui.import_report.as_ref().map(|r| r.name.as_str()), Some("Second.fig"));
    // What an export left out replaces the report, as before.
    crate::import_report::capture_export(&mut app, "Third.fig", &left_out);
    assert_eq!(app.ui.import_report.as_ref().map(|r| r.name.as_str()), Some("Third.fig"));
}

#[test]
fn advice_that_came_while_a_report_was_open_shows_after_it_is_closed() {
    let mut u = crate::layers_drag_tests::Ui::new(Session::new());
    // An opened file's report is on screen when an export has only advice.
    let mut open = Report::from_result("file.open", &json!({}), &json!({"warnings": ["One note"], "summary": {"name": "Opened"}})).unwrap();
    open.uid = u.app.session.ds().unwrap().uid;
    u.app.ui.import_report = Some(open);
    let advice = json!({"warnings": [], "notes": ["text falls back to another font"]});
    crate::import_report::capture_export(&mut u.app, "Exported.fig", &advice);
    assert_eq!(u.app.ui.import_report.as_ref().map(|r| r.name.as_str()), Some("Opened"), "the open report stays");
    u.frame(vec![]);
    assert_eq!(u.app.ui.import_report.as_ref().map(|r| r.name.as_str()), Some("Opened"), "and stays while it is open");
    // Closing it brings the advice up.
    u.app.ui.import_report = None;
    u.frame(vec![]);
    let shown = u.app.ui.import_report.as_ref().expect("the waiting advice");
    assert_eq!((shown.name.as_str(), shown.exported, shown.note_count, shown.advice), ("Exported.fig", true, 0, 1));
    // Advice that comes with another piece of advice open waits as well.
    crate::import_report::capture_export(&mut u.app, "Second.fig", &advice);
    assert_eq!(u.app.ui.import_report.as_ref().map(|r| r.name.as_str()), Some("Exported.fig"));
    u.app.ui.import_report = None;
    u.frame(vec![]);
    assert_eq!(u.app.ui.import_report.as_ref().map(|r| r.name.as_str()), Some("Second.fig"));
}

#[test]
fn an_exports_advice_is_listed_after_what_it_left_out_without_being_counted() {
    let result = json!({"warnings": ["blend modes were dropped", "a link was dropped"], "notes": ["text falls back to another font"]});
    let report = Report::from_export("Synthetic.fig", &result).unwrap();
    assert_eq!((report.notes.len(), report.note_count, report.advice), (3, 2, 1));
    assert_eq!(report.notes[2], "text falls back to another font");
    // The bounded list: advice never pushes it past the limit, and omissions count warnings only.
    let many: Vec<_> = (0..MAX_NOTES + 5).map(|i| format!("warning {i}")).collect();
    let report = Report::from_export("Synthetic.fig", &json!({"warnings": many, "notes": ["advice"]})).unwrap();
    assert_eq!((report.notes.len(), report.note_count, report.advice), (MAX_NOTES, MAX_NOTES + 5, 0));
}

#[test]
fn note_text_keeps_the_repeat_suffix_and_unknown_notes() {
    let base = "instances of components that aren't in the file were imported as frames";
    let repeated = note_text(&format!("{base} (×122)"));
    assert_eq!(repeated, "Instances of components that aren't in the file were imported as frames (×122)");
    assert_eq!(note_text("some unknown note"), "some unknown note");
    assert_eq!(note_text("weird (×x)"), "weird (×x)");
    assert_eq!(note_text("weird (×12) tail"), "weird (×12) tail");
}

#[test]
fn vector_style_notes_are_known_import_notes() {
    for note in [
        "some vector points refer to point settings missing from the file; they use the layer's joins and plain corners",
        "vector points with unknown stroke joins use the layer join",
        "point stroke joins were preserved; dashed or variable-width strokes render with the layer join",
    ] {
        let shown = note_text(note);
        assert!(shown.chars().next().is_some_and(char::is_uppercase), "{shown}");
        assert_eq!(shown[shown.chars().next().unwrap().len_utf8()..], note[note.chars().next().unwrap().len_utf8()..]);
    }
}

#[test]
fn opening_a_rest_json_file_reports_what_was_skipped() {
    let path = std::env::temp_dir().join(format!("figcraft-import-report-{}.json", std::process::id()));
    let file = json!({"document": {"id": "0:0", "name": "Synthetic", "type": "DOCUMENT", "children": [
        {"id": "0:1", "name": "Page 1", "type": "CANVAS", "children": [
            {"id": "1:1", "name": "Card", "type": "FRAME", "size": {"x": 200, "y": 100}, "relativeTransform": [[1, 0, 10], [0, 1, 20]],
                "children": [{"id": "1:2", "name": "No type"}]}]}]}});
    std::fs::write(&path, file.to_string()).unwrap();
    let mut app = FigApp::new(Session::new(), Box::new(NoServices));
    // A programmatic open (control channel, MCP) never opens the window.
    assert!(app.run("file.open", json!({"path": path.to_string_lossy()})).is_some());
    assert!(app.ui.import_report.is_none());
    let opened = app.run_user("file.open", json!({"path": path.to_string_lossy()}));
    std::fs::remove_file(&path).unwrap();
    assert!(opened.is_some());
    let report = app.ui.import_report.as_ref().expect("a report for the REST import");
    assert!(!report.appended);
    assert_eq!(report.pages, Some(1));
    assert!(report.layers.is_some_and(|n| n >= 1));
    assert!(report.notes.iter().any(|n| n == "layers without a type were skipped"), "{:?}", report.notes);
    assert_eq!(app.inspect()["importReport"]["warningCount"], report.note_count);
}

#[test]
fn escape_closes_the_import_report_like_other_simple_dialogs() {
    let mut u = crate::layers_drag_tests::Ui::new(Session::new());
    let mut report = Report::from_result("file.open", &json!({}), &json!({"warnings": ["Synthetic note"], "summary": {"name": "Synthetic design"}}));
    report.as_mut().unwrap().uid = u.app.session.ds().unwrap().uid;
    u.app.ui.import_report = report;
    u.frame(vec![]);
    let escape =
        vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }];
    u.frame(escape);
    assert!(u.app.ui.import_report.is_none(), "Escape closes the report");
}

pub(crate) fn shown_texts(shapes: Vec<egui::epaint::ClippedShape>) -> Vec<String> {
    fn walk(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    shapes.iter().for_each(|c| walk(&c.shape, &mut out));
    out
}

#[test]
fn a_clean_svg_open_has_no_report_and_a_placed_svg_says_where_it_went() {
    let svg_open = Report::from_result("file.open", &json!({"path": "icons/Logo.SVG"}), &json!({"warnings": []}));
    assert!(svg_open.is_none(), "a clean SVG opened with file.open has nothing to report");
    let noted = Report::from_result("file.open", &json!({"path": "Logo.svg"}), &json!({"warnings": ["Filter skipped"]})).unwrap();
    assert_eq!(noted.name, "Logo.svg");

    let placed = Report::from_result("file.import", &json!({"path": "dir/Logo.svg"}), &json!({"id": 7, "warnings": ["Filter skipped"]})).unwrap();
    assert!(placed.placed && !placed.appended);
    assert_eq!(placed.name, "Logo.svg");
    let mut u = crate::layers_drag_tests::Ui::new(Session::new());
    let mut placed = placed;
    placed.uid = u.app.session.ds().unwrap().uid;
    u.app.ui.import_report = Some(placed);
    let texts = shown_texts({
        u.frame(vec![]);
        u.frame_output(vec![]).shapes
    });
    assert!(texts.iter().any(|t| t == "Placed on the current page"), "{texts:?}");
    assert!(!texts.iter().any(|t| t == "Opened as a new document"), "{texts:?}");
    assert!(texts.iter().any(|t| t == "Logo.svg"), "{texts:?}");
}

#[test]
fn the_report_goes_when_its_document_closes_and_counts_omitted_notes_in_the_singular() {
    let mut u = crate::layers_drag_tests::Ui::new(Session::new());
    let mut report = Report::from_result("file.open", &json!({}), &json!({"warnings": ["One note"], "summary": {"name": "Synthetic"}})).unwrap();
    report.uid = u.app.session.ds().unwrap().uid;
    report.note_count = 2;
    u.app.ui.import_report = Some(report);
    let texts = shown_texts({
        u.frame(vec![]);
        u.frame_output(vec![]).shapes
    });
    assert!(texts.iter().any(|t| t == "1 more note omitted from this report"), "{texts:?}");

    u.app.session.execute("file.new", &json!({"name": "Other"})).unwrap();
    u.frame(vec![]);
    assert!(u.app.ui.import_report.is_some(), "another tab was added; the report's document is still open");
    u.app.session.execute("file.close", &json!({"index": 0, "force": true})).unwrap();
    u.frame(vec![]);
    assert!(u.app.ui.import_report.is_none(), "the report left with its document");
}

#[test]
fn a_dropped_file_shows_its_report_once_it_opens() {
    let path = std::env::temp_dir().join(format!("figcraft-import-report-drop-{}.json", std::process::id()));
    let file = json!({"document": {"id": "0:0", "name": "Dropped", "type": "DOCUMENT", "children": [
        {"id": "0:1", "name": "Page 1", "type": "CANVAS", "children": [{"id": "1:1", "name": "No type"}]}]}});
    std::fs::write(&path, file.to_string()).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(Session::new());
    u.app.ui.pending_opens.push(crate::pending_open::PendingOpen {
        label: "Dropped.json".into(),
        params: json!({"path": path.to_string_lossy()}),
        command: "file.open",
        target: None,
        read: None,
        opened: None,
    });
    for _ in 0..6 {
        u.frame(vec![]);
    }
    std::fs::remove_file(&path).unwrap();
    let report = u.app.ui.import_report.as_ref().expect("the dropped file's report");
    assert_eq!(report.uid, u.app.session.ds().unwrap().uid);
}

#[test]
fn a_file_opened_from_base64_data_has_a_summary_too() {
    use base64::Engine as _;
    let file = json!({"document": {"id": "0:0", "name": "From data", "type": "DOCUMENT", "children": [
        {"id": "0:1", "name": "Page 1", "type": "CANVAS", "children": [{"id": "1:1", "name": "No type"}]}]}});
    let data = base64::engine::general_purpose::STANDARD.encode(file.to_string());
    let mut app = FigApp::new(Session::new(), Box::new(NoServices));
    let opened = app.run_user("file.open", json!({"data": data, "name": "Dropped.json"})).unwrap();
    assert_eq!(opened["summary"]["pages"], 1);
    let report = app.ui.import_report.as_ref().expect("a report for the REST import");
    assert_eq!(report.pages, Some(1));
    assert!(report.notes.iter().any(|n| n == "layers without a type were skipped"), "{:?}", report.notes);
    // Shown as a sentence, worked out once when the report opens.
    assert!(report.shown.iter().any(|n| n == "Layers without a type were skipped"), "{:?}", report.shown);
}

#[test]
fn a_paste_that_left_something_out_is_reported_like_an_import() {
    let note = "image fills whose image isn't in the file show a missing-image placeholder and keep its name";
    let result = json!({"ids": [], "warnings": [note], "missingImages": ["Hero"]});
    let report = Report::from_result("edit.pasteDesignLayers", &json!({"html": "<span></span>"}), &result).unwrap();
    assert_eq!(report.name, "Pasted design layers");
    assert!(report.placed && !report.appended, "placed on the current page");
    assert_eq!(report.notes.len(), 1);
    // A paste that left nothing out opens no report.
    assert!(Report::from_result("edit.pasteDesignLayers", &json!({}), &json!({"ids": [], "warnings": []})).is_none());
}

#[test]
fn a_partial_import_survives_cancelling_or_failing_the_higher_limits_retry() {
    let mut u = crate::layers_drag_tests::Ui::new(Session::new());
    let uid = u.app.session.ds().unwrap().uid;
    let node = u.app.run("node.create", json!({"type": "rectangle", "name": "Partial layer"})).unwrap();
    let node = figcraft_doc::NodeId(node["id"].as_u64().unwrap());
    let source = json!({"data": "not valid base64!", "name": "Partial.fig"});
    let partial = json!({"warnings": ["Layer limit reached"], "summary": {"name": "Partial"}});
    crate::import_report::capture(&mut u.app, "file.import", &source, &partial);
    let key = |key| {
        [true, false].map(|pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE }).to_vec()
    };
    let assert_partial_exists = |app: &FigApp| {
        assert_eq!(app.session.docs.len(), 1);
        let previous = app.session.ds().unwrap();
        assert_eq!(previous.uid, uid);
        assert_eq!(previous.doc.node(node).unwrap().name, "Partial layer");
        assert_eq!(app.ui.import_report.as_ref().unwrap().uid, uid);
    };

    assert!(crate::import_report::offer_retry(&mut u.app, "file.import", source.clone(), true));
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let output = u.frame_output(vec![]);
    let text = shown_texts(output.shapes);
    assert!(text.iter().any(|text| text == "Keep partial import"));
    let tree = output.platform_output.accesskit_update.unwrap();
    for label in ["Keep partial import", "Retry with higher limits"] {
        assert!(tree.nodes.iter().any(|(_, n)| n.role() == egui::accesskit::Role::Button && n.label() == Some(label)));
    }
    assert!(
        tree.nodes.iter().any(|(id, node)| *id == tree.focus && node.label() == Some("Keep partial import")),
        "the safe action receives keyboard focus"
    );
    assert!(u.app.ui.pending_opens.is_empty());
    u.frame(key(egui::Key::Escape));
    assert!(u.app.ui.fig_import_retries.is_empty());
    assert!(u.app.ui.pending_opens.is_empty());
    assert_partial_exists(&u.app);

    assert!(crate::import_report::offer_retry(&mut u.app, "file.import", source, true));
    u.frame(vec![]);
    u.frame(vec![]);
    u.frame(key(egui::Key::Tab));
    u.frame(key(egui::Key::Enter));
    assert!(u.app.ui.fig_import_retries.is_empty());
    let queued = u.app.ui.pending_opens.first().expect("keyboard confirms the retry");
    assert_eq!(queued.command, "file.open");
    assert_eq!(queued.params["higherFigLimits"], true);
    for _ in 0..5 {
        u.frame(vec![]);
    }
    assert!(u.app.ui.pending_opens.is_empty());
    assert!(u.app.ui.fig_import_retries.is_empty());
    assert!(u.app.ui.last_error.is_some());
    assert_partial_exists(&u.app);
}

#[test]
fn an_export_that_left_something_out_lists_it_in_an_export_report() {
    let note = "text style links of layers whose font, size, line height or letter spacing differ from their style were left out (the layers keep their values)";
    let mut u = crate::layers_drag_tests::Ui::new(Session::new());
    crate::dialogs::fig_exported(&mut u.app, &json!({"format": "fig", "path": "dir/Site.fig", "warnings": []}));
    assert!(u.app.ui.import_report.is_none(), "an export that left nothing out has nothing to report");
    crate::dialogs::fig_exported(&mut u.app, &json!({"format": "fig", "path": "dir/Site.fig", "warnings": [note, "plugin data was left out"]}));
    let report = u.app.ui.import_report.as_ref().expect("the export's notes stay listed after the toast");
    assert!(report.exported);
    assert_eq!(report.notes.len(), 2);
    assert_eq!(u.app.inspect()["importReport"]["exported"], true);
    let texts = shown_texts({
        u.frame(vec![]);
        u.frame_output(vec![]).shapes
    });
    assert!(texts.iter().any(|t| t == "Export report"), "{texts:?}");
    assert!(texts.iter().any(|t| t == "Site.fig"), "{texts:?}");
    assert!(texts.iter().any(|t| t.starts_with("Text style links of layers whose font, size")), "{texts:?}");
    assert!(!texts.iter().any(|t| t == "Import report" || t == "Opened as a new document"), "{texts:?}");
}
