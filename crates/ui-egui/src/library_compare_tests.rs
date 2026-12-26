//! Compare libraries lays two team libraries' Show usage answers side by side: each week a row,
//! each library's component insertions in that week's row, and the weeks kept in step when the
//! two answers' periods don't start on the same Monday.

use std::sync::Arc;

use egui::{Context, Event, Id, PointerButton, Pos2, RawInput, Shape};
use figcraft_doc::library::{LibraryManifest, PublishedLibrary};
use figcraft_engine::Session;
use figcraft_engine::figcraft_collab::message::{ClientMsg, LibraryReply, LibraryReq, WeekActions};
use figcraft_engine::live::{Event as LiveEvent, HostOptions, LiveLink, NetReply, NetRequest, Presence, SessionInfo};
use serde_json::{Value, json};

use crate::live_tests::{flat, has_text, text_center};
use crate::panels::assets_panel::{column_names, compare_answer, compare_libraries, compared_weeks};
use crate::{FigApp, NoServices};

const WEEK: u64 = 7 * 86_400;
/// A Monday, 2026-11-30 00:00 UTC.
const MONDAY: u64 = 1_795_996_800;

fn answer(name: &str, days: u64, period: &[u64], weeks: &[(u64, u64)]) -> Value {
    json!({
        "name": name,
        "days": days,
        "actionsKnown": true,
        "insertions": weeks.iter().map(|w| w.1).sum::<u64>(),
        "periodWeeks": period,
        "weeks": weeks.iter().map(|(week, n)| json!({"week": week, "insertions": n, "detachments": 1})).collect::<Vec<_>>(),
    })
}

#[test]
fn each_library_counts_in_its_own_column_of_the_same_week() {
    let period = [MONDAY, MONDAY + WEEK, MONDAY + 2 * WEEK];
    let old = answer("Old kit", 30, &period, &[(MONDAY + WEEK, 9)]);
    let new = answer("New kit", 30, &period, &[(MONDAY + WEEK, 2), (MONDAY + 2 * WEEK, 5)]);
    assert_eq!(compared_weeks(&old, &new), vec![(MONDAY, 0, 0), (MONDAY + WEEK, 9, 2), (MONDAY + 2 * WEEK, 0, 5)]);
    assert_eq!(compared_weeks(&new, &old)[1], (MONDAY + WEEK, 2, 9), "the columns follow the order chosen");
}

#[test]
fn periods_that_start_on_different_mondays_stay_aligned_by_date() {
    // The second answer came after a Monday passed: its period has moved on a week.
    let old = answer("Old kit", 90, &[MONDAY, MONDAY + WEEK], &[(MONDAY, 4), (MONDAY + WEEK, 3)]);
    let new = answer("New kit", 90, &[MONDAY + WEEK, MONDAY + 2 * WEEK], &[(MONDAY + WEEK, 6), (MONDAY + 2 * WEEK, 1)]);
    assert_eq!(compared_weeks(&old, &new), vec![(MONDAY + WEEK, 3, 6)]);
    let shapes = drawn(&[old.clone(), new.clone()]);
    for text in ["Past 90 days", "Old kit: 3 inserted", "New kit: 6 inserted", "2026-12-07"] {
        assert!(has_text(&shapes, text), "{text}");
    }
    // Without the period's weeks (an older answer), the counted weeks still line up.
    let bare = |v: &Value| json!({"weeks": v["weeks"]});
    assert_eq!(compared_weeks(&bare(&old), &bare(&new)), compared_weeks(&old, &new));
}

fn drawn(pair: &[Value; 2]) -> Vec<egui::Shape> {
    drawn_at(pair, 600.0)
}

fn drawn_at(pair: &[Value; 2], w: f32) -> Vec<egui::Shape> {
    let ctx = egui::Context::default();
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
        compare_answer(ui, w, egui::Id::unique("library_compare_tests"), pair, u64::MAX, pair.each_ref().map(|v| v["name"].as_str().unwrap()));
    });
    out.textures_delta.clear();
    flat(&out.shapes)
}

#[test]
fn libraries_that_share_a_long_prefix_keep_distinct_headings_at_the_default_width() {
    let period = [MONDAY, MONDAY + WEEK];
    let (old, new) = ("Acme Design System Components v2", "Acme Design System Components v3");
    // The 240-point Assets panel has a one-point border on each side.
    let shapes = drawn_at(&[answer(old, 30, &period, &[(MONDAY + WEEK, 9)]), answer(new, 30, &period, &[(MONDAY + WEEK, 2)])], 238.0);
    assert!(!has_text(&shapes, old) && !has_text(&shapes, new), "the full names don't fit a column");
    assert!(has_text(&shapes, "…v2") && has_text(&shapes, "…v3"));
}

