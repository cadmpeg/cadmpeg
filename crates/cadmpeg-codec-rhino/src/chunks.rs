// SPDX-License-Identifier: Apache-2.0
//! Rhino 3DM headers, chunks, checksums, and bounded readers.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::borrow::{Borrow, Cow};
use std::fmt;

use cadmpeg_core::decode::View;

use crate::layout::file_header;
use crate::layout::token;

pub(crate) const MAGIC: &[u8; 24] = &file_header::MAGIC_VALUE;
pub(crate) const TCODE_ENDOFFILE: u32 = token::END_OF_FILE;
pub(crate) const TCODE_ENDOFTABLE: u32 = token::END_OF_TABLE;
const TCODE_SUMMARY: u32 = 0x0200_0013;
const TCODE_V1_OPENNURBS_CLASS_UUID: u32 = 0x0002_fffd;
pub(crate) const TCODE_SHORT: u32 = token::TCODE_SHORT;
pub(crate) const TCODE_CRC: u32 = token::TCODE_CRC;
pub(crate) const TCODE_CLASS_END: u32 = 0x8002_7fff;

pub(crate) const CHECKSUM_CHILD_CAP: usize = 1 << 20;

// The first strict boolean reader version in the encoded openNURBS version
// form: 6.0.2017-08-24. Older files also store this value as YYYYMMDDn.
const STRICT_BOOLEAN_VERSION_ENCODED: i64 = 2_348_836_140;
const STRICT_BOOLEAN_VERSION_DATE: i64 = 201_708_240;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArchiveVersion {
    V1,
    V2,
    V3,
    V4,
    /// Legacy archive version 5.
    LegacyV5,
    V5,
    V6,
    V7,
    V8,
    V9,
    Other(u64),
}

impl ArchiveVersion {
    pub(crate) fn from_word(value: u64) -> Self {
        match value {
            1 => Self::V1,
            2 => Self::V2,
            3 => Self::V3,
            4 => Self::V4,
            5 => Self::LegacyV5,
            50 => Self::V5,
            60 => Self::V6,
            70 => Self::V7,
            80 => Self::V8,
            90 => Self::V9,
            other => Self::Other(other),
        }
    }

    pub(crate) fn value(self) -> u64 {
        match self {
            Self::V1 => 1,
            Self::V2 => 2,
            Self::V3 => 3,
            Self::V4 => 4,
            Self::LegacyV5 => 5,
            Self::V5 => 50,
            Self::V6 => 60,
            Self::V7 => 70,
            Self::V8 => 80,
            Self::V9 => 90,
            Self::Other(value) => value,
        }
    }

    pub(crate) fn uses_eight_byte_values(self) -> bool {
        self.value() >= 50
    }

    pub(crate) const fn is_chunked(self) -> bool {
        !matches!(self, Self::V1)
    }

    fn allows_optional_eof(self) -> bool {
        matches!(self, Self::V1)
    }
}

/// A validated 32-byte 3DM header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Header {
    pub(crate) start_offset: usize,
    pub(crate) archive_version: ArchiveVersion,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FramingError {
    Truncated {
        offset: usize,
        needed: usize,
    },
    InvalidHeader,
    InvalidLength {
        offset: usize,
        value: i128,
    },
    Structural {
        offset: usize,
        message: String,
    },
    Unsupported {
        offset: usize,
        message: String,
    },
    Unpositioned {
        message: String,
    },
    Unbound {
        message: String,
    },
    /// Arithmetic overflow occurred while deriving a boundary.
    Overflow {
        offset: usize,
    },
    OutOfBounds {
        offset: usize,
        end: usize,
        bound: usize,
    },
    MissingEof,
    Resource(cadmpeg_core::decode::ResourceLimit),
}

impl From<cadmpeg_core::CodecError> for FramingError {
    fn from(error: cadmpeg_core::CodecError) -> Self {
        match error {
            cadmpeg_core::CodecError::ResourceLimit(limit) => Self::Resource(limit),
            other => Self::unpositioned(other.to_string()),
        }
    }
}

impl FramingError {
    pub(crate) fn structural(offset: usize, message: impl Into<String>) -> Self {
        Self::Structural {
            offset,
            message: message.into(),
        }
    }

    pub(crate) fn unsupported(offset: usize, message: impl Into<String>) -> Self {
        Self::Unsupported {
            offset,
            message: message.into(),
        }
    }

    pub(crate) fn unpositioned(message: impl Into<String>) -> Self {
        Self::Unpositioned {
            message: message.into(),
        }
    }

