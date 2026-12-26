//! A panel may arrange its buttons as cards. Check the shallow subset of the widget
//! vocabulary before deserializing recursive WidgetNodes from untrusted input.
use serde::{Deserialize, Deserializer, de::Error};
use serde_json::Value;

use super::{MAX_CONTROLS, MAX_LABEL, MAX_PANEL_IMAGE_BYTES, MAX_PANEL_IMAGES, MAX_TEXT, Param, ParamKind, clean, first_duplicate};
use crate::widget::{MAX_NODES, WidgetKind, WidgetLayout, WidgetNode};

pub(super) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Box<WidgetNode>>, D::Error> {
    let Some(value) = Option::<Value>::deserialize(d)? else { return Ok(None) };
    shape(&value).map_err(D::Error::custom)?;
    serde_json::from_value(value).map(Some).map_err(D::Error::custom)
}

fn fields(node: &Value, allowed: &[&str]) -> Result<(), &'static str> {
    let object = node.as_object().ok_or("expected a view layer")?;
    if object.keys().any(|k| !allowed.contains(&k.as_str())) {
        return Err("unsupported panel view property");
    }
    Ok(())
}

fn shape(root: &Value) -> Result<(), &'static str> {
    fields(root, &["type", "layout", "gap", "children"])?;
    let cards = root["children"].as_array().ok_or("expected cards")?;
    if root["type"] != "frame" || cards.is_empty() || cards.len() > MAX_CONTROLS {
        return Err("expected a frame of cards");
    }
    let mut count = 1 + cards.len();
    let mut images = 0;
    for card in cards {
        fields(card, &["type", "target", "layout", "width", "padding", "gap", "radius", "fill", "children"])?;
        if card["type"] != "frame" {
            return Err("each card must be a frame");
        }
        let Some(children) = card.get("children") else { continue };
        let items = children.as_array().ok_or("expected an array of card contents")?;
        count += items.len();
        if count > MAX_NODES {
            return Err("too many layers in panel view");
        }
        for item in items {
            match item["type"].as_str() {
                Some("text") => fields(item, &["type", "text", "bold", "color"])?,
                Some("image") => {
                    images += 1;
                    if images > MAX_PANEL_IMAGES {
                        return Err("too many images in panel view");
                    }
                    fields(item, &["type", "name", "data", "width", "height"])?;
                }
                _ => return Err("a card can only contain text and images"),
            }
        }
    }
    Ok(())
}

pub(super) fn check(view: &mut WidgetNode, controls: &[Param]) -> Result<(), String> {
    if controls.len() != view.children.len()
        || controls.iter().any(|p| p.kind != ParamKind::Button)
        || first_duplicate(view.children.iter().map(|n| n.target.as_str())).is_some()
    {
        return Err("each panel button needs exactly one card".into());
    }
    range("gap", view.gap, 0.0, 24.0)?;
    for card in &mut view.children {
        if !controls.iter().any(|p| p.name == card.target) {
            return Err("a card target must name a panel button".into());
        }
        if card.layout == Some(WidgetLayout::Horizontal) || !matches!(card.fill.as_deref(), None | Some("field" | "panel")) {
            return Err("cards stack vertically and use field or panel fill".into());
        }
        range("width", card.width, 80.0, 320.0)?;
        range("gap", card.gap, 0.0, 24.0)?;
        range("padding", card.padding, 0.0, 16.0)?;
        range("radius", card.radius, 0.0, 16.0)?;
        for item in &mut card.children {
            check_item(item)?;
        }
    }
    Ok(())
}

fn range(name: &str, value: Option<f64>, min: f64, max: f64) -> Result<(), String> {
    if value.is_some_and(|v| !(min..=max).contains(&v)) {
        return Err(format!("view {name} must be between {min} and {max}"));
    }
    Ok(())
}

fn check_item(item: &mut WidgetNode) -> Result<(), String> {
    if item.kind == WidgetKind::Image {
        item.name = clean("image description", &item.name, MAX_LABEL)?;
        if item.name.is_empty() || item.data.is_empty() || item.data.len() / 4 * 3 > MAX_PANEL_IMAGE_BYTES + 3 {
            return Err("a card image needs a description and at most 256 KB of image data".into());
        }
        range("image width", item.width, 1.0, 320.0)?;
        range("image height", item.height, 1.0, 320.0)?;
    } else {
        item.text = clean("card text", &item.text, MAX_TEXT)?;
        if item.text.is_empty() || !matches!(item.color.as_deref(), None | Some("text" | "secondary")) {
            return Err("a caption needs text and a text or secondary colour".into());
        }
    }
    Ok(())
}
