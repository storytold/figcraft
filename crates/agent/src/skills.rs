//! Skills: named instructions for a kind of work (a mobile screen, a landing page, a review…).
//!
//! A skill is a Markdown file with a small header:
//!
//! ```text
//! ---
//! name: Landing page
//! description: When to use it, in one line (the model reads this to decide).
//! ---
//! The instructions.
//! ```
//!
//! The app ships a few (built in, read-only); the person's own live in `agent-skills/` beside
//! `agents.json`, and one with the same name as a built-in one replaces it. The person attaches a
//! skill to a request with `/` in the composer; the model sees the list (names and descriptions)
//! and loads one it needs with the `load_skill` tool, so only the skills used cost tokens.

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use serde_json::{Value, json};

/// The tool the model loads a skill with.
pub const TOOL_NAME: &str = "load_skill";

/// The longest skill body kept (a skill is instructions, not a document).
const MAX_BODY: usize = 20_000;

#[derive(Clone, Debug, PartialEq)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub body: String,
    /// Shipped with the app (read-only).
    pub builtin: bool,
    /// The person's file, for one of their own.
    pub file: Option<PathBuf>,
}

/// The skills the agent can load, shared between the panel (which keeps it current) and the agent
/// thread (which answers `load_skill`).
pub type SkillBook = Arc<RwLock<Vec<Skill>>>;

/// Read a skill file's text: its header's name and description, and the body after it.
pub fn parse(text: &str) -> Option<(String, String, String)> {
    let text = text.trim_start_matches('\u{feff}');
    let rest = text.strip_prefix("---")?;
    let end = rest.find("\n---")?;
    let (head, body) = (&rest[..end], &rest[end + 4..]);
    let field = |key: &str| {
        head.lines().find_map(|l| {
            let (k, v) = l.split_once(':')?;
            (k.trim().eq_ignore_ascii_case(key)).then(|| v.trim().trim_matches('"').to_string())
        })
    };
    let name = field("name").filter(|n| !n.is_empty())?;
    let description = field("description").unwrap_or_default();
    let body = body.trim_start_matches(['\r', '\n']).trim_end().to_string();
    Some((name, description, body))
}

/// A skill as the text of its file.
pub fn to_text(name: &str, description: &str, body: &str) -> String {
    let one_line = |s: &str| s.replace(['\r', '\n'], " ").trim().to_string();
    format!("---\nname: {}\ndescription: {}\n---\n{}\n", one_line(name), one_line(description), body.trim())
}

/// The built-in skills and the person's own from `dir` (theirs replace a built-in one of the same
/// name), sorted by name.
pub fn load(dir: Option<&Path>) -> Vec<Skill> {
    let mut skills = builtins();
    let mut own = Vec::new();
    if let Some(dir) = dir
        && let Ok(entries) = std::fs::read_dir(dir)
    {
        for e in entries.flatten() {
            let path = e.path();
            if path.extension().and_then(|x| x.to_str()) != Some("md") {
                continue;
            }
            let text = match std::fs::read_to_string(&path) {
                Ok(t) => t,
                Err(e) => {
                    log::debug!("can't read a skill file: {}", e.kind());
                    continue;
                }
            };
            if let Some((name, description, body)) = parse(&text) {
                let body = crate::neutral::clip(&body, MAX_BODY);
                own.push(Skill { name, description, body, builtin: false, file: Some(path) });
            }
        }
    }
    for s in own {
        skills.retain(|b| !b.name.eq_ignore_ascii_case(&s.name));
        skills.push(s);
    }
    skills.sort_by_key(|s| s.name.to_lowercase());
    skills
}

/// Write one of the person's skills to `dir` (replacing `old`, its file before a rename).
pub fn save(dir: &Path, name: &str, description: &str, body: &str, old: Option<&Path>) -> Result<PathBuf, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("a skill needs a name".into());
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("can't create the skills folder: {}", e.kind()))?;
    let path = dir.join(format!("{}.md", slug(name)));
    let text = to_text(name, description, body);
    let write_err = |e: std::io::Error| format!("can't write the skill file: {}", e.kind());
    // Two names can share a file name ("Brand voice", "Brand-voice"): only this skill's own file is
    // replaced; any other file there, unreadable or not a skill included, is left alone.
    let own = old == Some(path.as_path())
        || std::fs::read_to_string(&path).ok().and_then(|t| parse(&t)).is_some_and(|(other, _, _)| other.eq_ignore_ascii_case(name));
    if own {
        std::fs::write(&path, text).map_err(write_err)?;
    } else {
        use std::io::Write as _;
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&path).map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                format!(
                    "another file is saved as {}; give this skill a different name",
                    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
                )
            } else {
                write_err(e)
            }
        })?;
        file.write_all(text.as_bytes()).map_err(write_err)?;
    }
    if let Some(old) = old
        && old != path
        && let Err(e) = std::fs::remove_file(old)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("can't remove the old skill file: {}", e.kind());
    }
    Ok(path)
}

