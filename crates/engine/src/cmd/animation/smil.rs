//! `motion.export {format: "svg"}`: a layer's SVG export with the page's Motion timeline played
//! in it as SMIL animation.
//!
//! The drawing is the normal SVG export of the page as the timeline starts, left as it is: only
//! `<animate>` and `<animateTransform>` elements are added, so a viewer that ignores SMIL shows the
//! first frame. An animated layer's group takes its position, scale and rotation (as the change
//! from the start, pivoting on the layer's centre) and its opacity; its own paths take their
//! outline (width, height and corner radius) and the first solid fill's colour, read from the
//! exporter itself at each key. Values sit on the keyframes and bezier eases become key splines;
//! what SMIL has no form for (springs, clips, back eases, tracks easing differently over one
//! stretch) is sampled into linear steps at the timeline's frame rate.
//!
//! The exporter's groups carry no ids unless asked to, so each layer's group is found in a second
//! export of the same frame whose layers are named with a marker: both exports have the same
//! elements in the same order, and the n-th element of one is the n-th of the other.

use super::LaidOutText;
use crate::params::{opt_id, string};
use crate::{EngineError, Result, Session, bad};
use figcraft_doc::anim::motion::{self, AnimProperty, ClipKind, Ease, EvaluatedNode, TimelineSettings, Track};
use figcraft_doc::{Document, ExportFormat, ExportSetting, Node, NodeId};
use figcraft_geom::{Affine, Point};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};

const CMD: &str = "motion.export";
/// The most steps a stretch without an SMIL form is sampled into over the whole timeline.
const MAX_SAMPLES: f64 = 240.0;
/// Starts the name each layer takes in the marked export: a private-use character.
const MARK: char = '\u{E000}';
/// The tracks SVG plays; the others are left out with a warning.
const PLAYED: [AnimProperty; 8] = [
    AnimProperty::Position,
    AnimProperty::Scale,
    AnimProperty::Rotation,
    AnimProperty::Width,
    AnimProperty::Height,
    AnimProperty::Opacity,
    AnimProperty::CornerRadius,
    AnimProperty::FillColor,
];
const MOVES: [AnimProperty; 5] = [AnimProperty::Position, AnimProperty::Scale, AnimProperty::Rotation, AnimProperty::Width, AnimProperty::Height];
const SHAPES: [AnimProperty; 4] = [AnimProperty::Width, AnimProperty::Height, AnimProperty::CornerRadius, AnimProperty::FillColor];
/// The attributes of a layer's own elements that its shape and fill tracks change.
const SHAPE_ATTRS: [&str; 3] = ["d", "fill", "fill-opacity"];

pub(super) fn export(s: &mut Session, p: &Value) -> Result<Value> {
    let format = string(p, "format").ok_or_else(|| bad(CMD, "`format` is required: svg"))?;
    if !format.eq_ignore_ascii_case("svg") {
        return Err(bad(CMD, format!("`format` must be svg, not {format}")));
    }
    let (page, ids) = exported(s, p)?;
    let doc = s.doc()?;
    let mut setting = export_setting(p, "svg")?;
    setting.format = ExportFormat::Svg;
    let timeline = doc.timelines.get(&page).copied().unwrap_or_default();
    let out = animated_svg(doc, page, &ids, &setting, timeline)?;
    let mut res = json!({"format": "svg", "animated": out.animated, "warnings": out.warnings});
    match string(p, "path") {
        Some(path) => {
            crate::file_access::write(&path, out.svg.as_bytes())?;
            res["path"] = json!(path);
            res["bytes"] = json!(out.svg.len());
        }
        None => {
            use base64::Engine as _;
            res["data"] = json!(base64::engine::general_purpose::STANDARD.encode(&out.svg));
        }
    }
    Ok(res)
}

/// The page an export plays the timeline of (`page`, else `node`'s, else the current one) and the
/// layers it draws: `node`, or the page's top-level layers.
pub(super) fn exported(s: &Session, p: &Value) -> Result<(NodeId, Vec<NodeId>)> {
    let doc = s.doc()?;
    let node = opt_id(CMD, p, "node")?;
    let page = match (opt_id(CMD, p, "page")?, node) {
        (Some(page), _) => page,
        (None, Some(n)) => doc.page_of(n).ok_or(EngineError::NoNode(n))?,
        (None, None) => s.page()?,
    };
    let Some(page_node) = doc.node(page).filter(|n| n.is_page()) else {
        return Err(bad(CMD, format!("{} is not a page", page.0)));
    };
    let ids = match node {
        None => page_node.children.clone(),
        Some(n) if n == page => page_node.children.clone(),
        Some(n) if doc.page_of(n) == Some(page) => vec![n],
        Some(n) => return Err(bad(CMD, format!("layer {} is not on page {}", n.0, page.0))),
    };
    Ok((page, ids))
}

/// `file.export`'s options for `format` (an image format), read the way it reads them.
pub(super) fn export_setting(p: &Value, format: &str) -> Result<ExportSetting> {
    let mut q = p.clone();
    if let Some(o) = q.as_object_mut() {
        o.insert("format".into(), json!(format));
    }
    super::super::file::export_setting(CMD, ExportSetting::default(), &q)
}

/// An animated SVG and what it left out.
pub struct AnimatedSvg {
    pub svg: String,
    /// Layers that took animation.
    pub animated: usize,
    pub warnings: Vec<String>,
}

