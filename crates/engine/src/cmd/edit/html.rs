//! `node.createFromHtml`: HTML with CSS as editable layers. The page is parsed ([`dom`]), its
//! rules give every element a style ([`selector`], [`style`]), elements become frames with auto
//! layout and text layers ([`build`], [`text`], [`assets`]), and what a page only knows once it is
//! measured is settled last ([`settle`]). It is a layout importer, not a browser: what it does not
//! know is named in `warnings`.
mod assets;
mod build;
mod dom;
mod selector;
mod settle;
mod style;
#[cfg(test)]
mod tests;
mod text;

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::css::blocks::{MAX_BYTES, parts, pieces};
use super::css::paint::function;
use super::css::{css_color, number, paint, px, quoted, typography};
use crate::params::{boolean, get, num, num_or, string};
use crate::{Result, Session, bad};

const CMD: &str = "node.createFromHtml";
const DEFAULT_WIDTH: f64 = 1280.0;
const MAX_SIDE: f64 = 100_000.0;
/// Kinds of note one call returns.
const MAX_NOTES: usize = 200;

/// What was left out, each kind once with how often and a few examples.
#[derive(Default)]
struct Notes {
    kinds: BTreeMap<String, (usize, Vec<String>)>,
    more: bool,
}

impl Notes {
    fn add(&mut self, what: &str, example: &str) {
        let what: String = what.chars().take(200).collect();
        if self.kinds.len() >= MAX_NOTES && !self.kinds.contains_key(&what) {
            self.more = true;
            return;
        }
        let (count, examples) = self.kinds.entry(what).or_default();
        *count += 1;
        let example: String = example.chars().take(120).collect();
        if !example.is_empty() && examples.len() < 3 && !examples.contains(&example) {
            examples.push(example);
        }
    }

    fn into_warnings(self) -> Vec<String> {
        let mut out: Vec<String> = self
            .kinds
            .into_iter()
            .map(|(what, (count, examples))| match (count, examples.is_empty()) {
                (1, true) => what,
                (_, true) => format!("{what} ({count} times)"),
                (1, false) => format!("{what} ({})", examples.join(", ")),
                (_, false) => format!("{what} ({count} times: {})", examples.join(", ")),
            })
            .collect();
        if self.more {
            out.push(format!("more than {MAX_NOTES} kinds of things were left out; the rest are not listed"));
        }
        out
    }
}

fn side(p: &Value, key: &str) -> Result<Option<f64>> {
    match (get(p, key), num(p, key)) {
        (None | Some(Value::Null), _) => Ok(None),
        (_, Some(v)) if (1.0..=MAX_SIDE).contains(&v) => Ok(Some(v)),
        _ => Err(bad(CMD, format!("`{key}` must be a number of px from 1 to {MAX_SIDE}"))),
    }
}

pub(super) fn create(s: &mut Session, p: &Value) -> Result<Value> {
    let (html, base) = match (string(p, "html"), string(p, "path")) {
        (Some(html), None) => (html, None),
        (None, Some(path)) => {
            let bytes = crate::cmd::create::read_path_up_to(&path, MAX_BYTES as u64)?;
            let html = String::from_utf8(bytes).map_err(|_| bad(CMD, format!("{path} is not UTF-8 text")))?;
            (html, std::path::Path::new(&path).parent().map(std::path::Path::to_path_buf))
        }
        _ => return Err(bad(CMD, "pass `html` or `path`, one of them")),
    };
    if html.len() > MAX_BYTES {
        return Err(bad(CMD, format!("the HTML is larger than {} MB: refer to large images by file instead of embedding them", MAX_BYTES >> 20)));
    }
    let view = (side(p, "width")?.unwrap_or(DEFAULT_WIDTH), side(p, "height")?);
    let (parent, space) = crate::cmd::create::parent_for(CMD, s, p)?;

    let mut notes = Notes::default();
    let dom = dom::parse(html.trim_start_matches('\u{feff}'), &mut notes).map_err(|e| bad(CMD, e))?;
    let styles = style::compute(&dom, view, &mut notes).map_err(|e| bad(CMD, e))?;
    let ds = s.ds_mut()?;
    let doc = ds.doc_mut();
    let mut made = build::page(doc, parent, &dom, &styles, assets::Pictures::new(base), view, notes)?;
    settle::settle(doc, &mut made);

    let root = made.root;
    let node = doc.get_mut(root)?;
    node.transform = space.inverse() * figcraft_geom::Affine::translate((num_or(p, "x", 0.0), num_or(p, "y", 0.0)));
    if let Some(name) = string(p, "name") {
        node.name = name;
    }
    let (width, height) = (node.width, node.height);
    let layers = doc.subtree(root);
    let mut warnings = made.notes.into_warnings();
    warnings.extend(super::props::font_warnings(doc, &layers, &serde_json::Map::from_iter([("fontFamily".to_string(), Value::Null)])));
    let ids: serde_json::Map<String, Value> = made.ids.into_iter().map(|(k, id)| (k, json!(id))).collect();
    if boolean(p, "select").unwrap_or(true) {
        // The parent may be on another page.
        super::select_and_page(s, vec![root])?;
    }
    let mut out = json!({"id": root, "ids": ids, "layers": layers.len(), "width": width, "height": height});
    if !warnings.is_empty() {
        out["warnings"] = json!(warnings);
    }
    Ok(out)
}
