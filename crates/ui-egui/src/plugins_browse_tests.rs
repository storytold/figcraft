//! The Manage plugins window's Browse tab, driven headless against a scripted directory: Install
//! only asks (it shows the permissions, nothing is downloaded), the confirmation's Install installs,
//! and the installed plugin's row then offers Remove. Against a directory that answers later (as the
//! network does), Browse and Install show that they're on their way and can be cancelled, the
//! window keeps working meanwhile, and the installed plugin is saved at once. A newer version found
//! in the background is offered in the Installed tab and updates the plugin, after the confirmation
//! when its permissions change. A plugin that reads the web shows its hosts in its row and its
//! confirmation. Rows show a plugin's stars, average and count; an installed plugin's row offers
//! Rate, whose stars rate it; an older server's listing says ratings aren't available.

use std::sync::{Arc, Mutex};

use egui::Pos2;
use figcraft_engine::Session;
use figcraft_engine::figcraft_collab::address::team_library;
use figcraft_engine::figcraft_collab::message::{ClientMsg, PluginEntry, PluginRating, PluginReply, PluginReq};
use figcraft_engine::live::{Event, HostOptions, LiveLink, NetReply, NetRequest, Presence, SessionInfo};
use figcraft_engine::plugin_directory::bundle::{Bundle, sha256_hex};
use serde_json::json;

use crate::layers_drag_tests::Ui;
use crate::plugins_ui::PluginsTab;

const ID: &str = "org.example.grid";

/// A scripted directory: the fetches it answered, its bundle, and its plugin's install count when
/// it counts them (a download then comes with the count it makes, one more).
struct Link(Arc<Mutex<usize>>, Vec<u8>, Option<u64>);

/// The scripted directory's answer to `req` for the bundle `bytes`.
fn reply(bytes: &[u8], req: PluginReq) -> PluginReply {
    let version = Bundle::decode(bytes, usize::MAX).unwrap().check().unwrap().version;
    reply_version(bytes, &version, req)
}

/// [`reply`] from a directory whose latest version is `version` (`bytes` is its bundle); the entry
/// shows the commands and web hosts the bundle's manifest asks for, as a real directory does.
fn reply_version(bytes: &[u8], version: &str, req: PluginReq) -> PluginReply {
    let manifest = Bundle::decode(bytes, usize::MAX).unwrap().check().unwrap();
    let entry = PluginEntry {
        id: ID.into(),
        name: "Grid maker".into(),
        version: version.into(),
        author: "Ada".into(),
        access: "write".into(),
        commands: manifest.permissions.commands,
        hosts: manifest.permissions.network.map(|n| n.allowed_domains).unwrap_or_default(),
        team_libraries: manifest.permissions.team_libraries.iter().filter_map(|l| team_library(l).ok()).collect(),
        bytes: bytes.len() as u64,
        sha256: sha256_hex(bytes),
        ..PluginEntry::default()
    };
    match req {
        PluginReq::List { .. } => PluginReply::List(vec![entry]),
        PluginReq::Fetch { .. } => PluginReply::Bundle { entry, bundle: bytes.to_vec() },
        _ => PluginReply::Failed { reason: "no".into() },
    }
}

impl LiveLink for Link {
    fn host(&mut self, _: u64, _: HostOptions) -> Result<SessionInfo, String> {
        Err("no".into())
    }
    fn join(&mut self, _: u64, _: &str, _: &str) -> Result<(), String> {
        Err("no".into())
    }
    fn leave(&mut self, _: u64) {}
    fn presence(&mut self, _: u64, _: &Presence) {}
    fn send(&mut self, _: u64, _: ClientMsg) {}
    fn poll(&mut self) -> Vec<(u64, Event)> {
        Vec::new()
    }
    fn plugins(&mut self, _: &str, req: PluginReq) -> Result<PluginReply, String> {
        if matches!(req, PluginReq::Fetch { .. }) {
            *self.0.lock().unwrap() += 1;
        }
        Ok(match (reply(&self.1, req), self.2) {
            (PluginReply::List(mut l), Some(n)) => {
                l[0].installs = Some(n);
                PluginReply::List(l)
            }
            (PluginReply::Bundle { mut entry, bundle }, Some(n)) => {
                entry.installs = Some(n + 1);
                PluginReply::Bundle { entry, bundle }
            }
            (other, _) => other,
        })
    }
}

/// A directory that answers later: the requests out and the answers handed back.
#[derive(Default)]
struct Wire {
    out: Vec<(u64, PluginReq)>,
    answers: Vec<Event>,
}

struct Later(Arc<Mutex<Wire>>);

