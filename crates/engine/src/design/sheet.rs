//! Contact sheets: every top-level frame of a document small, numbered and named on one picture,
//! with the layout problems [`super::audit`] finds marked on the pages that have them, so an agent
//! (or a person) sees what a script built with one look (#3955).

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::time::Duration;

use base64::Engine as _;
use figcraft_color::{Color, ColorProfile, Paint};
use figcraft_doc::{Document, ExportFormat, NodeId, NodeKind, TextAutoResize, TextData};
use figcraft_geom::Rect;
use figcraft_render::Pixmap;
use serde_json::{Value, json};
// `std`'s clock panics in the browser.
use web_time::Instant;

use super::{audit, rules};
use crate::{EngineError, Result, Session, bad, params};

/// Most pages on one sheet: at twelve, a heading on a screen or an A4 page can still be read.
pub const PAGES_PER_SHEET: usize = 12;
/// How long [`review`] looks for layout problems before it leaves the remaining pages unchecked.
pub const REVIEW_TIME: Duration = Duration::from_secs(10);

/// Vision models scale down a picture over their limit, which would blur the small text a sheet is
/// made of. Claude's standard limit is 1568 px on the long side and 1568 patches of 28 × 28 px
/// (about 1.2 megapixels), the smallest in use, so a sheet stays inside both.
const PATCH: u32 = 28;
const MAX_SIDE_PATCHES: u32 = 56;
const MAX_PATCHES: u32 = 1568;

const GAP: u32 = 16;
/// The line over each page with its number, name and problem count.
const LABEL: u32 = 24;
/// Narrowest column, so a label fits over a narrow page.
const MIN_COLUMN: u32 = 150;
const COUNT_WIDTH: u32 = 78;
const BORDER: u32 = 3;
/// Characters shown of a layer path or message: a text layer is named after its whole text.
const MAX_LINE: usize = 160;

/// One page of a sheet: a top-level frame, or a whole document page that has none.
#[derive(Clone, Debug)]
pub struct Shown {
    /// From 1, as printed on the sheet.
    pub number: usize,
    pub id: NodeId,
    pub name: String,
    pub findings: Vec<Finding>,
}

/// A layout problem on a page.
#[derive(Clone, Debug)]
pub struct Finding {
    pub rule: &'static str,
    pub layer: NodeId,
    /// The layer's name after the names of the layers it is in, without the page's.
    pub path: String,
    pub message: String,
}

impl Shown {
    /// A line per problem: `3 "Prices", "Card / Title": Text runs out of the frame …`.
    pub fn lines(&self) -> Vec<String> {
        self.findings.iter().map(|f| format!("{} \"{}\", \"{}\": {}", self.number, self.name, f.path, f.message)).collect()
    }
}

/// How far [`review`] got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reviewed {
    /// Pages looked at, from the first.
    pub pages: usize,
    /// How many of those had more text than the audit measures.
    pub partly: usize,
}

/// Every visible top-level frame of `doc` in reading order, page by page; a document page without
/// frames counts as one page with all it holds. Also returns how many top-level layers lie outside
/// the frames, on no picture. With `only`, those of that document page, numbered as among all.
pub fn pages(doc: &Document, only: Option<NodeId>) -> (Vec<Shown>, usize) {
    let asked = |page: NodeId| only.is_none_or(|o| o == page);
    let (mut ids, mut loose) = (Vec::new(), 0);
    for page in &doc.pages {
        let frames: Vec<NodeId> = doc.top_frames(*page).into_iter().filter(|id| drawn_in(doc, *id, None)).collect();
        let layers = || doc.node(*page).into_iter().flat_map(|p| &p.children).filter_map(|c| doc.node(*c)).filter(|n| n.visible);
        if !frames.is_empty() {
            ids.extend(frames);
            loose +=
                if !asked(*page) { 0 } else { layers().filter(|n| !n.kind.is_frame_like() && !matches!(n.kind, NodeKind::Section { .. })).count() };
        } else if layers().next().is_some() {
            ids.push(*page);
        }
    }
    let mut shown = numbered(doc, &ids);
    shown.retain(|p| doc.page_of(p.id).is_none_or(asked));
    (shown, loose)
}

