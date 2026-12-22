// SPDX-License-Identifier: Apache-2.0
//! The caller's destination for the canonical JSON of a decoded document.

use std::fmt::Debug;
use std::sync::Arc;

use super::context::DecodeContext;
use super::fork::ForkAccount;

/// A destination that receives the canonical JSON a decode renders of the
/// document it returns, so that a caller who writes that document writes
/// the bytes of the decode's rendering and does not render it again.
///
/// The spool keeps its own write failures: its owner reports them where it
/// writes the spooled bytes to their destination.
pub trait Spool: Debug {
    /// Discards the bytes of an earlier rendering.
    fn restart(&self);

    /// Appends `bytes` to the rendering.
    fn append(&self, bytes: &[u8]);

    /// Appends a shared immutable chunk without copying when supported.
    fn append_shared(&self, chunk: Arc<Vec<u8>>) {
        self.append(&chunk);
    }
}

impl<'a> DecodeContext<'a> {
    /// Attaches the spool that receives the canonical JSON of the decoded
    /// document.
    #[must_use]
    pub fn with_spool(mut self, spool: &'a dyn Spool) -> Self {
        self.spool = Some(spool);
        self
    }

    /// The spool that receives the canonical JSON of the decoded document.
    #[must_use]
    pub fn spool(&self) -> Option<&'a dyn Spool> {
        if self.spool.is_none() {
            self.budget
                .abandon_fork_if(ForkAccount::spool, "spool decoded document");
        }
        self.spool
    }
}
