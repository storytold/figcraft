//! Animation commands: keyframes, clips, a layer's motion and its timeline settings.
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

mod lottie;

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
            "motion.export",
            "Export animation",
            "{format: lottie, node? (default the page's first top-level frame), path? (else returns base64 `data`)}  the layer's Motion timeline as a Lottie (Bodymovin) JSON animation at the timeline's fps and duration: its rectangles, ellipses, vectors and frames as shape layers with their solid fills and strokes, groups as null layers, each layer's position, scale, rotation and opacity, a rectangle's corner radius and the first solid fill's colour animated; returns {format, layers, bytes, warnings (what was left out: text, images, gradients, effects, masks, other animated properties), path | data}",
            false,
            motion_export
        ),
    ]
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

fn motion_export(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "motion.export";
    let format = req_string(cmd, p, "format")?;
    if !format.eq_ignore_ascii_case("lottie") {
        return Err(bad(cmd, "`format` must be lottie"));
    }
    let page = s.page()?;
    let doc = s.doc()?;
    let node = match opt_id(cmd, p, "node")? {
        Some(id) => id,
        None => doc.top_frames(page).first().copied().ok_or_else(|| bad(cmd, "the page has no top-level frame: pass `node`"))?,
    };
    let n = doc.node(node).ok_or(EngineError::NoNode(node))?;
    if n.is_page() {
        return Err(bad(cmd, "`node` is a page: pass a layer on it"));
    }
    // The timeline of the page the layer is on.
    let settings = doc.ancestors(node).into_iter().find_map(|a| doc.timelines.get(&a).copied()).unwrap_or_default();
    let (animation, warnings) = lottie::lottie(doc, node, settings);
    let layers = animation["layers"].as_array().map_or(0, Vec::len);
    let bytes = serde_json::to_vec(&animation).map_err(|e| EngineError::Other(e.to_string()))?;
    match string(p, "path") {
        Some(path) => {
            super::file::write(&path, &bytes)?;
            Ok(json!({"format": "lottie", "layers": layers, "bytes": bytes.len(), "warnings": warnings, "path": path}))
        }
        None => {
            use base64::Engine as _;
            let data = base64::engine::general_purpose::STANDARD.encode(&bytes);
            Ok(json!({"format": "lottie", "layers": layers, "bytes": bytes.len(), "warnings": warnings, "data": data}))
        }
    }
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

    #[test]
    fn a_moving_turning_fading_rectangle_exports_as_lottie() {
        use base64::Engine as _;
        let mut s = Session::new();
        s.execute("motion.timeline", &json!({"duration": 3000, "fps": 30})).expect("timeline");
        let frame = s.execute("frame.create", &json!({"x": 50, "y": 50, "width": 200, "height": 100, "name": "Stage"})).expect("frame")["id"].clone();
        let card =
            s.execute("shape.rectangle", &json!({"x": 10, "y": 10, "width": 40, "height": 20, "parent": frame, "name": "Card"})).expect("rect")["id"]
                .clone();
        s.execute("node.create", &json!({"type": "text", "text": "Hello", "parent": frame, "name": "Caption"})).expect("text");
        let key = |s: &mut Session, property: &str, time: u32, value: serde_json::Value| {
            s.execute("motion.keyframe", &json!({"ids": [card], "property": property, "time": time, "value": value})).expect("key");
        };
        key(&mut s, "Position", 0, json!({"Vec2": {"x": 10.0, "y": 10.0}}));
        key(&mut s, "Position", 1000, json!({"Vec2": {"x": 110.0, "y": 10.0}}));
        key(&mut s, "Rotation", 0, json!({"Scalar": 0.0}));
        key(&mut s, "Rotation", 500, json!({"Scalar": 90.0}));
        key(&mut s, "Opacity", 500, json!({"Scalar": 1.0}));
        key(&mut s, "Opacity", 1000, json!({"Scalar": 0.0}));
        key(&mut s, "Scale", 0, json!({"Vec2": {"x": 1.0, "y": 1.0}}));
        key(&mut s, "Scale", 1000, json!({"Vec2": {"x": 2.0, "y": 2.0}}));
        s.execute("motion.keyframeEase", &json!({"node": card, "property": "Position", "time": 0, "ease": "EaseInOut"})).expect("ease");
        s.execute("motion.keyframeEase", &json!({"node": card, "property": "Scale", "time": 0, "ease": "SpringBouncy"})).expect("spring");

        assert!(s.execute("motion.export", &json!({"format": "gif"})).is_err(), "only Lottie so far");
        let out = s.execute("motion.export", &json!({"format": "lottie"})).expect("export");
        let bytes = base64::engine::general_purpose::STANDARD.decode(out["data"].as_str().expect("data")).expect("base64");
        let lottie: serde_json::Value = serde_json::from_slice(&bytes).expect("JSON");
        assert_eq!(serde_json::to_vec(&lottie).expect("again"), bytes, "the JSON round-trips through serde");

        let fr = lottie["fr"].as_f64().expect("fr");
        assert_eq!(lottie["op"].as_f64().expect("op") / fr, 3.0, "op over fr is the timeline's duration in seconds");
        assert_eq!((lottie["w"].as_u64(), lottie["h"].as_u64()), (Some(200), Some(100)), "the frame's size");
        let warnings = out["warnings"].as_array().expect("warnings");
        assert!(warnings.iter().any(|w| w.as_str().is_some_and(|w| w.contains("Caption"))), "{warnings:?}");

        let layers = lottie["layers"].as_array().expect("layers");
        assert_eq!(layers.len(), 2, "the frame and the rectangle, not the text");
        let animated: Vec<_> = layers.iter().filter(|l| l["ty"] == 4 && l["ks"]["p"]["a"] == 1).collect();
        assert_eq!(animated.len(), 1, "one moving shape layer");
        let ks = &animated[0]["ks"];
        let stage = layers.iter().find(|l| l["nm"] == "Stage").expect("the frame's layer");
        assert_eq!(animated[0]["parent"], stage["ind"], "the rectangle sits in the frame");
        let times = |prop: &str| ks[prop]["k"].as_array().expect("keys").iter().map(|k| k["t"].as_f64().expect("t")).collect::<Vec<_>>();
        assert_eq!((times("p"), times("r"), times("o")), (vec![0.0, 30.0], vec![0.0, 15.0], vec![15.0, 30.0]), "keys at their frames");
        assert_eq!(ks["p"]["k"][0]["o"]["x"], json!([0.42]), "the ease's control points as tangents");
        let turned = ks["r"]["k"][1]["s"][0].as_f64().expect("rotation");
        assert!(turned < 0.0, "a counter-clockwise turn is a negative Lottie rotation: {turned}");
        let faded = (ks["o"]["k"][0]["s"][0].as_f64(), ks["o"]["k"][1]["s"][0].as_f64());
        assert!(matches!(faded, (Some(a), Some(b)) if a > b), "fades out: {faded:?}");
        // The spring is sampled at every frame between its keys.
        assert_eq!(times("s"), (0..=30).map(f64::from).collect::<Vec<_>>());
    }

    /// `motion.export` of `node` as Lottie: the document and its warnings.
    fn lottie_of(s: &mut Session, node: &serde_json::Value) -> (serde_json::Value, Vec<String>) {
        use base64::Engine as _;
        let out = s.execute("motion.export", &json!({"format": "lottie", "node": node})).expect("export");
        let bytes = base64::engine::general_purpose::STANDARD.decode(out["data"].as_str().expect("data")).expect("base64");
        let warnings = serde_json::from_value(out["warnings"].clone()).expect("warnings");
        (serde_json::from_slice(&bytes).expect("JSON"), warnings)
    }

    /// Every shape item of type `ty` in `items`, groups searched too.
    fn items_of<'a>(items: &'a serde_json::Value, ty: &str, out: &mut Vec<&'a serde_json::Value>) {
        for it in items.as_array().into_iter().flatten() {
            if it["ty"] == ty {
                out.push(it);
            }
            items_of(&it["it"], ty, out);
        }
    }

    fn layer<'a>(lottie: &'a serde_json::Value, name: &str) -> &'a serde_json::Value {
        lottie["layers"].as_array().and_then(|l| l.iter().find(|l| l["nm"] == name)).expect("layer")
    }

    #[test]
    fn lottie_paints_outlines_and_springs_stay_valid_and_bounded() {
        let mut s = Session::new();
        s.execute("motion.timeline", &json!({"duration": 1000, "fps": 30})).expect("timeline");
        let frame = s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 200, "name": "Stage"})).expect("frame")["id"].clone();
        let make = |s: &mut Session, name: &str| {
            s.execute("shape.rectangle", &json!({"x": 10, "y": 10, "width": 40, "height": 20, "parent": frame, "name": name})).expect("rect")["id"]
                .clone()
        };
        let plain = make(&mut s, "Plain");
        s.execute("node.set", &json!({"id": plain, "props": {"fills": ["#ff0000", "#00ff00"], "strokes": ["#0000ff"], "strokeWeight": 2}}))
            .expect("paints");
        let chamfered = make(&mut s, "Chamfered");
        s.execute("node.set", &json!({"id": chamfered, "props": {"cornerRadius": 8, "cornerStyle": "chamfer"}})).expect("corners");
        let path = "M0 0 L10 0 L10 10 Z M20 0 L30 0";
        let mixed =
            s.execute("node.create", &json!({"type": "vector", "path": path, "parent": frame, "name": "Mixed"})).expect("vector")["id"].clone();
        s.execute("node.set", &json!({"id": mixed, "props": {"fills": ["#ff0000"], "strokes": ["#000000"]}})).expect("paints");
        // A spring towards a key far past the end of the timeline.
        for (time, v) in [(0u64, 1.0), (4_000_000_000, 2.0)] {
            let value = json!({"Vec2": {"x": v, "y": v}});
            s.execute("motion.keyframe", &json!({"ids": [plain], "property": "Scale", "time": time, "value": value})).expect("key");
        }
        s.execute("motion.keyframeEase", &json!({"node": plain, "property": "Scale", "time": 0, "ease": "SpringBouncy"})).expect("spring");
        let (lottie, _) = lottie_of(&mut s, &frame);

        let mut paints = Vec::new();
        for l in lottie["layers"].as_array().expect("layers") {
            items_of(&l["shapes"], "fl", &mut paints);
            items_of(&l["shapes"], "st", &mut paints);
        }
        assert!(paints.len() >= 5, "two fills and a stroke, the frame's fill, the vector's paints: {}", paints.len());
        assert!(paints.iter().all(|p| p["c"]["k"].is_array() && p["c"]["a"].is_number()), "every colour is a property: {paints:?}");

        let mut rects = Vec::new();
        items_of(&layer(&lottie, "Chamfered")["shapes"], "rc", &mut rects);
        assert!(rects.is_empty(), "chamfered corners keep their outline");

        let mixed = &layer(&lottie, "Mixed")["shapes"];
        let groups = mixed.as_array().expect("shapes");
        assert_eq!(groups.len(), 2, "the strokes and the fills follow their own geometry: {mixed}");
        let count = |g: &serde_json::Value, ty: &str| {
            let mut v = Vec::new();
            items_of(&g["it"], ty, &mut v);
            v.len()
        };
        assert!(count(&groups[0], "st") == 1 && count(&groups[1], "fl") == 1, "{mixed}");
        assert!(count(&groups[0], "sh") > count(&groups[1], "sh"), "the open segment is stroked too: {mixed}");

        let op = lottie["op"].as_f64().expect("op");
        let keys = layer(&lottie, "Plain")["ks"]["s"]["k"].as_array().expect("keys").len() as f64;
        assert!(keys <= op + 3.0, "sampled only over the timeline: {keys} keys for {op} frames");
    }

    #[test]
    fn a_fading_group_fades_the_layers_inside_it() {
        let mut s = Session::new();
        s.execute("motion.timeline", &json!({"duration": 1000, "fps": 30})).expect("timeline");
        let frame = s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 200, "name": "Stage"})).expect("frame")["id"].clone();
        let rects: Vec<_> = ["A", "B"]
            .into_iter()
            .map(|name| {
                s.execute("shape.rectangle", &json!({"x": 10, "y": 10, "width": 40, "height": 20, "parent": frame, "name": name})).expect("rect")
                        ["id"]
                        .clone()
            })
            .collect();
        let group = s.execute("object.group", &json!({"ids": rects, "name": "Pair"})).expect("group")["id"].clone();
        for (time, v) in [(0, 1.0), (1000, 0.0)] {
            s.execute("motion.keyframe", &json!({"ids": [group], "property": "Opacity", "time": time, "value": {"Scalar": v}})).expect("key");
        }
        let (lottie, warnings) = lottie_of(&mut s, &frame);
        for name in ["A", "B"] {
            let o = &layer(&lottie, name)["ks"]["o"];
            assert_eq!(o["a"], 1, "{name} fades with its group");
            let keys = o["k"].as_array().expect("keys");
            let (first, last) = (keys[0]["s"][0].as_f64(), keys[keys.len() - 1]["s"][0].as_f64());
            assert!(matches!((first, last), (Some(a), Some(b)) if a > b && b < 1e-9), "{name}: {first:?} to {last:?}");
        }
        assert!(warnings.iter().any(|w| w.contains("Pair")), "the overlap the fade can't keep is named: {warnings:?}");
    }

    #[test]
    fn a_timeline_is_only_set_on_a_page() {
        let mut s = Session::new();
        let layer = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).expect("rect")["id"].clone();
        assert!(s.execute("motion.timeline", &json!({"page": layer, "duration": 5000})).is_err());
        assert!(s.doc().expect("doc").timelines.is_empty());
    }
}
