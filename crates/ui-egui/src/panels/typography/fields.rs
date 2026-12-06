use super::axes::variable_axes;
use super::glyphs::{LeadGlyph, caption, feature_row, text_seg};
use super::picker::{font_picker, remember_family};
use super::spacing::{SpacingField, commit_spacing, parse_letter_spacing, parse_line_height, spacing_field, spacing_input};
use super::{
    Arc, DecorationLength, Document, FEATURES, FIELD_H, FieldEdit, FigApp, Icon, Id, Lead, LeadingTrim, ListStyle, MIXED, NodeId, SIZES, Sense, TABS,
    TextAlignH, TextAlignV, TextAutoResize, TextCase, TextData, TextDecoration, TextDirection, TextStyle, Tokens, Ui, Value, VariableType, WordBreak,
    common, field_row, icons, json, live, menu_item, menu_popup, regular, row, semibold, text_style_params, tr, tr_noop, trf, trim_num, uniform,
    vec2, widgets,
};

/// The font rows: family, style and size, line height and letter spacing.
pub(super) fn font_rows(
    app: &mut FigApp,
    ui: &mut Ui,
    ids: &[NodeId],
    styles: &[TextStyle],
    editing: bool,
    apply_style: &dyn Fn(&mut FigApp, &str, Value),
) {
    let t = Tokens::get(ui.ctx());
    let range = figcraft_engine::textedit::selected_range(&app.session);

    // Font family.
    let family = uniform(styles, |s| s.font_family.clone());
    let fstyle = uniform(styles, |s| s.font_style.clone());
    row(ui, 32.0, |ui| family_row(app, ui, ids, family.as_deref(), editing, apply_style));

    // Style + size.
    // One of the two field columns of the section's grid.
    let half = widgets::col_width(ui.available_width());
    row(ui, 32.0, |ui| {
        let resp = font_dropdown(app, ui, ids, "fontStyle", fstyle.as_deref(), half, editing);
        let fam = family.clone();
        menu_popup(&resp).width(200.0).show(|ui| {
            if !editing && apply_variable_item(ui, ids, "fontStyle", &resp) {
                return;
            }
            match &fam {
                Some(fam) => {
                    let list = figcraft_text::family_styles(fam);
                    if list.is_empty() {
                        widgets::label(ui, tr("Font not installed"), t.text_tertiary);
                    }
                    egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                        for s in list {
                            let mark = if fstyle.as_deref() == Some(s.as_str()) { "✓ " } else { "   " };
                            let (clicked, hovered) = menu_item_hover(ui, &format!("{mark}{s}"));
                            if clicked {
                                apply_style(app, "fontStyle", json!(s));
                                ui.close();
                            } else if hovered {
                                // The canvas shows the style (a variable font's named instance too).
                                app.preview_text(ui.ctx(), "text.style", text_style_params(ids, range, json!({"fontStyle": s})));
                            }
                        }
                    });
                }
                None => widgets::label(ui, tr("Pick one font family first"), t.text_tertiary),
            }
        });
        let size = uniform(styles, |s| s.font_size);
        ui.spacing_mut().item_spacing.x = 0.0;
        // The whole layer's size can follow a variable; a selected range just takes a value.
        let e = if editing {
            widgets::number_field(ui, Id::unique("ty_size"), Lead::None, size, "", ui.available_width() - 20.0, 1.0)
        } else {
            crate::variable_ui::number_field(app, ui, ids, "fontSize", Id::unique("ty_size"), Lead::None, size, "", ui.available_width() - 20.0)
        };
        match e {
            Some(FieldEdit::Set(v)) => apply_style(app, "fontSize", json!(v.clamp(1.0, 5000.0))),
            // The text editing session already groups undo; just apply.
            Some(FieldEdit::Scrub(v, _)) if editing => apply_style(app, "fontSize", json!(v.clamp(1.0, 5000.0))),
            Some(FieldEdit::Scrub(v, done)) => {
                live(app, "Font size", "node.set", json!({"ids": ids, "props": {"fontSize": v.clamp(1.0, 5000.0)}}), done)
            }
            None => {}
        }
        let more = icons::button(ui, Icon::Chevron, 20.0, false, tr("Font size"));
        menu_popup(&more).width(90.0).show(|ui| {
            egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                for v in SIZES {
                    let mark = if size == Some(v) { "✓ " } else { "   " };
                    if menu_item(ui, &format!("{mark}{}", trim_num(v)), "") {
                        apply_style(app, "fontSize", json!(v));
                        ui.close();
                    }
                }
            });
        });
    });

    // Line height + letter spacing.
    row(ui, 32.0, |ui| {
        let lh = uniform(styles, |s| s.line_height);
        let lh_label = lh.map(|l| l.label()).unwrap_or_else(|| tr(MIXED).into());
        let field = SpacingField { field: "lineHeight", id: Id::unique("ty_lh"), glyph: LeadGlyph::LineHeight, tip: tr("Line height") };
        if let Some(edit) = spacing_field(app, ui, ids, &field, &lh_label, half, editing)
            && let Some(v) = parse_line_height(&edit.text(), lh)
        {
            commit_spacing(app, ids, range, &field, &edit, v);
        }
        let ls = uniform(styles, |s| s.letter_spacing);
        let ls_label = ls.map(|l| l.label()).unwrap_or_else(|| tr(MIXED).into());
        let field = SpacingField { field: "letterSpacing", id: Id::unique("ty_ls"), glyph: LeadGlyph::LetterSpacing, tip: tr("Letter spacing") };
        if let Some(edit) = spacing_field(app, ui, ids, &field, &ls_label, half, editing)
            && let Some(v) = parse_letter_spacing(&edit.text(), ls)
        {
            commit_spacing(app, ids, range, &field, &edit, v);
        }
    });
}

