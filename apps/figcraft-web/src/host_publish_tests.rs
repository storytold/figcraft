//! `figcraft:publish`: which requests start, and the answer the page gets.

use figcraft_engine::live::{Live, Published, Status};

use crate::host_publish::{BUSY, CANCELLED, ELSEWHERE, ENDED, NO_DOCUMENT, NO_SERVER, Reply, Waiting, clean_name, start};

const SERVER: &str = "wss://team.example/";
const DOC: u64 = 7;

/// A request for document [`DOC`] on [`SERVER`], made when session 2 was the newest.
fn waiting() -> Waiting {
    start(Some(SERVER), Some(DOC), false, 2).unwrap()
}

/// Session `id` publishing document `doc` to `server`, as `collab.publish` opens it.
fn publishing(id: u64, doc: u64, server: &str) -> Live {
    let mut l = Live::default();
    l.id = id;
    l.status = Status::Connecting;
    l.doc_uid = Some(doc);
    l.tab = Some(doc);
    l.server = server.to_string();
    l
}

fn published(mut l: Live) -> Live {
    l.status = Status::Live;
    l.published = Some(Published {
        server: l.server.clone(),
        file: "f1".into(),
        name: "Poster".into(),
        edit: "figcraft://join?server=wss://team.example/&file=f1&token=e".into(),
        view: "figcraft://join?server=wss://team.example/&file=f1&token=v".into(),
        owner: Some("owner-token".into()),
        expires: None,
    });
    l
}

fn error(e: &str) -> Option<Reply> {
    Some(Reply::Error(e.to_string()))
}

#[test]
fn refused_requests_say_why() {
    assert_eq!(start(None, Some(DOC), false, 0), Err(NO_SERVER));
    assert_eq!(start(Some(SERVER), None, false, 0), Err(NO_DOCUMENT));
    assert_eq!(start(Some(SERVER), Some(DOC), true, 0), Err(BUSY), "one request waits at a time");
}

#[test]
fn closing_the_dialog_without_publishing_cancels() {
    let mut w = waiting();
    assert_eq!(w.step(true, &[]), None, "the user is still reading the dialog");
    // An older session of the same document is not this publish.
    let old = published(publishing(2, DOC, SERVER));
    assert_eq!(w.step(false, [&old]), error(CANCELLED));
}

#[test]
fn another_documents_publish_is_not_the_answer() {
    let mut w = waiting();
    let other = publishing(3, DOC + 1, SERVER);
    assert_eq!(w.step(false, [&other]), error(CANCELLED));
}

#[test]
fn the_page_gets_the_links_once_the_server_has_the_file() {
    let mut w = waiting();
    let started = publishing(3, DOC, SERVER);
    assert_eq!(w.step(false, [&started]), None, "on its way to the server");
    let done = published(started);
    let Some(Reply::Published { file, name, edit, view }) = w.step(false, [&done]) else { panic!("no links") };
    assert_eq!((file.as_str(), name.as_str()), ("f1", "Poster"));
    assert!(edit.contains("token=e") && view.contains("token=v"), "the edit and view links, not the owner token");
}

#[test]
fn the_page_server_with_its_key_is_the_same_server() {
    let mut w = waiting();
    let keyed = published(publishing(3, DOC, "wss://team.example?key=k"));
    assert!(matches!(w.step(false, [&keyed]), Some(Reply::Published { .. })));
}

#[test]
fn a_publish_to_another_server_tells_the_page_nothing_of_it() {
    let mut w = waiting();
    let elsewhere = published(publishing(3, DOC, "wss://other.example/"));
    assert_eq!(w.step(false, [&elsewhere]), error(ELSEWHERE));
}

#[test]
fn a_failed_or_ended_publish_answers_with_an_error() {
    let mut w = waiting();
    let mut failed = publishing(3, DOC, SERVER);
    assert_eq!(w.step(false, [&failed]), None);
    failed.status = Status::Failed { reason: "the server refused the file".into() };
    assert_eq!(w.step(false, [&failed]), error("the server refused the file"));

    let mut w = waiting();
    let started = publishing(3, DOC, SERVER);
    assert_eq!(w.step(false, [&started]), None);
    assert_eq!(w.step(false, &[]), error(ENDED), "its session went away");
}

#[test]
fn request_names_are_cleaned() {
    assert_eq!(clean_name(None), "");
    assert_eq!(clean_name(Some("  Team\nposter ")), "Teamposter");
    assert!(clean_name(Some(&"x".repeat(10_000))).chars().count() < 10_000);
}
