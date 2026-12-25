//! Board tables: a frame of row frames holding cell frames with text, all ordinary auto layout
//! layers. Every cell is fixed at its column's width, and the rows and the table hug their cells,
//! so a cell that wraps more text makes its row taller. Each row but the last draws a line under
//! itself and the column lines are thin rectangles over the table on the columns' borders (they
//! are rebuilt after every edit, like the first row's header tint). A table saved when its cells
//! filled their rows in equal shares keeps that look until it is resized or edited, which fixes
//! each column at the width it had.
//!
//! Resizing (measured in the reference whiteboard app, 2026-11-09, #2172 and #2176): a table never scales its
//! text, rows or columns in proportion. A size change goes into the columns and rows
//! ([`settle_resize`]): a side edge grows the last column, the bottom or top edge the last row,
//! and a corner drag shares the change equally over every column and row; the table keeps hugging
//! them. Dragging the border between two columns of the selected table sizes the column on its
//! left, and the table grows or shrinks with it. A cell is at least [`MIN_CELL`] (40; the reference's
//! floor is about 52) wide and tall, and a row is never shorter than its wrapped text.
//! Dragging the border between two rows sizes the row above it in the same way: the row keeps at
//! least that height and still grows with its text.
//!
//! A cell clicked in the selected table is picked, and the board colours apply to it; Shift-click
//! picks the range from that cell to another, Cmd/Ctrl-click picks one cell more or less, and
//! Escape lets them go. The picked cells are a tool state, not the selection, so a cell can't be moved or deleted out of its table. Every
//! cell is as tall as its row ([`settle_cells`]), so a cell's colour reaches the row's line.

use std::collections::BTreeSet;

use figcraft_color::{Color, Paint};
use figcraft_doc::{
    AutoLayout, BoardItem, Constraints, Document, HConstraint, LayoutMode, Node, NodeId, NodeKind, Sizing, StrokeAlign, TABLE_CELL_PAD as CELL_PAD,
    TABLE_GRID as GRID, TABLE_HEADER as HEADER, TABLE_LINE_W as LINE_W, TABLE_MIN_CELL, TextAlignH, VConstraint,
};
use figcraft_geom::{Affine, Point};
use serde_json::{Value, json};

use crate::board::{INK, add_text, require};
use crate::cmd::CommandSpec;
use crate::params::{get, id, num, num_or, opt_index, req_string};
use crate::tools::{Gesture, PointerEvent, ToolId, within_slop};
use crate::{EngineError, Result, Session, bad, spec, textedit};

/// The most rows and columns a table has.
pub const MAX_ROWS: usize = 50;
pub const MAX_COLUMNS: usize = 20;
/// A new column's width, and a cell's height before its text is measured.
const CELL_W: f64 = 160.0;
const CELL_H: f64 = TABLE_MIN_CELL;
/// The least a cell is wide or tall (FigJam's is about 52).
pub(crate) const MIN_CELL: f64 = TABLE_MIN_CELL;
/// The most a resize may ask one row to be tall or one column to be wide.
const MAX_CELL: f64 = 100_000.0;
/// How near a column or row border (screen pixels) a press takes it.
const BORDER_PX: f64 = 4.0;
const TEXT_SIZE: f64 = 14.0;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "board.table",
            "Table",
            "{rows?, columns? (default 3 × 3, or the size of `cells`; at most 50 × 20), cells? ([[text…]…] row by row), x?, y? (its top-left on the page; default centred in the view)} → {id, rows, columns, cells: [[text id…]…]}",
            true,
            table_cmd
        ),
        spec!(
            "board.tableEdit",
            "Edit table",
            "{id? (a table or a layer in one; default the selection), action: addRow|addColumn|removeRow|removeColumn|resizeColumn|resizeRow, index? (where the new one goes, which one goes or which one is sized; default the last), size? (resizeColumn: the column's width, and the table grows or shrinks with it; resizeRow: the row's least height, and it still grows with its text)} → {id, rows, columns, cells}",
            true,
            edit_cmd
        ),
    ]
}

/// Cells copied from a spreadsheet, as `board.table`'s `cells`: the clipboard holds them as text,
/// a row per line and a tab between cells, a cell holding a tab, a line break or a quote quoted
/// (`""` for a quote). At most [`MAX_ROWS`] × [`MAX_COLUMNS`] are kept; the flag says whether
/// there were more. `None` for text without a tab, or with one cell per row (other text: it
/// pastes as text).
pub fn spreadsheet_cells(text: &str) -> Option<(Vec<Vec<String>>, bool)> {
    if !text.contains('\t') {
        return None;
    }
    // A spreadsheet ends its copy with a line break: no empty row after the last, nor a line break
    // in a last cell whose quote is never closed.
    let text = text.strip_suffix("\r\n").or_else(|| text.strip_suffix(['\n', '\r'])).unwrap_or(text);
    let (cells, more, multiple_columns) = delimited_cells(text, '\t').ok()?;
    multiple_columns.then_some((cells, more))
}

/// Keep only cells that fit in a board table, even while reading a wide row.
/// The last flag detects spreadsheet clipboard data even beyond the retained rows.
fn delimited_cells(text: &str, separator: char) -> Result<(Vec<Vec<String>>, bool, bool)> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let (mut quoted, mut closed_quote, mut cell_start, mut row_ended) = (false, false, true, false);
    let (mut more, mut multiple_columns) = (false, false);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let keep = rows.len() < MAX_ROWS && row.len() < MAX_COLUMNS;
        more |= !keep;
        row_ended = false;
        if quoted {
            if c == '"' && chars.next_if_eq(&'"').is_none() {
                quoted = false;
                closed_quote = true;
                continue;
            }
            if keep {
                cell.push(c);
            }
        } else if c == separator || matches!(c, '\r' | '\n') {
            if keep {
                row.push(std::mem::take(&mut cell));
            }
            if c == separator {
                multiple_columns = true;
            } else {
                if c == '\r' {
                    chars.next_if_eq(&'\n');
                }
                if rows.len() < MAX_ROWS {
                    rows.push(std::mem::take(&mut row));
                }
                row_ended = true;
            }
            cell_start = true;
            closed_quote = false;
        } else {
            if c == '"' && cell_start {
                quoted = true;
            } else if separator == ',' && (closed_quote || c == '"') {
                return Err(bad("file.import", "unexpected text or quote in CSV field"));
            } else if keep {
                cell.push(c);
            }
            cell_start = false;
        }
    }
    if quoted && separator == ',' {
        return Err(bad("file.import", "unterminated quoted CSV field"));
    }
    // Pasted text has its final line break stripped already: a line break left there is an empty row.
    if !row_ended || separator == '\t' {
        if rows.len() < MAX_ROWS && row.len() < MAX_COLUMNS {
            row.push(cell);
            rows.push(row);
        } else {
            more = true;
            if rows.len() < MAX_ROWS {
                rows.push(row);
            }
        }
    }
    Ok((rows, more, multiple_columns))
}