    pub(crate) const fn cause(&self) -> cadmpeg_ir::unknown::part::Cause {
        match self {
            Self::Resource(_) | Self::Unsupported { .. } | Self::Unbound { .. } => {
                cadmpeg_ir::unknown::part::Cause::Undecoded
            }
            _ => cadmpeg_ir::unknown::part::Cause::Unreadable,
        }
    }
}

impl fmt::Display for FramingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated { offset, needed } => {
                write!(f, "truncated at {offset}, need {needed} bytes")
            }
            Self::InvalidHeader => f.write_str("invalid 3DM header"),
            Self::InvalidLength { offset, value } => {
                write!(f, "invalid length {value} at {offset}")
            }
            Self::Structural { offset, message } | Self::Unsupported { offset, message } => {
                write!(f, "framing error at {offset}: {message}")
            }
            Self::Unpositioned { message } | Self::Unbound { message } => {
                write!(f, "framing error: {message}")
            }
            Self::Overflow { offset } => write!(f, "offset arithmetic overflow at {offset}"),
            Self::OutOfBounds { offset, end, bound } => {
                write!(f, "range {offset}..{end} exceeds bound {bound}")
            }
            Self::MissingEof => f.write_str("missing end-of-file chunk"),
            Self::Resource(limit) => cadmpeg_core::CodecError::ResourceLimit(*limit).fmt(f),
        }
    }
}

impl std::error::Error for FramingError {}

impl crate::loss::PartError for FramingError {
    fn is_limit(&self) -> bool {
        matches!(self, Self::Resource(_))
    }
}

impl FramingError {
    /// The error of a record that is given up. A decode limit ends the decode
    /// instead.
    pub(crate) fn unless_limit(self) -> Result<Self, cadmpeg_core::CodecError> {
        match self {
            Self::Resource(limit) => Err(cadmpeg_core::CodecError::ResourceLimit(limit)),
            error => Ok(error),
        }
    }
}

/// The value that a record holds. Where it does not read, `give_up` states why
/// and the next record follows. A decode limit ends the decode.
pub(crate) fn kept<T>(
    decoded: Result<T, FramingError>,
    give_up: impl FnOnce(FramingError) -> Result<(), cadmpeg_core::CodecError>,
) -> Result<Option<T>, cadmpeg_core::CodecError> {
    match decoded {
        Ok(value) => Ok(Some(value)),
        Err(error) => {
            give_up(error.unless_limit()?)?;
            Ok(None)
        }
    }
}

pub(crate) fn parse_header(bytes: &[u8]) -> Result<Header, FramingError> {
    // resource-cap: MAX_HEADER_SEARCH = 1
    const MAX_HEADER_SEARCH: usize = 33_554_432 + MAGIC.len();
    let search_end = bytes.len().min(MAX_HEADER_SEARCH);

    let start_offset = bytes[..search_end]
        .windows(MAGIC.len())
        .position(|window| window == MAGIC)
        .ok_or(FramingError::InvalidHeader)?;
    let header_end = start_offset
        .checked_add(file_header::LEN)
        .ok_or(FramingError::Overflow {
            offset: start_offset,
        })?;
    if bytes.len() < header_end {
        return Err(FramingError::Truncated {
            offset: bytes.len(),
            needed: header_end
                .checked_sub(bytes.len())
                .ok_or(FramingError::Overflow {
                    offset: bytes.len(),
                })?,
        });
    }
    let version_start = start_offset
        .checked_add(file_header::ARCHIVE_VERSION)
        .ok_or(FramingError::Overflow {
            offset: start_offset,
        })?;
    let version = bytes
        .get(version_start..header_end)
        .ok_or(FramingError::InvalidHeader)?;
    let first_digit = version
        .iter()
        .position(u8::is_ascii_digit)
        .ok_or(FramingError::InvalidHeader)?;
    if version[..first_digit].iter().any(|byte| *byte != b' ')
        || version[first_digit..]
            .iter()
            .any(|byte| !byte.is_ascii_digit())
    {
        return Err(FramingError::InvalidHeader);
    }
    let value = std::str::from_utf8(&version[first_digit..])
        .map_err(|_| FramingError::InvalidHeader)?
        .parse::<u64>()
        .map_err(|_| FramingError::InvalidHeader)?;
    if value == 0 {
        return Err(FramingError::InvalidHeader);
    }
    Ok(Header {
        start_offset,
        archive_version: ArchiveVersion::from_word(value),
    })
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct BoundedReader<'a> {
    bytes: &'a [u8],
    view: View<'a>,
}

impl<'a> BoundedReader<'a> {
    pub(crate) fn new(bytes: &'a [u8], start: usize, end: usize) -> Result<Self, FramingError> {
        let view =
            View::over_retained(bytes)
                .child(start, end)
                .ok_or(FramingError::OutOfBounds {
                    offset: start,
                    end,
                    bound: bytes.len(),
                })?;
        Ok(Self { bytes, view })
    }

