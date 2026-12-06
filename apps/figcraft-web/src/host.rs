//! Host modes: a page that runs FigCraft (as an `<iframe>`, or in its own document) opens
//! documents in it and stores what it saves instead of the browser downloading. The messages
//! and the two transports are `craft-web-host`'s (storytold/craft-libs): the same contract as
//! the other Craft apps' bridges. This module is FigCraft's part of it.
//!
//! - `?host=parent` (an `<iframe>`, such as a Nextcloud app) talks to the same-origin parent over
//!   `postMessage`; `data-host="page"` on the canvas (the page's own document) uses DOM
//!   `CustomEvent`s on the canvas instead. `?host=parent` wins when both are present.
//! - `figcraft:ready` (to the host) once the app is running and listening; send a file now.
//! - `figcraft:open` (from the host): `{ name, bytes }`. It opens exactly as a file picked with
//!   File › Open or dropped on the window would (the app's own open queue, with its "Opening as
//!   a new file" card). A payload over the browser's own open limit
//!   ([`figcraft_ui_egui::browser_can_read`]'s 512 MB) is refused before its bytes are copied,
//!   and anything malformed is ignored. FigCraft reads whole files, so it says `file: false` in
//!   `ready` and a host sends `bytes`.
//! - `figcraft:save` (to the host): `{ name, saveAs, bytes }` for every file the app hands its
//!   download service; in host mode nothing reaches the browser's downloads. `saveAs` says whether
//!   the file becomes the document's file ([`crate::hostmode::save_as`]):
//!   - A Save of the file the host opened, under its own name: `false`.
//!   - A document file (`.figcraft` or `.json`, the formats `file.save` and `file.saveAs` write)
//!     under a name the host didn't open — Save As, or a Save of a document the host never sent
//!     (an untitled one): `true`. It becomes the document's file; the next Save sends its name
//!     with `false`. Names compare without case.
//!   - Everything else is a copy or export that never becomes the document: `false` — rendered
//!     images, SVG and PDF, `.fig` copies, and the variables exports (a `.variables.json`
//!     sidecar's `.json` extension doesn't make it a document).
//! - Confirmed saves, opt-in: with `?save=managed` in the URL, or `data-save="managed"` on the
//!   canvas ([`crate::query::confirms_saves`]), each Save and Save As of the document carries an
//!   `id` (`save-1`, `save-2`, …) and the document keeps its unsaved changes until the host answers
//!   `figcraft:saved` with that `id` ([`crate::host_saves`]). Then it is saved as of the file the
//!   host stored, so edits made meanwhile stay unsaved, and a Save As becomes the document's file
//!   only then. Answers for any other `id` are ignored; a newer save replaces the one waiting; a
//!   file the host opens forgets it (the user is told). Without an answer within 30 seconds the save counts as not
//!   stored: the user is told and the host gets `figcraft:failed` with the `id`. Copies and exports
//!   carry no `id` and `saveAs: false`. A host that doesn't opt in sees no change: every file
//!   counts as saved once it is posted. `craft-web-host` has no message yet for a host to refuse a
//!   save, so a refusal shows as the timeout.
//! - `figcraft:dirty` whenever unsaved changes appear or go away, `figcraft:failed` when the app
//!   couldn't start.
//! - `figcraft:publish` (from the host): `{ name? }`. It opens File › Publish to server… for the
//!   open file, addressed to the server the page names (`<meta name="figcraft-server">`) and named
//!   `name` (else the file's own name); the user presses Publish there. `figcraft:published` (to
//!   the host) answers `{ file, name, edit, view }` once the server has the file, or `{ error }`
//!   ([`crate::host_publish`]); one sent while a file is still opening waits for it.
//!   `craft-web-host` doesn't carry these two, so they go over [`Channel`]: the same transport it
//!   connected, with its checks.
//!
//! In host mode the app starts with no document (the home screen) and the host sends the file to
//! edit; `?author=` names the user for comments and board notes.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use craft_web_host::Mode;
use craft_web_host::web::{FileData, Host, Message, ProviderMessage};
use figcraft_engine::cmd::file::FileSnapshot;
use figcraft_ui_egui::{Delivery, FigApp};

use wasm_bindgen::JsCast;
use wasm_bindgen::JsValue;
use wasm_bindgen::closure::Closure;

