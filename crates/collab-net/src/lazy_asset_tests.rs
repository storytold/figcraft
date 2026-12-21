//! Cold-cache, real-socket regressions. No private artwork or external server is involved.
use crate::guest::{Guest, GuestConfig};
use crate::host::{Host, HostConfig};
use crate::invite::Invite;
use crate::loopback_tests::Probe;
use crate::net::{Duplex, NetLimits, send_binary};
use figcraft_assets::{AssetRef, cache};
use figcraft_collab::message::{self, CatchUp, ServerMsg};
use figcraft_collab::{Client, Limits};
use figcraft_doc::{
    Document, ImageData, NodeKind,
    color::{ImageScaleMode, Paint},
};
use figcraft_engine::live::{Event, Status};
use std::sync::Arc;
use std::time::Duration;

fn isolated() -> std::sync::MutexGuard<'static, ()> {
    static TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());
    TEST.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

type TestResult<T> = Result<T, Box<dyn std::error::Error>>;

fn picture(red: u8) -> TestResult<Vec<u8>> {
    let mut pix = figcraft_render::Pixmap::new(32, 32).ok_or("no pixmap")?;
    for pixel in pix.data_mut().chunks_exact_mut(4) {
        pixel.copy_from_slice(&[red, 17, 211, 255]);
    }
    Ok(figcraft_render::encode_png(&pix)?)
}

fn document() -> TestResult<Document> {
    let mut doc = Document::new("Synthetic lazy images");
    let page = doc.first_page().ok_or("no page")?;
    for (key, red, x) in [("left", 231, 0.0), ("right", 19, 10_000.0)] {
        let bytes = Arc::new(picture(red)?);
        doc.images.insert(key.into(), ImageData::new(bytes, 32, 32));
        let node = doc.create(page, NodeKind::Rectangle, key, x, 0.0, 32.0, 32.0)?;
        doc.get_mut(node)?.fills = vec![Paint::image(key, ImageScaleMode::Fill)];
    }
    Ok(doc)
}

