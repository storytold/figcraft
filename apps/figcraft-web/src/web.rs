//! The browser shell: web `Services` and the eframe web runner.

use figcraft_engine::Session;
use figcraft_engine::cmd::file::FileSnapshot;
use figcraft_ui_egui::{ContentsFuture, Delivery, FigApp, ManyContentsFuture, Services, TextFuture, ThumbnailFuture};
use wasm_bindgen::JsCast as _;

const CANVAS_ID: &str = "figcraft_canvas";
const LOADING_ID: &str = "figcraft_loading";
/// The button [`offer_on_loading`] adds there.
const OFFER_ID: &str = "figcraft_loading_offer";
/// What the page shows once it stopped on an internal error (styled in `index.html`).
const STOPPED_ID: &str = "figcraft_stopped";
/// The local storage key your name is kept under ([`crate::kept`]).
const NAME_KEY: &str = "figcraft.userName";
/// The local storage key the board timer's music settings are kept under ([`crate::kept`]).
const MUSIC_KEY: &str = "figcraft.timerMusic";
/// The local storage key your own keyboard shortcuts are kept under ([`crate::kept`]): a shortcuts
/// file, as Save… in the Keyboard shortcuts panel writes it.
const SHORTCUTS_KEY: &str = "figcraft.shortcuts";
/// The local storage key the board stickers used last are kept under ([`crate::kept`]): a JSON
/// list, newest first.
const STICKER_RECENTS_KEY: &str = "figcraft.stickerRecents";
/// The local storage key the recovery copies are kept under ([`crate::recovery`]): a JSON list of
/// base64 `.figcraft` files. A page for one document has a list of its own
/// ([`crate::page_document::PageDocument::recovery_key`]).
pub(crate) const RECOVERY_KEY: &str = "figcraft.recovery";

#[cfg(test)]
mod tests;

