use craft_psd::descriptor::{Descriptor, Value};
use craft_psd::{LayerRecord, PsdFile};
use figcraft_doc::color::{BlendMode, Color, ColorStop, Gradient, GradientKind, Paint, PaintKind, sample_sorted};
use figcraft_doc::{Effect, EffectKind, Node, Shadow, StrokeAlign};

use super::editable::color;
use super::{MAX_DIMENSION, Warning, import_blend};

pub(super) const MAX_EFFECT_PIXELS: f64 = MAX_DIMENSION as f64 * 4.0;
pub(super) const STYLE_KEYS: [(&str, &str); 6] = [
    ("DrSh", "dropShadowMulti"),
    ("IrSh", "innerShadowMulti"),
    ("OrGl", "outerGlowMulti"),
    ("SoFi", "solidFillMulti"),
    ("GrFl", "gradientFillMulti"),
    ("FrFX", "frameFXMulti"),
];

pub(super) const OUTER_GLOW_KEY: &str = "figcraft.psd.outerGlow";

#[derive(serde::Deserialize, serde::Serialize)]
pub(super) struct OuterGlow {
    pub preview: Shadow,
    pub range: f64,
    pub jitter: f64,
    pub noise: f64,
    pub is_precise: bool,
    pub is_antialiased: bool,
}

pub(super) const STYLE_BLENDS: &[(&str, BlendMode)] = &[
    ("Nrml", BlendMode::Normal),
    ("Drkn", BlendMode::Darken),
    ("Mltp", BlendMode::Multiply),
    ("CBrn", BlendMode::ColorBurn),
    ("linearBurn", BlendMode::PlusDarker),
    ("Lghn", BlendMode::Lighten),
    ("Scrn", BlendMode::Screen),
    ("CDdg", BlendMode::ColorDodge),
    ("linearDodge", BlendMode::PlusLighter),
    ("Ovrl", BlendMode::Overlay),
    ("SftL", BlendMode::SoftLight),
    ("HrdL", BlendMode::HardLight),
    ("Dfrn", BlendMode::Difference),
    ("Xclu", BlendMode::Exclusion),
    ("H   ", BlendMode::Hue),
    ("Strt", BlendMode::Saturation),
    ("Clr ", BlendMode::Color),
    ("Lmns", BlendMode::Luminosity),
];

pub(super) fn global_light(file: &PsdFile) -> Option<f64> {
    use craft_psd::resources::{ResourceData, ids};
    match file.resource(ids::GLOBAL_ANGLE)?.parsed()?.ok()? {
        ResourceData::GlobalAngle(angle) => Some(f64::from(angle)),
        _ => None,
    }
}

pub(super) fn apply(node: &mut Node, record: &LayerRecord, angle: Option<f64>, warnings: &mut Vec<Warning>) {
    let block = [b"lmfx", b"lfxs", b"lfx2"].into_iter().find_map(|key| record.block(key));
    let Some(block) = block else {
        if record.block(b"lrFX").is_some() {
            warnings.push(Warning::new(&node.name, "Legacy PSD layer styles were omitted"));
        }
        return;
    };
    let Ok(styles) = craft_psd::adjust::effects(&block.data) else {
        warnings.push(Warning::new(&node.name, "PSD layer styles could not be read"));
        return;
    };
    if styles.get_bool("masterFXSwitch") == Some(false) {
        return;
    }

    let scale = styles.get_number("Scl ").filter(|scale| scale.is_finite() && *scale > 0.0).unwrap_or(100.0) / 100.0;
    // Paint colour overlays before gradient overlays, and take the multi-effect record when present.
    for (single, multi) in STYLE_KEYS {
        if let Some(Value::List(list)) = styles.get(multi) {
            for item in list {
                apply_one(node, single, item, scale, angle, warnings);
            }
        } else if let Some(item) = styles.get(single) {
            apply_one(node, single, item, scale, angle, warnings);
        }
    }
    for (key, item) in &styles.items {
        if STYLE_KEYS.iter().any(|(single, multi)| key.is(single) || key.is(multi)) {
            continue;
        }
        let has_enabled_style = match item {
            Value::List(items) => items.iter().filter_map(object).any(is_enabled),
            item => object(item).is_some_and(is_enabled),
        };
        if has_enabled_style {
            warnings.push(Warning::new(&node.name, omission(key.as_bytes())));
        }
    }
}

