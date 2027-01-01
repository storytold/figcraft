//! Fonts a document names that this machine doesn't have (#752): text layers, their styled
//! ranges, text styles and the string variables bound to a font family. Text in such a family
//! is drawn in a fallback font, so the user is told which ones are missing. Once such a font is
//! there, [`refit`] lets auto-sizing text measure its box in it again.

use std::collections::{BTreeMap, BTreeSet};

use figcraft_doc::{Collection, Document, NodeId, NodeKind, StyleKind, TextStyle, VariableId, VariableValue, Variables};
use serde_json::{Value, json};
use unicode_properties::{EmojiStatus, UnicodeEmoji};
use unicode_script::{Script, UnicodeScript};

use crate::cmd::CommandSpec;
use crate::params::{get, req_targets};
use crate::{Result, Session, bad, spec};

/// A family the document names that no installed or built-in font provides.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Missing {
    /// As the document spells it.
    pub family: String,
    /// Text layers that use it (0: only a text style or a variable names it).
    pub layers: usize,
    /// The font store source it can be downloaded from (`Google Fonts`, `Noto`; desktop only).
    pub source: Option<String>,
    /// The installed or built-in families its text draws in meanwhile, each once, by name: a
    /// close stand-in for a well-known family (SF Pro: Inter), else the default face's. Usually
    /// one; more when the styles it is set in draw in different families (a weight installed as
    /// a family of its own, "Roboto Medium"). Empty with no font at all.
    pub shown_in: Vec<String>,
}

impl Missing {
    /// As `text.missingFonts` and the Missing fonts window's state report it.
    pub fn to_json(&self) -> Value {
        json!({"family": self.family, "layers": self.layers, "source": self.source, "shownIn": self.shown_in})
    }
}

/// The families that draw missing `family` in each of `styles`, an empty style too (Regular when
/// only a variable names the family, with no style).
fn shown_in(family: &str, styles: &BTreeSet<String>) -> Vec<String> {
    let regular = BTreeSet::from(["Regular".to_string()]);
    let styles = if styles.is_empty() { &regular } else { styles };
    let found: BTreeSet<String> = styles.iter().filter_map(|style| figcraft_text::stand_in_family(family, style)).collect();
    found.into_iter().collect()
}

/// The families `doc` names that the font database doesn't have, by name. On the desktop the
/// installed fonts are indexed in the background: ask once that's done
/// (`figcraft_text::installed_fonts_known`), or every installed family counts as missing.
pub fn missing(doc: &Document) -> Vec<Missing> {
    // Lower-case family → (spelling, the text layers that use it, the styles it is set in).
    let mut used: BTreeMap<String, (String, BTreeSet<NodeId>, BTreeSet<String>)> = BTreeMap::new();
    each_font(doc, |family, style, layer| {
        let e = used.entry(family.to_lowercase()).or_insert_with(|| (family.to_string(), BTreeSet::new(), BTreeSet::new()));
        e.1.extend(layer);
        // An empty style draws too (in the face nearest Regular); a family-only variable has none.
        e.2.extend(style.map(str::to_string));
    });
    used.into_values()
        .filter(|(family, ..)| !figcraft_text::has_family(family))
        .map(|(family, layers, styles)| Missing { source: source(&family), shown_in: shown_in(&family, &styles), family, layers: layers.len() })
        .collect()
}

/// The families `doc`'s text is set in, each once in its first spelling, sorted by name: each text
/// layer's characters as they draw (a layer's own style only where no range overrides it; bound
/// variables as their current mode wrote them). Text styles no layer uses don't count.
pub fn families(doc: &Document) -> Vec<String> {
    let mut named: BTreeMap<String, String> = BTreeMap::new();
    for n in doc.nodes() {
        let NodeKind::Text(t) = &n.kind else { continue };
        for (_, _, style) in t.spans() {
            let family = style.font_family.trim();
            if !family.is_empty() {
                named.entry(family.to_lowercase()).or_insert_with(|| family.to_string());
            }
        }
    }
    named.into_values().collect()
}

/// Calls `f` with each font `doc` names, family trimmed and not empty: text layers and their
/// styled ranges (with their style and layer), text styles (with their style), the string values
/// of variables bound to a font family (family only), and the family and style a layer or text
/// style bound to font variables is set in, in each of their modes. False when a binding had more
/// mode combinations than are tried ([`MODE_COMBINATIONS`]), so some of those weren't named.
fn each_font(doc: &Document, mut f: impl FnMut(&str, Option<&str>, Option<NodeId>)) -> bool {
    let mut named = |family: &str, style: Option<&str>, layer: Option<NodeId>| {
        let family = family.trim();
        if !family.is_empty() {
            f(family, style.map(str::trim), layer);
        }
    };
    let bound_families =
        |bound: &BTreeMap<String, VariableId>| bound.get("fontFamily").map(|var| string_values(&doc.variables, var)).unwrap_or_default();
    // Layers usually share their bindings: each distinct set is resolved once.
    // The key holds all a binding reads of the style: a weight keeps it italic or not (#1025).
    let mut resolved: BTreeMap<(Bindings, String, String, bool), (Fonts, bool)> = BTreeMap::new();
    let mut complete = true;
    let mut moded = |style: &TextStyle, bound: &BTreeMap<String, VariableId>| -> Fonts {
        let fonts = font_bindings(bound);
        if fonts.is_empty() {
            return Vec::new();
        }
        let key = (fonts, style.font_family.clone(), style.font_style.clone(), style.italic());
        let (pairs, all) = resolved.entry(key).or_insert_with_key(|(fonts, ..)| in_each_mode(&doc.variables, style, fonts));
        complete &= *all;
        pairs.clone()
    };
    for n in doc.nodes() {
        if let NodeKind::Text(t) = &n.kind {
            named(&t.style.font_family, Some(&t.style.font_style), Some(n.id));
            for (_, _, st) in t.spans() {
                named(&st.font_family, Some(&st.font_style), Some(n.id));
            }
            for (family, style) in moded(&t.style, &n.bound) {
                named(&family, Some(&style), None);
            }
        }
        for family in bound_families(&n.bound) {
            named(&family, None, None);
        }
    }
    for st in &doc.styles {
        if let StyleKind::Text { style, .. } = &st.kind {
            named(&style.font_family, Some(&style.font_style), None);
            for (family, s) in moded(style, &st.bound) {
                named(&family, Some(&s), None);
            }
        }
        for family in bound_families(&st.bound) {
            named(&family, None, None);
        }
    }
    complete
}

