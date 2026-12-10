//! The Motion timeline as CSS: one `@keyframes` rule per animated layer and a class rule that
//! plays it, named as the layer's class in the HTML code of its top-level frame.
//!
//! A stop sits at every keyframe and at both ends of every clip cycle (and just before a cycle
//! that starts over, so the one before plays to its end), with the values
//! [`motion::evaluate_node`] gives there, so the stops land on what the timeline shows. The
//! segment after a stop eases by the curve its properties share: a bezier or preset as
//! `cubic-bezier()`, a spring as `linear()` through its samples, a hold as `steps()`. Where the
//! properties ease differently, or a stop splits a curve, the segment is sampled into more stops.

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;

use figcraft_color::PaintKind;
use figcraft_doc::anim::motion::{self, AnimProperty, Clip, EvaluatedNode, Track};
use figcraft_doc::anim::motion::{Ease, TextUnit};
use figcraft_doc::{Document, EffectKind, Node, NodeId, NodeKind};
use figcraft_geom::Vec2;

use super::html::{Markup, Names, class_name, kind_word};
use super::{CodeLang, Ctx, num};

/// Most cycles of one clip written as stops; a clip repeating more often is approximated.
const MAX_CYCLES: u32 = 500;
/// Points a spring's `linear()` curve passes through.
const SPRING_POINTS: usize = 40;
/// Most stops a segment whose properties ease differently is sampled into.
const MAX_SAMPLES: u32 = 30;

/// The CSS of a page's Motion timeline.
pub(crate) struct MotionCss {
    pub css: String,
    /// Layers written (each one `@keyframes` and one class rule).
    pub layers: usize,
    /// What CSS could not carry, one line each.
    pub warnings: Vec<String>,
}

/// The CSS of `ids`' animations on `page`'s timeline. Layers without motion are skipped.
pub(crate) fn motion_css(doc: &Document, page: NodeId, ids: &[NodeId]) -> MotionCss {
    let timeline = doc.timelines.get(&page).copied().unwrap_or_default();
    let duration = timeline.duration_ms.max(1);
    let animated: Vec<&Node> = ids.iter().filter_map(|id| doc.node(*id)).filter(|n| !n.motion.is_empty()).collect();
    let classes = html_classes(doc, page, &animated);
    // A layer the HTML code doesn't reach (past its depth limit) takes a class of its own.
    let mut names = Names::default();
    for c in classes.values() {
        names.insert(c.clone());
    }
    let mut out = MotionCss { css: String::new(), layers: 0, warnings: Vec::new() };
    for n in animated {
        for t in n.motion.tracks.iter().filter(|t| t.visible && !css_animates(t.property)) {
            out.warnings.push(format!("{}: {} left out: CSS can't animate it", n.name, t.property.name()));
        }
        let stops = stops(n, duration, timeline.fps, &mut out.warnings);
        if stops.iter().all(|(t, _)| decls(n, &motion::evaluate_node(n, *t)).is_empty()) {
            continue;
        }
        let class = classes.get(&n.id).cloned().unwrap_or_else(|| class_name(&n.name, kind_word(n), &mut names));
        let name = format!("{class}-motion");
        let _ = writeln!(out.css, "/* {} */\n@keyframes {name} {{", n.name.replace("*/", "* /"));
        let mut transform = false;
        for (t, timing) in &stops {
            let _ = writeln!(out.css, "  {}% {{", dec(t / duration as f64 * 100.0, 6));
            for (k, v) in decls(n, &motion::evaluate_node(n, *t)) {
                transform |= k == "transform";
                let _ = writeln!(out.css, "    {k}: {v};");
            }
            if let Some(f) = timing {
                let _ = writeln!(out.css, "    animation-timing-function: {f};");
            }
            out.css.push_str("  }\n");
        }
        let count = if timeline.looping { "infinite" } else { "1" };
        let _ = writeln!(out.css, "}}\n.{class} {{\n  animation-name: {name};\n  animation-duration: {duration}ms;");
        let _ = writeln!(out.css, "  animation-timing-function: linear;\n  animation-iteration-count: {count};\n  animation-fill-mode: both;");
        if transform {
            // The timeline turns and scales a layer about its centre.
            out.css.push_str("  transform-origin: center;\n");
        }
        out.css.push_str("}\n\n");
        out.layers += 1;
    }
    out.css.truncate(out.css.trim_end().len());
    if !out.css.is_empty() {
        out.css.push('\n');
    }
    out
}

