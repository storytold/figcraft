//! Variables import and export: a file's collections as the local variables JSON (the shape the
//! REST importer reads, so exports round-trip), as CSS custom properties, as Dart constants for
//! Flutter, as Uno Platform theme resources or as DTCG design tokens, and such JSON or tokens read back into a file.

use std::collections::{BTreeMap, BTreeSet};

use figcraft_doc::{Collection, CollectionId, Document, Mode, ModeId, StyleKind, Variable, VariableId, VariableValue, Variables, trim_num};
use serde_json::{Value, json};

use super::CommandSpec;
use crate::codegen::{CssNames, css_var_name};
use crate::library::{is_remote_collection, local_collections};
use crate::params::{get, string};
use crate::{EngineError, Result, Session, bad, spec};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "variable.export",
            "Export variables",
            "{collections? [ids or names; default every collection of this file, not library copies], format? (json (default): the local variables JSON that variable.import reads, variable calculations as the values they show in each mode with other collections in their default modes | css: custom properties, the default mode on :root and each other mode on [data-<collection>=\"<mode>\"], variable calculations as the values they show in that mode with other collections in their default modes; numbers in px unless layers or scopes use them as opacity or font weight | tailwind: a Tailwind CSS v4 stylesheet, the default mode as an @theme block named the way inspect.code's tailwind utilities read them: --color-*, --radius-*, --text-*, --spacing-*, --font-*, unique per file; each other mode as in css; variable calculations as the values they show in that mode, other collections in their default modes) | dart: a Dart file for Flutter, a class of constants per collection and mode (Color, double, String, bool), aliases and calculations resolved | uno: a C# file for Uno Platform, a ResourceDictionary class whose Light and Dark theme dictionaries hold the collections of two or more modes (each theme the mode of its name, else the first mode the other theme doesn't take; other modes left out with a warning) and which holds collections of one mode itself (a variable of one that reads a themed variable goes in both themes); colours as SolidColorBrush and corner radii as CornerRadius (other numbers double, strings string, booleans bool); keys are PascalCase variable names unique per file; aliases and calculations resolved in each theme; warnings name what was left out or cut | dtcg: design tokens in the DTCG format (2025.10), a group per collection and a token per variable (color, dimension in px or number where layers use it unitless, aliases as {group.token}, variable calculations as the values they show), strings, booleans and every mode's value under $extensions, which variable.import reads back), mode? (dtcg: the mode whose values are the tokens' $value, by name; collections without it, and every collection by default, in their default mode), path? (write it there)}  → {text, warnings? (what was left out: easing variables, which only FigCraft files hold, calculations that don't resolve, and in dtcg and uno what else the warnings name)}, or {path, warnings?} when written; the json format adds a top-level `textStyles` array (this file's text styles as style.list returns them, `bound` holding the ids `meta.variables` is keyed by), a FigCraft extension beside the REST-compatible `meta`",
            false,
            export
        ),
        spec!(
            "variable.import",
            "Import variables",
            "{variables (the local variables JSON, as variable.export writes it: an object, JSON text or a path to a regular file of at most 256 MiB; `variableCollections` and `variables` under `meta` or at the top level; a top-level `textStyles` array, a FigCraft extension, adds this file's text styles by name with their variable bindings re-pointed; or design tokens in the DTCG format, read when it holds a `$value`: each top-level group a collection, top-level tokens one named Tokens, each token a variable named by its path; color, dimension (px, rem at 16 px), number, fontWeight, duration (ms), fontFamily, strings, booleans and aliases, the modes variable.export lists under $extensions, else this file's collection's default mode; composite tokens are skipped with a warning), collection? (a collection of this file, id or name; with mode), mode? (its mode, id or name: every value goes into that one mode, from each of the file's collections' mode of that name, else its first mode; variables join that collection's by name, new ones are added, text styles aren't read; in an extended collection a value other than the inherited one becomes that mode's override and the inherited value clears it)}  without collection, collections join this file's collection of the same name (values by mode name; new modes and variables are added, a variable of another type is skipped), others are added  → {collections (added), variables (added), updated, styles {added, updated}, warnings (also when it holds no variables, or fewer than its collections list)}",
            true,
            import
        ),
    ]
}