/// Whether a picture of `root` (`None`: the canvas) draws `id`: it and all it is in, up to `root`,
/// are visible, in no section that hides its contents.
fn drawn_in(doc: &Document, id: NodeId, root: Option<NodeId>) -> bool {
    let shows = |id: NodeId| doc.node(id).is_none_or(|n| n.visible && !n.hides_contents());
    if !doc.node(id).is_some_and(|n| n.visible) {
        return false;
    }
    if Some(id) == root {
        return true;
    }
    for a in doc.ancestors(id) {
        if !shows(a) {
            return false;
        }
        if Some(a) == root {
            break;
        }
    }
    true
}

/// `doc` with what `id` is in shown: a page asked for by id is drawn on its own, also from a hidden
/// section, while the audit skips text the canvas doesn't draw. A copy only when something hides it.
fn uncovered(doc: &Document, id: NodeId) -> Cow<'_, Document> {
    let hiding: Vec<NodeId> =
        doc.ancestors(id).into_iter().filter(|a| doc.node(*a).is_some_and(|n| !n.visible || n.opacity <= 0.001 || n.hides_contents())).collect();
    if hiding.is_empty() {
        return Cow::Borrowed(doc);
    }
    let mut doc = doc.clone();
    for a in hiding {
        if let Some(n) = doc.node_mut(a) {
            (n.visible, n.opacity) = (true, 1.0);
            if n.hides_contents() {
                n.kind = NodeKind::Section { contents_hidden: false };
            }
        }
    }
    Cow::Owned(doc)
}

/// The visible layers of `ids`, numbered from 1.
pub fn numbered(doc: &Document, ids: &[NodeId]) -> Vec<Shown> {
    ids.iter()
        .filter_map(|id| doc.node(*id).filter(|n| n.visible))
        .enumerate()
        .map(|(i, n)| Shown { number: i + 1, id: n.id, name: audit::label(n), findings: Vec::new() })
        .collect()
}

/// Look for layout problems on `shown`, page by page until `time` is up: text cut off, outside its
/// frame or on other text, clipped layers, and characters no font has. The file's own review
/// settings apply, so a rule it turned off reports nothing.
pub fn review(doc: &Document, shown: &mut [Shown], time: Duration) -> Reviewed {
    let started = Instant::now();
    // Whether a frame should use auto layout is a matter of style, not something the sheet shows.
    let asked: BTreeSet<String> =
        rules::RULES.iter().map(|r| r.id).filter(|id| id.starts_with("layout.") && *id != "layout.no-auto-layout").map(str::to_string).collect();
    let settings = audit::Settings::new(doc, None).only(Some(&asked));
    let mut done = Reviewed { pages: 0, partly: 0 };
    for page in shown {
        if started.elapsed() >= time {
            break;
        }
        done.pages += 1;
        let doc = &*uncovered(doc, page.id);
        let report = audit::collect(doc, &[page.id], None, "", "selection", &settings, audit::MAX_NODES);
        let unchecked = audit::unchecked(&report, &settings);
        done.partly += usize::from(unchecked.iter().any(|u| u["rule"].as_str().is_some_and(|r| asked.contains(r))));
        let found =
            report.findings.into_iter().filter(|f| asked.contains(f.rule) && settings.enabled(f.rule) && drawn_in(doc, f.node, Some(page.id)));
        page.findings =
            found.map(|f| Finding { rule: f.rule, layer: f.node, path: inside(&f.path, &page.name), message: short(&f.message) }).collect();
        page.findings.extend(missing_glyphs(doc, page.id));
    }
    done
}

/// `path` without the page's own name in front.
fn inside(path: &str, page: &str) -> String {
    short(path.strip_prefix(page).and_then(|p| p.strip_prefix(" / ")).unwrap_or(path))
}

fn short(text: &str) -> String {
    match text.char_indices().nth(MAX_LINE) {
        Some((at, _)) => format!("{}…", text.get(..at).unwrap_or(text)),
        None => text.to_string(),
    }
}

