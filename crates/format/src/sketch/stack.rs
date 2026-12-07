//! Sketch 2025+ stacks (`groupLayout` `MSImmutableFlexGroupLayout`) → REST auto layout.
//!
//! The enums follow the order Sketch's plugin API documents them in (checked against files):
//! direction row, column; justify start, center, end, between, around, evenly; align items start,
//! center, end, stretch, none; stacking order first on top, last on top. Sizing (`horizontalSizing`,
//! `verticalSizing`) is fixed, fit (hug), fill, relative. Sketch lists a stack's first item last
//! (on top in the layer list), so the flow order is the reverse of its `layers`.
//!
//! The older Smart Layout (`groupLayout` `MSImmutableInferredGroupLayout`) keeps no gap or
//! alignment: it has an `axis` (0 horizontal, 1 vertical) and a `layoutAnchor` (0 left or top,
//! 1 middle, 2 right or bottom: where the group grows from) and moves the layers as they change
//! size. It becomes hugging auto layout with the gap, padding and alignment across measured from
//! the saved layers; a layer spanning the whole axis behind the others (a button's background)
//! ignores the layout and follows its pins.

use serde_json::{Map as JsonMap, Value, json};

use super::tree::Cx;

/// Difference in points still taken as the same gap or edge.
const SMART_EPS: f64 = 0.05;

/// Whether `l` is a stack.
pub(crate) fn is_stack(l: &Value) -> bool {
    l.get("groupLayout").and_then(|g| g.get("_class")).and_then(Value::as_str) == Some("MSImmutableFlexGroupLayout")
}

/// Make `node` (the REST node of frame `l`, its children already built in Sketch's order) an auto
/// layout frame when `l` is a stack.
pub(crate) fn apply(l: &Value, node: &mut JsonMap<String, Value>) {
    if !is_stack(l) || !matches!(node.get("type").and_then(Value::as_str), Some("FRAME" | "COMPONENT" | "INSTANCE")) {
        return;
    }
    let Some(g) = l.get("groupLayout") else { return };
    let int = |k: &str| g.get(k).and_then(Value::as_i64).unwrap_or(0);
    let num = |v: &Value, k: &str| v.get(k).and_then(Value::as_f64).filter(|x| x.is_finite()).unwrap_or(0.0).clamp(0.0, 1e5);
    let row = int("flexDirection") == 0;
    node.insert("layoutMode".into(), json!(if row { "HORIZONTAL" } else { "VERTICAL" }));
    node.insert("itemSpacing".into(), json!(num(g, "allGuttersGap")));
    node.insert(
        "primaryAxisAlignItems".into(),
        json!(match int("justifyContent") {
            1 => "CENTER",
            2 => "MAX",
            3 => "SPACE_BETWEEN",
            4 => "SPACE_AROUND",
            5 => "SPACE_EVENLY",
            _ => "MIN",
        }),
    );
    let stretch = int("alignItems") == 3;
    node.insert(
        "counterAxisAlignItems".into(),
        json!(match int("alignItems") {
            1 => "CENTER",
            2 => "MAX",
            _ => "MIN",
        }),
    );
    if g.get("wrappingEnabled").and_then(Value::as_bool) == Some(true) {
        node.insert("layoutWrap".into(), json!("WRAP"));
        node.insert("counterAxisSpacing".into(), json!(num(g, "crossAxisGutterGap")));
    }
    for (k, rest) in
        [("leftPadding", "paddingLeft"), ("topPadding", "paddingTop"), ("rightPadding", "paddingRight"), ("bottomPadding", "paddingBottom")]
    {
        node.insert(rest.into(), json!(num(l, k)));
    }
    node.insert("itemReverseZIndex".into(), json!(int("stackingOrder") == 0));
    node.insert("strokesIncludedInLayout".into(), json!(g.get("bordersAffectLayout").and_then(Value::as_bool) == Some(true)));
    // The stack's own sizing: fit hugs its content.
    let (main, cross) = if row { ("horizontalSizing", "verticalSizing") } else { ("verticalSizing", "horizontalSizing") };
    let mode = |k: &str| if l.get(k).and_then(Value::as_i64) == Some(1) { "AUTO" } else { "FIXED" };
    node.insert("primaryAxisSizingMode".into(), json!(mode(main)));
    node.insert("counterAxisSizingMode".into(), json!(mode(cross)));
    // Items: flow order, sizing, absolute ones.
    // Source layers by id (the first of a repeated id).
    let mut sources: std::collections::BTreeMap<&str, &Value> = std::collections::BTreeMap::new();
    for src in super::tree::layers(l) {
        if let Some(id) = src.get("do_objectID").and_then(Value::as_str) {
            sources.entry(id).or_insert(src);
        }
    }
    if let Some(kids) = node.get_mut("children").and_then(Value::as_array_mut) {
        // Children were built one per source layer, skipped ones aside: match them by id.
        for kid in kids.iter_mut() {
            let Some(src) = kid.get("id").and_then(Value::as_str).and_then(|id| sources.get(id).copied()) else { continue };
            let Some(m) = kid.as_object_mut() else { continue };
            item(src, m, row, stretch);
        }
        kids.reverse();
    }
}

