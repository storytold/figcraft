//! Editing variants together: with the mode on, a property edit to a layer inside a variant also
//! goes to the layers with the same name path in the other variants of its set.

use figcraft_geom::{Affine, Point, Vec2};
use serde_json::{Map, Value};

use super::{BTreeSet, Document, Node, NodeId, NodeKind, owning_component, refused_override, variant_set};
use crate::cmd::{lists, styles};
use figcraft_doc::{Region, RegionPaintSpace, Segment, TextData, VectorNetwork, Vertex};

/// Fields an edit never carries to another layer: its type, identity and place in the tree; what
/// ties it to a main component (the main layer it mirrors, its overrides, property bindings, an
/// instance's main and property values: a swap or a detach is structural); a vector's own path;
/// and data attached to the layer. The transform goes over as a move ([`Move`]); the size, corners
/// and variable bindings through the property editor's own operations ([`Plan`]).
const OWN: &[&str] = &[
    "bound",
    "corners",
    "type",
    "id",
    "parent",
    "children",
    "source",
    "overrides",
    "prop_refs",
    "exposed",
    "component",
    "props",
    "description",
    "prop_order",
    "network",
    "plugin_data",
    "annotations",
    "code_links",
    "dev_resources",
    "measurements",
    "dev_status",
    "dev_changed",
    "dev_note",
    "board",
    "markdown",
    "transform",
    "width",
    "height",
];

/// A text's characters and what is laid over their ranges: copied whole when the characters
/// change; otherwise the ranges are each text's own and a range edit stays in its layer.
const TEXT_CONTENT: &[&str] = &["characters", "runs", "paragraphs"];

/// What of a text lies over its chars and paragraphs: its base style, its ranges' styles, its
/// paragraphs' lists (and `styles.text`, the text style all its chars link to). Styling a range
/// changes them; that stays in the layer.
const TEXT_RANGES: &[&str] = &["style", "runs", "paragraphs", "list"];

/// What places a layer, which a layer inside an instance takes from its main.
const PLACING: &[&str] = &["constraints", "child_layout", "layout"];

/// Lists whose items an edit changes field by field when the counterpart's list is like the edited
/// layer's (as long, each changed item of the same kind); otherwise the list goes over whole.
const LISTS: &[&str] = &["fills", "strokes", "effects", "grids"];

/// One step of a path into a layer's JSON.
#[derive(Clone, Debug, PartialEq)]
enum Seg {
    Key(String),
    Index(usize),
}

/// A field the edit changed, at `path`, and its new value (`None`: back to its default).
#[derive(Clone, Debug)]
struct Change {
    path: Vec<Seg>,
    value: Option<Value>,
    /// A text style field the edit set on the whole text: the counterpart's ranges take it too.
    runs: bool,
    /// In an item of a [`LISTS`] list: the list's length and the item's kind before the edit, and
    /// the whole list after it, written instead where the counterpart's list differs.
    list: Option<(usize, Option<Value>, Value)>,
}

impl Change {
    fn new(path: Vec<Seg>, value: Option<Value>) -> Self {
        Self { path, value, runs: false, list: None }
    }

    fn key(&self) -> &str {
        match self.path.first() {
            Some(Seg::Key(k)) => k,
            _ => "",
        }
    }
}

/// What goes to one counterpart.
struct Plan {
    twin: NodeId,
    /// The changed fields.
    changes: Vec<Change>,
    moved: Option<Move>,
    /// `node.set` properties, each set applied on its own: the new size (a resize, as the W and H
    /// fields do it) and the corners.
    props: Vec<Map<String, Value>>,
    /// The size came with paint spaces that kept their units ([`kept_paint_units`]).
    keeps_units: bool,
    /// Variable bindings set (`Some`) or taken away, by field.
    binds: Vec<(String, Option<String>)>,
    /// The styles the command linked (or unlinked, `None`), by field (`fillStyle`, …).
    styles: Vec<(String, Option<String>)>,
    /// The edit set the layer's fills: a text counterpart's characters' own fills go.
    fills: bool,
    /// The characters text editing left (typing): spliced into the counterpart's own text.
    typed: Option<String>,
}

/// How a layer moved in its parent's space: turned (scaled, flipped) about its centre by `turn`,
/// its centre moved by `by`.
#[derive(Clone, Copy, Debug)]
struct Move {
    turn: Affine,
    by: Vec2,
}

impl Move {
    fn of(old: &Node, new: &Node) -> Option<Self> {
        if old.transform == new.transform || old.transform.determinant().abs() < 1e-12 {
            return None;
        }
        let [a, b, c, d, ..] = (new.transform * old.transform.inverse()).as_coeffs();
        let centre = |t: Affine| t * Point::new(old.width / 2.0, old.height / 2.0);
        Some(Self { turn: Affine::new([a, b, c, d, 0.0, 0.0]), by: centre(new.transform) - centre(old.transform) })
    }

    /// The transform of layer `n` moved the same way, from where it is.
    fn on(&self, n: &Node) -> Affine {
        let c = (n.transform * Point::new(n.width / 2.0, n.height / 2.0)).to_vec2();
        Affine::translate(self.by + c) * self.turn * Affine::translate(-c) * n.transform
    }
}

/// What an edit to carry to the other variants was, as far as the caller knows.
#[derive(Clone, Copy, Debug, Default)]
pub struct VariantEdit<'a> {
    /// A text edit of this layer: only its fields go over.
    pub text: Option<NodeId>,
    /// The edit moved points (vector edit mode, a path command): a vector's box and place follow
    /// from its points and stay each vector's own.
    pub paths: bool,
    /// The `node.set` properties a command set: a new `path` is a path edit too, and
    /// `cornerRadius` sets every corner where one corner's field sets that corner.
    pub props: Option<&'a Map<String, Value>>,
    /// The field a `variable.bind` bound or unbound.
    pub bind: Option<&'a str>,
    /// The styles the command linked to whole layers (or unlinked, `None`), by field
    /// (`fillStyle`, `strokeStyle`, `effectStyle`, `gridStyle`, `textStyle`), in the order it did.
    pub styles: &'a [(&'a str, Option<&'a str>)],
    /// The styles came from applying a style (`style.apply`), not from `node.set`'s style fields:
    /// a fill style replaces a text's characters' own fills, a text style only goes on text.
    pub applied: bool,
    /// The layers the command named: the bindings it made (`bind`, `{$var}` in `props`) and the
    /// styles it linked are theirs, and go over even where they leave the layer as it was.
    pub targets: &'a [NodeId],
    /// The edit styled a text's chars or paragraphs (a range, the selected chars or the edited
    /// paragraphs), even all of them: what lies over them ([`TEXT_RANGES`]) stays its own.
    pub ranged: bool,
}

