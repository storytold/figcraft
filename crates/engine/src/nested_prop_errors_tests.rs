//! A wrong value inside a nested `node.set` property (an effect, a paint, a gradient stop) is
//! refused with its path, the value given and the form it takes; unambiguous forms are read.

use figcraft_color::PaintKind;
use figcraft_doc::{Effect, EffectKind, TextAlignV};
use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;

fn make(s: &mut Session, p: Value) -> figcraft_doc::NodeId {
    id_of(&s.execute("node.create", &p).unwrap()["id"]).unwrap()
}

fn refused(s: &mut Session, id: figcraft_doc::NodeId, props: Value) -> String {
    s.execute("node.set", &json!({"ids": [id], "props": props})).unwrap_err().to_string()
}

#[test]
fn an_offset_as_x_y_and_center_as_middle_are_read() {
    let mut s = Session::new();
    let r = make(&mut s, json!({"type": "rectangle"}));
    let shadow = json!({"type": "dropShadow", "offset": {"x": 0, "y": 4}, "radius": 10, "color": "#00000033"});
    s.execute("node.set", &json!({"ids": [r], "props": {"effects": [shadow]}})).unwrap();
    let EffectKind::DropShadow(sh) = &s.doc().unwrap().node(r).unwrap().effects[0].kind else { panic!() };
    assert_eq!(sh.offset, (0.0, 4.0));
    s.execute("effect.set", &json!({"ids": [r], "index": 0, "effect": {"type": "dropShadow", "offset": {"x": 2, "y": 6}}})).unwrap();
    let EffectKind::DropShadow(sh) = &s.doc().unwrap().node(r).unwrap().effects[0].kind else { panic!() };
    assert_eq!(sh.offset, (2.0, 6.0));

    let t = make(&mut s, json!({"type": "text", "text": "Hi"}));
    s.execute("node.set", &json!({"ids": [t], "props": {"textAlignVertical": "center"}})).unwrap();
    let figcraft_doc::NodeKind::Text(text) = &s.doc().unwrap().node(t).unwrap().kind else { panic!() };
    assert_eq!(text.align_v, TextAlignV::Middle);
}