/// What to tell a script that set `family` when no installed or built-in font provides it (#2935):
/// its text draws in a fallback font, and where to get the font, if the font store has it. `None`
/// while the installed fonts aren't indexed yet, so an installed family never counts as missing.
/// Each of `styles` (the styles its text is set in) the fallback draws in a face of another weight
/// or slant is named too, with that face (#3447).
pub fn missing_warning(family: &str, styles: &[String]) -> Option<String> {
    let family = family.trim();
    if family.is_empty() || figcraft_text::has_family(family) || !figcraft_text::installed_fonts_known() {
        return None;
    }
    let next = match source(family) {
        Some(src) if downloads_allowed() => format!("It is on {src}: `font.download {{\"family\": \"{family}\"}}` installs it"),
        Some(src) => format!(
            "It is on {src}, but downloading fonts is off: ask the user to allow downloads in Text ▸ Missing fonts, then run `font.download {{\"family\": \"{family}\"}}`"
        ),
        None => "No font source has it: install it on this computer, or check the name".to_string(),
    };
    let lost: String = styles
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .filter_map(|s| {
            let face = figcraft_text::find_face(family, s)?;
            (!face.draws_style(s)).then(|| format!(", in {} ({s} not available)", face.style))
        })
        .collect();
    Some(format!("{family} isn't installed: its text draws in a fallback font{lost}. {next}"))
}

/// Characters an installed family + style lacks, which draw in another font (#3957).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fallback {
    /// As the text sets it.
    pub family: String,
    pub style: String,
    /// The family they draw in; `None` when they draw as missing glyphs: no fallback font has them.
    pub draws_in: Option<String>,
    /// What they are: see [`fallback_kind`].
    pub kind: &'static str,
    /// Each grapheme cluster once, in order, at most [`MAX_FALLBACK_CHARS`].
    pub chars: Vec<String>,
    /// All the distinct clusters, listed or not.
    pub count: usize,
    /// Names of the first [`MAX_FALLBACK_LAYERS`] text layers with them.
    pub layers: Vec<String>,
    pub layer_count: usize,
}

/// What [`fallback_chars`] found, and whether it looked at all of the document's text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fallbacks {
    pub found: Vec<Fallback>,
    /// False when a limit cut the scan short: text layers past [`MAX_FALLBACK_TEXTS`] weren't
    /// looked at, or entries past [`MAX_FALLBACKS`] were left out, so there may be more.
    pub complete: bool,
}

/// Characters and layer names [`Fallback`] lists at most, so a long document stays readable.
const MAX_FALLBACK_CHARS: usize = 40;
const MAX_FALLBACK_LAYERS: usize = 5;
/// [`fallback_chars`] entries at most, and text layers it lays out: the work a file can cause.
const MAX_FALLBACKS: usize = 256;
const MAX_FALLBACK_TEXTS: usize = 20_000;

impl Fallback {
    /// As `file.fontReport` and `info --json` report it.
    pub fn to_json(&self) -> Value {
        json!({"family": self.family, "style": self.style, "drawsIn": self.draws_in, "kind": self.kind,
            "chars": self.chars, "count": self.count, "layers": self.layers, "layerCount": self.layer_count})
    }

    /// One line for a person:
    /// `"Merriweather" Regular lacks 1 character (gaps), drawn in Segoe UI Symbol: ✓ (in "Title")`.
    pub fn message(&self) -> String {
        let plural = |n: usize, one: &str, many: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {many}") };
        let more = if self.count > self.chars.len() { format!(" and {} more", self.count - self.chars.len()) } else { String::new() };
        let layers = self.layers.iter().map(|l| format!("\"{l}\"")).collect::<Vec<_>>().join(", ");
        let other = self.layer_count.saturating_sub(self.layers.len());
        let other = if other > 0 { format!(" and {}", plural(other, "more layer", "more layers")) } else { String::new() };
        let drawn = self.draws_in.as_ref().map_or_else(|| "drawn as missing glyphs".to_string(), |f| format!("drawn in {f}"));
        format!(
            "\"{}\" {} lacks {} ({}), {drawn}: {}{more} (in {layers}{other})",
            self.family,
            self.style,
            plural(self.count, "character", "characters"),
            self.kind,
            self.chars.join(" ")
        )
    }
}

impl Fallbacks {
    /// A line for a person per entry, then one saying the scan stopped short, if it did.
    pub fn messages(&self) -> Vec<String> {
        let mut lines: Vec<String> = self.found.iter().map(Fallback::message).collect();
        if !self.complete {
            lines.push(format!(
                "characters drawn in a fallback font were looked for in the first {MAX_FALLBACK_TEXTS} text layers and listed for {MAX_FALLBACKS} family, style and font combinations at most: there may be more"
            ));
        }
        lines
    }
}

