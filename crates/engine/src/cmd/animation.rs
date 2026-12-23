//! Animation commands: keyframes, clips, a layer's motion, and a page's timeline settings and
//! audio tracks.
//!
//! The playback itself lives in `figcraft_doc::anim`; these commands are the one way the editor, the
//! control channel and MCP change a document's animation, so an edit is an undo step, a read-only
//! document refuses it, and every change is normalized the same way.
//!
//! A drag runs its command on every frame inside one interaction
//! ([`Session::begin_interaction`](crate::Session)): the interaction records the snapshot taken at
//! the press and the frames record nothing, so the whole gesture stays one step.

use super::CommandSpec;
use crate::params::{boolean, get, num, opt_id, parse, req_id, req_num, req_string, req_targets, string};
use crate::{EngineError, Result, Session, bad, spec};
use figcraft_doc::anim::motion::{self, AnimProperty, Clip, ClipKind, ClipMode, Ease, NodeMotion};
use serde_json::{Value, json};

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "motion.keyframe",
            "Keyframe",
            "{ids?, property?, time?, value?, all?} (adds a keyframe at `time`: `property`'s value there, `value` when given, or every track the layer already animates with `all`; `property` is a timeline row's name, e.g. Opacity, Fill, Stop 1 position, Stop 1 color, Gradient start, Gradient end, Gradient width, the gradient ones refused on a layer without a gradient fill)",
            true,
            keyframe_add
        ),
        spec!(
            "motion.keyframeMove",
            "Move keyframe",
            "{node, property, time, to} (the keyframe at `time` goes to `to`, kept between its neighbours; returns the time it landed on)",
            true,
            keyframe_move
        ),
        spec!("motion.keyframeDelete", "Delete keyframe", "{node, property, time}", true, keyframe_delete),
        spec!(
            "motion.keyframeEase",
            "Ease keyframe",
            "{node, property, time, ease} (the easing of the segment that starts at the keyframe)",
            true,
            keyframe_ease
        ),
        spec!(
            "motion.clip",
            "Add animation",
            "{ids?, kind?, mode?, time?, style? (an animation style's id or name)} (a clip of `kind` on the selected layers, starting at `time`; with `style`, a clip using that animation style, which sets its kind, duration, delay and easing; returns each layer's clip id)",
            true,
            clip_add
        ),
        spec!(
            "motion.clipUpdate",
            "Edit animation clip",
            "{node, id, clip?, style?} (`clip`: the whole clip, as the editor holds it, its `style` link included; `style`: an animation style's id or name the clip takes and follows, or null to keep its values and unlink; at least one of them)",
            true,
            clip_update
        ),
        spec!("motion.clipDelete", "Delete animation clip", "{node, id}", true, clip_delete),
        spec!("motion.track", "Show/hide track", "{node, property, visible?} (without `visible`, the track flips)", true, track_visible),
        spec!(
            "motion.replace",
            "Move animation",
            "{node, motion} (a layer's whole motion: a timeline drag that slides or stretches it computes the result and sends it here)",
            true,
            motion_replace
        ),
        spec!(
            "motion.timeline",
            "Motion timeline",
            "{page?, duration?, fps?, loop?} (a page's timeline; a page back at the defaults leaves the document)",
            true,
            motion_timeline
        ),
        spec!(
            "motion.audio",
            "Add audio",
            "{path | data, name?, page?, start?} (a sound file, by `path` or base64 `data` named by `name`, kept as it is and played by the page's timeline from `start` ms; WAV, AIFF, MP3, M4A, Ogg and Opus, up to the longest timeline; returns the track)",
            true,
            audio_add
        ),
        spec!(
            "motion.audioUpdate",
            "Edit audio track",
            "{id, page?, start?, trimIn?, trimOut?, volume?} (moves the track to `start` ms on the timeline, plays the file from `trimIn` to `trimOut` ms, at `volume` 0–1; returns the track as kept)",
            true,
            audio_update
        ),
        spec!(
            "motion.audioDelete",
            "Delete audio track",
            "{id, page?} (the file leaves the document with the last track that plays it)",
            true,
            audio_delete
        ),
        spec!(
            "motion.fromStates",
            "Keyframes from two states",
            "{from, to, time?, duration?, ease?} (two top-level frames: every layer of `from` whose name path matches a layer of `to`, as smart animate pairs them, gets keyframes on each property that differs, its own value at `time` (0) and its match's at `time + duration` (300 ms), the segment eased by `ease` (EaseOut); the page's timeline grows to fit; refused when such a track already has a key inside the span; returns the keys added, the layers keyed and the layers left without a match)",
            true,
            from_states
        ),
        spec!(
            "motion.export",
            "Export animation",
            "{page?, node?, format? (gif when left out), path?, scale? (gif, mp4, webm: pixels per unit, default 1), fps? (gif, mp4, webm: its frame rate, 1 to 50 for gif and 1 to 240 for mp4 and webm, default the timeline's; the document's timeline keeps its own), loop? (gif: true repeats it forever, false plays it once; default whether the timeline loops, which it leaves as it is), size? (webm, instead of scale: 2x, 512w or 512h, of the area the whole video covers), quality? (mp4, webm: a whole number from 1 to 100, default 80; a lower one compresses more, for a smaller file of the same size, length and frames), svgOutlineText?, svgSimplifyStroke?, svgIdAttribute?, contentsOnly?, includeBoundingBox? (file.export's SVG options, for svg; contentsOnly and includeBoundingBox also for mp4 and webm), nodeBox? (mp4, webm, with `node` a layer: the video is `node`'s own box as designed, upright at its width and height, held still; the timeline plays inside it and what leaves it is cut off)} (`format`: gif: an animated GIF of the page's first visible top-level frame that holds animation, or `node`, drawn as a PNG export draws it (fills hidden from exports left out), played over the page's timeline: one frame every 1/fps up to the duration, the last lasting until the timeline ends (to the hundredth of a second, GIF's unit), looping forever or playing once as `loop` says; a timeline past 50 fps, the fastest GIF plays, is refused unless `fps` picks a lower rate; a rate that isn't a multiple of the timeline's leaves frames out, as does a last frame too short for GIF to play, which `warnings` names; refused with the reason when `fps` isn't a whole number from 1 to 50 or `loop` isn't true or false, the page has no animation or no visible frame holding animation that plays (tracks and clips switched off, and hidden layers, don't count), past 1000 GIF frames, 256 megapixels over all frames or 16,384 px per side; written to `path`, else returned as base64 `data` → {format, frames, fps, width, height, warnings (semi-transparent pixels, which GIF can't keep; a lower frame rate)} | `format`: mp4: H.264 video of the page's top-level layers, or of `node`, one frame every 1/fps (`fps`, else the timeline's) for the timeline's duration, drawn as a PNG export draws them at `scale` (default 1) over an area that holds every frame, on white, with the page's audio tracks mixed in as AAC (each track's trimmed part from its start at its volume, cut at the timeline's end; a track whose file can't be read is left out and listed in `warnings`); refused with the reason when `fps` isn't a whole number from 1 to 240, nothing there is animated, past 3600 frames or 2 billion pixels in all, a side past 8192 pixels, or in the browser version; written to `path`, else returned as base64 `data` → {format, frames, fps, duration (ms), width, height, warnings? (only when a track was left out)} | `format`: webm: the same frames as mp4, as file.export draws a PNG with `contentsOnly` and `includeBoundingBox`, as a VP9 video in a WebM file (BT.709, each frame 1/fps long, the last ending with the timeline: cut short when it ends between frames), with the page's audio tracks mixed in as mp4's are, as Opus; refused for the same reasons as mp4; written to `path`, else returned as base64 `data` → {format, frames, fps, width, height, warnings} | `format`: css, one @keyframes rule and one class rule per animated layer of the page, or of `node` alone; written to `path`, else returned as `text`; what CSS can't animate is listed in `warnings`, and when that is all there is, `layers` is 0 and nothing is written) | `format`: json: the page's timeline (or `node`'s) as a versioned JSON file for developers, every animated layer by id and name with its keyframe tracks (time, value, each segment's easing as bezier control points or a spring's mass, stiffness and damping) and its clips (from, to, delay, duration, repeat, yoyo, easing), each track and clip with `visible` (hidden ones are kept); a page with no track or clip is refused; written to `path`, else returned as `text` → {format, layers} | `format`: svg: the node's SVG export as the timeline starts (the whole page without `node`), with the page's timeline added as SMIL animation a viewer without it ignores: each animated layer's position, scale, rotation (about its centre) and opacity, and its outline (width, height, corner radius) and first solid fill's colour on its own paths; keyframe times as keyTimes, bezier eases as keySplines, springs, back eases and clips sampled at the timeline's frame rate; looping repeats, otherwise it holds the last frame; written to `path`, else returned as base64 `data` → {format, animated (layers that move), warnings (what is left out: text, gradient, stroke, shadow and blur tracks; the size and fill of layers drawn as images)}",
            false,
            motion_export
        ),
    ]
}

/// The page a `motion.audio*` command names, or the current one; refused when it isn't a page.
fn audio_page(cmd: &str, s: &Session, p: &Value) -> Result<figcraft_doc::NodeId> {
    let page = match opt_id(cmd, p, "page")? {
        Some(page) => page,
        None => s.page()?,
    };
    if !s.doc()?.node(page).is_some_and(|n| n.is_page()) {
        return Err(bad(cmd, format!("{} is not a page", page.0)));
    }
    Ok(page)
}

/// A track as a command returns it: every field, the volume too (a file leaves out a full one).
fn track_json(track: &motion::AudioTrack) -> Value {
    let mut out = json!(track);
    out["volume"] = json!(track.volume);
    out
}

/// A non-negative whole number of ms from `key`, when given.
fn ms_param(p: &Value, key: &str) -> Option<u32> {
    num(p, key).map(|v| v.clamp(0.0, f64::from(u32::MAX)) as u32)
}

fn audio_add(s: &mut Session, p: &Value) -> Result<Value> {
    let page = audio_page("motion.audio", s, p)?;
    let bytes = super::create::image_bytes("motion.audio", p)?;
    let length = figcraft_format::audio::length_ms(&bytes).map_err(|e| bad("motion.audio", e))?;
    let name = string(p, "name")
        .or_else(|| string(p, "path").and_then(|path| std::path::Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned())))
        .unwrap_or_else(|| "Audio".into());
    let source = figcraft_format::image_hash(&bytes);
    let doc = s.doc_mut()?;
    doc.images.entry(source.clone()).or_insert_with(|| figcraft_doc::ImageData::new(std::sync::Arc::new(bytes), 0, 0));
    let tracks = audio_mut(doc, page)?;
    let mut track = motion::AudioTrack::new(motion::next_audio_id(tracks), name, source, length);
    track.start_ms = ms_param(p, "start").unwrap_or(0);
    keep_within_longest_timeline(&mut track);
    let (out, end) = (track_json(&track), track.end_ms());
    tracks.push(track);
    fit_timeline(doc, page, end);
    doc.mark_dirty([page]);
    Ok(out)
}

/// A track's `id`: a whole number a track can have (no casting -1 or 0.5 to 0, which is a track).
fn track_id(cmd: &str, p: &Value) -> Result<u32> {
    let id = req_num(cmd, p, "id")?;
    // `req_num` reads `false` and `true` as 0 and 1.
    if p["id"].is_boolean() || !(0.0..=f64::from(u32::MAX)).contains(&id) || id.fract() != 0.0 {
        return Err(bad(cmd, "`id` must be a whole number from 0"));
    }
    Ok(id as u32)
}

/// Moves `track` back so it ends within the longest timeline a page can have.
fn keep_within_longest_timeline(track: &mut motion::AudioTrack) {
    track.start_ms = track.start_ms.min(motion::TimelineSettings::MAX_DURATION_MS.saturating_sub(track.played_ms()));
}

/// Lengthens the page's timeline to `end_ms` when shorter, so a whole track shows and plays.
fn fit_timeline(doc: &mut figcraft_doc::Document, page: figcraft_doc::NodeId, end_ms: u32) {
    let mut settings = doc.timelines.get(&page).copied().unwrap_or_default();
    if end_ms > settings.duration_ms {
        settings.duration_ms = end_ms;
        doc.timelines.insert(page, settings.sanitized());
    }
}

fn audio_update(s: &mut Session, p: &Value) -> Result<Value> {
    let page = audio_page("motion.audioUpdate", s, p)?;
    let id = track_id("motion.audioUpdate", p)?;
    let doc = s.doc_mut()?;
    let Some(track) = audio_mut(doc, page)?.iter_mut().find(|a| a.id == id) else {
        return Err(bad("motion.audioUpdate", format!("page {} has no audio track {id}", page.0)));
    };
    if let Some(v) = ms_param(p, "start") {
        track.start_ms = v;
    }
    if let Some(v) = ms_param(p, "trimIn") {
        track.trim_in_ms = v;
    }
    if let Some(v) = ms_param(p, "trimOut") {
        track.trim_out_ms = v;
    }
    if let Some(v) = num(p, "volume") {
        track.volume = v as f32;
    }
    track.sanitize();
    keep_within_longest_timeline(track);
    let (out, end) = (track_json(track), track.end_ms());
    fit_timeline(doc, page, end);
    doc.mark_dirty([page]);
    Ok(out)
}

fn audio_delete(s: &mut Session, p: &Value) -> Result<Value> {
    let page = audio_page("motion.audioDelete", s, p)?;
    let id = track_id("motion.audioDelete", p)?;
    let doc = s.doc_mut()?;
    let tracks = audio_mut(doc, page)?;
    let Some(i) = tracks.iter().position(|a| a.id == id) else { return Ok(json!({"removed": false})) };
    let source = tracks.remove(i).source;
    // The file stays while another track (or a fill) still uses it; undo brings both back.
    if !figcraft_doc::used_images(doc).contains(&source) {
        doc.images.remove(&source);
    }
    doc.mark_dirty([page]);
    Ok(json!({"removed": true}))
}

mod json;
mod smil;
#[cfg(not(target_arch = "wasm32"))]
pub mod video;

/// The properties [`from_states`] keys: what smart animate tweens, plus stroke and text.
const STATE_PROPERTIES: [AnimProperty; 12] = [
    AnimProperty::Position,
    AnimProperty::Rotation,
    AnimProperty::Width,
    AnimProperty::Height,
    AnimProperty::Opacity,
    AnimProperty::CornerRadius,
    AnimProperty::FontSize,
    AnimProperty::LineHeight,
    AnimProperty::LetterSpacing,
    AnimProperty::FillColor,
    AnimProperty::StrokeColor,
    AnimProperty::StrokeWeight,
];

/// `to`'s value of `prop`, in the unit `from`'s track takes: a line height or letter spacing set in
/// px on one layer and in % on the other still compares and keys as one length.
fn state_value(from: &figcraft_doc::Node, to: &figcraft_doc::Node, prop: AnimProperty) -> Option<motion::AnimValue> {
    if !matches!(prop, AnimProperty::LineHeight | AnimProperty::LetterSpacing) {
        return motion::base_value(to, prop);
    }
    let mut probe = to.clone();
    probe.motion = NodeMotion::default();
    probe.motion.ensure_track(prop).unit = motion::text_unit(from, prop);
    motion::text_base_value(&probe, prop, &LaidOutText).map(motion::AnimValue::Scalar)
}

