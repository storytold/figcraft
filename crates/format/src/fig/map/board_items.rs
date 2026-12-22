//! A whiteboard's code blocks, stamps and tables as native board items (#1808). The shared mapper
//! draws each as a frame holding its text; this adapter gives that frame FigCraft's own form for
//! the item (the layers and layout a code block, stamp or table made here has) and a `board` field
//! the REST importer sets on the layer. A record whose mapped layers aren't what the adapter
//! expects keeps them, with a warning, so nothing is lost.

use figcraft_doc::color::Color;
use figcraft_doc::geom::{Affine, BezPath};
use figcraft_doc::{
    CODE_FONT, CODE_FONT_SIZE, CODE_MAX_W, CODE_MIN_H, CODE_MIN_W, CODE_PAD, CODE_PANEL, CODE_RADIUS, CODE_TEXT, CodeLanguage, STAMP_SIZE, Stamp,
    TABLE_CELL_PAD, TABLE_GRID, TABLE_HEADER, TABLE_LINE_W, TABLE_MIN_CELL, VectorNetwork,
};
use serde_json::{Value, json};

use super::{Kv, MAX_TABLE_CELLS, each_tree_layer, layer_origin, origin, translation, uncount, warn};

/// What one record of the file is on a board.
enum Item {
    Code(CodeLanguage),
    Stamp(Stamp),
    Table,
}

/// Make the file's code blocks, stamps and tables native board items. The layers that adds come out
/// of what is left of the import's `max_nodes`: an item whose native form doesn't fit keeps its
/// layers, as does a table in `unsnapped` (its cells couldn't be put on a grid).
pub(super) fn native_board_items(
    msg: &Kv,
    json: &mut Value,
    warnings: &mut Vec<String>,
    max_nodes: usize,
    unsnapped: &std::collections::HashSet<String>,
) {
    let Some(changes) = msg.get("nodeChanges") else { return };
    let mut items = std::collections::HashMap::new();
    let (mut plain, mut unknown_stamps, mut merged) = (0, 0, 0);
    for node in changes.list() {
        let item = match node.get("type").and_then(Kv::str) {
            Some("CODE_BLOCK") => {
                // FigJam's own default language is TypeScript, as FigCraft's is.
                let saved = node.get("codeBlockLanguage").and_then(Kv::str).unwrap_or("TYPESCRIPT");
                Item::Code(CodeLanguage::from_id(saved).unwrap_or_else(|| {
                    plain += 1;
                    CodeLanguage::PlainText
                }))
            }
            Some("STAMP") => match node.get("name").and_then(Kv::str).and_then(stamp_named) {
                Some(stamp) => Item::Stamp(stamp),
                None => {
                    unknown_stamps += 1;
                    continue;
                }
            },
            // FigCraft's tables have no merged cells: a table with any keeps its cells as saved.
            Some("TABLE") if node.get("tableMergedCells").and_then(|m| m.get("entries")).is_some_and(|e| !e.list().is_empty()) => {
                merged += 1;
                continue;
            }
            Some("TABLE") => Item::Table,
            _ => continue,
        };
        if let Some(origin) = node.get("guid").and_then(origin) {
            items.insert(origin, item);
        }
    }
    warn("code blocks in a language FigCraft doesn't highlight show as plain text", plain, warnings);
    warn("stamps FigCraft has no stamp for import as frames with their layers", unknown_stamps, warnings);
    warn("tables with merged cells import as frames with their cells", merged, warnings);
    if items.is_empty() {
        return;
    }
    // Per kind: how many became native, and how many kept their layers.
    let (mut code, mut stamps, mut tables, mut cells, mut over) = ([0; 2], [0; 2], [0; 2], 0, 0);
    let mut room = max_nodes.saturating_sub(super::tree_layer_count(json));
    each_tree_layer(json, &mut |layer| {
        let Some(origin) = layer_origin(layer).map(str::to_owned) else { return };
        let Some(item) = items.get(&origin) else { return };
        if layer["type"] != "FRAME" {
            return;
        }
        // Built on a copy, so a record that can't be made native, or doesn't fit, is left as it was.
        let mut native = layer.clone();
        let (count, n_cells) = match item {
            Item::Code(language) => (&mut code, code_block(&mut native, *language).map(|()| 0)),
            Item::Stamp(stamp) => (&mut stamps, stamp_badge(&mut native, *stamp).map(|()| 0)),
            Item::Table if unsnapped.contains(&origin) => (&mut tables, None),
            Item::Table => (&mut tables, table(&mut native)),
        };
        let Some(n_cells) = n_cells else {
            count[1] += 1;
            return;
        };
        let (was, is) = (layer_count(layer), layer_count(&native));
        if is > was && is - was > room {
            over += 1;
            return;
        }
        room = (room + was).saturating_sub(is);
        *layer = native;
        cells += n_cells;
        count[0] += 1;
    });
    // The shared mapper's notes count only what is still a stand-in frame.
    uncount(warnings, "code block layers import as frames with their text", code[0]);
    uncount(warnings, "stamp layers import as frames with their text", stamps[0]);
    uncount(warnings, "table layers import as frames with their text", tables[0]);
    uncount(warnings, "table cell layers import as frames with their text", cells);
    warn("code blocks whose layers are damaged import as frames with their text", code[1], warnings);
    warn("stamps whose layers are damaged import as frames with their layers", stamps[1], warnings);
    warn("tables whose cells don't fill a grid import as frames with their cells", tables[1], warnings);
    warn("code blocks, stamps and tables past the file's layer limit import as frames with their layers", over, warnings);
}

