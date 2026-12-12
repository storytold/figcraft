//! Comment links: a commenter sees everything and may change comment threads (add, reply, react,
//! resolve, remove, reorder), but a batch that changes anything else is refused with the reason
//! and rolled back; a client that can't read comment links joins with one as a viewer, managing
//! clients that can't read them get them listed as view links, and a level this build doesn't know
//! reads as view.

use figcraft_doc::{Comment, Document, Message, NodeKind};

use crate::change::{Change, DocProp, Entry, Json, Prop};
use crate::message::{
    self, Access, AdminReply, ClientMsg, Hello, LinkInfo, NewLink, ServerMsg, WIRE_VERSION, decode, decode_json, encode, encode_json,
};
use crate::sim_tests::base;
use crate::{COMMENT_ONLY, Client, Limits, NoRecompute, Outgoing, Server};

fn hello(client_version: &str) -> Hello {
    let ClientMsg::Hello(mut h) = Client::hello("f", "", "Ada", "#FF8800") else { panic!("not a hello") };
    h.client_version = client_version.into();
    h
}

fn join_as(s: &mut Server, access: Access, client_version: &str) -> Client {
    let (_, out) = s.join_as(hello(client_version), access).unwrap();
    let Some(Outgoing::To(_, welcome)) = out.into_iter().next() else { panic!("no welcome") };
    Client::join(welcome).unwrap()
}

/// `c` edits its copy with `f`; the server's answer, delivered to everyone in `all`.
fn send(s: &mut Server, c: &mut Client, f: impl FnOnce(&mut Document), all: &mut [&mut Client]) -> Vec<Outgoing> {
    let mut d = c.document().clone();
    f(&mut d);
    let m = c.edit(&d).unwrap().expect("a change");
    let out = s.receive(c.id(), m);
    for o in &out {
        let m = match o {
            Outgoing::All(m) => m,
            Outgoing::To(t, m) if *t == c.id() => m,
            _ => continue,
        };
        c.receive(m.clone(), &NoRecompute).unwrap();
        for other in all.iter_mut() {
            if matches!(o, Outgoing::All(_)) {
                other.receive(m.clone(), &NoRecompute).unwrap();
            }
        }
    }
    out
}

fn accepted(out: &[Outgoing]) -> bool {
    matches!(out, [Outgoing::All(ServerMsg::Changes(_))])
}

fn refused(out: &[Outgoing]) -> bool {
    matches!(out, [Outgoing::To(_, ServerMsg::Reject { reason, .. })] if reason == COMMENT_ONLY)
}

fn comment(id: u64, d: &Document, text: &str) -> Comment {
    let page = d.first_page().unwrap();
    Comment {
        id,
        page,
        x: 10.0,
        y: 20.0,
        anchor: None,
        area: None,
        first: Message::new("Cy", text, 0),
        resolved: false,
        replies: vec![],
        read_by: None,
    }
}

#[test]
fn a_commenter_changes_comment_threads_and_nothing_else() {
    let mut s = Server::new(base(), "", Limits::default());
    let mut editor = join_as(&mut s, Access::Edit, &message::client_version());
    let mut cy = join_as(&mut s, Access::Comment, &message::client_version());
    assert_eq!(cy.access(), Access::Comment, "the welcome says what the client may do");
    let page = s.document().first_page().unwrap();
    // A new thread reaches everyone; so do a reply, a resolve and a reaction to it.
    let out = send(
        &mut s,
        &mut cy,
        |d| {
            let id = d.new_comment_id();
            let c = comment(id, d, "Bigger logo?");
            d.comments.push(c);
        },
        &mut [&mut editor],
    );
    assert!(accepted(&out), "{out:?}");
    assert_eq!(editor.document().comments.len(), 1);
    let out = send(
        &mut s,
        &mut cy,
        |d| {
            let c = &mut d.comments[0];
            c.replies.push(Message::new("Cy", "Or a darker one", 1));
            c.resolved = true;
            c.first.react("👍", "Cy", None);
        },
        &mut [&mut editor],
    );
    assert!(accepted(&out), "{out:?}");
    assert_eq!(s.document().comments[0].replies.len(), 1);
    assert!(s.document().comments[0].resolved);
    // A layer, a page or any other change is refused with the reason and rolled back.
    let seq = s.seq();
    assert!(refused(&send(&mut s, &mut cy, |d| d.node_mut(page).unwrap().name = "Mine".into(), &mut [])));
    assert!(refused(&send(
        &mut s,
        &mut cy,
        |d| {
            d.create(page, NodeKind::Rectangle, "Card", 0.0, 0.0, 10.0, 10.0).unwrap();
        },
        &mut []
    )));
    assert!(refused(&send(&mut s, &mut cy, |d| d.name = "Renamed".into(), &mut [])));
    // So is a batch that sneaks an edit in beside a comment.
    assert!(refused(&send(
        &mut s,
        &mut cy,
        |d| {
            d.comments[0].resolved = false;
            d.node_mut(page).unwrap().name = "Mine".into();
        },
        &mut []
    )));
    assert_eq!(s.seq(), seq, "nothing accepted");
    assert_eq!(cy.view(), s.replica(), "the commenter's copy is the server's again");
    assert!(s.document().comments[0].resolved);
    // Removing a thread is a comment change too.
    assert!(accepted(&send(&mut s, &mut cy, |d| d.comments.clear(), &mut [&mut editor])));
    assert!(editor.document().comments.is_empty());
    // The editor still edits.
    assert!(accepted(&send(&mut s, &mut editor, |d| d.node_mut(page).unwrap().name = "Home".into(), &mut [&mut cy])));
    assert_eq!(cy.document().node(page).unwrap().name, "Home");
}

