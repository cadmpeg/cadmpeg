// SPDX-License-Identifier: Apache-2.0
//! Where the central directory of a ZIP is.
//!
//! The readers of a ZIP differ in what a read costs, so each gives its own
//! [`ZipBytes`]. All offsets are from the start of that source.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::u64_from_index;

use super::records::{directory_signature_len, EndRecord, Zip64End, Zip64Locator};
use crate::layout::{digital_signature, end_record, zip64_end, zip64_locator};

/// The most bytes from the start of a ZIP64 locator to the end of the ZIP.
pub(crate) const FOOTER_WINDOW: usize = zip64_locator::LEN + end_record::LEN + 65_535;

/// The bytes of a ZIP, read at an offset under the budget of the reader.
pub(crate) trait ZipBytes {
    /// Why a read fails.
    type Error;

    /// The `length` bytes at `start`, which are inside the source.
    fn read(&mut self, start: u64, length: usize) -> Result<Cow<'_, [u8]>, Self::Error>;
}

/// The bytes at `start` of a ZIP in memory.
pub(crate) fn bytes_at(bytes: &[u8], start: u64) -> &[u8] {
    usize::try_from(start)
        .ok()
        .and_then(|start| bytes.get(start..))
        .unwrap_or_default()
}

/// The last bytes of a ZIP in memory that can hold its end records, and their
/// offset.
pub(crate) fn footer(bytes: &[u8]) -> (u64, &[u8]) {
    let start = bytes.len() - bytes.len().min(FOOTER_WINDOW);
    (
        u64_from_index(start),
        bytes.get(start..).unwrap_or_default(),
    )
}

/// An end record whose comment ends the ZIP, with the ZIP64 locator before it.
#[derive(Debug)]
pub(crate) struct Candidate {
    /// Offset of the end record.
    pub(crate) end: u64,
    record: EndRecord,
    locator: Option<Zip64Locator>,
}

/// The directory that a candidate declares.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DirectoryClaim {
    pub(crate) entries: u64,
    pub(crate) size: u64,
    /// Position of the directory, from the start of the archive.
    pub(crate) position: u64,
    /// Offset of the first end record after the directory.
    pub(crate) end: u64,
    /// Whether each record states that one disk holds the whole directory.
    pub(crate) on_one_disk: bool,
}

impl Candidate {
    /// Offset of the ZIP64 locator before the end record.
    pub(crate) fn locator(&self) -> Option<u64> {
        self.locator
            .is_some()
            .then_some(self.end - u64_from_index(zip64_locator::LEN))
    }

    /// The stated directory: that of the ZIP64 record where a locator stands
    /// before the end record. `None` when that record is absent.
    pub(crate) fn claim<S: ZipBytes>(
        &self,
        source: &mut S,
        records: &mut Zip64Records,
    ) -> Result<Option<DirectoryClaim>, S::Error> {
        let record = &self.record;
        let on_first_disk = record.disk == 0 && record.directory_disk == 0;
        let (Some(at), Some(locator)) = (self.locator(), self.locator) else {
            return Ok(Some(DirectoryClaim {
                entries: u64::from(record.entries),
                size: u64::from(record.directory_size),
                position: u64::from(record.directory_position),
                end: self.end,
                on_one_disk: on_first_disk && record.disk_entries == record.entries,
            }));
        };
        let Some(end) = records.find(source, at, locator.record_position)? else {
            return Ok(None);
        };
        let wide = Zip64End::read(&source.read(end, zip64_end::LEN)?);
        Ok(wide.map(|wide| DirectoryClaim {
            entries: wide.entries,
            size: wide.directory_size,
            position: wide.directory_position,
            end,
            on_one_disk: on_first_disk
                && locator.record_disk == 0
                && locator.disks == 1
                && wide.disk == 0
                && wide.directory_disk == 0
                && wide.disk_entries == wide.entries,
        }))
    }
}

/// The candidates in `tail`, the last bytes of a ZIP from offset `start`, last
/// first, and the search for their ZIP64 records.
pub(crate) fn candidates(tail: &[u8], start: u64) -> (Vec<Candidate>, Zip64Records) {
    let candidates = tail
        .windows(4)
        .enumerate()
        .rev()
        .filter(|(_, signature)| *signature == b"PK\x05\x06")
        .filter_map(|(offset, _)| {
            let bytes = tail.get(offset..)?;
            let record = EndRecord::read(bytes).filter(|record| record.len() == bytes.len())?;
            let locator = offset
                .checked_sub(zip64_locator::LEN)
                .and_then(|at| tail.get(at..offset))
                .and_then(Zip64Locator::read);
            Some(Candidate {
                end: start + u64_from_index(offset),
                record,
                locator,
            })
        })
        .collect::<Vec<_>>();
    let records = Zip64Records::new(candidates.iter().filter_map(Candidate::locator).collect());
    (candidates, records)
}

