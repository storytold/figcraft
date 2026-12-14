//! Document-level objects: diffing and applying the data that isn't a node (file name, styles,
//! variables, comments, images, dev snapshots, library data…).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use base64::Engine as _;
use figcraft_doc::{BrushShape, Collection, Comment, DevSnapshot, Document, ImageData, MAX_BRUSH_NAME, MAX_BRUSHES, Style, Variable};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::Error;
use crate::change::{Change, DocProp, Entry, Family, Json};

/// An entry of a document-level list that has an id.
trait Keyed: Clone + PartialEq + Serialize + DeserializeOwned {
    type Key: Ord + Clone + Serialize + DeserializeOwned;
    fn key(&self) -> Self::Key;
}

impl Keyed for Style {
    type Key = String;
    fn key(&self) -> String {
        self.id.clone()
    }
}

impl Keyed for Comment {
    type Key = u64;
    fn key(&self) -> u64 {
        self.id
    }
}

impl Keyed for Collection {
    type Key = String;
    fn key(&self) -> String {
        self.id.clone()
    }
}

impl Keyed for Variable {
    type Key = String;
    fn key(&self) -> String {
        self.id.clone()
    }
}

/// How one keyed list of the document syncs.
struct List<T: Keyed> {
    whole: DocProp,
    order: DocProp,
    entry: fn(T::Key) -> Entry,
    get: fn(&Document) -> &Vec<T>,
    get_mut: fn(&mut Document) -> &mut Vec<T>,
    /// The list's slot in an [`Index`].
    index: fn(&mut Index) -> &mut Option<KeyIndex<T::Key>>,
}

/// Where the entries of each keyed list sit, kept while one batch is applied: a batch can put
/// hundreds of thousands of new entries, and finding each one's place by a scan of the growing
/// list would cost the square of that on the thread every session shares.
#[derive(Default)]
pub(crate) struct Index {
    styles: Option<KeyIndex<String>>,
    comments: Option<KeyIndex<u64>>,
    collections: Option<KeyIndex<String>>,
    variables: Option<KeyIndex<String>>,
    /// What each plugin's document data weighs so far in the batch (see [`put_plugin_data`]), so
    /// a batch of many keys isn't weighed again key by key.
    plugin_bytes: BTreeMap<String, usize>,
}

/// The position of the first entry with each key in one list, and the list's length when it was
/// last brought up to date: a list whose length changed since is indexed again.
struct KeyIndex<K> {
    at: BTreeMap<K, usize>,
    len: usize,
}

impl<K: Ord> KeyIndex<K> {
    fn of<T: Keyed<Key = K>>(list: &[T]) -> Self {
        let mut at = BTreeMap::new();
        for (i, e) in list.iter().enumerate() {
            at.entry(e.key()).or_insert(i);
        }
        KeyIndex { at, len: list.len() }
    }

    /// The index in `slot`, built again from `list` unless its length and its place for `key`
    /// still match the list, so a list changed some other way is never trusted.
    fn current<'a, T: Keyed<Key = K>>(slot: &'a mut Option<Self>, list: &[T], key: &K) -> &'a mut Self {
        let stale = |ix: &Self| ix.len != list.len() || ix.at.get(key).is_some_and(|&i| list.get(i).is_none_or(|e| e.key() != *key));
        if slot.as_ref().is_none_or(stale) {
            *slot = Some(KeyIndex::of(list));
        }
        slot.get_or_insert_with(|| KeyIndex::of(list))
    }
}

const STYLES: List<Style> = List {
    whole: DocProp::Styles,
    order: DocProp::StyleOrder,
    entry: Entry::Style,
    get: |d| &d.styles,
    get_mut: |d| &mut d.styles,
    index: |i| &mut i.styles,
};
const COMMENTS: List<Comment> = List {
    whole: DocProp::Comments,
    order: DocProp::CommentOrder,
    entry: Entry::Comment,
    get: |d| &d.comments,
    get_mut: |d| &mut d.comments,
    index: |i| &mut i.comments,
};
const COLLECTIONS: List<Collection> = List {
    whole: DocProp::Collections,
    order: DocProp::CollectionOrder,
    entry: Entry::Collection,
    get: |d| &d.variables.collections,
    get_mut: |d| &mut d.variables.collections,
    index: |i| &mut i.collections,
};
const VARIABLES: List<Variable> = List {
    whole: DocProp::Variables,
    order: DocProp::VariableOrder,
    entry: Entry::Variable,
    get: |d| &d.variables.variables,
    get_mut: |d| &mut d.variables.variables,
    index: |i| &mut i.variables,
};

