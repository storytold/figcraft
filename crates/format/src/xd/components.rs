//! XD components → REST components, component sets and instances.
//!
//! A component's definition is a layer listed under `resources.meta.ux.symbols` in
//! `resources/graphics/graphicContent.agc`, named by `meta.ux.symbolId` (or its `id`), its layers
//! in `group.children`. Its states are under `meta.ux.states`, each with an `id`, a `name` and its
//! own `group.children`; the first is the default state. A placed component is a `syncRef` layer
//! (or, in older files, a `group` with `meta.ux.symbolId`) naming its definition by
//! `syncSourceGuid` or `meta.ux.symbolId`, the state it shows by `meta.ux.stateId`, and holding its
//! layers as they show, overrides applied. The one marked `meta.ux.isMaster` is the main component
//! on the canvas.
//!
//! A definition becomes a component; one with two or more states a component set whose variants
//! are its states (`State=<name>`). It goes where its main sits on the canvas, holding the main's
//! own layers (for the state it shows), else on a page of its own. Every other use becomes an
//! instance of the variant for its state, keeping its own layers, so what it overrides stays (a
//! use without layers shows its main's); the editor then links its layers to the main's by name. A
//! use whose definition or state isn't in the file, whose layers don't all have a namesake of the
//! same kind in its main's (a clip shape or a path of the same outline, a nested use that is an
//! instance where its main's is), or nested more than [`MAX_NESTING`] components deep, is a plain
//! group, with a note. A definition with one state shows that state's layers when it has none of
//! its own. A clip path on a main or a use clips it as it clips a group (a use without layers
//! keeps its own clip path over its main's). Layers copied for uses without layers, for states
//! reusing their definition's and for the clip shapes each state repeats stop at [`MAX_COPIED`].

use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};

use figcraft_doc::geom::{Affine, Point, Rect};
use serde_json::{Map, Value, json};

use super::{Cx, clip, list, num, placed, str_of};

/// Most definitions read from one file, and most states read from one definition.
const MAX_DEFS: usize = 10_000;
const MAX_STATES: usize = 256;
/// Space between a component set's variants, and between the mains on the components page.
const GAP: f64 = 20.0;
/// Deepest layer nesting searched for mains on the canvas.
const MAX_DEPTH: usize = 128;
/// Most components nested inside each other; deeper uses are groups.
const MAX_NESTING: usize = 32;
/// Most bytes (by [`Cx::copy_cost`]) copied layers may add, and what one counts for by itself.
pub(super) const MAX_COPIED: usize = 256 << 20;
const LAYER_COST: usize = 1024;
/// About the most one styled range or effect entry makes once mapped.
const ENTRY_COST: usize = 256;

/// The file's component definitions and what their mapping has handed out so far.
#[derive(Default)]
pub(super) struct Components<'a> {
    defs: BTreeMap<String, &'a Value>,
    /// The main on the canvas of each definition that has one (showing a state it has).
    canvas: BTreeMap<String, &'a Value>,
    /// REST ids of each definition's main (`""`) or variant (a state id), given out on first use.
    ids: BTreeMap<(String, String), String>,
    /// Definitions whose main was built, and those being built (a use inside its own definition).
    built: BTreeSet<String>,
    chain: Vec<String>,
    /// The layer name paths of each definition's main (by state), worked out once.
    paths: BTreeMap<(String, Option<usize>), BTreeSet<String>>,
}