fn export(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "variable.export";
    let doc = s.doc()?;
    let colls: Vec<&Collection> = match get(p, "collections") {
        None | Some(Value::Null) => local_collections(doc).collect(),
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| x.as_str().and_then(|k| doc.variables.collection(k)).ok_or_else(|| bad(cmd, format!("no collection {x}"))))
            .collect::<Result<_>>()?,
        Some(_) => return Err(bad(cmd, "collections: [collection ids or names]")),
    };
    let pretty = |v: &Value| serde_json::to_string_pretty(v).map_err(|e| EngineError::Other(e.to_string()));
    let mut warnings = Vec::new();
    let format = string(p, "format").unwrap_or_else(|| "json".into());
    let text = match format.as_str() {
        "json" => {
            let mut out = figcraft_format::rest::export_variables(&doc.variables, &colls);
            if let Value::Object(m) = &mut out {
                m.insert("textStyles".into(), text_styles(doc));
            }
            pretty(&out)?
        }
        "css" => css(doc, &colls, false),
        "tailwind" => css(doc, &colls, true),
        "dart" => dart(&doc.variables, &colls),
        "uno" => uno(doc, &colls, &mut warnings),
        "dtcg" => {
            let roles = crate::token_roles::Roles::new(doc);
            let unitless = |v: &Variable| roles.role(v) == crate::token_roles::NumberRole::Unitless;
            let (tokens, left_out) =
                figcraft_format::dtcg::export(&doc.variables, &colls, doc.color_profile, string(p, "mode").as_deref(), &unitless);
            warnings = left_out;
            pretty(&tokens)?
        }
        _ => return Err(bad(cmd, "format: json|css|tailwind|dart|uno|dtcg")),
    };
    // Design tokens name their own; the other formats have no easing type at all.
    if format != "dtcg" {
        let ids: BTreeSet<&str> = colls.iter().map(|c| c.id.as_str()).collect();
        warnings.extend(
            doc.variables
                .variables
                .iter()
                .filter(|v| v.kind == figcraft_doc::VariableType::Easing && ids.contains(v.collection.as_str()))
                .map(|v| format!("`{}` was left out: easing variables have no {format} form", v.name)),
        );
    }
    // `dtcg` and `uno` already emit their own calculation warnings; the other formats omit
    // unresolved values or flatten number calculations quietly unless we warn here.
    if !matches!(format.as_str(), "dtcg" | "uno") {
        let exported_colls: BTreeSet<&str> = colls.iter().map(|c| c.id.as_str()).collect();
        let flattener = doc.variables.flattener();
        for c in &colls {
            for v in doc.variables.variables.iter().filter(|v| v.collection == c.id && v.kind != figcraft_doc::VariableType::Easing) {
                let mut unresolved = false;
                let mut flattened_calc = false;
                for m in &c.modes {
                    let Some(val) = (if format == "dart" { v.value_or_first(&m.id) } else { v.values.get(&m.id) }) else { continue };
                    let modes = BTreeMap::from([(c.id.clone(), m.id.clone())]);
                    let (hits_calc, hits_num_calc) = doc.variables.reaches_calc(val, &modes);
                    if !hits_calc {
                        continue;
                    }
                    let resolved = match format.as_str() {
                        "json" | "css" | "tailwind" => flattener.value_exported(v, &m.id, val, &exported_colls),
                        "dart" => doc.variables.resolve(&v.id, &modes),
                        _ => None,
                    };
                    match resolved {
                        None => unresolved = true,
                        Some(VariableValue::Number(_)) if hits_num_calc => flattened_calc = true,
                        _ => {}
                    }
                }
                if unresolved {
                    warnings.push(format!("`{}` was left out in one or more modes: its calculation doesn't resolve", v.name));
                }
                if flattened_calc {
                    warnings.push(format!("`{}` was written as a plain number: calculations aren't preserved in this export", v.name));
                }
            }
        }
    }
    let mut out = match string(p, "path") {
        Some(path) => {
            super::file::write(&path, text.as_bytes())?;
            json!({"path": path})
        }
        None => json!({"text": text}),
    };
    if !warnings.is_empty() {
        out["warnings"] = json!(warnings);
    }
    Ok(out)
}

/// This file's own text styles as `style.list {type: "text"}` returns them (values and `bound`,
/// the variable ids being those `meta.variables` is keyed by): the `textStyles` of the variables
/// JSON, a FigCraft extension beside the REST-compatible `meta`.
fn text_styles(doc: &Document) -> Value {
    let own = |st: &&figcraft_doc::Style| matches!(st.kind, StyleKind::Text { .. }) && !crate::library::is_remote_style(doc, &st.id);
    Value::Array(doc.styles.iter().filter(own).filter_map(|st| serde_json::to_value(st).ok()).collect())
}

/// At most this many text styles are read from a variables JSON, this many bindings per style, and
/// this many chars of a description.
const MAX_TEXT_STYLES: usize = 10_000;
const MAX_STYLE_BINDINGS: usize = 32;
const MAX_STYLE_DESCRIPTION: usize = 10_000;

