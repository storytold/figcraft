//! The project library's file (`projects.json`) next to the preferences.
//!
//! Kept apart from `state.json`, so a build that doesn't know about it rewrites the preferences
//! and leaves the library alone. Saves go through `craft-atomic` (a staging file flushed and
//! renamed over the old one, the folder flushed after it) and keep the previous file as
//! `projects.json.bak` through `craft-settings`, under its lock across app processes. A save
//! checks the file is still the one this window last read or wrote: when another window changed
//! it meanwhile, nothing is written and the person is asked which library to keep. A file that
//! can't be read is never overwritten: a damaged one is moved aside first
//! (`projects.broken-<time>.json`) and the last good copy takes its place, and a file or backup a
//! newer build wrote stops saving altogether.

use std::io::Read;
use std::path::{Path, PathBuf};

use craft_atomic::{NewFilePermissions, WriteOptions};
use craft_settings::{DiskFiles, SettingsFiles};
use figcraft_engine::projects::{LoadError, MAX_BYTES, Projects};
use figcraft_ui_egui::{ProjectsNotSaved, ProjectsNotice};

pub const FILE: &str = "projects.json";
pub const BACKUP: &str = "projects.json.bak";
/// Staging files older than this are what an interrupted save left behind.
const STALE: std::time::Duration = std::time::Duration::from_secs(60);

/// The library file's bytes as this window last read or wrote them (`None`: there was none): a
/// save that finds anything else on disk was beaten to it by another window.
pub type Baseline = Option<Vec<u8>>;

/// What reading the library found.
#[derive(Debug, Default)]
pub struct Loaded {
    /// `None`: there was none yet (a first run with this build).
    pub projects: Option<Projects>,
    /// What to tell the user about it.
    pub notice: Option<ProjectsNotice>,
    /// Why saving must not happen (a file or backup that must stay as it is).
    pub blocked: Option<String>,
    pub baseline: Baseline,
}

