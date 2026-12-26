use craft_psd::descriptor::{Descriptor, Value};
use craft_psd::engine_data::{self, Value as EngineValue};
use craft_psd::path::{PathData, PsdKnot, PsdSubpath, VectorMaskBlock};
use craft_psd::text::envelope::parse_tysh;
use craft_psd::{LayerRecord, TaggedBlock};
use figcraft_doc::color::{BlendMode, Color, Paint};
use figcraft_doc::geom::{Affine, Rect};
use figcraft_doc::{LetterSpacing, LineHeight, Node, NodeId, NodeKind, SavedSize, TextAlignH, TextAutoResize, TextData};

use super::type_layer::{TypeLayer, TypeRun};
use super::{MAX_DIMENSION, Warning, text_runs};

const CIRCLE_K: f64 = 0.552_284_749_830_793_6;

#[derive(Clone, Copy)]
pub enum Shape {
    Rectangle,
    Ellipse,
}

fn vector_mask(record: &LayerRecord) -> Option<VectorMaskBlock> {
    let mask = record.block(b"vmsk").or_else(|| record.block(b"vsms"))?;
    VectorMaskBlock::from_bytes(&mask.data).ok()
}

pub(super) fn basic_shape(record: &LayerRecord, name: &str, width: u32, height: u32) -> Option<Node> {
    if [b"vstk", b"vscg"].iter().any(|key| record.block(key).is_some()) {
        // vscg may supply the fill for an explicit (often disabled) vector stroke.
        if record.block(b"vstk").is_some_and(|block| {
            craft_psd::VersionedDescriptor::from_bytes(&block.data).map_or(true, |d| d.descriptor.get_bool("strokeEnabled").unwrap_or(true))
        }) {
            return None;
        }
    }
    let rgb = record.solid_color().or_else(|| craft_psd::adjust::solid_color(record.block(b"vscg")?.data.get(4..)?).ok().flatten())?;
    let mask = vector_mask(record)?;
    if mask.flags & (VectorMaskBlock::FLAG_INVERT | VectorMaskBlock::FLAG_DISABLED) != 0 {
        return None;
    }
    let paths = mask.path.subpaths();
    let [path] = paths.as_slice() else { return None };
    if !path.closed || path.operation == 2 || path.operation == 3 || path.knots.len() != 4 {
        return None;
    }
    let scale = |(x, y): (f64, f64)| (x * f64::from(width), y * f64::from(height));
    let knots: Vec<_> =
        path.knots.iter().map(|k| PsdKnot { pre: scale(k.pre), anchor: scale(k.anchor), post: scale(k.post), linked: k.linked }).collect();
    let bounds = knots.iter().fold(Rect::new(f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY), |b, k| {
        Rect::new(b.x0.min(k.anchor.0), b.y0.min(k.anchor.1), b.x1.max(k.anchor.0), b.y1.max(k.anchor.1))
    });
    if !bounds.is_finite() || bounds.width() <= 0.0 || bounds.height() <= 0.0 {
        return None;
    }
    let tolerance = |major: f64| 0.75_f64.max(major * 0.02).min(major * 0.15);
    let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() <= tolerance(bounds.width()) && (a.1 - b.1).abs() <= tolerance(bounds.height());
    let matches = |shape| {
        let expected = shape_knots(shape, bounds);
        (0..4).any(|offset| {
            [false, true].into_iter().any(|reversed| {
                expected.iter().enumerate().all(|(index, reference)| {
                    let k = &knots[(offset + if reversed { 4 - index } else { index }) % 4];
                    let (pre, post) = if reversed { (k.post, k.pre) } else { (k.pre, k.post) };
                    near(reference.anchor, k.anchor) && near(reference.pre, pre) && near(reference.post, post)
                })
            })
        })
    };
    let kind = if matches(Shape::Rectangle) {
        NodeKind::Rectangle
    } else if matches(Shape::Ellipse) {
        NodeKind::Ellipse { start: 0.0, sweep: std::f64::consts::TAU, inner: 0.0 }
    } else {
        return None;
    };
    let mut node = Node::new(NodeId(0), kind, name, bounds.width(), bounds.height());
    node.transform = Affine::translate((bounds.x0, bounds.y0));
    node.fills = vec![Paint::solid(color(rgb))];
    Some(node)
}

