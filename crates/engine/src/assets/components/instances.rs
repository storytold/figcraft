use super::cycles::{contains_itself_error, would_contain_itself};
use super::diff::{VALUE_FIELDS, binding_group, bindings_of, own_layers, shown_value};
use super::sync::{insert_linked, sync_instance_depth};
use super::{
    Affine, BTreeMap, ChildLayout, DocError, Document, Node, NodeGuid, NodeId, NodeKind, Sizing, Value, default_instance_name, default_props,
    holds_content, is_slot, slot_edited,
};

/// Create an instance of `component` under `parent` at `(x, y)` (parent space).
pub fn create_instance(doc: &mut Document, component: NodeId, parent: NodeId, x: f64, y: f64) -> Result<NodeId, DocError> {
    create_instance_at(doc, component, parent, x, y, None)
}

/// [`create_instance`] at child `index` of `parent` (None: on top).
pub fn create_instance_at(doc: &mut Document, component: NodeId, parent: NodeId, x: f64, y: f64, index: Option<usize>) -> Result<NodeId, DocError> {
    let comp = doc.get(component)?.clone();
    if !matches!(comp.kind, NodeKind::Component { .. }) {
        return Err(DocError::Invalid(format!("{component} is not a component")));
    }
    if would_contain_itself(doc, component, parent) {
        return Err(DocError::Invalid(contains_itself_error(doc, component)));
    }
    let id = doc.alloc_id();
    let mut root = comp.clone();
    root.id = id;
    // A new instance is a new layer, not the main: it gets a token of its own (see `NodeGuid`).
    root.guid = NodeGuid::fresh();
    root.name = default_instance_name(doc, component);
    root.kind = NodeKind::Instance { component, props: start_props(doc, &comp) };
    root.children.clear();
    root.parent = None;
    root.source = Some(component);
    root.overrides.clear();
    root.transform = Affine::translate((x, y));
    root.prop_refs.clear();
    root.annotations.clear();
    root.code_links.clear();
    // The main's documentation link shows on its instances without being copied.
    root.docs_url = None;
    // The main's dev resources show on its instances without being copied.
    root.dev_resources.clear();
    // Measurements belong to the layer they were placed on.
    root.measurements.clear();
    // The main's interactions play on its instances in prototypes; the instance's own start empty.
    root.interactions.clear();
    // So do the variable modes the main sets (see `Document::inherited_modes`).
    root.var_modes.clear();
    // The instance is not the main the file's pasted layers were matched to.
    root.drop_figma_identity();
    doc.insert(root, parent, index)?;
    sync_instance(doc, id);
    Ok(id)
}

/// The property values a new instance of main `comp` starts with: what the main shows. That is
/// the defaults, except that a text or instance swap property takes what `comp`'s own layer bound
/// to it shows (the first, in layer order): a set's variants share one default, but each can show
/// its own text or icon.
fn start_props(doc: &Document, comp: &Node) -> BTreeMap<String, Value> {
    let mut out = default_props(comp);
    let mut taken = Vec::new();
    for d in own_layers(doc, comp.id) {
        let Some(n) = doc.node(d) else { continue };
        for f in VALUE_FIELDS {
            if let Some(name) = n.prop_refs.get(f)
                && out.contains_key(name)
                && !taken.contains(name)
                && let Some(v) = shown_value(doc, n, f)
            {
                out.insert(name.clone(), v);
                taken.push(name.clone());
            }
        }
    }
    out
}

/// Copy `id` within its own file under `parent` (at `index`), keeping its local transform. A file
/// has one main per component, so a main component's copy is an instance of it; a variant copied
/// into its set stays a new variant, and every other layer is deep-copied.
pub fn copy_in_file(doc: &mut Document, id: NodeId, parent: NodeId, index: Option<usize>) -> Result<NodeId, DocError> {
    let n = doc.get(id)?;
    let in_set = doc.node(parent).is_some_and(|p| matches!(p.kind, NodeKind::ComponentSet { .. }));
    if !matches!(n.kind, NodeKind::Component { .. }) || in_set {
        return doc.duplicate_into(id, parent, index);
    }
    let transform = n.transform;
    let instance = create_instance_at(doc, id, parent, 0.0, 0.0, index)?;
    doc.get_mut(instance)?.transform = transform;
    Ok(instance)
}

