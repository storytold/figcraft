//! The plugin manifest, `figcraft-plugin.json`: who the plugin is, which module to run, the menu
//! commands it adds (with their parameters) and the permissions it asks for. Also the panel a
//! plugin shows while it runs (ABI v2), whose controls are parameters too.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// The manifest's file name.
pub const MANIFEST_FILE: &str = "figcraft-plugin.json";
/// The plugin API version this build implements (`api` in the manifest).
pub const API_VERSION: u32 = 16;
/// Largest manifest read.
pub const MAX_MANIFEST_BYTES: usize = 256 * 1024;

const MAX_ID: usize = 128;
const MAX_NAME: usize = 64;
const MAX_LABEL: usize = 80;
const MAX_TEXT: usize = 1000;
const MAX_COMMANDS: usize = 64;
const MAX_PARAMS: usize = 32;
const MAX_OPTIONS: usize = 64;
const MAX_ALLOW: usize = 256;
/// Most hosts a plugin may ask to reach.
const MAX_HOSTS: usize = 16;
/// Largest body a plugin's web request carries.
pub const MAX_REQUEST_BODY: usize = 1 << 20;
/// Most headers of its own a plugin's web request carries, and their longest name and value.
pub const MAX_REQUEST_HEADERS: usize = 16;
const MAX_HEADER_NAME: usize = 64;
const MAX_HEADER_VALUE: usize = 1024;
/// Headers FigCraft sets itself, or that carry credentials or frame or route the request (any
/// `proxy-*` and `sec-*` too): a plugin can't set them.
const REFUSED_HEADERS: [&str; 13] = [
    "host",
    "cookie",
    "cookie2",
    "authorization",
    "content-length",
    "connection",
    "keep-alive",
    "transfer-encoding",
    "te",
    "trailer",
    "upgrade",
    "expect",
    "accept-encoding",
];
/// Most team libraries (or their servers) a plugin may ask to enable.
pub const MAX_TEAM_LIBRARIES: usize = 16;
/// Longest team library link or server address in a manifest.
const MAX_TEAM_LINK: usize = 2048;
/// Largest panel spec a plugin may show (images included, as base64), and its most controls.
pub const MAX_PANEL_BYTES: usize = 1024 * 1024;
/// Largest image in a panel (its file's bytes).
pub const MAX_PANEL_IMAGE_BYTES: usize = 256 * 1024;
const MAX_CONTROLS: usize = 64;
/// Longest text parameter value.
const MAX_TEXT_VALUE: usize = 10_000;

/// A language offered by the plugin in Developer Mode.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Codegen {
    /// Label in the Inspect language menu.
    pub language: String,
    /// File extension without the leading dot.
    pub extension: String,
}

/// A parsed, validated manifest.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    /// Stable id, e.g. `org.example.tidy-names` (letters, digits, `.`, `-`, `_`).
    pub id: String,
    /// Shown in the Plugins menu.
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Who made it, as they typed it (plugin directories show it; nothing checks it).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub author: String,
    /// The WebAssembly module, relative to the manifest (`plugin.wasm`).
    pub main: String,
    /// The plugin API version the plugin was written for (1 when not given; panels and settings
    /// need 2, widgets 3, `saveFile`, widget fields and property menus 4, the time 7, `libraries` 8,
    /// `network` 9, clickable panel images 10, `teamLibraries` 11, web requests that send data 12).
    #[serde(default = "api_version", deserialize_with = "api_from_number_or_string")]
    pub api: u32,
    #[serde(default)]
    pub permissions: Permissions,
    /// Menu commands; a manifest without any gets one, `run` (widgets and code generators need none).
    #[serde(default)]
    pub commands: Vec<PluginCommand>,
    /// API 3: the plugin draws a widget (Plugins ▸ Widgets, `widget.insert`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub widget: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codegen: Option<Codegen>,
    /// Its picture in menus: an `.svg` or `.png` file of its `assets` folder, by plain file name
    /// (`"assets/icon.svg"` is kept as `icon.svg`). Without one, a tile with its name's first letter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Its tile's background as `#RRGGBB`, behind the letter or a transparent icon.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

/// A manifest without `api` was written for the first one.
fn api_version() -> u32 {
    1
}