/// The visible text layers under `root` with characters no font has, which draw as empty boxes.
fn missing_glyphs(doc: &Document, root: NodeId) -> Vec<Finding> {
    let (mut out, mut stack) = (Vec::new(), vec![root]);
    while let Some(id) = stack.pop() {
        let Some(n) = doc.node(id).filter(|n| n.visible && n.opacity > 0.001) else { continue };
        if !n.hides_contents() {
            stack.extend(n.children.iter().rev());
        }
        let NodeKind::Text(t) = &n.kind else { continue };
        let Some((layout, _)) = figcraft_text::layout_node(n) else { continue };
        let chars: Vec<char> = t.characters.chars().collect();
        // A glyph stands for a cluster, a letter with its marks: which of its characters the font
        // lacks isn't known, so the cluster is named whole.
        let missing: BTreeSet<&[char]> = layout
            .glyphs
            .iter()
            .filter(|g| g.gid == 0)
            .filter_map(|g| chars.get(g.char_start..g.char_end))
            .filter(|cluster| cluster.iter().any(|c| draws(*c)))
            .collect();
        if !missing.is_empty() {
            let list: Vec<String> = missing.iter().take(10).map(|c| cluster(c)).collect();
            let more = if missing.len() > 10 { format!(" and {} more", missing.len() - 10) } else { String::new() };
            let message = format!("Drawn with an empty box, as no font has it whole: {}{more}", list.join(", "));
            out.push(Finding { rule: "text.missing-glyph", layer: id, path: audit::label(n), message });
        }
    }
    out
}

/// Characters that draw together, with their code points: `é (U+0065 U+0301)`.
fn cluster(chars: &[char]) -> String {
    let codes: Vec<String> = chars.iter().map(|c| format!("U+{:04X}", u32::from(*c))).collect();
    format!("{} ({})", chars.iter().collect::<String>(), codes.join(" "))
}

/// Whether a character should show something: not a space, a control or an invisible joiner.
fn draws(c: char) -> bool {
    !(c.is_whitespace()
        || c.is_control()
        || matches!(c, '\u{AD}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FE00}'..='\u{FE0F}' | '\u{FEFF}'))
}

/// `page` as a picture at `scale`, over white, at most `max` pixels wide and high.
pub fn picture(doc: &Document, page: &Shown, scale: f64, max: (u32, u32)) -> Result<Pixmap> {
    let failed = || EngineError::Other(format!("\"{}\" can't be drawn", page.name));
    let (layers, area) = drawn(doc, page.id).ok_or_else(failed)?;
    let scale = scale.min(f64::from(max.0) / area.width().max(1e-6)).min(f64::from(max.1) / area.height().max(1e-6));
    let mut pix = figcraft_render::render_area(doc, &layers, area, scale).ok_or_else(failed)?;
    figcraft_render::flatten_over_white(&mut pix);
    Ok(pix)
}

/// What a page's picture shows: its layers, and the area they paint.
fn drawn(doc: &Document, id: NodeId) -> Option<(Vec<NodeId>, Rect)> {
    let n = doc.node(id)?;
    // A hidden layer isn't drawn, so it takes no room either.
    let visible = |c: &NodeId| doc.node(*c).is_some_and(|n| n.visible);
    let layers = if n.is_page() { n.children.iter().copied().filter(visible).collect() } else { vec![id] };
    // A section that hides its contents draws only its own box.
    let bounds = |l: &NodeId| {
        if doc.node(*l).is_some_and(|n| n.hides_contents()) { doc.world_bounds(*l) } else { figcraft_render::export_bounds(doc, *l) }
    };
    let area = layers.iter().filter_map(bounds).reduce(|a, b| a.union(b))?;
    Some((layers, area))
}

/// How a sheet is divided: its columns, and the most room a page's picture has in one.
#[derive(Clone, Copy, Debug)]
struct Grid {
    columns: usize,
    cell: (u32, u32),
}

