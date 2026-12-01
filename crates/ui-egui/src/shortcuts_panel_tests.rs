//! The Keyboard shortcuts panel (#543): no title bar over its tabs; Close sits at the end of the tab
//! row and closes it.

use figcraft_engine::Session;

use crate::layers_drag_tests::Ui;
use crate::missing_fonts_tests::click_button;

#[test]
fn close_at_the_end_of_the_tab_row_closes_the_panel() {
    let mut u = Ui::new(Session::new());
    u.app.ui.shortcuts_panel = true;
    click_button(&mut u, "Close");
    assert!(!u.app.ui.shortcuts_panel, "Close shuts the panel");
}
