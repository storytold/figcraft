//! On-canvas text editing: caret, selection, typing. A whole editing session is one undo step.

use std::collections::BTreeMap;
use std::sync::{LazyLock, Mutex};

use figcraft_doc::{Document, ImageData, ListStyle, NodeId, NodeKind, TextData};

use crate::{EngineError, Preedit, Result, Session, TextCaret, TextEdit};

/// Most committed UTF-8 bytes an outgoing IME snapshot may describe.
///
/// This mirrors the fork's `egui::output::MAX_IME_SURROUNDING_TEXT_BYTES`; the engine keeps its
/// own constant so this layer has no egui dependency. The query below returns only this bounded
/// window around the selection, never a copy of the whole document.
pub const MAX_IME_SURROUNDING_BYTES: usize = 4000;

/// Stable identity of the on-canvas text edit an IME context belongs to.
///
/// `document` and `node` do not change through ordinary text or caret edits. `editing_session`
/// changes when [`begin`] starts a new session for an equal `(document, node)` pair (leaving and
/// re-entering the same layer), so a replaced target never inherits an old composition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImeEditOwner {
    /// The document tab's uid.
    pub document: u64,
    /// The edited text node.
    pub node: NodeId,
    /// [`TextEdit::editing_session`] of the current edit.
    pub editing_session: u64,
}

/// Why the committed text around the IME caret cannot be described.
///
/// These are the only reasons this custom editor reports
/// `egui::output::IMESurroundingText::Unavailable`; an empty text layer is available with empty
/// text and a collapsed selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImeSurroundingUnavailable {
    /// No text layer is being edited.
    NotEditing,
    /// The editing target is not a text node any more.
    NotText,
    /// The selection alone is wider than [`MAX_IME_SURROUNDING_BYTES`], so no bounded snapshot
    /// can contain both selection ends.
    SelectionTooWide,
    /// Defensive: the computed window was not a character-boundary slice. The rounding above
    /// makes this unreachable for a well-formed text model.
    InvalidWindow,
}

/// One bounded, committed logical-text observation for the outgoing IME snapshot.
///
/// `text` is never display/bidi order and never contains the pre-edit (which is UI-only in this
/// editor). `cursor` and `anchor` are UTF-8 byte offsets into `text`; `anchor > cursor` is a
/// valid reversed selection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImeSurrounding {
    /// Identity of the edit this observation belongs to.
    pub owner: ImeEditOwner,
    /// At most [`MAX_IME_SURROUNDING_BYTES`] bytes of committed text around the selection.
    pub text: String,
    /// UTF-8 byte offset of the primary caret in [`Self::text`].
    pub cursor: usize,
    /// UTF-8 byte offset of the selection anchor in [`Self::text`].
    pub anchor: usize,
}

/// Every editing session gets its own token; zero is valid and never reused deliberately.
///
/// A mutex (rather than an atomic) also works on wasm32 targets without 64-bit atomics.
static EDITING_SESSION: LazyLock<Mutex<u64>> = LazyLock::new(|| Mutex::new(0));

/// Return the next editing-session token from a mutex-protected counter (`wrapping_add`).
/// Zero is a valid token; the mutex also works on wasm32 without 64-bit atomics.
fn next_editing_session() -> u64 {
    let mut session = match EDITING_SESSION.lock() {
        Ok(session) => session,
        Err(poisoned) => poisoned.into_inner(),
    };
    *session = session.wrapping_add(1);
    *session
}

fn text_of(s: &Session, id: NodeId) -> Result<TextData> {
    match &s.doc()?.get(id)?.kind {
        NodeKind::Text(t) => Ok((**t).clone()),
        _ => Err(EngineError::Other(format!("{id} is not a text layer"))),
    }
}

/// The settings of the widget field being edited, when it has any (API 14; as strict as those of
/// every layer showing the same field), and how many more characters it takes in place of the
/// selection.
fn field_settings(s: &Session) -> Option<(crate::widgets::FieldOptions, usize)> {
    let te = s.ds().ok()?.text_edit.as_ref()?;
    let doc = s.doc().ok()?;
    crate::widgets::field_of(doc, te.id)?;
    let o = crate::widgets::field_limits(doc, te.id);
    if !o.is_set() {
        return None;
    }
    let (a, b) = range(te);
    let len = doc.node(te.id)?.kind.text()?.char_count();
    let room = o.max_chars().saturating_sub(len.saturating_sub(b.saturating_sub(a)));
    Some((o, room))
}

/// Whether the text being edited is a code block's.
fn in_code(s: &Session) -> bool {
    let Some(te) = s.ds().ok().and_then(|d| d.text_edit.as_ref()) else { return false };
    s.doc().is_ok_and(|d| crate::board::is_code_text(d, te.id))
}

/// Start editing text node `id` with the caret at `caret` (None = select all).
pub fn begin(s: &mut Session, id: NodeId, caret: Option<usize>, created: bool) -> Result<()> {
    text_of(s, id)?;
    s.begin_interaction("Edit text")?;
    // A widget's empty field showing its placeholder is edited empty, in the field's own colours.
    {
        let ds = s.ds_mut()?;
        if crate::widgets::field_of(&ds.doc, id).is_some() && crate::widgets::field_value(&ds.doc, id).is_some_and(|v| v.is_empty()) {
            let before = ds.doc.clone();
            let doc = ds.doc_mut();
            if crate::widgets::clear_placeholder(doc, id) {
                crate::normalize(doc, &before);
            }
        }
    }
    let n = text_of(s, id)?.char_count();
    let ds = s.ds_mut()?;
    // Editing the same layer again (a double-click into a text just made) keeps it new.
    let created = created || ds.text_edit.as_ref().is_some_and(|te| te.id == id && te.created);
    // Beginning again within the same undo step keeps the layers typed into with this one protected
    // from the other variants' mirroring.
    let edited_with = ds
        .text_edit
        .as_ref()
        .filter(|te| !te.edited_with.is_empty())
        .map_or_else(Vec::new, |te| te.edited_with.iter().copied().chain([te.id]).filter(|e| *e != id).collect());
    let (caret, anchor) = match caret {
        Some(c) => (c.min(n), c.min(n)),
        None => (n, 0),
    };
    ds.text_edit =
        Some(TextEdit { id, caret, anchor, created, editing_session: next_editing_session(), preedit: None, others: Vec::new(), edited_with });
    ds.selection = vec![id];
    ds.revision += 1;
    s.live_text_notice(id);
    Ok(())
}

/// Start editing the text layers `ids` at once, all of each one's text selected: typing, deleting
/// and caret keys then apply to every one of them from its own caret, and the session is still one
/// undo step. The first is the layer the IME and the panels follow. Layers that aren't text, a
/// board object's text and a widget's field are left out (an error when none is left).
pub fn begin_many(s: &mut Session, ids: &[NodeId]) -> Result<()> {
    // The layers are checked in the document as ending the running edit leaves it: those it removes
    // (left empty), and what goes with them (an emptied main component's text takes its instances'
    // copies), aren't there to edit next.
    let after_end = after_end(s)?;
    let doc: &Document = match &after_end {
        Some(d) => d,
        None => s.doc()?,
    };
    let mut texts: Vec<NodeId> = Vec::new();
    for &id in ids {
        if !texts.contains(&id) && doc.node(id).is_some_and(|n| matches!(n.kind, NodeKind::Text(_))) && tabs_between_texts(doc, id) {
            texts.push(id);
        }
    }
    let Some((&first, rest)) = texts.split_first() else { return Err(EngineError::Other("select text layers to edit".into())) };
    // Only a valid request ends the running edit, a step of its own: a new layer it made, left
    // empty, goes with it, and nothing of it carries into this session's step.
    end(s)?;
    let doc = s.doc()?;
    let others = rest
        .iter()
        .map(|&id| {
            let n = doc.node(id).and_then(|n| n.kind.text()).map_or(0, TextData::char_count);
            TextCaret { id, caret: n, anchor: 0 }
        })
        .collect();
    begin(s, first, None, false)?;
    let ds = s.ds_mut()?;
    if let Some(te) = ds.text_edit.as_mut() {
        te.others = others;
        te.edited_with = rest.to_vec();
    }
    ds.selection = texts;
    Ok(())
}

