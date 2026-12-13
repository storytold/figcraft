//! A team library named by its file on a server's team list (no token in the link): the browser
//! asks the server for the file's link first, on a connection of its own, then opens the library
//! with it; an answer about another file, or a join code, opens nothing.

use figcraft_collab::message::{Access, ClientMsg, LibraryReply, LibraryReq, ServerMsg};
use figcraft_engine::live::{Event, NetReply, NetRequest};

use crate::exchange::{self, Next};
use crate::exchange_tests::{FILE, TOKEN, background, library};

fn team_link() -> String {
    format!("figcraft://join?host=127.0.0.1:47910&file={FILE}&team=1")
}

fn resolved(file: &str) -> ServerMsg {
    ServerMsg::Resolved { file: file.into(), token: TOKEN.into() }
}

#[test]
fn a_team_list_link_asks_for_the_files_link_then_opens_its_library() {
    let req = NetRequest::Library { link: team_link(), req: LibraryReq::Usage };
    let ready = library(LibraryReply::Ready { access: Access::View });
    let (reply, sent) = background(req, &[resolved(FILE), ready, library(LibraryReply::Usage(Vec::new()))]);
    assert!(matches!(reply, NetReply::Library(Ok(LibraryReply::Usage(_)))), "{reply:?}");
    assert!(
        matches!(sent.as_slice(), [ClientMsg::ResolveTeam(t), ClientMsg::OpenLibrary(o), ClientMsg::Library(_)] if t.file == FILE && o.file == FILE && o.token == TOKEN),
        "{sent:?}"
    );
}

#[test]
fn a_team_list_answer_about_another_file_or_a_refusal_opens_nothing() {
    let req = || NetRequest::Library { link: team_link(), req: LibraryReq::Usage };
    let (reply, sent) = background(req(), &[resolved("fedcba9876543210")]);
    assert!(matches!(reply, NetReply::Library(Err(e)) if e.contains("team list")));
    assert!(!sent.iter().any(|m| matches!(m, ClientMsg::OpenLibrary(_))));
    let (reply, _) = background(req(), &[ServerMsg::Refused { reason: "that file isn't shared now".into() }]);
    assert!(matches!(reply, NetReply::Library(Err(e)) if e.contains("isn't shared")));
    // A join code still isn't a library's link.
    let code = NetRequest::Library { link: "figcraft://join?server=ws://127.0.0.1:47910/&code=K7M2QX9TD".into(), req: LibraryReq::Usage };
    let Some(Next::Done(events, None)) = exchange::background(1, code) else { panic!("not answered at once") };
    assert!(matches!(events.as_slice(), [Event::Net { reply, .. }] if matches!(**reply, NetReply::Library(Err(_)))));
}
