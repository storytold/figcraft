//! Rename layers from their content in the window: what goes to the model, what of its answer is
//! kept, and that the Agent tab's composer is left as it was.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::rename_layers::{
    self as rl, Budget, CHUNK, Plan, SUMMARY_IDS, SUMMARY_KEYS, ask_all, current_names, eligible, name_layers, parse_names, summarize, tokens,
};

/// How the layers are cut for a model with the limits a connection starts with.
/// (None for a window too small: every helper below then gives nothing, which the tests catch.)
fn plan_of(layers: &[Value]) -> Option<Plan> {
    rl::plan(layers, Budget::default()).ok()
}

/// The parts of the layers the naming requests list ([`rl::chunks`]), for that model.
fn chunks(layers: &[Value]) -> Vec<&[Value]> {
    plan_of(layers).map(|p| rl::chunks(layers, &p)).unwrap_or_default()
}

/// The naming requests ([`rl::requests`]) for that model.
fn requests(layers: &[Value], summaries: &BTreeMap<u64, Vec<String>>) -> Vec<(String, BTreeSet<u64>)> {
    namings(layers, summaries).into_iter().map(|n| (n.prompt(), n.wanted)).collect()
}

/// The naming requests themselves, as [`ask_all`] takes them.
fn namings(layers: &[Value], summaries: &BTreeMap<u64, Vec<String>>) -> Vec<rl::Naming> {
    plan_of(layers).map(|p| rl::requests(layers, &p, summaries)).unwrap_or_default()
}

/// The context requests ([`rl::context_requests`]) for that model.
fn context_requests(layers: &[Value]) -> Vec<rl::ContextRequest> {
    plan_of(layers).and_then(|p| rl::context_requests(layers, &p).ok()).unwrap_or_default()
}

#[test]
fn only_names_for_the_requested_layers_are_read_from_an_answer() {
    let wanted: BTreeSet<u64> = [4, 7].into();
    let answer = "Here you go:\n```json\n{\"4\": \" Sign-in card \", \"7\": \"\", \"99\": \"Elsewhere\", \"x\": \"Junk\"}\n```";
    let names = parse_names(answer, &wanted);
    assert_eq!(names.into_iter().collect::<Vec<_>>(), vec![(4, "Sign-in card".to_string())]);
    assert!(parse_names("no JSON at all", &wanted).is_empty());
}

#[test]
fn every_layer_to_rename_goes_in_some_request_however_many_there_are() {
    let layers: Vec<Value> = (0..CHUNK as u64 * 3 + 7).map(|i| json!({"id": i, "rename": i % 2 == 1})).collect();
    let parts = chunks(&layers);
    assert!(parts.len() > 1 && parts.iter().all(|p| p.len() <= CHUNK));
    let sent: BTreeSet<u64> = parts.iter().flat_map(|p| eligible(p)).collect();
    assert_eq!(sent, eligible(&layers));
}

#[test]
fn an_answer_that_leaves_layers_out_is_asked_again_and_then_fails_the_whole_rename() {
    let layers: Vec<Value> = (0..CHUNK as u64 + 10).map(|i| json!({"id": i, "rename": true})).collect();
    let (parts, current) = (namings(&layers, &BTreeMap::new()), current_names(&layers));
    assert_eq!(parts.len(), 2);
    let all = |wanted: &BTreeSet<u64>| json!(wanted.iter().map(|id| (id.to_string(), json!("Card"))).collect::<serde_json::Map<_, _>>()).to_string();
    let partial = |wanted: &BTreeSet<u64>| json!({wanted.first().copied().unwrap_or(0).to_string(): "Card"}).to_string();

    // The second request's first answer leaves layers out; asked again, it names them all.
    let mut asked = Vec::new();
    let names = ask_all(&parts, &current, |request| {
        asked.push(request.to_string());
        let wanted = &parts.iter().find(|n| n.prompt() == request).expect("a request made").wanted;
        Ok(if asked.len() == 2 { partial(wanted) } else { all(wanted) })
    })
    .expect("the retry named them");
    assert_eq!(asked.len(), 3);
    assert_eq!(names.keys().copied().collect::<BTreeSet<_>>(), eligible(&layers));

    // Short twice, or not JSON: nothing of the rename is kept.
    let mut asked = 0;
    let failed = ask_all(&parts, &current, |request| {
        asked += 1;
        let wanted = &parts.iter().find(|n| n.prompt() == request).expect("a request made").wanted;
        Ok(if asked == 1 { all(wanted) } else { partial(wanted) })
    });
    assert!(failed.is_err(), "{failed:?}");
    assert_eq!(asked, 3, "asked once more, then given up");
    assert!(ask_all(&parts, &current, |_| Ok("Sure! Here are some names.".into())).is_err());
    assert_eq!(ask_all(&parts, &current, |_| Err("offline".into())), Err("offline".into()));
}

#[test]
fn an_answer_that_gives_a_layer_back_its_default_name_is_asked_again() {
    let layers = vec![json!({"id": 1, "name": "Rectangle 3", "rename": true}), json!({"id": 2, "name": "Frame 4", "rename": true})];
    let (parts, current) = (namings(&layers, &BTreeMap::new()), current_names(&layers));
    let mut asked = 0;
    let names = ask_all(&parts, &current, |_| {
        asked += 1;
        Ok(if asked == 1 { json!({"1": "Rectangle 3", "2": "Card"}) } else { json!({"1": "Background", "2": "Card"}) }.to_string())
    })
    .expect("named on the second try");
    assert_eq!(asked, 2);
    assert_eq!(names.get(&1).map(String::as_str), Some("Background"));
    assert!(ask_all(&parts, &current, |_| Ok(json!({"1": "Rectangle 3", "2": "Card"}).to_string())).is_err(), "echoed twice: nothing kept");
}

#[test]
fn a_container_is_asked_about_with_what_it_holds_even_beyond_its_request() {
    // A default-named frame whose default-named rectangles fill the first request; its heading
    // and its button come after them, in the next one.
    let mut layers = vec![json!({"id": 1, "kind": "frame", "name": "Frame 1", "rename": true})];
    layers.extend(
        (0..CHUNK as u64 + 5).map(|i| json!({"id": 100 + i, "kind": "rectangle", "name": format!("Rectangle {i}"), "parent": 1, "rename": true})),
    );
    layers.push(json!({"id": 900, "kind": "text", "name": "Checkout", "text": "Checkout", "parent": 1, "rename": false}));
    layers.push(json!({"id": 901, "kind": "instance", "name": "Button", "component": "Primary button", "parent": 1, "rename": false}));
    let parts = requests(&layers, &BTreeMap::new());
    assert!(parts.len() > 1);
    let (first, wanted) = &parts[0];
    assert!(wanted.contains(&1));
    assert!(!first.contains("\"id\":900"), "the heading itself is in another request");
    assert!(first.contains("Checkout") && first.contains("Primary button"), "the frame's request says what it holds");

    // However much it holds, the summary stays short.
    let mut big = vec![json!({"id": 1, "kind": "frame", "name": "Frame 1", "rename": true})];
    big.extend(
        (0..500u64).map(|i| json!({"id": 10 + i, "kind": "text", "text": format!("Line {i} {}", "x".repeat(200)), "parent": 1, "rename": false})),
    );
    let (asked, _) = &requests(&big, &BTreeMap::new())[0];
    let listed: Value = asked.split_once("Layers: ").and_then(|(_, l)| serde_json::from_str(l).ok()).unwrap_or_default();
    let frame = listed.as_array().and_then(|l| l.iter().find(|l| l["id"] == json!(1))).cloned().unwrap_or_default();
    let contains = frame["contains"].as_array().cloned().unwrap_or_default();
    assert!(!contains.is_empty() && contains.len() < 500, "a bounded summary: {}", contains.len());
    assert!(contains.iter().all(|e| e.as_str().is_some_and(|e| e.len() < 200)), "each entry cut short");
}

