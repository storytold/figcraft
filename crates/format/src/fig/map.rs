//! Decoded `.fig` message → REST API file JSON, which [`crate::rest`] then imports. The mapping
//! is `craft_fig::rest`; FigCraft gives it its own connector routing and text measure, so an
//! imported connector runs as one drawn here, and takes the networks it hands over.

use craft_fig::rest::{self, Geometry, RouteEnd, Routing, SavedRuns, Side};
use figcraft_doc::geom::{Affine, Point, measure};
use figcraft_doc::{BoardShape, ConnectorPath, VectorNetwork};
use serde_json::Value;

use super::kiwi::Kv;

mod board_items;
mod empty_stickies;
mod guides;
mod mind_maps;
mod run_styles;
mod segment_strokes;

pub(crate) use guides::layer_guides;
pub(crate) use mind_maps::MIND_NODE_STASH;

/// FigCraft's board routing and text measure, for the mapping.
struct FigGeometry;

fn end(e: RouteEnd) -> figcraft_doc::RouteEnd {
    match e {
        RouteEnd::Point(p) => figcraft_doc::RouteEnd::Point(p),
        RouteEnd::Box(b, s) => figcraft_doc::RouteEnd::Box(b, side(s)),
    }
}

fn side(s: Side) -> figcraft_doc::Side {
    match s {
        Side::Auto => figcraft_doc::Side::Auto,
        Side::Top => figcraft_doc::Side::Top,
        Side::Right => figcraft_doc::Side::Right,
        Side::Bottom => figcraft_doc::Side::Bottom,
        Side::Left => figcraft_doc::Side::Left,
    }
}

fn side_back(s: figcraft_doc::Side) -> Side {
    match s {
        figcraft_doc::Side::Auto => Side::Auto,
        figcraft_doc::Side::Top => Side::Top,
        figcraft_doc::Side::Right => Side::Right,
        figcraft_doc::Side::Bottom => Side::Bottom,
        figcraft_doc::Side::Left => Side::Left,
    }
}

impl Geometry for FigGeometry {
    fn route(&self, from: RouteEnd, to: RouteEnd, routing: Routing, saved: Option<&SavedRuns>) -> Option<Vec<Point>> {
        let routing = match routing {
            Routing::Straight => figcraft_doc::Routing::Straight,
            Routing::Elbow => figcraft_doc::Routing::Elbow,
            Routing::Curved => figcraft_doc::Routing::Curved,
        };
        let path = saved.map(|s| ConnectorPath::Runs { across: s.across, at: s.at.clone() });
        figcraft_doc::route_along(end(from), end(to), routing, path.as_ref())
    }

    fn attach(&self, from: RouteEnd, to: RouteEnd) -> ((Point, Option<Side>), (Point, Option<Side>)) {
        let (a, b) = (end(from), end(to));
        let ((p0, p1), (s0, s1)) = (figcraft_doc::attach_points(a, b), figcraft_doc::attached_sides(a, b));
        ((p0, s0.map(side_back)), (p1, s1.map(side_back)))
    }

    fn text_path_measurable(&self, d: &str) -> bool {
        let path = figcraft_doc::geom::svg_path(d).unwrap_or_default();
        measure::polylines(&path).and_then(|lines| lines.first().map(|line| line.length() > 1e-9)).unwrap_or(false)
    }
}

/// The REST API file JSON for message `msg`, with the warnings about what was skipped and the
/// vector networks its layers name by `vectorNetworkRef` (for [`crate::rest::import_with_networks`]).
#[cfg(test)]
pub(super) fn to_rest(msg: &Kv, name: &str, max_nodes: usize) -> (Value, Vec<String>, Vec<Option<VectorNetwork>>) {
    to_rest_for(msg, name, max_nodes, false)
}

/// Map a FigJam whiteboard's stickies as native board items when `board` is true.
#[cfg(test)]
pub(super) fn to_rest_for(msg: &Kv, name: &str, max_nodes: usize, board: bool) -> (Value, Vec<String>, Vec<Option<VectorNetwork>>) {
    to_rest_with(&mut msg.clone(), name, max_nodes, board, [false; 2])
}

/// [`to_rest_for`] for a file whose schema has the far padding fields `sides` says
/// ([`far_padding_fields`]): a layer that leaves such a field out has no padding on that side.
pub(super) fn to_rest_with(
    msg: &mut Kv,
    name: &str,
    max_nodes: usize,
    board: bool,
    sides: [bool; 2],
) -> (Value, Vec<String>, Vec<Option<VectorNetwork>>) {
    let options = rest::Options { max_nodes, geometry: &FigGeometry, outlined_stroke: Some(super::export::STASH), board };
    let run_styles = run_styles::prepare(msg);
    // Superscript and subscript are `fontVariantPosition` per style, which the shared mapper
    // leaves out: a raised footnote marker came back on the line. Read before the layers are
    // mapped, so the extra mapping reading them takes is dropped before theirs is made: a large
    // file holding both at once took gigabytes more (#3933).
    let positions = text_positions(msg, name, &options);
    let segments = segment_strokes::sources(msg, name, &options);
    let mut mapped = rest::to_rest(msg, name, &options);
    run_styles::restore(&mut mapped.json, &run_styles);
    // Before the table cells and label pills below, which set paddings of their own.
    far_padding(msg, &mut mapped.json, sides);
    let unsnapped = snap_table_cells(msg, &mut mapped.json, &mut mapped.warnings);
    connector_label_pills(&mut mapped.json, max_nodes, &mut mapped.warnings);
    library_keys(msg, &mut mapped.json);
    instance_scales(msg, &mut mapped.json);
    region_fill_styles(msg, &mut mapped.json);
    // Each network passes the importer's own checks, as the JSON's `vectorNetwork` does.
    let mut networks: Vec<Option<VectorNetwork>> =
        mapped.networks.into_iter().map(|n| serde_json::to_value(n?).ok().and_then(|v| crate::rest::network(&v))).collect();
    segment_strokes::restore(segments, msg, &mut mapped.json, &mut networks, &mut mapped.warnings);
    if board {
        native_board_shapes(msg, &mut mapped.json, &mut mapped.warnings);
        empty_stickies::native_empty_stickies(msg, &mut mapped.json, &mut mapped.warnings);
        board_items::native_board_items(msg, &mut mapped.json, &mut mapped.warnings, max_nodes, &unsnapped);
        // Before the connectors: those between a node and its child give way to its branches.
        let (branches, kept) = mind_maps::native_mind_maps(msg, &mut mapped.json, &mut mapped.warnings, max_nodes);
        let native = native_board_connectors(msg, &mut mapped.json, &mut mapped.warnings, &branches);
        // After the connectors: a fold's record names their labels too.
        if kept {
            mind_maps::kept_hidden_ids(&mut mapped.json);
        }
        uncount(&mut mapped.warnings, "connector layers import as vectors", native);
    }
    // A glass effect's light, refraction and bevel live in fields the shared mapper does not copy
    // (it keeps the frost). Without them a pane draws with the editor's defaults, so a dark kit's
    // materials come out brighter and bent further than the file.
    glass_settings(msg, &mut mapped.json);
    // A kit's Light/Dark `Mode` is a variant property bound to a string variable. The shared mapper
    // keeps the fallback variant (the light one). Its blend then darkens the dark-mode fill into a
    // solid pill, where the dark variant lightens it.
    variant_bindings(msg, &mut mapped.json);
    if let Some(positions) = positions {
        put_text_positions(&mut mapped.json, positions);
    }
    guides::ruler_guides(msg, &mut mapped.json, &mut mapped.warnings);
    (mapped.json, mapped.warnings, networks)
}

/// The scale each instance was given (`uniformScaleFactor`), on the mapped layer as
/// [`crate::rest::FIG_SCALE`]: the shared mapper scales the instance's layers by it but doesn't
/// keep it, and a resized instance can have the same sizes as a scaled one.
fn instance_scales(msg: &Kv, json: &mut Value) {
    let scales: std::collections::HashMap<String, f64> = msg
        .get("nodeChanges")
        .map(Kv::list)
        .unwrap_or_default()
        .iter()
        .filter_map(|n| Some((node_id(n)?, n.get("symbolData")?.get("uniformScaleFactor").and_then(Kv::f64).filter(|k| *k != 1.0)?)))
        .collect();
    if scales.is_empty() {
        return;
    }
    each_mapped_layer(json, &mut |layer| {
        let scale = layer.get("id").and_then(Value::as_str).and_then(|id| scales.get(own_guid(id)).copied());
        if let (Some(k), Some(fields)) = (scale, layer.as_object_mut()) {
            fields.insert(crate::rest::FIG_SCALE.into(), Value::from(k));
        }
    });
}

