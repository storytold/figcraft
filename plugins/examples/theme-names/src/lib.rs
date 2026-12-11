//! Theme Studio names: checks layer names against the Huawei Theme Studio prefixes
//! (`bg_` background, `time_` clock, `date_`, `comp_` complications, `hand_` hands,
//! `aod_` always-on-display, `label_` free label) on the selection — or on the whole
//! current page when nothing is selected. Checking only logs the findings and returns
//! them; fixing renames just the layers with a known suggested name (one undo step,
//! since one run is one undo step) and leaves the rest for manual naming.

use figcraft_plugin_sdk::{Event, Input, Result, Value, call, close_ui, entry, json, log, notify, show_ui};
use std::collections::HashSet;

/// Layers looked at in one run, at most (the `tidy-names` limit).
const MAX_LAYERS: usize = 10_000;

/// Findings logged per run, at most (a run logs at most 1,000 lines).
const MAX_REPORTED: usize = 900;

/// The prefixes a Theme Studio name may start with.
const VALID_PREFIXES: &[&str] = &["bg_", "time_", "date_", "comp_", "hand_", "aod_", "label_"];

/// Whole-name corrections: the cleaned-up name on the left becomes the right one.
/// The first-token rules in [`suggest`] cover longer names (`battery_arc` and the like).
const EXACT: &[(&str, &str)] = &[
    ("background", "bg_main"),
    ("backdrop", "bg_main"),
    ("wallpaper", "bg_main"),
    ("bg", "bg_main"),
    ("dial", "bg_dial"),
    ("time", "time_main"),
    ("clock", "time_clock"),
    ("saat", "time_main"),
    ("date", "date_main"),
    ("tarih", "date_main"),
    ("aod", "aod_main"),
    ("label", "label_main"),
    ("text", "label_text"),
    ("title", "label_title"),
    ("steps", "comp_steps"),
    ("step", "comp_steps"),
    ("step_count", "comp_steps"),
    ("steps_count", "comp_steps"),
    ("adim", "comp_steps"),
    ("heart", "comp_hr"),
    ("heartbeat", "comp_hr"),
    ("heart_rate", "comp_hr"),
    ("heart_beat", "comp_hr"),
    ("hr", "comp_hr"),
    ("bpm", "comp_hr"),
    ("pulse", "comp_hr"),
    ("nabiz", "comp_hr"),
    ("battery", "comp_battery"),
    ("batt", "comp_battery"),
    ("battery_level", "comp_battery"),
    ("pil", "comp_battery"),
    ("weather", "comp_weather"),
    ("hava_durumu", "comp_weather"),
    ("temperature", "comp_temperature"),
    ("temp", "comp_temperature"),
    ("sicaklik", "comp_temperature"),
    ("calories", "comp_calories"),
    ("calorie", "comp_calories"),
    ("kcal", "comp_calories"),
    ("cal", "comp_calories"),
    ("distance", "comp_distance"),
    ("stress", "comp_stress"),
    ("spo2", "comp_spo2"),
    ("oxygen", "comp_spo2"),
    ("sleep", "comp_sleep"),
    ("weekday", "date_weekday"),
    ("day", "date_day"),
    ("month", "date_month"),
    ("year", "date_year"),
    ("hourhand", "hand_hour"),
    ("minutehand", "hand_minute"),
    ("secondhand", "hand_second"),
    ("akrep", "hand_hour"),
    ("yelkovan", "hand_minute"),
    ("saniye", "hand_second"),
];

/// One layer whose name breaks the convention.
struct Finding {
    id: u64,
    name: String,
    problem: String,
    suggested: Option<String>,
}

/// A scan's outcome: how many layers were looked at, and those whose names break the rules.
struct Scan {
    checked: usize,
    findings: Vec<Finding>,
    truncated: bool,
    whole_page: bool,
}

