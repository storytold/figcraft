use super::{Arc, BTreeMap, Deserialize, Document, NodeId, Serialize, Value, cmd, live, online, plugins};

/// The smallest and largest interface size, relative to the system's display scale (1.0 is the
/// system's own size).
pub const UI_SCALE_MIN: f64 = 0.75;

pub const UI_SCALE_MAX: f64 = 3.0;

/// `scale` kept between [`UI_SCALE_MIN`] and [`UI_SCALE_MAX`]; not a finite number: `None`.
/// The interface sizes Preferences offers, relative to the system's scale (the keys step through
/// them; `pref.uiScale` takes any size up to [`UI_SCALE_MAX`]).
pub const UI_SCALE_SIZES: [f64; 8] = [0.75, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0];

pub fn clamp_ui_scale(scale: f64) -> Option<f64> {
    scale.is_finite().then(|| scale.clamp(UI_SCALE_MIN, UI_SCALE_MAX))
}

/// Reads the saved interface size. Anything but a number reads as 1 (the system's size) and a
/// number out of range is clamped, so a settings file edited by hand never costs the other
/// preferences.
fn read_ui_scale<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<f64, D::Error> {
    Ok(Value::deserialize(d)?.as_f64().and_then(clamp_ui_scale).unwrap_or(1.0))
}

/// The interface's built-in accent: FigCraft's green.
pub const DEFAULT_ACCENT: &str = "#02DA96";

/// The accent colours Preferences offers, by name (`pref.accentColor` takes the names too). Green
/// is the built-in one.
pub const ACCENT_PRESETS: [(&str, &str); 4] = [("green", DEFAULT_ACCENT), ("blue", "#0D99FF"), ("purple", "#9747FF"), ("orange", "#FF7A00")];

/// `color` as the accent the preferences keep: a preset's name (any case), or a hex colour as
/// `#RGB` or `#RRGGBB` (the `#` optional), written `#RRGGBB` in capitals. The built-in green (by
/// name or value) and "default" are `""`. Anything else: `None`.
pub fn parse_accent(color: &str) -> Option<String> {
    let color = color.trim();
    if color.eq_ignore_ascii_case("default") {
        return Some(String::new());
    }
    let color = match ACCENT_PRESETS.iter().find(|(name, _)| name.eq_ignore_ascii_case(color)) {
        Some((_, hex)) => *hex,
        None => color,
    };
    let hex = parse_rgb(color)?;
    Some(if hex == DEFAULT_ACCENT { String::new() } else { hex })
}

fn parse_rgb(color: &str) -> Option<String> {
    if !matches!(color.strip_prefix('#').unwrap_or(color).len(), 3 | 6) {
        return None;
    }
    figcraft_color::Color::from_hex(color).map(|c| c.to_css_hex())
}

pub(crate) fn parse_tool_foreground(color: &str) -> Option<String> {
    let color = color.trim();
    if color.eq_ignore_ascii_case("auto") { Some(String::new()) } else { parse_rgb(color) }
}

fn read_tool_foreground<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<String, D::Error> {
    Ok(Value::deserialize(d)?.as_str().and_then(parse_tool_foreground).unwrap_or_default())
}

/// Reads the saved accent; anything that isn't a colour reads as the built-in green, so a settings
/// file edited by hand never costs the other preferences.
fn read_accent<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<String, D::Error> {
    Ok(Value::deserialize(d)?.as_str().and_then(parse_accent).unwrap_or_default())
}