fn host(doc: Document) -> std::io::Result<(Host, Invite)> {
    let file = format!("synthetic-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(std::io::Error::other)?.as_nanos());
    let token = "SyntheticAssetSessionSecret";
    let h = Host::start(
        HostConfig {
            comment_token: None,
            tls: false,
            addr: "127.0.0.1:0".parse().map_err(std::io::Error::other)?,
            any_port_if_taken: false,
            file: file.clone(),
            token: token.into(),
            view_token: None,
            doc,
            name: "Host".into(),
            limits: NetLimits::default(),
            core: Limits::default(),
        },
        Probe::new().inbox,
    )?;
    let invite = Invite::new(h.addr().to_string(), file, token);
    Ok((h, invite))
}

fn joined(invite: Invite) -> TestResult<(Guest, Probe, Client)> {
    joined_config(GuestConfig::new(invite, "Guest".into()))
}

fn joined_config(config: GuestConfig) -> TestResult<(Guest, Probe, Client)> {
    let mut probe = Probe::new();
    let guest = Guest::start(config, probe.inbox.clone())?;
    probe.wait("manifest welcome", |events| events.iter().any(|e| matches!(e, Event::Sync(ServerMsg::Welcome { .. }))));
    let at = probe.events.iter().position(|event| matches!(event, Event::Sync(ServerMsg::Welcome { .. }))).ok_or("no welcome")?;
    let Event::Sync(welcome) = probe.events.remove(at) else {
        return Err("no welcome".into());
    };
    Ok((guest, probe, Client::join(welcome)?))
}

#[test]
fn viewport_fetches_only_visible_images_and_save_is_self_contained() {
    let _cache = isolated();
    let source = document().unwrap();
    let (_host, invite) = host(source.clone()).unwrap();
    let (_guest, mut probe, client) = joined(invite).unwrap();
    let doc = client.document();
    assert!(doc.images.values().all(|image| image.as_in_memory().is_none() && image.remote_reference().is_some()));
    let left = doc.images["left"].remote_reference().unwrap();
    let right = doc.images["right"].remote_reference().unwrap();
    assert!(cache::load(&left).is_err());
    assert!(cache::load(&right).is_err());
    let view = figcraft_render::View { origin: (0.0, 0.0), scale: 1.0, width: 64, height: 64 };
    let rendered = Arc::new(doc.clone());
    let mut retained = figcraft_render::Retained::default();
    retained.render(&rendered, doc.first_page().unwrap(), &view, &Default::default()).unwrap();
    probe.wait("visible image", |events| events.iter().any(|e| matches!(e, Event::AssetsChanged)));
    assert_eq!(*cache::load(&left).unwrap(), *source.images["left"].bytes().unwrap());
    assert!(cache::load(&right).is_err(), "off-screen data must not be requested");
    let (_, pix, work) = retained.render(&rendered, doc.first_page().unwrap(), &view, &Default::default()).unwrap();
    assert_ne!(work, figcraft_render::Work::Reused, "downloads must invalidate retained pixels without document edits");
    assert_eq!(pix.pixel(8, 8).unwrap().red(), 231);
    let saved = figcraft_format::save_bytes(doc, None).unwrap();
    let (reopened, issues) = figcraft_format::load_bytes(&saved).unwrap();
    assert!(issues.is_empty(), "{issues:?}");
    assert_eq!(*reopened.images["left"].bytes().unwrap(), *source.images["left"].bytes().unwrap());
    assert_eq!(*reopened.images["right"].bytes().unwrap(), *source.images["right"].bytes().unwrap());
    assert!(reopened.images.values().all(|image| image.remote_reference().is_none()));
    assert!(doc.images.values().all(|image| image.as_in_memory().is_none()), "downloads live outside undo/document clones");
}

#[test]
fn crash_recovery_keeps_references_without_downloading_and_untrusted_files_cannot_use_them() {
    let _cache = isolated();
    let (_host, invite) = host(document().unwrap()).unwrap();
    let (_guest, _probe, client) = joined(invite).unwrap();
    let bytes = figcraft_format::save_recovery_bytes_with_history(client.document(), &[], &[]).unwrap();
    assert!(bytes.len() < 10_000);
    assert!(client.document().images.values().all(|image| cache::load(image.remote_reference().as_ref().unwrap()).is_err()));
    assert!(figcraft_format::load_bytes(&bytes).is_err(), "ordinary opened files cannot grant access to a cache scope");
    let recovered = figcraft_format::load_recovery_bytes_with_versions(&bytes).unwrap();
    assert!(recovered.issues.is_empty(), "{:?}", recovered.issues);
    assert_eq!(recovered.doc, *client.document());
    assert!(recovered.doc.images.values().all(|image| image.remote_reference().is_some() && image.as_in_memory().is_none()));
}

#[test]
fn an_old_client_still_gets_base64_entries_not_new_image_variants() {
    let source = document().unwrap();
    let (_host, invite) = host(source.clone()).unwrap();
    let stream = std::net::TcpStream::connect(&invite.server.host).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let (mut ws, _) = tungstenite::client::client(invite.endpoint(), stream).unwrap();
    let message::ClientMsg::Hello(mut old) = Client::hello(&invite.file, &invite.token, "Old client", "") else { panic!("no hello") };
    old.client_version = "0.12.1 signals hosting comments".into();
    let hello = message::ClientMsg::Hello(old);
    ws.send(tungstenite::Message::Binary(message::encode(&hello).unwrap().into())).unwrap();
    let tungstenite::Message::Binary(bytes) = ws.read().unwrap() else { panic!("no welcome") };
    let welcome: ServerMsg = message::decode_server(&bytes, 1 << 20).unwrap();
    let ServerMsg::Welcome { catch_up: CatchUp::Snapshot(changes), .. } = &welcome else { panic!("no snapshot") };
    assert!(!changes.iter().any(|change| matches!(change, figcraft_collab::Change::Image(_))));
    assert_eq!(Client::join(welcome).unwrap().document().images, source.images);
    let _ = ws.close(None);
}

fn receive(ws: &mut tungstenite::WebSocket<Duplex>) -> TestResult<ServerMsg> {
    loop {
        let tungstenite::Message::Binary(bytes) = ws.read()? else { continue };
        return Ok(message::decode(&bytes, 1 << 20)?);
    }
}

#[test]
fn joining_one_file_does_not_grant_access_to_other_cached_assets() {
    let _cache = isolated();
    let (_host, invite) = host(document().unwrap()).unwrap();
    let secret = b"other file synthetic bytes";
    let foreign = AssetRef::of(secret);
    cache::store(&foreign, secret).unwrap();
    let (mut ws, _, _) = crate::net::connect_websocket(&invite.server, Duration::from_secs(5), &NetLimits::default()).unwrap();
    let hello = Client::hello(&invite.file, &invite.token, "Test", "");
    send_binary(&mut ws, &crate::assets_wire::client(&hello, true).unwrap()).unwrap();
    assert!(matches!(receive(&mut ws).unwrap(), ServerMsg::Welcome { .. }));
    send_binary(&mut ws, &crate::assets_wire::client(&message::ClientMsg::FetchAsset(foreign), true).unwrap()).unwrap();
    loop {
        if let ServerMsg::Asset { bytes, error, .. } = receive(&mut ws).unwrap() {
            assert!(bytes.is_none());
            assert!(error.is_some());
            break;
        }
    }
    let _ = ws.close(None);
}

#[test]
fn a_host_without_asset_negotiation_cannot_introduce_foreign_cache_references() {
    let _cache = isolated();
    for (legacy_json, packed) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut foreign = AssetRef::of(&picture(73).unwrap());
        foreign.scope = AssetRef::of(b"synthetic foreign session").sha256;
        cache::store(&foreign, &picture(73).unwrap()).unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let invite = Invite::new(listener.local_addr().unwrap().to_string(), "unnegotiated-assets", "SyntheticAssetSessionSecret");
        let server = std::thread::spawn(move || {
            let (socket, _) = listener.accept().unwrap();
            socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            // Deliberately do not echo the resource extension.
            let mut ws = tungstenite::accept(socket).unwrap();
            let tungstenite::Message::Binary(bytes) = ws.read().unwrap() else { panic!("no hello") };
            let message::ClientMsg::Hello(mut hello) = message::decode(&bytes, 1 << 20).unwrap() else { panic!("no hello") };
            // Forge a manifest snapshot rather than main's inline-image DeltaSnapshot.
            hello.client_version =
                hello.client_version.split_whitespace().filter(|word| *word != message::DELTA_SNAPSHOT).collect::<Vec<_>>().join(" ");
            let mut doc = document().unwrap();
            for image in doc.images.values_mut() {
                *image = ImageData::remote(foreign.clone(), image.width, image.height);
            }
            let mut core = figcraft_collab::Server::new(doc, "SyntheticAssetSessionSecret", Limits::default());
            let (_, outs) = core.join_as(hello, message::Access::Edit).unwrap();
            for out in outs {
                if let figcraft_collab::Outgoing::To(_, mut welcome @ ServerMsg::Welcome { .. }) = out {
                    if legacy_json && let ServerMsg::Welcome { catch_up: CatchUp::Snapshot(changes), .. } = &mut welcome {
                        for change in changes {
                            if let figcraft_collab::Change::Image(image) = change {
                                *change = figcraft_collab::Change::Put {
                                    entry: figcraft_collab::Entry::Image(image.key.clone()),
                                    value: figcraft_collab::change::Json(serde_json::to_value(image).unwrap()),
                                };
                            }
                        }
                    }
                    assert!(crate::assets_wire::manifests(&welcome).unwrap().iter().any(|a| a.scope == foreign.scope));
                    assert!(crate::assets_wire::validate_legacy(&welcome).is_err());
                    if packed {
                        message::pack(&mut welcome).unwrap();
                    }
                    ws.send(tungstenite::Message::Binary(message::encode(&welcome).unwrap().into())).unwrap();
                }
            }
            let _ = ws.read();
        });
        let mut probe = Probe::new();
        let _guest = Guest::start(GuestConfig::new(invite, "Guest".into()), probe.inbox.clone()).unwrap();
        probe.wait("refusal before importing cache capabilities", |events| {
            events
                .iter()
                .any(|e| matches!(e, Event::Status(figcraft_engine::live::Status::Failed { reason }) if reason.contains("without negotiating")))
        });
        assert!(!probe.events.iter().any(|e| matches!(e, Event::Sync(ServerMsg::Welcome { .. }) | Event::Welcome { .. })));
        server.join().unwrap();
    }
}