/// The shared paint style each vector region's fills come from, on the mapped region as
/// [`crate::rest::FIG_REGION_FILL_STYLE`]: the shared mapper shows a linked region with the
/// style's paints but keeps no link. A region names a row of its layer's `styleOverrideTable` by
/// `styleID` in the network blob; the row links a style by `styleIdForFill`, by its guid or its
/// library key. Only styles the mapped file defines (`styleDefinitions`, paint styles) are named;
/// the importer links a region only where it shows that style's paints. Mapped regions are matched
/// to the blob's by index and loops.
fn region_fill_styles(msg: &Kv, json: &mut Value) {
    let defined: std::collections::HashSet<String> = json
        .get("styleDefinitions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|d| d.get("styleType").and_then(Value::as_str) == Some("FILL"))
        .filter_map(|d| Some(d.get("id")?.as_str()?.to_string()))
        .collect();
    if defined.is_empty() {
        return;
    }
    let records = msg.get("nodeChanges").map(Kv::list).unwrap_or_default();
    let by_key: std::collections::HashMap<&str, String> = records
        .iter()
        .filter(|n| n.get("styleType").and_then(Kv::str) == Some("FILL"))
        .filter_map(|n| Some((n.get("key").and_then(Kv::str).filter(|k| !k.is_empty())?, origin(n.get("guid")?)?)))
        .collect();
    let linked = |row: &Kv| -> Option<String> {
        let link = row.get("styleIdForFill")?;
        let id = match link.get("guid") {
            Some(g) => origin(g)?,
            None => by_key.get(link.get("assetRef")?.get("key").and_then(Kv::str)?)?.clone(),
        };
        defined.contains(&id).then_some(id)
    };
    let blobs = msg.get("blobs").map(Kv::list).unwrap_or_default();
    // Per vector record: each blob region's loops and the style it links, if any.
    type Linked = (Vec<Vec<usize>>, Option<String>);
    let mut by_origin: std::collections::HashMap<String, Vec<Linked>> = std::collections::HashMap::new();
    for n in records {
        let Some(data) = n.get("vectorData") else { continue };
        let rows: Vec<(u32, String)> = data
            .get("styleOverrideTable")
            .map(Kv::list)
            .unwrap_or_default()
            .iter()
            .filter_map(|row| Some((row.get("styleID").and_then(Kv::f64)? as u32, linked(row)?)))
            .collect();
        if rows.is_empty() {
            continue;
        }
        let Some(bytes) =
            data.get("vectorNetworkBlob").and_then(Kv::f64).and_then(|i| blobs.get(i as usize)).and_then(|b| b.get("bytes")).and_then(Kv::bytes)
        else {
            continue;
        };
        let (Some(id), Some(network)) = (n.get("guid").and_then(origin), craft_fig::network::decode(bytes)) else { continue };
        let regions =
            network.regions.into_iter().map(|r| (r.loops, rows.iter().find(|(style, _)| *style == r.style && r.style != 0).map(|(_, s)| s.clone())));
        by_origin.insert(id, regions.collect());
    }
    if by_origin.is_empty() {
        return;
    }
    each_mapped_layer(json, &mut |layer| {
        let Some(regions) = layer_origin(layer).and_then(|o| by_origin.get(o)) else { return };
        let Some(mapped) = layer.get_mut("vectorNetwork").and_then(|n| n.get_mut("regions")).and_then(Value::as_array_mut) else { return };
        if mapped.len() != regions.len() {
            return;
        }
        for (region, (loops, style)) in mapped.iter_mut().zip(regions) {
            let same = region.get("loops").and_then(|l| serde_json::from_value::<Vec<Vec<usize>>>(l.clone()).ok()).as_ref() == Some(loops);
            if let (true, Some(style), Some(object)) = (same, style, region.as_object_mut()) {
                object.insert(crate::rest::FIG_REGION_FILL_STYLE.into(), Value::from(style.as_str()));
            }
        }
    });
}

/// The far padding fields of a node and the REST fields they map to, right then bottom.
const FAR_PADDING: [(&str, &str); 2] = [("stackPaddingRight", "paddingRight"), ("stackPaddingBottom", "paddingBottom")];

/// Which far padding fields (right, bottom) file schema `schema` defines on a node. A file written
/// before paddings were set per side has neither and stores one padding for both ends of an axis.
pub(super) fn far_padding_fields(schema: &super::kiwi::Schema) -> [bool; 2] {
    let node = schema.defs.iter().find(|d| d.name == "NodeChange");
    FAR_PADDING.map(|(field, _)| node.is_some_and(|d| d.fields.iter().any(|f| f.name == field)))
}

/// The shared mapper gives a layer without `stackPaddingRight` (`stackPaddingBottom`) its left
/// (top) padding, which is right only for a file without those fields. A file that has them leaves
/// a side out when it is 0, so each mapped layer no file layer, main or override row gives that
/// side a value has none there (#2914). An instance's main is the one the mapper resolved
/// (`componentId`, after swaps), else the file's. Cached library branches are corrected too.
/// `sides`: the fields the file's schema has.
fn far_padding(msg: &Kv, json: &mut Value, sides: [bool; 2]) {
    let nodes = msg.get("nodeChanges").map(Kv::list).unwrap_or_default();
    for ((field, key), _) in FAR_PADDING.iter().zip(sides).filter(|(_, has)| *has) {
        // Each file layer: whether it stores the side, and the main it is an instance of.
        let mut layers: std::collections::HashMap<String, (bool, Option<String>)> = std::collections::HashMap::new();
        // The expanded ids (`I<instance>;<path>`) an override or derived row stores the side on.
        let mut rows: std::collections::BTreeMap<String, ()> = std::collections::BTreeMap::new();
        for n in nodes {
            let Some(id) = node_id(n) else { continue };
            let main = n.get("symbolData").and_then(|d| d.get("symbolID")).and_then(origin);
            let data = [n.get("symbolData").and_then(|d| d.get("symbolOverrides")), n.get("derivedSymbolData")];
            for row in data.into_iter().flatten().flat_map(Kv::list) {
                if row.get(field).is_none() {
                    continue;
                }
                let path: Option<Vec<String>> =
                    row.get("guidPath").and_then(|p| p.get("guids")).map(Kv::list).unwrap_or_default().iter().map(origin).collect();
                if let Some(path) = path.filter(|p| !p.is_empty()) {
                    rows.insert(format!("I{id};{}", path.join(";")), ());
                }
            }
            layers.insert(id, (n.get(field).is_some(), main));
        }
        each_mapped_layer(json, &mut |layer| {
            let Some(id) = layer.get("id").and_then(Value::as_str) else { return };
            let Some((stores, main)) = layers.get(own_guid(id)) else { return };
            let main = layer.get("componentId").and_then(Value::as_str).map(own_guid).or(main.as_deref());
            let from_main = main.and_then(|m| layers.get(m)).is_some_and(|(s, _)| *s);
            let bound = layer.get("boundVariables").and_then(|b| b.get(*key)).is_some();
            if *stores || from_main || bound || glass_source(&rows, id).is_some() {
                return;
            }
            if let Some(value) = layer.get_mut(*key).filter(|v| v.as_f64().is_some_and(|x| x != 0.0)) {
                *value = serde_json::json!(0.0);
            }
        });
    }
}

/// Where [`video_fills`] keeps a video paint's still frame (not a field of the format).
const VIDEO_STILL: &str = "figcraftVideoStill";

/// Turn every video paint in `msg` into an image paint of its video, before the layers are mapped:
/// the editor keeps a video fill as an image fill whose bytes are the video, so the shared mapper
/// then carries it like any image (scale mode, crop, styles, instances and overrides), and a video
/// that travels inside the message is found as an embedded image is. Returns, for each video
/// (lowercase hex hash), the still frame the file keeps with it (the paint's `image`), for a
/// video that isn't in the file or can't play. That still frame stays in the paint, under
/// [`VIDEO_STILL`] as an `image`, so one embedded in the message is still copied out with the
/// others. A video paint without a video hash keeps its still frame as its image. The walk is
/// iterative and leaves the blobs alone.
pub(super) fn video_fills(msg: &mut Kv) -> std::collections::BTreeMap<String, String> {
    let hex = |image: Option<&Kv>| -> String {
        let hash = image.and_then(|i| i.get("hash")).and_then(Kv::bytes).filter(|h| h.len() <= craft_fig::MAX_IMAGE_HASH).unwrap_or_default();
        hash.iter().map(|b| format!("{b:02x}")).collect()
    };
    let mut posters = std::collections::BTreeMap::new();
    let mut pending: Vec<&mut Kv> = vec![msg];
    while let Some(value) = pending.pop() {
        match value {
            Kv::Object(fields) => {
                // A video paint names its video, its still frame, or both.
                let video_paint = fields.iter().any(|(k, v)| *k == "type" && matches!(v, Kv::Enum("VIDEO")))
                    && fields.iter().any(|(k, _)| *k == "video" || *k == "image");
                if video_paint {
                    let video = fields.iter().position(|(k, _)| *k == "video").map(|i| fields.remove(i).1);
                    let (video_hash, poster) = (hex(video.as_ref()), hex(fields.iter().find(|(k, _)| *k == "image").map(|(_, v)| v)));
                    for (k, v) in fields.iter_mut() {
                        if *k == "type" {
                            *v = Kv::Enum("IMAGE");
                        }
                    }
                    if let Some(video) = video.filter(|_| !video_hash.is_empty()) {
                        let still = fields.iter().position(|(k, _)| *k == "image").map(|i| fields.remove(i).1);
                        fields.push(("image", video));
                        if let Some(still) = still {
                            fields.push((VIDEO_STILL, Kv::Object(vec![("image", still)])));
                        }
                        if !poster.is_empty() && poster != video_hash {
                            posters.insert(video_hash, poster);
                        }
                    }
                }
                pending.extend(fields.iter_mut().filter(|(k, _)| *k != "blobs").map(|(_, v)| v));
            }
            Kv::Array(items) => pending.extend(items.iter_mut()),
            _ => {}
        }
    }
    posters
}

/// Where [`video_interactions`] parks a video action for the shared mapper: an open-link action
/// to this address, a number that makes it one no link of the file starts with, `:` and the
/// action's number.
const VIDEO_ACTION: &str = "figcraft-video-action-";

/// The video actions [`video_interactions`] parked, and the address prefix it parked them under.
pub(super) struct ParkedVideoActions {
    prefix: String,
    actions: Vec<Value>,
}

/// An address prefix for parked video actions that no link in `msg` starts with, so restoring
/// them can't replace a link of the file.
fn video_action_prefix(msg: &Kv) -> String {
    let mut links = std::collections::BTreeSet::new();
    let mut pending: Vec<&Kv> = vec![msg];
    while let Some(value) = pending.pop() {
        match value {
            Kv::Object(fields) => {
                for (k, v) in fields.iter().filter(|(k, _)| *k != "blobs") {
                    match v {
                        Kv::Str(url) if *k == "connectionURL" && url.starts_with(VIDEO_ACTION) => {
                            links.insert(url.as_str());
                        }
                        _ => pending.push(v),
                    }
                }
            }
            Kv::Array(items) => pending.extend(items.iter()),
            _ => {}
        }
    }
    (0u64..).map(|n| format!("{VIDEO_ACTION}{n}:")).find(|prefix| !links.iter().any(|l| l.starts_with(prefix.as_str()))).unwrap_or_default()
}

/// Seconds a `.fig` file stores as a 32-bit float, to the millisecond (0.2 is read as 0.2).
fn file_secs(v: &Kv) -> Option<f64> {
    v.f64().filter(|s| s.is_finite()).map(|s| (s * 1000.0).round() / 1000.0)
}

/// Prepare the video triggers and actions in `msg` for the shared mapper, before the layers are
/// mapped: it drops video actions (`UPDATE_MEDIA_RUNTIME`) and a media hit trigger's time. Each
/// video action, wherever it is (a layer's interactions, an override row, a conditional's block),
/// becomes an open-link action to an address under a prefix no link of the file uses
/// ([`video_action_prefix`]), and the action as the REST file JSON writes it (`mediaAction`,
/// `destinationId`, `amountToSkip`, `newTimestamp`) is returned under its number. A media hit trigger's `mediaHitTime` goes in its `transitionTimeout`, which the
/// mapper copies as `timeout` (ms). [`restore_video_interactions`] then puts both back. The walk
/// is iterative and leaves the blobs alone.
pub(super) fn video_interactions(msg: &mut Kv) -> ParkedVideoActions {
    fn field<'a, 's>(fields: &'a [(&'s str, Kv<'s>)], k: &str) -> Option<&'a Kv<'s>> {
        fields.iter().find(|(key, _)| *key == k).map(|(_, v)| v)
    }
    let prefix = video_action_prefix(msg);
    let mut actions = Vec::new();
    let mut pending: Vec<&mut Kv> = vec![msg];
    while let Some(value) = pending.pop() {
        match value {
            Kv::Object(fields) => {
                let kind = |k: &str| field(fields, k).and_then(Kv::str);
                let (video_action, media_hit) =
                    (kind("connectionType") == Some("UPDATE_MEDIA_RUNTIME"), kind("interactionType") == Some("ON_MEDIA_HIT"));
                if video_action {
                    let mut a = serde_json::json!({"type": "UPDATE_MEDIA_RUNTIME"});
                    if let Some(m) = field(fields, "mediaAction").and_then(Kv::str) {
                        a["mediaAction"] = m.into();
                    }
                    if let Some(d) = field(fields, "transitionNodeID").and_then(origin) {
                        a["destinationId"] = d.into();
                    }
                    if let Some(s) = field(fields, "mediaSkipByAmount").and_then(file_secs) {
                        a["amountToSkip"] = s.into();
                    }
                    if let Some(s) = field(fields, "mediaSkipToTime").and_then(file_secs) {
                        a["newTimestamp"] = s.into();
                    }
                    *fields = vec![("connectionType", Kv::Enum("URL")), ("connectionURL", Kv::Str(format!("{prefix}{}", actions.len())))];
                    actions.push(a);
                    continue;
                }
                if media_hit {
                    // Without a time the trigger stays without one (the importer skips it).
                    let hit = field(fields, "mediaHitTime").and_then(Kv::f64).filter(|t| t.is_finite());
                    fields.retain(|(k, _)| *k != "transitionTimeout");
                    if let Some(t) = hit {
                        fields.push(("transitionTimeout", Kv::Float(t as f32)));
                    }
                }
                pending.extend(fields.iter_mut().filter(|(k, _)| *k != "blobs").map(|(_, v)| v));
            }
            Kv::Array(items) => pending.extend(items.iter_mut()),
            _ => {}
        }
    }
    ParkedVideoActions { prefix, actions }
}

/// Put the video actions and media hit times [`video_interactions`] parked back into the mapped
/// `json`, as the REST file JSON writes them.
pub(super) fn restore_video_interactions(json: &mut Value, parked: &ParkedVideoActions) {
    let ParkedVideoActions { prefix, actions } = parked;
    let mut pending: Vec<&mut Value> = vec![json];
    while let Some(value) = pending.pop() {
        let parked = (value.get("type").and_then(Value::as_str) == Some("URL"))
            .then(|| value.get("url").and_then(Value::as_str)?.strip_prefix(prefix.as_str())?.parse::<usize>().ok())
            .flatten()
            .and_then(|i| actions.get(i));
        if let Some(a) = parked {
            *value = a.clone();
            continue;
        }
        match value {
            Value::Object(fields) => {
                if fields.get("type").and_then(Value::as_str) == Some("ON_MEDIA_HIT")
                    && let Some(ms) = fields.remove("timeout").and_then(|t| t.as_f64())
                {
                    fields.insert("mediaHitTime".into(), (ms / 1000.0).into());
                }
                pending.extend(fields.values_mut());
            }
            Value::Array(items) => pending.extend(items.iter_mut()),
            _ => {}
        }
    }
}

/// The library key of each main the file holds (a component, or a component set's frame), on its
/// mapped layer's source as `key`: a paste keeps it so instances pasted later find the main by it
/// (#2022). Copies an instance expands are left alone. Walks the document and the cached library
/// branches with an explicit stack, both already bounded by `max_nodes`.
fn library_keys(msg: &Kv, json: &mut Value) {
    let keys: std::collections::HashMap<String, &str> = msg
        .get("nodeChanges")
        .map(Kv::list)
        .unwrap_or_default()
        .iter()
        .filter_map(|n| {
            let main = match n.get("type").and_then(Kv::str)? {
                "SYMBOL" => true,
                "FRAME" => n.get("isStateGroup").and_then(Kv::bool) == Some(true),
                _ => false,
            };
            if !main {
                return None;
            }
            // A native copy names a published main with componentKey. Older exports used key.
            // sourceLibraryKey identifies the whole library and cannot identify one of its assets.
            let key = n
                .get("componentKey")
                .and_then(Kv::str)
                .filter(|k| k.len() == 40 && k.bytes().all(|b| b.is_ascii_hexdigit()))
                .or_else(|| n.get("key").and_then(Kv::str).filter(|k| !k.is_empty() && k.len() <= 256))?;
            Some((origin(n.get("guid")?)?, key))
        })
        .collect();
    if keys.is_empty() {
        return;
    }
    let Value::Object(fields) = json else { return };
    let mut pending: Vec<&mut Value> = Vec::new();
    for (name, value) in fields.iter_mut() {
        if name == "document" {
            pending.push(value);
        } else if name == craft_fig::rest::FIG_LIBRARY_CONTEXTS_FIELD
            && let Some(branches) = value.as_array_mut()
        {
            pending.extend(branches.iter_mut());
        }
    }
    while let Some(layer) = pending.pop() {
        if let Some(source) = layer.get_mut(craft_fig::rest::FIG_SOURCE_FIELD)
            && source.get("expanded").and_then(Value::as_bool) == Some(false)
            && let Some(key) = source.get("origin").and_then(Value::as_str).and_then(|o| keys.get(o))
        {
            source["key"] = Value::from(*key);
        }
        if let Some(children) = layer.get_mut("children").and_then(Value::as_array_mut) {
            pending.extend(children.iter_mut());
        }
    }
}

/// Copy a glass effect's light and refraction onto the mapped effect. `refractionRadius` is a
/// 0–1 bend when it is at most 1, and the reach of the bend (the depth) when it is larger;
/// `bevelSize` is that reach when the radius is the bend.
fn glass_settings(msg: &Kv, json: &mut Value) {
    fn glasses<'a, 's>(effects: &'a Kv<'s>) -> Vec<&'a Kv<'s>> {
        effects.list().iter().filter(|e| e.get("type").and_then(Kv::str) == Some("GLASS")).collect()
    }
    let mut by_id: std::collections::BTreeMap<String, Vec<&Kv>> = std::collections::BTreeMap::new();
    for n in msg.get("nodeChanges").map(Kv::list).unwrap_or_default() {
        let Some(id) = node_id(n) else { continue };
        if let Some(effects) = n.get("effects").map(glasses).filter(|g| !g.is_empty()) {
            by_id.insert(id.clone(), effects);
        }
        // An instance's effect override on a layer of its copy, under that copy's expanded id (an
        // empty list too: the override took the component layer's glass away).
        for row in n.get("symbolData").and_then(|d| d.get("symbolOverrides")).map(Kv::list).unwrap_or_default() {
            let Some(effects) = row.get("effects") else { continue };
            let path: Option<Vec<String>> =
                row.get("guidPath").and_then(|p| p.get("guids")).map(Kv::list).unwrap_or_default().iter().map(origin).collect();
            if let Some(path) = path.filter(|p| !p.is_empty()) {
                by_id.insert(format!("I{id};{}", path.join(";")), glasses(effects));
            }
        }
    }
    if by_id.is_empty() {
        return;
    }
    each_tree_layer(json, &mut |layer| {
        let Some(src) = layer.get("id").and_then(Value::as_str).and_then(|id| glass_source(&by_id, id)) else { return };
        let Some(effects) = layer.get_mut("effects").and_then(Value::as_array_mut) else { return };
        let mut i = 0;
        for effect in effects.iter_mut() {
            if effect.get("type").and_then(Value::as_str) != Some("GLASS") {
                continue;
            }
            let Some(src) = src.get(i) else { break };
            i += 1;
            copy_glass(src, effect);
        }
    });
}

fn copy_glass(src: &Kv, effect: &mut Value) {
    let Some(object) = effect.as_object_mut() else { return };
    let num = |k: &str| src.get(k).and_then(Kv::f64).filter(|n| n.is_finite());
    let put = |object: &mut serde_json::Map<String, Value>, key: &str, v: f64| {
        object.insert(key.to_string(), serde_json::json!(v));
    };
    if let Some(a) = num("specularAngle") {
        put(object, "lightAngle", a);
    }
    if let Some(a) = num("specularIntensity") {
        put(object, "lightIntensity", unit_fraction(a));
    }
    if let Some(a) = num("chromaticAberration") {
        put(object, "dispersion", unit_fraction(a));
    }
    if let Some(r) = num("refractionRadius") {
        if r <= 1.0 {
            put(object, "refraction", r.clamp(0.0, 1.0));
        } else {
            put(object, "depth", r);
        }
    }
    if object.get("depth").is_none()
        && let Some(b) = num("bevelSize").filter(|b| *b >= 1.0)
    {
        put(object, "depth", b);
    }
}

/// A 0–1 amount, or a percent (over 1) brought back into that range.
fn unit_fraction(x: f64) -> f64 {
    if x > 1.0 { (x / 100.0).clamp(0.0, 1.0) } else { x.clamp(0.0, 1.0) }
}

fn node_id(n: &Kv) -> Option<String> {
    origin(n.get("guid")?)
}

/// The glass effects a mapped layer takes: an override set by the outermost instance its expanded id
/// passes through (`I9:1;5:2;1:3`, then `I5:2;1:3`), else its component layer's own.
fn glass_source<'a, V>(by_id: &'a std::collections::BTreeMap<String, V>, id: &str) -> Option<&'a V> {
    let path = id.strip_prefix('I').unwrap_or(id);
    let mut rest = Some(path);
    while let Some(suffix) = rest.filter(|r| r.contains(';')) {
        if let Some(src) = by_id.get(&format!("I{suffix}")) {
            return Some(src);
        }
        rest = suffix.split_once(';').map(|(_, r)| r);
    }
    by_id.get(own_guid(id))
}