/// Link layer `id` to style `sid` for `field` (`None`: unlink it) as the command did; `applied`
/// as [`VariantEdit::applied`].
fn apply_style(doc: &mut Document, id: NodeId, field: &str, sid: Option<&str>, applied: bool) {
    let Some(n) = doc.node_mut(id) else { return };
    match field {
        "textStyle" if applied && n.kind.text().is_none() => return,
        "fillStyle" if applied => lists::take_character_fills(n),
        _ => {}
    }
    // A style that doesn't fit the layer isn't applied.
    let _ = styles::apply_style_ref(doc, id, field, sid);
}

impl VariantEdit<'_> {
    /// The bindings the command made, each with whether it first let go of the paint's other
    /// names (a `{$var}` fill or stroke does).
    fn bindings(&self) -> Vec<(&str, bool)> {
        let props = self.props.into_iter().flatten();
        let vars = props.filter(|(k, v)| crate::cmd::props::variable_prop("node.set", k, v).ok().flatten().is_some());
        self.bind.map(|f| (f, false)).into_iter().chain(vars.map(|(k, _)| (k.as_str(), true))).collect()
    }
}

/// Carry the property edits made to layers inside variants since `before` to their counterparts:
/// the layers at the same name path ([`name_path`]) in each other variant of the set, whatever
/// their type. Each changed field goes over on its own, and only where the counterpart has such a
/// field; a move or turn goes to each counterpart from where it is. A layer the edit added,
/// removed, moved in the tree or changed into another type, a layer the edit changed itself and
/// the variants themselves are left alone, as is what a counterpart inside an instance takes from
/// its main. `edit` says what the edit was, as far as the caller knows.
pub fn mirror_variant_edits(doc: &mut Document, before: &Document, edit: VariantEdit) {
    let text = edit.text;
    let paths = edit.paths || edit.props.is_some_and(|p| p.contains_key("path"));
    let bindings = edit.bindings();
    // shortcut: an edit of more layers than this (a file replaced whole) isn't mirrored; raise it if
    // a real variant edit ever goes past it.
    let Some(mut changed) = doc.changed_ids(before, 10_000) else { return };
    // A binding or style the command applied is an edit of its layers even where it changed
    // nothing there.
    let bound_targets: &[NodeId] = if bindings.is_empty() && edit.styles.is_empty() { &[] } else { edit.targets };
    for t in bound_targets {
        if !changed.contains(t) {
            changed.push(*t);
        }
    }
    let edited: BTreeSet<NodeId> = changed.iter().copied().collect();
    // Layers the edit added, removed, moved in the tree or changed into another type (a detach):
    // what it changed inside them is part of that, not an edit of their own.
    let structural: BTreeSet<NodeId> = changed
        .iter()
        .copied()
        .filter(|i| match (before.node(*i), doc.node(*i)) {
            (Some(old), Some(new)) => old.parent != new.parent || old.kind.type_name() != new.kind.type_name(),
            _ => true,
        })
        .collect();
    let mut plans: Vec<Plan> = Vec::new();
    for id in changed.iter().filter(|i| text.is_none_or(|t| t == **i)) {
        if structural.contains(id) || before.ancestors(*id).iter().any(|a| structural.contains(a)) {
            continue;
        }
        let (Some(old), Some(new)) = (before.node(*id), doc.node(*id)) else { continue };
        let Some(variant) = owning_component(before, *id).filter(|v| v != id) else { continue };
        let Some(set) = variant_set(before, variant) else { continue };
        // A binding or style the command applied on this layer goes to every counterpart, even
        // where it changed nothing here: theirs may differ, and the operation brings their
        // characters' fills up. Other layers the command moved applied none.
        let named = bound_targets.contains(id);
        let bindings: &[(&str, bool)] = if named { &bindings } else { &[] };
        let links: &[(&str, Option<&str>)] = if named { edit.styles } else { &[] };
        let explicit: BTreeSet<&str> = bindings.iter().map(|(f, _)| *f).collect();
        let fields: BTreeSet<&str> = old.bound.keys().chain(new.bound.keys()).map(String::as_str).chain(explicit.iter().copied()).collect();
        // Text editing and styling a range drop the bindings of what they set (a size, a font)
        // where they did it: that stays the layer's own too.
        let local = text.is_some() || edit.ranged;
        let mut binds: Vec<(String, Option<String>)> = fields
            .into_iter()
            .filter(|f| (!local && old.bound.get(*f) != new.bound.get(*f)) || explicit.contains(f))
            .map(|f| (f.to_string(), new.bound.get(f).cloned()))
            .collect();
        // Unbinding first: a binding moved to another name of the same field stays.
        binds.sort_by_key(|b| b.1.is_some());
        // What binding, unbinding or applying a style did to the paints each counterpart's own
        // operation does again to its own.
        let typed = old.kind.text().map(|t| &t.characters) != new.kind.text().map(|t| &t.characters);
        // Of a text edit only the typing goes over, into each counterpart's own styled text:
        // styling the selected chars stays the layer's own, and other commands made while editing
        // went over as they ran.
        let typed_chars = new.kind.text().filter(|_| text.is_some() && typed).map(|t| t.characters.clone());
        let mut changes = match text {
            Some(_) => Vec::new(),
            None => changes(&rebound(doc, old, new, bindings, links, edit.applied), new),
        };
        if edit.ranged && new.kind.text().is_some() {
            let text_link = |c: &Change| c.key() == "styles" && c.path.get(1) == Some(&Seg::Key("text".into()));
            changes.retain(|c| !(TEXT_RANGES.contains(&c.key()) || text_link(c)));
        }
        // Geometry that follows from something else stays each layer's own: new characters lay a
        // text out anew, an edited path refits a vector's box, a parent's resize places its
        // children by their constraints (the counterpart's own resize places its children).
        let reshaped = reshaped(old, new) || (paths && matches!(new.kind, NodeKind::Vector { .. }));
        let parent_resized =
            new.parent.and_then(|p| before.node(p).zip(doc.node(p))).is_some_and(|(a, b)| (a.width, a.height) != (b.width, b.height));
        let derived = text.is_some() || typed || reshaped || parent_resized;
        let moved = if derived { None } else { Move::of(old, new) };
        // A resize, as the W and H fields make it; a side its content or its auto layout parent
        // sizes stays the counterpart's own.
        let mut size = Map::new();
        for (key, is_w, a, b) in [("width", true, old.width, new.width), ("height", false, old.height, new.height)] {
            if !derived && a != b && !follows(new, is_w) {
                size.insert(key.into(), b.into());
            }
        }
        let mut props = vec![size];
        props.extend(corner_props(old, new, edit.props));
        props.retain(|p| !p.is_empty());
        let links: Vec<(String, Option<String>)> = links.iter().map(|(f, s)| (f.to_string(), s.map(str::to_string))).collect();
        if changes.is_empty() && moved.is_none() && props.is_empty() && binds.is_empty() && links.is_empty() && typed_chars.is_none() {
            continue;
        }
        let Some(path) = name_path(before, variant, *id) else { continue };
        // A layer-level fill edit reaches every character of a text counterpart too.
        let fills = changes.iter().any(|c| c.key() == "fills") && !lists::has_character_fills(new);
        for other in before.node(set).map(|n| n.children.as_slice()).unwrap_or_default() {
            if *other == variant || owning_component(before, *other) != Some(*other) {
                continue;
            }
            // A text edit edits only its text: a counterpart a command made while editing went
            // over to still takes the typing.
            if let Some(twin) = find(before, *other, &path).filter(|t| text.is_some() || !edited.contains(t)) {
                plans.push(Plan {
                    twin,
                    changes: changes.clone(),
                    moved,
                    props: props.clone(),
                    keeps_units: kept_paint_units(old, new),
                    binds: binds.clone(),
                    styles: links.clone(),
                    fills,
                    typed: typed_chars.clone(),
                });
            }
        }
    }
    // Outer layers first: a resize places the children by their constraints, and their own edits
    // start from there.
    plans.sort_by_key(|p| before.ancestors(p.twin).len());
    // Typing sets a text's chars, not its typography: only its text variable lets go (below).
    let twins: Vec<NodeId> = plans.iter().filter(|p| p.typed.is_none()).map(|p| p.twin).collect();
    let bound = styles::bound_before(doc, &twins);
    for p in plans {
        let twin = p.twin;
        let Some(orig) = doc.node_arc(twin).cloned() else { continue };
        let snapshot = doc.clone();
        // A counterpart inside an instance takes only what an instance overrides: the edit without
        // the move and placing, or nothing.
        let unplaced: Vec<Change> = p.changes.iter().filter(|c| !PLACING.contains(&c.key())).cloned().collect();
        let taken = [(p.changes.clone(), p.moved), (unplaced, None)].into_iter().any(|(changes, moved)| {
            *doc = snapshot.clone();
            let mut n = apply(&orig, &changes, p.fills);
            if let (Some(chars), NodeKind::Text(t)) = (&p.typed, &mut n.kind) {
                splice(t, chars);
                if orig.kind.text().is_some_and(|o| o.characters != t.characters) {
                    n.bound.remove("characters");
                }
            }
            if let Some(m) = moved {
                n.transform = m.on(&orig);
            }
            if let Some(slot) = doc.node_mut(twin) {
                *slot = n;
            }
            for props in &p.props {
                let corners = props.keys().any(|k| k.starts_with("corner"));
                let one_corner = props.keys().any(|k| CORNERS.contains(&k.as_str()));
                if (corners && !orig.kind.has_corner_radius()) || (one_corner && !orig.kind.has_independent_corners()) {
                    continue;
                }
                // What the counterpart can't take (a corner style on a polygon) isn't set.
                let _ = crate::cmd::props::apply("node.set", doc, twin, props);
            }
            if p.keeps_units {
                before.node(twin).into_iter().for_each(|was| keep_paint_units(doc, was));
            }
            for (field, sid) in &p.styles {
                apply_style(doc, twin, field, sid.as_deref(), edit.applied);
            }
            for (field, var) in &p.binds {
                let _ = styles::bind_variable("node.set", doc, &[twin], field, var.as_deref());
            }
            refused_override(before, doc, twin).is_none()
        });
        if !taken {
            *doc = snapshot;
        }
    }
    // A field the edit set drops the counterpart's binding, which would write its old value back.
    styles::detach_edited(doc, &bound);
}

