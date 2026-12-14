use super::menu::{menu_item, menu_item_with, menu_popup};
use super::{
    Brush, BrushShape, Color32, Document, FigApp, Icon, Id, Lead, NodeId, NodeKind, Pos2, Rect, Stroke, StrokeAlign, StrokeCap, StrokeJoin,
    StrokeProps, Tokens, Ui, Value, WidthPoint, WidthPreset, WidthProfile, a11y, common, icons, json, pos2, tr, widgets,
};
use figcraft_doc::DynamicStroke;

/// A width profile drawn as a filled band across `rect` (thickest point = full height); `None`
/// draws a uniform stroke.
pub(crate) fn profile_art(painter: &egui::Painter, rect: Rect, profile: Option<&WidthProfile>, col: Color32) {
    const STEPS: u32 = 40;
    let max = profile.map_or(1.0, WidthProfile::max_scale).max(1e-6);
    let (cy, half) = (rect.center().y, rect.height() / 2.0);
    let mut mesh = egui::Mesh::default();
    let (mut top, mut bottom) = (Vec::new(), Vec::new());
    for i in 0..=STEPS {
        let t = f64::from(i) / f64::from(STEPS);
        // The path runs left to right: its left side is drawn on top.
        let (l, r) = profile.map_or((0.5, 0.5), |p| {
            let (l, r) = p.sides_at(t);
            (l / max, r / max)
        });
        let x = rect.min.x + rect.width() * t as f32;
        let (hl, hr) = (((l as f32) * half).max(0.5), ((r as f32) * half).max(0.5));
        top.push(pos2(x, cy - hl));
        bottom.push(pos2(x, cy + hr));
        mesh.colored_vertex(pos2(x, cy - hl), col);
        mesh.colored_vertex(pos2(x, cy + hr), col);
    }
    for i in 0..STEPS {
        let k = 2 * i;
        mesh.add_triangle(k, k + 1, k + 2);
        mesh.add_triangle(k + 1, k + 3, k + 2);
    }
    painter.add(egui::Shape::mesh(mesh));
    // The mesh isn't anti-aliased: smooth its edges with hairlines.
    for edge in [top, bottom] {
        painter.add(egui::Shape::line(edge, Stroke::new(0.75, col)));
    }
}

/// Stroke settings ▸ Width profile: the presets (each with its shape) and the flip of a custom one.
fn width_profile_row(app: &mut FigApp, ui: &mut Ui, ids: &[NodeId], profile: Option<Option<WidthProfile>>) {
    let t = Tokens::get(ui.ctx());
    let label = match &profile {
        None => tr("Mixed"),
        Some(None) => tr(WidthPreset::Uniform.label()),
        Some(Some(p)) => p.preset().map_or(tr("Custom"), |w| tr(w.label())),
    };
    widgets::setting_row(ui, tr("Width profile"), |ui| {
        // The dropdown and the flip share the control's width. The closed dropdown shows the
        // profile's shape across its whole label area (its name is on hover), so the two never
        // overlap; a mixed selection has no single shape and reads "Mixed".
        let width = widgets::SETTING_CONTROL - 24.0 - ui.spacing().item_spacing.x;
        let resp = match &profile {
            Some(p) => widgets::dropdown_art(ui, label, width, |pt, r| profile_art(pt, r, p.as_ref(), t.icon_secondary)),
            None => widgets::dropdown(ui, label, width, None),
        };
        menu_popup(&resp).show(|ui| {
            for preset in WidthPreset::ALL {
                let prof = preset.profile();
                let art = |pt: &egui::Painter, r: Rect, col: Color32| {
                    let a = Rect::from_min_max(pos2(r.max.x - 8.0 - 64.0, r.center().y - 5.0), pos2(r.max.x - 8.0, r.center().y + 5.0));
                    profile_art(pt, a, prof.as_ref(), col);
                };
                if menu_item_with(ui, tr(preset.label()), "", 8.0 + 64.0, art) {
                    app.run("stroke.widthProfile", json!({"ids": ids, "preset": preset.id()}));
                    ui.close();
                }
            }
        });
        // Flip: the profile runs from the other end of the path.
        let custom = profile.clone().flatten();
        let flip = icons::button(ui, Icon::FlipH, 24.0, false, tr("Flip width profile"));
        if flip.clicked()
            && let Some(p) = custom
        {
            let pts: Vec<Value> =
                p.points.iter().rev().map(|q| figcraft_engine::cmd::props::width_point_json(&WidthPoint { t: 1.0 - q.t, ..*q })).collect();
            app.run("stroke.widthProfile", json!({"ids": ids, "points": pts}));
        }
    });
}

/// A brush preview's geometry, from the left middle of its rect.
#[derive(Clone)]
enum BrushArt {
    /// The outlines, thinned to the screen's resolution.
    Outlines(Vec<Vec<egui::Vec2>>),
    /// A shape too detailed to outline at its size: what it covers in each point-wide column,
    /// (left, top, bottom).
    Columns(Vec<(f32, f32, f32)>),
}

impl BrushArt {
    /// The points it draws with.
    fn points(&self) -> usize {
        match self {
            Self::Outlines(subs) => subs.iter().map(Vec::len).sum(),
            Self::Columns(cols) => 4 * cols.len(),
        }
    }
}

/// Brush previews kept between frames, newest last: (brush and size, geometry).
type BrushArtCache = Vec<(Id, std::sync::Arc<BrushArt>)>;
/// The most brush previews kept; the least recently drawn goes first.
const BRUSH_ART_CACHED: usize = 64;

/// Lines each point-wide column of a detailed preview is sampled along.
const COLUMN_SAMPLES: usize = 3;

