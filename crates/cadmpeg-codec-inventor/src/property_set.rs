// SPDX-License-Identifier: Apache-2.0
//! Bounded OLE property-set streams.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_container::compound::ledger::StreamLedger;
use cadmpeg_container::compound::{CompoundEntry, CompoundSnapshot, CompoundStreamId};
use cadmpeg_core::decode::{u64_from_index, ArenaClass, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::AttributeValue;
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::unknown::part::outcome::PartOutcome;
use cadmpeg_ir::unknown::part::{Cause, Part};

use crate::container::streams::stream_part;

const BYTE_ORDER_LE: u16 = 0xfffe;
// resource-cap: MAX_STREAM_SIZE = 2
const MAX_STREAM_SIZE: usize = 2_097_152;
// resource-cap: MAX_PROPERTIES = 2
const MAX_PROPERTIES: usize = 65_536;
const VT_VECTOR: u16 = 0x1000;
const VT_VARIANT: u16 = 0x000c;

/// `F29F85E0-4FF9-1068-AB91-08002B27B3D9` in stored byte order.
const WINDOWS_SUMMARY_INFORMATION: [u8; 16] = [
    0xe0, 0x85, 0x9f, 0xf2, 0xf9, 0x4f, 0x68, 0x10, 0xab, 0x91, 0x08, 0x00, 0x2b, 0x27, 0xb3, 0xd9,
];

/// `D5CDD502-2E9C-101B-9397-08002B2CF9AE` in stored byte order.
const WINDOWS_DOCUMENT_SUMMARY_INFORMATION: [u8; 16] = [
    0x02, 0xd5, 0xcd, 0xd5, 0x9c, 0x2e, 0x1b, 0x10, 0x93, 0x97, 0x08, 0x00, 0x2b, 0x2c, 0xf9, 0xae,
];

#[derive(Debug)]
pub(crate) struct PropertySetStream<'a> {
    pub(crate) version: u16,
    pub(crate) system_identifier: u32,
    pub(crate) clsid: [u8; 16],
    pub(crate) sections: Vec<Option<PropertySection<'a>>>,
}

#[derive(Debug)]
pub(crate) struct PropertySetDescriptor<'a> {
    pub(crate) stream: CompoundStreamId,
    pub(crate) path: String,
    pub(crate) state: PropertySetState<'a>,
}

#[derive(Debug)]
pub(crate) enum PropertySetState<'a> {
    Parsed(PropertySetStream<'a>),
    Unread,
}

#[derive(Debug)]
pub(crate) struct PropertySection<'a> {
    pub(crate) fmtid: [u8; 16],
    pub(crate) code_page: Option<u16>,
    pub(crate) offsets_ordered: bool,
    pub(crate) code_page_assumed: bool,
    pub(crate) dictionary_entries: usize,
    pub(crate) properties: Vec<Property<'a>>,
}

#[derive(Debug)]
pub(crate) struct Property<'a> {
    pub(crate) id: u32,
    pub(crate) name: Option<String>,
    pub(crate) value: PropertyValue<'a>,
    pub(crate) raw: View<'a>,
}

#[derive(Debug)]
pub(crate) enum PropertyValue<'a> {
    Empty {
        type_code: u16,
    },
    Signed {
        type_code: u16,
        value: i64,
    },
    Unsigned {
        type_code: u16,
        value: u64,
    },
    Float {
        type_code: u16,
        value: f64,
    },
    Bool {
        type_code: u16,
        value: bool,
    },
    Filetime {
        type_code: u16,
        value: u64,
    },
    String {
        type_code: u16,
        value: String,
    },
    Guid {
        type_code: u16,
        value: [u8; 16],
    },
    Binary {
        type_code: u16,
        value: View<'a>,
    },
    Clipboard {
        type_code: u16,
        format: u32,
        data: View<'a>,
    },
    Vector {
        type_code: u16,
        values: Vec<PropertyValue<'a>>,
    },
    Dictionary,
    Unknown {
        type_code: u16,
    },
}

impl PropertyValue<'_> {
    pub(crate) fn scalar_text(&self) -> Option<String> {
        let text = match self {
            Self::Signed { value, .. } => value.to_string(),
            Self::Unsigned { value, .. } => value.to_string(),
            Self::Float { value, .. } if value.is_finite() => value.to_string(),
            Self::Bool { value, .. } => value.to_string(),
            Self::Filetime { value, .. } => value.to_string(),
            Self::String { value, .. } => value.clone(),
            Self::Guid { value, .. } => cadmpeg_core::text::lower_hex(value),
            Self::Empty { .. }
            | Self::Float { .. }
            | Self::Binary { .. }
            | Self::Clipboard { .. }
            | Self::Vector { .. }
            | Self::Dictionary
            | Self::Unknown { .. } => return None,
        };
        Some(text)
    }

    /// The scalar value as a source attribute states it.
    pub(crate) fn attribute_value(&self) -> Option<AttributeValue> {
        match self {
            Self::Signed { value, .. } => Some(AttributeValue::Integer(*value)),
            Self::Unsigned { value, .. } | Self::Filetime { value, .. } => {
                Some(i64::try_from(*value).map_or_else(
                    |_| AttributeValue::String(value.to_string()),
                    AttributeValue::Integer,
                ))
            }
            Self::Float { value, .. } => AttributeValue::float(*value),
            Self::Bool { value, .. } => Some(AttributeValue::Boolean(*value)),
            Self::String { .. }
            | Self::Guid { .. }
            | Self::Empty { .. }
            | Self::Binary { .. }
            | Self::Clipboard { .. }
            | Self::Vector { .. }
            | Self::Dictionary
            | Self::Unknown { .. } => self.scalar_text().map(AttributeValue::String),
        }
    }
}

fn has_property_set_header(bytes: &[u8]) -> bool {
    View::u16_le_at(bytes, 0) == Some(BYTE_ORDER_LE)
        && matches!(View::u16_le_at(bytes, 2), Some(0 | 1))
        && matches!(View::u32_le_at(bytes, 24), Some(1 | 2))
}

/// Whether `path` names a root stream with the name of an OLE property-set
/// stream, which starts with U+0005.
pub(crate) fn is_property_set_name(path: &str) -> bool {
    path.starts_with('\u{5}') && !path.contains('/')
}