/// App-wide preferences that commands read (nudge amounts, behaviours).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub nudge_small: f64,
    pub nudge_big: f64,
    pub keep_tool: bool,
    /// Rectangles, ellipses, polygons and stars drawn with their tools take the top solid fill of
    /// the selected layer instead of the default grey (`pref.shapeColorFromSelection`, off by
    /// default).
    pub shape_color_from_selection: bool,
    /// Placed and pasted SVG artwork comes in as a group fitted to its layers instead of a frame
    /// (`pref.importAssetsAsGroups`, off by default).
    pub import_assets_as_groups: bool,
    /// Imported images and SVGs come in at their own size on the screen, whatever the zoom, instead
    /// of on the canvas (`pref.importAssetsAtZoom`, off by default).
    pub import_assets_at_zoom: bool,
    pub show_new_masks: bool,
    pub rename_duplicates: bool,
    pub highlight_on_hover: bool,
    pub number_keys_opacity: bool,
    pub show_dimensions: bool,
    /// Layers being moved are drawn where the pointer takes them on every frame. Off: only their
    /// selection outline follows the pointer, and the canvas shows them where they were until the
    /// drag ends, so a move in a heavy file asks for no render while it lasts (`pref.liveDrag`).
    pub live_drag: bool,
    /// A mouse wheel zooms the canvas about the pointer, and Cmd/Ctrl+wheel scrolls it (off: the
    /// other way round). Trackpads are unchanged.
    pub scroll_wheel_zoom: bool,
    /// Wheel zoom goes the other way: Cmd/Ctrl+wheel (and a plain mouse wheel with Scroll wheel
    /// zoom on) zooms out where it would zoom in. A trackpad pinch is unchanged.
    pub invert_zoom: bool,
    /// The scroll wheel over the number field that has the keyboard steps it as the arrow keys do
    /// (Shift: the big step). Off: the wheel only scrolls the panels.
    pub wheel_steps_fields: bool,
    /// "system" by default; an explicit "light" or "dark" choice stays saved.
    pub theme: String,
    /// The interface's accent colour (selection, focus, active tools, primary buttons) as
    /// `#RRGGBB` (`pref.accentColor`); empty: the built-in green ([`DEFAULT_ACCENT`]). Anything
    /// else in a settings file edited by hand reads as empty.
    #[serde(skip_serializing_if = "String::is_empty", deserialize_with = "read_accent")]
    pub accent: String,
    /// Share label and active tool glyphs, or empty for automatic contrast.
    #[serde(skip_serializing_if = "String::is_empty", deserialize_with = "read_tool_foreground")]
    pub tool_foreground: String,
    /// The widths of the main window's left and right panels (the interface keeps them within its
    /// limits; other windows have their own while they are open).
    pub panel_widths: (f32, f32),
    /// The height asked for the main window's pages list, dragged at its lower edge (`None`: a
    /// share of the panel; the interface keeps it within its limits).
    pub pages_height: Option<f32>,
    /// The interface language: a language code ("en", "es", "pt-BR") or "system" (the OS or browser
    /// language). Languages without a catalog show English.
    pub language: String,
    /// The name comments are signed with (and whose comments count as yours).
    pub user_name: String,
    /// This profile signed as the default name ("You") before a real name replaced it, so messages,
    /// reads and reactions under the default are its own (`cmd::comment::legacy_default`). Off for a
    /// profile that never was the default, so a shared file's "You" messages aren't someone else's to
    /// edit.
    pub was_default_name: bool,
    /// Reduce motion: the interface's own animations are off (the system's setting turns them off
    /// too). Prototype transitions still play.
    pub reduce_motion: bool,
    /// The navigation bar at the window's edge (Main menu, File, Assets, Variables) hides: the
    /// canvas takes its width, and it shows over the layers panel while the pointer is at that edge.
    pub nav_bar_auto_hide: bool,
    /// How large the whole interface is drawn, relative to the system's display scale: 1.0 is the
    /// system's own size, 1.25 a quarter larger (kept between [`UI_SCALE_MIN`] and
    /// [`UI_SCALE_MAX`]). The canvas zoom is separate.
    #[serde(deserialize_with = "read_ui_scale")]
    pub ui_scale: f64,
    /// Files that have a path are saved by themselves a few seconds after they change (the app's
    /// timer; off: only File ▸ Save writes them).
    pub auto_save: bool,
    /// The desktop app starts on the Home screen instead of reopening the files open when it last
    /// quit.
    pub start_on_home: bool,
    /// Quitting the desktop app doesn't ask about unsaved changes: the files that have them are
    /// kept as recovery copies and open again, still unsaved, at the next start (off: quitting
    /// asks to save them).
    pub keep_unsaved: bool,
    /// Someone starting a spotlight in a live session takes your view and page along
    /// (`pref.followSpotlight`, on by default). Off: your view stays and the spotlight's banner
    /// offers to follow.
    pub follow_spotlight: bool,
    /// `figcraft://` invite links open this app (`collab.registerLinks`); `None`: on for installed
    /// builds, off for development builds.
    pub invite_links: Option<bool>,
    /// Installed plugins (Plugins menu), in menu order.
    #[serde(serialize_with = "plugins::persisted")]
    pub plugins: Vec<plugins::InstalledPlugin>,
    /// Plugins' own settings (`setting_set`), by plugin id, then key: JSON values, capped per
    /// plugin.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub plugin_settings: BTreeMap<String, BTreeMap<String, Value>>,
    /// The plugin directory browsed last (`ws://host:port/`, never with a key).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plugin_directory: Option<String>,
    /// The random id this app rates plugins in directories as (`plugin.directory.rate`): one
    /// rating per plugin from it, a later one replacing the earlier. Made at the first rating.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plugin_rater: Option<String>,
    /// The server files are shared through online (Share ▸ Online, join codes; Publish to server
    /// suggests it too): `wss://host/`, never with a key. [`live::DEFAULT_SERVER`] unless the user
    /// chose another; empty: online sharing is off (saved as empty, so it stays off).
    pub publish_server: String,
    /// Recently opened or saved files, newest first (File ▸ Open recent; at most
    /// [`cmd::file::MAX_RECENT`]).
    pub recent_files: Vec<String>,
    /// The recent files this run removed (Remove from recents, Clear, or gone from disk), not kept:
    /// another app window's copy of the list doesn't bring them back when the desktop app saves.
    #[serde(skip)]
    pub forgotten_recents: Vec<String>,
    /// The files open when the desktop app last quit, in tab order: the next start opens them again
    /// ([`Session::reopen_files`](crate::Session::reopen_files)).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub open_files: Vec<String>,
    /// Which of [`open_files`](Self::open_files) was in front.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub front_file: Option<String>,
    /// The windows and tabs open now, kept as they change: the next start opens them again
    /// ([`restore`](crate::restore)), unless [`start_on_home`](Self::start_on_home).
    pub session: crate::restore::SavedSession,
    /// Where each file was left when its tab closed or the app quit, the most recently left first,
    /// at most [`MAX_FILE_VIEWS`](crate::MAX_FILE_VIEWS): opening it again shows that page at that
    /// view ([`Session::remember_views`](crate::Session::remember_views)).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub file_views: Vec<crate::FileView>,
    /// The files you put on a server without its key, with their owner tokens (passwords: see
    /// [`online`]), most recently opened first, at most [`online::MAX_ONLINE_FILES`].
    #[serde(skip_serializing_if = "Vec::is_empty", deserialize_with = "online::read")]
    pub online_files: Vec<online::OnlineFile>,
    /// Ports a router kept open when the app last quit, with nobody left to tell: the next start
    /// says so and forgets them ([`Session::live_kept_ports`](crate::Session::live_kept_ports)).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub kept_ports: Vec<crate::live::Kept>,
    /// The Getting started tips on the home screen were closed (Help ▸ Getting started shows them
    /// again).
    pub getting_started_dismissed: bool,
    /// A prototype's Open link — to a website or to the mail app — that the viewer's own click,
    /// press, drag or key fired opens without first telling them that it leaves the prototype
    /// (the notice's "Don't show this again"; `proto.linkNotice` shows it again). A link a delay
    /// or the pointer passing over a layer fired still shows the notice (#1096).
    pub link_notice_skipped: bool,
    /// How each home screen section shows its files, by section id (`"recents"`): `"grid"` (cards
    /// with the picture each file carries) or `"list"` (a table). Missing: the grid.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub home_views: BTreeMap<String, String>,
    /// What the home screen's recent files are ordered by: `"modified"`, `"name"` or `"created"`.
    pub home_sort: String,
    /// Which way: `"desc"` (newest first, Z to A) or `"asc"`.
    pub home_order: String,
    /// The colour picker's contrast row judges at AAA instead of AA.
    pub contrast_aaa: bool,
    /// The colour picker's contrast section is open: its level choice shows, and lines on the
    /// colour area part the colours that pass from those that fail.
    pub contrast_open: bool,
    /// What the colour picker's contrast row judges every layer as, picked by hand. Missing:
    /// each layer's own (its text by size, else graphics).
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "read_contrast_category")]
    pub contrast_category: Option<crate::contrast::Category>,
    /// The View menu's toggles turned on or off (rulers, pixel grid, snapping…), by command id:
    /// files opened or made later start with them. Missing: the toggle's default.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub view: BTreeMap<String, bool>,
    /// Design review ignores, by document path: whole rule ids and `rule@layer` entries.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub design_review_ignored: BTreeMap<String, Vec<String>>,
    /// The board canvas's background grid (`board.grid`).
    #[serde(deserialize_with = "crate::board_grid::read")]
    pub board_grid: crate::board_grid::BoardGrid,
    /// The saved pens for board ink (`tool.pens`), at most [`crate::board::MAX_PENS`].
    #[serde(skip_serializing_if = "Vec::is_empty", deserialize_with = "crate::board::read_pens")]
    pub ink_pens: Vec<crate::board::InkPen>,
    /// The stickers placed last (the Stamp flyout's Recents), newest first, at most
    /// [`crate::board::MAX_RECENT_STICKERS`].
    #[serde(skip_serializing_if = "Vec::is_empty", deserialize_with = "crate::board::read_sticker_recents")]
    pub sticker_recents: Vec<crate::board::StickerRef>,
    /// The music this computer plays while a board's timer runs (`board.timerMusic`).
    #[serde(deserialize_with = "crate::timer_music::read")]
    pub timer_music: crate::timer_music::TimerMusic,
    /// Your own board templates (`board.saveTemplate`), as saved: each is read when it is used, so
    /// one that no longer reads is skipped with a warning and the others still work.
    #[serde(skip_serializing_if = "Vec::is_empty", deserialize_with = "crate::board_own_templates::read")]
    pub board_templates: Vec<Value>,
    /// Recently run actions (the Actions palette's Recents), newest first, at most
    /// [`MAX_RECENT_ACTIONS`]. Entries are `command:<id>`, `plugin:<plugin>/<command>` or
    /// `widget:<plugin>`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub recent_actions: Vec<String>,
    /// The team libraries you added (`library.add`) or checked (`library.check`), as hashes of
    /// their links (which carry tokens), newest first, at most
    /// [`MAX_TEAM_LIBRARIES`](crate::library_server::MAX_TEAM_LIBRARIES): only these are checked
    /// for updates by themselves. A file naming another one doesn't contact its server (#1097).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub team_libraries: Vec<String>,
    /// The user's own keys, by command id (`pref.shortcut`): each list replaces the command's
    /// default keys on every platform (`[]`: no shortcut). [`crate::keymap::set_custom`] puts them
    /// in force.
    #[serde(skip_serializing_if = "BTreeMap::is_empty", deserialize_with = "crate::keymap::read_custom")]
    pub shortcuts: BTreeMap<String, Vec<String>>,
    /// What agents in the open window may do (`pref.agents`, the Agents page of Preferences): Allow
    /// Agent Control, the port they connect on, the folders they open from and save to, and what
    /// `figcraft-cli mcp` does while FigCraft is closed. `figcraft-cli` reads the same key from the
    /// saved preferences.
    #[serde(skip_serializing_if = "is_default_agents", deserialize_with = "read_agents")]
    pub agents: AgentSettings,
    /// The collaboration servers agents in the open window may reach (`pref.agents`
    /// `allowedServers`, the AI agents page of Preferences), as `--automation-allow-server` gives
    /// them to `figcraft-cli mcp`: `ws://` or `wss://` addresses, never with a key. Empty: agents
    /// reach no server.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub agent_servers: Vec<String>,
    /// Without the suite's `AI-MCP` flag, the person lets agents into the open window (`pref.agents`
    /// `connectAgents`, the Agents page of Preferences; saved as `connectAgents`, the key PhotoCraft
    /// saves it under). `None` when never set, which is off ([`agents_consent`]): a saved Control
    /// Port is never consent. With the flag the ArtCraft Launcher's switch decides instead.
    #[serde(rename = "connectAgents", skip_serializing_if = "Option::is_none", deserialize_with = "read_connect_agents")]
    pub connect_agents: Option<bool>,
    /// When the person last changed `connect_agents` (`pref.agents`), in milliseconds since the
    /// Unix epoch; `None` when never. The desktop app's save keeps the choice already saved unless
    /// this one is newer, so another app window's older copy never brings back consent the person
    /// took back elsewhere, however often that window saves.
    #[serde(rename = "connectAgentsAt", skip_serializing_if = "Option::is_none", deserialize_with = "read_connect_agents_at")]
    pub connect_agents_at: Option<u64>,
}

