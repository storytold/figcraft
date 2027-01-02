//! Shared styles and variables.

use crate::anim::motion::ClipStyle;
use crate::props::{Effect, LayoutGrid};
use crate::text::{ParagraphStyle, TextStyle};
use figcraft_color::{Color, Paint};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub type StyleId = String;
pub type VariableId = String;
pub type CollectionId = String;
pub type ModeId = String;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum StyleKind {
    Paint {
        paints: Vec<Paint>,
    },
    Text {
        style: TextStyle,
        /// What the style sets at the paragraph and layer level (#1829); boxed to keep the enum
        /// small.
        #[serde(default, skip_serializing_if = "crate::node::is_default")]
        paragraph: Box<ParagraphStyle>,
    },
    Effect {
        effects: Vec<Effect>,
    },
    Grid {
        grids: Vec<LayoutGrid>,
    },
    /// A Motion clip's kind, timing and easing; clips link to it by their own `style`.
    Animation {
        animation: ClipStyle,
    },
}

impl StyleKind {
    pub fn type_name(&self) -> &'static str {
        match self {
            StyleKind::Paint { .. } => "paint",
            StyleKind::Text { .. } => "text",
            StyleKind::Effect { .. } => "effect",
            StyleKind::Grid { .. } => "grid",
            StyleKind::Animation { .. } => "animation",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Style {
    pub id: StyleId,
    /// Slash-separated name: "Brand/Primary".
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(flatten)]
    pub kind: StyleKind,
    /// Variables bound to fields of the value, by the keys a layer's bindings use
    /// (`fills/0/color`, `effects/0/radius`, `layoutGrids/0/size`, a text style's `fontSize`…).
    /// A layer using the style sees them resolved in its own modes; `kind` holds them resolved in
    /// the default modes.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub bound: BTreeMap<String, VariableId>,
}

/// A node's links to shared styles.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct StyleRefs {
    pub fill: Option<StyleId>,
    pub stroke: Option<StyleId>,
    pub effect: Option<StyleId>,
    pub grid: Option<StyleId>,
    pub text: Option<StyleId>,
}

impl StyleRefs {
    pub fn is_empty(&self) -> bool {
        *self == StyleRefs::default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VariableType {
    Color,
    Number,
    String,
    Boolean,
    /// An animation curve, for an interaction's easing (FigCraft's own: other formats have none).
    Easing,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "camelCase")]
pub enum VariableValue {
    Color(Color),
    Number(f64),
    String(String),
    Boolean(bool),
    Easing(crate::proto::Easing),
    Alias(VariableId),
    /// The referenced colour with its alpha channel replaced (a "50% variant"). Replace rather
    /// than scale: applying it twice is the same value (stable under editing the opacity or the
    /// chain it reads), and "at 50%" reads as the design ask.
    ColorAlpha {
        variable: VariableId,
        opacity: f32,
    },
    /// A linear blend of two colour operands at `t` (0 = `from`, 1 = `to`). The space is the stored
    /// one — non-premultiplied components in the document's colour profile, alpha blended like the
    /// channels — deliberately not perceptual: the values a hex panel can show blend exactly, and
    /// 8-bit rounding stays where it already was (display and export) rather than being done twice.
    /// The trade-off: converting the profile keeps the ends exact but moves the colours in between.
    ColorMix {
        from: ColorOperand,
        to: ColorOperand,
        t: f32,
    },
    /// A binary arithmetic operation (`+`, `-`, `×`, `÷`) over two number operands, evaluated when
    /// read so it follows its operands across modes, aliases and other calculations.
    NumberCalc {
        op: NumberCalcOp,
        left: NumberOperand,
        right: NumberOperand,
    },
}

/// Arithmetic operation of a [`VariableValue::NumberCalc`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NumberCalcOp {
    Add,
    Sub,
    Mul,
    Div,
}

impl NumberCalcOp {
    /// Wire identifier used by `variable.create` and `variable.set`.
    pub fn id(self) -> &'static str {
        match self {
            NumberCalcOp::Add => "add",
            NumberCalcOp::Sub => "sub",
            NumberCalcOp::Mul => "mul",
            NumberCalcOp::Div => "div",
        }
    }

    /// Operator symbol shown in formulas (`{radius/control} + 4`, `{space/base} × 2`).
    pub fn symbol(self) -> &'static str {
        match self {
            NumberCalcOp::Add => "+",
            NumberCalcOp::Sub => "-",
            NumberCalcOp::Mul => "×",
            NumberCalcOp::Div => "÷",
        }
    }

    /// Parse an operator name or symbol (`add`/`+`, `sub`/`subtract`/`-`/`−`, `mul`/`multiply`/`*`/`×`,
    /// `div`/`divide`/`/`/`÷`).
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "add" | "+" => Some(NumberCalcOp::Add),
            "sub" | "subtract" | "-" | "−" => Some(NumberCalcOp::Sub),
            "mul" | "multiply" | "*" | "×" => Some(NumberCalcOp::Mul),
            "div" | "divide" | "/" | "÷" => Some(NumberCalcOp::Div),
            _ => None,
        }
    }

    /// Apply the operation to two finite numbers; `None` on non-finite inputs, division by zero, or
    /// overflow. `-0.0` is normalised to `0.0`.
    pub fn eval(self, a: f64, b: f64) -> Option<f64> {
        if !a.is_finite() || !b.is_finite() {
            return None;
        }
        let out = match self {
            NumberCalcOp::Add => a + b,
            NumberCalcOp::Sub => a - b,
            NumberCalcOp::Mul => a * b,
            NumberCalcOp::Div => {
                if b == 0.0 {
                    return None;
                }
                a / b
            }
        };
        if !out.is_finite() {
            return None;
        }
        Some(if out == 0.0 { 0.0 } else { out })
    }
}