pub(crate) fn inventory<'a>(
    ctx: &DecodeContext<'a>,
    snapshot: &CompoundSnapshot<'a>,
    streams: &mut StreamLedger<'a>,
) -> Result<Vec<PropertySetDescriptor<'a>>, CodecError> {
    let mut property_sets = Vec::new();
    for entry in snapshot.entries() {
        let CompoundEntry::Stream(stream) = entry else {
            continue;
        };
        if streams.has_outcome(stream.id()) {
            continue;
        }
        let named = is_property_set_name(stream.path());
        let oversized = stream.logical_size() > u64_from_index(MAX_STREAM_SIZE);
        if !named {
            if stream.logical_size() < 28 || oversized {
                continue;
            }
            let head = snapshot.stream_chunks(stream)?.next();
            if !head.is_some_and(|view| {
                has_property_set_header(view.window())
                    || View::u16_le_at(view.window(), 0) == Some(BYTE_ORDER_LE)
            }) || snapshot.validate_stream(stream).is_err()
            {
                continue;
            }
        }
        let state = if oversized {
            streams.inventory(
                snapshot,
                stream,
                stream_part(stream, "property-set"),
                Some(&property_set_too_large()),
            )?;
            PropertySetState::Unread
        } else {
            let mut sections = Vec::new();
            let parsed = streams.read(
                ctx,
                snapshot,
                stream,
                stream_part(stream, "property-set"),
                |view| {
                    let owner = cadmpeg_ir::stream_name!("inventor:").with_suffix(stream.path());
                    let id = Identity::new(format!(
                        "inventor:property:set#{}",
                        stream.id().directory_id()
                    ))?;
                    walk_property_set(view, |fmtid, offset, slot, frame| {
                        let bytes = frame.as_ref().map_or(slot, |view| view.window());
                        let part = Part::at(
                            "inventor",
                            "property-section",
                            u64_from_index(offset),
                            bytes,
                            [ArenaClass::Model],
                        )
                        .in_stream(owner.clone())
                        .contained_in(id.clone());
                        let (outcome, parsed) = match frame {
                            Ok(section) => match ctx
                                .run_part(|| parse_section(ctx, section, fmtid))?
                            {
                                Ok(parsed) => (PartOutcome::admitted(part), Some(parsed)),
                                Err(error) => {
                                    (PartOutcome::refused(part, Cause::Unreadable, &error), None)
                                }
                            },
                            Err(error) => (PartOutcome::damaged(part, &error), None),
                        };
                        sections.push(outcome);
                        Ok(parsed)
                    })
                },
            )?;
            match parsed {
                Ok(property_set) => {
                    streams.add(sections);
                    PropertySetState::Parsed(property_set)
                }
                Err(_) => PropertySetState::Unread,
            }
        };
        property_sets.push(PropertySetDescriptor {
            stream: stream.id(),
            path: stream.path().into(),
            state,
        });
    }
    Ok(property_sets)
}

fn property_set_too_large() -> CodecError {
    CodecError::NotImplemented(format!(
        "OLE property-set stream exceeds {MAX_STREAM_SIZE} bytes"
    ))
}

pub(crate) fn parse_property_set_stream<'a>(
    ctx: &DecodeContext<'a>,
    source: View<'a>,
) -> Result<PropertySetStream<'a>, CodecError> {
    walk_property_set(source, |fmtid, _, _, frame| {
        parse_section(ctx, frame?, fmtid).map(Some)
    })
}

fn walk_property_set<'a>(
    source: View<'a>,
    mut read: impl FnMut(
        [u8; 16],
        usize,
        &'a [u8],
        Result<View<'a>, CodecError>,
    ) -> Result<Option<PropertySection<'a>>, CodecError>,
) -> Result<PropertySetStream<'a>, CodecError> {
    let bytes = source.window();
    if bytes.len() > MAX_STREAM_SIZE {
        return Err(property_set_too_large());
    }
    let mut cursor = Cursor::new(source, "OLE property-set stream");
    if cursor.u16("byte order")? != BYTE_ORDER_LE {
        return Err(CodecError::Malformed(
            "OLE property-set byte order is not little-endian".into(),
        ));
    }
    let version = cursor.u16("version")?;
    if !matches!(version, 0 | 1) {
        return Err(CodecError::malformed(format_args!(
            "OLE property-set version {version} is invalid"
        )));
    }
    let system_identifier = cursor.u32("system identifier")?;
    let clsid = cursor.array("CLSID")?;
    let section_count = cursor.count("section count", 2)?;
    if section_count == 0 {
        return Err(CodecError::Malformed(
            "OLE property-set stream has no sections".into(),
        ));
    }
    let mut directories = Vec::new();
    let mut fmtids = BTreeSet::new();
    for _ in 0..section_count {
        let fmtid = cursor.array("section FMTID")?;
        if !fmtids.insert(fmtid) {
            return Err(CodecError::Malformed(
                "OLE property-set stream duplicates a section FMTID".into(),
            ));
        }
        directories.push((fmtid, cursor.offset("section offset")?));
    }
    let header_end = cursor.position();
    directories.sort_by_key(|left| left.1);
    if directories.windows(2).any(|pair| pair[0].1 == pair[1].1) {
        return Err(CodecError::malformed(
            "OLE property-set section offsets are duplicated",
        ));
    }
    if let Some((_, first)) = directories.first() {
        if (header_end..=bytes.len()).contains(first) {
            require_zero_range(bytes, header_end, *first, "section gap")?;
        }
    }
    let mut sections = Vec::new();
    for (ordinal, &(fmtid, offset)) in directories.iter().enumerate() {
        let upper = directories
            .get(ordinal + 1)
            .map_or(bytes.len(), |next| next.1.min(bytes.len()));
        let slot = bytes.get(offset..upper).unwrap_or_default();
        let frame = frame_section(source, header_end, offset, upper);
        sections.push(read(fmtid, offset, slot, frame)?);
    }
    Ok(PropertySetStream {
        version,
        system_identifier,
        clsid,
        sections,
    })
}

fn frame_section(
    source: View<'_>,
    header_end: usize,
    offset: usize,
    upper: usize,
) -> Result<View<'_>, CodecError> {
    if offset < header_end || !offset.is_multiple_of(4) || offset > upper {
        return Err(CodecError::malformed(
            "OLE property-set section ranges overlap, escape the stream, or are not aligned",
        ));
    }
    let mut slot = source
        .child(source.start() + offset, source.start() + upper)
        .ok_or_else(|| CodecError::malformed("OLE property-set section view is invalid"))?;
    let size = usize::try_from(crate::reader::u32(&mut slot, "section size")?)
        .map_err(|_| CodecError::malformed("Inventor numeric value exceeds target range"))?;
    let end = offset
        .checked_add(size)
        .filter(|&end| size >= 8 && end <= upper)
        .ok_or_else(|| CodecError::malformed("OLE property-set section range is invalid"))?;
    require_zero_range(source.window(), end, upper, "section padding")?;
    source
        .child(source.start() + offset, source.start() + end)
        .ok_or_else(|| CodecError::malformed("OLE property-set section view is invalid"))
}

