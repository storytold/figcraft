//! Tab groups: open files' tabs gathered under a named, coloured header that folds them away.
//!
//! A group is a set of open documents (their uids) with a name, a colour and whether it is folded.
//! Its tabs stay side by side in the tab order ([`Session::normalize_tab_groups`] keeps them so); a
//! closed tab leaves its group, and a group with no tabs left is gone. The interface keeps the
//! groups of each window in its saved session ([`crate::restore`]).

use serde_json::{Value, json};

use crate::cmd::CommandSpec;
use crate::params::{boolean, get, string};
use crate::{Result, Session, bad, spec};

/// The colours a group can take, by name: the interface draws each in its theme's tone.
pub const COLORS: [&str; 8] = ["gray", "blue", "purple", "pink", "red", "orange", "yellow", "green"];
/// The longest group name, in characters.
pub const MAX_NAME: usize = 64;

/// A group of tabs.
#[derive(Clone, Debug, PartialEq)]
pub struct TabGroup {
    pub id: u64,
    /// Empty: the header shows how many tabs it holds.
    pub name: String,
    /// One of [`COLORS`].
    pub color: &'static str,
    /// Its tabs are hidden behind the header.
    pub folded: bool,
    /// Its documents' uids.
    pub tabs: Vec<u64>,
}

/// The session's tab groups.
#[derive(Clone, Debug, Default)]
pub struct TabGroups {
    pub list: Vec<TabGroup>,
    next: u64,
}

impl TabGroups {
    /// The group document `uid`'s tab is in.
    pub fn of(&self, uid: u64) -> Option<&TabGroup> {
        self.list.iter().find(|g| g.tabs.contains(&uid))
    }

    pub fn get(&self, id: u64) -> Option<&TabGroup> {
        self.list.iter().find(|g| g.id == id)
    }

    /// A new group of `tabs` (taken out of the groups they were in); its id.
    pub fn create(&mut self, tabs: &[u64], name: String, color: Option<&'static str>, folded: bool) -> u64 {
        self.next += 1;
        let id = self.next;
        // Each new group takes the next colour, past gray.
        let color = color.unwrap_or(COLORS[1 + self.list.len() % (COLORS.len() - 1)]);
        self.list.push(TabGroup { id, name, color, folded, tabs: Vec::new() });
        self.add(id, tabs);
        id
    }

    /// Put `tabs` in group `id`, out of any other.
    pub fn add(&mut self, id: u64, tabs: &[u64]) {
        self.remove(tabs);
        if let Some(g) = self.list.iter_mut().find(|g| g.id == id) {
            g.tabs.extend_from_slice(tabs);
        }
    }

    /// Document `new` takes the place of `old` in its group (a document that replaces another in
    /// the same tab).
    pub fn replace(&mut self, old: u64, new: u64) {
        if old == new || self.of(old).is_none() {
            return;
        }
        self.remove(&[new]);
        for t in self.list.iter_mut().flat_map(|g| g.tabs.iter_mut()).filter(|t| **t == old) {
            *t = new;
        }
    }

    /// Take `tabs` out of their groups.
    pub fn remove(&mut self, tabs: &[u64]) {
        for g in &mut self.list {
            g.tabs.retain(|t| !tabs.contains(t));
        }
    }
}

/// A colour's place in [`COLORS`] by name.
pub fn color(name: &str) -> Option<&'static str> {
    COLORS.iter().copied().find(|c| *c == name)
}

/// A group name: at most [`MAX_NAME`] characters, without control characters or edge spaces.
fn name_of(cmd: &str, p: &Value) -> Result<Option<String>> {
    let Some(v) = get(p, "name") else { return Ok(None) };
    let name = v.as_str().ok_or_else(|| bad(cmd, "`name` must be a string"))?;
    let name: String = name.chars().filter(|c| !c.is_control()).take(MAX_NAME).collect();
    Ok(Some(name.trim().to_string()))
}

fn color_of(cmd: &str, p: &Value) -> Result<Option<&'static str>> {
    let Some(name) = string(p, "color") else { return Ok(None) };
    color(&name).map(Some).ok_or_else(|| bad(cmd, format!("`color` must be one of {}", COLORS.join(", "))))
}

