//! The file's design-language documents: its Markdown document layers, where a team writes the
//! rules for its design (voice, spacing, which component to use when). A request carries them
//! with the design system, so the agent follows them without being asked to read them.

use figcraft_doc::Document;

/// Characters of Markdown one request carries for all documents together. The smallest request
/// the conversation budget takes is 60 000 characters, and the selection, pages, design system
/// and the person's own words go with it.
pub const BUDGET: usize = 16_000;

/// The documents with any text, under their names and ids, in page and layer order. `None` when
/// the file has none. Each one gets an even share of [`BUDGET`]; a longer one is shortened in the
/// middle, and the model is told to read it whole with the `design_documents` tool.
pub fn context(doc: &Document) -> Option<String> {
    let docs: Vec<_> = doc
        .pages
        .iter()
        .flat_map(|p| doc.subtree(*p))
        .filter_map(|id| doc.node(id))
        .filter_map(|n| n.markdown.as_ref().filter(|md| !md.trim().is_empty()).map(|md| (n, md)))
        .collect();
    if docs.is_empty() {
        return None;
    }
    let share = BUDGET / docs.len();
    let mut text = String::from(
        "[The file's design-language documents: the team's rules for this design. Follow them in everything you make or change in this file. \
A document shortened here is read whole with design_documents {id}.]",
    );
    for (n, md) in docs {
        text.push_str(&format!("\n\nDocument \"{}\" id {}:\n{}", n.name, n.id.0, crate::neutral::clip(md, share)));
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn document(s: &mut figcraft_engine::Session, markdown: &str) -> u64 {
        s.execute("node.create", &json!({"type": "document", "markdown": markdown})).expect("created")["id"].as_u64().expect("id")
    }

    #[test]
    fn every_document_goes_whole_when_it_fits() {
        let mut s = figcraft_engine::Session::new();
        assert!(context(s.doc().unwrap()).is_none(), "an empty file has none to tell");
        let voice = document(&mut s, "# Voice\n\nShort sentences. No exclamation marks.");
        let spacing = document(&mut s, "# Spacing\n\n- 8 px steps\n- Cards: 16 px padding");
        let text = context(s.doc().unwrap()).expect("told");
        assert!(text.contains("Short sentences. No exclamation marks.") && text.contains("- Cards: 16 px padding"), "{text}");
        assert!(text.contains(&voice.to_string()) && text.contains(&spacing.to_string()), "each can be read whole by its id");
    }

    #[test]
    fn long_documents_stay_inside_the_budget() {
        let mut s = figcraft_engine::Session::new();
        let long = format!("# Rules\n\n{}\n\nThe last rule.", "Use the Button component for every action. ".repeat(2_000));
        assert!(long.len() > BUDGET);
        document(&mut s, &long);
        document(&mut s, &long);
        let text = context(s.doc().unwrap()).expect("told");
        assert!(text.len() < BUDGET + 1_000, "{} characters", text.len());
        assert!(text.contains("# Rules") && text.contains("The last rule."), "both ends of each are kept");
    }
}
