//! Boards in the UI: the timer and voting pill at the top right of a board, and the vote badges on
//! objects. Everything they change goes through `board.timer` and `board.vote`.

use crate::controls::EditorUi as _;
use std::time::Duration;

use egui::{Align2, Color32, CornerRadius, Rect, RichText, Stroke, Ui, pos2, vec2};
use figcraft_doc::{BoardTimer, VOTE_PROMPT_MAX};
use figcraft_engine::cmd::facilitate::{self, BADGE_PX};
use serde_json::{Value, json};

use crate::FigApp;
use crate::i18n::{tr, tr_noop, trf, trn};
use crate::icons::{self, Icon};
use crate::theme::{Tokens, regular, semibold};
use crate::widgets;

const CELL: f32 = 28.0;
/// The presets the timer offers (minutes).
const PRESETS: [u32; 5] = [1, 3, 5, 10, 15];
/// What a vote can be on, as `board.vote {on}` takes it.
const SCOPES: [(&str, &str); 3] = [("all", tr_noop("All objects")), ("stickies", tr_noop("Sticky notes")), ("selection", tr_noop("Selection"))];
/// The most of a running vote's prompt the pill shows (logical pixels); the rest on hover.
const PROMPT_W: f32 = 240.0;

/// What the pill shows of the vote: none running (with Results when any are kept or on the
/// board), or running (its prompt and your votes left).
enum VoteView {
    Off { results: bool },
    Running { left: u32, prompt: String },
}

fn vote_view(app: &FigApp) -> VoteView {
    let Ok(doc) = app.session.doc() else { return VoteView::Off { results: false } };
    match &doc.vote {
        Some(vote) if !vote.ended => {
            let used: u32 = facilitate::mine(doc, &facilitate::voter(&app.session, &Value::Null)).iter().map(|m| m.1).sum();
            VoteView::Running { left: vote.per_person.saturating_sub(used), prompt: vote.prompt.clone() }
        }
        ended => VoteView::Off { results: ended.is_some() || !doc.vote_history.is_empty() },
    }
}

/// The pill at the top right of a board's canvas: the timer, then the vote.
pub fn show(app: &mut FigApp, ctx: &egui::Context, canvas: Rect) {
    let Ok(doc) = app.session.doc() else { return };
    if !figcraft_engine::board::is_board(doc) {
        return;
    }
    let timer = doc.timer;
    let now = facilitate::now_ms();
    if let Some(left) = timer.filter(|t| matches!(t, BoardTimer::Running { .. })).map(|t| t.left(now)).filter(|l| *l > 0) {
        // Wake when the shown second changes; nothing else ticks.
        ctx.request_repaint_after(Duration::from_millis(left % 1000 + 5));
    }
    let vote = vote_view(app);
    let editable = app.session.active_read_only().is_none();
    let hidden = app.session.ds().is_ok_and(|d| d.view.ui_hidden);
    let t = Tokens::get(ctx);
    egui::Area::new(egui::Id::unique("board_facilitate"))
        .order(egui::Order::Middle)
        .pivot(Align2::RIGHT_TOP)
        .fixed_pos(pos2(canvas.max.x - 12.0, canvas.min.y + 12.0))
        .show(ctx, |ui| {
            egui::Frame::NONE
                .fill(t.panel)
                .stroke(Stroke::new(1.0, t.border))
                .corner_radius(CornerRadius::same(10))
                .shadow(egui::epaint::Shadow { offset: [0, 2], blur: 12, spread: 0, color: t.shadow })
                .inner_margin(egui::Margin::same(4))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        timer_part(app, ui, timer, now, editable, &t);
                        ui.add_space(4.0);
                        ui.rule();
                        ui.add_space(4.0);
                        vote_part(app, ui, vote, editable, &t);
                        // The right panel, with its people and Share button, is hidden until asked
                        // for (and while the interface is minimized with nothing selected): they
                        // show here whenever it isn't drawn (it draws before the canvas), but not
                        // while the whole interface is hidden.
                        if !hidden && app.ui.right_panel_rect.is_none() {
                            ui.add_space(4.0);
                            ui.rule();
                            ui.add_space(4.0);
                            people_and_share(app, ui);
                        }
                    });
                });
        });
}

