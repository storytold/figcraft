//! Images and paints. An image is a data URI or a local file, read under the automation read
//! roots like `image.place`; nothing is fetched.
use std::collections::BTreeMap;
use std::path::PathBuf;

use base64::Engine as _;
use figcraft_color::{ImageScaleMode, Paint, PaintKind};
use figcraft_doc::Document;

use super::{Notes, function, paint, parts, quoted};

/// Pixels all images of a page may hold together.
const MAX_PIXELS: u64 = 96_000_000;

#[derive(Clone)]
pub(super) enum Picture {
    Raster { image: String, width: f64, height: f64 },
    Svg(String),
}

pub(super) struct Pictures {
    /// The folder relative names start from: the HTML file's own.
    base: Option<PathBuf>,
    pixels: u64,
    seen: BTreeMap<String, Result<Picture, String>>,
}

/// `%20` and the like in a file name or data URI.
fn percent_decoded(s: &str) -> Vec<u8> {
    let hex = |b: Option<&u8>| b.and_then(|b| char::from(*b).to_digit(16));
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(b) = bytes.get(i) {
        match (b, hex(bytes.get(i + 1)), hex(bytes.get(i + 2))) {
            (b'%', Some(hi), Some(lo)) => {
                out.push((hi * 16 + lo) as u8);
                i += 3;
            }
            _ => {
                out.push(*b);
                i += 1;
            }
        }
    }
    out
}

impl Pictures {
    pub fn new(base: Option<PathBuf>) -> Self {
        Self { base, pixels: MAX_PIXELS, seen: BTreeMap::new() }
    }

    fn bytes(&self, src: &str) -> Result<Vec<u8>, String> {
        if let Some((head, data)) = src.strip_prefix("data:").and_then(|d| d.split_once(',')) {
            if !head.ends_with(";base64") {
                return Ok(percent_decoded(data));
            }
            let data: String = data.chars().filter(|c| !c.is_whitespace()).collect();
            return base64::engine::general_purpose::STANDARD.decode(data).map_err(|_| "its base64 data is damaged".into());
        }
        let name = src.strip_prefix("file:///").map_or(src, |p| if p.as_bytes().get(1) == Some(&b':') { p } else { src.get(7..).unwrap_or(p) });
        let name = String::from_utf8(percent_decoded(name)).map_err(|_| "its name is not text".to_string())?;
        // `http://…`, `//host/…`, `\\server\…`: a drive letter is the only thing before a colon.
        let scheme = name.split_once(':').is_some_and(|(s, _)| s.len() > 1 && s.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)));
        let slash = |c: char| matches!(c, '/' | '\\');
        if scheme || (name.starts_with(slash) && name.get(1..).is_some_and(|r| r.starts_with(slash))) {
            return Err("only local files and data URIs are read, nothing is loaded from the network".into());
        }
        let path = self.base.as_ref().map_or_else(|| PathBuf::from(&name), |b| b.join(&name));
        crate::cmd::create::read_path(&path.to_string_lossy()).map_err(|e| e.to_string())
    }

    fn read(&mut self, src: &str, doc: &mut Document) -> Result<Picture, String> {
        let bytes = self.bytes(src)?;
        if let Some(svg) = std::str::from_utf8(&bytes).ok().filter(|t| figcraft_svg::looks_like_svg(t)) {
            return Ok(Picture::Svg(svg.to_string()));
        }
        let (w, h) = figcraft_render::images::dimensions(&bytes).ok_or("it is not an image FigCraft reads")?;
        self.pixels = self.pixels.checked_sub(u64::from(w) * u64::from(h)).ok_or("the page's images hold too many pixels together")?;
        let (image, w, h) = crate::cmd::create::add_readable_image(doc, bytes)?;
        Ok(Picture::Raster { image, width: w.into(), height: h.into() })
    }

    /// The picture `src` names; one that can't be used is noted with the reason.
    pub fn get(&mut self, src: &str, doc: &mut Document, notes: &mut Notes) -> Option<Picture> {
        let found = match self.seen.get(src) {
            Some(found) => found.clone(),
            None => {
                let found = self.read(src, doc);
                self.seen.insert(src.to_string(), found.clone());
                found
            }
        };
        let name: String = if src.starts_with("data:") { "data URI".into() } else { src.chars().take(120).collect() };
        found.map_err(|why| notes.add(&format!("an image is missing: {why}"), &name)).ok()
    }
}

/// An image paint that shows the whole picture stretched over the box.
pub(super) fn stretched(image: String) -> Paint {
    let mut p = Paint::image(image, ImageScaleMode::Crop);
    if let PaintKind::Image(i) = &mut p.kind {
        i.crop = Some([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    }
    p
}

/// What an image that can't be shown leaves in its place, as everywhere in FigCraft.
pub(super) fn missing(doc: &mut Document) -> Option<Paint> {
    let (image, _, _) = figcraft_format::add_image(doc, figcraft_format::rest::missing_image_placeholder()?.to_vec()).ok()?;
    Some(Paint::image(image, ImageScaleMode::Fill))
}

/// The fills `background-image` stands for on a box of `size`, the lowest first.
pub(super) fn backgrounds(
    value: &str,
    fit: Option<&str>,
    size: (f64, f64),
    doc: &mut Document,
    pictures: &mut Pictures,
    (notes, who): (&mut Notes, &str),
) -> Vec<Paint> {
    let mut out = Vec::new();
    for layer in parts(value, b',').filter(|l| *l != "none") {
        if let Some(gradient) = function(layer, "linear-gradient").and_then(|args| paint::linear(args, size)) {
            out.push(Paint::gradient(gradient));
        } else if let Some(src) = function(layer, "url").map(quoted) {
            let image = match pictures.get(src, doc, notes) {
                Some(Picture::Raster { image, .. }) => image,
                Some(Picture::Svg(_)) => {
                    notes.add("an SVG as a background is left out: place it as an <img>", who);
                    continue;
                }
                None => {
                    out.extend(missing(doc));
                    continue;
                }
            };
            out.push(match fit {
                Some("cover") => Paint::image(image, ImageScaleMode::Fill),
                Some("contain") => Paint::image(image, ImageScaleMode::Fit),
                Some("100% 100%") => stretched(image),
                None | Some("auto") => Paint::image(image, ImageScaleMode::Tile),
                Some(other) => {
                    notes.add(&format!("`background-size: {other}` is not supported: the image covers the box"), who);
                    Paint::image(image, ImageScaleMode::Fill)
                }
            });
        } else {
            let kind = layer.split('(').next().unwrap_or(layer);
            notes.add(&format!("`background-image: {kind}()` is not supported as written"), who);
        }
    }
    out.reverse();
    out
}