/// Paragraph spacing, resizing, alignment and the Type settings popover.
pub(super) fn paragraph_rows(
    app: &mut FigApp,
    ui: &mut Ui,
    doc: &Document,
    ids: &[NodeId],
    styles: &[TextStyle],
    apply_style: &dyn Fn(&mut FigApp, &str, Value),
) {
    // One of the two field columns of the section's grid.
    let half = widgets::col_width(ui.available_width());
    // Paragraph spacing + resizing.
    let ps = common(doc, ids, |n| n.kind.text().map(|t| t.paragraph_spacing.to_bits())).flatten().map(f64::from_bits);
    let resize = common(doc, ids, |n| n.kind.text().map(|t| t.auto_resize)).flatten();
    row(ui, 32.0, |ui| {
        let ps_label = ps.map(trim_num).unwrap_or_else(|| tr(MIXED).into());
        let field =
            SpacingField { field: "paragraphSpacing", id: Id::unique("ty_ps"), glyph: LeadGlyph::ParagraphSpacing, tip: tr("Paragraph spacing") };
        if let Some(edit) = spacing_input(ui, &field, &ps_label, half)
            && let Some(v) = widgets::eval(&edit.text(), ps)
        {
            commit_spacing(app, ids, None, &field, &edit, json!(v.clamp(0.0, 10_000.0)));
        }
        let items =
            [(Icon::Hug, tr("Auto width")), (Icon::LayoutV, tr("Auto height")), (Icon::Fixed, tr("Fixed size")), (Icon::Dots, tr("Truncate text"))];
        let active = resize.map(|r| match r {
            TextAutoResize::WidthAndHeight => 0,
            TextAutoResize::Height => 1,
            TextAutoResize::None => 2,
            TextAutoResize::Truncate => 3,
        });
        if let Some(i) = widgets::segmented(ui, &items, active, (half / 4.0).floor()) {
            let v = ["widthAndHeight", "height", "none", "truncate"].get(i).copied().unwrap_or("none");
            app.set_props(ids, json!({"textAutoResize": v}));
        }
    });

    // Alignment + Type settings.
    let align = common(doc, ids, |n| n.kind.text().map(|t| (t.align_h, t.align_v))).flatten();
    row(ui, 32.0, |ui| {
        let items = [
            (Icon::TextAlignLeft, tr("Align left")),
            (Icon::TextAlignCenter, tr("Align center")),
            (Icon::TextAlignRight, tr("Align right")),
            (Icon::TextAlignJustify, tr("Justify")),
        ];
        let active = align.map(|(h, _)| match h {
            TextAlignH::Left => 0,
            TextAlignH::Center => 1,
            TextAlignH::Right => 2,
            TextAlignH::Justified => 3,
        });
        if let Some(i) = widgets::segmented(ui, &items, active, 24.0) {
            let v = ["left", "center", "right", "justified"].get(i).copied().unwrap_or("left");
            app.set_props(ids, json!({"textAlign": v}));
        }
        let items = [(Icon::TextTop, tr("Align top")), (Icon::TextMiddle, tr("Align middle")), (Icon::TextBottom, tr("Align bottom"))];
        let active = align.map(|(_, v)| match v {
            TextAlignV::Top => 0,
            TextAlignV::Middle => 1,
            TextAlignV::Bottom => 2,
        });
        if let Some(i) = widgets::segmented(ui, &items, active, 24.0) {
            let v = ["top", "middle", "bottom"].get(i).copied().unwrap_or("top");
            app.set_props(ids, json!({"textAlignVertical": v}));
        }
        let open = app.ui.type_settings.is_some();
        let more = icons::button(ui, Icon::Dots, 24.0, open, tr("Type settings"));
        crate::a11y::toggle(&more, tr("Type settings"), open);
        app.ui.type_settings_button = Some(more.rect);
        type_settings_popover(app, ui.ctx(), &more, doc, ids, styles, apply_style);
    });
}