/// The grid that draws pages of `sizes` largest on a sheet inside the limits.
fn grid(sizes: &[(f64, f64)]) -> Grid {
    let mut best: Option<(f64, u32, Grid)> = None;
    for across in 8..=MAX_SIDE_PATCHES {
        let down = (MAX_PATCHES / across).min(MAX_SIDE_PATCHES);
        for columns in 1..=sizes.len().max(1) {
            let (c, rows) = (columns as u32, sizes.len().div_ceil(columns).max(1) as u32);
            let width = ((across * PATCH).saturating_sub(GAP) / c).saturating_sub(GAP);
            let height = ((down * PATCH).saturating_sub(GAP) / rows).saturating_sub(GAP + LABEL);
            if width < MIN_COLUMN || height < LABEL {
                continue;
            }
            let fit = |(w, h): &(f64, f64)| (f64::from(width) / w.max(1.0)).min(f64::from(height) / h.max(1.0)).min(1.0).ln();
            let score: f64 = sizes.iter().map(fit).sum();
            let area = across * down;
            if best.as_ref().is_none_or(|(s, a, _)| score > s + 1e-9 || (score > s - 1e-9 && area < *a)) {
                best = Some((score, area, Grid { columns, cell: (width, height) }));
            }
        }
    }
    best.map_or(Grid { columns: 1, cell: (MIN_COLUMN, MIN_COLUMN) }, |b| b.2)
}

/// The contact sheet of `shown` (at most [`PAGES_PER_SHEET`]) as a PNG, with its size.
pub fn sheet(doc: &Document, shown: &[Shown]) -> Result<(Vec<u8>, u32, u32)> {
    let sizes: Vec<(f64, f64)> = shown.iter().map(|p| drawn(doc, p.id).map_or((1.0, 1.0), |(_, a)| (a.width(), a.height()))).collect();
    let grid = grid(&sizes);
    let mut pictures = Vec::new();
    for page in shown {
        let mut pix = picture(doc, page, 1.0, grid.cell)?;
        figcraft_render::to_srgb(&mut pix, doc.color_profile);
        pictures.push((page, pix));
    }
    // Rows and columns shrink to the pictures in them.
    let column = pictures.iter().map(|(_, p)| p.width()).max().unwrap_or(0).max(MIN_COLUMN);
    let mut placed = Vec::new();
    let mut y = GAP;
    for row in pictures.chunks(grid.columns) {
        for ((page, pix), i) in row.iter().zip(0u32..) {
            placed.push((*page, pix, GAP + i * (column + GAP), y + LABEL));
        }
        y += LABEL + row.iter().map(|(_, p)| p.height()).max().unwrap_or(0) + GAP;
    }
    let width = GAP + grid.columns as u32 * (column + GAP);
    let mut out = labels(&placed, column, width, y)?;
    for (_, pix, x, y) in placed {
        copy(&mut out, pix, x, y);
    }
    let bytes = figcraft_render::encode_export(&out, ExportFormat::Png, ColorProfile::Srgb).map_err(EngineError::Other)?;
    Ok((bytes, width, y))
}

