//! Typography section of the Design panel: font family (searchable, previewed, recent first),
//! style, size (with common sizes), line height, letter spacing, paragraph spacing, resizing,
//! alignment, and the Type settings popover (decoration, case, lists, indent, truncation, OpenType
//! features and variable font axes). Character edits apply to the selected characters or, at a
//! caret in mixed text, to its style run. Other character edits apply to whole layers. Differing
//! values show "Mixed".

use std::sync::Arc;

use egui::{Align2, Color32, CornerRadius, Id, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use figcraft_doc::{
    DecorationLength, Document, LeadingTrim, LetterSpacing, LineHeight, ListStyle, NodeId, NodeKind, TextAlignH, TextAlignV, TextAutoResize,
    TextCase, TextData, TextDecoration, TextDirection, TextStyle, VariableType, WordBreak, trim_num,
};
use serde_json::{Value, json};

use crate::FigApp;
use crate::i18n::{tr, tr_noop, trf};
use crate::icons::{self, Icon};
use crate::right::{common, menu_item, menu_popup, row};
use crate::theme::{Tokens, regular, semibold};
use crate::widgets::{self, FIELD_H, FieldEdit, Lead};

mod axes;
mod fields;
mod glyphs;
mod picker;
mod spacing;

use fields::{font_rows, paragraph_rows};
pub(crate) use picker::{font_picker, installed_font_picker};
pub(crate) use spacing::{letter_spacing_of, line_height_of, parse_letter_spacing, parse_line_height};

/// Font sizes offered by the size dropdown.
const SIZES: [f64; 15] = [10.0, 11.0, 12.0, 13.0, 14.0, 16.0, 20.0, 24.0, 32.0, 36.0, 40.0, 48.0, 64.0, 96.0, 128.0];

/// OpenType features offered in Type settings ▸ Details: (tag, label, on by default in fonts).
const FEATURES: [(&str, &str, bool); 12] = [
    ("liga", tr_noop("Standard ligatures"), true),
    ("calt", tr_noop("Contextual alternates"), true),
    ("tnum", tr_noop("Tabular numbers"), false),
    ("frac", tr_noop("Fractions"), false),
    ("case", tr_noop("Case-sensitive forms"), false),
    ("zero", tr_noop("Slashed zero"), false),
    ("ss01", tr_noop("Stylistic set 1"), false),
    ("ss02", tr_noop("Stylistic set 2"), false),
    ("ss03", tr_noop("Stylistic set 3"), false),
    ("ss04", tr_noop("Stylistic set 4"), false),
    ("ss05", tr_noop("Stylistic set 5"), false),
    ("smcp", tr_noop("Small capitals"), false),
];

/// Further features Details lists only where the fonts have them (see [`more_features`]): (tags
/// one toggle sets together, label, on by default in fonts).
const MORE_FEATURES: [(&[&str], &str, bool); 9] = [
    (&["kern"], tr_noop("Kerning"), true),
    (&["cpsp"], tr_noop("Capital spacing"), false),
    // Small capitals for the lower case and from the capitals: every letter.
    (&["smcp", "c2sc"], tr_noop("All small caps"), false),
    (&["onum"], tr_noop("Old-style figures"), false),
    (&["lnum"], tr_noop("Lining figures"), false),
    (&["pnum"], tr_noop("Proportional figures"), false),
    (&["dlig"], tr_noop("Discretionary ligatures"), false),
    (&["swsh"], tr_noop("Swashes"), false),
    (&["ordn"], tr_noop("Ordinals"), false),
];

/// Every (family, style) any run of the text layers `ids` uses, once each. `text.setFeatures`
/// changes whole layers, so a feature is offered only when all of these fonts have it, even while
/// a range is selected.
fn layer_fonts(doc: &Document, ids: &[NodeId]) -> Vec<(String, String)> {
    let mut fonts: Vec<_> = ids
        .iter()
        .filter_map(|id| doc.node(*id)?.kind.text())
        .flat_map(|t| t.spans().into_iter().map(|(_, _, s)| (s.font_family.clone(), s.font_style.clone())))
        .collect();
    fonts.sort_unstable();
    fonts.dedup();
    fonts
}

/// One Details toggle: the tags it sets together, its label, and whether fonts apply it by default.
type FeatureRow = (Vec<String>, String, bool);

/// The Details rows after [`FEATURES`] whose tags all pass `offered`: [`MORE_FEATURES`], then
/// stylistic sets 6–20 and character variants 1–99.
fn more_features(offered: impl Fn(&str) -> bool) -> Vec<FeatureRow> {
    let fixed = MORE_FEATURES
        .iter()
        .filter(|f| f.0.iter().all(|t| offered(t)))
        .map(|&(tags, label, on)| (tags.iter().map(|t| (*t).to_owned()).collect(), tr(label).to_owned(), on));
    let numbered = [("ss", 6..=20u8, tr_noop("Stylistic set {n}")), ("cv", 1..=99, tr_noop("Character variant {n}"))]
        .into_iter()
        .flat_map(|(prefix, range, label)| range.map(move |n| (format!("{prefix}{n:02}"), n, label)))
        .filter(|(tag, ..)| offered(tag))
        .map(|(tag, n, label)| (vec![tag], trf(label, &[("n", &n)]), false));
    fixed.chain(numbered).collect()
}

/// Shown for differing values (translated where shown: `tr(MIXED)`).
const MIXED: &str = tr_noop("Mixed");

/// The Type settings tabs (Variable only for variable fonts).
const TABS: [&str; 3] = [tr_noop("Basics"), tr_noop("Details"), tr_noop("Variable")];

/// The value shared by every style, or None when they differ.
fn uniform<T: PartialEq + Clone>(styles: &[TextStyle], f: impl Fn(&TextStyle) -> T) -> Option<T> {
    let mut it = styles.iter();
    let first = f(it.next()?);
    if it.all(|s| f(s) == first) { Some(first) } else { None }
}

/// The character styles the panel shows: the edited range's spans, else every span of every
/// selected text layer.
pub(crate) fn target_styles(doc: &Document, ids: &[NodeId], range: Option<(NodeId, usize, usize)>) -> Vec<TextStyle> {
    let mut out: Vec<TextStyle> = Vec::new();
    let mut push = |s: &TextStyle| {
        if !out.contains(s) {
            out.push(s.clone());
        }
    };
    for id in ids {
        let Some(t) = doc.node(*id).and_then(|n| n.kind.text()) else { continue };
        match range {
            Some((rid, a, b)) if rid == *id && a == b => push(t.style_at(a.saturating_sub(1))),
            Some((rid, a, b)) if rid == *id && a < b => {
                for (s, e, st) in t.spans() {
                    if s < b && e > a {
                        push(st);
                    }
                }
            }
            _ => {
                for (_, _, st) in t.spans() {
                    push(st);
                }
            }
        }
    }
    out
}

#[derive(Clone, Copy)]
struct CaretRange {
    caret: (u64, usize),
    pass: u64,
    drag: Option<Id>,
    bounds: (NodeId, usize, usize),
}

/// Resolve a caret once for the inspector pass. During a drag the run can merge with
/// its neighbour, so keep its original bounds through the release frame.
pub(crate) fn formatting_range(app: &FigApp, ui: &Ui) -> Option<(NodeId, usize, usize)> {
    use figcraft_engine::textedit;
    let selected @ (_, a, b) = textedit::selected_range(&app.session)?;
    if a != b {
        return Some(selected);
    }
    let ctx = ui.ctx();
    let key = Id::unique(("caret_formatting_range", ctx.viewport_id()));
    let caret = (app.session.ds().ok()?.text_edit.as_ref()?.editing_session, a);
    let pass = ctx.cumulative_pass_nr();
    let drag = ctx.dragged_id().or_else(|| ctx.drag_stopped_id());
    if let Some(held) = ctx.data(|d| d.get_temp::<CaretRange>(key))
        && caret == held.caret
        && (pass == held.pass || (drag.is_some() && drag == held.drag && ctx.drag_started_id().is_none()))
    {
        return Some(held.bounds);
    }
    let bounds = textedit::styling_range(&app.session)?;
    ctx.data_mut(|d| d.insert_temp(key, CaretRange { caret, pass, drag, bounds }));
    Some(bounds)
}

pub fn typography(app: &mut FigApp, ui: &mut Ui, doc: &Document, sel: &[NodeId]) {
    let ids: Vec<NodeId> = sel.iter().copied().filter(|i| matches!(doc.node(*i).map(|n| &n.kind), Some(NodeKind::Text(_)))).collect();
    if ids.is_empty() {
        return;
    }
    // While editing a range, character edits apply to it.
    let range = formatting_range(app, ui);
    let editing = range.is_some();
    let styles = target_styles(doc, &ids, range);
    let apply_style = |app: &mut FigApp, key: &str, v: Value| commit_text(app, &ids, range, json!({ key: v }));

    let hdr =
        widgets::section_header(ui, tr("Typography"), &[(Icon::Variable, tr("Apply variable to text")), (Icon::Styles, tr("Text styles"))], false);
    if hdr == Some(0) {
        crate::variable_ui::open_at_pointer(ui, &ids, "characters", VariableType::String);
    }
    if hdr == Some(1) {
        crate::style_picker::open(app, ui, &ids, crate::style_picker::StyleSlot::Text);
    }
    crate::variable_ui::bound_row(app, ui, &ids, "characters", VariableType::String, Lead::Icon(Icon::Text, tr("Text")), f32::INFINITY);
    // A text style: its chip stands for the font rows (they show again when the chars differ).
    crate::style_picker::chip(app, ui, doc, &ids, crate::style_picker::StyleSlot::Text);
    if editing || styles.len() > 1 || !matches!(crate::style_picker::text_link(app, doc, &ids), Some(Some(_))) {
        font_rows(app, ui, &ids, &styles, editing, &apply_style);
    }
    paragraph_rows(app, ui, doc, &ids, &styles, &apply_style);
    path_row(app, ui, doc, sel, &ids);
}

/// Text on a path: where the text starts, which side it runs on, and taking it off the path; or,
/// with a text and a path selected, putting the text on the path.
fn path_row(app: &mut FigApp, ui: &mut Ui, doc: &Document, sel: &[NodeId], ids: &[NodeId]) {
    let paths: Option<Vec<(f64, bool)>> =
        ids.iter().map(|i| doc.node(*i).and_then(|n| n.kind.text()).and_then(|t| t.path.as_ref()).map(|p| (p.start(), p.flip))).collect();
    let Some(paths) = paths else {
        let other = sel.iter().find(|i| !ids.contains(i)).and_then(|i| doc.node(*i));
        if ids.len() == 1 && sel.len() == 2 && other.is_some_and(|n| figcraft_doc::geometry::stroke_geometry(n).is_some()) {
            row(ui, 32.0, |ui| {
                if widgets::button(ui, tr("Put text on path"), false, true).clicked() {
                    app.run("text.onPath", json!({ "ids": sel }));
                }
            });
        }
        return;
    };
    let start = paths.first().map(|p| p.0).filter(|s| paths.iter().all(|p| p.0 == *s));
    let flip = paths.iter().all(|p| p.1);
    row(ui, 32.0, |ui| {
        let lead = Lead::Icon(Icon::Pen, tr("Start on path"));
        match widgets::number_field(ui, Id::unique("ty_path_start"), lead, start.map(|s| s * 100.0), "%", 96.0, 1.0) {
            Some(FieldEdit::Set(v)) => {
                app.run("text.pathOptions", json!({"ids": ids, "start": v / 100.0}));
            }
            Some(FieldEdit::Scrub(v, done)) => live(app, "Start on path", "text.pathOptions", json!({"ids": ids, "start": v / 100.0}), done),
            None => {}
        }
        if icons::button(ui, Icon::FlipV, 24.0, flip, tr("Flip text to the other side")).clicked() {
            app.run("text.pathOptions", json!({"ids": ids, "flip": !flip}));
        }
        if icons::button(ui, Icon::Detach, 24.0, false, tr("Remove text from path")).clicked() {
            app.run("text.removeFromPath", json!({ "ids": ids }));
        }
    });
}

/// Set character `props` on the selected chars of the text being edited, else on whole layers
/// (through `node.set`, which records overrides inside instances). Paragraph spacing is always
/// the whole layer's: `text.style` doesn't take it.
pub(crate) fn commit_text(app: &mut FigApp, ids: &[NodeId], range: Option<(NodeId, usize, usize)>, props: Value) {
    match range {
        Some((_, a, b)) if a != b && props.get("paragraphSpacing").is_none() => {
            app.run("text.style", text_style_params(ids, range, props));
        }
        _ => app.set_props(ids, props),
    }
}

/// `text.style` params for `props` on the selected chars of the text being edited, else on the
/// whole of every layer in `ids` (previews; commits go through [`commit_text`]).
pub(crate) fn text_style_params(ids: &[NodeId], range: Option<(NodeId, usize, usize)>, mut props: Value) -> Value {
    match range {
        Some((id, a, b)) if a != b => {
            props["id"] = json!(id);
            props["start"] = json!(a);
            props["end"] = json!(b);
        }
        _ => props["ids"] = json!(ids),
    }
    props
}

/// Run `cmd` as a live preview while scrubbing; the gesture becomes one undo step when `done`.
/// (While text is edited, run commands directly: the editing session already groups undo.)
pub(crate) fn live(app: &mut FigApp, label: &str, cmd: &str, params: Value, done: bool) {
    let _ = app.session.begin_interaction(label);
    if let Err(e) = app.session.execute(cmd, &params) {
        app.toast_engine(&e);
    }
    if done {
        let _ = app.session.commit_interaction();
    }
}

/// A Type settings row: a label, then `add` with the rest of the width. A label wider than its
/// column (French, say) narrows the field rather than the row outgrowing the popover, which then
/// widened every frame (#1029).
pub(crate) fn field_row<R>(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui, f32) -> R) -> R {
    let t = Tokens::get(ui.ctx());
    ui.horizontal(|ui| {
        ui.add_sized(vec2(110.0, FIELD_H), crate::controls::Caption::new(egui::RichText::new(label).font(regular(11.0)).color(t.text)));
        add(ui, ui.available_width())
    })
    .inner
}