/// What a missing cluster `cl` is, from its characters and the Unicode scripts the face it is set
/// in has letters of (`own_has_script`): `emoji` (shown as emoji: the emoji selector U+FE0F, a
/// keycap, or a character Unicode shows as emoji by default, such as 😀, ⌚ or a flag, unless the
/// text selector U+FE0E asks for text), `script` (letters of a script the face has none of:
/// Chinese in a Latin font) or `gaps` (anything else: ✓, ⅐, a rare letter of a script it has).
pub fn fallback_kind(cl: &[char], own_has_script: impl Fn(Script) -> bool) -> &'static str {
    let presentation = |c: char| {
        matches!(
            c.emoji_status(),
            EmojiStatus::EmojiPresentation
                | EmojiStatus::EmojiPresentationAndModifierBase
                | EmojiStatus::EmojiPresentationAndEmojiComponent
                | EmojiStatus::EmojiPresentationAndModifierAndEmojiComponent
        )
    };
    if !cl.contains(&'\u{FE0E}') && cl.iter().any(|&c| matches!(c, '\u{FE0F}' | '\u{20E3}') || presentation(c)) {
        return "emoji";
    }
    match cl.iter().map(|c| c.script()).find(|s| !matches!(s, Script::Common | Script::Inherited | Script::Unknown)) {
        Some(s) if !own_has_script(s) => "script",
        _ => "gaps",
    }
}

/// Whether a cluster's shaped `glyphs` don't all come from `own`, or leave one missing (glyph 0).
/// The shaper can draw a character `own` doesn't map with one it does (U+2011 with U+2010's
/// glyph), which needs no report.
fn drawn_elsewhere_or_missing(glyphs: &[figcraft_text::Glyph], own: &figcraft_text::Face) -> bool {
    glyphs.iter().any(|g| g.face.id != own.id || g.gid == 0)
}

/// The characters of `doc`'s text that the installed family and style they are set in lacks, with
/// the font they draw in, as laid out (text cut off by truncation draws nothing). One the face has
/// stays unlisted even when another font draws it (a colour emoji face's 😀). Text in a family
/// that isn't installed draws all in a stand-in: [`missing`] reports it, so it isn't listed here.
pub fn fallback_chars(doc: &Document) -> Fallbacks {
    fallback_chars_within(doc, MAX_FALLBACK_TEXTS, MAX_FALLBACKS)
}

/// [`fallback_chars`], laying out `max_texts` text layers and keeping `max_entries` entries at most.
fn fallback_chars_within(doc: &Document, max_texts: usize, max_entries: usize) -> Fallbacks {
    type Found = (Vec<String>, BTreeSet<String>, BTreeSet<NodeId>, Vec<String>);
    let mut found: BTreeMap<(String, String, Option<String>, &'static str), Found> = BTreeMap::new();
    // The scripts each face has letters of, by face id, read once from its characters.
    let mut scripts: BTreeMap<u32, Vec<Script>> = BTreeMap::new();
    let mut complete = true;
    for (i, n) in doc.nodes().filter(|n| matches!(n.kind, NodeKind::Text(_))).enumerate() {
        if i >= max_texts {
            complete = false;
            break;
        }
        let NodeKind::Text(t) = &n.kind else { continue };
        let Some((layout, _)) = figcraft_text::layout_node(n) else { continue };
        // Laid out first: layout takes the font database itself.
        let own: Vec<_> = {
            let mut db = figcraft_text::db().write().unwrap_or_else(std::sync::PoisonError::into_inner);
            layout.styles.iter().map(|s| db.find(&s.font_family, &s.font_style)).collect()
        };
        let chars: Vec<char> = t.characters.chars().collect();
        // The glyphs of one cluster (a letter and its marks) follow each other with its range.
        for glyphs in layout.glyphs.chunk_by(|a, b| (a.char_start, a.char_end, a.style) == (b.char_start, b.char_end, b.style)) {
            let Some(g) = glyphs.first() else { continue };
            let (Some(style), Some(Some(own))) = (layout.styles.get(g.style), own.get(g.style)) else { continue };
            let cl = chars.get(g.char_start..g.char_end).unwrap_or(&[]);
            if cl.first().is_none_or(|c| c.is_whitespace() || c.is_control()) || own.covers(cl) || !drawn_elsewhere_or_missing(glyphs, own) {
                continue;
            }
            let own_scripts = scripts.entry(own.id).or_insert_with(|| {
                let mut s: Vec<Script> = own.chars().filter(|c| c.is_alphabetic()).map(|c| c.script()).collect();
                s.sort_unstable_by_key(|s| s.full_name());
                s.dedup();
                s
            });
            let kind = fallback_kind(cl, |s| own_scripts.contains(&s));
            // Laid out in its own face, or with a glyph still missing (a mark the fallback that
            // has its letter lacks), the cluster found no fallback font with it.
            let draws_in = (g.face.id != own.id && glyphs.iter().all(|g| g.gid != 0)).then(|| g.face.family.clone());
            let key = (style.font_family.trim().to_string(), style.font_style.trim().to_string(), draws_in, kind);
            if found.len() >= max_entries && !found.contains_key(&key) {
                complete = false;
                continue;
            }
            let (listed, all, layers, names) = found.entry(key).or_default();
            let cluster: String = cl.iter().collect();
            if all.insert(cluster.clone()) && listed.len() < MAX_FALLBACK_CHARS {
                listed.push(cluster);
            }
            if layers.insert(n.id) && names.len() < MAX_FALLBACK_LAYERS {
                names.push(n.name.chars().filter(|c| !c.is_control()).take(120).collect());
            }
        }
    }
    let found = found
        .into_iter()
        .map(|((family, style, draws_in, kind), (chars, all, layers, names))| Fallback {
            family,
            style,
            draws_in,
            kind,
            chars,
            count: all.len(),
            layers: names,
            layer_count: layers.len(),
        })
        .collect();
    Fallbacks { found, complete }
}

/// A layer's or text style's font bindings, by field.
type Bindings = Vec<(String, VariableId)>;

/// Families and styles, each with its style.
type Fonts = Vec<(String, String)>;

/// Mode combinations [`in_each_mode`] tries at most for one set of bindings: 64 modes in each of
/// two collections. It bounds the work a file with many collections and modes can cause.
const MODE_COMBINATIONS: usize = 4096;

/// The font bindings (`fontFamily`, `fontStyle`, `fontWeight`) of a layer's or text style's `bound`.
fn font_bindings(bound: &BTreeMap<String, VariableId>) -> Bindings {
    bound.iter().filter(|(k, _)| matches!(k.as_str(), "fontFamily" | "fontStyle" | "fontWeight")).map(|(k, v)| (k.clone(), v.clone())).collect()
}

/// The collections the variables of `fonts` read, aliases included.
fn collections_read<'a>(vars: &'a Variables, fonts: &[(String, VariableId)]) -> Vec<&'a Collection> {
    let mut collections = BTreeSet::new();
    let mut seen = BTreeSet::new();
    let mut todo: Vec<String> = fonts.iter().map(|(_, v)| v.to_string()).collect();
    while let Some(id) = todo.pop() {
        let Some(var) = vars.get_by_id(&id).filter(|_| seen.insert(id.clone())) else { continue };
        collections.insert(var.collection.clone());
        todo.extend(var.values.values().filter_map(|v| if let VariableValue::Alias(a) = v { Some(a.clone()) } else { None }));
    }
    collections.iter().filter_map(|c| vars.collection_by_id(c)).collect()
}

