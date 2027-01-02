//! A component can't contain its own instances, directly or through other components (#1084):
//! every instance would show itself without end. Each variant is a component of its own here: one
//! holding an instance of another variant of its set is fine unless that one leads back to it.
//! Commands that would close such a loop are refused ([`check_component_cycles`]);
//! files that hold one are broken on opening ([`break_component_cycles`]); and a rebuild never
//! expands an instance inside a copy of itself ([`expansion_layers`]), for loops that arrive some
//! other way (two edits merged in a live session).

use super::patch::rebuild_instances;
use super::{BTreeMap, BTreeSet, Document, NodeId, NodeKind, PROP_BINDING, PropDef, inside_instance, root_instance};

/// The components each main component holds instances of.
type Graph = BTreeMap<NodeId, BTreeSet<NodeId>>;

fn is_component(doc: &Document, id: NodeId) -> bool {
    doc.node(id).is_some_and(|n| matches!(n.kind, NodeKind::Component { .. }))
}

/// The main components `id` is (in).
fn hosts(doc: &Document, id: NodeId) -> BTreeSet<NodeId> {
    std::iter::once(id).chain(doc.ancestors(id)).filter(|a| is_component(doc, *a)).collect()
}

/// The components an instance shows: its main, and those its instance swap properties pick
/// (they swap a layer inside it when it's rebuilt).
fn shown(doc: &Document, kind: &NodeKind) -> Vec<NodeId> {
    let NodeKind::Instance { component, props } = kind else { return Vec::new() };
    let Some(NodeKind::Component { props: defs, .. }) = doc.node(*component).map(|n| &n.kind) else { return Vec::new() };
    let swaps =
        defs.iter().filter(|(_, d)| matches!(d, PropDef::InstanceSwap { .. })).filter_map(|(k, _)| props.get(k).and_then(crate::params::id_of));
    std::iter::once(*component).chain(swaps).filter(|c| is_component(doc, *c)).collect()
}

fn graph(doc: &Document) -> Graph {
    graph_without(doc, &BTreeSet::new())
}

fn graph_without(doc: &Document, excluded: &BTreeSet<NodeId>) -> Graph {
    let mut g = Graph::new();
    for n in doc.nodes().filter(|n| matches!(n.kind, NodeKind::Instance { .. }) && !excluded.contains(&n.id)) {
        let shown = shown(doc, &n.kind);
        for h in hosts(doc, n.id) {
            g.entry(h).or_default().extend(shown.iter().copied());
        }
    }
    g
}

/// A loop in `g`, its first component repeated last (`A, B, A`).
fn find_cycle(g: &Graph) -> Option<Vec<NodeId>> {
    let next = |u: &NodeId| -> Vec<NodeId> { g.get(u).map(|s| s.iter().rev().copied().collect()).unwrap_or_default() };
    let mut done: BTreeSet<NodeId> = BTreeSet::new();
    let mut active = BTreeSet::new();
    for start in g.keys() {
        if done.contains(start) {
            continue;
        }
        // Depth first: the path so far, and the components each step on it has left to visit.
        let mut path = vec![*start];
        active.insert(*start);
        let mut todo = vec![next(start)];
        while let Some(left) = todo.last_mut() {
            match left.pop() {
                Some(u) if active.contains(&u) => {
                    let at = path.iter().position(|p| *p == u)?;
                    let mut cycle = path.split_off(at);
                    cycle.push(u);
                    return Some(cycle);
                }
                Some(u) if done.contains(&u) => {}
                Some(u) => {
                    todo.push(next(&u));
                    active.insert(u);
                    path.push(u);
                }
                None => {
                    todo.pop();
                    if let Some(id) = path.pop() {
                        active.remove(&id);
                        done.insert(id);
                    }
                }
            }
        }
    }
    None
}

/// A loop of components whose mains contain each other's instances, if the document has one.
pub fn component_cycle(doc: &Document) -> Option<Vec<NodeId>> {
    find_cycle(&graph(doc))
}

