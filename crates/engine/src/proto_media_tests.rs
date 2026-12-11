//! Video triggers and actions, and a video fill's playback options: what the commands take and
//! refuse, and that the options are saved. The player's side is `ui-egui`'s `present/media_tests`.

use figcraft_color::{ImageScaleMode, Paint, PaintKind};
use figcraft_doc::NodeId;
use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

fn rect(s: &mut Session, x: f64) -> NodeId {
    id_of(&ex(s, "shape.rectangle", json!({"x": x, "y": 0, "width": 32, "height": 32}))["id"]).unwrap()
}

/// A session with a layer filled with a short video and a plain layer.
fn setup() -> (Session, NodeId, NodeId) {
    let mut s = Session::new();
    let (video, plain) = (rect(&mut s, 0.0), rect(&mut s, 100.0));
    let bytes = figcraft_format::video::test_clip(&[30, 220, 120]).unwrap();
    let doc = s.doc_mut().unwrap();
    let (hash, ..) = figcraft_format::add_image(doc, bytes).unwrap();
    doc.get_mut(video).unwrap().fills = vec![Paint::image(hash, ImageScaleMode::Fill)];
    (s, video, plain)
}

#[test]
fn video_triggers_and_actions_need_a_video_and_seconds_it_can_reach() {
    let (mut s, video, plain) = setup();
    let play = json!({"type": "video", "dest": video, "op": "play"});
    ex(&mut s, "proto.interaction.add", json!({"id": video, "trigger": {"type": "afterVideoEnds"}, "action": play}));
    ex(&mut s, "proto.interaction.add", json!({"id": plain, "action": {"type": "video", "dest": video, "op": "skipForward", "secs": 5}}));
    let refused = [
        ("a video trigger on a layer without a video", json!({"id": plain, "trigger": {"type": "afterVideoEnds"}, "action": play})),
        ("a time before the start", json!({"id": video, "trigger": {"type": "videoTime", "secs": -1}, "action": play})),
        ("a video action on a layer without a video", json!({"id": video, "action": {"type": "video", "dest": plain, "op": "pause"}})),
        ("a skip of negative seconds", json!({"id": video, "action": {"type": "video", "dest": video, "op": "skipBackward", "secs": -2}})),
        ("a skip past a day", json!({"id": video, "action": {"type": "video", "dest": video, "op": "skipTo", "secs": 1e9}})),
        ("an op that doesn't exist", json!({"id": video, "action": {"type": "video", "dest": video, "op": "rewind"}})),
    ];
    for (what, p) in refused {
        assert!(s.execute("proto.interaction.add", &p).is_err(), "{what} is refused");
    }
    // Editing an interaction onto a video trigger checks the layer too.
    assert!(s.execute("proto.interaction.set", &json!({"id": plain, "index": 0, "trigger": {"type": "videoTime", "secs": 1}})).is_err());
    assert!(
        s.execute("proto.action.set", &json!({"id": plain, "index": 0, "path": [0], "action": {"type": "video", "dest": plain, "op": "play"}}))
            .is_err()
    );
}

