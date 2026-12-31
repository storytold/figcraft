//! The clip window's Style row: a menu of this file's animation styles, then each enabled
//! library's published ones, each playing its kind, timing and easing on a small sample shape.
//! Picking one links the open clip to it (a library's is copied in, linked); Detach style unlinks
//! the clip and keeps its values.

use crate::controls::EditorUi as _;
use egui::{Color32, CornerRadius, Painter, Rect, RichText, Shape, Ui, pos2, vec2};
use figcraft_doc::anim::motion::{Clip, ClipDirection, ClipKind, ClipMode, ClipStyle};
use figcraft_doc::{Document, NodeId, StyleKind};
use figcraft_engine::library;
use serde_json::json;

use crate::FigApp;
use crate::i18n::tr;
use crate::panels::right::{menu_item, menu_popup, menu_row};
use crate::theme::{Tokens, regular};
use crate::widgets;

/// The sample's box at the right of a menu row, and the shape inside it.
const BOX: egui::Vec2 = egui::vec2(40.0, 18.0);
const SHAPE: f32 = 8.0;
/// The pause after a preview settles, before it plays again.
const HOLD_MS: u32 = 600;

/// One style the menu offers.
pub(crate) struct Entry {
    name: String,
    /// The library's id and name; `None` for this file's own.
    library: Option<(String, String)>,
    /// The style's id, in this file or in its library.
    style: String,
    values: ClipStyle,
}

/// What the menu offers for one clip: the styles, which of them the clip uses, and the name its
/// Style row shows.
pub(crate) struct Styles {
    entries: Vec<Entry>,
    current: Option<usize>,
    linked: Option<String>,
}

/// What the menu picked.
pub(crate) enum Pick {
    Apply(usize),
    Detach,
}

/// The animation styles `clip` can take: this file's, then each enabled library's published ones.
pub(crate) fn styles(app: &FigApp, doc: &Document, clip: &Clip) -> Styles {
    let animation = |k: &StyleKind| match k {
        StyleKind::Animation { animation } => Some(*animation),
        _ => None,
    };
    let mut entries: Vec<Entry> = library::local_styles(doc)
        .filter_map(|s| Some(Entry { name: s.name.clone(), library: None, style: s.id.clone(), values: animation(&s.kind)? }))
        .collect();
    for (_, lib) in library::read_libraries(&app.session.libraries, doc) {
        let lib_ref = (lib.manifest.id.clone(), lib.manifest.name.clone());
        entries.extend(lib.doc.styles.iter().filter(|s| lib.manifest.style(&s.id).is_some_and(|x| x.published)).filter_map(|s| {
            // A style already copied in applies as that copy until its library's updates are
            // accepted, so the preview plays the copy's values.
            let copy = doc.libraries.styles.iter().find(|r| r.library == lib_ref.0 && r.key == s.id).and_then(|r| doc.style(&r.local));
            let values = copy.and_then(|c| animation(&c.kind)).or_else(|| animation(&s.kind))?;
            Some(Entry { name: s.name.clone(), library: Some(lib_ref.clone()), style: s.id.clone(), values })
        }));
    }
    let local = clip.style.as_deref();
    // A library style's copy is linked by its local id; the menu lists it by its library's.
    let key = local.map(|l| match doc.libraries.style_import(l) {
        Some(r) => (Some(r.library.as_str()), r.key.as_str()),
        None => (None, l),
    });
    let current = key.and_then(|(lib, id)| entries.iter().position(|e| e.library.as_ref().map(|l| l.0.as_str()) == lib && e.style == id));
    let linked = local.and_then(|l| doc.style(l)).map(|s| s.name.clone());
    Styles { entries, current, linked }
}

/// The sample shape `t_ms` into a preview of `style`: its offset (a fraction of the box's reach,
/// for Position), scale (Scale and Size), turn in degrees (Rotation) and opacity. The loop runs the
/// style's delay and duration, then holds the settled shape for a moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Pose {
    pub offset: f64,
    pub scale: (f64, f64),
    pub turn: f64,
    pub alpha: f64,
}