impl<T: Keyed> List<T> {
    fn diff(&self, a: &Document, b: &Document, out: &mut Vec<Change>) -> Result<(), Error> {
        let (la, lb) = ((self.get)(a), (self.get)(b));
        if la == lb {
            return Ok(());
        }
        let unique = |v: &[T]| {
            let mut seen = BTreeSet::new();
            v.iter().all(|t| seen.insert(t.key()))
        };
        if !unique(la) || !unique(lb) {
            out.push(Change::SetDoc { prop: self.whole, value: Json::of(lb)? });
            return Ok(());
        }
        let old: BTreeMap<T::Key, &T> = la.iter().map(|t| (t.key(), t)).collect();
        let new: BTreeSet<T::Key> = lb.iter().map(T::key).collect();
        for t in lb {
            if old.get(&t.key()).is_none_or(|o| *o != t) {
                out.push(Change::Put { entry: (self.entry)(t.key()), value: Json::of(t)? });
            }
        }
        for t in la {
            if !new.contains(&t.key()) {
                out.push(Change::Remove { entry: (self.entry)(t.key()) });
            }
        }
        // The order the puts and removes leave on `a` (survivors in place, new ones appended).
        let kb: Vec<T::Key> = lb.iter().map(T::key).collect();
        let left: Vec<T::Key> =
            la.iter().map(T::key).filter(|k| new.contains(k)).chain(kb.iter().filter(|k| !old.contains_key(*k)).cloned()).collect();
        if left != kb {
            out.push(Change::SetDoc { prop: self.order, value: Json::of(&kb)? });
        }
        Ok(())
    }

    fn put(&self, doc: &mut Document, key: T::Key, value: &Json, index: &mut Index) -> Result<(), Error> {
        let t: T = value.read("entry")?;
        if t.key() != key {
            return Err(Error::Invalid("an entry's id must match the entry it is put at".into()));
        }
        let list = (self.get_mut)(doc);
        let ix = KeyIndex::current((self.index)(index), list, &key);
        match ix.at.get(&key).copied().and_then(|i| list.get_mut(i)) {
            Some(e) => *e = t,
            None => {
                list.push(t);
                ix.at.insert(key, list.len() - 1);
                ix.len = list.len();
            }
        }
        Ok(())
    }

    fn remove(&self, doc: &mut Document, key: &T::Key, index: &mut Index) {
        let list = (self.get_mut)(doc);
        let slot = (self.index)(index);
        let ix = KeyIndex::current(slot, list, key);
        // An absent entry leaves the list as it is, without a scan of it.
        let Some(at) = ix.at.get(key).copied() else {
            return;
        };
        let before = list.len();
        list.retain(|e| e.key() != *key);
        // One entry gone at `at`: the index is kept current by shifting the entries after it down,
        // so the next removal in the batch need not index the list again. Duplicates of the key
        // (more than one entry gone) leave it to be rebuilt.
        if list.len() + 1 == before {
            ix.at.remove(key);
            for i in ix.at.values_mut() {
                if *i > at {
                    *i -= 1;
                }
            }
            ix.len = list.len();
        } else {
            *slot = None;
        }
    }

    /// Entries in `keys` order first, the rest after in their current order.
    fn reorder(&self, doc: &mut Document, value: &Json, index: &mut Index) -> Result<(), Error> {
        *(self.index)(index) = None;
        let keys: Vec<T::Key> = value.read("order")?;
        let list = (self.get_mut)(doc);
        let mut slots: Vec<Option<T>> = std::mem::take(list).into_iter().map(Some).collect();
        let mut at: BTreeMap<T::Key, std::collections::VecDeque<usize>> = BTreeMap::new();
        for (i, e) in slots.iter().enumerate() {
            if let Some(e) = e {
                at.entry(e.key()).or_default().push_back(i);
            }
        }
        for k in keys {
            let Some(idx) = at.get_mut(&k) else { continue };
            let Some(i) = idx.pop_front() else { continue };
            if let Some(e) = slots.get_mut(i).and_then(Option::take) {
                list.push(e);
            }
        }
        list.extend(slots.into_iter().flatten());
        Ok(())
    }

    fn set_whole(&self, doc: &mut Document, value: &Json, index: &mut Index) -> Result<(), Error> {
        *(self.index)(index) = None;
        *(self.get_mut)(doc) = value.read("list")?;
        Ok(())
    }
}

/// An image as it travels in a change.
#[derive(Serialize, Deserialize)]
struct ImageValue {
    width: u32,
    height: u32,
    /// The encoded file (PNG, JPEG…), base64.
    bytes: String,
}

/// Largest image side: JPEG and GIF size fields are 16-bit; PNG can claim more, but no
/// image this app realistically opens reaches it — an entry claiming a bigger side is
/// refused rather than trusted. Zero is allowed: the format crate stores 0×0 for bytes it
/// couldn't probe (`image_data`).
pub(crate) const MAX_IMAGE_SIDE: u32 = 65_535;

