//! The message for a file the Flatpak can't see names folders it can see (#3824).

use crate::services::sandbox_unreadable;

#[test]
fn the_folders_a_hidden_file_can_be_moved_to_are_the_ones_the_flatpak_grants() {
    let message = sandbox_unreadable("a.png");
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/linux/flatpak");
    let manifests: Vec<_> =
        std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "yml")).collect();
    assert!(!manifests.is_empty(), "no Flatpak manifests in {}", dir.display());
    for (folder, grant) in [("Pictures", "xdg-pictures"), ("Documents", "xdg-documents"), ("Downloads", "xdg-download")] {
        assert!(message.contains(folder), "the message names {folder}: {message}");
        for m in &manifests {
            let text = std::fs::read_to_string(m).unwrap();
            assert!(text.lines().any(|l| l.trim() == format!("- --filesystem={grant}")), "{} grants {grant}", m.display());
        }
    }
}