/// The sheet without its pictures: a line of text over each and an edge around it, red where the
/// page has problems.
fn labels(placed: &[(&Shown, &Pixmap, u32, u32)], column: u32, width: u32, height: u32) -> Result<Pixmap> {
    const INK: Color = Color::from_rgb8_const(0x1c, 0x1c, 0x1e);
    const EDGE: Color = Color::from_rgb8_const(0xa8, 0xa8, 0xb0);
    const BACK: Color = Color::from_rgb8_const(0xe6, 0xe6, 0xea);
    const PROBLEM: Color = Color::from_rgb8_const(0xb4, 0x1c, 0x1c);
    const WHITE: Color = Color::from_rgb8_const(0xff, 0xff, 0xff);
    let mut doc = Document::new("Sheet");
    let page = doc.first_page().ok_or_else(|| EngineError::Other("no page to draw the sheet on".into()))?;
    let mut add = |kind: NodeKind, color: Color, x: u32, y: u32, w: u32, h: u32| -> Result<()> {
        let id = doc.create(page, kind, "", f64::from(x), f64::from(y), f64::from(w), f64::from(h)).map_err(|e| EngineError::Other(e.to_string()))?;
        if let Some(n) = doc.node_mut(id) {
            n.fills = vec![Paint::solid(color)];
        }
        Ok(())
    };
    let text = |s: String, size: f64| {
        let mut t = TextData::new(s);
        t.style.font_family = "Inter".into();
        t.style.font_style = "Bold".into();
        t.style.font_size = size;
        t.auto_resize = TextAutoResize::Truncate;
        t.max_lines = 1;
        NodeKind::Text(t.into())
    };
    add(NodeKind::Rectangle, BACK, 0, 0, width, height)?;
    for (page, pix, x, y) in placed {
        let (x, y, problems) = (*x, *y, page.findings.len());
        let (color, edge) = if problems > 0 { (PROBLEM, BORDER) } else { (EDGE, 1) };
        add(NodeKind::Rectangle, color, x - edge, y - edge, pix.width() + 2 * edge, pix.height() + 2 * edge)?;
        let mut room = column;
        if problems > 0 {
            room -= COUNT_WIDTH + 6;
            add(NodeKind::Rectangle, PROBLEM, x + room + 6, y - LABEL + 1, COUNT_WIDTH, LABEL - 5)?;
            let count = if problems == 1 { "1 problem".to_string() } else { format!("{problems} problems") };
            add(text(count, 12.0), WHITE, x + room + 12, y - LABEL + 3, COUNT_WIDTH - 8, 16)?;
        }
        add(text(format!("{}  {}", page.number, page.name), 14.0), INK, x, y - LABEL + 2, room, 18)?;
    }
    let layers = doc.node(page).map(|p| p.children.clone()).unwrap_or_default();
    let area = Rect::new(0.0, 0.0, f64::from(width), f64::from(height));
    figcraft_render::render_area(&doc, &layers, area, 1.0).ok_or_else(|| EngineError::Other("the sheet can't be drawn".into()))
}

/// Put the opaque `from` on `to` with its top left at (`x`, `y`); what lies outside is left out.
fn copy(to: &mut Pixmap, from: &Pixmap, x: u32, y: u32) {
    let (stride, width) = (to.width() as usize * 4, from.width() as usize * 4);
    let rows = to.data_mut().chunks_exact_mut(stride).skip(y as usize);
    for (row, src) in rows.zip(from.data().chunks_exact(width)) {
        if let Some(part) = row.get_mut(x as usize * 4..).and_then(|r| r.get_mut(..width)) {
            part.copy_from_slice(src);
        }
    }
}

/// `design.sheet`: one contact sheet as PNG data with the problems on its pages.
pub(super) fn sheet_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "design.sheet";
    let doc = s.doc()?;
    let (mut shown, loose) = match super::ids_arg(CMD, p)? {
        Some(ids) => {
            if let Some(id) = ids.iter().find(|id| doc.node(**id).is_none()) {
                return Err(EngineError::NoNode(*id));
            }
            (numbered(doc, &ids), 0)
        }
        None => pages(doc, None),
    };
    let sheets = shown.len().div_ceil(PAGES_PER_SHEET);
    if sheets == 0 {
        return Err(bad(CMD, "there is nothing to show: no visible layers"));
    }
    let number = params::opt_index(CMD, p, "sheet")?.unwrap_or(1);
    let Some(on) = number.checked_sub(1).and_then(|n| shown.chunks_mut(PAGES_PER_SHEET).nth(n)) else {
        return Err(bad(CMD, format!("`sheet` must be 1 to {sheets}")));
    };
    let reviewed = review(doc, on, REVIEW_TIME);
    let (png, width, height) = sheet(doc, on)?;
    let list: Vec<Value> = on.iter().map(|p| json!({"number": p.number, "id": p.id, "name": p.name})).collect();
    let findings: Vec<Value> = on
        .iter()
        .flat_map(|p| p.findings.iter().map(|f| json!({"page": p.number, "rule": f.rule, "node": f.layer, "path": f.path, "message": f.message})))
        .collect();
    let mut out = json!({
        "format": "png", "sheet": number, "sheets": sheets, "width": width, "height": height,
        "pages": list, "findings": findings, "checked": reviewed.pages,
        "data": base64::engine::general_purpose::STANDARD.encode(&png),
    });
    if let Some(note) = note(on.len(), reviewed, loose) {
        out["note"] = json!(note);
    }
    Ok(out)
}

