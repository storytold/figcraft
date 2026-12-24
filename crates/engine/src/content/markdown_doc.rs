//! Documents (gap 31): a frame holding Markdown source ([`Node::markdown`]) whose layers its source
//! makes: a text for each heading, paragraph and list, and a code block for each fenced block. The
//! commands only write the source; [`settle`] keeps the layers in step with it in the normalize
//! pass, so every entry point (`node.create`, `node.set`, undo, a live session's edit) ends the
//! same. A block's layer is updated in place and only when it differs, so a second pass, a
//! reopened file and a live session's copy of the layers change nothing.

use std::collections::BTreeSet;

use figcraft_color::Paint;
use figcraft_doc::{
    AutoLayout, BoardItem, CODE_FONT, CodeLanguage, Document, LayoutMode, LineHeight, ListStyle, MD_BROKEN, MD_INK, MD_LINK, MD_MAX_CHARS, MD_PAPER,
    MD_RADIUS, MD_TEXT_SIZE, MD_VARIABLE_LINK, MdBlock, MdInline, MdItem, MdStyle, MdTarget, Node, NodeId, NodeKind, ParaList, Sizing, StyleRun,
    TextAutoResize, TextData, TextDecoration, TextStyle, list_item_starts_counting, md_blocks, md_heading_size, md_inline, md_target,
};
use figcraft_geom::Point;
use serde_json::{Value, json};

use crate::tools::{PointerEvent, ToolId};
use crate::{CommandSpec, Result, Session, bad, spec};

/// Why a layer can't be put in a document.
pub(crate) const NO_LAYERS_IN: &str = "a document's layers are made from its Markdown source: edit its `markdown` instead";

/// The auto layout a new document has: its blocks stacked inside the padding.
fn doc_layout() -> AutoLayout {
    AutoLayout { mode: LayoutMode::Vertical, gap: figcraft_doc::MD_GAP, padding: [figcraft_doc::MD_PAD; 4], ..AutoLayout::default() }
}

/// Make new frame `n` a document holding `source`: the paper, its layout and its source (its
/// layers follow in the normalize pass).
pub(crate) fn init(n: &mut Node, source: String) {
    n.fills = vec![Paint::solid(MD_PAPER)];
    n.corners.radii = [MD_RADIUS; 4];
    n.effects = vec![crate::board::soft_shadow()];
    n.layout = Some(doc_layout());
    n.child_layout.sizing_v = Sizing::Hug;
    n.markdown = Some(source.into());
}

/// `v` as a document's source: a string of at most [`MD_MAX_CHARS`] characters, kept as written
/// (exporting it gives it back unchanged).
pub(crate) fn source_of(cmd: &str, v: &Value) -> Result<String> {
    let s = v.as_str().ok_or_else(|| bad(cmd, "`markdown` is a string of Markdown"))?;
    if s.chars().count() > MD_MAX_CHARS {
        return Err(bad(cmd, format!("`markdown` is at most {MD_MAX_CHARS} characters")));
    }
    Ok(s.to_string())
}

/// The document `id` is or is inside, if any.
pub fn document_of(doc: &Document, id: NodeId) -> Option<NodeId> {
    std::iter::once(id).chain(doc.ancestors(id)).find(|a| doc.node(*a).is_some_and(|n| n.markdown.is_some()))
}

/// What a document's layer or variable link finds in `doc`, by its exact id: a layer on a page (not
/// a page, nor a library copy kept off the pages), or a variable of this file with its collection.
enum Found {
    Layer(NodeId),
    Variable { id: String, collection: String },
}

fn resolve(doc: &Document, target: &MdTarget) -> Option<Found> {
    match target {
        MdTarget::Layer(id) => doc.page_of(*id).filter(|pg| pg != id && doc.pages.contains(pg)).map(|_| Found::Layer(*id)),
        MdTarget::Variable(id) => doc
            .variables
            .get_by_id(id)
            .filter(|v| !crate::library::is_remote_variable(doc, &v.id))
            .map(|v| Found::Variable { id: v.id.clone(), collection: v.collection.clone() }),
        MdTarget::Bad => None,
    }
}