#[test]
#[allow(clippy::result_large_err)] // tungstenite's server handshake callback has this fixed error type.
fn corrupt_and_unsolicited_asset_responses_are_refused() {
    use figcraft_engine::live::Status;
    use tungstenite::handshake::server::{Request, Response};
    for requested in [false, true] {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let invite = Invite::new(listener.local_addr().unwrap().to_string(), format!("bad-assets-{requested}"), "SyntheticAssetSessionSecret");
        let server = std::thread::spawn(move || {
            let (socket, _) = listener.accept().unwrap();
            socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut ws = tungstenite::accept_hdr(socket, |_: &Request, mut response: Response| {
                response.headers_mut().insert("X-FigCraft-Assets", crate::assets_wire::PROTOCOL.parse().unwrap());
                Ok(response)
            })
            .unwrap();
            let tungstenite::Message::Binary(bytes) = ws.read().unwrap() else { panic!("no hello") };
            let message::ClientMsg::Hello(hello) = message::decode(&bytes, 1 << 20).unwrap() else { panic!("no hello") };
            let doc = document().unwrap();
            let asset = doc.images["left"].reference();
            let mut core = figcraft_collab::Server::new(doc, "SyntheticAssetSessionSecret", Limits::default());
            let (_, outs) = core.join_as(hello, message::Access::Edit).unwrap();
            for out in outs {
                if let figcraft_collab::Outgoing::To(_, welcome @ ServerMsg::Welcome { .. }) = out {
                    ws.send(tungstenite::Message::Binary(crate::assets_wire::server(&welcome, true, true).unwrap().into())).unwrap();
                }
            }
            if requested {
                loop {
                    let tungstenite::Message::Binary(bytes) = ws.read().unwrap() else { continue };
                    let msg: message::ClientMsg = message::decode(&bytes, 1 << 20).unwrap();
                    if matches!(msg, message::ClientMsg::FetchAsset(_)) {
                        break;
                    }
                }
            }
            let bad = ServerMsg::Asset { asset, bytes: Some(figcraft_assets::Blob(Arc::new(b"wrong checksum".to_vec()))), error: None };
            ws.send(tungstenite::Message::Binary(message::encode(&bad).unwrap().into())).unwrap();
            let _ = ws.read();
        });
        let (_guest, mut probe, client) = joined(invite).unwrap();
        let asset = client.document().images["left"].remote_reference().unwrap();
        if requested {
            assert!(cache::request(&asset));
        }
        probe.wait("bad asset refused", |events| events.iter().any(|e| matches!(e, Event::Status(Status::Failed { .. }))));
        assert!(
            !probe.events.iter().any(|e| matches!(e, Event::Status(Status::Reconnecting { .. }))),
            "protocol violations must not reconnect to the same host"
        );
        assert!(cache::load(&asset).is_err());
        assert!(!probe.events.iter().any(|e| matches!(e, Event::AssetsChanged)));
        server.join().unwrap();
    }
}

#[test]
fn resource_negotiation_uses_one_complete_message_above_a_mebibyte_without_chunk_headers() {
    let _cache = isolated();
    let mut source = document().unwrap();
    source.name = "synthetic title ".repeat(100_000);
    let (_host, invite) = host(source.clone()).unwrap();
    let mut request = crate::net::request(&invite.endpoint()).unwrap();
    assert!(!request.headers().contains_key("X-FigCraft-Transfer"));
    assert!(!request.headers().contains_key("Sec-WebSocket-Protocol"));
    request.headers_mut().insert("X-FigCraft-Assets", crate::assets_wire::PROTOCOL.parse().unwrap());
    let socket = std::net::TcpStream::connect(&invite.server.host).unwrap();
    socket.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let (mut ws, response) = tungstenite::client::client(request, socket).unwrap();
    assert!(response.headers().contains_key("X-FigCraft-Assets"));
    assert!(!response.headers().contains_key("X-FigCraft-Transfer"));
    let message::ClientMsg::Hello(mut hello) = Client::hello(&invite.file, &invite.token, "Guest", "") else { panic!("no hello") };
    // Exercise the uncompressed whole-message path; compressed manifests have their own regression.
    hello.client_version = "0.12.1 signals hosting comments".into();
    ws.send(tungstenite::Message::Binary(message::encode(&message::ClientMsg::Hello(hello)).unwrap().into())).unwrap();
    let tungstenite::Message::Binary(bytes) = ws.read().unwrap() else { panic!("no binary welcome") };
    assert!(bytes.len() > 1 << 20);
    assert_eq!(bytes[0], 1);
    let welcome: ServerMsg = message::decode_server(&bytes, 4 << 20).unwrap();
    let doc = Client::join(welcome).unwrap().document().clone();
    assert_eq!(doc.name, source.name);
    assert!(doc.images.values().all(|i| i.as_in_memory().is_none() && i.remote_reference().is_some()));
    let _ = ws.close(None);
}

#[test]
#[allow(clippy::result_large_err)]
fn review_uploading_a_cold_reference_fetches_its_original_only_once() {
    let _cache = isolated();
    use tungstenite::handshake::server::{Request, Response};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let invite = Invite::new(listener.local_addr().unwrap().to_string(), crate::token::file_id().unwrap(), "SyntheticAssetSessionSecret");
    let server = std::thread::spawn(move || {
        let (socket, _) = listener.accept().unwrap();
        socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut ws = tungstenite::accept_hdr(socket, |_: &Request, mut response: Response| {
            response.headers_mut().insert("X-FigCraft-Assets", crate::assets_wire::PROTOCOL.parse().unwrap());
            Ok(response)
        })
        .unwrap();
        let tungstenite::Message::Binary(bytes) = ws.read().unwrap() else { panic!("no hello") };
        let message::ClientMsg::Hello(hello) = message::decode(&bytes, 1 << 20).unwrap() else { panic!("no hello") };
        let source = document().unwrap();
        let payload = source.images["left"].bytes().unwrap().clone();
        let asset = source.images["left"].reference();
        let mut core = figcraft_collab::Server::new(source, "SyntheticAssetSessionSecret", Limits::default());
        let (_, outs) = core.join_as(hello, message::Access::Edit).unwrap();
        for out in outs {
            if let figcraft_collab::Outgoing::To(_, welcome @ ServerMsg::Welcome { .. }) = out {
                ws.send(tungstenite::Message::Binary(crate::assets_wire::server(&welcome, true, true).unwrap().into())).unwrap();
            }
        }
        let mut fetches = 0;
        let mut uploaded = false;
        loop {
            let wire = match ws.read() {
                Ok(wire) => wire,
                Err(tungstenite::Error::Io(e)) if uploaded && matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                    break;
                }
                Err(e) => panic!("{e}"),
            };
            let tungstenite::Message::Binary(bytes) = wire else { continue };
            match message::decode::<message::ClientMsg>(&bytes, 1 << 20).unwrap() {
                message::ClientMsg::FetchAsset(_) => {
                    fetches += 1;
                    let reply = ServerMsg::Asset { asset: asset.clone(), bytes: Some(figcraft_assets::Blob(payload.clone())), error: None };
                    ws.send(tungstenite::Message::Binary(message::encode(&reply).unwrap().into())).unwrap();
                }
                message::ClientMsg::Changes { changes, .. } => {
                    assert!(changes.iter().any(|c| matches!(c, figcraft_collab::Change::Image(i) if i.bytes.is_some())));
                    uploaded = true;
                    ws.get_mut().set_read_timeout(Some(Duration::from_millis(400))).unwrap();
                }
                _ => {}
            }
        }
        assert!(uploaded);
        fetches
    });
    let (guest, _probe, client) = joined(invite).unwrap();
    let image = &client.document().images["left"];
    assert!(cache::load(image.remote_reference().as_ref().unwrap()).is_err());
    guest.send(message::ClientMsg::Changes {
        base_seq: 0,
        batch_id: 1,
        changes: vec![figcraft_collab::Change::Image(figcraft_collab::change::ImageChange::of("left", image))],
    });
    assert_eq!(server.join().unwrap(), 1, "queued self-fetch must not download an original twice");
    drop(guest);
}