/// Lowercase sha256 hex, the same form `figcraft_format::image_hash` produces.
fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// The image an entry puts under `key`, which now holds `held`: [`image_of`], and a key that
/// already holds an image can't be given other bytes. A key always names the same bytes
/// (producers key images by their bytes; the REST importer's placeholder keys always hold the
/// same grey picture), so nobody can swap the picture under a key someone else added.
fn image_for(held: Option<&ImageData>, key: &str, value: &Json) -> Result<ImageData, Error> {
    let img = image_of(key, value)?;
    if held.is_some_and(|old| old.bytes() != img.bytes()) {
        return Err(Error::Invalid(format!("image: {key} already holds other bytes")));
    }
    Ok(img)
}

/// The JSON value an image entry carries: its size and its encoded bytes in base64.
fn image_json(img: &ImageData) -> Result<Json, Error> {
    let bytes = img.bytes().ok_or_else(|| Error::Invalid("image bytes unavailable".into()))?;
    Json::of(&ImageValue { width: img.width, height: img.height, bytes: base64::engine::general_purpose::STANDARD.encode(bytes.as_slice()) })
}

/// The image a change carries, validated as a collaborator's claim (an invalid entry
/// rejects its batch, leaving every replica's store clean): a key that can name an archive
/// member ([`ImageData::is_valid_key`]: a saved file writes it as `images/<key>`), dimensions within
/// [`MAX_IMAGE_SIDE`], decoded bytes within [`ImageData::MAX_BYTES`] (what the importers read;
/// the encoded length is capped before decoding so hostile text can't force a large
/// allocation), and a key that claims a content hash ([`ImageData::claims_content_hash`]) must
/// be exactly the lowercase sha256 of these bytes, the form `figcraft_format::image_hash`
/// writes — a poisoned content-addressed store would show the wrong image everywhere at once
/// (#1086). Other keys (the svg importer's FNV-128 keys, the REST importer's placeholders)
/// claim no content address, so only the name and size rules apply to them.
fn image_of(key: &str, value: &Json) -> Result<ImageData, Error> {
    image_within(key, value, ImageData::MAX_BYTES)
}

/// Validate raw image bytes and dimensions under the same security rules as [`image_of`] (#1086).
pub(crate) fn validate_image_raw_within(key: &str, width: u32, height: u32, bytes: Vec<u8>, max_bytes: u64) -> Result<ImageData, Error> {
    if !ImageData::is_valid_key(key) {
        return Err(Error::Invalid(format!("image: {key:?} can't name an image (1–128 letters, digits, - or _)")));
    }
    if width > MAX_IMAGE_SIDE || height > MAX_IMAGE_SIDE {
        return Err(Error::Invalid(format!("image: {width}×{height} passes the {MAX_IMAGE_SIDE} a side may be")));
    }
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > max_bytes {
        return Err(Error::Invalid(format!("image: {} bytes pass the {max_bytes} an image may be", bytes.len())));
    }
    if ImageData::claims_content_hash(key) && key != sha256_hex(&bytes) {
        return Err(Error::Invalid(format!("image: the bytes aren't what their key {key} hashes to")));
    }
    Ok(ImageData::new(Arc::new(bytes), width, height))
}

/// Whether `bytes` are what `key` names: a content-hash key ([`ImageData::claims_content_hash`])
/// that is exactly their lowercase sha256 (what a cache of images by content hash may keep).
pub fn hashes_to(key: &str, bytes: &[u8]) -> bool {
    ImageData::claims_content_hash(key) && key == sha256_hex(bytes)
}

/// The content-addressed images `changes` put, with their bytes, each checked as a change applying
/// would check it (so they hash to their keys); the rest are skipped.
pub fn put_images(changes: &[Change]) -> Vec<(String, Arc<Vec<u8>>)> {
    changes
        .iter()
        .filter_map(|c| match c {
            Change::Put { entry: Entry::Image(key), value } if ImageData::claims_content_hash(key) => {
                image_of(key, value).ok().and_then(|img| img.bytes()).map(|b| (key.clone(), b))
            }
            _ => None,
        })
        .collect()
}

/// The content-addressed images of `doc` whose bytes hash to their keys, with those bytes.
pub fn hashed_images(doc: &Document) -> Vec<(String, Arc<Vec<u8>>)> {
    doc.images.iter().filter_map(|(key, img)| img.bytes().filter(|b| hashes_to(key, b)).map(|b| (key.clone(), b))).collect()
}

/// Validate base64-encoded image bytes and dimensions under [`ImageData::MAX_BYTES`].
pub(crate) fn validate_image_base64(key: &str, width: u32, height: u32, encoded: &str) -> Result<ImageData, Error> {
    validate_image_base64_within(key, width, height, encoded, ImageData::MAX_BYTES)
}

