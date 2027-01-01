//! `file.exportLayers {layout}` (#1689): PNGs in the folders Flutter, iOS and Android projects read.

use base64::Engine as _;
use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;
use figcraft_doc::NodeId;

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

/// A 24 × 16 rectangle named `name`.
fn layer(s: &mut Session, name: &str) -> NodeId {
    let r = ex(s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 24, "height": 16}));
    let id = id_of(&r["id"]).unwrap();
    ex(s, "node.set", json!({"id": id, "props": {"name": name}}));
    id
}

fn names(r: &Value) -> Vec<&str> {
    r["files"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap()).collect()
}

fn data(r: &Value, name: &str) -> Vec<u8> {
    let f = r["files"].as_array().unwrap().iter().find(|f| f["name"] == name).unwrap_or_else(|| panic!("{name} in {r}"));
    base64::engine::general_purpose::STANDARD.decode(f["data"].as_str().unwrap()).unwrap()
}

fn png_width(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[16], b[17], b[18], b[19]])
}

/// The widths of `files` in order, each wider than the one before.
fn assert_wider(r: &Value, files: &[&str]) {
    let widths: Vec<u32> = files.iter().map(|f| png_width(&data(r, f))).collect();
    assert!(widths.windows(2).all(|w| w[0] < w[1]), "{files:?} grow with the scale: {widths:?}");
}

#[test]
fn flutter_puts_the_larger_scales_in_folders_beside_the_1x_file() {
    let mut s = Session::new();
    let id = layer(&mut s, "icons/Home Icon");
    let r = ex(&mut s, "file.exportLayers", json!({"ids": [id], "layout": "flutter"}));
    let files = ["icons/home_icon.png", "icons/2.0x/home_icon.png", "icons/3.0x/home_icon.png"];
    assert_eq!(names(&r), files);
    assert_wider(&r, &files);
}

#[test]
fn ios_writes_an_image_set_with_its_contents_list() {
    let mut s = Session::new();
    let id = layer(&mut s, "HomeIcon");
    let r = ex(&mut s, "file.exportLayers", json!({"ids": [id], "layout": "ios"}));
    let set = "home_icon.imageset";
    let files = [format!("{set}/home_icon.png"), format!("{set}/home_icon@2x.png"), format!("{set}/home_icon@3x.png")];
    let files: Vec<&str> = files.iter().map(String::as_str).collect();
    assert_wider(&r, &files);
    let contents: Value = serde_json::from_slice(&data(&r, &format!("{set}/Contents.json"))).unwrap();
    let listed: Vec<String> = contents["images"].as_array().unwrap().iter().map(|i| format!("{set}/{}", i["filename"].as_str().unwrap())).collect();
    assert_eq!(listed, files, "Contents.json lists every image of the set");
    assert!(contents["images"].as_array().unwrap().iter().all(|i| i["idiom"] == "universal"));
}