/// The class the HTML code of each layer's top-level frame (the layer itself, when it sits on the
/// page) gives `layers`, so a layer shares its class with its rule there even when other layers
/// have its name.
fn html_classes(doc: &Document, page: NodeId, layers: &[&Node]) -> HashMap<NodeId, String> {
    let top_level = |n: &Node| {
        let mut cur = n;
        for _ in 0..10_000 {
            match cur.parent.filter(|p| *p != page).and_then(|p| doc.node(p)) {
                Some(parent) => cur = parent,
                None => break,
            }
        }
        cur.id
    };
    let roots: BTreeSet<NodeId> = layers.iter().map(|n| top_level(n)).collect();
    let mut out = HashMap::new();
    for root in roots {
        let ctx = Ctx::new(doc, root);
        let mut markup = Markup::new(&ctx, CodeLang::Html);
        markup.node(root, None, 0, "");
        for (id, class) in markup.classes {
            out.entry(id).or_insert(class);
        }
    }
    out
}

/// Whether a CSS property animates `p` (a gradient's stops and handles, and the stroke, have none
/// the layer CSS writes them with).
fn css_animates(p: AnimProperty) -> bool {
    !(p.is_gradient() || matches!(p, AnimProperty::StrokeColor | AnimProperty::StrokeWeight))
}

/// The stops of `n`'s animation over a timeline of `duration` ms, each with the timing function of
/// the segment it starts (`None`: linear, or the last stop).
fn stops(n: &Node, duration: u32, fps: u32, warnings: &mut Vec<String>) -> Vec<(f64, Option<String>)> {
    let mut times: BTreeSet<u32> = [0, duration].into();
    let tracks: Vec<&Track> = n.motion.tracks.iter().filter(|t| t.visible && css_animates(t.property)).collect();
    times.extend(tracks.iter().flat_map(|t| t.keys.iter().map(|k| k.time_ms)).filter(|t| *t <= duration));
    let clips: Vec<&Clip> = n.motion.clips.iter().filter(|c| c.visible).collect();
    // Where a clip that doesn't yoyo starts a cycle over: the value jumps back to the cycle's start
    // there, so a stop just before holds where the cycle before ended.
    let mut restarts = BTreeSet::new();
    for c in &clips {
        let end = c.end_ms(duration).min(duration);
        let (from, to) = c.endpoints();
        let last = c.total_ms().map(|total| u64::from(c.delay_ms) + u64::from(total));
        let mut t = c.delay_ms;
        for cycle in 0..=MAX_CYCLES {
            if t > end {
                break;
            }
            times.insert(t);
            if cycle > 0 && !c.yoyo && from != to && last.is_none_or(|last| u64::from(t) < last) {
                restarts.insert(t);
            }
            t = t.saturating_add(c.duration_ms.max(1));
        }
        if t <= end {
            // shortcut: cycles past MAX_CYCLES are sampled like a split curve; write them out if needed.
            warnings.push(format!("{}: {} clip repeats over {MAX_CYCLES} times: its later cycles are approximated", n.name, c.kind.name()));
        }
        times.insert(end);
    }
    let times: Vec<u32> = times.into_iter().collect();
    // A millionth of the timeline: a stop of its own, and under a frame on any timeline.
    let before = duration as f64 * 1e-6;
    let mut out = Vec::with_capacity(times.len());
    for w in times.windows(2) {
        let (a, b) = (w[0], w[1]);
        let need = tracks.iter().map(|t| track_need(t, a, b)).chain(clips.iter().map(|c| clip_need(c, a, b, duration))).fold(Need::Free, Need::and);
        match need {
            Need::Free | Need::Curve(Ease::Linear, _) => out.push((a as f64, None)),
            Need::Curve(e, reversed) => out.push((a as f64, Some(timing(e, reversed)))),
            Need::Sample => {
                let k = (((b - a) as f64 * fps as f64 / 1000.0).ceil() as u32).clamp(2, MAX_SAMPLES);
                out.extend((0..k).map(|i| (a as f64 + (b - a) as f64 * i as f64 / k as f64, None)));
            }
        }
        if restarts.contains(&b) {
            out.push((b as f64 - before, None));
        }
    }
    out.push((duration as f64, None));
    out
}

