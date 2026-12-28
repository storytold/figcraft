use craft_psd::builder::MaskSpec;
use craft_psd::descriptor::{Descriptor, Id, UnicodeString, Value, VersionedDescriptor};
use craft_psd::{ChannelData, Compression, LayerMask, MaskData, PsdBuilder, SectionType, TaggedBlock, Version};
use figcraft_doc::color::{BlendMode, Color, Gradient, GradientKind, Paint, PaintKind};
use figcraft_doc::{EffectKind, Node, Shadow, StrokeAlign, StrokeProps};

use super::Error;
use super::effects::{MAX_EFFECT_PIXELS, OUTER_GLOW_KEY, OuterGlow, STYLE_BLENDS, STYLE_KEYS};

#[derive(Clone, Default)]
pub struct LayerStyles {
    effects: Vec<(&'static str, Descriptor)>,
}

impl LayerStyles {
    pub fn shadows(node: &Node, scale: f64) -> Option<Self> {
        let mut styles = Self::default();
        let mut glow = node.plugin_data.get(OUTER_GLOW_KEY).and_then(|json| serde_json::from_str::<OuterGlow>(json).ok());
        for effect in node.effects.iter().filter(|effect| effect.visible) {
            if let EffectKind::DropShadow(shadow) = &effect.kind
                && glow.as_ref().is_some_and(|saved| &saved.preview == shadow)
                && let Some(saved) = glow.take()
            {
                styles.effects.push(("OrGl", outer_glow(&saved, scale)?));
                continue;
            }
            let (key, shadow) = match &effect.kind {
                EffectKind::DropShadow(shadow) => ("DrSh", shadow),
                EffectKind::InnerShadow(shadow) => ("IrSh", shadow),
                _ => return None,
            };
            styles.effects.push((key, shadow_style(key, shadow, scale)?));
        }
        Some(styles)
    }

    /// Return the colour of the base shape and attach only styles whose geometry can be represented.
    pub fn shape(&mut self, node: &Node, stroke_scale: Option<f64>, is_axis_aligned: bool) -> Option<Color> {
        let mut fills = node.fills.iter().filter(|paint| paint.visible && paint.opacity > 0.0);
        let first = fills.next()?;
        let (color, gradient) = match (&first.kind, fills.next()) {
            (PaintKind::Solid { .. }, overlay) if is_normal(first.blend) => (first.solid_color().filter(|color| color.a == 1.0)?, overlay),
            (PaintKind::Gradient(gradient), None)
                if first.opacity == 1.0 && is_normal(first.blend) && gradient.stops.iter().all(|stop| stop.color.a == 1.0) =>
            {
                (Color::BLACK, Some(first))
            }
            _ => return None,
        };
        if fills.next().is_some() {
            return None;
        }
        let gradient = match gradient {
            Some(paint) if is_axis_aligned => Some(gradient_style(paint)?),
            Some(_) => return None,
            None => None,
        };
        let mut strokes = node.strokes.iter().filter(|paint| paint.visible && paint.opacity > 0.0);
        let stroke = match strokes.next() {
            Some(paint) if strokes.next().is_none() => Some(stroke_style(paint, &node.stroke, stroke_scale?)?),
            Some(_) => return None,
            None => None,
        };
        self.effects.extend(gradient.map(|style| ("GrFl", style)));
        self.effects.extend(stroke.map(|style| ("FrFX", style)));
        Some(color)
    }

