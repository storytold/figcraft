//! Optional notes for generated snippets. Keep comments outside expressions, JSX and
//! component calls, where adding a comment can change the type or rendered content.
use super::{CodeLang, Document, NodeId};
use crate::annotations;
use std::fmt::Write as _;

/// The Inspect panel caches these separately because the draft snippet can change
/// without an edit to the document.
pub struct CodeComments(String);

impl CodeComments {
    /// Apply after unit conversion so notes stay verbatim. XML must start with its declaration.
    pub fn insert(&self, mut code: String) -> String {
        let start = if code.starts_with("<?xml ") { code.find('\n').map_or(0, |i| i + 1) } else { 0 };
        code.insert_str(start, &self.0);
        code
    }

    pub fn new(doc: &Document, root: NodeId, lang: CodeLang) -> Self {
        if lang == CodeLang::Raw {
            return Self(String::new());
        }
        let mut notes = String::new();
        let mut stack = vec![root];
        let mut visited = 0;
        'layers: while let Some(id) = stack.pop() {
            visited += 1;
            if visited > 200_000 {
                comment(&mut notes, lang, "Further layers omitted");
                break;
            }
            let Some(node) = doc.node(id) else { continue };
            if id != root && !node.visible {
                continue;
            }
            for a in &node.annotations {
                let mut line = format!("{} (#{}): ", node.name, id.0);
                if let Some(category) = annotations::category_of(doc, a) {
                    let _ = write!(line, "{}: ", category.name);
                }
                line.push_str(&a.label);
                for (p, value) in annotations::pinned(doc, id, a) {
                    let _ = write!(line, " [{}: {}]", p.label, value.as_ref().map_or("—", |v| v.value.as_str()));
                }
                if notes.len().saturating_add(line.len()) > 1024 * 1024 {
                    comment(&mut notes, lang, "Further annotations omitted");
                    break 'layers;
                }
                comment(&mut notes, lang, &line);
            }
            if lang != CodeLang::Css {
                stack.extend(node.children.iter().rev().copied());
            }
        }
        Self(notes)
    }
}

fn comment(out: &mut String, lang: CodeLang, text: &str) {
    // Layer names, category names and pinned values are user data too. Keep each note
    // on one line even for JS and C# line separators, and exclude invalid XML characters.
    let text = text.replace(|c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}' | '\u{fffe}' | '\u{ffff}'), " ");
    match lang {
        CodeLang::Css => {
            let _ = writeln!(out, "/* {} */", text.replace("*/", "* /"));
        }
        CodeLang::Html | CodeLang::Vue | CodeLang::AndroidXml => {
            // XML forbids even a pair of adjacent hyphens, including in longer runs.
            out.push_str("<!-- ");
            for c in text.chars() {
                if c == '-' && out.ends_with('-') {
                    out.push(' ');
                }
                out.push(c);
            }
            out.push_str(" -->\n");
        }
        _ => {
            let _ = writeln!(out, "// {text}");
        }
    }
}