/// After a copy within the file (`map`: each copied layer → its copy), each main component or
/// component set copied among the layers becomes an instance of the main it was copied from (a
/// set: of its default variant); a variant copied into a set stays a variant. Copied instances that
/// showed those copies show the originals again. Returns each replaced copy with its instance.
pub fn mains_to_instances(doc: &mut Document, map: &BTreeMap<NodeId, NodeId>) -> Result<Vec<(NodeId, NodeId)>, DocError> {
    let mut replace: Vec<(NodeId, NodeId)> = Vec::new();
    for (&orig, &copy) in map {
        let (Some(o), Some(c)) = (doc.node(orig), doc.node(copy)) else { continue };
        let in_set = c.parent.and_then(|p| doc.node(p)).is_some_and(|p| matches!(p.kind, NodeKind::ComponentSet { .. }));
        let main = match (&o.kind, &c.kind) {
            (NodeKind::Component { .. }, NodeKind::Component { .. }) if !in_set => Some(orig),
            (NodeKind::ComponentSet { .. }, NodeKind::ComponentSet { .. }) => super::default_variant(doc, orig),
            _ => None,
        };
        if let Some(m) = main {
            replace.push((copy, m));
        }
    }
    let copies: Vec<NodeId> = replace.iter().map(|(c, _)| *c).collect();
    replace.retain(|(c, _)| !copies.iter().any(|a| a != c && doc.is_ancestor(*a, *c)));
    let replaced = |d: &Document, i: NodeId| replace.iter().any(|(c, _)| d.is_ancestor(*c, i));
    // Each layer of a copy about to go → its original, so instances of it can show the original.
    let back: BTreeMap<NodeId, NodeId> = map.iter().filter(|(_, c)| replaced(doc, **c)).map(|(o, c)| (*c, *o)).collect();
    let kept: Vec<NodeId> = map.values().copied().filter(|c| !replaced(doc, *c)).collect();
    let mut relinked = Vec::new();
    for copy in kept {
        let Some(n) = doc.node_mut(copy) else { continue };
        if let Some(s) = n.source.and_then(|s| back.get(&s)) {
            n.source = Some(*s);
        }
        if let NodeKind::Instance { component, .. } = &mut n.kind
            && let Some(o) = back.get(component)
        {
            *component = *o;
            relinked.push(copy);
        }
    }
    for i in relinked {
        sync_instance(doc, i);
    }
    let mut out = Vec::new();
    for (copy, main) in replace {
        let n = doc.get(copy)?;
        let (parent, transform) = (n.parent.ok_or(DocError::NoNode(copy))?, n.transform);
        let index = doc.index_in_parent(copy);
        doc.remove(copy)?;
        let instance = create_instance_at(doc, main, parent, 0.0, 0.0, index)?;
        doc.get_mut(instance)?.transform = transform;
        out.push((copy, instance));
    }
    Ok(out)
}

/// Which part of the carried overrides to apply.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Carry {
    /// Paint, text, visibility, … (everything but geometry).
    Values,
    /// Values plus size (instance roots: their size decides how children follow constraints).
    Root,
    /// Size and position (children, after constraints ran).
    Geometry,
}

/// Copy the overridden property groups of `from` onto `to`.
pub(super) fn carry_overrides(from: &Node, to: &mut Node, what: Carry, before: Option<&Document>) {
    if what != Carry::Geometry {
        to.overrides = from.overrides.iter().filter(|g| !g.starts_with(REGION_FILL) && !is_text_value(g)).cloned().collect();
    }
    for g in from.overrides.iter().filter(|g| !is_text_value(g)) {
        let geo = matches!(g.as_str(), "size" | "position");
        match what {
            Carry::Values if geo => continue,
            Carry::Root if g == "position" => continue,
            Carry::Geometry if !geo => continue,
            _ => {}
        }
        if let Some(index) = g.strip_prefix(REGION_FILL) {
            let old_main = from.source.filter(|s| Some(*s) == to.source).and_then(|s| before?.node(s));
            if let Some(i) = copy_region_fill(from, to, index, old_main) {
                to.overrides.insert(format!("{REGION_FILL}{i}"));
            }
        } else {
            copy_group(from, to, g);
        }
    }
}

/// Region indices shift when the main unfills a face. Carry the override to the region
/// with the same boundary, returning its new index, or drop it if that face is gone.
fn copy_region_fill(from: &Node, to: &mut Node, index: &str, old_main: Option<&Node>) -> Option<usize> {
    let (source, target) = region_match(from, to, index, old_main)?;
    take_region_fill(from, to, source, target);
    Some(target)
}

/// Give region `target` of `to` the paints, link and bindings of region `source` of `from`.
pub(super) fn take_region_fill(from: &Node, to: &mut Node, source: usize, target: usize) {
    if let (NodeKind::Vector { network: old }, NodeKind::Vector { network: new }) = (&from.kind, &mut to.kind)
        && let (Some(s), Some(r)) = (old.regions.get(source), new.regions.get_mut(target))
    {
        r.take_fills_of(s);
    }
}

