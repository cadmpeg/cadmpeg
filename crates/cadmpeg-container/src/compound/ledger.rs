// SPDX-License-Identifier: Apache-2.0
//! What a decoder made of each stream of a compound file.

use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::unknown::part::outcome::PartOutcome;
use cadmpeg_ir::unknown::part::{ArenaClass, Cause, GivenUpPart, Part};
use cadmpeg_ir::StreamName;

use super::{CompoundEntry, CompoundSnapshot, CompoundStreamEntry, CompoundStreamId};

/// The part that the stream `entry` of the format `codec` is, as the digest of
/// the bytes that it is given. `namespace` starts its stream name.
pub fn stream_part<'a>(
    codec: &'static str,
    namespace: StreamName,
    entry: &CompoundStreamEntry,
    bytes: &'a [u8],
) -> Part<'a> {
    Part::at(codec, "stream", 0, bytes, [ArenaClass::Model])
        .named(entry.path())
        .in_stream(namespace.with_suffix(entry.path()))
        .digest_only()
}

/// The outcome of each stream of a compound file, by directory entry, and the
/// outcomes of the parts that a stream frames.
///
/// Each method takes `part`, which names a stream as a part of its format that
/// holds the bytes it is given. A stream that opens hands its bytes to `part`,
/// and `part` decides whether the document keeps them or their digest. For a
/// stream that does not open, the ledger states the digest of the bytes that
/// its sector chain reaches.
#[derive(Debug, Default)]
pub struct StreamLedger<'a> {
    streams: BTreeMap<CompoundStreamId, PartOutcome<'a>>,
    framed: Vec<PartOutcome<'a>>,
}

