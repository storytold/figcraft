//! What the app asks a server outside a session, and what the answers mean, free of the
//! transport: the native one (`manage.rs`, `guest.rs`) and the browser's (`exchange.rs`) send the
//! same requests and read the answers the same way.

use std::sync::Arc;

use figcraft_collab::Replica;
use figcraft_collab::message::{Access, Admin, AdminReply, NewLink};
use figcraft_doc::Document;
use figcraft_engine::live::{Published, Shared, SharedLink};

use crate::invite::{Endpoint, Invite};

/// What publishing uploads, and where.
pub struct Publish {
    pub server: Endpoint,
    /// The server's key (`None`: publish as anyone may, on a server open to the public).
    pub key: Option<String>,
    /// The file's name on the server.
    pub name: String,
    pub doc: Arc<Document>,
    /// Share the file once it is there: links and join codes for others
    /// ([`Event::Shared`](figcraft_engine::live::Event::Shared)).
    pub share: bool,
    /// When the links for others stop opening (seconds since 1970; `None`: never).
    pub expires: Option<u64>,
    /// As a member of the team on the server, with this key (`key` is then `None`): the file is
    /// uploaded on a member connection and joined with the key.
    pub member: Option<String>,
    /// As a member, the team's project the file goes in (`None`: in none).
    pub project: Option<String>,
}

/// How an error starts when the server said no (then its reason), rather than not answering.
pub(crate) const REFUSED: &str = "the server refused: ";

/// The server's key: the one given, else the address's `?key=…`; a blank one is none.
pub(crate) fn server_key(given: Option<String>, query: Vec<(String, String)>) -> Option<String> {
    given.or_else(|| query.into_iter().find(|(k, _)| k == "key").map(|(_, v)| v)).filter(|k| !k.trim().is_empty())
}

/// The server's key to manage a file with as its operator: a request (`req`) without an owner
/// token whose address (`query`) carries the key.
pub(crate) fn operator_key(owner: &str, req: Option<&Admin>, query: Vec<(String, String)>) -> Option<String> {
    server_key(None, query).filter(|_| owner.is_empty() && req.is_some())
}

/// Refuse to send the server's key (its whole administrative authority, reusable) in the clear:
/// `ws://` is only for a server on this machine; anywhere else needs `wss://`.
pub(crate) fn key_over_tls(server: &Endpoint, key: Option<&str>) -> Result<(), String> {
    if key.is_some_and(|k| !k.trim().is_empty()) && !server.secure && !server.loopback() {
        return Err("the server's key is only sent over wss:// (or ws:// to this machine): it would be readable on the network".into());
    }
    Ok(())
}

/// Why asking `server` about its hosting failed with `e`: a server older than open hosting can't
/// read the question.
/// Why opening `server`'s plugin directory failed with `e`: a server from before directories can't
/// read the opening.
pub(crate) fn directory_error(server: &Endpoint, e: String) -> String {
    if e.contains("couldn't be read") { format!("{} has no plugin directory (update the server)", server.display()) } else { e }
}

pub(crate) fn hosting_error(server: &Endpoint, e: String) -> String {
    if e.contains("couldn't be read") {
        format!("{} takes files only with its key (it is older than this app): add ?key=… to the address", server.display())
    } else {
        e
    }
}

/// The request that keeps `doc` on a server as a new file named `name`.
pub(crate) fn upload(name: &str, doc: &Document) -> Result<Admin, String> {
    let snapshot = Replica::new(doc.clone()).snapshot().map_err(|e| e.to_string())?;
    Ok(Admin::Publish { name: name.to_string(), snapshot })
}

/// The request that puts `doc` in the team as a member's new file named `name`, in the team's
/// project `project`; without one, the plain [`upload`] (a server older than projects reads it).
pub(crate) fn member_upload(name: &str, doc: &Document, project: Option<&str>) -> Result<Admin, String> {
    let Some(project) = project else { return upload(name, doc) };
    let snapshot = Replica::new(doc.clone()).snapshot().map_err(|e| e.to_string())?;
    Ok(Admin::PublishInto { name: name.to_string(), snapshot, project: Some(project.to_string()) })
}

