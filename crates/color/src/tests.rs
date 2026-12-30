use super::*;

#[test]
fn hex_roundtrip_and_shorthands() {
    assert_eq!(Color::from_hex("#0D99FF").unwrap().to_hex(), "0D99FF");
    assert_eq!(Color::from_hex("f").unwrap().to_hex(), "FFFFFF");
    assert_eq!(Color::from_hex("ab").unwrap().to_hex(), "ABABAB");
    assert_eq!(Color::from_hex("abc").unwrap().to_hex(), "AABBCC");
    assert_eq!(Color::from_hex("FF000080").unwrap().to_rgba8(), [255, 0, 0, 128]);
    assert!(Color::from_hex("xyz").is_none());
    assert!(Color::from_hex("12345").is_none());
}

#[test]
fn css_parsing() {
    assert_eq!(Color::parse_css("rgb(255, 0, 0)").unwrap().to_hex(), "FF0000");
    assert_eq!(Color::parse_css("rgba(0 0 255 / 50%)").unwrap().to_rgba8(), [0, 0, 255, 128]);
    assert_eq!(Color::parse_css("hsl(120, 100%, 50%)").unwrap().to_hex(), "00FF00");
    assert_eq!(Color::parse_css("white").unwrap(), Color::WHITE);
    assert_eq!(Color::parse_css("RebeccaPurple").unwrap().to_hex(), "663399");
    assert_eq!(Color::parse_css("transparent").unwrap(), Color::TRANSPARENT);
}

#[test]
fn colour_fields_take_names() {
    assert_eq!(Color::from_hex_or_name("red").unwrap().to_css_hex(), "#FF0000");
    assert_eq!(Color::from_hex_or_name(" Cornflower Blue ").unwrap().to_hex(), "6495ED");
    assert_eq!(Color::from_hex_or_name("darkblue").unwrap().to_rgba8(), [0, 0, 139, 255]);
    // Hex wins: every digit string still reads as hex.
    assert_eq!(Color::from_hex_or_name("abc").unwrap().to_hex(), "AABBCC");
    assert_eq!(Color::from_hex_or_name("#0D99FF").unwrap().to_hex(), "0D99FF");
    // Names are opaque; `transparent` is not a field colour.
    assert!(Color::from_hex_or_name("transparent").is_none());
    for junk in ["", "#", "redd", "re d d", "12345", "\u{0}", "🟥", &"x".repeat(100_000)] {
        assert!(Color::from_hex_or_name(junk).is_none(), "{junk:?}");
    }
}

#[test]
fn hsb_roundtrip() {
    for hex in ["0D99FF", "F24822", "14AE5C", "000000", "FFFFFF", "808080", "9747FF"] {
        let c = Color::from_hex(hex).unwrap();
        assert_eq!(Hsb::from_color(c).to_color().to_hex(), hex);
        assert_eq!(Hsl::from_color(c).to_color().to_hex(), hex);
    }
}

#[test]
fn gradient_sampling() {
    let g = Gradient {
        kind: GradientKind::Linear,
        stops: vec![ColorStop { position: 1.0, color: Color::WHITE }, ColorStop { position: 0.0, color: Color::BLACK }],
        from: (0.0, 0.0),
        to: (1.0, 0.0),
        width: (0.0, 1.0),
    };
    assert_eq!(g.sample(0.0), Color::BLACK);
    assert_eq!(g.sample(1.0), Color::WHITE);
    assert_eq!(g.sample(0.5).to_hex(), "808080");
}

#[test]
fn sampling_sorted_stops_matches_a_scan() {
    // The scan `sample` used to make: the first stop at or past `t`, mixed with the one before.
    fn scan(stops: &[ColorStop], t: f32) -> Color {
        let t = if t.is_nan() { 0.0 } else { t.clamp(0.0, 1.0) };
        let mut prev = stops[0];
        if t <= prev.position {
            return prev.color;
        }
        for s in &stops[1..] {
            if t <= s.position {
                let span = s.position - prev.position;
                let f = if span > 1e-6 { (t - prev.position) / span } else { 1.0 };
                return prev.color.lerp(s.color, f);
            }
            prev = *s;
        }
        prev.color
    }
    let grey = |v: f32| Color { r: v, g: v, b: v, a: 1.0 };
    let positions = [0.3, 0.0, 0.3, 1.0, 0.7, f32::NAN, 0.5, 0.5, 0.9];
    let g = Gradient {
        kind: GradientKind::Diamond,
        stops: positions.iter().enumerate().map(|(i, p)| ColorStop { position: *p, color: grey(i as f32 / 10.0) }).collect(),
        from: (0.5, 0.5),
        to: (1.0, 0.5),
        width: (0.5, 1.0),
    };
    let sorted = g.sorted_stops();
    for i in -10..=110 {
        let t = i as f32 / 100.0;
        assert_eq!(sample_sorted(&sorted, t), scan(&sorted, t), "t = {t}");
        assert_eq!(g.sample(t), scan(&sorted, t), "t = {t}");
    }
    assert_eq!(sample_sorted(&sorted, f32::NAN), scan(&sorted, f32::NAN));
    assert_eq!(sample_sorted(&[], 0.5), Color::BLACK);
}

