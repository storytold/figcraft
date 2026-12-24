//! The file service of FigCraft's [`craft_host::Host`]. The framework's Browse… buttons (Preferences › AI agents…)
//! ask it for a folder, and FigCraft opens its own dialog for them ([`crate::Services::pick_folder`]).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use craft_host::{FileError, Files, NoPickFiles, PendingPick, PickId, PickKind, PickRequest, Picked, WriteIntent};

use crate::FigApp;
use crate::i18n::tr;

/// Folder picks wait here for the app. Everything else is answered as by a host with no file service.
#[derive(Default)]
pub(crate) struct HostFiles {
    rest: NoPickFiles,
    folders: Mutex<Folders>,
}

#[derive(Default)]
struct Folders {
    /// Asked for, and no dialog opened yet.
    asked: Vec<PickId>,
    /// Not answered yet.
    waiting: Vec<(PickId, PickRequest)>,
    answered: Vec<(PickId, Picked)>,
    /// The folder last picked for each purpose; a cancelled pick leaves it.
    last: HashMap<String, PathBuf>,
}

impl HostFiles {
    fn folders(&self) -> MutexGuard<'_, Folders> {
        self.folders.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The folder picks asked for since the last call, with each one's title.
    fn take_asked(&self) -> Vec<(PickId, Option<String>)> {
        let mut folders = self.folders();
        let asked = std::mem::take(&mut folders.asked);
        folders.waiting.iter().filter(|(id, _)| asked.contains(id)).map(|(id, request)| (*id, request.title.clone())).collect()
    }

    /// Answers the pick `id`, unless it was forgotten.
    fn answer(&self, id: PickId, picked: Picked) {
        let mut folders = self.folders();
        let Some(at) = folders.waiting.iter().position(|(waiting, _)| *waiting == id) else { return };
        let (_, request) = folders.waiting.remove(at);
        if let Picked::Paths(paths) = &picked
            && let Some(folder) = paths.first()
        {
            folders.last.insert(request.purpose, folder.clone());
        }
        folders.answered.push((id, picked));
    }
}

impl Files for HostFiles {
    fn pick(&self, request: PickRequest) -> PickId {
        // `rest` numbers every ticket, so they stay distinct; it answers the other kinds itself.
        let id = self.rest.pick(request.clone());
        if request.kind == PickKind::Folder {
            self.rest.forget(id);
            let mut folders = self.folders();
            folders.asked.push(id);
            folders.waiting.push((id, request));
        }
        id
    }

    fn take_answer(&self, id: PickId) -> Option<Picked> {
        let mut folders = self.folders();
        match folders.answered.iter().position(|(answered, _)| *answered == id) {
            Some(at) => Some(folders.answered.remove(at).1),
            None => self.rest.take_answer(id),
        }
    }

    fn forget(&self, id: PickId) {
        let mut folders = self.folders();
        folders.asked.retain(|asked| *asked != id);
        folders.waiting.retain(|(waiting, _)| *waiting != id);
        folders.answered.retain(|(answered, _)| *answered != id);
        self.rest.forget(id);
    }

    fn pending_pick(&self) -> Option<PendingPick> {
        self.folders().waiting.first().map(|(_, request)| PendingPick { request: request.clone(), sheet: false })
    }

    fn read(&self, path: &Path) -> Result<Vec<u8>, FileError> {
        self.rest.read(path)
    }

    fn write(&self, path: &Path, bytes: &[u8], intent: WriteIntent) -> Result<bool, FileError> {
        self.rest.write(path, bytes, intent)
    }

    fn exists(&self, path: &Path) -> bool {
        self.rest.exists(path)
    }

    fn last_folder(&self, purpose: &str) -> Option<PathBuf> {
        self.folders().last.get(purpose).cloned()
    }

    fn save(&self, request: PickRequest, bytes: Vec<u8>) -> PickId {
        self.rest.save(request, bytes)
    }

    fn can_pick(&self) -> bool {
        true
    }

    fn browser_saves(&self) -> bool {
        self.rest.browser_saves()
    }
}

impl FigApp {
    /// Opens the folder dialogs the framework asked for in this frame. Each answers its pick when the dialog
    /// closes. One asked for while another dialog is open is answered as cancelled: FigCraft opens one at a time.
    /// So is one a frame of simulated input asked for ([`figcraft_engine::file_access::automated`]): its answer would
    /// arrive in a later frame, the person's own, and set what only they may choose.
    pub(crate) fn open_host_picks(&mut self, ctx: &egui::Context) {
        for (id, title) in self.host_files.take_asked() {
            if figcraft_engine::file_access::automated() {
                self.host_files.answer(id, Picked::Cancelled);
                self.show_error(tr("Agents can't choose this folder: only a person can").to_string());
                continue;
            }
            if self.pending_dialog.is_some() {
                self.host_files.answer(id, Picked::Cancelled);
                continue;
            }
            let files = Arc::clone(&self.host_files);
            let (asking, window) = (ctx.clone(), ctx.viewport_id());
            let title = title.unwrap_or_else(|| tr("Folder").to_string());
            self.start_pick(
                |services| {
                    let pick = services.pick_folder(&title);
                    Box::pin(async move {
                        files.answer(id, pick.await.map_or(Picked::Cancelled, |folder| Picked::Paths(vec![folder])));
                        // Any window's frame may have polled the dialog: the one that asked shows the answer.
                        asking.request_repaint_of(window);
                        // The answer is the host's: nothing is left for the dialog's own continuation.
                        None
                    })
                },
                false,
                |_, _| {},
            );
            // The next frame polls the dialog.
            ctx.request_repaint();
        }
    }
}