fn from_states(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "motion.fromStates";
    let from = req_id(CMD, p, "from")?;
    let to = req_id(CMD, p, "to")?;
    let time = num(p, "time").unwrap_or(0.0).max(0.0) as u32;
    let duration = num(p, "duration").unwrap_or(300.0);
    if duration.is_nan() || duration < 1.0 {
        return Err(bad(CMD, "`duration` must be at least 1 ms"));
    }
    let end = time.saturating_add(duration as u32);
    if end > motion::TimelineSettings::MAX_DURATION_MS {
        return Err(bad(CMD, format!("the keys must end within {} ms", motion::TimelineSettings::MAX_DURATION_MS)));
    }
    let ease = parse::<Ease>(CMD, p, "ease")?.unwrap_or(Ease::EaseOut).sanitized();
    let doc = s.doc()?;
    for id in [from, to] {
        doc.node(id).ok_or(EngineError::NoNode(id))?;
        if doc.top_level_frame(id) != Some(id) {
            return Err(bad(CMD, format!("{} is not a top-level frame", id.0)));
        }
    }
    if from == to {
        return Err(bad(CMD, "`from` and `to` must be two different frames"));
    }
    let page = doc.page_of(from).ok_or(EngineError::NoNode(from))?;
    let pairs = figcraft_doc::proto::match_layers(doc, from, doc, to);
    let matched: std::collections::HashSet<_> = pairs.iter().map(|(f, _)| *f).collect();
    let unmatched: Vec<u64> = doc.subtree(from).into_iter().skip(1).filter(|id| !matched.contains(id)).map(|id| id.0).collect();
    // Every key is worked out before anything is written.
    let mut keys = Vec::new();
    for (f, t) in &pairs {
        let (Some(a), Some(b)) = (doc.node(*f), doc.node(*t)) else { continue };
        for prop in STATE_PROPERTIES {
            if motion::refusal(a, prop).is_some() {
                continue;
            }
            let start = motion::keyframed_value_at(a, prop, time as f64).or_else(|| layout_value(a, prop));
            let (Some(start), Some(mut stop)) = (start, state_value(a, b, prop)) else { continue };
            // Rotation turns the short way round, as smart animate does.
            if let (AnimProperty::Rotation, Some(x), Some(y)) = (prop, start.scalar(), stop.scalar()) {
                stop = motion::AnimValue::Scalar(x + (y - x + 180.0).rem_euclid(360.0) - 180.0);
            }
            if start != stop && start.is_finite() && stop.is_finite() {
                // A key already inside the span would split the new segment and its easing: refused,
                // nothing written, rather than deleting the user's keys.
                if let Some(k) = a.motion.track(prop).and_then(|t| t.keys.iter().find(|k| k.time_ms > time && k.time_ms < end)) {
                    return Err(bad(
                        CMD,
                        format!("layer {} already has a {} key at {} ms, between {time} and {end} ms", f.0, prop.name(), k.time_ms),
                    ));
                }
                keys.push((*f, prop, start, stop));
            }
        }
    }
    let mut settings = doc.timelines.get(&page).copied().unwrap_or_default();
    let doc = s.doc_mut()?;
    let mut layers = std::collections::BTreeSet::new();
    for (id, prop, start, stop) in &keys {
        let Some(n) = doc.node_mut(*id) else { continue };
        let unit = motion::text_unit(n, *prop);
        let track = n.motion.ensure_track(*prop);
        track.unit = unit;
        track.set_key(time, *start, Some(ease));
        track.set_key(end, *stop, None);
        layers.insert(*id);
    }
    for id in &layers {
        if let Some(n) = doc.node_mut(*id) {
            n.motion.normalize();
        }
    }
    if end > settings.duration_ms {
        settings.duration_ms = end;
        doc.timelines.insert(page, settings.sanitized());
        doc.mark_dirty([page]);
    }
    doc.mark_dirty(layers.iter().copied());
    let keyed: Vec<u64> = layers.iter().map(|id| id.0).collect();
    Ok(
        json!({"added": keys.len() * 2, "layers": layers.len(), "keyedLayers": keyed, "unmatched": unmatched.len(), "unmatchedLayers": unmatched, "end": end}),
    )
}

/// The property a name picks (`Opacity`, `Position`, `Stop 2 color`…), case-insensitively.
fn prop_param(cmd: &str, p: &Value) -> Result<AnimProperty> {
    let name = req_string(cmd, p, "property")?;
    AnimProperty::from_name(&name).ok_or_else(|| {
        let names: Vec<String> = AnimProperty::ALL.iter().map(|p| p.name().into_owned()).collect();
        bad(cmd, format!("`property` must be one of {}, Stop <n> position or Stop <n> color", names.join(", ")))
    })
}

fn kind_of(name: &str) -> Option<ClipKind> {
    ClipKind::ALL.into_iter().find(|k| k.name().eq_ignore_ascii_case(name))
}

/// What a property's value looks like, for an error that says what to send instead.
fn shape(kind: motion::ValueKind) -> &'static str {
    match kind {
        motion::ValueKind::Scalar => "a single number",
        motion::ValueKind::Vec2 => "a pair of numbers",
        motion::ValueKind::Color => "a colour",
    }
}

fn mode_of(name: &str) -> Option<ClipMode> {
    match name.trim().to_ascii_lowercase().as_str() {
        "in" => Some(ClipMode::In),
        "out" => Some(ClipMode::Out),
        "custom" => Some(ClipMode::Custom),
        _ => None,
    }
}

/// The page's audio tracks, or an error naming the page that isn't there.
fn audio_mut(doc: &mut figcraft_doc::Document, page: figcraft_doc::NodeId) -> Result<&mut Vec<motion::AudioTrack>> {
    doc.node_mut(page).and_then(motion::audio_of_mut).ok_or(EngineError::NoNode(page))
}

/// The layer's motion, or an error naming the layer that isn't there.
fn motion_mut(doc: &mut figcraft_doc::Document, node: figcraft_doc::NodeId) -> Result<&mut NodeMotion> {
    doc.node_mut(node).map(|n| &mut n.motion).ok_or(EngineError::NoNode(node))
}

/// A value only the text layout knows: an Auto line height, which the layer's font sets, in the
/// unit the line height's keys take.
pub fn layout_value(node: &figcraft_doc::Node, prop: AnimProperty) -> Option<motion::AnimValue> {
    (prop == AnimProperty::LineHeight).then(|| motion::text_base_value(node, prop, &LaidOutText)).flatten().map(motion::AnimValue::Scalar)
}

/// The text layout's measures, for laying animated text out again: the editor's preview hands it to
/// [`motion::evaluate_measured`].
pub struct LaidOutText;

impl motion::TextMeasure for LaidOutText {
    fn size(&self, node: &figcraft_doc::Node) -> Option<(f64, f64)> {
        figcraft_text::auto_size(node)
    }

    /// One line of `style` laid out with an Auto line height.
    fn auto_line_height(&self, style: &figcraft_doc::TextStyle) -> Option<f64> {
        let mut line = figcraft_doc::TextData::new("X");
        line.style = figcraft_doc::TextStyle { line_height: figcraft_doc::LineHeight::Auto, ..style.clone() };
        line.auto_resize = figcraft_doc::TextAutoResize::WidthAndHeight;
        let px = figcraft_text::layout_cached(&line, None, None).lines.first()?.height;
        (px.is_finite() && px > 0.0).then_some(px)
    }
}

/// The line height an Auto line height lays a text layer out with, in % of its font size: the
/// value, in the unit, a line height track made on it takes.
pub fn auto_line_height_percent(node: &figcraft_doc::Node) -> Option<f64> {
    use motion::TextMeasure;
    let style = &node.kind.text()?.style;
    if style.line_height != figcraft_doc::LineHeight::Auto || style.font_size.is_nan() || style.font_size <= 0.0 {
        return None;
    }
    LaidOutText.auto_line_height(style).map(|px| px / style.font_size * 100.0)
}

/// Whether `node` has what `prop` animates: a gradient property needs the first gradient fill
/// (and the stop); the other properties keep their earlier rules.
fn can_take(node: &figcraft_doc::Node, prop: AnimProperty) -> bool {
    !prop.is_gradient() || motion::base_value(node, prop).is_some()
}

fn keyframe_add(s: &mut Session, p: &Value) -> Result<Value> {
    let time = num(p, "time").unwrap_or(0.0).max(0.0) as u32;
    let value: Option<motion::AnimValue> = parse("motion.keyframe", p, "value")?;
    let every_track = boolean(p, "all").unwrap_or(false);
    let property = match string(p, "property") {
        Some(_) => Some(prop_param("motion.keyframe", p)?),
        None => None,
    };
    if property.is_none() && !every_track {
        return Err(bad("motion.keyframe", "`property` is required (or `all`, for every track the layer already animates)"));
    }
    let ids = req_targets("motion.keyframe", s, p)?;
    // A property the layer cannot have (a font size on a rectangle) refuses the whole command.
    if let Some(prop) = property {
        let doc = s.doc()?;
        for id in &ids {
            if let Some(why) = doc.node(*id).and_then(|n| motion::refusal(n, prop)) {
                return Err(bad("motion.keyframe", format!("layer {} cannot animate `{}`: {why}", id.0, prop.name())));
            }
        }
    }
    // A named property a layer doesn't have (a gradient stop of a layer without a gradient fill,
    // the third stop of a two-stop gradient) is refused before anything is written.
    if let Some(prop) = property.filter(|p| p.is_gradient()) {
        let doc = s.doc()?;
        if let Some(id) = ids.iter().find(|id| doc.node(**id).is_some_and(|n| !can_take(n, prop))) {
            let what = if doc.node(*id).is_some_and(|n| motion::first_gradient(&n.fills).is_some()) { "that stop" } else { "a gradient fill" };
            return Err(bad("motion.keyframe", format!("layer {} has no {what} to animate `{}`", id.0, prop.name())));
        }
    }
    // Every value has to fit the property it keys before anything is written. A scalar written into
    // `Position` would replace a two-part key with a one-part one, and `normalize` would then drop
    // that key: the command would report an addition after deleting animation data.
    if let Some(v) = &value {
        let doc = s.doc()?;
        for id in &ids {
            let props: Vec<AnimProperty> =
                property.map_or_else(|| doc.node(*id).map(|n| n.motion.tracks.iter().map(|t| t.property).collect()).unwrap_or_default(), |p| vec![p]);
            let takes = |prop: &AnimProperty| doc.node(*id).is_some_and(|n| can_take(n, *prop));
            if let Some(prop) = props.iter().filter(|prop| takes(prop)).find(|prop| !prop.accepts(v)) {
                return Err(bad("motion.keyframe", format!("`value` does not fit `{}`: it takes {}", prop.name(), shape(prop.kind()))));
            }
        }
    }
    let doc = s.doc_mut()?;
    let mut added = 0;
    for id in &ids {
        let props: Vec<AnimProperty> =
            property.map_or_else(|| doc.node(*id).map(|n| n.motion.tracks.iter().map(|t| t.property).collect()).unwrap_or_default(), |p| vec![p]);
        let mut keys: Vec<(AnimProperty, motion::AnimValue)> = Vec::new();
        // `all` keys the layer's own tracks: one left over from a gradient fill or stop the layer no
        // longer has takes no key (a named one was refused above).
        for prop in props.into_iter().filter(|prop| doc.node(*id).is_some_and(|n| can_take(n, *prop))) {
            let v = value.or_else(|| doc.node(*id).and_then(|n| motion::keyframed_value_at(n, prop, time as f64).or_else(|| layout_value(n, prop))));
            if let Some(v) = v {
                keys.push((prop, v));
            }
        }
        if let Some(n) = doc.node_mut(*id) {
            for (prop, v) in keys {
                // A new line height or letter spacing track takes the layer's unit, and keeps it.
                let unit = motion::text_unit(n, prop);
                let track = n.motion.ensure_track(prop);
                track.unit = unit;
                track.set_key(time, v, None);
                added += 1;
            }
            n.motion.normalize();
        }
    }
    doc.mark_dirty(ids);
    Ok(json!({"added": added, "time": time}))
}

fn keyframe_move(s: &mut Session, p: &Value) -> Result<Value> {
    let node = req_id("motion.keyframeMove", p, "node")?;
    let prop = prop_param("motion.keyframeMove", p)?;
    let from = req_num("motion.keyframeMove", p, "time")?.max(0.0) as u32;
    let to = req_num("motion.keyframeMove", p, "to")?.max(0.0) as u32;
    let doc = s.doc_mut()?;
    let m = motion_mut(doc, node)?;
    let mut landed = from;
    if let Some(tr) = m.track_mut(prop) {
        // A keyframe stays between its neighbours: two keys at one time would leave a key the
        // editor cannot address by time.
        let lo = tr.prev_key_time(from).map_or(0, |p| p.saturating_add(1));
        let hi = tr.next_key_time(from).map_or(u32::MAX, |p| p.saturating_sub(1));
        let time = to.clamp(lo, hi);
        if let Some(key) = tr.key_at(from).copied()
            && let Some(idx) = tr.key_index(from)
        {
            tr.keys[idx] = motion::Keyframe { time_ms: time, ..key };
            landed = time;
        }
    }
    m.normalize();
    doc.mark_dirty([node]);
    Ok(json!({"time": landed}))
}

fn keyframe_delete(s: &mut Session, p: &Value) -> Result<Value> {
    let node = req_id("motion.keyframeDelete", p, "node")?;
    let prop = prop_param("motion.keyframeDelete", p)?;
    let time = req_num("motion.keyframeDelete", p, "time")?.max(0.0) as u32;
    let doc = s.doc_mut()?;
    let m = motion_mut(doc, node)?;
    let mut removed = false;
    if let Some(tr) = m.track_mut(prop) {
        removed = tr.key_at(time).is_some();
        tr.remove_key(time);
    }
    m.normalize();
    doc.mark_dirty([node]);
    Ok(json!({"removed": removed}))
}

fn keyframe_ease(s: &mut Session, p: &Value) -> Result<Value> {
    let node = req_id("motion.keyframeEase", p, "node")?;
    let prop = prop_param("motion.keyframeEase", p)?;
    let time = req_num("motion.keyframeEase", p, "time")?.max(0.0) as u32;
    let ease = parse::<Ease>("motion.keyframeEase", p, "ease")?.ok_or_else(|| bad("motion.keyframeEase", "`ease` is required"))?;
    let ease = ease.sanitized();
    let doc = s.doc_mut()?;
    let m = motion_mut(doc, node)?;
    let mut eased = false;
    if let Some(tr) = m.track_mut(prop)
        && let Some(idx) = tr.key_index(time)
    {
        tr.keys[idx].easing = ease;
        eased = true;
    }
    m.normalize();
    doc.mark_dirty([node]);
    Ok(json!({"eased": eased}))
}

fn clip_add(s: &mut Session, p: &Value) -> Result<Value> {
    let style = match string(p, "style") {
        Some(key) => Some(super::styles::animation_style("motion.clip", s.doc()?, &key)?),
        None => None,
    };
    let kind = match (&style, string(p, "kind")) {
        (Some((_, st)), _) => st.kind,
        (None, Some(name)) => kind_of(&name).ok_or_else(|| {
            let names: Vec<&str> = ClipKind::ALL.iter().map(ClipKind::name).collect();
            bad("motion.clip", format!("`kind` must be one of {}", names.join(", ")))
        })?,
        (None, None) => return Err(bad("motion.clip", "`kind` (or `style`) is required")),
    };
    let mode = match string(p, "mode") {
        Some(n) => mode_of(&n).ok_or_else(|| bad("motion.clip", "`mode` must be In, Out or Custom"))?,
        None => ClipMode::In,
    };
    let time = num(p, "time").unwrap_or(0.0).max(0.0) as u32;
    let ids = req_targets("motion.clip", s, p)?;
    let doc = s.doc_mut()?;
    let mut clips = Vec::new();
    for id in &ids {
        let Some(n) = doc.node_mut(*id) else { continue };
        let mut c = Clip::new(kind, mode);
        c.id = n.motion.next_clip_id();
        c.delay_ms = time;
        if let Some((sid, values)) = &style {
            c.take_style(values);
            c.style = Some(sid.clone());
        }
        clips.push(json!({"node": id.0, "id": c.id}));
        n.motion.clips.push(c);
        n.motion.normalize();
    }
    doc.mark_dirty(ids);
    Ok(json!({"clips": clips}))
}

fn clip_update(s: &mut Session, p: &Value) -> Result<Value> {
    let node = req_id("motion.clipUpdate", p, "node")?;
    let id = req_num("motion.clipUpdate", p, "id")?.max(0.0) as u32;
    let clip = parse::<Clip>("motion.clipUpdate", p, "clip")?;
    // `style: null` unlinks, so its presence counts, not only a value.
    let style = match p.get("style") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(_) => {
            let key = req_string("motion.clipUpdate", p, "style")?;
            Some(Some(super::styles::animation_style("motion.clipUpdate", s.doc()?, &key)?))
        }
    };
    if clip.is_none() && style.is_none() {
        return Err(bad("motion.clipUpdate", "`clip` or `style` is required"));
    }
    let doc = s.doc_mut()?;
    let m = motion_mut(doc, node)?;
    let Some(c) = m.clips.iter_mut().find(|c| c.id == id) else {
        return Err(bad("motion.clipUpdate", format!("layer {} has no clip {id}", node.0)));
    };
    if let Some(mut clip) = clip {
        clip.id = id;
        clip.sanitize();
        *c = clip;
    }
    match style {
        Some(Some((sid, values))) => {
            c.take_style(&values);
            c.style = Some(sid);
        }
        Some(None) => c.style = None,
        None => {}
    }
    m.normalize();
    doc.mark_dirty([node]);
    Ok(json!({"ok": true}))
}

fn clip_delete(s: &mut Session, p: &Value) -> Result<Value> {
    let node = req_id("motion.clipDelete", p, "node")?;
    let id = req_num("motion.clipDelete", p, "id")?.max(0.0) as u32;
    let doc = s.doc_mut()?;
    let m = motion_mut(doc, node)?;
    let before = m.clips.len();
    m.clips.retain(|c| c.id != id);
    let removed = m.clips.len() != before;
    m.normalize();
    doc.mark_dirty([node]);
    Ok(json!({"removed": removed}))
}