/// Start editing text layer `id` alone (`caret`: as for [`begin`]). While several layers are edited
/// the running edit ends first, a step of its own that removes the layers left empty; `id` is
/// checked in the document as that leaves it, and a request for a layer it removes is refused with
/// the running edit kept.
pub fn begin_one(s: &mut Session, id: NodeId, caret: Option<usize>) -> Result<()> {
    if s.ds()?.text_edit.as_ref().is_some_and(|te| !te.others.is_empty()) {
        let after_end = after_end(s)?;
        let doc: &Document = match &after_end {
            Some(d) => d,
            None => s.doc()?,
        };
        if !doc.node(id).is_some_and(|n| matches!(n.kind, NodeKind::Text(_))) {
            return Err(EngineError::Other(format!("{id} is not a text layer")));
        }
        end(s)?;
    }
    begin(s, id, caret, false)
}

/// The selected layers Enter edits as text: all of them when every one is a text layer.
pub fn enter_targets(doc: &Document, sel: &[NodeId]) -> Option<Vec<NodeId>> {
    let text = |id: &NodeId| doc.node(*id).is_some_and(|n| matches!(n.kind, NodeKind::Text(_)));
    (!sel.is_empty() && sel.iter().all(text)).then(|| sel.to_vec())
}

/// The layers being edited: the first, then those edited with it.
fn edited(te: &TextEdit) -> impl Iterator<Item = NodeId> + '_ {
    std::iter::once(te.id).chain(te.others.iter().map(|o| o.id))
}

/// The layer being edited whose box holds `p`, or else whose box grown by `pad` on each side does:
/// a click inside one layer never goes to a neighbour whose padding reaches over it.
pub(crate) fn edited_at(s: &Session, p: figcraft_geom::Point, pad: f64) -> Option<NodeId> {
    let ds = s.ds().ok()?;
    let te = ds.text_edit.as_ref()?;
    let hit = |pad: f64| edited(te).find(|id| ds.doc.world_bounds(*id).is_some_and(|b| b.inflate(pad, pad).contains(p)));
    hit(0.0).or_else(|| hit(pad))
}

/// A click in layer `id`, one of those being edited, puts a caret in that layer alone: editing
/// goes on there, in the same session and undo step, and the other layers stop taking keys; those
/// left empty go, as when the edit ends. When `id` went with them (an emptied main component's
/// text takes its instances' copies), the edit ends instead and this returns false.
pub(crate) fn edit_only(s: &mut Session, id: NodeId) -> Result<bool> {
    let Some(te) = s.ds()?.text_edit.as_ref().filter(|te| !te.others.is_empty() && edited(te).any(|e| e == id)) else { return Ok(true) };
    let left: Vec<NodeId> = edited(te).filter(|e| *e != id).collect();
    let before = s.ds()?.doc.clone();
    remove_emptied(s, left, &before)?;
    if s.doc()?.node(id).is_none() {
        end(s)?;
        return Ok(false);
    }
    let ds = s.ds_mut()?;
    let Some(te) = ds.text_edit.as_mut() else { return Ok(true) };
    // The layer left keeps its typing from the other variants' mirroring, as when its caret was on.
    if te.id != id && !te.edited_with.contains(&te.id) {
        te.edited_with.push(te.id);
    }
    te.edited_with.retain(|e| *e != id);
    if let Some(o) = te.others.iter().find(|o| o.id == id).cloned() {
        (te.id, te.caret, te.anchor) = (o.id, o.caret, o.anchor);
        te.preedit = None;
        te.created = false;
        te.editing_session = next_editing_session();
    } else if te.id != id {
        return Ok(true);
    }
    te.others.clear();
    ds.selection = vec![id];
    ds.revision += 1;
    Ok(true)
}