/// `api` as a whole number or a version string (`"1.0.0"`, whose major part is the API version).
fn api_from_number_or_string<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Api {
        Number(u32),
        Text(String),
    }
    match Api::deserialize(d)? {
        Api::Number(n) => Ok(n),
        Api::Text(s) => s
            .trim()
            .split('.')
            .next()
            .filter(|major| !major.is_empty() && major.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|major| major.parse().ok())
            .ok_or_else(|| serde::de::Error::custom(format!("invalid api version `{s}`"))),
    }
}

/// What a plugin may do.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Permissions {
    /// `read`: commands that leave the document as it is; `write`: edits too.
    #[serde(default)]
    pub access: Access,
    /// The commands the plugin may call: exact ids or prefixes ending in `*` (`node.*`). Empty: any
    /// command its access allows.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commands: Vec<String>,
    /// API 4: the plugin may hand the host a file to save. The host asks the user where; the plugin
    /// never sees a path.
    #[serde(default, rename = "saveFile", skip_serializing_if = "std::ops::Not::not")]
    pub save_file: bool,
    /// API 8: libraries the plugin ships, by file name in its `assets` folder (`.figcraft` files),
    /// which it may enable in the open file with `library.add` (allowed by this list even when
    /// `commands` leaves it out; needs `write` access). No other library, and no path.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub libraries: Vec<String>,
    /// API 9: the web hosts the plugin may read from with `http_request` (HTTPS only, through
    /// FigCraft), and from API 12 send data to. Without it, a plugin reaches no network.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<Network>,
    /// API 11: team libraries on a `figcraft-server` the plugin may enable with `library.add`, each
    /// a share link of the library's file or a server's address alone (any library there). The
    /// engine reads what they name ([`Manifest::parse`] only checks their form); the user approves
    /// them when the plugin is imported. Enabling them needs `write` access; checking them for
    /// updates doesn't.
    #[serde(default, rename = "teamLibraries", skip_serializing_if = "Vec::is_empty")]
    pub team_libraries: Vec<String>,
}

/// `permissions.network`: exact host names and the HTTP methods a plugin may use on them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Network {
    /// Exact host names (`catalogue.example.org`): no wildcards, ports, schemes or paths.
    #[serde(rename = "allowedDomains")]
    pub allowed_domains: Vec<String>,
    /// `GET` and `HEAD` (`GET` when none is given); from API 12, with `write` access, `POST`,
    /// `PUT`, `PATCH` and `DELETE` too.
    #[serde(default)]
    pub methods: Vec<String>,
}

/// Methods that only read.
const READ_METHODS: [&str; 2] = ["GET", "HEAD"];
/// Methods that send data (API 12).
const SEND_METHODS: [&str; 4] = ["POST", "PUT", "PATCH", "DELETE"];

impl Network {
    /// Whether it may send data (a method other than `GET` and `HEAD`).
    pub fn sends(&self) -> bool {
        self.methods.iter().any(|m| !READ_METHODS.contains(&m.as_str()))
    }

    /// Why a `method` request to `url` with `headers` and `body` isn't one this permission admits,
    /// if it isn't: one of its methods; HTTPS to one of the hosts exactly, on the default port,
    /// without user info; a body only with a method that sends data, of [`MAX_REQUEST_BODY`] at
    /// most; and [`MAX_REQUEST_HEADERS`] headers at most, none that FigCraft sets itself or that
    /// carry credentials or frame or route the request.
    pub fn refusal(&self, method: &str, url: &str, headers: &[(String, String)], body: &[u8]) -> Option<String> {
        if !self.methods.iter().any(|m| m == method) {
            return Some(format!("`{}` isn't one of the methods asked for ({})", truncate(method), self.methods.join(", ")));
        }
        if !body.is_empty() && READ_METHODS.contains(&method) {
            return Some(format!("a {method} request has no body"));
        }
        if body.len() > MAX_REQUEST_BODY {
            return Some(format!("a request's body is limited to {} MB", MAX_REQUEST_BODY >> 20));
        }
        if let Some(why) = header_refusal(headers) {
            return Some(why);
        }
        let Some(rest) = url.get(..8).filter(|s| s.eq_ignore_ascii_case("https://")).map(|_| &url[8..]) else {
            return Some("only https:// addresses can be requested".into());
        };
        if url.len() > 2048 || url.chars().any(|c| c.is_whitespace() || c.is_control() || c == '\\') {
            return Some("not a usable address".into());
        }
        let host = rest.split(['/', '?', '#']).next().unwrap_or_default().to_ascii_lowercase();
        if self.allowed_domains.contains(&host) {
            return None;
        }
        // A port, user info or another host: only the exact names shown at install.
        Some(format!("`{}` isn't one of the hosts asked for ({})", truncate(&host), self.allowed_domains.join(", ")))
    }

