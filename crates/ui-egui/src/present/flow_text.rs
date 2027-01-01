//! A flow's description. One marked formatted ([`Flow::formatted`]) is Markdown: `**bold**`,
//! `*italics*`, numbered and bulleted lists and `[links](https://…)`, drawn formatted where the
//! presentation lists its flows so participant instructions stay readable. Any other shows exactly
//! as written, as every description did before it could be formatted.

use crate::controls::EditorUi as _;
use egui::{Color32, FontId, RichText, TextWrapMode, Ui};
use figcraft_doc::proto::Flow;
use figcraft_doc::{MdBlock, MdInline, MdStyle, md_blocks, md_inline};

use crate::theme::{Tokens, regular, semibold};

/// A line of a description: its list marker (`1.`, `•` or none), its nesting and its text.
struct Line {
    marker: String,
    level: u8,
    inline: MdInline,
}

/// A stretch of a line set one way.
#[derive(Debug, Default, PartialEq, Eq)]
struct Run {
    text: String,
    strong: bool,
    emphasis: bool,
    code: bool,
    /// The `https` address it links to (a link to anything else shows as text).
    link: Option<String>,
}

/// The lines description `src` reads as.
fn lines(src: &str) -> Vec<Line> {
    // A line the author ended with Enter stays a line, as the field they typed it in shows it.
    let src: String = src.trim().lines().map(|l| format!("{l}  \n")).collect();
    let plain = |text: &str| Line { marker: String::new(), level: 0, inline: md_inline(text) };
    let mut out = Vec::new();
    for block in md_blocks(&src) {
        match block {
            MdBlock::Heading { text, .. } | MdBlock::Paragraph(text) => out.push(plain(&text)),
            MdBlock::List(items) => out.extend(items.into_iter().map(|it| Line {
                marker: if it.ordered { format!("{}.", it.number) } else { "•".to_string() },
                level: it.level,
                inline: md_inline(&it.text),
            })),
            // Shown as written, marks and all.
            MdBlock::Code { code, .. } => {
                let text = code.lines().map(str::trim_end).collect::<Vec<_>>().join("\n");
                out.push(Line { marker: String::new(), level: 0, inline: MdInline { text, spans: Vec::new() } });
            }
        }
    }
    out
}

/// Whether a description's link opens: only a secure web address that a document's links may open
/// ([`figcraft_engine::doc_urls::openable`]: it names a host, no control characters) does.
fn https(url: &str) -> bool {
    url.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("https://")) && figcraft_engine::doc_urls::openable(url)
}

/// `inline` cut where its styles start and end.
fn runs(inline: &MdInline) -> Vec<Run> {
    let chars: Vec<char> = inline.text.chars().collect();
    let n = chars.len();
    // Each span's start and end in order (an end before a start at the same place): one pass
    // keeps the spans open at each point, which nest, so only a few are open at a time.
    let mut edges: Vec<(usize, bool, usize)> =
        inline.spans.iter().enumerate().filter(|(_, s)| s.0 < s.1 && s.1 <= n).flat_map(|(k, s)| [(s.0, true, k), (s.1, false, k)]).collect();
    edges.sort_unstable();
    let mut edges = edges.into_iter().peekable();
    let (mut open, mut out, mut at) = (Vec::new(), Vec::new(), 0);
    loop {
        while let Some((_, starts, k)) = edges.next_if(|e| e.0 == at) {
            if starts {
                open.push(k);
            } else {
                open.retain(|o| *o != k);
            }
        }
        let next = edges.peek().map_or(n, |e| e.0);
        if next > at {
            let mut run = Run { text: chars.get(at..next).unwrap_or_default().iter().collect(), ..Run::default() };
            for style in open.iter().filter_map(|k| inline.spans.get(*k)).map(|s| &s.2) {
                match style {
                    MdStyle::Strong => run.strong = true,
                    MdStyle::Emphasis => run.emphasis = true,
                    MdStyle::Code => run.code = true,
                    MdStyle::Link(url) if https(url) => run.link = Some(url.clone()),
                    MdStyle::Link(_) => {}
                }
            }
            out.push(run);
        }
        if next >= n {
            return out;
        }
        at = next;
    }
}

/// Flow `f`'s description as plain text: a formatted one's lines (list markers kept) joined by
/// `sep`, for a tooltip or a one-line summary; any other as written, line breaks and all.
pub(crate) fn flow_description_plain(f: &Flow, sep: &str) -> String {
    if !f.formatted {
        return f.description.trim().to_string();
    }
    let line = |l: &Line| if l.marker.is_empty() { l.inline.text.clone() } else { format!("{} {}", l.marker, l.inline.text) };
    lines(&f.description).iter().map(line).collect::<Vec<_>>().join("\n").replace('\n', sep)
}

