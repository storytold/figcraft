//! `figcraft:publish` from a hosting page, without the browser (like [`crate::hostmode`]): whether a
//! request can start, and what to answer once the user and the server are done with it.
//!
//! The page can only ask for the Publish to server dialog for the open file, addressed to the server
//! the page names for itself (`<meta name="figcraft-server">`, [`crate::query::page_server`]); the
//! user still presses Publish there, and the dialog runs `collab.publish` as File ▸ Publish to
//! server… does. The page hears `figcraft:published` with the file's links once the server has it,
//! or `{ error }`: refused before anything changed, the dialog closed without publishing
//! ([`CANCELLED`]), the publish failed, or it went to another server than the page's.

use figcraft_engine::live::{Live, SessionId, Status};

/// The page names no server for itself.
pub const NO_SERVER: &str = "this page names no server: add <meta name=\"figcraft-server\" content=\"wss://…/\">";
/// No document is open to publish.
pub const NO_DOCUMENT: &str = "no document is open";
/// Another `figcraft:publish` is still waiting for its answer.
pub const BUSY: &str = "a publish is already waiting for its answer";
/// The user closed the Publish dialog without publishing (or the file in front changed).
pub const CANCELLED: &str = "cancelled";
/// The user changed the dialog's address: the file went to another server, whose links the page
/// doesn't get.
pub const ELSEWHERE: &str = "the file was published to another server than this page's";
/// The publish stopped before the server had the file, without a reason.
pub const ENDED: &str = "the publish ended before the server had the file";

/// The longest file name taken from a request, in characters (as `collab.publish` keeps).
const MAX_NAME_CHARS: usize = 256;

/// The answer to a `figcraft:publish`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    /// The server has the file: its id, its name there, and the links to edit and to view it.
    Published { file: String, name: String, edit: String, view: String },
    /// Why nothing was published to the page's server.
    Error(String),
}

/// A request the user is answering in the Publish dialog, then the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Waiting {
    /// The document asked for (its `DocState::uid`).
    doc: u64,
    /// The page's server.
    server: String,
    /// The newest session before the request: the publish is a newer one.
    after: SessionId,
    /// The publish's session, once the user started it.
    session: Option<SessionId>,
}

/// A request for `name` (a page's raw `name`, if any), cleaned for the dialog's name field: control
/// characters dropped, trimmed, at most [`MAX_NAME_CHARS`]. Empty: the file's own name.
pub fn clean_name(name: Option<&str>) -> String {
    name.unwrap_or_default().chars().filter(|c| !c.is_control()).take(MAX_NAME_CHARS).collect::<String>().trim().to_string()
}

/// Start a request: `server` is the page's own (`None`: it names none), `doc` the open document,
/// `waiting` whether another request still waits, `newest` the newest live session now. Refused
/// with the reason to answer, and nothing changes.
pub fn start(server: Option<&str>, doc: Option<u64>, waiting: bool, newest: SessionId) -> Result<Waiting, &'static str> {
    if waiting {
        return Err(BUSY);
    }
    let server = server.ok_or(NO_SERVER)?;
    let doc = doc.ok_or(NO_DOCUMENT)?;
    Ok(Waiting { doc, server: server.to_string(), after: newest, session: None })
}

impl Waiting {
    /// After a frame: the answer, once there is one. `dialog_open`: the Publish dialog still shows;
    /// `sessions`: the app's live sessions.
    pub fn step<'a>(&mut self, dialog_open: bool, sessions: impl IntoIterator<Item = &'a Live>) -> Option<Reply> {
        let live = sessions.into_iter().find(|l| match self.session {
            Some(id) => l.id == id,
            // `collab.publish` opens the session on the document's tab.
            None => l.id > self.after && l.tab == Some(self.doc) && l.doc_uid == Some(self.doc),
        });
        let error = |e: &str| Some(Reply::Error(e.to_string()));
        let Some(live) = live else {
            return match (self.session, dialog_open) {
                (Some(_), _) => error(ENDED),
                (None, true) => None,
                (None, false) => error(CANCELLED),
            };
        };
        self.session = Some(live.id);
        if let Status::Failed { reason } = &live.status {
            return error(reason);
        }
        if !same_server(&live.server, &self.server) {
            // Not to the page's server: nothing of it goes to the page.
            return error(ELSEWHERE);
        }
        match &live.published {
            Some(p) => Some(Reply::Published { file: p.file.clone(), name: p.name.clone(), edit: p.edit.clone(), view: p.view.clone() }),
            None if live.status.active() => None,
            None => error(ENDED),
        }
    }
}

/// `address` (as typed in the dialog, maybe with `?key=…`) names the page's `server`: the same
/// address before its query, a closing `/` aside.
fn same_server(address: &str, server: &str) -> bool {
    let base = |a: &str| a.trim().split('?').next().unwrap_or_default().trim_end_matches('/').to_string();
    !address.trim().is_empty() && base(address) == base(server)
}
