use crate::controls::EditorUi as _;
use std::sync::Arc;

use figcraft_doc::geom::CornerStyle;

use super::menu::{blend_menu, context_popup, menu_check, menu_item, menu_popup, preview_blend, row, row_context_menu, row_target};
use super::stroke::settings_toggle;
use super::{
    Align2, BlendMode, CornerRadius, Document, Edit, FIELD_H, FieldEdit, FigApp, Icon, Id, Lead, ListDrag, MaskType, Node, NodeId, NodeKind, Paint,
    PaintKind, Rect, Sense, StrokeAlign, StyleSlot, Tip, Tokens, Ui, Value, VariableType, common, icons, json, moved_index, pos2, regular,
    removed_index, style_picker, tr, trf, vec2, widgets,
};
use crate::property_rows::PropertyKind;

/// Draw visibility/blend/mask, opacity, uniform or per-corner radius, corner smoothing and
/// the blend-mode row.
pub(super) fn appearance(app: &mut FigApp, ui: &mut Ui, doc: &Document, sel: &[NodeId]) {
    let ids = sel.to_vec();
    let visible = common(doc, sel, |n| n.visible).unwrap_or(true);
    let hdr = widgets::section_header(
        ui,
        tr("Appearance"),
        &[
            (if visible { Icon::Eye } else { Icon::EyeOff }, crate::shortcuts::tip(tr("Show/Hide"), "object.toggleVisible")),
            (Icon::Variable, tr("Apply variable to visibility")),
            (Icon::Blend, tr("Blend mode")),
        ],
        false,
    );
    if hdr == Some(0) {
        app.run("object.toggleVisible", json!({"ids": ids}));
    }
    if hdr == Some(1) {
        crate::variable_ui::open_at_pointer(ui, &ids, "visible", VariableType::Boolean);
    }
    if hdr == Some(2) {
        ui.data_mut(|d| d.insert_temp(Id::unique("blend_open"), !d.get_temp::<bool>(Id::unique("blend_open")).unwrap_or(false)));
    }
    let col = widgets::col_width(ui.available_width());
    crate::variable_ui::bound_row(app, ui, &ids, "visible", VariableType::Boolean, Lead::Icon(Icon::Eye, tr("Visible")), col * 2.0 + 8.0);
    // Masks: how they mask.
    if crate::selection_cache::every(doc, sel, |n| n.is_mask) {
        let mt = common(doc, sel, |n| n.mask_type);
        widgets::sublabels(ui, tr("Mask"), None);
        row(ui, 32.0, |ui| {
            let resp = widgets::dropdown(ui, mt.map(|m| tr(m.label())).unwrap_or(tr("Mixed")), col * 2.0 + 8.0, Some(Icon::Mask));
            menu_popup(&resp).show(|ui| {
                for m in MaskType::ALL {
                    if menu_item(ui, tr(m.label()), "") {
                        app.set_props(&ids, json!({"maskType": m.id()}));
                        ui.close();
                    }
                }
            });
        });
        let shown = common(doc, sel, |n| n.show_mask);
        row(ui, 32.0, |ui| {
            if widgets::checkbox_tri(ui, shown, tr("Show mask")) {
                app.set_props(&ids, json!({"showMask": shown != Some(true)}));
            }
        });
    }
    let op_of = |n: &Node| (f64::from(n.opacity) * 100.0).round();
    let op = common(doc, sel, op_of);
    let radius_ok = crate::selection_cache::every(doc, sel, |n| n.kind.has_corner_radius());
    // Only rectangles and frames round each corner on its own; a boolean group has one radius for
    // every sharp corner of its result.
    let indep_ok = radius_ok && crate::selection_cache::every(doc, sel, |n| n.kind.has_independent_corners());
    // For polygons, stars, boolean groups and closed vectors the same panel holds only the Corner
    // smoothing row.
    let smooth_ok = radius_ok && crate::selection_cache::every(doc, sel, |n| n.kind.has_corner_smoothing());
    // A layer with one radius (polygon, star, boolean group, vector) draws its first one, whatever
    // the other three hold; a rectangle or frame shows a value only when its four corners agree.
    let shown = |n: &Node| if n.kind.has_independent_corners() { n.corners.uniform() } else { n.corners.radii.first().copied() };
    let r = common(doc, sel, |n| shown(n).map(|r| (r * 100.0).round() / 100.0));
    widgets::sublabels(ui, tr("Opacity"), radius_ok.then_some(tr("Corner radius")));
    row(ui, 32.0, |ui| {
        let lead = Lead::Icon(Icon::Opacity, tr("Opacity"));
        let e = crate::variable_ui::number_field_mixed(app, ui, &ids, "opacity", Id::unique("ap_op"), lead, op, "%", col);
        // Each layer's own opacity, not the rounded one the field shows, is what a Mixed edit
        // starts from.
        app.field_of(&ids, "opacity", e, |_, n| f64::from(n.opacity) * 100.0, |v| json!((v / 100.0).clamp(0.0, 1.0)));
        if radius_ok {
            let e = crate::variable_ui::number_field_mixed(
                app,
                ui,
                &ids,
                "cornerRadius",
                Id::unique("ap_rad"),
                Lead::Icon(Icon::CornerRadius, tr("Corner radius")),
                r.flatten(),
                "",
                col,
            );
            // A relative edit starts from the radius shown; a rectangle with differing corners
            // starts from its largest.
            let radius_of = |_: &Document, n: &Node| shown(n).unwrap_or_else(|| n.corners.radii.iter().copied().fold(0.0, f64::max));
            app.field_of(&ids, "cornerRadius", e, radius_of, |v| json!(v.max(0.0)));
            let open = ui.data(|d| d.get_temp::<bool>(Id::unique("indep_corners"))).unwrap_or(false);
            // Polygons, stars and boolean groups have no corners of their own: the button opens only
            // Corner smoothing.
            let tip = if indep_ok { tr("Individual corners") } else { tr("Corner smoothing") };
            if smooth_ok && icons::button(ui, Icon::IndependentCorners, 24.0, open, tip).clicked() {
                ui.data_mut(|d| d.insert_temp(Id::unique("indep_corners"), !open));
            }
        }
    });
    if smooth_ok && ui.data(|d| d.get_temp::<bool>(Id::unique("indep_corners"))).unwrap_or(false) {
        if indep_ok {
            let style = common(doc, sel, |n| n.corners.style);
            let label = |style| match style {
                CornerStyle::Round => tr("Round|corner"),
                CornerStyle::Chamfer => tr("Chamfered|corner"),
                CornerStyle::Concave => tr("Concave|corner"),
                CornerStyle::Notch => tr("Notched|corner"),
            };
            widgets::sublabels(ui, tr("Corner style"), None);
            row(ui, 32.0, |ui| {
                let resp = widgets::dropdown(ui, style.map(label).unwrap_or(tr("Mixed")), col * 2.0 + 8.0, Some(Icon::CornerRadius));
                menu_popup(&resp).show(|ui| {
                    for choice in [CornerStyle::Round, CornerStyle::Chamfer, CornerStyle::Concave, CornerStyle::Notch] {
                        if menu_check(ui, style == Some(choice), label(choice), "") {
                            app.set_props(&ids, json!({"cornerStyle": choice}));
                            ui.close();
                        }
                    }
                });
            });
        }
        let radii = common(doc, sel, |n| n.corners.radii);
        // `k` indexes `radii` ([top left, top right, bottom right, bottom left]); the fields sit
        // where their corners are: top left, top right / bottom left, bottom right.
        let corners = [
            ("topLeftRadius", tr("Top left radius"), Icon::CornerTopLeft, 0),
            ("topRightRadius", tr("Top right radius"), Icon::CornerTopRight, 1),
            ("bottomLeftRadius", tr("Bottom left radius"), Icon::CornerBottomLeft, 3),
            ("bottomRightRadius", tr("Bottom right radius"), Icon::CornerBottomRight, 2),
        ];
        // Polygons and stars have one radius, so no field per corner.
        for pair in corners.chunks(2).filter(|_| indep_ok) {
            row(ui, 32.0, |ui| {
                for (key, name, icon, k) in pair {
                    let e = crate::variable_ui::number_field(
                        app,
                        ui,
                        &ids,
                        key,
                        Id::unique(("corner", *k)),
                        Lead::Icon(*icon, name),
                        radii.map(|r| r[*k]),
                        "",
                        col,
                    );
                    app.field(&ids, key, e, |v| json!(v.max(0.0)));
                }
            });
        }
        if crate::selection_cache::every(doc, sel, |n| n.corners.style.is_round()) {
            let sm = common(doc, sel, |n| n.corners.smoothing * 100.0);
            widgets::sublabels(ui, tr("Corner smoothing"), None);
            row(ui, 32.0, |ui| {
                let e =
                    widgets::number_field(ui, Id::unique("smoothing"), Lead::Icon(Icon::CornerSmoothing, tr("Corner smoothing")), sm, "%", col, 1.0);
                app.field(&ids, "cornerSmoothing", e, |v| json!((v / 100.0).clamp(0.0, 1.0)));
                if widgets::button(ui, tr("iOS"), false, true).on_hover_text(tr("Set corner smoothing to 60%")).clicked() {
                    app.set_props(&ids, json!({"cornerSmoothing": 0.6}));
                }
            });
        }
    }
    let blend = common(doc, sel, |n| n.blend);
    let show_blend = ui.data(|d| d.get_temp::<bool>(Id::unique("blend_open"))).unwrap_or(false)
        || blend.is_some_and(|b| !matches!(b, BlendMode::Normal | BlendMode::PassThrough));
    if show_blend {
        widgets::sublabels(ui, tr("Blend mode"), None);
        row(ui, 32.0, |ui| {
            let label = blend.map(|b| tr(b.label())).unwrap_or(tr("Mixed"));
            let resp = widgets::dropdown(ui, label, col * 2.0 + 8.0, Some(Icon::Blend));
            menu_popup(&resp).width(200.0).show(|ui| {
                let ctx = ui.ctx().clone();
                if let Some(b) = blend_menu(ui, true, |b| preview_blend(app, &ctx, &ids, b)) {
                    app.set_props(&ids, json!({"blend": b.label()}));
                }
            });
        });
    }
    ui.add_space(8.0);
}