/// `name` as lower snake_case ASCII, with no trailing "copy" left by duplicating.
fn slugify(name: &str) -> String {
    let mut words: Vec<&str> = name.split_whitespace().collect();
    loop {
        match words.as_slice() {
            [_, .., "copy"] => {
                words.pop();
            }
            [_, .., "copy", n] if n.chars().all(|c| c.is_ascii_digit()) => {
                words.truncate(words.len() - 2);
            }
            _ => break,
        }
    }
    let mut out = String::new();
    for ch in words.join(" ").chars() {
        push_slug_char(&mut out, ch);
    }
    out.trim_end_matches('_').to_string()
}

/// One character into the slug: ASCII letters/digits stay (lower-cased), accented and
/// Turkish letters lose their marks, anything else becomes a `_` separator.
fn push_slug_char(out: &mut String, ch: char) {
    // 'İ'.to_lowercase() is 'i' plus a combining dot; the ASCII letter is what we keep.
    let c = ch.to_lowercase().next().unwrap_or(ch);
    if c.is_ascii_alphanumeric() {
        out.push(c);
        return;
    }
    if let Some(ascii) = unmarked(c) {
        out.push_str(ascii);
        return;
    }
    if !out.is_empty() && !out.ends_with('_') {
        out.push('_');
    }
}

/// The ASCII spelling of an accented letter (Turkish included), or `None`.
fn unmarked(c: char) -> Option<&'static str> {
    Some(match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => "a",
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => "c",
        'ď' | 'đ' | 'ð' => "d",
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => "e",
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => "g",
        'ĥ' | 'ħ' => "h",
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => "i",
        'ĵ' => "j",
        'ķ' => "k",
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => "l",
        'ñ' | 'ń' | 'ņ' | 'ň' | 'ŋ' => "n",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => "o",
        'ŕ' | 'ř' | 'ŗ' => "r",
        'ś' | 'ŝ' | 'ş' | 'š' | 'ș' => "s",
        'ß' => "ss",
        'ţ' | 'ť' | 'ŧ' | 'ț' => "t",
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => "u",
        'ý' | 'ÿ' | 'ŷ' => "y",
        'ź' | 'ż' | 'ž' => "z",
        'æ' => "ae",
        'œ' => "oe",
        _ => return None,
    })
}

/// Whether the cleaned-up name starts with a valid prefix and has something after it.
fn has_valid_prefix(slug: &str) -> bool {
    VALID_PREFIXES.iter().any(|p| slug.strip_prefix(p).is_some_and(|rest| !rest.is_empty()))
}

/// The known correction for a cleaned-up name with no valid prefix, if there is one.
fn suggest(slug: &str) -> Option<String> {
    if let Some(to) = EXACT.iter().find(|e| e.0 == slug).map(|e| e.1) {
        return Some(to.to_string());
    }
    if let Some(hand) = hand_suggestion(slug) {
        return Some(hand);
    }
    let (first, rest) = match slug.split_once('_') {
        Some((first, rest)) => (first, Some(rest)),
        None => (slug, None),
    };
    let with_rest = |prefix: &str, canonical: &str| match rest {
        Some(rest) => format!("{prefix}{canonical}_{rest}"),
        None => format!("{prefix}{canonical}"),
    };
    Some(match first {
        "background" | "backdrop" | "wallpaper" | "bg" => match rest {
            Some(rest) => format!("bg_{rest}"),
            None => "bg_main".to_string(),
        },
        "dial" => match rest {
            Some(rest) => format!("bg_dial_{rest}"),
            None => "bg_dial".to_string(),
        },
        "steps" | "step" | "adim" => with_rest("comp_", "steps"),
        "heart" | "heartbeat" | "hr" | "bpm" | "pulse" | "nabiz" => with_rest("comp_", "hr"),
        "battery" | "batt" | "pil" => with_rest("comp_", "battery"),
        "weather" | "hava" => with_rest("comp_", "weather"),
        "temperature" | "temp" | "sicaklik" => with_rest("comp_", "temperature"),
        "calories" | "calorie" | "kcal" | "cal" => with_rest("comp_", "calories"),
        "distance" => with_rest("comp_", "distance"),
        "stress" => with_rest("comp_", "stress"),
        "spo2" | "oxygen" => with_rest("comp_", "spo2"),
        "sleep" => with_rest("comp_", "sleep"),
        "text" => with_rest("label_", "text"),
        "title" => with_rest("label_", "title"),
        _ => return None,
    })
}

