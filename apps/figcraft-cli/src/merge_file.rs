//! Three-way merge driver. Git supplies temporary paths without file extensions.
use std::collections::BTreeMap;
use std::path::Path;

use figcraft_engine::{branches, cmd::file, file_access};
use figcraft_format::{Branch, FormatError, Loaded, Version, to_json};

use crate::args::MergeFileArgs;
use crate::{CliError, CliResult};
use figcraft_engine::file_access::same_file;

fn load(path: &str) -> CliResult<Loaded> {
    let loaded = file_access::load_native_file(path, file::MAX_DOCUMENT_FILE)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("{path} is not a native .figcraft archive"))?;
    if let Some(issue) = loaded.issues.first() {
        return Err(CliError::Failed(format!("refusing to merge a repaired file {path}: {issue}")));
    }
    if loaded.images_past_budget != 0 {
        return Err(CliError::Failed(format!("incomplete images in {path}")));
    }
    Ok(loaded)
}

fn same_version(a: &Version, b: &Version) -> Result<bool, FormatError> {
    Ok(a.id == b.id
        && a.name == b.name
        && a.description == b.description
        && a.time == b.time
        && a.auto == b.auto
        && to_json(a.document()?.as_ref())? == to_json(b.document()?.as_ref())?)
}

fn same_branch(a: &Branch, b: &Branch) -> Result<bool, FormatError> {
    if a.name != b.name
        || a.time != b.time
        || a.client != b.client
        || a.state != b.state
        || a.versions.len() != b.versions.len()
        || to_json(&a.base)? != to_json(&b.base)?
        || to_json(&a.head)? != to_json(&b.head)?
    {
        return Ok(false);
    }
    for (left, right) in a.versions.iter().zip(&b.versions) {
        if !same_version(left, right)? {
            return Ok(false);
        }
    }
    Ok(true)
}

// Snapshots and embedded branches are atomic entries. A deletion wins over
// an unchanged entry, but a deletion and an edit need a person to choose.
fn history<T: Clone>(
    base: &[T],
    ours: &[T],
    theirs: &[T],
    id: fn(&T) -> &str,
    time: fn(&T) -> u64,
    same: fn(&T, &T) -> Result<bool, FormatError>,
) -> CliResult<Vec<T>> {
    let mut entries = BTreeMap::new();
    for (side, list) in [base, ours, theirs].into_iter().enumerate() {
        for item in list {
            let slot = &mut entries.entry(id(item)).or_insert([None; 3])[side];
            if slot.replace(item).is_some() {
                return Err(CliError::Failed(format!("duplicate history id {}", id(item))));
            }
        }
    }
    let equal = |a: Option<&T>, b: Option<&T>| match (a, b) {
        (Some(x), Some(y)) => same(x, y).map_err(|e| e.to_string()),
        _ => Ok(a.is_none() && b.is_none()),
    };
    let mut result = Vec::new();
    for (key, [original, left, right]) in entries {
        let keep = if equal(left, right)? || equal(original, right)? {
            left
        } else if equal(original, left)? {
            right
        } else {
            return Err(CliError::Failed(format!("conflicting version or branch {key}")));
        };
        result.extend(keep.cloned());
    }
    result.sort_by_key(time);
    Ok(result)
}