use crate::host_publish::{Reply, Waiting};
use crate::host_saves::HostSaves;

mod provider;

/// The app id in the host messages (`figcraft:ready`).
const APP: &str = "figcraft";

/// The longest user name taken from `?author=`.
const MAX_AUTHOR_CHARS: usize = 200;

/// What the host sent, in the order it came, for the shell's next frame ([`Bridge::frame`]).
enum FromHost {
    /// A file to open: `(name, bytes)`.
    Open(String, Vec<u8>),
    /// The save with this `id` is stored.
    Saved(String),
    Provider(ProviderMessage),
    /// Publish the open file to the page's server, under this name (empty: the file's own).
    Publish(String),
}

#[derive(Clone)]
pub struct Bridge {
    host: Rc<Host>,
    /// The host confirms saves (`?save=managed`): document saves wait for its `saved`.
    confirms_saves: bool,
    /// The document's file and the save waiting for the host ([`crate::host_saves`]).
    saves: Rc<RefCell<HostSaves<FileSnapshot>>>,
    /// Messages heard and not yet handled. The listener only queues them: a page host can answer
    /// while a post is still running, so nothing else is borrowed there.
    inbox: Rc<RefCell<VecDeque<FromHost>>>,
    /// Where `figcraft:publish` comes from and `figcraft:published` goes.
    channel: Rc<Channel>,
    /// The server the page names for itself (`<meta name="figcraft-server">`): the only one a
    /// `figcraft:publish` goes to.
    server: Option<String>,
    /// The `figcraft:publish` waiting for the user and the server.
    publishing: Rc<RefCell<Option<Waiting>>>,
    provider: Rc<RefCell<provider::Requests>>,
}

impl Bridge {
    /// The bridge for this page, or `None` when FigCraft isn't hosted: no `?host=parent` and no
    /// `data-host="page"` on the canvas, an unframed `?host=parent` page (it stays the normal app
    /// with downloads), or a parent on another origin. `confirms_saves`: the host opted in to
    /// confirmed saves; `server`: the server the page names for itself.
    pub fn connect(canvas: &web_sys::HtmlCanvasElement, confirms_saves: bool, server: Option<String>) -> Option<Self> {
        let host = Host::connect(APP, canvas)?;
        let channel = Channel::of(host.mode(), canvas)?;
        Some(Self {
            host: Rc::new(host),
            confirms_saves,
            saves: Rc::default(),
            inbox: Rc::default(),
            channel: Rc::new(channel),
            server,
            publishing: Rc::default(),
            provider: Rc::default(),
        })
    }

    /// Hear the host's messages. They are handled in the shell's next frame ([`Bridge::frame`]),
    /// in the order they came.
    pub fn listen(&self, ctx: egui::Context) {
        let (inbox, repaint) = (self.inbox.clone(), ctx.clone());
        self.host.listen(move |message| {
            let heard = match message {
                Message::Open { name, data } => open_bytes(name.as_deref(), &data),
                Message::Saved { id } => Some(FromHost::Saved(id)),
                _ => None,
            };
            if let Some(heard) = heard {
                inbox.borrow_mut().push_back(heard);
                repaint.request_repaint();
            }
        });
        let (inbox, repaint) = (self.inbox.clone(), ctx.clone());
        self.host.listen_provider(move |message| {
            let mut inbox = inbox.borrow_mut();
            let queued = inbox.iter().filter(|message| matches!(message, FromHost::Provider(_))).count();
            if queued >= provider::MAX_INBOX {
                // Let a disconnect retire the account even when other provider replies filled
                // the queue. Retain arrival order for the messages we still have.
                if !matches!(&message, ProviderMessage::Disconnect { .. }) {
                    return;
                }
                let last_request = inbox
                    .iter()
                    .rposition(|message| matches!(message, FromHost::Provider(message) if !matches!(message, ProviderMessage::Disconnect { .. })));
                let replace = last_request.or_else(|| inbox.iter().rposition(|message| matches!(message, FromHost::Provider(_))));
                if let Some(index) = replace {
                    inbox.remove(index);
                }
            }
            inbox.push_back(FromHost::Provider(message));
            repaint.request_repaint();
        });
        let inbox = self.inbox.clone();
        self.channel.listen(move |name| {
            inbox.borrow_mut().push_back(FromHost::Publish(crate::host_publish::clean_name(name.as_deref())));
            ctx.request_repaint();
        });
    }