/// The region of `to` showing the face of `from`'s region `index` (`regionFill/<index>`), as
/// (`from`'s index, `to`'s index); None when that face is gone.
pub(super) fn region_match(from: &Node, to: &Node, index: &str, old_main: Option<&Node>) -> Option<(usize, usize)> {
    let (NodeKind::Vector { network: old }, NodeKind::Vector { network: new }) = (&from.kind, &to.kind) else { return None };
    // Compare geometry on the main, independent of the instance layer's position and resizing.
    let (old_geometry, old_transform) = match old_main {
        Some(n) if let NodeKind::Vector { network } = &n.kind => (network, n.transform),
        _ => (old, from.transform),
    };
    let index = index.parse::<usize>().ok()?;
    let source = old.regions.get(index)?;
    // Splitting an edge keeps its index on one half and inserts the appended segment
    // beside it in each loop (on either side, depending on traversal direction).
    // A loop's corners in the parent's coordinates (where a refit after a vertex deletion moves no point).
    let corners = |net: &figcraft_doc::VectorNetwork, t: figcraft_geom::Affine, lp: &[usize]| -> Vec<figcraft_geom::Point> {
        lp.iter().filter_map(|&s| net.cubic(s)).flat_map(|c| [t * c.p0, t * c.p3]).collect()
    };
    let same_face = |r: &figcraft_doc::Region| {
        // Removing edges compacts segment indices. Compare the edges those indices
        // now refer to, since the old loop numbers can even identify a different face.
        if new.segments.len() < old.segments.len() {
            // Segment removal retains surviving loops in order, including an outer loop
            // whose hole disappeared. Match each surviving loop only once.
            let exact_loop = |after: &[usize], before: &[usize]| {
                after.len() == before.len()
                    && after.iter().zip(before).all(|(&a, &b)| {
                        if old.vertices.len() == new.vertices.len() {
                            new.segments.get(a).zip(old.segments.get(b)).is_some_and(|(x, y)| (x.a, x.b) == (y.a, y.b))
                        } else {
                            // Refitting after a vertex deletion can move the vector's local origin.
                            new.cubic(a).zip(old_geometry.cubic(b)).is_some_and(|(x, y)| {
                                let x = to.transform * x;
                                let y = old_transform * y;
                                [x.p0, x.p1, x.p2, x.p3].into_iter().zip([y.p0, y.p1, y.p2, y.p3]).all(|(p, q)| p.distance(q) <= 1e-9)
                            })
                        }
                    })
            };
            let same_loop = |after: &[usize], before: &[usize]| {
                // Delete and Heal joins a loop over a removed corner: it keeps only corners it had.
                let healed = || {
                    // An unchanged loop has priority over a possible healed loop with coincident
                    // corners. Never transfer paint from a removed, separate subpath onto it.
                    if old_geometry.regions.iter().flat_map(|r| &r.loops).any(|lp| exact_loop(after, lp)) {
                        return false;
                    }
                    let had = corners(old_geometry, old_transform, before);
                    corners(new, to.transform, after).iter().all(|p| had.iter().any(|q| p.distance(*q) <= 1e-9))
                };
                exact_loop(after, before) || (after.len() < before.len() && healed())
            };
            let mut previous = source.loops.iter();
            let mut surviving = r.loops.iter();
            return surviving.next().zip(previous.next()).is_some_and(|(a, b)| same_loop(a, b))
                && surviving.all(|after| previous.any(|before| same_loop(after, before)));
        }
        r.loops == source.loops
            || (new.segments.len() > old.segments.len()
                && r.loops.len() == source.loops.len()
                && r.loops.iter().zip(&source.loops).all(|(after, before)| after.iter().filter(|&&seg| seg < old.segments.len()).eq(before)))
    };
    let target = if new.regions.get(index).is_some_and(same_face) { index } else { new.regions.iter().position(same_face)? };
    Some((index, target))
}

/// An instance switched from variant `was` to `new`: its resizing (sizing and min / max per axis)
/// that is still `was`'s follows `new`; what the instance set itself stays in `own`.
pub(super) fn follow_variant_resizing(own: &mut ChildLayout, was: &ChildLayout, new: &ChildLayout) {
    if own.sizing_h == was.sizing_h {
        own.sizing_h = new.sizing_h;
    }
    if own.sizing_v == was.sizing_v {
        own.sizing_v = new.sizing_v;
    }
    for (o, w, n) in [
        (&mut own.min_w, was.min_w, new.min_w),
        (&mut own.max_w, was.max_w, new.max_w),
        (&mut own.min_h, was.min_h, new.min_h),
        (&mut own.max_h, was.max_h, new.max_h),
    ] {
        if *o == w {
            *o = n;
        }
    }
}

