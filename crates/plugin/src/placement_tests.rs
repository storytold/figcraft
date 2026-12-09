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