/// Whether the modes of `collections` combine in at most [`MODE_COMBINATIONS`] ways.
fn tries_all(collections: &[&Collection]) -> bool {
    collections.iter().try_fold(1usize, |n, c| n.checked_mul(c.modes.len().max(1))).is_some_and(|n| n <= MODE_COMBINATIONS)
}

/// Whether a save records every font `doc`'s text uses: false when a layer or text style is bound
/// to font variables in more mode combinations than are tried. It only counts them.
pub fn records_every_font(doc: &Document) -> bool {
    let tried = |bound: &BTreeMap<String, VariableId>| {
        let fonts = font_bindings(bound);
        fonts.is_empty() || tries_all(&collections_read(&doc.variables, &fonts))
    };
    doc.nodes().filter(|n| matches!(n.kind, NodeKind::Text(_))).all(|n| tried(&n.bound))
        && doc.styles.iter().filter(|st| matches!(st.kind, StyleKind::Text { .. })).all(|st| tried(&st.bound))
}

/// Each family and style (once) that `style` with its font bindings `fonts` (`fontFamily`,
/// `fontStyle`, `fontWeight`) resolves to in each combination of the modes of the collections
/// they read, aliases included. False when there were more than [`MODE_COMBINATIONS`]
/// combinations: only that many were tried.
fn in_each_mode(vars: &Variables, style: &TextStyle, fonts: &[(String, VariableId)]) -> (Fonts, bool) {
    let collections = collections_read(vars, fonts);
    let all = tries_all(&collections);
    let mut combos = vec![BTreeMap::new()];
    for coll in collections {
        combos = combos
            .iter()
            .flat_map(|m| {
                coll.modes.iter().map(move |mode| {
                    let mut m = m.clone();
                    m.insert(coll.id.clone(), mode.id.clone());
                    m
                })
            })
            .take(MODE_COMBINATIONS)
            .collect();
    }
    let mut pairs = BTreeSet::new();
    for modes in &combos {
        let mut s = style.clone();
        for (key, var) in fonts {
            if let Some(val) = vars.resolve(var, modes) {
                crate::style_vars::set_text_field(&mut s, key, &val);
            }
        }
        pairs.insert((s.font_family, s.font_style));
    }
    (pairs.into_iter().collect(), all)
}

/// A family's download ([`downloads`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Download {
    /// Bytes downloaded of all its files.
    Running { done: u64, total: u64 },
    /// Installed and scanned: the next `font.download` of it fits the open document's text.
    Installed,
    /// Why it failed (nothing was installed).
    Failed(String),
}

#[cfg(not(target_arch = "wasm32"))]
pub use download::{allow_downloads, downloadable, downloads, downloads_allowed, source};

/// The browser keeps its built-in fonts: nothing is downloaded there.
#[cfg(target_arch = "wasm32")]
mod no_download {
    pub fn source(_: &str) -> Option<String> {
        None
    }
    pub fn downloadable(_: &str) -> Vec<String> {
        Vec::new()
    }
    pub fn downloads() -> Vec<(String, super::Download)> {
        Vec::new()
    }
    pub fn downloads_allowed() -> bool {
        false
    }
    pub fn allow_downloads() -> std::result::Result<(), String> {
        Err("fonts aren't downloaded in the browser".into())
    }
}
#[cfg(target_arch = "wasm32")]
pub use no_download::{allow_downloads, downloadable, downloads, downloads_allowed, source};

/// Every string value of variable `id` in any mode, following aliases (each variable once).
fn string_values(vars: &Variables, id: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    let mut todo = vec![id.to_string()];
    while let Some(id) = todo.pop() {
        if !seen.insert(id.clone()) {
            continue;
        }
        let Some(var) = vars.get_by_id(&id) else { continue };
        for v in var.values.values() {
            match v {
                VariableValue::String(s) => out.push(s.clone()),
                VariableValue::Alias(a) => todo.push(a.clone()),
                _ => {}
            }
        }
    }
    out
}

/// Auto-sizing text layers measure their boxes again: a box measured while its family was missing
/// (in a fallback font) follows the real face once that's installed or loaded. Only layers under
/// `under` (every layer: `None`) that use one of `families` (any family: `None`). Returns the
/// layers whose size changed. Families match however they are spelt (case, spaces, hyphens), as
/// they do when text draws ([`figcraft_text::stand_in_key`]).
pub fn refit(doc: &mut Document, under: Option<&[NodeId]>, families: Option<&[String]>) -> Vec<NodeId> {
    let ids = stale(doc, under, families);
    if !ids.is_empty() {
        let before = doc.clone();
        doc.mark_dirty(ids.iter().copied());
        crate::normalize(doc, &before);
    }
    ids
}

