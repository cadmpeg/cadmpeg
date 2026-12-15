// SPDX-License-Identifier: Apache-2.0
//! Historical ASM record archive and materialization cache limit.

use cadmpeg_asm::sab::Record;

/// Maximum delta-state count for which `AsmHistory` keeps materialized state
/// topologies cached across sequential oldest-first history passes.
pub(crate) const KEEP_MATERIALIZED_MAX_STATES: usize = 256;

pub(crate) struct HistoricalRecordArchive(pub(crate) Vec<Option<Record>>);

impl HistoricalRecordArchive {
    pub(crate) fn from_rows(rows: Vec<Record>) -> Self {
        Self(rows.into_iter().map(Some).collect())
    }
    pub(crate) fn get(&self, revision: i64) -> Option<&Record> {
        self.0.get(usize::try_from(revision).ok()?)?.as_ref()
    }

    pub(crate) fn take(&mut self, revision: i64) -> Option<Record> {
        let index = usize::try_from(revision).ok()?;
        self.0.get_mut(index)?.take()
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (i64, &Record)> {
        (0_i64..)
            .zip(&self.0)
            .filter_map(|(id, row)| Some((id, row.as_ref()?)))
    }

    #[cfg(test)]
    pub(crate) fn values(&self) -> impl Iterator<Item = &Record> {
        self.0.iter().flatten()
    }

    pub(crate) fn new() -> Self {
        Self(Vec::new())
    }

    pub(crate) fn insert(&mut self, id: i64, row: Record) {
        let Ok(index) = usize::try_from(id) else {
            return;
        };
        while self.0.len() <= index {
            self.0.push(None);
        }
        self.0[index] = Some(row);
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

#[cfg(test)]
impl<const N: usize> From<[(i64, Record); N]> for HistoricalRecordArchive {
    fn from(rows: [(i64, Record); N]) -> Self {
        rows.into_iter().collect()
    }
}