/// `ids` (on `page`) exported as SVG with `setting`, the page's timeline added as SMIL animation.
pub fn animated_svg(doc: &Document, page: NodeId, ids: &[NodeId], setting: &ExportSetting, timeline: TimelineSettings) -> Result<AnimatedSvg> {
    let start = motion::evaluate_measured(doc, page, 0.0, &LaidOutText);
    let svg = export_text(&start, ids, setting)?;
    let mut warnings = Vec::new();
    // The layers the export draws: with `contentsOnly` off the whole page, a slice its container.
    let drawn = super::super::file::drawn_layers(&start, ids, setting);
    let exported: HashSet<NodeId> = drawn.iter().flat_map(|i| doc.subtree(*i)).collect();
    let layers: Vec<NodeId> = motion::animated_nodes(doc, page).into_iter().filter(|i| exported.contains(i)).collect();
    if layers.is_empty() {
        return Ok(AnimatedSvg { svg, animated: 0, warnings });
    }
    // The timeline as SVG can play it: the other tracks are left out (their start stays drawn).
    let mut played = doc.clone();
    for id in &layers {
        let Some(n) = played.node_mut(*id) else { continue };
        let name = n.name.clone();
        n.motion.tracks.retain(|t| {
            let keep = !t.visible || PLAYED.contains(&t.property);
            if !keep {
                warnings.push(format!("{name}: its {} track is left out ({})", t.property.name(), why_left_out(t.property)));
            }
            keep
        });
    }
    // The same frame with every exported layer named by its id, and ids written.
    let mut marked = start.clone();
    for id in &exported {
        if let Some(n) = marked.node_mut(*id) {
            n.name = format!("{MARK}{}", id.0);
        }
    }
    let marked_setting = ExportSetting { svg_id_attribute: true, ..setting.clone() };
    let plain = parse(&svg);
    let tree = Tree::new(parse(&export_text(&marked, ids, &marked_setting)?));
    if tree.els.len() != plain.len() || tree.els.iter().zip(&plain).any(|(a, b)| a.name != b.name) {
        warnings.push("the animation is left out: the drawing could not be matched to its layers".into());
        return Ok(AnimatedSvg { svg, animated: 0, warnings });
    }
    let origin = super::super::file::export_area(&start, ids, setting).map_or(Affine::IDENTITY, |a| Affine::translate((-a.x0, -a.y0)));
    let dur = f64::from(timeline.duration_ms.max(1));
    let step = f64::from(timeline.frame_ms()).max(dur / MAX_SAMPLES);
    let timing = Timing { dur, looping: timeline.looping };
    let shape_layers = layers
        .iter()
        .copied()
        .filter(|id| {
            played.node(*id).is_some_and(|n| {
                n.motion.tracks.iter().any(|t| t.visible && SHAPES.contains(&t.property))
                    || n.motion.clips.iter().any(|c| c.visible && c.kind == ClipKind::Size)
            })
        })
        .collect();
    let mut shapes = Shapes { marked, played: &played, page, ids, setting: marked_setting, layers: shape_layers, cache: HashMap::new() };
    // Markup per element: as its first children, and (`appends`) as its last.
    let (mut inserts, mut appends): (BTreeMap<usize, String>, BTreeMap<usize, String>) = (BTreeMap::new(), BTreeMap::new());
    let mut animated = 0;
    for id in &layers {
        let Some(n) = played.node(*id) else { continue };
        let Some(&g) = tree.layers.get(id) else {
            warnings.extend(drawn_inside(&start, &tree, *id).map(|why| format!("{}: {why}, so its animation is left out", n.name)));
            continue;
        };
        let before = inserts.values().map(String::len).sum::<usize>();
        let name = n.name.clone();
        let clips = |kinds: &[ClipKind]| n.motion.clips.iter().any(|c| c.visible && kinds.contains(&c.kind));
        let tracks =
            |props: &[AnimProperty]| -> Vec<&Track> { n.motion.tracks.iter().filter(|t| t.visible && props.contains(&t.property)).collect() };

        // Opacity, on the group. A layer drawn as an image has its start opacity in the image; one
        // fading in from nothing shows the images of its opaque render while it plays.
        let mut shown: Vec<(String, bool, String)> = Vec::new();
        let fades = tracks(&[AnimProperty::Opacity]);
        let fade_clips = clips(&[ClipKind::Opacity]);
        if !fades.is_empty() || fade_clips {
            let o0 = start.node(*id).map_or(1.0, |s| f64::from(s.opacity));
            let fade = image_fade(&tree, &shapes, *id, g, o0, &name, &mut warnings);
            let mut at = |t: f64| Some(Sample::of(vec![f64::from(local_at(n, t).opacity) / fade.baked]));
            if let Some(keys) = plan(dur, step, &fades, fade_clips, &mut at).filter(|k| changes(k)) {
                inserts.entry(g).or_default().push_str(&animate_markup("opacity", &keys, |s| fmt(s.nums[0], 4), &timing));
                for (el, markup) in fade.markup {
                    inserts.entry(el).or_default().push_str(&markup);
                }
                shown = fade.shown.into_iter().map(|(tag, over)| (tag, over, String::new())).collect();
            }
        }
        let embedded = !tree.images(g).is_empty() || !shown.is_empty();
        if embedded {
            warnings.push(format!("{name}: its effects are an image of the start, so only its position, scale, rotation and opacity animate"));
        }

        // Position, scale and rotation: the change from the start, on the group, or on what it
        // holds when the group carries the clip of a frame around it (a transform on the group
        // would move that clip too).
        let moves = tracks(&MOVES);
        let move_clips = clips(&[ClipKind::Position, ClipKind::Rotation, ClipKind::Scale, ClipKind::Size]);
        if !moves.is_empty() || move_clips {
            let parent = start.node(*id).and_then(|s| s.parent).map_or(Affine::IDENTITY, |p| start.world_transform(p));
            let outer = origin * parent;
            let first = local_at(n, 0.0);
            let pivot = outer * first.transform * Point::new(first.width / 2.0, first.height / 2.0);
            let found = transform_targets(&tree, g);
            // The frame's clip moves along when the group carrying it (or holding what it clips) takes the move.
            let clip_moves = found.is_none() || (tree.els[g].attr("clip-path").is_none() && clipped_above(doc, *id, &drawn));
            // What the group holds moves on its own: so do the images shown while it plays.
            let held = found.as_ref().is_some_and(|f| f.first().is_none_or(|(el, _)| *el != g));
            let targets = found.unwrap_or_else(|| vec![(g, Affine::IDENTITY)]);
            let mut moved = false;
            let start_inv = first.transform.inverse();
            let turn = |t: f64| match motion::value_at(n, AnimProperty::Rotation, t) {
                Some(motion::AnimValue::Scalar(r)) => r,
                _ => 0.0,
            };
            let turn0 = turn(0.0);
            // The animation of an element already transformed by `m`.
            let markup = |m: Affine| -> Option<String> {
                if m.determinant().abs() < 1e-12 {
                    return None;
                }
                let m_inv = m.inverse();
                let pivot = m_inv * pivot;
                // A rotation reads as the timeline's angle (a full turn stays one), mirrored by a
                // flipping transform around it.
                let sense = (outer.determinant() * m.determinant()).signum();
                let mut at = |t: f64| {
                    let delta = m_inv * outer * local_at(n, t).transform * start_inv * outer.inverse() * m;
                    Some(Sample::of(parts(delta, pivot, -(turn(t) - turn0) * sense)))
                };
                plan(dur, step, &moves, move_clips, &mut at).filter(|k| changes(k)).map(|keys| transform_markup(&keys, pivot, &timing))
            };
            for (el, m) in targets {
                if let Some(mk) = markup(m) {
                    inserts.entry(el).or_default().push_str(&mk);
                    moved = true;
                }
            }
            for (tag, _, inner) in shown.iter_mut().filter(|_| held) {
                inner.extend(parse(tag).first().and_then(|e| e.attr("transform").map_or(Some(Affine::IDENTITY), matrix)).and_then(&markup));
            }
            if moved && clip_moves {
                warnings.push(format!("{name}: the clip of the frame around it moves with it"));
            }
            // The file is the size of the start: an exported layer that moves can leave it.
            if moved && drawn.contains(id) {
                warnings.push(format!(
                    "{name}: the file is its size at the start, so where it moves it can leave the picture; export the frame around it"
                ));
            }
        }

        show_while_playing(&tree, g, &shown, &mut inserts, &mut appends);

        // The outline and the fill, on the layer's own elements, as the exporter writes them.
        let reshapes = tracks(&SHAPES);
        let reshape_clips = clips(&[ClipKind::Size]);
        if (!reshapes.is_empty() || reshape_clips) && embedded {
            warnings.push(format!("{name}: its size, corner radius and fill colour are left out (it is drawn as an image)"));
        } else if !reshapes.is_empty() || reshape_clips {
            if n.clip
                && n.kind.is_frame_like()
                && !n.children.is_empty()
                && (reshape_clips || reshapes.iter().any(|t| t.property != AnimProperty::FillColor))
            {
                warnings.push(format!("{name}: its content stays clipped to its size at the start"));
            }
            let mut changed_shape = false;
            for (j, el) in tree.owned(g).into_iter().enumerate() {
                for attr in SHAPE_ATTRS {
                    let mut at = |t: f64| {
                        let v = shapes.attr_at(t, *id, j, &tree.els[el].name, attr)?;
                        Some(Sample::text(&if attr == "d" { with_corners(&v).unwrap_or(v) } else { v }))
                    };
                    match plan(dur, step, &reshapes, reshape_clips, &mut at) {
                        // Outlines of other commands don't interpolate: SMIL would jump between them.
                        Some(keys) if keys.iter().any(|k| k.value.shape != keys[0].value.shape) => changed_shape = true,
                        Some(keys) if changes(&keys) => {
                            inserts.entry(el).or_default().push_str(&animate_markup(attr, &keys, |s| s.text.clone(), &timing));
                        }
                        Some(_) => {}
                        // There at the start and missing later: the drawing changed shape.
                        None => changed_shape |= at(0.0).is_some(),
                    }
                }
            }
            if changed_shape {
                warnings.push(format!("{name}: its outline or fill is left out, as its drawing changes shape over the timeline"));
            }
        }
        if inserts.values().map(String::len).sum::<usize>() > before {
            animated += 1;
        }
    }
    Ok(AnimatedSvg { svg: splice(&svg, &plain, &inserts, &appends), animated, warnings })
}

