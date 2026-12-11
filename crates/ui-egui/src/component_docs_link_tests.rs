//! A component's documentation link opens through the platform's opener (which isolates the new
//! tab in the browser build), and only when it passes the check that setting one does: a link
//! from a shared file or library that isn't an http(s) link the browser can open asks for nothing.

use std::sync::{Arc, Mutex};

use figcraft_engine::Session;

use crate::component_panel::open_docs;
use crate::{FigApp, Services};

/// Records every URL the app asks the platform to open.
#[derive(Default, Clone)]
struct Opened(Arc<Mutex<Vec<String>>>);

impl Services for Opened {
    fn open_url(&mut self, url: &str) {
        self.0.lock().unwrap().push(url.to_string());
    }
}

#[test]
fn a_documentation_link_opens_through_the_platform_and_only_a_web_link() {
    let opened = Opened::default();
    let mut app = FigApp::new(Session::new(), Box::new(opened.clone()));
    for refused in ["javascript:alert(1)", "mailto:design@example.com", "file:///C:/x", "https://exa|mple.com", "https://", ""] {
        open_docs(&mut app, refused);
    }
    assert!(opened.0.lock().unwrap().is_empty(), "{:?}", opened.0.lock().unwrap());
    open_docs(&mut app, " https://design.example.com/button#usage ");
    assert_eq!(*opened.0.lock().unwrap(), ["https://design.example.com/button#usage"]);
}