thread_local! {
    /// While a step runs on several layers ([`each_layer`]), [`edit_if`] leaves normalising to the
    /// end of the step: a main component's edit reaching an instance edited with it would
    /// otherwise type it there twice.
    static DEFER_NORMALIZE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Turns [`DEFER_NORMALIZE`] off again when dropped, also when a step panics.
struct Deferred;

impl Drop for Deferred {
    fn drop(&mut self) {
        DEFER_NORMALIZE.set(false);
    }
}

/// Run `f` on the edited layer, then on each layer edited with it ([`TextEdit::others`]) standing
/// in as the edited layer, so every one takes the same step from its own caret. The document is
/// normalised once, after every layer took the step. Returns what `f` returned for the first
/// layer; a step that ends the edit (Escape) isn't repeated.
fn each_layer<R>(s: &mut Session, mut f: impl FnMut(&mut Session) -> Result<R>) -> Result<R> {
    if s.ds()?.text_edit.as_ref().is_none_or(|te| te.others.is_empty()) {
        return f(s);
    }
    let base = s.ds()?.doc.clone();
    let result = {
        DEFER_NORMALIZE.set(true);
        let _deferred = Deferred;
        each_layer_in_turn(s, f)
    };
    let ds = s.ds_mut()?;
    if ds.text_edit.is_some() && !std::sync::Arc::ptr_eq(&base, &ds.doc) {
        crate::normalize(ds.doc_mut(), &base);
        ds.revision += 1;
    }
    result
}

/// [`each_layer`]'s walk over the layers, without normalising.
fn each_layer_in_turn<R>(s: &mut Session, mut f: impl FnMut(&mut Session) -> Result<R>) -> Result<R> {
    let first = f(s)?;
    let Some(mut te) = s.ds()?.text_edit.clone() else { return Ok(first) };
    if te.others.is_empty() {
        return Ok(first);
    }
    let mut kept = Vec::with_capacity(te.others.len());
    for o in std::mem::take(&mut te.others) {
        s.ds_mut()?.text_edit = Some(TextEdit { id: o.id, caret: o.caret, anchor: o.anchor, preedit: None, ..te.clone() });
        // A layer that can't take the step any more (a collaborator deleted it) leaves the edit.
        if f(s).is_ok()
            && let Some(t) = s.ds()?.text_edit.as_ref()
        {
            kept.push(TextCaret { id: t.id, caret: t.caret, anchor: t.anchor });
        }
    }
    te.others = kept;
    s.ds_mut()?.text_edit = Some(te);
    Ok(first)
}

/// Finish editing: an empty new text layer is removed; the session becomes one undo step.
pub fn end(s: &mut Session) -> Result<()> {
    let Some(te) = s.ds()?.text_edit.clone() else { return Ok(()) };
    s.ds_mut()?.text_edit = None;
    // A widget's editable field: the typing is put back and the new value goes to the widget's
    // plugin through `widget.setText`, one undo step (or none when nothing changed).
    if let Some((w, field)) = s.doc().ok().and_then(|d| crate::widgets::field_of(d, te.id)) {
        let value = text_of(s, te.id).map(|t| t.characters).unwrap_or_default();
        s.cancel_interaction()?;
        let ds = s.ds_mut()?;
        ds.selection = vec![w];
        ds.revision += 1;
        // A field showing its placeholder holds no value.
        if crate::widgets::field_value(s.doc()?, te.id).is_some_and(|v| v != value)
            && let Err(e) = s.execute("widget.setText", &serde_json::json!({"id": w, "field": field, "value": value}))
        {
            s.message = Some(e.to_string());
        }
        return Ok(());
    }
    // A board object's text (a sticky's note) stays when emptied; the object is selected again.
    let owner = s.doc().ok().and_then(|d| crate::board::owner_of_text(d, te.id));
    let mut empty = owner.is_none() && s.doc().is_ok_and(|d| emptied(d, te.id));
    let before = s.ds()?.doc.clone();
    if empty {
        let ds = s.ds_mut()?;
        let base = ds.interaction.as_ref().map_or_else(|| before.clone(), |it| it.doc.clone());
        let (removed, why) = remove_empty_layers(ds.doc_mut(), &base, [te.id]);
        // An instance's slot keeps the layers its minimum asks for: the emptied text stays.
        if let Some(why) = why {
            s.message = Some(why);
        }
        empty = removed;
    }
    // The layers edited with it go the same way when emptied; what that changes around them is
    // normalised before the step is committed.
    remove_emptied(s, te.others.iter().map(|o| o.id), &before)?;
    if empty && te.created {
        // Nothing to undo for a text box that was never filled. The gesture snapshot was taken
        // after the layer was added, so it still holds it: re-base it on the document without the
        // layer, and committing then records no step (and leaves the redo stack alone).
        // A snapshot taken before the layer was added (the Text on a path tool, which also took
        // the path layer away) is put back whole instead.
        let ds = s.ds_mut()?;
        let doc = ds.doc.clone();
        if ds.interaction.as_ref().is_some_and(|it| it.doc.node(te.id).is_none()) {
            s.cancel_interaction()?;
        } else if let Some(it) = ds.interaction.as_mut() {
            it.doc = doc;
        }
    }
    // Editing variants together: the text goes to the matching layers of the other variants, in
    // the same undo step (cancelling the edit puts the start back, theirs included).
    let ds = s.ds_mut()?;
    if ds.view.variant_multi_edit
        && let Some(start) = ds.interaction.as_ref().map(|it| it.doc.clone())
    {
        let typed = ds.doc.clone();
        let doc = ds.doc_mut();
        crate::components::mirror_variant_edits(doc, &start, crate::components::VariantEdit { text: Some(te.id), ..Default::default() });
        keep_typed(doc, &typed, te.edited_with.iter().copied());
        crate::normalize(doc, &typed);
    }
    s.commit_interaction()?;
    let ds = s.ds_mut()?;
    if let Some(o) = owner {
        ds.selection = vec![o];
    }
    ds.revision += 1;
    Ok(())
}

/// Put the layers `ids`, edited with the first one, back in `doc` as `typed` has them: the first
/// layer's typing carried to its matching layers in the other variants doesn't overwrite a layer
/// the session types into itself.
pub(crate) fn keep_typed(doc: &mut Document, typed: &Document, ids: impl IntoIterator<Item = NodeId>) {
    for id in ids {
        if let (Some(n), Some(t)) = (doc.node_mut(id), typed.node(id)) {
            *n = t.clone();
        }
    }
}

/// Whether text layer `id` was left empty and goes when its edit ends: a layer inside an instance,
/// which can't be removed there, keeps its empty text as an override.
fn emptied(doc: &Document, id: NodeId) -> bool {
    let Some(n) = doc.node(id) else { return false };
    n.kind.text().is_some_and(|t| t.characters.trim().is_empty()) && !n.parent.is_some_and(|p| crate::components::structure_locked(doc, p))
}

/// The layers of edit `te` that [`end`] removes: those left empty, but not a widget's field or a
/// board object's text in the first place.
fn removed_on_end(doc: &Document, te: &TextEdit) -> Vec<NodeId> {
    let first_goes = crate::widgets::field_of(doc, te.id).is_none() && crate::board::owner_of_text(doc, te.id).is_none();
    edited(te).filter(|&id| (id != te.id || first_goes) && emptied(doc, id)).collect()
}

/// The document as [`end`] leaves it, for the layers it removes: those and what normalising takes
/// with them gone. `None` when ending the running edit (or no edit) removes nothing.
fn after_end(s: &Session) -> Result<Option<Document>> {
    let ds = s.ds()?;
    let doc = &*ds.doc;
    let Some(te) = ds.text_edit.as_ref() else { return Ok(None) };
    let gone = removed_on_end(doc, te);
    if gone.is_empty() {
        return Ok(None);
    }
    let mut after = doc.clone();
    let base = ds.interaction.as_ref().map_or(doc, |it| &*it.doc);
    if !remove_empty_layers(&mut after, base, gone).0 {
        return Ok(None);
    }
    crate::normalize(&mut after, doc);
    Ok(Some(after))
}

/// Remove from `doc` each of `ids` left empty ([`emptied`]), except one an instance's slot needs
/// to stay within its minimum (counted from `base`, the document the edit started from). Returns
/// whether any layer went, and why the first kept one stayed.
fn remove_empty_layers(doc: &mut Document, base: &Document, ids: impl IntoIterator<Item = NodeId>) -> (bool, Option<String>) {
    let (mut removed, mut why) = (false, None);
    for id in ids {
        if !emptied(doc, id) {
            continue;
        }
        let parent = doc.node(id).and_then(|n| n.parent);
        let kept = doc.clone();
        let _ = doc.remove(id);
        match parent.and_then(|p| crate::components::slot_refusal(base, doc, p)) {
            Some(w) => {
                *doc = kept;
                why.get_or_insert(w);
            }
            None => removed = true,
        }
    }
    (removed, why)
}

/// Remove the layers of `ids` left empty ([`emptied`]) and drop the removed ones from the selection.
/// What the removals change around them (a group left empty, an auto layout's reflow) is
/// normalised against `before` here, so it belongs to the edit's own undo step.
fn remove_emptied(s: &mut Session, ids: impl IntoIterator<Item = NodeId>, before: &std::sync::Arc<Document>) -> Result<()> {
    let gone: Vec<NodeId> = {
        let doc = s.doc()?;
        ids.into_iter().filter(|id| emptied(doc, *id)).collect()
    };
    let ds = s.ds_mut()?;
    if !gone.is_empty() {
        let base = ds.interaction.as_ref().map_or_else(|| before.clone(), |it| it.doc.clone());
        // A layer an instance's slot needs stays, as the first edited layer does.
        if let (_, Some(why)) = remove_empty_layers(ds.doc_mut(), &base, gone) {
            s.message = Some(why);
        }
    }
    let ds = s.ds_mut()?;
    if !std::sync::Arc::ptr_eq(&ds.doc, before) {
        crate::normalize(ds.doc_mut(), before);
    }
    let doc = ds.doc.clone();
    ds.selection.retain(|id| doc.node(*id).is_some());
    Ok(())
}

fn range(te: &TextEdit) -> (usize, usize) {
    (te.caret.min(te.anchor), te.caret.max(te.anchor))
}

/// Apply an unconditional text-model mutation through `edit_if`, whose success clears the
/// composition, clamps caret and anchor to the character count, marks a `characters` override
/// when the node is source-backed, normalizes the document and bumps the revision.
fn edit(s: &mut Session, f: impl FnOnce(&mut TextData, &mut TextEdit)) -> Result<()> {
    edit_if(s, |t, te| {
        f(t, te);
        true
    })
    .map(|_| ())
}

/// [`edit`] for a mutation that can still turn out to be a no-op.
///
/// The closure returns whether it changed the model; return `false` only before mutating (the
/// text is handed over directly). A no-op leaves the composition (`preedit`), the revision and the
/// document untouched, so an IME deletion that finds nothing to delete does not cancel an
/// in-progress composition.
fn edit_if(s: &mut Session, f: impl FnOnce(&mut TextData, &mut TextEdit) -> bool) -> Result<bool> {
    let ds = s.ds_mut()?;
    let Some(mut te) = ds.text_edit.clone() else { return Err(EngineError::Other("not editing text".into())) };
    // Deferred, the step normalises against its own baseline: holding one here would make every
    // layer's edit copy the whole document.
    let before = (!DEFER_NORMALIZE.get()).then(|| ds.doc.clone());
    let doc = ds.doc_mut();
    let n = doc.get_mut(te.id)?;
    let NodeKind::Text(t) = &mut n.kind else { return Err(EngineError::Other("not a text layer".into())) };
    let derived_before = crate::cmd::props::text_layer_name(&t.characters);
    if !f(t, &mut te) {
        return Ok(false);
    }
    // Any edit ends a composition (a commit replaces it with the final text).
    te.preedit = None;
    let len = t.char_count();
    let derived_after = crate::cmd::props::text_layer_name(&t.characters);
    te.caret = te.caret.min(len);
    te.anchor = te.anchor.min(len);
    // The layer's name follows the characters while it is the name they derive, so the Layers
    // panel keeps up with what the canvas shows; a name the author typed is left alone.
    if crate::cmd::props::text_name_is_derived(&n.name, derived_before.as_ref()) {
        n.name = derived_after.unwrap_or_default();
    }
    if n.source.is_some() {
        n.overrides.insert("characters".into());
    }
    if let Some(before) = &before {
        crate::normalize(doc, before);
    }
    ds.text_edit = Some(te);
    ds.revision += 1;
    Ok(true)
}

/// What an accepted IME `Commit` did to the committed model.
///
/// An IME receipt may label the snapshot `InputMethod` only for [`Self::Plain`]. AutoFormat
/// (typing "- " at a line start turns the paragraph into a list) is an application
/// transformation in the same command, so the frame's change must be reported as `Other`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImeInsertion {
    /// Nothing was inserted (an empty, control-only, or bare-newline commit).
    Nothing,
    /// The committed text replaced the selection exactly.
    Plain,
    /// The editor transformed the commit before applying it: paragraph AutoFormat, or line-ending
    /// normalisation/control-character removal. The frame's change is application-origin.
    Transformed,
}