fn parse_section<'a>(
    ctx: &DecodeContext<'a>,
    source: View<'a>,
    fmtid: [u8; 16],
) -> Result<PropertySection<'a>, CodecError> {
    let bytes = source.window();
    let mut cursor = Cursor::new(source, "OLE property-set section");
    let size = cursor.offset("size")?;
    if size != bytes.len() {
        return Err(CodecError::Malformed(
            "OLE property-set section size does not match its range".into(),
        ));
    }
    let property_count = cursor.offset("property count")?;
    if property_count > MAX_PROPERTIES {
        if cursor
            .view
            .counted(u64_from_index(property_count), 8)
            .is_none()
        {
            return Err(CodecError::truncated(
                cursor.view.location(),
                "property directory",
            ));
        }
        return Err(CodecError::NotImplemented(format!(
            "OLE property-set section property count {property_count} is above the decoder's bound {MAX_PROPERTIES}"
        )));
    }
    let directory_end = 8_usize
        .checked_add(property_count.checked_mul(8).ok_or_else(|| {
            CodecError::Malformed("OLE property directory length overflows".into())
        })?)
        .ok_or_else(|| CodecError::Malformed("OLE property directory range overflows".into()))?;
    // The directory is read entry by entry below, so the window states its own
    // bound: a directory the section cannot hold stops at the entry that runs
    // out of bytes.
    let mut ids = BTreeSet::new();
    let mut directory = Vec::new();
    for _ in 0..property_count {
        let id = cursor.u32("property id")?;
        if !ids.insert(id) {
            return Err(CodecError::malformed(format_args!(
                "OLE property set duplicates property id {id}"
            )));
        }
        let offset = cursor.offset("property offset")?;
        if offset < directory_end || offset % 4 != 0 {
            return Err(CodecError::malformed(format_args!(
                "OLE property {id} has an invalid offset"
            )));
        }
        directory.push((offset, id));
    }
    let offsets_ordered = directory.windows(2).all(|pair| pair[0].0 < pair[1].0);
    directory.sort_unstable_by(Ord::cmp);
    for pair in directory.windows(2) {
        if pair[0].0 == pair[1].0 {
            return Err(CodecError::Malformed(
                "OLE properties have duplicate offsets".into(),
            ));
        }
    }
    if let Some((offset, _)) = directory.first() {
        require_zero_range(bytes, directory_end, *offset, "property-directory gap")?;
    }
    let ranges = directory
        .iter()
        .enumerate()
        .map(|(index, (start, id))| {
            let end = directory
                .get(index + 1)
                .map_or(bytes.len(), |(offset, _)| *offset);
            if end > bytes.len() || *start >= end {
                return Err(CodecError::malformed(format_args!(
                    "OLE property {id} range is invalid"
                )));
            }
            Ok((*id, *start, end))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let code_page = ranges
        .iter()
        .find(|(id, _, _)| *id == 1)
        .map(|(_, start, end)| parse_code_page(child(source, *start, *end, "code-page property")?))
        .transpose()?;
    let names = ranges
        .iter()
        .find(|(id, _, _)| *id == 0)
        .map(|(_, start, end)| {
            parse_dictionary(
                ctx,
                child(source, *start, *end, "property dictionary")?,
                code_page,
                fmtid,
            )
        })
        .transpose()?
        .unwrap_or_default();
    let mut properties = Vec::new();
    for (id, start, end) in ranges {
        let raw = source
            .child(source.start() + start, source.start() + end)
            .ok_or_else(|| CodecError::Malformed("OLE property view is invalid".into()))?;
        let value = if id == 0 {
            PropertyValue::Dictionary
        } else {
            parse_typed_value(ctx, raw, code_page)?
        };
        let name = names.get(&id).cloned();
        properties.push(Property {
            id,
            name,
            value,
            raw,
        });
    }
    let code_page_assumed = code_page.is_none()
        && (!names.is_empty()
            || properties
                .iter()
                .any(|property| uses_code_page(&property.value)));
    properties.sort_by_key(|left| left.id);
    Ok(PropertySection {
        fmtid,
        code_page,
        offsets_ordered,
        dictionary_entries: names.len(),
        code_page_assumed,
        properties,
    })
}

fn uses_code_page(value: &PropertyValue<'_>) -> bool {
    match value {
        PropertyValue::String {
            type_code: 0x001e | 0x0008,
            ..
        } => true,
        PropertyValue::Vector { values, .. } => values.iter().any(uses_code_page),
        _ => false,
    }
}

fn parse_code_page(source: View<'_>) -> Result<u16, CodecError> {
    let mut cursor = Cursor::new(source, "OLE code-page property");
    if cursor.u16("type")? != 2 || cursor.u16("type padding")? != 0 {
        return Err(CodecError::Malformed(
            "OLE code-page property is not a padded VT_I2".into(),
        ));
    }
    let code_page = cursor.u16("value")?;
    if cursor.u16("value padding")? != 0 {
        return Err(CodecError::Malformed(
            "OLE code-page property padding is nonzero".into(),
        ));
    }
    cursor.zero_finish()?;
    Ok(code_page)
}

/// Code page 1252 on the two Windows summary sections stores each dictionary
/// entry packed. Every other section pads the entry to four bytes.
fn dictionary_is_packed(fmtid: [u8; 16], code_page: Option<u16>) -> bool {
    code_page == Some(1252)
        && (fmtid == WINDOWS_SUMMARY_INFORMATION || fmtid == WINDOWS_DOCUMENT_SUMMARY_INFORMATION)
}

fn parse_dictionary(
    ctx: &DecodeContext<'_>,
    source: View<'_>,
    code_page: Option<u16>,
    fmtid: [u8; 16],
) -> Result<BTreeMap<u32, String>, CodecError> {
    let mut cursor = Cursor::new(source, "OLE property dictionary");
    let count = cursor.bounded("entry count", MAX_PROPERTIES)?;
    let packed = dictionary_is_packed(fmtid, code_page);
    let mut names = BTreeMap::new();
    let mut folded_names = BTreeSet::new();
    for _ in 0..count {
        let id = cursor.u32("entry id")?;
        let size = cursor.count("entry string size", MAX_STREAM_SIZE)?;
        let name = cursor.code_page_string(ctx, size, code_page, "entry name")?;
        if id == 0 || names.insert(id, name.clone()).is_some() {
            return Err(CodecError::Malformed(
                "OLE property dictionary duplicates or names a reserved id".into(),
            ));
        }
        if !folded_names.insert(name.to_uppercase()) {
            return Err(CodecError::Malformed(
                "OLE property dictionary duplicates a name".into(),
            ));
        }
        if !packed {
            cursor.align4("entry padding")?;
        }
    }
    cursor.zero_finish()?;
    Ok(names)
}

fn parse_typed_value<'a>(
    ctx: &DecodeContext<'_>,
    raw: View<'a>,
    code_page: Option<u16>,
) -> Result<PropertyValue<'a>, CodecError> {
    let mut cursor = Cursor::new(raw, "OLE typed property");
    let type_code = cursor.u16("type")?;
    if cursor.u16("type padding")? != 0 {
        return Err(CodecError::Malformed(
            "OLE typed-property padding is nonzero".into(),
        ));
    }
    let value = if type_code & VT_VECTOR != 0 {
        parse_vector(ctx, raw, &mut cursor, type_code & !VT_VECTOR, code_page)?
    } else {
        parse_scalar(ctx, raw, &mut cursor, type_code, code_page, true)?
    };
    cursor.zero_finish()?;
    Ok(value)
}