fn track_visible(s: &mut Session, p: &Value) -> Result<Value> {
    let node = req_id("motion.track", p, "node")?;
    let prop = prop_param("motion.track", p)?;
    let wanted = boolean(p, "visible");
    let doc = s.doc_mut()?;
    let m = motion_mut(doc, node)?;
    let name = prop.name();
    let Some(tr) = m.track_mut(prop) else {
        return Err(bad("motion.track", format!("layer {} has no {name} track", node.0)));
    };
    tr.visible = wanted.unwrap_or(!tr.visible);
    let visible = tr.visible;
    doc.mark_dirty([node]);
    Ok(json!({"visible": visible}))
}

fn motion_replace(s: &mut Session, p: &Value) -> Result<Value> {
    let node = req_id("motion.replace", p, "node")?;
    let mut m = parse::<NodeMotion>("motion.replace", p, "motion")?.ok_or_else(|| bad("motion.replace", "`motion` is required"))?;
    m.normalize();
    let layer = s.doc()?.node(node).ok_or(EngineError::NoNode(node))?;
    if let Some((prop, why)) = m.tracks.iter().find_map(|t| motion::refusal(layer, t.property).map(|why| (t.property, why))) {
        return Err(bad("motion.replace", format!("layer {} cannot animate `{}`: {why}", node.0, prop.name())));
    }
    let doc = s.doc_mut()?;
    *motion_mut(doc, node)? = m;
    doc.mark_dirty([node]);
    Ok(json!({"ok": true}))
}

fn motion_timeline(s: &mut Session, p: &Value) -> Result<Value> {
    let page = match opt_id("motion.timeline", p, "page")? {
        Some(page) => page,
        None => s.page()?,
    };
    // Settings belong to a page: an entry under any other id would sit in the file until `repair`.
    if !s.doc()?.node(page).is_some_and(|n| n.is_page()) {
        return Err(bad("motion.timeline", format!("{} is not a page", page.0)));
    }
    let mut settings = s.doc()?.timelines.get(&page).copied().unwrap_or_default();
    if let Some(d) = num(p, "duration") {
        settings.duration_ms = d.max(0.0) as u32;
    }
    if let Some(f) = num(p, "fps") {
        settings.fps = f.max(0.0) as u32;
    }
    if let Some(l) = p.get("loop").and_then(Value::as_bool) {
        settings.looping = l;
    }
    let settings = settings.sanitized();
    let doc = s.doc_mut()?;
    if settings.is_default() {
        doc.timelines.remove(&page);
    } else {
        doc.timelines.insert(page, settings);
    }
    doc.mark_dirty([page]);
    Ok(json!({"duration": settings.duration_ms, "fps": settings.fps, "loop": settings.looping}))
}

/// `motion.export`: the timeline as a GIF (the default), or in the other formats [`motion_css`]
/// dispatches (CSS, JSON, animated SVG, MP4, WebM).
fn motion_export(s: &mut Session, p: &Value) -> Result<Value> {
    if GifJob::is_call("motion.export", p) {
        return GifJob::prepare(s, p)?.run(&|_, _| {});
    }
    // Only a missing `format` means gif: one that isn't a string is refused.
    req_string("motion.export", p, "format")?;
    motion_css(s, p)
}

/// Most frames one GIF export renders.
const MAX_EXPORT_FRAMES: u32 = 1000;
/// Most pixels one GIF export renders, its frames together.
const MAX_EXPORT_PIXELS: f64 = 256.0 * 1024.0 * 1024.0;
/// The shortest frame most GIF players keep, in hundredths of a second (shorter ones play slower).
const MIN_GIF_DELAY_CS: u32 = 2;
/// The fastest frame rate a GIF plays at as it should: one frame every [`MIN_GIF_DELAY_CS`].
pub const MAX_GIF_FPS: u32 = 100 / MIN_GIF_DELAY_CS;

/// The frame rate an export call chose as `fps`, a whole number from 1 to `max`: `None` when it
/// chose none, refused when it isn't one (a rate given that isn't a number isn't taken for none).
fn export_fps(cmd: &str, p: &Value, max: u32) -> Result<Option<u32>> {
    let v = match get(p, "fps") {
        None | Some(Value::Null) => return Ok(None),
        Some(v) => v,
    };
    match num(p, "fps").filter(|f| !v.is_boolean() && f.is_finite() && f.fract() == 0.0 && (1.0..=f64::from(max)).contains(f)) {
        Some(f) => Ok(Some(f as u32)),
        None => Err(bad(cmd, format!("`fps` must be a whole number from 1 to {max}, not {v}"))),
    }
}

/// The GIF frame rate that keeps whole frames of a timeline at `fps`: `fps` itself up to
/// [`MAX_GIF_FPS`], else the fastest rate under it that divides it, so each GIF frame is a frame of
/// the timeline (60 as 30, 120 as 40).
pub fn gif_fps_for(fps: u32) -> u32 {
    let fps = fps.max(1);
    (1..=fps.min(MAX_GIF_FPS)).rev().find(|r| fps.is_multiple_of(*r)).unwrap_or(1)
}

/// The times (ms) a GIF samples a `duration_ms` timeline at `rate` frames a second, each with how
/// long it shows in hundredths of a second (GIF's unit). A frame starts where its time rounds to and
/// lasts until the next one starts, and the last until the timeline ends, so the GIF plays as long
/// as the timeline to the hundredth of a second. Up to [`MAX_GIF_FPS`] each frame lasts at least
/// [`MIN_GIF_DELAY_CS`], except that a last one shorter than that (a timeline ending just after a
/// frame) joins the frame before it, and a timeline shorter than that is one frame of that length.
fn gif_schedule(duration_ms: u32, rate: u32) -> Vec<(f64, u32)> {
    let rate = rate.max(1);
    let count = motion::TimelineSettings { duration_ms, fps: rate, looping: false }.frame_count();
    let time = |i: u32| f64::from(i) * 1000.0 / f64::from(rate);
    let cs = |ms: f64| (ms / 10.0).round() as u32;
    let end = cs(f64::from(duration_ms));
    let mut schedule: Vec<(f64, u32)> = (0..count)
        .map(|i| {
            let next = if i + 1 < count { cs(time(i + 1)) } else { end };
            (time(i), next.saturating_sub(cs(time(i))))
        })
        .collect();
    if schedule.len() > 1 && schedule.last().is_some_and(|&(_, d)| d < MIN_GIF_DELAY_CS) {
        let (_, tail) = schedule.pop().unwrap_or_default();
        if let Some(last) = schedule.last_mut() {
            last.1 += tail;
        }
    }
    if let [only] = schedule.as_mut_slice() {
        only.1 = only.1.max(MIN_GIF_DELAY_CS);
    }
    schedule
}

/// A `motion.export {format: "gif"}` call read on the session's thread, with a snapshot of its
/// document, so the slow part ([`GifJob::run`]: posing, drawing and encoding every frame) can run
/// on another thread (the window runs its exports and its control channel's there) and answer what
/// the command would have.
pub struct GifJob {
    doc: std::sync::Arc<figcraft_doc::Document>,
    page: figcraft_doc::NodeId,
    node: figcraft_doc::NodeId,
    scale: f64,
    looping: bool,
    /// The GIF's frame rate, and each frame's time and length ([`gif_schedule`]).
    fps: u32,
    schedule: Vec<(f64, u32)>,
    /// Set before the frames are drawn (a lower frame rate than the timeline's).
    warnings: Vec<String>,
    path: Option<std::path::PathBuf>,
}

impl GifJob {
    /// Refuses what [`Session::execute`] would before running the command, and what the GIF
    /// can't hold: no animation, no visible frame, a timeline faster than [`MAX_GIF_FPS`] without
    /// an `fps` chosen for the GIF, or more than [`MAX_EXPORT_FRAMES`] frames.
    pub fn prepare(s: &Session, p: &Value) -> Result<GifJob> {
        let cmd = "motion.export";
        crate::cmd::refuse_unknown_params(cmd, p)?;
        crate::board::refuse_on_board(s, cmd)?;
        let refused = |why: String| EngineError::Disabled(cmd.into(), why);
        let doc = s.doc()?;
        let node = opt_id(cmd, p, "node")?;
        let page = match (opt_id(cmd, p, "page")?, node) {
            (Some(page), _) => page,
            (None, Some(n)) => doc.page_of(n).ok_or(EngineError::NoNode(n))?,
            (None, None) => s.page()?,
        };
        if !doc.node(page).is_some_and(|n| n.is_page()) {
            return Err(bad(cmd, format!("{} is not a page", page.0)));
        }
        if motion::animated_nodes(doc, page).is_empty() {
            return Err(refused("the page has no animation: add keyframes or an animation on the timeline first".into()));
        }
        let node = match node {
            Some(n) if n != page && doc.page_of(n) == Some(page) => n,
            Some(n) => return Err(bad(cmd, format!("{} is not a layer on page {}", n.0, page.0))),
            None => gif_frames(doc, page).first().copied().ok_or_else(|| {
                refused("no visible top-level frame on the page holds its animation: pass the animated layer to export as `node`".into())
            })?,
        };
        let scale = num(p, "scale").unwrap_or(1.0).clamp(0.01, figcraft_doc::ExportSize::MAX_SCALE);
        let timeline = doc.timelines.get(&page).copied().unwrap_or_default().sanitized();
        // Whether the GIF repeats: chosen for this file alone, else as the timeline plays.
        let looping = match get(p, "loop") {
            None | Some(Value::Null) => timeline.looping,
            Some(Value::Bool(b)) => *b,
            Some(v) => return Err(bad(cmd, format!("`loop` must be true or false, not {v}"))),
        };
        // The GIF's rate: the timeline's, or one chosen for it; a lower one leaves frames out, so
        // a timeline faster than GIF plays needs one chosen.
        let fps = match export_fps(cmd, p, MAX_GIF_FPS)? {
            Some(f) => f,
            None if timeline.fps <= MAX_GIF_FPS => timeline.fps,
            None => {
                let lower = gif_fps_for(timeline.fps);
                return Err(refused(format!(
                    "a GIF plays at most {MAX_GIF_FPS} frames a second, so it can't keep every frame of this {} fps timeline: pass `fps` (1 to {MAX_GIF_FPS}) to export at a lower rate, such as {lower}, which keeps one frame in {}",
                    timeline.fps,
                    timeline.fps / lower
                )));
            }
        };
        // Counted before it is built; the last frame may still join the one before it.
        let count = motion::TimelineSettings { fps, ..timeline }.frame_count();
        let too_many = |n: u32| {
            refused(format!("{n} frames is more than the {MAX_EXPORT_FRAMES} one GIF export renders: shorten the timeline or lower the frame rate"))
        };
        if count > MAX_EXPORT_FRAMES + 1 {
            return Err(too_many(count));
        }
        let schedule = gif_schedule(timeline.duration_ms, fps);
        if schedule.len() as u32 > MAX_EXPORT_FRAMES {
            return Err(too_many(schedule.len() as u32));
        }
        let mut warnings = Vec::new();
        // The GIF keeps every frame of the timeline only when its rate is a multiple of the
        // timeline's (24 fps at 48 does; at 30, or 60 fps at 30, frames fall between its own), and
        // its last frame isn't one too short to play, joined to the one before it.
        if !fps.is_multiple_of(timeline.fps) {
            warnings.push(format!(
                "exported at {fps} fps, which doesn't fall on every frame of the timeline's {} fps: frames of the timeline between the GIF's are left out",
                timeline.fps
            ));
        } else if let Some(last) = timeline.frame_count().checked_sub(1)
            && u64::from(last) * u64::from(fps / timeline.fps) >= schedule.len() as u64
        {
            warnings.push(format!(
                "the timeline's last frame, at {} ms, plays for less than a GIF frame can, so it is left out",
                (f64::from(last) * 1000.0 / f64::from(timeline.fps)).round()
            ));
        }
        Ok(GifJob {
            doc: std::sync::Arc::clone(&s.ds()?.doc),
            page,
            node,
            scale,
            looping,
            fps,
            schedule,
            warnings,
            path: string(p, "path").map(std::path::PathBuf::from),
        })
    }

    /// The job, writing its GIF to `path`.
    pub fn write_to(self, path: std::path::PathBuf) -> GifJob {
        GifJob { path: Some(path), ..self }
    }

    /// Whether a command call is `motion.export` making a GIF: `format: "gif"`, or none.
    pub fn is_call(cmd: &str, p: &Value) -> bool {
        cmd == "motion.export"
            && match get(p, "format") {
                None | Some(Value::Null) => true,
                Some(Value::String(f)) => f.trim().eq_ignore_ascii_case("gif"),
                Some(_) => false,
            }
    }

    /// The GIF, written to `path` (under the file access roots of the thread it runs on) or
    /// returned as base64 `data`: the command's result. Each frame is the node as a PNG export
    /// draws it (fills hidden from exports left out) at the frame's time; `progress` hears (steps
    /// done, steps in all) after each of [`GifRun`]'s steps.
    pub fn run(self, progress: &dyn Fn(u32, u32)) -> Result<Value> {
        let mut run = self.start();
        loop {
            if let Some(done) = run.step() {
                return done;
            }
            let (done, all) = run.progress();
            progress(done, all);
        }
    }

    /// The export, to be done a step at a time ([`GifRun::step`]): where the thread that runs it
    /// can't wait for all of it (the browser's), it does a step a frame and stays responsive.
    pub fn start(self) -> GifRun {
        GifRun { job: self, measured: 0, area: None, encoding: None, drawn: 0, translucent: false }
    }
}

/// The visible top-level frames of `page` (not in a hidden section) that hold animation that plays
/// and shows, in reading order: the frames a GIF export of the page shows, the first of them unless
/// one is named. Tracks and clips switched off, and animation on hidden layers, don't count.
pub fn gif_frames(doc: &figcraft_doc::Document, page: figcraft_doc::NodeId) -> Vec<figcraft_doc::NodeId> {
    // A layer shows when it and every layer and section it sits in do.
    let shows = |n: figcraft_doc::NodeId| {
        std::iter::once(n).chain(doc.ancestors(n).into_iter().take_while(|&a| a != page)).all(|n| doc.node(n).is_some_and(|n| n.visible))
    };
    let plays = |n: figcraft_doc::NodeId| {
        doc.node(n).is_some_and(|n| n.motion.tracks.iter().any(|t| t.visible && !t.is_empty()) || n.motion.clips.iter().any(|c| c.visible))
    };
    doc.top_frames(page)
        .into_iter()
        .filter(|&f| shows(f))
        .filter(|&f| std::iter::once(f).chain(doc.subtree(f)).any(|n| plays(n) && shows(n)))
        .collect()
}

/// Where a [`GifRun`]'s encoder writes, so the bytes can be taken back once it is done.
struct GifSink(std::rc::Rc<std::cell::RefCell<Vec<u8>>>);

impl std::io::Write for GifSink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The encoder of a [`GifRun`] once its area is known: the bytes so far, the area and its size in
/// pixels, and the layers it draws over the page beneath them.
struct GifEncoding {
    encoder: image::codecs::gif::GifEncoder<GifSink>,
    bytes: std::rc::Rc<std::cell::RefCell<Vec<u8>>>,
    area: figcraft_geom::Rect,
    size: (f64, f64),
    drawn: Vec<figcraft_doc::NodeId>,
    backdrop: Vec<figcraft_doc::NodeId>,
}

/// A GIF export under way: each [`GifRun::step`] measures one frame (the area holds every frame's,
/// so whatever moves stays in), then, once all are measured, draws and encodes one.
pub struct GifRun {
    job: GifJob,
    measured: usize,
    area: Option<figcraft_geom::Rect>,
    encoding: Option<GifEncoding>,
    drawn: usize,
    translucent: bool,
}

impl GifRun {
    /// (steps done, steps in all): each frame is measured, then drawn.
    pub fn progress(&self) -> (u32, u32) {
        ((self.measured + self.drawn) as u32, 2 * self.job.schedule.len() as u32)
    }

    /// One step; `Some` with the command's result once the GIF is done, or why it failed (then it
    /// takes no more steps).
    pub fn step(&mut self) -> Option<Result<Value>> {
        match self.advance() {
            Ok(None) => None,
            Ok(Some(out)) => Some(Ok(out)),
            Err(e) => Some(Err(e)),
        }
    }

