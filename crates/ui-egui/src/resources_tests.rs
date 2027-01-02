//! Shift+I opens the Assets panel (#710), from a collapsed sidebar and from the version history
//! too — and the toolbar has no Resources button for it any more (the left rail's Assets tab,
//! Shift+I, Alt+2 and View ▸ Panels ▸ Assets are the ways in).

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers};
use figcraft_engine::Session;

use crate::LeftTab;
use crate::layers_drag_tests::Ui;

fn shift_i(u: &mut Ui) {
    let modifiers = Modifiers::SHIFT;
    u.frame(vec![
        Event::Key { key: Key::I, physical_key: None, pressed: true, repeat: false, modifiers },
        Event::Key { key: Key::I, physical_key: None, pressed: false, repeat: false, modifiers },
    ]);
    u.frame(vec![]);
}

fn assets_shown(u: &Ui) -> bool {
    u.app.ui.left_tab == LeftTab::Assets && !u.app.ui.left_collapsed && !u.app.ui.versions.open
}

/// The three states the sidebar can be in when Shift+I is pressed.
fn starts() -> Vec<(&'static str, Ui)> {
    let shown = Ui::new(Session::new());
    let mut collapsed = Ui::new(Session::new());
    collapsed.app.ui.left_collapsed = true;
    let mut versions = Ui::new(Session::new());
    crate::versions::open(&mut versions.app);
    vec![("layers", shown), ("collapsed", collapsed), ("version history", versions)]
}

#[test]
fn shift_i_opens_the_assets_panel() {
    for (name, mut u) in starts() {
        u.frame(vec![]);
        shift_i(&mut u);
        assert!(assets_shown(&u), "{name}: the Assets panel is open");
    }
}

/// The toolbar's buttons, as screen readers get them.
fn toolbar_labels(u: &mut Ui) -> Vec<String> {
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let out = u.frame_output(vec![]);
    out.platform_output
        .accesskit_update
        .expect("an AccessKit update")
        .nodes
        .iter()
        .filter(|(_, n)| n.role() == Role::Button)
        .filter_map(|(_, n)| n.label().map(str::to_string))
        .collect()
}

#[test]
fn the_toolbar_has_no_resources_button() {
    let mut u = Ui::new(Session::new());
    let labels = toolbar_labels(&mut u);
    // Actions stays (the palette's button); Resources went (#1210).
    assert!(labels.iter().any(|l| l == "Actions"), "Actions is in the toolbar: {labels:?}");
    assert!(!labels.iter().any(|l| l == "Resources"), "no Resources button: {labels:?}");
}

/// Option+2 (Alt+2, emitting '™' on macOS) opens the Assets panel and focuses its search bar so
/// typing works immediately without inserting '™'.
#[test]
fn option_2_opens_assets_panel_and_focuses_search_without_tm() {
    let mut u = Ui::new(Session::new());
    u.frame(vec![]);
    u.frame_with(
        vec![
            Event::Key { key: Key::Num2, physical_key: Some(Key::Num2), pressed: true, repeat: false, modifiers: Modifiers::ALT },
            Event::Text("™".into()),
            Event::Key { key: Key::Num2, physical_key: Some(Key::Num2), pressed: false, repeat: false, modifiers: Modifiers::ALT },
        ],
        Modifiers::ALT,
    );
    u.frame(vec![]);
    assert!(assets_shown(&u), "Option+2 opens the Assets panel");
    let field_id = egui::Id::unique("asset_filter_field");
    assert!(u.ctx.memory(|m| m.has_focus(field_id)), "Assets search bar receives focus");
    let filter: String = u.ctx.data(|d| d.get_temp(egui::Id::unique("asset_filter"))).unwrap_or_default();
    assert_eq!(filter, "", "opening Option+2 does not insert '™'");

    // Subsequent typing goes straight into the Assets search field.
    u.frame(vec![Event::Text("btn".into())]);
    let filter: String = u.ctx.data(|d| d.get_temp(egui::Id::unique("asset_filter"))).unwrap_or_default();
    assert_eq!(filter, "btn");

    // Pressing Option+2 again while already focused in Assets search does not insert '™',
    // and preserves preceding text batched in the same frame before selecting the updated filter.
    u.frame_with(
        vec![
            Event::Text(" card".into()),
            Event::Key { key: Key::Num2, physical_key: Some(Key::Num2), pressed: true, repeat: false, modifiers: Modifiers::ALT },
            Event::Text("™".into()),
            Event::Key { key: Key::Num2, physical_key: Some(Key::Num2), pressed: false, repeat: false, modifiers: Modifiers::ALT },
        ],
        Modifiers::ALT,
    );
    let filter: String = u.ctx.data(|d| d.get_temp(egui::Id::unique("asset_filter"))).unwrap_or_default();
    assert_eq!(filter, "btn card", "preceding batched text is preserved before Option+2 selects all");
    // The updated filter is now selected, so typing on the next frame replaces it cleanly.
    u.frame(vec![Event::Text("icon".into())]);
    let filter: String = u.ctx.data(|d| d.get_temp(egui::Id::unique("asset_filter"))).unwrap_or_default();
    assert_eq!(filter, "icon", "next-frame typing replaces the selected filter");

    // When the interface is hidden or minimized, Option+2 restores it and focuses Assets search immediately.
    for cmd in ["view.toggleUi", "view.minimize"] {
        let mut u = Ui::new(Session::new());
        u.frame(vec![]);
        u.app.run(cmd, serde_json::json!({"on": true}));
        u.frame(vec![]);
        u.frame_with(
            vec![
                Event::Key { key: Key::Num2, physical_key: Some(Key::Num2), pressed: true, repeat: false, modifiers: Modifiers::ALT },
                Event::Text("™".into()),
                Event::Key { key: Key::Num2, physical_key: Some(Key::Num2), pressed: false, repeat: false, modifiers: Modifiers::ALT },
            ],
            Modifiers::ALT,
        );
        u.frame(vec![]);
        let view = &u.app.session.ds().unwrap().view;
        assert!(!view.ui_hidden && !view.ui_minimized, "{cmd}: Option+2 restores the interface");
        assert!(assets_shown(&u), "{cmd}: Option+2 shows the Assets panel");
        assert!(u.ctx.memory(|m| m.has_focus(field_id)), "{cmd}: Assets search bar receives focus immediately");
    }
}
