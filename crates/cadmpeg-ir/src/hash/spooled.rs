// SPDX-License-Identifier: Apache-2.0
//! A payload in a caller's spool, held with the digest of its bytes.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::io::Write;
use std::path::Path;
use std::sync::Arc;

use cadmpeg_core::decode::{Spool, SpoolStorage, StoredBytes};
use cadmpeg_core::digest_stream::Sha256Stream;
use sha2::Digest as _;

use super::digest::Sha256Digest;

/// Writes one payload to storage of a caller's [`Spool`] and computes its
/// SHA-256 on a thread of its own.
pub struct SpoolSink {
    storage: Box<dyn SpoolStorage>,
    sha: Sha256Stream,
}

impl SpoolSink {
    /// Opens storage of `spool` for one payload.
    #[must_use]
    pub fn new(spool: &dyn Spool) -> Self {
        Self {
            storage: spool.open(),
            sha: Sha256Stream::new(),
        }
    }

    /// Appends an immutable chunk without copying into the spool or hash
    /// worker queues.
    pub fn write_shared(&mut self, chunk: Arc<Vec<u8>>) {
        if chunk.is_empty() {
            return;
        }
        self.sha.update_shared(Arc::clone(&chunk));
        self.storage.append_shared(chunk);
    }

    /// Ends the payload.
    ///
    /// ```compile_fail,E0382
    /// use cadmpeg_ir::hash::spooled::SpoolSink;
    /// use std::io::Write;
    /// let mut sink = SpoolSink::new(&cadmpeg_core::decode::MemorySpool);
    /// let payload = sink.finish();
    /// sink.write_all(b"later").unwrap();
    /// ```
    #[must_use]
    pub fn finish(self) -> SpooledPayload {
        self.finish_with(b"").1
    }

    /// Appends `tail` and ends the payload. Returns the SHA-256 of the bytes
    /// before `tail` with it.
    pub(crate) fn finish_with(self, tail: &[u8]) -> (Sha256Digest, SpooledPayload) {
        let Self { mut storage, sha } = self;
        let mut sha = sha.finalize();
        let before = Sha256Digest::from_bytes(sha.clone().finalize().into());
        storage.append(tail);
        sha.update(tail);
        let payload = SpooledPayload {
            bytes: storage.finish(),
            sha256: Sha256Digest::from_bytes(sha.finalize().into()),
        };
        (before, payload)
    }
}

impl Write for SpoolSink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.sha.update(buf);
        self.storage.append(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A finished payload: its bytes in a caller's storage, and their SHA-256.
/// Only [`SpoolSink::finish`] makes one, and one use consumes it.
///
/// ```compile_fail,E0382
/// use cadmpeg_ir::hash::spooled::SpoolSink;
/// let payload = SpoolSink::new(&cadmpeg_core::decode::MemorySpool).finish();
/// payload.write_to(&mut Vec::new()).unwrap();
/// payload.write_to(&mut Vec::new()).unwrap();
/// ```
#[derive(Debug)]
pub struct SpooledPayload {
    bytes: Box<dyn StoredBytes>,
    sha256: Sha256Digest,
}

impl SpooledPayload {
    /// The SHA-256 of the payload.
    #[must_use]
    pub const fn sha256(&self) -> &Sha256Digest {
        &self.sha256
    }

    /// Moves the payload to the file `output`.
    ///
    /// # Errors
    ///
    /// [`StoredBytes::save`].
    pub fn save(self, output: &Path) -> std::io::Result<()> {
        self.bytes.save(output)
    }

    /// Copies the payload to `writer`.
    ///
    /// # Errors
    ///
    /// [`StoredBytes::write_to`].
    pub fn write_to(self, writer: &mut dyn Write) -> std::io::Result<()> {
        self.bytes.write_to(writer)
    }
}

#[cfg(test)]
mod tests {
    use super::SpoolSink;
    use crate::hash::digest::Sha256Digest;
    use cadmpeg_core::decode::MemorySpool;
    use std::io::Write as _;
    use std::sync::Arc;

    #[test]
    fn spool_sink_matches_contiguous_sha256_and_bytes() {
        let mut sink = SpoolSink::new(&MemorySpool);
        let mut expected = Vec::new();
        let head = b"HEADER\n";
        sink.write_all(head).unwrap();
        expected.extend_from_slice(head);
        let chunk_a = vec![b'A'; 5 << 20];
        let chunk_b = vec![b'B'; 4 << 20];
        expected.extend_from_slice(&chunk_a);
        expected.extend_from_slice(&chunk_b);
        sink.write_shared(Arc::new(chunk_a));
        sink.write_shared(Arc::new(chunk_b));
        let tail = b"END\n";
        sink.write_all(tail).unwrap();
        expected.extend_from_slice(tail);
        let payload = sink.finish();
        assert_eq!(payload.sha256(), &Sha256Digest::digest(&expected));
        let mut actual = Vec::new();
        payload.write_to(&mut actual).unwrap();
        assert_eq!(actual, expected);
    }
}
