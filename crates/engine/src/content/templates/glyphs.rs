//! Original icons for the starter templates: each is one outline drawn for FigCraft from straight
//! lines, arcs and simple curves on a 24 px grid (2 px margin, 2 px round strokes).

/// An icon: its name and its outline as SVG path data on the 24 px grid.
pub(super) struct Glyph {
    pub name: &'static str,
    pub path: &'static str,
}

macro_rules! glyphs {
    ($($id:ident $name:literal $path:literal)*) => {
        $(pub(super) const $id: Glyph = Glyph { name: $name, path: $path };)*
        /// Every icon, in the order the icon set lays them out.
        pub(super) const ALL: &[Glyph] = &[$($id),*];
    };
}

glyphs! {
    HOME "Home" "M4 11 L12 4 L20 11 V20 H4 Z M10 20 V14 H14 V20"
    SEARCH "Search" "M5 11 a6 6 0 1 0 12 0 a6 6 0 1 0 -12 0 M15.5 15.5 L20 20"
    USER "User" "M8 8 a4 4 0 1 0 8 0 a4 4 0 1 0 -8 0 M4 20 C4 16.5 7.5 14.5 12 14.5 C16.5 14.5 20 16.5 20 20"
    BELL "Bell" "M6 17 V11 C6 7.5 8.5 5 12 5 C15.5 5 18 7.5 18 11 V17 M4 17 H20 M10.5 20 H13.5"
    MESSAGE "Message" "M4 5 H20 V16 H10 L6 19.5 V16 H4 Z"
    SEND "Send" "M20.5 3.5 L10 14 M20.5 3.5 L14.5 20.5 L10 14 L3.5 9.5 Z"
    HEART "Heart" "M12 20 L4.5 12.5 C2.5 10.5 2.5 7.5 4.5 5.8 C6.5 4 9.5 4.5 12 7.5 C14.5 4.5 17.5 4 19.5 5.8 C21.5 7.5 21.5 10.5 19.5 12.5 Z"
    STAR "Star" "M12 3.5 L14.6 9 L20.5 9.8 L16.2 14 L17.3 20 L12 17.1 L6.7 20 L7.8 14 L3.5 9.8 L9.4 9 Z"
    PIN "Pin" "M12 21 C9 18 5 14 5 10 C5 6 8 3 12 3 C16 3 19 6 19 10 C19 14 15 18 12 21 Z M9.5 10 a2.5 2.5 0 1 0 5 0 a2.5 2.5 0 1 0 -5 0"
    GLOBE "Globe" "M4 12 a8 8 0 1 0 16 0 a8 8 0 1 0 -16 0 M4 12 H20 M12 4 C9.5 6.5 8.5 9 8.5 12 C8.5 15 9.5 17.5 12 20 M12 4 C14.5 6.5 15.5 9 15.5 12 C15.5 15 14.5 17.5 12 20"
    MOUNTAIN "Mountain" "M3 19 L9 7 L13 14 L16 10 L21 19 Z"
    SUN "Sun" "M8 12 a4 4 0 1 0 8 0 a4 4 0 1 0 -8 0 M12 3 V5 M12 19 V21 M3 12 H5 M19 12 H21 M5.6 5.6 L7 7 M17 17 L18.4 18.4 M5.6 18.4 L7 17 M17 7 L18.4 5.6"
    MOON "Moon" "M19.5 14.5 A7.5 7.5 0 1 1 9.5 4.5 A6 6 0 0 0 19.5 14.5 Z"
    CAMERA "Camera" "M3 8 H7 L9 5 H15 L17 8 H21 V19 H3 Z M8.5 13 a3.5 3.5 0 1 0 7 0 a3.5 3.5 0 1 0 -7 0"
    IMAGE "Image" "M4 5 H20 V19 H4 Z M4 16 L9 11 L13 15 L15.5 12.5 L20 17 M14 8.5 a1.5 1.5 0 1 0 3 0 a1.5 1.5 0 1 0 -3 0"
    PLAY "Play" "M8 5 L19 12 L8 19 Z"
    CLOCK "Clock" "M4 12 a8 8 0 1 0 16 0 a8 8 0 1 0 -16 0 M12 7.5 V12 L15 14"
    CALENDAR "Calendar" "M4 6 H20 V20 H4 Z M4 10.5 H20 M8 4 V8 M16 4 V8"
    MAIL "Mail" "M3 6 H21 V18 H3 Z M3 7 L12 13.5 L21 7"
    PHONE "Phone" "M7 3 H17 V21 H7 Z M11 18 H13"
    FILE "File" "M6 3 H14 L19 8 V21 H6 Z M14 3 V8 H19"
    FOLDER "Folder" "M3 6 H9.5 L11.5 8.5 H21 V19 H3 Z"
    CHART "Chart" "M4 20 H20 M7 20 V12 M12 20 V6 M17 20 V10"
    LAYERS "Layers" "M12 4 L20 8.5 L12 13 L4 8.5 Z M4 12.5 L12 17 L20 12.5 M4 16.5 L12 21 L20 16.5"
    GRID "Grid" "M4 4 H10 V10 H4 Z M14 4 H20 V10 H14 Z M4 14 H10 V20 H4 Z M14 14 H20 V20 H14 Z"
    LIST "List" "M9 6 H20 M9 12 H20 M9 18 H20 M4 6 H5 M4 12 H5 M4 18 H5"
    SLIDERS "Sliders" "M4 7 H10 M14 7 H20 M10 7 a2 2 0 1 0 4 0 a2 2 0 1 0 -4 0 M4 17 H8 M12 17 H20 M8 17 a2 2 0 1 0 4 0 a2 2 0 1 0 -4 0"
    FILTER "Filter" "M4 5 H20 L14 12.5 V19 L10 17 V12.5 Z"
    BOOKMARK "Bookmark" "M7 4 H17 V20 L12 16 L7 20 Z"
    CART "Cart" "M3 4 H5.5 L8 15 H18 L20 7.5 H6.5 M8.5 19 a1 1 0 1 0 2 0 a1 1 0 1 0 -2 0 M15.5 19 a1 1 0 1 0 2 0 a1 1 0 1 0 -2 0"
    LOCK "Lock" "M5 11 H19 V20 H5 Z M8 11 V8 C8 5.8 9.8 4 12 4 C14.2 4 16 5.8 16 8 V11 M12 14.5 V16.5"
    EYE "Eye" "M3 12 C5.5 7.5 8.5 5.5 12 5.5 C15.5 5.5 18.5 7.5 21 12 C18.5 16.5 15.5 18.5 12 18.5 C8.5 18.5 5.5 16.5 3 12 Z M9 12 a3 3 0 1 0 6 0 a3 3 0 1 0 -6 0"
    EDIT "Edit" "M4 20 L4.5 16 L15.5 5 C16.3 4.2 17.7 4.2 18.5 5 L19 5.5 C19.8 6.3 19.8 7.7 19 8.5 L8 19.5 Z M13.5 7 L17 10.5"
    TRASH "Trash" "M4 7 H20 M9 7 V4 H15 V7 M6 7 L7 20 H17 L18 7 M10 11 V16 M14 11 V16"
    SHARE "Share" "M15 6 a3 3 0 1 0 6 0 a3 3 0 1 0 -6 0 M3 12 a3 3 0 1 0 6 0 a3 3 0 1 0 -6 0 M15 18 a3 3 0 1 0 6 0 a3 3 0 1 0 -6 0 M8.6 10.6 L15.4 7.4 M8.6 13.4 L15.4 16.6"
    DOWNLOAD "Download" "M12 4 V15 M7 10.5 L12 15.5 L17 10.5 M5 20 H19"
    UPLOAD "Upload" "M12 15.5 V4.5 M7 9 L12 4 L17 9 M5 20 H19"
    REFRESH "Refresh" "M19.5 12 A7.5 7.5 0 1 1 17.3 6.7 M19.5 3.5 V7.5 H15.5"
    PLUS "Plus" "M12 5 V19 M5 12 H19"
    MINUS "Minus" "M5 12 H19"
    CHECK "Check" "M5 12.5 L10 17.5 L19 7"
    CLOSE "Close" "M6 6 L18 18 M18 6 L6 18"
    INFO "Info" "M4 12 a8 8 0 1 0 16 0 a8 8 0 1 0 -16 0 M12 11 V16.5 M12 7.5 V8"
    ALERT "Alert" "M12 4 L21 19.5 H3 Z M12 10 V14 M12 16.5 V17"
    MENU "Menu" "M4 7 H20 M4 12 H20 M4 17 H20"
    MORE "More" "M4 12 a1 1 0 1 0 2 0 a1 1 0 1 0 -2 0 M11 12 a1 1 0 1 0 2 0 a1 1 0 1 0 -2 0 M18 12 a1 1 0 1 0 2 0 a1 1 0 1 0 -2 0"
    ARROW_LEFT "Arrow left" "M19 12 H5 M11 6 L5 12 L11 18"
    ARROW_RIGHT "Arrow right" "M5 12 H19 M13 6 L19 12 L13 18"
    ARROW_UP "Arrow up" "M12 19 V5 M6 11 L12 5 L18 11"
    ARROW_DOWN "Arrow down" "M12 5 V19 M6 13 L12 19 L18 13"
    CHEVRON_LEFT "Chevron left" "M15 6 L9 12 L15 18"
    CHEVRON_RIGHT "Chevron right" "M9 6 L15 12 L9 18"
    CHEVRON_DOWN "Chevron down" "M6 9 L12 15 L18 9"
    CHEVRON_UP "Chevron up" "M6 15 L12 9 L18 15"
}
