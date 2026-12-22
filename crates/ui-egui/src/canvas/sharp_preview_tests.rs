//! A coarse preview doesn't blur what a refined image already showed sharply (#1793, #1815): after
//! a zoom out the refined image of the view before stays drawn over the preview where it is the
//! finer of the two, until the refined image of the new view comes; a zoom in far enough that the
//! preview is the finer one, or a switch to another page, leaves it out.

use figcraft_render::Retained;

use super::CanvasState;
use super::zoom_preview_tests::{document, job, view_at};
use crate::render_worker::{Done, preview_with, render_now};

fn show(c: &mut CanvasState, ctx: &egui::Context, d: Done) {
    c.take_render(ctx, d, egui::TextureOptions::LINEAR);
}

fn sharper_scale(c: &CanvasState) -> Option<f64> {
    c.sharper().map(|(_, v)| v.scale)
}

#[test]
fn reversing_zoom_keeps_the_wide_view_until_its_render_arrives() {
    let (s, _) = document();
    let ds = s.ds().unwrap();
    let here = Some((ds.uid, ds.page));
    let at = |scale| job(&ds.doc, ds.page, ds.uid, view_at((300.0, 200.0), scale, 400, 300));
    let ctx = egui::Context::default();
    let mut c = CanvasState::default();
    let wide = at(0.5);
    show(&mut c, &ctx, render_now(&wide).unwrap());
    let full = c.texture.as_ref().unwrap().id();

    // The user came back out while the close-up was rendering.
    c.want_view = Some(wide.view.clone());
    let close = at(2.0);
    let late = Done { seq: 2, ..render_now(&close).unwrap() };
    assert!(!super::shows(&c, &late, here), "the close-up would uncover most of the page");

    let preview = |j| preview_with(j, &mut Retained::default()).unwrap();
    show(&mut c, &ctx, preview(&wide));
    let coarse = c.texture.as_ref().unwrap().id();
    assert!(!super::shows(&c, &late, here), "keep the wide preview too");
    let ready = Done { seq: 3, ..render_now(&wide).unwrap() };
    assert!(super::shows(&c, &ready, here));
    show(&mut c, &ctx, ready);
    assert_eq!(c.texture.as_ref().unwrap().id(), full, "refinement updates the full-size texture");
    show(&mut c, &ctx, preview(&close));
    assert_eq!(c.texture.as_ref().unwrap().id(), coarse, "the next preview reuses the small texture");
}

#[test]
fn a_preview_keeps_the_sharper_refined_image_over_it_until_the_new_one_is_refined() {
    let (s, _) = document();
    let ds = s.ds().unwrap();
    let at = |scale: f64| job(&ds.doc, ds.page, ds.uid, view_at((300.0, 200.0), scale, 400, 300));
    let preview = |scale: f64| preview_with(&at(scale), &mut Retained::default()).expect("a preview");
    let ctx = egui::Context::default();
    let mut c = CanvasState::default();

    show(&mut c, &ctx, render_now(&at(2.0)).expect("a refined image"));
    assert!(c.sharper().is_none(), "a refined image needs nothing over it");

    // Zoom out: the image before is finer than the preview, so it stays over it.
    show(&mut c, &ctx, preview(1.0));
    let kept = sharper_scale(&c).expect("the refined image stays over the preview");
    // Another step of the same zoom: still the refined image from before, not the last preview.
    show(&mut c, &ctx, preview(0.5));
    assert_eq!(sharper_scale(&c), Some(kept));
    // A zoom in far enough that the preview is the finer one: it is left out.
    show(&mut c, &ctx, preview(16.0));
    assert!(c.sharper().is_none(), "a coarser image is not drawn over a finer preview");

    // The refined image of the new view replaces both.
    show(&mut c, &ctx, render_now(&at(16.0)).expect("refined"));
    assert!(c.sharper().is_none() && c.sharp.is_none());

    // A page switch drops it with the texture.
    show(&mut c, &ctx, preview(4.0));
    assert!(c.sharper().is_some());
    c.switch_to((ds.uid + 1, ds.page));
    assert!(c.sharper().is_none() && c.sharp.is_none());
}
