//! The FigCraft egui frontend.
//!
//! A thin shell over [`figcraft_engine::Session`]: panels read engine state and act by running
//! commands; the canvas forwards pointer events to the engine's tools and draws overlays. Nothing
//! below this crate knows about egui, so the frontend can be replaced.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

/// FigCraft as craft-update knows it, with its 128 px icon and accent colour: the update
/// prompt shows both, and an AppImage's menu entry gets the icon.
#[cfg(not(target_arch = "wasm32"))]
pub const UPDATE_APP: craft_update::app::App = craft_update::app::App {
    icon_png: Some(include_bytes!("../../../assets/app-icon/hicolor/128x128/apps/ai.storyteller.figcraft.png")),
    accent: Some([0x02, 0xda, 0x96]),
    ..craft_update::suite::FIGCRAFT
};

pub mod a11y;
#[cfg(not(target_arch = "wasm32"))]
pub mod agents;
pub mod bidi;
pub mod canvas;
pub mod channel;
#[cfg(not(target_arch = "wasm32"))]
pub mod chat;
pub mod cjk;
mod combo_menu;
pub mod control;
#[cfg(not(target_arch = "wasm32"))]
mod control_async;
mod controls;
mod design_paste;
pub mod dialogs;
pub mod document_store;
pub mod framework;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod generate_vector;
pub mod home;
pub mod i18n;
pub mod icons;
pub mod live;
pub mod menus;
pub mod motion;
pub mod notices;
mod packed;
pub mod pending_open;
pub mod popover;
pub mod present;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod rename_layers;
pub mod restore;
pub mod shortcuts;
pub mod tabs;
pub mod theme;
pub mod toolbar;
pub mod ui_scale;
pub mod view_only;
pub mod widgets;
pub mod windows;

#[cfg(test)]
mod accent_preferences_tests;
#[cfg(test)]
mod agent_roots_tests;
#[cfg(test)]
mod agents_preferences_tests;
#[cfg(test)]
mod align_grid_double_click_tests;
#[cfg(test)]
mod alt_digit_claims_tests;
#[cfg(test)]
mod board_connect_tests;
#[cfg(test)]
mod board_fit_tests;
#[cfg(test)]
mod board_line_tests;
#[cfg(test)]
mod board_mention_ui_tests;
#[cfg(test)]
mod board_mind_layout_ui_tests;
#[cfg(test)]
mod board_mind_outline_ui_tests;
#[cfg(test)]
mod board_own_templates_ui_tests;
#[cfg(test)]
mod board_picker_tests;
#[cfg(test)]
mod board_stack_ui_tests;
#[cfg(test)]
mod board_ui_tests;
#[cfg(test)]
mod bound_paint_chip_tests;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod chat_tests;
#[cfg(test)]
mod cjk_ui_size_tests;
#[cfg(test)]
mod code_connect_panel_tests;
#[cfg(test)]
mod control_async_tests;
#[cfg(test)]
mod design_map_tests;
#[cfg(test)]
mod embed_tests;
#[cfg(test)]
mod emoji_font_tests;
#[cfg(test)]
mod eraser_bar_tests;
#[cfg(test)]
mod find_results_tests;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod generate_vector_tests;
#[cfg(test)]
mod image_double_click_tests;
#[cfg(test)]
mod ink_bar_pens_tests;
#[cfg(test)]
mod point_accent_tests;
#[cfg(test)]
mod publish_withdraw_tests;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod rename_layers_tests;
#[cfg(test)]
mod sandbox_unreadable_tests;
#[cfg(test)]
mod scrollbar_tests;
#[cfg(test)]
mod stamp_wheel_tests;
#[cfg(test)]
mod theme_startup_tests;
#[cfg(test)]
mod timer_music_tests;