/// Type (or paste) `text` replacing the selection. Line endings are normalised and other control
/// characters dropped, so pasted plain text from any platform lands cleanly.
pub fn insert(s: &mut Session, text: &str) -> Result<()> {
    each_layer(s, |s| insert_one(s, text))
}

/// [`insert`] in the edited layer alone.
fn insert_one(s: &mut Session, text: &str) -> Result<()> {
    insert_model(s, text, false).map(|_| ())
}

/// End the composition without changing the document, for an empty IME commit.
///
/// Returns without touching the session when no composition is active (or nothing is being
/// edited): an empty commit is otherwise a no-op, never an error.
fn clear_composition(s: &mut Session) -> Result<()> {
    let composing = s.ds().ok().and_then(|d| d.text_edit.as_ref()).is_some_and(|te| te.preedit.is_some());
    if !composing {
        return Ok(());
    }
    let ds = s.ds_mut()?;
    if let Some(te) = ds.text_edit.as_mut() {
        te.preedit = None;
    }
    ds.revision += 1;
    Ok(())
}

/// Apply an IME `Commit`, reporting whether it was a plain insertion.
///
/// The UI calls this instead of [`insert`] so only a commit that the editor applied as a plain
/// insertion can earn an `InputMethod` receipt. AutoFormat, line-ending normalisation and
/// control-character removal are application transformations and are reported as
/// [`ImeInsertion::Transformed`]. Like stock `TextEdit`, a bare `"\n"`/`"\r"` commit is ignored.
pub fn insert_ime_commit(s: &mut Session, text: &str) -> Result<ImeInsertion> {
    each_layer(s, |s| insert_model(s, text, true))
}

/// Insert committed text, optionally as an IME commit: normalize line endings, drop control
/// characters except `\n`/`\t`, ignore a bare newline/CR IME commit, clear an active
/// composition for an empty or control-only IME commit, and turn a committed space after a
/// line-start `-`, `*` or `1.` into a bulleted/numbered list. Reports whether the insertion was
/// plain, transformed, or a no-op.
fn insert_model(s: &mut Session, text: &str, ime_commit: bool) -> Result<ImeInsertion> {
    // Stock `TextEdit` deliberately ignores these two commits (they are not a mutation); only a
    // real commit may do so, since typing Enter goes through `insert`.
    if ime_commit && matches!(text, "\n" | "\r") {
        return Ok(ImeInsertion::Nothing);
    }
    let normalized: String =
        crate::cmd::props::normalize_line_endings(text).chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\t')).collect();
    if normalized.is_empty() {
        // An empty commit is how some integrations (Safari's egui web integration when the last
        // composition character is deleted) end the composition. It inserts nothing, but it must
        // still clear the pre-edit; stock `TextEdit` does the same in its non-ignored `Commit` arm.
        if ime_commit {
            clear_composition(s)?;
        }
        return Ok(ImeInsertion::Nothing);
    }
    // A widget's field with a single line or a length (API 14) takes line breaks as spaces and
    // stops at its limit.
    let settings = field_settings(s);
    // It takes text as typed, as `widget.setText` and the prototype's box do.
    let field = settings.is_some();
    let normalized = match settings {
        Some((o, room)) => {
            let fitted = o.fit(&normalized, room);
            if fitted.is_empty() {
                if ime_commit {
                    clear_composition(s)?;
                }
                return Ok(ImeInsertion::Nothing);
            }
            fitted
        }
        None => normalized,
    };
    // A commit the editor had to transform is an application edit, not a plain insertion.
    let mut outcome = if normalized == text { ImeInsertion::Plain } else { ImeInsertion::Transformed };
    let text = normalized;
    // Code (and a field with settings) is typed as it is: no list from "- " (and no smart
    // punctuation or link to come).
    let code = field || in_code(s);
    edit(s, |t, te| {
        let (a, b) = range(te);
        // "- ", "* ", "<number>. " or "1) " typed at the start of a plain paragraph starts a list
        // (the creation characters of Create bulleted and numbered lists). As measured in Figma
        // (2026-11-11), a typed "5. " starts the numbered list at 5 (there is no start-number
        // field). "0. " and a bracket after a number other than 1 are not measured: plain text.
        if !code && text == " " && a == b && t.para_list(t.para_of(a)).list == ListStyle::None {
            let chars: Vec<char> = t.characters.chars().collect();
            let start = line_start(&chars, a);
            let typed: String = chars.get(start..a).unwrap_or(&[]).iter().collect();
            let mut first = 1_u32;
            let list = match typed.as_str() {
                "-" | "*" => ListStyle::Bulleted,
                "1)" => ListStyle::Numbered,
                _ => match typed.strip_suffix('.').filter(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())) {
                    Some(d) => match d.parse::<u32>() {
                        Ok(n) if (1..=MAX_TYPED_LIST_START).contains(&n) => {
                            first = n;
                            ListStyle::Numbered
                        }
                        _ => ListStyle::None,
                    },
                    None => ListStyle::None,
                },
            };
            if list != ListStyle::None {
                t.replace_range(start, a, "");
                t.set_para_lists(start, start, |pl| {
                    pl.list = list;
                    pl.start_offset = first - 1;
                });
                (te.caret, te.anchor) = (start, start);
                outcome = ImeInsertion::Transformed;
                return;
            }
        }
        t.replace_range(a, b, &text);
        // As measured in Figma (2026-11-11): an item made by Enter has no start of its own, so
        // unlisting the item before it makes it restart at 1 rather than at the copied start.
        // Every paragraph after the first that the insertion made loses the start it was copied.
        if text.contains('\n') {
            let end = a + text.chars().count();
            t.clear_list_starts(t.para_of(a) + 1, t.para_of(end));
        }
        te.caret = a + text.chars().count();
        te.anchor = te.caret;
    })?;
    Ok(outcome)
}

/// The largest number a typed `N. ` can start a numbered list at.
const MAX_TYPED_LIST_START: u32 = 9999;

/// What a list key does to the selected items.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ListMove {
    /// A level deeper (Tab).
    Deeper,
    /// A level out; at the top, out of the list (Shift+Tab, Enter on an empty item).
    Out,
    /// Out of the list at the level it had: "Use Backspace or Delete at the beginning of a list
    /// item to delete the counter, but keep the same level of indentation."
    Unlist,
}

/// List keys: Tab nests the selected list items a level deeper; Shift+Tab and Enter on an empty
/// item move it a level out (at the top: out of the list); Backspace and Delete at an item's start
/// take its marker and keep its level. Returns whether the key was taken.
fn list_key(s: &mut Session, key: &str, shift: bool) -> Result<bool> {
    let Some(te) = s.ds()?.text_edit.clone() else { return Ok(false) };
    let t = text_of(s, te.id)?;
    let (a, b) = range(&te);
    let chars: Vec<char> = t.characters.chars().collect();
    let at_start = a == b && line_start(&chars, a) == a;
    let item = t.para_list(t.para_of(a)).list != ListStyle::None;
    let (pa, pb) = t.para_span(a, b);
    let any_item = (pa..=pb).any(|p| t.para_list(p).list != ListStyle::None);
    let mv = match key {
        "Tab" if any_item && !shift => ListMove::Deeper,
        "Tab" if any_item => ListMove::Out,
        "Backspace" | "Delete" if item && at_start => ListMove::Unlist,
        "Enter" if item && at_start && chars.get(a).is_none_or(|c| *c == '\n') => ListMove::Out,
        _ => return Ok(false),
    };
    edit(s, |t, _| {
        if mv == ListMove::Unlist {
            t.unlist_keeping_levels(a, b);
        } else {
            t.set_para_lists(a, b, |pl| match (pl.list, mv) {
                (ListStyle::None, _) | (_, ListMove::Unlist) => {}
                (_, ListMove::Deeper) => pl.indent = pl.indent.saturating_add(1),
                (_, ListMove::Out) if pl.indent > 0 => pl.indent -= 1,
                (_, ListMove::Out) => pl.list = ListStyle::None,
            });
        }
    })?;
    Ok(true)
}

/// Cmd/Ctrl+] and Cmd/Ctrl+[ while editing: the selected list items a level deeper or out, like
/// Tab and Shift+Tab. Returns whether anything changed (text that isn't a list and items already
/// at the deepest level stay as they are).
pub fn list_indent(s: &mut Session, out: bool) -> Result<bool> {
    // Changed in any of the edited layers, not only the first.
    let mut changed = false;
    each_layer(s, |s| {
        let Some(id) = s.ds()?.text_edit.as_ref().map(|te| te.id) else { return Ok(()) };
        let before = text_of(s, id)?;
        if list_key(s, "Tab", out)? {
            changed |= text_of(s, id)? != before;
        }
        Ok(())
    })?;
    Ok(changed)
}

