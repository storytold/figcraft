use std::collections::BTreeMap;

use super::common::{layout_grid, node_field, prop_type, resolved_type, scope_name, variant_pairs};
use super::{
    AUX, Action, Affine, Bound, Color, Exporter, Fields, Kv, LAYERS, MAX_NODES, Node, NodeId, NodeKind, Overlay, OverlayPosition, Paint, SlotContent,
    StyleKind, TextData, VariableValue, arr, b, color, e, fl, guid, matrix, o, position, root_fields, s, u, xy,
};

/// The format has no animation styles (nor the Motion clips that use them): they are left out.
fn is_animation(st: &figcraft_doc::Style) -> bool {
    matches!(st.kind, StyleKind::Animation { .. })
}

impl<'d> Exporter<'d> {
    fn warn_animation_styles(&mut self) {
        if self.doc.styles.iter().any(is_animation) {
            self.warn("animation styles were left out");
        }
    }

    /// GUIDs for every layer (pages first, then depth-first), component property definitions,
    /// flow starting points and overlay settings, before anything refers to them.
    pub(super) fn assign(&mut self) {
        let doc = self.doc;
        let mut stack: Vec<NodeId> = doc.pages.iter().rev().copied().collect();
        while let Some(id) = stack.pop() {
            let Some(n) = doc.node(id) else { continue };
            if self.ids.len() >= MAX_NODES {
                self.warn("the document has more layers than a .fig file is read with; the rest were left out");
                break;
            }
            let local = u32::try_from(self.ids.len() + 1).unwrap_or(u32::MAX);
            self.ids.insert(id, local);
            // An instance's layers aren't written (its main says them), so nothing may refer to them.
            let mirrored = matches!(&n.kind, NodeKind::Instance { component, .. } if doc.node(*component).is_some_and(|c| matches!(c.kind, NodeKind::Component { .. })));
            if !mirrored {
                stack.extend(n.children.iter().rev());
            }
            match &n.kind {
                NodeKind::Component { props, .. } => {
                    let set = self.set_of(id);
                    let owner = set.unwrap_or(id);
                    for (name, d) in props {
                        if let Some(ty) = prop_type(d) {
                            let key = (owner, name.clone(), ty);
                            if !self.defs.contains_key(&key) {
                                let def = self.next_aux();
                                self.defs.insert(key, def);
                            }
                            if set.is_some() {
                                let child = self.next_aux();
                                self.child_defs.insert((id, name.clone(), ty), child);
                            }
                        }
                    }
                    if let Some(set) = set {
                        for (prop, _) in variant_pairs(&n.name) {
                            let key = (set, prop, "VARIANT");
                            if !self.defs.contains_key(&key) {
                                let def = self.next_aux();
                                self.defs.insert(key, def);
                            }
                        }
                    }
                }
                NodeKind::Page { flows, .. } => {
                    for (i, f) in flows.iter().enumerate() {
                        self.starts.entry(f.start).or_insert((i, f.name.clone()));
                    }
                }
                _ => {}
            }
            for a in n.interactions.iter().flat_map(|it| figcraft_doc::proto::walk(&it.actions)) {
                if let Action::OpenOverlay { dest, position, close_on_outside, background, anchor, .. } = a {
                    let position = if !anchor.is_screen() && *position != OverlayPosition::Manual { OverlayPosition::Manual } else { *position };
                    let o = Overlay { position, close_on_outside: *close_on_outside, background: *background };
                    match self.overlays.get(dest) {
                        Some(old) if (old.position, old.close_on_outside, old.background) != (o.position, o.close_on_outside, o.background) => {
                            self.warn("overlays opened with different settings keep the first one's");
                        }
                        Some(_) => {}
                        None => {
                            self.overlays.insert(*dest, o);
                        }
                    }
                }
            }
        }
        self.next_layer = u32::try_from(self.ids.len()).unwrap_or(u32::MAX);
        // An instance's own slot content is a private frame on the hidden page, named by the
        // instance's SLOT property assignment. Reserve GUIDs for that frame and for the layers
        // written under it: an instance's layers otherwise have none, since its main's stand in.
        let slot_frames: Vec<NodeId> = doc
            .ids()
            .filter(|id| {
                doc.node(*id).is_some_and(|n| {
                    n.overrides.contains("slot") && n.source.and_then(|s| doc.node(s)).and_then(|s| s.prop_refs.get("slot")).is_some()
                })
            })
            .collect();
        for id in slot_frames {
            let Some(n) = doc.node(id) else { continue };
            let Some(prop) = n.source.and_then(|s| doc.node(s)).and_then(|s| s.prop_refs.get("slot")).cloned() else { continue };
            let Some(inst) = doc.ancestors(id).into_iter().find(|a| doc.node(*a).is_some_and(|x| matches!(x.kind, NodeKind::Instance { .. }))) else {
                continue;
            };
            let Some(NodeKind::Instance { component, .. }) = doc.node(inst).map(|x| &x.kind) else { continue };
            let Some(def) = self.def_for(*component, &prop, "SLOT") else {
                self.warn("slot content without a matching slot property was left out");
                continue;
            };
            let content: Vec<NodeId> = n.children.iter().copied().filter(|c| doc.node(*c).is_some_and(|x| x.source.is_none())).collect();
            let mut pending = content.clone();
            while let Some(c) = pending.pop() {
                let Some(x) = doc.node(c) else { continue };
                // Mirrored layers come from a main and are not written as private content.
                if x.source.is_some() || !self.private_layers.insert(c) {
                    continue;
                }
                let local = self.next_layer_local();
                self.ids.insert(c, local);
                pending.extend(x.children.iter().copied());
            }
            let frame = self.next_layer_local();
            self.slot_frames.insert(id, SlotContent { frame, content, def });
            self.instance_slots.entry(inst).or_default().push(id);
        }
        // The page that holds styles, variables and private slot content takes the next id; its
        // nodes start one after that page's own GUID.
        let mut next = self.next_layer.saturating_add(1);
        let mut node = || {
            next = next.saturating_add(1);
            next
        };
        self.warn_animation_styles();
        for st in doc.styles.iter().filter(|st| !is_animation(st)) {
            self.style_ids.entry(st.id.as_str()).or_insert_with(&mut node);
        }
        for c in &doc.variables.collections {
            self.set_ids.entry(c.id.as_str()).or_insert_with(&mut node);
        }
        for v in &doc.variables.variables {
            if self.set_ids.contains_key(v.collection.as_str()) {
                self.var_ids.entry(v.id.as_str()).or_insert_with(&mut node);
            }
        }
        for c in &doc.variables.collections {
            for m in &c.modes {
                if !self.mode_ids.contains_key(&(c.id.as_str(), m.id.as_str())) {
                    let id = self.next_aux();
                    self.mode_ids.insert((c.id.as_str(), m.id.as_str()), id);
                }
            }
        }
    }

