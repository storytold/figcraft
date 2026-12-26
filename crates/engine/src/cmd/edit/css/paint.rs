//! CSS Images Level 3, §3.1 (linear gradient geometry) and CSS Backgrounds Level 3.
use base64::Engine as _;
use figcraft_color::{Color, ColorStop, Gradient, GradientKind, ImageScaleMode, Paint};
use figcraft_doc::{Document, Effect, EffectKind, Shadow};

use super::{blocks::parts, number, px, quoted};

pub(super) const MISSING_IMAGE: &str = "referenced image is missing from the CSS clipboard";
pub(super) const INVALID_IMAGE: &str = "embedded image could not be decoded";

pub(super) const IMAGE_BUDGET: &str = "embedded images exceed the CSS paste pixel limit";

pub(super) struct ImageBudget {
    remaining: u64,
    seen: std::collections::BTreeMap<String, Result<String, &'static str>>,
}

impl ImageBudget {
    pub(super) fn new(remaining: u64) -> Self {
        Self { remaining, seen: Default::default() }
    }

    fn image(&mut self, url: &str, doc: &mut Document) -> Result<String, &'static str> {
        let (header, encoded) = url.split_once(',').filter(|(header, _)| header.starts_with("data:image/")).ok_or(MISSING_IMAGE)?;
        if !header.ends_with(";base64") {
            return Err(INVALID_IMAGE);
        }
        let bytes = base64::engine::general_purpose::STANDARD.decode(encoded).map_err(|_| INVALID_IMAGE)?;
        let hash = figcraft_format::image_hash(&bytes);
        if let Some(result) = self.seen.get(&hash) {
            return result.clone();
        }
        let result = self.decode(bytes, doc);
        self.seen.insert(hash, result.clone());
        result
    }

    fn decode(&mut self, bytes: Vec<u8>, doc: &mut Document) -> Result<String, &'static str> {
        let (w, h) = figcraft_render::images::dimensions(&bytes).ok_or(INVALID_IMAGE)?;
        self.remaining = self.remaining.checked_sub(u64::from(w) * u64::from(h)).ok_or(IMAGE_BUDGET)?;
        crate::cmd::create::add_readable_image(doc, bytes).map(|(key, _, _)| key).map_err(|_| INVALID_IMAGE)
    }
}

// Validate the declaration before it can displace a previous paint. Do not resolve
// URLs or spend any of the paste's image allowance on overridden declarations.
pub(super) fn valid_background(value: &str, shorthand: bool) -> bool {
    let mut layers = super::blocks::fields(value, b',').peekable();
    while let Some(layer) = layers.next() {
        if layer.is_empty() {
            return false;
        }
        if layer == "none" || (shorthand && layers.peek().is_none() && super::css_color(layer).is_some()) {
            continue;
        }
        if let Some(args) = function(layer, "linear-gradient") {
            if linear(args, (1., 1.)).is_none() {
                return false;
            }
        } else if !parts(layer, b' ').any(|token| function(token, "url").is_some()) {
            return false;
        }
    }
    true
}

pub(super) fn fills(value: &str, doc: &mut Document, size: (f64, f64), notes: &mut Vec<String>, budget: &mut ImageBudget) -> Vec<Paint> {
    let mut fills = Vec::new();
    for layer in parts(value, b',') {
        if let Some(color) = super::css_color(layer) {
            fills.push(Paint::solid(color));
        } else if let Some(args) = function(layer, "linear-gradient") {
            if let Some(gradient) = linear(args, size) {
                fills.push(Paint::gradient(gradient));
            } else {
                notes.push("unsupported linear gradient stops or direction".into());
            }
        } else if let Some(url) = parts(layer, b' ').find_map(|token| function(token, "url")).map(quoted) {
            let rest: Vec<_> = parts(layer, b' ').filter(|token| function(token, "url").is_none()).flat_map(|token| parts(token, b'/')).collect();
            let mode = if rest.contains(&"contain") { ImageScaleMode::Fit } else { ImageScaleMode::Fill };
            match budget.image(url, doc) {
                Ok(key) => fills.push(Paint::image(key, mode)),
                Err(issue) => {
                    notes.push(issue.into());
                    if let Some(placeholder) = figcraft_format::rest::missing_image_placeholder()
                        && let Ok((key, _, _)) = figcraft_format::add_image(doc, placeholder.to_vec())
                    {
                        fills.push(Paint::image(key, mode));
                    }
                }
            }
            for token in rest {
                if let Some(color) = super::css_color(token) {
                    fills.push(Paint::solid(color));
                } else if !matches!(token, "center" | "50%" | "/" | "cover" | "contain" | "no-repeat") {
                    notes.push("unsupported background image placement or repeat".into());
                }
            }
        } else if layer != "none" {
            notes.push("unsupported background paint".into());
        }
    }
    // In CSS the first background is at the front. FigCraft draws the last fill on top.
    fills.reverse();
    fills
}