#[test]
fn column_headings_differ_wherever_the_names_do() {
    // A column ten characters wide.
    let fit = |s: &str| if s.chars().count() <= 10 { s.to_owned() } else { format!("{}…", s.chars().take(9).collect::<String>()) };
    let heads = |a: &str, b: &str| column_names([a, b], fit);
    assert_eq!(heads("Old kit", "New kit"), ["Old kit", "New kit"], "names that fit stay whole");
    assert_eq!(heads("Brand library 2024", "Brand library 2025"), ["…2024", "…2025"]);
    assert_eq!(heads("Brand library Alpha set", "Brand library Beta set"), ["…Alpha set", "…Beta set"]);
    // A long word: cut where the names differ, not where the word starts.
    assert_eq!(heads("Brand componentslibraryold", "Brand componentslibrarynew"), ["…old", "…new"]);
    // One name the start of the other: the shorter keeps its name.
    assert_eq!(heads("Brand components", "Brand components new"), ["Brand components", "… new"]);
    for [a, b] in [heads("Ünïcödé library ä", "Ünïcödé library ö"), heads("Brand library 2024", "Brand library 2025")] {
        assert_ne!(fit(&a), fit(&b));
    }
}

#[test]
fn the_comparison_names_both_libraries_and_their_counts_for_the_week() {
    let period = [MONDAY, MONDAY + WEEK];
    let pair = [answer("Old kit", 90, &period, &[(MONDAY + WEEK, 9)]), answer("New kit", 90, &period, &[(MONDAY + WEEK, 2)])];
    let shapes = drawn(&pair);
    for text in ["Past 90 days", "Old kit: 9 inserted", "New kit: 2 inserted", "Week of", "Old kit", "New kit", "2026-12-07", "9", "2"] {
        assert!(has_text(&shapes, text), "{text}");
    }
}

#[test]
fn a_server_without_weekly_counts_says_so_for_its_library() {
    let pair = [answer("Old kit", 30, &[MONDAY], &[]), json!({"name": "New kit"})];
    let shapes = drawn(&pair);
    assert!(has_text(&shapes, "New kit: this server doesn't count insertions"));
    assert!(!has_text(&shapes, "Week of"), "no table with one side missing");
}

#[test]
fn disjoint_reporting_windows_do_not_show_zero_totals() {
    let shapes = drawn(&[answer("Old kit", 30, &[MONDAY], &[]), answer("New kit", 30, &[MONDAY + WEEK], &[])]);
    assert!(has_text(&shapes, "No shared weeks to compare"));
    assert!(!has_text(&shapes, "Week of"));
}

/// The first library's component snapshot arrives one poll before its asset counts.
struct TeamServer {
    pending: Option<LiveEvent>,
    week: u64,
    fail_second: bool,
}

impl LiveLink for TeamServer {
    fn host(&mut self, _: u64, _: HostOptions) -> Result<SessionInfo, String> {
        Err("Test server only supports library requests".into())
    }
    fn join(&mut self, _: u64, _: &str, _: &str) -> Result<(), String> {
        Err("Test server only supports library requests".into())
    }
    fn leave(&mut self, _: u64) {}
    fn presence(&mut self, _: u64, _: &Presence) {}
    fn send(&mut self, _: u64, _: ClientMsg) {}
    fn poll(&mut self) -> Vec<(u64, LiveEvent)> {
        self.pending.take().map(|e| (0, e)).into_iter().collect()
    }

    fn background(&mut self, job: u64, req: NetRequest) -> bool {
        let NetRequest::Library { link, req } = req else { return false };
        if !link.ends_with("/a") || !matches!(req, LibraryReq::Actions | LibraryReq::AssetActions) {
            return false;
        }
        let reply = self.library(&link, req);
        self.pending = Some(LiveEvent::Net { job, reply: Box::new(NetReply::Library(reply)) });
        true
    }

