//! Walking the scope and turning what it finds into findings.
//!
//! Nothing here edits the document: `design.audit` reads pages and reports. The walk stops at an
//! instance's children (they mirror the main component, which is audited where it lives; only
//! where their text lands is measured, since overrides and sizing move it), skips
//! hidden layers and caps the number of nodes so a huge file cannot stall the app.

use std::collections::{BTreeMap, BTreeSet};

use figcraft_color::{BlendMode, Color, Gradient, Hsb, Paint, PaintKind};
use figcraft_doc::{
    BoolOp, CollectionId, DesignPreset, Document, Effect, EffectKind, LayoutMode, ModeId, Node, NodeId, NodeKind, Shadow, Sizing, StrokeAlign,
    TextAutoResize, TextData, VariableValue,
};
use figcraft_geom::Shape;
use serde_json::{Map, Value, json};

use crate::cmd::lists::paint_binding_key;

use super::rules::{Severity, rule};

/// Most layers one audit looks at; past it the report says `truncated`. A call may raise it with
/// `limit` (a CI gate over a huge file), but never past [`MAX_LIMIT`].
pub(crate) const MAX_NODES: usize = 50_000;
/// The most nodes one audit may be asked to look at, so a typo cannot stall a machine for minutes.
pub(crate) const MAX_LIMIT: usize = 1_000_000;
/// Most broken words one finding names.
const MAX_BROKEN_WORDS: usize = 10;
/// Most text layers one audit lays out for the overflow check (text layout is the expensive part).
const MAX_TEXT_MEASURED: usize = 2_000;
/// Most auto layout frames one audit measures for clipped children (bounds are per-subtree).
const MAX_FRAMES_MEASURED: usize = 500;
/// Most siblings or children one backdrop lookup scans before it stops guessing; a flat frame with
/// tens of thousands of layers must not turn every text check into a full scan.
const MAX_BACKDROP_SCAN: usize = 512;
/// Most text layers one audit lays out for the frame-edge and overlap checks (layout is the
/// expensive part, and the overlap comparison grows with their square).
const MAX_TEXT_PLACED: usize = 2_000;
/// Most overlap findings one audit builds; a pile of stacked text would otherwise make millions.
const MAX_OVERLAP_FINDINGS: usize = 500;
/// Most pairs of texts whose bounds meet that one audit compares glyph by glyph (a path operation each).
const MAX_OVERLAP_TESTS: usize = 20_000;
/// How far, in px, text may pass a frame edge or another text before it counts: touching is fine.
const EDGE_SLACK: f64 = 0.5;
/// Longest side, in pixels, an alpha or luminance mask is drawn at to read where it shows.
const MASK_PIXELS: u32 = 2_048;

/// The design system a run checks against: the file's settings (`design.configure`) with an
/// optional preset override from the call.
#[derive(Clone)]
pub(crate) struct Settings {
    pub(crate) preset: DesignPreset,
    pub(crate) grid: f64,
    /// Allowed corner radii; empty: any multiple of the grid from the grid up, or a pill.
    pub(crate) radii: Vec<f64>,
    /// Brand accents as 8-bit RGBA.
    pub(crate) brand: Vec<[u8; 4]>,
    pub(crate) disabled: BTreeSet<String>,
    /// Variable modes the run resolves colours in (empty: the document's own modes).
    pub(crate) modes: BTreeMap<CollectionId, ModeId>,
    /// The same modes by collection and mode name, for the message and the report.
    pub(crate) mode_labels: BTreeMap<String, String>,
    /// The rules the call asked for (`rules`), so a costly check nobody reads is skipped; `None`: all.
    pub(crate) only: Option<BTreeSet<String>>,
}

impl Settings {
    pub(crate) fn new(doc: &Document, preset: Option<DesignPreset>) -> Self {
        let config = &doc.design_review;
        Self {
            preset: preset.unwrap_or(config.preset),
            grid: config.grid(),
            radii: config.radii.iter().copied().filter(|r| r.is_finite() && (0.0..=999.0).contains(r)).collect(),
            brand: config.brand.iter().map(|c| c.to_rgba8()).collect(),
            disabled: config.disabled.iter().cloned().collect(),
            modes: BTreeMap::new(),
            mode_labels: BTreeMap::new(),
            only: None,
        }
    }

    /// Skip the costly checks for rules outside `rules` (the call's `rules` filter).
    pub(crate) fn only(mut self, rules: Option<&BTreeSet<String>>) -> Self {
        self.only = rules.cloned();
        self
    }

    /// Resolve colours in `modes` (collection and mode ids, already checked against the document).
    pub(crate) fn in_modes(mut self, doc: &Document, modes: BTreeMap<CollectionId, ModeId>) -> Self {
        for (collection, mode) in &modes {
            let Some(c) = doc.variables.collection_by_id(collection) else { continue };
            let Some(m) = c.mode_by_id(mode) else { continue };
            self.mode_labels.insert(c.name.clone(), m.name.clone());
        }
        self.modes = modes;
        self
    }

    /// The mode names for a finding's message, when any are overridden.
    fn mode_note(&self) -> String {
        self.mode_labels.iter().map(|(c, m)| format!("{c}: {m}")).collect::<Vec<_>>().join(", ")
    }

    /// Whether a run using these settings reports `id`.
    pub(crate) fn enabled(&self, id: &str) -> bool {
        !self.disabled.contains(id) && super::rules::enabled(id, self.preset)
    }

    /// Whether this run reports `id` and the call asked for it.
    fn checks(&self, id: &str) -> bool {
        self.enabled(id) && self.only.as_ref().is_none_or(|rules| rules.contains(id))
    }

    /// Whether this run asked for a rule that looks at text where it is drawn
    /// ([`Ctx::check_text_placement`]).
    fn places_text(&self) -> bool {
        ["layout.text-outside", "layout.text-overlap", "layout.broken-word"].iter().any(|id| self.checks(id))
    }

    fn on_grid(&self, v: f64) -> bool {
        v.is_finite() && ((v / self.grid) - (v / self.grid).round()).abs() <= 0.01
    }

    pub(crate) fn snap(&self, v: f64) -> f64 {
        if v.is_finite() { ((v / self.grid).round() * self.grid).max(0.0) } else { 0.0 }
    }

    pub(crate) fn radius_ok(&self, r: f64, w: f64, h: f64) -> bool {
        if !r.is_finite() || r <= 0.01 {
            return true;
        }
        let min = w.min(h);
        let pill = min > 0.0 && (r - min / 2.0).abs() <= 1.0;
        if pill {
            return true;
        }
        if !self.radii.is_empty() {
            return self.radii.iter().any(|a| (r - a).abs() <= 0.5);
        }
        r >= self.grid && self.on_grid(r)
    }

    pub(crate) fn snap_radius(&self, r: f64) -> f64 {
        if !r.is_finite() {
            return self.grid;
        }
        if !self.radii.is_empty() {
            let mut best = self.grid;
            let mut distance = f64::INFINITY;
            for a in &self.radii {
                let d = (r - a).abs();
                if d < distance {
                    best = *a;
                    distance = d;
                }
            }
            return best;
        }
        ((r / self.grid).round() * self.grid).max(self.grid)
    }

    /// Whether `c` is one of the file's brand accents (within a few 8-bit steps per channel).
    pub(crate) fn is_brand(&self, c: Color) -> bool {
        let rgba = c.to_rgba8();
        self.brand.iter().any(|b| (0..4).all(|i| b[i].abs_diff(rgba[i]) <= 12))
    }

    /// The settings a report or the window shows.
    pub(crate) fn json(&self) -> Value {
        let mut v = json!({"preset": self.preset.id(), "grid": self.grid});
        if !self.mode_labels.is_empty()
            && let Some(o) = v.as_object_mut()
        {
            o.insert("modes".into(), json!(self.mode_labels));
        }
        v
    }
}

/// One finding, owned so `design.fix` can act on it after the walk.
#[derive(Clone)]
pub(crate) struct Finding {
    pub(crate) rule: &'static str,
    pub(crate) severity: Severity,
    pub(crate) node: NodeId,
    pub(crate) path: String,
    pub(crate) message: String,
    pub(crate) fixable: bool,
    pub(crate) suggestion: Option<Value>,
    /// The values behind the message, for a localized line in the window and for agents.
    pub(crate) details: Option<Value>,
    /// Why a finding is not fixable: `"bound"` (owned by a variable or style), `"modes"` (read in
    /// the chosen variable modes), `None` (needs a decision). Only for `fixable: false`.
    pub(crate) reason: Option<&'static str>,
}

impl Finding {
    fn json(&self) -> Value {
        let mut v = json!({
            "rule": self.rule,
            "severity": self.severity.id(),
            "node": self.node,
            "path": self.path,
            "message": self.message,
            "fixable": self.fixable,
        });
        if let (Some(s), Some(o)) = (&self.suggestion, v.as_object_mut()) {
            o.insert("suggestion".into(), s.clone());
        }
        if let (Some(d), Some(o)) = (&self.details, v.as_object_mut()) {
            o.insert("details".into(), d.clone());
        }
        if !self.fixable
            && let Some(o) = v.as_object_mut()
        {
            o.insert("reason".into(), json!(self.reason.unwrap_or("decision")));
        }
        v
    }
}

/// What one walk found.
pub(crate) struct Report {
    pub(crate) findings: Vec<Finding>,
    pub(crate) nodes: usize,
    pub(crate) truncated: bool,
    /// The node cap this report was collected under (`limit`).
    pub(crate) limit: usize,
    /// How many text layers the walk saw past the overflow-measure cap. They were counted but not
    /// measured, so an assertion on `layout.text-overflow` cannot prove a pass.
    pub(crate) text_unmeasured: usize,
    /// How many clip-holding frames the walk saw past the clipping-measure cap, likewise.
    pub(crate) frames_unmeasured: usize,
    /// How many text layers the walk saw past the text-placement cap, likewise for
    /// `layout.text-outside`, `layout.text-overlap` and `layout.broken-word`.
    pub(crate) placed_unmeasured: usize,
    /// How many text layers the overlap comparison left once it reached its finding cap.
    pub(crate) overlap_unmeasured: usize,
}

/// A text layer's box, kept for the overlap check after the walk.
struct PlacedText {
    id: NodeId,
    path: String,
    name: String,
    /// Its outermost frame, or its page when it is in none: texts in different top-level frames
    /// never overlap.
    group: NodeId,
    /// Where it paints on its page ([`paint_key`]): the greater one is drawn on top.
    order: Vec<usize>,
    /// Where its glyphs show on the page: their boxes, transformed, cut to its masks and clipping frames.
    region: figcraft_geom::BezPath,
    /// `region`'s page-aligned bounds, to skip pairs that cannot meet.
    bounds: figcraft_geom::Rect,
}

/// A colour token's default-mode value, for the hardcoded-value check.
struct TokenColor {
    name: String,
    rgba: [u8; 4],
}

/// A number token's default-mode value.
struct TokenNumber {
    name: String,
    value: f64,
}