/// `old` with its paints as binding or unbinding their colours as in `new` leaves them
/// ([`styles::bind_variable`]: a text's characters' own fills become the layer's before a fill is
/// bound, a bound colour's alpha moves out of the opacity, an unbound one's back into it), so that
/// is no edit of their own: each counterpart's binding does it to its own paints.
/// The bindings and styles the command applied (`binds`, [`VariantEdit::bindings`], `links`,
/// `applied` as [`VariantEdit`]'s) are done again first, through the operations themselves and in
/// the property editor's order (style links before bindings), on the layer as it was in `doc`
/// (which holds the variables and styles the command brought in), even where they change nothing;
/// the other changed bindings are then followed as that operation leaves a paint.
fn rebound(doc: &Document, old: &Node, new: &Node, binds: &[(&str, bool)], links: &[(&str, Option<&str>)], applied: bool) -> Node {
    let mut out = old.clone();
    if !binds.is_empty() || !links.is_empty() {
        let mut doc = doc.clone();
        if let Some(slot) = doc.node_mut(old.id) {
            *slot = old.clone();
        }
        for (field, sid) in links {
            apply_style(&mut doc, old.id, field, *sid, applied);
        }
        for (field, alone) in binds {
            if *alone && let Ok(n) = doc.get_mut(old.id) {
                styles::unbind_slot(n, *field == "fill", 0);
            }
            let _ = styles::bind_variable("node.set", &mut doc, &[old.id], field, new.bound.get(*field).map(String::as_str));
        }
        out = doc.node(old.id).cloned().unwrap_or(out);
    }
    let var = |n: &Node, fills: bool, i: usize| lists::paint_binding_key(n, fills, i).and_then(|k| n.bound.get(k)).cloned();
    if (0..new.fills.len()).any(|i| var(new, true, i).is_some_and(|v| var(&out, true, i).as_ref() != Some(&v))) {
        lists::take_character_fills(&mut out);
    }
    for (fills, len) in [(true, out.fills.len()), (false, out.strokes.len())] {
        for i in 0..len {
            let (was, now) = (var(&out, fills, i), var(new, fills, i));
            if was != now {
                let field = format!("{}/{i}/color", if fills { "fills" } else { "strokes" });
                styles::rebind_paint_alpha(&mut out.fills, &mut out.strokes, &field, now.is_some());
            }
        }
    }
    out
}

