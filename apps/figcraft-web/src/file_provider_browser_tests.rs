//! Browser coverage for the shared host transport using synthetic FigCraft files.
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use base64::Engine as _;
use figcraft_engine::Session;
use figcraft_ui_egui::{FigApp, Services};
use js_sys::{ArrayBuffer, Reflect, Uint8Array};
use serde_json::{Value, json};
use wasm_bindgen::{JsCast as _, JsValue, closure::Closure};
use wasm_bindgen_test::*;

use crate::host::Bridge;

wasm_bindgen_test_configure!(run_in_browser);

const CONNECTION: &str = "account-current";
const OTHER_CONNECTION: &str = "account-previous";
const RESOURCE: &str = "project-1";
const NAME: &str = "Fixture.figcraft";
const DEVICE_NAME: &str = "FigCraft-browser-test-device-only.figcraft";
const OUTGOING: [&str; 4] = ["figcraft:ready", "figcraft:provider-open", "figcraft:provider-choose-destination", "figcraft:save"];

struct Page {
    canvas: web_sys::HtmlCanvasElement,
    bridge: Bridge,
    ctx: egui::Context,
    now_ms: u64,
    events: Rc<RefCell<Vec<(String, JsValue)>>>,
    observer: Closure<dyn FnMut(web_sys::CustomEvent)>,
}

impl Page {
    fn new() -> Result<Self, JsValue> {
        let document = web_sys::window().and_then(|window| window.document()).ok_or("expected a browser document")?;
        let canvas = document.create_element("canvas")?.dyn_into::<web_sys::HtmlCanvasElement>()?;
        canvas.set_attribute("data-host", "page")?;
        let bridge = Bridge::connect(&canvas, true, None).ok_or("expected the shared page host")?;
        let ctx = egui::Context::default();
        let events = Rc::new(RefCell::new(Vec::new()));
        let observed = events.clone();
        let observer = Closure::<dyn FnMut(web_sys::CustomEvent)>::new(move |event: web_sys::CustomEvent| {
            observed.borrow_mut().push((event.type_(), event.detail()));
        });
        let page = Self { canvas, bridge, ctx, now_ms: 0, events, observer };
        for kind in OUTGOING {
            page.canvas.add_event_listener_with_callback(kind, page.observer.as_ref().unchecked_ref())?;
        }
        page.bridge.listen(page.ctx.clone());
        page.bridge.post_ready();
        Ok(page)
    }

    fn send(&self, kind: &str, payload: JsValue) -> Result<(), JsValue> {
        let init = web_sys::CustomEventInit::new();
        init.set_detail(&payload);
        let event = web_sys::CustomEvent::new_with_event_init_dict(kind, &init)?;
        self.canvas.dispatch_event(&event)?;
        Ok(())
    }

    fn message(&self, kind: &str, fields: Value) -> Result<(), JsValue> {
        self.send(kind, js_sys::JSON::parse(&fields.to_string())?)
    }

    fn activate(&mut self, app: &mut FigApp) -> Result<(), JsValue> {
        self.message("figcraft:provider-resources", json!({"connectionId": CONNECTION, "resources": [{"id": RESOURCE, "name": NAME}]}))?;
        self.tick(app);
        assert!(app.file_providers.enabled());
        Ok(())
    }

    fn tick(&mut self, app: &mut FigApp) {
        self.now_ms += 16;
        self.bridge.frame(app, &self.ctx, self.now_ms);
        app.background_tick(&self.ctx);
        self.bridge.send_provider_requests(&app.file_providers, &self.ctx, self.now_ms);
    }

    fn count(&self, kind: &str) -> usize {
        self.events.borrow().iter().filter(|event| event.0 == kind).count()
    }

    fn take(&self, kind: &str) -> Result<JsValue, JsValue> {
        let mut events = self.events.borrow_mut();
        let index = events.iter().position(|event| event.0 == kind).ok_or_else(|| err(format!("missing {kind} event")))?;
        Ok(events.remove(index).1)
    }

    fn choose(&mut self, app: &mut FigApp) -> Result<String, JsValue> {
        app.save();
        self.tick(app);
        let event = self.take("figcraft:provider-choose-destination")?;
        assert_eq!(text(&event, "connectionId")?, CONNECTION);
        text(&event, "id")
    }

    fn choose_destination(&mut self, app: &mut FigApp, id: &str, destination: &str) -> Result<(), JsValue> {
        let mut fields = json!({"connectionId": CONNECTION, "id": id, "destination": destination});
        if destination == "device" {
            fields["name"] = json!(DEVICE_NAME);
        }
        self.message("figcraft:provider-destination", fields)?;
        self.tick(app);
        self.tick(app);
        Ok(())
    }

