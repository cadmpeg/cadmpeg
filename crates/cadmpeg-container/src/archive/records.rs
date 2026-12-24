// SPDX-License-Identifier: Apache-2.0
//! The records of a ZIP, each read from its first byte.

use std::ops::Range;

use cadmpeg_core::decode::View;

use crate::layout::{
    central_header, digital_signature, end_record, local_header, zip64_end, zip64_locator,
};

/// The bytes of a record of `length` bytes that starts with `signature`.
fn signed<'bytes>(bytes: &'bytes [u8], signature: [u8; 4], length: usize) -> Option<&'bytes [u8]> {
    bytes
        .get(..length)
        .filter(|record| record.starts_with(&signature))
}

/// Which extra field a 32-bit value of all ones refers to.
const ZIP64_EXTRA: u16 = 1;

/// Why the extra fields of a header do not give one ZIP64 field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExtraFault {
    /// A field passes the end of the extra data.
    Truncated,
    /// Two fields have the ZIP64 number.
    Duplicate,
}

/// The value of the ZIP64 field of `extra`, the extra fields of one header.
pub(crate) fn zip64_extra(mut extra: &[u8]) -> Result<Option<&[u8]>, ExtraFault> {
    let mut found = None;
    while !extra.is_empty() {
        let tag = View::u16_le_at(extra, 0).ok_or(ExtraFault::Truncated)?;
        let size = View::u16_le_at(extra, 2).ok_or(ExtraFault::Truncated)?;
        let end = 4 + usize::from(size);
        let value = extra.get(4..end).ok_or(ExtraFault::Truncated)?;
        if tag == ZIP64_EXTRA && found.replace(value).is_some() {
            return Err(ExtraFault::Duplicate);
        }
        extra = extra.get(end..).unwrap_or_default();
    }
    Ok(found)
}

/// The header of a member in the central directory.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CentralHeader {
    pub(crate) flags: u16,
    pub(crate) method: u16,
    pub(crate) crc32: u32,
    /// The stated compressed size, without a ZIP64 value.
    compressed: u32,
    /// The stated expanded size, without a ZIP64 value.
    expanded: u32,
    /// The stated local-header position, without a ZIP64 value.
    local: u32,
    name_length: u16,
    extra_length: u16,
    comment_length: u16,
}

/// The sizes and the position of a member, after its ZIP64 values.
#[derive(Debug, Clone, Copy)]
pub(crate) struct MemberExtent {
    pub(crate) compressed: u64,
    pub(crate) expanded: u64,
    /// Position of the local header, from the start of the archive.
    pub(crate) local: u64,
}

impl CentralHeader {
    /// Reads the fixed part of the header at the start of `bytes`.
    pub(crate) fn read(bytes: &[u8]) -> Option<Self> {
        let record = signed(bytes, *b"PK\x01\x02", central_header::LEN)?;
        Some(Self {
            flags: View::u16_le_at(record, central_header::FLAGS)?,
            method: View::u16_le_at(record, central_header::COMPRESSION)?,
            crc32: View::u32_le_at(record, central_header::CRC32)?,
            compressed: View::u32_le_at(record, central_header::COMPRESSED_LENGTH)?,
            expanded: View::u32_le_at(record, central_header::EXPANDED_LENGTH)?,
            local: View::u32_le_at(record, central_header::LOCAL_HEADER_POSITION)?,
            name_length: View::u16_le_at(record, central_header::NAME_LENGTH)?,
            extra_length: View::u16_le_at(record, central_header::EXTRA_LENGTH)?,
            comment_length: View::u16_le_at(record, central_header::COMMENT_LENGTH)?,
        })
    }

    /// Offsets of the name in the header.
    pub(crate) fn name(&self) -> Range<usize> {
        central_header::LEN..central_header::LEN + usize::from(self.name_length)
    }

    /// Offsets of the extra fields in the header.
    pub(crate) fn extra(&self) -> Range<usize> {
        let start = self.name().end;
        start..start + usize::from(self.extra_length)
    }

    /// Length of the header with its name, extra fields and comment.
    pub(crate) fn len(&self) -> usize {
        self.extra().end + usize::from(self.comment_length)
    }

    /// The sizes and the position, where a full 32-bit value takes the next
    /// value of the ZIP64 field of `extra`.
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

/// The header before the data of a member.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LocalHeader {
    pub(crate) flags: u16,
    pub(crate) method: u16,
    pub(crate) crc32: u32,
    pub(crate) compressed: u32,
    pub(crate) expanded: u32,
    name_length: u16,
    extra_length: u16,
}

impl LocalHeader {
    pub(crate) const SIGNATURE: [u8; 4] = *b"PK\x03\x04";