/// One operand of a number calculation: a variable (resolved when read, so it follows its own
/// modes, aliases and calculations) or a fixed number. Tagged by key, matching [`ColorOperand`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum NumberOperand {
    Variable { variable: VariableId },
    Literal { literal: f64 },
}

impl NumberOperand {
    /// The variable it reads, if it reads one.
    pub fn variable(&self) -> Option<&VariableId> {
        match self {
            NumberOperand::Variable { variable } => Some(variable),
            NumberOperand::Literal { .. } => None,
        }
    }

    /// The variable id it reads, for a remap (library import and swap re-point ids).
    pub fn variable_mut(&mut self) -> Option<&mut VariableId> {
        match self {
            NumberOperand::Variable { variable } => Some(variable),
            NumberOperand::Literal { .. } => None,
        }
    }
}

/// One operand of a colour calculation: a variable (resolved when read, so it follows its own modes,
/// aliases and calculations) or a fixed colour. Tagged by key, not by type: a bare string is a
/// colour name just as easily as a variable name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ColorOperand {
    Variable { variable: VariableId },
    Literal { literal: Color },
}

impl ColorOperand {
    /// The variable it reads, if it reads one.
    pub fn variable(&self) -> Option<&VariableId> {
        match self {
            ColorOperand::Variable { variable } => Some(variable),
            ColorOperand::Literal { .. } => None,
        }
    }

    /// The variable id it reads, for a remap (library import and swap re-point ids).
    pub fn variable_mut(&mut self) -> Option<&mut VariableId> {
        match self {
            ColorOperand::Variable { variable } => Some(variable),
            ColorOperand::Literal { .. } => None,
        }
    }
}

impl VariableValue {
    /// The value a new variable of `kind` starts with.
    pub fn default_for(kind: VariableType) -> Self {
        match kind {
            VariableType::Color => VariableValue::Color(Color::BLACK),
            VariableType::Number => VariableValue::Number(0.0),
            VariableType::String => VariableValue::String(String::new()),
            VariableType::Boolean => VariableValue::Boolean(true),
            VariableType::Easing => VariableValue::Easing(crate::proto::Easing::default()),
        }
    }

    /// The type this value has on its own, which a typed literal needs. None for references
    /// (aliases and calculations): what they read may be missing or loop, so only resolving them
    /// gives a type, and an expression can't take one as a literal.
    pub fn type_of(&self) -> Option<VariableType> {
        match self {
            VariableValue::Color(_) => Some(VariableType::Color),
            VariableValue::Number(_) => Some(VariableType::Number),
            VariableValue::String(_) => Some(VariableType::String),
            VariableValue::Boolean(_) => Some(VariableType::Boolean),
            VariableValue::Easing(_) => Some(VariableType::Easing),
            VariableValue::Alias(_) | VariableValue::ColorAlpha { .. } | VariableValue::ColorMix { .. } | VariableValue::NumberCalc { .. } => None,
        }
    }
    /// The value on one line, as the panel shows it: `→ id` for an alias, `α 50% · id` and
    /// `from + to @ 40%` for colour calculations, `{id} + 4` for number calculations, variables by
    /// id ([`Self::display_with`] names them).
    pub fn display(&self) -> String {
        self.display_with(&|id| id.to_string())
    }

    /// As [`Self::display`], with the variables it reads shown by `name` (the panel shows their
    /// names where ids would mean nothing to a reader).
    pub fn display_with(&self, name: &dyn Fn(&str) -> String) -> String {
        let percent = |x: f32| (x * 100.0).round();
        let operand = |op: &ColorOperand| match op {
            ColorOperand::Variable { variable } => name(variable),
            // As the panel shows a colour (no `#`), with alpha digits when it isn't opaque.
            ColorOperand::Literal { literal } => literal.to_css_hex().trim_start_matches('#').to_string(),
        };
        let num_operand = |op: &NumberOperand| match op {
            NumberOperand::Variable { variable } => format!("{{{}}}", name(variable)),
            NumberOperand::Literal { literal } => crate::text::trim_num(*literal),
        };
        match self {
            VariableValue::Color(c) => c.to_hex(),
            VariableValue::Number(n) => crate::text::trim_num(*n),
            VariableValue::String(s) => s.clone(),
            VariableValue::Boolean(b) => b.to_string(),
            VariableValue::Easing(e) => e.label().to_string(),
            VariableValue::Alias(a) => format!("→ {}", name(a)),
            VariableValue::ColorAlpha { variable, opacity } => format!("α {}% · {}", percent(*opacity), name(variable)),
            VariableValue::ColorMix { from, to, t } => format!("{} + {} @ {}%", operand(from), operand(to), percent(*t)),
            VariableValue::NumberCalc { op, left, right } => format!("{} {} {}", num_operand(left), op.symbol(), num_operand(right)),
        }
    }