fn validate_image_base64_within(key: &str, width: u32, height: u32, encoded: &str, max_bytes: u64) -> Result<ImageData, Error> {
    if !ImageData::is_valid_key(key) {
        return Err(Error::Invalid(format!("image: {key:?} can't name an image (1–128 letters, digits, - or _)")));
    }
    if width > MAX_IMAGE_SIDE || height > MAX_IMAGE_SIDE {
        return Err(Error::Invalid(format!("image: {width}×{height} passes the {MAX_IMAGE_SIDE} a side may be")));
    }
    let max_encoded = (max_bytes / 3).saturating_mul(4).saturating_add(4);
    if u64::try_from(encoded.len()).unwrap_or(u64::MAX) > max_encoded {
        return Err(Error::Invalid(format!("image: base64 text longer than {max_encoded} bytes for {max_bytes} of bytes")));
    }
    let bytes = base64::engine::general_purpose::STANDARD.decode(encoded.as_bytes()).map_err(|e| Error::Invalid(format!("image: {e}")))?;
    validate_image_raw_within(key, width, height, bytes, max_bytes)
}

/// Clamp oversized review settings in place (matches [`clamp_snapshot_design_review`]).
pub(crate) fn clamp_design_review_config(config: &mut figcraft_doc::DesignReview) -> bool {
    if config.over_limits().is_empty() {
        return false;
    }
    config.radii.truncate(figcraft_doc::MAX_RADII);
    config.brand.truncate(figcraft_doc::MAX_BRAND_COLORS);
    config.disabled.truncate(figcraft_doc::MAX_DISABLED);
    true
}

/// [`image_of`] with `max_bytes` for the decoded size.
pub(crate) fn image_within(key: &str, value: &Json, max_bytes: u64) -> Result<ImageData, Error> {
    if !ImageData::is_valid_key(key) {
        return Err(Error::Invalid(format!("image: {key:?} can't name an image (1–128 letters, digits, - or _)")));
    }
    let v: ImageValue = value.read("image")?;
    validate_image_base64_within(key, v.width, v.height, &v.bytes, max_bytes)
}

macro_rules! doc_scalars {
    ($($variant:ident => $field:ident),* $(,)?) => {
        fn diff_scalars(a: &Document, b: &Document, out: &mut Vec<Change>) -> Result<(), Error> {
            $(if a.$field != b.$field {
                out.push(Change::SetDoc { prop: DocProp::$variant, value: Json::of(&b.$field)? });
            })*
            Ok(())
        }

        /// A scalar document property's value; `None` for list properties.
        fn get_scalar(doc: &Document, prop: DocProp) -> Result<Option<Json>, Error> {
            match prop {
                $(DocProp::$variant => Json::of(&doc.$field).map(Some),)*
                _ => Ok(None),
            }
        }

        /// Write a scalar document property; false for list properties.
        fn set_scalar(doc: &mut Document, prop: DocProp, value: &Json) -> Result<bool, Error> {
            match prop {
                $(DocProp::$variant => doc.$field = value.read(stringify!($field))?,)*
                _ => return Ok(false),
            }
            Ok(true)
        }
    };
}

doc_scalars! {
    Name => name,
    CurrentPage => current_page,
    DocumentColors => document_colors,
    ColorProfile => color_profile,
    ImagePresets => image_presets,
    AnnotationCategories => annotation_categories,
    Libraries => libraries,
    Kind => kind,
    Timer => timer,
    Vote => vote,
    VoteHistory => vote_history,
    DesignReview => design_review,
}

/// The key a saved brush's value carries when the put adds a brush rather than replacing one
/// ([`Entry::Brush`]).
const NEW_BRUSH: &str = "new";

/// Saved brushes, by name: changed and added ones are put (new ones in list order), missing ones
/// removed. Each syncs on its own, so two people saving different brushes both keep theirs. A brush
/// the edit adds says so ([`NEW_BRUSH`]), so it can't replace one of that name saved meanwhile.
fn diff_brushes(a: &[BrushShape], b: &[BrushShape], out: &mut Vec<Change>) -> Result<(), Error> {
    for x in a {
        if !b.iter().any(|y| y.name == x.name) {
            out.push(Change::Remove { entry: Entry::Brush(x.name.clone()) });
        }
    }
    for y in b {
        let was = a.iter().find(|x| x.name == y.name);
        if was != Some(y) {
            let mut value = Json::of(y)?;
            if let (None, serde_json::Value::Object(o)) = (was, &mut value.0) {
                o.insert(NEW_BRUSH.into(), serde_json::Value::Bool(true));
            }
            out.push(Change::Put { entry: Entry::Brush(y.name.clone()), value });
        }
    }
    Ok(())
}

