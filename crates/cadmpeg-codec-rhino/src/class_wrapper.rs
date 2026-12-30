// SPDX-License-Identifier: Apache-2.0
//! openNURBS class wrappers and the user data that classes and object
//! attributes carry.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::ops::Range;

use crate::chunks::{checksum_note, chunk_at, ArchiveVersion, BoundedReader, Chunk, FramingError};
use crate::layout::class_uuid_chunk_body as class_uuid_body;
use crate::loss::{Diagnostics, RhinoLossCode};
use crate::wire::{uuid, Uuid, ANONYMOUS};
use cadmpeg_ir::report::loss::LossNote;

const OPENNURBS_CLASS: u32 = 0x0002_7ffa;
pub(crate) const CLASS_USERDATA: u32 = 0x0002_7ffd;
pub(crate) const CLASS_USERDATA_HEADER: u32 = 0x0002_fff9;
const CLASS_UUID: u32 = 0x0002_fffb;
const CLASS_DATA: u32 = 0x0002_fffc;
pub(crate) const CLASS_END: u32 = 0x8002_7fff;

fn class_uuid_wire(
    bytes: &[u8],
    uuid_chunk: &Chunk,
) -> Result<[u8; class_uuid_body::CRC32], FramingError> {
    if uuid_chunk
        .declared_end()
        .checked_sub(uuid_chunk.body().start)
        != Some(class_uuid_body::LEN)
    {
        return Err(FramingError::structural(
            uuid_chunk.header_start,
            "class UUID chunk must have a 20-byte body",
        ));
    }
    bytes
        .get(uuid_chunk.body().start..)
        .and_then(<[u8]>::first_chunk::<{ class_uuid_body::CRC32 }>)
        .copied()
        .ok_or_else(|| {
            FramingError::structural(
                uuid_chunk.header_start,
                "class UUID chunk body runs past the archive",
            )
        })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum UserdataDescriptor {
    Known(ClassUserdata),
    UnknownVersion {
        range: Range<usize>,
        version: (u8, u8),
        payload_range: Range<usize>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClassUserdata {
    pub(crate) range: Range<usize>,
    pub(crate) version: (u8, u8),
    pub(crate) class_uuid: Uuid,
    pub(crate) item_uuid: Uuid,
    pub(crate) copy_count: i32,
    pub(crate) transform_range: Range<usize>,
    pub(crate) application_uuid: Option<Uuid>,
    pub(crate) save_context: Option<UserdataSaveContext>,
    pub(crate) payload_range: Range<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct UserdataSaveContext {
    pub(crate) last_saved_as_goo: bool,
    pub(crate) archive_version: i32,
    pub(crate) writer_version: i32,
}

impl UserdataDescriptor {
    pub(crate) fn known(&self) -> Option<&ClassUserdata> {
        match self {
            Self::Known(value) => Some(value),
            Self::UnknownVersion { .. } => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AttributeUserdataDescriptor {
    Unknown { range: Range<usize> },
    Known(AttributeUserdata),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AttributeUserdata {
    pub(crate) range: Range<usize>,
    pub(crate) class_uuid: Uuid,
    pub(crate) item_uuid: Uuid,
    pub(crate) application_uuid: Option<Uuid>,
    pub(crate) writer_version: Option<i64>,
    pub(crate) payload_range: Range<usize>,
}

impl AttributeUserdataDescriptor {
    pub(crate) fn known(&self) -> Option<&AttributeUserdata> {
        match self {
            Self::Known(value) => Some(value),
            Self::Unknown { .. } => None,
        }
    }
}

pub(crate) trait Userdata {
    type Record;

    /// A known record with its class and item, and the application that wrote it.
    fn identified(&self) -> Option<(&Self::Record, [Uuid; 2], Option<Uuid>)>;
}

impl Userdata for UserdataDescriptor {
    type Record = ClassUserdata;

    fn identified(&self) -> Option<(&ClassUserdata, [Uuid; 2], Option<Uuid>)> {
        let record = self.known()?;
        let identity = [record.class_uuid, record.item_uuid];
        Some((record, identity, record.application_uuid))
    }
}

impl Userdata for AttributeUserdataDescriptor {
    type Record = AttributeUserdata;

    fn identified(&self) -> Option<(&AttributeUserdata, [Uuid; 2], Option<Uuid>)> {
        let record = self.known()?;
        let identity = [record.class_uuid, record.item_uuid];
        Some((record, identity, record.application_uuid))
    }
}

/// The application that a searched user-data record comes from.
#[derive(Clone, Copy)]
pub(crate) enum UserdataSource {
    Any,
    Stated(Uuid),
    /// Early records state no application.
    StatedOrNone(Uuid),
}

/// The known records of a class and item, in the order of the file.
pub(crate) fn userdata_records<D: Userdata>(
    descriptors: &[D],
    class_uuid: Uuid,
    item_uuid: Uuid,
    source: UserdataSource,
) -> impl DoubleEndedIterator<Item = &D::Record> {
    descriptors
        .iter()
        .filter_map(D::identified)
        .filter(move |(_, identity, application)| {
            *identity == [class_uuid, item_uuid]
                && match source {
                    UserdataSource::Any => true,
                    UserdataSource::Stated(uuid) => *application == Some(uuid),
                    UserdataSource::StatedOrNone(uuid) => {
                        application.is_none_or(|stated| stated == uuid)
                    }
                }
        })
        .map(|(record, _, _)| record)
}

/// The loss of an object that holds more than one user-data record of a class,
/// of which the reader uses the one that `winner` names.
pub(crate) fn repeated_userdata(
    descriptors: &[UserdataDescriptor],
    class_uuid: Uuid,
    object: impl std::fmt::Display,
    winner: &str,
) -> Option<LossNote> {
    let count = userdata_records(descriptors, class_uuid, class_uuid, UserdataSource::Any).count();
    (count > 1).then(|| {
        RhinoLossCode::DuplicateRecordResolved.note(format_args!(
            "{object} has {count} matching userdata records; {winner}"
        ))
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClassDescriptor {
    pub(crate) class_uuid: Uuid,
    pub(crate) class_data_range: Range<usize>,
}

#[derive(Clone, Copy)]
enum ChunkForm {
    Long,
    ShortZero,
}

fn require_chunk(
    chunk: &crate::chunks::Chunk,
    typecode: u32,
    form: ChunkForm,
) -> Result<(), FramingError> {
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

pub(crate) fn require_long(
    chunk: &crate::chunks::Chunk,
    typecode: u32,
) -> Result<(), FramingError> {
    require_chunk(chunk, typecode, ChunkForm::Long)
}

pub(crate) fn require_short_zero(
    chunk: &crate::chunks::Chunk,
    typecode: u32,
) -> Result<(), FramingError> {
    require_chunk(chunk, typecode, ChunkForm::ShortZero)
}

pub(crate) fn parse_class_wrapper(
    bytes: &[u8],
    body: Range<usize>,
    archive: ArchiveVersion,
    warnings: &mut Diagnostics,
) -> Result<ClassDescriptor, FramingError> {
    scan_class_wrapper(bytes, body, archive, warnings, None)
}

pub(crate) fn next_class_wrapper(
    data: &[u8],
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    warnings: &mut Diagnostics,
) -> Result<ClassDescriptor, FramingError> {
    let start = reader.position();
    let wrapper = chunk_at(data, start, reader.end(), archive, false)?;
    let class = parse_class_wrapper(data, start..wrapper.next_offset(), archive, warnings)?;
    reader.advance_past(&wrapper)?;
    Ok(class)
}

pub(crate) fn parse_class_wrapper_with_userdata(
    bytes: &[u8],
    body: Range<usize>,
    archive: ArchiveVersion,
    warnings: &mut Diagnostics,
) -> Result<(ClassDescriptor, Vec<UserdataDescriptor>), FramingError> {
    let mut userdata = Vec::new();
    let descriptor = scan_class_wrapper(bytes, body, archive, warnings, Some(&mut userdata))?;
    Ok((descriptor, userdata))
}

fn scan_class_wrapper(
    bytes: &[u8],
    body: Range<usize>,
    archive: ArchiveVersion,
    warnings: &mut Diagnostics,
    mut retained: Option<&mut Vec<UserdataDescriptor>>,
) -> Result<ClassDescriptor, FramingError> {
    let wrapper = chunk_at(bytes, body.start, body.end, archive, false)?;
    require_long(&wrapper, OPENNURBS_CLASS)?;
    let uuid_chunk = chunk_at(
        bytes,
        wrapper.body().start,
        wrapper.body().end,
        archive,
        true,
    )?;
    require_long(&uuid_chunk, CLASS_UUID)?;
    let class_uuid_bytes = class_uuid_wire(bytes, &uuid_chunk)?;
    if let Some(note) = checksum_note(bytes, &uuid_chunk, &[])? {
        warnings.push_coded(
            crate::loss::RhinoLossCode::IntegrityFailure,
            format_args!("{note}"),
        );
    }
    let class_uuid = Uuid::from_wire(class_uuid_bytes);
    if class_uuid == Uuid::nil() && uuid_chunk.next_offset() == wrapper.body().end {
        return Ok(ClassDescriptor {
            class_uuid,
            class_data_range: uuid_chunk.next_offset()..uuid_chunk.next_offset(),
        });
    }
    let data_chunk = chunk_at(
        bytes,
        uuid_chunk.next_offset(),
        wrapper.body().end,
        archive,
        false,
    )?;
    require_long(&data_chunk, CLASS_DATA)?;
    let mut offset = data_chunk.next_offset();
    let mut end_seen = false;
    while offset < wrapper.body().end {
        let item = chunk_at(bytes, offset, wrapper.body().end, archive, false)?;
        if item.typecode == CLASS_USERDATA {
            let parsed = require_long(&item, CLASS_USERDATA)
                .and_then(|()| parse_userdata(bytes, &item, archive, warnings));
            if let Some(descriptor) = warnings.optional(
                parsed,
                None,
                format_args!("class userdata at {} degraded", item.header_start),
            )? {
                if let Some(values) = retained.as_mut() {
                    values.push(descriptor);
                }
            }
            offset = item.next_offset();
        } else {
            require_short_zero(&item, CLASS_END)?;
            offset = item.next_offset();
            end_seen = true;
            break;
        }
    }
    if !end_seen || offset != wrapper.body().end || wrapper.next_offset() != body.end {
        return Err(FramingError::structural(
            offset,
            "class wrapper has trailing bytes",
        ));
    }
    Ok(ClassDescriptor {
        class_uuid,
        class_data_range: data_chunk.body(),
    })
}

pub(crate) fn parse_userdata(
    bytes: &[u8],
    wrapper: &crate::chunks::Chunk,
    archive: ArchiveVersion,
    warnings: &mut Diagnostics,
) -> Result<UserdataDescriptor, FramingError> {
    let mut reader = BoundedReader::new(bytes, wrapper.body().start, wrapper.body().end)?;
    let packed = reader.u8()?;
    let version = (packed >> 4, packed & 0x0f);
    if version.0 == 1 {
        let class_uuid = uuid(&mut reader)?;
        let item_uuid = uuid(&mut reader)?;
        let copy_count = reader.i32()?;
        let transform_start = reader.position();
        reader.take(128)?;
        let transform_range = transform_start..reader.position();
        let payload = chunk_at(bytes, reader.position(), wrapper.body().end, archive, false)?;
        require_long(&payload, ANONYMOUS)?;
        if let Some(note) = checksum_note(bytes, wrapper, &[payload.range()])? {
            warnings.push_coded(
                crate::loss::RhinoLossCode::IntegrityFailure,
                format_args!("{note}"),
            );
        }
        return Ok(UserdataDescriptor::Known(ClassUserdata {
            range: wrapper.range(),
            version,
            class_uuid,
            item_uuid,
            copy_count,
            transform_range,
            application_uuid: None,
            save_context: None,
            payload_range: payload.body(),
        }));
    }
    if version.0 != 2 {
        return Ok(UserdataDescriptor::UnknownVersion {
            range: wrapper.range(),
            version,
            payload_range: wrapper.body().clone(),
        });
    }
    let header = chunk_at(bytes, reader.position(), wrapper.body().end, archive, false)?;
    require_long(&header, CLASS_USERDATA_HEADER)?;
    if let Some(note) = checksum_note(bytes, &header, &[])? {
        warnings.push_coded(
            crate::loss::RhinoLossCode::IntegrityFailure,
            format_args!("{note}"),
        );
    }
    let mut header_reader = BoundedReader::new(bytes, header.body().start, header.body().end)?;
    let class_uuid = uuid(&mut header_reader)?;
    let item_uuid = uuid(&mut header_reader)?;
    let copy_count = header_reader.i32()?;
    let transform_start = header_reader.position();
    header_reader.take(128)?;
    let transform_range = transform_start..header_reader.position();
    let application_uuid = (version.1 >= 1)
        .then(|| uuid(&mut header_reader))
        .transpose()?;
    let save_context = if version.1 >= 2 {
        let value_offset = header_reader.position();
        let value = header_reader.u8()?;
        if value > 1 {
            return Err(FramingError::structural(
                value_offset,
                "last-saved-as-goo must be encoded as 0 or 1",
            ));
        }
        Some(UserdataSaveContext {
            last_saved_as_goo: value != 0,
            archive_version: header_reader.i32()?,
            writer_version: header_reader.i32()?,
        })
    } else {
        None
    };
    header_reader.skip_remaining()?;
    let payload = chunk_at(
        bytes,
        header.next_offset(),
        wrapper.body().end,
        archive,
        false,
    )?;
    require_long(&payload, ANONYMOUS)?;
    reader.advance_past(&payload)?;
    reader.skip_remaining()?;
    if let Some(note) = checksum_note(bytes, wrapper, &[header.range(), payload.range()])? {
        warnings.push_coded(
            crate::loss::RhinoLossCode::IntegrityFailure,
            format_args!("{note}"),
        );
    }
    Ok(UserdataDescriptor::Known(ClassUserdata {
        range: wrapper.range(),
        version,
        class_uuid,
        item_uuid,
        copy_count,
        transform_range,
        application_uuid,
        save_context,
        payload_range: payload.body(),
    }))
}