thread_local! {
    /// The files with unsaved changes as of the last frame, for the panic hook ([`crate::recovery`]).
    static UNSAVED: std::cell::RefCell<crate::recovery::Unsaved> = std::cell::RefCell::default();
    /// Whether this page is a host's (`?host=parent`, `data-host="page"`) or for one document
    /// (`data-document-key`): it keeps no recovery copies in the list the editor's pages share.
    static HOST_MODE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub fn start() {
    eframe::WebLogger::init(log::LevelFilter::Info).ok();
    // Before the runner's own hook, which logs the panic and then calls this one.
    keep_unsaved_on_panic();
    wasm_bindgen_futures::spawn_local(async {
        let Some(document) = web_sys::window().and_then(|w| w.document()) else {
            log::error!("no document");
            return;
        };
        let Some(canvas) = document.get_element_by_id(CANVAS_ID).and_then(|e| e.dyn_into::<web_sys::HtmlCanvasElement>().ok()) else {
            log::error!("missing <canvas id=\"{CANVAS_ID}\">");
            return;
        };
        // Host modes (`craft-web-host`): `?host=parent`, a same-origin page framing FigCraft, opens
        // documents in it and stores what it saves (`host`); unframed there is no parent, so that URL
        // on its own stays the normal app with downloads. `data-host="page"` on the canvas opts a
        // page in instead: it runs FigCraft in its own document and talks over DOM `CustomEvent`s on
        // the canvas. `?save=managed` (or `data-save="managed"` on the canvas) opts the host in to
        // confirmed saves: a document save waits for its `saved` (`host_saves`).
        let confirms_saves = crate::query::confirms_saves(&query(), canvas.get_attribute("data-save").as_deref());
        let control_attribute = canvas.has_attribute("data-control");
        // The server the page names for itself: the default for sharing, and the only one a host's
        // `figcraft:publish` goes to.
        let page_server = page_meta("figcraft-server").as_deref().and_then(crate::query::page_server);
        // `<web>embed`: the one page other sites may frame is only ever an embed (no host, no
        // workspace, no editor), whatever its query or fragment says.
        let embed_page = crate::query::embed_page(&web_sys::window().and_then(|w| w.location().pathname().ok()).unwrap_or_default());
        // `data-document-key`: the page is for one document kept in the browser (`page_document`).
        let named = crate::page_document::named(
            canvas.get_attribute("data-document-key").filter(|_| !embed_page).as_deref(),
            canvas.get_attribute("data-document-name").as_deref(),
        );
        let named = match named {
            crate::page_document::Named::Nothing => None,
            crate::page_document::Named::Document { key, name } => Some((key, name)),
            crate::page_document::Named::Unusable => {
                log::error!("the canvas's data-document-key can't be a document's key");
                show_loading(Some(figcraft_ui_egui::document_store::opening_message(figcraft_ui_egui::document_store::Opening::Unreadable)));
                return;
            }
        };
        let bridge = (!embed_page && named.is_none()).then(|| crate::host::Bridge::connect(&canvas, confirms_saves, page_server.clone())).flatten();
        // Workspace mode (`crate::workspace`): every file the page makes or opens is kept on its
        // server. Not in host mode, where the host keeps the files.
        let workspace = page_server
            .clone()
            .filter(|_| {
                !embed_page
                    && bridge.is_none()
                    && named.is_none()
                    && page_meta("figcraft-workspace").is_some_and(|c| c.trim().eq_ignore_ascii_case("on"))
            })
            .map(crate::workspace::Workspace::new);
        let app_bridge = bridge.clone();
        HOST_MODE.with(|h| h.set(bridge.is_some() || named.is_some()));
        let keeps_document = named.is_some();
        let mut options = eframe::WebOptions::default();
        // `?webgl`: force the WebGL2 backend (troubleshooting, and headless browsers whose WebGPU
        // adapter request returns nothing).
        if query().contains("webgl")
            && let eframe::egui_wgpu::WgpuSetup::CreateNew(create) = &mut options.wgpu_options.wgpu_setup
        {
            create.instance_descriptor.backends = eframe::wgpu::Backends::GL;
        }
        let pen_canvas = canvas.clone();
        let result = eframe::WebRunner::new()
            .start(
                canvas,
                options,
                Box::new(move |cc| {
                    // The UI runtime FigCraft's egui UI is hosted by; the page owns the canvas, so it has no window system.
                    figcraft_ui_egui::framework::install_headless(&cc.egui_ctx);
                    if let Some(rs) = &cc.wgpu_render_state {
                        log::info!("figcraft-web: wgpu backend {:?}", rs.adapter.get_info().backend);
                    }
                    let reduce_motion = web_sys::window().and_then(|w| w.match_media("(prefers-reduced-motion: reduce)").ok().flatten());
                    let hash = web_sys::window().and_then(|w| w.location().hash().ok()).unwrap_or_default();
                    // `#present=<file>&start=<frame>`: the page only presents that file (not in host
                    // mode, where the host sends the files).
                    let present = crate::query::present_entry(&hash)
                        .filter(|_| app_bridge.is_none() && named.is_none())
                        .map(|(file, start)| (decoded(file), start.map(decoded)));
                    // `<web>embed#join=<view link>`: the page shows that file read-only, framed by
                    // another page; without a link it only says so.
                    let embed = embed_page
                        .then(|| crate::query::embed(&hash).map(|(link, play)| (decoded(link), play.is_some(), play.flatten().map(decoded))));
                    let present = present.filter(|_| embed.is_none());
                    // A page that only presents or embeds keeps its file off the workspace.
                    let workspace = workspace.filter(|_| present.is_none() && embed.is_none());
                    // Host mode: the host sends the file to edit, so start with no document (the
                    // home screen), as the desktop app does without a file; so does a page that
                    // only presents or embeds, and a workspace, whose files are on its server.
                    // Otherwise the session starts with one new document.
                    // A page for one document opens it once it is read.
                    let empty = named.is_some() || app_bridge.is_some() || present.is_some() || embed.is_some() || workspace.is_some();
                    let mut session = if empty { Session::empty() } else { Session::new() };
                    // The host names its own server: the default for sharing, codes and the team list.
                    if let Some(server) = page_server {
                        session.prefs.publish_server = server;
                    }
                    crate::kept::restore_name(&mut session, local_storage().and_then(|s| s.get_item(NAME_KEY).ok().flatten()));
                    crate::kept::restore_timer_music(&mut session, local_storage().and_then(|s| s.get_item(MUSIC_KEY).ok().flatten()));
                    let bools =
                        crate::kept::KeptBools::restore(&mut session.prefs, |key| local_storage().and_then(|s| s.get_item(key).ok().flatten()));
                    crate::kept::restore_sticker_recents(&mut session, local_storage().and_then(|s| s.get_item(STICKER_RECENTS_KEY).ok().flatten()));
                    // Before the app is made, so the menus and the canvas start with your keys.
                    let shortcuts_left_out =
                        crate::kept::restore_shortcuts(&mut session, local_storage().and_then(|s| s.get_item(SHORTCUTS_KEY).ok().flatten()));
                    // A page that only presents leaves the files the last page kept for the editor, and so
                    // does a host's page: the host keeps its files, and the copies are the origin's. An
                    // embed above all: the page framing it must never get this site's files.
                    let editor = app_bridge.is_none() && named.is_none() && present.is_none() && embed.is_none();
                    let recovered = crate::recovery::reopen(&mut session, editor, || take_unsaved(RECOVERY_KEY));
                    // Live sessions: the browser joins sessions and publishes files to servers;
                    // whatever arrives on the socket wakes the page for a frame.
                    let ctx = cc.egui_ctx.clone();
                    session.live.install(Box::new(figcraft_collab_net::NetLink::new(std::sync::Arc::new(move || ctx.request_repaint()))));
                    let shortcuts = crate::kept::KeptShortcuts::new(&session.prefs);
                    let music = crate::kept::KeptTimerMusic::new(&session.prefs);
                    let sticker_recents = crate::kept::KeptStickerRecents::new(&session.prefs);
                    let document = named.map(|(key, name)| crate::page_document::PageDocument::open(key, name, &cc.egui_ctx));
                    let mut fig = FigApp::new(
                        session,
                        Box::new(WebServices {
                            reduce_motion,
                            ctx: cc.egui_ctx.clone(),
                            host: app_bridge.clone(),
                            document: document.clone(),
                            shortcuts,
                            music,
                            sticker_recents,
                            bools,
                            sound: crate::sound::WebSound::new(),
                        }),
                    );
                    fig.note_recovered(recovered);
                    fig.note_shortcuts_left_out(&shortcuts_left_out);
                    // A workspace opens on its files: Home ▸ Online lists the team's.
                    if workspace.is_some() {
                        fig.ui.home_view.section = figcraft_ui_egui::home::Section::Online;
                    }
                    if let Err(e) = crate::pasted::install(cc.egui_ctx.clone()) {
                        log::error!("couldn't listen for pasted images: {e:?}");
                    }
                    if let Err(e) = crate::pen::install(&pen_canvas) {
                        log::error!("couldn't listen for pen pressure: {e:?}");
                    }
                    // `?author=`: the host's name for the user signs this visit's comments and board
                    // notes (nothing is stored in the browser, so nothing needs keeping).
                    if app_bridge.is_some()
                        && let Some(author) = query_param("author")
                    {
                        crate::host::Bridge::set_author(&mut fig, &author);
                    }
                    // An embed joins its view link at once; `#present=`: open the file and present it;
                    // `#join=<link>`: join that session, as opening an invite link does on the desktop.
                    let mut prototype = None;
                    if let Some(embed) = embed {
                        let (link, play, start) = embed.map_or((None, false, None), |(link, play, start)| (Some(link), play, start));
                        if play {
                            prototype = crate::embed_messages::Bridge::connect(cc.egui_ctx.clone());
                        }
                        figcraft_ui_egui::view_only::embed(&mut fig, link.as_deref(), play, start);
                    } else if let Some((file, start)) = present {
                        let (name, read) = fetch_prototype(&file);
                        figcraft_ui_egui::view_only::open(&mut fig, &name, read, start);
                    } else if let Some(link) = crate::query::join_link(&hash).filter(|_| document.is_none()) {
                        figcraft_ui_egui::live::open_invite(&mut fig, &decoded(link));
                    }
                    // `?control` (or `data-control` on the canvas): `window.figcraft`, the page's control channel
                    // (crate::api), opt-in.
                    if crate::query::control(&query(), control_attribute) {
                        crate::api::connect(cc.egui_ctx.clone());
                        if let Err(e) = crate::api::install() {
                            log::error!("couldn't install window.figcraft: {e:?}");
                        }
                    }
                    // The host's files arrive on the app's own open path (a dropped file's).
                    if let Some(bridge) = &app_bridge {
                        bridge.listen(cc.egui_ctx.clone());
                    }
                    Ok(Box::new(WebShell { fig, host: app_bridge, document, prototype, workspace, to_refit: Vec::new() }))
                }),
            )
            .await;
        // Ready only once the runner is up: starting can still fail after the app is made.
        if let Some(bridge) = &bridge {
            match &result {
                Ok(()) => bridge.post_ready(),
                Err(e) => bridge.post_failed(&format!("{e:?}")),
            }
        }
        if let Some(el) = document.get_element_by_id(LOADING_ID) {
            match result {
                // The page's document takes it away once it is open.
                Ok(()) if keeps_document => {}
                Ok(()) => el.remove(),
                Err(e) => el.set_inner_html(&format!("<p>FigCraft failed to start: {e:?}</p><p>A browser with WebGPU or WebGL2 is required.</p>")),
            }
        }
    });
}

/// The browser can't catch a panic (wasm32 aborts), so the page ends with it: keep the files with
/// unsaved changes in the page's storage for the next page, and say so on the page.
fn keep_unsaved_on_panic() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        previous(info);
        // Callbacks that run after the page stopped can panic again: the files are kept once.
        ONCE.call_once(|| {
            // A page's own document tells what becomes of its changes itself.
            if crate::page_document::save_on_panic(unsaved_copies, show_stopped) {
                return;
            }
            // A host page keeps the files itself (it hears `dirty`); copies here would open in whichever document starts next.
            let (unsaved, kept) = if HOST_MODE.with(|h| h.get()) {
                (UNSAVED.with(|u| u.try_borrow().map(|u| u.count()).unwrap_or_default()), None)
            } else {
                let copies = unsaved_copies(None, 0);
                let given = copies.files.len();
                (copies.others, Some(given - crate::recovery::add(copies.files, &LocalSlot(RECOVERY_KEY)).len()))
            };
            show_stopped(&figcraft_ui_egui::browser_stopped(unsaved, kept));
        });
    }));
}