/// The largest CSV file `file.import` reads (checked before it is read or decoded).
pub const MAX_CSV_BYTES: u64 = 4 << 20;
/// The most characters one imported CSV cell may hold.
pub const MAX_CSV_CELL_CHARS: usize = 10_000;

/// The note a CSV import gives when it kept only the first [`MAX_ROWS`] × [`MAX_COLUMNS`] cells.
pub fn csv_truncated_note() -> String {
    format!("Only the first {MAX_ROWS} rows and {MAX_COLUMNS} columns were imported.")
}

pub(crate) fn import_csv(s: &mut Session, bytes: &[u8], p: &Value) -> Result<Value> {
    require(s, "file.import")?;
    if bytes.len() as u64 > MAX_CSV_BYTES {
        return Err(csv_too_large());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| bad("file.import", "CSV must be UTF-8 text"))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if text.is_empty() {
        return Err(bad("file.import", "the CSV file is empty"));
    }
    let (cells, more, _) = delimited_cells(text, ',')?;
    if cells.iter().flatten().any(|c| c.chars().nth(MAX_CSV_CELL_CHARS).is_some()) {
        return Err(bad("file.import", format!("a CSV cell is longer than {MAX_CSV_CELL_CHARS} characters")));
    }
    let mut out = build_table(s, &json!({"x": p["x"], "y": p["y"]}), &cells, "file.import")?;
    if more {
        out["warnings"] = json!([csv_truncated_note()]);
    }
    Ok(out)
}

/// The header of a CSV of stickies: a row per sticky under it.
pub const STICKY_CSV_HEADER: [&str; 4] = ["Text", "Color", "Author", "Stamps"];

/// What `ids` export as CSV: the cells of the one table they are or are in, or a row per sticky
/// among them (and inside the sections, stacks, groups and frames among them) under
/// [`STICKY_CSV_HEADER`], in layer order. `Err` says what to select instead.
pub fn csv_rows(doc: &Document, ids: &[NodeId]) -> std::result::Result<Vec<Vec<String>>, &'static str> {
    let mut tables: Vec<NodeId> = ids.iter().filter_map(|i| table_of(doc, *i)).collect();
    tables.sort_unstable();
    tables.dedup();
    let mut stickies = Vec::new();
    let mut stack: Vec<NodeId> = crate::cmd::edit::z_sorted(doc, ids).into_iter().rev().collect();
    // A layer named twice, or named with a group it is in, gives one row.
    let mut seen = BTreeSet::new();
    while let Some(id) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        let Some(n) = doc.node(id) else { continue };
        match &n.board {
            Some(BoardItem::Sticky { .. }) => stickies.push(id),
            // A table's cells are never stickies.
            Some(BoardItem::Table) => {}
            _ => stack.extend(n.children.iter().rev().copied()),
        }
    }
    let text = |id: NodeId| {
        let t = doc
            .node(id)
            .and_then(|n| n.children.iter().find_map(|c| doc.node(*c).and_then(|k| if let NodeKind::Text(t) = &k.kind { Some(t) } else { None })));
        t.map(|t| t.characters.clone()).unwrap_or_default()
    };
    match (tables.as_slice(), stickies.is_empty()) {
        ([table], true) => Ok(parts(doc, *table).0.iter().map(|r| cells(doc, *r).into_iter().map(text).collect()).collect()),
        ([], false) => {
            let mut stamps = std::collections::HashMap::<NodeId, usize>::new();
            for n in doc.nodes() {
                if let Some(BoardItem::Stamp { on: Some(on), .. }) = &n.board {
                    *stamps.entry(*on).or_default() += 1;
                }
            }
            let mut rows = vec![STICKY_CSV_HEADER.iter().map(|h| h.to_string()).collect::<Vec<_>>()];
            for id in stickies {
                let Some(n) = doc.node(id) else { continue };
                let note = crate::board::text_of(doc, id)
                    .and_then(|t| doc.node(t))
                    .and_then(|t| if let NodeKind::Text(t) = &t.kind { Some(t.characters.clone()) } else { None });
                let color = n.fills.iter().rev().find_map(|f| f.solid_color()).map(|c| {
                    let hex = c.with_alpha(1.0).to_hex();
                    figcraft_doc::BOARD_COLORS
                        .iter()
                        .find(|(_, b)| b.to_hex() == hex)
                        .map_or_else(|| format!("#{hex}"), |(name, _)| (*name).to_string())
                });
                let author = n.board.as_ref().map_or("", BoardItem::author);
                rows.push(vec![
                    note.unwrap_or_default(),
                    color.unwrap_or_default(),
                    author.to_string(),
                    stamps.get(&id).copied().unwrap_or(0).to_string(),
                ]);
            }
            Ok(rows)
        }
        _ => Err("select one table, or stickies"),
    }
}

/// `rows` as CSV text (RFC 4180): fields separated by commas, a CRLF after each row, and a field
/// holding a comma, a quote or a line break in quotes, a quote in it doubled. A row of one empty
/// field is written as an empty line, which [`import_csv`] reads back as that row. A field that
/// starts with U+FEFF is quoted too, so the first one isn't read back as a byte order mark.
pub fn csv_text(rows: &[Vec<String>]) -> String {
    let mut out = String::new();
    for row in rows {
        for (i, field) in row.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            if field.contains([',', '"', '\r', '\n']) || field.starts_with('\u{feff}') {
                out.push('"');
                out.push_str(&field.replace('"', "\"\""));
                out.push('"');
            } else {
                out.push_str(field);
            }
        }
        out.push_str("\r\n");
    }
    out
}