/// Whether Tab in text layer `id` moves between text layers: not in a board object's text (a
/// sticky's note, a table cell, a code block) or a widget's field, where it types as before.
fn tabs_between_texts(doc: &Document, id: NodeId) -> bool {
    !in_board_object(doc, id) && crate::widgets::field_of(doc, id).is_none()
}

fn in_board_object(doc: &Document, id: NodeId) -> bool {
    std::iter::once(id).chain(doc.ancestors(id)).any(|a| doc.node(a).is_some_and(|n| n.board.is_some()))
}

/// Tab (Shift+Tab: `back`) while editing text layer `from`: editing it ends as Escape ends it, and
/// the next (previous) text layer in reading order is edited with all of its text selected. At the
/// last (first) one nothing happens.
fn tab_to_next_text(s: &mut Session, from: NodeId, back: bool) -> Result<()> {
    let order = reading_order(s.doc()?, tab_stops(s.doc()?, from));
    let Some(at) = order.iter().position(|t| *t == from) else { return Ok(()) };
    let next = if back { at.checked_sub(1).and_then(|i| order.get(i)) } else { order.get(at + 1) };
    let Some(&next) = next else { return Ok(()) };
    end(s)?;
    begin(s, next, None, false)
}

/// The text layers Tab moves between from text layer `from`: those in the top-level layer holding
/// it (the frame or group on the page or in a section), at any depth and inside instances, that are
/// visible and unlocked with every layer around them and not in a board object; for a text on the
/// page or in a section itself, the text layers beside it there. `from` is always one of them.
fn tab_stops(doc: &Document, from: NodeId) -> Vec<NodeId> {
    let is_section = |id: &NodeId| doc.node(*id).is_some_and(|n| matches!(n.kind, NodeKind::Section { .. }));
    let chain: Vec<NodeId> = std::iter::once(from).chain(doc.ancestors(from)).collect();
    let Some(page_at) = chain.iter().position(|c| doc.node(*c).is_some_and(|n| n.is_page())) else { return vec![from] };
    let top = chain.get(..page_at).and_then(|below| below.iter().rev().copied().find(|c| !is_section(c)));
    let stop = |n: &figcraft_doc::Node| n.visible && !n.locked && n.board.is_none();
    let mut out = Vec::new();
    match top {
        Some(top) if top != from => {
            let mut stack = vec![top];
            let mut seen = 0usize;
            while let Some(id) = stack.pop() {
                seen += 1;
                if seen > 1_000_000 {
                    break;
                }
                let Some(n) = doc.node(id).filter(|n| stop(n)) else { continue };
                if matches!(n.kind, NodeKind::Text(_)) {
                    out.push(id);
                }
                stack.extend(n.children.iter().copied());
            }
        }
        _ => {
            let beside = doc.node(from).and_then(|n| n.parent).and_then(|p| doc.node(p)).map(|p| p.children.clone()).unwrap_or_default();
            out.extend(beside.into_iter().filter(|c| doc.node(*c).is_some_and(|n| stop(n) && matches!(n.kind, NodeKind::Text(_)))));
        }
    }
    if !out.contains(&from) {
        out.push(from);
    }
    out
}

/// `ids` in reading order by their boxes on the page: rows top to bottom, each row left to right.
/// Rows are made from the top down: a layer joins the row of the topmost layer before it when the
/// two overlap vertically by more than nothing and by at least half the height of the shorter one,
/// else it starts the next row. Layers without bounds are left out.
fn reading_order(doc: &Document, ids: Vec<NodeId>) -> Vec<NodeId> {
    let mut boxes: Vec<(NodeId, figcraft_geom::Rect)> = ids.into_iter().filter_map(|i| Some((i, doc.world_bounds(i)?))).collect();
    boxes.sort_by(|a, b| a.1.y0.total_cmp(&b.1.y0).then(a.1.x0.total_cmp(&b.1.x0)));
    let mut rows: Vec<Vec<(NodeId, figcraft_geom::Rect)>> = Vec::new();
    for (id, b) in boxes {
        let joins = |row: &Vec<(NodeId, figcraft_geom::Rect)>| {
            row.first().is_some_and(|(_, a)| {
                let overlap = a.y1.min(b.y1) - a.y0.max(b.y0);
                overlap > 0.0 && overlap >= 0.5 * a.height().min(b.height())
            })
        };
        match rows.last_mut() {
            Some(row) if joins(row) => row.push((id, b)),
            _ => rows.push(vec![(id, b)]),
        }
    }
    rows.into_iter()
        .flat_map(|mut row| {
            row.sort_by(|a, b| a.1.x0.total_cmp(&b.1.x0).then(a.1.y0.total_cmp(&b.1.y0)));
            row.into_iter().map(|(id, _)| id)
        })
        .collect()
}

/// The kind of word char `i` belongs to: 0 for spaces and punctuation, else its script, so a word
/// ends where the script changes (Han, hiragana, katakana and Hangul runs are words of their own in
/// text without spaces). Combining marks and voicing marks belong to the char before them.
fn word_class(chars: &[char], mut i: usize) -> u8 {
    while i > 0
        && chars.get(i).is_some_and(
            // Combining marks, and the Thai vowels and tone marks written above and below a
            // letter (U+0E31, U+0E34–0E3A, U+0E47–0E4E), which aren't alphanumeric themselves.
            |c| {
                matches!(
                    *c as u32,
                    0x0300..=0x036F
                        | 0x0E31
                        | 0x0E34..=0x0E3A
                        | 0x0E47..=0x0E4E
                        | 0x1AB0..=0x1AFF
                        | 0x1DC0..=0x1DFF
                        | 0x20D0..=0x20FF
                        | 0x3099..=0x309A
                        | 0xFE20..=0xFE2F
                )
            },
        )
    {
        i -= 1;
    }
    match chars.get(i).copied() {
        Some(
            '\u{3005}'
            | '\u{3006}'
            | '\u{3007}'
            | '\u{3400}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{20000}'..='\u{3FFFF}',
        ) => 2,
        Some('\u{3041}'..='\u{309F}') => 3,
        Some('\u{30A0}'..='\u{30FF}' | '\u{31F0}'..='\u{31FF}' | '\u{FF66}'..='\u{FF9F}') => 4,
        Some('\u{1100}'..='\u{11FF}' | '\u{3130}'..='\u{318F}' | '\u{AC00}'..='\u{D7AF}') => 5,
        Some(c) if c.is_alphanumeric() || c == '_' => 1,
        _ => 0,
    }
}

fn is_word(chars: &[char], i: usize) -> bool {
    word_class(chars, i) != 0
}

/// The start of the word before `i` (skipping spaces and punctuation first).
fn word_left(chars: &[char], mut i: usize) -> usize {
    while i > 0 && !is_word(chars, i - 1) {
        i -= 1;
    }
    let class = word_class(chars, i.saturating_sub(1));
    while i > 0 && word_class(chars, i - 1) == class && class != 0 {
        i -= 1;
    }
    i
}

/// The end of the word after `i` (skipping spaces and punctuation first).
fn word_right(chars: &[char], mut i: usize) -> usize {
    let n = chars.len();
    while i < n && !is_word(chars, i) {
        i += 1;
    }
    let class = word_class(chars, i);
    while i < n && word_class(chars, i) == class && class != 0 {
        i += 1;
    }
    i
}

/// A named key: Backspace, Delete, Left, Right, Up, Down, Home, End, Enter, Tab, Escape, SelectAll.
/// Tab and Shift+Tab outside a list, a code block, a board object and a widget's field edit the
/// next or previous text layer ([`tab_to_next_text`]); while several layers are edited at once it
/// types a tab in each. Every key applies to each edited layer from its own caret.
/// `word` moves or deletes by word, `line` to the line's ends (Up/Down, Home/End: the text's ends);
/// [`crate::keymap::text_motion`] gives them for the platform's keys. `ArrowLeft` etc. also work.
pub fn key(s: &mut Session, key: &str, shift: bool, word: bool, line: bool) -> Result<()> {
    let several = s.ds()?.text_edit.as_ref().is_some_and(|te| !te.others.is_empty());
    each_layer(s, |s| key_one(s, key, shift, word, line, several))
}