#[test]
fn a_summary_keeps_room_for_text_past_many_nearer_hand_given_names() {
    // Twenty hand-named rows sit nearest the frame; its only text comes after the first request.
    let mut layers = vec![json!({"id": 1, "kind": "frame", "name": "Frame 1", "rename": true})];
    layers.extend((0..20u64).map(|i| json!({"id": 10 + i, "kind": "frame", "name": format!("Row {i}"), "parent": 1, "rename": false})));
    layers.extend(
        (0..CHUNK as u64).map(|i| json!({"id": 100 + i, "kind": "rectangle", "name": format!("Rectangle {i}"), "parent": 1, "rename": true})),
    );
    layers.push(json!({"id": 900, "kind": "text", "name": "Order summary", "text": "Order summary", "parent": 1, "rename": false}));
    let (first, _) = &requests(&layers, &BTreeMap::new())[0];
    assert!(!first.contains("\"id\":900"), "the text itself is in another request");
    let listed: Value = first.split_once("Layers: ").and_then(|(_, l)| serde_json::from_str(l).ok()).unwrap_or_default();
    let frame = listed.as_array().and_then(|l| l.iter().find(|l| l["id"] == json!(1))).cloned().unwrap_or_default();
    let contains: Vec<&str> = frame["contains"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    assert_eq!(contains.first().copied(), Some("Order summary"), "text before hand-given names: {contains:?}");
    assert!(contains.iter().any(|e| e.starts_with("Row ")), "names fill the room left: {contains:?}");
    assert!(contains.len() < 20, "still bounded");
}

#[test]
fn an_override_past_many_generic_instances_reaches_the_request_naming_their_frame() {
    // A default-named frame holding generic Button instances, each labelled "Button"; the last
    // one says "Place order", in a part of the selection with nothing to rename.
    let mut layers = vec![json!({"id": 1, "kind": "frame", "name": "Frame 1", "rename": true})];
    for i in 0..CHUNK as u64 {
        let label = if i + 1 == CHUNK as u64 { "Place order" } else { "Button" };
        layers.push(json!({"id": 100 + 2 * i, "kind": "instance", "name": "Button", "component": "Button", "parent": 1, "rename": false}));
        layers.push(json!({"id": 101 + 2 * i, "kind": "text", "name": "Label", "text": label, "parent": 100 + 2 * i, "rename": false}));
    }
    assert!(chunks(&layers).len() == 1 && layers.len() > CHUNK, "the override's part names nothing");
    let (first, _) = &requests(&layers, &BTreeMap::new())[0];
    let listed: Value = first.split_once("Layers: ").and_then(|(_, l)| serde_json::from_str(l).ok()).unwrap_or_default();
    let last = 101 + 2 * (CHUNK as u64 - 1);
    assert!(listed.as_array().is_some_and(|l| !l.iter().any(|l| l["id"] == json!(last))), "the override itself is in no request");
    let frame = listed.as_array().and_then(|l| l.iter().find(|l| l["id"] == json!(1))).cloned().unwrap_or_default();
    let contains: Vec<&str> = frame["contains"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    assert!(contains.contains(&"Place order"), "{contains:?}");
    assert_eq!(contains.iter().filter(|e| **e == "Button").count(), 1, "each entry once: {contains:?}");
}

#[test]
fn every_part_no_request_lists_is_summed_up_for_the_request_naming_its_frame() {
    // A default-named frame holding a long list of instances, each with a label of its own; the
    // last one says "Place order", past hundreds of other labels, in parts with nothing to rename.
    let mut layers = vec![json!({"id": 1, "kind": "frame", "name": "Frame 1", "rename": true})];
    let n = 3 * CHUNK as u64;
    for i in 0..n {
        let label = if i + 1 == n { "Place order".to_string() } else { format!("Item {i}") };
        layers.push(json!({"id": 100 + 2 * i, "kind": "instance", "name": "Row", "component": "Row", "parent": 1, "rename": false}));
        layers.push(json!({"id": 101 + 2 * i, "kind": "text", "name": "Label", "text": label, "parent": 100 + 2 * i, "rename": false}));
    }
    let asked: BTreeSet<u64> = chunks(&layers).iter().flat_map(|c| c.iter()).filter_map(|l| l["id"].as_u64()).collect();
    let unlisted = layers.iter().filter(|l| l["text"].is_string() && !l["id"].as_u64().is_some_and(|id| asked.contains(&id))).count();
    assert!(unlisted > 40, "many distinct labels in no request before the override: {unlisted}");

    // Each part past the frame's own request is asked about once, for the frame that holds it.
    let context = context_requests(&layers);
    assert!(context.len() > 1 && context.iter().all(|c| c.phrases_for.values().any(|ups| ups.contains(&1))));
    let mut asked_about = 0;
    let summaries = summarize(&context, |request| {
        asked_about += 1;
        Ok(model_summaries(request, &layers, |texts| {
            if texts.iter().any(|t| t == "Place order") { "A checkout list ending in Place order" } else { "A list of items" }.to_string()
        }))
    })
    .expect("summed up");
    assert_eq!(asked_about, context.len());

    let also = also_contains(&layers, &summaries, 1);
    assert!(also.iter().any(|e| e.contains("Place order")), "{also:?}");
    assert_eq!(also.len(), context.len(), "one summary per part");

    // A summary is cut short; an answer without one is asked for once more, then fails the rename.
    let long = summarize(&context[..1], |_| Ok(json!({"1": "x".repeat(5000)}).to_string())).expect("summed up");
    assert!(long.get(&1).is_some_and(|s| s.iter().all(|s| s.len() < 1000)));
    let mut tries = 0;
    let failed = summarize(&context, |_| {
        tries += 1;
        Ok("Sure, it is a list.".into())
    });
    assert!(failed.is_err() && tries == 2, "{failed:?} after {tries}");
}

/// What a context request asks to sum up: layer to rename -> the layers listed for it.
fn summarize_map(request: &str) -> BTreeMap<u64, Vec<u64>> {
    let map = request.split_once("Summarize: ").and_then(|(_, r)| r.split_once("\nLayers: ")).map(|(m, _)| m).unwrap_or_default();
    let map: serde_json::Map<String, Value> = serde_json::from_str(map).unwrap_or_default();
    map.iter().filter_map(|(k, v)| Some((k.parse().ok()?, v.as_array()?.iter().filter_map(Value::as_u64).collect()))).collect()
}

/// A stand-in model's answer to a context request: for each layer to rename, `phrase` of the text
/// of the layers listed for it.
fn model_summaries(request: &str, layers: &[Value], phrase: impl Fn(&[String]) -> String) -> String {
    let text = |id: u64| layers.iter().find(|l| l["id"] == json!(id)).and_then(|l| l["text"].as_str()).map(str::to_string);
    let answer: serde_json::Map<String, Value> = summarize_map(request)
        .into_iter()
        .map(|(id, held)| (id.to_string(), json!(phrase(&held.into_iter().filter_map(text).collect::<Vec<_>>()))))
        .collect();
    Value::Object(answer).to_string()
}

/// A naming request's shared phrases and the layers it lists.
fn naming_parts(request: &str) -> (Vec<String>, Vec<Value>) {
    let Some((head, listed)) = request.split_once("\nLayers: ") else { return Default::default() };
    let phrases = head.split_once("\nSummaries: ").and_then(|(_, p)| serde_json::from_str(p).ok()).unwrap_or_default();
    (phrases, serde_json::from_str(listed).unwrap_or_default())
}

/// The summaries the request naming layer `id` carries for it.
fn also_contains(layers: &[Value], summaries: &BTreeMap<u64, Vec<String>>, id: u64) -> Vec<String> {
    let mut out = Vec::new();
    for (request, _) in requests(layers, summaries) {
        let (phrases, listed) = naming_parts(&request);
        for l in listed.iter().filter(|l| l["id"] == json!(id)) {
            let numbers = l["alsoContains"].as_array().cloned().unwrap_or_default();
            out.extend(numbers.iter().filter_map(|n| phrases.get(usize::try_from(n.as_u64()?).ok()?).cloned()));
        }
    }
    out
}

#[test]
fn a_long_label_cut_short_in_its_frames_summary_is_still_summed_up_whole() {
    // The frame's request is filled by rectangles; its one label comes after them, in a part with
    // nothing to rename, and is longer than a summary entry keeps.
    let mut layers = vec![json!({"id": 1, "kind": "frame", "name": "Frame 1", "rename": true})];
    layers.extend((0..CHUNK as u64 - 1).map(|i| json!({"id": 10 + i, "kind": "rectangle", "name": "Rectangle", "parent": 1, "rename": true})));
    let label = "Choose how you would like to receive your order before you go on: Place order";
    layers.push(json!({"id": 900, "kind": "text", "name": "Label", "text": label, "parent": 1, "rename": false}));
    assert_eq!(chunks(&layers).len(), 1, "the label's part renames nothing");
    let (first, _) = &requests(&layers, &BTreeMap::new())[0];
    assert!(!first.contains("Place order"), "the frame's own request has only the start of it");

    let context = context_requests(&layers);
    assert!(context.iter().any(|c| summarize_map(&c.prompt()).get(&1).is_some_and(|held| held.contains(&900))), "the label is summed up");
    let summaries = summarize(&context, |request| Ok(model_summaries(request, &layers, |texts| texts.join(", ")))).expect("summed up");
    let outer = also_contains(&layers, &summaries, 1);
    assert!(outer.iter().any(|e| e.contains("Place order")), "{outer:?}");
}

#[test]
fn a_large_nested_selection_is_named_within_a_small_models_limits() {
    // 150 default-named frames, each inside the one before, around 32 labels each (4,950 layers),
    // named by a model that reads 2,000 tokens and writes 400 at most.
    let depth = 150u64;
    let mut layers: Vec<Value> = (0..depth)
        .map(|i| {
            let mut f = json!({"id": 1 + i, "kind": "frame", "name": format!("Frame {i}"), "rename": true});
            if i > 0 {
                f["parent"] = json!(i);
            }
            f
        })
        .collect();
    for i in 0..depth {
        layers.extend((0..32u64).map(|j| {
            json!({"id": 10_000 + 100 * i + j, "kind": "text", "name": "Label", "text": format!("Label {i}.{j}"), "parent": 1 + i, "rename": false})
        }));
    }
    let budget = Budget { input: 2_000, output: 400 };

    // The stand-in model refuses a request longer than it reads and cuts an answer longer than it
    // writes; it counts four characters to a token, as many models' tokenizers do.
    let (mut asked, mut joined, mut widest) = (0, 0, 0);
    let names = name_layers(&layers, budget, |request| {
        asked += 1;
        widest = widest.max(tokens(request));
        if request.chars().count().div_ceil(4) > budget.input {
            return Err("the request is longer than the model's context window".into());
        }
        let answer = if request.contains("\nPhrases: ") {
            joined += 1;
            json!({"summary": format!("Rows of labels with a long description of them, number {joined}, {}", "and more ".repeat(10))}).to_string()
        } else if request.contains("\nSummarize: ") {
            model_summaries(request, &layers, |texts| format!("{} labels from {} on, {}", texts.len(), texts[0], "and more ".repeat(12)))
        } else {
            let (_, listed) = naming_parts(request);
            let named: serde_json::Map<String, Value> = listed
                .iter()
                .filter(|l| l["rename"] == json!(true))
                .filter_map(|l| Some((l["id"].as_u64()?.to_string(), json!(format!("Section {}", l["id"])))))
                .collect();
            Value::Object(named).to_string()
        };
        Ok(answer.chars().take(budget.output * 4).collect())
    })
    .expect("named within the limits");
    assert_eq!(names.len(), depth as usize, "every frame named");
    assert!(widest <= budget.input, "every request fits: {widest}");
    assert!(joined > 0, "phrases too many for a naming request were joined");
    assert!(asked > depth as usize / 10, "spread over many requests: {asked}");

    // A window too small for even one layer says so before anything is asked.
    let mut tried = false;
    let small = name_layers(&layers, Budget { input: 50, output: 400 }, |_| {
        tried = true;
        Err("asked".into())
    });
    assert!(small.is_err_and(|e| e.contains("too small")) && !tried);
}

#[test]
fn a_part_spanning_a_nested_frame_and_its_sibling_sums_up_each_frame_on_its_own() {
    // A frame with a nested frame; their request is filled by the nested frame's rectangles. The
    // next part holds the nested frame's labels, then a sibling footer whose last link is the
    // call to action, which belongs to the outer frame only.
    let mut layers = vec![
        json!({"id": 1, "kind": "frame", "name": "Frame 1", "rename": true}),
        json!({"id": 2, "kind": "frame", "name": "Frame 2", "parent": 1, "rename": true}),
    ];
    layers.extend((0..CHUNK as u64 - 2).map(|i| json!({"id": 100 + i, "kind": "rectangle", "name": "Rectangle", "parent": 2, "rename": true})));
    layers.extend(
        (0..20u64)
            .map(|i| json!({"id": 400 + i, "kind": "text", "name": "Label", "text": format!("Shipping option {i}"), "parent": 2, "rename": false})),
    );
    layers.push(json!({"id": 500, "kind": "frame", "name": "Footer", "parent": 1, "rename": false}));
    layers.extend((0..20u64).map(|i| {
        let text = if i == 19 { "Place order".to_string() } else { format!("Link {i}") };
        json!({"id": 600 + i, "kind": "text", "name": "Link", "text": text, "parent": 500, "rename": false})
    }));
    assert_eq!(chunks(&layers).len(), 1);

    let context = context_requests(&layers);
    assert_eq!(context.len(), 1, "one part to sum up");
    let wanted = summarize_map(&context[0].prompt());
    assert!(wanted.get(&2).is_some_and(|held| !held.is_empty() && held.iter().all(|id| (400..420).contains(id))), "{wanted:?}");
    assert!(wanted.get(&1).is_some_and(|held| held.contains(&619)), "{wanted:?}");

    let summaries = summarize(&context, |request| {
        Ok(model_summaries(request, &layers, |texts| {
            if texts.iter().any(|t| t == "Place order") { "A footer ending in Place order" } else { "Shipping options" }.to_string()
        }))
    })
    .expect("summed up");
    let nested = also_contains(&layers, &summaries, 2);
    assert!(!nested.is_empty() && !nested.iter().any(|e| e.contains("Place order")), "the sibling's text isn't the nested frame's: {nested:?}");
    let outer = also_contains(&layers, &summaries, 1);
    assert!(outer.iter().any(|e| e.contains("Place order")), "{outer:?}");
}

#[test]
fn a_late_override_in_a_part_that_also_renames_layers_reaches_its_frame() {
    // The frame's request is full of distinct labels; the next part renames a rectangle and holds
    // an instance whose label is overridden to the call to action.
    let mut layers = vec![json!({"id": 1, "kind": "frame", "name": "Frame 1", "rename": true})];
    layers.extend(
        (0..CHUNK as u64 - 1)
            .map(|i| json!({"id": 10 + i, "kind": "text", "name": "Label", "text": format!("Item {i}"), "parent": 1, "rename": false})),
    );
    layers.push(json!({"id": 800, "kind": "rectangle", "name": "Rectangle 4", "parent": 1, "rename": true}));
    layers.push(json!({"id": 801, "kind": "instance", "name": "Button", "component": "Button", "parent": 1, "rename": false}));
    layers.push(json!({"id": 802, "kind": "text", "name": "Label", "text": "Place order", "parent": 801, "rename": false}));
    assert_eq!(chunks(&layers).len(), 2, "the later part renames a layer too");

    let context = context_requests(&layers);
    assert!(
        context.iter().any(|c| summarize_map(&c.prompt()).get(&1).is_some_and(|held| held.contains(&802))),
        "the override is summed up for the frame"
    );
    let summaries = summarize(&context, |request| Ok(model_summaries(request, &layers, |texts| texts.join(", ")))).expect("summed up");
    let outer = also_contains(&layers, &summaries, 1);
    assert!(outer.iter().any(|e| e.contains("Place order")), "{outer:?}");

    // Labels that start the same for longer than a summary entry keeps: the late one differs only
    // past that, so the frame's summary doesn't quote it.
    let lead = "Choose how you would like to receive your order: delivery to your door, ";
    assert!(lead.chars().count() > 60);
    let mut layers = vec![json!({"id": 1, "kind": "frame", "name": "Frame 1", "rename": true})];
    layers.extend(
        (0..CHUNK as u64 - 1)
            .map(|i| json!({"id": 10 + i, "kind": "text", "name": "Label", "text": format!("{lead}option {i}"), "parent": 1, "rename": false})),
    );
    layers.push(json!({"id": 800, "kind": "rectangle", "name": "Rectangle 4", "parent": 1, "rename": true}));
    layers.push(json!({"id": 802, "kind": "text", "name": "Label", "text": format!("{lead}or Place order"), "parent": 1, "rename": false}));
    let context = context_requests(&layers);
    assert!(context.iter().any(|c| summarize_map(&c.prompt()).get(&1).is_some_and(|held| held.contains(&802))), "the late label is summed up");
    let summaries = summarize(&context, |request| Ok(model_summaries(request, &layers, |texts| texts.join(", ")))).expect("summed up");
    let outer = also_contains(&layers, &summaries, 1);
    assert!(outer.iter().any(|e| e.contains("Place order")), "{outer:?}");
}

#[test]
fn deeply_nested_frames_are_summed_up_in_requests_a_model_can_answer() {
    // Sixty default-named frames, each inside the one before, fill the first request; the next part
    // holds a label in each of them, so every frame misses a different set of labels.
    let depth = 60u64;
    let mut layers: Vec<Value> = (0..depth)
        .map(|i| {
            let mut f = json!({"id": 1 + i, "kind": "frame", "name": format!("Frame {i}"), "rename": true});
            if i > 0 {
                f["parent"] = json!(i);
            }
            f
        })
        .collect();
    layers.extend(
        (0..CHUNK as u64 - depth).map(|i| json!({"id": 1000 + i, "kind": "rectangle", "name": "Rectangle", "parent": depth, "rename": true})),
    );
    layers.extend(
        (0..depth).map(|i| json!({"id": 5000 + i, "kind": "text", "name": "Label", "text": format!("Label {i}"), "parent": 1 + i, "rename": false})),
    );
    assert_eq!(chunks(&layers).len(), 1);

    // A model that writes at most SUMMARY_KEYS phrases and reads at most SUMMARY_IDS ids plus one
    // part's layers: a request asking for more is answered short.
    let context = context_requests(&layers);
    assert!(context.len() > 1, "split over several requests");
    let summaries = summarize(&context, |request| {
        let wanted = summarize_map(request);
        let ids: usize = wanted.values().map(Vec::len).sum();
        let answer = model_summaries(request, &layers, |texts| texts.join(", "));
        Ok(if wanted.len() > SUMMARY_KEYS || ids > SUMMARY_IDS + CHUNK { "{\"1\": \"cut off".into() } else { answer })
    })
    .expect("every request answered in full");

    // Each frame's phrase is about its own labels only.
    for i in 0..depth {
        let also = also_contains(&layers, &summaries, 1 + i);
        let outside = (0..i).map(|j| format!("Label {j},")).find(|l| also.iter().any(|e| format!("{e},").contains(l.as_str())));
        assert!(outside.is_none(), "frame {i} is told about {outside:?}: {also:?}");
    }
    assert!(!also_contains(&layers, &summaries, 1).is_empty());
}

/// A stand-in OpenAI-compatible endpoint that answers every request with `answer` and hands the
/// request bodies over.
fn stand_in(answer: String) -> Option<(String, std::sync::mpsc::Receiver<String>)> {
    stand_in_ending(answer, "stop")
}

/// [`stand_in`], saying every answer ended for `finish` (`finish_reason`: "length" is cut off).
fn stand_in_ending(answer: String, finish: &'static str) -> Option<(String, std::sync::mpsc::Receiver<String>)> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).ok()?;
    let addr = listener.local_addr().ok()?;
    let (bodies, received) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let (head, body) = crate::chat_tests::read_request(&stream);
            // The model's limits are asked for first: it lists none.
            if head.starts_with("GET") {
                answer_json(&mut stream, &json!({"data": []}));
                continue;
            }
            let _ = bodies.send(String::from_utf8_lossy(&body).into_owned());
            answer_streamed(&mut stream, &answer, finish);
        }
    });
    Some((format!("http://{addr}/v1"), received))
}