fn object(value: &Value) -> Option<&Descriptor> {
    match value {
        Value::Descriptor(desc) | Value::GlobalObject(desc) => Some(desc),
        _ => None,
    }
}

fn is_enabled(style: &Descriptor) -> bool {
    style.get_bool("enab") == Some(true) && style.get_bool("present") != Some(false)
}

fn apply_one(node: &mut Node, key: &str, item: &Value, scale: f64, global_angle: Option<f64>, warnings: &mut Vec<Warning>) {
    let Some(style) = object(item).filter(|style| is_enabled(style)) else { return };
    let applied = match key {
        "DrSh" | "IrSh" => shadow(style, scale, global_angle).map(|shadow| {
            let kind = if key == "DrSh" { EffectKind::DropShadow(shadow) } else { EffectKind::InnerShadow(shadow) };
            node.effects.push(Effect { kind, visible: true });
        }),
        "OrGl" => outer_glow(style, scale).and_then(|glow| {
            let saved = serde_json::to_string(&glow).ok()?;
            node.plugin_data.insert(OUTER_GLOW_KEY.into(), saved);
            node.effects.push(Effect { kind: EffectKind::DropShadow(glow.preview), visible: true });
            warnings.push(Warning::new(&node.name, "The outer glow is previewed as a shadow; its PSD settings are retained"));
            Some(())
        }),
        "FrFX" => stroke(node, style, scale),
        "SoFi" => overlay(node, style, || Some(Paint::solid(read_color(style)?))),
        "GrFl" => overlay(node, style, || Some(Paint::gradient(gradient(style)?))),
        _ => None,
    };
    if applied.is_none() {
        warnings.push(Warning::new(&node.name, omission(key.as_bytes())));
    }
}

fn omission(key: &[u8]) -> &'static str {
    match key {
        b"DrSh" => "An unsupported drop shadow was omitted",
        b"IrSh" => "An unsupported inner shadow was omitted",
        b"FrFX" => "An unsupported stroke effect was omitted",
        b"SoFi" => "An unsupported color overlay was omitted",
        b"GrFl" => "An unsupported gradient overlay was omitted",
        b"OrGl" | b"IrGl" => "An unsupported glow was omitted",
        b"ebbl" => "An unsupported bevel and emboss effect was omitted",
        _ => "An unsupported PSD layer effect was omitted",
    }
}

fn read_color(d: &Descriptor) -> Option<Color> {
    d.get_color("Clr ").filter(|rgb| rgb.iter().all(|v| v.is_finite())).map(color)
}

fn number(d: &Descriptor, key: &str, default: f64) -> Option<f64> {
    let value = d.get_number(key).unwrap_or(default);
    value.is_finite().then_some(value)
}

fn blend(d: &Descriptor) -> Option<BlendMode> {
    let mode = d.get_enum("Md  ");
    let mode = mode.as_deref().unwrap_or("Nrml");
    STYLE_BLENDS
        .iter()
        .find_map(|&(name, blend)| (name == mode).then_some(blend))
        .or_else(|| import_blend(craft_psd::BlendMode::from_key(mode.as_bytes().try_into().ok()?)))
}

fn pixels(d: &Descriptor, key: &str, default: f64, scale: f64) -> Option<f64> {
    let value = number(d, key, default)? * scale;
    (0.0..=MAX_EFFECT_PIXELS).contains(&value).then_some(value)
}