impl LiveLink for Later {
    fn host(&mut self, _: u64, _: HostOptions) -> Result<SessionInfo, String> {
        Err("no".into())
    }
    fn join(&mut self, _: u64, _: &str, _: &str) -> Result<(), String> {
        Err("no".into())
    }
    fn leave(&mut self, _: u64) {}
    fn presence(&mut self, _: u64, _: &Presence) {}
    fn send(&mut self, _: u64, _: ClientMsg) {}
    fn poll(&mut self) -> Vec<(u64, Event)> {
        std::mem::take(&mut self.0.lock().unwrap().answers).into_iter().map(|e| (0, e)).collect()
    }
    fn plugins(&mut self, _: &str, _: PluginReq) -> Result<PluginReply, String> {
        Err("the window waited for the directory".into())
    }
    fn background(&mut self, job: u64, req: NetRequest) -> bool {
        if let NetRequest::Plugins { req, .. } = req {
            self.0.lock().unwrap().out.push((job, req));
        }
        true
    }
}

/// Answer the requests out, as the network would; how many there were.
fn deliver(wire: &Arc<Mutex<Wire>>, bytes: &[u8]) -> usize {
    deliver_version(wire, bytes, "1.0.0")
}

/// [`deliver`] from a directory whose latest version is `version`.
fn deliver_version(wire: &Arc<Mutex<Wire>>, bytes: &[u8], version: &str) -> usize {
    let mut w = wire.lock().unwrap();
    let out = std::mem::take(&mut w.out);
    for (job, req) in &out {
        w.answers.push(Event::Net { job: *job, reply: Box::new(NetReply::Plugins(Ok(reply_version(bytes, version, req.clone())))) });
    }
    out.len()
}

/// Services that keep what the app saved.
struct Saved(Arc<Mutex<Vec<figcraft_engine::Prefs>>>);

impl crate::Services for Saved {
    fn save_prefs(&mut self, prefs: &figcraft_engine::Prefs) {
        self.0.lock().unwrap().push(prefs.clone());
    }
}

pub(crate) fn centre(n: &egui::accesskit::Node) -> Pos2 {
    let b = n.bounds().unwrap();
    Pos2::new(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32)
}

/// Every node labelled `label`, in tree order.
pub(crate) fn named(u: &mut Ui, label: &str) -> Vec<egui::accesskit::Node> {
    let tree = u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes;
    tree.into_iter().map(|(_, n)| n).filter(|n| n.label() == Some(label)).collect()
}

/// Some node's label (a text's value) holds `text`.
pub(crate) fn shows(u: &mut Ui, text: &str) -> bool {
    let tree = u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes;
    tree.iter().any(|(_, n)| n.label().or(n.value()).is_some_and(|l| l.contains(text)))
}

pub(crate) fn click(u: &mut Ui, at: Pos2) {
    u.button(at, true);
    u.button(at, false);
}

fn bundle() -> Vec<u8> {
    bundle_version("1.0.0")
}

fn bundle_version(version: &str) -> Vec<u8> {
    bundle_calling(version, &["shape.rectangle"])
}