/// Text `t` given the characters `chars`, keeping its own styling: each span of chars that differs
/// replaced on its own (the chars both keep stay as they are), the new ones styled as where they go.
fn splice(t: &mut TextData, chars: &str) {
    let (a, b): (Vec<char>, Vec<char>) = (t.characters.chars().collect(), chars.chars().collect());
    let pre = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let suf = a[pre..].iter().rev().zip(b[pre..].iter().rev()).take_while(|(x, y)| x == y).count();
    let (am, bm) = (&a[pre..a.len() - suf], &b[pre..b.len() - suf]);
    // shortcut: past this many edits in one go the middle is replaced as one span; raise it if a
    // real session types more apart.
    let spans = kept(am, bm, 2_000).map_or_else(|| vec![(0, am.len(), 0, bm.len())], |keep| changed_spans(&keep, am.len(), bm.len()));
    // Last first: the earlier spans keep their places.
    for (a0, a1, b0, b1) in spans.into_iter().rev() {
        t.replace_range(pre + a0, pre + a1, &bm[b0..b1].iter().collect::<String>());
    }
}

/// The chars `a` and `b` have in common, in order, as pairs of their indices: a longest common
/// subsequence (Myers' diff), or None when they differ by more than `max` chars inserted or removed.
fn kept(a: &[char], b: &[char], max: usize) -> Option<Vec<(usize, usize)>> {
    let (n, m) = (a.len() as isize, b.len() as isize);
    // For each number of edits `d`, the furthest `x` reached on each diagonal `k` (-d..=d).
    let mut trace: Vec<Vec<isize>> = Vec::new();
    let at = |v: &Vec<isize>, d: isize, k: isize| v[(k + d) as usize];
    for d in 0..=max.min(a.len() + b.len()) as isize {
        let mut v = vec![0isize; 2 * d as usize + 1];
        for k in (-d..=d).step_by(2) {
            let mut x = match trace.last() {
                None => 0,
                Some(p) if k == -d || (k != d && at(p, d - 1, k - 1) < at(p, d - 1, k + 1)) => at(p, d - 1, k + 1),
                Some(p) => at(p, d - 1, k - 1) + 1,
            };
            let mut y = x - k;
            while x < n && y < m && a[x as usize] == b[y as usize] {
                (x, y) = (x + 1, y + 1);
            }
            v[(k + d) as usize] = x;
            if x >= n && y >= m {
                trace.push(v);
                return Some(backtrack(&trace, n, m));
            }
        }
        trace.push(v);
    }
    None
}

/// The common chars [`kept`] found, walked back from the end of both.
fn backtrack(trace: &[Vec<isize>], n: isize, m: isize) -> Vec<(usize, usize)> {
    let at = |d: isize, k: isize| trace[d as usize][(k + d) as usize];
    let (mut x, mut y) = (n, m);
    let mut keep = Vec::new();
    for d in (0..trace.len() as isize).rev() {
        // Where this edit's run of common chars starts, and where the previous edit ended.
        let ((sx, sy), prev) = if d == 0 {
            ((0, 0), (0, 0))
        } else {
            let k = x - y;
            let down = k == -d || (k != d && at(d - 1, k - 1) < at(d - 1, k + 1));
            let pk = if down { k + 1 } else { k - 1 };
            let (px, py) = (at(d - 1, pk), at(d - 1, pk) - pk);
            // The edit: one char of `b` inserted (down) or one of `a` removed.
            (if down { (px, py + 1) } else { (px + 1, py) }, (px, py))
        };
        while x > sx && y > sy {
            (x, y) = (x - 1, y - 1);
            keep.push((x as usize, y as usize));
        }
        (x, y) = prev;
    }
    keep.reverse();
    keep
}

/// The spans between the chars kept (`keep`, from [`kept`]): `a[a0..a1]` becomes `b[b0..b1]`.
fn changed_spans(keep: &[(usize, usize)], n: usize, m: usize) -> Vec<(usize, usize, usize, usize)> {
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    for &(x, y) in keep.iter().chain(std::iter::once(&(n, m))) {
        if x > i || y > j {
            out.push((i, x, j, y));
        }
        (i, j) = (x + 1, y + 1);
    }
    out
}

/// Whether the edit changed a vector's path other than by scaling it with its box (a resize): a
/// point moved, a radius rounded; its box then follows from the path. What fills it doesn't count.
fn reshaped(old: &Node, new: &Node) -> bool {
    let (NodeKind::Vector { network: a }, NodeKind::Vector { network: b }) = (&old.kind, &new.kind) else { return false };
    let scale = |o: f64, n: f64| if o > 1e-9 { n / o } else { 1.0 };
    let (sx, sy) = (scale(old.width, new.width), scale(old.height, new.height));
    let mut resized = a.clone();
    resized.scale(sx, sy);
    if same_outline(&resized, b) {
        return false;
    }
    // The Scale tool takes the rounding of the points along.
    resized.vertices.iter_mut().for_each(|v| v.radius *= sx);
    (sx - sy).abs() > 1e-9 * sx || !same_outline(&resized, b)
}

