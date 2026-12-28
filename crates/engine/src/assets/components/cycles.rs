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
/// main.
fn detach_all(doc: &mut Document, top: NodeId) {
    for d in doc.subtree(top) {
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
}

/// Work allowance for layer scans, graph traversal and growth during repairs.
const REPAIR_WORK: usize = 400_000_000;

/// The passes [`break_component_cycles`] may make in a document of `layers` layers.
fn repair_passes(layers: usize) -> usize {
    // Reserve the initial count and the final cycle check. Each repair scans
    // the graph, locates a cut point and rebuilds instances.
    let scans = REPAIR_WORK / layers.max(1);
    layers.min(scans.saturating_sub(2) / 3)
}

/// Reserve the current full scans, then charge the actual ancestry and edge
/// visits as the graph grows. Recompute from the live document after each rebuild.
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

/// Break every loop of components containing each other's instances (a file from elsewhere, or
/// written before they were refused): an instance closing each loop is detached, and the instances
/// of its main rebuild without it. Returns a note for each.
pub fn break_component_cycles(doc: &mut Document) -> Vec<String> {
    let mut notes = Vec::new();
    // Limit passes by the starting size, then charge graph work against the live size.
    // An individual rebuild can still do additional work inside rebuild_instances.
    let passes = repair_passes(doc.node_count());
    let mut left = REPAIR_WORK;
    for pass in 0..=passes {
        let Some(graph) = repair_graph(doc, &mut left) else {
            notes.push(format!("component loop check stopped after {pass} repairs because the file is too complex"));
            break;
        };
        let Some(cycle) = find_cycle(&graph) else { break };
        drop(graph);
        if pass == passes {
            notes.push(format!("component loops remain: only the first {passes} were broken, as the file has too many to repair at once"));
            break;
        }
        let (Some(from), Some(to)) = (cycle.iter().rev().nth(1).copied(), cycle.last().copied()) else { break };
        let Some(cut) = cut_point(doc, from, to) else { break };
        let name = doc.node(cut).map(|n| n.name.clone()).unwrap_or_default();
        detach_all(doc, cut);
        let before = doc.node_count();
        rebuild_instances(doc, &BTreeSet::from([from]), None);
        left = left.saturating_sub(doc.node_count().saturating_sub(before));
        notes.push(format!("\"{name}\" was detached: components can't contain their own instances ({})", cycle_names(doc, &cycle)));
    }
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
}