    /// Every frame: handle what the host sent, in order (a file opens on the app's own open path,
    /// as a dropped one does; a `saved` marks its document saved), and end a save that waited too
    /// long. `now_ms`: the app's clock, which also wakes the app when the waiting save times out.
    pub fn frame(&self, fig: &mut FigApp, ctx: &egui::Context, now_ms: u64) {
        let mut heard = std::mem::take(&mut *self.inbox.borrow_mut());
        while let Some(message) = heard.pop_front() {
            match message {
                // A file the host sent before is still opening: the publish is for that file, so
                // it waits (with what came after it) until the file is in front.
                FromHost::Publish(name) if !fig.ui.pending_opens.is_empty() => {
                    heard.push_front(FromHost::Publish(name));
                    let mut inbox = self.inbox.borrow_mut();
                    for later in heard.into_iter().rev() {
                        inbox.push_front(later);
                    }
                    ctx.request_repaint();
                    break;
                }
                FromHost::Open(name, bytes) => {
                    let forgotten = self.saves.borrow_mut().opened(&name);
                    if let Some(save) = forgotten {
                        fig.document_not_stored(&save.name, &figcraft_ui_egui::save_forgotten_on_open());
                    }
                    queue_open(fig, name, bytes);
                }
                FromHost::Saved(id) => {
                    let confirmed = self.saves.borrow_mut().saved(&id);
                    match confirmed {
                        Some(save) => {
                            fig.document_stored(&save.name, save.file);
                        }
                        None => log::info!("host confirmed save {id:?}, which isn't the one waiting; ignored"),
                    }
                }
                FromHost::Provider(message) => self.provider.borrow_mut().receive(fig, message),
                FromHost::Publish(name) => self.start_publish(fig, &name),
            }
        }
        self.provider.borrow_mut().expire(&fig.file_providers, ctx, now_ms);

        // Answer the publish once the user and the server are done with it.
        let answer = {
            let mut publishing = self.publishing.borrow_mut();
            let answer = publishing.as_mut().and_then(|w| w.step(fig.ui.live.publish.is_some(), fig.session.live.iter()));
            if answer.is_some() {
                *publishing = None;
            }
            answer
        };
        if let Some(answer) = answer {
            self.post_published(&answer);
        }
        let expired = self.saves.borrow_mut().expire(now_ms);
        if let Some(save) = expired {
            let secs = self.saves.borrow().timeout_ms() / 1000;
            let _ = self.host.post_failed(&format!("save {} was not confirmed within {secs} seconds", save.id), Some(&save.id));
            fig.document_not_stored(&save.name, &figcraft_ui_egui::save_unconfirmed(usize::try_from(secs).unwrap_or(usize::MAX)));
        }
        let wait = self.saves.borrow().wait_ms(now_ms);
        if let Some(wait) = wait {
            ctx.request_repaint_after(std::time::Duration::from_millis(wait));
        }
    }

    /// A `figcraft:publish`: the Publish to server dialog for the open file, addressed to the page's
    /// server, or the reason it can't be asked for (nothing changes then).
    fn start_publish(&self, fig: &mut FigApp, name: &str) {
        let doc = fig.session.ds().ok().map(|d| d.uid);
        let newest = fig.session.live.iter().map(|l| l.id).max().unwrap_or_default();
        let waiting = self.publishing.borrow().is_some();
        match crate::host_publish::start(self.server.as_deref(), doc, waiting, newest) {
            Ok(w) => {
                *self.publishing.borrow_mut() = Some(w);
                figcraft_ui_egui::live::open_publish_to(fig, self.server.clone().unwrap_or_default(), name);
            }
            Err(e) => self.post_published(&Reply::Error(e.to_string())),
        }
    }

    /// `figcraft:published` to the host.
    fn post_published(&self, reply: &Reply) {
        let fields: Vec<(&str, JsValue)> = match reply {
            Reply::Published { file, name, edit, view } => {
                vec![("file", file.into()), ("name", name.into()), ("edit", edit.into()), ("view", view.into())]
            }
            Reply::Error(error) => vec![("error", error.into())],
        };
        if let Err(e) = self.channel.post("published", &fields) {
            log::error!("couldn't answer the host's publish: {e}");
        }
    }

