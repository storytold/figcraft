//! Whether an import left out an `<image>` (a linked file, never fetched, or a data URI that
//! couldn't be read or was over budget), so the frame lacks some of what the document draws.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use craft_svg::tree::{self, usvg};

/// Whether `svg` has an `<image>` that usvg will drop before the resolver can say so: one linked
/// by a path or URL (nested SVGs never ask the resolver for those), or one whose data URI doesn't
/// decode (usvg decodes before it asks). Found by parsing the document, so a comment holding
/// `<image>` or spaces around `=` don't count. A document that doesn't parse reports nothing,
/// since usvg can't read it either.
///
/// It follows usvg where that is cheap: an element in the SVG namespace or none, the unprefixed
/// `href` over `xlink:href`, and no image under `display="none"` (attribute or `style`). It goes no
/// further: an image in `<defs>`, a `<symbol>` nothing uses, a `<use>` target, a mask or a pattern
/// is still counted. Such a false omission errs the safe way, since it only makes a paste prefer
/// the complete clipboard bitmap.
pub(super) fn drops_images(svg: &[u8]) -> bool {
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
    let Ok(text) = std::str::from_utf8(svg) else { return false };
    let Ok(doc) = Document::parse_with_options(text, ParsingOptions { allow_dtd: true, ..ParsingOptions::default() }) else { return false };
    doc.descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "image" && matches!(n.tag_name().namespace(), None | Some(SVG_NS)))
        .filter(|n| !hidden(*n))
        .any(|n| {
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
                Some(usvg::ImageKind::SVG(_)) => craft_svg::svgz::text(&data, limits.embedded_bytes).is_ok_and(|t| drops_images(t.as_bytes())),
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
