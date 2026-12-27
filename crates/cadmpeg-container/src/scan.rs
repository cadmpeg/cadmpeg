// SPDX-License-Identifier: Apache-2.0
//! Feature-scan access to selected ZIP members.

use std::borrow::Cow;

use cadmpeg_core::decode::{bounded_len, u64_from_index, View};
use cadmpeg_core::scan::{InflateFraming, ScanBudget, ScanReader, StopReason};

use crate::archive::local::decode_name;
use crate::archive::locate::{
    candidates, frame_directory, sole, DirectoryClaim, Sole, ZipBytes, FOOTER_WINDOW,
};
use crate::archive::records::{CentralHeader, LocalHeader, MemberExtent};
use crate::layout::{central_header, end_record, local_header, zip64_locator};
use crate::ZipCompression;

/// ZIP directory entry available to a feature-list selector.
pub struct ScanZipEntry {
    /// Directory ordinal.
    pub ordinal: usize,
    /// Exact member name.
    pub name: String,
    /// Claimed expanded size.
    pub declared_size: u64,
}

struct Member {
    name: String,
    header: CentralHeader,
    extent: MemberExtent,
}

fn malformed(what: &str) -> StopReason {
    StopReason::Malformed(what.into())
}

struct ScanBytes<'a, 'b> {
    reader: ScanReader<'a, 'b>,
    start: usize,
    length: u64,
}

impl<'a, 'b> ScanBytes<'a, 'b> {
    fn new(source: View<'a>, budget: &'b ScanBudget<'b>, physical: bool) -> Self {
        Self {
            reader: if physical {
                ScanReader::source(source, budget)
            } else {
                ScanReader::retained(source, budget)
            },
            start: source.start(),
            length: u64_from_index(source.window().len()),
        }
    }

    fn take(&mut self, start: u64, length: usize) -> Result<&'a [u8], StopReason> {
        let at = usize::try_from(start)
            .ok()
            .and_then(|start| self.start.checked_add(start))
            .ok_or(StopReason::SourceBytes)?;
        self.reader.seek(at)?;
        Ok(self.reader.take(length)?.window())
    }

    /// The last `length` bytes, or all of a shorter ZIP, and their offset.
    fn tail(&mut self, length: usize) -> Result<(u64, &'a [u8]), StopReason> {
        let length = usize::try_from(self.length).map_or(length, |whole| whole.min(length));
        let start = self.length - u64_from_index(length);
        Ok((start, self.take(start, length)?))
    }
}

impl ZipBytes for ScanBytes<'_, '_> {
    type Error = StopReason;

    fn read(&mut self, start: u64, length: usize) -> Result<Cow<'_, [u8]>, StopReason> {
        self.take(start, length).map(Cow::Borrowed)
    }
}

struct Directory {
    start: u64,
    archive_offset: u64,
    members: Vec<Member>,
}

/// ZIP reader whose directory and selected payloads share the scan meter.
pub struct ScanZip<'a, 'b> {
    bytes: ScanBytes<'a, 'b>,
    budget: &'b ScanBudget<'b>,
    directory: Directory,
}

impl<'a, 'b> ScanZip<'a, 'b> {
    /// Reads the directory after admitting its metadata storage.
    pub fn new(
        source: View<'a>,
        budget: &'b ScanBudget<'b>,
        physical: bool,
    ) -> Result<Self, StopReason> {
        budget.check()?;
        let mut bytes = ScanBytes::new(source, budget, physical);
        let (start, tail) = bytes.tail(zip64_locator::LEN + end_record::LEN)?;
        let (mut ends, mut records) = candidates(tail, start);
        ends.retain(|end| end.end + u64_from_index(end_record::LEN) == bytes.length);
        let mut directory = if ends.is_empty() {
            Sole::Absent(None)
        } else {
            Self::read_candidates(&mut bytes, budget, &ends, &mut records)?
        };
        if let Sole::Absent(eof_reason) = directory {
            directory = if start > 0 {
                let (tail_start, tail) = bytes.tail(FOOTER_WINDOW)?;
                (ends, records) = candidates(tail, tail_start);
                ends.retain(|end| end.end + u64_from_index(end_record::LEN) != bytes.length);
                match Self::read_candidates(&mut bytes, budget, &ends, &mut records)? {
                    Sole::Absent(None) => Sole::Absent(eof_reason),
                    other => other,
                }
            } else {
                Sole::Absent(eof_reason)
            };
        }
        match directory {
            Sole::One(directory) => Ok(Self {
                bytes,
                budget,
                directory,
            }),
            Sole::Absent(reason) => {
                Err(reason.unwrap_or_else(|| StopReason::Truncated("ZIP end record".into())))
            }
            Sole::Ambiguous => Err(malformed("two ZIP directories")),
        }
    }

    fn read_candidates(
        bytes: &mut ScanBytes<'a, 'b>,
        budget: &'b ScanBudget<'b>,
        ends: &[crate::archive::locate::Candidate],
        records: &mut crate::archive::locate::Zip64Records,
    ) -> Result<Sole<Directory, StopReason>, StopReason> {
        sole(ends, |end| {
            let directory = match end.claim(bytes, records)? {
                Some(claim) => Directory::read(bytes, budget, &claim),
                None => Err(malformed("ZIP64 end record")),
            };
            match directory {
                Err(reason @ (StopReason::Malformed(_) | StopReason::Truncated(_))) => {
                    Ok(Err(reason))
                }
                directory => directory.map(Ok),
            }
        })
    }