/// Why a live edit (`changes`, to `doc`) can't save the brushes it saves, if it can't: it adds
/// a brush under a name `doc` has saved already (someone saved one of that name meanwhile, and
/// saving never replaces a brush unasked), or a brush past the limits [`put_brush`] keeps (someone
/// took the last place meanwhile). The edit's brush changes are tried in order on a copy of the
/// list, so the edit is refused whole, naming the brush, before any of it is kept: a shared
/// branch, which applies leniently, would otherwise drop the brush without a word. Checked where a
/// peer's edit is admitted (to the document or a shared branch), not when changes apply, so
/// merges, replays and catch-ups that bring the same name in still apply.
pub(crate) fn brush_refusal(doc: &Document, changes: &[Change]) -> Option<String> {
    let is_brush = |c: &Change| matches!(c, Change::Put { entry: Entry::Brush(_), .. } | Change::Remove { entry: Entry::Brush(_) });
    if !changes.iter().any(is_brush) {
        return None;
    }
    let mut brushes = doc.brushes.clone();
    for c in changes {
        match c {
            Change::Put { entry: Entry::Brush(name), value } => {
                if value.0.get(NEW_BRUSH) == Some(&serde_json::Value::Bool(true)) && brushes.iter().any(|x| x.name == *name) {
                    return Some(format!("brush: a brush named {name:?} was saved meanwhile; save this one under another name"));
                }
                if let Err(e) = put_brush(&mut brushes, name, value) {
                    return Some(match e {
                        Error::Invalid(why) => format!("{why} ({name:?} isn't saved)"),
                        other => other.to_string(),
                    });
                }
            }
            Change::Remove { entry: Entry::Brush(name) } => brushes.retain(|x| x.name != *name),
            _ => {}
        }
    }
    None
}

/// Put saved brush `name` (a peer's claim) into `brushes`: replaced where it is, or added at the
/// end within the limits `stroke.saveBrush` keeps.
fn put_brush(brushes: &mut Vec<BrushShape>, name: &str, value: &Json) -> Result<(), Error> {
    let shape: BrushShape = value.read("brush")?;
    if shape.name != name {
        return Err(Error::Invalid(format!("brush: {:?} is put under the name {name:?}", shape.name)));
    }
    if name.trim().is_empty() || name.chars().count() > MAX_BRUSH_NAME {
        return Err(Error::Invalid(format!("brush: a name has 1–{MAX_BRUSH_NAME} characters")));
    }
    if let Some(x) = brushes.iter_mut().find(|x| x.name == name) {
        *x = shape;
    } else if brushes.len() >= MAX_BRUSHES {
        return Err(Error::Invalid(format!("brush: a file keeps at most {MAX_BRUSHES} brushes")));
    } else {
        brushes.push(shape);
    }
    Ok(())
}

/// Keyed maps (no order): changed and added entries are put, missing ones removed.
fn diff_map<K: Ord + Clone, V>(
    a: &BTreeMap<K, V>,
    b: &BTreeMap<K, V>,
    same: impl Fn(&V, &V) -> bool,
    entry: impl Fn(&K) -> Entry,
    json: impl Fn(&V) -> Result<Json, Error>,
    out: &mut Vec<Change>,
) -> Result<(), Error> {
    for (k, v) in b {
        if a.get(k).is_none_or(|o| !same(o, v)) {
            out.push(Change::Put { entry: entry(k), value: json(v)? });
        }
    }
    for k in a.keys() {
        if !b.contains_key(k) {
            out.push(Change::Remove { entry: entry(k) });
        }
    }
    Ok(())
}