/// The layers [`refit`] would resize, without changing anything. Text whose browser font is still
/// being read isn't among them: it is measured in a fallback until then, and fitted once it's in.
fn stale(doc: &Document, under: Option<&[NodeId]>, families: Option<&[String]>) -> Vec<NodeId> {
    let want: Option<BTreeSet<String>> = families.map(|f| f.iter().map(|x| figcraft_text::stand_in_key(x)).collect());
    let scope: Option<BTreeSet<NodeId>> = under.map(|ids| ids.iter().flat_map(|i| doc.subtree(*i)).collect());
    doc.nodes()
        .filter(|n| scope.as_ref().is_none_or(|s| s.contains(&n.id)))
        .filter(|n| {
            let NodeKind::Text(t) = &n.kind else { return false };
            let uses = |w: &BTreeSet<String>| {
                w.contains(&figcraft_text::stand_in_key(&t.style.font_family))
                    || t.spans().iter().any(|(_, _, st)| w.contains(&figcraft_text::stand_in_key(&st.font_family)))
            };
            let coming = |st: &figcraft_doc::TextStyle| figcraft_text::on_its_way(&st.font_family, &st.font_style);
            // Measured first: that is what asks for the font of text not drawn yet.
            want.as_ref().is_none_or(uses)
                && figcraft_text::auto_size(n).is_some_and(|(w, h)| (w - n.width).abs() > 1e-6 || (h - n.height).abs() > 1e-6)
                && !(coming(&t.style) || t.spans().iter().any(|(_, _, st)| coming(st)))
        })
        .map(|n| n.id)
        .collect()
}

/// A change of the font stand-ins that the commands running now made: each family's stand-in
/// before it, to put back when the command (or the batch or group it is part of) fails, and the
/// families whose text draws differently, to refit. Only the families changed are put back: the
/// stand-ins are the process's, and other sessions may change others meanwhile.
#[derive(Debug, Default)]
pub(crate) struct StandInChange {
    /// By [`figcraft_text::stand_in_key`]: the family as named, and its stand-in before.
    before: BTreeMap<String, (String, Option<figcraft_text::StandIn>)>,
    /// Every family changed, to refit the undo states once the outermost command has recorded its
    /// own (a batch's step).
    families: Vec<String>,
    /// Families changed whose text the open documents haven't been fitted to yet: done as soon as
    /// the command that changed them succeeds, so the next step of a batch sees text as it draws.
    unfitted: Vec<String>,
}

/// What [`stand_ins_mark`] keeps: by key, a family's stand-in when a command or group began.
pub(crate) type StandInMark = BTreeMap<String, Option<figcraft_text::StandIn>>;

/// The stand-ins of `families` are about to change: the first change of each since the outermost
/// command began keeps what to put back.
fn touch_stand_ins(s: &mut Session, families: &[String]) {
    let change = s.stand_in_change.get_or_insert_with(StandInChange::default);
    for family in families {
        change.before.entry(figcraft_text::stand_in_key(family)).or_insert_with(|| (family.clone(), figcraft_text::user_stand_in(family)));
        change.families.push(family.clone());
        change.unfitted.push(family.clone());
    }
}

/// What a command or group about to run puts the stand-ins it changes back to when it fails, when
/// a change is under way already (else [`StandInChange::before`]): the stand-ins now of the
/// families changed so far. Pass it to [`settle_stand_ins`].
pub(crate) fn stand_ins_mark(s: &Session) -> Option<StandInMark> {
    let change = s.stand_in_change.as_ref()?;
    Some(change.before.iter().map(|(key, (family, _))| (key.clone(), figcraft_text::user_stand_in(family))).collect())
}

/// End a command or group (`ok`: it succeeded) for the stand-ins, `mark` being
/// [`stand_ins_mark`] from its start. A stand-in is the session's, not a document's: the commands
/// change no document themselves (no undo step, nothing for a command check to refuse). A command
/// or group that failed puts back the stand-ins it changed, as its documents are put back (a batch
/// puts back the text it refitted with them), so a refused or rolled-back command leaves none
/// changed. One that succeeded fits the open documents' text to what now draws at once
/// ([`refit_session`]), so later steps of a batch (an export) see it as it draws; once the
/// outermost one has succeeded, the undo states it recorded fit too.
pub(crate) fn settle_stand_ins(s: &mut Session, mark: Option<StandInMark>, ok: bool) {
    if !ok {
        let back: Vec<(String, Option<figcraft_text::StandIn>)> = match (&mark, s.stand_in_change.as_ref()) {
            // A change was under way when it began: each family as it was then, or before the change.
            (Some(mark), Some(change)) => {
                change.before.iter().map(|(key, (family, was))| (family.clone(), mark.get(key).cloned().unwrap_or_else(|| was.clone()))).collect()
            }
            (None, Some(_)) => s.stand_in_change.take().map(|c| c.before.into_values().collect()).unwrap_or_default(),
            _ => Vec::new(),
        };
        let mut restored = Vec::new();
        for (family, was) in back {
            if figcraft_text::user_stand_in(&family) != was {
                figcraft_text::restore_stand_in(&family, was);
                restored.push(family);
            }
        }
        // The documents rolled back already fit; what the rollback doesn't keep (a gesture's
        // starting state, other tabs) was fitted to the stand-in put back, so fits again.
        if !restored.is_empty() {
            refit_session(s, &restored);
        }
    }
    if ok
        && let Some(change) = s.stand_in_change.as_mut()
        && !change.unfitted.is_empty()
    {
        let unfitted = std::mem::take(&mut change.unfitted);
        refit_session(s, &unfitted);
    }
    if s.at_outermost()
        && let Some(change) = s.stand_in_change.take()
    {
        // A family a failed inner step put back has nothing stale to fit.
        refit_session(s, &change.families);
    }
}

/// The families whose stand-ins the commands running now changed.
pub(crate) fn changed_stand_ins(s: &Session) -> Vec<String> {
    s.stand_in_change.as_ref().map(|c| c.families.clone()).unwrap_or_default()
}

