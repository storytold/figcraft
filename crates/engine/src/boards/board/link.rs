//! Link cards (#2205): a web address on a board as a card ([`BoardItem::Link`]) showing the page's
//! title and site, and its picture once a preview is read. `board.link` makes the card from the
//! address alone, so it works offline; `board.linkPreview` reads the page through the session's
//! network link ([`NetRequest::Web`]) and fills the card in: its title, a one-line description,
//! its site and its picture. Run again (the bar's Refresh preview) it shows what the page says
//! now. Without the network (the browser
//! build, headless sessions) the preview fails with a reason and the card stays as it was made.

use figcraft_color::{Color, ImageScaleMode, Paint, PaintKind};
use figcraft_doc::{AutoLayout, BoardItem, Document, LayoutMode, NodeId, NodeKind, Sizing, TextAlignH};
use serde_json::{Value, json};

use super::code::coord;
use super::items::{add, add_text, soft_shadow};
use super::{AUTHOR_INK, INK, Result, Session, bad, parent_of, req_string, req_targets, require};
use crate::EngineError;
use crate::live::{NetReply, NetRequest, WebPage};

/// The card's width, padding, gap between its layers and the picture's height.
const LINK_W: f64 = 320.0;
const LINK_PAD: f64 = 12.0;
const LINK_GAP: f64 = 4.0;
const PICTURE_H: f64 = 160.0;
/// The longest address a card takes, and how much of a page's title, description and site it
/// keeps.
const MAX_URL: usize = 2048;
const MAX_TITLE: usize = 300;
const MAX_DESCRIPTION: usize = 300;
const MAX_SITE: usize = 100;
/// The name of a card's description layer: the one line between its title and its site.
const DESCRIPTION: &str = "Description";
/// The name of a card's picture layer.
const PICTURE: &str = "Picture";
/// The plug-in data key marking a card's generated layers with their part (`title`,
/// `description`, `site`, `picture`) and their own id (`title:42`): a refresh rewrites only
/// those, wherever they sit and whatever they are named, and leaves the layers the user added,
/// copies of generated ones among them, alone.
const PART: &str = "figcraft.linkPart";
/// How much of a page is searched for its title and picture (they are in its head).
const MAX_HEAD: usize = 512 << 10;

/// `text` when it is one web address (`http` or `https`, nothing else around it): what a paste on
/// a board turns into a link card.
pub fn web_address(text: &str) -> Option<&str> {
    let url = text.trim();
    let (scheme, rest) = url.split_once("://")?;
    let ok = (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        && url.len() <= MAX_URL
        && !url.chars().any(|c| c.is_whitespace() || c.is_control())
        && !host(rest).is_empty();
    ok.then_some(url)
}

/// The host of an address without its scheme (no credentials, no port).
fn host(rest: &str) -> &str {
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    host.rsplit_once(':').filter(|(_, port)| port.chars().all(|c| c.is_ascii_digit())).map_or(host, |(h, _)| h)
}

/// The site a card names for `url`: its host without a leading `www.`.
fn site_of(url: &str) -> String {
    let h = host(url.split_once("://").map_or(url, |(_, r)| r));
    h.strip_prefix("www.").unwrap_or(h).to_ascii_lowercase()
}

pub(super) fn link_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "board.link";
    require(s, cmd)?;
    let url = req_string(cmd, p, "url")?;
    let url = web_address(&url).ok_or_else(|| bad(cmd, "`url` is one http or https address"))?.to_string();
    let parent = parent_of(cmd, s, p)?;
    let (vx, vy) = {
        let ds = s.ds()?;
        let c = ds.doc.world_transform(parent).inverse() * figcraft_geom::Point::new(ds.view.cx, ds.view.cy);
        (c.x, c.y)
    };
    let x = coord(cmd, p, "x", vx - LINK_W / 2.0)?;
    let y = coord(cmd, p, "y", vy - 40.0)?;
    let doc = s.doc_mut()?;
    let inner = LINK_W - 2.0 * LINK_PAD;
    let card = add(doc, parent, NodeKind::Frame, "Link", (x, y), (LINK_W, 80.0), |n| {
        n.fills = vec![Paint::solid(Color::WHITE)];
        n.corners.radii = [8.0; 4];
        n.effects = vec![soft_shadow()];
        n.layout = Some(AutoLayout { mode: LayoutMode::Vertical, gap: LINK_GAP, padding: [LINK_PAD; 4], ..AutoLayout::default() });
        n.child_layout.sizing_v = Sizing::Hug;
        n.board = Some(BoardItem::Link { url: url.clone() });
    })?;
    let title = add_text(doc, card, &url, 14.0, INK, TextAlignH::Left, inner)?;
    if let Some(NodeKind::Text(td)) = doc.node_mut(title).map(|n| &mut n.kind) {
        td.style.font_style = "Bold".into();
    }
    mark(doc, title, "title")?;
    let site = add_text(doc, card, &site_of(&url), 12.0, AUTHOR_INK, TextAlignH::Left, inner)?;
    mark(doc, site, "site")?;
    s.set_selection(vec![card]);
    Ok(json!({"id": card, "url": url}))
}

