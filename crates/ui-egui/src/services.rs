use super::{Arc, FigApp, Future, PathBuf, Pin, Session, Value, Wake, i18n, json};
use figcraft_engine::cmd::file::FileSnapshot;

pub const MAX_CLIPBOARD_PNG_BYTES: usize = 256 * 1024 * 1024;

/// Platform services the app crate provides (file dialogs, clipboard, URLs).
pub trait Services {
    /// Where the in-app agent keeps `agents.json` (its providers and API keys): the app's
    /// settings folder on the desktop. `None` in the browser, which keeps no keys.
    fn agent_config_path(&self) -> Option<std::path::PathBuf> {
        None
    }
    /// Private desktop profile used for the optional paste-image connection and image cache.
    fn design_image_dir(&self) -> Option<PathBuf> {
        None
    }
    fn pick_open(&mut self, _title: &str, _exts: &[&str]) -> DialogFuture {
        Box::pin(std::future::ready(None))
    }
    /// [`Services::pick_open`] for one or more files at once (Place image); never an empty list.
    /// By default one file, through `pick_open`.
    fn pick_open_many(&mut self, title: &str, exts: &[&str]) -> ManyFuture {
        let one = self.pick_open(title, exts);
        Box::pin(async move { one.await.map(|p| vec![p]) })
    }
    /// Pick a file and read it, where the platform hands over a file's name and contents rather
    /// than a path to it (the browser). `None`: the platform picks paths ([`Services::pick_open`]).
    fn pick_open_contents(&mut self, _title: &str, _exts: &[&str]) -> Option<ContentsFuture> {
        None
    }
    /// [`Services::pick_open_contents`] for one or more files at once (Place image); never an
    /// empty list. By default one file, through `pick_open_contents`.
    fn pick_open_contents_many(&mut self, title: &str, exts: &[&str]) -> Option<ManyContentsFuture> {
        let one = self.pick_open_contents(title, exts)?;
        Some(Box::pin(async move { one.await.map(|file| vec![file]) }))
    }
    /// Encoded image `bytes` decoded at most `side` pixels on its longer side, away from the
    /// drawing of frames (the browser's own image decoder), for a picture still to be placed;
    /// `None` where there is no such decoder: the caller decodes it itself. The future gives `None`
    /// when the picture couldn't be decoded.
    fn picture_thumbnail(&mut self, _bytes: Vec<u8>, _side: u32) -> Option<ThumbnailFuture> {
        None
    }
    fn pick_save(&mut self, _title: &str, _name: &str, _exts: &[&str]) -> DialogFuture {
        Box::pin(std::future::ready(None))
    }
    /// The platform saves files by handing them over as downloads (the browser), not through
    /// save dialogs.
    fn downloads(&self) -> bool {
        false
    }
    /// Hand `bytes` over as a download named `name`; false when nothing was delivered.
    fn download(&mut self, _name: &str, _bytes: &[u8]) -> bool {
        false
    }
    /// Hand a document's own file over (Save and Save As where the platform saves by downloads),
    /// as [`download`](Self::download) does. `save_as` asks the host for a new file even if the name matches.
    /// `file` is the document as handed over, for a platform
    /// whose host says only later whether it stored the file ([`Delivery::Pending`]); it then
    /// calls [`FigApp::document_stored`](crate::FigApp::document_stored) with it, or
    /// [`FigApp::document_not_stored`](crate::FigApp::document_not_stored).
    fn deliver_document(&mut self, name: &str, bytes: &[u8], _file: FileSnapshot, _save_as: bool) -> Delivery {
        if self.download(name, bytes) { Delivery::Saved } else { Delivery::Refused }
    }
    /// The document file a host page opened as the tab `doc` (a document uid), where the app runs
    /// inside one (the browser's host mode): a Save of that document keeps this name instead of
    /// the document's own. Any other tab has none, so it never goes out under the host's file.
    fn host_file(&self, _doc: u64) -> Option<String> {
        None
    }
    /// Save the tab `doc` (a document uid) where the platform keeps it by itself, without asking for
    /// its file: a page's own document, which is saved as it changes. `None`: a Save goes the usual way.
    /// [`Delivery::Saved`] only when it holds the tab as `_s` has it now.
    fn save_kept(&mut self, _s: &Session, _doc: u64) -> Option<Delivery> {
        None
    }
    /// A folder to write several files into.
    fn pick_folder(&mut self, _title: &str) -> DialogFuture {
        Box::pin(std::future::ready(None))
    }
    fn clipboard_set_text(&mut self, _s: &str) {}
    /// A layer copy. A desktop may offer a named SVG file alongside the same inline markup.
    fn clipboard_set_svg(&mut self, svg: &str, _name: &str) {
        self.clipboard_set_text(svg);
    }
    /// Whether Copy/Cut should build the native design payload at all.
    fn clipboard_supports_design(&self) -> bool {
        false
    }
    /// Write the design HTML and its text/SVG fallback as one clipboard item.
    fn clipboard_set_design(&mut self, _html: &str, _text: &str, _svg: Option<(&str, &str)>) -> bool {
        false
    }
    /// Give native services access to the window context for platform clipboard output.
    fn set_egui_context(&mut self, _ctx: &egui::Context) {}
    fn clipboard_get_text(&mut self) -> Option<String> {
        None
    }
    /// The system clipboard's text, read without holding up the window: a command that brings no
    /// paste event (Paste to replace) reads it here. The browser can't read it any other way, and
    /// where a read waits on the app that copied, that app can be this one.
    fn clipboard_read_text(&mut self) -> TextFuture {
        Box::pin(std::future::ready(Ok(self.clipboard_get_text())))
    }
    /// A native SVG flavor. With a cut-off SVG, a longer matching plain-text flavor may also
    /// supply the missing part. Called only for an external paste with missing or damaged markup.
    fn clipboard_get_svg(&mut self, _prefix: Option<&str>) -> Option<String> {
        None
    }
    fn clipboard_get_html(&mut self) -> Option<String> {
        None
    }
    fn clipboard_set_png(&mut self, _w: u32, _h: u32, _rgba: &[u8]) {}
    /// An image on the system clipboard as (width, height, straight RGBA).
    fn clipboard_get_image(&mut self) -> Option<(u32, u32, Vec<u8>)> {
        None
    }
    /// One supported raster image copied as a file, separate from its clipboard icon or filename.
    fn clipboard_image_file(&mut self) -> Option<PathBuf> {
        None
    }
    fn clipboard_get_png(&mut self) -> Option<Vec<u8>> {
        None
    }
    fn open_url(&mut self, _url: &str) {}
    /// Open `url` in place of the app where the platform has a place for it (a browser's own tab:
    /// the prototype is left); elsewhere as [`open_url`](Self::open_url) does.
    fn open_url_here(&mut self, url: &str) {
        self.open_url(url);
    }
    /// Show the file at `path` in the platform's file manager (Finder, Explorer), selected where the
    /// platform can.
    fn reveal_path(&mut self, _path: &std::path::Path) {}
    /// Open the image file at `path` in PhotoCraft; false when PhotoCraft can't be started (not
    /// installed, or a platform that starts no other apps).
    fn open_in_photocraft(&mut self, _path: &std::path::Path) -> bool {
        false
    }
    /// The system asks for reduced motion (its accessibility setting).
    fn reduce_motion(&self) -> bool {
        false
    }
    /// The canvas may hide the system pointer under a cursor it draws. Not where the pointer
    /// wouldn't come back (Wayland without a cursor theme, #1578): it stays beside the drawing.
    fn can_hide_pointer(&self) -> bool {
        true
    }
    /// The system asks for the dark interface (the freedesktop colour scheme): for platforms whose
    /// windowing stack doesn't report a theme (winit gives none on Linux and the BSDs).
    fn system_dark(&self) -> Option<bool> {
        None
    }
    /// After a panic in a frame: keep recovery copies of unsaved files.
    fn emergency_save(&mut self, _session: &Session) {}
    /// Quitting can keep recovery copies of unsaved files for the next start (the desktop app,
    /// while its recovery folder is there): only then may a quit skip the unsaved-changes question
    /// (Preferences ▸ Keep unsaved files when quitting).
    fn keeps_unsaved(&self) -> bool {
        false
    }
    /// Write the recovery copies of `session`'s unsaved files now, and say whether every one's
    /// latest changes are on disk. A quit skips the unsaved-changes question only then; when a
    /// copy can't be written it asks as usual.
    fn copy_unsaved(&mut self, _session: &Session) -> bool {
        false
    }
    /// Keep the preferences now (the installed plugins or their settings changed), as the app
    /// does when it quits.
    fn save_prefs(&mut self, _prefs: &figcraft_engine::Prefs) {}
    /// Keep the project library now (folders, favourites); `Err`: why it wasn't kept. Unless
    /// `overwrite`, a library another app window saved since this one last read or kept it is
    /// left as it is ([`ProjectsNotSaved::Changed`](crate::ProjectsNotSaved::Changed)).
    fn save_projects(&mut self, _projects: &figcraft_engine::projects::Projects, _overwrite: bool) -> Result<(), crate::ProjectsNotSaved> {
        Ok(())
    }
    /// The project library as it is kept now (another app window's changes), which later saves
    /// build on.
    fn reload_projects(&mut self) -> Result<figcraft_engine::projects::Projects, String> {
        Err("no library is kept here".into())
    }
    /// Why the last [`save_prefs`](Self::save_prefs) didn't keep the preferences, once: the app
    /// tells the person ([`FigApp::save_prefs`](crate::FigApp::save_prefs)).
    fn prefs_not_saved(&mut self) -> Option<String> {
        None
    }
    /// A restore of the last session begins (`on`) or has settled: the app keeps a mark meanwhile,
    /// so a crash on the way starts the next run without restoring.
    fn restoring(&mut self, _on: bool) {}
    /// The OS or browser language as a tag ("es-ES"), for the "system" language preference.
    fn system_language(&self) -> Option<String> {
        None
    }
    /// The controller buttons held now on any controller: bit i is standard gamepad layout index i
    /// (0 the bottom face button … 16 home; `figcraft_doc::proto::GAMEPAD_BUTTONS`). The prototype
    /// player asks every frame while its prototype has gamepad triggers.
    fn gamepad_held(&mut self) -> u32 {
        0
    }
    /// The fonts installed on this computer can be asked for and haven't been (the browser's Local
    /// Font Access; the desktop app sees them anyway).
    fn can_ask_for_local_fonts(&self) -> bool {
        false
    }
    /// Ask for them (the browser asks the person): they join the font list by name, each read when
    /// text uses it.
    fn ask_for_local_fonts(&mut self) {}
    /// The platform can play sound (the board timer's music). False: the timer stays silent and
    /// its music settings say so.
    fn sound(&self) -> bool {
        false
    }
    /// Play `pcm` (one channel of samples from -1 to 1, `rate` a second) over and over from its
    /// start at `volume` (0–1), in place of any loop playing. False when nothing plays (no sound
    /// output on this computer, or it couldn't be opened).
    fn loop_play(&mut self, _pcm: Arc<[f32]>, _rate: u32, _volume: f32) -> bool {
        false
    }
    /// The loop playing goes on at `volume` (0–1).
    fn loop_volume(&mut self, _volume: f32) {}
    /// The loop [`Self::loop_play`] started isn't heard after all: its output failed once it was
    /// started, or while it was still opening. The platform repaints when that happens.
    fn loop_failed(&mut self) -> bool {
        false
    }
    /// Silence the loop playing, if any.
    fn loop_stop(&mut self) {}
}