/// The recovery copies under a key of the page's local storage.
#[derive(Clone, Copy)]
pub(crate) struct LocalSlot<'a>(pub &'a str);

impl crate::recovery::Slot for LocalSlot<'_> {
    fn read(&self) -> Option<String> {
        local_storage()?.get_item(self.0).ok().flatten()
    }
    fn write(&self, list: &str) -> bool {
        local_storage().is_some_and(|s| s.set_item(self.0, list).is_ok())
    }
}

/// Note the files with unsaved changes as `s` has them now, for the panic hook.
fn follow_unsaved(s: &Session) {
    UNSAVED.with(|u| u.try_borrow_mut().map(|mut u| u.follow(s))).ok();
}

/// The files with unsaved changes, the page's own document in the tab `document`, of about `size`
/// bytes, apart.
fn unsaved_copies(document: Option<u64>, size: u64) -> crate::recovery::Copies {
    UNSAVED.with(|u| u.try_borrow_mut().map(|mut u| u.split_sized(document, size)).unwrap_or_default())
}

/// The files the last page kept under `key` when it stopped, removed from the storage.
fn take_unsaved(key: &str) -> Option<String> {
    let storage = local_storage()?;
    let kept = storage.get_item(key).ok().flatten();
    // Gone before they open: a copy that stops the page again must not come back on every reload
    // (once a frame ran, the files it opened are followed as any unsaved file).
    let _ = storage.remove_item(key);
    kept
}

/// Say on the page that it stopped (the canvas stays as it was).
fn show_stopped(text: &str) {
    let Some(document) = web_sys::window().and_then(|w| w.document()) else { return };
    if let Some(said) = document.get_element_by_id(STOPPED_ID) {
        said.set_text_content(Some(text));
        return;
    }
    let (Ok(el), Some(body)) = (document.create_element("div"), document.body()) else { return };
    el.set_id(STOPPED_ID);
    el.set_text_content(Some(text));
    let _ = body.append_child(&el);
}

/// Say `text` where the page says it loads, over the app; `None`: the app shows.
pub(crate) fn show_loading(text: Option<&str>) {
    let Some(el) = web_sys::window().and_then(|w| w.document()).and_then(|d| d.get_element_by_id(LOADING_ID)) else { return };
    match text {
        // The page may show more than words there (a logo): they have a place of their own then.
        Some(text) => el.query_selector("[role=status]").ok().flatten().unwrap_or(el).set_text_content(Some(text)),
        None => el.remove(),
    }
}

