//! Native PSD import and export tasks for the desktop and command registry.

mod export;
mod file_guard;
use file_guard::{FileGuard, Stop};

use std::io::Read as _;
use std::path::Path;
use std::time::Duration;

use figcraft_doc::{Document, Node, NodeId, NodeKind};
use figcraft_format::psd::{self, Imported, ImportedLayer, MAX_FILE_BYTES};
use serde::Serialize;
use serde_json::{Value, json};

pub use export::{ExportSelection, ExportSnapshot, export_snapshot, selection};
pub use figcraft_format::psd::{
    DEFAULT_SCALE, Error, MAX_CANVAS_PIXELS, MAX_DEPTH, MAX_DIMENSION, MAX_LAYERS, MAX_TOTAL_PIXELS, Progress, SCALES, Stage, Warning,
};

use crate::{Session, bad, file_access, params};

pub const FILE_MIB: u64 = MAX_FILE_BYTES / (1024 * 1024);

const TIME_LIMIT: Duration = Duration::from_secs(5 * 60);

#[derive(Clone)]
pub struct Job {
    guard: FileGuard,
}

impl Default for Job {
    fn default() -> Self {
        Self { guard: FileGuard::new(TIME_LIMIT) }
    }
}

impl Job {
    pub fn cancel(&self) {
        self.guard.cancel();
    }

    pub fn check(&self) -> Result<(), Error> {
        self.guard.remaining().map(|_| ()).map_err(|stop| match stop {
            Stop::Cancelled => Error::Cancelled,
            Stop::TimedOut => Error::TimedOut,
        })
    }
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub layers: usize,
    pub bytes: u64,
    pub warnings: Vec<Warning>,
}

#[derive(Clone, Copy)]
pub struct ImportTarget {
    uid: u64,
    page: NodeId,
    center: (f64, f64),
}

pub fn import_target_at(s: &Session, center: Option<(f64, f64)>) -> Result<ImportTarget, Error> {
    let ds = s.ds().map_err(|_| Error::Target)?;
    ensure_editable(s, ds)?;
    let center = center.filter(|(x, y)| x.is_finite() && y.is_finite()).unwrap_or((ds.view.cx, ds.view.cy));
    Ok(ImportTarget { uid: ds.uid, page: ds.page, center })
}

pub fn check_import_target(s: &Session, target: ImportTarget) -> Result<(), Error> {
    editable_target_index(s, target).map(|_| ())
}

fn editable_target_index(s: &Session, target: ImportTarget) -> Result<usize, Error> {
    let index = s.docs.iter().position(|d| d.uid == target.uid && d.doc.pages.contains(&target.page)).ok_or(Error::Target)?;
    ensure_editable(s, &s.docs[index])?;
    Ok(index)
}

fn ensure_editable(s: &Session, ds: &crate::DocState) -> Result<(), Error> {
    if ds.preview.is_some() || s.live_read_only(ds.uid).is_some() {
        return Err(Error::ReadOnly);
    }
    // Desktop completion bypasses command dispatch. Ending a live preview would restore
    // its base document over the imported layers. Check the target, even in another tab.
    if ds.interaction.is_some() || ds.text_edit.is_some() || ds.text_preview.is_some() {
        return Err(Error::Busy);
    }
    Ok(())
}

#[derive(Clone)]
pub struct PsdInput {
    path: std::path::PathBuf,
    pub name: String,
    pub bytes: u64,
}

impl PsdInput {
    pub fn choose(path: &Path) -> Result<Self, Error> {
        if !is_psd(path) {
            return Err(Error::FileType);
        }
        let name = path.file_name().ok_or(Error::FileType)?.to_string_lossy().into_owned();
        let meta = file_access::metadata(path).map_err(|_| Error::Read)?;
        if !meta.is_file() {
            return Err(Error::Read);
        }
        if meta.len() > MAX_FILE_BYTES {
            return Err(Error::FileSize);
        }
        Ok(Self { name, bytes: meta.len(), path: path.to_path_buf() })
    }
}

pub fn is_psd(path: &Path) -> bool {
    path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| ext.eq_ignore_ascii_case("psd"))
}

pub struct PreparedImport {
    label: String,
    imported: Imported,
    bytes: u64,
}

pub fn prepare_import(input: PsdInput, job: &Job, mut progress: impl FnMut(Progress)) -> Result<PreparedImport, Error> {
    report_progress(job, &mut progress, Stage::Read, 0, 0)?;
    let bytes = read_file(&input.path, job, &mut progress)?;
    let byte_count = bytes.len() as u64;
    let imported =
        psd::read(&bytes, |p| report_progress(job, &mut progress, p.stage, p.done, p.total), figcraft_text::fontdb::scan_system_fonts, local_font)?;
    job.check()?;
    let label = input.path.file_stem().filter(|x| !x.is_empty()).map(|x| x.to_string_lossy().into_owned()).unwrap_or(input.name);
    Ok(PreparedImport { label, imported, bytes: byte_count })
}

