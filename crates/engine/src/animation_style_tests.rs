//! Animation styles through the session: made from a Motion clip, applied to other clips, followed
//! by them when edited, and brought into another file from a library.

use figcraft_doc::anim::motion::{Clip, ClipKind, Ease};
use figcraft_doc::{NodeId, StyleKind};
use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    match s.execute(cmd, &p) {
        Ok(v) => v,
        Err(e) => panic!("{cmd} {p}: {e}"),
    }
}

/// A rectangle with one clip of `kind`; its id and the clip's.
fn animated(s: &mut Session, x: i32, kind: &str) -> (NodeId, u64) {
    let id = id_of(&ex(s, "shape.rectangle", json!({"x": x, "y": 0, "width": 40, "height": 40}))["id"]).unwrap();
    let clip = ex(s, "motion.clip", json!({"ids": [id.0], "kind": kind}))["clips"][0]["id"].as_u64().unwrap();
    (id, clip)
}

fn clip(s: &Session, id: NodeId) -> Clip {
    s.doc().unwrap().node(id).unwrap().motion.clips[0].clone()
}

/// A clip of `id` with its timing and easing changed from the defaults.
fn tune(s: &mut Session, id: NodeId, clip_id: u64, duration: u32, ease: Ease) {
    let mut c = clip(s, id);
    (c.duration_ms, c.delay_ms, c.easing) = (duration, 120, ease);
    ex(s, "motion.clipUpdate", json!({"node": id.0, "id": clip_id, "clip": c}));
}

#[test]
fn a_style_from_a_clip_applies_to_others_and_they_follow_its_edits() {
    let mut s = Session::new();
    let (a, ca) = animated(&mut s, 0, "Scale");
    let (b, cb) = animated(&mut s, 100, "Position");
    let (c, _) = animated(&mut s, 200, "Opacity");
    tune(&mut s, a, ca, 800, Ease::spring_with(0.6, Default::default(), 2.0));
    let style = ex(&mut s, "style.create", json!({"type": "animation", "name": "Pop", "from": a.0, "clip": ca}))["id"].as_str().unwrap().to_string();
    assert_eq!(clip(&s, a).style.as_deref(), Some(style.as_str()), "the source clip links");

    // Applied to one clip, and through `motion.clipUpdate` to another: each takes the kind, timing
    // and spring, and a clip that changes kind starts from that kind's own direction and amount.
    ex(&mut s, "style.apply", json!({"ids": [b.0], "style": "Pop", "clip": cb}));
    ex(&mut s, "motion.clipUpdate", json!({"node": c.0, "id": 0, "style": style}));
    let source = clip(&s, a).style_values();
    for id in [b, c] {
        let got = clip(&s, id);
        assert_eq!((got.style_values(), got.style.as_deref()), (source, Some(style.as_str())));
        assert_eq!(got.amount, ClipKind::Scale.default_amount());
    }
    // A new clip can start from the style.
    let made = ex(&mut s, "motion.clip", json!({"ids": [c.0], "style": "Pop", "time": 50}))["clips"][0]["id"].as_u64().unwrap();
    let new = s.doc().unwrap().node(c).unwrap().motion.clip(made as u32).cloned().unwrap();
    assert_eq!(new.style_values(), source, "the style's delay wins over `time`");

    // Editing the style changes every clip using it.
    let edited = json!({"kind": "Rotation", "duration_ms": 300, "delay_ms": 0, "easing": "EaseInOut"});
    ex(&mut s, "style.update", json!({"style": style, "value": edited}));
    for id in [a, b, c] {
        let got = clip(&s, id);
        assert_eq!((got.kind, got.duration_ms, got.easing), (ClipKind::Rotation, 300, Ease::EaseInOut), "layer {}", id.0);
    }

    // A clip edited away from the style unlinks, and no longer follows it.
    tune(&mut s, b, cb, 999, Ease::Linear);
    assert_eq!(clip(&s, b).style, None);
    ex(&mut s, "style.update", json!({"style": style, "value": {"kind": "Opacity", "duration_ms": 400}}));
    assert_eq!(clip(&s, b).duration_ms, 999);
    assert_eq!(clip(&s, a).kind, ClipKind::Opacity);

    // Detaching keeps the values; deleting the style unlinks what still uses it.
    ex(&mut s, "style.detach", json!({"ids": [a.0], "which": "animation"}));
    assert_eq!((clip(&s, a).style, clip(&s, a).duration_ms), (None, 400));
    ex(&mut s, "style.delete", json!({"style": style}));
    assert!(s.doc().unwrap().nodes().all(|n| n.motion.clip_styles().next().is_none()));
}

#[test]
fn animation_styles_are_refused_where_they_do_not_fit() {
    let mut s = Session::new();
    let (a, _) = animated(&mut s, 0, "Scale");
    let still = id_of(&ex(&mut s, "shape.rectangle", json!({"x": 100, "y": 0, "width": 10, "height": 10}))["id"]).unwrap();
    assert!(s.execute("style.create", &json!({"type": "animation", "name": "None", "from": still.0})).is_err(), "a layer without clips");
    assert!(s.execute("style.create", &json!({"type": "animation", "name": "Bad", "value": {"kind": "Wobble"}})).is_err());
    ex(&mut s, "style.create", json!({"type": "animation", "name": "Pop", "from": a.0}));
    assert!(s.execute("style.apply", &json!({"ids": [still.0], "style": "Pop"})).is_err(), "no clips to take it");
    assert!(s.execute("style.apply", &json!({"ids": [a.0], "style": "Pop", "clip": 7})).is_err(), "no such clip");
    ex(&mut s, "effect.add", json!({"ids": [still.0], "type": "dropShadow"}));
    ex(&mut s, "style.create", json!({"type": "effect", "name": "Shadow", "from": still.0}));
    assert!(s.execute("motion.clipUpdate", &json!({"node": a.0, "id": 0, "style": "Shadow"})).is_err(), "not an animation style");
    assert!(s.execute("motion.clip", &json!({"ids": [a.0], "style": "Shadow"})).is_err());
}

