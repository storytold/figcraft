//! Paste design declarations as editable layers. CSS declarations describe boxes, not an element
//! tree. A named block becomes one layer, with a child text layer if both text and a box are styled.
//! References: <https://www.w3.org/TR/css-syntax-3/>, <https://www.w3.org/TR/css-flexbox-1/>,
//! <https://www.w3.org/TR/css-backgrounds-3/> and <https://www.w3.org/TR/css-images-3/>.
mod blocks;
mod paint;
#[cfg(test)]
mod tests;
mod typography;

use std::collections::BTreeMap;

use figcraft_color::{BlendMode, Color, Paint, PaintKind};
use figcraft_doc::{
    AutoLayout, Blur, CrossAlign, Document, Effect, EffectKind, LayoutMode, MainAlign, Node, NodeId, NodeKind, StrokeAlign, TextAutoResize, TextData,
};
use figcraft_geom::{Affine, Rect};
use serde_json::{Value, json};

use crate::params::{boolean, req_num};
use crate::{Result, Session, bad};
use blocks::{Block, parts};

const CMD: &str = "edit.pasteCss";

/// Quick prefix check for retaining rich canvas paste events before ordinary text is truncated.
/// The paste command still validates the declarations and enforces its own size limit.
pub fn has_design_css_prefix(text: &str) -> bool {
    let prefix = &text[..text.floor_char_boundary(text.len().min(4096))];
    let s = prefix.trim_start();
    if s.starts_with("/*") {
        return true;
    }
    if parts(s, b';').any(|field| field.split_once(':').is_some_and(|(key, _)| supported_property(&key.trim().to_ascii_lowercase()))) {
        return true;
    }
    if let Some((selector, body)) = s.split_once('{') {
        return !selector.is_empty() && !selector.contains([';', '<']) && body.contains(':');
    }
    false
}

fn supported_property(key: &str) -> bool {
    matches!(
        key,
        "position"
            | "width"
            | "height"
            | "left"
            | "top"
            | "display"
            | "background"
            | "background-color"
            | "background-image"
            | "content"
            | "font-style"
            | "text-shadow"
            | "text-align"
            | "text-decoration"
            | "text-decoration-line"
            | "text-transform"
            | "letter-spacing"
            | "font-family"
            | "font-size"
            | "opacity"
            | "font-weight"
            | "padding"
            | "padding-top"
            | "padding-right"
            | "padding-bottom"
            | "padding-left"
            | "filter"
            | "backdrop-filter"
            | "box-shadow"
            | "visibility"
            | "row-gap"
            | "column-gap"
            | "line-height"
            | "box-sizing"
            | "border"
            | "border-radius"
            | "gap"
            | "flex-direction"
            | "flex-wrap"
            | "justify-content"
            | "align-items"
            | "flex"
            | "order"
            | "z-index"
            | "flex-grow"
            | "overflow"
            | "isolation"
            | "mix-blend-mode"
            | "angle"
            | "transform"
            | "color"
    )
}

/// Recognise a CSS design snippet before a canvas paste would turn it into a text layer.
pub fn looks_like_design_css(text: &str) -> bool {
    blocks::read(&blocks::without_inline_comments(text)).is_some()
}

fn length(value: &str) -> Option<f64> {
    px(value).or_else(|| number(value))
}

fn number(value: &str) -> Option<f64> {
    value.parse::<f64>().ok().filter(|n| n.is_finite() && n.abs() <= 10_000_000.0)
}

fn css_color(value: &str) -> Option<Color> {
    // The design panel also takes bare hex or a single hex digit. CSS requires a # and three,
    // four, six or eight digits. In a shadow, bare 0 is an offset, never black.
    if let Some(hex) = value.strip_prefix('#') {
        if !matches!(hex.len(), 3 | 4 | 6 | 8) {
            return None;
        }
    } else if value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Color::parse_css(value)
}

fn px(value: &str) -> Option<f64> {
    value.strip_suffix("px").and_then(number).or_else(|| number(value).filter(|n| *n == 0.0))
}