#[test]
fn paint_serde_shape() {
    let p = Paint::solid(Color::from_hex("FF0000").unwrap());
    let j = serde_json::to_value(&p).unwrap();
    assert_eq!(j["type"], "solid");
    let back: Paint = serde_json::from_value(j).unwrap();
    assert_eq!(back, p);
    let g: Paint = serde_json::from_str(r#"{"type":"gradient","kind":"radial","stops":[],"from":[0.5,0.5],"to":[1,0.5],"width":[0.5,1]}"#).unwrap();
    assert!(matches!(g.kind, PaintKind::Gradient(_)));
}

#[test]
fn blend_names() {
    assert_eq!(BlendMode::from_name("multiply"), Some(BlendMode::Multiply));
    assert_eq!(BlendMode::from_name("Color burn"), Some(BlendMode::ColorBurn));
    assert_eq!(BlendMode::from_name("PASS_THROUGH"), Some(BlendMode::PassThrough));
}

#[test]
fn nan_inputs_are_sanitized() {
    let c = Color::new(f32::NAN, 2.0, -1.0, f32::INFINITY);
    assert_eq!(c.to_rgba8(), [0, 255, 0, 255]);
}

#[test]
fn colour_deserializes_from_many_forms() {
    let a: Color = serde_json::from_str("\"#FF0000\"").unwrap();
    let b: Color = serde_json::from_str("{\"r\":1,\"g\":0,\"b\":0}").unwrap();
    let c: Color = serde_json::from_str("[1,0,0,1]").unwrap();
    assert_eq!(a, b);
    assert_eq!(b, c);
    assert!(serde_json::from_str::<Color>("\"nope\"").is_err());
}

#[test]
fn crop_defaults_to_fill_and_roundtrips() {
    let img = ImagePaint {
        image: String::new(),
        scale_mode: ImageScaleMode::Crop,
        scale: 1.0,
        rotation: 0,
        crop: None,
        tile_transform: IDENTITY6,
        filters: ImageFilters::default(),
        rendition: None,
        video: Default::default(),
        alt: String::new(),
    };
    // A 200×100 image in a 100×100 box: Fill scales to 100 tall, 200 wide, centred → x from -0.5 to 1.5.
    let c = img.effective_crop(200.0, 100.0, 100.0, 100.0);
    let (x0, y0, x1, y1) = ImagePaint::crop_rect(c);
    assert!((x0 + 0.5).abs() < 1e-9 && (x1 - 1.5).abs() < 1e-9 && y0.abs() < 1e-9 && (y1 - 1.0).abs() < 1e-9);
    let back = ImagePaint::crop_from_rect(x0, y0, x1, y1);
    for (a, b) in back.iter().zip(c.iter()) {
        assert!((a - b).abs() < 1e-9);
    }
}

#[test]
fn infinite_channels_clamp() {
    let c = Color::parse_css("rgb(1e40, 0, 0)").unwrap();
    assert_eq!(c.r, 1.0);
    let c = Color::new(f32::INFINITY, f32::NEG_INFINITY, f32::NAN, f32::INFINITY);
    assert_eq!((c.r, c.g, c.b, c.a), (1.0, 0.0, 0.0, 1.0));
}

#[test]
fn hex_allows_at_most_one_leading_hash() {
    assert!(Color::from_hex("##ff0000").is_none());
    assert!(Color::from_hex("###fff").is_none());
    assert!(Color::from_hex_or_name("##ff0000").is_none());
    assert_eq!(Color::from_hex("#ff0000").unwrap().to_hex(), "FF0000");
    assert_eq!(Color::from_hex("ff0000").unwrap().to_hex(), "FF0000");
}

#[test]
fn malformed_alpha_or_extra_args_rejected() {
    assert_eq!(Color::parse_css("rgba(0,0,0,abc)"), None);
    assert_eq!(Color::parse_css("hsla(0,0%,0%,abc)"), None);
    assert_eq!(Color::parse_css("rgb(1,2,3,4,5)"), None);
    assert_eq!(Color::parse_css("hsl(0,0%,0%,0.5,1)"), None);
    assert_eq!(Color::parse_css("rgb(1,2,3)").unwrap().a, 1.0);
    assert_eq!(Color::parse_css("rgba(1,2,3,0.5)").unwrap().a, 0.5);
}

#[test]
fn to_css_round_trips_every_alpha() {
    for a in 0..=255u8 {
        let c = Color::from_rgba8(10, 20, 30, a);
        assert_eq!(Color::parse_css(&c.to_css()).unwrap().to_rgba8(), c.to_rgba8(), "alpha {a}: {}", c.to_css());
    }
}

#[test]
fn css_hsl_rejects_non_finite() {
    for s in ["hsl(nan,50%,50%)", "hsl(inf,50%,50%)", "hsl(0,inf%,50%)", "hsl(0,50%,infinity%)", "hsla(120,50%,50%,nan)"] {
        assert_eq!(Color::parse_css(s), None, "{s}");
    }
}

#[test]
fn css_rejects_empty_arguments() {
    for s in ["rgb(255,,0,0)", "rgb(,1,2,3)", "rgb(1,2,3,)", "hsl(10,,50%,50%)", "rgb(1,2,,)", "oklch(0.5,,0.1,20)"] {
        assert_eq!(Color::parse_css(s), None, "{s}");
    }
    assert!(Color::parse_css("rgb(255 0 0 / 50%)").is_some());
    assert!(Color::parse_css("hsl(120deg 50% 50%)").is_some());
}

#[test]
fn css_rgb_rejects_non_numeric_channels() {
    // `nan`, `inf` and `infinity` are identifiers, not CSS numbers; the hsl(), lch() and oklch()
    // branches and the alpha already refuse them, and so must rgb() channels (which previously read
    // `rgb(nan, 0, 0)` as black and `rgb(inf, 0, 0)` as red).
    for s in ["rgb(nan, 0, 0)", "rgb(inf, 0, 0)", "rgb(0, 0, infinity)", "rgb(-inf, 0, 0)", "rgb(nan%, 0, 0)", "rgb(NaN 0 0)", "rgba(0, 0, 0, inf)"] {
        assert_eq!(Color::parse_css(s), None, "{s}");
    }
    // A genuine number that overflows f32 is still a number and clamps (CSS Color 4 §5.1).
    assert_eq!(Color::parse_css("rgb(1e40, -1e40, 0)").unwrap().to_rgba8(), [255, 0, 0, 255]);
    assert_eq!(Color::parse_css("rgb(+255, .5%, 1E2)").unwrap().to_rgba8(), [255, 1, 100, 255]);
}

#[test]
fn css_hsl_takes_every_hue_unit() {
    // CSS Color 4 §4.3: `<hue> = <number> | <angle>`, so turn, grad and rad are as valid as deg.
    let cyan = Color::parse_css("hsl(180, 100%, 50%)").unwrap();
    assert_eq!(cyan.to_hex(), "00FFFF");
    let units =
        ["hsl(0.5turn, 100%, 50%)", "hsl(200grad 100% 50%)", "hsl(3.1415927rad 100% 50%)", "hsl(180deg 100% 50%)", "hsla(-0.5turn, 100%, 50%, 1)"];
    for s in units {
        assert_eq!(Color::parse_css(s).map(|c| c.to_hex()), Some(cyan.to_hex()), "{s}");
    }
    // One unit only: a repeated or stray unit is not a dimension.
    for s in ["hsl(120degdeg, 100%, 50%)", "hsl(120, 100%%, 50%)", "hsl(0.5turndeg 100% 50%)", "hsl(deg 100% 50%)"] {
        assert_eq!(Color::parse_css(s), None, "{s}");
    }
}

#[test]
fn css_none_is_zero_in_every_function() {
    // CSS Color 4 §4.4: every modern-syntax component may be `none`, and outside interpolation a
    // missing component "behaves as a zero value" -- including a missing alpha, which renders
    // fully transparent.
    assert_eq!(Color::parse_css("rgb(none 0 0)").unwrap().to_rgba8(), [0, 0, 0, 255]);
    assert_eq!(Color::parse_css("rgb(255 none none)").unwrap().to_rgba8(), [255, 0, 0, 255]);
    assert_eq!(Color::parse_css("rgb(255 0 0 / none)").unwrap().to_rgba8(), [255, 0, 0, 0]);
    assert_eq!(Color::parse_css("hsl(none 100% 50%)").unwrap().to_hex(), "FF0000");
    assert_eq!(Color::parse_css("hsl(120 none 50%)").unwrap().to_hex(), "808080");
    assert_eq!(Color::parse_css("hsl(120 100% none)").unwrap().to_hex(), "000000");
    assert_eq!(Color::parse_css("hsl(120 100% 50% / none)").unwrap().to_rgba8(), [0, 255, 0, 0]);
    assert_eq!(Color::parse_css("oklch(0.5 0.1 20 / none)").unwrap().a, 0.0);
    assert_eq!(Color::parse_css("lch(50 50 50 / none)").unwrap().a, 0.0);
    // An omitted alpha still defaults to opaque.
    assert_eq!(Color::parse_css("rgb(none none none)").unwrap().a, 1.0);
}

#[test]
fn to_css_keeps_the_8_bit_alpha_for_any_alpha() {
    // Three decimals of the alpha can still round across an 8-bit step (0.0055 -> "0.006" reads
    // back as 2/255, not 1/255); the text must always read back to the same 8-bit alpha.
    for i in 0..=10_000u32 {
        let a = i as f32 / 10_000.0;
        let c = Color::new(0.1, 0.2, 0.3, a);
        let css = c.to_css();
        assert_eq!(Color::parse_css(&css).map(|b| b.to_rgba8()), Some(c.to_rgba8()), "alpha {a}: {css}");
    }
    let c = Color::new(0.1, 0.2, 0.3, 0.0055);
    assert_eq!(Color::parse_css(&c.to_css()).unwrap().to_rgba8()[3], 1, "{}", c.to_css());
    // Still the short forms where they are exact.
    assert_eq!(Color::new(1.0, 0.0, 0.0, 0.5).to_css(), "rgba(255, 0, 0, 0.50)");
    assert_eq!(Color::from_rgba8(255, 0, 0, 85).to_css(), "rgba(255, 0, 0, 0.333)");
}

#[test]
fn to_css_sanitizes_an_unclamped_alpha() {
    // The RGB channels go through `to_rgba8` and are sanitized; the alpha must be too, or a colour
    // built field-by-field prints `rgba(0, 0, 0, NaN)` / `rgba(0, 0, 0, -0.50)`, which is not CSS.
    for a in [f32::NAN, -0.5, f32::NEG_INFINITY] {
        let c = Color { r: 0.0, g: 0.0, b: 0.0, a };
        let css = c.to_css();
        assert_eq!(Color::parse_css(&css).map(|b| b.to_rgba8()), Some([0, 0, 0, 0]), "alpha {a}: {css}");
    }
    assert_eq!(Color { r: 1.0, g: 0.0, b: 0.0, a: f32::INFINITY }.to_css(), "#FF0000");
}

#[test]
fn css_hue_wraps_a_whole_turn_and_calc_is_not_a_number() {
    // A hue is an angle (CSS Color 4 §4.3): a whole turn (360, 1turn, 400grad, 2 pi rad) is 0 and a
    // negative hue counts back from it, in hsl() and in the polar spaces alike. `calc()` is not
    // read, so `calc(NaN)` and `calc(infinity)` are refused like any other non-number rather than
    // read as 0 or clamped.
    let red = Color::parse_css("hsl(0 100% 50%)").unwrap().to_rgba8();
    for s in ["hsl(360 100% 50%)", "hsl(1turn 100% 50%)", "hsl(400grad 100% 50%)", "hsl(6.2831855rad 100% 50%)", "hsl(-1turn 100% 50%)"] {
        assert_eq!(Color::parse_css(s).map(|c| c.to_rgba8()), Some(red), "{s}");
    }
    let violet = Color::parse_css("hsl(270 100% 50%)").unwrap().to_rgba8();
    for s in ["hsl(-90deg 100% 50%)", "hsl(-0.25turn 100% 50%)", "hsl(-100grad 100% 50%)", "hsl(630 100% 50%)"] {
        assert_eq!(Color::parse_css(s).map(|c| c.to_rgba8()), Some(violet), "{s}");
    }
    assert_eq!(Color::parse_css("oklch(0.5 0.1 1turn)").map(|c| c.to_rgba8()), Color::parse_css("oklch(0.5 0.1 0)").map(|c| c.to_rgba8()));
    assert_eq!(Color::parse_css("lch(50 50 400grad)").map(|c| c.to_rgba8()), Color::parse_css("lch(50 50 0)").map(|c| c.to_rgba8()));
    assert_eq!(Color::parse_css("oklch(0.5 0.1 -90deg)").map(|c| c.to_rgba8()), Color::parse_css("oklch(0.5 0.1 270)").map(|c| c.to_rgba8()));
    for s in ["hsl(calc(NaN) 100% 50%)", "rgb(calc(infinity) 0 0)", "rgb(0 0 0 / calc(1))", "oklch(0.5 0.1 calc(20deg))", "hsl(calc(1turn) 100% 50%)"]
    {
        assert_eq!(Color::parse_css(s), None, "{s}");
    }
}

/// A crop that turns the picture a quarter (a boolean group's, #3423) becomes an upright one on a
/// turned image, covering the same part of the box, so the crop handles can edit it.
#[test]
fn a_quarter_turned_crop_folds_into_the_images_rotation() {
    // The image fills the left half of the box, turned a quarter: (x, y) -> (u, v) = (y, 1 - 2x).
    let turned = [0.0, -2.0, 1.0, 0.0, 0.0, 1.0];
    let mut img = ImagePaint {
        image: String::new(),
        scale_mode: ImageScaleMode::Crop,
        scale: 1.0,
        rotation: 0,
        crop: Some(turned),
        tile_transform: IDENTITY6,
        filters: ImageFilters::default(),
        rendition: None,
        video: Default::default(),
        alt: String::new(),
    };
    assert!(!ImagePaint::is_upright(turned));
    let covered = ImagePaint::image_bounds(turned);
    img.fold_quarter_turns();
    let upright = img.crop.unwrap_or_default();
    assert!(ImagePaint::is_upright(upright), "{upright:?}");
    assert_ne!(img.rotation, 0, "the turn is the image's own now");
    let near = |a: (f64, f64, f64, f64), b: (f64, f64, f64, f64)| [a.0 - b.0, a.1 - b.1, a.2 - b.2, a.3 - b.3].iter().all(|d| d.abs() < 1e-9);
    let rect = ImagePaint::crop_rect(upright);
    assert!(covered.is_some_and(|c| near(c, rect)), "{covered:?} became {rect:?}");
}

/// A crop that turns the picture a quarter and mirrors it (nothing on its diagonal) is kept as it
/// is, not swapped for the Fill placement; folding its turn out leaves it mirrored, which the crop
/// handles refuse.
#[test]
fn a_turned_and_mirrored_crop_is_kept_and_stays_mirrored() {
    // The image fills the left half of the box, transposed: (x, y) -> (u, v) = (y, 2x).
    let transposed = [0.0, 2.0, 1.0, 0.0, 0.0, 0.0];
    let mut img = ImagePaint {
        image: String::new(),
        scale_mode: ImageScaleMode::Crop,
        scale: 1.0,
        rotation: 0,
        crop: Some(transposed),
        tile_transform: IDENTITY6,
        filters: ImageFilters::default(),
        rendition: None,
        video: Default::default(),
        alt: String::new(),
    };
    assert_eq!(img.effective_crop(200.0, 100.0, 100.0, 100.0), transposed, "an invertible crop holds");
    let covered = ImagePaint::image_bounds(transposed);
    img.fold_quarter_turns();
    let folded = img.crop.unwrap_or_default();
    assert!(folded[1].abs() < 1e-12 && folded[2].abs() < 1e-12, "the turn is the image's own now: {folded:?}");
    assert!(!ImagePaint::is_upright(folded), "still mirrored: {folded:?}");
    assert_eq!(ImagePaint::image_bounds(folded), covered, "the picture covers the same part of the box");
}

#[test]
fn show_in_export_defaults_on_and_is_written_only_when_off() {
    let on = Paint::solid(Color::BLACK);
    let v = serde_json::to_value(&on).unwrap();
    assert!(v.get("showInExport").is_none(), "older files and readers see no new key");
    assert!(serde_json::from_value::<Paint>(v).unwrap().show_in_export, "a paint without the key exports");
    let off = Paint { show_in_export: false, ..on.clone() };
    let back: Paint = serde_json::from_value(serde_json::to_value(&off).unwrap()).unwrap();
    assert!(!back.show_in_export);
    assert_ne!(back, on, "the flag is part of what a paint is");
}
