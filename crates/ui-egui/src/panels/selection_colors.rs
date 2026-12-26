//! Selection colors lives below Effects. A picker edits frozen paint slots, so color groups
//! merging while scrubbing cannot accidentally recolor other objects.

use std::sync::Arc;

use egui::{Id, Ui};
use figcraft_color::Color;
use figcraft_doc::{Document, NodeId};
use figcraft_engine::selection_colors::{PaintTarget, SelectionColor, collect};
use serde_json::json;

use crate::a11y::Tip;
use crate::colorpicker::PickerTarget;
use crate::i18n::{tr, trn};
use crate::icons::{self, Icon};
use crate::theme::Tokens;
use crate::{FigApp, widgets};

/// Rows listed before "See all n colors" stands in for the rest of a longer list.
const FIRST_ROWS: usize = 3;

#[derive(Clone)]
struct Cache {
    document: u64,
    doc: Arc<Document>,
    ids: Vec<NodeId>,
    colors: Arc<Vec<SelectionColor>>,
}

/// The selection whose full list "See all n colors" opened, and the last frame it was shown.
#[derive(Clone)]
struct SeeAll {
    document: u64,
    ids: Vec<NodeId>,
    frame: u64,
}

#[derive(Clone)]
struct OpacityScrub {
    targets: Vec<PaintTarget>,
    opacity: f32,
}

/// Return the cached selection colours when the document and selection match. During an
/// interaction reuse an existing matching cache, or return an empty list without discovering
/// colours; otherwise discover and cache them.
fn colors(ui: &Ui, document: u64, doc: &Arc<Document>, ids: &[NodeId], interacting: bool) -> Arc<Vec<SelectionColor>> {
    let key = Id::unique("selection_colors_cache");
    if let Some(cache) = ui.data(|d| d.get_temp::<Cache>(key))
        && cache.document == document
        && cache.ids == ids
        && (interacting || Arc::ptr_eq(&cache.doc, doc))
    {
        return cache.colors;
    }
    // A drag replaces the document snapshot every frame. Keep its existing rows until the
    // gesture ends; a cold cache or a changed document/selection waits too. Engine commands
    // still discover and change the complete selection, independently of this panel cache.
    if interacting {
        return Arc::new(Vec::new());
    }
    let colors = Arc::new(collect(doc, ids));
    ui.data_mut(|d| d.insert_temp(key, Cache { document, doc: doc.clone(), ids: ids.to_vec(), colors: colors.clone() }));
    colors
}

/// Open or close the picker for frozen paint targets, anchored to the invoking control.
pub(crate) fn toggle(app: &mut FigApp, targets: Vec<PaintTarget>, response: Option<&egui::Response>) {
    let Ok(ds) = app.session.ds() else { return };
    let target = PickerTarget::SelectionColor { targets, selection: ds.selection.clone(), document: ds.uid };
    if let Some(response) = response {
        app.picker_control(target, response);
    } else {
        app.toggle_picker(target, None);
    }
}