fn quoted(value: &str) -> &str {
    for q in ['\'', '"'] {
        if let Some(inner) = value.strip_prefix(q).and_then(|s| s.strip_suffix(q)) {
            return inner;
        }
    }
    value
}

fn sides(v: &str) -> Option<[f64; 4]> {
    let values = v.split_ascii_whitespace().map(|v| px(v).filter(|n| *n >= 0.0)).collect::<Option<Vec<_>>>()?;
    match values.as_slice() {
        [a] => Some([*a; 4]),
        [a, b] => Some([*a, *b, *a, *b]),
        [a, b, c] => Some([*a, *b, *c, *b]),
        [a, b, c, d] => Some([*a, *b, *c, *d]),
        _ => None,
    }
}

fn border(node: &mut Node, value: &str, current_color: Color) -> Option<()> {
    if matches!(value, "none" | "0" | "0px") {
        node.strokes.clear();
        return Some(());
    }
    let (mut width, mut color, mut style) = (None, current_color, None);
    for word in parts(value, b' ') {
        if let Some(n) = px(word).filter(|n| *n >= 0.0) {
            width = Some(n);
        } else if let Some(c) = css_color(word) {
            color = c;
        } else if matches!(word, "solid" | "dashed" | "dotted") {
            style = Some(word);
        } else {
            return None;
        }
    }
    let width = width?;
    node.stroke.dashes = match style? {
        "dashed" => vec![width * 3.0, width * 2.0],
        "dotted" => vec![width, width],
        _ => Vec::new(),
    };
    node.stroke.align = StrokeAlign::Inside;
    node.stroke.weight = width;
    node.strokes = vec![Paint::solid(color)];
    Some(())
}

fn flex(layout: &mut AutoLayout, key: &str, value: &str) -> Option<()> {
    match key {
        "flex-wrap" => {
            layout.wrap = match value {
                "nowrap" => false,
                "wrap" => true,
                _ => return None,
            }
        }
        "justify-content" => {
            layout.main_align = match value {
                "flex-start" | "start" | "normal" => MainAlign::Min,
                "center" => MainAlign::Center,
                "flex-end" | "end" => MainAlign::Max,
                "space-between" => MainAlign::SpaceBetween,
                "space-around" => MainAlign::SpaceAround,
                "space-evenly" => MainAlign::SpaceEvenly,
                _ => return None,
            }
        }
        "align-items" => {
            layout.cross_align = match value {
                "flex-start" | "start" => CrossAlign::Min,
                "center" => CrossAlign::Center,
                "flex-end" | "end" => CrossAlign::Max,
                "baseline" => CrossAlign::Baseline,
                _ => return None,
            }
        }
        "gap" => {
            let mut words = value.split_ascii_whitespace();
            let row = px(words.next()?)?;
            let column = match words.next() {
                Some(v) => px(v)?,
                None => row,
            };
            if words.next().is_some() || row < 0.0 || column < 0.0 {
                return None;
            }
            (layout.gap, layout.cross_gap) = if layout.mode == LayoutMode::Vertical { (row, column) } else { (column, row) };
        }
        "row-gap" | "column-gap" => {
            let n = px(value).filter(|n| *n >= 0.0)?;
            if (key == "row-gap") == (layout.mode == LayoutMode::Vertical) {
                layout.gap = n;
            } else {
                layout.cross_gap = n;
            }
        }
        _ => return None,
    }
    Some(())
}

fn degrees(value: &str) -> Option<f64> {
    value.strip_suffix("deg").map(str::trim).and_then(number).or_else(|| number(value).filter(|n| *n == 0.0))
}

