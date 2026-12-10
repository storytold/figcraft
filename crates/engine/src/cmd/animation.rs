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
use crate::params::{boolean, num, opt_id, parse, req_id, req_num, req_string, req_targets, string};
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
            "{ids?, kind, mode?, time?} (a clip of `kind` on the selected layers, starting at `time`; returns each layer's clip id)",
            true,
            clip_add
        ),
        spec!("motion.clipUpdate", "Edit animation clip", "{node, id, clip} (the whole clip, as the editor holds it)", true, clip_update),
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
    let out = track_json(&track);
    tracks.push(track);
    doc.mark_dirty([page]);
    Ok(out)
}

fn audio_update(s: &mut Session, p: &Value) -> Result<Value> {
    let page = audio_page("motion.audioUpdate", s, p)?;
    let id = req_num("motion.audioUpdate", p, "id")?.max(0.0) as u32;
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
    let out = track_json(track);
    doc.mark_dirty([page]);
    Ok(out)
}

fn audio_delete(s: &mut Session, p: &Value) -> Result<Value> {
    let page = audio_page("motion.audioDelete", s, p)?;
    let id = req_num("motion.audioDelete", p, "id")?.max(0.0) as u32;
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
    let name = req_string("motion.clip", p, "kind")?;
    let kind = kind_of(&name).ok_or_else(|| {
        let names: Vec<&str> = ClipKind::ALL.iter().map(ClipKind::name).collect();
        bad("motion.clip", format!("`kind` must be one of {}", names.join(", ")))
    })?;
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
    let mut clip = parse::<Clip>("motion.clipUpdate", p, "clip")?.ok_or_else(|| bad("motion.clipUpdate", "`clip` is required"))?;
    clip.id = id;
    clip.sanitize();
    let doc = s.doc_mut()?;
    let m = motion_mut(doc, node)?;
    let Some(c) = m.clips.iter_mut().find(|c| c.id == id) else {
        return Err(bad("motion.clipUpdate", format!("layer {} has no clip {id}", node.0)));
    };
    *c = clip;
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

    #[test]
    fn a_timeline_is_only_set_on_a_page() {
        let mut s = Session::new();
        let layer = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).expect("rect")["id"].clone();
        assert!(s.execute("motion.timeline", &json!({"page": layer, "duration": 5000})).is_err());
        assert!(s.doc().expect("doc").timelines.is_empty());
    }
}
