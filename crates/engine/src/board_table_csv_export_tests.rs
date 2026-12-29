//! A board's stickies or table out as CSV (`file.export {format: csv}`): the file reads back
//! through the CSV import as the same table, and a sticky's row keeps its text and author.

use base64::Engine as _;
use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;

fn board() -> Session {
    let mut s = Session::new();
    s.execute("file.newBoard", &json!({})).unwrap();
    s
}

fn exported(s: &mut Session, p: Value) -> Vec<u8> {
    let r = s.execute("file.export", &p).unwrap();
    base64::engine::general_purpose::STANDARD.decode(r["data"].as_str().unwrap()).unwrap()
}

/// Import `csv` and read the new table's cells back as text, row by row.
fn reimported(s: &mut Session, csv: &[u8]) -> Vec<Vec<String>> {
    let data = base64::engine::general_purpose::STANDARD.encode(csv);
    let r = s.execute("file.import", &json!({"name": "out.csv", "data": data, "x": 2000, "y": 2000})).unwrap();
    assert!(r.get("warnings").is_none(), "{r}");
    texts(s, &r["cells"])
}

fn texts(s: &Session, cells: &Value) -> Vec<Vec<String>> {
    let doc = s.doc().unwrap();
    let text = |v: &Value| doc.node(id_of(v).unwrap()).unwrap().kind.text().unwrap().characters.clone();
    cells.as_array().unwrap().iter().map(|r| r.as_array().unwrap().iter().map(text).collect()).collect()
}

#[test]
fn a_table_reopens_as_the_same_table() {
    let mut s = board();
    // Commas, quotes and line breaks in cells; an empty last column and an empty last row.
    let cells = json!([["a, b", "say \"hi\"", ""], ["two\nlines", "\"", ""], ["", "", ""]]);
    let t = s.execute("board.table", &json!({"cells": cells, "x": 0, "y": 0})).unwrap();
    let before = texts(&s, &t["cells"]);
    // Any layer inside the table picks it.
    let cell = id_of(&t["cells"][1][1]).unwrap();
    let csv = exported(&mut s, json!({"format": "csv", "ids": [cell]}));
    let text = String::from_utf8(csv.clone()).unwrap();
    assert!(text.ends_with("\r\n") && text.contains("\"say \"\"hi\"\"\""), "{text:?}");
    assert_eq!(reimported(&mut s, &csv), before);
}

#[test]
fn sticky_rows_carry_their_text_author_colour_and_stamps() {
    let mut s = board();
    let a = s.execute("board.sticky", &json!({"x": 0, "y": 0, "text": "Ship it, \"soon\"\nreally", "author": "Ada", "color": "blue"})).unwrap();
    let b = s.execute("board.sticky", &json!({"x": 400, "y": 0, "text": "Later", "author": "Bo", "color": "#123456"})).unwrap();
    s.execute("board.stamp", &json!({"x": 100, "y": 100, "stamp": "heart"})).unwrap();
    s.execute("board.stamp", &json!({"x": 110, "y": 110, "stamp": "star"})).unwrap();
    // Grouped stickies count as selected ones.
    let ids = [id_of(&a["id"]).unwrap(), id_of(&b["id"]).unwrap()];
    s.set_selection(ids.to_vec());
    s.execute("object.group", &json!({})).unwrap();
    let csv = exported(&mut s, json!({"format": "csv"}));
    let rows = reimported(&mut s, &csv);
    assert_eq!(rows.len(), 3, "a header and a row per sticky: {rows:?}");
    assert_eq!(rows[0], ["Text", "Color", "Author", "Stamps"]);
    assert_eq!(rows[1], ["Ship it, \"soon\"\nreally", "blue", "Ada", "2"]);
    assert_eq!(rows[2], ["Later", "#123456", "Bo", "0"]);
}

fn warnings(s: &mut Session, p: Value) -> Vec<Value> {
    s.execute("file.export", &p).unwrap()["warnings"].as_array().unwrap().clone()
}

#[test]
fn a_leading_byte_order_mark_character_stays_in_the_first_cell() {
    let mut s = board();
    let t = s.execute("board.table", &json!({"cells": [["\u{feff}x", "y"]], "x": 0, "y": 0})).unwrap();
    let before = texts(&s, &t["cells"]);
    let csv = exported(&mut s, json!({"format": "csv", "ids": [t["id"]]}));
    assert_eq!(reimported(&mut s, &csv), before);
}