    /// Reads the fixed part of the header at the start of `bytes`.
    pub(crate) fn read(bytes: &[u8]) -> Option<Self> {
        let record = signed(bytes, Self::SIGNATURE, local_header::LEN)?;
        Some(Self {
            flags: View::u16_le_at(record, local_header::FLAGS)?,
            method: View::u16_le_at(record, local_header::COMPRESSION)?,
            crc32: View::u32_le_at(record, local_header::CRC32)?,
            compressed: View::u32_le_at(record, local_header::COMPRESSED_LENGTH)?,
            expanded: View::u32_le_at(record, local_header::EXPANDED_LENGTH)?,
            name_length: View::u16_le_at(record, local_header::NAME_LENGTH)?,
            extra_length: View::u16_le_at(record, local_header::EXTRA_LENGTH)?,
        })
    }

    /// Offsets of the name in the header.
    pub(crate) fn name(&self) -> Range<usize> {
        local_header::LEN..local_header::LEN + usize::from(self.name_length)
    }

    /// Offsets of the extra fields in the header.
    pub(crate) fn extra(&self) -> Range<usize> {
        let start = self.name().end;
        start..start + usize::from(self.extra_length)
    }

    /// Length of the header with its name and extra fields.
    pub(crate) fn len(&self) -> usize {
        self.extra().end
    }

    /// Whether the sizes stand in a data descriptor after the data.
    pub(crate) fn has_descriptor(&self) -> bool {
        self.flags & 0x0008 != 0
    }

    /// Whether a size stands in the ZIP64 field.
    pub(crate) fn has_wide_sizes(&self) -> bool {
        self.compressed == u32::MAX || self.expanded == u32::MAX
    }
}

/// Length of the directory signature at the start of `bytes`, with its data.
pub(crate) fn directory_signature_len(bytes: &[u8]) -> Option<usize> {
    let record = signed(bytes, *b"PK\x05\x05", digital_signature::LEN)?;
    let data = View::u16_le_at(record, digital_signature::DATA_LENGTH)?;
    Some(digital_signature::LEN + usize::from(data))
}

/// The record that ends a ZIP.
#[derive(Debug, Clone, Copy)]
pub(crate) struct EndRecord {
    pub(crate) disk: u16,
    pub(crate) directory_disk: u16,
    pub(crate) disk_entries: u16,
    pub(crate) entries: u16,
    pub(crate) directory_size: u32,
    pub(crate) directory_position: u32,
    comment_length: u16,
}

impl EndRecord {
    /// Reads the fixed part of the record at the start of `bytes`.
    pub(crate) fn read(bytes: &[u8]) -> Option<Self> {
        let record = signed(bytes, *b"PK\x05\x06", end_record::LEN)?;
        Some(Self {
            disk: View::u16_le_at(record, end_record::DISK)?,
            directory_disk: View::u16_le_at(record, end_record::DIRECTORY_DISK)?,
            disk_entries: View::u16_le_at(record, end_record::DISK_ENTRIES)?,
            entries: View::u16_le_at(record, end_record::ENTRIES)?,
            directory_size: View::u32_le_at(record, end_record::DIRECTORY_SIZE)?,
            directory_position: View::u32_le_at(record, end_record::DIRECTORY_POSITION)?,
            comment_length: View::u16_le_at(record, end_record::COMMENT_LENGTH)?,
        })
    }

    /// Length of the record with its comment.
    pub(crate) fn len(&self) -> usize {
        end_record::LEN + usize::from(self.comment_length)
    }
}

/// The record before an end record that gives the position of a ZIP64 record.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Zip64Locator {
    pub(crate) record_disk: u32,
    pub(crate) record_position: u64,
    pub(crate) disks: u32,
}

impl Zip64Locator {
    /// Reads the record at the start of `bytes`.
    pub(crate) fn read(bytes: &[u8]) -> Option<Self> {
        let record = signed(bytes, *b"PK\x06\x07", zip64_locator::LEN)?;
        Some(Self {
            record_disk: View::u32_le_at(record, zip64_locator::END_RECORD_DISK)?,
            record_position: View::u64_le_at(record, zip64_locator::END_RECORD_POSITION)?,
            disks: View::u32_le_at(record, zip64_locator::DISKS)?,
        })
    }
}

/// The ZIP64 record that states the directory with 64-bit values.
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
    /// Reads the fixed part of the record at the start of `bytes`.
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

    /// Length of the record at the start of `bytes`, from its signature and
    /// its size field.
    pub(crate) fn stated_len(bytes: &[u8]) -> Option<u64> {
        let record = signed(bytes, *b"PK\x06\x06", zip64_end::PRODUCER_VERSION)?;
        View::u64_le_at(record, zip64_end::RECORD_SIZE)?.checked_add(
            cadmpeg_core::decode::u64_from_index(zip64_end::PRODUCER_VERSION),
        )
    }
}
