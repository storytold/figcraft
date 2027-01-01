use serde_json::json;

use super::*;
use crate::params::id_of;
use figcraft_doc::{Style, StyleRun, TextStyle};

fn text(s: &mut Session, family: &str) -> figcraft_doc::NodeId {
    let id = id_of(&s.execute("text.create", &json!({"text": "Hamburgefonstiv", "x": 0, "y": 0})).unwrap()["id"]).unwrap();
    if let NodeKind::Text(t) = &mut s.doc_mut().unwrap().get_mut(id).unwrap().kind {
        t.style.font_family = family.into();
    }
    id
}

fn families(s: &mut Session) -> Vec<(String, u64)> {
    let r = s.execute("text.missingFonts", &json!({})).unwrap();
    r["families"].as_array().unwrap().iter().map(|f| (f["family"].as_str().unwrap().to_string(), f["layers"].as_u64().unwrap())).collect()
}

/// An installed family (built in, or found by the system scan), if this machine has any.
fn installed() -> Option<String> {
    figcraft_text::scan_system_fonts();
    figcraft_text::family_names().into_iter().next()
}

#[test]
fn lists_families_of_layers_ranges_styles_and_variables_once_each() {
    let mut s = Session::new();
    text(&mut s, "FigCraft Missing A");
    let b = text(&mut s, "figcraft missing a");
    if let NodeKind::Text(t) = &mut s.doc_mut().unwrap().get_mut(b).unwrap().kind {
        let style = TextStyle { font_family: "FigCraft Missing B".into(), ..t.style.clone() };
        t.runs.push(StyleRun { start: 0, end: 3, style });
    }
    let doc = s.doc_mut().unwrap();
    doc.styles.push(Style {
        id: "S:1".into(),
        name: "Heading".into(),
        description: String::new(),
        kind: StyleKind::Text {
            style: TextStyle { font_family: "FigCraft Missing C".into(), ..TextStyle::default() },
            paragraph: Default::default(),
        },
        bound: Default::default(),
    });
    s.execute("variable.createCollection", &json!({"name": "Type", "modes": ["Light", "Dark"]})).unwrap();
    s.execute("variable.create", &json!({"collection": "Type", "name": "Family", "type": "string", "value": "FigCraft Missing D"})).unwrap();
    s.execute("variable.set", &json!({"variable": "Family", "mode": "Dark", "value": "FigCraft Missing H"})).unwrap();
    let var = s.doc().unwrap().variables.get("Family").unwrap().id.clone();
    s.doc_mut().unwrap().get_mut(b).unwrap().bound.insert("fontFamily".into(), var);

    assert_eq!(
        families(&mut s),
        vec![
            ("FigCraft Missing A".to_string(), 2),
            ("FigCraft Missing B".to_string(), 1),
            ("FigCraft Missing C".to_string(), 0),
            ("FigCraft Missing D".to_string(), 0),
            ("FigCraft Missing H".to_string(), 0),
        ]
    );
    assert!(s.ui_requests.iter().any(|r| r.kind == "dialog.missingFonts"));
}

#[test]
fn installed_families_are_not_listed() {
    let Some(family) = installed() else {
        eprintln!("skipped: no fonts on this machine");
        return;
    };
    let mut s = Session::new();
    text(&mut s, &family);
    text(&mut s, &family.to_uppercase());
    text(&mut s, "FigCraft Missing E");
    assert_eq!(families(&mut s), vec![("FigCraft Missing E".to_string(), 1)]);
}

#[test]
fn a_family_found_only_by_the_system_scan_is_not_missing() {
    figcraft_text::scan_system_fonts();
    let embedded: Vec<String> = figcraft_text::CRAFT_FONTS.iter().map(|f| f.family.to_lowercase()).collect();
    let Some(family) = figcraft_text::family_names().into_iter().find(|f| !embedded.contains(&f.to_lowercase())) else {
        eprintln!("skipped: no system fonts on this machine");
        return;
    };
    let mut s = Session::new();
    text(&mut s, &family);
    assert!(families(&mut s).is_empty(), "{family} is installed");
}

#[test]
fn blank_families_and_aliases_are_handled() {
    let mut s = Session::new();
    text(&mut s, "  ");
    s.execute("variable.createCollection", &json!({"name": "Type"})).unwrap();
    s.execute("variable.create", &json!({"collection": "Type", "name": "Base", "type": "string", "value": "FigCraft Missing F"})).unwrap();
    let base = s.doc().unwrap().variables.get("Base").unwrap().id.clone();
    let t = text(&mut s, "FigCraft Missing G");
    let doc = s.doc_mut().unwrap();
    // A variable that only aliases another, and one aliasing itself.
    let mut alias = doc.variables.get(&base).unwrap().clone();
    alias.id = "V:alias".into();
    alias.name = "Alias".into();
    for v in alias.values.values_mut() {
        *v = VariableValue::Alias(base.clone());
    }
    let mut cycle = alias.clone();
    cycle.id = "V:cycle".into();
    cycle.name = "Cycle".into();
    for v in cycle.values.values_mut() {
        *v = VariableValue::Alias("V:cycle".into());
    }
    doc.variables.variables.push(alias);
    doc.variables.variables.push(cycle);
    doc.get_mut(t).unwrap().bound.insert("fontFamily".into(), "V:alias".into());
    let other = text(&mut s, "FigCraft Missing G");
    s.doc_mut().unwrap().get_mut(other).unwrap().bound.insert("fontFamily".into(), "V:cycle".into());
    // The bound layer takes the value its alias resolves to (bindings are applied after the next
    // command); the cycle resolves to nothing.
    let NodeKind::Text(bound) = &s.doc().unwrap().node(t).unwrap().kind else { panic!() };
    assert_eq!(bound.style.font_family, "FigCraft Missing F");
    assert_eq!(families(&mut s), vec![("FigCraft Missing F".to_string(), 1), ("FigCraft Missing G".to_string(), 1)]);
}

/// Aliases in several modes are followed once per variable: a chain that branches in every mode
/// would otherwise grow to billions of steps (a file can hold one).
#[test]
fn branching_alias_chains_are_walked_once_per_variable() {
    let mut s = Session::new();
    s.execute("variable.createCollection", &json!({"name": "Type"})).unwrap();
    for i in 0..32 {
        s.execute("variable.create", &json!({"collection": "Type", "name": format!("V{i}"), "type": "string", "value": "x"})).unwrap();
    }
    let doc = s.doc_mut().unwrap();
    let ids: Vec<String> = doc.variables.variables.iter().map(|v| v.id.clone()).collect();
    for (i, var) in doc.variables.variables.iter_mut().enumerate() {
        let next = ids.get(i + 1).cloned().unwrap_or_else(|| "FigCraft Missing H".into());
        let leaf = |v: String| if i + 1 < ids.len() { VariableValue::Alias(v) } else { VariableValue::String(v) };
        var.values = [("m1".to_string(), leaf(next.clone())), ("m2".to_string(), leaf(next))].into();
    }
    assert_eq!(string_values(&doc.variables, &ids[0]), vec!["FigCraft Missing H", "FigCraft Missing H"]);
}