/// A loop as its names: `Card → Button → Card`.
fn cycle_names(doc: &Document, cycle: &[NodeId]) -> String {
    cycle.iter().map(|u| doc.node(*u).map_or_else(|| u.to_string(), |n| format!("\"{}\"", n.name))).collect::<Vec<_>>().join(" → ")
}

/// Whether an instance of `component` under `parent` would contain itself: `parent` is (in) a
/// main that instance shows, directly or through other components.
pub fn would_contain_itself(doc: &Document, component: NodeId, parent: NodeId) -> bool {
    let hosts = hosts(doc, parent);
    if hosts.is_empty() {
        return false;
    }
    reachable_host(&graph(doc), component, &hosts)
}

fn reachable_host(g: &Graph, component: NodeId, hosts: &BTreeSet<NodeId>) -> bool {
    let mut seen = BTreeSet::new();
    let mut todo = vec![component];
    while let Some(u) = todo.pop() {
        if hosts.contains(&u) {
            return true;
        }
        if seen.insert(u) {
            todo.extend(g.get(&u).into_iter().flatten().copied());
        }
    }
    false
}

/// Test replacements for the same selection against one graph. Only edges contributed by the
/// swapped instances change between candidates. Page instances have no host and contribute none.
pub fn swap_cycle_filter<'a>(doc: &'a Document, ids: &[NodeId]) -> impl FnMut(NodeId) -> bool + use<'a> {
    let nested: Vec<_> = ids.iter().map(|&i| (i, hosts(doc, i))).filter(|(_, hosts)| !hosts.is_empty()).collect();
    let mut base = None;
    move |candidate| {
        let Some(main) = crate::cmd::component::main_of(doc, candidate) else { return false };
        if nested.is_empty() {
            return true;
        }
        let g = base.get_or_insert_with(|| graph_without(doc, &nested.iter().map(|(i, _)| *i).collect()));
        let mut added = Vec::new();
        let allowed = nested.iter().all(|(i, hosts)| {
            let Some(kind) = super::swapped_kind(doc, *i, main) else { return false };
            for dep in shown(doc, &kind) {
                if reachable_host(g, dep, hosts) {
                    return false;
                }
                for &host in hosts {
                    if g.entry(host).or_default().insert(dep) {
                        added.push((host, dep));
                    }
                }
            }
            true
        });
        for (host, dep) in added {
            if let Some(edges) = g.get_mut(&host) {
                edges.remove(&dep);
            }
        }
        allowed
    }
}

/// Tracks dependencies as unresolved frames become instances during one relink operation.
#[derive(Default)]
pub(crate) struct RelinkGraph(Option<Graph>);

impl RelinkGraph {
    pub(crate) fn accept(&mut self, doc: &Document, frame: NodeId, main: NodeId, props: &BTreeMap<String, serde_json::Value>) -> bool {
        let hosts = hosts(doc, frame);
        if hosts.is_empty() {
            return true;
        }
        let mut shown = vec![main];
        if let Some(NodeKind::Component { props: defs, .. }) = doc.node(main).map(|n| &n.kind) {
            shown.extend(
                defs.iter()
                    .filter(|(_, d)| matches!(d, PropDef::InstanceSwap { .. }))
                    .filter_map(|(k, _)| props.get(k).and_then(crate::params::id_of)),
            );
        }
        let g = self.0.get_or_insert_with(|| graph(doc));
        if shown.iter().any(|m| reachable_host(g, *m, &hosts)) {
            return false;
        }
        for host in hosts {
            g.entry(host).or_default().extend(shown.iter().copied());
        }
        true
    }
}

/// Why an instance of `component` can't go where it would contain itself.
pub fn contains_itself_error(doc: &Document, component: NodeId) -> String {
    let name = doc.node(component).map(|n| n.name.clone()).unwrap_or_default();
    format!("an instance of \"{name}\" can't go inside \"{name}\" or a component it contains: a component can't contain itself")
}

