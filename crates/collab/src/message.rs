//! Messages between clients and the session server, and their two encodings: a compact binary form
//! (a version byte, then postcard) and a JSON form for debugging and agents.

use std::io::{Read, Write};
use std::sync::Arc;

use figcraft_doc::NodeId;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::Error;
use crate::change::Change;

/// The protocol version a client announces in [`Hello`] (2: the welcome says what you may do, and
/// connections can manage a server or use a file's team library).
pub const PROTOCOL: u32 = 2;

/// The first byte of every binary message.
pub const WIRE_VERSION: u8 = 1;

/// The word a client puts in its [`Hello::client_version`] when it reads [`ServerMsg::Signal`]: a
/// server sends signals only to clients that say so (older ones couldn't read the message).
pub const SIGNALS: &str = "signals";

/// The word a client puts in its [`Hello::client_version`] when it reads [`ServerMsg::Hosting`] and
/// [`ServerMsg::Reported`]: a server sends them only to clients that say so.
pub const HOSTING: &str = "hosting";

/// The word a client puts in its [`Hello::client_version`] (or its managing connection's) when it
/// reads [`Access::Comment`]: older ones get a comment link as a view link.
pub const COMMENTS: &str = "comments";

/// The word a client puts in its [`Hello::client_version`] when it reads [`CatchUp::Packed`]: a
/// server compresses the document in a welcome only for clients that say so (older ones couldn't
/// read it).
pub const PACKED: &str = "packed";

/// The word a client puts in its [`Hello::client_version`] when it reads [`ServerMsg::Branches`]
/// and [`ServerMsg::Branch`]: a server syncs shared branches only with clients that say so.
pub const BRANCHES: &str = "branches";

/// The word a client puts in its [`Hello::client_version`] when it reads
/// [`DocProp::DesignReview`](crate::DocProp::DesignReview): a server keeps review-setting changes
/// out of the batches, catch-up deltas and snapshots it sends to clients that don't say so
/// (older ones couldn't decode the variant at all).
pub const DESIGN_REVIEW: &str = "design-review";

/// The word a client puts in its [`Hello::client_version`] when it reads
/// [`Entry::PluginData`](crate::Entry::PluginData): a server keeps the document's plugin data
/// out of what it sends to clients that don't say so (older ones couldn't decode the variant).
pub const PLUGIN_DATA: &str = "plugin-data";

/// The word a client puts in its [`Hello::client_version`] when it reads a layer's generation
/// token ([`Prop::Guid`](crate::Prop::Guid) changes and the delta snapshot's guid field deltas):
/// a server strips the token property from what it sends to clients that don't say so, and sends
/// them a snapshot instead of a delta snapshot (older ones couldn't decode the variants).
pub const NODE_GUID: &str = "node-guid";

/// The word a client puts in its [`Hello::client_version`] when it reads a group's repeat
/// ([`Prop::Repeat`](crate::Prop::Repeat)): a server keeps repeat edits out of the batches and
/// catch-ups it sends to clients that don't say so, and sends them no delta snapshot (older ones
/// couldn't decode the variant at all).
pub const REPEAT: &str = "repeat";

/// Clients that retain per-segment stroke overrides when replacing a vector's kind.
pub(crate) const SEGMENT_STROKES: &str = "segment-strokes";

/// The word a client puts in its [`Hello::client_version`] when it reads
/// [`CatchUp::DeltaSnapshot`]: a server sends a direct value-checked mirror-delta + vector-dedup
/// compressed snapshot instead of `Vec<Change>` (#1819, #2041).
pub const DELTA_SNAPSHOT: &str = "delta-snapshot";

/// The word a client puts in its [`Hello::client_version`] when it reads
/// [`ServerMsg::LibraryPublished`]: a server tells only clients that say so about team libraries
/// published while they are in a file (older ones keep asking now and then).
pub const LIBRARY_NOTICES: &str = "library-notices";

/// The word a client puts in its [`Hello::client_version`] when it reads
/// [`ServerMsg::BranchVersion`]: a server syncs the version history of shared branches only with
/// clients that say so (older ones keep a branch's history on their own computer).
pub const BRANCH_VERSIONS: &str = "branch-versions";

/// The word a client puts in its managing or hosting connection's `client_version` when it reads
/// [`AdminReply::LinksWithExpiry`] and [`AdminReply::LinkWithExpiry`]: a server tells a link's
/// expiry ([`LinkInfo::expires`]) only to clients that say so (older ones get the link without it).
pub const LINK_EXPIRY: &str = "link-expiry";

/// The word a client puts in its [`OpenPlugins::client_version`] when it reads the hosts a plugin
/// reads from the web ([`PluginEntry::hosts`]): a server that keeps them opens its directory with
/// [`PluginReply::ReadyWithHosts`] and answers with the `…WithHosts` replies only to clients that
/// say so (older ones get entries without hosts, and refuse such plugins when installing).
pub const PLUGIN_HOSTS: &str = "plugin-hosts";

/// The word a client puts in its [`Hello::client_version`] (with [`SIGNALS`]) when it reads
/// [`Signal::HIGH_FIVE`]: a server that takes them says so with [`Signal::ready_for`] after its
/// `ready`, and passes high-fives on only to clients that announced this word.
pub const HIGH_FIVES: &str = "high-fives";

/// What a client answers itself, without sending it, to a [`PluginReq::PublishWithHosts`] when the
/// server opened its directory with [`PluginReply::Ready`]: an older server, which couldn't show the
/// hosts the plugin reads from the web.
pub const NO_PLUGIN_HOSTS: &str = "this server's plugin directory can't show the hosts a plugin reads from the web";

/// The word a client puts in its [`OpenPlugins::client_version`] when it reads the team libraries a
/// plugin may enable ([`PluginEntry::team_libraries`]) as well as its hosts: a server that keeps
/// them opens its directory with [`PluginReply::ReadyWithTeamLibraries`] and answers with the
/// `…WithTeamLibraries` replies only to clients that say so.
pub const PLUGIN_TEAM_LIBRARIES: &str = "plugin-team-libraries";

/// What a client answers itself, without sending it, to a [`PluginReq::PublishWithTeamLibraries`]
/// when the server didn't open its directory with [`PluginReply::ReadyWithTeamLibraries`]: an older
/// server, which couldn't show the team libraries the plugin enables.
pub const NO_PLUGIN_TEAM_LIBRARIES: &str = "this server's plugin directory can't show the team libraries a plugin enables";
/// The word a client puts in its [`Hello::client_version`] when it keeps the images it has seen
/// (by their content hash) and reads [`CatchUp::Lean`] and [`ServerMsg::Images`]: a server leaves
/// the bytes of content-addressed images out of such a client's welcome, and the client takes them
/// from its cache or asks for them with [`ClientMsg::Images`]. Not in [`client_version`]: only a
/// connection that has such a cache announces it ([`with_image_cache`]).
pub const IMAGE_CACHE: &str = "image-cache";

/// The most image keys one [`ClientMsg::Images`] asks for: a server answers the first this many.
pub const MAX_IMAGES_PER_REQUEST: usize = 1024;

/// The word a client puts in its [`OpenPlugins::client_version`] (beside [`PLUGIN_TEAM_LIBRARIES`])
/// when it reads plugin ratings: a server that keeps them opens its directory with
/// [`PluginReply::ReadyWithRatings`], lists with [`PluginReply::ListWithRatings`] and takes
/// [`PluginReq::Rate`] only from clients that say so.
pub const PLUGIN_RATINGS: &str = "plugin-ratings";

/// What a client answers itself, without sending it, to a [`PluginReq::Rate`] or
/// [`PluginReq::ClearRatings`] when the server didn't open its directory with
/// [`PluginReply::ReadyWithRatings`]: an older server, which keeps no ratings.
pub const NO_PLUGIN_RATINGS: &str = "this server's plugin directory doesn't keep ratings";

/// The word a client puts in its [`Hello::client_version`] when it shows the person joining their
/// connection's code, which they read to the host of a private session (so the host knows whether
/// to expect one).
pub const SESSION_CODE: &str = "session-code";

/// The word a client puts in its [`OpenPlugins::client_version`] (beside [`PLUGIN_RATINGS`]) when
/// it reads how many times a plugin was installed ([`PluginEntry::installs`]): a server that counts
/// them lists with [`PluginReply::ListWithInstalls`] and sends bundles with
/// [`PluginReply::BundleWithInstalls`] only to clients that say so (older ones get the replies they
/// read, without counts).
pub const PLUGIN_INSTALLS: &str = "plugin-installs";

/// The `client_version` this build announces: its version, then what it reads beyond the protocol.
pub fn client_version() -> String {
    format!(
        "{} {SIGNALS} {HOSTING} {COMMENTS} {PACKED} {DESIGN_REVIEW} {BRANCHES} {DELTA_SNAPSHOT} {LIBRARY_NOTICES} {BRANCH_VERSIONS} {PLUGIN_HOSTS} {PLUGIN_TEAM_LIBRARIES} {PLUGIN_RATINGS} {PLUGIN_DATA} {LINK_EXPIRY} {HIGH_FIVES} {NODE_GUID} {REPEAT} {PLUGIN_INSTALLS} {SESSION_CODE}",
        env!("CARGO_PKG_VERSION")
    ) + " "
        + SEGMENT_STROKES
}

/// `client_version` announcing [`IMAGE_CACHE`] too.
pub fn with_image_cache(client_version: &str) -> String {
    if reads_image_cache(client_version) { client_version.to_string() } else { format!("{client_version} {IMAGE_CACHE}") }
}

/// A [`Hello::client_version`] that announces [`IMAGE_CACHE`].
pub fn reads_image_cache(client_version: &str) -> bool {
    announces(client_version, IMAGE_CACHE)
}

/// Whether `client_version` announces `word`.
fn announces(client_version: &str, word: &str) -> bool {
    client_version.split_whitespace().any(|w| w == word)
}

/// A [`Hello::client_version`] that announces [`SIGNALS`].
pub fn reads_signals(client_version: &str) -> bool {
    announces(client_version, SIGNALS)
}

/// A [`Hello::client_version`] that announces [`SIGNALS`] and [`HIGH_FIVES`].
pub fn reads_high_fives(client_version: &str) -> bool {
    reads_signals(client_version) && announces(client_version, HIGH_FIVES)
}

/// A [`Hello::client_version`] that announces [`HOSTING`].
pub fn reads_hosting(client_version: &str) -> bool {
    announces(client_version, HOSTING)
}

/// A [`Hello::client_version`] that announces [`COMMENTS`].
pub fn reads_comments(client_version: &str) -> bool {
    announces(client_version, COMMENTS)
}

/// A [`Hello::client_version`] that announces [`PACKED`].
pub fn reads_packed(client_version: &str) -> bool {
    announces(client_version, PACKED)
}

/// A [`Hello::client_version`] that announces [`DESIGN_REVIEW`].
pub fn reads_design_review(client_version: &str) -> bool {
    announces(client_version, DESIGN_REVIEW)
}

/// A [`Hello::client_version`] that announces [`PLUGIN_DATA`].
pub fn reads_plugin_data(client_version: &str) -> bool {
    announces(client_version, PLUGIN_DATA)
}

/// A [`Hello::client_version`] that announces [`NODE_GUID`].
pub fn reads_node_guid(client_version: &str) -> bool {
    announces(client_version, NODE_GUID)
}

/// A [`Hello::client_version`] that announces [`REPEAT`].
pub fn reads_repeat(client_version: &str) -> bool {
    announces(client_version, REPEAT)
}

pub(crate) fn reads_segment_strokes(client_version: &str) -> bool {
    announces(client_version, SEGMENT_STROKES)
}

/// What a server reads beyond the protocol, as it said when it let a connection in: a client
/// sends those properties only to a server that said so (an older one never does).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ServerReads {
    /// Layer tokens ([`NODE_GUID`]).
    pub node_guid: bool,
    /// Groups' repeats ([`REPEAT`]).
    pub repeat: bool,
}

impl ServerReads {
    /// Everything this build reads.
    pub const ALL: ServerReads = ServerReads { node_guid: true, repeat: true };

    /// The words this build's server answers with ([`AdminReply::ReadyWith`],
    /// [`ServerMsg::HostingWith`]).
    pub fn words() -> Vec<String> {
        vec![NODE_GUID.to_string(), REPEAT.to_string()]
    }

