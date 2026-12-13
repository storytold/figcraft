//! The project library: folders the home screen organises files into, and favourites.
//!
//! An organisation laid over files that stay where they are: putting a file in a folder, taking
//! it out, renaming a folder or deleting one never moves, renames or deletes a file on disk.
//! Folders sit side by side, one level deep, and have stable ids (their names can change); files
//! are known by their path. A file whose path no longer leads anywhere keeps its place, so it can be
//! found again ([`Projects::relink`]) or removed by hand. The desktop app keeps the library next
//! to the preferences in a file of its own, so a build that rewrites the preferences without
//! knowing about it leaves it alone.

use std::collections::{BTreeSet, HashSet};

use figcraft_doc::FileKind;
use serde::{Deserialize, Serialize};

/// The newest library format this build reads and writes: 2 keeps folder colours.
pub const VERSION: u32 = 2;
/// The format a library without folder colours is written in, so a build from before colours
/// still reads it. One with colours is written as [`VERSION`]: such a build refuses it rather than
/// saving over it without them.
pub const PLAIN_VERSION: u32 = 1;
/// Caps that keep a damaged or hostile library file from costing the app its memory.
pub const MAX_FOLDERS: usize = 5_000;
pub const MAX_FILES: usize = 50_000;
/// The largest library file read: room for [`MAX_FILES`] long paths, checked before parsing.
pub const MAX_BYTES: usize = 32 * 1024 * 1024;
/// A folder name's length, in characters.
pub const MAX_NAME: usize = 120;
/// The name a folder gets when it has none.
pub const UNTITLED: &str = "Untitled folder";
/// The colours a folder can be marked with, by the id it is kept under (the app draws each in its
/// theme's tone).
pub const FOLDER_COLORS: &[&str] = &["red", "yellow", "green", "teal", "purple"];

/// Why a library file's text wasn't taken.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadError {
    /// Not a library: damaged, or something else.
    Invalid(String),
    /// A library in a newer format than this build writes (its version).
    Newer(u64),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::Invalid(why) => f.write_str(why),
            LoadError::Newer(v) => write!(f, "a newer version of the app wrote it (format {v}; this one reads {VERSION})"),
        }
    }
}

/// Only a library file's version, read before the rest.
#[derive(Deserialize)]
struct Head {
    #[serde(default)]
    version: u64,
}

/// Folders and files the user organised, and their favourites.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Projects {
    pub version: u32,
    /// The number the next folder's id takes (`f1`, `f2`…); ids are never reused.
    pub next_id: u64,
    pub folders: Vec<Folder>,
    pub files: Vec<ProjectFile>,
    /// Shortcuts in the order they were added (the sidebar's Favorites).
    pub favorites: Vec<Favorite>,
    /// Changed since it was last kept: the app saves it and clears this.
    #[serde(skip)]
    pub unsaved: bool,
    /// An app keeps it between runs (the desktop app with a settings folder). Without one the
    /// `projects.*` commands refuse, rather than change a library nothing keeps.
    #[serde(skip)]
    pub kept: bool,
}

impl Default for Projects {
    fn default() -> Self {
        Projects { version: VERSION, next_id: 1, folders: Vec::new(), files: Vec::new(), favorites: Vec::new(), unsaved: false, kept: false }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Folder {
    pub id: String,
    pub name: String,
    /// Seconds since 1970.
    pub created: u64,
    /// One of [`FOLDER_COLORS`] (`None`: no colour).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectFile {
    pub path: String,
    /// The folder it is in (`None`: in no folder).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// When it joined the library (seconds since 1970).
    pub added: u64,
    /// A design file or a board, once known (from opening it or reading its picture).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<FileKind>,
}

/// A shortcut in Favorites: a folder by its id, or a file by its path.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", content = "id", rename_all = "lowercase")]
pub enum Favorite {
    Folder(String),
    File(String),
}

/// A folder name as kept: control characters become spaces, the ends are trimmed and it is cut to
/// [`MAX_NAME`] characters. Empty when nothing is left.
pub fn clean_name(name: &str) -> String {
    let spaced: String = name.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    spaced.trim().chars().take(MAX_NAME).collect::<String>().trim_end().to_string()
}

/// Names compare without regard to case or surrounding space.
fn same_name(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

impl Projects {
    pub fn folder(&self, id: &str) -> Option<&Folder> {
        self.folders.iter().find(|f| f.id == id)
    }

    fn folder_mut(&mut self, id: &str) -> Option<&mut Folder> {
        self.folders.iter_mut().find(|f| f.id == id)
    }

    /// Every folder, by name.
    pub fn sorted_folders(&self) -> Vec<&Folder> {
        let mut out: Vec<&Folder> = self.folders.iter().collect();
        out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.id.cmp(&b.id)));
        out
    }

    /// The name of folder `id` ("" for an unknown id), for a file's detail line and search.
    pub fn folder_name(&self, id: &str) -> &str {
        self.folder(id).map_or("", |f| f.name.as_str())
    }

    pub fn file(&self, path: &str) -> Option<&ProjectFile> {
        self.files.iter().find(|f| f.path == path)
    }

    /// The files directly in `folder` (`None`: in no folder).
    pub fn files_in<'a>(&'a self, folder: Option<&'a str>) -> impl Iterator<Item = &'a ProjectFile> + 'a {
        self.files.iter().filter(move |f| f.folder.as_deref() == folder)
    }

