//! Link cards (#2205): `board.link` makes a card from an address alone, `board.linkPreview` fills
//! in what the page says about itself (read through a scripted network link), and without the
//! network the card stays as it was made.

use std::collections::HashMap;
use std::io::Cursor;
use std::sync::{Arc, Mutex};

use figcraft_collab::message::ClientMsg;
use figcraft_color::PaintKind;
use figcraft_doc::{BoardItem, NodeId, NodeKind};
use serde_json::json;

use crate::board::web_address;
use crate::board_tests::{board, id, node};
use crate::live::{Event, HostOptions, LiveLink, NO_WEB, NetReply, NetRequest, Presence, SessionInfo, WebPage};
use crate::{EngineError, Session};

/// A scripted web: the pages it serves by address, and the addresses asked for. Requests sent in
/// the background are held in `out` until the test answers them.
#[derive(Default)]
struct Web {
    pages: HashMap<String, WebPage>,
    asked: Vec<String>,
    /// An address whose request goes out in the background, as a command run there would send it.
    background: Option<String>,
    /// Every request goes out in the background.
    hold: bool,
    out: Vec<(u64, NetRequest)>,
    answers: Vec<Event>,
}

struct Link(Arc<Mutex<Web>>);

impl LiveLink for Link {
    fn host(&mut self, _: u64, _: HostOptions) -> Result<SessionInfo, String> {
        Err("no".into())
    }
    fn join(&mut self, _: u64, _: &str, _: &str) -> Result<(), String> {
        Err("no".into())
    }
    fn leave(&mut self, _: u64) {}
    fn presence(&mut self, _: u64, _: &Presence) {}
    fn send(&mut self, _: u64, _: ClientMsg) {}
    fn poll(&mut self) -> Vec<(u64, Event)> {
        std::mem::take(&mut self.0.lock().unwrap().answers).into_iter().map(|e| (0, e)).collect()
    }
    fn web(&mut self, url: &str) -> Result<WebPage, String> {
        let mut w = self.0.lock().unwrap();
        w.asked.push(url.to_string());
        w.pages.get(url).cloned().ok_or_else(|| format!("couldn't reach {url}"))
    }
    fn background(&mut self, job: u64, req: NetRequest) -> bool {
        let mut w = self.0.lock().unwrap();
        let held = w.hold || matches!(&req, NetRequest::Web { url } if w.background.as_deref() == Some(url.as_str()));
        if held {
            w.out.push((job, req));
        }
        held
    }
}

/// Answer the background requests out from the scripted pages and let the session take the
/// answers; how many there were.
fn answer(s: &mut Session, web: &Arc<Mutex<Web>>) -> usize {
    let out = std::mem::take(&mut web.lock().unwrap().out);
    for (job, req) in &out {
        let NetRequest::Web { url } = req else { panic!("only pages are read") };
        let reply = Link(web.clone()).web(url);
        web.lock().unwrap().answers.push(Event::Net { job: *job, reply: Box::new(NetReply::Web(reply)) });
    }
    s.live_poll();
    out.len()
}

fn page(url: &str, content_type: &str, body: &[u8]) -> (String, WebPage) {
    (url.to_string(), WebPage { url: url.to_string(), content_type: content_type.into(), body: body.to_vec() })
}

fn png() -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(4, 2, image::Rgba([255, 0, 0, 255]));
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// A board online to the scripted `pages`.
fn online(pages: impl IntoIterator<Item = (String, WebPage)>) -> (Session, Arc<Mutex<Web>>) {
    let web = Arc::new(Mutex::new(Web { pages: pages.into_iter().collect(), ..Web::default() }));
    let mut s = board();
    s.live.install(Box::new(Link(web.clone())));
    (s, web)
}

fn card(s: &mut Session, url: &str) -> NodeId {
    id(&s.execute("board.link", &json!({"url": url, "x": 10, "y": 20})).unwrap(), "id")
}

/// The card's texts, top to bottom, and whether it shows a picture first.
fn shown(s: &Session, card: NodeId) -> (Vec<String>, bool) {
    let n = node(s, card);
    let texts = n.children.iter().filter_map(|c| node(s, *c).kind.text().map(|t| t.characters.clone())).collect();
    let picture = n.children.first().is_some_and(|c| node(s, *c).fills.iter().any(|f| matches!(f.kind, PaintKind::Image(_))));
    (texts, picture)
}

