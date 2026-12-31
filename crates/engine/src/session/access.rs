use super::{DocState, Document, EngineError, NodeId, Result, Session, Value, json};

/// The file [`Session::bring_forward`] put in front for one request, and the tab to bring back.
#[must_use = "pass it to `Session::put_back`"]
pub struct Forward {
    target: u64,
    shown: Option<u64>,
    selection_revision: u64,
    /// [`Session::behind_front`] before the call, for a call inside another.
    behind_front: bool,
}

impl Session {
    /// Explicit file or prototype selection keeps the selected tab in front after a targeted call.
    pub(super) fn command_shows_document(command: &str) -> bool {
        matches!(
            command,
            "file.new" | "file.open" | "file.reopenClosed" | "doc.switch" | "doc.nextTab" | "doc.previousTab" | "proto.present" | "proto.preview"
        )
    }

    /// The file in front (a branch tab: its main file) is one its page keeps ([`DocState::hosted`]).
    pub fn front_is_hosted(&self) -> bool {
        self.docs.get(crate::branches::file_tab(self)).is_some_and(|d| d.hosted)
    }

    /// Lets the UI distinguish explicit file selection from temporary request routing.
    pub fn document_selection_revision(&self) -> u64 {
        self.document_selection_revision
    }

    /// What an open file's link starts with: `figcraft://file/<id>`.
    pub const FILE_LINK_PREFIX: &str = "figcraft://file/";

    /// The link of open file `uid`, as a file tab's Copy file ID copies it: it names that file and
    /// no other, wherever a `document` goes, also as text pasted into a prompt.
    pub fn file_link(uid: u64) -> String {
        format!("{}{uid}", Self::FILE_LINK_PREFIX)
    }

    /// The uid of open file `target`: its `id` (from `doc.list` or `document.inspect`), its link
    /// ([`Session::file_link`]) or its path.
    pub fn document_uid(&self, target: &Value) -> Result<u64> {
        let found = match target {
            Value::Number(n) => n.as_u64().and_then(|id| self.docs.iter().find(|d| d.uid == id)),
            // A file's link names its id only: it is never read as a path.
            Value::String(p) if p.trim().starts_with(Self::FILE_LINK_PREFIX) => {
                let t = &p.trim()[Self::FILE_LINK_PREFIX.len()..];
                let id = t.parse::<u64>().ok().filter(|_| t.bytes().all(|b| b.is_ascii_digit()));
                id.and_then(|id| self.docs.iter().find(|d| d.uid == id))
            }
            // Compared as paths, so on Windows `C:/a/b` and `C:\a\b` name the same open file.
            Value::String(p) => self.docs.iter().find(|d| d.path.as_deref().is_some_and(|own| std::path::Path::new(own) == std::path::Path::new(p))),
            _ => None,
        };
        found.map(|d| d.uid).ok_or_else(|| {
            EngineError::Other(format!("no open document {target} (`document` takes an `id` from doc.list, a file's link, or an open file's path)"))
        })
    }

    /// Put open file `target` in front for one request (a control call naming its `document`),
    /// without the user's tab changing on screen: run the request, then [`Session::put_back`].
    pub fn bring_forward(&mut self, target: &Value) -> Result<Forward> {
        let uid = self.document_uid(target)?;
        let shown = self.ds().ok().map(|d| d.uid);
        if let Some(i) = self.docs.iter().position(|d| d.uid == uid) {
            self.active = i;
        }
        let behind_front = self.behind_front;
        self.behind_front = behind_front || shown.is_some_and(|s| s != uid);
        Ok(Forward { target: uid, shown, selection_revision: self.document_selection_revision, behind_front })
    }

    /// Bring back the tab that was in front before [`Session::bring_forward`], unless the request
    /// itself moved the front to another open file (`file.open`, `doc.switch`…), as it would have.
    pub fn put_back(&mut self, f: Forward) {
        self.behind_front = f.behind_front;
        let selected = self.document_selection_revision != f.selection_revision;
        let moved = selected || (self.docs.iter().any(|d| d.uid == f.target) && self.ds().ok().map(|d| d.uid) != Some(f.target));
        if let Some(i) = f.shown.and_then(|u| self.docs.iter().position(|d| d.uid == u)).filter(|_| !moved) {
            self.active = i;
        }
    }

    pub fn ds(&self) -> Result<&DocState> {
        self.docs.get(self.active).ok_or(EngineError::NoDocument)
    }

    pub fn ds_mut(&mut self) -> Result<&mut DocState> {
        self.docs.get_mut(self.active).ok_or(EngineError::NoDocument)
    }

    pub fn doc(&self) -> Result<&Document> {
        Ok(self.ds()?.doc.as_ref())
    }

    pub fn doc_mut(&mut self) -> Result<&mut Document> {
        Ok(self.ds_mut()?.doc_mut())
    }

    pub fn selection(&self) -> Vec<NodeId> {
        self.ds().map(|d| d.selection.clone()).unwrap_or_default()
    }

    pub fn set_selection(&mut self, ids: Vec<NodeId>) {
        let Ok(ds) = self.ds_mut() else { return };
        let moved = ds.selection != ids;
        let previous = std::mem::replace(&mut ds.selection, ids);
        ds.clean_selection();
        if ds.selection != previous {
            ds.note_layer_selection_change();
        }
        ds.revision += 1;
        // A table cell picked with a click lasts only while the selection stays put.
        if moved {
            self.tool.table_pick = Default::default();
            // Selecting something else on the canvas (no command runs) ends the way back too.
            self.drop_return_point_on_reselect();
        }
    }

    /// Select the second of each pair where the first was selected (a layer that was wrapped).
    pub(crate) fn select_instead(&mut self, pairs: &[(NodeId, NodeId)]) {
        if pairs.is_empty() {
            return;
        }
        let ids = self.selection().into_iter().map(|id| pairs.iter().find(|(old, _)| *old == id).map_or(id, |(_, new)| *new)).collect();
        self.set_selection(ids);
    }

    pub fn page(&self) -> Result<NodeId> {
        Ok(self.ds()?.page)
    }

    /// A summary for status displays.
    pub fn status(&self) -> Value {
        match self.ds() {
            Ok(ds) => json!({
                "document": ds.doc.name,
                "path": ds.path,
                "dirty": ds.is_dirty(),
                "page": ds.page,
                "selection": ds.selection,
                "tool": self.tool.tool.id(),
                "zoom": ds.view.zoom,
                "undo": self.undo_depth().0,
                "redo": self.undo_depth().1,
                "documents": self.docs.len(),
            }),
            Err(_) => json!({"documents": 0}),
        }
    }
}