impl Loaded {
    /// Nothing is read and nothing will be saved: `why`.
    fn blocked(why: String) -> Loaded {
        Loaded { projects: None, notice: Some(ProjectsNotice::Unreadable { error: why.clone() }), blocked: Some(why), baseline: None }
    }
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// `dir/name-<time>` (another number when that is taken).
fn aside(dir: &Path, name: &str) -> PathBuf {
    let stamp = now();
    (0..100)
        .map(|i| dir.join(if i == 0 { format!("{name}-{stamp}") } else { format!("{name}-{stamp}-{i}") }))
        .find(|p| !p.exists())
        .unwrap_or_else(|| dir.join(format!("{name}-{stamp}-x")))
}

/// The file's bytes (`None`: there is none), one byte past [`MAX_BYTES`] at most: a larger file is
/// never held in memory, and [`parse`] refuses it.
fn read_capped(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let limit = u64::try_from(MAX_BYTES).unwrap_or(u64::MAX).saturating_add(1);
    let mut bytes = Vec::new();
    file.take(limit).read_to_end(&mut bytes)?;
    Ok(Some(bytes))
}

fn parse(bytes: &[u8]) -> Result<(Projects, usize), LoadError> {
    let text = std::str::from_utf8(bytes).map_err(|e| LoadError::Invalid(e.to_string()))?;
    Projects::from_json(text)
}

/// What the backup holds.
enum Backup {
    Nothing,
    Good(Projects),
    /// A backup that must stay as it is (a newer build's, or one that can't be read): why.
    Keep(String),
}

/// The backup, when the library file is gone or damaged, or before a save replaces it. A damaged
/// backup is moved aside, so a save never replaces it unseen.
fn backup(dir: &Path) -> Backup {
    let path = dir.join(BACKUP);
    let keep = |e: &dyn std::fmt::Display| Backup::Keep(format!("{}: {e}", path.display()));
    match read_capped(&path) {
        Ok(None) => Backup::Nothing,
        Ok(Some(bytes)) => match parse(&bytes) {
            Ok((p, _)) => Backup::Good(p),
            Err(e @ LoadError::Newer(_)) => keep(&e),
            Err(e) => {
                log::warn!("projects: the backup {} is damaged: {e}", path.display());
                match DiskFiles.move_aside(&path) {
                    Ok(_) => Backup::Nothing,
                    Err(e) => keep(&e),
                }
            }
        },
        Err(e) => keep(&e),
    }
}

/// What the backup gives when the library file is gone (`kept`: where a damaged one went).
fn from_backup(dir: &Path, kept: Option<String>) -> Loaded {
    match backup(dir) {
        Backup::Good(mut p) => {
            p.unsaved = true;
            Loaded { projects: Some(p), notice: Some(ProjectsNotice::Restored { kept }), ..Loaded::default() }
        }
        // A damaged file and no good copy: an empty library, saved over nothing.
        Backup::Nothing if kept.is_some() => {
            Loaded { projects: Some(Projects::default()), notice: Some(ProjectsNotice::Damaged { kept }), ..Loaded::default() }
        }
        Backup::Nothing => Loaded::default(),
        Backup::Keep(why) => {
            log::warn!("projects: {why}");
            Loaded::blocked(why)
        }
    }
}

/// Read the library kept in `dir`.
pub fn read(dir: &Path) -> Loaded {
    // An interrupted save's staging file (a missing folder has none).
    if let Err(e) = craft_atomic::sweep_temp_files(dir, STALE)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("projects: {e}");
    }
    let path = dir.join(FILE);
    // Held while recovering, so another window's save can't land between reading the file and
    // moving it aside (`None`: no folder, or a window kept saving).
    let lock = DiskFiles.lock(&path);
    let bytes = match read_capped(&path) {
        Ok(Some(bytes)) => bytes,
        // Gone with its backup still there (removed by hand): the backup comes back.
        Ok(None) if lock.is_some() => return from_backup(dir, None),
        // A backup that couldn't be looked at under the lock is no first run: nothing is saved
        // that could replace it.
        Ok(None) if dir.join(BACKUP).try_exists().unwrap_or(true) => {
            return Loaded::blocked(format!("{}: another FigCraft window is saving it", path.display()));
        }
        Ok(None) => return Loaded::default(),
        Err(e) => {
            log::warn!("projects: can't read {}: {e}", path.display());
            return Loaded::blocked(format!("{}: {e}", path.display()));
        }
    };
    match parse(&bytes) {
        Ok((mut p, 0)) => {
            p.unsaved = false;
            Loaded { projects: Some(p), baseline: Some(bytes), ..Loaded::default() }
        }
        Ok((mut p, fixes)) => {
            // Repaired: the file as it was stays aside, the repaired library is kept.
            let kept = aside(dir, "projects.json.repaired");
            log::warn!("projects: repaired {fixes} references in {}", path.display());
            if let Err(e) = WriteOptions::default().with_new_file_permissions(NewFilePermissions::Private).write_new(&kept, &bytes)
                && !craft_atomic::written_but_not_flushed(&e)
            {
                // Without a copy aside, saving would replace the only original: never save.
                let why = format!("{}: {e}", kept.display());
                let notice = Some(ProjectsNotice::Unprotected { fixes, error: why.clone() });
                return Loaded { projects: Some(p), notice, blocked: Some(why), baseline: Some(bytes) };
            }
            p.unsaved = true;
            let notice = Some(ProjectsNotice::Repaired { fixes, kept: Some(kept.to_string_lossy().into_owned()) });
            Loaded { projects: Some(p), notice, blocked: None, baseline: Some(bytes) }
        }
        Err(e @ LoadError::Newer(_)) => {
            // A newer build's library: left as it is and never written over, so going back to
            // that build finds it whole.
            log::warn!("projects: {} {e}", path.display());
            Loaded::blocked(format!("{}: {e}", path.display()))
        }
        Err(e) => {
            log::warn!("projects: {} is damaged: {e}", path.display());
            if lock.is_none() {
                return Loaded::blocked(format!("{}: {e}", path.display()));
            }
            match DiskFiles.move_aside(&path) {
                Ok(damaged) => from_backup(dir, Some(damaged.to_string_lossy().into_owned())),
                // It can't be moved aside: leave it, and don't write over it.
                Err(e) => Loaded::blocked(format!("{}: {e}", path.display())),
            }
        }
    }
}