    fn acknowledge(&mut self, app: &mut FigApp, connection: &str, id: &str, resource: &str) -> Result<(), JsValue> {
        self.message("figcraft:provider-saved", json!({"connectionId": connection, "id": id, "resourceId": resource}))?;
        self.tick(app);
        Ok(())
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        for kind in OUTGOING {
            let _ = self.canvas.remove_event_listener_with_callback(kind, self.observer.as_ref().unchecked_ref());
        }
    }
}

/// Let the app exercise its real download route without writing to the test user's Downloads folder.
struct DeviceClick {
    document: web_sys::Document,
    calls: Rc<Cell<u32>>,
    observer: Closure<dyn FnMut(web_sys::Event)>,
}

impl DeviceClick {
    fn install() -> Result<Self, JsValue> {
        let document = web_sys::window().and_then(|window| window.document()).ok_or("expected a browser document")?;
        let calls = Rc::new(Cell::new(0));
        let observed = calls.clone();
        let observer = Closure::<dyn FnMut(web_sys::Event)>::new(move |event: web_sys::Event| {
            let anchor = event.target().and_then(|target| target.dyn_into::<web_sys::HtmlAnchorElement>().ok());
            if anchor.is_some_and(|anchor| anchor.download() == DEVICE_NAME && anchor.href().starts_with("blob:")) {
                event.prevent_default();
                observed.set(observed.get() + 1);
            }
        });
        document.add_event_listener_with_callback_and_bool("click", observer.as_ref().unchecked_ref(), true)?;
        Ok(Self { document, calls, observer })
    }
}

impl Drop for DeviceClick {
    fn drop(&mut self) {
        let _ = self.document.remove_event_listener_with_callback_and_bool("click", self.observer.as_ref().unchecked_ref(), true);
    }
}

struct TestServices;
impl Services for TestServices {
    fn downloads(&self) -> bool {
        true
    }

    fn download(&mut self, _: &str, _: &[u8]) -> bool {
        true
    }
}

fn err(message: impl ToString) -> JsValue {
    JsValue::from_str(&message.to_string())
}

fn field(object: &JsValue, name: &str) -> Result<JsValue, JsValue> {
    Reflect::get(object, &name.into())
}

fn text(object: &JsValue, name: &str) -> Result<String, JsValue> {
    field(object, name)?.as_string().ok_or_else(|| err(format!("missing string field {name}")))
}

fn project() -> Result<Session, JsValue> {
    let mut session = Session::empty();
    session.execute("file.new", &json!({})).map_err(err)?;
    edit(&mut session, 4)?;
    Ok(session)
}

fn edit(session: &mut Session, x: i32) -> Result<(), JsValue> {
    session.execute("shape.rectangle", &json!({"x": x, "y": 4, "width": 2, "height": 2})).map_err(err)?;
    Ok(())
}

#[wasm_bindgen_test]
fn shared_page_host_stays_disabled_until_resources_and_opens_only_the_matching_request() -> Result<(), JsValue> {
    let mut page = Page::new()?;
    let mut app = FigApp::new(Session::empty(), Box::new(TestServices));
    assert_eq!(field(&page.take("figcraft:ready")?, "provider")?.as_bool(), Some(true));
    assert!(!app.file_providers.connected());
    assert!(app.file_providers.request_open(RESOURCE).is_err());
    assert_eq!(page.count("figcraft:provider-open"), 0);

    page.activate(&mut app)?;
    let request = app.file_providers.request_open(RESOURCE).map_err(err)?;
    page.tick(&mut app);
    let opened = page.take("figcraft:provider-open")?;
    assert_eq!(text(&opened, "id")?, request);
    assert_eq!(text(&opened, "resourceId")?, RESOURCE);
    assert_eq!(text(&opened, "connectionId")?, CONNECTION);

    let captured = project()?.execute("file.saveAs", &json!({"data": true})).map_err(err)?;
    let base64 = captured["data"].as_str().ok_or("missing native archive")?;
    let bytes = base64::engine::general_purpose::STANDARD.decode(base64).map_err(err)?;
    let base = js_sys::JSON::parse(&json!({"connectionId": OTHER_CONNECTION, "id": request, "name": NAME}).to_string())?;
    assert!(Reflect::set(&base, &"bytes".into(), &Uint8Array::from(bytes.as_slice()).buffer().into())?);
    page.send("figcraft:provider-opened", base.clone())?;
    page.tick(&mut app);
    assert!(app.session.docs.is_empty());
    assert!(app.file_providers.busy());

    assert!(Reflect::set(&base, &"connectionId".into(), &CONNECTION.into())?);
    page.send("figcraft:provider-opened", base)?;
    page.tick(&mut app);
    assert_eq!(app.file_providers.bound_document(RESOURCE), Some(app.session.ds().map_err(err)?.uid));
    assert!(!app.file_providers.busy());
    Ok(())
}