/// The variable modes of the selected frames (sections, components, instances): a row per
/// collection with more than one mode, Auto (the mode the layer inherits from its parent) or a mode
/// of its own (`variable.setMode`). Collections from enabled libraries follow under their
/// library's name (`library.setVariableMode` copies the collection in). Returns whether it showed.
pub(super) fn variable_modes(app: &mut FigApp, ui: &mut Ui, doc: &Document, sel: &[NodeId]) -> bool {
    if !crate::selection_cache::every(doc, sel, |n| n.kind.is_frame_like()) {
        return false;
    }
    mode_section(app, ui, doc, sel, false)
}

/// The same section for the current page, with nothing selected: Auto there is the collection's
/// default mode, and a pick sets the page's own (`variable.setMode` without layers).
pub(super) fn page_variable_modes(app: &mut FigApp, ui: &mut Ui, doc: &Document, page: NodeId) -> bool {
    mode_section(app, ui, doc, &[page], true)
}

/// The Variable modes section of `sel` (the page when `on_page`): one row per multi-mode collection.
fn mode_section(app: &mut FigApp, ui: &mut Ui, doc: &Document, sel: &[NodeId], on_page: bool) -> bool {
    let libs = crate::variable_ui::libraries(app, doc);
    let rows = crate::variable_ui::mode_rows(doc, &libs);
    if rows.is_empty() {
        return false;
    }
    let t = Tokens::get(ui.ctx());
    widgets::section_header(ui, tr("Variable modes"), &[], false);
    // The collection's name, then a wider mode picker ("Auto (Light)") across both field columns.
    let col = widgets::col_width(ui.available_width());
    let (name_w, pick_w) = ((col * 0.7).round(), (col * 1.3).round());
    // Auto resolves as for the first selected layer: from its parent, or an instance's main.
    let parent_modes = sel.first().map(|i| doc.inherited_modes(*i)).unwrap_or_default();
    let mut group = None;
    for r in &rows {
        let c = r.coll;
        // Library collections under their library's name.
        if r.library != group {
            group = r.library;
            if let Some((_, lib)) = r.library {
                widgets::sublabels(ui, lib, None);
            }
        }
        let name_of = |m: &str| c.modes.iter().find(|x| x.id == m).map_or("", |x| x.name.as_str());
        // Each layer's own mode (None: Auto); None overall when they differ.
        let own = match r.local {
            Some(l) => common(doc, sel, |n| n.var_modes.get(l).cloned()),
            None => Some(None),
        };
        let inherited = r.local.and_then(|l| parent_modes.get(l)).or(c.default_mode()).map_or("", |m| name_of(m));
        let auto = trf("Auto ({mode})", &[("mode", &inherited)]);
        let label = match &own {
            Some(Some(m)) => name_of(m).to_string(),
            Some(None) => auto.clone(),
            None => tr("Mixed").into(),
        };
        let hover = match r.library {
            Some((_, lib)) => trf("{name} (from {library})", &[("name", &c.name), ("library", &lib)]),
            None => c.name.clone(),
        };
        row(ui, 32.0, |ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(name_w, FIELD_H), Sense::hover());
            let name = widgets::elide(ui, &c.name, name_w);
            ui.painter().text(pos2(rect.min.x, rect.center().y), Align2::LEFT_CENTER, &name, regular(11.0), t.text);
            if name != c.name || r.library.is_some() {
                ui.interact(rect, Id::unique(("var_mode_name", &c.id)), Sense::hover()).on_hover_text(&hover);
            }
            let resp = widgets::dropdown(ui, &label, pick_w, None);
            menu_popup(&resp).width(180.0).show(|ui| {
                let mut pick = None;
                if menu_check(ui, own == Some(None), &auto, "") {
                    pick = Some(Value::Null);
                }
                ui.rule();
                for m in &c.modes {
                    if menu_check(ui, own.as_ref().is_some_and(|o| o.as_ref() == Some(&m.id)), &m.name, "") {
                        pick = Some(json!(m.id));
                    }
                }
                if let Some(mode) = pick {
                    set_variable_mode(app, if on_page { &[] } else { sel }, r, mode);
                    ui.close();
                }
            });
        });
    }
    ui.add_space(8.0);
    true
}