/// Read `entries` (the `textStyles` of a variables JSON) into this file: a style joins this file's
/// text style of the same name (the first one this import hasn't touched yet), others are added;
/// bindings follow `ids` (imported variable id to this file's). Returns (added, updated); what
/// can't be read is a warning.
fn import_text_styles(doc: &mut Document, entries: &Value, ids: &BTreeMap<VariableId, VariableId>, warnings: &mut Vec<String>) -> (usize, usize) {
    let Value::Array(list) = entries else {
        warnings.push("`textStyles` should be an array of text styles: skipped".to_string());
        return (0, 0);
    };
    if list.len() > MAX_TEXT_STYLES {
        warnings.push(format!("`textStyles` holds {} entries: only the first {MAX_TEXT_STYLES} are read", list.len()));
    }
    let (mut added, mut updated) = (0, 0);
    let mut touched = Vec::new();
    // The styles as they were: text that changed some chars on top of one keeps those changes.
    let before = doc.styles.clone();
    for (i, e) in list.iter().take(MAX_TEXT_STYLES).enumerate() {
        let name = e.get("name").and_then(Value::as_str).and_then(super::variables::clean_name);
        let (Some(name), Some(style)) = (name, e.get("style").filter(|x| x.is_object())) else {
            warnings.push(format!("`textStyles` entry {i} needs a `name` and a `style` object: skipped"));
            continue;
        };
        let description: String = e.get("description").and_then(Value::as_str).unwrap_or_default().chars().take(MAX_STYLE_DESCRIPTION).collect();
        let wanted = e.get("bound");
        let bind = |doc: &Document, kind: &StyleKind, current: Option<&figcraft_doc::Style>| {
            text_style_bindings(&name, wanted, ids, doc, kind, current, warnings)
        };
        let id = e.get("id").and_then(Value::as_str);
        match super::styles::upsert_text_style(doc, &name, id, &description, style, e.get("paragraph").unwrap_or(&Value::Null), &touched, bind) {
            Ok((sid, was)) => {
                touched.push(sid);
                if was {
                    updated += 1;
                } else {
                    added += 1;
                }
            }
            Err(EngineError::BadParams { msg, .. }) => warnings.push(format!("text style `{name}`: {msg}")),
            Err(err) => warnings.push(format!("text style `{name}`: {err}")),
        }
    }
    crate::style_vars::settle(doc);
    for sid in touched {
        let old = before.iter().find(|s| s.id == sid);
        super::styles::propagate_style(doc, &sid, old);
    }
    (added, updated)
}

/// The bindings an imported text style `name` keeps, as this file's variable ids: a variable
/// follows `ids`, or stays when `current` (the style it replaces) already holds that same id for
/// the field (a file's own export names variables the import doesn't carry); a field the style
/// lacks or a variable of the wrong type is a warning, as are more than [`MAX_STYLE_BINDINGS`].
fn text_style_bindings(
    name: &str,
    wanted: Option<&Value>,
    ids: &BTreeMap<VariableId, VariableId>,
    doc: &Document,
    kind: &StyleKind,
    current: Option<&figcraft_doc::Style>,
    warnings: &mut Vec<String>,
) -> BTreeMap<String, VariableId> {
    let mut bound = BTreeMap::new();
    let Some(Value::Object(m)) = wanted else { return bound };
    if m.len() > MAX_STYLE_BINDINGS {
        warnings.push(format!("text style `{name}`: {} bindings: only the first {MAX_STYLE_BINDINGS} are read", m.len()));
    }
    for (field, id) in m.iter().take(MAX_STYLE_BINDINGS) {
        let held = current.and_then(|c| c.bound.get(field)).filter(|h| id.as_str() == Some(h.as_str()));
        let local = id.as_str().and_then(|v| ids.get(v)).or(held);
        match checked_binding(doc, kind, field, local) {
            Ok(local) => {
                bound.insert(field.clone(), local.clone());
            }
            Err(why) => warnings.push(format!("text style `{name}`: {why}: left unbound")),
        }
    }
    bound
}

/// `local` when it is a variable of this file of the type a text style's `field` takes.
fn checked_binding<'a>(doc: &Document, kind: &StyleKind, field: &str, local: Option<&'a VariableId>) -> std::result::Result<&'a VariableId, String> {
    let local = local.ok_or_else(|| format!("`{field}` is bound to a variable the JSON doesn't hold"))?;
    let want = crate::style_vars::field_type(kind, field).ok_or_else(|| format!("no field `{field}` to bind"))?;
    match doc.variables.get_by_id(local).map(|v| v.kind) {
        Some(k) if k == want => Ok(local),
        Some(k) => Err(format!("`{field}` takes a {} variable, not a {} one", want.id(), k.id())),
        None => Err(format!("`{field}` is bound to a variable this file lacks")),
    }
}

/// `text` as a CSS comment or quoted string body.
fn css_safe(text: &str) -> String {
    text.replace("*/", "* /").replace(['"', '\\', '\n', '\r', '\u{c}'], " ")
}

