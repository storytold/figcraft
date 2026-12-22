//! Numbers in the Design panel's fields and the Inspect values read the UI language's way (a
//! decimal comma in German or French), and a field edited as shown keeps its value.

use crate::i18n::local_numbers_in;
use crate::widgets::{Typed, fmt_num, fmt_num_in, parse};

#[test]
fn a_number_shows_the_decimal_separator_of_each_language() {
    let (en, de, fr) = (fmt_num_in(1234.5, "en"), fmt_num_in(1234.5, "de"), fmt_num_in(1234.5, "fr"));
    assert_eq!(en, fmt_num(1234.5), "English keeps the point the value is written with");
    assert!(de.contains(',') && !de.contains('.'), "German writes a decimal comma: {de}");
    assert!(fr.contains(',') && !fr.contains('.'), "French writes a decimal comma: {fr}");
    // Only the separator changes: the digits read the same, with no grouping (fields show none).
    assert_eq!((en.as_str(), de.as_str(), fr.as_str()), ("1234.5", "1234,5", "1234,5"));
    // A whole number has no separator to change; a region of a language follows it.
    assert_eq!(fmt_num_in(1234.0, "de"), fmt_num_in(1234.0, "en"));
    assert_eq!(fmt_num_in(-0.25, "de-AT"), fmt_num_in(-0.25, "de"));
    // Latin American Spanish writes a point, Spain's Spanish a comma.
    assert_ne!(fmt_num_in(1.5, "es"), fmt_num_in(1.5, "es-419"));
    assert_eq!(fmt_num_in(1.5, "es-MX"), fmt_num_in(1.5, "en"));
}

#[test]
fn a_field_edited_as_shown_keeps_its_value() {
    for code in ["en", "de", "fr", "pt-BR", "ja"] {
        for v in [1234.5, -0.25, 0.0, 12.0, 99_999.99] {
            let shown = fmt_num_in(v, code);
            assert_eq!(parse(&shown, false), Some(Typed::Value(v)), "{v} shown as {shown} in {code}");
            assert_eq!(parse(&format!("{shown}%"), true), Some(Typed::Value(v)), "{shown}% in a percentage field");
        }
    }
}

#[test]
fn inspect_values_localize_their_numbers_but_not_css() {
    let shadow = "0 4 8.5 0 rgba(0, 0, 0, 0.25)";
    let de = local_numbers_in(shadow, "de");
    assert!(de.starts_with("0 4 8,5 0"), "the shadow's numbers take a comma: {de}");
    assert!(de.ends_with("rgba(0, 0, 0, 0.25)"), "a CSS colour stays as written: {de}");
    assert_eq!(local_numbers_in(shadow, "en"), shadow);
    // A point that isn't between digits (a sentence, a file name's extension) stays.
    assert_eq!(local_numbers_in("Auto (space between).", "fr"), "Auto (space between).");
    assert_eq!(local_numbers_in("icon.svg 1.5x", "fr"), "icon.svg 1,5x");
}