    /// The variable ids this value reads (its alias target, or its calculation's variable operands;
    /// literal operands read nothing). Used for reference walks: cycles, deletion, library remaps.
    pub fn references(&self) -> Vec<&VariableId> {
        match self {
            VariableValue::Alias(a) => vec![a],
            VariableValue::ColorAlpha { variable, .. } => vec![variable],
            VariableValue::ColorMix { from, to, .. } => from.variable().into_iter().chain(to.variable()).collect(),
            VariableValue::NumberCalc { left, right, .. } => left.variable().into_iter().chain(right.variable()).collect(),
            _ => Vec::new(),
        }
    }

    /// [`Self::references`], to re-point: library import and swap move them to other ids.
    pub fn references_mut(&mut self) -> Vec<&mut VariableId> {
        match self {
            VariableValue::Alias(a) => vec![a],
            VariableValue::ColorAlpha { variable, .. } => vec![variable],
            VariableValue::ColorMix { from, to, .. } => from.variable_mut().into_iter().chain(to.variable_mut()).collect(),
            VariableValue::NumberCalc { left, right, .. } => left.variable_mut().into_iter().chain(right.variable_mut()).collect(),
            _ => Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mode {
    pub id: ModeId,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Collection {
    pub id: CollectionId,
    pub name: String,
    pub modes: Vec<Mode>,
    /// An extended collection: the collection (a library copy) it extends. It has that
    /// collection's modes (same ids) and one inheriting variable per variable of it, plus its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extends: Option<CollectionId>,
}

impl Collection {
    pub fn default_mode(&self) -> Option<&ModeId> {
        self.modes.first().map(|m| &m.id)
    }

    /// The mode with id `key`, else the one named `key` (what someone typed).
    pub fn find_mode(&self, key: &str) -> Option<&Mode> {
        self.mode_by_id(key).or_else(|| self.modes.iter().find(|m| m.name == key))
    }

    /// The mode with id `id` exactly: a stored reference, which no mode's name stands in for (#1613).
    pub fn mode_by_id(&self, id: &str) -> Option<&Mode> {
        self.modes.iter().find(|m| m.id == id)
    }

    /// The mode the collection is in under `modes` (collection → chosen mode): the chosen one if it
    /// is one of its modes, else the default.
    pub fn current_mode(&self, modes: &BTreeMap<CollectionId, ModeId>) -> Option<&Mode> {
        modes.get(&self.id).and_then(|m| self.modes.iter().find(|x| x.id == *m)).or_else(|| self.modes.first())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Variable {
    pub id: VariableId,
    pub name: String,
    pub collection: CollectionId,
    #[serde(rename = "resolvedType")]
    pub kind: VariableType,
    /// Value per mode id.
    pub values: BTreeMap<ModeId, VariableValue>,
    #[serde(default)]
    pub description: String,
    /// Properties pickers offer the variable for (scope ids from [`scopes_for`]); None = every
    /// supported property, empty = none (hidden from pickers).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scopes: Option<Vec<String>>,
    /// Left out when the file is published as a library (unless a published variable or component
    /// uses it).
    #[serde(default, rename = "hiddenFromPublishing", skip_serializing_if = "std::ops::Not::not")]
    pub hidden_from_publishing: bool,
    /// In an extended collection: the variable it inherits from. Its values follow that variable's
    /// in every mode not in `overrides`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extends: Option<VariableId>,
    /// The modes whose value an inheriting variable overrides.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub overrides: BTreeSet<ModeId>,
    /// The name code uses for the variable per platform ([`CODE_PLATFORMS`]: `WEB`, `iOS`,
    /// `ANDROID`), e.g. `var(--space-xs)`; generated code uses the Web one.
    #[serde(default, rename = "codeSyntax", skip_serializing_if = "BTreeMap::is_empty")]
    pub code_syntax: BTreeMap<String, String>,
}

/// The platforms a variable has code syntax for (the variables JSON's `codeSyntax` keys).
pub const CODE_PLATFORMS: [&str; 3] = ["WEB", "iOS", "ANDROID"];

impl Variable {
    /// Its value in `mode`, or its first value when it has none there: an export writes every
    /// mode of the collection, given a value in each or not.
    pub fn value_or_first(&self, mode: &str) -> Option<&VariableValue> {
        self.values.get(mode).or_else(|| self.values.values().next())
    }

    /// Whether pickers offer this variable for properties of `scope`.
    pub fn in_scope(&self, scope: &str) -> bool {
        self.scopes.as_ref().is_none_or(|list| list.iter().any(|s| s == scope || s == ALL_SCOPES || (s == "ALL_FILLS" && scope.ends_with("_FILL"))))
    }
}

/// The scope id meaning "every supported property".
pub const ALL_SCOPES: &str = "ALL_SCOPES";

/// The scopes a variable of `kind` can be limited to: (id, label).
pub fn scopes_for(kind: VariableType) -> &'static [(&'static str, &'static str)] {
    match kind {
        VariableType::Number => &[
            ("CORNER_RADIUS", "Corner radius"),
            ("WIDTH_HEIGHT", "Width and height"),
            ("GAP", "Gap and padding"),
            ("OPACITY", "Layer opacity"),
            ("STROKE_FLOAT", "Stroke"),
            ("EFFECT_FLOAT", "Effects"),
            ("FONT_WEIGHT", "Font weight"),
            ("FONT_SIZE", "Font size"),
            ("LINE_HEIGHT", "Line height"),
            ("LETTER_SPACING", "Letter spacing"),
            ("PARAGRAPH_SPACING", "Paragraph spacing"),
            ("PARAGRAPH_INDENT", "Paragraph indent"),
            ("TEXT_CONTENT", "Text content"),
        ],
        VariableType::Color => &[
            ("FRAME_FILL", "Frame fill"),
            ("SHAPE_FILL", "Shape fill"),
            ("TEXT_FILL", "Text fill"),
            ("STROKE_COLOR", "Stroke"),
            ("EFFECT_COLOR", "Effects"),
        ],
        VariableType::String => &[("TEXT_CONTENT", "Text content"), ("FONT_FAMILY", "Font family"), ("FONT_STYLE", "Font style")],
        VariableType::Boolean | VariableType::Easing => &[],
    }
}

/// Whether `scope` is a scope id a variable of `kind` can be limited to (including the "every
/// property" ids).
pub fn scope_known(kind: VariableType, scope: &str) -> bool {
    scope == ALL_SCOPES || (scope == "ALL_FILLS" && kind == VariableType::Color) || scopes_for(kind).iter().any(|(k, _)| *k == scope)
}

/// A variable's scope list in canonical form: known scope ids for `kind` only, without repeats, and
/// None (no limit) when it names every supported property.
pub fn normalize_scopes<'a>(kind: VariableType, scopes: impl IntoIterator<Item = &'a str>) -> Option<Vec<String>> {
    let mut list: Vec<String> = Vec::new();
    for s in scopes.into_iter().filter(|s| scope_known(kind, s)) {
        if !list.iter().any(|l| l == s) {
            list.push(s.to_string());
        }
    }
    let allowed = scopes_for(kind);
    let all = list.iter().any(|l| l == ALL_SCOPES) || (!allowed.is_empty() && allowed.iter().all(|(k, _)| list.iter().any(|l| l == k)));
    if all { None } else { Some(list) }
}

impl VariableType {
    pub fn id(self) -> &'static str {
        match self {
            VariableType::Color => "color",
            VariableType::Number => "number",
            VariableType::String => "string",
            VariableType::Boolean => "boolean",
            VariableType::Easing => "easing",
        }
    }
}

/// All variables of a document.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Variables {
    pub collections: Vec<Collection>,
    pub variables: Vec<Variable>,
}

impl Variables {
    /// The variable a person named: the one with id `key`, else the one named `key`. A stored
    /// reference goes through [`get_by_id`](Self::get_by_id) instead.
    pub fn get(&self, key: &str) -> Option<&Variable> {
        self.get_by_id(key).or_else(|| self.variables.iter().find(|v| v.name == key))
    }

    /// Look up an already resolved variable id (a stored binding or alias): exact ids only, so a
    /// variable named like an id never stands in for it.
    pub fn get_by_id(&self, id: &str) -> Option<&Variable> {
        self.variables.iter().find(|v| v.id == id)
    }

    /// The collection a person named: the one with id `key`, else the one named `key`. A stored
    /// reference goes through [`collection_by_id`](Self::collection_by_id) instead.
    pub fn collection(&self, key: &str) -> Option<&Collection> {
        self.collection_by_id(key).or_else(|| self.collections.iter().find(|c| c.name == key))
    }

    /// [`get_by_id`](Self::get_by_id) for collections: a stored collection id (a variable's own, a
    /// prototype action's, a library record's) never matches another collection's name (#1613).
    pub fn collection_by_id(&self, id: &str) -> Option<&Collection> {
        self.collections.iter().find(|c| c.id == id)
    }

    /// The distinct variables one resolve may consult. Calculations read trees, not chains, so the
    /// cap counts variables rather than hops; with the memo each one is resolved at most once per
    /// call, so the work is bounded by this however the graph is shaped (a diamond re-sharing a
    /// subtree does not walk it twice).
    pub const RESOLVE_LIMIT: usize = 32;

    /// Resolve `id` in `modes` (collection → chosen mode; default mode otherwise), following aliases
    /// and evaluating variable calculations (bounded, cycles and over-deep graphs return None).
    pub fn resolve(&self, id: &str, modes: &BTreeMap<CollectionId, ModeId>) -> Option<VariableValue> {
        self.resolve_memo(id, modes, &mut BTreeMap::new())
    }

    /// Returns `(reaches_any_calc, reaches_number_calc)` for `val` following alias chains in `modes`
    /// (other collections in their default modes).
    pub fn reaches_calc(&self, val: &VariableValue, modes: &BTreeMap<CollectionId, ModeId>) -> (bool, bool) {
        let mut cur = val;
        let mut seen = BTreeSet::new();
        loop {
            match cur {
                VariableValue::NumberCalc { .. } => return (true, true),
                VariableValue::ColorAlpha { .. } | VariableValue::ColorMix { .. } => return (true, false),
                VariableValue::Alias(a) => {
                    if !seen.insert(a.as_str()) {
                        return (false, false);
                    }
                    let Some(next) = self.value_in(a, modes) else { return (false, false) };
                    cur = next;
                }
                _ => return (false, false),
            }
        }
    }

    /// `val`, a value of `var` shown in `mode`, as a format without variable calculations writes it:
    /// a calculation becomes the plain value it evaluates to there (other collections in their default
    /// modes), anything else stays as given. None: the calculation doesn't resolve.
    pub fn flattened(&self, var: &Variable, mode: &str, val: &VariableValue) -> Option<VariableValue> {
        self.flattened_as(&var.id, &var.collection, mode, val)
    }

    /// [`Self::flattened`] for a value of variable `id` in `collection`, which need not exist yet.
    pub fn flattened_as(&self, id: &str, collection: &str, mode: &str, val: &VariableValue) -> Option<VariableValue> {
        match val {
            VariableValue::ColorAlpha { .. } | VariableValue::ColorMix { .. } | VariableValue::NumberCalc { .. } => {
                // `id` is in flight from the start, so a calculation that reads it back resolves to
                // nothing, as it would through `resolve`.
                let mut done = BTreeMap::from([(id.to_string(), None)]);
                self.eval(val, &BTreeMap::from([(collection.to_string(), mode.to_string())]), &mut done)
            }
            other => Some(other.clone()),
        }
    }

    /// Values as an export without calculations writes them, references included: see
    /// [`Flattener::value`].
    pub fn flattener(&self) -> Flattener<'_> {
        Flattener::new(self, None)
    }

    /// Like [`Self::flattener`], for an export that only includes `exported` collection ids:
    /// aliases pointing outside `exported` (and aliases whose target chain changes value in the
    /// partial export) are flattened to their resolved value per mode.
    pub fn flattener_for(&self, exported: &BTreeSet<&str>) -> Flattener<'_> {
        Flattener::new(self, Some(exported))
    }