/// Whether two networks have the same points, segments and loops, but for rounding.
fn same_outline(a: &VectorNetwork, b: &VectorNetwork) -> bool {
    let near = |(x, y): (f64, f64), (u, v): (f64, f64)| [(x, u), (y, v)].iter().all(|(p, q)| (p - q).abs() <= 1e-9 * p.abs().max(1.0));
    let same_point = |(v, w): (&Vertex, &Vertex)| {
        near((v.x, v.y), (w.x, w.y)) && near((v.radius, 0.0), (w.radius, 0.0)) && Vertex { x: w.x, y: w.y, radius: w.radius, ..*v } == *w
    };
    let same_segment = |(s, t): (&Segment, &Segment)| (s.a, s.b) == (t.a, t.b) && near(s.ta, t.ta) && near(s.tb, t.tb);
    let same_region = |(r, q): (&Region, &Region)| r.loops == q.loops && r.winding == q.winding;
    (a.vertices.len(), a.segments.len(), a.regions.len()) == (b.vertices.len(), b.segments.len(), b.regions.len())
        && a.vertices.iter().zip(&b.vertices).all(same_point)
        && a.segments.iter().zip(&b.segments).all(same_segment)
        && a.regions.iter().zip(&b.regions).all(same_region)
}

/// The paint spaces that vector `n` draws the layer's own fills in.
fn layer_paint_spaces(n: &Node) -> impl Iterator<Item = &RegionPaintSpace> {
    let network = if let NodeKind::Vector { network } = &n.kind { Some(network) } else { None };
    network.into_iter().flat_map(|net| &net.regions).filter(|r| r.fills.is_none()).filter_map(|r| r.paint_space.as_ref())
}

/// Whether the edit scaled the layer's fills by themselves (the Scale tool, for tiles) and kept the units of the paint
/// spaces they are drawn in: the box of such a space then grew, as it doesn't in a resize.
fn kept_paint_units(old: &Node, new: &Node) -> bool {
    layer_paint_spaces(old).zip(layer_paint_spaces(new)).any(|(a, b)| (a.width, a.height) != (b.width, b.height))
}

/// Give the paint spaces that counterpart `was` draws the layer's fills in their old units back, in boxes as large as the
/// resize made them: it took the scaled fills, which would grow twice.
fn keep_paint_units(doc: &mut Document, was: &Node) {
    let Some(NodeKind::Vector { network }) = doc.node_mut(was.id).map(|n| &mut n.kind) else { return };
    let spaces = network.regions.iter_mut().filter(|r| r.fills.is_none()).filter_map(|r| r.paint_space.as_mut());
    for (space, was) in spaces.zip(layer_paint_spaces(was)).filter(|(_, was)| was.transform.determinant().abs() > 1e-12) {
        let [sx, _, _, sy, ..] = (space.transform * was.transform.inverse()).as_coeffs();
        let ([a, b, c, d, ..], [.., x, y]) = (was.transform.as_coeffs(), space.transform.as_coeffs());
        *space = RegionPaintSpace { width: space.width * sx, height: space.height * sy, transform: Affine::new([a, b, c, d, x, y]) };
    }
}

/// Whether `n`'s width (`is_w`) or height follows from something else: its content (hugging, an
/// auto-sized text) or its auto layout parent (filling).
fn follows(n: &Node, is_w: bool) -> bool {
    use figcraft_doc::{Sizing, TextAutoResize};
    let sizing = if is_w { n.child_layout.sizing_h } else { n.child_layout.sizing_v };
    let text = n.kind.text().is_some_and(|t| match t.auto_resize {
        TextAutoResize::WidthAndHeight => true,
        TextAutoResize::Height => !is_w,
        _ => false,
    });
    sizing != Sizing::Fixed || text
}

/// The `node.set` corner properties of the corners `new` has where they differ from `old`'s, each
/// on its own, so a counterpart that can't take one (a corner style on a polygon) takes the rest.
/// The radius field (`cornerRadius` in `props`, the command's) sets every corner, and a vector's
/// points; one corner's field (or, not knowing, an edit that leaves the corners unlike) sets those
/// corners it changed, and the other corners stay the counterpart's.
fn corner_props(old: &Node, new: &Node, props: Option<&Map<String, Value>>) -> Vec<Map<String, Value>> {
    let (a, b) = (&old.corners, &new.corners);
    let r = b.radii;
    let edited: Vec<usize> = (0..4).filter(|i| a.radii[*i] != r[*i]).collect();
    let uniform = |r: &[f64; 4]| r.iter().all(|x| *x == r[0]);
    let every = match props {
        Some(p) if p.contains_key("cornerRadius") => true,
        Some(p) if CORNERS.iter().any(|k| p.contains_key(*k)) => false,
        _ => uniform(&r),
    };
    let mut out = Vec::new();
    if every && !edited.is_empty() {
        out.push(Map::from_iter([("cornerRadius".to_string(), if uniform(&r) { Value::from(r[0]) } else { Value::from(r.to_vec()) })]));
    } else if !edited.is_empty() {
        out.push(edited.iter().map(|i| (CORNERS[*i].to_string(), Value::from(r[*i]))).collect());
    }
    let style = serde_json::to_value(b.style).ok();
    out.extend(
        [("cornerSmoothing", a.smoothing != b.smoothing, Some(b.smoothing.into())), ("cornerStyle", a.style != b.style, style)]
            .into_iter()
            .filter_map(|(k, changed, v)| Some(Map::from_iter([(k.to_string(), v.filter(|_| changed)?)]))),
    );
    out
}

/// The `node.set` fields of the four corners' radii, in the order of [`figcraft_doc::Corners`].
const CORNERS: [&str; 4] = ["topLeftRadius", "topRightRadius", "bottomRightRadius", "bottomLeftRadius"];