/// The file's variables in their collections' default modes. Layers with explicit modes are left
/// out of the token checks (the default value may not be what they show).
struct Tokens {
    colors: Vec<TokenColor>,
    numbers: Vec<TokenNumber>,
}

impl Tokens {
    fn new(doc: &Document) -> Self {
        if doc.variables.variables.is_empty() {
            return Self { colors: Vec::new(), numbers: Vec::new() };
        }
        let modes: BTreeMap<String, String> =
            doc.variables.collections.iter().filter_map(|c| c.default_mode().map(|m| (c.id.clone(), m.clone()))).collect();
        let mut colors = Vec::new();
        let mut numbers = Vec::new();
        for var in &doc.variables.variables {
            let name = if var.name.is_empty() { var.id.clone() } else { var.name.clone() };
            match doc.variables.resolve(&var.id, &modes) {
                Some(VariableValue::Color(c)) if c.a > 0.01 => colors.push(TokenColor { name, rgba: c.to_rgba8() }),
                Some(VariableValue::Number(n)) if n.is_finite() && n > 0.01 => numbers.push(TokenNumber { name, value: n }),
                _ => {}
            }
        }
        colors.sort_by_key(|c| c.rgba);
        colors.dedup_by(|a, b| a.rgba == b.rgba);
        numbers.sort_by(|a, b| a.value.total_cmp(&b.value));
        numbers.dedup_by(|a, b| (a.value - b.value).abs() <= 1e-6);
        Self { colors, numbers }
    }

    fn is_empty(&self) -> bool {
        self.colors.is_empty() && self.numbers.is_empty()
    }

    fn number(&self, value: f64) -> Option<&TokenNumber> {
        self.numbers.iter().find(|t| (t.value - value).abs() <= 1e-6)
    }

    fn color(&self, color: Color) -> Option<&TokenColor> {
        let rgba = color.to_rgba8();
        self.colors.iter().find(|t| t.rgba == rgba)
    }
}

struct Ctx<'a> {
    doc: &'a Document,
    findings: Vec<Finding>,
    visited: usize,
    text_nodes: usize,
    /// Font sizes in half-pixels, so 12.5 stays distinct from 12.
    sizes: BTreeSet<i64>,
    families: BTreeSet<String>,
    /// Layers carrying at least one shadow.
    shadowed: usize,
    /// Text layers laid out for the overflow check.
    measured: usize,
    /// Auto layout frames measured for clipped children.
    measured_frames: usize,
    tokens: Tokens,
    /// The design system this run checks against.
    settings: Settings,
    /// Distinct accent colours, with the first layer that paints each (for `color.accents`).
    accents: BTreeMap<[u8; 4], String>,
    truncated: bool,
    /// The node cap this run stops at.
    max_nodes: usize,
    /// Text layers seen past the overflow-measure cap.
    text_unmeasured: usize,
    /// Clip-holding frames seen past the clipping-measure cap.
    frames_unmeasured: usize,
    /// Text layers laid out for the rules on drawn text ([`Settings::places_text`]).
    placed: usize,
    /// Text layers seen past the text-placement cap.
    placed_unmeasured: usize,
    /// Text layers for `layout.text-overlap`.
    texts: Vec<PlacedText>,
    /// Text layers the overlap comparison left at its finding cap.
    overlap_unmeasured: usize,
    /// What each mask over placed text shows (see [`mask_region`]).
    masks: BTreeMap<NodeId, Option<figcraft_geom::BezPath>>,
    /// Layers inside instances, and locked layers, looked at for text placement, capped apart from
    /// the walk's nodes so a measure no repair needs never stops the walk.
    placement_layers: usize,
}

/// Walk `roots` and collect every finding. `design.audit` reports them; `design.fix` acts on the
/// ones marked fixable.
pub(crate) fn collect(
    doc: &Document,
    roots: &[NodeId],
    anchor: Option<NodeId>,
    anchor_path: &str,
    scope: &str,
    settings: &Settings,
    max_nodes: usize,
) -> Report {
    let mut ctx = Ctx {
        doc,
        findings: Vec::new(),
        visited: 0,
        text_nodes: 0,
        sizes: BTreeSet::new(),
        families: BTreeSet::new(),
        shadowed: 0,
        measured: 0,
        measured_frames: 0,
        tokens: Tokens::new(doc),
        settings: settings.clone(),
        accents: BTreeMap::new(),
        truncated: false,
        max_nodes,
        text_unmeasured: 0,
        frames_unmeasured: 0,
        placed: 0,
        placed_unmeasured: 0,
        texts: Vec::new(),
        overlap_unmeasured: 0,
        masks: BTreeMap::new(),
        placement_layers: 0,
    };
    for root in roots {
        ctx.walk(*root);
    }
    ctx.check_overlaps();
    ctx.scope_rules(anchor, anchor_path, scope);
    Report {
        findings: ctx.findings,
        nodes: ctx.visited,
        truncated: ctx.truncated,
        limit: max_nodes,
        text_unmeasured: ctx.text_unmeasured,
        frames_unmeasured: ctx.frames_unmeasured,
        placed_unmeasured: ctx.placed_unmeasured,
        overlap_unmeasured: ctx.overlap_unmeasured,
    }
}

/// Audit `roots` (pages, frames or layers), labelled `scope` in the report. Aggregate findings
/// (too many type sizes…) point at `anchor`.
pub(crate) fn run(
    doc: &Document,
    roots: &[NodeId],
    scope: &str,
    anchor: Option<NodeId>,
    anchor_path: &str,
    min: Severity,
    filter: Option<&BTreeSet<String>>,
    preset: Option<DesignPreset>,
    modes: BTreeMap<CollectionId, ModeId>,
    max_nodes: usize,
) -> Value {
    let settings = Settings::new(doc, preset).in_modes(doc, modes).only(filter);
    let report = collect(doc, roots, anchor, anchor_path, scope, &settings, max_nodes);
    let shown: Vec<&Finding> = report
        .findings
        .iter()
        .filter(|f| f.severity >= min && settings.enabled(f.rule))
        .filter(|f| filter.is_none_or(|set| set.contains(f.rule)))
        .collect();
    let mut counts = [0usize; 3];
    for f in &shown {
        counts[f.severity.index()] += 1;
    }
    let score = (100.0 - shown.iter().map(|f| f.severity.penalty()).sum::<f64>()).clamp(0.0, 100.0).round();
    let mut by_rule: BTreeMap<&str, usize> = BTreeMap::new();
    for f in &shown {
        *by_rule.entry(f.rule).or_default() += 1;
    }
    let findings: Vec<Value> = shown.into_iter().map(Finding::json).collect();
    let mut unchecked = unchecked(&report, &settings);
    // A gate that names a rule the file turned off, or that its preset leaves out, asks for a
    // check the run does not do: named here, so the gate can refuse instead of passing on
    // evidence it never gathered. Only explicitly named rules count — a run without a filter is
    // the review under the file's own settings, the file's choice.
    for id in filter.into_iter().flatten() {
        if !settings.enabled(id) {
            let reason = if settings.disabled.contains(id.as_str()) { "disabled" } else { "preset" };
            unchecked.push(json!({"rule": id, "reason": reason}));
        }
    }
    let mut out = settings.json();
    if let Some(o) = out.as_object_mut() {
        o.insert("scope".into(), json!(scope));
        o.insert("score".into(), json!(score));
        o.insert("counts".into(), json!({"high": counts[2], "medium": counts[1], "low": counts[0]}));
        o.insert("byRule".into(), json!(by_rule));
        o.insert("nodes".into(), json!(report.nodes));
        o.insert("limit".into(), json!(report.limit));
        o.insert("findings".into(), json!(findings));
        o.insert("truncated".into(), json!(report.truncated));
        o.insert("unchecked".into(), json!(unchecked));
        // How many layers each capped check left unmeasured, for the window and agents.
        if report.text_unmeasured > 0 {
            o.insert("textUnmeasured".into(), json!(report.text_unmeasured));
        }
        if report.frames_unmeasured > 0 {
            o.insert("framesUnmeasured".into(), json!(report.frames_unmeasured));
        }
        // A script's last created layer is selected, so an audit without `scope` checks only that:
        // said here so a good score is not read as the whole page's.
        if scope == "selection" {
            o.insert(
                "note".into(),
                json!(format!(
                    "Checked only the selected or listed layers and what they contain ({} layers), not the whole page; pass scope \"page\" or \"document\" to check everything",
                    report.nodes
                )),
            );
        }
    }
    out
}

/// What the walk could not check, by rule: past the node limit it looked at nothing more, and
/// past a measure cap it saw layers without measuring them. A gate reads this list, so a new
/// cap somewhere in the walk fails it without a second place to remember.
pub(crate) fn unchecked(report: &Report, settings: &Settings) -> Vec<Value> {
    if report.truncated {
        return super::rules::RULES.iter().filter(|r| settings.enabled(r.id)).map(|r| json!({"rule": r.id, "reason": "truncated"})).collect();
    }
    [
        ("layout.text-overflow", report.text_unmeasured),
        ("layout.clipped", report.frames_unmeasured),
        ("layout.text-outside", report.placed_unmeasured),
        ("layout.text-overlap", report.placed_unmeasured + report.overlap_unmeasured),
        ("layout.broken-word", report.placed_unmeasured),
    ]
    .into_iter()
    .filter(|(rule, layers)| *layers > 0 && settings.enabled(rule))
    .map(|(rule, layers)| json!({"rule": rule, "reason": "measure-cap", "layers": layers}))
    .collect()
}