    /// How many files are in `id`.
    pub fn count_in(&self, id: &str) -> usize {
        self.files_in(Some(id)).count()
    }

    pub fn is_favorite(&self, fav: &Favorite) -> bool {
        self.favorites.contains(fav)
    }

    /// Whether a folder other than `except` is called `name` (ignoring case).
    pub fn name_taken(&self, name: &str, except: Option<&str>) -> bool {
        self.folders.iter().any(|f| Some(f.id.as_str()) != except && same_name(&f.name, name))
    }

    /// `name`, or `name 2`, `name 3`… when another folder has it.
    fn unique_name(&self, name: &str) -> String {
        if !self.name_taken(name, None) {
            return name.to_string();
        }
        (2..)
            .map(|n| {
                let suffix = format!(" {n}");
                let room = MAX_NAME.saturating_sub(suffix.chars().count());
                format!("{}{suffix}", name.chars().take(room).collect::<String>().trim_end())
            })
            .find(|candidate| !self.name_taken(candidate, None))
            .unwrap_or_else(|| name.to_string())
    }

    /// A new folder called `name` (another folder with that name: `name 2`…). Its id.
    pub fn create_folder(&mut self, name: &str, now: u64) -> Result<String, String> {
        if self.folders.len() >= MAX_FOLDERS {
            return Err(format!("the library holds at most {MAX_FOLDERS} folders"));
        }
        let clean = clean_name(name);
        let name = self.unique_name(if clean.is_empty() { UNTITLED } else { &clean });
        let id = self.new_id().ok_or("no folder ids are left")?;
        self.folders.push(Folder { id: id.clone(), name, created: now, color: None });
        self.unsaved = true;
        Ok(id)
    }

    /// The next free id; `None` once the numbers run out (they never wrap to reuse one).
    fn new_id(&mut self) -> Option<String> {
        while let Some(next) = self.next_id.checked_add(1) {
            let id = format!("f{}", self.next_id);
            self.next_id = next;
            if self.folder(&id).is_none() {
                return Some(id);
            }
        }
        None
    }

    /// Call `id` `name`. Refused when the name is empty or another folder has it.
    pub fn rename_folder(&mut self, id: &str, name: &str) -> Result<(), String> {
        let name = clean_name(name);
        if name.is_empty() {
            return Err("a folder needs a name".into());
        }
        if self.folder(id).is_none() {
            return Err(format!("no folder {id}"));
        }
        if self.name_taken(&name, Some(id)) {
            return Err(format!("another folder is called {name}"));
        }
        if let Some(f) = self.folder_mut(id)
            && f.name != name
        {
            f.name = name;
            self.unsaved = true;
        }
        Ok(())
    }

    /// Mark `id` with `color` (one of [`FOLDER_COLORS`]; `None` takes its colour away).
    pub fn set_folder_color(&mut self, id: &str, color: Option<&str>) -> Result<(), String> {
        if let Some(c) = color
            && !FOLDER_COLORS.contains(&c)
        {
            return Err(format!("no colour {c}: use one of {}", FOLDER_COLORS.join(", ")));
        }
        let f = self.folder_mut(id).ok_or_else(|| format!("no folder {id}"))?;
        if f.color.as_deref() != color {
            f.color = color.map(str::to_string);
            self.unsaved = true;
        }
        Ok(())
    }

    /// Delete folder `id`. Its files are kept, in no folder; its favourite goes. How many files
    /// were in it.
    pub fn delete_folder(&mut self, id: &str) -> Result<usize, String> {
        if self.folder(id).is_none() {
            return Err(format!("no folder {id}"));
        }
        let mut files = 0;
        for f in &mut self.files {
            if f.folder.as_deref() == Some(id) {
                f.folder = None;
                files += 1;
            }
        }
        self.folders.retain(|f| f.id != id);
        self.favorites.retain(|fav| !matches!(fav, Favorite::Folder(x) if x == id));
        self.unsaved = true;
        Ok(files)
    }