/// How handing a document's own file over went ([`Services::deliver_document`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    /// The file arrived: the document is saved.
    Saved,
    /// The file is on its way to a host that answers once it stored it or couldn't: the document
    /// keeps its unsaved changes until then.
    Pending,
    /// Nothing was delivered.
    Refused,
}

pub type DialogFuture = Pin<Box<dyn Future<Output = Option<PathBuf>>>>;

/// The files [`Services::pick_open_many`] picked; `None` when the picker was cancelled.
pub type ManyFuture = Pin<Box<dyn Future<Output = Option<Vec<PathBuf>>>>>;

/// The clipboard's text once it's read ([`Services::clipboard_read_text`]): `Ok(None)` when it
/// holds none, `Err` when it couldn't be read (the browser was refused, the read timed out).
pub type TextFuture = Pin<Box<dyn Future<Output = Result<Option<String>, ()>>>>;

/// A picked file's name and contents ([`Services::pick_open_contents`]); `None` when the picker
/// was cancelled, `Err` with what to tell the user when the file couldn't be read.
pub type ContentsFuture = Pin<Box<dyn Future<Output = Option<Result<(String, Vec<u8>), String>>>>>;

/// The files [`Services::pick_open_contents_many`] picked, each read as
/// [`ContentsFuture`]'s file is; `None` when the picker was cancelled.
pub type ManyContentsFuture = Pin<Box<dyn Future<Output = Option<Vec<Result<(String, Vec<u8>), String>>>>>>;

