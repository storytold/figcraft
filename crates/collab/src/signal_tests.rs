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
    vec![
        (id, Signal::ready()),
        (id, Signal::ready_for(Signal::NODE_GUID)),
        (id, Signal::ready_for(Signal::REPEAT)),
        (id, Signal::ready_for(Signal::HIGH_FIVE)),
    ]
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
    // Everyone who reads high-fives sees the raised hand, the one it is raised to and its sender
    // too (the sender shows the server's verdict like everyone else).
    for to in [a, b, c] {
        assert_eq!(signals(&out, to), vec![(a, Signal::high_five(b))], "client {to}");
    }
    assert_eq!(signals(&out, b)[0].1.high_five_of(), Some((b, false)));
    // The other raises one back in time: the server says it is the high-five, to everyone.
    let out = s.receive(b, ClientMsg::Signal(Signal::high_five(a)));
    for to in [a, b, c] {
        assert_eq!(signals(&out, to), vec![(b, Signal::high_five_clap(a))], "client {to}");
    }
    assert_eq!(Signal::high_five_clap(a).high_five_of(), Some((a, true)));
}

#[test]
fn the_server_decides_whether_hands_meet_in_time() {
    let mut s = server();
    let (a, _) = s.join(hello(&client_version())).unwrap();
    let (b, _) = s.join(hello(&client_version())).unwrap();
    let (c, _) = s.join(hello(&client_version())).unwrap();
    let ms = std::time::Duration::from_millis;
    let wait = ms(Signal::HIGH_FIVE_WAIT_MS);
    let t0 = std::time::Instant::now() + wait * 10;
    // Raised back within the wait, on the server's clock: met.
    assert_eq!(s.high_five_ok(a, b, t0), Some(false));
    assert_eq!(s.high_five_ok(b, a, t0 + wait - ms(1)), Some(true));
    // A hand that met can't meet another: a's next hand to b waits.
    assert_eq!(s.high_five_ok(a, b, t0 + wait), Some(false));
    // Raised back once the wait is over: not met, however the two reach the clients.
    assert_eq!(s.high_five_ok(c, a, t0 + wait * 3), Some(false));
    assert_eq!(s.high_five_ok(a, c, t0 + wait * 4), Some(false));
    // Raised back to someone else than who raised theirs: not met.
    assert_eq!(s.high_five_ok(b, c, t0 + wait * 5), Some(false));
    assert_eq!(s.high_five_ok(c, a, t0 + wait * 5 + ms(500)), Some(false));
    // On a session running on the real clock:
    let mut s = server();
    let (a, _) = s.join(hello(&client_version())).unwrap();
    let (b, _) = s.join(hello(&client_version())).unwrap();
    // A client can't claim the high-five itself: the server writes its own verdict.
    let out = s.receive(a, ClientMsg::Signal(Signal::high_five_clap(b)));
    assert_eq!(signals(&out, b), vec![(a, Signal::high_five(b))]);
    // After someone leaves, a newcomer and someone already there still meet on the server's clock.
    s.leave(a);
    let (d, _) = s.join(hello(&client_version())).unwrap();
    assert_eq!(signals(&s.receive(b, ClientMsg::Signal(Signal::high_five(d))), d), vec![(b, Signal::high_five(d))]);
    assert_eq!(signals(&s.receive(d, ClientMsg::Signal(Signal::high_five(b))), b), vec![(d, Signal::high_five_clap(b))]);
}

#[test]
fn a_hand_raised_to_someone_who_left_never_meets() {
    let mut s = server();
    let (a, _) = s.join(hello(&client_version())).unwrap();
    let (_, out) = s.join(hello(&client_version())).unwrap();
    let Some(Outgoing::To(_, welcome)) = out.into_iter().next() else { panic!("no welcome") };
    let mut b = Client::join(welcome).unwrap();
    let ms = std::time::Duration::from_millis;
    let t0 = std::time::Instant::now() + ms(Signal::HIGH_FIVE_WAIT_MS) * 10;
    assert_eq!(s.high_five_ok(a, b.id(), t0), Some(false));
    // B drops out and resumes under its id within the wait: the clients took a's hand down when
    // b left, so b's raised back is no high-five.
    s.leave(b.id());
    let ClientMsg::Hello(h) = b.reconnect(hello(&client_version())) else { panic!("not a hello") };
    assert_eq!(s.join(h).unwrap().0, b.id());
    assert_eq!(s.high_five_ok(a, b.id(), t0 + ms(500)), None, "a keeps its gap");
    assert_eq!(s.high_five_ok(b.id(), a, t0 + ms(1500)), Some(false));
}

#[test]
fn high_fives_reach_only_clients_that_announce_them() {
    let mut s = server();
    let (a, _) = s.join(hello(&client_version())).unwrap();
    // A client from after signals but before high-fives: told signals (and layer tokens) may be
    // sent, nothing more.
    let (older, out) = s.join(hello("0.4.0 signals")).unwrap();
    assert_eq!(signals(&out, older), vec![(older, Signal::ready()), (older, Signal::ready_for(Signal::NODE_GUID))]);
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
    assert!(s.high_five_ok(a, b, t0).is_some());
    assert!(s.high_five_ok(a, b, t0 + gap / 2).is_none());
    assert!(s.high_five_ok(a, b, t0 + gap - std::time::Duration::from_millis(1)).is_none());
    assert!(s.high_five_ok(a, b, t0 + gap).is_some());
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

#[test]
fn branch_cursors_are_ephemeral_and_validated() {
    use crate::message::BranchCursor;
    let mut s = server();
    let (a, _) = s.join(hello(&client_version())).unwrap();
    let (b, _) = s.join(hello(&client_version())).unwrap();
    let mut relay = |sig| signals(&s.receive(a, ClientMsg::Signal(sig)), b);
    for point in [None, Some((figcraft_doc::NodeId(1), 3.5, -1.0))] {
        let c = BranchCursor { branch: "review_A-1".into(), point };
        let sent = Signal::branch_cursor(Some(&c));
        assert_eq!(sent.branch_cursor_of(), Some(c));
        assert_eq!(relay(sent.clone()), vec![(a, sent)]);
    }
    let clear = Signal::branch_cursor(None);
    assert_eq!(relay(clear.clone()), vec![(a, clear)]);
    for text in ["#", "a 2", "a 2 NaN 4", "a 2 3 inf", "a 2 3 4 extra", &"x".repeat(65)] {
        assert!(relay(Signal { kind: Signal::BRANCH_CURSOR.into(), text: text.into() }).is_empty());
    }
    let (c, out) = s.join(hello(&client_version())).unwrap();
    assert!(signals(&out, c).iter().all(|(_, sig)| sig.kind != Signal::BRANCH_CURSOR));
}
