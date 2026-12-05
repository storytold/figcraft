//! Whether an import left out something the document draws: an `<image>` (a linked file, never
//! fetched, or a data URI that couldn't be read or was over budget) or content the tree never
//! holds, such as `<foreignObject>`, so the frame lacks some of the drawing.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use craft_svg::tree::{self, usvg};

/// Whether `svg` draws something the import leaves out: visible content the tree never holds
/// (`<foreignObject>`, `<canvas>`, `<iframe>`, `<video>`), or an `<image>` that usvg will drop
/// before the resolver can say so: one linked by a path or URL (nested SVGs never ask the resolver
/// for those), or one whose data URI doesn't decode (usvg decodes before it asks). The document
/// passes craft-svg's bounded preflight (entities, nodes, depth) before it is read, so the scan
/// costs no more than the import; one that fails it reports nothing, since the import refuses it
/// too. Parsed, so a comment holding `<image>` or spaces around `=` don't count.
///
/// It follows usvg where that is cheap: an element in the SVG namespace or none, the unprefixed
/// `href` over `xlink:href`, nothing under `display="none"` (attribute or `style`), and nothing in a
/// definition (`<defs>`, `<symbol>`, a mask, pattern, clip path or marker) that no `#id` in the
/// document points at. It goes no further: a definition pointed at only by something that itself
/// never draws is still counted. Such a false omission errs the safe way, since it only makes a
/// paste prefer the complete clipboard bitmap.
pub(super) fn drops_content(svg: &[u8], limits: &tree::Limits) -> bool {
    use usvg::roxmltree::{Document, Node, ParsingOptions};
    const SVG_NS: &str = "http://www.w3.org/2000/svg";
    const XLINK_NS: &str = "http://www.w3.org/1999/xlink";
    // The display that applies to an element: a `display` in `style` wins over the attribute, as
    // usvg applies the inline style after the presentation attribute.
    fn display<'a>(n: Node<'a, '_>) -> Option<&'a str> {
        let from_style = n.attribute("style").and_then(|style| {
            style.split(';').filter_map(|d| d.split_once(':')).filter(|(k, _)| k.trim() == "display").map(|(_, v)| v.trim()).next_back()
        });
        from_style.or_else(|| n.attribute("display").map(str::trim))
    }
    fn hidden(n: Node) -> bool {
        n.ancestors().any(|a| display(a) == Some("none"))
    }
    // Drawn content the tree leaves out; text, animation and scripts aren't (FigCraft imports text,
    // and the others draw nothing in a static copy).
    const LEFT_OUT: &[&str] = &["canvas", "foreignObject", "iframe", "video"];
    // Containers whose content draws only through a reference.
    const DEFINITIONS: &[&str] = &["clipPath", "defs", "marker", "mask", "pattern", "symbol"];
    let Ok(text) = std::str::from_utf8(svg) else { return false };
    if tree::preflight(text, limits).is_err() {
        return false;
    }
    // The same text with the same options as the preflight that just passed, so this parse is bounded too.
    let Ok(doc) = Document::parse_with_options(text, ParsingOptions { allow_dtd: limits.allow_dtd, ..ParsingOptions::default() }) else {
        return false;
    };
    // Every `#id` the document points at, from attributes and from text such as a `<style>` sheet.
    // A stray `#` only adds a name, which errs the safe way.
    let refs: std::collections::HashSet<&str> = doc
        .descendants()
        .flat_map(|n| n.attributes().map(|a| a.value()).chain(n.text()))
        .flat_map(|v| v.split('#').skip(1))
        .filter_map(|r| r.split(|c: char| c.is_whitespace() || matches!(c, ')' | '\'' | '"' | ';' | ',')).next())
        .collect();
    // Content under a definition draws only when something points at it, or at a node between.
    let unused = |n: Node| {
        let Some(def) = n.ancestors().find(|a| DEFINITIONS.contains(&a.tag_name().name())) else { return false };
        !n.ancestors().take_while(|a| *a != def).chain([def]).any(|a| a.attribute("id").is_some_and(|id| refs.contains(id.trim())))
    };
    doc.descendants()
        .filter(|n| n.is_element() && matches!(n.tag_name().namespace(), None | Some(SVG_NS)))
        .filter(|n| n.tag_name().name() == "image" || LEFT_OUT.contains(&n.tag_name().name()))
        .filter(|n| !hidden(*n) && !unused(*n))
        .any(|n| {
            if n.tag_name().name() != "image" {
                return true;
            }
            let find = |ns: Option<&str>| n.attributes().find(|a| a.name() == "href" && a.namespace() == ns).map(|a| a.value());
            let Some(href) = find(None).or_else(|| find(Some(XLINK_NS))) else { return false };
            match data_url::DataUrl::process(href.trim()) {
                Ok(url) => url.decode_to_vec().is_err(),
                Err(_) => true,
            }
        })
}

/// `inner`, setting `omitted` for every image it declines (a linked file, an unreadable or
/// over-budget data URI), and for the images an embedded SVG it accepts will drop unasked.
pub(super) fn watch(inner: usvg::ImageHrefResolver<'static>, limits: tree::Limits, omitted: &Arc<AtomicBool>) -> usvg::ImageHrefResolver<'static> {
    let (data_omitted, linked_omitted) = (Arc::clone(omitted), Arc::clone(omitted));
    let usvg::ImageHrefResolver { resolve_data, resolve_string } = inner;
    usvg::ImageHrefResolver {
        resolve_data: Box::new(move |mime, data, opts| {
            let kind = resolve_data(mime, Arc::clone(&data), opts);
            let dropped = match &kind {
                None => true,
                // Already accepted within the budget, so reading its text again is bounded.
                Some(usvg::ImageKind::SVG(_)) => {
                    craft_svg::svgz::text(&data, limits.embedded_bytes).is_ok_and(|t| drops_content(t.as_bytes(), &limits))
                }
                Some(_) => false,
            };
            if dropped {
                data_omitted.store(true, Ordering::Relaxed);
            }
            kind
        }),
        // Linked files are never read.
        resolve_string: Box::new(move |href, opts| {
            linked_omitted.store(true, Ordering::Relaxed);
            resolve_string(href, opts)
        }),
    }
}
