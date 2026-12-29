//! Built-in libraries: published libraries that ship inside the app, so every file lists them (in
//! `library.list` and the Assets panel) without enabling anything. Their path is a `builtin:` name
//! in place of a library file's path or a server link, and they are enabled in a file the first
//! time something of theirs is copied in, so updates and removal work as for any library. They are read
//! from the app, never from a file: nobody edits them in place.

use std::sync::{Arc, OnceLock};

use figcraft_doc::{Document, LibraryLink, PublishedLibrary};

/// What starts a built-in library's path.
const SCHEME: &str = "builtin:";

/// A library shipped in the app: its path, its fixed id (the file's own changes when it is made
/// again) and the `.figcraft` file holding it.
struct Shipped {
    path: &'static str,
    id: &'static str,
    file: &'static [u8],
}

/// The UI kit: made in FigCraft from `assets/libraries/ui-kit.json` (see its README).
const SHIPPED: [Shipped; 1] =
    [Shipped { path: "builtin:ui-kit", id: "figcraft-ui-kit", file: include_bytes!("../../../../assets/libraries/ui-kit.figcraft") }];

/// A built-in library's link (as enabled in a file) and what reading it gave.
type Loaded = (LibraryLink, Result<Arc<PublishedLibrary>, String>);

fn loaded() -> &'static [Loaded] {
    static LOADED: OnceLock<Vec<Loaded>> = OnceLock::new();
    LOADED.get_or_init(|| {
        SHIPPED
            .iter()
            .map(|b| {
                let lib = crate::library_server::read_archive(b.file).map(|mut lib| {
                    lib.manifest.id = b.id.to_string();
                    Arc::new(lib)
                });
                let (name, version) = lib.as_ref().map_or((b.path.to_string(), 0), |l| (l.manifest.name.clone(), l.manifest.version));
                (LibraryLink { id: b.id.to_string(), name, path: b.path.to_string(), version, relative: String::new() }, lib)
            })
            .collect()
    })
}

/// Whether a library's path names a built-in library (else it is a file or a server link).
pub fn is_builtin_link(path: &str) -> bool {
    path.starts_with(SCHEME)
}

/// The links of the built-in libraries, as a file enables them.
pub fn links() -> impl Iterator<Item = &'static LibraryLink> + Clone {
    loaded().iter().map(|(l, _)| l)
}

/// The built-in library at `path`; `None` when `path` names none.
pub fn get(path: &str) -> Option<Result<&'static Arc<PublishedLibrary>, &'static str>> {
    loaded().iter().find(|(l, _)| l.path == path).map(|(_, lib)| lib.as_ref().map_err(String::as_str))
}

/// Enable built-in library `id` in `doc` (something of it was just copied in); any other id is
/// left alone, as is a library `doc` already enabled.
pub(crate) fn enable(doc: &mut Document, id: &str) {
    if doc.libraries.link(id).is_none()
        && let Some(l) = links().find(|l| l.id == id)
    {
        doc.libraries_mut().enabled.push(l.clone());
    }
}

/// [`get`] for a `builtin:` path, as loading a library answers.
pub(crate) fn load(path: &str) -> crate::Result<Arc<PublishedLibrary>> {
    match get(path) {
        Some(Ok(lib)) => Ok(lib.clone()),
        Some(Err(e)) => Err(crate::EngineError::Other(format!("the built-in library can't be read ({e})"))),
        None => Err(crate::EngineError::Other(format!("{path}: this version of FigCraft has no such built-in library"))),
    }
}