fn transform_list(value: &str) -> Option<Affine> {
    let mut xf = Affine::IDENTITY;
    if value != "none" {
        for op in parts(value, b' ') {
            let t = if let Some(v) = paint::function(op, "rotate").and_then(degrees) {
                Affine::rotate(v.to_radians())
            } else if let Some(v) = paint::function(op, "scaleX").and_then(number) {
                Affine::scale_non_uniform(v, 1.0)
            } else if let Some(v) = paint::function(op, "scaleY").and_then(number) {
                Affine::scale_non_uniform(1.0, v)
            } else {
                let v = paint::function(op, "matrix")?;
                let coeffs = v.split(',').map(|field| number(field.trim())).collect::<Option<Vec<_>>>()?;
                Affine::new(coeffs.try_into().ok()?)
            };
            xf *= t;
        }
    }
    Some(xf)
}

/// Preserve the number of affected layers even when several have the same name. The short
/// example list keeps a whole-page paste readable in the import report.
#[derive(Default)]
struct WarningGroup {
    count: usize,
    examples: Vec<String>,
}

impl WarningGroup {
    fn add(&mut self, name: &str) {
        self.count += 1;
        let sample: String = name.chars().take(60).collect();
        if self.examples.len() < 3 && !self.examples.contains(&sample) {
            self.examples.push(sample);
        }
    }

    fn summary(&self, issue: &str) -> String {
        let unit = if self.count == 1 { "layer" } else { "layers" };
        let examples = self.examples.join(", ");
        format!("{issue} ({} {unit}: {examples})", self.count)
    }
}

struct Placed {
    missing_image: bool,
    id: NodeId,
    bounds: Rect,
}

fn resolve_variables(block: &mut Block<'_>, notes: &mut Vec<String>) {
    // A copied custom-property reference often carries an actual colour or pixel value as its
    // fallback. Keep it usable, and report that no live token binding travels with the CSS.
    for (key, value) in &mut block.props {
        if let Some(args) = paint::function(value, "var")
            && let Some((name, fallback)) = args.split_once(',')
            && name.trim().starts_with("--")
        {
            *value = fallback.trim();
            notes.push(format!("{key} uses a CSS variable fallback"));
        }
    }
}

fn make_text(block: &Block<'_>, name: &str, has_text: bool, notes: &mut Vec<String>) -> TextData {
    let mut text = TextData { characters: name.to_owned(), ..TextData::default() };
    let mut has_content = false;
    for (key, value) in &block.props {
        if typography::is_typography(key) && key != "text-shadow" {
            if typography::apply(&mut text, key, value).is_none() {
                notes.push(format!("unsupported {key}"));
            } else if key == "content" {
                has_content = true;
            }
        }
    }
    if has_text && block.props.iter().any(|(k, _)| k == "font-family") && !figcraft_text::has_family(&text.style.font_family) {
        notes.push(format!("font family {} is unavailable locally", text.style.font_family.chars().take(100).collect::<String>()));
    }
    if has_text && !has_content {
        notes.push("CSS contains no text characters; the layer name supplies the editable text".into());
    }
    text
}

fn box_padding(block: &Block<'_>, notes: &mut Vec<String>) -> [f64; 4] {
    let mut padding = [0.0; 4];
    for (k, v) in &block.props {
        let side = ["padding-top", "padding-right", "padding-bottom", "padding-left"].iter().position(|s| s == k);
        if k == "padding" {
            if let Some(p) = sides(v) {
                padding = p;
            } else {
                notes.push(format!("unsupported {k}"));
            }
        } else if let Some(i) = side {
            if let Some(p) = px(v).filter(|n| *n >= 0.0) {
                padding[i] = p;
            } else {
                notes.push(format!("unsupported {k}"));
            }
        }
    }
    padding
}

struct Appearance {
    transform: Affine,
    text_shadows: Vec<Effect>,
    background_color: Option<Paint>,
    images: Vec<Paint>,
}

fn apply_shadows(effects: &mut Vec<Effect>, notes: &mut Vec<String>, key: &str, value: &str, color: Color) {
    if value != "none" {
        for item in parts(value, b',') {
            if let Some(effect) = paint::shadow(item, color) {
                effects.push(effect);
            } else {
                notes.push(format!("unsupported {key}"));
            }
        }
    }
}

fn blend_mode(value: &str) -> Option<BlendMode> {
    BlendMode::from_name(value).filter(|m| m.css().eq_ignore_ascii_case(value))
}