/// The guid of the file layer a mapped layer comes from. An expanded copy's id is its path of
/// guids joined by `;`, the component layer's last, and it carries that layer's settings too.
fn own_guid(id: &str) -> &str {
    id.rsplit(';').next().unwrap_or(id)
}

/// Variant properties a layer binds to string variables (`Mode` → the Color Scheme variable), from
/// a `RESOLVE_VARIANT` expression on `VARIANT_PROPERTIES`.
fn variant_props(n: &Kv) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for key in ["variableConsumptionMap", "parameterConsumptionMap"] {
        for e in n.get(key).and_then(|m| m.get("entries")).map(Kv::list).unwrap_or_default() {
            if e.get("variableField").and_then(Kv::str) != Some("VARIANT_PROPERTIES") {
                continue;
            }
            let expr = e.get("variableData").and_then(|d| d.get("value")).and_then(|v| v.get("expressionValue"));
            if expr.and_then(|e| e.get("expressionFunction")).and_then(Kv::str) != Some("RESOLVE_VARIANT") {
                continue;
            }
            for arg in expr.and_then(|e| e.get("expressionArguments")).map(Kv::list).unwrap_or_default() {
                for item in arg.get("value").and_then(|v| v.get("mapValue")).and_then(|m| m.get("values")).map(Kv::list).unwrap_or_default() {
                    let Some(name) = item.get("key").and_then(Kv::str).filter(|s| !s.is_empty()) else { continue };
                    let Some(id) =
                        item.get("value").and_then(|v| v.get("value")).and_then(|v| v.get("alias")).and_then(|a| a.get("guid")).and_then(origin)
                    else {
                        continue;
                    };
                    if !out.iter().any(|(n, v)| n == name && v == &id) {
                        out.push((name.to_string(), id));
                    }
                }
            }
        }
    }
    out
}

/// Write `boundVariables.componentProperties` for those bindings. An expanded copy's id ends with
/// the component layer's id, and it has to carry the binding too: the mode is applied to the copy
/// the file places, not to the component.
fn variant_bindings(msg: &Kv, json: &mut Value) {
    let mut by_id: std::collections::BTreeMap<String, Vec<(String, String)>> = std::collections::BTreeMap::new();
    for n in msg.get("nodeChanges").map(Kv::list).unwrap_or_default() {
        let Some(id) = node_id(n) else { continue };
        let props = variant_props(n);
        if !props.is_empty() {
            by_id.insert(id, props);
        }
    }
    if by_id.is_empty() {
        return;
    }
    each_tree_layer(json, &mut |layer| {
        let Some(props) = layer.get("id").and_then(Value::as_str).and_then(|id| by_id.get(own_guid(id))).cloned() else { return };
        let Some(object) = layer.as_object_mut() else { return };
        let bound = object.entry("boundVariables").or_insert_with(|| serde_json::json!({}));
        let Some(bound) = bound.as_object_mut() else { return };
        let slot = bound.entry("componentProperties").or_insert_with(|| serde_json::json!({}));
        let Some(slot) = slot.as_object_mut() else { return };
        for (name, var) in props {
            slot.insert(name, serde_json::json!({"type": "VARIABLE_ALIAS", "id": var}));
        }
    });
}

/// One of the format's positions (`fontVariantPosition`), by name.
fn known_position(name: Option<&str>) -> Option<&'static str> {
    match name? {
        "NORMAL" => Some("NORMAL"),
        "SUPER" => Some("SUPER"),
        "SUB" => Some("SUB"),
        _ => None,
    }
}

/// Write a style's position as the `SUPS` / `SUBS` toggles the REST import reads it from, over
/// whatever toggles the style had: `NORMAL` turns both off, so a run of a raised text that is
/// back on the line stays there.
fn put_position(style: &mut Value, position: &str) {
    let (sups, subs) = match position {
        "SUPER" => (1, 0),
        "SUB" => (0, 1),
        _ => (0, 0),
    };
    let Some(style) = style.as_object_mut() else { return };
    let key = if !style.contains_key("opentypeFlags") && style.contains_key("openTypeFlags") { "openTypeFlags" } else { "opentypeFlags" };
    let flags = style.entry(key).or_insert_with(|| serde_json::json!({}));
    if !flags.is_object() {
        *flags = serde_json::json!({});
    }
    if let Some(flags) = flags.as_object_mut() {
        flags.insert("SUPS".into(), serde_json::json!(sups));
        flags.insert("SUBS".into(), serde_json::json!(subs));
    }
}

