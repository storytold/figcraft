//! The home screen's project library ([`crate::projects`]): folders, the files in them and
//! favourites. Nothing here moves, renames or deletes a file on disk.
//!
//! Only an app that keeps the library between runs ([`Projects::kept`], the desktop app) takes
//! these commands; elsewhere (the CLI, headless MCP) they refuse rather than change a library
//! nothing keeps. A FigCraft window's control channel and MCP link reach its library.

use std::path::Path;

use serde_json::{Value, json};

use super::{CommandSpec, ok};
use crate::file_access::{Access, allow, allowed};
use crate::params::{boolean, get, req_string, string};
use crate::projects::{Favorite, Projects};
use crate::{EngineError, Result, Session, bad, spec};

/// The design files a library keeps (what Open opens as a document of its own).
pub fn is_project_file(path: &Path) -> bool {
    matches!(path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).as_deref(), Some("figcraft" | "fig" | "sketch"))
}

/// The library, when an app keeps it.
fn kept<'a>(cmd: &str, s: &'a mut Session) -> Result<&'a mut Projects> {
    if !s.projects.kept {
        return Err(EngineError::Disabled(
            cmd.into(),
            "the project library is kept by the desktop app: run this in a FigCraft window or through its control channel".into(),
        ));
    }
    Ok(&mut s.projects)
}

/// A folder id param: a string, or `null`/missing for no folder.
fn folder_param(cmd: &str, lib: &Projects, p: &Value, key: &str) -> Result<Option<String>> {
    match get(p, key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(id)) if lib.folder(id).is_some() => Ok(Some(id.clone())),
        Some(Value::String(id)) => Err(bad(cmd, format!("no folder {id}"))),
        // Anything else is a mistake, not "no folder".
        Some(_) => Err(bad(cmd, format!("`{key}` must be a folder id or null"))),
    }
}

/// `paths` (a list) or `path`: each one allowed to be read.
fn paths_param(cmd: &str, p: &Value) -> Result<Vec<String>> {
    let list: Vec<String> = match get(p, "paths") {
        // All or nothing: one entry that isn't a path refuses the whole list.
        Some(Value::Array(a)) => {
            a.iter().map(|v| v.as_str().map(str::to_string)).collect::<Option<_>>().ok_or_else(|| bad(cmd, "`paths` must be a list of paths"))?
        }
        Some(_) => return Err(bad(cmd, "`paths` must be a list of paths")),
        None => vec![req_string(cmd, p, "path")?],
    };
    if list.is_empty() || list.iter().any(|x| x.trim().is_empty()) {
        return Err(bad(cmd, "a file needs a path"));
    }
    for path in &list {
        allow(path, Access::Read)?;
    }
    Ok(list)
}

fn folder_json(p: &Projects, id: &str) -> Value {
    let Some(f) = p.folder(id) else { return Value::Null };
    json!({
        "id": f.id,
        "name": f.name,
        "files": p.count_in(id),
        "favorite": p.is_favorite(&Favorite::Folder(f.id.clone())),
        "created": f.created,
        "color": f.color,
    })
}

fn list(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "projects.list";
    let lib = kept(CMD, s)?;
    let folder = folder_param(CMD, lib, p, "folder")?;
    let lib = &*lib;
    let folders: Vec<Value> = lib.sorted_folders().iter().map(|f| folder_json(lib, &f.id)).collect();
    // Confined to automation roots, files outside them are never named.
    let files: Vec<Value> = lib
        .files
        .iter()
        .filter(|f| folder.is_none() || f.folder == folder)
        .filter(|f| allowed(&f.path, Access::Read))
        .map(|f| {
            json!({
                "path": f.path,
                "folder": f.folder,
                "added": f.added,
                "kind": f.kind.map(|k| k.id()),
                "favorite": lib.is_favorite(&Favorite::File(f.path.clone())),
                "exists": crate::file_access::exists(&f.path),
            })
        })
        .collect();
    let favorites: Vec<Value> = lib
        .favorites
        .iter()
        .filter(|f| !matches!(f, Favorite::File(path) if !allowed(path, Access::Read)))
        .map(|f| serde_json::to_value(f).unwrap_or(Value::Null))
        .collect();
    Ok(json!({"folders": folders, "files": files, "favorites": favorites, "folder": folder}))
}

fn create_folder(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "projects.createFolder";
    let lib = kept(CMD, s)?;
    let name = string(p, "name").unwrap_or_default();
    let id = lib.create_folder(&name, super::comment::now_secs()).map_err(|e| bad(CMD, e))?;
    Ok(folder_json(lib, &id))
}

fn rename_folder(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "projects.renameFolder";
    let lib = kept(CMD, s)?;
    let id = req_string(CMD, p, "id")?;
    let name = req_string(CMD, p, "name")?;
    lib.rename_folder(&id, &name).map_err(|e| bad(CMD, e))?;
    Ok(folder_json(lib, &id))
}

