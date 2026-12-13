//! External editors can accept a file-backed drawing on paste even when the same large SVG
//! exceeds their inline clipboard limit. Keep the exact text on the very same pasteboard item.

use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use objc2::runtime::ProtocolObject;
use objc2_app_kit::{NSPasteboard, NSPasteboardItem, NSPasteboardWriting};
use objc2_foundation::{NSArray, NSData, NSString, NSURL};

const MAX_COPIES: usize = 16;
const MAX_BYTES: u64 = 512 * 1024 * 1024;
const MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);
const COPY_PREFIX: &str = "copy-";
const RANDOM_CHARS: usize = 16;

fn cache() -> PathBuf {
    std::env::temp_dir().join("ai.storyteller.figcraft.svg-clipboard")
}

fn is_private_directory(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir() && m.permissions().mode() & 0o077 == 0)
}

fn filename(name: &str) -> String {
    let safe = figcraft_engine::cmd::file::safe_file_name(name);
    let stem = safe.trim().trim_start_matches('.').trim();
    let stem = if stem.is_empty() { "Selection" } else { stem };
    // APFS limits a component to 255 bytes. Leave room for the extension and whole UTF-8 characters.
    format!("{}.svg", &stem[..stem.floor_char_boundary(240)])
}

/// A completed copy has just one ordinary SVG file in its private, randomly named folder.
/// Only prune such copies. Never follow links or recursively remove an unexpected directory.
fn cached_file(dir: &Path, now: SystemTime) -> Option<(PathBuf, SystemTime, u64)> {
    let suffix = dir.file_name()?.to_str()?.strip_prefix(COPY_PREFIX)?;
    if suffix.len() != RANDOM_CHARS || !suffix.bytes().all(|c| c.is_ascii_alphanumeric()) || !is_private_directory(dir) {
        return None;
    }
    let mut entries = fs::read_dir(dir).ok()?;
    let Some(entry) = entries.next() else {
        if now.duration_since(fs::metadata(dir).ok()?.modified().ok()?).is_ok_and(|age| age >= MAX_AGE) {
            let _ = fs::remove_dir(dir);
        }
        return None;
    };
    let entry = entry.ok()?;
    let path = entry.path();
    if entries.next().is_some() || !entry.file_type().ok()?.is_file() {
        return None;
    }
    let meta = entry.metadata().ok()?;
    let modified = meta.modified().ok()?;
    // A crash may leave an unfinished copy. Let active writers finish and reclaim only old ones.
    let abandoned = entry.file_name() == ".partial" && now.duration_since(modified).is_ok_and(|age| age >= MAX_AGE);
    (abandoned || path.extension().is_some_and(|ext| ext == "svg")).then_some((path, modified, meta.len()))
}

fn prune(dir: &Path, newest: Option<&Path>, now: SystemTime) {
    if !is_private_directory(dir) {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else { return };
    let mut copies: Vec<_> = entries.filter_map(Result::ok).filter_map(|e| cached_file(&e.path(), now)).collect();
    copies.sort_unstable_by_key(|(path, time, _)| std::cmp::Reverse((Some(path.as_path()) == newest, *time)));
    let mut bytes = 0u64;
    for (i, (path, time, size)) in copies.into_iter().enumerate() {
        bytes = bytes.saturating_add(size);
        let expired = now.duration_since(time).is_ok_and(|age| age >= MAX_AGE);
        if (i >= MAX_COPIES || bytes > MAX_BYTES || expired)
            && Some(path.as_path()) != newest
            && fs::remove_file(&path).is_ok()
            && let Some(parent) = path.parent()
        {
            let _ = fs::remove_dir(parent);
        }
    }
}

pub(super) fn prune_old_copies() {
    let board = NSPasteboard::generalPasteboard();
    let current = board
        .stringForType(&NSString::from_str("public.file-url"))
        .and_then(|s| NSURL::URLWithString(&s))
        .filter(|url| url.isFileURL())
        .and_then(|url| url.to_file_path());
    prune(&cache(), current.as_deref(), SystemTime::now());
}

fn store(dir: &Path, svg: &str, name: &str) -> io::Result<PathBuf> {
    if svg.len() as u64 > MAX_BYTES {
        return Err(io::Error::other("clipboard SVG exceeds the file cache limit"));
    }
    match DirBuilder::new().mode(0o700).create(dir) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    if !is_private_directory(dir) {
        return Err(io::Error::other("clipboard cache must be a private directory"));
    }
    let copy =
        tempfile::Builder::new().prefix(COPY_PREFIX).rand_bytes(RANDOM_CHARS).permissions(fs::Permissions::from_mode(0o700)).tempdir_in(dir)?;
    let staged = copy.path().join(".partial");
    let path = copy.path().join(filename(name));
    let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&staged)?;
    file.write_all(svg.as_bytes())?;
    drop(file);
    fs::rename(staged, &path)?;
    // Transfer ownership to the cache. A reader can open this version after the app quits or
    // another copy reuses the same suggested name.
    let _ = copy.keep();
    Ok(path)
}