#[cfg(test)]
mod a11y_tests;
#[cfg(test)]
mod async_dialog_tests;
#[cfg(test)]
mod blend_preview_tests;
#[cfg(test)]
mod board_reading_order_tests;
#[cfg(test)]
mod bool_menu_icon_tests;
#[cfg(test)]
mod branch_ui_tests;
#[cfg(test)]
mod canvas_autopan_tests;
#[cfg(test)]
mod canvas_double_click_tests;
#[cfg(test)]
mod canvas_drag_tests;
#[cfg(test)]
mod canvas_fixes_tests;
#[cfg(test)]
mod canvas_hover_tests;
#[cfg(test)]
mod canvas_image_rect_tests;
#[cfg(test)]
mod canvas_live_drag_tests;
#[cfg(test)]
mod clipboard_fence_tests;
#[cfg(test)]
mod colorpicker_contrast_tests;
#[cfg(test)]
mod colorpicker_eyedropper_tests;
#[cfg(test)]
mod colorpicker_selection_tests;
#[cfg(test)]
mod comments_tests;
#[cfg(test)]
mod component_conflicts_tests;
#[cfg(test)]
mod component_docs_link_tests;
#[cfg(test)]
mod component_header_tests;
#[cfg(test)]
mod component_props_reorder_tests;
#[cfg(test)]
mod component_set_narrow_tests;
#[cfg(test)]
mod component_slot_search_tests;
#[cfg(test)]
mod component_swap_default_tests;
#[cfg(test)]
mod component_swap_search_tests;
#[cfg(test)]
mod constraints_square_tests;
#[cfg(test)]
mod context_menu_locked_tests;
#[cfg(test)]
mod context_menu_tests;
#[cfg(test)]
mod corner_individual_tests;
#[cfg(test)]
mod create_multiple_menu_tests;
#[cfg(test)]
mod crop_image_tests;
#[cfg(test)]
mod cursors_tests;
#[cfg(test)]
mod dash_pattern_tests;
#[cfg(test)]
mod design_paste_tests;
#[cfg(test)]
mod dev_mode_tests;
#[cfg(test)]
mod devmode_tail_tests;
#[cfg(test)]
mod display_name_tests;
#[cfg(test)]
mod docked_panel_tests;
#[cfg(test)]
mod draw_mode_toolbar_tests;
#[cfg(test)]
mod drop_position_tests;
#[cfg(test)]
mod duplicate_paint_tests;
#[cfg(test)]
mod export_layout_ui_tests;
#[cfg(test)]
mod export_name_tests;
#[cfg(test)]
mod export_preview_tests;
#[cfg(test)]
mod field_ellipsis_tests;
#[cfg(test)]
mod field_tests;
#[cfg(test)]
mod field_wheel_tests;
#[cfg(test)]
mod font_menu_regrow_tests;
#[cfg(test)]
mod frame_add_tests;
#[cfg(test)]
mod frame_label_tests;
#[cfg(test)]
mod frame_new_from_selection_tests;
#[cfg(test)]
mod frame_preset_menu_tests;
#[cfg(test)]
mod gap_handle_tests;
#[cfg(test)]
mod glass_drag_tests;
#[cfg(test)]
mod go_to_main_shortcut_tests;
#[cfg(test)]
mod gradient_shorthand_tests;
#[cfg(test)]
mod guide_release_tests;
#[cfg(test)]
mod guide_snap_tests;
#[cfg(test)]
mod header_icon_size_tests;
#[cfg(test)]
mod hex_field_target_tests;
#[cfg(test)]
mod home_projects_tests;
#[cfg(test)]
mod home_recents_tests;
#[cfg(test)]
mod home_tests;
#[cfg(test)]
mod host_save_tests;
#[cfg(test)]
mod icon_button_size_tests;
#[cfg(test)]
mod idle_tests;
#[cfg(test)]
mod image_alt_tests;
#[cfg(test)]
mod ime_tests;
#[cfg(test)]
mod import_report_tests;
#[cfg(test)]
mod inspect_fields_tests;
#[cfg(test)]
mod instances_shared_props_tests;
#[cfg(test)]
mod layers_behaviour_tests;
#[cfg(test)]
mod layers_component_rows_tests;
#[cfg(test)]
mod layers_drag_tests;
#[cfg(test)]
mod layers_keyboard_tests;
#[cfg(test)]
mod layers_keys_tests;
#[cfg(test)]
mod layers_rename_tests;
#[cfg(test)]
mod layers_wide_names_tests;
#[cfg(test)]
mod layout_grid_nested_tests;
#[cfg(test)]
mod layout_grid_opaque_tests;
#[cfg(test)]
mod layout_scroll_click_tests;
#[cfg(test)]
mod layout_settings_tests;
#[cfg(test)]
mod library_beacon_tests;
#[cfg(test)]
mod library_compare_tests;
#[cfg(test)]
mod link_paste_tests;
#[cfg(test)]
mod linked_style_row_tests;
#[cfg(test)]
mod live_chat_tests;
#[cfg(test)]
mod live_docs_tests;
#[cfg(test)]
mod live_join_tests;
#[cfg(test)]
mod live_joining_tests;
#[cfg(test)]
mod live_layer_link_tests;
#[cfg(test)]
mod live_publish_to_tests;
#[cfg(test)]
mod live_server_tests;
#[cfg(test)]
mod live_share_tests;
#[cfg(test)]
mod live_tests;
#[cfg(test)]
mod live_text_tests;
#[cfg(test)]
mod local_fonts_tests;
#[cfg(test)]
mod make_slot_naming_tests;
#[cfg(test)]
mod markdown_panel_tests;
#[cfg(test)]
mod match_preview_tests;
#[cfg(test)]
mod measure_nudge_tests;
#[cfg(test)]
mod menu_aim_tests;
#[cfg(test)]
mod menu_contrast_tests;
#[cfg(test)]
mod menu_input_tests;
#[cfg(test)]
mod menu_overflow_tests;
#[cfg(test)]
mod menu_scroll_tests;
#[cfg(test)]
mod mind_image_ui_tests;
#[cfg(test)]
mod mind_map_handle_ui_tests;
#[cfg(test)]
mod mind_paste_tests;
#[cfg(test)]
mod mirror_tests;
#[cfg(test)]
mod missing_fonts_tests;
#[cfg(test)]
mod more_shapes_panel_tests;
#[cfg(test)]
mod motion_animation_tests;
#[cfg(test)]
mod motion_audio_tests;
#[cfg(test)]
mod motion_timeline_tests;
#[cfg(test)]
mod naming_tests;
#[cfg(test)]
mod nav_bar_tests;
#[cfg(test)]
mod notices_tests;
#[cfg(test)]
mod number_format_tests;
#[cfg(test)]
mod online_tests;
#[cfg(test)]
mod open_issues_tests;
#[cfg(test)]
mod padding_individual_tests;
#[cfg(test)]
mod page_variable_modes_tests;
#[cfg(test)]
mod pages_scroll_tests;
#[cfg(test)]
mod palette_shortcut_tests;
#[cfg(test)]
mod palette_tests;
#[cfg(test)]
mod panel_remove_tests;
#[cfg(test)]
mod panel_reorder_tests;
#[cfg(test)]
mod panel_width_tests;
mod panels;
#[cfg(test)]
mod paste_image_tests;
#[cfg(test)]
mod paste_replace_svg_tests;
#[cfg(test)]
mod pen_mode_tests;
#[cfg(test)]
mod perf_tests;
#[cfg(test)]
mod pixel_grid_tests;
#[cfg(test)]
mod place_queue_tests;
#[cfg(test)]
mod plugin_import_tests;
#[cfg(test)]
mod plugin_panel_tests;
#[cfg(test)]
mod plugin_save_ui_tests;
#[cfg(test)]
mod plugins_browse_tests;
#[cfg(test)]
mod popover_tests;
#[cfg(test)]
mod popup_width_tests;
#[cfg(test)]
mod preferences_sections_tests;
#[cfg(test)]
mod present_copy_link_tests;
#[cfg(test)]
mod present_links_tests;
#[cfg(test)]
mod present_options_tests;
#[cfg(test)]
mod present_tab_tests;
#[cfg(test)]
mod present_tests;
#[cfg(test)]
mod present_view_tests;
#[cfg(test)]
mod present_window_tests;
#[cfg(test)]
mod preview_window_tests;
#[cfg(test)]
mod property_menu_tests;
mod property_rows;
#[cfg(test)]
mod property_rows_tests;
#[cfg(test)]
mod proto_editor_tests;
#[cfg(test)]
mod proto_overlay_background_tests;
#[cfg(test)]
mod proto_reorder_tests;
#[cfg(test)]
mod proto_responsive_tests;
#[cfg(test)]
mod proto_variant_connect_tests;
#[cfg(test)]
mod range_fill_opacity_tests;
#[cfg(test)]
mod region_fill_rows_tests;
#[cfg(test)]
mod region_video_fill_tests;
#[cfg(test)]
mod resources_tests;
#[cfg(test)]
mod restore_tests;
#[cfg(test)]
mod sampled_color_tests;
#[cfg(test)]
mod save_as_tests;
#[cfg(test)]
mod select_all_tests;
#[cfg(test)]
mod selection_colors_picker_tests;
#[cfg(test)]
mod selection_colors_tests;
#[cfg(test)]
mod server_files_tests;
#[cfg(test)]
mod shortcut_file_tests;
#[cfg(test)]
mod shortcut_keys_tests;
#[cfg(test)]
mod shortcut_rebind_tests;
#[cfg(test)]
mod shortcuts_panel_tests;
#[cfg(test)]
mod shortcuts_tests;
#[cfg(test)]
mod stroke_row_tests;
#[cfg(test)]
mod stroke_settings_tests;
#[cfg(test)]
mod style_copy_tests;
#[cfg(test)]
mod style_folder_rename_tests;
#[cfg(test)]
mod style_props_tests;
#[cfg(test)]
mod tab_copy_id_tests;
#[cfg(test)]
mod tab_groups_tests;
#[cfg(test)]
mod table_paste_tests;
#[cfg(test)]
mod text_enter_tests;
#[cfg(test)]
mod text_link_tests;
#[cfg(test)]
mod text_mixed_fill_tests;
#[cfg(test)]
mod text_paste_style_tests;
#[cfg(test)]
mod tidy_tests;
#[cfg(test)]
mod titlebar_tests;
#[cfg(test)]
mod toolbar_tab_mirror_tests;
#[cfg(test)]
mod ui_params_tests;
#[cfg(test)]
mod ui_scale_tests;
#[cfg(test)]
mod unconnected_library_tests;
#[cfg(test)]
mod usage_chart_tests;
#[cfg(test)]
mod usage_summary_tests;
#[cfg(test)]
mod variable_picker_tests;
#[cfg(test)]
mod variables_calc_ui_tests;
#[cfg(test)]
mod variables_clipboard_tests;
#[cfg(test)]
mod variables_drag_tests;
#[cfg(test)]
mod variables_export_ui_tests;
#[cfg(test)]
mod variables_group_create_tests;
#[cfg(test)]
mod variables_import_ui_tests;
#[cfg(test)]
mod variables_keyboard_tests;
#[cfg(test)]
mod variables_rename_tests;
#[cfg(test)]
mod variables_select_tests;
#[cfg(test)]
mod variables_window_resize_tests;
#[cfg(test)]
mod variant_add_tests;
#[cfg(test)]
mod variant_own_value_tests;
#[cfg(test)]
mod variants_discovery_tests;
#[cfg(test)]
mod vector_align_tests;
#[cfg(test)]
mod vector_handle_cursor_tests;
#[cfg(test)]
mod vector_keys_tests;
#[cfg(test)]
mod vector_panel_tests;
#[cfg(test)]
mod vector_point_radius_tests;
#[cfg(test)]
mod vector_point_xy_tests;
#[cfg(test)]
mod vector_tail_ui_tests;
#[cfg(test)]
mod vectorize_menu_tests;
#[cfg(test)]
mod version_compare_ui_tests;
#[cfg(test)]
mod video_layer_icon_tests;
#[cfg(test)]
mod view_only_tests;
#[cfg(test)]
mod vote_history_ui_tests;
#[cfg(test)]
mod vote_voters_tests;
#[cfg(test)]
mod web_clipboard_tests;
#[cfg(test)]
mod web_save_tests;
#[cfg(test)]
mod windows_qa_tests;
#[cfg(test)]
mod windows_tests;
pub use canvas::board_bar;
pub use canvas::board_connect;
pub use canvas::board_facilitate;
pub use canvas::board_fit;
pub use canvas::board_mention;
pub use canvas::comments;
pub use canvas::cursors;
pub use canvas::frame_add;
pub use canvas::frame_labels;
pub use canvas::frame_stats;
pub use canvas::guides;
pub use canvas::handles;
pub use canvas::live_text;
pub use canvas::measure_overlay;
pub use canvas::mind_handles;
pub use canvas::place_queue;
pub use canvas::proto_canvas;
pub use canvas::render_worker;
use canvas::selection_spacing;
pub use canvas::stamp_wheel;
pub use canvas::variant_add;
pub use canvas::widget_bar;
pub use dialogs::branch_ui;
pub use dialogs::check_designs;
pub use dialogs::credits;
pub use dialogs::import_report;
pub use dialogs::missing_fonts;
pub use dialogs::plugins_ui;
pub use dialogs::sampled_color;
pub use dialogs::updates_ui;
pub use dialogs::variables_panel;
pub use dialogs::version_compare;
pub use home::home_projects;
pub use home::home_recents;
pub use home::online;
pub use panels::assets_panel;
pub use panels::component_panel;
pub use panels::dev_compare;
pub use panels::dev_mode;
pub use panels::export_panel;
pub use panels::frame_presets;
#[cfg(not(target_arch = "wasm32"))]
pub use panels::icons_panel;
pub use panels::layers;
pub use panels::layout_panel;
pub use panels::list_drag;
pub use panels::markdown_panel;
pub use panels::mind_outline;
pub use panels::proto_editor;
pub use panels::proto_media;
pub use panels::proto_panel;
pub use panels::right;
pub use panels::scale_panel;
pub use panels::section_panel;
pub use panels::selection_colors;
pub use panels::shapes_panel;
pub use panels::shortcuts_panel;
pub use panels::typography;
pub use panels::variable_ui;
pub use panels::vector_panel;
pub use panels::versions;
use widgets::board_picker;
pub use widgets::colorpicker;
pub use widgets::field_math;
pub use widgets::font_preview;
pub use widgets::style_picker;

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context as TaskContext, Poll, Wake, Waker};

