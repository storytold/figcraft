//! Signals (cursor chat, spotlight, emotes, high-fives): who gets them, how the server cleans them, and what a
//! newcomer is told.

use figcraft_doc::Document;

use crate::message::{ClientMsg, Hello, ServerMsg, Signal, client_version, reads_high_fives, reads_signals};
use crate::{Client, Limits, Outgoing, Server};

fn hello(version: &str) -> Hello {
    let ClientMsg::Hello(h) = Client::hello("f", "", "Ada", "#FF8800") else { panic!("not a hello") };
    Hello { client_version: version.into(), ..h }
}

fn server() -> Server {
    Server::new(Document::new("Shared"), "", Limits::default())
}

/// The signals among `out` for client `to`, as (from, signal).
fn signals(out: &[Outgoing], to: u32) -> Vec<(u32, Signal)> {
    out.iter()
        .filter_map(|o| match o {
            Outgoing::To(t, ServerMsg::Signal { client_id, signal }) if *t == to => Some((*client_id, signal.clone())),
            Outgoing::All(ServerMsg::Signal { .. }) | Outgoing::Others(_, ServerMsg::Signal { .. }) => panic!("signals go to readers only"),
            _ => None,
        })
        .collect()
}

/// What a client of this version hears about itself after its welcome: signals may be sent, and
/// high-fives too.
fn readies(id: u32) -> Vec<(u32, Signal)> {
    vec![(id, Signal::ready()), (id, Signal::ready_for(Signal::HIGH_FIVE))]
}

#[test]
fn the_client_version_announces_signals() {
    assert!(reads_signals(&client_version()));
    assert!(reads_signals("0.4.0 signals"));
    assert!(!reads_signals("0.3.1"));
    assert!(!reads_signals("0.3.1 signalsx"));
    assert!(reads_high_fives(&client_version()));
    assert!(!reads_high_fives("0.4.0 signals"), "signals alone don't take high-fives");
    assert!(!reads_high_fives("0.4.0 high-fives"), "nor high-fives without signals");
}

#[test]
fn only_clients_that_read_signals_get_them() {
    let mut s = server();
    let (new, out) = s.join(hello(&client_version())).unwrap();
    assert_eq!(signals(&out, new), readies(new), "the server says it takes signals and high-fives, after the welcome");
    assert!(matches!(out.first(), Some(Outgoing::To(_, ServerMsg::Welcome { .. }))));
    let (old, out) = s.join(hello("0.3.1")).unwrap();
    assert!(signals(&out, old).is_empty(), "an older client can't read them");
    let (other, _) = s.join(hello(&client_version())).unwrap();
    // The old client's chat reaches the readers; nothing goes back to it or to the sender.
    let out = s.receive(old, ClientMsg::Signal(Signal::chat("hi")));
    assert_eq!(signals(&out, new), vec![(old, Signal::chat("hi"))]);
    assert_eq!(signals(&out, other), vec![(old, Signal::chat("hi"))]);
    assert_eq!(out.len(), 2);
    let out = s.receive(new, ClientMsg::Signal(Signal::chat("yo")));
    assert!(signals(&out, old).is_empty() && signals(&out, new).is_empty());
    assert_eq!(signals(&out, other), vec![(new, Signal::chat("yo"))]);
    // Gone: no more signals for it.
    s.leave(other);
    assert!(s.receive(new, ClientMsg::Signal(Signal::chat("still here?"))).is_empty());
}

#[test]
fn signals_are_cleaned_and_unknown_ones_dropped() {
    let mut s = server();
    let (a, _) = s.join(hello(&client_version())).unwrap();
    let (b, _) = s.join(hello(&client_version())).unwrap();
    let send = |s: &mut Server, sig: Signal| signals(&s.receive(a, ClientMsg::Signal(sig)), b);
    // Control characters become spaces; long messages are cut to the limit (in characters).
    let got = send(&mut s, Signal::chat("one\ntwo\u{7}\u{202e}"));
    assert_eq!(got[0].1.text, "one two \u{202e}");
    let long = "é".repeat(300);
    let got = send(&mut s, Signal::chat(&long));
    assert_eq!(got[0].1.text.chars().count(), Signal::MAX_CHAT);
    // Blank is closed.
    assert_eq!(send(&mut s, Signal::chat(" \t ")), vec![(a, Signal::chat(""))]);
    // Unknown kinds, oversized ones, a client's "ready" and malformed spotlights go nowhere.
    for junk in [
        Signal { kind: "fistBump".into(), text: String::new() },
        Signal { kind: "chat".into(), text: "x".repeat(Signal::MAX_BYTES * 4) },
        Signal::ready(),
        Signal { kind: "spotlight".into(), text: "yes".into() },
        Signal { kind: String::new(), text: String::new() },
    ] {
        assert!(s.receive(a, ClientMsg::Signal(junk.clone())).is_empty(), "{junk:?}");
    }
}

