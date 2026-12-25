use figcraft_doc::{LetterSpacing, LineHeight, TextAlignH, TextCase, TextData, TextDecoration};

use super::{blocks::parts, number, px, quoted};

pub(super) fn is_typography(key: &str) -> bool {
    key.starts_with("font-") || key.starts_with("text-") || matches!(key, "letter-spacing" | "line-height" | "content")
}

pub(in crate::cmd::edit) fn apply(text: &mut TextData, key: &str, value: &str) -> Option<()> {
    let style = &mut text.style;
    match key {
        "content" => {
            let content = quoted(value);
            if content.len() == value.len() || content.contains('\\') {
                return None;
            }
            text.characters = content.into();
        }
        "font-family" => {
            let mut families = parts(value, b',').map(quoted);
            let first = families.next()?;
            style.font_family =
                if figcraft_text::has_family(first) { first } else { families.find(|f| figcraft_text::has_family(f)).unwrap_or(first) }.to_owned();
        }
        "font-size" => style.font_size = px(value).filter(|n| *n > 0.0)?,
        "font-style" => {
            let regular = style.font_style.trim_end_matches(" Italic").trim_end_matches("Italic").trim();
            let weight = if regular.is_empty() { "Regular" } else { regular };
            style.font_style = match value {
                "normal" => weight.to_owned(),
                "italic" if weight == "Regular" => "Italic".into(),
                "italic" => format!("{weight} Italic"),
                _ => return None,
            };
        }
        "font-weight" => {
            let weight = match value {
                "normal" => 400,
                "bold" => 700,
                _ => value.parse::<u16>().ok().filter(|n| (1..=1000).contains(n))?,
            };
            let name = match weight {
                1..=149 => "Thin",
                150..=249 => "Extra Light",
                250..=349 => "Light",
                350..=449 => "Regular",
                450..=549 => "Medium",
                550..=649 => "Semi Bold",
                650..=749 => "Bold",
                750..=849 => "Extra Bold",
                _ => "Black",
            };
            style.font_style = if style.italic() { format!("{name} Italic") } else { name.to_owned() };
            style.variations.insert("wght".into(), f64::from(weight));
        }
        "line-height" => {
            style.line_height = if value == "normal" {
                LineHeight::Auto
            } else if let Some(n) = value.strip_suffix('%').and_then(number).filter(|n| *n >= 0.0) {
                LineHeight::Percent(n)
            } else if let Some(n) = number(value).filter(|n| *n >= 0.0) {
                LineHeight::Percent(n * 100.0)
            } else {
                LineHeight::Pixels(px(value).filter(|n| *n >= 0.0)?)
            }
        }
        "letter-spacing" => {
            style.letter_spacing = if value == "normal" {
                LetterSpacing::default()
            } else if let Some(n) = value.strip_suffix("em").and_then(number) {
                LetterSpacing::Percent(n * 100.0)
            } else {
                LetterSpacing::Pixels(px(value)?)
            }
        }
        "text-align" => {
            text.align_h = match value {
                "left" | "start" => TextAlignH::Left,
                "right" | "end" => TextAlignH::Right,
                "center" => TextAlignH::Center,
                "justify" => TextAlignH::Justified,
                _ => return None,
            }
        }
        "text-decoration" | "text-decoration-line" => {
            style.decoration = match value {
                "none" => TextDecoration::None,
                "underline" => TextDecoration::Underline,
                "line-through" => TextDecoration::Strikethrough,
                _ => return None,
            }
        }
        "text-transform" => {
            style.case = match value {
                "none" => TextCase::Original,
                "uppercase" => TextCase::Upper,
                "lowercase" => TextCase::Lower,
                "capitalize" => TextCase::Title,
                _ => return None,
            }
        }
        _ => return None,
    }
    Some(())
}
