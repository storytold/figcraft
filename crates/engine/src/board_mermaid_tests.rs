//! Boards: a Mermaid flowchart becomes shapes with text joined by connectors (`board.mermaid`).

use std::collections::HashMap;

use figcraft_doc::{BoardItem, BoardShape, End, NodeId, NodeKind};
use serde_json::{Value, json};

use crate::board_mermaid::{Direction, Line, Place, layout, parallels, parse};
use crate::board_tests::{board, connector, node};
use crate::{EngineError, Session};

fn nodes(v: &Value) -> HashMap<String, NodeId> {
    v["nodes"].as_object().unwrap().iter().map(|(k, id)| (k.clone(), NodeId(id.as_u64().unwrap()))).collect()
}

fn shape(s: &Session, id: NodeId) -> BoardShape {
    match node(s, id).board {
        Some(BoardItem::Shape { shape, .. }) => shape,
        other => panic!("not a shape: {other:?}"),
    }
}

fn centre(s: &Session, id: NodeId) -> figcraft_geom::Point {
    s.doc().unwrap().world_bounds(id).unwrap().center()
}

fn label(s: &Session, c: NodeId) -> String {
    let doc = s.doc().unwrap();
    let l = crate::board::label_of(doc, c).expect("a label");
    // The label, or the text layer in it.
    std::iter::once(l)
        .chain(doc.node(l).unwrap().children.iter().copied())
        .find_map(|id| match &doc.node(id).unwrap().kind {
            NodeKind::Text(t) => Some(t.characters.clone()),
            _ => None,
        })
        .expect("label text")
}

const CHART: &str = "flowchart TD
    %% a comment
    A([Start]) --> B[Do the work]
    B --> C{Did it work?}
    C -->|Yes| D((Done))
    C -- No --> E[Try again]
    E -.-> B
";

#[test]
fn a_flowchart_becomes_connected_shapes_that_follow_when_moved_in_one_undo_step() {
    let mut s = board();
    let before = s.doc().unwrap().nodes().count();
    let r = s.execute("board.mermaid", &json!({"source": CHART, "x": 0, "y": 0})).unwrap();
    let n = nodes(&r);
    assert_eq!(n.len(), 5);
    assert_eq!(shape(&s, n["A"]), BoardShape::RoundedRectangle);
    assert_eq!(shape(&s, n["C"]), BoardShape::Diamond);
    assert_eq!(shape(&s, n["D"]), BoardShape::Ellipse);
    let cs: Vec<NodeId> = r["connectors"].as_array().unwrap().iter().map(|v| NodeId(v.as_u64().unwrap())).collect();
    assert_eq!(cs.len(), 5);
    // Each joins the shapes its link names; the labels are on theirs.
    let joins = |s: &Session, c: NodeId| (connector(s, c).from.node(), connector(s, c).to.node());
    assert_eq!(joins(&s, cs[2]), (Some(n["C"]), Some(n["D"])));
    assert_eq!(label(&s, cs[2]), "Yes");
    assert_eq!(label(&s, cs[3]), "No");
    assert!(!node(&s, cs[4]).stroke.dashes.is_empty(), "the dotted link is dashed");
    assert!(node(&s, cs[0]).stroke.dashes.is_empty());
    // Top to bottom: each step below the one it follows; the loop back doesn't push B down.
    assert!(centre(&s, n["B"]).y > centre(&s, n["A"]).y && centre(&s, n["C"]).y > centre(&s, n["B"]).y);
    assert!(centre(&s, n["D"]).y > centre(&s, n["C"]).y && centre(&s, n["E"]).y > centre(&s, n["C"]).y);
    // D and E share a rank side by side, not on top of each other.
    let (d, e) = (s.doc().unwrap().world_bounds(n["D"]).unwrap(), s.doc().unwrap().world_bounds(n["E"]).unwrap());
    assert!(d.intersect(e).area() <= 0.0, "{d:?} {e:?}");
    // Moving a shape takes its connectors along.
    let was = s.doc().unwrap().world_bounds(cs[2]).unwrap();
    s.execute("transform.move", &json!({"ids": [n["D"]], "dx": 300, "dy": 200})).unwrap();
    let now = s.doc().unwrap().world_bounds(cs[2]).unwrap();
    assert!(now.max_y() > was.max_y() + 100.0, "{was:?} → {now:?}");
    assert_eq!(joins(&s, cs[2]), (Some(n["C"]), Some(n["D"])));
    // One undo for the move, one for the whole diagram.
    s.execute("edit.undo", &json!({})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().nodes().count(), before);
}

