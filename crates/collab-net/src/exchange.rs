//! Requests to a server outside a session for the browser client, free of the browser so they run
//! (and are tested) on any target: an [`Exchange`] is one managing connection (its opening, then
//! requests answered in order, as `manage.rs` does on a blocking socket), and a [`Next`] says what
//! follows its answers: another exchange, or the events for the UI and the file to join. The
//! [`Driver`](crate::driver::Driver) runs them over its socket.
//!
//! Publishing ([`publish`]) uploads the document, makes the links and codes others join with when
//! it shares, then joins the new file with its edit link; [`background`] sends the hosting and
//! sharing requests the engine sends in the background (asking a server about its hosting,
//! starting and stopping a share) and those about team libraries and plugin directories;
//! [`libraries`] the checks of a file's team libraries.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use figcraft_collab::message::{
    self, Admin, AdminReply, ClientMsg, HostInfo, LibraryReply, LibraryReq, Manage, OpenHosting, OpenLibrary, OpenPlugins, PROTOCOL, PluginReads,
    PluginReply, PluginReq, ServerMsg, ServerReads,
};
use figcraft_engine::live::{Event, NetReply, NetRequest, Shared, Status};

use crate::invite::{Endpoint, Invite, Lookup};
use crate::requests::{self, Publish, REFUSED};

/// One managing connection to a server: what opens it, then requests answered in order.
pub(crate) struct Exchange {
    pub(crate) server: Endpoint,
    open: ClientMsg,
    requests: VecDeque<ClientMsg>,
    answers: Answers,
    /// The server let the connection in (its first answer came).
    ready: bool,
    /// What the server's ready answer said it reads beyond the protocol (`ReadyGuid`,
    /// `ReadyWith`): a deferred publish upload carries token properties only to a server that
    /// reads them, and a repeat only to one that reads repeats.
    reads: ServerReads,
    /// A publish upload to build once the server let this connection in (and said whether it
    /// reads tokens): the document snapshot is only built then, with the answer known.
    upload: Option<(String, Arc<figcraft_doc::Document>)>,
    /// A request is out.
    asked: bool,
    /// What the server's plugin directory lists of an entry (the hosts plugins read from the web,
    /// the team libraries they enable).
    plugin_lists: PluginReads,
}

/// What an exchange got: the server's hosting (opened without the key) and the answers to the
/// requests, in order.
#[derive(Default)]
pub(crate) struct Answers {
    pub(crate) hosting: Option<HostInfo>,
    pub(crate) replies: Vec<AdminReply>,
    /// The answer on a library or plugin directory connection.
    pub(crate) library: Option<LibraryReply>,
    pub(crate) plugins: Option<PluginReply>,
    /// The server's answer about a file of its team list: the file and its link's token.
    pub(crate) team: Option<(String, String)>,
}

/// What follows an exchange's answers (or why it failed).
pub(crate) type Then = Box<dyn FnOnce(Result<Answers, String>) -> Next>;

/// What comes next.
pub(crate) enum Next {
    /// Another exchange, on a connection of its own.
    Ask(Box<Exchange>, Then),
    /// Done: tell the UI these, then join the file this invite names (`None`: nothing to join).
    Done(Vec<Event>, Option<Invite>),
    /// Tell the UI these now, then go on with what follows.
    Tell(Vec<Event>, Box<Next>),
}

impl Exchange {
    /// Ask `server` `requests`: with its `key`, else (open hosting) as anyone, or as the owner of
    /// `file` with its `owner` token.
    pub(crate) fn new(server: Endpoint, key: Option<&str>, file: &str, owner: &str, requests: Vec<Admin>) -> Self {
        let open = match key {
            Some(key) => ClientMsg::Manage(Manage { protocol: PROTOCOL, key: key.to_string(), client_version: message::client_version() }),
            None => ClientMsg::OpenHosting(OpenHosting {
                protocol: PROTOCOL,
                client_version: message::client_version(),
                file: file.to_string(),
                owner: owner.to_string(),
            }),
        };
        Self::opened(server, open, requests.into_iter().map(ClientMsg::Admin).collect())
    }