#[test]
fn a_missing_family_names_the_family_that_draws_it() {
    figcraft_text::scan_system_fonts();
    if figcraft_text::has_family("SF Pro") {
        eprintln!("skipped: SF Pro is installed");
        return;
    }
    let mut s = Session::new();
    text(&mut s, "SF Pro");
    // Named and empty styles side by side: each is looked up as it draws.
    for style in ["Bold", ""] {
        let id = text(&mut s, "SF Pro");
        if let NodeKind::Text(t) = &mut s.doc_mut().unwrap().get_mut(id).unwrap().kind {
            t.style.font_style = style.into();
        }
    }
    text(&mut s, "FigCraft Missing Stand-in");
    let r = s.execute("text.missingFonts", &json!({})).unwrap();
    let shown_in = |family: &str| r["families"].as_array().unwrap().iter().find(|f| f["family"] == family).unwrap()["shownIn"].clone();
    // What it names is what draws its text, in each style it is set in, each family once.
    let drawn = |family: &str, styles: &[&str]| {
        let families: BTreeSet<String> = styles.iter().filter_map(|st| figcraft_text::find_face(family, st).map(|f| f.family.clone())).collect();
        json!(families)
    };
    let regular =
        s.doc().unwrap().nodes().find_map(|n| if let NodeKind::Text(t) = &n.kind { Some(t.style.font_style.clone()) } else { None }).unwrap();
    assert_eq!(shown_in("SF Pro"), drawn("SF Pro", &[&regular, "Bold", ""]));
    assert_eq!(shown_in("FigCraft Missing Stand-in"), drawn("FigCraft Missing Stand-in", &[&regular]), "other families: the default face's");
    // Where Inter draws all three styles from one family, that is the one named. (A weight
    // installed as a family of its own, "Inter Bold", is named as well: see the text crate's test.)
    if drawn("Inter", &[&regular, "Bold", ""]) == json!(["Inter"]) {
        assert_eq!(shown_in("SF Pro"), json!(["Inter"]));
    }
    // The same by name, whatever the order of the list.
    for m in missing(s.doc().unwrap()) {
        assert_eq!(json!(m.shown_in), shown_in(&m.family), "{}", m.family);
    }
}

#[test]
fn needs_an_open_document() {
    let mut s = Session::empty();
    assert!(s.execute("text.missingFonts", &json!({})).is_err());
}

/// Make `id`'s box stale, as if it was measured in another font: `dw` wider than its content.
fn stale(s: &mut Session, id: figcraft_doc::NodeId, dw: f64) -> f64 {
    let doc = s.doc_mut().unwrap();
    let n = doc.get_mut(id).unwrap();
    let want = figcraft_text::auto_size(n).unwrap().0;
    n.width = want + dw;
    doc.take_dirty();
    want
}

/// The width of layer `id`.
fn width(s: &Session, id: figcraft_doc::NodeId) -> f64 {
    s.doc().unwrap().node(id).unwrap().width
}

/// The ids a refit reports.
fn refitted(r: &Value) -> Vec<u64> {
    r["refitted"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap()).collect()
}

/// Stale boxes fit their text again, by family, by layer or everywhere; fixed boxes keep theirs.
#[test]
fn refit_measures_stale_text_boxes_again() {
    let mut s = Session::new();
    let a = text(&mut s, "FigCraft Refit A");
    let b = text(&mut s, "FigCraft Refit B");
    let fixed = text(&mut s, "FigCraft Refit A");
    if let NodeKind::Text(t) = &mut s.doc_mut().unwrap().get_mut(fixed).unwrap().kind {
        t.auto_resize = figcraft_doc::TextAutoResize::None;
    }
    s.execute("select.none", &json!({})).unwrap();
    let want_a = stale(&mut s, a, -30.0);
    let want_b = stale(&mut s, b, 25.0);
    s.doc_mut().unwrap().get_mut(fixed).unwrap().width = 7.0;
    s.doc_mut().unwrap().take_dirty();
    // Only the families asked for.
    let only_a = super::refit(s.doc_mut().unwrap(), None, Some(&["figcraft refit a".to_string()]));
    assert_eq!(only_a, vec![a]);
    assert_eq!(width(&s, a), want_a);
    assert_eq!(width(&s, b), want_b + 25.0);
    // Only the layers asked for, then everything; a fixed box keeps its size.
    stale(&mut s, a, 12.0);
    assert!(refitted(&s.execute("text.refit", &json!({"ids": [b]})).unwrap()) == vec![b.0]);
    assert_eq!((width(&s, a), width(&s, b)), (want_a + 12.0, want_b));
    assert!(refitted(&s.execute("text.refit", &json!({})).unwrap()) == vec![a.0]);
    assert_eq!(width(&s, a), want_a);
    assert_eq!(width(&s, fixed), 7.0);
    // Nothing stale: nothing changes.
    let steps = s.ds().unwrap().history.undo.len();
    assert!(refitted(&s.execute("text.refit", &json!({})).unwrap()).is_empty());
    assert_eq!(s.ds().unwrap().history.undo.len(), steps, "nothing to fit is no edit");
    assert!(s.execute("text.refit", &json!({"ids": ["nope"]})).is_err());
    // An `ids` that isn't a list is refused, not taken as the whole document.
    stale(&mut s, a, 9.0);
    assert!(s.execute("text.refit", &json!({"ids": a.0.to_string()})).is_err());
    assert_eq!(width(&s, a), want_a + 9.0);
    assert!(Session::empty().execute("text.refit", &json!({})).is_err());
}

/// Text whose browser font is still being read keeps its box, and fits the font once it comes.
#[test]
fn refit_waits_for_browser_fonts_on_their_way() {
    let mut s = Session::new();
    let family = "FigCraft Refit On Its Way";
    let id = text(&mut s, family);
    let font = figcraft_text::LocalFont { id: 4402, family: family.into(), style: "Regular".into(), postscript: String::new() };
    figcraft_text::add_local_fonts(vec![font]);
    s.doc_mut().unwrap().get_mut(id).unwrap().width = 7.0;
    let steps = s.ds().unwrap().history.undo.len();
    // Measuring is what asks for it: nothing has drawn this text, as on a page not shown yet.
    assert!(refitted(&s.execute("text.refit", &json!({})).unwrap()).is_empty());
    assert_eq!((width(&s, id), s.ds().unwrap().history.undo.len()), (7.0, steps));
    let bytes = crate::text_behaviour_tests::synthetic_mono_font_with_advance(family, 777);
    figcraft_text::load_local_font(4402, bytes).unwrap();
    assert_eq!(refitted(&s.execute("text.refit", &json!({})).unwrap()), vec![id.0]);
}

/// Text inside an instance is refitted too.
#[test]
fn refit_reaches_text_in_instances() {
    let mut s = Session::new();
    let t = text(&mut s, "FigCraft Refit C");
    let comp = id_of(&s.execute("component.create", &json!({"ids": [t]})).unwrap()["id"]).unwrap();
    let inst = id_of(&s.execute("instance.create", &json!({"component": comp, "x": 300, "y": 0})).unwrap()["id"]).unwrap();
    let copy = s.doc().unwrap().node(inst).unwrap().children[0];
    let want = stale(&mut s, copy, -20.0);
    let r = s.execute("text.refit", &json!({"ids": [inst]})).unwrap();
    assert_eq!(refitted(&r), vec![copy.0]);
    assert_eq!(width(&s, copy), want);
}