/// The pill's end while the board's panel is hidden: you and the others in the session, the
/// Design panel's button and Share.
fn people_and_share(app: &mut FigApp, ui: &mut Ui) {
    /// Avatars shown before the rest fold into a count.
    const AVATARS: usize = 5;
    let others = app.session.people_live().peers.len().min(AVATARS);
    let w = crate::live::people_width(app, ui.ctx(), others);
    let (people, _) = ui.allocate_exact_size(vec2(w, CELL), egui::Sense::hover());
    crate::live::people_bar(app, ui, people);
    let tip = crate::shortcuts::tip(tr("Design panel"), "view.design");
    if icons::button(ui, Icon::Panels, CELL, false, tip).clicked() {
        // A narrow window shows one side panel at a time, opened as its own Design button does.
        if app.ui.narrow {
            app.ui.mobile_panel = Some(crate::MobilePanel::Right);
        } else if app.session.ds().is_ok_and(|d| d.view.ui_minimized && d.selection.is_empty()) {
            // Minimized, the panel shows only for a selection: the interface comes back, as its
            // Expand button brings it back, with the panel asked for.
            app.ui.board_panel = true;
            app.run("view.minimize", json!({"on": false}));
        } else {
            app.run("view.design", json!({}));
        }
    }
    ui.add_space(4.0);
    let (share, _) = ui.allocate_exact_size(vec2(crate::right::share_width(ui), CELL), egui::Sense::hover());
    crate::right::share_button(app, ui, share);
}

fn timer_part(app: &mut FigApp, ui: &mut Ui, timer: Option<BoardTimer>, now: u64, editable: bool, t: &Tokens) {
    let Some(timer) = timer else {
        let resp = icons::button(ui, Icon::Timer, CELL, false, tr("Timer"));
        if editable {
            timer_popup(app, &resp);
        }
        return;
    };
    let state = facilitate::timer_state(Some(timer), now);
    let color = match state {
        "done" => t.danger,
        "paused" => t.text_secondary,
        _ => t.text,
    };
    let (r, _) = ui.allocate_exact_size(vec2(20.0, CELL), egui::Sense::hover());
    icons::paint(ui.painter(), Rect::from_center_size(r.center(), vec2(16.0, 16.0)), Icon::Timer, color);
    // As wide as the same clock in zeros: the pill doesn't jitter as the seconds change.
    let text = facilitate::clock(timer.left(now));
    let zeros: String = text.chars().map(|c| if c.is_ascii_digit() { '0' } else { c }).collect();
    let w = ui.painter().layout_no_wrap(zeros, semibold(13.0), color).size().x;
    let (r, _) = ui.allocate_exact_size(vec2(w + 2.0, CELL), egui::Sense::hover());
    ui.painter().text(r.left_center(), Align2::LEFT_CENTER, text, semibold(13.0), color);
    ui.add_space(2.0);
    // Your own music, whoever runs the timer.
    crate::timer_music::button(app, ui, CELL);
    if !editable {
        return;
    }
    let (icon, tip, action) = match timer {
        BoardTimer::Paused { .. } => (Icon::Play, tr("Resume"), "resume"),
        BoardTimer::Running { .. } => (Icon::Pause, tr("Pause"), "pause"),
    };
    if state != "done" && icons::button(ui, icon, CELL, false, tip).clicked() {
        app.run("board.timer", json!({"action": action}));
    }
    if icons::button(ui, Icon::Plus, CELL, false, tr("Add a minute")).clicked() {
        app.run("board.timer", json!({"action": "add", "minutes": 1}));
    }
    if icons::button(ui, Icon::Close, CELL, false, tr("Stop timer")).clicked() {
        app.run("board.timer", json!({"action": "stop"}));
    }
}

