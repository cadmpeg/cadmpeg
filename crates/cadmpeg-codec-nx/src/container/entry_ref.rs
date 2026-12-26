// SPDX-License-Identifier: Apache-2.0
//! A directory position retained with the immutable directory that bounds it.

use super::DirEntry;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EntryRef<'a> {
    entries: &'a [DirEntry],
    index: usize,
}

impl<'a> EntryRef<'a> {
    pub(crate) fn new(entries: &'a [DirEntry], index: usize) -> Option<Self> {
        entries.get(index)?;
        Some(Self { entries, index })
    }

    pub(crate) fn index(self) -> usize {
        self.index
    }
}

impl std::ops::Deref for EntryRef<'_> {
    type Target = DirEntry;

    fn deref(&self) -> &Self::Target {
        &self.entries[self.index]
    }
}