/// A button under what [`show_loading`] says, until that changes. It takes the keyboard's focus: it is
/// all there is to use, and from the canvas the Tab key doesn't reach it.
pub(crate) fn offer_on_loading(label: &str, clicked: impl FnMut() + 'static) {
    let page = web_sys::window().and_then(|w| w.document());
    let Some((page, el)) = page.and_then(|p| Some((p.clone(), p.get_element_by_id(LOADING_ID)?))) else { return };
    let Some(button) = page.create_element("button").ok().and_then(|b| b.dyn_into::<web_sys::HtmlElement>().ok()) else { return };
    // One offered before stays where the page keeps the words in a place of their own.
    if let Some(before) = page.get_element_by_id(OFFER_ID) {
        before.remove();
    }
    button.set_id(OFFER_ID);
    button.set_text_content(Some(label));
    button.style().set_css_text("margin-top:12px;padding:6px 12px;font:inherit;pointer-events:auto");
    let clicked = wasm_bindgen::closure::Closure::<dyn FnMut()>::new(clicked).into_js_value();
    if button.add_event_listener_with_callback("click", clicked.unchecked_ref()).and_then(|()| el.append_child(&button)).is_err() {
        log::error!("couldn't offer {label}");
    }
    let _ = button.focus();
}

/// `escaped`, unescaped (as it is when it can't be).
fn decoded(escaped: &str) -> String {
    js_sys::decode_uri_component(escaped).ok().and_then(|s| s.as_string()).unwrap_or_else(|| escaped.to_string())
}

/// The prototype file `file` names (a path or URL, unescaped) and its contents on their way. Only a
/// file on this page's own site is fetched ([`crate::query::same_site`]).
fn fetch_prototype(file: &str) -> (String, figcraft_ui_egui::ReadFuture) {
    let location = web_sys::window().map(|w| w.location());
    let base = location.as_ref().and_then(|l| l.href().ok()).unwrap_or_default();
    let page_origin = location.as_ref().and_then(|l| l.origin().ok()).unwrap_or_default();
    let url = web_sys::Url::new_with_base(file, &base).ok().filter(|u| crate::query::same_site(&u.protocol(), &u.origin(), &page_origin));
    let Some(url) = url else {
        let why = figcraft_ui_egui::view_only::elsewhere(file);
        return (crate::query::file_name(file), Box::pin(std::future::ready(Err(why))));
    };
    let name = crate::query::file_name(&decoded(&url.pathname()));
    (name.clone(), Box::pin(fetch_bytes(url.href(), name)))
}

/// The file at `href` (on this page's site), named `name` in what the user is told.
async fn fetch_bytes(href: String, name: String) -> Result<Vec<u8>, String> {
    use wasm_bindgen_futures::JsFuture;
    let failed = |why: &str| figcraft_ui_egui::view_only::not_downloaded(&name, why);
    let js = |e: wasm_bindgen::JsValue| failed(&e.as_string().unwrap_or_else(|| format!("{e:?}")));
    let window = web_sys::window().ok_or_else(|| failed("no window"))?;
    let init = web_sys::RequestInit::new();
    // This site only, its redirects too; its cookies go along, as they do for the page.
    init.set_mode(web_sys::RequestMode::SameOrigin);
    init.set_credentials(web_sys::RequestCredentials::SameOrigin);
    let response: web_sys::Response = JsFuture::from(window.fetch_with_str_and_init(&href, &init)).await.map_err(js)?.dyn_into().map_err(js)?;
    if !response.ok() {
        return Err(failed(&format!("{} {}", response.status(), response.status_text())));
    }
    // Refused before it is read when the site says it is too large, and after if it said nothing.
    let said = response.headers().get("content-length").ok().flatten().and_then(|l| l.parse::<f64>().ok()).unwrap_or(0.0);
    figcraft_ui_egui::browser_can_read(&name, said)?;
    let body = js_sys::Uint8Array::new(&JsFuture::from(response.array_buffer().map_err(js)?).await.map_err(js)?);
    figcraft_ui_egui::browser_can_read(&name, f64::from(body.length()))?;
    Ok(body.to_vec())
}

/// The page's local storage (`None` where the browser keeps none, e.g. storage turned off).
fn local_storage() -> Option<web_sys::Storage> {
    web_sys::window().and_then(|w| w.local_storage().ok().flatten())
}

/// The `content` of the page's `<meta name="…">`, if it has one.
fn page_meta(name: &str) -> Option<String> {
    let document = web_sys::window()?.document()?;
    document.query_selector(&format!("meta[name=\"{name}\"]")).ok().flatten()?.get_attribute("content")
}

/// The clock confirmed saves time out by (milliseconds; `Date.now()`, which
/// [`crate::host_saves`] tolerates going back).
fn now_ms() -> u64 {
    js_sys::Date::now().max(0.0) as u64
}

fn query() -> String {
    web_sys::window().and_then(|w| w.location().search().ok()).unwrap_or_default()
}

fn query_param(key: &str) -> Option<String> {
    web_sys::UrlSearchParams::new_with_str(&query()).ok()?.get(key)
}

struct WebShell {
    fig: FigApp,
    /// The host bridge, when the page hosts the app (`?host=parent` or `data-host="page"`).
    host: Option<crate::host::Bridge>,
    /// The page's own document (`data-document-key`): opened first, saved as it changes.
    document: Option<crate::page_document::PageDocument>,
    prototype: Option<crate::embed_messages::Bridge>,
    /// Workspace mode: new files go to the page's server (`crate::workspace`).
    workspace: Option<crate::workspace::Workspace>,
    /// The open files (their `uid`) to fit to the fonts that came, each when it is shown.
    to_refit: Vec<u64>,
}