/// What an exported CSV of `rows`, `bytes` long, holds that [`import_csv`] can't read back in
/// full: one note per limit it passes (the file itself keeps everything).
pub fn csv_import_limits(rows: &[Vec<String>], bytes: usize) -> Vec<String> {
    let mut notes = Vec::new();
    if bytes as u64 > MAX_CSV_BYTES {
        notes.push(format!("The file is larger than {} MiB: the CSV import refuses it.", MAX_CSV_BYTES >> 20));
    }
    // The import measures only the cells it keeps: a long cell past them is cut, not refused.
    let kept = rows.iter().take(MAX_ROWS).flat_map(|r| r.iter().take(MAX_COLUMNS));
    if kept.into_iter().any(|c| c.chars().nth(MAX_CSV_CELL_CHARS).is_some()) {
        notes.push(format!("A cell is longer than {MAX_CSV_CELL_CHARS} characters: the CSV import refuses the file."));
    }
    if rows.len() > MAX_ROWS || rows.iter().any(|r| r.len() > MAX_COLUMNS) {
        notes.push(format!("The file has {} rows: the CSV import keeps only the first {MAX_ROWS} rows and {MAX_COLUMNS} columns.", rows.len()));
    }
    notes
}

/// The error for a CSV file larger than [`MAX_CSV_BYTES`].
pub(crate) fn csv_too_large() -> EngineError {
    bad("file.import", format!("the CSV file is larger than {} MiB", MAX_CSV_BYTES >> 20))
}

/// A count from 1 to `max` (`default` when missing).
fn count(cmd: &str, p: &Value, key: &str, default: usize, max: usize) -> Result<usize> {
    match num(p, key) {
        None if get(p, key).is_none() => Ok(default),
        Some(v) if v.fract() == 0.0 && (1.0..=max as f64).contains(&v) => Ok(v as usize),
        _ => Err(bad(cmd, format!("`{key}` is a whole number from 1 to {max}"))),
    }
}

/// A frame for the table at `index` in `parent`, made by `f`.
fn frame(doc: &mut Document, parent: NodeId, index: Option<usize>, name: &str, size: (f64, f64), f: impl FnOnce(&mut Node)) -> Result<NodeId> {
    let id = doc.alloc_id();
    let mut n = Node::new(id, NodeKind::Frame, name, size.0, size.1);
    n.fills.clear();
    n.clip = false;
    f(&mut n);
    doc.insert(n, parent, index)?;
    Ok(id)
}

fn make_cell(doc: &mut Document, row: NodeId, index: Option<usize>, width: f64, text: &str) -> Result<NodeId> {
    let cell = frame(doc, row, index, "Cell", (width, CELL_H), |n| {
        n.layout = Some(AutoLayout { mode: LayoutMode::Vertical, gap: 0.0, padding: CELL_PAD, ..AutoLayout::default() });
        n.child_layout.sizing_h = Sizing::Fixed;
        n.child_layout.sizing_v = Sizing::Hug;
        n.child_layout.min_h = Some(CELL_H);
        n.child_layout.min_w = Some(MIN_CELL);
    })?;
    add_cell_text(doc, cell, width, text)?;
    Ok(cell)
}

/// Cell `cell`'s text layer of `text`, `width` being the cell's.
fn add_cell_text(doc: &mut Document, cell: NodeId, width: f64, text: &str) -> Result<NodeId> {
    add_text(doc, cell, text, TEXT_SIZE, INK, TextAlignH::Left, (width - CELL_PAD[1] - CELL_PAD[3]).max(1.0))
}

/// A row of `texts` in columns of `widths` (as many).
fn make_row(doc: &mut Document, table: NodeId, index: Option<usize>, widths: &[f64], texts: &[&str]) -> Result<NodeId> {
    let row = frame(doc, table, index, "Row", (widths.iter().sum(), CELL_H), |n| {
        n.layout = Some(AutoLayout { mode: LayoutMode::Horizontal, gap: 0.0, padding: [0.0; 4], ..AutoLayout::default() });
        n.child_layout.sizing_h = Sizing::Hug;
        n.child_layout.sizing_v = Sizing::Hug;
        n.stroke.weight = LINE_W;
        n.stroke.align = StrokeAlign::Inside;
        n.stroke.sides = Some([0.0, 0.0, LINE_W, 0.0]);
    })?;
    for (w, t) in widths.iter().zip(texts) {
        make_cell(doc, row, None, *w, t)?;
    }
    Ok(row)
}

/// A table of `texts` (rows of cell texts, all as long) at `at` on `parent`.
pub(crate) fn make_table(doc: &mut Document, parent: NodeId, at: (f64, f64), texts: &[Vec<&str>]) -> Result<NodeId> {
    let columns = texts.first().map_or(1, Vec::len).max(1);
    let w = CELL_W * columns as f64;
    let table = frame(doc, parent, None, "Table", (w, CELL_H * texts.len() as f64), |n| {
        n.transform = Affine::translate(at);
        n.fills = vec![Paint::solid(Color::WHITE)];
        n.strokes = vec![Paint::solid(GRID)];
        n.stroke.weight = LINE_W;
        n.stroke.align = StrokeAlign::Inside;
        n.corners.radii = [4.0; 4];
        n.clip = true;
        // The outline draws over the rows' edges rather than taking room from them.
        n.layout = Some(AutoLayout { mode: LayoutMode::Vertical, gap: 0.0, padding: [0.0; 4], strokes_included: false, ..AutoLayout::default() });
        n.child_layout.sizing_h = Sizing::Hug;
        n.child_layout.sizing_v = Sizing::Hug;
        n.board = Some(BoardItem::Table);
    })?;
    let widths = vec![CELL_W; columns];
    for row in texts {
        make_row(doc, table, None, &widths, row)?;
    }
    restyle(doc, table)?;
    Ok(table)
}

/// Table `table`'s rows (its laid-out children) and column lines (the others).
fn parts(doc: &Document, table: NodeId) -> (Vec<NodeId>, Vec<NodeId>) {
    let kids = doc.node(table).map(|n| n.children.clone()).unwrap_or_default();
    kids.into_iter().partition(|c| doc.node(*c).is_some_and(|n| !n.child_layout.absolute))
}

fn cells(doc: &Document, row: NodeId) -> Vec<NodeId> {
    doc.node(row).map(|n| n.children.clone()).unwrap_or_default()
}