/// `doc` with its text in `families` fitted to what now draws: a group's state before it, so a
/// stand-in's refit alone is no edit of the group's, and its step goes back to text as it draws.
pub(crate) fn fitted(doc: &std::sync::Arc<Document>, families: &[String]) -> std::sync::Arc<Document> {
    let mut doc = doc.clone();
    if !families.is_empty() && !stale(&doc, None, Some(families)).is_empty() {
        refit(std::sync::Arc::make_mut(&mut doc), None, Some(families));
    }
    doc
}

/// After a stand-in for `families` changed: auto-sizing text in them fits what now draws in every
/// open document, and in the states their undo and redo go back to (a batch's step among them),
/// so no tab, undo or redo shows a box measured in the old face. Not an undo step: undo doesn't
/// bring the old stand-in back. A live document only viewed here is left as its session has it.
fn refit_session(s: &mut Session, families: &[String]) {
    let read_only: BTreeSet<u64> = s.docs.iter().map(|d| d.uid).filter(|uid| s.live_read_only(*uid).is_some()).collect();
    let mut changed = Vec::new();
    let refit_kept = |doc: &mut std::sync::Arc<Document>| {
        if !stale(doc, None, Some(families)).is_empty() {
            refit(std::sync::Arc::make_mut(doc), None, Some(families));
        }
    };
    for ds in s.docs.iter_mut().filter(|d| !read_only.contains(&d.uid)) {
        ds.history.undo.iter_mut().chain(ds.history.redo.iter_mut()).for_each(|e| refit_kept(&mut e.doc));
        // A gesture under way previews from the state it began in, and cancelling or ending it
        // goes back to or records that state.
        if let Some(i) = ds.interaction.as_mut() {
            refit_kept(&mut i.doc);
        }
        // A version or text preview shown in the document's place stays as it is; the document
        // itself, kept beside it, fits.
        if let Some(p) = ds.preview.as_mut() {
            refit_kept(&mut p.doc);
            continue;
        }
        if let Some(doc) = ds.text_preview.as_mut() {
            refit_kept(doc);
            continue;
        }
        if stale(&ds.doc, None, Some(families)).is_empty() {
            continue;
        }
        let before = ds.doc.clone();
        refit(ds.doc_mut(), None, Some(families));
        ds.revision += 1;
        changed.push((ds.uid, before, ds.selection.clone(), ds.page));
    }
    for (uid, before, selection, page) in changed {
        s.record(uid, None, before, selection, page);
    }
}

/// The active document's layers in `family` that fit what now draws once the command that
/// changed the stand-in has succeeded ([`settle_stand_ins`]).
fn to_refit(s: &Session, families: &[String]) -> Vec<NodeId> {
    match s.ds() {
        Ok(ds) if s.live_read_only(ds.uid).is_none() => stale(ds.document_itself(), None, Some(families)),
        _ => Vec::new(),
    }
}

/// [`refit`] in the open document, if there is one. With nothing to fit the document isn't touched:
/// taking it to edit would already make an undo step of it.
pub(crate) fn refit_open(s: &mut Session, under: Option<&[NodeId]>, families: Option<&[String]>) -> Vec<NodeId> {
    if s.doc().is_ok_and(|doc| stale(doc, under, families).is_empty()) {
        return Vec::new();
    }
    match s.doc_mut() {
        Ok(doc) => refit(doc, under, families),
        Err(_) => Vec::new(),
    }
}

/// `text.refit`: the layers `ids` names (an `ids` that isn't a list of layers is refused), else the
/// whole document.
fn refit_text(s: &mut Session, p: &Value) -> Result<Value> {
    let under = match get(p, "ids") {
        None | Some(Value::Null) => None,
        Some(_) => Some(req_targets("text.refit", s, p)?),
    };
    s.doc()?;
    Ok(json!({"refitted": refit_open(s, under.as_deref(), None)}))
}

fn missing_fonts(s: &mut Session, _: &Value) -> Result<Value> {
    let families: Vec<Value> = missing(s.doc()?).iter().map(Missing::to_json).collect();
    s.request_ui("dialog.missingFonts", json!({}));
    Ok(json!({"families": families}))
}

/// A user stand-in as the stand-in commands report it: `drawsWith` is the first of `use` installed
/// (null: none is, so the built-in stand-in or the default face draws).
fn stand_in_json(s: &figcraft_text::StandIn) -> Value {
    let draws = s.uses.iter().find(|u| figcraft_text::has_family(u));
    json!({"family": s.family, "use": s.uses, "drawsWith": draws, "from": if s.from_env { "environment" } else { "command" }})
}

/// `text.standIn`: draw missing `family` with the first installed one of `use`.
fn set_stand_in(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "text.standIn";
    let Some(Value::String(family)) = get(p, "family").cloned() else {
        return Err(bad(cmd, "`family` must be a family name"));
    };
    let uses: Vec<String> = match get(p, "use") {
        Some(Value::Array(a)) => {
            a.iter().map(|v| v.as_str().map(str::to_string)).collect::<Option<_>>().ok_or_else(|| bad(cmd, "`use` must be a list of family names"))?
        }
        Some(Value::String(one)) => vec![one.clone()],
        _ => return Err(bad(cmd, "`use` must be a list of family names")),
    };
    if !family.trim().is_empty() && figcraft_text::has_family(&family) {
        return Err(bad(cmd, format!("{:?} is installed: a stand-in only draws a family that isn't", family.trim())));
    }
    let names: Vec<&str> = uses.iter().map(|u| u.trim()).filter(|u| !u.is_empty()).collect();
    if !names.is_empty() && !names.iter().any(|u| figcraft_text::has_family(u)) {
        return Err(bad(cmd, format!("none of {names:?} is installed")));
    }
    touch_stand_ins(s, &[family.trim().to_string()]);
    let set = figcraft_text::set_stand_in(&family, &uses).map_err(|why| bad(cmd, why))?;
    let not_installed: Vec<&String> = set.uses.iter().filter(|u| !figcraft_text::has_family(u)).collect();
    let refitted = to_refit(s, std::slice::from_ref(&set.family));
    let mut out = stand_in_json(&set);
    out["notInstalled"] = json!(not_installed);
    out["refitted"] = json!(refitted);
    Ok(out)
}