/// The link of document text `leaf` at page point `p`, if `leaf` is a document's text and a link is
/// drawn there.
pub(crate) fn link_at(doc: &Document, leaf: NodeId, p: Point) -> Option<String> {
    let n = doc.node(leaf)?;
    let td = n.kind.text()?;
    if !td.runs.iter().any(|r| r.style.link.is_some()) || doc.node(n.parent?)?.markdown.is_none() {
        return None;
    }
    let (layout, dy) = figcraft_text::layout_node(n)?;
    let local = doc.world_transform(leaf).inverse() * p;
    let at = Point::new(local.x, local.y - dy);
    td.runs.iter().find_map(|r| {
        let url = r.style.link.as_ref()?;
        layout.selection_rects(r.start, r.end).iter().any(|b| b.contains(at)).then(|| url.clone())
    })
}

/// Follow link `url` of a document: a layer's is selected on its page and zoomed to, a variable's
/// opens in the Variables window, a web or mail link opens in the browser. One whose layer or
/// variable is gone is refused and changes nothing.
fn follow_link(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "document.followLink";
    let url = crate::params::req_string(CMD, p, "url")?;
    let found = match md_target(&url) {
        Some(t) => resolve(s.doc()?, &t).ok_or_else(|| bad(CMD, "the layer or variable this link names is no longer in the file"))?,
        None if crate::doc_urls::openable(&url) => {
            s.request_ui("open.url", json!({"url": url}));
            return Ok(json!({"url": url}));
        }
        None => return Err(bad(CMD, format!("`{url}` is not a layer, variable, web or mail link"))),
    };
    match found {
        Found::Layer(id) => {
            crate::cmd::edit::select_and_page(s, vec![id])?;
            s.ds_mut()?.zoom_to_selection();
            Ok(json!({"layer": id}))
        }
        Found::Variable { id, collection } => {
            s.request_ui("variable.open", json!({"id": id, "collection": collection}));
            Ok(json!({"variable": id}))
        }
    }
}

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![spec!(
        "document.followLink",
        "Follow link",
        "{url}  a document's link, as a click on it on the canvas follows it: a layer's (`figcraft://node/<id>`, a component's too) selects that layer on its page and zooms to it; a variable's (`figcraft://variable/<id>`) asks the UI to open it in the Variables window; a web or mail link goes to the UI to open. Ids match exactly. A link whose layer or variable is gone (drawn struck through) is refused and changes nothing → {layer} | {variable} | {url}",
        false,
        follow_link
    )]
}

impl Session {
    /// A plain click at `p` on a document's link follows it (`document.followLink`); a broken one
    /// only says so.
    pub(crate) fn document_link_click(&mut self, p: Point, tol: f64) -> Result<()> {
        let (doc, page) = (self.doc()?.clone(), self.page()?);
        let Some(url) = self.hit(&doc, page, p, tol).and_then(|leaf| link_at(&doc, leaf, p)) else { return Ok(()) };
        if let Err(e) = self.execute("document.followLink", &json!({"url": url})) {
            self.message = Some(e.to_string());
        }
        Ok(())
    }

    /// A press with the Document tool: a document there, its source field focused to write in.
    pub(crate) fn document_down(&mut self, ev: &PointerEvent) -> Result<()> {
        if self.ds()?.text_edit.is_some() {
            crate::textedit::end(self)?;
        }
        let r = self.execute("node.create", &json!({"type": "document", "x": ev.x.round(), "y": ev.y.round()}))?;
        if !self.prefs.keep_tool {
            self.set_tool(ToolId::Move);
        }
        self.request_ui("document.editSource", json!({"id": r.get("id")}));
        Ok(())
    }
}

/// What one block of a document is drawn as.
enum Want {
    Text(Box<TextData>),
    Code(CodeLanguage, String),
}

/// A text for one block: `size`, a heading bold and tighter, as tall as its lines.
fn base(size: f64, heading: bool) -> TextData {
    let mut td = TextData { auto_resize: TextAutoResize::Height, ..TextData::default() };
    td.style.font_size = size;
    td.style.line_height = LineHeight::Percent(if heading { 125.0 } else { 150.0 });
    if heading {
        td.style.set_font_style("Bold");
    }
    td
}

/// `td` holding `inline`'s text, its marks as style runs.
fn styled(doc: &Document, mut td: TextData, inline: &MdInline) -> TextData {
    td.characters = inline.text.clone();
    td.runs = runs(doc, &td.style, inline);
    td
}

