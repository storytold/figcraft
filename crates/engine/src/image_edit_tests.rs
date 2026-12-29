//! Edit in PhotoCraft: the fill's image goes out as its own file, and each save of that file comes
//! back into the same fill, as an undo step, keeping what the layer does to it.

use std::path::PathBuf;

use base64::Engine as _;
use figcraft_color::PaintKind;
use serde_json::{Value, json};

use crate::Session;
use crate::cmd::image::{edit_paths, edits_saved};
use crate::params::id_of;

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("figcraft-image-edit-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A PNG that `seed` varies.
fn png(seed: u8) -> Vec<u8> {
    let img = image::RgbaImage::from_fn(16, 8, |x, y| image::Rgba([x as u8 * 16, y as u8 * 32, seed, 200]));
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

/// A session with one placed image layer.
fn placed() -> (Session, figcraft_doc::NodeId) {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let data = base64::engine::general_purpose::STANDARD.encode(png(1));
    let id = id_of(&s.execute("image.place", &json!({"data": data})).unwrap()["id"]).unwrap();
    (s, id)
}

/// The image the layer's top fill shows.
fn shown(s: &Session, id: figcraft_doc::NodeId) -> String {
    match &s.doc().unwrap().node(id).unwrap().fills.last().unwrap().kind {
        PaintKind::Image(img) => img.image.clone(),
        _ => panic!("not an image fill"),
    }
}

/// Save `bytes` over `path` the way editors do: a new file renamed into place.
fn save(path: &str, bytes: &[u8]) {
    crate::file_access::write(path, bytes).unwrap();
}

fn sync(s: &mut Session) -> Value {
    s.execute("image.syncEdits", &json!({})).unwrap()
}

#[test]
fn each_save_of_the_edited_file_updates_the_same_fill_as_one_undo_step() {
    let dir = folder("saves");
    let (mut s, id) = placed();
    s.execute("image.adjust", &json!({"ids": [id], "preset": "vivid"})).unwrap();
    let filters = s.doc().unwrap().node(id).unwrap().fills.last().unwrap().clone();
    let layer = s.doc().unwrap().node(id).unwrap();
    let (layers, size) = (s.doc().unwrap().nodes().count(), (layer.width, layer.height));
    let original = shown(&s, id);

    let path = dir.join("edit.png").to_string_lossy().into_owned();
    let r = s.execute("image.editInPhotoCraft", &json!({"ids": [id], "path": path})).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), png(1), "the file is the image's own bytes");
    assert_eq!(r["format"], "png");
    assert!(s.ui_requests.iter().any(|r| r.kind == "open.photocraft" && r.data["path"] == path.as_str()), "the app is asked to open it");
    assert_eq!(edit_paths(&s), std::slice::from_ref(&path));
    assert!(!edits_saved(&s));

    let doc = s.ds().unwrap().doc.clone();
    assert!(sync(&mut s)["updated"].as_array().unwrap().is_empty());
    assert!(std::sync::Arc::ptr_eq(&doc, &s.ds().unwrap().doc), "an unsaved file changes nothing");

    for seed in [2, 3] {
        save(&path, &png(seed));
        assert!(edits_saved(&s));
        let r = sync(&mut s);
        assert_eq!(r["updated"].as_array().unwrap().len(), 1, "{r}");
        assert_ne!(shown(&s, id), original);
        assert!(!edits_saved(&s));
    }
    let doc = s.doc().unwrap();
    let fill = doc.node(id).unwrap().fills.last().unwrap();
    let (PaintKind::Image(now), PaintKind::Image(before)) = (&fill.kind, &filters.kind) else { panic!() };
    assert_eq!((now.filters, now.scale_mode), (before.filters, before.scale_mode), "the fill keeps its adjustments and mode");
    assert_eq!(doc.nodes().count(), layers, "saves add no layers");
    assert_eq!((doc.node(id).unwrap().width, doc.node(id).unwrap().height), size, "nor resize the layer");

    s.execute("edit.undo", &json!({})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(shown(&s, id), original, "each save was its own undo step");
    assert!(!edits_saved(&s), "undo doesn't bring the file back in");
    assert!(s.last_command.as_ref().is_none_or(|(id, _)| id != "image.syncEdits"), "Repeat doesn't repeat a save");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_damaged_save_waits_for_the_next_and_a_missing_file_keeps_its_link() {
    let dir = folder("damaged");
    let (mut s, id) = placed();
    let path = dir.join("edit.png").to_string_lossy().into_owned();
    s.execute("image.editInPhotoCraft", &json!({"ids": [id], "path": path})).unwrap();
    let original = shown(&s, id);

    save(&path, &png(2)[..20]);
    let undo = s.ds().unwrap().history.undo.len();
    let r = sync(&mut s);
    assert_eq!(s.ds().unwrap().history.undo.len(), undo, "and adds no empty undo step");
    assert_eq!(r["errors"].as_array().unwrap().len(), 1, "{r}");
    assert_eq!(shown(&s, id), original, "a half-written file leaves the fill alone");
    assert!(!edits_saved(&s), "and isn't read again until the next save");
    save(&path, &png(2));
    assert_eq!(sync(&mut s)["updated"].as_array().unwrap().len(), 1);

    // An editor that removes the file before writing the new one.
    std::fs::remove_file(&path).unwrap();
    let r = sync(&mut s);
    assert!(r["errors"][0].as_str().unwrap().contains("missing"), "{r}");
    assert_eq!(edit_paths(&s), std::slice::from_ref(&path), "the link waits for the file");
    assert!(sync(&mut s)["errors"].as_array().unwrap().is_empty(), "and says so once");
    save(&path, &png(3));
    assert_eq!(sync(&mut s)["updated"].as_array().unwrap().len(), 1, "the file that came back is taken in");
    assert_eq!(shown(&s, id), figcraft_format::image_hash(&png(3)));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_removed_fill_unlinks_its_file_and_no_other_fill_takes_the_save() {
    let dir = folder("removed-fill");
    let (mut s, id) = placed();
    let path = dir.join("edit.png").to_string_lossy().into_owned();
    s.execute("image.editInPhotoCraft", &json!({"ids": [id], "path": path})).unwrap();
    s.execute("fill.add", &json!({"ids": [id], "color": "#FF0000"})).unwrap();
    s.execute("fill.remove", &json!({"ids": [id], "index": 0})).unwrap();
    let fills = s.doc().unwrap().node(id).unwrap().fills.clone();
    save(&path, &png(2));
    let r = sync(&mut s);
    assert!(r["errors"][0].as_str().unwrap().contains("no longer has that image fill"), "{r}");
    assert_eq!(s.doc().unwrap().node(id).unwrap().fills, fills, "the colour fill is left alone");
    assert!(edit_paths(&s).is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_file_already_in_the_folder_is_never_written_over() {
    let (mut s, id) = placed();
    let first = s.execute("image.editInPhotoCraft", &json!({"ids": [id]})).unwrap()["path"].as_str().unwrap().to_string();
    // As if another run left that file, still open in an editor with a save in it.
    save(&first, &png(9));
    s.ds_mut().unwrap().image_edits.clear();
    let second = s.execute("image.editInPhotoCraft", &json!({"ids": [id]})).unwrap()["path"].as_str().unwrap().to_string();
    assert_ne!(first, second);
    assert_eq!(std::fs::read(&first).unwrap(), png(9), "the other file keeps its save");
    for p in [first, second] {
        let _ = std::fs::remove_file(p);
    }
}

#[test]
fn only_one_layer_with_an_image_fill_can_be_edited() {
    let (mut s, id) = placed();
    let rect = id_of(&s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap()["id"]).unwrap();
    assert!(s.execute("image.editInPhotoCraft", &json!({"ids": [rect]})).is_err(), "no image fill");
    assert!(s.execute("image.editInPhotoCraft", &json!({"ids": [id, rect]})).is_err(), "two layers");
    assert!(s.execute("image.editInPhotoCraft", &json!({"ids": [id], "index": 5})).is_err(), "no fill there");
    assert!(edit_paths(&s).is_empty());
}

#[test]
fn a_moved_fill_keeps_its_link_and_the_fill_now_in_its_place_is_left_alone() {
    let dir = folder("moved");
    let (mut s, id) = placed();
    let path = dir.join("edit.png").to_string_lossy().into_owned();
    s.execute("image.editInPhotoCraft", &json!({"ids": [id], "path": path})).unwrap();
    s.execute("fill.add", &json!({"ids": [id], "color": "#FF0000"})).unwrap();
    s.execute("fill.move", &json!({"ids": [id], "from": 0, "to": 1})).unwrap();
    save(&path, &png(2));
    assert_eq!(sync(&mut s)["updated"].as_array().unwrap().len(), 1);
    let fills = &s.doc().unwrap().node(id).unwrap().fills;
    assert!(matches!(fills[0].kind, PaintKind::Solid { .. }), "the colour now at the old place stays a colour");
    assert!(matches!(&fills[1].kind, PaintKind::Image(i) if i.image == figcraft_format::image_hash(&png(2))), "the moved fill took the save");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn editing_again_reopens_the_file_without_losing_a_save_not_taken_in() {
    let dir = folder("again");
    let (mut s, id) = placed();
    let path = dir.join("edit.png").to_string_lossy().into_owned();
    s.execute("image.editInPhotoCraft", &json!({"ids": [id], "path": path})).unwrap();
    save(&path, &png(2));
    s.execute("image.editInPhotoCraft", &json!({"ids": [id]})).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), png(2), "the save is still on disk");
    assert_eq!(sync(&mut s)["updated"].as_array().unwrap().len(), 1, "and is taken in");
    let _ = std::fs::remove_dir_all(dir);
}

/// A layer showing the same image in two fills, the bottom one made vivid so the two differ.
fn two_fills_of_one_image() -> (Session, figcraft_doc::NodeId) {
    let (mut s, id) = placed();
    let top = s.doc().unwrap().node(id).unwrap().fills[0].clone();
    s.execute("fill.add", &json!({"ids": [id], "paint": top})).unwrap();
    s.execute("image.adjust", &json!({"ids": [id], "index": 0, "preset": "vivid"})).unwrap();
    (s, id)
}

/// The images of a layer's fills, bottom first.
fn images(s: &Session, id: figcraft_doc::NodeId) -> Vec<String> {
    let fills = &s.doc().unwrap().node(id).unwrap().fills;
    fills.iter().map(|f| if let PaintKind::Image(i) = &f.kind { i.image.clone() } else { String::new() }).collect()
}

#[test]
fn each_fill_of_one_image_has_its_own_file_and_takes_only_its_saves() {
    let (mut s, id) = two_fills_of_one_image();
    let a = s.execute("image.editInPhotoCraft", &json!({"ids": [id], "index": 0})).unwrap()["path"].as_str().unwrap().to_string();
    let b = s.execute("image.editInPhotoCraft", &json!({"ids": [id], "index": 1})).unwrap()["path"].as_str().unwrap().to_string();
    assert_ne!(a, b);
    let original = images(&s, id);
    save(&b, &png(2));
    sync(&mut s);
    assert_eq!(images(&s, id)[0], original[0], "the other fill keeps its image");
    assert_eq!(images(&s, id)[1], figcraft_format::image_hash(&png(2)), "the saved one changed");
    save(&a, &png(3));
    sync(&mut s);
    assert_eq!(images(&s, id), [figcraft_format::image_hash(&png(3)), figcraft_format::image_hash(&png(2))]);
    for p in [a, b] {
        let _ = std::fs::remove_file(p);
    }
}

#[test]
fn a_fill_moved_past_another_of_its_image_waits_then_takes_the_save_once_chosen() {
    let dir = folder("same-image-moved");
    let (mut s, id) = two_fills_of_one_image();
    let path = dir.join("edit.png").to_string_lossy().into_owned();
    // The vivid fill, at the bottom, moves to the top.
    s.execute("image.editInPhotoCraft", &json!({"ids": [id], "index": 0, "path": path})).unwrap();
    s.execute("fill.move", &json!({"ids": [id], "from": 0, "to": 1})).unwrap();
    let original = images(&s, id);
    save(&path, &png(2));
    assert!(sync(&mut s)["errors"][0].as_str().unwrap().contains("the save waits"));
    assert_eq!(images(&s, id), original, "the plain fill now at its old place is left alone");
    assert_eq!(
        s.execute("image.editInPhotoCraft", &json!({"ids": [id], "index": 1})).unwrap()["path"],
        path.as_str(),
        "choosing it reopens its file"
    );
    assert_eq!(sync(&mut s)["updated"].as_array().unwrap().len(), 1);
    let fills = &s.doc().unwrap().node(id).unwrap().fills;
    let PaintKind::Image(top) = &fills[1].kind else { panic!() };
    assert_ne!(top.filters, figcraft_color::ImageFilters::default(), "the vivid fill is on top");
    assert_eq!(top.image, figcraft_format::image_hash(&png(2)), "and took the save");
    assert_eq!(images(&s, id)[0], original[0]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn when_two_fills_of_one_image_can_t_be_told_apart_the_save_waits_for_the_fill_to_be_chosen() {
    let (mut s, id) = placed();
    let top = s.doc().unwrap().node(id).unwrap().fills[0].clone();
    s.execute("fill.add", &json!({"ids": [id], "paint": top})).unwrap();
    let path = s.execute("image.editInPhotoCraft", &json!({"ids": [id], "index": 1})).unwrap()["path"].as_str().unwrap().to_string();
    // The linked fill changes: the two fills no longer say which one was linked.
    s.execute("image.adjust", &json!({"ids": [id], "index": 1, "preset": "vivid"})).unwrap();
    let original = images(&s, id);
    save(&path, &png(2));
    let r = sync(&mut s);
    assert!(r["errors"][0].as_str().unwrap().contains("the save waits"), "{r}");
    assert_eq!(images(&s, id), original, "no fill is guessed");
    let again = s.execute("image.editInPhotoCraft", &json!({"ids": [id], "index": 1})).unwrap()["path"].as_str().unwrap().to_string();
    assert_eq!(again, path, "choosing the fill reopens its file");
    assert_eq!(std::fs::read(&path).unwrap(), png(2), "with the save in it");
    assert_eq!(sync(&mut s)["updated"].as_array().unwrap().len(), 1);
    assert_eq!(images(&s, id), [original[0].clone(), figcraft_format::image_hash(&png(2))], "and the save goes into the chosen fill");
    let _ = std::fs::remove_file(path);
}

#[test]
fn a_changed_fill_moved_past_another_of_its_image_takes_no_save_by_guess() {
    let dir = folder("changed-moved");
    let (mut s, id) = two_fills_of_one_image();
    let path = dir.join("edit.png").to_string_lossy().into_owned();
    s.execute("image.editInPhotoCraft", &json!({"ids": [id], "index": 0, "path": path})).unwrap();
    s.execute("image.adjust", &json!({"ids": [id], "index": 0, "filters": {"contrast": 0.5}})).unwrap();
    s.execute("fill.move", &json!({"ids": [id], "from": 0, "to": 1})).unwrap();
    let original = images(&s, id);
    save(&path, &png(2));
    assert!(sync(&mut s)["errors"][0].as_str().unwrap().contains("the save waits"));
    assert_eq!(images(&s, id), original, "the plain fill now at its old place isn't overwritten");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn reopening_one_of_two_moved_fills_never_opens_the_others_file() {
    let (mut s, id) = two_fills_of_one_image();
    let vivid = s.execute("image.editInPhotoCraft", &json!({"ids": [id], "index": 0})).unwrap()["path"].as_str().unwrap().to_string();
    let plain = s.execute("image.editInPhotoCraft", &json!({"ids": [id], "index": 1})).unwrap()["path"].as_str().unwrap().to_string();
    s.execute("fill.move", &json!({"ids": [id], "from": 0, "to": 1})).unwrap();
    // Both links lost track of their fills: the vivid one, now on top, gets a file of its own.
    let reopened = s.execute("image.editInPhotoCraft", &json!({"ids": [id], "index": 1})).unwrap()["path"].as_str().unwrap().to_string();
    assert_ne!(reopened, plain);
    save(&reopened, &png(2));
    sync(&mut s);
    let fills = &s.doc().unwrap().node(id).unwrap().fills;
    let PaintKind::Image(top) = &fills[1].kind else { panic!() };
    assert_eq!(top.image, figcraft_format::image_hash(&png(2)), "its save goes into it");
    assert_ne!(images(&s, id)[0], top.image, "and not into the other");
    for p in [vivid, plain, reopened] {
        let _ = std::fs::remove_file(p);
    }
}

/// A layer showing the same image in two fills alike in every way.
fn two_identical_fills() -> (Session, figcraft_doc::NodeId) {
    let (mut s, id) = placed();
    let top = s.doc().unwrap().node(id).unwrap().fills[0].clone();
    s.execute("fill.add", &json!({"ids": [id], "paint": top})).unwrap();
    (s, id)
}

#[test]
fn when_the_linked_fill_is_removed_an_identical_one_doesn_t_take_its_save() {
    let dir = folder("identical-removed");
    let (mut s, id) = two_identical_fills();
    let path = dir.join("edit.png").to_string_lossy().into_owned();
    s.execute("image.editInPhotoCraft", &json!({"ids": [id], "index": 0, "path": path})).unwrap();
    s.execute("fill.remove", &json!({"ids": [id], "index": 0})).unwrap();
    let original = images(&s, id);
    save(&path, &png(2));
    assert!(!sync(&mut s)["errors"].as_array().unwrap().is_empty());
    assert_eq!(images(&s, id), original, "the remaining fill keeps its image");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn settings_traded_between_two_fills_of_one_image_make_the_save_wait() {
    let dir = folder("traded");
    let (mut s, id) = placed();
    let top = s.doc().unwrap().node(id).unwrap().fills[0].clone();
    s.execute("fill.add", &json!({"ids": [id], "paint": top})).unwrap();
    s.execute("image.adjust", &json!({"ids": [id], "index": 1, "preset": "vivid"})).unwrap();
    let path = dir.join("edit.png").to_string_lossy().into_owned();
    s.execute("image.editInPhotoCraft", &json!({"ids": [id], "index": 1, "path": path})).unwrap();
    s.execute("image.adjust", &json!({"ids": [id], "index": 1, "preset": "muted"})).unwrap();
    s.execute("image.adjust", &json!({"ids": [id], "index": 0, "preset": "vivid"})).unwrap();
    let original = images(&s, id);
    save(&path, &png(2));
    assert!(sync(&mut s)["errors"][0].as_str().unwrap().contains("the save waits"));
    assert_eq!(images(&s, id), original, "the fill that took the old settings isn't taken for it");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_refused_write_keeps_the_other_links() {
    let dir = folder("refused");
    let (mut s, id) = placed();
    let path = dir.join("edit.png").to_string_lossy().into_owned();
    s.execute("image.editInPhotoCraft", &json!({"ids": [id], "path": path})).unwrap();
    let other = id_of(&s.execute("image.place", &json!({"data": base64::engine::general_purpose::STANDARD.encode(png(4))})).unwrap()["id"]).unwrap();
    // A folder can't be written as a file.
    assert!(s.execute("image.editInPhotoCraft", &json!({"ids": [other], "path": dir.to_string_lossy()})).is_err());
    assert_eq!(edit_paths(&s), std::slice::from_ref(&path), "the first link stays");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_failed_batch_leaves_its_save_to_be_taken_in_again() {
    let dir = folder("batch");
    let (mut s, id) = placed();
    let path = dir.join("edit.png").to_string_lossy().into_owned();
    s.execute("image.editInPhotoCraft", &json!({"ids": [id], "path": path})).unwrap();
    let original = shown(&s, id);
    save(&path, &png(2));
    let failed = s.execute(
        "command.batch",
        &json!({"commands": [
            {"command": "image.syncEdits", "params": {}},
            {"command": "node.set", "params": {"id": 999999, "props": {"name": "must fail"}}}
        ]}),
    );
    assert!(failed.is_err());
    assert_eq!(shown(&s, id), original, "the batch rolled the save back");
    assert!(edits_saved(&s), "so the file still counts as saved");
    assert_eq!(sync(&mut s)["updated"].as_array().unwrap().len(), 1);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_waiting_save_goes_in_once_an_undo_tells_its_fill_apart() {
    let dir = folder("held-undo");
    let (mut s, id) = two_identical_fills();
    let path = dir.join("edit.png").to_string_lossy().into_owned();
    s.execute("image.editInPhotoCraft", &json!({"ids": [id], "index": 0, "path": path})).unwrap();
    let original = images(&s, id);
    s.execute("fill.remove", &json!({"ids": [id], "index": 0})).unwrap();
    save(&path, &png(2));
    assert!(sync(&mut s)["errors"][0].as_str().unwrap().contains("the save waits"));
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(edits_saved(&s), "the fill can be told apart again, so the waiting save is due");
    assert_eq!(sync(&mut s)["updated"].as_array().unwrap().len(), 1);
    let now = images(&s, id);
    assert!(now[0] != original[0] && now[1] == original[1], "the save went into the linked fill only");
    assert!(!edits_saved(&s));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_file_a_failed_batch_wrote_is_not_taken_in_as_a_save() {
    let dir = folder("batch-write");
    let (mut s, id) = placed();
    let path = dir.join("edit.png").to_string_lossy().into_owned();
    s.execute("image.editInPhotoCraft", &json!({"ids": [id], "path": path})).unwrap();
    let original = shown(&s, id);
    let failed = s.execute(
        "command.batch",
        &json!({"commands": [
            {"command": "image.replace", "params": {"ids": [id], "data": base64::engine::general_purpose::STANDARD.encode(png(2))}},
            {"command": "image.editInPhotoCraft", "params": {"ids": [id], "path": path}},
            {"command": "node.set", "params": {"id": 999999, "props": {"name": "must fail"}}}
        ]}),
    );
    assert!(failed.is_err());
    assert_eq!(std::fs::read(&path).unwrap(), png(2), "the batch's write stays on disk");
    assert!(!edits_saved(&s), "but it is no save of the user's");
    assert!(sync(&mut s)["updated"].as_array().unwrap().is_empty());
    assert_eq!(shown(&s, id), original, "so the rolled-back image doesn't come back");
    save(&path, &png(3));
    assert_eq!(sync(&mut s)["updated"].as_array().unwrap().len(), 1, "a later save still goes in");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_waiting_save_is_not_written_over_through_another_spelling_of_its_path() {
    let dir = folder("spelling");
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    let (mut s, id) = placed();
    let path = dir.join("edit.png").to_string_lossy().into_owned();
    let other = dir.join("sub").join("..").join("edit.png").to_string_lossy().into_owned();
    s.execute("image.editInPhotoCraft", &json!({"ids": [id], "path": path})).unwrap();
    let original = shown(&s, id);
    save(&path, &png(2));
    assert!(s.execute("image.editInPhotoCraft", &json!({"ids": [id], "path": other})).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), png(2), "the waiting save is kept");
    assert_eq!(sync(&mut s)["updated"].as_array().unwrap().len(), 1, "and still goes in");
    assert_ne!(shown(&s, id), original);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_waiting_save_is_never_written_over_and_goes_in_after_a_failed_batch() {
    let dir = folder("batch-held");
    let (mut s, id) = two_identical_fills();
    let path = dir.join("edit.png").to_string_lossy().into_owned();
    s.execute("image.editInPhotoCraft", &json!({"ids": [id], "index": 0, "path": path})).unwrap();
    s.execute("fill.remove", &json!({"ids": [id], "index": 0})).unwrap();
    save(&path, &png(2));
    assert!(sync(&mut s)["errors"][0].as_str().unwrap().contains("the save waits"));
    s.execute("edit.undo", &json!({})).unwrap();
    let original = images(&s, id);
    let failed = s.execute(
        "command.batch",
        &json!({"commands": [
            {"command": "image.replace", "params": {"ids": [id], "index": 0, "data": base64::engine::general_purpose::STANDARD.encode(png(3))}},
            {"command": "image.editInPhotoCraft", "params": {"ids": [id], "index": 0, "path": path}},
            {"command": "node.set", "params": {"id": 999999, "props": {"name": "must fail"}}}
        ]}),
    );
    assert!(failed.is_err());
    assert_eq!(std::fs::read(&path).unwrap(), png(2), "the waiting save is never written over");
    assert_eq!(images(&s, id), original, "the batch rolled back");
    assert!(edits_saved(&s));
    assert_eq!(sync(&mut s)["updated"].as_array().unwrap().len(), 1, "the waiting save still goes in");
    let now = images(&s, id);
    assert!(now[0] != original[0] && now[1] == original[1], "into its own fill");
    let _ = std::fs::remove_dir_all(dir);
}