use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::{Value, json};

pub use control::{ControlReply, ControlRequest, RequestGate, RequestState};
pub use home_projects::{ProjectsNotSaved, ProjectsNotice};

mod app;
mod clock;
mod open;
mod selection_cache;
mod services;
mod state;
pub mod timer_music;

pub(crate) use clock::repaint_in;
pub use clock::{AUTO_SAVE_SECS, AUTOSAVE_SECS, FrameClock, ToastClock};
pub(crate) use open::{drop_overlay, dropped_bytes, is_document, opens};
pub use services::{
    ContentsFuture, Delivery, DialogFuture, MAX_CLIPBOARD_PNG_BYTES, ManyContentsFuture, ManyFuture, NoServices, ReadFuture, Services, TextFuture,
    ThumbnailFuture, browser_can_read, browser_stopped, egui_copy_png, egui_copy_text, save_forgotten_on_open, save_unconfirmed, unreadable,
};
use services::{DialogDone, PickFuture, Picked, RepaintWaker};
pub use state::{
    AutoSaveEncoding, CANVAS_MIN, LEFT_PANEL, LeftTab, MobilePanel, NARROW_WIDTH, PANEL_DEFAULT, RIGHT_PANEL, RightTab, TitleBar, fit_panels,
};

/// A native dialog in flight. The app keeps working while it is open, so its result goes to the
/// file and window it was opened for, not to whichever is in front when it closes.
struct PendingDialog {
    future: PickFuture,
    /// What was picked, kept until the window that holds `doc` draws.
    picked: Option<Picked>,
    done: DialogDone,
    /// The file it acts on (`None`: none, such as Open).
    doc: Option<u64>,
    /// The window it was opened from.
    window: u64,
}