    /// Ask the library of the file behind `invite` one thing.
    pub(crate) fn library(invite: Invite, req: LibraryReq) -> Self {
        let open = OpenLibrary { protocol: PROTOCOL, file: invite.file, token: invite.token, client_version: message::client_version() };
        Self::opened(invite.server, ClientMsg::OpenLibrary(open), VecDeque::from([ClientMsg::Library(req)]))
    }

    /// Ask the server of `invite` for the link of its file on the server's team list.
    pub(crate) fn team(invite: &Invite) -> Self {
        Self::opened(invite.server.clone(), crate::join::ask(invite, &Lookup::Team), VecDeque::new())
    }

    /// Ask the plugin directory of `server` one thing, with its `key` (empty: only browsing).
    pub(crate) fn plugins(server: Endpoint, key: String, req: PluginReq) -> Self {
        let open = OpenPlugins { protocol: PROTOCOL, key, client_version: message::client_version() };
        Self::opened(server, ClientMsg::OpenPlugins(open), VecDeque::from([ClientMsg::Plugins(req)]))
    }

    fn opened(server: Endpoint, open: ClientMsg, requests: VecDeque<ClientMsg>) -> Self {
        Self {
            server,
            open,
            requests,
            answers: Answers::default(),
            ready: false,
            reads: ServerReads::default(),
            upload: None,
            asked: false,
            plugin_lists: PluginReads::Plain,
        }
    }

    /// The connection's first message.
    pub(crate) fn opening(&self) -> &ClientMsg {
        &self.open
    }

    /// Every request is answered.
    pub(crate) fn done(&self) -> bool {
        self.ready && !self.asked && self.requests.is_empty()
    }

    pub(crate) fn answers(self) -> Answers {
        self.answers
    }

    /// Why the exchange failed with `e`, as the app says it: a server older than open hosting
    /// can't read the opening.
    pub(crate) fn failed(&self, e: String) -> String {
        match self.open {
            ClientMsg::OpenHosting(_) if !self.ready => requests::hosting_error(&self.server, e),
            ClientMsg::OpenPlugins(_) if !self.ready => requests::directory_error(&self.server, e),
            _ => e,
        }
    }