fn shape_knots(shape: Shape, b: Rect) -> [PsdKnot; 4] {
    match shape {
        Shape::Rectangle => [(b.x0, b.y0), (b.x1, b.y0), (b.x1, b.y1), (b.x0, b.y1)].map(|p| PsdKnot { linked: false, pre: p, anchor: p, post: p }),
        Shape::Ellipse => {
            let c = b.center();
            let (dx, dy) = (b.width() * CIRCLE_K / 2.0, b.height() * CIRCLE_K / 2.0);
            [((c.x, b.y0), (dx, 0.0)), ((b.x1, c.y), (0.0, dy)), ((c.x, b.y1), (-dx, 0.0)), ((b.x0, c.y), (0.0, -dy))]
                .map(|((x, y), (dx, dy))| PsdKnot { linked: true, pre: (x - dx, y - dy), anchor: (x, y), post: (x + dx, y + dy) })
        }
    }
}

/// An editable solid fill and its closed vector mask. The layer still carries raster fallback.
pub fn shape_blocks(shape: Shape, rgb: Color, pixel_rect: Rect, width: u32, height: u32) -> Vec<TaggedBlock> {
    let normalize = |(x, y)| (x / f64::from(width), y / f64::from(height));
    let knots = shape_knots(shape, pixel_rect)
        .into_iter()
        .map(|k| PsdKnot { linked: k.linked, pre: normalize(k.pre), anchor: normalize(k.anchor), post: normalize(k.post) })
        .collect();
    let path = PathData::from_subpaths(&[PsdSubpath { closed: true, operation: 1, knots }], false);
    let mask = VectorMaskBlock { version: 3, flags: 0, path };
    let rgb_desc = Descriptor::new("RGBC")
        .with("Rd  ", Value::Double(f64::from(rgb.r) * 255.0))
        .with("Grn ", Value::Double(f64::from(rgb.g) * 255.0))
        .with("Bl  ", Value::Double(f64::from(rgb.b) * 255.0));
    let content = Descriptor::new("null").with("Clr ", Value::Descriptor(rgb_desc));
    let solid = craft_psd::VersionedDescriptor { version: 16, descriptor: content }.to_bytes();
    vec![TaggedBlock::new(*b"SoCo", solid), TaggedBlock::new(*b"vmsk", mask.to_bytes())]
}

pub(super) fn color([r, g, b]: [f64; 3]) -> Color {
    Color::new(r.clamp(0.0, 1.0) as f32, g.clamp(0.0, 1.0) as f32, b.clamp(0.0, 1.0) as f32, 1.0)
}

pub(super) fn editable_text(
    record: &LayerRecord,
    name: &str,
    resolve: &mut dyn FnMut(&str) -> (String, String, bool),
    warnings: &mut Vec<Warning>,
) -> Option<(Node, Option<(f64, f64)>)> {
    let raw = &record.block(b"TySh")?.data;
    let envelope = parse_tysh(raw)?;
    if envelope.warp.as_ref().and_then(|w| w.get("warpStyle")).is_some_and(|v| !matches!(v, Value::Enumerated { value, .. } if value.is("warpNone")))
    {
        return None;
    }
    let mut text = record.type_layer()?;
    let engine = text.descriptor.get_raw_data("EngineData").map(engine_data::parse_lossy);
    // The reader strips a final CR for legacy descriptors that include the engine
    // terminator. Restore a real final newline only when the two sources agree.
    if let Some(story) = engine.as_ref().and_then(|e| e.path(&["EngineDict", "Editor", "Text"])).and_then(EngineValue::as_str)
        && story.ends_with("\r\r")
        && let Some(authored) = story.strip_suffix('\r')
        && text.descriptor.get_text("Txt ").as_deref() == Some(authored)
    {
        text.text.push('\n');
    }
    if text.text.is_empty() || text.text.len() > 65_536 || record.block(b"vmsk").is_some() || record.block(b"vsms").is_some() {
        return None;
    }
    let declared = text.style.font.as_deref().unwrap_or_default();
    let (family, style, is_fallback) = resolve(declared);
    let size = text.style.size.unwrap_or(12.0);
    let mut data = TextData::new(text.text);
    data.style.font_family = family;
    data.style.font_style = style;
    data.style.font_size = size;
    data.style.letter_spacing = LetterSpacing::Percent(text.style.tracking.unwrap_or(0.0) / 10.0);
    data.style.line_height = text.style.leading.filter(|v| *v > 0.0).map_or(LineHeight::Auto, LineHeight::Pixels);

    let base_color = color(text.style.color.unwrap_or([0.0; 3]));
    let parsed_color = engine.as_ref().and_then(|engine| text_runs::read(engine, &mut data, name, base_color, resolve, warnings));
    if parsed_color.is_none() {
        if text.style.faux_bold || text.style.faux_italic {
            warnings.push(Warning::new(name, "Some PSD character formatting was simplified"));
        }
        if is_fallback {
            warnings.push(Warning {
                layer: format!("{name} · {declared} → {} {}", data.style.font_family, data.style.font_style),
                reason: "The font was replaced by a local font",
            });
        }
        if engine.as_ref().is_some_and(has_mixed_runs) {
            warnings.push(Warning::new(name, "The PSD character ranges could not be read; the first style was used"));
        }
    }
    data.auto_resize = if text.style.box_text { TextAutoResize::None } else { TextAutoResize::WidthAndHeight };
    data.align_h = match text.style.justification {
        Some(1) => TextAlignH::Right,
        Some(2) => TextAlignH::Center,
        Some(3..) => TextAlignH::Justified,
        _ => TextAlignH::Left,
    };
    let fallback_rect = || {
        let (w, h) = record.rect.size().ok()?;
        let x = match data.align_h {
            TextAlignH::Right => -(w as f64),
            TextAlignH::Center => -(w as f64) / 2.0,
            _ => 0.0,
        };
        Some(Rect::new(x, -size * 0.8, x + (w as f64).max(1.0), (h as f64).max(size) - size * 0.8))
    };
    let b = text
        .bounds
        .map(|[l, t, r, b]| Rect::new(l, t, r, b))
        .filter(|b| b.is_finite() && b.width() > 0.0 && b.height() > 0.0)
        .or_else(fallback_rect)?;
    let cap = f64::from(MAX_DIMENSION) * 4.0;
    if b.width() > cap || b.height() > cap || b.x0.abs() > cap || b.y0.abs() > cap {
        return None;
    }
    if data.auto_resize == TextAutoResize::WidthAndHeight && !is_fallback {
        data.saved_size = Some(Box::new(SavedSize { width: b.width(), height: b.height(), for_text: data.size_key() }));
    }
    let point_origin = (!text.style.box_text).then_some((-b.x0, -b.y0));
    let mut node = Node::new(NodeId(0), NodeKind::Text(data.into()), name, b.width(), b.height());
    node.transform = Affine::new(text.transform) * Affine::translate((b.x0, b.y0));
    node.fills = vec![Paint::solid(parsed_color.unwrap_or(base_color))];
    Some((node, point_origin))
}

