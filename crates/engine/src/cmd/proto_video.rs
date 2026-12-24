//! Videos in prototypes: a video fill's playback options (autoplay, loop, mute), and the checks on
//! video triggers (after video ends, video reaches a time) and video actions (play, pause, mute,
//! skip). The player runs them on its own copy (`ui-egui`'s presenter).

use figcraft_color::{PaintKind, VideoPlayback};
use figcraft_doc::proto::{Action, MAX_VIDEO_SECS, Trigger};
use figcraft_doc::{Document, NodeId};
use serde_json::{Value, json};

use super::CommandSpec;
use crate::params::{bool_of, get, req_index, req_targets};
use crate::{Result, Session, bad, spec};

/// What every video answer says: FigCraft plays videos without sound (Mute is kept all the same).
pub const NO_SOUND: &str = "FigCraft plays videos without sound: Mute is saved, but nothing is heard either way";

pub fn specs() -> Vec<CommandSpec> {
    vec![spec!(
        "proto.videoPlayback",
        "Video playback options",
        "{ids?, index? (a fill's position among the layer's fills, as fill.* counts it: only that video fill), autoplay? bool (plays from when its frame shows; default true), loop? bool (starts over at its end, else stops on its last frame; default true), mute? bool (saved only: FigCraft plays videos without sound; default true)}  sets the presented prototype's playback of every video fill of the layers (each needs one), or with index only of the fill there (it must be a video fill); without options reads the first layer's first video fill (or the one at index) → {autoplay, loop, mute, sound: false, note}",
        true,
        playback
    )]
}

/// Where layer `id`'s video fills are among its fills (as the `fill.*` commands count them).
pub fn video_fills(doc: &Document, id: NodeId) -> Vec<usize> {
    let Some(n) = doc.node(id) else { return Vec::new() };
    n.fills
        .iter()
        .enumerate()
        .filter(|(_, p)| matches!(&p.kind, PaintKind::Image(img) if figcraft_render::images::is_video(&img.image, doc.images.get(&img.image))))
        .map(|(k, _)| k)
        .collect()
}

/// Whether layer `id` has a video fill.
pub fn has_video(doc: &Document, id: NodeId) -> bool {
    !video_fills(doc, id).is_empty()
}

/// A number of seconds a video trigger or action names: 0 up to a day.
fn check_secs(cmd: &str, secs: f64) -> Result<()> {
    if (0.0..=MAX_VIDEO_SECS).contains(&secs) { Ok(()) } else { Err(bad(cmd, format!("secs: seconds from 0 to {MAX_VIDEO_SECS}"))) }
}

/// A video trigger goes on a layer with a video fill, at a time it can reach.
pub(crate) fn check_trigger(cmd: &str, doc: &Document, id: NodeId, trigger: &Trigger) -> Result<()> {
    let secs = match trigger {
        Trigger::AfterVideoEnds => 0.0,
        Trigger::VideoTime { secs } => *secs,
        _ => return Ok(()),
    };
    check_secs(cmd, secs)?;
    if has_video(doc, id) { Ok(()) } else { Err(bad(cmd, format!("a video trigger needs a layer with a video fill; layer {id} has none"))) }
}

/// A video action plays a layer with a video fill, skipping a number of seconds it can.
pub(crate) fn check_action(cmd: &str, doc: &Document, a: &Action) -> Result<()> {
    let Action::Video { dest, secs, .. } = a else { return Ok(()) };
    check_secs(cmd, *secs)?;
    if has_video(doc, *dest) { Ok(()) } else { Err(bad(cmd, format!("a video action needs a layer with a video fill; layer {dest} has none"))) }
}

fn playback(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "proto.videoPlayback";
    let flag = |key: &str| -> Result<Option<bool>> {
        match get(p, key).filter(|v| !v.is_null()) {
            None => Ok(None),
            Some(v) => bool_of(v).map(Some).ok_or_else(|| bad(cmd, format!("{key}: true|false"))),
        }
    };
    let (autoplay, looping, mute) = (flag("autoplay")?, flag("loop")?, flag("mute")?);
    let index = match get(p, "index").filter(|v| !v.is_null()) {
        None => None,
        Some(_) => Some(req_index(cmd, p, "index")?),
    };
    let ids = req_targets(cmd, s, p)?;
    let doc = s.doc()?;
    // The video fills of each layer the options go to: all of them, or the one at `index`.
    let mut targets = Vec::with_capacity(ids.len());
    for i in ids {
        let videos = video_fills(doc, i);
        if videos.is_empty() {
            return Err(bad(cmd, format!("layer {i} has no video fill")));
        }
        let picked = match index {
            None => videos,
            Some(k) if videos.contains(&k) => vec![k],
            Some(k) => {
                let had = doc.node(i).map_or(0, |n| n.fills.len());
                let what = if k < had { format!("fill {k} of layer {i} isn't a video fill") } else { format!("layer {i} has no fill {k}") };
                return Err(bad(cmd, format!("index: {what}; its video fills are at {videos:?}")));
            }
        };
        targets.push((i, picked));
    }
    // Without options it only reads: the document stays as it is (no undo step, nothing to save).
    if autoplay.is_none() && looping.is_none() && mute.is_none() {
        let v = targets
            .first()
            .and_then(|(i, videos)| doc.node(*i)?.fills.get(*videos.first()?))
            .and_then(|p| match &p.kind {
                PaintKind::Image(img) => Some(img.video.clone()),
                _ => None,
            })
            .unwrap_or_default();
        return Ok(answer(&v));
    }
    let mut first = None;
    for (i, videos) in targets {
        let fills = &mut s.doc_mut()?.get_mut(i)?.fills;
        for k in videos {
            let Some(PaintKind::Image(img)) = fills.get_mut(k).map(|p| &mut p.kind) else { continue };
            let v = &mut img.video;
            v.autoplay = autoplay.unwrap_or(v.autoplay);
            v.looping = looping.unwrap_or(v.looping);
            v.muted = mute.unwrap_or(v.muted);
            first.get_or_insert_with(|| v.clone());
        }
    }
    Ok(answer(&first.unwrap_or_default()))
}