/// [`key`] in the edited layer alone; `several`: other layers are edited with it.
fn key_one(s: &mut Session, key: &str, shift: bool, word: bool, line: bool, several: bool) -> Result<()> {
    let key = key.strip_prefix("Arrow").unwrap_or(key);
    let Some(te) = s.ds()?.text_edit.clone() else { return Err(EngineError::Other("not editing text".into())) };
    let t = text_of(s, te.id)?;
    let chars: Vec<char> = t.characters.chars().collect();
    let n = chars.len();
    // In a single-line widget field, Enter ends the edit and hands the value to the widget.
    if key == "Enter" && field_settings(s).is_some_and(|(o, _)| o.single_line) {
        return end(s);
    }
    if matches!(key, "Tab" | "Backspace" | "Delete" | "Enter") && !word && !line && list_key(s, key, shift)? {
        return Ok(());
    }
    // In a code block Tab types two spaces and Enter keeps the line's indent.
    if matches!(key, "Tab" | "Enter") && !word && !line && in_code(s) {
        if key == "Tab" {
            return if shift { Ok(()) } else { insert_one(s, figcraft_doc::CODE_TAB) };
        }
        let (a, _) = range(&te);
        let start = line_start(&chars, a);
        let indent: String = chars.get(start..a).unwrap_or(&[]).iter().take(256).take_while(|c| matches!(c, ' ' | '\t')).collect();
        return insert_one(s, &format!("\n{indent}"));
    }
    match key {
        "Escape" => return end(s),
        "Enter" => return insert_one(s, "\n"),
        "Tab" if !word && !line && !several && tabs_between_texts(s.doc()?, te.id) => return tab_to_next_text(s, te.id, shift),
        "Tab" => return insert_one(s, "\t"),
        "Backspace" | "Delete" => {
            return edit(s, |t, te| {
                let (a, b) = range(te);
                let (a, b) = if a != b {
                    (a, b)
                } else if key == "Backspace" {
                    let from = if line {
                        line_start(&chars, a)
                    } else if word {
                        word_left(&chars, a)
                    } else {
                        figcraft_text::backspace_step(&t.characters, a)
                    };
                    (from, a)
                } else {
                    let to = if line {
                        line_end(&chars, a)
                    } else if word {
                        word_right(&chars, a)
                    } else {
                        figcraft_text::grapheme_step(&t.characters, a, true).min(n)
                    };
                    (a, to)
                };
                t.replace_range(a, b, "");
                te.caret = a;
                te.anchor = a;
            });
        }
        _ => {}
    }
    // Caret movement.
    let layout = {
        let doc = s.doc()?;
        let node = doc.get(te.id)?;
        figcraft_text::layout_node(node).map(|(l, _)| l)
    };
    let (a, b) = range(&te);
    // Without Shift, a selection collapses first: plain arrows stop at its edge, word/line moves
    // continue from that edge.
    let cur = match key {
        "Left" | "Up" | "Home" if !shift && a != b => a,
        "Right" | "Down" | "End" if !shift && a != b => b,
        _ => te.caret,
    };
    let next = match key {
        "Left" if !shift && a != b && !word && !line => a,
        "Right" if !shift && a != b && !word && !line => b,
        "Left" if line => line_start(&chars, cur),
        "Right" if line => line_end(&chars, cur),
        "Left" if word => word_left(&chars, cur),
        "Right" if word => word_right(&chars, cur),
        // Plain arrows move on screen through right-to-left runs, by char elsewhere.
        "Left" | "Right" => match layout.as_ref().and_then(|l| l.visual_step(cur, key == "Right")) {
            Some(i) => i.min(n),
            None => figcraft_text::grapheme_step(&t.characters, cur, key == "Right").min(n),
        },
        "Home" if line => 0,
        "End" if line => n,
        "Home" => line_start(&chars, cur),
        "End" => line_end(&chars, cur),
        "Up" | "Down" => match &layout {
            _ if line => {
                if key == "Up" {
                    0
                } else {
                    n
                }
            }
            Some(l) => {
                let (x, li) = l.caret(cur);
                let target = if key == "Up" { li.checked_sub(1) } else { Some(li + 1).filter(|k| *k < l.lines.len()) };
                match target.and_then(|k| l.lines.get(k)) {
                    Some(line) => l.hit(x, line.top + line.height / 2.0),
                    None => {
                        if key == "Up" {
                            0
                        } else {
                            n
                        }
                    }
                }
            }
            None => cur,
        },
        "SelectAll" => return select(s, 0, n),
        _ => return Ok(()),
    };
    let anchor = if shift { te.anchor } else { next };
    select(s, anchor, next)
}

/// Set the selection (`anchor`..`caret`, clamped to the text). Moving the caret abandons any
/// composition in progress.
fn select(s: &mut Session, anchor: usize, caret: usize) -> Result<()> {
    let Some(id) = s.ds()?.text_edit.as_ref().map(|te| te.id) else { return Ok(()) };
    let len = s.doc()?.node(id).and_then(|n| n.kind.text()).map_or(0, TextData::char_count);
    let ds = s.ds_mut()?;
    if let Some(te) = ds.text_edit.as_mut() {
        te.anchor = anchor.min(len);
        te.caret = caret.min(len);
        te.preedit = None;
    }
    ds.revision += 1;
    Ok(())
}

/// Delete the text surrounding the caret/selection that an IME reports with
/// [`egui::ImeEvent::DeleteSurroundingBytes`]: `before_bytes` UTF-8 bytes end where the selection
/// starts and `after_bytes` start where it ends. As in stock `TextEdit`, the selected text itself
/// is kept for the paired `Commit`; only whole characters covered by the byte counts beyond the
/// selection are removed (a character the range only partly covers stays). Returns whether
/// anything was deleted. The byte counts describe the first edited layer's text: the characters
/// they cover there are deleted around every edited layer's caret, the same step in each.
pub fn delete_surrounding_bytes(s: &mut Session, before_bytes: usize, after_bytes: usize) -> Result<bool> {
    let Some(te) = s.ds()?.text_edit.clone() else { return Ok(false) };
    let t = text_of(s, te.id)?;
    let (a, b) = range(&te);
    let (before, after) = surrounding_chars(&t.characters, a, b, before_bytes, after_bytes);
    if before == 0 && after == 0 {
        return Ok(false);
    }
    delete_surrounding_chars(s, before, after)
}

/// Delete surrounding text counted in characters (the older `DeleteSurrounding` event). The
/// selection is kept, as in stock `TextEdit`; only text before and after it is removed.
pub fn delete_surrounding_chars(s: &mut Session, before_chars: usize, after_chars: usize) -> Result<bool> {
    each_layer(s, |s| delete_surrounding_chars_one(s, before_chars, after_chars))
}

fn delete_surrounding_chars_one(s: &mut Session, before_chars: usize, after_chars: usize) -> Result<bool> {
    let Some(te) = s.ds()?.text_edit.clone() else { return Ok(false) };
    let t = text_of(s, te.id)?;
    let (a, b) = range(&te);
    let (_, b_byte) = char_byte_offsets(&t.characters, a, b);
    let before = before_chars.min(a);
    let after = t.characters.get(b_byte..).map_or(0, |rest| rest.chars().take(after_chars).count());
    if before == 0 && after == 0 {
        return Ok(false);
    }
    edit_if(s, |t, te| {
        let (a, b) = range(te);
        let (_, b_byte) = char_byte_offsets(&t.characters, a, b);
        let before = before_chars.min(a);
        let after = t.characters.get(b_byte..).map_or(0, |rest| rest.chars().take(after_chars).count());
        if before == 0 && after == 0 {
            return false;
        }
        if after > 0 {
            t.replace_range(b, b + after, "");
        }
        if before > 0 {
            t.replace_range(a - before, a, "");
        }
        te.caret = te.caret.saturating_sub(before);
        te.anchor = te.anchor.saturating_sub(before);
        true
    })
}

/// The UTF-8 byte offsets of character indices `a` and `b` in one forward pass.
///
/// An index at or past the end maps to `text.len()`. Walking once (instead of twice) matters on
/// every IME event over a large text layer; the walk is still O(max(a, b)) characters, and callers
/// that need the end still pay O(n). See [`ime_surrounding`].
fn char_byte_offsets(text: &str, a: usize, b: usize) -> (usize, usize) {
    let (mut a_byte, mut b_byte) = (None, None);
    for (i, (byte, _)) in text.char_indices().enumerate() {
        if a_byte.is_none() && i == a {
            a_byte = Some(byte);
        }
        if b_byte.is_none() && i == b {
            b_byte = Some(byte);
        }
        if a_byte.is_some() && b_byte.is_some() {
            break;
        }
    }
    (a_byte.unwrap_or(text.len()), b_byte.unwrap_or(text.len()))
}