/// `hour_hand` (and `my_minute_hand`) becomes `hand_hour` (resp. `hand_minute`).
fn hand_suggestion(slug: &str) -> Option<String> {
    let head = slug.strip_suffix("_hand")?;
    let token = head.rsplit('_').next().unwrap_or(head);
    let canonical = match token {
        "hour" | "akrep" => "hour",
        "minute" | "min" | "yelkovan" => "minute",
        "second" | "sec" | "saniye" => "second",
        _ => return None,
    };
    Some(format!("hand_{canonical}"))
}

/// Why `name` breaks the convention and what it should become — `None` when it is fine.
fn analyze(name: &str) -> Option<(String, Option<String>)> {
    if name.trim().is_empty() {
        return Some(("empty name".to_string(), None));
    }
    let slug = slugify(name);
    if slug.is_empty() {
        return Some(("name has no letters or digits to keep".to_string(), None));
    }
    let valid = has_valid_prefix(&slug);
    let mut problems = Vec::new();
    if !valid {
        problems.push("no valid prefix (bg_/time_/date_/comp_/hand_/aod_/label_)");
    }
    if name != slug {
        problems.push("not lower snake_case (spaces, capitals, special chars, or a `copy` suffix)");
    }
    if problems.is_empty() {
        return None;
    }
    let suggested = if valid { Some(slug) } else { suggest(&slug) };
    Some((problems.join("; "), suggested))
}

/// Every layer in scope (the selection, or the whole page), depth first, with its name.
fn scan(selection: &[u64], children: bool, force_page: bool) -> Result<Scan> {
    let whole_page = force_page || selection.is_empty();
    let mut layers: Vec<(u64, String)> = Vec::new();
    let mut truncated = false;
    if whole_page {
        // `node.find` with no root looks on the current page; other pages are out of reach.
        let found = call("node.find", &json!({"limit": MAX_LAYERS}))?;
        let ids: Vec<u64> = found["ids"].as_array().map(|a| a.iter().filter_map(Value::as_u64).collect()).unwrap_or_default();
        truncated = found["total"].as_u64().is_some_and(|total| total > ids.len() as u64);
        for id in ids {
            if layers.len() >= MAX_LAYERS {
                truncated = true;
                break;
            }
            let node = call("node.get", &json!({"id": id}))?;
            layers.push((id, node["name"].as_str().unwrap_or_default().to_string()));
        }
    } else {
        // Depth first, in layer order: the stack takes the children reversed.
        let mut stack: Vec<u64> = selection.iter().rev().copied().collect();
        let mut seen: HashSet<u64> = HashSet::new();
        while let Some(id) = stack.pop() {
            if !seen.insert(id) {
                continue;
            }
            if layers.len() >= MAX_LAYERS {
                truncated = true;
                break;
            }
            let node = call("node.get", &json!({"id": id}))?;
            if children && let Some(children) = node["children"].as_array() {
                stack.extend(children.iter().rev().filter_map(|c| c["id"].as_u64()));
            }
            layers.push((id, node["name"].as_str().unwrap_or_default().to_string()));
        }
    }
    let checked = layers.len();
    let findings =
        layers.into_iter().filter_map(|(id, name)| analyze(&name).map(|(problem, suggested)| Finding { id, name, problem, suggested })).collect();
    Ok(Scan { checked, findings, truncated, whole_page })
}

/// The findings, one log line each (details stop at [`MAX_REPORTED`]).
fn report(scan: &Scan) {
    log(&format!(
        "theme-names: scope={} checked={} findings={}{}",
        if scan.whole_page { "page" } else { "selection" },
        scan.checked,
        scan.findings.len(),
        if scan.truncated { " (truncated)" } else { "" }
    ));
    for finding in scan.findings.iter().take(MAX_REPORTED) {
        match &finding.suggested {
            Some(suggested) => {
                log(&format!("theme-names: id {} {name:?} -> {suggested:?} ({problem})", finding.id, name = finding.name, problem = finding.problem))
            }
            None => {
                log(&format!("theme-names: id {} {name:?}: {problem} (no suggestion)", finding.id, name = finding.name, problem = finding.problem))
            }
        }
    }
    if scan.findings.len() > MAX_REPORTED {
        log(&format!("theme-names: …and {} more findings (see the returned JSON)", scan.findings.len() - MAX_REPORTED));
    }
}