fn parse_vector<'a>(
    ctx: &DecodeContext<'_>,
    raw: View<'a>,
    cursor: &mut Cursor<'a>,
    element_type: u16,
    code_page: Option<u16>,
) -> Result<PropertyValue<'a>, CodecError> {
    let count = cursor.bounded("vector element count", MAX_PROPERTIES)?;
    let mut values = Vec::new();
    for _ in 0..count {
        if element_type == VT_VARIANT {
            let nested_type = cursor.u16("variant type")?;
            if cursor.u16("variant type padding")? != 0 {
                return Err(CodecError::Malformed(
                    "OLE vector variant padding is nonzero".into(),
                ));
            }
            values.push(parse_scalar(
                ctx,
                raw,
                cursor,
                nested_type,
                code_page,
                true,
            )?);
        } else {
            values.push(parse_scalar(
                ctx,
                raw,
                cursor,
                element_type,
                code_page,
                false,
            )?);
        }
    }
    cursor.align4("vector padding")?;
    Ok(PropertyValue::Vector {
        type_code: element_type | VT_VECTOR,
        values,
    })
}

enum ScalarType {
    Empty,
    I2,
    I4,
    R4,
    R8,
    I8,
    Bool,
    I1,
    Ui1,
    Ui2,
    Ui4,
    Ui8,
    CodePageString,
    UnicodeString,
    Filetime,
    Binary,
    Clipboard,
    Guid,
    Unknown,
}

impl ScalarType {
    fn from_code(type_code: u16) -> Self {
        match type_code {
            0x0000 | 0x0001 => Self::Empty,
            0x0002 => Self::I2,
            0x0003 | 0x0016 | 0x000a => Self::I4,
            0x0004 => Self::R4,
            0x0005 | 0x0007 => Self::R8,
            0x0006 | 0x0014 => Self::I8,
            0x000b => Self::Bool,
            0x0010 => Self::I1,
            0x0011 => Self::Ui1,
            0x0012 => Self::Ui2,
            0x0013 | 0x0017 => Self::Ui4,
            0x0015 => Self::Ui8,
            0x001e | 0x0008 => Self::CodePageString,
            0x001f => Self::UnicodeString,
            0x0040 => Self::Filetime,
            0x0041 | 0x0046 => Self::Binary,
            0x0047 => Self::Clipboard,
            0x0048 => Self::Guid,
            _ => Self::Unknown,
        }
    }

    fn kind_name(&self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::I2 | Self::I4 | Self::I8 | Self::I1 => "signed",
            Self::R4 | Self::R8 => "float",
            Self::Bool => "bool",
            Self::Ui1 | Self::Ui2 | Self::Ui4 | Self::Ui8 => "unsigned",
            Self::CodePageString | Self::UnicodeString => "string",
            Self::Filetime => "filetime",
            Self::Binary => "binary",
            Self::Clipboard => "clipboard",
            Self::Guid => "guid",
            Self::Unknown => "unknown",
        }
    }
}

/// The property kind selected by the OLE type code.
pub(crate) fn property_kind_name(type_code: u16) -> &'static str {
    if type_code & VT_VECTOR != 0 {
        "vector"
    } else {
        ScalarType::from_code(type_code).kind_name()
    }
}