impl eframe::App for WebShell {
    // eframe runs `logic` for visible tabs and, with only `run_logic`, for hidden ones: keep
    // autosave/live/control deadlines moving without a paint. `FigApp::ui` does not repeat it.
    /// Run the browser shell's eframe logic callback: handle what the host sent (its files join
    /// the app's open queue, its save confirmations mark documents saved), guard `background_tick`
    /// so hidden tabs still advance autosave, live and control deadlines without painting, and
    /// report unsaved changes to the host. `FigApp::ui` does not repeat it.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Every frame, hidden or not, starts here: what the last one left is what a panic keeps.
        follow_unsaved(&self.fig.session);
        // Files the host sent join the app's own open queue (a dropped file's), and its answers to
        // confirmed saves land, in the order they came (crate::host).
        if let Some(bridge) = &self.host {
            bridge.frame(&mut self.fig, ctx, now_ms());
        }
        if let Some(document) = &self.document {
            let s = &mut self.fig.session;
            // What a page that stopped kept comes back behind the document: its other files, and the
            // document's own changes when the store didn't get them.
            if document.frame(s, ctx) {
                let front = s.active;
                let recovered = crate::recovery::restore(s, take_unsaved(document.recovery_key()));
                s.active = front;
                self.fig.note_recovered(recovered);
            }
        }
        figcraft_ui_egui::windows::guard(&mut self.fig, ctx, |fig| fig.background_tick(ctx));
        if let Some(workspace) = &mut self.workspace {
            let s = &self.fig.session;
            // `collab.publish` publishes the file in front: bring the chosen one there for it (a
            // recovered file may be behind), then put back the one you had.
            if let Some((uid, params)) = workspace.next_publish(s)
                && let Some(index) = s.docs.iter().position(|d| d.uid == uid)
            {
                let front = s.active;
                self.fig.run("doc.switch", serde_json::json!({ "index": index }));
                self.fig.run("collab.publish", params);
                self.fig.run("doc.switch", serde_json::json!({ "index": front }));
            }
        }
        // The host hears when unsaved changes appear or go away (crate::host).
        if let Some(bridge) = &self.host {
            bridge.set_dirty(self.fig.session.docs.iter().any(|d| d.is_dirty()));
        }
        self.fig.close_path(ctx);
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        // Nothing to type, drop or paste into before the document is open.
        if self.document.as_ref().is_some_and(|d| !d.is_open()) {
            raw_input.events.clear();
            raw_input.dropped_files.clear();
        }
        // Pointer and key events sent over the control channel (`ui.input`), for the frame about
        // to draw: the batch is applied by this frame and acknowledged once it is presented, as on
        // the desktop (`apps/figcraft/src/main.rs`). Without this hook the batch sat in its queue
        // and its promise never settled.
        self.fig.before_input_with_system_theme(ctx, raw_input.system_theme);
        let events = figcraft_ui_egui::windows::take_input(&mut self.fig, raw_input.viewport_id);
        raw_input.events.extend(events);
        crate::pasted::begin_frame(&mut self.fig, raw_input, ctx);
        // A pen's pressure from the page's pointer events, which egui's events don't carry (crate::pen).
        self.fig.canvas.set_pen_pressure(crate::pen::take());
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // The page says what it waits for (`show_loading`).
        if self.document.as_ref().is_some_and(|d| !d.is_open()) {
            return;
        }
        self.fig.control_queue.extend(crate::api::take_requests());
        if ui.ctx().current_pass_index() == 0
            && let Some(bridge) = &self.prototype
        {
            bridge.navigate(self.fig.ui.present.as_mut(), ui.ctx());
        }
        self.fig.ui(ui);
        if !ui.ctx().will_discard()
            && let Some(bridge) = &mut self.prototype
        {
            bridge.shown(self.fig.ui.present.as_ref());
        }
        // The fonts on this computer that text asked for this frame are read; once none is still
        // coming, auto-sizing text measured in a fallback fits them, in files opened meanwhile too.
        crate::local_fonts::load_wanted(ui.ctx());
        if !crate::local_fonts::coming() && crate::local_fonts::take_loaded() {
            self.to_refit = self.fig.session.docs.iter().map(|d| d.uid).collect();
        }
        if !crate::local_fonts::coming()
            && let Ok(shown) = self.fig.session.ds()
            && let Some(i) = self.to_refit.iter().position(|uid| *uid == shown.uid)
        {
            // Its other pages may use fonts nothing has asked for yet: the file waits for those
            // too, whether they can be read or not.
            figcraft_engine::fonts::ask_for_fonts(shown.document_itself());
            crate::local_fonts::load_wanted(ui.ctx());
            if !crate::local_fonts::coming() {
                self.to_refit.swap_remove(i);
                self.fig.run("text.refit", serde_json::json!({}));
            }
        }
        // The page can go away, or stop, before the next frame: it must know of this one's edits.
        if let Some(document) = &self.document {
            follow_unsaved(&self.fig.session);
            document.follow(&self.fig.session, ui.ctx());
            document.show_state(&mut self.fig, ui.ctx());
        }
    }
}

/// Browser services. Files are opened and imported through the browser's file picker, which hands
/// over their contents (pickers that need a path return nothing, the trait's defaults); files are
/// saved as downloads, or handed to the host page in host mode. Copies go to the system clipboard
/// through egui's output; pastes arrive as paste events with their text or image. A command with no
/// paste event (Paste to replace) asks the browser for the text, which may ask the user first.
struct WebServices {
    /// `prefers-reduced-motion: reduce` (it follows the setting while the page is open).
    reduce_motion: Option<web_sys::MediaQueryList>,
    ctx: egui::Context,
    /// The host bridge in host mode: files are handed over instead of downloaded ([`crate::host`]).
    host: Option<crate::host::Bridge>,
    /// The page's own document: a Save of it goes to the browser's storage ([`crate::page_document`]).
    document: Option<crate::page_document::PageDocument>,
    /// The shortcuts the storage holds as far as this page knows: only a change here is written.
    shortcuts: crate::kept::KeptShortcuts,
    /// The timer music the storage holds as far as this page knows: only a change here is written.
    music: crate::kept::KeptTimerMusic,
    /// The stickers used last the storage holds as far as this page knows: only a change here is
    /// written.
    sticker_recents: crate::kept::KeptStickerRecents,
    bools: crate::kept::KeptBools,
    /// The board timer's music ([`crate::sound`]).
    sound: crate::sound::WebSound,
}