/// The document-level changes that turn `a` into `b`.
pub(crate) fn diff(a: &Document, b: &Document, out: &mut Vec<Change>) -> Result<(), Error> {
    diff_scalars(a, b, out)?;
    // A page newly chosen to open the file on (`opening`) that already is the current page still
    // writes it, in the same batch: otherwise a different choice made at once would stay on the
    // server even when this one arrives last.
    let opening = |d: &Document, p| matches!(d.node(p).map(|n| &n.kind), Some(figcraft_doc::NodeKind::Page { opening: true, .. }));
    if let Some(p) = b.current_page.filter(|p| a.current_page == Some(*p) && opening(b, *p) && !opening(a, *p)) {
        out.push(Change::SetDoc { prop: DocProp::CurrentPage, value: Json::of(&Some(p))? });
    }
    STYLES.diff(a, b, out)?;
    COMMENTS.diff(a, b, out)?;
    COLLECTIONS.diff(a, b, out)?;
    VARIABLES.diff(a, b, out)?;
    diff_map(&a.dev_snapshots, &b.dev_snapshots, |x, y| Arc::ptr_eq(x, y) || x == y, |k| Entry::DevSnapshot(*k), Json::of, out)?;
    diff_map(&a.images, &b.images, |x, y| x == y, |k| Entry::Image(k.clone()), image_json, out)?;
    diff_map(&a.votes, &b.votes, |x, y| x == y, |k| Entry::Ballot(k.clone()), Json::of, out)?;
    // A timeline belongs to one page: two people setting up different pages both keep their edit.
    diff_map(&a.timelines, &b.timelines, |x, y| x == y, |k| Entry::Timeline(*k), Json::of, out)?;
    diff_brushes(&a.brushes, &b.brushes, out)?;
    // Plugin data syncs key by key: two people's writes to different keys both stay.
    let empty = BTreeMap::new();
    for id in a.plugin_data.keys().chain(b.plugin_data.keys().filter(|k| !a.plugin_data.contains_key(*k))) {
        let (da, db) = (a.plugin_data.get(id).unwrap_or(&empty), b.plugin_data.get(id).unwrap_or(&empty));
        if da == db {
            continue;
        }
        let entry = |k: &String| Entry::PluginData(id.clone(), k.clone());
        out.extend(da.keys().filter(|k| !db.contains_key(*k)).map(|k| Change::Remove { entry: entry(k) }));
        // Writes that shrink the plugin's data go first: each step of the batch then stays within
        // the limit the end state keeps, which a peer checks change by change.
        let mut puts: Vec<(&String, &String)> = db.iter().filter(|(k, v)| da.get(*k) != Some(*v)).collect();
        puts.sort_by_key(|(k, v)| v.len() as i64 - da.get(*k).map_or(-(k.len() as i64), |o| o.len() as i64));
        for (k, v) in puts {
            out.push(Change::Put { entry: entry(k), value: Json::of(v)? });
        }
    }
    Ok(())
}

/// Put plugin `id`'s `key` = `value` (a peer's claim): within the limits `document.setPluginData`
/// keeps, with the plugin's running weight in `index`.
fn put_plugin_data(doc: &mut Document, id: &str, key: &str, value: &Json, index: &mut Index) -> Result<(), Error> {
    use figcraft_doc::plugin_store::{MAX_PLUGIN_STORES, entry_refusal, over_store, store_bytes};
    let v: String = value.read("plugin data")?;
    let data = doc.plugin_data.get(id);
    let refusal = entry_refusal(id, key, &v)
        .or_else(|| (data.is_none() && doc.plugin_data.len() >= MAX_PLUGIN_STORES).then(|| format!("at most {MAX_PLUGIN_STORES} plugins")));
    if let Some(why) = refusal {
        return Err(Error::Invalid(format!("plugin data: {why}")));
    }
    let bytes = index.plugin_bytes.entry(id.to_string()).or_insert_with(|| data.map_or(0, store_bytes));
    let old = data.and_then(|d| d.get(key)).map_or(0, |o| key.len() + o.len());
    let new = bytes.saturating_sub(old).saturating_add(key.len() + v.len());
    if let Some(why) = over_store(new) {
        return Err(Error::Invalid(format!("plugin data: {why}")));
    }
    *bytes = new;
    doc.plugin_data.entry(id.to_string()).or_default().insert(key.to_string(), v);
    Ok(())
}

/// Remove plugin `id`'s `key` (a plugin left without keys goes), keeping its weight in `index`.
fn remove_plugin_data(doc: &mut Document, id: &str, key: &str, index: &mut Index) {
    let Some(data) = doc.plugin_data.get_mut(id) else { return };
    if let Some(old) = data.remove(key)
        && let Some(bytes) = index.plugin_bytes.get_mut(id)
    {
        *bytes = bytes.saturating_sub(key.len() + old.len());
    }
    if data.is_empty() {
        doc.plugin_data.remove(id);
    }
}

/// [`apply_indexed`] for one change on its own.
#[cfg(test)]
pub(crate) fn apply(doc: &mut Document, change: &Change) -> Result<bool, Error> {
    apply_indexed(doc, change, &mut Index::default())
}

/// Clamp the review settings a snapshot carries to the limits this build keeps, in place, and say
/// whether it changed them: an older or looser snapshot may hold longer radii, brand or disabled
/// lists, and the file opens with what fits — the preset, grid and the rest of each list exactly
/// as saved. An ordinary edit is refused instead (`apply_indexed`), and a peer that can't read the
/// settings at all gets them left out of what the server sends
/// (`Change::without_design_review`).
pub(crate) fn clamp_snapshot_design_review(changes: &mut Vec<Change>) -> bool {
    let mut clamped_any = false;
    for c in changes {
        if let Change::SetDoc { prop: DocProp::DesignReview, value } = c
            && let Ok(mut clamped) = value.read::<figcraft_doc::DesignReview>("design review")
            && clamp_design_review_config(&mut clamped)
            && let Ok(v) = Json::of(&clamped)
        {
            *value = v;
            clamped_any = true;
        }
    }
    clamped_any
}