/// `text.loadFont` refuses what isn't a font file; `text.rescanFonts` reports what it added.
#[test]
fn fonts_load_from_files_and_rescans_report_new_families() {
    let mut s = Session::new();
    assert!(s.execute("text.loadFont", &json!({})).is_err());
    assert!(s.execute("text.loadFont", &json!({"data": "bm90IGEgZm9udA=="})).is_err(), "not a font file");
    assert!(s.execute("text.loadFont", &json!({"data": "%%%"})).is_err());
    assert!(s.execute("text.loadFont", &json!({"path": "no-such-dir/x.ttf"})).is_err());
    // A family of its own: a loaded font wins over the installed faces of its family, so loading
    // a built-in one (Inter) would change how every test running beside this one measures text.
    use base64::Engine as _;
    let data = base64::engine::general_purpose::STANDARD.encode(crate::text_behaviour_tests::synthetic_mono_font("FigCraft Load Test"));
    let r = s.execute("text.loadFont", &json!({"data": data})).unwrap();
    assert_eq!(r["families"], json!(["FigCraft Load Test"]));
    let r = s.execute("text.rescanFonts", &json!({})).unwrap();
    assert!(r["added"].is_array());
}

#[test]
fn a_stand_in_set_by_command_draws_a_missing_family_that_stays_missing() {
    let mut s = Session::new();
    // Families of their own: stand-ins are the process's, so tests running beside this one
    // mustn't see their text draw differently.
    use base64::Engine as _;
    let load = |s: &mut Session, family: &str, advance: u16| {
        let bytes = crate::text_behaviour_tests::synthetic_mono_font_with_advance(family, advance);
        s.execute("text.loadFont", &json!({"data": base64::engine::general_purpose::STANDARD.encode(bytes)})).unwrap();
    };
    // Where no font is built in or installed the default face is the first one loaded: never the
    // target, which sets wider than the synthetic fonts of other tests so its text refits.
    load(&mut s, "FigCraft Stand-in Baseline", 500);
    let target = "FigCraft Stand-in Target";
    load(&mut s, target, 777);
    let missing_family = "FigCraft Missing Stand-in Override";
    let id = text(&mut s, missing_family);
    let drawn = || figcraft_text::find_face(missing_family, "Regular").map(|f| f.family.clone());
    let default = drawn();
    assert_ne!(default.as_deref(), Some(target));
    let shown_in = |s: &mut Session| {
        let r = s.execute("text.missingFonts", &json!({})).unwrap();
        r["families"].as_array().unwrap().iter().find(|f| f["family"] == missing_family).map(|f| f["shownIn"].clone())
    };

    let r = s.execute("text.standIn", &json!({"family": missing_family, "use": ["FigCraft Not Installed", target]})).unwrap();
    assert_eq!(r["use"], json!(["FigCraft Not Installed", target]));
    assert_eq!(r["drawsWith"], json!(target));
    assert_eq!(r["notInstalled"], json!(["FigCraft Not Installed"]));
    assert_eq!(refitted(&r), vec![id.0], "its auto-sizing text fits the face it now draws in");
    assert_eq!(drawn().as_deref(), Some(target));
    // Still missing, named as it was, and drawn in the stand-in.
    assert_eq!(shown_in(&mut s), Some(json!([target])));
    assert!(!figcraft_text::has_family(missing_family));
    let named = match &s.doc().unwrap().node(id).unwrap().kind {
        NodeKind::Text(t) => Some(t.style.font_family.clone()),
        _ => None,
    };
    assert_eq!(named.as_deref(), Some(missing_family));
    // Listed.
    let r = s.execute("text.standIns", &json!({})).unwrap();
    let listed = r["standIns"].as_array().unwrap().iter().find(|e| e["family"] == missing_family).cloned().unwrap();
    assert_eq!(listed["from"], json!("command"));
    assert!(r["notes"].is_array());

    // Refused: an installed family, nothing installed to draw with, junk.
    for p in [
        json!({"family": target, "use": [target]}),
        json!({"family": missing_family, "use": ["FigCraft Not Installed"]}),
        json!({"family": missing_family, "use": []}),
        json!({"family": missing_family, "use": [target, ""]}),
        json!({"family": missing_family, "use": [3]}),
        json!({"family": missing_family}),
        json!({"family": "", "use": [target]}),
        json!({"use": [target]}),
    ] {
        assert!(s.execute("text.standIn", &p).is_err(), "{p}");
    }
    assert_eq!(drawn().as_deref(), Some(target), "a refused call keeps what was set");

    // Cleared: the default face again, still missing.
    assert!(s.execute("text.clearStandIn", &json!({})).is_err(), "nothing named: refused, nothing cleared");
    assert!(s.execute("text.clearStandIn", &json!({"family": "FigCraft Nothing Set"})).is_err());
    let r = s.execute("text.clearStandIn", &json!({"family": missing_family})).unwrap();
    assert_eq!(r["cleared"], json!([missing_family]));
    assert_eq!(refitted(&r), vec![id.0]);
    // (Tests beside this one load fonts, which can change the default face meanwhile.)
    assert_ne!(drawn().as_deref(), Some(target));
    let shown = shown_in(&mut s).expect("still listed as missing");
    assert!(!shown.as_array().unwrap().contains(&json!(target)), "{shown}");
}

/// A stand-in set or cleared under another spelling of the layer's family (case, spaces, hyphens,
/// underscores) changes how the layer draws, so its auto-sizing box follows.
#[test]
fn a_stand_in_spelt_otherwise_refits_the_text_it_draws() {
    let mut s = Session::new();
    use base64::Engine as _;
    let load = |s: &mut Session, family: &str, advance: u16| {
        let bytes = crate::text_behaviour_tests::synthetic_mono_font_with_advance(family, advance);
        s.execute("text.loadFont", &json!({"data": base64::engine::general_purpose::STANDARD.encode(bytes)})).unwrap();
    };
    load(&mut s, "FigCraft Spelt Baseline", 500);
    let target = "FigCraft Spelt Target";
    load(&mut s, target, 777);
    let id = text(&mut s, "figcraft-missing-spelt otherwise");
    s.execute("text.refit", &json!({})).unwrap();
    let before = width(&s, id);
    let measured = |s: &Session| figcraft_text::auto_size(s.doc().unwrap().node(id).unwrap()).unwrap().0;

    let r = s.execute("text.standIn", &json!({"family": "FigCraft Missing Spelt Otherwise", "use": [target]})).unwrap();
    assert_eq!(refitted(&r), vec![id.0]);
    assert_ne!(width(&s, id), before, "it draws wider in the stand-in");
    assert_eq!(width(&s, id), measured(&s));

    let r = s.execute("text.clearStandIn", &json!({"family": "figcraft_missing_spelt_otherwise"})).unwrap();
    assert_eq!(r["cleared"], json!(["FigCraft Missing Spelt Otherwise"]));
    assert_eq!(refitted(&r), vec![id.0]);
    assert_eq!(width(&s, id), measured(&s));
}