/// A picture [`Services::picture_thumbnail`] decoded: its size and unpremultiplied RGBA pixels.
pub type ThumbnailFuture = Pin<Box<dyn Future<Output = Option<([usize; 2], Vec<u8>)>>>>;

/// A dropped file's contents, read once they arrive (`Err`: what to tell the user when they
/// couldn't be read).
pub type ReadFuture = Pin<Box<dyn Future<Output = Result<Vec<u8>, String>>>>;

pub(crate) type PickFuture = Pin<Box<dyn Future<Output = Option<Picked>>>>;

pub(crate) type DialogDone = Box<dyn FnOnce(&mut FigApp, Picked)>;

/// What a dialog picked: a path, or a file's name and contents where there are no paths, or why
/// the picked file couldn't be read.
pub(crate) enum Picked {
    Path(PathBuf),
    /// Several files ([`Services::pick_open_many`]), never none.
    Paths(Vec<PathBuf>),
    Contents(String, Vec<u8>),
    Unreadable(String),
    /// Several files' names and contents ([`Services::pick_open_contents_many`]), or why each
    /// couldn't be read.
    Several(Vec<Result<(String, Vec<u8>), String>>),
}

impl Picked {
    /// The file as `file.open` and `file.import` take it (`Err`: what to tell the user instead);
    /// of several, the first.
    pub(crate) fn file_params(self) -> Result<Value, String> {
        let (files, unread) = self.files();
        files.into_iter().next().ok_or_else(|| unread.join("\n"))
    }