#[test]
fn emotes_pass_on_only_when_they_read_as_a_kind_and_a_finite_point() {
    let mut s = server();
    let (a, _) = s.join(hello(&client_version())).unwrap();
    let (b, _) = s.join(hello(&client_version())).unwrap();
    let heart = Signal::emote("heart", figcraft_doc::NodeId(7), 12.5, -40.0);
    let got = signals(&s.receive(a, ClientMsg::Signal(heart.clone())), b);
    assert_eq!(got, vec![(a, heart)]);
    assert_eq!(got[0].1.emote_of(), Some(("heart", figcraft_doc::NodeId(7), 12.5, -40.0)));
    let emote = |text: &str| Signal { kind: Signal::EMOTE.into(), text: text.into() };
    for junk in [emote("heart 7 NaN 0"), emote("heart 7 1 inf"), emote("he<3 7 1 1"), emote("heart 7 1"), emote("heart 7 1 1 1"), emote("")] {
        assert!(s.receive(a, ClientMsg::Signal(junk.clone())).is_empty(), "{junk:?}");
    }
}

#[test]
fn a_high_five_to_someone_in_the_session_is_passed_on() {
    let mut s = server();
    let (a, _) = s.join(hello(&client_version())).unwrap();
    let (b, _) = s.join(hello(&client_version())).unwrap();
    let (c, _) = s.join(hello(&client_version())).unwrap();
    let out = s.receive(a, ClientMsg::Signal(Signal { kind: "highFive".into(), text: b.to_string() }));
    // Everyone who reads signals sees the raised hand, the one it is raised to too.
    assert_eq!(signals(&out, b), vec![(a, Signal::high_five(b))]);
    assert_eq!(signals(&out, c), vec![(a, Signal::high_five(b))]);
    assert!(signals(&out, a).is_empty());
    assert_eq!(signals(&out, b)[0].1.high_five_of(), Some(b));
    // The other raises one back: a high-five on every screen.
    let out = s.receive(b, ClientMsg::Signal(Signal::high_five(a)));
    assert_eq!(signals(&out, a), vec![(b, Signal::high_five(a))]);
}

#[test]
fn high_fives_reach_only_clients_that_announce_them() {
    let mut s = server();
    let (a, _) = s.join(hello(&client_version())).unwrap();
    // A client from after signals but before high-fives: told signals may be sent, nothing more.
    let (older, out) = s.join(hello("0.4.0 signals")).unwrap();
    assert_eq!(signals(&out, older), vec![(older, Signal::ready())]);
    // One from before signals hears nothing.
    let (oldest, out) = s.join(hello("0.3.1")).unwrap();
    assert!(signals(&out, oldest).is_empty());
    let (b, _) = s.join(hello(&client_version())).unwrap();
    // A's hand to the older client: everyone who reads high-fives sees it, the older ones don't.
    let out = s.receive(a, ClientMsg::Signal(Signal::high_five(older)));
    assert_eq!(signals(&out, b), vec![(a, Signal::high_five(older))]);
    assert!(signals(&out, older).is_empty() && signals(&out, oldest).is_empty());
    // Their other signals still reach the older signal reader.
    assert_eq!(signals(&s.receive(a, ClientMsg::Signal(Signal::chat("hi"))), older).len(), 1);
    // A client that didn't announce high-fives can't send one either.
    assert!(s.receive(older, ClientMsg::Signal(Signal::high_five(a))).is_empty());
    assert!(s.receive(oldest, ClientMsg::Signal(Signal::high_five(a))).is_empty());
    // Nor can a client pass a "ready for high-fives" on as its own.
    assert!(s.receive(b, ClientMsg::Signal(Signal::ready_for(Signal::HIGH_FIVE))).is_empty());
    // An older client's cleaning drops the new ready (it reads only the plain one).
    let new_ready = Signal::ready_for(Signal::HIGH_FIVE);
    assert_eq!(new_ready.clone().clean(), Some(new_ready));
    assert_eq!(Signal { kind: Signal::READY.into(), text: "fistBump".into() }.clean(), None);
}

