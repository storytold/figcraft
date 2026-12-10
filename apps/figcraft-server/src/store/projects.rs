//! A team's projects (`projects`): with team members on, the team's files can be grouped under
//! names of the team's own. Any member sees the projects and the project each file is in; members
//! who may edit make and rename projects, move the team's files between them (or into none) and
//! publish a new file straight into one; admins remove a project, and its files stay on the team
//! list, in no project. The server key may do all of it. Names are unique in the team (case aside).
//!
//! Kept in `<data>/projects.json`, written atomically: the projects (id, name, when and by whom
//! they were made) and the project each file in one is in, by file id. A file that is removed drops
//! out of it, and so do the files of a project that is removed. A `projects.json` that can't be read
//! is reported and left alone: nobody changes the team's projects until it is restored, and nothing
//! is written over it.

use figcraft_collab::message::{MAX_PROJECTS, ProjectFile, ProjectInfo, TeamFile};
use serde::{Deserialize, Serialize};

use super::members::{ADMINS_ONLY, EDITORS_ONLY, NEEDS_KEY, NOT_TEAM_FILE, OPERATOR};
use super::privacy::Viewer;
use super::{Access, Admin, AdminReply, BTreeMap, Change, FileInfo, Handled, OpenFile, Path, Store, disk, is_bidi_control, now, token, write_json};

/// The team's projects and the project each file is in.
pub const PROJECTS: &str = "projects.json";

/// What a server without team members answers about projects.
pub const NO_PROJECTS: &str = "projects need team members (members = true)";

/// Why a request names a project the team doesn't have.
pub const NO_PROJECT: &str = "the team has no project with that id (it may have been removed)";

/// The longest name a project has (characters).
pub const MAX_PROJECT_NAME: usize = 64;

/// The projects as kept in [`PROJECTS`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Projects {
    #[serde(default)]
    projects: Vec<Project>,
    /// The project each file is in, by file id (a file in none isn't here).
    #[serde(default)]
    files: BTreeMap<String, String>,
}

/// A project of the team.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Project {
    id: String,
    name: String,
    /// When it was made (seconds since 1970, UTC).
    created: u64,
    /// The member who made it, or `operator`.
    by: String,
}

impl Project {
    fn info(&self) -> ProjectInfo {
        ProjectInfo { id: self.id.clone(), name: self.name.clone(), created: self.created }
    }
}

/// Read the projects at `root` (none kept yet: none), or why they can't be read.
pub(super) fn load(root: &Path) -> Result<Projects, String> {
    let path = root.join(PROJECTS);
    if !path.exists() {
        return Ok(Projects::default());
    }
    disk::read_capped(&path, 16 << 20).and_then(|b| serde_json::from_slice(&b).map_err(|e| format!("{PROJECTS} is damaged ({e})")))
}

/// A project's name as everyone sees it: trimmed, without control or bidi characters, 1 to
/// [`MAX_PROJECT_NAME`] characters.
pub(crate) fn project_name(s: &str) -> Result<String, String> {
    let name: String = s.chars().filter(|c| !c.is_control() && !is_bidi_control(*c)).collect();
    let name = name.trim();
    if !(1..=MAX_PROJECT_NAME).contains(&name.chars().count()) {
        return Err(format!("a project's name is 1 to {MAX_PROJECT_NAME} characters"));
    }
    Ok(name.to_string())
}

/// A request about the team's projects (answered on a member connection, or for the server key as
/// the team's top admin).
pub(super) fn about_projects(req: &Admin) -> bool {
    matches!(
        req,
        Admin::TeamProjects
            | Admin::CreateProject { .. }
            | Admin::RenameProject { .. }
            | Admin::RemoveProject { .. }
            | Admin::MoveFile { .. }
            | Admin::PublishInto { .. }
    )
}

impl Projects {
    /// A new id (12 hex digits), not a project's yet.
    fn new_id(&self) -> Result<String, String> {
        loop {
            let id = format!("{:012x}", token::random()? >> 16);
            if !self.projects.iter().any(|p| p.id == id) {
                return Ok(id);
            }
        }
    }

    fn at(&self, id: &str) -> Result<usize, String> {
        self.projects.iter().position(|p| p.id == id).ok_or_else(|| NO_PROJECT.to_string())
    }