/// Parameters of the wrong type are refused, not read as text or as a yes.
#[test]
fn stand_in_commands_refuse_parameters_of_the_wrong_type() {
    let mut s = Session::new();
    for family in [json!(3), json!(true), json!({"name": "SF Pro"}), json!(["SF Pro"])] {
        let p = json!({"family": family, "use": ["Inter"]});
        assert!(s.execute("text.standIn", &p).is_err(), "{p}");
        assert!(s.execute("text.clearStandIn", &json!({"family": family})).is_err(), "{family}");
    }
    for all in [json!(1), json!("yes"), json!({})] {
        assert!(s.execute("text.clearStandIn", &json!({"all": all})).is_err(), "{all}");
    }
    assert!(s.execute("text.clearStandIn", &json!({"family": "  "})).is_err());
    let set = figcraft_text::user_stand_ins().0;
    assert!(!set.iter().any(|e| ["3", "true"].contains(&e.family.as_str())), "nothing set under a number or a boolean");
}

/// A stand-in is the session's, not an edit: setting or clearing one adds no undo step, and the
/// text it refits fits what draws in every open tab and in every state undo and redo go back to.
#[test]
fn a_stand_in_refits_every_open_document_and_its_undo_states() {
    let mut s = Session::new();
    use base64::Engine as _;
    let load = |s: &mut Session, family: &str, advance: u16| {
        let bytes = crate::text_behaviour_tests::synthetic_mono_font_with_advance(family, advance);
        s.execute("text.loadFont", &json!({"data": base64::engine::general_purpose::STANDARD.encode(bytes)})).unwrap();
    };
    load(&mut s, "FigCraft Tabs Baseline", 500);
    let target = "FigCraft Tabs Target";
    load(&mut s, target, 777);
    let missing_family = "FigCraft Missing In Two Tabs";
    // The first tab: its text, then an edit after it to undo.
    let a = text(&mut s, missing_family);
    s.execute("text.refit", &json!({})).unwrap();
    s.execute("text.create", &json!({"text": "after", "x": 0, "y": 300})).unwrap();
    let first = s.active;
    // The second tab, active while the stand-in is set.
    s.execute("file.new", &json!({})).unwrap();
    assert_ne!(s.active, first);
    let b = text(&mut s, missing_family);
    s.execute("text.create", &json!({"text": "after", "x": 0, "y": 300})).unwrap();
    let second = s.active;
    let fits = |s: &Session, id| {
        let n = s.doc().unwrap().node(id).unwrap();
        figcraft_text::auto_size(n).is_some_and(|(w, _)| (w - n.width).abs() < 1e-6)
    };
    let before_b = width(&s, b);
    let depth = s.undo_depth();
    // Every state of both tabs kept for undo and redo holds its text in the size it draws at.
    let kept_states_fit = |s: &Session| {
        for ds in &s.docs {
            for e in ds.history.undo.iter().chain(&ds.history.redo) {
                for id in [a, b] {
                    let Some(n) = e.doc.node(id).filter(|n| matches!(&n.kind, NodeKind::Text(t) if t.style.font_family == missing_family)) else {
                        continue;
                    };
                    let w = figcraft_text::auto_size(n).map(|(w, _)| w);
                    assert_eq!(w, Some(n.width), "{} in a state of {:?}", id.0, e.label);
                }
            }
        }
    };

    let r = s.execute("text.standIn", &json!({"family": missing_family, "use": [target]})).unwrap();
    assert_eq!(refitted(&r), vec![b.0], "the active tab's layers");
    assert_ne!(width(&s, b), before_b);
    assert!(fits(&s, b));
    assert_eq!(s.undo_depth(), depth, "no undo step");
    let in_stand_in = width(&s, b);
    s.active = first;
    assert!(fits(&s, a), "the other tab fits the stand-in too");
    kept_states_fit(&s);

    // Undo and redo go back to states measured in the stand-in, which stays set.
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(fits(&s, a));
    s.execute("edit.redo", &json!({})).unwrap();
    assert!(fits(&s, a));
    s.active = second;
    let undone = s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(undone["undone"], json!(true), "the tab's own edit, not the stand-in");
    assert!(fits(&s, b));
    assert_eq!(figcraft_text::find_face(missing_family, "Regular").map(|f| f.family.clone()).as_deref(), Some(target));
    s.execute("edit.redo", &json!({})).unwrap();

    // Cleared: both tabs fit the face that draws again, with no undo step either.
    let depth = s.undo_depth();
    s.execute("text.clearStandIn", &json!({"family": missing_family})).unwrap();
    assert_eq!(s.undo_depth(), depth);
    assert!(fits(&s, b));
    assert_ne!(width(&s, b), in_stand_in, "no longer the stand-in's width");
    kept_states_fit(&s);
    s.active = first;
    assert!(fits(&s, a));
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(fits(&s, a));
}

/// Loads a baseline and a wider target font under names of the test's own (see
/// [`a_stand_in_set_by_command_draws_a_missing_family_that_stays_missing`]); the target's family.
fn stand_in_fonts(s: &mut Session, prefix: &str) -> String {
    use base64::Engine as _;
    for (family, advance) in [(format!("{prefix} Baseline"), 500), (format!("{prefix} Target"), 777)] {
        let bytes = crate::text_behaviour_tests::synthetic_mono_font_with_advance(&family, advance);
        s.execute("text.loadFont", &json!({"data": base64::engine::general_purpose::STANDARD.encode(bytes)})).unwrap();
    }
    format!("{prefix} Target")
}

/// Layer `id` is as wide as its text draws.
fn fits(s: &Session, id: figcraft_doc::NodeId) -> bool {
    let n = s.doc().unwrap().node(id).unwrap();
    figcraft_text::auto_size(n).is_some_and(|(w, _)| (w - n.width).abs() < 1e-6)
}

/// The stand-ins set for `family`'s key, if any.
fn stand_in_of(family: &str) -> Option<Vec<String>> {
    let key = figcraft_text::stand_in_key(family);
    figcraft_text::user_stand_ins().0.into_iter().find(|e| figcraft_text::stand_in_key(&e.family) == key).map(|e| e.uses)
}

/// A batch that sets a stand-in is one undo step whose undo and redo both show text fitted to the
/// stand-in, which stays set.
#[test]
fn a_batch_that_sets_a_stand_in_undoes_to_text_fitted_to_it() {
    let mut s = Session::new();
    let target = stand_in_fonts(&mut s, "FigCraft Batch OK");
    let missing_family = "FigCraft Missing In A Batch";
    let id = text(&mut s, missing_family);
    s.execute("text.refit", &json!({})).unwrap();
    let before = width(&s, id);
    let depth = s.undo_depth().0;
    s.execute(
        "command.batch",
        &json!({"commands": [
            {"command": "text.standIn", "params": {"family": missing_family, "use": [target]}},
            {"command": "text.create", "params": {"text": "made in the batch", "x": 0, "y": 300}}
        ]}),
    )
    .unwrap();
    assert_eq!(s.undo_depth().0, depth + 1, "one step: the layer the batch made");
    assert!(fits(&s, id));
    assert_ne!(width(&s, id), before);
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(fits(&s, id), "the state before the batch, fitted to the stand-in that still draws");
    assert_eq!(stand_in_of(missing_family), Some(vec![target.clone()]));
    s.execute("edit.redo", &json!({})).unwrap();
    assert!(fits(&s, id));
    s.execute("text.clearStandIn", &json!({"family": missing_family})).unwrap();
}