/// Copy the values of property group `g` of `from` onto `to`, with the variables bound to them.
pub(crate) fn copy_group(from: &Node, to: &mut Node, g: &str) {
    if from.bound.iter().chain(to.bound.iter()).any(|(k, _)| binding_group(k) == Some(g)) {
        to.bound.retain(|k, _| binding_group(k) != Some(g));
        to.bound.extend(bindings_of(from, g).map(|(k, v)| (k.clone(), v.clone())));
    }
    match g {
        "fills" => {
            to.fills = from.fills.clone();
            to.styles.fill = from.styles.fill.clone();
        }
        // One vector region's paints, link and bindings (`regionFill/<index>`).
        _ if g.starts_with(REGION_FILL) => {
            copy_region_fill(from, to, &g[REGION_FILL.len()..], None);
        }
        "strokes" => {
            to.strokes = from.strokes.clone();
            to.stroke = from.stroke.clone();
            to.styles.stroke = from.styles.stroke.clone();
        }
        "effects" => {
            to.effects = from.effects.clone();
            to.styles.effect = from.styles.effect.clone();
        }
        "opacity" => {
            to.opacity = from.opacity;
            to.blend = from.blend;
        }
        "visible" => to.visible = from.visible,
        "locked" => to.locked = from.locked,
        "name" => {
            to.name = from.name.clone();
            // Whether the name was given by hand goes with it.
            match from.plugin_data.get(figcraft_doc::NAMED_BY_HAND_KEY) {
                Some(v) => to.plugin_data.insert(figcraft_doc::NAMED_BY_HAND_KEY.into(), v.clone()),
                None => to.plugin_data.remove(figcraft_doc::NAMED_BY_HAND_KEY),
            };
        }
        "corners" => to.corners = from.corners,
        "characters" => {
            if let (NodeKind::Text(a), NodeKind::Text(b)) = (&from.kind, &mut to.kind) {
                b.characters = a.characters.clone();
                b.runs = a.runs.clone();
                b.paragraphs = a.paragraphs.clone();
            }
        }
        "textStyle" => {
            if let (NodeKind::Text(a), NodeKind::Text(b)) = (&from.kind, &mut to.kind) {
                b.style = a.style.clone();
                b.runs = a.runs.clone();
                b.auto_resize = a.auto_resize;
                b.align_h = a.align_h;
                b.align_v = a.align_v;
                b.paragraph_spacing = a.paragraph_spacing;
                b.paragraph_indent = a.paragraph_indent;
                b.list = a.list;
                b.paragraphs = a.paragraphs.clone();
                b.list_spacing = a.list_spacing;
                b.hanging_punctuation = a.hanging_punctuation;
                b.hanging_list = a.hanging_list;
                b.max_lines = a.max_lines;
                b.features = a.features.clone();
                b.word_break = a.word_break;
                b.wrap_style = a.wrap_style;
            }
            to.styles.text = from.styles.text.clone();
        }
        _ if let Some(range) = g.strip_prefix("textValues/") => {
            if let (NodeKind::Text(a), NodeKind::Text(b)) = (&from.kind, &mut to.kind) {
                copy_text_range(a, b, range);
            }
        }
        // Documents that stored a layer-wide font override.
        TEXT_VALUES => {
            if let (NodeKind::Text(a), NodeKind::Text(b)) = (&from.kind, &mut to.kind) {
                b.style = a.style.clone();
                b.runs = a.runs.clone();
            }
            to.styles.text = from.styles.text.clone();
        }
        "padding" | "gap" | "alignment" => {
            if let (Some(a), Some(b)) = (&from.layout, &mut to.layout) {
                match g {
                    "padding" => b.padding = a.padding,
                    "gap" => (b.gap, b.cross_gap) = (a.gap, a.cross_gap),
                    _ => (b.main_align, b.cross_align, b.content_align) = (a.main_align, a.cross_align, a.content_align),
                }
            }
        }
        "grids" => {
            to.grids = from.grids.clone();
            to.styles.grid = from.styles.grid.clone();
        }
        "exports" => to.exports = from.exports.clone(),
        "interactions" => to.interactions = from.interactions.clone(),
        "size" => {
            // An axis whose placed size differs from the main's stays Fixed. The rebuild has
            // already given `to` the main's Hug, which would drop that size on the next layout.
            let keep = |placed: f64, main: f64| (placed - main).abs() > 1e-6;
            let (keep_w, keep_h) = (keep(from.width, to.width), keep(from.height, to.height));
            to.width = from.width;
            to.height = from.height;
            if keep_w && from.child_layout.sizing_h == Sizing::Fixed {
                to.child_layout.sizing_h = Sizing::Fixed;
            }
            if keep_h && from.child_layout.sizing_v == Sizing::Fixed {
                to.child_layout.sizing_v = Sizing::Fixed;
            }
            if let (NodeKind::Text(a), NodeKind::Text(b)) = (&from.kind, &mut to.kind) {
                b.auto_resize = a.auto_resize;
            }
        }
        "resizing" => {
            let (a, b) = (&from.child_layout, &mut to.child_layout);
            (b.sizing_h, b.sizing_v, b.min_w, b.max_w, b.min_h, b.max_h) = (a.sizing_h, a.sizing_v, a.min_w, a.max_w, a.min_h, a.max_h);
        }
        "position" => to.transform = from.transform,
        "modes" => to.var_modes = from.var_modes.clone(),
        "component" => {
            if let (NodeKind::Instance { component: a, .. }, NodeKind::Instance { component: b, .. }) = (&from.kind, &mut to.kind) {
                *b = *a;
            }
        }
        "props" => {
            if let (NodeKind::Instance { props: a, .. }, NodeKind::Instance { props: b, .. }) = (&from.kind, &mut to.kind) {
                *b = a.clone();
            }
            carry_prop_bindings(from, to);
        }
        _ => {}
    }
}

/// Layer name paths below `root` ("Frame/Label", with `#n` for same-named siblings). With
/// `src_names` (an instance's layers), layers are named after the main layer they mirror (renames
/// don't break matching), and the content of slots holding the instance's own is left out.
pub(crate) fn path_map(doc: &Document, root: NodeId, src_names: bool) -> BTreeMap<NodeId, String> {
    let mut out = BTreeMap::new();
    let mut stack = vec![(root, String::new())];
    while let Some((id, prefix)) = stack.pop() {
        let Some(n) = doc.node(id) else { continue };
        let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
        for c in &n.children {
            let Some(cn) = doc.node(*c) else { continue };
            // A nested instance linked only to its own component so far (an imported one) mirrors no
            // layer yet: it goes by its own name, like the main's layer it will be matched with.
            let unplaced = matches!(&cn.kind, NodeKind::Instance { component, .. } if cn.source == Some(*component));
            let mirrored = cn.source.filter(|_| src_names && !unplaced).and_then(|s| doc.node(s));
            let name = mirrored.map_or(cn.name.as_str(), |s| s.name.as_str());
            let k = seen.entry(name).or_insert(0);
            let seg = if *k == 0 { name.to_string() } else { format!("{name}#{k}") };
            *k += 1;
            let path = if prefix.is_empty() { seg } else { format!("{prefix}/{seg}") };
            out.insert(*c, path.clone());
            if out.len() > 1_000_000 {
                return out;
            }
            if !(src_names && holds_content(cn)) {
                stack.push((*c, path));
            }
        }
    }
    out
}