#[test]
fn only_one_web_address_makes_a_card() {
    assert_eq!(web_address("  https://example.com/a?b=1 \n"), Some("https://example.com/a?b=1"));
    assert_eq!(web_address("HTTP://example.com"), Some("HTTP://example.com"));
    for not in ["example.com", "ftp://example.com/", "https://", "see https://example.com", "https://a.com\nhttps://b.com", "javascript:alert(1)"] {
        assert_eq!(web_address(not), None, "{not}");
    }
    let mut s = board();
    assert!(s.execute("board.link", &json!({"url": "javascript:alert(1)"})).is_err());
    let mut design = Session::new();
    assert!(design.execute("board.link", &json!({"url": "https://example.com"})).is_err(), "link cards are for boards");
}

#[test]
fn a_card_names_its_page_by_address_and_site_until_a_preview_is_read() {
    let mut s = board();
    let c = card(&mut s, "https://www.Example.com:8443/post/1");
    let n = node(&s, c);
    assert!(matches!(&n.board, Some(BoardItem::Link { url, .. }) if url == "https://www.Example.com:8443/post/1"));
    assert_eq!(s.selection(), vec![c]);
    assert_eq!(shown(&s, c), (vec!["https://www.Example.com:8443/post/1".into(), "example.com".into()], false));

    // Offline (no network link here): the preview says why and the card is as it was.
    let before = n.clone();
    let e = s.execute("board.linkPreview", &json!({"id": c})).unwrap_err();
    assert!(e.to_string().contains(NO_WEB), "{e}");
    assert_eq!(node(&s, c), before);
}

#[test]
fn a_preview_shows_the_pages_title_site_and_picture() {
    let html = br#"<!doctype html><html><head>
        <title>Fallback</title>
        <meta property="og:title" content="Caf&eacute; &amp; Bar &#8212; &quot;Menu&quot;">
        <META name='og:site_name' content='The   Site'>
        <meta content="../img/cover.png" property="og:image" />
        </head><body><meta property="og:title" content="not in the head"></body></html>"#;
    let (mut s, web) = online([
        page("https://example.com/post/1", "text/html; charset=utf-8", html),
        page("https://example.com/img/cover.png", "image/png", &png()),
    ]);
    let c = card(&mut s, "https://example.com/post/1");
    let r = s.execute("board.linkPreview", &json!({"id": c})).unwrap();
    assert_eq!(
        web.lock().unwrap().asked,
        ["https://example.com/post/1", "https://example.com/img/cover.png"],
        "the picture's address is resolved against the page"
    );
    assert_eq!(r["picture"], true);
    // An unknown named reference stays as written; the others are unescaped and spaces collapsed.
    assert_eq!(shown(&s, c), (vec!["Caf&eacute; & Bar \u{2014} \"Menu\"".into(), "The Site".into()], true));

    // Read again, it keeps one picture.
    s.execute("board.linkPreview", &json!({"id": c})).unwrap();
    let pictures = node(&s, c).children.iter().filter(|k| matches!(node(&s, **k).kind, NodeKind::Rectangle)).count();
    assert_eq!(pictures, 1);
}