#[cfg(test)]
mod variable_tests {
    use egui::{Event, Modifiers, PointerButton, Pos2, RawInput};
    use figcraft_doc::{TextPosition, WrapStyle};
    use figcraft_engine::Session;

    use super::*;
    use crate::NoServices;

    /// The Typography section and the variable picker, drawn for a selected text layer (Inter
    /// Regular) in a file with the string variables "Heading font" and "Heading weight" and the
    /// number variable "Heading size".
    struct Panel {
        app: FigApp,
        ctx: egui::Context,
        time: f64,
        text: NodeId,
        /// The AccessKit nodes of the last frame.
        nodes: Vec<egui::accesskit::Node>,
    }

    impl Panel {
        fn new() -> Self {
            let mut s = Session::new();
            let text = NodeId(s.execute("text.create", &json!({"text": "Title"})).unwrap()["id"].as_u64().unwrap());
            s.execute("variable.createCollection", &json!({"name": "Type", "modes": ["Base"]})).unwrap();
            for (name, ty, value) in
                [("Heading font", "string", json!("Inter")), ("Heading weight", "string", json!("Bold")), ("Heading size", "number", json!(32))]
            {
                s.execute("variable.create", &json!({"collection": "Type", "name": name, "type": ty, "values": {"Base": value}})).unwrap();
            }
            s.execute("select.set", &json!({ "ids": [text] })).unwrap();
            let mut p = Self { app: FigApp::new(s, Box::new(NoServices)), ctx: egui::Context::default(), time: 0.0, text, nodes: Vec::new() };
            p.ctx.enable_accesskit();
            crate::theme::install_fonts(&p.ctx, false, 0);
            crate::theme::apply(&p.ctx, Tokens::light());
            for _ in 0..3 {
                p.frame(vec![]);
            }
            p
        }