#[test]
fn android_writes_one_density_folder_each_and_names_resources_it_accepts() {
    let mut s = Session::new();
    let a = layer(&mut s, "Home / Icon");
    let b = layer(&mut s, "Home Icon");
    let digits = layer(&mut s, "2x Badge!");
    let none = layer(&mut s, "ホーム");
    let r = ex(&mut s, "file.exportLayers", json!({"ids": [a, b, digits, none], "layout": "android"}));
    let densities = ["mdpi", "hdpi", "xhdpi", "xxhdpi", "xxxhdpi"];
    let first: Vec<String> = densities.iter().map(|d| format!("drawable-{d}/home_icon.png")).collect();
    assert_wider(&r, &first.iter().map(String::as_str).collect::<Vec<_>>());
    let resources: std::collections::BTreeSet<&str> = names(&r).iter().map(|n| n.rsplit('/').next().unwrap().trim_end_matches(".png")).collect();
    assert_eq!(resources.len(), 4, "a repeated name gets a number, so no file is overwritten: {resources:?}");
    for name in resources {
        assert!(name.starts_with(|c: char| c.is_ascii_lowercase()), "{name} starts with a letter");
        assert!(name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'), "{name}");
    }
}

#[test]
fn android_escapes_java_names_before_resolving_resource_collisions() {
    let mut s = Session::new();
    let escaped = layer(&mut s, "Image Switch");
    let switch = vector_icon(&mut s, "Switch");
    let default = layer(&mut s, "Default");
    let r = ex(&mut s, "file.exportLayers", json!({"ids": [escaped, switch, default], "layout": "android"}));
    let files = names(&r);
    assert!(files.contains(&"drawable-mdpi/image_switch.png"));
    assert!(files.contains(&"drawable/image_switch_2.xml"));
    assert!(files.contains(&"drawable-xxxhdpi/image_default.png"));
    for (layout, expected) in [("flutter", "switch.png"), ("ios", "switch.imageset/switch.png")] {
        let r = ex(&mut s, "file.exportLayers", json!({"ids": [switch], "layout": layout}));
        assert!(names(&r).contains(&expected));
    }
}

#[test]
fn windows_device_names_become_resource_names_every_platform_can_write() {
    let mut s = Session::new();
    let con = layer(&mut s, "CON");
    let nested = layer(&mut s, "aux/Nul");
    let com = layer(&mut s, "com1");
    let r = ex(&mut s, "file.exportLayers", json!({"ids": [con, nested, com], "layout": "flutter"}));
    assert_eq!(
        names(&r),
        [
            "con_.png",
            "2.0x/con_.png",
            "3.0x/con_.png",
            "aux_/nul_.png",
            "aux_/2.0x/nul_.png",
            "aux_/3.0x/nul_.png",
            "com1_.png",
            "2.0x/com1_.png",
            "3.0x/com1_.png"
        ]
    );
    let r = ex(&mut s, "file.exportLayers", json!({"ids": [con, nested], "layout": "android"}));
    assert!(names(&r).contains(&"drawable-mdpi/con_.png") && names(&r).contains(&"drawable-mdpi/aux_nul.png"), "{:?}", names(&r));
    let r = ex(&mut s, "file.exportLayers", json!({"ids": [con], "layout": "ios"}));
    assert!(names(&r).contains(&"con_.imageset/con_.png"), "{:?}", names(&r));
    // Names that only start like one stay as they are.
    let console = layer(&mut s, "Console");
    let r = ex(&mut s, "file.exportLayers", json!({"ids": [console], "layout": "android"}));
    assert!(names(&r).contains(&"drawable-mdpi/console.png"), "{:?}", names(&r));
    // Every name is still a valid Android resource name.
    for n in names(&ex(&mut s, "file.exportLayers", json!({"ids": [con, nested, com], "layout": "android"}))) {
        let res = n.rsplit('/').next().unwrap().trim_end_matches(".png");
        assert!(
            res.starts_with(|c: char| c.is_ascii_lowercase()) && res.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'),
            "{n}"
        );
    }
}

/// A 24 × 24 frame named `name` holding a star: drawn by vector shapes only.
fn vector_icon(s: &mut Session, name: &str) -> NodeId {
    let f = id_of(&ex(s, "frame.create", json!({"x": 100, "y": 0, "width": 24, "height": 24}))["id"]).unwrap();
    ex(s, "node.set", json!({"id": f, "props": {"name": name}}));
    ex(s, "shape.star", json!({"x": 102, "y": 2, "width": 20, "height": 20, "parent": f}));
    f
}

#[test]
fn android_writes_a_vector_layer_as_one_vector_drawable() {
    let mut s = Session::new();
    let icon = vector_icon(&mut s, "Star Icon");
    let photo = layer(&mut s, "Photo");
    let r = ex(&mut s, "file.exportLayers", json!({"ids": [icon, photo], "layout": "android"}));
    let files = names(&r);
    assert!(files.contains(&"drawable/star_icon.xml"), "{files:?}");
    assert!(!files.iter().any(|f| f.ends_with("star_icon.png")), "no PNGs beside the drawable: {files:?}");
    assert!(files.contains(&"drawable-xxxhdpi/photo.png"), "other layers keep their densities: {files:?}");
    let xml = String::from_utf8(data(&r, "drawable/star_icon.xml")).unwrap();
    assert!(xml.contains("<vector") && xml.contains("android:pathData"), "{xml}");
    let vd = r["files"].as_array().unwrap().iter().find(|f| f["name"] == "drawable/star_icon.xml").unwrap();
    assert!(vd["warnings"].is_array(), "a drawable says what it changed or left out");
    // Opting out writes PNGs for the vector layer too.
    let r = ex(&mut s, "file.exportLayers", json!({"ids": [icon], "layout": "android", "vectorDrawables": false}));
    assert!(names(&r).iter().all(|f| f.ends_with(".png")) && names(&r).len() == 5, "{:?}", names(&r));
    // Other layouts have no drawables to opt out of.
    assert!(s.execute("file.exportLayers", &json!({"ids": [icon], "layout": "ios", "vectorDrawables": false})).is_err());
    assert!(s.execute("file.exportLayers", &json!({"ids": [icon], "layout": "android", "vectorDrawables": "maybe"})).is_err());
}

/// A 24 × 16 vector in frame `parent` whose one region is painted by `paint` instead of the
/// layer's own fill.
fn painted_region(s: &mut Session, parent: NodeId, paint: Option<figcraft_color::Paint>) -> NodeId {
    use figcraft_geom::Point;
    let id = id_of(&ex(s, "shape.rectangle", json!({"x": 100, "y": 0, "width": 24, "height": 16, "parent": parent}))["id"]).unwrap();
    let corners = [Point::new(0.0, 0.0), Point::new(24.0, 0.0), Point::new(24.0, 16.0), Point::new(0.0, 16.0)];
    let mut network = figcraft_doc::VectorNetwork::from_points(&corners, true);
    network.regions[0].fills = paint.map(|p| vec![p]);
    s.doc_mut().unwrap().get_mut(id).unwrap().kind = figcraft_doc::NodeKind::Vector { network: network.into() };
    id
}

#[test]
fn android_keeps_pngs_for_vectors_painted_region_by_region() {
    use figcraft_color::{Color, ImageScaleMode, Paint};
    let mut s = Session::new();
    let frame = |s: &mut Session, name: &str| {
        let f = id_of(&ex(s, "frame.create", json!({"x": 100, "y": 0, "width": 24, "height": 16}))["id"]).unwrap();
        ex(s, "node.set", json!({"id": f, "props": {"name": name}}));
        f
    };
    let (plain, image, colour) = (frame(&mut s, "Plain"), frame(&mut s, "Image"), frame(&mut s, "Colour"));
    painted_region(&mut s, plain, None);
    painted_region(&mut s, image, Some(Paint::image("region-image", ImageScaleMode::Fill)));
    painted_region(&mut s, colour, Some(Paint::solid(Color::from_hex("#ff0000").unwrap())));
    let r = ex(&mut s, "file.exportLayers", json!({"ids": [plain, image, colour], "layout": "android"}));
    let files = names(&r);
    assert!(files.contains(&"drawable/plain.xml"), "a vector painted by its layer is a drawable: {files:?}");
    // A drawable draws the layer as one outline in its own fills: the region's image or colour
    // would be lost, so these stay density PNGs.
    for name in ["image", "colour"] {
        assert!(!files.contains(&format!("drawable/{name}.xml").as_str()), "{files:?}");
        assert!(files.contains(&format!("drawable-xxxhdpi/{name}.png").as_str()), "{files:?}");
    }
}

#[test]
fn strict_writes_nothing_when_a_drawable_would_change_something() {
    let mut s = Session::new();
    let icon = vector_icon(&mut s, "Faded");
    // A second star over the first, at half opacity: overlaps the drawable can only approximate.
    ex(&mut s, "shape.star", json!({"x": 106, "y": 2, "width": 16, "height": 16, "parent": icon}));
    ex(&mut s, "node.set", json!({"ids": [icon], "props": {"opacity": 0.5}}));
    let photo = layer(&mut s, "Photo");
    let dir = std::env::temp_dir().join(format!("figcraft-layout-strict-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let p = json!({"ids": [photo, icon], "layout": "android", "dir": dir.to_string_lossy(), "strict": true});
    let err = s.execute("file.exportLayers", &p).unwrap_err().to_string();
    assert!(err.contains("drawable/faded.xml"), "names the file: {err}");
    assert!(!dir.exists(), "not even the PNGs before it are written");
    // A malformed `strict` is refused, not read as false (which would write the lossy drawable).
    for junk in [json!(0), json!(1), json!("false"), json!("true"), json!("treu"), json!("maybe"), json!([]), json!({})] {
        let p = json!({"ids": [photo, icon], "layout": "android", "dir": dir.to_string_lossy(), "strict": junk});
        assert!(s.execute("file.exportLayers", &p).is_err(), "{junk}");
        assert!(!dir.exists(), "{junk}: nothing written");
    }
    // Without `strict` the warnings come back with the file; `vdCompat` applies to the drawable.
    let r = ex(&mut s, "file.exportLayers", json!({"ids": [icon], "layout": "android"}));
    assert!(r["files"][0]["warnings"].as_array().is_some_and(|w| !w.is_empty()), "{r}");
    let r = ex(&mut s, "file.exportLayers", json!({"ids": [icon], "layout": "android", "vdCompat": "ignore"}));
    assert_eq!(r["files"][0]["warnings"], json!([]));
    // `ignore` drops content without warnings: strict has nothing to check it by, whether the mode
    // is passed or is the layer's own export setting's.
    let p = json!({"ids": [icon], "layout": "android", "vdCompat": "ignore", "strict": true, "dir": dir.to_string_lossy()});
    assert!(s.execute("file.exportLayers", &p).is_err());
    ex(&mut s, "export.add", json!({"ids": [icon], "setting": {"format": "xml", "vdCompat": "ignore"}}));
    assert!(s.execute("file.exportLayers", &json!({"ids": [icon], "strict": true, "dir": dir.to_string_lossy()})).is_err());
    assert!(!dir.exists(), "nothing written");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_strict_android_export_refuses_the_whole_batch_past_the_limit() {
    let mut s = Session::new();
    let last = vector_icon(&mut s, "Lossy");
    let child = s.doc().unwrap().get(last).unwrap().children[0];
    ex(&mut s, "node.set", json!({"id": child, "props": {"effects": [{"type": "dropShadow"}]}}));
    let page = s.page().unwrap();
    let doc = s.doc_mut().unwrap();
    let kind = doc.get(child).unwrap().kind.clone();
    let mut ids: Vec<_> = (0..1000).map(|i| doc.create(page, kind.clone(), &format!("Icon{i}"), 0., 0., 16., 16.).unwrap()).collect();
    let first = ids[0];
    let dir = std::env::temp_dir().join(format!("figcraft-strict-limit-{}", std::process::id()));
    let png = dir.join("drawable-mdpi/icon0.png");
    std::fs::create_dir_all(png.parent().unwrap()).unwrap();
    std::fs::write(&png, b"keep").unwrap();
    for tail in [last, first] {
        ids.push(tail);
        let p = json!({"ids": ids, "layout": "android", "dir": dir, "replace": true, "strict": true});
        let err = s.execute("file.exportLayers", &p).unwrap_err().to_string();
        assert!(err.contains("file limit"), "{err}");
        assert_eq!(std::fs::read(&png).unwrap(), b"keep");
        assert!(!dir.join("drawable").exists());
        ids.pop();
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn switching_an_android_resource_between_drawable_and_pngs_leaves_no_stale_form_behind() {
    let mut s = Session::new();
    let icon = vector_icon(&mut s, "Star");
    let dir = std::env::temp_dir().join(format!("figcraft-layout-replace-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let d = dir.to_string_lossy().to_string();
    let densities = ["mdpi", "hdpi", "xhdpi", "xxhdpi", "xxxhdpi"];
    let pngs: Vec<std::path::PathBuf> = densities.iter().map(|k| dir.join(format!("drawable-{k}/star.png"))).collect();
    let xml = dir.join("drawable/star.xml");
    // A project resource of another name, and a file in a density folder Android layouts don't write.
    let unrelated = [dir.join("drawable-hdpi/logo.png"), dir.join("drawable-ldpi/star.png")];
    for f in &unrelated {
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, b"keep").unwrap();
    }
    let pngs_exist = || pngs.iter().all(|p| p.is_file());
    ex(&mut s, "file.exportLayers", json!({"ids": [icon], "layout": "android", "dir": d, "vectorDrawables": false}));
    assert!(pngs_exist() && !xml.exists());
    // PNGs -> drawable: refused while the PNGs are there, and nothing is written.
    let to_xml = json!({"ids": [icon], "layout": "android", "dir": d});
    let err = s.execute("file.exportLayers", &to_xml).unwrap_err().to_string();
    assert!(err.contains("drawable-xxhdpi/star.png") && err.contains("replace"), "{err}");
    assert!(!xml.exists() && pngs_exist(), "nothing written or removed");
    // A list approves only the files it names: one more found is refused, nothing written.
    let mut p = to_xml.clone();
    p["replace"] = json!(densities[..4].iter().map(|k| format!("drawable-{k}/star.png")).collect::<Vec<_>>());
    let err = s.execute("file.exportLayers", &p).unwrap_err().to_string();
    assert!(err.contains("drawable-xxxhdpi/star.png") && !err.contains("drawable-mdpi/star.png"), "{err}");
    assert!(!xml.exists() && pngs_exist(), "nothing written or removed");
    assert!(s.execute("file.exportLayers", &json!({"ids": [icon], "layout": "android", "dir": d, "replace": [1]})).is_err());
    for value in [json!(2), json!(0), json!("true"), json!("1"), json!("false")] {
        p["replace"] = value;
        assert!(s.execute("file.exportLayers", &p).is_err());
        assert!(pngs_exist() && !xml.exists());
    }
    p["replace"] = json!(true);
    p["replaceStamps"] = json!({});
    let err = s.execute("file.exportLayers", &p).unwrap_err().to_string();
    assert!(err.contains("changed since replacement was approved") && pngs_exist() && !xml.exists(), "{err}");
    // With `replace`, the drawable is written and the PNGs it supersedes are removed.
    let mut p = to_xml.clone();
    p["replace"] = json!(true);
    let r = ex(&mut s, "file.exportLayers", p);
    assert!(xml.is_file());
    assert!(pngs.iter().all(|p| !p.exists()), "the stale PNGs are gone");
    assert_eq!(r["removed"].as_array().map(Vec::len), Some(5), "{r}");
    // Drawable -> PNGs: the same both ways.
    let to_png = json!({"ids": [icon], "layout": "android", "dir": d, "vectorDrawables": false});
    let err = s.execute("file.exportLayers", &to_png).unwrap_err().to_string();
    assert!(err.contains("drawable/star.xml"), "{err}");
    assert!(xml.is_file() && !pngs.iter().any(|p| p.exists()));
    let mut p = to_png.clone();
    p["replace"] = json!(true);
    let r = ex(&mut s, "file.exportLayers", p);
    assert!(pngs_exist() && !xml.exists());
    assert_eq!(r["removed"], json!(["drawable/star.xml"]));
    // Exporting the same form again needs nothing replaced, and other files are never touched.
    let r = ex(&mut s, "file.exportLayers", to_png);
    assert!(r.get("removed").is_none(), "{r}");
    assert!(unrelated.iter().all(|f| std::fs::read(f).is_ok_and(|b| b == b"keep")));
    // `replace` is Android's, and a boolean.
    assert!(s.execute("file.exportLayers", &json!({"ids": [icon], "layout": "ios", "replace": true})).is_err());
    assert!(s.execute("file.exportLayers", &json!({"ids": [icon], "layout": "android", "replace": "maybe"})).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
fn symlink_file(target: &std::path::Path, link: &std::path::Path) -> bool {
    std::os::unix::fs::symlink(target, link).is_ok()
}

#[cfg(windows)]
fn symlink_file(target: &std::path::Path, link: &std::path::Path) -> bool {
    std::os::windows::fs::symlink_file(target, link).is_ok()
}

#[test]
fn replacing_never_removes_a_link_or_the_file_it_leads_to() {
    let mut s = Session::new();
    let icon = vector_icon(&mut s, "Star");
    let dir = std::env::temp_dir().join(format!("figcraft-layout-linked-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let d = dir.to_string_lossy().to_string();
    ex(&mut s, "file.exportLayers", json!({"ids": [icon], "layout": "android", "dir": d, "vectorDrawables": false}));
    // One density PNG is a link to another file of the project.
    let (other, png) = (dir.join("other.png"), dir.join("drawable-mdpi/star.png"));
    std::fs::write(&other, b"keep").unwrap();
    std::fs::remove_file(&png).unwrap();
    if !symlink_file(&other, &png) {
        eprintln!("skipped: this system doesn't let tests make symbolic links");
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }
    let roots = std::sync::Arc::new(crate::file_access::Roots::new(&[], std::slice::from_ref(&d)).unwrap());
    for vectors in [false, true] {
        let p = json!({"ids": [icon], "layout": "android", "dir": d, "replace": true, "vectorDrawables": vectors});
        for confined in [false, true] {
            let r = crate::file_access::confined(confined.then_some(&roots), || s.execute("file.exportLayers", &p));
            let err = r.unwrap_err().to_string();
            assert!(err.contains("drawable-mdpi/star.png"), "confined {confined}: {err}");
            assert!(std::fs::read(&other).is_ok_and(|b| b == b"keep"), "confined {confined}: the linked file is kept");
            assert!(std::fs::symlink_metadata(&png).is_ok_and(|m| m.file_type().is_symlink()), "confined {confined}: the link is kept");
            assert!(dir.join("drawable-hdpi/star.png").is_file() && !dir.join("drawable/star.xml").exists(), "confined {confined}: nothing written");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_resource_folder_that_cannot_be_inspected_stops_export_before_writing() {
    let mut s = Session::new();
    let icon = vector_icon(&mut s, "Star");
    let dir = std::env::temp_dir().join(format!("figcraft-resource-folder-{}", std::process::id()));
    let folder = dir.join("drawable-mdpi");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(&folder, b"keep").unwrap();
    let p = json!({"ids": [icon], "layout": "android", "dir": dir, "replace": true});
    let err = s.execute("file.exportLayers", &p).unwrap_err().to_string();
    assert!(err.contains("drawable-mdpi") && !dir.join("drawable").exists(), "{err}");
    assert_eq!(std::fs::read(&folder).unwrap(), b"keep");

    // Only the XML destination is accessible. A refusal to inspect its counterpart must
    // not be mistaken for a missing PNG even though the XML itself could be written.
    std::fs::remove_file(&folder).unwrap();
    std::fs::create_dir(&folder).unwrap();
    let png = folder.join("star.png");
    std::fs::write(&png, b"keep").unwrap();
    let output = dir.join("drawable");
    std::fs::create_dir(&output).unwrap();
    let roots = std::sync::Arc::new(crate::file_access::Roots::new(&[], &[output.to_string_lossy().into_owned()]).unwrap());
    let r = crate::file_access::confined(Some(&roots), || s.execute("file.exportLayers", &p));
    assert!(r.is_err() && !output.join("star.xml").exists());
    assert_eq!(std::fs::read(png).unwrap(), b"keep");
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(any(unix, windows))]
#[test]
fn linked_android_resource_directories_stop_export_before_any_file_changes() {
    let mut s = Session::new();
    let icon = vector_icon(&mut s, "Star");
    let root = std::env::temp_dir().join(format!("figcraft-linked-resource-{}", std::process::id()));
    for (resource, filename) in [("drawable", "star.xml"), ("drawable-xxxhdpi", "star.png")] {
        let dir = root.join(resource).join("project");
        let other = root.join(resource).join("other");
        let folder = dir.join(resource);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join(filename), b"keep").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&other, &folder).unwrap();
        #[cfg(windows)]
        {
            let made = std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(&folder).arg(&other).output().unwrap();
            assert!(made.status.success(), "could not create the directory junction");
        }
        let roots = std::sync::Arc::new(crate::file_access::Roots::new(&[], &[root.to_string_lossy().into_owned()]).unwrap());
        for confined in [false, true] {
            for vectors in [false, true] {
                let p = json!({"ids": [icon], "layout": "android", "dir": dir, "vectorDrawables": vectors, "replace": true});
                let r = crate::file_access::confined(confined.then_some(&roots), || s.execute("file.exportLayers", &p));
                assert!(r.is_err(), "{resource}, confined {confined}, vectors {vectors}");
                assert_eq!(std::fs::read(other.join(filename)).unwrap(), b"keep");
                assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
                assert!(folder.join(filename).is_file());
            }
        }
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_layout_zips_like_the_flat_export() {
    let mut s = Session::new();
    let id = layer(&mut s, "Logo");
    let r = ex(&mut s, "file.exportLayers", json!({"ids": [id], "layout": "ios", "zip": true}));
    assert!(r["data"].as_str().is_some_and(|d| !d.is_empty()));
    assert!(names(&r).contains(&"logo.imageset/Contents.json"));
}

#[test]
fn an_unknown_layout_or_one_with_assets_is_refused() {
    let mut s = Session::new();
    let id = layer(&mut s, "Logo");
    assert!(s.execute("file.exportLayers", &json!({"ids": [id], "layout": "windows"})).is_err());
    assert!(s.execute("file.exportLayers", &json!({"ids": [id], "layout": "ios", "assets": true})).is_err());
    // `flat` is the layers' own settings, as before: none here.
    assert!(s.execute("file.exportLayers", &json!({"ids": [id], "layout": "flat"})).is_err());
}

#[test]
fn an_ios_image_sets_contents_list_counts_toward_the_file_limit() {
    // 251 image sets of four files each pass the 1000-file limit only with their Contents.json.
    let mut s = Session::new();
    let ids: Vec<NodeId> =
        (0..251).map(|i| id_of(&ex(&mut s, "shape.rectangle", json!({"x": i * 12, "y": 0, "width": 10, "height": 10}))["id"]).unwrap()).collect();
    let r = ex(&mut s, "file.exportLayers", json!({"ids": ids, "layout": "ios", "zip": true}));
    let (files, skipped) = (names(&r).len(), r["skipped"].as_u64().unwrap() as usize);
    assert!(skipped > 0 && files <= 1000, "{files} files, {skipped} layers left out");
    assert_eq!(files, 4 * (ids.len() - skipped), "every image set written is whole");
}
