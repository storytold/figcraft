//! Step references in `command.batch`: a step's params can use what an earlier step returned.
//!
//! `{"$step": n}` stands for the `id` in the result of step `n` (zero-based), and `{"$ref": "name"}`
//! for the `id` in the result of the step that called itself `name` with `"as": "name"`. Either
//! takes a `field`, a key of that result or a slash path into it (`ids/0`, `map/3`, `bounds/x`), the
//! way `variable.bind` names `fills/0/color`. The CLI's script runner resolves its steps the same way.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value};

use crate::{Result, bad};

/// Deepest params nesting the resolver walks before giving up.
const MAX_DEPTH: usize = 64;

/// How much referenced data (values and string bytes) the params of one step may copy in.
const MAX_EXPANDED: usize = 8 << 20;

/// What copying `v` costs: its values and string bytes, counting stops past `limit`.
fn weight(v: &Value, limit: usize) -> usize {
    let mut total = 0usize;
    let mut stack = vec![v];
    while let Some(v) = stack.pop() {
        total += 1;
        match v {
            Value::String(s) => total += s.len(),
            // Checked before they are queued, so a huge list can't grow the worklist past the limit.
            Value::Array(a) => {
                if total + a.len() > limit {
                    return total + a.len();
                }
                stack.extend(a);
            }
            Value::Object(o) => {
                total += o.keys().map(String::len).sum::<usize>();
                if total + o.len() > limit {
                    return total + o.len();
                }
                stack.extend(o.values());
            }
            _ => {}
        }
        if total > limit {
            return total;
        }
    }
    total
}

/// One step of a batch: a command, its params and the name later steps can call it by.
#[derive(Clone, Debug, PartialEq)]
pub struct BatchStep {
    pub command: String,
    pub params: Value,
    /// The step's `as`, for `{"$ref": name}` in later steps.
    pub name: Option<String>,
}

impl BatchStep {
    /// A step without a name.
    pub fn new(command: impl Into<String>, params: Value) -> Self {
        Self { command: command.into(), params, name: None }
    }
}

/// A step's `as` (`step` is its index, for the error): `None` when it has none.
pub fn step_name(step: usize, json: &Value) -> Result<Option<String>> {
    match json.get("as") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(name)) if !name.is_empty() => Ok(Some(name.clone())),
        Some(_) => Err(bad("command.batch", format!("step {step}: `as` must be a name (a non-empty string)"))),
    }
}

/// Whether a batch's `onError` (in its `params`) is `"continue"`; omitted or null is `"abort"`.
pub fn continues_on_error(params: &Value) -> Result<bool> {
    match crate::params::get(params, "onError") {
        None => Ok(false),
        Some(Value::String(mode)) if mode == "abort" => Ok(false),
        Some(Value::String(mode)) if mode == "continue" => Ok(true),
        Some(_) => Err(bad("command.batch", "`onError` must be \"abort\" or \"continue\"")),
    }
}

/// Step `step` of a `command.batch`'s `commands`, `json` as written. Any step that fails here fails
/// the whole batch before it runs.
pub fn parse_step(step: usize, json: &Value) -> Result<BatchStep> {
    let cmd = json.get("command").and_then(Value::as_str).ok_or_else(|| bad("command.batch", format!("step {step} has no `command`")))?;
    refuse_unknown_step_keys(step, json)?;
    let params = json.get("params").cloned().unwrap_or(serde_json::json!({}));
    Ok(BatchStep { name: step_name(step, json)?, ..BatchStep::new(cmd, params) })
}

/// Refuse a step key other than `command`, `params` and `as` (`step` is its index, for the
/// error): `args` in place of `params` would run the command without them.
pub fn refuse_unknown_step_keys(step: usize, json: &Value) -> Result<()> {
    let Some(o) = json.as_object() else { return Ok(()) };
    let unknown: Vec<String> = o.keys().filter(|k| !matches!(k.as_str(), "command" | "params" | "as")).map(|k| format!("`{k}`")).collect();
    if unknown.is_empty() {
        return Ok(());
    }
    let s = if unknown.len() == 1 { "" } else { "s" };
    Err(bad("command.batch", format!("step {step}: unknown key{s} {} (a step takes command, params and as)", unknown.join(", "))))
}

/// The steps of one batch run so far: their results, and which step each `as` name belongs to.
/// A nested `command.batch` step gets its own scope, so its references are to its own steps.
#[derive(Clone, Debug, Default)]
pub struct BatchScope {
    names: HashMap<String, usize>,
    results: Vec<Value>,
    failed: HashSet<usize>,
    /// The plugin panels each step's result reports, kept out of the results that references read.
    reported: Vec<Option<crate::plugins::Reported>>,
    /// The first failed step the last [`Self::resolve`] met a reference to (and how the reference
    /// named it), until taken.
    blocked: std::cell::RefCell<Option<(usize, String)>>,
}