    pub(crate) fn position(&self) -> usize {
        self.view.position()
    }

    pub(crate) fn end(&self) -> usize {
        self.view.end()
    }

    pub(crate) fn backing_bytes(&self) -> &'a [u8] {
        self.bytes
    }

    pub(crate) fn unread(&self) -> Result<Self, FramingError> {
        Self::new(self.bytes, self.view.position(), self.view.end())
    }

    pub(crate) fn remaining(&self) -> usize {
        self.view.remaining()
    }

    pub(crate) fn skip(&mut self, count: usize) -> Result<(), FramingError> {
        self.take(count).map(|_| ())
    }

    pub(crate) fn advance_past(&mut self, chunk: &Chunk) -> Result<(), FramingError> {
        let position = self.position();
        let end = chunk.next_offset();
        let count = end.checked_sub(position).ok_or_else(|| {
            FramingError::structural(position, "chunk ends before reader position")
        })?;
        self.skip(count)
    }

    /// Reads an `i32` count and returns it as a `usize`.
    ///
    /// The recorded offset is the position before the `i32`. A negative count
    /// is [`FramingError::InvalidLength`] from [`checked_count_bytes`]. A
    /// count that does not fit in `usize` is [`FramingError::Overflow`].
    pub(crate) fn checked_count(
        &mut self,
        element_size: usize,
        cap: usize,
    ) -> Result<usize, FramingError> {
        let offset = self.position();
        let value = self.i32()?;
        checked_count_bytes(value, element_size, self.remaining(), cap, offset)?;
        usize::try_from(value.cast_unsigned()).map_err(|_| FramingError::Overflow { offset })
    }

    pub(crate) fn skip_remaining(&mut self) -> Result<usize, FramingError> {
        let count = self.remaining();
        self.skip(count)?;
        Ok(count)
    }

    pub(crate) fn bool(&mut self) -> Result<bool, FramingError> {
        Ok(self.u8()? != 0)
    }

    pub(crate) fn bool_with_writer_version(
        &mut self,
        writer_version: Option<i64>,
    ) -> Result<bool, FramingError> {
        let offset = self.position();
        let value = self.u8()?;
        let strict = writer_version.is_some_and(|version| {
            version >= STRICT_BOOLEAN_VERSION_ENCODED
                || (STRICT_BOOLEAN_VERSION_DATE..1_000_000_000).contains(&version)
        });
        if strict && value > 1 {
            return Err(FramingError::structural(
                offset,
                "archive boolean must be encoded as 0 or 1",
            ));
        }
        Ok(value != 0)
    }

    fn read_checked<T>(
        &mut self,
        count: usize,
        read: impl FnOnce(&mut View<'a>) -> Option<T>,
    ) -> Result<T, FramingError> {
        let offset = self.view.position();
        match read(&mut self.view) {
            Some(value) => Ok(value),
            None => Err(self.short_read(offset, count)),
        }
    }

    pub(crate) fn take(&mut self, count: usize) -> Result<&'a [u8], FramingError> {
        self.read_checked(count, |view| view.take(count))
    }

    pub(crate) fn array<const N: usize>(&mut self) -> Result<[u8; N], FramingError> {
        self.read_checked(N, View::array)
    }

    fn short_read(&self, offset: usize, count: usize) -> FramingError {
        match offset.checked_add(count) {
            Some(end) => FramingError::OutOfBounds {
                offset,
                end,
                bound: self.view.end(),
            },
            None => FramingError::Overflow { offset },
        }
    }
}

/// The fixed-width little-endian readers, each answering the value its bound
/// proved.
macro_rules! bounded_readers {
    ($(($name:ident, $probe:ident, $ty:ty, $size:literal)),* $(,)?) => {
        impl BoundedReader<'_> {
            $(
                #[doc = concat!(
                    "Reads a little-endian `",
                    stringify!($ty),
                    "` from the bounded payload."
                )]
                pub(crate) fn $name(&mut self) -> Result<$ty, FramingError> {
                    self.read_checked($size, |view| view.$probe())
                }
            )*
        }
    };
}

bounded_readers!(
    (u8, u8, u8, 1),
    (i16, i16_le, i16, 2),
    (u16, u16_le, u16, 2),
    (i32, i32_le, i32, 4),
    (u32, u32_le, u32, 4),
    (i64, i64_le, i64, 8),
    (u64, u64_le, u64, 8),
    (f32, f32_le, f32, 4),
    (f64, f64_le, f64, 8),
);