/// Apply a document-level change, with the keyed lists' positions kept in `index` between the
/// changes of one batch. Returns whether it can change which pages are listed (the library store
/// page is never listed).
pub(crate) fn apply_indexed(doc: &mut Document, change: &Change, index: &mut Index) -> Result<bool, Error> {
    match change {
        Change::SetDoc { prop, value } => {
            // A peer's review settings stay inside the limits `design.configure` enforces, so an
            // edit cannot smuggle in tens of thousands of radii, accents or rule ids for every
            // check to scan. An oversized value arrives only in an old snapshot, and the snapshot
            // path clamps it (`clamp_snapshot_design_review`).
            if *prop == DocProp::DesignReview {
                let config: figcraft_doc::DesignReview = value.read("design review")?;
                if let Some((what, have, max)) = config.over_limits().first() {
                    return Err(Error::Invalid(format!("design review: {have} {what} pass the {max} limit `design.configure` keeps")));
                }
            }
            if set_scalar(doc, *prop, value)? {
                return Ok(*prop == DocProp::Libraries);
            }
            match prop {
                DocProp::Styles => STYLES.set_whole(doc, value, index),
                DocProp::StyleOrder => STYLES.reorder(doc, value, index),
                DocProp::Comments => COMMENTS.set_whole(doc, value, index),
                DocProp::CommentOrder => COMMENTS.reorder(doc, value, index),
                DocProp::Collections => COLLECTIONS.set_whole(doc, value, index),
                DocProp::CollectionOrder => COLLECTIONS.reorder(doc, value, index),
                DocProp::Variables => VARIABLES.set_whole(doc, value, index),
                DocProp::VariableOrder => VARIABLES.reorder(doc, value, index),
                _ => Err(Error::Invalid(format!("{prop:?} is not a list"))),
            }?;
        }
        Change::Put { entry, value } => match entry {
            Entry::Style(k) => STYLES.put(doc, k.clone(), value, index)?,
            Entry::Comment(k) => COMMENTS.put(doc, *k, value, index)?,
            Entry::Collection(k) => COLLECTIONS.put(doc, k.clone(), value, index)?,
            Entry::Variable(k) => VARIABLES.put(doc, k.clone(), value, index)?,
            Entry::DevSnapshot(k) => {
                let snap: DevSnapshot = value.read("dev snapshot")?;
                doc.dev_snapshots.insert(*k, Arc::new(snap));
            }
            Entry::Image(k) => {
                let img = image_for(doc.images.get(k), k, value)?;
                doc.images.insert(k.clone(), img);
            }
            Entry::Ballot(k) => {
                doc.votes.insert(k.clone(), value.read("ballot")?);
            }
            Entry::Timeline(k) => {
                // `TimelineSettings` clamps on read (duration and fps), so an edit-capable peer
                // cannot hand the ruler a duration it would loop to forever.
                doc.timelines.insert(*k, value.read("timeline settings")?);
            }
            Entry::PluginData(id, k) => put_plugin_data(doc, id, k, value, index)?,
            Entry::Brush(k) => put_brush(&mut doc.brushes, k, value)?,
        },
        Change::Remove { entry } => match entry {
            Entry::Style(k) => STYLES.remove(doc, k, index),
            Entry::Comment(k) => COMMENTS.remove(doc, k, index),
            Entry::Collection(k) => COLLECTIONS.remove(doc, k, index),
            Entry::Variable(k) => VARIABLES.remove(doc, k, index),
            Entry::DevSnapshot(k) => {
                doc.dev_snapshots.remove(k);
            }
            Entry::Image(k) => {
                // Nothing to remove: no need to look through the document for what shows it.
                if !doc.images.contains_key(k) {
                    return Ok(false);
                }
                // An image a layer or style shows stays: removing it would let other bytes go
                // under its key, swapping the picture that layer shows ([`image_for`]).
                if figcraft_doc::used_images(doc).contains(k) {
                    return Err(Error::Invalid(format!("image: {k} is still in use")));
                }
                doc.images.remove(k);
            }
            Entry::Ballot(k) => {
                doc.votes.remove(k);
            }
            Entry::Timeline(k) => {
                doc.timelines.remove(k);
            }
            Entry::PluginData(id, k) => remove_plugin_data(doc, id, k, index),
            Entry::Brush(k) => doc.brushes.retain(|x| x.name != *k),
        },
        _ => return Err(Error::Invalid("not a document-level change".into())),
    }
    Ok(false)
}