/// An item's place in its stack: absolute, or sized fixed, hugging or filling.
fn item(src: &Value, m: &mut JsonMap<String, Value>, row: bool, stretch: bool) {
    if src.get("flexItem").and_then(|f| f.get("ignoreLayout")).and_then(Value::as_bool) == Some(true) {
        m.insert("layoutPositioning".into(), json!("ABSOLUTE"));
        return;
    }
    let sizing = |k: &str| match src.get(k).and_then(Value::as_i64) {
        Some(1) => "HUG",
        Some(2) => "FILL",
        _ => "FIXED",
    };
    let (mut h, mut v) = (sizing("horizontalSizing"), sizing("verticalSizing"));
    // A stretching stack fills its items across, fixed and hugging ones too.
    if stretch {
        if row {
            v = "FILL";
        } else {
            h = "FILL";
        }
    }
    m.insert("layoutSizingHorizontal".into(), json!(h));
    m.insert("layoutSizingVertical".into(), json!(v));
    let (main, cross) = if row { (h, v) } else { (v, h) };
    if main == "FILL" {
        m.insert("layoutGrow".into(), json!(1));
    }
    if cross == "FILL" {
        m.insert("layoutAlign".into(), json!("STRETCH"));
    }
}

/// How a Smart Layout group maps to auto layout.
pub(crate) struct Smart {
    row: bool,
    gap: f64,
    /// Main axis alignment (from the anchor) and alignment across, as REST values.
    main: &'static str,
    cross: &'static str,
    /// Top, right, bottom, left.
    padding: [f64; 4],
    /// Ids of the layers in the flow, in flow order.
    flow: Vec<String>,
    /// Ids of the layers behind the others that span the whole axis: absolute, on their pins.
    pub backgrounds: Vec<String>,
}

/// One layer's extent along the axis and across it.
struct Span<'a> {
    id: &'a str,
    start: f64,
    end: f64,
    cross_start: f64,
    cross_end: f64,
}

/// Whether `l` has the older Smart Layout.
fn is_smart(l: &Value) -> bool {
    l.get("groupLayout").and_then(|g| g.get("_class")).and_then(Value::as_str) == Some("MSImmutableInferredGroupLayout")
}

/// The auto layout Smart Layout group `l` maps to, when its saved layers fit one: a single gap
/// between them, aligned or centred across, none rotated or masking.
pub(crate) fn smart_plan(l: &Value) -> Option<Smart> {
    if !is_smart(l) {
        return None;
    }
    let g = l.get("groupLayout")?;
    let row = match g.get("axis").and_then(Value::as_i64).unwrap_or(0) {
        0 => true,
        1 => false,
        _ => return None,
    };
    let main = match g.get("layoutAnchor").and_then(Value::as_i64).unwrap_or(0) {
        0 => "MIN",
        1 => "CENTER",
        2 => "MAX",
        _ => return None,
    };
    let (w, h) = super::tree::size(l);
    let (len, across) = if row { (w, h) } else { (h, w) };
    let mut spans = Vec::new();
    for c in super::tree::layers(l) {
        // A mask regroups the layers it clips; they no longer match the flow.
        if c.get("hasClippingMask").and_then(Value::as_bool) == Some(true) {
            return None;
        }
        // Hidden layers take no room, in Sketch as in auto layout.
        if c.get("isVisible").and_then(Value::as_bool) == Some(false) {
            continue;
        }
        if c.get("rotation").and_then(Value::as_f64).is_some_and(|r| r % 360.0 != 0.0) {
            return None;
        }
        let id = c.get("do_objectID").and_then(Value::as_str)?;
        let f = c.get("frame")?;
        let n = |k: &str| f.get(k).and_then(Value::as_f64).filter(|v| v.is_finite());
        let (x, y, cw, ch) = (n("x")?, n("y")?, n("width")?.max(0.0), n("height")?.max(0.0));
        let (start, size, cross_start, cross_size) = if row { (x, cw, y, ch) } else { (y, ch, x, cw) };
        spans.push(Span { id, start, end: start + size, cross_start, cross_end: cross_start + cross_size });
    }
    // Layers covering the whole run of the others lie behind them (backgrounds), not in the flow.
    let lo = spans.iter().map(|s| s.start).fold(f64::INFINITY, f64::min);
    let hi = spans.iter().map(|s| s.end).fold(f64::NEG_INFINITY, f64::max);
    let (mut backgrounds, mut flow): (Vec<Span>, Vec<Span>) =
        spans.into_iter().partition(|s| s.start <= lo + SMART_EPS && s.end >= hi - SMART_EPS && hi - lo > SMART_EPS);
    // A single layer is the flow; several that all span the run can't tell which one is.
    if flow.is_empty() {
        if backgrounds.len() != 1 {
            return None;
        }
        std::mem::swap(&mut backgrounds, &mut flow);
    }
    let saved: Vec<&str> = flow.iter().map(|s| s.id).collect();
    flow.sort_by(|a, b| a.start.total_cmp(&b.start));
    let gaps: Vec<f64> = flow.windows(2).map(|p| p[1].start - p[0].end).collect();
    let gap = gaps.first().copied().unwrap_or(0.0);
    if gaps.iter().any(|g| (g - gap).abs() > SMART_EPS) {
        return None;
    }
    // Overlapping layers keep their stacking only in their saved order.
    if gap < -SMART_EPS && flow.iter().map(|s| s.id).ne(saved.iter().copied()) {
        return None;
    }
    let same = |f: &dyn Fn(&Span) -> f64| flow.iter().all(|s| (f(s) - f(&flow[0])).abs() <= SMART_EPS);
    let cross = if same(&|s| s.cross_start) {
        "MIN"
    } else if same(&|s| (s.cross_start + s.cross_end) / 2.0) {
        "CENTER"
    } else if same(&|s| s.cross_end) {
        "MAX"
    } else {
        return None;
    };
    let first = flow.first()?.start;
    let last = flow.last()?.end;
    let cross_lo = flow.iter().map(|s| s.cross_start).fold(f64::INFINITY, f64::min);
    let cross_hi = flow.iter().map(|s| s.cross_end).fold(f64::NEG_INFINITY, f64::max);
    let (before, after, cross_before, cross_after) = (first, len - last, cross_lo, across - cross_hi);
    if [before, after, cross_before, cross_after].iter().any(|p| *p < -SMART_EPS) {
        return None;
    }
    let p = |v: f64| v.clamp(0.0, 1e5);
    let padding = if row { [cross_before, after, cross_after, before] } else { [before, cross_after, after, cross_before] }.map(p);
    Some(Smart {
        row,
        gap: gap.clamp(-1e5, 1e5),
        main,
        cross,
        padding,
        flow: flow.iter().map(|s| s.id.to_string()).collect(),
        backgrounds: backgrounds.iter().map(|s| s.id.to_string()).collect(),
    })
}