/// One pixel with a two-colour palette.
fn gif(red: u8) -> Vec<u8> {
    [b"GIF89a".as_slice(), &[1, 0, 1, 0, 0x80, 0, 0, red, 0, 0, 0, 0, 0, 0x2c, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, 0x44, 1, 0, 0x3b]].concat()
}

#[test]
fn a_commenter_sends_the_images_its_messages_attach_and_no_others() {
    use std::sync::Arc;

    use figcraft_doc::{Attachment, ImageData};

    let mut s = Server::new(base(), "", Limits::default());
    let mut editor = join_as(&mut s, Access::Edit, &message::client_version());
    let mut cy = join_as(&mut s, Access::Comment, &message::client_version());
    let image = |n: u8| {
        let bytes = gif(n);
        (crate::image_tests::sha256_hex(&bytes), ImageData::new(Arc::new(bytes), 1, 1))
    };
    let (key, data) = image(1);
    let out = send(
        &mut s,
        &mut cy,
        |d| {
            let mut c = comment(d.new_comment_id(), d, "Like this?");
            c.first.attachments.push(Attachment { image: key.clone(), width: 1, height: 1, name: "idea.gif".into() });
            d.comments.push(c);
            d.images.insert(key.clone(), data.clone());
        },
        &mut [&mut editor],
    );
    assert!(accepted(&out), "{out:?}");
    assert!(editor.document().images.contains_key(&key), "the attachment reaches the others");
    assert_eq!(editor.document().comments[0].first.attachments[0].image, key);
    for undo in [true, false] {
        let messages = if undo { cy.undo(&NoRecompute) } else { cy.redo(&NoRecompute) }.unwrap();
        assert!(!messages.is_empty());
        for message in messages {
            let out = s.receive(cy.id(), message);
            assert!(accepted(&out), "{out:?}");
            for event in out {
                if let Outgoing::All(msg) = event {
                    cy.receive(msg.clone(), &NoRecompute).unwrap();
                    editor.receive(msg, &NoRecompute).unwrap();
                }
            }
        }
        assert_eq!(editor.document().comments.is_empty(), undo);
        assert!(editor.document().images.contains_key(&key));
        assert_eq!(cy.document().comments, s.document().comments);
    }
    // An image no message attaches, or the removal of one, is no comment change.
    let (loose, loose_data) = image(2);
    assert!(refused(&send(&mut s, &mut cy, |d| drop(d.images.insert(loose.clone(), loose_data.clone())), &mut [])));
    assert!(refused(&send(&mut s, &mut cy, |d| drop(d.images.remove(&key)), &mut [])));
    assert!(refused(&send(
        &mut s,
        &mut cy,
        |d| {
            d.comments[0].first.text.push('!');
            d.images.get_mut(&key).unwrap().width += 1;
        },
        &mut []
    )));
    assert_eq!(s.document().images[&key].width, data.width);
    assert!(s.document().images.contains_key(&key) && !s.document().images.contains_key(&loose));
}