/// The answer: the playback options, and that no sound is played.
fn answer(v: &VideoPlayback) -> Value {
    json!({"autoplay": v.autoplay, "loop": v.looping, "mute": v.muted, "sound": false, "note": NO_SOUND})
}

#[cfg(test)]
mod tests {
    use figcraft_color::{Color, ImageScaleMode, Paint, PaintKind, VideoPlayback};
    use figcraft_doc::NodeId;
    use serde_json::{Value, json};

    use crate::Session;
    use crate::params::id_of;

    fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
        s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
    }

    /// A layer whose fills are [video, solid, video].
    fn two_videos() -> (Session, NodeId) {
        let mut s = Session::new();
        let id = id_of(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 32, "height": 32}))["id"]).unwrap();
        let doc = s.doc_mut().unwrap();
        let mut clip = |lumas: &[u8]| figcraft_format::add_image(doc, figcraft_format::video::test_clip(lumas).unwrap()).unwrap().0;
        let (a, b) = (clip(&[30, 220, 120]), clip(&[200, 40, 90]));
        doc.get_mut(id).unwrap().fills =
            vec![Paint::image(a, ImageScaleMode::Fill), Paint::solid(Color::DEFAULT_SHAPE), Paint::image(b, ImageScaleMode::Fill)];
        (s, id)
    }

    fn options(s: &Session, id: NodeId, k: usize) -> VideoPlayback {
        let PaintKind::Image(img) = &s.doc().unwrap().node(id).unwrap().fills[k].kind else { panic!("fill {k} is an image") };
        img.video.clone()
    }

    /// The answer's (autoplay, loop, mute).
    fn read(s: &mut Session, p: Value) -> (bool, bool, bool) {
        let v = ex(s, "proto.videoPlayback", p);
        (v["autoplay"] == json!(true), v["loop"] == json!(true), v["mute"] == json!(true))
    }

    #[test]
    fn an_index_sets_and_reads_one_video_fill() {
        let (mut s, id) = two_videos();
        assert_eq!(read(&mut s, json!({"id": id, "index": 2, "loop": false, "mute": false})), (true, false, false), "it answers the fill it set");
        ex(&mut s, "proto.videoPlayback", json!({"id": id, "index": 0, "autoplay": false}));
        let (bottom, top) = (options(&s, id, 0), options(&s, id, 2));
        assert!(!bottom.autoplay && bottom.looping && bottom.muted, "fill 0 only lost autoplay: {bottom:?}");
        assert!(top.autoplay && !top.looping && !top.muted, "fill 2 keeps its own: {top:?}");
        assert_eq!(read(&mut s, json!({"id": id, "index": 2})), (true, false, false));
        assert_eq!(read(&mut s, json!({"id": id, "index": 0})), (false, true, true));
        assert_eq!(read(&mut s, json!({"id": id})), (false, true, true), "without index it reads the first video fill");
        // Without index it sets them all, as before; the options it doesn't name stay per fill.
        ex(&mut s, "proto.videoPlayback", json!({"id": id, "mute": true}));
        assert!(options(&s, id, 0).muted && options(&s, id, 2).muted);
        assert!(!options(&s, id, 0).autoplay && options(&s, id, 2).autoplay && !options(&s, id, 2).looping);
    }

    #[test]
    fn an_index_that_isnt_a_video_fill_is_refused() {
        let (mut s, id) = two_videos();
        for (index, says) in
            [(json!(1), "isn't a video fill"), (json!(3), "has no fill 3"), (json!(-1), "out of range"), (json!(0.5), "out of range")]
        {
            let err = s.execute("proto.videoPlayback", &json!({"id": id, "index": index, "loop": false})).unwrap_err().to_string();
            assert!(err.contains(says), "index {index}: {err}");
            assert!(s.execute("proto.videoPlayback", &json!({"id": id, "index": index})).is_err(), "nor read: {index}");
        }
        assert!(options(&s, id, 0).looping && options(&s, id, 2).looping, "a refused edit changes nothing");
    }
}