/// Reads `connectAgentsAt`; anything but a whole number of milliseconds reads as never changed.
fn read_connect_agents_at<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Option<u64>, D::Error> {
    Ok(Value::deserialize(d)?.as_u64())
}

/// Reads `connectAgents`; anything but true or false reads as never set.
fn read_connect_agents<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Option<bool>, D::Error> {
    Ok(Value::deserialize(d)?.as_bool())
}

/// Reads `contrast_category`; anything but a known category reads as each layer's own.
fn read_contrast_category<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Option<crate::contrast::Category>, D::Error> {
    Ok(serde_json::from_value(Value::deserialize(d)?).ok())
}

/// The agent settings every Craft app saves (camelCase: `allowAgentControl`, `controlPort`,
/// `readRoot`, `writeRoot`, `whenAppClosed`).
pub use craft_control::agents::{AgentSettings, WhenAppClosed};

/// The person's own consent to agents in the open window, which counts only without the suite's
/// `AI-MCP` flag (`craft_control::agents::agents_allowed`'s `legacy`): on only when the person
/// saved `connectAgents` as true; never set is off, whatever Control Port is saved. Allow Agent
/// Control off still refuses agents, in the shared link.
pub fn agents_consent(connect: Option<bool>) -> bool {
    connect == Some(true)
}

