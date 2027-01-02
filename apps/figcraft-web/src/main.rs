//! FigCraft in the browser.
//!
//! Runs the same [`figcraft_ui_egui::FigApp`] as the desktop app through eframe's web runner
//! (wgpu: WebGPU where available, WebGL2 otherwise). Build with `trunk build --release` from this
//! directory to test locally; the site lands in `dist/web`. A site to deploy is built with
//! `packaging/web/package.sh`, which compresses the wasm for hosts with a 25 MiB file cap
//! (see `packaging/web/README.md`).
//!
//! Differences from the desktop app:
//! - no TCP control server (browsers can't listen on sockets);
//! - no native file dialogs yet: the session starts with one new document;
//! - links open in a new browser tab;
//! - of the preferences, the page keeps your name, keyboard shortcuts, board timer music,
//!   recent stickers, spotlight following, new mask visibility and SVG import grouping across reloads (`kept.rs`);
//! - an internal error (a panic) can't be caught, so it stops the page: the files with unsaved
//!   changes are kept in the page's storage and open again on the next reload (`recovery.rs`);
//! - fonts: the built-in ones, and on request (the font menu's "Use fonts installed on this
//!   computer…", Chromium's Local Font Access) the computer's, each read when text uses it
//!   (`local_fonts.rs`);
//! - live sessions: it joins sessions a desktop app hosts (File ▸ Join live session…) and files on
//!   a `figcraft-server`, and publishes files to a server (Share ▸ Online, Share ▸ Publish to
//!   server…), but can't host a session. A page served over `https://` reaches only `wss://`
//!   servers and the same computer (browsers block `ws://` from secure pages); serve it over
//!   `http://` on a trusted network to reach plain `ws://` hosts on other machines.
//! - host mode: `?host=parent` (a same-origin page embedding FigCraft in an `<iframe>`) or
//!   `data-host="page"` on the canvas (the page's own document) hands the page the app's files
//!   instead of downloading them and reports unsaved changes (`host`); with `?save=managed` (or
//!   `data-save="managed"`) a document save waits for the page's confirmation (`host_saves`); the
//!   page can ask for the open file to be published to its own server (`host_publish`);
//! - a page's own document: `data-document-key` on the canvas names a document kept in the browser
//!   (IndexedDB), which opens in place of the home screen, named by `data-document-name`, and is
//!   saved as it changes (`page_document`). The key is the page's: one per user and document keeps
//!   them apart. Such a page takes no host: the host attributes and flags are ignored.
//!
//! URL query flags: `?webgl` forces the WebGL2 backend instead of WebGPU; `?control` installs
//! `window.figcraft`, the page's control channel (`api.rs`), which is off without it; `?host=parent`
//! (inside an `<iframe>`) talks to a same-origin parent page instead: it sends the document to open
//! and stores what FigCraft saves. `&author=` names the user for comments and board notes in either
//! host mode, and `&save=managed` makes document saves wait for the host's `saved`.
//!
//! Workspace mode: a page that names its server and says `<meta name="figcraft-workspace"
//! content="on">` starts on Home ▸ Online and publishes every file it makes or opens to that server
//! once (`workspace`), so with the server's `team_publish` the team's files are all on the list.
//!
//! URL fragment: `#join=<invite link or join code>` joins that live session once the page has
//! loaded, so a bookmark opens a shared file. `join` takes the rest of the fragment: put it last.
//! `#join=<link>&node=<layer id>` opens the file on that layer (its page, selected and zoomed to).
//! The link carries the session's secret; a fragment is never sent to the web host, but the address
//! bar and the browser history keep it, so the URL is as private as the link itself.
//! `#present=<file>&start=<frame>` (`file` a path or URL on the page's own site, escaped) only
//! presents that file: it is fetched, opened and played full-window from that frame, with no editor
//! (`figcraft_ui_egui::view_only`); a static folder of the web build and `.figcraft` files shares
//! prototypes as links. Not in host mode, where the host sends the files.

#[cfg(target_arch = "wasm32")]
mod api;
#[cfg(any(target_arch = "wasm32", test))]
mod document_record;
#[cfg(target_arch = "wasm32")]
mod document_store;
#[cfg(test)]
mod embed_entry_tests;
#[cfg(any(target_arch = "wasm32", test))]
mod embed_messages;
#[cfg(target_arch = "wasm32")]
mod host;
#[cfg(any(target_arch = "wasm32", test))]
mod host_publish;
#[cfg(test)]
mod host_publish_tests;
#[cfg(any(target_arch = "wasm32", test))]
mod host_saves;
#[cfg(any(target_arch = "wasm32", test))]
mod hostmode;
#[cfg(any(target_arch = "wasm32", test))]
mod kept;
#[cfg(target_arch = "wasm32")]
mod local_fonts;
#[cfg(any(target_arch = "wasm32", test))]
mod page_document;
#[cfg(target_arch = "wasm32")]
mod pasted;
#[cfg(any(target_arch = "wasm32", test))]
mod pen;
#[cfg(test)]
mod pen_tests;
#[cfg(test)]
mod present_entry_tests;
#[cfg(any(target_arch = "wasm32", test))]
mod query;
#[cfg(test)]
mod query_tests;
#[cfg(any(target_arch = "wasm32", test))]
mod recovery;
#[cfg(test)]
mod recovery_tests;
#[cfg(any(target_arch = "wasm32", test))]
mod saved_files;
#[cfg(all(test, target_arch = "wasm32"))]
mod sheet_browser_tests;
#[cfg(target_arch = "wasm32")]
mod sound;
#[cfg(target_arch = "wasm32")]
mod web;
#[cfg(any(target_arch = "wasm32", test))]
mod workspace;

#[cfg(target_arch = "wasm32")]
fn main() {
    web::start();
}

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    eprintln!("figcraft-web only runs in the browser: build it with `trunk build --release` in apps/figcraft-web");
}