    /// What a server reads by the `words` of its answer.
    pub fn of(words: &[String]) -> ServerReads {
        ServerReads { node_guid: words.iter().any(|w| w == NODE_GUID), repeat: words.iter().any(|w| w == REPEAT) }
    }
}

/// A [`Hello::client_version`] that announces [`BRANCHES`].
pub fn reads_branches(client_version: &str) -> bool {
    announces(client_version, BRANCHES)
}

/// A [`Hello::client_version`] that announces [`BRANCH_VERSIONS`].
pub fn reads_branch_versions(client_version: &str) -> bool {
    announces(client_version, BRANCH_VERSIONS)
}

/// A managing or hosting connection's `client_version` that announces [`LINK_EXPIRY`].
pub fn reads_link_expiry(client_version: &str) -> bool {
    announces(client_version, LINK_EXPIRY)
}

/// A [`Hello::client_version`] that announces [`DELTA_SNAPSHOT`].
pub fn reads_delta_snapshot(client_version: &str) -> bool {
    announces(client_version, DELTA_SNAPSHOT)
}

/// A [`Hello::client_version`] that announces [`SESSION_CODE`].
pub fn shows_code(client_version: &str) -> bool {
    announces(client_version, SESSION_CODE)
}

/// An [`OpenPlugins::client_version`] that announces [`PLUGIN_HOSTS`].
pub fn reads_plugin_hosts(client_version: &str) -> bool {
    announces(client_version, PLUGIN_HOSTS)
}

/// What a plugin directory client reads of an entry, by what its [`OpenPlugins::client_version`]
/// announces: each level reads all of the one before.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PluginReads {
    /// Neither the hosts nor the team libraries (before [`PLUGIN_HOSTS`]).
    Plain,
    /// The hosts a plugin reads from the web ([`PLUGIN_HOSTS`]).
    Hosts,
    /// Its hosts and the team libraries it enables ([`PLUGIN_TEAM_LIBRARIES`]).
    TeamLibraries,
    /// All of that and the plugins' ratings ([`PLUGIN_RATINGS`] beside [`PLUGIN_TEAM_LIBRARIES`]).
    Ratings,
    /// All of that and the plugins' install counts ([`PLUGIN_INSTALLS`] beside [`PLUGIN_RATINGS`]).
    Installs,
}

/// What a client whose [`OpenPlugins::client_version`] is `client_version` reads of an entry.
pub fn plugin_reads(client_version: &str) -> PluginReads {
    if announces(client_version, PLUGIN_TEAM_LIBRARIES) {
        match (announces(client_version, PLUGIN_RATINGS), announces(client_version, PLUGIN_INSTALLS)) {
            (true, true) => PluginReads::Installs,
            (true, false) => PluginReads::Ratings,
            _ => PluginReads::TeamLibraries,
        }
    } else if reads_plugin_hosts(client_version) {
        PluginReads::Hosts
    } else {
        PluginReads::Plain
    }
}

/// An [`OpenPlugins::client_version`] that announces [`PLUGIN_RATINGS`] (and
/// [`PLUGIN_TEAM_LIBRARIES`], which the replies carrying ratings carry too).
pub fn reads_plugin_ratings(client_version: &str) -> bool {
    plugin_reads(client_version) >= PluginReads::Ratings
}

/// A [`Hello::client_version`] that announces [`LIBRARY_NOTICES`].
pub fn reads_library_notices(client_version: &str) -> bool {
    announces(client_version, LIBRARY_NOTICES)
}

/// Join a file's session.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Hello {
    pub protocol: u32,
    /// The file's session id (from the invite).
    pub file: String,
    /// The session's secret (from the invite; empty when the session has none).
    pub token: String,
    /// The name shown on this person's cursor.
    pub name: String,
    /// Their colour (`#RRGGBB`).
    pub color: String,
    pub client_version: String,
    /// Coming back after a dropped connection: who this client was and the last sequence number
    /// it applied (`None`: a new participant).
    pub resume: Option<Resume>,
}

impl std::fmt::Debug for Hello {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Hello")
            .field("protocol", &self.protocol)
            .field("file", &self.file)
            .field("token", &"<redacted>")
            .field("name", &self.name)
            .field("color", &self.color)
            .field("client_version", &self.client_version)
            .field("resume", &self.resume)
            .finish()
    }
}

/// What a participant may do: edit, only view (a view link), or view and comment (a comment
/// link). A viewer gets everyone's changes and presence, and the server refuses every batch it
/// sends; a commenter's batches are refused unless they only change comment threads. A level
/// this build doesn't know reads as [`View`](Access::View), and a client that doesn't announce
/// [`COMMENTS`] is welcomed with a comment link as a viewer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Access {
    #[default]
    Edit,
    View,
    /// New levels go at the end: the binary form numbers them.
    Comment,
}

/// Reads what [`Access`]'s derived `Serialize` writes (a variant's number in the binary form, its
/// name in JSON); an unknown one reads as [`Access::View`].
impl<'de> Deserialize<'de> for Access {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::{EnumAccess, VariantAccess, Visitor};
        struct Level(Access);
        impl<'de> Deserialize<'de> for Level {
            fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                struct Id;
                impl Visitor<'_> for Id {
                    type Value = Level;
                    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        f.write_str("an access level")
                    }
                    fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Level, E> {
                        Ok(Level(match v {
                            0 => Access::Edit,
                            2 => Access::Comment,
                            _ => Access::View,
                        }))
                    }
                    fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Level, E> {
                        Ok(Level(Access::parse(v).unwrap_or(Access::View)))
                    }
                }
                d.deserialize_identifier(Id)
            }
        }
        struct Unit;
        impl<'de> Visitor<'de> for Unit {
            type Value = Access;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("an access level")
            }
            fn visit_enum<A: EnumAccess<'de>>(self, data: A) -> Result<Access, A::Error> {
                let (Level(a), v) = data.variant()?;
                v.unit_variant()?;
                Ok(a)
            }
        }
        d.deserialize_enum("Access", &["edit", "view", "comment"], Unit)
    }
}

impl Access {
    /// `"edit"`, `"view"` or `"comment"`.
    pub fn id(self) -> &'static str {
        match self {
            Access::Edit => "edit",
            Access::View => "view",
            Access::Comment => "comment",
        }
    }

    /// From [`id`](Self::id) (any case, surrounding spaces ignored).
    pub fn parse(s: &str) -> Option<Access> {
        match s.trim().to_ascii_lowercase().as_str() {
            "edit" => Some(Access::Edit),
            "view" => Some(Access::View),
            "comment" => Some(Access::Comment),
            _ => None,
        }
    }

    /// This access as a client can read it: a comment link only views for one that doesn't
    /// announce [`COMMENTS`] (`reads_comments` false).
    pub fn for_reader(self, reads_comments: bool) -> Access {
        if self == Access::Comment && !reads_comments { Access::View } else { self }
    }
}

/// What a reconnecting client tells the server in its [`Hello`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Resume {
    /// The session it was in ([`ServerMsg::Welcome`]'s `session`).
    pub session: u64,
    /// The client id the server gave this client before.
    pub client_id: u32,
    /// The last sequence number it applied.
    pub seq: u64,
    /// The secret the server gave with this client id ([`ServerMsg::Welcome`]'s `secret`): only
    /// the client the id was given to can resume it (0: none).
    #[serde(default)]
    pub secret: u64,
}

/// Someone in the session.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Peer {
    pub client_id: u32,
    pub name: String,
    pub color: String,
}

/// Where someone is and what they look at; ephemeral (never stored), latest wins.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Presence {
    /// The page the pointer is on and its position in page coordinates.
    pub cursor: Option<(NodeId, f64, f64)>,
    pub selection: Option<Vec<NodeId>>,
    /// The page shown and the visible rectangle `(x, y, width, height)` in page coordinates.
    pub viewport: Option<(NodeId, f64, f64, f64, f64)>,
    /// The text layer being typed in, with the caret and selection.
    pub editing_text: Option<Box<EditingText>>,
}

/// Someone typing in a text layer: where their caret and selection are (in characters).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditingText {
    pub node: NodeId,
    pub caret: usize,
    /// The selected characters `(start, end)`, if any.
    pub selection: Option<(usize, usize)>,
}

/// A pointer on a shared branch. No point means the person is in the branch
/// with the pointer outside the canvas. The ordinary presence stays on Main.
#[derive(Clone, Debug, PartialEq)]
pub struct BranchCursor {
    pub branch: String,
    pub point: Option<(NodeId, f64, f64)>,
}

/// Presence beyond [`Presence`]: someone's cursor chat, or their spotlight. Ephemeral like presence
/// (never in the document or the log), latest per kind wins. Kinds a side doesn't know are
/// ignored: a server drops them, a client skips them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signal {
    /// [`Signal::CHAT`], [`Signal::SPOTLIGHT`], [`Signal::EMOTE`], [`Signal::HIGH_FIVE`], (client
    /// to server) [`Signal::NAME`] or (server to client) [`Signal::READY`].
    pub kind: String,
    /// Chat: the message (empty: closed). Spotlight: `"on"`, or empty when it stopped. Name: the
    /// new name. Emote: `"<kind> <page> <x> <y>"` (see [`Signal::emote`]). High-five: the client
    /// id of the person the hand is raised to, from the server followed by ` clap` when it met
    /// theirs in time (see [`Signal::high_five`], [`Signal::high_five_clap`]).
    pub text: String,
}

impl Signal {
    /// A shared branch id, optionally followed by page and coordinates. Empty on leaving.
    /// Older servers and clients ignore this kind rather than showing the point on Main.
    pub const BRANCH_CURSOR: &str = "branchCursor";

    pub fn branch_cursor(cursor: Option<&BranchCursor>) -> Signal {
        let text = cursor.map_or_else(String::new, |c| match c.point {
            Some((page, x, y)) => format!("{} {} {x} {y}", c.branch, page.0),
            None => c.branch.clone(),
        });
        Signal { kind: Self::BRANCH_CURSOR.into(), text }
    }

    /// Read a nonempty branch cursor. Only canonical branch ids and finite points are valid.
    pub fn branch_cursor_of(&self) -> Option<BranchCursor> {
        if self.kind != Self::BRANCH_CURSOR || self.text.len() > Self::MAX_BYTES {
            return None;
        }
        let mut parts = self.text.split(' ');
        let branch = parts.next().filter(|id| crate::server::valid_branch_id(id))?.to_string();
        let point = if let Some(page) = parts.next() {
            let mut number = || parts.next()?.parse::<f64>().ok().filter(|v| v.is_finite());
            Some((NodeId(page.parse().ok()?), number()?, number()?))
        } else {
            None
        };
        parts.next().is_none().then_some(BranchCursor { branch, point })
    }

    /// The message typed next to someone's pointer.
    pub const CHAT: &str = "chat";
    /// Someone asks everyone to follow their view.
    pub const SPOTLIGHT: &str = "spotlight";
    /// From the server, about the client itself, right after its welcome: signals may be sent.
    pub const READY: &str = "ready";
    /// To the server: the client was renamed. The server keeps the new name and tells everyone,
    /// the client too, with its [`ServerMsg::PeerJoined`] (it isn't passed on as a signal).
    pub const NAME: &str = "name";
    /// A short-lived reaction burst on a board, at a point of a page: passed on, never kept.
    pub const EMOTE: &str = "emote";
    /// A hand raised to another person's cursor; theirs raised back in time makes a high-five.
    /// Passed on, never kept.
    pub const HIGH_FIVE: &str = "highFive";
    /// From the server, about the client itself (with [`ready`](Self::ready)): it reads layer
    /// generation tokens ([`Prop::Guid`](crate::Prop::Guid)), so the client sends them in its
    /// changes. Until a server says so (an older one never does), the client leaves token
    /// properties out of what it sends, as the server leaves them out for peers that don't
    /// announce [`NODE_GUID`].
    pub const NODE_GUID: &str = "nodeGuid";
    /// From the server, about the client itself (with [`ready`](Self::ready)): it reads groups'
    /// repeats ([`Prop::Repeat`](crate::Prop::Repeat)), so the client sends them in its changes.
    /// Until a server says so (an older one never does), the client leaves repeat properties out
    /// of what it sends, and its app refuses repeat edits to the file.
    pub const REPEAT: &str = "repeat";
    /// The shortest time between two high-fives from one person (milliseconds): the server drops
    /// the ones that come sooner (on its clock), and a client doesn't send its own sooner. A client
    /// takes the server's spacing of others' high-fives as it is: they may arrive together.
    pub const HIGH_FIVE_GAP_MS: u64 = 1000;
    /// How long a raised hand waits for one raised back (milliseconds), on the server's clock: the
    /// server alone decides whether two hands met in time ([`Signal::high_five_clap`]), so a client
    /// that gets them late, or together, shows what everyone else does.
    pub const HIGH_FIVE_WAIT_MS: u64 = 4000;
    /// Longest emote kind (ASCII letters; the client knows which kinds it draws).
    pub const MAX_EMOTE_KIND: usize = 16;
    /// Longest name shown to others (characters).
    pub const MAX_NAME: usize = 64;
    /// Longest chat message (characters).
    pub const MAX_CHAT: usize = 100;
    /// Longest signal on the wire before it is cleaned (bytes of kind and text together).
    pub const MAX_BYTES: usize = 1024;