#[test]
fn malformed_high_fives_go_nowhere() {
    let mut s = server();
    let (a, _) = s.join(hello(&client_version())).unwrap();
    let (b, _) = s.join(hello(&client_version())).unwrap();
    let five = |text: &str| Signal { kind: Signal::HIGH_FIVE.into(), text: text.into() };
    // Not a client id, nobody in the session, or yourself.
    for junk in [five(""), five("-1"), five("+2"), five("2 "), five("x"), five("99999999999"), five("77"), Signal::high_five(a)] {
        assert!(s.receive(a, ClientMsg::Signal(junk.clone())).is_empty(), "{junk:?}");
    }
    // Someone who left can't be high-fived.
    let (c, _) = s.join(hello(&client_version())).unwrap();
    s.leave(c);
    assert!(s.receive(a, ClientMsg::Signal(Signal::high_five(c))).is_empty());
    // Malformed ones didn't count against the rate limit.
    assert_eq!(signals(&s.receive(a, ClientMsg::Signal(Signal::high_five(b))), b).len(), 1);
}

#[test]
fn high_fives_too_frequent_are_dropped() {
    let mut s = server();
    let (a, _) = s.join(hello(&client_version())).unwrap();
    let (b, _) = s.join(hello(&client_version())).unwrap();
    assert_eq!(signals(&s.receive(a, ClientMsg::Signal(Signal::high_five(b))), b).len(), 1);
    // Right away again: dropped, without closing anything; the other person isn't held back.
    assert!(s.receive(a, ClientMsg::Signal(Signal::high_five(b))).is_empty());
    assert_eq!(signals(&s.receive(b, ClientMsg::Signal(Signal::high_five(a))), a).len(), 1);
    // Other signals still pass.
    assert_eq!(signals(&s.receive(a, ClientMsg::Signal(Signal::chat("hi"))), b).len(), 1);
    // The gap, measured on the server's clock.
    let gap = std::time::Duration::from_millis(Signal::HIGH_FIVE_GAP_MS);
    let t0 = std::time::Instant::now() + gap * 10;
    assert!(s.high_five_ok(a, b, t0));
    assert!(!s.high_five_ok(a, b, t0 + gap / 2));
    assert!(!s.high_five_ok(a, b, t0 + gap - std::time::Duration::from_millis(1)));
    assert!(s.high_five_ok(a, b, t0 + gap));
    // Leaving forgets it: a client id coming back isn't held to it.
    s.leave(a);
    let (a2, _) = s.join(hello(&client_version())).unwrap();
    assert_eq!(signals(&s.receive(a2, ClientMsg::Signal(Signal::high_five(b))), b).len(), 1);
}

#[test]
fn a_newcomer_learns_who_spotlights() {
    let mut s = server();
    let (a, _) = s.join(hello(&client_version())).unwrap();
    s.receive(a, ClientMsg::Signal(Signal::spotlight(true)));
    let (b, out) = s.join(hello(&client_version())).unwrap();
    assert_eq!(signals(&out, b), [readies(b), vec![(a, Signal::spotlight(true))]].concat());
    // Someone else's spotlight takes over; stopping one that isn't current changes nothing.
    s.receive(b, ClientMsg::Signal(Signal::spotlight(true)));
    s.receive(a, ClientMsg::Signal(Signal::spotlight(false)));
    let (c, out) = s.join(hello(&client_version())).unwrap();
    assert_eq!(signals(&out, c), [readies(c), vec![(b, Signal::spotlight(true))]].concat());
    // The presenter leaving ends it.
    s.leave(b);
    let (d, out) = s.join(hello(&client_version())).unwrap();
    assert_eq!(signals(&out, d), readies(d));
    // Stopping it does too.
    s.receive(c, ClientMsg::Signal(Signal::spotlight(true)));
    s.receive(c, ClientMsg::Signal(Signal::spotlight(false)));
    let (e, out) = s.join(hello(&client_version())).unwrap();
    assert_eq!(signals(&out, e), readies(e));
}

#[test]
fn signals_never_reach_the_document_or_the_log() {
    let mut s = server();
    s.journaling(true);
    let (a, _) = s.join(hello(&client_version())).unwrap();
    s.take_journal();
    let seq = s.seq();
    let before = s.state().unwrap();
    s.receive(a, ClientMsg::Signal(Signal::chat("hello")));
    s.receive(a, ClientMsg::Signal(Signal::spotlight(true)));
    let (b, _) = s.join(hello(&client_version())).unwrap();
    s.take_journal();
    s.receive(a, ClientMsg::Signal(Signal::high_five(b)));
    assert_eq!(s.seq(), seq);
    let after = s.state().unwrap();
    assert_eq!(after.snapshot, before.snapshot);
    assert_eq!(after.log, before.log);
    assert!(s.take_journal().is_empty(), "nothing for the store to keep");
}