pub(super) fn function<'a>(value: &'a str, name: &str) -> Option<&'a str> {
    value.strip_prefix(name)?.strip_prefix('(')?.strip_suffix(')').map(str::trim)
}

fn linear(value: &str, (w, h): (f64, f64)) -> Option<Gradient> {
    let mut args = super::blocks::fields(value, b',').peekable();
    let first = *args.peek()?;
    let angle = first.strip_suffix("deg").and_then(number).or(match first {
        "to top" => Some(0.0),
        "to right" => Some(90.0),
        "to bottom" => Some(180.0),
        "to left" => Some(270.0),
        _ => None,
    });
    if angle.is_some() {
        args.next();
    }
    let mut stops = Vec::new();
    let mut positions = Vec::new();
    for arg in args {
        let mut words = parts(arg, b' ');
        let color = super::css_color(words.next()?)?;
        let position = match words.next() {
            Some(p) => Some(number(p.strip_suffix('%')?).filter(|n| (0.0..=100.0).contains(n))? / 100.0),
            None => None,
        };
        if words.next().is_some() {
            return None;
        }
        stops.push(ColorStop { color, position: 0.0 });
        positions.push(position);
    }
    if stops.len() < 2 {
        return None;
    }
    positions[0].get_or_insert(0.0);
    positions.last_mut()?.get_or_insert(1.0);
    let mut anchor = 0;
    let mut last = positions[0]?;
    stops[0].position = last as f32;
    for (i, position) in positions.iter().enumerate().skip(1) {
        if let Some(pos) = position {
            let next = pos.max(last);
            for (j, stop) in stops.iter_mut().enumerate().take(i + 1).skip(anchor + 1) {
                stop.position = (last + (next - last) * (j - anchor) as f64 / (i - anchor) as f64) as f32;
            }
            anchor = i;
            last = next;
        }
    }
    let angle = angle.unwrap_or(180.0).to_radians();
    let (dx, dy) = (angle.sin(), -angle.cos());
    let (w, h) = (w.max(0.001), h.max(0.001));
    let length = dx.abs() * w + dy.abs() * h;
    let (x, y) = (dx * length / (2.0 * w), dy * length / (2.0 * h));
    let mut gradient = Gradient { kind: GradientKind::Linear, from: (0.5 - x, 0.5 - y), to: (0.5 + x, 0.5 + y), width: (0.0, 0.0), stops };
    gradient.square_linear_width(w, h);
    Some(gradient)
}

pub(super) fn shadow(value: &str, current_color: Color) -> Option<Effect> {
    let mut lengths = Vec::new();
    let mut color = current_color;
    let mut inset = false;
    for token in parts(value, b' ') {
        if token == "inset" {
            inset = true;
        } else if let Some(c) = super::css_color(token) {
            color = c;
        } else {
            lengths.push(px(token)?);
        }
    }
    if !(2..=4).contains(&lengths.len()) || lengths.get(2).is_some_and(|r| *r < 0.0) {
        return None;
    }
    let shadow = Shadow {
        color,
        offset: (lengths[0], lengths[1]),
        radius: lengths.get(2).copied().unwrap_or(0.0),
        spread: lengths.get(3).copied().unwrap_or(0.0),
        show_behind: !inset,
        ..Default::default()
    };
    Some(Effect { kind: if inset { EffectKind::InnerShadow(shadow) } else { EffectKind::DropShadow(shadow) }, visible: true })
}
