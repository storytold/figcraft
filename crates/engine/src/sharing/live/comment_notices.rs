//! One notice per group of incoming live edits. Never quote a peer's comment in a notification.
use std::cell::OnceCell;
use std::collections::HashMap;

use figcraft_doc::{Comment, Document, Message, is_user, mentions};

use crate::Session;
use crate::cmd::comment::{legacy_default, user_name};

pub const COMMENT_MENTION: &str = "{file} — Someone mentioned you in a comment";
pub const COMMENT_REPLY: &str = "{file} — Someone replied to a thread you joined";

/// Only newly added messages count. Editing, resolving, reacting or changing read receipts
/// replaces a thread too. A direct mention takes priority over a reply in the same pass.
pub(super) fn notice(s: &Session, before: &Document, after: &Document) -> Option<String> {
    let user = user_name(s);
    let legacy = legacy_default(s, &user);
    let old: HashMap<_, _> = before.comments.iter().map(|c| (c.id, c)).collect();
    let people = OnceCell::new();
    let names = OnceCell::new();
    let mut reply = false;
    for thread in &after.comments {
        let prior = old.get(&thread.id).copied();
        if prior.is_some_and(|c| c.replies == thread.replies) {
            continue;
        }
        let mut added = additions(prior, thread).filter(|m| !is_user(&m.author, &user, legacy)).peekable();
        if added.peek().is_none() {
            continue;
        }
        reply = reply || prior.is_some_and(|c| c.messages().any(|m| is_user(&m.author, &user, legacy)));
        for message in added.filter(|m| m.text.contains('@')) {
            // Use the thread view's longest-name match (e.g. @Sam Lee before @Sam).
            let names = names.get_or_init(|| {
                let authors = people.get_or_init(|| after.comment_people());
                authors.iter().map(String::as_str).chain([user.as_str()]).chain(legacy).collect::<Vec<_>>()
            });
            if mentions(&message.text, names)
                .into_iter()
                .filter_map(|(_, name)| name)
                .any(|name| name.eq_ignore_ascii_case(&user) || legacy.is_some_and(|alias| name.eq_ignore_ascii_case(alias)))
            {
                return Some(in_file(COMMENT_MENTION, after));
            }
        }
    }
    reply.then(|| in_file(COMMENT_REPLY, after))
}

/// Replies have no stable IDs. Count equal originals so a deletion does not shift a new
/// reply out of view, and two identical replies in one second still count twice. The
/// first message of an existing thread and edits of its replies are not additions.
fn additions<'a>(prior: Option<&'a Comment>, thread: &'a Comment) -> impl Iterator<Item = &'a Message> {
    let mut remaining = HashMap::new();
    for m in prior.into_iter().flat_map(|c| &c.replies) {
        *remaining.entry((&m.author, m.created, &m.text)).or_insert(0usize) += 1;
    }
    thread.messages().skip(usize::from(prior.is_some())).filter(move |m| {
        if prior.is_none() {
            return true;
        }
        if let Some(count) = remaining.get_mut(&(&m.author, m.created, &m.text))
            && *count > 0
        {
            *count -= 1;
            return false;
        }
        m.edited == 0
    })
}

fn in_file(key: &str, doc: &Document) -> String {
    let name: String = doc.name.chars().filter(|c| !c.is_control()).take(64).collect();
    key.replace("{file}", &name)
}