/// `(before, after)` characters covered by the IME's byte counts around the selection `[a, b)`
/// (character indices): mirror of egui's own `surrounding_bytes_to_chars`.
fn surrounding_chars(text: &str, a: usize, b: usize, before_bytes: usize, after_bytes: usize) -> (usize, usize) {
    let (a_byte, b_byte) = char_byte_offsets(text, a, b);
    let from = a_byte.saturating_sub(before_bytes);
    let before = text[..a_byte].char_indices().rev().take_while(|(i, _)| *i >= from).count();
    let after = text[b_byte..].char_indices().take_while(|(i, c)| i + c.len_utf8() <= after_bytes).count();
    (before, after)
}

/// The committed text around the IME caret for the outgoing surrounding-text snapshot.
///
/// This is the edited node's logical model text (never the bidi display order), with the
/// pre-edit excluded because a composition is UI-only in this editor until it is committed.
/// Character caret/anchor indices become independent UTF-8 byte offsets, so a reversed
/// selection stays reversed. At most [`MAX_IME_SURROUNDING_BYTES`] bytes are copied: the window
/// is centred on the selection and rounded inward to character boundaries. An empty text layer
/// is `Ok` with `text == ""` and both offsets zero; the result is [`ImeSurroundingUnavailable`]
/// only when there is no text edit, the target is not a text node, or the selection alone is
/// wider than the budget.
///
/// Cost: one character walk up to the later of the two cursor indices (to turn char indices into
/// UTF-8 bytes) plus the bounded copy. The caret is a character index, so reaching a caret near
/// the end of a very large layer is still O(n); the UI calls this once per pass and twice around
/// each text-affecting event (`ime_stamp`), so such a layer pays O(caret/anchor) per event. The
/// document is never cloned here.
pub fn ime_surrounding(s: &Session) -> std::result::Result<ImeSurrounding, ImeSurroundingUnavailable> {
    let ds = s.ds().map_err(|_| ImeSurroundingUnavailable::NotEditing)?;
    let te = ds.text_edit.as_ref().ok_or(ImeSurroundingUnavailable::NotEditing)?;
    let node = ds.doc.node(te.id).ok_or(ImeSurroundingUnavailable::NotText)?;
    let NodeKind::Text(t) = &node.kind else { return Err(ImeSurroundingUnavailable::NotText) };
    // Composed over a selection, the IME sees the text as shown: the selection gone, the caret
    // where the composition goes. The document keeps it until the composition commits.
    let (a, b) = range(te);
    let shown: String;
    let (text, caret, anchor) = if te.preedit.is_some() && a < b {
        shown = t.characters.chars().take(a).chain(t.characters.chars().skip(b)).collect();
        (shown.as_str(), a, a)
    } else {
        (t.characters.as_str(), te.caret, te.anchor)
    };
    // One pass for both offsets (the caret and anchor are already clamped by `edit`/`select`).
    let (cursor, anchor) = char_byte_offsets(text, caret, anchor);
    let (selection_start, selection_end) = (cursor.min(anchor), cursor.max(anchor));
    let selection_len = selection_end - selection_start;
    if selection_len > MAX_IME_SURROUNDING_BYTES {
        return Err(ImeSurroundingUnavailable::SelectionTooWide);
    }
    // Spend the budget on both sides, giving room unused on one side to the other.
    let budget = MAX_IME_SURROUNDING_BYTES - selection_len;
    let before_available = selection_start;
    let after_available = text.len() - selection_end;
    let mut before = (budget / 2).min(before_available);
    let mut after = (budget - before).min(after_available);
    before = (budget - after).min(before_available);
    after = (budget - before).min(after_available);
    let mut window_start = selection_start - before;
    let mut window_end = selection_end + after;
    // Round inward so the window stays within the byte budget and on character boundaries.
    while window_start < window_end && !text.is_char_boundary(window_start) {
        window_start += 1;
    }
    while window_end > window_start && !text.is_char_boundary(window_end) {
        window_end -= 1;
    }
    let Some(window) = text.get(window_start..window_end) else {
        return Err(ImeSurroundingUnavailable::InvalidWindow);
    };
    Ok(ImeSurrounding {
        owner: ImeEditOwner { document: ds.uid, node: te.id, editing_session: te.editing_session },
        text: window.to_owned(),
        cursor: cursor.saturating_sub(window_start),
        anchor: anchor.saturating_sub(window_start),
    })
}

/// Show an IME composition inline at the caret (`cursor` = the IME's cursor inside it, in chars;
/// default its end). The document doesn't change until the composition is committed with
/// [`insert`], which replaces the selection as typing does; an empty `text` cancels it. Composed
/// over a selection, it shows in the selection's place ([`preedit_doc`]) while the selected text
/// stays in the document, so a composition cancelled or abandoned (a caret move, a click, the end
/// of the edit) takes nothing, and a save meanwhile writes the text as committed.
pub fn preedit(s: &mut Session, text: &str, cursor: Option<usize>) -> Result<()> {
    let Some(te) = s.ds()?.text_edit.clone() else { return Err(EngineError::Other("not editing text".into())) };
    let text: String = text.chars().filter(|c| !c.is_control()).take(MAX_PREEDIT).collect();
    if text.is_empty() && te.preedit.is_none() {
        return Ok(()); // IMEs send empty compositions when idle
    }
    let n = text.chars().count();
    let ds = s.ds_mut()?;
    if let Some(te) = ds.text_edit.as_mut() {
        te.preedit = (n > 0).then(|| Preedit { text, cursor: cursor.unwrap_or(n).min(n) });
    }
    ds.revision += 1;
    Ok(())
}

/// Delete the selected characters in each edited layer (Cut); a layer with only a caret keeps
/// its text. Returns whether any edited layer's text changed.
pub fn delete_selection(s: &mut Session) -> Result<bool> {
    let mut any = false;
    each_layer(s, |s| {
        let changed = edit_if(s, |t, te| {
            let (a, b) = range(te);
            if a == b {
                return false;
            }
            t.replace_range(a, b, "");
            te.caret = a;
            te.anchor = a;
            true
        })?;
        any |= changed;
        Ok(changed)
    })?;
    Ok(any)
}

/// Longest composition shown (IMEs compose a phrase at a time).
const MAX_PREEDIT: usize = 1000;

/// The document as the canvas shows it while a widget's field is edited empty: its placeholder in
/// place, dimmer, as when the field isn't being edited. Only drawn: the text being edited stays
/// empty, so the caret, the selection and the value the edit ends with know nothing of it. `None`
/// when the field has text or no placeholder, while composing, and for any other text.
pub fn placeholder_doc(s: &Session) -> Option<Document> {
    let ds = s.ds().ok()?;
    let te = ds.text_edit.as_ref()?;
    if te.preedit.is_some() || !ds.doc.node(te.id)?.kind.text()?.characters.is_empty() {
        return None;
    }
    crate::widgets::field_of(&ds.doc, te.id)?;
    if crate::widgets::field_options(&ds.doc, te.id).placeholder.is_empty() {
        return None;
    }
    let mut doc = (*ds.doc).clone();
    crate::widgets::show_value(&mut doc, te.id, "", "text.edit").ok()?;
    crate::normalize(&mut doc, &ds.doc);
    Some(doc)
}

/// The document as it looks while composing: the composition inserted at the caret, with text
/// auto-size and layout applied. Also returns the composition's char range and the IME cursor's
/// index in that document. `None` when nothing is being composed.
pub fn preedit_doc(s: &Session) -> Option<(Document, (usize, usize), usize)> {
    let ds = s.ds().ok()?;
    let te = ds.text_edit.as_ref()?;
    let pe = te.preedit.as_ref()?;
    let mut doc = (*ds.doc).clone();
    let NodeKind::Text(t) = &mut doc.get_mut(te.id).ok()?.kind else { return None };
    // Composed over a selection, the composition shows in its place.
    let len = t.char_count();
    let (at, end) = (te.caret.min(te.anchor).min(len), te.caret.max(te.anchor).min(len));
    t.replace_range(at, end, &pe.text);
    crate::normalize(&mut doc, &ds.doc);
    let n = pe.text.chars().count();
    Some((doc, (at, at + n), at + pe.cursor.min(n)))
}

