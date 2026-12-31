//! The Stroke Rounded set in [Hugeicons Free](https://github.com/hugeicons/hugeicons/tree/main/packages/core-free-icons).
//! The pinned package ships each icon as a list of SVG elements in a module, not an SVG file.
//! Read only that data. No package code is run, copied into the SVG or installed.

use std::fmt::Write;

/// `package/dist/esm/ArrowDownAZIcon.js` → `regular/arrow-down-az.svg`. Keep runs of
/// capitals and digits together, including the leading zero of names like `Home01Icon`.
pub(super) fn place(path: &str) -> Option<String> {
    let stem = path.strip_prefix("package/dist/esm/")?.strip_suffix("Icon.js")?;
    let bytes = stem.as_bytes();
    if !bytes.first()?.is_ascii_uppercase() || !bytes.iter().all(u8::is_ascii_alphanumeric) {
        return None;
    }
    let mut name = String::new();
    for (i, &c) in bytes.iter().enumerate() {
        if i > 0 {
            let prev = bytes[i - 1];
            let word = c.is_ascii_uppercase() && (!prev.is_ascii_uppercase() || bytes.get(i + 1).is_some_and(u8::is_ascii_lowercase));
            let number = c.is_ascii_digit() && !prev.is_ascii_digit() && !(prev == b'x' && i >= 2 && bytes[i - 2].is_ascii_digit());
            if word || number {
                name.push('-');
            }
        }
        name.push(char::from(c.to_ascii_lowercase()));
    }
    super::is_name(&name).then(|| format!("regular/{name}.svg"))
}

/// Only the four shapes and their literal attributes used by this release. A new format
/// must fail the install rather than silently dropping a shape or attributing it the wrong paint.
pub(super) fn svg(bytes: &[u8]) -> Option<String> {
    let source = std::str::from_utf8(bytes).ok()?;
    // Older names still have an icon of their own, preceded by a deprecation notice.
    let source = if source.starts_with("/** @deprecated ") { source.split_once(" */\n")?.1 } else { source };
    let (name, data) = source.strip_prefix("const ")?.split_once(" = [\n")?;
    if !name.ends_with("Icon") || !name.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    let data = data.strip_suffix(&format!("\n];\n\nexport {{ {name} as default }};\n//# sourceMappingURL={name}.js.map\n"))?;
    let mut out = String::from(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none">"#);
    for row in data.split(",\n") {
        let (tag, attrs) = row.strip_prefix("  [\"")?.strip_suffix(" }]")?.split_once("\", { ")?;
        if !matches!(tag, "path" | "circle" | "ellipse" | "rect") {
            return None;
        }
        write!(out, "<{tag}").ok()?;
        for attr in attrs.split(", ") {
            let (key, value) = attr.strip_suffix('"')?.split_once(": \"")?;
            if key != "key" {
                write!(out, " {}=\"{value}\"", attribute(key, value)?).ok()?;
            }
        }
        out.push_str("/>");
    }
    out.push_str("</svg>");
    Some(out)
}

/// Accept neither arbitrary XML attributes nor markup inside values. Keep `currentColor` so
/// the same SVG takes the tile's colour for preview and the chosen colour for insertion.
fn attribute<'a>(key: &'a str, value: &str) -> Option<&'a str> {
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_alphanumeric() || b" .-()".contains(&b)) {
        return None;
    }
    Some(match key {
        "d" | "cx" | "cy" | "r" | "rx" | "ry" | "x" | "y" | "width" | "height" | "opacity" | "transform" => key,
        "stroke" | "fill" if value == "currentColor" => key,
        "strokeWidth" => "stroke-width",
        "strokeLinecap" => "stroke-linecap",
        "strokeLinejoin" => "stroke-linejoin",
        "fillRule" => "fill-rule",
        "clipRule" => "clip-rule",
        _ => return None,
    })
}