/// The first row tinted, a line under every row but the last, and the column lines over it all.
fn restyle(doc: &mut Document, table: NodeId) -> Result<()> {
    let (rows, lines) = parts(doc, table);
    for l in lines {
        doc.remove(l)?;
    }
    let last = rows.len().saturating_sub(1);
    for (i, r) in rows.iter().enumerate() {
        let n = doc.get_mut(*r)?;
        n.fills = if i == 0 { vec![Paint::solid(HEADER)] } else { Vec::new() };
        n.strokes = if i < last { vec![Paint::solid(GRID)] } else { Vec::new() };
    }
    let columns = rows.first().map_or(0, |r| cells(doc, *r).len());
    let h = doc.get(table)?.height;
    for _ in 1..columns {
        let id = doc.alloc_id();
        let mut n = Node::new(id, NodeKind::Rectangle, "Column line", LINE_W, h);
        n.fills = vec![Paint::solid(GRID)];
        n.child_layout.absolute = true;
        n.locked = true;
        doc.insert(n, table, None)?;
    }
    place_lines(doc, table);
    Ok(())
}

/// Each column's width, from the first of `rows` (as laid out, so equal shares in a table saved
/// before columns had widths).
fn column_widths(doc: &Document, rows: &[NodeId]) -> Vec<f64> {
    rows.first().map_or_else(Vec::new, |r| cells(doc, *r).iter().filter_map(|c| doc.node(*c)).map(|n| n.width).collect())
}

/// The column lines on the borders between the columns. They stay put when the table's size
/// changes: only the columns' widths move them.
fn place_lines(doc: &mut Document, table: NodeId) {
    let (rows, lines) = parts(doc, table);
    let mut x = 0.0;
    for (line, w) in lines.into_iter().zip(column_widths(doc, &rows)) {
        x += w;
        if let Some(n) = doc.node_mut(line) {
            n.transform = Affine::translate((x - LINE_W / 2.0, 0.0));
            n.constraints = Constraints { horizontal: HConstraint::Left, vertical: VConstraint::TopBottom };
        }
    }
}

/// `table`'s columns at `widths` (each kept from [`MIN_CELL`] to [`MAX_CELL`]): every cell fixed at
/// its column's width, and the rows and the table hugging them.
fn set_columns(doc: &mut Document, table: NodeId, widths: &[f64]) {
    let widths: Vec<f64> = widths.iter().map(|w| if w.is_nan() { MIN_CELL } else { w.clamp(MIN_CELL, MAX_CELL) }).collect();
    let total: f64 = widths.iter().sum();
    let (rows, _) = parts(doc, table);
    for row in rows {
        for (cell, w) in cells(doc, row).into_iter().zip(&widths) {
            if let Some(c) = doc.node_mut(cell) {
                c.width = *w;
                c.child_layout.sizing_h = Sizing::Fixed;
            }
        }
        if let Some(r) = doc.node_mut(row) {
            r.width = total;
            r.child_layout.sizing_h = Sizing::Hug;
        }
    }
    if let Some(t) = doc.node_mut(table) {
        t.width = total;
        t.child_layout.sizing_h = Sizing::Hug;
    }
    place_lines(doc, table);
}

/// `table` with column `index` `size` wide; the table grows or shrinks with it.
fn resize_column(doc: &mut Document, table: NodeId, index: usize, size: f64) -> Result<()> {
    let mut widths = column_widths(doc, &parts(doc, table).0);
    *widths.get_mut(index).ok_or_else(|| bad("board.tableEdit", "`index` isn't a column of the table"))? = size;
    set_columns(doc, table, &widths);
    Ok(())
}

/// Each row's height (the line under it included).
fn row_heights(doc: &Document, rows: &[NodeId]) -> Vec<f64> {
    rows.iter().filter_map(|r| doc.node(*r)).map(|n| n.height).collect()
}

/// `table` with row `index` at least `size` tall (the line under it included); it still grows with
/// its text.
fn resize_row(doc: &mut Document, table: NodeId, index: usize, size: f64) -> Result<()> {
    let row = *parts(doc, table).0.get(index).ok_or_else(|| bad("board.tableEdit", "`index` isn't a row of the table"))?;
    let line = if doc.get(row)?.strokes.is_empty() { 0.0 } else { LINE_W };
    let min_h = (size - line).clamp(MIN_CELL, MAX_CELL);
    for cell in cells(doc, row) {
        doc.get_mut(cell)?.child_layout.min_h = Some(min_h);
    }
    Ok(())
}

/// Each cell's text layer, row by row (null for a cell without one).
fn cell_texts(doc: &Document, table: NodeId) -> Value {
    let text = |cell: NodeId| {
        doc.node(cell).and_then(|n| n.children.iter().copied().find(|c| doc.node(*c).is_some_and(|k| matches!(k.kind, NodeKind::Text(_)))))
    };
    let (rows, _) = parts(doc, table);
    Value::Array(rows.iter().map(|r| Value::Array(cells(doc, *r).into_iter().map(|c| json!(text(c))).collect())).collect())
}

fn answer(doc: &Document, table: NodeId) -> Value {
    let (rows, _) = parts(doc, table);
    let columns = rows.first().map_or(0, |r| cells(doc, *r).len());
    json!({"id": table, "rows": rows.len(), "columns": columns, "cells": cell_texts(doc, table)})
}

fn table_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "board.table";
    require(s, cmd)?;
    let given: Vec<Vec<String>> = match get(p, "cells") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(rows)) => rows
            .iter()
            .map(|r| match r {
                Value::Array(c) => c.iter().map(|t| t.as_str().map(str::to_string).ok_or_else(|| bad(cmd, "`cells` holds text"))).collect(),
                _ => Err(bad(cmd, "`cells` is a list of rows, each a list of texts")),
            })
            .collect::<Result<_>>()?,
        Some(_) => return Err(bad(cmd, "`cells` is a list of rows, each a list of texts")),
    };
    build_table(s, p, &given, cmd)
}