impl<'a> StreamLedger<'a> {
    /// Opens the stream `entry` and reads it with `read`.
    ///
    /// The inner error gives up the stream alone. It states a resource limit
    /// as [`CodecError::NotImplemented`], because
    /// [`CodecError::ResourceLimit`] ends a session.
    ///
    /// # Errors
    ///
    /// An error that ends the session.
    pub fn read<T>(
        &mut self,
        ctx: &DecodeContext<'a>,
        snapshot: &CompoundSnapshot<'a>,
        entry: &CompoundStreamEntry,
        part: impl FnOnce(&'a [u8]) -> Part<'a>,
        read: impl FnOnce(View<'a>) -> Result<T, CodecError>,
    ) -> Result<Result<T, CodecError>, CodecError> {
        let (outcome, result) = match ctx.run_part(|| snapshot.open_part(ctx, entry))? {
            Ok(view) => {
                let result = ctx.run_part(|| read(view))?;
                let part = part(view.window());
                let outcome = match &result {
                    Ok(_) => PartOutcome::admitted(part),
                    Err(error @ CodecError::ResourceLimit(_)) => {
                        PartOutcome::refused(part.digest_only(), Cause::Undecoded, error)
                    }
                    Err(error) => PartOutcome::refused(part, Cause::Unreadable, error),
                };
                (outcome, result)
            }
            Err(error) => (unopened(snapshot, entry, part, &error)?, Err(error)),
        };
        self.streams.insert(entry.id(), outcome);
        Ok(result.map_err(|error| match error {
            CodecError::ResourceLimit(_) => CodecError::NotImplemented(error.to_string()),
            error => error,
        }))
    }

    /// Lists the stream `entry`, which no reader opens. `unread` gives up a
    /// stream that opens and that the decoder cannot use.
    ///
    /// # Errors
    ///
    /// An `entry` of another snapshot.
    pub fn inventory(
        &mut self,
        snapshot: &CompoundSnapshot<'a>,
        entry: &CompoundStreamEntry,
        part: impl FnOnce(&'a [u8]) -> Part<'a>,
        unread: Option<&CodecError>,
    ) -> Result<(), CodecError> {
        let outcome = match (snapshot.validate_stream(entry), unread) {
            (Ok(()), None) => PartOutcome::inventory(part(&[])),
            (Ok(()), Some(error)) => {
                PartOutcome::refused(stored(snapshot, entry, part)?, Cause::Unreadable, error)
            }
            (Err(error), _) => unopened(snapshot, entry, part, &error)?,
        };
        self.streams.insert(entry.id(), outcome);
        Ok(())
    }

    /// Lists every stream of `snapshot` that has no outcome yet.
    ///
    /// # Errors
    ///
    /// See [`StreamLedger::inventory`].
    pub fn inventory_rest(
        &mut self,
        snapshot: &CompoundSnapshot<'a>,
        part: impl Fn(&CompoundStreamEntry, &'a [u8]) -> Part<'a>,
    ) -> Result<(), CodecError> {
        for entry in snapshot.entries() {
            if let CompoundEntry::Stream(entry) = entry {
                if !self.has_outcome(entry.id()) {
                    self.inventory(snapshot, entry, |bytes| part(entry, bytes), None)?;
                }
            }
        }
        Ok(())
    }

    /// Lists every stream of `snapshot` whose sector chain does not read, each
    /// as its [`stream_part`].
    ///
    /// # Errors
    ///
    /// See [`StreamLedger::inventory`].
    pub fn inventory_damaged(
        &mut self,
        snapshot: &CompoundSnapshot<'a>,
        codec: &'static str,
        namespace: &StreamName,
    ) -> Result<(), CodecError> {
        for entry in snapshot.entries() {
            if let CompoundEntry::Stream(entry) = entry {
                if entry.chain_error().is_some() {
                    let part = |bytes| stream_part(codec, namespace.clone(), entry, bytes);
                    self.inventory(snapshot, entry, part, None)?;
                }
            }
        }
        Ok(())
    }

    /// Adds the outcomes of parts that a stream frames.
    pub fn add(&mut self, outcomes: impl IntoIterator<Item = PartOutcome<'a>>) {
        self.framed.extend(outcomes);
    }

    /// Whether the stream `id` was read or listed.
    #[must_use]
    pub fn has_outcome(&self, id: CompoundStreamId) -> bool {
        self.streams.contains_key(&id)
    }

    /// Why the stream `id` is given up.
    #[must_use]
    pub fn failure(&self, id: CompoundStreamId) -> Option<(Cause, &str)> {
        self.streams.get(&id)?.failure()
    }

    /// The streams whose sector chain does not read. Their give-ups state the
    /// deviation that the snapshot reports for the same chain.
    pub fn damaged(&self) -> impl Iterator<Item = CompoundStreamId> + '_ {
        self.streams
            .iter()
            .filter(|(_, outcome)| outcome.framing_failed())
            .map(|(id, _)| *id)
    }

    /// The parts given up: the streams, then the parts that they frame.
    ///
    /// # Errors
    ///
    /// See [`PartOutcome::give_up`].
    pub fn give_ups(
        &self,
        ctx: &DecodeContext<'_>,
        inspect: bool,
    ) -> Result<Vec<GivenUpPart>, CodecError> {
        let mut parts = Vec::new();
        for outcome in self.streams.values().chain(&self.framed) {
            parts.extend(outcome.give_up(ctx, inspect)?);
        }
        Ok(parts)
    }
}

/// The text that names the streams of `snapshot` that are not `read`, if there
/// is one.
pub fn undecoded_streams(
    snapshot: &CompoundSnapshot<'_>,
    read: impl Fn(&CompoundStreamEntry) -> bool,
) -> Option<String> {
    let names: Vec<_> = snapshot
        .entries()
        .iter()
        .filter_map(|entry| match entry {
            CompoundEntry::Stream(stream) if !read(stream) => Some(stream.path()),
            _ => None,
        })
        .collect();
    (!names.is_empty()).then(|| format!("streams without a decoder: {}", names.join(", ")))
}

/// The outcome of the stream `entry`, which `error` keeps closed.
///
/// # Errors
///
/// An `entry` of another snapshot.
pub fn unopened<'a>(
    snapshot: &CompoundSnapshot<'a>,
    entry: &CompoundStreamEntry,
    part: impl FnOnce(&'a [u8]) -> Part<'a>,
    error: &CodecError,
) -> Result<PartOutcome<'a>, CodecError> {
    let part = stored(snapshot, entry, part)?;
    Ok(match Cause::Unreadable.of(error) {
        Cause::Unreadable => PartOutcome::damaged(part, error),
        Cause::Undecoded => PartOutcome::refused(part, Cause::Undecoded, error),
    })
}

fn stored<'a>(
    snapshot: &CompoundSnapshot<'a>,
    entry: &CompoundStreamEntry,
    part: impl FnOnce(&'a [u8]) -> Part<'a>,
) -> Result<Part<'a>, CodecError> {
    Ok(part(&[]).digest_chunks(snapshot.stream_chunks(entry)?.map(View::window)))
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{ArenaClass, DecodeArena, DecodeContext, DecodePolicy, ExpandSpec};
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::hash::sha256_hex;
    use cadmpeg_ir::unknown::part::{Cause, Part};
    use cadmpeg_test_support::bytes::put_u32;
    use cadmpeg_test_support::compound::compound_fixture;

    use super::StreamLedger;
    use crate::compound::{CompoundSnapshot, CompoundStreamEntry};

    const SECTOR: usize = 512;

    fn part(bytes: &[u8]) -> Part<'_> {
        Part::at("test", "stream", 0, bytes, [ArenaClass::Model])
    }

