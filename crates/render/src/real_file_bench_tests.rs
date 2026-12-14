//! Navigation timings in a real file named by `FIGCRAFT_BENCH_FILE` (a `.fig` or anything
//! `figcraft-format` opens), page by page, through `Retained` as the canvas renders. Run in release:
//! `FIGCRAFT_BENCH_FILE=big.fig cargo test --release -p figcraft-render --lib real_file_timings -- --ignored --nocapture`.
//! `FIGCRAFT_BENCH_PAGES` (names separated by `|`) picks the pages; the default is the file's
//! largest six. Each page is shown fitted, then zoomed in twice, panned and zoomed out, like the
//! canvas's Shift+1, Ctrl+= and arrow keys; then fitted again (the images decoded by then).

use std::sync::Arc;
use std::time::Instant;

use figcraft_doc::{Document, NodeId};

use crate::image_stats::{self, Step};
use crate::{Options, Retained, View};

/// The canvas size, in device pixels: a 4K screen's canvas between its panels.
const W: u32 = 2600;
const H: u32 = 1900;

fn opts() -> Options {
    Options { lod: true, magnified_image_pixels: true, ..Options::default() }
}

/// The view fitting `page`'s layers with a margin, as Shift+1 does.
fn fit(doc: &Document, page: NodeId) -> Option<View> {
    let kids = doc.node(page)?.children.clone();
    let b = doc.bounds_of(&kids)?;
    let scale = (f64::from(W) / b.width()).min(f64::from(H) / b.height()) * 0.92;
    let c = (b.x0 + b.width() / 2.0, b.y0 + b.height() / 2.0);
    Some(View { origin: (c.0 - f64::from(W) / 2.0 / scale, c.1 - f64::from(H) / 2.0 / scale), scale, width: W, height: H })
}

/// `v` zoomed by `k` about its centre.
fn zoom(v: &View, k: f64) -> View {
    let s = v.scale * k;
    let c = (v.origin.0 + f64::from(v.width) / 2.0 / v.scale, v.origin.1 + f64::from(v.height) / 2.0 / v.scale);
    View { origin: (c.0 - f64::from(v.width) / 2.0 / s, c.1 - f64::from(v.height) / 2.0 / s), scale: s, ..*v }
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

#[test]
#[ignore = "timing: needs FIGCRAFT_BENCH_FILE; run in release with --ignored --nocapture"]
fn real_file_timings() {
    let Ok(path) = std::env::var("FIGCRAFT_BENCH_FILE") else {
        println!("FIGCRAFT_BENCH_FILE is not set: nothing to time");
        return;
    };
    let t = Instant::now();
    let bytes = std::fs::read(&path).unwrap();
    let read_ms = ms(t);
    let t = Instant::now();
    let (doc, notes) = figcraft_format::fig::import(&bytes, "bench").unwrap();
    let import_ms = ms(t);
    drop(bytes);
    println!(
        "{path}: read {read_ms:.0} ms, import {import_ms:.0} ms, {} layers, {} images, {} notes ({} build)",
        doc.node_count(),
        doc.images.len(),
        notes.len(),
        if cfg!(debug_assertions) { "debug" } else { "release" }
    );
    let doc = Arc::new(doc);
    let named: Vec<(String, NodeId, usize)> =
        doc.pages.iter().filter_map(|p| doc.node(*p).map(|n| (n.name.clone(), *p, doc.subtree(*p).len()))).collect();
    let wanted: Vec<(String, NodeId, usize)> = match std::env::var("FIGCRAFT_BENCH_PAGES") {
        Ok(list) => list.split('|').filter_map(|name| named.iter().find(|(n, _, _)| n == name).cloned()).collect(),
        Err(_) => {
            let mut by_size = named.clone();
            by_size.sort_by_key(|(_, _, n)| std::cmp::Reverse(*n));
            by_size.truncate(6);
            by_size
        }
    };
    println!("each page starts with empty image caches");
    println!(
        "| page | layers | fit | in | in | pan | out | fit again | decodes (images first seen) | decode ms | finish ms | shrink ms | from larger | their ms |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|"
    );
    for (name, page, layers) in wanted {
        let Some(v0) = fit(&doc, page) else { continue };
        crate::images::clear_caches();
        let mut r = Retained::default();
        let (t0, i0) = (image_stats::times(), image_stats::images_decoded());
        let mut step = |v: &View| {
            let t = Instant::now();
            r.render(&doc, page, v, &opts()).unwrap();
            ms(t)
        };
        let fit_cold = step(&v0);
        let v1 = zoom(&v0, 2.0);
        let in1 = step(&v1);
        let v2 = zoom(&v1, 2.0);
        let in2 = step(&v2);
        let v3 = View { origin: (v2.origin.0 + 300.0 / v2.scale, v2.origin.1), ..v2 };
        let pan = step(&v3);
        let out = step(&zoom(&v3, 0.5));
        let again = step(&v0);
        let t1 = image_stats::times();
        let d = |s: Step| (t1[s as usize].0 - t0[s as usize].0, (t1[s as usize].1 - t0[s as usize].1) as f64 / 1e6);
        let (decodes, decode_ms) = d(Step::Decode);
        let (larger, larger_ms) = d(Step::FromLarger);
        println!(
            "| {name} | {layers} | {fit_cold:.0} | {in1:.0} | {in2:.0} | {pan:.0} | {out:.0} | {again:.0} | {decodes} ({}) | {decode_ms:.0} | {:.0} | {:.0} | {larger} | {larger_ms:.0} |",
            image_stats::images_decoded() - i0,
            d(Step::Finish).1,
            d(Step::Shrink).1,
        );
    }
}