fn build_table(s: &mut Session, p: &Value, given: &[Vec<String>], cmd: &str) -> Result<Value> {
    let widest = given.iter().map(Vec::len).max().unwrap_or(0);
    let rows = count(cmd, p, "rows", if given.is_empty() { 3 } else { given.len() }, MAX_ROWS)?;
    let columns = count(cmd, p, "columns", if widest == 0 { 3 } else { widest }, MAX_COLUMNS)?;
    if given.len() > rows || widest > columns {
        return Err(bad(cmd, format!("`cells` doesn't fit in {rows} × {columns}")));
    }
    let texts: Vec<Vec<&str>> =
        (0..rows).map(|r| (0..columns).map(|c| given.get(r).and_then(|row| row.get(c)).map_or("", String::as_str)).collect()).collect();
    let (w, h) = (CELL_W * columns as f64, CELL_H * rows as f64);
    let view = &s.ds()?.view;
    let at = (num_or(p, "x", view.cx - w / 2.0), num_or(p, "y", view.cy - h / 2.0));
    if !(at.0.is_finite() && at.1.is_finite()) {
        return Err(bad(cmd, "`x` and `y` are finite numbers"));
    }
    let page = s.page()?;
    let doc = s.doc_mut()?;
    let table = make_table(doc, page, at, &texts)?;
    let out = answer(doc, table);
    s.set_selection(vec![table]);
    Ok(out)
}

/// A table resized (the resize leaves it at a fixed width or height): the change goes into its
/// columns and rows, as in the reference, and the table hugs them again. A side edge (or a width set by
/// command) grows or shrinks the last column, a bottom or top edge (or a height) the last row; a
/// drag that changed both axes shares the change equally over every column and row. A column or
/// row never gets smaller than [`MIN_CELL`], nor a row than its text (the table hugs it). A table
/// already hugging (a peer's synced edit, a second pass) is left alone, so the change is made once.
pub(crate) fn settle_resize(doc: &mut Document, before: &Document, touched: &BTreeSet<NodeId>) {
    let tables: BTreeSet<NodeId> = touched.iter().filter_map(|id| table_of(doc, *id)).collect();
    for table in tables {
        let (Some(now), Some(was)) = (doc.node(table), before.node(table)) else { continue };
        let (dw, dh) = (now.width - was.width, now.height - was.height);
        // A NaN size is a change too: it gets a real size back.
        let changed = |d: f64| d.is_nan() || d.abs() > 1e-6;
        let both = dw.is_finite() && dh.is_finite() && changed(dw) && changed(dh);
        let (wide, tall) = (now.child_layout.sizing_h == Sizing::Fixed && changed(dw), now.child_layout.sizing_v == Sizing::Fixed);
        if wide {
            settle_width(doc, before, table, dw, both);
        }
        if tall {
            settle_height(doc, before, table, dh, both);
        }
    }
}

/// [`settle_resize`]'s width change `dw`: into the last column, or shared by all of them (`both`).
fn settle_width(doc: &mut Document, before: &Document, table: NodeId, dw: f64, both: bool) {
    let (rows, _) = parts(doc, table);
    let mut widths = column_widths(before, &parts(before, table).0);
    if widths.len() != rows.first().map_or(0, |r| cells(doc, *r).len()) {
        widths = column_widths(doc, &rows);
    }
    if dw.is_finite() && !widths.is_empty() {
        if both {
            let share = dw / widths.len() as f64;
            widths.iter_mut().for_each(|w| *w += share);
        } else if let Some(last) = widths.last_mut() {
            *last += dw;
        }
    }
    set_columns(doc, table, &widths);
}

/// [`settle_resize`]'s height change `dh`: into the last row, or shared by all of them (`both`).
fn settle_height(doc: &mut Document, before: &Document, table: NodeId, dh: f64, both: bool) {
    let (rows, _) = parts(doc, table);
    if dh.is_finite() && dh.abs() > 1e-6 && !rows.is_empty() {
        let targets: Vec<NodeId> = if both { rows.clone() } else { rows.last().copied().into_iter().collect() };
        let share = dh / targets.len() as f64;
        for row in targets {
            let base = row_content(before, row).or_else(|| row_content(doc, row)).unwrap_or(CELL_H);
            let min_h = (base + share).clamp(MIN_CELL, MAX_CELL);
            for cell in cells(doc, row) {
                if let Some(c) = doc.node_mut(cell) {
                    c.child_layout.min_h = Some(min_h);
                }
            }
        }
    }
    if let Some(t) = doc.node_mut(table) {
        t.child_layout.sizing_v = Sizing::Hug;
    }
}

/// How tall a row's cells are: the row's height less the line under it.
fn row_content(doc: &Document, row: NodeId) -> Option<f64> {
    cells(doc, row).into_iter().filter_map(|c| doc.node(c).map(|n| n.height)).reduce(f64::max)
}

/// The table `id` is or is in.
fn table_of(doc: &Document, id: NodeId) -> Option<NodeId> {
    std::iter::once(id).chain(doc.ancestors(id)).find(|a| doc.node(*a).is_some_and(|n| n.board == Some(BoardItem::Table)))
}