impl UiState {
    /// Opens the left panel; a narrow window shows it in place of the right one.
    pub fn open_left_panel(&mut self) {
        self.left_collapsed = false;
        self.mobile_panel = Some(MobilePanel::Left);
    }

    /// Closes the left panel.
    pub fn close_left_panel(&mut self) {
        self.left_collapsed = true;
        if self.mobile_panel == Some(MobilePanel::Left) {
            self.mobile_panel = None;
        }
    }
}

/// Run by the focused window at the end of each of its frames ([`on_keys_held`]).
static KEYS_HELD_HOOK: std::sync::OnceLock<fn(&FigApp)> = std::sync::OnceLock::new();

/// Have `hook` run with the focused window's state ([`UiState::keys_held`]) at the end of each of
/// its frames: a menu outside the windows (the macOS menu bar) learns what has the keys before the
/// next key or click reaches it, not at the main window's next pass. Set once; later calls are
/// ignored.
pub fn on_keys_held(hook: fn(&FigApp)) {
    let _ = KEYS_HELD_HOOK.set(hook);
}

/// What has a window's keys, for a menu outside the windows ([`UiState::keys_held`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeysHeld {
    /// A text field, or a text layer being edited on the canvas.
    pub text: bool,
    /// A dialog.
    pub dialog: bool,
    /// The Keyboard shortcuts panel, recording a new shortcut.
    pub recording: bool,
}