fn line_start(chars: &[char], mut i: usize) -> usize {
    while i > 0 && chars.get(i - 1).is_some_and(|c| *c != '\n') {
        i -= 1;
    }
    i
}

fn line_end(chars: &[char], mut i: usize) -> usize {
    while i < chars.len() && chars.get(i).is_some_and(|c| *c != '\n') {
        i += 1;
    }
    i
}

/// Place the caret (and optionally extend the selection) at char `index`.
pub fn set_caret(s: &mut Session, index: usize, extend: bool) -> Result<()> {
    let Some(te) = s.ds()?.text_edit.clone() else { return Ok(()) };
    select(s, if extend { te.anchor } else { index }, index)
}

/// Select the word at `index` (double-click).
pub fn select_word(s: &mut Session, index: usize) -> Result<()> {
    let Some(te) = s.ds()?.text_edit.clone() else { return Ok(()) };
    let chars: Vec<char> = text_of(s, te.id)?.characters.chars().collect();
    let mut a = index.min(chars.len());
    // Double-clicking just after a word's last char (or at the end) selects that word.
    if a > 0 && !is_word(&chars, a) && is_word(&chars, a - 1) {
        a -= 1;
    }
    let mut b = a;
    // Words by script (see `word_class`), then runs of spaces (10) and of punctuation (11).
    let class = |i: usize| match word_class(&chars, i) {
        0 if chars.get(i).is_some_and(|c| c.is_whitespace()) => 10,
        0 => 11,
        k => k,
    };
    // A word, a run of spaces or a run of punctuation, like the incumbent; newlines stay unselected.
    if let Some(k) = chars.get(a).filter(|c| **c != '\n').map(|_| class(a)) {
        while a > 0 && chars.get(a - 1).is_some_and(|c| *c != '\n') && class(a - 1) == k {
            a -= 1;
        }
        while b < chars.len() && chars.get(b).is_some_and(|c| *c != '\n') && class(b) == k {
            b += 1;
        }
    }
    select(s, a, b)
}

/// Select the line (paragraph) containing `index` (triple-click).
pub fn select_line(s: &mut Session, index: usize) -> Result<()> {
    let Some(te) = s.ds()?.text_edit.clone() else { return Ok(()) };
    let chars: Vec<char> = text_of(s, te.id)?.characters.chars().collect();
    let i = index.min(chars.len());
    select(s, line_start(&chars, i), line_end(&chars, i))
}

/// The selected text while editing (for copy): with several layers edited, each one's selection on
/// a line of its own.
pub fn selected_text(s: &Session) -> Option<String> {
    selected_rich_text(s).map(|r| r.text)
}

/// Each edited layer's selection that isn't empty, the first layer's first; the first layer's
/// caret alone when nothing is selected anywhere.
fn selected_ranges(s: &Session) -> Option<Vec<(NodeId, usize, usize)>> {
    let te = s.ds().ok()?.text_edit.as_ref()?;
    let (a, b) = range(te);
    let others = te.others.iter().map(|o| (o.id, o.caret.min(o.anchor), o.caret.max(o.anchor)));
    let picked: Vec<_> = std::iter::once((te.id, a, b)).chain(others).filter(|(_, a, b)| a < b).collect();
    Some(if picked.is_empty() { vec![(te.id, a, b)] } else { picked })
}

/// Copied characters with their formatting, for a paste into a text edit that keeps it.
#[derive(Clone, Debug, PartialEq)]
pub struct RichText {
    pub text: String,
    /// Styled runs as `(from, to, style)` char ranges of `text`. Each style carries its fills,
    /// the layer's own where the run had none, so the characters keep their colour elsewhere.
    pub spans: Vec<(usize, usize, figcraft_doc::TextStyle)>,
    /// The data of the images the runs' fills use, so they resolve in another file.
    pub images: BTreeMap<String, ImageData>,
}

/// The selected characters while editing, with their formatting (for copy); with several layers
/// edited, each one's selection on a line of its own.
pub fn selected_rich_text(s: &Session) -> Option<RichText> {
    joined_rich_text(s.doc().ok()?, selected_ranges(s)?)
}

/// The characters of the text layers `ids`, one per line, with their formatting; None when one of
/// them isn't a text layer or there are no characters.
pub fn layers_rich_text(doc: &Document, ids: &[NodeId]) -> Option<RichText> {
    joined_rich_text(doc, ids.iter().map(|id| (*id, 0, usize::MAX))).filter(|r| !r.text.is_empty())
}

/// Chars `a..b` of each text layer of `ranges`, one per line, with their formatting; None when one
/// of them isn't a text layer.
fn joined_rich_text(doc: &Document, ranges: impl IntoIterator<Item = (NodeId, usize, usize)>) -> Option<RichText> {
    let mut joined = RichText { text: String::new(), spans: Vec::new(), images: BTreeMap::new() };
    let mut offset = 0;
    for (i, (id, a, b)) in ranges.into_iter().enumerate() {
        let layer = rich_text_of(doc, id, a, b)?;
        if i > 0 {
            joined.text.push('\n');
            offset += 1;
        }
        joined.text.push_str(&layer.text);
        joined.spans.extend(layer.spans.into_iter().map(|(from, to, style)| (from + offset, to + offset, style)));
        joined.images.extend(layer.images);
        offset += layer.text.chars().count();
    }
    Some(joined)
}

/// Chars `a..b` of the text layer `id` (`b` past the end means to the end), with their formatting.
fn rich_text_of(doc: &Document, id: NodeId, a: usize, b: usize) -> Option<RichText> {
    let n = doc.node(id)?;
    let t = n.kind.text()?;
    let b = b.min(t.char_count());
    let text: String = t.characters.chars().skip(a).take(b.saturating_sub(a)).collect();
    let spans: Vec<(usize, usize, figcraft_doc::TextStyle)> = t
        .spans()
        .into_iter()
        .filter(|(from, to, _)| *to > a && *from < b)
        .map(|(from, to, style)| {
            let mut style = style.clone();
            style.fills.get_or_insert_with(|| n.fills.clone());
            (from.max(a) - a, to.min(b) - a, style)
        })
        .collect();
    let mut images = BTreeMap::new();
    for paint in spans.iter().flat_map(|(_, _, style)| style.fills.iter().flatten()) {
        if let figcraft_color::PaintKind::Image(img) = &paint.kind
            && let Some(d) = doc.images.get(&img.image)
        {
            images.insert(img.image.clone(), d.clone());
        }
    }
    Some(RichText { text, spans, images })
}

/// Replace the selection in the text edit with `rich`, keeping its formatting. A link to a style
/// this file doesn't have is dropped, a fill equal to the layer's is left to the layer, and the
/// copied image data is added where this file lacks the key, as a pasted layer's is.
pub fn insert_rich(s: &mut Session, rich: &RichText) -> Result<()> {
    each_layer(s, |s| insert_rich_one(s, rich))
}

fn insert_rich_one(s: &mut Session, rich: &RichText) -> Result<()> {
    // A widget field with settings takes plain text, within its limits.
    if field_settings(s).is_some() {
        return insert_one(s, &rich.text);
    }
    if s.ds()?.text_edit.is_some() {
        let doc = s.doc_mut()?;
        for (k, v) in &rich.images {
            doc.images.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    let doc = s.doc()?;
    let layer_fills = s.ds()?.text_edit.as_ref().and_then(|te| doc.node(te.id)).map(|n| n.fills.clone());
    let spans: Vec<(usize, usize, figcraft_doc::TextStyle)> = rich
        .spans
        .iter()
        .map(|(from, to, style)| {
            let mut style = style.clone();
            if style.style_id.as_deref().is_some_and(|id| doc.style(id).is_none()) {
                style.style_id = None;
            }
            if style.fills == layer_fills {
                style.fills = None;
            }
            (*from, *to, style)
        })
        .collect();
    edit(s, |t, te| {
        let (a, b) = range(te);
        t.replace_range(a, b, &rich.text);
        for (from, to, style) in &spans {
            t.restyle(a + from, a + to, |x| *x = style.clone());
        }
        te.caret = a + rich.text.chars().count();
        te.anchor = te.caret;
    })
}

/// The selected range while editing (for styling commands), or None.
pub fn selected_range(s: &Session) -> Option<(NodeId, usize, usize)> {
    let te = s.ds().ok()?.text_edit.clone()?;
    let (a, b) = range(&te);
    Some((te.id, a, b))
}

#[cfg(test)]
mod tests;