    /// Lower-case the hosts and upper-case the methods (`GET` when none) and check them: methods
    /// that send data need plugin API 12 and `write` access.
    fn check(&mut self, api: u32, access: Access) -> Result<(), String> {
        if self.allowed_domains.is_empty() || self.allowed_domains.len() > MAX_HOSTS {
            return Err(format!("`permissions.network.allowedDomains` needs 1–{MAX_HOSTS} host names"));
        }
        for d in &mut self.allowed_domains {
            *d = d.trim().to_ascii_lowercase();
            let label = |l: &str| {
                !l.is_empty()
                    && l.len() <= 63
                    && !l.starts_with('-')
                    && !l.ends_with('-')
                    && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            };
            // A name, not an address: its last label has a letter (so `10.0.0.5` isn't one).
            let named = d.rsplit('.').next().is_some_and(|tld| tld.bytes().any(|b| b.is_ascii_alphabetic()));
            if d.len() > 253 || !d.contains('.') || !named || !d.split('.').all(label) {
                return Err(format!(
                    "`{}` in `permissions.network.allowedDomains` isn't an exact host name like catalogue.example.org (no wildcards, ports or paths)",
                    truncate(d)
                ));
            }
        }
        if self.methods.is_empty() {
            self.methods.push("GET".into());
        }
        for m in &mut self.methods {
            *m = m.trim().to_ascii_uppercase();
            if READ_METHODS.contains(&m.as_str()) {
                continue;
            }
            if !SEND_METHODS.contains(&m.as_str()) {
                return Err(format!("`{}` in `permissions.network.methods` isn't GET, HEAD, POST, PUT, PATCH or DELETE", truncate(m)));
            }
            if api < 12 {
                return Err(format!(
                    "`{m}` in `permissions.network.methods` needs plugin API 12 (`\"api\": 12`); before it plugins may only read (GET, HEAD)"
                ));
            }
            if access != Access::Write {
                return Err(format!("`{m}` in `permissions.network.methods` needs `write` access: a read-only plugin may only read (GET, HEAD)"));
            }
        }
        match first_duplicate(self.allowed_domains.iter().chain(&self.methods).map(String::as_str)) {
            Some(dup) => Err(format!("`{}` is in `permissions.network` twice", truncate(dup))),
            None => Ok(()),
        }
    }
}

impl Permissions {
    /// Whether the user approves these permissions before the plugin is installed: it reaches web
    /// hosts or team library servers.
    pub fn needs_approval(&self) -> bool {
        self.network.is_some() || !self.team_libraries.is_empty()
    }

    /// Whether the allowlist admits `command`.
    pub fn allows(&self, command: &str) -> bool {
        self.commands.is_empty()
            || self.commands.iter().any(|p| match p.strip_suffix('*') {
                Some(prefix) => command.starts_with(prefix),
                None => p == command,
            })
    }
}

/// Read-only or read-write document access.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Access {
    #[default]
    Read,
    Write,
}

/// One menu command of a plugin.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginCommand {
    /// Passed to the plugin as `command`.
    pub id: String,
    pub label: String,
    /// Parameters asked for before the command runs (a small form in the app).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub params: Vec<Param>,
}

/// Emphasis chosen by the author of a panel button.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ButtonStyle {
    Primary,
    Secondary,
}

/// A command parameter: a form field in the app, a key of `params` everywhere.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Param {
    /// Empty only for a panel's notes.
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    #[serde(rename = "type", default)]
    pub kind: ParamKind,
    /// In a panel, the control's current value (`value` there).
    #[serde(default, alias = "value", skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
    /// The choices of a `select` or `list`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    /// An `image`'s file (PNG, JPEG…), base64.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub data: String,
    /// Bounds of a `number` (or a `slider`, which needs both).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    /// Optional emphasis for a panel button.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<ButtonStyle>,
    /// A disabled button stays visible but cannot trigger a callback.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
}