/// Answer a stand-in's request with `body` as JSON.
fn answer_json(stream: &mut std::net::TcpStream, body: &Value) {
    use std::io::Write;
    let body = body.to_string();
    let _ = write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
    let _ = stream.flush();
}

/// Answer a stand-in's chat request with `text`, streamed as an OpenAI-compatible endpoint does,
/// saying why the answer ended (`finish_reason`).
fn answer_streamed(stream: &mut std::net::TcpStream, text: &str, finish: &str) {
    use std::io::Write;
    let chunk = json!({"choices": [{"delta": {"content": text}, "finish_reason": finish}]});
    let reply = format!("data: {chunk}\n\ndata: [DONE]\n\n");
    let _ =
        write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}", reply.len());
    let _ = stream.flush();
}

/// What a stand-in model answers a request of the rename: a phrase for a request to join phrases,
/// one for each layer a context request lists, and a name for each layer a naming request asks
/// to rename.
fn model_answer(request: &str) -> String {
    if request.contains("\nPhrases: ") {
        json!({"summary": "Rows of labels"}).to_string()
    } else if request.contains("\nSummarize: ") {
        let phrases: serde_json::Map<String, Value> = summarize_map(request).keys().map(|id| (id.to_string(), json!("Labels below"))).collect();
        Value::Object(phrases).to_string()
    } else {
        let (_, listed) = naming_parts(request);
        let named: serde_json::Map<String, Value> = listed
            .iter()
            .filter(|l| l["rename"] == json!(true))
            .filter_map(|l| Some((l["id"].as_u64()?.to_string(), json!(format!("Section {}", l["id"])))))
            .collect();
        Value::Object(named).to_string()
    }
}

