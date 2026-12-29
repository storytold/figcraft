//! The installed networking ([`LiveLink`]), behind one door.
//!
//! Invariant: a command gets the link from [`Transport::reach`] only, which refuses while
//! automation roots confine the work, unless it names a server they allow. The field is private to
//! this file, so a new command can't take the link past that check by mistake: the other way
//! ([`Transport::unchecked`]) says what it is. Without this, a confined agent that may not host a
//! private session could still make an invite to one the person started, and let someone in on it.

use super::host::unavailable;
use super::{EngineError, LiveLink, Result};

#[derive(Default)]
pub(super) struct Transport(Option<Box<dyn LiveLink>>);

impl Transport {
    pub(super) fn install(&mut self, link: Box<dyn LiveLink>) {
        self.0 = Some(link);
    }

    /// The link, to look at.
    pub(super) fn get(&self) -> Option<&dyn LiveLink> {
        self.0.as_deref()
    }

    /// The link, for command `cmd` to reach `target`: the invite link of a join or of a session
    /// joined again, the server address a file is published to. `None`: what the command changes
    /// is on no server (a session this app hosts, who gets into it, the home router). While
    /// automation roots confine the work, only a target on a server they allow may be reached, so
    /// a command without one is refused whatever they allow.
    pub(super) fn reach(&mut self, cmd: &str, target: Option<&str>) -> Result<&mut (dyn LiveLink + 'static)> {
        let link = self.0.as_deref_mut().ok_or_else(|| unavailable(cmd))?;
        if let Some(roots) = crate::file_access::current() {
            let allowed = target.is_some_and(|t| match cmd {
                "collab.join" | "collab.reconnect" => link.automation_join_allowed(t, roots.allowed_servers()),
                "collab.publish" | "collab.share" => link.automation_server_allowed(t, roots.allowed_servers()),
                _ => false,
            });
            if !allowed {
                return Err(EngineError::Disabled(cmd.to_string(), crate::file_access::NETWORK_REFUSED.into()));
            }
        }
        Ok(link)
    }

    /// The link without the check, for what no command decides: polling, presence and edits of a
    /// session that is on, ending one, and callers that check for themselves
    /// (`file_access::network_refused`). Never for a command that opens a way in, or lets
    /// someone in.
    pub(super) fn unchecked(&mut self) -> Option<&mut (dyn LiveLink + 'static)> {
        self.0.as_deref_mut()
    }
}