/// How the fade of layer `id` (group `g`, opacity `o0` at the start) plays when it is drawn as an
/// image: what its opacities are divided by, the markup (per element) that plays the opaque render,
/// and the `<image/>` tags of a whole render that replaces the start's vectors while it plays.
fn image_fade(tree: &Tree, shapes: &Shapes, id: NodeId, g: usize, o0: f64, name: &str, warnings: &mut Vec<String>) -> Fade {
    let on_group = tree.els[g].attr("opacity");
    let images = tree.images(g);
    if on_group.is_none() && o0 < 0.999 {
        // The start opacity is in the pixels: each image swaps to its opaque render, and the group fades.
        let (_, opaque) = shapes.opaque_images(id);
        if opaque.len() == images.len() {
            let swap = |(el, OpaqueImage { href, .. }): (usize, OpaqueImage)| {
                // The image's own opacity (a backdrop's) is the layer's start opacity too.
                let own = tree.els[el].attr("opacity").map_or("", |_| "<set attributeName=\"opacity\" to=\"1\"/>");
                (el, format!("<set attributeName=\"href\" to=\"{href}\"/>{own}"))
            };
            return Fade { baked: 1.0, markup: images.into_iter().zip(opaque).map(swap).collect(), shown: Vec::new() };
        }
        warnings.push(format!("{name}: it is drawn as an image at its start opacity, so it fades no higher than that"));
        return Fade { baked: o0, ..Fade::default() };
    }
    if on_group != Some("0") {
        return Fade::default();
    }
    // Fully transparent at the start, the exporter draws the layer as vectors without its effects.
    let (whole, opaque) = shapes.opaque_images(id);
    if opaque.len() <= images.len() {
        return Fade::default();
    }
    let shown = opaque.into_iter().map(|i| (i.tag, i.over)).collect();
    if !whole {
        if !images.is_empty() {
            warnings.push(format!("{name}: it starts fully transparent, so its effects drawn as images are left out"));
            return Fade::default();
        }
        // Images over or under its vectors (noise, a backdrop): shown beside them while it plays.
        return Fade { shown, ..Fade::default() };
    }
    // Drawn whole as an image once visible: that render replaces the vectors while it plays, without
    // the filter the group has for them (the render has its effects already).
    let hide = "<set attributeName=\"display\" to=\"none\"/>";
    let mut markup: Vec<(usize, String)> = tree.kids[g].iter().map(|k| (*k, hide.to_string())).collect();
    if tree.els[g].attr("filter").is_some() {
        markup.push((g, "<set attributeName=\"filter\" to=\"none\"/>".into()));
    }
    Fade { baked: 1.0, markup, shown }
}

