//! The crate's integration tests, built as one test binary.

#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod agents;
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod canvas_pan_release;
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod canvas_scrubby_zoom;
mod comment_open_other_page;
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod file_menu_pdf;
#[allow(clippy::unwrap_used)]
mod guide_label_narrow;
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod motion_selection;
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod recent_file_names;