/// Each collection's variables as custom properties (named as generated code names them): the
/// default mode's values on `:root`, every other mode's on `[data-<collection>="<mode>"]`;
/// aliases are `var(--name)` and colour calculations resolve to their colour in the mode.
fn css(doc: &Document, colls: &[&Collection], tailwind: bool) -> String {
    let vars = &doc.variables;
    let flattener = vars.flattener();
    let exported_colls: BTreeSet<&str> = colls.iter().map(|c| c.id.as_str()).collect();
    // Tailwind theme names, unique per file and the same ones page code reads.
    let theme = crate::tailwind::Theme::new(doc);
    // CSS names, unique per file and the same ones generated code reads.
    let names = CssNames::new(doc);
    let name = |v: &Variable| if tailwind { theme.name(v) } else { names.name(v) };
    // Lengths need a unit where CSS reads them (`border-radius: var(--radius)`); opacity and
    // font weight don't.
    let roles = crate::token_roles::Roles::new(doc);
    let mut out = if tailwind { "@import \"tailwindcss\";\n\n".to_string() } else { String::new() };
    for c in colls {
        let attr = css_var_name(&c.name);
        for (i, m) in c.modes.iter().enumerate() {
            let sel = match i {
                // `static`: Tailwind otherwise drops theme variables no utility uses, and pages also
                // read them through `var()` and `(--name)` utilities.
                0 if tailwind => "@theme static".to_string(),
                0 => ":root".to_string(),
                _ => format!("[data-{}=\"{}\"]", attr.trim_start_matches('-'), css_safe(&m.name)),
            };
            out.push_str(&format!("/* {} · {} */\n{sel} {{\n", css_safe(&c.name), css_safe(&m.name)));
            for v in vars.variables.iter().filter(|v| v.collection == c.id) {
                // A calculation is written as the colour it resolves to in this mode (no color-mix()
                // or relative-colour output), and so is an alias to one some mode leaves out or to
                // a variable outside the exported collections: `var()` of a property no block
                // defines would invalidate whatever reads it.
                let flat = v.values.get(&m.id).and_then(|x| flattener.value_exported(v, &m.id, x, &exported_colls));
                let value = match flat.as_ref() {
                    Some(VariableValue::Color(col)) => col.to_css(),
                    Some(VariableValue::Number(x)) if roles.role(v) == crate::token_roles::NumberRole::Unitless => trim_num(*x),
                    Some(VariableValue::Number(x)) => format!("{}px", trim_num(*x)),
                    Some(VariableValue::String(t)) => format!("\"{}\"", css_safe(t)),
                    Some(VariableValue::Boolean(b)) => b.to_string(),
                    Some(VariableValue::Alias(a)) => match vars.get_by_id(a) {
                        Some(t) => format!("var({})", name(t)),
                        None => continue,
                    },
                    Some(
                        VariableValue::Easing(_)
                        | VariableValue::ColorAlpha { .. }
                        | VariableValue::ColorMix { .. }
                        | VariableValue::NumberCalc { .. },
                    )
                    | None => continue,
                };
                out.push_str(&format!("  {}: {value};\n", name(v)));
            }
            out.push_str("}\n");
        }
    }
    out
}

/// Words Dart never takes as a name.
const DART_RESERVED: &[&str] = &[
    "assert", "await", "break", "case", "catch", "class", "const", "continue", "default", "do", "else", "enum", "extends", "false", "final",
    "finally", "for", "if", "in", "is", "new", "null", "rethrow", "return", "super", "switch", "this", "throw", "true", "try", "var", "void",
    "while", "with", "yield",
];

/// Dart's built-in identifiers (no type may take them), and the types the constants use or name,
/// which a class or constant of that name would shadow.
const DART_BUILT_IN: &[&str] = &[
    "abstract",
    "as",
    "bool",
    "Color",
    "covariant",
    "deferred",
    "double",
    "dynamic",
    "export",
    "extension",
    "external",
    "factory",
    "Function",
    "get",
    "implements",
    "import",
    "int",
    "interface",
    "late",
    "library",
    "List",
    "mixin",
    "num",
    "Object",
    "operator",
    "part",
    "required",
    "set",
    "static",
    "String",
    "typedef",
];

/// `name` as a Dart identifier: its words (anything but ASCII letters and digits separates them)
/// in camelCase, or PascalCase for a type; never empty, never starting with a digit or reserved.
fn dart_ident(name: &str, pascal: bool) -> String {
    let mut out = String::new();
    for w in name.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()) {
        let mut cs = w.chars();
        let Some(first) = cs.next() else { continue };
        if out.is_empty() && !pascal {
            out.push(first.to_ascii_lowercase());
        } else {
            out.push(first.to_ascii_uppercase());
        }
        out.extend(cs);
    }
    if out.is_empty() || out.starts_with(|c: char| c.is_ascii_digit()) {
        out.insert(0, if pascal { 'V' } else { 'v' });
    }
    if DART_RESERVED.contains(&out.as_str()) || DART_BUILT_IN.contains(&out.as_str()) {
        out.push('_');
    }
    out
}