/// How a layer's fade plays (see [`image_fade`]).
struct Fade {
    baked: f64,
    markup: Vec<(usize, String)>,
    /// `<image/>` tags shown only while it plays, each with whether it goes over the vectors.
    shown: Vec<(String, bool)>,
}

impl Default for Fade {
    fn default() -> Self {
        Fade { baked: 1.0, markup: Vec::new(), shown: Vec::new() }
    }
}

/// Group `g` with the images `shown` (tag, drawn over the vectors, own animation) it shows while
/// playing, in the drawing order of the opaque render: under the vectors first, over them last.
fn show_while_playing(
    tree: &Tree,
    g: usize,
    shown: &[(String, bool, String)],
    inserts: &mut BTreeMap<usize, String>,
    appends: &mut BTreeMap<usize, String>,
) {
    for (tag, over, inner) in shown {
        let to = if *over && !tree.els[g].empty { &mut *appends } else { &mut *inserts };
        to.entry(g).or_default().push_str(&playback_only(tag, inner));
    }
}

/// `tag` (an empty element) as one only SMIL shows: hidden, shown once the animation starts, with
/// `inner` (its own animation) inside.
fn playback_only(tag: &str, inner: &str) -> String {
    let open = tag.trim_end_matches('>').trim_end_matches('/').trim_end();
    let name = open.trim_start_matches('<').split(|c: char| c.is_ascii_whitespace()).next().unwrap_or("g");
    format!("{open} display=\"none\"><set attributeName=\"display\" to=\"inline\"/>{inner}</{name}>")
}

/// A square-cornered rectangle's outline (`M x0 y0 L x1 y0 L x1 y1 L x0 y1 Z`) written the way the
/// exporter writes a rounded one, with corners of no size, so a radius growing from or to zero
/// interpolates. `None` for any other outline.
fn with_corners(d: &str) -> Option<String> {
    let s = Sample::text(d);
    let [x0, y0, x1, ya, xb, y1, xc, yb] = s.nums[..] else { return None };
    if s.shape != "M# #L# #L# #L# #Z" || (ya, xb, xc, yb) != (y0, x1, x0, y1) {
        return None;
    }
    let p = |x: f64, y: f64| format!("{} {}", fmt(x, 3), fmt(y, 3));
    let corner = |x: f64, y: f64| format!("L{0}C{0} {0} {0}L{0}", p(x, y));
    Some(format!("M{}{}{}{}{}Z", p(x0, y0), corner(x1, y0), corner(x1, y1), corner(x0, y1), corner(x0, y0)))
}

/// Why a visible layer `id` has no group of its own to animate: a layer above it draws it, as an
/// image or as part of its own shape (a boolean's operands). `None` for a layer that isn't drawn.
fn drawn_inside(start: &Document, tree: &Tree, id: NodeId) -> Option<String> {
    for a in std::iter::once(id).chain(start.ancestors(id)) {
        let n = start.node(a)?;
        if let Some(g) = tree.layers.get(&a).filter(|_| a != id) {
            let how = if tree.images(*g).is_empty() { "as part of its shape" } else { "as one image" };
            return Some(format!("{} draws it {how}", n.name));
        }
        if !n.visible {
            return None;
        }
    }
    None
}

/// Why a track SVG doesn't play is left out.
fn why_left_out(p: AnimProperty) -> &'static str {
    match p {
        AnimProperty::FontSize | AnimProperty::LineHeight | AnimProperty::LetterSpacing => "text is not laid out again in SVG",
        p if p.is_gradient() => "gradients are not animated in SVG",
        _ => "not animated in SVG",
    }
}

/// The layer at `t`, with the tracks it plays.
fn local_at(n: &Node, t: f64) -> Node {
    let mut out = n.clone();
    motion::evaluate_node(n, t).apply_to(n, &mut out);
    out
}