/// Set `sel`'s mode of the collection of `row` (`mode` null: Auto; no `sel`: the page's). A library collection goes
/// through `library.setVariableMode` (copying it in); Auto on one never used here is already so.
fn set_variable_mode(app: &mut FigApp, sel: &[NodeId], row: &crate::variable_ui::ModeRow, mode: Value) {
    match (row.library, row.key, row.local) {
        (Some((lib, _)), Some(key), _) if !mode.is_null() => {
            let mut p = json!({"library": lib, "collection": key, "mode": mode});
            if !sel.is_empty() {
                p["ids"] = json!(sel);
            }
            app.run("library.setVariableMode", p);
        }
        (_, _, Some(local)) => {
            let mut p = json!({"collection": local, "mode": mode});
            if !sel.is_empty() {
                p["ids"] = json!(sel);
            }
            app.run("variable.setMode", p);
        }
        _ => {}
    }
}

/// While a range of text is selected, the Fill section edits that range's colour.
fn range_fill(app: &mut FigApp, ui: &mut Ui, doc: &Document, id: NodeId, start: usize, end: usize) {
    let t = Tokens::get(ui.ctx());
    widgets::section_header(ui, tr("Fill"), &[], false);
    let target = crate::colorpicker::PickerTarget::TextRange { id, start, end };
    let parts = range_parts(doc, id, start, end);
    // The fills over the range, if every character shares them.
    let fills: Option<Vec<Paint>> = parts.first().map(|(.., f)| f.clone()).filter(|f| parts.iter().all(|(.., g)| g == f));
    let shown = shared_opacity(&parts);
    let opacity_id = range_opacity_id(app, (id, start, end));
    // The paint the row shows can be kept out of exports, as on a fill row.
    let paint = fills.as_ref().and_then(|f| f.first());
    let no_fill = fills.as_ref().is_some_and(Vec::is_empty);
    row(ui, 32.0, |ui| {
        let w = ui.available_width() - if paint.is_some() { 56.0 } else { 28.0 };
        // A widget's plugin owns its field until editing ends.
        let off = if figcraft_engine::textedit::is_widget_field(&app.session) {
            Some(tr("Not available in a widget's field"))
        } else if no_fill {
            Some(tr("The selected characters have no fill"))
        } else {
            None
        };
        let op = (shown, off);
        let (swatch, e) = widgets::paint_field_of(ui, Id::unique("range_swatch"), opacity_id, paint, op, w, |child, text_r| {
            let y = child.max_rect().center().y;
            match paint {
                Some(p) => match p.solid_color() {
                    Some(c) => {
                        if let Some(h) = widgets::text_field_inline_named(
                            child,
                            opacity_id.with("hex"),
                            &c.to_hex(),
                            text_r.shrink2(vec2(0.0, 4.0)),
                            regular(11.0),
                            tr("Hex"),
                        ) && let Some(nc) = figcraft_color::Color::from_hex_or_name(&h)
                        {
                            // Only the colour changes, as `fill.set {color}` does: the paint keeps its
                            // opacity, blend, visibility and export setting, and the list its others.
                            let mut list = fills.clone().unwrap_or_default();
                            if let Some(first) = list.first_mut() {
                                first.kind = PaintKind::Solid { color: nc.with_alpha(1.0) };
                                if nc.a < 1.0 {
                                    (first.opacity, first.color_alpha) = (nc.a, nc.a);
                                }
                            }
                            app.run("text.style", json!({"id": id, "start": start, "end": end, "textFills": list}));
                        }
                    }
                    None => {
                        child.painter().text(pos2(text_r.min.x, y), Align2::LEFT_CENTER, paint_label(p), regular(11.0), t.text);
                    }
                },
                None => {
                    let label = if no_fill { tr("None") } else { tr("Mixed") };
                    child.painter().text(pos2(text_r.min.x, y), Align2::LEFT_CENTER, label, regular(11.0), t.text_secondary);
                    // The word opens the picker too, as the swatch does.
                    let response = child.interact(text_r, Id::unique("range_mixed"), Sense::click());
                    app.picker_control(target.clone(), &response);
                }
            }
        });
        if no_fill {
            crate::a11y::color(&swatch, tr("Edit colour"), tr("None"));
        }
        crate::home::focus_ring(ui, &t, swatch.rect, &swatch, 4);
        app.picker_control(target.clone(), &swatch);
        if let Some(e) = e {
            set_range_opacity(app, ui.ctx(), (id, start, end), e);
        }
        if let Some(first) = paint {
            let label = tr("Hide from exports");
            let hidden = !first.show_in_export;
            let r = icons::button(ui, Icon::Export, 24.0, hidden, label);
            crate::a11y::toggle(&r, label, hidden);
            // The paints match across this range. Read them after the opacity field commits on click-away.
            if r.clicked()
                && let Some(mut list) = app.session.doc().ok().and_then(|d| crate::colorpicker::range_fills(d, id, start))
                && let Some(first) = list.first_mut()
            {
                first.show_in_export = !first.show_in_export;
                app.run("text.style", json!({"id": id, "start": start, "end": end, "textFills": list}));
            }
        }
        // Back to the layer's fill.
        if icons::button(ui, Icon::Detach, 24.0, false, tr("Use the layer's fill")).clicked() {
            app.run("text.style", json!({"id": id, "start": start, "end": end, "textFills": null}));
        }
    });
}

fn range_opacity_id(app: &FigApp, range: (NodeId, usize, usize)) -> Id {
    Id::unique(("range_op", app.session.ds().ok().map(|d| d.uid), range))
}

/// The shared opacity of the first paints of the range, as a percentage.
fn shared_opacity(parts: &[(usize, usize, Vec<Paint>)]) -> Option<f64> {
    let opacity = parts.first()?.2.first()?.opacity;
    parts.iter().all(|(.., f)| f.first().is_some_and(|p| p.opacity == opacity)).then_some(f64::from(opacity) * 100.0)
}

/// Commit the range's typed opacity on a press elsewhere, once a frame before any panel draws: a
/// click on another layer, page, file or tab removes the row before its editor sees focus loss.
pub(crate) fn commit_range_opacity(app: &mut FigApp, ui: &mut Ui) {
    let Some(range @ (id, start, end)) = crate::typography::formatting_range(app, ui).filter(|(_, a, b)| a < b) else { return };
    let value = || shared_opacity(&range_parts(app.session.doc().ok()?, id, start, end));
    if let Some(edit) = widgets::commit_number_draft(ui, range_opacity_id(app, range), value, "%") {
        set_range_opacity(app, ui.ctx(), range, edit);
    }
}

