//! The XML namespaces of a router's answer: which one an element is in, from the declarations on it
//! and around it. The prefix itself says nothing (a router picks any it likes), what it stands for
//! does.
//!
//! Invariants:
//! - A prefix nobody declared stands for nothing: an element behind it is in no namespace asked for.
//! - The innermost declaration of a prefix counts, and one never reaches past the element it is on.
//! - Attributes that can't be read declare nothing, and neither is anything inside them believed.

/// The declarations in force somewhere in an answer: prefix (empty for the default one) and
/// namespace, innermost last.
#[derive(Clone, Default)]
pub(super) struct Names<'a>(Vec<(&'a str, &'a str)>);

impl<'a> Names<'a> {
    /// Those in force inside an element with these `attributes`.
    pub(super) fn within(mut self, attributes: &'a str) -> Option<Self> {
        self.0.extend(declared(attributes)?);
        Some(self)
    }

    /// The same, if the element, written with `prefix`, is in `namespace`.
    pub(super) fn enter(self, namespace: &str, prefix: &str, attributes: &'a str) -> Option<Self> {
        let inside = self.within(attributes)?;
        let (_, found) = inside.0.iter().rev().find(|(p, _)| *p == prefix)?;
        (*found == namespace).then_some(inside)
    }
}

/// The namespaces an element with these `attributes` declares. None when they aren't all
/// `name="value"` (or `'value'`).
fn declared(attributes: &str) -> Option<Vec<(&str, &str)>> {
    let mut found = Vec::new();
    let mut rest = attributes.trim();
    while !rest.is_empty() {
        let (name, after) = rest.split_once('=')?;
        let after = after.trim_start();
        let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let (value, after) = after[1..].split_once(quote)?;
        match name.trim_end() {
            "xmlns" => found.push(("", value)),
            name => found.extend(name.strip_prefix("xmlns:").map(|prefix| (prefix, value))),
        }
        rest = after.trim_start();
    }
    Some(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prefix_is_what_was_declared_for_it() {
        let outer = || Names::default().within(" xmlns:s=\"soap\" s:style='xmlns:u=\"no\"' xmlns = 'plain'").unwrap();
        let is = |namespace, prefix, attributes| outer().enter(namespace, prefix, attributes).is_some();
        assert!(is("soap", "s", "") && is("plain", "", ""));
        assert!(is("own", "s", " xmlns:s='own'") && !is("soap", "s", " xmlns:s='own'"), "the innermost counts");
        assert!(!is("no", "u", ""), "text in another attribute declares nothing");
        assert!(!is("soap", "u", "") && !is("soap", "", ""));
        for broken in [" xmlns:u=soap", " xmlns:u=\"soap", " x"] {
            assert!(!is("soap", "s", broken), "{broken}");
        }
    }
}
