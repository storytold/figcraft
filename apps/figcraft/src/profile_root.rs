//! FigCraft-specific nightly profile isolation spec for `craft-nightly`.

use std::ffi::OsString;
use std::path::PathBuf;

use craft_nightly::AppProfileSpec;

pub const APP_ID: &str = "figcraft";
pub const DISPLAY_NAME: &str = "FigCraft";
pub const STABLE_DIR_NAMES: &[&str] = &["FigCraft", "figcraft"];
pub const STABLE_PACKAGE_ID: &str = "ai.storyteller.figcraft";
pub const NIGHTLY_PACKAGE_ID: &str = "ai.storyteller.figcraft.nightly";
pub const FORBIDDEN_ENV_VARS: &[&str] = &["FIGCRAFT_CONFIG_DIR"];
/// The portable marker FigCraft already uses (`craft_settings::Portable::DEFAULT`): a `portable`
/// file beside the executable keeps settings in `config/` beside it.
pub const PORTABLE_MARKERS: &[&str] = &["portable"];
pub const FOLDER_ONLY_ENTRIES: &[&str] = &["Recovery", "Plugins", "Fonts", "logs", ACCOUNTS];
/// The folder in a Nightly's profile that keeps its list of suite accounts (its teams' accounts,
/// `team_keys.rs`), where the stable app uses the suite's own folder.
pub const ACCOUNTS: &str = "Accounts";
/// The FigCraft executables a portable copy holds beside its marker.
const PORTABLE_EXES: &[&str] = &["figcraft.exe", "figcraft", "FigCraft.app"];

/// The portable FigCraft copy that profile root `root` would lie in: the folder itself or an
/// ancestor, as given or as its existing part resolves, holding the `portable` marker beside a
/// FigCraft executable. `craft-nightly` only looks beside the running Nightly, so a root pointed
/// into a stable portable copy (its settings folder) is caught here. A marker with no FigCraft
/// beside it is someone else's file and doesn't count.
pub fn portable_copy_around(root: &std::path::Path) -> Option<PathBuf> {
    let copy =
        |dir: &std::path::Path| PORTABLE_MARKERS.iter().any(|m| dir.join(m).is_file()) && PORTABLE_EXES.iter().any(|exe| dir.join(exe).exists());
    let resolved = root.ancestors().find_map(|a| std::fs::canonicalize(a).ok());
    root.ancestors().chain(resolved.iter().flat_map(|r| r.ancestors())).find(|d| copy(d)).map(std::path::Path::to_path_buf)
}

/// The Linux wrapper's record of an XDG base it overrode (`FIGCRAFT_STABLE_XDG_CONFIG_HOME`, ...).
#[cfg(all(unix, not(target_os = "macos")))]
const STABLE_XDG_KEY_PREFIX: &str = "FIGCRAFT_STABLE_";

pub fn spec() -> AppProfileSpec {
    spec_with(|key| std::env::var_os(key))
}

pub fn spec_with(env: impl Fn(&str) -> Option<OsString>) -> AppProfileSpec {
    AppProfileSpec {
        app_id: APP_ID,
        display_name: DISPLAY_NAME,
        stable_dir_names: STABLE_DIR_NAMES,
        stable_package_id: STABLE_PACKAGE_ID,
        nightly_package_id: NIGHTLY_PACKAGE_ID,
        profile_root_env: None,
        forbidden_env_vars: FORBIDDEN_ENV_VARS,
        portable_markers: PORTABLE_MARKERS,
        folder_only_entries: FOLDER_ONLY_ENTRIES,
        extra_forbidden_roots: extra_forbidden_roots(&env),
    }
}

#[cfg(any(unix, target_os = "windows"))]
fn non_empty_abs(env: &impl Fn(&str) -> Option<OsString>, key: &str) -> Option<PathBuf> {
    let value = env(key)?;
    if value.is_empty() {
        return None;
    }
    let path = PathBuf::from(value);
    path.is_absolute().then_some(path)
}

