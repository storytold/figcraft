//! Dedicated read-only preview owner gate; no legacy canvas mutation or renderer dependency.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Identity {
    pub uid: u64,
    pub revision: u64,
    pub page_id: u64,
    pub root_id: u64,
    pub root_guid: u128,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Conflict {
    Motion,
    Simplify,
    Video,
    TextEdit,
    VectorEdit,
    Gesture,
    VersionPreview,
    Highlighter,
    CropOrFocus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GateError {
    Conflict(Conflict),
    MissingGuid,
    GenerationExhausted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub identity: Identity,
    generation: u64,
}

/// One persistent gate per pane lifetime; never reset/recreate while worker responses can arrive.
/// Each new submitted frame (including seek or source change) gets a fresh generation.
/// The caller must also validate its exact current source Arc and semantic frame before submission.
/// A result is eligible only for the dedicated Watch texture, never the Legacy canvas.
#[derive(Debug, Default)]
pub struct PreviewGate {
    generation: u64,
    active: Option<Stamp>,
}

impl PreviewGate {
    pub fn request(&mut self, identity: Identity, conflict: Option<Conflict>) -> Result<Stamp, GateError> {
        self.active = None;
        if let Some(conflict) = conflict {
            return Err(GateError::Conflict(conflict));
        }
        if identity.root_guid == 0 {
            return Err(GateError::MissingGuid);
        }
        self.generation = self.generation.checked_add(1).ok_or(GateError::GenerationExhausted)?;
        let stamp = Stamp { identity, generation: self.generation };
        self.active = Some(stamp);
        Ok(stamp)
    }

    pub fn close(&mut self) {
        self.active = None;
    }

    pub fn accepts(&self, stamp: Stamp) -> bool {
        self.active == Some(stamp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn identity() -> Identity {
        Identity { uid: 1, revision: 2, page_id: 3, root_id: 4, root_guid: 5 }
    }

    #[test]
    fn stale_same_document_results_fail_after_seek_close_and_reopen() {
        let mut g = PreviewGate::default();
        let a = g.request(identity(), None).unwrap();
        let b = g.request(identity(), None).unwrap();
        assert!(!g.accepts(a));
        assert!(g.accepts(b));
        g.close();
        assert!(!g.accepts(b));
        let c = g.request(identity(), None).unwrap();
        assert!(!g.accepts(a) && !g.accepts(b) && g.accepts(c));
    }

    #[test]
    fn conflict_root_guid_and_source_change_invalidate_previous() {
        let mut g = PreviewGate::default();
        let a = g.request(identity(), None).unwrap();
        assert_eq!(g.request(identity(), Some(Conflict::Motion)), Err(GateError::Conflict(Conflict::Motion)));
        assert!(!g.accepts(a));
        assert_eq!(g.request(Identity { root_guid: 0, ..identity() }, None), Err(GateError::MissingGuid));
        let b = g.request(Identity { revision: 3, ..identity() }, None).unwrap();
        assert!(!g.accepts(a) && g.accepts(b));
        let c = g.request(Identity { page_id: 9, ..identity() }, None).unwrap();
        assert!(!g.accepts(b) && g.accepts(c));
    }

    #[test]
    fn generation_never_wraps_or_accepts_old_work() {
        let mut g = PreviewGate { generation: u64::MAX - 1, active: None };
        let a = g.request(identity(), None).unwrap();
        assert_eq!(g.request(identity(), None), Err(GateError::GenerationExhausted));
        assert!(!g.accepts(a));
    }
}