/// One line on a scan: how much was checked, how much is wrong, how much can be fixed.
fn summary(scan: &Scan) -> String {
    let fixable = scan.findings.iter().filter(|f| f.suggested.is_some()).count();
    format!(
        "Checked {} layer(s) on the {}: {} problem(s), {} with a suggestion{}",
        scan.checked,
        if scan.whole_page { "page" } else { "selection" },
        scan.findings.len(),
        fixable,
        if scan.truncated { " (truncated at 10,000 layers)" } else { "" }
    )
}

/// The findings as the run's result.
fn findings_json(scan: &Scan) -> Value {
    json!({
        "checked": scan.checked,
        "wholePage": scan.whole_page,
        "truncated": scan.truncated,
        "totalFindings": scan.findings.len(),
        "findings": scan.findings.iter().take(MAX_REPORTED).map(|f| json!({
            "id": f.id,
            "name": f.name,
            "problem": f.problem,
            "suggested": f.suggested.as_deref(),
        })).collect::<Vec<_>>(),
    })
}

/// Check only: log and return the findings, rename nothing.
fn do_check(selection: &[u64], children: bool, whole_page: bool) -> Result<Value> {
    let scan = scan(selection, children, whole_page)?;
    report(&scan);
    notify(&format!("{} — nothing renamed", summary(&scan)));
    Ok(findings_json(&scan))
}

/// Fix: rename the layers with a suggestion (one undo step for the run), log each
/// rename, and leave the rest reported but untouched.
fn do_fix(selection: &[u64], children: bool, whole_page: bool) -> Result<Value> {
    let scan = scan(selection, children, whole_page)?;
    report(&scan);
    let mut renamed = 0;
    for finding in &scan.findings {
        if let Some(suggested) = &finding.suggested {
            call("object.rename", &json!({"ids": [finding.id], "name": suggested}))?;
            log(&format!("theme-names: renamed id {} {name:?} -> {suggested:?}", finding.id, name = finding.name));
            renamed += 1;
        }
    }
    let unresolved = scan.findings.len() - renamed;
    notify(&format!("Renamed {renamed} layer(s) in one undo step; {unresolved} problem(s) need a manual name"));
    Ok(json!({"checked": scan.checked, "renamed": renamed, "unresolved": unresolved, "truncated": scan.truncated}))
}

/// Show the panel with `note` at the top and the other fields as in `values` (null: defaults).
fn panel(note: &str, values: &Value) -> Result<Value> {
    show_ui(&json!({"title": "Theme Studio names", "controls": [
        {"type": "note", "label": note},
        {"type": "boolean", "name": "children", "label": "Include layers inside the selection", "value": values["children"].as_bool().unwrap_or(true)},
        {"type": "boolean", "name": "wholePage", "label": "Whole current page (not just the selection)", "value": values["wholePage"].as_bool().unwrap_or(false)},
        {"type": "button", "name": "check", "label": "Check only (log findings, rename nothing)"},
        {"type": "button", "name": "fix", "label": "Fix suggested names (one undo step)"},
        {"type": "button", "name": "close", "label": "Close"}
    ]}))?;
    Ok(Value::Null)
}

/// A button pressed in the panel. Check shows its summary in the panel before Fix can
/// rename anything; neither button acts without the user's press.
fn on_event(selection: &[u64], event: Event) -> Result<Value> {
    let children = event.values["children"].as_bool().unwrap_or(true);
    let whole_page = event.values["wholePage"].as_bool().unwrap_or(false);
    match event.control.as_str() {
        "check" => {
            let scan = scan(selection, children, whole_page)?;
            report(&scan);
            panel(&format!("{} Nothing renamed yet — see the plugin log. Fix applies only the suggestions.", summary(&scan)), &event.values)?;
            Ok(findings_json(&scan))
        }
        "fix" => {
            let result = do_fix(selection, children, whole_page)?;
            panel(
                &format!(
                    "Renamed {} layer(s) (one undo step); {} problem(s) need manual names. See the plugin log.",
                    result["renamed"].as_u64().unwrap_or(0),
                    result["unresolved"].as_u64().unwrap_or(0)
                ),
                &event.values,
            )?;
            Ok(result)
        }
        "close" => {
            close_ui();
            Ok(Value::Null)
        }
        _ => Ok(Value::Null),
    }
}