pub(crate) fn checked_count_bytes(
    count: i32,
    element_size: usize,
    remaining: usize,
    allocation_limit: usize,
    offset: usize,
) -> Result<usize, FramingError> {
    if count < 0 {
        return Err(FramingError::InvalidLength {
            offset,
            value: i128::from(count),
        });
    }
    let count = usize::try_from(count).map_err(|_| FramingError::Overflow { offset })?;
    if count > allocation_limit {
        return Err(FramingError::InvalidLength {
            offset,
            value: i128::from(cadmpeg_core::decode::u64_from_index(count)),
        });
    }
    let bytes = count
        .checked_mul(element_size)
        .ok_or(FramingError::Overflow { offset })?;
    if bytes > remaining {
        let end = offset
            .checked_add(bytes)
            .ok_or(FramingError::Overflow { offset })?;
        let bound = offset
            .checked_add(remaining)
            .ok_or(FramingError::Overflow { offset })?;
        return Err(FramingError::OutOfBounds { offset, end, bound });
    }
    Ok(bytes)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChecksumKind {
    Crc16,
    Crc32,
}

impl ChecksumKind {
    fn width(self) -> usize {
        match self {
            Self::Crc16 => 2,
            Self::Crc32 => 4,
        }
    }
}

/// Selects the checksum algorithm without treating V1's CRC bit as CRC32.
fn checksum_kind(archive: ArchiveVersion, typecode: u32, class_uuid: bool) -> Option<ChecksumKind> {
    if archive == ArchiveVersion::V1
        && (typecode & 0x0001_0000 != 0
            || typecode == TCODE_SUMMARY
            || class_uuid
            || typecode == TCODE_V1_OPENNURBS_CLASS_UUID)
    {
        Some(ChecksumKind::Crc16)
    } else if archive.value() >= 2 && (typecode & TCODE_CRC != 0 || class_uuid) {
        Some(ChecksumKind::Crc32)
    } else {
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ChunkBody {
    Short {
        value: i64,
        end: usize,
    },
    Long {
        body: std::ops::Range<usize>,
        checksum: Option<ChecksumKind>,
        end: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Chunk {
    pub(crate) header_start: usize,
    pub(crate) typecode: u32,
    form: ChunkBody,
}

impl Chunk {
    pub(crate) fn range(&self) -> std::ops::Range<usize> {
        self.header_start..self.next_offset()
    }

    pub(crate) fn short(&self) -> bool {
        matches!(self.form, ChunkBody::Short { .. })
    }

    pub(crate) fn short_value(&self) -> Option<i64> {
        match self.form {
            ChunkBody::Short { value, .. } => Some(value),
            ChunkBody::Long { .. } => None,
        }
    }

    pub(crate) fn value(&self) -> Result<i64, FramingError> {
        match &self.form {
            ChunkBody::Short { value, .. } => Ok(*value),
            ChunkBody::Long { body, checksum, .. } => {
                let len = body
                    .len()
                    .checked_add(checksum.map_or(0_usize, ChecksumKind::width))
                    .ok_or(FramingError::Overflow {
                        offset: self.header_start,
                    })?;
                i64::try_from(len).map_err(|_| {
                    FramingError::structural(self.header_start, "chunk length exceeds i64")
                })
            }
        }
    }

    pub(crate) fn body(&self) -> std::ops::Range<usize> {
        match &self.form {
            ChunkBody::Short { end, .. } => *end..*end,
            ChunkBody::Long { body, .. } => body.clone(),
        }
    }

    pub(crate) fn declared_end(&self) -> usize {
        self.next_offset()
    }

    pub(crate) fn next_offset(&self) -> usize {
        match &self.form {
            ChunkBody::Short { end, .. } | ChunkBody::Long { end, .. } => *end,
        }
    }
}

pub(crate) fn chunk_at(
    bytes: &[u8],
    offset: usize,
    parent_end: usize,
    archive: ArchiveVersion,
    class_uuid: bool,
) -> Result<Chunk, FramingError> {
    let mut reader = BoundedReader::new(bytes, offset, parent_end)?;
    let typecode = reader.u32()?;
    let short = typecode & TCODE_SHORT != 0;
    let width = if archive.uses_eight_byte_values() {
        8
    } else {
        4
    };
    let value = if width == 8 {
        reader.i64()?
    } else if !short
        || matches!(
            typecode,
            0x8000_0001 | 0x8000_0002 | 0xa000_0026 | 0x8200_0071
        )
    {
        i64::from(reader.u32()?)
    } else {
        i64::from(reader.i32()?)
    };
    let body_start = reader.position();
    if short || value < 0 {
        return Ok(Chunk {
            header_start: offset,
            typecode,
            form: ChunkBody::Short {
                value,
                end: body_start,
            },
        });
    }
    let declared_length = usize::try_from(value).map_err(|_| FramingError::Overflow { offset })?;
    let declared_end = body_start
        .checked_add(declared_length)
        .ok_or(FramingError::Overflow { offset })?;
    if declared_end > parent_end {
        return Err(FramingError::OutOfBounds {
            offset,
            end: declared_end,
            bound: parent_end,
        });
    }
    if typecode == TCODE_ENDOFFILE && declared_length < width {
        return Err(FramingError::InvalidLength {
            offset,
            value: i128::from(value),
        });
    }
    let kind = checksum_kind(archive, typecode, class_uuid);
    let checksum_width = kind.map_or(0, ChecksumKind::width);
    if declared_length < checksum_width {
        return Err(FramingError::Truncated {
            offset: body_start,
            needed: checksum_width,
        });
    }
    let body_end = declared_end
        .checked_sub(checksum_width)
        .ok_or(FramingError::Overflow { offset: body_start })?;
    Ok(Chunk {
        header_start: offset,
        typecode,
        form: ChunkBody::Long {
            body: body_start..body_end,
            checksum: kind,
            end: declared_end,
        },
    })
}

#[derive(Clone, Copy)]
enum ChunkForm {
    Long,
    ShortZero,
}

fn require_chunk(chunk: &Chunk, typecode: u32, form: ChunkForm) -> Result<(), FramingError> {
    let (valid, expected) = match form {
        ChunkForm::Long => (!chunk.short(), "long"),
        ChunkForm::ShortZero => (chunk.short() && chunk.value()? == 0, "short zero"),
    };
    if chunk.typecode != typecode || !valid {
        return Err(FramingError::structural(
            chunk.header_start,
            format!(
                "expected {expected} chunk {typecode:#x}, got {:#x}",
                chunk.typecode
            ),
        ));
    }
    Ok(())
}

pub(crate) fn require_long(chunk: &Chunk, typecode: u32) -> Result<(), FramingError> {
    require_chunk(chunk, typecode, ChunkForm::Long)
}

pub(crate) fn require_short_zero(chunk: &Chunk, typecode: u32) -> Result<(), FramingError> {
    require_chunk(chunk, typecode, ChunkForm::ShortZero)
}

pub(crate) fn long_chunk_at(
    bytes: &[u8],
    offset: usize,
    end: usize,
    archive: ArchiveVersion,
    typecode: u32,
    message: impl Into<String>,
) -> Result<Chunk, FramingError> {
    let chunk = chunk_at(bytes, offset, end, archive, false)?;
    require_long(&chunk, typecode)
        .map_err(|_| FramingError::structural(chunk.header_start, message))?;
    Ok(chunk)
}

pub(crate) fn anonymous_chunk(
    reader: &BoundedReader<'_>,
    archive: ArchiveVersion,
    message: impl Into<String>,
) -> Result<Chunk, FramingError> {
    long_chunk_at(
        reader.backing_bytes(),
        reader.position(),
        reader.end(),
        archive,
        0x4000_8000,
        message,
    )
}

pub(crate) fn skip_next_chunk(
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    expected_typecode: Option<u32>,
    message: impl Into<String>,
) -> Result<std::ops::Range<usize>, FramingError> {
    let chunk = match expected_typecode {
        Some(typecode) => long_chunk_at(
            reader.backing_bytes(),
            reader.position(),
            reader.end(),
            archive,
            typecode,
            message,
        )?,
        None => chunk_at(
            reader.backing_bytes(),
            reader.position(),
            reader.end(),
            archive,
            false,
        )?,
    };
    reader.advance_past(&chunk)?;
    Ok(chunk.range())
}

pub(crate) fn open_long_chunk(
    bytes: &[u8],
    offset: usize,
    end: usize,
    archive: ArchiveVersion,
    typecode: u32,
    message: impl Into<String>,
) -> Result<(Chunk, BoundedReader<'_>), FramingError> {
    let chunk = long_chunk_at(bytes, offset, end, archive, typecode, message)?;
    let reader = BoundedReader::new(bytes, chunk.body().start, chunk.body().end)?;
    Ok((chunk, reader))
}

pub(crate) fn open_versioned_chunk(
    bytes: &[u8],
    offset: usize,
    end: usize,
    archive: ArchiveVersion,
) -> Result<(Chunk, BoundedReader<'_>, (i32, i32)), FramingError> {
    let chunk = chunk_at(bytes, offset, end, archive, false)?;
    let mut reader = BoundedReader::new(bytes, chunk.body().start, chunk.body().end)?;
    let version = (reader.i32()?, reader.i32()?);
    Ok((chunk, reader, version))
}

pub(crate) fn open_versioned_anonymous(
    bytes: &[u8],
    offset: usize,
    end: usize,
    archive: ArchiveVersion,
    message: impl Into<String>,
) -> Result<(Chunk, BoundedReader<'_>, (i32, i32)), FramingError> {
    let (chunk, mut reader) = open_long_chunk(bytes, offset, end, archive, 0x4000_8000, message)?;
    let version = (reader.i32()?, reader.i32()?);
    Ok((chunk, reader, version))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChecksumStatus {
    NotPresent,
    Valid,
    Mismatch { expected: u32, actual: u32 },
}

pub(crate) fn crc16(seed: u16, bytes: &[u8]) -> u16 {
    let mut crc = seed;
    for byte in bytes {
        let mut table = crc & 0xff00;
        for _ in 0..8 {
            table = if table & 0x8000 != 0 {
                (table << 1) ^ 0x1021
            } else {
                table << 1
            };
        }
        crc = (crc << 8) ^ u16::from(*byte) ^ table;
    }
    crc
}

/// Warns when `chunk`'s checksum mismatches.
///
/// `children` are the nested ranges the checksum skips. An empty slice covers
/// the whole body.
pub(crate) fn warn_checksum(
    data: &[u8],
    chunk: &Chunk,
    children: &[std::ops::Range<usize>],
    label: &str,
    warnings: &mut crate::loss::Diagnostics,
) -> Result<(), FramingError> {
    let direct = direct_checksum_ranges(&chunk.body(), children)?;
    warn_checksum_ranges(data, chunk, &direct, label, warnings)
}

fn warn_checksum_ranges<I, R>(
    data: &[u8],
    chunk: &Chunk,
    ranges: I,
    label: impl fmt::Display,
    warnings: &mut crate::loss::Diagnostics,
) -> Result<(), FramingError>
where
    I: Clone + IntoIterator<Item = R>,
    R: Borrow<std::ops::Range<usize>>,
{
    if matches!(
        verify_checksum_ranges(data, chunk, ranges)?,
        ChecksumStatus::Mismatch { .. }
    ) {
        warnings.push_coded(
            crate::loss::RhinoLossCode::IntegrityFailure,
            format_args!("{label} CRC mismatch at offset {}", chunk.header_start),
        );
    }
    Ok(())
}

/// The mismatch text for `chunk`, or nothing when the checksum matches.
///
/// `children` are the nested ranges the checksum skips. An empty slice covers
/// the whole body.
pub(crate) fn checksum_note(
    data: &[u8],
    chunk: &Chunk,
    children: &[std::ops::Range<usize>],
) -> Result<Option<String>, FramingError> {
    let direct = direct_checksum_ranges(&chunk.body(), children)?;
    checksum_note_ranges(data, chunk, &direct)
}

pub(crate) fn checksum_note_ranges<I, R>(
    data: &[u8],
    chunk: &Chunk,
    ranges: I,
) -> Result<Option<String>, FramingError>
where
    I: Clone + IntoIterator<Item = R>,
    R: Borrow<std::ops::Range<usize>>,
{
    match verify_checksum_ranges(data, chunk, ranges)? {
        ChecksumStatus::Mismatch { expected, actual } => Ok(Some(format!(
            "CRC mismatch at offset {} for typecode {:#x}: expected {expected:#x}, got {actual:#x}",
            chunk.header_start, chunk.typecode
        ))),
        _ => Ok(None),
    }
}

pub(crate) fn warn_unread_bytes(
    child: &BoundedReader<'_>,
    family: &str,
    warnings: &mut crate::loss::Diagnostics,
) {
    let skipped = child.remaining();
    if skipped != 0 {
        warnings.push(format_args!(
            "{family} anonymous chunk skipped {skipped} trailing bytes"
        ));
    }
}

pub(crate) fn finish_anonymous_chunk<I, R>(
    parent: &mut BoundedReader<'_>,
    chunk: &Chunk,
    child: &BoundedReader<'_>,
    ranges: I,
    family: &str,
    warnings: &mut crate::loss::Diagnostics,
) -> Result<(), FramingError>
where
    I: Clone + IntoIterator<Item = R>,
    R: Borrow<std::ops::Range<usize>>,
{
    warn_unread_bytes(child, family, warnings);
    warn_checksum_ranges(
        parent.backing_bytes(),
        chunk,
        ranges,
        format_args!("{family} anonymous"),
        warnings,
    )?;
    parent.advance_past(chunk)
}

pub(crate) fn finish_anonymous_direct_chunk(
    parent: &mut BoundedReader<'_>,
    chunk: &Chunk,
    child: &BoundedReader<'_>,
    children: &[std::ops::Range<usize>],
    family: &str,
    warnings: &mut crate::loss::Diagnostics,
) -> Result<(), FramingError> {
    let direct = direct_checksum_ranges(&chunk.body(), children)?;
    finish_anonymous_chunk(parent, chunk, child, &direct, family, warnings)
}

pub(crate) fn verify_checksum(bytes: &[u8], chunk: &Chunk) -> Result<ChecksumStatus, FramingError> {
    let body = chunk.body();
    verify_checksum_ranges(bytes, chunk, std::iter::once(body))
}

pub(crate) fn verify_checksum_ranges<I, R>(
    bytes: &[u8],
    chunk: &Chunk,
    ranges: I,
) -> Result<ChecksumStatus, FramingError>
where
    I: Clone + IntoIterator<Item = R>,
    R: Borrow<std::ops::Range<usize>>,
{
    let ChunkBody::Long {
        body,
        checksum: Some(kind),
        ..
    } = &chunk.form
    else {
        return Ok(ChecksumStatus::NotPresent);
    };
    let checksum_end = body
        .end
        .checked_add(kind.width())
        .ok_or(FramingError::Overflow { offset: body.end })?;
    let checksum = body.end..checksum_end;
    let stored = bytes.get(checksum.clone()).ok_or(FramingError::Truncated {
        offset: body.end,
        needed: kind.width(),
    })?;
    for range in ranges.clone() {
        let range = range.borrow();
        if range.start < body.start || range.end > body.end || range.start > range.end {
            return Err(FramingError::structural(
                body.start,
                "checksum range escapes chunk body",
            ));
        }
    }
    match kind {
        ChecksumKind::Crc16 => {
            let actual = u32::from(View::u16_le_at(stored, 0).ok_or(FramingError::Truncated {
                offset: checksum.start,
                needed: 2,
            })?);
            let mut crc = 1;
            for range in ranges {
                let range = range.borrow();
                let data = bytes.get(range.clone()).ok_or_else(|| {
                    FramingError::structural(range.start, "checksum range escapes input")
                })?;

                crc = crc16(crc, data);
            }
            let expected = u32::from(crc);
            Ok(if expected == actual {
                ChecksumStatus::Valid
            } else {
                ChecksumStatus::Mismatch { expected, actual }
            })
        }
        ChecksumKind::Crc32 => {
            let actual = View::u32_le_at(stored, 0).ok_or(FramingError::Truncated {
                offset: checksum.start,
                needed: 4,
            })?;
            let mut hasher = crc32fast::Hasher::new();
            for range in ranges {
                let range = range.borrow();
                let data = bytes.get(range.clone()).ok_or_else(|| {
                    FramingError::structural(range.start, "checksum range escapes input")
                })?;

                hasher.update(data);
            }
            let expected = hasher.finalize();
            Ok(if expected == actual {
                ChecksumStatus::Valid
            } else {
                ChecksumStatus::Mismatch { expected, actual }
            })
        }
    }
}

pub(crate) struct DirectChecksumRanges<'a> {
    body: std::ops::Range<usize>,
    children: Cow<'a, [std::ops::Range<usize>]>,
}

#[derive(Clone)]
pub(crate) struct DirectChecksumRangeIter<'a> {
    children: std::slice::Iter<'a, std::ops::Range<usize>>,
    cursor: usize,
    end: usize,
    complete: bool,
}

impl Iterator for DirectChecksumRangeIter<'_> {
    type Item = std::ops::Range<usize>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.complete {
            return None;
        }
        for child in self.children.by_ref() {
            let start = self.cursor;
            self.cursor = child.end;
            if start < child.start {
                return Some(start..child.start);
            }
        }
        self.complete = true;
        (self.cursor < self.end).then_some(self.cursor..self.end)
    }
}

impl<'a> IntoIterator for &'a DirectChecksumRanges<'_> {
    type Item = std::ops::Range<usize>;
    type IntoIter = DirectChecksumRangeIter<'a>;

    fn into_iter(self) -> Self::IntoIter {
        DirectChecksumRangeIter {
            children: self.children.iter(),
            cursor: self.body.start,
            end: self.body.end,
            complete: false,
        }
    }
}

pub(crate) fn direct_checksum_ranges<'a>(
    body: &std::ops::Range<usize>,
    children: &'a [std::ops::Range<usize>],
) -> Result<DirectChecksumRanges<'a>, FramingError> {
    let children = if children.is_sorted_by_key(|child| child.start) {
        Cow::Borrowed(children)
    } else {
        let mut values = children.to_vec();
        values.sort_by_key(|child| child.start);
        Cow::Owned(values)
    };
    let mut cursor = body.start;
    for child in children.iter() {
        if child.start < cursor || child.end < child.start || child.end > body.end {
            return Err(FramingError::Structural {
                offset: child.start,
                message: "nested checksum range overlaps or escapes its parent".to_string(),
            });
        }
        cursor = child.end;
    }
    Ok(DirectChecksumRanges {
        body: body.clone(),
        children,
    })
}