    pub fn chat(text: &str) -> Signal {
        Signal { kind: Signal::CHAT.into(), text: text.into() }
    }

    pub fn spotlight(on: bool) -> Signal {
        Signal { kind: Signal::SPOTLIGHT.into(), text: if on { "on".into() } else { String::new() } }
    }

    pub fn ready() -> Signal {
        Signal { kind: Signal::READY.into(), text: String::new() }
    }

    /// From the server, about the client itself, after its [`ready`](Self::ready): it takes and
    /// passes on signals of `kind` too ([`Signal::HIGH_FIVE`], [`Signal::NODE_GUID`] and
    /// [`Signal::REPEAT`] so far).
    /// Clients from before it drop a `ready` with a text, so they never take it for the plain one.
    pub fn ready_for(kind: &str) -> Signal {
        Signal { kind: Signal::READY.into(), text: kind.into() }
    }

    pub fn name(name: &str) -> Signal {
        Signal { kind: Signal::NAME.into(), text: name.into() }
    }

    /// A `kind` reaction at `(x, y)` on `page`.
    pub fn emote(kind: &str, page: NodeId, x: f64, y: f64) -> Signal {
        Signal { kind: Signal::EMOTE.into(), text: format!("{kind} {} {x} {y}", page.0) }
    }

    /// An emote's kind, page and point; `None` for anything else, a kind that isn't 1 to
    /// [`MAX_EMOTE_KIND`](Self::MAX_EMOTE_KIND) ASCII letters, or a point that isn't finite.
    pub fn emote_of(&self) -> Option<(&str, NodeId, f64, f64)> {
        if self.kind != Signal::EMOTE {
            return None;
        }
        let mut parts = self.text.split(' ');
        let kind = parts.next().filter(|k| (1..=Signal::MAX_EMOTE_KIND).contains(&k.len()) && k.bytes().all(|b| b.is_ascii_alphabetic()))?;
        let page = NodeId(parts.next()?.parse().ok()?);
        let mut num = || parts.next()?.parse::<f64>().ok().filter(|v| v.is_finite());
        let (x, y) = (num()?, num()?);
        parts.next().is_none().then_some((kind, page, x, y))
    }

    /// A hand raised to client `peer` (what a client sends, and what the server passes on while
    /// the hand waits for one raised back).
    pub fn high_five(peer: u32) -> Signal {
        Signal { kind: Signal::HIGH_FIVE.into(), text: peer.to_string() }
    }

    /// From the server: a hand raised to client `peer` that met the hand `peer` had raised to its
    /// sender within [`HIGH_FIVE_WAIT_MS`](Self::HIGH_FIVE_WAIT_MS) on the server's clock: the
    /// high-five. Clients play it as the server says, whenever it arrives.
    pub fn high_five_clap(peer: u32) -> Signal {
        Signal { kind: Signal::HIGH_FIVE.into(), text: format!("{peer} {}", Signal::CLAP) }
    }

    /// What marks a high-five the server found met in time.
    const CLAP: &str = "clap";

    /// The client a high-five is raised to, and whether the server found it met (`"<id>"` or
    /// `"<id> clap"`); `None` for anything else, or a text that isn't a client id (decimal digits
    /// only), with nothing else than `clap` after it.
    pub fn high_five_of(&self) -> Option<(u32, bool)> {
        if self.kind != Signal::HIGH_FIVE {
            return None;
        }
        let (id, clap) = match self.text.split_once(' ') {
            Some((id, Signal::CLAP)) => (id, true),
            Some(_) => return None,
            None => (self.text.as_str(), false),
        };
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        Some((id.parse().ok()?, clap))
    }

    /// A spotlight that is on.
    pub fn on(&self) -> bool {
        self.text == "on"
    }

    /// Untrusted input made safe to pass on or show: `None` for an unknown kind, a malformed
    /// spotlight, a blank name or anything oversized; a chat's control characters become spaces and
    /// it is cut to [`MAX_CHAT`](Self::MAX_CHAT) characters (an all-blank one is empty: closed); a
    /// name is trimmed, loses its control characters and is cut to [`MAX_NAME`](Self::MAX_NAME);
    /// an emote is written again from what [`emote_of`](Self::emote_of) reads (`None` if it reads
    /// nothing), and a high-five from what [`high_five_of`](Self::high_five_of) reads.
    pub fn clean(self) -> Option<Signal> {
        if self.kind.len() + self.text.len() > Signal::MAX_BYTES {
            return None;
        }
        match self.kind.as_str() {
            Signal::CHAT => {
                let text: String = self.text.chars().map(|c| if c.is_control() { ' ' } else { c }).take(Signal::MAX_CHAT).collect();
                Some(Signal::chat(if text.trim().is_empty() { "" } else { &text }))
            }
            Signal::BRANCH_CURSOR if self.text.is_empty() || self.branch_cursor_of().is_some() => Some(self),
            Signal::SPOTLIGHT if self.text.is_empty() || self.on() => Some(self),
            Signal::READY if self.text.is_empty() || [Signal::HIGH_FIVE, Signal::NODE_GUID, Signal::REPEAT].contains(&self.text.as_str()) => {
                Some(self)
            }
            Signal::EMOTE => self.emote_of().map(|(kind, page, x, y)| Signal::emote(kind, page, x, y)),
            Signal::HIGH_FIVE => self.high_five_of().map(|(peer, clap)| if clap { Signal::high_five_clap(peer) } else { Signal::high_five(peer) }),
            Signal::NAME => {
                let name = crate::clean_name(&self.text, Signal::MAX_NAME);
                (!name.is_empty()).then(|| Signal::name(&name))
            }
            _ => None,
        }
    }
}

/// A batch the server accepted: its sequence number, who sent it and their batch id.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Accepted {
    pub seq: u64,
    pub author: u32,
    pub batch_id: u64,
    pub changes: Vec<Change>,
}

/// What the server did with one client's batches: the last batch id it processed (accepted or
/// refused; 0: none) and the ids of the latest refused ones (at most [`MAX_REFUSED`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Processed {
    pub last_batch: u64,
    pub refused: Vec<u64>,
}

/// The most refused batch ids [`Processed`] remembers per client.
pub const MAX_REFUSED: usize = 1024;

impl Processed {
    /// Note batch `batch_id` as processed (`refused`: not accepted).
    pub fn note(&mut self, batch_id: u64, refused: bool) {
        self.last_batch = self.last_batch.max(batch_id);
        if refused {
            self.refused.push(batch_id);
            let over = self.refused.len().saturating_sub(MAX_REFUSED);
            self.refused.drain(..over);
        }
    }
}

/// How a [`ServerMsg::Welcome`] brings a client up to date.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CatchUp {
    /// The whole document ([`Replica::snapshot`](crate::Replica::snapshot)): a new participant,
    /// or one whose missed batches are no longer in the server's log.
    Snapshot(Vec<Change>),
    /// The batches a reconnecting client missed, in order.
    Delta(Vec<Accepted>),
    /// A [`Snapshot`](CatchUp::Snapshot) compressed ([`pack`]), for a client whose hello announced
    /// [`PACKED`]: a document's changes shrink several times over. The client reads it with
    /// [`unpack`] before anything else sees the welcome.
    Packed(Vec<u8>),
    /// A direct compressed mirror-delta & vector-deduplicated snapshot
    /// ([`crate::delta_snapshot`]), for a client whose hello announced [`DELTA_SNAPSHOT`].
    /// Appended last so earlier postcard discriminants remain unchanged.
    DeltaSnapshot(Vec<u8>),
    /// For a client whose hello announced [`IMAGE_CACHE`]: the document as `base` (a
    /// [`Snapshot`](CatchUp::Snapshot), [`Packed`](CatchUp::Packed) or
    /// [`DeltaSnapshot`](CatchUp::DeltaSnapshot)) without the content-addressed images listed in
    /// `images`. The client's transport fills in their bytes ([`ImageRef::bytes`]) from its cache
    /// or with [`ClientMsg::Images`] before the sync client opens the document. Appended last.
    Lean {
        #[serde(deserialize_with = "whole_document")]
        base: Box<CatchUp>,
        images: Vec<ImageRef>,
    },
}

/// A [`CatchUp::Lean`]'s `base` as it is read: the same variants in the same order (so the same
/// bytes), but a lean one inside is refused before anything in it is read, so a server can't nest
/// them until reading overflows the stack.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum WholeDocument {
    Snapshot(Vec<Change>),
    Delta(Vec<Accepted>),
    Packed(Vec<u8>),
    DeltaSnapshot(Vec<u8>),
    Lean(NotInLean),
}

/// What a [`CatchUp::Lean`] inside a lean one would be read as: never anything.
enum NotInLean {}

impl<'de> Deserialize<'de> for NotInLean {
    fn deserialize<D: serde::Deserializer<'de>>(_: D) -> Result<Self, D::Error> {
        Err(serde::de::Error::custom("a lean welcome inside a lean welcome"))
    }
}

fn whole_document<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Box<CatchUp>, D::Error> {
    Ok(Box::new(match WholeDocument::deserialize(d)? {
        WholeDocument::Snapshot(c) => CatchUp::Snapshot(c),
        WholeDocument::Delta(a) => CatchUp::Delta(a),
        WholeDocument::Packed(p) => CatchUp::Packed(p),
        WholeDocument::DeltaSnapshot(d) => CatchUp::DeltaSnapshot(d),
        WholeDocument::Lean(never) => match never {},
    }))
}

/// An image a [`CatchUp::Lean`] left out of the document: its key (the lowercase sha256 of its
/// bytes), its size and how many bytes it has.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageRef {
    pub key: String,
    pub width: u32,
    pub height: u32,
    pub len: u64,
    /// The bytes, filled in on the client by its transport (from its cache, or the server's
    /// [`ServerMsg::Images`]) once they hash to `key`. Never on the wire: what a server sends
    /// can't fill it in.
    #[serde(skip)]
    pub bytes: Option<Arc<Vec<u8>>>,
}

/// What the images a [`CatchUp::Lean`] left out take in the document once they are filled in
/// again, counted as a delta snapshot's reader counts the images it carries: their keys and their
/// bytes, by the lengths the welcome gives. The document and its images share the limits a whole
/// welcome has, so this is room the lean welcome's own document doesn't have.
pub fn left_out_bytes(images: &[ImageRef]) -> usize {
    images.iter().fold(0usize, |sum, img| sum.saturating_add(img.key.len()).saturating_add(usize::try_from(img.len).unwrap_or(usize::MAX)))
}

/// An image's bytes, sent on request ([`ServerMsg::Images`]).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageBytes {
    pub key: String,
    pub width: u32,
    pub height: u32,
    pub bytes: Arc<Vec<u8>>,
}

impl std::fmt::Debug for ImageBytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImageBytes")
            .field("key", &self.key)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("bytes", &self.bytes.len())
            .finish()
    }
}

/// Opens a connection that manages a server's files (instead of [`Hello`]): the server's admin
/// key. Answered with [`AdminReply::Ready`] or `Refused`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Manage {
    pub protocol: u32,
    pub key: String,
    pub client_version: String,
}