/// A file name for a skill's name.
fn slug(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    let s = s.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-");
    if s.is_empty() { "skill".into() } else { s.chars().take(60).collect() }
}

/// The skill named `name` (case does not matter).
pub fn find(book: &SkillBook, name: &str) -> Option<Skill> {
    let name = name.trim().trim_start_matches('/');
    book.read().ok()?.iter().find(|s| s.name.eq_ignore_ascii_case(name)).cloned()
}

/// What the model is told about the skills it can load.
pub fn catalog(skills: &[Skill]) -> Option<String> {
    if skills.is_empty() {
        return None;
    }
    let mut text = format!(
        "[Skills: instructions for kinds of work. When one fits the request, call `{TOOL_NAME}` with its name before you start, and follow it.]"
    );
    for s in skills {
        text.push_str(&format!("\n- {}: {}", s.name, s.description));
    }
    Some(text)
}

/// The `load_skill` tool, as the tool list has it.
pub fn tool_definition() -> Value {
    json!({
        "name": TOOL_NAME,
        "description": "Load a skill: instructions for a kind of work (the list of skills comes with the request). Call it before starting work that a skill fits.",
        "inputSchema": {
            "type": "object",
            "properties": {"name": {"type": "string", "description": "The skill's name, as listed"}},
            "required": ["name"]
        }
    })
}

/// Answer a `load_skill` call: the skill's instructions, or why not (`false`).
pub fn call(book: &SkillBook, args: &Value) -> (String, bool) {
    let name = args.get("name").and_then(Value::as_str).unwrap_or("");
    match find(book, name) {
        Some(s) => (format!("Skill \"{}\":\n{}", s.name, s.body), true),
        None => {
            let names: Vec<String> = book.read().map(|b| b.iter().map(|s| s.name.clone()).collect()).unwrap_or_default();
            (format!("No skill named \"{name}\". Skills: {}", names.join(", ")), false)
        }
    }
}

fn builtin(name: &str, description: &str, body: &str) -> Skill {
    Skill { name: name.into(), description: description.into(), body: body.trim().into(), builtin: true, file: None }
}