/// Whether a frame above `id`, within the exported layers, clips it.
fn clipped_above(doc: &Document, id: NodeId, ids: &[NodeId]) -> bool {
    if ids.contains(&id) {
        return false;
    }
    for a in doc.ancestors(id) {
        if doc.node(a).is_some_and(|n| n.clip && n.kind.is_frame_like()) {
            return true;
        }
        if ids.contains(&a) {
            break;
        }
    }
    false
}

/// Where a layer's transform animation goes, each with the transform it already has: its group,
/// or (the group carrying a clip from outside the layer) each element the group holds. `None`
/// when one of those has a transform that isn't a matrix.
fn transform_targets(tree: &Tree, g: usize) -> Option<Vec<(usize, Affine)>> {
    if tree.els[g].attr("clip-path").is_none() {
        return Some(vec![(g, Affine::IDENTITY)]);
    }
    tree.kids[g]
        .iter()
        .map(|k| match tree.els[*k].attr("transform") {
            None => Some((*k, Affine::IDENTITY)),
            Some(t) => matrix(t).map(|m| (*k, m)),
        })
        .collect()
}

fn matrix(t: &str) -> Option<Affine> {
    let inner = t.trim().strip_prefix("matrix(")?.strip_suffix(')')?;
    let v: Vec<f64> = inner.split([' ', ',']).filter(|s| !s.is_empty()).map(str::parse).collect::<std::result::Result<_, _>>().ok()?;
    let c: [f64; 6] = v.try_into().ok()?;
    Some(Affine::new(c))
}

/// `a` as the change SMIL can write: `[dx, dy, rotation, skewX, scale x, scale y]` with `a` =
/// translate(d) · (about `pivot`: rotate · skewX · scale). The rotation is the one of its turns
/// nearest `expect` (degrees), so a full turn between two keys reads as one.
fn parts(a: Affine, pivot: Point, expect: f64) -> Vec<f64> {
    let [m0, m1, m2, m3, ..] = a.as_coeffs();
    let moved = a * pivot;
    let sx = m0.hypot(m1);
    let angle = if sx > 1e-12 { m1.atan2(m0).to_degrees() } else { 0.0 };
    let angle = angle + 360.0 * ((expect - angle) / 360.0).round();
    let (sin, cos) = angle.to_radians().sin_cos();
    let sy = -sin * m2 + cos * m3;
    let skew = if sy.abs() > 1e-12 { ((cos * m2 + sin * m3) / sy).atan().to_degrees() } else { 0.0 };
    vec![moved.x - pivot.x, moved.y - pivot.y, angle, skew, sx, sy]
}

/// One value of an animated attribute: its text and the numbers in it, with what lies between
/// them (two values interpolate number by number only when that matches).
#[derive(Clone, Debug, PartialEq)]
struct Sample {
    text: String,
    nums: Vec<f64>,
    shape: String,
}

impl Sample {
    fn of(nums: Vec<f64>) -> Self {
        Sample { text: String::new(), nums, shape: String::new() }
    }

    /// An attribute's text: a `#rrggbb` colour as its channels, otherwise its numbers.
    fn text(v: &str) -> Self {
        if let Some(hex) = v.strip_prefix('#').filter(|h| h.len() == 6 && h.is_ascii())
            && let Ok(rgb) = (0..3).map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).map(f64::from)).collect::<std::result::Result<Vec<_>, _>>()
        {
            return Sample { text: v.into(), nums: rgb, shape: "#".into() };
        }
        fn flush(cur: &mut String, nums: &mut Vec<f64>, shape: &mut String) {
            if !cur.is_empty() {
                match cur.parse::<f64>() {
                    Ok(n) => {
                        nums.push(n);
                        shape.push('#');
                    }
                    Err(_) => shape.push_str(cur),
                }
                cur.clear();
            }
        }
        let (mut nums, mut shape, mut cur) = (Vec::new(), String::new(), String::new());
        for c in v.chars() {
            match c {
                '-' => {
                    flush(&mut cur, &mut nums, &mut shape);
                    cur.push(c);
                }
                '0'..='9' | '.' => cur.push(c),
                _ => {
                    flush(&mut cur, &mut nums, &mut shape);
                    shape.push(c);
                }
            }
        }
        flush(&mut cur, &mut nums, &mut shape);
        Sample { text: v.into(), nums, shape }
    }

    /// Whether `self` is `a` eased `u` of the way to `b`, within what the values are rounded to.
    fn between(&self, a: &Sample, b: &Sample, u: f64) -> bool {
        // A colour's channels are whole numbers.
        let rounding = if self.shape == "#" { 0.51 } else { 0.0 };
        self.shape == a.shape
            && a.shape == b.shape
            && self.nums.len() == a.nums.len()
            && a.nums.len() == b.nums.len()
            && self
                .nums
                .iter()
                .zip(&a.nums)
                .zip(&b.nums)
                .all(|((v, a), b)| (v - (a + (b - a) * u)).abs() <= (1e-3 * a.abs().max(b.abs()).max(1.0)).max(rounding))
    }
}

/// A value at a time, and the key spline of the stretch that ends there (`None`: linear).
#[derive(Clone, Debug)]
struct Key {
    t: f64,
    value: Sample,
    spline: Option<[f32; 4]>,
}

