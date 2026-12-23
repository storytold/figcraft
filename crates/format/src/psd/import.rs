use std::collections::BTreeMap;
use std::sync::Arc;

use craft_psd::{ColorMode, Layer, LayerNode, LayerRecord, PsdFile, RgbaImage, SectionType, Version};
use figcraft_doc::color::{BlendMode, ImageScaleMode, Paint};
use figcraft_doc::geom::Affine;
use figcraft_doc::{ImageData, Node, NodeId, NodeKind};
use image::ImageEncoder as _;

use super::editable::{basic_shape, editable_text};
use super::{Error, MAX_DEPTH, MAX_FILE_BYTES, MAX_LAYERS, MAX_TOTAL_PIXELS, Progress, Stage, Warning, dimensions, effects, import_blend};

/// A leaf and the optional anchor of point text in document coordinates.
type ImportedLeaf = (Node, Option<(f64, f64)>);

pub struct ImportedLayer {
    pub node: Node,
    pub children: Vec<ImportedLayer>,
    pub point_origin: Option<(f64, f64)>,
}

pub struct Imported {
    pub width: u32,
    pub height: u32,
    pub layers: Vec<ImportedLayer>,
    pub images: BTreeMap<String, ImageData>,
    pub warnings: Vec<Warning>,
    pub layer_count: usize,
}

fn limit(file: &PsdFile, canvas: u64) -> Result<u64, Error> {
    let mut count = 0;
    let mut pixels = canvas.checked_mul(u64::from(file.header.channels.max(4))).ok_or(Error::Pixels)?;
    for layer in file.layers() {
        if layer.section_type() != SectionType::BoundingDivider {
            count += 1;
        }
        let (w, h) = layer.rect.size()?;
        let channels = layer.channels.iter().filter(|c| c.id >= -1).count().max(4) as u64;
        pixels = pixels.checked_add(w as u64 * h as u64 * channels).ok_or(Error::Pixels)?;
        for channel in layer.channels.iter().filter(|c| c.id < -1) {
            let (w, h) = layer.channel_rect(channel.id).size()?;
            pixels = pixels.checked_add(w as u64 * h as u64).ok_or(Error::Pixels)?;
        }
        if count > MAX_LAYERS {
            return Err(Error::LayerCount);
        }
        if pixels > MAX_TOTAL_PIXELS * 4 {
            return Err(Error::Pixels);
        }
    }
    if pixels > MAX_TOTAL_PIXELS * 4 {
        return Err(Error::Pixels);
    }
    Ok((MAX_TOTAL_PIXELS * 4 - pixels) / 4)
}

pub fn read(
    bytes: &[u8],
    mut update: impl FnMut(Progress) -> Result<(), Error>,
    scan_fonts: impl FnOnce(),
    mut resolve_font: impl FnMut(&str) -> (String, String, bool),
) -> Result<Imported, Error> {
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(Error::FileSize);
    }
    update(Progress { stage: Stage::Parse, done: 0, total: 0 })?;
    // Read the version/mode/dimensions up front, before craft-psd checks compressed streams.
    let header = craft_psd::HeadView::from_bytes(bytes)?.header;
    if header.version != Version::Psd {
        return Err(Error::Version);
    }
    if header.color_mode != ColorMode::Rgb || header.depth != 8 {
        return Err(Error::ColorMode);
    }
    let (width, height) = (header.width, header.height);
    let area = dimensions(width, height)?;
    if area * u64::from(header.channels.max(4)) > MAX_TOTAL_PIXELS * 4 {
        return Err(Error::Pixels);
    }
    // The callback runs after the layer records and before decoding the merged composite.
    let mut preflight = Ok(0);
    let file = PsdFile::from_bytes_and_merged_preflight(
        bytes,
        |file| {
            preflight = limit(file, area);
            if preflight.is_err() {
                return Err(craft_psd::PsdError::LimitExceeded("PSD transfer budget"));
            }
            Ok(false)
        },
        |_| false,
    );
    let mask_pixels = preflight?;
    let (file, _) = file?;
    let tree = file.layer_tree_max_depth(MAX_DEPTH);
    let total = tree.iter().map(LayerNode::count).sum();
    let expected = file.layers().iter().filter(|l| l.section_type() != SectionType::BoundingDivider).count();
    if total != expected {
        return Err(Error::Nesting);
    }

    if file.layers().iter().any(|l| l.block(b"TySh").is_some()) {
        update(Progress { stage: Stage::Fonts, done: 0, total: 0 })?;
        scan_fonts();
    }
    let mut out = Imported { width, height, layers: Vec::new(), images: BTreeMap::new(), warnings: Vec::new(), layer_count: 0 };
    let mut conversion = Conversion {
        out: &mut out,
        file: &file,
        update: &mut update,
        resolve_font: &mut resolve_font,
        total,
        done: 0,
        has_content: false,
        mask_pixels,
        global_light: effects::global_light(&file),
    };
    let mut layers = conversion.layers(&tree)?;
    if !conversion.has_content {
        layers = vec![conversion.composite()?];
        conversion.out.layer_count = 1;
    }
    out.layers = layers;
    Ok(out)
}