/// What a sheet or its findings leave out, for the reader; `None`: nothing.
pub fn note(pages: usize, reviewed: Reviewed, loose: usize) -> Option<String> {
    let mut notes = Vec::new();
    if reviewed.pages < pages {
        notes.push(format!(
            "the layout check stopped after {} s: pages past the first {} of {pages} weren't checked (design.audit checks them with their ids)",
            REVIEW_TIME.as_secs(),
            reviewed.pages
        ));
    }
    if reviewed.partly > 0 {
        notes.push(format!("{} pages hold more than the layout check measures, so they were checked in part", reviewed.partly));
    }
    if loose > 0 {
        notes.push(format!("{loose} top-level layers outside any frame are on no picture"));
    }
    (!notes.is_empty()).then(|| notes.join("; "))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Any page shapes and counts stay inside what a model reads without scaling down, and twelve
    /// usual pages are drawn large enough for a heading.
    #[test]
    fn a_grid_stays_inside_the_limits_and_keeps_headings_readable() {
        for size in [(1440.0, 900.0), (595.0, 842.0), (390.0, 844.0), (1440.0, 12_000.0), (6000.0, 200.0), (24.0, 24.0)] {
            for n in 1..=PAGES_PER_SHEET {
                let g = grid(&vec![size; n]);
                let (c, rows) = (g.columns as u32, n.div_ceil(g.columns) as u32);
                let (w, h) = (GAP + c * (g.cell.0 + GAP), GAP + rows * (g.cell.1 + GAP + LABEL));
                assert!(w.max(h) <= MAX_SIDE_PATCHES * PATCH, "{n} of {size:?}: {w}×{h}");
                assert!(w.div_ceil(PATCH) * h.div_ceil(PATCH) <= MAX_PATCHES, "{n} of {size:?}: {w}×{h}");
            }
        }
        for (size, heading) in [((1440.0, 900.0), 40.0), ((595.0, 842.0), 24.0)] {
            let g = grid(&[size; PAGES_PER_SHEET]);
            let scale = (f64::from(g.cell.0) / size.0).min(f64::from(g.cell.1) / size.1);
            assert!(heading * scale >= 8.0, "a heading of {heading} on {size:?} is {} px", heading * scale);
        }
    }

    /// Out of time, pages are left unchecked and the note says so.
    #[test]
    fn a_review_out_of_time_says_where_it_stopped() {
        let mut s = Session::new();
        for x in [0, 400] {
            s.execute("node.create", &json!({"type": "frame", "x": x, "y": 0, "width": 300, "height": 200})).unwrap();
        }
        let doc = s.doc().unwrap();
        let (mut shown, _) = pages(doc, None);
        let reviewed = review(doc, &mut shown, Duration::ZERO);
        assert_eq!(reviewed.pages, 0);
        assert!(note(shown.len(), reviewed, 0).unwrap().contains("weren't checked"));
        assert_eq!(note(shown.len(), review(doc, &mut shown, Duration::from_secs(600)), 0), None);
    }

    /// Pages show what the canvas draws: no frame of a hidden section, a page that holds only a
    /// section, and no room for a hidden layer.
    #[test]
    fn pages_hold_what_the_canvas_draws() {
        let mut s = Session::new();
        let mut make = |kind: &str, parent: Option<&Value>, x: i32| {
            let mut p = json!({"type": kind, "x": x, "y": 0, "width": 300, "height": 200});
            if let Some(parent) = parent {
                p["parent"] = parent.clone();
            }
            s.execute("node.create", &p).unwrap()["id"].clone()
        };
        let section = make("section", None, 0);
        make("rectangle", Some(&section), 20);
        let far = make("rectangle", None, 90_000);
        s.execute("node.set", &json!({"id": far, "props": {"visible": false}})).unwrap();
        let doc = s.doc().unwrap();
        let (shown, _) = pages(doc, None);
        assert_eq!(shown.iter().map(|p| p.id).collect::<Vec<_>>(), doc.pages, "the page, for its section");
        let (_, area) = drawn(doc, shown[0].id).unwrap();
        assert!(area.width() < 1000.0, "{area:?} has no room for the hidden layer");

        // A section that hides its contents: no room and no findings for what is in it.
        let text = json!({"text": "\u{0378}", "parent": section, "x": 50_000, "y": 0});
        s.execute("text.create", &text).unwrap();
        let hide = |s: &mut Session, hidden: bool| s.execute("section.toggleContents", &json!({"ids": [section], "hidden": hidden})).unwrap();
        hide(&mut s, true);
        let doc = s.doc().unwrap();
        let (mut shown, _) = pages(doc, None);
        review(doc, &mut shown, Duration::from_secs(600));
        assert!(shown[0].findings.is_empty(), "{:?}", shown[0].findings);
        assert!(drawn(doc, shown[0].id).unwrap().1.width() < 1000.0);
        hide(&mut s, false);

        let frame = s.execute("node.create", &json!({"type": "frame", "parent": section, "x": 20, "y": 20, "width": 50, "height": 50})).unwrap();
        let ids = |s: &Session| pages(s.doc().unwrap(), None).0.iter().map(|p| json!(p.id)).collect::<Vec<_>>();
        assert_eq!(ids(&s), [frame["id"].clone()]);
        s.execute("node.set", &json!({"id": section, "props": {"visible": false}})).unwrap();
        assert!(ids(&s).is_empty(), "nothing is drawn");

        // Asked for by id, the frame is drawn all the same, so its problems count.
        figcraft_text::scan_system_fonts();
        s.execute("text.create", &json!({"text": "Too long for this frame", "parent": frame["id"], "x": 0, "y": 0})).unwrap();
        let doc = s.doc().unwrap();
        let mut asked = numbered(doc, &[crate::params::id_of(&frame["id"]).unwrap()]);
        review(doc, &mut asked, Duration::from_secs(600));
        assert!(asked[0].findings.iter().any(|f| f.rule == "layout.text-outside"), "{:?}", asked[0].findings);
    }

    /// The command returns a readable PNG with the page a problem is on, and names characters no
    /// font has.
    #[test]
    fn the_command_names_the_page_of_each_problem() {
        // Measure with system fonts when the optional craft-fonts checkout is absent.
        figcraft_text::scan_system_fonts();
        let mut s = Session::new();
        let mut frame = |x: i32, name: &str, text: &str| {
            let f = s.execute("node.create", &json!({"type": "frame", "name": name, "x": x, "y": 0, "width": 300, "height": 200})).unwrap();
            s.execute("text.create", &json!({"text": text, "x": 200, "y": 20, "parent": f["id"], "props": {"name": "Line"}})).unwrap();
        };
        frame(0, "Fine", "ok");
        frame(400, "Too long", "This line is far too long for the frame it is in");
        frame(800, "Tofu", "\u{0378}");
        let r = s.execute("design.sheet", &json!({})).unwrap();
        let png = base64::engine::general_purpose::STANDARD.decode(r["data"].as_str().unwrap()).unwrap();
        assert!(png.starts_with(b"\x89PNG"));
        let on = |rule: &str| -> Vec<u64> {
            r["findings"].as_array().unwrap().iter().filter(|f| f["rule"] == rule).filter_map(|f| f["page"].as_u64()).collect()
        };
        assert_eq!(on("layout.text-outside"), [2], "{r}");
        assert_eq!(on("text.missing-glyph"), [3], "{r}");
        assert!(s.execute("design.sheet", &json!({"sheet": 2})).is_err(), "there is one sheet");
    }
}
