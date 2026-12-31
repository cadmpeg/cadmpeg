// SPDX-License-Identifier: Apache-2.0
//! Options of a written ZIP member.

use super::records::{CentralHeader, EndRecord, LocalHeader};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, System};

/// The options of a member of `method` whose header is the same on each machine.
///
/// The `zip` crate takes the made-by system from the host, and the time from
/// the clock where it can. Here the system is Unix and the time is the first
/// one that ZIP can state.
pub fn member_options(method: CompressionMethod) -> SimpleFileOptions {
    SimpleFileOptions::default()
        .compression_method(method)
        .last_modified_time(DateTime::default())
        .system(System::Unix)
}

/// Header fields shared by local and central directory records of a raw ZIP
/// member (without ZIP64 records).
#[derive(Debug, Clone, Copy)]
pub struct RawZipMember<'a> {
    /// Member name bytes.
    pub name: &'a str,
    /// `version made by` for the central directory header.
    pub made_by: u16,
    /// `version needed to extract`.
    pub version_needed: u16,
    /// General purpose bit flag.
    pub flags: u16,
    /// Compression method (`0` stored, `8` deflate).
    pub method: u16,
    /// DOS modification date (`0` or `(1 << 5) | 1`).
    pub mod_date: u16,
    /// CRC-32 of the uncompressed data.
    pub crc32: u32,
    /// Compressed payload length in bytes.
    pub compressed: u32,
    /// Uncompressed payload length in bytes.
    pub expanded: u32,
    /// Extra field length for the local header.
    pub extra_len: u16,
    /// External file attributes for the central directory header.
    pub external_attrs: u32,
    /// Byte offset of the local header from the start of the archive.
    pub offset: u32,
}

fn put16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

/// Appends the local file header (without extra field bytes or payload) of
/// `member` to `out`.
pub fn push_local_header(out: &mut Vec<u8>, member: &RawZipMember<'_>, name_len: u16) {
    out.extend_from_slice(&LocalHeader::SIGNATURE);
    for field in [
        member.version_needed,
        member.flags,
        member.method,
        0,
        member.mod_date,
    ] {
        put16(out, field);
    }
    for field in [member.crc32, member.compressed, member.expanded] {
        put32(out, field);
    }
    put16(out, name_len);
    put16(out, member.extra_len);
    out.extend_from_slice(member.name.as_bytes());
}

/// Appends the central directory header of `member` to `out`.
pub fn push_central_header(out: &mut Vec<u8>, member: &RawZipMember<'_>, name_len: u16) {
    out.extend_from_slice(&CentralHeader::SIGNATURE);
    for field in [
        member.made_by,
        member.version_needed,
        member.flags,
        member.method,
        0,
        member.mod_date,
    ] {
        put16(out, field);
    }
    for field in [member.crc32, member.compressed, member.expanded] {
        put32(out, field);
    }
    for field in [name_len, 0, 0, 0, 0] {
        put16(out, field);
    }
    put32(out, member.external_attrs);
    put32(out, member.offset);
    out.extend_from_slice(member.name.as_bytes());
}

/// Appends the end-of-central-directory record to `out`.
pub fn push_end_of_central_directory(
    out: &mut Vec<u8>,
    count: u16,
    central_len: u32,
    central_start: u32,
) {
    out.extend_from_slice(&EndRecord::SIGNATURE);
    for field in [0, 0, count, count] {
        put16(out, field);
    }
    put32(out, central_len);
    put32(out, central_start);
    put16(out, 0);
}
