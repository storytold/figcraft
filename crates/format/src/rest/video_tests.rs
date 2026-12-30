//! REST import of video triggers (`ON_MEDIA_END`, `ON_MEDIA_HIT`) and video actions
//! (`UPDATE_MEDIA_RUNTIME`). Fixtures are synthetic, written by hand from the published schema
//! (`mediaHitTime`; `destinationId`, `mediaAction`, `amountToSkip`, `newTimestamp`).

use super::proto_variable_tests::at;
use super::*;
use figcraft_doc::proto::{Action, Trigger, VideoOp};
use serde_json::json;

/// The image all video layers name, which resolves to a short movie.
const CLIP: &str = "clip-ref";
/// An image that is a picture, not a video.
const STILL: &str = "still-ref";

fn images(r: &str) -> Option<Vec<u8>> {
    match r {
        CLIP => crate::video::test_clip(&[30, 220, 120]),
        STILL => {
            let img = image::RgbaImage::from_pixel(3, 2, image::Rgba([0, 0, 255, 255]));
            let mut out = Vec::new();
            img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).ok()?;
            Some(out)
        }
        _ => None,
    }
}

fn rect(id: &str, name: &str, image: &str, interactions: Value) -> Value {
    json!({"id": id, "name": name, "type": "RECTANGLE", "relativeTransform": at(10.0, 10.0), "size": {"x": 64, "y": 64},
           "fills": [{"type": "IMAGE", "imageRef": image, "scaleMode": "FILL"}], "interactions": interactions})
}

/// A screen holding video layer "Video" with `interactions`, video layer "Other", and "Picture",
/// whose image fill is a still picture.
fn file(interactions: Value) -> Value {
    json!({"name": "Videos", "document": {"id": "0:0", "type": "DOCUMENT", "children": [
        {"id": "0:1", "name": "Page", "type": "CANVAS", "children": [
            {"id": "1:1", "name": "Screen", "type": "FRAME", "relativeTransform": at(0.0, 0.0), "size": {"x": 300, "y": 400}, "children": [
                rect("1:2", "Video", CLIP, interactions),
                rect("1:3", "Other", CLIP, json!([])),
                rect("1:4", "Picture", STILL, json!([]))
            ]}
        ]}
    ]}})
}

fn import_video(interactions: Value) -> (Document, Vec<String>) {
    import_with(&file(interactions), None, &images).unwrap()
}

fn layer(doc: &Document, name: &str) -> NodeId {
    doc.nodes().find(|n| n.name == name).unwrap_or_else(|| panic!("no layer {name}")).id
}

/// The interactions of layer "Video".
fn interactions(doc: &Document) -> Vec<figcraft_doc::proto::Interaction> {
    doc.node(layer(doc, "Video")).unwrap().interactions.clone()
}

fn not_skipped(warnings: &[String]) {
    assert!(!warnings.iter().any(|w| w.contains("video") || w.contains("media") || w.contains("not supported")), "{warnings:?}");
}

fn has(warnings: &[String], s: &str) -> bool {
    warnings.iter().any(|w| w.contains(s))
}

#[test]
fn video_triggers_import_on_the_video_layer() {
    let back = json!([{"type": "BACK"}]);
    let (doc, warnings) = import_video(json!([
        {"trigger": {"type": "ON_MEDIA_END"}, "actions": back},
        {"trigger": {"type": "ON_MEDIA_HIT", "mediaHitTime": 2.5}, "actions": back},
        {"trigger": {"type": "ON_MEDIA_HIT", "mediaHitTime": 0}, "actions": back}
    ]));
    not_skipped(&warnings);
    let triggers: Vec<Trigger> = interactions(&doc).into_iter().map(|i| i.trigger).collect();
    assert_eq!(triggers, [Trigger::AfterVideoEnds, Trigger::VideoTime { secs: 2.5 }, Trigger::VideoTime { secs: 0.0 }]);
}

#[test]
fn each_media_action_imports_as_its_video_operation() {
    // (media action, extra fields, operation, seconds)
    let cases = [
        ("PLAY", json!({}), VideoOp::Play, 0.0),
        ("PAUSE", json!({}), VideoOp::Pause, 0.0),
        ("TOGGLE_PLAY_PAUSE", json!({}), VideoOp::PlayPause, 0.0),
        ("MUTE", json!({}), VideoOp::Mute, 0.0),
        ("UNMUTE", json!({}), VideoOp::Unmute, 0.0),
        ("TOGGLE_MUTE_UNMUTE", json!({}), VideoOp::MuteUnmute, 0.0),
        ("SKIP_FORWARD", json!({"amountToSkip": 5}), VideoOp::SkipForward, 5.0),
        ("SKIP_BACKWARD", json!({"amountToSkip": 2.5}), VideoOp::SkipBackward, 2.5),
        ("SKIP_TO", json!({"newTimestamp": 12.25, "amountToSkip": 3}), VideoOp::SkipTo, 12.25),
    ];
    for (media, extra, op, secs) in cases {
        let mut action = json!({"type": "UPDATE_MEDIA_RUNTIME", "destinationId": "1:3", "mediaAction": media});
        action.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let (doc, warnings) = import_video(json!([{"trigger": {"type": "ON_CLICK"}, "actions": [action]}]));
        not_skipped(&warnings);
        let its = interactions(&doc);
        assert_eq!(its.len(), 1, "{media}: {warnings:?}");
        assert_eq!(its[0].actions, [Action::Video { dest: layer(&doc, "Other"), op, secs }], "{media}");
    }
}