/// The kind of value a parameter takes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ParamKind {
    #[default]
    Text,
    Number,
    Boolean,
    Select,
    /// A hex colour, `#RRGGBB` or `#RRGGBBAA`.
    Color,
    /// One of `options`, shown as a list rather than a menu.
    List,
    /// A number between `min` and `max` (both required), shown as a slider.
    Slider,
    /// Panels only: a button (it has no value).
    Button,
    /// Panels only: text (`label`, up to 1000 characters).
    Note,
    /// Panels only: a picture (`data`); `label` is what screen readers say. With API 10 one with a
    /// `name` is pressed like a button.
    Image,
}

impl Param {
    /// The button's explicit emphasis, if the panel overrides the default.
    pub fn button_primary(&self) -> Option<bool> {
        self.style.map(|style| style == ButtonStyle::Primary)
    }

    /// The label shown in the form.
    pub fn title(&self) -> &str {
        if self.label.is_empty() { &self.name } else { &self.label }
    }

    /// Whether it holds a value (not a button, a note or an image).
    pub fn is_field(&self) -> bool {
        !matches!(self.kind, ParamKind::Button | ParamKind::Note | ParamKind::Image)
    }

    /// Whether using it calls the plugin back with no value, as a button does: a button, or (for a
    /// plugin written for API `api` 10 or later) an image with a name.
    pub fn is_pressable(&self, api: u32) -> bool {
        match self.kind {
            ParamKind::Button => !self.disabled,
            ParamKind::Image => api >= 10 && !self.name.is_empty(),
            _ => false,
        }
    }

    /// The value used when none is given.
    pub fn default_value(&self) -> Value {
        if let Some(d) = self.default.as_ref().and_then(|d| self.coerce(d).ok()) {
            return d;
        }
        match self.kind {
            ParamKind::Text => Value::String(String::new()),
            ParamKind::Number | ParamKind::Slider => serde_json::json!(self.clamp(0.0)),
            ParamKind::Boolean => Value::Bool(false),
            ParamKind::Select | ParamKind::List => self.options.first().map_or(Value::Null, |o| Value::String(o.clone())),
            ParamKind::Color => Value::String("#000000".into()),
            ParamKind::Button | ParamKind::Note | ParamKind::Image => Value::Null,
        }
    }

    /// `v` as this parameter's kind, or why it can't be.
    pub fn coerce(&self, v: &Value) -> Result<Value, String> {
        let name = &self.name;
        match self.kind {
            ParamKind::Text => match v {
                Value::String(s) if s.chars().count() <= MAX_TEXT_VALUE => Ok(v.clone()),
                Value::String(_) => Err(format!("`{name}` is longer than {MAX_TEXT_VALUE} characters")),
                Value::Number(n) => Ok(Value::String(n.to_string())),
                _ => Err(format!("`{name}` must be text")),
            },
            ParamKind::Number | ParamKind::Slider => {
                let n = match v {
                    Value::Number(n) => n.as_f64(),
                    Value::String(s) => s.trim().parse::<f64>().ok(),
                    _ => None,
                }
                .filter(|n| n.is_finite())
                .ok_or_else(|| format!("`{name}` must be a number"))?;
                Ok(serde_json::json!(self.clamp(n)))
            }
            ParamKind::Boolean => v.as_bool().map(Value::Bool).ok_or_else(|| format!("`{name}` must be true or false")),
            ParamKind::Select | ParamKind::List => match v.as_str() {
                Some(s) if self.options.iter().any(|o| o == s) => Ok(v.clone()),
                _ => Err(format!("`{name}` must be one of: {}", self.options.join(", "))),
            },
            ParamKind::Color => v
                .as_str()
                .filter(|s| s.len() <= 9)
                .and_then(figcraft_color::Color::from_hex)
                .map(|c| Value::String(c.to_css_hex()))
                .ok_or_else(|| format!("`{name}` must be a hex colour like #FF5A5F")),
            ParamKind::Button | ParamKind::Note | ParamKind::Image => Ok(Value::Null),
        }
    }