/// The fills each part of text `id`'s range `start..end` paints with (its own, else the layer's):
/// one entry per stretch of characters that share them, clipped to the range.
pub(crate) fn range_parts(doc: &Document, id: NodeId, start: usize, end: usize) -> Vec<(usize, usize, Vec<Paint>)> {
    let layer = doc.node(id).map(|n| n.fills.clone()).unwrap_or_default();
    merged(own_parts(doc, id, start, end).into_iter().map(|(s, e, f)| (s, e, f.unwrap_or_else(|| layer.clone()))))
}

/// As [`range_parts`], with each stretch's fills of its own (None: it takes the layer's).
fn own_parts(doc: &Document, id: NodeId, start: usize, end: usize) -> Vec<(usize, usize, Option<Vec<Paint>>)> {
    let Some(tx) = doc.node(id).and_then(|n| n.kind.text()) else { return Vec::new() };
    merged(tx.spans().into_iter().filter(|(s, e, _)| *s < end && *e > start).map(|(s, e, st)| (s.max(start), e.min(end), st.fills.clone())))
}

/// Join adjacent stretches with equal values.
fn merged<T: PartialEq>(parts: impl Iterator<Item = (usize, usize, T)>) -> Vec<(usize, usize, T)> {
    let mut out: Vec<(usize, usize, T)> = Vec::new();
    for (s, e, v) in parts {
        match out.last_mut() {
            Some(last) if last.1 == s && last.2 == v => last.1 = e,
            _ => out.push((s, e, v)),
        }
    }
    out
}

/// Apply a percentage to each span's first paint. All spans and live scrub frames share an undo
/// step, separate from the typing on either side of the edit.
fn set_range_opacity(app: &mut FigApp, ctx: &egui::Context, range: (NodeId, usize, usize), edit: Edit) {
    use figcraft_engine::textedit;
    const LABEL: &str = "Opacity";
    let (id, start, end) = range;
    if textedit::is_widget_field(&app.session) {
        return;
    }
    let Ok(ds) = app.session.ds() else { return };
    let (open, ours) = (ds.interaction.is_some(), ds.interaction.as_ref().is_some_and(|it| it.label == LABEL));
    let scrub = match edit {
        Edit::All(FieldEdit::Scrub(v, done)) | Edit::EachScrub(v, done) => Some((v, done)),
        _ => None,
    };
    let start_key = range_opacity_id(app, range).with("scrub_start");
    // A drag's first frame: it keeps a mark until released, and its step is open while it lasts.
    let first_frame = scrub.is_some_and(|(_, released)| {
        let key = range_opacity_id(app, range).with("scrub_on");
        ctx.data_mut(|d| {
            let first = d.remove_temp::<bool>(key).is_none() || !ours;
            if !released {
                d.insert_temp(key, true);
            }
            first
        })
    });
    if open && !ours && !textedit::checkpoint(&mut app.session).unwrap_or(false) {
        let _ = app.session.commit_interaction();
    }
    // Another command's edit during a drag is made as if before it, in a step of its own.
    let begun = if scrub.is_some() { app.session.begin_settling_interaction(LABEL) } else { app.session.begin_interaction(LABEL) };
    if let Err(e) = begun {
        if scrub.is_none() {
            app.failed("text.style", &e);
        }
        let _ = textedit::resume(&mut app.session);
        return;
    }
    // Each frame of a drag sets the range's fills from the step's start, and a relative drag's
    // delta goes to each part's opacity as the drag began.
    let Some(base) = app.session.ds().ok().and_then(|d| d.interaction.as_ref()).map(|it| it.doc.clone()) else { return };
    let began = ctx.data_mut(|d| {
        if first_frame || scrub.is_none() {
            d.remove_temp::<Arc<Document>>(start_key);
        }
        if first_frame && scrub.is_some_and(|(_, released)| !released) {
            d.insert_temp(start_key, base.clone());
        }
        d.get_temp::<Arc<Document>>(start_key)
    });
    let began = began.as_deref().map_or_else(Vec::new, |d| range_parts(d, id, start, end));
    let layer = base.node(id).map(|n| n.fills.clone()).unwrap_or_default();
    // Cut where the parts began, so parts an outside edit merged keep their own start.
    let parts = own_parts(&base, id, start, end).into_iter().flat_map(|(s, e, own)| {
        let cuts = began.iter().map(|(a, ..)| *a).filter(|a| s < *a && *a < e);
        let ends: Vec<usize> = cuts.chain([e]).collect();
        let starts = std::iter::once(s).chain(ends.clone());
        starts.zip(ends).map(move |(a, b)| (a, b, own.clone()))
    });
    for (s, e, own) in parts {
        let mut list = own.clone().unwrap_or_else(|| layer.clone());
        let at_start = began.iter().find(|(a, b, _)| *a <= s && s < *b).and_then(|(.., f)| f.first()).map(|p| p.opacity);
        let opacity = list.first().and_then(|first| {
            let current = f64::from(at_start.unwrap_or(first.opacity)) * 100.0;
            let pct = match edit {
                Edit::All(FieldEdit::Set(v) | FieldEdit::Scrub(v, _)) => Some(v),
                Edit::Each(rel) => rel.apply(current),
                Edit::EachScrub(by, _) => (by != 0.0).then_some(current + by),
            };
            pct.map(|p| (p / 100.0).clamp(0.0, 1.0) as f32).filter(|o| *o != first.opacity)
        });
        // A span whose opacity stays keeps its fills, inherited ones too.
        let target = match (opacity, list.first_mut()) {
            (Some(o), Some(first)) => {
                // As `fill.set {opacity}`: all of it is the paint's own then.
                (first.opacity, first.color_alpha) = (o, 1.0);
                Some(list)
            }
            _ => own,
        };
        if app.session.doc().is_ok_and(|d| own_parts(d, id, s, e) == [(s, e, target.clone())]) {
            continue;
        }
        let params = json!({"id": id, "start": s, "end": e, "textFills": target});
        if scrub.is_none() {
            app.run("text.style", params);
        } else {
            let _ = app.session.execute_in_gesture("text.style", &params);
        }
    }
    if scrub.is_none_or(|(_, released)| released) {
        ctx.data_mut(|d| d.remove_temp::<Arc<Document>>(start_key));
        finish_range_opacity(app, range);
    }
}

/// End the step; a drag that left the range's fills as they were (its parts may be split) is none.
fn finish_range_opacity(app: &mut FigApp, (id, start, end): (NodeId, usize, usize)) {
    let unchanged = app.session.ds().ok().is_some_and(|ds| {
        ds.interaction
            .as_ref()
            .is_some_and(|it| it.selection == ds.selection && own_parts(&it.doc, id, start, end) == own_parts(&ds.doc, id, start, end))
    });
    let _ = if unchanged { app.session.cancel_interaction() } else { app.session.commit_interaction() };
    let _ = figcraft_engine::textedit::resume(&mut app.session);
}

