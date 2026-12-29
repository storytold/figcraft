//! Advisory cells for explicitly assigned ACTIVE/AOD frames. No raster or archive.
//! Keep one Requests owner per operation. Cancel on any change in the surrounding UI context.
use super::super::watchface_variants as variants;
use super::{PixelCell, ROLES, Result, SIDE, SampleMode, TimeSlot, WatchfaceKitError, WatchfaceKitFace, exact_face, verify_pair, verify_slots};
use crate::{DocState, watchface_preview::NodeKey};
use figcraft_doc::{Document, NodeId};
use figcraft_geom::Rect;
use std::collections::BTreeSet;
use std::sync::{Arc, Weak};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Padding {
    None,
    One,
}

type Slots = [TimeSlot; 5];
type Assignment = (SampleMode, NodeKey, NodeKey);

/// Only the owner holds a strong token. Dropping it, cancelling, or starting a
/// replacement retires the worker, even for a byte-identical replacement.
#[derive(Default)]
pub struct Requests(Option<Arc<()>>);

/// An immutable capture for a native worker. No UI or file access.
pub struct Job {
    token: Weak<()>,
    source: Arc<Document>,
    uid: u64,
    input_revision: (u64, u64),
    page: NodeId,
    pair: [Assignment; 2],
    padding: Padding,
    fonts: [Arc<figcraft_text::Face>; 2],
    generation: u64,
}

/// A result in transit cannot expose slots. Only the current owner can accept it.
pub struct Pending {
    job: Job,
    slots: [Slots; 2],
}

fn assignment(ds: &DocState, specs: &[WatchfaceKitFace; 2]) -> Result<[Assignment; 2]> {
    if ds.preview.is_some()
        || ds.text_preview.is_some()
        || ds.unsettled()
        || ds.interaction.is_some()
        || ds.text_edit.is_some()
        || ds.selection.len() != 2
        || specs.iter().any(|s| !s.slots.is_empty() || !ds.selection.contains(&s.root.id))
    {
        return Err(WatchfaceKitError::StaleSource);
    }
    Ok(specs.each_ref().map(|s| (s.mode, s.root, s.text)))
}

impl Requests {
    pub fn cancel(&mut self) {
        self.0 = None;
    }

    /// Start a new operation on two explicitly assigned faces with empty slots.
    pub fn capture(&mut self, ds: &DocState, specs: &[WatchfaceKitFace; 2], padding: Padding) -> Result<Job> {
        self.cancel();
        let [active, aod] = specs;
        verify_pair(&ds.doc, ds.page, active, aod)?;
        // Match WatchfaceSetup even if the document itself repeats a persistent GUID.
        let keys = [active.root, active.text, aod.root, aod.text];
        if keys.map(|k| k.guid).into_iter().collect::<BTreeSet<_>>().len() != keys.len() {
            return Err(WatchfaceKitError::Identity);
        }
        let pair = assignment(ds, specs)?;
        let generation = figcraft_text::layout_generation();
        let fonts = [exact_face(&ds.doc, active.text)?, exact_face(&ds.doc, aod.text)?];
        if generation != figcraft_text::layout_generation() {
            return Err(WatchfaceKitError::Font);
        }
        let token = Arc::new(());
        let job = Job {
            token: Arc::downgrade(&token),
            source: ds.doc.clone(),
            uid: ds.uid,
            input_revision: ds.source_and_selection_revision(),
            page: ds.page,
            pair,
            padding,
            fonts,
            generation,
        };
        self.0 = Some(token);
        Ok(job)
    }

    fn authorize(&self, pending: &Pending) -> Result<()> {
        if !self.0.as_ref().is_some_and(|token| Weak::ptr_eq(&pending.job.token, &Arc::downgrade(token))) {
            return Err(WatchfaceKitError::StaleSource);
        }
        Ok(())
    }

    /// Read the current proposal for review. The UI must call take again on explicit acceptance.
    pub fn preview(&self, pending: &Pending, ds: &DocState, specs: &[WatchfaceKitFace; 2], padding: Padding) -> Result<[Slots; 2]> {
        self.authorize(pending)?;
        pending.job.check_live(ds, specs, padding)?;
        Ok(pending.slots)
    }