    /// Every file picked, each as [`Picked::file_params`] gives it, and what to tell the user about
    /// those that couldn't be read.
    pub(crate) fn files(self) -> (Vec<Value>, Vec<String>) {
        use base64::Engine as _;
        let path = |p: &PathBuf| json!({"path": p.to_string_lossy()});
        let contents = |name: String, bytes: Vec<u8>| json!({"data": base64::engine::general_purpose::STANDARD.encode(&bytes), "name": name});
        match self {
            Picked::Path(p) => (vec![path(&p)], Vec::new()),
            Picked::Paths(paths) => (paths.iter().map(path).collect(), Vec::new()),
            Picked::Contents(name, bytes) => (vec![contents(name, bytes)], Vec::new()),
            Picked::Unreadable(why) => (Vec::new(), vec![why]),
            Picked::Several(read) => {
                let (mut files, mut unread) = (Vec::new(), Vec::new());
                for file in read {
                    match file {
                        Ok((name, bytes)) => files.push(contents(name, bytes)),
                        Err(why) => unread.push(why),
                    }
                }
                (files, unread)
            }
        }
    }
}

/// What the user is told about a file whose contents couldn't be read.
pub fn unreadable(name: &str) -> String {
    i18n::trf("Couldn't read {name}.", &[("name", &name)])
}

/// Whether the file at `path`, dropped from another app, can't be read because FigCraft runs in
/// its Flatpak (`sandboxed`) and the file isn't in a folder the Flatpak can see. Another app hands
/// over the file's path on the host; in the sandbox only the host folders granted in
/// `packaging/linux/flatpak` are there.
///
/// A guess from what the sandbox shows: the file is missing, and so is its folder, or its folder is
/// one the sandbox has without the host's files in it (the home folder, `/tmp`, `/var/tmp`). A file
/// missing from a folder the sandbox shows with the host's files (deleted or renamed after the drag
/// began) keeps the usual message. It guesses wrong for a file whose folder was deleted too (blamed
/// on the sandbox), and for one directly in another folder the sandbox only makes on the way to a
/// granted one, such as `~/.local/share` or `/run/user/<uid>` (not blamed). Any other error (no
/// permission, not a folder) isn't blamed on the sandbox.
pub(crate) fn hidden_by_sandbox(path: &std::path::Path, sandboxed: bool) -> bool {
    if !sandboxed {
        return false;
    }
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    let stub_folders: Vec<&std::path::Path> = home.as_deref().into_iter().chain(["/tmp", "/var/tmp"].map(std::path::Path::new)).collect();
    hidden_in_sandbox(path, &stub_folders)
}

/// [`hidden_by_sandbox`] inside the sandbox. `stub_folders` are the folders it has without the
/// host's files in them; each is compared as the folder it resolves to, so a home folder reached
/// through a link (`/home` to `/var/home`) still counts.
pub(crate) fn hidden_in_sandbox(path: &std::path::Path, stub_folders: &[&std::path::Path]) -> bool {
    let missing = |p: &std::path::Path| matches!(p.try_exists(), Ok(false));
    let is_stub = |folder: &std::path::Path| {
        folder.canonicalize().is_ok_and(|folder| stub_folders.iter().any(|stub| stub.canonicalize().is_ok_and(|stub| stub == folder)))
    };
    path.is_absolute() && missing(path) && path.parent().is_some_and(|folder| missing(folder) || is_stub(folder))
}