fn edit_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "board.tableEdit";
    require(s, cmd)?;
    let target = id(p, "id").or_else(|| s.selection().first().copied()).ok_or_else(|| EngineError::Disabled(cmd.into(), "select a table".into()))?;
    let doc = s.doc()?;
    doc.get(target)?;
    let table = table_of(doc, target).ok_or_else(|| bad(cmd, "that isn't a table"))?;
    let action = req_string(cmd, p, "action")?;
    let index = opt_index(cmd, p, "index")?;
    let (rows, _) = parts(doc, table);
    let columns = rows.first().map_or(0, |r| cells(doc, *r).len()).max(1);
    // Kept through the edit: a table saved with equal shares gets them as its widths.
    let mut widths = column_widths(doc, &rows);
    let doc = s.doc_mut()?;
    // `n` things: `index` (default `last`) must be at most `end`.
    let at = |end: usize, last: usize| match index {
        Some(i) if i > end => Err(bad(cmd, format!("`index` is from 0 to {end}"))),
        Some(i) => Ok(i),
        None => Ok(last),
    };
    match action.as_str() {
        "addRow" => {
            if rows.len() >= MAX_ROWS {
                return Err(bad(cmd, format!("a table has at most {MAX_ROWS} rows")));
            }
            let i = at(rows.len(), rows.len())?;
            // Rows come before the column lines among the table's layers.
            let child = rows.get(i).or(rows.last()).and_then(|r| doc.node(table).and_then(|t| t.children.iter().position(|c| c == r)));
            let child = child.map(|c| if i >= rows.len() { c + 1 } else { c });
            make_row(doc, table, child, &widths, &vec![""; widths.len()])?;
        }
        "removeRow" => {
            if rows.len() <= 1 {
                return Err(bad(cmd, "a table keeps at least one row"));
            }
            let i = at(rows.len() - 1, rows.len() - 1)?;
            if let Some(r) = rows.get(i) {
                doc.remove(*r)?;
            }
        }
        "addColumn" => {
            if columns >= MAX_COLUMNS {
                return Err(bad(cmd, format!("a table has at most {MAX_COLUMNS} columns")));
            }
            let i = at(columns, columns)?;
            for r in &rows {
                make_cell(doc, *r, Some(i), CELL_W, "")?;
            }
            widths.insert(i.min(widths.len()), CELL_W);
        }
        "removeColumn" => {
            if columns <= 1 {
                return Err(bad(cmd, "a table keeps at least one column"));
            }
            let i = at(columns - 1, columns - 1)?;
            for r in &rows {
                if let Some(c) = cells(doc, *r).get(i) {
                    doc.remove(*c)?;
                }
            }
            if i < widths.len() {
                widths.remove(i);
            }
        }
        "resizeColumn" => {
            let i = at(columns - 1, columns - 1)?;
            let size = num(p, "size").filter(|v| v.is_finite()).ok_or_else(|| bad(cmd, "`size` is the column's width, a number"))?;
            *widths.get_mut(i).ok_or_else(|| bad(cmd, "`index` isn't a column of the table"))? = size;
        }
        "resizeRow" => {
            let i = at(rows.len().saturating_sub(1), rows.len().saturating_sub(1))?;
            let size = num(p, "size").filter(|v| v.is_finite()).ok_or_else(|| bad(cmd, "`size` is the row's height, a number"))?;
            resize_row(doc, table, i, size)?;
        }
        other => {
            return Err(bad(cmd, format!("`action` is addRow, addColumn, removeRow, removeColumn, resizeColumn or resizeRow, not `{other}`")));
        }
    }
    set_columns(doc, table, &widths);
    restyle(doc, table)?;
    let out = answer(doc, table);
    s.set_selection(vec![table]);
    Ok(out)
}

/// The border between two columns or two rows of the selected table under the pointer: a drag
/// from it sizes the column on its left or the row above it (the table's own edges are its resize
/// handles).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Border {
    table: NodeId,
    pub column: bool,
    index: usize,
    /// The column's width or the row's height at the press, and the press along that axis.
    size: f64,
    at: f64,
}

/// `p` along the table's own axis for a column (x) or a row (y).
fn along(doc: &Document, table: NodeId, column: bool, p: Point) -> f64 {
    let q = across(doc, table, p);
    if column { q.x } else { q.y }
}

/// The index and size among `sizes` laid end to end from 0, but the last, whose end is within
/// `tol` of `v`.
fn border_of(sizes: &[f64], v: f64, tol: f64) -> Option<(usize, f64)> {
    let mut end = 0.0;
    sizes.iter().take(sizes.len().saturating_sub(1)).enumerate().find_map(|(i, s)| {
        end += s;
        ((end - v).abs() <= tol).then_some((i, *s))
    })
}

/// The index among `sizes` laid end to end from 0 that `v` falls in.
fn slot_of(sizes: &[f64], v: f64) -> Option<usize> {
    let mut end = 0.0;
    sizes.iter().position(|s| {
        end += s;
        v >= 0.0 && v < end
    })
}

/// `p` in `table`'s own space, from its top-left corner.
fn across(doc: &Document, table: NodeId, p: Point) -> Point {
    doc.world_transform(table).inverse() * p
}

/// The [`Border`] under `p` at `zoom`, when the selection is one table. On a table that isn't
/// selected, a drag moves it, as in the reference.
pub(crate) fn border_at(doc: &Document, sel: &[NodeId], p: Point, zoom: f64) -> Option<Border> {
    let [table] = *sel else { return None };
    let n = doc.node(table).filter(|n| n.board == Some(BoardItem::Table))?;
    let q = across(doc, table, p);
    let tol = BORDER_PX / zoom.max(1e-6);
    let rows = parts(doc, table).0;
    let column = (-tol..=n.height + tol).contains(&q.y).then(|| border_of(&column_widths(doc, &rows), q.x, tol)).flatten();
    let row = || (-tol..=n.width + tol).contains(&q.x).then(|| border_of(&row_heights(doc, &rows), q.y, tol)).flatten();
    let found = |column: bool, (index, size): (usize, f64)| Border { table, column, index, size, at: if column { q.x } else { q.y } };
    column.map(|c| found(true, c)).or_else(|| row().map(|r| found(false, r)))
}

/// The size `b` drags to with the pointer at `p`.
fn dragged(doc: &Document, b: Border, p: Point) -> f64 {
    b.size + along(doc, b.table, b.column, p) - b.at
}

impl Session {
    /// A press on a column or row border: the table shows as it will be while it is dragged.
    pub(crate) fn table_border_down(&mut self, b: Border, start: Point) -> Result<()> {
        self.begin_interaction(if b.column { "Resize column" } else { "Resize row" })?;
        self.tool.gesture = Gesture::TableBorder(b, start);
        Ok(())
    }

    /// The border dragged.
    pub(crate) fn table_border_drag(&mut self, ev: &PointerEvent, b: Border, start: Point) {
        self.tool.gesture = Gesture::TableBorder(b, start);
        let _ = self.preview(|d, _| {
            let size = dragged(d, b, ev.p());
            if b.column { resize_column(d, b.table, b.index, size) } else { resize_row(d, b.table, b.index, size) }
        });
        if let Ok(ds) = self.ds_mut() {
            ds.revision += 1;
        }
    }

    /// The border let go: `board.tableEdit`, one undo step. A click changes nothing.
    pub(crate) fn table_border_up(&mut self, ev: &PointerEvent, b: Border, start: Point) -> Result<()> {
        self.cancel_interaction()?;
        if within_slop(ev, start) {
            return Ok(());
        }
        let size = dragged(self.doc()?, b, ev.p());
        let action = if b.column { "resizeColumn" } else { "resizeRow" };
        self.execute("board.tableEdit", &json!({"id": b.table, "action": action, "index": b.index, "size": size}))?;
        Ok(())
    }

