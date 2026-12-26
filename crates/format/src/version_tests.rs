//! The version history in `.figcraft` files: round trips, files without versions, damaged entries.

use std::io::Write;
use std::sync::Arc;

use figcraft_doc::{Document, NodeKind};

use super::*;

fn png(r: u8) -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([r, 0, 0, 255]));
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

fn zip_of(members: &[(&str, &[u8])]) -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    let mut z = zip::ZipWriter::new(&mut buf);
    for (name, bytes) in members {
        z.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(bytes).unwrap();
    }
    z.finish().unwrap();
    buf.into_inner()
}

fn doc_json(name: &str) -> Vec<u8> {
    serde_json::to_vec(&to_json(&Document::new(name)).unwrap()).unwrap()
}

#[test]
fn roundtrip_with_versions() {
    // The version has an image the current document no longer uses, and vice versa.
    let mut old = Document::new("File");
    let p = old.first_page().unwrap();
    old.create(p, NodeKind::Rectangle, "R", 0.0, 0.0, 10.0, 10.0).unwrap();
    let (old_img, ..) = add_image(&mut old, png(1)).unwrap();
    let mut cur = Document::new("File");
    let (cur_img, ..) = add_image(&mut cur, png(2)).unwrap();
    let versions = vec![Version::new("v1", "First", "with a box", 1_700_000_000, Arc::new(old.clone()))];

    let bytes = save_bytes_with_versions(&cur, None, &versions).unwrap();
    let l = load_bytes_with_versions(&bytes).unwrap();
    assert!(l.issues.is_empty(), "{:?}", l.issues);
    assert_eq!(l.versions.len(), 1);
    let v = &l.versions[0];
    assert_eq!((v.id.as_str(), v.name.as_str(), v.description.as_str(), v.time), ("v1", "First", "with a box", 1_700_000_000));
    let snap = v.document().unwrap();
    assert_eq!(snap.node_count(), old.node_count());
    assert!(snap.images.contains_key(&old_img));
    // Images only the history uses stay out of the document.
    assert!(l.doc.images.contains_key(&cur_img));
    assert!(!l.doc.images.contains_key(&old_img));

    // Saving what was read (not yet parsed) keeps it intact.
    let again = load_bytes_with_versions(&save_bytes_with_versions(&l.doc, None, &l.versions).unwrap()).unwrap();
    assert_eq!(again.versions.len(), 1);
    assert_eq!(again.versions[0].document().unwrap().node_count(), old.node_count());
    assert!(again.versions[0].images().contains_key(&old_img));

    // Readers that ignore versions still open the file.
    let (plain, _) = load_bytes(&bytes).unwrap();
    assert_eq!(plain.node_count(), cur.node_count());
}

#[test]
fn publication_roundtrips_at_the_reader_limits() {
    let doc = Document::new("Edited after publishing");
    let published = Arc::new(Document::new("As published"));
    let versions =
        [Version::new("v1", "Before", "", 1, Arc::new(doc.clone())), Version::new("v2", "Published library", "Kit note", 2, published.clone())];
    let saved = save_bytes_with_versions(&doc, None, &versions).unwrap();
    let loaded = load_bytes_with_versions(&saved).unwrap();
    let limit: u64 = loaded
        .versions
        .iter()
        .map(|v| match &v.snapshot {
            Snapshot::Stored(s) => s.compressed_len(),
            Snapshot::Doc(_) => panic!("expected a stored snapshot"),
        })
        .sum();
    let save = |limits: &version_store::ReadLimits, history: &[Version]| {
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        version_store::write_archive_with_limit(&mut writer, &doc, None, history, &[], None, limits)?;
        Ok::<_, FormatError>(writer.finish().map_err(io_err)?.into_inner())
    };
    for history in [versions.as_slice(), &loaded.versions] {
        // Every member is what the reader unpacks: this file is exactly at the reader's limits.
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(save(&version_store::READ_LIMITS, history).unwrap())).unwrap();
        let unpacked = (0..z.len()).map(|i| z.by_index_raw(i).unwrap().size()).sum();
        let index = z.by_name("versions/index.json").unwrap().size();
        let exact = version_store::ReadLimits { history: limit, unpacked, index };
        let reopened = load_limited(&save(&exact, history).unwrap(), IMAGE_BUDGET, unpacked).unwrap();
        assert_eq!(reopened.versions[1].description, "Kit note");
        assert_eq!(reopened.versions[1].document().unwrap(), published);
        for (over, error) in [
            (version_store::ReadLimits { history: limit - 1, ..exact }, "history exceeds"),
            (version_store::ReadLimits { unpacked: unpacked - 1, ..exact }, "unpacked size limit"),
            (version_store::ReadLimits { index: index - 1, ..exact }, "index is too large"),
        ] {
            assert!(save(&over, history).unwrap_err().to_string().contains(error), "{error}");
        }
    }
}