#[wasm_bindgen_test]
fn shared_page_host_device_and_cancel_keep_the_checkpoint_dirty() -> Result<(), JsValue> {
    let mut app = FigApp::new(project()?, Box::new(TestServices));
    let mut page = Page::new()?;
    page.activate(&mut app)?;
    let uid = app.session.ds().map_err(err)?.uid;
    let device = DeviceClick::install()?;
    for destination in ["device", "cancel"] {
        let id = page.choose(&mut app)?;
        page.choose_destination(&mut app, &id, destination)?;
        page.acknowledge(&mut app, CONNECTION, &id, RESOURCE)?;
        assert_eq!(page.count("figcraft:save"), 0, "{destination} must not send a provider save");
        assert!(app.session.ds().map_err(err)?.is_dirty(), "{destination} must not acknowledge persistence");
        assert!(!app.file_providers.pending_for(uid));
    }
    assert_eq!(device.calls.get(), 1, "only the device choice clicks the local download link");
    assert_eq!(app.file_providers.bound_document(RESOURCE), None);
    Ok(())
}

#[wasm_bindgen_test]
fn shared_page_host_save_acknowledges_only_the_requested_resource_and_captured_revision() -> Result<(), JsValue> {
    let mut app = FigApp::new(project()?, Box::new(TestServices));
    let mut page = Page::new()?;
    page.activate(&mut app)?;
    let uid = app.session.ds().map_err(err)?.uid;

    let first = page.choose(&mut app)?;
    page.choose_destination(&mut app, &first, "provider")?;
    let initial_save = page.take("figcraft:save")?;
    assert_eq!(text(&initial_save, "connectionId")?, CONNECTION);
    let initial_id = text(&initial_save, "id")?;
    let buffer = field(&initial_save, "bytes")?.dyn_into::<ArrayBuffer>()?;
    figcraft_format::load_bytes_with_versions(&Uint8Array::new(&buffer).to_vec()).map_err(err)?;
    page.acknowledge(&mut app, CONNECTION, &initial_id, RESOURCE)?;
    assert!(!app.session.ds().map_err(err)?.is_dirty());
    assert_eq!(app.file_providers.bound_document(RESOURCE), Some(uid));

    edit(&mut app.session, 8)?;
    let choice = page.choose(&mut app)?;
    page.choose_destination(&mut app, &choice, "provider")?;
    let overwrite = page.take("figcraft:save")?;
    let id = text(&overwrite, "id")?;
    assert_eq!(text(&overwrite, "resourceId")?, RESOURCE);
    assert_eq!(field(&overwrite, "saveAs")?.as_bool(), Some(false));

    page.message("figcraft:saved", json!({"id": id}))?;
    page.acknowledge(&mut app, OTHER_CONNECTION, &id, RESOURCE)?;
    page.acknowledge(&mut app, CONNECTION, &id, "different-resource")?;
    assert!(app.file_providers.pending_for(uid));
    assert!(app.session.ds().map_err(err)?.is_dirty());
    assert_eq!(app.file_providers.bound_document("different-resource"), None);

    edit(&mut app.session, 12)?;
    page.acknowledge(&mut app, CONNECTION, &id, RESOURCE)?;
    assert!(!app.file_providers.pending_for(uid));
    assert!(app.session.ds().map_err(err)?.is_dirty(), "the later edit remains unsaved");
    assert_eq!(app.file_providers.bound_document(RESOURCE), Some(uid));
    app.session.execute("edit.undo", &json!({})).map_err(err)?;
    assert!(!app.session.ds().map_err(err)?.is_dirty(), "undoing the later edit returns to the saved checkpoint");
    Ok(())
}

#[wasm_bindgen_test]
fn disconnect_keeps_dirty_provider_documents_out_of_the_next_accounts_normal_save() -> Result<(), JsValue> {
    let mut app = FigApp::new(project()?, Box::new(TestServices));
    let mut page = Page::new()?;
    page.activate(&mut app)?;

    let id = page.choose(&mut app)?;
    page.choose_destination(&mut app, &id, "provider")?;
    page.take("figcraft:save")?;
    page.acknowledge(&mut app, CONNECTION, &id, RESOURCE)?;
    edit(&mut app.session, 8)?;

    page.message("figcraft:provider-disconnect", json!({"connectionId": CONNECTION}))?;
    page.tick(&mut app);
    assert!(!app.file_providers.connected());
    assert!(app.session.ds().map_err(err)?.is_dirty());
    app.save();
    page.tick(&mut app);
    assert_eq!(page.count("figcraft:save"), 0);

    page.message("figcraft:provider-resources", json!({"connectionId": OTHER_CONNECTION, "resources": []}))?;
    page.tick(&mut app);
    app.save();
    page.tick(&mut app);
    assert_eq!(page.count("figcraft:provider-choose-destination"), 0);
    app.save_as_dialog();
    page.tick(&mut app);
    let choose = page.take("figcraft:provider-choose-destination")?;
    assert_eq!(text(&choose, "connectionId")?, OTHER_CONNECTION);
    assert_eq!(field(&choose, "saveAs")?.as_bool(), Some(true));
    assert!(app.session.ds().map_err(err)?.is_dirty());
    Ok(())
}