struct Conversion<'a> {
    out: &'a mut Imported,
    file: &'a PsdFile,
    update: &'a mut dyn FnMut(Progress) -> Result<(), Error>,
    resolve_font: &'a mut dyn FnMut(&str) -> (String, String, bool),
    total: usize,
    done: usize,
    has_content: bool,
    mask_pixels: u64,
    global_light: Option<f64>,
}

impl Conversion<'_> {
    fn layers(&mut self, tree: &[LayerNode]) -> Result<Vec<ImportedLayer>, Error> {
        let mut result = Vec::with_capacity(tree.len());
        for entry in tree {
            (self.update)(Progress { stage: Stage::ImportLayers, done: self.done, total: self.total })?;
            self.done += 1;
            let layer = self.file.layer(entry.index()).ok_or(Error::Corrupt)?;
            let record = layer.record;
            let name = record.name();
            let node = if entry.is_group() { Some((Node::new(NodeId(0), NodeKind::Group, &name, 0.0, 0.0), None)) } else { self.leaf(layer, &name)? };
            if let Some((mut node, point_origin)) = node {
                self.layer_props(&mut node, record);
                let children = if entry.is_group() { self.group_layers(layer, &name, entry.children())? } else { Vec::new() };
                self.has_content |= !entry.is_group();
                self.out.layer_count += 1;
                result.push(ImportedLayer { node, children, point_origin });
            }
        }
        Ok(result)
    }

    fn layer_props(&mut self, node: &mut Node, record: &LayerRecord) {
        let blend = record.section_divider().and_then(|d| d.blend_mode).unwrap_or(record.blend_mode);
        if let Some(blend) = import_blend(blend) {
            node.blend = blend;
        } else {
            node.blend = BlendMode::Normal;
            self.out.warnings.push(Warning::new(&node.name, "The unsupported blend mode was replaced with Normal"));
        }
        node.opacity = f32::from(record.opacity) / 255.0;
        let fill_opacity = f32::from(record.fill_opacity()) / 255.0;
        if matches!(node.kind, NodeKind::Group) {
            node.opacity *= fill_opacity;
        } else {
            for fill in &mut node.fills {
                fill.opacity *= fill_opacity;
            }
        }
        node.visible = !record.flags.hidden();
        effects::apply(node, record, self.global_light, &mut self.out.warnings);
    }

    fn group_layers(&mut self, layer: Layer<'_>, name: &str, tree: &[LayerNode]) -> Result<Vec<ImportedLayer>, Error> {
        let mut children = self.layers(tree)?;
        if layer.record.block(b"vmsk").is_some() || layer.record.block(b"vsms").is_some() {
            self.out.warnings.push(Warning::new(name, "The unsupported group vector mask was omitted"));
        }
        let Some(mask) = layer.record.layer_mask() else { return Ok(children) };
        let flags = mask.real.map_or(mask.flags, |real| real.flags);
        if children.is_empty() || flags & craft_psd::LayerMask::FLAG_DISABLED != 0 {
            return Ok(children);
        }
        let (width, height) = (self.out.width, self.out.height);
        let area = u64::from(width) * u64::from(height);
        (self.update)(Progress { stage: Stage::ImportLayers, done: self.done, total: self.total })?;
        if area <= self.mask_pixels
            && mask.parameters.is_none()
            && flags & craft_psd::LayerMask::FLAG_RELATIVE == 0
            && let Some(Ok(mask)) = layer.user_mask()
        {
            let mut pixels = RgbaImage { left: 0, top: 0, width, height, data: vec![255; area as usize * 4] };
            apply_mask(&mut pixels, &mask, flags);
            let mut node = pixel_node(&mut self.out.images, "PSD Layer Mask", pixels)?;
            node.is_mask = true;
            children.insert(0, ImportedLayer { node, children: Vec::new(), point_origin: None });
            self.mask_pixels -= area;
        } else {
            self.out.warnings.push(Warning::new(name, "The unsupported group mask was omitted"));
        }
        Ok(children)
    }

    fn leaf(&mut self, layer: Layer<'_>, name: &str) -> Result<Option<ImportedLeaf>, Error> {
        let record = layer.record;
        let is_smart = [b"SoLd", b"SoLE", b"PlLd", b"plLd"].iter().any(|k| record.block(k).is_some());
        let has_vector = record.block(b"vmsk").is_some() || record.block(b"vsms").is_some();
        let has_mask = record.layer_mask().is_some_and(|m| m.flags & craft_psd::LayerMask::FLAG_DISABLED == 0);
        if record.adjustment().is_some() {
            self.out.warnings.push(Warning::new(name, "The unsupported adjustment layer was omitted"));
            return Ok(None);
        }
        if record.clipping != 0 {
            self.out.warnings.push(Warning::new(name, "The unsupported clipping relationship was omitted"));
        }
        if !has_mask && !is_smart {
            if let Some(node) = editable_text(record, name, self.resolve_font, &mut self.out.warnings) {
                return Ok(Some(node));
            }
            if let Some(node) = basic_shape(record, name, self.out.width, self.out.height) {
                return Ok(Some((node, None)));
            }
        }
        if has_mask || is_smart || has_vector || record.block(b"TySh").is_some() {
            self.out.warnings.push(Warning::new(name, "The layer was converted to pixels where available"));
        }
        if has_vector && (record.solid_color().is_none() || record.flags.pixel_data_irrelevant()) {
            self.out.warnings.push(Warning::new(name, "The vector mask could not be restored as an editable mask"));
        }
        let (width, height) = record.rect.size()?;
        if width == 0 || height == 0 || !record.channels.iter().any(|c| (0..=2).contains(&c.id)) {
            self.out.warnings.push(Warning::new(name, "This layer has no usable pixels or editable representation"));
            return Ok(None);
        }
        let mut pixel = layer.rgba8()?;
        if has_mask && let Some(mask) = layer.user_mask() {
            let flags = record.layer_mask().map_or(0, |m| m.real.map_or(m.flags, |r| r.flags));
            apply_mask(&mut pixel, &mask?, flags);
            if record.layer_mask().is_some_and(|m| m.parameters.is_some()) {
                self.out.warnings.push(Warning::new(name, "The mask was imported without its density or feather settings"));
            }
        } else if has_mask {
            self.out.warnings.push(Warning::new(name, "The unsupported layer mask was omitted"));
        }
        pixel_node(&mut self.out.images, name, pixel).map(|node| Some((node, None)))
    }

    fn composite(&mut self) -> Result<ImportedLayer, Error> {
        (self.update)(Progress { stage: Stage::ImportLayers, done: self.done, total: self.total })?;
        let image = self.file.composite_rgba8().map_err(|_| Error::Empty)?;
        self.out.warnings.push(Warning::new("", "The PSD has no importable layers; its merged image was imported"));
        let node = pixel_node(&mut self.out.images, "PSD merged appearance", image)?;
        Ok(ImportedLayer { node, children: Vec::new(), point_origin: None })
    }
}