#[test]
fn playback_options_are_saved_and_say_no_sound_is_played() {
    let (mut s, video, plain) = setup();
    let first = ex(&mut s, "proto.videoPlayback", json!({"id": video}));
    assert_eq!((first["autoplay"].clone(), first["loop"].clone(), first["sound"].clone()), (json!(true), json!(true), json!(false)));
    let set = ex(&mut s, "proto.videoPlayback", json!({"id": video, "autoplay": false, "loop": false, "mute": false}));
    assert_eq!(set["sound"], json!(false), "unmuted still plays no sound, and says so");
    assert!(set["note"].as_str().is_some_and(|n| n.contains("without sound")));
    assert!(s.execute("proto.videoPlayback", &json!({"id": plain, "loop": false})).is_err(), "a layer without a video is refused");
    assert!(s.execute("proto.videoPlayback", &json!({"id": video, "loop": "sometimes"})).is_err());

    let text = figcraft_format::to_json(s.doc().unwrap()).unwrap().to_string();
    let (back, _) = figcraft_format::from_json(&text).unwrap();
    let PaintKind::Image(img) = &back.node(video).unwrap().fills[0].kind else { panic!("an image fill") };
    assert!(!img.video.autoplay && !img.video.looping && !img.video.muted, "the options survive a save: {:?}", img.video);
    // A file saved before the options existed (no `video` key) plays as it did: on, looping, muted.
    let old = text.replace(r#","video":{"autoplay":false,"loop":false,"muted":false}"#, "");
    assert_ne!(old, text, "the saved options are where this test expects them");
    let (old, _) = figcraft_format::from_json(&old).unwrap();
    let PaintKind::Image(img) = &old.node(video).unwrap().fills[0].kind else { panic!("an image fill") };
    assert!(img.video.autoplay && img.video.looping && img.video.muted);
}

#[test]
fn reading_playback_options_leaves_the_document_and_its_history_alone() {
    let (mut s, video, _) = setup();
    ex(&mut s, "proto.videoPlayback", json!({"id": video, "loop": false}));
    assert_eq!(ex(&mut s, "edit.undo", json!({}))["undone"], json!(true));
    let before: *const _ = s.doc().unwrap();
    let read = ex(&mut s, "proto.videoPlayback", json!({"id": video}));
    assert_eq!(read["loop"], json!(true), "it reads the options as they are");
    assert!(std::ptr::eq(before, s.doc().unwrap()), "a read keeps the same document");
    assert_eq!(ex(&mut s, "edit.redo", json!({}))["redone"], json!(true), "the redo is still there");
    assert_eq!(ex(&mut s, "proto.videoPlayback", json!({"id": video}))["loop"], json!(false));
    assert_eq!(ex(&mut s, "edit.undo", json!({}))["undone"], json!(true), "and reads added no undo step of their own");
    assert_eq!(ex(&mut s, "proto.videoPlayback", json!({"id": video}))["loop"], json!(true));
}

#[test]
fn inherited_video_actions_target_the_instance_not_the_component() {
    use figcraft_doc::proto::{Action, ConditionalBlock, Easing, Interaction, Transition, Trigger, VideoOp};

    let (mut s, comp_video, external_video) = setup();
    let bytes = figcraft_format::video::test_clip(&[200, 80, 40]).unwrap();
    let doc = s.doc_mut().unwrap();
    let (ext_hash, ..) = figcraft_format::add_image(doc, bytes).unwrap();
    doc.get_mut(external_video).unwrap().fills = vec![Paint::image(ext_hash, ImageScaleMode::Fill)];

    let comp = id_of(&ex(&mut s, "component.create", json!({"ids": [comp_video]}))["id"]).unwrap();
    let inst = id_of(&ex(&mut s, "instance.create", json!({"component": comp, "x": 200, "y": 0}))["id"]).unwrap();

    let mut doc = s.doc().unwrap().clone();
    doc.get_mut(comp).unwrap().interactions = vec![Interaction {
        trigger: Trigger::OnClick,
        actions: vec![
            Action::Video { dest: comp, op: VideoOp::Pause, secs: 0.0 },
            Action::Video { dest: external_video, op: VideoOp::Mute, secs: 0.0 },
            Action::Conditional {
                blocks: vec![ConditionalBlock { condition: None, actions: vec![Action::Video { dest: comp, op: VideoOp::Play, secs: 0.0 }] }],
            },
        ],
        transition: Transition::Instant,
        duration_ms: 0,
        easing: Easing::default(),
        delay_ms: 0,
        bound: Default::default(),
    }];
    crate::proto_run::play_interactions(&mut doc);

    let inherited = &doc.node(inst).unwrap().interactions[0].actions;
    assert_eq!(inherited[0], Action::Video { dest: inst, op: VideoOp::Pause, secs: 0.0 });
    assert_eq!(inherited[1], Action::Video { dest: external_video, op: VideoOp::Mute, secs: 0.0 });
    assert_eq!(
        inherited[2],
        Action::Conditional {
            blocks: vec![ConditionalBlock { condition: None, actions: vec![Action::Video { dest: inst, op: VideoOp::Play, secs: 0.0 }] }],
        }
    );
}

#[test]
fn inherited_video_actions_on_child_and_nested_instance_layers_remap_through_source_chains() {
    use figcraft_doc::proto::{Action, Easing, Interaction, Transition, Trigger, VideoOp};

    let (mut s, video_a, external_video) = setup();
    let bytes = figcraft_format::video::test_clip(&[200, 80, 40]).unwrap();
    let doc = s.doc_mut().unwrap();
    let (ext_hash, ..) = figcraft_format::add_image(doc, bytes).unwrap();
    doc.get_mut(external_video).unwrap().fills = vec![Paint::image(ext_hash, ImageScaleMode::Fill)];

    // Component A contains a child video layer `video_a` whose interaction targets itself
    // and an external video.
    let comp_a = id_of(&ex(&mut s, "component.create", json!({"ids": [video_a]}))["id"]).unwrap();
    // Place an instance of A inside Component B, then instantiate B.
    let inst_a_in_b = id_of(&ex(&mut s, "instance.create", json!({"component": comp_a, "x": 100, "y": 0}))["id"]).unwrap();
    let comp_b = id_of(&ex(&mut s, "component.create", json!({"ids": [inst_a_in_b]}))["id"]).unwrap();
    let inst_b = id_of(&ex(&mut s, "instance.create", json!({"component": comp_b, "x": 200, "y": 0}))["id"]).unwrap();

    // Put the interaction on `video_a` (and sync/propagate into B's copy and inst_b's nested copy).
    let interaction = Interaction {
        trigger: Trigger::OnClick,
        actions: vec![
            Action::Video { dest: video_a, op: VideoOp::Pause, secs: 0.0 },
            Action::Video { dest: external_video, op: VideoOp::Mute, secs: 0.0 },
        ],
        transition: Transition::Instant,
        duration_ms: 0,
        easing: Easing::default(),
        delay_ms: 0,
        bound: Default::default(),
    };
    let mut doc = s.doc().unwrap().clone();
    // Find V1 (inside inst_a_in_b) and V2 (inside inst_b) via source links.
    let v1 = doc.subtree(inst_a_in_b).into_iter().find(|id| doc.node(*id).and_then(|n| n.source) == Some(video_a)).unwrap();
    let v2 = doc.subtree(inst_b).into_iter().find(|id| doc.node(*id).and_then(|n| n.source) == Some(v1)).unwrap();
    for id in [video_a, v1, v2] {
        doc.get_mut(id).unwrap().interactions = vec![interaction.clone()];
    }

    crate::proto_run::play_interactions(&mut doc);

    // The component's own child keeps targeting itself; both instances remap to their own copy.
    assert_eq!(doc.node(video_a).unwrap().interactions[0].actions[0], Action::Video { dest: video_a, op: VideoOp::Pause, secs: 0.0 });
    assert_eq!(doc.node(v1).unwrap().interactions[0].actions[0], Action::Video { dest: v1, op: VideoOp::Pause, secs: 0.0 });
    assert_eq!(doc.node(v2).unwrap().interactions[0].actions[0], Action::Video { dest: v2, op: VideoOp::Pause, secs: 0.0 });
    assert_eq!(doc.node(v2).unwrap().interactions[0].actions[1], Action::Video { dest: external_video, op: VideoOp::Mute, secs: 0.0 });

    // An instance root's own authored interaction targeting the component's video is preserved.
    let mut own_doc = s.doc().unwrap().clone();
    own_doc.get_mut(inst_a_in_b).unwrap().interactions = vec![interaction.clone()];
    crate::proto_run::play_interactions(&mut own_doc);
    assert_eq!(own_doc.node(inst_a_in_b).unwrap().interactions[0].actions[0], Action::Video { dest: video_a, op: VideoOp::Pause, secs: 0.0 });

    // A child layer with an explicit `interactions` override also preserves its authored destination.
    let mut child_override_doc = s.doc().unwrap().clone();
    let v1_node = child_override_doc.get_mut(v1).unwrap();
    v1_node.interactions = vec![interaction];
    v1_node.overrides.insert("interactions".into());
    crate::proto_run::play_interactions(&mut child_override_doc);
    assert_eq!(child_override_doc.node(v1).unwrap().interactions[0].actions[0], Action::Video { dest: video_a, op: VideoOp::Pause, secs: 0.0 });
}
