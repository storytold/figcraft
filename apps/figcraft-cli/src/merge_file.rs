//! Three-way merge driver. Git supplies temporary paths without file extensions.
use std::collections::BTreeMap;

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
    let mut doc = branches::merge_documents(&base.doc, &ours.doc, &theirs.doc, &mut theirs.branches).map_err(|e| e.to_string())?;
    let versions = history(&base.versions, &ours.versions, &theirs.versions, |v| &v.id, |v| v.time, same_version)?;
    let branches = history(&base.branches, &ours.branches, &theirs.branches, |b| &b.id, |b| b.time, same_branch)?;
    if versions.len() > figcraft_format::MAX_VERSIONS || branches.len() > figcraft_format::MAX_BRANCHES {
        return Err(CliError::Failed("combined history exceeds the file limits".into()));
    }
    let mut clients = std::collections::BTreeSet::new();
    for branch in branches.iter().filter(|b| b.state == figcraft_format::BranchState::Active) {
        if !clients.insert(branch.client) || branch.base.nodes().any(|n| doc.node(n.id).is_some_and(|current| current.guid != n.guid)) {
            return Err(CliError::Failed(format!("overlapping layer ids in embedded branch {}", branch.id)));
        }
    }
    figcraft_engine::fonts::record(&mut doc);
    let thumbnail = file::thumbnail(&doc);
    let dest = file_access::allow(&args.ours, file_access::Access::Write).map_err(|e| e.to_string())?;
    // Two readable inputs can together exceed the reader's image or history
    // budgets. Check the actual output while replacement can still be refused.
    figcraft_format::save_file_with_staged_check(&doc, &dest, thumbnail.as_deref(), &versions, &branches, &[], |path| {
        let check = figcraft_format::load_file_with_versions(path)?;
        if let Some(issue) = check.issues.first() {
            return Err(FormatError::Corrupt(format!("merged archive would need repairs: {issue}")));
        }
        if check.images_past_budget != 0 || check.versions.len() != versions.len() || check.branches.len() != branches.len() {
            return Err(FormatError::Corrupt("merged archive exceeds native read limits".into()));
        }
        Ok(())
    })
    .map_err(|e| e.to_string())?;
    Ok(0)
}