/// A batch that fails after setting or clearing a stand-in puts it back with its documents, and
/// so does a group run outside a command (as plugins run theirs).
#[test]
fn a_failed_batch_or_group_puts_the_stand_ins_back() {
    let mut s = Session::new();
    let target = stand_in_fonts(&mut s, "FigCraft Batch Fails");
    let missing_family = "FigCraft Missing In A Failed Batch";
    let id = text(&mut s, missing_family);
    s.execute("text.refit", &json!({})).unwrap();
    let before = width(&s, id);
    let fail = json!({"command": "node.set", "params": {"ids": [999_999], "props": {"name": "x"}}});

    let set = json!({"command": "text.standIn", "params": {"family": missing_family, "use": [target]}});
    assert!(s.execute("command.batch", &json!({"commands": [set, fail]})).is_err());
    assert_eq!(stand_in_of(missing_family), None, "not set");
    assert_eq!(width(&s, id), before);
    assert!(fits(&s, id));
    // A nested batch that fails inside one that goes on.
    let r = s
        .execute("command.batch", &json!({"onError": "continue", "commands": [{"command": "command.batch", "params": {"commands": [set, fail]}}]}))
        .unwrap();
    assert_eq!(r[0]["ok"], json!(false));
    assert_eq!(stand_in_of(missing_family), None);
    assert!(fits(&s, id));
    // A group run outside a command.
    let r: crate::Result<()> = s.grouped("Set then fail", |s| {
        s.execute("text.standIn", &json!({"family": missing_family, "use": [target]}))?;
        s.execute("node.set", &json!({"ids": [999_999], "props": {"name": "x"}})).map(|_| ())
    });
    assert!(r.is_err());
    assert_eq!(stand_in_of(missing_family), None);
    assert!(fits(&s, id));

    // Set, then a failed batch that clears it: it stays set, and the text fits it.
    s.execute("text.standIn", &json!({"family": missing_family, "use": [target]})).unwrap();
    let in_stand_in = width(&s, id);
    assert_ne!(in_stand_in, before);
    // (By family: clearing all would clear the stand-ins of tests running beside this one.)
    let clear = json!({"command": "text.clearStandIn", "params": {"family": missing_family}});
    assert!(s.execute("command.batch", &json!({"commands": [clear, fail]})).is_err());
    assert_eq!(stand_in_of(missing_family), Some(vec![target.clone()]));
    assert_eq!(width(&s, id), in_stand_in);
    assert!(fits(&s, id));
    s.execute("text.clearStandIn", &json!({"family": missing_family})).unwrap();
    assert!(fits(&s, id));
}

/// A refused command changes no stand-in and no text.
#[test]
fn a_refused_stand_in_command_changes_nothing() {
    let mut s = Session::new();
    let target = stand_in_fonts(&mut s, "FigCraft Refused");
    let missing_family = "FigCraft Missing Refused";
    let id = text(&mut s, missing_family);
    s.execute("text.refit", &json!({})).unwrap();
    let before = width(&s, id);
    let doc = s.doc().unwrap().clone();
    for p in [json!({"family": missing_family, "use": [target, ""]}), json!({"family": missing_family, "use": ["FigCraft Not Installed"]})] {
        assert!(s.execute("text.standIn", &p).is_err());
    }
    assert!(s.execute("text.clearStandIn", &json!({"family": missing_family, "all": true})).is_err());
    assert!(s.execute("text.clearStandIn", &json!({"family": missing_family})).is_err());
    assert_eq!(stand_in_of(missing_family), None);
    assert_eq!(width(&s, id), before);
    assert!(s.doc().unwrap().clone() == doc, "the document is untouched");
}

/// The steps of a batch after one that sets or clears a stand-in see text as it now draws: its box
/// already fits the stand-in (an export in the same script draws it so).
#[test]
fn later_steps_of_a_batch_see_text_fitted_to_the_stand_in() {
    let mut s = Session::new();
    let target = stand_in_fonts(&mut s, "FigCraft Batch Steps");
    let missing_family = "FigCraft Missing Seen In Batch";
    let id = text(&mut s, missing_family);
    s.execute("text.refit", &json!({})).unwrap();
    let before = width(&s, id);
    let r = s
        .execute(
            "command.batch",
            &json!({"commands": [
                {"command": "text.standIn", "params": {"family": missing_family, "use": [target]}},
                {"command": "node.get", "params": {"id": id.0, "fields": ["width"]}},
                {"command": "text.clearStandIn", "params": {"family": missing_family}},
                {"command": "node.get", "params": {"id": id.0, "fields": ["width"]}},
                {"command": "text.standIn", "params": {"family": missing_family, "use": [target]}}
            ]}),
        )
        .unwrap();
    let widths: Vec<f64> = [1, 3].iter().map(|i| r[*i]["width"].as_f64().unwrap()).collect();
    assert_ne!(widths[0], before, "fitted to the stand-in in the step after");
    assert_eq!(widths[1], before, "and to the default again once cleared");
    assert_eq!(width(&s, id), widths[0]);
    assert!(fits(&s, id));
    s.execute("text.clearStandIn", &json!({"family": missing_family})).unwrap();
}

/// A gesture under way when a stand-in changes goes back to (cancelled) or records (ended) a state
/// whose text fits what draws.
#[test]
fn a_gesture_under_way_keeps_text_fitted_to_a_changed_stand_in() {
    let mut s = Session::new();
    let target = stand_in_fonts(&mut s, "FigCraft Gesture");
    let missing_family = "FigCraft Missing During Gesture";
    let id = text(&mut s, missing_family);
    s.execute("text.refit", &json!({})).unwrap();
    let before = width(&s, id);
    let nudge = |s: &mut Session| {
        s.begin_interaction("Move").unwrap();
        s.preview(|doc, _| {
            doc.get_mut(id).unwrap().transform = figcraft_geom::Affine::translate((5.0, 0.0));
            Ok(())
        })
        .unwrap();
    };

    // A batch that sets it, then fails: cancelling goes back to text fitted to the default again.
    nudge(&mut s);
    let set = json!({"command": "text.standIn", "params": {"family": missing_family, "use": [target]}});
    let fail = json!({"command": "node.set", "params": {"ids": [999_999], "props": {"name": "x"}}});
    assert!(s.execute("command.batch", &json!({"commands": [set, fail]})).is_err());
    s.cancel_interaction().unwrap();
    assert!(fits(&s, id));
    assert_eq!(width(&s, id), before);

    // Cancelled: back to the state it began in, fitted to the stand-in.
    nudge(&mut s);
    s.execute("text.standIn", &json!({"family": missing_family, "use": [target]})).unwrap();
    s.cancel_interaction().unwrap();
    assert!(fits(&s, id));
    assert_ne!(width(&s, id), before);

    // Ended: its undo goes back to a state fitted to the default face once cleared meanwhile.
    nudge(&mut s);
    s.execute("text.clearStandIn", &json!({"family": missing_family})).unwrap();
    s.commit_interaction().unwrap();
    assert!(fits(&s, id));
    assert_eq!(width(&s, id), before);
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(fits(&s, id), "the state before the gesture");
    assert_eq!(width(&s, id), before);
}

