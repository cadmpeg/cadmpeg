// SPDX-License-Identifier: Apache-2.0
//! The records of a ZIP, each read from its first byte.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::ops::{Deref, Range};

use cadmpeg_core::decode::View;

use crate::layout::{
    central_header, digital_signature, end_record, local_header, zip64_end, zip64_locator,
};

pub(crate) fn is_encrypted(flags: u16, method: u16) -> bool {
    flags & 1 != 0 || method == 99
}

const _: () = {
    assert!(central_header::FLAGS == local_header::FLAGS + 2);
    assert!(central_header::COMPRESSION == local_header::COMPRESSION + 2);
    assert!(central_header::CRC32 == local_header::CRC32 + 2);
    assert!(central_header::COMPRESSED_LENGTH == local_header::COMPRESSED_LENGTH + 2);
    assert!(central_header::EXPANDED_LENGTH == local_header::EXPANDED_LENGTH + 2);
    assert!(central_header::NAME_LENGTH == local_header::NAME_LENGTH + 2);
    assert!(central_header::EXTRA_LENGTH == local_header::EXTRA_LENGTH + 2);
};

fn signed(bytes: &[u8], signature: [u8; 4], length: usize) -> Option<&[u8]> {
    bytes
        .get(..length)
        .filter(|record| record.starts_with(&signature))
}

const ZIP64_EXTRA: u16 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExtraFault {
    Truncated,
    Duplicate,
}

