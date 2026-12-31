//! Applies native macOS vibrancy behind the tab bar.
//!
//! The standard window-vibrancy implementation adds a visual effect
//! view that can obscure wgpu's Metal rendering layer. Moving the
//! effect layer behind it keeps the application visible while allowing
//! the native material to show through transparent regions.
//!
//! We identify the newly added effect view by comparing subviews
//! before and after installation, avoiding reliance on private view
//! tags or modifications to the window hierarchy.

use objc2::{ClassType, rc::Retained, runtime::NSObjectProtocol};
use objc2_app_kit::{
    NSApplication, NSAppearance, NSAppearanceCustomization,
    NSView, NSVisualEffectView,
};
use objc2_foundation::{MainThreadMarker, NSString};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use window_vibrancy::{apply_vibrancy, clear_vibrancy, NSVisualEffectMaterial};

pub struct Vibrancy {
    view: Retained<NSView>,
    dark: Option<bool>,
}

impl Vibrancy {
    pub fn update_appearance(&mut self, dark: bool) {
        if self.dark == Some(dark) {
            return;
        }

        let name = if dark {
            "NSAppearanceNameDarkAqua"
        } else {
            "NSAppearanceNameAqua"
        };

        if let Some(appearance) =
            NSAppearance::appearanceNamed(&NSString::from_str(name))
        {
            self.view.setAppearance(Some(&appearance));
            self.dark = Some(dark);
        }
    }
}

pub fn install(cc: &eframe::CreationContext<'_>) -> Option<Vibrancy> {
    let Some(mtm) = MainThreadMarker::new() else {
        return None;
    };

    let Ok(handle) = cc.window_handle() else {
        return None;
    };

    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return None;
    };

    // Find the native content view matching our window handle.
    let app = NSApplication::sharedApplication(mtm);

    let Some(view) = app.windows().to_vec()
        .into_iter()
        .filter_map(|window| window.contentView())
        .find(|view| {
            Retained::as_ptr(view).cast::<std::ffi::c_void>()
                == appkit.ns_view.as_ptr().cast_const()
        })
    else {
        log::warn!("Could not find Figcraft's native view");
        return None;
    };

    // Remember the existing subviews.
    let before = view.subviews().to_vec();

    // Install native macOS vibrancy.
    if let Err(e) = apply_vibrancy(
        cc,
        NSVisualEffectMaterial::Titlebar,
        None,
        Some(10.0),
    ) {
        log::warn!("Failed to apply vibrancy: {e}");
        return None;
    }

    // Find the newly added visual effect view.
    let after = view.subviews().to_vec();

    for child in &after {
        let existed = before.iter().any(|old| {
            Retained::as_ptr(old) == Retained::as_ptr(child)
        });

        if existed {
            continue;
        }

        if child.isKindOfClass(NSVisualEffectView::class()) {
            child.setWantsLayer(true);

            if let Some(layer) = child.layer() {
                // Keep the vibrancy layer behind wgpu's Metal rendering layer.
                layer.setZPosition(-1.0);
                return Some(Vibrancy {
                  view: child.clone(),
                  dark: None,
                });
            }
        }
    }

    // Avoid leaving the editor obscured.
    log::warn!("Could not position vibrancy layer");

    if let Err(e) = clear_vibrancy(cc) {
        log::warn!("Failed to clear vibrancy: {e}");
    }

    None
}