impl Ctx<'_> {
    fn walk(&mut self, root: NodeId) {
        let mut stack = vec![(root, String::new(), false)];
        while let Some((id, parent, in_locked)) = stack.pop() {
            let Some(n) = self.doc.node(id) else { continue };
            if !n.visible || n.opacity <= 0.001 {
                continue;
            }
            let locked = in_locked || n.locked;
            if locked {
                // A locked layer is left alone, but it still draws: only the read-only placement
                // rules look at it, on their own budget, so it never stops the audit or a repair.
                if !self.settings.places_text() {
                    continue;
                }
                if self.placement_layers >= self.max_nodes {
                    self.placed_unmeasured += 1;
                    continue;
                }
                self.placement_layers += 1;
            } else {
                // Past the limit what follows is unchecked: say so once a further auditable node
                // exists, not for a hidden or missing node the walk would skip anyway.
                if self.visited >= self.max_nodes {
                    self.truncated = true;
                    return;
                }
                self.visited += 1;
            }
            let name = label(n);
            let path = if parent.is_empty() { name } else { format!("{parent} / {name}") };
            if !locked && !n.is_page() {
                self.check_node(n, &path);
            } else if locked
                && let NodeKind::Text(t) = &n.kind
                && !t.characters.trim().is_empty()
            {
                self.check_text_placement(n, &path);
            }
            // An instance's children mirror its main component; audit the main where it lives.
            if matches!(&n.kind, NodeKind::Instance { .. }) {
                self.place_instance_text(n, &path);
                continue;
            }
            for child in n.children.iter().rev() {
                stack.push((*child, path.clone(), locked));
            }
        }
    }

    /// Text inside an instance draws where the instance puts it, with its overrides: its placement
    /// is measured there, though the other rules audit the main component where it lives. It looks
    /// at no more layers than the node limit; past it the placement rules are left unchecked.
    fn place_instance_text(&mut self, instance: &Node, path: &str) {
        if !self.settings.places_text() {
            return;
        }
        let mut stack: Vec<(NodeId, String)> = instance.children.iter().rev().map(|c| (*c, path.to_string())).collect();
        while let Some((id, parent)) = stack.pop() {
            let Some(n) = self.doc.node(id) else { continue };
            if !n.visible || n.opacity <= 0.001 {
                continue;
            }
            if self.placement_layers >= self.max_nodes {
                // At least one more layer, which may hold text, was not measured.
                self.placed_unmeasured += 1;
                return;
            }
            self.placement_layers += 1;
            let path = format!("{parent} / {}", label(n));
            if let NodeKind::Text(t) = &n.kind
                && !t.characters.trim().is_empty()
            {
                self.check_text_placement(n, &path);
            }
            stack.extend(n.children.iter().rev().map(|c| (*c, path.clone())));
        }
    }

    fn check_node(&mut self, n: &Node, path: &str) {
        self.check_naming(n, path);
        self.check_spacing(n, path);
        self.check_radius(n, path);
        self.check_paints(n, path);
        self.check_effects(n, path);
        if let NodeKind::Text(t) = &n.kind {
            self.check_text(n, t, path);
        }
        self.check_layout(n, path);
        self.check_clipping(n, path);
        self.note_accents(n);
        self.check_tokens(n, path);
    }

    fn check_naming(&mut self, n: &Node, path: &str) {
        if is_default_name(&n.name) {
            self.push_details(
                "naming.auto",
                n.id,
                path,
                format!("Layer still has its default name \"{}\"", n.name.trim()),
                None,
                Some(json!({"name": n.name.trim()})),
            );
        }
    }

    /// A frame or component holding several layers without auto layout: in the Strict preset.
    fn check_layout(&mut self, n: &Node, path: &str) {
        if n.layout.is_some() || n.children.len() < 3 {
            return;
        }
        if matches!(n.kind, NodeKind::Frame | NodeKind::Component { .. } | NodeKind::ComponentSet { .. }) {
            let count = n.children.len();
            self.push_details(
                "layout.no-auto-layout",
                n.id,
                path,
                format!("{count} children with no auto layout"),
                None,
                Some(json!({"children": count})),
            );
        }
    }

    /// A fixed-size auto layout frame that clips children which overflow it: the rows exist but
    /// are invisible — the usual headless surprise. Hug frames grow, so they cannot clip.
    fn check_clipping(&mut self, n: &Node, path: &str) {
        if !n.clip || n.children.is_empty() || n.layout.is_none() {
            return;
        }
        // An instance mirrors its main; the main is audited where it lives.
        if matches!(n.kind, NodeKind::Instance { .. }) {
            return;
        }
        let fixed_h = n.child_layout.sizing_h != Sizing::Hug;
        let fixed_v = n.child_layout.sizing_v != Sizing::Hug;
        // A hug frame cannot clip, and the walk never measures it: not work the cap left behind.
        if !(fixed_h || fixed_v) {
            return;
        }
        if self.measured_frames >= MAX_FRAMES_MEASURED {
            // The frame was seen but not measured: an assertion on this rule cannot prove a pass.
            if self.settings.enabled("layout.clipped") {
                self.frames_unmeasured += 1;
            }
            return;
        }
        let Some(frame) = self.doc.world_bounds(n.id) else { return };
        let mut u: Option<(f64, f64, f64, f64)> = None;
        for child in &n.children {
            let Some(c) = self.doc.node(*child) else { continue };
            if !c.visible {
                continue;
            }
            if let Some(b) = self.doc.world_bounds(*child) {
                u = Some(match u {
                    None => (b.x0, b.y0, b.x1, b.y1),
                    Some((x0, y0, x1, y1)) => (x0.min(b.x0), y0.min(b.y0), x1.max(b.x1), y1.max(b.y1)),
                });
            }
        }
        self.measured_frames += 1;
        let Some((ux0, uy0, ux1, uy1)) = u else { return };
        let over_h = fixed_h && (ux1 > frame.x1 + 1.0 || ux0 < frame.x0 - 1.0);
        let over_v = fixed_v && (uy1 > frame.y1 + 1.0 || uy0 < frame.y0 - 1.0);
        if !(over_h || over_v) {
            return;
        }
        let mut suggestion = Map::new();
        if over_h {
            suggestion.insert("sizingH".into(), json!("hug"));
        }
        if over_v {
            suggestion.insert("sizingV".into(), json!("hug"));
        }
        self.push_details(
            "layout.clipped",
            n.id,
            path,
            format!(
                "Fixed-size frame clips children that reach {:.0}×{:.0} inside its {:.0}×{:.0}; they are invisible",
                ux1 - ux0,
                uy1 - uy0,
                frame.x1 - frame.x0,
                frame.y1 - frame.y0
            ),
            Some(Value::Object(suggestion)),
            Some(json!({"width": ux1 - ux0, "height": uy1 - uy0, "frameWidth": frame.x1 - frame.x0, "frameHeight": frame.y1 - frame.y0})),
        );
    }

    /// Collect the accent colours the scope paints (brand accents and neutrals excluded), for
    /// `color.accents`.
    fn note_accents(&mut self, n: &Node) {
        let paints = match &n.kind {
            NodeKind::Text(t) => t.style.fills.as_deref().unwrap_or(&n.fills),
            _ => &n.fills,
        };
        for p in paints.iter().chain(n.strokes.iter()) {
            if !p.visible || p.opacity < 0.5 {
                continue;
            }
            let PaintKind::Solid { color } = &p.kind else { continue };
            if self.settings.is_brand(*color) {
                continue;
            }
            if let Some(rgba) = accent_rgba(*color)
                && self.accents.len() < 64
            {
                self.accents.entry(rgba).or_insert_with(|| n.name.trim().to_string());
            }
        }
    }

    fn check_spacing(&mut self, n: &Node, path: &str) {
        let Some(al) = &n.layout else { return };
        let mut off = Vec::new();
        let mut suggestion = Map::new();
        if al.mode != LayoutMode::Grid {
            if !self.settings.on_grid(al.gap) {
                off.push(format!("gap {}", al.gap));
                suggestion.insert("gap".into(), json!(self.settings.snap(al.gap)));
            }
            if al.wrap && !self.settings.on_grid(al.cross_gap) {
                off.push(format!("cross gap {}", al.cross_gap));
                suggestion.insert("crossGap".into(), json!(self.settings.snap(al.cross_gap)));
            }
        }
        let sides = ["top", "right", "bottom", "left"];
        let mut padding_off = false;
        for (i, side) in sides.iter().enumerate() {
            if let Some(v) = al.padding.get(i).copied().filter(|v| !self.settings.on_grid(*v)) {
                off.push(format!("padding {side} {v}"));
                padding_off = true;
            }
        }
        if padding_off {
            suggestion.insert("padding".into(), json!(al.padding.map(|v| self.settings.snap(v))));
        }
        if !off.is_empty() {
            let suggestion = if suggestion.is_empty() { None } else { Some(Value::Object(suggestion)) };
            let mut details = Map::new();
            details.insert("grid".into(), json!(self.settings.grid));
            if !self.settings.on_grid(al.gap) {
                details.insert("gap".into(), json!(al.gap));
            }
            if al.wrap && !self.settings.on_grid(al.cross_gap) {
                details.insert("crossGap".into(), json!(al.cross_gap));
            }
            if padding_off {
                details.insert("padding".into(), json!(al.padding));
            }
            self.push_details(
                "spacing.off-grid",
                n.id,
                path,
                format!("Off the {}px grid: {}", self.settings.grid, off.join(", ")),
                suggestion,
                Some(Value::Object(details)),
            );
            if [
                "gap",
                "columnGap",
                "rowGap",
                "crossGap",
                "padding",
                "paddingHorizontal",
                "paddingVertical",
                "paddingTop",
                "paddingRight",
                "paddingBottom",
                "paddingLeft",
            ]
            .iter()
            .any(|k| n.bound.contains_key(*k))
            {
                self.not_fixable(" (bound to a variable)", "bound");
            }
        }
    }

    fn check_radius(&mut self, n: &Node, path: &str) {
        let mut bad: Vec<f64> = n.corners.radii.iter().copied().filter(|r| *r > 0.01 && !self.settings.radius_ok(*r, n.width, n.height)).collect();
        if bad.is_empty() {
            return;
        }
        bad.sort_by(f64::total_cmp);
        bad.dedup_by(|a, b| (*a - *b).abs() <= 0.01);
        let shown: Vec<String> = bad.iter().map(|r| r.to_string()).collect();
        let suggested = self.settings.snap_radius(bad.first().copied().unwrap_or(0.0));
        let suggestion = json!({"cornerRadius": suggested});
        let scale = if self.settings.radii.is_empty() {
            format!("any multiple of {}, or a pill", self.settings.grid)
        } else {
            let list: Vec<String> = self.settings.radii.iter().map(|r| r.to_string()).collect();
            format!("{}, or a pill", list.join(", "))
        };
        self.push_details(
            "radius.off-scale",
            n.id,
            path,
            format!("Corner radius off the scale: {} (use {scale})", shown.join(", ")),
            Some(suggestion),
            Some(json!({"radii": bad, "suggested": suggested})),
        );
        if ["cornerRadius", "topLeftRadius", "topRightRadius", "bottomRightRadius", "bottomLeftRadius"].iter().any(|k| n.bound.contains_key(*k)) {
            self.not_fixable(" (bound to a variable)", "bound");
        }
    }

    fn check_paints(&mut self, n: &Node, path: &str) {
        let is_text = matches!(&n.kind, NodeKind::Text(_));
        let fills: &[Paint] = match &n.kind {
            NodeKind::Text(t) => t.style.fills.as_deref().unwrap_or(&n.fills),
            _ => &n.fills,
        };
        // Any gradient on text is reported. A shape's gradient is reported when it goes from one
        // hue to another: a ramp of one colour (metal, a tinted shade) is shading, not a wash.
        let tell = |p: &Paint| p.visible && matches!(&p.kind, PaintKind::Gradient(g) if is_text || changes_hue(g));
        let run_gradient = match &n.kind {
            NodeKind::Text(t) => t.runs.iter().any(|r| r.style.fills.as_ref().is_some_and(|paints| paints.iter().any(tell))),
            _ => false,
        };
        if fills.iter().any(tell) || n.strokes.iter().any(tell) || run_gradient {
            let (id, message) = if is_text {
                ("color.gradient-text", "Painted with a gradient (a hue-to-hue wash is the usual AI tell)")
            } else {
                ("color.gradient", "Painted with a gradient that changes hue (a hue-to-hue wash is the usual AI tell)")
            };
            self.push(id, n.id, path, message.into(), None);
        }
        // A hairline border is for container-like shapes; an icon's stroke is its whole drawing,
        // so full opacity is the intent there, not a stray border.
        let container_like = matches!(&n.kind, NodeKind::Frame | NodeKind::Rectangle | NodeKind::Ellipse { .. } | NodeKind::Component { .. });
        if container_like && has_stroke(n) && border_is_strong(self.doc, n) {
            self.push(
                "color.border-opacity",
                n.id,
                path,
                "Border is more opaque than a hairline (6–10% is enough)".into(),
                Some(json!({"strokeOpacity": 0.08})),
            );
            if n.styles.stroke.is_some() || n.bound.keys().any(|k| k.starts_with("strokes/")) {
                self.not_fixable(" (bound to a style or variable)", "bound");
            }
        }
    }

    fn check_effects(&mut self, n: &Node, path: &str) {
        let mut glow = false;
        let mut colored = false;
        let mut shadows = 0;
        for e in n.effects.iter().filter(|e| e.visible) {
            if let EffectKind::DropShadow(s) | EffectKind::InnerShadow(s) = &e.kind {
                shadows += 1;
                glow |= is_glow(e);
                colored |= is_colored_shadow(s);
            }
        }
        if shadows > 0 {
            self.shadowed += 1;
        }
        if glow {
            self.push(
                "color.glow",
                n.id,
                path,
                "Shadow has no offset and a large blur, so it reads as a glow".into(),
                Some(json!({"removeEffects": ["dropShadow", "innerShadow"]})),
            );
            if n.styles.effect.is_some() || n.bound.keys().any(|k| k.starts_with("effects/")) {
                self.not_fixable(" (bound to a style or variable)", "bound");
            }
        }
        if colored {
            self.push(
                "color.colored-shadow",
                n.id,
                path,
                "Shadow carries a visible hue; shadows read as depth only when neutral".into(),
                Some(json!({"neutralShadow": true})),
            );
            if n.styles.effect.is_some() || n.bound.keys().any(|k| k.starts_with("effects/")) {
                self.not_fixable(" (bound to a style or variable)", "bound");
            }
        }
    }

    fn check_text(&mut self, n: &Node, t: &TextData, path: &str) {
        let chars = t.characters.trim();
        let s = &t.style;
        let size = if s.font_size.is_finite() { s.font_size } else { 0.0 };
        let weight = s.weight();
        // A text style (whole layer or a run) or a variable owns the type; changing it here would
        // drift from the style the user chose.
        let styled = n.styles.text.is_some()
            || s.style_id.is_some()
            || t.runs.iter().any(|r| r.style.style_id.is_some())
            || ["fontSize", "fontStyle", "fontWeight", "letterSpacing"].iter().any(|k| n.bound.contains_key(*k));
        if !chars.is_empty() {
            self.text_nodes += 1;
            count_size(&mut self.sizes, size);
            self.families.insert(family_key(&s.font_family));
        }
        for run in &t.runs {
            if run.end > run.start {
                count_size(&mut self.sizes, run.style.font_size);
                self.families.insert(family_key(&run.style.font_family));
            }
        }

        if size > 0.0 && size < 11.0 && !chars.is_empty() {
            self.push_details(
                "type.too-small",
                n.id,
                path,
                format!("Body text at {size}px is below the 11px floor"),
                None,
                Some(json!({"size": size})),
            );
        }
        if size >= 20.0 && weight > 600 {
            self.push_details(
                "type.weight",
                n.id,
                path,
                format!("Heading weight {weight} is heavier than a heading needs"),
                Some(json!({"fontWeight": 600})),
                Some(json!({"weight": weight})),
            );
            if styled {
                self.not_fixable(" (bound to a style or variable)", "bound");
            }
        }
        if s.italic() && !chars.is_empty() {
            self.push("type.italic", n.id, path, "Interface text is italic".into(), Some(json!({"italic": false})));
            if styled {
                self.not_fixable(" (bound to a style or variable)", "bound");
            }
        }
        let tracking = s.letter_spacing.resolve(size);
        if tracking.is_finite() && tracking < -0.01 && size > 0.0 && size < 24.0 {
            self.push_details(
                "type.negative-tracking",
                n.id,
                path,
                format!("Small text is tracked {tracking}px tighter; use size or weight instead"),
                Some(json!({"letterSpacing": 0})),
                Some(json!({"tracking": tracking})),
            );
            if styled {
                self.not_fixable(" (bound to a style or variable)", "bound");
            }
        }

        // A run with its own fill makes the text more than one colour; the base fill is not the
        // whole story, so the contrast check skips rather than judging the wrong pair.
        let mixed_fills = t.runs.iter().any(|r| r.style.fills.is_some());
        self.check_contrast(n, t, path, size, weight, mixed_fills);

        if contains_emoji(&t.characters) || contains_emoji(&n.name) {
            self.push("icon.emoji", n.id, path, "Emoji in interface text or a layer name; use a line icon set instead".into(), None);
        }
        if t.characters.contains('!') || t.characters.contains('！') {
            self.push("copy.exclamation", n.id, path, "Copy uses an exclamation mark".into(), Some(json!({"removeExclamations": true})));
        }
        if short_label_ends_with_period(chars) {
            self.push("copy.trailing-period", n.id, path, "Short label ends with a period".into(), Some(json!({"removeTrailingPeriod": true})));
        }
        if has_hype(chars) {
            self.push("copy.hype", n.id, path, "Copy uses a hype word (\"AI-powered\", \"supercharge\"…)".into(), None);
        }
        if !chars.is_empty() {
            self.check_text_placement(n, path);
        }

        // A fixed-width text box whose stored height is shorter than the laid-out text clips or
        // overlaps what follows it. Truncating boxes and auto-width boxes are intentional.
        let overflow_asked = self.settings.enabled("layout.text-overflow");
        if !chars.is_empty() && n.width > 0.0 && matches!(t.auto_resize, TextAutoResize::None | TextAutoResize::Height) {
            if self.measured >= MAX_TEXT_MEASURED {
                // The box was seen but not laid out: an assertion on this rule cannot prove a pass.
                // A file that disabled the rule would never have measured it either way, so it
                // does not make the run incomplete.
                if overflow_asked {
                    self.text_unmeasured += 1;
                }
                return;
            }
            self.measured += 1;
            let needed = figcraft_text::layout_cached(t, Some(n.width), None).height;
            if needed.is_finite() && needed > n.height + 1.0 {
                self.push_details(
                    "layout.text-overflow",
                    n.id,
                    path,
                    format!("Text needs {needed:.0}px of height but its box is {:.0}px; it clips or overlaps", n.height),
                    None,
                    Some(json!({"needed": needed, "height": n.height})),
                );
            }
        }
    }

    /// Words a line breaks in the middle, where neither a space nor a hyphen (nor a soft hyphen)
    /// allows it: the box is narrower than the word.
    fn check_broken_words(&mut self, n: &Node, path: &str) {
        let NodeKind::Text(t) = &n.kind else { return };
        let Some((layout, _)) = figcraft_text::layout_node(n) else { return };
        if !layout.lines.iter().any(|l| l.splits_word) {
            return;
        }
        let chars: Vec<char> = t.characters.chars().collect();
        let split = layout.split_words(&chars);
        let mut words: Vec<String> = Vec::new();
        for r in split.iter().take(MAX_BROKEN_WORDS) {
            let word: String = chars.get(r.clone()).unwrap_or(&[]).iter().filter(|c| **c != '\u{AD}').take(60).collect();
            if !words.contains(&word) {
                words.push(word);
            }
        }
        let shown = words.iter().map(|w| format!("\"{w}\"")).collect::<Vec<_>>().join(", ");
        let more = if split.len() > MAX_BROKEN_WORDS { ", …" } else { "" };
        self.push_details(
            "layout.broken-word",
            n.id,
            path,
            format!(
                "Broken in the middle of a word without a hyphen: {shown}{more}; widen the box, make the text smaller or add soft hyphens (U+00AD)"
            ),
            None,
            Some(json!({"words": words, "count": split.len()})),
        );
    }

    /// Text whose drawn glyphs pass an edge of the frame it is in (any frame, with or without auto
    /// layout), and where they are drawn, kept for the overlap check; also words broken in the middle.
    fn check_text_placement(&mut self, n: &Node, path: &str) {
        let outside = self.settings.checks("layout.text-outside");
        let overlap = self.settings.checks("layout.text-overlap");
        if !self.settings.places_text() || not_drawn(self.doc, n) {
            return;
        }
        // Each copy the repeated groups round it draw counts as one placed text; one past the limit
        // is enough to say some were not measured.
        let copies = repeat_copies(self.doc, n, None, MAX_TEXT_PLACED.saturating_sub(self.placed) + 1);
        let mut lines = None;
        let mut broken_checked = false;
        let mut out = [("left", 0.0), ("top", 0.0), ("right", 0.0), ("bottom", 0.0)];
        let world = self.doc.world_transform(n.id);
        let frame = containing_frame(self.doc, n);
        // How many layers above `n` the frame is (0: its parent).
        let level = frame.and_then(|f| std::iter::successors(n.parent, |id| self.doc.node(*id)?.parent).position(|id| id == f.id));
        for copy in &copies {
            if self.placed >= MAX_TEXT_PLACED {
                // Seen but not laid out: an assertion on these rules cannot prove a pass.
                self.placed_unmeasured += 1;
                break;
            }
            self.placed += 1;
            let lines = lines.get_or_insert_with(|| drawn_text_rects(n));
            if lines.is_empty() {
                return;
            }
            // The copies all break alike.
            if self.settings.checks("layout.broken-word") && !std::mem::replace(&mut broken_checked, true) {
                self.check_broken_words(n, path);
            }
            let at = |k: usize| copy.get(k).map_or(figcraft_geom::Affine::IDENTITY, |c| c.0);
            let text = at(0) * world;
            // Copies of the frame itself carry the text with them: the first one stands for all.
            if outside
                && let (Some(frame), Some(level)) = (frame, level)
                && copy.get(level + 1..).unwrap_or(&[]).iter().all(|c| c.1 == 0)
            {
                // In the frame's own coordinates, so a rotated frame keeps its sides.
                let to_frame = (at(level + 1) * self.doc.world_transform(frame.id)).inverse() * text;
                let b = lines
                    .iter()
                    .map(|r| figcraft_geom::transform_rect_bbox(to_frame, *r))
                    .reduce(|a, r| a.union(r))
                    .unwrap_or_else(|| n.local_rect());
                let f = frame.local_rect();
                for ((_, d), past) in out.iter_mut().zip([f.x0 - b.x0, f.y0 - b.y0, b.x1 - f.x1, b.y1 - f.y1]) {
                    *d = past.max(*d);
                }
            }
            if overlap {
                let mut region = figcraft_geom::BezPath::new();
                for r in lines.iter() {
                    region.extend(text * r.to_path(0.1));
                }
                match shown_part(self.doc, n, region, copy, &mut self.masks) {
                    Ok(Some(region)) => {
                        let order = paint_key(self.doc, n, copy);
                        let group = overlap_group(self.doc, n);
                        let bounds = region.bounding_box();
                        self.texts.push(PlacedText { id: n.id, path: path.to_string(), name: label(n), group, order, region, bounds });
                    }
                    Ok(None) => {}
                    // Not compared: an assertion on this rule cannot prove a pass.
                    Err(_) => self.overlap_unmeasured += 1,
                }
            }
        }
        if let Some(frame) = frame {
            let out: Vec<(&str, f64)> = out.into_iter().filter(|(_, d)| *d > EDGE_SLACK).collect();
            if !out.is_empty() {
                let shown: Vec<String> = out.iter().map(|(side, d)| format!("{d:.0}px past the {side}")).collect();
                let sides: Map<String, Value> = out.iter().map(|(side, d)| ((*side).to_string(), json!(d))).collect();
                self.push_details(
                    "layout.text-outside",
                    n.id,
                    path,
                    format!("Text runs out of the frame \"{}\": {} edge", label(frame), shown.join(", ")),
                    None,
                    Some(json!({"frame": frame.id, "sides": sides})),
                );
            }
        }
    }

    /// Pairs of text layers in the same top-level frame (or loose on the same page) whose drawn
    /// lines overlap, reported on the one drawn on top, once a pair however many repeated copies
    /// of them meet (a text's copies meeting each other aside). Sorted by top edge, each text only
    /// meets those that start above its bottom.
    fn check_overlaps(&mut self) {
        let mut texts = std::mem::take(&mut self.texts);
        texts.sort_by(|a, b| a.group.cmp(&b.group).then(a.bounds.y0.total_cmp(&b.bounds.y0)));
        let (mut found, mut tested) = (0, 0);
        let mut reported = BTreeSet::new();
        for (i, a) in texts.iter().enumerate() {
            for b in &texts[i + 1..] {
                if b.group != a.group || b.bounds.y0 >= a.bounds.y1 - EDGE_SLACK {
                    break;
                }
                if a.id == b.id
                    || reported.contains(&(a.id.min(b.id), a.id.max(b.id)))
                    || a.bounds.x1.min(b.bounds.x1) - a.bounds.x0.max(b.bounds.x0) <= EDGE_SLACK
                {
                    continue;
                }
                if found >= MAX_OVERLAP_FINDINGS || tested >= MAX_OVERLAP_TESTS {
                    // The rest were not compared: an assertion on this rule cannot prove a pass.
                    self.overlap_unmeasured += texts.len() - i;
                    return;
                }
                tested += 1;
                // Where their glyphs show, glyph by glyph: leading, the gaps between words, the blank
                // beside a short line, or between rotated lines, is no overlap.
                let Ok(shared) = figcraft_pathops::boolean_step(&a.region, &b.region, BoolOp::Intersect) else {
                    self.overlap_unmeasured += 1;
                    continue;
                };
                let shared = shared.bounding_box();
                let (width, height) = (shared.width(), shared.height());
                if !(width > EDGE_SLACK && height > EDGE_SLACK) {
                    continue;
                }
                found += 1;
                reported.insert((a.id.min(b.id), a.id.max(b.id)));
                let (upper, lower) = if b.order > a.order { (b, a) } else { (a, b) };
                self.push_details(
                    "layout.text-overlap",
                    upper.id,
                    &upper.path,
                    format!("Overlaps the text \"{}\" by {width:.0}×{height:.0}px", lower.name),
                    None,
                    Some(json!({"other": lower.id, "otherPath": lower.path, "width": width, "height": height})),
                );
            }
        }
    }

    /// WCAG contrast for single-colour text, in the run's variable modes when any were given.
    fn check_contrast(&mut self, n: &Node, t: &TextData, path: &str, size: f64, weight: u16, mixed_fills: bool) {
        if mixed_fills {
            return;
        }
        let (fg, bg) = if self.settings.modes.is_empty() {
            (text_color(n, t), backdrop(self.doc, n))
        } else {
            (text_color_in(self.doc, n, t, &self.settings.modes), backdrop_in(self.doc, n, Some(&self.settings.modes)))
        };
        let (Some(fg), Some(bg)) = (fg, bg) else { return };
        let ratio = fg.contrast(bg);
        if !ratio.is_finite() {
            return;
        }
        let need = super::contrast::needed(Some(super::contrast::large_text(size, weight)), false);
        if ratio >= need {
            return;
        }
        let mode_note = if self.settings.mode_labels.is_empty() { String::new() } else { format!(" in {}", self.settings.mode_note()) };
        let mut details = json!({"ratio": ratio, "needed": need, "foreground": fg.to_hex(), "background": bg.to_hex()});
        if !self.settings.mode_labels.is_empty()
            && let Some(o) = details.as_object_mut()
        {
            o.insert("modes".into(), json!(self.settings.mode_labels));
        }
        self.push_details(
            "color.contrast",
            n.id,
            path,
            format!("Contrast {ratio:.2}:1, needs {need:.2}:1 ({} on {}){mode_note}", fg.to_hex(), bg.to_hex()),
            None,
            Some(details),
        );
        if !self.settings.modes.is_empty() {
            self.not_fixable(" (read in the chosen variable modes)", "modes");
        } else if n.styles.fill.is_some() || n.bound.keys().any(|k| k.starts_with("fills/")) {
            self.not_fixable(" (bound to a style or variable)", "bound");
        }
    }

    fn check_tokens(&mut self, n: &Node, path: &str) {
        if self.tokens.is_empty() || !n.var_modes.is_empty() {
            return;
        }
        // Colours: a solid paint that is exactly a colour variable's default value, unbound and
        // not styled, is a hardcoded token.
        let mut hits: Vec<(&str, String, String)> = Vec::new();
        let is_text = matches!(&n.kind, NodeKind::Text(_));
        let fills: &[Paint] = match &n.kind {
            NodeKind::Text(t) => t.style.fills.as_deref().unwrap_or(&n.fills),
            _ => &n.fills,
        };
        if n.styles.fill.is_none() {
            for (i, p) in fills.iter().enumerate() {
                if !p.visible || paint_binding_key(n, true, i).is_some() {
                    continue;
                }
                let Some(c) = p.solid_color() else { continue };
                if let Some(tok) = self.tokens.color(c) {
                    hits.push((if is_text { "text" } else { "fill" }, c.to_hex(), tok.name.clone()));
                }
            }
        }
        if n.styles.stroke.is_none() {
            for (i, p) in n.strokes.iter().enumerate() {
                if !p.visible || paint_binding_key(n, false, i).is_some() {
                    continue;
                }
                let Some(c) = p.solid_color() else { continue };
                if let Some(tok) = self.tokens.color(c) {
                    hits.push(("stroke", c.to_hex(), tok.name.clone()));
                }
            }
        }
        if !hits.is_empty() {
            hits.sort();
            hits.dedup();
            let shown: Vec<String> = hits.iter().map(|(kind, hex, token)| format!("{kind} #{hex} = \"{token}\"")).collect();
            let details: Vec<Value> =
                hits.iter().map(|(kind, hex, token)| json!({"kind": kind, "color": format!("#{hex}"), "token": token})).collect();
            self.push_details(
                "token.hardcoded-color",
                n.id,
                path,
                format!("Matches a variable but is not bound: {}", shown.join(", ")),
                None,
                Some(json!({"hits": details})),
            );
        }

        // Numbers: spacing, radii, a text size and opacity.
        let mut hits: Vec<(String, f64, String)> = Vec::new();
        {
            let mut check = |value: f64, field: &str| {
                if value.is_finite()
                    && value > 0.01
                    && let Some(tok) = self.tokens.number(value)
                {
                    hits.push((field.to_string(), value, tok.name.clone()));
                }
            };
            if let Some(al) = &n.layout {
                if al.mode != LayoutMode::Grid && !n.bound.contains_key("gap") {
                    check(al.gap, "gap");
                }
                if al.wrap && !n.bound.contains_key("crossGap") {
                    check(al.cross_gap, "crossGap");
                }
                let keys = ["paddingTop", "paddingRight", "paddingBottom", "paddingLeft"];
                for (i, key) in keys.iter().enumerate() {
                    if !n.bound.contains_key(*key)
                        && let Some(v) = al.padding.get(i).copied()
                    {
                        check(v, key);
                    }
                }
            }
            if !["cornerRadius", "topLeftRadius", "topRightRadius", "bottomRightRadius", "bottomLeftRadius"].iter().any(|k| n.bound.contains_key(*k))
            {
                for r in n.corners.radii {
                    check(r, "cornerRadius");
                }
            }
            if let NodeKind::Text(t) = &n.kind {
                let styled = n.styles.text.is_some() || t.style.style_id.is_some() || t.runs.iter().any(|r| r.style.style_id.is_some());
                if !styled && !n.bound.contains_key("fontSize") {
                    check(t.style.font_size, "fontSize");
                }
            }
            if n.opacity < 0.99 && !n.bound.contains_key("opacity") {
                check(f64::from(n.opacity), "opacity");
            }
        }
        if !hits.is_empty() {
            hits.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
            hits.dedup_by(|a, b| a.0 == b.0 && (a.1 - b.1).abs() <= 1e-6);
            let shown: Vec<String> = hits.iter().map(|(field, value, token)| format!("{field} {value} = \"{token}\"")).collect();
            let details: Vec<Value> = hits.iter().map(|(field, value, token)| json!({"field": field, "value": value, "token": token})).collect();
            self.push_details(
                "token.hardcoded-number",
                n.id,
                path,
                format!("Matches a variable but is not bound: {}", shown.join(", ")),
                None,
                Some(json!({"hits": details})),
            );
        }
    }

    fn scope_rules(&mut self, anchor: Option<NodeId>, path: &str, scope: &str) {
        let Some(node) = anchor else { return };
        if self.text_nodes >= 8 {
            if self.sizes.len() > 5 {
                let sizes: Vec<String> = self.sizes.iter().map(|v| trim_half(*v)).collect();
                self.push_details(
                    "type.sizes",
                    node,
                    path,
                    format!("{} font sizes in this {scope}: {}", sizes.len(), sizes.join(", ")),
                    None,
                    Some(json!({"sizes": sizes, "count": sizes.len()})),
                );
            }
            if self.families.len() > 2 {
                let families: Vec<&str> = self.families.iter().map(String::as_str).collect();
                self.push_details(
                    "type.families",
                    node,
                    path,
                    format!("{} font families in this {scope}: {}", families.len(), families.join(", ")),
                    None,
                    Some(json!({"families": families, "count": families.len()})),
                );
            }
        }
        if self.visited >= 20 && self.shadowed > 5 && self.shadowed * 5 > self.visited {
            self.push_details(
                "detail.shadow-count",
                node,
                path,
                format!("{} of {} layers carry a shadow or blur", self.shadowed, self.visited),
                None,
                Some(json!({"shadowed": self.shadowed, "nodes": self.visited})),
            );
        }
        if self.accents.len() > 2 {
            let colors: Vec<String> = self.accents.keys().take(6).map(|c| format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])).collect();
            self.push_details(
                "color.accents",
                node,
                path,
                format!("{} accent colours in this {scope}: {} (keep two)", self.accents.len(), colors.join(", ")),
                None,
                Some(json!({"count": self.accents.len(), "colors": colors})),
            );
        }
    }

    fn push(&mut self, id: &'static str, node: NodeId, path: &str, message: String, suggestion: Option<Value>) {
        self.push_details(id, node, path, message, suggestion, None);
    }

    /// A finding whose message has values, with those values in `details` too.
    fn push_details(&mut self, id: &'static str, node: NodeId, path: &str, message: String, suggestion: Option<Value>, details: Option<Value>) {
        let Some(r) = rule(id) else { return };
        self.findings.push(Finding {
            rule: r.id,
            severity: r.severity,
            node,
            path: path.to_string(),
            message,
            fixable: r.fixable,
            suggestion,
            details,
            reason: None,
        });
    }

    /// Mark the finding just pushed as not auto-fixable, with the reason in its message and as a
    /// machine code for the window (`"bound"`: owned by a variable or style; `"modes"`: read in
    /// the chosen variable modes).
    fn not_fixable(&mut self, note: &str, reason: &'static str) {
        if let Some(f) = self.findings.last_mut() {
            f.fixable = false;
            f.message.push_str(note);
            f.reason = Some(reason);
        }
    }
}