fn write_item(board: &NSPasteboard, path: &Path, svg: &str) -> bool {
    let Some(url) = NSURL::from_file_path(path).and_then(|u| u.absoluteString()) else { return false };
    let item = NSPasteboardItem::new();
    if !item.setData_forType(&NSData::with_bytes(svg.as_bytes()), &NSString::from_str("public.utf8-plain-text"))
        || !item.setString_forType(&url, &NSString::from_str("public.file-url"))
    {
        return false;
    }
    let items = NSArray::from_slice(&[ProtocolObject::<dyn NSPasteboardWriting>::from_ref(&*item)]);
    board.clearContents();
    board.writeObjects(&items)
}

pub(super) fn publish(svg: &str, name: &str) -> bool {
    let Ok(file) = store(&cache(), svg, name) else { return false };
    let written = write_item(&NSPasteboard::generalPasteboard(), &file, svg);
    prune_old_copies();
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_svg_and_exact_text_share_one_native_item_and_survive_another_copy() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("cache");
        let svg = "<svg>\r\n<!-- 雪 -->\n</svg>";
        let first = store(&dir, svg, "Card / 雪").unwrap();
        let second = store(&dir, "<svg/>", "Card / 雪").unwrap();
        assert_ne!(first, second);
        assert_eq!(first.file_name().unwrap(), "Card _ 雪.svg");
        assert_eq!(fs::read(&first).unwrap(), svg.as_bytes());
        assert_eq!(fs::read(&second).unwrap(), b"<svg/>");
        assert_eq!(fs::metadata(&first).unwrap().permissions().mode() & 0o077, 0);

        let board = NSPasteboard::pasteboardWithUniqueName();
        assert!(write_item(&board, &first, svg));
        let items = board.pasteboardItems().unwrap();
        assert_eq!(items.len(), 1);
        let item = items.firstObject().unwrap();
        let text = NSString::from_str("public.utf8-plain-text");
        assert_eq!(item.dataForType(&text).unwrap().to_vec(), svg.as_bytes());
        let url = item.stringForType(&NSString::from_str("public.file-url")).unwrap();
        assert_eq!(url, NSURL::from_file_path(first).unwrap().absoluteString().unwrap());
        board.clearContents();
    }

    #[test]
    fn ordinary_mixed_copy_keeps_live_text_in_both_native_representations() {
        use figcraft_engine::{Session, cmd::file::copy_editable_svg};
        use serde_json::json;
        let mut s = Session::new();
        let rect = s.execute("shape.rectangle", &json!({"width":100,"height":40})).unwrap();
        let label = s.execute("text.create", &json!({"text":"Live label","x":5,"y":5})).unwrap();
        s.execute("select.set", &json!({"ids":[rect["id"],label["id"]]})).unwrap();
        let svg = copy_editable_svg(s.doc().unwrap(), &s.selection()).unwrap();
        assert!(svg.contains("<text") && svg.contains("Live label"));
        let temp = tempfile::tempdir().unwrap();
        let file = store(&temp.path().join("cache"), &svg, "Mixed").unwrap();
        let board = NSPasteboard::pasteboardWithUniqueName();
        assert!(write_item(&board, &file, &svg));
        let item = board.pasteboardItems().unwrap().firstObject().unwrap();
        let url = item.stringForType(&NSString::from_str("public.file-url")).unwrap();
        let received = NSURL::URLWithString(&url).unwrap().to_file_path().unwrap();
        assert_eq!(fs::read(received).unwrap(), svg.as_bytes());
        assert_eq!(item.dataForType(&NSString::from_str("public.utf8-plain-text")).unwrap().to_vec(), svg.as_bytes());
        board.clearContents();
    }

    #[test]
    fn cache_expires_its_own_versions_and_leaves_unrelated_files_and_links_alone() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("cache");
        let first = store(&dir, "<svg/>", "Selection").unwrap();
        for _ in 0..MAX_COPIES {
            let current = store(&dir, "<svg/>", "Selection").unwrap();
            prune(&dir, Some(&current), SystemTime::now());
        }
        assert!(!first.exists());
        let external = temp.path().join("keep.svg");
        fs::write(&external, "keep").unwrap();
        let fake = dir.join("copy-0000000000000000");
        DirBuilder::new().mode(0o700).create(&fake).unwrap();
        std::os::unix::fs::symlink(&external, fake.join("keep.svg")).unwrap();
        prune(&dir, None, SystemTime::now() + MAX_AGE + Duration::from_secs(1));
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        assert_eq!(fs::read_to_string(&external).unwrap(), "keep");
        assert!(fake.join("keep.svg").is_symlink());
        let link = temp.path().join("cache-link");
        std::os::unix::fs::symlink(&dir, &link).unwrap();
        assert!(store(&link, "<svg/>", "Selection").is_err());
    }
}