    pub fn block(self, is_group: bool) -> Option<TaggedBlock> {
        if self.effects.is_empty() {
            return None;
        }
        let mut descriptor = Descriptor::new("null").with("masterFXSwitch", Value::Boolean(true)).with("Scl ", percent(100.0));
        let mut is_multi = false;
        for (single, multi) in STYLE_KEYS {
            let mut styles = self.effects.iter().filter(|(key, _)| *key == single).map(|(_, style)| Value::Descriptor(style.clone()));
            let Some(first) = styles.next() else { continue };
            if let Some(second) = styles.next() {
                is_multi = true;
                descriptor = descriptor.with(multi, Value::List([first, second].into_iter().chain(styles).collect()));
            } else {
                descriptor = descriptor.with(single, first);
            }
        }
        if is_multi || is_group {
            descriptor = descriptor.with("numModifyingFX", Value::Integer(self.effects.len() as i32));
        }
        let mut data = 0u32.to_be_bytes().to_vec();
        data.extend(VersionedDescriptor::new(descriptor).to_bytes());
        let key = if is_group {
            *b"lfxs"
        } else if is_multi {
            *b"lmfx"
        } else {
            *b"lfx2"
        };
        Some(TaggedBlock::new(key, data))
    }
}

pub struct GroupStyle {
    pub effects: Option<TaggedBlock>,
    pub mask: Option<MaskSpec>,
}

/// The builder emits a folder's record after its children. The style list follows that same order.
pub fn append_group_styles(builder: PsdBuilder, groups: Vec<GroupStyle>) -> Result<Vec<u8>, Error> {
    if groups.iter().all(|group| group.effects.is_none() && group.mask.is_none()) {
        return builder.to_bytes().map_err(|_| Error::Encode);
    }
    let mut file = builder.build().map_err(|_| Error::Encode)?;
    let mut groups = groups.into_iter();
    for record in file.layers_mut().iter_mut().filter(|record| matches!(record.section_type(), SectionType::OpenFolder | SectionType::ClosedFolder)) {
        let style = groups.next().ok_or(Error::Encode)?;
        record.blocks.extend(style.effects);
        if let Some(mask) = style.mask {
            let (width, height) = mask.rect.size().map_err(|_| Error::Encode)?;
            let channel = ChannelData::encode(-2, Compression::Zip, &mask.data, width, height, 8, Version::Psd).map_err(|_| Error::Encode)?;
            record.channels.push(channel);
            let flags = if mask.disabled { LayerMask::FLAG_DISABLED } else { 0 };
            record.mask = MaskData::Mask(LayerMask::new(mask.rect, mask.default_color, flags));
        }
    }
    if groups.next().is_some() {
        return Err(Error::Encode);
    }
    file.to_bytes().map_err(|_| Error::Encode)
}

fn is_normal(blend: BlendMode) -> bool {
    matches!(blend, BlendMode::Normal | BlendMode::PassThrough)
}

fn enum_value(type_id: &str, value: &str) -> Value {
    Value::Enumerated { type_id: Id::new(type_id), value: Id::new(value) }
}

fn percent(value: f64) -> Value {
    Value::UnitFloat { unit: *b"#Prc", value }
}

fn pixels(value: f64) -> Option<Value> {
    (0.0..=MAX_EFFECT_PIXELS).contains(&value).then_some(Value::UnitFloat { unit: *b"#Pxl", value })
}

fn rgb(color: Color) -> Value {
    let color = color.sanitized();
    Value::Descriptor(
        Descriptor::new("RGBC")
            .with("Rd  ", Value::Double(f64::from(color.r) * 255.0))
            .with("Grn ", Value::Double(f64::from(color.g) * 255.0))
            .with("Bl  ", Value::Double(f64::from(color.b) * 255.0)),
    )
}

fn style(class: &str, opacity: f32, blend: BlendMode) -> Option<Descriptor> {
    if !opacity.is_finite() {
        return None;
    }
    let blend = if blend == BlendMode::PassThrough { BlendMode::Normal } else { blend };
    let mode = STYLE_BLENDS.iter().find_map(|&(name, mapped)| (mapped == blend).then_some(name))?;
    Some(
        Descriptor::new(class)
            .with("enab", Value::Boolean(true))
            .with("present", Value::Boolean(true))
            .with("showInDialog", Value::Boolean(true))
            .with("Md  ", enum_value("BlnM", mode))
            .with("Opct", percent(f64::from(opacity.clamp(0.0, 1.0)) * 100.0)),
    )
}

fn shadow_style(key: &str, shadow: &Shadow, scale: f64) -> Option<Descriptor> {
    let (x, y) = shadow.offset;
    let angle = y.atan2(-x).to_degrees().rem_euclid(360.0);
    let mut out = style(key, shadow.color.a, shadow.blend)?
        .with("Clr ", rgb(shadow.color))
        .with("uglg", Value::Boolean(false))
        .with("lagl", Value::UnitFloat { unit: *b"#Ang", value: angle })
        .with("Dstn", pixels(x.hypot(y) * scale)?)
        .with("blur", pixels(shadow.radius * scale)?)
        .with("Ckmt", pixels(shadow.spread * scale)?)
        .with("Nose", percent(0.0))
        .with("AntA", Value::Boolean(true))
        .with(
            "TrnS",
            Value::Descriptor(Descriptor::new("ShpC").with("Nm  ", Value::Text(UnicodeString::new("Linear"))).with("Crv ", Value::List(Vec::new()))),
        );
    if key == "DrSh" {
        out = out.with("layerConceals", Value::Boolean(!shadow.show_behind));
    }
    Some(out)
}

fn outer_glow(glow: &OuterGlow, scale: f64) -> Option<Descriptor> {
    let preview = &glow.preview;
    let technique = if glow.is_precise { "PrBL" } else { "SfBL" };
    Some(
        style("OrGl", preview.color.a, preview.blend)?
            .with("Clr ", rgb(preview.color))
            .with("GlwT", enum_value("BETE", technique))
            .with("blur", pixels(preview.radius * scale)?)
            .with("Ckmt", pixels(preview.spread * scale)?)
            .with("Nose", percent(glow.noise))
            .with("ShdN", percent(glow.jitter))
            .with("Inpr", percent(glow.range))
            .with("AntA", Value::Boolean(glow.is_antialiased))
            .with(
                "TrnS",
                Value::Descriptor(
                    Descriptor::new("ShpC").with("Nm  ", Value::Text(UnicodeString::new("Linear"))).with("Crv ", Value::List(Vec::new())),
                ),
            ),
    )
}

fn stroke_style(paint: &Paint, stroke: &StrokeProps, scale: f64) -> Option<Descriptor> {
    if *stroke != (StrokeProps { weight: stroke.weight, align: stroke.align, ..Default::default() }) || stroke.weight <= 0.0 {
        return None;
    }
    let align = match stroke.align {
        StrokeAlign::Inside => "InsF",
        StrokeAlign::Center => "CtrF",
        StrokeAlign::Outside => "OutF",
    };
    let color = paint.solid_color()?;
    Some(
        style("FrFX", color.a, paint.blend)?
            .with("Styl", enum_value("FStl", align))
            .with("PntT", enum_value("FrFl", "SClr"))
            .with("Clr ", rgb(color))
            .with("Sz  ", pixels(stroke.weight * scale)?)
            .with("overprint", Value::Boolean(false)),
    )
}

fn gradient_style(paint: &Paint) -> Option<Descriptor> {
    let PaintKind::Gradient(gradient) = &paint.kind else { return None };
    let (angle, scale, offset) = linear_geometry(gradient)?;
    let mut colors = Vec::with_capacity(gradient.stops.len());
    let mut alpha = Vec::with_capacity(gradient.stops.len());
    for stop in gradient.sorted_stops() {
        let location = Value::Integer((stop.position * 4096.0).round() as i32);
        colors.push(Value::Descriptor(
            Descriptor::new("Clrt")
                .with("Lctn", location.clone())
                .with("Mdpn", Value::Integer(50))
                .with("Type", enum_value("Clry", "UsrS"))
                .with("Clr ", rgb(stop.color)),
        ));
        alpha.push(Value::Descriptor(
            Descriptor::new("TrnS").with("Lctn", location).with("Mdpn", Value::Integer(50)).with("Opct", percent(f64::from(stop.color.a) * 100.0)),
        ));
    }
    let gradient = Descriptor::new("Grdn")
        .with("Nm  ", Value::Text(UnicodeString::new("Gradient")))
        .with("GrdF", enum_value("GrdF", "CstS"))
        .with("Intr", Value::Double(4096.0))
        .with("Clrs", Value::List(colors))
        .with("Trns", Value::List(alpha));
    Some(
        style("GrFl", paint.opacity, paint.blend)?
            .with("Grad", Value::Descriptor(gradient))
            .with("Type", enum_value("GrdT", "Lnr "))
            .with("Algn", Value::Boolean(true))
            .with("Rvrs", Value::Boolean(false))
            .with("Angl", Value::UnitFloat { unit: *b"#Ang", value: angle })
            .with("Scl ", percent(scale * 100.0))
            .with("Ofst", Value::Descriptor(Descriptor::new("Pnt ").with("Hrzn", percent(offset.0 * 100.0)).with("Vrtc", percent(offset.1 * 100.0)))),
    )
}

fn linear_geometry(gradient: &Gradient) -> Option<(f64, f64, (f64, f64))> {
    if gradient.kind != GradientKind::Linear || !(2..=craft_psd::grd::MAX_STOPS).contains(&gradient.stops.len()) {
        return None;
    }
    let (x, y) = gradient.from;
    let (dx, dy) = (gradient.to.0 - x, gradient.to.1 - y);
    let (wx, wy) = (gradient.width.0 - x, gradient.width.1 - y);
    let width = wx.hypot(wy);
    if width < 1e-6 || !width.is_finite() {
        return None;
    }
    // The width handle fixes the direction of a colour band. Removing skew along that
    // band leaves the same colours at the same positions in the shape's unit box.
    let (nx, ny) = (wy / width, -wx / width);
    let projection = dx * nx + dy * ny;
    let scale = projection.abs();
    let offset = (x + dx / 2.0 - 0.5, y + dy / 2.0 - 0.5);
    if !(0.01..=10.0).contains(&scale)
        || offset.0.abs() > 1.0
        || offset.1.abs() > 1.0
        || gradient.stops.iter().any(|stop| !(0.0..=1.0).contains(&stop.position))
    {
        return None;
    }
    let direction = projection.signum();
    Some(((ny * direction).atan2(nx * direction).to_degrees().rem_euclid(360.0), scale, offset))
}
