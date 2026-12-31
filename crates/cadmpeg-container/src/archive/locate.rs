// SPDX-License-Identifier: Apache-2.0
//! Where the central directory of a ZIP is.
//!
//! The readers of a ZIP differ in what a read costs, so each gives its own
//! [`ZipBytes`]. All offsets are from the start of that source.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::convert::Infallible;

use cadmpeg_core::decode::u64_from_index;

use super::records::{directory_signature_len, CentralHeader, EndRecord, Zip64End, Zip64Locator};
use crate::layout::{central_header, digital_signature, end_record, zip64_end, zip64_locator};

pub(crate) const FOOTER_WINDOW: usize = zip64_locator::LEN + end_record::LEN + 65_535;

/// The bytes of a ZIP, read at an offset under the budget of the reader.
pub(crate) trait ZipBytes {
    /// Why a read fails.
    type Error;

    /// The `length` bytes at `start`, which are inside the source.
    fn read(&mut self, start: u64, length: usize) -> Result<Cow<'_, [u8]>, Self::Error>;
}

/// The `bytes` of an in-memory ZIP, read without allocation or copying.
pub(crate) struct Uncharged<'bytes>(pub(crate) &'bytes [u8]);

impl ZipBytes for Uncharged<'_> {
    type Error = Infallible;

    fn read(&mut self, start: u64, length: usize) -> Result<Cow<'_, [u8]>, Infallible> {
        let bytes = bytes_at(self.0, start);
        Ok(Cow::Borrowed(bytes.get(..length).unwrap_or(bytes)))
    }
}

pub(crate) fn reject_duplicate_name<T: Ord>(
    seen: &mut BTreeSet<T>,
    name: T,
) -> Result<(), &'static str> {
    if !seen.insert(name) {
        return Err("duplicate ZIP central entry name");
    }
    Ok(())
}

pub(crate) fn bytes_at(bytes: &[u8], start: u64) -> &[u8] {
    usize::try_from(start)
        .ok()
        .and_then(|start| bytes.get(start..))
        .unwrap_or_default()
}

/// The last bytes of a ZIP in memory that can hold its end records, and their
/// offset.
pub(crate) fn footer(bytes: &[u8]) -> (u64, &[u8]) {
    match bytes.len().checked_sub(FOOTER_WINDOW) {
        Some(start) => (
            u64_from_index(start),
            bytes.get(start..).unwrap_or_default(),
        ),
        None => (0, bytes),
    }
}

/// Start offset and length of the trailing slice of at most `max_len` bytes
/// ending at `end`.
pub(super) fn tail_window(end: u64, max_len: usize) -> Option<(u64, usize)> {
    match end.checked_sub(u64_from_index(max_len)) {
        Some(start) => Some((start, max_len)),
        None => usize::try_from(end).ok().map(|len| (0, len)),
    }
}

#[derive(Debug)]
pub(crate) struct Candidate {
    pub(crate) end: u64,
    record: EndRecord,
    locator: Option<(u64, Zip64Locator)>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct DirectoryClaim {
    pub(crate) entries: u64,
    pub(crate) size: u64,
    pub(crate) position: u64,
    pub(crate) end: u64,
    pub(crate) on_one_disk: bool,
}

impl Candidate {
    pub(crate) fn locator(&self) -> Option<u64> {
        self.locator.map(|(at, _)| at)
    }

