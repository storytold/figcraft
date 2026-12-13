//! Chars linked to a text style follow its changes, except what they set themselves (#2435).

use crate::text::TextStyle;

fn style(font_style: &str) -> TextStyle {
    TextStyle { font_style: font_style.into(), ..TextStyle::default() }
}

#[test]
fn a_local_bold_keeps_its_weight_when_the_style_binds_one() {
    let old = style("Regular");
    let mut new = style("Regular");
    new.variations.insert("wght".into(), 400.0);
    new.variations.insert("wdth".into(), 90.0);

    let mut bold = style("Bold");
    bold.follow_text_style(&old, &new);
    assert_eq!(bold.font_style, "Bold");
    assert!(bold.weight() > 400, "Bold's own weight, not the style's 400: {}", bold.weight());
    assert_eq!(bold.variations.get("wdth"), Some(&90.0), "the style's other axes still reach it");
    // A later change of those axes reaches it too, though its weight axis differs from the style's.
    let mut newer = new.clone();
    newer.variations.insert("wdth".into(), 80.0);
    bold.follow_text_style(&new, &newer);
    assert_eq!(bold.variations.get("wdth"), Some(&80.0), "the second width change reaches it");
    assert!(bold.weight() > 400);

    let mut plain = style("Regular");
    plain.follow_text_style(&old, &new);
    assert_eq!(plain.weight(), 400, "chars that set nothing take the binding");
}