#[test]
fn live_attachment_validation_rejects_the_whole_batch_with_a_reason() {
    use figcraft_doc::{Attachment, ImageData};
    // A valid GIF with enough comment data to exceed the message limit when referenced twice.
    let mut large = gif(40);
    large.pop();
    large.extend_from_slice(&[0x21, 0xfe]);
    let block = [255u8; 256];
    while large.len() as u64 <= Attachment::MAX_BYTES / 2 {
        large.extend_from_slice(&block);
    }
    large.extend_from_slice(&[0, 0x3b]);
    let solid = craft_image_codecs::Image::from_u8(1, 1, craft_image_codecs::ChannelLayout::Rgb, vec![20, 40, 60]).unwrap();
    let mut png = craft_image_codecs::encode(&solid, craft_image_codecs::Format::Png, &Default::default()).unwrap();
    *png.last_mut().unwrap() ^= 1;
    assert_eq!(craft_image_codecs::decode(&png).unwrap().dimensions(), (1, 1));
    let mut jpeg = craft_image_codecs::encode(&solid, craft_image_codecs::Format::Jpeg, &Default::default()).unwrap();
    jpeg.pop();
    assert_eq!(craft_image_codecs::decode(&jpeg).unwrap().dimensions(), (1, 1));
    for (count, bytes, existing, access, reason) in [
        (1, png, false, Access::Comment, "damaged PNG"),
        (1, jpeg, false, Access::Comment, "truncated"),
        (1, b"broken".to_vec(), false, Access::Comment, "unreadable image"),
        (1, b"broken".to_vec(), true, Access::Edit, "unreadable image"),
        (Attachment::MAX_PER_MESSAGE + 1, gif(40), true, Access::Comment, "at most"),
        (2, large, true, Access::Comment, "20 MiB"),
    ] {
        let key = crate::image_tests::sha256_hex(&bytes);
        let image = ImageData::new(std::sync::Arc::new(bytes), 1, 1);
        let mut doc = base();
        let thread = comment(doc.new_comment_id(), &doc, "Review");
        doc.comments.push(thread);
        if existing {
            doc.images.insert(key.clone(), image.clone());
        }
        let mut s = Server::new(doc, "", Limits::default());
        let mut client = join_as(&mut s, access, &message::client_version());
        let seq = s.seq();
        let out = send(
            &mut s,
            &mut client,
            |doc| {
                let mut reply = Message::new("Cy", "See this", 1);
                reply.attachments = vec![Attachment { image: key.clone(), width: 1, height: 1, name: "idea.gif".into() }; count];
                doc.comments[0].replies.push(reply);
                if !existing {
                    doc.images.insert(key.clone(), image);
                }
            },
            &mut [],
        );
        assert!(matches!(&out[..], [Outgoing::To(_, ServerMsg::Reject { reason: why, .. })] if why.contains(reason)), "expected {reason}");
        assert_eq!(s.seq(), seq);
        assert!(s.document().comments[0].replies.is_empty());
        assert_eq!(s.document().images.contains_key(&key), existing);
    }
}

#[test]
fn legacy_read_receipt_cannot_remove_comment_attachments() {
    let mut doc = base();
    let mut thread = comment(doc.new_comment_id(), &doc, "Review");
    let bytes = gif(40);
    let image = crate::image_tests::sha256_hex(&bytes);
    doc.images.insert(image.clone(), figcraft_doc::ImageData::new(std::sync::Arc::new(bytes), 1, 1));
    thread.first.attachments.push(figcraft_doc::Attachment { image, width: 1, height: 1, name: "idea.gif".into() });
    thread.read_by = Some(vec!["Cy".into()]);
    doc.comments.push(thread.clone());
    let mut server = Server::new(doc, "", Limits::default());
    let mut old = join_as(&mut server, Access::Comment, "0.12.1 comments");
    let mut current = join_as(&mut server, Access::Edit, &message::client_version());
    let out = send(
        &mut server,
        &mut old,
        |doc| {
            doc.comments[0].read_by = Some(vec!["Ada".into()]);
            doc.comments[0].first.attachments.clear();
        },
        &mut [&mut current],
    );
    assert!(accepted(&out), "{out:?}");
    thread.set_read("Ada", true);
    assert_eq!(current.document().comments[0], thread);
    assert_eq!(server.document().comments[0], thread);
    let mut reopened = old.document().clone();
    assert!(!reopened.comments[0].set_read("Ada", true));
    assert!(old.edit(&reopened).unwrap().is_none());
    let out = send(
        &mut server,
        &mut old,
        |d| {
            d.comments[0].first.attachments.clear();
            d.comments[0].first.text.push('!');
        },
        &mut [],
    );
    assert!(matches!(&out[..], [Outgoing::To(_, ServerMsg::Reject { reason, .. })] if reason.contains("update your app")));
    assert_eq!(server.document().comments[0], thread);
}

