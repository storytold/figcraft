//! Spreadsheet cells as a board table's cells (`board_table::spreadsheet_cells`): rows on lines,
//! cells between tabs, quoted cells holding tabs, line breaks and quotes; other text isn't a table.

use serde_json::json;

use crate::Session;
use crate::board_table::{MAX_COLUMNS, MAX_ROWS, spreadsheet_cells};

fn cells(text: &str) -> Vec<Vec<String>> {
    let (cells, more) = spreadsheet_cells(text).expect("a table");
    assert!(!more, "nothing left out");
    cells
}

fn rows(r: &[&[&str]]) -> Vec<Vec<String>> {
    r.iter().map(|row| row.iter().map(|c| (*c).to_string()).collect()).collect()
}

#[test]
fn spreadsheet_text_makes_rows_of_cells() {
    assert_eq!(cells("Name\tRole\nAda\tLead\n"), rows(&[&["Name", "Role"], &["Ada", "Lead"]]), "a copy ends with a line break");
    assert_eq!(cells("Name\tRole\r\nAda\tLead\r\n"), rows(&[&["Name", "Role"], &["Ada", "Lead"]]), "Windows line breaks");
    assert_eq!(cells("a\t\tc\n\tb\t"), rows(&[&["a", "", "c"], &["", "b", ""]]), "empty cells keep their place");
    assert_eq!(cells("a\tb\nc"), rows(&[&["a", "b"], &["c"]]), "a short row stays short (the table fills it)");
    assert_eq!(cells("Title\nx\ty"), rows(&[&["Title"], &["x", "y"]]), "one row of two cells is enough");
}

#[test]
fn carriage_returns_end_rows_without_adding_an_extra_row() {
    assert_eq!(cells("Name\tRole\rAda\tLead\r"), rows(&[&["Name", "Role"], &["Ada", "Lead"]]));
    assert_eq!(cells("Name\tRole\r\r"), rows(&[&["Name", "Role"], &[""]]), "an intentional empty row stays");
    assert_eq!(cells(&"a\tb\r".repeat(MAX_ROWS)).len(), MAX_ROWS, "the final separator doesn't count toward the row limit");
}

#[test]
fn quoted_cells_hold_tabs_line_breaks_and_quotes() {
    let text = "\"a\tb\"\t\"line 1\nline 2\"\t\"say \"\"hi\"\"\"\n\"\"\tplain \"quote\"";
    assert_eq!(cells(text), rows(&[&["a\tb", "line 1\nline 2", "say \"hi\""], &["", "plain \"quote\""]]));
}

#[test]
fn other_text_is_not_a_table() {
    for text in ["", "just text", "one\ntwo\nthree", "a, b, c\n1, 2, 3", "\n\n"] {
        assert_eq!(spreadsheet_cells(text), None, "{text:?}");
    }
}

#[test]
fn a_table_keeps_at_most_its_largest_size() {
    let row = vec!["x"; MAX_COLUMNS + 5].join("\t");
    let text = vec![row.as_str(); MAX_ROWS + 10].join("\n");
    let (cells, more) = spreadsheet_cells(&text).expect("a table");
    assert!(more, "the rest is left out, and said so");
    assert_eq!(cells.len(), MAX_ROWS);
    assert!(cells.iter().all(|r| r.len() == MAX_COLUMNS));
}

#[test]
fn pasted_cells_make_a_board_table() {
    let mut s = Session::new();
    s.execute("file.newBoard", &json!({})).unwrap();
    let (cells, _) = spreadsheet_cells("Name\tRole\tTeam\nAda\tLead\n").unwrap();
    let r = s.execute("board.table", &json!({"cells": cells, "x": 0, "y": 0})).unwrap();
    assert_eq!((r["rows"].as_u64(), r["columns"].as_u64()), (Some(2), Some(3)));
    let doc = s.doc().unwrap();
    let text = |row: usize, col: usize| {
        let id = crate::params::id_of(&r["cells"][row][col]).unwrap();
        doc.node(id).and_then(|n| n.kind.text()).map(|t| t.characters.clone()).unwrap()
    };
    assert_eq!((text(0, 0), text(0, 2), text(1, 1), text(1, 2)), ("Name".into(), "Team".into(), "Lead".into(), String::new()));
}

#[test]
fn junk_never_panics() {
    let parts = ["\t", ",", "\n", "\r", "\r\n", "\"", "\"\"", "a", "é", "漢", " "];
    let mut seed = 7u64;
    let mut s = Session::new();
    s.execute("file.newBoard", &json!({})).unwrap();
    for _ in 0..2000 {
        let mut text = String::new();
        for _ in 0..(seed % 24) {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            text.push_str(parts[(seed >> 33) as usize % parts.len()]);
        }
        if let Some((cells, _)) = spreadsheet_cells(&text) {
            assert!(cells.len() <= MAX_ROWS && cells.iter().all(|r| r.len() <= MAX_COLUMNS));
            assert!(cells.iter().any(|r| r.len() > 1), "{text:?}");
        }
        if let Ok(r) = s.execute("file.import", &csv_params(text.as_bytes())) {
            assert!(r["rows"].as_u64() <= Some(MAX_ROWS as u64) && r["columns"].as_u64() <= Some(MAX_COLUMNS as u64));
        }
    }
}