/// Version `version` of the plugin, asking to call `commands`.
fn bundle_calling(version: &str, commands: &[&str]) -> Vec<u8> {
    let wasm =
        wat::parse_str(r#"(module (memory (export "memory") 1) (func (export "figcraft_run") (param i32) (result i32) i32.const 0))"#).unwrap();
    let manifest =
        json!({"id": ID, "name": "Grid maker", "version": version, "main": "g.wasm", "permissions": {"access": "write", "commands": commands}});
    Bundle { manifest: manifest.to_string(), wasm, assets: Vec::new() }.encode()
}

/// The Browse button: the lower of the two "Browse" (the tab is above it).
fn browse_button(u: &mut Ui) -> Pos2 {
    named(u, "Browse").iter().map(centre).max_by(|a, b| a.y.total_cmp(&b.y)).unwrap()
}

#[test]
fn install_asks_first_and_then_installs() {
    let bytes = bundle();
    let fetched = Arc::new(Mutex::new(0));
    let mut s = Session::new();
    s.live.install(Box::new(Link(fetched.clone(), bytes, None)));
    s.execute("plugin.directory.list", &json!({"server": "ws://127.0.0.1:9/"})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.plugins_window = true;
    u.app.ui.plugins_manage.tab = PluginsTab::Browse;
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let row = named(&mut u, "Install");
    assert_eq!(row.len(), 1, "the plugin's row offers Install");
    let row_at = centre(&row[0]);
    click(&mut u, row_at);
    assert_eq!(u.app.ui.plugins_manage.confirm.as_deref(), Some(ID), "Install asks first");
    assert!(u.app.session.prefs.plugins.is_empty());
    assert_eq!(*fetched.lock().unwrap(), 0, "nothing is downloaded before the user confirms");
    u.frame(vec![]);
    for shown in ["read and edit the document", "call only: shape.rectangle", "From ws://127.0.0.1:9/"] {
        assert!(shows(&mut u, shown), "the confirmation shows {shown:?}");
    }
    // An API 4 plugin may ask to save files: the confirmation says so.
    let save = "offer files to save";
    assert!(!shows(&mut u, save));
    u.app.session.plugins.directory.as_mut().unwrap().entries[0].api = 4;
    assert!(shows(&mut u, save), "an API 4 plugin's confirmation mentions saving files");
    let confirm = named(&mut u, "Install").into_iter().map(|n| centre(&n)).find(|p| p.distance(row_at) > 4.0).unwrap();
    click(&mut u, confirm);
    assert_eq!(*fetched.lock().unwrap(), 1);
    assert_eq!(u.app.session.prefs.plugins.len(), 1, "installed");
    assert_eq!(u.app.ui.plugins_manage.confirm, None);
    u.frame(vec![]);
    assert!(named(&mut u, "Install").is_empty() && !named(&mut u, "Remove").is_empty(), "the row now offers Remove");
}

/// A row shows how many times its plugin was installed when the server counts them; an older
/// server's listing, without counts, shows rows without them.
#[test]
fn rows_show_install_counts_when_the_server_gives_them() {
    let (mut u, _) = browsing(bundle());
    assert!(shows(&mut u, "by Ada"), "the row is listed");
    assert!(!shows(&mut u, "install "), "no count from a server that doesn't give one");
    u.app.session.plugins.directory.as_mut().unwrap().entries[0].installs = Some(1234);
    assert!(shows(&mut u, "by Ada · 1234 installs · "), "the count follows the author");
    u.app.session.plugins.directory.as_mut().unwrap().entries[0].installs = Some(1);
    assert!(shows(&mut u, "· 1 install ·"));
}

/// Installing from Browse shows the plugin's new count in its row at once, without browsing again.
#[test]
fn installing_updates_the_rows_install_count() {
    let mut u = browsing_through(Box::new(Link(Arc::new(Mutex::new(0)), bundle(), Some(0))));
    assert!(shows(&mut u, "· 0 installs ·"));
    let row_at = centre(&named(&mut u, "Install")[0]);
    click(&mut u, row_at);
    u.frame(vec![]);
    let confirm = named(&mut u, "Install").into_iter().map(|n| centre(&n)).find(|p| p.distance(row_at) > 4.0).unwrap();
    click(&mut u, confirm);
    assert_eq!(u.app.session.prefs.plugins.len(), 1, "installed");
    u.frame(vec![]);
    assert!(shows(&mut u, "· 1 install ·"), "the row shows the count with this install");
    assert!(!shows(&mut u, "0 installs"));
}

/// A bundle of the do-nothing module with `manifest`.
fn bundle_with(manifest: &serde_json::Value) -> Vec<u8> {
    let wasm =
        wat::parse_str(r#"(module (memory (export "memory") 1) (func (export "figcraft_run") (param i32) (result i32) i32.const 0))"#).unwrap();
    Bundle { manifest: manifest.to_string(), wasm, assets: Vec::new() }.encode()
}

/// The Browse tab listing a directory that offers `bytes`, and the count of its downloads.
fn browsing(bytes: Vec<u8>) -> (Ui, Arc<Mutex<usize>>) {
    let fetched = Arc::new(Mutex::new(0));
    let mut s = Session::new();
    s.live.install(Box::new(Link(fetched.clone(), bytes, None)));
    s.execute("plugin.directory.list", &json!({"server": "ws://127.0.0.1:9/"})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.plugins_window = true;
    u.app.ui.plugins_manage.tab = PluginsTab::Browse;
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    (u, fetched)
}

/// Press the row's Install (at `row_at`), check the confirmation shows each of `shown` and that
/// nothing was downloaded yet, then press the confirmation's Install.
fn confirm_install(u: &mut Ui, fetched: &Mutex<usize>, shown: &[&str]) {
    let row_at = centre(&named(u, "Install")[0]);
    click(u, row_at);
    u.frame(vec![]);
    for text in shown {
        assert!(shows(u, text), "the confirmation shows {text:?}");
    }
    assert!(!shows(u, "without files, network or clock"));
    assert_eq!(*fetched.lock().unwrap(), 0, "nothing is downloaded before the user confirms");
    let confirm = named(u, "Install").into_iter().map(|n| centre(&n)).find(|p| p.distance(row_at) > 4.0).unwrap();
    click(u, confirm);
    assert_eq!(u.app.session.prefs.plugins.len(), 1, "installed once approved");
}

#[test]
fn a_plugin_that_reads_the_web_shows_its_hosts_before_it_installs() {
    let (mut u, fetched) = browsing(bundle_with(&json!({"id": ID, "name": "Grid maker", "version": "1.0.0", "main": "g.wasm", "api": 9,
        "permissions": {"access": "write", "commands": ["shape.rectangle"], "network": {"allowedDomains": ["api.example.org"]}}})));
    assert!(shows(&mut u, "reads from the web: api.example.org"), "the row shows the hosts");
    confirm_install(&mut u, &fetched, &["It asks permission to read from the web:", "https://api.example.org", "without your cookies or sign-ins"]);
    assert_eq!(u.app.session.prefs.plugins[0].manifest.permissions.network.as_ref().unwrap().allowed_domains, ["api.example.org"]);
}

/// Version `version` of a plugin that enables the team libraries `links` (plugin API 11).
fn team_bundle(version: &str, links: &[&str]) -> Vec<u8> {
    bundle_with(&json!({"id": ID, "name": "Grid maker", "version": version, "main": "g.wasm", "api": 11,
                        "permissions": {"access": "write", "commands": ["library.place"], "teamLibraries": links}}))
}

/// The team-list link of file `f1` (it holds no token).
const KIT: &str = "figcraft://join?host=127.0.0.1:7878&file=f1&team=1";

#[test]
fn a_plugin_that_enables_team_libraries_shows_them_before_it_installs() {
    let (mut u, fetched) = browsing(team_bundle("1.0.0", &[KIT, "127.0.0.1:7879"]));
    assert!(
        shows(&mut u, "can enable team libraries: ws://127.0.0.1:7878/, file f1; any library on ws://127.0.0.1:7879/"),
        "the row shows the libraries"
    );
    let shown = [
        "It asks permission to enable team libraries from:",
        "ws://127.0.0.1:7878/, file f1",
        "any library on ws://127.0.0.1:7879/",
        "FigCraft connects to these servers for it",
        "SHA-256:",
        "From ws://127.0.0.1:9/",
    ];
    confirm_install(&mut u, &fetched, &shown);
    assert_eq!(u.app.session.prefs.plugins[0].manifest.permissions.team_libraries, [KIT, "127.0.0.1:7879"]);
}

#[test]
fn an_update_that_enables_other_team_libraries_says_so_and_asks_first() {
    let mut s = Session::new();
    s.live.install(Box::new(Link(Arc::new(Mutex::new(0)), team_bundle("1.0.0", &[KIT]), None)));
    s.execute("plugin.directory.install", &json!({"id": ID, "server": "ws://127.0.0.1:9/", "confirm": true, "teamLibraries": [KIT]})).unwrap();
    let two = team_bundle("2.0.0", &[KIT, "ws://127.0.0.1:7880/?file=icons"]);
    s.live.install(Box::new(Link(Arc::new(Mutex::new(0)), two, None)));
    let mut u = Ui::new(s);
    u.app.ui.plugins_window = true;
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    u.frame(vec![]);
    assert!(shows(&mut u, "Version 2.0.0 is available. It enables other team libraries."), "Manage plugins says the libraries change");
    let row = centre(&named(&mut u, "Update")[0]);
    click(&mut u, row);
    assert_eq!(u.app.ui.plugins_manage.confirm.as_deref(), Some(ID), "other libraries: Update asks first");
    u.frame(vec![]);
    for shown in ["ws://127.0.0.1:7880/, file icons", "This version enables other team libraries than the one installed."] {
        assert!(shows(&mut u, shown), "the confirmation shows {shown:?}");
    }
}

/// The most hosts a manifest may name (16), each long: the confirmation stays inside a short app
/// window and scrolls, so its Install button can still be reached.
#[test]
fn a_long_host_list_scrolls_inside_the_confirmation() {
    let label = "a".repeat(60);
    let hosts: Vec<String> = (0..16).map(|i| format!("{label}.{label}.{label}.h{i}.example.org")).collect();
    let wasm =
        wat::parse_str(r#"(module (memory (export "memory") 1) (func (export "figcraft_run") (param i32) (result i32) i32.const 0))"#).unwrap();
    let manifest = json!({"id": ID, "name": "Grid maker", "version": "1.0.0", "main": "g.wasm", "api": 9,
                          "permissions": {"access": "write", "commands": ["shape.rectangle"], "network": {"allowedDomains": hosts}}});
    let bytes = Bundle { manifest: manifest.to_string(), wasm, assets: Vec::new() }.encode();
    let mut s = Session::new();
    s.live.install(Box::new(Link(Arc::new(Mutex::new(0)), bytes, None)));
    s.execute("plugin.directory.list", &json!({"server": "ws://127.0.0.1:9/"})).unwrap();
    let mut u = Ui::new(s);
    u.screen = egui::vec2(1280.0, 480.0);
    u.app.ui.plugins_window = true;
    u.app.ui.plugins_manage.tab = PluginsTab::Browse;
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let row_at = centre(&named(&mut u, "Install")[0]);
    click(&mut u, row_at);
    for _ in 0..5 {
        u.frame(vec![]);
    }
    let screen = egui::Rect::from_min_size(Pos2::ZERO, u.screen);
    let window = u.ctx.memory(|m| m.area_rect(egui::Id::unique("plugin_install_confirm"))).expect("the confirmation is drawn");
    assert!(screen.contains_rect(window), "the confirmation {window:?} runs outside the app window {screen:?}");
    // Scrolled to its end, its Install button is inside the app window and installs.
    let wheel = |dy: f32| egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        source: egui::MouseWheelSource::Unknown,
        delta: egui::vec2(0.0, dy),
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers::NONE,
    };
    u.frame(vec![egui::Event::PointerMoved(window.center())]);
    for _ in 0..20 {
        u.frame(vec![wheel(-400.0)]);
    }
    for _ in 0..5 {
        u.frame(vec![]);
    }
    let confirm = named(&mut u, "Install").into_iter().map(|n| centre(&n)).find(|p| p.distance(row_at) > 4.0).expect("the Install button");
    assert!(screen.contains(confirm), "the Install button {confirm:?} can't be reached in {screen:?}");
    click(&mut u, confirm);
    assert_eq!(u.app.session.prefs.plugins.len(), 1, "installed");
}

#[test]
fn browsing_and_installing_show_progress_and_never_wait() {
    let (wire, bytes) = (Arc::new(Mutex::new(Wire::default())), bundle());
    let mut s = Session::new();
    s.live.install(Box::new(Later(wire.clone())));
    let mut u = Ui::new(s);
    let saved = Arc::new(Mutex::new(Vec::new()));
    u.app.services = Box::new(Saved(saved.clone()));
    u.app.ui.plugins_window = true;
    u.app.ui.plugins_manage.tab = PluginsTab::Browse;
    u.app.ui.plugins_manage.server = Some("ws://127.0.0.1:9/".into());
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let browse = browse_button(&mut u);
    click(&mut u, browse);
    assert!(u.app.session.waiting_for("plugin.directory.list"));
    assert!(shows(&mut u, "Fetching from the server…") && !named(&mut u, "Cancel").is_empty(), "Browse shows it's on its way");
    // Cancel stops waiting: the late answer is dropped.
    let cancel = centre(&named(&mut u, "Cancel")[0]);
    click(&mut u, cancel);
    assert_eq!(deliver(&wire, &bytes), 1);
    u.frame(vec![]);
    assert!(u.app.session.plugins.directory.is_none() && !u.app.session.waiting_for("plugin.directory.list"));
    // Browse again; the answer arrives and the listing shows.
    let browse = browse_button(&mut u);
    click(&mut u, browse);
    assert_eq!(deliver(&wire, &bytes), 1);
    u.frame(vec![]);
    let row = named(&mut u, "Install");
    assert_eq!(row.len(), 1, "the listing arrived");
    let row_at = centre(&row[0]);
    click(&mut u, row_at);
    u.frame(vec![]);
    let confirm = named(&mut u, "Install").into_iter().map(|n| centre(&n)).find(|p| p.distance(row_at) > 4.0).unwrap();
    click(&mut u, confirm);
    assert!(u.app.session.waiting_for("plugin.directory.install"));
    assert!(shows(&mut u, "Installing…"), "the confirmation shows the install on its way");
    assert!(u.app.ui.plugins_manage.confirm.is_some() && u.app.session.prefs.plugins.is_empty());
    assert!(saved.lock().unwrap().is_empty());
    assert_eq!(deliver(&wire, &bytes), 1);
    u.frame(vec![]);
    assert_eq!(u.app.session.prefs.plugins.len(), 1, "installed when the download arrived");
    assert_eq!(u.app.ui.plugins_manage.confirm, None);
    assert!(u.app.ui.toast.as_ref().is_some_and(|(t, _)| t.contains("Installed Grid maker")), "{:?}", u.app.ui.toast);
    let kept = saved.lock().unwrap();
    assert_eq!(kept.last().map(|p| p.plugins.len()), Some(1), "the plugin list was saved at once, not at quit");
}

#[test]
fn a_newer_version_found_in_the_background_is_offered_and_updates() {
    let (wire, old) = (Arc::new(Mutex::new(Wire::default())), bundle());
    let mut s = Session::new();
    s.live.install(Box::new(Link(Arc::new(Mutex::new(0)), old, None)));
    s.execute("plugin.directory.install", &json!({"id": ID, "server": "ws://127.0.0.1:9/", "confirm": true})).unwrap();
    s.live.install(Box::new(Later(wire.clone())));
    let mut u = Ui::new(s);
    u.app.ui.plugins_window = true;
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    // At startup the directory the plugin came from is asked, without waiting for it.
    assert!(u.app.session.waiting_for("plugin.directory.updates"));
    assert!(!shows(&mut u, "is available"));
    let two = bundle_version("2.0.0");
    assert_eq!(deliver_version(&wire, &two, "2.0.0"), 1);
    u.frame(vec![]);
    assert!(shows(&mut u, "Version 2.0.0 is available."), "Manage plugins offers the update");
    assert!(wire.lock().unwrap().out.is_empty(), "the directory isn't asked again before the interval");
    // The same permissions: Update installs it without asking again.
    let row = centre(&named(&mut u, "Update")[0]);
    click(&mut u, row);
    assert_eq!(u.app.ui.plugins_manage.confirm, None);
    assert!(u.app.session.waiting_for("plugin.directory.install"));
    assert_eq!(deliver_version(&wire, &two, "2.0.0"), 1);
    u.frame(vec![]);
    assert_eq!(u.app.session.prefs.plugins[0].manifest.version, "2.0.0", "updated");
    assert!(u.app.ui.toast.as_ref().is_some_and(|(t, _)| t.contains("Updated Grid maker")), "{:?}", u.app.ui.toast);
    assert!(!shows(&mut u, "is available") && named(&mut u, "Update").is_empty(), "the notice goes once it's updated");
    // The next check, an interval later, finds a version that asks for other permissions: they're
    // shown first, and the confirmation's Update installs it.
    let later = u.app.now_secs() + crate::plugins_ui::UPDATE_CHECK_SECS;
    u.advance_clock(later);
    u.frame(vec![]);
    let three = bundle_calling("3.0.0", &["shape.rectangle", "text.create"]);
    assert_eq!(deliver_version(&wire, &three, "3.0.0"), 1);
    u.frame(vec![]);
    assert!(shows(&mut u, "It asks for other permissions."));
    let row = centre(&named(&mut u, "Update")[0]);
    click(&mut u, row);
    assert_eq!(u.app.ui.plugins_manage.confirm.as_deref(), Some(ID), "other permissions: Update asks first");
    assert!(wire.lock().unwrap().out.is_empty(), "nothing is downloaded before the user confirms");
    u.frame(vec![]);
    assert!(shows(&mut u, "It asks permission to:") && shows(&mut u, "From ws://127.0.0.1:9/"));
    assert!(shows(&mut u, "call only: shape.rectangle, text.create"), "the confirmation shows the new permissions");
    let confirm = named(&mut u, "Update").into_iter().map(|n| centre(&n)).find(|p| p.distance(row) > 4.0).unwrap();
    click(&mut u, confirm);
    assert_eq!(deliver_version(&wire, &three, "3.0.0"), 1);
    u.frame(vec![]);
    let installed = &u.app.session.prefs.plugins[0].manifest;
    assert_eq!(installed.version, "3.0.0", "updated after the confirmation");
    assert_eq!(installed.permissions.commands, ["shape.rectangle", "text.create"], "with the permissions shown");
    assert_eq!(u.app.ui.plugins_manage.confirm, None);
}

#[test]
fn removing_a_plugin_while_its_update_downloads_keeps_it_removed() {
    let (wire, old) = (Arc::new(Mutex::new(Wire::default())), bundle());
    let mut s = Session::new();
    s.live.install(Box::new(Link(Arc::new(Mutex::new(0)), old, None)));
    s.execute("plugin.directory.install", &json!({"id": ID, "server": "ws://127.0.0.1:9/", "confirm": true})).unwrap();
    s.live.install(Box::new(Later(wire.clone())));
    let mut u = Ui::new(s);
    u.app.ui.plugins_window = true;
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let two = bundle_version("2.0.0");
    assert_eq!(deliver_version(&wire, &two, "2.0.0"), 1);
    u.frame(vec![]);
    let update = centre(&named(&mut u, "Update")[0]);
    click(&mut u, update);
    assert!(u.app.session.waiting_for("plugin.directory.install"));
    let remove = centre(&named(&mut u, "Remove")[0]);
    click(&mut u, remove);
    assert!(u.app.session.prefs.plugins.is_empty());
    assert!(!u.app.session.waiting_for("plugin.directory.install"), "removing it stops waiting for its update");
    // The download arriving late doesn't put it back.
    deliver_version(&wire, &two, "2.0.0");
    u.frame(vec![]);
    u.frame(vec![]);
    assert!(u.app.session.prefs.plugins.is_empty(), "the removed plugin stays removed");
}

/// A directory that keeps ratings: the stars of each rater of the plugin.
struct Rated(Vec<u8>, Arc<Mutex<Vec<(String, u8)>>>);

impl Rated {
    fn rating(&self) -> PluginRating {
        let r = self.1.lock().unwrap();
        PluginRating { count: r.len() as u64, stars: r.iter().map(|(_, s)| u64::from(*s)).sum() }
    }
}

impl LiveLink for Rated {
    fn host(&mut self, _: u64, _: HostOptions) -> Result<SessionInfo, String> {
        Err("no".into())
    }
    fn join(&mut self, _: u64, _: &str, _: &str) -> Result<(), String> {
        Err("no".into())
    }
    fn leave(&mut self, _: u64) {}
    fn presence(&mut self, _: u64, _: &Presence) {}
    fn send(&mut self, _: u64, _: ClientMsg) {}
    fn poll(&mut self) -> Vec<(u64, Event)> {
        Vec::new()
    }
    fn plugins(&mut self, _: &str, req: PluginReq) -> Result<PluginReply, String> {
        Ok(match req {
            PluginReq::Rate { rater, stars, .. } => {
                let mut r = self.1.lock().unwrap();
                r.retain(|(who, _)| *who != rater);
                r.push((rater, stars));
                drop(r);
                PluginReply::Rated(self.rating())
            }
            req => match reply(&self.0, req) {
                PluginReply::List(entries) => PluginReply::ListWithRatings(entries.into_iter().map(|e| (e, self.rating())).collect()),
                other => other,
            },
        })
    }
}

/// The Manage plugins window on the Browse tab of a directory listed through `link`.
fn browsing_through(link: Box<dyn LiveLink>) -> Ui {
    let mut s = Session::new();
    s.live.install(link);
    s.execute("plugin.directory.list", &json!({"server": "ws://127.0.0.1:9/"})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.plugins_window = true;
    u.app.ui.plugins_manage.tab = PluginsTab::Browse;
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    u
}

#[test]
fn the_browse_list_shows_stars_and_an_installed_plugin_is_rated() {
    let others = Arc::new(Mutex::new(Vec::new()));
    let mut u = browsing_through(Box::new(Rated(bundle(), others.clone())));
    assert!(shows(&mut u, "No ratings yet"), "unrated");
    // Others rate it: browsing again shows the stars, the average and the count.
    others.lock().unwrap().extend([("someone".to_string(), 5), ("someone else".to_string(), 4)]);
    u.app.session.execute("plugin.directory.list", &json!({})).unwrap();
    assert!(shows(&mut u, "4.5 (2 ratings)"));
    assert!(shows(&mut u, "Rated 4.5 out of 5"), "the stars say the average");
    assert!(named(&mut u, "Rate").is_empty(), "a plugin that isn't installed isn't rated");
    // Installed, its row offers Rate; Rate shows the stars to pick, and a star rates it.
    let install = centre(&named(&mut u, "Install")[0]);
    click(&mut u, install);
    u.frame(vec![]);
    let confirm = named(&mut u, "Install").into_iter().map(|n| centre(&n)).find(|p| p.distance(install) > 4.0).unwrap();
    click(&mut u, confirm);
    u.frame(vec![]);
    assert!(named(&mut u, "Rate 1 star").is_empty());
    let rate = centre(&named(&mut u, "Rate")[0]);
    click(&mut u, rate);
    u.frame(vec![]);
    assert!(shows(&mut u, "Your rating:"));
    for label in ["Rate 1 star", "Rate 2 stars", "Rate 5 stars"] {
        assert_eq!(named(&mut u, label).len(), 1, "{label}");
    }
    let two = centre(&named(&mut u, "Rate 2 stars")[0]);
    click(&mut u, two);
    u.frame(vec![]);
    assert!(u.app.ui.toast.as_ref().is_some_and(|(t, _)| t.contains("Rated Grid maker 2 stars")), "{:?}", u.app.ui.toast);
    assert_eq!(u.app.ui.plugins_manage.rating, None, "the stars to pick close");
    assert!(shows(&mut u, "3.7 (3 ratings)") && shows(&mut u, "Rated 3.7 out of 5"), "the row shows the new average");
    // Rating again replaces this app's rating.
    let rate = centre(&named(&mut u, "Rate")[0]);
    click(&mut u, rate);
    u.frame(vec![]);
    let five = centre(&named(&mut u, "Rate 5 stars")[0]);
    click(&mut u, five);
    u.frame(vec![]);
    assert!(shows(&mut u, "4.7 (3 ratings)"));
    assert_eq!(others.lock().unwrap().len(), 3);
}

#[test]
fn an_older_server_lists_its_plugins_and_says_ratings_arent_available() {
    let mut u = browsing_through(Box::new(Link(Arc::new(Mutex::new(0)), bundle(), None)));
    assert!(shows(&mut u, "Ratings aren't available"), "the window says so");
    assert_eq!(named(&mut u, "Install").len(), 1, "the listing still works");
    u.app.session.execute("plugin.directory.install", &json!({"id": ID, "confirm": true})).unwrap();
    u.frame(vec![]);
    assert!(named(&mut u, "Rate").is_empty() && !shows(&mut u, "No ratings yet"), "nothing to rate with");
}

/// Directories that answer later and keep ratings: the requests out, with their server, and the
/// answers handed back.
#[derive(Default)]
struct Servers {
    out: Vec<(u64, String, PluginReq)>,
    answers: Vec<Event>,
    /// Every rating sent: its server and its stars.
    rated: Vec<(String, u8)>,
}

struct Waits(Arc<Mutex<Servers>>);

impl LiveLink for Waits {
    fn host(&mut self, _: u64, _: HostOptions) -> Result<SessionInfo, String> {
        Err("no".into())
    }
    fn join(&mut self, _: u64, _: &str, _: &str) -> Result<(), String> {
        Err("no".into())
    }
    fn leave(&mut self, _: u64) {}
    fn presence(&mut self, _: u64, _: &Presence) {}
    fn send(&mut self, _: u64, _: ClientMsg) {}
    fn poll(&mut self) -> Vec<(u64, Event)> {
        std::mem::take(&mut self.0.lock().unwrap().answers).into_iter().map(|e| (0, e)).collect()
    }
    fn plugins(&mut self, _: &str, _: PluginReq) -> Result<PluginReply, String> {
        Err("the window waited for the directory".into())
    }
    fn background(&mut self, job: u64, req: NetRequest) -> bool {
        if let NetRequest::Plugins { server, req } = req {
            let mut w = self.0.lock().unwrap();
            if let PluginReq::Rate { stars, .. } = &req {
                w.rated.push((server.clone(), *stars));
            }
            w.out.push((job, server, req));
        }
        true
    }
}

/// Answer the requests out that `pick` picks (each server lists the plugin and takes ratings).
fn answer_some(servers: &Arc<Mutex<Servers>>, bytes: &[u8], pick: impl Fn(&PluginReq) -> bool) {
    let mut w = servers.lock().unwrap();
    let (now, later): (Vec<_>, Vec<_>) = std::mem::take(&mut w.out).into_iter().partition(|(_, _, r)| pick(r));
    w.out = later;
    for (job, _, req) in now {
        let reply = match req {
            PluginReq::Rate { stars, .. } => PluginReply::Rated(PluginRating { count: 1, stars: u64::from(stars) }),
            req => match reply(bytes, req) {
                PluginReply::List(entries) => PluginReply::ListWithRatings(entries.into_iter().map(|e| (e, PluginRating::default())).collect()),
                other => other,
            },
        };
        w.answers.push(Event::Net { job, reply: Box::new(NetReply::Plugins(Ok(reply))) });
    }
}

/// A plugin imported by hand has no directory of its own: its rating goes to the directory it was
/// rated in, even when another is browsed before the rating's answer comes.
#[test]
fn a_pending_rating_stays_with_the_directory_it_was_given_in() {
    use base64::Engine as _;
    let (servers, bytes) = (Arc::new(Mutex::new(Servers::default())), bundle());
    let wasm =
        wat::parse_str(r#"(module (memory (export "memory") 1) (func (export "figcraft_run") (param i32) (result i32) i32.const 0))"#).unwrap();
    let manifest = json!({"id": ID, "name": "Grid maker", "version": "1.0.0", "main": "g.wasm", "permissions": {"access": "write", "commands": ["shape.rectangle"]}});
    let mut s = Session::new();
    s.execute("plugin.import", &json!({"manifest": manifest, "wasm": base64::engine::general_purpose::STANDARD.encode(wasm)})).unwrap();
    assert_eq!(s.prefs.plugins[0].source, None, "imported, from no directory");
    s.live.install(Box::new(Waits(servers.clone())));
    let mut u = Ui::new(s);
    u.app.ui.plugins_window = true;
    u.app.ui.plugins_manage.tab = PluginsTab::Browse;
    u.app.ui.plugins_manage.server = Some("ws://a.example:9/".into());
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let browse = browse_button(&mut u);
    click(&mut u, browse);
    answer_some(&servers, &bytes, |_| true);
    u.frame(vec![]);
    // Rate it in directory A; the answer hasn't come when directory B is browsed and listed.
    let rate = centre(&named(&mut u, "Rate")[0]);
    click(&mut u, rate);
    u.frame(vec![]);
    let four = centre(&named(&mut u, "Rate 4 stars")[0]);
    click(&mut u, four);
    assert!(u.app.session.waiting_for("plugin.directory.rate"));
    u.app.ui.plugins_manage.server = Some("ws://b.example:9/".into());
    let browse = browse_button(&mut u);
    click(&mut u, browse);
    answer_some(&servers, &bytes, |r| matches!(r, PluginReq::List { .. }));
    u.frame(vec![]);
    assert_eq!(u.app.session.prefs.plugin_directory.as_deref(), Some("ws://b.example:9/"), "B is the directory browsed last");
    // The rating's answer arrives: nothing more is sent, and nothing to B.
    answer_some(&servers, &bytes, |_| true);
    u.frame(vec![]);
    u.frame(vec![]);
    assert!(!u.app.session.waiting_for("plugin.directory.rate"));
    assert!(u.app.ui.toast.as_ref().is_some_and(|(t, _)| t.contains("Rated Grid maker 4 stars")), "{:?}", u.app.ui.toast);
    let w = servers.lock().unwrap();
    assert!(w.out.is_empty(), "nothing more was asked: {:?}", w.out);
    assert_eq!(w.rated, [("ws://a.example:9/".to_string(), 4)], "one rating, to the directory it was given in");
}
