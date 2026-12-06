//! Spell check while editing text: misspelled words of the text layer being edited are underlined,
//! and a flagged word's context menu offers suggestions, Ignore and Add to dictionary.
//!
//! The words are checked by craft-libs' `craft-proof`, the suite's proofing crate (#2644): its
//! English is the craft-i18n Language data when the build embeds it (`CRAFT_I18N_DIR`), else an
//! installed Hunspell English or its own public-domain Moby word list. FigCraft adds no dictionary.
//! Each word's answer is cached, and the edited text's flagged words are worked out again only when
//! the document changes ([`Session::sync_spelling`]), never per frame.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use craft_proof::ProofLang;
use figcraft_doc::{Document, NodeId};
use serde_json::{Value, json};

use crate::cmd::{CommandSpec, ok};
use crate::params::{boolean, opt_id, opt_index, req_index, req_string};
use crate::{EngineError, Result, Session, bad, spec, textedit};

/// Spell-check state: the language, its answers so far and the words ignored until the app quits.
pub struct Spelling {
    /// The language words are checked in. English to start; `craft-proof` reads other languages
    /// from Language packs, so another one is a matter of choosing its [`ProofLang`] here.
    pub lang: ProofLang,
    /// Word → spelled right, as `craft-proof` answered in [`Spelling::lang`].
    known: HashMap<String, bool>,
    /// Lowercased words ignored for this run of the app (`text.ignoreWord`).
    ignored: HashSet<String>,
    /// The flagged words (char ranges) of text layer `NodeId` in that document.
    flagged: Option<(Arc<Document>, NodeId, Ranges)>,
}

impl Default for Spelling {
    fn default() -> Self {
        Self { lang: ProofLang::En, known: HashMap::new(), ignored: HashSet::new(), flagged: None }
    }
}

/// Char ranges of a text.
type Ranges = Vec<(usize, usize)>;

/// Most suggestions offered for a word.
pub const MAX_SUGGESTIONS: usize = 5;
/// Longest word added to the dictionary.
const MAX_WORD: usize = 64;
/// Most words in the dictionary, and in the cache of answers (emptied when full).
const MAX_DICTIONARY: usize = 10_000;
/// Most misspelled words `text.spellcheck` reports (each with its suggestions).
const MAX_REPORTED: usize = 200;

/// Is `c` a letter outside the Latin script? An English check passes over words with one: a name
/// in Cyrillic or a run of Chinese isn't an English misspelling.
fn non_latin(c: char) -> bool {
    c.is_alphabetic() && !(c < '\u{0250}' || ('\u{1E00}'..='\u{1EFF}').contains(&c))
}

/// Does the whitespace-delimited token around byte range `a..b` of `text` look like a web or
/// e-mail address (its words aren't checked)?
fn in_address(text: &str, a: usize, b: usize) -> bool {
    let start = text.get(..a).and_then(|t| t.char_indices().rev().find(|(_, c)| c.is_whitespace())).map_or(0, |(i, c)| i + c.len_utf8());
    let end = text.get(b..).and_then(|t| t.find(char::is_whitespace)).map_or(text.len(), |i| b + i);
    text.get(start..end).is_some_and(|t| t.contains("://") || t.contains('@') || t.starts_with("www."))
}

/// The words of `text` that a check looks at, as (char start, char end, word).
fn words(text: &str, lang: ProofLang) -> Vec<(usize, usize, &str)> {
    // Byte offset of each char: a word's byte bounds are char boundaries, so their char index is
    // the count of chars before them.
    let starts: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
    let char_at = |byte: usize| starts.partition_point(|&i| i < byte);
    craft_proof::words(text)
        .into_iter()
        .filter_map(|(a, b)| {
            let w = text.get(a..b)?;
            let skip = in_address(text, a, b) || (lang.is_english() && w.chars().any(non_latin));
            (!skip).then(|| (char_at(a), char_at(b), w))
        })
        .collect()
}

impl Session {
    /// Whether `word` should be flagged: `craft-proof` says it is misspelled in the checked
    /// language, and it isn't in the dictionary or ignored.
    fn is_misspelled(&mut self, word: &str) -> bool {
        let lower = word.to_lowercase();
        if self.prefs.dictionary.contains(&lower) || self.spelling.ignored.contains(&lower) {
            return false;
        }
        let sp = &mut self.spelling;
        if let Some(right) = sp.known.get(word) {
            return !*right;
        }
        if sp.known.len() >= MAX_DICTIONARY {
            sp.known.clear();
        }
        let right = craft_proof::is_correct_in(word, sp.lang);
        sp.known.insert(word.to_string(), right);
        !right
    }

    /// The misspelled words of `text`: (char start, char end, word).
    fn misspelled_words(&mut self, text: &str) -> Vec<(usize, usize, String)> {
        let lang = self.spelling.lang;
        words(text, lang).into_iter().filter(|(.., w)| self.is_misspelled(w)).map(|(a, b, w)| (a, b, w.to_string())).collect()
    }

    /// Work out the edited text's misspelled words again if the document changed (the UI calls it
    /// before drawing; cheap otherwise). Only the layer being edited is checked.
    pub fn sync_spelling(&mut self) {
        let edited = self.ds().ok().and_then(|ds| Some((ds.doc.clone(), ds.text_edit.as_ref()?.id)));
        let Some((doc, id)) = edited.filter(|_| self.prefs.spell_check) else {
            self.spelling.flagged = None;
            return;
        };
        if self.spelling.flagged.as_ref().is_some_and(|(d, i, _)| Arc::ptr_eq(d, &doc) && *i == id) {
            return;
        }
        let text = doc.node(id).and_then(|n| n.kind.text()).map(|t| t.characters.clone()).unwrap_or_default();
        let flagged = self.misspelled_words(&text).into_iter().map(|(a, b, _)| (a, b)).collect();
        self.spelling.flagged = Some((doc, id, flagged));
    }