impl BatchScope {
    /// The scope for running `steps`. Two steps with the same name fail here, before any step runs.
    pub fn new(steps: &[BatchStep]) -> Result<Self> {
        let mut names = HashMap::new();
        for (i, step) in steps.iter().enumerate() {
            let Some(name) = &step.name else { continue };
            if let Some(first) = names.insert(name.clone(), i) {
                return Err(bad("command.batch", format!("step {i}: `as` \"{name}\" is already step {first}'s name")));
            }
        }
        Ok(Self { names, results: Vec::with_capacity(steps.len()), failed: HashSet::new(), reported: Vec::new(), blocked: Default::default() })
    }

    /// The results of the steps run so far, in order (failed slots hold null).
    pub fn results(&self) -> &[Value] {
        &self.results
    }

    pub fn into_results(self) -> Vec<Value> {
        self.results
    }

    /// The index of the step that runs next.
    pub fn next_step(&self) -> usize {
        self.results.len()
    }

    /// Record the next step's result, for a caller that ran it itself.
    pub fn push(&mut self, result: Value) {
        self.push_reporting(result, None);
    }

    /// Record the next step's result, and the plugin panels it reports.
    pub(crate) fn push_reporting(&mut self, result: Value, reported: Option<crate::plugins::Reported>) {
        self.results.push(result);
        self.reported.push(reported);
    }

    /// Record that the next step failed: a reference to it fails as one to a failed step.
    pub fn push_failed(&mut self) {
        // Keep positions even after a failure; a successful null result is not a failed step.
        self.failed.insert(self.next_step());
        self.results.push(Value::Null);
        self.reported.push(None);
    }

    /// The failed step whose reference made the last [`Self::resolve`] fail, if that was why.
    pub(crate) fn take_blocked(&self) -> Option<usize> {
        self.blocked.take().map(|(n, _)| n)
    }

    /// When `v` is a valid reference into the result of a step that failed: whether it names a
    /// layer id there (its `id`, or a path that ends in one: `children/0/id`, `ids/2`).
    pub(crate) fn failed_reference(&self, v: &Value) -> Option<bool> {
        let Value::Object(o) = v else { return None };
        if !(o.contains_key("$step") || o.contains_key("$ref")) {
            return None;
        }
        let (before, mut left) = (self.blocked.take(), MAX_EXPANDED);
        let failed = self.reference(o, &mut left).is_ok() && self.blocked.borrow().is_some();
        *self.blocked.borrow_mut() = before;
        let names_an_id = |field: &str| {
            let mut segs = field.rsplit('/');
            let last = segs.next().unwrap_or_default();
            last == "id" || last.parse::<usize>().is_ok() && segs.next() == Some("ids")
        };
        // `reference` refused a `field` that isn't a string.
        failed.then(|| o.get("field").and_then(Value::as_str).is_none_or(names_an_id))
    }

    /// The plugin panels the steps' results report, one entry per step.
    pub(crate) fn reported(&self) -> Vec<Option<crate::plugins::Reported>> {
        self.reported.clone()
    }

    /// `params` of the next step with every reference in it replaced. A mistake of the params' own
    /// is reported before a reference to a failed step, which would hide it.
    pub(crate) fn resolve(&self, params: &Value) -> Result<Value> {
        let mut left = MAX_EXPANDED;
        self.blocked.take();
        let resolved = self.resolve_in(params, 0, &mut left);
        if resolved.is_err() {
            self.blocked.take();
        }
        match &*self.blocked.borrow() {
            Some((_, who)) => Err(bad("command.batch", format!("step {}: references {who}, which failed", self.next_step()))),
            None => resolved,
        }
    }

    /// `left`: how much referenced data one step's params may still copy in.
    fn resolve_in(&self, v: &Value, depth: usize, left: &mut usize) -> Result<Value> {
        let step = self.next_step();
        if depth > MAX_DEPTH {
            return Err(bad("command.batch", format!("step {step}: params nest deeper than {MAX_DEPTH} levels")));
        }
        match v {
            Value::Object(o) if o.contains_key("$step") || o.contains_key("$ref") => self.reference(o, left),
            Value::Object(o) => {
                let mut out = Map::with_capacity(o.len());
                for (k, x) in o {
                    out.insert(k.clone(), self.resolve_in(x, depth + 1, left)?);
                }
                Ok(Value::Object(out))
            }
            Value::Array(a) => a.iter().map(|x| self.resolve_in(x, depth + 1, left)).collect::<Result<Vec<_>>>().map(Value::Array),
            _ => Ok(v.clone()),
        }
    }