    /// `?author=`: the host's name for the user signs comments and board notes.
    pub fn set_author(app: &mut FigApp, author: &str) {
        let author: String = author.trim().chars().take(MAX_AUTHOR_CHARS).collect();
        if !author.is_empty() {
            app.session.prefs.user_name = author;
        }
    }

    pub fn post_ready(&self) {
        let _ = self.host.post_ready_with_provider(env!("CARGO_PKG_VERSION"), false);
    }

    pub(crate) fn send_provider_requests(&self, host: &figcraft_ui_egui::file_providers::Host, ctx: &egui::Context, now_ms: u64) {
        self.provider.borrow_mut().send(&self.host, host, ctx, now_ms);
    }

    /// The app couldn't start (no WebGPU or WebGL2, for example): let the host say so.
    pub fn post_failed(&self, error: &str) {
        let _ = self.host.post_failed(error, None);
    }

    /// The document file the host opened or the last Save As made, if any.
    pub fn host_file(&self) -> Option<String> {
        self.saves.borrow().host_file().map(str::to_string)
    }

    /// Hand a file the app would otherwise download to the host, without an `id`; `false` when
    /// nothing was delivered. To a host that confirms saves only copies and exports come this way
    /// (the document's own file goes through [`post_document`](Self::post_document)), so they are
    /// `saveAs: false`; to one that doesn't, the `saveAs` rule is this module's documentation's.
    pub fn post_save(&self, path: &str, bytes: &[u8]) -> bool {
        let name = file_name(path);
        let save_as = !self.confirms_saves && self.saves.borrow().save_as(&name);
        let sent = self.host.post_save(&name, bytes, None, save_as).is_ok();
        // After a Save As hand-over the host has the new file: the next Save of it sends its name
        // with `saveAs: false`. A failed send changes nothing, so a retry is still a Save As.
        if sent && save_as {
            self.saves.borrow_mut().adopt(&name);
        }
        sent
    }

    /// Hand the host the document's own file (Save, Save As) as `file`. To a host that confirms
    /// saves it goes with an `id` and stays unsaved until the host answers ([`Delivery::Pending`]);
    /// otherwise as [`post_save`](Self::post_save).
    pub fn post_document(&self, path: &str, bytes: &[u8], file: FileSnapshot, now_ms: u64, ctx: &egui::Context) -> Delivery {
        if !self.confirms_saves {
            return if self.post_save(path, bytes) { Delivery::Saved } else { Delivery::Refused };
        }
        let name = file_name(path);
        // Recorded before the post: a page host can answer while it is still dispatching.
        let (started, timeout_ms) = {
            let mut saves = self.saves.borrow_mut();
            (saves.start(&name, file, now_ms), saves.timeout_ms())
        };
        match self.host.post_save(&name, bytes, Some(&started.id), started.save_as) {
            Ok(()) => {
                // Schedule the timeout wakeup immediately so an idle tab still times out if the
                // host never answers after this frame.
                ctx.request_repaint_after(std::time::Duration::from_millis(timeout_ms));
                Delivery::Pending
            }
            Err(e) => {
                log::error!("couldn't hand {name} to the host: {e}");
                self.saves.borrow_mut().failed(&started.id);
                Delivery::Refused
            }
        }
    }

    /// Report unsaved changes when they appear or go away, not every frame (the crate does not
    /// repeat a state it already reported).
    pub fn set_dirty(&self, dirty: bool) {
        self.host.post_dirty(dirty);
    }
}

/// The transport `craft-web-host` connected, for the messages it doesn't carry (`figcraft:publish`
/// and `figcraft:published`), with its checks: a parent is heard only from its own window on this
/// page's origin and answered only on that origin (`Host::connect` made sure it is this page's
/// origin); a page host's events are on the canvas.
enum Channel {
    Parent { window: web_sys::Window, parent: web_sys::Window, origin: String },
    Page(web_sys::EventTarget),
}

impl Channel {
    /// The channel for a host connected in `mode` on `canvas`.
    fn of(mode: Mode, canvas: &web_sys::HtmlCanvasElement) -> Option<Self> {
        Some(match mode {
            Mode::Parent => {
                let window = web_sys::window()?;
                let parent = window.parent().ok().flatten()?;
                let origin = window.location().origin().ok()?;
                Self::Parent { window, parent, origin }
            }
            Mode::Page => Self::Page(canvas.clone().into()),
        })
    }

