//! Embed codes: the page each target opens on keeps the view link in the fragment, and the
//! `<iframe>` can't be broken out of by a file's name or a server's answer. End to end against a
//! server: `apps/figcraft-server/src/embed_tests.rs`.

use figcraft_doc::NodeId;
use serde_json::json;

use super::{Target, embed_url, iframe};

const VIEW: &str = "figcraft://join?server=wss://team.example/&file=f1&token=t0k";

#[test]
fn the_view_link_rides_in_the_fragment_of_the_embed_page() {
    for web in ["https://team.example/app/", "https://team.example/app"] {
        let url = embed_url(web, VIEW, Target::File);
        let (page, fragment) = url.split_once('#').unwrap();
        assert_eq!(page, "https://team.example/app/embed", "{web}");
        let link = fragment.strip_prefix("join=").unwrap();
        assert!(!link.contains(['&', '?', '#', ':', '/']), "escaped whole: {link}");
    }
}

#[test]
fn a_frame_and_a_prototype_say_where_they_start() {
    let frame = embed_url("https://t.example/", VIEW, Target::Frame(NodeId(12)));
    assert!(frame.ends_with("%26node%3D12"), "the frame is the link's layer: {frame}");
    let play = embed_url("https://t.example/", VIEW, Target::Prototype(Some(NodeId(7))));
    assert!(play.contains("#play=7&join="), "{play}");
    let from_start = embed_url("https://t.example/", VIEW, Target::Prototype(None));
    assert!(from_start.contains("#play&join="), "{from_start}");
}

#[test]
fn nothing_breaks_out_of_the_iframe() {
    let code = iframe("https://t.example/embed#join=a\"b", "Q3 \"plan\" <script>alert(1)</script> & more");
    assert!(code.starts_with("<iframe ") && code.ends_with("></iframe>"));
    assert!(!code.contains("<script") && !code.contains("a\"b"), "{code}");
    assert_eq!(code.matches('"').count(), 2 * 5, "only the attribute quotes: {code}");
}

#[test]
fn a_file_with_no_view_link_on_a_server_has_no_embed_code() {
    let mut s = crate::Session::new();
    let e = s.execute("collab.embedCode", &json!({})).unwrap_err();
    assert!(e.to_string().contains("share it online first"), "{e}");
    let e = s.execute("collab.embedCode", &json!({"target": "page"})).unwrap_err();
    assert!(e.to_string().contains("file, frame or prototype"), "{e}");
    let e = s.execute("collab.embedCode", &json!({"target": "frame"})).unwrap_err();
    assert!(e.to_string().contains("select one layer"), "{e}");
}