/// After one handle moves the gradients differ. Reopen them without replacing the layers'
/// paints. Only offer slots that are gradients on every layer.
fn mixed_gradients(app: &mut FigApp, ui: &mut Ui, doc: &Document, ids: &[NodeId], fills: bool) {
    let &[first, _, ..] = ids else { return };
    let paints = |id| doc.node(id).map(|n| if fills { &n.fills } else { &n.strokes });
    let Some(list) = paints(first) else { return };
    for i in (0..list.len()).rev() {
        let gradient = |&id| matches!(paints(id).and_then(|list| list.get(i)).map(|p| &p.kind), Some(PaintKind::Gradient(_)));
        if !ids.iter().all(gradient) {
            continue;
        }
        let label = format!("{} {}", tr("Gradient"), i + 1);
        let response = widgets::button(ui, &label, false, true);
        app.picker_control(crate::colorpicker::PickerTarget::Paint { fills, index: i, ids: ids.to_vec() }, &response);
        if response.clicked() && app.ui.picker.is_some() {
            app.ui.gradient_layer = Some(first);
        }
    }
}

/// Draw a selected-text range fill, or the fill/stroke paint rows with add, style, reorder,
/// stroke align/weight, per-side weights and advanced stroke settings.
/// `keyframe` is the layer whose motion keys this list (Motion mode): the first solid paint's row
/// then shows its colour at the playhead and carries a keyframe diamond. `None` in the Design panel.
pub(crate) fn paints(app: &mut FigApp, ui: &mut Ui, doc: &Document, sel: &[NodeId], fills: bool, keyframe: Option<NodeId>) {
    if fills
        && let Some((id, a, b)) = crate::typography::formatting_range(app, ui)
        && a < b
        && sel.contains(&id)
    {
        range_fill(app, ui, doc, id, a, b);
        return;
    }
    let t = Tokens::get(ui.ctx());
    let ids = sel.to_vec();
    // Regions selected in vector edit mode, in one edited layer or several: their own fills
    // (#1875); the fill commands edit those too.
    let region_list = if fills { figcraft_engine::vectoredit::selected_regions_fills(&app.session, sel) } else { None };
    // The fill style, a variable bound to the layer's fill and the image crop are the layer's:
    // they stay off a region's rows.
    let region = region_list.is_some();
    // Else a text's fills are what its characters show: one list they share, or mixed (#1856).
    let list = region_list.unwrap_or_else(|| {
        common(doc, sel, |n| if fills { figcraft_engine::cmd::lists::character_fills(n) } else { Some(n.strokes.clone()) }).flatten()
    });
    let title = if fills { tr("Fill") } else { tr("Stroke") };
    let empty = list.as_ref().is_none_or(|l| l.is_empty());
    let slot = if fills { StyleSlot::Fill } else { StyleSlot::Stroke };
    // The section's right-click menu adds the copied paint (`fill.paste` / `stroke.paste`).
    let paste = if fills { tr("Paste fill") } else { tr("Paste stroke") };
    let add = (Icon::Plus, if fills { tr("Add fill") } else { tr("Add stroke") });
    let buttons = if region { vec![add] } else { vec![(Icon::Styles, tr("Styles")), add] };
    let (clicked, header) = widgets::section_header_resp(ui, title, &buttons, empty);
    if let Some(i) = clicked {
        if buttons.get(i).is_some_and(|(icon, _)| *icon == Icon::Plus) {
            // The new paint goes on top and its picker opens; on a mixed selection it replaces every
            // layer's paints, so the one paint they then share is edited across them all (#2973).
            if app.run(if fills { "fill.add" } else { "stroke.add" }, json!({"ids": ids, "replace": list.is_none()})).is_some() {
                let index = list.as_ref().map_or(0, |l| l.len());
                app.open_picker(crate::colorpicker::PickerTarget::Paint { fills, index, ids: ids.clone() }, Some(header.rect));
            }
        } else {
            style_picker::open(app, ui, &ids, slot);
        }
    }
    context_popup(&header).show(|ui| {
        if app.session.clipboard.paint.as_ref().is_some_and(|(f, _)| *f == fills) && menu_item(ui, paste, "") {
            app.run(if fills { "fill.paste" } else { "stroke.paste" }, json!({"ids": ids}));
            ui.close();
        }
    });
    // A linked colour style shows in its paints' rows, its name where a paint's hex value is (a
    // colour variable bound to the paint keeps its name there), not on a row of its own above
    // them, which read as a second colour (#3624). The rows keep their actions. Motion mode keeps
    // the style's own row: its paint rows show the colours the keyframes animate. So does a text
    // whose characters have fills of their own: its rows show those, without the layer's style
    // or a variable bound to the layer's fill (their image controls still edit them).
    let source = if region {
        PaintSource::Regions
    } else if !fills || sel.iter().all(|id| doc.node(*id).is_none_or(layer_fills_shown)) {
        PaintSource::Layer
    } else {
        PaintSource::Characters
    };
    let linked = if source != PaintSource::Layer || keyframe.is_some() || empty {
        None
    } else {
        common(doc, sel, |n| if fills { n.styles.fill.clone() } else { n.styles.stroke.clone() })
            .flatten()
            .map(|id| doc.style(&id).map_or_else(|| tr("Missing style").to_string(), |s| s.name.clone()))
    };
    if !region && linked.is_none() {
        style_picker::chip(app, ui, doc, &ids, slot);
    }
    match &list {
        None => {
            if source == PaintSource::Characters {
                row(ui, 24.0, |ui| widgets::label(ui, tr("Mixed"), t.text_secondary));
            }
            if source == PaintSource::Layer {
                mixed_gradients(app, ui, doc, sel, fills);
            }
            widgets::note(ui, tr("Click + to replace mixed content"), t.text_secondary);
        }
        Some(l) => {
            // The last paint is on top: shown first. Rows drag to reorder.
            let mut drag = ListDrag::new(ui, if fills { "fills" } else { "strokes" });
            // Only the first solid paint's colour is animatable.
            let first_solid = l.iter().position(|p| matches!(p.kind, PaintKind::Solid { .. }));
            for (i, p) in l.iter().enumerate().rev() {
                let animated = keyframe.is_some() && first_solid == Some(i);
                let r = paint_row(app, ui, &ids, i, p, fills, source, keyframe, animated, linked.as_deref());
                if drag.row_clicked(ui, i, r, r, || paint_label(p)) {
                    crate::property_rows::click(app, if fills { PropertyKind::Fill } else { PropertyKind::Stroke }, i, &ids, r);
                }
            }
            if let Some((from, to)) = drag.finish(ui) {
                app.run(if fills { "fill.move" } else { "stroke.move" }, json!({"ids": ids, "from": from, "to": to}));
                crate::property_rows::follow(app, if fills { PropertyKind::Fill } else { PropertyKind::Stroke }, from, Some(to));
                // An open colour picker keeps editing the paint it was on.
                if let Some(crate::colorpicker::PickerTarget::Paint { fills: f, index, .. }) = &mut app.ui.picker
                    && *f == fills
                {
                    *index = moved_index(*index, from, to);
                }
            }
        }
    }
    if !fills && !empty {
        let weight = common(doc, sel, |n| n.stroke.weight);
        let align = common(doc, sel, |n| n.stroke.align);
        row(ui, 32.0, |ui| {
            // The row is the panel's width: the two fields split what the buttons at its end leave,
            // so the align field and the weight field are the same column (76 at the default width
            // with two buttons, 88 with one). The buttons are 24 pt each, 4 apart on the icon grid.
            let sided = crate::selection_cache::every(doc, sel, |n| n.kind.is_frame_like() || matches!(n.kind, NodeKind::Rectangle));
            let group = if sided { 24.0 + 4.0 + 24.0 } else { 24.0 };
            let field_w = ((ui.available_width() - widgets::GUTTER * 2.0 - group) / 2.0).max(40.0);
            let resp = widgets::dropdown(
                ui,
                match align {
                    Some(StrokeAlign::Inside) => tr("Inside"),
                    Some(StrokeAlign::Center) => tr("Center"),
                    Some(StrokeAlign::Outside) => tr("Outside"),
                    None => tr("Mixed"),
                },
                field_w,
                None,
            );
            menu_popup(&resp).show(|ui| {
                for (l, v) in [(tr("Inside"), "inside"), (tr("Center"), "center"), (tr("Outside"), "outside")] {
                    if menu_item(ui, l, "") {
                        app.set_props(&ids, json!({"strokeAlign": v}));
                        ui.close();
                    }
                }
            });
            let e = crate::variable_ui::number_field_mixed(
                app,
                ui,
                &ids,
                "strokeWeight",
                Id::unique("stroke_w"),
                Lead::Icon(Icon::Menu, tr("Stroke weight")),
                weight,
                "",
                field_w,
            );
            app.field_of(&ids, "strokeWeight", e, |_, n| n.stroke.weight, |v| json!(v.max(0.0)));
            if sided {
                // The two buttons are one group on the row's right edge: 24 each, 4 between them.
                widgets::tight_end(ui, |ui| {
                    let sides_btn = icons::button(ui, Icon::IndependentCorners, 24.0, false, tr("Individual strokes"));
                    menu_popup(&sides_btn).show(|ui| {
                        let w = weight.unwrap_or(1.0);
                        for (l, v) in [
                            (tr("All"), Value::Null),
                            (tr("Top"), json!([w, 0.0, 0.0, 0.0])),
                            (tr("Right"), json!([0.0, w, 0.0, 0.0])),
                            (tr("Bottom"), json!([0.0, 0.0, w, 0.0])),
                            (tr("Left"), json!([0.0, 0.0, 0.0, w])),
                            (tr("Custom"), json!([w, w, w, w])),
                        ] {
                            if menu_item(ui, l, "") {
                                app.set_props(&ids, json!({"strokeSides": v}));
                                ui.close();
                            }
                        }
                    });
                    // The advanced stroke settings (style, width profile, join, brush) open in
                    // their own popover off this button.
                    settings_toggle(app, ui);
                });
            } else {
                settings_toggle(app, ui);
            }
        });
        // Per-side weights, two to a row (like the corner radii) so a bound variable's name fits:
        // each side binds to a number variable on its own. Only kinds the canvas draws them on show them.
        if let Some(sides) = common(doc, sel, |n| n.stroke.sides).flatten()
            && crate::selection_cache::every(doc, sel, |n| n.kind.has_independent_corners())
        {
            let col = widgets::col_width(ui.available_width());
            let fields = ["T", "R", "B", "L"].into_iter().zip(figcraft_engine::cmd::props::STROKE_SIDES);
            for first in [0, 2] {
                row(ui, 32.0, |ui| {
                    for (k, (label, field)) in fields.clone().enumerate().skip(first).take(2) {
                        let v = sides.get(k).copied();
                        let e = crate::variable_ui::number_field(app, ui, &ids, field, Id::unique(("stroke_side", k)), Lead::Text(label), v, "", col);
                        app.field(&ids, field, e, |x| json!(x.max(0.0)));
                    }
                });
            }
        }
    }
}

