//! Link cards (#2205): a web address on a board as a card ([`BoardItem::Link`]) showing the page's
//! title and site, and its picture once a preview is read. `board.link` makes the card from the
//! address alone, so it works offline; `board.linkPreview` reads the page through the session's
//! network link ([`NetRequest::Web`]) and fills the card in. Without the network (the browser
//! build, headless sessions) the preview fails with a reason and the card stays as it was made.

use figcraft_color::{Color, ImageScaleMode, Paint};
use figcraft_doc::{AutoLayout, BoardItem, LayoutMode, NodeId, NodeKind, Sizing, TextAlignH};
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
/// The longest address a card takes, and how much of a page's title and site it shows.
const MAX_URL: usize = 2048;
const MAX_TITLE: usize = 300;
const MAX_SITE: usize = 100;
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
    add_text(doc, card, &site_of(&url), 12.0, AUTHOR_INK, TextAlignH::Left, inner)?;
    s.set_selection(vec![card]);
    Ok(json!({"id": card, "url": url}))
}

/// What a page says about itself: its title, site name and picture.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Meta {
    pub title: Option<String>,
    pub site: Option<String>,
    pub image: Option<String>,
}

/// The title, site name and picture a page's head names: its sharing tags first, then its
/// `<title>`. Values are unescaped, their spaces collapsed.
pub(crate) fn meta(html: &str) -> Meta {
    let lower = html.to_ascii_lowercase();
    let end = lower.find("</head").unwrap_or(lower.len());
    let (html, lower) = (&html[..end], &lower[..end]);
    let mut tags: Vec<(String, String)> = Vec::new();
    let mut at = 0;
    while let Some(i) = lower[at..].find("<meta") {
        let start = at + i + 5;
        let Some(close) = lower[start..].find('>') else { break };
        let attrs = attributes(&html[start..start + close]);
        let get = |k: &str| attrs.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
        if let (Some(key), Some(content)) = (get("property").or_else(|| get("name")), get("content")) {
            tags.push((key.to_ascii_lowercase(), content));
        }
        at = start + close;
    }
    let first = |keys: &[&str]| keys.iter().find_map(|k| tags.iter().find(|(n, v)| n == k && !v.trim().is_empty()).map(|(_, v)| clean(v)));
    let title_tag = lower.find("<title").and_then(|i| {
        let open = i + lower[i..].find('>')? + 1;
        let close = open + lower[open..].find("</title")?;
        Some(clean(&html[open..close])).filter(|t| !t.is_empty())
    });
    Meta {
        title: first(&["og:title", "twitter:title"]).or(title_tag).map(|t| t.chars().take(MAX_TITLE).collect()),
        site: first(&["og:site_name", "application-name"]).map(|t| t.chars().take(MAX_SITE).collect()),
        image: first(&["og:image", "og:image:url", "og:image:secure_url", "twitter:image", "twitter:image:src"]),
    }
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
            // A background preview that is still waiting is not a failure.
            Err(EngineError::Waiting) => None,
            Err(_) => {
                // Only the host: the address and the network's error text may carry a path, a query or credentials.
                log::warn!("link card picture from {} can't be read", site_of(&src));
                None
            }
        },
        None => None,
    };
    let doc = s.doc_mut()?;
    let texts: Vec<NodeId> = doc.get(id)?.children.iter().copied().filter(|c| doc.node(*c).is_some_and(|n| n.kind.text().is_some())).collect();
    let (title, site) = (found.title.unwrap_or_else(|| url.clone()), found.site.unwrap_or_else(|| site_of(&page.url)));
    for (text, value) in texts.iter().zip([&title, &site]) {
        if let Some(NodeKind::Text(td)) = doc.node_mut(*text).map(|n| &mut n.kind) {
            let len = td.char_count();
            td.replace_range(0, len, value);
        }
    }
    let image = picture.and_then(|bytes| match crate::cmd::create::add_readable_image(doc, bytes) {
        Ok((hash, _, _)) => Some(hash),
        Err(e) => {
            log::warn!("link card picture isn't a readable image: {e}");
            None
        }
    });
    if let Some(hash) = &image {
        let first = doc.get(id)?.children.first().copied().filter(|c| doc.node(*c).is_some_and(|n| matches!(n.kind, NodeKind::Rectangle)));
        let fill = vec![Paint::image(hash.clone(), ImageScaleMode::Fill)];
        match first {
            Some(old) => doc.get_mut(old)?.fills = fill,
            None => {
                let pic = add(doc, id, NodeKind::Rectangle, "Picture", (0.0, 0.0), (LINK_W - 2.0 * LINK_PAD, PICTURE_H), |n| {
                    n.fills = fill;
                    n.corners.radii = [4.0; 4];
                    n.child_layout.sizing_h = Sizing::Fill;
                })?;
                doc.reorder(pic, 0)?;
            }
        }
    }
    Ok(json!({"id": id, "title": title, "site": site, "picture": image.is_some()}))
}
