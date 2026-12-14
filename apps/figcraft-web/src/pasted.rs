//! Images pasted into the page. eframe's paste event carries only text, so an image copied
//! elsewhere (a screenshot, a picture from a web page) comes in here, and reaches the app as an
//! image paste event, the way the desktop shell sends one. The app then reads it as any clipboard
//! image ([`take_png`]), under the same limits. An image pasted into a comment's composer goes back
//! to that composer by itself, never through the paste event.

use std::cell::RefCell;
use std::sync::Arc;

use egui::{Event, Key, RawInput};
use figcraft_ui_egui::FigApp;
use figcraft_ui_egui::comments::CommentPaste;
use wasm_bindgen::JsCast as _;
use wasm_bindgen::closure::Closure;

/// A pasted image's contents, or why they couldn't be read.
type Read = Result<Vec<u8>, String>;

#[derive(Default)]
struct Pasted {
    /// The image in this paste, until the next frame says whether to read it.
    file: Option<web_sys::File>,
    /// The reads that ended since the last frame: each image's contents once the browser has handed
    /// them over, or why it couldn't, with the comment composer it was pasted in, if any.
    read: Vec<(Option<CommentPaste>, Read)>,
    /// For the app to take during this frame only: a paste it ignores (a panel field has the
    /// keyboard) must not linger for a later one.
    png: Option<Vec<u8>>,
}

thread_local! {
    static PASTED: RefCell<Pasted> = RefCell::default();
}

/// Listen to the page's paste events, for the life of the page.
pub fn install(ctx: egui::Context) -> Result<(), wasm_bindgen::JsValue> {
    let document = web_sys::window().and_then(|w| w.document()).ok_or("the page has no document")?;
    let listener = Closure::<dyn Fn(web_sys::ClipboardEvent)>::new(move |e: web_sys::ClipboardEvent| {
        // Text is eframe's. As it does, ignore pastes aimed at something other than the app.
        if let Some(data) = e.clipboard_data()
            && ctx.input(|i| i.focused)
            && data.get_data("text").is_ok_and(|t| t.is_empty())
        {
            PASTED.with_borrow_mut(|p| p.file = image_file(&data));
            ctx.request_repaint();
        }
    });
    document.add_event_listener_with_callback("paste", listener.as_ref().unchecked_ref())?;
    listener.forget();
    Ok(())
}

fn image_file(data: &web_sys::DataTransfer) -> Option<web_sys::File> {
    let files = data.files()?;
    (0..files.length()).filter_map(|i| files.get(i)).find(|f| f.type_().starts_with("image/"))
}

/// For the frame about to draw. The keys of a paste arrive with its event: Cmd/Ctrl+V's press would
/// paste our own copied layers, so it gives way to the image, as it does to text; Shift or Alt mean
/// a command of its own, that doesn't read the clipboard.
pub fn begin_frame(fig: &mut FigApp, raw_input: &mut RawInput, ctx: &egui::Context) {
    let (file, reads) = PASTED.with_borrow_mut(|p| {
        p.png = None;
        (p.file.take(), std::mem::take(&mut p.read))
    });
    // First what has been read: an image that arrives with the key that sends its message goes
    // with it (this is before the frame draws), and what it took counts before another paste.
    for (comment, read) in reads {
        match (comment, read) {
            (Some(comment), read) => fig.comment_paste_arrived(comment, read),
            (None, Ok(png)) => {
                let first = PASTED.with_borrow_mut(|p| p.png.replace(png).is_none());
                // The app reads the image from `take_png`, on the desktop from the clipboard itself.
                if first {
                    raw_input.events.push(Event::PasteImage(Arc::default()));
                }
            }
            (None, Err(why)) => fig.toast(why),
        }
    }
    let command = |e: &Event| matches!(e, Event::Key { key: Key::V, pressed: true, modifiers, .. } if modifiers.shift || modifiers.alt);
    if let Some(file) = file.filter(|_| !raw_input.events.iter().any(command)) {
        raw_input.events.retain(|e| !matches!(e, Event::Key { key: Key::V, pressed: true, .. }));
        // Pasted into a comment's composer: the image is that composer's, and is read only if its
        // message has room for it besides its images and the pastes into it still being read.
        let comment = match fig.image_paste_started(&file.name(), file.size()) {
            Some(Err(why)) => {
                fig.toast(why);
                return;
            }
            Some(Ok(comment)) => Some(comment),
            None => None,
        };
        let ctx = ctx.clone();
        wasm_bindgen_futures::spawn_local(async move {
            let read = crate::web::read_file(&file).await;
            PASTED.with_borrow_mut(|p| p.read.push((comment, read)));
            ctx.request_repaint();
        });
    }
}

/// The image pasted this frame.
pub fn take_png() -> Option<Vec<u8>> {
    PASTED.with_borrow_mut(|p| p.png.take())
}