fn is_default_agents(a: &AgentSettings) -> bool {
    *a == AgentSettings::default()
}

/// Reads the saved agent settings; anything that doesn't read as them reads as the defaults, so a
/// settings file edited by hand never costs the other preferences.
fn read_agents<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<AgentSettings, D::Error> {
    Ok(serde_json::from_value(Value::deserialize(d)?).unwrap_or_default())
}

/// Recently run actions kept for the Actions palette (newest first).
pub const MAX_RECENT_ACTIONS: usize = 5;

impl Default for Prefs {
    fn default() -> Self {
        Self {
            nudge_small: 1.0,
            nudge_big: 10.0,
            keep_tool: false,
            shape_color_from_selection: false,
            import_assets_as_groups: false,
            import_assets_at_zoom: false,
            show_new_masks: false,
            rename_duplicates: false,
            highlight_on_hover: true,
            number_keys_opacity: true,
            show_dimensions: true,
            live_drag: true,
            scroll_wheel_zoom: false,
            invert_zoom: false,
            wheel_steps_fields: false,
            theme: "system".into(),
            accent: String::new(),
            tool_foreground: String::new(),
            panel_widths: (240.0, 240.0),
            pages_height: None,
            language: "system".into(),
            user_name: cmd::comment::DEFAULT_AUTHOR.into(),
            was_default_name: false,
            reduce_motion: false,
            nav_bar_auto_hide: false,
            ui_scale: 1.0,
            auto_save: false,
            start_on_home: false,
            keep_unsaved: false,
            follow_spotlight: true,
            invite_links: None,
            plugins: Vec::new(),
            plugin_settings: BTreeMap::new(),
            plugin_directory: None,
            plugin_rater: None,
            publish_server: live::DEFAULT_SERVER.into(),
            recent_files: Vec::new(),
            forgotten_recents: Vec::new(),
            open_files: Vec::new(),
            front_file: None,
            session: Default::default(),
            file_views: Vec::new(),
            online_files: Vec::new(),
            kept_ports: Vec::new(),
            getting_started_dismissed: false,
            link_notice_skipped: false,
            home_views: BTreeMap::new(),
            home_sort: "modified".into(),
            home_order: "desc".into(),
            contrast_aaa: false,
            contrast_open: false,
            contrast_category: None,
            view: BTreeMap::new(),
            design_review_ignored: BTreeMap::new(),
            board_grid: Default::default(),
            ink_pens: Vec::new(),
            sticker_recents: Vec::new(),
            timer_music: Default::default(),
            board_templates: Vec::new(),
            recent_actions: Vec::new(),
            team_libraries: Vec::new(),
            shortcuts: BTreeMap::new(),
            agents: AgentSettings::default(),
            agent_servers: Vec::new(),
            connect_agents: None,
            connect_agents_at: None,
        }
    }
}