    /// The hidden page after the `pages` real ones that holds the shared styles, the variable
    /// collections and the variables, each a node of its own.
    pub(super) fn assets(&mut self, pages: usize) {
        let doc = self.doc;
        if self.style_ids.is_empty() && self.set_ids.is_empty() && self.slot_frames.is_empty() {
            return;
        }
        let page = self.next_layer.saturating_add(1);
        let mut f: Fields = vec![
            ("guid", guid(LAYERS, page)),
            ("phase", e("CREATED")),
            ("parentIndex", o(vec![("guid", guid(0, 0)), ("position", s(&position(pages)))])),
            ("type", e("CANVAS")),
            ("name", s("Internal Only Canvas")),
        ];
        f.extend(root_fields().into_iter().map(|(k, v)| if k == "visible" { (k, b(false)) } else { (k, v) }));
        f.push(("internalOnly", b(true)));
        self.nodes.push(o(f));
        let mut index = 0usize;
        let mut head = |local: u32, ty: &'static str, name: &str| -> Fields {
            index += 1;
            vec![
                ("guid", guid(LAYERS, local)),
                ("phase", e("CREATED")),
                ("parentIndex", o(vec![("guid", guid(LAYERS, page)), ("position", s(&position(index)))])),
                ("type", e(ty)),
                ("name", s(name)),
                ("sortPosition", s(&position(index))),
            ]
        };
        for st in &doc.styles {
            let Some(&local) = self.style_ids.get(st.id.as_str()) else { continue };
            // A sample layer that shows the style: a square for paints and effects, a frame for
            // grids, two letters for text.
            let (ty, kind) = match &st.kind {
                StyleKind::Paint { .. } => ("ROUNDED_RECTANGLE", "FILL"),
                StyleKind::Effect { .. } => ("ROUNDED_RECTANGLE", "EFFECT"),
                StyleKind::Grid { .. } => ("FRAME", "GRID"),
                StyleKind::Text { .. } => ("TEXT", "TEXT"),
                StyleKind::Animation { .. } => continue,
            };
            let mut f = head(local, ty, &st.name);
            f.extend([
                ("styleType", e(kind)),
                ("visible", b(true)),
                ("opacity", fl(1.0)),
                ("size", xy(100.0, 100.0)),
                ("transform", matrix(Affine::IDENTITY)),
                ("strokeWeight", fl(0.0)),
                ("strokeAlign", e("INSIDE")),
                ("strokeJoin", e("MITER")),
            ]);
            if !st.description.is_empty() {
                f.push(("description", s(&st.description)));
            }
            // The style's variable bindings ride on its sample layer, as a layer's do.
            let none = if st.bound.is_empty() {
                Bound::default()
            } else {
                let mut sample = Node::new(NodeId(0), NodeKind::Rectangle, "", 0.0, 0.0);
                if let StyleKind::Text { style, .. } = &st.kind {
                    sample.kind = NodeKind::Text((TextData { style: style.as_text_style(), ..TextData::new("Ag") }).into());
                }
                sample.bound.clone_from(&st.bound);
                self.bound(&sample)
            };
            let entries = none.entries.clone();
            if !entries.is_empty() {
                f.push(("variableConsumptionMap", o(vec![("entries", arr(entries))])));
            }
            match &st.kind {
                StyleKind::Paint { paints } => f.push(("fillPaints", self.paints(paints, true, &none))),
                StyleKind::Effect { effects } => {
                    let list = effects.iter().enumerate().filter_map(|(i, x)| self.effect(x, i, &none)).collect();
                    f.extend([("fillPaints", arr(Vec::new())), ("effects", arr(list))]);
                }
                StyleKind::Grid { grids } => {
                    let list = grids.iter().enumerate().map(|(i, g)| layout_grid(g, i, &none)).collect();
                    f.extend([("fillPaints", arr(Vec::new())), ("layoutGrids", arr(list))]);
                }
                StyleKind::Text { style, paragraph } => {
                    let mut td = TextData { style: style.as_text_style(), ..TextData::new("Ag") };
                    td.take_paragraph_style(paragraph);
                    let fills = [Paint::solid(Color::BLACK)];
                    f.push(("fillPaints", self.paints(style.fills.as_deref().unwrap_or(&fills), true, &none)));
                    self.text(&td, &fills, &mut f);
                }
                StyleKind::Animation { .. } => {}
            }
            self.nodes.push(o(f));
        }
        for c in &doc.variables.collections {
            let Some(&local) = self.set_ids.get(c.id.as_str()) else { continue };
            let mut f = head(local, "VARIABLE_SET", &c.name);
            let modes = c.modes.iter().enumerate().filter_map(|(i, m)| {
                let id = self.mode_ids.get(&(c.id.as_str(), m.id.as_str()))?;
                Some(o(vec![("id", guid(AUX, *id)), ("name", s(&m.name)), ("sortPosition", s(&position(i)))]))
            });
            f.push(("variableSetModes", arr(modes.collect())));
            self.nodes.push(o(f));
            if c.extends.is_some() {
                self.warn("extended variable collections were written as collections of their own");
            }
        }
        let flattener = doc.variables.flattener();
        for v in &doc.variables.variables {
            let ids = (self.var_ids.get(v.id.as_str()), self.set_ids.get(v.collection.as_str()));
            let (Some(&local), Some(&set), Some(c)) = (ids.0, ids.1, doc.variables.collections.iter().find(|c| c.id == v.collection)) else {
                self.warn("variables whose collection isn't in the document were left out");
                continue;
            };
            let Some(resolved) = resolved_type(v.kind) else {
                self.warn("easing variables were left out");
                continue;
            };
            let mut values = Vec::new();
            for m in &c.modes {
                let (Some(mode), Some(val)) = (self.mode_ids.get(&(c.id.as_str(), m.id.as_str())).copied(), v.values.get(&m.id)) else { continue };
                // The Figma binary has no encoding FigCraft writes for calculations: the value
                // they show in this mode goes out as a plain value.
                let Some(flat) = flattener.value(v, &m.id, val) else {
                    self.warn(crate::CALCULATIONS_LEFT_OUT);
                    continue;
                };
                if matches!(flat, VariableValue::Number(_)) && doc.variables.reaches_calc(val, &BTreeMap::from([(c.id.clone(), m.id.clone())])).1 {
                    self.warn(crate::NUMBER_CALCULATIONS_FLATTENED);
                }
                let (ty, value) = match &flat {
                    VariableValue::Color(x) => ("COLOR", ("colorValue", color(*x))),
                    VariableValue::Number(x) => ("FLOAT", ("floatValue", fl(*x))),
                    // NULs can't be stored in a string.
                    VariableValue::String(x) => ("STRING", ("textValue", s(&x.replace('\0', "")))),
                    VariableValue::Boolean(x) => ("BOOLEAN", ("boolValue", b(*x))),
                    // Only easing variables hold one, and they were left out above.
                    VariableValue::Easing(_) => continue,
                    VariableValue::Alias(a) => match self.var_ids.get(a.as_str()) {
                        Some(t) => ("ALIAS", ("alias", o(vec![("guid", guid(LAYERS, *t))]))),
                        None => {
                            self.warn("variable aliases to variables that aren't in the document were left out");
                            continue;
                        }
                    },
                    // `flattened` leaves none: this format has no shape for a calculation.
                    VariableValue::ColorAlpha { .. } | VariableValue::ColorMix { .. } | VariableValue::NumberCalc { .. } => continue,
                };
                let data = o(vec![("value", o(vec![value])), ("dataType", e(ty)), ("resolvedDataType", e(resolved))]);
                values.push(o(vec![("modeID", guid(AUX, mode)), ("variableData", data)]));
            }
            let mut f = head(local, "VARIABLE", &v.name);
            f.extend([
                ("variableSetID", o(vec![("guid", guid(LAYERS, set))])),
                ("variableResolvedType", e(resolved)),
                ("variableDataValues", o(vec![("entries", arr(values))])),
            ]);
            if !v.description.is_empty() {
                f.push(("description", s(&v.description)));
            }
            if let Some(scopes) = &v.scopes {
                let known: Vec<Kv> = scopes.iter().filter_map(|sc| scope_name(sc)).map(e).collect();
                if known.len() < scopes.len() {
                    self.warn("variable scopes the format has no name for were left out");
                }
                f.push(("variableScopes", arr(known)));
            }
            if v.hidden_from_publishing || !v.code_syntax.is_empty() || v.extends.is_some() {
                self.warn("variables' publishing, code syntax and inheritance settings were left out");
            }
            self.nodes.push(o(f));
        }
        // Private slot content frames, one per instance slot whose content is its own. Their layers
        // are ordinary layers below the frame, using the GUIDs reserved in `assign`. A reader takes
        // the frame's children through the instance's SLOT assignment, never as page layers.
        let slots: Vec<_> = self.slot_frames.clone().into_iter().collect();
        for (slot, info) in slots {
            let mut f = head(info.frame, "FRAME", "Slot content");
            f.extend(root_fields());
            f.push(("isSlotContent", b(true)));
            self.nodes.push(o(f));
            let parent = doc.node(slot);
            let frame_guid = guid(LAYERS, info.frame);
            for (i, c) in info.content.iter().enumerate() {
                self.emit(*c, frame_guid.clone(), i, parent, 1);
            }
        }
    }

    /// A reference to variable `var` (a stored id: no name stands in for it, #1613) as variable data.
    fn alias(&mut self, var: &str) -> Option<Kv<'static>> {
        let found = self.doc.variables.get_by_id(var).and_then(|v| Some((v.kind, *self.var_ids.get(v.id.as_str())?)));
        let Some((kind, local)) = found else {
            self.warn("bindings to variables that aren't in the document were written as their values");
            return None;
        };
        Some(o(vec![
            ("value", o(vec![("alias", o(vec![("guid", guid(LAYERS, local))]))])),
            ("dataType", e("ALIAS")),
            ("resolvedDataType", e(resolved_type(kind)?)),
        ]))
    }

    /// A vector region's paint colour bindings (`fills/<i>/color`, `fills/<i>/stops/<j>/color`),
    /// for the paints of its style entry.
    pub(super) fn region_bound(&mut self, bound: &BTreeMap<String, String>) -> Bound {
        let mut out = Bound::default();
        for (key, var) in bound {
            let parts: Vec<&str> = key.split('/').collect();
            let index = |i: &str| i.parse::<usize>().ok().filter(|_| i.bytes().all(|c| c.is_ascii_digit()));
            match parts.as_slice() {
                ["fills", i, "color"] => {
                    if let (Some(i), Some(a)) = (index(i), self.alias(var)) {
                        out.paints.insert((true, i), a);
                    }
                }
                ["fills", i, "stops", j, "color"] => {
                    if let (Some(i), Some(j), Some(a)) = (index(i), index(j), self.alias(var)) {
                        out.stops.insert((true, i, j), a);
                    }
                }
                _ => self.warn("variables bound to properties the format has no field for were written as their values"),
            }
        }
        out
    }

    /// Layer `n`'s variable bindings, sorted into the fields that carry them. What the format has
    /// no field for stays as the value the layer already shows, with a warning.
    pub(super) fn bound(&mut self, n: &Node) -> Bound {
        const BAKED: &str = "variables bound to properties the format has no field for were written as their values";
        let mut out = Bound::default();
        let mut variants: Vec<(String, String)> = Vec::new();
        for (key, var) in &n.bound {
            if let Some(name) = key.strip_prefix("componentProperties/") {
                if self.variant_prop(n, name) {
                    variants.push((name.to_string(), var.clone()));
                } else {
                    self.warn(BAKED);
                }
                continue;
            }
            let parts: Vec<&str> = key.split('/').collect();
            let index = |i: &str| i.parse::<usize>().ok().filter(|_| i.bytes().all(|c| c.is_ascii_digit()));
            let fields: &[&'static str] = match (parts.as_slice(), key.as_str()) {
                (_, "fill" | "fills" | "fills/0" | "stroke") => {
                    if let Some(a) = self.alias(var) {
                        out.paints.insert((key != "stroke", 0), a);
                    }
                    continue;
                }
                ([list @ ("fills" | "strokes"), i, "color"], _) => {
                    if let (Some(i), Some(a)) = (index(i), self.alias(var)) {
                        out.paints.insert((*list == "fills", i), a);
                    }
                    continue;
                }
                ([list @ ("fills" | "strokes"), i, "stops", j, "color"], _) => {
                    if let (Some(i), Some(j), Some(a)) = (index(i), index(j), self.alias(var)) {
                        out.stops.insert((*list == "fills", i, j), a);
                    }
                    continue;
                }
                ([list @ ("effects" | "layoutGrids"), i, field], _) => {
                    let names: &[&'static str] = if *list == "effects" {
                        &["color", "radius", "spread", "offsetX", "offsetY", "startRadius"]
                    } else {
                        &["size", "count", "gutter", "offset"]
                    };
                    match (index(i), names.iter().find(|f| *f == field)) {
                        (Some(i), Some(name)) => {
                            if let Some(a) = self.alias(var) {
                                if *list == "effects" { &mut out.effects } else { &mut out.grids }.insert((i, *name), a);
                            }
                        }
                        _ => self.warn(BAKED),
                    }
                    continue;
                }
                (_, "width") => &["WIDTH"],
                (_, "height") => &["HEIGHT"],
                (_, "gap") => &["STACK_SPACING"],
                (_, "crossGap") => &["STACK_COUNTER_SPACING"],
                (_, "paddingLeft") => &["STACK_PADDING_LEFT"],
                (_, "paddingTop") => &["STACK_PADDING_TOP"],
                (_, "paddingRight") => &["STACK_PADDING_RIGHT"],
                (_, "paddingBottom") => &["STACK_PADDING_BOTTOM"],
                (_, "paddingHorizontal") => &["STACK_PADDING_LEFT", "STACK_PADDING_RIGHT"],
                (_, "paddingVertical") => &["STACK_PADDING_TOP", "STACK_PADDING_BOTTOM"],
                (_, "padding") => &["STACK_PADDING_LEFT", "STACK_PADDING_TOP", "STACK_PADDING_RIGHT", "STACK_PADDING_BOTTOM"],
                (_, "cornerRadius") => &[
                    "CORNER_RADIUS",
                    "RECTANGLE_TOP_LEFT_CORNER_RADIUS",
                    "RECTANGLE_TOP_RIGHT_CORNER_RADIUS",
                    "RECTANGLE_BOTTOM_LEFT_CORNER_RADIUS",
                    "RECTANGLE_BOTTOM_RIGHT_CORNER_RADIUS",
                ],
                (_, "topLeftRadius") => &["RECTANGLE_TOP_LEFT_CORNER_RADIUS"],
                (_, "topRightRadius") => &["RECTANGLE_TOP_RIGHT_CORNER_RADIUS"],
                (_, "bottomLeftRadius") => &["RECTANGLE_BOTTOM_LEFT_CORNER_RADIUS"],
                (_, "bottomRightRadius") => &["RECTANGLE_BOTTOM_RIGHT_CORNER_RADIUS"],
                (_, "opacity") => &["OPACITY"],
                (_, "visible") => &["VISIBLE"],
                (_, "characters") => &["TEXT_DATA"],
                (_, "strokeWeight") => &["STROKE_WEIGHT"],
                (_, "strokeTopWeight") => &["BORDER_TOP_WEIGHT"],
                (_, "strokeRightWeight") => &["BORDER_RIGHT_WEIGHT"],
                (_, "strokeBottomWeight") => &["BORDER_BOTTOM_WEIGHT"],
                (_, "strokeLeftWeight") => &["BORDER_LEFT_WEIGHT"],
                (_, "minWidth") => &["MIN_WIDTH"],
                (_, "maxWidth") => &["MAX_WIDTH"],
                (_, "minHeight") => &["MIN_HEIGHT"],
                (_, "maxHeight") => &["MAX_HEIGHT"],
                (_, "fontSize") => &["FONT_SIZE"],
                (_, "fontFamily") => &["FONT_FAMILY"],
                (_, "fontStyle") => &["FONT_STYLE"],
                (_, "letterSpacing") => &["LETTER_SPACING"],
                (_, "lineHeight") => &["LINE_HEIGHT"],
                (_, "paragraphSpacing") => &["PARAGRAPH_SPACING"],
                (_, "paragraphIndent") => &["PARAGRAPH_INDENT"],
                _ => {
                    self.warn(BAKED);
                    continue;
                }
            };
            // Each entry names the bound property and the number of the layer field that holds it.
            for field in fields {
                if let Some(a) = self.alias(var) {
                    let mut entry: Fields = node_field(field).into_iter().map(|id| ("nodeField", u(id))).collect();
                    entry.extend([("variableData", a), ("variableField", e(field))]);
                    out.entries.push(o(entry));
                }
            }
        }
        if let Some(entry) = self.variant_binding(&variants) {
            out.entries.push(entry);
        }
        out
    }

    /// Whether `name` is a variant property of the component instance `n` shows.
    fn variant_prop(&self, n: &Node, name: &str) -> bool {
        let NodeKind::Instance { component, .. } = &n.kind else { return false };
        let Some(comp) = self.doc.node(*component) else { return false };
        let named = |node: &Node| variant_pairs(&node.name).iter().any(|(p, _)| p == name);
        if named(comp) {
            return true;
        }
        comp.parent
            .and_then(|p| self.doc.node(p))
            .filter(|p| matches!(p.kind, NodeKind::ComponentSet { .. }))
            .is_some_and(|set| set.children.iter().any(|c| self.doc.node(*c).is_some_and(named)))
    }

    /// One `RESOLVE_VARIANT` entry: variant properties bound to string variables, as a kit writes
    /// a Light/Dark `Mode`.
    fn variant_binding(&mut self, pairs: &[(String, String)]) -> Option<Kv<'static>> {
        let mut values = Vec::new();
        for (name, var) in pairs {
            let Some(alias) = self.alias(var) else { continue };
            values.push(o(vec![("key", s(name)), ("value", alias)]));
        }
        if values.is_empty() {
            return None;
        }
        let argument =
            o(vec![("value", o(vec![("mapValue", o(vec![("values", arr(values))]))])), ("dataType", e("MAP")), ("resolvedDataType", e("MAP"))]);
        let expr = o(vec![("expressionFunction", e("RESOLVE_VARIANT")), ("expressionArguments", arr(vec![argument]))]);
        let data = o(vec![("value", o(vec![("expressionValue", expr)])), ("dataType", e("EXPRESSION")), ("resolvedDataType", e("STRING"))]);
        Some(o(vec![("variableData", data), ("variableField", e("VARIANT_PROPERTIES"))]))
    }
}
