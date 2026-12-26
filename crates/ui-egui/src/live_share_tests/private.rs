//! Private sessions in the Share popover and on the canvas: the invite, who waits, and what the
//! host is shown before they answer.

use egui::{Event, Key, PointerButton};
use figcraft_engine::live::{Access, Event as LiveEvent, Knock};
use serde_json::json;

use super::{click, harness, key, open};
use crate::live_tests::{Harness, has_text, text_center, texts};

/// Someone waiting with an invite for `access`.
fn knock(id: u32, access: Access, shows_code: bool) -> Knock {
    Knock { id, name: "Hana".into(), address: "10.0.0.7".into(), access, code: Some("1234 5678".into()), shows_code }
}

/// A private session: an invite link and no code, and whoever waits shows on the canvas with the
/// code to compare, also while the popover is closed, until they are answered.
#[test]
fn a_private_session_shows_who_waits_until_they_are_answered() {
    let (mut h, script) = harness();
    let shapes = open(&mut h);
    let shapes = click(&mut h, &shapes, "Private");
    let shapes = click(&mut h, &shapes, "Start sharing");
    assert!(script.lock().unwrap().hosted.iter().all(|o| o.private));
    let shared = |h: &Harness| crate::live::inspect(&h.app)["share"].clone();
    assert_eq!(shared(&h), json!({"via": "private", "access": "edit", "shared": true}));
    h.app.session.execute("collab.invite", &json!({"access": "view"})).unwrap();
    assert_eq!(shared(&h)["access"], "view", "the invite shown");
    h.app.session.execute("collab.invite", &json!({"access": "edit"})).unwrap();
    assert!(has_text(&shapes, "Invite link (Can edit)") && has_text(&shapes, "Invite to view") && !has_text(&shapes, "Copy code"));
    // Other networks: only when asked, and a router that refuses says why.
    assert!(script.lock().unwrap().outside.is_empty());
    let shapes = click(&mut h, &shapes, "Let people on other networks join");
    assert!(script.lock().unwrap().outside == [true] && has_text(&shapes, "Asking your router…"));
    script.lock().unwrap().events.push(LiveEvent::Outside { attempt: 1, result: Err("UPnP is off".into()) });
    assert!(has_text(&h.frames(3), "Your router didn't open it: UPnP is off"));
    key(&mut h, Key::Escape);
    h.frames(3);
    script.lock().unwrap().events.push(LiveEvent::Lobby { waiting: vec![knock(1, Access::Edit, true)], closed: vec![] });
    let shapes = h.frames(3);
    assert!(has_text(&shapes, "Hana asks to join") && has_text(&shapes, "Their code must be 1234 5678"));
    click(&mut h, &shapes, "Let in");
    assert_eq!(script.lock().unwrap().answered, [(1, true)]);
    // An older app shows its person no code: the host isn't told to expect one.
    script.lock().unwrap().events.push(LiveEvent::Lobby { waiting: vec![knock(2, Access::Edit, false)], closed: vec![1] });
    let shapes = h.frames(3);
    assert!(
        has_text(&shapes, "Their FigCraft is too old to show a code: make sure it is them another way.")
            && !has_text(&shapes, "Their code must be 1234 5678")
    );
    click(&mut h, &shapes, "Turn away");
    assert_eq!(script.lock().unwrap().answered.last(), Some(&(2, false)));
    assert!(!has_text(&h.frames(3), "Hana asks to join"));
}