/// The keys of an attribute that `tracks` drive (with `clips`, clips too) over `0..=dur`, from
/// `at` (its value at a time). A stretch between keyframes where one track moves with a bezier
/// ease (and the attribute follows it) is one key spline, a held key a jump, anything else steps of
/// `step` ms. `None` when `at` has no value somewhere.
fn plan(dur: f64, step: f64, tracks: &[&Track], clips: bool, at: &mut dyn FnMut(f64) -> Option<Sample>) -> Option<Vec<Key>> {
    let mut cuts = vec![0.0, dur];
    if !clips {
        cuts.extend(tracks.iter().flat_map(|t| t.keys.iter().map(|k| f64::from(k.time_ms))).filter(|t| *t > 0.0 && *t < dur));
    }
    cuts.sort_by(f64::total_cmp);
    cuts.dedup();
    let mut keys = vec![Key { t: 0.0, value: at(0.0)?, spline: None }];
    for w in cuts.windows(2) {
        let (a, b) = (w[0], w[1]);
        let from = keys.last().map(|k| k.value.clone())?;
        let to = at(b)?;
        let moving: Vec<&&Track> = tracks.iter().filter(|t| t.value_at(a) != t.value_at(b)).collect();
        if !clips && moving.is_empty() {
            keys.push(Key { t: b, value: to, spline: None });
            continue;
        }
        // The ease of each moving track's segment ending at `b`, and whether that segment starts at `a`.
        let segments: Option<Vec<(Ease, bool)>> = moving
            .iter()
            .map(|t| {
                let i = t.segment_start(a)?;
                let start = t.keys[i];
                (f64::from(t.keys.get(i + 1)?.time_ms) == b).then_some((start.easing, f64::from(start.time_ms) == a))
            })
            .collect();
        if !clips && let Some(segments) = segments {
            if segments.iter().all(|(e, _)| *e == Ease::Hold) {
                keys.push(Key { t: b, value: from, spline: None });
                keys.push(Key { t: b, value: to, spline: None });
                continue;
            }
            let ease = segments[0].0;
            if segments.iter().all(|s| *s == (ease, true))
                && let Some(c) = ease.control_points().filter(|c| c.iter().all(|v| (0.0..=1.0).contains(v)))
                && follows(a, b, &from, &to, &ease, at)?
            {
                keys.push(Key { t: b, value: to, spline: (!ease.is_linear()).then_some(c) });
                continue;
            }
        }
        let n = ((b - a) / step).ceil().max(1.0) as usize;
        for k in 1..n {
            keys.push(Key { t: a + (b - a) * k as f64 / n as f64, value: at(a + (b - a) * k as f64 / n as f64)?, spline: None });
        }
        keys.push(Key { t: b, value: to, spline: None });
    }
    Some(keys)
}

/// Whether the attribute changes at all.
fn changes(keys: &[Key]) -> bool {
    keys.iter().any(|k| k.value != keys[0].value)
}

/// Whether the attribute follows `ease` from `a` to `b`, as a key spline plays it.
fn follows(a: f64, b: f64, from: &Sample, to: &Sample, ease: &Ease, at: &mut dyn FnMut(f64) -> Option<Sample>) -> Option<bool> {
    for tau in [0.25f32, 0.5, 0.75] {
        let v = at(a + (b - a) * f64::from(tau))?;
        if !v.between(from, to, f64::from(ease.ease(tau))) {
            return Some(false);
        }
    }
    Some(true)
}

/// The timing every animation of the export shares.
struct Timing {
    dur: f64,
    looping: bool,
}

impl Timing {
    /// `dur`, `keyTimes`, the key splines and what happens at the end, as attributes.
    fn attrs(&self, keys: &[Key]) -> String {
        let times: Vec<String> = keys.iter().map(|k| fmt(k.t / self.dur, 6)).collect();
        let mut s = format!(" dur=\"{}ms\" keyTimes=\"{}\"", fmt(self.dur, 3), times.join(";"));
        if keys.iter().any(|k| k.spline.is_some()) {
            let splines: Vec<String> =
                keys[1..].iter().map(|k| k.spline.unwrap_or([0.0, 0.0, 1.0, 1.0]).map(|v| fmt(f64::from(v), 4)).join(" ")).collect();
            s.push_str(&format!(" calcMode=\"spline\" keySplines=\"{}\"", splines.join(";")));
        }
        s.push_str(if self.looping { " repeatCount=\"indefinite\"" } else { " fill=\"freeze\"" });
        s
    }
}

fn animate_markup(attr: &str, keys: &[Key], value: impl Fn(&Sample) -> String, timing: &Timing) -> String {
    let values: Vec<String> = keys.iter().map(|k| value(&k.value)).collect();
    format!("<animate attributeName=\"{attr}\" values=\"{}\"{}/>", values.join(";"), timing.attrs(keys))
}

/// The `<animateTransform>`s of a change planned as [`parts`]: a move alone is one translation;
/// otherwise the move to the pivot, the rotation, skew and scale that change, and the way back.
fn transform_markup(keys: &[Key], pivot: Point, timing: &Timing) -> String {
    let differs = |i: usize, rest: f64| keys.iter().any(|k| (k.value.nums[i] - rest).abs() > 1e-6);
    let one = |kind: &str, value: &dyn Fn(&[f64]) -> String| {
        let values: Vec<String> = keys.iter().map(|k| value(&k.value.nums)).collect();
        format!(
            "<animateTransform attributeName=\"transform\" type=\"{kind}\" additive=\"sum\" values=\"{}\"{}/>",
            values.join(";"),
            timing.attrs(keys)
        )
    };
    let (turns, skews, scales) = (differs(2, 0.0), differs(3, 0.0), differs(4, 1.0) || differs(5, 1.0));
    if !(turns || skews || scales) {
        return one("translate", &|v| format!("{} {}", fmt(v[0], 3), fmt(v[1], 3)));
    }
    let mut out = one("translate", &|v| format!("{} {}", fmt(v[0] + pivot.x, 3), fmt(v[1] + pivot.y, 3)));
    if turns {
        out.push_str(&one("rotate", &|v| fmt(v[2], 4)));
    }
    if skews {
        out.push_str(&one("skewX", &|v| fmt(v[3], 4)));
    }
    if scales {
        out.push_str(&one("scale", &|v| format!("{} {}", fmt(v[4], 5), fmt(v[5], 5))));
    }
    let back = format!("{} {}", fmt(-pivot.x, 3), fmt(-pivot.y, 3));
    let end = if timing.looping { " repeatCount=\"indefinite\"" } else { " fill=\"freeze\"" };
    out.push_str(&format!(
        "<animateTransform attributeName=\"transform\" type=\"translate\" additive=\"sum\" from=\"{back}\" to=\"{back}\" dur=\"{}ms\"{end}/>",
        fmt(timing.dur, 3)
    ));
    out
}

