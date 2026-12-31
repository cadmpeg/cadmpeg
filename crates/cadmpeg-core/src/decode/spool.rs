// SPDX-License-Identifier: Apache-2.0
//! The caller's storage for the payload that a decode or an export renders.

use std::fmt::Debug;
use std::io::{self, Write};
use std::path::Path;
use std::sync::Arc;

use super::context::DecodeContext;
use super::fork::ForkAccount;

/// The caller's storage for rendered payloads. A decode renders the canonical
/// JSON of the document it returns there, so that a caller who writes that
/// document writes the bytes of the decode's rendering and does not render it
/// again.
pub trait Spool: Debug {
    /// Opens empty storage for one rendering. Storage dropped before
    /// [`SpoolStorage::finish`] discards its bytes.
    fn open(&self) -> Box<dyn SpoolStorage>;
}

/// The storage of one rendering while it is written.
///
/// The storage keeps its own write failure, which [`StoredBytes`] reports
/// where the bytes are used.
pub trait SpoolStorage: Debug {
    /// Appends `bytes` to the rendering.
    fn append(&mut self, bytes: &[u8]);

    /// Appends a shared immutable chunk without copying when supported.
    fn append_shared(&mut self, chunk: Arc<Vec<u8>>) {
        self.append(&chunk);
    }

    /// Ends the rendering.
    fn finish(self: Box<Self>) -> Box<dyn StoredBytes>;
}

/// The bytes of a finished rendering, which one use consumes.
pub trait StoredBytes: Debug + Send + Sync {
    /// Moves the bytes to the file `output`.
    ///
    /// # Errors
    ///
    /// The storage failed while the bytes were written, or the move failed.
    fn save(self: Box<Self>, output: &Path) -> io::Result<()>;

    /// Copies the bytes to `writer`.
    ///
    /// # Errors
    ///
    /// The storage failed while the bytes were written, or the copy failed.
    fn write_to(self: Box<Self>, writer: &mut dyn Write) -> io::Result<()>;
}

/// A [`Spool`] that holds each rendering in memory.
#[derive(Debug, Clone, Copy, Default)]
pub struct MemorySpool;

impl Spool for MemorySpool {
    fn open(&self) -> Box<dyn SpoolStorage> {
        Box::<Vec<u8>>::default()
    }
}

impl SpoolStorage for Vec<u8> {
    fn append(&mut self, bytes: &[u8]) {
        self.extend_from_slice(bytes);
    }

    fn finish(self: Box<Self>) -> Box<dyn StoredBytes> {
        self
    }
}

impl StoredBytes for Vec<u8> {
    fn save(self: Box<Self>, output: &Path) -> io::Result<()> {
        std::fs::write(output, *self)
    }

    fn write_to(self: Box<Self>, writer: &mut dyn Write) -> io::Result<()> {
        writer.write_all(&self)
    }
}

impl<'a> DecodeContext<'a> {
    /// Attaches the spool that stores the canonical JSON of the decoded
    /// document.
    #[must_use]
    pub fn with_spool(mut self, spool: &'a dyn Spool) -> Self {
        self.spool = Some(spool);
        self
    }

    /// The spool that stores the canonical JSON of the decoded document.
    #[must_use]
    pub fn spool(&self) -> Option<&'a dyn Spool> {
        if self.spool.is_none() {
            self.budget
                .abandon_fork_if(ForkAccount::spool, "spool decoded document");
        }
        self.spool
    }
}