/// The uids of the tabs at `tabs` (places among the open documents), each once.
fn tabs_of(s: &Session, cmd: &str, p: &Value) -> Result<Vec<u64>> {
    let list = get(p, "tabs").and_then(Value::as_array).ok_or_else(|| bad(cmd, "`tabs` must be a list of tab places (0 for the first)"))?;
    let mut uids = Vec::with_capacity(list.len());
    for v in list {
        let uid = v.as_u64().and_then(|i| s.docs.get(usize::try_from(i).ok()?)).map(|d| d.uid).ok_or_else(|| bad(cmd, "no tab there"))?;
        if !uids.contains(&uid) {
            uids.push(uid);
        }
    }
    if uids.is_empty() {
        return Err(bad(cmd, "`tabs` is empty"));
    }
    Ok(uids)
}

fn group_id(s: &Session, cmd: &str, p: &Value) -> Result<u64> {
    let id = get(p, "group").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "`group` must be a tab group's id"))?;
    s.tab_groups.get(id).map(|g| g.id).ok_or_else(|| bad(cmd, "no such tab group"))
}

/// A group as commands return it: its tabs by their places.
fn group_json(s: &Session, g: &TabGroup) -> Value {
    let tabs: Vec<usize> = s.docs.iter().enumerate().filter(|(_, d)| g.tabs.contains(&d.uid)).map(|(i, _)| i).collect();
    json!({"id": g.id, "name": g.name, "color": g.color, "folded": g.folded, "tabs": tabs})
}

impl Session {
    /// Drop closed tabs and empty groups, and put each group's tabs side by side, where its first
    /// tab is. The tab in front stays in front.
    pub fn normalize_tab_groups(&mut self) {
        let open: Vec<u64> = self.docs.iter().map(|d| d.uid).collect();
        for g in &mut self.tab_groups.list {
            g.tabs.retain(|t| open.contains(t));
        }
        self.tab_groups.list.retain(|g| !g.tabs.is_empty());
        let group = |uid: u64| self.tab_groups.of(uid).map(|g| g.id);
        let mut order: Vec<u64> = Vec::with_capacity(open.len());
        for &uid in &open {
            if order.contains(&uid) {
                continue;
            }
            match group(uid) {
                Some(id) => order.extend(open.iter().copied().filter(|u| group(*u) == Some(id))),
                None => order.push(uid),
            }
        }
        if order == open {
            return;
        }
        let active = self.docs.get(self.active).map(|d| d.uid);
        let mut docs = std::mem::take(&mut self.docs);
        docs.sort_by_key(|d| order.iter().position(|u| *u == d.uid));
        self.docs = docs;
        self.active = active.and_then(|a| self.docs.iter().position(|d| d.uid == a)).unwrap_or(0);
    }

    /// Tab `uid` was moved: with `group` given (a group's id, or `null`) it joins that group or
    /// leaves its own; else it joins the group the tabs either side of it share, or stays in its
    /// own when it is still beside one of its tabs.
    pub(crate) fn moved_tab(&mut self, uid: u64, group: Option<Option<u64>>) {
        let to = match group {
            Some(to) => to,
            None => {
                let at = self.docs.iter().position(|d| d.uid == uid).unwrap_or(0);
                let side = |i: Option<usize>| i.and_then(|i| self.docs.get(i)).and_then(|d| self.tab_groups.of(d.uid)).map(|g| g.id);
                let (before, after) = (side(at.checked_sub(1)), side(Some(at + 1)));
                let own = self.tab_groups.of(uid).map(|g| g.id);
                if before.is_some() && before == after { before } else { own.filter(|o| before == Some(*o) || after == Some(*o)) }
            }
        };
        match to {
            Some(id) => self.tab_groups.add(id, &[uid]),
            None => self.tab_groups.remove(&[uid]),
        }
        self.normalize_tab_groups();
    }

    /// `file.moveTab`'s `group`, checked before the tab moves: `None` when it isn't given (the
    /// tab's neighbours decide), `Some(None)` for `null` (out of its group), else the group's id.
    pub(crate) fn move_tab_group(&self, group: Option<&Value>) -> Result<Option<Option<u64>>> {
        match group {
            None => Ok(None),
            Some(Value::Null) => Ok(Some(None)),
            Some(v) => {
                let id = v.as_u64().and_then(|id| self.tab_groups.get(id)).map(|g| g.id);
                id.map(|id| Some(Some(id))).ok_or_else(|| bad("file.moveTab", "no such tab group"))
            }
        }
    }