    /// Lists directory entries in source order.
    pub fn entries(&mut self) -> Result<Vec<ScanZipEntry>, StopReason> {
        let mut entries = Vec::new();
        for (ordinal, member) in self.directory.members.iter().enumerate() {
            self.budget.check()?;
            self.budget.retain(
                u64_from_index(member.name.len())
                    .checked_add(256)
                    .ok_or(StopReason::RetainedBytes)?,
            )?;
            entries.push(ScanZipEntry {
                ordinal,
                name: member.name.clone(),
                declared_size: member.extent.expanded,
            });
        }
        Ok(entries)
    }

    /// Acquires and expands one selected member in bounded steps.
    pub fn open(&mut self, ordinal: usize) -> Result<Vec<u8>, StopReason> {
        self.budget.check()?;
        let member = self
            .directory
            .members
            .get(ordinal)
            .ok_or_else(|| malformed("ZIP member ordinal"))?;
        if member.header.is_encrypted() {
            return Err(StopReason::Unsupported("encrypted ZIP listing".into()));
        }
        let at = member
            .extent
            .local
            .checked_add(self.directory.archive_offset)
            .filter(|at| *at < self.directory.start)
            .ok_or_else(|| malformed("ZIP local header position"))?;
        let header = LocalHeader::read(self.bytes.take(at, local_header::LEN)?)
            .ok_or_else(|| malformed("ZIP local header"))?;
        let mut data = at + u64_from_index(header.len());
        let end = data
            .checked_add(member.extent.compressed)
            .filter(|end| *end <= self.directory.start)
            .ok_or_else(|| malformed("ZIP payload extent"))?;
        let mut stored = Vec::new();
        while data < end {
            self.budget.check()?;
            let size = usize::try_from(end - data).map_or(4096, |left| left.min(4096));
            self.budget.retain(u64_from_index(size))?;
            stored
                .try_reserve(size)
                .or_else(|_| stored.try_reserve_exact(size))
                .map_err(|_| StopReason::RetainedBytes)?;
            stored.extend_from_slice(self.bytes.take(data, size)?);
            data += u64_from_index(size);
        }
        let output = match ZipCompression::of(member.header.method) {
            ZipCompression::Stored => stored,
            method @ (ZipCompression::Deflate | ZipCompression::Zstd) => {
                let framing = if method == ZipCompression::Deflate {
                    InflateFraming::Raw
                } else {
                    InflateFraming::Zstd
                };
                let (output, consumed) =
                    self.budget.inflate(self.budget.view(&stored)?, framing)?;
                if consumed != stored.len() {
                    return Err(malformed("ZIP compressed extent"));
                }
                output
            }
            ZipCompression::Unsupported(method) => {
                return Err(StopReason::Unsupported(format!("ZIP method {method}")))
            }
        };
        if u64_from_index(output.len()) != member.extent.expanded {
            return Err(malformed("ZIP member size"));
        }
        let mut checksum = crc32fast::Hasher::new();
        for chunk in output.chunks(4096) {
            self.budget.check()?;
            checksum.update(chunk);
        }
        if checksum.finalize() != member.header.crc32 {
            return Err(malformed("ZIP member checksum"));
        }
        Ok(output)
    }
}

impl Directory {
    fn read(
        bytes: &mut ScanBytes<'_, '_>,
        budget: &ScanBudget<'_>,
        claim: &DirectoryClaim,
    ) -> Result<Self, StopReason> {
        claim
            .end
            .checked_sub(claim.size)
            .ok_or_else(|| malformed("ZIP directory extent"))?;
        let storage = usize::try_from(claim.size)
            .ok()
            .and_then(|size| bounded_len(claim.entries, central_header::LEN, size))
            .and_then(|_| {
                let rows = claim.entries.checked_mul(1024)?;
                claim.size.checked_mul(8)?.checked_add(rows)
            })
            .ok_or_else(|| malformed("ZIP directory count exceeds its extent"))?;
        budget.retain(storage)?;
        let directory = Self::read_admitted(bytes, claim);
        if directory.is_err() {
            budget.release_retained(storage);
        }
        directory
    }

    fn read_admitted(
        bytes: &mut ScanBytes<'_, '_>,
        claim: &DirectoryClaim,
    ) -> Result<Self, StopReason> {
        let mut members = Vec::new();
        let Some(extent) = frame_directory(bytes, claim, |bytes, index, at, header| {
            if index == 0 {
                members.clear();
            }
            let names_at = at + u64_from_index(central_header::LEN);
            let (name, extra) = bytes
                .take(names_at, header.extra().end - central_header::LEN)?
                .split_at_checked(header.name().len())
                .ok_or_else(|| malformed("ZIP central extent"))?;
            members.push(Member {
                name: decode_name(name, header.is_utf8()),
                extent: header.extent(extra).map_err(malformed)?,
                header: *header,
            });
            Ok(())
        })?
        else {
            return Err(malformed("ZIP central header"));
        };
        let archive_offset = extent
            .archive_offset
            .ok_or_else(|| malformed("ZIP directory position"))?;
        Ok(Self {
            start: extent.start,
            archive_offset,
            members,
        })
    }
}

#[cfg(test)]
mod tests;
