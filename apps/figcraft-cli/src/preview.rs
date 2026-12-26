//! `run --preview` and `export --sheet`: pictures of what a document holds and contact sheets of
//! them, with the layout problems found, so one call shows a script's result.

use std::path::{Path, PathBuf};

use figcraft_doc::{Document, NodeId};
use figcraft_engine::Session;
use figcraft_engine::file_access::{self, Access};
use figcraft_engine::sheet::{self, PAGES_PER_SHEET, REVIEW_TIME, Shown};

use crate::files::{plain, sanitize, write as write_file};
use crate::{CliError, CliResult, Io};

/// The longest side of a page's picture. Claude's high-resolution models read up to 2576 px
/// without scaling down, and no picture may pass 3000 px in a request with more than 20 of them.
const PAGE_SIDE: u32 = 2576;
/// Most pages one preview draws, so a script that opened a huge file doesn't write thousands.
const MAX_PAGES: usize = 200;
/// Most layout problems listed.
const MAX_LINES: usize = 40;

fn failed(dir: &str, e: impl std::fmt::Display) -> CliError {
    CliError::Failed(format!("can't write the preview to {dir}: {e}"))
}

/// The frames a preview or an export's sheets show, numbered, and how many top-level layers are on
/// none of them: those of the document, or of its page `only`.
pub fn shown(doc: &Document, only: Option<NodeId>, io: &mut Io) -> (Vec<Shown>, usize) {
    let (mut pages, loose) = sheet::pages(doc, only);
    if pages.len() > MAX_PAGES {
        errln!(io, "note: only the first {MAX_PAGES} of {} frames are shown", pages.len());
        pages.truncate(MAX_PAGES);
    }
    (pages, loose)
}

/// Write each top-level frame of `s`'s document as a picture into `dir`, then their contact sheets.
/// `keep`: files no picture may replace.
pub fn write(s: &Session, dir: &str, keep: &[PathBuf], io: &mut Io) -> CliResult<()> {
    let doc = s.doc().map_err(|e| failed(dir, e))?;
    let (pages, loose) = shown(doc, None, io);
    if pages.is_empty() {
        return Err(failed(dir, "the document has nothing to show"));
    }
    let digits = pages.len().to_string().len().max(2);
    let paths: Vec<String> = pages.iter().map(|p| join(dir, &format!("{:0digits$}-{}.png", p.number, sanitize(&p.name)))).collect();
    // Before the first picture, so a refusal leaves the folder as it was.
    refuse_replacing(dir, paths.iter().cloned().chain(sheet_paths(dir, pages.len())), keep)?;
    for (page, path) in pages.iter().zip(&paths) {
        let pix = sheet::picture(doc, page, 1.0, (PAGE_SIDE, PAGE_SIDE)).map_err(|e| failed(dir, e))?;
        let png = figcraft_render::encode_export(&pix, figcraft_doc::ExportFormat::Png, doc.color_profile).map_err(|e| failed(dir, e))?;
        write_file(path, &png).map_err(|e| failed(dir, e))?;
    }
    errln!(io, "wrote {} page picture(s) to {dir}", pages.len());
    sheets(doc, pages, loose, dir, keep, io)
}

/// Check `pages` for layout problems, write their contact sheets into `dir` and list both on
/// stderr. `loose`: top-level layers on no picture. `keep`: files no sheet may replace.
pub fn sheets(doc: &Document, mut pages: Vec<Shown>, loose: usize, dir: &str, keep: &[PathBuf], io: &mut Io) -> CliResult<()> {
    let paths = sheet_paths(dir, pages.len());
    refuse_replacing(dir, paths.iter().cloned(), keep)?;
    let reviewed = sheet::review(doc, &mut pages, REVIEW_TIME);
    for (on, path) in pages.chunks(PAGES_PER_SHEET).zip(&paths) {
        let (png, width, height) = sheet::sheet(doc, on).map_err(|e| failed(dir, e))?;
        write_file(path, &png).map_err(|e| failed(dir, e))?;
        let (first, last) = (on.first().map_or(0, |p| p.number), on.last().map_or(0, |p| p.number));
        errln!(io, "wrote {path} ({width}×{height}, pages {first}-{last})");
    }
    let with = pages.iter().filter(|p| !p.findings.is_empty()).count();
    errln!(io, "layout problems on {with} of {} checked page(s)", reviewed.pages);
    let lines: Vec<String> = pages.iter().flat_map(Shown::lines).collect();
    for line in lines.iter().take(MAX_LINES) {
        errln!(io, "  {}", plain(line));
    }
    if lines.len() > MAX_LINES {
        errln!(io, "  and {} more (design.audit lists them)", lines.len() - MAX_LINES);
    }
    if let Some(note) = sheet::note(pages.len(), reviewed, loose) {
        errln!(io, "note: {note}");
    }
    Ok(())
}