#[test]
fn packed_welcomes_defer_originals_and_keep_resource_fetches_authorized() {
    let _cache = isolated();
    let source = document().unwrap();
    let (_host, invite) = host(source.clone()).unwrap();
    let (mut ws, _, _) = crate::net::connect_websocket(&invite.server, Duration::from_secs(5), &NetLimits::default()).unwrap();
    let hello = Client::hello(&invite.file, &invite.token, "Packed assets", "");
    send_binary(&mut ws, &crate::assets_wire::client(&hello, true).unwrap()).unwrap();
    let mut welcome = receive(&mut ws).unwrap();
    assert!(matches!(&welcome, ServerMsg::Welcome { catch_up: CatchUp::Packed(_), .. }));
    message::unpack(&mut welcome, 1 << 20).unwrap();
    let client = Client::join(welcome).unwrap();
    assert_eq!(client.document().images.len(), source.images.len());
    assert!(
        client
            .document()
            .images
            .values()
            .all(|image| image.as_in_memory().is_none() && image.remote_reference().as_ref().is_some_and(|a| a.scope.is_empty()))
    );
    let asset = client.document().images["left"].remote_reference().unwrap();
    send_binary(&mut ws, &crate::assets_wire::client(&message::ClientMsg::FetchAsset(asset.clone()), true).unwrap()).unwrap();
    loop {
        if let ServerMsg::Asset { asset: got, bytes, error } = receive(&mut ws).unwrap() {
            assert_eq!(got, asset);
            assert!(error.is_none(), "{error:?}");
            assert_eq!(bytes.unwrap().0, source.images["left"].bytes().unwrap());
            break;
        }
    }
    let _ = ws.close(None);
}

#[test]
fn team_lookup_keeps_the_upstream_wire_discriminant() {
    let _cache = isolated();
    let msg = message::ClientMsg::ResolveTeam(message::ResolveTeam {
        protocol: message::PROTOCOL,
        client_version: String::new(),
        file: "synthetic-team".into(),
    });
    // Main's fifteenth (zero-based) variant: extensions must be appended after it.
    assert_eq!(message::encode(&msg).unwrap()[1], 15);
}

#[test]
#[allow(clippy::result_large_err)]
fn saturated_unsent_downloads_do_not_block_edits_or_keepalive() {
    use tungstenite::handshake::server::{Request, Response};
    let _cache = isolated();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let invite = Invite::new(listener.local_addr().unwrap().to_string(), crate::token::file_id().unwrap(), "SyntheticAssetSessionSecret");
    let (done, uploaded) = std::sync::mpsc::channel();
    let (finish, stop) = std::sync::mpsc::channel();
    let server = std::thread::spawn(move || {
        let (socket, _) = listener.accept().unwrap();
        socket.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        let mut ws = tungstenite::accept_hdr(socket, |_: &Request, mut response: Response| {
            response.headers_mut().insert("X-FigCraft-Assets", crate::assets_wire::PROTOCOL.parse().unwrap());
            Ok(response)
        })
        .unwrap();
        let tungstenite::Message::Binary(bytes) = ws.read().unwrap() else { panic!("no hello") };
        let message::ClientMsg::Hello(hello) = message::decode(&bytes, 1 << 20).unwrap() else { panic!("no hello") };
        let source = document().unwrap();
        let payload = source.images["left"].bytes().unwrap().clone();
        let target = source.images["left"].reference();
        let mut core = figcraft_collab::Server::new(source, "SyntheticAssetSessionSecret", Limits::default());
        let (_, outs) = core.join_as(hello, message::Access::Edit).unwrap();
        for out in outs {
            if let figcraft_collab::Outgoing::To(_, welcome @ ServerMsg::Welcome { .. }) = out {
                ws.send(tungstenite::Message::Binary(crate::assets_wire::server(&welcome, true, true).unwrap().into())).unwrap();
            }
        }
        let mut pending = Vec::new();
        let mut ping = false;
        let mut fetched = 0;
        loop {
            let tungstenite::Message::Binary(bytes) = ws.read().unwrap() else { continue };
            match message::decode::<message::ClientMsg>(&bytes, 1 << 20).unwrap() {
                message::ClientMsg::FetchAsset(asset) if asset.sha256 == target.sha256 => {
                    fetched += 1;
                    assert!(ping, "the writer must keep the healthy socket alive while admission is saturated");
                    let reply = ServerMsg::Asset { asset, bytes: Some(figcraft_assets::Blob(payload.clone())), error: None };
                    ws.send(tungstenite::Message::Binary(message::encode(&reply).unwrap().into())).unwrap();
                }
                message::ClientMsg::FetchAsset(asset) => pending.push(asset),
                message::ClientMsg::Ping => {
                    ws.send(tungstenite::Message::Binary(message::encode(&ServerMsg::Pong).unwrap().into())).unwrap();
                    if pending.len() == 2 {
                        ping = true;
                        // Release reservations only after queued fetches AND a keepalive arrive.
                        for asset in pending.drain(..) {
                            let reply = ServerMsg::Asset { asset, bytes: None, error: Some("synthetic reservation released".into()) };
                            ws.send(tungstenite::Message::Binary(message::encode(&reply).unwrap().into())).unwrap();
                        }
                    }
                }
                message::ClientMsg::Changes { batch_id, changes, .. } => {
                    assert_eq!(batch_id, 42);
                    assert!(changes.iter().any(
                        |change| matches!(change, figcraft_collab::Change::Image(image) if image.bytes.as_ref().is_some_and(|b| b.0 == payload))
                    ));
                    done.send((ping, fetched)).unwrap();
                    let _ = stop.recv_timeout(Duration::from_secs(5));
                    break;
                }
                _ => {}
            }
        }
    });
    let mut config = GuestConfig::new(invite, "Guest".into());
    config.limits.keepalive = Duration::from_millis(50);
    let (guest, mut probe, client) = joined_config(config).unwrap();
    let target = &client.document().images["left"];
    let scope = target.remote_reference().as_ref().unwrap().scope.clone();
    assert!(cache::load(target.remote_reference().as_ref().unwrap()).is_err());
    let release = guest.hold_writer().unwrap();
    // Edit precedes its own queued viewport fetches. No image buffers need allocating:
    // these two synthetic capabilities reserve 128 MiB before any bytes are sent.
    guest.send(message::ClientMsg::Changes {
        base_seq: 0,
        batch_id: 42,
        changes: vec![figcraft_collab::Change::Image(figcraft_collab::change::ImageChange::of("left", target))],
    });
    let mut first = AssetRef::of(format!("{scope}:first reservation").as_bytes());
    first.scope = scope.clone();
    first.len = 64 << 20;
    let mut second = AssetRef::of(format!("{scope}:second reservation").as_bytes());
    second.scope = scope;
    second.len = 64 << 20;
    assert!(cache::request(&first));
    assert!(cache::request(&second));
    release.send(()).unwrap();
    let result = uploaded.recv_timeout(Duration::from_secs(5));
    probe.events.extend(probe.inbox.drain());
    assert!(!probe.events.iter().any(|event| matches!(event, Event::Status(Status::Reconnecting { .. } | Status::Failed { .. }))));
    let _ = finish.send(());
    assert_eq!(result.unwrap(), (true, 1));
    drop(guest);
    server.join().unwrap();
}