/// What a [`small_model`] saw of one chat request.
#[derive(Debug)]
struct Served {
    /// Its size in tokens.
    read: usize,
    /// The answer length it asked for, or the endpoint's own.
    asked: usize,
    /// Whether its answer was cut short.
    cut: bool,
    /// Whether it asked for phrases about what layers hold.
    summing_up: bool,
}

/// A stand-in OpenAI-compatible endpoint for a small model with a context window of `window` tokens
/// and answers of `output` at most. `GET /models` reports the window, and the answer limit too when
/// `reports_output`; a request that asks for no answer length gets `output`. A chat request that
/// asks for a longer answer, or whose messages and answer together take more than the window (four
/// characters to a token, as many models' tokenizers count), is refused; an answer longer than its
/// length is cut there and said to be (`finish_reason` "length"). What it saw of each chat request
/// is handed over.
fn small_model(window: usize, output: usize, reports_output: bool) -> Option<(String, std::sync::mpsc::Receiver<Served>)> {
    use std::io::Write;
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).ok()?;
    let addr = listener.local_addr().ok()?;
    let (seen, received) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let (head, body) = crate::chat_tests::read_request(&stream);
            if head.starts_with("GET") {
                let mut model = json!({"id": "m", "context_length": window});
                if reports_output {
                    model["top_provider"] = json!({"max_completion_tokens": output});
                }
                answer_json(&mut stream, &json!({"data": [model]}));
                continue;
            }
            let request: Value = serde_json::from_slice(&body).unwrap_or_default();
            let content = |m: &Value| match &m["content"] {
                Value::String(s) => s.clone(),
                Value::Array(blocks) => blocks.iter().filter_map(|b| b["text"].as_str()).collect(),
                other => other.to_string(),
            };
            let text: String = request["messages"].as_array().into_iter().flatten().map(content).collect();
            let asked = request["max_tokens"].as_u64().and_then(|n| usize::try_from(n).ok()).unwrap_or(output);
            let read = text.chars().count().div_ceil(4);
            let prompt = request["messages"].as_array().and_then(|m| m.last()).map(content).unwrap_or_default();
            let summing_up = prompt.contains("\nSummarize: ");
            if asked > output || read + asked > window {
                let _ = seen.send(Served { read, asked, cut: false, summing_up });
                let refusal = "{\"error\": {\"message\": \"the request is longer than the model takes\"}}";
                let _ = write!(
                    stream,
                    "HTTP/1.1 400 Bad Request\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{refusal}",
                    refusal.len()
                );
                let _ = stream.flush();
                continue;
            }
            let whole = model_answer(&prompt);
            let answer: String = whole.chars().take(asked.saturating_mul(4)).collect();
            let cut = answer.len() < whole.len();
            let _ = seen.send(Served { read, asked, cut, summing_up });
            answer_streamed(&mut stream, &answer, if cut { "length" } else { "stop" });
        }
    });
    Some((format!("http://{addr}/v1"), received))
}