/// What `subs` (closed outlines, filled by the non-zero rule) cover in each point-wide column of
/// a preview `width` wide, as filled spans (column, top, bottom): a gap between two shapes or a
/// hole in one stays open. Spans less than a point apart are drawn as one, and further apart still
/// when there would be more than `max_spans`.
fn brush_columns(subs: &[Vec<egui::Vec2>], width: f32, max_spans: usize) -> Vec<(f32, f32, f32)> {
    let n = width.ceil().max(1.0) as usize;
    let lines = n * COLUMN_SAMPLES;
    let samples = COLUMN_SAMPLES as f32;
    // Where each edge crosses each vertical sample line `(k + 0.5) / COLUMN_SAMPLES`, and which way.
    let mut crossings: Vec<Vec<(f32, i32)>> = vec![Vec::new(); lines];
    for sub in subs {
        for (i, &a) in sub.iter().enumerate() {
            let b = sub[(i + 1) % sub.len()];
            if (b.x - a.x).abs() < 1e-6 {
                continue;
            }
            let (lo, hi) = (a.x.min(b.x), a.x.max(b.x));
            let first = (lo * samples - 0.5).ceil().clamp(0.0, lines as f32) as usize;
            let end = (hi * samples - 0.5).ceil().clamp(0.0, lines as f32) as usize;
            let dir = if b.x > a.x { 1 } else { -1 };
            for (k, line) in crossings.iter_mut().enumerate().take(end).skip(first) {
                let x = (k as f32 + 0.5) / samples;
                line.push((a.y + (b.y - a.y) * (x - a.x) / (b.x - a.x), dir));
            }
        }
    }
    // Each column's filled spans along its sample lines, top first.
    let mut columns: Vec<Vec<(f32, f32)>> = vec![Vec::new(); n];
    for (k, line) in crossings.iter_mut().enumerate() {
        line.sort_by(|p, q| p.0.total_cmp(&q.0));
        let (mut winding, mut top) = (0, 0.0);
        for &(y, dir) in line.iter() {
            let was = winding;
            winding += dir;
            if was == 0 && winding != 0 {
                top = y;
            } else if was != 0 && winding == 0 {
                columns[k / COLUMN_SAMPLES].push((top, y));
            }
        }
    }
    for spans in &mut columns {
        spans.sort_by(|p, q| p.0.total_cmp(&q.0));
    }
    // Spans closer than `gap` drawn as one.
    let merged = |gap: f32| -> Vec<(f32, f32, f32)> {
        let mut out = Vec::new();
        for (c, spans) in columns.iter().enumerate() {
            let mut cur: Option<(f32, f32)> = None;
            for &(top, bottom) in spans {
                cur = match cur {
                    Some((t, b)) if top - b < gap => Some((t, b.max(bottom))),
                    Some((t, b)) => {
                        out.push((c as f32, t, b));
                        Some((top, bottom))
                    }
                    None => Some((top, bottom)),
                };
            }
            out.extend(cur.map(|(t, b)| (c as f32, t, b)));
        }
        out
    };
    let mut gap = 1.0;
    loop {
        let out = merged(gap);
        if out.len() <= max_spans || !gap.is_finite() {
            return out;
        }
        gap *= 2.0;
    }
}

/// A brush drawn along a short line across `rect`, as outlines (egui fills only convex shapes),
/// or, past a few points per point of its area, as what it covers in each column. Kept for the
/// last few previews drawn, by brush and size: a detailed saved brush is outlined once, not every
/// frame its menu is open. A preview scrolled out of view isn't outlined or drawn.
pub(crate) fn brush_art(painter: &egui::Painter, rect: Rect, brush: &Brush, col: Color32) {
    use figcraft_geom::kurbo::{self, PathEl};
    if !painter.clip_rect().intersects(rect) {
        return;
    }
    let b = brush;
    let key = Id::unique((
        &b.preset,
        b.custom.as_ref().map(|c| (&c.path, c.scatter)),
        (b.spacing.to_bits(), b.size_jitter.to_bits(), b.rotation_jitter.to_bits(), b.scatter.to_bits(), b.seed, b.reversed),
        (rect.width().to_bits(), rect.height().to_bits()),
    ));
    let cache = Id::unique("brush_art");
    let hit = painter.ctx().memory_mut(|m| {
        let kept = m.data.get_temp_mut_or_default::<BrushArtCache>(cache);
        let at = kept.iter().position(|(k, _)| *k == key)?;
        let entry = kept.remove(at);
        let art = entry.1.clone();
        kept.push(entry);
        Some(art)
    });
    let art = hit.unwrap_or_else(|| {
        let mut line = figcraft_geom::BezPath::new();
        line.move_to((0.0, 0.0));
        line.line_to((f64::from(rect.width()), 0.0));
        let props = StrokeProps { weight: f64::from(rect.height()), align: StrokeAlign::Center, brush: Some(brush.clone()), ..Default::default() };
        let out = figcraft_pathops::brush::outline(&line, props.weight, &props, brush).unwrap_or_default();
        let subs: Vec<Vec<egui::Vec2>> = figcraft_geom::split_subpaths(&out)
            .iter()
            .filter_map(|sub| {
                // Points closer than half a point to the last kept one don't show.
                let mut pts: Vec<egui::Vec2> = Vec::new();
                kurbo::flatten(sub.iter(), 0.25, |el| {
                    if let PathEl::MoveTo(p) | PathEl::LineTo(p) = el {
                        let v = egui::vec2(p.x as f32, p.y as f32);
                        if pts.last().is_none_or(|l| (*l - v).length_sq() >= 0.25) {
                            pts.push(v);
                        }
                    }
                });
                (pts.len() >= 3).then_some(pts)
            })
            .collect();
        // More points than a few per point of area add nothing to see.
        let mut art = BrushArt::Outlines(subs);
        if art.points() as f32 > brush_art_points(rect)
            && let BrushArt::Outlines(subs) = &art
        {
            art = BrushArt::Columns(brush_columns(subs, rect.width(), brush_art_points(rect) as usize / 4));
        }
        let art = std::sync::Arc::new(art);
        painter.ctx().memory_mut(|m| {
            let kept = m.data.get_temp_mut_or_default::<BrushArtCache>(cache);
            kept.push((key, art.clone()));
            let over = kept.len().saturating_sub(BRUSH_ART_CACHED);
            kept.drain(..over);
        });
        art
    });
    let origin = pos2(rect.min.x, rect.center().y);
    match &*art {
        BrushArt::Outlines(subs) => {
            for sub in subs {
                painter.add(egui::Shape::closed_line(sub.iter().map(|v| origin + *v).collect(), Stroke::new(1.0, col)));
            }
        }
        BrushArt::Columns(cols) => {
            let mut mesh = egui::Mesh::default();
            for &(x, top, bottom) in cols {
                // At least a hairline tall, as the outlines are.
                let (top, bottom) = (top.min(bottom - 1.0), bottom);
                mesh.add_colored_rect(Rect::from_min_max(origin + egui::vec2(x, top), origin + egui::vec2(x + 1.0, bottom)), col);
            }
            painter.add(egui::Shape::mesh(mesh));
        }
    }
}

/// The most points a preview across `rect` is drawn with: four per point of its area.
fn brush_art_points(rect: Rect) -> f32 {
    (4.0 * rect.area()).max(256.0)
}

/// A saved brush's name as the brush picker shows it: with a qualifier when it reads as another of
/// the picker's rows (a brush named "None" next to the row that takes the brush off), so the two
/// don't share a visible or accessible name.
pub(crate) fn saved_brush_label(name: &str) -> String {
    let same = |label: &str| label.trim().to_lowercase() == name.trim().to_lowercase();
    let rows = [tr("None"), tr("Mixed"), tr("Save as stretch brush"), tr("Save as scatter brush")];
    if rows.into_iter().chain(figcraft_pathops::brush::PRESETS.iter().map(|p| tr(p.label))).any(same) {
        crate::i18n::trf("{name} (saved brush)", &[("name", &name)])
    } else {
        name.to_string()
    }
}