/// What one property asks of the segment between two stops.
#[derive(Clone, Copy, PartialEq)]
enum Need {
    /// It holds still: any curve does.
    Free,
    /// This curve, `true` played backwards.
    Curve(Ease, bool),
    /// No one curve: the segment is sampled.
    Sample,
}

impl Need {
    fn and(self, other: Need) -> Need {
        match (self, other) {
            (Need::Free, x) | (x, Need::Free) => x,
            (a, b) if a == b => a,
            _ => Need::Sample,
        }
    }
}

/// What `t` asks of the segment `a..b`, which lies inside one of its own segments (every key
/// within the timeline is a stop).
fn track_need(t: &Track, a: u32, b: u32) -> Need {
    let Some(i) = t.segment_start(a as f64) else { return Need::Free };
    let (Some(k0), Some(k1)) = (t.keys.get(i), t.keys.get(i + 1)) else { return Need::Free };
    if k0.value == k1.value {
        return Need::Free;
    }
    match k0.easing {
        // Part of a line is the same line; part of a hold jumps only where the hold ends.
        Ease::Linear => Need::Curve(Ease::Linear, false),
        Ease::Hold if b != k1.time_ms => Need::Free,
        Ease::Hold => Need::Curve(Ease::Hold, false),
        e if k0.time_ms == a && k1.time_ms == b => Need::Curve(e, false),
        _ => Need::Sample,
    }
}

/// What `c` asks of the segment `a..b` on a timeline of `duration` ms.
fn clip_need(c: &Clip, a: u32, b: u32, duration: u32) -> Need {
    let (from, to) = c.endpoints();
    if b <= c.delay_ms || a >= c.end_ms(duration) || from == to {
        return Need::Free;
    }
    let p = u64::from(c.duration_ms.max(1));
    let cycle = u64::from(a.saturating_sub(c.delay_ms)) / p;
    let start = u64::from(c.delay_ms) + cycle * p;
    let reversed = c.yoyo && cycle % 2 == 1;
    match c.easing {
        Ease::Linear => Need::Curve(Ease::Linear, false),
        e if u64::from(a) == start && u64::from(b) == start + p => Need::Curve(e, reversed),
        _ => Need::Sample,
    }
}

/// The CSS timing function of `e`, played backwards when `reversed`.
fn timing(e: Ease, reversed: bool) -> String {
    if e == Ease::Hold {
        // A hold jumps at its end; played backwards, right after its start.
        return if reversed { "steps(1, start)" } else { "steps(1, end)" }.into();
    }
    if let Some([x1, y1, x2, y2]) = e.control_points() {
        let [x1, y1, x2, y2] = if reversed { [1.0 - x2, 1.0 - y2, 1.0 - x1, 1.0 - y1] } else { [x1, y1, x2, y2] };
        let c = [x1, y1, x2, y2].map(|v| dec(f64::from(v), 4));
        return format!("cubic-bezier({})", c.join(", "));
    }
    let mut points = e.sample(SPRING_POINTS);
    if reversed {
        points = points.iter().rev().map(|[t, y]| [1.0 - t, 1.0 - y]).collect();
    }
    let ys: Vec<String> = points.iter().map(|[_, y]| dec(f64::from(*y), 4)).collect();
    format!("linear({})", ys.join(", "))
}

