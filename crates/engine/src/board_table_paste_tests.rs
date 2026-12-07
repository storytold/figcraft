//! Spreadsheet cells as a board table's cells (`board_table::spreadsheet_cells`): rows on lines,
//! cells between tabs, quoted cells holding tabs, line breaks and quotes; other text isn't a table.
//! Comma-separated text likewise (`board_table::csv_cells`), only when two or more lines hold the
//! same number of cells.

use serde_json::json;

use crate::Session;
use crate::board_table::{MAX_COLUMNS, MAX_ROWS, csv_cells, pasted_cells, spreadsheet_cells};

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

fn csv(text: &str) -> Vec<Vec<String>> {
    let (cells, more) = csv_cells(text).expect("a table");
    assert!(!more, "nothing left out");
    assert_eq!(pasted_cells(text), Some((cells.clone(), false)), "a board paste reads it too");
    cells
}

#[test]
fn comma_separated_text_makes_rows_of_cells() {
    assert_eq!(csv("Name,Role\nAda,Lead\n"), rows(&[&["Name", "Role"], &["Ada", "Lead"]]), "a copy ends with a line break");
    assert_eq!(csv("Name,Role\r\nAda,Lead\r\n"), rows(&[&["Name", "Role"], &["Ada", "Lead"]]), "Windows line breaks");
    assert_eq!(csv("a, b, c\n1, 2, 3"), rows(&[&["a", "b", "c"], &["1", "2", "3"]]), "spaces around a cell dropped");
    assert_eq!(csv("a,,c\n,b,"), rows(&[&["a", "", "c"], &["", "b", ""]]), "empty cells keep their place");
}

#[test]
fn quoted_comma_separated_cells_hold_commas_line_breaks_and_quotes() {
    let text = "City,Note\n\"Paris, France\",\"line 1\nline 2\"\n \"say \"\"hi\"\"\" , \" padded \"";
    assert_eq!(csv(text), rows(&[&["City", "Note"], &["Paris, France", "line 1\nline 2"], &["say \"hi\"", " padded "]]));
    assert_eq!(csv("a,5\" disk\nb,c"), rows(&[&["a", "5\" disk"], &["b", "c"]]), "a quote inside a cell is kept");
}

#[test]
fn prose_and_ragged_comma_text_is_not_a_table() {
    for text in
        ["Hello, world", "Hello, world\n", "Dear team, thanks\nfor the review.", "a,b,c\n1,2", "a,b\n\nc,d", "\"open quote,a\nb,c", "one\ntwo", ","]
    {
        assert_eq!(csv_cells(text), None, "{text:?}");
        assert_eq!(pasted_cells(text), None, "{text:?}");
    }
}

#[test]
fn spreadsheet_cells_come_first_on_a_board_paste() {
    let text = "a,b\tc\nd,e\tf";
    assert_eq!(pasted_cells(text), spreadsheet_cells(text));
    assert_eq!(pasted_cells(text).unwrap().0, rows(&[&["a,b", "c"], &["d,e", "f"]]));
}

#[test]
fn a_quoted_tab_in_comma_separated_cells_stays_in_its_cell() {
    let text = "Name,Note\nAda,\"a\tb\"";
    assert_eq!(pasted_cells(text), Some((rows(&[&["Name", "Note"], &["Ada", "a\tb"]]), false)));
    // A tab outside the quotes still makes it spreadsheet cells.
    let text = "\"x,y\"\tz\n1\t2";
    assert_eq!(pasted_cells(text).unwrap().0, rows(&[&["x,y", "z"], &["1", "2"]]));
}

#[test]
fn a_comma_separated_table_keeps_at_most_its_largest_size() {
    let row = vec!["x"; MAX_COLUMNS + 5].join(",");
    let text = vec![row.as_str(); MAX_ROWS + 10].join("\n");
    let (cells, more) = csv_cells(&text).expect("a table");
    assert!(more, "the rest is left out, and said so");
    assert_eq!(cells.len(), MAX_ROWS);
    assert!(cells.iter().all(|r| r.len() == MAX_COLUMNS));
    let fits = vec![vec!["x"; MAX_COLUMNS].join(","); MAX_ROWS].join("\n");
    assert_eq!(csv_cells(&fits).map(|(_, more)| more), Some(false), "exactly the largest size");
}

#[test]
fn junk_never_panics() {
    let parts = ["\t", ",", "\n", "\r", "\r\n", "\"", "\"\"", "a", "é", "漢", " "];
    let mut seed = 7u64;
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
        if let Some((cells, _)) = csv_cells(&text) {
            assert!(cells.len() >= 2 && cells.len() <= MAX_ROWS, "{text:?}");
            assert!(cells.iter().all(|r| r.len() == cells[0].len() && (2..=MAX_COLUMNS).contains(&r.len())), "{text:?}");
        }
    }
}