/// Stroke settings ▸ Brush: a plain stroke, a stretch brush or a scatter brush, each with its look
/// (the built-in ones, then those `saved` in the file), saving the selected layer (`savable`, when
/// a brush can be made of it) as a brush, and a scatter brush's spacing and jitter.
fn brush_row(app: &mut FigApp, ui: &mut Ui, ids: &[NodeId], brush: Option<Option<Brush>>, saved: &[BrushShape], savable: Option<NodeId>) {
    use figcraft_pathops::brush::{BrushKind, PRESETS, preset, unit};
    let t = Tokens::get(ui.ctx());
    let label = match &brush {
        None => tr("Mixed").to_string(),
        Some(None) => tr("None").to_string(),
        // A saved brush goes by its own name.
        Some(Some(b)) => preset(&b.preset).filter(|_| b.custom.is_none()).map_or_else(|| saved_brush_label(&b.preset), |p| tr(p.label).to_string()),
    };
    let label = label.as_str();
    // Each menu row's look, at the right of the row.
    let art_of = |b: Brush| {
        move |pt: &egui::Painter, r: Rect, col: Color32| {
            brush_art(pt, Rect::from_min_max(pos2(r.max.x - 8.0 - 64.0, r.center().y - 5.0), pos2(r.max.x - 8.0, r.center().y + 5.0)), &b, col);
        }
    };
    widgets::setting_row(ui, tr("Brush"), |ui| {
        // The dropdown and the direction share the control's width, as the width profile and its
        // flip do. A brush shows its look across the label area (its name on hover).
        let width = widgets::SETTING_CONTROL - 24.0 - ui.spacing().item_spacing.x;
        let resp = match &brush {
            Some(Some(b)) => widgets::dropdown_art(ui, label, width, |pt, r| {
                let look = Brush { reversed: b.reversed, custom: b.custom.clone(), ..Brush::new(b.preset.as_str()) };
                brush_art(pt, r, &look, t.icon_secondary);
            }),
            _ => widgets::dropdown(ui, label, width, None),
        };
        a11y::combo(&resp, tr("Brush"), label, a11y::menu_open(&resp));
        menu_popup(&resp).show(|ui| {
            if menu_item(ui, tr("None"), "") {
                app.run("stroke.brush", json!({"ids": ids, "preset": null}));
                ui.close();
            }
            for p in PRESETS {
                if menu_item_with(ui, tr(p.label), "", 8.0 + 64.0, art_of(Brush::new(p.id))) {
                    app.run("stroke.brush", json!({"ids": ids, "preset": p.id}));
                    ui.close();
                }
            }
            if !saved.is_empty() {
                ui.separator();
            }
            for c in saved {
                // Shown qualified where it reads as another row; the command gets the name itself.
                if menu_item_with(
                    ui,
                    &saved_brush_label(&c.name),
                    "",
                    8.0 + 64.0,
                    art_of(Brush { preset: c.name.clone(), custom: Some(Box::new(c.clone())), ..Brush::default() }),
                ) {
                    app.run("stroke.brush", json!({"ids": ids, "preset": c.name}));
                    ui.close();
                }
            }
            // The selected layer's outline as a new brush, named after the layer.
            if let Some(id) = savable {
                ui.separator();
                for (text, scatter) in [(tr("Save as stretch brush"), false), (tr("Save as scatter brush"), true)] {
                    if menu_item(ui, text, "") {
                        // Developer Mode (the Motion inspector still shows these) only inspects.
                        if !crate::menus::dev_mode_refuses(app, "stroke.saveBrush") {
                            app.run("stroke.saveBrush", json!({"ids": [id], "scatter": scatter}));
                        }
                        ui.close();
                    }
                }
            }
        });
        // Direction: the brush runs from the path's end to its start.
        let reversed = brush.as_ref().and_then(|b| b.as_ref()).is_some_and(|b| b.reversed);
        let flip = icons::button(ui, Icon::FlipH, 24.0, reversed, tr("Reverse brush direction"));
        a11y::toggle(&flip, tr("Reverse brush direction"), reversed);
        if flip.clicked()
            && let Some(Some(b)) = &brush
        {
            app.set_props(ids, json!({"brush": Brush { reversed: !b.reversed, ..b.sanitized() }}));
        }
    });
    // A scatter brush's spacing and jitter.
    let Some(Some(b)) = brush.filter(|b| b.as_ref().and_then(unit).is_some_and(|(k, _)| k == BrushKind::Scatter)) else {
        return;
    };
    let fields: [SettingField<Brush>; 4] = [
        SettingField {
            id: "brush_spacing",
            label: tr("Spacing"),
            icon: Icon::Gap,
            name: tr("Brush spacing"),
            value: Some(b.spacing),
            suffix: "×",
            step: 0.1,
            set: |nb, v| nb.spacing = v,
        },
        SettingField {
            id: "brush_scatter",
            label: tr("Scatter"),
            icon: Icon::Dots,
            name: tr("Brush scatter"),
            value: Some(b.scatter),
            suffix: "×",
            step: 0.1,
            set: |nb, v| nb.scatter = v,
        },
        SettingField {
            id: "brush_size_jitter",
            label: tr("Size jitter"),
            icon: Icon::Scale,
            name: tr("Brush size jitter"),
            value: Some(b.size_jitter * 100.0),
            suffix: "%",
            step: 1.0,
            set: |nb, v| nb.size_jitter = v / 100.0,
        },
        SettingField {
            id: "brush_rotation_jitter",
            label: tr("Rotation jitter"),
            icon: Icon::Rotate,
            name: tr("Brush rotation jitter"),
            value: Some(b.rotation_jitter * 100.0),
            suffix: "%",
            step: 1.0,
            set: |nb, v| nb.rotation_jitter = v / 100.0,
        },
    ];
    setting_rows(app, ui, ids, "brush", &b, fields, |nb| serde_json::to_value(nb.sanitized()).unwrap_or_default());
}