    /// Check the live inputs again and consume a matching operation, including on stale input.
    pub fn take(&mut self, pending: Pending, ds: &DocState, specs: &[WatchfaceKitFace; 2], padding: Padding) -> Result<[Slots; 2]> {
        self.authorize(&pending)?;
        let checked = pending.job.check_live(ds, specs, padding);
        self.cancel();
        checked?;
        Ok(pending.slots)
    }
}

impl Job {
    fn check(&self) -> Result<()> {
        if self.token.strong_count() == 0 {
            return Err(WatchfaceKitError::StaleSource);
        }
        if figcraft_text::layout_generation() != self.generation {
            return Err(WatchfaceKitError::Font);
        }
        Ok(())
    }

    fn check_fonts(&self) -> Result<()> {
        for ((_, _, text), font) in self.pair.iter().zip(&self.fonts) {
            if !Arc::ptr_eq(&exact_face(&self.source, *text)?, font) {
                return Err(WatchfaceKitError::Font);
            }
        }
        self.check()
    }

    fn check_live(&self, ds: &DocState, specs: &[WatchfaceKitFace; 2], padding: Padding) -> Result<()> {
        if self.uid != ds.uid
            || self.input_revision != ds.source_and_selection_revision()
            || self.page != ds.page
            || !Arc::ptr_eq(&self.source, &ds.doc)
            || self.padding != padding
            || self.pair != assignment(ds, specs)?
        {
            return Err(WatchfaceKitError::StaleSource);
        }
        self.check_fonts()
    }

    pub fn run(self) -> Result<Pending> {
        self.check()?;
        let slots = [self.suggest(self.pair[0], &self.fonts[0])?, self.suggest(self.pair[1], &self.fonts[1])?];
        self.check_fonts()?;
        Ok(Pending { job: self, slots })
    }

    fn suggest(&self, (mode, root, text): Assignment, face: &Arc<figcraft_text::Face>) -> Result<Slots> {
        // No caller-supplied minute list or boxes. Both passes enumerate every legal
        // minute exactly once and retain only one snapshot plus five envelopes.
        let sample = |minute| {
            self.check()?;
            variants::resolve_minute(&self.source, self.page, root, text, mode, minute).map_err(WatchfaceKitError::Native)
        };
        let mut bounds = [Rect::ZERO; 5];
        for minute in 0..1440 {
            let (shown, expected) = sample(minute)?;
            variants::visit_glyph_bounds(&shown.document, text, &expected, face, |i, b| {
                bounds[i] = if minute == 0 { b } else { bounds[i].union(b) };
                Ok(())
            })
            .map_err(WatchfaceKitError::Native)?;
        }
        let slots = cells(bounds, self.padding)?;
        let pixels = slots.map(|s| s.cell);
        for minute in 0..1440 {
            let (shown, expected) = sample(minute)?;
            variants::verify_layout(&shown.document, text, &pixels, &expected, face).map_err(WatchfaceKitError::Native)?;
        }
        Ok(slots)
    }
}

fn cells(bounds: [Rect; 5], padding: Padding) -> Result<Slots> {
    let pad = u32::from(padding == Padding::One);
    let mut slots = ROLES.map(|role| TimeSlot { role, cell: PixelCell { x: 0, y: 0, width: 0, height: 0 } });
    for (slot, b) in slots.iter_mut().zip(bounds) {
        // Validate before casting to avoid saturating conversion. A union cannot
        // hide an out-of-canvas extremum. Empty or nonfinite glyphs fail on visit.
        if !b.is_finite() || b.x0 >= b.x1 || b.y0 >= b.y1 || b.x0 < 0. || b.y0 < 0. || b.x1 > f64::from(SIDE) || b.y1 > f64::from(SIDE) {
            return Err(WatchfaceKitError::Geometry);
        }
        let start = |n: f64| (n.floor() as u32).checked_sub(pad).ok_or(WatchfaceKitError::Geometry);
        let span = |n: f64, lo| (n.ceil() as u32).checked_add(pad).and_then(|hi| hi.checked_sub(lo)).ok_or(WatchfaceKitError::Geometry);
        let x = start(b.x0)?;
        let y = start(b.y0)?;
        slot.cell = PixelCell { x, y, width: span(b.x1, x)?, height: span(b.y1, y)? };
    }
    verify_slots(&slots)?;
    Ok(slots)
}

#[cfg(test)]
#[path = "watchface_suggestion_tests.rs"]
mod tests;