#[test]
fn a_page_without_sharing_tags_gives_its_title_and_a_picture_link_gives_the_picture() {
    let (mut s, _) = online([
        page("https://example.com/", "text/html", b"<html><head><TITLE>\n  Plain   page </title></head></html>"),
        page("https://example.com/cat.png", "image/png", &png()),
        page("https://example.com/broken", "text/html", br#"<meta property="og:image" content="https://example.com/missing.png">"#),
    ]);
    let plain = card(&mut s, "https://example.com/");
    s.execute("board.linkPreview", &json!({"id": plain})).unwrap();
    assert_eq!(shown(&s, plain), (vec!["Plain page".into(), "example.com".into()], false));

    let picture = card(&mut s, "https://example.com/cat.png");
    s.execute("board.linkPreview", &json!({"id": picture})).unwrap();
    assert!(shown(&s, picture).1, "a link to a picture shows it");

    // A picture that can't be read leaves the card without one; the address stays its title.
    let broken = card(&mut s, "https://example.com/broken");
    let r = s.execute("board.linkPreview", &json!({"id": broken})).unwrap();
    assert_eq!(r["picture"], false);
    assert_eq!(shown(&s, broken), (vec!["https://example.com/broken".into(), "example.com".into()], false));
}

#[test]
fn a_page_that_cant_be_reached_leaves_the_card_and_open_link_asks_the_window() {
    let (mut s, _) = online([]);
    let c = card(&mut s, "https://example.com/gone");
    let before = node(&s, c);
    assert!(matches!(s.execute("board.linkPreview", &json!({"id": c})), Err(EngineError::Other(why)) if why.contains("couldn't reach")));
    assert_eq!(node(&s, c), before);

    s.ui_requests.clear();
    s.execute("board.openLink", &json!({"id": c})).unwrap();
    assert!(s.ui_requests.iter().any(|q| q.kind == "open.url" && q.data["url"] == "https://example.com/gone"));
    let sticky = id(&s.execute("board.sticky", &json!({"x": 0, "y": 0})).unwrap(), "id");
    assert!(s.execute("board.openLink", &json!({"id": sticky})).is_err());
}

#[test]
fn a_preview_shows_the_pages_description_as_one_line_under_the_title() {
    // Measured and drawn with a system font when there is one (no craft-fonts here).
    figcraft_text::scan_system_fonts();
    let long = "A description that goes on and on about the page, far longer than one line of a link card can show. ".repeat(3);
    let html = format!(
        r#"<head><meta name="description" content="The plain one"><meta property="og:title" content="Post">
        <meta property="og:description" content="{long}"></head>"#
    );
    let (mut s, web) = online([
        page("https://example.com/shared", "text/html", html.as_bytes()),
        page(
            "https://example.com/plain",
            "text/html",
            // A sharing description that is blank once unescaped gives way to the meta one.
            br#"<head><title>Plain</title><meta property="og:description" content="&#32;&nbsp;"><meta name="Description" content="Only  the &amp; meta one"></head>"#,
        ),
    ]);
    let c = card(&mut s, "https://example.com/shared");
    let r = s.execute("board.linkPreview", &json!({"id": c})).unwrap();
    let (texts, _) = shown(&s, c);
    assert_eq!(texts.len(), 3, "title, description, site");
    assert_eq!((texts[0].as_str(), texts[2].as_str()), ("Post", "example.com"));
    assert!(texts[1].starts_with("A description that goes on"), "the sharing description comes before the meta one: {}", texts[1]);
    assert_eq!(r["description"], texts[1]);

    // Drawn as one clipped line between the title and the site: no taller than the site's line,
    // though its text wraps, and what it paints (the card drawn with it and without it) stays there.
    let kids = node(&s, c).children.clone();
    let NodeKind::Text(td) = &node(&s, kids[1]).kind else { panic!("a text") };
    assert!(td.truncates(), "it ends in an ellipsis when the page says more");
    let d = s.doc().unwrap();
    let [title, line, site] = [0, 1, 2].map(|i| d.world_bounds(kids[i]).unwrap());
    assert!(line.height() <= site.height() + 0.5, "{} > {}", line.height(), site.height());
    assert!(title.y1 <= line.y0 && line.y1 <= site.y0, "between the title and the site");
    // Where the glyphs lay out (CI has no fonts), what the line paints (the card drawn with it and
    // without it) is one line's ink between the title and the site, inside the line's width.
    if figcraft_text::layout_node(d.node(kids[1]).unwrap()).is_some_and(|(l, _)| !l.glyphs.is_empty()) {
        let area = d.world_bounds(c).unwrap();
        let mut hidden = d.clone();
        hidden.get_mut(kids[1]).unwrap().opacity = 0.0;
        let [with, without] = [d, &hidden].map(|d| figcraft_render::render_area(d, &[c], area, 2.0).unwrap());
        let painted: Vec<(f64, f64)> = (0..with.height())
            .flat_map(|y| (0..with.width()).map(move |x| (x, y)))
            .filter(|(x, y)| with.pixel(*x, *y) != without.pixel(*x, *y))
            .map(|(x, y)| (area.x0 + f64::from(x) / 2.0, area.y0 + f64::from(y) / 2.0))
            .collect();
        assert!(!painted.is_empty(), "it is drawn");
        let (top, bottom) = painted.iter().fold((f64::MAX, f64::MIN), |(t, b), (_, y)| (t.min(*y), b.max(*y)));
        assert!(title.y1 - 1.0 <= top && bottom <= site.y0 + 1.0, "between the title and the site: {top}..{bottom}");
        assert!(bottom - top <= line.height() + 2.0, "one line: {top}..{bottom}");
        assert!(painted.iter().all(|(x, _)| (line.x0 - 0.5..=line.x1 + 0.5).contains(x)), "clipped to its width");
    }

    let plain = card(&mut s, "https://example.com/plain");
    s.execute("board.linkPreview", &json!({"id": plain})).unwrap();
    assert_eq!(shown(&s, plain).0, ["Plain", "Only the & meta one", "example.com"]);

    // A `>` inside a quoted value doesn't end the tag, whichever attribute comes first, and a tag
    // commented out is not read.
    for (n, tag) in [
        r#"<meta property="og:description" content="From draft > review > publish">"#,
        r#"<meta content='From draft > review > publish' property=og:description>"#,
        r#"<!-- <meta property="og:description" content="Old draft"> --><meta name="description" content="From draft > review > publish">"#,
    ]
    .into_iter()
    .enumerate()
    {
        let url = format!("https://example.com/flow/{n}");
        web.lock().unwrap().pages.extend([page(&url, "text/html", format!("<head><title>Flow</title>{tag}</head>").as_bytes())]);
        let flow = card(&mut s, &url);
        let r = s.execute("board.linkPreview", &json!({"id": flow})).unwrap();
        assert_eq!(r["description"], "From draft > review > publish", "{tag}");
        assert_eq!(shown(&s, flow).0, ["Flow", "From draft > review > publish", "example.com"], "{tag}");
    }
}

#[test]
fn a_refreshed_preview_shows_what_the_page_says_now() {
    let url = "https://example.com/news";
    let (mut s, web) = online([page(url, "text/html", br#"<head><title>Old</title><meta name="description" content="Before"></head>"#)]);
    let c = card(&mut s, url);
    // A card saved before it kept its layers still refreshes its title and site.
    forget_parts(&mut s, c);
    s.execute("board.linkPreview", &json!({"id": c})).unwrap();
    assert_eq!(shown(&s, c).0, ["Old", "Before", "example.com"]);

    // The page changes: a refresh updates the same card in place, one description line still.
    web.lock().unwrap().pages.extend([page(url, "text/html", br#"<head><title>New</title><meta property="og:description" content="After"></head>"#)]);
    let layers = node(&s, c).children.len();
    s.execute("board.linkPreview", &json!({"id": c})).unwrap();
    assert_eq!(shown(&s, c).0, ["New", "After", "example.com"]);
    assert_eq!(node(&s, c).children.len(), layers);

    // A page that no longer describes itself loses the line; undo brings it back.
    web.lock().unwrap().pages.extend([page(url, "text/html", b"<head><title>Bare</title></head>")]);
    s.execute("board.linkPreview", &json!({"id": c})).unwrap();
    assert_eq!(shown(&s, c).0, ["Bare", "example.com"]);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(shown(&s, c).0, ["New", "After", "example.com"]);
    assert_eq!(web.lock().unwrap().asked.len(), 3, "each refresh reads the page again");
}

#[test]
fn a_refreshed_page_without_a_picture_loses_the_cards_picture() {
    let url = "https://example.com/gallery";
    let (mut s, web) = online([
        page(url, "text/html", br#"<head><title>Gallery</title><meta property="og:image" content="/cover.png"></head>"#),
        page("https://example.com/cover.png", "image/png", &png()),
    ]);
    let c = card(&mut s, url);
    s.execute("board.linkPreview", &json!({"id": c})).unwrap();
    assert!(shown(&s, c).1);
    // The user renames the picture, adds a note under the site and puts a picture of their own,
    // named Picture too, in front: a refresh is about the card's own layers only.
    let generated = node(&s, c).children[0];
    let note = id(&s.execute("node.create", &json!({"type": "text", "text": "My note", "parent": c})).unwrap(), "id");
    let mine = id(&s.execute("node.create", &json!({"type": "rectangle", "parent": c})).unwrap(), "id");
    s.execute("node.reorder", &json!({"id": mine, "index": 0})).unwrap();
    let doc = s.doc_mut().unwrap();
    doc.get_mut(generated).unwrap().name = "Cover".into();
    let fills = doc.get(generated).unwrap().fills.clone();
    let m = doc.get_mut(mine).unwrap();
    (m.name, m.fills) = ("Picture".into(), fills);

    web.lock().unwrap().pages.extend([page(url, "text/html", b"<head><title>Gallery, emptied</title></head>")]);
    let r = s.execute("board.linkPreview", &json!({"id": c})).unwrap();
    assert_eq!(r["picture"], false);
    assert_eq!(shown(&s, c).0, ["Gallery, emptied", "example.com", "My note"]);
    let rects: Vec<NodeId> = node(&s, c).children.iter().copied().filter(|k| matches!(node(&s, *k).kind, NodeKind::Rectangle)).collect();
    assert_eq!(rects, [mine], "the user's picture stays and the card's own is gone");
    assert_eq!(node(&s, note).kind.text().unwrap().characters, "My note");
}

/// The card's rectangles, in order.
fn rects(s: &Session, card: NodeId) -> Vec<NodeId> {
    node(s, card).children.iter().copied().filter(|k| matches!(node(s, *k).kind, NodeKind::Rectangle)).collect()
}

/// Card `c` as one saved before cards kept their layers: its address alone.
fn forget_parts(s: &mut Session, c: NodeId) {
    let n = s.doc_mut().unwrap().get_mut(c).unwrap();
    let Some(BoardItem::Link { url, .. }) = n.board.clone() else { panic!("a link card") };
    n.board = Some(BoardItem::Link { url, title: None, description: None, site: None, picture: None });
}

#[test]
fn a_card_saved_before_it_kept_its_layers_leaves_the_users_alone_on_refresh() {
    let (old, bare, plain) = ("https://example.com/old", "https://example.com/bare", "https://example.com/plain");
    let with_picture = |title: &str| format!(r#"<head><title>{title}</title><meta property="og:image" content="/cover.png"></head>"#);
    let (mut s, web) = online([
        page(old, "text/html", with_picture("Old").as_bytes()),
        page(plain, "text/html", with_picture("Plain").as_bytes()),
        page(bare, "text/html", b"<head><title>Bare</title></head>"),
        page("https://example.com/cover.png", "image/png", &png()),
    ]);
    let [c, b, p] = [old, bare, plain].map(|u| card(&mut s, u));
    for k in [c, b, p] {
        s.execute("board.linkPreview", &json!({"id": k})).unwrap();
    }
    let generated = node(&s, c).children[0];
    // Card `c`: a note put between its title and site, its picture renamed and a picture of the
    // user's own, named Picture, put in front. Card `b` never had a picture: the user's is its
    // only one, at the top. Card `p` is as it was made.
    let note = id(&s.execute("node.create", &json!({"type": "text", "text": "My note", "parent": c})).unwrap(), "id");
    s.execute("node.reorder", &json!({"id": note, "index": 2})).unwrap();
    let mine = [c, b].map(|k| id(&s.execute("node.create", &json!({"type": "rectangle", "parent": k})).unwrap(), "id"));
    let fills = node(&s, generated).fills.clone();
    let doc = s.doc_mut().unwrap();
    doc.get_mut(generated).unwrap().name = "Cover".into();
    for m in mine {
        doc.reorder(m, 0).unwrap();
        let m = doc.get_mut(m).unwrap();
        (m.name, m.fills) = ("Picture".into(), fills.clone());
    }
    for k in [c, b, p] {
        forget_parts(&mut s, k);
    }

    let now =
        |u: &str| page(u, "text/html", format!(r#"<head><title>{u} now</title><meta property="og:site_name" content="The Site"></head>"#).as_bytes());
    web.lock().unwrap().pages.extend([old, bare, plain].map(now));
    for k in [c, b, p] {
        assert_eq!(s.execute("board.linkPreview", &json!({"id": k})).unwrap()["picture"], false);
    }
    assert_eq!(shown(&s, c).0, [format!("{old} now"), "My note".into(), "The Site".into()], "the title and site change, the note stays");
    assert_eq!(rects(&s, c), [mine[0], generated], "which picture is the card's can't be told: both stay");
    assert_eq!(rects(&s, b), [mine[1]], "a picture the card didn't make stays");
    assert_eq!(shown(&s, p), (vec![format!("{plain} now"), "The Site".into()], false), "an untouched card's own picture goes");
}

#[test]
fn copies_of_a_cards_layers_are_the_users_and_a_copied_card_refreshes_its_own() {
    let url = "https://example.com/copied";
    let (mut s, web) = online([
        page(url, "text/html", br#"<head><title>One</title><meta property="og:image" content="/cover.png"></head>"#),
        page("https://example.com/cover.png", "image/png", &png()),
    ]);
    let c = card(&mut s, url);
    s.execute("board.linkPreview", &json!({"id": c})).unwrap();
    // A copy of the picture put in front of the original, then the card duplicated and pasted.
    let generated = node(&s, c).children[0];
    let duplicate = |s: &mut Session, of: NodeId| NodeId(s.execute("edit.duplicate", &json!({"ids": [of]})).unwrap()["ids"][0].as_u64().unwrap());
    let copy = duplicate(&mut s, generated);
    s.execute("node.reorder", &json!({"id": copy, "index": 0})).unwrap();
    assert_eq!(rects(&s, c), [copy, generated]);
    let whole = duplicate(&mut s, c);
    s.execute("select.set", &json!({"ids": [c]})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    s.execute("edit.paste", &json!({})).unwrap();
    let pasted = s.selection()[0];
    assert!(pasted != c && pasted != whole);

    // The page drops its picture: each card keeps the user's copy (first in each, as in the
    // original) and loses its own picture; the others are left as they were.
    web.lock().unwrap().pages.extend([page(url, "text/html", b"<head><title>Two</title></head>")]);
    let cards = [c, whole, pasted];
    let users = cards.map(|k| node(&s, k).children[0]);
    let before: Vec<_> = cards.iter().map(|k| rects(&s, *k)).collect();
    for (i, k) in cards.into_iter().enumerate() {
        s.execute("board.linkPreview", &json!({"id": k})).unwrap();
        assert_eq!(shown(&s, k).0, ["Two", "example.com"]);
        assert_eq!(rects(&s, k), [users[i]], "the user's copy stays and the card's own picture is gone");
        for j in i + 1..cards.len() {
            assert_eq!(rects(&s, cards[j]), before[j], "only the card refreshed changes");
        }
    }
    assert_eq!(users[0], copy);
}

#[test]
fn a_background_refresh_changes_the_card_once_its_picture_is_read() {
    let url = "https://example.com/story";
    let story =
        |title: &str| page(url, "text/html", format!(r#"<head><title>{title}</title><meta property="og:image" content="/p.png"></head>"#).as_bytes());
    let (mut s, web) = online([story("First"), page("https://example.com/p.png", "image/png", &png())]);
    let c = card(&mut s, url);
    s.execute("board.linkPreview", &json!({"id": c})).unwrap();
    assert_eq!(shown(&s, c), (vec!["First".into(), "example.com".into()], true));

    // Refreshed the way the bar does: the page, then its picture, each read in the background.
    web.lock().unwrap().pages.extend([story("Second")]);
    web.lock().unwrap().hold = true;
    let (before, undo) = (node(&s, c), s.ds().unwrap().history.undo.len());
    assert_eq!(s.start_background("board.linkPreview", json!({"id": c})).unwrap(), None);
    assert_eq!(answer(&mut s, &web), 1, "the page");
    assert_eq!(node(&s, c), before, "nothing changes while the picture downloads");
    assert_eq!(s.ds().unwrap().history.undo.len(), undo);
    assert_eq!(answer(&mut s, &web), 1, "the picture");
    assert!(matches!(s.take_background_done(), Some((_, Ok(_)))));
    assert_eq!(shown(&s, c), (vec!["Second".into(), "example.com".into()], true));
    assert_eq!(s.ds().unwrap().history.undo.len(), undo + 1, "one undo step");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(node(&s, c), before);
}

#[test]
fn refreshing_two_cards_at_once_updates_both() {
    let (a, b) = ("https://example.com/a", "https://example.com/b");
    let (mut s, web) = online([page(a, "text/html", b"<title>A old</title>"), page(b, "text/html", b"<title>B old</title>")]);
    let (ca, cb) = (card(&mut s, a), card(&mut s, b));
    web.lock().unwrap().pages.extend([page(a, "text/html", b"<title>A new</title>"), page(b, "text/html", b"<title>B new</title>")]);
    web.lock().unwrap().hold = true;

    // Both refreshes go out before either page answers; neither drops the other.
    for c in [ca, cb] {
        assert_eq!(s.start_background_each("board.linkPreview", json!({"id": c})).unwrap(), None);
    }
    assert!(s.waiting_for("board.linkPreview"));
    assert_eq!(answer(&mut s, &web), 2, "one page read for each card");
    let mut done = 0;
    while let Some((cmd, r)) = s.take_background_done() {
        assert_eq!(cmd, "board.linkPreview");
        r.unwrap();
        done += 1;
    }
    assert_eq!(done, 2);
    assert_eq!(shown(&s, ca).0, ["A new", "example.com"]);
    assert_eq!(shown(&s, cb).0, ["B new", "example.com"]);
    assert!(!s.waiting_for("board.linkPreview"));

    // The same card refreshed again while waiting replaces its own read, not the other card's.
    s.start_background_each("board.linkPreview", json!({"id": ca})).unwrap();
    s.start_background_each("board.linkPreview", json!({"id": cb})).unwrap();
    s.start_background_each("board.linkPreview", json!({"id": ca})).unwrap();
    assert_eq!(answer(&mut s, &web), 3, "three reads went out");
    let finished = std::iter::from_fn(|| s.take_background_done()).count();
    assert_eq!(finished, 2, "the first read of card A is dropped, card B's is kept");
}

/// Keeps what is logged, so a test can check what the engine lets out.
struct Captured(Mutex<Vec<(std::thread::ThreadId, String)>>);

static LOG: Captured = Captured(Mutex::new(Vec::new()));

/// Installs the capturing logger. The logger is process-wide, so these tests must be the only
/// code in the test process that installs one.
fn capture() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        log::set_logger(&LOG).expect("another logger is already installed; the log tests need to be the only installer");
        log::set_max_level(log::LevelFilter::Debug);
    });
}

/// What this test's own thread logged: tests on other threads log into the same logger.
fn logged_here() -> Vec<String> {
    let me = std::thread::current().id();
    LOG.0.lock().unwrap().iter().filter(|(t, _)| *t == me).map(|(_, m)| m.clone()).collect()
}

impl log::Log for Captured {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }
    fn log(&self, record: &log::Record<'_>) {
        self.0.lock().unwrap().push((std::thread::current().id(), record.args().to_string()));
    }
    fn flush(&self) {}
}

#[test]
fn diagnostics_keep_addresses_and_tokens_out_of_the_log() {
    capture();

    // A picture that can't be read is logged by its host alone, whatever the error says.
    let (mut s, _) = online([page(
        "https://example.com/post",
        "text/html",
        br#"<meta property="og:image" content="https://user:pw@img.example.org:8443/private/cat.png?sig=SECRETQ">"#,
    )]);
    let c = card(&mut s, "https://example.com/post");
    s.execute("board.linkPreview", &json!({"id": c})).unwrap();

    // A background library request that fails with no library cached.
    let link = "figcraft://join?host=h:1&file=f&token=SECRETTOKEN";
    s.library_answer(link, Err(format!("couldn't reach {link}")));

    let messages = logged_here();
    let picture: Vec<_> = messages.iter().filter(|m| m.contains("link card picture")).collect();
    let library: Vec<_> = messages.iter().filter(|m| m.contains("team library")).collect();
    assert!(picture.len() == 1 && picture[0].contains("img.example.org"), "{messages:?}");
    assert_eq!(library.len(), 1, "{messages:?}");
    for m in picture.iter().chain(library.iter()) {
        for secret in ["private", "cat.png", "SECRET", "pw@", "8443", "token", "figcraft://"] {
            assert!(!m.contains(secret), "{secret} leaked: {m}");
        }
    }
}

#[test]
fn a_picture_still_waiting_in_the_background_is_not_logged_as_a_failure() {
    capture();
    let (mut s, web) = online([
        page("https://example.com/post", "text/html", br#"<meta property="og:image" content="https://img.example.org/cat.png">"#),
        page("https://img.example.org/cat.png", "image/png", &png()),
    ]);
    web.lock().unwrap().background = Some("https://img.example.org/cat.png".into());
    let c = card(&mut s, "https://example.com/post");
    // The picture's request goes out in the background: the command is waiting for it, nothing has failed.
    s.start_background("board.linkPreview", json!({"id": c})).unwrap();
    assert!(s.waiting_for("board.linkPreview"));
    assert!(logged_here().iter().all(|m| !m.contains("link card picture")), "{:?}", logged_here());
    assert!(!shown(&s, c).1, "no picture yet");
}
