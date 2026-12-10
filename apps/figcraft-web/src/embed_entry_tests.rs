//! `<web>embed#join=<view link>` and `#play[=<frame>]&join=…`: only the embed path is an embed,
//! and what comes before the link says whether the prototype plays, and from where.

use crate::query::embed;

const LINK: &str = "figcraft%3A%2F%2Fjoin%3Fserver%3Dwss%3A%2F%2Ft.example%2F%26file%3Df%26token%3Dt";

#[test]
fn the_embed_path_with_a_link_is_an_embed() {
    for path in ["/app/embed", "/app/embed/", "/embed"] {
        assert_eq!(embed(path, &format!("#join={LINK}")), Some((LINK, None)), "{path}");
    }
    assert_eq!(embed("/app/embed", &format!("#play&join={LINK}")), Some((LINK, Some(None))), "the prototype from its start");
    assert_eq!(embed("/app/embed", &format!("#play=12&join={LINK}")), Some((LINK, Some(Some("12")))), "from a frame");
    assert_eq!(embed("/app/embed", &format!("#play=&join={LINK}")), Some((LINK, Some(None))), "an empty frame is none");
}

#[test]
fn any_other_path_or_no_link_is_not() {
    for path in ["/app/", "/app/index.html", "/app/embedded", "/app/notembed", ""] {
        assert_eq!(embed(path, &format!("#join={LINK}")), None, "{path:?}: the editor, which other sites can't frame");
    }
    for fragment in ["", "#", "#play", "#join="] {
        assert_eq!(embed("/app/embed", fragment), None, "{fragment:?}");
    }
    assert_eq!(embed("/app/embed", &format!("#replay=1&join={LINK}")), Some((LINK, None)), "only `play` plays");
}