#[test]
fn the_direction_lays_it_out() {
    for (dir, after) in [("LR", (|a: f64, b: f64| b > a) as fn(f64, f64) -> bool), ("RL", |a, b| b < a), ("TB", |a, b| b > a), ("BT", |a, b| b < a)] {
        let mut s = board();
        let r = s.execute("board.mermaid", &json!({"source": format!("graph {dir}\nA --> B"), "x": 0, "y": 0})).unwrap();
        let n = nodes(&r);
        let (a, b) = (centre(&s, n["A"]), centre(&s, n["B"]));
        let across = dir.contains('L');
        let (along_a, along_b) = if across { (a.x, b.x) } else { (a.y, b.y) };
        assert!(after(along_a, along_b), "{dir}: {a:?} {b:?}");
        assert!(if across { a.y == b.y } else { a.x == b.x }, "{dir}: in line");
    }
}

#[test]
fn links_shapes_and_chains_are_read() {
    let f = parse("graph LR; A & B --> C --- D[(Store)] ==> E{{Hex}}\nF[/In/] <--> G[\\Out\\]\nH[[Sub]] --o I[\"a ] b<br>c\"]\nJ -- text --- K\nL -. maybe .-> M").unwrap();
    assert_eq!(f.direction, Direction::Right);
    let by = |id: &str| f.nodes.iter().position(|n| n.id == id).unwrap();
    let edge = |a: &str, b: &str| f.edges.iter().find(|e| e.from == by(a) && e.to == by(b)).unwrap_or_else(|| panic!("{a}→{b}"));
    assert_eq!((edge("A", "C").end, edge("B", "C").end), ("triangleArrow", "triangleArrow"));
    assert_eq!(edge("C", "D").end, "none");
    assert_eq!(edge("D", "E").line, Line::Thick);
    assert_eq!((edge("F", "G").start, edge("F", "G").end), ("triangleArrow", "triangleArrow"));
    assert_eq!(edge("H", "I").end, "circleFilled");
    assert_eq!((edge("J", "K").label.as_deref(), edge("J", "K").end), (Some("text"), "none"));
    assert_eq!((edge("L", "M").label.as_deref(), edge("L", "M").line), (Some("maybe"), Line::Dotted));
    let shape = |id: &str| f.nodes[by(id)].shape;
    assert_eq!(
        [shape("D"), shape("E"), shape("F"), shape("G"), shape("H"), shape("C")],
        [
            BoardShape::Database,
            BoardShape::Hexagon,
            BoardShape::ParallelogramRight,
            BoardShape::ParallelogramLeft,
            BoardShape::PredefinedProcess,
            BoardShape::Rectangle
        ]
    );
    assert_eq!(f.nodes[by("I")].text, "a ] b\nc", "quoted text keeps its brackets; <br> breaks the line");
    assert_eq!(f.nodes[by("C")].text, "C", "a bare node shows its id");
}

#[test]
fn an_end_marker_straight_after_the_dashes_is_the_links_and_a_spaced_id_is_a_node() {
    let f = parse("graph TD\nA---oB\nC --- oD\nE ==o xF\nG[/wide bottom\\]").unwrap();
    let ids: Vec<&str> = f.nodes.iter().map(|n| n.id.as_str()).collect();
    assert_eq!(ids, ["A", "B", "C", "oD", "E", "xF", "G"]);
    let ends: Vec<(&str, &str, &str)> = f.edges.iter().map(|e| (ids[e.from], ids[e.to], e.end)).collect();
    assert_eq!(ends, [("A", "B", "circleFilled"), ("C", "oD", "none"), ("E", "xF", "circleFilled")]);
    assert_eq!(f.nodes[6].shape, BoardShape::Trapezoid);
    assert!(parse("graph TD\nA ---xB").unwrap_err().contains("crossed"));
}

fn bounds(s: &Session, id: NodeId) -> figcraft_geom::Rect {
    s.doc().unwrap().world_bounds(id).unwrap()
}

fn label_bounds(s: &Session, c: NodeId) -> figcraft_geom::Rect {
    bounds(s, crate::board::label_of(s.doc().unwrap(), c).unwrap())
}

fn apart(a: figcraft_geom::Rect, b: figcraft_geom::Rect) -> bool {
    a.intersect(b).area() <= 0.0
}