impl<'a> Components<'a> {
    /// The definitions of `resources`, then mains on the canvas (`layers`) that have none there.
    pub(super) fn read(resources: &'a Value, layers: &[&'a Value]) -> Self {
        let mut c = Components::default();
        let ux = resources.get("resources").and_then(|r| r.get("meta")).and_then(|m| m.get("ux"));
        for d in ux.map_or(&[][..], |u| list(u, "symbols")) {
            if let Some(id) = symbol_id(d) {
                c.add(id, d);
            }
        }
        let mut stack: Vec<(&Value, usize)> = layers.iter().map(|l| (*l, 0)).collect();
        while let Some((l, depth)) = stack.pop() {
            if is_master(l)
                && let Some(id) = use_of(l)
            {
                c.add(id, l);
                if let Some(&def) = c.defs.get(id)
                    && requested_state(def, l).is_some()
                {
                    c.canvas.entry(id.to_string()).or_insert(l);
                }
            }
            if depth < MAX_DEPTH {
                for k in ["group", "artboard", "syncRef"] {
                    stack.extend(l.get(k).map_or(&[][..], |g| list(g, "children")).iter().map(|c| (c, depth + 1)));
                }
                stack.extend(list(l, "children").iter().map(|c| (c, depth + 1)));
            }
        }
        c
    }

    fn add(&mut self, id: &str, def: &'a Value) {
        // A definition may keep all its artwork in its states.
        if self.defs.len() < MAX_DEFS && (!content(def).is_empty() || listed_states(def).iter().any(|s| !content(s).is_empty())) {
            self.defs.entry(id.to_string()).or_insert(def);
        }
    }

    /// What definition `sid` (`def`) shows in `state` (an index into [`states`], `None` without
    /// states): the main on the canvas's own layers when it shows that state, else the state's,
    /// else the definition's (else, without states, its one listed state's). Mains and uses
    /// without layers of their own both show this, so a use differs from its main only where the
    /// file says it does.
    fn layers_for(&self, sid: &str, def: &'a Value, state: Option<usize>) -> &'a [Value] {
        if let Some(&c) = self.canvas.get(sid)
            && requested_state(def, c) == Some(state)
            && !content(c).is_empty()
        {
            return content(c);
        }
        match state.and_then(|i| states(def).get(i)) {
            Some(s) => non_empty(content(s), content(def)),
            None => non_empty(content(def), listed_states(def).first().map_or(&[][..], content)),
        }
    }

    /// The layer whose clip path clips definition `sid`'s main: the main on the canvas, else the
    /// definition.
    fn holder(&self, sid: &str, def: &'a Value) -> &'a Value {
        self.canvas.get(sid).copied().unwrap_or(def)
    }

    /// The definitions no main was built for yet, in the file's order of ids.
    pub(super) fn unbuilt(&self) -> Vec<String> {
        self.defs.keys().filter(|k| !self.built.contains(*k)).cloned().collect()
    }
}

/// The states a definition lists, at most [`MAX_STATES`] of them.
fn listed_states(def: &Value) -> &[Value] {
    let s = ux(def).map_or(&[][..], |u| list(u, "states"));
    &s[..s.len().min(MAX_STATES)]
}

/// A definition's states, as variants: none when it lists fewer than two.
fn states(def: &Value) -> &[Value] {
    let s = listed_states(def);
    if s.len() < 2 { &[] } else { s }
}

fn state_id(s: &Value) -> Option<&str> {
    str_of(s, "id").filter(|i| !i.is_empty())
}

/// The state use `j` of `def` shows: `Some(None)` for a component without states, `Some(Some(i))`
/// for state `i` of [`states`] (the first when it names none), and `None` when it names a state
/// the component doesn't have. A component without states knows only the one state it lists, or
/// its own `stateId`.
fn requested_state(def: &Value, j: &Value) -> Option<Option<usize>> {
    let states = states(def);
    let Some(w) = ux(j).and_then(|u| str_of(u, "stateId")).filter(|w| !w.is_empty()) else {
        return Some((!states.is_empty()).then_some(0));
    };
    if let Some(i) = states.iter().position(|s| state_id(s) == Some(w)) {
        return Some(Some(i));
    }
    let own = ux(def).and_then(|u| str_of(u, "stateId")) == Some(w);
    (states.is_empty() && (own || listed_states(def).iter().any(|s| state_id(s) == Some(w)))).then_some(None)
}

/// The layers a definition or state holds.
fn content(v: &Value) -> &[Value] {
    v.get("group").map_or(&[][..], |g| list(g, "children"))
}

fn ux(v: &Value) -> Option<&Value> {
    v.get("meta").and_then(|m| m.get("ux"))
}

fn symbol_id(v: &Value) -> Option<&str> {
    ux(v).and_then(|u| str_of(u, "symbolId")).or_else(|| str_of(v, "id")).filter(|i| !i.is_empty())
}

/// The definition a layer is a use of, if it is one.
pub(super) fn use_of(l: &Value) -> Option<&str> {
    let from_ux = ux(l).and_then(|u| str_of(u, "symbolId")).filter(|i| !i.is_empty());
    match str_of(l, "type")? {
        "syncRef" => str_of(l, "syncSourceGuid").filter(|i| !i.is_empty()).or(from_ux),
        "group" => from_ux,
        _ => None,
    }
}

fn is_master(l: &Value) -> bool {
    let flag = |v: Option<&Value>| v.and_then(|v| v.get("isMaster")).and_then(Value::as_bool) == Some(true);
    flag(Some(l)) || flag(ux(l))
}

/// A variant name for a state: `,` and `=` would split it into other properties. It stays unique
/// within the 200 characters a layer name keeps, prefix and any repeat's number included.
fn variant_name(name: Option<&str>, i: usize, taken: &mut BTreeSet<String>) -> String {
    const PREFIX: &str = "State=";
    let clean: String = clip(name.unwrap_or("")).chars().map(|c| if matches!(c, ',' | '=') { ' ' } else { c }).collect();
    let clean = clean.trim();
    let base = if clean.is_empty() { format!("State {}", i + 1) } else { clean.to_string() };
    let fit = |suffix: &str| format!("{}{suffix}", base.chars().take(200 - PREFIX.len() - suffix.len()).collect::<String>());
    let (mut v, mut k) = (fit(""), i + 1);
    while !taken.insert(v.clone()) {
        v = fit(&format!(" {k}"));
        k += 1;
    }
    format!("{PREFIX}{v}")
}

impl<'a> Cx<'a> {
    /// The REST id of definition `sid`'s main (`state` `""`) or of its variant for `state`.
    fn main_id(&mut self, sid: &str, state: &str) -> String {
        let key = (sid.to_string(), state.to_string());
        if let Some(id) = self.components.ids.get(&key) {
            return id.clone();
        }
        let id = self.id();
        self.components.ids.insert(key, id.clone());
        id
    }

    /// A placed component (`j`, a use of `sid`) at `m`: the main when it is the main and none was
    /// built yet, else an instance; a plain group when its definition isn't in the file.
    pub(super) fn component_use(&mut self, j: &Value, sid: &str, m: Affine) -> Option<Map<String, Value>> {
        // Uses can expand definitions kept elsewhere, so the JSON reader's depth limit doesn't
        // bound this nesting: past the limit, a use keeps only its own layers, as a group.
        if self.components.chain.len() >= MAX_NESTING {
            self.warn("components nested too deep were imported as groups");
            return self.group(j, m);
        }
        let Some(&def) = self.components.defs.get(sid) else {
            self.warn("components whose definition isn't in the file were imported as groups");
            return self.group(j, m);
        };
        // A use (the main on the canvas too) naming a state the component doesn't have would link
        // its layers to another state: it stays as it is, a group.
        let Some(state) = requested_state(def, j) else {
            self.warn("component uses showing a state the component doesn't have were imported as groups");
            return self.group(j, m);
        };
        let is_main = self.components.canvas.get(sid).is_some_and(|c| std::ptr::eq(*c, j));
        if is_main && !self.components.built.contains(sid) {
            return self.main(sid, def, m);
        }
        let own = content(j);
        let bare = own.is_empty();
        let (theirs, main_holder) = (self.components.layers_for(sid, def, state), self.components.holder(sid, def));
        if bare && self.components.chain.iter().any(|c| c == sid) {
            self.warn("components that contain themselves were left out where they repeat");
            return None;
        }
        // A use without layers shows its main's (copied, against the budget `node` charges),
        // clipped by its own clip path when it has one.
        let layers = if bare { theirs } else { own };
        let holder = if bare && self.clip_shapes(j).is_none() { main_holder } else { j };
        // The editor links an instance's layers to its main's by name path: one with no match there
        // (or a layer of another kind) would lose what it shows the first time the main changes.
        // (Inside the use, as its nested uses are mapped.)
        if !std::ptr::eq(holder, main_holder) && !self.expanding(sid, false, |cx| cx.linkable(sid, state, holder, layers, main_holder, theirs)) {
            self.warn("component uses whose layers don't match their component's were imported as groups");
            return self.expanding(sid, bare, |cx| cx.group_of(j, layers, m));
        }
        let main = match state.and_then(|i| states(def).get(i)).and_then(state_id) {
            Some(s) => self.main_id(sid, s),
            None => self.main_id(sid, ""),
        };
        let mut o = self.expanding(sid, bare, |cx| cx.boxed("INSTANCE", holder, layers, m, false))?;
        o.insert("componentId".into(), main.into());
        Some(o)
    }

    /// `f` mapping definition `sid`'s layers, copied from its main when `copying`.
    fn expanding<T>(&mut self, sid: &str, copying: bool, f: impl FnOnce(&mut Self) -> T) -> T {
        let was = self.copying;
        self.copying |= copying;
        self.components.chain.push(sid.to_string());
        let out = f(self);
        self.components.chain.pop();
        self.copying = was;
        out
    }

    /// Definition `sid`'s main at `m`: a component, or a component set of its states, each holding
    /// what [`Components::layers_for`] gives.
    fn main(&mut self, sid: &str, def: &'a Value, m: Affine) -> Option<Map<String, Value>> {
        self.components.built.insert(sid.to_string());
        self.components.chain.push(sid.to_string());
        let out = self.main_inner(sid, def, m);
        self.components.chain.pop();
        out
    }

    fn main_inner(&mut self, sid: &str, def: &'a Value, m: Affine) -> Option<Map<String, Value>> {
        let name = str_of(def, "name").map(clip);
        let states = states(def);
        let holder = self.components.holder(sid, def);
        if states.is_empty() {
            let layers = self.components.layers_for(sid, def, None);
            let mut o = self.boxed("COMPONENT", holder, layers, m, false)?;
            o.insert("id".into(), self.main_id(sid, "").into());
            if let Some(n) = name {
                o.insert("name".into(), n.into());
            }
            return Some(o);
        }
        let mut variants = Vec::new();
        let mut taken = BTreeSet::new();
        let (mut x, mut h) = (0.0_f64, 0.0_f64);
        // The state the main on the canvas shows (checked when it was found), else the default.
        let shown = self.components.canvas.get(sid).and_then(|c| requested_state(def, c)).flatten().unwrap_or(0);
        let (mut origin, mut fallback) = (None, None);
        for (i, s) in states.iter().enumerate() {
            let Some(st) = state_id(s) else {
                self.warn("component states without an id were skipped");
                continue;
            };
            let layers = self.components.layers_for(sid, def, Some(i));
            // A state without layers of its own copies its definition's.
            let copying = self.copying;
            self.copying |= std::ptr::eq(layers, content(def));
            let v = self.boxed("COMPONENT", holder, layers, Affine::IDENTITY, true);
            self.copying = copying;
            let Some(mut v) = v else { continue };
            let (vw, vh) = size_of(&v);
            // The set sits so the shown state's layers stay where they were (else the first's).
            let at = at_of(&v);
            let start = Point::new(at.x - x, at.y);
            if i == shown {
                origin = Some(start);
            }
            fallback.get_or_insert(start);
            v.insert("relativeTransform".into(), super::rows(Affine::translate((x, 0.0))));
            v.insert("id".into(), self.main_id(sid, st).into());
            v.insert("name".into(), variant_name(str_of(s, "name"), i, &mut taken).into());
            variants.push(Value::Object(v));
            x += vw + GAP;
            h = h.max(vh);
        }
        let origin = origin.or(fallback)?;
        let mut o = placed("COMPONENT_SET", m * Affine::translate((origin.x, origin.y)), (x - GAP).max(0.0), h);
        o.insert("children".into(), variants.into());
        if let Some(n) = name {
            o.insert("name".into(), n.into());
        }
        Some(o)
    }

    /// A frame-like layer of type `ty` around `layers` (in the space `m` takes to the enclosing
    /// frame's), clipped by `holder`'s clip path, as large as what they cover and placed where they
    /// start. `shared_clip`: the clip shapes are copies (each state repeats its holder's).
    fn boxed(&mut self, ty: &str, holder: &Value, layers: &[Value], m: Affine, shared_clip: bool) -> Option<Map<String, Value>> {
        let was = self.copying;
        self.copying |= shared_clip;
        let mut kids = self.clip_masks(holder, Affine::IDENTITY);
        self.copying = was;
        kids.extend(layers.iter().filter_map(|c| self.node(c, Affine::IDENTITY)));
        let b = bounds(&kids, 0)?;
        for k in &mut kids {
            shift(k, -b.x0, -b.y0, 0);
        }
        let mut o = placed(ty, m * Affine::translate((b.x0, b.y0)), b.width(), b.height());
        o.insert("children".into(), kids.into());
        Some(o)
    }

    /// Whether every one of a use's `layers` (clipped by `holder`) has a layer of the same kind at
    /// the same name path among its main's (`theirs`, clipped by `main_holder`, definition `sid` showing `state`).
    fn linkable(&mut self, sid: &str, state: Option<usize>, holder: &Value, layers: &[Value], main_holder: &Value, theirs: &[Value]) -> bool {
        let mut mine = BTreeSet::new();
        self.paths(holder, layers, "", &mut mine, 0);
        let key = (sid.to_string(), state);
        if !self.components.paths.contains_key(&key) {
            let mut p = BTreeSet::new();
            self.paths(main_holder, theirs, "", &mut p, 0);
            self.components.paths.insert(key.clone(), p);
        }
        self.components.paths.get(&key).is_some_and(|p| mine.is_subset(p))
    }

    /// The name paths of `layers` (inside `holder`, whose clip masks come first) below `prefix`, as
    /// the editor gives them: a layer's name, `#k` on its k-th repeat among its siblings. A nested
    /// use that becomes an instance ends a path: its layers link to its own main.
    fn paths(&mut self, holder: &Value, layers: &[Value], prefix: &str, out: &mut BTreeSet<String>, depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        let masks = self.clip_shapes(holder).unwrap_or(&[]).iter().filter(|s| str_of(s, "type") == Some("shape"));
        let mut seen: BTreeMap<String, usize> = BTreeMap::new();
        for (mask, l) in masks.map(|s| (true, s)).chain(layers.iter().map(|l| (false, l))) {
            // Unnamed layers take their kind's name; the kind stands in for it, on both sides.
            let name = match str_of(l, "name") {
                _ if mask => "Clip".to_string(),
                Some(n) => clip(n),
                None => format!("\0{}", str_of(l, "type").unwrap_or("")),
            };
            let k = seen.entry(name.clone()).or_insert(0);
            let seg = if *k == 0 { name } else { format!("{name}#{k}") };
            *k += 1;
            let path = if prefix.is_empty() { seg } else { format!("{prefix}/{seg}") };
            let instance = !mask && self.links(l);
            if !mask && !instance && matches!(str_of(l, "type"), Some("group" | "syncRef")) {
                self.paths(l, content(l), &path, out, depth + 1);
            }
            // With the kind of layer it maps to: the editor can't carry a layer's content onto
            // one of another kind (a text onto a rectangle), nor an outline onto another.
            let kind = if instance { "component".to_string() } else { kind(l) };
            out.insert(format!("{path}\u{1}{}{kind}", if mask { "mask " } else { "" }));
        }
    }

    /// Whether `l` maps to an instance where it sits now (inside the uses [`Components::chain`]
    /// lists): a use of a known component, showing a state it has, whose own layers (or clip
    /// path) link to its main's, as [`Cx::component_use`] decides.
    fn links(&mut self, l: &Value) -> bool {
        let Some((sid, def)) = use_of(l).and_then(|u| Some((u, *self.components.defs.get(u)?))) else { return false };
        let Some(state) = requested_state(def, l) else { return false };
        let chain = &self.components.chain;
        // A use of a component it is inside is left out or repeats: never checked into.
        if chain.len() >= MAX_NESTING || chain.iter().any(|c| c == sid) {
            return false;
        }
        let (own, theirs, main_holder) = (content(l), self.components.layers_for(sid, def, state), self.components.holder(sid, def));
        if own.is_empty() && self.clip_shapes(l).is_none() {
            return true;
        }
        let sid = sid.to_string();
        self.expanding(&sid, false, |cx| cx.linkable(&sid, state, l, non_empty(own, theirs), main_holder, theirs))
    }

    /// Mains of definitions that no main on the canvas placed: a page of their own, side by side.
    pub(super) fn components_page(&mut self) -> Option<Value> {
        let mut x = 0.0;
        let mut kids = Vec::new();
        for sid in self.components.unbuilt() {
            let Some(&def) = self.components.defs.get(&sid) else { continue };
            let Some(mut main) = self.main(&sid, def, Affine::IDENTITY) else { continue };
            main.insert("relativeTransform".into(), super::rows(Affine::translate((x, 0.0))));
            main.entry("id").or_insert_with(|| self.id().into());
            x += size_of(&main).0 + GAP;
            kids.push(Value::Object(main));
        }
        if kids.is_empty() {
            return None;
        }
        Some(json!({"id": "0:2", "name": "Components", "type": "CANVAS", "children": kids}))
    }

    /// What copying layer `j` (for a use without layers of its own, or a state reusing its
    /// definition's) adds to the import, roughly in bytes: the layer itself, everything it holds
    /// but its child layers (text, styled ranges, path data, effects), the gradients it names, a
    /// number per character where it has styled ranges, and what each styled range and effect
    /// makes, however little of the file it takes.
    pub(super) fn copy_cost(&self, j: &Value) -> usize {
        let own: usize = j.as_object().map_or(0, |o| o.iter().filter(|(k, _)| *k != "group").map(|(k, v)| k.len() + json_size(v)).sum());
        let ranges = ux(j).map_or(0, |u| list(u, "rangedStyles").len());
        let units = if ranges > 0 { j.get("text").and_then(|t| str_of(t, "rawText")).map_or(0, |t| t.encode_utf16().count()) } else { 0 };
        let gradients = self.resources.get("resources").and_then(|r| r.get("gradients"));
        let style = j.get("style");
        let filters = style.map_or(&[][..], |s| list(s, "filters"));
        let shadows: usize = filters.iter().map(|f| f.get("params").map_or(0, |p| list(p, "dropShadows").len())).sum();
        let named: usize = ["fill", "stroke"]
            .iter()
            .filter_map(|k| str_of(style?.get(k)?.get("gradient")?, "ref"))
            .filter_map(|r| gradients?.get(r))
            .map(json_size)
            .sum();
        LAYER_COST + own + units * 32 + named + (ranges + filters.len() + shadows) * ENTRY_COST
    }
}

/// What kind of layer `l` (not an instance) maps to, as far as linking goes: a shape by its kind
/// (a path or line with its outline, which a rebuild takes from the main), a group (a use too),
/// else its type.
fn kind(l: &Value) -> String {
    match str_of(l, "type") {
        Some("shape") => {
            let s = l.get("shape").unwrap_or(&Value::Null);
            let ty = str_of(s, "type").unwrap_or("");
            if !matches!(ty, "path" | "line") {
                return ty.to_string();
            }
            let mut h = std::hash::DefaultHasher::new();
            str_of(s, "path").hash(&mut h);
            for k in ["x1", "y1", "x2", "y2"] {
                num(s, k).map(f64::to_bits).hash(&mut h);
            }
            format!("{ty} {:x}", h.finish())
        }
        Some("syncRef") => "group".to_string(),
        t => t.unwrap_or("").to_string(),
    }
}

/// About how many bytes `v` takes as JSON (and so, give or take, once mapped).
fn json_size(v: &Value) -> usize {
    match v {
        Value::String(s) => s.len() + 2,
        Value::Array(a) => a.iter().map(json_size).sum::<usize>() + 2,
        Value::Object(o) => o.iter().map(|(k, v)| k.len() + 3 + json_size(v)).sum::<usize>() + 2,
        _ => 8,
    }
}

fn non_empty<'v>(a: &'v [Value], b: &'v [Value]) -> &'v [Value] {
    if a.is_empty() { b } else { a }
}

/// The translation of a REST layer's `relativeTransform`.
fn at_of(o: &Map<String, Value>) -> Point {
    let r = o.get("relativeTransform");
    let k = |row: usize| r.and_then(|r| r.get(row)).and_then(|r| r.get(2)).and_then(Value::as_f64).filter(|v| v.is_finite()).unwrap_or(0.0);
    Point::new(k(0), k(1))
}

fn size_of(o: &Map<String, Value>) -> (f64, f64) {
    let s = o.get("size");
    let k = |key: &str| s.and_then(|s| num(s, key)).unwrap_or(0.0);
    (k("x"), k("y"))
}

/// The REST layer's `relativeTransform`.
fn transform_of(v: &Value) -> Option<Affine> {
    let r = v.get("relativeTransform")?;
    let k = |row: usize, col: usize| r.get(row).and_then(|r| r.get(col)).and_then(Value::as_f64).filter(|x| x.is_finite());
    Some(Affine::new([k(0, 0)?, k(1, 0)?, k(0, 1)?, k(1, 1)?, k(0, 2)?, k(1, 2)?]))
}

/// What REST layers `kids` cover in their frame's space. A group's layers are in that space too;
/// a frame's are inside its own box.
fn bounds(kids: &[Value], depth: usize) -> Option<Rect> {
    let mut out: Option<Rect> = None;
    for k in kids {
        let b = if str_of(k, "type") == Some("GROUP") {
            if depth >= MAX_DEPTH {
                continue;
            }
            bounds(list(k, "children"), depth + 1)
        } else {
            let (w, h) = k.as_object().map_or((0.0, 0.0), size_of);
            transform_of(k).map(|t| figcraft_doc::geom::transform_rect_bbox(t, Rect::new(0.0, 0.0, w, h)))
        };
        if let Some(b) = b.filter(|b| [b.x0, b.y0, b.x1, b.y1].iter().all(|v| v.is_finite())) {
            out = Some(out.map_or(b, |o| o.union(b)));
        }
    }
    out
}

/// Move a REST layer by `(dx, dy)` in its frame's space (a group's layers with it).
fn shift(v: &mut Value, dx: f64, dy: f64, depth: usize) {
    if let Some(t) = transform_of(v) {
        v["relativeTransform"] = super::rows(Affine::translate((dx, dy)) * t);
    }
    if str_of(v, "type") == Some("GROUP") && depth < MAX_DEPTH {
        for k in v.get_mut("children").and_then(Value::as_array_mut).into_iter().flatten() {
            shift(k, dx, dy, depth + 1);
        }
    }
}
