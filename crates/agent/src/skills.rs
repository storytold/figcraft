//! FigCraft's skills: named instructions for a kind of work (a mobile screen, a landing page, a
//! review…). The mechanism (the file format, the person's own skills in `agent-skills/` beside
//! `agents.json`, the catalog and the `load_skill` tool) is craft-agent's; FigCraft ships the
//! built-in ones. The person attaches a skill to a request with `/` in the composer.

use std::path::Path;

pub use craft_agent::skills::{Skill, SkillBook, TOOL_NAME, call, catalog, find, parse, save, to_text, tool_definition};

/// The built-in skills and the person's own from `dir` (theirs replace a built-in one of the same
/// name).
pub fn load(dir: Option<&Path>) -> Vec<Skill> {
    craft_agent::skills::load(builtins(), dir)
}

/// The skills that come with the app (our own wording).
pub fn builtins() -> Vec<Skill> {
    vec![
        Skill::builtin(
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
        Skill::builtin(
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
        Skill::builtin(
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
        Skill::builtin(
            "Design system setup",
            "Making or completing the file's design system on the page '00 · Design System': tokens, styles, foundations and base components.",
            r#"
- Everything goes on the page '00 · Design System', first in the file. `design_system` with a spec makes the page, the variables (Primitives, Theme with Light/Dark, Sizes), the text and shadow styles, the review settings and a 'Design guidelines' text; call it first when they are missing, and use what it made instead of a second set.
- Lay the page out in sections side by side (frames with vertical auto layout, 80 apart, each with a heading in Heading 2): Colour (a swatch per Theme role, one frame per mode with variable.setMode), Type (a line per text style with its size and weight), Spacing and corners (bars and squares bound to the Sizes variables), Elevation (cards with Shadow/S, M, L), Icons (the set and style from the guidelines, with a few sample icons drawn as vectors on the icon grid), and the Design guidelines text.
- Components on the same page, in a "Components" section: Button (Primary, Secondary, Ghost; Default, Hover, Disabled), Input (Default, Focus, Error), Card, Badge, Icon button, as component sets with auto layout, every colour, radius and gap bound to the variables (variable.bind, fill {$var}) and text in the text styles.
- Check contrast of text on its background in both modes before finishing.
"#,
        ),
        Skill::builtin(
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
    use std::sync::{Arc, RwLock};

    use serde_json::json;

    use super::*;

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