/// A request on a managing connection; each gets one [`AdminReply`], in order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Admin {
    /// Keep a document as a new file: its name and its snapshot
    /// ([`Replica::snapshot`](crate::Replica::snapshot)). The reply has a new edit link and a new
    /// view link for it.
    Publish { name: String, snapshot: Vec<Change> },
    /// The files kept.
    Files,
    /// A file's links (without their tokens).
    Links { file: String },
    /// A new link to a file.
    CreateLink { file: String, access: Access, label: String },
    /// Revoke a link: it no longer joins, and whoever joined with it is disconnected.
    Revoke { file: String, link: String },
    /// Remove a file and its links (whoever is in it is disconnected).
    Remove { file: String },
    /// Rename a file on the server (its listing; the document inside keeps its own name).
    Rename { file: String, name: String },
    /// The files kept, with what the operator moderates by ([`AdminReply::Listing`]).
    Listing,
    /// The reports people sent about files.
    Reports,
    /// Refuse connections from an address (an IPv6 address: its /64), and disconnect them.
    Block { ip: String },
    /// Accept an address again.
    Unblock { ip: String },
    /// The blocked addresses.
    Blocked,
    /// A join code for the link of `file` whose token this is (the token proves the link and lets
    /// the server give it to whoever types the code): [`AdminReply::Code`]. A link has one code:
    /// asking again replaces it. Servers older than join codes can't read this request.
    Code { file: String, token: String },
    /// On an open hosting connection (no file named in its opening): what became of the files
    /// these `(file id, owner token)` pairs own, at most [`MAX_OWNED`] of them:
    /// [`AdminReply::Owned`]. Servers older than this request can't read it.
    Owned { files: Vec<(String, String)> },
    /// Remove client `client` from `file`'s session: they are disconnected and their address
    /// can't join the file again while its session lasts. With the server key, or on an open
    /// hosting connection with `file`'s owner token. Servers older than this request can't read it.
    RemovePeer { file: String, client: u32 },
    /// On an open hosting connection, or with the server key: the files shared from this server now
    /// (a link of theirs has a join code), when its operator turned on the team list:
    /// [`AdminReply::Team`]; they are joined with [`ResolveTeam`]. Servers older than this request
    /// can't read it.
    Team,
    /// [`CreateLink`](Self::CreateLink) for a link that stops opening at `expires` (seconds since
    /// 1970, UTC; it must be later than now). Servers older than this request can't read it.
    CreateExpiringLink { file: String, access: Access, label: String, expires: u64 },
    /// On an open hosting connection, or with the server key: where the server's browser build is
    /// served ([`AdminReply::Web`]), the page an embed code points at. Servers older than this
    /// request can't read it.
    Web,
}

impl Admin {
    /// The request for a new link of `access` to `file` that stops opening at `expires` (seconds
    /// since 1970, UTC; `None`: never, sent as a [`CreateLink`](Self::CreateLink) any server reads).
    pub fn create_link(file: &str, access: Access, label: String, expires: Option<u64>) -> Admin {
        let file = file.to_string();
        match expires {
            Some(expires) => Admin::CreateExpiringLink { file, access, label, expires },
            None => Admin::CreateLink { file, access, label },
        }
    }
}

/// The most files an [`AdminReply::Team`] lists (the most recently changed ones).
pub const MAX_TEAM: usize = 500;

/// A file of a server's team list ([`AdminReply::Team`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TeamFile {
    pub file: FileInfo,
    /// What its team link lets people do.
    pub access: Access,
}

/// The most files one [`Admin::Owned`] asks about.
pub const MAX_OWNED: usize = 200;

/// Most other people a client keeps track of in one session (their names, presence and chat).
/// A server holds far fewer (256 by default, a larger `max_people` lowered to this): past it, someone new is
/// left out, so a hostile server can't grow a client's memory without bound.
pub const MAX_PEERS: usize = 4_096;

/// A file its owner asked about ([`Admin::Owned`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnedFile {
    /// Its name on the server.
    pub name: String,
    /// The ids of its share links (the owner's own and the ones made for others).
    pub links: Vec<String>,
    /// When it is deleted if nobody opens it (seconds since 1970).
    pub expires: Option<u64>,
}

/// A file a server keeps.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FileInfo {
    /// Its id (in links: `file=<id>`).
    pub id: String,
    pub name: String,
    /// Seconds since 1970 (UTC).
    pub created: u64,
    pub updated: u64,
    /// The sequence number of its last accepted batch.
    pub seq: u64,
    /// Bytes on disk.
    pub bytes: u64,
    /// People in it now.
    pub people: u32,
}

/// A share link (the server keeps only a hash of its token).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LinkInfo {
    /// Its id (to revoke it by; not a secret).
    pub id: String,
    pub file: String,
    pub access: Access,
    pub label: String,
    /// Seconds since 1970 (UTC).
    pub created: u64,
    /// When it stops opening (seconds since 1970, UTC); `None`: never. Only the `…WithExpiry`
    /// replies carry it ([`LINK_EXPIRY`]); the others encode a link without it ([`plain_link`]).
    #[serde(default)]
    pub expires: Option<u64>,
}

/// A [`LinkInfo`] as the replies from before [`LINK_EXPIRY`] encode it: without its expiry, so an
/// older client's postcard decoder reads exactly what it expects (a link read so has none).
mod plain_link {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use super::{Access, LinkInfo, NewLink};

    #[derive(Serialize, Deserialize)]
    struct Plain {
        id: String,
        file: String,
        access: Access,
        label: String,
        created: u64,
    }

    impl From<&LinkInfo> for Plain {
        fn from(l: &LinkInfo) -> Self {
            Plain { id: l.id.clone(), file: l.file.clone(), access: l.access, label: l.label.clone(), created: l.created }
        }
    }

    impl From<Plain> for LinkInfo {
        fn from(Plain { id, file, access, label, created }: Plain) -> Self {
            LinkInfo { id, file, access, label, created, expires: None }
        }
    }

    /// A list of links.
    pub mod list {
        use super::{Deserialize, Deserializer, LinkInfo, Plain, Serializer};

        pub fn serialize<S: Serializer>(list: &[LinkInfo], s: S) -> Result<S::Ok, S::Error> {
            s.collect_seq(list.iter().map(Plain::from))
        }

        pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<LinkInfo>, D::Error> {
            Vec::<Plain>::deserialize(d).map(|list| list.into_iter().map(LinkInfo::from).collect())
        }
    }

    /// A new link with its token.
    pub mod new {
        use super::{Deserialize, Deserializer, NewLink, Plain, Serialize, Serializer};

        #[derive(Serialize, Deserialize)]
        struct PlainNew {
            link: Plain,
            token: String,
        }

        pub fn serialize<S: Serializer>(l: &NewLink, s: S) -> Result<S::Ok, S::Error> {
            PlainNew { link: Plain::from(&l.link), token: l.token.clone() }.serialize(s)
        }

        pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<NewLink, D::Error> {
            PlainNew::deserialize(d).map(|PlainNew { link, token }| NewLink { link: link.into(), token })
        }
    }
}

/// A link just made, with its token: shown this once.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct NewLink {
    pub link: LinkInfo,
    pub token: String,
}

impl std::fmt::Debug for NewLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewLink").field("link", &self.link).field("token", &"<redacted>").finish()
    }
}

impl AdminReply {
    /// This reply as a managing client can read it ([`Access::for_reader`]).
    pub fn for_reader(mut self, reads_comments: bool) -> AdminReply {
        match &mut self {
            AdminReply::Links(links) => links.iter_mut().for_each(|l| l.access = l.access.for_reader(reads_comments)),
            AdminReply::Link(l) => l.link.access = l.link.access.for_reader(reads_comments),
            AdminReply::Team { files, .. } => files.iter_mut().for_each(|f| f.access = f.access.for_reader(reads_comments)),
            _ => {}
        }
        self
    }

    /// This reply as a client that announces [`LINK_EXPIRY`] (`reads_expiry`) is sent it: with the
    /// links' expiry ([`LinksWithExpiry`](Self::LinksWithExpiry), [`LinkWithExpiry`](Self::LinkWithExpiry)).
    pub fn with_expiry(self, reads_expiry: bool) -> AdminReply {
        match self {
            AdminReply::Links(links) if reads_expiry => AdminReply::LinksWithExpiry(links),
            AdminReply::Link(l) if reads_expiry => AdminReply::LinkWithExpiry(l),
            other => other,
        }
    }

    /// This reply as the client reads it: a `…WithExpiry` reply as the plain one, the expiry kept.
    pub fn read(self) -> AdminReply {
        match self {
            AdminReply::LinksWithExpiry(links) => AdminReply::Links(links),
            AdminReply::LinkWithExpiry(l) => AdminReply::Link(l),
            AdminReply::ReadyGuid | AdminReply::ReadyWith(_) => AdminReply::Ready,
            other => other,
        }
    }
}

/// The answer to an [`Admin`] request (the first one on a connection answers [`Manage`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AdminReply {
    /// The key is right: requests may follow.
    Ready,
    Published {
        file: FileInfo,
        #[serde(with = "plain_link::new")]
        edit: NewLink,
        #[serde(with = "plain_link::new")]
        view: NewLink,
    },
    Files(Vec<FileInfo>),
    Links(#[serde(with = "plain_link::list")] Vec<LinkInfo>),
    Link(#[serde(with = "plain_link::new")] NewLink),
    /// Done (a revoke or a removal).
    Done,
    /// The request couldn't be done (the connection stays open).
    Failed {
        reason: String,
    },
    /// A file published on an open hosting connection: its first two links and its owner token
    /// (tokens shown once), and when it is deleted if nobody opens it (seconds since 1970).
    Hosted {
        file: FileInfo,
        #[serde(with = "plain_link::new")]
        edit: NewLink,
        #[serde(with = "plain_link::new")]
        view: NewLink,
        owner: String,
        expires: Option<u64>,
    },
    Listing(Vec<FileRow>),
    Reports(Vec<ReportInfo>),
    Blocked(Vec<String>),
    /// A link's new join code (shown this once; the server keeps only a hash).
    Code {
        code: String,
    },
    /// The answer to [`Admin::Owned`], one per pair asked about, in order. `None`: no file of that
    /// id is managed by that token here (removed, expired, or never there).
    Owned(Vec<Option<OwnedFile>>),
    /// The answer to [`Admin::Team`]: where the server's browser build is served (`web`, empty when
    /// the operator didn't say) and the files shared now, most recently changed first.
    Team {
        web: String,
        files: Vec<TeamFile>,
    },
    // Newer, appended so the earlier postcard discriminants stay as they are.
    /// [`Links`](Self::Links) with each link's expiry, sent only to clients that announce
    /// [`LINK_EXPIRY`] ([`with_expiry`](Self::with_expiry); [`read`](Self::read) turns it back).
    LinksWithExpiry(Vec<LinkInfo>),
    /// [`Link`](Self::Link) with its expiry, likewise.
    LinkWithExpiry(NewLink),
    /// The answer to [`Admin::Web`]: where the server's browser build is served (empty when the
    /// operator didn't say).
    Web {
        web: String,
    },
    /// Like [`Ready`](Self::Ready), and the server reads layer tokens (`node-guid`): sent only to
    /// clients that announce [`NODE_GUID`], so a publish upload from one may carry token
    /// properties (an older client never triggers it, and an older server answers plain `Ready`).
    ReadyGuid,
    /// Like [`Ready`](Self::Ready), with the words of what the server reads beyond the protocol
    /// ([`ServerReads::words`]): sent only to clients that announce [`REPEAT`], so a publish upload
    /// from one carries what the server reads (an older server answers `Ready` or `ReadyGuid`).
    ReadyWith(Vec<String>),
}

/// A file with what its operator moderates by.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FileRow {
    pub info: FileInfo,
    /// When someone last opened it (seconds since 1970; 0: never since it was published).
    pub opened: u64,
    /// When it is deleted if nobody opens it (files published without the server key).
    pub expires: Option<u64>,
    /// Published without the server key (it has an owner token), from this address.
    pub open: bool,
    pub ip: String,
    /// Reports kept about it.
    pub reports: u32,
}

/// A report someone in a file sent its server's operator.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReportInfo {
    /// Seconds since 1970.
    pub at: u64,
    pub file: String,
    /// The file's name then.
    pub name: String,
    /// The link the reporter joined with, and their address.
    pub link: String,
    pub ip: String,
    pub reason: String,
}

/// Opens a connection to a server's open hosting (instead of [`Hello`]): anyone may ask about the
/// server and, when it is open to the public, publish a file without the server key; with a file's
/// owner token (`file` and `owner` set) the connection also manages that file. Answered with
/// [`ServerMsg::Hosting`] or `Refused`; requests are [`Admin`] messages, each answered with one
/// [`AdminReply`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OpenHosting {
    pub protocol: u32,
    pub client_version: String,
    pub file: String,
    pub owner: String,
}