/// The layer's name, or a stand-in when it has none; long names are cut so paths stay readable.
fn label(n: &Node) -> String {
    let name = n.name.trim();
    if name.is_empty() {
        return format!("{} {}", n.kind.type_name(), n.id.0);
    }
    let mut chars = name.chars();
    let short: String = chars.by_ref().take(60).collect();
    if chars.next().is_some() { format!("{short}…") } else { short }
}

/// The frame a layer sits in, through any groups; `None` on the canvas or in a section.
fn containing_frame<'a>(doc: &'a Document, n: &Node) -> Option<&'a Node> {
    let mut parent = n.parent;
    for _ in 0..256 {
        let p = doc.node(parent?)?;
        match p.kind {
            _ if p.kind.is_frame_like() => return Some(p),
            NodeKind::Group | NodeKind::BooleanOp { .. } => parent = p.parent,
            _ => return None,
        }
    }
    None
}

/// The outermost frame holding `n`, or its page when no frame does: loose text on the canvas, in
/// groups or in sections, is compared with the rest of the page.
fn overlap_group(doc: &Document, n: &Node) -> NodeId {
    let mut group = None;
    let mut parent = n.parent;
    for _ in 0..256 {
        let Some(p) = parent.and_then(|id| doc.node(id)) else { break };
        if p.is_page() {
            return group.unwrap_or(p.id);
        }
        if p.kind.is_frame_like() {
            group = Some(p.id);
        }
        parent = p.parent;
    }
    group.unwrap_or(n.id)
}