/// A library file at `path` publishing the animation style "Pop" with `duration` and `ease`;
/// returns its id.
fn pop_library(path: &str, duration: u32, ease: Ease) -> String {
    let mut lib = Session::new();
    let (a, ca) = animated(&mut lib, 0, "Scale");
    tune(&mut lib, a, ca, duration, ease);
    ex(&mut lib, "style.create", json!({"type": "animation", "name": "Pop", "from": a.0}));
    let id = ex(&mut lib, "library.publish", json!({}))["id"].as_str().unwrap().to_string();
    ex(&mut lib, "file.saveAs", json!({"path": path}));
    id
}

#[test]
fn swapping_libraries_moves_clips_to_the_other_style_already_in_the_file() {
    let dir = std::env::temp_dir().join(format!("figcraft-animstyle-swap-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = |n: &str| dir.join(n).to_string_lossy().into_owned();
    let from = pop_library(&path("a.figcraft"), 300, Ease::EaseIn);
    let to = pop_library(&path("b.figcraft"), 900, Ease::Linear);
    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": path("a.figcraft")}));
    ex(&mut s, "library.add", json!({"path": path("b.figcraft")}));
    let (a, ca) = animated(&mut s, 0, "Opacity");
    let (b, cb) = animated(&mut s, 100, "Opacity");
    ex(&mut s, "library.applyStyle", json!({"library": from, "style": "Pop", "ids": [a.0], "clip": ca}));
    // B's style is already in the file, so the swap imports nothing new.
    let theirs = ex(&mut s, "library.applyStyle", json!({"library": to, "style": "Pop", "ids": [b.0], "clip": cb}))["style"].clone();
    ex(&mut s, "library.swap", json!({"from": from, "to": to}));
    let got = clip(&s, a);
    assert_eq!(got.style.as_deref(), theirs.as_str(), "linked to B's style");
    assert_eq!((got.duration_ms, got.easing), (900, Ease::Linear), "and showing its values");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn redefining_an_animation_style_from_a_missing_clip_is_refused() {
    let mut s = Session::new();
    let (a, _) = animated(&mut s, 0, "Scale");
    let still = id_of(&ex(&mut s, "shape.rectangle", json!({"x": 100, "y": 0, "width": 10, "height": 10}))["id"]).unwrap();
    ex(&mut s, "style.create", json!({"type": "animation", "name": "Pop", "from": a.0}));
    let before = s.doc().unwrap().style("Pop").cloned();
    for p in [json!({"style": "Pop", "from": a.0, "clip": 9}), json!({"style": "Pop", "from": still.0}), json!({"style": "Pop", "from": 999_999})] {
        assert!(s.execute("style.update", &p).is_err(), "{p}");
    }
    assert_eq!(s.doc().unwrap().style("Pop").cloned(), before, "the style stays as it was");
}

#[test]
fn a_library_animation_style_comes_into_another_file_and_follows_updates() {
    let dir = std::env::temp_dir().join(format!("figcraft-animstyle-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("motion.figcraft").to_string_lossy().into_owned();
    let mut lib = Session::new();
    let (a, ca) = animated(&mut lib, 0, "Size");
    tune(&mut lib, a, ca, 650, Ease::EaseOutBack);
    ex(&mut lib, "style.create", json!({"type": "animation", "name": "Motion/Grow", "from": a.0}));
    let lid = ex(&mut lib, "library.publish", json!({}))["id"].as_str().unwrap().to_string();
    ex(&mut lib, "file.saveAs", json!({"path": path}));

    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": path}));
    let (b, cb) = animated(&mut s, 0, "Opacity");
    let local = ex(&mut s, "library.applyStyle", json!({"library": lid, "style": "Motion/Grow", "ids": [b.0], "clip": cb}))["style"]
        .as_str()
        .unwrap()
        .to_string();
    let got = clip(&s, b);
    assert_eq!((got.kind, got.duration_ms, got.easing), (ClipKind::Size, 650, Ease::EaseOutBack));
    assert_eq!(got.style.as_deref(), Some(local.as_str()));
    assert!(s.execute("style.update", &json!({"style": local, "value": {"kind": "Scale"}})).is_err(), "a library style is read-only");

    // The library edits the style and publishes again; accepting the update moves the clip.
    ex(&mut lib, "style.update", json!({"style": "Motion/Grow", "value": {"kind": "Size", "duration_ms": 900, "easing": "Linear"}}));
    ex(&mut lib, "library.publish", json!({}));
    ex(&mut lib, "file.save", json!({}));
    ex(&mut s, "library.acceptUpdates", json!({}));
    let got = clip(&s, b);
    assert_eq!((got.duration_ms, got.easing, got.style.as_deref()), (900, Ease::Linear, Some(local.as_str())));
    let copied = s.doc().unwrap().style(&local).map(|st| st.kind.clone());
    assert!(matches!(copied, Some(StyleKind::Animation { animation }) if animation.duration_ms == 900));
    let _ = std::fs::remove_dir_all(&dir);
}