    fn library(&mut self, link: &str, req: LibraryReq) -> Result<LibraryReply, String> {
        Ok(match req {
            LibraryReq::Fetch { have: Some(version), .. } => LibraryReply::Unchanged { version },
            LibraryReq::UsageWithVariants if self.fail_second && link.ends_with("/b") => return Err("Library unavailable".into()),
            LibraryReq::UsageWithVariants => LibraryReply::UsageWithVariants(vec![]),
            LibraryReq::Detached => LibraryReply::Detached(vec![]),
            LibraryReq::Assets => LibraryReply::Assets(vec![]),
            LibraryReq::AssetActions => LibraryReply::AssetActions(vec![]),
            LibraryReq::Actions => LibraryReply::Actions(vec![WeekActions {
                week: if link.ends_with("/a") { self.week } else { self.week + WEEK },
                component: figcraft_doc::NodeId(1),
                insertions: if link.ends_with("/a") {
                    9
                } else if link.ends_with("/moved") {
                    7
                } else {
                    2
                },
                detachments: 0,
            }]),
            _ => return Err("Unexpected library request".into()),
        })
    }
}

fn panel_at(app: &mut FigApp, ctx: &Context, events: Vec<Event>, now: u64) -> Vec<Shape> {
    let doc = app.session.ds().unwrap().doc.clone();
    let mut out = ctx.run_ui(RawInput { events, ..Default::default() }, |ui| compare_libraries(app, ui, 600., &doc, now));
    out.textures_delta.clear();
    flat(&out.shapes)
}

fn panel(app: &mut FigApp, ctx: &Context, events: Vec<Event>) -> Vec<Shape> {
    panel_at(app, ctx, events, figcraft_engine::cmd::comment::now_secs())
}

fn click(app: &mut FigApp, ctx: &Context, at: Pos2) {
    click_at(app, ctx, at, figcraft_engine::cmd::comment::now_secs());
}

fn click_at(app: &mut FigApp, ctx: &Context, at: Pos2, now: u64) {
    for pressed in [true, false] {
        panel_at(
            app,
            ctx,
            vec![Event::PointerMoved(at), Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() }],
            now,
        );
    }
}

fn setup() -> (FigApp, Context, u64) {
    let mut session = Session::new();
    let now = chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now());
    let monday = now.date_naive().week(chrono::Weekday::Mon).first_day();
    let week = monday.and_time(chrono::NaiveTime::MIN).and_utc().timestamp() as u64 - WEEK;
    session.live.install(Box::new(TeamServer { pending: None, week, fail_second: false }));
    for id in ["a", "b", "c"] {
        let path = format!("ws://localhost/{id}");
        let manifest = LibraryManifest { id: id.into(), name: "Design System".into(), version: 1, ..Default::default() };
        session.libraries.insert(&path, Ok(Arc::new(PublishedLibrary { manifest, doc: session.ds().unwrap().doc.clone() })));
        session.execute("library.add", &json!({"path":path})).unwrap();
    }
    let app = FigApp::new(session, Box::new(NoServices));
    let ctx = crate::framework::headless_context();
    (app, ctx, week + WEEK)
}

fn finish(app: &mut FigApp, ctx: &Context) {
    app.background_tick(ctx);
    app.background_tick(ctx);
    assert!(!app.session.waiting_for("library.usage"));
}

#[test]
fn pending_comparison_follows_its_document_and_library_ids() {
    let (mut app, ctx, _) = setup();
    let picks = Id::unique(("asset_library_compare", app.session.ds().unwrap().uid)).with("picks");
    let initial = panel(&mut app, &ctx, vec![]);
    assert!(has_text(&initial, "1. Design System"));
    assert!(has_text(&initial, "2. Design System"));
    click(&mut app, &ctx, text_center(&initial, "Compare"));
    assert!(app.session.waiting_for("library.usage"));
    ctx.data_mut(|d| d.insert_temp(picks, ["a".to_string(), "c".to_string()]));
    app.session.execute("file.new", &json!({})).unwrap();
    finish(&mut app, &ctx);
    assert_eq!(app.session.active, 1);
    assert!(!app.session.waiting_for("library.usage"));
    for id in ["a", "b"] {
        app.session.execute("library.add", &json!({"path": format!("ws://localhost/{id}")})).unwrap();
    }
    assert!(!has_text(&panel(&mut app, &ctx, vec![]), "Week of"), "the same pair in a different file has its own comparison");
    app.session.active = 0;
    let other_pair = panel(&mut app, &ctx, vec![]);
    assert!(has_text(&other_pair, "3. Design System"));
    assert!(!has_text(&other_pair, "Week of"));
    ctx.data_mut(|d| d.insert_temp(picks, ["a".to_string(), "b".to_string()]));
    let compared = panel(&mut app, &ctx, vec![]);
    assert!(has_text(&compared, "1. Design System: 9 inserted"));
    assert!(has_text(&compared, "2. Design System: 2 inserted"));
    click(&mut app, &ctx, text_center(&compared, "90 days"));
    finish(&mut app, &ctx);
    assert!(has_text(&panel(&mut app, &ctx, vec![]), "Past 90 days"));
    app.session.execute("library.remove", &json!({"id":"b"})).unwrap();
    assert!(!has_text(&panel(&mut app, &ctx, vec![]), "Week of"));
}