/// Stroke settings ▸ Dynamic: how often and how far the stroke wobbles from its path, and how
/// smoothly it turns. A wiggle of 0 is no wobble: the stroke follows its path again.
fn dynamic_rows(app: &mut FigApp, ui: &mut Ui, doc: &Document, sel: &[NodeId]) {
    // Each row compares only its own value (mixed shows none) and sets only it, so the layers keep
    // their other values. A stroke that doesn't wobble shows a wiggle of 0 and the other defaults;
    // typing any of them starts from the defaults, so it wobbles at once.
    let off = DynamicStroke { wiggle: 0.0, ..DynamicStroke::default() };
    let shown = |f: fn(&DynamicStroke) -> f64| common(doc, sel, |n| f(n.stroke.dynamic.as_deref().unwrap_or(&off)));
    let fields: [SettingField<Value>; 3] = [
        SettingField {
            id: "dynamic_frequency",
            label: tr("Frequency"),
            icon: Icon::Gap,
            name: tr("Dynamic stroke frequency"),
            value: shown(|d| d.frequency),
            suffix: "",
            step: 1.0,
            set: |d, v| d["frequency"] = json!(v),
        },
        SettingField {
            id: "dynamic_wiggle",
            label: tr("Wiggle"),
            icon: Icon::Pencil,
            name: tr("Dynamic stroke wiggle"),
            value: shown(|d| d.wiggle),
            suffix: "",
            step: 0.5,
            set: |d, v| d["wiggle"] = json!(v),
        },
        SettingField {
            id: "dynamic_smoothing",
            label: tr("Smoothing"),
            icon: Icon::CornerSmoothing,
            name: tr("Dynamic stroke smoothing"),
            value: shown(|d| d.smoothing * 100.0),
            suffix: "%",
            step: 1.0,
            set: |d, v| d["smoothing"] = json!(v / 100.0),
        },
    ];
    // `node.set` keeps the values a partial `dynamicStroke` leaves out, and drops a wiggle of 0.
    setting_rows(app, ui, sel, "dynamicStroke", &json!({}), fields, |v| v);
}

/// One number row of a stroke setting `T` (a brush, a dynamic stroke): its field id, row label,
/// icon and accessible name, the value shown (`None`: mixed) with its suffix and arrow step, and
/// how a typed value sets it.
struct SettingField<T> {
    id: &'static str,
    label: &'static str,
    icon: Icon,
    name: &'static str,
    value: Option<f64>,
    suffix: &'static str,
    step: f64,
    set: fn(&mut T, f64),
}

/// `fields` as rows setting the prop `key` of `ids`: each typed value set on a copy of `base`,
/// written by `json`.
fn setting_rows<T: Clone, const N: usize>(
    app: &mut FigApp,
    ui: &mut Ui,
    ids: &[NodeId],
    key: &str,
    base: &T,
    fields: [SettingField<T>; N],
    json: impl Fn(T) -> Value,
) {
    for f in fields {
        widgets::setting_row(ui, f.label, |ui| {
            let e = widgets::number_field(ui, Id::unique(f.id), Lead::Icon(f.icon, f.name), f.value, f.suffix, widgets::SETTING_CONTROL, f.step);
            app.field(ids, key, e, |v| {
                let mut copy = base.clone();
                (f.set)(&mut copy, v);
                json(copy)
            });
        });
    }
}

/// Dash pattern `dashes` with its first dash (`i` 0) or first gap (`i` 1) set to `v`, or both while
/// they are `linked`. A lone value is both (`figcraft_pathops::width::dash_pattern` draws odd
/// lengths repeated), so `[5]` is written out as `[5, 5]` first and only the edited entry changes.
fn set_dash(dashes: &[f64], i: usize, v: f64, linked: bool) -> Vec<f64> {
    let mut d = if dashes.is_empty() { vec![4.0] } else { dashes.to_vec() };
    if d.len() % 2 == 1 {
        d = d.repeat(2);
    }
    for (j, x) in d.iter_mut().enumerate().take(2) {
        if linked || j == i {
            *x = v.max(0.0);
        }
    }
    d
}

/// Whether the Dash and Gap fields edit together: as the link was last `chosen` for these layers,
/// or, until then, while the two are equal (a new dashed stroke's are), so a pattern whose dash and
/// gap differ keeps its proportions when one of them is typed.
fn dash_gap_linked(chosen: Option<bool>, pair: [f64; 2]) -> bool {
    chosen.unwrap_or(pair[0] == pair[1])
}

/// Where the link chosen for layers `ids` of document `doc` is kept. Node ids are only unique in
/// their document, so each document and selection has its own entry; the same layers selected in
/// another order are the same selection.
fn dash_gap_link_id(doc: Option<u64>, ids: &[NodeId]) -> Id {
    let mut layers = ids.to_vec();
    layers.sort_unstable();
    layers.dedup();
    Id::unique("stroke_dash_gap_link").with((doc, layers))
}

/// The first dash and gap of a pattern (a lone value is both).
fn first_pair(dashes: &[f64]) -> [f64; 2] {
    let dash = dashes.first().copied().unwrap_or(4.0);
    [dash, dashes.get(1).copied().unwrap_or(dash)]
}

/// The Dashes field's text, typed with the UI in language `code`, as a pattern: numbers of 0 or
/// more separated by commas (`10, 20, 10`), or by semicolons, where a comma is a decimal comma
/// (`1,5; 2`, as [`dashes_text`] writes them in a language that has one). Without a semicolon, a
/// language with a decimal comma reads a comma between digits as one (`1,5` is 1.5) and only a
/// comma followed by a space as a separator (`10, 20`). `None` for anything else, or nothing at all.
fn parse_dashes(text: &str, code: &str) -> Option<Vec<f64>> {
    let number = |s: &str| s.trim().replace(',', ".").parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0);
    let items: Vec<String> = if text.contains(';') {
        text.split(';').map(str::to_string).collect()
    } else if crate::i18n::decimal_separator(code) == ',' {
        let mut items = Vec::new();
        let mut parts = text.split(',');
        let mut item = parts.next().unwrap_or_default().to_string();
        for part in parts {
            if part.is_empty() || part.starts_with(char::is_whitespace) {
                items.push(std::mem::replace(&mut item, part.to_string()));
            } else {
                item.push(',');
                item.push_str(part);
            }
        }
        items.push(item);
        items
    } else {
        text.split(',').map(str::to_string).collect()
    };
    let values = items.iter().filter(|s| !s.trim().is_empty()).map(|s| number(s)).collect::<Option<Vec<f64>>>()?;
    (!values.is_empty()).then_some(values)
}

/// What the Dashes field says (untranslated) when it can't read what was typed: the separator
/// [`dashes_text`] writes in language `code`.
fn dashes_hint(code: &str) -> &'static str {
    if crate::i18n::decimal_separator(code) == ',' {
        crate::i18n::tr_noop("Dashes take numbers separated by semicolons")
    } else {
        crate::i18n::tr_noop("Dashes take numbers separated by commas")
    }
}

/// Dash pattern `d` as the Dashes field shows it in language `code`: separated by commas, or by
/// semicolons where the language writes a decimal comma, so [`parse_dashes`] reads it back.
fn dashes_text(d: &[f64], code: &str) -> String {
    let list = if crate::i18n::decimal_separator(code) == ',' { "; " } else { ", " };
    d.iter().map(|v| widgets::fmt_num_in(*v, code)).collect::<Vec<_>>().join(list)
}