/// Draw flow `f`'s description, wrapped to the width `ui` has, in `size` and `color`. Returns the
/// link the viewer clicked or pressed, to open through the link notice.
pub(super) fn flow_description(ui: &mut Ui, f: &Flow, size: f32, color: Color32) -> Option<String> {
    // Menus keep their text on one line; instructions wrap to the menu's width.
    ui.style_mut().wrap_mode = Some(TextWrapMode::Wrap);
    if !f.formatted {
        ui.caption(RichText::new(f.description.trim()).font(regular(size)).color(color));
        return None;
    }
    let link_color = Tokens::get(ui.ctx()).accent_text;
    let mut clicked = None;
    for line in lines(&f.description) {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(f32::from(line.level) * size * 1.5);
            if !line.marker.is_empty() {
                ui.caption(RichText::new(format!("{} ", line.marker)).font(regular(size)).color(color));
            }
            // Wrapped lines of a list item hang under its text, not its marker.
            ui.horizontal_wrapped(|ui| {
                for run in runs(&line.inline) {
                    let font = if run.code {
                        FontId::monospace(size)
                    } else if run.strong {
                        semibold(size)
                    } else {
                        regular(size)
                    };
                    let mut text = RichText::new(run.text).font(font).color(color);
                    if run.emphasis {
                        text = text.italics();
                    }
                    match run.link {
                        // Underlined, so colour is not the only sign of a link.
                        Some(url) => {
                            if ui.link_action(text.color(link_color).underline()).on_hover_text(url.as_str()).clicked() {
                                clicked = Some(url);
                            }
                        }
                        None => {
                            // Keep egui::Label for inline runs in horizontal_wrapped so a run after bold or
                            // styled text continues on the same row instead of breaking onto a new line.
                            ui.add(egui::Label::new(text));
                        }
                    }
                }
            });
        });
    }
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flow(description: &str, formatted: bool) -> Flow {
        Flow { name: "Flow 1".into(), start: figcraft_doc::NodeId(1), description: description.into(), formatted }
    }

    #[test]
    fn a_plain_description_reads_exactly_as_written() {
        let src = "# Checkout\n\nPay with *any* card: [x](https://e.org)";
        assert_eq!(flow_description_plain(&flow(src, false), "\n"), src);
        assert_eq!(flow_description_plain(&flow(src, false), " "), src, "a one-line summary keeps its line breaks, as before");
    }

    #[test]
    fn a_formatted_description_keeps_the_lines_typed() {
        assert_eq!(flow_description_plain(&flow("Start here.\nThen check out.", true), "\n"), "Start here.\nThen check out.");
    }

    #[test]
    fn numbered_steps_keep_their_numbers_and_bold_its_emphasis() {
        let src = "1. Open **Settings**\n2. Read [the guide](https://example.com/guide)";
        assert_eq!(flow_description_plain(&flow(src, true), "\n"), "1. Open Settings\n2. Read the guide");
        let ls = lines(src);
        let first = runs(&ls[0].inline);
        assert!(first.iter().any(|r| r.text == "Settings" && r.strong));
        assert!(first.iter().any(|r| r.text.starts_with("Open") && !r.strong));
        let second = runs(&ls[1].inline);
        assert!(second.iter().any(|r| r.text == "the guide" && r.link.as_deref() == Some("https://example.com/guide")));
    }

    #[test]
    fn only_secure_web_links_open() {
        for src in [
            "[x](http://example.com)",
            "[x](javascript:alert(1))",
            "[x](file:///etc/passwd)",
            "[x](https://)",
            "[x](https:///guide)",
            "[x](figcraft://node/1:2)",
        ] {
            let ls = lines(src);
            assert!(runs(&ls[0].inline).iter().all(|r| r.link.is_none()), "{src}");
        }
        let ls = lines("[x](HTTPS://example.com) [y](https://example.com/Guide_(beta))");
        let links: Vec<_> = runs(&ls[0].inline).into_iter().filter_map(|r| r.link).collect();
        assert_eq!(links, ["HTTPS://example.com", "https://example.com/Guide_(beta)"]);
    }

    /// Many styled phrases in one paragraph: each becomes its own run, styled alone.
    #[test]
    fn many_styled_phrases_each_get_a_run() {
        let ls = lines(&"**b** i ".repeat(20_000));
        let rs = runs(&ls[0].inline);
        assert_eq!(rs.iter().filter(|r| r.strong).count(), 20_000);
        assert!(rs.iter().all(|r| r.strong == (r.text == "b")));
    }

    #[test]
    fn nested_styles_split_into_runs() {
        let ls = lines("a ***b*** [c **d**](https://e.org) f");
        let rs = runs(&ls[0].inline);
        let b = rs.iter().find(|r| r.text == "b").unwrap();
        assert!(b.strong && b.emphasis && b.link.is_none());
        let d = rs.iter().find(|r| r.text == "d").unwrap();
        assert!(d.strong && d.link.is_some());
        assert_eq!(rs.iter().map(|r| r.text.as_str()).collect::<String>(), "a b c d f");
    }
}
