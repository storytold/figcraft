//! Elbow connectors going around objects in their way (#1707): the objects besides their ends that
//! a route keeps out of.

use figcraft_geom::{Point, Rect};

use crate::board_route::{RouteEnd, route_around, route_points};
use crate::{ConnectorPath, Routing, Side};

/// Whether the right-angled route `pts` runs through the inside of `r`.
fn through(pts: &[Point], r: Rect) -> bool {
    pts.windows(2).any(|s| {
        let (a, b) = (s[0], s[1]);
        a.x.min(b.x) < r.x1 - 0.5 && a.x.max(b.x) > r.x0 + 0.5 && a.y.min(b.y) < r.y1 - 0.5 && a.y.max(b.y) > r.y0 + 0.5
    })
}

fn right_angled(pts: &[Point]) -> bool {
    pts.windows(2).all(|s| s[0].x == s[1].x || s[0].y == s[1].y)
}

/// The issue's board: one shape on the left, three stacked on the right.
fn board() -> (Rect, [Rect; 3]) {
    let left = Rect::new(0.0, 0.0, 320.0, 120.0);
    let right = [Rect::new(520.0, 180.0, 800.0, 300.0), Rect::new(520.0, 420.0, 800.0, 540.0), Rect::new(520.0, 660.0, 800.0, 780.0)];
    (left, right)
}

fn elbow(from: Rect, to: Rect, obstacles: &[Rect]) -> Vec<Point> {
    route_around(RouteEnd::Box(from, Side::Auto), RouteEnd::Box(to, Side::Auto), Routing::Elbow, None, obstacles).unwrap()
}

/// An elbow whose short way runs through other objects goes around them, still from and to the
/// same points, in right angles.
#[test]
fn an_elbow_goes_around_the_objects_in_its_way() {
    let (left, [first, second, third]) = board();
    let all = [first, second, third];
    for (to, others) in [(second, vec![first, third]), (third, vec![first, second])] {
        let short = route_points(RouteEnd::Box(left, Side::Auto), RouteEnd::Box(to, Side::Auto), Routing::Elbow).unwrap();
        assert!(others.iter().any(|o| through(&short, *o)), "the short way crosses one: {short:?}");
        let pts = elbow(left, to, &all);
        for o in &others {
            assert!(!through(&pts, *o), "{pts:?} runs through {o:?}");
        }
        assert!(!through(&pts, left) && !through(&pts, to), "nor through its ends: {pts:?}");
        assert!(right_angled(&pts), "{pts:?}");
        assert_eq!((pts.first(), pts.last()), (short.first(), short.last()), "the same ends");
    }
}

/// With nothing in the way, or only objects elsewhere, the route is the short one.
#[test]
fn nothing_in_the_way_keeps_the_short_route() {
    let (left, [first, ..]) = board();
    let short = route_points(RouteEnd::Box(left, Side::Auto), RouteEnd::Box(first, Side::Auto), Routing::Elbow).unwrap();
    let far = Rect::new(2000.0, 2000.0, 2100.0, 2100.0);
    assert_eq!(elbow(left, first, &[far]), short);
    assert_eq!(elbow(left, first, &[]), short);
}

/// An object holding an end (the ends sit on it) can't be kept out of: it is left alone, as is a
/// path reshaped by hand.
#[test]
fn objects_under_an_end_and_hand_made_paths_are_left_alone() {
    let (left, [_, second, _]) = board();
    let under = Rect::new(-50.0, -50.0, 900.0, 900.0);
    let short = route_points(RouteEnd::Box(left, Side::Auto), RouteEnd::Box(second, Side::Auto), Routing::Elbow).unwrap();
    assert_eq!(elbow(left, second, &[under]), short, "a section behind both");
    let path = ConnectorPath::Runs { across: false, at: vec![0.0] };
    let (a, b) = (RouteEnd::Box(left, Side::Auto), RouteEnd::Box(second, Side::Auto));
    let block = Rect::new(400.0, 0.0, 460.0, 1000.0);
    assert_eq!(
        route_around(a, b, Routing::Elbow, Some(&path), &[block]),
        crate::board_route::route_along(a, b, Routing::Elbow, Some(&path)),
        "the hand-made path stays"
    );
}

/// A wall with no way round inside the area it spans is gone around its end.
#[test]
fn a_long_wall_is_gone_around() {
    let (a, b) = (Rect::new(0.0, 0.0, 100.0, 60.0), Rect::new(600.0, 0.0, 700.0, 60.0));
    let wall = Rect::new(300.0, -400.0, 340.0, 300.0);
    let pts = elbow(a, b, &[wall]);
    assert!(!through(&pts, wall), "{pts:?}");
    assert!(pts.iter().any(|p| p.y < -400.0 || p.y > 300.0), "past one end of the wall: {pts:?}");
}