#[test]
fn a_wrong_nested_value_names_its_path_the_value_and_the_form() {
    let mut s = Session::new();
    let r = make(&mut s, json!({"type": "rectangle"}));
    let shadow = |k: &str, v: Value| json!([{"type": "dropShadow"}, {"type": "dropShadow", k: v}]);
    for (props, path, value, form) in [
        (json!({"effects": shadow("offset", json!({"x": "a", "y": 4}))}), "effects[1].offset", r#"{"x":"a","y":4} (an object)"#, "[0.0,4.0]"),
        (json!({"effects": shadow("radius", json!("big"))}), "effects[1].radius", r#""big" (a string)"#, "4.0"),
        (json!({"effects": shadow("radius", json!({"x": 0, "y": 4}))}), "effects[1].radius", r#"{"x":0,"y":4} (an object)"#, "like 4.0"),
        (json!({"effects": [{"type": "shader", "pattern": "code", "source": 7}]}), "effects[0].source", "7 (a number)", "like \"x\""),
        (
            json!({"effects": [{"type": "shader", "pattern": "code", "params": 7}]}),
            "effects[0].params",
            "7 (a number)",
            r#"like [{"name":"speed","value":2}]"#,
        ),
        (json!({"fills": [{"r": 0, "g": "red", "b": 0}]}), "fills[0].g", r#""red" (a string)"#, "like 0.0"),
        (json!({"fills": [{"type": "image", "image": "abc", "alt": 7}]}), "fills[0].alt", "7 (a number)", "like \"text\""),
        (json!({"effects": shadow("color", json!(5))}), "effects[1].color", "5 (a number)", "\"#00000040\""),
        (json!({"effects": [{"type": "shadow"}]}), "effects[0].type", r#""shadow" (a string)"#, "dropShadow, innerShadow"),
        (json!({"effects": {"type": "dropShadow"}}), "effects", "(an object)", "[{\"type\": \"dropShadow\""),
        (json!({"fills": ["#FF0000", 7]}), "fills[1]", "7 (a number)", "\"#FF0000\""),
        (json!({"fills": [{"type": "solid", "color": "reddish"}]}), "fills[0].color", r#""reddish" (a string)"#, "\"#000000\""),
        (json!({"fills": [{"type": "linearGradient", "stops": ["#FF0000", 42]}]}), "fills[0].stops[1]", "42 (a number)", "\"position\""),
        (json!({"fills": [{"type": "linearGradient", "stops": "red"}]}), "fills[0].stops", r#""red" (a string)"#, "[\"#FF0000\""),
        (
            json!({"strokes": [{"type": "radialGradient", "stops": ["#FF0000"], "from": "left"}]}),
            "strokes[0].from",
            r#""left" (a string)"#,
            "[0.5,0.0]",
        ),
        (json!({"strokes": [{"type": "plaid"}]}), "strokes[0].type", r#""plaid" (a string)"#, "linearGradient"),
        (json!({"effects": [{"type": "noise", "sizeY": "wide"}]}), "effects[0].sizeY", r#""wide" (a string)"#, "like 1.0"),
        (json!({"fills": [{"type": "image", "image": 3}]}), "fills[0].image", "3 (a number)", "like \"hash of a stored image\""),
        (json!({"strokes": [{"type": "pattern", "source": "tile"}]}), "strokes[0].source", r#""tile" (a string)"#, "like 1"),
        (json!({"fills": [{"type": "solid", "color": "#FF0000", "showInExport": "no"}]}), "fills[0].showInExport", r#""no" (a string)"#, "like true"),
        (
            json!({"fills": [{"type": "linearGradient", "stops": [{"position": "half", "color": "#FF0000"}]}]}),
            "fills[0].stops[0].position",
            r#""half" (a string)"#,
            "like 0.5",
        ),
        (
            json!({"fills": [{"type": "linearGradient", "stops": [{"position": 0, "color": 9}]}]}),
            "fills[0].stops[0].color",
            "9 (a number)",
            "like \"#FF0000\"",
        ),
        (json!({"fills": [{"type": "fooGradient", "stops": ["#FF0000"]}]}), "fills[0].type", r#""fooGradient" (a string)"#, "radialGradient"),
    ] {
        let e = refused(&mut s, r, props.clone());
        assert!(e.contains(&format!("{path}: got")) && e.contains(value) && e.contains(form), "{props}: {e}");
    }
    assert!(s.doc().unwrap().node(r).unwrap().effects.is_empty(), "nothing refused is stored");

    let t = make(&mut s, json!({"type": "text", "text": "Hi"}));
    let e = refused(&mut s, t, json!({"textAlignVertical": "centre"}));
    assert!(e.contains(r#""centre" (a string)"#) && e.contains("middle"), "{e}");
}

/// The value an error suggests, put in place of the rejected one alone, is taken.
#[test]
fn the_value_an_error_suggests_is_taken() {
    let mut s = Session::new();
    let r = make(&mut s, json!({"type": "rectangle"}));
    let blur = |start: Value| json!({"type": "layerBlur", "blurType": "progressive", "startOffset": start, "endOffset": [0.5, 1]});
    s.execute("effect.add", &json!({"ids": [r], "effect": blur(json!([0.5, 0]))})).unwrap();
    // (command, params, the object holding the rejected key, the key, the path the error names);
    // the code shader last, as the effect checked below.
    for (cmd, params, path, key, at) in [
        ("effect.set", json!({"index": 0, "effect": blur(json!("left"))}), "/effect", "startOffset", "effect.startOffset"),
        (
            "node.set",
            json!({"props": {"fills": [{"type": "image", "image": "abc", "scale_mode": "tile", "tile_transform": 7}]}}),
            "/props/fills/0",
            "tile_transform",
            "fills[0].tile_transform",
        ),
        (
            "node.set",
            json!({"props": {"strokes": [{"type": "image", "image": "abc", "rendition": 7}]}}),
            "/props/strokes/0",
            "rendition",
            "strokes[0].rendition",
        ),
        ("node.set", json!({"props": {"effects": [{"type": "noise", "anchor": 7}]}}), "/props/effects/0", "anchor", "effects[0].anchor"),
        (
            "node.set",
            json!({"props": {"effects": [{"type": "shader", "pattern": "code", "source": 7}]}}),
            "/props/effects/0",
            "source",
            "effects[0].source",
        ),
    ] {
        take_suggestion(&mut s, r, cmd, params, path, key, at);
    }
    let node = s.doc().unwrap().node(r).unwrap();
    let EffectKind::Shader(sh) = &node.effects[0].kind else { panic!() };
    assert!(matches!(sh.code(), Some(Ok(_))), "the suggested shader code compiles: {:?}", sh.code().map(|c| c.err()));
    let PaintKind::Image(fill) = &node.fills[0].kind else { panic!() };
    assert_eq!(fill.tile_transform, figcraft_color::IDENTITY6, "the suggested tile transform places the tile as it is");
    let PaintKind::Image(stroke) = &node.strokes[0].kind else { panic!() };
    let rendition = stroke.rendition.as_ref().expect("the suggested rendition is stored");
    assert!(!rendition.original.is_empty() && !rendition.image.is_empty(), "{rendition:?}");
}

/// Runs `cmd` on `id`, expects an error naming `at`, puts the value it suggests under `key` of the
/// object at `path` and runs it again; returns the suggested value.
fn take_suggestion(s: &mut Session, id: figcraft_doc::NodeId, cmd: &str, mut params: Value, path: &str, key: &str, at: &str) -> Value {
    params["ids"] = json!([id]);
    let e = s.execute(cmd, &params).unwrap_err().to_string();
    assert!(e.contains(&format!("{at}: got")), "{params}: {e}");
    let like = &e[e.find("expected a value like ").unwrap_or_else(|| panic!("{params}: {e}")) + 22..];
    let example: Value = serde_json::Deserializer::from_str(like).into_iter().next().unwrap().unwrap();
    params.pointer_mut(path).unwrap()[key] = example.clone();
    s.execute(cmd, &params).unwrap_or_else(|e| panic!("{params}: {e}"));
    example
}

#[test]
fn an_image_paints_video_and_filters_errors_suggest_what_it_reads() {
    let mut s = Session::new();
    let r = make(&mut s, json!({"type": "rectangle"}));
    let image = |k: &str, v: Value| json!({"props": {"fills": [{"type": "image", "image": "abc", k: v}]}});
    let shown = take_suggestion(&mut s, r, "node.set", image("video", json!(7)), "/props/fills/0", "video", "fills[0].video");
    let PaintKind::Image(fill) = &s.doc().unwrap().node(r).unwrap().fills[0].kind else { panic!() };
    let stored = json!({"autoplay": fill.video.autoplay, "loop": fill.video.looping, "muted": fill.video.muted});
    assert_eq!(shown, stored, "the suggested playback options are what is stored");
    assert_ne!(fill.video, Default::default(), "the suggestion shows options that change playback");

    let filters = json!({"contrast": 0.5, "exposure": 0, "highlights": 0, "shadows": "high"});
    let e = refused(&mut s, r, image("filters", filters.clone())["props"].clone());
    assert!(e.contains(r#"fills[0].filters.shadows: got "high" (a string)"#), "{e}");
    let shown = take_suggestion(&mut s, r, "node.set", image("filters", filters), "/props/fills/0/filters", "shadows", "fills[0].filters.shadows");
    assert!(shown.is_number(), "{shown}");
    let PaintKind::Image(fill) = &s.doc().unwrap().node(r).unwrap().fills[0].kind else { panic!() };
    assert_eq!(fill.filters.contrast, 0.5, "the other adjustments stay as given");
}

/// The parameter text of `node.set` shows a complete effect of every type, and each one reads.
#[test]
fn node_set_documents_one_working_effect_per_type() {
    let keys = crate::cmd::props::KEYS;
    let mut s = Session::new();
    let r = make(&mut s, json!({"type": "rectangle"}));
    for (_, ty) in Effect::TYPES {
        let at = keys.find(&format!("{{\"type\": \"{ty}\"")).unwrap_or_else(|| panic!("no {ty} example"));
        let example: Value = serde_json::Deserializer::from_str(&keys[at..]).into_iter().next().unwrap().unwrap();
        s.execute("node.set", &json!({"ids": [r], "props": {"effects": [example]}})).unwrap_or_else(|e| panic!("{ty}: {e}"));
    }
}