/// What a page says about itself: its title, description, site name and picture.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Meta {
    pub title: Option<String>,
    pub description: Option<String>,
    pub site: Option<String>,
    pub image: Option<String>,
}

/// The title, description, site name and picture a page's head names: its sharing tags first,
/// then its `<title>` and its `description` meta tag. Values are unescaped, their spaces collapsed.
pub(crate) fn meta(html: &str) -> Meta {
    let lower = html.to_ascii_lowercase();
    let end = lower.find("</head").unwrap_or(lower.len());
    let (html, lower) = (&html[..end], &lower[..end]);
    let mut tags: Vec<(String, String)> = Vec::new();
    let mut at = 0;
    while let Some(i) = lower[at..].find("<meta") {
        let start = at + i + 5;
        let Some(close) = tag_end(&lower[start..]) else { break };
        let attrs = attributes(&html[start..start + close]);
        let get = |k: &str| attrs.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
        if let (Some(key), Some(content)) = (get("property").or_else(|| get("name")), get("content")) {
            tags.push((key.to_ascii_lowercase(), content));
        }
        at = start + close;
    }
    // A value that is empty once unescaped (`&#32;`, `&nbsp;`) gives way to the next key.
    let first = |keys: &[&str]| keys.iter().find_map(|k| tags.iter().filter(|(n, _)| n == k).map(|(_, v)| clean(v)).find(|v| !v.is_empty()));
    let title_tag = lower.find("<title").and_then(|i| {
        let open = i + lower[i..].find('>')? + 1;
        let close = open + lower[open..].find("</title")?;
        Some(clean(&html[open..close])).filter(|t| !t.is_empty())
    });
    Meta {
        title: first(&["og:title", "twitter:title"]).or(title_tag).map(|t| t.chars().take(MAX_TITLE).collect()),
        description: first(&["og:description", "twitter:description", "description"]).map(|t| t.chars().take(MAX_DESCRIPTION).collect()),
        site: first(&["og:site_name", "application-name"]).map(|t| t.chars().take(MAX_SITE).collect()),
        image: first(&["og:image", "og:image:url", "og:image:secure_url", "twitter:image", "twitter:image:src"]),
    }
}

/// Where a tag's attributes end: its first `>` outside a quoted value.
fn tag_end(tag: &str) -> Option<usize> {
    let mut quote = None;
    let mut after_eq = false;
    for (i, c) in tag.char_indices() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == '>' => return Some(i),
            // As in `attributes`, a quote opens a value only right after `=`.
            None if after_eq && (c == '"' || c == '\'') => quote = Some(c),
            None => {}
        }
        if !c.is_whitespace() {
            after_eq = c == '=';
        }
    }
    None
}