/// The polite status regions in a frame of the comparison panel.
fn status_regions(app: &mut FigApp, ctx: &Context) -> Vec<(egui::accesskit::NodeId, String)> {
    let doc = app.session.ds().unwrap().doc.clone();
    let mut out = ctx.run_ui(RawInput::default(), |ui| compare_libraries(app, ui, 600., &doc, figcraft_engine::cmd::comment::now_secs()));
    out.textures_delta.clear();
    let update = out.platform_output.accesskit_update.expect("an accessibility tree");
    update
        .nodes
        .iter()
        .filter(|(_, n)| n.role() == egui::accesskit::Role::Status && n.live() == Some(egui::accesskit::Live::Polite))
        .map(|(id, n)| (*id, n.label().unwrap_or_default().to_owned()))
        .collect()
}

fn ready_regions(app: &mut FigApp, ctx: &Context) -> Vec<egui::accesskit::NodeId> {
    status_regions(app, ctx).into_iter().filter_map(|(id, label)| (label == "Comparison ready").then_some(id)).collect()
}

#[test]
fn delayed_comparisons_announce_why_no_table_can_be_shown() {
    for (counts_known, expected) in [(false, "1. Design System: this server doesn't count insertions"), (true, "No shared weeks to compare")] {
        let (mut app, ctx, monday) = setup();
        ctx.enable_accesskit();
        let initial = panel(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_center(&initial, "Compare"));
        // Supply a first reply from an older server or a reporting window long before the second.
        let (command, done) = app.waiting.pop().unwrap();
        app.waiting.push((
            command,
            Box::new(move |app, ctx, _| {
                let mut reply = answer("Design System", 30, &[monday - 12 * WEEK], &[]);
                reply["actionsKnown"] = json!(counts_known);
                done(app, ctx, reply);
            }),
        ));
        let pending = status_regions(&mut app, &ctx);
        assert!(!pending.iter().any(|(_, label)| label == expected || label == "Comparison ready"));
        panel(
            &mut app,
            &ctx,
            vec![Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }],
        );
        let focus = ctx.memory(|m| m.focused()).expect("a focused panel control");
        finish(&mut app, &ctx);
        let new_regions = |app: &mut FigApp| status_regions(app, &ctx).into_iter().filter(|r| !pending.contains(r)).collect::<Vec<_>>();
        let regions = new_regions(&mut app);
        assert_eq!(regions.iter().map(|(_, s)| s.as_str()).collect::<Vec<_>>(), [expected]);
        assert_eq!(new_regions(&mut app), regions);
        assert_eq!(ctx.memory(|m| m.focused()), Some(focus));
    }
}

