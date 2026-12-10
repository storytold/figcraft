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
            "motion.fromStates",
            "Keyframes from two states",
            "{from, to, time?, duration?, ease?} (two top-level frames: every layer of `from` whose name path matches a layer of `to`, as smart animate pairs them, gets keyframes on each property that differs, its own value at `time` (0) and its match's at `time + duration` (300 ms), the segment eased by `ease` (EaseOut); the page's timeline grows to fit; refused when such a track already has a key inside the span; returns the keys added, the layers keyed and the layers left without a match)",
            true,
            from_states
        ),
    ]
}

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

    #[test]
    fn a_timeline_is_only_set_on_a_page() {
        let mut s = Session::new();
        let layer = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).expect("rect")["id"].clone();
        assert!(s.execute("motion.timeline", &json!({"page": layer, "duration": 5000})).is_err());
        assert!(s.doc().expect("doc").timelines.is_empty());
    }
}