fn apply_compositing(node: &mut Node, key: &str, value: &str, properties: &BTreeMap<&str, &str>) -> bool {
    if key == "isolation" {
        if properties.get("mix-blend-mode").is_none_or(|mode| mode.eq_ignore_ascii_case("normal")) {
            node.blend = if value == "isolate" { BlendMode::Normal } else { BlendMode::PassThrough };
        }
        return matches!(value, "isolate" | "auto");
    }
    let Some(mode) = blend_mode(value) else { return false };
    if mode != BlendMode::Normal || !properties.contains_key("isolation") {
        node.blend = mode;
    }
    true
}

const MISSING_CONTAINING_BOX: &str = "CSS omits the containing box needed to resolve percentage-based positions";

// Invalid declarations are ignored by the cascade. Keep a diagnostic, then let the
// remaining declarations determine the final layout, visibility and effect order.
fn discard_invalid_declarations(block: &mut Block<'_>, notes: &mut Vec<String>) {
    block.props.retain(|(key, v)| {
        let valid = match (key.as_str(), *v) {
            ("display", v) => matches!(v, "none" | "block" | "inline" | "inline-block" | "flex" | "inline-flex"),
            ("visibility", v) => matches!(v, "visible" | "hidden"),
            ("flex-direction", v) => matches!(v, "row" | "column"),
            ("color" | "background-color", v) => css_color(v).is_some(),
            ("width" | "height", v) => v == "auto" || length(v).is_some_and(|n| n >= 0.0),
            ("left" | "top", v) => {
                if paint::function(v, "calc").is_some_and(|expr| expr.contains('%')) {
                    notes.push(MISSING_CONTAINING_BOX.into());
                    return false;
                }
                v == "auto" || length(v).is_some() || v.strip_suffix('%').and_then(number).is_some()
            }
            ("position", v) => matches!(v, "absolute" | "relative" | "static"),
            ("box-sizing", v) => matches!(v, "border-box" | "content-box"),
            ("overflow", v) => matches!(v, "visible" | "hidden" | "clip"),
            ("mix-blend-mode", v) => blend_mode(v).is_some(),
            ("isolation", v) => matches!(v, "isolate" | "auto"),
            ("background" | "background-image", v) => paint::valid_background(v, key == "background"),
            ("filter" | "backdrop-filter", v) => v == "none" || paint::function(v, "blur").and_then(px).is_some_and(|n| n >= 0.0),
            ("text-shadow" | "box-shadow", v) => v == "none" || blocks::fields(v, b',').all(|shadow| paint::shadow(shadow, Color::BLACK).is_some()),
            _ => true,
        };
        if !valid {
            notes.push(format!("unsupported {key}"));
        }
        valid
    });
}

// Only the winning declarations contribute effects and compositing, in source order.
fn effective_declarations<'a>(block: &'a Block<'_>) -> impl Iterator<Item = &'a (String, &'a str)> {
    let mut last = BTreeMap::new();
    for (index, (key, _)) in block.props.iter().enumerate() {
        if matches!(
            key.as_str(),
            "filter"
                | "backdrop-filter"
                | "text-shadow"
                | "box-shadow"
                | "background"
                | "background-image"
                | "isolation"
                | "mix-blend-mode"
                | "left"
                | "top"
        ) {
            last.insert(key, index);
        }
    }
    block.props.iter().enumerate().filter_map(move |(index, prop)| last.get(&prop.0).is_none_or(|winning| *winning == index).then_some(prop))
}

fn apply_radius(node: &mut Node, v: &str, wrapped: bool) -> bool {
    if let Some(r) = sides(v) {
        if matches!(node.kind, NodeKind::Ellipse { .. }) {
            node.kind = NodeKind::Rectangle;
        }
        node.corners.radii = r;
        true
    } else if v == "50%" && !wrapped && matches!(node.kind, NodeKind::Rectangle | NodeKind::Ellipse { .. }) && node.layout.is_none() {
        node.corners.radii = [0.0; 4];
        node.kind = NodeKind::Ellipse { start: 0.0, sweep: std::f64::consts::TAU, inner: 0.0 };
        true
    } else {
        false
    }
}