#[test]
#[allow(clippy::result_large_err)]
fn a_cold_original_times_out_even_when_keepalives_are_answered() {
    use tungstenite::handshake::server::{Request, Response};
    let _cache = isolated();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let invite = Invite::new(listener.local_addr().unwrap().to_string(), crate::token::file_id().unwrap(), "SyntheticAssetSessionSecret");
    let (ready, pong) = std::sync::mpsc::channel();
    let server = std::thread::spawn(move || {
        let (socket, _) = listener.accept().unwrap();
        socket.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        let mut ws = tungstenite::accept_hdr(socket, |_: &Request, mut response: Response| {
            response.headers_mut().insert("X-FigCraft-Assets", crate::assets_wire::PROTOCOL.parse().unwrap());
            Ok(response)
        })
        .unwrap();
        let tungstenite::Message::Binary(bytes) = ws.read().unwrap() else { panic!("no hello") };
        let message::ClientMsg::Hello(hello) = message::decode(&bytes, 1 << 20).unwrap() else { panic!("no hello") };
        let mut core = figcraft_collab::Server::new(document().unwrap(), "SyntheticAssetSessionSecret", Limits::default());
        let (_, outs) = core.join_as(hello, message::Access::Edit).unwrap();
        for out in outs {
            if let figcraft_collab::Outgoing::To(_, welcome @ ServerMsg::Welcome { .. }) = out {
                ws.send(tungstenite::Message::Binary(crate::assets_wire::server(&welcome, true, true).unwrap().into())).unwrap();
            }
        }
        let mut requested = false;
        let mut answered = false;
        loop {
            let Ok(tungstenite::Message::Binary(bytes)) = ws.read() else { break };
            match message::decode::<message::ClientMsg>(&bytes, 1 << 20).unwrap() {
                message::ClientMsg::FetchAsset(_) => requested = true, // Deliberately never answers the original.
                message::ClientMsg::Ping => {
                    ws.send(tungstenite::Message::Binary(message::encode(&ServerMsg::Pong).unwrap().into())).unwrap();
                    if requested && !answered {
                        ready.send(()).unwrap();
                        answered = true;
                    }
                }
                message::ClientMsg::Changes { .. } => panic!("cannot upload without the original"),
                _ => {}
            }
        }
        answered
    });
    let mut config = GuestConfig::new(invite, "Guest".into());
    config.limits.keepalive = Duration::from_millis(50);
    let (guest, mut probe, client) = joined_config(config).unwrap();
    let image = &client.document().images["left"];
    guest.send(message::ClientMsg::Changes {
        base_seq: 0,
        batch_id: 43,
        changes: vec![figcraft_collab::Change::Image(figcraft_collab::change::ImageChange::of("left", image))],
    });
    pong.recv_timeout(Duration::from_secs(3)).unwrap();
    // Advance only the pending asset deadline, without a 30-second CI sleep or expiring
    // socket liveness. The server has just answered a ping and keeps doing so.
    guest.expire_asset_wait();
    probe.wait("the asset response deadline", |events| events.iter().any(|event| matches!(event, Event::Status(Status::Reconnecting { .. }))));
    assert!(
        !probe.events.iter().any(|event| matches!(event, Event::Sync(ServerMsg::Reject { batch_id: 43, .. }))),
        "retry retains the unacknowledged edit"
    );
    drop(guest);
    assert!(server.join().unwrap());
}

#[test]
#[allow(clippy::result_large_err)] // tungstenite's handshake callback has this fixed error type.
fn an_edit_waits_through_a_busy_host_instead_of_being_rejected() {
    let _cache = isolated();
    use tungstenite::handshake::server::{Request, Response};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let invite = Invite::new(listener.local_addr().unwrap().to_string(), crate::token::file_id().unwrap(), "SyntheticAssetSessionSecret");
    let server = std::thread::spawn(move || {
        let (socket, _) = listener.accept().unwrap();
        socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut ws = tungstenite::accept_hdr(socket, |_: &Request, mut response: Response| {
            response.headers_mut().insert("X-FigCraft-Assets", crate::assets_wire::PROTOCOL.parse().unwrap());
            Ok(response)
        })
        .unwrap();
        let tungstenite::Message::Binary(bytes) = ws.read().unwrap() else { panic!("no hello") };
        let message::ClientMsg::Hello(hello) = message::decode(&bytes, 1 << 20).unwrap() else { panic!("no hello") };
        let source = document().unwrap();
        let payload = source.images["left"].bytes().unwrap().clone();
        let asset = source.images["left"].reference();
        let mut core = figcraft_collab::Server::new(source, "SyntheticAssetSessionSecret", Limits::default());
        let (_, outs) = core.join_as(hello, message::Access::Edit).unwrap();
        for out in outs {
            if let figcraft_collab::Outgoing::To(_, welcome @ ServerMsg::Welcome { .. }) = out {
                ws.send(tungstenite::Message::Binary(crate::assets_wire::server(&welcome, true, true).unwrap().into())).unwrap();
            }
        }
        let mut fetches = 0;
        loop {
            let tungstenite::Message::Binary(bytes) = ws.read().unwrap() else { continue };
            match message::decode::<message::ClientMsg>(&bytes, 1 << 20).unwrap() {
                message::ClientMsg::FetchAsset(_) => {
                    fetches += 1;
                    // The first request finds the host's disk readers saturated.
                    let (bytes, error) = if fetches == 1 {
                        (None, Some(crate::assets_wire::READ_BUSY.into()))
                    } else {
                        (Some(figcraft_assets::Blob(payload.clone())), None)
                    };
                    let reply = ServerMsg::Asset { asset: asset.clone(), bytes, error };
                    ws.send(tungstenite::Message::Binary(message::encode(&reply).unwrap().into())).unwrap();
                }
                message::ClientMsg::Changes { changes, .. } => {
                    assert!(changes.iter().any(|c| matches!(c, figcraft_collab::Change::Image(i) if i.bytes.is_some())));
                    return fetches;
                }
                _ => {}
            }
        }
    });
    let (guest, _probe, client) = joined(invite).unwrap();
    let image = &client.document().images["left"];
    assert!(cache::load(image.remote_reference().as_ref().unwrap()).is_err());
    guest.send(message::ClientMsg::Changes {
        base_seq: 0,
        batch_id: 1,
        changes: vec![figcraft_collab::Change::Image(figcraft_collab::change::ImageChange::of("left", image))],
    });
    assert_eq!(server.join().unwrap(), 2, "a busy reply is asked again, then the edit is sent");
    drop(guest);
}

