use super::NodeId;

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("unknown command `{0}`{hint}", hint = crate::cmd::did_you_mean(.0))]
    UnknownCommand(String),
    #[error("command `{0}` is not available right now: {1}")]
    Disabled(String, String),
    #[error("invalid parameters for `{cmd}`: {msg}")]
    BadParams { cmd: String, msg: String },
    #[error("no open document")]
    NoDocument,
    #[error("no such node {0}")]
    NoNode(NodeId),
    #[error("{0}")]
    Other(String),
    /// The default decoder budget was reached and the larger per-file budget is available.
    #[error("{0}")]
    FigImportBudget(String),
    /// `file.open {whole: true}` of a file some of whose content can't be read: nothing was opened.
    #[error("{0}")]
    Incomplete(String),
    /// A preview was asked for with no gesture open (something committed it under a held button).
    /// Not for the user: the canvas drops it, as the drag it belonged to is over.
    #[error("no gesture in progress")]
    NoGesture,
    /// A command run in the background sent a request to a server and runs again with the answer
    /// ([`background`]); never returned to other callers.
    #[error("waiting for the server")]
    Waiting,
    /// A bug: the command panicked. The document was rolled back.
    #[error("internal error in `{cmd}`: {msg} (the document was left as it was before; please report this bug)")]
    Internal { cmd: String, msg: String },
}

impl From<figcraft_doc::DocError> for EngineError {
    fn from(e: figcraft_doc::DocError) -> Self {
        match e {
            figcraft_doc::DocError::NoNode(id) => EngineError::NoNode(id),
            other => EngineError::Other(other.to_string()),
        }
    }
}

/// Why a command that acts on the selection refused: nothing is selected.
pub const NOTHING_SELECTED: &str = "nothing is selected";

/// What [`NOTHING_SELECTED`] adds for a command that also takes the layers as `ids`.
const PASS_IDS: &str = " (pass `ids`)";

impl EngineError {
    /// Command `cmd`, which takes `ids`, refused: none was named and none is selected.
    pub fn nothing_selected(cmd: &str) -> Self {
        EngineError::Disabled(cmd.to_string(), format!("{NOTHING_SELECTED}{PASS_IDS}"))
    }

    /// Command `cmd`, which acts only on the selection, refused: nothing is selected.
    pub fn selection_needed(cmd: &str) -> Self {
        EngineError::Disabled(cmd.to_string(), NOTHING_SELECTED.into())
    }

    /// Whether this is [`nothing_selected`](Self::nothing_selected) or
    /// [`selection_needed`](Self::selection_needed): a key or menu item with nothing selected does
    /// nothing, and the window says nothing about it.
    pub fn is_nothing_selected(&self) -> bool {
        matches!(self, EngineError::Disabled(_, why) if why.strip_suffix(PASS_IDS).unwrap_or(why) == NOTHING_SELECTED)
    }

    /// This error from step `step` of a batch, saying so in its message; the kind stays (errors
    /// without a message stay as they are).
    pub(crate) fn at_step(self, step: usize) -> Self {
        match self {
            EngineError::BadParams { cmd, msg } => EngineError::BadParams { cmd, msg: format!("step {step}: {msg}") },
            EngineError::Other(msg) => EngineError::Other(format!("step {step}: {msg}")),
            EngineError::FigImportBudget(msg) => EngineError::FigImportBudget(format!("step {step}: {msg}")),
            EngineError::Disabled(cmd, msg) => EngineError::Disabled(cmd, format!("step {step}: {msg}")),
            EngineError::Internal { cmd, msg } => EngineError::Internal { cmd, msg: format!("step {step}: {msg}") },
            e => e,
        }
    }

    /// The refusal this error is, when its reason is one of [`MESSAGES`]: a [`Disabled`] error,
    /// from a batch's step or not. The UI shows it in its own language by [`Refusal::key`]; the
    /// error's text (the CLI, MCP and the control channel) stays English.
    ///
    /// [`Disabled`]: EngineError::Disabled
    pub fn refusal(&self) -> Option<Refusal<'_>> {
        let EngineError::Disabled(command, msg) = self else { return None };
        let (step, reason) = match msg.strip_prefix("step ").and_then(|m| m.split_once(": ")) {
            Some((n, rest)) if n.parse::<usize>().is_ok() => (n.parse().ok(), rest),
            _ => (None, msg.as_str()),
        };
        let &(key, english) = MESSAGES.iter().find(|(_, english)| *english == reason)?;
        Some(Refusal { command, step, key, english })
    }
}

/// A refusal [`EngineError::refusal`] recognised: `command` (an id) refused for the reason with
/// stable key `key` (English text `english`), in batch step `step` if one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refusal<'a> {
    pub command: &'a str,
    pub step: Option<usize>,
    pub key: &'static str,
    pub english: &'static str,
}

/// The engine's refusals the UI translates, by stable key (the UI catalogs' `[engine]` table) with
/// their English text. A key never changes once given; a reworded refusal keeps its key.
pub static MESSAGES: &[(&str, &str)] = &[
    ("board.needsBoard", crate::board::NEEDS_BOARD),
    ("board.notOnBoards", crate::board::NOT_ON_BOARDS),
    ("hosted.close", crate::HOSTED_CLOSE),
    ("hosted.name", crate::HOSTED_NAME),
    ("library.readOnly", crate::library::READ_ONLY),
    ("live.commentOnly", crate::live::COMMENT_ONLY),
    ("live.publishing", crate::live::PUBLISHING),
    ("live.viewOnly", crate::live::VIEW_ONLY),
    ("version.previewReadOnly", crate::PREVIEW_READ_ONLY),
];

pub type Result<T> = std::result::Result<T, EngineError>;

pub fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.to_string(), msg: msg.into() }
}