/// The width of the Type settings popover.
pub const SETTINGS_W: f32 = 264.0;

/// The open Type settings popover.
pub struct TypeSettings {
    pub pop: crate::popover::Popover,
    /// How many tabs have been laid out, one an invisible frame, to find the tallest before it shows.
    measured: usize,
    /// The tallest tab's height, which every tab takes.
    tallest: f32,
}

fn settings_card() -> crate::popover::Popover {
    crate::popover::Popover::new("type_settings_popover", tr("Type settings")).width(SETTINGS_W)
}

/// Opens the Type settings popover, as its button in the Typography section does.
pub fn open_type_settings(app: &mut FigApp) {
    app.ui.type_settings = Some(TypeSettings { pop: settings_card(), measured: 0, tallest: 0.0 });
}

/// Escape with Type settings open closes them (the selection stays); false when they were not
/// open, so the key goes on to the binding that deselects. An axis drag's cancel consumes its
/// Escape before the shortcuts read it, so that one leaves them open.
pub fn close_type_settings(app: &mut FigApp) -> bool {
    app.ui.type_settings.take().is_some()
}

/// Closes Type settings on a frame whose panels drew no Typography section to open them from: the
/// text deselected without a press outside, another right panel tab.
pub fn close_type_settings_unless_shown(app: &mut FigApp) {
    if app.ui.type_settings_button.is_none() {
        app.ui.type_settings = None;
    }
}

/// The Type settings popover, opened and closed by `more` (its button): its right edge on the
/// Design panel's left edge, its top at the button's, lifted only to keep its bottom on the
/// screen. Before it shows, each tab is laid out on an invisible frame of its own (all on one frame
/// would clash their ids) and every tab takes the tallest one's height, so switching tabs moves
/// neither its top nor its bottom.
fn type_settings_popover(
    app: &mut FigApp,
    ctx: &egui::Context,
    more: &egui::Response,
    doc: &Document,
    ids: &[NodeId],
    styles: &[TextStyle],
    apply_style: &dyn Fn(&mut FigApp, &str, Value),
) {
    if more.clicked() && app.ui.type_settings.take().is_none() {
        open_type_settings(app);
    }
    let Some(mut s) = app.ui.type_settings.take() else { return };
    let screen = ctx.content_rect();
    let panel = app.ui.right_panel_rect.map_or_else(|| egui::Rangef::new(screen.max.x - app.ui.right_width, screen.max.x), |r| r.x_range());
    let open = if app.ui.mirrored {
        crate::popover::Open::AnchorMirrored(egui::pos2(panel.max, more.rect.top()))
    } else {
        crate::popover::Open::Anchor(egui::pos2(panel.min, more.rect.top()))
    };
    // A new card lays out invisibly on its first frame. Each tab measured is held to the tallest
    // before it (`set_min_height`), so the last leaves the card at the tallest tab's size, which
    // places its first visible frame. The first tab goes twice: egui sizes a new area's first frame
    // a little short. A Variable tab that appears later is measured the same way.
    let vf = variable_face(styles);
    let measuring = (s.measured <= if vf.is_some() { 3 } else { 2 }).then(|| {
        s.pop = settings_card();
        s.measured += 1;
        s.measured.saturating_sub(2)
    });
    let tallest = s.tallest;
    let mut h = tallest;
    // Escape is the shortcuts' (`close_type_settings`), which run after the panels: closing here
    // would let the same press go on to deselect the text.
    let closed = s.pop.show(ctx, open, crate::popover::Hold { rects: &[more.rect], escape: true }, |ui| {
        ui.set_min_height(tallest);
        type_settings(app, ui, doc, ids, styles, apply_style, vf, measuring);
        h = ui.min_rect().height();
    });
    s.tallest = s.tallest.max(h);
    if !closed {
        app.ui.type_settings = Some(s);
    }
}

