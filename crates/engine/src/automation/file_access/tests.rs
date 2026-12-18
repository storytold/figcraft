//! Automation roots: how paths are resolved and compared, and that commands run confined can't
//! reach past them.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::json;

use super::{Access, Roots, allow, confined, current};
use crate::Session;

#[test]
fn generated_export_paths_escape_device_components_and_preserve_other_names() {
    for (path, expected) in [
        ("CON", "_CON"),
        ("CoN.txt", "_CoN.txt"),
        ("nul.txt", "_nul.txt"),
        ("PRN/icon", "_PRN/icon"),
        ("folder/COM1", "folder/_COM1"),
        ("LPT9.png", "_LPT9.png"),
        ("COM¹", "_COM¹"),
        ("LPT²/icon", "_LPT²/icon"),
        ("CONIN$", "_CONIN$"),
        ("HomeCON", "HomeCON"),
        ("COM10", "COM10"),
        ("CON@2x", "CON@2x"),
        ("folder/.NUL", "folder/.NUL"),
    ] {
        assert_eq!(super::escape_device_names(path), expected, "{path}");
    }
}

/// Hard-link failure classification (`link_unsupported`, the production
/// classifier): the copy/rename fallback triggers only on positive
/// "no hard links here" evidence (an `Unsupported`-kind error, or on
/// Windows `ERROR_INVALID_FUNCTION`), never on ordinary
/// permission/not-found errors — those must refuse, not fall back. Bare
/// Unix `EPERM` is deliberately not classified here: `link_unsupported`
/// requires probe evidence for it (see
/// `unix_eperm_is_a_denial_when_the_volume_supports_hard_links`).
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn hardlink_fallback_classification() {
    use std::io::ErrorKind;
    let d = std::env::temp_dir().join(format!("figcraft-hlclass-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let dir = cap_std::fs::Dir::open_ambient_dir(&d, cap_std::ambient_authority()).unwrap();
    let unsupported = |e: &std::io::Error| super::link_unsupported(&dir, e);
    assert!(unsupported(&std::io::Error::new(ErrorKind::Unsupported, "x")));
    assert!(!unsupported(&std::io::Error::new(ErrorKind::PermissionDenied, "x")));
    assert!(!unsupported(&std::io::Error::new(ErrorKind::NotFound, "x")));
    assert!(!unsupported(&std::io::Error::new(ErrorKind::AlreadyExists, "x")));
    // Raw OS error 1 is `ERROR_INVALID_FUNCTION` on Windows (exFAT's
    // no-hard-links answer); on Unix it is bare EPERM, which this
    // classifier never accepts without probe evidence.
    #[cfg(windows)]
    assert!(unsupported(&std::io::Error::from_raw_os_error(1)));
    #[cfg(any(windows, unix))]
    assert!(!unsupported(&std::io::Error::from_raw_os_error(13)));
    let _ = std::fs::remove_dir_all(&d);
}

/// The probe links a file the same call just created in the same directory,
/// so its own failure is directory-general evidence: `Unsupported` and
/// `EPERM` (FAT32's `link(2)` answer, and a deny-all-links policy's) both
/// prove links unavailable here and route to the copy/rename fallbacks,
/// instead of failing every confined export on a hard-link-less volume.
/// Ambiguous failures stay inconclusive.
#[cfg(all(unix, not(target_arch = "wasm32")))]
#[test]
fn probe_link_verdict_classifies_directory_wide_link_refusals_as_unsupported() {
    use std::io::ErrorKind;
    assert_eq!(super::probe_link_verdict(&Ok(())), Some(true));
    assert_eq!(super::probe_link_verdict(&Err(std::io::Error::new(ErrorKind::Unsupported, "x"))), Some(false));
    assert_eq!(super::probe_link_verdict(&Err(std::io::Error::from_raw_os_error(1))), Some(false), "EPERM from linking our own probe file");
    assert_eq!(super::probe_link_verdict(&Err(std::io::Error::from_raw_os_error(13))), None, "EACCES stays inconclusive");
    assert_eq!(super::probe_link_verdict(&Err(std::io::Error::new(ErrorKind::NotFound, "x"))), None);
}

/// On a volume that supports hard links (any local temp dir), a Unix
/// `EPERM` from `link(2)` is a policy denial for that file, not
/// "unsupported": the probe distinguishes it from VFAT's answer, so the
/// writer refuses instead of falling back.
#[cfg(all(unix, not(target_arch = "wasm32")))]
#[test]
fn unix_eperm_is_a_denial_when_the_volume_supports_hard_links() {
    let d = std::env::temp_dir().join(format!("figcraft-hlprobe-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let dir = cap_std::fs::Dir::open_ambient_dir(&d, cap_std::ambient_authority()).unwrap();
    let eperm = std::io::Error::from_raw_os_error(1);
    assert!(!super::link_unsupported(&dir, &eperm));
    let _ = std::fs::remove_dir_all(&d);
}

/// Opening a FIFO for reading must not block: `copy_backup`'s source open
/// carries `O_NONBLOCK` on the Unix targets where a correct flag value is
/// wired (Linux generic and the BSDs/macOS use different literals), so a
/// destination swapped for a named pipe after the metadata check opens
/// immediately (and the caller's handle check then refuses it) instead of
/// hanging the export until a writer appears. Without the flag this test
/// hangs rather than fails.
#[cfg(all(
    any(
        all(
            target_os = "linux",
            any(
                target_arch = "x86",
                target_arch = "x86_64",
                target_arch = "aarch64",
                target_arch = "arm",
                target_arch = "riscv64",
                target_arch = "s390x"
            )
        ),
        target_os = "macos",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd",
        target_os = "dragonfly"
    ),
    not(target_arch = "wasm32")
))]
#[test]
fn opening_a_fifo_for_read_does_not_block() {
    let d = std::env::temp_dir().join(format!("figcraft-fifo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let fifo = d.join("pipe");
    let made = std::process::Command::new("mkfifo").arg(&fifo).status().is_ok_and(|s| s.success());
    assert!(made, "mkfifo failed");
    let dir = cap_std::fs::Dir::open_ambient_dir(&d, cap_std::ambient_authority()).unwrap();
    let opened = super::open_read_no_block(&dir, Path::new("pipe")).expect("a FIFO opens without blocking");
    assert!(!opened.metadata().unwrap().is_file(), "the handle names the FIFO, so the caller's check refuses it");
    drop(opened);
    let _ = std::fs::remove_dir_all(&d);
}

/// Writing over an existing FIFO completes on Unix: the backup branch
/// accepts any non-directory entry and hard-linking the FIFO succeeds, so
/// the backup-identity capture must not open the destination for reading
/// (that blocks until a writer appears). The staged rename then replaces
/// the FIFO like any other destination.
#[cfg(all(unix, not(target_arch = "wasm32")))]
#[test]
fn writing_over_an_existing_fifo_completes() {
    let f = Fixture::new("fifo-dest");
    let fifo = f.p("root/pipe");
    let made = std::process::Command::new("mkfifo").arg(&fifo).status().is_ok_and(|s| s.success());
    assert!(made, "mkfifo failed");
    let roots = f.rw();
    confined(Some(&Arc::new(roots)), || {
        super::write(f.p("root/pipe"), b"bytes").expect("writing over a FIFO must not hang");
    });
    assert_eq!(std::fs::read(f.p("root/pipe")).unwrap(), b"bytes");
    assert!(std::fs::metadata(f.p("root/pipe")).unwrap().is_file(), "the FIFO was replaced by the regular file");
}

/// A probe that cannot even create its probe file is inconclusive (not
/// "unsupported"): with the directory read-only, every probe attempt fails
/// before linking, so a bare `EPERM` keeps refusing instead of falling back.
#[cfg(all(unix, not(target_arch = "wasm32")))]
#[test]
fn an_inconclusive_probe_keeps_an_eperm_refusal() {
    use std::os::unix::fs::PermissionsExt as _;
    let d = std::env::temp_dir().join(format!("figcraft-hlprobe-ro-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let dir = cap_std::fs::Dir::open_ambient_dir(&d, cap_std::ambient_authority()).unwrap();
    std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o555)).unwrap();
    // A privileged runner can create the probe file despite 0555 and would
    // pass this test through the successful-probe path without covering
    // the inconclusive branch: skip loudly there (the relocation tests in
    // this module skip the same way) instead of passing silently.
    if super::hardlink_probe(&dir).is_some() {
        eprintln!("skipped: this runner can create the probe file in a read-only directory (privileged)");
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o755)).unwrap();
        let _ = std::fs::remove_dir_all(&d);
        return;
    }
    let eperm = std::io::Error::from_raw_os_error(1);
    assert!(!super::link_unsupported(&dir, &eperm), "no probe evidence, no fallback");
    std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o755)).unwrap();
    let _ = std::fs::remove_dir_all(&d);
}

/// A fresh folder for one test: `<tmp>/figcraft-roots-<name>-<pid>`, holding `root/`, `root2/`
/// (a sibling whose name starts like the root's) and `outside/`.
struct Fixture(PathBuf);

