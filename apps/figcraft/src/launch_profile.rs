//! Nightly-v1 profile bootstrap backed by `craft-nightly`. Selected before logging, updates,
//! fonts or saved state. Direct launches of a nightly build self-isolate into
//! `craft_nightly::canonical_profile_root("figcraft")`; explicit `--launch-profile nightly-v1
//! --profile-root <dir>` overrides it. Stable launches retain their original arguments and
//! directory policy.

use std::ffi::OsString;

use craft_nightly::StartupOptions;
pub use craft_nightly::{Launch, Profile, ProfileError};

static STABLE: Profile = Profile::Stable;

pub fn current() -> &'static Profile {
    craft_nightly::current().unwrap_or(&STABLE)
}

pub fn prepare(flavor: crate::build_flavor::BuildFlavor, args: impl IntoIterator<Item = OsString>) -> Result<Launch, ProfileError> {
    let spec = crate::profile_root::spec();
    let args: Vec<OsString> = args.into_iter().collect();
    let options = StartupOptions::new();
    // Refused before `prepare_launch` makes the root: a portable stable copy's folders stay untouched.
    let parsed = craft_nightly::parse_startup(flavor, &spec, args.clone(), &options)?;
    if let (false, Profile::NightlyV1(root)) = (parsed.is_version_query(), &parsed.profile)
        && let Some(copy) = crate::profile_root::portable_copy_around(root)
    {
        return Err(ProfileError::ForbiddenRootOverlap { profile_root: root.clone(), forbidden_root: copy });
    }
    craft_nightly::prepare_launch(flavor, &spec, args, &options)
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::path::PathBuf;

    use craft_nightly::{NIGHTLY_V1_CONTRACT, StartupOptions, canonical_profile_root, parse_startup};

    use super::{Profile, ProfileError, current, prepare};
    use crate::build_flavor::BuildFlavor;
    use crate::profile_root;

    fn args(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    fn absolute() -> &'static str {
        if cfg!(windows) { r"C:\NightlyData\profiles\figcraft" } else { "/nightly-data/profiles/figcraft" }
    }

    #[test]
    fn direct_nightly_launch_self_isolates_to_canonical_profile_root_and_preserves_args() {
        let spec = profile_root::spec_with(|_| None);
        let expected = canonical_profile_root(profile_root::APP_ID).unwrap();
        let launch = parse_startup(BuildFlavor::NightlyV1, &spec, args(&["a.figcraft", "b.figcraft"]), &StartupOptions::new()).unwrap();
        assert_eq!(launch.profile, Profile::NightlyV1(expected));
        assert!(launch.profile.is_nightly());
        assert_eq!(launch.passthrough_args, args(&["a.figcraft", "b.figcraft"]));
        assert!(!launch.is_version_query());
    }

    #[test]
    fn explicit_nightly_flags_override_canonical_root_and_preserve_file_names() {
        let spec = profile_root::spec_with(|_| None);
        let argv =
            args(&["--launch-profile", NIGHTLY_V1_CONTRACT, "--profile-root", absolute(), "--", "--profile-root", "image with spaces.figcraft"]);
        let launch = parse_startup(BuildFlavor::NightlyV1, &spec, argv, &StartupOptions::new()).unwrap();
        assert_eq!(launch.profile, Profile::NightlyV1(PathBuf::from(absolute())));
        assert_eq!(launch.passthrough_args, args(&["--profile-root", "image with spaces.figcraft"]));
    }

    #[test]
    fn stable_build_keeps_arguments_and_refuses_nightly_flags() {
        let spec = profile_root::spec_with(|_| None);
        for argv in [args(&[]), args(&["--control", "8765", "a.figcraft"]), args(&["--", "--launch-profile", "file.figcraft"])] {
            let launch = parse_startup(BuildFlavor::Stable, &spec, argv.clone(), &StartupOptions::new()).unwrap();
            assert_eq!(launch.profile, Profile::Stable);
            assert_eq!(launch.passthrough_args, argv);
        }
        let nightly = args(&["--launch-profile", NIGHTLY_V1_CONTRACT, "--profile-root", absolute(), "--"]);
        assert!(matches!(parse_startup(BuildFlavor::Stable, &spec, nightly, &StartupOptions::new()), Err(ProfileError::NightlyFlagsInStableBuild)));
    }

    #[test]
    fn missing_duplicate_unsupported_and_misplaced_profile_flags_are_refused() {
        let spec = profile_root::spec_with(|_| None);
        for argv in [
            args(&["--launch-profile", NIGHTLY_V1_CONTRACT]),
            args(&["--profile-root", absolute()]),
            args(&["--launch-profile", "future-v2", "--profile-root", absolute(), "--"]),
            args(&["--launch-profile", NIGHTLY_V1_CONTRACT, "--launch-profile", NIGHTLY_V1_CONTRACT, "--profile-root", absolute(), "--"]),
            args(&["--launch-profile", NIGHTLY_V1_CONTRACT, "--profile-root", absolute(), "--profile-root", absolute(), "--"]),
            args(&["--launch-profile", NIGHTLY_V1_CONTRACT, "--profile-root", "", "--"]),
            args(&["a.figcraft", "--launch-profile", NIGHTLY_V1_CONTRACT, "--profile-root", absolute()]),
        ] {
            assert!(parse_startup(BuildFlavor::NightlyV1, &spec, argv, &StartupOptions::new()).is_err());
        }
    }

    #[test]
    fn version_queries_are_recognized_for_direct_and_launcher_invocations() {
        let spec = profile_root::spec_with(|_| None);
        for argv in [
            args(&["--version"]),
            args(&["-V"]),
            args(&["--launch-profile", NIGHTLY_V1_CONTRACT, "--profile-root", absolute(), "--version"]),
            args(&["--launch-profile", NIGHTLY_V1_CONTRACT, "--profile-root", absolute(), "-V"]),
            args(&["--profile-root", absolute(), "--launch-profile", NIGHTLY_V1_CONTRACT, "--version"]),
        ] {
            let launch = parse_startup(BuildFlavor::NightlyV1, &spec, argv.clone(), &StartupOptions::new()).unwrap();
            assert!(launch.is_version_query(), "{argv:?}");
        }
        // After the launcher's `--`, `--version` is a file name: craft-nightly keeps the separator.
        for argv in [
            args(&[]),
            args(&["--", "--version"]),
            args(&["a.figcraft"]),
            args(&["--launch-profile", NIGHTLY_V1_CONTRACT, "--profile-root", absolute(), "--", "--version"]),
        ] {
            let launch = parse_startup(BuildFlavor::NightlyV1, &spec, argv.clone(), &StartupOptions::new()).unwrap();
            assert!(!launch.is_version_query(), "{argv:?}");
        }
    }

    #[test]
    fn ordinary_file_arguments_do_not_turn_a_launcher_invocation_into_a_version_query() {
        let spec = profile_root::spec_with(|_| None);
        for tail in [&["--version", "drawing.figcraft"][..], &["--", "drawing.figcraft", "notes.figcraft"][..], &["--version", "--"][..]] {
            let mut argv = args(&["--launch-profile", NIGHTLY_V1_CONTRACT, "--profile-root", absolute()]);
            argv.extend(args(tail));
            let parsed = parse_startup(BuildFlavor::NightlyV1, &spec, argv, &StartupOptions::new()).unwrap();
            assert!(!parsed.is_version_query());
        }
    }

    #[test]
    fn current_defaults_to_stable_and_prepare_handles_version_query_without_installing() {
        assert_eq!(current(), &Profile::Stable);
        let version = prepare(BuildFlavor::NightlyV1, args(&["--version"])).unwrap();
        assert!(version.is_version_query());
        assert_eq!(current(), &Profile::Stable);
        let rejected = prepare(BuildFlavor::Stable, args(&["--launch-profile", NIGHTLY_V1_CONTRACT, "--profile-root", absolute(), "--"]));
        assert!(matches!(rejected, Err(ProfileError::NightlyFlagsInStableBuild)));
    }
}