    /// Check a parameter or panel control: its name, label, options and bounds. A default that
    /// doesn't fit its kind is dropped.
    fn check(&mut self) -> Result<(), String> {
        if !(matches!(self.kind, ParamKind::Note | ParamKind::Image) && self.name.is_empty()) {
            check_id("parameter name", &self.name, MAX_NAME)?;
        }
        if self.kind != ParamKind::Button && (self.style.is_some() || self.disabled) {
            return Err(format!("parameter `{}`: only buttons take `style` or `disabled`", self.name));
        }
        let max = if self.kind == ParamKind::Note { MAX_TEXT } else { MAX_LABEL };
        self.label = clean("parameter label", &self.label, max)?;
        if self.options.len() > MAX_OPTIONS {
            return Err(format!("parameter `{}` has more than {MAX_OPTIONS} options", self.name));
        }
        for o in &mut self.options {
            *o = clean("option", o, MAX_LABEL)?;
        }
        if matches!(self.kind, ParamKind::Select | ParamKind::List) && self.options.is_empty() {
            return Err(format!("parameter `{}` has no options", self.name));
        }
        if self.min.is_some_and(|v| !v.is_finite())
            || self.max.is_some_and(|v| !v.is_finite())
            || matches!((self.min, self.max), (Some(a), Some(b)) if a > b)
        {
            return Err(format!("parameter `{}` has bad bounds", self.name));
        }
        // Base64: four characters for three bytes (the app decodes it, checking it again).
        let image = self.data.len() / 4 * 3;
        match self.kind {
            ParamKind::Image if self.data.is_empty() || image > MAX_PANEL_IMAGE_BYTES + 3 => {
                return Err(format!("image `{}` needs `data` (base64) of at most {} KB", self.name, MAX_PANEL_IMAGE_BYTES / 1024));
            }
            ParamKind::Image => {}
            _ if !self.data.is_empty() => return Err(format!("parameter `{}`: only images take `data`", self.name)),
            _ => {}
        }
        if self.kind == ParamKind::Slider && (self.min.is_none() || self.max.is_none()) {
            return Err(format!("slider `{}` needs a `min` and a `max`", self.name));
        }
        self.default = self.default.as_ref().and_then(|d| self.coerce(d).ok());
        Ok(())
    }

    /// `n` within the number's bounds.
    fn clamp(&self, n: f64) -> f64 {
        n.max(self.min.unwrap_or(f64::MIN)).min(self.max.unwrap_or(f64::MAX))
    }
}

impl PluginCommand {
    /// `given` with every declared parameter checked and the missing ones filled with their
    /// defaults. Keys the command doesn't declare pass through.
    pub fn resolve_params(&self, given: &Value) -> Result<Value, String> {
        let mut out = match given {
            Value::Object(m) => m.clone(),
            Value::Null => Map::new(),
            _ => return Err("`params` must be an object".into()),
        };
        for p in &self.params {
            let v = match out.get(&p.name) {
                Some(v) if !v.is_null() => p.coerce(v)?,
                _ => p.default_value(),
            };
            out.insert(p.name.clone(), v);
        }
        Ok(Value::Object(out))
    }
}

impl Manifest {
    /// Parse and validate manifest JSON.
    pub fn parse(text: &str) -> Result<Manifest, String> {
        if text.len() > MAX_MANIFEST_BYTES {
            return Err(format!("the manifest is larger than {} KB", MAX_MANIFEST_BYTES / 1024));
        }
        let m: Manifest = serde_json::from_str(text).map_err(|e| format!("manifest: {e}"))?;
        m.validated()
    }

    /// Validate a manifest given as JSON.
    pub fn from_value(v: &Value) -> Result<Manifest, String> {
        Manifest::parse(&v.to_string())
    }

    /// The command `id`, or the first one when `id` is `None` or empty.
    pub fn command(&self, id: Option<&str>) -> Option<&PluginCommand> {
        match id.filter(|i| !i.is_empty()) {
            Some(id) => self.commands.iter().find(|c| c.id == id),
            None => self.commands.first(),
        }
    }