    /// Know `path` (a file opened or saved): added in no folder when new; `kind` noted when given.
    /// Whether anything changed.
    pub fn touch(&mut self, path: &str, kind: Option<FileKind>, now: u64) -> bool {
        if path.is_empty() {
            return false;
        }
        if let Some(f) = self.files.iter_mut().find(|f| f.path == path) {
            if kind.is_some() && f.kind != kind {
                f.kind = kind;
                self.unsaved = true;
                return true;
            }
            return false;
        }
        if self.files.len() >= MAX_FILES {
            return false;
        }
        self.files.push(ProjectFile { path: path.to_string(), folder: None, added: now, kind });
        self.unsaved = true;
        true
    }

    /// Put the files at `paths` in `folder` (`None`: take them out of their folders), adding the
    /// ones not known yet. How many changed place.
    pub fn move_files(&mut self, paths: &[String], folder: Option<&str>, now: u64) -> Result<usize, String> {
        if let Some(id) = folder
            && self.folder(id).is_none()
        {
            return Err(format!("no folder {id}"));
        }
        if paths.iter().any(String::is_empty) {
            return Err("a file needs a path".into());
        }
        let new = paths.iter().filter(|p| self.file(p).is_none()).collect::<BTreeSet<_>>().len();
        if self.files.len() + new > MAX_FILES {
            return Err(format!("the library holds at most {MAX_FILES} files"));
        }
        let mut changed = 0;
        for path in paths {
            match self.files.iter_mut().find(|f| f.path == *path) {
                Some(f) if f.folder.as_deref() == folder => {}
                Some(f) => {
                    f.folder = folder.map(str::to_string);
                    changed += 1;
                }
                None => {
                    self.files.push(ProjectFile { path: path.clone(), folder: folder.map(str::to_string), added: now, kind: None });
                    changed += 1;
                }
            }
        }
        if changed > 0 {
            self.unsaved = true;
        }
        Ok(changed)
    }

    /// Forget the files at `paths` (the files themselves stay on disk), and their favourites.
    /// How many were known.
    pub fn remove_files(&mut self, paths: &[String]) -> usize {
        let before = self.files.len();
        self.files.retain(|f| !paths.contains(&f.path));
        self.favorites.retain(|fav| !matches!(fav, Favorite::File(p) if paths.contains(p)));
        let removed = before - self.files.len();
        if removed > 0 {
            self.unsaved = true;
        }
        removed
    }

    /// Add `fav` to Favorites (at the end) or take it out. A file favourited joins the library.
    /// Whether anything changed.
    pub fn set_favorite(&mut self, fav: &Favorite, on: bool, now: u64) -> Result<bool, String> {
        match fav {
            Favorite::Folder(id) if self.folder(id).is_none() => return Err(format!("no folder {id}")),
            Favorite::File(path) if path.is_empty() => return Err("a file needs a path".into()),
            _ => {}
        }
        if self.is_favorite(fav) == on {
            return Ok(false);
        }
        if on {
            // A favourite file must be in the library, or the next start's repair drops it.
            if let Favorite::File(path) = fav
                && self.file(path).is_none()
                && !self.touch(path, None, now)
            {
                return Err(format!("the library holds {MAX_FILES} files at most: remove some first"));
            }
            self.favorites.push(fav.clone());
        } else {
            self.favorites.retain(|f| f != fav);
        }
        self.unsaved = true;
        Ok(true)
    }

    /// The file known as `from` is at `to` now (found again after it moved): its folder and
    /// favourite follow. Refused when `to` is known already.
    pub fn relink(&mut self, from: &str, to: &str) -> Result<(), String> {
        if to.is_empty() {
            return Err("a file needs a path".into());
        }
        if from == to {
            return Ok(());
        }
        if self.file(to).is_some() {
            return Err(format!("{to} is in the library already"));
        }
        let f = self.files.iter_mut().find(|f| f.path == from).ok_or_else(|| format!("{from} isn't in the library"))?;
        f.path = to.to_string();
        for fav in &mut self.favorites {
            if *fav == Favorite::File(from.to_string()) {
                *fav = Favorite::File(to.to_string());
            }
        }
        self.unsaved = true;
        Ok(())
    }