/// Rename a frame of 200 default-named rectangles, then a heading and `labels` more lines of text
/// (more than its summary quotes, so a frame with many of them needs a phrase), on a connection
/// left at its default limits, with the [`small_model`] given; what it saw of each request.
fn rename_with_small_model(window: usize, output: usize, reports_output: bool, labels: usize) -> Vec<Served> {
    let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
    let Some(frame) = created(&mut app, json!({"type": "frame", "name": "Frame 1", "x": 0, "y": 0, "width": 300, "height": 200})) else {
        return Vec::new();
    };
    let rects: Vec<u64> = (0..200)
        .filter_map(|i| {
            created(
                &mut app,
                json!({"type": "rectangle", "name": format!("Rectangle {i}"), "parent": frame, "x": 0, "y": 0, "width": 5, "height": 5}),
            )
        })
        .collect();
    created(&mut app, json!({"type": "text", "characters": "Order summary", "parent": frame, "x": 0, "y": 0}));
    for i in 0..labels {
        created(&mut app, json!({"type": "text", "characters": format!("Delivery option {i}"), "parent": frame, "x": 0, "y": 0}));
    }
    let Some((base, seen)) = small_model(window, output, reports_output) else { return Vec::new() };
    let mut p = figcraft_agent::Provider::new("Stand-in", figcraft_agent::ApiKind::OpenAiCompletions, &base);
    p.model = "m".into();
    p.api_key = "k".into();
    assert!(p.context_window as usize > window && p.max_tokens as usize > output, "the saved limits are larger");
    app.chat.agents.providers.push(p);
    crate::chat::publish_model(&mut app);

    let depth = app.session.undo_depth().0;
    assert!(app.run("object.renameFromContent", json!({"ids": [frame]})).is_some(), "sent");
    until_answered(&mut app);
    crate::chat::publish_model(&mut app);
    assert!(app.chat.rename_job.is_none(), "the model answered");
    assert_eq!(rects.len(), 200);
    assert!(name(&app, frame).is_some_and(|n| n.starts_with("Section ")), "the frame named");
    assert!(rects.iter().all(|r| name(&app, *r).is_some_and(|n| n.starts_with("Section "))), "every rectangle named");
    assert_eq!(app.session.undo_depth().0, depth + 1, "one undo step");
    seen.try_iter().collect()
}

#[test]
fn a_rename_is_sized_by_the_limits_the_models_endpoint_reports() {
    // The endpoint reports a 4,000-token window and 500-token answers.
    let (window, output) = (4_000, 500);
    let seen = rename_with_small_model(window, output, true, 0);
    assert!(seen.len() > 1, "split over requests the model takes: {}", seen.len());
    assert!(seen.iter().all(|s| s.asked <= output && s.read + s.asked <= window && !s.cut), "every request within the limits: {seen:?}");
}

#[test]
fn a_model_that_reports_only_its_window_is_asked_again_in_halves_when_it_cuts_an_answer_short() {
    // The endpoint reports a 4,000-token window only and, unasked, stops answers at 8 tokens: room
    // for one name, or one short phrase, at a time. The frame holds more lines than its summary
    // quotes, after its rectangles, so it needs a phrase about them as well.
    let (window, output) = (4_000, 8);
    let seen = rename_with_small_model(window, output, false, 20);
    assert!(seen.iter().any(|s| s.cut), "answers were cut short");
    assert!(seen.iter().any(|s| s.summing_up && !s.cut), "a phrase was given");
    assert!(seen.iter().all(|s| s.read + s.asked <= window), "every request within the window");
}

#[test]
fn a_frame_that_comes_with_its_long_text_keeps_no_room_for_phrases() {
    // A frame and one text longer than a summary entry keeps, on a model whose window takes the two
    // together with little to spare: the request lists the text whole, so nothing is summed up.
    let layers = vec![
        json!({"id": 1, "kind": "frame", "name": "Frame 1", "rename": true}),
        json!({"id": 2, "kind": "text", "name": "Label", "text": "Choose how you would like to receive your order, then Place order", "parent": 1, "rename": false}),
    ];
    let whole = requests(&layers, &BTreeMap::new());
    assert_eq!(whole.len(), 1);
    let budget = Budget { input: tokens(&whole[0].0) + 30, output: 400 };
    assert!(budget.input < tokens(&whole[0].0) + rl::PHRASE_ROOM, "no room for a phrase as well");
    let mut asked = Vec::new();
    let names = name_layers(&layers, budget, |request| {
        asked.push(request.to_string());
        Ok(model_answer(request))
    })
    .expect("named");
    assert_eq!(names.get(&1).map(String::as_str), Some("Section 1"));
    assert_eq!(asked.len(), 1, "one naming request and nothing to sum up");
    assert!(asked[0].contains("then Place order"), "the text whole in it");
}

#[test]
fn a_frame_and_two_long_texts_that_fit_together_are_named_in_one_request() {
    // Each text alone leaves the other outside the request, so the frame would need room for a
    // phrase; the three together need none. The answer has room for a name but not a phrase.
    let line = |end: &str| format!("{}{end}", "ご注文の受け取り方法を選んでください。".repeat(7));
    let layers = vec![
        json!({"id": 1, "kind": "frame", "name": "Frame 1", "rename": true}),
        json!({"id": 2, "kind": "text", "name": "Label", "text": line("配送"), "parent": 1, "rename": false}),
        json!({"id": 3, "kind": "text", "name": "Label", "text": line("店舗で受け取る"), "parent": 1, "rename": false}),
    ];
    let whole = requests(&layers, &BTreeMap::new());
    assert_eq!(whole.len(), 1);
    let budget = Budget { input: tokens(&whole[0].0) + 30, output: 80 };
    let text = |id: usize| tokens(&layers[id].to_string());
    assert!(text(1) + text(2) > rl::PHRASE_ROOM, "the frame alone, with room for a phrase, would fit");
    let mut asked = 0;
    let names = name_layers(&layers, budget, |request| {
        asked += 1;
        Ok(model_answer(request))
    })
    .expect("named");
    assert_eq!(names.get(&1).map(String::as_str), Some("Section 1"));
    assert_eq!(asked, 1, "one naming request and nothing to sum up");
}