        /// One frame with `events`; the texts drawn, with their centers.
        fn frame(&mut self, events: Vec<Event>) -> Vec<(String, Pos2)> {
            fn walk(shape: &egui::Shape, out: &mut Vec<(String, Pos2)>) {
                match shape {
                    egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.pos + t.galley.size() / 2.0)),
                    egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                    _ => {}
                }
            }
            self.time += 1.0 / 60.0;
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(280.0, 600.0))),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let mut out = self.ctx.run_ui(input, |ui| {
                let ds = self.app.session.ds().unwrap();
                let doc = ds.doc.clone();
                let sel = ds.selection.clone();
                typography(&mut self.app, ui, &doc, &sel);
                crate::variable_ui::picker(&mut self.app, ui.ctx());
            });
            out.textures_delta.clear();
            if let Some(update) = out.platform_output.accesskit_update.take() {
                self.nodes = update.nodes.into_iter().map(|(_, n)| n).collect();
            }
            let mut texts = Vec::new();
            for c in out.shapes {
                walk(&c.shape, &mut texts);
            }
            texts
        }

        /// Hover `p`, then press and release there; the texts drawn after.
        fn click(&mut self, p: Pos2) -> Vec<(String, Pos2)> {
            self.frame(vec![Event::PointerMoved(p)]);
            for pressed in [true, false] {
                self.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]);
            }
            self.frame(vec![])
        }

        /// The name of the variable `field` of the text layer is bound to.
        fn bound_to(&self, field: &str) -> Option<String> {
            let doc = self.app.session.doc().unwrap();
            doc.node(self.text).unwrap().bound.get(field).and_then(|v| doc.variables.get_by_id(v)).map(|v| v.name.clone())
        }
    }

    fn at(texts: &[(String, Pos2)], s: &str) -> Pos2 {
        texts
            .iter()
            .find(|(t, _)| t == s)
            .map(|(_, p)| *p)
            .unwrap_or_else(|| panic!("no text {s:?} in {:?}", texts.iter().map(|t| &t.0).collect::<Vec<_>>()))
    }

    #[test]
    fn mixed_heading_shows_shared_leading_and_the_carets_named_style_and_size() {
        let mut p = Panel::new();
        for (name, size, start, end) in [("Heading large", 64, 0, 2), ("Heading small", 32, 2, 5)] {
            p.app.session.execute("style.create", &json!({"type":"text","name":name,"value":{"fontSize":size,"lineHeight":"150%"}})).unwrap();
            p.app.session.execute("style.apply", &json!({"ids":[p.text],"style":name,"start":start,"end":end})).unwrap();
        }
        let mixed = p.frame(vec![]);
        assert!(shows(&mixed, "Mixed") && shows(&mixed, "150%"), "{mixed:?}");
        figcraft_engine::textedit::begin(&mut p.app.session, p.text, Some(1), false).unwrap();
        for (caret, name, size) in [(1, "Heading large", "64"), (4, "Heading small", "32")] {
            figcraft_engine::textedit::set_caret(&mut p.app.session, caret, false).unwrap();
            let shown = p.frame(vec![]);
            for value in [name, size, "150%"] {
                assert!(shows(&shown, value), "{shown:?}");
            }
        }
        let t = p.app.session.doc().unwrap().node(p.text).unwrap().kind.text().unwrap();
        let laid = figcraft_text::layout(t, None, None);
        if !laid.glyphs.is_empty() {
            assert_eq!(laid.lines.len(), 1);
            assert!(laid.glyphs.iter().any(|g| g.size == 64.0) && laid.glyphs.iter().any(|g| g.size == 32.0));
            assert!(laid.glyphs.iter().all(|g| (g.y - laid.lines[0].baseline).abs() < 1e-6));
        }
    }

    fn shows(texts: &[(String, Pos2)], s: &str) -> bool {
        texts.iter().any(|(t, _)| t == s)
    }

    #[test]
    fn font_family_and_style_menus_start_with_apply_variable() {
        let mut p = Panel::new();
        for (field, shown, name) in [("fontStyle", "Regular", "Heading weight"), ("fontFamily", "Inter", "Heading font")] {
            let texts = p.frame(vec![]);
            let texts = p.click(at(&texts, shown));
            let texts = p.click(at(&texts, "Apply variable"));
            assert!(crate::variable_ui::picker_open(&p.ctx), "{field}: the variable picker opens");
            assert!(shows(&texts, "Heading font") && shows(&texts, "Heading weight"), "{field} offers string variables");
            assert!(!shows(&texts, "Heading size"), "{field} offers no number variables");
            p.click(at(&texts, name));
            assert_eq!(p.bound_to(field).as_deref(), Some(name));
        }
        assert!(p.app.ui.last_error.is_none(), "{:?}", p.app.ui.last_error);
    }

    /// Asserts bound font family and style chips replace the dropdowns, a selected text range
    /// offers no variable binding, and detaching restores the last values.
    #[test]
    fn bound_font_family_and_style_show_their_variables_and_detach() {
        let mut p = Panel::new();
        let ids = vec![p.text];
        for (field, var) in [("fontFamily", "Heading font"), ("fontStyle", "Heading weight")] {
            p.app.run("variable.bind", json!({"ids": ids, "field": field, "variable": var}));
        }
        let texts = p.frame(vec![]);
        assert!(shows(&texts, "Heading font") && shows(&texts, "Heading weight"), "the chips are drawn in place of the dropdowns");
        assert!(!shows(&texts, "Inter"), "the family dropdown is not drawn");
        // While characters are selected in the text, the dropdowns show the values, with no Apply variable.
        figcraft_engine::textedit::begin(&mut p.app.session, p.text, Some(1), false).unwrap();
        figcraft_engine::textedit::set_caret(&mut p.app.session, 3, true).unwrap();
        let texts = p.frame(vec![]);
        let texts = p.click(at(&texts, "Inter"));
        assert!(!shows(&texts, "Apply variable"), "a selected range takes a font, not a variable");
        p.frame(vec![Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
        figcraft_engine::textedit::end(&mut p.app.session).unwrap();
        p.frame(vec![]);
        for field in ["fontFamily", "fontStyle"] {
            let rect = p.ctx.read_response(Id::unique(("bound_chip", field, &ids[..])).with("bound")).expect("the chip").rect;
            // The chip's detach button sits at its right end.
            p.click(Pos2::new(rect.max.x - 11.0, rect.center().y));
            assert_eq!(p.bound_to(field), None, "{field} is detached");
        }
        let texts = p.frame(vec![]);
        assert!(shows(&texts, "Inter") && shows(&texts, "Bold"), "the dropdowns show the last values");
        assert!(p.app.ui.last_error.is_none(), "{:?}", p.app.ui.last_error);
    }

    /// The centre of the AccessKit node labelled `label` (a button, say).
    fn node_center(p: &Panel, label: &str) -> Pos2 {
        let n = p.nodes.iter().find(|n| n.label() == Some(label)).unwrap_or_else(|| panic!("no node {label:?}"));
        let r = n.bounds().expect("bounds");
        Pos2::new(((r.x0 + r.x1) / 2.0) as f32, ((r.y0 + r.y1) / 2.0) as f32)
    }

    const WRAP: [&str; 3] = [
        "Auto: as many words as fit on each line",
        "Balance: every line close to the same length",
        "Pretty: full lines, no one word alone on the last",
    ];

    /// The Wrap style buttons that are on, by short name.
    fn wrap_on(p: &Panel) -> Vec<&'static str> {
        let on = |label: &str| p.nodes.iter().find(|n| n.label() == Some(label)).unwrap_or_else(|| panic!("no node {label:?}")).toggled();
        ["Auto", "Balance", "Pretty"].into_iter().zip(WRAP).filter(|(_, l)| on(l) == Some(egui::accesskit::Toggled::True)).map(|(n, _)| n).collect()
    }

    /// The panel with the Type settings popover open, over two paragraphs.
    fn settings_panel() -> Panel {
        let mut p = Panel::new();
        p.app.session.execute("node.set", &json!({"id": p.text, "props": {"characters": "one\ntwo"}})).unwrap();
        p.frame(vec![]);
        let at = node_center(&p, "Type settings");
        p.click(at);
        p.frame(vec![]);
        p
    }

    #[test]
    fn wrap_style_control_follows_the_caret_paragraph() {
        // #1827: with the caret in one paragraph the control shows and sets that paragraph's style.
        let mut p = settings_panel();
        assert_eq!(wrap_on(&p), ["Auto"], "the layer's style when not editing");
        figcraft_engine::textedit::begin(&mut p.app.session, p.text, Some(5), false).unwrap();
        p.frame(vec![]);
        assert_eq!(wrap_on(&p), ["Auto"]);
        let at = node_center(&p, WRAP[1]);
        p.click(at);
        let td = |p: &Panel| p.app.session.doc().unwrap().node(p.text).unwrap().kind.text().unwrap().clone();
        assert_eq!((td(&p).para_wrap_style(0), td(&p).para_wrap_style(1)), (WrapStyle::Auto, WrapStyle::Balance), "only the caret's paragraph");
        assert_eq!(td(&p).wrap_style, WrapStyle::Auto);
        assert_eq!(wrap_on(&p), ["Balance"], "the control shows the paragraph's value");
        figcraft_engine::textedit::set_caret(&mut p.app.session, 1, false).unwrap();
        p.frame(vec![]);
        assert_eq!(wrap_on(&p), ["Auto"], "another paragraph shows its own");
        assert!(p.app.ui.last_error.is_none(), "{:?}", p.app.ui.last_error);
    }

    #[test]
    fn wrap_style_control_has_nothing_active_for_mixed_paragraphs() {
        let mut p = settings_panel();
        figcraft_engine::textedit::begin(&mut p.app.session, p.text, Some(5), false).unwrap();
        p.frame(vec![]);
        let at = node_center(&p, WRAP[2]);
        p.click(at);
        assert_eq!(wrap_on(&p), ["Pretty"]);
        // A selection across both paragraphs, which differ: none is on.
        figcraft_engine::textedit::set_caret(&mut p.app.session, 1, false).unwrap();
        figcraft_engine::textedit::set_caret(&mut p.app.session, 6, true).unwrap();
        p.frame(vec![]);
        assert!(wrap_on(&p).is_empty(), "{:?}", wrap_on(&p));
        // Choosing one sets both paragraphs.
        let at = node_center(&p, WRAP[1]);
        p.click(at);
        assert_eq!(wrap_on(&p), ["Balance"]);
        let t = p.app.session.doc().unwrap().node(p.text).unwrap().kind.text().unwrap().clone();
        assert_eq!((t.para_wrap_style(0), t.para_wrap_style(1)), (WrapStyle::Balance, WrapStyle::Balance));
    }

    #[test]
    fn details_position_sets_superscript_subscript_or_neither() {
        // #2338: Type settings ▸ Details ▸ Position, for the selected layer, then for the selected
        // chars while editing.
        let mut p = settings_panel();
        let basics = p.nodes.iter().find(|n| n.role() == egui::accesskit::Role::Tab && n.label() == Some("Basics")).expect("the Basics tab");
        assert_eq!((basics.is_selected(), basics.value()), (Some(true), None));
        let tab = p.nodes.iter().find(|n| n.role() == egui::accesskit::Role::Tab && n.label() == Some("Details")).expect("the Details tab");
        assert_eq!((tab.is_selected(), tab.value()), (Some(false), None));
        let r = tab.bounds().expect("bounds");
        p.click(Pos2::new(((r.x0 + r.x1) / 2.0) as f32, ((r.y0 + r.y1) / 2.0) as f32));
        p.frame(vec![]);
        let on = |p: &Panel| {
            let toggled = |l: &str| p.nodes.iter().find(|n| n.label() == Some(l)).and_then(|n| n.toggled());
            ["None", "Superscript", "Subscript"].into_iter().filter(|l| toggled(l) == Some(egui::accesskit::Toggled::True)).collect::<Vec<_>>()
        };
        let positions = |p: &Panel| {
            let t = p.app.session.doc().unwrap().node(p.text).unwrap().kind.text().unwrap().clone();
            t.spans().into_iter().map(|(a, b, st)| (a, b, t.position_of(st))).collect::<Vec<_>>()
        };
        assert_eq!(on(&p), ["None"]);
        for (label, want) in [("Superscript", TextPosition::Superscript), ("Subscript", TextPosition::Subscript), ("None", TextPosition::None)] {
            let at = node_center(&p, label);
            p.click(at);
            p.frame(vec![]);
            assert_eq!(positions(&p), [(0, 7, want)], "{label}");
            assert_eq!(on(&p), [label]);
        }
        // While editing, the selected chars ("two") and nothing else.
        figcraft_engine::textedit::begin(&mut p.app.session, p.text, Some(4), false).unwrap();
        figcraft_engine::textedit::set_caret(&mut p.app.session, 7, true).unwrap();
        p.frame(vec![]);
        let at = node_center(&p, "Superscript");
        p.click(at);
        assert_eq!(positions(&p), [(0, 4, TextPosition::None), (4, 7, TextPosition::Superscript)]);
        assert_eq!(on(&p), ["Superscript"], "the control shows the selected chars' position");
        figcraft_engine::textedit::set_caret(&mut p.app.session, 0, false).unwrap();
        figcraft_engine::textedit::set_caret(&mut p.app.session, 7, true).unwrap();
        p.frame(vec![]);
        assert!(on(&p).is_empty(), "chars that differ: {:?}", on(&p));
        assert!(p.app.ui.last_error.is_none(), "{:?}", p.app.ui.last_error);
    }
}

