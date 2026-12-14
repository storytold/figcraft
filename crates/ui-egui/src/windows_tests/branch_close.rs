//! Closing a window right after an edit on a branch tab. The edit reaches the main file's saved
//! state only when the next command runs, so closing must look at the branch tabs themselves.

use super::*;

/// The main window with a file that has a branch tab, saved at `path`, then a rectangle drawn on
/// the branch as the last command.
fn edited_branch(path: &std::path::Path, save_as: Vec<std::path::PathBuf>) -> (egui::Context, FigApp) {
    let mut s = Session::new();
    s.execute("branch.create", &json!({"name": "Try"})).unwrap();
    s.execute("file.saveAs", &json!({"path": path.to_string_lossy()})).unwrap();
    let ctx = crate::framework::headless_context();
    let mut app = FigApp::new(s, Box::new(SaveAs { paths: save_as, asked: Default::default() }));
    frame(&ctx, &mut app, false);
    assert!(app.session.ds().unwrap().branch_of.is_some(), "the branch is shown");
    app.session.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    (ctx, app)
}

/// Rectangles on the branch of the file saved at `path`.
fn rects_on_branch(path: &std::path::Path) -> usize {
    let mut s = Session::new();
    s.execute("file.open", &json!({"path": path.to_string_lossy()})).unwrap();
    s.ds().unwrap().branches[0].head.nodes().filter(|n| n.name.starts_with("Rectangle")).count()
}

#[test]
fn closing_after_a_branch_edit_asks_and_save_keeps_it() {
    let d = temp_dir("branch");
    let path = d.join("a.figcraft");
    let (ctx, mut app) = edited_branch(&path, vec![]);
    frame(&ctx, &mut app, true);
    assert!(app.ui.confirm_close && !app.ui.quit, "the branch's edit is asked about");
    crate::windows::answer_close(&mut app, &ctx, crate::windows::CloseAnswer::Save);
    settle(&ctx, &mut app);
    assert_eq!(rects_on_branch(&path), 1, "saved with its file");
    assert!(app.ui.quit, "then the window closes");
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn a_cancelled_save_as_with_a_branch_edit_keeps_the_window_open() {
    let d = temp_dir("branch-cancelled");
    let (ctx, mut app) = edited_branch(&d.join("a.figcraft"), vec![]);
    // Without a path (a file downloaded rather than opened), Save asks where.
    app.session.docs[0].path = None;
    frame(&ctx, &mut app, true);
    crate::windows::answer_close(&mut app, &ctx, crate::windows::CloseAnswer::Save);
    settle(&ctx, &mut app);
    assert!(!app.ui.quit && app.ui.close_after_save_as.is_none(), "cancelled: open, and not asking where again");
    std::fs::remove_dir_all(&d).ok();
}
