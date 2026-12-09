//! A right-click on a locked layer picks it (#1560), so the menu's Lock/Unlock unlocks the layer
//! under the pointer, where a left click passes through it.

use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;
use crate::present_tests::id;

#[test]
fn a_right_click_on_a_locked_layer_picks_it_and_the_menu_unlocks_it() {
    let mut s = Session::new();
    let lower = id(&s.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 80, "height": 80})).unwrap());
    let upper = id(&s.execute("shape.rectangle", &json!({"x": 120, "y": 120, "width": 80, "height": 80})).unwrap());
    s.execute("object.toggleLock", &json!({"ids": [upper], "locked": true})).unwrap();
    s.set_selection(vec![lower]);
    let mut u = Ui::new(s);
    u.frame(vec![]);
    let locked = |u: &Ui| u.app.session.doc().unwrap().node(upper).unwrap().locked;
    // Where only the locked layer is, and where it covers the other one.
    for (x, y) in [(190.0, 190.0), (150.0, 150.0)] {
        u.app.session.set_selection(vec![lower]);
        let at = u.app.to_screen(x, y);
        crate::canvas::open_context_menu(&mut u.app, at, false);
        assert_eq!(u.app.session.selection(), vec![upper], "at {x},{y}: the locked layer is picked");
        assert_eq!(u.app.ui.context_menu.as_ref().map(|m| m.1.clone()), Some(vec![upper]), "the menu acts on it");
    }
    crate::menus::invoke(&mut u.app, "object.toggleLock");
    assert!(!locked(&u), "Lock/Unlock unlocked the layer under the pointer");
    // Empty canvas still opens the canvas's menu, leaving the selection alone.
    let at = u.app.to_screen(600.0, 600.0);
    crate::canvas::open_context_menu(&mut u.app, at, false);
    assert_eq!(u.app.session.selection(), vec![upper]);
}