fn run(input: Input) -> Result<Value> {
    if let Some(event) = input.event {
        return on_event(&input.selection, event);
    }
    match input.command.as_str() {
        "panel" => panel(
            "Check first: findings go to the plugin log and nothing is renamed. Fix then renames only layers with a known suggestion, in one undo step. No selection means the whole current page.",
            &Value::Null,
        ),
        "fix" => do_fix(&input.selection, input.bool("children").unwrap_or(true), input.bool("wholePage").unwrap_or(false)),
        _ => do_check(&input.selection, input.bool("children").unwrap_or(true), input.bool("wholePage").unwrap_or(false)),
    }
}

entry!(run);

#[cfg(test)]
mod tests {
    use super::{analyze, slugify};

    /// What `name` would be renamed to, if anything (the fix's suggestion).
    fn fix(name: &str) -> Option<String> {
        analyze(name).and_then(|(_, suggested)| suggested)
    }

    #[test]
    fn valid_names_pass() {
        for name in [
            "bg_dial",
            "time_digital",
            "date_main",
            "comp_steps",
            "comp_hr",
            "comp_battery",
            "comp_weather",
            "hand_hour",
            "hand_minute_aod",
            "aod_bg",
            "label_title",
            "bg_dial_aod",
        ] {
            assert!(analyze(name).is_none(), "{name} should be fine");
        }
    }

    #[test]
    fn known_names_get_their_prefix() {
        assert_eq!(fix("background"), Some("bg_main".into()));
        assert_eq!(fix("Background copy"), Some("bg_main".into()));
        assert_eq!(fix("steps"), Some("comp_steps".into()));
        assert_eq!(fix("Steps copy 2"), Some("comp_steps".into()));
        assert_eq!(fix("heart"), Some("comp_hr".into()));
        assert_eq!(fix("heart rate"), Some("comp_hr".into()));
        assert_eq!(fix("hr"), Some("comp_hr".into()));
        assert_eq!(fix("battery"), Some("comp_battery".into()));
        assert_eq!(fix("battery_arc"), Some("comp_battery_arc".into()));
        assert_eq!(fix("weather"), Some("comp_weather".into()));
        assert_eq!(fix("hour hand"), Some("hand_hour".into()));
        assert_eq!(fix("Minute Hand"), Some("hand_minute".into()));
        assert_eq!(fix("second_hand"), Some("hand_second".into()));
        assert_eq!(fix("adım sayısı"), Some("comp_steps_sayisi".into()));
        assert_eq!(fix("pil"), Some("comp_battery".into()));
        assert_eq!(fix("saat"), Some("time_main".into()));
    }

    #[test]
    fn tidyable_names_only_need_the_slug() {
        assert_eq!(fix("BG Dial"), Some("bg_dial".into()));
        assert_eq!(fix("Comp Weather Icon"), Some("comp_weather_icon".into()));
        assert_eq!(fix("HAND_HOUR"), Some("hand_hour".into()));
        assert_eq!(fix("aod dial"), Some("aod_dial".into()));
    }

    #[test]
    fn unknown_names_are_reported_without_a_guess() {
        assert_eq!(fix("Rectangle 12"), None);
        assert_eq!(fix(""), None);
        assert_eq!(fix("   "), None);
        let (problem, _) = analyze("Rectangle 12").unwrap_or_default();
        assert!(problem.contains("no valid prefix"), "{problem}");
        assert_eq!(slugify("  BG   Dial copy 2 "), "bg_dial");
        assert_eq!(slugify("adım sayısı"), "adim_sayisi");
        assert_eq!(slugify("Battery %"), "battery");
        assert_eq!(slugify("copy"), "copy", "a name that is only `copy` stays");
    }
}