/// A menu item that also reports the pointer being over it: (clicked, hovered).
pub(super) fn menu_item_hover(ui: &mut Ui, label: &str) -> (bool, bool) {
    let r = crate::right::menu_row(ui, label, "", 0.0, |_, _, _| {});
    (r.clicked(), r.hovered())
}

/// The font family or font style dropdown for `field`, `width` wide, showing `shown` (Mixed when
/// None). While whole layers are edited and `field` is bound to the same variable on every one of
/// `ids`, the variable's chip is drawn in place of the dropdown (a click picks another variable,
/// its detach button unbinds it), and the returned response opens no menu.
fn font_dropdown(app: &mut FigApp, ui: &mut Ui, ids: &[NodeId], field: &str, shown: Option<&str>, width: f32, editing: bool) -> egui::Response {
    if !editing && app.session.doc().ok().and_then(|d| crate::variable_ui::bound_name(d, ids, field)).is_some() {
        let (rect, resp) = ui.allocate_exact_size(vec2(width, FIELD_H), Sense::hover());
        crate::variable_ui::bound_chip(app, ui, ids, field, VariableType::String, rect);
        return resp;
    }
    widgets::dropdown(ui, shown.unwrap_or(tr(MIXED)), width, None)
}

/// Apply variable at the top of the font family or font style menu opened from `anchor`: a click
/// opens the variable picker on string variables for `field` of `ids` and closes the menu (true).
fn apply_variable_item(ui: &mut Ui, ids: &[NodeId], field: &str, anchor: &egui::Response) -> bool {
    let picked = menu_item(ui, tr("Apply variable"), "");
    if picked {
        crate::variable_ui::open(ui, ids, field, VariableType::String, anchor.rect.left_bottom());
        ui.close();
    } else {
        ui.separator();
    }
    picked
}

/// The font family field and its searchable menu (hovering a family previews it on the canvas).
fn family_row(app: &mut FigApp, ui: &mut Ui, ids: &[NodeId], family: Option<&str>, editing: bool, apply_style: &dyn Fn(&mut FigApp, &str, Value)) {
    let range = figcraft_engine::textedit::selected_range(&app.session);
    let w = ui.available_width();
    let resp = font_dropdown(app, ui, ids, "fontFamily", family, w, editing);
    let offer = app.services.can_ask_for_local_fonts();
    let mut ask = false;
    let before_search = |ui: &mut Ui| {
        if !editing && apply_variable_item(ui, ids, "fontFamily", &resp) {
            return true;
        }
        ask = offer && local_fonts_item(ui);
        ask
    };
    let pick = font_picker(ui, &resp, family, w.max(240.0), before_search);
    if ask {
        app.services.ask_for_local_fonts();
    }
    let Some(pick) = pick else { return };
    if let Some(f) = pick.picked {
        remember_family(ui.ctx(), &f);
        apply_style(app, "fontFamily", json!(f));
        crate::missing_fonts::fetch(app, &f);
    } else if let Some(h) = pick.hovered.or(pick.highlighted) {
        // The canvas shows the hovered family (or the one the arrow keys are on); closing without
        // picking ends the preview.
        app.preview_text(ui.ctx(), "text.style", text_style_params(ids, range, json!({"fontFamily": h})));
    }
}

/// "Use fonts installed on this computer…" above the font search (where the browser can list
/// them): true when clicked (the menu closes).
fn local_fonts_item(ui: &mut Ui) -> bool {
    let picked = menu_item(ui, tr("Use fonts installed on this computer…"), "");
    if picked {
        ui.close();
    } else {
        ui.separator();
    }
    picked
}

/// The variable font the shown styles use (one family, one variable face), if any.
fn variable_face(styles: &[TextStyle]) -> Option<Arc<figcraft_text::Face>> {
    let family = uniform(styles, |s| s.font_family.clone())?;
    let face = figcraft_text::find_face(&family, &styles.first()?.font_style)?;
    (face.is_variable() && face.family.eq_ignore_ascii_case(&family)).then_some(face)
}