fn apply_declarations(
    doc: &mut Document,
    block: &Block<'_>,
    node: &mut Node,
    wrapped: bool,
    current_color: Color,
    notes: &mut Vec<String>,
    image_budget: &mut paint::ImageBudget,
) -> Appearance {
    let props = block.values();
    let get = |k: &str| props.get(k).copied();
    let size = (node.width, node.height);
    let mut transform = Affine::IDENTITY;
    let mut text_shadows = Vec::new();
    let last_image = block.props.iter().rfind(|(k, _)| k == "background" || k == "background-image").map(|(k, _)| k.as_str());
    let mut background_color = None;
    let mut images = Vec::new();
    node.visible = get("display") != Some("none") && get("visibility") != Some("hidden");
    for (key, v) in effective_declarations(block) {
        let k = key.as_str();
        let v = *v;
        if (typography::is_typography(k) && k != "text-shadow")
            || matches!(k, "border" | "padding" | "padding-top" | "padding-right" | "padding-bottom" | "padding-left")
        {
            continue;
        }
        let handled = match k {
            "width" | "height" | "color" | "display" | "visibility" | "box-sizing" => true,
            // These flat layer blocks have no DOM ancestry or viewport size. In particular,
            // a larger preceding rectangle is not necessarily this layer's containing block.
            "left" | "top" if v.contains('%') => {
                notes.push(MISSING_CONTAINING_BOX.into());
                true
            }
            "left" | "top" => true,
            "position" => {
                node.child_layout.absolute = v == "absolute";
                true
            }
            "overflow" => {
                node.clip = matches!(v, "hidden" | "clip");
                true
            }
            "isolation" | "mix-blend-mode" => apply_compositing(node, k, v, &props),
            "flex-direction" => node.layout.is_some(),
            "flex" => v == "none",
            "order" | "z-index" | "flex-grow" => number(v) == Some(0.0),
            "angle" | "transform" => {
                let t = if k == "angle" { degrees(v).map(|a| Affine::rotate(a.to_radians())) } else { transform_list(v) };
                if let Some(t) = t {
                    transform = t;
                }
                t.is_some()
            }
            "opacity" => {
                let n = v.strip_suffix('%').and_then(number).map(|n| n / 100.0).or_else(|| number(v));
                if let Some(n) = n {
                    node.opacity = n.clamp(0.0, 1.0) as f32;
                }
                n.is_some()
            }
            "border-radius" => apply_radius(node, v, wrapped),
            "background-color" => {
                background_color = css_color(v).map(Paint::solid);
                background_color.is_some()
            }
            "background" | "background-image" if last_image != Some(k) => {
                if k == "background" {
                    background_color =
                        blocks::parts(v, b',').last().and_then(|layer| blocks::parts(layer, b' ').find_map(css_color)).map(Paint::solid);
                }
                true
            }
            "background" | "background-image" => {
                images = paint::fills(v, doc, size, notes, image_budget);
                if k == "background" {
                    background_color =
                        if images.first().is_some_and(|p| matches!(p.kind, PaintKind::Solid { .. })) { Some(images.remove(0)) } else { None };
                }
                true
            }
            "box-shadow" | "text-shadow" => {
                let effects = if k == "text-shadow" && wrapped { &mut text_shadows } else { &mut node.effects };
                apply_shadows(effects, notes, k, v, current_color);
                true
            }
            "filter" | "backdrop-filter" => {
                if v == "none" {
                    true
                } else if let Some(radius) = paint::function(v, "blur").and_then(px).filter(|n| *n >= 0.0) {
                    let blur = Blur::uniform(radius * 2.0);
                    node.effects.push(Effect {
                        kind: if k == "filter" { EffectKind::LayerBlur(blur) } else { EffectKind::BackgroundBlur(blur) },
                        visible: true,
                    });
                    true
                } else {
                    false
                }
            }
            _ => node.layout.as_mut().is_some_and(|l| flex(l, k, v).is_some()),
        };
        if !handled {
            notes.push(format!("unsupported {k}"));
        }
    }
    Appearance { transform, text_shadows, background_color, images }
}