pub(crate) fn pose(style: &ClipStyle, t_ms: f64) -> Pose {
    // Position slides in from the left, which the wide box has room for.
    let mut c = Clip::new(style.kind, ClipMode::In).dir(ClipDirection::Left);
    c.take_style(style);
    let period = c.delay_ms.saturating_add(c.duration_ms).saturating_add(HOLD_MS) as f64;
    let v = c.value_at(t_ms.rem_euclid(period));
    let mut p = Pose { offset: 0.0, scale: (1.0, 1.0), turn: 0.0, alpha: 1.0 };
    match style.kind {
        ClipKind::Position => p.offset = v.x / (c.amount as f64).max(1.0),
        ClipKind::Scale | ClipKind::Size => p.scale = (v.x, v.y),
        ClipKind::Rotation => p.turn = v.x,
        ClipKind::Opacity => p.alpha = v.x.clamp(0.0, 1.0),
    }
    p
}

/// Draws the sample box at the end of `row` (the art area a menu row hands over) and the shape in
/// it at `t_ms`.
fn sample(painter: &Painter, row: Rect, style: &ClipStyle, t_ms: f64, col: Color32) {
    let t = Tokens::get(painter.ctx());
    let b = Rect::from_min_size(pos2(row.max.x - 8.0 - BOX.x, row.center().y - BOX.y / 2.0), BOX);
    painter.rect_filled(b, CornerRadius::same(3), t.field);
    let p = pose(style, t_ms);
    let reach = (BOX.x - SHAPE) / 2.0 - 2.0;
    let c = b.center() + vec2(p.offset as f32 * reach, 0.0);
    let (hx, hy) = (SHAPE / 2.0 * p.scale.0.max(0.0) as f32, SHAPE / 2.0 * p.scale.1.max(0.0) as f32);
    let (sin, cos) = (p.turn as f32).to_radians().sin_cos();
    let corners = [(-hx, -hy), (hx, -hy), (hx, hy), (-hx, hy)].map(|(x, y)| c + vec2(x * cos - y * sin, x * sin + y * cos));
    painter.add(Shape::convex_polygon(corners.to_vec(), col.gamma_multiply(p.alpha as f32), egui::Stroke::NONE));
}

/// The Style dropdown and its menu. `still` (reduced motion) shows each sample halfway through
/// instead of playing it.
pub(crate) fn dropdown(ui: &mut Ui, styles: &Styles, still: bool) -> Option<Pick> {
    let label = styles.linked.clone().unwrap_or_else(|| tr("None").to_string());
    let resp = widgets::dropdown(ui, &label, ui.available_width(), None);
    let mut pick = None;
    menu_popup(&resp).show(|ui| {
        let t = Tokens::get(ui.ctx());
        if styles.entries.is_empty() {
            ui.caption(RichText::new(tr("No styles yet.")).font(regular(11.0)).color(t.text_secondary));
        }
        let now = ui.input(|i| i.time) * 1000.0;
        let grouped = styles.entries.iter().any(|e| e.library.is_some());
        let mut group = None;
        for (i, e) in styles.entries.iter().enumerate() {
            let g = e.library.as_ref().map(|l| l.1.as_str());
            if grouped && (i == 0 || g != group) {
                ui.caption(RichText::new(g.unwrap_or(tr("This file"))).font(regular(10.0)).color(t.text_secondary));
            }
            group = g;
            let on = styles.current == Some(i);
            let at = if still { (e.values.delay_ms as f64) + e.values.duration_ms as f64 / 2.0 } else { now };
            let resp = menu_row(ui, &format!("{}{}", if on { "✓ " } else { "    " }, e.name), "", BOX.x + 8.0, |p, r, col| {
                sample(p, r, &e.values, at, col)
            });
            crate::a11y::menu_item(&resp, &e.name, &summary(&e.values), Some(on));
            if resp.clicked() {
                pick = Some(Pick::Apply(i));
                ui.close();
            }
        }
        if styles.linked.is_some() {
            ui.rule();
            if menu_item(ui, tr("Detach style"), "") {
                pick = Some(Pick::Detach);
                ui.close();
            }
        }
        if !still && !styles.entries.is_empty() {
            ui.ctx().request_repaint();
        }
    });
    pick
}

