//! What a private session's lobby and the person hosting tell each other. The transport holds the
//! lobby (`figcraft-collab-net`): whoever uses an invite waits there, seeing nothing of the file,
//! until they are let in ([`LiveLink::invite`], [`LiveLink::answer`]).
//! No command starts a private session yet.

#[cfg(doc)]
use super::LiveLink;
use super::types::WayIn;
use super::{Access, Serialize};

/// Someone waiting to be let into a private session this app hosts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Knock {
    /// The request's number ([`LiveLink::answer`]).
    pub id: u32,
    /// The name they gave: anyone may give any.
    pub name: String,
    pub address: String,
    /// What their invite lets them do.
    pub access: Access,
    /// Their connection's code: theirs shows the same one only if they are who holds it.
    pub code: Option<String>,
    /// Their app shows them the code (one from before private sessions doesn't).
    pub shows_code: bool,
}

/// An invite to a private session, for one person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invitation {
    pub id: u32,
    pub access: Access,
    /// It carries the invite's secret.
    pub way: WayIn,
}