/// A live document only viewed here: the stand-in still changes what draws and is listed, the
/// document's layers keep the boxes its session has, and nothing is sent to the session.
#[test]
fn a_stand_in_leaves_a_live_document_only_viewed_here_as_its_session_has_it() {
    use crate::live::{Access, Event, Role, VIEW_ONLY};
    use crate::live_tests::{info, push, serve_as, session};
    let (mut s, script) = session();
    let target = stand_in_fonts(&mut s, "FigCraft View Only");
    let missing_family = "FigCraft Missing View Only";
    // The shared file: text in the missing family, measured in the default face.
    let (doc, id) = {
        let mut host = Session::new();
        let id = text(&mut host, missing_family);
        host.execute("text.refit", &json!({})).unwrap();
        (host.doc().unwrap().clone(), id)
    };
    s.execute("collab.join", &json!({"link": "figcraft://join?host=a:1&file=f&token=t"})).unwrap();
    let (_server, me, welcome) = serve_as(&doc, Access::View);
    let mut i = info(Role::Guest, me);
    i.access = Access::View;
    push(&script, vec![Event::Welcome { info: i, peers: vec![] }, welcome]);
    s.live_poll();
    assert_eq!(s.active_read_only(), Some(VIEW_ONLY));
    let before = s.doc().unwrap().clone();
    let shown_in = |s: &mut Session| {
        let r = s.execute("text.missingFonts", &json!({})).unwrap();
        r["families"].as_array().unwrap().iter().find(|f| f["family"] == missing_family).map(|f| f["shownIn"].clone())
    };
    script.lock().unwrap().msgs.clear();

    let r = s.execute("text.standIn", &json!({"family": missing_family, "use": [target]})).unwrap();
    assert_eq!(r["refitted"], json!([]), "nothing here to refit");
    assert_eq!(figcraft_text::find_face(missing_family, "Regular").map(|f| f.family.clone()), Some(target.clone()));
    assert_eq!(shown_in(&mut s), Some(json!([target])), "still missing, shown in the stand-in");
    assert_eq!(*s.doc().unwrap(), before, "the session's boxes, untouched");
    assert_eq!(s.doc().unwrap().node(id).unwrap().width, before.node(id).unwrap().width);
    assert_eq!(s.undo_depth(), (0, 0));
    s.execute("text.clearStandIn", &json!({"family": missing_family})).unwrap();
    assert_eq!(*s.doc().unwrap(), before);
    assert!(shown_in(&mut s).is_some(), "still missing");
    s.live_sync();
    let sent = std::mem::take(&mut script.lock().unwrap().msgs);
    assert!(!sent.iter().any(|m| matches!(m, figcraft_collab::ClientMsg::Changes { .. })), "nothing sent: {sent:?}");
}