/// A style's values in words, for the screen reader: its kind, timing and easing.
fn summary(s: &ClipStyle) -> String {
    crate::i18n::trf(
        "{kind} · {duration} ms · delay {delay} ms · {easing}",
        &[("kind", &tr(s.kind.name())), ("duration", &s.duration_ms), ("delay", &s.delay_ms), ("easing", &tr(s.easing.name()))],
    )
}

/// Links clip `id` of `layer` to the picked style, or unlinks it: one undo step.
pub(crate) fn apply(app: &mut FigApp, layer: NodeId, id: u32, styles: &Styles, pick: Pick) {
    let (cmd, q) = match pick {
        Pick::Detach => ("motion.clipUpdate", json!({"node": layer.0, "id": id, "style": null})),
        Pick::Apply(i) => {
            let Some(e) = styles.entries.get(i) else { return };
            match &e.library {
                Some((lib, _)) => ("library.applyStyle", json!({"library": lib, "style": e.style, "ids": [layer.0], "clip": id})),
                None => ("motion.clipUpdate", json!({"node": layer.0, "id": id, "style": e.style})),
            }
        }
    };
    if app.session.begin_interaction("Apply style").is_ok() {
        app.run(cmd, q);
        let _ = app.session.commit_interaction();
    }
}

#[cfg(test)]
mod tests {
    use super::{Pick, apply, pose, styles};
    use figcraft_doc::NodeId;
    use figcraft_doc::anim::motion::{ClipKind, ClipStyle, Ease};
    use serde_json::json;

    fn style(kind: ClipKind, delay_ms: u32, duration_ms: u32, easing: Ease) -> ClipStyle {
        ClipStyle { kind, delay_ms, duration_ms, easing }
    }

    /// Each kind's sample moves during its duration, waits out its delay first, and settles on the
    /// shape at rest before the loop starts again.
    #[test]
    fn a_preview_plays_the_styles_timing() {
        let rest = pose(&style(ClipKind::Opacity, 0, 1, Ease::Linear), 10.0);
        for kind in ClipKind::ALL {
            let s = style(kind, 200, 400, Ease::Linear);
            assert_eq!(pose(&s, 0.0), pose(&s, 199.0), "{kind:?} waits out its delay");
            assert_ne!(pose(&s, 199.0), pose(&s, 400.0), "{kind:?} moves during its duration");
            assert_eq!(pose(&s, 600.0), rest, "{kind:?} settles at rest");
            assert_eq!(pose(&s, 0.0), pose(&s, 1200.0), "{kind:?} loops");
        }
        // A slower style is less far along at the same moment.
        let (fast, slow) = (style(ClipKind::Position, 0, 200, Ease::Linear), style(ClipKind::Position, 0, 800, Ease::Linear));
        assert!(pose(&fast, 100.0).offset > pose(&slow, 100.0).offset);
    }

    /// The easing shows: an ease-out sample is further along early on than a linear one, and a
    /// bouncy spring passes its resting place.
    #[test]
    fn a_preview_plays_the_styles_easing() {
        let at = |e: Ease, t: f64| pose(&style(ClipKind::Position, 0, 1000, e), t).offset;
        assert!(at(Ease::EaseOut, 300.0) > at(Ease::Linear, 300.0));
        assert!((0..1000).step_by(10).any(|t| at(Ease::SpringBouncy, t as f64) > 0.0), "the spring overshoots");
    }