    fn advance(&mut self) -> Result<Option<Value>> {
        let refused = |why: String| EngineError::Disabled("motion.export".into(), why);
        let job = &self.job;
        let doc = &*job.doc;
        let pose = |t: f64| motion::evaluate_measured(doc, job.page, t, &LaidOutText);
        let frames = job.schedule.len();
        let ids = [job.node];
        let setting = figcraft_doc::ExportSetting::default();
        if let Some(&(t, _)) = job.schedule.get(self.measured) {
            if let Some(a) = super::file::export_area(&pose(t).for_export(), &ids, &setting) {
                self.area = Some(self.area.map_or(a, |b| b.union(a)));
            }
            self.measured += 1;
            return Ok(None);
        }
        let gif_err = |e: image::ImageError| EngineError::Other(format!("GIF: {e}"));
        if self.encoding.is_none() {
            let area = self.area.ok_or_else(|| refused("nothing to export".into()))?;
            let (w, h) = figcraft_render::area_pixels(area, job.scale);
            // The renderer's side limit, which is also under GIF's 65,535 px.
            let side = f64::from(figcraft_render::MAX_AREA_SIDE);
            if w > side || h > side || w * h * frames as f64 > MAX_EXPORT_PIXELS {
                return Err(refused(format!(
                    "{frames} frames of {w} x {h} px pass what one GIF export renders ({} px per side, {} megapixels in all): use a smaller scale, a shorter timeline or a lower frame rate",
                    figcraft_render::MAX_AREA_SIDE,
                    MAX_EXPORT_PIXELS as u64 >> 20
                )));
            }
            let bytes = std::rc::Rc::default();
            let mut encoder = image::codecs::gif::GifEncoder::new_with_speed(GifSink(std::rc::Rc::clone(&bytes)), 10);
            // Without the repeat block a GIF plays once.
            if job.looping {
                encoder.set_repeat(image::codecs::gif::Repeat::Infinite).map_err(gif_err)?;
            }
            let (drawn, backdrop) = (super::file::drawn_layers(doc, &ids, &setting), super::file::backdrop_layers(doc, &ids));
            self.encoding = Some(GifEncoding { encoder, bytes, area, size: (w, h), drawn, backdrop });
        }
        let Some(enc) = self.encoding.as_mut() else { return Ok(None) };
        if let Some(&(t, delay)) = job.schedule.get(self.drawn) {
            let posed = pose(t);
            let mut pix = figcraft_render::render_area_over(&posed.for_export(), &enc.drawn, &enc.backdrop, enc.area, job.scale)
                .ok_or_else(|| EngineError::Other("render failed".into()))?;
            doc.color_profile.conversion_to(figcraft_color::ColorProfile::Srgb).apply_pixels(pix.data_mut());
            let rgba = image::RgbaImage::from_raw(pix.width(), pix.height(), figcraft_render::to_rgba8(&pix))
                .ok_or_else(|| EngineError::Other("render failed".into()))?;
            self.translucent |= rgba.pixels().any(|px| px.0[3] != 0 && px.0[3] != 255);
            enc.encoder.encode_frame(image::Frame::from_parts(rgba, 0, 0, image::Delay::from_numer_denom_ms(delay * 10, 1))).map_err(gif_err)?;
            self.drawn += 1;
            return Ok(None);
        }
        // Done: dropping the encoder writes the GIF's end.
        let Some(GifEncoding { encoder, bytes, size: (w, h), .. }) = self.encoding.take() else { return Ok(None) };
        drop(encoder);
        let bytes = bytes.take();
        let mut warnings = job.warnings.clone();
        if self.translucent {
            warnings.push(
                "GIF pixels are either opaque or clear: semi-transparent pixels (soft edges, a fading layer over nothing) lose their transparency"
                    .to_string(),
            );
        }
        let mut out = match &job.path {
            Some(path) => {
                let path = path.to_string_lossy().into_owned();
                super::file::write(&path, &bytes)?;
                json!({"path": path, "bytes": bytes.len()})
            }
            None => {
                use base64::Engine as _;
                json!({"data": base64::engine::general_purpose::STANDARD.encode(&bytes)})
            }
        };
        out["format"] = json!("gif");
        out["frames"] = json!(frames);
        out["fps"] = json!(job.fps);
        out["width"] = json!(w);
        out["height"] = json!(h);
        out["warnings"] = json!(warnings);
        Ok(Some(out))
    }
}

fn motion_css(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "motion.export";
    let format = req_string(CMD, p, "format")?;
    let as_json = format.trim().eq_ignore_ascii_case("json");
    if format.trim().eq_ignore_ascii_case("svg") {
        return smil::export(s, p);
    }
    let kind = format.trim();
    if kind.eq_ignore_ascii_case("mp4") || kind.eq_ignore_ascii_case("webm") {
        #[cfg(not(target_arch = "wasm32"))]
        return video::export(s, p);
        #[cfg(target_arch = "wasm32")]
        return Err(bad(
            CMD,
            format!("{} export needs the desktop app or figcraft-cli: the browser version has no video encoder", kind.to_ascii_uppercase()),
        ));
    }
    if !as_json && !format.trim().eq_ignore_ascii_case("css") {
        return Err(bad(CMD, format!("`format` must be gif, css, json, svg, mp4 or webm, not `{format}`")));
    }
    let doc = s.doc()?;
    let node = opt_id(CMD, p, "node")?;
    if let Some(n) = node
        && doc.node(n).is_none()
    {
        return Err(EngineError::NoNode(n));
    }
    let page = match (opt_id(CMD, p, "page")?, node) {
        (Some(page), _) => page,
        (None, Some(n)) => doc.page_of(n).ok_or_else(|| bad(CMD, format!("layer {} is on no page", n.0)))?,
        (None, None) => s.page()?,
    };
    if !doc.node(page).is_some_and(|n| n.is_page()) {
        return Err(bad(CMD, format!("{} is not a page", page.0)));
    }
    let ids = match node {
        Some(n) if doc.page_of(n) != Some(page) => return Err(bad(CMD, format!("layer {} is not on page {}", n.0, page.0))),
        Some(n) => vec![n],
        None => motion::animated_nodes(doc, page),
    };
    if as_json {
        let file = json::timeline(doc, page, node, &ids)?;
        let layers = file["layers"].as_array().map_or(0, Vec::len);
        let text = serde_json::to_string_pretty(&file).map_err(|e| EngineError::Other(e.to_string()))?;
        let mut r = json!({"format": "json", "layers": layers});
        match string(p, "path") {
            Some(path) => {
                super::file::write(&path, text.as_bytes())?;
                r["path"] = json!(path);
                r["bytes"] = json!(text.len());
            }
            None => r["text"] = json!(text),
        }
        return Ok(r);
    }
    let out = crate::codegen::keyframes::motion_css(doc, page, &ids);
    if out.layers == 0 && out.warnings.is_empty() {
        let why = node.map_or_else(|| "nothing on this page has an animation".to_string(), |n| format!("layer {} has no animation", n.0));
        return Err(bad(CMD, format!("{why} CSS can play")));
    }
    let mut r = json!({"format": "css", "layers": out.layers, "warnings": out.warnings});
    match string(p, "path") {
        // Only what CSS can't animate is animated: the warnings say what, and no empty file is written.
        Some(path) if out.layers == 0 => {
            if let Some(w) = r["warnings"].as_array_mut() {
                w.push(json!(format!("nothing written to {path}: no layer has an animation CSS can play")));
            }
        }
        None if out.layers == 0 => r["text"] = json!(""),
        Some(path) => {
            super::file::write(&path, out.css.as_bytes())?;
            r["path"] = json!(path);
            r["bytes"] = json!(out.css.len());
        }
        None => r["text"] = json!(out.css),
    }
    Ok(r)
}

#[cfg(test)]
mod tests {
    use crate::Session;
    use serde_json::json;

    #[test]
    fn setting_the_defaults_takes_the_page_out_of_the_timelines() {
        let mut s = Session::new();
        let page = s.page().expect("a page");
        s.execute("motion.timeline", &json!({"duration": 5000, "fps": 30, "loop": true})).expect("set");
        assert!(s.doc().expect("doc").timelines.contains_key(&page));
        s.execute("motion.timeline", &json!({"duration": 2000, "fps": 60, "loop": false})).expect("reset");
        assert!(!s.doc().expect("doc").timelines.contains_key(&page), "a page at its defaults stays out of the file");
    }

    #[test]
    fn keyframes_clips_and_tracks_edit_through_their_commands() {
        let mut s = Session::new();
        let id = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).expect("rect")["id"].clone();
        let node = figcraft_doc::NodeId(id.as_u64().expect("id"));
        for t in [0, 500, 1000] {
            s.execute("motion.keyframe", &json!({"ids": [id], "property": "Opacity", "time": t, "value": {"Scalar": 0.5}})).expect("key");
        }
        let all = s.execute("motion.keyframe", &json!({"ids": [id], "all": true, "time": 250})).expect("all");
        assert_eq!(all["added"], 1, "`all` keys every track the layer has");
        // A key moves only between its neighbours.
        let moved = s.execute("motion.keyframeMove", &json!({"node": id, "property": "Opacity", "time": 500, "to": 5000})).expect("move");
        let to = moved["time"].as_u64().expect("time");
        assert!(to > 500 && to < 1000, "stopped before the next key: {to}");
        let eased = s.execute("motion.keyframeEase", &json!({"node": id, "property": "Opacity", "time": 0, "ease": "EaseIn"})).expect("ease");
        assert_eq!(eased["eased"], true);
        let delete = json!({"node": id, "property": "Opacity", "time": 0});
        assert_eq!(s.execute("motion.keyframeDelete", &delete).expect("delete")["removed"], true);
        assert_eq!(s.execute("motion.keyframeDelete", &delete).expect("delete again")["removed"], false);

        assert!(s.execute("motion.clip", &json!({"ids": [id], "kind": "Wobble"})).is_err());
        assert!(s.execute("motion.clip", &json!({"ids": [id], "kind": "Scale", "mode": "Sideways"})).is_err());
        let added = s.execute("motion.clip", &json!({"ids": [id], "kind": "Scale", "mode": "Custom", "time": 100})).expect("clip");
        let clip_id = added["clips"][0]["id"].clone();
        let mut clip = s.doc().expect("doc").node(node).expect("node").motion.clips[0].clone();
        clip.duration_ms = 900;
        s.execute("motion.clipUpdate", &json!({"node": id, "id": clip_id, "clip": clip})).expect("update");
        assert_eq!(s.doc().expect("doc").node(node).expect("node").motion.clips[0].duration_ms, 900);
        assert!(s.execute("motion.clipUpdate", &json!({"node": id, "id": 99, "clip": clip})).is_err());

        assert_eq!(s.execute("motion.track", &json!({"node": id, "property": "Opacity"})).expect("flip")["visible"], false);
        assert_eq!(s.execute("motion.track", &json!({"node": id, "property": "Opacity", "visible": true})).expect("show")["visible"], true);
        assert!(s.execute("motion.track", &json!({"node": id, "property": "Rotation"})).is_err(), "no such track");

