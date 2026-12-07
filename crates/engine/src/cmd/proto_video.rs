//! Videos in prototypes: a video fill's playback options (autoplay, loop, mute), and the checks on
//! video triggers (after video ends, video reaches a time) and video actions (play, pause, mute,
//! skip). The player runs them on its own copy (`ui-egui`'s presenter).

use figcraft_color::{PaintKind, VideoPlayback};
use figcraft_doc::proto::{Action, MAX_VIDEO_SECS, Trigger};
use figcraft_doc::{Document, NodeId};
use serde_json::{Value, json};

use super::CommandSpec;
use crate::params::{bool_of, get, req_targets};
use crate::{Result, Session, bad, spec};

/// What every video answer says: FigCraft plays videos without sound (Mute is kept all the same).
pub const NO_SOUND: &str = "FigCraft plays videos without sound: Mute is saved, but nothing is heard either way";

pub fn specs() -> Vec<CommandSpec> {
    vec![spec!(
        "proto.videoPlayback",
        "Video playback options",
        "{ids?, autoplay? bool (plays from when its frame shows; default true), loop? bool (starts over at its end, else stops on its last frame; default true), mute? bool (saved only: FigCraft plays videos without sound; default true)}  sets the presented prototype's playback of every video fill of the layers (each needs one); without options reads the first layer's → {autoplay, loop, mute, sound: false, note}",
        true,
        playback
    )]
}

/// Where layer `id`'s video fills are among its fills.
fn video_fills(doc: &Document, id: NodeId) -> Vec<usize> {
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
    let ids = req_targets(cmd, s, p)?;
    let doc = s.doc()?;
    if let Some(i) = ids.iter().find(|i| !has_video(doc, **i)) {
        return Err(bad(cmd, format!("layer {i} has no video fill")));
    }
    // Without options it only reads: the document stays as it is (no undo step, nothing to save).
    if autoplay.is_none() && looping.is_none() && mute.is_none() {
        let v = ids
            .first()
            .and_then(|i| doc.node(*i))
            .and_then(|n| {
                n.fills.iter().find_map(|p| match &p.kind {
                    PaintKind::Image(img) if figcraft_render::images::is_video(&img.image, doc.images.get(&img.image)) => Some(img.video.clone()),
                    _ => None,
                })
            })
            .unwrap_or_default();
        return Ok(answer(&v));
    }
    let mut first = None;
    for i in ids {
        let doc = s.doc_mut()?;
        let videos = video_fills(doc, i);
        let fills = &mut doc.get_mut(i)?.fills;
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