    /// A press with the Move tool: a click that follows on the selected table picks a cell (with
    /// Shift the range from the anchor cell to it, with Cmd/Ctrl one cell more or less). True for
    /// a Shift or Cmd/Ctrl press on a cell of the selected table: it picks cells, so it must not
    /// change the selection.
    pub(crate) fn table_press(&mut self, sel: &[NodeId], ev: &PointerEvent) -> bool {
        let table = self.doc().ok().and_then(|d| match sel {
            [t] => table_of(d, *t).filter(|found| found == t),
            _ => None,
        });
        let how = if ev.shift {
            Pick::Range
        } else if ev.cmd {
            Pick::Toggle
        } else {
            Pick::One
        };
        // A modified press on anything but a cell (a layer above the table, a line) selects as usual.
        let picks = how != Pick::One && self.on_selected_tables_cell(ev);
        self.tool.table_press = table.filter(|_| how == Pick::One || picks).map(|_| (ev.p(), how));
        if table.is_none() {
            self.tool.table_pick = TablePick::default();
        }
        picks
    }

    /// Whether `ev` is on a cell of the selected table, with no other layer above it there (hit as
    /// the press selects: Cmd/Ctrl deep, so Shift on an unfilled frame over the table still hits it).
    fn on_selected_tables_cell(&self, ev: &PointerEvent) -> bool {
        let Ok(ds) = self.ds() else { return false };
        let (doc, [t]) = (&ds.doc, ds.selection.as_slice()) else { return false };
        table_of(doc, *t) == Some(*t)
            && cell_at(doc, *t, ev.p()).is_some()
            && self.hit_pick(doc, ds.page, ev.p(), ev.tol() * 2.0, ev.cmd).is_none_or(|h| h == *t || doc.is_ancestor(*t, h))
    }

    /// The release of [`Self::table_press`]: the cell under it is picked, or the range from the
    /// anchor to it, or it is added to or taken out of the picked cells.
    pub(crate) fn table_release(&mut self, ev: &PointerEvent) {
        let Some((_, how)) = self.tool.table_press.take().filter(|(s, _)| within_slop(ev, *s)) else { return };
        let picked = active_cells(self);
        let anchor = self.tool.table_pick.anchor.filter(|a| picked.contains(a));
        let Ok(doc) = self.doc() else { return };
        let Some(table) = self.selection().first().copied().filter(|t| table_of(doc, *t) == Some(*t)) else { return };
        let Some(cell) = cell_at(doc, table, ev.p()) else {
            // A plain click on a line or the table's edge lets the cells go.
            if how == Pick::One {
                self.tool.table_pick = TablePick::default();
            }
            return;
        };
        let pick = match (how, anchor) {
            (Pick::Range, Some(anchor)) => TablePick { cells: range(doc, table, anchor, cell), anchor: Some(anchor) },
            (Pick::Toggle, _) if picked.contains(&cell) => {
                let cells: Vec<NodeId> = picked.into_iter().filter(|c| *c != cell).collect();
                TablePick { anchor: anchor.filter(|a| cells.contains(a)).or_else(|| cells.last().copied()), cells }
            }
            (Pick::Toggle, _) => TablePick { cells: picked.into_iter().chain([cell]).collect(), anchor: Some(cell) },
            _ => TablePick { cells: vec![cell], anchor: Some(cell) },
        };
        self.tool.table_pick = pick;
        if let Ok(ds) = self.ds_mut() {
            ds.revision += 1;
        }
    }

    /// Whether the release at `ev` ends a Shift or Cmd/Ctrl press on a cell of the selected table,
    /// which picks cells (however soon it follows another click).
    pub(crate) fn table_picks_on_release(&self, ev: &PointerEvent) -> bool {
        self.tool.table_press.is_some_and(|(s, how)| how != Pick::One && within_slop(ev, s)) && self.on_selected_tables_cell(ev)
    }

    /// Whether a Shift or Cmd/Ctrl double-click at `ev` on a cell of the selected table came
    /// without its press (a quick click whose press and release arrived together).
    pub(crate) fn table_press_missed(&self, ev: &PointerEvent) -> bool {
        self.tool.table_press.is_none()
            && matches!(self.tool.tool, ToolId::Move | ToolId::Scale)
            && !self.tool.dev_mode
            && (ev.shift || ev.cmd)
            && self.on_selected_tables_cell(ev)
    }

    /// Escape with cells picked in the selected table: they are let go and the table stays
    /// selected. False when none were picked.
    pub(crate) fn table_escape(&mut self) -> bool {
        if active_cells(self).is_empty() {
            return false;
        }
        self.tool.table_pick = TablePick::default();
        if let Ok(ds) = self.ds_mut() {
            ds.revision += 1;
        }
        true
    }
}

/// How a click in the selected table picks: the cell alone, the range from the anchor to it
/// (Shift), or one cell more or less (Cmd/Ctrl).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pick {
    One,
    Range,
    Toggle,
}

/// The cells picked in the selected table, in the order they were picked, and the one a
/// Shift-click range starts from.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct TablePick {
    pub(crate) cells: Vec<NodeId>,
    pub(crate) anchor: Option<NodeId>,
}

/// The cell of `table` under `p`, on the page.
fn cell_at(doc: &Document, table: NodeId, p: Point) -> Option<NodeId> {
    let q = across(doc, table, p);
    let rows = parts(doc, table).0;
    let row = slot_of(&row_heights(doc, &rows), q.y).and_then(|i| rows.get(i).copied())?;
    slot_of(&column_widths(doc, &rows), q.x).and_then(|i| cells(doc, row).get(i).copied())
}

/// The row and column of `cell` in `table`.
fn place(doc: &Document, table: NodeId, cell: NodeId) -> Option<(usize, usize)> {
    parts(doc, table).0.iter().enumerate().find_map(|(r, row)| cells(doc, *row).iter().position(|c| *c == cell).map(|c| (r, c)))
}

/// The cells of `table` in the rectangle with corners `a` and `b`, row by row.
fn range(doc: &Document, table: NodeId, a: NodeId, b: NodeId) -> Vec<NodeId> {
    let (Some((r0, c0)), Some((r1, c1))) = (place(doc, table, a), place(doc, table, b)) else { return vec![b] };
    let rows = parts(doc, table).0;
    let (left, wide) = (c0.min(c1), c0.abs_diff(c1) + 1);
    rows[r0.min(r1)..=r0.max(r1)].iter().flat_map(|row| cells(doc, *row).into_iter().skip(left).take(wide)).collect()
}

