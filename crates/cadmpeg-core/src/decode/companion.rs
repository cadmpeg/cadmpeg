// SPDX-License-Identifier: Apache-2.0
//! Files that a decoded input names by path.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::fmt::{self, Debug, Display};
use std::io;

use crate::CodecError;

use super::context::DecodeContext;
use super::fork::ForkAccount;
use super::view::{u64_from_index, View};

/// A file that a [`Companions`] source opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Companion {
    /// The identity of the file: equal for every path that names it, and
    /// the anchor of the paths that it names in turn. It can hold a path of
    /// the local machine, so no message states it.
    pub id: String,
    /// The content of the file.
    pub bytes: Vec<u8>,
}

/// Why a companion file is not available. It names no file: the caller names
/// the file as the document does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompanionError {
    /// No file has the name.
    NotFound,
    /// The file is not looked for or not read, for the reason given.
    Unread(String),
}

impl Display for CompanionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotFound => "not found",
            Self::Unread(reason) => reason,
        })
    }
}

impl std::error::Error for CompanionError {}

impl From<io::Error> for CompanionError {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::NotFound => Self::NotFound,
            _ => Self::Unread(error.to_string()),
        }
    }
}

/// A source of the files that a decoded input names by path.
pub trait Companions: Debug {
    /// Opens the file that `path` names, read relative to the file that
    /// `anchor` identifies, or to the decoded input when `anchor` is
    /// `None`. A file longer than `max_bytes` is refused.
    fn open(
        &self,
        anchor: Option<&str>,
        path: &str,
        max_bytes: u64,
    ) -> Result<Companion, CompanionError>;

    /// The identity of the file that `path` names, read relative to
    /// `anchor` as [`Companions::open`] reads it, without reading the file.
    /// The identity is the one `open` gives. The default refuses: the
    /// source opens files only.
    fn locate(&self, _anchor: Option<&str>, _path: &str) -> Result<String, CompanionError> {
        Err(CompanionError::Unread(
            "the companion file source does not locate files".to_owned(),
        ))
    }

    /// The identity of the decoded input itself, when the source knows it.
    fn root_id(&self) -> Option<String> {
        None
    }
}

/// The result of a companion request.
#[derive(Debug, Clone)]
pub enum CompanionLoad<'a> {
    /// The opened file: its identity, and its content in a derived space.
    Loaded {
        /// The identity of the file.
        id: String,
        /// The content of the file.
        view: View<'a>,
    },
    /// The file is not available.
    Unavailable(CompanionError),
}

fn no_source() -> CompanionError {
    CompanionError::Unread("the decode has no companion file source".to_owned())
}

impl<'a> DecodeContext<'a> {
    /// Attaches the source of the files that the input names.
    #[must_use]
    pub fn with_companions(mut self, companions: &'a dyn Companions) -> Self {
        self.companions = Some(companions);
        self
    }

    /// Opens the file that `path` names, relative to the file that
    /// `anchor` identifies, charges its length to the input budget, and
    /// places its content in a derived space.
    pub fn open_companion(
        &self,
        anchor: Option<&str>,
        path: &str,
    ) -> Result<CompanionLoad<'a>, CodecError> {
        let Some(companions) = self.companions else {
            if let Some(refusal) = self
                .budget
                .abandon_fork_if(ForkAccount::companions, "open companion file")
            {
                return Err(refusal.into());
            }
            return Ok(CompanionLoad::Unavailable(no_source()));
        };
        let max = self
            .policy()
            .limits
            .max_input_bytes
            .checked_sub(self.budget.input_bytes())
            .ok_or_else(|| self.refuse_input_limit(0, "open companion file"))?;
        match companions.open(anchor, path, max) {
            Ok(companion) => {
                self.budget.charge_for(
                    super::budget::Charge::Input,
                    u64_from_index(companion.bytes.len()),
                    "open companion file",
                )?;
                let bytes = self.arena.alloc(companion.bytes.into_boxed_slice());
                let space = self.allocate_space()?;
                Ok(CompanionLoad::Loaded {
                    id: companion.id,
                    view: View::over_space(bytes, space),
                })
            }
            Err(reason) => Ok(CompanionLoad::Unavailable(reason)),
        }
    }

    /// The identity of the file that `path` names, relative to the file that
    /// `anchor` identifies, without reading the file.
    pub fn locate_companion(
        &self,
        anchor: Option<&str>,
        path: &str,
    ) -> Result<String, CompanionError> {
        match self.companions {
            Some(companions) => companions.locate(anchor, path),
            None => {
                self.budget
                    .abandon_fork_if(ForkAccount::companions, "locate companion file");
                Err(no_source())
            }
        }
    }

    /// The identity of the decoded input itself, when the companion source knows it.
    #[must_use]
    pub fn root_companion_id(&self) -> Option<String> {
        self.companions.and_then(Companions::root_id)
    }
}

#[cfg(test)]
mod tests;