/// UI-only state (serialisable for `ui.inspect`).
pub struct UiState {
    /// The widths asked for the side panels (a drag of their edge; [`fit_panels`] gives what a
    /// small window draws).
    pub left_width: f32,
    pub right_width: f32,
    /// The right sidebar as drawn this frame, after fitting the window.
    pub right_panel_rect: Option<egui::Rect>,
    /// The interaction editor beside the Prototype panel, when drawn this frame.
    pub proto_editor_rect: Option<egui::Rect>,
    /// The layers the Design panel showed, and the pass it did, while one of its fields had the
    /// keyboard (see `design_selection`).
    pub field_selection: Option<(u64, Vec<figcraft_doc::NodeId>)>,
    /// A variant just added beside another (the canvas "+" under a selected variant): the Design
    /// panel's Current variant section edits its first value in a field, and whether that field
    /// has been given the keyboard yet.
    pub variant_value_edit: Option<(figcraft_doc::NodeId, bool)>,
    pub right_tab: RightTab,
    /// The tab of the previous frame, to see the right panel change mode.
    pub last_right_tab: RightTab,
    /// The Motion timeline under the canvas: open, and its playhead and selection.
    pub motion_open: bool,
    pub motion: motion::MotionUi,
    /// The right panel's width before Motion mode widened it to the inspector.
    pub motion_right_width: Option<f32>,
    pub left_tab: LeftTab,
    pub pages_open: bool,
    /// Pages panel search: open, and the case-insensitive name filter.
    pub page_search: bool,
    pub page_filter: String,
    /// The height asked for the pages list (`None`: a share of the panel).
    pub pages_height: Option<f32>,
    /// The document and active page last drawn in the pages list.
    pub pages_seen_page: Option<(u64, NodeId)>,
    pub expanded: BTreeSet<NodeId>,
    /// The layer being renamed in the layers panel.
    pub rename: Option<layers::Rename>,
    pub rename_page: Option<(NodeId, String)>,
    /// The frame or section whose name label on the canvas is being renamed (a double-click on it).
    pub rename_label: Option<layers::Rename>,
    pub main_menu: bool,
    pub palette: Option<String>,
    /// The Actions palette's tab.
    pub palette_tab: menus::PaletteTab,
    /// The palette row Up and Down are on (Enter runs it).
    pub palette_hi: usize,
    /// The palette ignores one outside click after opening (the click that opened it).
    pub palette_armed: bool,
    /// One-shot request to focus the Assets panel search field on its next draw.
    pub assets_search_focus: bool,
    /// Shift is held on Select matching (a menu row or the palette's highlighted row): the canvas
    /// outlines the layers it would select. Set by the menus, drawn by the canvas a frame later.
    pub match_preview: bool,
    /// The variants with the property value under the pointer in a component set's properties:
    /// the canvas outlines them. Cleared before the Design panel draws, which comes before the canvas.
    pub variant_preview: Vec<NodeId>,
    /// The context menu has been drawn at least once (its opening frame's press is spared).
    pub context_menu_shown: bool,
    /// This frame's Actions toolbar button rect: presses on it toggle, never dismiss.
    pub actions_rect: Option<egui::Rect>,
    /// The Variables editor, when open.
    pub variables: Option<variables_panel::Editor>,
    pub about: bool,
    /// The tab the About window shows.
    pub about_tab: dialogs::AboutTab,
    pub preferences: bool,
    /// The AI agents window, opened from Preferences (desktop, with the suite's `AI-MCP` flag).
    pub agent_settings: bool,
    /// A menu command that needs a value before the engine can run it.
    pub menu_input: Option<dialogs::MenuInput>,
    /// The GIF being made a step a frame for a browser download (`menus::poll_gif_export`).
    pub gif_export: Option<menus::GifDownload>,
    /// File ▸ Rename: the file name in the left panel starts its inline rename on the next frame.
    pub rename_file: bool,
    /// What the interface size drew last frame and whether the window held it back. Set by
    /// [`FigApp::logic`] for the main window.
    pub ui_scale: ui_scale::Plan,
    pub shortcuts_panel: bool,
    /// The Keyboard shortcuts panel's tab and search text.
    pub shortcuts_tab: figcraft_engine::keymap::Group,
    pub shortcuts_query: String,
    /// The command whose keys the panel is changing.
    pub shortcut_rebind: Option<shortcuts_panel::Rebind>,
    /// What of this window's a menu outside the windows (the macOS menu bar) leaves the keys to,
    /// as its last frame ended. egui keeps the focus and dialogs per viewport, and outside a frame
    /// reads only the main one's.
    pub keys_held: KeysHeld,
    /// An opacity digit just typed and when (a second one soon after makes an exact percentage).
    pub opacity_digit: Option<(u32, f64)>,
    pub home: bool,
    /// The home screen's section, and the Templates search and filter.
    pub home_view: home::Home,
    /// How the window's title bar is drawn (the desktop app sets it when it opens the window).
    pub title_bar: TitleBar,
    /// The window buttons of a [`TitleBar::Custom`] bar: their look and the desktop's order of them.
    pub captions: craft_window::policy::Captions,
    /// Every icon on one screen, for reviewing the set (control channel `ui.set {iconGallery}`).
    pub icon_gallery: bool,
    /// A message at the bottom of the window and how long it has been showing.
    pub toast: Option<(String, ToastClock)>,
    /// Every message shown as a toast this session, and the bell's list.
    pub notices: notices::Notices,
    pub present: Option<present::Presenter>,
    pub presents: Vec<present::PresentTab>,
    /// The tab shown last. It is on screen while `present` has a value.
    pub present_active: Option<u64>,
    pub present_next: u64,
    /// The field that had the keyboard when a presentation tab came to the front, and the file it
    /// edits: it gets the keyboard back when that file does, so arrow steps carry on.
    pub present_return: Option<tabs::FieldReturn>,
    /// The full-window presenter's options (how it sizes the prototype), kept between
    /// presentations.
    pub present_view: present::PresentView,
    /// The prototype preview pane floating over the canvas, when open.
    pub preview: Option<present::Pane>,
    /// A presentation in an OS window of its own beside the editor, when open.
    pub present_window: Option<present::PresentWindow>,
    /// The window only presents one file, with no editor ([`view_only`]).
    pub view_only: Option<view_only::ViewOnly>,
    pub picker: Option<colorpicker::PickerTarget>,
    /// The picker target and document/page it belongs to, for safe retargeting across tabs.
    pub(crate) picker_context: Option<(colorpicker::PickerTarget, u64, NodeId, bool)>,
    /// Crop mode (`image.crop`): the layer and the index of the image fill whose crop handles
    /// show on the canvas until Enter, Escape or a click outside the image.
    pub crop: Option<(NodeId, usize)>,
    /// The aspect ratio chosen in crop mode's bar (`image.cropRatio`) and the box's width over
    /// height when it took it, which resizing the layer then keeps; `None` is Free, as it becomes
    /// once the box has another shape (an undo).
    pub crop_ratio: Option<(&'static str, f64)>,
    /// The fill picker's preview of a video fill (play, pause, scrub), drawn on the canvas only.
    pub(crate) video_preview: Option<widgets::video_fill::VideoPreview>,
    /// The colour picker's popover while it is open (its place survives a drag).
    pub picker_popover: Option<popover::Popover>,
    /// Secondary color-picker popover opened from a gradient stop swatch.
    pub stop_picker_popover: Option<popover::Popover>,
    /// Swatch button rect that opened the gradient stop color popover.
    pub stop_picker_anchor: Option<egui::Rect>,
    /// The control that opened the picker, refreshed every frame it is drawn (the panel scrolls):
    /// a press in it is held out of the popover's closing, so its own click toggles the picker.
    pub picker_button: Option<egui::Rect>,
    /// The opening widget, so only that control refreshes the held rectangle as it moves.
    pub picker_button_id: Option<egui::Id>,
    pub context_menu: Option<(egui::Pos2, Vec<NodeId>)>,
    /// The context menu was asked for from the keyboard (`view.contextMenu`): it opens at the
    /// focused layer row or the canvas selection and takes the keyboard.
    pub key_menu: bool,
    /// A selection box drawn from the keyboard (`select.area`), page `[x0, y0, x1, y1]` with the
    /// marquee's start at `x0, y0`.
    pub key_box: Option<[f64; 4]>,
    /// Deferred `Ctrl+Space` tap for `select.area` on Windows/Linux: fires on release unless a
    /// pointer press (e.g. scrubby zoom) or another key cancels it while held.
    pub pending_select_area: bool,
    /// Pick select (#1836): the layer the pink outline is on while the keys walk the layer tree
    /// (Tab or the selection-box chord again while the box shows; Space selects it), with the uid
    /// of its document: layer ids are only unique within a document, and the pick holds only on
    /// the page shown ([`FigApp::picked`]).
    pub pick: Option<(u64, NodeId)>,
    /// Layers panel search: open, the filter text, the shift-click range anchor and the selection
    /// the tree last revealed (ancestors expand and the row scrolls into view when it changes).
    pub layer_search: bool,
    pub layer_filter: String,
    pub layer_anchor: Option<NodeId>,
    /// A layer row was clicked last: Shift+F10 opens the context menu at its row (set by a click on
    /// a row, cleared by a press on the canvas). Arrow keys still nudge; they move through the rows
    /// only once F6 has put the keyboard on the layers panel.
    pub layers_focus: bool,
    /// The file (its `uid`) whose pages list has the keyboard: Delete with no layers selected deletes
    /// its current page (set by a click on a page row or the add-page button, cleared by a click on a
    /// layer row or a press on the canvas).
    pub pages_focus: Option<u64>,
    pub layers_seen_sel: Vec<NodeId>,
    pub dark: bool,
    pub follow_system: bool,
    pub tool_flyout: Option<&'static str>,
    /// On a board: the Design panel is shown (boards hide it until asked for).
    pub board_panel: bool,
    /// The selected document's Markdown field takes the keyboard when it next shows (a document
    /// just placed or double-clicked).
    pub focus_markdown: bool,
    /// The toolbar's Draw mode (the mode switcher's first): the drawing tools each get a button.
    pub draw_mode: bool,
    pub last_error: Option<String>,
    /// Files dropped on the home screen or the canvas, opened once their card has been on screen
    /// ([`pending_open::pending_opens`]), and the frames it has been drawn.
    pub pending_opens: Vec<pending_open::PendingOpen>,
    pub pending_open_frames: u8,
    pub(crate) drop_rows: pending_open::DropRows,
    /// The latest successful file import's summary and compatibility notes.
    pub import_report: Option<import_report::Report>,
    pub(crate) fig_import_retries: std::collections::VecDeque<import_report::FigRetry>,
    /// Files the user opened whose fonts are yet to be checked (by document uid).
    pub font_checks: Vec<u64>,
    pub missing_fonts: Option<missing_fonts::Shown>,
    /// The eyedropper's Cmd/Ctrl+Shift pick, to make a colour style or variable of.
    pub sampled_color: Option<sampled_color::SampledColor>,
    /// The Check designs window: hard-coded values that a variable or style holds.
    pub check_designs: Option<check_designs::Shown>,
    pub screenshot_requests: Vec<(u64, String)>,
    pub frame_ms: f64,
    pub render_ms: f64,
    pub quit: bool,
    /// This quit went without asking about unsaved changes because their recovery copies were
    /// written ([`FigApp::quit_keeps_unsaved`]): the desktop app keeps the copies for the next start.
    pub kept_unsaved: bool,
    /// The Export dialog is open.
    pub export_preview: bool,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) watchface_open: bool,
    /// The Export dialog's PDF print options (bleed, marks, CMYK).
    pub pdf_print: figcraft_doc::PrintSettings,
    /// The Color profile dialog is open, with this profile chosen.
    pub color_profile: Option<figcraft_color::ColorProfile>,
    /// The open style picker.
    pub style_picker: Option<style_picker::Picker>,
    /// The style picker's popover while it is open (its place survives a drag).
    pub style_picker_popover: Option<popover::Popover>,
    /// The Edit property window of a component set's variant property, while it is open.
    pub prop_edit: Option<component_panel::PropEdit>,
    /// The auto layout section's settings popover (strokes, stacking, baselines), the gap row's
    /// button that toggles it (its rect as drawn this frame) and the top it opened at.
    pub layout_settings: Option<layout_panel::Settings>,
    pub layout_settings_button: Option<egui::Rect>,
    pub layout_settings_anchor: Option<f32>,
    /// The Stroke section's advanced settings popover (style, width profile, join, brush), the
    /// stroke row's dots button that toggles it (its rect as drawn this frame) and the top it
    /// opened at.
    pub stroke_settings: Option<right::StrokeSettings>,
    pub stroke_settings_button: Option<egui::Rect>,
    pub stroke_settings_anchor: Option<f32>,
    /// The style picker shows colour styles as a grid of swatches.
    pub style_grid: bool,
    /// Pasted style IDs by open document, for placement at the bottom of Local styles.
    pasted_styles: std::collections::BTreeMap<u64, BTreeSet<String>>,
    /// Style folders closed in the style picker.
    pub style_folds: BTreeSet<String>,
    /// The live text preview the panels show (`text.preview`'s command and params) and the
    /// document revision it was shown at: it ends the first frame nothing asks for it.
    pub text_preview: Option<(String, Value, u64)>,
    /// A panel asked for the preview this frame.
    pub text_preview_wanted: bool,
    /// The Design panel's Export section shows its preview.
    pub export_thumb: bool,
    pub zoom_menu: bool,
    /// The Find and replace window, while open.
    pub find: Option<dialogs::FindUi>,
    /// The Rename layers dialog (several layers), while open.
    pub batch_rename: Option<dialogs::BatchRenameUi>,
    pub left_collapsed: bool,
    /// The auto-hidden navigation bar shows over the layers panel (`view.autoHideNavBar`).
    pub nav_bar_out: bool,
    /// One of the shown navigation bar's controls has the keyboard: the bar stays out.
    pub nav_bar_focus: bool,
    /// The side panel open in a narrow window (a phone), where only one shows at a time.
    pub mobile_panel: Option<MobilePanel>,
    /// The window was narrow (one side panel at a time) at the last frame.
    pub narrow: bool,
    /// The window is mirrored for a right-to-left UI language: the icon rail and the layers panel
    /// on the right, the Design panel on the left, popovers beside it on its right.
    pub mirrored: bool,
    pub comments: comments::CommentUi,
    /// The @mention picker while typing in board text.
    pub board_mention: board_mention::BoardMentionPick,
    pub versions: versions::VersionUi,
    /// The branch review dialog, while open.
    pub branch_review: Option<branch_ui::ReviewView>,
    /// The window comparing two versions of the file, while open.
    pub version_compare: Option<version_compare::CompareView>,
    /// Dev Mode: annotations on the canvas and the ready-for-dev list.
    pub dev: dev_mode::DevUi,