#[test]
#[allow(clippy::result_large_err)]
fn leaving_never_sends_later_edits_past_a_deferred_original() {
    use tungstenite::handshake::server::{Request, Response};
    let _cache = isolated();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let invite = Invite::new(listener.local_addr().unwrap().to_string(), crate::token::file_id().unwrap(), "SyntheticAssetSessionSecret");
    let (ready, fetched) = std::sync::mpsc::channel();
    let server = std::thread::spawn(move || {
        let (socket, _) = listener.accept().unwrap();
        socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut ws = tungstenite::accept_hdr(socket, |_: &Request, mut response: Response| {
            response.headers_mut().insert("X-FigCraft-Assets", crate::assets_wire::PROTOCOL.parse().unwrap());
            Ok(response)
        })
        .unwrap();
        let tungstenite::Message::Binary(bytes) = ws.read().unwrap() else { panic!("no hello") };
        let message::ClientMsg::Hello(hello) = message::decode(&bytes, 1 << 20).unwrap() else { panic!("no hello") };
        let mut core = figcraft_collab::Server::new(document().unwrap(), "SyntheticAssetSessionSecret", Limits::default());
        let (_, outs) = core.join_as(hello, message::Access::Edit).unwrap();
        for out in outs {
            if let figcraft_collab::Outgoing::To(_, welcome @ ServerMsg::Welcome { .. }) = out {
                ws.send(tungstenite::Message::Binary(crate::assets_wire::server(&welcome, true, true).unwrap().into())).unwrap();
            }
        }
        let mut batches = Vec::new();
        let mut notified = false;
        while let Ok(frame) = ws.read() {
            let tungstenite::Message::Binary(bytes) = frame else { continue };
            match message::decode::<message::ClientMsg>(&bytes, 1 << 20).unwrap() {
                message::ClientMsg::FetchAsset(_) if !notified => {
                    ready.send(()).unwrap();
                    notified = true;
                }
                message::ClientMsg::Ping => {
                    ws.send(tungstenite::Message::Binary(message::encode(&ServerMsg::Pong).unwrap().into())).unwrap();
                }
                message::ClientMsg::Changes { batch_id, .. } => batches.push(batch_id),
                _ => {}
            }
        }
        batches
    });
    let (mut guest, _probe, client) = joined(invite).unwrap();
    guest.send(message::ClientMsg::Changes {
        base_seq: 0,
        batch_id: 1,
        changes: vec![figcraft_collab::Change::Image(figcraft_collab::change::ImageChange::of("left", &client.document().images["left"]))],
    });
    fetched.recv_timeout(Duration::from_secs(5)).unwrap();
    guest.send(message::ClientMsg::Changes { base_seq: 0, batch_id: 2, changes: Vec::new() });
    guest.leave();
    assert!(server.join().unwrap().is_empty(), "leaving cannot skip a blocked earlier batch to send a later one");
}

#[test]
fn small_view_downloads_a_preview_and_zoom_and_save_keep_the_original() {
    let _cache = isolated();
    use figcraft_assets::preview::{self, Request};
    let mut source = Document::new("Synthetic preview image");
    let mut pix = figcraft_render::Pixmap::new(1600, 2400).unwrap();
    for (i, p) in pix.data_mut().chunks_exact_mut(4).enumerate() {
        let x = (i % 1600) as u32;
        let y = (i / 1600) as u32;
        let n = x.wrapping_mul(1664525).wrapping_add(y.wrapping_mul(1013904223));
        let n = (n ^ (n >> 16)).wrapping_mul(2246822519);
        p.copy_from_slice(&[(n >> 16) as u8, (n >> 8) as u8, n as u8, 255]);
    }
    let bytes = Arc::new(figcraft_render::encode_png(&pix).unwrap());
    source.images.insert("portrait".into(), ImageData::new(bytes.clone(), 1600, 2400));
    let id = source.create(source.first_page().unwrap(), NodeKind::Rectangle, "Portrait", 0.0, 0.0, 100.0, 150.0).unwrap();
    source.get_mut(id).unwrap().fills = vec![Paint::image("portrait", ImageScaleMode::Fill)];
    let (_host, invite) = host(source).unwrap();
    let (_guest, mut probe, client) = joined(invite).unwrap();
    let doc = client.document();
    let asset = doc.images["portrait"].remote_reference().unwrap();
    let request = Request { asset: asset.clone(), side: 256 };
    assert!(cache::load(&asset).is_err());
    let rendered = Arc::new(doc.clone());
    let mut retained = figcraft_render::Retained::default();
    let view = figcraft_render::View { origin: (0.0, 0.0), scale: 1.0, width: 128, height: 180 };
    let opts = figcraft_render::Options { lod: true, magnified_image_pixels: true, ..Default::default() };
    retained.render(&rendered, doc.first_page().unwrap(), &view, &opts).unwrap();
    probe.wait("small image preview from real canvas rendering", |_| preview::load(&request).is_some());
    let (_, canvas, _) = retained.render(&rendered, doc.first_page().unwrap(), &view, &opts).unwrap();
    assert!(canvas.pixel(20, 20).unwrap().alpha() > 0);

    let small = preview::load(&request).unwrap();
    assert!(small.len() < bytes.len() / 4, "preview {} vs original {}", small.len(), bytes.len());
    assert_eq!(figcraft_render::images::dimensions(&small), Some((171, 256)));
    assert!(cache::load(&asset).is_err(), "general view must not silently download the full image");
    let overview =
        figcraft_render::images::get_sized("portrait", Some(&doc.images["portrait"]), &Default::default(), Default::default(), 256).unwrap();
    assert_eq!(overview.height(), 256);
    let closer = figcraft_render::images::get_sized("portrait", Some(&doc.images["portrait"]), &Default::default(), Default::default(), 512).unwrap();
    assert_eq!(closer.height(), 256, "keep overview pixels until the sharper preview arrives");
    let sharper = Request { asset: asset.clone(), side: 512 };
    probe.wait("sharper preview", |_| preview::load(&sharper).is_some());
    let closer = figcraft_render::images::get_sized("portrait", Some(&doc.images["portrait"]), &Default::default(), Default::default(), 512).unwrap();
    assert_eq!(closer.height(), 512, "a new zoom level must not reuse the blurry cache entry");
    let original = cache::require(&asset).unwrap();
    assert_eq!(*original, *bytes);
    assert_eq!(*figcraft_format::load_bytes(&figcraft_format::save_bytes(doc, None).unwrap()).unwrap().0.images["portrait"].bytes().unwrap(), *bytes);
}

