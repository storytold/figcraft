//! Markdown documents: the blocks and inline styles a source reads as.

use crate::{CodeLanguage, MdBlock, MdItem, MdStyle, md_blocks, md_inline};

fn item(ordered: bool, level: u8, number: u32, text: &str) -> MdItem {
    MdItem { ordered, level, number, text: text.into() }
}

#[test]
fn headings_paragraphs_and_fenced_code_read_as_blocks() {
    let src = "# Voice\n\nWe write  \nplainly and\nbriefly.\n\nSpacing #\n========\n\n```rs\nfn main() {}\n\n```\n### C# ###\n~~~\nopen fence";
    assert_eq!(
        md_blocks(src),
        vec![
            MdBlock::Heading { level: 1, text: "Voice".into() },
            MdBlock::Paragraph("We write\nplainly and briefly.".into()),
            MdBlock::Heading { level: 1, text: "Spacing #".into() },
            MdBlock::Code { language: CodeLanguage::Rust, code: "fn main() {}\n".into() },
            MdBlock::Heading { level: 3, text: "C#".into() },
            MdBlock::Code { language: CodeLanguage::PlainText, code: "open fence".into() },
        ]
    );
}

#[test]
fn indented_fence_like_lines_stay_inside_fenced_code() {
    for fence in ["```", "~~~"] {
        let source = format!("{fence}rs\nlet before = 1;\n    {fence}\n\t{fence}\nlet after = 2;\n   {fence}\nOutside");
        let code = format!("let before = 1;\n    {fence}\n\t{fence}\nlet after = 2;");
        assert_eq!(md_blocks(&source), vec![MdBlock::Code { language: CodeLanguage::Rust, code }, MdBlock::Paragraph("Outside".into())]);
    }
}

#[test]
fn what_starts_no_block_shows_as_written() {
    let src = "#hashtag\n> a quote\n\n---\n\n    # indented";
    assert_eq!(
        md_blocks(src),
        vec![MdBlock::Paragraph("#hashtag > a quote".into()), MdBlock::Paragraph("---".into()), MdBlock::Paragraph("# indented".into())]
    );
}

#[test]
fn lists_nest_by_indent_and_keep_their_numbers() {
    let src = "- Buttons\n    * Primary\n      goes first\n    * Secondary\n\n- Inputs\n3. Third\n4) Fourth\n\nAfter";
    assert_eq!(
        md_blocks(src),
        vec![
            MdBlock::List(vec![
                item(false, 0, 0, "Buttons"),
                item(false, 1, 0, "Primary goes first"),
                item(false, 1, 0, "Secondary"),
                item(false, 0, 0, "Inputs"),
                item(true, 0, 3, "Third"),
                item(true, 0, 4, "Fourth"),
            ]),
            MdBlock::Paragraph("After".into()),
        ]
    );
}

#[test]
fn inline_marks_style_the_text_between_them() {
    let r = md_inline("Use **bold *and* italic**, `code`, [the kit](https://example.com \"t\") and snake_case_names.");
    assert_eq!(r.text, "Use bold and italic, code, the kit and snake_case_names.");
    let at = |s: &str| {
        let start = r.text.find(s).map(|b| r.text[..b].chars().count()).unwrap();
        (start, start + s.chars().count())
    };
    let (b, i, c, l) = (at("bold and italic"), at("and"), at("code"), at("the kit"));
    assert!(r.spans.contains(&(b.0, b.1, MdStyle::Strong)));
    assert!(r.spans.contains(&(i.0, i.1, MdStyle::Emphasis)));
    assert!(r.spans.contains(&(c.0, c.1, MdStyle::Code)));
    assert!(r.spans.contains(&(l.0, l.1, MdStyle::Link("https://example.com".into()))));
    assert_eq!(r.spans.len(), 4, "snake_case is no emphasis: {:?}", r.spans);
}

#[test]
fn a_link_address_keeps_parentheses_that_pair_up() {
    let r = md_inline("[Guide](https://example.com/Guide_(beta)) and (more)");
    assert_eq!(r.text, "Guide and (more)");
    assert_eq!(r.spans, [(0, 5, MdStyle::Link("https://example.com/Guide_(beta)".into()))]);
    // With a title after it, the address keeps its parentheses and the title shows nowhere.
    let r = md_inline("[Guide](https://example.com/Guide_(beta) \"Participant (guide)\") next");
    assert_eq!(r.text, "Guide next");
    assert_eq!(r.spans, [(0, 5, MdStyle::Link("https://example.com/Guide_(beta)".into()))]);
    // One that doesn't pair up ends at the first `)`, as before.
    let r = md_inline("[a](https://e.org/x(y) z");
    assert_eq!(r.spans, [(0, 1, MdStyle::Link("https://e.org/x(y".into()))]);
}

#[test]
fn marks_without_a_partner_and_escaped_ones_show_as_written() {
    for (src, shown) in [("2 * 3 * 4", "2 * 3 * 4"), ("\\*not\\*", "*not*"), ("[x] (y)", "[x] (y)"), ("``a`", "``a`"), ("** a**", "** a**")] {
        let r = md_inline(src);
        assert_eq!(r.text, shown, "{src}");
        assert!(r.spans.is_empty(), "{src}: {:?}", r.spans);
    }
}

/// Hostile input: deep nesting and long runs of openers with no partner are read (each search for
/// a partner is remembered, so this is linear, not quadratic) and keep the spans inside the text.
#[test]
fn long_runs_of_openers_are_read() {
    for src in [
        "[".repeat(100_000),
        "*a ".repeat(50_000),
        "[a](".repeat(30_000),
        format!("{}x{}", "[".repeat(5_000), "](u)".repeat(5_000)),
        format!("{})", "[a](b(".repeat(30_000)),
        "[a](b()".repeat(30_000),
    ] {
        let r = md_inline(&src);
        assert!(r.text.chars().count() <= src.chars().count());
        assert!(r.spans.iter().all(|(a, b, _)| a < b && *b <= r.text.chars().count()));
    }
    let blank_lines = format!("- a{}", "\n".repeat(100_000));
    assert_eq!(md_blocks(&blank_lines).len(), 1);
}