/// What the candidates of one ZIP give.
pub(crate) enum Sole<T, E> {
    /// One candidate declares a directory.
    One(T),
    /// No candidate does, for the reason of the first one, if there is one.
    Absent(Option<E>),
    /// More than one candidate does.
    Ambiguous,
}

/// The directory of the one candidate that `read` admits. The outer error of
/// `read` ends the search, and the inner one refuses that candidate.
pub(crate) fn sole<T, E>(
    candidates: &[Candidate],
    mut read: impl FnMut(&Candidate) -> Result<Result<T, E>, E>,
) -> Result<Sole<T, E>, E> {
    let mut admitted = None;
    let mut refusal = None;
    for candidate in candidates {
        match read(candidate)? {
            Ok(_) if admitted.is_some() => return Ok(Sole::Ambiguous),
            Ok(directory) => admitted = Some(directory),
            Err(error) => {
                refusal.get_or_insert(error);
            }
        }
    }
    Ok(match admitted {
        Some(directory) => Sole::One(directory),
        None => Sole::Absent(refusal),
    })
}

/// The start and the end of the entries of each directory of `size` bytes that
/// a signature, which `size` leaves out, separates from `end`. Last first.
pub(crate) fn before_signature<S: ZipBytes>(
    source: &mut S,
    size: u64,
    end: u64,
) -> Result<Vec<(u64, u64)>, S::Error> {
    const WINDOW: usize = digital_signature::LEN + 65_535;
    let length = usize::try_from(end).map_or(WINDOW, |end| end.min(WINDOW));
    let window_start = end - u64_from_index(length);
    let window = source.read(window_start, length)?;
    Ok(window
        .windows(4)
        .enumerate()
        .rev()
        .filter(|(offset, signature)| {
            *signature == b"PK\x05\x05"
                && window
                    .get(*offset..)
                    .is_some_and(|bytes| directory_signature_len(bytes) == Some(bytes.len()))
        })
        .filter_map(|(offset, _)| {
            let entries_end = window_start + u64_from_index(offset);
            Some((entries_end.checked_sub(size)?, entries_end))
        })
        .collect())
}

/// The ZIP64 end records that end at the locator of a candidate end record.
///
/// Every candidate locator lies in the footer window, so all of them are
/// known before the first lookup. Embedded archives can displace the
/// locator's relative offset; one backward scan of the source, resumed by
/// each lookup that needs it, proves the declared record boundary for every
/// candidate.
pub(crate) struct Zip64Records {
    locators: HashSet<u64>,
    found: HashMap<u64, u64>,
    scan_end: Option<u64>,
}

impl Zip64Records {
    pub(super) fn new(locators: HashSet<u64>) -> Self {
        Self {
            scan_end: locators.iter().max().copied(),
            locators,
            found: HashMap::new(),
        }
    }

    /// The record that ends at the locator at `end`: the one at `hint` when
    /// it declares that end, else the last record before `end` that does.
    pub(super) fn find<S: ZipBytes>(
        &mut self,
        source: &mut S,
        end: u64,
        hint: u64,
    ) -> Result<Option<u64>, S::Error> {
        if hint
            .checked_add(u64_from_index(zip64_end::LEN))
            .is_some_and(|offset| offset <= end)
            && stated_end(&source.read(hint, zip64_end::LEN)?, hint) == Some(end)
        {
            return Ok(Some(hint));
        }
        while !self.found.contains_key(&end) {
            let Some(scan_end) = self.scan_end else {
                break;
            };
            self.scan_window(source, scan_end)?;
        }
        Ok(self.found.get(&end).copied())
    }

    /// Scan the window ending at `scan_end` backwards, keeping the last
    /// record before each candidate locator that declares it as its end.
    fn scan_window<S: ZipBytes>(&mut self, source: &mut S, scan_end: u64) -> Result<(), S::Error> {
        let length =
            usize::try_from(scan_end).map_or(FOOTER_WINDOW, |scan_end| scan_end.min(FOOTER_WINDOW));
        let start = scan_end - u64_from_index(length);
        let bytes = source.read(start, length)?;
        for (offset, _) in bytes
            .windows(4)
            .enumerate()
            .rev()
            .filter(|(_, signature)| *signature == b"PK\x06\x06")
        {
            let position = start + u64_from_index(offset);
            if let Some(end) = bytes
                .get(offset..)
                .and_then(|record| stated_end(record, position))
                .filter(|end| self.locators.contains(end))
            {
                self.found.entry(end).or_insert(position);
            }
        }
        // A record whose size field the window cuts is whole in the next one.
        self.scan_end =
            (start != 0).then_some(start + u64_from_index(zip64_end::PRODUCER_VERSION - 1));
        Ok(())
    }
}

/// The end that the ZIP64 record at the start of `bytes`, found at `position`,
/// declares through its size field.
fn stated_end(bytes: &[u8], position: u64) -> Option<u64> {
    Zip64End::stated_len(bytes)
        .filter(|length| *length >= u64_from_index(zip64_end::LEN))
        .and_then(|length| position.checked_add(length))
}

#[cfg(test)]
mod tests;