/// `text.standIns`: the user's stand-ins and why entries of the environment variable were ignored.
fn stand_ins(_: &mut Session, _: &Value) -> Result<Value> {
    // Indexed first, so the notes say which entries name no installed family.
    figcraft_text::scan_system_fonts();
    let (set, notes) = figcraft_text::user_stand_ins();
    Ok(json!({"standIns": set.iter().map(stand_in_json).collect::<Vec<_>>(), "notes": notes}))
}

/// `text.clearStandIn`: `family`'s stand-ins, or with `all` every one.
fn clear_stand_in(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "text.clearStandIn";
    let all = match get(p, "all") {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(cmd, "`all` must be true or false")),
    };
    let family = match get(p, "family") {
        None => None,
        Some(Value::String(f)) if f.trim().is_empty() => return Err(bad(cmd, "`family` is empty")),
        Some(Value::String(f)) => Some(f.clone()),
        Some(_) => return Err(bad(cmd, "`family` must be a family name")),
    };
    if family.is_some() == all {
        return Err(bad(cmd, if all { "pass `family` or `all`, not both" } else { "pass `family`, or `all: true` to clear every stand-in" }));
    }
    let touched: Vec<String> = match &family {
        Some(f) => vec![f.trim().to_string()],
        None => figcraft_text::user_stand_ins().0.into_iter().map(|e| e.family).collect(),
    };
    touch_stand_ins(s, &touched);
    let cleared = match (family, all) {
        (Some(_), true) | (None, false) => Vec::new(),
        (Some(f), false) => {
            let cleared = figcraft_text::clear_stand_ins(Some(&f));
            if cleared.is_empty() {
                return Err(bad(cmd, format!("no stand-in is set for {:?}", f.trim())));
            }
            cleared
        }
        (None, true) => figcraft_text::clear_stand_ins(None),
    };
    let families: Vec<String> = cleared.into_iter().map(|c| c.family).collect();
    let refitted = to_refit(s, &families);
    Ok(json!({"cleared": families, "refitted": refitted}))
}

/// The font commands: `text.missingFonts`, `text.refit`, `font.replace`, the stand-in commands, and
/// on the desktop [`download`]'s.
pub fn specs() -> Vec<CommandSpec> {
    #[allow(unused_mut)]
    let mut list = vec![
        spec!(
            "text.missingFonts",
            "Missing fonts",
            "{}  fonts the open document names that aren't installed (text layers, styled ranges, text styles, font family variables); the app shows them → {families: [{family, layers, source (the font store source font.download gets it from, or null), shownIn (the families its text draws in meanwhile, in the styles it is set in: a close stand-in such as Inter for SF Pro, else the default face's; usually one, empty with no font)}]}",
            false,
            missing_fonts
        ),
        spec!(
            "text.usedFonts",
            "Used fonts",
            "{}  each family and style the open document's text is set in, with what the file recorded about it when it was opened (the face it was saved with and where to download it; saving writes a new record to the file, not to the open document) and how the face here compares → {fonts: [{family, style, recorded: {postscript, version, source}, here: {postscript, version} or null, match: exact|otherVersion|installed (nothing recorded to compare)|missing}], complete: false when bindings had too many mode combinations to try them all}",
            false,
            record::used_fonts
        ),
        spec!(
            "text.refit",
            "Fit text to fonts",
            "{ids? (these layers and the text in them; default: the whole document)}  auto-sizing text measures its box again, e.g. a box measured in a fallback font while its family was missing → {refitted: [ids whose size changed]}",
            true,
            refit_text
        ),
        spec!(
            "font.replace",
            "Replace font",
            "{from: {family, style?} | family, to: {family, style?} | family}  sets every text layer (instance layers included), styled range and text style set in `from` (only its `style` when given; typically a missing family, see text.missingFonts) in the installed family `to`: in `to.style` when given, else in the style of `to` closest to each one's (same name, else same slant and nearest weight), in one undo step; auto-sizing text then fits the new font. Font family variables (those bound to `fontFamily`) holding `from` in a mode hold `to` instead, so the layers and text styles bound to them follow; with `from.style` they keep it, since a family variable sets every style. A mode an extended collection's variable inherits changes in the variable it inherits from (an override of the mode when that one is a read-only library copy). Where a `fontStyle` or `fontWeight` variable sets the style, it stays the variable's: those whose style `to` lacks (or that differs from `to.style`) are listed under `styleFromVariable`. Read-only library copies (layers of library components, library text styles and variables) keep `from` and are reported under `kept`. Refused when `to` isn't installed or lacks `to.style`, or when nothing that can change is set in `from` → {family, layers: [ids], styles: [text style ids], variables: [variable ids], kept?: {layers, styles, variables, why}, styleFromVariable?: {layers, styles, why}}",
            true,
            replace::replace
        ),
        spec!(
            "text.standIn",
            "Set font stand-in",
            "{family (a family that isn't installed), use: [installed families, best first]}  text in `family` draws in the first of `use` that is installed, ahead of the built-in stand-ins (SF Pro: Inter) and the default face, for the rest of the session (FIGCRAFT_FONT_STAND_INS sets them at start-up); replaces what was set for it. Only what draws changes: the family stays listed as missing (text.missingFonts names the stand-in under shownIn) and the layers keep its name; auto-sizing text in it fits the new face in every open document and in what their undo and redo go back to. A setting of the session, not an undo step. Refused when `family` is installed, when none of `use` is, or for empty names → {family, use, drawsWith, from, notInstalled: [those of use that aren't installed], refitted: [ids]}",
            true,
            set_stand_in
        ),
        spec!(
            "text.standIns",
            "List font stand-ins",
            "{}  the stand-ins set for missing families with text.standIn or FIGCRAFT_FONT_STAND_INS → {standIns: [{family, use, drawsWith (the first of use installed, or null: the built-in stand-in or default face draws), from: environment|command}], notes: [why entries of FIGCRAFT_FONT_STAND_INS were ignored]}",
            false,
            stand_ins
        ),
        spec!(
            "text.clearStandIn",
            "Clear font stand-in",
            "{family? | all? (true: every one)}  drops the stand-ins set for `family` (or all of them, those from FIGCRAFT_FONT_STAND_INS too): its text draws in the built-in stand-in or the default face again, and auto-sizing text in it fits that face in every open document and in what their undo and redo go back to; not an undo step. Refused when nothing is set for `family` → {cleared: [families], refitted: [ids]}",
            true,
            clear_stand_in
        ),
    ];
    #[cfg(not(target_arch = "wasm32"))]
    list.extend(download::specs());
    list
}