#[test]
fn a_sticky_named_twice_or_with_its_group_gives_one_row() {
    let mut s = board();
    let a = s.execute("board.sticky", &json!({"x": 0, "y": 0, "text": "A"})).unwrap();
    let b = s.execute("board.sticky", &json!({"x": 400, "y": 0, "text": "B"})).unwrap();
    s.set_selection(vec![id_of(&a["id"]).unwrap(), id_of(&b["id"]).unwrap()]);
    let g = s.execute("object.group", &json!({})).unwrap();
    let group = s.selection().first().copied().or_else(|| id_of(&g["id"])).unwrap();
    let csv = exported(&mut s, json!({"format": "csv", "ids": [a["id"], group, a["id"]]}));
    let rows = reimported(&mut s, &csv);
    let texts: Vec<&str> = rows.iter().skip(1).map(|r| r[0].as_str()).collect();
    assert_eq!(texts, ["A", "B"]);
}

#[test]
fn passing_the_import_limits_is_reported_and_nothing_is_cut() {
    let mut s = board();
    // A table cell longer than the import takes.
    let t = s.execute("board.table", &json!({"rows": 1, "columns": 1, "x": 0, "y": 0})).unwrap();
    let long = "x".repeat(crate::board_table::MAX_CSV_CELL_CHARS + 1);
    s.execute("text.set", &json!({"id": t["cells"][0][0], "characters": long})).unwrap();
    let p = json!({"format": "csv", "ids": [t["id"]]});
    assert_eq!(warnings(&mut s, p.clone()).len(), 1, "an over-long cell is reported");
    assert!(String::from_utf8(exported(&mut s, p)).unwrap().contains(&long), "and kept whole");

    // Stickies at the row limit: the header takes a row, so one sticky fewer fits.
    let mut s = board();
    let mut ids = Vec::new();
    let mut last_note = Value::Null;
    for i in 0..crate::board_table::MAX_ROWS {
        let st = s.execute("board.sticky", &json!({"x": 300 * i, "y": 0, "text": format!("n{i}")})).unwrap();
        ids.push(st["id"].clone());
        last_note = st["text"].clone();
    }
    let fits = json!({"format": "csv", "ids": ids[1..]});
    assert!(warnings(&mut s, fits.clone()).is_empty(), "a header and 49 stickies import back");
    let csv = exported(&mut s, fits);
    assert_eq!(reimported(&mut s, &csv).len(), crate::board_table::MAX_ROWS);
    let over = json!({"format": "csv", "ids": ids});
    assert_eq!(warnings(&mut s, over.clone()).len(), 1, "a 50th sticky is past the limit");
    let rows = String::from_utf8(exported(&mut s, over.clone())).unwrap().matches("\r\n").count();
    assert_eq!(rows, crate::board_table::MAX_ROWS + 1, "the file still holds every sticky");

    // A long cell only in the row the import leaves out: the import cuts that row and doesn't
    // refuse the file, and the export says only that.
    s.execute("text.set", &json!({"id": last_note, "characters": long})).unwrap();
    assert_eq!(warnings(&mut s, over.clone()).len(), 1, "only the row limit is passed");
    let data = base64::engine::general_purpose::STANDARD.encode(exported(&mut s, over));
    assert!(s.execute("file.import", &json!({"name": "out.csv", "data": data})).is_ok(), "the import takes the file");
}

#[test]
fn malformed_targets_are_refused() {
    let mut s = board();
    let st = s.execute("board.sticky", &json!({"x": 0, "y": 0, "text": "x"})).unwrap();
    s.set_selection(vec![id_of(&st["id"]).unwrap()]);
    for ids in [json!([st["id"], "nope"]), json!("nope"), json!(7)] {
        assert!(s.execute("file.export", &json!({"format": "csv", "ids": ids})).is_err(), "{ids}");
    }
}

#[test]
fn other_selections_are_refused() {
    let mut s = board();
    s.set_selection(Vec::new());
    assert!(s.execute("file.export", &json!({"format": "csv"})).is_err(), "nothing selected");
    let t1 = s.execute("board.table", &json!({"x": 0, "y": 0})).unwrap();
    let t2 = s.execute("board.table", &json!({"x": 0, "y": 900})).unwrap();
    let st = s.execute("board.sticky", &json!({"x": 900, "y": 0, "text": "x"})).unwrap();
    for ids in [json!([t1["id"], t2["id"]]), json!([t1["id"], st["id"]])] {
        assert!(s.execute("file.export", &json!({"format": "csv", "ids": ids})).is_err(), "{ids}");
    }
    assert!(s.execute("file.export", &json!({"format": "csv", "ids": [999_999]})).is_err(), "no such layer");
    let mut design = Session::new();
    design.execute("file.new", &json!({})).unwrap();
    assert!(design.execute("file.export", &json!({"format": "csv"})).is_err(), "not a board");
}