/// The timer button's popover: presets and a custom length, and your music while it runs.
fn timer_popup(app: &mut FigApp, anchor: &egui::Response) {
    crate::right::menu_popup(anchor).width(300.0).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 8.0);
        ui.add_space(2.0);
        ui.caption(RichText::new(tr("Timer")).font(semibold(12.0)));
        let mut start = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for m in PRESETS {
                if widgets::button(ui, &trf("{n} min", &[("n", &m)]), false, true).clicked() {
                    start = Some(m);
                }
            }
        });
        ui.horizontal(|ui| {
            let id = egui::Id::unique("board_timer_minutes");
            let mut minutes: u32 = ui.data(|d| d.get_temp(id)).unwrap_or(5);
            widgets::label(ui, tr("Minutes"), Tokens::get(ui.ctx()).text_secondary);
            crate::controls::number(ui, tr("Minutes"), &mut minutes, 1..=1440, 0.25);
            ui.data_mut(|d| d.insert_temp(id, minutes));
            if widgets::button(ui, tr("Start"), true, true).clicked() {
                start = Some(minutes);
            }
        });
        ui.rule();
        crate::timer_music::settings(app, ui);
        if let Some(minutes) = start {
            app.run("board.timer", json!({"action": "start", "minutes": minutes}));
            ui.close();
        }
    });
}

fn vote_part(app: &mut FigApp, ui: &mut Ui, vote: VoteView, editable: bool, t: &Tokens) {
    match vote {
        VoteView::Off { results } => {
            let resp = icons::button(ui, Icon::Vote, CELL, false, tr("Voting session"));
            if editable {
                vote_popup(app, &resp);
            }
            // Earlier votes' results stay in the file until deleted.
            if results {
                let resp = widgets::button(ui, tr("Results"), false, true);
                if resp.clicked() {
                    // Opening shows the latest vote's results.
                    ui.data_mut(|d| d.remove::<usize>(egui::Id::unique("board_vote_session")));
                }
                results_popup(app, &resp, editable);
            }
        }
        VoteView::Running { left, prompt } => {
            let (r, resp) = ui.allocate_exact_size(vec2(20.0, CELL), egui::Sense::hover());
            icons::paint(ui.painter(), Rect::from_center_size(r.center(), vec2(16.0, 16.0)), Icon::Vote, t.accent_text);
            let hint = tr("Click objects to vote; click your badge to take a vote back");
            resp.on_hover_text(hint);
            // What everyone is voting on, the whole of it on hover when it's cut.
            if !prompt.is_empty() {
                let shown = widgets::elide_font(ui, &prompt, PROMPT_W, semibold(12.0));
                let resp = ui.caption(RichText::new(&shown).font(semibold(12.0)).color(t.text));
                if shown != prompt {
                    resp.on_hover_text(&prompt);
                }
                ui.add_space(6.0);
            }
            ui.caption(RichText::new(trn("{n} votes left", left as usize, &[])).font(regular(12.0)).color(t.text)).on_hover_text(hint);
            ui.add_space(4.0);
            if editable && widgets::button(ui, tr("End vote"), true, true).clicked() {
                app.run("board.vote", json!({"action": "end"}));
            }
        }
    }
}