pub(super) fn run(args: &MergeFileArgs) -> CliResult<i32> {
    if same_file(&args.ours, &args.base) || same_file(&args.ours, &args.theirs) {
        return Err(CliError::Usage("OURS must be separate from BASE and THEIRS".into()));
    }
    // What OURS was when read, so a save made meanwhile isn't overwritten.
    let read = file_access::stamp(&args.ours).map_err(|e| e.to_string())?;
    let base = load(&args.base)?;
    let ours = load(&args.ours)?;
    let mut theirs = load(&args.theirs)?;
    // Legacy image keys need not be content hashes. The archive stores one
    // image per key, including images from versions and embedded branches.
    let images = |f: &Loaded| figcraft_format::collect_live_images(&f.doc, &f.versions, &f.branches);
    let local = images(&ours);
    for (key, image) in images(&theirs) {
        if local.get(&key).is_some_and(|other| *other != image) {
            return Err(CliError::Failed(format!("conflicting image data for {key}")));
        }
    }
    let mut doc = branches::merge_documents(&base.doc, &ours, &mut theirs).map_err(|e| e.to_string())?;
    let versions = history(&base.versions, &ours.versions, &theirs.versions, |v| &v.id, |v| v.time, same_version)?;
    let mut branches = history(&base.branches, &ours.branches, &theirs.branches, |b| &b.id, |b| b.time, same_branch)?;
    if versions.len() > figcraft_format::MAX_VERSIONS || branches.len() > figcraft_format::MAX_BRANCHES {
        return Err(CliError::Failed("combined history exceeds the file limits".into()));
    }
    branches::check_published_history(&base.doc, &doc, &versions).map_err(|e| e.to_string())?;
    branches::keep_reviewable(&mut branches, &doc).map_err(|e| e.to_string())?;
    figcraft_engine::fonts::record(&mut doc);
    let thumbnail = file::thumbnail(&doc);
    let dest = file_access::allow(&args.ours, file_access::Access::Write).map_err(|e| e.to_string())?;
    // Two readable inputs can together exceed the reader's image or history
    // budgets. Check the actual output while replacement can still be refused.
    figcraft_format::save_file_with_staged_check(&doc, &dest, thumbnail.as_deref(), &versions, &branches, &[], |path| {
        check_staged(path, versions.len(), branches.len(), file::MAX_DOCUMENT_FILE)?;
        unchanged(&args.ours, &read)
    })
    .map_err(|e| e.to_string())?;
    Ok(0)
}

/// Whether the file at `path` is still the one stamped `read`.
fn unchanged(path: &str, read: &file_access::Stamp) -> Result<(), FormatError> {
    match file_access::stamp(path) {
        Ok(now) if now == *read => Ok(()),
        _ => Err(FormatError::Io(format!("{path} changed while it was being merged"))),
    }
}

/// Whether the staged archive at `path` reads back whole, within what opening it takes.
fn check_staged(path: &Path, versions: usize, branches: usize, max_bytes: u64) -> Result<(), FormatError> {
    let size = std::fs::metadata(path).map_err(|e| FormatError::Io(format!("{}: {e}", path.display())))?.len();
    if size > max_bytes {
        return Err(FormatError::Corrupt("merged archive is larger than FigCraft opens".into()));
    }
    let check = figcraft_format::load_file_with_versions(path)?;
    if let Some(issue) = check.issues.first() {
        return Err(FormatError::Corrupt(format!("merged archive would need repairs: {issue}")));
    }
    if check.images_past_budget != 0 || check.versions.len() != versions || check.branches.len() != branches {
        return Err(FormatError::Corrupt("merged archive exceeds native read limits".into()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn staged(case: &str) -> (std::path::PathBuf, u64) {
        let path = std::env::temp_dir().join(format!("figcraft-merge-{}-{case}", std::process::id()));
        let doc = figcraft_doc::Document::new("Staged");
        let data = figcraft_format::save_bytes(&doc, None).unwrap();
        std::fs::write(&path, &data).unwrap();
        (path, data.len() as u64)
    }

    #[test]
    fn a_staged_file_larger_than_the_open_limit_is_refused() {
        let (path, size) = staged("size");
        assert!(check_staged(&path, 0, 0, size).is_ok());
        assert!(check_staged(&path, 0, 0, size - 1).is_err());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_file_saved_again_since_it_was_read_is_noticed() {
        let (path, _) = staged("stale");
        let name = path.to_str().unwrap();
        let read = file_access::stamp(name).unwrap();
        assert!(unchanged(name, &read).is_ok());
        std::fs::write(&path, b"saved by someone else").unwrap();
        assert!(unchanged(name, &read).is_err());
        std::fs::remove_file(path).unwrap();
    }
}
