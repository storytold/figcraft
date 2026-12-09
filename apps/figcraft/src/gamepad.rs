//! Controllers for the prototype player's key/gamepad triggers: the buttons held, as bits at their
//! standard gamepad layout indices (`figcraft_doc::proto::GAMEPAD_BUTTONS`).
//! Windows reads Windows.Gaming.Input (Xbox-compatible controllers, through the `windows` crate the
//! app already uses); macOS reads the GameController framework (each connected controller's
//! extended gamepad). Linux and FreeBSD report none yet: the usual Rust controller library links
//! the system's libudev on Linux, which the pure-Rust builds avoid.

/// The standard layout's buttons held on any controller (bit i: index i).
#[cfg(target_os = "windows")]
pub fn held() -> u32 {
    use windows::Gaming::Input::{Gamepad, GamepadButtons as B};
    // The standard index of each button Windows reports; the triggers are analog (down past halfway).
    const MAP: [(B, u32); 14] = [
        (B::A, 0),
        (B::B, 1),
        (B::X, 2),
        (B::Y, 3),
        (B::LeftShoulder, 4),
        (B::RightShoulder, 5),
        (B::View, 8),
        (B::Menu, 9),
        (B::LeftThumbstick, 10),
        (B::RightThumbstick, 11),
        (B::DPadUp, 12),
        (B::DPadDown, 13),
        (B::DPadLeft, 14),
        (B::DPadRight, 15),
    ];
    let Ok(pads) = Gamepad::Gamepads() else { return 0 };
    let mut held = 0;
    for pad in pads {
        let Ok(r) = pad.GetCurrentReading() else { continue };
        for (b, i) in MAP {
            if r.Buttons.contains(b) {
                held |= 1 << i;
            }
        }
        if r.LeftTrigger > 0.5 {
            held |= 1 << 6;
        }
        if r.RightTrigger > 0.5 {
            held |= 1 << 7;
        }
    }
    held
}

/// The standard index of each button of a GameController extended gamepad, by its key path there.
/// The options button is the left one of the middle pair (View, Share, Select), menu the right one.
#[cfg(any(target_os = "macos", test))]
const EXTENDED_GAMEPAD: [(&str, u32); 17] = [
    ("buttonA", 0),
    ("buttonB", 1),
    ("buttonX", 2),
    ("buttonY", 3),
    ("leftShoulder", 4),
    ("rightShoulder", 5),
    ("leftTrigger", 6),
    ("rightTrigger", 7),
    ("buttonOptions", 8),
    ("buttonMenu", 9),
    ("leftThumbstickButton", 10),
    ("rightThumbstickButton", 11),
    ("dpad.up", 12),
    ("dpad.down", 13),
    ("dpad.left", 14),
    ("dpad.right", 15),
    ("buttonHome", 16),
];

/// One button of an extended gamepad as read: pressed, and how far (0 to 1).
#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy, Debug, Default)]
struct Button {
    pressed: bool,
    value: f32,
}

/// The standard layout's bits held on one extended gamepad, `button` reading the button at a key
/// path of `EXTENDED_GAMEPAD` (None: the controller has no such button). The triggers are analog
/// and count past halfway, as on Windows; every other button counts while pressed.
#[cfg(any(target_os = "macos", test))]
fn extended_gamepad_held(mut button: impl FnMut(&str) -> Option<Button>) -> u32 {
    let mut held = 0;
    for (path, i) in EXTENDED_GAMEPAD {
        let Some(b) = button(path) else { continue };
        let down = if matches!(i, 6 | 7) { b.value > 0.5 } else { b.pressed };
        if down {
            held |= 1 << i;
        }
    }
    held
}