/// Asks a server which file a join code opens (the first message on a connection, instead of
/// [`Hello`]). Answered with [`ServerMsg::Resolved`], then the connection closes; a wrong code, too
/// many wrong ones from an address, or a server that hosts no files is `Refused`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Resolve {
    pub protocol: u32,
    pub client_version: String,
    /// The code's symbols ([`crate::code::normalize`]d).
    pub code: String,
}

/// Asks a server for the link of a file on its team list (the first message on a connection,
/// instead of [`Hello`]). Answered with [`ServerMsg::Resolved`], then the connection closes; a
/// server without a team list, or a file that isn't shared now, is `Refused`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResolveTeam {
    pub protocol: u32,
    pub client_version: String,
    /// The file's id.
    pub file: String,
}

/// What a server says about its hosting: whether anyone may publish, who runs it and its terms,
/// how long files published without the key are kept unopened, and the largest file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostInfo {
    /// Anyone may publish without the server key.
    pub open: bool,
    /// How to reach the operator (an email address or a web page), and the terms of use (a URL).
    pub operator: String,
    pub terms: String,
    /// Files published without the key are deleted after this many seconds unopened (0: kept).
    pub idle_secs: u64,
    pub max_file_mb: u64,
    /// This file's expiry (seconds since 1970), when it is one that expires.
    pub expires: Option<u64>,
}

/// Opens a connection that uses a file's team library (instead of [`Hello`]), with one of the
/// file's share links. Answered with [`LibraryReply::Ready`] or `Refused`.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct OpenLibrary {
    pub protocol: u32,
    pub file: String,
    pub token: String,
    pub client_version: String,
}

impl std::fmt::Debug for OpenLibrary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenLibrary")
            .field("protocol", &self.protocol)
            .field("file", &self.file)
            .field("token", &"<redacted>")
            .field("client_version", &self.client_version)
            .finish()
    }
}

/// How one file uses a library, as its app reports it: the file's name and its instances of each
/// library component (by the component's id in the library).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub file: String,
    pub components: Vec<(NodeId, u32)>,
}

/// Most styles and most variables of one library one file reports using.
pub const MAX_ASSET_USAGE: usize = 250;

/// How many layers of one file use each of a library's styles and variables, as its app reports
/// them: the file's name and the counts (by their ids in the library).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetUsage {
    pub file: String,
    pub styles: Vec<(String, u32)>,
    pub variables: Vec<(String, u32)>,
}

/// How many times one file has inserted and detached a library's styles and variables, as its app
/// reports them: its name and its totals of each (by their ids in the library).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetActions {
    pub file: String,
    pub inserted: Vec<(String, u32)>,
    pub detached: Vec<(String, u32)>,
}

/// A file's last usage report, with when it came (seconds since 1970, UTC).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileUsage {
    pub usage: Usage,
    pub updated: u64,
}

/// How many instances of each library component one file has detached, as its app reports it:
/// the file's name and the counts (by the component's id in the library), each file's own total.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Detached {
    pub file: String,
    pub components: Vec<(NodeId, u32)>,
}

/// A file's last report of its detaches, with when it came (seconds since 1970, UTC).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileDetached {
    pub detached: Detached,
    pub updated: u64,
}

/// What happened to one library component in one week (the week starting `week`, seconds since
/// 1970 UTC, a Monday at 00:00), over every file that reported it: instances inserted (placed,
/// pasted or duplicated) and detached, counted when the server first heard of them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeekActions<K = NodeId> {
    pub week: u64,
    pub component: K,
    pub insertions: u32,
    pub detachments: u32,
}

/// A request on a library connection; each gets one [`LibraryReply`], in order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LibraryReq {
    /// The file's library, unless the server's version is `have`; `usage` reports how the asking
    /// file uses it.
    Fetch { have: Option<u64>, usage: Option<Usage> },
    /// Keep `archive` (a `.figcraft` archive holding the published library) as the file's library.
    /// Needs an edit link; the library must be the one kept (same id) at a newer version.
    Publish { archive: Vec<u8> },
    /// The usage reports of the files that use the library.
    Usage,
    // Variants below are newer: a server from before them can't read them (it refuses the
    // request), and the ones above keep their encoding.
    /// How the asking file has detached the library's components (answered with
    /// [`LibraryReply::Noted`]).
    ReportDetached(Detached),
    /// The detach reports of the files that use the library.
    Detached,
    /// How many instances of each library component the asking file has inserted (a
    /// [`Detached`]-shaped report of its totals; answered with [`LibraryReply::Noted`]).
    ReportInserted(Detached),
    /// The library's components' insertions and detachments week by week (answered with
    /// [`LibraryReply::Actions`]).
    Actions,
    /// How many layers of the asking file use the library's styles and variables (answered with
    /// [`LibraryReply::Noted`]).
    ReportAssets(AssetUsage),
    /// The style and variable reports of the files that use the library.
    Assets,
    /// How many times the asking file has inserted and detached the library's styles and variables
    /// (answered with [`LibraryReply::Noted`]).
    ReportAssetActions(AssetActions),
    /// The library's styles' and variables' insertions and detachments week by week (answered with
    /// [`LibraryReply::AssetActions`]).
    AssetActions,
}

/// The answer to a [`LibraryReq`] (the first one on a connection answers [`OpenLibrary`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LibraryReply {
    /// The link is right: requests may follow, with this access.
    Ready {
        access: Access,
    },
    /// The library (a `.figcraft` archive holding it) at `version`.
    Library {
        version: u64,
        archive: Vec<u8>,
    },
    /// The server's version is the one asked about.
    Unchanged {
        version: u64,
    },
    /// The file has no library on the server.
    Empty,
    Published {
        version: u64,
    },
    Usage(Vec<FileUsage>),
    /// The request couldn't be done (the connection stays open).
    Failed {
        reason: String,
    },
    // Newer replies, only ever sent to the newer requests above.
    /// A report was kept.
    Noted,
    Detached(Vec<FileDetached>),
    Actions(Vec<WeekActions>),
    Assets(Vec<AssetUsage>),
    AssetActions(Vec<WeekActions<String>>),
}

/// Opens a connection to a server's plugin directory (instead of [`Hello`]). Anyone who can reach
/// the server may list and fetch plugins; with the server's key (`key` not empty) the connection
/// may also publish and unpublish them. Answered with [`PluginReply::Ready`] or `Refused`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OpenPlugins {
    pub protocol: u32,
    /// The server's key, or empty to only browse.
    pub key: String,
    pub client_version: String,
}

/// A plugin a directory keeps: what its manifest says (the author as they typed it) and the bundle
/// that holds it (its size and SHA-256, which a download must match).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginEntry {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub author: String,
    /// The plugin API it was written for.
    pub api: u32,
    /// The permissions it asks for: `read` or `write` access to the document, and the commands
    /// it may call (empty: any its access allows).
    pub access: String,
    pub commands: Vec<String>,
    /// It draws a widget.
    pub widget: bool,
    /// The bundle's size in bytes and its SHA-256 (hex).
    pub bytes: u64,
    pub sha256: String,
    /// When it was published (seconds since 1970, UTC).
    pub published: u64,
    /// In listings: every version the directory keeps of it, newest first.
    pub versions: Vec<String>,
    /// The hosts it reads from the web (its manifest's `permissions.network`), empty when it
    /// doesn't. Only the `…WithHosts` replies carry them: the older ones leave them out, as
    /// servers and clients before [`PLUGIN_HOSTS`] encode an entry.
    pub hosts: Vec<String>,
    /// The team libraries it may enable (its manifest's `permissions.teamLibraries`, read as the
    /// server and file each names, never a link's token), empty when it enables none. Only the
    /// `…WithTeamLibraries` replies carry them: the older ones leave them out, as servers and
    /// clients before [`PLUGIN_TEAM_LIBRARIES`] encode an entry.
    #[serde(rename = "teamLibraries")]
    pub team_libraries: Vec<crate::address::TeamLibrary>,
    /// In listings from a server that keeps ratings: its ratings (`None` from an older server).
    /// Never encoded with the entry: [`PluginReply::ListWithRatings`] carries it beside it.
    #[serde(skip)]
    pub rating: Option<PluginRating>,
    /// How many times the plugin (any of its versions) was downloaded to be installed or updated:
    /// at most once a day from one address. `None` when the server doesn't say (an older server
    /// counts nothing). Never encoded with the entry: the `…WithInstalls` replies carry it beside
    /// it (see [`PLUGIN_INSTALLS`]).
    #[serde(skip)]
    pub installs: Option<u64>,
}

/// A plugin's ratings in a directory: how many raters rated it and their stars together (each
/// rated 1–5).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginRating {
    pub count: u64,
    pub stars: u64,
}

impl PluginRating {
    /// The average stars, when someone rated it.
    pub fn average(&self) -> Option<f64> {
        (self.count > 0).then_some(self.stars as f64 / self.count as f64)
    }
}

/// A serde adapter (`serde(with)`) that encodes a [`PluginEntry`] as an older plugin reply does:
/// with the fields listed, in [`PluginEntry`]'s order, and none after them, so an older peer's
/// postcard decoder reads exactly what it expects. What it leaves out decodes empty.
macro_rules! older_entry {
    ($(#[$doc:meta])* $module:ident { $($field:ident: $ty:ty),* $(,)? }) => {
        $(#[$doc])*
        mod $module {
            use serde::{Deserialize, Deserializer, Serialize, Serializer};

            use super::PluginEntry;

            #[derive(Default, Serialize, Deserialize)]
            #[serde(default)]
            struct Entry {
                $($field: $ty,)*
            }

            impl From<&PluginEntry> for Entry {
                fn from(e: &PluginEntry) -> Self {
                    Entry { $($field: e.$field.clone(),)* }
                }
            }

            impl From<Entry> for PluginEntry {
                fn from(e: Entry) -> Self {
                    PluginEntry { $($field: e.$field,)* ..PluginEntry::default() }
                }
            }

            pub fn serialize<S: Serializer>(e: &PluginEntry, s: S) -> Result<S::Ok, S::Error> {
                Entry::from(e).serialize(s)
            }

            pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<PluginEntry, D::Error> {
                Entry::deserialize(d).map(PluginEntry::from)
            }

            /// A list of them.
            pub mod list {
                use serde::{Deserialize, Deserializer, Serializer};

                use super::{Entry, PluginEntry};

                pub fn serialize<S: Serializer>(list: &[PluginEntry], s: S) -> Result<S::Ok, S::Error> {
                    s.collect_seq(list.iter().map(Entry::from))
                }

                pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<PluginEntry>, D::Error> {
                    Vec::<Entry>::deserialize(d).map(|list| list.into_iter().map(PluginEntry::from).collect())
                }
            }
        }
    };
}

older_entry!(
    /// An entry as the `…WithHosts` plugin replies encode it: with [`PluginEntry::hosts`] but without
    /// [`PluginEntry::team_libraries`].
    entry_without_team_libraries {
        id: String,
        name: String,
        version: String,
        description: String,
        author: String,
        api: u32,
        access: String,
        commands: Vec<String>,
        widget: bool,
        bytes: u64,
        sha256: String,
        published: u64,
        versions: Vec<String>,
        hosts: Vec<String>,
    }
);

older_entry!(
    /// An entry as the older plugin replies encode it: without [`PluginEntry::hosts`].
    entry_without_hosts {
        id: String,
        name: String,
        version: String,
        description: String,
        author: String,
        api: u32,
        access: String,
        commands: Vec<String>,
        widget: bool,
        bytes: u64,
        sha256: String,
        published: u64,
        versions: Vec<String>,
    }
);

/// A request on a plugin directory connection; each gets one [`PluginReply`], in order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PluginReq {
    /// The latest version of each plugin whose id, name, description or author contains `query`
    /// (any case; empty: all).
    List { query: String },
    /// A plugin's bundle: version `version`, or its latest.
    Fetch { id: String, version: Option<String> },
    /// Keep a bundle (`figcraft_plugin::bundle`) as a new version of its plugin. Needs the key.
    Publish { bundle: Vec<u8> },
    /// Remove version `version` of a plugin, or all of them. Needs the key.
    Unpublish { id: String, version: Option<String> },
    // Newer, appended so the earlier postcard discriminants stay as they are.
    /// [`Publish`](Self::Publish) a bundle whose plugin reads from the web. Sent only to a server
    /// that opened with [`PluginReply::ReadyWithHosts`], which lists the plugin with its hosts; a
    /// client answers itself [`NO_PLUGIN_HOSTS`] otherwise. Needs the key.
    PublishWithHosts { bundle: Vec<u8> },
    /// [`Publish`](Self::Publish) a bundle whose plugin enables team libraries (and may read from
    /// the web). Sent only to a server that opened with [`PluginReply::ReadyWithTeamLibraries`],
    /// which lists the plugin with its team libraries and hosts; a client answers itself
    /// [`NO_PLUGIN_TEAM_LIBRARIES`] otherwise. Needs the key.
    PublishWithTeamLibraries { bundle: Vec<u8> },
    /// Rate plugin `id` 1–5 `stars` as `rater` (a random id the app keeps; a later rating from it
    /// replaces its earlier one). Sent only to a server that opened with
    /// [`PluginReply::ReadyWithRatings`]; a client answers itself [`NO_PLUGIN_RATINGS`] otherwise.
    Rate { id: String, rater: String, stars: u8 },
    /// Forget every rating of plugin `id` (moderation). Needs the key; sent as [`Rate`](Self::Rate).
    ClearRatings { id: String },
    /// The bundle of plugin `id` the server sent last on this connection has arrived in full: a
    /// completed download, which counts as an install ([`PluginEntry::installs`]) once the server
    /// has also written it all out. Sent only after a [`PluginReply::BundleWithInstalls`];
    /// answered with [`PluginReply::Noted`], when it is counted.
    Received { id: String },
}

impl PluginReq {
    /// The request needs a server that keeps ratings ([`PLUGIN_RATINGS`]).
    pub fn needs_ratings(&self) -> bool {
        matches!(self, PluginReq::Rate { .. } | PluginReq::ClearRatings { .. })
    }

    /// Why this request isn't sent to a directory that lists `lists` of an entry, if it isn't: a
    /// publish whose plugin it couldn't show as it is, or a rating for a directory that keeps none
    /// (the client answers it itself).
    pub fn unshown_by(&self, lists: PluginReads) -> Option<&'static str> {
        match self {
            PluginReq::PublishWithHosts { .. } if lists < PluginReads::Hosts => Some(NO_PLUGIN_HOSTS),
            PluginReq::PublishWithTeamLibraries { .. } if lists < PluginReads::TeamLibraries => Some(NO_PLUGIN_TEAM_LIBRARIES),
            _ if self.needs_ratings() && lists < PluginReads::Ratings => Some(NO_PLUGIN_RATINGS),
            _ => None,
        }
    }
}