fn apply_mask(image: &mut RgbaImage, mask: &craft_psd::GrayImage, flags: u8) {
    use craft_psd::LayerMask as M;
    if flags & M::FLAG_DISABLED != 0 {
        return;
    }
    let relative = flags & M::FLAG_RELATIVE != 0;
    let x0 = i64::from(image.left) - i64::from(mask.left) - if relative { i64::from(image.left) } else { 0 };
    let y0 = i64::from(image.top) - i64::from(mask.top) - if relative { i64::from(image.top) } else { 0 };
    let stride = image.width as usize;
    if stride == 0 {
        return;
    }
    for (i, pixel) in image.data.chunks_exact_mut(4).enumerate() {
        let x = x0 + (i % stride) as i64;
        let y = y0 + (i / stride) as i64;
        let mask_alpha = if (0..i64::from(mask.width)).contains(&x) && (0..i64::from(mask.height)).contains(&y) {
            mask.data.get(y as usize * mask.width as usize + x as usize).copied().unwrap_or(mask.default_value)
        } else {
            mask.default_value
        };
        let alpha = if flags & M::FLAG_INVERT != 0 { 255 - mask_alpha } else { mask_alpha };
        pixel[3] = ((u16::from(pixel[3]) * u16::from(alpha) + 127) / 255) as u8;
    }
}

fn pixel_node(images: &mut BTreeMap<String, ImageData>, name: &str, pixels: RgbaImage) -> Result<Node, Error> {
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(&pixels.data, pixels.width, pixels.height, image::ExtendedColorType::Rgba8)
        .map_err(|_| Error::Corrupt)?;
    let hash = crate::image_hash(&png);
    images.entry(hash.clone()).or_insert_with(|| ImageData::new(Arc::new(png), pixels.width, pixels.height));
    let mut node = Node::new(NodeId(0), NodeKind::Rectangle, name, f64::from(pixels.width), f64::from(pixels.height));
    node.transform = Affine::translate((f64::from(pixels.left), f64::from(pixels.top)));
    node.fills = vec![Paint::image(hash, ImageScaleMode::Fit)];
    Ok(node)
}