#[test]
fn files_without_versions_load_unchanged() {
    let mut d = Document::new("Old");
    let (h, ..) = add_image(&mut d, png(3)).unwrap();
    let l = load_bytes_with_versions(&save_bytes(&d, None).unwrap()).unwrap();
    assert!(l.versions.is_empty() && l.issues.is_empty());
    assert!(l.doc.images.contains_key(&h));
    // A minimal archive (document.json only) and bare JSON.
    assert!(load_bytes_with_versions(&zip_of(&[("document.json", &doc_json("Min"))])).unwrap().versions.is_empty());
    assert_eq!(load_bytes_with_versions(&doc_json("Bare")).unwrap().doc.name, "Bare");
}

#[test]
fn damaged_versions_never_fail_the_load() {
    let doc = doc_json("D");
    // An unreadable index: the file opens without a history.
    let l = load_bytes_with_versions(&zip_of(&[("document.json", &doc), ("versions/index.json", b"{nope")])).unwrap();
    assert!(l.versions.is_empty());
    assert_eq!(l.issues.len(), 1);

    // Bad ids, a missing snapshot, duplicates, junk fields and a damaged snapshot.
    let index = serde_json::json!({"versions": [
        {"id": "../escape", "name": "bad id"},
        {"id": 7},
        {"id": "missing", "name": "no member"},
        {"id": "ok", "name": "Fine", "description": 5, "time": "soon", "images": [1, "unknown-hash"]},
        {"id": "ok", "name": "duplicate"},
        {"id": "broken", "name": "Broken"},
    ]});
    let bytes = zip_of(&[
        ("document.json", &doc),
        ("versions/index.json", &serde_json::to_vec(&index).unwrap()),
        ("versions/ok.json", &doc_json("Snap")),
        ("versions/broken.json", b"\xff\xfe not json"),
    ]);
    let l = load_bytes_with_versions(&bytes).unwrap();
    let names: Vec<&str> = l.versions.iter().map(|v| v.name.as_str()).collect();
    assert_eq!(names, ["Fine", "Broken"]);
    assert_eq!(l.issues.len(), 4, "{:?}", l.issues);
    let ok = &l.versions[0];
    assert_eq!((ok.description.as_str(), ok.time), ("", 0));
    assert!(ok.images().is_empty());
    assert_eq!(ok.document().unwrap().name, "Snap");
    // The damaged snapshot fails only when used.
    assert!(l.versions[1].document().is_err());
    // A snapshot from a newer format is refused too.
    let newer = zip_of(&[
        ("document.json", &doc),
        ("versions/index.json", br#"{"versions":[{"id":"n","name":"Newer"}]}"#),
        ("versions/n.json", br#"{"version": 999}"#),
    ]);
    assert!(matches!(load_bytes_with_versions(&newer).unwrap().versions[0].document(), Err(FormatError::Newer(999))));
}

#[test]
fn oversized_and_excess_versions_are_skipped() {
    let doc = doc_json("D");
    // Member size guard.
    let bytes = zip_of(&[("big", &[0u8; 64])]);
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    assert!(read_member(&mut z, "big", 63).is_err());
    assert_eq!(read_member(&mut z, "big", 64).unwrap().len(), 64);
    assert!(read_member(&mut z, "absent", 64).is_err());

    // More entries than the cap: the first MAX_VERSIONS are kept.
    let n = MAX_VERSIONS + 3;
    let entries: Vec<serde_json::Value> = (0..n).map(|i| serde_json::json!({"id": format!("v{i}"), "name": format!("V{i}")})).collect();
    let index = serde_json::to_vec(&serde_json::json!({ "versions": entries })).unwrap();
    let names: Vec<String> = (0..n).map(|i| format!("versions/v{i}.json")).collect();
    let mut members: Vec<(&str, &[u8])> = vec![("document.json", &doc), ("versions/index.json", &index)];
    members.extend(names.iter().map(|m| (m.as_str(), doc.as_slice())));
    let l = load_bytes_with_versions(&zip_of(&members)).unwrap();
    assert_eq!(l.versions.len(), MAX_VERSIONS);
    assert_eq!(l.issues.len(), 1);
}

#[test]
fn version_budget_counts_compressed_bytes() {
    // History stays compressed in RAM, so snapshots that inflate past the budget but compress
    // well under it all load. Counting inflated JSON dropped the newest versions of large files
    // on open, and the next save deleted them.
    let mut snap = doc_json("Snap");
    snap.extend(std::iter::repeat_n(b' ', 64 * 1024));
    let index = serde_json::to_vec(&serde_json::json!({"versions": [
        {"id": "a", "name": "A"}, {"id": "b", "name": "B"}, {"id": "c", "name": "C"},
    ]}))
    .unwrap();
    let doc = doc_json("D");
    let bytes = zip_of(&[
        ("document.json", &doc),
        ("versions/index.json", &index),
        ("versions/a.json", &snap),
        ("versions/b.json", &snap),
        ("versions/c.json", &snap),
    ]);
    let limits = craft_figcraft_format::ArchiveLimits { max_entries: u64::MAX, max_total_bytes: u64::MAX };
    let mut z = craft_figcraft_format::Archive::open(&bytes, limits).unwrap();
    let mut raw = zip::ZipArchive::new(std::io::Cursor::new(bytes.as_slice())).ok();
    let mut issues = Vec::new();
    let start = snap.len() as u64;
    let mut budget = start;
    let mut unpacked = Unpacked::new(MAX_UNPACKED);
    let kept = read_versions(&mut z, raw.as_mut(), "versions", &std::collections::BTreeMap::new(), &mut issues, &mut budget, &mut unpacked);
    assert_eq!(kept.len(), 3, "{issues:?}");
    assert!(budget < start, "kept versions are charged to the budget");
    assert_eq!(kept[2].document().unwrap().name, "Snap");
}

#[test]
fn a_version_is_admitted_by_the_bytes_it_keeps_in_ram() {
    // A kept snapshot is a single-entry archive, a little larger than its member (ZIP headers).
    // A budget that fits the member but not what is kept skips the version instead of letting a
    // saturating subtraction hide the overshoot; a budget that fits what is kept admits it.
    let snap = doc_json("Snap");
    let index = serde_json::to_vec(&serde_json::json!({"versions": [{"id": "a", "name": "A"}]})).unwrap();
    let doc = doc_json("D");
    let bytes = zip_of(&[("document.json", &doc), ("versions/index.json", &index), ("versions/a.json", &snap)]);
    let limits = craft_figcraft_format::ArchiveLimits { max_entries: u64::MAX, max_total_bytes: u64::MAX };
    let run = |budget: &mut u64| {
        let mut z = craft_figcraft_format::Archive::open(&bytes, limits).unwrap();
        let mut raw = zip::ZipArchive::new(std::io::Cursor::new(bytes.as_slice())).ok();
        let mut issues = Vec::new();
        let mut unpacked = Unpacked::new(MAX_UNPACKED);
        read_versions(&mut z, raw.as_mut(), "versions", &std::collections::BTreeMap::new(), &mut issues, budget, &mut unpacked)
    };
    let member = craft_figcraft_format::Archive::open(&bytes, limits).unwrap().compressed_size("versions/a.json").unwrap();
    let mut budget = u64::MAX;
    let kept = run(&mut budget);
    let Snapshot::Stored(stored) = &kept[0].snapshot else { panic!("a loaded version stays compressed") };
    let held = stored.compressed_len();
    assert!(held > member, "the kept archive carries headers");
    let mut tight = member;
    assert!(run(&mut tight).is_empty(), "the member fits but what is kept does not");
    assert_eq!(tight, member, "a skipped version charges nothing");
    let mut exact = held;
    assert_eq!(run(&mut exact).len(), 1);
    assert_eq!(exact, 0);
}

#[test]
fn saving_refuses_bad_version_ids() {
    let d = Arc::new(Document::new("x"));
    assert!(save_bytes_with_versions(&d, None, &[Version::new("a/b", "n", "", 0, d.clone())]).is_err());
    assert!(save_bytes_with_versions(&d, None, &[Version::new("a", "n", "", 0, d.clone()), Version::new("a", "m", "", 0, d.clone())]).is_err());
    // Names and descriptions are clipped.
    let v = Version::new("a", &"n".repeat(MAX_VERSION_NAME + 10), &"é".repeat(MAX_VERSION_DESCRIPTION + 1), 0, d);
    assert_eq!(v.name.chars().count(), MAX_VERSION_NAME);
    assert_eq!(v.description.chars().count(), MAX_VERSION_DESCRIPTION);
}