    /// What FigCraft last put on the system clipboard: when the clipboard still holds it, a paste
    /// uses our copied layers; anything else there (an image, SVG, text) came from another app.
    /// `None` also means a programmatic copy changed the engine clipboard without writing the OS
    /// clipboard, so the system text is no longer known to be ours.
    pub last_copy: Option<String>,
    /// The engine clipboard's layers generation when `last_copy` was mirrored. A programmatic
    /// copy changes the engine clipboard without writing the OS clipboard; the generation then
    /// no longer matches, so the stale mirror is not mistaken for the user's own copy.
    pub last_copy_generation: u64,
    /// The formatting of the characters last copied as text: a paste into a text edit of those
    /// same characters keeps it.
    pub text_copy: Option<figcraft_engine::textedit::RichText>,
    /// The fill, stroke or effect row highlighted in the Design panel: Cmd/Ctrl+C copies it.
    pub property_row: Option<property_rows::Highlight>,
    /// A paint or effect copied from its row: Cmd/Ctrl+V pastes it while it's the last copy.
    pub property_copy: Option<property_rows::Copied>,
    /// A save shortcut pressed while a panel field had the keyboard: the field lets go (which
    /// commits what was typed) and the command runs next frame for that document/window.
    pub after_field: Option<shortcuts::AfterFieldSave>,
    /// Save or Save as chosen in a menu outside the windows, for this window's next frame
    /// ([`shortcuts::save_from_outside`]).
    pub save_from_outside: Option<&'static str>,
    /// The modifiers held, as of the last modifier change in the raw events: a paste event doesn't
    /// carry them.
    pub held: egui::Modifiers,
    /// When (monotonic [`FrameClock`], seconds) open documents next get an autosave checkpoint.
    pub next_autosave: f64,
    /// With auto-save on: when (monotonic [`FrameClock`], seconds) files with unsaved changes are next saved, and
    /// the documents of those files it waits on, by identity (a change restarts the wait).
    pub auto_save_at: Option<(f64, u64)>,
    /// With auto-save on: since when (monotonic [`FrameClock`], seconds) unsaved changes wait for
    /// an edit in progress, and whether the window said so.
    pub auto_save_blocked: Option<(f64, bool)>,
    /// Files being encoded for auto-save on threads of their own (tab `uid`).
    pub auto_saving: Vec<(u64, AutoSaveEncoding)>,
    /// The Assets panel shows the libraries view (publish this file, enabled libraries).
    pub libraries: bool,
    /// The Assets panel shows the design-system map (which components use which, and those
    /// missing documentation).
    pub design_map: bool,
    /// Keyboard navigation: the region with the keyboard, keyboard mode (F6, Tab).
    pub nav: a11y::Nav,
    /// The Manage plugins window is open.
    pub plugins_window: bool,
    /// The Manage plugins window's tab, directory fields and pending install.
    pub plugins_manage: plugins_ui::PluginsWindow,
    /// A plugin command's parameters form, when open.
    pub plugin_form: Option<plugins_ui::PluginForm>,
    /// The plugins whose docked panels were open last frame: a newly docked one shows its tab.
    pub docked_plugins: Vec<String>,
    /// Live sessions: remote cursors as drawn, the Join dialog.
    pub live: live::LiveUi,
    /// Home ▸ Online.
    pub online: online::OnlineUi,
    /// The window was asked to close with unsaved changes: the question shows.
    pub confirm_close: bool,
    /// A tab was asked to close with unsaved changes: the question for it, then its save.
    pub close_tab: Option<windows::TabClose>,
    /// The file a Save as started from the unsaved-changes question is saving: the window closes
    /// once it is saved, and stays open if the dialog is cancelled or the save fails.
    pub close_after_save_as: Option<u64>,
    /// Save was answered: the files save next frame, once a panel field the click took the
    /// keyboard from has committed what was typed (as [`UiState::after_field`]).
    pub save_on_close: bool,
}