/// The Stroke style menu and the fields of the style it shows: Dash and Gap, or a Custom list of
/// Dashes (`dash, gap, dash, gap…`). The file keeps only the pattern, so one longer than a pair
/// shows as Custom; a shorter one does only while Custom was what the selection `ids` last chose.
/// `None`: the selected layers' stroke settings differ, and the menu reads "Mixed".
fn dash_settings(app: &mut FigApp, ui: &mut Ui, ids: &[NodeId], dashes: Option<&[f64]>, weight: f64) {
    let control = widgets::SETTING_CONTROL;
    let chosen = Id::unique("stroke_dashes_custom");
    let pattern = dashes.filter(|d| !d.is_empty());
    let custom = pattern.is_some_and(|d| d.len() > 2 || ui.data(|m| m.get_temp::<Vec<NodeId>>(chosen)).as_deref() == Some(ids));
    let a_pair = pattern.map_or([weight * 4.0; 2], first_pair);
    widgets::setting_row(ui, tr("Stroke style"), |ui| {
        // Layers whose stroke settings differ read "Mixed" here, as the join and the end points do.
        let style = match (dashes, pattern, custom) {
            (None, ..) => tr("Mixed"),
            (_, None, _) => tr("Solid"),
            (_, _, true) => tr("Custom"),
            (_, _, false) => tr("Dash"),
        };
        let resp = widgets::dropdown(ui, style, control, None);
        menu_popup(&resp).show(|ui| {
            if menu_item(ui, tr("Solid"), "") {
                app.set_props(ids, json!({"dashes": []}));
                ui.close();
            }
            if menu_item(ui, tr("Dash"), "") {
                ui.data_mut(|m| m.remove::<Vec<NodeId>>(chosen));
                app.set_props(ids, json!({"dashes": a_pair}));
                ui.close();
            }
            if menu_item(ui, tr("Custom"), "") {
                ui.data_mut(|m| m.insert_temp(chosen, ids.to_vec()));
                if pattern.is_none() {
                    app.set_props(ids, json!({"dashes": a_pair}));
                }
                ui.close();
            }
        });
    });
    let Some(d) = pattern else { return };
    if custom {
        let code = crate::i18n::current_code();
        let text = dashes_text(d, code);
        widgets::setting_row(ui, tr("Dashes"), |ui| {
            let Some(typed) = widgets::text_field(ui, Id::unique("stroke_dashes"), &text, control, "").filter(|t| *t != text) else {
                return;
            };
            match parse_dashes(&typed, code) {
                Some(list) => {
                    // It stays a list even if what's typed is a single pair.
                    ui.data_mut(|m| m.insert_temp(chosen, ids.to_vec()));
                    app.set_props(ids, json!({"dashes": list}));
                }
                None => app.toast(tr(dashes_hint(code))),
            }
        });
    } else {
        // The two fields leave room on their right for the link between them, centred on both rows.
        let pair = first_pair(d);
        let link_id = dash_gap_link_id(app.session.ds().ok().map(|d| d.uid), ids);
        let linked = dash_gap_linked(ui.data(|m| m.get_temp::<bool>(link_id)), pair);
        let field_w = control - 24.0 - 8.0;
        let mut rows = [Rect::NOTHING; 2];
        for (i, (id, label, v)) in [("stroke_dash", tr("Dash"), pair[0]), ("stroke_gap", tr("Gap"), pair[1])].into_iter().enumerate() {
            widgets::setting_row(ui, label, |ui| {
                rows[i] = ui.max_rect();
                let e = widgets::number_field(ui, Id::unique(id), Lead::None, Some(v), "", field_w, 1.0);
                app.field(ids, "dashes", e, |v| json!(set_dash(d, i, v, linked)));
            });
        }
        let at = Rect::from_center_size(pos2(rows[0].max.x - 12.0, (rows[0].center().y + rows[1].center().y) / 2.0), egui::vec2(24.0, 24.0));
        // A child placed over the rows, so the button takes no room of its own in the popover.
        let mut cell = ui.new_child(egui::UiBuilder::new().max_rect(at));
        let link = icons::button(&mut cell, if linked { Icon::LinkOn } else { Icon::LinkOff }, 24.0, linked, tr("Link dash and gap"));
        a11y::toggle(&link, tr("Link dash and gap"), linked);
        if link.clicked() {
            ui.data_mut(|m| m.insert_temp(link_id, !linked));
        }
    }
}

/// A dropdown of `caps` setting the prop `key`, showing `shown` (`None`: mixed).
fn cap_dropdown(app: &mut FigApp, ui: &mut Ui, ids: &[NodeId], key: &str, shown: Option<StrokeCap>, caps: &[StrokeCap], width: f32) {
    let resp = widgets::dropdown(ui, shown.map(|c| tr(c.label())).unwrap_or(tr("Mixed")), width, None);
    menu_popup(&resp).show(|ui| {
        for &c in caps {
            if menu_item_with(ui, tr(c.label()), "", CAP_ART_W, |p, r, col| cap_art(p, r, col, c, key == "startCap")) {
                app.set_props(ids, json!({key: format!("{c:?}")}));
                ui.close();
            }
        }
    });
}

/// The cap of a dashed stroke's dashes. Unset, dashes take the end point caps: it shows those.
fn dash_cap_row(app: &mut FigApp, ui: &mut Ui, ids: &[NodeId], shown: Option<StrokeCap>) {
    widgets::setting_row(ui, tr("Dash cap"), |ui| {
        cap_dropdown(app, ui, ids, "dashCap", shown, &StrokeCap::DASH, widgets::SETTING_CONTROL);
    });
}

/// The advanced stroke settings popover while it is open, the tab it shows, and what it edits:
/// the document and the selection it was opened for. Another selection or file in front closes it,
/// so its rows never edit layers it was not opened on.
pub struct Settings {
    pub pop: crate::popover::Popover,
    doc: u64,
    ids: Vec<NodeId>,
    /// The tab shown: Basic, Dynamic or Brush.
    tab: usize,
}

/// The popover's tabs, in order.
const BASIC: usize = 0;
const DYNAMIC: usize = 1;
const BRUSH: usize = 2;

/// The stroke row's dots button: toggles the advanced stroke settings popover.
pub(super) fn settings_toggle(app: &mut FigApp, ui: &mut Ui) {
    let open = app.ui.stroke_settings.is_some();
    let more = icons::button(ui, Icon::Dots, 24.0, open, tr("Advanced stroke"));
    a11y::toggle(&more, tr("Advanced stroke"), open);
    // The button's rect is live every frame (the outside-press hold follows it when the panel
    // scrolls); the anchor is taken on the press, so the popover keeps its place as the panel scrolls.
    app.ui.stroke_settings_button = Some(more.rect);
    if more.clicked() {
        app.ui.stroke_settings = match app.ui.stroke_settings.take() {
            Some(_) => None,
            None => {
                app.ui.stroke_settings_anchor = Some(more.rect.min.y);
                crate::colorpicker::close(app);
                open_settings(app)
            }
        };
    }
}

