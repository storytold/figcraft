//! A pen click whose anchor snaps a few pixels from the pointer, and that wobbles before it lets
//! go, places a sharp point: no handle (#2967).

use super::tests::{click, ev, net};
use super::*;
use crate::tools::{PointerKind, ToolId};

#[test]
fn a_snapped_pen_click_that_wobbles_pulls_out_no_handle() {
    let mut s = Session::new();
    s.set_tool(ToolId::Pen);
    click(&mut s, 0.0, 300.0);
    // Pressed 3 px below the first point's level: the anchor snaps up to it.
    for (kind, (x, y)) in [(PointerKind::Down, (80.0, 303.0)), (PointerKind::Move, (80.5, 303.5)), (PointerKind::Up, (80.5, 303.5))] {
        s.pointer(&ev(kind, x, y)).unwrap();
    }
    s.pen_finish().unwrap();
    let id = s.selection()[0];
    let b = s.doc().unwrap().world_bounds(id).unwrap();
    assert_eq!((b.y0, b.y1), (300.0, 300.0), "the anchor snapped");
    let n = net(&s, id);
    assert!(n.segments.iter().all(|sg| sg.ta == (0.0, 0.0) && sg.tb == (0.0, 0.0)), "a straight segment: {:?}", n.segments);
}