/// What `server`'s answer to [`upload`] means: the edit link to join the file with, and where it
/// is with its links (and its owner token, published without the key).
pub(crate) fn uploaded(server: &Endpoint, reply: Option<AdminReply>) -> Result<(Invite, Published), String> {
    let (file, edit, view, owner, expires) = match reply {
        Some(AdminReply::Published { file, edit, view }) => (file, edit, view, None, None),
        Some(AdminReply::Hosted { file, edit, view, owner, expires }) => (file, edit, view, Some(owner), expires),
        Some(AdminReply::Failed { reason }) => return Err(reason),
        _ => return Err("the server didn't say where the file is".into()),
    };
    let link = |token: String| Invite { server: server.clone(), file: file.id.clone(), token };
    let (edit, view) = (link(edit.token), link(view.token));
    let published = Published { server: server.display(), file: file.id, name: file.name, edit: edit.link(), view: view.link(), owner, expires };
    Ok((edit, published))
}

/// What `server`'s answer to [`member_upload`] on a member connection means: the invite to join the new
/// file with (the member's `key` its token), and where it is. A member's file has no share links
/// (the server answers with the file alone): no owner token, and its team link to hand out.
pub(crate) fn member_uploaded(server: &Endpoint, reply: Option<AdminReply>, key: &str) -> Result<(Invite, Published), String> {
    let file = match reply {
        Some(AdminReply::Files(files)) => files.into_iter().next(),
        Some(AdminReply::Failed { reason }) => return Err(reason),
        _ => None,
    };
    let file = file.filter(|f| crate::invite::valid_id(&f.id, 1, 64)).ok_or("the server didn't say where the file is")?;
    let invite = Invite { server: server.clone(), file: file.id.clone(), token: key.to_string() };
    let edit = invite.team_link();
    let published = Published { server: server.display(), file: file.id, name: file.name, edit, view: String::new(), owner: None, expires: None };
    Ok((invite, published))
}

/// Why a team member's request to `server` failed with `e`: a server older than team members
/// can't read it.
pub(crate) fn team_error(server: &Endpoint, e: String) -> String {
    if e.contains("couldn't be read") { format!("{} keeps no team members (it is older than this app)", server.display()) } else { e }
}

/// The links made for others: an edit and a view link, and a comment link from a server that
/// makes them.
pub(crate) struct Links {
    pub edit: NewLink,
    pub view: NewLink,
    pub comment: Option<NewLink>,
}

/// The request for a new link of `access` to `file`, for others, that stops opening at `expires`.
fn shared_link_request(file: &str, access: Access, expires: Option<u64>) -> Admin {
    Admin::create_link(file, access, format!("Shared ({})", access.id()), expires)
}

/// The requests that revoke `file`'s links with the ids in `revoke`, then, to `create`, make a new
/// edit link and a new view link, which stop opening at `expires`.
pub(crate) fn link_requests(file: &str, revoke: &[String], create: bool, expires: Option<u64>) -> Vec<Admin> {
    let mut requests: Vec<Admin> = revoke.iter().map(|id| Admin::Revoke { file: file.to_string(), link: id.clone() }).collect();
    requests.extend(
        create.then(|| [shared_link_request(file, Access::Edit, expires), shared_link_request(file, Access::View, expires)]).into_iter().flatten(),
    );
    requests
}

/// Why asking for links that stop opening at `expires` failed with `e`: a server older than link
/// expiry can't read the request.
pub(crate) fn expiry_error(expires: Option<u64>, e: String) -> String {
    if expires.is_some() && e.contains("couldn't be read") {
        "this server can't make links that expire (it is older than this app): share without an expiry, or update the server".into()
    } else {
        e
    }
}