/// The cells of the tables `touched` layers are in as tall as their rows: a row hugs its tallest
/// cell, and a cell's colour reaches the row's line. A no-op outside board files.
pub(crate) fn settle_cells(doc: &mut Document, touched: &BTreeSet<NodeId>, m: &dyn figcraft_layout::Measure) {
    if !crate::board::is_board(doc) {
        return;
    }
    let tables: BTreeSet<NodeId> = touched.iter().filter_map(|id| table_of(doc, *id)).collect();
    for table in tables {
        let rows = parts(doc, table).0;
        // Every cell hugs its text again (a cell stretched last time may now be too tall), then
        // its row and the table hug them.
        for row in &rows {
            for c in cells(doc, *row) {
                figcraft_layout::layout_frame(doc, c, m);
            }
            figcraft_layout::layout_frame(doc, *row, m);
        }
        figcraft_layout::layout_frame(doc, table, m);
        for row in rows {
            let Some(tall) = row_content(doc, row) else { continue };
            for c in cells(doc, row) {
                if let Some(n) = doc.node_mut(c).filter(|n| n.height < tall) {
                    n.height = tall;
                }
            }
        }
    }
}

/// The table cell `id` is or is in.
fn cell_of(doc: &Document, id: NodeId) -> Option<NodeId> {
    let in_table = |c: &NodeId| {
        let row = doc.node(*c).and_then(|n| n.parent);
        row.and_then(|r| doc.node(r)).and_then(|r| r.parent).and_then(|t| doc.node(t)).is_some_and(|t| t.board == Some(BoardItem::Table))
    };
    std::iter::once(id).chain(doc.ancestors(id)).find(in_table)
}

/// The cells `ids` name: every cell of a table, and the cell a layer is or is in.
pub(crate) fn cells_of(doc: &Document, ids: &[NodeId]) -> Vec<NodeId> {
    let of = |id: &NodeId| {
        if doc.node(*id).is_some_and(|n| n.board == Some(BoardItem::Table)) {
            parts(doc, *id).0.iter().flat_map(|r| cells(doc, *r)).collect()
        } else {
            cell_of(doc, *id).into_iter().collect::<Vec<_>>()
        }
    };
    ids.iter().flat_map(of).collect()
}

/// The cells the board colours apply to: the ones picked in the selected table, in the order they
/// were picked (none: the table's colours go on every cell).
pub fn active_cells(s: &Session) -> Vec<NodeId> {
    let Ok(ds) = s.ds() else { return Vec::new() };
    let [table] = ds.selection.as_slice() else { return Vec::new() };
    if table_of(&ds.doc, *table) != Some(*table) {
        return Vec::new();
    }
    s.tool.table_pick.cells.iter().copied().filter(|c| ds.doc.is_ancestor(*table, *c) && cell_of(&ds.doc, *c) == Some(*c)).collect()
}

/// A double-click on a table: type in the cell under the pointer (`leaf`). False when it hit no
/// cell (a column line, the table's edge).
pub(crate) fn edit_cell(s: &mut Session, doc: &Document, leaf: NodeId) -> Result<bool> {
    let Some(cell) = cell_of(doc, leaf) else { return Ok(false) };
    type_in(s, cell)?;
    Ok(true)
}

/// Cell `cell`'s text layer.
fn text_in(doc: &Document, cell: NodeId) -> Option<NodeId> {
    cells(doc, cell).into_iter().find(|c| doc.node(*c).is_some_and(|n| matches!(n.kind, NodeKind::Text(_))))
}

/// Typing in cell `cell`'s text, all of it selected. A cell without a text layer (one emptied
/// before emptied cell text was kept) gets a new one, in the typing's undo step.
fn type_in(s: &mut Session, cell: NodeId) -> Result<()> {
    s.begin_interaction("Edit text")?;
    let text = match text_in(s.doc()?, cell) {
        Some(t) => t,
        None => {
            let ds = s.ds_mut()?;
            let before = ds.doc.clone();
            let width = before.get(cell)?.width;
            let doc = ds.doc_mut();
            let t = add_cell_text(doc, cell, width, "")?;
            crate::normalize(doc, &before);
            t
        }
    };
    textedit::begin(s, text, None, false)?;
    textedit::key(s, "SelectAll", false, false, false)
}

/// The table cell whose text text layer `id` is.
pub(crate) fn cell_of_text(doc: &Document, id: NodeId) -> Option<NodeId> {
    let cell = doc.node(id)?.parent?;
    (cell_of(doc, cell) == Some(cell) && text_in(doc, cell) == Some(id)).then_some(cell)
}

/// Tab (Shift+Tab: `back`) while typing in table cell text `text`: typing ends as Escape ends it
/// and goes on in the next (previous) cell in reading order, all of its text selected, from a
/// row's last cell to the next row's first (and back). Tab in the table's last cell adds a row
/// (`board.tableEdit {action: addRow}`, one undo step) and types in its first cell; Shift+Tab in
/// the first cell, or Tab in the last of a table that has the most rows, does nothing. False when
/// `text` isn't a cell's text.
pub(crate) fn tab_cell(s: &mut Session, text: NodeId, back: bool) -> Result<bool> {
    let doc = s.doc()?;
    let Some(cell) = cell_of_text(doc, text) else { return Ok(false) };
    let Some(table) = table_of(doc, cell) else { return Ok(false) };
    let rows = parts(doc, table).0;
    let order: Vec<NodeId> = rows.iter().flat_map(|r| cells(doc, *r)).collect();
    let Some(at) = order.iter().position(|c| *c == cell) else { return Ok(false) };
    let next = if back { at.checked_sub(1) } else { Some(at + 1) }.and_then(|i| order.get(i).copied());
    if next.is_none() && (back || rows.len() >= MAX_ROWS) {
        return Ok(true);
    }
    textedit::end(s)?;
    let next = match next {
        Some(c) => Some(c),
        None => {
            s.execute("board.tableEdit", &json!({"id": table, "action": "addRow"}))?;
            let doc = s.doc()?;
            parts(doc, table).0.last().and_then(|r| cells(doc, *r).first().copied())
        }
    };
    if let Some(c) = next {
        type_in(s, c)?;
    }
    Ok(true)
}