    /// The stored value of `id` in its collection's current mode (the mode chosen when it has a
    /// value for it, else the default mode, else any value).
    fn value_in(&self, id: &str, modes: &BTreeMap<CollectionId, ModeId>) -> Option<&VariableValue> {
        let var = self.get_by_id(id)?;
        let coll = self.collection_by_id(&var.collection)?;
        let mode = modes.get(&coll.id).filter(|m| var.values.contains_key(*m)).or_else(|| coll.default_mode())?;
        var.values.get(mode).or_else(|| var.values.values().next())
    }

    /// [`Self::resolve`] with `done` shared by every variable one call reads: each is resolved once
    /// and its outcome kept, one met again while still in flight is a cycle (None), and the call
    /// reads at most [`Self::RESOLVE_LIMIT`] variables.
    fn resolve_memo(
        &self,
        id: &str,
        modes: &BTreeMap<CollectionId, ModeId>,
        done: &mut BTreeMap<String, Option<VariableValue>>,
    ) -> Option<VariableValue> {
        if let Some(hit) = done.get(id) {
            return hit.clone();
        }
        if done.len() >= Self::RESOLVE_LIMIT {
            return None;
        }
        // Mark as being resolved before recursing: meeting it again mid-flight is a cycle, and the
        // stored None unwinds it. Overwritten with the outcome below (a cached failure stays cached:
        // a variable resolves the same however deep it is reached from — the limit only bails, it
        // does not cache).
        done.insert(id.to_string(), None);
        let out = self.value_in(id, modes).and_then(|val| self.eval(val, modes, done));
        done.insert(id.to_string(), out.clone());
        out
    }