/// A batch that only sets and clears stand-ins is no undo step: undo and redo stay as they were.
#[test]
fn a_batch_of_stand_ins_only_keeps_undo_and_redo() {
    let mut s = Session::new();
    let target = stand_in_fonts(&mut s, "FigCraft Batch Only");
    let missing_family = "FigCraft Missing Batch Only";
    let id = text(&mut s, missing_family);
    s.execute("text.refit", &json!({})).unwrap();
    s.execute("text.create", &json!({"text": "undone", "x": 0, "y": 300})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    let depth = s.undo_depth();
    assert!(depth.1 > 0, "something to redo");
    let set = json!({"command": "text.standIn", "params": {"family": missing_family, "use": [target]}});
    s.execute("command.batch", &json!({"commands": [set]})).unwrap();
    assert_eq!(s.undo_depth(), depth);
    assert!(fits(&s, id));
    let clear = json!({"command": "text.clearStandIn", "params": {"family": missing_family}});
    s.execute("command.batch", &json!({"commands": [set, clear]})).unwrap();
    assert_eq!(s.undo_depth(), depth);
    assert!(fits(&s, id));
}

/// The font picker's "in this file" list: every family the text uses, installed or not, once.
#[test]
fn families_lists_each_used_family_once() {
    let mut s = Session::new();
    let installed = installed();
    text(&mut s, "FigCraft Missing A");
    text(&mut s, "figcraft missing a");
    if let Some(f) = &installed {
        text(&mut s, f);
    }
    let used = super::families(s.doc().unwrap());
    assert!(used.contains(&"FigCraft Missing A".to_string()) && installed.is_none_or(|f| used.contains(&f)));
    assert_eq!(used.iter().filter(|f| f.eq_ignore_ascii_case("FigCraft Missing A")).count(), 1);
}

/// "In this file" counts only what the text draws in: not a text style no layer uses, not a
/// layer's own family where a range covers all of its text, not a bound variable's value in a
/// mode the layer isn't in.
#[test]
fn families_leave_out_fonts_the_text_does_not_draw_in() {
    let mut s = Session::new();
    let covered = text(&mut s, "FigCraft Base Covered");
    if let NodeKind::Text(t) = &mut s.doc_mut().unwrap().get_mut(covered).unwrap().kind {
        let style = TextStyle { font_family: "FigCraft Range".into(), ..t.style.clone() };
        let n = t.char_count();
        t.runs.push(StyleRun { start: 0, end: n, style });
    }
    let bound = text(&mut s, "FigCraft Unbound");
    s.doc_mut().unwrap().styles.push(Style {
        id: "S:1".into(),
        name: "Unused".into(),
        description: String::new(),
        kind: StyleKind::Text {
            style: TextStyle { font_family: "FigCraft Unused Style".into(), ..TextStyle::default() },
            paragraph: Default::default(),
        },
        bound: Default::default(),
    });
    s.execute("variable.createCollection", &json!({"name": "Type", "modes": ["Light", "Dark"]})).unwrap();
    s.execute("variable.create", &json!({"collection": "Type", "name": "Family", "type": "string", "value": "FigCraft Light Mode"})).unwrap();
    s.execute("variable.set", &json!({"variable": "Family", "mode": "Dark", "value": "FigCraft Dark Mode"})).unwrap();
    let var = s.doc().unwrap().variables.get("Family").unwrap().id.clone();
    let doc = s.doc_mut().unwrap();
    doc.get_mut(bound).unwrap().bound.insert("fontFamily".into(), var);
    crate::cmd::styles::apply_bindings(doc);

    let used = super::families(s.doc().unwrap());
    assert!(used.contains(&"FigCraft Range".to_string()) && used.contains(&"FigCraft Light Mode".to_string()), "{used:?}");
    for unused in ["FigCraft Base Covered", "FigCraft Unbound", "FigCraft Unused Style", "FigCraft Dark Mode"] {
        assert!(!used.contains(&unused.to_string()), "{unused} in {used:?}");
    }
}

/// A text layer named after what it shows, in `family` Regular.
fn named_text(s: &mut Session, chars: &str, family: &str) -> NodeId {
    styled_text(s, chars, family, "Regular")
}

/// [`named_text`] in `style`.
fn styled_text(s: &mut Session, chars: &str, family: &str, style: &str) -> NodeId {
    let id = id_of(&s.execute("text.create", &json!({"text": chars, "x": 0, "y": 0})).unwrap()["id"]).unwrap();
    let n = s.doc_mut().unwrap().get_mut(id).unwrap();
    n.name = format!("{family}: {chars}");
    if let NodeKind::Text(t) = &mut n.kind {
        t.style.font_family = family.into();
        t.style.font_style = style.into();
    }
    id
}

/// The glyphs layer `id` draws for its `i`th character, and the face it is set in.
fn glyphs_of(s: &Session, id: NodeId, i: usize) -> (Vec<figcraft_text::Glyph>, std::sync::Arc<figcraft_text::Face>) {
    let (layout, _) = figcraft_text::layout_node(s.doc().unwrap().get(id).unwrap()).unwrap();
    let style = &layout.styles[0];
    let own = figcraft_text::db().write().unwrap().find(&style.font_family, &style.font_style).unwrap();
    (layout.glyphs.iter().filter(|g| g.char_start == i).cloned().collect(), own)
}

/// Emoji (by their Unicode presentation and selectors, whatever font draws them), a script the
/// face has no letters of and a single character it lacks are told apart (#3957).
#[test]
fn fallback_kinds_tell_emoji_scripts_and_single_gaps_apart() {
    let latin = |s: Script| s == Script::Latin;
    let kind = |cl: &str| fallback_kind(&cl.chars().collect::<Vec<_>>(), latin);
    // A rare letter of a script the face has, symbols, and emoji asked to show as text.
    for gap in ["ẞ", "ŋ", "✓", "⅐", "✓\u{FE0E}", "⌚\u{FE0E}"] {
        assert_eq!(kind(gap), "gaps", "{gap:?}");
    }
    for script in ["中", "文", "Ж", "한"] {
        assert_eq!(kind(script), "script", "{script:?}");
    }
    // Emoji by default (a pictograph, ⌚, a flag), a sign with the emoji selector, a keycap, a
    // joined sequence and a skin tone, as one cluster each.
    for emoji in ["😀", "⌚", "🇩🇪", "✔\u{FE0F}", "1\u{FE0F}\u{20E3}", "👩\u{200D}💻", "☝\u{1F3FD}"] {
        assert_eq!(kind(emoji), "emoji", "{emoji:?}");
    }
    // A Chinese font lacking one ideograph has a gap, not a script it doesn't cover.
    assert_eq!(fallback_kind(&['文'], |s| s == Script::Han), "gaps");
}

/// A document with more text than the check lays out says it's incomplete, in the report and in
/// its lines for a person, rather than reporting nothing (#3957).
#[test]
fn a_fallback_check_cut_short_says_so() {
    let mut s = Session::new();
    named_text(&mut s, "ok", "FigCraft Missing First");
    named_text(&mut s, "ok ✓", "FigCraft Missing Second");
    let doc = s.doc().unwrap();
    let all = fallback_chars_within(doc, 2, MAX_FALLBACKS);
    assert!(all.complete && all.messages().is_empty(), "{all:?}");
    let cut = fallback_chars_within(doc, 1, MAX_FALLBACKS);
    assert!(!cut.complete);
    assert!(cut.messages().last().is_some_and(|m| m.contains("there may be more")), "{:?}", cut.messages());
}

/// What a face lacks is listed by `file.fontReport`, by kind, with the family and style it was
/// set in and the font it draws in (none when it draws as a missing glyph); what it has, and text in
/// a family that isn't installed (reported as missing instead), isn't (#3957). The face is a
/// synthetic one with ASCII only, so the same characters are listed on every machine.
#[test]
fn the_font_report_lists_characters_a_face_lacks() {
    figcraft_text::scan_system_fonts();
    let family = "FigCraft Fallback Ascii";
    assert_eq!(figcraft_text::load_font_bytes(crate::text_behaviour_tests::synthetic_mono_font(family)), [family]);
    let report = |s: &mut Session| s.execute("file.fontReport", &json!({})).unwrap();
    let mut s = Session::new();
    named_text(&mut s, "Hamburgefonstiv", family);
    named_text(&mut s, "ok ✓ ⅐ 中文 😀", "FigCraft Missing Gaps");
    let quiet = report(&mut s);
    assert_eq!((&quiet["fallbackChars"], &quiet["fallbackCharsComplete"]), (&json!([]), &json!(true)), "text without gaps reports nothing");

    named_text(&mut s, "ok ✓ ⅐ 中文 😀", family);
    let listed = report(&mut s)["fallbackChars"].as_array().cloned().unwrap_or_default();
    for (c, kind) in [("✓", "gaps"), ("⅐", "gaps"), ("中", "script"), ("文", "script"), ("😀", "emoji")] {
        let entry = listed.iter().find(|f| f["chars"].as_array().is_some_and(|cs| cs.contains(&json!(c))));
        let Some(entry) = entry else { panic!("{c:?} not in {listed:?}") };
        assert_eq!((&entry["family"], &entry["style"], &entry["kind"]), (&json!(family), &json!("Regular"), &json!(kind)), "{c:?}");
        assert!(entry["drawsIn"].is_null() || entry["drawsIn"].as_str().is_some_and(|f| !f.is_empty() && f != family), "{entry}");
        assert_eq!(entry["layers"], json!([format!("{family}: ok ✓ ⅐ 中文 😀")]));
    }
    let all: Vec<&Value> = listed.iter().flat_map(|f| f["chars"].as_array().into_iter().flatten()).collect();
    assert_eq!(all.len(), 5, "only what the face lacks: {listed:?}");
    // The line for a person names each character and the font it draws in.
    for f in &fallback_chars(s.doc().unwrap()).found {
        let m = f.message();
        assert!(f.chars.iter().all(|c| m.contains(c.as_str())) && f.draws_in.as_ref().is_none_or(|d| m.contains(d.as_str())), "{m}");
    }
}

/// A character the face doesn't map but the shaper still draws with one of its glyphs (U+2011
/// with U+2010's) isn't reported; one shaped as a missing glyph, or drawn in another face, is.
#[test]
fn a_cluster_the_shaper_draws_in_its_own_face_is_not_reported() {
    let face = |family: &str| {
        let bytes = crate::text_behaviour_tests::synthetic_mono_font(family);
        std::sync::Arc::new(
            figcraft_text::Face::from_bytes(figcraft_text::fontdb::FontBytes::Shared(std::sync::Arc::new(bytes)), 0, None, None).unwrap(),
        )
    };
    let (own, other) = (face("FigCraft Shaped Own"), face("FigCraft Shaped Other"));
    let glyph = |face: &std::sync::Arc<figcraft_text::Face>, gid| figcraft_text::Glyph {
        face: face.clone(),
        coords: figcraft_text::no_coords(),
        gid,
        x: 0.0,
        y: 0.0,
        size: 12.0,
        advance: 6.0,
        char_start: 0,
        char_end: 1,
        style: 0,
        rtl: false,
        warp: figcraft_geom::Affine::IDENTITY,
    };
    assert!(!drawn_elsewhere_or_missing(&[glyph(&own, 14)], &own), "shaped with the face's own hyphen");
    assert!(drawn_elsewhere_or_missing(&[glyph(&own, 0)], &own), "a missing glyph");
    assert!(drawn_elsewhere_or_missing(&[glyph(&own, 14), glyph(&own, 0)], &own), "a mark of the cluster missing");
    assert!(drawn_elsewhere_or_missing(&[glyph(&other, 14)], &own), "drawn in another face");
}

/// Laid out, a non-breaking hyphen (U+2011) the face doesn't map, which the shaper draws with the
/// face's own hyphen (U+2010), leaves `file.fontReport` quiet. The text is set in a style of its
/// own, in which every fallback family with U+2011 has a synthetic face without it, so layout
/// finds no other font for it, as on a machine with none.
#[test]
fn a_non_breaking_hyphen_drawn_with_the_face_s_own_hyphen_is_not_reported() {
    const STYLE: &str = "FigCraft Hyphen Only";
    figcraft_text::scan_system_fonts();
    let family = "FigCraft Fallback Hyphen";
    let mut chars: Vec<char> = (' '..='~').collect();
    let ascii = chars.clone();
    chars.push('\u{2010}');
    assert_eq!(figcraft_text::load_font_bytes(synthetic_font(family, STYLE, &chars)), [family]);
    for _ in 0..64 {
        let with = figcraft_text::db().write().unwrap().fallbacks_for(STYLE).into_iter().find(|f| f.has_char('\u{2011}'));
        let Some(with) = with else { break };
        figcraft_text::load_font_bytes(synthetic_font(&with.family, STYLE, &ascii));
    }
    assert!(!figcraft_text::db().write().unwrap().fallbacks_for(STYLE).iter().any(|f| f.has_char('\u{2011}')), "no fallback has U+2011");
    let mut s = Session::new();
    let id = styled_text(&mut s, "a\u{2011}b", family, STYLE);
    let (glyphs, own) = glyphs_of(&s, id, 1);
    assert!(!own.has_char('\u{2011}'), "the face doesn't map it");
    assert!(
        glyphs.len() == 1 && glyphs.iter().all(|g| g.face.id == own.id && g.gid == own.glyph_for('\u{2010}')),
        "drawn with the face's own hyphen: {glyphs:?}"
    );
    let report = s.execute("file.fontReport", &json!({})).unwrap();
    assert_eq!(report["fallbackChars"], json!([]), "{report}");
}

/// Laid out, a character the face doesn't map but the shaper draws with its own glyphs leaves
/// `file.fontReport` quiet: 𑂚 (U+1109A), which the shaper decomposes into the face's 𑂙 and 𑂺.
#[test]
fn a_character_the_shaper_draws_in_the_face_s_own_glyphs_is_not_reported() {
    let family = "FigCraft Fallback Decomposed";
    let mut chars: Vec<char> = (' '..='~').collect();
    chars.extend(['\u{11099}', '\u{110BA}']);
    assert_eq!(figcraft_text::load_font_bytes(synthetic_font(family, "Regular", &chars)), [family]);
    let mut s = Session::new();
    let id = named_text(&mut s, "a\u{1109A}", family);
    let (glyphs, own) = glyphs_of(&s, id, 1);
    assert!(!own.has_char('\u{1109A}'), "the face doesn't map it");
    assert!(glyphs.len() == 2 && glyphs.iter().all(|g| g.face.id == own.id && g.gid != 0), "drawn with the face's own glyphs: {glyphs:?}");
    let report = s.execute("file.fontReport", &json!({})).unwrap();
    assert_eq!(report["fallbackChars"], json!([]), "{report}");
}

/// A cluster no font has whole, whose letter a fallback has but whose mark it lacks, draws a
/// missing glyph: it is reported as drawn in no font, not in the fallback (#3957). The fallback is
/// a synthetic face with only the Kaithi letter 𑂙, loaded as a fallback family in a style no other
/// text is set in, so no fallback font has the cluster. A loaded font outside the fallback list
/// has it whole, so the line says the text draws missing glyphs, not that no font has them.
#[test]
fn a_cluster_a_fallback_draws_only_part_of_is_reported_missing() {
    const STYLE: &str = "FigCraft Fallback Part";
    let family = "FigCraft Fallback Base";
    let ascii: Vec<char> = (' '..='~').collect();
    assert_eq!(figcraft_text::load_font_bytes(synthetic_font(family, STYLE, &ascii)), [family]);
    assert_eq!(figcraft_text::load_font_bytes(synthetic_font("Noto Sans Math", STYLE, &['\u{11099}'])), ["Noto Sans Math"]);
    let whole = "FigCraft Fallback Whole";
    assert_eq!(figcraft_text::load_font_bytes(synthetic_font(whole, STYLE, &['\u{0301}', '\u{11099}'])), [whole]);
    let mut s = Session::new();
    let cluster = "\u{11099}\u{0301}";
    let id = styled_text(&mut s, &format!("a{cluster}"), family, STYLE);
    let (glyphs, own) = glyphs_of(&s, id, 1);
    assert!(glyphs.iter().all(|g| g.face.id != own.id && g.face.family == "Noto Sans Math"), "the letter's fallback: {glyphs:?}");
    assert!(glyphs.iter().any(|g| g.gid != 0) && glyphs.iter().any(|g| g.gid == 0), "the letter drawn, the mark missing: {glyphs:?}");
    let report = s.execute("file.fontReport", &json!({})).unwrap();
    assert_eq!(
        report["fallbackChars"],
        json!([{"family": family, "style": STYLE, "drawsIn": null, "kind": "script", "chars": [cluster], "count": 1, "layers": [format!("{family}: a{cluster}")], "layerCount": 1}]),
        "{report}"
    );
    let found = fallback_chars(s.doc().unwrap());
    let line = found.messages().into_iter().find(|m| m.contains(cluster));
    assert!(line.as_ref().is_some_and(|m| m.contains("drawn as missing glyphs") && !m.contains("no installed font")), "{line:?}");
}

/// An emoji the face has stays unlisted even when layout draws it from a colour emoji font
/// instead, on a machine with one (#3957).
#[test]
fn an_emoji_the_face_has_is_not_reported_when_a_colour_font_draws_it() {
    figcraft_text::scan_system_fonts();
    let families = figcraft_text::load_font_bytes(epaint_default_fonts::NOTO_EMOJI_REGULAR.to_vec());
    let Some(family) = families.first() else { panic!("the monochrome emoji font loads") };
    let mut s = Session::new();
    named_text(&mut s, "😀", family);
    assert!(fallback_chars(s.doc().unwrap()).found.is_empty(), "{:?}", fallback_chars(s.doc().unwrap()));
}