/// Make `node` (the REST node of Smart Layout group `l`, its children built in Sketch's order) an
/// auto layout frame, hugging its content when `hug` (an instance keeps its size and places its
/// layers from the anchor); a layout auto layout can't show is noted and stays as laid out.
pub(crate) fn apply_smart(cx: &mut Cx, l: &Value, node: &mut JsonMap<String, Value>, hug: bool) {
    if !is_smart(l) {
        return;
    }
    let ty = node.get("type").and_then(Value::as_str).unwrap_or("");
    let plan = smart_plan(l).filter(|_| matches!(ty, "FRAME" | "COMPONENT" | "INSTANCE" | "GROUP"));
    let Some(s) = plan else {
        cx.warn(
            "Smart Layout with uneven gaps, mixed alignment, rotated layers or masks was imported as laid out; it doesn't resize with its content",
        );
        return;
    };
    // A group becomes a frame showing nothing of its own (a Sketch group draws no fill or border).
    if ty == "GROUP" {
        node.insert("type".into(), json!("FRAME"));
        node.insert("clipsContent".into(), json!(false));
        node.remove("fills");
        node.remove("strokes");
    }
    node.insert("layoutMode".into(), json!(if s.row { "HORIZONTAL" } else { "VERTICAL" }));
    node.insert("itemSpacing".into(), json!(s.gap));
    node.insert("primaryAxisAlignItems".into(), json!(s.main));
    node.insert("counterAxisAlignItems".into(), json!(s.cross));
    for (k, v) in ["paddingTop", "paddingRight", "paddingBottom", "paddingLeft"].into_iter().zip(s.padding) {
        node.insert(k.into(), json!(v));
    }
    let mode = if hug { "AUTO" } else { "FIXED" };
    node.insert("primaryAxisSizingMode".into(), json!(mode));
    node.insert("counterAxisSizingMode".into(), json!(mode));
    let Some(kids) = node.get_mut("children").and_then(Value::as_array_mut) else { return };
    let id_of = |k: &Value| k.get("id").and_then(Value::as_str).map(str::to_string);
    let backgrounds: std::collections::BTreeSet<&str> = s.backgrounds.iter().map(String::as_str).collect();
    let order: std::collections::BTreeMap<&str, usize> = s.flow.iter().enumerate().map(|(i, id)| (id.as_str(), i)).collect();
    for kid in kids.iter_mut() {
        if id_of(kid).is_some_and(|id| backgrounds.contains(id.as_str()))
            && let Some(m) = kid.as_object_mut()
        {
            m.insert("layoutPositioning".into(), json!("ABSOLUTE"));
        }
    }
    // The flow's layers in flow order, in the places they held among the others (the backgrounds
    // and hidden layers keep their place in the stacking order).
    let rank = |k: &Value| id_of(k).and_then(|id| order.get(id.as_str()).copied());
    let slots: Vec<usize> = kids.iter().enumerate().filter(|(_, k)| rank(k).is_some()).map(|(i, _)| i).collect();
    let mut placed: Vec<Value> = slots.iter().filter_map(|i| kids.get(*i).cloned()).collect();
    placed.sort_by_key(|k| rank(k).unwrap_or(usize::MAX));
    for (i, k) in slots.into_iter().zip(placed) {
        kids[i] = k;
    }
}
