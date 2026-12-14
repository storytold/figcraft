//! Review decisions keyed by the display name invited to review a branch.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Decision {
    Requested,
    Approved,
    ChangesRequested,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchReview {
    pub decision: Decision,
    pub note: String,
}

pub type Reviewers = BTreeMap<String, BranchReview>;

const MAX_REVIEWERS: usize = 64;

/// Check a complete list from a file or a server, including decisions already given.
pub fn valid_reviewers(rows: &Reviewers) -> bool {
    rows.len() <= MAX_REVIEWERS && rows.iter().all(|(name, review)| review.validate(name, rows).is_ok())
}

impl BranchReview {
    pub fn validate(&self, name: &str, reviewers: &Reviewers) -> Result<(), &'static str> {
        if name.is_empty() || name != name.trim() || name.len() > 256 || name.chars().any(char::is_control) {
            return Err("enter a reviewer display name of at most 256 bytes");
        }
        if self.note.len() > 4096 {
            return Err("a review note can have at most 4096 bytes");
        }
        if !reviewers.contains_key(name) {
            if self.decision != Decision::Requested {
                return Err("this person has not been asked to review");
            }
            if reviewers.len() >= MAX_REVIEWERS {
                return Err("the branch already has 64 reviewers");
            }
        }
        Ok(())
    }
}