    /// Whether no project but `me` is named `name` (case aside): two projects under one name
    /// couldn't be told apart.
    fn name_free(&self, name: &str, me: Option<&str>) -> Result<(), String> {
        let taken = |p: &&Project| Some(p.id.as_str()) != me && p.name.to_lowercase() == name.to_lowercase();
        match self.projects.iter().find(taken) {
            Some(_) => Err(format!("the team already has a project named {name}: choose another name")),
            None => Ok(()),
        }
    }

    /// The project `file` is in, when it still exists.
    fn of(&self, file: &str) -> Option<String> {
        self.files.get(file).filter(|p| self.projects.iter().any(|q| q.id == **p)).cloned()
    }
}

impl Store {
    /// The team's projects, when the operator turned members on and their file could be read.
    fn projects(&self) -> Result<&Projects, String> {
        if !self.cfg.hosting.members {
            return Err(NO_PROJECTS.into());
        }
        self.projects.as_ref().map_err(|e| format!("the team's projects can't be read on the server ({e}): tell its operator"))
    }

    /// Keep `next` as the team's projects (nothing changes when it can't be written). What it
    /// says about files that are gone, or about projects that are, is forgotten on the way.
    fn keep_projects(&mut self, mut next: Projects) -> Result<(), String> {
        let Projects { projects, files } = &mut next;
        // A file skipped at startup (damaged) keeps its project: it may be restored.
        files.retain(|file, project| projects.iter().any(|p| p.id == *project) && (self.files.contains_key(file) || self.dir(file).exists()));
        write_json(&self.root.join(PROJECTS), &next).map_err(|e| format!("couldn't keep the team's projects: {e}"))?;
        self.projects = Ok(next);
        Ok(())
    }

    /// File `file` was removed: it is in no project any more. When that can't be written, the
    /// next change of the projects forgets it (it is never listed meanwhile: it is gone).
    pub(super) fn forget_project(&mut self, file: &str) {
        let Ok(projects) = &self.projects else { return };
        if !projects.files.contains_key(file) {
            return;
        }
        let mut next = projects.clone();
        next.files.remove(file);
        if let Err(e) = self.keep_projects(next) {
            log::warn!("file {file}: removed, but {e}");
        }
    }

    /// A request about the team's projects by member `by` (`None`: the operator), who opens the
    /// team's files with `access` and may be an `admin`.
    pub(super) fn project_request(
        &mut self,
        by: Option<&str>,
        access: Access,
        admin: bool,
        req: Admin,
        open: &dyn Fn(&str) -> Option<OpenFile>,
    ) -> Handled {
        let refused = |reason: &str| Handled::from(AdminReply::Failed { reason: reason.to_string() });
        let done = |r: Result<(), String>| r.map_or_else(|reason| refused(&reason), |()| AdminReply::Done.into());
        let by_name = by.unwrap_or(OPERATOR);
        let viewer = Viewer::of(by);
        // Another member's private file is answered as one that isn't the team's.
        let unseen = match &req {
            Admin::MoveFile { file, .. } => self.sees(file, viewer).err(),
            _ => None,
        };
        match req {
            Admin::TeamProjects => self.team_projects(access, viewer, open).unwrap_or_else(|reason| AdminReply::Failed { reason }).into(),
            Admin::RemoveProject { .. } if !admin => refused(ADMINS_ONLY),
            Admin::RemoveProject { id } => done(self.remove_project(&id)),
            _ if access != Access::Edit => refused(EDITORS_ONLY),
            Admin::CreateProject { name } => {
                self.create_project(by_name, &name).map_or_else(|reason| refused(&reason), |p| AdminReply::Project(p).into())
            }
            Admin::RenameProject { id, name } => done(self.rename_project(&id, &name)),
            Admin::MoveFile { .. } if unseen.is_some() => refused(unseen.as_deref().unwrap_or(NOT_TEAM_FILE)),
            Admin::MoveFile { file, project } => done(self.move_file(&file, project.as_deref())),
            Admin::PublishInto { name, snapshot, project } => self
                .publish_into(by_name, &name, &snapshot, project.as_deref())
                .map_or_else(|reason| refused(&reason), |f| AdminReply::Files(vec![f]).into()),
            _ => refused(NEEDS_KEY),
        }
    }