    /// The value a `{"$step": n}` or `{"$ref": "name"}` object (with an optional `field`) stands for.
    fn reference(&self, o: &Map<String, Value>, left: &mut usize) -> Result<Value> {
        let step = self.next_step();
        let fail = |msg: String| bad("command.batch", format!("step {step}: {msg}"));
        let key = if o.contains_key("$step") { "$step" } else { "$ref" };
        if let Some(k) = o.keys().find(|k| *k != key && *k != "field") {
            return Err(fail(format!("a `{key}` reference takes only `field`, not `{k}`")));
        }
        let (n, who) = if key == "$step" {
            let n = o.get("$step").and_then(Value::as_u64).ok_or_else(|| fail("`$step` must be a step index (0, 1, …)".into()))?;
            let n = usize::try_from(n).ok().filter(|n| *n < step).ok_or_else(|| {
                let range = if step == 0 { "there is none before step 0".to_string() } else { format!("0 to {}", step - 1) };
                fail(format!("`$step` {n} must be an earlier step ({range})"))
            })?;
            (n, format!("step {n}"))
        } else {
            let name = o.get("$ref").and_then(Value::as_str).ok_or_else(|| fail("`$ref` must be a step name (a string)".into()))?;
            let n = *self.names.get(name).ok_or_else(|| fail(format!("`$ref` \"{name}\" names no step ({})", self.known_names())))?;
            if n >= step {
                return Err(fail(format!("`$ref` \"{name}\" is step {n}, not an earlier step")));
            }
            (n, format!("step {n} (\"{name}\")"))
        };
        let path = match o.get("field") {
            None => "id",
            Some(Value::String(f)) => f.as_str(),
            Some(_) => return Err(fail("`field` must be a string".into())),
        };
        if self.failed.contains(&n) {
            // Resolving goes on, for a mistake that fails the step whatever step `n` did.
            self.blocked.borrow_mut().get_or_insert((n, who));
            return Ok(Value::Null);
        }
        let result = self.results.get(n).ok_or_else(|| fail(format!("{who} has no result")))?;
        let value = lookup(result, path).map_err(|why| fail(format!("{who}'s result has no `{path}`{why}")))?;
        // Counted before copying: a few references to one big result can't multiply it.
        *left = left.checked_sub(weight(value, *left)).ok_or_else(|| fail("the references copy more than the batch may expand".into()))?;
        Ok(value.clone())
    }

    /// Most step names a missing-reference error lists.
    const NAME_HINTS: usize = 12;

    fn known_names(&self) -> String {
        let mut names: Vec<_> = self.names.iter().collect();
        names.sort_by_key(|(_, i)| **i);
        if names.is_empty() {
            return "no step has an `as` name".into();
        }
        // A few of them: the list is built for every missing reference and, with `onError:
        // continue`, kept for each, so a long table would cost its length per failed step.
        let list: Vec<_> = names.iter().take(Self::NAME_HINTS).map(|(name, i)| format!("\"{name}\" is step {i}")).collect();
        let more = names.len().saturating_sub(Self::NAME_HINTS);
        if more > 0 { format!("{}, {more} more", list.join(", ")) } else { list.join(", ") }
    }
}

/// `path` in `v`: a key as written, else a slash path (`ids/0`, `bounds/x`; a leading `/` as in
/// JSON Pointer is allowed). The error is the detail after "has no `path`".
fn lookup<'a>(v: &'a Value, path: &str) -> std::result::Result<&'a Value, String> {
    // A key as written first, so a key holding `/` still works as it did before paths.
    if let Some(x) = v.get(path) {
        return Ok(x);
    }
    let hint = if path.contains('.') && !path.contains('/') { " (paths use `/`, as in `ids/0`)" } else { "" };
    walk(v, path.strip_prefix('/').unwrap_or(path)).map_err(|why| format!("{why}{hint}"))
}

fn walk<'a>(v: &'a Value, path: &str) -> std::result::Result<&'a Value, String> {
    let mut cur = v;
    let mut walked = String::new();
    for seg in path.split('/') {
        let here = if walked.is_empty() { "the result".to_string() } else { format!("`{walked}`") };
        cur = match cur {
            Value::Object(o) => o.get(seg).ok_or_else(|| if walked.is_empty() { String::new() } else { format!(": {here} has no `{seg}`") })?,
            Value::Array(a) => match seg.parse::<usize>() {
                Ok(i) => a.get(i).ok_or_else(|| {
                    let items = if a.len() == 1 { "1 item".to_string() } else { format!("{} items", a.len()) };
                    format!(": {here} has {items}")
                })?,
                Err(_) => return Err(format!(": {here} is a list, so `{seg}` must be an index (0, 1, …)")),
            },
            _ => return Err(format!(": {here} is {}", kind(cur))),
        };
        if !walked.is_empty() {
            walked.push('/');
        }
        walked.push_str(seg);
    }
    Ok(cur)
}

fn kind(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "a list",
        Value::Object(_) => "an object",
    }
}

#[cfg(test)]
mod expansion_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn references_copy_a_bounded_amount_into_one_step() {
        let steps = [BatchStep::new("a", json!({})), BatchStep::new("b", json!({}))];
        let mut scope = BatchScope::new(&steps).unwrap();
        // A result of about 1 MB.
        scope.push(json!({"ids": vec!["x".repeat(1000); 1000]}));
        let refs = |n: usize| json!({"all": vec![json!({"$step": 0, "field": "ids"}); n]});
        assert!(scope.resolve(&refs(4)).is_ok());
        let err = scope.resolve(&refs(200)).unwrap_err().to_string();
        assert!(err.contains("more than the batch may expand"), "{err}");
    }

    #[test]
    fn a_huge_list_is_refused_before_it_is_queued() {
        assert!(weight(&json!(vec![0; 100_000]), 1000) > 1000);
        assert!(weight(&json!(vec![0; 10]), 1000) <= 1000);
    }
}