/// Find a newly added edge whose ends are in one strongly connected component.
/// An existing loop elsewhere must not mask it. Both searches use explicit stacks.
fn added_loop(before: &Graph, after: &Graph) -> Option<(NodeId, NodeId)> {
    let mut reverse = Graph::new();
    for (&from, targets) in after {
        for &to in targets {
            reverse.entry(to).or_default().insert(from);
        }
    }
    let mut visited = BTreeSet::new();
    let mut order = Vec::new();
    for &start in after.keys() {
        let mut stack = vec![(start, false)];
        while let Some((id, done)) = stack.pop() {
            if done {
                order.push(id);
            } else if visited.insert(id) {
                stack.push((id, true));
                stack.extend(after.get(&id).into_iter().flatten().map(|&to| (to, false)));
            }
        }
    }
    visited.clear();
    while let Some(root) = order.pop() {
        if visited.contains(&root) {
            continue;
        }
        let mut group = BTreeSet::new();
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            if visited.insert(id) {
                group.insert(id);
                stack.extend(reverse.get(&id).into_iter().flatten().copied());
            }
        }
        for &from in &group {
            for &to in after.get(&from).into_iter().flatten() {
                if group.contains(&to) && !before.get(&from).is_some_and(|old| old.contains(&to)) {
                    return Some((from, to));
                }
            }
        }
    }
    None
}

/// The loop `after` has and `before` didn't, if layers `touched` (edited, added or removed) closed
/// one: only layers in main components can.
pub fn new_cycle<'a>(before: &Document, after: &Document, mut touched: impl Iterator<Item = &'a NodeId>) -> Option<String> {
    if !touched.any(|d| !hosts(after, *d).is_empty()) {
        return None;
    }
    let current = graph(after);
    let cycle = find_cycle(&current)?;
    let previous = graph(before);
    if find_cycle(&previous).is_none() {
        return Some(cycle_names(after, &cycle));
    }
    let (from, to) = added_loop(&previous, &current)?;
    Some(cycle_names(after, &[from, to]))
}

/// The document's loop of components containing each other's instances ([`component_cycle`]),
/// as its names.
pub fn cycle_text(doc: &Document) -> Option<String> {
    component_cycle(doc).map(|c| cycle_names(doc, &c))
}

/// Refuse an edit that makes components contain each other's instances (it is rolled back). A
/// document that already held a loop stays editable.
pub fn check_component_cycles(before: &Document, after: &Document) -> Result<(), String> {
    match new_cycle(before, after, after.dirty().iter()) {
        Some(names) => Err(format!("a component can't contain an instance of itself, directly or through other components: {names}")),
        None => Ok(()),
    }
}

/// The instance to detach to cut `from → to` out of a loop: one in a main of `from` showing `to`,
/// preferably one of the main's own (not a layer of another instance, else its outer instance).
fn cut_point(doc: &Document, from: NodeId, to: NodeId) -> Option<NodeId> {
    let found: Vec<NodeId> = doc
        .nodes()
        .filter(|n| matches!(n.kind, NodeKind::Instance { .. }))
        .filter(|n| shown(doc, &n.kind).contains(&to) && hosts(doc, n.id).contains(&from))
        .map(|n| n.id)
        .collect();
    found.iter().copied().find(|i| !inside_instance(doc, *i)).or_else(|| found.first().and_then(|i| root_instance(doc, *i)))
}

/// Detach instance `top` and every instance inside it: its layers stay as they are, linked to no
/// main. Returns how many layers that went through.
fn detach_all(doc: &mut Document, top: NodeId) -> usize {
    let layers = doc.subtree(top);
    let count = layers.len();
    for d in layers {
        let modes = match doc.node(d).map(|n| &n.kind) {
            Some(NodeKind::Instance { component, .. }) => Some(doc.node(*component).map(|m| m.var_modes.clone()).unwrap_or_default()),
            _ => None,
        };
        let Some(n) = doc.node_mut(d) else { continue };
        if let Some(modes) = modes {
            n.kind = NodeKind::Frame;
            super::forget_pasted_main(n);
            n.bound.retain(|k, _| !k.starts_with(PROP_BINDING));
            for (c, m) in modes {
                n.var_modes.entry(c).or_insert(m);
            }
        }
        n.source = None;
        n.overrides.clear();
        n.prop_refs.clear();
    }
    crate::cmd::styles::bake_stale_scales(doc, top);
    count
}

