//! Names people give themselves, made safe to show next to a decision. Anyone may type any name,
//! and the person hosting reads it before letting them in, so what they read must be what is there.

/// `name` as others may see it: trimmed, at most `max` characters, and nothing in it that doesn't
/// show. Left out are control characters, the marks that turn the text around them the other way
/// (a name could otherwise reorder the words of the sentence it stands in), and characters without
/// a shape of their own (a name could otherwise look like another's, or like no name, or carry
/// text only a program reads). Empty when nothing is left.
///
/// The joiners and variation selectors stay where they mean something: Persian and Indic names are
/// spelled with them, Mongolian letters and Chinese characters take another shape by them, and emoji
/// are built with them (see [`joins`]). The flags of England, Scotland and Wales are spelled with
/// invisible tag letters and become a black flag.
pub fn clean_name(name: &str, max: usize) -> String {
    let mut out = String::new();
    for c in name.chars().filter(|c| !c.is_control() && !unseen(*c)) {
        let after = out.chars().next_back();
        if joins(c) && !after.is_some_and(|p| p != c && shaped_by(p, c)) {
            continue;
        }
        out.push(c);
    }
    let cut: String = out.trim().chars().take(max).collect();
    cut.trim_end_matches(|c: char| c.is_whitespace() || matches!(c, '\u{200C}' | '\u{200D}')).to_string()
}

/// Shapes its neighbours: joiners and variation selectors, the Mongolian ones too.
fn joins(c: char) -> bool {
    matches!(c, '\u{200C}' | '\u{200D}' | '\u{180B}'..='\u{180D}' | '\u{180F}' | '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}')
}

/// Whether `c`, one of [`joins`], may change how `p` before it looks. It never does after a letter
/// of an alphabet that has no such shapes (Latin, Greek, Cyrillic: everything before Hebrew), where
/// it would only make a second name that looks like the first.
fn shaped_by(p: char, c: char) -> bool {
    match c {
        '\u{180B}'..='\u{180D}' | '\u{180F}' => matches!(p, '\u{1800}'..='\u{18AF}' | '\u{11660}'..='\u{1167F}'),
        // The signs that are also emoji (©, ®) are the exception.
        _ => p >= '\u{0590}' && !matches!(p, '\u{1E00}'..='\u{1FFF}') && !p.is_whitespace() || matches!(p, '©' | '®'),
    }
}

/// Never shows by itself, and no name is spelled with it (see [`clean_name`] for those that are).
fn unseen(c: char) -> bool {
    matches!(
        c,
        // Direction marks, embeddings, overrides and isolates.
        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
        // Soft hyphen, grapheme joiner, zero-width spaces, line and paragraph separators.
        | '\u{00AD}' | '\u{034F}' | '\u{180E}' | '\u{200B}' | '\u{2028}' | '\u{2029}' | '\u{FEFF}'
        // Invisible operators and the deprecated format characters.
        | '\u{2060}'..='\u{2065}' | '\u{206A}'..='\u{206F}' | '\u{FFF0}'..='\u{FFFB}'
        // Blank though they count as letters or signs: the Hangul fillers, the Khmer inherent
        // vowels and the Braille cell without dots.
        | '\u{2800}' | '\u{115F}' | '\u{1160}' | '\u{17B4}' | '\u{17B5}' | '\u{3164}' | '\u{FFA0}'
        // Shorthand and musical format controls, and the tag letters.
        | '\u{1BCA0}'..='\u{1BCA3}' | '\u{1D173}'..='\u{1D17A}' | '\u{E0000}'..='\u{E007F}'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_keeps_only_what_shows() {
        // Overrides and isolates would turn round the sentence the name stands in.
        assert_eq!(clean_name("Ada\u{202E}nioj ot sksa\u{202C}", 40), "Adanioj ot sksa");
        assert_eq!(clean_name("\u{2067}Ada\u{2069}\u{200F}", 40), "Ada");
        // Two names that look the same are the same.
        for twin in ["A\u{200B}da", "Ad\u{200D}a", "Ada\u{FEFF}", "A\u{00AD}da\u{FE0F}", " Ada\u{0007} ", "Ada\u{E0041}", "Ada\u{2800}"] {
            assert_eq!(clean_name(twin, 40), "Ada", "{twin:?}");
        }
        // Also in an alphabet whose letters aren't ASCII.
        for (twin, name) in [("Zoé\u{FE0F}", "Zoé"), ("Zo\u{200D}é\u{200C}", "Zoé"), ("Яна\u{180B}", "Яна"), ("Я\u{E0100}на", "Яна")]
        {
            assert_eq!(clean_name(twin, 40), name, "{twin:?}");
        }
        // A name with nothing to show is no name.
        for blank in ["\u{200B}\u{2060}", "\u{200D}\u{200C}", "\u{3164}", "\u{2800}\u{2800}", "\u{180B}", " \u{202E} "] {
            assert_eq!(clean_name(blank, 40), "", "{blank:?}");
        }
        assert_eq!(clean_name("Ada Lovelace", 4), "Ada", "cut, and trimmed again");
    }

    #[test]
    fn names_spelled_with_joiners_keep_them() {
        for name in [
            "علی\u{200C}رضا",
            "ශ\u{0DCA}\u{200D}රී",
            "👩\u{200D}🚀",
            "❤\u{FE0F}\u{200D}🔥",
            "José",
            "יעל",
            "山田",
            "\u{1820}\u{180B}",
            "葛\u{E0100}",
            "®\u{FE0F}",
        ] {
            assert_eq!(clean_name(name, 40), name);
        }
    }
}