fn make(
    doc: &mut Document,
    page: NodeId,
    mut block: Block<'_>,
    fallback_y: f64,
    groups: &mut BTreeMap<String, WarningGroup>,
    image_budget: &mut paint::ImageBudget,
) -> Result<Placed> {
    let mut notes = Vec::new();
    resolve_variables(&mut block, &mut notes);
    discard_invalid_declarations(&mut block, &mut notes);
    let props = block.values();
    let get = |k: &str| props.get(k).copied();
    let name = if block.name.is_empty() { "CSS layer" } else { block.name };
    let has_text =
        props.keys().any(|k| typography::is_typography(k)) || (get("color").is_some() && !props.keys().any(|k| k.starts_with("background")));
    let has_flex = matches!(get("display"), Some("flex" | "inline-flex"));
    let has_box = has_flex || props.keys().any(|k| k.starts_with("background") || k.starts_with("border") || k.starts_with("padding"));
    let wrapped = has_text && has_box;

    let current_color = get("color").and_then(css_color).unwrap_or(Color::BLACK);
    let mut text = make_text(&block, name, has_text, &mut notes);
    // Some design property panels copy dimensions as unitless canvas coordinates.
    let dimension = |key: &str| get(key).and_then(length).filter(|n| *n >= 0.0);
    let width = dimension("width");
    let height = dimension("height");
    let padding = box_padding(&block, &mut notes);
    text.auto_resize = match (width, height) {
        (_, Some(_)) => TextAutoResize::None,
        (Some(_), None) => TextAutoResize::Height,
        _ => TextAutoResize::WidthAndHeight,
    };
    let natural = if has_text && (width.is_none() || height.is_none()) {
        let layout = figcraft_text::layout_cached(&text, width, height);
        (layout.width, layout.height)
    } else {
        (100.0, 100.0)
    };
    let only_text = has_text && !wrapped;
    let kind = if only_text {
        NodeKind::Text(text.clone().into())
    } else if wrapped || has_flex {
        NodeKind::Frame
    } else {
        NodeKind::Rectangle
    };
    let mut node = Node::new(doc.alloc_id(), kind, name, width.unwrap_or(natural.0), height.unwrap_or(natural.1));
    node.fills.clear();
    node.clip = false;
    if let Some(v) = get("border")
        && border(&mut node, v, current_color).is_none()
    {
        notes.push("unsupported border".into());
    }
    let border_width = if node.strokes.is_empty() { 0.0 } else { node.stroke.weight };
    let inset_w = padding[1] + padding[3] + border_width * 2.0;
    let inset_h = padding[0] + padding[2] + border_width * 2.0;
    if get("box-sizing") != Some("border-box") || width.is_none() {
        node.width += inset_w;
    } else {
        node.width = node.width.max(inset_w);
    }
    if wrapped && height.is_none() && width.is_some() && get("box-sizing") == Some("border-box") {
        node.height = figcraft_text::layout_cached(&text, Some((node.width - inset_w).max(0.0)), None).height;
    }
    if get("box-sizing") != Some("border-box") || height.is_none() {
        node.height += inset_h;
    } else {
        node.height = node.height.max(inset_h);
    }
    let size = (node.width, node.height);
    if has_flex {
        node.layout = Some(AutoLayout {
            padding,
            gap: 0.0,
            cross_gap: 0.0,
            mode: if get("flex-direction") == Some("column") { LayoutMode::Vertical } else { LayoutMode::Horizontal },
            ..Default::default()
        });
    }
    let Appearance { transform, text_shadows, background_color, images } =
        apply_declarations(doc, &block, &mut node, wrapped, current_color, &mut notes, image_budget);
    if let Some(color) = background_color {
        node.fills.push(color);
    }
    node.fills.extend(images);
    if only_text {
        node.fills = vec![Paint::solid(current_color)];
    }
    let (x, y) = (get("left").and_then(length).unwrap_or(0.0), get("top").and_then(length).unwrap_or(fallback_y));
    let center = (size.0 / 2.0, size.1 / 2.0);
    node.transform = Affine::translate((x + center.0, y + center.1)) * transform * Affine::translate((-center.0, -center.1));
    let bounds = figcraft_geom::transform_rect_bbox(node.transform, Rect::new(0.0, 0.0, size.0, size.1));
    let id = doc.insert(node, page, None)?;
    if wrapped {
        let mut child = Node::new(doc.alloc_id(), NodeKind::Text(text.into()), name, (size.0 - inset_w).max(0.0), (size.1 - inset_h).max(0.0));
        child.transform = Affine::translate((padding[3] + border_width, padding[0] + border_width));
        child.fills = vec![Paint::solid(current_color)];
        child.effects = text_shadows;
        doc.insert(child, id, None)?;
    }
    notes.sort();
    notes.dedup();
    let missing_image = notes.iter().any(|n| matches!(n.as_str(), paint::MISSING_IMAGE | paint::INVALID_IMAGE | paint::IMAGE_BUDGET));
    for issue in notes {
        groups.entry(issue).or_default().add(name);
    }
    Ok(Placed { id, bounds, missing_image })
}

