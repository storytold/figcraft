//! Stickers' pictures: every part reads as path data and lies on its sticker's backing, and a
//! sticker is found by its id or its name.

use figcraft_geom::{BezPath, Rect, Shape};

use crate::{STICKER_SIZE, Sticker};

#[test]
fn every_part_reads_and_lies_on_the_backing_inside_the_box() {
    let square = Rect::new(0.0, 0.0, STICKER_SIZE, STICKER_SIZE);
    for k in Sticker::ALL {
        let boxes: Vec<Rect> =
            k.parts().iter().map(|p| BezPath::from_svg(p.d).unwrap_or_else(|e| panic!("{}: {e}", k.id())).bounding_box()).collect();
        let (backing, picture) = boxes.split_first().expect("a backing and a picture");
        assert!(!picture.is_empty(), "{}", k.id());
        assert!(square.union(*backing) == square, "{}: the backing fits the box", k.id());
        for b in picture {
            assert!(backing.union(*b) == *backing, "{}: {b:?} lies on the backing {backing:?}", k.id());
        }
    }
}

#[test]
fn a_sticker_is_found_by_its_id_or_name() {
    for k in Sticker::ALL {
        assert_eq!(Sticker::from_id(k.id()), Some(k));
        assert_eq!(Sticker::from_id(&k.label().to_uppercase()), Some(k));
    }
    assert_eq!(Sticker::from_id("skull"), None);
}