/// The skills that come with the app (our own wording).
pub fn builtins() -> Vec<Skill> {
    vec![
        builtin(
            "Mobile app screen",
            "Designing a phone app screen or flow (iOS or Android).",
            r#"
- One frame per screen, 390 x 844, named after the screen. Several screens sit in a row, 80 apart.
- Vertical auto layout for the screen; leave 47 at the top (status bar) and 34 at the bottom (home indicator).
- Padding 16 or 20 at the sides; spacing in steps of 4 (8, 12, 16, 24, 32).
- Touch targets at least 44 high; primary action at the bottom, full width, within thumb reach.
- Type: title 28-34 bold, section 17-20 semibold, body 15-17, caption 12-13. At most three sizes per screen.
- Navigation: a top bar with title and back, or a bottom tab bar with 3-5 items (icon and label).
- Use the file's variables, styles and components first; make a component for anything repeated.
- Real copy, not lorem ipsum, in the language the user writes in.
"#,
        ),
        builtin(
            "Landing page",
            "Designing a marketing website page or section (desktop first).",
            r#"
- A 1440 wide frame, content at most 1200 wide and centred; vertical auto layout, sections 96-128 apart.
- Order: navigation, hero (headline, one-line value, primary and secondary action, visual), proof (logos or numbers), features (3-6, icon, title, one sentence), how it works or a showcase, testimonials, pricing if asked, FAQ, final call to action, footer.
- Hero headline 56-72, section titles 36-44, body 18. One primary colour for actions only.
- Each section is its own frame named after it, so it can be moved or reused.
- Real, specific copy for the product the user describes; no lorem ipsum.
- When asked for mobile too, add a 390 wide frame with the same section names, stacked to one column.
"#,
        ),
        builtin(
            "Design review",
            "Checking a design for problems (contrast, spacing, alignment, consistency) and fixing them.",
            r#"
Measure first, then judge. FigCraft's own checker does the measuring; you do what it cannot.
1. If the file has a design brief, its spacing step, corners, brand colours and contrast target are already the review settings (design.configure); otherwise run design.configure with the grid, radii and brand colours the design uses.
2. run_command design.audit on the selection, or on the frames you made (ids), with the Theme mode you designed in (modes: {Theme: Light}). Read the score, the counts and each finding (rule, node, message, fixable).
3. run_command design.fix with the same scope (dryRun first if many layers change): it repairs the fixable findings in one undo step. Then design.audit again to confirm.
4. Fix the rest by hand where it is safe (text colour for contrast, a gap onto the step, a raw colour onto a Theme variable); leave content and naming to the user unless asked.
5. Then look: a screenshot of the frames, compared with the request, for what no rule measures: hierarchy, balance, alignment between sections, empty or crowded areas, copy that does not fit.
6. Report briefly: the score before and after, what you fixed, and what is left as a suggestion with where it is.
"#,
        ),
        builtin(
            "Design system setup",
            "Making or completing the file's design system on the page '00 · Design System': tokens, styles, foundations and base components.",
            r#"
- Everything goes on the page '00 · Design System', first in the file. `design_system` with a spec makes the page, the variables (Primitives, Theme with Light/Dark, Sizes), the text and shadow styles, the review settings and a 'Design guidelines' text; call it first when they are missing, and use what it made instead of a second set.
- Lay the page out in sections side by side (frames with vertical auto layout, 80 apart, each with a heading in Heading 2): Colour (a swatch per Theme role, one frame per mode with variable.setMode), Type (a line per text style with its size and weight), Spacing and corners (bars and squares bound to the Sizes variables), Elevation (cards with Shadow/S, M, L), Icons (the set and style from the guidelines, with a few sample icons drawn as vectors on the icon grid), and the Design guidelines text.
- Components on the same page, in a "Components" section: Button (Primary, Secondary, Ghost; Default, Hover, Disabled), Input (Default, Focus, Error), Card, Badge, Icon button, as component sets with auto layout, every colour, radius and gap bound to the variables (variable.bind, fill {$var}) and text in the text styles.
- Check contrast of text on its background in both modes before finishing.
"#,
        ),
        builtin(
            "Dark mode",
            "Making a dark version of a design or adding a dark theme.",
            r#"
- Prefer variables: add a Dark mode to the colour collection and set each semantic colour; switch the frame's mode instead of repainting layers.
- Without variables, duplicate the frame beside the original, named "... / Dark", and recolour it.
- Backgrounds near #0F1115-#1A1D23, surfaces a step lighter; text #E8EAED and muted #9AA0A6; keep 4.5:1 contrast.
- Lower the saturation of bright brand colours a little; shadows become subtle borders or lighter surfaces.
"#,
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_skill_file_reads_back_as_it_was_written() {
        let text = to_text("Brand voice", "Writing copy\nfor us", "- Friendly\n- Short");
        let (name, description, body) = parse(&text).expect("a skill");
        assert_eq!(name, "Brand voice");
        assert_eq!(description, "Writing copy for us", "the description stays one line");
        assert_eq!(body, "- Friendly\n- Short");
        assert!(parse("no header here").is_none());
        assert!(parse("---\ndescription: x\n---\nbody").is_none(), "a skill needs a name");
    }

    #[test]
    fn the_persons_skill_replaces_a_builtin_one_of_the_same_name() {
        let dir = std::env::temp_dir().join(format!("figcraft-skills-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        save(&dir, "landing PAGE", "Ours", "Our rules", None).expect("saved");
        let skills = load(Some(&dir));
        let landing: Vec<&Skill> = skills.iter().filter(|s| s.name.eq_ignore_ascii_case("landing page")).collect();
        assert_eq!(landing.len(), 1);
        assert!(!landing[0].builtin);
        assert_eq!(landing[0].body, "Our rules");
        assert!(skills.iter().any(|s| s.builtin), "the other built-in skills stay");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_skill_never_overwrites_another_with_the_same_file_name() {
        let dir = std::env::temp_dir().join(format!("figcraft-skills-clash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let first = save(&dir, "Brand voice", "", "One", None).expect("saved");
        assert!(save(&dir, "Brand-voice", "", "Two", None).is_err(), "a different skill, the same file");
        save(&dir, "brand voice", "", "Edited", None).expect("the same skill saves again");
        save(&dir, "Brand voice", "", "Again", Some(&first)).expect("editing it in place");
        assert!(load(Some(&dir)).iter().any(|s| s.body == "Again"));
        let notes = dir.join("notes.md");
        std::fs::write(&notes, "not a skill").expect("write");
        assert!(save(&dir, "Notes", "", "Mine", None).is_err(), "a file that is not a skill stays");
        assert_eq!(std::fs::read_to_string(&notes).ok().as_deref(), Some("not a skill"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_skill_answers_with_the_instructions_or_the_names_there_are() {
        let book: SkillBook = Arc::new(RwLock::new(builtins()));
        let (text, ok) = call(&book, &json!({"name": "dark mode"}));
        assert!(ok);
        assert!(text.contains("variables"));
        let (text, ok) = call(&book, &json!({"name": "nope"}));
        assert!(!ok);
        assert!(text.contains("Dark mode"), "it lists what there is");
    }
}