pub(crate) fn zip64_extra(mut extra: &[u8]) -> Result<Option<&[u8]>, ExtraFault> {
    let mut found = None;
    while !extra.is_empty() {
        let tag = View::u16_le_at(extra, 0).ok_or(ExtraFault::Truncated)?;
        let size = View::u16_le_at(extra, 2).ok_or(ExtraFault::Truncated)?;
        let end = 4_usize
            .checked_add(usize::from(size))
            .ok_or(ExtraFault::Truncated)?;
        let value = extra.get(4..end).ok_or(ExtraFault::Truncated)?;
        if tag == ZIP64_EXTRA && found.replace(value).is_some() {
            return Err(ExtraFault::Duplicate);
        }
        extra = extra.get(end..).unwrap_or_default();
    }
    Ok(found)
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct MemberHeader {
    pub(crate) flags: u16,
    pub(crate) method: u16,
    pub(crate) crc32: u32,
    pub(crate) compressed: u32,
    pub(crate) expanded: u32,
    name_start: usize,
    name_end: usize,
    extra_end: usize,
}

impl MemberHeader {
    pub(crate) fn read(bytes: &[u8], fixed_len: usize) -> Option<Self> {
        let name_length = View::u16_le_at(bytes, local_header::NAME_LENGTH)?;
        let extra_length = View::u16_le_at(bytes, local_header::EXTRA_LENGTH)?;
        let name_end = fixed_len.checked_add(usize::from(name_length))?;
        let extra_end = name_end.checked_add(usize::from(extra_length))?;
        Some(Self {
            flags: View::u16_le_at(bytes, local_header::FLAGS)?,
            method: View::u16_le_at(bytes, local_header::COMPRESSION)?,
            crc32: View::u32_le_at(bytes, local_header::CRC32)?,
            compressed: View::u32_le_at(bytes, local_header::COMPRESSED_LENGTH)?,
            expanded: View::u32_le_at(bytes, local_header::EXPANDED_LENGTH)?,
            name_start: fixed_len,
            name_end,
            extra_end,
        })
    }

    pub(crate) fn is_encrypted(&self) -> bool {
        is_encrypted(self.flags, self.method)
    }

    pub(crate) fn is_utf8(&self) -> bool {
        self.flags & 0x800 != 0
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct CentralHeader {
    member: MemberHeader,
    local: u32,
    record_len: usize,
}

impl Deref for CentralHeader {
    type Target = MemberHeader;

    fn deref(&self) -> &Self::Target {
        &self.member
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct MemberExtent {
    pub(crate) compressed: u64,
    pub(crate) expanded: u64,
    pub(crate) local: u64,
}

impl CentralHeader {
    pub(crate) const SIGNATURE: [u8; 4] = *b"PK\x01\x02";

    pub(crate) fn read(bytes: &[u8]) -> Option<Self> {
        let record = signed(bytes, Self::SIGNATURE, central_header::LEN)?;
        let member = MemberHeader::read(&record[2..], central_header::LEN)?;
        let comment_length = View::u16_le_at(record, central_header::COMMENT_LENGTH)?;
        let record_len = member.extra_end.checked_add(usize::from(comment_length))?;
        Some(Self {
            member,
            local: View::u32_le_at(record, central_header::LOCAL_HEADER_POSITION)?,
            record_len,
        })
    }

    pub(crate) fn name(&self) -> Range<usize> {
        self.member.name_start..self.member.name_end
    }

    pub(crate) fn extra(&self) -> Range<usize> {
        self.member.name_end..self.member.extra_end
    }

    pub(crate) fn len(&self) -> usize {
        self.record_len
    }

    pub(crate) fn extent(&self, extra: &[u8]) -> Result<MemberExtent, &'static str> {
        let mut extent = MemberExtent {
            compressed: u64::from(self.compressed),
            expanded: u64::from(self.expanded),
            local: u64::from(self.local),
        };
        let wide = u64::from(u32::MAX);
        if [extent.compressed, extent.expanded, extent.local].contains(&wide) {
            let mut value = zip64_extra(extra)
                .map_err(|fault| match fault {
                    ExtraFault::Truncated => "ZIP central extra is truncated",
                    ExtraFault::Duplicate => "duplicate ZIP64 central extra",
                })?
                .ok_or("ZIP64 central sizes have no extra field")?;
            for target in [
                &mut extent.expanded,
                &mut extent.compressed,
                &mut extent.local,
            ] {
                if *target == wide {
                    *target =
                        View::u64_le_at(value, 0).ok_or("ZIP64 central value is truncated")?;
                    value = value.get(8..).unwrap_or_default();
                }
            }
        }
        Ok(extent)
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct LocalHeader {
    member: MemberHeader,
}

impl Deref for LocalHeader {
    type Target = MemberHeader;

    fn deref(&self) -> &Self::Target {
        &self.member
    }
}

impl LocalHeader {
    pub(crate) const SIGNATURE: [u8; 4] = *b"PK\x03\x04";

    pub(crate) fn read(bytes: &[u8]) -> Option<Self> {
        let record = signed(bytes, Self::SIGNATURE, local_header::LEN)?;
        Some(Self {
            member: MemberHeader::read(record, local_header::LEN)?,
        })
    }

    pub(crate) fn name(&self) -> Range<usize> {
        self.member.name_start..self.member.name_end
    }

    pub(crate) fn extra(&self) -> Range<usize> {
        self.member.name_end..self.member.extra_end
    }

    pub(crate) fn len(&self) -> usize {
        self.member.extra_end
    }

    pub(crate) fn has_descriptor(&self) -> bool {
        self.flags & 0x0008 != 0
    }

    pub(crate) fn has_wide_sizes(&self) -> bool {
        self.compressed == u32::MAX || self.expanded == u32::MAX
    }
}

pub(crate) fn directory_signature_len(bytes: &[u8]) -> Option<usize> {
    let record = signed(bytes, *b"PK\x05\x05", digital_signature::LEN)?;
    let data = View::u16_le_at(record, digital_signature::DATA_LENGTH)?;
    digital_signature::LEN.checked_add(usize::from(data))
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct EndRecord {
    pub(crate) disk: u16,
    pub(crate) directory_disk: u16,
    pub(crate) disk_entries: u16,
    pub(crate) entries: u16,
    pub(crate) directory_size: u32,
    pub(crate) directory_position: u32,
    record_len: usize,
}

impl EndRecord {
    pub(crate) const SIGNATURE: [u8; 4] = *b"PK\x05\x06";

    pub(crate) fn read(bytes: &[u8]) -> Option<Self> {
        let record = signed(bytes, Self::SIGNATURE, end_record::LEN)?;
        let comment_length = View::u16_le_at(record, end_record::COMMENT_LENGTH)?;
        let record_len = end_record::LEN.checked_add(usize::from(comment_length))?;
        Some(Self {
            disk: View::u16_le_at(record, end_record::DISK)?,
            directory_disk: View::u16_le_at(record, end_record::DIRECTORY_DISK)?,
            disk_entries: View::u16_le_at(record, end_record::DISK_ENTRIES)?,
            entries: View::u16_le_at(record, end_record::ENTRIES)?,
            directory_size: View::u32_le_at(record, end_record::DIRECTORY_SIZE)?,
            directory_position: View::u32_le_at(record, end_record::DIRECTORY_POSITION)?,
            record_len,
        })
    }

    pub(crate) fn len(&self) -> usize {
        self.record_len
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Zip64Locator {
    pub(crate) record_disk: u32,
    pub(crate) record_position: u64,
    pub(crate) disks: u32,
}

impl Zip64Locator {
    pub(crate) fn read(bytes: &[u8]) -> Option<Self> {
        let record = signed(bytes, *b"PK\x06\x07", zip64_locator::LEN)?;
        Some(Self {
            record_disk: View::u32_le_at(record, zip64_locator::END_RECORD_DISK)?,
            record_position: View::u64_le_at(record, zip64_locator::END_RECORD_POSITION)?,
            disks: View::u32_le_at(record, zip64_locator::DISKS)?,
        })
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Zip64End {
    pub(crate) disk: u32,
    pub(crate) directory_disk: u32,
    pub(crate) disk_entries: u64,
    pub(crate) entries: u64,
    pub(crate) directory_size: u64,
    pub(crate) directory_position: u64,
}

impl Zip64End {
    pub(crate) fn read(bytes: &[u8]) -> Option<Self> {
        let record = signed(bytes, *b"PK\x06\x06", zip64_end::LEN)?;
        Some(Self {
            disk: View::u32_le_at(record, zip64_end::DISK)?,
            directory_disk: View::u32_le_at(record, zip64_end::DIRECTORY_DISK)?,
            disk_entries: View::u64_le_at(record, zip64_end::DISK_ENTRIES)?,
            entries: View::u64_le_at(record, zip64_end::ENTRIES)?,
            directory_size: View::u64_le_at(record, zip64_end::DIRECTORY_SIZE)?,
            directory_position: View::u64_le_at(record, zip64_end::DIRECTORY_POSITION)?,
        })
    }

    pub(crate) fn stated_len(bytes: &[u8]) -> Option<u64> {
        let record = signed(bytes, *b"PK\x06\x06", zip64_end::PRODUCER_VERSION)?;
        View::u64_le_at(record, zip64_end::RECORD_SIZE)?.checked_add(
            cadmpeg_core::decode::u64_from_index(zip64_end::PRODUCER_VERSION),
        )
    }
}