/// How many layers `layer` is, with everything in it.
pub(super) fn layer_count(layer: &Value) -> usize {
    let (mut count, mut pending) = (0, vec![layer]);
    while let Some(l) = pending.pop() {
        count += 1;
        pending.extend(l.get("children").and_then(Value::as_array).into_iter().flatten());
    }
    count
}

/// FigCraft's stamp a FigJam stamp named `name` is, by its name in any case, spacing or punctuation
/// ("Thumbs up", "thumbsUp", "+1", "Plus one").
fn stamp_named(name: &str) -> Option<Stamp> {
    let key = |s: &str| s.chars().filter(|c| c.is_alphanumeric() || *c == '+').flat_map(char::to_lowercase).collect::<String>();
    let name = key(name);
    if name == "+1" {
        return Some(Stamp::PlusOne);
    }
    Stamp::ALL.into_iter().find(|s| key(s.id()) == name || key(s.label()) == name)
}

/// A layer's size, when it is finite and positive.
pub(super) fn size_of(layer: &Value) -> Option<(f64, f64)> {
    let axis = |a: &str| layer.get("size")?.get(a)?.as_f64().filter(|v| v.is_finite() && *v > 0.0).map(|v| v.min(crate::rest::props::MAX_SIZE));
    Some((axis("x")?, axis("y")?))
}

/// A solid REST paint of `c`.
pub(super) fn solid(c: Color) -> Value {
    json!({"type": "SOLID", "color": {"r": c.r, "g": c.g, "b": c.b, "a": c.a}})
}

/// The frame's only text, or `None` when it holds anything else (an empty frame has none).
fn only_text(layer: &Value) -> Option<Option<Value>> {
    match layer.get("children").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default() {
        [] => Some(None),
        [text] if text["type"] == "TEXT" => Some(Some(text.clone())),
        _ => None,
    }
}

/// An empty text layer `id`, for a code block or cell saved without text.
fn empty_text(id: String) -> Value {
    json!({"id": id, "type": "TEXT", "name": "Text", "characters": "", "style": {}})
}