fn is_linear_contour(value: &Value) -> bool {
    let Some(contour) = object(value) else { return false };
    let Some(Value::List(points)) = contour.get("Crv ") else { return true };
    points.is_empty()
        || (points.len() == 2
            && points.iter().zip([0.0, 255.0]).all(|(point, expected)| {
                object(point).is_some_and(|point| point.get_number("Hrzn") == Some(expected) && point.get_number("Vrtc") == Some(expected))
            }))
}

fn shadow(d: &Descriptor, scale: f64, global_angle: Option<f64>) -> Option<Shadow> {
    if number(d, "Nose", 0.0)? != 0.0 || !d.get("TrnS").is_none_or(is_linear_contour) {
        return None;
    }
    let angle = if d.get_bool("uglg") == Some(true) { global_angle } else { None }.or_else(|| number(d, "lagl", 120.0))?.to_radians();
    let distance = pixels(d, "Dstn", 0.0, scale)?;
    let opacity = (number(d, "Opct", 100.0)? / 100.0).clamp(0.0, 1.0);
    Some(Shadow {
        color: read_color(d)?.with_alpha(opacity as f32),
        offset: (-angle.cos() * distance, angle.sin() * distance),
        radius: pixels(d, "blur", 0.0, scale)?,
        spread: pixels(d, "Ckmt", 0.0, scale)?,
        blend: blend(d)?,
        show_behind: d.get_bool("layerConceals") == Some(false),
    })
}

fn outer_glow(d: &Descriptor, scale: f64) -> Option<OuterGlow> {
    if d.get("Grad").is_some() || !d.get("TrnS").is_none_or(is_linear_contour) {
        return None;
    }
    let technique = d.get_enum("GlwT");
    let is_precise = match technique.as_deref().unwrap_or("SfBL") {
        "SfBL" => false,
        "PrBL" => true,
        _ => return None,
    };
    let opacity = (number(d, "Opct", 100.0)? / 100.0).clamp(0.0, 1.0);
    Some(OuterGlow {
        preview: Shadow {
            color: read_color(d)?.with_alpha(opacity as f32),
            offset: (0.0, 0.0),
            radius: pixels(d, "blur", 0.0, scale)?,
            spread: pixels(d, "Ckmt", 0.0, scale)?,
            blend: blend(d)?,
            show_behind: false,
        },
        range: number(d, "Inpr", 50.0)?.clamp(0.0, 100.0),
        jitter: number(d, "ShdN", 0.0)?.clamp(0.0, 100.0),
        noise: number(d, "Nose", 0.0)?.clamp(0.0, 100.0),
        is_precise,
        is_antialiased: d.get_bool("AntA") == Some(true),
    })
}

fn has_shaped_fill(node: &Node) -> bool {
    node.fills.iter().any(|paint| paint.visible)
        && node.fills.iter().all(|paint| matches!(paint.kind, PaintKind::Solid { .. } | PaintKind::Gradient(_)))
}

fn stroke(node: &mut Node, d: &Descriptor, scale: f64) -> Option<()> {
    // A native shape stroke on a raster rectangle would trace its bounds, rather than its alpha.
    if !has_shaped_fill(node) || !node.strokes.is_empty() {
        return None;
    }
    let weight = pixels(d, "Sz  ", 0.0, scale)?;
    if weight == 0.0 {
        return Some(());
    }
    let align = match d.get_enum("Styl").as_deref().unwrap_or("OutF") {
        "InsF" => StrokeAlign::Inside,
        "CtrF" => StrokeAlign::Center,
        "OutF" => StrokeAlign::Outside,
        _ => return None,
    };
    let mut paint = match d.get_enum("PntT").as_deref().unwrap_or("SClr") {
        "SClr" => Paint::solid(read_color(d)?),
        "GrFl" => Paint::gradient(gradient(d)?),
        _ => return None,
    };
    set_paint_style(&mut paint, d)?;
    node.strokes.push(paint);
    node.stroke.align = align;
    node.stroke.weight = weight;
    Some(())
}