#[test]
fn a_model_with_room_only_for_names_names_a_layer_with_nothing_in_it() {
    // One rectangle: nothing to sum up, so an answer too short for a phrase still holds its name.
    let layers = vec![json!({"id": 1, "kind": "rectangle", "name": "Rectangle 1", "rename": true})];
    let mut asked = 0;
    let names = name_layers(&layers, Budget { input: 2_000, output: 64 }, |request| {
        asked += 1;
        Ok(model_answer(request))
    })
    .expect("named");
    assert_eq!(names.get(&1).map(String::as_str), Some("Section 1"));
    assert_eq!(asked, 1, "only the naming request");
}

#[test]
fn phrases_the_model_cuts_short_while_joining_them_are_joined_without_it() {
    // A frame holding hundreds of labels past its own request. The model cuts short a request to
    // sum up more than a few of them, so the frame is given many phrases, more than its naming
    // request keeps room for; and it cuts short every request to join them.
    let mut layers = vec![json!({"id": 1, "kind": "frame", "name": "Frame 1", "rename": true})];
    for i in 0..3 * CHUNK as u64 {
        layers.push(json!({"id": 100 + 2 * i, "kind": "instance", "name": "Row", "component": "Row", "parent": 1, "rename": false}));
        layers.push(json!({"id": 101 + 2 * i, "kind": "text", "name": "Label", "text": format!("Item {i}"), "parent": 100 + 2 * i, "rename": false}));
    }
    let budget = Budget::default();
    let (mut cut, mut joining, mut naming) = (0, 0, Vec::new());
    let names = name_layers(&layers, budget, |request| {
        if request.contains("\nPhrases: ") {
            joining += 1;
            return Err(figcraft_agent::CUT_SHORT.into());
        }
        if request.contains("\nSummarize: ") {
            if summarize_map(request).values().map(Vec::len).sum::<usize>() > 8 {
                cut += 1;
                return Err(figcraft_agent::CUT_SHORT.into());
            }
            return Ok(model_summaries(request, &layers, |texts| {
                format!("Rows from {} on, each with a label of its own and an action at the end, {}", texts[0], "and more ".repeat(8))
            }));
        }
        naming.push(request.to_string());
        Ok(model_answer(request))
    })
    .expect("named although the model cut its answers short");
    assert_eq!(names.get(&1).map(String::as_str), Some("Section 1"));
    assert!(cut > 0, "summary requests were cut short and asked again in halves");
    assert!(joining > 0, "the phrases were too many for the naming request");
    // The frame's naming request carries the phrases joined, within the room it keeps for them.
    let (phrases, listed) = naming.iter().map(|r| naming_parts(r)).find(|(_, l)| l.iter().any(|l| l["id"] == json!(1))).unwrap_or_default();
    let frame = listed.iter().find(|l| l["id"] == json!(1)).cloned().unwrap_or_default();
    let also: Vec<&String> =
        frame["alsoContains"].as_array().into_iter().flatten().filter_map(|n| phrases.get(usize::try_from(n.as_u64()?).ok()?)).collect();
    assert_eq!(also.len(), 1, "one phrase: {also:?}");
    assert!(also[0].contains("Rows from Item") && tokens(&json!(also[0]).to_string()) < rl::PHRASE_ROOM, "{also:?}");
    assert!(naming.iter().all(|r| tokens(r) <= budget.input));
}

#[test]
fn joining_phrases_full_of_escapes_ends_within_a_small_window() {
    // Phrases whose quoting takes several times their length: kept to the room a request keeps for
    // one, so two of them always fit a window with room for two, and joining ends.
    let budget = Budget { input: tokens(&rl::condense_prompt(&[])) + 2 * rl::PHRASE_ROOM, output: 400 };
    let raw = "\"\u{1}".repeat(100);
    let wanted: BTreeSet<u64> = [1].into();
    let clipped = rl::parse_summaries(&json!({"1": raw}).to_string(), &wanted).and_then(|p| p.get(&1).cloned()).unwrap_or_default();
    assert!(!clipped.is_empty() && tokens(&json!(clipped).to_string()) < rl::PHRASE_ROOM);
    let mut asked = 0;
    let joined = rl::condense(&[clipped.clone(), clipped.clone(), clipped], budget, &mut |_| {
        asked += 1;
        Ok(json!({"summary": raw}).to_string())
    });
    assert!(joined.is_ok_and(|p| tokens(&json!(p).to_string()) < rl::PHRASE_ROOM), "joined");
    assert!(asked >= 2);

    // Phrases that don't fit two to a request at all are refused rather than asked for forever.
    let refused = rl::condense(&[raw.clone(), raw.clone(), raw.clone()], budget, &mut |_| Ok(json!({"summary": "x"}).to_string()));
    assert!(refused.is_err_and(|e| e.contains("too small")));
}

fn created(app: &mut crate::FigApp, params: Value) -> Option<u64> {
    app.session.execute("node.create", &params).ok()?["id"].as_u64()
}

fn name(app: &crate::FigApp, id: u64) -> Option<String> {
    Some(app.session.doc().ok()?.node(figcraft_doc::NodeId(id))?.name.clone())
}

#[test]
fn a_rename_names_the_selection_in_one_step_and_leaves_the_composer_alone() {
    let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
    let frame = created(&mut app, json!({"type": "frame", "name": "Frame 12", "x": 0, "y": 0, "width": 300, "height": 200})).expect("a frame");
    let rect = created(&mut app, json!({"type": "rectangle", "name": "Rectangle 3", "parent": frame, "x": 0, "y": 0, "width": 50, "height": 50}))
        .expect("a rectangle");
    let hand = created(&mut app, json!({"type": "frame", "name": "Price row", "parent": frame, "x": 0, "y": 60, "width": 50, "height": 50}))
        .expect("a frame");
    let elsewhere =
        created(&mut app, json!({"type": "rectangle", "name": "Rectangle 9", "x": 400, "y": 0, "width": 50, "height": 50})).expect("a rectangle");

    let answer = json!({frame.to_string(): "Sign-in card", rect.to_string(): "Card background", hand.to_string(): "Row",
        elsewhere.to_string(): "Hijacked"});
    let (base, received) = stand_in(answer.to_string()).expect("stand-in");
    let mut p = figcraft_agent::Provider::new("Stand-in", figcraft_agent::ApiKind::OpenAiCompletions, &base);
    p.model = "m".into();
    p.api_key = "k".into();
    app.chat.agents.providers.push(p);

    // What the person had going in the composer.
    app.chat.draft = "my unsent words".into();
    app.chat.agents.variants = 3;
    let png = app.session.execute("file.export", &json!({"format": "png", "scale": 1.0, "ids": [rect]})).expect("a render");
    let data = png["data"].as_str().expect("PNG data");
    let bytes = {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD.decode(data.split_once(',').map_or(data, |(_, b)| b).trim()).expect("base64")
    };
    app.chat.attach_png(&egui::Context::default(), "Reference".into(), &bytes);
    assert_eq!(app.chat.images.len(), 1);

    crate::chat::publish_model(&mut app);
    let depth = app.session.undo_depth().0;
    app.run("object.renameFromContent", json!({"ids": [frame]})).expect("sent");
    let deadline = Instant::now() + Duration::from_secs(20);
    while app.chat.rename_job.is_some() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
        crate::chat::publish_model(&mut app);
    }
    assert!(app.chat.rename_job.is_none(), "the model answered");

    assert_eq!(name(&app, frame).as_deref(), Some("Sign-in card"));
    assert_eq!(name(&app, rect).as_deref(), Some("Card background"));
    assert_eq!(name(&app, hand).as_deref(), Some("Price row"), "a hand-given name stays");
    assert_eq!(name(&app, elsewhere).as_deref(), Some("Rectangle 9"), "a layer outside the request keeps its name");
    assert_eq!(app.session.undo_depth().0, depth + 1, "one undo step");

    assert_eq!(app.chat.draft, "my unsent words");
    assert_eq!(app.chat.images.len(), 1, "the attachment stays for the person's own request");
    assert_eq!(app.chat.agents.variants, 3);
    assert!(app.chat.entries.is_empty(), "nothing went into the conversation");
    let body = received.recv_timeout(Duration::from_secs(5)).expect("the request reached the model");
    let request: Value = serde_json::from_str(&body).expect("JSON");
    let text = |c: &Value| match c {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks.iter().filter_map(|b| b["text"].as_str()).collect(),
        _ => String::new(),
    };
    let asked: String = request["messages"].as_array().into_iter().flatten().map(|m| text(&m["content"])).collect();
    assert!(asked.contains(&format!("\"id\":{rect}")) && asked.contains("Rectangle 3"), "{asked}");
    assert!(!body.contains("my unsent words") && !body.contains("side by side") && !body.contains("image_url"), "{body}");
    assert!(request.get("tools").is_none(), "the model gets no tools");
}