/// The vote button's popover: its question (optional), votes per person, what to vote on, Start.
fn vote_popup(app: &mut FigApp, anchor: &egui::Response) {
    let selected = !app.session.selection().is_empty();
    crate::right::menu_popup(anchor).width(236.0).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        ui.add_space(2.0);
        ui.caption(RichText::new(tr("Voting session")).font(semibold(12.0)));
        let (votes_id, on_id) = (egui::Id::unique("board_vote_votes"), egui::Id::unique("board_vote_on"));
        let prompt_id = egui::Id::unique("board_vote_prompt");
        let mut votes: u32 = ui.data(|d| d.get_temp(votes_id)).unwrap_or(3);
        let mut on: usize = ui.data(|d| d.get_temp(on_id)).unwrap_or(0);
        let mut prompt: String = ui.data(|d| d.get_temp(prompt_id)).unwrap_or_default();
        if on == 2 && !selected {
            on = 0;
        }
        widgets::label(ui, tr("Question"), Tokens::get(ui.ctx()).text_secondary);
        let field = widgets::text_input(ui, prompt_id.with("field"), &mut prompt, ui.available_width(), tr("Optional"));
        crate::a11y::text(&field, tr("Question"), &prompt);
        if prompt.chars().count() > VOTE_PROMPT_MAX {
            prompt = prompt.chars().take(VOTE_PROMPT_MAX).collect();
        }
        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        ui.horizontal(|ui| {
            widgets::label(ui, tr("Votes per person"), Tokens::get(ui.ctx()).text_secondary);
            crate::controls::number(ui, tr("Votes per person"), &mut votes, 1..=99, 0.25);
        });
        for (i, (_, label)) in SCOPES.iter().enumerate() {
            // The selection is offered while there is one.
            if (i != 2 || selected) && widgets::radio(ui, on == i, tr(label)) {
                on = i;
            }
        }
        let scope = SCOPES.get(on).map_or("all", |s| s.0);
        let start = widgets::button(ui, tr("Start vote"), true, true).clicked() || enter;
        if start {
            app.run("board.vote", json!({"action": "start", "votes": votes, "on": scope, "prompt": prompt}));
            // The next vote asks its own question.
            prompt.clear();
            ui.close();
        }
        ui.data_mut(|d| {
            d.insert_temp(votes_id, votes);
            d.insert_temp(on_id, on);
            d.insert_temp(prompt_id, prompt);
        });
    });
}

/// Ended votes' results, newest first with arrows to earlier ones: each object, most votes first,
/// with who voted for it (a click on a row selects the object). Clear takes the results on the
/// board off it; Delete removes the results shown from the file.
fn results_popup(app: &mut FigApp, anchor: &egui::Response, editable: bool) {
    // It stays open while you step through votes, pick objects or delete results.
    crate::right::menu_popup(anchor).width(260.0).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        // Built only while it shows.
        let sessions = facilitate::sessions(&app.session).unwrap_or_default();
        let pick_id = egui::Id::unique("board_vote_session");
        let pick = ui.data(|d| d.get_temp::<usize>(pick_id)).unwrap_or(0).min(sessions.len().saturating_sub(1));
        let secondary = Tokens::get(ui.ctx()).text_secondary;
        ui.add_space(2.0);
        if let Some(p) = results_header(ui, pick, sessions.len(), secondary) {
            ui.data_mut(|d| d.insert_temp(pick_id, p));
        }
        // The question that vote asked, in full.
        if let Some(prompt) = sessions.get(pick).map(|s| s.vote.prompt.as_str()).filter(|p| !p.is_empty()) {
            let text = Tokens::get(ui.ctx()).text;
            ui.add(crate::controls::Caption::new(RichText::new(prompt).font(semibold(12.0)).color(text)).wrap());
        }
        if sessions.get(pick).is_none_or(|s| s.rows.is_empty()) {
            widgets::label(ui, tr("No votes yet"), secondary);
        }
        let Some(session) = sessions.get(pick) else { return };
        for row in &session.rows {
            result_row(app, ui, row, secondary);
        }
        if editable {
            results_footer(app, ui, session);
        }
    });
}