    /// `permissions.libraries`: API 8, a few plain `.figcraft` file names of the plugin's assets.
    fn check_libraries(&self) -> Result<(), String> {
        let libs = &self.permissions.libraries;
        if libs.is_empty() {
            return Ok(());
        }
        if self.api < 8 {
            return Err("libraries need plugin API 8 (`\"api\": 8`)".into());
        }
        if self.permissions.access != Access::Write {
            return Err("enabling libraries edits the file: `permissions.libraries` needs `\"access\": \"write\"`".into());
        }
        if libs.len() > crate::bundle::MAX_ASSETS {
            return Err(format!("more than {} entries in `permissions.libraries`", crate::bundle::MAX_ASSETS));
        }
        for l in libs {
            crate::bundle::check_asset_name(l)
                .ok()
                .filter(|()| l.to_ascii_lowercase().ends_with(".figcraft"))
                .ok_or_else(|| format!("`{}` in `permissions.libraries` isn't a .figcraft file name of the plugin's assets", truncate(l)))?;
        }
        match first_duplicate(libs.iter().map(String::as_str)) {
            Some(dup) => Err(format!("`{}` is in `permissions.libraries` twice", truncate(dup))),
            None => Ok(()),
        }
    }

    /// `permissions.teamLibraries`: API 11, a few links or server addresses (trimmed),
    /// each printable ASCII without spaces. What they name is the engine's to read.
    fn check_team_libraries(&mut self) -> Result<(), String> {
        let api = self.api;
        let p = &mut self.permissions;
        if p.team_libraries.is_empty() {
            return Ok(());
        }
        if api < 11 {
            return Err("team libraries need plugin API 11 (`\"api\": 11`)".into());
        }
        if p.team_libraries.len() > MAX_TEAM_LIBRARIES {
            return Err(format!("more than {MAX_TEAM_LIBRARIES} entries in `permissions.teamLibraries`"));
        }
        for l in &mut p.team_libraries {
            *l = l.trim().to_string();
            if l.is_empty() || l.len() > MAX_TEAM_LINK || !l.bytes().all(|b| b.is_ascii_graphic()) {
                return Err(format!("`{}` in `permissions.teamLibraries` isn't a team library's share link or a server address", truncate(l)));
            }
        }
        match first_duplicate(p.team_libraries.iter().map(String::as_str)) {
            Some(dup) => Err(format!("`{}` is in `permissions.teamLibraries` twice", truncate(dup))),
            None => Ok(()),
        }
    }

    /// `icon`: a plain `.svg` or `.png` asset name; `color`: `#RRGGBB`.
    fn check_tile(&mut self) -> Result<(), String> {
        if let Some(icon) = &mut self.icon {
            let name = icon.trim();
            let name = name.strip_prefix("assets/").unwrap_or(name);
            let lower = name.to_ascii_lowercase();
            if crate::bundle::check_asset_name(name).is_err() || !(lower.ends_with(".svg") || lower.ends_with(".png")) {
                return Err(format!("`icon` must be an .svg or .png file name of the plugin's assets (got `{}`)", truncate(icon)));
            }
            *icon = name.to_string();
        }
        if let Some(color) = &mut self.color {
            let hex = color.trim();
            if hex.len() != 7 || !hex.starts_with('#') || !hex[1..].chars().all(|c| c.is_ascii_hexdigit()) {
                return Err(format!("`color` must be a colour like #02DA96 (got `{}`)", truncate(color)));
            }
            *color = hex.to_ascii_uppercase();
        }
        Ok(())
    }

    /// Check every field and fill in the defaults (a `run` command when there is none).
    fn validated(mut self) -> Result<Manifest, String> {
        self.check().map_err(|e| format!("manifest: {e}"))?;
        Ok(self)
    }