pub(crate) fn visit_children_through_class_end(
    data: &[u8],
    body: std::ops::Range<usize>,
    archive: ArchiveVersion,
    child_cap: usize,
    context: &str,
    mut visit: impl FnMut(&Chunk) -> Result<(), FramingError>,
) -> Result<Vec<std::ops::Range<usize>>, FramingError> {
    let mut reader = BoundedReader::new(data, body.start, body.end)?;
    let mut children = Vec::new();
    loop {
        if reader.position() == reader.end() {
            return Err(FramingError::structural(
                reader.end(),
                format!("{context} is missing its class end"),
            ));
        }
        let start = reader.position();
        let child = chunk_at(data, start, reader.end(), archive, false)?;
        if children.len() >= child_cap {
            return Err(FramingError::InvalidLength {
                offset: start,
                value: i128::from(cadmpeg_core::decode::u64_from_index(children.len())),
            });
        }

        children.push(child.range());
        reader.advance_past(&child)?;
        if child.typecode == TCODE_CLASS_END {
            require_short_zero(&child, TCODE_CLASS_END).map_err(|_| {
                FramingError::structural(
                    start,
                    format!("{context} class end must be a short zero chunk"),
                )
            })?;
            return Ok(children);
        }
        visit(&child)?;
    }
}

