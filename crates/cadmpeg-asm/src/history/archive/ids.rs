// SPDX-License-Identifier: Apache-2.0
//! Opaque archive-scoped identities: archive keys, revision ordinals, entity
//! slots, and validated revision batches.
#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

/// Stable logical identity of one history stream, preserved across eviction
/// and rebuild of its [`super::RawSabArchive`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ArchiveKey(u64);

impl ArchiveKey {
    /// The key a caller assigns to one history stream.
    #[must_use]
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }

    /// The caller-assigned value of the key.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Opaque dense revision ordinal inside one [`super::RawSabArchive`].
///
/// The inner field is private and no public constructor exists: only
/// validated archive methods mint revision ordinals.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RevisionId(u32);

impl RevisionId {
    pub(super) const fn from_index(index: u32) -> Self {
        Self(index)
    }

    pub(super) fn index(self) -> usize {
        cadmpeg_core::decode::index_from_u32(self.0)
    }

    /// The stream's revision identifier: active records are `0..active_count`
    /// and archived snapshot records follow in stream order.
    #[must_use]
    pub fn raw(self) -> i64 {
        i64::from(self.0)
    }
}

/// Checked archive-scoped revision handle that every public single-record
/// materialization API takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ArchiveRecordKey {
    pub(super) archive: ArchiveKey,
    pub(super) revision: RevisionId,
}

impl ArchiveRecordKey {
    /// The archive the key belongs to.
    #[must_use]
    pub const fn archive(self) -> ArchiveKey {
        self.archive
    }

    /// The revision the key names.
    #[must_use]
    pub const fn revision(self) -> RevisionId {
        self.revision
    }
}

/// Validated ASM active entity slot that revision resolution assigns. The
/// value is non-negative and never confused with a [`RevisionId`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SlotId(i64);

impl SlotId {
    pub(super) const ZERO: Self = Self(0);

    pub(in crate::history) fn new(slot: i64) -> Option<Self> {
        (slot >= 0).then_some(Self(slot))
    }

    /// The slot as the stream's entity reference.
    #[must_use]
    pub const fn get(self) -> i64 {
        self.0
    }

    /// The slot as a `RecordTable` index.
    #[must_use]
    pub fn index(self) -> Option<usize> {
        usize::try_from(self.0).ok()
    }
}

/// Opaque archive-scoped cache key that only [`super::ArchiveLease`] and
/// [`super::BoundRevisions`] mint, when they materialize a verified record.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ArchiveRecordId {
    pub(super) archive: ArchiveKey,
    pub(super) revision: RevisionId,
}

impl ArchiveRecordId {
    /// The archive of the materialized record.
    #[must_use]
    pub const fn archive(self) -> ArchiveKey {
        self.archive
    }

    /// The revision of the materialized record.
    #[must_use]
    pub const fn revision(self) -> RevisionId {
        self.revision
    }

    /// The checked handle that names the same revision.
    #[must_use]
    pub const fn record_key(self) -> ArchiveRecordKey {
        ArchiveRecordKey {
            archive: self.archive,
            revision: self.revision,
        }
    }
}

/// Opaque archive-owned batch of validated revisions, minted only by
/// [`super::RawSabArchive::validate_batch`].
///
/// The private archive and revision fields make handing the revisions of one
/// archive to another archive unrepresentable: binding a batch checks its
/// archive, and materialization addresses records by batch position only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchiveRevisions {
    pub(super) archive: ArchiveKey,
    pub(super) ids: Box<[RevisionId]>,
}

impl ArchiveRevisions {
    /// The archive whose revisions the batch holds.
    #[must_use]
    pub const fn archive(&self) -> ArchiveKey {
        self.archive
    }

    /// Number of revisions in the batch.
    #[must_use]
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    /// Whether the batch holds no revision.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// The checked handle of the revision at batch position `pos`.
    #[must_use]
    pub fn key_at(&self, pos: usize) -> Option<ArchiveRecordKey> {
        self.ids.get(pos).map(|&revision| ArchiveRecordKey {
            archive: self.archive,
            revision,
        })
    }

    /// Storage the batch holds, in bytes.
    #[must_use]
    pub fn resident_bytes(&self) -> u64 {
        cadmpeg_core::decode::u64_from_index(std::mem::size_of_val(&*self.ids))
    }
}