/// Let in always has what it grants beside it, on the canvas banner and in the popover: the
/// label of the waiting person's invite, and no other level's. The default invite is to edit, so
/// a label that followed the invite on offer, not the person, would fail for the other two.
#[test]
fn let_in_shows_the_access_it_grants_on_the_canvas_and_in_the_popover() {
    const LABELS: [(Access, &str); 3] = [(Access::Edit, "Can edit"), (Access::Comment, "Can comment"), (Access::View, "Can view")];
    for (access, label) in LABELS {
        let (mut h, script) = harness();
        let shapes = open(&mut h);
        let shapes = click(&mut h, &shapes, "Private");
        click(&mut h, &shapes, "Start sharing");
        key(&mut h, Key::Escape);
        h.frames(3);
        script.lock().unwrap().events.push(LiveEvent::Lobby { waiting: vec![knock(1, access, true)], closed: vec![] });
        // The popover is closed, so the first is the banner alone. Opened, the popover has its
        // own row for the same person.
        let banner = h.frames(3);
        let popover = open(&mut h);
        assert!(has_text(&popover, "Waiting to be let in"));
        for (place, shapes) in [("banner", &banner), ("popover", &popover)] {
            let placed: Vec<_> = texts(shapes).into_iter().filter(|(text, _, _)| text == "Let in").collect();
            assert!(!placed.is_empty(), "{place}: Let in shows");
            for (_, at, size) in placed {
                let decision = at + size / 2.0;
                let beside = |text: &str| {
                    texts(shapes).into_iter().any(|(t, p, s)| t == text && ((p + s / 2.0).y - decision.y).abs() < 6.0 && p.x < decision.x)
                };
                for (_, other) in LABELS {
                    assert_eq!(beside(other), other == label, "{place}: {other} before Let in for someone who {label}");
                }
            }
        }
    }
}

/// The person in front stops waiting between the press on Let in and its release: the next person
/// moves into their place, and the click that was for someone else lets nobody in.
#[test]
fn a_press_on_let_in_doesnt_carry_over_to_the_next_person() {
    let (mut h, script) = harness();
    let shapes = open(&mut h);
    let shapes = click(&mut h, &shapes, "Private");
    click(&mut h, &shapes, "Start sharing");
    key(&mut h, Key::Escape);
    h.frames(3);
    let waiting = |ids: &[u32]| LiveEvent::Lobby { waiting: ids.iter().map(|id| knock(*id, Access::Edit, true)).collect(), closed: vec![] };
    script.lock().unwrap().events.push(waiting(&[1, 2]));
    let at = text_center(&h.frames(3), "Let in");
    let button = |pressed| {
        vec![Event::PointerMoved(at), Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() }]
    };
    h.frame(button(true));
    script.lock().unwrap().events.push(waiting(&[2]));
    h.frames(2);
    h.frame(button(false));
    h.frames(2);
    assert_eq!(script.lock().unwrap().answered, []);
    // A whole click on who is in front now answers them.
    let shapes = h.frames(1);
    click(&mut h, &shapes, "Let in");
    assert_eq!(script.lock().unwrap().answered, [(2, true)]);
}

/// Two files, each in a private session of its own, each with someone waiting as request 1 (every
/// session numbers its requests from one). The host presses Let in on one file's banner and the
/// other file comes to the front before the release: its banner sits in the same place, and the
/// click that was for someone else lets nobody in.
#[test]
fn a_press_on_let_in_doesnt_carry_over_to_another_files_session() {
    let (mut h, script) = harness();
    let share = |h: &mut Harness| {
        h.app.session.execute("collab.share", &json!({"via": "private"})).unwrap();
        script.lock().unwrap().events.push(LiveEvent::Lobby { waiting: vec![knock(1, Access::Edit, true)], closed: vec![] });
        h.frames(3)
    };
    share(&mut h);
    let first = h.app.session.live().id;
    h.app.session.execute("file.new", &json!({})).unwrap();
    let at = text_center(&share(&mut h), "Let in");
    assert_ne!(h.app.session.live().id, first, "each file has a session of its own");
    let button = |pressed| {
        vec![Event::PointerMoved(at), Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() }]
    };
    h.frame(button(true));
    h.app.session.execute("doc.switch", &json!({"index": 0})).unwrap();
    let other = h.frames(2);
    assert_eq!(text_center(&other, "Let in"), at, "the other file's banner is under the pointer");
    h.frame(button(false));
    h.frames(2);
    let answered = script.lock().unwrap().answered.clone();
    assert_eq!(answered, [], "nobody on the other file was looked at");
    // A whole click on the file in front answers its own person: request 1 of that file's
    // session, not the other file's request 1.
    let shapes = h.frames(1);
    click(&mut h, &shapes, "Let in");
    let answered = script.lock().unwrap().answered.clone();
    let answered_in = script.lock().unwrap().answered_in.clone();
    assert_eq!((answered, answered_in), (vec![(1, true)], vec![first]));
}