impl Services for WebServices {
    /// An `<input type="file">` taking `exts`, clicked; its file is read once picked.
    fn pick_open_contents(&mut self, _title: &str, exts: &[&str]) -> Option<ContentsFuture> {
        let accept = exts.iter().map(|e| format!(".{e}")).collect::<Vec<_>>().join(",");
        Some(Box::pin(async move {
            pick_file(&accept).await.unwrap_or_else(|e| {
                log::error!("couldn't open a file: {e:?}");
                None
            })
        }))
    }
    /// [`Self::pick_open_contents`] with the input taking several files.
    fn pick_open_contents_many(&mut self, _title: &str, exts: &[&str]) -> Option<ManyContentsFuture> {
        let accept = exts.iter().map(|e| format!(".{e}")).collect::<Vec<_>>().join(",");
        Some(Box::pin(async move {
            pick_files(&accept, true).await.unwrap_or_else(|e| {
                log::error!("couldn't open files: {e:?}");
                None
            })
        }))
    }
    fn picture_thumbnail(&mut self, bytes: Vec<u8>, side: u32) -> Option<ThumbnailFuture> {
        Some(Box::pin(async move {
            picture_thumbnail(&bytes, side).await.unwrap_or_else(|e| {
                log::error!("couldn't make a thumbnail: {e:?}");
                None
            })
        }))
    }
    fn downloads(&self) -> bool {
        true
    }
    /// A Blob behind a temporary `<a download>` link, clicked and removed; in host mode the file
    /// goes to the host page instead ([`crate::host`]).
    fn download(&mut self, name: &str, bytes: &[u8]) -> bool {
        if crate::api::capture(name, bytes) {
            return true;
        }
        if let Some(bridge) = &self.host {
            return bridge.post_save(name, bytes, None, false);
        }
        match download(name, bytes) {
            Ok(()) => true,
            Err(e) => {
                log::error!("couldn't download {name}: {e:?}");
                false
            }
        }
    }
    /// The document's own file (Save, Save As): as [`download`](Self::download), except that a
    /// host that confirms saves gets it with an `id` and it stays unsaved until the host answers
    /// ([`crate::host`]).
    fn deliver_document(&mut self, name: &str, bytes: &[u8], file: FileSnapshot, save_as: bool) -> Delivery {
        if crate::api::capture(name, bytes) {
            return Delivery::Saved;
        }
        if let Some(bridge) = &self.host {
            return bridge.post_document(name, bytes, file, save_as, now_ms(), &self.ctx);
        }
        if self.download(name, bytes) { Delivery::Saved } else { Delivery::Refused }
    }
    fn save_kept(&mut self, s: &Session, doc: u64) -> Option<Delivery> {
        let document = self.document.as_ref()?;
        let delivery = document.save_now(s, doc, &self.ctx)?;
        if let Some(name) = document.file_name(doc) {
            crate::api::forget(&name);
        }
        Some(delivery)
    }
    fn host_file(&self, doc: u64) -> Option<String> {
        if let Some(document) = &self.document {
            return document.file_name(doc);
        }
        self.host.as_ref()?.host_file(doc)
    }
    fn clipboard_set_text(&mut self, s: &str) {
        figcraft_ui_egui::egui_copy_text(&self.ctx, s);
    }
    fn clipboard_set_png(&mut self, w: u32, h: u32, rgba: &[u8]) {
        figcraft_ui_egui::egui_copy_png(&self.ctx, w, h, rgba);
    }
    fn clipboard_get_png(&mut self) -> Option<Vec<u8>> {
        crate::pasted::take_png()
    }
    /// A page served over plain HTTP, or an older browser, can't read the clipboard, and a read the
    /// browser (or the user) refuses fails: both are failed reads, never an empty clipboard.
    fn clipboard_read_text(&mut self) -> TextFuture {
        let clipboard = web_sys::window().map(|w| w.navigator().clipboard()).filter(|c| js_sys::Reflect::has(c, &"readText".into()).unwrap_or(false));
        let Some(clipboard) = clipboard else { return Box::pin(std::future::ready(Err(()))) };
        let read = clipboard.read_text();
        Box::pin(async move { wasm_bindgen_futures::JsFuture::from(read).await.map(|t| t.as_string()).map_err(|_| ()) })
    }
    fn open_url(&mut self, url: &str) {
        let Some(window) = web_sys::window() else { return };
        if let Err(e) = window.open_with_url_and_target_and_features(url, "_blank", "noopener,noreferrer") {
            log::error!("couldn't open {url}: {e:?}");
        }
    }
    /// The page itself goes to `url` (an Open link action that doesn't open a new tab). Only web
    /// and mail links reach here ([`figcraft_engine::doc_urls::openable`]).
    fn open_url_here(&mut self, url: &str) {
        if let Some(document) = &self.document {
            document.leave_for(url, &self.ctx);
            return;
        }
        let Some(window) = web_sys::window() else { return };
        if let Err(e) = window.location().set_href(url) {
            log::error!("couldn't open {url}: {e:?}");
        }
    }
    fn reduce_motion(&self) -> bool {
        self.reduce_motion.as_ref().is_some_and(web_sys::MediaQueryList::matches)
    }
    /// Keep the preferences supported in browser storage (see [`crate::kept`]).
    fn save_prefs(&mut self, prefs: &figcraft_engine::Prefs) {
        let Some(storage) = local_storage() else { return };
        if let Err(e) = storage.set_item(NAME_KEY, &prefs.user_name) {
            log::warn!("couldn't keep your name: {e:?}");
        }
        self.bools.save(prefs, |key, value| storage.set_item(key, value));
        if let Some(music) = self.music.changed(prefs) {
            match storage.set_item(MUSIC_KEY, &music) {
                Ok(()) => self.music.written(music),
                Err(e) => log::warn!("couldn't keep the timer music: {e:?}"),
            }
        }
        if let Some(recents) = self.sticker_recents.changed(prefs) {
            match storage.set_item(STICKER_RECENTS_KEY, &recents) {
                Ok(()) => self.sticker_recents.written(recents),
                Err(e) => log::warn!("couldn't keep the stickers you used last: {e:?}"),
            }
        }
        let Some(now) = self.shortcuts.changed(prefs) else { return };
        let kept = match &now {
            Some(file) => storage.set_item(SHORTCUTS_KEY, file),
            None => storage.remove_item(SHORTCUTS_KEY),
        };
        match kept {
            Ok(()) => self.shortcuts.written(now),
            Err(e) => log::warn!("couldn't keep your shortcuts: {e:?}"),
        }
    }
    /// Web Audio, where the browser has it.
    fn sound(&self) -> bool {
        self.sound.available()
    }
    fn loop_play(&mut self, pcm: std::sync::Arc<[f32]>, rate: u32, volume: f32) -> bool {
        self.sound.play(&pcm, rate, volume)
    }
    fn loop_volume(&mut self, volume: f32) {
        self.sound.set_volume(volume);
    }
    fn loop_stop(&mut self) {
        self.sound.stop();
    }
    /// The browser's language (`navigator.language`).
    fn system_language(&self) -> Option<String> {
        web_sys::window().and_then(|w| w.navigator().language())
    }
    /// The Gamepad API's controllers with the standard mapping (its button order is the layout's;
    /// others are skipped). Browsers list controllers once one of their buttons is pressed.
    fn gamepad_held(&mut self) -> u32 {
        let Some(pads) = web_sys::window().and_then(|w| w.navigator().get_gamepads().ok()) else { return 0 };
        let mut held = 0;
        for pad in pads.iter().filter_map(|p| p.dyn_into::<web_sys::Gamepad>().ok()) {
            if pad.mapping() != web_sys::GamepadMappingType::Standard {
                continue;
            }
            for (i, b) in pad.buttons().iter().take(32).enumerate() {
                if b.dyn_into::<web_sys::GamepadButton>().is_ok_and(|b| b.pressed()) {
                    held |= 1 << i;
                }
            }
        }
        held
    }
    /// Local Font Access (`window.queryLocalFonts`, Chromium), not asked yet.
    fn can_ask_for_local_fonts(&self) -> bool {
        crate::local_fonts::can_ask()
    }
    fn ask_for_local_fonts(&mut self) {
        crate::local_fonts::ask(self.ctx.clone());
    }
}