    fn with_payload(
        file: &[u8],
        test: impl for<'a> FnOnce(&DecodeContext<'a>, &CompoundSnapshot<'a>, &CompoundStreamEntry),
    ) {
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::default();
        policy.limits.max_decompressed_bytes_per_expand = 2;
        let (ctx, root) = DecodeContext::from_root_bytes(file, &arena, &policy)
            .expect("the file fits the decode policy");
        let snapshot = CompoundSnapshot::new(&ctx, root).expect("the snapshot builds");
        let entry = snapshot.stream("Payload").expect("the stream is listed");
        test(&ctx, &snapshot, entry);
    }

    #[test]
    fn a_stream_that_its_reader_refuses_keeps_the_bytes_that_its_part_keeps() {
        let bytes = [0x5a; 8 * SECTOR];
        for keeps in [true, false] {
            with_payload(&compound_fixture(), |ctx, snapshot, entry| {
                let mut ledger = StreamLedger::default();
                let read = ledger
                    .read(
                        ctx,
                        snapshot,
                        entry,
                        |bytes| {
                            if keeps {
                                part(bytes)
                            } else {
                                part(bytes).digest_only()
                            }
                        },
                        |_| Err::<(), _>(CodecError::malformed("no header")),
                    )
                    .expect("the session goes on");
                assert!(matches!(read, Err(CodecError::Malformed(_))));
                assert_eq!(
                    ledger.failure(entry.id()),
                    Some((Cause::Unreadable, "no header"))
                );
                assert_eq!(ledger.damaged().count(), 0);
                let given_up = ledger.give_ups(ctx, false).expect("the give-up fits");
                let [given_up] = given_up.as_slice() else {
                    panic!("one given-up stream: {given_up:?}");
                };
                assert_eq!(given_up.retained().data(), keeps.then_some(&bytes[..]));
                assert_eq!(given_up.retained().sha256(), sha256_hex(&bytes));
            });
        }
    }

    #[test]
    fn a_broken_stream_states_the_digest_of_the_sectors_its_chain_reaches() {
        let mut file = compound_fixture();
        put_u32(&mut file, 10 * SECTOR + 3 * 4, 2);
        with_payload(&file, |ctx, snapshot, entry| {
            let mut read = StreamLedger::default();
            assert!(read
                .read(ctx, snapshot, entry, part, |_| Ok(()))
                .expect("the session goes on")
                .is_err());
            let mut listed = StreamLedger::default();
            listed
                .inventory_rest(snapshot, |_, bytes| part(bytes))
                .expect("the entry belongs to the snapshot");
            for ledger in [read, listed] {
                assert_eq!(ledger.damaged().collect::<Vec<_>>(), [entry.id()]);
                let given_up = ledger.give_ups(ctx, false).expect("the give-up fits");
                let [given_up] = given_up.as_slice() else {
                    panic!("one given-up stream: {given_up:?}");
                };
                assert_eq!(given_up.retained().data(), None);
                assert_eq!(
                    given_up.retained().sha256(),
                    sha256_hex(&[0x5a; 3 * SECTOR])
                );
            }
        });
    }

    #[test]
    fn a_limit_that_refuses_a_stream_costs_that_stream_and_not_its_bytes() {
        with_payload(&compound_fixture(), |ctx, snapshot, entry| {
            let mut ledger = StreamLedger::default();
            let read = ledger
                .read(ctx, snapshot, entry, part, |_| {
                    ctx.begin_expand(ExpandSpec::Exact(3)).map(drop)
                })
                .expect("the session goes on");
            assert!(matches!(read, Err(CodecError::NotImplemented(_))));
            let failure = ledger.failure(entry.id());
            assert!(
                matches!(failure, Some((Cause::Undecoded, _))),
                "{failure:?}"
            );
            let given_up = ledger.give_ups(ctx, false).expect("the give-up fits");
            assert_eq!(given_up.len(), 1);
            assert_eq!(given_up[0].retained().data(), None);
        });
    }
}