fn join(dir: &str, name: &str) -> String {
    Path::new(dir).join(name).to_string_lossy().into_owned()
}

/// The file names, without extension, of the sheets for `pages` pages.
pub fn sheet_stems(pages: usize) -> impl Iterator<Item = String> {
    (1..=pages.div_ceil(PAGES_PER_SHEET)).map(|n| if n == 1 { "_sheet".to_string() } else { format!("_sheet-{n}") })
}

fn sheet_paths(dir: &str, pages: usize) -> Vec<String> {
    sheet_stems(pages).map(|stem| join(dir, &format!("{stem}.png"))).collect()
}

/// Fail when one of `paths` may not be written, or is a file in `keep`: the run's input or output, or
/// a file a step read or wrote.
fn refuse_replacing(dir: &str, paths: impl Iterator<Item = String>, keep: &[PathBuf]) -> CliResult<()> {
    for path in paths {
        // Before anything looks at the path: on Windows a look at one on another computer contacts it.
        let file = file_access::allow(&path, Access::Write).map_err(|e| failed(dir, e))?;
        if file.exists() && keep.iter().any(|k| file_access::same_file(k, &file)) {
            return Err(failed(dir, format!("{path} is a file this run reads or writes, which it would replace: choose another folder")));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Confined, a path outside the write roots is refused for that before anything looks at it: a
    /// file there isn't found to be one of the run's, and on Windows no other computer is contacted,
    /// by its path or through a link (192.0.2.1 is an address for documentation, where nothing answers).
    #[test]
    fn a_path_outside_the_write_roots_is_refused_before_it_is_looked_at() {
        let d = std::env::temp_dir().join(format!("figcraft-cli-preview-roots-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for sub in ["root", "outside"] {
            std::fs::create_dir_all(d.join(sub)).unwrap();
            std::fs::write(d.join(sub).join("kept.png"), "x").unwrap();
        }
        let path = |rel: &str| d.join(rel).to_string_lossy().into_owned();
        let roots = std::sync::Arc::new(file_access::Roots::new(&[], &[path("root")]).unwrap());
        let refusal = |p: String, keep: &Path| {
            file_access::confined(Some(&roots), || refuse_replacing("look", std::iter::once(p), &[keep.to_path_buf()])).err().map(|e| match e {
                CliError::Usage(m) | CliError::Failed(m) => m,
            })
        };
        let kept = d.join("outside/kept.png");
        let e = refusal(path("outside/kept.png"), &kept).unwrap();
        assert!(e.contains("is outside the folders that may be written"), "{e}");
        assert!(refusal(path("root/kept.png"), &d.join("root/kept.png")).unwrap().contains("would replace"));
        assert_eq!(refusal(path("root/kept.png"), &kept), None);
        assert_eq!(refusal(path("root/new/01.png"), &kept), None);
        #[cfg(windows)]
        {
            for p in [r"\\192.0.2.1\share\01.png", "//192.0.2.1/share/01.png", r"\\?\UNC\192.0.2.1\share\01.png"] {
                let e = refusal(p.into(), &kept).expect(p);
                assert!(e.contains("is on another computer"), "{p}: {e}");
            }
            // Not every account may make links.
            if std::os::windows::fs::symlink_dir(r"\\192.0.2.1\share", d.join("root/remote")).is_ok() {
                let e = refusal(path("root/remote/01.png"), &kept).unwrap();
                assert!(e.contains("is outside the folders that may be written"), "{e}");
            }
        }
        let _ = std::fs::remove_dir_all(&d);
    }
}