    /// Take in one message from the server: the next request to send, if one is due; an error
    /// ends the exchange.
    pub(crate) fn take(&mut self, m: ServerMsg) -> Result<Option<ClientMsg>, String> {
        match m {
            ServerMsg::Refused { reason } => return Err(self.failed(format!("{REFUSED}{reason}"))),
            ServerMsg::Pong => return Ok(None),
            ServerMsg::Admin(r) if self.asked => self.answers.replies.push(r.read()),
            ServerMsg::Admin(r) if !self.ready && matches!(self.open, ClientMsg::Manage(_)) => match *r {
                AdminReply::Ready => self.ready = true,
                AdminReply::ReadyGuid => {
                    self.ready = true;
                    self.reads = ServerReads { node_guid: true, repeat: false };
                }
                AdminReply::ReadyWith(words) => {
                    self.ready = true;
                    self.reads = ServerReads::of(&words);
                }
                other => return Err(format!("the server answered {other:?} instead of letting this connection manage files")),
            },
            ServerMsg::Hosting(info) if !self.ready && matches!(self.open, ClientMsg::OpenHosting(_)) => {
                self.ready = true;
                self.answers.hosting = Some(*info);
            }
            ServerMsg::HostingGuid(info) if !self.ready && matches!(self.open, ClientMsg::OpenHosting(_)) => {
                self.ready = true;
                self.reads = ServerReads { node_guid: true, repeat: false };
                self.answers.hosting = Some(*info);
            }
            ServerMsg::HostingWith(info, words) if !self.ready && matches!(self.open, ClientMsg::OpenHosting(_)) => {
                self.ready = true;
                self.reads = ServerReads::of(&words);
                self.answers.hosting = Some(*info);
            }
            ServerMsg::Library(r) if self.asked => self.answers.library = Some(*r),
            ServerMsg::Library(r) if !self.ready && matches!(self.open, ClientMsg::OpenLibrary(_)) => match *r {
                LibraryReply::Ready { .. } => {
                    if let Some(ClientMsg::Library(req)) = self.requests.pop_front() {
                        self.requests.push_front(ClientMsg::Library(req.without_variants()));
                    }
                    self.ready = true;
                }
                LibraryReply::ReadyWithVariants { .. } => self.ready = true,
                other => return Err(format!("the server answered {other:?} instead of opening the library")),
            },
            ServerMsg::Resolved { file, token } if !self.ready && matches!(self.open, ClientMsg::ResolveTeam(_)) => {
                self.ready = true;
                self.answers.team = Some((file, token));
            }
            ServerMsg::Plugins(r) if self.asked => match *r {
                // The count once this download is counted: the bundle's answer takes it.
                PluginReply::Noted { installs } => {
                    if let (Some(n), Some(PluginReply::Bundle { entry, .. })) = (installs, self.answers.plugins.as_mut()) {
                        entry.installs = Some(n);
                    }
                }
                // A bundle from a server that counts installs: say it arrived in full, which
                // counts it, before the exchange ends.
                PluginReply::BundleWithInstalls { entry, installs, bundle } => {
                    self.requests.push_front(ClientMsg::Plugins(PluginReq::Received { id: entry.id.clone() }));
                    self.answers.plugins = Some(PluginReply::BundleWithInstalls { entry, installs, bundle }.plain());
                }
                r => self.answers.plugins = Some(r.plain()),
            },
            ServerMsg::Plugins(r) if !self.ready => match r.lists() {
                Some(lists) => (self.ready, self.plugin_lists) = (true, lists),
                None => return Err(format!("the server answered {:?} instead of opening its plugin directory", *r)),
            },
            _ => return Err("the server sent something other than an answer".into()),
        }
        self.asked = false;
        // A deferred publish upload is built now that the ready answer is known: token
        // properties ride along only when the server proved it reads them (ReadyGuid, ReadyWith),
        // and a repeat goes only to a server that reads repeats.
        if self.ready
            && let Some((name, doc)) = self.upload.take()
        {
            let upload = requests::upload(&name, &doc, self.reads)?;
            self.requests.push_front(ClientMsg::Admin(upload));
        }
        let mut next = self.requests.pop_front();
        // A plugin that reads from the web or enables team libraries isn't published where those
        // couldn't be shown, and an older server can't read a rating.
        if let Some(ClientMsg::Plugins(req)) = &next
            && let Some(why) = req.unshown_by(self.plugin_lists)
        {
            self.answers.plugins = Some(PluginReply::Failed { reason: why.into() });
            next = None;
        }
        self.asked = next.is_some();
        Ok(next)
    }
}

/// The UI's failure: why the file couldn't be published (it stays as it was).
fn not_published(e: &str) -> Next {
    Next::Done(vec![Event::Status(Status::Failed { reason: format!("Couldn't publish to the server: {e}") })], None)
}

/// Publish `job` (see the module docs): [`Event::Hosting`] (published without the key),
/// [`Event::Published`] and, to share, [`Event::Shared`], then the join.
pub(crate) fn publish(job: Publish) -> Next {
    let Publish { server, key, name, doc, share, expires } = job;
    // The upload is built only once the server let this connection in (and said whether it
    // reads layer tokens), so an older server never receives a token property it can't decode.
    let mut ex = Exchange::new(server.clone(), key.as_deref(), "", "", Vec::new());
    ex.upload = Some((name, doc));
    Next::Ask(
        Box::new(ex),
        Box::new(move |answers| {
            let (hosting, uploaded) = match answers {
                Ok(a) => (a.hosting, requests::uploaded(&server, a.replies.into_iter().next())),
                Err(e) => (None, Err(e)),
            };
            let (edit, published) = match uploaded {
                Ok(done) => done,
                Err(e) => return not_published(&e),
            };
            let mut events: Vec<Event> = hosting.map(Event::Hosting).into_iter().collect();
            events.push(Event::Published(published.clone()));
            if !share {
                return Next::Done(events, Some(edit));
            }
            // The file's first links stay its owner's (this app joins with one): others get their
            // own, which stopping takes away again.
            let owner = published.owner.unwrap_or_default();
            let then: LinksThen = Box::new(move |made| {
                events.push(Event::Shared(made.and_then(|s| s.ok_or_else(|| "the server didn't make the links".to_string()))));
                Next::Done(events, Some(edit))
            });
            share_links(Sharing { server, key, file: published.file, owner, revoke: Vec::new(), create: true, expires }, then)
        }),
    )
}

