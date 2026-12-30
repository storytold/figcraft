//! What a kept document's record says, and how a save of one ended: the parts of `document_store`
//! that need no browser.

use figcraft_ui_egui::browser_can_read;
use figcraft_ui_egui::document_store::{Stamp, StoreError};

/// What every kept file is, for the check of its size: neither the document's key nor its name says.
const FILE: &str = "document.figcraft";

/// The stamp of a record from its fields: a revision that isn't there, or is no number, is 0.
pub fn stamp(id: Option<String>, revision: Option<f64>) -> Stamp {
    Stamp { id, revision: revision.map_or(0, |r| r as u64) }
}

/// `stamp`'s revision as the record's number. Exact for every revision a save writes
/// ([`Revisions::next`](figcraft_ui_egui::document_store::Revisions::next)).
pub fn revision(stamp: &Stamp) -> f64 {
    stamp.revision as f64
}

/// Whether a record whose file has `size` bytes (`None`: it has no file) can be read, or stored.
pub fn readable(size: Option<f64>) -> Result<(), StoreError> {
    let size = size.ok_or_else(|| StoreError::Corrupt("it has no file".into()))?;
    browser_can_read(FILE, size).map_err(|_| StoreError::TooLarge)
}

/// How a save ended: `wrote` is the stamp it wrote or its own reason to stop (`None`: it never came
/// to write), `ended` how its transaction did. Its own reason comes first: the transaction then only
/// says that it was stopped.
pub fn saved(wrote: Option<Result<Stamp, StoreError>>, ended: Result<(), StoreError>) -> Result<Stamp, StoreError> {
    match (wrote, ended) {
        (Some(Err(why)), _) | (_, Err(why)) => Err(why),
        (Some(Ok(stamp)), Ok(())) => Ok(stamp),
        (None, Ok(())) => Err(StoreError::Io("the save was stopped".into())),
    }
}

#[cfg(test)]
mod tests {
    use figcraft_ui_egui::document_store::{Conflict, DocKey, Revisions};

    use super::*;

    #[test]
    fn every_revision_a_save_writes_is_read_back_as_it_was() {
        let key = DocKey::new("key").unwrap();
        let mut last = 0;
        for start in [None, Some(1.0), Some(2f64.powi(53) - 2.0)] {
            let kept = stamp(Some("id".into()), start);
            let mut revisions = Revisions::default();
            revisions.note(&key, Some(kept.clone()));
            let next = revisions.next(&key, Some(&kept), String::new).unwrap();
            assert_eq!(stamp(next.id.clone(), Some(revision(&next))), next);
            assert!(next.revision > kept.revision && next.revision > last);
            last = next.revision;
        }
    }

    #[test]
    fn a_damaged_revision_counts_as_none_or_is_refused() {
        for damaged in [None, Some(f64::NAN), Some(-1.0)] {
            assert_eq!(stamp(None, damaged).revision, 0);
        }
        let key = DocKey::new("key").unwrap();
        let mut revisions = Revisions::default();
        let endless = stamp(None, Some(f64::INFINITY));
        revisions.note(&key, Some(endless.clone()));
        assert!(revisions.next(&key, Some(&endless), String::new).is_err());
    }

    #[test]
    fn a_record_is_read_only_with_a_file_that_fits() {
        assert!(matches!(readable(None), Err(StoreError::Corrupt(_))));
        assert_eq!(readable(Some(1024.0)), Ok(()));
        assert_eq!(readable(Some(1e12)), Err(StoreError::TooLarge));
    }

    #[test]
    fn a_save_fails_for_its_own_reason_before_the_transactions() {
        let io = |why: &str| StoreError::Io(why.into());
        let written = || stamp(Some("id".into()), Some(1.0));
        assert_eq!(saved(Some(Ok(written())), Ok(())), Ok(written()));
        assert_eq!(saved(Some(Ok(written())), Err(StoreError::QuotaExceeded)), Err(StoreError::QuotaExceeded));
        let changed = StoreError::Conflict(Conflict::Changed);
        assert_eq!(saved(Some(Err(changed.clone())), Err(io("aborted"))), Err(changed));
        assert_eq!(saved(Some(Err(io("the real reason"))), Err(io("aborted"))), Err(io("the real reason")));
        assert_eq!(saved(None, Err(io("aborted"))), Err(io("aborted")));
        assert!(saved(None, Ok(())).is_err());
    }
}