/// The code block's frame as FigCraft makes one: a dark panel at least [`CODE_MIN_W`] wide and
/// as tall as its lines, holding its code in FigCraft's code font, plain (highlighting and line
/// numbers are FigCraft's, added when the file is opened).
fn code_block(layer: &mut Value, language: CodeLanguage) -> Option<()> {
    let (w, h) = size_of(layer)?;
    let id = layer.get("id")?.as_str()?.to_owned();
    let mut text = only_text(layer)?.unwrap_or_else(|| empty_text(format!("{id};text")));
    let width = w.clamp(CODE_MIN_W, CODE_MAX_W);
    let [top, right, bottom, left] = CODE_PAD;
    layer["board"] = json!({"type": "codeBlock", "language": language.id()});
    layer["size"] = json!({"x": width, "y": h.max(CODE_MIN_H)});
    for (k, v) in [
        ("fills", json!([solid(CODE_PANEL)])),
        ("strokes", json!([])),
        ("cornerRadius", json!(CODE_RADIUS)),
        ("clipsContent", json!(false)),
        ("layoutMode", json!("VERTICAL")),
        ("itemSpacing", json!(0.0)),
        ("primaryAxisSizingMode", json!("AUTO")),
        ("counterAxisSizingMode", json!("FIXED")),
        ("minHeight", json!(CODE_MIN_H)),
        ("minWidth", json!(CODE_MIN_W)),
        ("paddingTop", json!(top)),
        ("paddingRight", json!(right)),
        ("paddingBottom", json!(bottom)),
        ("paddingLeft", json!(left)),
    ] {
        layer[k] = v;
    }
    let Value::Object(t) = &mut text else { return None };
    // The code is plain: one style, no runs or lists.
    for k in ["characterStyleOverrides", "styleOverrideTable", "lineTypes", "lineIndentations", "hyperlink"] {
        t.remove(k);
    }
    t.insert("fills".into(), json!([solid(CODE_TEXT)]));
    t.insert("relativeTransform".into(), json!([[1.0, 0.0, left], [0.0, 1.0, top]]));
    t.insert("size".into(), json!({"x": (width - left - right).max(1.0), "y": (h.max(CODE_MIN_H) - top - bottom).max(1.0)}));
    t.insert("layoutSizingHorizontal".into(), json!("FILL"));
    t.insert(
        "style".into(),
        json!({
            "fontFamily": CODE_FONT,
            "fontSize": CODE_FONT_SIZE,
            "lineHeightPercentFontSize": 150.0,
            "lineHeightUnit": "FONT_SIZE_%",
            "textAutoResize": "HEIGHT",
            "textAlignHorizontal": "LEFT",
            "opentypeFlags": {"LIGA": 0, "CALT": 0}
        }),
    );
    layer["children"] = json!([text]);
    Some(())
}