/// Whether `n` does not render: it or a layer above it (also above the audited layers) is
/// invisible, a section that hides its contents, a mask that does not show itself, or a boolean
/// group, which draws its combined shape instead of its operands.
fn not_drawn(doc: &Document, n: &Node) -> bool {
    let mut node = Some(n);
    for _ in 0..256 {
        let Some(p) = node else { return false };
        if !p.visible || p.opacity <= 0.001 || p.hides_contents() || p.is_mask && !p.show_mask || matches!(p.kind, NodeKind::BooleanOp { .. }) {
            return true;
        }
        node = p.parent.and_then(|id| doc.node(id));
    }
    false
}

/// Where `n` paints on its page: its place in each parent's paint order (`reverseZ` and mask runs
/// as the renderer paints them), from the page down, each after which of the parent's repeated
/// copies of its children holds it (see [`repeat_copies`]). Of two layers, the greater key is on top.
fn paint_key(doc: &Document, n: &Node, copy: &[(figcraft_geom::Affine, usize)]) -> Vec<usize> {
    let mut key = Vec::new();
    let mut child = n;
    for k in 0..256 {
        let Some(p) = child.parent.and_then(|id| doc.node(id)) else { break };
        let index = p.children.iter().position(|c| *c == child.id);
        key.push(doc.paint_runs(p).into_iter().flatten().position(|i| Some(i) == index).unwrap_or(0));
        key.push(copy.get(k).map_or(0, |c| c.1));
        if p.is_page() {
            break;
        }
        child = p;
    }
    key.reverse();
    key
}