/// A request from a command to the UI (open a dialog or panel, show a message). Programmatic
/// callers ignore them.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct UiRequest {
    pub kind: String,
    pub data: Value,
}

/// What Edit ▸ Set default properties keeps: the properties new layers drawn with the tools take,
/// as Copy properties copies them (fills, strokes and their settings, effects, opacity, blend,
/// corners; for text also the font, size, line height and letter spacing). One set for shapes
/// (rectangles, ellipses, polygons and stars), set from any layer but text, and one for text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DefaultProps {
    /// For new rectangles, ellipses, polygons and stars.
    pub shape: Option<Value>,
    /// For new text.
    pub text: Option<Value>,
}

impl DefaultProps {
    /// Keep the rest of Set default properties, without a style or variable resetting the size.
    pub(crate) fn set_text_size(&mut self, size: f64) {
        let props = self.text.get_or_insert_with(|| serde_json::json!({}));
        if let Some(m) = props.as_object_mut()
            && m.get("fontSize").and_then(Value::as_f64) != Some(size)
        {
            m.insert("fontSize".into(), Value::from(size));
            m.remove("textStyle");
            if let Some(bound) = m.get_mut("boundVariables").and_then(Value::as_object_mut) {
                bound.remove("fontSize");
            }
        }
    }
}