impl Default for UiState {
    /// Seed the default UI state (panel widths, tabs, pages, Home, presenters, pickers and
    /// dialogs off, and the rest of the transient UI fields); `FigApp::new` overrides panel
    /// widths and the pages height from preferences.
    fn default() -> Self {
        Self {
            left_width: PANEL_DEFAULT,
            right_width: PANEL_DEFAULT,
            right_panel_rect: None,
            proto_editor_rect: None,
            field_selection: None,
            variant_value_edit: None,
            right_tab: RightTab::Design,
            last_right_tab: RightTab::Design,
            motion_open: false,
            motion: motion::MotionUi::default(),
            motion_right_width: None,
            left_tab: LeftTab::File,
            pages_open: true,
            page_search: false,
            page_filter: String::new(),
            pages_height: None,
            pages_seen_page: None,
            expanded: BTreeSet::new(),
            rename: None,
            rename_page: None,
            rename_label: None,
            main_menu: false,
            palette: None,
            palette_tab: menus::PaletteTab::All,
            palette_hi: 0,
            palette_armed: false,
            assets_search_focus: false,
            match_preview: false,
            variant_preview: Vec::new(),
            context_menu_shown: false,
            actions_rect: None,
            variables: None,
            about: false,
            about_tab: dialogs::AboutTab::About,
            preferences: false,
            agent_settings: false,
            menu_input: None,
            gif_export: None,
            rename_file: false,
            ui_scale: ui_scale::plan(1.0, None, None),
            shortcuts_panel: false,
            shortcuts_tab: figcraft_engine::keymap::Group::Essential,
            shortcuts_query: String::new(),
            shortcut_rebind: None,
            keys_held: KeysHeld::default(),
            opacity_digit: None,
            home: false,
            home_view: home::Home::default(),
            title_bar: TitleBar::Native,
            captions: craft_window::policy::Captions {
                family: craft_window::policy::CaptionFamily::Windows,
                layout: craft_window::Layout::default(),
            },
            icon_gallery: false,
            toast: None,
            notices: notices::Notices::default(),
            present: None,
            presents: Vec::new(),
            present_active: None,
            present_next: 1,
            present_return: None,
            present_view: present::PresentView::default(),
            preview: None,
            present_window: None,
            view_only: None,
            picker: None,
            picker_context: None,
            crop: None,
            crop_ratio: None,
            video_preview: None,
            picker_popover: None,
            stop_picker_popover: None,
            stop_picker_anchor: None,
            picker_button: None,
            picker_button_id: None,
            context_menu: None,
            key_menu: false,
            key_box: None,
            pending_select_area: false,
            pick: None,
            layer_search: false,
            layer_filter: String::new(),
            layer_anchor: None,
            layers_focus: false,
            pages_focus: None,
            layers_seen_sel: Vec::new(),
            dark: false,
            follow_system: false,
            tool_flyout: None,
            board_panel: false,
            focus_markdown: false,
            draw_mode: false,
            last_error: None,
            pending_opens: Vec::new(),
            pending_open_frames: 0,
            drop_rows: Default::default(),
            import_report: None,
            fig_import_retries: Default::default(),
            font_checks: Vec::new(),
            missing_fonts: None,
            sampled_color: None,
            check_designs: None,
            screenshot_requests: Vec::new(),
            frame_ms: 0.0,
            render_ms: 0.0,
            quit: false,
            kept_unsaved: false,
            export_preview: false,
            #[cfg(not(target_arch = "wasm32"))]
            watchface_open: false,
            pdf_print: figcraft_doc::PrintSettings::default(),
            color_profile: None,
            style_picker: None,
            style_picker_popover: None,
            prop_edit: None,
            layout_settings: None,
            layout_settings_button: None,
            layout_settings_anchor: None,
            stroke_settings: None,
            stroke_settings_button: None,
            stroke_settings_anchor: None,
            style_grid: false,
            pasted_styles: Default::default(),
            style_folds: BTreeSet::new(),
            text_preview: None,
            text_preview_wanted: false,
            export_thumb: false,
            zoom_menu: false,
            find: None,
            batch_rename: None,
            left_collapsed: false,
            nav_bar_out: false,
            nav_bar_focus: false,
            mobile_panel: None,
            narrow: false,
            mirrored: false,
            comments: comments::CommentUi::default(),
            board_mention: board_mention::BoardMentionPick::default(),
            versions: versions::VersionUi::default(),
            branch_review: None,
            version_compare: None,
            dev: dev_mode::DevUi::default(),

            last_copy: None,
            last_copy_generation: 0,
            text_copy: None,
            property_row: None,
            property_copy: None,
            after_field: None,
            save_from_outside: None,
            held: egui::Modifiers::NONE,
            next_autosave: 0.0,
            auto_save_at: None,
            auto_save_blocked: None,
            auto_saving: Vec::new(),
            libraries: false,
            design_map: false,
            nav: a11y::Nav::default(),
            plugins_window: false,
            plugins_manage: plugins_ui::PluginsWindow::default(),
            plugin_form: None,
            docked_plugins: Vec::new(),
            live: live::LiveUi::default(),
            online: online::OnlineUi::default(),
            confirm_close: false,
            close_tab: None,
            close_after_save_as: None,
            save_on_close: false,
        }
    }
}

/// A control reply waiting for the pass that presents an injected input batch. The viewport keeps
/// one window's batch from acknowledging (or erroring) another window's request.
pub(crate) struct PendingAck {
    pub(crate) viewport: egui::ViewportId,
    pub(crate) tx: std::sync::mpsc::Sender<ControlReply>,
    pub(crate) reply: ControlReply,
}