/// A tag's attributes (`name="value"`, `name='value'` or `name=value`), names lowercased.
fn attributes(tag: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = tag.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
    while !rest.is_empty() {
        let name_end = rest.find(|c: char| c.is_whitespace() || c == '=' || c == '/').unwrap_or(rest.len());
        let name = rest[..name_end].to_ascii_lowercase();
        rest = rest[name_end..].trim_start();
        let value = if let Some(after) = rest.strip_prefix('=') {
            let after = after.trim_start();
            let (value, left) = match after.chars().next() {
                Some(q @ ('"' | '\'')) => after[1..].split_once(q).unwrap_or((&after[1..], "")),
                _ => after.split_at(after.find(char::is_whitespace).unwrap_or(after.len())),
            };
            rest = left;
            value.to_string()
        } else {
            String::new()
        };
        if !name.is_empty() {
            out.push((name, value));
        }
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
    }
    out
}

/// Text from a page: character references unescaped, runs of white space one space.
fn clean(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        // A reference is short: only the next few bytes are searched for its end.
        let semi = rest.bytes().take(11).position(|b| b == b';').unwrap_or(0);
        let decoded = rest.get(1..semi).and_then(|name| {
            let c = match name {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "nbsp" => ' ',
                _ => {
                    let n = name.strip_prefix('#')?;
                    let code = match n.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                        None => n.parse().ok()?,
                    };
                    char::from_u32(code)?
                }
            };
            Some((c, name.len() + 2))
        });
        match decoded {
            Some((c, len)) => {
                out.push(c);
                rest = &rest[len..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `href` as an address from page `base`: absolute, scheme-relative, rooted or relative. `None`
/// for anything that isn't a web address then.
pub(crate) fn resolve(base: &str, href: &str) -> Option<String> {
    let href = href.trim();
    let (scheme, rest) = base.split_once("://")?;
    let origin_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let joined = if web_address(href).is_some() {
        href.to_string()
    } else if let Some(r) = href.strip_prefix("//") {
        format!("{scheme}://{r}")
    } else if href.starts_with('/') {
        format!("{scheme}://{}{href}", &rest[..origin_end])
    } else if href.contains(':') || href.is_empty() {
        return None;
    } else {
        let path = &rest[..rest.find(['?', '#']).unwrap_or(rest.len())];
        let dir = path.rfind('/').filter(|i| *i >= origin_end).map_or(format!("{path}/"), |i| path[..=i].to_string());
        format!("{scheme}://{dir}{href}")
    };
    web_address(&joined).map(without_dot_segments)
}

/// Address `url` with its path's `.` and `..` segments taken out (`..` never climbs past the root).
fn without_dot_segments(url: &str) -> String {
    let (scheme, rest) = url.split_once("://").unwrap_or(("", url));
    let path_start = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let path_end = rest.find(['?', '#']).unwrap_or(rest.len()).max(path_start);
    let mut kept: Vec<&str> = Vec::new();
    let segments: Vec<&str> = rest[path_start..path_end].split('/').skip(1).collect();
    for (i, seg) in segments.iter().enumerate() {
        let last = i + 1 == segments.len();
        match *seg {
            "." | ".." if last => {
                if *seg == ".." {
                    kept.pop();
                }
                kept.push("");
            }
            "." => {}
            ".." => _ = kept.pop(),
            seg => kept.push(seg),
        }
    }
    let path = if path_start == path_end { String::new() } else { format!("/{}", kept.join("/")) };
    format!("{scheme}://{}{path}{}", &rest[..path_start], &rest[path_end..])
}

/// The link card `p` names (`id`, default the selection) and its address.
fn card(cmd: &str, s: &Session, p: &Value) -> Result<(NodeId, String)> {
    let id = req_targets(cmd, s, p)?.first().copied().ok_or_else(|| bad(cmd, "select a link card"))?;
    match s.doc()?.get(id)?.board.clone() {
        Some(BoardItem::Link { url }) => Ok((id, url)),
        _ => Err(bad(cmd, "that isn't a link card")),
    }
}

pub(super) fn open_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "board.openLink";
    require(s, cmd)?;
    let (id, url) = card(cmd, s, p)?;
    s.request_ui("open.url", json!({"url": url}));
    Ok(json!({"id": id, "url": url}))
}

/// Read `url` through the session's network link.
fn read(s: &mut Session, url: &str) -> Result<WebPage> {
    match s.net(NetRequest::Web { url: url.to_string() })?.0 {
        NetReply::Web(Ok(page)) => Ok(page),
        NetReply::Web(Err(why)) => Err(EngineError::Other(why)),
        _ => Err(EngineError::Other("the network answered something else".into())),
    }
}

pub(super) fn preview_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "board.linkPreview";
    require(s, cmd)?;
    let (id, url) = card(cmd, s, p)?;
    let page = read(s, &url)?;
    let is_picture = page.content_type.trim().to_ascii_lowercase().starts_with("image/");
    let found = if is_picture {
        Meta { image: Some(page.url.clone()), ..Meta::default() }
    } else {
        meta(&String::from_utf8_lossy(&page.body[..page.body.len().min(MAX_HEAD)]))
    };
    // A page's picture that can't be read leaves the card without one.
    let picture = match found.image.as_deref().and_then(|href| resolve(&page.url, href)) {
        Some(_) if is_picture => Some(page.body),
        Some(src) => match read(s, &src) {
            Ok(p) => Some(p.body),
            // A background preview that is still waiting is not a failure: the card changes only
            // once its picture has been read too.
            Err(EngineError::Waiting) => return Err(EngineError::Waiting),
            Err(_) => {
                // Only the host: the address and the network's error text may carry a path, a query or credentials.
                log::warn!("link card picture from {} can't be read", site_of(&src));
                None
            }
        },
        None => None,
    };
    let doc = s.doc_mut()?;
    bind(doc, id)?;
    let (title, site) = (found.title.unwrap_or_else(|| url.clone()), found.site.unwrap_or_else(|| site_of(&page.url)));
    let title_text = part(doc, id, "title");
    // The description line sits between the title and the site: added when the page has one,
    // taken out when a refresh finds it no longer does.
    match (&found.description, part(doc, id, "description")) {
        (Some(description), Some(line)) => set_text(doc, line, description),
        (Some(description), None) => {
            let line = add_text(doc, id, description, 12.0, INK, TextAlignH::Left, LINK_W - 2.0 * LINK_PAD)?;
            mark(doc, line, "description")?;
            let n = doc.get_mut(line)?;
            n.name = DESCRIPTION.into();
            if let NodeKind::Text(td) = &mut n.kind {
                // One line, ending in an ellipsis when the page says more.
                td.max_lines = 1;
            }
            if let Some((w, h)) = figcraft_text::auto_size(doc.get(line)?) {
                let n = doc.get_mut(line)?;
                (n.width, n.height) = (w, h);
            }
            let children = &doc.get(id)?.children;
            let below_title = title_text.and_then(|t| children.iter().position(|c| *c == t)).map_or(children.len().saturating_sub(1), |i| i + 1);
            doc.reorder(line, below_title)?;
        }
        (None, Some(line)) => doc.remove(line)?,
        (None, None) => {}
    }
    for (text, value) in [(title_text, &title), (part(doc, id, "site"), &site)] {
        if let Some(text) = text {
            set_text(doc, text, value);
        }
    }
    let image = picture.and_then(|bytes| match crate::cmd::create::add_readable_image(doc, bytes) {
        Ok((hash, _, _)) => Some(hash),
        Err(e) => {
            log::warn!("link card picture isn't a readable image: {e}");
            None
        }
    });
    match (&image, part(doc, id, "picture")) {
        // A refreshed page that no longer has a picture (or one that can't be read) loses it.
        (None, Some(old)) => doc.remove(old)?,
        (None, None) => {}
        (Some(hash), first) => {
            let fill = vec![Paint::image(hash.clone(), ImageScaleMode::Fill)];
            if let Some(old) = first {
                doc.get_mut(old)?.fills = fill;
            } else {
                let pic = add(doc, id, NodeKind::Rectangle, PICTURE, (0.0, 0.0), (LINK_W - 2.0 * LINK_PAD, PICTURE_H), |n| {
                    n.fills = fill;
                    n.corners.radii = [4.0; 4];
                    n.child_layout.sizing_h = Sizing::Fill;
                })?;
                mark(doc, pic, "picture")?;
                doc.reorder(pic, 0)?;
            }
        }
    }
    Ok(json!({"id": id, "title": title, "description": found.description, "site": site, "picture": image.is_some()}))
}

/// A layer's mark: the part it is and the id of the layer it was made on (`title:42`), or `None`.
fn mark_of(doc: &Document, id: NodeId) -> Option<(&str, u64)> {
    let (name, on) = doc.node(id)?.plugin_data.get(PART)?.split_once(':')?;
    Some((name, on.parse().ok()?))
}

/// The card's generated layer for `name` (`title`, `description`, `site` or `picture`): the child
/// marked so on itself. A copy of that layer carries the mark made on the original, so it isn't one.
fn part(doc: &Document, card: NodeId, name: &str) -> Option<NodeId> {
    doc.node(card)?.children.iter().copied().find(|c| mark_of(doc, *c) == Some((name, c.0)))
}

/// Mark layer `id` as the card's generated `name`.
fn mark(doc: &mut Document, id: NodeId, name: &str) -> Result<()> {
    doc.get_mut(id)?.plugin_data.insert(PART.into(), format!("{name}:{}", id.0));
    Ok(())
}

/// Bind a card whose children carry no mark of their own to its generated layers, so a refresh
/// finds them. A copy of a whole card has its layers' marks made on the original's: each part's
/// first copy becomes the copy's own. A card made before the marks has its parts read from the
/// layout it was made with, and only where that tells them from the user's layers: its first two
/// texts are its title and site, and an image-filled rectangle at the top its picture when it is
/// the card's only one.
// shortcut: a layer duplicated inside a copied card before the copy's first refresh may be taken
// for the part; tie the parts to the card in the document format if that shows up.
fn bind(doc: &mut Document, card: NodeId) -> Result<()> {
    let kids = doc.get(card)?.children.clone();
    if kids.iter().any(|c| mark_of(doc, *c).is_some_and(|(_, on)| on == c.0)) {
        return Ok(());
    }
    let mut parts: Vec<(NodeId, &str)> = Vec::new();
    if kids.iter().any(|c| mark_of(doc, *c).is_some()) {
        for name in ["title", "description", "site", "picture"] {
            if let Some(c) = kids.iter().copied().find(|c| mark_of(doc, *c).is_some_and(|(n, _)| n == name)) {
                parts.push((c, name));
            }
        }
    } else {
        let texts = kids.iter().copied().filter(|c| doc.node(*c).is_some_and(|n| n.kind.text().is_some()));
        parts.extend(texts.zip(["title", "site"]));
        let pictures: Vec<NodeId> = kids
            .iter()
            .copied()
            .filter(|c| {
                doc.node(*c).is_some_and(|n| matches!(n.kind, NodeKind::Rectangle) && n.fills.iter().any(|f| matches!(f.kind, PaintKind::Image(_))))
            })
            .collect();
        if let [only] = pictures[..]
            && kids.first() == Some(&only)
        {
            parts.push((only, "picture"));
        }
    }
    for (layer, name) in parts {
        mark(doc, layer, name)?;
    }
    Ok(())
}

/// Text layer `id` saying `value` instead.
fn set_text(doc: &mut figcraft_doc::Document, id: NodeId, value: &str) {
    if let Some(NodeKind::Text(td)) = doc.node_mut(id).map(|n| &mut n.kind) {
        let len = td.char_count();
        td.replace_range(0, len, value);
    }
}