    /// Make every reference good, whatever a file on disk said: ids and paths unique, names clean,
    /// files in folders that exist, favourites of things that exist (a favourite file joins the
    /// library), the caps kept.
    /// How many things it changed.
    pub fn repair(&mut self) -> usize {
        let mut fixes = 0;
        // Unique folder ids and clean names.
        let mut ids = HashSet::new();
        let before = self.folders.len();
        self.folders.retain(|f| !f.id.is_empty() && ids.insert(f.id.clone()));
        self.folders.truncate(MAX_FOLDERS);
        fixes += before - self.folders.len();
        for f in &mut self.folders {
            let clean = clean_name(&f.name);
            let clean = if clean.is_empty() { UNTITLED.to_string() } else { clean };
            if clean != f.name {
                f.name = clean;
                fixes += 1;
            }
            if f.color.as_deref().is_some_and(|c| !FOLDER_COLORS.contains(&c)) {
                f.color = None;
                fixes += 1;
            }
        }
        let known: HashSet<String> = self.folders.iter().map(|f| f.id.clone()).collect();
        // Unique paths, in folders that exist.
        let mut paths = HashSet::new();
        let before = self.files.len();
        self.files.retain(|f| !f.path.is_empty() && paths.insert(f.path.clone()));
        self.files.truncate(MAX_FILES);
        fixes += before - self.files.len();
        for f in &mut self.files {
            if f.folder.as_ref().is_some_and(|x| !known.contains(x)) {
                f.folder = None;
                fixes += 1;
            }
        }
        // Favourites of things that exist, once each.
        let mut seen = HashSet::new();
        let before = self.favorites.len();
        self.favorites.retain(|fav| {
            seen.insert(fav.clone())
                && match fav {
                    Favorite::Folder(id) => known.contains(id),
                    Favorite::File(path) => !path.is_empty(),
                }
        });
        fixes += before - self.favorites.len();
        // A favourite file joins the library while there is room: one pass, looked up by path.
        let mut known_paths: HashSet<String> = self.files.iter().map(|f| f.path.clone()).collect();
        let favorites = std::mem::take(&mut self.favorites);
        for fav in favorites {
            if let Favorite::File(path) = &fav
                && !known_paths.contains(path)
            {
                fixes += 1;
                if self.files.len() >= MAX_FILES {
                    continue;
                }
                self.files.push(ProjectFile { path: path.clone(), folder: None, added: 0, kind: None });
                known_paths.insert(path.clone());
            }
            self.favorites.push(fav);
        }
        // New ids never take an old one.
        let highest = self.folders.iter().filter_map(|f| f.id.strip_prefix('f')?.parse::<u64>().ok()).max().unwrap_or(0);
        if self.next_id <= highest {
            self.next_id = highest.saturating_add(1);
            fixes += 1;
        }
        self.next_id = self.next_id.max(1);
        if self.version != VERSION {
            self.version = VERSION;
        }
        fixes
    }

    /// A library read from its file's text, repaired ([`Projects::repair`]), with how many things
    /// the repair changed. `Err` when the text isn't a library at all, or is one a newer build
    /// wrote (repairing and saving it here would drop what this build doesn't know).
    pub fn from_json(text: &str) -> Result<(Projects, usize), LoadError> {
        if text.len() > MAX_BYTES {
            return Err(LoadError::Invalid(format!("larger than {MAX_BYTES} bytes")));
        }
        // A struct also reads from a JSON list: only an object is a library.
        if !text.trim_start().starts_with('{') {
            return Err(LoadError::Invalid("not a project library".into()));
        }
        let invalid = |e: serde_json::Error| LoadError::Invalid(e.to_string());
        // The version first: a newer library may not read as this build's at all.
        let head: Head = serde_json::from_str(text).map_err(invalid)?;
        if head.version > u64::from(VERSION) {
            return Err(LoadError::Newer(head.version));
        }
        let mut projects: Projects = serde_json::from_str(text).map_err(invalid)?;
        let fixes = projects.repair();
        projects.unsaved = false;
        Ok((projects, fixes))
    }

    /// The format the library is written in: [`PLAIN_VERSION`] unless a folder has a colour.
    pub fn written_version(&self) -> u32 {
        if self.folders.iter().any(|f| f.color.is_some()) { VERSION } else { PLAIN_VERSION }
    }

    /// The library as its file keeps it.
    pub fn to_json(&self) -> String {
        let mut value = match serde_json::to_value(self) {
            Ok(v) => v,
            Err(_) => return "{}".into(),
        };
        if let Some(head) = value.as_object_mut() {
            head.insert("version".into(), self.written_version().into());
        }
        serde_json::to_string_pretty(&value).unwrap_or_else(|_| "{}".into())
    }
}