/// The declarations of `ev` on `n`, in the layer CSS's terms, in a fixed order so every stop of a
/// layer lists the same properties.
fn decls(n: &Node, ev: &EvaluatedNode) -> Vec<(&'static str, String)> {
    let px = |v: f64| format!("{}px", num(v));
    let mut out = Vec::new();
    if ev.position.is_some() || ev.rotation.is_some() || ev.scale.is_some() {
        // The layer CSS places the unturned box at the transform's offset; the timeline's
        // position is that box's, turned and scaled about its centre.
        let c = n.transform.as_coeffs();
        let pos = ev.position.unwrap_or_else(|| motion::base_position(n));
        let rot = ev.rotation.unwrap_or_else(|| motion::base_rotation_deg(n));
        let k = ev.scale.unwrap_or(Vec2::new(1.0, 1.0));
        // CSS turns clockwise; the timeline counter-clockwise.
        let v = format!("translate({}, {}) rotate({}deg) scale({}, {})", px(pos.x - c[4]), px(pos.y - c[5]), num(-rot), dec(k.x, 4), dec(k.y, 4));
        out.push(("transform", v));
    }
    if let Some(o) = ev.opacity {
        out.push(("opacity", dec(o.clamp(0.0, 1.0), 4)));
    }
    for (k, v) in [("width", ev.width), ("height", ev.height), ("border-radius", ev.corner_radius)] {
        if let Some(v) = v {
            out.push((k, px(v.max(0.0))));
        }
    }
    if let Some(c) = ev.fill_color {
        let opacity = n.fills.iter().find(|p| matches!(p.kind, PaintKind::Solid { .. })).map_or(1.0, |p| p.opacity);
        let key = if matches!(n.kind, NodeKind::Text(_)) { "color" } else { "background-color" };
        out.push((key, c.with_alpha(c.a * opacity).to_css()));
    }
    if let Some(v) = ev.font_size {
        out.push(("font-size", px(v)));
    }
    if let Some(v) = ev.line_height {
        out.push(("line-height", text_length(v.max(0.0), ev.line_height_unit, "%", 1.0)));
    }
    if let Some(v) = ev.letter_spacing {
        out.push(("letter-spacing", text_length(v, ev.letter_spacing_unit, "em", 0.01)));
    }
    if ev.shadow_x.is_some() || ev.shadow_y.is_some() || ev.shadow_blur.is_some() || ev.shadow_color.is_some() {
        // The layer's whole shadow list, as the layer CSS writes it, with the first drop shadow's
        // animated values.
        let first = motion::first_drop_shadow(&n.effects);
        let shadows: Vec<String> = n
            .effects
            .iter()
            .enumerate()
            .filter(|(_, e)| e.visible)
            .filter_map(|(i, e)| {
                let (inset, s) = match &e.kind {
                    EffectKind::DropShadow(s) => ("", s),
                    EffectKind::InnerShadow(s) => ("inset ", s),
                    _ => return None,
                };
                let ours = Some(i) == first;
                let pick = |v: Option<f64>, base: f64| if ours { v.unwrap_or(base) } else { base };
                let color = if ours { ev.shadow_color.unwrap_or(s.color) } else { s.color };
                let (x, y, blur) = (pick(ev.shadow_x, s.offset.0), pick(ev.shadow_y, s.offset.1), pick(ev.shadow_blur, s.radius).max(0.0));
                Some(format!("{inset}{} {} {} {} {}", px(x), px(y), px(blur), px(s.spread), color.to_css()))
            })
            .collect();
        if !shadows.is_empty() {
            out.push(("box-shadow", shadows.join(", ")));
        }
    }
    if let Some(r) = ev.blur_radius {
        // The layer CSS's blur: half the radius.
        out.push(("filter", format!("blur({})", px(r.max(0.0) / 2.0))));
    }
    out
}

/// A line height or letter spacing in px, or in `percent_unit` (the value times `factor`).
fn text_length(v: f64, unit: TextUnit, percent_unit: &str, factor: f64) -> String {
    match unit {
        TextUnit::Pixels => format!("{}px", num(v)),
        TextUnit::Percent => format!("{}{percent_unit}", dec(v * factor, 4)),
    }
}

/// `v` with at most `places` decimals, no trailing zeros.
fn dec(v: f64, places: usize) -> String {
    if !v.is_finite() {
        return "0".into();
    }
    let s = format!("{v:.places$}");
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.') } else { &s };
    if s == "-0" { "0".into() } else { s.to_string() }
}