/// What [`share_links`] changes: who else gets into `file` (as `manage::share` does).
struct Sharing {
    server: Endpoint,
    key: Option<String>,
    file: String,
    owner: String,
    revoke: Vec<String>,
    create: bool,
    /// When the new links stop opening (seconds since 1970; `None`: never).
    expires: Option<u64>,
}

/// What [`share_links`] hands the links to.
type LinksThen = Box<dyn FnOnce(Result<Option<Shared>, String>) -> Next>;

/// Revoke the links `s.revoke` names, then (to create) make new ones, then a comment link and their
/// codes, each on a connection of its own; `then` gets the links.
fn share_links(s: Sharing, then: LinksThen) -> Next {
    let ex = Exchange::new(s.server.clone(), s.key.as_deref(), &s.file, &s.owner, requests::link_requests(&s.file, &s.revoke, s.create, s.expires));
    Next::Ask(
        Box::new(ex),
        Box::new(move |answers| {
            match answers.map_err(|e| requests::expiry_error(s.expires, e)).and_then(|a| requests::made_links(a.replies, s.create)) {
                Ok(Some(links)) => comment_link(s, links, then),
                other => then(other.map(|_| None)),
            }
        }),
    )
}

/// Ask for a comment link beside `links`, then for their codes.
fn comment_link(s: Sharing, mut links: requests::Links, then: LinksThen) -> Next {
    let ex = Exchange::new(s.server.clone(), s.key.as_deref(), &s.file, &s.owner, requests::comment_request(&s.file, s.expires));
    Next::Ask(
        Box::new(ex),
        Box::new(move |made| {
            // A server from before comment links: the file is shared without one.
            let made = made.map_err(|e| log::info!("live session: no comment link from {}: {e}", s.server.display()));
            links.comment = made.ok().and_then(|a| requests::made_comment(a.replies));
            codes(s, links, then)
        }),
    )
}

/// Ask for the codes of `links`; `then` gets them with their codes.
fn codes(s: Sharing, links: requests::Links, then: LinksThen) -> Next {
    let ex = Exchange::new(s.server.clone(), s.key.as_deref(), &s.file, &s.owner, requests::code_requests(&s.file, &links));
    Next::Ask(
        Box::new(ex),
        Box::new(move |codes| {
            // A server from before join codes: the links are shared without them.
            let codes = codes.map_err(|e| log::info!("live session: no join codes from {}: {e}", s.server.display())).unwrap_or_default();
            then(Ok(Some(requests::shared(&s.server, &s.file, links, codes.replies))))
        }),
    )
}

/// The answer to a library request, from what its exchange got.
fn library_reply(answers: Result<Answers, String>) -> Result<LibraryReply, String> {
    answers.and_then(|a| a.library.ok_or_else(|| "the server didn't answer".to_string()))
}

/// What [`ask_library`] hands the answer to.
type LibraryThen = Box<dyn FnOnce(Result<LibraryReply, String>) -> Next>;

/// Ask the library of the file behind `link` one thing (a file of a server's team list: its link
/// first, on a connection of its own, as `manage::library` does); `then` gets the answer.
fn ask_library(link: &str, req: LibraryReq, then: LibraryThen) -> Next {
    let ask = |invite, req, then: LibraryThen| Next::Ask(Box::new(Exchange::library(invite, req)), Box::new(move |a| then(library_reply(a))));
    match Invite::parse_library(link) {
        Err(e) => then(Err(e)),
        Ok((invite, false)) => ask(invite, req, then),
        Ok((invite, true)) => Next::Ask(
            Box::new(Exchange::team(&invite)),
            Box::new(move |a| {
                let team = a.and_then(|a| a.team.ok_or_else(|| "the server didn't answer".to_string()));
                match team.and_then(|(file, token)| invite.with_team_token(&file, token)) {
                    Ok(invite) => ask(invite, req, then),
                    Err(e) => then(Err(e)),
                }
            }),
        ),
    }
}