/// A synthetic TrueType font named `family`, style `style`: outline-less glyphs for `chars`
/// and nothing else, for tests that need fonts with known characters on every machine.
#[cfg(any(test, feature = "test-support"))]
pub fn synthetic_font(family: &str, style: &str, chars: &[char]) -> Vec<u8> {
    let mut chars = chars.to_vec();
    chars.sort_unstable(); // cmap groups go in order
    let be16 = |v: &mut Vec<u8>, x: u16| v.extend_from_slice(&x.to_be_bytes());
    let be32 = |v: &mut Vec<u8>, x: u32| v.extend_from_slice(&x.to_be_bytes());
    let glyphs = 1 + chars.len() as u16;
    let mut head = Vec::new();
    for x in [0x0001_0000u32, 0x0001_0000, 0, 0x5F0F_3CF5] {
        be32(&mut head, x);
    }
    be16(&mut head, 0); // flags
    be16(&mut head, 1000); // unitsPerEm
    head.extend_from_slice(&[0; 16]); // created, modified
    for x in [0u16, (-200i16) as u16, 500, 800, 0, 8, 2, 0, 0] {
        be16(&mut head, x); // bbox, macStyle, lowestRecPPEM, direction hint, short loca, glyph format
    }
    let mut hhea = 0x0001_0000u32.to_be_bytes().to_vec();
    for x in [800u16, (-200i16) as u16, 0, 500, 0, 0, 500, 1, 0, 0, 0, 0, 0, 0, 0, glyphs] {
        be16(&mut hhea, x);
    }
    let mut maxp = 0x0001_0000u32.to_be_bytes().to_vec();
    be16(&mut maxp, glyphs);
    for x in [0u16, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0] {
        be16(&mut maxp, x);
    }
    let mut hmtx = Vec::new();
    for _ in 0..glyphs {
        be16(&mut hmtx, 500);
        be16(&mut hmtx, 0);
    }
    // cmap: one Windows full-repertoire subtable, format 12, a group per char → glyphs 1...
    let mut cmap = Vec::new();
    for x in [0u16, 1, 3, 10] {
        be16(&mut cmap, x);
    }
    be32(&mut cmap, 12);
    be16(&mut cmap, 12);
    be16(&mut cmap, 0);
    for x in [16 + 12 * chars.len() as u32, 0, chars.len() as u32] {
        be32(&mut cmap, x);
    }
    for (i, c) in chars.iter().enumerate() {
        for x in [*c as u32, *c as u32, 1 + i as u32] {
            be32(&mut cmap, x);
        }
    }
    let strings = [(1u16, family.to_string()), (2, style.to_string()), (6, format!("{family}-{style}").replace(' ', ""))];
    let mut name = Vec::new();
    for x in [0u16, strings.len() as u16, 6 + 12 * strings.len() as u16] {
        be16(&mut name, x);
    }
    let mut storage = Vec::new();
    for (id, s) in &strings {
        let utf16: Vec<u8> = s.encode_utf16().flat_map(u16::to_be_bytes).collect();
        for x in [3u16, 1, 0x409, *id, utf16.len() as u16, storage.len() as u16] {
            be16(&mut name, x);
        }
        storage.extend(utf16);
    }
    name.extend(storage);
    let mut post = 0x0003_0000u32.to_be_bytes().to_vec();
    post.extend_from_slice(&[0; 28]);
    let tables: [(&[u8; 4], Vec<u8>); 9] = [
        (b"cmap", cmap),
        (b"glyf", vec![0; 4]),
        (b"head", head),
        (b"hhea", hhea),
        (b"hmtx", hmtx),
        (b"loca", vec![0; 2 * (usize::from(glyphs) + 1)]),
        (b"maxp", maxp),
        (b"name", name),
        (b"post", post),
    ];
    let mut font = 0x0001_0000u32.to_be_bytes().to_vec();
    for x in [tables.len() as u16, 128, 3, 16] {
        be16(&mut font, x);
    }
    let mut offset = 12 + 16 * tables.len();
    for (tag, data) in &tables {
        font.extend_from_slice(*tag);
        be32(&mut font, 0);
        be32(&mut font, offset as u32);
        be32(&mut font, data.len() as u32);
        offset += data.len().next_multiple_of(4);
    }
    for (_, data) in &tables {
        font.extend_from_slice(data);
        font.resize(font.len().next_multiple_of(4), 0);
    }
    font
}

#[cfg(not(target_arch = "wasm32"))]
pub mod download;
pub mod record;
pub mod replace;
pub use record::{FontMatch, UsedFont, record, used};

#[cfg(test)]
mod record_tests;
#[cfg(test)]
mod replace_tests;
#[cfg(test)]
mod tests;