/// The runs `inline`'s marks make on text styled `base`: strong bold, emphasis italic, code in the
/// code font, links underlined in the link colour, or struck through in the broken colour when
/// the layer or variable they name isn't in `doc`. Touching characters with the same marks share
/// a run, and nothing is a run that looks like `base`.
fn runs(doc: &Document, base: &TextStyle, inline: &MdInline) -> Vec<StyleRun> {
    let n = inline.text.chars().count();
    // Each character's marks: strong, emphasis, code, and its link (by span).
    let mut marks = vec![(false, false, false, None::<usize>); n];
    for (k, (a, b, style)) in inline.spans.iter().enumerate() {
        for m in marks.get_mut(*a..*b).into_iter().flatten() {
            match style {
                MdStyle::Strong => m.0 = true,
                MdStyle::Emphasis => m.1 = true,
                MdStyle::Code => m.2 = true,
                MdStyle::Link(url) if !url.is_empty() => m.3 = Some(k),
                MdStyle::Link(_) => {}
            }
        }
    }
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(m) = marks.get(i) {
        let j = (i..n).find(|&j| marks.get(j) != Some(m)).unwrap_or(n);
        let mut s = base.clone();
        let bold = m.0 || base.weight() >= 700;
        if m.0 || m.1 {
            s.set_font_style(match (bold, m.1) {
                (true, true) => "Bold Italic",
                (true, false) => "Bold",
                _ => "Italic",
            });
        }
        if m.2 {
            s.font_family = CODE_FONT.into();
        }
        if let Some((_, _, MdStyle::Link(url))) = m.3.and_then(|k| inline.spans.get(k)) {
            s.link = Some(url.clone());
            link_look(doc, url, &mut s);
        }
        if s != *base {
            out.push(StyleRun { start: i, end: j, style: s });
        }
        i = j;
    }
    out
}

/// Link `url`'s look on `s`: underlined in the link colour, or struck through in the broken colour
/// when the layer or variable it names isn't in `doc`.
fn link_look(doc: &Document, url: &str, s: &mut TextStyle) {
    let broken = md_target(url).is_some_and(|t| resolve(doc, &t).is_none());
    s.decoration = if broken { TextDecoration::Strikethrough } else { TextDecoration::Underline };
    s.fills = Some(vec![Paint::solid(if broken { MD_BROKEN } else { MD_LINK })]);
}

/// One text for a list: an item a paragraph, bulleted or numbered at its level; a numbered item
/// where counting starts keeps the number written.
fn list_data(doc: &Document, items: &[MdItem]) -> TextData {
    let mut td = base(MD_TEXT_SIZE, false);
    let mut all = MdInline::default();
    let mut paragraphs = Vec::with_capacity(items.len());
    let mut at = 0;
    for (k, item) in items.iter().enumerate() {
        if k > 0 {
            all.text.push('\n');
            at += 1;
        }
        let r = md_inline(&item.text);
        all.spans.extend(r.spans.into_iter().map(|(a, b, s)| (a + at, b + at, s)));
        at += r.text.chars().count();
        all.text.push_str(&r.text);
        let list = if item.ordered { ListStyle::Numbered } else { ListStyle::Bulleted };
        let start_offset = if item.ordered { item.number.saturating_sub(1) } else { 0 };
        paragraphs.push(ParaList { list, indent: item.level, start_offset, ..ParaList::default() });
    }
    let starts = list_item_starts_counting(&paragraphs);
    for (pl, starts) in paragraphs.iter_mut().zip(starts) {
        if !starts {
            pl.start_offset = 0;
        }
    }
    // One kind of item at one level, counting from 1, is the layer's list style.
    match paragraphs.first().copied() {
        Some(first) if first == (ParaList { list: first.list, ..ParaList::default() }) && paragraphs.iter().all(|p| *p == first) => {
            td.list = first.list
        }
        _ => td.paragraphs = paragraphs,
    }
    styled(doc, td, &all)
}