/// The field that carries each style's position through the second mapping in
/// [`text_positions`]: one the shared mapper copies as it is, on the text and on each run.
const POSITION_CARRIER: &str = "textCase";
/// The name [`carry_positions`] keeps the carrier's own values under meanwhile: no file's field
/// has it (the binary schema's names end at a NUL).
const CARRIER_KEPT: &str = "\u{0}textCase";

/// Put every known `fontVariantPosition` of `msg` in the carrier field, with the carrier's own
/// values kept aside (an unknown position is left out, as if missing); with `carry` false, put
/// `msg` back as it was. In place: a copy of a large file's message takes gigabytes (#3933).
/// Walked with an explicit stack.
fn carry_positions(msg: &mut Kv, carry: bool) {
    let mut pending = vec![msg];
    while let Some(v) = pending.pop() {
        match v {
            Kv::Object(fields) => {
                if carry {
                    let position = known_position(fields.iter().find(|(k, _)| *k == "fontVariantPosition").and_then(|(_, v)| v.str()));
                    rename(fields, POSITION_CARRIER, CARRIER_KEPT);
                    if let Some(p) = position {
                        fields.push((POSITION_CARRIER, Kv::Enum(p)));
                    }
                } else {
                    fields.retain(|(k, _)| *k != POSITION_CARRIER);
                    rename(fields, CARRIER_KEPT, POSITION_CARRIER);
                }
                pending.extend(fields.iter_mut().map(|(_, v)| v));
            }
            Kv::Array(items) => pending.extend(items.iter_mut()),
            _ => {}
        }
    }
}

/// Rename the fields called `from` to `to`, where they are.
fn rename(fields: &mut [(&str, Kv)], from: &'static str, to: &'static str) {
    for (k, _) in fields.iter_mut().filter(|(k, _)| *k == from) {
        *k = to;
    }
}

/// Whether any record of `msg` has a `fontVariantPosition`.
fn has_positions(msg: &Kv) -> bool {
    let mut pending = vec![msg];
    while let Some(v) = pending.pop() {
        match v {
            Kv::Object(fields) => {
                if fields.iter().any(|(k, _)| *k == "fontVariantPosition") {
                    return true;
                }
                pending.extend(fields.iter().map(|(_, v)| v));
            }
            Kv::Array(items) => pending.extend(items.iter()),
            _ => {}
        }
    }
    false
}

/// A mapped text's resolved positions: its base style's, and each run style's by `styleID`.
type TextPositions = (Option<&'static str>, Vec<(String, &'static str)>);