/// The binding key prefix of an instance's component property value
/// (`componentProperties/<name>`): a boolean property takes a boolean variable, a text property a
/// string variable.
pub const PROP_BINDING: &str = "componentProperties/";

/// The override group of one vector region's paints (`regionFill/<index>`): a region that kept
/// the paints it showed when its style was deleted, apart from the layer's own `fills`.
pub(crate) const REGION_FILL: &str = "regionFill/";

/// Detached font overrides use `textValues/<start>/<end>/<field>` for characters and
/// `textValues/base/<field>` for the typing style. The bare key is a legacy whole-layer override.
pub(crate) const TEXT_VALUES: &str = "textValues";

pub(super) fn is_text_value(g: &str) -> bool {
    g == TEXT_VALUES || g.starts_with("textValues/")
}

/// Character replacements in one editor operation, in the order applied.
pub(crate) struct TextReplacements {
    pub(super) layer: NodeId,
    spans: Vec<(usize, usize, String)>,
}

impl TextReplacements {
    pub(crate) fn new(layer: NodeId) -> Self {
        Self { layer, spans: Vec::new() }
    }

    pub(crate) fn replace(&mut self, t: &mut figcraft_doc::TextData, start: usize, end: usize, text: &str) {
        self.spans.push((start, end, text.to_owned()));
        t.replace_range(start, end, text);
    }

    /// The edited instance already has the new text; move only its detached override keys.
    pub(crate) fn shift_detached_values(&self, node: &mut Node) {
        let ranges: Vec<_> = node.overrides.iter().filter_map(|key| {
            let (a, rest) = key.strip_prefix("textValues/")?.split_once('/')?;
            let (b, field) = rest.split_once('/')?;
            Some((key.clone(), a.parse::<usize>().ok()?..b.parse::<usize>().ok()?, field.to_owned()))
        }).collect();
        for (key, _, _) in &ranges {
            node.overrides.remove(key);
        }
        for (_, mut range, field) in ranges {
            for (start, end, text) in &self.spans {
                figcraft_doc::shift_text_range(&mut range, *start, *end, text.chars().count(), false);
            }
            if !range.is_empty() {
                node.overrides.insert(format!("{TEXT_VALUES}/{}/{}/{field}", range.start, range.end));
            }
        }
    }
}

/// The snapshot and, for editor changes, the exact replacements behind a sync.
#[derive(Clone, Copy, Default)]
pub(super) struct SyncChange<'a> {
    pub before: Option<&'a Document>,
    pub edits: Option<(&'a TextReplacements, &'a str)>,
}

impl SyncChange<'_> {
    fn replacements(&self, from: &Node, characters: &str) -> Option<&[(usize, usize, String)]> {
        let (edits, result) = self.edits?;
        if characters != result {
            return None;
        }
        let before = self.before?;
        let old = &from.kind.text()?.characters;
        let mut source = from.source;
        for _ in 0..=super::MAX_DEPTH {
            let n = before.node(source?)?;
            if &n.kind.text()?.characters != old {
                break;
            }
            if n.id == edits.layer {
                return Some(&edits.spans);
            }
            if n.overrides.contains("characters") {
                break;
            }
            source = n.source;
        }
        None
    }
}

/// Move detached fields and their values with the inherited characters before replaying them.
pub(super) fn carry_text_values(from: &Node, to: &mut Node, change: SyncChange<'_>) {
    let moved = remap_text_values(from, to, change);
    let source = moved.as_ref().unwrap_or(from);
    to.overrides.retain(|g| !is_text_value(g));
    for g in source.overrides.iter().filter(|g| is_text_value(g)) {
        copy_group(source, to, g);
        to.overrides.insert(g.clone());
    }
}

fn remap_text_values(from: &Node, to: &Node, change: SyncChange<'_>) -> Option<Node> {
    let old = from.kind.text()?;
    let new = to.kind.text()?;
    if old.characters == new.characters || from.overrides.contains("characters") {
        return None;
    }
    let mut ranges = from
        .overrides
        .iter()
        .filter_map(|key| {
            let span = key.strip_prefix("textValues/")?;
            let (a, rest) = span.split_once('/')?;
            let (b, field) = rest.split_once('/')?;
            Some((key, a.parse::<usize>().ok()?..b.parse::<usize>().ok()?, field))
        })
        .collect::<Vec<_>>();
    if ranges.is_empty() {
        return None;
    }
    let mut moved = from.clone();
    let t = moved.kind.text_mut()?;
    let mut shift = |start, end, inserted| {
        for (_, range, _) in &mut ranges {
            figcraft_doc::shift_text_range(range, start, end, inserted, false);
        }
    };
    if let Some(spans) = change.replacements(from, &new.characters) {
        for (start, end, text) in spans {
            t.replace_range(*start, *end, text);
            shift(*start, *end, text.chars().count());
        }
    } else {
        // A property, swap or non-editor command can supply different text.
        super::multi_edit::splice(t, &new.characters, shift);
    }
    for (key, _, _) in &ranges {
        moved.overrides.remove(*key);
    }
    for (_, range, field) in ranges {
        if !range.is_empty() {
            moved.overrides.insert(format!("{TEXT_VALUES}/{}/{}/{field}", range.start, range.end));
        }
    }
    Some(moved)
}