/// Connect `app` to a stand-in model that answers every request with `answer`.
pub(crate) fn connect(app: &mut crate::FigApp, answer: String) -> Option<std::sync::mpsc::Receiver<String>> {
    connect_ending(app, answer, "stop")
}

/// [`connect`] to a stand-in whose answers end for `finish` ("length": cut off at its limit).
pub(crate) fn connect_ending(app: &mut crate::FigApp, answer: String, finish: &'static str) -> Option<std::sync::mpsc::Receiver<String>> {
    let (base, received) = stand_in_ending(answer, finish)?;
    let mut p = figcraft_agent::Provider::new("Stand-in", figcraft_agent::ApiKind::OpenAiCompletions, &base);
    p.model = "m".into();
    p.api_key = "k".into();
    app.chat.agents.providers.push(p);
    crate::chat::publish_model(app);
    Some(received)
}

/// Run frames until the model's answer is in (`job.answer`) or the rename is over.
fn until_answered(app: &mut crate::FigApp) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while app.chat.rename_job.as_ref().is_some_and(|j| j.answer.is_none()) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
        crate::chat::publish_model(app);
    }
}

#[test]
fn a_model_that_names_only_part_of_a_large_selection_renames_nothing() {
    let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
    let frame = created(&mut app, json!({"type": "frame", "name": "Frame 1", "x": 0, "y": 0, "width": 300, "height": 200})).expect("a frame");
    let rects: Vec<u64> = (0..CHUNK + 20)
        .filter_map(|i| {
            created(
                &mut app,
                json!({"type": "rectangle", "name": format!("Rectangle {i}"), "parent": frame, "x": 0, "y": 0, "width": 5, "height": 5}),
            )
        })
        .collect();
    // The answer names the first request's layers only: the second request comes back short.
    let listed = app.session.execute("object.renameFromContent", &json!({"ids": [frame], "list": true})).expect("listed");
    let parts = requests(listed["layers"].as_array().map_or(&[][..], Vec::as_slice), &BTreeMap::new());
    assert_eq!(parts.len(), 2);
    let first: serde_json::Map<String, Value> = parts[0].1.iter().map(|id| (id.to_string(), json!("Swatch"))).collect();
    let received = connect(&mut app, Value::Object(first).to_string()).expect("stand-in");
    let depth = app.session.undo_depth().0;
    app.run("object.renameFromContent", json!({"ids": [frame]})).expect("sent");
    until_answered(&mut app);
    crate::chat::publish_model(&mut app);
    assert!(app.chat.rename_job.is_none(), "the model answered");
    assert_eq!(name(&app, frame).as_deref(), Some("Frame 1"), "nothing is renamed");
    assert!(rects.iter().all(|r| name(&app, *r).is_some_and(|n| n.starts_with("Rectangle "))));
    assert_eq!(app.session.undo_depth().0, depth);
    assert_eq!(received.try_iter().count(), 3, "the short request was asked once more");
}

#[test]
fn names_that_arrive_during_a_drag_wait_for_it_and_make_their_own_undo_step() {
    let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
    let frame = created(&mut app, json!({"type": "frame", "name": "Frame 12", "x": 0, "y": 0, "width": 300, "height": 200})).expect("a frame");
    let rect = created(&mut app, json!({"type": "rectangle", "name": "Rectangle 3", "parent": frame, "x": 0, "y": 0, "width": 50, "height": 50}))
        .expect("a rectangle");
    connect(&mut app, json!({frame.to_string(): "Sign-in card", rect.to_string(): "Card background"}).to_string()).expect("stand-in");
    let depth = app.session.undo_depth().0;
    app.run("object.renameFromContent", json!({"ids": [frame]})).expect("sent");

    // A drag starts before the answer is in.
    app.session.begin_interaction("Move").expect("a gesture");
    let moved = figcraft_doc::NodeId(rect);
    app.session
        .preview(|d, _| {
            let n = d.node_mut(moved).ok_or(figcraft_engine::EngineError::Other("no layer".into()))?;
            n.transform = figcraft_geom::Affine::translate((40.0, 0.0)) * n.transform;
            Ok(())
        })
        .expect("dragged");
    until_answered(&mut app);
    crate::chat::publish_model(&mut app);
    assert!(app.chat.rename_job.is_some(), "the names wait for the drag");
    assert_eq!(name(&app, frame).as_deref(), Some("Frame 12"));

    app.session.commit_interaction().expect("dropped");
    crate::chat::publish_model(&mut app);
    assert!(app.chat.rename_job.is_none());
    assert_eq!(name(&app, rect).as_deref(), Some("Card background"));
    assert_eq!(app.session.undo_depth().0, depth + 2, "the drag and the rename, each its own step");
    app.run("edit.undo", json!({}));
    assert_eq!(name(&app, rect).as_deref(), Some("Rectangle 3"), "undo takes back the names");
    let x = app.session.doc().ok().and_then(|d| d.node(moved).map(|n| n.transform.translation().x));
    assert!(x.is_some_and(|x| x > 30.0), "and leaves the drag: {x:?}");
}

#[test]
fn names_that_arrive_after_switching_to_inspect_are_not_applied() {
    let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
    let frame = created(&mut app, json!({"type": "frame", "name": "Frame 12", "x": 0, "y": 0, "width": 300, "height": 200})).expect("a frame");
    connect(&mut app, json!({frame.to_string(): "Sign-in card"}).to_string()).expect("stand-in");
    let depth = app.session.undo_depth().0;
    app.run("object.renameFromContent", json!({"ids": [frame]})).expect("sent");
    app.ui.right_tab = crate::RightTab::Inspect;
    until_answered(&mut app);
    crate::chat::publish_model(&mut app);
    assert!(app.chat.rename_job.is_none(), "the model answered");
    assert_eq!(name(&app, frame).as_deref(), Some("Frame 12"), "Inspect doesn't edit");
    assert_eq!(app.session.undo_depth().0, depth);
}