fn read_file(path: &Path, job: &Job, mut progress: impl FnMut(Progress)) -> Result<Vec<u8>, Error> {
    let metadata = file_access::metadata(path).map_err(|_| Error::Read)?;
    if metadata.len() > MAX_FILE_BYTES {
        return Err(Error::FileSize);
    }
    let (_, mut file, len) = file_access::open_capped(path, MAX_FILE_BYTES).map_err(|_| Error::Read)?;
    let mut bytes = Vec::with_capacity(len as usize);
    let mut chunk = vec![0; 1024 * 1024];
    loop {
        report_progress(job, &mut progress, Stage::Read, bytes.len(), len as usize)?;
        let read = file.read(&mut chunk).map_err(|_| Error::Read)?;
        if read == 0 {
            break;
        }
        if (bytes.len() + read) as u64 > MAX_FILE_BYTES {
            return Err(Error::FileSize);
        }
        bytes.extend_from_slice(&chunk[..read]);
    }
    Ok(bytes)
}

fn local_font(postscript: &str) -> (String, String, bool) {
    use figcraft_text::fontdb;
    if let Some((family, style)) = fontdb::postscript_face(postscript) {
        return (family, style, false);
    }
    if fontdb::has_family(postscript) {
        return (postscript.to_string(), "Regular".into(), false);
    }
    let fallback = fontdb::stand_in_family(postscript, "Regular").unwrap_or_else(|| figcraft_doc::DEFAULT_FONT.into());
    (fallback, "Regular".into(), true)
}

pub(super) fn report_progress(job: &Job, progress: &mut impl FnMut(Progress), stage: Stage, done: usize, total: usize) -> Result<(), Error> {
    job.check()?;
    progress(Progress { stage, done, total });
    Ok(())
}

/// Apply the prepared document to its original page. Grouping means failure restores the previous
/// document, including its image store and selection, and a success adds one undo record.
pub fn commit_import(s: &mut Session, target: ImportTarget, prepared: PreparedImport, job: &Job) -> Result<Report, Error> {
    job.check()?;
    let index = editable_target_index(s, target)?;
    let before = s.active;
    s.active = index;
    let result = crate::guard::run("file.importPsd", || s.grouped("Import PSD", |s| insert_import(s, target, prepared, job)));
    s.active = before;
    result.map_err(|_| job.check().err().unwrap_or(Error::Target))
}

fn insert_import(s: &mut Session, target: ImportTarget, prepared: PreparedImport, job: &Job) -> crate::Result<Report> {
    let PreparedImport { label, imported, bytes } = prepared;
    let Imported { width, height, layers, images, layer_count, warnings } = imported;
    let before = s.ds()?.doc.clone();
    let doc = s.doc_mut()?;
    let (w, h) = (f64::from(width), f64::from(height));
    let mut frame = Node::new(doc.alloc_id(), NodeKind::Frame, &label, w, h);
    frame.transform = figcraft_doc::geom::Affine::translate(((target.center.0 - w / 2.0).round(), (target.center.1 - h / 2.0).round()));
    frame.fills.clear();
    frame.clip = true;
    let root = doc.insert(frame, target.page, None)?;
    doc.images.extend(images);
    insert_layers(doc, root, layers)?;
    crate::derived::normalize(doc, &before);
    job.check().map_err(|e| bad("file.importPsd", e.message()))?;
    if s.page()? == target.page {
        s.set_selection(vec![root]);
    } else {
        s.ds_mut()?.revision += 1;
    }
    Ok(Report { name: label, width, height, layers: layer_count, bytes, warnings })
}

fn insert_layers(doc: &mut Document, root: NodeId, layers: Vec<ImportedLayer>) -> crate::Result<()> {
    for mut layer in layers {
        if let Some((x, y)) = layer.point_origin
            && let Some((anchor_x, anchor_y)) = export::text_anchor(&layer.node)
        {
            layer.node.transform *= figcraft_doc::geom::Affine::translate((x - anchor_x, y - anchor_y));
        }
        layer.node.id = doc.alloc_id();
        let id = doc.insert(layer.node, root, None)?;
        insert_layers(doc, id, layer.children)?;
    }
    Ok(())
}

pub(super) fn import_command(s: &mut Session, p: &Value) -> crate::Result<Value> {
    const ID: &str = "file.importPsd";
    let path = params::req_string(ID, p, "path")?;
    let job = Job::default();
    let result = (|| {
        let target = import_target_at(s, None)?;
        let input = PsdInput::choose(Path::new(&path))?;
        let prepared = prepare_import(input, &job, |_| {})?;
        insert_import(s, target, prepared, &job).map_err(|_| job.check().err().unwrap_or(Error::Target))
    })();
    Ok(json!(result.map_err(|e| bad(ID, e.message()))?))
}

pub(super) fn export_command(s: &mut Session, p: &Value) -> crate::Result<Value> {
    const ID: &str = "file.exportPsd";
    let path = params::req_string(ID, p, "path")?;
    let scale = if params::get(p, "scale").is_some() { params::req_num(ID, p, "scale")? } else { DEFAULT_SCALE };
    if !SCALES.contains(&scale) {
        return Err(bad(ID, "Scale must be 1, 2 or 3"));
    }
    let result = (|| {
        let snapshot = ExportSnapshot::capture(s, scale)?;
        export_snapshot(snapshot, Path::new(&path), &Job::default(), |_| {})
    })();
    Ok(json!(result.map_err(|e| bad(ID, e.message()))?))
}