    fn check(&mut self) -> Result<(), String> {
        check_id("id", &self.id, MAX_ID)?;
        self.name = clean("name", &self.name, MAX_NAME)?;
        if self.name.is_empty() {
            return Err("`name` is empty".into());
        }
        self.version = clean("version", &self.version, 32)?;
        self.description = clean("description", &self.description, MAX_TEXT)?;
        self.author = clean("author", &self.author, MAX_NAME)?;
        check_main(&self.main)?;
        if self.api == 0 || self.api > API_VERSION {
            return Err(format!("plugin API {} isn't supported (this FigCraft runs API {API_VERSION})", self.api));
        }
        if self.permissions.commands.len() > MAX_ALLOW {
            return Err(format!("more than {MAX_ALLOW} entries in `permissions.commands`"));
        }
        for p in &self.permissions.commands {
            let bare = p.strip_suffix('*').unwrap_or(p);
            if p.is_empty() || p.len() > MAX_ID || bare.contains('*') || !bare.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_') {
                return Err(format!("`{}` in `permissions.commands` isn't a command id or `prefix.*`", truncate(p)));
            }
        }
        if let Some(generator) = &mut self.codegen {
            if self.api < 15 {
                return Err("codegen needs plugin API 15".into());
            }
            generator.language = clean("codegen language", &generator.language, MAX_NAME)?;
            if generator.language.is_empty() {
                return Err("codegen language is empty".into());
            }
            let ext = &generator.extension;
            if ext.is_empty() || ext.len() > 16 || !ext.bytes().all(|b| b.is_ascii_alphanumeric()) {
                return Err("codegen extension must be 1–16 letters or digits".into());
            }
        }
        if self.widget && self.api < 3 {
            return Err("a widget needs plugin API 3 (`\"api\": 3`)".into());
        }
        if self.permissions.save_file && self.api < 4 {
            return Err("saveFile needs plugin API 4 (`\"api\": 4`)".into());
        }
        self.check_libraries()?;
        self.check_team_libraries()?;
        self.check_tile()?;
        if let Some(net) = &mut self.permissions.network {
            if self.api < 9 {
                return Err("network access needs plugin API 9 (`\"api\": 9`)".into());
            }
            net.check(self.api, self.permissions.access)?;
        }
        if self.commands.is_empty() && !self.widget && self.codegen.is_none() {
            self.commands.push(PluginCommand { id: "run".into(), label: "Run".into(), params: Vec::new() });
        }
        if self.commands.len() > MAX_COMMANDS {
            return Err(format!("more than {MAX_COMMANDS} commands"));
        }
        if let Some(dup) = first_duplicate(self.commands.iter().map(|c| c.id.as_str())) {
            return Err(format!("two commands are called `{}`", truncate(dup)));
        }
        for c in &mut self.commands {
            check_id("command id", &c.id, MAX_NAME)?;
            c.label = clean("command label", &c.label, MAX_LABEL)?;
            if c.label.is_empty() {
                c.label = c.id.clone();
            }
            if c.params.len() > MAX_PARAMS {
                return Err(format!("command `{}` has more than {MAX_PARAMS} parameters", c.id));
            }
            for p in &mut c.params {
                p.check()?;
                if !p.is_field() {
                    return Err(format!("parameter `{}`: buttons, notes and images only go in panels", p.name));
                }
            }
            if let Some(dup) = first_duplicate(c.params.iter().map(|p| p.name.as_str())) {
                return Err(format!("command `{}` declares `{dup}` twice", c.id));
            }
        }
        Ok(())
    }
}

/// A panel a plugin shows while it runs (ABI v2): a title and controls drawn with FigCraft's own
/// widgets. Fields hold values; a button press or a changed value calls the plugin back.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Panel {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    /// Where it shows; an older FigCraft ignores it and floats the panel.
    #[serde(default)]
    pub placement: Placement,
    #[serde(default)]
    pub controls: Vec<Param>,
}

/// Where a plugin's panel shows: a floating window over the canvas, or docked in the left
/// sidebar, beside the File and Assets tabs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Placement {
    #[default]
    Floating,
    Sidebar,
}

impl Panel {
    /// Parse and validate a panel spec (it comes from the plugin: untrusted).
    pub fn parse(text: &str) -> Result<Panel, String> {
        if text.len() > MAX_PANEL_BYTES {
            return Err(format!("the panel is larger than {} KB", MAX_PANEL_BYTES / 1024));
        }
        let mut p: Panel = serde_json::from_str(text).map_err(|e| format!("panel: {e}"))?;
        p.title = clean("title", &p.title, MAX_NAME).map_err(|e| format!("panel: {e}"))?;
        if p.controls.len() > MAX_CONTROLS {
            return Err(format!("panel: more than {MAX_CONTROLS} controls"));
        }
        for c in &mut p.controls {
            c.check().map_err(|e| format!("panel: {e}"))?;
        }
        if let Some(dup) = first_duplicate(p.controls.iter().map(|c| c.name.as_str()).filter(|n| !n.is_empty())) {
            return Err(format!("panel: two controls are called `{dup}`"));
        }
        Ok(p)
    }

