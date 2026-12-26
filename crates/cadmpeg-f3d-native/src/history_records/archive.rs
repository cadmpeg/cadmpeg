// SPDX-License-Identifier: Apache-2.0
//! Historical ASM record archive and materialization cache limit.

use cadmpeg_asm::history::{
    ArchiveKey, ArchiveLease, ExecutionAuthority, MaterializeError, MemoryLedger, RawSabArchive,
};
use cadmpeg_asm::kernel_header::RefWidth;
use cadmpeg_asm::sab::Record;

pub const KEEP_MATERIALIZED_MAX_STATES: usize = 16;

/// Compact (~48 B) metadata receipt retained when an inactive
/// [`RawSabArchive`] is evicted from a Tier-2 archive pool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EvictedArchiveReceipt {
    pub key: ArchiveKey,
    pub width: RefWidth,
    pub byte_len: u64,
    pub active_count: usize,
    pub revision_count: usize,
    pub save_format_version: Option<i64>,
}

impl EvictedArchiveReceipt {
    #[must_use]
    pub fn from_archive(archive: &RawSabArchive) -> Self {
        Self {
            key: archive.key(),
            width: archive.width(),
            byte_len: archive.byte_len(),
            active_count: archive.active_count(),
            revision_count: archive.revision_count(),
            save_format_version: archive.save_format_version(),
        }
    }
}

pub struct HistoricalRecordArchive(pub Vec<Option<Record>>);

impl HistoricalRecordArchive {
    pub fn from_rows(rows: Vec<Record>) -> Self {
        Self(rows.into_iter().map(Some).collect())
    }

    /// Materialize every revision of a leased [`RawSabArchive`] into a legacy
    /// `HistoricalRecordArchive` under `ledger` and `authority`.
    pub fn from_lease(
        lease: &ArchiveLease<'_>,
        ledger: &MemoryLedger,
        authority: ExecutionAuthority,
    ) -> Result<Self, MaterializeError> {
        let count = lease.archive().revision_count();
        let rows = (0..count)
            .map(|index| {
                let revision =
                    i64::try_from(index).map_err(|_| MaterializeError::UnknownRevision)?;
                let key = lease
                    .archive()
                    .record_key(revision)
                    .ok_or(MaterializeError::UnknownRevision)?;
                let materialized = lease.materialize_as(key, ledger, authority)?;
                Ok(Some(materialized.into_untracked_record()))
            })
            .collect::<Result<Vec<_>, MaterializeError>>()?;
        Ok(Self(rows))
    }
    pub fn get(&self, revision: i64) -> Option<&Record> {
        self.0.get(usize::try_from(revision).ok()?)?.as_ref()
    }

    pub fn iter(&self) -> impl Iterator<Item = (i64, &Record)> {
        (0_i64..)
            .zip(&self.0)
            .filter_map(|(id, row)| Some((id, row.as_ref()?)))
    }

    pub fn values(&self) -> impl Iterator<Item = &Record> {
        self.0.iter().flatten()
    }

    pub fn new() -> Self {
        Self(Vec::new())
    }

    pub fn insert(&mut self, id: i64, row: Record) {
        let Ok(index) = usize::try_from(id) else {
            return;
        };
        while self.0.len() <= index {
            self.0.push(None);
        }
        self.0[index] = Some(row);
    }
}

impl Default for HistoricalRecordArchive {
    fn default() -> Self {
        Self::new()
    }
}

impl FromIterator<(i64, Record)> for HistoricalRecordArchive {
    fn from_iter<T: IntoIterator<Item = (i64, Record)>>(iter: T) -> Self {
        let mut archive = Self::new();
        for (id, row) in iter {
            archive.insert(id, row);
        }
        archive
    }
}

impl<const N: usize> From<[(i64, Record); N]> for HistoricalRecordArchive {
    fn from(rows: [(i64, Record); N]) -> Self {
        rows.into_iter().collect()
    }
}