/// The layers `source` asks for, in order (its links checked against `doc`).
fn wants(doc: &Document, source: &str) -> Vec<Want> {
    md_blocks(source)
        .into_iter()
        .map(|b| match b {
            MdBlock::Heading { level, text } => Want::Text(Box::new(styled(doc, base(md_heading_size(level), true), &md_inline(&text)))),
            MdBlock::Paragraph(text) => Want::Text(Box::new(styled(doc, base(MD_TEXT_SIZE, false), &md_inline(&text)))),
            MdBlock::List(items) => Want::Text(Box::new(list_data(doc, &items))),
            MdBlock::Code { language, code } => Want::Code(language, code),
        })
        .collect()
}

/// In the normalize pass, before text is measured: every document an edit touched, or whose
/// layers it touched or removed, has the layers its source asks for again.
pub(crate) fn settle(doc: &mut Document, before: &Document, touched: &BTreeSet<NodeId>) {
    let docs: BTreeSet<NodeId> = touched
        .iter()
        .filter_map(|&id| if doc.contains(id) { Some(id) } else { before.node(id).and_then(|n| n.parent).filter(|p| doc.contains(*p)) })
        .filter_map(|id| document_of(doc, id))
        .collect();
    let mut blocks = BTreeSet::new();
    for d in docs {
        build(doc, d, &mut blocks);
    }
    if !blocks.is_empty() {
        crate::board::settle_code(doc, &blocks);
    }
}

/// In the normalize pass, once layers stopped coming and going (instances synced, empty groups
/// gone): when a layer came or went, or the variables changed (`revalued`), the links of documents
/// into the file show broken, or whole again. Only their look changes, never their size.
pub(crate) fn refresh_links(doc: &mut Document, before: &Document, touched: &BTreeSet<NodeId>, revalued: bool) {
    if !revalued && touched.iter().all(|&id| doc.contains(id) == before.contains(id)) {
        return;
    }
    let links = |n: &Node| n.markdown.as_ref().is_some_and(|m| m.contains(NodeId::LINK_PREFIX) || m.contains(MD_VARIABLE_LINK));
    let texts: Vec<NodeId> = doc.nodes().filter(|n| links(n)).flat_map(|n| n.children.clone()).collect();
    for c in texts {
        let Some(td) = doc.node(c).and_then(|n| n.kind.text()) else { continue };
        let mut runs = td.runs.clone();
        for r in &mut runs {
            if let Some(url) = r.style.link.clone().filter(|u| md_target(u).is_some()) {
                link_look(doc, &url, &mut r.style);
            }
        }
        if runs != td.runs
            && let Some(td) = doc.node_mut(c).and_then(|n| n.kind.text_mut())
        {
            td.runs = runs;
        }
    }
}

/// Document `d`'s layers made what its source asks for; its code blocks go into `blocks`.
fn build(doc: &mut Document, d: NodeId, blocks: &mut BTreeSet<NodeId>) {
    let Some(n) = doc.node(d) else { return };
    let Some(source) = n.markdown.clone() else { return };
    // Its blocks stack, and it is as tall as they are (padding and gap are the user's).
    let stacks = n.layout.as_ref().is_some_and(|l| l.mode == LayoutMode::Vertical);
    if (!stacks || n.child_layout.sizing_v != Sizing::Hug)
        && let Some(n) = doc.node_mut(d)
    {
        if !stacks {
            n.layout = Some(doc_layout());
        }
        n.child_layout.sizing_v = Sizing::Hug;
    }
    let inner = doc.node(d).map_or(1.0, |n| {
        let pad = n.layout.as_ref().map_or([0.0; 4], |l| l.padding);
        (n.width - pad[1] - pad[3]).max(1.0)
    });
    let wants = wants(doc, &source);
    let count = wants.len();
    for (k, want) in wants.into_iter().enumerate() {
        let have = doc.node(d).and_then(|n| n.children.get(k).copied());
        match want {
            Want::Text(td) => match have.filter(|c| doc.node(*c).is_some_and(|n| n.kind.text().is_some() && n.board.is_none())) {
                Some(c) => set_text(doc, c, *td),
                None => add_text(doc, d, k, inner, *td),
            },
            Want::Code(language, code) => {
                // A block is kept only with its code text in it (the gutter is the absolute one).
                let whole = |c: NodeId| {
                    doc.node(c).is_some_and(|n| matches!(n.board, Some(BoardItem::CodeBlock { .. })))
                        && crate::board::text_of(doc, c).and_then(|t| doc.node(t)).is_some_and(|t| !t.child_layout.absolute)
                };
                let block = match have {
                    Some(c) if whole(c) => Some(c),
                    Some(c) if doc.node(c).is_some_and(|n| n.board.is_some()) => {
                        let _ = doc.remove(c);
                        add_code(doc, d, k, inner, language)
                    }
                    _ => add_code(doc, d, k, inner, language),
                };
                if let Some(b) = block {
                    set_code(doc, b, language, &code);
                    blocks.insert(b);
                }
            }
        }
    }
    // Layers past the blocks go.
    let extra: Vec<NodeId> = doc.node(d).map(|n| n.children.iter().skip(count).copied().collect()).unwrap_or_default();
    for c in extra {
        let _ = doc.remove(c);
    }
}

