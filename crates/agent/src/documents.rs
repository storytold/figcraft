//! The file's design-language documents: its Markdown document layers, where a team writes the
//! rules for its design (voice, spacing, which component to use when). A request carries them
//! with the design system, so the agent follows them without being asked to read them.

use figcraft_doc::{Document, Node};

/// The most characters one request carries for the documents, names, ids and notes included, even
/// when the rest of the request leaves more room.
pub const BUDGET: usize = 16_000;

/// The least room one document is given; past that many documents, the rest are only counted.
const MIN_SHARE: usize = 400;
/// Room kept for the closing note on documents left out.
const TAIL: usize = 120;
/// The most [`crate::neutral::clip`]'s marker adds beyond the length it is asked for.
const CLIP_MARKER: usize = 48;

/// The documents with any text, in page and layer order.
pub fn list(doc: &Document) -> Vec<(&Node, &str)> {
    doc.pages
        .iter()
        .flat_map(|p| doc.subtree(*p))
        .filter_map(|id| doc.node(id))
        .filter_map(|n| n.markdown.as_deref().filter(|md| !md.trim().is_empty()).map(|md| (n, md.as_str())))
        .collect()
}

/// The documents under their ids and names, in at most `room` bytes and never more than
/// [`BUDGET`]. `None` when the file has none, or when not even a note on them fits. Each gets an
/// even share; a longer one is shortened in the middle, and the model is told to read it whole
/// with the `design_documents` tool. Documents past the room are only counted.
pub fn context(doc: &Document, room: usize) -> Option<String> {
    let docs = list(doc);
    if docs.is_empty() {
        return None;
    }
    let budget = room.min(BUDGET);
    let mut text = String::from(
        "[The file's design-language documents: the team's rules for this design. Follow them in everything you make or change in this file. \
A document shortened or left out here is read with design_documents {id}.]",
    );
    let room = budget.saturating_sub(text.len() + TAIL);
    let shown = docs.len().min(room / MIN_SHARE);
    if let Some(share) = room.checked_div(shown) {
        for (n, md) in &docs[..shown] {
            // The id goes first, so shortening a long name never cuts it.
            let entry = format!("\n\nDocument id {} \"{}\":\n{md}", n.id.0, n.name);
            text.push_str(&if entry.len() <= share { entry } else { crate::neutral::clip(&entry, share - CLIP_MARKER) });
        }
    }
    if shown < docs.len() {
        text.push_str(&format!("\n\n[{} of the {} documents are not shown: list them with design_documents.]", docs.len() - shown, docs.len()));
    }
    (text.len() <= budget).then_some(text)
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
        assert!(context(s.doc().unwrap(), usize::MAX).is_none(), "an empty file has none to tell");
        let voice = document(&mut s, "# Voice\n\nShort sentences. No exclamation marks.");
        let spacing = document(&mut s, "# Spacing\n\n- 8 px steps\n- Cards: 16 px padding");
        let text = context(s.doc().unwrap(), usize::MAX).expect("told");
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
        let text = context(s.doc().unwrap(), usize::MAX).expect("told");
        assert!(text.len() <= BUDGET, "{} characters", text.len());
        assert!(text.contains("# Rules") && text.contains("The last rule."), "both ends of each are kept");
        let narrow = context(s.doc().unwrap(), 3_000).expect("told in less room");
        assert!(narrow.len() <= 3_000 && narrow.contains("The last rule."), "{} characters", narrow.len());
        assert!(context(s.doc().unwrap(), 100).is_none(), "nothing when not even the note fits");
    }

    #[test]
    fn many_documents_with_long_names_stay_inside_the_budget() {
        let mut s = figcraft_engine::Session::new();
        let name = "A very long document name ".repeat(40);
        for i in 0..200 {
            let id = document(&mut s, &format!("Rule {i}"));
            s.execute("node.set", &json!({"id": id, "props": {"name": name}})).expect("named");
        }
        let text = context(s.doc().unwrap(), usize::MAX).expect("told");
        assert!(text.len() <= BUDGET, "{} characters", text.len());
        assert!(text.contains("documents are not shown"), "the ones left out are counted");
    }
}