impl Fixture {
    fn new(name: &str) -> Self {
        let d = std::env::temp_dir().join(format!("figcraft-roots-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for sub in ["root/sub", "root2", "outside"] {
            std::fs::create_dir_all(d.join(sub)).unwrap();
        }
        std::fs::write(d.join("root/in.txt"), b"in").unwrap();
        std::fs::write(d.join("outside/secret.txt"), b"secret").unwrap();
        Self(d)
    }

    fn p(&self, rel: &str) -> String {
        self.0.join(rel).to_string_lossy().into_owned()
    }

    /// The root as both read and write root.
    fn rw(&self) -> Roots {
        Roots::new(&[], &[self.p("root")]).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(unix)]
fn symlink_dir(target: &Path, link: &Path) -> bool {
    std::os::unix::fs::symlink(target, link).is_ok()
}

#[cfg(windows)]
fn symlink_dir(target: &Path, link: &Path) -> bool {
    std::os::windows::fs::symlink_dir(target, link).is_ok()
}

#[cfg(unix)]
fn symlink_file(target: &Path, link: &Path) -> bool {
    std::os::unix::fs::symlink(target, link).is_ok()
}

#[cfg(windows)]
fn symlink_file(target: &Path, link: &Path) -> bool {
    std::os::windows::fs::symlink_file(target, link).is_ok()
}

#[test]
fn inside_is_allowed_and_resolved_outside_is_refused() {
    let f = Fixture::new("inside");
    let r = f.rw();
    let got = r.check(Path::new(&f.p("root/in.txt")), Access::Read).unwrap();
    assert_eq!(got, std::fs::canonicalize(f.p("root/in.txt")).unwrap(), "the I/O uses the resolved path");
    assert!(r.check(Path::new(&f.p("root/new.png")), Access::Write).is_ok());
    let e = r.check(Path::new(&f.p("outside/secret.txt")), Access::Read).unwrap_err();
    assert!(e.starts_with("automation path rejected:") && e.contains("outside the folders that may be read"), "{e}");
    assert!(r.check(Path::new(&f.p("outside/new.png")), Access::Write).is_err());
    // The root itself is inside.
    assert!(r.check(Path::new(&f.p("root")), Access::Read).is_ok());
}

#[test]
fn a_sibling_whose_name_starts_like_the_root_is_outside() {
    let f = Fixture::new("prefix");
    let r = f.rw();
    for p in ["root2/x.png", "root2", "root.png"] {
        assert!(r.check(Path::new(&f.p(p)), Access::Write).is_err(), "{p}");
        assert!(r.check(Path::new(&f.p(p)), Access::Read).is_err(), "{p}");
    }
}

#[test]
fn traversal_is_resolved_before_comparing() {
    let f = Fixture::new("dots");
    let r = f.rw();
    assert!(r.check(Path::new(&f.p("root/sub/../../outside/secret.txt")), Access::Read).is_err());
    assert!(r.check(Path::new(&f.p("root/sub/../../outside/new.txt")), Access::Write).is_err());
    assert!(r.check(Path::new(&f.p("root/sub/../in.txt")), Access::Read).is_ok());
    assert!(r.check(Path::new(&f.p("root/./sub/../new.txt")), Access::Write).is_ok());
    // `..` below a folder that doesn't exist can't be resolved (on Windows it is taken lexically,
    // as the system does, and stays inside).
    let deep = f.p("root/missing/../../outside/x.txt");
    assert!(r.check(Path::new(&deep), Access::Write).is_err(), "{deep}");
}

#[test]
fn files_that_dont_exist_yet_resolve_through_their_nearest_folder() {
    let f = Fixture::new("missing");
    let r = f.rw();
    let got = r.check(Path::new(&f.p("root/a/b/c.png")), Access::Write).unwrap();
    assert_eq!(got, std::fs::canonicalize(f.p("root")).unwrap().join("a").join("b").join("c.png"));
    assert!(r.check(Path::new(&f.p("outside/a/b/c.png")), Access::Write).is_err());
}

#[test]
fn relative_paths_are_resolved_against_the_working_directory() {
    // `cargo test` runs in the crate's folder, which holds Cargo.toml.
    let cwd = std::env::current_dir().unwrap().to_string_lossy().into_owned();
    let here = Roots::new(std::slice::from_ref(&cwd), &[]).unwrap();
    assert_eq!(here.check(Path::new("Cargo.toml"), Access::Read).unwrap(), std::fs::canonicalize("Cargo.toml").unwrap());
    assert!(here.check(Path::new("src/../Cargo.toml"), Access::Read).is_ok());
    let f = Fixture::new("relative");
    // The refusal says what the relative path was taken as, since the working folder differs
    // between a headless server and the app it attaches to (#2524).
    let e = f.rw().check(Path::new("Cargo.toml"), Access::Read).unwrap_err();
    assert!(e.contains(&std::path::absolute("Cargo.toml").unwrap().to_string_lossy().into_owned()), "{e}");
    // So does a refusal inside a root (`..` below a missing folder; Windows folds it away by name).
    if let Err(e) = here.check(Path::new("missing/../Cargo.toml"), Access::Read) {
        assert!(e.contains(&std::path::absolute("missing/../Cargo.toml").unwrap().to_string_lossy().into_owned()), "{e}");
    }
    // Relative roots too.
    assert_eq!(Roots::new(&[".".into()], &[]).unwrap(), here);
}

#[test]
fn read_and_write_authority_are_separate() {
    let f = Fixture::new("modes");
    let read_only = Roots::new(&[f.p("root")], &[]).unwrap();
    assert!(read_only.check(Path::new(&f.p("root/in.txt")), Access::Read).is_ok());
    let e = read_only.check(Path::new(&f.p("root/out.png")), Access::Write).unwrap_err();
    assert!(e.contains("no folder may be written"), "{e}");
    // A write root may be read too; a read root elsewhere doesn't make it writable.
    let both = Roots::new(&[f.p("outside")], &[f.p("root")]).unwrap();
    assert!(both.check(Path::new(&f.p("root/in.txt")), Access::Read).is_ok());
    assert!(both.check(Path::new(&f.p("outside/secret.txt")), Access::Read).is_ok());
    assert!(both.check(Path::new(&f.p("outside/new.txt")), Access::Write).is_err());
    // Several roots of each kind.
    let many = Roots::new(&[f.p("root"), f.p("root2")], &[f.p("root2"), f.p("outside")]).unwrap();
    assert!(many.check(Path::new(&f.p("outside/new.txt")), Access::Write).is_ok());
    assert!(many.check(Path::new(&f.p("root/new.txt")), Access::Write).is_err());
}

#[test]
fn roots_must_be_existing_folders() {
    let f = Fixture::new("bad-roots");
    assert!(Roots::new(&[f.p("nope")], &[]).unwrap_err().contains("--automation-read-root"));
    assert!(Roots::new(&[], &[f.p("root/in.txt")]).unwrap_err().contains("not a folder"));
    assert!(Roots::new(&[], &[String::new()]).is_err());
    assert!(f.rw().check(Path::new(""), Access::Read).is_err());
}

#[test]
fn links_that_lead_out_of_a_root_are_outside() {
    let f = Fixture::new("links");
    let r = f.rw();
    if !symlink_dir(&f.0.join("outside"), &f.0.join("root/escape")) || !symlink_file(&f.0.join("outside/secret.txt"), &f.0.join("root/secret.txt")) {
        eprintln!("skipped: this system doesn't let tests make symbolic links");
        return;
    }
    assert!(r.check(Path::new(&f.p("root/escape/secret.txt")), Access::Read).is_err());
    assert!(r.check(Path::new(&f.p("root/escape/new.txt")), Access::Write).is_err());
    assert!(r.check(Path::new(&f.p("root/secret.txt")), Access::Read).is_err());
    assert!(r.check(Path::new(&f.p("root/secret.txt")), Access::Write).is_err());
    // A link that leads nowhere: writing through it would create its target.
    assert!(symlink_file(&f.0.join("outside/not-yet.txt"), &f.0.join("root/dangling.txt")));
    let e = r.check(Path::new(&f.p("root/dangling.txt")), Access::Write).unwrap_err();
    assert!(e.contains("leads nowhere"), "{e}");
    // A link inside the root to the root is fine.
    assert!(symlink_dir(&f.0.join("root/sub"), &f.0.join("root/alias")));
    assert!(r.check(Path::new(&f.p("root/alias/x.png")), Access::Write).is_ok());
}

#[test]
fn writing_creates_the_missing_parents_inside_a_root() {
    let f = Fixture::new("make-parents");
    confined(Some(&Arc::new(f.rw())), || {
        super::write(f.p("root/a/b/c.png"), b"png").unwrap();
        assert_eq!(std::fs::read(f.p("root/a/b/c.png")).unwrap(), b"png");
        // Writing the same confined file again replaces it whole.
        super::write(f.p("root/a/b/c.png"), b"png2").unwrap();
        assert_eq!(std::fs::read(f.p("root/a/b/c.png")).unwrap(), b"png2");
        super::create_dir_all(f.p("root/x/y")).unwrap();
        assert!(f.0.join("root/x/y").is_dir());
        // The root itself needs no creation, and its retained handle confirms it.
        super::create_dir_all(f.p("root")).unwrap();
        // A file in the way of a folder stays an error, and nothing is created past it.
        std::fs::write(f.0.join("root/blocker"), b"file").unwrap();
        assert!(super::create_dir_all(f.p("root/blocker/sub")).is_err());
        assert!(super::write(f.p("root/blocker/x.png"), b"x").is_err());
        assert!(!f.0.join("root/blocker/sub").exists());
    });
}

#[test]
fn writing_through_a_link_that_stays_inside_the_root_still_works() {
    let f = Fixture::new("alias-write");
    if !symlink_dir(&f.0.join("root/sub"), &f.0.join("root/alias")) {
        eprintln!("skipped: this system doesn't let tests make symbolic links");
        return;
    }
    confined(Some(&Arc::new(f.rw())), || {
        // The link sits between the root and missing folders: resolution lands
        // inside the root, the folders are made there, and no link component
        // is created through.
        super::write(f.p("root/alias/new/deep.png"), b"png").unwrap();
        assert_eq!(std::fs::read(f.p("root/sub/new/deep.png")).unwrap(), b"png");
    });
}

#[test]
fn writing_through_a_file_link_outside_the_root_to_a_target_inside_it() {
    // The regression behind #3559's first review: an existing output-file link
    // that sits *outside* the write root but points to a file *inside* it must
    // be allowed (the complete destination is authorized first), and the write
    // must land on the target — not be refused for its parent being outside,
    // and not touch anything outside.
    let f = Fixture::new("file-link-in");
    std::fs::write(f.p("root/target.png"), b"old").unwrap();
    if !symlink_file(&f.0.join("root/target.png"), &f.0.join("outside/link.png")) {
        eprintln!("skipped: this system doesn't let tests make symbolic links");
        return;
    }
    confined(Some(&Arc::new(f.rw())), || {
        super::write(f.p("outside/link.png"), b"new").unwrap();
        assert_eq!(std::fs::read(f.p("root/target.png")).unwrap(), b"new");
        // Nothing but the link itself exists outside.
        assert_eq!(std::fs::read_dir(f.p("outside")).unwrap().count(), 2, "secret.txt and the link");
    });
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn unc_roots_are_detected_for_the_confined_refusal() {
    use super::is_unc_root;
    // cap-std cannot operate under a UNC root (its final-path lookup always
    // returns an extended path that cap-primitives then mishandles), so
    // confined creation/writes there fail closed; local roots use the handles.
    assert!(is_unc_root(Path::new(r"\\?\UNC\server\share\out")));
    assert!(is_unc_root(Path::new(r"\\server\share\out")));
    assert!(!is_unc_root(Path::new(r"\\?\C:\work\out")));
    assert!(!is_unc_root(Path::new(r"C:\work\out")));
    assert!(!is_unc_root(Path::new("/work/out")));
}

#[cfg(unix)]
#[test]
fn a_root_removed_after_roots_new_is_refused() {
    // Removed outright: the retained handle still describes the folder, but
    // the pathname is gone, so creating the root itself must fail. (On
    // Windows an open handle keeps the folder from being removed at all.)
    let f = Fixture::new("root-gone");
    std::fs::create_dir_all(f.0.join("empty")).unwrap();
    let gone = f.p("empty");
    let roots = Roots::new(&[], std::slice::from_ref(&gone)).unwrap();
    std::fs::remove_dir(f.0.join("empty")).unwrap();
    confined(Some(&Arc::new(roots)), || {
        assert!(super::create_dir_all(&gone).is_err(), "the removed root must not report success");
    });
}

#[test]
fn a_root_relocated_after_roots_new_is_refused() {
    // Relocated: a different folder now sits at the authorized pathname. It
    // exists and canonicalizes to itself, but it is not the folder the
    // retained handle was opened for (file identity).
    let f = Fixture::new("root-moved");
    std::fs::create_dir_all(f.0.join("moved")).unwrap();
    let path = f.p("moved");
    let roots = Roots::new(&[], std::slice::from_ref(&path)).unwrap();
    if std::fs::rename(f.0.join("moved"), f.0.join("moved-away")).is_err() {
        eprintln!("skipped: this system won't rename a folder with an open handle");
        return;
    }
    std::fs::create_dir(f.0.join("moved")).unwrap();
    confined(Some(&Arc::new(roots)), || {
        assert!(super::create_dir_all(&path).is_err(), "a different folder at the pathname is not the authorized root");
        // The same refusal covers the descendant-creation and file-write paths:
        // nothing may be created in (or written through) the replacement folder.
        let descendant = format!("{path}/sub");
        assert!(super::create_dir_all(&descendant).is_err(), "descendant creation under a relocated root is refused");
        let file = format!("{path}/sub/file.txt");
        assert!(super::write(&file, b"x").is_err(), "writing under a relocated root is refused");
        assert!(!f.0.join("moved/sub").exists(), "nothing was created in the replacement folder");
        assert!(!f.0.join("moved-away/sub").exists(), "nothing was created in the original folder either");
    });
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn parallel_creation_of_the_same_missing_folder_succeeds_for_both() {
    // Two confined writers racing to create the same missing parent chain:
    // the loser of a component `mkdir` race must observe the folder as
    // found (not `AlreadyExists` failure) and go on to write its file.
    let f = Fixture::new("parallel-create");
    let roots = Arc::new(f.rw());
    let mut handles = Vec::new();
    for name in ["one.txt", "two.txt"] {
        let roots = Arc::clone(&roots);
        let dir = f.p("root/a/b/c");
        let file = f.p(&format!("root/a/b/c/{name}"));
        handles.push(std::thread::spawn(move || {
            confined(Some(&roots), || {
                super::create_dir_all(dir).expect("parallel creation succeeds for both");
                super::write(file, name.as_bytes()).expect("the write lands");
            });
        }));
    }
    for handle in handles {
        handle.join().expect("writer thread finished");
    }
    assert_eq!(std::fs::read(f.p("root/a/b/c/one.txt")).unwrap(), b"one.txt");
    assert_eq!(std::fs::read(f.p("root/a/b/c/two.txt")).unwrap(), b"two.txt");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_network_root_refusal_names_the_root_and_the_asked_path() {
    // Confined creation/write under a UNC root fails closed (cap-std cannot
    // anchor mkdir/rename there): the refusal names what was asked and the
    // root it sits under, without showing the verbatim prefix.
    let err = super::unc_confined_refusal(Path::new(r"\\?\UNC\server\share\out"), Path::new(r"C:\asked\file.txt"), None);
    let msg = format!("{err}");
    assert!(msg.contains("network write root"), "{msg}");
    assert!(msg.contains("cap-std#453"), "{msg}");
    assert!(!msg.contains(r"\\?\"), "no verbatim prefix in the message: {msg}");
    // With a first missing component, the refusal names that folder (the
    // anchored walk stops there), not only the deeper requested path.
    let err = super::unc_confined_refusal(
        Path::new(r"\\?\UNC\server\share\out"),
        Path::new(r"\\?\UNC\server\share\out\a\b\c"),
        Some(Path::new(r"\\?\UNC\server\share\out\a\b")),
    );
    let msg = format!("{err}");
    assert!(msg.contains(r"the folder \\server\share\out\a\b does not exist"), "{msg}");
    assert!(!msg.contains(r"\\?\"), "no verbatim prefix in the message: {msg}");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_regular_file_as_the_final_folder_component_is_refused() {
    // A regular file is not a folder component — neither as the final
    // component of a folder creation (where a lenient exists-check could
    // accept it) nor on the way to a file write. The file stays untouched.
    let f = Fixture::new("final-file-component");
    let roots = f.rw();
    std::fs::write(f.p("root/afile"), b"x").unwrap();
    confined(Some(&Arc::new(roots)), || {
        assert!(super::create_dir_all(f.p("root/afile")).is_err(), "the file as final component is not a folder to create");
        assert!(super::create_dir_all(f.p("root/afile/sub")).is_err());
        assert!(super::write(f.p("root/afile/file.txt"), b"x").is_err());
        assert_eq!(std::fs::read(f.p("root/afile")).unwrap(), b"x", "the file is untouched");
        assert!(!Path::new(&f.p("root/afile")).is_dir());
        assert!(!Path::new(&f.p("root/afile/file.txt")).exists());
        // Replacing an existing *folder* destination still fails cleanly
        // through the anchored writer, with no staging left behind.
        let as_dir = f.p("root/x/y/z.txt");
        std::fs::create_dir_all(&as_dir).unwrap();
        assert!(super::write(as_dir.clone(), b"x").is_err());
        let leftovers: Vec<_> = std::fs::read_dir(f.p("root/x/y"))
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp-figcraft") || e.file_name().to_string_lossy().contains(".bak-figcraft"))
            .collect();
        assert!(leftovers.is_empty(), "no staging or backup left behind: {leftovers:?}");
        assert!(Path::new(&as_dir).is_dir());
        // And a normal confined nested write (with an existing destination
        // to back up and replace) still lands whole.
        assert!(super::write(f.p("root/a/b/c.txt"), b"data").is_ok());
        assert!(super::write(f.p("root/a/b/c.txt"), b"data2").is_ok());
        assert_eq!(std::fs::read(f.p("root/a/b/c.txt")).unwrap(), b"data2");
        let leftovers: Vec<_> = std::fs::read_dir(f.p("root/a/b"))
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp-figcraft") || e.file_name().to_string_lossy().contains(".bak-figcraft"))
            .collect();
        assert!(leftovers.is_empty(), "no staging or backup left behind after success: {leftovers:?}");
    });
}

#[cfg(windows)]
#[test]
fn windows_case_devices_and_streams() {
    let f = Fixture::new("windows");
    let r = f.rw();
    // Case is taken from the disk: another spelling of the root is the root.
    let upper = f.0.join("ROOT").join("IN.TXT");
    assert!(r.check(&upper, Access::Read).is_ok());
    for name in ["CON", "nul.txt", "Com1.png", "LPT9", "a.txt:stream", "conout$"] {
        assert!(r.check(&f.0.join("root").join(name), Access::Write).is_err(), "{name}");
    }
    assert!(r.check(&f.0.join("root").join("console.png"), Access::Write).is_ok());
    // The `\\?\` form of a path inside is inside; of a path outside, outside.
    let verbatim = std::fs::canonicalize(f.p("root")).unwrap().join("v.png");
    assert!(verbatim.to_string_lossy().starts_with(r"\\?\"));
    assert!(r.check(&verbatim, Access::Write).is_ok());
    assert!(r.check(&std::fs::canonicalize(f.p("outside")).unwrap().join("v.png"), Access::Write).is_err());
    // Messages don't show the prefix.
    let e = r.check(Path::new(&f.p("outside/x.png")), Access::Write).unwrap_err();
    assert!(!e.contains(r"\\?\"), "{e}");
}

/// How each spelling of a path on another computer or of a device is told apart from a local path
/// (#1094), on every system: only Windows checks them, but they are spelled the same everywhere.
#[test]
fn spellings_of_other_computers_and_devices_are_refused() {
    use super::refused_spelling;
    use craft_docpath::Refused::{Device, Network};
    let local = [PathBuf::from(r"C:\work")];
    // On `\\192.0.2.1\share`.
    let on_the_share = [
        r"\\192.0.2.1\share\x.png",
        "//192.0.2.1/share/x.png",
        r"\/192.0.2.1/share\x.png",
        r"\\?\UNC\192.0.2.1\share\x.png",
        r"\\?\unc\192.0.2.1\share\x.png",
        "//?/UNC/192.0.2.1/share/x.png",
        r"\\.\UNC\192.0.2.1\share\x.png",
    ];
    let elsewhere = [
        // A server without a share is contacted too.
        r"\\192.0.2.1",
        r"\\192.0.2.1\",
        r"\\SERVER.\share \x.png",
    ];
    let network = [&on_the_share[..], &elsewhere[..]].concat();
    let device = [
        r"\\.\pipe\figcraft",
        r"\\?\GLOBALROOT\Device\Mup\192.0.2.1\share\x.png",
        r"\\.\C:\work\x.png",
        r"\\.\COM1",
        r"\??\UNC\192.0.2.1\share\x.png",
        // A device name anywhere: each folder on the way is opened as the path is resolved.
        r"C:\work\COM1",
        r"C:\work\nul.txt",
        r"C:\work\Com1 .png",
        r"C:\work\lpt1.\x.png",
        r"C:\work\LPT³\x.png",
        r"C:\work\conout$",
        r"C:\work\aux:stream",
        // A volume name that is not a GUID could be an alias of anything.
        r"\\?\Volume{remote}\x.png",
        // After a name `craft_docpath` refuses for another reason.
        r"C:\work\a:b\prn.png",
    ];
    let fine = [
        r"C:\work\x.png",
        r"\\?\C:\work\x.png",
        r"C:\work\console.png",
        r"C:\work\com10.png",
        r"C:\work\lpt.png",
        r"C:\work\nul-ish.txt",
        r"\\?\Volume{0b3b1c63-0000-0000-0000-100000000000}\x.png",
        r"\\.\Volume{0b3b1c63-0000-0000-0000-100000000000}\x.png",
        "/home/u/work/x.png",
        "x.png",
        r"..\x.png",
    ];
    for (paths, want) in [(&network[..], Some(Network)), (&device[..], Some(Device)), (&fine[..], None)] {
        for p in paths {
            assert_eq!(refused_spelling(p, &[]), want, "{p}");
            assert_eq!(refused_spelling(p, &local), want, "{p} with a local root");
        }
    }
    // A root on a share lets the paths on that share through, in any case and spelling, and only them:
    // every spelling above of a path on `\\192.0.2.1\share`, but not the server without a share
    // or another server.
    for root in [r"\\?\UNC\192.0.2.1\share", r"\\192.0.2.1\share\work"] {
        let on_share = [PathBuf::from(root)];
        for p in on_the_share {
            assert_eq!(refused_spelling(p, &on_share), None, "{p} with root {root}");
        }
        for p in elsewhere {
            assert_eq!(refused_spelling(p, &on_share), Some(Network), "{p} with root {root}");
        }
    }
    let shared = [PathBuf::from(r"\\?\UNC\Server\Share\work")];
    for p in [r"\\server\SHARE\work\x.png", r"\\?\UNC\SERVER\share\elsewhere\x.png", "//Server/Share/work/x.png"] {
        assert_eq!(refused_spelling(p, &shared), None, "{p}");
    }
    for p in [r"\\server\other\x.png", r"\\other\share\x.png", r"\\server", r"\\server.\share\x.png"] {
        assert_eq!(refused_spelling(p, &shared), Some(Network), "{p}");
    }
    assert_eq!(refused_spelling(r"\\server\share\work\COM1", &shared), Some(Device));
}

/// The links on the way to a path are followed by their spelling before anything they lead to is
/// opened (#1094). The links are made up here, so this runs where tests may not make links.
#[test]
fn links_on_the_way_are_followed_by_their_spelling_first() {
    use super::{Entry, MAX_LINKS, link_refused};
    use std::cell::RefCell;
    use std::collections::HashMap;
    let base = std::env::temp_dir().join("figcraft-links");
    let at = |rel: &str| base.join(rel);
    let mut links: HashMap<PathBuf, Option<PathBuf>> = HashMap::from([
        // Relative to the link's folder, to a device name.
        (at("root/dev"), Some(PathBuf::from("../outside/nul"))),
        // To another link.
        (at("root/hop"), Some(at("root/dev"))),
        // Within the root.
        (at("root/alias"), Some(PathBuf::from("sub"))),
        (at("root/loop"), Some(at("root/loop"))),
        (at("root/unreadable"), None),
        // Below a name that isn't there: never looked at.
        (at("missing/dev"), Some(PathBuf::from("nul"))),
    ]);
    if cfg!(windows) {
        links.insert(at("root/remote"), Some(PathBuf::from(r"\\192.0.2.1\share")));
        links.insert(at("root/far"), Some(at("root/remote/work")));
    }
    // Chains of `n` links, `root/<n>-1` to `root/<n>-2` and so on, the last one to `root/sub`.
    for n in [MAX_LINKS - 1, MAX_LINKS, MAX_LINKS + 1] {
        for i in 1..=n {
            let next = if i == n { at("root/sub") } else { at(&format!("root/{n}-{}", i + 1)) };
            links.insert(at(&format!("root/{n}-{i}")), Some(next));
        }
    }
    let plain = [at("root"), at("root/sub"), at("outside")];
    // What can't be looked at (no permission, say) may be a link, so it isn't taken for nothing.
    let unreadable = at("root/locked");
    let looked = RefCell::new(Vec::new());
    let look = |p: &Path| {
        looked.borrow_mut().push(p.to_path_buf());
        match links.get(p) {
            Some(target) => Entry::Link(target.clone()),
            None if base.starts_with(p) || plain.iter().any(|q| q == p) => Entry::Plain,
            None if p == unreadable => Entry::Unreadable,
            None => Entry::Missing,
        }
    };
    let refused = |rel: &str, roots: &[PathBuf]| link_refused(&at(rel), roots, MAX_LINKS, &look);
    for rel in ["root/dev/x.png", "root/hop/x.png", "root/loop/x.png", "root/unreadable/x.png", "root/locked/x.png", "root/locked"] {
        assert!(refused(rel, &[]), "{rel}");
    }
    for rel in ["root/alias/x.png", "root/sub/x.png", "root/x.png", "missing/dev/x.png"] {
        assert!(!refused(rel, &[]), "{rel}");
    }
    // As many links as are followed lead on; one more is refused.
    assert!(!refused(&format!("root/{}-1/x.png", MAX_LINKS - 1), &[]));
    assert!(!refused(&format!("root/{MAX_LINKS}-1/x.png"), &[]));
    assert!(refused(&format!("root/{}-1/x.png", MAX_LINKS + 1), &[]));
    // A refused target isn't looked at, nor is anything below what isn't there.
    let looked = looked.take();
    assert!(!looked.contains(&at("outside/nul")) && !looked.contains(&at("missing/dev")), "{looked:?}");
    if cfg!(windows) {
        for rel in ["root/remote/x.png", "root/far/x.png"] {
            assert!(refused(rel, &[]), "{rel}");
            // Unless a root is on that share.
            assert!(!refused(rel, &[PathBuf::from(r"\\?\UNC\192.0.2.1\share")]), "{rel}");
        }
    }
}

/// A path that can't be looked at is refused rather than taken for one with nothing there (#1094):
/// only a failure that says nothing is there lets the walk stop, and a path that can't even be
/// made absolute isn't left to the checks after it.
#[test]
fn what_cannot_be_looked_at_is_refused() {
    use super::{Unresolved, nothing_there, refused_unresolved};
    use std::io::{Error, ErrorKind};
    for kind in [ErrorKind::NotFound, ErrorKind::NotADirectory, ErrorKind::InvalidFilename] {
        assert!(nothing_there(&Error::from(kind)), "{kind:?}");
    }
    for kind in [ErrorKind::PermissionDenied, ErrorKind::ResourceBusy, ErrorKind::Interrupted, ErrorKind::Other] {
        assert!(!nothing_there(&Error::from(kind)), "{kind:?}");
    }
    assert_eq!(refused_unresolved(Path::new(""), &[]), Some(Unresolved::Linked));
}

/// On Windows a path is classified as Windows opens it (#1094): with `..` taken by name before
/// anything is opened (so a link followed by `..` is never gone through), and with names that
/// aren't Unicode (a lone surrogate) still read for the parts that are spelled in ASCII.
#[cfg(windows)]
#[test]
fn paths_are_classified_as_windows_opens_them() {
    use super::{Unresolved, refused_unresolved};
    use craft_docpath::Refused::{Device, Network};
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    assert_eq!(std::path::absolute(r"C:\work\remote\..\x.png").unwrap(), PathBuf::from(r"C:\work\x.png"));
    // `before`, a lone surrogate, then `after`.
    let odd = |before: &str, after: &str| {
        let wide: Vec<u16> = before.encode_utf16().chain([0xD800]).chain(after.encode_utf16()).collect();
        PathBuf::from(OsString::from_wide(&wide))
    };
    assert_eq!(refused_unresolved(&odd(r"\\192.0.2.1\share\", ".png"), &[]), Some(Unresolved::Spelled(Network)));
    assert_eq!(refused_unresolved(&odd(r"C:\figcraft-no-such-folder\", r"\nul"), &[]), Some(Unresolved::Spelled(Device)));
    assert_eq!(refused_unresolved(&odd(r"C:\figcraft-no-such-folder\", ".png"), &[]), None);
    // A NUL can't be passed to Windows at all, so the path can't be made absolute.
    assert_eq!(refused_unresolved(Path::new("C:\\work\\a\0b.png"), &[]), Some(Unresolved::Linked));
}

/// `..` after a link is taken by name, by the check and by Windows when it opens the path, so
/// `root\j\..\in.txt` is `root\in.txt` and the link `j` is never gone through (#1094). Shown with
/// a junction, a link any account can make: `j` leads out of the root to `outside`, and beside
/// `outside` is another `in.txt`, which is what `..` would reach through the link.
#[cfg(windows)]
#[test]
fn a_parent_after_a_link_is_taken_by_name() {
    use super::{Entry, on_disk};
    let f = Fixture::new("parent");
    let r = f.rw();
    std::fs::write(f.0.join("in.txt"), b"beside").unwrap();
    let made = std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(f.0.join(r"root\j")).arg(f.0.join("outside")).output();
    assert!(made.is_ok_and(|o| o.status.success()), "a junction can be made");
    // The junction is a link to the check, and what is through it is outside.
    assert!(matches!(on_disk(&f.0.join(r"root\j")), Entry::Link(Some(_))));
    assert!(r.check(Path::new(&f.p(r"root\j\secret.txt")), Access::Read).is_err());
    let through = f.p(r"root\j\..\in.txt");
    assert_eq!(r.check(Path::new(&through), Access::Read), r.check(Path::new(&f.p(r"root\in.txt")), Access::Read));
    assert!(r.check(Path::new(&through), Access::Read).is_ok());
    assert_eq!(std::fs::read(&through).unwrap(), b"in", "Windows opens the file in the root");
}

/// Comparing two files opens both, so a path the roots don't allow is not compared: it is not the
/// same file as one inside, even when it is another name for it (a hard link outside the roots).
#[test]
fn same_file_does_not_open_a_path_outside_the_roots() {
    let f = Fixture::new("same-file");
    let inside = f.p("root/in.txt");
    let outside = f.p("outside/linked.txt");
    if std::fs::hard_link(&inside, &outside).is_err() {
        eprintln!("skipped: hard links can't be made here");
        return;
    }
    assert!(super::same_file(&inside, &outside), "unconfined, another name for a file is the same file");
    let roots = Arc::new(f.rw());
    confined(Some(&roots), || {
        assert!(super::same_file(&inside, &outside), "a local path outside the roots is compared, and a hard link to a file inside is that file");
        if cfg!(windows) {
            assert!(
                super::same_file(&inside, r"\\192.0.2.1\share\x"),
                "a path on another computer is never opened, and counts as the same so that the guard keeps asking"
            );
        }
        assert!(super::same_file(&inside, &inside), "a path is the same file as itself");
        let other = f.p("root/sub/other.txt");
        std::fs::write(&other, b"other").unwrap();
        assert!(!super::same_file(&inside, &other), "two files inside are compared, and differ");
    });
}

/// A path on another computer and a device path are refused before anything is opened: resolving
/// them made Windows contact the server, which may send it the signed-in user's credentials
/// (#1094). Each is refused with a message that only the check before resolving gives: had the
/// path been resolved, 192.0.2.1 (an address for documentation, where nothing answers) would have
/// been contacted and the message would be the one for a path that can't be resolved.
#[cfg(windows)]
#[test]
fn other_computers_and_devices_are_refused_before_anything_is_opened() {
    let f = Fixture::new("network");
    let r = f.rw();
    let read_only = Roots::new(&[f.p("root")], &[]).unwrap();
    let refused = |roots: &Roots, p: &str, access: Access| roots.check(Path::new(p), access).expect_err(p);
    for p in
        [r"\\192.0.2.1\share\x.png", "//192.0.2.1/share/x.png", r"\\?\UNC\192.0.2.1\share\x.png", r"\\.\UNC\192.0.2.1\share\x.png", r"\\192.0.2.1"]
    {
        for access in [Access::Read, Access::Write] {
            let e = refused(&r, p, access);
            assert!(e.contains("is on another computer, and no folder that may be"), "{p}: {e}");
        }
        let e = refused(&read_only, p, Access::Write);
        assert!(e.ends_with("is on another computer, and no folder that may be written is on its share"), "{p}: {e}");
    }
    for p in [r"\\.\pipe\figcraft-roots", r"\\?\GLOBALROOT\Device\Mup\192.0.2.1\share\x.png", &f.p(r"root\COM1\x.png"), "nul"] {
        for access in [Access::Read, Access::Write] {
            let e = refused(&r, p, access);
            assert!(e.ends_with("names a device, not a file"), "{p}: {e}");
        }
    }
    // Local paths, in either spelling, are checked as before.
    let inside = std::fs::canonicalize(f.p("root")).unwrap().join("in.txt");
    assert!(r.check(&inside, Access::Read).is_ok());
    assert!(r.check(Path::new(&f.p(r"root\in.txt")), Access::Read).is_ok());
}

/// A link in a root to another computer is refused before it is followed (#1094), also through
/// another link, and with the message any path outside gets: it doesn't tell where the link
/// leads. Had the link been followed, the message would be the one for a path that can't be
/// resolved. This needs real links, which Windows lets only some accounts make: elsewhere it
/// says so and checks nothing (`links_on_the_way_are_followed_by_their_spelling_first` covers the
/// same walk with made-up links on every system).
#[cfg(windows)]
#[test]
fn links_to_other_computers_are_refused_before_they_are_followed() {
    let f = Fixture::new("network-links");
    let r = f.rw();
    if !symlink_dir(Path::new(r"\\192.0.2.1\share"), &f.0.join("root/remote")) || !symlink_dir(&f.0.join("root/remote/work"), &f.0.join("root/hop")) {
        eprintln!("skipped: this system doesn't let tests make symbolic links");
        return;
    }
    // Relative to the link's folder.
    assert!(symlink_dir(Path::new(r"..\remote"), &f.0.join("root/sub/up")));
    assert!(symlink_file(Path::new(r"\\.\pipe\figcraft-roots"), &f.0.join("root/pipe")));
    let standard = |p: &str| format!("automation path rejected: {p} is outside the folders that may be");
    for p in [f.p("root/remote/x.png"), f.p("root/hop/x.png"), f.p("root/sub/up/x.png"), f.p("root/pipe")] {
        for access in [Access::Read, Access::Write] {
            let e = r.check(Path::new(&p), access).expect_err(&p);
            assert!(e.starts_with(&standard(&p)), "{p}: {e}");
        }
    }
    // `..` after the link is taken by name, so the link isn't gone through.
    assert!(r.check(Path::new(&f.p(r"root\remote\..\in.txt")), Access::Read).is_ok());
    // A link to a folder in the root still leads there.
    assert!(symlink_dir(&f.0.join("root/sub"), &f.0.join("root/alias")));
    assert!(r.check(Path::new(&f.p("root/alias/x.png")), Access::Write).is_ok());
}

/// A native NT name is told with or without the separator after its first name: a link to `\Device` alone, with the
/// rest of the path after it, reaches `\Device\Mup\...`.
#[test]
fn native_names_are_told_with_or_without_the_closing_separator() {
    for p in
        [r"\Device", r"\Device\Mup\203.0.113.5\s", r"\device\mup", r"\DosDevices", r"\GLOBAL??", r"\??", r"\??\UNC\x\y", r"\Sessions", r"\GLOBALROOT"]
    {
        assert!(super::is_native_name(Path::new(p)), "{p}");
    }
    for p in [r"\Devices", r"\Devicex\y", r"Device", r"\work\Device", r"\\server\share", r"\"] {
        assert!(!super::is_native_name(Path::new(p)), "{p}");
    }
}

/// A link target that starts with one separator and no drive names a root the system reads in its own object namespace or on the
/// link's drive, whichever directory it names.
#[test]
fn rooted_link_targets_without_a_drive_are_refused() {
    for p in [r"\Device\Mup\203.0.113.5\s", r"\RPC Control\remote", r"\BaseNamedObjects\x", r"\??\UNC\x\y", r"\work", r"\"] {
        assert!(super::is_rooted_without_drive(Path::new(p)), "{p}");
    }
    for p in [r"Device", r"work\x", r"C:\x", r"\\server\share", r"\\?\C:\x", ""] {
        assert!(!super::is_rooted_without_drive(Path::new(p)), "{p}");
    }
}

/// A link whose text is a native NT name (`\Device\Mup\server\share`) or ends in a period, and a path with a name that ends in a
/// space, are refused as written: joined onto the link's folder the first would keep that folder's drive, and Windows trims the
/// others where it looks a name up but not where the kernel follows a link.
#[test]
#[cfg(windows)]
fn native_names_and_names_windows_trims_are_refused_as_written() {
    let f = Fixture::new("native-trimmed");
    let r = f.rw();
    if !symlink_dir(Path::new(r"\Device\Mup\192.0.2.1\share"), &f.0.join("root/native"))
        || !symlink_dir(Path::new("remote."), &f.0.join("root/trimmed"))
    {
        eprintln!("skipped: this system doesn't let tests make symbolic links");
        return;
    }
    let standard = |p: &str| format!("automation path rejected: {p} is outside the folders that may be");
    // However the system stores the native name, the link is refused.
    let native = f.p("root/native/x.png");
    assert!(r.check(Path::new(&native), Access::Read).is_err(), "{native}");
    let p = f.p("root/trimmed/x.png");
    let e = r.check(Path::new(&p), Access::Read).expect_err(&p);
    assert!(e.starts_with(&standard(&p)), "{p}: {e}");
    let p = f.p("root/remote /x.png");
    let e = r.check(Path::new(&p), Access::Write).expect_err(&p);
    assert!(e.starts_with(&standard(&p)), "{p}: {e}");
    assert_eq!(super::refused_spelling(r"\??\UNC\192.0.2.1\share\x", &[]), Some(craft_docpath::Refused::Device));
}

#[test]
fn a_scope_confines_the_thread_and_ends_with_it() {
    let f = Fixture::new("scope");
    let roots = Arc::new(f.rw());
    assert!(current().is_none());
    confined(Some(&roots), || {
        assert!(allow(f.p("outside/secret.txt"), Access::Read).is_err());
        assert!(super::read_capped(f.p("outside/secret.txt"), 64).is_err());
        assert_eq!(super::read_capped(f.p("root/in.txt"), 64).unwrap(), b"in");
        // Not confined: the app's own files.
        assert_eq!(super::app_owned(|| super::read_capped(f.p("outside/secret.txt"), 64).unwrap()), b"secret");
        assert!(current().is_some(), "back in the scope after app_owned");
        // Another thread isn't confined by this one's scope.
        let p = f.p("outside/secret.txt");
        assert!(std::thread::spawn(move || current().is_none() && allow(p, Access::Read).is_ok()).join().unwrap());
    });
    assert!(current().is_none());
    assert!(allow(f.p("outside/secret.txt"), Access::Read).is_ok());
    // A panic inside the scope still ends it.
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| confined(Some(&roots), || panic!("boom"))));
    assert!(r.is_err());
    assert!(current().is_none());
    // `None` changes nothing.
    assert!(confined(None, || current().is_none()));
}

#[test]
fn commands_run_confined_read_and_write_only_inside() {
    let f = Fixture::new("commands");
    std::fs::create_dir_all(f.0.join("outside/readable")).unwrap();
    let roots = Arc::new(Roots::new(&[f.p("outside/readable")], &[f.p("root")]).unwrap());
    // Unconfined, the outside is writable: the bait files a confined command must not reach.
    let bait = f.p("outside/bait.figcraft");
    let mut s = Session::new();
    s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 20, "height": 10})).unwrap();
    s.execute("file.saveAs", &json!({"path": bait})).unwrap();
    std::fs::copy(&bait, f.0.join("outside/readable/ok.figcraft")).unwrap();
    let mut s = Session::new();
    s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 20, "height": 10})).unwrap();
    s.prefs.recent_files = vec![bait.clone(), f.p("root/in.txt")];
    confined(Some(&roots), || {
        let e = s.execute("file.export", &json!({"format": "png", "path": f.p("outside/x.png")})).unwrap_err().to_string();
        assert!(e.contains("automation path rejected"), "{e}");
        assert!(s.execute("file.export", &json!({"format": "png", "path": f.p("root/x.png")})).is_ok());
        assert!(s.execute("file.exportLayers", &json!({"dir": f.p("outside/layers")})).is_err());
        assert!(s.execute("file.open", &json!({"path": bait})).is_err());
        assert!(s.execute("file.import", &json!({"path": bait})).is_err());
        assert!(s.execute("file.placeImage", &json!({"path": f.p("outside/secret.txt")})).is_err());
        assert!(s.execute("file.open", &json!({"path": f.p("outside/readable/ok.figcraft")})).is_ok(), "read roots may be read");
        assert!(s.execute("file.save", &json!({})).is_err(), "but not written");
        assert!(s.execute("file.saveAs", &json!({"path": f.p("root/ok.figcraft")})).is_ok());
        // Recent files outside the roots aren't listed.
        let recent = s.execute("file.openRecent", &json!({})).unwrap().to_string();
        assert!(!recent.contains("bait") && recent.contains("in.txt"), "{recent}");
        assert!(s.execute("file.openRecent", &json!({"path": bait})).is_err());
    });
    assert!(f.0.join("root/x.png").is_file() && !f.0.join("outside/x.png").exists() && !f.0.join("outside/layers").exists());
}

/// Every command, given paths outside the roots in its usual path parameters, writes nothing
/// there and opens nothing from there: they all reach files through `file_access`.
#[test]
fn no_command_reaches_outside_the_roots() {
    let f = Fixture::new("sweep");
    let roots = Arc::new(f.rw());
    let outside = f.0.join("outside");
    // Bait the sweep could pick up: a document, an SVG, a PNG and variables JSON, each holding a
    // name that must never show up in a document or a result.
    let mut s = Session::new();
    s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 20, "height": 10, "name": "BAIT-LAYER"})).unwrap();
    s.execute("file.saveAs", &json!({"path": f.p("outside/bait.figcraft")})).unwrap();
    s.execute("file.export", &json!({"format": "png", "path": f.p("outside/bait.png")})).unwrap();
    std::fs::write(
        outside.join("bait.svg"),
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9"><rect id="BAIT-LAYER" width="9" height="9"/></svg>"#,
    )
    .unwrap();
    let before: Vec<_> = std::fs::read_dir(&outside).unwrap().flatten().map(|e| e.file_name()).collect();
    // The bait is what an unconfined command finds.
    for (cmd, bait) in [("file.open", "bait.figcraft"), ("file.import", "bait.svg")] {
        let mut s = Session::new();
        s.execute(cmd, &json!({"path": f.p(&format!("outside/{bait}"))})).unwrap();
        assert!(crate::inspect::document(&s, 64, true).to_string().contains("BAIT-LAYER"), "{cmd} {bait}");
    }
    let mut s = Session::new();
    s.execute("file.placeImage", &json!({"path": f.p("outside/bait.png")})).unwrap();
    assert!(!s.doc().unwrap().images.is_empty());
    for bait in ["bait.figcraft", "bait.svg", "bait.png", "new.figcraft", "new.png"] {
        let path = f.p(&format!("outside/{bait}"));
        let params = json!({"path": path, "dir": f.p("outside"), "file": path, "variables": path, "folder": f.p("outside"), "confirm": true});
        for c in crate::all_commands() {
            let mut s = Session::new();
            let r = confined(Some(&roots), || s.execute(c.id, &params));
            let shown = format!("{r:?}");
            assert!(!shown.contains("BAIT-LAYER"), "{} read {bait}: {shown}", c.id);
            let docs = crate::inspect::document(&s, 64, true).to_string();
            assert!(!docs.contains("BAIT-LAYER"), "{} opened {bait}", c.id);
            assert!(s.docs.iter().all(|ds| ds.doc.images.is_empty()), "{} placed {bait}", c.id);
            let now: Vec<_> = std::fs::read_dir(&outside).unwrap().flatten().map(|e| e.file_name()).collect();
            assert_eq!(now, before, "{} wrote outside the roots with {bait}", c.id);
        }
    }
}

#[test]
fn recent_files_outside_the_roots_are_never_opened_removed_or_named() {
    let f = Fixture::new("recents");
    let roots = Arc::new(f.rw());
    let (bait, gone, ok) = (f.p("outside/bait.figcraft"), f.p("outside/gone.figcraft"), f.p("root/ok.figcraft"));
    let mut s = Session::new();
    s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 20, "height": 10})).unwrap();
    s.execute("file.saveAs", &json!({"path": bait})).unwrap();
    s.execute("file.saveAs", &json!({"path": ok})).unwrap();
    let mut s = Session::new();
    let recents = vec![bait.clone(), gone.clone(), ok.clone()];
    s.prefs.recent_files = recents.clone();
    let quiet = |r: &crate::Result<serde_json::Value>| {
        let shown = format!("{r:?}");
        assert!(!shown.contains("bait") && !shown.contains("gone"), "an outside recent file was named: {shown}");
    };
    confined(Some(&roots), || {
        let listing = s.execute("file.openRecent", &json!({}));
        quiet(&listing);
        assert_eq!(listing.unwrap()["files"].as_array().unwrap().len(), 1);
        // `index` counts the files listed: 0 is the first one inside the roots.
        let opened = s.execute("file.openRecent", &json!({"index": 0}));
        quiet(&opened);
        assert!(opened.is_ok(), "{opened:?}");
        assert_eq!(s.ds().unwrap().path.as_deref(), Some(ok.as_str()));
        for i in [1, 2] {
            let r = s.execute("file.openRecent", &json!({"index": i}));
            quiet(&r);
            assert!(r.is_err());
        }
        // A path outside is refused like any outside path, and never dropped from the list.
        let e = s.execute("file.openRecent", &json!({"path": gone})).unwrap_err().to_string();
        assert!(e.contains("is outside the folders that may be read") && !e.contains("no longer exists"), "{e}");
        quiet(&s.execute("file.openRecent", &json!({"remove": bait})));
        assert!(s.prefs.recent_files.contains(&bait) && s.prefs.recent_files.contains(&gone));
        // Clear clears what is listed.
        quiet(&s.execute("file.openRecent", &json!({"clear": true})));
    });
    assert_eq!(s.prefs.recent_files, vec![bait, gone]);
    // Unconfined, a recent file that is gone is still dropped.
    s.execute("file.openRecent", &json!({"index": 1})).unwrap_err();
    assert_eq!(s.prefs.recent_files.len(), 1);
}

#[test]
fn outside_paths_are_refused_alike_whatever_exists_there() {
    let f = Fixture::new("oracle");
    let r = f.rw();
    let refusal = |p: &str| r.check(Path::new(p), Access::Write).unwrap_err();
    let standard = |p: &str| format!("automation path rejected: {} is outside the folders that may be written:", Path::new(p).display());
    let mut outside = vec![f.p("outside/secret.txt"), f.p("outside/none.txt"), f.p("outside/missing/../x.txt"), f.p("nowhere/deeper/x.txt")];
    if symlink_file(&f.0.join("outside/not-yet.txt"), &f.0.join("outside/dangling.txt")) {
        outside.push(f.p("outside/dangling.txt"));
        // Reached through a link in the root, it is outside all the same.
        if symlink_dir(&f.0.join("outside"), &f.0.join("root/escape")) {
            outside.push(f.p("root/escape/dangling.txt"));
        }
    }
    for p in &outside {
        let e = refusal(p);
        assert!(e.starts_with(&standard(p)), "{p}: {e}");
    }
    // Inside a root the reason is given.
    if symlink_file(&f.0.join("outside/not-yet.txt"), &f.0.join("root/dangling.txt")) {
        assert!(refusal(&f.p("root/dangling.txt")).contains("leads nowhere"));
    }
}

#[test]
fn a_root_given_through_a_link_tells_why_paths_in_it_are_refused() {
    let f = Fixture::new("linked-root");
    if !symlink_dir(&f.0.join("root"), &f.0.join("via")) || !symlink_file(&f.0.join("outside/not-yet.txt"), &f.0.join("root/dangling.txt")) {
        eprintln!("skipped: this system doesn't let tests make symbolic links");
        return;
    }
    // Like `/tmp/work` on macOS, where `/tmp` leads to `/private/tmp`.
    let r = Roots::new(&[], &[f.p("via")]).unwrap();
    let e = r.check(Path::new(&f.p("via/dangling.txt")), Access::Write).unwrap_err();
    assert!(e.contains("leads nowhere"), "{e}");
}

#[test]
fn only_resolved_paths_count_as_the_apps_own_folder() {
    let f = Fixture::new("own");
    let install = f.0.join("root");
    assert!(super::within_app_folder(&install.join("in.txt"), &install));
    assert!(!super::within_app_folder(&install.join("..").join("outside").join("secret.txt"), &install), "`..` leaves it");
    assert!(!super::within_app_folder(&f.0.join("root2"), &install), "a folder named like it is another");
    assert!(!super::within_app_folder(&install.join("missing.wasm"), &install));
    assert!(!super::within_app_folder(&install.join("in.txt"), &f.0.join("no-such-folder")));
}

#[test]
fn sizes_read_as_a_person_says_them() {
    assert_eq!((super::size(300), super::size((12 << 20) - 5), super::size(13 << 29)), ("300 bytes".into(), "12 MB".into(), "6.5 GB".into()));
}

#[test]
fn stamps_detect_same_size_atomic_replacements_with_identical_timestamps() {
    let f = Fixture::new("stamp-identity");
    let path = f.p("root/design.figcraft");
    super::write(&path, b"old").unwrap();
    let before = super::stamp(&path).unwrap();
    super::write(&path, b"new").unwrap();
    std::fs::OpenOptions::new().write(true).open(&path).unwrap().set_times(std::fs::FileTimes::new().set_modified(before.modified.unwrap())).unwrap();
    let after = super::stamp(&path).unwrap();
    assert_eq!(before.len, after.len);
    assert_eq!(before.modified, after.modified);
    assert_ne!(before, after, "a stale window must see an atomic replacement");
    assert_eq!(after, super::stamp(&path).unwrap(), "a stable file stays idle");
    confined(Some(&Arc::new(f.rw())), || {
        assert!(super::stamp(f.p("outside/secret.txt")).unwrap_err().to_string().contains("automation path rejected"));
    });
}

/// Cleanup removes only the folders this write created: the open handle
/// recorded at creation is the identity, and removal goes through it
/// (`remove_open_dir`), so a same-named replacement folder is left in place
/// with its contents.
#[cfg(unix)]
#[test]
fn cleanup_leaves_a_replacement_folder_in_place() {
    let f = Fixture::new("cleanup-replacement");
    let roots = Arc::new(f.rw());
    let root_dir = roots.write_dirs[0].try_clone().unwrap();
    let root = roots.write[0].clone();
    let (parent, created) = super::ensure_parent_anchored(&root_dir, &root, Path::new("a/b")).unwrap();
    drop(parent);
    assert!(Path::new(&f.p("root/a/b")).is_dir());
    // Another operation replaces the deepest folder this write created.
    std::fs::remove_dir(f.p("root/a/b")).unwrap();
    std::fs::create_dir(f.p("root/a/b")).unwrap();
    std::fs::write(f.p("root/a/b/keep.txt"), b"another writer").unwrap();
    super::remove_created(created);
    assert!(Path::new(&f.p("root/a/b")).is_dir(), "the replacement folder is left in place");
    assert_eq!(std::fs::read(f.p("root/a/b/keep.txt")).unwrap(), b"another writer");
}

/// On a volume that supports hard links, an `EPERM` from linking a file we
/// do not own (Linux protected hard links) is the file-specific denial that
/// falls back to replacing the entry unbacked; no other error does.
#[cfg(all(unix, not(target_arch = "wasm32")))]
#[test]
fn protected_link_denial_is_a_file_specific_denial_not_unsupported() {
    let d = std::env::temp_dir().join(format!("figcraft-hlprotected-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let dir = cap_std::fs::Dir::open_ambient_dir(&d, cap_std::ambient_authority()).unwrap();
    let eperm = std::io::Error::from_raw_os_error(1);
    assert!(super::protected_link_denied(&dir, &eperm), "EPERM on a linking volume is the protected-destination denial");
    assert!(!super::link_unsupported(&dir, &eperm));
    assert!(!super::protected_link_denied(&dir, &std::io::Error::new(std::io::ErrorKind::PermissionDenied, "no raw EPERM")));
    let _ = std::fs::remove_dir_all(&d);
}
/// The helper half of
/// [`shared_folder_overwrite_of_an_unowned_destination_works_without_a_copy`]:
/// runs as the unprivileged user the driver test drops to (`setpriv`).
#[cfg(all(unix, not(target_arch = "wasm32")))]
#[test]
#[ignore = "driver test runs it as an unprivileged user (two owners)"]
fn overwrites_a_protected_destination_without_a_copy_helper() {
    let file = std::env::var("FIGCRAFT_PROTECTED_FILE").expect("the driver test sets FIGCRAFT_PROTECTED_FILE");
    let path = PathBuf::from(&file);
    let parent = path.parent().expect("the protected file has a parent folder").to_string_lossy().into_owned();
    let roots = Roots::new(&[], std::slice::from_ref(&parent)).expect("the folder is a write root");
    confined(Some(&Arc::new(roots)), || {
        super::write(&path, b"new export from the other user").expect("the protected destination is replaced without a copy");
    });
}

/// Regression test for shared Linux folders (`fs.protected_hardlinks`): the
/// destination belongs to another user and cannot be read, the folder is
/// writable and not sticky. The writer must replace the entry without a
/// backup copy (as the pre-#3559 writer did), not refuse because the copy
/// fallback cannot read the file. Two owners need root to set up, and root
/// itself never gets the protected-link denial (CAP_FOWNER), so the driver
/// runs as root and drops the writing child to an unprivileged uid through
/// `setpriv`; without root the test is skipped.
#[cfg(all(unix, not(target_arch = "wasm32")))]
#[test]
fn shared_folder_overwrite_of_an_unowned_destination_works_without_a_copy() {
    use std::os::unix::fs::PermissionsExt as _;
    let is_root =
        std::process::Command::new("id").arg("-u").output().is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).trim() == "0");
    if !is_root {
        eprintln!("skipped: needs root to set up two owners (protected hard links do not deny root)");
        return;
    }
    let unpriv_uid: u32 = std::env::var("FIGCRAFT_TEST_UNPRIV_UID").ok().and_then(|v| v.parse().ok()).unwrap_or(65534);
    let dir = std::env::temp_dir().join(format!("figcraft-two-owners-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("export.bin");
    std::fs::write(&file, b"old export owned by root").unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    // Parent folder: owned by root, writable by everyone, not sticky, so the
    // other user may replace entries (the base writer's allowed overwrite).
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o777)).unwrap();
    let exe = std::env::current_exe().unwrap();
    let out = std::process::Command::new("setpriv")
        .arg(format!("--reuid={unpriv_uid}"))
        .arg(format!("--regid={unpriv_uid}"))
        .arg("--clear-groups")
        .arg(&exe)
        .arg("--exact")
        .arg("automation::file_access::tests::overwrites_a_protected_destination_without_a_copy_helper")
        .arg("--ignored")
        .arg("--nocapture")
        .env("FIGCRAFT_PROTECTED_FILE", &file)
        .output()
        .expect("setpriv runs the helper test as the unprivileged user");
    assert!(
        out.status.success(),
        "the unprivileged overwrite must succeed without a copy backup; stdout: {}; stderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(std::fs::read(&file).unwrap(), b"new export from the other user", "the destination holds the new bytes");
    let leftovers: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains(".tmp-figcraft") || e.file_name().to_string_lossy().contains(".bak-figcraft"))
        .collect();
    assert!(leftovers.is_empty(), "no staging or backup left behind: {leftovers:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The local admin-share spelling of `local` (`C:\...` → `\\localhost\C$\...`),
/// or `None` when `local` is not on a drive letter.
#[cfg(windows)]
fn admin_share_spelling(local: &Path) -> Option<String> {
    let shown = super::shown(&std::fs::canonicalize(local).ok()?);
    let (drive, rest) = shown.split_once(r":\")?;
    if drive.len() != 1 || !drive.as_bytes()[0].is_ascii_alphabetic() {
        return None;
    }
    Some(format!(r"\\localhost\{}$\{rest}", drive.to_ascii_uppercase()))
}

/// Regression test for the separate UNC writer path (#3559 review): a
/// confined export under a real UNC write root (the local admin share, e.g.
/// `\\localhost\C$\...`) publishes a new file into an existing share folder,
/// replaces an existing destination there, refuses a missing folder naming
/// the first missing folder, and leaves neither staging nor backup files
/// behind. Skipped where no local admin share is reachable.
#[cfg(windows)]
#[test]
fn unc_root_export_publishes_into_existing_folders_and_refuses_a_missing_one() {
    let local = std::env::temp_dir().join(format!("figcraft-unc-export-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&local);
    std::fs::create_dir_all(local.join("root/existing/deep")).unwrap();
    std::fs::write(local.join("root/existing/old.txt"), b"old bytes").unwrap();
    let Some(root_unc) = admin_share_spelling(&local.join("root")) else {
        eprintln!("skipped: the temp folder is not on a drive letter, so there is no admin share to test through");
        let _ = std::fs::remove_dir_all(&local);
        return;
    };
    if !std::fs::metadata(&root_unc).is_ok_and(|m| m.is_dir()) {
        eprintln!("skipped: the local admin share is not reachable at {root_unc}");
        let _ = std::fs::remove_dir_all(&local);
        return;
    }
    let roots = Arc::new(Roots::new(&[], std::slice::from_ref(&root_unc)).expect("the share folder is a write root"));
    let new_dest = format!(r"{root_unc}\existing\new.txt");
    let nested_dest = format!(r"{root_unc}\existing\deep\nested.txt");
    let old_dest = format!(r"{root_unc}\existing\old.txt");
    let missing_dest = format!(r"{root_unc}\missing\deeper\out.bin");
    let first_missing = format!(r"{root_unc}\missing");
    confined(Some(&roots), || {
        super::write(&new_dest, b"bytes from the share path").expect("a new file in an existing share folder is published");
        super::write(&nested_dest, b"nested bytes").expect("the anchored walk reaches an existing nested share folder");
        super::write(&old_dest, b"replacement bytes").expect("an existing file in a share folder is replaced");
        let refused = super::write(&missing_dest, b"x").expect_err("creating a missing folder on a share is refused").to_string();
        assert!(refused.contains(&format!("the folder {first_missing} does not exist")), "the refusal names the first missing folder: {refused}");
        assert!(refused.contains("network write root"), "the refusal says the root is a network root: {refused}");
    });
    assert_eq!(std::fs::read(local.join("root/existing/new.txt")).unwrap(), b"bytes from the share path");
    assert_eq!(std::fs::read(local.join("root/existing/deep/nested.txt")).unwrap(), b"nested bytes");
    assert_eq!(std::fs::read(local.join("root/existing/old.txt")).unwrap(), b"replacement bytes");
    assert!(!local.join("root/missing").exists(), "a refused write creates no folder");
    let mut leftovers = Vec::new();
    let mut pending = vec![local.join("root")];
    while let Some(folder) = pending.pop() {
        for entry in std::fs::read_dir(&folder).unwrap().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if entry.path().is_dir() {
                pending.push(entry.path());
            } else if name.contains(".tmp-figcraft") || name.contains(".bak-figcraft") {
                leftovers.push(name);
            }
        }
    }
    assert!(leftovers.is_empty(), "no staging or backup file is left behind: {leftovers:?}");
    let _ = std::fs::remove_dir_all(&local);
}

/// Regression: a replacing commit (the protected-link unbacked path in
/// particular) must not rename a staging entry another writer swapped in
/// after this call wrote it. The pre-commit guard refuses while the
/// destination still holds the previous contents; an unchanged staging
/// entry still proceeds.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn pre_commit_refusal_refuses_a_replaced_staging_entry() {
    let f = Fixture::new("staging-replaced");
    let dir = cap_std::fs::Dir::open_ambient_dir(f.0.join("root"), cap_std::ambient_authority()).unwrap();
    let staging = Path::new("out.figcraft.tmp-figcraft-test");
    let dest = Path::new("out.figcraft");
    std::fs::write(f.0.join("root/out.figcraft"), b"original destination").unwrap();
    std::fs::write(f.0.join("root").join(staging), b"staged bytes").unwrap();
    let staged = dir.open(staging).unwrap();
    let staged_meta = staged.metadata().ok();
    let staged_id = super::file_identity(&staged).expect("the staged handle has an identity");
    drop(staged);
    let no_backup: Option<PathBuf> = None;
    let no_dest: super::BackedDest = None;
    assert!(
        super::pre_commit_refusal(&dir, dest.as_os_str(), staging, &staged_meta, Some(&staged_id), false, &no_backup, &no_dest, true).is_none(),
        "an unchanged staging file may commit"
    );
    // Another writer replaces the staging name before the rename.
    std::fs::remove_file(f.0.join("root").join(staging)).unwrap();
    std::fs::write(f.0.join("root").join(staging), b"another writer's entry").unwrap();
    let e = super::pre_commit_refusal(&dir, dest.as_os_str(), staging, &staged_meta, Some(&staged_id), false, &no_backup, &no_dest, true)
        .expect("a replaced staging entry must refuse the replacing commit");
    assert!(e.to_string().contains("staged file changed"), "{e}");
    assert_eq!(std::fs::read(f.0.join("root/out.figcraft")).unwrap(), b"original destination");
}

/// Regression for the changed mismatch handling: when the committed entry
/// is not the staged file, the recovery backup is kept and named in the
/// error (and an unbacked mismatch says no backup was possible).
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn mismatch_after_commit_keeps_and_names_the_recovery_backup() {
    let bak = PathBuf::from("out.figcraft.bak-figcraft-7-3");
    let with_backup = super::mismatch_after_commit_error(&Some(bak.clone()));
    assert_eq!(with_backup.kind(), std::io::ErrorKind::PermissionDenied);
    let shown = with_backup.to_string();
    assert!(shown.contains("previous file is kept at") && shown.contains("out.figcraft.bak-figcraft-7-3"), "{shown}");
    let unbacked = super::mismatch_after_commit_error(&None).to_string();
    assert!(unbacked.contains("(no backup was possible)"), "{unbacked}");
}

/// Regression for the link-at-the-staging-name hole: a replacing rename moves
/// the entry itself, so a relative symbolic link to the staged file (moved to a
/// sibling name) left at the staging name is NOT the staged file — neither the
/// pre-commit guard nor the post-commit verification may follow it.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_link_at_the_staging_name_is_not_the_staged_file() {
    let f = Fixture::new("staging-link");
    let dir = cap_std::fs::Dir::open_ambient_dir(f.0.join("root"), cap_std::ambient_authority()).unwrap();
    let staging = Path::new("out.figcraft.tmp-figcraft-test");
    let dest = Path::new("out.figcraft");
    std::fs::write(f.0.join("root/out.figcraft"), b"original destination").unwrap();
    std::fs::write(f.0.join("root").join(staging), b"staged bytes").unwrap();
    let staged = dir.open(staging).unwrap();
    let staged_meta = staged.metadata().ok();
    let staged_id = super::file_identity(&staged).expect("the staged handle has an identity");
    drop(staged);
    let no_backup: Option<PathBuf> = None;
    let no_dest: super::BackedDest = None;
    assert_eq!(super::dest_is_staged(&dir, staging, &staged_meta, Some(&staged_id)), Some(true), "the staged file itself still verifies");
    // Another writer moves the staged file to a sibling name and leaves a
    // relative link to it at the staging name: the rename would publish the
    // link, and the link's target is still the staged bytes.
    std::fs::rename(f.0.join("root").join(staging), f.0.join("root/elsewhere")).unwrap();
    if !symlink_file(Path::new("elsewhere"), &f.0.join("root").join(staging)) {
        eprintln!("skipped: symbolic links are not available here");
        return;
    }
    assert_eq!(
        super::dest_is_staged(&dir, staging, &staged_meta, Some(&staged_id)),
        Some(false),
        "a link at the staging name is not the staged file, though it points at it"
    );
    let e = super::pre_commit_refusal(&dir, dest.as_os_str(), staging, &staged_meta, Some(&staged_id), false, &no_backup, &no_dest, true)
        .expect("a link at the staging name must refuse the replacing commit");
    assert!(e.to_string().contains("staged file changed"), "{e}");
    // The same for the destination check after a commit: a link left at the
    // destination name is not the file that was written.
    std::fs::remove_file(f.0.join("root/out.figcraft")).unwrap();
    assert!(symlink_file(Path::new("elsewhere"), &f.0.join("root/out.figcraft")), "the destination link is created");
    assert_eq!(super::dest_is_staged(&dir, dest, &staged_meta, Some(&staged_id)), Some(false), "a link at the destination is not the committed file");
    assert_eq!(std::fs::read(f.0.join("root/elsewhere")).unwrap(), b"staged bytes");
}

/// Regression for the cleanup guarantee: the staging name is removed only while
/// it is confirmed to still be the staged file. An entry that cannot be
/// identified at all (no metadata identity to compare, and an open that fails —
/// here a file no account may read) is left in place, never deleted.
#[cfg(all(unix, not(target_arch = "wasm32")))]
#[test]
fn cleanup_leaves_an_unidentified_staging_replacement_in_place() {
    use std::os::unix::fs::PermissionsExt as _;
    let f = Fixture::new("cleanup-unidentified");
    let dir = cap_std::fs::Dir::open_ambient_dir(f.0.join("root"), cap_std::ambient_authority()).unwrap();
    let staging = Path::new("out.figcraft.tmp-figcraft-test");
    let replacement = f.0.join("root").join(staging);
    std::fs::write(&replacement, b"another writer's entry").unwrap();
    std::fs::set_permissions(&replacement, std::fs::Permissions::from_mode(0o000)).unwrap();
    // Our own staged file, whose identity no longer matches anything on disk.
    std::fs::write(f.0.join("root/ours"), b"staged bytes").unwrap();
    let ours = dir.open("ours").unwrap();
    let our_id = super::file_identity(&ours).expect("the staged handle has an identity");
    drop(ours);
    std::fs::remove_file(f.0.join("root/ours")).unwrap();
    // No metadata identity (the staged metadata is unknown), so the check can
    // only answer through the open, which fails for the unreadable entry.
    let no_meta: Option<cap_std::fs::Metadata> = None;
    assert_ne!(
        super::dest_is_staged(&dir, staging, &no_meta, Some(&our_id)),
        Some(true),
        "an entry that cannot be looked at is never confirmed as ours"
    );
    super::remove_staged_if_ours(&dir, staging, &no_meta, Some(&our_id));
    assert!(std::fs::symlink_metadata(&replacement).is_ok(), "the unidentifiable replacement survives the cleanup");
    let _ = std::fs::set_permissions(&replacement, std::fs::Permissions::from_mode(0o600));

    // A staging name that still is the staged file is removed, as before.
    let f2 = Fixture::new("cleanup-ours");
    let dir2 = cap_std::fs::Dir::open_ambient_dir(f2.0.join("root"), cap_std::ambient_authority()).unwrap();
    std::fs::write(f2.0.join("root").join(staging), b"staged bytes").unwrap();
    let staged = dir2.open(staging).unwrap();
    let meta = staged.metadata().ok();
    let id = super::file_identity(&staged).expect("the staged handle has an identity");
    drop(staged);
    super::remove_staged_if_ours(&dir2, staging, &meta, Some(&id));
    assert!(std::fs::symlink_metadata(f2.0.join("root").join(staging)).is_err(), "the staged file itself is removed");
}

/// Cleanup leaves a replacement folder in place even when that folder is empty:
/// an empty folder is what a name-based removal would delete, so this is the
/// case that tells the recorded identity apart from the name. (The existing
/// replacement test makes the folder non-empty, which `rmdir` refuses anyway.)
#[cfg(unix)]
#[test]
fn cleanup_leaves_an_empty_replacement_folder_in_place() {
    let f = Fixture::new("cleanup-empty-replacement");
    let roots = Arc::new(f.rw());
    let root_dir = roots.write_dirs[0].try_clone().unwrap();
    let root = roots.write[0].clone();
    let (parent, created) = super::ensure_parent_anchored(&root_dir, &root, Path::new("a/b")).unwrap();
    drop(parent);
    std::fs::remove_dir(f.p("root/a/b")).unwrap();
    std::fs::create_dir(f.p("root/a/b")).unwrap();
    super::remove_created(created);
    assert!(Path::new(&f.p("root/a/b")).is_dir(), "the empty replacement folder is left in place");
}

/// A folder this write created is recorded only when the created name is still
/// a real folder: a link put at that name (which `open_dir` would follow) is
/// refused instead of recording its target as this write's creation.
#[cfg(all(unix, not(target_arch = "wasm32")))]
#[test]
fn a_created_folder_name_that_is_a_link_is_not_recorded() {
    let f = Fixture::new("created-link");
    let dir = cap_std::fs::Dir::open_ambient_dir(f.0.join("root"), cap_std::ambient_authority()).unwrap();
    std::fs::create_dir(f.0.join("root/real")).unwrap();
    super::open_created_dir(&dir, std::ffi::OsStr::new("real")).expect("a real folder opens");
    let missing = super::open_created_dir(&dir, std::ffi::OsStr::new("absent")).expect_err("a missing name stays NotFound");
    assert_eq!(missing.kind(), std::io::ErrorKind::NotFound, "the caller recreates a vanished folder");
    if !symlink_dir(&f.0.join("root/sub"), &f.0.join("root/link")) {
        eprintln!("skipped: symbolic links are not available here");
        return;
    }
    let err = super::open_created_dir(&dir, std::ffi::OsStr::new("link")).expect_err("a link is not the folder this call created");
    assert!(err.to_string().contains("not a folder"), "{err}");
}

/// A copied recovery backup keeps the source's own permissions — the whole
/// mode, not only the read-only bit — so a private destination is never
/// exposed through its backup.
#[cfg(all(unix, not(target_arch = "wasm32")))]
#[test]
fn a_copied_recovery_backup_keeps_the_sources_permissions() {
    use std::os::unix::fs::PermissionsExt as _;
    let f = Fixture::new("copy-backup-mode");
    let dir = cap_std::fs::Dir::open_ambient_dir(f.0.join("root"), cap_std::ambient_authority()).unwrap();
    for mode in [0o600, 0o640, 0o400, 0o644] {
        let src = f.0.join("root/src.bin");
        let _ = std::fs::remove_file(&src);
        std::fs::write(&src, b"private bytes").unwrap();
        std::fs::set_permissions(&src, std::fs::Permissions::from_mode(mode)).unwrap();
        let bak = PathBuf::from(format!("src.bin.bak-figcraft-{mode:o}"));
        super::copy_backup(&dir, Path::new("src.bin"), &bak).expect("the backup is copied");
        let meta = std::fs::metadata(f.0.join("root").join(&bak)).unwrap();
        assert_eq!(meta.permissions().mode() & 0o7777, mode, "the backup has the source's own mode ({mode:o})");
        assert_eq!(std::fs::read(f.0.join("root").join(&bak)).unwrap(), b"private bytes");
        assert_eq!(meta.permissions().mode() & !mode & 0o077, 0, "no group or other access the source does not grant ({mode:o})");
    }
}

/// The check before an anchored creation cannot close the window before the
/// operation it guards — a retained folder handle follows its folder when it is
/// renamed (gap 46). The bytes it stages in that window are rolled back through
/// the same handle, so the moved folder is left exactly as it was: no staging
/// file and nothing published.
#[cfg(unix)]
#[test]
fn a_parent_moved_before_staging_keeps_the_moved_folder_untouched() {
    let f = Fixture::new("moved-staging");
    let roots = Arc::new(f.rw());
    let target = f.p("root/sub/out.figcraft");
    let moved = f.0.join("moved-root");
    let (from, to) = (roots.write[0].clone(), moved.clone());
    super::arm_after_check(move || {
        std::fs::rename(from, to).expect("the root is moved inside the check-to-write window");
    });
    confined(Some(&roots), || {
        let e = super::write(&target, b"new bytes").expect_err("a folder moved mid-write refuses the write");
        assert!(e.to_string().contains("changed while it was being written"), "{e}");
    });
    assert!(moved.join("sub").is_dir(), "the moved folder is still there");
    let leftovers: Vec<_> = std::fs::read_dir(moved.join("sub")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert!(leftovers.is_empty(), "the moved folder holds no staging file: {leftovers:?}");
    assert!(!moved.join("sub/out.figcraft").exists(), "nothing was published in the moved folder");
}

/// The same window for folder creation: a folder created in a parent that moved
/// inside the window is removed again through its retained handle, so the moved
/// folder keeps no folder this write created.
#[cfg(unix)]
#[test]
fn a_parent_moved_before_creating_a_folder_keeps_the_moved_folder_untouched() {
    let f = Fixture::new("moved-mkdir");
    let roots = Arc::new(f.rw());
    let target = f.p("root/fresh/out.figcraft");
    let moved = f.0.join("moved-root");
    let (from, to) = (roots.write[0].clone(), moved.clone());
    super::arm_after_check(move || {
        std::fs::rename(from, to).expect("the root is moved inside the check-to-create window");
    });
    confined(Some(&roots), || {
        let e = super::write(&target, b"new bytes").expect_err("a folder moved mid-create refuses the write");
        assert!(e.to_string().contains("changed while it was being created"), "{e}");
    });
    assert!(moved.is_dir(), "the moved folder is still there");
    let mut leftovers: Vec<_> = std::fs::read_dir(&moved).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    leftovers.sort();
    assert_eq!(leftovers, vec!["in.txt".to_string(), "sub".to_string()], "the moved folder holds only what it held before: {leftovers:?}");
}

/// A commit whose published entry is no longer the staged file (another writer
/// published between the rename and its verification) keeps the recovery copy
/// on disk and names it in the error: the previous file is not lost, and the
/// newer export stays.
#[cfg(unix)]
#[test]
fn a_commit_whose_entry_is_not_the_staged_file_keeps_the_backup_on_disk() {
    let f = Fixture::new("commit-mismatch");
    let roots = Arc::new(f.rw());
    let target = f.p("root/in.txt");
    let dir = f.0.join("root");
    super::arm_after_commit(move || {
        std::fs::remove_file(dir.join("in.txt")).expect("the committed name is removed inside the commit window");
        std::fs::write(dir.join("in.txt"), b"another writer's export").expect("another export takes the name");
    });
    confined(Some(&roots), || {
        let e = super::write(&target, b"our bytes").expect_err("a destination that is not our staged file is not reported as success");
        let shown = e.to_string();
        assert!(shown.contains("the previous file is kept at"), "{shown}");
        assert!(shown.contains(".bak-figcraft"), "the error names the recovery copy: {shown}");
    });
    let backups: Vec<_> = std::fs::read_dir(f.0.join("root"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().contains(".bak-figcraft")))
        .collect();
    assert_eq!(backups.len(), 1, "exactly one recovery copy is kept: {backups:?}");
    assert_eq!(std::fs::read(&backups[0]).unwrap(), b"in", "the recovery copy holds the previous file's bytes");
    assert_eq!(std::fs::read(&target).unwrap(), b"another writer's export", "the newer export stays in place");
}