#[test]
fn a_video_action_without_a_destination_plays_its_own_layer() {
    // No `destinationId` at all.
    let action = json!({"type": "UPDATE_MEDIA_RUNTIME", "mediaAction": "PAUSE"});
    let (doc, warnings) = import_video(json!([{"trigger": {"type": "ON_MEDIA_HIT", "mediaHitTime": 1}, "actions": [action]}]));
    not_skipped(&warnings);
    assert_eq!(interactions(&doc)[0].actions, [Action::Video { dest: layer(&doc, "Video"), op: VideoOp::Pause, secs: 0.0 }]);
    // `destinationId: null`, as the API writes it.
    let action = json!({"type": "UPDATE_MEDIA_RUNTIME", "destinationId": null, "mediaAction": "PLAY"});
    let (doc, warnings) = import_video(json!([{"trigger": {"type": "ON_CLICK"}, "actions": [action]}]));
    not_skipped(&warnings);
    assert_eq!(interactions(&doc)[0].actions, [Action::Video { dest: layer(&doc, "Video"), op: VideoOp::Play, secs: 0.0 }]);
}

#[test]
fn video_actions_in_a_conditional_import_too() {
    let action = json!({"type": "UPDATE_MEDIA_RUNTIME", "destinationId": "1:3", "mediaAction": "SKIP_TO", "newTimestamp": 1});
    let (doc, warnings) = import_video(json!([{"trigger": {"type": "ON_CLICK"}, "actions": [
        {"type": "CONDITIONAL", "conditionalBlocks": [{"actions": [action]}]}
    ]}]));
    not_skipped(&warnings);
    assert_eq!(interactions(&doc)[0].actions, [Action::Video { dest: layer(&doc, "Other"), op: VideoOp::SkipTo, secs: 1.0 }]);
}

#[test]
fn what_cant_be_mapped_is_skipped_with_a_warning() {
    let video = |fields: Value| {
        let mut a = json!({"type": "UPDATE_MEDIA_RUNTIME"});
        a.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
        json!([{"trigger": {"type": "ON_CLICK"}, "actions": [a]}])
    };
    // (interactions, warning)
    let cases = [
        (video(json!({"mediaAction": "REWIND"})), "unknown mediaAction"),
        (video(json!({})), "unknown mediaAction"),
        (video(json!({"mediaAction": "PLAY", "destinationId": "9:9"})), "without a destination in the file"),
        (video(json!({"mediaAction": "PLAY", "destinationId": 7})), "without a destination in the file"),
        (video(json!({"mediaAction": "SKIP_FORWARD", "destinationId": "1:3"})), "amountToSkip"),
        (video(json!({"mediaAction": "SKIP_TO", "destinationId": "1:3", "amountToSkip": 2})), "newTimestamp"),
        (json!([{"trigger": {"type": "ON_MEDIA_HIT"}, "actions": [{"type": "BACK"}]}]), "mediaHitTime"),
        (json!([{"trigger": {"type": "ON_MEDIA_HIT", "mediaHitTime": "soon"}, "actions": [{"type": "BACK"}]}]), "mediaHitTime"),
        (json!([{"trigger": {"type": "ON_MEDIA_HIT", "mediaHitTime": -3}, "actions": [{"type": "BACK"}]}]), "mediaHitTime"),
    ];
    for (its, warning) in cases {
        let (doc, warnings) = import_video(its.clone());
        assert!(interactions(&doc).is_empty(), "{its}");
        assert!(has(&warnings, warning), "{its}: {warnings:?}");
    }
}

#[test]
fn video_interactions_on_layers_without_a_video_fill_are_kept_with_a_note() {
    const NOTE: &str = "on layers without a video fill were imported";
    // Actions aimed at a still picture and at a frame.
    for dest in ["1:4", "1:1"] {
        let action = json!({"type": "UPDATE_MEDIA_RUNTIME", "mediaAction": "PLAY", "destinationId": dest});
        let (doc, warnings) = import_video(json!([{"trigger": {"type": "ON_CLICK"}, "actions": [action]}]));
        assert_eq!(interactions(&doc).len(), 1, "{dest}");
        assert!(has(&warnings, NOTE), "{dest}: {warnings:?}");
    }
    // A video trigger on a layer without a video fill.
    let file = json!({"name": "Videos", "document": {"id": "0:0", "type": "DOCUMENT", "children": [
        {"id": "0:1", "name": "Page", "type": "CANVAS", "children": [
            rect("1:4", "Picture", STILL, json!([{"trigger": {"type": "ON_MEDIA_END"}, "actions": [{"type": "BACK"}]}]))
        ]}
    ]}});
    let (doc, warnings) = import_with(&file, None, &images).unwrap();
    assert_eq!(doc.node(layer(&doc, "Picture")).unwrap().interactions[0].trigger, Trigger::AfterVideoEnds);
    assert!(has(&warnings, NOTE), "{warnings:?}");
}

#[test]
fn seconds_are_kept_within_a_day() {
    let (doc, _) = import_video(json!([
        {"trigger": {"type": "ON_MEDIA_HIT", "mediaHitTime": 1e9}, "actions": [
            {"type": "UPDATE_MEDIA_RUNTIME", "mediaAction": "SKIP_TO", "newTimestamp": 1e12}
        ]}
    ]));
    let its = interactions(&doc);
    let day = figcraft_doc::proto::MAX_VIDEO_SECS;
    assert_eq!(its[0].trigger, Trigger::VideoTime { secs: day });
    assert_eq!(its[0].actions, [Action::Video { dest: layer(&doc, "Video"), op: VideoOp::SkipTo, secs: day }]);
}