/// `v` with at most `places` decimals.
fn fmt(v: f64, places: i32) -> String {
    if !v.is_finite() {
        return "0".into();
    }
    let k = 10f64.powi(places);
    let r = (v * k).round() / k;
    if r == 0.0 { "0".into() } else { format!("{r}") }
}

/// The SVG text of `ids` exported from `doc`.
fn export_text(doc: &Document, ids: &[NodeId], setting: &ExportSetting) -> Result<String> {
    let (bytes, _) = super::super::file::export_file(doc, ids, setting, 1.0)?;
    String::from_utf8(bytes).map_err(|e| EngineError::Other(e.to_string()))
}

/// The layers' shapes and fills as the exporter writes them at any time: the marked start with the
/// shape and fill tracks of `layers` played, exported, and their elements' attributes kept.
struct Shapes<'a> {
    marked: Document,
    played: &'a Document,
    page: NodeId,
    ids: &'a [NodeId],
    setting: ExportSetting,
    layers: Vec<NodeId>,
    /// Per time (its bits): each layer's own elements, with their name and shape attributes.
    cache: HashMap<u64, Option<HashMap<NodeId, Vec<Owned>>>>,
}

/// An `<image/>` of a layer's opaque render: its `href`, its whole tag, and whether it is drawn
/// over the layer's vectors.
struct OpaqueImage {
    href: String,
    tag: String,
    over: bool,
}

#[derive(Clone)]
struct Owned {
    name: String,
    attrs: Vec<(String, String)>,
}

impl Shapes<'_> {
    /// `attr` of the `j`-th own element of `layer` at `t`, which has to be a `name` there.
    fn attr_at(&mut self, t: f64, layer: NodeId, j: usize, name: &str, attr: &str) -> Option<String> {
        let key = t.to_bits();
        if !self.cache.contains_key(&key) {
            let shot = self.export_at(t);
            self.cache.insert(key, shot);
        }
        let el = self.cache.get(&key)?.as_ref()?.get(&layer)?.get(j).filter(|o| o.name == name)?;
        el.attrs.iter().find(|(k, _)| k == attr).map(|(_, v)| v.clone()).or_else(|| (attr == "fill-opacity").then(|| "1".into()))
    }

    /// The images layer `id`'s group holds, drawn at the start but opaque, and whether they are
    /// all it holds (the layer drawn whole).
    fn opaque_images(&self, id: NodeId) -> (bool, Vec<OpaqueImage>) {
        let mut doc = self.marked.clone();
        if let Some(n) = doc.node_mut(id) {
            n.opacity = 1.0;
        }
        let Ok(text) = export_text(&doc, self.ids, &self.setting) else { return (false, Vec::new()) };
        let tree = Tree::new(parse(&text));
        let Some(&g) = tree.layers.get(&id) else { return (false, Vec::new()) };
        let images = tree.images(g);
        let whole = images.len() == tree.kids[g].len();
        // The vectors start at the group's first element that isn't an image.
        let vectors = tree.kids[g].iter().copied().find(|k| tree.els[*k].name != "image").unwrap_or(usize::MAX);
        let tags = images
            .into_iter()
            .filter_map(|i| {
                let el = &tree.els[i];
                Some(OpaqueImage { href: el.attr("href")?.to_string(), tag: text.get(el.start..el.end)?.to_string(), over: i > vectors })
            })
            .collect();
        (whole, tags)
    }

    fn export_at(&self, t: f64) -> Option<HashMap<NodeId, Vec<Owned>>> {
        let mut doc = self.marked.clone();
        for (id, ev) in motion::evaluate_frame(self.played, self.page, t).nodes {
            if !self.layers.contains(&id) {
                continue;
            }
            // Only the shape and fill: the rest stays as it starts, so the elements stay the same.
            let shape = EvaluatedNode {
                width: ev.width,
                height: ev.height,
                corner_radius: ev.corner_radius,
                fill_color: ev.fill_color,
                ..Default::default()
            };
            if let (Some(base), Some(out)) = (self.marked.node(id).cloned(), doc.node_mut(id)) {
                shape.apply_to(&base, out);
            }
        }
        let tree = Tree::new(parse(&export_text(&doc, self.ids, &self.setting).ok()?));
        let own = |g: usize| -> Vec<Owned> {
            tree.owned(g)
                .into_iter()
                .map(|i| Owned {
                    name: tree.els[i].name.clone(),
                    attrs: tree.els[i].attrs.iter().filter(|(k, _)| SHAPE_ATTRS.contains(&k.as_str())).cloned().collect(),
                })
                .collect()
        };
        Some(self.layers.iter().filter_map(|id| Some((*id, own(*tree.layers.get(id)?)))).collect())
    }
}