pub(crate) fn validate_eof(
    bytes: &[u8],
    offset: usize,
    archive: ArchiveVersion,
) -> Result<(), FramingError> {
    if offset == bytes.len() && archive.allows_optional_eof() {
        return Ok(());
    }
    if offset >= bytes.len() {
        return Err(FramingError::MissingEof);
    }
    let chunk = chunk_at(bytes, offset, bytes.len(), archive, false)?;
    require_long(&chunk, TCODE_ENDOFFILE).map_err(|_| FramingError::MissingEof)?;
    let body = chunk.body();
    if body.len()
        < if archive.uses_eight_byte_values() {
            8
        } else {
            4
        }
    {
        return Err(FramingError::MissingEof);
    }
    Ok(())
}

#[cfg(test)]
mod direct_range_tests {

    use super::{
        direct_checksum_ranges, verify_checksum_ranges, ChecksumKind, ChecksumStatus, Chunk,
        ChunkBody, FramingError, TCODE_CRC,
    };

    #[test]
    fn direct_checksum_ranges_exclude_complete_sorted_children() {
        let children = [30..40, 15..20];
        let direct = direct_checksum_ranges(&(10..50), &children).expect("valid nesting");
        assert_eq!(
            (&direct).into_iter().collect::<Vec<_>>(),
            vec![10..15, 20..30, 40..50]
        );
    }