fn extra_forbidden_roots(env: &impl Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        let mut roots = Vec::new();
        // The MSI's per-user folder (figcraft.wxs installs under ArtCraft).
        if let Some(local) = non_empty_abs(env, "LOCALAPPDATA") {
            roots.push(local.join("Programs").join("ArtCraft").join("FigCraft"));
        }
        for key in ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(base) = non_empty_abs(env, key) {
                roots.push(base.join("ArtCraft").join("FigCraft"));
            }
        }
        roots
    }

    #[cfg(target_os = "macos")]
    {
        let mut roots = vec![PathBuf::from("/Applications/FigCraft.app")];
        if let Some(home) = non_empty_abs(env, "HOME") {
            let library = home.join("Library");
            roots.push(library.join("Preferences/ai.storyteller.figcraft.plist"));
            roots.push(library.join("Saved Application State/ai.storyteller.figcraft.savedState"));
            roots.push(home.join("Applications/FigCraft.app"));
        }
        roots
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let mut roots = vec![PathBuf::from("/usr/bin/figcraft"), PathBuf::from("/usr/local/bin/figcraft"), PathBuf::from("/opt/figcraft")];
        // The Linux wrapper (`packaging/linux/nightly-launch.sh`) points XDG_CONFIG_HOME and
        // XDG_DATA_HOME at per-channel folders and passes the bases in effect before that override
        // as STABLE_XDG_KEY_PREFIX + key, so the stable folders under them stay fenced.
        for key in ["XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME", "XDG_STATE_HOME"] {
            let stable_key = format!("{STABLE_XDG_KEY_PREFIX}{key}");
            if let Some(base) = non_empty_abs(env, &stable_key) {
                for name in STABLE_DIR_NAMES {
                    roots.push(base.join(name));
                }
            }
        }
        // The stable Flatpak keeps its data in its own per-app folder.
        if let Some(home) = non_empty_abs(env, "HOME") {
            roots.push(home.join(".var/app").join(STABLE_PACKAGE_ID));
        }
        roots
    }

    #[cfg(not(any(unix, target_os = "windows")))]
    {
        let _ = env;
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::ffi::OsString;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    use craft_nightly::{ProfileError, validate_and_prepare_root};

    use super::{
        APP_ID, DISPLAY_NAME, FOLDER_ONLY_ENTRIES, FORBIDDEN_ENV_VARS, NIGHTLY_PACKAGE_ID, PORTABLE_MARKERS, STABLE_DIR_NAMES, STABLE_PACKAGE_ID,
        spec, spec_with,
    };

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let root = loop {
                let candidate = std::env::temp_dir().join(format!(
                    "figcraft-profile-spec-{label}-{}-{}",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                ));
                match std::fs::create_dir(&candidate) {
                    Ok(()) => break std::fs::canonicalize(candidate).unwrap(),
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(error) => panic!("cannot create temp dir: {error}"),
                }
            };
            Self(root)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn spec_preserves_figcraft_isolation_policy() {
        let isolated = spec_with(|_| None);
        assert_eq!(isolated.app_id, APP_ID);
        assert_eq!(isolated.display_name, DISPLAY_NAME);
        assert_eq!(isolated.stable_dir_names, STABLE_DIR_NAMES);
        assert_eq!(isolated.stable_package_id, STABLE_PACKAGE_ID);
        assert_eq!(isolated.nightly_package_id, NIGHTLY_PACKAGE_ID);
        assert_eq!(isolated.profile_root_env, None);
        assert_eq!(isolated.forbidden_env_vars, FORBIDDEN_ENV_VARS);
        assert_eq!(isolated.portable_markers, PORTABLE_MARKERS);
        assert_eq!(isolated.folder_only_entries, FOLDER_ONLY_ENTRIES);
        assert_eq!(spec().app_id, APP_ID);
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn linux_extra_forbidden_roots_preserve_wrapper_stable_xdg_and_flatpak_fences() {
        let env: BTreeMap<&str, OsString> = [
            ("HOME", "/home/tester".into()),
            ("FIGCRAFT_STABLE_XDG_CONFIG_HOME", "/stable/config".into()),
            ("FIGCRAFT_STABLE_XDG_DATA_HOME", "/stable/data".into()),
            ("FIGCRAFT_STABLE_XDG_CACHE_HOME", "".into()),
            ("FIGCRAFT_STABLE_XDG_STATE_HOME", "relative/state".into()),
        ]
        .into_iter()
        .collect();
        let spec = spec_with(|k| env.get(k).cloned());
        for expected in [
            "/usr/bin/figcraft",
            "/usr/local/bin/figcraft",
            "/opt/figcraft",
            "/stable/config/FigCraft",
            "/stable/config/figcraft",
            "/stable/data/FigCraft",
            "/stable/data/figcraft",
            "/home/tester/.var/app/ai.storyteller.figcraft",
        ] {
            assert!(spec.extra_forbidden_roots.contains(&PathBuf::from(expected)), "missing {expected}");
        }
        assert!(!spec.extra_forbidden_roots.contains(&PathBuf::from("relative/state/FigCraft")));
        assert!(!spec.extra_forbidden_roots.contains(&PathBuf::from("FigCraft")));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_extra_forbidden_roots_preserve_stable_bundle_and_library_fences() {
        let env: BTreeMap<&str, OsString> = [("HOME", "/Users/tester".into())].into_iter().collect();
        let spec = spec_with(|k| env.get(k).cloned());
        for expected in [
            "/Applications/FigCraft.app",
            "/Users/tester/Applications/FigCraft.app",
            "/Users/tester/Library/Preferences/ai.storyteller.figcraft.plist",
            "/Users/tester/Library/Saved Application State/ai.storyteller.figcraft.savedState",
        ] {
            assert!(spec.extra_forbidden_roots.contains(&PathBuf::from(expected)), "missing {expected}");
        }
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_extra_forbidden_roots_preserve_msi_install_fences() {
        let env: BTreeMap<&str, OsString> = [
            ("LOCALAPPDATA", r"C:\Users\tester\AppData\Local".into()),
            ("ProgramW6432", r"C:\Program Files".into()),
            ("ProgramFiles", r"C:\Program Files".into()),
            ("ProgramFiles(x86)", r"C:\Program Files (x86)".into()),
        ]
        .into_iter()
        .collect();
        let spec = spec_with(|k| env.get(k).cloned());
        for expected in [
            r"C:\Users\tester\AppData\Local\Programs\ArtCraft\FigCraft",
            r"C:\Program Files\ArtCraft\FigCraft",
            r"C:\Program Files (x86)\ArtCraft\FigCraft",
        ] {
            assert!(spec.extra_forbidden_roots.contains(&PathBuf::from(expected)), "missing {expected}");
        }
    }

    #[test]
    fn a_non_directory_profile_root_stops_figcraft_startup() {
        let tmp = TempDir::new("invalid-root");
        let invalid = tmp.0.join("not-a-directory");
        std::fs::write(&invalid, b"ordinary file").unwrap();
        let argv = [
            OsString::from("--launch-profile"),
            OsString::from(craft_nightly::NIGHTLY_V1_CONTRACT),
            OsString::from("--profile-root"),
            invalid.into_os_string(),
        ];
        assert!(crate::launch_profile::prepare(crate::build_flavor::BuildFlavor::NightlyV1, argv).is_err());
        assert!(craft_nightly::current().is_none(), "a failed launch must not install any profile");
    }

    fn nightly_args(root: &std::path::Path) -> [OsString; 5] {
        [
            OsString::from("--launch-profile"),
            OsString::from(craft_nightly::NIGHTLY_V1_CONTRACT),
            OsString::from("--profile-root"),
            root.as_os_str().to_os_string(),
            OsString::from("--"),
        ]
    }

    // A portable stable copy, and its settings folder, can't be a Nightly's profile: refused before
    // anything is made there, and no profile is installed.
    #[test]
    fn a_portable_copy_and_its_config_folder_are_refused_before_any_probe() {
        let tmp = TempDir::new("portable-copy");
        let copy = tmp.0.join("FigCraft Portable");
        std::fs::create_dir_all(copy.join("config")).unwrap();
        std::fs::write(copy.join("portable"), b"stable portable marker").unwrap();
        std::fs::write(copy.join("figcraft.exe"), b"stable portable copy, never run").unwrap();
        for root in [copy.join("config"), copy.join("config").join("nightly"), copy.clone()] {
            let refused = crate::launch_profile::prepare(crate::build_flavor::BuildFlavor::NightlyV1, nightly_args(&root));
            assert!(matches!(&refused, Err(ProfileError::ForbiddenRootOverlap { .. })), "{root:?}: {refused:?}");
        }
        assert!(!copy.join("config").join("nightly").exists(), "nothing is made inside the copy");
        assert!(craft_nightly::current().is_none(), "a refused launch installs no profile");
    }

    // A `portable` file with no FigCraft beside it is someone else's: it doesn't make a folder a copy.
    #[test]
    fn a_marker_that_no_figcraft_copy_sits_beside_is_someone_elses_file() {
        let tmp = TempDir::new("foreign-marker");
        std::fs::write(tmp.0.join("portable"), b"another program's file").unwrap();
        assert_eq!(super::portable_copy_around(&tmp.0.join("nightly")), None);
        std::fs::write(tmp.0.join("figcraft"), b"now a FigCraft copy").unwrap();
        assert_eq!(super::portable_copy_around(&tmp.0.join("nightly")), Some(tmp.0.clone()));
    }

    #[test]
    fn a_leftover_write_probe_does_not_block_a_writable_profile() {
        let tmp = TempDir::new("leftover-probe");
        let spec = spec_with(|_| None);
        let profile = validate_and_prepare_root(&tmp.0.join("profile"), &spec).unwrap();
        let previous = profile.join("nightly-write-probe");
        std::fs::write(&previous, b"left by a previous run").unwrap();
        assert_eq!(validate_and_prepare_root(&profile, &spec).unwrap(), profile);
        assert_eq!(validate_and_prepare_root(&profile, &spec).unwrap(), profile);
        assert_eq!(std::fs::read(&previous).unwrap(), b"left by a previous run");
        assert_eq!(std::fs::read_dir(&profile).unwrap().count(), 1);
    }

    #[test]
    fn nightly_profile_reopens_with_saved_preferences_and_session_state() {
        use std::sync::{Arc, Mutex};

        let tmp = TempDir::new("saved-state");
        let original = tmp.0.join("private-profile");
        let spec = spec_with(|_| None);
        let prepared = validate_and_prepare_root(&original, &spec).unwrap();

        let prefs = figcraft_engine::Prefs { user_name: "Nightly user".into(), ..Default::default() };
        crate::services::write_prefs(&prepared, &prefs).unwrap();
        let session = crate::nightly_session::Session::begin(Some(&prepared), "0.18.1", None).unwrap().unwrap();
        assert!(!session.previous_unclean());
        session.complete().unwrap();
        for name in FOLDER_ONLY_ENTRIES {
            std::fs::create_dir(prepared.join(name)).unwrap();
        }
        // The next launch selects exactly the same root and loads the saved preferences.
        let reopened = validate_and_prepare_root(&original, &spec).unwrap();
        assert_eq!(reopened, prepared);
        let loaded = crate::services::Desktop::load_from(Some(reopened.clone()), Arc::new(Mutex::new(None)));
        assert_eq!(loaded.prefs.unwrap().user_name, "Nightly user");
        let next = crate::nightly_session::Session::begin(Some(&reopened), "0.18.2", None).unwrap().unwrap();
        assert!(!next.previous_unclean());
        next.complete().unwrap();
    }

    #[test]
    fn profile_root_validation_enforces_folder_only_entries_and_extra_forbidden_roots() {
        let tmp = TempDir::new("validate");
        let forbidden = tmp.0.join("stable-install");
        let profile = tmp.0.join("nightly-profile");
        let mut spec = spec_with(|_| None);
        spec.extra_forbidden_roots.push(forbidden.clone());

        assert!(matches!(validate_and_prepare_root(&forbidden, &spec), Err(ProfileError::ForbiddenRootOverlap { .. })));

        let prepared = validate_and_prepare_root(&profile, &spec).unwrap();
        assert_eq!(prepared, profile);

        for name in ["state.json", "nightly-session.lock", "nightly-session.json"] {
            std::fs::write(profile.join(name), b"saved profile data").unwrap();
        }
        for name in FOLDER_ONLY_ENTRIES {
            std::fs::create_dir(profile.join(name)).unwrap();
        }
        assert_eq!(validate_and_prepare_root(&profile, &spec).unwrap(), profile);

        for name in FOLDER_ONLY_ENTRIES {
            let path = profile.join(name);
            std::fs::remove_dir(&path).unwrap();
            std::fs::write(&path, b"not a directory").unwrap();
            assert!(matches!(validate_and_prepare_root(&profile, &spec), Err(ProfileError::ExpectedDirectoryEntry(_))));
            std::fs::remove_file(&path).unwrap();
            std::fs::create_dir(&path).unwrap();
        }
    }
}