/// The file's positions as [`text_positions`] reads them: each mapped text's by layer id, and each
/// saved text style's by style id.
type Positions = (std::collections::BTreeMap<String, TextPositions>, std::collections::BTreeMap<String, &'static str>);

/// The superscript and subscript of the file's texts from its `fontVariantPosition`, on the base
/// style and on each style-override row, and of its saved text styles. Which value a text or an
/// expanded copy of it takes (the layer's, a linked style's, an instance's override rows, nested
/// and restated levels, derived rows, text property values) is the shared mapper's own
/// resolution: `msg` is mapped with each position in a field the mapper copies as it is, read back
/// by layer id, and left as it was. `None` when the file has none: only a file that has positions
/// pays for it.
fn text_positions(msg: &mut Kv, name: &str, options: &rest::Options) -> Option<Positions> {
    if !has_positions(msg) {
        return None;
    }
    carry_positions(msg, true);
    let mut probe = rest::to_rest(msg, name, options).json;
    carry_positions(msg, false);
    let carrier = |style: Option<&Value>| known_position(style.and_then(|s| s.get(POSITION_CARRIER)).and_then(Value::as_str));
    let mut by_id: std::collections::BTreeMap<String, TextPositions> = std::collections::BTreeMap::new();
    each_mapped_layer(&mut probe, &mut |layer| {
        if layer.get("type").and_then(Value::as_str) != Some("TEXT") {
            return;
        }
        let Some(id) = layer.get("id").and_then(Value::as_str) else { return };
        let base = carrier(layer.get("style"));
        let rows: Vec<_> = layer
            .get("styleOverrideTable")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter_map(|(sid, st)| Some((sid.clone(), carrier(Some(st))?)))
            .collect();
        if base.is_some() || !rows.is_empty() {
            by_id.insert(id.to_string(), (base, rows));
        }
    });
    // Saved text styles: each definition's sample layer holds the style's values.
    let styles = text_style_samples(&mut probe).filter_map(|(id, sample)| Some((id, carrier(sample.get("style"))?))).collect();
    Some((by_id, styles))
}

/// Raise or lower the mapped texts and saved text styles of `json` as [`text_positions`] read
/// them, so the characters each style covers are raised or lowered.
fn put_text_positions(json: &mut Value, (by_id, styles): Positions) {
    for (id, sample) in text_style_samples(json) {
        if let (Some(position), Some(object)) = (styles.get(&id), sample.as_object_mut()) {
            put_position(object.entry("style").or_insert_with(|| serde_json::json!({})), position);
        }
    }
    if by_id.is_empty() {
        return;
    }
    each_mapped_layer(json, &mut |layer| {
        if layer.get("type").and_then(Value::as_str) != Some("TEXT") {
            return;
        }
        let Some((base, rows)) = layer.get("id").and_then(Value::as_str).and_then(|id| by_id.get(id)) else { return };
        let Some(object) = layer.as_object_mut() else { return };
        if let Some(base) = base {
            put_position(object.entry("style").or_insert_with(|| serde_json::json!({})), base);
        }
        // Only the runs the text has: both mappings give a text the same table.
        let Some(table) = object.get_mut("styleOverrideTable").and_then(Value::as_object_mut) else { return };
        for (style_id, position) in rows {
            if let Some(style) = table.get_mut(style_id) {
                put_position(style, position);
            }
        }
    });
}

/// The saved text styles of the mapped file (`styleDefinitions`): each one's id and sample layer.
fn text_style_samples(json: &mut Value) -> impl Iterator<Item = (String, &mut Value)> {
    let definitions = json.get_mut("styleDefinitions").and_then(Value::as_array_mut).into_iter().flatten();
    definitions.filter(|d| d.get("styleType").and_then(Value::as_str) == Some("TEXT")).filter_map(|d| {
        let id = d.get("id").and_then(Value::as_str)?.to_string();
        Some((id, d.get_mut("node")?))
    })
}

/// Every layer of the mapped REST tree (already bounded by `max_nodes`), parents before their
/// children, walked with an explicit stack so a deep file can't exhaust the call stack.
fn each_tree_layer(json: &mut Value, f: &mut impl FnMut(&mut Value)) {
    let Some(document) = json.get_mut("document") else { return };
    let mut pending = vec![document];
    while let Some(layer) = pending.pop() {
        f(layer);
        if let Some(children) = layer.get_mut("children").and_then(Value::as_array_mut) {
            pending.extend(children.iter_mut().rev());
        }
    }
}

/// [`each_tree_layer`] over the document and the cached library branches
/// (`FIG_LIBRARY_CONTEXTS_FIELD`), which the importer builds into the library store.
fn each_mapped_layer(json: &mut Value, f: &mut impl FnMut(&mut Value)) {
    let Value::Object(fields) = json else { return };
    let mut pending: Vec<&mut Value> = Vec::new();
    for (name, value) in fields.iter_mut() {
        if name == "document" {
            pending.push(value);
        } else if name == craft_fig::rest::FIG_LIBRARY_CONTEXTS_FIELD
            && let Some(branches) = value.as_array_mut()
        {
            pending.extend(branches.iter_mut());
        }
    }
    while let Some(layer) = pending.pop() {
        f(layer);
        if let Some(children) = layer.get_mut("children").and_then(Value::as_array_mut) {
            pending.extend(children.iter_mut().rev());
        }
    }
}

/// How many layers the mapped REST tree holds (the document and its pages included).
fn tree_layer_count(json: &mut Value) -> usize {
    let mut count = 0;
    each_tree_layer(json, &mut |_| count += 1);
    count
}

/// Note `what` once, or with its count (`what (×n)`) as the shared mapper counts its notes; none at 0.
fn warn(what: &'static str, n: usize, warnings: &mut Vec<String>) {
    match n {
        0 => {}
        1 => warnings.push(what.to_string()),
        n => warnings.push(format!("{what} (×{n})")),
    }
}

/// The shared mapper's warning for a label without its saved snapshot.
const BARE_LABEL_WARNING: &str = "connector labels without a saved snapshot are centred on the line, without their background";
/// Average advance of a glyph as a fraction of the font size: the pill is sized before the fonts
/// lay the label out, so it can only estimate the text's width.
const LABEL_ADVANCE: f64 = 0.6;

/// A connector with a label but no saved snapshot of its background comes from the shared mapper
/// as a frame holding its line (`;line`) and its label (`;label`), the label bare on the line.
/// Each such label gets a white pill behind it (centred on the label, padded by half the font size
/// across and a quarter of it down, fully rounded), as a labelled connector drawn here shows. At
/// the layer budget the remaining labels stay bare, under the shared mapper's warning.
fn connector_label_pills(json: &mut Value, max_nodes: usize, warnings: &mut Vec<String>) {
    if !warnings.iter().any(|w| w.starts_with(BARE_LABEL_WARNING)) {
        return;
    }
    let mut room = max_nodes.saturating_sub(tree_layer_count(json));
    let mut added = 0;
    each_tree_layer(json, &mut |layer| {
        let Some(id) = layer.get("id").and_then(Value::as_str).map(str::to_owned) else { return };
        let Some(children) = layer.get_mut("children").and_then(Value::as_array_mut) else { return };
        let is_fallback = children.len() == 2
            && children[0].get("id").and_then(Value::as_str) == Some(format!("{id};line").as_str())
            && children[1].get("id").and_then(Value::as_str) == Some(format!("{id};label").as_str());
        if !is_fallback {
            return;
        }
        let Some(pill) = label_pill(&id, &children[1]) else { return };
        if room == 0 {
            return;
        }
        children.insert(1, pill);
        room -= 1;
        added += 1;
    });
    uncount(warnings, BARE_LABEL_WARNING, added);
    warn("connector labels without a saved snapshot are centred on the line, on a stand-in background pill", added, warnings);
}

/// The background pill for fallback connector label `label` of connector `id`; `None` when the
/// label is blank or its box isn't a finite, positive, unrotated one.
fn label_pill(id: &str, label: &Value) -> Option<Value> {
    let positive = |v: Option<f64>| v.filter(|v| v.is_finite() && *v > 0.0);
    let characters = label.get("characters").and_then(Value::as_str)?;
    let longest = characters.lines().map(|line| line.trim().chars().count()).max().filter(|n| *n > 0)?;
    let font_size = positive(label.get("style").and_then(|s| s.get("fontSize")).and_then(Value::as_f64)).unwrap_or(16.0);
    let size = label.get("size")?;
    let (box_w, box_h) = (positive(size.get("x").and_then(Value::as_f64))?, positive(size.get("y").and_then(Value::as_f64))?);
    let rows = label.get("relativeTransform")?;
    let cell = |r: usize, c: usize| rows.get(r).and_then(|row| row.get(c)).and_then(Value::as_f64).filter(|v| v.is_finite());
    if (cell(0, 0)?, cell(0, 1)?, cell(1, 0)?, cell(1, 1)?) != (1.0, 0.0, 0.0, 1.0) {
        return None;
    }
    let (x, y) = (cell(0, 2)?, cell(1, 2)?);
    let (centre_x, centre_y) = (x + box_w / 2.0, y + box_h / 2.0);
    let text_w = (longest as f64 * font_size * LABEL_ADVANCE).min(box_w);
    let max = crate::rest::props::MAX_SIZE;
    let (w, h) = ((text_w + font_size).min(max), (box_h + font_size / 2.0).min(max));
    Some(serde_json::json!({
        "id": format!("{id};labelBackground"),
        "type": "RECTANGLE",
        "name": "Label background",
        "size": {"x": w, "y": h},
        "relativeTransform": [[1.0, 0.0, centre_x - w / 2.0], [0.0, 1.0, centre_y - h / 2.0]],
        "fills": [{"type": "SOLID", "color": {"r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0}}],
        "strokes": [],
        "cornerRadius": h / 2.0
    }))
}

/// Cells further apart than this (in the table's units) start a new row or column.
const TRACK_SNAP: f64 = 2.0;
/// Largest table whose cells are snapped to a grid; bigger ones keep their saved bounds.
pub(super) const MAX_TABLE_CELLS: usize = 4096;
/// Most rows or columns a snapped table may have.
const MAX_TABLE_TRACKS: usize = 512;

/// The origins of the message's `TABLE` and `TABLE_CELL` records.
fn table_origins(msg: &Kv) -> (std::collections::HashSet<String>, std::collections::HashSet<String>) {
    let (mut tables, mut cells) = (std::collections::HashSet::new(), std::collections::HashSet::new());
    for node in msg.get("nodeChanges").map(Kv::list).unwrap_or_default() {
        let set = match node.get("type").and_then(Kv::str) {
            Some("TABLE") => &mut tables,
            Some("TABLE_CELL") => &mut cells,
            _ => continue,
        };
        if let Some(origin) = node.get("guid").and_then(origin) {
            set.insert(origin);
        }
    }
    (tables, cells)
}

/// One table cell as saved: its offset in the table and its size when the file gives a valid one.
struct SavedCell {
    child: usize,
    x: f64,
    y: f64,
    size: Option<(f64, f64)>,
}

/// A table comes from the shared mapper as a frame holding its cells as frames, each at the
/// bounds the file saved for it: a cell without a size is empty, and cells saved a pixel or two
/// apart overlap or leave gaps. The cells are put back on the table's grid: their offsets are
/// grouped into rows and columns ([`TRACK_SNAP`]), each track runs to the next one (the last to
/// the furthest cell edge, else the table's own edge), and each cell takes the tracks it starts
/// and ends on, so no two cells overlap. Fills, strokes and text stay as they were; a cell's text
/// keeps its inset. A table this can't make sense of (a rotated or non-finite cell, two cells in
/// one slot, more than [`MAX_TABLE_CELLS`] cells) keeps its saved bounds, with a warning; their
/// origins are returned.
fn snap_table_cells(msg: &Kv, json: &mut Value, warnings: &mut Vec<String>) -> std::collections::HashSet<String> {
    let (tables, cells) = table_origins(msg);
    let mut unsnapped = std::collections::HashSet::new();
    if tables.is_empty() || cells.is_empty() {
        return unsnapped;
    }
    let (mut snapped, mut kept) = (0usize, 0usize);
    each_tree_layer(json, &mut |table| {
        if !layer_origin(table).is_some_and(|o| tables.contains(o)) {
            return;
        }
        match snap_table(table, &cells) {
            Some(n) => snapped += n,
            None => {
                kept += 1;
                unsnapped.extend(layer_origin(table).map(str::to_owned));
            }
        }
    });
    warn("table cells were snapped to their table's rows and columns", snapped, warnings);
    warn("tables whose rows and columns couldn't be told kept their cells' saved bounds", kept, warnings);
    unsnapped
}

/// Snap `table`'s cells to its grid. Returns how many cells moved or changed size (`Some(0)` for
/// a table without cells or already on its grid); `None` when the cells were left as saved.
fn snap_table(table: &mut Value, cells: &std::collections::HashSet<String>) -> Option<usize> {
    let positive = |v: Option<f64>| v.filter(|v| v.is_finite() && *v > 0.0 && *v <= crate::rest::props::MAX_SIZE);
    let extent = |axis: &str| positive(table.get("size").and_then(|s| s.get(axis)).and_then(Value::as_f64));
    let (table_w, table_h) = (extent("x"), extent("y"));
    let children = table.get_mut("children").and_then(Value::as_array_mut)?;
    let mut saved = Vec::new();
    for (child, layer) in children.iter().enumerate() {
        if !layer_origin(layer).is_some_and(|o| cells.contains(o)) {
            continue;
        }
        if saved.len() == MAX_TABLE_CELLS {
            return None;
        }
        let (x, y) = translation(layer)?;
        let size = layer.get("size");
        let axis = |a: &str| positive(size.and_then(|s| s.get(a)).and_then(Value::as_f64));
        saved.push(SavedCell { child, x, y, size: axis("x").zip(axis("y")) });
    }
    if saved.is_empty() {
        return Some(0);
    }
    let columns = tracks(saved.iter().map(|c| (c.x, c.size.map(|s| c.x + s.0))), table_w)?;
    let rows = tracks(saved.iter().map(|c| (c.y, c.size.map(|s| c.y + s.1))), table_h)?;
    let mut taken = vec![false; (columns.len() - 1).checked_mul(rows.len() - 1).filter(|n| *n <= MAX_TABLE_CELLS * 16)?];
    let mut placed = Vec::with_capacity(saved.len());
    for cell in &saved {
        let (c0, c1) = span(&columns, cell.x, cell.size.map(|s| cell.x + s.0));
        let (r0, r1) = span(&rows, cell.y, cell.size.map(|s| cell.y + s.1));
        // A cell put in a track it doesn't start near (the grouping and the nearest track disagree)
        // means the grid wasn't told right: keep the table as saved.
        if (columns[c0] - cell.x).abs() > TRACK_SNAP || (rows[r0] - cell.y).abs() > TRACK_SNAP {
            return None;
        }
        for r in r0..r1 {
            for c in c0..c1 {
                let slot = taken.get_mut(r * (columns.len() - 1) + c)?;
                if *slot {
                    return None;
                }
                *slot = true;
            }
        }
        placed.push((cell.child, columns[c0], rows[r0], columns[c1] - columns[c0], rows[r1] - rows[r0], cell));
    }
    let mut moved = 0;
    for (child, x, y, w, h, cell) in placed {
        if (cell.x, cell.y, cell.size) == (x, y, Some((w, h))) {
            continue;
        }
        moved += 1;
        let layer = &mut children[child];
        layer["relativeTransform"] = serde_json::json!([[1.0, 0.0, x], [0.0, 1.0, y]]);
        layer["size"] = serde_json::json!({"x": w, "y": h});
        let id = layer.get("id").and_then(Value::as_str).map(|id| format!("{id};text"));
        let Some(text) = layer
            .get_mut("children")
            .and_then(Value::as_array_mut)
            .and_then(|kids| kids.iter_mut().find(|kid| kid.get("id").and_then(Value::as_str) == id.as_deref()))
        else {
            continue;
        };
        if let Some((inset_x, inset_y)) = translation(text) {
            text["size"] = serde_json::json!({"x": (w - 2.0 * inset_x).max(0.0), "y": (h - 2.0 * inset_y).max(0.0)});
        }
    }
    Some(moved)
}

/// The offset of a layer whose `relativeTransform` is a finite, unrotated, unscaled translation.
fn translation(layer: &Value) -> Option<(f64, f64)> {
    let rows = layer.get("relativeTransform")?;
    let cell = |r: usize, c: usize| rows.get(r).and_then(|row| row.get(c)).and_then(Value::as_f64).filter(|v| v.is_finite());
    let linear = (cell(0, 0)?, cell(0, 1)?, cell(1, 0)?, cell(1, 1)?);
    let max = crate::rest::props::MAX_SIZE;
    let (x, y) = (cell(0, 2)?, cell(1, 2)?);
    (linear == (1.0, 0.0, 0.0, 1.0) && x.abs() <= max && y.abs() <= max).then_some((x, y))
}

/// One axis of a table's grid from its cells' `(start, end)` offsets: the track boundaries in
/// order, the last one closing the last track. `None` when the tracks can't be told (too many, or
/// the last one has no extent).
fn tracks(cells: impl Iterator<Item = (f64, Option<f64>)>, extent: Option<f64>) -> Option<Vec<f64>> {
    let (mut starts, mut far) = (Vec::new(), None::<f64>);
    for (start, end) in cells {
        starts.push(start);
        if let Some(end) = end {
            far = Some(far.map_or(end, |f| f.max(end)));
        }
    }
    starts.sort_by(f64::total_cmp);
    let mut boundaries: Vec<f64> = Vec::new();
    let mut group: Vec<f64> = Vec::new();
    for start in starts {
        if group.last().is_some_and(|last| start - last > TRACK_SNAP) {
            boundaries.push(group.iter().sum::<f64>() / group.len() as f64);
            group.clear();
        }
        group.push(start);
    }
    if !group.is_empty() {
        boundaries.push(group.iter().sum::<f64>() / group.len() as f64);
    }
    if boundaries.len() > MAX_TABLE_TRACKS {
        return None;
    }
    let last = *boundaries.last()?;
    let previous = boundaries.len().checked_sub(2).map(|i| last - boundaries[i]);
    let end = [far, extent, previous.map(|w| last + w)].into_iter().flatten().find(|end| *end > last)?;
    boundaries.push(end);
    Some(boundaries)
}

/// The tracks `[first, last)` of `boundaries` a cell from `start` to `end` covers: the track it
/// starts in, through the boundary nearest its end (one track when it has no end).
fn span(boundaries: &[f64], start: f64, end: Option<f64>) -> (usize, usize) {
    let nearest = |v: f64| (0..boundaries.len()).min_by(|a, b| (boundaries[*a] - v).abs().total_cmp(&(boundaries[*b] - v).abs())).unwrap_or(0);
    let first = nearest(start).min(boundaries.len().saturating_sub(2));
    let last = end.map_or(first + 1, nearest).clamp(first + 1, boundaries.len() - 1);
    (first, last)
}

/// FigJam shapes whose generated records are complete are native board items in FigCraft. The
/// shared mapper owns the neutral generated layers; this adapter supplies only FigCraft's board
/// shape model, outline, and layout semantics.
fn native_board_shapes(msg: &Kv, json: &mut Value, warnings: &mut Vec<String>) {
    let Some(changes) = msg.get("nodeChanges") else { return };
    let mut shapes = std::collections::HashMap::new();
    for node in changes.list() {
        if node.get("type").and_then(Kv::str) != Some("SHAPE_WITH_TEXT") {
            continue;
        }
        let Some(guid) = node.get("guid") else { continue };
        let Some(origin) = guid
            .get("sessionID")
            .and_then(Kv::f64)
            .zip(guid.get("localID").and_then(Kv::f64))
            .map(|(session, local)| format!("{}:{}", session as u64, local as u64))
        else {
            continue;
        };
        let kind = node.get("shapeWithTextType").and_then(Kv::str).unwrap_or("SQUARE");
        let Some(shape) = board_shape(kind) else {
            warnings.push(format!("shape with text kind {} has no FigCraft outline; kept as a frame", crate::rest::props::clip_str(kind)));
            continue;
        };
        // An outer text fallback means the generated body was absent or invalid. Keep the shared
        // mapper's editable generated layers in that case, matching the older FigJam adapter.
        if node.get("textData").and_then(|t| t.get("characters")).and_then(Kv::str).is_some_and(|s| !s.trim().is_empty()) {
            continue;
        }
        let empty_label = generated_blank_body(node).map(|characters| empty_label(node, &characters));
        shapes.insert(origin, (shape, empty_label));
    }
    apply_native_board_shapes(json, &shapes);
}

/// A shape's blank label (`characters`: empty, or only spaces and line breaks) as the file styles
/// it: its font, size and paints, centred and growing taller with its text (the shared mapper
/// leaves a blank generated text out).
fn empty_label(node: &Kv, characters: &str) -> Value {
    let mut style = serde_json::json!({"textAutoResize": "HEIGHT", "textAlignHorizontal": "CENTER"});
    let mut fills = Vec::new();
    if let Some(record) = template_record(node, "nodeGenerationData", 1) {
        if let Some(font) = record.get("fontName") {
            if let Some(family) = font.get("family").and_then(Kv::str) {
                style["fontFamily"] = serde_json::json!(family);
            }
            if let Some(face) = font.get("style").and_then(Kv::str) {
                style["fontStyle"] = serde_json::json!(face);
            }
        }
        if let Some(size) = record.get("fontSize").and_then(Kv::f64).filter(|s| s.is_finite() && *s > 0.0) {
            style["fontSize"] = serde_json::json!(size);
        }
        fills = empty_stickies::solid_fills(record);
    }
    serde_json::json!({"style": style, "fills": fills, "characters": characters})
}

/// A native shape to make of a mapped layer: its kind, and its blank label when the file's label
/// is blank (the mapped layer then has none).
type NativeShape = (BoardShape, Option<Value>);

/// Traverse only the mapped REST tree (already bounded by `max_nodes`) and adapt each source
/// origin at most once. The origin index avoids rescanning the tree for every source record.
fn apply_native_board_shapes(json: &mut Value, shapes: &std::collections::HashMap<String, NativeShape>) {
    fn visit(json: &mut Value, shapes: &std::collections::HashMap<String, NativeShape>, visited: &mut std::collections::HashSet<String>) {
        if let Some(origin) = json.get(craft_fig::rest::FIG_SOURCE_FIELD).and_then(|s| s.get("origin")).and_then(Value::as_str).map(str::to_owned)
            && visited.insert(origin.clone())
            && let Some((shape, empty_label)) = shapes.get(&origin).cloned()
        {
            apply_native_board_shape(json, &origin, shape, empty_label);
        }
        match json {
            Value::Object(fields) => fields.values_mut().for_each(|child| visit(child, shapes, visited)),
            Value::Array(items) => items.iter_mut().for_each(|child| visit(child, shapes, visited)),
            _ => {}
        }
    }
    visit(json, shapes, &mut std::collections::HashSet::new());
}

fn apply_native_board_shape(rest_node: &mut Value, origin: &str, shape: BoardShape, empty_label: Option<Value>) {
    let Some(children) = rest_node.get("children").and_then(Value::as_array) else { return };
    let has_generated_outline = !children.is_empty() && children[0]["type"] == "VECTOR";
    let has_generated_label = children.len() == 2 && children[1]["type"] == "TEXT";
    if !has_generated_outline || !(has_generated_label || (children.len() == 1 && empty_label.is_some())) {
        return;
    }
    let (Some(width), Some(height)) = (
        rest_node.get("size").and_then(|s| s.get("x")).and_then(Value::as_f64),
        rest_node.get("size").and_then(|s| s.get("y")).and_then(Value::as_f64),
    ) else {
        return;
    };
    if !(width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0) {
        return;
    }
    let (width, height) = (width.min(crate::rest::props::MAX_SIZE), height.min(crate::rest::props::MAX_SIZE));
    let Some(network) = serde_json::to_value(VectorNetwork::from_path(&shape.path(width, height))).ok() else { return };

    rest_node["board"] = serde_json::json!({"type": "shape", "shape": shape.id()});
    rest_node["fills"] = serde_json::json!([]);
    rest_node["strokes"] = serde_json::json!([]);
    rest_node["clipsContent"] = serde_json::json!(false);
    rest_node["layoutMode"] = serde_json::json!("VERTICAL");
    rest_node["primaryAxisAlignItems"] = serde_json::json!("CENTER");
    rest_node["counterAxisAlignItems"] = serde_json::json!("CENTER");
    rest_node["primaryAxisSizingMode"] = serde_json::json!("FIXED");
    rest_node["counterAxisSizingMode"] = serde_json::json!("FIXED");
    let [top, right, bottom, left] = shape.text_insets();
    rest_node["paddingTop"] = serde_json::json!(top * height);
    rest_node["paddingRight"] = serde_json::json!(right * width);
    rest_node["paddingBottom"] = serde_json::json!(bottom * height);
    rest_node["paddingLeft"] = serde_json::json!(left * width);

    let Some(children) = rest_node.get_mut("children").and_then(Value::as_array_mut) else { return };
    if children.len() == 1 {
        let label = empty_label.unwrap_or_default();
        let mut text = serde_json::json!({
            "id": format!("{origin};generated1"),
            "type": "TEXT",
            "name": "",
            "characters": label["characters"].as_str().unwrap_or_default(),
            "size": {"x": width, "y": height},
            "relativeTransform": [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            "style": label["style"].clone(),
            "layoutSizingHorizontal": "FILL"
        });
        if label["fills"].as_array().is_some_and(|f| !f.is_empty()) {
            text["fills"] = label["fills"].clone();
        }
        children.push(text);
    }
    let outline = &mut children[0];
    outline["name"] = serde_json::json!("Outline");
    outline["vectorNetwork"] = network;
    outline["size"] = serde_json::json!({"x": width, "y": height});
    outline["relativeTransform"] = serde_json::json!([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]);
    outline["layoutPositioning"] = serde_json::json!("ABSOLUTE");
    outline["constraints"] = serde_json::json!({"horizontal": "SCALE", "vertical": "SCALE"});
    outline.as_object_mut().map(|o| o.remove("cornerRadius"));

    let label = &mut children[1];
    label["layoutSizingHorizontal"] = serde_json::json!("FILL");
    if let Some(style) = label.get_mut("style").and_then(Value::as_object_mut) {
        style.insert("textAutoResize".into(), serde_json::json!("HEIGHT"));
        style.insert("textAlignHorizontal".into(), serde_json::json!("CENTER"));
    }
}

/// A record's `guid` as the `session:local` origin the mapped layers carry.
fn origin(guid: &Kv) -> Option<String> {
    let (session, local) = guid.get("sessionID").and_then(Kv::f64).zip(guid.get("localID").and_then(Kv::f64))?;
    Some(format!("{}:{}", session as u64, local as u64))
}

/// Every mapped layer of `json` (bounded by `max_nodes` already), depth first.
fn each_layer(json: &mut Value, f: &mut impl FnMut(&mut Value)) {
    if json.get(craft_fig::rest::FIG_SOURCE_FIELD).is_some() {
        f(json);
    }
    match json {
        Value::Object(fields) => fields.values_mut().for_each(|child| each_layer(child, f)),
        Value::Array(items) => items.iter_mut().for_each(|child| each_layer(child, f)),
        _ => {}
    }
}

/// A mapped layer's source origin.
fn layer_origin(layer: &Value) -> Option<&str> {
    layer.get(craft_fig::rest::FIG_SOURCE_FIELD)?.get("origin")?.as_str()
}

/// The transform from layer `id`'s space to its page's, from the records' parent chain; `None`
/// when the chain is broken, loops or doesn't reach a page.
fn page_transform(records: &std::collections::HashMap<String, &Kv>, id: &str) -> Option<Affine> {
    let mut to_page = Affine::IDENTITY;
    let mut at = id.to_owned();
    for _ in 0..records.len() {
        let node = records.get(&at)?;
        if node.get("type").and_then(Kv::str) == Some("CANVAS") {
            return Some(to_page);
        }
        if let Some(t) = node.get("transform") {
            let m = |k: &str| t.get(k).and_then(Kv::f64).filter(|v| v.is_finite());
            to_page = Affine::new([m("m00")?, m("m10")?, m("m01")?, m("m11")?, m("m02")?, m("m12")?]) * to_page;
        }
        at = node.get("parentIndex")?.get("guid").and_then(origin)?;
    }
    None
}

/// A whiteboard file's connectors are native board connectors: the line the shared mapper drew
/// stays, and the connector is attached to the layers it joins, so FigCraft routes it again when
/// they move. A free end's point is in the connector's parent's space and becomes a page point;
/// a labelled connector (a frame holding its line and label) becomes the line and a board label.
/// Its saved control points go along on the page ([`crate::rest::connector_path`]), so a path
/// reshaped by hand stays. A connector in `branches` (by its record's GUID) is a native mind map's
/// branch, hidden when the value says a fold hides it. Returns how many it attached.
fn native_board_connectors(msg: &Kv, json: &mut Value, warnings: &mut Vec<String>, branches: &std::collections::HashMap<String, bool>) -> usize {
    let Some(changes) = msg.get("nodeChanges") else { return 0 };
    let records: std::collections::HashMap<String, &Kv> = changes.list().iter().filter_map(|n| Some((origin(n.get("guid")?)?, n))).collect();
    let mut connectors = std::collections::HashMap::new();
    let mut label_shown = std::collections::HashMap::new();
    let mut bowed = 0;
    for node in changes.list() {
        if node.get("type").and_then(Kv::str) != Some("CONNECTOR") {
            continue;
        }
        let Some(id) = node.get("guid").and_then(origin) else { continue };
        let parent = node.get("parentIndex").and_then(|p| p.get("guid")).and_then(origin);
        let Some(to_page) = parent.and_then(|p| page_transform(&records, &p)) else { continue };
        let kept = kept_by_figcraft(node);
        // A branch's label shows as it did with its map unfolded (not as the connector record, which
        // a fold hides), and is hidden with its branch while a fold hides that.
        if let Some(shown) = kept.get("labelVisible").and_then(Value::as_bool) {
            label_shown.insert(id.clone(), shown && branches.get(&id) != Some(&true));
        }
        let end = |key: &str, side_key: &str| -> Option<Value> {
            let e = node.get(key)?;
            let Some(target) = e.get("endpointNodeID").and_then(origin) else {
                let p = e.get("position")?;
                let p = to_page * Point::new(p.get("x").and_then(Kv::f64)?, p.get("y").and_then(Kv::f64)?);
                return Some(serde_json::json!({"x": p.x, "y": p.y}));
            };
            let magnet = e.get("magnet").and_then(Kv::str);
            let side = match magnet {
                Some("TOP") => "top",
                Some("RIGHT") => "right",
                Some("BOTTOM") => "bottom",
                Some("LEFT") => "left",
                _ => "auto",
            };
            let mut out = serde_json::json!({"node": target, "side": side});
            // Without a magnet the end sits where it was put on the layer.
            if matches!(magnet, None | Some("NONE"))
                && let Some(r) = e.get("relativePosition")
                && let Some((x, y)) = r.get("x").and_then(Kv::f64).zip(r.get("y").and_then(Kv::f64))
            {
                out["at"] = serde_json::json!([x, y]);
                // The side it leaves by, which FigCraft keeps for an end placed by hand.
                if let Some(side) = kept.get(side_key).and_then(Value::as_str).filter(|s| figcraft_doc::Side::from_id(s).is_some()) {
                    out["side"] = Value::String(side.to_ascii_lowercase());
                }
            }
            Some(out)
        };
        let routing = match node.get("connectorLineStyle").and_then(Kv::str) {
            Some("ELBOWED") => "elbow",
            Some("CURVED") => "curved",
            _ => "straight",
        };
        if let Some((from, to)) = end("connectorStart", "fromSide").zip(end("connectorEnd", "toSide")) {
            let mut board = serde_json::json!({"type": "connector", "from": from, "to": to, "routing": routing});
            if let Some(reversed) = kept.get("reversedCaps").filter(|r| r.as_array().is_some_and(|r| r.len() == 2 && r.iter().all(Value::is_boolean)))
            {
                board["reversedCaps"] = reversed.clone();
            }
            let points = control_points(node, to_page);
            if !points.is_empty() {
                // The shared mapper routes a curve afresh; the board connector keeps its saved middle.
                bowed += usize::from(routing == "curved" && points.len() == 1);
                board["controlPoints"] = Value::Array(points);
            }
            if branches.contains_key(&id) {
                board["branch"] = Value::Bool(true);
            }
            connectors.insert(id, board);
        }
    }
    uncount(warnings, "elbowed and curved connectors without a saved path are routed afresh", bowed);
    if connectors.is_empty() {
        return 0;
    }
    each_tree_layer(json, &mut |layer| {
        let Some(children) = layer.get_mut("children").and_then(Value::as_array_mut) else { return };
        let mut i = 0;
        while i < children.len() {
            let labelled = layer_origin(&children[i]).filter(|o| connectors.contains_key(*o));
            let shown = labelled.and_then(|o| label_shown.get(o)).copied();
            if let Some([line, mut label]) = labelled.is_some().then(|| split_label(&children[i])).flatten() {
                if let Some(shown) = shown {
                    label["visible"] = Value::Bool(shown);
                }
                children.splice(i..=i, [line, label]);
                i += 1;
            }
            i += 1;
        }
    });
    // The mapped layers' REST ids by origin: a connector's ends name the layers it joins by them.
    let mut ids = std::collections::HashMap::new();
    let mut attached = 0;
    each_layer(json, &mut |layer| {
        if let (Some(origin), Some(id)) = (layer_origin(layer), layer.get("id").and_then(Value::as_str)) {
            ids.entry(origin.to_owned()).or_insert_with(|| id.to_owned());
        }
    });
    each_layer(json, &mut |layer| {
        if layer["type"] != "VECTOR" {
            return;
        }
        let Some(mut board) = layer_origin(layer).and_then(|o| connectors.get(o)).cloned() else { return };
        for key in ["from", "to"] {
            if let Some(node) = board[key].get("node").and_then(Value::as_str) {
                match ids.get(node) {
                    Some(id) => board[key]["node"] = Value::String(id.clone()),
                    // A layer left out (or not a layer here) leaves the connector a plain line.
                    None => return,
                }
            }
        }
        if layer_origin(layer).and_then(|o| branches.get(o)) == Some(&true) {
            layer["visible"] = Value::Bool(false);
        }
        layer["board"] = board;
        attached += 1;
    });
    attached
}

/// The plugin id and key under which a connector written by FigCraft keeps what the format has no
/// field for: `reversedCaps` (`[start, end]`, which of its triangle caps are reversed) and
/// `fromSide` / `toSide` (the side an end placed on its layer by hand leaves by), and `branch` (it
/// is a mind map's branch, written as its connector because it carries a label).
pub(crate) const CONNECTOR_STASH: (&str, &str) = ("figcraft", "connector");
/// Longest such plugin data read.
const MAX_CONNECTOR_STASH: usize = 1024;

/// What connector record `node` keeps for FigCraft ([`CONNECTOR_STASH`]); an empty object when
/// nothing, or nothing readable.
fn kept_by_figcraft(node: &Kv) -> Value {
    figcraft_stash(node, CONNECTOR_STASH, MAX_CONNECTOR_STASH).unwrap_or_else(|| serde_json::json!({}))
}

/// The object record `node` keeps for FigCraft under plugin id and key `stash`, at most `max`
/// bytes long; `None` when it keeps none, or none readable.
fn figcraft_stash(node: &Kv, stash: (&str, &str), max: usize) -> Option<Value> {
    let entry = node
        .get("pluginData")
        .map(Kv::list)
        .unwrap_or_default()
        .iter()
        .find(|p| p.get("pluginID").and_then(Kv::str) == Some(stash.0) && p.get("key").and_then(Kv::str) == Some(stash.1));
    entry
        .and_then(|p| p.get("value").and_then(Kv::str))
        .filter(|v| v.len() <= max)
        .and_then(|v| serde_json::from_str::<Value>(v).ok())
        .filter(Value::is_object)
}

/// Connector record `node`'s saved control points (`connectorControlPoints`, in its parent's
/// space) on the page through `to_page`: each `{x, y}`, with its run's `axis` `{x, y}` when it has
/// one. A point that isn't finite leaves them all out.
fn control_points(node: &Kv, to_page: Affine) -> Vec<Value> {
    let xy = |v: &Kv| Some((v.get("x").and_then(Kv::f64)?, v.get("y").and_then(Kv::f64)?)).filter(|(x, y)| x.is_finite() && y.is_finite());
    let Some(list) = node.get("connectorControlPoints") else { return Vec::new() };
    let points: Option<Vec<Value>> = list
        .list()
        .iter()
        .take(figcraft_doc::MAX_RUNS)
        .map(|c| {
            let p = to_page * Point::from(xy(c.get("position")?)?);
            let mut out = serde_json::json!({"x": p.x, "y": p.y});
            if let Some(a) = c.get("axis").and_then(xy) {
                let a = to_page * Point::from(a) - to_page * Point::ZERO;
                out["axis"] = serde_json::json!({"x": a.x, "y": a.y});
            }
            Some(out)
        })
        .collect();
    points
        .filter(|p| p.iter().all(|v| v["x"].as_f64().is_some_and(f64::is_finite) && v["y"].as_f64().is_some_and(f64::is_finite)))
        .unwrap_or_default()
}

/// A REST `relativeTransform` (`[[a, c, e], [b, d, f]]`) as an affine; `None` unless finite.
fn rest_affine(rt: &Value) -> Option<Affine> {
    let cell = |r: usize, c: usize| rt.get(r)?.get(c)?.as_f64().filter(|v| v.is_finite());
    Some(Affine::new([cell(0, 0)?, cell(1, 0)?, cell(0, 1)?, cell(1, 1)?, cell(0, 2)?, cell(1, 2)?]))
}

/// `t` as a REST `relativeTransform`.
fn rest_matrix(t: Affine) -> Value {
    let [a, b, c, d, e, f] = t.as_coeffs();
    serde_json::json!([[a, c, e], [b, d, f]])
}

/// A labelled connector the shared mapper drew as a frame holding its line (first), the label's
/// background (if any) and its text, split into the line, in the frame's place and with its
/// name, and a board label beside it that hugs the text on that background (the label's padding
/// follows its font size, as the stand-in pill's does). `None` for anything else, or a label
/// that is hidden or blank, which keeps the frame as it was.
fn split_label(frame: &Value) -> Option<[Value; 2]> {
    let id = frame.get("id")?.as_str()?;
    let (line, rest) = frame.get("children")?.as_array()?.split_first()?;
    let text = rest.iter().find(|c| c["type"] == "TEXT")?;
    let background = rest.iter().find(|c| c["type"] == "RECTANGLE");
    let shown = |v: &Value| v.get("visible").and_then(Value::as_bool) != Some(false);
    let ok = frame["type"] == "FRAME"
        && line["type"] == "VECTOR"
        && line.get("id").and_then(Value::as_str).is_some_and(|l| l.strip_prefix(id).is_some_and(|l| l.starts_with(';')))
        && rest.len() == 1 + usize::from(background.is_some())
        && shown(text)
        && text.get("characters").and_then(Value::as_str).is_some_and(|c| !c.trim().is_empty());
    if !ok {
        return None;
    }
    let frame_t = rest_affine(frame.get("relativeTransform")?)?;
    let opacity = |v: &Value| v.get("opacity").and_then(Value::as_f64).unwrap_or(1.0);
    let size = |v: &Value| Some((v.get("size")?.get("x")?.as_f64()?, v.get("size")?.get("y")?.as_f64()?));
    let mut out_line = line.clone();
    // The connector's own layer: its id goes with the frame's origin, which it takes below.
    out_line["id"] = frame["id"].clone();
    out_line["name"] = frame["name"].clone();
    out_line["relativeTransform"] = rest_matrix(frame_t * rest_affine(line.get("relativeTransform")?)?);
    out_line["opacity"] = serde_json::json!(opacity(frame) * opacity(line));
    out_line["visible"] = serde_json::json!(shown(frame) && shown(line));
    out_line[craft_fig::rest::FIG_SOURCE_FIELD] = frame[craft_fig::rest::FIG_SOURCE_FIELD].clone();

    let font_size = text.get("style").and_then(|s| s.get("fontSize")).and_then(Value::as_f64).filter(|v| v.is_finite() && *v > 0.0);
    let (pad_x, pad_y) = (font_size.unwrap_or(16.0) / 2.0, font_size.unwrap_or(16.0) / 4.0);
    // The label sits where its background (or, without one, its text) was drawn.
    let shown_background = background.filter(|b| shown(b));
    let around = shown_background.unwrap_or(text);
    let (around_w, around_h) = size(around)?;
    let centre = frame_t * rest_affine(around.get("relativeTransform")?)? * Point::new(around_w / 2.0, around_h / 2.0);
    let (w, h) = if shown_background.is_some() { (around_w, around_h) } else { (around_w + 2.0 * pad_x, around_h + 2.0 * pad_y) };
    let mut label_text = text.clone();
    label_text["relativeTransform"] = rest_matrix(Affine::translate((pad_x, pad_y)));
    // Fitted inside its background until the label is laid out with the fonts at hand.
    label_text["size"] = serde_json::json!({"x": (w - 2.0 * pad_x).max(1.0), "y": (h - 2.0 * pad_y).max(1.0)});
    if let Some(style) = label_text.get_mut("style").and_then(Value::as_object_mut) {
        style.insert("textAutoResize".into(), serde_json::json!("WIDTH_AND_HEIGHT"));
        style.insert("textAlignHorizontal".into(), serde_json::json!("CENTER"));
    }
    let fills = shown_background.and_then(|b| b.get("fills").cloned()).unwrap_or_else(|| serde_json::json!([]));
    let radius = background.and_then(|b| b.get("cornerRadius").cloned()).unwrap_or_else(|| serde_json::json!(4.0));
    let label = serde_json::json!({
        "id": format!("{id};boardLabel"),
        "type": "FRAME",
        "name": "Label",
        "relativeTransform": rest_matrix(Affine::translate((centre.x - w / 2.0, centre.y - h / 2.0))),
        "size": {"x": w, "y": h},
        "opacity": opacity(frame),
        "visible": shown(frame),
        "fills": fills,
        "strokes": [],
        "cornerRadius": radius,
        "clipsContent": false,
        "layoutMode": "HORIZONTAL",
        "primaryAxisAlignItems": "CENTER",
        "counterAxisAlignItems": "CENTER",
        "primaryAxisSizingMode": "AUTO",
        "counterAxisSizingMode": "AUTO",
        "paddingTop": pad_y,
        "paddingRight": pad_x,
        "paddingBottom": pad_y,
        "paddingLeft": pad_x,
        "children": [label_text],
        "board": {"type": "label", "connector": out_line["id"].clone()}
    });
    Some([out_line, label])
}

/// Take `n` off the count of warning `what` (`what (×count)`, or `what` once), dropping it at none.
fn uncount(warnings: &mut Vec<String>, what: &str, n: usize) {
    let Some(i) = warnings.iter().position(|w| w.starts_with(what)) else { return };
    let count = warnings[i].strip_prefix(what).and_then(|r| r.trim().strip_prefix("(×")?.strip_suffix(')')?.parse::<usize>().ok()).unwrap_or(1);
    match count.saturating_sub(n) {
        0 => _ = warnings.remove(i),
        1 => warnings[i] = what.to_string(),
        left => warnings[i] = format!("{what} (×{left})"),
    }
}

/// The shared snapshot mapper omits a generated text child whose characters are blank (empty, or
/// only spaces and line breaks). FigCraft still keeps that child on a native shape or sticky, with
/// those characters: they are returned when the body is complete and blank.
fn generated_blank_body(node: &Kv) -> Option<String> {
    let bounds = node.get("derivedImmutableFrameData");
    let version = bounds.and_then(|v| v.get("version")).and_then(Kv::f64);
    if version != Some(1.0) {
        return None;
    }
    let style = template_record(node, "nodeGenerationData", 1)?;
    template_record(node, "derivedImmutableFrameData", 1)?;
    let characters = style.get("textData")?.get("characters").and_then(Kv::str)?;
    // At most as many characters as a text layer the export writes.
    characters.trim().is_empty().then(|| characters.chars().take(1 << 20).collect())
}

/// The generated record of `node`'s `field` (`nodeGenerationData` or `derivedImmutableFrameData`)
/// whose template GUID is `local` (0 the background, 1 the note or label, 2 a sticky's author).
fn template_record<'a, 's>(node: &'a Kv<'s>, field: &str, local: u32) -> Option<&'a Kv<'s>> {
    node.get(field)?.get("overrides")?.list().iter().find(|record| {
        let Some(guids) = record.get("guidPath").and_then(|path| path.get("guids")).map(Kv::list) else { return false };
        if guids.len() != 1 {
            return false;
        }
        let session = guids[0].get("sessionID").and_then(Kv::f64);
        let id = guids[0].get("localID").and_then(Kv::f64);
        session == Some(40_000_000.0) && id == Some(f64::from(local))
    })
}

/// FigJam's 30 `shapeWithTextType` values, each of which [`board_shape`] maps (the `.jam` export
/// writes them back from it).
pub(super) const SHAPE_KINDS: [&str; 30] = [
    "SQUARE",
    "ROUNDED_RECTANGLE",
    "ELLIPSE",
    "DIAMOND",
    "TRIANGLE_UP",
    "TRIANGLE_DOWN",
    "PARALLELOGRAM_RIGHT",
    "PARALLELOGRAM_LEFT",
    "TRAPEZOID",
    "PENTAGON",
    "HEXAGON",
    "OCTAGON",
    "STAR",
    "PLUS",
    "ARROW_LEFT",
    "ARROW_RIGHT",
    "CHEVRON",
    "SPEECH_BUBBLE",
    "ENG_DATABASE",
    "DOCUMENT_SINGLE",
    "PREDEFINED_PROCESS",
    "MANUAL_INPUT",
    "INTERNAL_STORAGE",
    "ENG_QUEUE",
    "ENG_FILE",
    "ENG_FOLDER",
    "SHIELD",
    "DOCUMENT_MULTIPLE",
    "SUMMING_JUNCTION",
    "OR",
];

/// FigJam's `shapeWithTextType` values that have a corresponding FigCraft board outline.
pub(super) fn board_shape(kind: &str) -> Option<BoardShape> {
    Some(match kind {
        "SQUARE" => BoardShape::Rectangle,
        "ROUNDED_RECTANGLE" => BoardShape::RoundedRectangle,
        "ELLIPSE" => BoardShape::Ellipse,
        "DIAMOND" => BoardShape::Diamond,
        "TRIANGLE_UP" => BoardShape::Triangle,
        "TRIANGLE_DOWN" => BoardShape::TriangleDown,
        "PARALLELOGRAM_RIGHT" => BoardShape::ParallelogramRight,
        "PARALLELOGRAM_LEFT" => BoardShape::ParallelogramLeft,
        "TRAPEZOID" => BoardShape::Trapezoid,
        "PENTAGON" => BoardShape::Pentagon,
        "HEXAGON" => BoardShape::Hexagon,
        "OCTAGON" => BoardShape::Octagon,
        "STAR" => BoardShape::Star,
        "PLUS" => BoardShape::Plus,
        "ARROW_LEFT" => BoardShape::ArrowLeft,
        "ARROW_RIGHT" => BoardShape::ArrowRight,
        "CHEVRON" => BoardShape::Chevron,
        "SPEECH_BUBBLE" => BoardShape::SpeechBubble,
        "ENG_DATABASE" => BoardShape::Database,
        "DOCUMENT_SINGLE" => BoardShape::Document,
        "PREDEFINED_PROCESS" => BoardShape::PredefinedProcess,
        "MANUAL_INPUT" => BoardShape::ManualInput,
        "INTERNAL_STORAGE" => BoardShape::InternalStorage,
        "ENG_QUEUE" => BoardShape::Queue,
        "ENG_FILE" => BoardShape::File,
        "ENG_FOLDER" => BoardShape::Folder,
        "SHIELD" => BoardShape::Shield,
        "DOCUMENT_MULTIPLE" => BoardShape::MultipleDocuments,
        "SUMMING_JUNCTION" => BoardShape::SummingJunction,
        "OR" => BoardShape::Or,
        _ => return None,
    })
}

/// REST importer warnings reworded for a `.fig` import (`None`: drop it).
pub(super) fn adapt_warning(w: String) -> Option<String> {
    if w.contains("geometry=paths") {
        return None;
    }
    Some(w.replace("the variables JSON", "the file").replace("the file JSON", "the file"))
}

#[cfg(test)]
mod glass_settings_tests {
    use super::*;
    use figcraft_doc::EffectKind;

    fn guid(local: u64) -> Kv<'static> {
        Kv::Object(vec![("sessionID", Kv::Uint(1)), ("localID", Kv::Uint(local))])
    }

    fn num(x: f64) -> Kv<'static> {
        Kv::Float(x as f32)
    }

    fn glass(fields: Vec<(&'static str, Kv<'static>)>) -> Kv<'static> {
        let mut fields = fields;
        fields.insert(0, ("type", Kv::Enum("GLASS")));
        Kv::Object(fields)
    }

    fn node(local: u64, effect: Kv<'static>) -> Kv<'static> {
        Kv::Object(vec![("guid", guid(local)), ("effects", Kv::Array(vec![effect]))])
    }

    #[test]
    fn a_fig_glass_keeps_its_light_refraction_and_bevel() {
        let notice_glass = || {
            glass(vec![
                ("specularAngle", num(45.0)),
                ("specularIntensity", num(0.6)),
                ("chromaticAberration", num(0.0)),
                ("refractionRadius", num(0.67)),
                ("bevelSize", num(1.0)),
            ])
        };
        // Instance 1:10 of the component holding Mode overrides its copy's glass with Notice's.
        let overridden =
            Kv::Object(vec![("guidPath", Kv::Object(vec![("guids", Kv::Array(vec![guid(3)]))])), ("effects", Kv::Array(vec![notice_glass()]))]);
        let instance = Kv::Object(vec![("guid", guid(10)), ("symbolData", Kv::Object(vec![("symbolOverrides", Kv::Array(vec![overridden]))]))]);
        let msg = Kv::Object(vec![(
            "nodeChanges",
            Kv::Array(vec![
                node(2, notice_glass()),
                instance,
                node(
                    3,
                    glass(vec![
                        ("specularAngle", num(0.0)),
                        ("specularIntensity", num(80.0)),
                        ("chromaticAberration", num(0.5)),
                        ("refractionRadius", num(40.0)),
                        ("bevelSize", num(1.0)),
                    ]),
                ),
            ]),
        )]);
        let mut json = serde_json::json!({"name": "Kit", "document": {"id": "0:0", "type": "DOCUMENT", "children": [
            {"id": "0:1", "type": "CANVAS", "children": [
                {"id": "1:2", "name": "Notice", "type": "FRAME", "relativeTransform": [[1, 0, 0], [0, 1, 0]], "size": {"x": 40, "y": 20},
                 "effects": [{"type": "GLASS", "radius": 80}]},
                {"id": "1:3", "name": "Mode", "type": "FRAME", "relativeTransform": [[1, 0, 0], [0, 1, 0]], "size": {"x": 40, "y": 20},
                 "effects": [{"type": "GLASS", "radius": 8}]},
                {"id": "I9:1;1:3", "name": "Mode copy", "type": "FRAME", "relativeTransform": [[1, 0, 0], [0, 1, 0]], "size": {"x": 40, "y": 20},
                 "effects": [{"type": "GLASS", "radius": 8}]},
                {"id": "I1:10;1:3", "name": "Overridden copy", "type": "FRAME", "relativeTransform": [[1, 0, 0], [0, 1, 0]], "size": {"x": 40, "y": 20},
                 "effects": [{"type": "GLASS", "radius": 80}]}
            ]}
        ]}});
        glass_settings(&msg, &mut json);
        let (doc, _) = crate::rest::import(&json, &crate::rest::no_images).unwrap();
        let pane = |name: &str| {
            let EffectKind::Glass(g) = &doc.nodes().find(|n| n.name == name).unwrap().effects[0].kind else { panic!("{name}") };
            g.sanitized()
        };
        let (notice, mode) = (pane("Notice"), pane("Mode"));
        // The file's light comes from above and to the side; the editor's default points the other way.
        assert!(notice.light_angle > 0.0);
        // A fraction is the bend, a larger radius is how far that bend reaches.
        assert!(notice.refraction < mode.refraction);
        assert!(mode.depth > notice.depth);
        assert!(mode.dispersion > notice.dispersion);
        // 80 is a percent, not an intensity past full.
        assert!(mode.light_intensity < 1.0 && mode.light_intensity > notice.light_intensity);
        assert!(notice.frost > mode.frost);
        // A placed component's expanded copy draws its glass as the component layer does.
        assert_eq!(pane("Mode copy"), mode);
        // A copy whose instance overrides its glass draws the override's.
        assert_eq!(pane("Overridden copy"), notice);
    }
}

#[cfg(test)]
mod variant_binding_tests {
    use super::*;

    fn guid(session: u64, local: u64) -> Kv<'static> {
        Kv::Object(vec![("sessionID", Kv::Uint(session)), ("localID", Kv::Uint(local))])
    }

    /// The `Mode` variant property bound to string variable `510:79129`, as the kit writes it.
    fn mode_binding(local: u64) -> Kv<'static> {
        let alias = Kv::Object(vec![(
            "value",
            Kv::Object(vec![(
                "mapValue",
                Kv::Object(vec![(
                    "values",
                    Kv::Array(vec![Kv::Object(vec![
                        ("key", Kv::Str("Mode".into())),
                        ("value", Kv::Object(vec![("value", Kv::Object(vec![("alias", Kv::Object(vec![("guid", guid(510, 79129))]))]))])),
                    ])]),
                )]),
            )]),
        )]);
        let expr = Kv::Object(vec![("expressionFunction", Kv::Enum("RESOLVE_VARIANT")), ("expressionArguments", Kv::Array(vec![alias]))]);
        let entry = Kv::Object(vec![
            ("variableField", Kv::Enum("VARIANT_PROPERTIES")),
            ("variableData", Kv::Object(vec![("value", Kv::Object(vec![("expressionValue", expr)]))])),
        ]);
        Kv::Object(vec![("guid", guid(1, local)), ("variableConsumptionMap", Kv::Object(vec![("entries", Kv::Array(vec![entry]))]))])
    }

    #[test]
    fn a_fig_mode_variant_stays_bound_to_its_string_variable() {
        let msg = Kv::Object(vec![("nodeChanges", Kv::Array(vec![mode_binding(5)]))]);
        let mut json = serde_json::json!({"name": "Kit", "document": {"id": "0:0", "type": "DOCUMENT", "children": [
            {"id": "0:1", "type": "CANVAS", "children": [
                {"id": "1:2", "name": "Mode=Light", "type": "COMPONENT"},
                {"id": "1:5", "name": "Tab", "type": "INSTANCE", "componentId": "1:2"},
                {"id": "I9:1;1:5", "name": "Tab copy", "type": "INSTANCE", "componentId": "1:2"}
            ]}
        ]}});
        variant_bindings(&msg, &mut json);
        let bound = |id: &str| {
            json["document"]["children"][0]["children"].as_array().unwrap().iter().find(|n| n["id"] == id).unwrap()["boundVariables"]["componentProperties"]["Mode"]["id"].as_str().unwrap().to_string()
        };
        assert_eq!(bound("1:5"), "510:79129");
        assert_eq!(bound("I9:1;1:5"), "510:79129");
        json["meta"] = serde_json::json!({"variableCollections": {"507:29161": {"id": "507:29161", "name": "Color Scheme", "modes": [{"modeId": "404:0", "name": "Light"}, {"modeId": "404:1", "name": "Dark"}], "defaultModeId": "404:0"}},
            "variables": {"510:79129": {"id": "510:79129", "name": "Mode", "variableCollectionId": "507:29161", "resolvedType": "STRING", "valuesByMode": {"404:0": "Light", "404:1": "Dark"}}}});
        let (doc, _) = crate::rest::import(&json, &crate::rest::no_images).unwrap();
        let tab = doc.nodes().find(|n| n.name == "Tab").unwrap();
        assert_eq!(tab.bound.get("componentProperties/Mode").map(String::as_str), Some("510:79129"));
    }
}