    /// A stored value reduced to a plain one (aliases walked, calculations evaluated).
    fn eval(
        &self,
        val: &VariableValue,
        modes: &BTreeMap<CollectionId, ModeId>,
        done: &mut BTreeMap<String, Option<VariableValue>>,
    ) -> Option<VariableValue> {
        match val {
            VariableValue::Alias(next) => self.resolve_memo(next, modes, done),
            VariableValue::ColorAlpha { variable, opacity } => match self.resolve_memo(variable, modes, done)? {
                VariableValue::Color(c) => Some(VariableValue::Color(c.with_alpha(*opacity))),
                _ => None,
            },
            VariableValue::ColorMix { from, to, t } => {
                let a = self.operand_color(from, modes, done)?;
                let b = self.operand_color(to, modes, done)?;
                Some(VariableValue::Color(mix_colors(&a, &b, *t)))
            }
            VariableValue::NumberCalc { op, left, right } => {
                let a = self.operand_number(left, modes, done)?;
                let b = self.operand_number(right, modes, done)?;
                Some(VariableValue::Number(op.eval(a, b)?))
            }
            other => Some(other.clone()),
        }
    }

    /// A colour operand: a literal as stored, or a variable that must itself resolve to a colour.
    fn operand_color(
        &self,
        op: &ColorOperand,
        modes: &BTreeMap<CollectionId, ModeId>,
        done: &mut BTreeMap<String, Option<VariableValue>>,
    ) -> Option<Color> {
        match op {
            ColorOperand::Literal { literal } => Some(literal.sanitized()),
            ColorOperand::Variable { variable } => match self.resolve_memo(variable, modes, done)? {
                VariableValue::Color(c) => Some(c),
                _ => None,
            },
        }
    }