/// Work allowance, in layer reads, for repairing loops one at a time: what each repair reads to
/// build the graph, find a cut and rebuild, and the layers it detaches and rebuilds. Once it is
/// spent, the loops left are broken together ([`break_all_loops`]).
const REPAIR_WORK: usize = 400_000_000;

/// The passes [`break_component_cycles`] may make in a document of `layers` layers.
fn repair_passes(layers: usize) -> usize {
    // Reserve the initial count and the final cycle check. Each repair scans
    // the graph, locates a cut point and rebuilds instances.
    let scans = REPAIR_WORK / layers.max(1);
    layers.min(scans.saturating_sub(2) / 3)
}

/// Charge the current full scans (graph, cut search, rebuild) against `left`, then the actual
/// ancestry and edge visits as the graph is built. `None` when `left` runs out. The layers a repair
/// detaches and rebuilds are charged by the caller, and the next graph is built from the live
/// document, so growth from a rebuild is counted.
fn repair_graph(doc: &Document, left: &mut usize) -> Option<Graph> {
    *left = left.checked_sub(doc.node_count().saturating_mul(3))?;
    let mut g = Graph::new();
    for n in doc.nodes().filter(|n| matches!(n.kind, NodeKind::Instance { .. })) {
        let parents = doc.ancestors(n.id);
        let targets = shown(doc, &n.kind);
        // The cut search can revisit the same ancestors and swap targets.
        let visits = parents.len().saturating_add(targets.len()).saturating_add(1);
        *left = left.checked_sub(visits.saturating_mul(2))?;
        for host in std::iter::once(n.id).chain(parents).filter(|&id| is_component(doc, id)) {
            *left = left.checked_sub(targets.len().saturating_mul(2))?;
            g.entry(host).or_default().extend(targets.iter().copied());
        }
    }
    Some(g)
}

/// The edges of `g` a depth-first walk reaches again while they are on its path: without them `g`
/// has no loop. One walk, each edge once.
fn back_edges(g: &Graph) -> BTreeSet<(NodeId, NodeId)> {
    let next = |u: &NodeId| -> Vec<NodeId> { g.get(u).map(|s| s.iter().copied().collect()).unwrap_or_default() };
    let (mut back, mut active, mut done) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    for start in g.keys() {
        if done.contains(start) {
            continue;
        }
        active.insert(*start);
        let mut stack = vec![(*start, next(start))];
        while let Some((u, left)) = stack.last_mut() {
            let u = *u;
            match left.pop() {
                Some(v) if active.contains(&v) => {
                    back.insert((u, v));
                }
                Some(v) if done.contains(&v) => {}
                Some(v) => {
                    active.insert(v);
                    stack.push((v, next(&v)));
                }
                None => {
                    stack.pop();
                    active.remove(&u);
                    done.insert(u);
                }
            }
        }
    }
    back
}