#[test]
fn a_layer_that_took_the_id_of_one_asked_about_is_not_renamed_for_it() {
    let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
    let frame = created(&mut app, json!({"type": "frame", "name": "Frame 12", "x": 0, "y": 0, "width": 300, "height": 200})).expect("a frame");
    let rect = created(&mut app, json!({"type": "rectangle", "name": "Rectangle 3", "parent": frame, "x": 0, "y": 0, "width": 50, "height": 50}))
        .expect("a rectangle");
    connect(&mut app, json!({frame.to_string(): "Sign-in card", rect.to_string(): "Card background"}).to_string()).expect("stand-in");
    app.run("object.renameFromContent", json!({"ids": [frame]})).expect("sent");

    // While the model answers: the rectangle's creation is undone and another layer is drawn,
    // which gets the same id.
    app.run("edit.undo", json!({}));
    let other = created(&mut app, json!({"type": "rectangle", "name": "Rectangle 3", "parent": frame, "x": 0, "y": 0, "width": 50, "height": 50}))
        .expect("a rectangle");
    assert_eq!(other, rect, "the id was given again");
    until_answered(&mut app);
    crate::chat::publish_model(&mut app);
    assert!(app.chat.rename_job.is_none(), "the model answered");
    assert_eq!(name(&app, other).as_deref(), Some("Rectangle 3"), "the new layer keeps its name");
    assert_eq!(name(&app, frame).as_deref(), Some("Sign-in card"), "the layer still there is renamed");
}

#[test]
fn a_layer_left_after_another_selected_one_was_deleted_is_still_renamed() {
    let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
    let kept = created(&mut app, json!({"type": "frame", "name": "Frame 1", "x": 0, "y": 0, "width": 100, "height": 100})).expect("a frame");
    let gone = created(&mut app, json!({"type": "frame", "name": "Frame 2", "x": 200, "y": 0, "width": 100, "height": 100})).expect("a frame");
    connect(&mut app, json!({kept.to_string(): "Header", gone.to_string(): "Footer"}).to_string()).expect("stand-in");
    app.run("object.renameFromContent", json!({"ids": [kept, gone]})).expect("sent");
    app.run("edit.delete", json!({"ids": [gone]}));
    until_answered(&mut app);
    crate::chat::publish_model(&mut app);
    assert!(app.chat.rename_job.is_none(), "the model answered");
    assert_eq!(name(&app, kept).as_deref(), Some("Header"));
    assert_eq!(name(&app, gone), None);
}

#[test]
fn text_overridden_in_an_instance_tells_the_model_what_its_frame_is() {
    let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
    let button = created(&mut app, json!({"type": "frame", "name": "Frame 1", "x": 0, "y": 0, "width": 100, "height": 40})).expect("a frame");
    created(&mut app, json!({"type": "text", "characters": "Button", "parent": button, "x": 0, "y": 0})).expect("a label");
    let main = app.session.execute("component.create", &json!({"ids": [button]})).ok().and_then(|v| v["id"].as_u64()).expect("a component");
    let screen = created(&mut app, json!({"type": "frame", "name": "Frame 3", "x": 300, "y": 0, "width": 300, "height": 300})).expect("a frame");
    let instance = app
        .session
        .execute("instance.create", &json!({"component": main, "parent": screen}))
        .ok()
        .and_then(|v| v["id"].as_u64())
        .expect("an instance");
    let label = app.session.doc().ok().and_then(|d| d.node(figcraft_doc::NodeId(instance)).map(|n| n.children[0].0)).expect("its label");
    app.session.execute("node.set", &json!({"id": label, "props": {"characters": "Place order"}})).expect("overridden");
    let listed = app.session.execute("object.renameFromContent", &json!({"ids": [screen], "list": true})).expect("listed");
    let parts = requests(listed["layers"].as_array().map_or(&[][..], Vec::as_slice), &BTreeMap::new());
    let (asked, _) = &parts[0];
    let layers: Value = asked.split_once("Layers: ").and_then(|(_, l)| serde_json::from_str(l).ok()).unwrap_or_default();
    let frame = layers.as_array().and_then(|l| l.iter().find(|l| l["id"] == json!(screen))).cloned().unwrap_or_default();
    let contains: Vec<&str> = frame["contains"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    assert!(contains.contains(&"Place order"), "{contains:?}");
}

/// The layer ids a request to the stand-in model listed.
fn sent_ids(body: &str) -> BTreeSet<u64> {
    let request: Value = serde_json::from_str(body).unwrap_or_default();
    let text = |c: &Value| match c {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks.iter().filter_map(|b| b["text"].as_str()).collect(),
        _ => String::new(),
    };
    let asked: String = request["messages"].as_array().into_iter().flatten().map(|m| text(&m["content"])).collect();
    let listed: Value = asked.split_once("Layers: ").and_then(|(_, l)| serde_json::from_str(l).ok()).unwrap_or_default();
    listed.as_array().into_iter().flatten().filter_map(|l| l["id"].as_u64()).collect()
}

#[test]
fn rename_layers_on_one_row_of_a_wider_selection_renames_that_row_only() {
    let mut u = crate::layers_drag_tests::Ui::new(figcraft_engine::Session::new());
    let one = created(&mut u.app, json!({"type": "frame", "name": "Frame 1", "x": 0, "y": 0, "width": 100, "height": 100})).expect("a frame");
    let two = created(&mut u.app, json!({"type": "frame", "name": "Frame 2", "x": 200, "y": 0, "width": 100, "height": 100})).expect("a frame");
    let inside = created(&mut u.app, json!({"type": "rectangle", "name": "Rectangle 1", "parent": one, "x": 0, "y": 0, "width": 10, "height": 10}))
        .expect("a rectangle");
    let received =
        connect(&mut u.app, json!({one.to_string(): "Header", inside.to_string(): "Logo", two.to_string(): "Footer"}).to_string()).expect("stand-in");
    u.app.session.execute("select.set", &json!({"ids": [one, two]})).expect("selected");
    u.frame(vec![]);
    // A row of the layers panel opens the menu on that row; the selection stays as it was.
    u.app.ui.context_menu = Some((egui::Pos2::new(700.0, 300.0), vec![figcraft_doc::NodeId(one)]));
    u.frame(vec![]);
    let at = crate::live_tests::text_center(&crate::live_tests::flat(&u.frame_output(vec![]).shapes), "Rename layers");
    u.button(at, true);
    u.button(at, false);
    let deadline = Instant::now() + Duration::from_secs(20);
    while name(&u.app, one).as_deref() != Some("Header") && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
        u.frame(vec![]);
    }
    assert_eq!(name(&u.app, one).as_deref(), Some("Header"));
    assert_eq!(name(&u.app, inside).as_deref(), Some("Logo"), "and what it holds");
    assert_eq!(name(&u.app, two).as_deref(), Some("Frame 2"), "the other selected frame is left alone");
    let sent = sent_ids(&received.recv_timeout(Duration::from_secs(5)).expect("the request reached the model"));
    assert_eq!(sent, BTreeSet::from([one, inside]), "only that row and what it holds were sent");
    assert_eq!(u.app.session.selection().len(), 2, "the selection stays");
}

#[test]
fn a_call_naming_a_file_behind_the_front_tab_is_refused_before_the_model_is_asked() {
    let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
    let frame = created(&mut app, json!({"type": "frame", "name": "Frame 12", "x": 0, "y": 0, "width": 300, "height": 200})).expect("a frame");
    let back = app.session.ds().map(|d| d.uid).expect("a file");
    let received = connect(&mut app, json!({frame.to_string(): "Sign-in card"}).to_string()).expect("stand-in");
    app.session.execute("file.new", &json!({"name": "Second"})).expect("another file");
    let front = app.session.ds().map(|d| d.uid).expect("a file");
    crate::chat::publish_model(&mut app);
    let r = crate::control::handle(
        &mut app,
        &egui::Context::default(),
        "engine.execute",
        &json!({"command": "object.renameFromContent", "params": {"ids": [frame]}, "document": back}),
    );
    assert!(r.as_ref().is_err_and(|e| e.contains("file in front")), "{r:?}");
    assert!(app.chat.rename_job.is_none(), "no request started");
    assert!(received.recv_timeout(Duration::from_millis(300)).is_err(), "the model was not asked");
    assert_eq!(app.session.ds().map(|d| d.uid).ok(), Some(front), "the user's tab stays in front");
}