/// The Type settings popover: Basics (decoration, case, list, indent, truncation), Details
/// (OpenType features) and, for variable fonts (`vf`), Variable (axis sliders). `measuring` lays
/// out that tab instead of the chosen one.
fn type_settings(
    app: &mut FigApp,
    ui: &mut Ui,
    doc: &Document,
    ids: &[NodeId],
    styles: &[TextStyle],
    apply_style: &dyn Fn(&mut FigApp, &str, Value),
    vf: Option<Arc<figcraft_text::Face>>,
    measuring: Option<usize>,
) {
    let t = Tokens::get(ui.ctx());
    let tab_id = Id::unique("ty_settings_tab");
    let tabs = &TABS[..if vf.is_some() { 3 } else { 2 }];
    let mut tab: usize = measuring.or_else(|| ui.data(|d| d.get_temp(tab_id))).filter(|i| *i < tabs.len()).unwrap_or(0);
    ui.horizontal(|ui| {
        for (i, l) in tabs.iter().enumerate() {
            let col = if tab == i { t.text } else { t.text_secondary };
            let r = ui.add(egui::Label::new(egui::RichText::new(tr(l)).font(semibold(11.5)).color(col)).sense(Sense::click()));
            if r.clicked() {
                tab = i;
            }
        }
    });
    if measuring.is_none() {
        ui.data_mut(|d| d.insert_temp(tab_id, tab));
    }
    ui.add_space(4.0);
    let w = ui.available_width();
    if tab == 0 {
        let deco = uniform(styles, |s| s.decoration);
        caption(ui, tr("Decoration"));
        let active = deco.map(|d| match d {
            TextDecoration::None => 0,
            TextDecoration::Underline => 1,
            TextDecoration::Strikethrough => 2,
        });
        let items = [("—", tr_noop("None")), ("U", tr_noop("Underline")), ("S", tr_noop("Strikethrough"))];
        if let Some(i) = text_seg(ui, "deco", &items, active, w) {
            apply_style(app, "textDecoration", json!((["none", "underline", "strikethrough"].get(i).copied().unwrap_or("none"))));
        }
        if let Some(d @ (TextDecoration::Underline | TextDecoration::Strikethrough)) = deco {
            decoration_details(app, ui, styles, apply_style, d == TextDecoration::Underline, w);
        }
        caption(ui, tr("Letter case"));
        let case = uniform(styles, |s| s.case);
        let active = case.map(|c| match c {
            TextCase::Original => 0,
            TextCase::Upper => 1,
            TextCase::Lower => 2,
            TextCase::Title => 3,
            TextCase::SmallCaps => 4,
        });
        let items = [
            ("—", tr_noop("As typed")),
            ("AG", tr_noop("Uppercase")),
            ("ag", tr_noop("Lowercase")),
            ("Ag", tr_noop("Title case")),
            ("Aɢ", tr_noop("Small caps")),
        ];
        if let Some(i) = text_seg(ui, "case", &items, active, w) {
            apply_style(app, "textCase", json!((["original", "upper", "lower", "title", "smallCaps"].get(i).copied().unwrap_or("original"))));
        }
        caption(ui, tr("List style"));
        // While editing: the selected paragraphs' list.
        let range = figcraft_engine::textedit::selected_range(&app.session);
        let list = common(doc, ids, |n| {
            n.kind.text().and_then(|t| {
                let (a, b) = range.filter(|r| r.0 == n.id).map_or((0, t.char_count()), |(_, a, b)| (a, b));
                t.common_para_list(a, b).map(|p| p.list)
            })
        })
        .flatten();
        let active = list.map(|l| match l {
            ListStyle::None => 0,
            ListStyle::Bulleted => 1,
            ListStyle::Numbered => 2,
        });
        let items = [("—", tr_noop("No list")), ("•", tr_noop("Bulleted list")), ("1.", tr_noop("Numbered list"))];
        if let Some(i) = text_seg(ui, "list", &items, active, w) {
            app.run("text.listStyle", json!({"ids": ids, "style": (["none", "bulleted", "numbered"].get(i).copied().unwrap_or("none"))}));
        }
        ui.add_space(6.0);
        let spacing = common(doc, ids, |n| n.kind.text().map(|t| t.list_spacing.to_bits())).flatten().map(f64::from_bits);
        field_row(ui, tr("List spacing"), |ui, fw| {
            if let Some(FieldEdit::Set(v) | FieldEdit::Scrub(v, true)) =
                widgets::number_field(ui, Id::unique("ty_list_spacing"), Lead::None, spacing, "", fw, 1.0)
            {
                app.set_props(ids, json!({"listSpacing": v.clamp(0.0, 10_000.0)}));
            }
        });
        ui.add_space(4.0);
        let indent = common(doc, ids, |n| n.kind.text().map(|t| t.paragraph_indent.to_bits())).flatten().map(f64::from_bits);
        // Indent applies to start-aligned text only; elsewhere the field stays visible but off.
        let start_aligned =
            common(doc, ids, |n| n.kind.text().map(|t| t.align_h != TextAlignH::Center && t.align_h != TextAlignH::Justified)).flatten();
        ui.add_enabled_ui(start_aligned != Some(false), |ui| {
            let field =
                field_row(ui, tr("Paragraph indent"), |ui, fw| widgets::number_field(ui, Id::unique("ty_indent"), Lead::None, indent, "", fw, 1.0));
            if let Some(FieldEdit::Set(v) | FieldEdit::Scrub(v, true)) = field {
                app.set_props(ids, json!({"paragraphIndent": v.clamp(0.0, 10_000.0)}));
            }
        })
        .response
        .on_disabled_hover_text(tr("Paragraph indent applies to left-aligned text"));
        ui.add_space(4.0);
        for (key, label) in [("hangingPunctuation", tr("Hanging punctuation")), ("hangingList", tr("Hanging list"))] {
            let all_on = ids.iter().all(|i| {
                doc.node(*i).and_then(|n| n.kind.text()).is_some_and(|t| if key == "hangingList" { t.hanging_list } else { t.hanging_punctuation })
            });
            if widgets::checkbox(ui, all_on, label) {
                app.set_props(ids, json!({ key: !all_on }));
            }
        }
        let keep_words = ids.iter().all(|i| doc.node(*i).and_then(|n| n.kind.text()).is_some_and(|t| t.word_break == WordBreak::KeepAll));
        if widgets::checkbox(ui, keep_words, tr("Keep words whole (Korean)")) {
            app.set_props(ids, json!({"wordBreak": if keep_words { "normal" } else { "keepAll" }}));
        }
        caption(ui, tr("Vertical trim"));
        let trim = common(doc, ids, |n| n.kind.text().map(|t| usize::from(t.leading_trim == LeadingTrim::CapHeight))).flatten();
        let items = [(tr("Standard"), tr_noop("Standard")), ("Ag", tr_noop("Cap height to baseline"))];
        if let Some(i) = text_seg(ui, "trim", &items, trim, w) {
            app.set_props(ids, json!({"leadingTrim": if i == 1 { "capHeight" } else { "none" }}));
        }
        // Where lines break when the text wraps (Explore text properties).
        caption(ui, tr("Wrap style"));
        // Per paragraph, as the text direction: while editing, the selected paragraphs.
        let wrap = common(doc, ids, |n| {
            n.kind.text().and_then(|t| {
                let (a, b) = range.filter(|r| r.0 == n.id).map_or((0, t.char_count()), |(_, a, b)| (a, b));
                t.common_wrap_style(a, b).map(|w| w as usize)
            })
        })
        .flatten();
        let items = [
            (tr("Auto"), tr_noop("Auto: as many words as fit on each line")),
            (tr("Balance"), tr_noop("Balance: every line close to the same length")),
            (tr("Pretty"), tr_noop("Pretty: full lines, no one word alone on the last")),
        ];
        if let Some(i) = text_seg(ui, "wrap", &items, wrap, w) {
            let style = ["auto", "balance", "pretty"].get(i).copied().unwrap_or("auto");
            app.run("text.wrapStyle", json!({"ids": ids, "style": style}));
        }
        // The paragraphs' base direction, once a right-to-left script is in the text or a direction
        // is forced ("controls are available to override text direction per paragraph", Add
        // right-to-left text). While editing: the selected paragraphs.
        let has_direction =
            |t: &TextData| figcraft_text::display::has_rtl(&t.characters) || t.paragraphs.iter().any(|p| p.direction != TextDirection::Auto);
        if ids.iter().any(|i| doc.node(*i).and_then(|n| n.kind.text()).is_some_and(has_direction)) {
            caption(ui, tr("Text direction"));
            let dir = common(doc, ids, |n| {
                n.kind.text().and_then(|t| {
                    let (a, b) = range.filter(|r| r.0 == n.id).map_or((0, t.char_count()), |(_, a, b)| (a, b));
                    let (p0, p1) = t.para_span(a, b);
                    let first = t.para_list(p0).direction;
                    (p0..=p1).all(|p| t.para_list(p).direction == first).then_some(first as usize)
                })
            })
            .flatten();
            let items = [
                (tr("Auto"), tr_noop("Auto: by the first letter with a direction")),
                ("→", tr_noop("Left to right")),
                ("←", tr_noop("Right to left")),
            ];
            if let Some(i) = text_seg(ui, "direction", &items, dir, w) {
                app.run("text.direction", json!({"ids": ids, "direction": (["auto", "ltr", "rtl"].get(i).copied().unwrap_or("auto"))}));
            }
        }
        let resize = common(doc, ids, |n| n.kind.text().map(|t| t.auto_resize)).flatten();
        // Auto-height text with a line limit truncates too.
        let truncating = common(doc, ids, |n| n.kind.text().map(TextData::truncates)).flatten();
        caption(ui, tr("Truncate text"));
        match text_seg(
            ui,
            "trunc",
            &[(tr("Off"), tr_noop("Don't truncate")), ("…", tr_noop("Truncate with an ellipsis"))],
            truncating.map(usize::from),
            w,
        ) {
            Some(1) if truncating != Some(true) => app.set_props(ids, json!({"textAutoResize": "truncate"})),
            Some(0) if resize == Some(TextAutoResize::Height) => {
                if truncating == Some(true) {
                    app.set_props(ids, json!({"maxLines": 0}));
                }
            }
            Some(0) if resize != Some(TextAutoResize::WidthAndHeight) => app.set_props(ids, json!({"textAutoResize": "none"})),
            _ => {}
        }
        // Max lines only matter while truncating; no limit shows "Auto".
        if truncating == Some(true) {
            let max = common(doc, ids, |n| n.kind.text().map(|t| t.max_lines)).flatten();
            ui.add_space(4.0);
            let shown = max.map(f64::from).filter(|m| *m > 0.0);
            let empty = if max.is_some() { tr("Auto") } else { tr(MIXED) };
            if let Some(FieldEdit::Set(v) | FieldEdit::Scrub(v, true)) =
                field_row(ui, tr("Max lines"), |ui, fw| widgets::number_field_or(ui, Id::unique("ty_maxlines"), shown, empty, fw, 1.0))
            {
                app.run("text.maxLines", json!({"ids": ids, "lines": v.round().clamp(0.0, 10_000.0)}));
            }
        }
    } else if let (2, Some(face)) = (tab, &vf) {
        variable_axes(app, ui, ids, styles, face);
    } else {
        // Which features the font has (first style shown).
        let face = uniform(styles, |s| (s.font_family.clone(), s.font_style.clone())).and_then(|(f, s)| figcraft_text::find_face(&f, &s));
        let face_name = face.as_ref().map(|f| format!("{} {}", f.family, f.style)).unwrap_or_else(|| tr("Mixed fonts").into());
        widgets::label(ui, &face_name, t.text_secondary);
        position_row(app, ui, doc, ids, apply_style, w);
        egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
            for (tag, label, default_on) in FEATURES {
                let state = common(doc, ids, |n| n.kind.text().map(|t| t.features.get(tag).copied())).flatten();
                let on = state.map(|s| s.unwrap_or(default_on));
                let supported = face.as_ref().is_none_or(|f| f.has_feature(tag.as_bytes().try_into().unwrap_or(b"    ")));
                if feature_row(ui, tag, tr(label), on, supported) {
                    let want = !on.unwrap_or(false);
                    // Back to the font's default clears the override.
                    let v = if want == default_on { Value::Null } else { json!(want) };
                    app.run("text.setFeatures", json!({"ids": ids, "features": {tag: v}}));
                }
            }
        });
    }
}