/// Each copy of `n` that the repeated groups round it draw, in drawing order, at most `limit`.
/// A copy holds, for each layer above `n` (0: its parent), the page map that moves what that
/// layer draws inside it from where the document places it to the copy, and which of that
/// layer's copies of its children it is in. Outside repeats: one copy, all identities. With
/// `top`, only the repeats of the layers up to and including it (none when `n` is `top`).
fn repeat_copies(doc: &Document, n: &Node, top: Option<NodeId>, limit: usize) -> Vec<Vec<(figcraft_geom::Affine, usize)>> {
    let above = layers_above(doc, n, top);
    let mut copies = vec![Vec::with_capacity(above.len())];
    // Outermost first, each layer's maps inside the ones around it, as the renderer nests them.
    for p in above.iter().rev() {
        let maps = repeat_maps(doc, p);
        copies = copies
            .into_iter()
            .flat_map(|c: Vec<_>| {
                let outer = c.last().map_or(figcraft_geom::Affine::IDENTITY, |l: &(figcraft_geom::Affine, usize)| l.0);
                maps.iter().enumerate().map(move |(i, m)| {
                    let mut c = c.clone();
                    c.push((outer * *m, i));
                    c
                })
            })
            .take(limit)
            .collect();
    }
    for c in &mut copies {
        c.reverse();
    }
    copies
}

/// The layers above `n`, its parent first, up to the page or `top` (none when `n` is `top`).
fn layers_above<'a>(doc: &'a Document, n: &Node, top: Option<NodeId>) -> Vec<&'a Node> {
    let mut above = Vec::new();
    let mut parent = if top == Some(n.id) { None } else { n.parent };
    while let Some(p) = parent.and_then(|id| doc.node(id)).filter(|_| above.len() < 256) {
        above.push(p);
        parent = if p.is_page() || top == Some(p.id) { None } else { p.parent };
    }
    above
}

/// The page maps of each copy `p` draws of its children (one identity outside repeats).
fn repeat_maps(doc: &Document, p: &Node) -> Vec<figcraft_geom::Affine> {
    let world = doc.world_transform(p.id);
    let mut maps = Vec::new();
    // A layer squashed flat draws nothing to move.
    let flat = !world.determinant().is_normal();
    figcraft_doc::each_repeat(doc, p, |t| maps.push(if flat { figcraft_geom::Affine::IDENTITY } else { world * t * world.inverse() }));
    maps
}

/// The visible mask that masks `child` of `parent`: the nearest mask below it (a hidden one masks
/// nothing, and a mask is never masked by the one before it).
fn mask_over<'a>(doc: &'a Document, parent: &Node, child: &Node) -> Option<&'a Node> {
    if child.is_mask {
        return None;
    }
    let below = parent.children.iter().position(|c| *c == child.id).and_then(|i| parent.children.get(..i))?;
    below.iter().rev().filter_map(|c| doc.node(*c)).find(|c| c.is_mask).filter(|m| m.visible)
}

/// Whether paint `p` leaves any alpha.
fn paints(p: &Paint) -> bool {
    p.visible
        && p.opacity > 0.0
        && match &p.kind {
            PaintKind::Solid { color } => color.a > 0.0,
            PaintKind::Gradient(g) => g.stops.iter().any(|s| s.color.a > 0.0),
            PaintKind::Image(_) | PaintKind::Pattern(_) => true,
        }
}

/// Where the text in `m`'s subtree paints around its glyphs, in page coordinates: the renderer's
/// paint bounds take in glyphs past a text box, but not the stroke and effects drawn around them.
/// Every copy the repeated groups in `m` (and `m` itself) draw counts: each layer's copies of the
/// bounds inside it, so the cost is the sum of the repeats, not their product.
fn text_ink_reach(doc: &Document, m: &Node) -> Option<figcraft_geom::Rect> {
    doc.subtree(m.id)
        .into_iter()
        .filter_map(|id| doc.node(id))
        .filter(|n| n.visible && matches!(n.kind, NodeKind::Text(_)))
        .filter_map(|n| {
            let (l, dy) = figcraft_text::layout_node(n)?;
            let ink = (l.ink_bounds()? + figcraft_geom::Vec2::new(0.0, dy)).inflate(n.outline_reach(), n.outline_reach());
            let effects = n.effect_paint_reach();
            let placed = figcraft_geom::transform_rect_bbox(doc.world_transform(n.id), ink);
            layers_above(doc, n, Some(m.id))
                .into_iter()
                .try_fold(placed, |r, p| repeat_maps(doc, p).into_iter().map(|t| figcraft_geom::transform_rect_bbox(t, r)).reduce(|a, b| a.union(b)))
                .map(|r| r.inflate(effects, effects))
        })
        .reduce(|a, b| a.union(b))
}

/// What mask `m` lets show, in page coordinates; `None`: nothing. A vector mask shows its outline;
/// an alpha or luminance mask where the renderer draws it with some alpha (or brightness), read
/// from its pixels as rectangles of whole pixels.
fn mask_region(doc: &Document, m: &Node) -> Result<Option<figcraft_geom::BezPath>, figcraft_pathops::PathOpsError> {
    if m.mask_type == figcraft_doc::MaskType::Vector {
        let Some((p, rule)) = figcraft_render::subtree_outline(doc, m, 0) else { return Ok(None) };
        let p = figcraft_pathops::simplify_with_rule(&p, rule == figcraft_render::FillRule::EvenOdd)?;
        return Ok(Some(doc.world_transform(m.id) * p));
    }
    // Drawn without its opacity, so a fully transparent mask is the one case that needs saying.
    // Over all the renderer paints, glyphs past a text box and the stroke round them included.
    let Some(b) = figcraft_render::draw::paint_bounds(doc, m.id).filter(|_| m.opacity > 0.0) else { return Ok(None) };
    let b = text_ink_reach(doc, m).map_or(b, |t| b.union(t)).inflate(1.0, 1.0);
    let scale = (f64::from(MASK_PIXELS) / b.width().max(b.height())).min(2.0);
    let (width, height) = ((b.width() * scale).ceil() as u32, (b.height() * scale).ceil() as u32);
    let view = figcraft_render::View { origin: (b.x0, b.y0), scale, width, height };
    let Some(pix) = figcraft_render::render_alone(doc, m.id, &view, figcraft_render::Alone::Plain, true) else { return Ok(None) };
    // Premultiplied RGBA: a luminance mask shows where any channel is lit, an alpha mask where alpha is.
    let lit = if m.mask_type == figcraft_doc::MaskType::Luminance { 0..3 } else { 3..4 };
    let mut region = figcraft_geom::BezPath::new();
    let mut put = |x0: u32, x1: u32, y0: u32, y1: u32| {
        let at = |x: u32, y: u32| figcraft_geom::Point::new(b.x0 + f64::from(x) / scale, b.y0 + f64::from(y) / scale);
        region.extend(figcraft_geom::Rect::from_points(at(x0, y0), at(x1, y1)).to_path(0.1));
    };
    // Each row's covered runs; a run that continues the one above grows its rectangle down.
    let mut open: Vec<(u32, u32, u32)> = Vec::new();
    for (y, row) in (0..).zip(pix.data().chunks(pix.width() as usize * 4)) {
        let mut runs = Vec::new();
        let mut start = None;
        for (x, p) in (0..).zip(row.chunks_exact(4).chain([&[0u8; 4][..]])) {
            match (p[lit.clone()].iter().any(|c| *c > 0), start) {
                (true, None) => start = Some(x),
                (false, Some(x0)) => {
                    runs.push((x0, x));
                    start = None;
                }
                _ => {}
            }
        }
        let mut next = Vec::with_capacity(runs.len());
        for (x0, x1) in runs {
            match open.iter().position(|o| (o.0, o.1) == (x0, x1)) {
                Some(i) => next.push(open.swap_remove(i)),
                None => next.push((x0, x1, y)),
            }
        }
        for (x0, x1, y0) in std::mem::replace(&mut open, next) {
            put(x0, x1, y0, y);
        }
    }
    for (x0, x1, y0) in open {
        put(x0, x1, y0, pix.height());
    }
    Ok((!region.is_empty()).then_some(region))
}

