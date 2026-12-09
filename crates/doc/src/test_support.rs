//! Mask scenes for other crates' tests (the `test-support` feature).

use figcraft_color::{Color, Paint};

use crate::{Document, NodeId, NodeKind};

/// A page holding `levels` groups each masked by a shown group mask that holds the next group, a
/// square at the bottom; the page and the outermost group.
pub fn nested_shown_masks(levels: usize) -> Option<(Document, NodeId, NodeId)> {
    let mut d = Document::new("nested shown masks");
    let p = d.first_page()?;
    let top = d.create(p, NodeKind::Group, "G", 0.0, 0.0, 10.0, 10.0).ok()?;
    let mut g = top;
    for _ in 0..levels {
        let m = d.create(g, NodeKind::Group, "Mask", 0.0, 0.0, 10.0, 10.0).ok()?;
        let n = d.get_mut(m).ok()?;
        (n.is_mask, n.show_mask) = (true, true);
        square(&mut d, g, "Content")?;
        g = d.create(m, NodeKind::Group, "G", 0.0, 0.0, 10.0, 10.0).ok()?;
    }
    square(&mut d, g, "Leaf")?;
    Some((d, p, top))
}

/// A black 10 × 10 square in `parent`.
fn square(d: &mut Document, parent: NodeId, name: &str) -> Option<NodeId> {
    let r = d.create(parent, NodeKind::Rectangle, name, 0.0, 0.0, 10.0, 10.0).ok()?;
    d.get_mut(r).ok()?.fills = vec![Paint::solid(Color::BLACK)];
    Some(r)
}

/// Group `g` made the mask of a new 100 × 100 group in its parent, over a green rectangle as big:
/// the new group and the rectangle.
pub fn masking_group(d: &mut Document, g: NodeId) -> Option<(NodeId, NodeId)> {
    let parent = d.node(g)?.parent?;
    let outer = d.create(parent, NodeKind::Group, "Outer", 0.0, 0.0, 100.0, 100.0).ok()?;
    d.reparent(g, outer, Some(0)).ok()?;
    d.get_mut(g).ok()?.is_mask = true;
    let green = d.create(outer, NodeKind::Rectangle, "Green", 0.0, 0.0, 100.0, 100.0).ok()?;
    d.get_mut(green).ok()?.fills = vec![Paint::solid(Color::from_hex("00FF00")?)];
    Some((outer, green))
}