fn color_folder(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "projects.colorFolder";
    let lib = kept(CMD, s)?;
    let id = req_string(CMD, p, "id")?;
    let color = match get(p, "color") {
        None | Some(Value::Null) => None,
        Some(Value::String(c)) => Some(c.clone()),
        Some(_) => return Err(bad(CMD, "`color` must be a colour name or null")),
    };
    lib.set_folder_color(&id, color.as_deref()).map_err(|e| bad(CMD, e))?;
    Ok(folder_json(lib, &id))
}

fn delete_folder(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "projects.deleteFolder";
    let lib = kept(CMD, s)?;
    let id = req_string(CMD, p, "id")?;
    let files = lib.delete_folder(&id).map_err(|e| bad(CMD, e))?;
    Ok(json!({"files": files}))
}

fn move_files(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "projects.moveFiles";
    let lib = kept(CMD, s)?;
    let paths = paths_param(CMD, p)?;
    let folder = folder_param(CMD, lib, p, "folder")?;
    let moved = lib.move_files(&paths, folder.as_deref(), super::comment::now_secs()).map_err(|e| bad(CMD, e))?;
    Ok(json!({"moved": moved, "folder": folder}))
}

fn remove_files(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "projects.removeFiles";
    let lib = kept(CMD, s)?;
    let paths = paths_param(CMD, p)?;
    Ok(json!({"removed": lib.remove_files(&paths)}))
}

fn favorite(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "projects.favorite";
    let lib = kept(CMD, s)?;
    let fav = match (string(p, "folder"), string(p, "path")) {
        (Some(id), None) => Favorite::Folder(id),
        (None, Some(path)) => {
            allow(&path, Access::Read)?;
            Favorite::File(path)
        }
        _ => return Err(bad(CMD, "give `folder` (an id) or `path`")),
    };
    let on = boolean(p, "on").unwrap_or_else(|| !lib.is_favorite(&fav));
    lib.set_favorite(&fav, on, super::comment::now_secs()).map_err(|e| bad(CMD, e))?;
    Ok(json!({"favorite": on}))
}

fn relink(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "projects.relink";
    let lib = kept(CMD, s)?;
    let from = req_string(CMD, p, "from")?;
    let to = req_string(CMD, p, "to")?;
    allow(&to, Access::Read)?;
    if !crate::file_access::metadata(&to).is_ok_and(|m| m.is_file()) {
        return Err(bad(CMD, format!("{to} isn't a file")));
    }
    lib.relink(&from, &to).map_err(|e| bad(CMD, e))?;
    ok()
}

/// Said by every command: where the library is.
macro_rules! kept_doc {
    ($text:literal) => {
        concat!($text, ". Refused without a FigCraft window, which keeps the library")
    };
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "projects.list",
            "List projects",
            kept_doc!(
                "{folder? (an id: the files in it; missing: every file)} → {folders: [{id, name, files, favorite, created, color}], files: [{path, folder, added, kind, favorite, exists}], favorites: [{type: folder | file, id}], folder}: the home screen's project library. Files stay where they are on disk"
            ),
            false,
            list
        ),
        spec!(
            "projects.createFolder",
            "New folder",
            kept_doc!("{name} → the folder {id, name, files, favorite, created, color}. A name another folder has gets a number (\"Branding 2\")"),
            false,
            create_folder
        ),
        spec!(
            "projects.renameFolder",
            "Rename folder",
            kept_doc!("{id, name} → the folder. Refused when another folder has the name"),
            false,
            rename_folder
        ),
        spec!(
            "projects.colorFolder",
            "Folder color",
            kept_doc!(
                "{id, color (red | yellow | green | teal | purple; null or missing: none)} → the folder. Marks a folder with a colour on the home screen"
            ),
            false,
            color_folder
        ),
        spec!(
            "projects.deleteFolder",
            "Delete folder",
            kept_doc!(
                "{id} → {files (the files that were in it, now in no folder)}: deletes the folder from the library; its files stay, on disk and in the library"
            ),
            false,
            delete_folder
        ),
        spec!(
            "projects.moveFiles",
            "Move to folder",
            kept_doc!(
                "{paths (a list of paths) | path, folder? (an id; null or missing: in no folder)} → {moved, folder}: puts files in a folder of the library (added when new); the files stay where they are on disk"
            ),
            false,
            move_files
        ),
        spec!(
            "projects.removeFiles",
            "Remove from projects",
            kept_doc!("{paths (a list of paths) | path} → {removed}: forgets files in the library (and their favourites); the files stay on disk"),
            false,
            remove_files
        ),
        spec!(
            "projects.favorite",
            "Add to favorites",
            kept_doc!(
                "{folder (an id) | path, on? (default: toggle)} → {favorite}: adds a folder or file to Favorites or takes it out (a shortcut: nothing is copied or moved)"
            ),
            false,
            favorite
        ),
        spec!(
            "projects.relink",
            "Locate file",
            kept_doc!("{from (the path the library knows), to (where the file is now)} → {ok}: a file that moved keeps its folder and favourite"),
            false,
            relink
        ),
    ]
}