/// `region` (page coordinates) cut to what shows of `n`: inside the masks over it and its
/// containers, and inside the outline of every frame round it that clips (rounded corners and
/// rotation included); `None` when too little shows. `copy`: the repeated copy of `n` that
/// `region` is drawn by (see [`repeat_copies`]), whose masks and frames move with it. `masks`
/// keeps what each mask shows where the document places it.
fn shown_part(
    doc: &Document,
    n: &Node,
    mut region: figcraft_geom::BezPath,
    copy: &[(figcraft_geom::Affine, usize)],
    masks: &mut BTreeMap<NodeId, Option<figcraft_geom::BezPath>>,
) -> Result<Option<figcraft_geom::BezPath>, figcraft_pathops::PathOpsError> {
    let at = |k: usize| copy.get(k).map_or(figcraft_geom::Affine::IDENTITY, |c| c.0);
    let mut child = n;
    for k in 0..256 {
        let Some(p) = child.parent.and_then(|id| doc.node(id)) else { break };
        if let Some(mask) = mask_over(doc, p, child) {
            let shows = match masks.entry(mask.id) {
                std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::btree_map::Entry::Vacant(e) => e.insert(mask_region(doc, mask)?),
            };
            let Some(shows) = shows else { return Ok(None) };
            // The mask is one of `p`'s children, drawn in the same copy as `child`.
            region = figcraft_pathops::boolean_step(&region, &(at(k) * &*shows), BoolOp::Intersect)?;
        }
        if p.is_page() {
            break;
        }
        // Only frame-like layers clip in the renderer, whatever a section's flag says.
        if p.clip && p.kind.is_frame_like() {
            let outline = figcraft_doc::geometry::shape_path(p).unwrap_or_else(|| p.local_rect().to_path(0.1));
            region = figcraft_pathops::boolean_step(&region, &(at(k + 1) * doc.world_transform(p.id) * outline), BoolOp::Intersect)?;
        }
        child = p;
    }
    let b = region.bounding_box();
    Ok((b.width() > EDGE_SLACK && b.height() > EDGE_SLACK).then_some(region))
}

/// Whether some of `region` (page coordinates) shows in `parent`, right above its first `below` layers:
/// inside the mask over that place and all that [`shown_part`] cuts it to. True when that can't be told.
pub(crate) fn shows_above(doc: &Document, parent: &Node, below: usize, mut region: figcraft_geom::BezPath) -> bool {
    let layers = parent.children.get(..below).unwrap_or(&parent.children);
    let mask = layers.iter().rev().filter_map(|c| doc.node(*c)).find(|c| c.is_mask).filter(|m| m.visible);
    let mut limits: Vec<_> = mask.map(|m| mask_region(doc, m)).into_iter().collect();
    if parent.clip && parent.kind.is_frame_like() {
        let outline = figcraft_doc::geometry::shape_path(parent).unwrap_or_else(|| parent.local_rect().to_path(0.1));
        limits.push(Ok(Some(doc.world_transform(parent.id) * outline)));
    }
    for limit in limits {
        let Ok(limit) = limit else { return true };
        let Some(limit) = limit else { return false };
        let Ok(rest) = figcraft_pathops::boolean_step(&region, &limit, BoolOp::Intersect) else { return true };
        region = rest;
    }
    shown_part(doc, parent, region, &[], &mut BTreeMap::new()).map_or(true, |shown| shown.is_some())
}

/// The boxes a text layer draws in its own coordinates, as laid out and aligned in its box: each
/// painted glyph's outline bounds on its own, so the gaps between words stay clear (a colour glyph
/// draws its own ink, by its advance and line when it has no outline), and its painted decorations.
/// A run's glyphs paint when its fills (the layer's, when it has none of its own) leave any alpha.
/// A painted stroke adds each piece of the area the renderer strokes, one style's glyphs and
/// decorations at a time (a brush's stamps run on across the whole style). Its box only when it
/// does not lay out at all.
fn drawn_text_rects(n: &Node) -> Vec<figcraft_geom::Rect> {
    let Some((l, dy)) = figcraft_text::layout_node(n) else { return vec![n.local_rect()] };
    let painted = |style: usize| l.styles.get(style).and_then(|s| s.fills.as_ref()).unwrap_or(&n.fills).iter().any(paints);
    let mut rects = Vec::new();
    for line in &l.lines {
        for g in l.glyphs.get(line.glyph_start..line.glyph_end).unwrap_or(&[]) {
            let b = g.path().bounding_box();
            let ink = g.face.has_color() && (b.area() <= 0.0 || g.face.color_layers(g.gid).is_some());
            if b.area() > 0.0 && (ink || painted(g.style)) {
                rects.push(b);
            } else if ink {
                let advance = figcraft_geom::Rect::new(g.x, line.top, g.x + g.advance, line.top + line.height);
                rects.push(figcraft_geom::transform_rect_bbox(g.warp, advance));
            }
        }
    }
    rects.extend(l.decorations.iter().filter(|d| painted(d.style)).map(|d| d.rect));
    if n.has_visible_stroke() && n.strokes.iter().any(paints) {
        for glyphs in figcraft_render::draw::text_style_paths(&l).values() {
            let area = figcraft_render::draw::stroke_area(n, glyphs, true);
            rects.extend(figcraft_geom::split_subpaths(&area).iter().map(|p| p.bounding_box()).filter(|b| b.area() > 0.0));
        }
    }
    rects.into_iter().map(|r| r + figcraft_geom::Vec2::new(0.0, dy)).collect()
}

/// A colour that reads as an accent: enough chroma to be a hue rather than a neutral, and neither
/// near-black nor near-white.
fn accent_rgba(c: Color) -> Option<[u8; 4]> {
    if !c.a.is_finite() || c.a < 0.5 {
        return None;
    }
    let max = c.r.max(c.g).max(c.b);
    let min = c.r.min(c.g).min(c.b);
    (max - min >= 0.18 && max >= 0.2 && min <= 0.88).then(|| c.to_rgba8())
}

fn has_stroke(n: &Node) -> bool {
    n.stroke.weight > 0.01 || n.stroke.sides.is_some_and(|s| s.iter().any(|w| *w > 0.01))
}

/// Whether a stroke reads as a strong border rather than a hairline: its colour blended over what
/// is behind it, compared with that backdrop. With no known backdrop, the paint's alpha decides.
fn border_is_strong(doc: &Document, n: &Node) -> bool {
    let Some(p) = n.strokes.iter().rev().find(|p| p.visible) else { return false };
    if p.blend != BlendMode::Normal {
        return false;
    }
    let Some(c) = p.solid_color() else { return p.opacity > 0.12 };
    // An inside stroke sits on the layer's own fill; centre and outside strokes sit on what is
    // behind it. Default strokes are inside, so a border on a dark panel is judged on that panel.
    let own = (n.stroke.align == StrokeAlign::Inside).then(|| opaque_paint(solid_fill(n), n)).flatten();
    let stands_out = |bg: Color| blend(c, bg).contrast(bg) > 1.5;
    match own.or_else(|| behind_in(doc, n, None)) {
        Some(Behind::Known(bg)) => stands_out(bg),
        // A hairline close to every colour of the gradient under it is as quiet as on a solid.
        Some(Behind::Ramp(colors)) => colors.into_iter().any(stands_out),
        Some(Behind::Unknown) | None => c.a > 0.12,
    }
}

/// `fg` composited over an opaque `bg` by its alpha.
pub(super) fn blend(fg: Color, bg: Color) -> Color {
    let a = fg.a;
    Color::new(fg.r * a + bg.r * (1.0 - a), fg.g * a + bg.g * (1.0 - a), fg.b * a + bg.b * (1.0 - a), 1.0)
}

/// How far apart on the colour wheel the stops of a gradient can be, in degrees, and still read
/// as one colour lit unevenly.
const ONE_HUE_DEGREES: f32 = 30.0;
/// Below this chroma a stop is a white, grey or black: it has no hue to wash from.
const NEUTRAL_CHROMA: f32 = 0.06;

/// Whether the coloured stops of a gradient need more than [`ONE_HUE_DEGREES`] of the wheel.
fn changes_hue(g: &Gradient) -> bool {
    let mut hues: Vec<f32> = g.stops.iter().filter(|s| chroma(s.color) >= NEUTRAL_CHROMA).map(|s| Hsb::from_color(s.color).h).collect();
    hues.sort_by(f32::total_cmp);
    let (Some(first), Some(last)) = (hues.first(), hues.last()) else { return false };
    // The smallest arc holding every hue is the circle less the widest empty stretch.
    let widest_gap = hues.windows(2).map(|w| w[1] - w[0]).fold(first + 360.0 - last, f32::max);
    360.0 - widest_gap > ONE_HUE_DEGREES
}

fn chroma(c: Color) -> f32 {
    let [r, g, b, _] = c.to_rgba8();
    let (max, min) = (r.max(g).max(b) as f32, r.min(g).min(b) as f32);
    (max - min) / 255.0
}

/// A shadow with no offset and a large blur: it lights the layer instead of giving it depth.
pub(crate) fn is_glow(e: &Effect) -> bool {
    if !e.visible {
        return false;
    }
    match &e.kind {
        EffectKind::DropShadow(s) | EffectKind::InnerShadow(s) => {
            s.offset.0.abs() <= 1.0 && s.offset.1.abs() <= 1.0 && s.radius >= 8.0 && s.color.a > 0.05
        }
        _ => false,
    }
}

/// A shadow whose colour carries a visible hue.
pub(crate) fn is_colored_shadow(s: &Shadow) -> bool {
    chroma(s.color) > 0.12 && s.color.a > 0.05
}

/// The topmost visible solid paint, if it is opaque enough to know what shows through it.
fn solid_fill(n: &Node) -> Option<Color> {
    let p = n.fills.iter().rev().find(|p| p.visible)?;
    // A blend mode changes what the colour looks like over what is behind it; do not guess.
    if !matches!(n.blend, BlendMode::Normal | BlendMode::PassThrough) || p.blend != BlendMode::Normal || p.opacity < 0.95 {
        return None;
    }
    match &p.kind {
        PaintKind::Solid { color } if color.a >= 0.95 => Some(*color),
        _ => None,
    }
}