fn parse_scalar<'a>(
    ctx: &DecodeContext<'_>,
    raw: View<'a>,
    cursor: &mut Cursor<'a>,
    type_code: u16,
    code_page: Option<u16>,
    padded: bool,
) -> Result<PropertyValue<'a>, CodecError> {
    let value = match ScalarType::from_code(type_code) {
        ScalarType::Empty => PropertyValue::Empty { type_code },
        ScalarType::I2 => PropertyValue::Signed {
            type_code,
            value: i64::from(cursor.i16("VT_I2")?),
        },
        ScalarType::I4 => PropertyValue::Signed {
            type_code,
            value: i64::from(cursor.i32("VT_I4")?),
        },
        ScalarType::R4 => PropertyValue::Float {
            type_code,
            value: f64::from(f32::from_bits(cursor.u32("VT_R4")?)),
        },
        ScalarType::R8 => PropertyValue::Float {
            type_code,
            value: f64::from_bits(cursor.u64("VT_R8")?),
        },
        ScalarType::I8 => PropertyValue::Signed {
            type_code,
            value: cursor.i64("VT_I8")?,
        },
        ScalarType::Bool => {
            let value = cursor.i16("VT_BOOL")?;
            if !matches!(value, 0 | -1) {
                return Err(CodecError::Malformed(
                    "OLE VT_BOOL is neither false nor true".into(),
                ));
            }
            PropertyValue::Bool {
                type_code,
                value: value != 0,
            }
        }
        ScalarType::I1 => PropertyValue::Signed {
            type_code,
            value: i64::from(cursor.u8("VT_I1")?.cast_signed()),
        },
        ScalarType::Ui1 => PropertyValue::Unsigned {
            type_code,
            value: u64::from(cursor.u8("VT_UI1")?),
        },
        ScalarType::Ui2 => PropertyValue::Unsigned {
            type_code,
            value: u64::from(cursor.u16("VT_UI2")?),
        },
        ScalarType::Ui4 => PropertyValue::Unsigned {
            type_code,
            value: u64::from(cursor.u32("VT_UI4")?),
        },
        ScalarType::Ui8 => PropertyValue::Unsigned {
            type_code,
            value: cursor.u64("VT_UI8")?,
        },
        ScalarType::CodePageString => {
            let size = cursor.count("code-page string size", MAX_STREAM_SIZE)?;
            let value = cursor.code_page_string(ctx, size, code_page, "string")?;
            cursor.align4("string padding")?;
            PropertyValue::String { type_code, value }
        }
        ScalarType::UnicodeString => {
            let count = cursor.count("Unicode string length", MAX_STREAM_SIZE / 2)?;
            let value = cursor.unicode_string(ctx, count, "Unicode string")?;
            cursor.align4("Unicode string padding")?;
            PropertyValue::String { type_code, value }
        }
        ScalarType::Filetime => PropertyValue::Filetime {
            type_code,
            value: cursor.u64("FILETIME")?,
        },
        ScalarType::Binary => {
            let size = cursor.count("BLOB size", MAX_STREAM_SIZE)?;
            let start = cursor.position();
            cursor.take(size, "BLOB")?;
            let value = PropertyValue::Binary {
                type_code,
                value: child(raw, start, cursor.position(), "BLOB")?,
            };
            cursor.align4("BLOB padding")?;
            value
        }
        ScalarType::Clipboard => {
            let size = cursor.count("clipboard size", MAX_STREAM_SIZE)?;
            if size < 4 {
                return Err(CodecError::Malformed(
                    "OLE clipboard property is shorter than its format field".into(),
                ));
            }
            let format = cursor.u32("clipboard format")?;
            let start = cursor.position();
            cursor.take(size - 4, "clipboard data")?;
            let value = PropertyValue::Clipboard {
                type_code,
                format,
                data: child(raw, start, cursor.position(), "clipboard data")?,
            };
            cursor.align4("clipboard padding")?;
            value
        }
        ScalarType::Guid => PropertyValue::Guid {
            type_code,
            value: cursor.array("CLSID")?,
        },
        ScalarType::Unknown => {
            cursor.skip_to_end();
            PropertyValue::Unknown { type_code }
        }
    };
    if padded && !matches!(type_code, 0x0000 | 0x0001) {
        cursor.align4("scalar padding")?;
    }
    Ok(value)
}

fn child<'a>(raw: View<'a>, start: usize, end: usize, field: &str) -> Result<View<'a>, CodecError> {
    raw.child(raw.start() + start, raw.start() + end)
        .ok_or_else(|| CodecError::malformed(format_args!("OLE {field} view is invalid")))
}

fn require_zero_range(
    bytes: &[u8],
    start: usize,
    end: usize,
    field: &str,
) -> Result<(), CodecError> {
    let gap = bytes.get(start..end).ok_or_else(|| {
        CodecError::malformed(format_args!("OLE property-set {field} is invalid"))
    })?;
    if gap.iter().any(|byte| *byte != 0) {
        return Err(CodecError::malformed(format_args!(
            "OLE property-set {field} is nonzero"
        )));
    }
    Ok(())
}

fn decode_code_page(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    code_page: Option<u16>,
) -> Result<String, CodecError> {
    if code_page == Some(1200) {
        if !bytes.len().is_multiple_of(2) {
            return Err(CodecError::Malformed(
                "OLE Unicode code-page string has an odd byte length".into(),
            ));
        }
        let value =
            ctx.utf16le_text(bytes, bytes.len() / 2, false, "retain OLE property string")?;
        return require_and_remove_null(value, "OLE Unicode code-page string");
    }
    let (content, had_null) = bytes
        .strip_suffix(&[0])
        .map_or((bytes, false), |content| (content, true));
    if !bytes.is_empty() && !had_null {
        return Err(CodecError::Malformed(
            "OLE code-page string has no null terminator".into(),
        ));
    }
    let page = code_page.unwrap_or(1252);
    let Some(encoding) = encoding_for_code_page(page) else {
        return Err(CodecError::NotImplemented(format!(
            "OLE code page {page} is not implemented"
        )));
    };
    let (decoded, _, malformed) = encoding.decode(content);
    if malformed {
        return Err(CodecError::malformed(format_args!(
            "OLE code-page {page} string is malformed"
        )));
    }
    Ok(decoded.into_owned())
}

fn encoding_for_code_page(code_page: u16) -> Option<&'static encoding_rs::Encoding> {
    let label = match code_page {
        65001 => "utf-8",
        874 => "windows-874",
        932 => "shift_jis",
        936 => "gbk",
        949 => "euc-kr",
        950 => "big5",
        1250 => "windows-1250",
        1251 => "windows-1251",
        1252 => "windows-1252",
        1253 => "windows-1253",
        1254 => "windows-1254",
        1255 => "windows-1255",
        1256 => "windows-1256",
        1257 => "windows-1257",
        1258 => "windows-1258",
        _ => return None,
    };
    encoding_rs::Encoding::for_label(label.as_bytes())
}

fn require_and_remove_null(mut value: String, field: &str) -> Result<String, CodecError> {
    if value.is_empty() {
        return Ok(value);
    }
    if !value.ends_with('\0') {
        return Err(CodecError::malformed(format_args!(
            "{field} has no null terminator"
        )));
    }
    value.truncate(value.len() - 1);
    Ok(value)
}

struct Cursor<'a> {
    view: View<'a>,
    scope: &'static str,
}

impl<'a> Cursor<'a> {
    const fn new(view: View<'a>, scope: &'static str) -> Self {
        Self { view, scope }
    }

    fn position(&self) -> usize {
        self.view.read_len()
    }

    fn skip_to_end(&mut self) {
        self.view.seek_to_end();
    }