/// The whole FigCraft UI.
pub struct FigApp {
    pub session: Session,
    pub ui: UiState,
    pub canvas: canvas::CanvasState,
    pub services: Box<dyn Services>,
    #[cfg(not(target_arch = "wasm32"))]
    design_paste: design_paste::State,
    worker: Option<render_worker::Worker>,
    fonts_installed: bool,
    /// System faces for scripts the built-in fonts lack were added (after the font scan), with
    /// faces for these CJK scripts ([`cjk`]) in this UI language's order.
    script_fonts: Option<(u8, &'static str)>,
    /// The tab (uid) and document version whose names were last checked for CJK scripts.
    cjk_checked: Option<(u64, Arc<figcraft_doc::Document>)>,
    /// The language preference the UI strings follow (applied when it changes).
    language: Option<String>,
    /// A field had the keyboard when the last frame ended.
    field_focus: bool,
    /// A panel's width changed and isn't kept in the preferences yet (its edge is being dragged).
    panels_unsaved: bool,
    /// Control-channel requests waiting for the next frame.
    pub control_queue: Vec<ControlRequest>,
    /// Off-UI-thread workers for slow control requests (`file.save` and `ui.render`).
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) async_control: control_async::AsyncControl,
    /// The in-app agent's panel: its conversation, the provider settings and the worker thread.
    #[cfg(not(target_arch = "wasm32"))]
    pub chat: chat::Chat,
    /// Windows a control request waits for: the window's pass count when the wait began and the
    /// app-clock time it began, to tell a window that stopped drawing ([`control::background`]).
    control_waits: std::collections::BTreeMap<u64, (u64, f64)>,
    /// The music that plays while a board's timer runs (one loop for the whole app).
    pub(crate) timer_music: timer_music::TimerMusicUi,
    /// Input events from the control channel (`ui.input`) for the next frame's raw input.
    pub control_input: Vec<egui::Event>,
    /// Frames drawn and what asked for them (`ui.inspect`).
    pub frame_stats: frame_stats::FrameStats,
    /// The other windows (desktop app).
    pub windows: windows::Windows,
    /// `window.new` / `window.focus` asked for by commands, for the end of the frame.
    window_requests: Vec<figcraft_engine::UiRequest>,
    /// Commands waiting for a server ([`FigApp::run_background`]) and what to do with their results.
    waiting: Vec<(String, Done)>,
    /// The screens there are, `[x, y, width, height]` in screen points (the app says; none known
    /// in the browser and in tests): restored windows open on them.
    pub monitors: Vec<[f32; 4]>,
    /// Each of `monitors`' own scale (the system's pixels a point there), in the same order; empty
    /// when not known (each is then taken at the main window's): restored windows open at their
    /// screen's scale.
    pub monitor_scales: Vec<f32>,
    /// The main window's pixels a point when the app looked `monitors` up (the points they are
    /// in); `None`: not known, taken as its scale now.
    pub monitors_ppp: Option<f32>,
    /// Keeping and restoring the session.
    restore: restore::Restore,
    /// Native dialogs complete asynchronously so their modal event loop never re-enters winit.
    pending_dialog: Option<PendingDialog>,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) watchface_export: Option<dialogs::WatchfaceExportState>,
    /// While a dialog's continuation runs with its pinned file put in front: the file the person
    /// had in front ([`FigApp::poll_dialog`]).
    pub(crate) dialog_front: Option<u64>,
    /// The latest UI context schedules the first poll and wakes the app when a dialog completes.
    ui_context: Option<egui::Context>,
    /// The automation roots the app was started with: every frame and control request runs
    /// confined to them ([`windows::guard`]).
    pub automation_roots: Option<Arc<figcraft_engine::file_access::Roots>>,
    /// Agents in the open window through the ArtCraft Launcher's switch (#2963); `None` in a
    /// Nightly, which never opens the control channel, and in tests.
    #[cfg(not(target_arch = "wasm32"))]
    pub agents: Option<agents::Agents>,
    /// The agent folders the Agent tab's own agent is confined to when the app has no automation
    /// roots (#3866).
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) in_app_folders: agents::InAppFolders,
    /// The active-document id when synthetic input was queued: a batch is dropped when the file
    /// changed before a UI pass applied it.
    pub(crate) control_input_doc: Option<u64>,
    /// This frame applies events injected through the control channel: no system clipboard
    /// read or write may happen for them.
    pub(crate) control_synthetic: bool,
    /// `ui.input` replies waiting for the pass that actually presents the injected batch (a
    /// discarded sizing pass must not acknowledge it).
    pub(crate) input_acks: Vec<PendingAck>,
    /// Replies whose batch this frame took into its raw input: sent only if the pass is presented.
    pub(crate) applied_acks: Vec<PendingAck>,
    /// The batch taken into this frame's raw input, kept so a discarded pass gives it back.
    pub(crate) applied_input: Option<Vec<egui::Event>>,
    /// `handle("ui.input")` queued raw events whose acknowledgement waits for the applied pass
    /// (controller-only input is applied at once and needs no fence).
    pub(crate) control_input_queued: bool,
    /// The roots of the agent request whose `ui.input` batch is queued (#2740), for the window
    /// drawing now (each window's pane keeps its own, as with `control_input_doc`).
    pub(crate) control_input_roots: Option<Arc<figcraft_engine::file_access::Roots>>,
    /// Those roots while a frame applies the batch ([`windows::guard`] confines it to them).
    pub(crate) applied_roots: Option<Arc<figcraft_engine::file_access::Roots>>,
    /// For each viewport, the number of its frames after one that applied a control-channel pointer
    /// press or release: egui may finish that click a frame later (a press and release in one
    /// batch), so these frames of that viewport still count as automation ([`windows::guard`]) and
    /// nothing only the person may choose can be ticked by it. One entry per viewport, so a
    /// simulated click in another window neither replaces nor ends this one's.
    pub(crate) synthetic_tails: Vec<(egui::ViewportId, u8)>,
    /// The viewport whose batch this frame took into its raw input (`applied_input`/`applied_acks`).
    pub(crate) applied_frame: Option<egui::ViewportId>,
    /// Monotonic time for background work and capture deadlines.
    pub(crate) clock: FrameClock,
    /// Screenshot requests admitted, settling and awaiting readback.
    pub(crate) capture: control::CaptureState,
    /// [`Self::background_tick`] ran for this pass (so [`Self::ui`] does not repeat it).
    logic_ticked: bool,
    /// The last frame whose UI setup ran (multi-pass frames set up once).
    ui_frame_stamp: Option<(egui::ViewportId, u64)>,
    /// IME owner/generation/change-cause state for the on-canvas text editor, per viewport.
    pub(crate) ime: egui::ime_context::ImeContextTracker,
    /// The check for a newer release and its prompt (desktop; [`updates_ui`]).
    pub(crate) updates_rt: updates_ui::Runtime,
    /// The framework dialogs (the update dialogs), run once per frame after the main window's UI.
    pub framework_dialogs: craft_ui::dialog::DialogHost,
    /// Who FigCraft is to the framework's dialogs ([`framework::host`]).
    pub(crate) framework_host: std::sync::Arc<craft_host::Host>,
    /// The file service of [`Self::framework_host`]: its folder picks wait here to be opened.
    pub(crate) host_files: std::sync::Arc<framework::HostFiles>,
    /// Test-only count of the one IME observation each viewport pass makes.
    #[cfg(test)]
    pub(crate) ime_observations: u32,
}

/// What to do with the result of a command run in the background.
pub type Done = Box<dyn FnOnce(&mut FigApp, &egui::Context, Value)>;

#[cfg(test)]
mod selection_spacing_tests;

#[cfg(test)]
mod type_settings_tests;

#[cfg(test)]
mod typography_scrub_tests;