    /// The control called `name`.
    pub fn control(&self, name: &str) -> Option<&Param> {
        self.controls.iter().find(|c| !c.name.is_empty() && c.name == name)
    }

    /// Its fields' values: a field's own value when the spec gives one, else its value in `old`
    /// (what the user entered before the plugin updated the panel), else its default.
    pub fn values(&self, old: &Map<String, Value>) -> Map<String, Value> {
        self.controls
            .iter()
            .filter(|c| c.is_field())
            .map(|c| {
                let v = c.default.clone().or_else(|| old.get(&c.name).and_then(|v| c.coerce(v).ok())).unwrap_or_else(|| c.default_value());
                (c.name.clone(), v)
            })
            .collect()
    }
}

/// The first name that occurs twice.
/// Why a plugin's own request `headers` aren't allowed, if they aren't (see [`Network::refusal`]).
fn header_refusal(headers: &[(String, String)]) -> Option<String> {
    if headers.len() > MAX_REQUEST_HEADERS {
        return Some(format!("a request carries {MAX_REQUEST_HEADERS} headers at most"));
    }
    // A token (RFC 9110): no separator, space or line break can split it.
    let token = |b: u8| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b);
    let mut names = Vec::with_capacity(headers.len());
    for (name, value) in headers {
        if name.is_empty() || name.len() > MAX_HEADER_NAME || !name.bytes().all(token) {
            return Some(format!("`{}` isn't a header name (1–{MAX_HEADER_NAME} letters, digits or `-`)", truncate(name)));
        }
        let lower = name.to_ascii_lowercase();
        if REFUSED_HEADERS.contains(&lower.as_str()) || lower.starts_with("proxy-") || lower.starts_with("sec-") {
            return Some(format!("a plugin can't set the `{name}` header"));
        }
        // Text and tabs only: no line break can start another header.
        if value.len() > MAX_HEADER_VALUE || value.chars().any(|c| c.is_control() && c != '\t') {
            return Some(format!("the `{name}` header must be text of {MAX_HEADER_VALUE} bytes at most, on one line"));
        }
        names.push(lower);
    }
    first_duplicate(names.iter().map(String::as_str)).map(|dup| format!("the `{dup}` header is given twice"))
}

fn first_duplicate<'a>(names: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let mut seen = std::collections::BTreeSet::new();
    names.into_iter().find(|n| !seen.insert(*n))
}

/// An id: 1..=`max` ASCII letters, digits, `.`, `-` or `_`.
pub(crate) fn check_id(what: &str, id: &str, max: usize) -> Result<(), String> {
    if id.is_empty() || id.len() > max || !id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')) {
        return Err(format!("{what} `{}` must be 1–{max} letters, digits, `.`, `-` or `_`", truncate(id)));
    }
    Ok(())
}

/// Trimmed text of at most `max` characters without control characters.
pub(crate) fn clean(what: &str, s: &str, max: usize) -> Result<String, String> {
    let s = s.trim();
    if s.chars().count() > max {
        return Err(format!("{what} is longer than {max} characters"));
    }
    if s.chars().any(char::is_control) {
        return Err(format!("{what} contains control characters"));
    }
    Ok(s.to_string())
}

/// `main` names a `.wasm` file next to (or below) the manifest.
fn check_main(main: &str) -> Result<(), String> {
    let bad = main.is_empty()
        || main.len() > 256
        || !main.to_ascii_lowercase().ends_with(".wasm")
        || main.starts_with(['/', '\\'])
        || main.contains(':')
        || main.chars().any(char::is_control)
        || main.split(['/', '\\']).any(|part| part == ".." || part.is_empty());
    if bad {
        return Err(format!("`main` must be a relative path to a .wasm file inside the plugin's folder (got `{}`)", truncate(main)));
    }
    Ok(())
}

/// At most 40 characters of `s`, for error messages.
fn truncate(s: &str) -> String {
    let mut out: String = s.chars().take(40).collect();
    if s.chars().count() > 40 {
        out.push('…');
    }
    out
}