    fn take(&mut self, len: usize, field: &'static str) -> Result<&'a [u8], CodecError> {
        crate::reader::take(&mut self.view, len, field)
    }

    fn u8(&mut self, field: &'static str) -> Result<u8, CodecError> {
        crate::reader::u8(&mut self.view, field)
    }

    fn u16(&mut self, field: &'static str) -> Result<u16, CodecError> {
        crate::reader::u16(&mut self.view, field)
    }

    fn i16(&mut self, field: &'static str) -> Result<i16, CodecError> {
        crate::reader::i16(&mut self.view, field)
    }

    fn u32(&mut self, field: &'static str) -> Result<u32, CodecError> {
        crate::reader::u32(&mut self.view, field)
    }

    fn i32(&mut self, field: &'static str) -> Result<i32, CodecError> {
        crate::reader::i32(&mut self.view, field)
    }

    fn u64(&mut self, field: &'static str) -> Result<u64, CodecError> {
        crate::reader::u64(&mut self.view, field)
    }

    fn i64(&mut self, field: &'static str) -> Result<i64, CodecError> {
        crate::reader::i64(&mut self.view, field)
    }

    fn array<const N: usize>(&mut self, field: &'static str) -> Result<[u8; N], CodecError> {
        crate::reader::array(&mut self.view, field)
    }

    fn count(&mut self, field: &'static str, maximum: usize) -> Result<usize, CodecError> {
        let value = self.offset(field)?;
        if value > maximum {
            return Err(CodecError::malformed(format_args!(
                "{} {field} exceeds {maximum}",
                self.scope
            )));
        }
        Ok(value)
    }

    /// A count that the format does not bound and the decoder caps at
    /// `maximum`: a larger count is a form the decoder does not read.
    fn bounded(&mut self, field: &'static str, maximum: usize) -> Result<usize, CodecError> {
        let value = self.offset(field)?;
        if value > maximum {
            return Err(CodecError::NotImplemented(format!(
                "{} {field} {value} is above the decoder's bound {maximum}",
                self.scope
            )));
        }
        Ok(value)
    }

    fn offset(&mut self, field: &'static str) -> Result<usize, CodecError> {
        usize::try_from(self.u32(field)?)
            .map_err(|_| CodecError::malformed(format_args!("{} {field} is too large", self.scope)))
    }

    fn align4(&mut self, field: &'static str) -> Result<(), CodecError> {
        let padding = (4 - self.position() % 4) % 4;
        if self.take(padding, field)?.iter().any(|byte| *byte != 0) {
            return Err(CodecError::malformed(format_args!(
                "{} {field} is nonzero",
                self.scope
            )));
        }
        Ok(())
    }

    fn code_page_string(
        &mut self,
        ctx: &DecodeContext<'_>,
        size: usize,
        code_page: Option<u16>,
        field: &'static str,
    ) -> Result<String, CodecError> {
        let byte_len = if code_page == Some(1200) {
            size.checked_mul(2).ok_or_else(|| {
                CodecError::malformed(format_args!("{} {field} length overflows", self.scope))
            })?
        } else {
            size
        };
        decode_code_page(ctx, self.take(byte_len, field)?, code_page)
    }

    fn unicode_string(
        &mut self,
        ctx: &DecodeContext<'_>,
        count: usize,
        field: &'static str,
    ) -> Result<String, CodecError> {
        let value = crate::reader::utf16_text(
            ctx,
            &mut self.view,
            count,
            field,
            "retain OLE Unicode property string",
        )?;
        require_and_remove_null(value, field)
    }

    fn zero_finish(self) -> Result<(), CodecError> {
        if self
            .view
            .window()
            .get(self.position()..)
            .is_some_and(|rest| rest.iter().all(|byte| *byte == 0))
        {
            Ok(())
        } else {
            Err(CodecError::malformed(format_args!(
                "{} has nonzero trailing bytes",
                self.scope
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_container::compound::CompoundSnapshot;
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};

    use crate::test_support::truncation::assert_located_truncations;
    use crate::test_support::truncation::located_truncation;

    use super::{
        has_property_set_header, parse_dictionary, parse_property_set_stream, Cursor,
        PropertySetStream, PropertyValue, BYTE_ORDER_LE,
    };
    use cadmpeg_core::decode::{DecodeContext, View};
    use cadmpeg_core::CodecError;

    #[test]
    fn malformed_property_set_remains_an_inventory_entry() {
        let mut bytes = crate::test_support::test_fixtures::fixture_with_ufrx(&[0xfe, 0xff]);
        crate::test_support::test_fixtures::rename_root_stream(&mut bytes, "ZProperty");
        let arena = DecodeArena::new();
        let (setup, root) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
                .expect("compound input fits service policy");
        let snapshot = CompoundSnapshot::new(&setup, root).expect("synthetic compound parses");
        let inventory = super::inventory(&setup, &snapshot, &mut super::StreamLedger::default())
            .expect("malformed property set remains an inventory entry");
        assert!(matches!(
            inventory.first().map(|entry| &entry.state),
            Some(super::PropertySetState::Unread)
        ));
    }

    #[test]
    fn dictionary_names_decode() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        bytes.extend_from_slice(&2_u32.to_le_bytes());
        bytes.extend_from_slice(&4_u32.to_le_bytes());
        for unit in "abc\0".encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        let arena = DecodeArena::new();
        let (service, root) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
                .expect("build the decode context");
        assert_eq!(
            parse_dictionary(&service, root, Some(1200), [0; 16])
                .expect("dictionary admitted")
                .get(&2)
                .map(String::as_str),
            Some("abc")
        );
    }

    /// Two packed names, a code page of 1252, and two integer properties.
    fn packed_summary_section() -> Vec<u8> {
        let mut bytes = vec![0; 4];
        bytes.extend_from_slice(&4_u32.to_le_bytes());
        for (id, offset) in [(1_u32, 40_u32), (0, 48), (2, 84), (3, 92)] {
            bytes.extend_from_slice(&id.to_le_bytes());
            bytes.extend_from_slice(&offset.to_le_bytes());
        }
        bytes.extend_from_slice(&2_u16.to_le_bytes());
        bytes.extend_from_slice(&0_u16.to_le_bytes());
        bytes.extend_from_slice(&1252_u16.to_le_bytes());
        bytes.extend_from_slice(&0_u16.to_le_bytes());
        bytes.extend_from_slice(&2_u32.to_le_bytes());
        bytes.extend_from_slice(&2_u32.to_le_bytes());
        bytes.extend_from_slice(&6_u32.to_le_bytes());
        bytes.extend_from_slice(b"Title\0");
        bytes.extend_from_slice(&3_u32.to_le_bytes());
        bytes.extend_from_slice(&8_u32.to_le_bytes());
        bytes.extend_from_slice(b"Subject\0");
        bytes.extend_from_slice(&[0, 0]);
        for _ in 0..2 {
            bytes.extend_from_slice(&3_u16.to_le_bytes());
            bytes.extend_from_slice(&0_u16.to_le_bytes());
            bytes.extend_from_slice(&0_u32.to_le_bytes());
        }
        let size = u32::try_from(bytes.len()).expect("section size fits");
        bytes[..4].copy_from_slice(&size.to_le_bytes());
        bytes
    }

    #[test]
    fn packed_windows_summary_dictionary_names_its_entries() {
        let bytes = packed_summary_section();
        assert_eq!(bytes.len(), 100);
        let admit = |fmtid: [u8; 16]| {
            let arena = DecodeArena::new();
            let (ctx, root) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
                    .expect("synthetic section fits policy");
            let section = super::parse_section(&ctx, root, fmtid).expect("packed dictionary");
            assert_eq!(section.code_page, Some(1252));
            assert_eq!(section.dictionary_entries, 2);
            assert_eq!(section.properties[2].name.as_deref(), Some("Title"));
            assert_eq!(section.properties[3].name.as_deref(), Some("Subject"));
        };
        admit(super::WINDOWS_SUMMARY_INFORMATION);
        admit(super::WINDOWS_DOCUMENT_SUMMARY_INFORMATION);

        let reject = |fmtid: [u8; 16]| {
            let arena = DecodeArena::new();
            let (ctx, root) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
                    .expect("synthetic section fits policy");
            let error = super::parse_section(&ctx, root, fmtid).expect_err("alignment required");
            assert!(matches!(
                error,
                CodecError::Malformed(detail) if detail.contains("entry padding")
            ));
        };
        reject([0; 16]);
        // Code page 1252 on another FMTID still pads each entry.
        reject([
            0x05, 0xd5, 0xcd, 0xd5, 0x9c, 0x2e, 0x1b, 0x10, 0x93, 0x97, 0x08, 0x00, 0x2b, 0x2c,
            0xf9, 0xae,
        ]);
    }

    #[test]
    fn utf16_dictionary_rejects_nonzero_padding() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        bytes.extend_from_slice(&2_u32.to_le_bytes());
        bytes.extend_from_slice(&3_u32.to_le_bytes());
        for unit in "ab\0".encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes.extend_from_slice(&[1, 0]);
        let arena = DecodeArena::new();
        let (service, root) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
                .expect("build the decode context");
        let error = parse_dictionary(
            &service,
            root,
            Some(1200),
            super::WINDOWS_SUMMARY_INFORMATION,
        )
        .expect_err("utf-16 dictionary padding stays aligned");
        assert!(matches!(
            error,
            CodecError::Malformed(detail) if detail.contains("entry padding")
        ));
    }

    #[test]
    fn absent_code_page_retains_text_and_marks_the_assumption() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&28_u32.to_le_bytes());
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        bytes.extend_from_slice(&7_u32.to_le_bytes());
        bytes.extend_from_slice(&16_u32.to_le_bytes());
        bytes.extend_from_slice(&30_u32.to_le_bytes());
        bytes.extend_from_slice(&2_u32.to_le_bytes());
        bytes.extend_from_slice(&[0x80, 0, 0, 0]);
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
            .expect("synthetic section fits policy");
        let section = super::parse_section(&ctx, root, [0; 16]).expect("section parses");
        assert!(section.code_page_assumed);
        assert_eq!(section.code_page, None);
        assert_eq!(
            section.properties[0].value.scalar_text().as_deref(),
            Some("€")
        );
    }

    #[test]
    fn absent_code_page_does_not_mark_unicode_text() {
        let bytes = fixture();
        with_parse(&bytes, |parsed| {
            assert!(
                !parsed.expect("section parses").sections[0]
                    .as_ref()
                    .expect("section exists")
                    .code_page_assumed
            );
        });
        assert!(!super::uses_code_page(&PropertyValue::String {
            type_code: 31,
            value: "synthetic".into(),
        }));
        assert!(super::uses_code_page(&PropertyValue::Vector {
            type_code: 0x101e,
            values: vec![PropertyValue::String {
                type_code: 30,
                value: "synthetic".into()
            }],
        }));
    }

    #[test]
    fn unsupported_code_page_is_not_implemented() {
        let bytes = [0];
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
            .expect("build the decode context");
        let error = Cursor::new(root, "OLE code-page string")
            .code_page_string(&ctx, 1, Some(65000), "value")
            .expect_err("unsupported code page");
        assert!(matches!(
            error,
            CodecError::NotImplemented(detail) if detail == "OLE code page 65000 is not implemented"
        ));
    }

    #[test]
    fn code_page_string_decodes() {
        let bytes = [0x80, 0];
        let arena = DecodeArena::new();
        let (service, root) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
                .expect("build the decode context");
        assert_eq!(
            Cursor::new(root, "OLE code-page string")
                .code_page_string(&service, 2, Some(1252), "value")
                .expect("code-page string admitted"),
            "€"
        );
    }

    #[test]
    fn unicode_property_string_decodes() {
        let bytes = [b'A', 0, 0, 0];
        let arena = DecodeArena::new();
        let (service, root) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
                .expect("build the decode context");
        assert_eq!(
            Cursor::new(root, "OLE Unicode property")
                .unicode_string(&service, 2, "value")
                .expect("Unicode string admitted"),
            "A"
        );
    }

    #[test]
    fn scalar_text_copies_text_and_formats_numbers() {
        let text = PropertyValue::String {
            type_code: 30,
            value: "scalar".into(),
        };
        let number = PropertyValue::Signed {
            type_code: 3,
            value: -42,
        };
        assert_eq!(text.scalar_text(), Some("scalar".into()));
        assert_eq!(number.scalar_text(), Some("-42".into()));
    }

    #[test]
    fn property_set_parses_unicode_metadata_and_preview_blob() {
        let bytes = fixture();
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic property set fits policy");
        let parsed = parse_property_set_stream(&ctx, root).expect("property set parses");
        assert_eq!(parsed.sections.len(), 1);
        let section = parsed.sections[0].as_ref().expect("read section");
        assert_eq!(section.code_page, Some(1200));
        assert!(matches!(
            &section.properties[1].value,
            PropertyValue::String { value, .. } if value == "Synthetic title"
        ));
        assert!(matches!(
            &section.properties[2].value,
            PropertyValue::Binary { value, .. } if value.window().starts_with(b"\x89PNG\r\n\x1a\n")
        ));
    }

    #[test]
    fn property_set_rejects_duplicate_ids_and_trailing_bytes() {
        let mut duplicate = fixture();
        duplicate[60..64].copy_from_slice(&1_u32.to_le_bytes());
        with_parse(&duplicate, |result| assert!(result.is_err()));

        let mut trailing = fixture();
        trailing.push(1);
        with_parse(&trailing, |result| assert!(result.is_err()));
    }

    #[test]
    fn header_probe_requires_version_and_section_count() {
        let bytes = fixture();
        assert!(has_property_set_header(&bytes));
        assert!(!has_property_set_header(&bytes[..20]));
        assert!(!has_property_set_header(b"not a property set"));
    }

    #[test]
    fn property_set_retains_noncanonical_directory_order() {
        let mut bytes = fixture();
        let first: [u8; 8] = bytes[56..64].try_into().expect("first directory entry");
        let second: [u8; 8] = bytes[64..72].try_into().expect("second directory entry");
        bytes[56..64].copy_from_slice(&second);
        bytes[64..72].copy_from_slice(&first);
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic property set fits policy");
        let parsed = parse_property_set_stream(&ctx, root).expect("unordered directory parses");
        assert!(
            !parsed.sections[0]
                .as_ref()
                .expect("read section")
                .offsets_ordered
        );
    }

    #[test]
    fn a_truncated_property_set_read_is_located_and_names_its_field() {
        let empty: &[u8] = &[];
        let scope = "OLE property-set stream";
        assert_located_truncations([
            (
                "byte order",
                located_truncation(
                    Cursor::new(View::over_retained(empty), scope).u16("byte order"),
                ),
            ),
            (
                "property id",
                located_truncation(
                    Cursor::new(View::over_retained(empty), scope).u32("property id"),
                ),
            ),
            (
                "VT_I8",
                located_truncation(Cursor::new(View::over_retained(empty), scope).i64("VT_I8")),
            ),
            (
                "CLSID",
                located_truncation(
                    Cursor::new(View::over_retained(empty), scope).array::<16>("CLSID"),
                ),
            ),
            (
                "BLOB",
                located_truncation(Cursor::new(View::over_retained(empty), scope).take(4, "BLOB")),
            ),
        ]);
    }

    #[test]
    fn a_truncated_unicode_property_string_is_located_and_names_its_field() {
        let arena = DecodeArena::new();
        let bytes = [0x41, 0x00];
        let text = match DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default()) {
            Ok((ctx, root)) => located_truncation(
                Cursor::new(root, "OLE typed property").unicode_string(&ctx, 4, "Unicode string"),
            ),
            Err(error) => error.to_string(),
        };
        assert_eq!(text, "Truncated Unicode string at offset 0");
    }