/// The fields of `new` that differ from `old`, each as deep as both still have the same shape.
fn changes(old: &Node, new: &Node) -> Vec<Change> {
    let (Some(Value::Object(a)), Some(Value::Object(b))) = (json(old), json(new)) else { return Vec::new() };
    let text = a.get("characters") != b.get("characters");
    let mut out = Vec::new();
    let keys: BTreeSet<&String> = a.keys().chain(b.keys()).collect();
    for k in keys.into_iter().filter(|k| !OWN.contains(&k.as_str()) && a.get(*k) != b.get(*k)) {
        let path = vec![Seg::Key(k.clone())];
        match (text, TEXT_CONTENT.contains(&k.as_str())) {
            (true, true) => out.push(Change::new(path, b.get(k).cloned())),
            (false, true) if k == "runs" => {}
            _ => {
                let from = out.len();
                match (LISTS.contains(&k.as_str()), a.get(k), b.get(k)) {
                    (true, Some(Value::Array(x)), Some(Value::Array(y))) if x.len() == y.len() => {
                        for (i, (p, q)) in x.iter().zip(y).enumerate().filter(|(_, (p, q))| p != q) {
                            let at = vec![Seg::Key(k.clone()), Seg::Index(i)];
                            // An item changed into another kind (a solid fill into a gradient) is
                            // one new item: its fields only make sense together.
                            if p.get("type") != q.get("type") {
                                out.push(Change::new(at, Some(q.clone())));
                            } else {
                                diff(at, Some(p), Some(q), &mut out);
                            }
                        }
                    }
                    _ => diff(path, a.get(k), b.get(k), &mut out),
                }
                if let (true, Some(Value::Array(x)), Some(Value::Array(y))) = (LISTS.contains(&k.as_str()), a.get(k), b.get(k))
                    && x.len() == y.len()
                {
                    for c in &mut out[from..] {
                        let kind = match c.path.get(1) {
                            Some(Seg::Index(i)) => x.get(*i).and_then(|item| item.get("type")).cloned(),
                            _ => None,
                        };
                        c.list = Some((x.len(), kind, Value::Array(y.clone())));
                    }
                }
            }
        }
    }
    if !text {
        let runs = b.get("runs").and_then(Value::as_array).cloned().unwrap_or_default();
        for c in out.iter_mut().filter(|c| c.path.first() == Some(&Seg::Key("style".into()))) {
            c.runs = runs.iter().all(|r| get(r, &c.path) == c.value.as_ref());
        }
    }
    out
}

/// The changes from `a` to `b` below `path`: objects key by key, lists of the same length item by
/// item, anything else whole.
fn diff(path: Vec<Seg>, a: Option<&Value>, b: Option<&Value>, out: &mut Vec<Change>) {
    let deeper = |seg: Seg| {
        let mut p = path.clone();
        p.push(seg);
        p
    };
    match (a, b) {
        // A colour is one value: its channels don't go over one by one.
        (Some(Value::Object(x)), Some(Value::Object(y))) if !is_color(x) && !is_color(y) => {
            let keys: BTreeSet<&String> = x.keys().chain(y.keys()).collect();
            for k in keys.into_iter().filter(|k| x.get(*k) != y.get(*k)) {
                diff(deeper(Seg::Key(k.clone())), x.get(k), y.get(k), out);
            }
        }
        (Some(Value::Array(x)), Some(Value::Array(y))) if x.len() == y.len() => {
            for (i, (p, q)) in x.iter().zip(y).enumerate().filter(|(_, (p, q))| p != q) {
                diff(deeper(Seg::Index(i)), Some(p), Some(q), out);
            }
        }
        _ => out.push(Change::new(path, b.cloned())),
    }
}

fn is_color(m: &Map<String, Value>) -> bool {
    ["r", "g", "b"].iter().all(|k| m.contains_key(*k)) && m.keys().all(|k| matches!(k.as_str(), "r" | "g" | "b" | "a"))
}

/// Whether a layer of kind `kind` takes field `key`, as `node.set` decides: auto layout, clipping,
/// layout grids and scrolling on frame-like layers, corner radii where corners round.
fn takes(kind: &NodeKind, key: &str) -> bool {
    match key {
        "layout" | "clip" | "grids" | "overflow" | "scroll_position" => kind.is_frame_like(),
        _ => true,
    }
}

/// `twin` with each change written over it that it takes (a field it has, a value it reads back
/// as written); `fills`: its characters' own fills go first, as for a layer-level fill edit.
fn apply(twin: &Node, changes: &[Change], fills: bool) -> Node {
    let mut base = twin.clone();
    if fills {
        lists::take_character_fills(&mut base);
    }
    let Some(mut v) = json(&base) else { return base };
    let runs = v.get("runs").and_then(Value::as_array).map_or(0, Vec::len);
    for c in changes.iter().filter(|c| takes(&twin.kind, c.key())) {
        // An item of a list unlike the edited layer's: the list goes over whole.
        let c = match &c.list {
            Some((len, kind, whole)) => {
                let list = v.get(c.key()).and_then(Value::as_array);
                let item = match c.path.get(1) {
                    Some(Seg::Index(i)) => list.and_then(|l| l.get(*i)),
                    _ => None,
                };
                if list.map(Vec::len) == Some(*len) && item.is_some_and(|it| it.get("type") == kind.as_ref()) {
                    c.clone()
                } else {
                    Change::new(vec![Seg::Key(c.key().to_string())], Some(whole.clone()))
                }
            }
            None => c.clone(),
        };
        let ranges = if c.runs { runs } else { 0 };
        let at_runs = (0..ranges).map(|j| [vec![Seg::Key("runs".into()), Seg::Index(j)], c.path.clone()].concat());
        for path in std::iter::once(c.path.clone()).chain(at_runs) {
            let mut next = v.clone();
            if !set(&mut next, &path, c.value.clone()) {
                continue;
            }
            let Some(back) = serde_json::from_value::<Node>(next).ok().and_then(|n| json(&n)) else { continue };
            if get(&back, &path) == c.value.as_ref() {
                v = back;
            }
        }
    }
    let mut out: Node = serde_json::from_value(v).unwrap_or(base);
    drop_edited_paint_bindings(twin, &mut out);
    out
}

/// A layer as JSON with its settings at their defaults written in full (they are left out of a
/// file), so an edit of one of their fields is that field alone.
fn json(n: &Node) -> Option<Value> {
    let mut v = serde_json::to_value(n).ok()?;
    let m = v.as_object_mut()?;
    let full = [
        ("stroke", serde_json::to_value(&n.stroke)),
        ("constraints", serde_json::to_value(n.constraints)),
        ("child_layout", serde_json::to_value(&n.child_layout)),
        ("styles", serde_json::to_value(&n.styles)),
        ("var_modes", serde_json::to_value(&n.var_modes)),
    ];
    for (k, f) in full {
        m.insert(k.into(), f.ok()?);
    }
    Some(v)
}