fn copy_text_range(from: &figcraft_doc::TextData, to: &mut figcraft_doc::TextData, range: &str) {
    let Some((span, field)) = range.rsplit_once('/') else { return };
    if span == "base" {
        let mut base = to.style.clone();
        copy_text_field(&from.style, &mut base, field);
        if base != to.style {
            // Changing the typing style must leave all inherited character values intact.
            to.runs = to
                .spans()
                .into_iter()
                .filter(|(a, b, s)| a < b && **s != base)
                .map(|(start, end, style)| figcraft_doc::StyleRun { start, end, style: style.clone() })
                .collect();
            to.style = base;
        }
        return;
    }
    let Some((a, b)) = span.split_once('/') else { return };
    let (Ok(start), Ok(end)) = (a.parse::<usize>(), b.parse::<usize>()) else { return };
    for (a, b, value) in from.spans() {
        let (a, b) = (start.max(a), end.min(b));
        if a < b {
            to.restyle_runs(a, b, |s| copy_text_field(value, s, field));
        }
    }
}

fn copy_text_field(value: &figcraft_doc::TextStyle, s: &mut figcraft_doc::TextStyle, field: &str) {
    match field {
        "fontFamily" => s.font_family.clone_from(&value.font_family),
        "fontStyle" => s.font_style.clone_from(&value.font_style),
        "fontSize" => s.font_size = value.font_size,
        "lineHeight" => s.line_height = value.line_height,
        "letterSpacing" => s.letter_spacing = value.letter_spacing,
        "decoration" => s.decoration = value.decoration,
        "decorationLook" => s.decoration_look.clone_from(&value.decoration_look),
        "case" => s.case = value.case,
        "variations" => s.variations.clone_from(&value.variations),
        "textPosition" => s.position = value.position,
        _ => {}
    }
}

/// Give `to` the component property bindings of instance `from` (they go with its property
/// values, which an instance keeps across rebuilds).
pub(super) fn carry_prop_bindings(from: &Node, to: &mut Node) {
    to.bound.retain(|k, _| !k.starts_with(PROP_BINDING));
    to.bound.extend(from.bound.iter().filter(|(k, _)| k.starts_with(PROP_BINDING)).map(|(k, v)| (k.clone(), v.clone())));
}

/// The override group a property-bound field belongs to.
pub(super) fn field_group(field: &str) -> &'static str {
    match field {
        "visible" => "visible",
        "characters" => "characters",
        "mainComponent" => "component",
        _ => "",
    }
}

/// Apply one component-property value to a layer.
pub(super) fn apply_prop(doc: &Document, n: &mut Node, field: &str, val: &Value) {
    match field {
        "visible" => {
            if let Some(b) = val.as_bool() {
                n.visible = b;
            }
        }
        "characters" => {
            if let (NodeKind::Text(t), Some(sv)) = (&mut n.kind, val.as_str().map(crate::cmd::props::normalize_line_endings))
                && t.characters != sv
            {
                let len = t.char_count();
                t.replace_range(0, len, &sv);
            }
        }
        "mainComponent" => {
            if let (NodeKind::Instance { component: c, .. }, Some(v)) = (&mut n.kind, crate::params::id_of(val))
                && doc.node(v).is_some_and(|m| matches!(m.kind, NodeKind::Component { .. }))
            {
                *c = v;
            }
        }
        _ => {}
    }
}

/// Rebuild instance `inst` from its main component, keeping ids, overrides and the content of its
/// slots. An instance whose main component was deleted keeps its layers as they are.
pub fn sync_instance(doc: &mut Document, inst: NodeId) {
    sync_instance_from(doc, inst, SyncChange::default());
}