    /// A number operand: a finite literal, or a variable that must itself resolve to a finite number.
    fn operand_number(
        &self,
        op: &NumberOperand,
        modes: &BTreeMap<CollectionId, ModeId>,
        done: &mut BTreeMap<String, Option<VariableValue>>,
    ) -> Option<f64> {
        match op {
            NumberOperand::Literal { literal } => literal.is_finite().then_some(*literal),
            NumberOperand::Variable { variable } => match self.resolve_memo(variable, modes, done)? {
                VariableValue::Number(x) if x.is_finite() => Some(x),
                _ => None,
            },
        }
    }
}

/// Linear per-channel interpolation (`t` clamped and NaN-guarded: a command validates, a crafted
/// file must still resolve to a sane colour).
/// Values as an export that leaves out what resolves to nothing writes them ([`Variables::flattener`]).
pub struct Flattener<'v> {
    vars: &'v Variables,
    /// Optional collection filter for partial exports.
    scope: Option<BTreeSet<&'v str>>,
    /// Sparse per-(var_id, stored_mode_id) overrides for values that were flattened or omitted.
    /// Untouched literal and preserved-alias entries are never cloned or expanded across missing modes.
    overrides: BTreeMap<(&'v str, &'v str), Option<VariableValue>>,
    /// Variable IDs that lost at least one mode during export (resolved to nothing).
    dropped_modes: BTreeSet<&'v str>,
    /// Per-variable alias targets that mismatched in at least one mode of that variable.
    mismatched_targets: BTreeMap<&'v str, BTreeSet<&'v str>>,
}