#[test]
fn shared_branch_refuses_a_comment_with_a_missing_attachment() {
    use crate::message::{BranchEvent, BranchReq};
    let mut doc = base();
    let thread = comment(doc.new_comment_id(), &doc, "Review");
    doc.comments.push(thread.clone());
    let mut server = Server::new(doc, "", Limits::default());
    let client = join_as(&mut server, Access::Edit, &message::client_version());
    let id = "review".to_string();
    let mut changed = thread;
    changed.first.attachments.push(figcraft_doc::Attachment { image: "missing".into(), width: 1, height: 1, name: "idea.gif".into() });
    let put = Change::Put { entry: Entry::Comment(changed.id), value: Json::of(&changed).unwrap() };
    let create = |head_diff| BranchReq::Create { id: id.clone(), name: "Review".into(), time: 0, base_seq: 0, base_diff: Vec::new(), head_diff };
    for req in [create(vec![put.clone()]), create(Vec::new()), BranchReq::Edit { id: id.clone(), changes: vec![put] }] {
        let valid = matches!(&req, BranchReq::Create { head_diff, .. } if head_diff.is_empty());
        let out = server.receive(client.id(), ClientMsg::Branch(Box::new(req)));
        assert!(
            matches!(&out[..], [Outgoing::To(_, ServerMsg::Branch(event))] if match event.as_ref() {
                BranchEvent::Created { .. } => valid,
                BranchEvent::Rejected { reason, .. } => !valid && reason.contains("idea.gif: missing image"),
                _ => false,
            }),
            "{out:?}"
        );
    }
}

#[test]
fn a_client_that_cant_read_comment_links_joins_with_one_as_a_viewer() {
    let mut s = Server::new(base(), "", Limits::default());
    let mut old = join_as(&mut s, Access::Comment, "0.12.1 signals hosting");
    assert_eq!(old.access(), Access::View);
    let page = s.document().first_page().unwrap();
    let out = send(
        &mut s,
        &mut old,
        |d| {
            let id = d.new_comment_id();
            let c = comment(id, d, "Hi");
            d.comments.push(c);
        },
        &mut [],
    );
    assert!(matches!(out.as_slice(), [Outgoing::To(_, ServerMsg::Reject { reason, .. })] if reason == crate::VIEW_ONLY), "{out:?}");
    // Edit and view links are as they were for it.
    assert_eq!(join_as(&mut s, Access::Edit, "0.12.1").access(), Access::Edit);
    assert_eq!(join_as(&mut s, Access::View, "0.12.1").access(), Access::View);
    assert!(s.document().node(page).is_some());
}

#[test]
fn only_comment_thread_changes_count_as_comments() {
    let d = base();
    let c = comment(7, &d, "x");
    let value = Json::of(&c).unwrap();
    let page = d.first_page().unwrap();
    let comments = [
        Change::Put { entry: Entry::Comment(7), value: value.clone() },
        Change::Remove { entry: Entry::Comment(7) },
        Change::SetDoc { prop: DocProp::CommentOrder, value: Json::of(&[7u64]).unwrap() },
        Change::SetDoc { prop: DocProp::Comments, value: Json::of(&[c]).unwrap() },
    ];
    assert!(comments.iter().all(Change::is_comment));
    let others = [
        Change::Put { entry: Entry::Style("S:1".into()), value: value.clone() },
        Change::Remove { entry: Entry::Image("a".into()) },
        Change::SetDoc { prop: DocProp::Name, value: Json::of("x").unwrap() },
        Change::SetDoc { prop: DocProp::StyleOrder, value: Json::of(&["S:1"]).unwrap() },
        Change::Set { id: page, prop: Prop::Name, value: Json::of("x").unwrap() },
        Change::Delete { id: page },
    ];
    assert!(!others.iter().any(Change::is_comment));
}

#[test]
fn comment_access_reads_back_and_an_unknown_level_reads_as_view() {
    assert_eq!(Access::parse(" Comment "), Some(Access::Comment));
    assert_eq!(Access::Comment.id(), "comment");
    for a in [Access::Edit, Access::View, Access::Comment] {
        assert_eq!(decode::<Access>(&encode(&a).unwrap(), 64).unwrap(), a);
        assert_eq!(decode_json::<Access>(&encode_json(&a).unwrap(), 64).unwrap(), a);
    }
    // A level from a newer build.
    assert_eq!(decode::<Access>(&[WIRE_VERSION, 9], 64).unwrap(), Access::View);
    assert_eq!(decode_json::<Access>("\"owner\"", 64).unwrap(), Access::View);
}

#[test]
fn managing_clients_that_cant_read_comment_links_get_view_links() {
    let link = |access| LinkInfo { id: "l".into(), file: "f".into(), access, label: String::new(), created: 0, expires: None };
    let listing = AdminReply::Links(vec![link(Access::Edit), link(Access::Comment), link(Access::View)]);
    let AdminReply::Links(old) = listing.clone().for_reader(false) else { panic!() };
    assert_eq!(old.iter().map(|l| l.access).collect::<Vec<_>>(), [Access::Edit, Access::View, Access::View]);
    assert_eq!(listing.clone().for_reader(true), listing);
    let made = AdminReply::Link(NewLink { link: link(Access::Comment), token: "t".into() });
    assert!(matches!(made.for_reader(false), AdminReply::Link(l) if l.link.access == Access::View));
    assert!(message::reads_comments(&message::client_version()) && !message::reads_comments("0.12.1 signals hosting"));
}