/// [`sync_instance`], with `before` the document before this edit so a nested instance that still
/// has its main's previous size follows the main instead of keeping that size.
pub(super) fn sync_instance_from(doc: &mut Document, inst: NodeId, change: SyncChange<'_>) {
    // Layers the rebuild leaves as they were keep their shared snapshot (and aren't edits).
    let old: Vec<(std::sync::Arc<Node>, bool)> =
        doc.subtree(inst).into_iter().filter_map(|i| doc.node_arc(i).map(|a| (a.clone(), doc.dirty().contains(&i)))).collect();
    // A scaled instance carries its scale in its layers as overrides, which the main's layers
    // don't have: a layer the main gained, or every layer of another main (a variant, a swap),
    // would show at the main's scale in the scaled box, and a layer the main resized would keep
    // its old size. It is rebuilt at its main's scale, slot content included, with the overrides
    // only the scale made dropped, then scaled again about its top-left corner, as the Scale tool
    // scales it.
    let main = |d: &Document| match d.node(inst).map(|n| &n.kind) {
        Some(NodeKind::Instance { component, .. }) => Some(*component),
        _ => None,
    };
    let was = change.before.filter(|b| b.contains(inst));
    let stored = doc.node(inst).map_or(1.0, |n| n.scale_factor);
    let factor = {
        let shown = was.unwrap_or(doc);
        main(shown).map_or(1.0, |m| drawn_scale(shown, inst, m))
    };
    let rescale = (factor - 1.0).abs() > 1e-9;
    // `scale_node` caps glass frost and keeps shader periods in their range, so the way back would
    // lose a value the way down took past its limit.
    let capped = if rescale { capped_frost(doc, inst, 1.0 / factor) } else { Vec::new() };
    if rescale {
        let snapshot = was.is_none().then(|| doc.clone());
        if let Err(e) = crate::cmd::arrange::scale_node(doc, inst, 1.0 / factor) {
            log::debug!("instance {inst:?}: couldn't scale it down before the rebuild: {e}");
        }
        if let Some(shown) = was.or(snapshot.as_ref()) {
            drop_scale_overrides(doc, inst, shown);
        }
    }
    let kept = slot_content(doc, inst);
    sync_instance_depth(doc, inst, 0, BTreeMap::new(), change);
    // Rebuilt layers inherited cached values from the main. Resolve text bindings and surviving bound styles
    // in their new context before comparing the rebuilt layers to the instance snapshot.
    if !doc.variables.variables.is_empty() || doc.styles.iter().any(|s| !s.bound.is_empty()) {
        let rebuilt: super::BTreeSet<_> = doc.subtree(inst).into_iter().collect();
        let labels: Vec<_> = rebuilt.iter().filter_map(|id| doc.node_arc(*id)).filter(|n| n.kind.text().is_some()).cloned().collect();
        let bound = labels.iter().filter(|n| !n.bound.is_empty()).map(|n| n.id).collect();
        crate::cmd::styles::apply_bindings_to(doc, Some(&bound));
        // Inherited runs came from the main's mode. Overridden runs already show the
        // instance's values. Neither necessarily started at the style's stored default.
        let resolved_text: Vec<_> = labels
            .iter()
            .filter_map(|label| {
                let n = doc.node(label.id)?;
                let text = n.kind.text()?;
                if !doc.styles.iter().any(|s| !s.bound.is_empty() && text.links_text_style(&s.id)) {
                    return None;
                }
                let own = n.overrides.iter().any(|g| matches!(g.as_str(), "textStyle" | TEXT_VALUES));
                let kind = match n.source.filter(|_| !own) {
                    Some(source) => super::patch::shown_in(doc, n, source, n.id).kind.clone(),
                    None => n.kind.clone(),
                };
                Some((n.id, kind))
            })
            .collect();
        crate::style_vars::refresh(doc, None, Some(&rebuilt));
        for (id, kind) in resolved_text {
            if doc.node(id).is_some_and(|n| n.kind != kind)
                && let Some(n) = doc.node_mut(id)
            {
                n.kind = kind;
            }
        }
        let remeasure = labels
            .into_iter()
            .filter(|n| doc.node_arc(n.id).is_some_and(|new| !std::sync::Arc::ptr_eq(new, n) && new.kind != n.kind))
            .map(|n| n.id)
            .collect();
        super::sync::remeasure_text(doc, remeasure);
    }
    restore_slot_content(doc, kept);
    if rescale {
        if let Err(e) = crate::cmd::arrange::scale_node(doc, inst, factor) {
            log::debug!("instance {inst:?}: couldn't scale it back after the rebuild: {e}");
        }
        if let Some(n) = doc.node_mut(inst) {
            n.scale_factor = stored;
        }
        // A frost or period the rebuild kept (slot content put back, an override kept) comes back
        // capped, scaled again: it takes its own value back. Effects taken from the other main stay.
        for (i, e, value, owned) in capped {
            let Some(n) = doc.node_mut(i).filter(|n| owned || n.overrides.contains("effects")) else { continue };
            match n.effects.get_mut(e).map(|fx| &mut fx.kind) {
                Some(figcraft_doc::EffectKind::Glass(g)) => g.frost = value,
                Some(figcraft_doc::EffectKind::Shader(s)) => s.scale = value,
                _ => {}
            }
        }
    }
    for (a, was_dirty) in old {
        doc.keep_if_unchanged(a, was_dirty);
    }
}

/// Drop the overrides of instance `inst`'s layers, back at their main's scale, that only the
/// scale made: sizes, places, stroke weights and corner radii equal to their main layer's in
/// `shown` (the document the instance was scaled in).
fn drop_scale_overrides(doc: &mut Document, inst: NodeId, shown: &Document) {
    let near = |a: f64, b: f64| (a - b).abs() <= 1e-6 * b.abs().max(1.0);
    let all_near = |a: &[f64], b: &[f64]| a.len() == b.len() && a.iter().zip(b).all(|(x, y)| near(*x, *y));
    for id in doc.subtree(inst).into_iter().skip(1) {
        let Some(l) = doc.node(id) else { continue };
        let Some(src) = l.source.and_then(|s| shown.node(s)) else { continue };
        let mut drop = Vec::new();
        if near(l.width, src.width) && near(l.height, src.height) {
            drop.push("size");
        }
        if all_near(&l.transform.as_coeffs(), &src.transform.as_coeffs()) {
            drop.push("position");
        }
        let sides = match (&l.stroke.sides, &src.stroke.sides) {
            (Some(a), Some(b)) => all_near(a, b),
            (None, None) => true,
            _ => false,
        };
        let mut stroke = l.stroke.clone();
        stroke.weight = src.stroke.weight;
        stroke.sides = src.stroke.sides;
        stroke.dashes = src.stroke.dashes.clone();
        if l.strokes == src.strokes
            && stroke == src.stroke
            && near(l.stroke.weight, src.stroke.weight)
            && sides
            && all_near(&l.stroke.dashes, &src.stroke.dashes)
        {
            drop.push("strokes");
        }
        let mut corners = l.corners;
        corners.radii = src.corners.radii;
        if corners == src.corners && all_near(&l.corners.radii, &src.corners.radii) {
            drop.push("corners");
        }
        if let Some(n) = doc.node_mut(id) {
            for g in drop {
                n.overrides.remove(g);
            }
        }
    }
}