    #[test]
    fn direct_checksum_ranges_reject_overlap() {
        assert!(matches!(
            direct_checksum_ranges(&(10..50), &[15..30, 20..40]),
            Err(FramingError::Structural { .. })
        ));
    }

    #[test]
    fn direct_checksum_ranges_verify_preserves_valid_checksum() {
        let children = [2..4, 6..8];
        let direct = direct_checksum_ranges(&(0..10), &children).expect("valid children");
        let chunk = Chunk {
            header_start: 0,
            typecode: TCODE_CRC,
            form: ChunkBody::Long {
                body: 0..10,
                checksum: Some(ChecksumKind::Crc32),
                end: 14,
            },
        };
        let mut bytes: Vec<u8> = (0..10).collect();
        bytes.extend(crc32fast::hash(&[0, 1, 4, 5, 8, 9]).to_le_bytes());
        assert_eq!(
            verify_checksum_ranges(&bytes, &chunk, &direct),
            Ok(ChecksumStatus::Valid)
        );
    }

    #[test]
    fn advance_past_rejects_chunk_ending_before_reader_position() {
        let bytes = [0_u8; 16];
        let mut reader = super::BoundedReader::new(&bytes, 8, 16).expect("reader");
        let earlier = Chunk {
            header_start: 0,
            typecode: 0,
            form: ChunkBody::Long {
                body: 0..4,
                checksum: None,
                end: 4,
            },
        };
        assert!(matches!(
            reader.advance_past(&earlier),
            Err(FramingError::Structural { offset: 8, .. })
        ));
    }
}

#[cfg(test)]
mod tests;