    /// The team list as `viewer`, who opens its files with `access`, sees it, each file with its
    /// project, whom it is private to and whether it is archived, and the projects by name.
    fn team_projects(&self, access: Access, viewer: Viewer, open: &dyn Fn(&str) -> Option<OpenFile>) -> Result<AdminReply, String> {
        let projects = self.projects()?;
        // Read for the server key too: a list that says nothing private would mislead it.
        let marks = self.team_files()?;
        let (web, files) = match self.team_with(access, viewer, open) {
            AdminReply::Team { web, files } => (web, files),
            AdminReply::Failed { reason } => return Err(reason),
            _ => return Err("the team list couldn't be read".into()),
        };
        let file = |team: TeamFile| {
            let id = &team.file.id;
            ProjectFile { private_to: marks.private_to(id).map(str::to_string), archived: marks.archived(id), project: projects.of(id), team }
        };
        let files = files.into_iter().map(file).collect();
        let mut list: Vec<ProjectInfo> = projects.projects.iter().map(Project::info).collect();
        list.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.id.cmp(&b.id)));
        Ok(AdminReply::TeamProjects { web, files, projects: list })
    }

    /// A new project named `name`, made `by` a member (an id) or the operator.
    fn create_project(&mut self, by: &str, name: &str) -> Result<ProjectInfo, String> {
        let name = project_name(name)?;
        let mut next = self.projects()?.clone();
        if next.projects.len() >= MAX_PROJECTS {
            return Err(format!("a team has at most {MAX_PROJECTS} projects: remove one first"));
        }
        next.name_free(&name, None)?;
        let project = Project { id: next.new_id()?, name, created: now(), by: by.to_string() };
        next.projects.push(project.clone());
        self.keep_projects(next)?;
        log::info!("event=project_created project={} by={by}", project.id);
        Ok(project.info())
    }

    /// Project `id`'s new name.
    fn rename_project(&mut self, id: &str, name: &str) -> Result<(), String> {
        let name = project_name(name)?;
        let mut next = self.projects()?.clone();
        let at = next.at(id)?;
        next.name_free(&name, Some(id))?;
        if let Some(p) = next.projects.get_mut(at) {
            p.name = name;
        }
        self.keep_projects(next)?;
        log::info!("event=project_renamed project={id}");
        Ok(())
    }

    /// Remove project `id`: its files stay on the team list, in no project.
    fn remove_project(&mut self, id: &str) -> Result<(), String> {
        let mut next = self.projects()?.clone();
        let at = next.at(id)?;
        next.projects.remove(at);
        next.files.retain(|_, p| p != id);
        self.keep_projects(next)?;
        log::info!("event=project_removed project={id}");
        Ok(())
    }

    /// Put `file` (one of the team's) in `project`, or in none.
    fn move_file(&mut self, file: &str, project: Option<&str>) -> Result<(), String> {
        let mut next = self.projects()?.clone();
        let before = next.of(file);
        match project {
            Some(p) => {
                next.at(p)?;
                next.files.insert(file.to_string(), p.to_string());
            }
            None => {
                next.files.remove(file);
            }
        }
        if before.as_deref() == project {
            return Ok(());
        }
        self.keep_projects(next)?;
        log::info!("event=file_moved file={file} project={}", project.unwrap_or("none"));
        Ok(())
    }

    /// Publish a new team file `by` a member (an id) or the operator, straight into `project` (or
    /// none). Nothing is kept when the project doesn't exist, and a file that couldn't be put in it
    /// is removed again: it lands in the project, or the request fails.
    fn publish_into(&mut self, by: &str, name: &str, snapshot: &[Change], project: Option<&str>) -> Result<FileInfo, String> {
        if let Some(p) = project {
            self.projects()?.at(p)?;
        }
        let file = self.publish_member(by, name, snapshot)?;
        let Some(p) = project else { return Ok(file) };
        if let Err(e) = self.move_file(&file.id, Some(p)) {
            if let Err(gone) = self.remove(&file.id) {
                log::warn!("file {}: published, but not into its project ({e}), and not removed again: {gone}", file.id);
            }
            return Err(e);
        }
        Ok(file)
    }
}