/// A layer's name for text `td`: its first line, as a new text layer is named.
fn name_of(td: &TextData) -> String {
    let first: String = td.characters.lines().next().unwrap_or("").chars().take(64).collect();
    if first.trim().is_empty() { "Text".into() } else { first }
}

/// Text layer `c` holding `td` in the document's ink, as wide as the document's inside; written
/// only where it differs.
fn set_text(doc: &mut Document, c: NodeId, td: TextData) {
    let fills = vec![Paint::solid(MD_INK)];
    let Some(n) = doc.node(c) else { return };
    let same_text = matches!(&n.kind, NodeKind::Text(t) if **t == td);
    if same_text && n.fills == fills && n.child_layout.sizing_h == Sizing::Fill {
        return;
    }
    if let Some(n) = doc.node_mut(c) {
        if !same_text {
            n.name = name_of(&td);
            n.kind = NodeKind::Text(td.into());
        }
        n.fills = fills;
        n.child_layout.sizing_h = Sizing::Fill;
    }
}

/// A new text layer for `td` at index `k` of document `d`, `width` wide until layout fills it.
fn add_text(doc: &mut Document, d: NodeId, k: usize, width: f64, td: TextData) {
    let id = doc.alloc_id();
    let mut n = Node::new(id, NodeKind::Text(td.into()), "Text", width, 1.0);
    n.fills = vec![Paint::solid(MD_INK)];
    n.child_layout.sizing_h = Sizing::Fill;
    if let NodeKind::Text(td) = &n.kind {
        n.name = name_of(td);
    }
    if let Err(e) = doc.insert(n, d, Some(k)) {
        log::warn!("document {d}: a block's text was not added: {e}");
    }
}

/// A new code block at index `k` of document `d`, filling its width.
fn add_code(doc: &mut Document, d: NodeId, k: usize, width: f64, language: CodeLanguage) -> Option<NodeId> {
    let made = crate::board::make_code_block(doc, d, (0.0, 0.0), width, language, "").and_then(|(b, _)| {
        doc.reorder(b, k)?;
        doc.get_mut(b)?.child_layout.sizing_h = Sizing::Fill;
        Ok(b)
    });
    made.map_err(|e| log::warn!("document {d}: a code block was not added: {e}")).ok()
}

/// Code block `b` in `language` holding `code` (its colours and line numbers follow in
/// [`crate::board::settle_code`]); written only where it differs.
fn set_code(doc: &mut Document, b: NodeId, language: CodeLanguage, code: &str) {
    if doc.node(b).is_some_and(|n| n.board != Some(BoardItem::CodeBlock { language }))
        && let Some(n) = doc.node_mut(b)
    {
        n.board = Some(BoardItem::CodeBlock { language });
    }
    if doc.node(b).is_some_and(|n| n.child_layout.sizing_h != Sizing::Fill)
        && let Some(n) = doc.node_mut(b)
    {
        n.child_layout.sizing_h = Sizing::Fill;
    }
    let Some(t) = crate::board::text_of(doc, b) else { return };
    if doc.node(t).and_then(|n| n.kind.text()).is_some_and(|td| td.characters != code)
        && let Some(NodeKind::Text(td)) = doc.node_mut(t).map(|n| &mut n.kind)
    {
        td.characters = code.to_string();
        // Its colours are worked out again from the new code.
        td.runs.clear();
    }
}