    /// The menu lists the file's animation styles only, marks the one the clip uses, and picking
    /// another relinks the clip in one undo step.
    #[test]
    fn picking_a_style_applies_it_in_one_undo_step() {
        let mut s = figcraft_engine::Session::new();
        let layer = NodeId(s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 40, "height": 40})).unwrap()["id"].as_u64().unwrap());
        let cid = s.execute("motion.clip", &json!({"ids": [layer.0], "kind": "Scale"})).unwrap()["clips"][0]["id"].as_u64().unwrap() as u32;
        let value = |kind: &str, ms: u32| json!({"kind": kind, "duration_ms": ms, "delay_ms": 0, "easing": "Linear"});
        s.execute("style.create", &json!({"type": "animation", "name": "Pop", "value": value("Scale", 300)})).unwrap();
        s.execute("style.create", &json!({"type": "animation", "name": "Swing", "value": value("Rotation", 900)})).unwrap();
        let mut u = crate::layers_drag_tests::Ui::new(s);
        let clip = |u: &crate::layers_drag_tests::Ui| u.app.session.doc().unwrap().node(layer).unwrap().motion.clip(cid).cloned().unwrap();
        let before = clip(&u);
        let listed = |u: &crate::layers_drag_tests::Ui| {
            let doc = u.app.session.doc().unwrap().clone();
            styles(&u.app, &doc, &clip(u))
        };
        let menu = listed(&u);
        let names: Vec<&str> = menu.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["Pop", "Swing"]);
        assert!(menu.current.is_none() && menu.linked.is_none());

        apply(&mut u.app, layer, cid, &menu, Pick::Apply(1));
        let after = clip(&u);
        assert_eq!((after.kind, after.duration_ms), (ClipKind::Rotation, 900));
        let menu = listed(&u);
        assert_eq!((menu.current, menu.linked.as_deref()), (Some(1), Some("Swing")));

        u.app.session.undo().unwrap();
        assert_eq!(clip(&u), before, "one undo puts the clip back");

        for pick in [Pick::Apply(0), Pick::Detach] {
            let menu = listed(&u);
            apply(&mut u.app, layer, cid, &menu, pick);
        }
        let detached = clip(&u);
        assert!(detached.style.is_none() && detached.duration_ms == 300, "detach keeps the values");
    }

    fn press(u: &mut crate::layers_drag_tests::Ui, key: egui::Key) {
        let ev = |pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
        u.frame(vec![ev(true), ev(false)]);
    }

    /// Tab until the control named `name` has the keyboard; false when it never does.
    fn tab_to(u: &mut crate::layers_drag_tests::Ui, name: &str) -> bool {
        (0..80).any(|_| {
            press(u, egui::Key::Tab);
            crate::a11y::focused_name(&u.ctx) == name
        })
    }

    /// A library's published animation style is listed under the library, chosen from the clip
    /// window by the keyboard, applied in one undo step and marked as the clip's. Once copied in,
    /// it previews the copy's values, which it keeps applying after the library publishes a change.
    #[test]
    fn a_library_style_is_picked_by_keyboard_and_previews_what_applies() {
        let dir = std::env::temp_dir().join(format!("figcraft-motion-style-library-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).unwrap();
        let (library, file) = (dir.join("motion.figcraft"), dir.join("site.figcraft"));
        let value = |ms: u32| json!({"kind": "Scale", "duration_ms": ms, "delay_ms": 0, "easing": "Linear"});
        let mut publisher = figcraft_engine::Session::new();
        publisher.execute("style.create", &json!({"type": "animation", "name": "Lib pop", "value": value(300)})).unwrap();
        publisher.execute("library.publish", &json!({})).unwrap();
        publisher.execute("file.saveAs", &json!({"path": library})).unwrap();
        let mut site = figcraft_engine::Session::new();
        let layer = NodeId(site.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 40, "height": 40})).unwrap()["id"].as_u64().unwrap());
        let cid = site.execute("motion.clip", &json!({"ids": [layer.0], "kind": "Rotation"})).unwrap()["clips"][0]["id"].as_u64().unwrap() as u32;
        site.execute("library.add", &json!({"path": library})).unwrap();
        site.execute("file.saveAs", &json!({"path": file})).unwrap();

        let open = |file: &std::path::Path| {
            let mut s = figcraft_engine::Session::new();
            s.execute("file.open", &json!({"path": file})).unwrap();
            s.execute("select.set", &json!({"ids": [layer.0]})).unwrap();
            let mut u = crate::layers_drag_tests::Ui::new(s);
            crate::motion::set_open(&mut u.app, true);
            u
        };
        let clip = |u: &crate::layers_drag_tests::Ui| u.app.session.doc().unwrap().node(layer).unwrap().motion.clip(cid).cloned().unwrap();
        let listed = |u: &crate::layers_drag_tests::Ui| {
            let doc = u.app.session.doc().unwrap().clone();
            styles(&u.app, &doc, &clip(u))
        };
        let mut u = open(&file);
        let menu = listed(&u);
        let lib = menu.entries.iter().position(|e| e.name == "Lib pop").expect("the library's style is listed");
        assert!(menu.entries[lib].library.as_ref().is_some_and(|l| !l.1.is_empty()), "under its library");
        let before = clip(&u);

        // The clip window, then the keyboard alone: Tab to the Style dropdown, open it, Tab to the
        // library's style and pick it.
        u.app.ui.motion.clip_popover = Some((layer, cid));
        u.app.ui.motion.clip_just_opened = true;
        for _ in 0..3 {
            u.frame(vec![]);
        }
        // F6's move: the keyboard leaves the canvas (where Tab selects the next layer) for the panel.
        u.app.ui.nav.go(crate::a11y::Region::Properties);
        u.frame(vec![]);
        assert!(tab_to(&mut u, crate::i18n::tr("None")), "the Style dropdown takes the keyboard");
        press(&mut u, egui::Key::Enter);
        u.frame(vec![]);
        assert!(tab_to(&mut u, "Lib pop"), "the library's style takes the keyboard");
        press(&mut u, egui::Key::Enter);
        u.frame(vec![]);
        assert!(u.app.ui.last_error.is_none(), "{:?}", u.app.ui.last_error);
        let after = clip(&u);
        assert_eq!((after.kind, after.duration_ms), (ClipKind::Scale, 300));
        assert!(
            after.style.as_deref().is_some_and(|s| figcraft_engine::library::is_remote_style(u.app.session.doc().unwrap(), s)),
            "linked to the copy"
        );
        assert_eq!(listed(&u).current, Some(lib), "marked as the clip's");
        u.app.session.undo().unwrap();
        assert_eq!(clip(&u), before, "one undo takes the style back");
        u.app.session.redo().unwrap();
        u.app.session.execute("file.save", &json!({})).unwrap();

        // The library publishes a slower version; until it is accepted, the copy is what applies.
        publisher.execute("style.update", &json!({"style": "Lib pop", "value": value(900)})).unwrap();
        publisher.execute("library.publish", &json!({})).unwrap();
        publisher.execute("file.save", &json!({})).unwrap();
        let mut u = open(&file);
        let menu = listed(&u);
        let lib = menu.entries.iter().position(|e| e.name == "Lib pop").unwrap();
        assert_eq!(menu.entries[lib].values.duration_ms, 300, "the preview plays the copy");
        u.app.session.execute("motion.clipUpdate", &json!({"node": layer.0, "id": cid, "style": null})).unwrap();
        apply(&mut u.app, layer, cid, &menu, Pick::Apply(lib));
        assert_eq!(clip(&u).duration_ms, menu.entries[lib].values.duration_ms, "what applies is what played");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