fn csv_params(bytes: &[u8]) -> serde_json::Value {
    use base64::Engine as _;
    json!({"name": "records.CSV", "data": base64::engine::general_purpose::STANDARD.encode(bytes), "x": 12, "y": 34})
}

#[test]
fn csv_import_preserves_cell_text_and_undoes_as_one_table() {
    let mut s = Session::new();
    s.execute("file.newBoard", &json!({})).unwrap();
    let before = s.doc().unwrap().node_count();
    let csv = "\u{feff}\"last, first\",\"two\r\nlines\"\r\n\"say \"\"yes\"\"\",\r\n";
    let result = s.execute("file.import", &csv_params(csv.as_bytes())).unwrap();
    assert!(result.get("warnings").is_none());
    assert_eq!((result["rows"].as_u64(), result["columns"].as_u64()), (Some(2), Some(2)));
    for (row, expected) in [["last, first", "two\nlines"], ["say \"yes\"", ""]].iter().enumerate() {
        for (column, text) in expected.iter().enumerate() {
            let id = crate::params::id_of(&result["cells"][row][column]).unwrap();
            assert_eq!(&s.doc().unwrap().node(id).unwrap().kind.text().unwrap().characters, text);
        }
    }
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().node_count(), before);
}

#[test]
fn csv_import_warns_only_when_a_row_or_column_is_lost() {
    let mut s = Session::new();
    s.execute("file.newBoard", &json!({})).unwrap();
    for (csv, rows, cols, truncated) in [
        ("one\n".repeat(MAX_ROWS), MAX_ROWS, 1, false),
        ("one\n".repeat(MAX_ROWS + 1), MAX_ROWS, 1, true),
        (",".repeat(MAX_COLUMNS - 1), 1, MAX_COLUMNS, false),
        (",".repeat(MAX_COLUMNS), 1, MAX_COLUMNS, true),
    ] {
        let r = s.execute("file.import", &csv_params(csv.as_bytes())).unwrap();
        assert_eq!(r["rows"], rows);
        assert_eq!(r["columns"], cols);
        assert_eq!(r["warnings"].as_array().is_some_and(|w| !w.is_empty()), truncated);
    }
}

#[test]
fn a_pasted_last_cell_with_an_open_quote_drops_the_final_line_break() {
    assert_eq!(spreadsheet_cells("a\t\"b\n").unwrap().0, [["a", "b"]]);
}

#[test]
fn a_blank_row_after_a_full_paste_is_reported_as_cut_off() {
    let full = "a\tb\n".repeat(MAX_ROWS);
    assert!(!spreadsheet_cells(&full).unwrap().1);
    let (cells, more) = spreadsheet_cells(&format!("{full}\n")).unwrap();
    assert_eq!(cells.len(), MAX_ROWS);
    assert!(more);
}

#[test]
fn csv_over_the_size_or_cell_limit_is_refused_before_it_is_read() {
    use crate::board_table::{MAX_CSV_BYTES, MAX_CSV_CELL_CHARS};
    let mut s = Session::new();
    s.execute("file.newBoard", &json!({})).unwrap();
    let before = s.doc().unwrap().node_count();
    let big = vec![b'a'; MAX_CSV_BYTES as usize + 1];
    let dir = std::env::temp_dir().join(format!("figcraft-csv-limit-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("big.csv");
    std::fs::write(&path, &big).unwrap();
    let by_path = s.execute("file.import", &json!({"path": path.to_string_lossy()}));
    std::fs::remove_dir_all(&dir).ok();
    assert!(by_path.is_err());
    // As base64 data: a file of exactly the limit (its encoding padded) imports, a byte more doesn't.
    let mut at_limit = b"a\n".repeat(MAX_CSV_BYTES as usize / 2);
    let imported = s.execute("file.import", &csv_params(&at_limit)).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(imported["warnings"].is_array(), "its rows are cut to the table's limit");
    at_limit.push(b'a');
    assert!(s.execute("file.import", &csv_params(&at_limit)).is_err());
    let long = "b".repeat(MAX_CSV_CELL_CHARS + 1);
    assert!(s.execute("file.import", &csv_params(long.as_bytes())).is_err());
    assert_eq!(s.doc().unwrap().node_count(), before);
    // At the cell limit it still imports.
    assert!(s.execute("file.import", &csv_params(&long.as_bytes()[1..])).is_ok());
}

#[test]
fn invalid_csv_and_csv_outside_a_board_leave_the_document_intact() {
    let mut s = Session::new();
    assert!(s.execute("file.import", &csv_params(b"a,b")).is_err());
    s.execute("file.newBoard", &json!({})).unwrap();
    let before = s.doc().unwrap().node_count();
    for bytes in [b"".as_slice(), b"a,\"no end", b"\"a\"b", b"stray\"quote", b"\xff"] {
        assert!(s.execute("file.import", &csv_params(bytes)).is_err());
        assert_eq!(s.doc().unwrap().node_count(), before);
    }
}
