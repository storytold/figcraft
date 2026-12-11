//! Embed codes against a real server: the server says where its browser build is (`web_url`),
//! the code's page carries the file's view link, and whoever opens it joins read-only and sees
//! the owner's edits as they happen. Without `web_url` there is no embed code, and the app says
//! why.

use figcraft_collab::message::{Access, Admin, AdminReply};
use serde_json::json;

use crate::config::Config;
use crate::team_tests::{ask, ex, share};
use crate::test_util::{TempDir, config, join, live, pump};

const WEB: &str = "https://figcraft.example.com/app/";

/// `s` with its percent escapes undone.
fn unescaped(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match (b[i], s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(byte)) => {
                out.push(byte);
                i += 3;
            }
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8(out).unwrap()
}

#[test]
fn the_embed_code_opens_the_file_read_only_and_live() {
    let dir = TempDir::new("embed");
    let server = crate::start(&Config { open_publish: true, web_url: WEB.into(), ..config(dir.path()) }).unwrap();
    assert_eq!(ask(server.addr(), Admin::Web), AdminReply::Web { web: WEB.into() });
    let (mut a, _) = share(server.addr(), "Homepage");
    let r = ex(&mut a, "collab.embedCode", json!({}));
    let url = r["url"].as_str().unwrap();
    assert!(r["code"].as_str().unwrap().starts_with("<iframe title=\"Homepage\""), "{r}");
    let fragment = url.strip_prefix(&format!("{WEB}embed#")).unwrap_or_else(|| panic!("the server's browser build: {url}"));
    let link = unescaped(fragment.strip_prefix("join=").unwrap());
    let view = a.live().share.as_ref().and_then(|sh| sh.links.as_ref()?.view.clone()).unwrap();
    assert_eq!(link, view.link, "the view link, never the edit link");

    let mut b = join(&link, "Embed");
    pump(&mut [&mut a, &mut b], "the embed in", |s| live(s[1]));
    assert_eq!(b.live().info.as_ref().map(|i| i.access), Some(Access::View));
    let layers = |s: &figcraft_engine::Session| s.doc().map_or(0, |d| d.node_count());
    let before = layers(&b);
    ex(&mut a, "shape.ellipse", json!({"x": 80, "y": 10, "width": 30, "height": 30}));
    pump(&mut [&mut a, &mut b], "Ada's edit in the embed", |s| layers(s[1]) == before + 1);
    assert!(b.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 5, "height": 5})).is_err(), "the embed can't edit");

    let play = ex(&mut a, "collab.embedCode", json!({"target": "prototype"}));
    assert!(play["url"].as_str().unwrap().contains("embed#play&join="), "{play}");
}

#[test]
fn without_a_browser_address_there_is_no_embed_code() {
    let dir = TempDir::new("embed-no-web");
    let server = crate::start(&Config { open_publish: true, ..config(dir.path()) }).unwrap();
    assert_eq!(ask(server.addr(), Admin::Web), AdminReply::Web { web: String::new() });
    let (mut a, _) = share(server.addr(), "Homepage");
    let e = a.execute("collab.embedCode", &json!({})).unwrap_err();
    assert!(e.to_string().contains("web_url"), "{e}");
}