/// Break every loop left at once, from one graph: each edge that closes a loop loses every instance
/// that makes it (detached, with the instances inside), then the instances of the mains they were
/// in rebuild once. Costs a few passes over the document whatever the number of loops. Returns a
/// note for the step, and one more if a loop is still left.
fn break_all_loops(doc: &mut Document) -> Vec<String> {
    let back = back_edges(&graph(doc));
    if back.is_empty() {
        return Vec::new();
    }
    let (mut cuts, mut mains) = (BTreeSet::new(), BTreeSet::new());
    for n in doc.nodes().filter(|n| matches!(n.kind, NodeKind::Instance { .. })) {
        let shown = shown(doc, &n.kind);
        for host in hosts(doc, n.id) {
            if shown.iter().any(|t| back.contains(&(host, *t))) {
                // As in `cut_point`: a layer of another instance goes with its outer instance.
                cuts.insert(if inside_instance(doc, n.id) { root_instance(doc, n.id).unwrap_or(n.id) } else { n.id });
                mains.insert(host);
            }
        }
    }
    for top in &cuts {
        detach_all(doc, *top);
    }
    rebuild_instances(doc, &mains, None);
    let mut notes = vec![format!("{} instances were detached at once: the file has too many component loops to repair one at a time", cuts.len())];
    if let Some(cycle) = component_cycle(doc) {
        notes.push(format!("component loops remain ({})", cycle_names(doc, &cycle)));
    }
    notes
}

/// Break every loop of components containing each other's instances (a file from elsewhere, or
/// written before they were refused): an instance closing each loop is detached, and the instances
/// of its main rebuild without it. Returns a note for each. A file with so many loops that this
/// would read more than [`REPAIR_WORK`] layers has the loops left broken at once
/// ([`break_all_loops`]), so none remain, whether it is opened or imported.
pub fn break_component_cycles(doc: &mut Document) -> Vec<String> {
    break_within(doc, REPAIR_WORK)
}

/// [`break_component_cycles`] with `allowance` layer reads for the repairs one at a time.
fn break_within(doc: &mut Document, allowance: usize) -> Vec<String> {
    let mut notes = Vec::new();
    let mut left = allowance;
    // Each pass detaches an instance: never more passes than there are layers, nor than the
    // allowance covers at the starting size (the running total below counts the live size).
    for _ in 0..repair_passes(doc.node_count()) {
        // Out of allowance: the loops left are broken together below.
        let Some(graph) = repair_graph(doc, &mut left) else { break };
        let Some(cycle) = find_cycle(&graph) else { return notes };
        drop(graph);
        let (Some(from), Some(to)) = (cycle.iter().rev().nth(1).copied(), cycle.last().copied()) else { return notes };
        let Some(cut) = cut_point(doc, from, to) else { return notes };
        let name = doc.node(cut).map(|n| n.name.clone()).unwrap_or_default();
        let detached = detach_all(doc, cut);
        let rebuilt = rebuild_instances(doc, &BTreeSet::from([from]), None);
        left = left.saturating_sub(detached.saturating_add(rebuilt));
        notes.push(format!("\"{name}\" was detached: components can't contain their own instances ({})", cycle_names(doc, &cycle)));
    }
    notes.extend(break_all_loops(doc));
    notes
}

/// The layers of `component` an instance `inst` of it copies, in pre-order: all of them but those
/// inside a nested instance of a component being expanded already (its own, or a main `inst` is
/// in), which would show itself again. `None` when `inst` itself is in its own main.
pub(super) fn expansion_layers(doc: &Document, inst: NodeId, component: NodeId) -> Option<Vec<NodeId>> {
    let mut stops = hosts(doc, inst);
    if !stops.insert(component) {
        return None;
    }
    let repeats = |kind: &NodeKind| matches!(kind, NodeKind::Instance { component: c, .. } if stops.contains(c));
    let mut out = Vec::new();
    let mut stack: Vec<NodeId> = doc.node(component).map(|n| n.children.iter().rev().copied().collect()).unwrap_or_default();
    while let Some(id) = stack.pop() {
        let Some(n) = doc.node(id) else { continue };
        out.push(id);
        if out.len() > 5_000_000 {
            break;
        }
        if !repeats(&n.kind) {
            stack.extend(n.children.iter().rev());
        }
    }
    Some(out)
}

#[cfg(test)]
mod repair_budget_tests {
    use super::*;