/// The file picked in the browser's file picker (`accept`: the extensions it offers), with its
/// name; `None` when the picker is cancelled, `Some(Err)` with what to tell the user when the file
/// can't be read.
async fn pick_file(accept: &str) -> Result<Option<Result<(String, Vec<u8>), String>>, wasm_bindgen::JsValue> {
    Ok(pick_files(accept, false).await?.and_then(|files| files.into_iter().next()))
}

/// [`pick_file`] for one or, when `multiple`, several files: each read in turn, in the order the
/// picker lists them; `None` when the picker is cancelled or picked nothing.
async fn pick_files(accept: &str, multiple: bool) -> Result<Option<Vec<Result<(String, Vec<u8>), String>>>, wasm_bindgen::JsValue> {
    let window = web_sys::window().ok_or("no window")?;
    let document = window.document().ok_or("no document")?;
    let body = document.body().ok_or("no body")?;
    let input: web_sys::HtmlInputElement = document.create_element("input")?.dyn_into()?;
    input.set_type("file");
    input.set_accept(accept);
    input.set_multiple(multiple);
    input.set_hidden(true);
    // Some browsers (older Safari) open the picker only for an input in the page.
    body.append_child(&input)?;
    let (closed, picker) = PickerClosed::new(&window, input.clone());
    input.click();
    let result = wasm_bindgen_futures::JsFuture::from(closed).await;
    let files: Vec<web_sys::File> = input.files().map(|files| (0..files.length()).filter_map(|i| files.get(i)).collect()).unwrap_or_default();
    drop(picker);
    result?;
    if files.is_empty() {
        return Ok(None);
    }
    let mut read = Vec::with_capacity(files.len());
    for file in &files {
        read.push(read_file(file).await.map(|bytes| (file.name(), bytes)));
    }
    Ok(Some(read))
}

/// Image `bytes` decoded by the browser (`createImageBitmap`, which decodes away from the page's
/// thread) and drawn at most `side` pixels on its longer side, at the size
/// [`figcraft_ui_egui::place_queue::thumbnail_size`] gives; `None` when the browser can't
/// decode them.
async fn picture_thumbnail(bytes: &[u8], side: u32) -> Result<Option<([usize; 2], Vec<u8>)>, wasm_bindgen::JsValue> {
    use wasm_bindgen::JsValue;
    use wasm_bindgen_futures::JsFuture;
    let call = |target: &JsValue, name: &str, args: &[JsValue]| -> Result<JsValue, JsValue> {
        let f: js_sys::Function = js_sys::Reflect::get(target, &name.into())?.dyn_into()?;
        f.apply(target, &args.iter().collect::<js_sys::Array>())
    };
    let window = web_sys::window().ok_or("no window")?;
    let blob = web_sys::Blob::new_with_u8_array_sequence(&js_sys::Array::of1(&js_sys::Uint8Array::from(bytes)))?;
    let Ok(bitmap) = JsFuture::from(js_sys::Promise::from(call(&window, "createImageBitmap", &[blob.into()])?)).await else { return Ok(None) };
    let size = |key: &str| js_sys::Reflect::get(&bitmap, &key.into()).ok().and_then(|v| v.as_f64()).unwrap_or(0.0);
    let (w, h) = (size("width"), size("height"));
    if w < 1.0 || h < 1.0 {
        return Ok(None);
    }
    let [tw, th] = figcraft_ui_egui::place_queue::thumbnail_size(w, h, side);
    let canvas: web_sys::HtmlCanvasElement = window.document().ok_or("no document")?.create_element("canvas")?.dyn_into()?;
    canvas.set_width(tw);
    canvas.set_height(th);
    let ctx: JsValue = canvas.get_context("2d")?.ok_or("no 2d context")?.into();
    js_sys::Reflect::set(&ctx, &"imageSmoothingQuality".into(), &"high".into())?;
    let (tw_js, th_js) = (JsValue::from(tw), JsValue::from(th));
    let drawn = call(&ctx, "drawImage", &[bitmap.clone(), 0.into(), 0.into(), tw_js.clone(), th_js.clone()]);
    call(&bitmap, "close", &[])?;
    drawn?;
    let image = call(&ctx, "getImageData", &[0.into(), 0.into(), tw_js, th_js])?;
    let data: js_sys::Uint8ClampedArray = js_sys::Reflect::get(&image, &"data".into())?.dyn_into()?;
    Ok(Some(([tw as usize, th as usize], data.to_vec())))
}