/// Whether the Fill section's paints of `n` are its layer's own list: not a text whose characters
/// carry fills of their own (which a layer's style link doesn't set).
fn layer_fills_shown(n: &Node) -> bool {
    match &n.kind {
        NodeKind::Text(t) => t.style.fills.is_none() && t.runs.iter().all(|r| r.style.fills.is_none()),
        _ => true,
    }
}

/// What was pressed in a [`style_chip`].
#[derive(Clone, Copy, PartialEq)]
enum ChipPress {
    Open,
    Detach,
    Crop,
}

/// In a paint field's text area `text_r`: the name of the colour style `name` the paint comes
/// from in a chip, which opens the style picker, and a button detaching the style, shown while
/// the pointer is over the field or the chip or the button has focus (the chip has the room
/// otherwise, and Tab from the chip reaches the button). `crop`: an image paint's Crop image
/// button at the end, as an image row has it, in the button's place: at the panel's usual width
/// the name would have no room left beside both, so Detach style is then in the row's menu (and
/// the style picker) only.
fn style_chip(ui: &mut Ui, name: &str, text_r: Rect, id: Id, crop: bool) -> Option<ChipPress> {
    let t = Tokens::get(ui.ctx());
    let r = ui.max_rect();
    let cr = Rect::from_center_size(pos2(text_r.max.x - 9.0, r.center().y), vec2(18.0, 18.0));
    let mut pressed = None;
    let max_x = if crop {
        let cresp = ui.interact(cr, id.with("crop"), Sense::click()).tip(tr("Crop image"));
        icons::paint(ui.painter(), cr.shrink(3.0), Icon::Crop, if cresp.hovered() { t.icon } else { t.icon_secondary });
        crate::home::focus_ring(ui, &t, cr, &cresp, 4);
        if cresp.clicked() {
            pressed = Some(ChipPress::Crop);
        }
        cr.min.x - 2.0
    } else {
        text_r.max.x
    };
    let dr = Rect::from_center_size(pos2(max_x - 9.0, r.center().y), vec2(18.0, 18.0));
    let detach_id = id.with("detach");
    let field = Rect::from_min_max(pos2(text_r.min.x - 28.0, r.min.y), pos2(text_r.max.x + 2.0, r.max.y));
    let shown = !crop && (ui.rect_contains_pointer(field) || ui.memory(|m| m.has_focus(detach_id) || m.has_focus(id)));
    let end = if shown { dr.min.x - 2.0 } else { max_x };
    let chip = Rect::from_min_max(pos2(text_r.min.x - 2.0, r.min.y + 3.0), pos2(end, r.max.y - 3.0));
    let resp = ui.interact(chip, id, Sense::click());
    crate::a11y::combo(&resp, tr("Style"), name, false);
    let border = if resp.hovered() { t.field_hover_border } else { t.border };
    ui.painter().rect_filled(chip, CornerRadius::same(4), t.hover);
    ui.painter().rect_stroke(chip, CornerRadius::same(4), egui::Stroke::new(1.0, border), egui::StrokeKind::Inside);
    crate::home::focus_ring(ui, &t, chip, &resp, 4);
    // Grouped names ("Brand/primary") show their last part; the tooltip has the whole name.
    let short = name.rsplit('/').next().unwrap_or(name);
    crate::bidi::paint_name(ui.painter(), pos2(chip.min.x + 5.0, chip.center().y), short, regular(11.0), t.text, chip.width() - 10.0);
    if resp.on_hover_text(name).clicked() {
        pressed = Some(ChipPress::Open);
    }
    if !shown {
        return pressed;
    }
    let dresp = ui.interact(dr, detach_id, Sense::click()).tip(tr("Detach style"));
    if dresp.hovered() {
        ui.painter().rect_filled(dr, CornerRadius::same(4), t.hover);
    }
    icons::paint(ui.painter(), dr.shrink(3.0), Icon::Detach, t.icon_secondary);
    crate::home::focus_ring(ui, &t, dr, &dresp, 4);
    if dresp.clicked() {
        pressed = Some(ChipPress::Detach);
    }
    pressed
}