/// A start tag of the exported SVG.
#[derive(Debug)]
struct El {
    name: String,
    /// Byte range of the start tag.
    start: usize,
    end: usize,
    /// `<…/>`.
    empty: bool,
    /// Byte offset of the end tag (of an empty element, its start).
    close: usize,
    attrs: Vec<(String, String)>,
    parent: Option<usize>,
}

impl El {
    fn attr(&self, key: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }
}

/// The start tags of `svg` in document order: the exporter's own output, so no CDATA, comments
/// or `<` in text, and attribute values in quotes.
fn parse(svg: &str) -> Vec<El> {
    let b = svg.as_bytes();
    let (mut out, mut stack, mut i) = (Vec::<El>::new(), Vec::<usize>::new(), 0);
    let past = |from: usize, c: u8| b[from..].iter().position(|x| *x == c).map_or(b.len(), |p| from + p + 1);
    while let Some(s) = b[i..].iter().position(|x| *x == b'<').map(|p| i + p) {
        match b.get(s + 1) {
            Some(b'/') => {
                if let Some(open) = stack.pop() {
                    out[open].close = s;
                }
                i = past(s, b'>');
            }
            Some(b'?' | b'!') => i = past(s, b'>'),
            _ => {
                let mut j = s + 1;
                while j < b.len() && !matches!(b[j], b'/' | b'>') && !b[j].is_ascii_whitespace() {
                    j += 1;
                }
                let name = svg[s + 1..j].to_string();
                let (mut attrs, mut empty) = (Vec::new(), false);
                loop {
                    while j < b.len() && b[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    match b.get(j) {
                        None => break,
                        Some(b'>') => {
                            j += 1;
                            break;
                        }
                        Some(b'/') => {
                            empty = true;
                            j = past(j, b'>');
                            break;
                        }
                        _ => {
                            let k = j;
                            while j < b.len() && !matches!(b[j], b'=' | b'>' | b'/') && !b[j].is_ascii_whitespace() {
                                j += 1;
                            }
                            let key = svg[k..j].to_string();
                            if b.get(j) != Some(&b'=') || !matches!(b.get(j + 1), Some(b'"' | b'\'')) {
                                j = j.max(k + 1);
                                continue;
                            }
                            let q = b[j + 1];
                            let v = j + 2;
                            j = past(v, q);
                            attrs.push((key, svg[v..j.saturating_sub(1).max(v)].to_string()));
                        }
                    }
                }
                out.push(El { name, start: s, end: j, empty, close: s, attrs, parent: stack.last().copied() });
                if !empty {
                    stack.push(out.len() - 1);
                }
                i = j;
            }
        }
    }
    out
}

/// The parsed marked export: each layer's first group, each element's children and the layer
/// whose group holds it nearest.
struct Tree {
    els: Vec<El>,
    layers: HashMap<NodeId, usize>,
    kids: Vec<Vec<usize>>,
    owner: Vec<Option<usize>>,
}

impl Tree {
    fn new(els: Vec<El>) -> Self {
        let (mut layers, mut kids, mut owner) = (HashMap::new(), vec![Vec::new(); els.len()], Vec::with_capacity(els.len()));
        for (i, el) in els.iter().enumerate() {
            let mark = (el.name == "g").then(|| el.attr("id")).flatten().and_then(|id| id.strip_prefix(MARK));
            if let Some(p) = el.parent {
                kids[p].push(i);
            }
            owner.push(if mark.is_some() { Some(i) } else { el.parent.and_then(|p| owner[p]) });
            // A layer drawn twice (a shown mask, a pattern's source) is animated where it first draws.
            if let Some(id) = mark.and_then(|m| m.parse::<u64>().ok()) {
                layers.entry(NodeId(id)).or_insert(i);
            }
        }
        Tree { els, layers, kids, owner }
    }

    /// The `<image>`s right inside group `g`: renders of the layer's effects, or of the layer whole.
    fn images(&self, g: usize) -> Vec<usize> {
        self.kids[g].iter().copied().filter(|k| self.els[*k].name == "image").collect()
    }

    /// The elements group `g` holds outside the groups of the layers in it.
    fn owned(&self, g: usize) -> Vec<usize> {
        (g + 1..self.els.len()).filter(|i| self.owner[*i] == Some(g)).collect()
    }
}

/// `svg` with `inserts` (markup per element index into `els`) added as the elements' first children
/// and `appends` as the last children of elements that aren't empty.
fn splice(svg: &str, els: &[El], inserts: &BTreeMap<usize, String>, appends: &BTreeMap<usize, String>) -> String {
    // Each edit replaces the bytes `from..to` with its text; first children before last ones.
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    for (i, markup) in inserts {
        let Some(el) = els.get(*i) else { continue };
        if el.empty {
            let open = svg[el.start..el.end].trim_end_matches('>').trim_end_matches('/').trim_end();
            edits.push((el.start, el.end, format!("{open}>{markup}</{}>", el.name)));
        } else {
            edits.push((el.end, el.end, markup.clone()));
        }
    }
    edits.extend(appends.iter().filter_map(|(i, markup)| els.get(*i).filter(|el| !el.empty).map(|el| (el.close, el.close, markup.clone()))));
    edits.sort_by_key(|e| e.0);
    let mut out = String::with_capacity(svg.len() + edits.iter().map(|e| e.2.len()).sum::<usize>());
    let mut done = 0;
    for (from, to, markup) in edits {
        out.push_str(&svg[done..from]);
        out.push_str(&markup);
        done = to;
    }
    out.push_str(&svg[done..]);
    out
}
