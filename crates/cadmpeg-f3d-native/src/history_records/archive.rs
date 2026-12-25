// SPDX-License-Identifier: Apache-2.0
//! Historical ASM record archive and materialization cache limit.

use cadmpeg_asm::sab::Record;

pub const KEEP_MATERIALIZED_MAX_STATES: usize = 16;

pub struct HistoricalRecordArchive(pub Vec<Option<Record>>);

impl HistoricalRecordArchive {
    pub fn from_rows(rows: Vec<Record>) -> Self {
        Self(rows.into_iter().map(Some).collect())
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