/// The glass frosts and shader periods of `inst`'s own (its slot content, or overridden) that
/// scaling by `k` would cap: each layer, effect index, value and whether the layer is slot content.
fn capped_frost(doc: &Document, inst: NodeId, k: f64) -> Vec<(NodeId, usize, f64, bool)> {
    let content: std::collections::BTreeSet<NodeId> = slot_content(doc, inst).into_iter().flat_map(|(_, nodes)| nodes).map(|n| n.id).collect();
    let mut out = Vec::new();
    for i in doc.subtree(inst) {
        let owned = content.contains(&i);
        let Some(n) = doc.node(i).filter(|n| owned || n.overrides.contains("effects")) else { continue };
        for (e, fx) in n.effects.iter().enumerate() {
            match &fx.kind {
                figcraft_doc::EffectKind::Glass(g) if g.sanitized().frost * k > figcraft_doc::Glass::MAX_FROST * (1.0 + 1e-9) => {
                    out.push((i, e, g.frost, owned));
                }
                figcraft_doc::EffectKind::Shader(s) => {
                    let (lo, hi) = figcraft_doc::Shader::SCALE_RANGE;
                    let v = s.sanitized().scale * k;
                    if v < lo * (1.0 - 1e-9) || v > hi * (1.0 + 1e-9) {
                        out.push((i, e, s.scale, owned));
                    }
                }
                _ => {}
            }
        }
    }
    out
}

/// The scale instance `inst` shows main `main` at: its scale factor, or, for a scaled instance
/// whose factor stayed 1 (scaled in a file from Figma, or before instances kept one), the one
/// factor its box and every layer of it share against the main's layers.
pub(super) fn drawn_scale(doc: &Document, inst: NodeId, main: NodeId) -> f64 {
    let Some(n) = doc.node(inst) else { return 1.0 };
    if (n.scale_factor - 1.0).abs() > 1e-9 {
        return n.scale_factor;
    }
    let Some(m) = doc.node(main) else { return 1.0 };
    if m.width <= 1e-9 || m.height <= 1e-9 {
        return 1.0;
    }
    let k = n.width / m.width;
    let same = |a: f64, b: f64| (a - b).abs() <= 1e-3 * b.abs().max(1.0);
    if (k - 1.0).abs() <= 1e-6 || !same(n.height, k * m.height) {
        return 1.0;
    }
    let layers: Vec<(&Node, &Node)> =
        doc.subtree(inst).into_iter().skip(1).filter_map(|i| doc.node(i)).filter_map(|l| Some((l, doc.node(l.source?)?))).collect();
    let scaled = !layers.is_empty() && layers.iter().all(|(l, s)| same(l.width, k * s.width) && same(l.height, k * s.height));
    if scaled { k } else { 1.0 }
}

/// The slots in instance `inst` (nested instances included) holding the instance's own content:
/// each with its content (the subtrees of its children, pre-order).
fn slot_content(doc: &Document, inst: NodeId) -> Vec<(NodeId, Vec<Node>)> {
    let mut out = Vec::new();
    let mut stack: Vec<NodeId> = doc.node(inst).map(|n| n.children.clone()).unwrap_or_default();
    while let Some(c) = stack.pop() {
        let Some(n) = doc.node(c) else { continue };
        if holds_content(n) {
            let nodes = n.children.iter().flat_map(|k| doc.subtree(*k)).filter_map(|d| doc.node(d).cloned()).collect();
            out.push((c, nodes));
        } else {
            stack.extend(n.children.iter().copied());
        }
    }
    out
}

/// Put slot content back after a rebuild, into the slots that still hold the instance's own
/// content (a slot the main no longer has, or no longer marks as a slot, loses it). Constraints
/// and geometry overrides ran before, so the content keeps its place.
fn restore_slot_content(doc: &mut Document, kept: Vec<(NodeId, Vec<Node>)>) {
    for (slot, nodes) in kept {
        let keep = slot_edited(doc, slot) && is_slot(doc, slot) && nodes.iter().all(|n| !doc.contains(n.id));
        if !keep {
            continue;
        }
        let ids: Vec<NodeId> = nodes.iter().map(|n| n.id).collect();
        for n in nodes {
            // Pre-order: every parent is back before its children.
            let id = n.id;
            if let Err(e) = insert_linked(doc, n) {
                log::debug!("slot content {id:?} couldn't come back: {e}");
            }
        }
        // Never leave links to a layer that couldn't come back.
        for id in ids.into_iter().chain([slot]) {
            let dangling = doc.node(id).is_some_and(|n| n.children.iter().any(|c| !doc.contains(*c)));
            if dangling {
                let live: Vec<NodeId> = doc.node(id).map(|n| n.children.iter().copied().filter(|c| doc.contains(*c)).collect()).unwrap_or_default();
                if let Some(n) = doc.node_mut(id) {
                    n.children = live;
                }
            }
        }
    }
}
