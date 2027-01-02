// SPDX-License-Identifier: Apache-2.0
//! A SHA-256 of a long byte stream, compressed on a thread of its own while
//! the writer of the stream continues.
//!
//! On `wasm32` targets threads cannot start without atomics, so every byte is
//! hashed inline on the writing thread without spawning a worker or staging a
//! batch buffer.

use std::sync::Arc;

use sha2::Sha256;

/// The SHA-256 of the bytes given to [`Self::update`]. Past a few megabytes
/// the stream compresses them on a thread of its own, in order, on targets
/// that support threads; on `wasm32` targets every byte is hashed inline.
pub struct Sha256Stream {
    #[cfg(not(target_arch = "wasm32"))]
    inner: threaded::ThreadedStream,
    #[cfg(target_arch = "wasm32")]
    inner: inline::InlineStream,
}

impl Default for Sha256Stream {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha256Stream {
    /// A stream of no bytes.
    #[must_use]
    pub fn new() -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        let inner = threaded::ThreadedStream::new();
        #[cfg(target_arch = "wasm32")]
        let inner = inline::InlineStream::new();
        Self { inner }
    }

    /// Appends `bytes` to the stream.
    pub fn update(&mut self, bytes: &[u8]) {
        self.inner.update(bytes);
    }

    /// Appends a shared immutable buffer to the stream without copying it
    /// into the worker queue.
    pub fn update_shared(&mut self, chunk: Arc<Vec<u8>>) {
        self.inner.update_shared(chunk);
    }

    /// The SHA-256 state after every byte of the stream.
    #[must_use]
    pub fn finalize(self) -> Sha256 {
        self.inner.finalize()
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod threaded {
    use std::sync::mpsc::{sync_channel, SyncSender};
    use std::sync::{Arc, Mutex, PoisonError};
    use std::thread::JoinHandle;

    use sha2::{Digest as _, Sha256};

    const BATCH_BYTES: usize = 4 << 20;

    const INLINE_BYTES: usize = 8 << 20;

    const WAITING_BATCHES: usize = 3;

    pub(super) struct ThreadedStream {
        inline: Option<Sha256>,
        batch: Vec<u8>,
        compressed: usize,
        worker: Option<Worker>,
    }

    enum Batch {
        Owned(Vec<u8>),
        Shared(Arc<Vec<u8>>),
    }

    impl Batch {
        fn as_slice(&self) -> &[u8] {
            match self {
                Self::Owned(buf) => buf.as_slice(),
                Self::Shared(buf) => buf.as_slice(),
            }
        }
    }

    struct Worker {
        batches: SyncSender<Batch>,
        spare: Arc<Mutex<Vec<Vec<u8>>>>,
        thread: JoinHandle<Sha256>,
    }

    impl ThreadedStream {
        pub(super) fn new() -> Self {
            Self {
                inline: Some(Sha256::new()),
                batch: Vec::new(),
                compressed: 0,
                worker: None,
            }
        }

        pub(super) fn update(&mut self, mut bytes: &[u8]) {
            if self.batch.is_empty() && bytes.len() >= BATCH_BYTES {
                if self.worker.is_none() && self.compressed < INLINE_BYTES {
                    if let Some(sha) = &mut self.inline {
                        sha.update(bytes);
                    }
                    self.compressed += bytes.len();
                    return;
                }
                while bytes.len() >= BATCH_BYTES {
                    let (head, tail) = bytes.split_at(BATCH_BYTES);
                    self.send_direct(head);
                    bytes = tail;
                }
                if bytes.is_empty() {
                    return;
                }
            }
            while !bytes.is_empty() {
                if self.batch.capacity() == 0 {
                    // discarded-value: fallible pre-allocation hint; subsequent extend still works
                    let _ = self.batch.try_reserve_exact(BATCH_BYTES);
                }
                let take = bytes.len().min(BATCH_BYTES - self.batch.len());
                self.batch.extend_from_slice(&bytes[..take]);
                bytes = &bytes[take..];
                if self.batch.len() == BATCH_BYTES {
                    self.pass_batch();
                }
            }
        }

        pub(super) fn update_shared(&mut self, chunk: Arc<Vec<u8>>) {
            if chunk.is_empty() {
                return;
            }
            if !self.batch.is_empty() {
                self.pass_batch();
            }
            if self.worker.is_none() && self.compressed < INLINE_BYTES {
                if let Some(sha) = &mut self.inline {
                    sha.update(&*chunk);
                }
                self.compressed += chunk.len();
                return;
            }
            let worker = self.ensure_worker();
            drop(worker.batches.send(Batch::Shared(chunk)));
        }

        fn send_direct(&mut self, bytes: &[u8]) {
            let worker = self.ensure_worker();
            let mut buf = worker
                .spare
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pop()
                .unwrap_or_default();
            if let Some(need) = bytes.len().checked_sub(buf.capacity()) {
                if need > 0 {
                    // discarded-value: fallible pre-allocation hint; extend_from_slice handles growth
                    let _ = buf.try_reserve_exact(need);
                }
            }
            buf.extend_from_slice(bytes);
            drop(worker.batches.send(Batch::Owned(buf)));
        }

        fn ensure_worker(&mut self) -> &mut Worker {
            self.worker.get_or_insert_with(|| {
                let mut sha = self.inline.take().unwrap_or_default();
                let spare = Arc::new(Mutex::new(Vec::new()));
                let returned = Arc::clone(&spare);
                let (batches, received) = sync_channel::<Batch>(WAITING_BATCHES);
                let thread = std::thread::spawn(move || {
                    for batch in received {
                        sha.update(batch.as_slice());
                        if let Batch::Owned(mut buf) = batch {
                            buf.clear();
                            returned
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner)
                                .push(buf);
                        }
                    }
                    sha
                });
                Worker {
                    batches,
                    spare,
                    thread,
                }
            })
        }

        fn pass_batch(&mut self) {
            if self.worker.is_none() && self.compressed < INLINE_BYTES {
                if let Some(sha) = &mut self.inline {
                    sha.update(&self.batch);
                }
                self.compressed += self.batch.len();
                self.batch.clear();
                return;
            }
            self.ensure_worker();
            let next = self
                .worker
                .as_ref()
                .and_then(|w| w.spare.lock().unwrap_or_else(PoisonError::into_inner).pop())
                .unwrap_or_default();
            let full = std::mem::replace(&mut self.batch, next);
            if let Some(worker) = &self.worker {
                drop(worker.batches.send(Batch::Owned(full)));
            }
        }

        pub(super) fn finalize(mut self) -> Sha256 {
            match self.worker.take() {
                None => {
                    let mut sha = self.inline.take().unwrap_or_default();
                    sha.update(&self.batch);
                    sha
                }
                Some(worker) => {
                    drop(
                        worker
                            .batches
                            .send(Batch::Owned(std::mem::take(&mut self.batch))),
                    );
                    drop(worker.batches);
                    match worker.thread.join() {
                        Ok(sha) => sha,
                        Err(panic) => std::panic::resume_unwind(panic),
                    }
                }
            }
        }
    }
}

// Built natively only for its test so the wasm32 implementation is exercised
// under `cargo test` without needing a WebAssembly runner.
#[cfg(any(test, target_arch = "wasm32"))]
mod inline {
    use std::sync::Arc;