    /// The misspelled words (char ranges) of the text being edited, as of the last
    /// [`Session::sync_spelling`].
    pub fn misspelled(&self) -> &[(usize, usize)] {
        self.spelling.flagged.as_ref().map_or(&[], |(_, _, f)| f)
    }

    /// Spelling suggestions for `word`, best first (at most [`MAX_SUGGESTIONS`]).
    fn suggestions(&self, word: &str) -> Vec<String> {
        craft_proof::suggest_in(word, MAX_SUGGESTIONS, self.spelling.lang)
    }
}

/// The text layer `text.spellcheck` and `text.replaceWord` act on: `id`, else the one being
/// edited, else the one selected text layer.
fn text_layer(s: &Session, cmd: &str, p: &Value) -> Result<(NodeId, String)> {
    let ds = s.ds()?;
    let id = match opt_id(cmd, p, "id")? {
        Some(id) => id,
        None => match (ds.text_edit.as_ref(), ds.selection.as_slice()) {
            (Some(te), _) => te.id,
            (None, [id]) => *id,
            _ => return Err(bad(cmd, "give `id`, edit a text layer or select one")),
        },
    };
    let text = ds.doc.node(id).ok_or_else(|| EngineError::Other(format!("{cmd}: no layer {id:?}")))?.kind.text();
    let text = text.ok_or_else(|| bad(cmd, "the layer isn't a text layer"))?;
    Ok((id, text.characters.clone()))
}

fn spellcheck(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "text.spellcheck";
    let (id, text) = text_layer(s, CMD, p)?;
    let index = opt_index(CMD, p, "index")?;
    let mut found = s.misspelled_words(&text);
    // A word ends where the next char starts: an index just after it counts (the caret there).
    if let Some(i) = index {
        found.retain(|(a, b, _)| (*a..=*b).contains(&i));
        found.truncate(1);
    }
    let truncated = found.len() > MAX_REPORTED;
    found.truncate(MAX_REPORTED);
    let words: Vec<Value> = found.into_iter().map(|(a, b, w)| json!({"word": w, "start": a, "end": b, "suggestions": s.suggestions(&w)})).collect();
    Ok(json!({"id": id, "language": s.spelling.lang.tag(), "words": words, "truncated": truncated}))
}

fn check_spelling(s: &mut Session, p: &Value) -> Result<Value> {
    let on = boolean(p, "on").unwrap_or(!s.prefs.spell_check);
    if on != s.prefs.spell_check {
        s.prefs.spell_check = on;
        s.prefs_unsaved = true;
    }
    s.spelling.flagged = None;
    Ok(json!({"on": on}))
}

fn replace_word(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "text.replaceWord";
    let with = req_string(CMD, p, "with")?;
    if with.trim().is_empty() || with.chars().any(char::is_control) {
        return Err(bad(CMD, "`with` must be a word"));
    }
    let te = s.ds()?.text_edit.clone().ok_or_else(|| bad(CMD, "not editing text"))?;
    let index = req_index(CMD, p, "index")?;
    let text = s.doc()?.node(te.id).and_then(|n| n.kind.text()).map(|t| t.characters.clone()).unwrap_or_default();
    let lang = s.spelling.lang;
    let (a, b, _) = words(&text, lang).into_iter().find(|(a, b, _)| (*a..=*b).contains(&index)).ok_or_else(|| bad(CMD, "no word at `index`"))?;
    textedit::set_caret(s, a, false)?;
    textedit::set_caret(s, b, true)?;
    textedit::insert(s, &with)?;
    ok()
}

/// A word from params, lowercased: one word of reasonable length.
fn word_param(cmd: &str, p: &Value) -> Result<String> {
    let w = req_string(cmd, p, "word")?.trim().to_lowercase();
    if w.is_empty() || w.chars().count() > MAX_WORD || w.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(bad(cmd, format!("`word` must be one word of at most {MAX_WORD} characters")));
    }
    Ok(w)
}

fn add_word(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "text.addWord";
    let w = word_param(CMD, p)?;
    if !s.prefs.dictionary.contains(&w) {
        if s.prefs.dictionary.len() >= MAX_DICTIONARY {
            return Err(bad(CMD, format!("the dictionary is full ({MAX_DICTIONARY} words)")));
        }
        s.prefs.dictionary.push(w);
        s.prefs_unsaved = true;
    }
    s.spelling.flagged = None;
    ok()
}

fn ignore_word(s: &mut Session, p: &Value) -> Result<Value> {
    let w = word_param("text.ignoreWord", p)?;
    s.spelling.ignored.insert(w);
    s.spelling.flagged = None;
    ok()
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "text.checkSpelling",
            "Check spelling",
            "{on? (default: switch)} → {on}: underline misspelled words while editing text (saved in preferences)",
            false,
            check_spelling
        ),
        spec!(
            "text.spellcheck",
            "Spell check",
            "{id? (default: the text being edited, or the one selected), index? (char: only the word there)} → {id, language, words: [{word, start, end (chars), suggestions}], truncated}: the misspelled words of a text layer, with up to 5 suggestions each",
            false,
            spellcheck
        ),
        spec!("text.replaceWord", "Replace word", "{index (char), with}: replace the word at `index` of the text being edited", true, replace_word),
        spec!("text.addWord", "Add to dictionary", "{word}: never flag this word (saved in preferences)", false, add_word),
        spec!("text.ignoreWord", "Ignore word", "{word}: don't flag this word until the app quits", false, ignore_word),
    ]
}