    /// A one-section stream header naming `offset` as the section's start.
    fn one_section_header(offset: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&BYTE_ORDER_LE.to_le_bytes());
        bytes.extend_from_slice(&0_u16.to_le_bytes());
        bytes.extend_from_slice(&0x0002_0006_u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 16]);
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        bytes.extend_from_slice(&FMTID_SUMMARY);
        bytes.extend_from_slice(&offset.to_le_bytes());
        bytes
    }

    #[test]
    fn a_truncated_section_size_is_located_and_names_its_field() {
        let mut bytes = one_section_header(48);
        bytes.extend_from_slice(&[0, 0]);
        with_parse(&bytes, |parsed| {
            assert_eq!(
                located_truncation(parsed),
                "Truncated section size at offset 48"
            );
        });
    }

    #[test]
    fn a_property_directory_the_section_cannot_hold_is_located_and_names_its_field() {
        let mut bytes = one_section_header(48);
        bytes.extend_from_slice(&16_u32.to_le_bytes());
        bytes.extend_from_slice(&100_u32.to_le_bytes());
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        bytes.extend_from_slice(&808_u32.to_le_bytes());
        with_parse(&bytes, |parsed| {
            assert_eq!(
                located_truncation(parsed),
                "Truncated property id at offset 64"
            );
        });
    }

    fn with_parse(bytes: &[u8], test: impl FnOnce(Result<PropertySetStream<'_>, CodecError>)) {
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default())
            .expect("synthetic property set fits policy");
        test(parse_property_set_stream(&ctx, root));
    }

    fn fixture() -> Vec<u8> {
        let title = typed_lpwstr("Synthetic title");
        let preview = typed_blob(b"\x89PNG\r\n\x1a\nsynthetic");
        let directory_len = 8 + 3 * 8;
        let code_page_offset = directory_len;
        let title_offset = code_page_offset + 8;
        let preview_offset = title_offset + title.len();
        let section_size = preview_offset + preview.len();

        let mut bytes = Vec::new();
        bytes.extend_from_slice(&BYTE_ORDER_LE.to_le_bytes());
        bytes.extend_from_slice(&0_u16.to_le_bytes());
        bytes.extend_from_slice(&0x0002_0006_u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 16]);
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        bytes.extend_from_slice(&FMTID_SUMMARY);
        bytes.extend_from_slice(&48_u32.to_le_bytes());
        bytes.extend_from_slice(
            &(u32::try_from(section_size).expect("fixture value fits u32")).to_le_bytes(),
        );
        bytes.extend_from_slice(&3_u32.to_le_bytes());
        for (id, offset) in [
            (1_u32, code_page_offset),
            (2, title_offset),
            (17, preview_offset),
        ] {
            bytes.extend_from_slice(&id.to_le_bytes());
            bytes.extend_from_slice(
                &(u32::try_from(offset).expect("fixture value fits u32")).to_le_bytes(),
            );
        }
        bytes.extend_from_slice(&2_u16.to_le_bytes());
        bytes.extend_from_slice(&0_u16.to_le_bytes());
        bytes.extend_from_slice(&1200_u16.to_le_bytes());
        bytes.extend_from_slice(&0_u16.to_le_bytes());
        bytes.extend_from_slice(&title);
        bytes.extend_from_slice(&preview);
        bytes
    }

    fn typed_lpwstr(value: &str) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&0x001f_u16.to_le_bytes());
        bytes.extend_from_slice(&0_u16.to_le_bytes());
        let units = value.encode_utf16().chain([0]).collect::<Vec<_>>();
        bytes.extend_from_slice(
            &(u32::try_from(units.len()).expect("fixture value fits u32")).to_le_bytes(),
        );
        for unit in units {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        while bytes.len() % 4 != 0 {
            bytes.push(0);
        }
        bytes
    }

    fn typed_blob(value: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&0x0041_u16.to_le_bytes());
        bytes.extend_from_slice(&0_u16.to_le_bytes());
        bytes.extend_from_slice(
            &(u32::try_from(value.len()).expect("fixture value fits u32")).to_le_bytes(),
        );
        bytes.extend_from_slice(value);
        while bytes.len() % 4 != 0 {
            bytes.push(0);
        }
        bytes
    }

    const FMTID_SUMMARY: [u8; 16] = [
        0xe0, 0x85, 0x9f, 0xf2, 0xf9, 0x4f, 0x68, 0x10, 0xab, 0x91, 0x08, 0x00, 0x2b, 0x27, 0xb3,
        0xd9,
    ];
}