    use sha2::{Digest as _, Sha256};

    pub(super) struct InlineStream {
        sha: Sha256,
    }

    impl InlineStream {
        pub(super) fn new() -> Self {
            Self { sha: Sha256::new() }
        }

        pub(super) fn update(&mut self, bytes: &[u8]) {
            self.sha.update(bytes);
        }

        pub(super) fn update_shared(&mut self, chunk: Arc<Vec<u8>>) {
            match Arc::try_unwrap(chunk) {
                Ok(buf) => self.sha.update(buf.as_slice()),
                Err(shared) => self.sha.update(shared.as_slice()),
            }
        }

        pub(super) fn finalize(self) -> Sha256 {
            self.sha
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{inline, Sha256Stream};
    use sha2::{Digest as _, Sha256};

    fn pattern(len: usize) -> Vec<u8> {
        (0..len)
            .map(|at| u8::try_from((at * 31 + at / 997) % 251).expect("below 251"))
            .collect()
    }

    #[test]
    fn a_stream_digests_its_bytes_whatever_their_length_and_pieces() {
        for len in [0, 1, (1 << 20) - 1, 1 << 20, (9 << 20) + 17, 23 << 20] {
            let bytes = pattern(len);
            let mut stream = Sha256Stream::new();
            for piece in bytes.chunks(4093) {
                stream.update(piece);
            }
            assert_eq!(
                stream.finalize().finalize(),
                Sha256::digest(&bytes),
                "{len} bytes"
            );
        }
    }

    #[test]
    fn shared_and_owned_updates_match_single_digest() {
        let bytes = pattern(15 << 20);
        let mut stream = Sha256Stream::new();
        let mut at = 0usize;
        let mut step = 0usize;
        while at < bytes.len() {
            let take = bytes.len().saturating_sub(at).min(512 * 1024 + 17);
            let slice = &bytes[at..at + take];
            if step.is_multiple_of(2) {
                stream.update_shared(Arc::new(slice.to_vec()));
            } else {
                stream.update(slice);
            }
            at += take;
            step += 1;
        }
        assert_eq!(stream.finalize().finalize(), Sha256::digest(&bytes));
    }

    #[test]
    fn inline_stream_digests_past_threaded_threshold_without_spawning() {
        let bytes = pattern(15 << 20);
        let mut stream = inline::InlineStream::new();
        let mut at = 0usize;
        let mut step = 0usize;
        while at < bytes.len() {
            let take = bytes.len().saturating_sub(at).min(512 * 1024 + 17);
            let slice = &bytes[at..at + take];
            if step.is_multiple_of(2) {
                stream.update_shared(Arc::new(slice.to_vec()));
            } else {
                stream.update(slice);
            }
            at += take;
            step += 1;
        }
        assert_eq!(stream.finalize().finalize(), Sha256::digest(&bytes));
    }
}