impl<'v> Flattener<'v> {
    fn new(vars: &'v Variables, scope: Option<&BTreeSet<&str>>) -> Self {
        let scope_owned: Option<BTreeSet<&'v str>> =
            scope.map(|cols| vars.collections.iter().filter(|c| cols.contains(c.id.as_str())).map(|c| c.id.as_str()).collect());
        let mut fl =
            Self { vars, scope: scope_owned, overrides: BTreeMap::new(), dropped_modes: BTreeSet::new(), mismatched_targets: BTreeMap::new() };

        // Collect only in-scope variables that contain at least one calculation or alias.
        // Plain literal variables never need flattening and are never cloned or expanded.
        let mut active: Vec<&'v Variable> = Vec::new();
        for orig in &vars.variables {
            if !fl.in_scope(&orig.collection) {
                continue;
            }
            if orig.values.values().any(|v| v.type_of().is_none()) {
                active.push(orig);
            }
        }
        if active.is_empty() {
            return fl;
        }

        fl.flatten_pass0(&active);

        // Topological post-order over in-scope alias edges (targets before readers) so flattening
        // decisions do not depend on `vars.variables` declaration order.
        let active_map: BTreeMap<&'v str, &'v Variable> = active.iter().map(|&v| (v.id.as_str(), v)).collect();
        let mut order: Vec<&'v Variable> = Vec::with_capacity(active.len());
        let mut state: BTreeMap<&'v str, u8> = BTreeMap::new(); // 1 = visiting, 2 = done
        for &start in &active {
            if state.get(start.id.as_str()).copied().unwrap_or(0) != 0 {
                continue;
            }
            let mut stack: Vec<(&'v Variable, usize)> = vec![(start, 0)];
            state.insert(start.id.as_str(), 1);
            while let Some((var, idx)) = stack.pop() {
                let targets: Vec<&'v str> = var
                    .values
                    .iter()
                    .filter_map(|(m_id, raw)| {
                        if fl.overrides.contains_key(&(var.id.as_str(), m_id.as_str())) {
                            return None;
                        }
                        match raw {
                            VariableValue::Alias(t) => active_map.get(t.as_str()).map(|v| v.id.as_str()),
                            _ => None,
                        }
                    })
                    .collect();
                if idx < targets.len() {
                    stack.push((var, idx + 1));
                    let next_id = targets[idx];
                    if state.get(next_id).copied().unwrap_or(0) == 0
                        && let Some(&next_var) = active_map.get(next_id)
                    {
                        state.insert(next_id, 1);
                        stack.push((next_var, 0));
                    }
                } else {
                    state.insert(var.id.as_str(), 2);
                    order.push(var);
                }
            }
        }

        // Fixed-point pass in topological (targets-first) order.
        let max_passes = order.len().saturating_add(1);
        for _ in 0..max_passes {
            let mut changed = false;
            for &var in &order {
                let mut flatten_modes: Vec<&'v str> = Vec::new();
                let mut mismatched: BTreeSet<&'v str> = BTreeSet::new();
                let mut aliases: Vec<(&'v str, &'v str)> = Vec::new();
                for (m_id, raw) in &var.values {
                    if fl.overrides.contains_key(&(var.id.as_str(), m_id.as_str())) {
                        continue;
                    }
                    let VariableValue::Alias(target) = raw else { continue };
                    aliases.push((m_id.as_str(), target.as_str()));
                    let modes = BTreeMap::from([(var.collection.clone(), m_id.clone())]);
                    let want = vars.resolve(&var.id, &modes);
                    let got = fl.resolve_exported(&var.id, &modes);
                    if fl.dropped_modes.contains(target.as_str()) {
                        flatten_modes.push(m_id.as_str());
                    } else if got != want {
                        flatten_modes.push(m_id.as_str());
                        mismatched.insert(target.as_str());
                    }
                }
                changed |= fl.check_fallback_modes(var, &active_map, &mut mismatched);
                if !mismatched.is_empty() {
                    for &(m_id, target) in &aliases {
                        if mismatched.contains(target) && !flatten_modes.contains(&m_id) {
                            flatten_modes.push(m_id);
                        }
                    }
                    fl.mismatched_targets.entry(var.id.as_str()).or_default().extend(mismatched);
                }
                for m_id in flatten_modes {
                    let modes = BTreeMap::from([(var.collection.clone(), m_id.to_string())]);
                    let out = vars.resolve(&var.id, &modes);
                    if out.is_none() {
                        fl.dropped_modes.insert(var.id.as_str());
                    }
                    fl.overrides.insert((var.id.as_str(), m_id), out);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        fl
    }

    /// Pass 0: flatten calculations and out-of-scope aliases on stored modes, and mark
    /// variables whose unstored fallback mode fails a calculation or out-of-scope alias.
    fn flatten_pass0(&mut self, active: &[&'v Variable]) {
        let vars = self.vars;
        let eval = |orig: &'v Variable, m_id: &str, raw: &VariableValue, scope: Option<&BTreeSet<&'v str>>| {
            let is_out = |target: &str| scope.is_some_and(|cols| vars.get_by_id(target).is_none_or(|t| !cols.contains(t.collection.as_str())));
            match raw {
                VariableValue::ColorAlpha { .. } | VariableValue::ColorMix { .. } | VariableValue::NumberCalc { .. } => {
                    Some(vars.flattened(orig, m_id, raw))
                }
                VariableValue::Alias(target) if is_out(target) => {
                    Some(vars.resolve(&orig.id, &BTreeMap::from([(orig.collection.clone(), m_id.to_string())])))
                }
                _ => None,
            }
        };
        for &orig in active {
            for (m_id, raw) in &orig.values {
                if let Some(out) = eval(orig, m_id, raw, self.scope.as_ref()) {
                    if out.is_none() {
                        self.dropped_modes.insert(orig.id.as_str());
                    }
                    self.overrides.insert((orig.id.as_str(), m_id.as_str()), out);
                }
            }
            if !self.dropped_modes.contains(orig.id.as_str())
                && let Some(coll) = vars.collection_by_id(&orig.collection)
            {
                for m in &coll.modes {
                    if orig.values.contains_key(&m.id) {
                        continue;
                    }
                    let Some(raw) = orig.value_or_first(&m.id) else { continue };
                    if matches!(eval(orig, &m.id, raw, self.scope.as_ref()), Some(None)) {
                        self.dropped_modes.insert(orig.id.as_str());
                        break;
                    }
                }
            }
        }
    }

    /// Inspect unstored fallback modes of `var` for dropped or mismatched alias targets without
    /// inserting fallback entries into `overrides`. Returns true if `dropped_modes` grew.
    fn check_fallback_modes(&mut self, var: &'v Variable, active_map: &BTreeMap<&'v str, &'v Variable>, mismatched: &mut BTreeSet<&'v str>) -> bool {
        let only_plain_targets = var.values.values().all(|v| match v {
            VariableValue::Alias(t) => !self.is_out_of_scope(t) && !active_map.contains_key(t.as_str()),
            other => other.type_of().is_some(),
        });
        if only_plain_targets {
            return false;
        }
        let Some(coll) = self.vars.collection_by_id(&var.collection) else { return false };
        let mut changed = false;
        for m in &coll.modes {
            if var.values.contains_key(&m.id) {
                continue;
            }
            let Some(VariableValue::Alias(target)) = var.value_or_first(&m.id) else { continue };
            if self.is_out_of_scope(target) {
                continue;
            }
            let already_mismatched =
                mismatched.contains(target.as_str()) || self.mismatched_targets.get(var.id.as_str()).is_some_and(|s| s.contains(target.as_str()));
            let modes = BTreeMap::from([(var.collection.clone(), m.id.clone())]);
            if self.dropped_modes.contains(target.as_str()) || already_mismatched {
                if !self.dropped_modes.contains(var.id.as_str()) && self.vars.resolve(&var.id, &modes).is_none() {
                    self.dropped_modes.insert(var.id.as_str());
                    changed = true;
                }
            } else {
                let want = self.vars.resolve(&var.id, &modes);
                if self.resolve_exported(&var.id, &modes) != want {
                    mismatched.insert(target.as_str());
                    if want.is_none() && self.dropped_modes.insert(var.id.as_str()) {
                        changed = true;
                    }
                }
            }
        }
        changed
    }

    fn in_scope(&self, coll: &str) -> bool {
        self.scope.as_ref().is_none_or(|cols| cols.contains(coll))
    }

    fn is_out_of_scope(&self, target: &str) -> bool {
        self.scope.is_some() && self.vars.get_by_id(target).is_none_or(|t| !self.in_scope(&t.collection))
    }

    /// Look up the effective exported value of `id` in `modes` without cloning `Variables`.
    fn exported_value_in(&self, id: &str, modes: &BTreeMap<CollectionId, ModeId>) -> Option<VariableValue> {
        let var = self.vars.get_by_id(id)?;
        if !self.in_scope(&var.collection) {
            return None;
        }
        let coll = self.vars.collection_by_id(&var.collection)?;
        let pick_mode = |m: &str| -> Option<Option<VariableValue>> {
            if let Some(ov) = self.overrides.get(&(var.id.as_str(), m)) {
                return ov.clone().map(Some);
            }
            var.values.get(m).cloned().map(Some)
        };
        if let Some(chosen) = modes.get(&coll.id)
            && let Some(val) = pick_mode(chosen)
        {
            return val;
        }
        if let Some(def) = coll.default_mode()
            && let Some(val) = pick_mode(def)
        {
            return val;
        }
        for (m_id, raw) in &var.values {
            if let Some(ov) = self.overrides.get(&(var.id.as_str(), m_id.as_str())) {
                if let Some(v) = ov {
                    return Some(v.clone());
                }
            } else {
                return Some(raw.clone());
            }
        }
        None
    }

    fn resolve_exported(&self, id: &str, modes: &BTreeMap<CollectionId, ModeId>) -> Option<VariableValue> {
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut cur_id = id.to_string();
        for _ in 0..Variables::RESOLVE_LIMIT {
            if !seen.insert(cur_id.clone()) {
                return None;
            }
            match self.exported_value_in(&cur_id, modes)? {
                VariableValue::Alias(next) => cur_id = next,
                other => return Some(other),
            }
        }
        None
    }

    #[cfg(test)]
    pub(crate) fn override_count(&self) -> usize {
        self.overrides.len()
    }

    /// Like [`Variables::flattened`], also resolving aliases whose target dropped a mode or would
    /// resolve to a different value in the exported graph.
    pub fn value(&self, var: &Variable, mode: &str, val: &VariableValue) -> Option<VariableValue> {
        if let Some(ov) = self.overrides.get(&(var.id.as_str(), mode)) {
            return ov.clone();
        }
        match self.vars.flattened(var, mode, val)? {
            VariableValue::Alias(target) => {
                if self.is_out_of_scope(&target)
                    || self.dropped_modes.contains(target.as_str())
                    || self.mismatched_targets.get(var.id.as_str()).is_some_and(|s| s.contains(target.as_str()))
                {
                    return self.vars.resolve(&var.id, &BTreeMap::from([(var.collection.clone(), mode.to_string())]));
                }
                // For an implicit (non-stored) fallback mode, verify against the exported graph.
                if !var.values.contains_key(mode) {
                    let modes = BTreeMap::from([(var.collection.clone(), mode.to_string())]);
                    let want = self.vars.resolve(&var.id, &modes);
                    if self.resolve_exported(&var.id, &modes) != want {
                        return want;
                    }
                }
                Some(VariableValue::Alias(target))
            }
            other => Some(other),
        }
    }

    /// Convenience wrapper for partial exports when the caller constructed [`Variables::flattener`]
    /// instead of [`Variables::flattener_for`].
    pub fn value_exported(&self, var: &Variable, mode: &str, val: &VariableValue, exported: &BTreeSet<&str>) -> Option<VariableValue> {
        self.vars.flattener_for(exported).value(var, mode, val)
    }
}

fn mix_colors(a: &Color, b: &Color, t: f32) -> Color {
    let t = if t.is_finite() { t.clamp(0.0, 1.0) } else { 0.0 };
    // Weighted at both ends so t = 0 and t = 1 give each operand exactly: `x + (y - x) * t` can
    // miss `y` by a rounding step (from 1.0 to 1e-8 it lands on 0).
    let lerp = |x: f32, y: f32| x * (1.0 - t) + y * t;
    Color::new(lerp(a.r, b.r), lerp(a.g, b.g), lerp(a.b, b.b), lerp(a.a, b.a))
}