/// Ask about the team libraries `jobs` `(link, request)`, in order, each on a connection of its
/// own. A fetch's answer goes to the UI as it comes, before the next connection, as the desktop's
/// does, so a slow or silent server further on holds no library back; the others' answers are left
/// out (a report's says nothing, and an older server refuses it). `fetching` goes down at the end.
pub(crate) fn libraries(mut jobs: VecDeque<(String, LibraryReq)>, fetching: Arc<AtomicBool>) -> Next {
    let Some((link, req)) = jobs.pop_front() else {
        fetching.store(false, Ordering::SeqCst);
        return Next::Done(Vec::new(), None);
    };
    let fetch = matches!(req, LibraryReq::Fetch { .. } | LibraryReq::FetchWithVariants { .. });
    ask_library(
        &link.clone(),
        req,
        Box::new(move |reply| {
            let rest = libraries(jobs, fetching);
            if fetch { Next::Tell(vec![Event::Library { link, reply }], Box::new(rest)) } else { rest }
        }),
    )
}

/// Background request `req` (answered as [`Event::Net`] with `job`), for the requests the
/// browser sends: about a server's hosting, changing who else gets into a file, its team libraries
/// and its plugin directory. `None` for the others.
pub(crate) fn background(job: u64, req: NetRequest) -> Option<Next> {
    let answer = move |reply: NetReply| Next::Done(vec![Event::Net { job, reply: Box::new(reply) }], None);
    Some(match req {
        NetRequest::Hosting { server, file, owner, req } => match Endpoint::parse(&server) {
            Err(e) => answer(NetReply::Hosting(Err(e))),
            Ok((server, query)) => {
                // As the server's operator (see `link::hosting`): that connection says nothing
                // about the hosting.
                let key = requests::operator_key(&owner, req.as_ref(), query);
                if let Err(e) = requests::key_over_tls(&server, key.as_deref()) {
                    return Some(answer(NetReply::Hosting(Err(e))));
                }
                let keyed = key.is_some();
                Next::Ask(
                    Box::new(Exchange::new(server.clone(), key.as_deref(), &file, &owner, req.into_iter().collect())),
                    Box::new(move |answers| {
                        let r = answers.and_then(|a| {
                            let info = match a.hosting {
                                Some(info) => info,
                                None if keyed => HostInfo::default(),
                                None => return Err("the server didn't say about its hosting".into()),
                            };
                            Ok((info, requests::hosted(&server, a.replies.into_iter().next())))
                        });
                        answer(NetReply::Hosting(r))
                    }),
                )
            }
        },
        NetRequest::Share { server, file, owner, revoke, create, expires } => match Endpoint::parse(&server) {
            Err(e) => answer(NetReply::Share(Err(e))),
            // As the server's operator when the address carries its key, else as the file's owner.
            Ok((server, query)) => {
                let key = requests::server_key(None, query);
                share_links(Sharing { server, key, file, owner, revoke, create, expires }, Box::new(move |r| answer(NetReply::Share(r))))
            }
        },
        NetRequest::Library { link, req } => ask_library(&link, req, Box::new(move |r| answer(NetReply::Library(r)))),
        NetRequest::Plugins { server, req } => match Endpoint::parse(&server) {
            Err(e) => answer(NetReply::Plugins(Err(e))),
            Ok((server, query)) => {
                let key = query.into_iter().find(|(k, _)| k == "key").map(|(_, v)| v).unwrap_or_default();
                let ex = Exchange::plugins(server, key.trim().to_string(), req);
                Next::Ask(
                    Box::new(ex),
                    Box::new(move |a| answer(NetReply::Plugins(a.and_then(|a| a.plugins.ok_or_else(|| "the server didn't answer".to_string()))))),
                )
            }
        },
        NetRequest::Upload(_) | NetRequest::Web { .. } | NetRequest::Http { .. } => return None,
    })
}