    #[test]
    fn a_preexisting_loop_does_not_hide_another_one() {
        let [a, b, c, d] = [NodeId(1), NodeId(2), NodeId(3), NodeId(4)];
        let before = Graph::from([(a, BTreeSet::from([a])), (b, BTreeSet::from([c]))]);
        let mut after = before.clone();
        after.insert(c, BTreeSet::from([d]));
        assert_eq!(added_loop(&before, &after), None);
        after.insert(d, BTreeSet::from([b]));
        assert!(added_loop(&before, &after).is_some());
        assert_eq!(added_loop(&after, &after), None);
    }

    /// `pairs` separate loops of two components holding an instance of each other, and a component
    /// holding an instance of itself.
    fn many_loops(pairs: usize) -> Document {
        fn hold(doc: &mut Document, inside: NodeId, of: NodeId) {
            doc.create(inside, NodeKind::Instance { component: of, props: Default::default() }, "Held", 0.0, 0.0, 10.0, 10.0).unwrap();
        }
        let mut doc = Document::new("loops");
        let page = doc.pages[0];
        let kind = || NodeKind::Component { description: String::new(), props: Default::default(), prop_order: Vec::new() };
        for i in 0..pairs {
            let a = doc.create(page, kind(), &format!("A{i}"), 0.0, 0.0, 20.0, 20.0).unwrap();
            let b = doc.create(page, kind(), &format!("B{i}"), 0.0, 0.0, 20.0, 20.0).unwrap();
            hold(&mut doc, a, b);
            hold(&mut doc, b, a);
        }
        let solo = doc.create(page, kind(), "Solo", 0.0, 0.0, 20.0, 20.0).unwrap();
        hold(&mut doc, solo, solo);
        doc
    }

    #[test]
    fn the_repair_passes_over_a_huge_file_are_bounded_by_the_work_they_read() {
        for layers in [1usize, 1_000, 100_000, 5_000_000, usize::MAX / 2] {
            let passes = repair_passes(layers);
            assert!(passes <= layers);
            if passes > 0 {
                assert!((passes * 3 + 2).saturating_mul(layers) <= REPAIR_WORK, "{layers} layers");
            }
        }
        assert_eq!(repair_passes(10_000), 10_000, "an ordinary file may break a loop through every layer");
    }

    #[test]
    fn every_loop_is_broken_one_at_a_time_while_the_allowance_lasts() {
        let mut doc = many_loops(12);
        let notes = break_within(&mut doc, REPAIR_WORK);
        assert!(component_cycle(&doc).is_none());
        assert_eq!(notes.len(), 13, "{notes:?}");
        assert!(notes.iter().all(|n| n.contains("was detached")), "{notes:?}");
    }

    #[test]
    fn loops_beyond_the_allowance_are_broken_together_and_none_remain() {
        let mut doc = many_loops(40);
        let layers = doc.node_count();
        // Room for a few repairs: each one is charged its scans of every layer.
        let allowance = layers * 3 * 5;
        let notes = break_within(&mut doc, allowance);
        assert!(component_cycle(&doc).is_none(), "{notes:?}");
        let single = notes.iter().filter(|n| n.contains("was detached")).count();
        assert!((1..=5).contains(&single), "{notes:?}");
        assert_eq!(notes.iter().filter(|n| n.contains("detached at once")).count(), 1, "{notes:?}");
        assert!(!notes.iter().any(|n| n.contains("remain")), "{notes:?}");
    }

    #[test]
    fn breaking_all_loops_at_once_leaves_none_however_many_there_are() {
        let mut doc = many_loops(300);
        let notes = break_all_loops(&mut doc);
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(component_cycle(&doc).is_none());
        // Nothing to do on a document without a loop.
        assert!(break_all_loops(&mut doc).is_empty());
    }

    #[test]
    fn no_allowance_at_all_still_breaks_every_loop() {
        let mut doc = many_loops(5);
        let notes = break_within(&mut doc, 0);
        assert!(component_cycle(&doc).is_none(), "{notes:?}");
        assert_eq!(notes.len(), 1, "{notes:?}");
    }
}