/// The popover's title and, with several votes, the "‹ n of m ›" stepper. Returns the vote an
/// arrow stepped to.
fn results_header(ui: &mut Ui, pick: usize, count: usize, secondary: Color32) -> Option<usize> {
    let mut step = None;
    ui.horizontal(|ui| {
        ui.caption(RichText::new(tr("Results")).font(semibold(12.0)));
        if count > 1 {
            ui.add_space(8.0);
            // Newest first: "1 of 3" is the last vote, the right arrow goes further back. Both
            // arrows always show (one dimmed at an end), so the count stays put.
            if ui.add_enabled_ui(pick > 0, |ui| widgets::icon_button(ui, Icon::ChevronLeft, tr("A later vote"))).inner {
                step = pick.checked_sub(1);
            }
            let at = trf("{n} of {total}", &[("n", &(pick + 1)), ("total", &count)]);
            ui.caption(RichText::new(at).font(regular(11.0)).color(secondary));
            if ui.add_enabled_ui(pick + 1 < count, |ui| widgets::icon_button(ui, Icon::ChevronRight, tr("An earlier vote"))).inner {
                step = Some(pick + 1).filter(|p| *p < count);
            }
        }
    });
    step
}

/// One object in the results (a click selects it), with who voted for it under it.
fn result_row(app: &mut FigApp, ui: &mut Ui, row: &facilitate::ResultRow, secondary: Color32) {
    let label = format!("{}. {}", row.rank, widgets::elide(ui, &row.name, 160.0));
    if crate::right::menu_item(ui, &label, &trn("{n} votes", row.votes as usize, &[])) {
        app.run("select.set", json!({"ids": [row.id]}));
    }
    let full = voters_line(row);
    let shown = widgets::elide(ui, &full, 236.0);
    // Close under its row, apart from the next one.
    ui.add_space(-8.0);
    let resp = ui.horizontal(|ui| {
        ui.add_space(8.0);
        widgets::label(ui, &shown, secondary);
    });
    ui.add_space(6.0);
    if shown != full {
        resp.response.on_hover_text(full);
    }
}

/// "Ada, Grace ×2": a person with several votes on the object says how many.
fn voters_line(row: &facilitate::ResultRow) -> String {
    let who: Vec<String> = row
        .voters
        .iter()
        .map(|(_, name, n)| {
            let name = name.clone().unwrap_or_else(|| tr("Someone who left").to_string());
            if *n > 1 { trf("{name} ×{n}", &[("name", &name), ("n", &n.to_string())]) } else { name }
        })
        .collect();
    who.join(", ")
}

/// Clear (while the results are on the board) and Delete (for kept results).
fn results_footer(app: &mut FigApp, ui: &mut Ui, session: &facilitate::VoteSession) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if session.on_board
            && widgets::button(ui, tr("Clear results"), false, true)
                .on_hover_text(tr("Take the results off the board; they stay in the file"))
                .clicked()
        {
            app.run("board.vote", json!({"action": "clear"}));
            ui.close();
        }
        if let Some(index) = session.index
            && widgets::button(ui, tr("Delete results"), false, true).on_hover_text(tr("Remove these results from the file")).clicked()
        {
            app.run("board.vote", json!({"action": "delete", "index": index}));
        }
    });
}

/// The vote badges on the page: your votes while the vote runs, everyone's once it ends.
pub fn badges(app: &FigApp, painter: &egui::Painter) {
    let Ok(ds) = app.session.ds() else { return };
    let doc = &ds.doc;
    let Some(vote) = &doc.vote else { return };
    let counts = if vote.ended { vote.tally(doc, &doc.votes) } else { facilitate::mine(doc, &facilitate::voter(&app.session, &Value::Null)) };
    let t = Tokens::get(painter.ctx());
    let r = BADGE_PX as f32;
    for (id, n) in counts {
        let Some(b) = doc.world_bounds(id).filter(|_| doc.page_of(id) == Some(ds.page)) else { continue };
        let (c, _) = facilitate::badge(b, ds.view.zoom);
        let c = app.to_screen(c.x, c.y);
        painter.circle_filled(c + vec2(0.0, 1.0), r + 1.0, Color32::from_black_alpha(40));
        painter.circle_filled(c, r, t.accent);
        painter.circle_stroke(c, r, Stroke::new(1.5, Color32::WHITE));
        painter.text(c, Align2::CENTER_CENTER, n.to_string(), semibold(11.0), t.accent_on);
    }
}