/// Clipboard contents (internal; the UI mirrors to the system clipboard).
#[derive(Clone, Debug, Default)]
pub struct Clipboard {
    /// Copied subtrees: (root, nodes) in z-order.
    pub nodes: Vec<(NodeId, Vec<figcraft_doc::Node>)>,
    pub images: std::collections::BTreeMap<String, figcraft_doc::ImageData>,
    /// Copied properties (Copy properties / Paste properties).
    pub props: Option<Value>,
    /// The file the copied properties came from: their style and variable ids name its styles and
    /// variables, and in another file the same ids can name unrelated ones.
    pub props_source_doc: u64,
    /// A copied fill or stroke row (`fill.copy`, `stroke.copy`): whether it's a fill, and the paint.
    pub paint: Option<(bool, figcraft_color::Paint)>,
    /// The stroke settings (`weight`, alignment, sides…) copied with a stroke's paint.
    pub stroke: Option<figcraft_doc::StrokeProps>,
    /// The image data the copied paint names, carried so a paste into another file has it.
    pub paint_images: std::collections::BTreeMap<String, figcraft_doc::ImageData>,
    /// The file the copied paint came from: a pattern's node id only means anything there.
    pub paint_source_doc: u64,
    /// A copied effect row (`effect.copy`).
    pub effect: Option<figcraft_doc::Effect>,
    /// The page-space bounds of the copied selection.
    pub bounds: Option<figcraft_geom::Rect>,
    pub source_doc: u64,
    /// Copied component/set roots, excluding cuts and originals discarded by undo (ids are reused).
    pub copied_components: std::collections::BTreeSet<NodeId>,
    /// Published identities of mains on the clipboard from the current cut.
    pub moved_components: Vec<figcraft_doc::MovedComponent>,
    /// While the cut is undone, only redoing that history step can reactivate its origins.
    pub(crate) undone_cut: Option<Arc<crate::Footprint>>,
    /// Monotonic generation of the copied layers (contents, images, bounds and source). A UI
    /// clipboard mirror records it, so a later programmatic copy that never touched the system
    /// clipboard is not mistaken for the user's own copy just because the text still matches.
    pub layers_generation: u64,
    /// The document copied from (pastes into other files follow its mains) and its file path.
    pub source: Option<Arc<Document>>,
    pub source_path: Option<String>,
}