#[test]
fn each_finished_comparison_is_announced_once_without_taking_focus() {
    let (mut app, ctx, monday) = setup();
    ctx.enable_accesskit();
    let initial = panel(&mut app, &ctx, vec![]);
    assert!(ready_regions(&mut app, &ctx).is_empty());
    click(&mut app, &ctx, text_center(&initial, "Compare"));
    // The first library's reply is still on its way.
    assert!(app.session.waiting_for("library.usage"));
    assert!(ready_regions(&mut app, &ctx).is_empty(), "nothing is ready while fetching");
    let focus = ctx.memory(|m| m.focused());
    finish(&mut app, &ctx);
    let ready = ready_regions(&mut app, &ctx);
    assert_eq!(ready.len(), 1);
    assert_eq!(ready_regions(&mut app, &ctx), ready, "later frames keep the same region, so it isn't spoken again");
    assert_eq!(ctx.memory(|m| m.focused()), focus);
    let compared = panel(&mut app, &ctx, vec![]);
    click(&mut app, &ctx, text_center(&compared, "90 days"));
    assert_eq!(ready_regions(&mut app, &ctx), ready);
    let fetching = panel(&mut app, &ctx, vec![]);
    click(&mut app, &ctx, text_center(&fetching, "Cancel"));
    assert!(!app.session.waiting_for("library.usage"));
    assert_eq!(ready_regions(&mut app, &ctx), ready);

    // Single-library Show usage shares the comparison's background command.
    let usage_done = Id::unique("usage_done");
    app.run_background(
        &ctx,
        "library.usage",
        json!({"library": "a", "days": 30}),
        Box::new(move |_, ctx, _| {
            ctx.data_mut(|d| d.insert_temp(usage_done, true));
        }),
    );
    assert!(app.session.waiting_for("library.usage"));
    assert_eq!(ready_regions(&mut app, &ctx), ready);
    finish(&mut app, &ctx);
    assert_eq!(ctx.data(|d| d.get_temp::<bool>(usage_done)), Some(true));
    assert_eq!(ready_regions(&mut app, &ctx), ready);

    let compared = panel(&mut app, &ctx, vec![]);
    click(&mut app, &ctx, text_center(&compared, "90 days"));
    finish(&mut app, &ctx);
    let refreshed = ready_regions(&mut app, &ctx);
    assert_eq!(refreshed.len(), 1);
    assert_ne!(refreshed, ready);
    assert_eq!(ready_regions(&mut app, &ctx), refreshed);

    app.session.live.install(Box::new(TeamServer { pending: None, week: monday - WEEK, fail_second: true }));
    let compared = panel(&mut app, &ctx, vec![]);
    click(&mut app, &ctx, text_center(&compared, "30 days"));
    assert_eq!(ready_regions(&mut app, &ctx), refreshed);
    finish(&mut app, &ctx);
    assert!(app.ui.last_error.as_deref().is_some_and(|e| e.contains("Library unavailable")));
    assert_eq!(ready_regions(&mut app, &ctx), refreshed);

    // Return to the cached result after viewing another pair.
    let picks = Id::unique(("asset_library_compare", app.session.ds().unwrap().uid)).with("picks");
    ctx.data_mut(|d| d.insert_temp(picks, ["a".to_string(), "c".to_string()]));
    assert!(ready_regions(&mut app, &ctx).is_empty());
    ctx.data_mut(|d| d.insert_temp(picks, ["a".to_string(), "b".to_string()]));
    assert!(ready_regions(&mut app, &ctx).is_empty());
}

#[test]
fn period_change_uses_the_window_at_request_even_when_asset_counts_arrive_later() {
    let (mut app, ctx, monday) = setup();
    let initial = panel(&mut app, &ctx, vec![]);
    click(&mut app, &ctx, text_center(&initial, "Compare"));
    finish(&mut app, &ctx);

    let compared = panel(&mut app, &ctx, vec![]);
    click_at(&mut app, &ctx, text_center(&compared, "90 days"), monday - 1);
    // The first component reply is in. AssetActions still holds up its usage command,
    // whose periodWeeks at completion includes Monday, as does the second library's.
    app.background_tick(&ctx);
    assert!(app.session.waiting_for("library.usage"));
    app.background_tick(&ctx);
    let sunday = panel(&mut app, &ctx, vec![]);
    let day = crate::panels::usage_chart::week_day(monday);
    assert!(has_text(&sunday, "Past 90 days"));
    assert!(!has_text(&sunday, &day));
    assert!(has_text(&sunday, "1. Design System: 9 inserted"));
    assert!(has_text(&sunday, "2. Design System: 0 inserted"));

    click_at(&mut app, &ctx, text_center(&sunday, "Compare"), monday);
    finish(&mut app, &ctx);
    let refreshed = panel(&mut app, &ctx, vec![]);
    assert!(has_text(&refreshed, &day));
    assert!(has_text(&refreshed, "2. Design System: 2 inserted"));
}

#[test]
fn changing_a_library_link_hides_cached_and_pending_counts() {
    let (mut app, ctx, _) = setup();
    let initial = panel(&mut app, &ctx, vec![]);
    click(&mut app, &ctx, text_center(&initial, "Compare"));
    finish(&mut app, &ctx);
    let compared = panel(&mut app, &ctx, vec![]);
    assert!(has_text(&compared, "2. Design System: 2 inserted"));
    click(&mut app, &ctx, text_center(&compared, "90 days"));

    let path = "ws://other-server/moved";
    let manifest = LibraryManifest { id: "b".into(), name: "Design System".into(), version: 1, ..Default::default() };
    let doc = app.session.ds().unwrap().doc.clone();
    app.session.libraries.insert(path, Ok(Arc::new(PublishedLibrary { manifest, doc })));
    app.session.execute("library.add", &json!({"path":path})).unwrap();
    assert!(!has_text(&panel(&mut app, &ctx, vec![]), "Week of"));
    finish(&mut app, &ctx);
    let moved = panel(&mut app, &ctx, vec![]);
    assert!(!has_text(&moved, "Week of"));

    click(&mut app, &ctx, text_center(&moved, "Compare"));
    finish(&mut app, &ctx);
    assert!(has_text(&panel(&mut app, &ctx, vec![]), "2. Design System: 7 inserted"));
}