/// The advanced stroke settings for the selection in front, on their Basic tab.
pub(crate) fn open_settings(app: &FigApp) -> Option<Settings> {
    let pop = crate::popover::Popover::new("stroke_settings", tr("Stroke")).pad(12.0);
    app.session.ds().ok().map(|d| Settings { pop, doc: d.uid, ids: app.session.selection(), tab: BASIC })
}

/// Escape with the advanced stroke settings open closes them (the selection stays); false when they
/// were not open, so the key goes on to the binding that deselects.
pub fn close_settings(app: &mut FigApp) -> bool {
    app.ui.stroke_settings.take().is_some()
}

/// The advanced stroke settings popover, drawn once a frame while it is open. It closes on its X,
/// Escape and a press outside (the dots button held out, so that button toggles it), and with the
/// stroke row it opens from: another selection or file in front, or a frame whose panel drew no
/// dots button (the stroke removed, stroke lists that differ, another right panel tab).
pub fn show(app: &mut FigApp, ctx: &egui::Context) {
    let Some(mut s) = app.ui.stroke_settings.take() else { return };
    let Ok((uid, doc)) = app.session.ds().map(|d| (d.uid, d.text_preview.clone().unwrap_or_else(|| d.doc.clone()))) else { return };
    let ids = app.session.selection();
    // The button is set again by each frame that draws the stroke row (the Design panel or the
    // Motion inspector), so its absence is the row's.
    if uid != s.doc || ids != s.ids || app.ui.stroke_settings_button.is_none() {
        return;
    }
    let screen = ctx.content_rect();
    let top = app.ui.stroke_settings_anchor.unwrap_or(screen.min.y + 160.0);
    let open = crate::colorpicker::beside_design_panel(app, screen, top);
    let holds: Vec<Rect> = app.ui.stroke_settings_button.into_iter().collect();
    let hold = crate::popover::Hold { rects: &holds, escape: false };
    let mut tab = s.tab;
    let closed = s.pop.show(ctx, open, hold, |ui| settings_body(app, ui, &doc, &ids, &mut tab));
    s.tab = tab;
    if !closed {
        app.ui.stroke_settings = Some(s);
    }
}

/// The popover's body: a Basic / Dynamic / Brush switch over three sets of rows. Basic has the
/// style (with its dash and gap or its dashes, and the dash cap), the width profile, the join with
/// its miter angle and the end points of open paths; Dynamic the wobble's frequency, wiggle and
/// smoothing; Brush the brush with its own fields, and the width profile again, so switching
/// between Basic and Brush never hides it.
fn settings_body(app: &mut FigApp, ui: &mut Ui, doc: &Document, sel: &[NodeId], tab: &mut usize) {
    let ids = sel.to_vec();
    if let Some(i) = widgets::segmented_text(ui, &[tr("Basic"), tr("Dynamic|stroke"), tr("Brush")], *tab) {
        *tab = i;
    }
    ui.add_space(8.0);
    // Each row compares only its own setting, so layers that differ elsewhere don't read "Mixed".
    let profile = common(doc, sel, |n| n.stroke.profile().cloned());
    match *tab {
        DYNAMIC => return dynamic_rows(app, ui, doc, sel),
        BRUSH => {
            let savable = match sel {
                [id] => doc.node(*id).filter(|n| figcraft_engine::cmd::props::can_be_brush(n)).map(|_| *id),
                _ => None,
            };
            brush_row(app, ui, &ids, common(doc, sel, |n| n.stroke.brush.clone()), &doc.brushes, savable);
            return width_profile_row(app, ui, &ids, profile);
        }
        _ => {}
    }
    let weight = common(doc, sel, |n| n.stroke.weight).unwrap_or(1.0).max(1.0);
    let dashes = common(doc, sel, |n| n.stroke.dashes.clone());
    dash_settings(app, ui, &ids, dashes.as_deref(), weight);
    if dashes.is_some_and(|d| !d.is_empty()) {
        let [start, end] = common(doc, sel, |n| n.stroke.band_caps().map(StrokeCap::shape)).map_or([None; 2], |c| c.map(Some));
        dash_cap_row(app, ui, &ids, start.filter(|_| start == end));
    }
    width_profile_row(app, ui, &ids, profile);
    let join = common(doc, sel, |n| n.stroke.join);
    let label = join.map(join_label).unwrap_or(tr("Mixed"));
    widgets::setting_row(ui, tr("Join|stroke"), |ui| {
        let resp = widgets::dropdown(ui, label, widgets::SETTING_CONTROL, None);
        menu_popup(&resp).show(|ui| {
            for j in StrokeJoin::ALL {
                if menu_item(ui, join_label(j), "") {
                    app.set_props(&ids, json!({"strokeJoin": j}));
                    ui.close();
                }
            }
        });
    });
    if join == Some(StrokeJoin::Miter) {
        widgets::setting_row(ui, tr("Miter angle"), |ui| {
            let angle = common(doc, sel, |n| (n.stroke.miter_angle() * 100.0).round() / 100.0);
            let e = widgets::number_field(ui, Id::unique("stroke_miter"), Lead::None, angle, "°", widgets::SETTING_CONTROL, 1.0);
            app.field(&ids, "miterAngle", e, |v| json!(v));
        });
    }
    // End points only mean something on open paths.
    let open_paths = crate::selection_cache::every(doc, sel, |n| matches!(n.kind, NodeKind::Line | NodeKind::Vector { .. }));
    if open_paths {
        for (key, label, cap) in [
            ("startCap", tr("Start point"), common(doc, sel, |n| n.stroke.cap_start)),
            ("endCap", tr("End point"), common(doc, sel, |n| n.stroke.cap_end)),
        ] {
            widgets::setting_row(ui, label, |ui| cap_dropdown(app, ui, &ids, key, cap, &StrokeCap::ALL, widgets::SETTING_CONTROL));
        }
    }
}

/// A stroke join's name in the interface.
pub(crate) fn join_label(j: StrokeJoin) -> &'static str {
    match j {
        StrokeJoin::Miter => tr("Miter"),
        StrokeJoin::Bevel => tr("Bevel"),
        StrokeJoin::Round => tr("Round"),
    }
}

/// The width [`cap_art`] takes at the right of a menu row (its arrows reach past the line's ends).
pub(crate) const CAP_ART_W: f32 = 64.0;