/// The answer to a [`PluginReq`] (the first one on a connection answers [`OpenPlugins`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PluginReply {
    /// Requests may follow; `publisher`: the key was given, so publishing is allowed.
    Ready {
        publisher: bool,
    },
    /// The entries, without their hosts (see [`PluginEntry::hosts`]).
    List(#[serde(with = "entry_without_hosts::list")] Vec<PluginEntry>),
    /// A plugin's entry and its bundle's bytes (their SHA-256 is the entry's).
    Bundle {
        #[serde(with = "entry_without_hosts")]
        entry: PluginEntry,
        bundle: Vec<u8>,
    },
    Published(#[serde(with = "entry_without_hosts")] PluginEntry),
    /// Unpublished: the versions removed.
    Removed(Vec<String>),
    /// The request couldn't be done (the connection stays open).
    Failed {
        reason: String,
    },
    // Newer, sent only to clients announcing [`PLUGIN_HOSTS`] (see [`PluginReply::for_client`]):
    // the replies above with each entry's hosts.
    /// [`Ready`](Self::Ready), from a server that lists the hosts plugins read from the web.
    ReadyWithHosts {
        publisher: bool,
    },
    ListWithHosts(#[serde(with = "entry_without_team_libraries::list")] Vec<PluginEntry>),
    BundleWithHosts {
        #[serde(with = "entry_without_team_libraries")]
        entry: PluginEntry,
        bundle: Vec<u8>,
    },
    PublishedWithHosts(#[serde(with = "entry_without_team_libraries")] PluginEntry),
    // Newer still, sent only to clients announcing [`PLUGIN_TEAM_LIBRARIES`]: the replies above
    // with each entry's hosts and team libraries.
    /// [`Ready`](Self::Ready), from a server that lists the hosts and the team libraries of plugins.
    ReadyWithTeamLibraries {
        publisher: bool,
    },
    ListWithTeamLibraries(Vec<PluginEntry>),
    BundleWithTeamLibraries {
        entry: PluginEntry,
        bundle: Vec<u8>,
    },
    PublishedWithTeamLibraries(PluginEntry),
    // Newer, sent only to clients announcing [`PLUGIN_RATINGS`] (see [`PluginReply::for_client`]).
    /// [`ReadyWithTeamLibraries`](Self::ReadyWithTeamLibraries), from a server that keeps ratings too.
    ReadyWithRatings {
        publisher: bool,
    },
    /// [`ListWithTeamLibraries`](Self::ListWithTeamLibraries) with each plugin's ratings.
    ListWithRatings(Vec<(PluginEntry, PluginRating)>),
    /// Rated: the plugin's ratings now.
    Rated(PluginRating),
    /// The ratings cleared: how many there were.
    RatingsCleared(u64),
    // Newer, sent only to clients announcing [`PLUGIN_INSTALLS`] (see [`PluginReply::for_client`]).
    /// [`ListWithRatings`](Self::ListWithRatings) with each plugin's install count.
    ListWithInstalls(Vec<(PluginEntry, PluginRating, u64)>),
    /// [`BundleWithTeamLibraries`](Self::BundleWithTeamLibraries) with the plugin's install count
    /// as it will be with this download; the client says when it has it all
    /// ([`PluginReq::Received`]), and [`Noted`](Self::Noted) gives the count then.
    BundleWithInstalls {
        entry: PluginEntry,
        installs: u64,
        bundle: Vec<u8>,
    },
    /// The answer to [`PluginReq::Received`]: the plugin's install count once the download is
    /// counted (`None`: the claim matched no bundle sent).
    Noted {
        installs: Option<u64>,
    },
}

impl PluginReply {
    /// The reply as a server sends it to a client that reads `reads` of an entry: the older
    /// replies leave out what that client can't read (the ratings and install counts too). A
    /// bundle whose entry has its install count ([`PluginEntry::installs`]) goes to a client that
    /// reads counts as [`BundleWithInstalls`](Self::BundleWithInstalls).
    pub fn for_client(self, reads: PluginReads) -> Self {
        let publisher = match self {
            PluginReply::Ready { publisher }
            | PluginReply::ReadyWithHosts { publisher }
            | PluginReply::ReadyWithTeamLibraries { publisher }
            | PluginReply::ReadyWithRatings { publisher } => Some(publisher),
            _ => None,
        };
        let reply = match self.plain() {
            PluginReply::ListWithInstalls(counted) if reads < PluginReads::Installs => {
                PluginReply::ListWithRatings(counted.into_iter().map(|(e, r, _)| (e, r)).collect())
            }
            other => other,
        };
        let reply = match reply {
            PluginReply::ListWithRatings(rated) if reads < PluginReads::Ratings => PluginReply::List(rated.into_iter().map(|(e, _)| e).collect()),
            other => other,
        };
        match (reads, publisher, reply) {
            (PluginReads::Plain, Some(publisher), _) => PluginReply::Ready { publisher },
            (PluginReads::Hosts, Some(publisher), _) => PluginReply::ReadyWithHosts { publisher },
            (PluginReads::TeamLibraries, Some(publisher), _) => PluginReply::ReadyWithTeamLibraries { publisher },
            // A client that reads counts finds them in the listings and bundles themselves.
            (PluginReads::Ratings | PluginReads::Installs, Some(publisher), _) => PluginReply::ReadyWithRatings { publisher },
            (PluginReads::Installs, None, PluginReply::Bundle { entry: entry @ PluginEntry { installs: Some(installs), .. }, bundle }) => {
                PluginReply::BundleWithInstalls { entry, installs, bundle }
            }
            (PluginReads::Hosts, None, PluginReply::List(entries)) => PluginReply::ListWithHosts(entries),
            (PluginReads::Hosts, None, PluginReply::Bundle { entry, bundle }) => PluginReply::BundleWithHosts { entry, bundle },
            (PluginReads::Hosts, None, PluginReply::Published(entry)) => PluginReply::PublishedWithHosts(entry),
            (PluginReads::TeamLibraries | PluginReads::Ratings | PluginReads::Installs, None, PluginReply::List(entries)) => {
                PluginReply::ListWithTeamLibraries(entries)
            }
            (PluginReads::TeamLibraries | PluginReads::Ratings | PluginReads::Installs, None, PluginReply::Bundle { entry, bundle }) => {
                PluginReply::BundleWithTeamLibraries { entry, bundle }
            }
            (PluginReads::TeamLibraries | PluginReads::Ratings | PluginReads::Installs, None, PluginReply::Published(entry)) => {
                PluginReply::PublishedWithTeamLibraries(entry)
            }
            (_, _, other) => other,
        }
    }

    /// The reply as a client handles it: the `…WithHosts`, `…WithTeamLibraries` and
    /// `BundleWithInstalls` answers as the older ones, their entries keeping what they carry (the
    /// install count in [`PluginEntry::installs`]; `ReadyWithHosts`, `ReadyWithTeamLibraries`,
    /// `ReadyWithRatings`, `ListWithRatings` and `ListWithInstalls` stay: they say what the server
    /// lists and keeps; read a listing with [`listing`](Self::listing)).
    pub fn plain(self) -> Self {
        match self {
            PluginReply::ListWithHosts(entries) | PluginReply::ListWithTeamLibraries(entries) => PluginReply::List(entries),
            PluginReply::BundleWithHosts { entry, bundle } | PluginReply::BundleWithTeamLibraries { entry, bundle } => {
                PluginReply::Bundle { entry, bundle }
            }
            PluginReply::BundleWithInstalls { entry, installs, bundle } => {
                PluginReply::Bundle { entry: PluginEntry { installs: Some(installs), ..entry }, bundle }
            }
            PluginReply::PublishedWithHosts(entry) | PluginReply::PublishedWithTeamLibraries(entry) => PluginReply::Published(entry),
            other => other,
        }
    }

    /// What the server that opened its directory with this reply lists of an entry (`None`: it
    /// isn't an opening reply).
    pub fn lists(&self) -> Option<PluginReads> {
        match self {
            PluginReply::Ready { .. } => Some(PluginReads::Plain),
            PluginReply::ReadyWithHosts { .. } => Some(PluginReads::Hosts),
            PluginReply::ReadyWithTeamLibraries { .. } => Some(PluginReads::TeamLibraries),
            PluginReply::ReadyWithRatings { .. } => Some(PluginReads::Ratings),
            _ => None,
        }
    }

    /// A listing's entries, each carrying its ratings ([`PluginEntry::rating`]) and install count
    /// ([`PluginEntry::installs`]) when the server keeps them, and whether it keeps ratings (also
    /// when it lists nothing); `None` for other replies.
    pub fn listing(self) -> Option<(Vec<PluginEntry>, bool)> {
        let rated = |e: PluginEntry, r: PluginRating, installs: Option<u64>| PluginEntry { rating: Some(r), installs, ..e };
        match self.plain() {
            PluginReply::List(entries) => Some((entries, false)),
            PluginReply::ListWithRatings(l) => Some((l.into_iter().map(|(e, r)| rated(e, r, None)).collect(), true)),
            PluginReply::ListWithInstalls(l) => Some((l.into_iter().map(|(e, r, n)| rated(e, r, Some(n))).collect(), true)),
            _ => None,
        }
    }
}

/// Most shared branches one session keeps.
pub const MAX_SHARED_BRANCHES: usize = 64;

/// Where a shared branch is in its life.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BranchStatus {
    Active,
    Merged,
    Archived,
}

/// A shared branch kept by the server and sent to joining clients announcing [`BRANCHES`].
/// `base_diff` turns the server's current main document into the branch's base; `head_diff` turns
/// that base into the branch's head.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SharedBranch {
    pub id: String,
    pub name: String,
    pub time: u64,
    pub client: u32,
    pub status: BranchStatus,
    pub rev: u64,
    pub base_diff: Vec<Change>,
    pub head_diff: Vec<Change>,
}

/// Client -> server shared branch requests.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BranchReq {
    Create { id: String, name: String, time: u64, base_seq: u64, base_diff: Vec<Change>, head_diff: Vec<Change> },
    Edit { id: String, changes: Vec<Change> },
    UpdateFromMain { id: String, base_changes: Vec<Change>, head_changes: Vec<Change> },
    SetState { id: String, status: BranchStatus },
}