/// A fill or stroke of `out` the edit changed from `twin`'s drops the variable bound to what changed,
/// which would write its colour back.
fn drop_edited_paint_bindings(twin: &Node, out: &mut Node) {
    for (fills, old) in [(true, &twin.fills), (false, &twin.strokes)] {
        for (i, p) in old.iter().enumerate() {
            if (if fills { &out.fills } else { &out.strokes }).get(i) != Some(p) {
                lists::rebind_edited_paint(out, fills, i, p);
            }
        }
    }
}

fn get<'a>(v: &'a Value, path: &[Seg]) -> Option<&'a Value> {
    path.iter().try_fold(v, |v, s| match s {
        Seg::Key(k) => v.get(k),
        Seg::Index(i) => v.get(i),
    })
}

/// Write `value` at `path` in `v` (`None`: take the field away), making the objects on the way;
/// false when the path leads nowhere in `v`.
fn set(v: &mut Value, path: &[Seg], value: Option<Value>) -> bool {
    let Some((last, init)) = path.split_last() else { return false };
    let mut cur = v;
    for s in init {
        cur = match (s, cur) {
            (Seg::Key(k), Value::Object(m)) => m.entry(k.clone()).or_insert_with(|| Value::Object(Map::new())),
            (Seg::Index(i), Value::Array(a)) => match a.get_mut(*i) {
                Some(x) => x,
                None => return false,
            },
            _ => return false,
        };
    }
    match (last, cur, value) {
        (Seg::Key(k), Value::Object(m), Some(x)) => {
            m.insert(k.clone(), x);
        }
        (Seg::Key(k), Value::Object(m), None) => {
            m.remove(k);
        }
        (Seg::Index(i), Value::Array(a), Some(x)) if *i < a.len() => a[*i] = x,
        _ => return false,
    }
    true
}

/// The way from `root` down to `id`: each layer's name and its place among the layers of that name
/// beside it (the first is 0), so a name holding `/` or `#` can't stand for another layer.
fn name_path(doc: &Document, root: NodeId, id: NodeId) -> Option<Vec<(String, usize)>> {
    let mut out = Vec::new();
    let mut cur = id;
    while cur != root {
        let n = doc.node(cur)?;
        let parent = doc.node(n.parent?)?;
        let k = parent.children.iter().take_while(|c| **c != cur).filter(|c| doc.node(**c).is_some_and(|s| s.name == n.name)).count();
        out.push((n.name.clone(), k));
        cur = parent.id;
        if out.len() > 10_000 {
            return None;
        }
    }
    out.reverse();
    Some(out)
}

/// The variant layer `id` is inside: its closest ancestor that is a variant of a set, through a
/// main component made inside the variant. `None` for a variant itself and for any layer outside
/// variants.
fn enclosing_variant(doc: &Document, id: NodeId) -> Option<NodeId> {
    doc.ancestors(id)
        .into_iter()
        .find(|a| doc.node(*a).is_some_and(|n| matches!(n.kind, NodeKind::Component { .. })) && variant_set(doc, *a).is_some())
}

/// Whether `id` is a layer inside a variant of a set (not the variant itself).
pub fn in_variant(doc: &Document, id: NodeId) -> bool {
    enclosing_variant(doc, id).is_some()
}

/// The text of an unnamed text layer, `None` for any other layer. Its name is the one its
/// characters give it, so it changes as each variant's text does: such a layer is matched by its
/// style and place instead of its name.
fn unnamed_text(n: &Node) -> Option<&TextData> {
    let t = n.kind.text()?;
    let derived = crate::cmd::props::text_layer_name(&t.characters);
    crate::cmd::props::text_name_is_derived(&n.name, derived.as_ref()).then_some(t)
}

/// Whether two texts show the same text style: the same text style link and every field a text
/// style sets (font, size, line height, letter spacing, decoration, case, position, axes).
fn same_text_style(a: &Node, b: &Node, ta: &TextData, tb: &TextData) -> bool {
    a.styles.text == b.styles.text
        && ta.style.style_id == tb.style.style_id
        && ta.style.shows_text_style(&tb.style)
        && tb.style.shows_text_style(&ta.style)
}

/// Where layer `n` sits in its parent: its x and y there (its origin, whatever its text makes its
/// size).
fn origin(n: &Node) -> Point {
    n.transform * Point::ORIGIN
}

/// The layer of `theirs` that `id` (one of `mine`) pairs with: each layer of one list pairs with
/// at most one of the other, as many pairs as the shorter list has layers, and of those pairings
/// the one that moves the layers least in all (the least sum of squared distances between where
/// they sit). Rows a variant shifts together keep their order, and a layer a variant leaves out
/// leaves the layer nearest its place unpaired rather than taking it.
fn paired(mine: &[&Node], theirs: &[&Node], id: NodeId) -> Option<NodeId> {
    let k = mine.iter().position(|n| n.id == id)?;
    let cost = |i: usize, j: usize| (origin(mine[i]) - origin(theirs[j])).hypot2();
    if mine.len() <= theirs.len() {
        let to = least_moving(mine.len(), theirs.len(), cost)?;
        to.get(k).map(|j| theirs[*j].id)
    } else {
        let to = least_moving(theirs.len(), mine.len(), |j, i| cost(i, j))?;
        to.iter().position(|i| *i == k).map(|j| theirs[j].id)
    }
}