/// The contents of a file the browser handed over, or why they can't be read.
pub(crate) async fn read_file(file: &web_sys::File) -> Result<Vec<u8>, String> {
    let name = file.name();
    figcraft_ui_egui::browser_can_read(&name, file.size())?;
    match wasm_bindgen_futures::JsFuture::from(file.array_buffer()).await {
        Ok(buffer) => Ok(js_sys::Uint8Array::new(&buffer).to_vec()),
        Err(e) => {
            log::error!("couldn't read {name}: {e:?}");
            Err(figcraft_ui_egui::unreadable(&name))
        }
    }
}

/// How long after the page gets focus back the file picker counts as closed (milliseconds): a
/// picked file's `change` can come just after the focus, and must win. A `change` later than this
/// (a slow cloud-backed file in a browser that never sends `cancel`) counts as a cancel.
const PICKER_FOCUS_SETTLE_MS: i32 = 1_000;

/// Settles a file picker's promise once: on `change` (a file was picked), on `cancel` (closed
/// without one) or shortly after the page gets focus back, for browsers that never send `cancel`
/// (Safari before 16.4), where the pick would otherwise stay pending and block every later one.
/// Dropping it (also when the pick is abandoned) removes the input, the focus listener and its timer.
struct PickerClosed {
    window: web_sys::Window,
    input: web_sys::HtmlInputElement,
    _settle: wasm_bindgen::closure::Closure<dyn FnMut()>,
    on_focus: wasm_bindgen::closure::Closure<dyn FnMut()>,
    timer: std::rc::Rc<std::cell::Cell<Option<i32>>>,
}

impl PickerClosed {
    fn new(window: &web_sys::Window, input: web_sys::HtmlInputElement) -> (js_sys::Promise, Self) {
        let resolve = std::rc::Rc::new(std::cell::RefCell::new(None::<js_sys::Function>));
        let slot = resolve.clone();
        let closed = js_sys::Promise::new(&mut |res, _rej| *slot.borrow_mut() = Some(res));
        let settle = wasm_bindgen::closure::Closure::<dyn FnMut()>::new(move || {
            if let Some(res) = resolve.borrow_mut().take() {
                let _ = res.call0(&wasm_bindgen::JsValue::NULL);
            }
        });
        let _ = input.add_event_listener_with_callback("change", settle.as_ref().unchecked_ref());
        let _ = input.add_event_listener_with_callback("cancel", settle.as_ref().unchecked_ref());
        let timer = std::rc::Rc::new(std::cell::Cell::new(None));
        let (w, t, f) = (window.clone(), timer.clone(), settle.as_ref().unchecked_ref::<js_sys::Function>().clone());
        let on_focus = wasm_bindgen::closure::Closure::<dyn FnMut()>::new(move || {
            if t.get().is_none() {
                t.set(w.set_timeout_with_callback_and_timeout_and_arguments_0(&f, PICKER_FOCUS_SETTLE_MS).ok());
            }
        });
        let _ = window.add_event_listener_with_callback("focus", on_focus.as_ref().unchecked_ref());
        (closed, Self { window: window.clone(), input, _settle: settle, on_focus, timer })
    }
}

impl Drop for PickerClosed {
    fn drop(&mut self) {
        if let Some(t) = self.timer.take() {
            self.window.clear_timeout_with_handle(t);
        }
        let _ = self.window.remove_event_listener_with_callback("focus", self.on_focus.as_ref().unchecked_ref());
        self.input.remove();
    }
}

pub(crate) fn download(name: &str, bytes: &[u8]) -> Result<(), wasm_bindgen::JsValue> {
    let window = web_sys::window().ok_or("no window")?;
    let document = window.document().ok_or("no document")?;
    let body = document.body().ok_or("no body")?;
    let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(bytes));
    let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &{
        let o = web_sys::BlobPropertyBag::new();
        o.set_type("application/octet-stream");
        o
    })?;
    let url = web_sys::Url::create_object_url_with_blob(&blob)?;
    let a: web_sys::HtmlAnchorElement = document.create_element("a")?.dyn_into()?;
    a.set_href(&url);
    a.set_download(name);
    body.append_child(&a)?;
    a.click();
    a.remove();
    // Revoked later, not at once: some browsers cancel a download whose URL goes before it starts.
    let revoke = wasm_bindgen::closure::Closure::once_into_js(move || {
        let _ = web_sys::Url::revoke_object_url(&url);
    });
    // Without the timer the URL just stays until the page closes.
    let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(revoke.unchecked_ref(), REVOKE_DOWNLOAD_MS);
    Ok(())
}

/// How long a download's object URL is kept (milliseconds).
const REVOKE_DOWNLOAD_MS: i32 = 40_000;