/// Keep `projects` in `dir`: the file as it was becomes the backup, the new one takes its place
/// whole. Refused, writing nothing, when the file isn't `baseline` any more (another window saved
/// since) unless `overwrite`; `baseline` follows what is written.
pub fn write(dir: &Path, projects: &Projects, baseline: &mut Baseline, overwrite: bool) -> Result<(), ProjectsNotSaved> {
    let path = dir.join(FILE);
    let text = projects.to_json();
    // Never write what the next start would refuse: the last good file stays.
    if text.len() > MAX_BYTES {
        return Err(ProjectsNotSaved::Failed(format!("the library is larger than {} MiB: remove some files from it", MAX_BYTES / (1024 * 1024))));
    }
    let fail = |e: &dyn std::fmt::Display| ProjectsNotSaved::Failed(format!("{}: {e}", path.display()));
    std::fs::create_dir_all(dir).map_err(|e| fail(&e))?;
    // Held from reading the file to replacing it, so two windows saving at once take turns.
    let _lock = DiskFiles.lock(&path).ok_or_else(|| fail(&"another FigCraft window is saving it"))?;
    let on_disk = read_capped(&path).map_err(|e| fail(&e))?;
    if on_disk != *baseline && !overwrite {
        return Err(ProjectsNotSaved::Changed);
    }
    if let Some(old) = &on_disk {
        match parse(old) {
            Ok(_) => {
                // A backup a newer build wrote, or one that can't be read, is never replaced.
                if let Backup::Keep(why) = backup(dir) {
                    return Err(ProjectsNotSaved::Failed(why));
                }
                // The library lists the user's file paths: the backup takes the file's owner-only mode.
                crate::services::narrow_to_owner(&path)
                    .and_then(|()| DiskFiles.write_backup(&path, std::str::from_utf8(old).unwrap_or_default()))
                    .map_err(|e| fail(&e))?;
            }
            // Another window of a newer build wrote it: never downgraded.
            Err(e @ LoadError::Newer(_)) => return Err(fail(&e)),
            // Damaged meanwhile: kept aside, never in place of the last good backup.
            Err(_) => {
                DiskFiles.move_aside(&path).map_err(|e| fail(&e))?;
            }
        }
    }
    let written = WriteOptions::default().with_new_file_permissions(NewFilePermissions::Private).atomic_write(&path, text.as_bytes());
    match written {
        Ok(()) => {
            *baseline = Some(text.into_bytes());
            Ok(())
        }
        // In place, but it may not survive a power loss: said, and saved again later.
        Err(e) if craft_atomic::written_but_not_flushed(&e) => {
            *baseline = Some(text.into_bytes());
            Err(ProjectsNotSaved::Failed(e.to_string()))
        }
        Err(e) => Err(fail(&e)),
    }
}

/// The library as it is on disk now (another window's changes), which saves then build on.
pub fn reload(dir: &Path, baseline: &mut Baseline) -> Result<Projects, String> {
    let path = dir.join(FILE);
    let bytes = read_capped(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let projects = match &bytes {
        Some(b) => parse(b).map_err(|e| format!("{}: {e}", path.display()))?.0,
        None => Projects::default(),
    };
    *baseline = bytes;
    Ok(projects)
}

/// A first run with the library: the recent design files join it, in no folder.
pub fn seeded(recent_files: &[String]) -> Projects {
    let mut p = Projects::default();
    let now = now();
    for path in recent_files.iter().rev() {
        if figcraft_engine::cmd::projects::is_project_file(Path::new(path)) {
            p.touch(path, None, now);
        }
    }
    p.unsaved = !p.files.is_empty();
    p
}
