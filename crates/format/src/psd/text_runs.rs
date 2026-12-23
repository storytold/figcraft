use std::collections::{BTreeMap, BTreeSet};

use craft_psd::engine_data::Value;
use figcraft_doc::color::{Color, Paint};
use figcraft_doc::{LetterSpacing, LineHeight, StyleRun, TextCase, TextData, TextDecoration, TextPosition, TextStyle};

use super::Warning;

pub(super) fn read(
    engine: &Value,
    text: &mut TextData,
    name: &str,
    base_color: Color,
    resolve: &mut dyn FnMut(&str) -> (String, String, bool),
    warnings: &mut Vec<Warning>,
) -> Option<Color> {
    let runs = engine.get("EngineDict").unwrap_or(engine).get("StyleRun")?;
    let styles = runs.get("RunArray")?.as_array()?;
    let lengths = runs.get("RunLengthArray").and_then(Value::as_array);
    let ranges = character_ranges(&text.characters, styles.len(), lengths)?;
    let resources = engine.get("ResourceDict").or_else(|| engine.get("DocumentResources"));
    let normal = resources.and_then(|r| {
        let index = r.get("TheNormalStyleSheet").and_then(Value::as_i64).and_then(|i| usize::try_from(i).ok()).unwrap_or(0);
        r.get("StyleSheetSet")?.index(index)?.get("StyleSheetData")
    });
    let default = runs.path(&["DefaultRunData", "StyleSheet", "StyleSheetData"]);
    let fonts = resources.and_then(|r| r.get("FontSet"));
    let mut resolved = BTreeMap::new();
    let mut font_warnings = BTreeSet::new();
    let mut has_unmapped = false;
    let mut first_color = None;
    let base_style = text.style.clone();
    for ((start, end), run) in ranges.into_iter().zip(styles) {
        if start == end {
            continue;
        }
        let attributes = run.path(&["StyleSheet", "StyleSheetData"]);
        let attrs = Attributes { sources: [attributes, default, normal] };
        let mut style = attrs.style(&base_style);
        if let Some(font) = attrs
            .get("Font")
            .and_then(Value::as_i64)
            .and_then(|i| usize::try_from(i).ok())
            .and_then(|i| fonts?.index(i)?.get("Name")?.as_str())
            .map(|font| font.trim_end_matches('\0'))
            .filter(|font| !font.is_empty())
        {
            let (family, style_name, is_fallback) = resolved.entry(font).or_insert_with(|| resolve(font));
            style.font_family.clone_from(family);
            style.font_style.clone_from(style_name);
            if *is_fallback && font_warnings.insert(font) {
                warnings
                    .push(Warning { layer: format!("{name} · {font} → {family} {style_name}"), reason: "The font was replaced by a local font" });
            }
        }
        let color = attrs.color().unwrap_or(base_color);
        let first = *first_color.get_or_insert(color);
        if color != first {
            style.fills = Some(vec![Paint::solid(color)]);
        }
        has_unmapped |= attrs.has_unmapped_style()
            || attrs.flag("FauxBold")
            || attrs.flag("FauxItalic")
            || attrs.number("BaselineShift").is_some_and(|n| n != 0.0)
            || ["HorizontalScale", "VerticalScale"].iter().any(|key| attrs.number(key).is_some_and(|n| n != 1.0));
        if start == 0 {
            text.style = style;
        } else if style != text.style {
            text.runs.push(StyleRun { start, end, style });
        }
    }
    text.normalize();
    if has_unmapped {
        warnings.push(Warning::new(name, "Some PSD character formatting was simplified"));
    }
    first_color
}

fn character_ranges(text: &str, count: usize, lengths: Option<&[Value]>) -> Option<Vec<(usize, usize)>> {
    if count == 0 || count > 4096 {
        return None;
    }
    if count == 1 {
        return Some(vec![(0, text.chars().count())]);
    }
    let lengths = lengths.filter(|lengths| lengths.len() == count)?;
    let mut offsets = Vec::with_capacity(text.len() + 1);
    offsets.push(0);
    for c in text.chars() {
        offsets.push(offsets.last().copied()? + c.len_utf16());
    }
    let authored_len = offsets.last().copied()?;
    let mut ranges = Vec::with_capacity(count);
    let mut units: usize = 0;
    let mut start = 0;
    for length in lengths {
        units = units.checked_add(usize::try_from(length.as_i64()?).ok()?)?;
        if units > authored_len + 1 {
            return None;
        }
        let end = offsets.binary_search(&units.min(authored_len)).ok()?;
        ranges.push((start, end));
        start = end;
    }
    (units >= authored_len).then_some(ranges)
}

struct Attributes<'a> {
    sources: [Option<&'a Value>; 3],
}

impl<'a> Attributes<'a> {
    fn get(&self, key: &str) -> Option<&'a Value> {
        self.sources.iter().flatten().find_map(|source| source.get(key))
    }

    fn number(&self, key: &str) -> Option<f64> {
        self.get(key).and_then(Value::as_f64).filter(|n| n.is_finite())
    }

    fn flag(&self, key: &str) -> bool {
        self.get(key).and_then(Value::as_bool) == Some(true)
    }

    fn style(&self, base: &TextStyle) -> TextStyle {
        let mut style = base.clone();
        style.font_size = self.number("FontSize").filter(|n| *n > 0.0).map_or(base.font_size, |n| n.min(10_000.0));
        style.letter_spacing = self.number("Tracking").map_or(base.letter_spacing, |n| LetterSpacing::Percent(n.clamp(-100_000.0, 100_000.0) / 10.0));
        style.line_height = match self.get("AutoLeading").and_then(Value::as_bool) {
            Some(true) => LineHeight::Auto,
            Some(false) => self.number("Leading").filter(|n| *n > 0.0).map_or(LineHeight::Auto, |n| LineHeight::Pixels(n.min(100_000.0))),
            None => base.line_height,
        };
        style.case = match self.number("FontCaps") {
            Some(1.0) => TextCase::SmallCaps,
            Some(2.0) => TextCase::Upper,
            _ => TextCase::Original,
        };
        style.position = match self.number("FontBaseline") {
            Some(1.0) => TextPosition::Superscript,
            Some(2.0) => TextPosition::Subscript,
            _ => TextPosition::None,
        };
        style.decoration = if self.flag("Underline") {
            TextDecoration::Underline
        } else if self.flag("Strikethrough") {
            TextDecoration::Strikethrough
        } else {
            TextDecoration::None
        };
        style
    }

    fn color(&self) -> Option<Color> {
        let fill = self.get("FillColor")?;
        let [a, r, g, b, ..] = fill.get("Values")?.as_array()? else { return None };
        if fill.get("Type").and_then(Value::as_i64).is_some_and(|kind| kind != 1) {
            return None;
        }
        let unit = |value: &Value| Some(value.as_f64()?.clamp(0.0, 1.0) as f32);
        let alpha = if self.get("FillFlag").and_then(Value::as_bool) == Some(false) { 0.0 } else { unit(a)? };
        Some(Color::new(unit(r)?, unit(g)?, unit(b)?, alpha))
    }

    fn has_unmapped_style(&self) -> bool {
        self.flag("StrokeFlag") || (self.flag("Underline") && self.flag("Strikethrough"))
    }
}