#[cfg(test)]
mod feature_tests {
    use super::*;

    #[test]
    fn further_features_list_only_what_the_font_has() {
        let tags = |has: &[&str]| more_features(|tag| has.contains(&tag)).into_iter().map(|r| r.0.join(" ")).collect::<Vec<_>>();
        assert_eq!(tags(&["onum", "ss12", "cv07"]), ["onum", "ss12", "cv07"]);
        // All small caps needs both of its features.
        assert!(tags(&["c2sc"]).is_empty());
        assert_eq!(tags(&["smcp", "c2sc"]), ["smcp c2sc"]);
        let rows = more_features(|tag| tag == "ss12");
        assert!(rows.iter().all(|r| !r.1.contains('{')), "numbered labels are filled in: {rows:?}");
    }

    /// Features change whole layers: the fonts that decide what is offered are every run's of every
    /// selected layer, whatever range is selected, and follow a font change.
    #[test]
    fn offered_features_come_from_every_run_of_the_layers() {
        let mut s = figcraft_engine::Session::new();
        let id = |v: Value| NodeId(v["id"].as_u64().unwrap());
        let mixed = id(s.execute("text.create", &json!({"text": "Hello world", "props": {"fontFamily": "Face A"}})).unwrap());
        s.execute("text.style", &json!({"id": mixed.0, "start": 0, "end": 5, "fontFamily": "Face B"})).unwrap();
        let other = id(s.execute("text.create", &json!({"text": "Other", "props": {"fontFamily": "Face C"}})).unwrap());
        let families = |s: &figcraft_engine::Session, ids: &[NodeId]| layer_fonts(s.doc().unwrap(), ids).into_iter().map(|f| f.0).collect::<Vec<_>>();
        assert_eq!(families(&s, &[mixed]), ["Face A", "Face B"]);
        assert_eq!(families(&s, &[mixed, other]), ["Face A", "Face B", "Face C"]);
        s.execute("node.set", &json!({"ids": [other.0], "props": {"fontFamily": "Face D"}})).unwrap();
        assert_eq!(families(&s, &[other]), ["Face D"], "a font change replaces the font offered from");
    }
}
