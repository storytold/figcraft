//! A flow's description, written in Markdown: `**bold**`, `*italics*`, numbered and bulleted
//! lists and `[links](https://…)`, drawn formatted where the presentation lists its flows so
//! participant instructions stay readable. A description with no marks reads as it is written.

use egui::{Color32, FontId, RichText, Ui};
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

/// Whether a description's link opens: only a secure web address does.
fn https(url: &str) -> bool {
    url.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("https://")) && url.len() > 8
}

/// `inline` cut where its styles start and end.
fn runs(inline: &MdInline) -> Vec<Run> {
    let chars: Vec<char> = inline.text.chars().collect();
    let mut cuts: Vec<usize> = inline.spans.iter().flat_map(|s| [s.0, s.1]).chain([0, chars.len()]).filter(|c| *c <= chars.len()).collect();
    cuts.sort_unstable();
    cuts.dedup();
    cuts.windows(2)
        .filter_map(|w| {
            let (&a, &b) = (w.first()?, w.get(1)?);
            let mut run = Run { text: chars.get(a..b)?.iter().collect(), ..Run::default() };
            for (_, _, style) in inline.spans.iter().filter(|s| s.0 <= a && b <= s.1) {
                match style {
                    MdStyle::Strong => run.strong = true,
                    MdStyle::Emphasis => run.emphasis = true,
                    MdStyle::Code => run.code = true,
                    MdStyle::Link(url) if https(url) => run.link = Some(url.clone()),
                    MdStyle::Link(_) => {}
                }
            }
            Some(run)
        })
        .collect()
}

/// Description `src` as plain text, its lines (list markers kept) joined by `sep`: for a tooltip,
/// or a one-line summary.
pub(crate) fn flow_description_plain(src: &str, sep: &str) -> String {
    let line = |l: &Line| if l.marker.is_empty() { l.inline.text.clone() } else { format!("{} {}", l.marker, l.inline.text) };
    lines(src).iter().map(line).collect::<Vec<_>>().join("\n").replace('\n', sep)
}

/// Draw description `src` formatted, wrapped to the width `ui` has, in `size` and `color`.
/// Returns the link the viewer clicked or pressed, to open through the link notice.
pub(super) fn flow_description(ui: &mut Ui, src: &str, size: f32, color: Color32) -> Option<String> {
    let link_color = Tokens::get(ui.ctx()).accent_text;
    let mut clicked = None;
    for line in lines(src) {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(f32::from(line.level) * size * 1.5);
            if !line.marker.is_empty() {
                ui.label(RichText::new(format!("{} ", line.marker)).font(regular(size)).color(color));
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
                            if ui.link(text.color(link_color).underline()).on_hover_text(url.as_str()).clicked() {
                                clicked = Some(url);
                            }
                        }
                        None => {
                            ui.label(text);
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

    #[test]
    fn a_plain_description_reads_as_written() {
        assert_eq!(flow_description_plain("Sign up for the beta", "\n"), "Sign up for the beta");
        // Lines the author typed stay lines.
        assert_eq!(flow_description_plain("Start here.\nThen check out.", "\n"), "Start here.\nThen check out.");
    }

    #[test]
    fn numbered_steps_keep_their_numbers_and_bold_its_emphasis() {
        let src = "1. Open **Settings**\n2. Read [the guide](https://example.com/guide)";
        assert_eq!(flow_description_plain(src, "\n"), "1. Open Settings\n2. Read the guide");
        let ls = lines(src);
        let first = runs(&ls[0].inline);
        assert!(first.iter().any(|r| r.text == "Settings" && r.strong));
        assert!(first.iter().any(|r| r.text.starts_with("Open") && !r.strong));
        let second = runs(&ls[1].inline);
        assert!(second.iter().any(|r| r.text == "the guide" && r.link.as_deref() == Some("https://example.com/guide")));
    }

    #[test]
    fn only_secure_web_links_open() {
        for src in ["[x](http://example.com)", "[x](javascript:alert(1))", "[x](file:///etc/passwd)", "[x](https://)", "[x](figcraft://node/1:2)"] {
            let ls = lines(src);
            assert!(runs(&ls[0].inline).iter().all(|r| r.link.is_none()), "{src}");
        }
        let ls = lines("[x](HTTPS://example.com)");
        assert!(runs(&ls[0].inline).iter().any(|r| r.link.is_some()));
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