fn has_mixed_runs(engine: &EngineValue) -> bool {
    engine
        .path(&["EngineDict", "StyleRun", "RunArray"])
        .and_then(EngineValue::as_array)
        .is_some_and(|runs| runs.windows(2).any(|pair| pair[0] != pair[1]))
}

/// The layer's pixels are already rendered, so declining an unsafe type record
/// leaves its independent raster layer available to every reader.
pub fn text_block(
    data: &TextData,
    rgb: Color,
    mut resolve_font: impl FnMut(&str, &str) -> Option<String>,
    transform: Affine,
    bounds: Rect,
    index: i32,
) -> Option<TaggedBlock> {
    let justification = match data.align_h {
        TextAlignH::Left => 0,
        TextAlignH::Right => 1,
        TextAlignH::Center => 2,
        TextAlignH::Justified => 3,
    };
    let spans = data.spans();
    if spans.len() > 4096 {
        return None;
    }
    let mut fonts = Vec::new();
    let mut face_ids = std::collections::BTreeMap::new();
    let mut runs = Vec::with_capacity(spans.len());
    let mut chars = data.characters.chars().peekable();
    for (start, end, style) in spans {
        let mut units = 0;
        for _ in start..end {
            let ch = chars.next()?;
            if ch != '\r' || chars.peek() != Some(&'\n') {
                units += ch.len_utf16();
            }
        }
        if units == 0 {
            continue;
        }
        let face = (style.font_family.as_str(), style.font_style.as_str());
        let font = if let Some(&index) = face_ids.get(&face) {
            index
        } else {
            let postscript = resolve_font(face.0, face.1)?;
            let index = fonts.len();
            fonts.push(postscript);
            face_ids.insert(face, index);
            index
        };
        let color = match &style.fills {
            None => rgb,
            Some(fills) => {
                let mut paints = fills.iter().filter(|paint| paint.visible && paint.opacity > 0.0);
                let color = match paints.next() {
                    None => Color::TRANSPARENT,
                    Some(fill) if matches!(fill.blend, BlendMode::Normal | BlendMode::PassThrough) => fill.solid_color()?,
                    Some(_) => return None,
                };
                if paints.next().is_some() {
                    return None;
                }
                color
            }
        };
        runs.push(TypeRun { units, font, color, style: style.clone() });
    }
    TypeLayer {
        text: &data.characters,
        fonts,
        runs,
        justification,
        box_text: data.auto_resize != TextAutoResize::WidthAndHeight,
        transform: transform.as_coeffs(),
        bounds: [bounds.x0, bounds.y0, bounds.x1, bounds.y1],
    }
    .block(index)
}