/// The standard layout's buttons held on any controller (bit i: index i).
#[cfg(target_os = "macos")]
pub fn held() -> u32 {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, Sel};
    use objc2::{ClassType, Message};
    use objc2_foundation::{NSArray, NSNumber, NSObjectNSKeyValueCoding, NSString};
    use objc2_game_controller::GCController;
    use std::ffi::CString;

    // The bindings' typed getters (`GCController::controllers`, `extendedGamepad`, `buttonA` …) are
    // `unsafe`, which the workspace forbids; key-value coding reads the same properties safely. A key
    // nothing answers to raises an Objective-C exception, so its getter is asked for first.
    fn get(obj: &NSObject, key: &str, getter: &str) -> Option<Retained<AnyObject>> {
        let sel = Sel::register(&CString::new(getter).ok()?);
        if !obj.respondsToSelector(sel) {
            return None;
        }
        obj.valueForKey(&NSString::from_str(key))
    }
    fn object(value: Retained<AnyObject>) -> Option<Retained<NSObject>> {
        value.downcast::<NSObject>().ok()
    }
    fn number(obj: &NSObject, key: &str, getter: &str) -> Option<Retained<NSNumber>> {
        get(obj, key, getter)?.downcast::<NSNumber>().ok()
    }
    fn button(pad: &NSObject, path: &str) -> Option<Button> {
        let mut element = pad.retain();
        for key in path.split('.') {
            element = object(get(&element, key, key)?)?;
        }
        Some(Button {
            pressed: number(&element, "pressed", "isPressed")?.boolValue(),
            value: number(&element, "value", "value").map_or(0.0, |n| n.floatValue()),
        })
    }

    let class: &AnyObject = GCController::class().as_ref();
    let Some(class) = class.downcast_ref::<NSObject>() else { return 0 };
    let Some(list) = get(class, "controllers", "controllers") else { return 0 };
    let Ok(list) = list.downcast::<NSArray>() else { return 0 };
    let mut held = 0;
    for controller in list.to_vec() {
        let Some(controller) = object(controller) else { continue };
        let Some(pad) = get(&controller, "extendedGamepad", "extendedGamepad").and_then(object) else {
            continue;
        };
        held |= extended_gamepad_held(|path| button(&pad, path));
    }
    held
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub fn held() -> u32 {
    0
}

#[cfg(test)]
mod tests {
    use super::{Button, EXTENDED_GAMEPAD, extended_gamepad_held};

    const PRESSED: Button = Button { pressed: true, value: 1.0 };

    /// A stubbed extended gamepad: the buttons at `down` pressed, the others up, none missing.
    fn pad<'a>(down: &'a [&'a str]) -> impl FnMut(&str) -> Option<Button> + 'a {
        move |path| Some(if down.contains(&path) { PRESSED } else { Button::default() })
    }

    #[test]
    fn each_extended_gamepad_button_sets_its_standard_index() {
        let expected = [
            ("buttonA", 0),
            ("buttonB", 1),
            ("buttonX", 2),
            ("buttonY", 3),
            ("leftShoulder", 4),
            ("rightShoulder", 5),
            ("leftTrigger", 6),
            ("rightTrigger", 7),
            ("buttonOptions", 8),
            ("buttonMenu", 9),
            ("leftThumbstickButton", 10),
            ("rightThumbstickButton", 11),
            ("dpad.up", 12),
            ("dpad.down", 13),
            ("dpad.left", 14),
            ("dpad.right", 15),
            ("buttonHome", 16),
        ];
        for (path, i) in expected {
            assert_eq!(extended_gamepad_held(pad(&[path])), 1 << i, "{path}");
        }
        // Every one of the standard layout's 17 buttons, each once.
        let all: Vec<&str> = EXTENDED_GAMEPAD.iter().map(|(p, _)| *p).collect();
        assert_eq!(extended_gamepad_held(pad(&all)), (1 << 17) - 1);
    }

    #[test]
    fn nothing_pressed_holds_nothing() {
        assert_eq!(extended_gamepad_held(pad(&[])), 0);
        assert_eq!(extended_gamepad_held(|_| None), 0);
    }

    #[test]
    fn triggers_count_past_halfway() {
        let trigger = |value: f32| {
            move |path: &str| {
                // `pressed` says the opposite of the value, so only the value can decide.
                let b = Button { pressed: value <= 0.5, value };
                Some(if path == "leftTrigger" || path == "rightTrigger" { b } else { Button::default() })
            }
        };
        assert_eq!(extended_gamepad_held(trigger(0.5)), 0);
        assert_eq!(extended_gamepad_held(trigger(0.2)), 0);
        assert_eq!(extended_gamepad_held(trigger(0.51)), 1 << 6 | 1 << 7);
        assert_eq!(extended_gamepad_held(trigger(1.0)), 1 << 6 | 1 << 7);
    }

    #[test]
    fn other_buttons_count_while_pressed_whatever_their_value() {
        let light = |path: &str| (path == "buttonA").then_some(Button { pressed: true, value: 0.1 });
        assert_eq!(extended_gamepad_held(light), 1);
        let deep = |path: &str| (path == "buttonB").then_some(Button { pressed: false, value: 0.9 });
        assert_eq!(extended_gamepad_held(deep), 0);
    }

    #[test]
    fn a_button_the_controller_lacks_is_skipped() {
        // No home button (older controllers): the rest still read.
        let no_home = |path: &str| (path != "buttonHome").then_some(PRESSED);
        assert_eq!(extended_gamepad_held(no_home), (1 << 16) - 1);
    }
}