/// The request for a comment link to `file` (stopping at `expires`), asked on a connection of its
/// own once [`made_links`] gave the others: a server from before comment links can't read it and
/// closes the connection (the file is shared without one then).
pub(crate) fn comment_request(file: &str, expires: Option<u64>) -> Vec<Admin> {
    vec![shared_link_request(file, Access::Comment, expires)]
}

/// The comment link the answers to [`comment_request`] made, if any.
pub(crate) fn made_comment(replies: Vec<AdminReply>) -> Option<NewLink> {
    replies.into_iter().find_map(|r| if let AdminReply::Link(l) = r { Some(l) } else { None })
}

/// The edit and view links the answers to [`link_requests`] made (`None`: none were asked for),
/// or why the server didn't do it; the comment link comes after ([`made_comment`]).
pub(crate) fn made_links(replies: Vec<AdminReply>, create: bool) -> Result<Option<Links>, String> {
    let mut made = Vec::new();
    for reply in replies {
        match reply {
            AdminReply::Link(l) => made.push(l),
            // A link that is gone already is as revoked as it gets.
            AdminReply::Failed { reason } if made.is_empty() && reason.contains("no such link") => {}
            AdminReply::Failed { reason } => return Err(reason),
            _ => {}
        }
    }
    match (made.pop(), made.pop()) {
        (Some(view), Some(edit)) => Ok(Some(Links { edit, view, comment: None })),
        _ if create => Err("the server didn't make the links".into()),
        _ => Ok(None),
    }
}

/// The requests for the join codes of the links [`made_links`] gave (asked on a connection of
/// their own: a server from before join codes can't read them and closes it).
pub(crate) fn code_requests(file: &str, links: &Links) -> Vec<Admin> {
    [&links.edit, &links.view].into_iter().chain(&links.comment).map(|l| Admin::Code { file: file.to_string(), token: l.token.clone() }).collect()
}

/// What others join `file` on `server` with: the links, with the codes `codes` (the answers to
/// [`code_requests`]; none from a server older than join codes).
pub(crate) fn shared(server: &Endpoint, file: &str, Links { edit, view, comment }: Links, codes: Vec<AdminReply>) -> Shared {
    let mut codes = codes.into_iter().map(|r| if let AdminReply::Code { code } = r { Some(code) } else { None });
    let mut link = |l: NewLink| SharedLink {
        link: Invite { server: server.clone(), file: file.to_string(), token: l.token }.link(),
        id: l.link.id,
        code: codes.next().flatten(),
    };
    let expires = edit.link.expires;
    let (edit, view) = (link(edit), Some(link(view)));
    Shared { edit, view, comment: comment.map(link), expires }
}

/// A hosting answer as the app shows it: a new link whole, in place of its token.
pub(crate) fn hosted(server: &Endpoint, reply: Option<AdminReply>) -> Option<AdminReply> {
    reply.map(|r| match r {
        AdminReply::Link(mut l) => {
            l.token = Invite { server: server.clone(), file: l.link.file.clone(), token: l.token }.link();
            AdminReply::Link(l)
        }
        other => other,
    })
}

#[cfg(test)]
mod key_tests {
    use super::*;

    #[test]
    fn the_key_never_goes_over_plain_tcp_to_another_machine() {
        let at = |url: &str| Endpoint::parse(url).unwrap().0;
        assert!(key_over_tls(&at("ws://share.example:9000/"), Some("k")).is_err());
        assert!(key_over_tls(&at("ws://10.0.0.5:9000/"), Some("k")).is_err());
        assert!(key_over_tls(&at("wss://share.example/"), Some("k")).is_ok());
        assert!(key_over_tls(&at("ws://127.0.0.1:9000/"), Some("k")).is_ok());
        assert!(key_over_tls(&at("ws://localhost:9000/"), Some("k")).is_ok());
        // Browsing or publishing as anyone sends no key, so plain is fine.
        assert!(key_over_tls(&at("ws://share.example:9000/"), None).is_ok());
        assert!(key_over_tls(&at("ws://share.example:9000/"), Some(" ")).is_ok());
    }
}
