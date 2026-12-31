// SPDX-License-Identifier: Apache-2.0
//! Central declarations and deferred admission of local member frames.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::locate::bytes_at;
use super::records::LocalHeader;
use super::{central_header_at, Admission, Declaration, EntryRecord, ZipCompression};
use cadmpeg_core::decode::{u64_from_index, ByteRange};
use cadmpeg_core::CodecError;

pub(super) fn read(
    bytes: &[u8],
    central: u64,
    name: String,
    archive_offset: u64,
    directory_start: u64,
) -> Result<Admission<(EntryRecord, u64)>, CodecError> {
    let unreadable = |message: &str| Ok(Admission::Unreadable(CodecError::malformed(message)));
    let Some((header, next)) = central_header_at(bytes, central) else {
        return unreadable("ZIP central entry is truncated");
    };
    let Some(record) = bytes_at(bytes, central).get(..header.len()) else {
        return unreadable("ZIP central entry is truncated");
    };
    let extent = match header.extent(record.get(header.extra()).unwrap_or_default()) {
        Ok(extent) => extent,
        Err(message) => return unreadable(message),
    };
    let header_start = extent
        .local
        .checked_add(archive_offset)
        .filter(|offset| *offset < directory_start)
        .ok_or_else(|| CodecError::malformed("ZIP local-header declaration escapes member area"))?;
    let (data_start, local_header_error) =
        match local_data_start(bytes, header_start, directory_start, extent.compressed) {
            Ok(offset) => (Some(offset), None),
            Err(error) => (None, Some(error)),
        };
    Ok(Admission::Indexed((
        EntryRecord {
            name,
            compression: ZipCompression::of(header.method),
            encrypted: header.is_encrypted(),
            flags: header.flags,
            crc32: header.crc32,
            compressed_size: extent.compressed,
            uncompressed_size: extent.expanded,
            header_start,
            data_start,
            central_start: central,
            declaration: Declaration::Central(ByteRange {
                start: central,
                end: next,
            }),
            utf8_name: header.is_utf8(),
            local_header_error,
            metadata_error: None,
            unreadable_range: None,
        },
        next,
    )))
}

fn local_data_start(
    bytes: &[u8],
    start: u64,
    directory: u64,
    compressed: u64,
) -> Result<u64, &'static str> {
    let header =
        LocalHeader::read(bytes_at(bytes, start)).ok_or("invalid ZIP local header signature")?;
    let data = start
        .checked_add(u64_from_index(header.len()))
        .filter(|end| *end <= directory)
        .ok_or("ZIP local header lengths escape member area")?;
    data.checked_add(compressed)
        .filter(|end| *end <= directory)
        .ok_or("ZIP declared payload escapes member area")?;
    Ok(data)
}

pub(super) fn frame_unreadable_members(entries: &mut [EntryRecord], directory: u64) {
    if entries.iter().all(|entry| entry.data_start.is_some()) {
        return;
    }
    let mut order: Vec<usize> = (0..entries.len()).collect();
    order.sort_by(|left, right| {
        entries[*left]
            .header_start
            .cmp(&entries[*right].header_start)
    });
    let mut rest = order.as_slice();
    while let Some((&index, tail)) = rest.split_first() {
        if entries[index].data_start.is_none() {
            let end = tail
                .first()
                .map_or(directory, |&next| entries[next].header_start);
            entries[index].unreadable_range = Some(ByteRange {
                start: entries[index].header_start,
                end,
            });
        }
        rest = tail;
    }
}