impl BranchReq {
    /// The branch id this request targets.
    pub fn id(&self) -> &str {
        match self {
            BranchReq::Create { id, .. } | BranchReq::Edit { id, .. } | BranchReq::UpdateFromMain { id, .. } | BranchReq::SetState { id, .. } => id,
        }
    }
}

/// Server -> client shared branch updates.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BranchEvent {
    Created {
        author: u32,
        branch: SharedBranch,
    },
    Edited {
        id: String,
        author: u32,
        rev: u64,
        changes: Vec<Change>,
    },
    UpdatedFromMain {
        id: String,
        author: u32,
        rev: u64,
        base_changes: Vec<Change>,
        head_changes: Vec<Change>,
    },
    State {
        id: String,
        author: u32,
        rev: u64,
        status: BranchStatus,
    },
    /// Sent only to the sender of a refused [`BranchReq`].
    Rejected {
        id: String,
        reason: String,
    },
}

impl BranchEvent {
    /// The branch id this event targets.
    pub fn id(&self) -> &str {
        match self {
            BranchEvent::Created { branch, .. } => &branch.id,
            BranchEvent::Edited { id, .. }
            | BranchEvent::UpdatedFromMain { id, .. }
            | BranchEvent::State { id, .. }
            | BranchEvent::Rejected { id, .. } => id,
        }
    }
}

/// Most versions one shared branch's history keeps on the server.
pub const MAX_SHARED_VERSIONS: usize = 100;

/// Longest version name and description the server keeps, in characters.
pub const MAX_SHARED_VERSION_NAME: usize = 200;
pub const MAX_SHARED_VERSION_DESCRIPTION: usize = 2000;

/// A version in a shared branch's history. `diff` turns the branch's base into the version's
/// document: the base the server holds when it sends the message (the base revision a `Save`
/// names, when the client sends it).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SharedVersion {
    pub id: String,
    pub name: String,
    pub description: String,
    /// When it was saved (Unix seconds).
    pub time: u64,
    /// Saved automatically (a checkpoint) rather than by someone.
    pub auto: bool,
    pub diff: Vec<Change>,
}

/// Client -> server changes to a shared branch's version history (only to a server that sent
/// [`BranchVersionEvent::Ready`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BranchVersionReq {
    /// A new version at the end of the history, diffed from the branch's base as it was at
    /// `base_rev` (the `rev` of the branch's last update from main the sender heard of, or of its
    /// history). The server refuses it, to be sent again, when the base changed since.
    Save {
        branch: String,
        base_rev: u64,
        version: SharedVersion,
    },
    /// A version's new name and description (no longer an autosave).
    Rename {
        branch: String,
        id: String,
        name: String,
        description: String,
    },
    Delete {
        branch: String,
        id: String,
    },
}

impl BranchVersionReq {
    /// The branch this request targets.
    pub fn branch(&self) -> &str {
        match self {
            BranchVersionReq::Save { branch, .. } | BranchVersionReq::Rename { branch, .. } | BranchVersionReq::Delete { branch, .. } => branch,
        }
    }

    /// The version this request targets.
    pub fn version(&self) -> &str {
        match self {
            BranchVersionReq::Save { version, .. } => &version.id,
            BranchVersionReq::Rename { id, .. } | BranchVersionReq::Delete { id, .. } => id,
        }
    }
}

/// Server -> client updates of shared branches' version histories, sent to clients announcing
/// [`BRANCH_VERSIONS`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BranchVersionEvent {
    /// The server syncs branch histories: sent after [`ServerMsg::Branches`], before the
    /// histories.
    Ready,
    /// A shared branch's whole history, oldest first, after `Ready`: as many messages per branch
    /// as it takes to stay within the message size limit, the last one `done`. `base_rev`: the
    /// revision of the base its diffs are from (what the next `Save` names). `withheld`: versions
    /// the server keeps but can't send within the limit (it was lowered since they were saved),
    /// listed in `versions` by id with an empty diff, no description and a name cut to fit: a
    /// client keeps its own copy, name and description included.
    History {
        branch: String,
        base_rev: u64,
        versions: Vec<SharedVersion>,
        withheld: Vec<String>,
        done: bool,
    },
    Saved {
        branch: String,
        author: u32,
        version: SharedVersion,
    },
    Renamed {
        branch: String,
        author: u32,
        id: String,
        name: String,
        description: String,
    },
    Deleted {
        branch: String,
        author: u32,
        id: String,
    },
    /// Sent only to the sender of a refused [`BranchVersionReq`]. `retry`: a `Save` made from an
    /// older base, to send again from the base the sender gets next.
    Rejected {
        branch: String,
        id: String,
        reason: String,
        retry: bool,
    },
}

impl BranchVersionEvent {
    /// The branch this event targets (none for `Ready`).
    pub fn branch(&self) -> Option<&str> {
        match self {
            BranchVersionEvent::Ready => None,
            BranchVersionEvent::History { branch, .. }
            | BranchVersionEvent::Saved { branch, .. }
            | BranchVersionEvent::Renamed { branch, .. }
            | BranchVersionEvent::Deleted { branch, .. }
            | BranchVersionEvent::Rejected { branch, .. } => Some(branch),
        }
    }
}

/// Client → server.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ClientMsg {
    /// Join (the first message on a connection).
    Hello(Hello),
    /// One user action's changes, made on top of server state `base_seq`.
    Changes {
        base_seq: u64,
        batch_id: u64,
        changes: Vec<Change>,
    },
    Presence(Presence),
    /// The highest sequence number applied.
    Ack {
        seq: u64,
    },
    Ping,
    /// Manage the server's files (the first message on a connection, instead of `Hello`).
    Manage(Manage),
    /// A request on a managing connection.
    Admin(Admin),
    /// Use a file's team library (the first message on a connection, instead of `Hello`).
    OpenLibrary(OpenLibrary),
    /// A request on a library connection.
    Library(LibraryReq),
    /// Your cursor chat or spotlight (only to a server that sent [`Signal::READY`]).
    Signal(Signal),
    /// Use the server's plugin directory (the first message on a connection, instead of `Hello`).
    OpenPlugins(OpenPlugins),
    /// A request on a plugin directory connection.
    Plugins(PluginReq),
    /// Ask about the server's hosting, publish without the key or manage a file with its owner
    /// token (the first message on a connection, instead of `Hello`).
    OpenHosting(OpenHosting),
    /// Report the file you are in to the server's operator (only to a server that sent
    /// [`ServerMsg::Hosting`]): why, in a few words.
    Report {
        reason: String,
    },
    /// Ask which file a join code opens (the first message on a connection, instead of `Hello`).
    Resolve(Resolve),
    /// Ask for the link of a file on the server's team list (the first message on a connection,
    /// instead of `Hello`).
    ResolveTeam(ResolveTeam),
    /// Shared branch actions (only to a server that sent [`ServerMsg::Branches`]).
    Branch(Box<BranchReq>),
    /// Shared branch version history changes (only to a server that sent
    /// [`BranchVersionEvent::Ready`]).
    BranchVersion(Box<BranchVersionReq>),
    /// Ask for the bytes of images of the file (only to a server that sent a
    /// [`CatchUp::Lean`]): at most [`MAX_IMAGES_PER_REQUEST`] keys, answered with
    /// [`ServerMsg::Images`].
    Images {
        keys: Vec<String>,
    },
}

/// Server → client.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ServerMsg {
    /// Joined: the session's identity (a server that restarted without its saved state is a new
    /// session), this connection's client id, the current sequence number, the document (or the
    /// batches missed since a reconnecting client's last sequence number), what the server did
    /// with this client's batches so far, who else is here, what this client may do and the
    /// secret it resumes its id with ([`Resume::secret`]; only this client is told).
    Welcome {
        session: u64,
        client_id: u32,
        seq: u64,
        catch_up: CatchUp,
        processed: Processed,
        peers: Vec<Peer>,
        access: Access,
        #[serde(default)]
        secret: u64,
        /// This server reads layer tokens, so this client's batches may carry token properties
        /// from the first flush on (no separate signal round-trip). Only serialized when true:
        /// an older client's welcome decode sees exactly the shape it always did, and this
        /// client's decode of an older welcome (no field) falls back through
        /// [`decode_server`]'s older shapes to `false`.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        guid_capable: bool,
        /// This server reads groups' repeats ([`REPEAT`]), as `guid_capable` says it for tokens:
        /// a reconnect replays this client's queued repeat edits whole from its first flush.
        /// Serialized only when true, and only after a true `guid_capable` (a server sends it
        /// only to a client that reads both), so every other welcome keeps its older shape;
        /// [`decode_server`] reads a welcome without it as `false`.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        repeat_capable: bool,
    },
    /// Accepted changes, in order, to everyone (the author's own come back as confirmation).
    Changes(Accepted),
    /// A batch was refused (nothing of it applies): why, and the current values of what it
    /// touched.
    Reject {
        batch_id: u64,
        reason: String,
        fixes: Vec<Change>,
    },
    /// Someone's presence.
    Presence {
        client_id: u32,
        presence: Presence,
    },
    PeerJoined(Peer),
    PeerLeft {
        client_id: u32,
    },
    /// The connection is refused (bad protocol version or token, session full, a message out of
    /// place).
    Refused {
        reason: String,
    },
    Pong,
    /// The answer to a managing connection's request.
    Admin(Box<AdminReply>),
    /// The answer to a library connection's request.
    Library(Box<LibraryReply>),
    /// Someone's cursor chat or spotlight; sent only to clients whose hello announced
    /// [`SIGNALS`].
    Signal {
        client_id: u32,
        signal: Signal,
    },
    /// The answer to a plugin directory connection's request.
    Plugins(Box<PluginReply>),
    /// The server's hosting: the answer to [`OpenHosting`], and after a welcome to clients whose
    /// hello announced [`HOSTING`] (with the file's expiry).
    Hosting(Box<HostInfo>),
    /// The answer to a [`ClientMsg::Report`]: kept, or why not.
    Reported {
        error: Option<String>,
    },
    /// The answer to [`ClientMsg::Resolve`] and [`ClientMsg::ResolveTeam`]: the file and its link's
    /// token (what a `Hello` joins with).
    Resolved {
        file: String,
        token: String,
    },
    /// The file's shared branches, sent right after `Welcome` to clients announcing [`BRANCHES`].
    Branches(Vec<SharedBranch>),
    /// A shared branch update, sent to clients announcing [`BRANCHES`].
    Branch(Box<BranchEvent>),
    /// A team library the file enables was published again on this server: `library` is its id
    /// (the enabled library's, as the document names it) and `version` the one now kept. Sent at
    /// once to clients announcing [`LIBRARY_NOTICES`], so they fetch it without waiting for their
    /// next check.
    LibraryPublished {
        library: String,
        version: u64,
    },
    /// A shared branch history update, sent to clients announcing [`BRANCH_VERSIONS`].
    BranchVersion(Box<BranchVersionEvent>),
    /// The answer to [`ClientMsg::Images`], in one or more messages: images of the file, and the
    /// keys asked for that it doesn't hold (removed since the welcome: a later batch says so).
    /// `done` is set on the last message of an answer.
    Images {
        images: Vec<ImageBytes>,
        missing: Vec<String>,
        done: bool,
    },
    /// Like [`Hosting`](Self::Hosting), from an open-hosting connection whose hello announced
    /// [`NODE_GUID`]: this server also reads layer tokens, so a publish upload on it may carry
    /// token properties. Sent only to clients that announce it (older clients get plain
    /// `Hosting`, older servers answer plain `Hosting` to everyone).
    HostingGuid(Box<HostInfo>),
    /// Like [`Hosting`](Self::Hosting), with the words of what the server reads beyond the
    /// protocol ([`ServerReads::words`]), from an open-hosting connection whose hello announced
    /// [`REPEAT`] (older clients get `Hosting` or `HostingGuid`, older servers never send it).
    HostingWith(Box<HostInfo>, Vec<String>),
}