#[test]
fn hundreds_of_warm_previews_do_not_trip_the_host_message_rate_limit() {
    let _cache = isolated();
    use figcraft_assets::preview::{self, Request};
    let mut doc = Document::new("Synthetic warm preview gallery");
    for i in 0..501u32 {
        let mut p = figcraft_render::Pixmap::new(256, 256).unwrap();
        for pixel in p.data_mut().chunks_exact_mut(4) {
            pixel.copy_from_slice(&[(i >> 8) as u8, i as u8, 171, 255]);
        }
        let bytes = Arc::new(figcraft_render::encode_png(&p).unwrap());
        let request = Request { asset: AssetRef::of_arc(&bytes), side: 128 };
        let small = Arc::new(figcraft_render::images::make_preview(&bytes, 128).unwrap());
        preview::store(&request, small).unwrap();
        doc.images.insert(format!("warm-{i}"), ImageData::new(bytes, 256, 256));
    }
    let (_host, invite) = host(doc).unwrap();
    let (_guest, mut probe, client) = joined(invite).unwrap();
    let requests: Vec<_> = client.document().images.values().map(|i| Request { asset: i.remote_reference().unwrap(), side: 128 }).collect();
    probe.wait("warm gallery without rate refusal", |events| {
        assert!(
            !events.iter().any(|e| matches!(e, Event::Status(figcraft_engine::live::Status::Failed { .. }))),
            "a cached gallery must not disconnect"
        );
        for r in &requests {
            let _ = preview::resolve(r);
        }
        requests.iter().all(|r| preview::load(r).is_some())
    });
    assert!(requests.iter().all(|r| cache::load(&r.asset).is_err()), "warm previews must not fall back to downloading originals");
}

#[test]
#[allow(clippy::result_large_err)] // tungstenite's handshake callback has this fixed error type.
fn unrequested_previews_are_terminal_protocol_errors_after_joining() {
    let _cache = isolated();
    use figcraft_engine::live::Status;
    use tungstenite::handshake::server::{Request, Response};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let invite = Invite::new(listener.local_addr().unwrap().to_string(), "unsolicited-preview", "SyntheticAssetSessionSecret");
    let server = std::thread::spawn(move || {
        let (socket, _) = listener.accept().unwrap();
        socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut ws = tungstenite::accept_hdr(socket, |_: &Request, mut response: Response| {
            response.headers_mut().insert("X-FigCraft-Assets", crate::assets_wire::PROTOCOL.parse().unwrap());
            response.headers_mut().insert("X-FigCraft-Previews", crate::previews::PROTOCOL.parse().unwrap());
            Ok(response)
        })
        .unwrap();
        let tungstenite::Message::Binary(bytes) = ws.read().unwrap() else { panic!("no hello") };
        let message::ClientMsg::Hello(mut hello) = message::decode(&bytes, 1 << 20).unwrap() else { panic!("no hello") };
        let doc = document().unwrap();
        let asset = doc.images["left"].reference();
        let mut core = figcraft_collab::Server::new(doc, "SyntheticAssetSessionSecret", Limits::default());
        hello.client_version = hello.client_version.split_whitespace().filter(|w| *w != message::DELTA_SNAPSHOT).collect::<Vec<_>>().join(" ");
        let (_, outs) = core.join_as(hello, message::Access::Edit).unwrap();
        for out in outs {
            if let figcraft_collab::Outgoing::To(_, welcome @ ServerMsg::Welcome { .. }) = out {
                ws.send(tungstenite::Message::Binary(crate::assets_wire::server(&welcome, true, true).unwrap().into())).unwrap();
            }
        }
        let bad = ServerMsg::Preview {
            request: figcraft_assets::preview::Request { asset, side: 128 },
            bytes: Some(figcraft_assets::Blob(Arc::new(picture(67).unwrap()))),
            error: None,
        };
        ws.send(tungstenite::Message::Binary(message::encode(&bad).unwrap().into())).unwrap();
        let _ = ws.read();
    });
    let (_guest, mut probe, client) = joined(invite).unwrap();
    probe.wait("unsolicited preview refused", |events| {
        events.iter().any(|e| matches!(e, Event::Status(Status::Failed { reason }) if reason.contains("unrequested image preview")))
    });
    assert!(!probe.events.iter().any(|e| matches!(e, Event::Status(Status::Reconnecting { .. }))));
    let request = figcraft_assets::preview::Request { asset: client.document().images["left"].remote_reference().unwrap(), side: 128 };
    assert!(figcraft_assets::preview::load(&request).is_none());
    server.join().unwrap();
}

#[test]
#[allow(clippy::result_large_err)] // tungstenite's handshake callback has this fixed error type.
fn withheld_and_corrupt_previews_fall_back_to_originals_without_blocking_later_previews() {
    let _cache = isolated();
    use figcraft_assets::preview::{self, Display, Request};
    use tungstenite::handshake::server::{Request as Handshake, Response};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let invite = Invite::new(listener.local_addr().unwrap().to_string(), crate::token::file_id().unwrap(), "SyntheticAssetSessionSecret");
    let (seen_tx, seen) = std::sync::mpsc::channel::<Request>();
    let server = std::thread::spawn(move || {
        let (socket, _) = listener.accept().unwrap();
        socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut ws = tungstenite::accept_hdr(socket, |_: &Handshake, mut response: Response| {
            response.headers_mut().insert("X-FigCraft-Assets", crate::assets_wire::PROTOCOL.parse().unwrap());
            response.headers_mut().insert("X-FigCraft-Previews", crate::previews::PROTOCOL.parse().unwrap());
            Ok(response)
        })
        .unwrap();
        let tungstenite::Message::Binary(bytes) = ws.read().unwrap() else { panic!("no hello") };
        let message::ClientMsg::Hello(mut hello) = message::decode(&bytes, 1 << 20).unwrap() else { panic!("no hello") };
        let mut core = figcraft_collab::Server::new(document().unwrap(), "SyntheticAssetSessionSecret", Limits::default());
        hello.client_version = hello.client_version.split_whitespace().filter(|w| *w != message::DELTA_SNAPSHOT).collect::<Vec<_>>().join(" ");
        let (_, outs) = core.join_as(hello, message::Access::Edit).unwrap();
        for out in outs {
            if let figcraft_collab::Outgoing::To(_, welcome @ ServerMsg::Welcome { .. }) = out {
                ws.send(tungstenite::Message::Binary(crate::assets_wire::server(&welcome, true, true).unwrap().into())).unwrap();
            }
        }
        // Header and IHDR intact (dimensions pass), pixel data corrupt.
        let mut corrupt = picture(5).unwrap();
        let idat = corrupt.windows(4).position(|w| w == b"IDAT").unwrap();
        for b in &mut corrupt[idat + 6..idat + 14] {
            *b ^= 0x5a;
        }
        let reply = |request: Request, png: Vec<u8>| {
            let msg = ServerMsg::Preview { request, bytes: Some(figcraft_assets::Blob(Arc::new(png))), error: None };
            tungstenite::Message::Binary(message::encode(&msg).unwrap().into())
        };
        let mut received = Vec::new();
        loop {
            let Ok(tungstenite::Message::Binary(bytes)) = ws.read() else { break };
            let message::ClientMsg::FetchPreviews(batch) = message::decode::<message::ClientMsg>(&bytes, 1 << 20).unwrap() else { continue };
            for request in batch {
                received.push(request.clone());
                seen_tx.send(request.clone()).unwrap();
                match received.len() {
                    1 => ws.send(reply(request, corrupt.clone())).unwrap(),
                    // Sent only after the guest expired the withheld ones: a late answer, then a live one.
                    10 => {
                        ws.send(reply(received[1].clone(), picture(9).unwrap())).unwrap();
                        ws.send(reply(request, picture(9).unwrap())).unwrap();
                    }
                    _ => {} // Deliberately withheld.
                }
            }
        }
    });
    let (guest, mut probe, client) = joined(invite).unwrap();
    let requests: Vec<Request> = ["left", "right"]
        .iter()
        .flat_map(|key| {
            let asset = client.document().images[*key].remote_reference().unwrap();
            [64, 128, 256, 512, 1024].map(|side| Request { asset: asset.clone(), side })
        })
        .collect();
    for request in &requests {
        assert!(matches!(preview::resolve(request), Display::Pending));
    }
    // The wire strips the local cache scope: match what the host saw back to the guest's request.
    let next = || {
        let got = seen.recv_timeout(Duration::from_secs(3)).unwrap();
        requests.iter().find(|r| r.asset.sha256 == got.asset.sha256 && r.side == got.side).unwrap().clone()
    };
    let first: Vec<Request> = (0..9).map(|_| next()).collect(); // Eight slots, plus the one the corrupt answer freed.
    assert!(seen.recv_timeout(Duration::from_millis(500)).is_err(), "eight withheld requests hold every slot");
    probe.wait("corrupt preview discarded", |_| matches!(preview::resolve(&first[0]), Display::Unsupported));
    assert!(preview::load(&first[0]).is_none(), "a preview that cannot decode must not be cached");

    guest.expire_previews();
    let last = next();
    assert!(!first.contains(&last));
    probe.wait("the request sent after expiry is answered", |_| preview::load(&last).is_some());
    assert!(preview::load(&first[1]).is_none(), "a late answer is dropped");
    assert!(matches!(preview::resolve(&first[1]), Display::Unsupported), "an expired preview falls back to the original");
    assert!(!probe.events.iter().any(|e| matches!(e, Event::Status(Status::Failed { .. } | Status::Reconnecting { .. }))));
    drop(guest);
    server.join().unwrap();
}