/// Draw the selection-colour groups (two, or one when a selected layer has children): swatch opens the picker, hex and opacity
/// edits, style/variable detach/apply/bind, a style from this file or an enabled library, Create
/// style, and “select layers with this color”; disabled during an interaction.
pub fn section(app: &mut FigApp, ui: &mut Ui, doc: &Arc<Document>, ids: &[NodeId]) {
    let Ok(ds) = app.session.ds() else { return };
    let interacting = ds.interaction.is_some();
    let uid = ds.uid;
    let colors = colors(ui, uid, doc, ids, interacting);
    // Measured in Figma: two distinct colours show the section; one colour does too when a selected
    // layer has children (frame, group, component, instance).
    let has_children = ids.iter().any(|id| doc.node(*id).is_some_and(|n| !n.children.is_empty()));
    if colors.len() < 2 && !(colors.len() == 1 && has_children) {
        return;
    }
    let t = Tokens::get(ui.ctx());
    widgets::section_header(ui, tr("Selection colors"), &[], false);
    // Bound the panel's height; a document with many distinct colors stays scrollable.
    let scrub_key = Id::unique("selection_color_scrub");
    if !interacting {
        ui.data_mut(|d| d.remove::<OpacityScrub>(scrub_key));
    }
    let scrubbing = ui.data(|d| d.get_temp::<OpacityScrub>(scrub_key));
    // "See all" holds while this section keeps showing the same selection of the same document: a
    // frame without the section (nothing selected, another tab) or another selection closes it.
    let all_key = Id::unique("selection_colors_all");
    let frame = ui.ctx().cumulative_frame_nr();
    let opened = ui.data_mut(|d| {
        let keep = d.get_temp::<SeeAll>(all_key).filter(|s| s.document == uid && s.ids == ids && frame <= s.frame + 1);
        let opened = keep.is_some();
        match keep {
            Some(s) => {
                d.insert_temp(all_key, SeeAll { frame, ..s });
            }
            None => d.remove::<SeeAll>(all_key),
        };
        opened
    });
    let all = colors.len() <= FIRST_ROWS || opened;
    let shown = if all { &colors[..] } else { &colors[..FIRST_ROWS] };
    ui.add_enabled_ui(!interacting || scrubbing.is_some(), |ui| {
        egui::ScrollArea::vertical().id_salt("selection_colors_rows").max_height(240.0).show_rows(ui, 32.0, shown.len(), |ui, range| {
            for group in &shown[range] {
                ui.push_id((&group.targets, "selection_color"), |ui| {
                    crate::right::row(ui, 32.0, |ui| {
                        let linked_name = group
                            .style
                            .as_ref()
                            .and_then(|id| doc.style(id).map(|s| s.name.as_str()))
                            .or_else(|| group.variable.as_ref().and_then(|id| doc.variables.get_by_id(id).map(|v| v.name.as_str())));
                        // A linked row has a Detach button beside its Styles button.
                        let buttons = if linked_name.is_some() { 92.0 } else { 60.0 };
                        let width = ui.available_width() - buttons;
                        let mut paint = group.paint.clone();
                        if let Some(scrub) = &scrubbing
                            && scrub.targets == group.targets
                        {
                            paint.opacity = scrub.opacity;
                        }
                        let mut name_response = None;
                        let (swatch, opacity) = widgets::paint_field(
                            ui,
                            ui.scope_id().with("paint_field"),
                            ui.scope_id().with("opacity"),
                            &paint,
                            width,
                            |child, rect| {
                                if linked_name.is_some() || group.paint.solid_color().is_none() {
                                    let name = linked_name.map(str::to_owned).unwrap_or_else(|| widgets::paint_name(&group.paint));
                                    child.painter().with_clip_rect(rect).text(
                                        rect.left_center(),
                                        egui::Align2::LEFT_CENTER,
                                        &name,
                                        crate::theme::regular(11.0),
                                        t.text,
                                    );
                                    name_response = Some(child.interact(rect, child.scope_id().with("paint_name"), egui::Sense::click()).tip(name));
                                } else if let Some(color) = group.paint.solid_color()
                                    && let Some(hex) = widgets::text_field_inline(
                                        child,
                                        child.scope_id().with("hex"),
                                        &color.to_hex(),
                                        rect.shrink2(egui::vec2(0.0, 4.0)),
                                        crate::theme::regular(11.0),
                                    )
                                {
                                    if let Some(color) = Color::from_hex_or_name(&hex) {
                                        let mut paint = group.paint.clone();
                                        paint.kind = figcraft_color::PaintKind::Solid { color: color.with_alpha(1.0) };
                                        if color.a < 1.0 {
                                            paint.opacity = color.a;
                                        }
                                        app.run("selection.setPaint", json!({"targets": group.targets, "paint": paint}));
                                    } else {
                                        app.toast(tr("Invalid color"));
                                    }
                                }
                            },
                        );
                        toggle(app, group.targets.clone(), Some(&swatch));
                        if let Some(response) = name_response {
                            if linked_name.is_some() {
                                // A linked style's or variable's name opens the style picker for the
                                // row, as the Fill and Stroke rows' linked names do; the swatch still
                                // opens the colour picker.
                                if response.clicked() {
                                    crate::style_picker::open_for_colors(app, ui, &group.targets);
                                }
                            } else {
                                toggle(app, group.targets.clone(), Some(&response));
                            }
                        }
                        if let Some(edit) = opacity {
                            let (value, scrub, done) = match edit {
                                widgets::FieldEdit::Set(value) => (value, false, false),
                                widgets::FieldEdit::Scrub(value, done) => (value, true, done),
                            };
                            let mut paint = group.paint.clone();
                            paint.opacity = (value / 100.0).clamp(0.0, 1.0) as f32;
                            ui.data_mut(|d| {
                                if scrub && !done {
                                    d.insert_temp(scrub_key, OpacityScrub { targets: group.targets.clone(), opacity: paint.opacity });
                                } else {
                                    d.remove::<OpacityScrub>(scrub_key);
                                }
                            });
                            app.field_run_named(Some(edit), "Opacity", "selection.setPaint", |_| json!({"targets": group.targets, "paint": paint}));
                        }
                        widgets::tight_end_n(ui, if linked_name.is_some() { 3 } else { 2 }, |ui| {
                            let styles = icons::button(ui, Icon::Styles, 24.0, false, tr("Color styles"));
                            if styles.clicked() {
                                crate::style_picker::open_for_colors(app, ui, &group.targets);
                            }
                            if linked_name.is_some() {
                                let detach = if group.style.is_some() { tr("Detach style") } else { tr("Detach variable") };
                                if icons::button(ui, Icon::Detach, 24.0, false, detach).clicked() {
                                    app.run("selection.detachColor", json!({"targets": group.targets}));
                                }
                            }
                            if icons::button(ui, Icon::SelectColor, 24.0, false, tr("Select layers with this color")).clicked() {
                                app.run("selection.selectColor", json!({"targets": group.targets}));
                            }
                        });
                    });
                });
            }
        });
        if !all {
            crate::right::row(ui, 32.0, |ui| {
                let label = trn("See all {n} colors", colors.len(), &[]);
                if ui
                    .add(crate::controls::Action::new(egui::RichText::new(label).font(crate::theme::regular(11.0)).color(t.text)).frame(false))
                    .clicked()
                {
                    ui.data_mut(|d| d.insert_temp(all_key, SeeAll { document: uid, ids: ids.to_vec(), frame }));
                }
            });
        }
    });
    ui.add_space(8.0);
    widgets::separator(ui);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NoServices;
    use egui::{Event, Pos2, RawInput, Rect, Shape, vec2};
    use figcraft_engine::Session;

    struct Panel {
        ctx: egui::Context,
        app: FigApp,
        time: f64,
        modifiers: egui::Modifiers,
    }

    impl Panel {
        fn new() -> (Self, NodeId, NodeId) {
            let mut s = Session::new();
            let mut ids = Vec::new();
            for color in ["#ff0000", "#0000ff"] {
                let value = s.execute("shape.rectangle", &json!({"width":40,"height":40,"props":{"fill":color}})).unwrap();
                ids.push(NodeId(value["id"].as_u64().unwrap()));
            }
            s.execute("select.set", &json!({"ids":ids})).unwrap();
            let mut p = Self {
                ctx: crate::framework::headless_context(),
                app: FigApp::new(s, Box::new(NoServices)),
                time: 0.0,
                modifiers: Default::default(),
            };
            crate::theme::install_fonts(&p.ctx, false, 0);
            crate::theme::apply(&p.ctx, crate::theme::Tokens::light());
            for _ in 0..3 {
                p.frame(vec![]);
            }
            (p, ids[0], ids[1])
        }
        /// Run one panel frame, retaining its shapes and accessibility output for assertions.
        fn output(&mut self, mut events: Vec<Event>) -> egui::FullOutput {
            events.insert(0, Event::ModifiersChanged(self.modifiers));
            self.time += 1.0 / 60.0;
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(280.0, 600.0))),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            self.app.before_input(&self.ctx);
            let mut output = self.ctx.run_ui(input, |ui| {
                let ds = self.app.session.ds().unwrap();
                let doc = ds.doc.clone();
                let ids = ds.selection.clone();
                section(&mut self.app, ui, &doc, &ids);
            });
            output.textures_delta.clear();
            output
        }
        fn frame(&mut self, events: Vec<Event>) -> Vec<(String, Pos2)> {
            let output = self.output(events);
            fn texts(shape: &Shape, out: &mut Vec<(String, Pos2)>) {
                match shape {
                    Shape::Text(t) => out.push((t.galley.text().to_string(), t.pos + t.galley.size() / 2.0)),
                    Shape::Vec(v) => {
                        for s in v {
                            texts(s, out)
                        }
                    }
                    _ => {}
                }
            }
            let mut text = Vec::new();
            for s in &output.shapes {
                texts(&s.shape, &mut text);
            }
            text
        }
        fn click(&mut self, pos: Pos2) {
            for pressed in [true, false] {
                self.frame(vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() },
                ]);
            }
        }
    }

    #[test]
    fn selection_colors_panel_opens_the_existing_picker_and_hides_for_one_color() {
        let (mut p, a, b) = Panel::new();
        let texts = p.frame(vec![]);
        assert!(texts.iter().any(|(s, _)| s == "Selection colors"));
        let red = texts.iter().find(|(s, _)| s == "FF0000").unwrap().1;
        p.click(Pos2::new(28.0, red.y));
        let Some(PickerTarget::SelectionColor { targets, .. }) = &p.app.ui.picker else { panic!("the swatch must open its picker") };
        assert_eq!(targets.iter().map(|t| t.id).collect::<Vec<_>>(), [a]);
        p.app.run("fill.set", json!({"id":b,"color":"#ff0000"}));
        assert!(!p.frame(vec![]).iter().any(|(s, _)| s == "Selection colors"));
    }

    /// Asserts the panel reuses cached colours through a live interaction and refreshes the cache
    /// after the commit.
    #[test]
    fn panel_keeps_cached_colors_during_interaction_and_refreshes_after_commit() {
        let (mut p, a, _) = Panel::new();
        let key = Id::unique("selection_colors_cache");
        let before = p.ctx.data(|d| d.get_temp::<Cache>(key)).unwrap();
        p.app.session.begin_interaction("Color").unwrap();
        for hex in ["#00ff00", "#ffff00", "#00ffff"] {
            p.app.run("fill.set", json!({"id":a,"color":hex}));
            p.frame(vec![]);
            let during = p.ctx.data(|d| d.get_temp::<Cache>(key)).unwrap();
            assert!(Arc::ptr_eq(&before.colors, &during.colors), "a live edit must not rediscover paints");
        }
        p.app.session.commit_interaction().unwrap();
        let texts = p.frame(vec![]);
        assert!(texts.iter().any(|(s, _)| s == "00FFFF"));
        let after = p.ctx.data(|d| d.get_temp::<Cache>(key)).unwrap();
        assert!(!Arc::ptr_eq(&before.colors, &after.colors));
    }

    /// Asserts no cached colours are discovered during an interaction, and cancelling restores
    /// the panel with the original colours.
    #[test]
    fn panel_defers_discovery_without_a_matching_cache_during_interaction() {
        let (mut p, a, _) = Panel::new();
        let key = Id::unique("selection_colors_cache");
        p.ctx.data_mut(|d| d.remove::<Cache>(key));
        p.app.session.begin_interaction("Color").unwrap();
        p.app.run("fill.set", json!({"id":a,"color":"#00ff00"}));
        assert!(!p.frame(vec![]).iter().any(|(s, _)| s == "Selection colors"));
        assert!(p.ctx.data(|d| d.get_temp::<Cache>(key)).is_none());
        p.app.session.cancel_interaction().unwrap();
        assert!(p.frame(vec![]).iter().any(|(s, _)| s == "FF0000"));
    }

    /// Three colours are all listed; from four, the first three are and "See all n colors" opens the
    /// rest until the selection changes.
    #[test]
    fn more_than_three_colors_wait_behind_see_all_until_the_selection_changes() {
        let (mut p, a, b) = Panel::new();
        let hexes = ["FF0000", "0000FF", "00FF00", "FFFF00"];
        let rows = |texts: &[(String, Pos2)]| texts.iter().filter(|(s, _)| hexes.contains(&s.as_str())).count();
        let see_all = |texts: &[(String, Pos2)]| texts.iter().find(|(s, _)| s.starts_with("See all")).cloned();
        let mut ids = vec![a, b];
        for color in ["#00ff00", "#ffff00"] {
            let value = p.app.run("shape.rectangle", json!({"width":40,"height":40,"props":{"fill":color}})).unwrap();
            ids.push(NodeId(value["id"].as_u64().unwrap()));
            p.app.run("select.set", json!({"ids":ids}));
            let texts = p.frame(vec![]);
            assert_eq!(rows(&texts), ids.len().min(3));
            assert_eq!(see_all(&texts).map(|(s, _)| s), (ids.len() > 3).then(|| "See all 4 colors".to_string()));
        }
        let (_, pos) = see_all(&p.frame(vec![])).unwrap();
        p.click(pos);
        let texts = p.frame(vec![]);
        assert_eq!(rows(&texts), 4);
        assert!(see_all(&texts).is_none());
        assert_eq!(rows(&p.frame(vec![])), 4, "the full list stays open while the selection does");
        p.app.run("select.set", json!({"ids":[ids[3], ids[2], a, b]}));
        assert!(see_all(&p.frame(vec![])).is_some(), "another selection starts short again");
        let (_, pos) = see_all(&p.frame(vec![])).unwrap();
        p.click(pos);
        p.app.run("select.set", json!({"ids":[]}));
        p.frame(vec![]);
        p.app.run("select.set", json!({"ids":[ids[3], ids[2], a, b]}));
        assert!(see_all(&p.frame(vec![])).is_some(), "selecting the same layers again starts short");
    }

    #[test]
    fn select_color_button_selects_only_the_matching_layers() {
        let (mut p, a, _) = Panel::new();
        let red = p.frame(vec![]).into_iter().find(|(s, _)| s == "FF0000").unwrap().1;
        p.click(Pos2::new(252.0, red.y));
        assert_eq!(p.app.session.selection(), [a]);
        assert!(p.app.ui.last_error.is_none());
    }

    /// Stored variable ids must never resolve to another variable with that name.
    #[test]
    fn linked_variable_name_uses_its_stored_id_when_another_name_matches() {
        let (mut p, a, _) = Panel::new();
        p.app.run("variable.createCollection", json!({"name":"Theme"}));
        let shadow = p.app.run("variable.create", json!({"collection":"Theme","name":"Shadow","type":"color","value":"#ff0000"})).unwrap();
        let accent = p.app.run("variable.create", json!({"collection":"Theme","name":"Accent","type":"color","value":"#00ff00"})).unwrap();
        p.app.run("variable.bind", json!({"id":a,"field":"fill","variable":accent["id"]}));
        p.app.run("variable.update", json!({"variable":shadow["id"],"name":accent["id"]}));
        assert!(p.app.ui.last_error.is_none());
        let texts = p.frame(vec![]);
        assert!(texts.iter().any(|(text, _)| text == "Accent"));
        assert!(!texts.iter().any(|(text, _)| text == accent["id"].as_str().unwrap()));
    }

    /// Shared swatches stay distinguishable by their paint values to assistive technology.
    #[test]
    fn shared_swatch_announces_its_colour_and_keeps_the_edit_label() {
        let (mut p, _, _) = Panel::new();
        p.ctx.enable_accesskit();
        let output = p.output(vec![]);
        let nodes = output.platform_output.accesskit_update.unwrap().nodes;
        let mut values: Vec<_> = nodes
            .iter()
            .filter_map(|(_, node)| {
                if node.role() == egui::accesskit::Role::ColorWell {
                    assert_eq!(node.label(), Some("Edit colour"));
                    Some(node.value().unwrap().to_string())
                } else {
                    None
                }
            })
            .collect();
        values.sort();
        assert_eq!(values, ["0000FF", "FF0000"]);
    }

    /// Consecutive fine scrubs retain fractional baselines and each get one undo step.
    #[test]
    fn fractional_opacity_is_displayed_and_accumulates_across_fine_scrubs() {
        let (mut p, a, _) = Panel::new();
        p.app.run("fill.set", json!({"id":a, "opacity":0.999}));
        let texts = p.frame(vec![]);
        assert!(texts.iter().any(|(text, _)| text == "99.9%"));
        let red = texts.into_iter().find(|(text, _)| text == "FF0000").unwrap().1;
        let start = Pos2::new(167.0, red.y);
        p.modifiers.alt = true;
        for expected in [0.994, 0.989] {
            p.frame(vec![
                Event::PointerMoved(start),
                Event::PointerButton { pos: start, button: egui::PointerButton::Primary, pressed: true, modifiers: p.modifiers },
            ]);
            for dx in [-4.0, -8.0, -10.0] {
                p.frame(vec![Event::PointerMoved(start + vec2(dx, 0.0))]);
            }
            p.frame(vec![Event::PointerButton {
                pos: start - vec2(10.0, 0.0),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: p.modifiers,
            }]);
            assert!(p.app.session.ds().unwrap().interaction.is_none());
            let opacity = p.app.session.doc().unwrap().node(a).unwrap().fills[0].opacity;
            assert!((opacity - expected).abs() < 1e-6, "fine scrub kept fractional baseline: {opacity}");
        }
        assert!(p.frame(vec![]).iter().any(|(text, _)| text == "98.9%"));
        for expected in [0.994, 0.999] {
            p.app.run("edit.undo", json!({}));
            let opacity = p.app.session.doc().unwrap().node(a).unwrap().fills[0].opacity;
            assert!((opacity - expected).abs() < 1e-6, "each fine scrub is one undo step: {opacity}");
        }
    }

    #[test]
    fn shared_color_field_edits_hex_and_opacity_and_undoes_each_edit() {
        let (mut p, a, _) = Panel::new();
        let red = p.frame(vec![]).into_iter().find(|(s, _)| s == "FF0000").unwrap().1;
        p.click(red);
        p.frame(vec![Event::Text("00FF00".into())]);
        let enter = Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
        p.frame(vec![enter.clone()]);
        assert_eq!(p.app.session.doc().unwrap().node(a).unwrap().fills[0].solid_color().unwrap().to_hex(), "00FF00");
        p.frame(vec![]);
        p.click(Pos2::new(176.0, red.y));
        p.frame(vec![Event::Text("45".into())]);
        p.frame(vec![enter]);
        assert_eq!(p.app.session.doc().unwrap().node(a).unwrap().fills[0].opacity, 0.45);
        p.app.run("edit.undo", json!({}));
        assert_eq!(p.app.session.doc().unwrap().node(a).unwrap().fills[0].opacity, 1.0);
        p.app.run("edit.undo", json!({}));
        assert_eq!(p.app.session.doc().unwrap().node(a).unwrap().fills[0].solid_color().unwrap().to_hex(), "FF0000");
    }

    #[test]
    fn shared_opacity_field_keeps_dragging_until_release_as_one_undo_step() {
        let (mut p, a, _) = Panel::new();
        let red = p.frame(vec![]).into_iter().find(|(s, _)| s == "FF0000").unwrap().1;
        let start = Pos2::new(167.0, red.y);
        p.frame(vec![
            Event::PointerMoved(start),
            Event::PointerButton { pos: start, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() },
        ]);
        for dx in [-20.0, -40.0, -60.0] {
            p.frame(vec![Event::PointerMoved(start + vec2(dx, 0.0))]);
        }
        assert!(p.app.session.ds().unwrap().interaction.is_some(), "the scrub commits only on release");
        assert!(p.frame(vec![]).iter().any(|(text, _)| text == "70%"), "the live opacity stays visible while scrubbing");
        p.frame(vec![Event::PointerButton {
            pos: start - vec2(60.0, 0.0),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Default::default(),
        }]);
        assert!(p.app.session.ds().unwrap().interaction.is_none());
        assert_eq!(p.app.session.doc().unwrap().node(a).unwrap().fills[0].opacity, 0.7);
        assert_eq!(p.app.session.undo_labels(1), ["Opacity"], "the shared helper preserves the scrub's undo label");
        p.app.run("edit.undo", json!({}));
        assert_eq!(p.app.session.doc().unwrap().node(a).unwrap().fills[0].opacity, 1.0);
        assert_eq!(p.app.session.selection().len(), 2);
    }

    #[test]
    fn panel_displays_the_linked_style_name_and_the_other_color() {
        let (mut p, a, b) = Panel::new();
        p.app.run("style.create", json!({"type":"paint","name":"Brand","value":"#ff0000"}));
        p.app.run("style.apply", json!({"id":a,"style":"Brand","target":"fill"}));
        let texts = p.frame(vec![]);
        assert!(texts.iter().any(|(s, _)| s == "Brand"));
        assert!(texts.iter().any(|(s, _)| s == "0000FF"));
        let colors = collect(p.app.session.doc().unwrap(), &[a, b]);
        assert_eq!(colors.len(), 2);
    }

    /// A click on a linked style or variable name opens the style picker for that row's paints,
    /// as its Styles button does, not the custom colour picker.
    #[test]
    fn a_linked_name_opens_the_style_picker_for_its_row_and_the_swatch_the_colour_picker() {
        let (mut p, a, b) = Panel::new();
        p.app.run("style.create", json!({"type":"paint","name":"Brand","value":"#ff0000"}));
        p.app.run("style.apply", json!({"id":a,"style":"Brand","target":"fill"}));
        p.app.run("variable.createCollection", json!({"name":"Theme"}));
        p.app.run("variable.create", json!({"collection":"Theme","name":"Accent","type":"color","value":"#0000ff"}));
        p.app.run("variable.bind", json!({"id":b,"field":"fill","variable":"Accent"}));
        for (name, id) in [("Brand", a), ("Accent", b)] {
            p.app.ui.style_picker = None;
            let row = p.frame(vec![]).into_iter().find(|(s, _)| s == name).unwrap().1;
            p.click(row);
            let picker = p.app.ui.style_picker.as_ref().unwrap_or_else(|| panic!("{name}: the style picker opens"));
            let targets = picker.colors().expect("for the row's paints");
            assert_eq!(targets.iter().map(|t| t.id).collect::<Vec<_>>(), [id], "{name}: only its row");
            assert!(p.app.ui.picker.is_none(), "{name}: not the colour picker");
            // The swatch beside the name still opens the colour picker.
            p.click(Pos2::new(28.0, row.y));
            assert!(matches!(p.app.ui.picker, Some(PickerTarget::SelectionColor { .. })), "{name}: the swatch opens the colour picker");
            p.app.ui.picker = None;
        }
    }

    #[test]
    fn a_linked_row_detaches_its_style_or_variable() {
        let (mut p, a, b) = Panel::new();
        p.app.run("style.create", json!({"type":"paint","name":"Brand","value":"#ff0000"}));
        p.app.run("style.apply", json!({"id":a,"style":"Brand","target":"fill"}));
        p.app.run("variable.createCollection", json!({"name":"Theme"}));
        p.app.run("variable.create", json!({"collection":"Theme","name":"Accent","type":"color","value":"#0000ff"}));
        p.app.run("variable.bind", json!({"id":b,"field":"fill","variable":"Accent"}));
        for name in ["Brand", "Accent"] {
            let row = p.frame(vec![]).into_iter().find(|(s, _)| s == name).unwrap().1;
            p.click(Pos2::new(228.0, row.y));
        }
        let doc = p.app.session.doc().unwrap();
        assert!(doc.node(a).unwrap().styles.fill.is_none());
        assert!(doc.node(b).unwrap().bound.is_empty());
        let texts = p.frame(vec![]);
        assert!(texts.iter().any(|(s, _)| s == "FF0000") && texts.iter().any(|(s, _)| s == "0000FF"));
        assert!(p.app.ui.last_error.is_none());
    }
}