/// `base`, or `base2`, `base3`… when `taken` has it already; the result is taken.
fn dart_unique(base: String, taken: &mut BTreeSet<String>) -> String {
    let mut name = base.clone();
    let mut n = 2;
    while !taken.insert(name.clone()) {
        name = format!("{base}{n}");
        n += 1;
    }
    name
}

/// `text` inside a Dart single-quoted string.
fn dart_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '$' => out.push_str("\\$"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c if c.is_control() => out.push_str(&format!("\\u{{{:x}}}", u32::from(c))),
            c => out.push(c),
        }
    }
    out
}

/// `x` at full precision as a Dart literal: whole numbers as integers (`4`), the rest in Rust's
/// shortest round-trip form (`0.125`, `1e21`), which Dart reads as the same double.
fn dart_number(x: f64) -> String {
    if x.fract() == 0.0 && x.abs() < 1e15 { format!("{x}") } else { format!("{x:?}") }
}

/// `text` on one line of a Dart comment.
fn dart_comment(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

/// Each collection's variables as Dart constants for Flutter: a class per mode (the default mode's
/// named after the collection, the others after the collection and the mode) with a `static const`
/// per variable. Aliases are resolved to their value in that mode (a variable of another
/// collection in that collection's default mode), so each class stands alone.
fn dart(vars: &Variables, colls: &[&Collection]) -> String {
    let mut out = String::from("// Variables exported from FigCraft.\n\nimport 'dart:ui';\n");
    let mut classes = BTreeSet::new();
    for c in colls {
        let base = dart_ident(&c.name, true);
        let mut members = BTreeSet::new();
        let names: Vec<(&Variable, String)> =
            vars.variables.iter().filter(|v| v.collection == c.id).map(|v| (v, dart_unique(dart_ident(&v.name, false), &mut members))).collect();
        for (i, m) in c.modes.iter().enumerate() {
            let class = dart_unique(if i == 0 { base.clone() } else { format!("{base}{}", dart_ident(&m.name, true)) }, &mut classes);
            out.push_str(&format!("\n/// {} · {}\nabstract final class {class} {{\n", dart_comment(&c.name), dart_comment(&m.name)));
            let modes = BTreeMap::from([(c.id.clone(), m.id.clone())]);
            for (v, name) in &names {
                let (ty, value) = match vars.resolve(&v.id, &modes) {
                    Some(VariableValue::Color(col)) => ("Color", crate::codegen::kotlin_color(col)),
                    Some(VariableValue::Number(x)) if x.is_finite() => ("double", dart_number(x)),
                    Some(VariableValue::String(t)) => ("String", format!("'{}'", dart_string(&t))),
                    Some(VariableValue::Boolean(b)) => ("bool", b.to_string()),
                    _ => continue,
                };
                out.push_str(&format!("  static const {ty} {name} = {value};\n"));
            }
            out.push_str("}\n");
        }
    }
    out
}

/// A collection's Light and Dark modes: each the mode of its name, else the first mode the other
/// theme doesn't take (Light before Dark). None for a collection of one mode.
fn uno_themes(c: &Collection) -> Option<[&Mode; 2]> {
    let named = |n: &str| c.modes.iter().find(|m| m.name.trim().eq_ignore_ascii_case(n));
    let dark_named = named("dark");
    let light = named("light").or_else(|| c.modes.iter().find(|m| dark_named.is_none_or(|d| d.id != m.id)))?;
    let dark = dark_named.filter(|d| d.id != light.id).or_else(|| c.modes.iter().find(|m| m.id != light.id))?;
    Some([light, dark])
}

/// Each collection's variables as Uno Platform theme resources: one C# `ResourceDictionary`
/// class. A collection of two or more modes fills the Light and Dark theme dictionaries
/// ([`uno_themes`]; other modes are left out with a warning), one of a single mode the dictionary
/// itself, except a variable that differs by theme (an alias into a themed collection), which goes
/// in both themes. Colours are `SolidColorBrush`es, radii `CornerRadius`, other numbers `double`; keys are
/// PascalCase variable names, unique per file; aliases and colour calculations are resolved in
/// each theme, every collection in its mode for that theme.
fn uno(doc: &Document, colls: &[&Collection], warnings: &mut Vec<String>) -> String {
    use crate::codegen::{MAX_LITERAL, comment_name, cs_color, cs_ident, cs_literal, cs_unique};
    use crate::token_roles::{NumberRole, Roles};
    let vars = &doc.variables;
    let roles = Roles::new(doc);
    // `Color.FromArgb` reads sRGB channels.
    let srgb = doc.color_profile.conversion_to(figcraft_color::ColorProfile::Srgb);
    // Keys over the whole file, so a variable's key doesn't change with the collections exported,
    // and suffixed in id order, so reordering variables doesn't swap two names' suffixes.
    let mut used = BTreeSet::new();
    let by_id: BTreeMap<&VariableId, &Variable> = vars.variables.iter().map(|v| (&v.id, v)).collect();
    let keys: BTreeMap<&VariableId, String> =
        by_id.into_iter().map(|(id, v)| (id, cs_unique(&cs_ident(&v.name, true, "Variable"), &mut used))).collect();
    // Light and Dark: every themed collection in its mode for that theme, the others in their default.
    let theme_modes: [BTreeMap<CollectionId, ModeId>; 2] =
        [0, 1].map(|t| vars.collections.iter().filter_map(|c| uno_themes(c).map(|m| (c.id.clone(), m[t].id.clone()))).collect());
    // What a value can't carry, once per variable however many themes meet it.
    let mut notes = BTreeSet::new();
    let mut value = |v: &Variable, t: usize| {
        let mode_id = theme_modes[t]
            .get(&v.collection)
            .map(String::as_str)
            .or_else(|| vars.collection_by_id(&v.collection).and_then(|c| c.default_mode()).map(String::as_str))
            .unwrap_or("");
        let hits_num_calc = v.value_or_first(mode_id).is_some_and(|raw| vars.reaches_calc(raw, &theme_modes[t]).1);
        let value = match vars.resolve(&v.id, &theme_modes[t]) {
            Some(VariableValue::Color(col)) => format!("new SolidColorBrush({})", cs_color(srgb.apply(col))),
            Some(VariableValue::Number(x)) if x.is_finite() && roles.role(v) == NumberRole::Radius => {
                if hits_num_calc {
                    notes.insert(format!("`{}` was written as a plain number: calculations aren't preserved in this export", v.name));
                }
                format!("new CornerRadius({}d)", dart_number(x))
            }
            Some(VariableValue::Number(x)) if x.is_finite() => {
                if hits_num_calc {
                    notes.insert(format!("`{}` was written as a plain number: calculations aren't preserved in this export", v.name));
                }
                format!("{}d", dart_number(x))
            }
            Some(VariableValue::String(t)) => {
                if t.chars().nth(MAX_LITERAL).is_some() {
                    notes.insert(format!("`{}`: cut to {MAX_LITERAL} characters", v.name));
                }
                cs_literal(&t)
            }
            Some(VariableValue::Boolean(b)) => b.to_string(),
            _ => {
                notes.insert(format!("`{}`: doesn't resolve to a value in the {} theme: left out", v.name, ["Light", "Dark"][t]));
                return None;
            }
        };
        Some(value)
    };
    let line = |out: &mut String, t: Option<usize>, v: &Variable, value: &str| {
        let dict = t.map_or("this", |t| ["light", "dark"][t]);
        out.push_str(&format!("        {dict}[{}] = {value};\n", cs_literal(&keys[&v.id])));
    };
    let header =
        |out: &mut String, c: &Collection, m: &Mode| out.push_str(&format!("        // {} · {}\n", comment_name(&c.name), comment_name(&m.name)));
    let (mut plain, mut themed) = (String::new(), [String::new(), String::new()]);
    for c in colls {
        // Easing variables are named once by the export, not per theme.
        let in_c = || vars.variables.iter().filter(|v| v.collection == c.id && v.kind != figcraft_doc::VariableType::Easing);
        if let Some(pair) = uno_themes(c) {
            for (t, m) in pair.iter().enumerate() {
                header(&mut themed[t], c, m);
                for v in in_c() {
                    if let Some(x) = value(v, t) {
                        line(&mut themed[t], Some(t), v, &x);
                    }
                }
            }
            let rest: Vec<&str> = c.modes.iter().filter(|m| pair.iter().all(|p| p.id != m.id)).map(|m| m.name.as_str()).collect();
            if !rest.is_empty() {
                warnings.push(format!("`{}`: modes {} have no theme dictionary: left out", c.name, rest.join(", ")));
            }
            continue;
        }
        let Some(m) = c.modes.first() else { continue };
        let mut headed = [false; 3];
        let mut put = |out: &mut String, i: usize, t: Option<usize>, v: &Variable, x: &str| {
            if !std::mem::replace(&mut headed[i], true) {
                header(out, c, m);
            }
            line(out, t, v, x);
        };
        for v in in_c() {
            match [value(v, 0), value(v, 1)] {
                // An alias into a themed collection differs by theme: it goes in both.
                [Some(l), Some(d)] if l != d => {
                    put(&mut themed[0], 0, Some(0), v, &l);
                    put(&mut themed[1], 1, Some(1), v, &d);
                }
                [Some(x), Some(_)] => put(&mut plain, 2, None, v, &x),
                // Resolved in one theme only: the base dictionary would show it in the other too.
                [Some(x), None] => put(&mut themed[0], 0, Some(0), v, &x),
                [None, Some(x)] => put(&mut themed[1], 1, Some(1), v, &x),
                [None, None] => {}
            }
        }
    }
    warnings.extend(notes);
    let mut out = String::from(
        "// Variables exported from FigCraft as Uno Platform theme resources. Merge them into the app's\n\
         // resources: Resources.MergedDictionaries.Add(new VariableResources());\n\
         using Microsoft.UI.Xaml;\nusing Microsoft.UI.Xaml.Media;\nusing Windows.UI;\n\n\
         public sealed class VariableResources : ResourceDictionary\n{\n    public VariableResources()\n    {\n",
    );
    out.push_str(&plain);
    if themed.iter().any(|t| !t.is_empty()) {
        for (t, name) in ["Light", "Dark"].iter().enumerate() {
            let local = name.to_ascii_lowercase();
            out.push_str(&format!(
                "        var {local} = new ResourceDictionary();\n{}        ThemeDictionaries[\"{name}\"] = {local};\n",
                themed[t]
            ));
        }
    }
    out.push_str("    }\n}\n");
    out
}

/// The destination collection, mode and mode name when importing into one column.
fn import_target(doc: &Document, p: &Value) -> Result<Option<(CollectionId, ModeId, String)>> {
    let cmd = "variable.import";
    match p.get("collection") {
        Some(c) => {
            let c = c.as_str().ok_or_else(|| bad(cmd, "`collection`: a collection id or name"))?;
            let coll = doc.variables.collection(c).filter(|x| !is_remote_collection(doc, &x.id)).ok_or_else(|| bad(cmd, "no such collection"))?;
            let m =
                p.get("mode").and_then(Value::as_str).and_then(|m| coll.find_mode(m)).ok_or_else(|| bad(cmd, "`mode`: a mode of the collection"))?;
            Ok(Some((coll.id.clone(), m.id.clone(), m.name.clone())))
        }
        None if p.get("mode").is_some() => Err(bad(cmd, "`mode` needs a `collection`")),
        None => Ok(None),
    }
}

fn import(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "variable.import";
    let v = super::file::variables_param(cmd, p, true)?
        .ok_or_else(|| bad(cmd, "`variables` (the variables JSON: an object, JSON text or a path) required"))?;
    let doc = s.doc_mut()?;
    let target = import_target(doc, p)?;
    let tokens = figcraft_format::dtcg::is_tokens(&v);
    let read = if tokens {
        // A collection that lists no modes fills the target mode, else the default mode of this
        // file's collection of its name.
        let default_mode = |name: &str| match &target {
            Some((_, _, mode)) => Some(mode.clone()),
            None => doc.variables.collections.iter().find(|c| c.name == name)?.modes.first().map(|m| m.name.clone()),
        };
        figcraft_format::dtcg::import(&v, doc.color_profile, &default_mode)
    } else {
        figcraft_format::rest::read_variables(&v)
    };
    let (src, mut warnings) = read.ok_or_else(|| bad(cmd, "not a variables JSON or design tokens file"))?;
    let before_vars = doc.variables.collections.iter().any(|c| c.extends.is_some()).then(|| doc.variables.clone());
    // Imported collection → (this file's collection, imported mode → its mode).
    let mut colls: BTreeMap<CollectionId, (CollectionId, BTreeMap<ModeId, ModeId>)> = BTreeMap::new();
    let mut added_colls = 0usize;
    for c in &src.collections {
        if let Some((cid, mid, name)) = &target {
            // Every collection's mode of the target's name, else its first, fills the target mode.
            if let Some(m) = c.modes.iter().find(|m| m.name == *name).or(c.modes.first()) {
                colls.insert(c.id.clone(), (cid.clone(), BTreeMap::from([(m.id.clone(), mid.clone())])));
            }
            continue;
        }
        // Never a library copy (read-only) or an extended collection (its modes are inherited).
        let same = doc.variables.collections.iter().find(|x| x.name == c.name && x.extends.is_none() && !is_remote_collection(doc, &x.id));
        let cid = match same.map(|x| x.id.clone()) {
            Some(id) => id,
            None => {
                let id = doc.new_collection_id();
                let name = super::variables::free_collection_name(doc, &c.name);
                doc.variables.collections.push(Collection { id: id.clone(), name, modes: Vec::new(), extends: None });
                added_colls += 1;
                id
            }
        };
        let mut modes = BTreeMap::new();
        for m in &c.modes {
            let coll = doc.variables.collections.iter().find(|x| x.id == cid);
            let mid = match coll.and_then(|x| x.modes.iter().find(|y| y.name == m.name)) {
                Some(y) => y.id.clone(),
                None => {
                    let first = coll.and_then(|x| x.default_mode()).cloned();
                    let Some(id) = doc.new_mode_id(&cid) else { continue };
                    if let Some(x) = doc.variables.collections.iter_mut().find(|x| x.id == cid) {
                        x.modes.push(Mode { id: id.clone(), name: m.name.clone() });
                    }
                    // Its variables start with their default mode's values (as with variable.addMode).
                    for var in doc.variables.variables.iter_mut().filter(|x| x.collection == cid) {
                        if let Some(val) = first.as_ref().and_then(|f| var.values.get(f)).cloned() {
                            var.values.insert(id.clone(), val);
                        }
                    }
                    id
                }
            };
            modes.insert(m.id.clone(), mid);
        }
        colls.insert(c.id.clone(), (cid, modes));
    }
    if target.is_some() {
        let mut names = BTreeSet::new();
        if let Some(v) = src.variables.iter().find(|v| colls.contains_key(&v.collection) && !names.insert(&v.name)) {
            return Err(bad(cmd, format!("ambiguous import: multiple source variables named `{}` target the same mode", v.name)));
        }
    }
    // Every variable's id here first (aliases point at any of them), then the values.
    let mut ids: BTreeMap<VariableId, VariableId> = BTreeMap::new();
    let mut added = 0usize;
    let mut updated = 0usize;
    for v in &src.variables {
        let Some((cid, _)) = colls.get(&v.collection) else { continue };
        match doc.variables.variables.iter().find(|x| x.collection == *cid && x.name == v.name) {
            Some(x) if x.kind != v.kind => {
                warnings.push(format!("`{}` is a {} variable in this file: the {} one was skipped", v.name, x.kind.id(), v.kind.id()));
            }
            Some(x) => {
                ids.insert(v.id.clone(), x.id.clone());
                updated += 1;
            }
            None => {
                let id = doc.new_variable_id();
                let blank = Variable {
                    id: id.clone(),
                    collection: cid.clone(),
                    values: BTreeMap::new(),
                    extends: None,
                    overrides: BTreeSet::new(),
                    ..v.clone()
                };
                doc.variables.variables.push(blank);
                ids.insert(v.id.clone(), id);
                added += 1;
            }
        }
    }
    for v in &src.variables {
        let (Some(local), Some((cid, modes))) = (ids.get(&v.id), colls.get(&v.collection)) else { continue };
        for (m, val) in &v.values {
            let Some(lm) = modes.get(m) else { continue };
            let val = match val {
                VariableValue::Alias(a) => {
                    let Some(var) = doc.variables.variables.iter().find(|x| x.id == *local) else { continue };
                    let target = ids.get(a).ok_or_else(|| "its alias target wasn't imported".to_string());
                    match target.and_then(|t| super::variables::alias_target_by_id(&doc.variables, var, t)) {
                        Ok(t) => VariableValue::Alias(t),
                        Err(e) => {
                            warnings.push(format!("`{}`: {e}", v.name));
                            continue;
                        }
                    }
                }
                other => other.clone(),
            };
            // An inherited variable's value: the parent's resets the override, any other overrides it.
            let vars = &doc.variables;
            let inherited = vars
                .get_by_id(local)
                .and_then(|x| x.extends.as_ref())
                .and_then(|e| vars.get_by_id(e))
                .map(|parent| parent.values.get(lm) == Some(&val));
            if let Some(slot) = doc.variables.variables.iter_mut().find(|x| x.id == *local) {
                if inherited == Some(true) {
                    slot.overrides.remove(lm);
                } else if inherited == Some(false) {
                    slot.overrides.insert(lm.clone());
                }
                slot.values.insert(lm.clone(), val);
            }
        }
        // A value in every mode of its collection: modes the JSON lacks take the default mode's
        // (a new variable whose values all failed starts like one made with variable.create).
        let all: Vec<ModeId> =
            doc.variables.collections.iter().find(|x| x.id == *cid).map(|x| x.modes.iter().map(|m| m.id.clone()).collect()).unwrap_or_default();
        if let Some(slot) = doc.variables.variables.iter_mut().find(|x| x.id == *local) {
            let first = all.iter().find_map(|m| slot.values.get(m)).cloned().unwrap_or_else(|| VariableValue::default_for(slot.kind));
            for m in all {
                slot.values.entry(m).or_insert_with(|| first.clone());
            }
        }
    }
    if let Some(before) = before_vars
        && let Err(e) = super::variables::validate_import_extensions(cmd, &before, &doc.variables)
    {
        doc.variables = before;
        return Err(e);
    }
    let (styles_added, styles_updated) = match v.get("textStyles").filter(|_| !tokens && target.is_none()) {
        Some(entries) => import_text_styles(doc, entries, &ids, &mut warnings),
        None => (0, 0),
    };
    Ok(json!({
        "collections": added_colls, "variables": added, "updated": updated,
        "styles": {"added": styles_added, "updated": styles_updated}, "warnings": warnings
    }))
}