#[test]
fn a_lazy_backing_supplies_previews_without_a_cached_original() {
    let _cache = isolated();
    use figcraft_assets::preview::{self, Request};
    use std::sync::atomic::{AtomicUsize, Ordering};
    #[derive(Debug)]
    struct Backing {
        key: String,
        bytes: Arc<Vec<u8>>,
        reads: Arc<AtomicUsize>,
    }
    impl figcraft_doc::ImageLoader for Backing {
        fn store_id(&self) -> u64 {
            1855
        }
        fn load(&self, key: &str) -> Option<Arc<Vec<u8>>> {
            if key != self.key {
                return None;
            }
            self.reads.fetch_add(1, Ordering::Relaxed);
            Some(self.bytes.clone())
        }
        fn stream_to(&self, key: &str, out: &mut dyn std::io::Write) -> std::io::Result<bool> {
            let Some(bytes) = self.load(key) else { return Ok(false) };
            out.write_all(&bytes)?;
            Ok(true)
        }
    }
    let mut pixels = figcraft_render::Pixmap::new(512, 512).unwrap();
    for p in pixels.data_mut().chunks_exact_mut(4) {
        p.copy_from_slice(&[17, 139, 93, 255]);
    }
    let bytes = Arc::new(figcraft_render::encode_png(&pixels).unwrap());
    let source = figcraft_assets::AssetRef::of(&bytes);
    let reads = Arc::new(AtomicUsize::new(0));
    let backing = Arc::new(Backing { key: source.sha256.clone(), bytes: bytes.clone(), reads: reads.clone() });
    let mut doc = Document::new("Synthetic lazy preview backing");
    doc.images.insert(source.sha256.clone(), ImageData::lazy(source.sha256.clone(), source.len, 512, 512, backing));
    let node = doc.create(doc.first_page().unwrap(), NodeKind::Rectangle, "Image", 0.0, 0.0, 100.0, 100.0).unwrap();
    doc.get_mut(node).unwrap().fills = vec![Paint::image(&source.sha256, ImageScaleMode::Fill)];
    let (_host, invite) = host(doc).unwrap();
    let (_guest, mut probe, client) = joined(invite).unwrap();
    assert_eq!(reads.load(Ordering::Relaxed), 0, "joining must keep the archive loader lazy");
    assert!(cache::load(&source).is_err(), "there is no disposable host original to fall back to");
    let asset = client.document().images[&source.sha256].remote_reference().unwrap();
    let request = Request { asset: asset.clone(), side: 128 };
    assert!(matches!(preview::resolve(&request), preview::Display::Pending));
    probe.wait("preview from the retained lazy backing", |_| preview::load(&request).is_some());
    assert_eq!(reads.load(Ordering::Relaxed), 1);
    assert!(cache::load(&asset).is_err(), "the guest only requested a preview");
}

#[test]
fn joining_a_lazy_archive_does_not_read_originals() {
    let _cache = isolated();
    use std::sync::atomic::{AtomicUsize, Ordering};
    #[derive(Debug)]
    struct Backing {
        key: String,
        bytes: Arc<Vec<u8>>,
        reads: Arc<AtomicUsize>,
    }
    impl figcraft_doc::ImageLoader for Backing {
        fn store_id(&self) -> u64 {
            1855
        }
        fn load(&self, key: &str) -> Option<Arc<Vec<u8>>> {
            if key != self.key {
                return None;
            }
            self.reads.fetch_add(1, Ordering::Relaxed);
            Some(self.bytes.clone())
        }
        fn stream_to(&self, key: &str, out: &mut dyn std::io::Write) -> std::io::Result<bool> {
            let Some(bytes) = self.load(key) else { return Ok(false) };
            out.write_all(&bytes)?;
            Ok(true)
        }
    }
    let mut pixels = figcraft_render::Pixmap::new(512, 512).unwrap();
    for p in pixels.data_mut().chunks_exact_mut(4) {
        p.copy_from_slice(&[17, 139, 93, 255]);
    }
    let bytes = Arc::new(figcraft_render::encode_png(&pixels).unwrap());
    let source = figcraft_assets::AssetRef::of(&bytes);
    let reads = Arc::new(AtomicUsize::new(0));
    let backing = Arc::new(Backing { key: source.sha256.clone(), bytes: bytes.clone(), reads: reads.clone() });
    let mut doc = Document::new("Synthetic lazy preview backing");
    doc.images.insert(source.sha256.clone(), ImageData::lazy(source.sha256.clone(), source.len, 512, 512, backing));
    let node = doc.create(doc.first_page().unwrap(), NodeKind::Rectangle, "Image", 0.0, 0.0, 100.0, 100.0).unwrap();
    doc.get_mut(node).unwrap().fills = vec![Paint::image(&source.sha256, ImageScaleMode::Fill)];
    let (_host, invite) = host(doc).unwrap();
    let (_guest, _probe, client) = joined(invite).unwrap();
    assert_eq!(reads.load(Ordering::Relaxed), 0, "joining must keep the archive loader lazy");
    assert!(cache::load(&source).is_err(), "there is no disposable host original to fall back to");
    assert!(client.document().images[&source.sha256].remote_reference().is_some());
}