/// (days since 1970-01-01, seconds-of-day, nanos) → (proleptic Gregorian year, the same wall-clock
/// instant moved into chrono's range by whole 400-year cycles). The calendar repeats every 400
/// years (146_097 days), so month, day and time of day come from chrono and only the year is
/// carried, which keeps the result exact for any `i64` day count. This is not hand-rolled calendar
/// math: chrono still does the date, the cycle count just shifts the year.
fn utc_parts(days: i64, sod: u32, nanos: u32) -> (i64, chrono::NaiveDateTime) {
    use chrono::Datelike;
    let (cycles, rest) = (days.div_euclid(146_097), days.rem_euclid(146_097));
    // `rest + 719_163` (1970-01-01 is CE day 719_163) is always a valid CE day, and `sod` < 86_400.
    let date = i32::try_from(rest + 719_163).ok().and_then(chrono::NaiveDate::from_num_days_from_ce_opt);
    let time = chrono::NaiveTime::from_num_seconds_from_midnight_opt(sod.min(86_399), nanos.min(999_999_999));
    match (date, time) {
        (Some(d), Some(t)) => {
            let y = i128::from(d.year()) + i128::from(cycles) * 400;
            (i64::try_from(y).unwrap_or(if y < 0 { i64::MIN } else { i64::MAX }), d.and_time(t))
        }
        _ => (1970, chrono::NaiveDateTime::default()), // unreachable
    }
}

/// `YYYY-MM-DD HH:MM UTC` for seconds since 1970 (how servers and apps show the times in these
/// messages). Years past chrono's own range (262143) keep converting: the instant is moved into
/// range by whole 400-year cycles and the real year restored, so every `u64` reads as the date the
/// old hand-rolled conversion produced (e.g. `u64::MAX` → `584554051223-11-09 07:00 UTC`).
pub fn utc_date(secs: u64) -> String {
    // The day count of any `u64` seconds fits in `i64` (`u64::MAX / 86_400` ≈ 2.1e14), and the
    // seconds-of-day is < 86_400, so the conversion is always exact (no epoch fallback). Splitting
    // with `u64` arithmetic (as the old code did) avoids the `i64` seconds overflow near `u64::MAX`.
    let (days, sod) = (i64::try_from(secs / 86_400).unwrap_or(i64::MAX), (secs % 86_400) as u32);
    let (y, t) = utc_parts(days, sod, 0);
    // `{y:04}` rather than `%Y`, which writes a `+` before years past 9999 (the old code did not).
    format!("{y:04}-{}", t.format("%m-%d %H:%M UTC"))
}

/// The binary form of `msg`: [`WIRE_VERSION`], then postcard.
pub fn encode<T: Serialize>(msg: &T) -> Result<Vec<u8>, Error> {
    encode_into(msg, Vec::new())
}

/// Append the binary form of `msg` to an owned prefix, without a second payload-sized buffer.
pub fn encode_into<T: Serialize>(msg: &T, mut prefix: Vec<u8>) -> Result<Vec<u8>, Error> {
    prefix.push(WIRE_VERSION);
    postcard::to_extend(msg, prefix).map_err(|e| Error::Encode(e.to_string()))
}

/// Read a binary message of at most `max_bytes` (untrusted input: never panics, allocates at most
/// about the message's size, and refuses trailing bytes).
pub fn decode<T: DeserializeOwned>(bytes: &[u8], max_bytes: usize) -> Result<T, Error> {
    if bytes.len() > max_bytes {
        return Err(Error::Decode(format!("message of {} bytes is over the {max_bytes}-byte limit", bytes.len())));
    }
    let Some((&version, body)) = bytes.split_first() else { return Err(Error::Decode("empty message".into())) };
    if version != WIRE_VERSION {
        return Err(Error::Decode(format!("wire version {version}, expected {WIRE_VERSION}")));
    }
    from_postcard(body)
}

/// Read a server message, including the original welcome without a reconnect secret.
/// `serde(default)` handles absent JSON fields, but postcard reports EOF for that missing
/// final field. Accept only a complete legacy welcome, including its explicit access level;
/// malformed messages, partial secrets and trailing bytes still fail closed.
pub fn decode_server(bytes: &[u8], max_bytes: usize) -> Result<ServerMsg, Error> {
    let error = match decode(bytes, max_bytes) {
        Ok(msg) => return Ok(msg),
        Err(error) => error,
    };
    let Some(body) = bytes.strip_prefix(&[WIRE_VERSION, 0]) else { return Err(error) };
    if bytes.len() > max_bytes {
        return Err(error);
    }
    // The welcome as it was before the repeat-capability flag joined it (skipped when false,
    // so a current server's welcome to a client that reads tokens but not repeats has exactly
    // this shape too).
    #[derive(Deserialize)]
    struct WelcomeBeforeRepeat {
        session: u64,
        client_id: u32,
        seq: u64,
        catch_up: CatchUp,
        processed: Processed,
        peers: Vec<Peer>,
        access: Access,
        secret: u64,
        guid_capable: bool,
    }
    if let Ok(WelcomeBeforeRepeat { session, client_id, seq, catch_up, processed, peers, access, secret, guid_capable }) = from_postcard(body) {
        return Ok(ServerMsg::Welcome { session, client_id, seq, catch_up, processed, peers, access, secret, guid_capable, repeat_capable: false });
    }
    // The welcome as it was before the token-capability flag joined it (the flag is skipped
    // when false, so a current server's incapable welcome has exactly this shape too).
    #[derive(Deserialize)]
    struct WelcomeBeforeGuid {
        session: u64,
        client_id: u32,
        seq: u64,
        catch_up: CatchUp,
        processed: Processed,
        peers: Vec<Peer>,
        access: Access,
        secret: u64,
    }
    if let Ok(WelcomeBeforeGuid { session, client_id, seq, catch_up, processed, peers, access, secret }) = from_postcard(body) {
        return Ok(ServerMsg::Welcome {
            session,
            client_id,
            seq,
            catch_up,
            processed,
            peers,
            access,
            secret,
            guid_capable: false,
            repeat_capable: false,
        });
    }
    #[derive(Deserialize)]
    struct LegacyWelcome {
        session: u64,
        client_id: u32,
        seq: u64,
        catch_up: CatchUp,
        processed: Processed,
        peers: Vec<Peer>,
        access: Access,
    }
    let Ok(LegacyWelcome { session, client_id, seq, catch_up, processed, peers, access }) = from_postcard(body) else {
        return Err(error);
    };
    // Zero is the existing sentinel for a host that supplied no reconnect credential.
    Ok(ServerMsg::Welcome { session, client_id, seq, catch_up, processed, peers, access, secret: 0, guid_capable: false, repeat_capable: false })
}

/// One postcard value that fills `body` (no trailing bytes).
fn from_postcard<T: DeserializeOwned>(body: &[u8]) -> Result<T, Error> {
    let (msg, rest) = postcard::take_from_bytes::<T>(body).map_err(|e| Error::Decode(e.to_string()))?;
    if !rest.is_empty() {
        return Err(Error::Decode(format!("{} bytes after the message", rest.len())));
    }
    Ok(msg)
}

/// Compress the document in a welcome ([`CatchUp::Packed`]), for a client that announced
/// [`PACKED`]. Anything else, a catch-up by the missed batches too, is left as it is. Deflate at
/// its fastest level: the hub packs on its own thread, and a document's changes still shrink
/// about eightfold.
pub fn pack(msg: &mut ServerMsg) -> Result<(), Error> {
    if let ServerMsg::Welcome { catch_up, .. } = msg {
        pack_catch_up(catch_up)?;
    }
    Ok(())
}

/// [`pack`] a catch-up: a snapshot, also the one a [`CatchUp::Lean`] carries.
fn pack_catch_up(catch_up: &mut CatchUp) -> Result<(), Error> {
    match catch_up {
        CatchUp::Snapshot(changes) => {
            let raw = postcard::to_allocvec(changes).map_err(|e| Error::Encode(e.to_string()))?;
            let mut z = flate2::write::DeflateEncoder::new(Vec::with_capacity(raw.len() / 4), flate2::Compression::fast());
            z.write_all(&raw).map_err(|e| Error::Encode(e.to_string()))?;
            *catch_up = CatchUp::Packed(z.finish().map_err(|e| Error::Encode(e.to_string()))?);
        }
        CatchUp::Lean { base, .. } => pack_catch_up(base)?,
        CatchUp::Delta(_) | CatchUp::Packed(_) | CatchUp::DeltaSnapshot(_) => {}
    }
    Ok(())
}

/// Undo [`pack`]: a welcome's packed document back as its changes, refused once it would grow
/// past `max_bytes` (untrusted input: the limit an unpacked welcome would have had to fit).
/// Anything else is left as it is.
pub fn unpack(msg: &mut ServerMsg, max_bytes: usize) -> Result<(), Error> {
    if let ServerMsg::Welcome { catch_up, .. } = msg {
        unpack_catch_up(catch_up, max_bytes, true)?;
    }
    Ok(())
}

/// [`unpack`] a catch-up; a [`CatchUp::Lean`]'s own (`outer`: it may hold one, and only one).
fn unpack_catch_up(catch_up: &mut CatchUp, max_bytes: usize, outer: bool) -> Result<(), Error> {
    match catch_up {
        CatchUp::Packed(packed) => {
            let _reading = crate::heap::reading();
            let mut raw = Vec::new();
            let limit = u64::try_from(max_bytes).unwrap_or(u64::MAX).saturating_add(1);
            flate2::read::DeflateDecoder::new(packed.as_slice())
                .take(limit)
                .read_to_end(&mut raw)
                .map_err(|e| Error::Decode(format!("packed document: {e}")))?;
            if raw.len() > max_bytes {
                return Err(Error::TooLarge(max_bytes));
            }
            *catch_up = CatchUp::Snapshot(from_postcard(&raw)?);
        }
        CatchUp::DeltaSnapshot(bytes) => {
            crate::delta_snapshot::check_header_limit(bytes, max_bytes)?;
        }
        // A lean welcome carries a whole document, not batches or another lean one.
        CatchUp::Lean { base, .. } if outer && !matches!(**base, CatchUp::Delta(_) | CatchUp::Lean { .. }) => {
            unpack_catch_up(base, max_bytes, false)?;
        }
        CatchUp::Lean { .. } => return Err(Error::Decode("a lean welcome must carry a whole document".into())),
        CatchUp::Snapshot(_) | CatchUp::Delta(_) => {}
    }
    Ok(())
}

/// The JSON form of `msg` (`{"<type>": {…}}`).
pub fn encode_json<T: Serialize>(msg: &T) -> Result<String, Error> {
    serde_json::to_string(msg).map_err(|e| Error::Encode(e.to_string()))
}

/// Read a JSON message of at most `max_bytes`.
pub fn decode_json<T: DeserializeOwned>(text: &str, max_bytes: usize) -> Result<T, Error> {
    if text.len() > max_bytes {
        return Err(Error::Decode(format!("message of {} bytes is over the {max_bytes}-byte limit", text.len())));
    }
    serde_json::from_str(text).map_err(|e| Error::Decode(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `utc_date` keeps the exact `YYYY-MM-DD HH:MM UTC` output the hand-rolled civil-from-days
    /// code produced (leap days and all).
    #[test]
    fn utc_date_formats_seconds_since_1970() {
        assert_eq!(utc_date(0), "1970-01-01 00:00 UTC");
        assert_eq!(utc_date(1_000_000), "1970-01-12 13:46 UTC");
        assert_eq!(utc_date(951_782_400), "2000-02-29 00:00 UTC");
        assert_eq!(utc_date(1_709_164_800), "2024-02-29 00:00 UTC");
        assert_eq!(utc_date(1_791_208_980), "2026-10-05 14:03 UTC");
        // A year past 9999 keeps the plain zero-padded year (no `+`), as the old `{y:04}` did.
        assert_eq!(utc_date(253_402_300_800), "10000-01-01 00:00 UTC");
        // Past chrono's own year range (262143) the instant is moved into range by whole 400-year
        // cycles and the real year restored, so it keeps the old hand-rolled output instead of
        // falling back to the epoch.
        assert_eq!(utc_date(u64::MAX), "584554051223-11-09 07:00 UTC");
    }
}