#[test]
fn links_between_the_same_shapes_keep_their_labels_apart_when_a_shape_moves() {
    for dir in ["TD", "LR"] {
        let mut s = board();
        let r = s
            .execute(
                "board.mermaid",
                &json!({"source": format!("graph {dir}\nA -->|yes, go on| B\nA -->|no, stop here| B\nB -.->|back again| A"), "x": 0, "y": 0}),
            )
            .unwrap();
        let cs: Vec<NodeId> = r["connectors"].as_array().unwrap().iter().map(|v| NodeId(v.as_u64().unwrap())).collect();
        let all_apart = |s: &Session| {
            let ls: Vec<_> = cs.iter().map(|c| label_bounds(s, *c)).collect();
            ls.iter().enumerate().all(|(i, a)| ls.iter().skip(i + 1).all(|b| apart(*a, *b)))
        };
        assert!(all_apart(&s), "{dir}: labels overlap");
        s.execute("transform.move", &json!({"ids": [nodes(&r)["B"]], "dx": 240, "dy": 180})).unwrap();
        assert!(all_apart(&s), "{dir}: labels overlap after a move");
    }
}

#[test]
fn links_between_the_same_shapes_keep_their_labels_apart_past_a_shape_in_the_way() {
    let mut s = board();
    let r = s.execute("board.mermaid", &json!({"source": "graph TD\nA -->|yes| B\nA -->|no| B", "x": 0, "y": 0})).unwrap();
    let cs: Vec<NodeId> = r["connectors"].as_array().unwrap().iter().map(|v| NodeId(v.as_u64().unwrap())).collect();
    // A shape between them, then B moved past it: the links don't detour onto one route.
    s.execute("board.shape", &json!({"x": 35, "y": 298, "width": 320, "height": 96})).unwrap();
    s.execute("transform.move", &json!({"ids": [nodes(&r)["B"]], "dx": 0, "dy": 400})).unwrap();
    assert!(apart(label_bounds(&s, cs[0]), label_bounds(&s, cs[1])), "{:?} {:?}", label_bounds(&s, cs[0]), label_bounds(&s, cs[1]));
}

#[test]
fn links_leaving_a_diamond_side_by_side_start_on_its_outline() {
    let mut s = board();
    let r = s.execute("board.mermaid", &json!({"source": "graph TD\nA{Pick} -->|one| B\nA -->|two| B", "x": 0, "y": 0})).unwrap();
    for c in r["connectors"].as_array().unwrap() {
        let c = connector(&s, NodeId(c.as_u64().unwrap()));
        let (End::Node { at: Some([x, y]), .. }, End::Node { at: Some([_, to_y]), .. }) = (c.from, c.to) else { panic!("spread ends") };
        assert!(x != 0.5 && ((x - 0.5f64).abs() + (y - 0.5f64).abs() - 0.5).abs() < 1e-6, "on the diamond: {x}, {y}");
        assert_eq!(to_y, 0.0, "on the rectangle's top");
    }
}

/// The box a label of `size` takes centred on `at`.
fn label_box(at: (f64, f64), (w, h): (f64, f64)) -> figcraft_geom::Rect {
    figcraft_geom::Rect::new(at.0 - w / 2.0, at.1 - h / 2.0, at.0 + w / 2.0, at.1 + h / 2.0)
}

#[test]
fn a_long_label_on_a_link_that_skips_a_rank_clears_every_shape() {
    // Laid out with a label sized as fonts would draw it (tests may have no fonts).
    for dir in ["LR", "TD"] {
        let chart = parse(&format!("graph {dir}\nA --> B & D\nB --> C\nA -->|long| C")).unwrap();
        let label = (420.0, 24.0);
        let labels: Vec<_> = chart.edges.iter().map(|e| e.label.as_ref().map(|_| label)).collect();
        let (boxes, _) = layout(&chart, &labels, &parallels(&chart));
        let rect = |(x, y, w, h): Place| figcraft_geom::Rect::new(x, y, x + w, y + h);
        let (a, c) = (rect(boxes[0]), rect(boxes[3]));
        // The link runs straight from A's facing side to C's, and its label sits in the middle.
        let middle = if dir == "LR" { ((a.x1 + c.x0) / 2.0, a.center().y) } else { (a.center().x, (a.y1 + c.y0) / 2.0) };
        let l = label_box(middle, label);
        assert_eq!(if dir == "LR" { a.center().y } else { a.center().x }, if dir == "LR" { c.center().y } else { c.center().x }, "{dir}: in line");
        assert!(boxes.iter().all(|b| apart(l, rect(*b))), "{dir}: {l:?} {boxes:?}");
    }
}

#[test]
fn a_long_label_between_two_ranks_clears_both_shapes() {
    for dir in ["LR", "RL", "TD"] {
        let mut s = board();
        let text = "a sentence-length label that says quite a lot";
        let r = s.execute("board.mermaid", &json!({"source": format!("graph {dir}\nA[Ask] -->|{text}| B[Answer]"), "x": 0, "y": 0})).unwrap();
        let n = nodes(&r);
        let label = label_bounds(&s, NodeId(r["connectors"][0].as_u64().unwrap()));
        // The layout made room for the label as the board draws it.
        let measured = crate::board::label_size(text);
        assert!((label.width() - measured.0).abs() <= 1.5 && (label.height() - measured.1).abs() <= 1.5, "{label:?} {measured:?}");
        assert!(apart(label, bounds(&s, n["A"])) && apart(label, bounds(&s, n["B"])), "{dir}: {label:?}");
    }
}