/// The stamp's frame as FigCraft draws it: a round badge in the stamp's colour with its white
/// mark, at the stamp's saved size and place. What it sits on is found when it is imported. `None`
/// (it keeps its layers) when it holds anything but the text the mapper draws from the record.
fn stamp_badge(layer: &mut Value, stamp: Stamp) -> Option<()> {
    let (w, h) = size_of(layer)?;
    let id = layer.get("id")?.as_str()?.to_owned();
    let own_text = format!("{id};text");
    let generated = |c: &Value| c["type"] == "TEXT" && c.get("id").and_then(Value::as_str) == Some(own_text.as_str());
    match layer.get("children") {
        None | Some(Value::Null) => {}
        Some(Value::Array(children)) if children.iter().all(generated) => {}
        Some(_) => return None,
    }
    let scale = Affine::scale_non_uniform(w / STAMP_SIZE, h / STAMP_SIZE);
    let mut marks = Vec::new();
    for (i, part) in stamp.mark().iter().enumerate() {
        let path = scale * BezPath::from_svg(part.d).ok()?;
        let mut mark = json!({
            "id": format!("{id};mark{i}"),
            "type": "VECTOR",
            "name": "Mark",
            "relativeTransform": [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            "size": {"x": w, "y": h},
            "vectorNetwork": serde_json::to_value(VectorNetwork::from_path(&path)).ok()?,
        });
        if part.filled {
            mark["fills"] = json!([solid(Color::WHITE)]);
            mark["strokes"] = json!([]);
        } else {
            mark["fills"] = json!([]);
            mark["strokes"] = json!([solid(Color::WHITE)]);
            mark["strokeWeight"] = json!(3.0 * w.min(h) / STAMP_SIZE);
            mark["strokeCap"] = json!("ROUND");
            mark["strokeJoin"] = json!("ROUND");
            mark["strokeAlign"] = json!("CENTER");
        }
        marks.push(mark);
    }
    layer["board"] = json!({"type": "stamp", "stamp": stamp.id()});
    layer["fills"] = json!([solid(stamp.color())]);
    layer["strokes"] = json!([]);
    layer["cornerRadius"] = json!(w.min(h) / 2.0);
    layer["clipsContent"] = json!(false);
    // On a sticky or shape (laid out) it stays where it was put.
    layer["layoutPositioning"] = json!("ABSOLUTE");
    if let Value::Object(o) = layer {
        o.remove("layoutMode");
    }
    layer["children"] = Value::Array(marks);
    Some(())
}

/// How far apart two cells' edges may be and still be one border.
const EDGE: f64 = 0.5;

/// One cell of a table being rebuilt: its layer, and its column and row edges.
struct Cell {
    layer: Value,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

/// The distinct values of `v` (each within [`EDGE`] of the first of its group), in order.
fn edges(mut v: Vec<f64>) -> Vec<f64> {
    v.sort_by(f64::total_cmp);
    v.dedup_by(|b, a| (*b - *a).abs() <= EDGE);
    v
}

/// How far the far edge of a table's cells may be from the table's saved edge.
const TABLE_FIT: f64 = 2.0;

/// Whether `grid`'s cells (row by row, on edges `columns` and `rows`) tile a table of saved size
/// `(w, h)`: the first starts at its corner, each column (row) is one width (height) and starts
/// where the one before it ends, and the last ends at the table's far edge. A table missing a
/// leading or trailing row or column doesn't, and is left as it was rather than moved.
fn tiles(grid: &[Cell], columns: &[f64], rows: &[f64], (w, h): (f64, f64)) -> bool {
    let n = columns.len();
    let axis = |starts: &[f64], size: &dyn Fn(usize) -> f64, extent: f64| {
        let mut at = 0.0;
        for (i, start) in starts.iter().enumerate() {
            if (start - at).abs() > EDGE {
                return false;
            }
            at = start + size(i);
        }
        (at - extent).abs() <= TABLE_FIT
    };
    let same = grid.iter().enumerate().all(|(i, c)| (c.w - grid[i % n].w).abs() <= EDGE && (c.h - grid[i - i % n].h).abs() <= EDGE);
    same && axis(columns, &|c| grid[c].w, w) && axis(rows, &|r| grid[r * n].h, h)
}

/// The table's frame as FigCraft makes one: rows of cells, each cell fixed at its column's width
/// and at least its row's height, holding its text; a tinted first row, a line under every row
/// but the last and the column lines over it all. Its cells (snapped to the grid before) keep
/// their colours, text and sizes; their outlines are the table's lines. `None` (the table is left
/// as it was) unless every cell is a frame with at most a text, the cells fill a grid one slot
/// each and nothing else is in it, the cells tile the table's saved box ([`tiles`]), and it has
/// at most [`MAX_TABLE_CELLS`] cells. Returns how many cells it holds.
fn table(layer: &mut Value) -> Option<usize> {
    let id = layer.get("id")?.as_str()?.to_owned();
    let children = layer.get("children")?.as_array()?;
    if children.len() > MAX_TABLE_CELLS {
        return None;
    }
    let mut cells = Vec::with_capacity(children.len());
    for c in children {
        let (x, y) = translation(c)?;
        let (w, h) = size_of(c)?;
        only_text(c)?;
        if c["type"] != "FRAME" {
            return None;
        }
        cells.push(Cell { layer: c.clone(), x, y, w, h });
    }
    let columns = edges(cells.iter().map(|c| c.x).collect());
    let rows = edges(cells.iter().map(|c| c.y).collect());
    if cells.is_empty() || columns.len().checked_mul(rows.len())? != cells.len() {
        return None;
    }
    // The edges are sorted and more than [`EDGE`] apart: the first not below `v - EDGE` is the only
    // one that may be `v`'s.
    let slot = |edges: &[f64], v: f64| {
        let i = edges.partition_point(|e| *e < v - EDGE);
        edges.get(i).is_some_and(|e| (e - v).abs() <= EDGE).then_some(i)
    };
    let mut grid: Vec<Option<Cell>> = (0..cells.len()).map(|_| None).collect();
    for cell in cells {
        let i = slot(&rows, cell.y)? * columns.len() + slot(&columns, cell.x)?;
        if grid[i].replace(cell).is_some() {
            return None;
        }
    }
    let grid: Vec<Cell> = grid.into_iter().collect::<Option<_>>()?;
    if !tiles(&grid, &columns, &rows, size_of(layer)?) {
        return None;
    }
    let widths: Vec<f64> = grid[..columns.len()].iter().map(|c| c.w.max(TABLE_MIN_CELL)).collect();
    let heights: Vec<f64> = grid.chunks(columns.len()).map(|r| r.iter().map(|c| c.h).fold(TABLE_MIN_CELL, f64::max)).collect();
    let (total_w, total_h): (f64, f64) = (widths.iter().sum(), heights.iter().sum());
    let [pad_t, pad_r, pad_b, pad_l] = TABLE_CELL_PAD;
    let last = rows.len() - 1;
    let mut children = Vec::with_capacity(rows.len() + columns.len());
    let mut y = 0.0;
    for (r, row_cells) in grid.chunks(columns.len()).enumerate() {
        let h = heights[r];
        let (mut x, mut row) = (0.0, Vec::with_capacity(columns.len()));
        for (cell, &w) in row_cells.iter().zip(&widths) {
            let mut c = cell.layer.clone();
            let cell_id = c.get("id").and_then(Value::as_str).unwrap_or_default().to_owned();
            let mut text = only_text(&c).flatten().unwrap_or_else(|| empty_text(format!("{cell_id};text")));
            text["relativeTransform"] = json!([[1.0, 0.0, pad_l], [0.0, 1.0, pad_t]]);
            text["size"] = json!({"x": (w - pad_l - pad_r).max(1.0), "y": (h - pad_t - pad_b).max(1.0)});
            text["layoutSizingHorizontal"] = json!("FILL");
            if let Some(style) = text.get_mut("style").and_then(Value::as_object_mut) {
                style.insert("textAutoResize".into(), json!("HEIGHT"));
            }
            for (k, v) in [
                ("relativeTransform", json!([[1.0, 0.0, x], [0.0, 1.0, 0.0]])),
                ("size", json!({"x": w, "y": h})),
                ("strokes", json!([])),
                ("clipsContent", json!(false)),
                ("layoutMode", json!("VERTICAL")),
                ("itemSpacing", json!(0.0)),
                ("primaryAxisSizingMode", json!("AUTO")),
                ("counterAxisSizingMode", json!("FIXED")),
                ("layoutSizingHorizontal", json!("FIXED")),
                ("layoutSizingVertical", json!("HUG")),
                ("minHeight", json!(h)),
                ("minWidth", json!(TABLE_MIN_CELL)),
                ("paddingTop", json!(pad_t)),
                ("paddingRight", json!(pad_r)),
                ("paddingBottom", json!(pad_b)),
                ("paddingLeft", json!(pad_l)),
                ("children", json!([text])),
            ] {
                c[k] = v;
            }
            if let Value::Object(o) = &mut c {
                o.remove("cornerRadius");
            }
            row.push(c);
            x += w;
        }
        children.push(json!({
            "id": format!("{id};row{r}"),
            "type": "FRAME",
            "name": "Row",
            "relativeTransform": [[1.0, 0.0, 0.0], [0.0, 1.0, y]],
            "size": {"x": total_w, "y": h},
            "fills": if r == 0 { json!([solid(TABLE_HEADER)]) } else { json!([]) },
            "strokes": if r < last { json!([solid(TABLE_GRID)]) } else { json!([]) },
            "strokeWeight": TABLE_LINE_W,
            "strokeAlign": "INSIDE",
            "individualStrokeWeights": {"top": 0.0, "right": 0.0, "bottom": TABLE_LINE_W, "left": 0.0},
            "clipsContent": false,
            "layoutMode": "HORIZONTAL",
            "itemSpacing": 0.0,
            "primaryAxisSizingMode": "AUTO",
            "counterAxisSizingMode": "AUTO",
            "children": row,
        }));
        y += h;
    }
    let mut x = 0.0;
    for (c, w) in widths.iter().enumerate().take(columns.len() - 1) {
        x += w;
        children.push(json!({
            "id": format!("{id};column{c}"),
            "type": "RECTANGLE",
            "name": "Column line",
            "relativeTransform": [[1.0, 0.0, x - TABLE_LINE_W / 2.0], [0.0, 1.0, 0.0]],
            "size": {"x": TABLE_LINE_W, "y": total_h},
            "fills": [solid(TABLE_GRID)],
            "layoutPositioning": "ABSOLUTE",
            "locked": true,
            "constraints": {"horizontal": "LEFT", "vertical": "TOP_BOTTOM"},
        }));
    }
    if layer.get("fills").and_then(Value::as_array).is_none_or(Vec::is_empty) {
        layer["fills"] = json!([solid(Color::WHITE)]);
    }
    for (k, v) in [
        ("board", json!({"type": "table"})),
        ("size", json!({"x": total_w, "y": total_h})),
        ("strokes", json!([solid(TABLE_GRID)])),
        ("strokeWeight", json!(TABLE_LINE_W)),
        ("strokeAlign", json!("INSIDE")),
        ("cornerRadius", json!(4.0)),
        ("clipsContent", json!(true)),
        ("layoutMode", json!("VERTICAL")),
        ("itemSpacing", json!(0.0)),
        ("strokesIncludedInLayout", json!(false)),
        ("primaryAxisSizingMode", json!("AUTO")),
        ("counterAxisSizingMode", json!("AUTO")),
        ("children", Value::Array(children)),
    ] {
        layer[k] = v;
    }
    for k in ["paddingTop", "paddingRight", "paddingBottom", "paddingLeft"] {
        layer[k] = json!(0.0);
    }
    Some(rows.len() * columns.len())
}
