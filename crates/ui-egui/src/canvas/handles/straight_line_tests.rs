//! Gradient handles on a straight line, whose box has no width (#2967).

use figcraft_doc::NodeKind;

use super::{screen_to_unit, unit_to_screen};
use crate::layers_drag_tests::Ui;

#[test]
fn a_gradient_handle_beside_a_straight_line_stays_where_it_was_dropped() {
    let mut s = figcraft_engine::Session::new();
    let page = s.page().unwrap();
    let pts = [figcraft_geom::Point::new(0.0, 0.0), figcraft_geom::Point::new(0.0, 100.0)];
    let network = figcraft_doc::VectorNetwork::from_points(&pts, false);
    let id = s.doc_mut().unwrap().create(page, NodeKind::Vector { network: network.into() }, "Line", 50.0, 50.0, 0.0, 100.0).unwrap();
    let u = Ui::new(s);
    // A handle dropped a little beside the line: where it is kept is where it shows (and paints).
    let middle = unit_to_screen(&u.app, id, (0.5, 0.5)).unwrap();
    let dropped = middle + egui::vec2(3.0, 0.0);
    let kept = screen_to_unit(&u.app, id, dropped).unwrap();
    let shown = unit_to_screen(&u.app, id, kept).unwrap();
    assert!((shown - dropped).length() < 0.01, "dropped at {dropped:?}, shows at {shown:?}");
}
