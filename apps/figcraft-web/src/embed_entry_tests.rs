//! `<web>embed#join=<view link>` and `#play[=<frame>]&join=…`: only the embed path is an embed
//! page, whatever its fragment, and what comes before the link says whether the prototype plays,
//! and from where.

use crate::query::{embed, embed_page};

const LINK: &str = "figcraft%3A%2F%2Fjoin%3Fserver%3Dwss%3A%2F%2Ft.example%2F%26file%3Df%26token%3Dt";

#[test]
fn only_the_embed_path_is_an_embed_page() {
    for path in ["/app/embed", "/app/embed/", "/embed"] {
        assert!(embed_page(path), "{path}");
    }
    for path in ["/app/", "/app/index.html", "/app/embedded", "/app/notembed", ""] {
        assert!(!embed_page(path), "{path:?}: the editor, which other sites can't frame");
    }
}

#[test]
fn the_fragment_names_the_link_and_whether_it_plays() {
    assert_eq!(embed(&format!("#join={LINK}")), Some((LINK, None)));
    assert_eq!(embed(&format!("#play&join={LINK}")), Some((LINK, Some(None))), "the prototype from its start");
    assert_eq!(embed(&format!("#play=12&join={LINK}")), Some((LINK, Some(Some("12")))), "from a frame");
    assert_eq!(embed(&format!("#play=&join={LINK}")), Some((LINK, Some(None))), "an empty frame is none");
    assert_eq!(embed(&format!("#replay=1&join={LINK}")), Some((LINK, None)), "only `play` plays");
}

#[test]
fn without_a_link_there_is_nothing_to_show() {
    // The page stays an embed (`embed_page`) and says so; it never becomes the editor.
    for fragment in ["", "#", "#play", "#join=", "#present=a.figcraft"] {
        assert_eq!(embed(fragment), None, "{fragment:?}");
    }
}