        let remove = json!({"node": id, "id": clip_id});
        assert_eq!(s.execute("motion.clipDelete", &remove).expect("remove")["removed"], true);
        assert_eq!(s.execute("motion.clipDelete", &remove).expect("remove again")["removed"], false);
    }

    #[test]
    fn text_properties_key_a_text_layer_and_are_refused_elsewhere() {
        use figcraft_doc::anim::motion::{self, AnimProperty};
        let mut s = Session::new();
        let page = s.page().expect("a page");
        let text = s.execute("text.create", &json!({"text": "Hello", "x": 0, "y": 0, "props": {"fontSize": 12}})).expect("text")["id"].clone();
        let node = figcraft_doc::NodeId(text.as_u64().expect("id"));
        let rect = s.execute("shape.rectangle", &json!({"x": 0, "y": 40, "width": 10, "height": 10})).expect("rect")["id"].clone();
        s.execute("file.saveVersion", &json!({"name": "Before"})).expect("version");

        // Each edit is one undo step.
        let undo_depth = s.ds().expect("ds").history.undo.len();
        s.execute("motion.keyframe", &json!({"ids": [text], "property": "Font size", "time": 0})).expect("key from the layer");
        assert_eq!(s.ds().expect("ds").history.undo.len(), undo_depth + 1);
        s.execute("motion.keyframe", &json!({"ids": [text], "property": "font size", "time": 1000, "value": {"Scalar": 36.0}})).expect("key");
        s.execute("motion.keyframe", &json!({"ids": [text], "property": "Letter spacing", "time": 1000, "value": {"Scalar": 10.0}})).expect("key");
        s.undo().expect("undo");
        let doc = s.doc().expect("doc");
        let n = doc.node(node).expect("node");
        assert!(n.motion.track(AnimProperty::LetterSpacing).is_none(), "the undo took the letter spacing key back");
        assert_eq!(motion::value_at(n, AnimProperty::FontSize, 500.0), Some(motion::AnimValue::Scalar(24.0)));

        // Laid out again at the animated size, the auto-width box grows with it (its width only
        // where the fonts have glyph widths; the line height follows the size whatever the fonts).
        let at = |t: f64| {
            let out = motion::evaluate_measured(doc, page, t, &super::LaidOutText);
            let n = out.node(node).expect("node");
            (n.width, n.height)
        };
        let ((w0, h0), (w1, h1), (w2, h2)) = (at(0.0), at(500.0), at(1000.0));
        assert!(w0 <= w1 && w1 <= w2 && h0 < h1 && h1 < h2, "{w0}×{h0}, {w1}×{h1}, {w2}×{h2}");

        // A rectangle has no text to animate: refused with the reason, and nothing written.
        let err = s.execute("motion.keyframe", &json!({"ids": [rect], "property": "Font size", "value": {"Scalar": 20.0}})).expect_err("refused");
        assert!(err.to_string().contains("text layer"), "{err}");
        let mut m = motion::NodeMotion::default();
        m.ensure_track(AnimProperty::LineHeight).set_key(0, motion::AnimValue::Scalar(120.0), None);
        assert!(s.execute("motion.replace", &json!({"node": rect, "motion": m})).is_err());
        let r = figcraft_doc::NodeId(rect.as_u64().expect("id"));
        assert!(s.doc().expect("doc").node(r).expect("rect").motion.is_empty());

        // A read-only document refuses the edit.
        s.execute("version.preview", &json!({"index": 0})).expect("preview");
        assert!(s.execute("motion.keyframe", &json!({"ids": [text], "property": "Line height", "value": {"Scalar": 150.0}})).is_err());
    }

    /// All three text tracks played through the text layout itself: an auto-width layer and a
    /// fixed-width, auto-height one that wraps, both keyed from their defaults the way the
    /// inspector's diamonds key them.
    #[test]
    fn every_text_track_plays_through_the_text_layout() {
        use figcraft_doc::anim::motion::{self, AnimProperty, AnimValue};
        use figcraft_doc::{LetterSpacing, LineHeight, NodeId, TextAutoResize};
        let mut s = Session::new();
        let page = s.page().expect("a page");
        let words = "Motion lays this text out again at every frame of the timeline";
        let create = |s: &mut Session, extra: serde_json::Value| {
            let mut p = json!({"text": words, "x": 0, "y": 0, "props": {"fontSize": 12}});
            if let (Some(p), Some(e)) = (p.as_object_mut(), extra.as_object()) {
                p.extend(e.clone());
            }
            NodeId(s.execute("text.create", &p).expect("text")["id"].as_u64().expect("id"))
        };
        let hug = create(&mut s, json!({}));
        let wrap = create(&mut s, json!({"width": 120}));
        let doc = s.doc().expect("doc");
        let kinds = |id: NodeId| doc.node(id).and_then(|n| n.kind.text()).map(|t| (t.auto_resize, t.style.line_height));
        assert_eq!(kinds(hug), Some((TextAutoResize::WidthAndHeight, LineHeight::Auto)), "a default text");
        assert_eq!(kinds(wrap), Some((TextAutoResize::Height, LineHeight::Auto)));
        let auto = super::auto_line_height_percent(doc.node(hug).expect("hug")).expect("the font's line height");

        for id in [hug, wrap] {
            // The diamond: a key from the layer's own values, the Auto line height included.
            for prop in ["Font size", "Line height", "Letter spacing"] {
                let added = s.execute("motion.keyframe", &json!({"ids": [id.0], "property": prop, "time": 0})).expect("key");
                assert_eq!(added["added"], 1, "{prop} keyed on a default text");
            }
            for (prop, v) in [("Font size", 24.0), ("Line height", 200.0), ("Letter spacing", 10.0)] {
                s.execute("motion.keyframe", &json!({"ids": [id.0], "property": prop, "time": 1000, "value": {"Scalar": v}})).expect("key");
            }
        }
        let doc = s.doc().expect("doc");
        let first = doc.node(hug).and_then(|n| n.motion.track(AnimProperty::LineHeight)).map(|t| t.keys[0].value);
        assert_eq!(first, Some(AnimValue::Scalar(auto)), "the Auto line height keyed as its percentage");

        let frame = |t: f64| motion::evaluate_measured(doc, page, t, &super::LaidOutText);
        let (start, mid, end) = (frame(0.0), frame(500.0), frame(1000.0));
        for id in [hug, wrap] {
            // Keyed at its own values, the first frame shows the layer as it is.
            let (before, at0) = (doc.node(id).expect("node"), start.node(id).expect("node"));
            assert!((at0.width - before.width).abs() < 1e-6 && (at0.height - before.height).abs() < 1e-6, "no jump at the first key");
            let style = mid.node(id).and_then(|n| n.kind.text()).map(|t| t.style.clone()).expect("text");
            assert_eq!(style.font_size, 18.0, "halfway between 12 and 24");
            assert!(matches!(style.line_height, LineHeight::Percent(p) if (p - (auto + 200.0) / 2.0).abs() < 1e-9), "{:?}", style.line_height);
            assert_eq!(style.letter_spacing, LetterSpacing::Percent(5.0));
        }
        // Each frame's box is the one the layout gives its animated text.
        let lines = |doc: &figcraft_doc::Document, id: NodeId| {
            let n = doc.node(id).expect("node");
            figcraft_text::layout(n.kind.text().expect("text"), Some(120.0), None).lines.len()
        };
        let mut last = (0.0, 0.0, 0.0);
        for out in [&start, &mid, &end] {
            let (h, w) = (out.node(hug).expect("hug"), out.node(wrap).expect("wrap"));
            assert_eq!(Some((h.width, h.height)), figcraft_text::auto_size(h), "the auto-width box");
            let wrapped = figcraft_text::layout(w.kind.text().expect("text"), Some(120.0), None).height.max(1.0);
            assert_eq!((w.width, w.height), (120.0, wrapped), "the auto-height box keeps its width and wraps in it");
            assert!(h.width >= last.0 && h.height > last.1 && w.height > last.2, "the boxes grow with the text");
            last = (h.width, h.height, w.height);
        }
        // Where the fonts have glyph widths, the growing text also takes more lines.
        if start.node(hug).expect("hug").width > 1.0 {
            assert!(end.node(hug).expect("hug").width > start.node(hug).expect("hug").width);
            assert!(lines(&end, wrap) > lines(&start, wrap), "{} → {} lines", lines(&start, wrap), lines(&end, wrap));
        }
    }

    /// A text layer with a fractional px line height, keyed there; the playhead stays on the key.
    fn keyed_px_line_height() -> (Session, figcraft_doc::NodeId, figcraft_doc::NodeId) {
        let mut s = Session::new();
        let page = s.page().expect("a page");
        let r = s.execute("text.create", &json!({"text": "Two lines\nof text", "x": 0, "y": 0, "props": {"fontSize": 10, "lineHeight": 13.5}}));
        let text = figcraft_doc::NodeId(r.expect("text")["id"].as_u64().expect("id"));
        s.execute("motion.keyframe", &json!({"ids": [text.0], "property": "Line height", "time": 0})).expect("key");
        s.execute("motion.keyframe", &json!({"ids": [text.0], "property": "Line height", "time": 1000, "value": {"Scalar": 20.0}})).expect("key");
        (s, page, text)
    }

    /// The laid-out lines' height and the box of `text` at the first key.
    fn laid_out(s: &Session, page: figcraft_doc::NodeId, text: figcraft_doc::NodeId) -> (Vec<f64>, f64) {
        let out = figcraft_doc::anim::motion::evaluate_measured(s.doc().expect("doc"), page, 0.0, &super::LaidOutText);
        let n = out.node(text).expect("text");
        let lines = figcraft_text::layout(n.kind.text().expect("text"), None, None).lines.iter().map(|l| l.height).collect();
        (lines, n.height)
    }

    #[test]
    fn a_px_line_height_key_lays_out_the_same_whatever_unit_the_layer_takes() {
        use figcraft_doc::anim::motion::{AnimProperty, TextUnit};
        let (mut s, page, text) = keyed_px_line_height();
        let track = s.doc().expect("doc").node(text).and_then(|n| n.motion.track(AnimProperty::LineHeight)).cloned().expect("track");
        assert_eq!((track.unit, track.keys[0].value), (TextUnit::Pixels, figcraft_doc::anim::motion::AnimValue::Scalar(13.5)));
        let keyed = laid_out(&s, page, text);
        assert!(!keyed.0.is_empty() && keyed.0.iter().all(|h| *h == 13.5), "13.5 px lines, the fraction kept: {:?}", keyed.0);
        // The layer goes to a percentage (laid out in whole pixels) and to Auto: the key, at the
        // playhead, still lays the lines out 13.5 px apart, and the box stays.
        for lh in [json!("135%"), json!("auto"), json!(20)] {
            s.execute("node.set", &json!({"id": text.0, "props": {"lineHeight": lh}})).expect("base edit");
            assert_eq!(laid_out(&s, page, text), keyed, "the layer at {lh}");
        }
    }

    #[test]
    fn a_run_with_its_own_line_height_follows_an_auto_layers_animation() {
        use figcraft_doc::LineHeight;
        use figcraft_doc::anim::motion::{self, TextMeasure};
        let mut s = Session::new();
        let page = s.page().expect("a page");
        let r = s.execute("text.create", &json!({"text": "Auto and twenty", "x": 0, "y": 0, "props": {"fontSize": 10}}));
        let text = figcraft_doc::NodeId(r.expect("text")["id"].as_u64().expect("id"));
        s.execute("text.style", &json!({"id": text.0, "start": 0, "end": 4, "lineHeight": 20})).expect("run");
        // The layer's Auto line height keyed where the font lays it out, then 50% more.
        s.execute("motion.keyframe", &json!({"ids": [text.0], "property": "Line height", "time": 0})).expect("key");
        let doc = s.doc().expect("doc");
        let n = doc.node(text).expect("text");
        assert_eq!(n.kind.text().map(|t| t.style.line_height), Some(LineHeight::Auto));
        let auto = super::auto_line_height_percent(n).expect("Auto in %");
        let auto_px = super::LaidOutText.auto_line_height(&n.kind.text().expect("text").style).expect("Auto in px");
        s.execute("motion.keyframe", &json!({"ids": [text.0], "property": "Line height", "time": 1000, "value": {"Scalar": auto + 50.0}}))
            .expect("key");
        let doc = s.doc().expect("doc");
        let at = |t: f64| {
            let out = motion::evaluate_measured(doc, page, t, &super::LaidOutText);
            let td = out.node(text).and_then(|n| n.kind.text()).cloned().expect("text");
            let run = td.runs.iter().find(|r| r.start == 0).map(|r| r.style.line_height).expect("the 20 px run");
            (td.style.line_height, run)
        };
        // At its own key the run keeps its 20 px; 50% (5 px at 10 px) later it is 25 px.
        let px = |lh: LineHeight| lh.resolve(10.0, 0.0);
        let (layer0, run0) = at(0.0);
        assert!((px(layer0) - auto_px).abs() < 1e-9 && (px(run0) - 20.0).abs() < 1e-9, "{layer0:?} {run0:?}");
        let (layer1, run1) = at(1000.0);
        assert!((px(layer1) - (auto_px + 5.0)).abs() < 1e-9 && (px(run1) - 25.0).abs() < 1e-9, "{layer1:?} {run1:?}");
    }

    /// A sound file added to the page's timeline: kept as it is, moved, trimmed, saved and loaded,
    /// and its file gone with its last track.
    #[test]
    fn an_audio_track_is_added_moved_trimmed_and_kept_with_the_file() {
        use base64::Engine as _;
        let mut s = Session::new();
        let page = s.page().expect("a page");
        let wav = figcraft_format::audio::test_wav(2000, 8000);
        let data = base64::engine::general_purpose::STANDARD.encode(&wav);
        let undo_depth = s.ds().expect("ds").history.undo.len();
        let added = s.execute("motion.audio", &json!({"data": data, "name": "Tune.wav", "start": 250})).expect("add");
        assert_eq!(s.ds().expect("ds").history.undo.len(), undo_depth + 1, "one undo step");
        assert_eq!((added["name"].as_str(), added["start_ms"].as_u64(), added["length_ms"].as_u64()), (Some("Tune.wav"), Some(250), Some(2000)));
        let id = added["id"].clone();
        let source = added["source"].as_str().expect("source").to_string();
        assert_eq!(s.doc().expect("doc").images.get(&source).and_then(|i| i.bytes()).as_deref(), Some(&wav), "the file kept as it is");

        // Moved and trimmed; a trim past the file's end stops there.
        let t = s.execute("motion.audioUpdate", &json!({"id": id, "start": 1000, "trimIn": 500, "trimOut": 99_999, "volume": 3})).expect("edit");
        assert_eq!(
            (t["start_ms"].as_u64(), t["trim_in_ms"].as_u64(), t["trim_out_ms"].as_u64(), t["volume"].as_f64()),
            (Some(1000), Some(500), Some(2000), Some(1.0))
        );
        assert!(s.execute("motion.audioUpdate", &json!({"id": 7, "start": 0})).is_err(), "no such track");

        // Saved and loaded: the track and its file come back.
        let bytes = figcraft_format::save_bytes(s.doc().expect("doc"), None).expect("save");
        let (back, _) = figcraft_format::load_bytes(&bytes).expect("load");
        assert_eq!(
            figcraft_doc::anim::motion::audio_of(back.node(page).expect("page")),
            figcraft_doc::anim::motion::audio_of(s.doc().expect("doc").node(page).expect("page"))
        );
        assert_eq!(back.images.get(&source).and_then(|i| i.bytes()).as_deref(), Some(&wav));

        assert_eq!(s.execute("motion.audioDelete", &json!({"id": id})).expect("delete")["removed"], true);
        assert!(!s.doc().expect("doc").images.contains_key(&source), "the file went with its last track");
        s.undo().expect("undo");
        assert!(s.doc().expect("doc").images.contains_key(&source), "and comes back with it");
    }

    /// A duplicated page plays the same sound, from the same file, which stays while either page
    /// still has a track on it.
    #[test]
    fn a_duplicated_page_keeps_its_audio_on_the_same_file() {
        use base64::Engine as _;
        let mut s = Session::new();
        let page = s.page().expect("a page");
        let data = base64::engine::general_purpose::STANDARD.encode(figcraft_format::audio::test_wav(500, 8000));
        let added = s.execute("motion.audio", &json!({"data": data, "start": 100})).expect("add");
        let source = added["source"].as_str().expect("source").to_string();
        let copy = s.execute("page.duplicate", &json!({"id": page.0})).expect("duplicate")["id"].clone();
        let copy = figcraft_doc::NodeId(copy.as_u64().expect("id"));
        let doc = s.doc().expect("doc");
        let audio = |p| figcraft_doc::anim::motion::audio_of(doc.node(p).expect("page")).to_vec();
        assert_eq!(audio(copy), audio(page), "the copy has the same tracks");

        s.execute("motion.audioDelete", &json!({"id": added["id"], "page": page.0})).expect("delete");
        assert!(s.doc().expect("doc").images.contains_key(&source), "the copy still plays the file");
        s.execute("motion.audioDelete", &json!({"id": added["id"], "page": copy.0})).expect("delete");
        assert!(!s.doc().expect("doc").images.contains_key(&source), "gone with the last track on it");
    }

    #[test]
    fn what_is_not_a_sound_file_is_refused_and_nothing_is_kept() {
        let mut s = Session::new();
        let err = s.execute("motion.audio", &json!({"data": "bm90IHNvdW5k", "name": "notes.txt"})).expect_err("refused");
        assert!(err.to_string().contains("can't be read"), "{err}");
        let rect = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).expect("rect")["id"].clone();
        assert!(s.execute("motion.audio", &json!({"page": rect, "data": "bm90IHNvdW5k"})).is_err(), "only a page takes audio");
        assert!(s.doc().expect("doc").images.is_empty());
    }

    /// A track longer than the timeline, or moved past its end, lengthens it so all of it plays;
    /// never past the longest timeline a page can have.
    #[test]
    fn the_timeline_grows_to_hold_a_long_or_moved_track() {
        use base64::Engine as _;
        let mut s = Session::new();
        let page = s.page().expect("a page");
        let duration = |s: &Session| s.doc().expect("doc").timelines.get(&page).copied().unwrap_or_default().duration_ms;
        let before = duration(&s);
        let data = base64::engine::general_purpose::STANDARD.encode(figcraft_format::audio::test_wav(before + 3000, 8000));
        let added = s.execute("motion.audio", &json!({"data": data})).expect("add");
        let end = |t: &serde_json::Value| {
            t["start_ms"].as_u64().unwrap_or(0) + t["trim_out_ms"].as_u64().unwrap_or(0) - t["trim_in_ms"].as_u64().unwrap_or(0)
        };
        assert!(u64::from(duration(&s)) >= end(&added) && end(&added) > u64::from(before), "a long import fits");

        let moved = s.execute("motion.audioUpdate", &json!({"id": added["id"], "start": duration(&s) + 5000})).expect("move");
        assert!(u64::from(duration(&s)) >= end(&moved), "a move past the end fits");

        let far = s.execute("motion.audioUpdate", &json!({"id": added["id"], "start": u32::MAX})).expect("move far");
        let max = figcraft_doc::anim::motion::TimelineSettings::MAX_DURATION_MS;
        assert!(end(&far) <= u64::from(max) && duration(&s) == max, "kept within the longest timeline");
    }

    /// An `id` that is not a whole track number is refused, not read as track 0.
    #[test]
    fn an_invalid_track_id_changes_nothing() {
        use base64::Engine as _;
        let mut s = Session::new();
        let page = s.page().expect("a page");
        let data = base64::engine::general_purpose::STANDARD.encode(figcraft_format::audio::test_wav(500, 8000));
        assert_eq!(s.execute("motion.audio", &json!({"data": data})).expect("add")["id"], 0);
        let kept = |s: &Session| {
            let doc = s.doc().expect("doc");
            (figcraft_doc::anim::motion::audio_of(doc.node(page).expect("page")).to_vec(), doc.images.len())
        };
        let before = kept(&s);
        for id in [json!(-1), json!(0.5), json!(1e12), json!(false), json!(true)] {
            assert!(s.execute("motion.audioUpdate", &json!({"id": id, "start": 300})).is_err(), "update {id}");
            assert!(s.execute("motion.audioDelete", &json!({"id": id})).is_err(), "delete {id}");
        }
        assert_eq!(kept(&s), before);
    }

    /// Two frames holding a "Card" that moves, widens and fades, and an "Extra" only the first has.
    fn two_states() -> (Session, figcraft_doc::NodeId, figcraft_doc::NodeId, figcraft_doc::NodeId, figcraft_doc::NodeId, figcraft_doc::NodeId) {
        let mut s = Session::new();
        let mut make = |cmd: &str, p: serde_json::Value| figcraft_doc::NodeId(s.execute(cmd, &p).expect(cmd)["id"].as_u64().expect("id"));
        let a = make("frame.create", json!({"x": 0, "y": 0, "width": 400, "height": 300}));
        let b = make("frame.create", json!({"x": 500, "y": 0, "width": 400, "height": 300}));
        let card = make(
            "shape.rectangle",
            json!({"parent": a, "x": 10, "y": 20, "width": 100, "height": 50, "props": {"name": "Card", "fills": ["#FF0000"]}}),
        );
        let target = make(
            "shape.rectangle",
            json!({"parent": b, "x": 560, "y": 20, "width": 180, "height": 50, "props": {"name": "Card", "fills": ["#FF0000"], "opacity": 0.4}}),
        );
        let extra = make("shape.rectangle", json!({"parent": a, "x": 10, "y": 200, "width": 20, "height": 20, "props": {"name": "Extra"}}));
        (s, a, b, card, target, extra)
    }

    #[test]
    fn two_states_key_only_what_differs_and_play_into_the_second() {
        use figcraft_doc::anim::motion::{self, AnimProperty};
        let (mut s, a, b, card, target, extra) = two_states();
        let page = s.page().expect("a page");
        let undo_depth = s.ds().expect("ds").history.undo.len();
        let out = s.execute("motion.fromStates", &json!({"from": a.0, "to": b.0})).expect("keys");
        assert_eq!(s.ds().expect("ds").history.undo.len(), undo_depth + 1, "one undo step");
        assert_eq!(out["unmatched"], 1);
        assert_eq!(out["unmatchedLayers"], json!([extra.0]));

        let doc = s.doc().expect("doc");
        let n = doc.node(card).expect("card");
        let mut props: Vec<AnimProperty> = n.motion.tracks.iter().map(|t| t.property).collect();
        props.sort();
        assert_eq!(props, [AnimProperty::Position, AnimProperty::Width, AnimProperty::Opacity]);
        for t in &n.motion.tracks {
            assert_eq!(t.keys.iter().map(|k| k.time_ms).collect::<Vec<_>>(), [0, 300], "{:?}", t.property);
            assert_eq!(t.keys[0].easing, motion::Ease::EaseOut);
        }
        assert!(doc.node(extra).expect("extra").motion.is_empty(), "an unmatched layer takes no keys");

        // Played to the end, the card is the second frame's.
        let end = motion::evaluate(doc, page, 300.0);
        let (played, goal) = (end.node(card).expect("card"), doc.node(target).expect("target"));
        assert_eq!((played.width, played.opacity), (goal.width, goal.opacity));
        assert_eq!(motion::base_position(played), motion::base_position(goal), "at the same place in its frame");
        let start = motion::evaluate(doc, page, 0.0);
        assert_eq!(motion::base_position(start.node(card).expect("card")), motion::base_position(n), "no jump at the first key");

        s.undo().expect("undo");
        assert!(s.doc().expect("doc").node(card).expect("card").motion.is_empty(), "one undo takes every key back");
    }

    #[test]
    fn two_states_grow_the_timeline_and_refuse_what_is_not_two_frames() {
        let (mut s, a, b, card, ..) = two_states();
        let page = s.page().expect("a page");
        s.execute("motion.fromStates", &json!({"from": a.0, "to": b.0, "time": 1900, "duration": 600, "ease": "Linear"})).expect("keys");
        assert_eq!(s.doc().expect("doc").timelines.get(&page).map(|t| t.duration_ms), Some(2500), "the timeline reaches the last key");
        for bad in [json!({"from": a.0, "to": a.0}), json!({"from": card.0, "to": b.0}), json!({"from": a.0, "to": b.0, "duration": 0})] {
            assert!(s.execute("motion.fromStates", &bad).is_err(), "{bad}");
        }
    }

    /// A key already inside the span would cut the generated segment short: the command refuses and
    /// leaves every track as it was; outside the span, the user's keys stay beside the new ones.
    #[test]
    fn two_states_refuse_a_key_inside_the_span_and_keep_those_outside() {
        let (mut s, a, b, card, ..) = two_states();
        s.execute("motion.keyframe", &json!({"ids": [card.0], "property": "Opacity", "time": 150, "value": {"Scalar": 0.9}})).expect("key");
        let before = s.doc().expect("doc").node(card).expect("card").motion.clone();
        let err = s.execute("motion.fromStates", &json!({"from": a.0, "to": b.0})).expect_err("refused");
        assert!(err.to_string().contains("150"), "{err}");
        assert_eq!(s.doc().expect("doc").node(card).expect("card").motion, before, "nothing written");

        let out = s.execute("motion.fromStates", &json!({"from": a.0, "to": b.0, "time": 500})).expect("after the key");
        assert_eq!(out["keyedLayers"], json!([card.0]));
        let n = s.doc().expect("doc").node(card).expect("card");
        let opacity = n.motion.track(figcraft_doc::anim::motion::AnimProperty::Opacity).expect("opacity");
        assert_eq!(opacity.keys.iter().map(|k| k.time_ms).collect::<Vec<_>>(), [150, 500, 800]);
    }

    /// A 100×50 rectangle at (10, 20) on a 1 s timeline, its id and the layer's node id.
    fn card() -> (Session, serde_json::Value) {
        let mut s = Session::new();
        let id = s.execute("shape.rectangle", &json!({"x": 10, "y": 20, "width": 100, "height": 50})).expect("rect")["id"].clone();
        s.execute("node.set", &json!({"id": id, "props": {"name": "Card"}})).expect("name");
        s.execute("motion.timeline", &json!({"duration": 1000})).expect("timeline");
        (s, id)
    }

    fn key(s: &mut Session, id: &serde_json::Value, property: &str, time: u32, value: serde_json::Value) {
        s.execute("motion.keyframe", &json!({"ids": [id], "property": property, "time": time, "value": value})).expect("key");
    }

    fn ease(s: &mut Session, id: &serde_json::Value, property: &str, ease: serde_json::Value) {
        s.execute("motion.keyframeEase", &json!({"node": id, "property": property, "time": 0, "ease": ease})).expect("ease");
    }

    fn css_of(s: &mut Session, p: serde_json::Value) -> String {
        let r = s.execute("motion.export", &p).expect("export");
        assert_eq!(r["format"], "css");
        r["text"].as_str().expect("text").to_string()
    }

    /// Checks `css` is a stylesheet of `@keyframes` rules whose stops are percentages and class
    /// rules, every block holding `property: value;` declarations with balanced brackets, and every
    /// class playing a defined `@keyframes`. Returns the stop count of each `@keyframes`.
    fn parse_css(css: &str) -> Result<Vec<usize>, String> {
        #[derive(PartialEq)]
        enum At {
            Top,
            Keyframes,
            Decls,
        }
        let (mut plain, mut rest) = (String::new(), css);
        while let Some(i) = rest.find("/*") {
            plain.push_str(&rest[..i]);
            let end = rest[i + 2..].find("*/").ok_or("a comment left open")?;
            rest = &rest[i + 2 + end + 2..];
        }
        plain.push_str(rest);
        let ident = |s: &str| s.starts_with(|c: char| c.is_ascii_lowercase()) && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        let (mut stack, mut buf, mut stops) = (vec![At::Top], String::new(), Vec::new());
        let (mut defined, mut played, mut classes) = (Vec::new(), Vec::new(), Vec::new());
        for c in plain.chars() {
            match c {
                '{' => {
                    let prelude = buf.trim().to_string();
                    buf.clear();
                    let next = match stack.last() {
                        // A second rule of a name would override the first: each name is used once.
                        Some(At::Top) if prelude.strip_prefix("@keyframes ").is_some_and(ident) => {
                            let name = prelude["@keyframes ".len()..].to_string();
                            if defined.contains(&name) {
                                return Err(format!("@keyframes {name} twice"));
                            }
                            defined.push(name);
                            stops.push(0);
                            At::Keyframes
                        }
                        Some(At::Top) if prelude.strip_prefix('.').is_some_and(ident) => {
                            if classes.contains(&prelude) {
                                return Err(format!("{prelude} twice"));
                            }
                            classes.push(prelude);
                            At::Decls
                        }
                        Some(At::Keyframes) => {
                            let pct: f64 = prelude.strip_suffix('%').and_then(|v| v.parse().ok()).ok_or(format!("stop `{prelude}`"))?;
                            if !(0.0..=100.0).contains(&pct) {
                                return Err(format!("stop {pct}% out of range"));
                            }
                            *stops.last_mut().ok_or("no keyframes")? += 1;
                            At::Decls
                        }
                        _ => return Err(format!("unexpected block `{prelude}`")),
                    };
                    stack.push(next);
                }
                ';' => {
                    if stack.last() != Some(&At::Decls) {
                        return Err(format!("declaration `{buf}` outside a block"));
                    }
                    let (name, value) = buf.split_once(':').ok_or(format!("`{buf}` is no declaration"))?;
                    let (name, value) = (name.trim(), value.trim());
                    let depth = value.chars().try_fold(0i32, |d, c| match c {
                        '(' => Some(d + 1),
                        ')' => (d > 0).then_some(d - 1),
                        _ => Some(d),
                    });
                    if !ident(name) || value.is_empty() || depth != Some(0) || !value_ok(name, value) {
                        return Err(format!("bad declaration `{name}: {value}`"));
                    }
                    if name == "animation-name" {
                        played.push(value.to_string());
                    }
                    buf.clear();
                }
                '}' => {
                    if !buf.trim().is_empty() || stack.len() < 2 {
                        return Err(format!("unexpected `}}` after `{buf}`"));
                    }
                    stack.pop();
                    buf.clear();
                }
                c => buf.push(c),
            }
        }
        if stack.len() != 1 || !buf.trim().is_empty() {
            return Err("unclosed block".into());
        }
        if let Some(p) = played.iter().find(|p| !defined.contains(p)) {
            return Err(format!("`{p}` plays no @keyframes"));
        }
        Ok(stops)
    }

    /// Whether `value` is valid CSS for `name`, by the grammar of each property the export writes
    /// (CSS Animations, Transforms, Easing Functions, Color, Backgrounds and Filter Effects).
    fn value_ok(name: &str, value: &str) -> bool {
        // Any number, and the non-negative ones sizes, radii, line heights and blurs take.
        const N: &str = r"-?(?:\d+|\d*\.\d+)";
        const P: &str = r"(?:\d+|\d*\.\d+)";
        let alpha = r"(?:0|1|0?\.\d+)";
        let color = format!(r"(?:#[0-9A-Fa-f]{{6}}(?:[0-9A-Fa-f]{{2}})?|rgba\(\d{{1,3}}, \d{{1,3}}, \d{{1,3}}, {alpha}\))");
        let shadow = format!(r"(?:inset )?{N}px {N}px {P}px {N}px {color}");
        let pattern = match name {
            "transform" => format!(r"translate\({N}px, {N}px\) rotate\({N}deg\) scale\({N}, {N}\)"),
            "opacity" => alpha.into(),
            "width" | "height" | "border-radius" | "font-size" => format!(r"{P}px"),
            "line-height" => format!(r"{P}(?:px|%)"),
            "letter-spacing" => format!(r"{N}(?:px|em)"),
            "color" | "background-color" => color,
            "box-shadow" => format!(r"{shadow}(?:, {shadow})*"),
            "filter" => format!(r"blur\({P}px\)"),
            "animation-timing-function" => {
                let bezier = format!(r"cubic-bezier\((?:0|1|0?\.\d+), {N}, (?:0|1|0?\.\d+), {N}\)");
                format!(r"linear|steps\(1, (?:start|end)\)|{bezier}|linear\({N}(?:, {N})+\)")
            }
            "animation-name" => "[a-z][a-z0-9-]*".into(),
            "animation-duration" => r"\d+ms".into(),
            "animation-iteration-count" => r"infinite|\d+".into(),
            "animation-fill-mode" => "both".into(),
            "transform-origin" => "center".into(),
            _ => return false,
        };
        regex::Regex::new(&format!("^(?:{pattern})$")).expect("pattern").is_match(value)
    }

    /// The declarations of the stop at `pct`% in `css`.
    fn stop<'a>(css: &'a str, pct: &str) -> &'a str {
        let at = css.find(&format!("  {pct}% {{")).unwrap_or_else(|| panic!("no {pct}% stop:\n{css}"));
        css[at..].split('}').next().unwrap_or("")
    }

    #[test]
    fn the_value_grammar_refuses_what_a_browser_would_drop() {
        for (name, value) in [
            ("opacity", "1.5"),
            ("animation-timing-function", "cubic-bezier(1.2, 0, 0.5, 1)"),
            ("animation-timing-function", "linear(0)"),
            ("transform", "translate(1px) rotate(2deg) scale(1, 1)"),
            ("width", "12"),
            ("width", "-1px"),
            ("line-height", "-120%"),
            ("filter", "blur(-2px)"),
            ("box-shadow", "0px 4px -8px 0px #000000"),
            ("color", "#12345"),
            ("color", "rgba(0, 0, 0, 2)"),
        ] {
            assert!(!value_ok(name, value), "{name}: {value}");
        }
        assert!(value_ok("animation-timing-function", "linear(0, 0.5, 1.0213, 1)"));
        assert!(value_ok("box-shadow", "0px 4px 8px 0px rgba(0, 0, 0, 0.25), inset 1px 1px 0px 0px #FFFFFF"));
    }

    #[test]
    fn a_move_and_fade_exports_as_one_eased_keyframes_rule() {
        let (mut s, id) = card();
        key(&mut s, &id, "Position", 0, json!({"Vec2": {"x": 10.0, "y": 20.0}}));
        key(&mut s, &id, "Position", 1000, json!({"Vec2": {"x": 110.0, "y": 20.0}}));
        key(&mut s, &id, "Opacity", 0, json!({"Scalar": 0.0}));
        key(&mut s, &id, "Opacity", 1000, json!({"Scalar": 1.0}));
        ease(&mut s, &id, "Position", json!("EaseInOut"));
        ease(&mut s, &id, "Opacity", json!("EaseInOut"));
        let css = css_of(&mut s, json!({"format": "css"}));
        assert_eq!(parse_css(&css), Ok(vec![2]), "one rule, stops at 0% and 100% only:\n{css}");
        assert!(css.contains("@keyframes card-motion") && css.contains(".card {"), "the layer's class name:\n{css}");
        assert!(css.contains("0% {") && css.contains("100% {"));
        assert!(css.contains("translate(0px, 0px)") && css.contains("translate(100px, 0px)"), "moves 100 px:\n{css}");
        assert!(css.contains("opacity: 0;") && css.contains("opacity: 1;"));
        assert!(css.contains("animation-timing-function: cubic-bezier(0.42, 0, 0.58, 1);"));
        assert!(css.contains("animation-duration: 1000ms;") && css.contains("animation-iteration-count: 1;"));
        assert!(css.contains("animation-fill-mode: both;"));

        // A looping timeline plays forever; the layer alone gives the same rule.
        s.execute("motion.timeline", &json!({"loop": true})).expect("loop");
        let alone = css_of(&mut s, json!({"format": "CSS", "node": id}));
        assert!(alone.contains("animation-iteration-count: infinite;"), "{alone}");
        assert!(s.execute("motion.export", &json!({"format": "lottie"})).is_err(), "only gif and css");
    }

    #[test]
    fn a_spring_eases_through_a_linear_curve() {
        let (mut s, id) = card();
        key(&mut s, &id, "Opacity", 0, json!({"Scalar": 0.0}));
        key(&mut s, &id, "Opacity", 1000, json!({"Scalar": 1.0}));
        ease(&mut s, &id, "Opacity", json!("SpringBouncy"));
        let css = css_of(&mut s, json!({"format": "css"}));
        parse_css(&css).expect("parses");
        let curve = css.split("linear(").nth(1).and_then(|r| r.split(')').next()).expect("a linear() curve");
        let ys: Vec<f64> = curve.split(", ").map(|v| v.parse().expect("number")).collect();
        assert!(ys.len() > 10 && ys[0] == 0.0 && ys[ys.len() - 1] == 1.0, "{curve}");
        assert!(ys.iter().any(|y| *y > 1.0), "a bouncy spring overshoots: {curve}");
    }

    #[test]
    fn a_clip_writes_stops_at_its_ends_and_split_curves_are_sampled() {
        let (mut s, id) = card();
        s.execute("motion.clip", &json!({"ids": [id], "kind": "Position", "mode": "In", "time": 200})).expect("clip");
        let css = css_of(&mut s, json!({"format": "css"}));
        // 0, the clip's start and end (200 and 700 ms), and the timeline's end.
        assert_eq!(parse_css(&css), Ok(vec![4]), "{css}");
        assert!(css.contains("20% {") && css.contains("70% {"));
        assert!(css.contains("cubic-bezier(0, 0, 0.58, 1)"), "the clip's ease out:\n{css}");

        // A key in the middle of the clip splits its curve: sampled into linear stops.
        key(&mut s, &id, "Opacity", 0, json!({"Scalar": 1.0}));
        key(&mut s, &id, "Opacity", 400, json!({"Scalar": 0.5}));
        let split = css_of(&mut s, json!({"format": "css"}));
        let stops = parse_css(&split).expect("parses");
        assert!(stops[0] > 6, "sampled between the clip's ends: {stops:?}\n{split}");
        assert!(!split.contains("cubic-bezier"), "no curve stands for both:\n{split}");
    }

    #[test]
    fn what_css_cannot_animate_is_listed_in_the_warnings() {
        let (mut s, id) = card();
        let gradient = json!({"type": "linearGradient", "stops": ["#ff0000", "#0000ff"]});
        s.execute("node.set", &json!({"ids": [id], "fills": [gradient]})).expect("gradient");
        key(&mut s, &id, "Stop 1 color", 0, json!({"Color": {"r": 1.0, "g": 0.0, "b": 0.0, "a": 1.0}}));
        key(&mut s, &id, "Width", 0, json!({"Scalar": 100.0}));
        key(&mut s, &id, "Width", 1000, json!({"Scalar": 200.0}));
        let r = s.execute("motion.export", &json!({"format": "css"})).expect("export");
        let warnings = r["warnings"].to_string();
        assert!(warnings.contains("Stop 1 color"), "{warnings}");
        let css = r["text"].as_str().expect("text");
        assert!(css.contains("width: 200px;") && !css.contains("gradient"), "{css}");

        // A layer with nothing CSS can play is refused, with the reason.
        let other = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).expect("rect")["id"].clone();
        assert!(s.execute("motion.export", &json!({"format": "css", "node": other})).is_err());
    }

    #[test]
    fn layers_sharing_a_name_keep_the_classes_the_pages_html_code_gives_them() {
        let mut s = Session::new();
        let page = s.page().expect("a page").0;
        s.execute("motion.timeline", &json!({"duration": 1000})).expect("timeline");
        // Two cards in one frame, a third in another frame: the first card isn't animated.
        let mut cards = Vec::new();
        for (x, count) in [(0, 2), (300, 1)] {
            let frame = json!({"type": "frame", "x": x, "y": 0, "width": 200, "height": 200});
            let frame = s.execute("node.create", &frame).expect("frame")["id"].clone();
            for y in (0..count).map(|i| i * 100) {
                let p = json!({"type": "rectangle", "parent": frame, "x": 0, "y": y, "width": 50, "height": 50, "name": "Card"});
                cards.push(s.execute("node.create", &p).expect("card")["id"].clone());
            }
        }
        for card in &cards[1..] {
            key(&mut s, card, "Opacity", 0, json!({"Scalar": 0.0}));
            key(&mut s, card, "Opacity", 1000, json!({"Scalar": 1.0}));
        }
        let html =
            s.execute("inspect.code", &json!({"id": page, "language": "html"})).expect("html")["code"].as_str().unwrap_or_default().to_string();
        let css = css_of(&mut s, json!({"format": "css"}));
        assert_eq!(parse_css(&css).map(|stops| stops.len()), Ok(2), "two rules, each of its own name:\n{css}");
        for class in [".card-2 {", ".card-3 {"] {
            assert!(html.contains(class) && css.contains(class), "{class} in the page's code and in the export:\n{html}\n{css}");
        }
        assert!(!css.contains(".card {"), "the first card isn't animated:\n{css}");
        // One layer alone keeps the class it has on the page.
        let alone = css_of(&mut s, json!({"format": "css", "node": cards[2]}));
        assert!(alone.contains(".card-3 {"), "{alone}");
    }

    #[test]
    fn every_mapped_property_is_valid_css() {
        let (mut s, id) = card();
        s.execute("effect.add", &json!({"ids": [id], "type": "dropShadow"})).expect("shadow");
        s.execute("effect.add", &json!({"ids": [id], "type": "layerBlur"})).expect("blur");
        for (property, from, to) in [
            ("Scale", json!({"Vec2": {"x": 1.0, "y": 1.0}}), json!({"Vec2": {"x": 1.5, "y": 0.5}})),
            ("Rotation", json!({"Scalar": 0.0}), json!({"Scalar": 90.0})),
            ("Height", json!({"Scalar": 50.0}), json!({"Scalar": 80.0})),
            ("Corner radius", json!({"Scalar": 0.0}), json!({"Scalar": 12.0})),
            ("Fill", json!({"Color": {"r": 1.0, "g": 0.0, "b": 0.0, "a": 1.0}}), json!({"Color": {"r": 0.0, "g": 0.0, "b": 1.0, "a": 0.5}})),
            ("Shadow X", json!({"Scalar": 0.0}), json!({"Scalar": -6.0})),
            ("Shadow blur", json!({"Scalar": 0.0}), json!({"Scalar": 20.0})),
            ("Shadow color", json!({"Color": {"r": 0.0, "g": 0.0, "b": 0.0, "a": 0.25}}), json!({"Color": {"r": 0.0, "g": 0.0, "b": 0.0, "a": 1.0}})),
            ("Layer blur", json!({"Scalar": 0.0}), json!({"Scalar": 8.0})),
        ] {
            key(&mut s, &id, property, 0, from);
            key(&mut s, &id, property, 1000, to);
        }
        ease(&mut s, &id, "Scale", json!({"CustomBezier": [0.3, -0.5, 0.7, 1.5]}));
        let text = s.execute("text.create", &json!({"text": "Hi", "x": 0, "y": 100, "props": {"fontSize": 12}})).expect("text")["id"].clone();
        for (property, from, to) in [("Font size", 12.0, 24.0), ("Line height", 120.0, 200.0), ("Letter spacing", 0.0, 10.0)] {
            key(&mut s, &text, property, 0, json!({"Scalar": from}));
            key(&mut s, &text, property, 1000, json!({"Scalar": to}));
        }
        key(&mut s, &text, "Fill", 0, json!({"Color": {"r": 0.0, "g": 0.0, "b": 0.0, "a": 1.0}}));
        key(&mut s, &text, "Fill", 1000, json!({"Color": {"r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0}}));
        let css = css_of(&mut s, json!({"format": "css"}));
        parse_css(&css).unwrap_or_else(|e| panic!("{e}:\n{css}"));
        for decl in [
            "transform:",
            "border-radius:",
            "background-color:",
            "box-shadow:",
            "filter: blur(",
            "font-size:",
            "line-height:",
            "letter-spacing:",
            "  color:",
        ] {
            assert!(css.contains(decl), "{decl}\n{css}");
        }
    }

    #[test]
    fn every_cycle_of_a_repeating_clip_plays_to_its_end() {
        use figcraft_doc::anim::motion::{Clip, ClipKind, ClipMode, ClipRepeat, Ease, NodeMotion};
        use figcraft_geom::Vec2;
        let fade = Clip::new(ClipKind::Opacity, ClipMode::Custom).custom(Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0)).dur(400).ease(Ease::Linear);
        for (repeat, stops) in [(ClipRepeat::Times(2), ["39.9999", "40"]), (ClipRepeat::Infinite, ["79.9999", "80"])] {
            let (mut s, id) = card();
            let motion = NodeMotion { tracks: Vec::new(), clips: vec![fade.clone().repeat(repeat)] };
            s.execute("motion.replace", &json!({"node": id, "motion": motion})).expect("clip");
            let css = css_of(&mut s, json!({"format": "css"}));
            parse_css(&css).expect("parses");
            // Each cycle ends faded in, then the next starts over from transparent.
            assert!(stop(&css, stops[0]).contains("opacity: 1;"), "{repeat:?}: the cycle plays to its end:\n{css}");
            assert!(stop(&css, stops[1]).contains("opacity: 0;"), "{repeat:?}: the next one starts over:\n{css}");
        }
    }

    #[test]
    fn a_layer_animating_only_its_gradient_returns_the_warnings() {
        let (mut s, id) = card();
        s.execute("node.set", &json!({"ids": [id], "fills": [{"type": "linearGradient", "stops": ["#ff0000", "#0000ff"]}]})).expect("gradient");
        key(&mut s, &id, "Gradient start", 0, json!({"Vec2": {"x": 0.0, "y": 0.5}}));
        key(&mut s, &id, "Gradient start", 1000, json!({"Vec2": {"x": 0.5, "y": 0.5}}));
        let r = s.execute("motion.export", &json!({"format": "css"})).expect("the warnings, not an error");
        assert_eq!((r["layers"].as_u64(), r["text"].as_str()), (Some(0), Some("")));
        assert!(r["warnings"].to_string().contains("Gradient start"), "{r}");
    }

    fn json_of(s: &mut Session, p: serde_json::Value) -> serde_json::Value {
        let r = s.execute("motion.export", &p).expect("export");
        assert_eq!(r["format"], "json");
        serde_json::from_str(r["text"].as_str().expect("text")).expect("valid JSON")
    }

    #[test]
    fn json_carries_every_keyframe_easing_and_clip_with_its_layer() {
        let (mut s, id) = card();
        s.execute("shape.rectangle", &json!({"x": 200, "y": 0, "width": 10, "height": 10})).expect("still layer");
        key(&mut s, &id, "Opacity", 0, json!({"Scalar": 0.0}));
        key(&mut s, &id, "Opacity", 400, json!({"Scalar": 1.0}));
        ease(&mut s, &id, "Opacity", json!({"CustomBezier": [0.25, 0.1, 0.25, 1.0]}));
        for (t, v) in [(0, 0.0), (300, 45.0), (600, 90.0)] {
            key(&mut s, &id, "Rotation", t, json!({"Scalar": v}));
        }
        ease(&mut s, &id, "Rotation", json!({"CustomSpring": {"elasticity": 0.5, "mass": 2.0}}));
        let cid = s.execute("motion.clip", &json!({"ids": [id], "kind": "Position", "time": 100})).expect("clip")["clips"][0]["id"].clone();
        let node = figcraft_doc::NodeId(id.as_u64().expect("id"));
        let mut c = s.doc().expect("doc").node(node).expect("layer").motion.clips[0].clone();
        (c.repeat, c.yoyo) = (figcraft_doc::anim::motion::ClipRepeat::Times(3), true);
        s.execute("motion.clipUpdate", &json!({"node": id, "id": cid, "clip": c})).expect("clip update");

        let out = json_of(&mut s, json!({"format": "json"}));
        assert_eq!(out["format"], "figcraft.motion");
        assert!(out["version"].as_u64().is_some_and(|v| v >= 1));
        assert_eq!(out["timeline"]["duration_ms"], 1000);
        let layers = out["layers"].as_array().expect("layers");
        assert_eq!(layers.len(), 1, "only the animated layer");
        let l = &layers[0];
        assert_eq!((&l["id"], l["name"].as_str()), (&id, Some("Card")));

        let track = |name: &str| l["tracks"].as_array().and_then(|t| t.iter().find(|t| t["property"] == name)).cloned().expect(name);
        let keys = track("Opacity")["keyframes"].as_array().cloned().expect("keys");
        let times: Vec<_> = keys.iter().map(|k| (k["time_ms"].as_u64(), k["value"].as_f64())).collect();
        assert_eq!(times, [(Some(0), Some(0.0)), (Some(400), Some(1.0))]);
        assert_eq!(keys[0]["easing"]["type"], "bezier");
        assert_eq!(keys[0]["easing"]["points"], json!([0.25, 0.1, 0.25, 1.0]));
        assert!(keys[1].get("easing").is_none(), "the last key starts no segment");

        let keys = track("Rotation")["keyframes"].as_array().cloned().expect("keys");
        assert_eq!(keys.len(), 3);
        let spring = &keys[0]["easing"];
        assert_eq!((spring["type"].as_str(), spring["mass"].as_f64()), (Some("spring"), Some(2.0)));
        assert!(spring["stiffness"].as_f64().is_some_and(|k| k > 0.0) && spring["damping"].as_f64().is_some_and(|c| c > 0.0));
        assert_eq!(keys[1]["easing"]["type"], "bezier", "an unset segment is linear");

        let clips = l["clips"].as_array().expect("clips");
        assert_eq!(clips.len(), 1);
        let c = &clips[0];
        assert_eq!((&c["id"], c["kind"].as_str(), c["delay_ms"].as_u64()), (&cid, Some("Position"), Some(100)));
        assert_eq!((c["repeat"].as_u64(), c["yoyo"].as_bool()), (Some(3), Some(true)));
        assert!(c["duration_ms"].as_u64().is_some_and(|d| d > 0) && c["easing"]["type"].is_string());
        assert_ne!(c["from"], c["to"], "a slide moves the layer");
    }

    #[test]
    fn json_refuses_an_empty_timeline_keeps_hidden_tracks_and_clips_and_writes_to_a_path() {
        let (mut s, id) = card();
        let err = s.execute("motion.export", &json!({"format": "json"})).expect_err("nothing animates").to_string();
        assert!(err.contains("nothing on this page has an animation"), "{err}");
        key(&mut s, &id, "Opacity", 0, json!({"Scalar": 0.0}));
        key(&mut s, &id, "Opacity", 400, json!({"Scalar": 1.0}));
        s.execute("motion.track", &json!({"node": id, "property": "Opacity", "visible": false})).expect("hide");
        let cid = s.execute("motion.clip", &json!({"ids": [id], "kind": "Scale"})).expect("clip")["clips"][0]["id"].clone();
        let node = figcraft_doc::NodeId(id.as_u64().expect("id"));
        let mut c = s.doc().expect("doc").node(node).expect("layer").motion.clips[0].clone();
        c.visible = false;
        s.execute("motion.clipUpdate", &json!({"node": id, "id": cid, "clip": c})).expect("hide clip");
        let out = json_of(&mut s, json!({"format": "json"}));
        let l = &out["layers"][0];
        let track = &l["tracks"][0];
        assert_eq!((&l["id"], track["property"].as_str(), track["visible"].as_bool()), (&id, Some("Opacity"), Some(false)));
        assert_eq!(track["keyframes"].as_array().map(Vec::len), Some(2), "a hidden track keeps its keyframes");
        assert_eq!((&l["clips"][0]["id"], l["clips"][0]["visible"].as_bool()), (&cid, Some(false)));

        let dir = std::env::temp_dir().join(format!("figcraft-motion-json-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("motion.json");
        let r = s.execute("motion.export", &json!({"format": "JSON", "path": path.to_string_lossy()})).expect("write");
        assert!(r.get("text").is_none());
        let file: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).expect("written")).expect("valid JSON");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(file["layers"][0]["id"], id);
    }

    #[test]
    fn a_timeline_is_only_set_on_a_page() {
        let mut s = Session::new();
        let layer = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).expect("rect")["id"].clone();
        assert!(s.execute("motion.timeline", &json!({"page": layer, "duration": 5000})).is_err());
        assert!(s.doc().expect("doc").timelines.is_empty());
    }

    /// A 100×40 frame whose 10×10 rectangle crosses it over a looping 1 s, 30 fps timeline.
    fn moving_rectangle() -> (Session, serde_json::Value) {
        let mut s = Session::new();
        let frame = s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 100, "height": 40})).expect("frame")["id"].clone();
        let rect = s.execute("shape.rectangle", &json!({"parent": frame, "x": 0, "y": 15, "width": 10, "height": 10})).expect("rect")["id"].clone();
        for (t, x) in [(0, 0.0), (1000, 90.0)] {
            let key = json!({"ids": [rect], "property": "Position", "time": t, "value": {"Vec2": {"x": x, "y": 15.0}}});
            s.execute("motion.keyframe", &key).expect("key");
        }
        s.execute("motion.timeline", &json!({"duration": 1000, "fps": 30, "loop": true})).expect("timeline");
        (s, frame)
    }

    fn data(r: &serde_json::Value) -> Vec<u8> {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD.decode(r["data"].as_str().expect("data")).expect("base64")
    }

    fn gif_frames(bytes: &[u8]) -> Vec<image::Frame> {
        use image::AnimationDecoder;
        image::codecs::gif::GifDecoder::new(std::io::Cursor::new(bytes)).expect("gif").into_frames().collect_frames().expect("frames")
    }

    fn loops(gif: &[u8]) -> bool {
        gif.windows(11).any(|w| w == b"NETSCAPE2.0")
    }

    #[test]
    fn a_moving_rectangle_exports_one_gif_frame_per_tick() {
        let (mut s, frame) = moving_rectangle();
        let r = s.execute("motion.export", &json!({"format": "gif"})).expect("export");
        let gif = data(&r);
        let frames = gif_frames(&gif);
        assert_eq!((r["frames"].as_u64(), frames.len()), (Some(30), 30));
        let ms: u32 = frames.iter().map(|f| f.delay().numer_denom_ms()).map(|(n, d)| n / d).sum();
        assert_eq!(ms, 1000, "the GIF plays as long as the timeline");
        assert!(loops(&gif), "a looping timeline loops forever");
        assert_eq!(r["warnings"], json!([]), "opaque frames at 30 fps lose nothing");

        // The first frame is the PNG export at t=0; the rectangle then leaves where it started.
        let png = s.execute("file.export", &json!({"ids": [frame], "format": "png"})).expect("png");
        let png = image::load_from_memory(&data(&png)).expect("png").to_rgba8();
        let (first, mid) = (frames[0].buffer(), frames[15].buffer());
        assert_eq!(first, &png);
        assert_ne!(first.get_pixel(5, 20), mid.get_pixel(5, 20), "the rectangle moved off its start");
        assert_eq!(first.get_pixel(5, 20), mid.get_pixel(50, 20), "and is halfway across");
        assert_eq!(first.get_pixel(50, 2), mid.get_pixel(50, 2), "what doesn't move stays");

        // Written to a file, it is the same GIF; a timeline that doesn't loop plays once.
        let path = std::env::temp_dir().join(format!("figcraft-motion-export-{}.gif", std::process::id()));
        let path = path.to_string_lossy().to_string();
        s.execute("motion.export", &json!({"path": path})).expect("to a file");
        let written = std::fs::read(&path).expect("written");
        let _ = std::fs::remove_file(&path);
        assert_eq!(written, gif);
        s.execute("motion.timeline", &json!({"loop": false})).expect("once");
        assert!(!loops(&data(&s.execute("motion.export", &json!({})).expect("export"))));
    }

    /// `loop` chooses whether this GIF repeats, whatever the timeline does, and leaves the
    /// timeline's own setting as it was.
    #[test]
    fn the_gif_repeats_as_the_export_chooses() {
        let (mut s, _) = moving_rectangle();
        let page = s.page().expect("page");
        let export = |s: &mut Session, p| data(&s.execute("motion.export", &p).expect("export"));
        let once = export(&mut s, json!({"loop": false}));
        assert!(!loops(&once), "played once though the timeline loops");
        assert!(loops(&export(&mut s, json!({"loop": true}))), "repeats forever");
        assert_eq!(gif_frames(&once).len(), 30, "the same frames either way");
        assert!(s.doc().expect("doc").timelines[&page].looping, "the timeline still loops");
        s.execute("motion.timeline", &json!({"loop": false})).expect("once");
        assert!(loops(&export(&mut s, json!({"loop": true}))), "repeats though the timeline doesn't");
        assert!(!s.doc().expect("doc").timelines[&page].looping);
        for v in [json!("yes"), json!(1)] {
            assert!(s.execute("motion.export", &json!({"loop": v})).is_err(), "{v}");
        }
    }

    fn played_ms(frames: &[image::Frame]) -> u32 {
        frames.iter().map(|f| f.delay().numer_denom_ms()).map(|(n, d)| n / d).sum()
    }

    /// Up to 50 fps every frame is sampled at its own time, and the GIF ends when the timeline
    /// does (to GIF's hundredth of a second), no frame shorter than GIF players keep.
    #[test]
    fn every_frame_keeps_its_time_and_the_gif_ends_with_the_timeline() {
        for rate in [1, 10, 24, 30, 33, 40, 50] {
            for duration in [1000, 1010, 1100, 333, 2000, 17, 1] {
                let count = figcraft_doc::anim::motion::TimelineSettings { duration_ms: duration, fps: rate, looping: false }.frame_count();
                let schedule = super::gif_schedule(duration, rate);
                let at = format!("{rate} fps, {duration} ms: {schedule:?}");
                // Every sample in order at its own time; only a last one too short to show may join the one before.
                assert!(schedule.len() == count as usize || schedule.len() + 1 == count as usize, "{at}");
                for (i, &(t, _)) in schedule.iter().enumerate() {
                    assert!((t - i as f64 * 1000.0 / f64::from(rate)).abs() < 1e-9, "{at}");
                }
                assert!(schedule.iter().all(|&(_, d)| d >= super::MIN_GIF_DELAY_CS), "{at}");
                let cs: u32 = schedule.iter().map(|&(_, d)| d).sum();
                if duration >= 10 * super::MIN_GIF_DELAY_CS {
                    assert_eq!(cs, (f64::from(duration) / 10.0).round() as u32, "{at}");
                }
            }
        }

        // A timeline that ends between frames: the GIF ends with it, not a whole frame later.
        let (mut s, _) = moving_rectangle();
        s.execute("motion.timeline", &json!({"duration": 1100, "fps": 1})).expect("timeline");
        let frames = gif_frames(&data(&s.execute("motion.export", &json!({})).expect("export")));
        assert_eq!((frames.len(), played_ms(&frames)), (2, 1100));

        s.execute("motion.timeline", &json!({"duration": 1000, "fps": 50})).expect("50 fps");
        let r = s.execute("motion.export", &json!({})).expect("export");
        let frames = gif_frames(&data(&r));
        assert_eq!((frames.len(), played_ms(&frames)), (50, 1000), "every frame, one second");
        assert_eq!(r["warnings"], json!([]), "50 fps loses no frame");

        // A `format` that isn't a string is refused, not taken for the default.
        for format in [json!(["gif"]), json!({"gif": true})] {
            assert!(s.execute("motion.export", &json!({"format": format})).is_err(), "{format}");
        }
    }

    /// A timeline faster than GIF plays (the editor's default 60 fps) keeps every frame or says
    /// why it can't: it needs a lower rate chosen as `fps`, which the result says leaves frames out.
    #[test]
    fn a_timeline_faster_than_gif_plays_needs_a_rate_chosen() {
        let (mut s, _) = moving_rectangle();
        s.execute("motion.timeline", &json!({"fps": 60})).expect("60 fps");
        let err = s.execute("motion.export", &json!({})).expect_err("no rate chosen");
        assert!(err.to_string().contains("`fps`") && err.to_string().contains("30"), "{err}");
        for fps in [json!(0), json!(51), json!(60), json!(2.5), json!(-1)] {
            assert!(s.execute("motion.export", &json!({"fps": fps})).is_err(), "{fps}");
        }
        // A rate that isn't a number is refused, not taken for none, even where none would do.
        s.execute("motion.timeline", &json!({"fps": 30})).expect("30 fps");
        assert!(s.execute("motion.export", &json!({})).is_ok());
        for fps in [json!("fast"), json!([30]), json!({"fps": 30}), json!(true)] {
            let err = s.execute("motion.export", &json!({"fps": fps})).expect_err("not a rate");
            assert!(err.to_string().contains("`fps`"), "{fps}: {err}");
        }
        s.execute("motion.timeline", &json!({"fps": 60})).expect("60 fps");
        let r = s.execute("motion.export", &json!({"fps": 30})).expect("at 30 fps");
        let frames = gif_frames(&data(&r));
        assert_eq!((frames.len(), played_ms(&frames), r["fps"].as_u64()), (30, 1000, Some(30)), "every other frame, one second");
        assert!(r["warnings"].as_array().is_some_and(|w| w.iter().any(|w| w.as_str().is_some_and(|w| w.contains("left out")))), "{r}");
        // A rate a multiple of a slower timeline's samples between its frames and leaves none out;
        // any other rate passes over some of them, even with more frames, and says so.
        s.execute("motion.timeline", &json!({"fps": 10})).expect("10 fps");
        let r = s.execute("motion.export", &json!({"fps": 20})).expect("at 20 fps");
        assert_eq!((r["frames"].as_u64(), r["warnings"].clone()), (Some(20), json!([])), "{r}");
        s.execute("motion.timeline", &json!({"fps": 24})).expect("24 fps");
        let r = s.execute("motion.export", &json!({"fps": 30})).expect("at 30 fps");
        assert!(r["warnings"].as_array().is_some_and(|w| w.iter().any(|w| w.as_str().is_some_and(|w| w.contains("left out")))), "{r}");
        let r = s.execute("motion.export", &json!({"fps": 48})).expect("at 48 fps");
        assert_eq!(r["warnings"], json!([]), "every frame of 24 falls on one of 48");
        // Past the last whole tick by 10 ms, the frame at 1000 ms plays too short for GIF and joins
        // the one before: a frame of the timeline left out, even at a multiple of its rate.
        s.execute("motion.timeline", &json!({"duration": 1010})).expect("1010 ms");
        let r = s.execute("motion.export", &json!({"fps": 48})).expect("at 48 fps");
        assert_eq!(played_ms(&gif_frames(&data(&r))), 1010);
        assert!(r["warnings"].as_array().is_some_and(|w| w.iter().any(|w| w.as_str().is_some_and(|w| w.contains("1000 ms")))), "{r}");
        assert_eq!((super::gif_fps_for(60), super::gif_fps_for(120), super::gif_fps_for(24)), (30, 40, 24));
    }

    /// Fills hidden from exports stay out of every frame, as they do out of a PNG export, and don't
    /// make the GIF larger.
    #[test]
    fn fills_hidden_from_exports_stay_out_of_the_gif() {
        let (mut s, frame) = moving_rectangle();
        s.execute("fill.set", &json!({"ids": [frame], "index": 0, "showInExport": false})).expect("hide the frame's fill");
        let r = s.execute("motion.export", &json!({})).expect("export");
        let first = gif_frames(&data(&r)).remove(0).into_buffer();
        let png = s.execute("file.export", &json!({"ids": [frame], "format": "png"})).expect("png");
        let png = image::load_from_memory(&data(&png)).expect("png").to_rgba8();
        assert_eq!(png.get_pixel(50, 2).0[3], 0, "the PNG leaves the frame's fill out");
        assert_eq!(first.dimensions(), png.dimensions());
        let alpha = |img: &image::RgbaImage| img.pixels().map(|p| p.0[3]).collect::<Vec<_>>();
        assert_eq!(alpha(&first), alpha(&png), "the GIF's first frame shows what the PNG does");

        // A fill hidden from exports that reaches past what moves doesn't widen the GIF.
        let mut s = Session::new();
        let small = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).expect("rect")["id"].clone();
        let big = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 100, "height": 100})).expect("rect")["id"].clone();
        s.execute("fill.set", &json!({"ids": [big], "index": 0, "showInExport": false})).expect("hide");
        let group = s.execute("object.group", &json!({"ids": [small, big]})).expect("group")["id"].clone();
        for (t, x) in [(0, 0.0), (1000, 40.0)] {
            let key = json!({"ids": [small], "property": "Position", "time": t, "value": {"Vec2": {"x": x, "y": 0.0}}});
            s.execute("motion.keyframe", &key).expect("key");
        }
        s.execute("motion.timeline", &json!({"duration": 1000, "fps": 10})).expect("timeline");
        let r = s.execute("motion.export", &json!({"node": group})).expect("export");
        assert!(r["height"].as_f64().is_some_and(|h| h < 100.0), "only what shows: {r}");
    }

    /// Without `node`, the export takes the first frame that shows: not one in a hidden section.
    #[test]
    fn the_default_frame_skips_one_in_a_hidden_section() {
        let (mut s, frame) = moving_rectangle();
        // Above the visible frame, so it comes first among the page's frames.
        let sec =
            s.execute("node.create", &json!({"type": "section", "x": 0, "y": -400, "width": 300, "height": 300})).expect("section")["id"].clone();
        let hidden = s.execute("frame.create", &json!({"parent": sec, "x": 10, "y": -390, "width": 60, "height": 60})).expect("frame")["id"].clone();
        s.execute("node.set", &json!({"ids": [sec], "props": {"visible": false}})).expect("hide");
        let tops = s.doc().expect("doc").top_frames(s.page().expect("page"));
        let ids: Vec<serde_json::Value> = tops.iter().map(|f| json!(f.0)).collect();
        assert_eq!(ids.first(), Some(&hidden), "the hidden section's frame comes first: {ids:?}");
        assert!(ids.contains(&frame), "{ids:?}");
        let r = s.execute("motion.export", &json!({})).expect("export");
        assert_eq!((r["width"].as_f64(), r["height"].as_f64()), (Some(100.0), Some(40.0)), "{r}");
    }

    /// Without `node`, the export shows the first visible frame that holds animation, not a still
    /// frame before it; with no such frame it says why.
    #[test]
    fn the_default_frame_is_the_first_animated_one() {
        let (mut s, animated) = moving_rectangle();
        // Above the animated frame, so first in reading order, and still.
        let still = s.execute("frame.create", &json!({"x": 0, "y": -200, "width": 60, "height": 60})).expect("frame")["id"].clone();
        let page = s.page().expect("page");
        let frames: Vec<serde_json::Value> = s.doc().expect("doc").top_frames(page).iter().map(|f| json!(f.0)).collect();
        assert_eq!(frames, vec![still.clone(), animated.clone()], "the still frame reads first");
        let ids: Vec<serde_json::Value> = super::gif_frames(s.doc().expect("doc"), page).iter().map(|f| json!(f.0)).collect();
        assert_eq!(ids, vec![animated.clone()]);
        let r = s.execute("motion.export", &json!({})).expect("export");
        let named = s.execute("motion.export", &json!({"node": animated})).expect("export");
        assert_eq!(data(&r), data(&named), "the animated frame");
        let frames = gif_frames(&data(&r));
        assert_ne!(frames[0].buffer(), frames[15].buffer(), "it moves");

        // Motion that doesn't play or show doesn't make the still frame an animated one: a track
        // switched off, a clip switched off, and a track on a hidden layer.
        let fade = |s: &mut Session, id: &serde_json::Value| {
            for (t, v) in [(0, 1.0), (500, 0.0)] {
                s.execute("motion.keyframe", &json!({"ids": [id], "property": "Opacity", "time": t, "value": {"Scalar": v}})).expect("key");
            }
        };
        let rect = |s: &mut Session| {
            s.execute("shape.rectangle", &json!({"parent": still, "x": 0, "y": 0, "width": 10, "height": 10})).expect("rect")["id"].clone()
        };
        let muted = rect(&mut s);
        fade(&mut s, &muted);
        s.execute("motion.track", &json!({"node": muted, "property": "Opacity", "visible": false})).expect("mute");
        let hidden = rect(&mut s);
        fade(&mut s, &hidden);
        s.execute("node.set", &json!({"ids": [hidden], "props": {"visible": false}})).expect("hide");
        let clipped = rect(&mut s);
        let cid = s.execute("motion.clip", &json!({"ids": [clipped], "kind": "Scale"})).expect("clip")["clips"][0]["id"].clone();
        let node = figcraft_doc::NodeId(clipped.as_u64().expect("id"));
        let mut c = s.doc().expect("doc").node(node).expect("layer").motion.clips[0].clone();
        c.visible = false;
        s.execute("motion.clipUpdate", &json!({"node": clipped, "id": cid, "clip": c})).expect("switch the clip off");
        let ids: Vec<serde_json::Value> = super::gif_frames(s.doc().expect("doc"), page).iter().map(|f| json!(f.0)).collect();
        assert_eq!(ids, vec![animated.clone()], "only the frame whose motion plays");
        assert_eq!(data(&s.execute("motion.export", &json!({})).expect("export")), data(&named));
        // Shown again, the faded layer's frame comes first.
        s.execute("node.set", &json!({"ids": [hidden], "props": {"visible": true}})).expect("show");
        assert_eq!(super::gif_frames(s.doc().expect("doc"), page).first().map(|f| json!(f.0)), Some(still.clone()));

        // An animated layer outside any frame: no frame to show, so it asks for the layer.
        let mut s = Session::new();
        s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 60, "height": 60})).expect("frame");
        let loose = s.execute("shape.rectangle", &json!({"x": 200, "y": 0, "width": 10, "height": 10})).expect("rect")["id"].clone();
        for (t, v) in [(0, 1.0), (500, 0.0)] {
            s.execute("motion.keyframe", &json!({"ids": [loose], "property": "Opacity", "time": t, "value": {"Scalar": v}})).expect("key");
        }
        let err = s.execute("motion.export", &json!({})).expect_err("no animated frame");
        assert!(err.to_string().contains("`node`"), "{err}");
    }

    /// A step at a time (as the browser runs it) makes the GIF the command makes, and counts its steps.
    #[test]
    fn a_gif_made_a_step_at_a_time_is_the_commands() {
        let (mut s, _) = moving_rectangle();
        s.execute("motion.timeline", &json!({"duration": 300, "fps": 10})).expect("timeline");
        let whole = s.execute("motion.export", &json!({})).expect("export");
        let mut run = super::GifJob::prepare(&s, &json!({})).expect("prepare").start();
        let mut steps = 0;
        let out = loop {
            if let Some(done) = run.step() {
                break done.expect("the GIF");
            }
            steps += 1;
            assert_eq!(run.progress(), (steps, 6), "measured, then drawn, one frame a step");
        };
        assert_eq!(out, whole);
    }

    /// A layer fading over nothing: GIF can't keep its partial transparency, and says so.
    #[test]
    fn a_fade_over_nothing_warns_that_gif_has_no_partial_transparency() {
        let mut s = Session::new();
        let rect = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).expect("rect")["id"].clone();
        for (t, v) in [(0, 1.0), (1000, 0.2)] {
            s.execute("motion.keyframe", &json!({"ids": [rect], "property": "Opacity", "time": t, "value": {"Scalar": v}})).expect("key");
        }
        s.execute("motion.timeline", &json!({"duration": 1000, "fps": 10})).expect("timeline");
        let r = s.execute("motion.export", &json!({"node": rect})).expect("export");
        let warnings = r["warnings"].as_array().expect("warnings");
        assert!(warnings.iter().any(|w| w.as_str().is_some_and(|w| w.contains("semi-transparent"))), "{r}");
    }

    #[test]
    fn an_export_without_animation_or_past_the_caps_is_refused() {
        let mut s = Session::new();
        s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 100, "height": 40})).expect("frame");
        let err = s.execute("motion.export", &json!({})).expect_err("nothing moves");
        assert!(err.to_string().contains("no animation"), "{err}");
        assert!(s.execute("motion.export", &json!({"format": "mp4"})).is_err());

        let (mut s, frame) = moving_rectangle();
        let err = s.execute("motion.export", &json!({"scale": 100})).expect_err("too many pixels");
        assert!(err.to_string().contains("megapixels"), "{err}");
        // Wider than the renderer draws, though few pixels in all: refused with the reason too.
        s.execute("node.set", &json!({"ids": [frame], "props": {"width": 20_000, "height": 40}})).expect("a wide strip");
        let err = s.execute("motion.export", &json!({"node": frame})).expect_err("too wide");
        assert!(err.to_string().contains("px per side"), "{err}");
        s.execute("node.set", &json!({"ids": [frame], "props": {"width": 100}})).expect("back");
        s.execute("motion.timeline", &json!({"duration": 60_000, "fps": 50})).expect("a minute");
        let err = s.execute("motion.export", &json!({"node": frame})).expect_err("too many frames");
        assert!(err.to_string().contains("frames"), "{err}");

        // The cap counts the frames the GIF has: 1001 samples whose last joins the one before are 1000.
        let small = json!({"node": frame, "scale": 0.1});
        s.execute("motion.timeline", &json!({"duration": 20_001})).expect("just past 20 s");
        let r = s.execute("motion.export", &small).expect("1000 frames");
        assert_eq!(r["frames"].as_u64(), Some(1000));
        s.execute("motion.timeline", &json!({"duration": 20_015})).expect("a 1001st frame of its own");
        let err = s.execute("motion.export", &small).expect_err("1001 frames");
        assert!(err.to_string().contains("1001 frames"), "{err}");
    }
}
