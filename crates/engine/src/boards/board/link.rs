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
/// A card's generated layers: its title, description, site and picture.
type Parts = [Option<NodeId>; 4];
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
        n.board = Some(BoardItem::Link { url: url.clone(), title: None, description: None, site: None, picture: None });
    })?;
    let title = add_text(doc, card, &url, 14.0, INK, TextAlignH::Left, inner)?;
    if let Some(NodeKind::Text(td)) = doc.node_mut(title).map(|n| &mut n.kind) {
        td.style.font_style = "Bold".into();
    }
    let site = add_text(doc, card, &site_of(&url), 12.0, AUTHOR_INK, TextAlignH::Left, inner)?;
    if let Some(BoardItem::Link { title: t, site: st, .. }) = &mut doc.get_mut(card)?.board {
        (*t, *st) = (Some(title), Some(site));
    }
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
        // A tag commented out says nothing: the search goes on after the comment.
        if let Some(c) = lower[at..at + i].find("<!--") {
            let open = at + c + 4;
            at = lower[open..].find("-->").map_or(lower.len(), |e| open + e + 3);
            continue;
        }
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
        Some(BoardItem::Link { url, .. }) => Ok((id, url)),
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
    let [title_text, old_line, site_text, old_picture] = parts(doc, id)?;
    let (title, site) = (found.title.unwrap_or_else(|| url.clone()), found.site.unwrap_or_else(|| site_of(&page.url)));
    // The description line sits between the title and the site: added when the page has one,
    // taken out when a refresh finds it no longer does.
    let line = match (&found.description, old_line) {
        (Some(description), Some(line)) => {
            set_text(doc, line, description);
            Some(line)
        }
        (Some(description), None) => {
            let line = add_text(doc, id, description, 12.0, INK, TextAlignH::Left, LINK_W - 2.0 * LINK_PAD)?;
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
            Some(line)
        }
        (None, Some(line)) => {
            doc.remove(line)?;
            None
        }
        (None, None) => None,
    };
    for (text, value) in [(title_text, &title), (site_text, &site)] {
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
    let picture = match (&image, old_picture) {
        // A refreshed page that no longer has a picture (or one that can't be read) loses it.
        (None, Some(old)) => {
            doc.remove(old)?;
            None
        }
        (None, None) => None,
        (Some(hash), old) => {
            let fill = vec![Paint::image(hash.clone(), ImageScaleMode::Fill)];
            if let Some(old) = old {
                doc.get_mut(old)?.fills = fill;
                Some(old)
            } else {
                let pic = add(doc, id, NodeKind::Rectangle, PICTURE, (0.0, 0.0), (LINK_W - 2.0 * LINK_PAD, PICTURE_H), |n| {
                    n.fills = fill;
                    n.corners.radii = [4.0; 4];
                    n.child_layout.sizing_h = Sizing::Fill;
                })?;
                doc.reorder(pic, 0)?;
                Some(pic)
            }
        }
    };
    doc.get_mut(id)?.board = Some(BoardItem::Link { url, title: title_text, description: line, site: site_text, picture });
    Ok(json!({"id": id, "title": title, "description": found.description, "site": site, "picture": image.is_some()}))
}

/// The card's generated layers (title, description, site, picture) that are still inside it. A
/// card made before it kept them has them found by how the card made them (see [`made_look`]).
fn parts(doc: &Document, card: NodeId) -> Result<Parts> {
    let n = doc.get(card)?;
    let Some(BoardItem::Link { title, description, site, picture, .. }) = n.board else { return Ok([None; 4]) };
    let ours = |p: Option<NodeId>| p.filter(|p| n.children.contains(p));
    if title.is_some() || site.is_some() {
        return Ok([title, description, site, picture].map(ours));
    }
    Ok([0, 1, 2, 3].map(|part| {
        let mut made = n.children.iter().copied().filter(|c| doc.node(*c).is_some_and(|k| made_look(k, part)));
        // Two alike (one a copy) can't be told apart: both are left alone.
        made.next().filter(|_| made.next().is_none())
    }))
}

/// Whether `n` still looks the way an older card made its `part` (0 title, 2 site, 3 picture; the
/// description line came with kept layers): a text's size, weight and colour, the picture's name,
/// corners and image. A layer the user made or restyled doesn't, and is left alone.
fn made_look(n: &figcraft_doc::Node, part: usize) -> bool {
    let text = |size: f64, ink: Color, bold: bool| {
        n.kind.text().is_some_and(|t| t.style.font_size == size && (t.style.font_style == "Bold") == bold) && n.fills == [Paint::solid(ink)]
    };
    match part {
        0 => text(14.0, INK, true),
        2 => text(12.0, AUTHOR_INK, false),
        3 => {
            matches!(n.kind, NodeKind::Rectangle)
                && n.name == PICTURE
                && n.corners.radii == [4.0; 4]
                && n.fills.iter().any(|f| matches!(f.kind, PaintKind::Image(_)))
        }
        _ => false,
    }
}

/// Text layer `id` saying `value` instead.
fn set_text(doc: &mut figcraft_doc::Document, id: NodeId, value: &str) {
    if let Some(NodeKind::Text(td)) = doc.node_mut(id).map(|n| &mut n.kind) {
        let len = td.char_count();
        td.replace_range(0, len, value);
    }
}