/// What the user is told about file `name` that [`hidden_by_sandbox`]: why, and the folders the
/// Flatpak can see (the ones its manifests grant).
pub(crate) fn sandbox_unreadable(name: &str) -> String {
    i18n::trf(
        "Couldn't read {name}: FigCraft can't see the folder it's in. Save or move it to Pictures, Documents or Downloads and try again.",
        &[("name", &name)],
    )
}

/// Whether FigCraft runs inside its Flatpak.
pub(crate) fn in_flatpak() -> bool {
    cfg!(target_os = "linux") && std::path::Path::new("/.flatpak-info").exists()
}

/// Why a document handed to a page hosting the browser build counts as not saved when the page
/// never answered: it waited `ms` milliseconds (shown in seconds to a tenth: "1.5 seconds").
pub fn save_unconfirmed(ms: u64) -> String {
    i18n::trn_decimal("the page hosting FigCraft didn't confirm it within {n} seconds", ms as f64 / 1000.0, 1, &[])
}

/// Why a document handed to a page hosting the browser build counts as not saved when the page
/// sent another file to open before answering.
pub fn save_forgotten_on_open() -> String {
    i18n::tr("the page hosting FigCraft opened another file before confirming it").to_string()
}

/// What the page says once the browser build stopped on an internal error (in the browser a panic
/// ends the page): `unsaved` files had unsaved changes and `kept` of them fitted in its storage
/// (`None`: the page keeps no copies, as in host mode).
pub fn browser_stopped(unsaved: usize, kept: Option<usize>) -> String {
    let next = match kept {
        _ if unsaved == 0 => i18n::tr("Reload the page to start again."),
        None => i18n::tr("Unsaved changes were not kept. Reload the page to start again."),
        Some(kept) if kept >= unsaved => i18n::tr("Reload the page to get your unsaved files back."),
        Some(0) => i18n::tr("Your unsaved files were too large for the browser to keep."),
        Some(_) => i18n::tr("Reload the page to get back the unsaved files the browser had room for."),
    };
    format!("{} {next}", i18n::tr("FigCraft stopped because of an internal error."))
}

/// The largest file read in the browser: wasm has at most 4 GiB of memory, and a file's contents
/// are held about three times on their way to `file.open` (the bytes, base64, decoded again).
/// As large as one member of a `.figcraft` file may be.
const MAX_BROWSER_FILE: f64 = (512u64 << 20) as f64;

/// Checks a file of `size` bytes before the browser reads it (`Err`: what to tell the user).
pub fn browser_can_read(name: &str, size: f64) -> Result<(), String> {
    if size.is_nan() || size > MAX_BROWSER_FILE {
        return Err(i18n::trf("{name} is too large to open in the browser (over 512 MB).", &[("name", &name)]));
    }
    // A CSV becomes a board table: refused here at the engine's own limit, before it is read and encoded.
    let csv = std::path::Path::new(name).extension().is_some_and(|e| e.eq_ignore_ascii_case("csv"));
    if csv && size > figcraft_engine::board_table::MAX_CSV_BYTES as f64 {
        let mb = figcraft_engine::board_table::MAX_CSV_BYTES >> 20;
        return Err(i18n::trf("{name} is too large to import as a table (over {mb} MB).", &[("name", &name), ("mb", &mb)]));
    }
    Ok(())
}

/// Wakes the main window, which hands the result on to the window it belongs to.
pub(crate) struct RepaintWaker(pub(crate) egui::Context);

impl Wake for RepaintWaker {
    fn wake(self: Arc<Self>) {
        self.0.request_repaint_of(egui::ViewportId::ROOT);
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.0.request_repaint_of(egui::ViewportId::ROOT);
    }
}

/// No-op services (tests, headless screenshots).
pub struct NoServices;

impl Services for NoServices {}

/// Put `text` on the system clipboard through egui's platform output. Native integrations handle
/// it directly; the browser shell writes it while handling the copy event.
pub fn egui_copy_text(ctx: &egui::Context, text: &str) {
    ctx.copy_text(text.to_string());
}

/// Put a straight-RGBA image on the system clipboard through egui's output (see
/// [`egui_copy_text`]); a buffer that doesn't match its size is dropped.
pub fn egui_copy_png(ctx: &egui::Context, w: u32, h: u32, rgba: &[u8]) {
    let (w, h) = (w as usize, h as usize);
    if w.checked_mul(h).and_then(|n| n.checked_mul(4)) != Some(rgba.len()) {
        return;
    }
    ctx.copy_image(egui::ColorImage::from_rgba_unmultiplied([w, h], rgba));
}