/// Position: superscript or subscript (drawn smaller and raised or lowered where the font has no
/// glyphs for them), or neither, for the selected chars while editing, else whole layers (#2338).
fn position_row(app: &mut FigApp, ui: &mut Ui, doc: &Document, ids: &[NodeId], apply_style: &dyn Fn(&mut FigApp, &str, Value), w: f32) {
    caption(ui, tr("Position"));
    let range = figcraft_engine::textedit::selected_range(&app.session);
    let active = common(doc, ids, |n| {
        let t = n.kind.text()?;
        let sel = range.filter(|r| r.0 == n.id && r.1 < r.2);
        let mut at = t.spans().into_iter().filter(|(s, e, _)| sel.is_none_or(|(_, a, b)| *s < b && *e > a)).map(|(_, _, st)| t.position_of(st));
        let first = at.next()?;
        at.all(|p| p == first).then_some(first as usize)
    })
    .flatten();
    let items = [("—", tr_noop("None")), ("X²", tr_noop("Superscript")), ("X₂", tr_noop("Subscript"))];
    if let Some(i) = text_seg(ui, "position", &items, active, w) {
        apply_style(app, "textPosition", json!((["none", "superscript", "subscript"].get(i).copied().unwrap_or("none"))));
    }
    ui.add_space(4.0);
}