/// A short stroke ending in `cap` (on its left end for a start point), drawn at the right of a menu
/// row.
pub(crate) fn cap_art(p: &egui::Painter, r: Rect, col: Color32, cap: StrokeCap, start: bool) {
    let y = r.center().y;
    let (left, right) = (r.max.x - 58.0, r.max.x - 14.0);
    // The capped end, the plain end, and the direction from the stroke into its cap.
    let (tip, tail, d) = if start { (left, right, -1.0) } else { (right, left, 1.0) };
    let at = |back: f32, dy: f32| pos2(tip - d * back, y + dy);
    let line = |to: Pos2, w: f32| {
        p.line_segment([pos2(tail, y), to], Stroke::new(w, col));
    };
    let fill = |pts: Vec<Pos2>| {
        p.add(egui::Shape::convex_polygon(pts, col, Stroke::NONE));
    };
    match cap {
        StrokeCap::None => line(at(0.0, 0.0), 4.0),
        StrokeCap::Round => {
            line(at(2.0, 0.0), 4.0);
            p.circle_filled(at(2.0, 0.0), 2.0, col);
        }
        StrokeCap::Square => line(at(-2.0, 0.0), 4.0),
        StrokeCap::LineArrow => {
            line(at(0.0, 0.0), 1.5);
            p.add(egui::Shape::line(vec![at(5.5, -5.5), at(0.0, 0.0), at(5.5, 5.5)], Stroke::new(1.5, col)));
        }
        StrokeCap::TriangleArrow => {
            line(at(7.0, 0.0), 1.5);
            fill(vec![at(0.0, 0.0), at(8.0, -4.5), at(8.0, 4.5)]);
        }
        StrokeCap::ReversedTriangle => {
            line(at(8.0, 0.0), 1.5);
            fill(vec![at(8.0, 0.0), at(0.0, -4.5), at(0.0, 4.5)]);
        }
        StrokeCap::CircleFilled => {
            line(at(4.0, 0.0), 1.5);
            p.circle_filled(at(4.0, 0.0), 4.0, col);
        }
        StrokeCap::DiamondFilled => {
            line(at(5.0, 0.0), 1.5);
            fill(vec![at(0.0, 0.0), at(5.0, -5.0), at(10.0, 0.0), at(5.0, 5.0)]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{NodeId, dash_gap_link_id, dash_gap_linked, dashes_hint, dashes_text, parse_dashes, set_dash};

    #[test]
    fn linked_dash_and_gap_take_the_same_value() {
        assert_eq!(set_dash(&[4.0, 4.0], 0, 10.0, true), vec![10.0, 10.0]);
        assert_eq!(set_dash(&[4.0, 2.0], 1, 7.0, true), vec![7.0, 7.0]);
        // A lone value is written out as a pair first; a negative value is 0.
        assert_eq!(set_dash(&[5.0], 1, -3.0, true), vec![0.0, 0.0]);
        assert_eq!(set_dash(&[], 0, 6.0, true), vec![6.0, 6.0]);
    }

    #[test]
    fn unlinked_dash_and_gap_change_one_at_a_time() {
        assert_eq!(set_dash(&[4.0, 4.0], 0, 10.0, false), vec![10.0, 4.0]);
        assert_eq!(set_dash(&[4.0, 4.0], 1, 2.0, false), vec![4.0, 2.0]);
        assert_eq!(set_dash(&[5.0], 1, 1.0, false), vec![5.0, 1.0]);
    }

    #[test]
    fn dash_and_gap_link_when_equal_until_the_selection_sets_it() {
        assert!(dash_gap_linked(None, [4.0, 4.0]), "equal: linked by default");
        assert!(!dash_gap_linked(None, [10.0, 5.0]), "different: unlinked");
        assert!(!dash_gap_linked(Some(false), [4.0, 4.0]), "unlinked by the button");
        assert!(dash_gap_linked(Some(true), [10.0, 5.0]), "linked by the button");
    }

    #[test]
    fn each_document_and_selection_keeps_its_own_link() {
        let ids = [NodeId(1)];
        assert_eq!(dash_gap_link_id(Some(1), &ids), dash_gap_link_id(Some(1), &[NodeId(1)]));
        assert_ne!(dash_gap_link_id(Some(1), &ids), dash_gap_link_id(Some(2), &ids), "same ids, another document");
        assert_ne!(dash_gap_link_id(Some(1), &ids), dash_gap_link_id(Some(1), &[NodeId(2)]), "another selection");
        let (a, b) = (NodeId(3), NodeId(7));
        assert_eq!(dash_gap_link_id(Some(1), &[a, b]), dash_gap_link_id(Some(1), &[b, a]), "the same layers in another order");
        assert_ne!(dash_gap_link_id(Some(1), &[a, b]), dash_gap_link_id(Some(1), &[a]), "fewer layers");
    }

    #[test]
    fn fractional_dashes_show_by_language_and_keep_their_pattern() {
        let pattern = [1234.5, 2.0, 0.25, 10.0];
        assert_eq!(dashes_text(&pattern, "en"), "1234.5, 2, 0.25, 10");
        assert_eq!(dashes_text(&pattern, "de"), "1234,5; 2; 0,25; 10");
        assert_eq!(dashes_text(&pattern, "fr"), "1234,5; 2; 0,25; 10");
        for code in ["en", "de", "fr", "es-419", "pt-BR"] {
            let shown = dashes_text(&pattern, code);
            assert_eq!(parse_dashes(&shown, code).as_deref(), Some(&pattern[..]), "{shown} in {code}");
        }
    }

    #[test]
    fn a_single_dash_keeps_its_value_in_every_language() {
        for (code, shown) in [("en", "1.5"), ("de", "1,5"), ("fr", "1,5")] {
            assert_eq!(dashes_text(&[1.5], code), shown);
            assert_eq!(parse_dashes(shown, code), Some(vec![1.5]), "{shown} in {code}");
        }
        for code in ["en", "de", "fr"] {
            for pattern in [[1234.5], [0.25], [4.0]] {
                let shown = dashes_text(&pattern, code);
                assert_eq!(parse_dashes(&shown, code).as_deref(), Some(&pattern[..]), "{shown} in {code}");
            }
        }
    }

    #[test]
    fn dashes_read_commas_by_the_language() {
        // A language with a decimal point: a comma separates values.
        assert_eq!(parse_dashes("10, 20, 10", "en"), Some(vec![10.0, 20.0, 10.0]));
        assert_eq!(parse_dashes("10,20", "en"), Some(vec![10.0, 20.0]));
        assert_eq!(parse_dashes("1.5, 2", "en"), Some(vec![1.5, 2.0]));
        // A language with a decimal comma: a comma between digits is one, a comma and a space
        // separate values.
        assert_eq!(parse_dashes("10, 20, 10", "de"), Some(vec![10.0, 20.0, 10.0]));
        assert_eq!(parse_dashes("1,5, 2", "de"), Some(vec![1.5, 2.0]));
        assert_eq!(parse_dashes("1.5, 2,", "fr"), Some(vec![1.5, 2.0]));
        assert_eq!(parse_dashes("1,5,2", "de"), None);
        // A semicolon separates values in any language, a comma then being a decimal comma.
        for code in ["en", "de"] {
            assert_eq!(parse_dashes("1,5; 2", code), Some(vec![1.5, 2.0]));
            assert_eq!(parse_dashes("1.5; 2;", code), Some(vec![1.5, 2.0]));
            assert_eq!(parse_dashes("1,5,2; 3", code), None);
            assert_eq!(parse_dashes("-1; 2", code), None);
            assert_eq!(parse_dashes(" ; ", code), None);
            assert_eq!(parse_dashes("", code), None);
        }
    }

    /// Previews of more brushes than are kept keep only the latest; one out of view isn't outlined.
    #[test]
    fn brush_previews_keep_a_bounded_cache() {
        use super::{BRUSH_ART_CACHED, Brush, BrushArtCache, Color32, Id, brush_art, pos2};
        let ctx = egui::Context::default();
        let kept = || ctx.memory_mut(|m| m.data.get_temp_mut_or_default::<BrushArtCache>(Id::unique("brush_art")).len());
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let painter = ui.painter().with_clip_rect(egui::Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(100.0, 100.0)));
            let rect = |y: f32| egui::Rect::from_min_size(pos2(10.0, y), egui::vec2(64.0, 10.0));
            brush_art(&painter, rect(500.0), &Brush::new("dots"), Color32::WHITE);
            assert_eq!(kept(), 0, "out of view: not outlined");
            for seed in 0..(BRUSH_ART_CACHED as u32 + 10) {
                brush_art(&painter, rect(10.0), &Brush { seed, ..Brush::new("dots") }, Color32::WHITE);
            }
        });
        out.textures_delta.clear();
        assert_eq!(kept(), BRUSH_ART_CACHED);
    }

    /// A preview draws with a bounded number of points for its size, however detailed the brush (a
    /// saw of 500 teeth, each crossing its whole length), still covering its length; the built-in
    /// brushes stay outlined.
    #[test]
    fn brush_previews_stay_within_their_size() {
        use super::{BrushArt, BrushArtCache, BrushShape, Color32, Id, brush_art, brush_art_points, pos2};
        use figcraft_pathops::brush::PRESETS;
        let mut saw = String::from("M0 0");
        for i in 0..500 {
            saw.push_str(&format!(" L100 {} L0 {}", 2 * i + 1, 2 * i + 2));
        }
        saw.push_str(" L-10 500 Z");
        let detailed =
            super::Brush { custom: Some(Box::new(BrushShape { name: "Saw".into(), scatter: false, path: saw })), ..super::Brush::new("Saw") };
        let rect = egui::Rect::from_min_size(pos2(10.0, 10.0), egui::vec2(64.0, 10.0));
        let ctx = egui::Context::default();
        let latest = || ctx.memory_mut(|m| m.data.get_temp_mut_or_default::<BrushArtCache>(Id::unique("brush_art")).last().map(|e| e.1.clone()));
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            brush_art(ui.painter(), rect, &detailed, Color32::WHITE);
            let art = latest().unwrap();
            assert!(art.points() as f32 <= brush_art_points(rect), "{} points", art.points());
            let BrushArt::Columns(cols) = &*art else { panic!("a detailed brush is drawn by columns") };
            assert!(cols.len() as f32 >= rect.width() - 1.0, "it covers the preview's length");
            for p in PRESETS {
                brush_art(ui.painter(), rect, &super::Brush::new(p.id), Color32::WHITE);
                assert!(matches!(&*latest().unwrap(), BrushArt::Outlines(_)), "{}", p.id);
            }
        });
        out.textures_delta.clear();
    }

    /// A detailed preview drawn by columns leaves the gap between two shapes open: two bars with
    /// finely ridged outer edges, one above the other, paint nothing across the middle of the
    /// preview.
    #[test]
    fn detailed_previews_keep_their_gaps_open() {
        use super::{BrushArt, BrushArtCache, BrushShape, Color32, Id, brush_art, brush_art_points, pos2};
        // Teeth 15 deep along x 0..100, at y `edge`, deepening towards `inward`.
        let ridge = |edge: f64, inward: f64, backwards: bool| {
            (0..=500)
                .map(|i| {
                    let x = f64::from(if backwards { 500 - i } else { i }) / 5.0;
                    format!(" L{x} {}", edge + inward * 15.0 * f64::from(i % 2))
                })
                .collect::<String>()
        };
        // Bars over y 0..30 and 70..100, with a gap between them.
        let path = format!("M0 0{} L100 30 L0 30 Z M0 70 L100 70{} Z", ridge(0.0, 1.0, false), ridge(100.0, -1.0, true));
        let bars = super::Brush { custom: Some(Box::new(BrushShape { name: "Bars".into(), scatter: false, path })), ..super::Brush::new("Bars") };
        // Small, so the few points it may be outlined with run out.
        let rect = egui::Rect::from_min_size(pos2(10.0, 10.0), egui::vec2(16.0, 4.0));
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            brush_art(ui.painter(), rect, &bars, Color32::WHITE);
            let art =
                ctx.memory_mut(|m| m.data.get_temp_mut_or_default::<BrushArtCache>(Id::unique("brush_art")).last().map(|e| e.1.clone())).unwrap();
            assert!(art.points() as f32 <= brush_art_points(rect), "{} points", art.points());
            let BrushArt::Columns(cols) = &*art else { panic!("a detailed brush is drawn by columns") };
            // Inside the bars' ends, where the stretch shape is at its full height.
            let inner: Vec<_> = cols.iter().filter(|c| c.0 > 2.0 && c.0 < 13.0).collect();
            assert!(!inner.is_empty());
            for (x, top, bottom) in inner {
                assert!(!(*top < 0.0 && *bottom > 0.0), "column {x} paints across the gap: {top}..{bottom}");
            }
            assert!(cols.iter().any(|c| c.2 < 0.0) && cols.iter().any(|c| c.1 > 0.0), "both bars are painted");
        });
        out.textures_delta.clear();
    }

    /// A saved brush named like another row of the brush picker is told apart from it; any other
    /// name shows as it is.
    #[test]
    fn saved_brushes_named_like_a_picker_row_are_qualified() {
        use super::saved_brush_label;
        for name in ["None", "none ", "Save as scatter brush", super::tr(figcraft_pathops::brush::PRESETS[0].label)] {
            let label = saved_brush_label(name);
            assert!(label.contains(name.trim()) && label.trim() != name.trim(), "{name:?}: {label:?}");
        }
        assert_eq!(saved_brush_label("Star"), "Star");
    }

    #[test]
    fn the_dashes_hint_names_the_separator_the_field_shows() {
        assert!(dashes_hint("en").ends_with("commas"));
        assert!(dashes_hint("de").ends_with("semicolons"));
        assert!(dashes_hint("fr").ends_with("semicolons"));
    }
}