    /// Hear `figcraft:publish`; `on_publish` gets its `name`, if it has one. The listener lives as
    /// long as the page.
    fn listen(&self, on_publish: impl Fn(Option<String>) + 'static) {
        let kind = craft_web_host::message_type(APP, "publish");
        let name = |data: &JsValue| field(data, "name").as_string();
        match self {
            Self::Parent { window, parent, origin } => {
                let (parent, origin) = (parent.clone(), origin.clone());
                let on_message = Closure::<dyn Fn(web_sys::MessageEvent)>::new(move |event: web_sys::MessageEvent| {
                    // `craft-web-host`'s own check for the parent's messages.
                    if event.origin() != origin || !event.source().is_some_and(|s| js_sys::Object::is(&s, &parent)) {
                        return;
                    }
                    let data = event.data();
                    if field(&data, "type").as_string().is_some_and(|t| t == kind) {
                        on_publish(name(&data));
                    }
                });
                if window.add_event_listener_with_callback("message", on_message.as_ref().unchecked_ref()).is_ok() {
                    on_message.forget();
                }
            }
            Self::Page(canvas) => {
                let on_event = Closure::<dyn Fn(web_sys::CustomEvent)>::new(move |event: web_sys::CustomEvent| on_publish(name(&event.detail())));
                if canvas.add_event_listener_with_callback(&kind, on_event.as_ref().unchecked_ref()).is_ok() {
                    on_event.forget();
                }
            }
        }
    }

    /// Post `<app>:<kind>` with `fields`: to the parent on its origin, or as an event on the canvas
    /// with the fields as its `detail`.
    fn post(&self, kind: &str, fields: &[(&str, JsValue)]) -> Result<(), String> {
        let error = |e: JsValue| e.as_string().unwrap_or_else(|| format!("{e:?}"));
        let kind = craft_web_host::message_type(APP, kind);
        let message = js_sys::Object::new();
        let head = match self {
            Self::Parent { .. } => Some(("type", JsValue::from_str(&kind))),
            Self::Page(_) => None,
        };
        for (key, value) in head.iter().chain(fields) {
            js_sys::Reflect::set(&message, &JsValue::from_str(key), value).map_err(error)?;
        }
        match self {
            Self::Parent { parent, origin, .. } => parent.post_message(&message, origin).map_err(error),
            Self::Page(canvas) => {
                let init = web_sys::CustomEventInit::new();
                init.set_detail(&message);
                let event = web_sys::CustomEvent::new_with_event_init_dict(&kind, &init).map_err(error)?;
                canvas.dispatch_event(&event).map(|_| ()).map_err(error)
            }
        }
    }
}

/// `data[key]`, or `undefined` when `data` isn't an object.
fn field(data: &JsValue, key: &str) -> JsValue {
    js_sys::Reflect::get(data, &JsValue::from_str(key)).unwrap_or(JsValue::UNDEFINED)
}

/// The app's own open queue gets a file the host sent: the same "Opening as a new file" card as a
/// dropped file, and `file.open` with the contents once read.
fn queue_open(fig: &mut FigApp, name: String, bytes: Vec<u8>) {
    let read: figcraft_ui_egui::ReadFuture = Box::pin(std::future::ready(Ok(bytes)));
    fig.ui.pending_opens.push(figcraft_ui_egui::pending_open::PendingOpen {
        label: name.clone(),
        params: serde_json::json!({ "name": name }),
        command: "file.open",
        target: None,
        read: Some(read),
    });
}

/// The file an open message carries, copied out for the next frame, or nothing when the payload
/// isn't one (a `File` the app doesn't read, or over the open limit). Once handled it is the
/// document's file: a Save of it under this name is `saveAs: false`.
fn open_bytes(name: Option<&str>, data: &FileData) -> Option<FromHost> {
    let name = crate::hostmode::open_name(name);
    let FileData::Bytes(array) = data else {
        log::warn!("host file {name} came as a File; FigCraft reads bytes only; not opened");
        return None;
    };
    if figcraft_ui_egui::browser_can_read(&name, data.size()).is_err() {
        log::warn!("host file {name} is too large to open in the browser; not opened");
        return None;
    }
    Some(FromHost::Open(name, array.to_vec()))
}

/// The last component of `path`, or the whole of it when there is none.
fn file_name(path: &str) -> String {
    std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| path.to_string())
}