/// The colour a text layer's characters show in, when it is a single opaque solid paint.
pub(crate) fn text_color(n: &Node, t: &TextData) -> Option<Color> {
    let paints = t.style.fills.as_deref().unwrap_or(&n.fills);
    let p = paints.iter().rev().find(|p| p.visible)?;
    if p.blend != BlendMode::Normal {
        return None;
    }
    if p.opacity < 0.95 {
        return None;
    }
    match &p.kind {
        PaintKind::Solid { color } if color.a >= 0.95 => Some(*color),
        _ => None,
    }
}

/// `base`, resolved in the layer's variable modes (with `overrides` on top) when the paint's colour
/// is bound to a colour variable.
fn bound_color(doc: &Document, n: &Node, fills: bool, index: usize, base: Color, overrides: &BTreeMap<CollectionId, ModeId>) -> Color {
    let Some(key) = paint_binding_key(n, fills, index) else { return base };
    let Some(id) = n.bound.get(key) else { return base };
    let mut modes = doc.modes_for(n.id);
    modes.extend(overrides.iter().map(|(c, m)| (c.clone(), m.clone())));
    match doc.variables.resolve(id, &modes) {
        Some(VariableValue::Color(c)) => c,
        _ => base,
    }
}

/// [`solid_fill`], with bound colours resolved in `overrides` (the layer's own modes first).
fn solid_fill_in(doc: &Document, n: &Node, overrides: &BTreeMap<CollectionId, ModeId>) -> Option<Color> {
    let index = n.fills.iter().rposition(|p| p.visible)?;
    let p = n.fills.get(index)?;
    if !matches!(n.blend, BlendMode::Normal | BlendMode::PassThrough) || p.blend != BlendMode::Normal || p.opacity < 0.95 {
        return None;
    }
    let PaintKind::Solid { color } = &p.kind else { return None };
    if color.a < 0.95 {
        return None;
    }
    let color = bound_color(doc, n, true, index, *color, overrides);
    (color.a >= 0.95).then_some(color)
}

/// [`text_color`], with bound colours resolved in `overrides`.
fn text_color_in(doc: &Document, n: &Node, t: &TextData, overrides: &BTreeMap<CollectionId, ModeId>) -> Option<Color> {
    let paints = t.style.fills.as_deref().unwrap_or(&n.fills);
    let (index, p) = paints.iter().enumerate().rev().find(|(_, p)| p.visible)?;
    if p.blend != BlendMode::Normal || p.opacity < 0.95 {
        return None;
    }
    let PaintKind::Solid { color } = &p.kind else { return None };
    if color.a < 0.95 {
        return None;
    }
    let color = bound_color(doc, n, true, index, *color, overrides);
    (color.a >= 0.95).then_some(color)
}

/// What lies directly behind a layer, or why it cannot be sampled.
enum Behind {
    Known(Color),
    /// An opaque gradient, as the colours of its stops.
    Ramp(Vec<Color>),
    /// An image, translucency or partial cover: the audit does not guess.
    Unknown,
}

/// What `n`'s own fill puts under its content: its `solid` colour, else an opaque gradient.
fn opaque_paint(solid: Option<Color>, n: &Node) -> Option<Behind> {
    if let Some(c) = solid {
        return Some(Behind::Known(c));
    }
    let p = n.fills.iter().rev().find(|p| p.visible)?;
    if !matches!(n.blend, BlendMode::Normal | BlendMode::PassThrough) || p.blend != BlendMode::Normal || p.opacity < 0.95 {
        return None;
    }
    let PaintKind::Gradient(g) = &p.kind else { return None };
    (!g.stops.is_empty() && g.stops.iter().all(|s| s.color.a >= 0.95)).then(|| Behind::Ramp(g.stops.iter().map(|s| s.color).collect()))
}

/// The first opaque solid behind a layer. At each ancestor level, look at the siblings painted
/// below it (z-order, `reverse_z` respected) for the topmost one that covers it, then at that
/// ancestor's own fill. The old version only walked ancestors, so white text on a dark rectangle
/// sibling was compared with the page behind both and reported as unreadable.
pub(crate) fn backdrop(doc: &Document, n: &Node) -> Option<Color> {
    backdrop_in(doc, n, None)
}

/// [`backdrop`], resolving bound colours in `overrides` when given.
fn backdrop_in(doc: &Document, n: &Node, overrides: Option<&BTreeMap<CollectionId, ModeId>>) -> Option<Color> {
    match behind_in(doc, n, overrides)? {
        Behind::Known(c) => Some(c),
        Behind::Ramp(_) | Behind::Unknown => None,
    }
}

/// What is painted under a layer, when anything is.
fn behind_in(doc: &Document, n: &Node, overrides: Option<&BTreeMap<CollectionId, ModeId>>) -> Option<Behind> {
    let target = doc.world_bounds(n.id)?;
    let mut current = n.id;
    for _ in 0..256 {
        let node = doc.node(current)?;
        let parent_id = node.parent?;
        let parent = doc.node(parent_id)?;
        if parent.opacity < 0.99 {
            return None;
        }
        if let Some(behind) = sibling_behind(doc, parent, current, target, overrides) {
            return Some(behind);
        }
        if let NodeKind::Page { background, .. } = &parent.kind {
            return (background.a >= 0.95).then_some(Behind::Known(*background));
        }
        if parent.fills.iter().any(|p| p.visible) {
            let solid = match overrides {
                Some(modes) => solid_fill_in(doc, parent, modes),
                None => solid_fill(parent),
            };
            return opaque_paint(solid, parent);
        }
        current = parent_id;
    }
    None
}

/// The topmost sibling painted below `current` that covers `target`, if it has visible paint.
fn sibling_behind(
    doc: &Document,
    parent: &Node,
    current: NodeId,
    target: figcraft_geom::Rect,
    overrides: Option<&BTreeMap<CollectionId, ModeId>>,
) -> Option<Behind> {
    let index = parent.children.iter().position(|c| *c == current)?;
    let reverse = parent.layout.as_ref().is_some_and(|l| l.reverse_z);
    // Last child on top: siblings before `index` are below it. First on top: siblings after are.
    let total = if reverse { parent.children.len().saturating_sub(index + 1) } else { index };
    let order: Box<dyn Iterator<Item = usize>> = if reverse { Box::new(index + 1..parent.children.len()) } else { Box::new((0..index).rev()) };
    for i in order.take(MAX_BACKDROP_SCAN) {
        let Some(sibling) = parent.children.get(i).and_then(|id| doc.node(*id)) else { continue };
        if let Some(behind) = paint_behind(doc, sibling, target, 1, overrides) {
            return Some(behind);
        }
    }
    // Past the cap the topmost paint is unknown, not the page behind the container.
    (total > MAX_BACKDROP_SCAN).then_some(Behind::Unknown)
}

/// The topmost paint a layer (and what it contains) puts under `target`: its children first (they
/// paint above its fill), then its own fill. Text and lines paint glyphs or a stroke, not a
/// background; a container without a fill is entered so a background rectangle inside a group is
/// found too. Clipped children outside the frame are left out.
fn paint_behind(
    doc: &Document,
    node: &Node,
    target: figcraft_geom::Rect,
    depth: usize,
    overrides: Option<&BTreeMap<CollectionId, ModeId>>,
) -> Option<Behind> {
    if depth > 64 || !node.visible {
        return None;
    }
    let bounds = doc.world_bounds(node.id);
    let clipped_away = node.clip && bounds.is_some_and(|b| !contains(b, target));
    if !clipped_away {
        let reverse = node.layout.as_ref().is_some_and(|l| l.reverse_z);
        let order: Box<dyn Iterator<Item = usize>> =
            if reverse { Box::new(0..node.children.len()) } else { Box::new((0..node.children.len()).rev()) };
        for i in order.take(MAX_BACKDROP_SCAN) {
            let Some(child) = node.children.get(i).and_then(|id| doc.node(*id)) else { continue };
            if let Some(behind) = paint_behind(doc, child, target, depth + 1, overrides) {
                return Some(behind);
            }
        }
        if node.children.len() > MAX_BACKDROP_SCAN {
            return Some(Behind::Unknown);
        }
    }
    if matches!(&node.kind, NodeKind::Text(_) | NodeKind::Line) || !node.fills.iter().any(|p| p.visible) {
        return None;
    }
    let b = bounds?;
    if !overlaps(b, target) {
        return None;
    }
    if !contains(b, target) || node.opacity < 0.99 {
        return Some(Behind::Unknown);
    }
    let color = match overrides {
        Some(modes) => solid_fill_in(doc, node, modes),
        None => solid_fill(node),
    };
    Some(opaque_paint(color, node).unwrap_or(Behind::Unknown))
}

fn overlaps(b: figcraft_geom::Rect, target: figcraft_geom::Rect) -> bool {
    b.x0 < target.x1 && target.x0 < b.x1 && b.y0 < target.y1 && target.y0 < b.y1
}

fn contains(b: figcraft_geom::Rect, target: figcraft_geom::Rect) -> bool {
    b.x0 <= target.x0 && b.y0 <= target.y0 && b.x1 >= target.x1 && b.y1 >= target.y1
}

fn count_size(sizes: &mut BTreeSet<i64>, size: f64) {
    if size.is_finite() && size > 0.0 {
        sizes.insert((size * 2.0).round() as i64);
    }
}

fn trim_half(v: i64) -> String {
    let n = v as f64 / 2.0;
    if (n - n.round()).abs() < 0.01 { format!("{}", n.round() as i64) } else { format!("{n}") }
}

fn family_key(family: &str) -> String {
    let f = family.trim().to_ascii_lowercase();
    if f.is_empty() { "inter".into() } else { f }
}

fn contains_emoji(s: &str) -> bool {
    s.chars().any(|c| {
        let u = c as u32;
        (0x1F000..=0x1FAFF).contains(&u) || (0x2600..=0x27BF).contains(&u) || matches!(u, 0x2B50 | 0x2B55 | 0x203C | 0x2049)
    })
}

fn short_label_ends_with_period(s: &str) -> bool {
    let s = s.trim_end();
    let body = s.trim_end_matches(['.', '。']).trim_end();
    if body == s || body.is_empty() {
        return false;
    }
    !body.contains('\n') && !body.contains(". ") && body.chars().count() <= 24
}

fn has_hype(s: &str) -> bool {
    let s = s.to_ascii_lowercase();
    ["ai-powered", "supercharge", "revolutioniz", "game-chang", "unleash the"].iter().any(|w| s.contains(w))
}

fn is_default_name(name: &str) -> bool {
    let Some((word, number)) = name.trim().rsplit_once(' ') else { return false };
    const KINDS: [&str; 13] =
        ["Frame", "Rectangle", "Ellipse", "Group", "Text", "Component", "Section", "Vector", "Line", "Polygon", "Star", "Slice", "Boolean"];
    KINDS.contains(&word) && !number.is_empty() && number.chars().all(|c| c.is_ascii_digit())
}