fn overlay(node: &mut Node, d: &Descriptor, paint: impl FnOnce() -> Option<Paint>) -> Option<()> {
    if !has_shaped_fill(node) {
        return None;
    }
    let mut paint = paint()?;
    set_paint_style(&mut paint, d)?;
    let is_opaque = match &paint.kind {
        PaintKind::Solid { .. } => true,
        PaintKind::Gradient(gradient) => gradient.stops.iter().all(|stop| stop.color.a == 1.0),
        _ => false,
    };
    if is_opaque && paint.opacity == 1.0 && paint.blend == BlendMode::Normal {
        node.fills.clear();
    }
    node.fills.push(paint);
    Some(())
}

fn set_paint_style(paint: &mut Paint, d: &Descriptor) -> Option<()> {
    paint.opacity = (number(d, "Opct", 100.0)? / 100.0).clamp(0.0, 1.0) as f32;
    paint.blend = blend(d)?;
    Some(())
}

fn color_stops(d: &Descriptor, key: &str, read: impl Fn(&Descriptor) -> Option<Color>) -> Option<Vec<ColorStop>> {
    let Some(Value::List(stops)) = d.get(key) else { return Some(Vec::new()) };
    if stops.len() > craft_psd::grd::MAX_STOPS {
        return None;
    }
    let mut stops = stops
        .iter()
        .map(|stop| {
            let stop = object(stop)?;
            if number(stop, "Mdpn", 50.0)? != 50.0 {
                return None;
            }
            let position = (number(stop, "Lctn", f64::NAN)? / 4096.0).clamp(0.0, 1.0) as f32;
            Some(ColorStop { position, color: read(stop)? })
        })
        .collect::<Option<Vec<_>>>()?;
    stops.sort_by(|a, b| a.position.total_cmp(&b.position));
    Some(stops)
}

fn gradient(d: &Descriptor) -> Option<Gradient> {
    if d.get_enum("Type").as_deref().unwrap_or("Lnr ") != "Lnr " || d.get_bool("Algn") == Some(false) {
        return None;
    }
    let definition = d.get_object("Grad")?;
    if definition.get_enum("GrdF").as_deref() == Some("ClNs") {
        return None;
    }
    let mut stops = color_stops(definition, "Clrs", read_color)?;
    if stops.is_empty() {
        return None;
    }
    let opacity =
        color_stops(definition, "Trns", |stop| Some(Color::WHITE.with_alpha((number(stop, "Opct", 100.0)? / 100.0).clamp(0.0, 1.0) as f32)))?;
    if !opacity.is_empty() {
        let extra: Vec<_> = opacity
            .iter()
            .filter(|stop| !stops.iter().any(|color| color.position == stop.position))
            .map(|stop| ColorStop { position: stop.position, color: sample_sorted(&stops, stop.position).with_alpha(stop.color.a) })
            .collect();
        for stop in &mut stops {
            stop.color = stop.color.with_alpha(sample_sorted(&opacity, stop.position).a);
        }
        stops.extend(extra);
    }
    if d.get_bool("Rvrs") == Some(true) {
        stops.reverse();
        for stop in &mut stops {
            stop.position = 1.0 - stop.position;
        }
    }
    stops.sort_by(|a, b| a.position.total_cmp(&b.position));

    let angle = number(d, "Angl", 0.0)?.to_radians();
    let scale = (number(d, "Scl ", 100.0)? / 100.0).clamp(0.01, 10.0);
    let (sin, cos) = angle.sin_cos();
    let offset = d.get_object("Ofst");
    let x = 0.5 + number(offset.unwrap_or(d), "Hrzn", 0.0)? / 100.0;
    let y = 0.5 + number(offset.unwrap_or(d), "Vrtc", 0.0)? / 100.0;
    let from = (x - scale * cos / 2.0, y - scale * sin / 2.0);
    let to = (x + scale * cos / 2.0, y + scale * sin / 2.0);
    let width = (from.0 - scale * sin, from.1 + scale * cos);
    Some(Gradient { kind: GradientKind::Linear, from, to, width, stops })
}