/// Whose paints the Fill or Stroke rows show.
#[derive(Clone, Copy, PartialEq)]
enum PaintSource {
    /// The layers' own list: its style link and variable bindings are theirs.
    Layer,
    /// A text's characters' fills of their own: the image controls (crop, alt text) edit them,
    /// but the layer's style link and variable bindings are not theirs.
    Characters,
    /// The regions selected in vector edit mode (#1875): what belongs to the layer (its variable
    /// binding, the image crop, alt text) stays off their rows.
    Regions,
}

/// Paint `i`'s row (swatch, colour or kind, opacity, visibility, remove); returns its area.
/// One paint's row of the paints of `source`. A click on its background highlights it for
/// Cmd/Ctrl+C ([`crate::property_rows`]). `style`: the name of the colour style the list is
/// linked to, shown in place of the paint's own value.
fn paint_row(
    app: &mut FigApp,
    ui: &mut Ui,
    ids: &[NodeId],
    i: usize,
    p: &Paint,
    fills: bool,
    source: PaintSource,
    keyframe: Option<NodeId>,
    animated: bool,
    style: Option<&str>,
) -> Rect {
    let t = Tokens::get(ui.ctx());
    let ids = ids.to_vec();
    let slot = if fills { StyleSlot::Fill } else { StyleSlot::Stroke };
    let cmd = if fills { "fill.set" } else { "stroke.set" };
    let kind = if fills { PropertyKind::Fill } else { PropertyKind::Stroke };
    let highlight = crate::property_rows::fill(app, kind, i, t.selected_row);
    // Motion mode: the first solid paint shows its colour at the playhead and edits write a
    // keyframe there (`AnimProperty::FillColor` / `StrokeColor`).
    let prop = if fills { figcraft_doc::anim::motion::AnimProperty::FillColor } else { figcraft_doc::anim::motion::AnimProperty::StrokeColor };
    let node = keyframe.and_then(|layer| app.session.doc().ok().and_then(|d| d.node(layer).cloned()));
    let shown = node
        .as_ref()
        .filter(|_| animated)
        .and_then(|n| figcraft_doc::anim::motion::value_at(n, prop, app.ui.motion.playhead_ms))
        .and_then(|v| v.color());
    // A tracked colour is edited by the diamond's field: the picker would write the static paint,
    // which the animation overrides.
    // The first gradient fill is animated by the Motion inspector's Gradient rows: its swatch
    // shows the gradient at the playhead, and once any of it is keyed the picker stays closed too.
    let gradient = node.as_ref().filter(|n| fills && figcraft_doc::anim::motion::first_gradient(&n.fills) == Some(i));
    let tracked = node.as_ref().is_some_and(|n| animated && n.motion.track(prop).is_some())
        || gradient.is_some_and(|n| n.motion.tracks.iter().any(|t| t.property.is_gradient()));
    let shown_gradient = gradient.filter(|_| tracked).and_then(|n| {
        let mut out = n.clone();
        figcraft_doc::anim::motion::evaluate_node(n, app.ui.motion.playhead_ms).apply_to(n, &mut out);
        out.fills.get(i).map(|g| g.kind.clone())
    });
    // The swatch and the hex field show the evaluated colour, keeping the paint's own opacity,
    // visibility and blend mode.
    let display = match shown_gradient {
        Some(kind) => Paint { kind, ..p.clone() },
        None => shown.map_or_else(|| p.clone(), |c| Paint { kind: PaintKind::Solid { color: c }, ..p.clone() }),
    };
    let resp = row_target(ui, 32.0, highlight, |ui| {
        // A fill row has a third button (hide from exports), 28 more with its gap.
        let w = ui.available_width() - 60.0 - if fills { 28.0 } else { 0.0 } - if animated { 32.0 } else { 0.0 };
        let (sresp, e) = widgets::paint_field(ui, Id::unique(("swatch", fills, i)), Id::unique(("pop", fills, i)), &display, w, |child, text_r| {
            let r = child.max_rect();
            // The variable bound to this paint's colour (its key on the layers: `fill` or `fills/<i>/color`).
            let bound = app.session.doc().ok().filter(|_| source == PaintSource::Layer).and_then(|d| {
                let key = ids.first().and_then(|id| d.node(*id)).and_then(|n| figcraft_engine::cmd::lists::paint_binding_key(n, fills, i))?;
                Some((key.to_string(), crate::variable_ui::bound_name(d, &ids, key)?))
            });
            match &display.kind {
                PaintKind::Solid { .. } if bound.is_some() => {
                    let (key, name) = bound.clone().unwrap_or_default();
                    if crate::variable_ui::paint_chip(app, child, &ids, &key, &name, text_r, Id::unique(("bound_paint", fills, i))) {
                        // The only paint opens the style picker the section's Styles button does (styles
                        // and colour variables); one of several opens the variable picker for itself.
                        let only = app.session.doc().ok().is_some_and(|d| {
                            ids.iter().all(|id| d.node(*id).is_some_and(|n| if fills { n.fills.len() } else { n.strokes.len() } == 1))
                        });
                        if only {
                            style_picker::open(app, child, &ids, slot);
                        } else {
                            crate::variable_ui::open(child, &ids, &key, VariableType::Color, text_r.left_bottom());
                        }
                    }
                }
                // A paint from a linked colour style shows the style's name, not its own value.
                // Its chip opens the style picker for this paint: a colour variable picked there
                // binds to it, a style goes on the whole list.
                _ if style.is_some() => {
                    let crop = fills && ids.len() == 1 && matches!(p.kind, PaintKind::Image(_));
                    match style_chip(child, style.unwrap_or_default(), text_r, Id::unique(("style_paint", fills, i)), crop) {
                        Some(ChipPress::Detach) => {
                            app.run("style.detach", json!({"ids": ids, "which": slot.key()}));
                        }
                        Some(ChipPress::Crop) => {
                            app.run("image.crop", json!({"ids": ids, "index": i}));
                        }
                        Some(ChipPress::Open) => style_picker::open_for_row(app, child, &ids, slot, i),
                        None => {}
                    }
                }
                PaintKind::Solid { color } => {
                    let hex = shown.unwrap_or(*color).to_hex();
                    if let Some(h) =
                        widgets::text_field_inline(child, Id::unique(("hex", fills, i)), &hex, text_r.shrink2(vec2(0.0, 4.0)), regular(11.0))
                        && let Some(c) = figcraft_color::Color::from_hex_or_name(&h)
                    {
                        // Motion mode keys the colour at the playhead instead of writing the static paint.
                        match keyframe.filter(|_| animated) {
                            Some(layer) => {
                                crate::motion::inspector::commit_anim_value(app, layer, prop, figcraft_doc::anim::motion::AnimValue::Color(c))
                            }
                            None => {
                                app.run(cmd, json!({"ids": ids, "index": i, "color": c.to_css_hex()}));
                            }
                        }
                    }
                }
                _ => {
                    child.painter().text(pos2(text_r.min.x, r.center().y), Align2::LEFT_CENTER, paint_label(p), regular(11.0), t.text);
                    // One layer's image fill: crop it on the canvas.
                    if fills && ids.len() == 1 && source != PaintSource::Regions && matches!(p.kind, PaintKind::Image(_)) {
                        let cr = Rect::from_center_size(pos2(text_r.max.x - 9.0, r.center().y), vec2(18.0, 18.0));
                        let cresp = child.interact(cr, Id::unique(("crop_image", i)), Sense::click()).tip(tr("Crop image"));
                        icons::paint(child.painter(), cr.shrink(3.0), Icon::Crop, if cresp.hovered() { t.icon } else { t.icon_secondary });
                        if cresp.clicked() {
                            app.run("image.crop", json!({"ids": ids, "index": i}));
                        }
                    }
                }
            }
        });
        // The swatch opens the colour picker from the keyboard too: ring it while it has focus.
        crate::home::focus_ring(ui, &t, sresp.rect, &sresp, 4);
        // A tracked colour is edited by its keyframe diamond, so the swatch leaves the picker closed.
        if !tracked {
            app.picker_control(crate::colorpicker::PickerTarget::Paint { fills, index: i, ids: ids.clone() }, &sresp);
        }
        match e {
            Some(FieldEdit::Set(v)) => {
                app.run(cmd, json!({"ids": ids, "index": i, "opacity": (v / 100.0).clamp(0.0, 1.0)}));
            }
            Some(FieldEdit::Scrub(v, done)) => {
                let _ = app.session.begin_interaction("Opacity");
                let _ = app.session.execute(cmd, &json!({"ids": ids, "index": i, "opacity": (v / 100.0).clamp(0.0, 1.0)}));
                if done {
                    let _ = app.session.commit_interaction();
                }
            }
            None => {}
        }
        // The row's buttons are one group on the grid: 24 each, 4 between them. A fill's first
        // one keeps it on the canvas but out of exports: pressed while it is.
        let (export, toggle, remove) = widgets::tight_end_n(ui, if fills { 3 } else { 2 }, |ui| {
            let export = fills.then(|| {
                let label = tr("Hide from exports");
                let r = icons::button(ui, Icon::Export, 24.0, !p.show_in_export, label);
                crate::a11y::toggle(&r, label, !p.show_in_export);
                r.clicked()
            });
            (
                export.unwrap_or(false),
                icons::button(ui, if p.visible { Icon::Eye } else { Icon::EyeOff }, 24.0, false, tr("Toggle visibility")).clicked(),
                icons::button(ui, Icon::Minus, 24.0, false, tr("Remove")).clicked(),
            )
        });
        if export {
            app.run(cmd, json!({"ids": ids, "index": i, "showInExport": !p.show_in_export}));
        }
        if toggle {
            app.run(cmd, json!({"ids": ids, "index": i, "visible": !p.visible}));
        }
        if remove && app.run(if fills { "fill.remove" } else { "stroke.remove" }, json!({"ids": ids, "index": i})).is_some() {
            // A highlighted row stays on its paint, or goes with it.
            crate::property_rows::follow(app, kind, i, None);
            // An open colour picker keeps editing the paint it was on, or closes with it.
            if let Some(crate::colorpicker::PickerTarget::Paint { fills: f, index, .. }) = &mut app.ui.picker
                && *f == fills
            {
                match removed_index(*index, i) {
                    Some(k) => *index = k,
                    None => app.ui.picker = None,
                }
            }
        }
    });
    crate::property_rows::row(app, &resp, kind, i, &ids);
    let r = resp.rect;
    let copy = if fills { tr("Copy fill") } else { tr("Copy stroke") };
    let paste = if fills { tr("Paste fill") } else { tr("Paste stroke") };
    let can_paste = app.session.clipboard.paint.as_ref().is_some_and(|(f, _)| *f == fills);
    row_context_menu(ui, r, Id::unique(("paint_menu", fills, i))).show(|ui| {
        if menu_item(ui, copy, "") {
            crate::property_rows::copy(app, kind, i, &ids);
            ui.close();
        }
        if can_paste && menu_item(ui, paste, "") {
            app.run(if fills { "fill.paste" } else { "stroke.paste" }, json!({"ids": ids, "index": i}));
            ui.close();
        }
        // The linked style, also where a bound variable's name stands in the row.
        if style.is_some() && menu_item(ui, tr("Detach style"), "") {
            app.run("style.detach", json!({"ids": ids, "which": slot.key()}));
            ui.close();
        }
    });
    if let Some(layer) = keyframe.filter(|_| animated) {
        let area = Rect::from_min_max(pos2(r.max.x - 32.0, r.min.y), pos2(r.max.x, r.max.y));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area).layout(egui::Layout::left_to_right(egui::Align::Center)));
        crate::motion::inspector::keyframe_diamond(app, &mut child, layer, prop, &t);
    }
    if let PaintKind::Image(img) = &p.kind
        && fills
        && source != PaintSource::Regions
        && keyframe.is_none()
    {
        alt_text_row(app, ui, &ids, i, &img.alt, &t);
    }
    r
}

/// The alt text of image fill `i`, under its row: what the image shows, read by screen readers as
/// its name (`image.altText`).
fn alt_text_row(app: &mut FigApp, ui: &mut Ui, ids: &[NodeId], i: usize, alt: &str, t: &Tokens) {
    let mut edit = None;
    row(ui, 32.0, |ui| {
        let label = tr("Alt text");
        widgets::label(ui, label, t.text_secondary);
        let w = ui.available_width();
        edit = widgets::text_field_named(ui, Id::unique(("image_alt", i)), alt, w, label);
    });
    if let Some(alt) = edit.filter(|e| e.trim() != alt) {
        app.run("image.altText", json!({"ids": ids, "index": i, "alt": alt}));
    }
}

/// A paint row's label (also what a drag of it carries): its colour, gradient kind or "Image".
fn paint_label(p: &Paint) -> String {
    match &p.kind {
        PaintKind::Solid { color } => color.to_hex(),
        // The gradient kind's name ("Linear") is a key of its own.
        PaintKind::Gradient(g) => tr(&format!("{:?}", g.kind)).to_string(),
        PaintKind::Image(_) => tr("Image").into(),
        PaintKind::Pattern(_) => tr("Pattern").into(),
    }
}