pub(super) fn paste(s: &mut Session, p: &Value) -> Result<Value> {
    let text = p.get("css").and_then(Value::as_str).ok_or_else(|| bad(CMD, "pass CSS in `css`"))?;
    let text = blocks::without_inline_comments(text);
    let blocks = blocks::read(&text).ok_or_else(|| bad(CMD, "expected design declarations or selector blocks (up to 16 MiB and 2048 layers)"))?;
    let at = if p.get("x").is_some() || p.get("y").is_some() { Some((req_num(CMD, p, "x")?, req_num(CMD, p, "y")?)) } else { None };
    let center = boolean(p, "center").unwrap_or(false);
    let page = s.page()?;
    let doc = s.doc_mut()?;
    let mut groups = BTreeMap::<String, WarningGroup>::new();
    let mut warnings = Vec::new();
    if blocks.len() > 1 {
        warnings.push("CSS provides no layer hierarchy; blocks were placed as siblings, with unpositioned blocks stacked vertically".into());
    }
    let mut bounds: Option<Rect> = None;
    let mut ids = Vec::new();
    let mut missing_images = Vec::new();
    let mut image_budget = paint::ImageBudget::new(super::design_images::MAX_RENDITION_PIXELS);
    for block in blocks {
        let placed = make(doc, page, block, bounds.map_or(0.0, |r| r.y1 + 16.0), &mut groups, &mut image_budget)?;
        bounds = Some(bounds.map_or(placed.bounds, |r| r.union(placed.bounds)));
        if placed.missing_image {
            missing_images.push(doc.get(placed.id)?.name.clone());
        }
        ids.push(placed.id);
    }
    if let (Some((x, y)), Some(b)) = (at, bounds) {
        let origin = if center { b.center() } else { b.origin() };
        let shift = Affine::translate((x - origin.x, y - origin.y));
        for id in &ids {
            let n = doc.get_mut(*id)?;
            n.transform = shift * n.transform;
        }
    }
    s.set_selection(ids.clone());
    for (issue, group) in groups {
        let mut summary = group.summary(&issue);
        if matches!(issue.as_str(), paint::MISSING_IMAGE | paint::INVALID_IMAGE | paint::IMAGE_BUDGET) {
            summary.push_str(". Use ordinary Copy on the source layers to include the available image pixels.");
            warnings.insert(0, summary);
        } else {
            warnings.push(summary);
        }
    }
    Ok(json!({"ids":ids,"warnings":warnings,"missingImages":missing_images,"summary":{"name":"Pasted CSS layers","layers":ids.len()}}))
}