#[test]
fn what_a_board_cant_draw_is_refused_with_the_reason_and_nothing_placed() {
    let mut s = board();
    let before = s.doc().unwrap().nodes().count();
    for (source, reason) in [
        ("sequenceDiagram\nA->>B: hi", "only flowcharts"),
        ("", "empty"),
        ("flowchart XY\nA-->B", "direction"),
        ("flowchart TD\nsubgraph one\nA-->B\nend", "subgraphs"),
        ("graph TD\nA-->B\nclassDef red fill:#f00", "classes"),
        ("graph TD\nA:::red --> B", "classes"),
        ("graph TD\nA --x B", "crossed"),
        ("graph TD\nA --> A", "itself"),
        ("graph TD\nA[open --> B", "isn't closed"),
        ("graph TD\nA -- never closed B", "isn't closed"),
        ("graph TD\nA --> ", "expected a node id"),
        ("graph TD\nA>flag] --> B", "flag"),
        ("graph TD\nA --> B )", "unexpected"),
        ("graph TD\nA---xB", "crossed"),
        ("graph TD\nA(((twice))) --> B", "double circle"),
        ("graph TD\nA[\\wide top/] --> B", "upside-down trapezoid"),
        // A label left open doesn't take the next statement as its closing.
        ("graph TD\nA -- unfinished; C --> D", "isn't closed"),
        ("graph TD\nA -. unfinished; C .-> D", "isn't closed"),
        ("graph TD\nA -->|unfinished; C --> D", "isn't closed"),
        ("graph TD\nA[unfinished; C --> D]", "isn't closed"),
        // An open link with text closes with three dashes (or equals), not two.
        ("graph TD\nA -- label -- B", "not `--`"),
        ("graph TD\nA == label == B", "not `==`"),
    ] {
        let e = s.execute("board.mermaid", &json!({"source": source})).unwrap_err().to_string();
        assert!(e.contains(reason), "{source:?}: {e}");
    }
    assert!(s.execute("board.mermaid", &json!({})).is_err());
    assert_eq!(s.doc().unwrap().nodes().count(), before, "nothing placed");
    let mut d = Session::new();
    d.execute("file.new", &json!({})).unwrap();
    assert!(matches!(d.execute("board.mermaid", &json!({"source": "graph TD\nA-->B"})), Err(EngineError::Disabled(..))), "boards only");
}

#[test]
fn hostile_sources_never_panic() {
    let mut sources: Vec<String> = Vec::new();
    // Every cut of a real diagram, and of one with every kind of shape and link.
    let rich = "---\ntitle: x\n---\ngraph RL;A((a))-.->B([b])==text==>C[(c)]<-->D{d}---oG\nD-->|\"q\"|E[\\e\\] & F[/f\\]";
    for full in [CHART, rich] {
        sources.extend(full.char_indices().map(|(i, _)| full[..i].to_string()));
    }
    sources.extend(
        [
            "graph",
            "graph TD\n-->",
            "graph TD\n<",
            "graph TD\nA-.",
            "graph TD\nA--",
            "graph TD\nA==",
            "graph TD\nA[\"",
            "graph TD\nA|",
            "graph TD\né((ü)) --> 漢[字]",
            "---",
        ]
        .map(String::from),
    );
    sources.push(format!("graph TD\n{}", (0..600).map(|i| format!("n{i}")).collect::<Vec<_>>().join("\n")));
    sources.push(format!("graph TD\n{} --> {}", ["a"; 40].join(" & "), ["b"; 40].join(" & ")));
    sources.push(format!(
        "graph TD\n{}",
        (0..40).map(|i| format!("a{i}")).collect::<Vec<_>>().join(" & ")
            + " --> "
            + &(0..40).map(|i| format!("b{i}")).collect::<Vec<_>>().join(" & ")
    ));
    for src in &sources {
        let _ = parse(src);
    }
    // Too many nodes or links is a reason, not a slow board.
    assert!(parse(sources.iter().rev().nth(2).unwrap()).unwrap_err().contains("nodes"));
    assert!(parse(sources.last().unwrap()).unwrap_err().contains("links"));
    // And a few through the command: they place something or refuse, but leave the board whole.
    let mut s = board();
    for src in sources.iter().step_by(17) {
        let _ = s.execute("board.mermaid", &json!({"source": src}));
    }
}