    /// Move the open documents `uids` to just after the last of group `id`'s other tabs, in the
    /// order given (none when it has no others). The tab in front stays in front.
    fn put_after_group(&mut self, id: u64, uids: &[u64]) {
        let Some(g) = self.tab_groups.get(id) else { return };
        let Some(last) = self.docs.iter().rposition(|d| g.tabs.contains(&d.uid) && !uids.contains(&d.uid)) else { return };
        let after = self.docs[last].uid;
        let active = self.docs.get(self.active).map(|d| d.uid);
        let mut moving: Vec<_> = Vec::with_capacity(uids.len());
        for uid in uids {
            if let Some(i) = self.docs.iter().position(|d| d.uid == *uid) {
                moving.push(self.docs.remove(i));
            }
        }
        let at = self.docs.iter().position(|d| d.uid == after).map_or(self.docs.len(), |i| i + 1);
        self.docs.splice(at..at, moving);
        self.active = active.and_then(|a| self.docs.iter().position(|d| d.uid == a)).unwrap_or(0);
    }
}

fn create(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "tabGroup.create";
    let tabs = tabs_of(s, CMD, p)?;
    let name = name_of(CMD, p)?.unwrap_or_default();
    let color = color_of(CMD, p)?;
    let id = s.tab_groups.create(&tabs, name, color, boolean(p, "folded").unwrap_or(false));
    s.normalize_tab_groups();
    Ok(s.tab_groups.get(id).map(|g| group_json(s, g)).unwrap_or(Value::Null))
}

fn add(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "tabGroup.add";
    let id = group_id(s, CMD, p)?;
    let mut tabs = tabs_of(s, CMD, p)?;
    // The group stays where it is, and the tabs new to it come after its own (which stay put).
    let own = s.tab_groups.get(id).map(|g| g.tabs.clone()).unwrap_or_default();
    tabs.retain(|t| !own.contains(t));
    s.put_after_group(id, &tabs);
    s.tab_groups.add(id, &tabs);
    s.normalize_tab_groups();
    Ok(s.tab_groups.get(id).map(|g| group_json(s, g)).unwrap_or(Value::Null))
}

fn remove(s: &mut Session, p: &Value) -> Result<Value> {
    let tabs = tabs_of(s, "tabGroup.remove", p)?;
    s.tab_groups.remove(&tabs);
    s.normalize_tab_groups();
    list(s)
}

fn set(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "tabGroup.set";
    let id = group_id(s, CMD, p)?;
    let (name, color, folded) = (name_of(CMD, p)?, color_of(CMD, p)?, boolean(p, "folded"));
    let toggle = boolean(p, "toggleFolded").unwrap_or(false);
    let Some(g) = s.tab_groups.list.iter_mut().find(|g| g.id == id) else { return Err(bad(CMD, "no such tab group")) };
    if let Some(name) = name {
        g.name = name;
    }
    if let Some(color) = color {
        g.color = color;
    }
    if let Some(folded) = folded {
        g.folded = folded;
    } else if toggle {
        g.folded = !g.folded;
    }
    let g = g.clone();
    // Its files still reconnecting keep it as it is now.
    s.restore.group_changed(&g);
    Ok(group_json(s, &g))
}

fn ungroup(s: &mut Session, p: &Value) -> Result<Value> {
    let id = group_id(s, "tabGroup.ungroup", p)?;
    s.tab_groups.list.retain(|g| g.id != id);
    // Its files still reconnecting after a restart don't bring it back either.
    s.restore.leave_group(id);
    list(s)
}