    pub(crate) fn claim<S: ZipBytes>(
        &self,
        source: &mut S,
        records: &mut Zip64Records,
    ) -> Result<Option<DirectoryClaim>, S::Error> {
        let record = &self.record;
        let on_first_disk = record.disk == 0 && record.directory_disk == 0;
        let Some((at, locator)) = self.locator else {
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
        .filter(|(_, signature)| *signature == EndRecord::SIGNATURE)
        .filter_map(|(offset, _)| {
            let bytes = tail.get(offset..)?;
            let record = EndRecord::read(bytes).filter(|record| record.len() == bytes.len())?;
            let locator = offset.checked_sub(zip64_locator::LEN).and_then(|at| {
                let record = Zip64Locator::read(tail.get(at..offset)?)?;
                let locator_at = start.checked_add(u64_from_index(at))?;
                Some((locator_at, record))
            });
            Some(Candidate {
                end: start.checked_add(u64_from_index(offset))?,
                record,
                locator,
            })
        })
        .collect::<Vec<_>>();
    let records = Zip64Records::new(candidates.iter().filter_map(Candidate::locator).collect());
    (candidates, records)
}

pub(crate) enum Sole<T, E> {
    One(T),
    Absent(Option<E>),
    Ambiguous,
}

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

#[derive(Debug, Clone, Copy)]
pub(crate) struct DirectoryExtent {
    pub(crate) start: u64,
    pub(crate) entries_end: u64,
    pub(crate) archive_offset: Option<u64>,
}

/// Resolves `claim` to its central-directory entries span (including prefixed
/// signed ZIPs), invoking `visit` per header; retries reset at `index = 0`.
pub(crate) fn frame_directory<S: ZipBytes>(
    source: &mut S,
    claim: &DirectoryClaim,
    mut visit: impl FnMut(&mut S, u64, u64, &CentralHeader) -> Result<(), S::Error>,
) -> Result<Option<DirectoryExtent>, S::Error> {
    if let Some(start) = claim.end.checked_sub(claim.size) {
        if let Some(extent) = frame_span(source, claim, start, claim.end, true, &mut visit)? {
            return Ok(Some(extent));
        }
    }
    if let Some(at) = claim
        .position
        .checked_add(claim.size)
        .filter(|at| *at < claim.end)
    {
        if signature_ends_at(source, at, claim.end)? {
            if let Some(extent) = frame_span(source, claim, claim.position, at, false, &mut visit)?
            {
                return Ok(Some(extent));
            }
        }
    }
    for (start, entries_end) in before_signature(source, claim.size, claim.end)? {
        if let Some(extent) = frame_span(source, claim, start, entries_end, false, &mut visit)? {
            return Ok(Some(extent));
        }
    }
    Ok(None)
}

fn frame_span<S: ZipBytes>(
    source: &mut S,
    claim: &DirectoryClaim,
    start: u64,
    end: u64,
    allow_signature: bool,
    visit: &mut impl FnMut(&mut S, u64, u64, &CentralHeader) -> Result<(), S::Error>,
) -> Result<Option<DirectoryExtent>, S::Error> {
    let prefix = u64_from_index(central_header::LEN);
    if claim
        .entries
        .checked_mul(prefix)
        .is_none_or(|size| end.checked_sub(start).is_none_or(|span| size > span))
    {
        return Ok(None);
    }
    let mut position = start;
    for index in 0..claim.entries {
        if end.checked_sub(position).is_none_or(|left| left < prefix) {
            return Ok(None);
        }
        let Some((header, next)) =
            CentralHeader::read(&source.read(position, central_header::LEN)?)
                .and_then(|header| {
                    Some((header, position.checked_add(u64_from_index(header.len()))?))
                })
                .filter(|(_, next)| *next <= end)
        else {
            return Ok(None);
        };
        visit(source, index, position, &header)?;
        position = next;
    }
    if position == end || (allow_signature && signature_ends_at(source, position, end)?) {
        return Ok(Some(DirectoryExtent {
            start,
            entries_end: position,
            archive_offset: start.checked_sub(claim.position),
        }));
    }
    Ok(None)
}

fn signature_ends_at<S: ZipBytes>(
    source: &mut S,
    position: u64,
    end: u64,
) -> Result<bool, S::Error> {
    if end
        .checked_sub(position)
        .is_none_or(|left| left < u64_from_index(digital_signature::LEN))
    {
        return Ok(false);
    }
    let length = directory_signature_len(&source.read(position, digital_signature::LEN)?);
    Ok(length.and_then(|length| position.checked_add(u64_from_index(length))) == Some(end))
}

pub(crate) fn before_signature<S: ZipBytes>(
    source: &mut S,
    size: u64,
    end: u64,
) -> Result<Vec<(u64, u64)>, S::Error> {
    const WINDOW: usize = digital_signature::LEN + 65_535;
    let Some((window_start, length)) = tail_window(end, WINDOW) else {
        return Ok(Vec::new());
    };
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
            let entries_end = window_start.checked_add(u64_from_index(offset))?;
            Some((entries_end.checked_sub(size)?, entries_end))
        })
        .collect())
}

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

    fn scan_window<S: ZipBytes>(&mut self, source: &mut S, scan_end: u64) -> Result<(), S::Error> {
        let Some((start, length)) = tail_window(scan_end, FOOTER_WINDOW) else {
            self.scan_end = None;
            return Ok(());
        };
        let bytes = source.read(start, length)?;
        for (offset, _) in bytes
            .windows(4)
            .enumerate()
            .rev()
            .filter(|(_, signature)| *signature == b"PK\x06\x06")
        {
            let Some(position) = start.checked_add(u64_from_index(offset)) else {
                continue;
            };
            if let Some(end) = bytes
                .get(offset..)
                .and_then(|record| stated_end(record, position))
                .filter(|end| self.locators.contains(end))
            {
                self.found.entry(end).or_insert(position);
            }
        }
        self.scan_end = (start != 0)
            .then(|| start.checked_add(u64_from_index(const { zip64_end::PRODUCER_VERSION - 1 })))
            .flatten();
        Ok(())
    }
}

fn stated_end(bytes: &[u8], position: u64) -> Option<u64> {
    Zip64End::stated_len(bytes)
        .filter(|length| *length >= u64_from_index(zip64_end::LEN))
        .and_then(|length| position.checked_add(length))
}

#[cfg(test)]
mod tests;
