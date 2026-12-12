//! Check comment attachments against the document a batch would publish.

use std::collections::{BTreeMap, BTreeSet};

use figcraft_doc::{Attachment, Document};

use crate::Error;
use crate::change::{Change, DocProp, Entry};

/// Older peers send a whole thread for a read receipt and omit its attachments.
pub(crate) fn merge_legacy_receipts(doc: &Document, changes: &mut [Change]) -> Result<(), Error> {
    let incompatible = || Error::Invalid("update your app to change a thread with image attachments".into());
    for change in changes {
        match change {
            Change::Put { entry: Entry::Comment(id), value } => {
                let Some(thread) = doc.comment(*id).filter(|c| c.messages().any(|m| !m.attachments.is_empty())) else { continue };
                let incoming: figcraft_doc::Comment = value.read("comment")?;
                let mut projected = thread.clone();
                projected.first.attachments.clear();
                for reply in &mut projected.replies {
                    reply.attachments.clear();
                }
                projected.read_by.clone_from(&incoming.read_by);
                if incoming != projected {
                    return Err(incompatible());
                }
                let mut merged = thread.clone();
                let readers = incoming.read_by.as_ref().ok_or_else(incompatible)?;
                let mut seen: BTreeSet<_> = thread.read_by.iter().flatten().collect();
                let added: Vec<_> = readers.iter().filter(|r| seen.insert(*r)).cloned().collect();
                if added.is_empty() && thread.read_by != incoming.read_by {
                    return Err(incompatible());
                }
                if let Some(read_by) = &mut merged.read_by {
                    read_by.extend(added);
                } else {
                    return Err(incompatible());
                }
                *value = crate::change::Json::of(&merged)?;
            }
            Change::SetDoc { prop: DocProp::Comments, .. } if doc.comments.iter().any(|c| c.messages().any(|m| !m.attachments.is_empty())) => {
                return Err(incompatible());
            }
            _ => {}
        }
    }
    Ok(())
}

pub(crate) fn validate(before: &Document, doc: &Document, changes: &[Change], comment_link: bool) -> Result<(), Error> {
    let mut threads = BTreeSet::new();
    let mut images = BTreeSet::new();
    let mut all_threads = false;
    for change in changes {
        match change {
            Change::Put { entry: Entry::Comment(id), .. } => {
                threads.insert(*id);
            }
            Change::SetDoc { prop: DocProp::Comments, .. } => all_threads = true,
            Change::Put { entry: Entry::Image(key), .. } | Change::Remove { entry: Entry::Image(key) } => {
                images.insert(key.as_str());
            }
            _ => {}
        }
    }
    if !all_threads && threads.is_empty() && images.is_empty() {
        return Ok(());
    }
    let previous: BTreeMap<_, _> = before.comments.iter().filter(|c| all_threads || threads.contains(&c.id)).map(|c| (c.id, c)).collect();
    let mut decoded = BTreeMap::new();
    for thread in &doc.comments {
        let changed = all_threads || threads.contains(&thread.id);
        if !changed && images.is_empty() {
            continue;
        }
        for (index, message) in thread.messages().enumerate() {
            if message.attachments.is_empty() {
                continue;
            }
            let new_list = changed && previous.get(&thread.id).and_then(|c| c.message(index)).is_none_or(|m| m.attachments != message.attachments);
            if !new_list && !message.attachments.iter().any(|a| images.contains(a.image.as_str())) {
                continue;
            }
            if message.attachments.len() > Attachment::MAX_PER_MESSAGE {
                return Err(Error::Invalid(format!("a comment message may have at most {} attachments", Attachment::MAX_PER_MESSAGE)));
            }
            let mut remaining = Attachment::MAX_BYTES;
            for a in &message.attachments {
                let invalid = |why: &str| Error::Invalid(format!("comment attachment {}: {why}", if a.name.is_empty() { &a.image } else { &a.name }));
                let data = doc.images.get(&a.image).ok_or_else(|| invalid("missing image"))?;
                remaining = remaining.checked_sub(data.byte_len()).ok_or_else(|| invalid("images in one message may total at most 20 MiB"))?;
                let dimensions = match decoded.entry(a.image.as_str()) {
                    std::collections::btree_map::Entry::Occupied(entry) => *entry.get(),
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        let bytes = data.bytes().ok_or_else(|| invalid("unavailable image bytes"))?;
                        if !crate::docprops::hashes_to(&a.image, &bytes) {
                            return Err(invalid("image content does not match its key"));
                        }
                        let size = decoded_size(&bytes).map_err(|why| invalid(&why))?;
                        *entry.insert(size)
                    }
                };
                if dimensions != (a.width, a.height) || dimensions != (data.width, data.height) {
                    return Err(invalid("dimensions do not match the encoded image"));
                }
            }
        }
    }
    if comment_link && images.iter().any(|key| !decoded.contains_key(key)) {
        return Err(Error::Invalid(crate::COMMENT_ONLY.into()));
    }
    Ok(())
}

fn decoded_size(bytes: &[u8]) -> Result<(u32, u32), String> {
    if let Some(format) = figcraft_doc::attachment_image::desktop_image_format(bytes) {
        return Err(format!("convert {} to PNG before sharing it in a comment", format.name()));
    }
    figcraft_doc::attachment_image::decode(bytes).map(|image| image.dimensions())
}
