//! A panel's placement (#2752): floating by default, docked in the sidebar when asked, and anything
//! else refused with what was asked.

use crate::manifest::{Panel, Placement};

#[test]
fn a_panel_floats_unless_it_asks_for_the_sidebar() {
    assert_eq!(Panel::parse(r#"{"controls": []}"#).unwrap().placement, Placement::Floating);
    assert_eq!(Panel::parse(r#"{"placement": "sidebar", "controls": []}"#).unwrap().placement, Placement::Sidebar);
    let e = Panel::parse(r#"{"placement": "toolbar", "controls": []}"#).unwrap_err();
    assert!(e.contains("toolbar"), "{e}");
}

#[test]
fn card_views_cannot_hide_or_invent_actions() {
    use serde_json::json;
    let card = json!({"type":"frame","target":"add","children":[{"type":"text","text":"Large"}]});
    let mut panel = json!({
        "controls":[{"type":"button","name":"add","label":"Add"}],
        "view":{"type":"frame","layout":"horizontal","children":[card.clone()]}
    });
    let parse = |value: &serde_json::Value| Panel::parse(&value.to_string());
    assert!(parse(&panel).is_ok());
    panel["view"]["children"][0]["target"] = json!("remove");
    assert!(parse(&panel).is_err(), "a target must have a matching fallback button");
    panel["controls"] = json!([{"type":"button","name":"add"},{"type":"button","name":"remove"}]);
    panel["view"]["children"] = json!([card.clone(), card.clone()]);
    assert!(parse(&panel).is_err(), "a button cannot be drawn twice");
    panel["controls"] = json!([{"type":"button","name":"add"}]);
    panel["view"]["children"] = json!([]);
    assert!(parse(&panel).is_err(), "the button would be unreachable");
    panel["view"]["children"] = json!([card]);
    panel["view"]["children"][0]["children"] = json!([{"type":"text","text":"Nested","children":[{"type":"image"}]}]);
    assert!(parse(&panel).is_err(), "a caption cannot contain more layers");
    panel["view"]["children"][0]["children"] = json!(vec![json!({"type":"image","name":"Sample","data":"AA=="}); 100]);
    assert!(parse(&panel).is_err(), "a gallery cannot exceed the image budget even inside one card");
    panel["view"]["children"][0]["children"] = json!(vec![json!({"type":"text","text":"Details"}); 1000]);
    assert!(parse(&panel).is_err(), "bound the tree before constructing widget layers");
}