fn list(s: &mut Session) -> Result<Value> {
    s.normalize_tab_groups();
    Ok(json!({"groups": s.tab_groups.list.iter().map(|g| group_json(s, g)).collect::<Vec<_>>()}))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "tabGroup.create",
            "Add tabs to new group",
            "{tabs ([places among the open documents, 0 for the first]), name? (at most 64 characters), color? (gray|blue|purple|pink|red|orange|yellow|green; default the next one), folded?}  takes the tabs out of their groups into a new one, side by side where the first of them is → {id, name, color, folded, tabs}",
            false,
            create
        ),
        spec!(
            "tabGroup.add",
            "Add tabs to group",
            "{group (its id), tabs ([places among the open documents])}  moves the tabs into the group, after its tabs → the group",
            false,
            add
        ),
        spec!(
            "tabGroup.remove",
            "Remove tabs from group",
            "{tabs ([places among the open documents])}  takes the tabs out of their groups; a group left with no tabs is gone → {groups}",
            false,
            remove
        ),
        spec!(
            "tabGroup.set",
            "Edit tab group",
            "{group (its id), name? (empty: the header shows how many tabs it holds), color? (gray|blue|purple|pink|red|orange|yellow|green), folded? (true: its tabs are hidden behind its header), toggleFolded? (fold it when unfolded and the other way round)} → the group",
            false,
            set
        ),
        spec!(
            "tabGroup.ungroup",
            "Ungroup tabs",
            "{group (its id)}  the group is gone, its tabs stay open where they are → {groups}",
            false,
            ungroup
        ),
        spec!(
            "tabGroup.list",
            "List tab groups",
            "{}  → {groups: [{id, name, color, folded, tabs: [places among the open documents]}]}",
            false,
            |s, _| list(s)
        ),
    ]
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Session;

    fn session(tabs: usize) -> Session {
        let mut s = Session::new();
        for i in 1..tabs {
            s.execute("file.new", &json!({"name": format!("T{i}")})).unwrap();
        }
        s
    }

    fn names(s: &Session) -> Vec<String> {
        s.docs.iter().map(|d| d.doc.name.clone()).collect()
    }

    #[test]
    fn grouping_puts_the_tabs_side_by_side_and_keeps_the_tab_in_front() {
        let mut s = session(4);
        s.execute("doc.switch", &json!({"index": 3})).unwrap();
        let front = s.docs[s.active].uid;
        let g = s.execute("tabGroup.create", &json!({"tabs": [0, 3], "name": "Work"})).unwrap();
        assert_eq!(g["tabs"], json!([0, 1]));
        assert_eq!(names(&s), ["Untitled", "T3", "T1", "T2"]);
        assert_eq!(s.docs[s.active].uid, front);
        // A tab added later joins the end of the group.
        let id = g["id"].as_u64().unwrap();
        let g = s.execute("tabGroup.add", &json!({"group": id, "tabs": [3]})).unwrap();
        assert_eq!(g["tabs"], json!([0, 1, 2]));
        assert!(s.execute("tabGroup.create", &json!({"tabs": [9]})).is_err());
        assert!(s.execute("tabGroup.set", &json!({"group": id, "color": "chartreuse"})).is_err());
    }

    #[test]
    fn name_colour_and_fold_change_and_ungroup_leaves_the_tabs_open() {
        let mut s = session(3);
        let id = s.execute("tabGroup.create", &json!({"tabs": [1, 2]})).unwrap()["id"].as_u64().unwrap();
        let g = s.execute("tabGroup.set", &json!({"group": id, "name": " Review\u{7}  ", "color": "red", "folded": true})).unwrap();
        assert_eq!((g["name"].as_str(), g["color"].as_str(), g["folded"].as_bool()), (Some("Review"), Some("red"), Some(true)));
        let g = s.execute("tabGroup.set", &json!({"group": id, "toggleFolded": true})).unwrap();
        assert_eq!(g["folded"], json!(false));
        let tabs = s.docs.len();
        let r = s.execute("tabGroup.ungroup", &json!({"group": id})).unwrap();
        assert_eq!(r["groups"], json!([]));
        assert_eq!(s.docs.len(), tabs);
    }

    #[test]
    fn moving_a_tab_takes_it_into_and_out_of_groups() {
        let mut s = session(5);
        let id = s.execute("tabGroup.create", &json!({"tabs": [1, 2, 3]})).unwrap()["id"].as_u64().unwrap();
        let first = s.docs[0].uid;
        // Dropped between two of its tabs: it joins.
        s.execute("file.moveTab", &json!({"from": 0, "to": 1})).unwrap();
        assert_eq!(s.tab_groups.of(first).map(|g| g.id), Some(id));
        // Dragged past the group's end: it leaves.
        s.execute("file.moveTab", &json!({"from": 1, "to": 4})).unwrap();
        assert!(s.tab_groups.of(first).is_none());
        // Moved to a group's edge, a member stays in.
        let last = s.docs[2].uid;
        s.execute("file.moveTab", &json!({"from": 2, "to": 0})).unwrap();
        assert_eq!(s.tab_groups.of(last).map(|g| g.id), Some(id));
        // Named explicitly: into the group (and next to its tabs), or out of it.
        s.execute("file.moveTab", &json!({"from": 4, "to": 4, "group": id})).unwrap();
        assert_eq!(s.tab_groups.of(first).map(|g| g.id), Some(id));
        s.execute("file.moveTab", &json!({"from": 0, "to": 4, "group": null})).unwrap();
        assert!(s.tab_groups.of(last).is_none());
        let groups = s.execute("tabGroup.list", &json!({})).unwrap();
        let tabs: Vec<u64> = groups["groups"][0]["tabs"].as_array().unwrap().iter().filter_map(|v| v.as_u64()).collect();
        assert!(tabs.windows(2).all(|w| w[1] == w[0] + 1), "a group's tabs stay side by side: {tabs:?}");
    }

    #[test]
    fn a_move_into_a_group_that_isnt_there_changes_nothing() {
        let mut s = session(4);
        let id = s.execute("tabGroup.create", &json!({"tabs": [1, 2]})).unwrap()["id"].as_u64().unwrap();
        let before = names(&s);
        assert!(s.execute("file.moveTab", &json!({"from": 1, "to": 3, "group": id + 1})).is_err());
        assert_eq!(names(&s), before, "the order stays");
        let tabs: Vec<u64> =
            s.execute("tabGroup.list", &json!({})).unwrap()["groups"][0]["tabs"].as_array().unwrap().iter().filter_map(|v| v.as_u64()).collect();
        assert_eq!(tabs, [1, 2], "and the group keeps its tabs");
    }

    #[test]
    fn a_tab_moved_onto_its_own_place_keeps_its_group() {
        let mut s = session(3);
        let id = s.execute("tabGroup.create", &json!({"tabs": [1]})).unwrap()["id"].as_u64().unwrap();
        s.execute("file.moveTab", &json!({"from": 1, "to": 1})).unwrap();
        assert_eq!(s.tab_groups.of(s.docs[1].uid).map(|g| g.id), Some(id));
        // Named, the group still decides.
        s.execute("file.moveTab", &json!({"from": 1, "to": 1, "group": null})).unwrap();
        assert!(s.tab_groups.list.is_empty());
    }

    #[test]
    fn a_tab_added_from_before_a_group_goes_after_its_tabs() {
        let mut s = session(4);
        let id = s.execute("tabGroup.create", &json!({"tabs": [2, 3]})).unwrap()["id"].as_u64().unwrap();
        let g = s.execute("tabGroup.add", &json!({"group": id, "tabs": [0]})).unwrap();
        assert_eq!(names(&s), ["T1", "T2", "T3", "Untitled"]);
        assert_eq!(g["tabs"], json!([1, 2, 3]));
    }

    #[test]
    fn adding_a_groups_own_tab_with_a_new_one_leaves_its_own_in_place() {
        let mut s = session(4);
        let id = s.execute("tabGroup.create", &json!({"tabs": [1, 2]})).unwrap()["id"].as_u64().unwrap();
        // Untitled is new to the group; T1 is already in it.
        let g = s.execute("tabGroup.add", &json!({"group": id, "tabs": [0, 1]})).unwrap();
        assert_eq!(names(&s), ["T1", "T2", "Untitled", "T3"]);
        assert_eq!(g["tabs"], json!([0, 1, 2]));
    }

    #[test]
    fn a_failed_batch_takes_back_the_groups_it_made() {
        let mut s = session(3);
        let before = names(&s);
        let r = s.execute(
            "command.batch",
            &json!({"commands": [
                {"command": "tabGroup.create", "params": {"tabs": [0, 2]}},
                {"command": "node.set", "params": {"ids": [999_999], "props": {"name": "x"}}}
            ]}),
        );
        assert!(r.is_err());
        assert_eq!(names(&s), before);
        assert_eq!(s.execute("tabGroup.list", &json!({})).unwrap()["groups"], json!([]));
    }

    #[test]
    fn a_reverted_file_stays_in_its_group() {
        let dir = std::env::temp_dir().join(format!("figcraft-tab-group-revert-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = session(3);
        s.execute("doc.switch", &json!({"index": 1})).unwrap();
        s.execute("file.saveAs", &json!({"path": dir.join("a.figcraft").to_string_lossy()})).unwrap();
        let id = s.execute("tabGroup.create", &json!({"tabs": [1, 2]})).unwrap()["id"].as_u64().unwrap();
        s.execute("doc.switch", &json!({"index": 1})).unwrap();
        s.execute("page.add", &json!({"name": "Unsaved"})).unwrap();
        s.execute("file.revert", &json!({})).unwrap();
        assert_eq!(s.tab_groups.of(s.docs[1].uid).map(|g| g.id), Some(id));
        assert_eq!(s.tab_groups.get(id).map(|g| g.tabs.len()), Some(2));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn closing_a_groups_last_tab_ends_the_group() {
        let mut s = session(3);
        s.execute("tabGroup.create", &json!({"tabs": [2]})).unwrap();
        s.execute("file.close", &json!({"index": 2, "force": true})).unwrap();
        assert_eq!(s.execute("tabGroup.list", &json!({})).unwrap()["groups"], json!([]));
    }
}