/// How the decoration looks: style, thickness, (underlines) offset and skip ink, and colour.
fn decoration_details(app: &mut FigApp, ui: &mut Ui, styles: &[TextStyle], apply_style: &dyn Fn(&mut FigApp, &str, Value), underline: bool, w: f32) {
    caption(ui, tr("Decoration style"));
    let active = uniform(styles, |s| s.look().style as usize);
    let items = [(tr("Solid"), tr_noop("Solid")), (tr("Dotted"), tr_noop("Dotted")), (tr("Wavy"), tr_noop("Wavy"))];
    if let Some(i) = text_seg(ui, "deco_style", &items, active, w) {
        apply_style(app, "textDecorationStyle", json!((["solid", "dotted", "wavy"].get(i).copied().unwrap_or("solid"))));
    }
    ui.add_space(4.0);
    let mut lengths = vec![("textDecorationThickness", tr("Thickness"), uniform(styles, |s| s.look().thickness))];
    if underline {
        lengths.push(("textDecorationOffset", tr("Offset"), uniform(styles, |s| s.look().offset)));
    }
    for (key, label, value) in lengths {
        field_row(ui, label, |ui, fw| {
            let (shown, empty) = match value {
                Some(DecorationLength::Pixels(v)) => (Some(v), String::new()),
                Some(DecorationLength::Percent(p)) => (None, format!("{}%", trim_num(p))),
                Some(DecorationLength::Auto) => (None, tr("Auto").to_string()),
                None => (None, tr(MIXED).to_string()),
            };
            let auto = value == Some(DecorationLength::Auto);
            let field_w = if auto { fw } else { fw - 36.0 };
            if let Some(FieldEdit::Set(v) | FieldEdit::Scrub(v, true)) =
                widgets::number_field_or(ui, Id::unique(("ty_deco", key)), shown, &empty, field_w, 0.5)
            {
                // A thickness of 0 or less goes back to the font's.
                let v = if key == "textDecorationThickness" && v <= 0.0 { json!("auto") } else { json!(v.clamp(-1000.0, 1000.0)) };
                apply_style(app, key, v);
            }
            let tip = tr("Back to the font's value");
            if !auto
                && ui
                    .add(
                        egui::Label::new(egui::RichText::new(tr("Auto")).font(regular(11.0)).color(Tokens::get(ui.ctx()).accent_text))
                            .sense(Sense::click()),
                    )
                    .on_hover_text(tip)
                    .clicked()
            {
                apply_style(app, key, json!("auto"));
            }
        });
    }
    if underline {
        let skip = uniform(styles, |s| s.look().skip_ink);
        if widgets::checkbox(ui, skip == Some(true), tr("Skip ink")) {
            apply_style(app, "textDecorationSkipInk", json!(skip != Some(true)));
        }
    }
    let color = uniform(styles, |s| s.look().color.map(|c| format!("#{}", c.to_hex())));
    field_row(ui, tr("Colour"), |ui, fw| {
        let (value, hint) = match &color {
            Some(c) => (c.clone().unwrap_or_default(), tr("Auto")),
            None => (String::new(), tr(MIXED)),
        };
        if let Some(s) = widgets::text_field(ui, Id::unique("ty_deco_color"), &value, fw, hint) {
            let s = s.trim();
            if s.is_empty() || s.eq_ignore_ascii_case("auto") {
                apply_style(app, "textDecorationColor", json!("auto"));
            } else if let Some(c) = figcraft_color::Color::parse_css(s).or_else(|| figcraft_color::Color::from_hex(s)) {
                apply_style(app, "textDecorationColor", json!(format!("#{}", c.to_hex())));
            } else {
                app.toast(trf("{value} isn't a colour", &[("value", &s)]));
            }
        }
    });
}