/// Document-level property `prop` of `doc` (lists whole; orders as the ids in order).
pub(crate) fn get(doc: &Document, prop: DocProp) -> Result<Json, Error> {
    if let Some(v) = get_scalar(doc, prop)? {
        return Ok(v);
    }
    fn order<T: Keyed>(list: &[T]) -> Result<Json, Error> {
        Json::of(&list.iter().map(T::key).collect::<Vec<_>>())
    }
    match prop {
        DocProp::Styles => Json::of(&doc.styles),
        DocProp::StyleOrder => order(&doc.styles),
        DocProp::Comments => Json::of(&doc.comments),
        DocProp::CommentOrder => order(&doc.comments),
        DocProp::Collections => Json::of(&doc.variables.collections),
        DocProp::CollectionOrder => order(&doc.variables.collections),
        DocProp::Variables => Json::of(&doc.variables.variables),
        DocProp::VariableOrder => order(&doc.variables.variables),
        _ => Err(Error::Invalid(format!("{prop:?} has no value"))),
    }
}

/// Document-level entry `entry` of `doc` (`None`: there is none).
pub(crate) fn entry_value(doc: &Document, entry: &Entry) -> Result<Option<Json>, Error> {
    let value = match entry {
        Entry::Style(k) => doc.styles.iter().find(|s| s.id == *k).map(Json::of),
        Entry::Comment(k) => doc.comments.iter().find(|c| c.id == *k).map(Json::of),
        Entry::Collection(k) => doc.variables.collections.iter().find(|c| c.id == *k).map(Json::of),
        Entry::Variable(k) => doc.variables.variables.iter().find(|v| v.id == *k).map(Json::of),
        Entry::DevSnapshot(k) => doc.dev_snapshots.get(k).map(|s| Json::of(s.as_ref())),
        Entry::Image(k) => doc.images.get(k).map(image_json),
        Entry::Ballot(k) => doc.votes.get(k).map(Json::of),
        Entry::Timeline(k) => doc.timelines.get(k).map(Json::of),
        Entry::PluginData(id, k) => doc.plugin_data.get(id).and_then(|d| d.get(k)).map(Json::of),
        Entry::Brush(k) => doc.brushes.iter().find(|x| x.name == *k).map(Json::of),
    };
    value.transpose()
}

/// Whether `doc` has entry `entry`.
pub(crate) fn has(doc: &Document, entry: &Entry) -> bool {
    match entry {
        Entry::Style(k) => doc.styles.iter().any(|s| s.id == *k),
        Entry::Comment(k) => doc.comments.iter().any(|c| c.id == *k),
        Entry::Collection(k) => doc.variables.collections.iter().any(|c| c.id == *k),
        Entry::Variable(k) => doc.variables.variables.iter().any(|v| v.id == *k),
        Entry::DevSnapshot(k) => doc.dev_snapshots.contains_key(k),
        Entry::Image(k) => doc.images.contains_key(k),
        Entry::Ballot(k) => doc.votes.contains_key(k),
        Entry::Timeline(k) => doc.timelines.contains_key(k),
        Entry::PluginData(id, k) => doc.plugin_data.get(id).is_some_and(|d| d.contains_key(k)),
        Entry::Brush(k) => doc.brushes.iter().any(|x| x.name == *k),
    }
}

/// The entries of list `family` in `doc`.
pub(crate) fn entries(doc: &Document, family: Family) -> Vec<Entry> {
    fn keys<T: Keyed>(list: &List<T>, doc: &Document) -> Vec<Entry> {
        (list.get)(doc).iter().map(|t| (list.entry)(t.key())).collect()
    }
    match family {
        Family::Styles => keys(&STYLES, doc),
        Family::Comments => keys(&COMMENTS, doc),
        Family::Collections => keys(&COLLECTIONS, doc),
        Family::Variables => keys(&VARIABLES, doc),
    }
}

/// The current value of what `change` writes, as a change (for a rejected batch's fixes): the
/// property or entry as it is now, or the entry's removal. List properties revert whole.
pub(crate) fn current(doc: &Document, change: &Change) -> Result<Option<Change>, Error> {
    match change {
        Change::SetDoc { prop, .. } => {
            // An order reverts as the whole list (the entries may have changed too).
            let prop = match prop.list() {
                Some(Ok(_)) | None => *prop,
                Some(Err(l)) => match l {
                    Family::Styles => DocProp::Styles,
                    Family::Comments => DocProp::Comments,
                    Family::Collections => DocProp::Collections,
                    Family::Variables => DocProp::Variables,
                },
            };
            Ok(Some(Change::SetDoc { prop, value: get(doc, prop)? }))
        }
        Change::Put { entry, .. } | Change::Remove { entry } => {
            Ok(crate::change::Target::Entry(entry.clone()).write(entry_value(doc, entry)?.as_ref()))
        }
        _ => Ok(None),
    }
}