/// The pairing of `rows` rows with as many of `cols` columns (`rows <= cols`) whose summed `cost`
/// is least: the column of each row. The Hungarian method with potentials, `O(rows² · cols)`.
fn least_moving(rows: usize, cols: usize, cost: impl Fn(usize, usize) -> f64) -> Option<Vec<usize>> {
    // 1-based, as the method is written: row and column 0 stand for "none yet".
    let (mut u, mut v) = (vec![0.0; rows + 1], vec![0.0; cols + 1]);
    let (mut row_of, mut way) = (vec![0usize; cols + 1], vec![0usize; cols + 1]);
    for r in 1..=rows {
        row_of[0] = r;
        let mut col = 0;
        let (mut least, mut seen) = (vec![f64::INFINITY; cols + 1], vec![false; cols + 1]);
        loop {
            seen[col] = true;
            let row = row_of[col];
            let (mut delta, mut next) = (f64::INFINITY, 0);
            for c in 1..=cols {
                if seen[c] {
                    continue;
                }
                let reduced = cost(row - 1, c - 1) - u[row] - v[c];
                if reduced < least[c] {
                    (least[c], way[c]) = (reduced, col);
                }
                if least[c] < delta {
                    (delta, next) = (least[c], c);
                }
            }
            // No column left to reach (more rows than columns, or a cost that isn't a number).
            if next == 0 {
                return None;
            }
            for c in 0..=cols {
                if seen[c] {
                    u[row_of[c]] += delta;
                    v[c] -= delta;
                } else {
                    least[c] -= delta;
                }
            }
            col = next;
            if row_of[col] == 0 {
                break;
            }
        }
        while col != 0 {
            let prev = way[col];
            row_of[col] = row_of[prev];
            col = prev;
        }
    }
    let mut to = vec![0; rows];
    for c in 1..=cols {
        if row_of[c] != 0 {
            to[row_of[c] - 1] = c - 1;
        }
    }
    Some(to)
}

/// The layers Select matching layers in all variants pairs with layer `id` inside a variant, in
/// the set's other variants, in the set's order: the layer of the same type at its name path
/// ([`name_path`]); for an unnamed text, the unnamed text of the same style in the parent at the
/// same name path that it pairs with by where they sit ([`paired`]), whatever it reads and however
/// they are stacked; none in a variant that has no such text left for it. None when `id` isn't a
/// layer inside a variant of a set.
pub fn variant_counterparts(doc: &Document, id: NodeId) -> Vec<NodeId> {
    let Some(n) = doc.node(id) else { return Vec::new() };
    let Some(variant) = enclosing_variant(doc, id) else { return Vec::new() };
    let Some(set) = variant_set(doc, variant) else { return Vec::new() };
    let others = doc.node(set).map(|s| s.children.as_slice()).unwrap_or_default();
    let others = others.iter().copied().filter(|o| *o != variant && owning_component(doc, *o) == Some(*o));
    match (unnamed_text(n), n.parent) {
        (Some(text), Some(parent)) => {
            let Some(path) = name_path(doc, variant, parent) else { return Vec::new() };
            // A parent's unnamed texts of this one's style.
            let alike = |p: NodeId| -> Vec<&Node> {
                let kids = doc.node(p).map(|pn| pn.children.as_slice()).unwrap_or_default();
                kids.iter().filter_map(|c| doc.node(*c)).filter(|c| unnamed_text(c).is_some_and(|t| same_text_style(n, c, text, t))).collect()
            };
            let mine = alike(parent);
            others.filter_map(|o| find(doc, o, &path).and_then(|p| paired(&mine, &alike(p), id))).collect()
        }
        _ => {
            let Some(path) = name_path(doc, variant, id) else { return Vec::new() };
            let ty = n.kind.type_name();
            others.filter_map(|o| find(doc, o, &path)).filter(|t| doc.node(*t).is_some_and(|m| m.kind.type_name() == ty)).collect()
        }
    }
}

/// The layer at `path` ([`name_path`]) below `root`.
fn find(doc: &Document, root: NodeId, path: &[(String, usize)]) -> Option<NodeId> {
    path.iter()
        .try_fold(root, |at, (name, k)| doc.node(at)?.children.iter().copied().filter(|c| doc.node(*c).is_some_and(|n| &n.name == name)).nth(*k))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_changed_spans_turn_one_text_into_the_other_and_keep_what_both_have() {
        let cases = [("Big deal", "ABig deal!"), ("Big deal", "deal"), ("", "new"), ("old", ""), ("Label", "Total"), ("a b c", "x b y c z")];
        for (a, b) in cases {
            let (ac, bc): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
            let keep = kept(&ac, &bc, 100).unwrap();
            assert!(keep.iter().all(|&(x, y)| ac[x] == bc[y]), "{a} → {b}: kept chars match");
            let mut out = ac.clone();
            for (a0, a1, b0, b1) in changed_spans(&keep, ac.len(), bc.len()).into_iter().rev() {
                out.splice(a0..a1, bc[b0..b1].iter().copied());
            }
            assert_eq!(out, bc, "{a} → {b}");
        }
        let kept_both_ends = kept(&"Big deal".chars().collect::<Vec<_>>(), &"ABig deal!".chars().collect::<Vec<_>>(), 100).unwrap();
        assert_eq!(kept_both_ends.len(), 8, "typing at both ends keeps every char between");
        assert!(kept(&['a'; 50], &['b'; 50], 10).is_none(), "past the limit there is no answer");
    }

    #[test]
    fn a_name_holding_a_separator_is_not_a_nested_layer() {
        let mut doc = Document::new("t");
        let page = doc.first_page().unwrap();
        let frame = |doc: &mut Document, parent, name| doc.create(parent, figcraft_doc::NodeKind::Frame, name, 0.0, 0.0, 10.0, 10.0).unwrap();
        let (a, b) = (frame(&mut doc, page, "A"), frame(&mut doc, page, "B"));
        let inner = frame(&mut doc, a, "Frame");
        let nested = frame(&mut doc, inner, "Label");
        let flat = frame(&mut doc, b, "Frame/Label");
        let dots = [frame(&mut doc, b, "Dot"), frame(&mut doc, b, "Dot#1"), frame(&mut doc, b, "Dot")];
        assert_eq!(find(&doc, b, &name_path(&doc, a, nested).unwrap()), None, "a Label in a Frame isn't a layer named Frame/Label");
        assert_eq!(find(&doc, b, &name_path(&doc, b, flat).unwrap()), Some(flat));
        assert_eq!(name_path(&doc, b, dots[2]).unwrap(), [("Dot".to_string(), 1)], "the second Dot, whatever Dot#1 is called");
        assert_eq!(find(&doc, b, &[("Dot".into(), 1)]), Some(dots[2]));
    }
}
