// SPDX-License-Identifier: Apache-2.0
//! The property sets of a document.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_container::compound::ledger::StreamLedger;
use cadmpeg_container::compound::{CompoundEntry, CompoundSnapshot, CompoundStreamId};
use cadmpeg_container::property_set::frame::{
    Dictionary, NamePadding, PropertySetStream as OleStream, Section, SectionEntry,
};
use cadmpeg_container::property_set::value::{code_page, Form, Value, ValueHeader};
use cadmpeg_container::property_set::{
    Fault, DOCUMENT_SUMMARY_INFORMATION, PID_CODE_PAGE, PID_DICTIONARY, SUMMARY_INFORMATION,
};
use cadmpeg_core::decode::{u64_from_index, ArenaClass, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::AttributeValue;
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::unknown::part::outcome::PartOutcome;
use cadmpeg_ir::unknown::part::{Cause, Part};

use crate::container::streams::stream_part;

// resource-cap: MAX_STREAM_SIZE = 2
const MAX_STREAM_SIZE: usize = 2_097_152;
// resource-cap: MAX_PROPERTIES = 2
const MAX_PROPERTIES: usize = 65_536;

/// The code page of the text of a section that states none.
const DEFAULT_CODE_PAGE: u16 = 1252;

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
    /// The text of a value that is one scalar.
    pub(crate) scalar: Option<String>,
    pub(crate) raw: View<'a>,
}

#[derive(Debug)]
pub(crate) enum PropertyValue<'a> {
    Dictionary,
    Typed { type_code: u16, value: Value<'a> },
}

impl Property<'_> {
    /// The scalar value as a source attribute states it.
    pub(crate) fn attribute_value(&self) -> Option<AttributeValue> {
        let PropertyValue::Typed { value, .. } = self.value else {
            return None;
        };
        match value {
            Value::Signed(value) => Some(AttributeValue::Integer(value)),
            Value::Unsigned(value) | Value::Filetime(value) => {
                Some(i64::try_from(value).map_or_else(
                    |_| AttributeValue::String(value.to_string()),
                    AttributeValue::Integer,
                ))
            }
            Value::Float(value) => AttributeValue::float(value),
            Value::Bool(value) => Some(AttributeValue::Boolean(value != 0)),
            Value::Text(_)
            | Value::Guid(_)
            | Value::Empty
            | Value::Binary(_)
            | Value::Clipboard { .. }
            | Value::Vector { .. }
            | Value::Unknown => self.scalar.clone().map(AttributeValue::String),
        }
    }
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
            if !head.is_some_and(|view| OleStream::has_byte_order_mark(view.window()))
                || snapshot.validate_stream(stream).is_err()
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
                        let bytes = frame.as_ref().map_or(slot, |section| section.view.window());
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
        Result<Section<'a>, CodecError>,
    ) -> Result<Option<PropertySection<'a>>, CodecError>,
) -> Result<PropertySetStream<'a>, CodecError> {
    let bytes = source.window();
    if bytes.len() > MAX_STREAM_SIZE {
        return Err(property_set_too_large());
    }
    let stream = OleStream::read(source)?;
    if !matches!(stream.version, 0 | 1) {
        return Err(CodecError::malformed(format_args!(
            "OLE property-set version {} is invalid",
            stream.version
        )));
    }
    let count = stream.section_count();
    if !matches!(count, 1 | 2) {
        return Err(CodecError::malformed(format_args!(
            "OLE property-set stream has {count} sections, not 1 or 2"
        )));
    }
    let mut entries: Vec<SectionEntry> = stream.sections().collect();
    if entries
        .windows(2)
        .any(|pair| pair[0].fmtid == pair[1].fmtid)
    {
        return Err(CodecError::malformed(
            "OLE property-set stream duplicates a section FMTID",
        ));
    }
    entries.sort_by_key(|entry| entry.offset);
    if entries
        .windows(2)
        .any(|pair| pair[0].offset == pair[1].offset)
    {
        return Err(CodecError::malformed(
            "OLE property-set section offsets are duplicated",
        ));
    }
    let list_end = stream.list_end();
    if let Some(gap) = entries
        .first()
        .and_then(|first| bytes.get(list_end..first.offset))
    {
        require_zero(gap, "section gap")?;
    }
    let mut sections = Vec::new();
    for (ordinal, entry) in entries.iter().enumerate() {
        let upper = entries
            .get(ordinal + 1)
            .map_or(bytes.len(), |next| next.offset.min(bytes.len()));
        let slot = bytes.get(entry.offset..upper).unwrap_or_default();
        let frame = frame_section(source, list_end, entry.offset, upper);
        sections.push(read(entry.fmtid, entry.offset, slot, frame)?);
    }
    Ok(PropertySetStream {
        version: stream.version,
        system_identifier: stream.system_identifier,
        clsid: stream.clsid,
        sections,
    })
}

fn frame_section(
    source: View<'_>,
    list_end: usize,
    offset: usize,
    upper: usize,
) -> Result<Section<'_>, CodecError> {
    let slot = source
        .child(source.start() + offset, source.start() + upper)
        .filter(|_| offset >= list_end && offset.is_multiple_of(4))
        .ok_or_else(|| {
            CodecError::malformed(
                "OLE property-set section ranges overlap, escape the stream, or are not aligned",
            )
        })?;
    let section = Section::read(slot, 0)?;
    let mut padding = slot;
    padding.skip(section.view.window().len());
    require_zero(padding.unread(), "section padding")?;
    Ok(section)
}

fn parse_section<'a>(
    ctx: &DecodeContext<'a>,
    section: Section<'a>,
    fmtid: [u8; 16],
) -> Result<PropertySection<'a>, CodecError> {
    let count = section.property_count();
    if count > MAX_PROPERTIES {
        return Err(CodecError::NotImplemented(format!(
            "OLE property-set section property count {count} is above the decoder's bound {MAX_PROPERTIES}"
        )));
    }
    let slots = section.slots(ctx)?;
    if let Some(first) = slots.iter().next() {
        let gap = section.list_end()..first.view.start() - section.view.start();
        require_zero(
            section.view.window().get(gap).unwrap_or_default(),
            "property-directory gap",
        )?;
    }
    let stated_code_page = slots.find(PID_CODE_PAGE).map(parse_code_page).transpose()?;
    let names = slots
        .find(PID_DICTIONARY)
        .map(|view| parse_dictionary(view, stated_code_page, fmtid))
        .transpose()?
        .unwrap_or_default();
    let mut code_page_text = !names.is_empty();
    let mut properties = Vec::new();
    for slot in slots.iter() {
        let (value, scalar) = if slot.id == PID_DICTIONARY {
            (PropertyValue::Dictionary, None)
        } else {
            let (type_code, value) =
                parse_typed_value(slot.view, stated_code_page.unwrap_or(DEFAULT_CODE_PAGE))?;
            code_page_text |= uses_code_page(type_code, value);
            let scalar = scalar_text(value)?;
            (PropertyValue::Typed { type_code, value }, scalar)
        };
        properties.push(Property {
            id: slot.id,
            name: names.get(&slot.id).cloned(),
            value,
            scalar,
            raw: slot.view,
        });
    }
    properties.sort_by_key(|property| property.id);
    if let Some(pair) = properties.windows(2).find(|pair| pair[0].id == pair[1].id) {
        return Err(CodecError::malformed(format_args!(
            "OLE property set duplicates property id {}",
            pair[0].id
        )));
    }
    Ok(PropertySection {
        fmtid,
        code_page: stated_code_page,
        offsets_ordered: slots.in_order,
        dictionary_entries: names.len(),
        code_page_assumed: stated_code_page.is_none() && code_page_text,
        properties,
    })
}

fn uses_code_page(type_code: u16, value: Value<'_>) -> bool {
    match value {
        Value::Vector { code_page_text, .. } => code_page_text,
        _ => Form::of(type_code) == Form::CodePageText,
    }
}

fn parse_code_page(slot: View<'_>) -> Result<u16, CodecError> {
    let page = code_page(slot)?
        .ok_or_else(|| CodecError::malformed("OLE code-page property is not a padded VT_I2"))?;
    // The type, its padding and the page take six bytes.
    require_zero(
        slot.window().get(6..).unwrap_or_default(),
        "code-page property padding",
    )?;
    Ok(page)
}

/// Code page 1252 on the two Windows summary sections stores each dictionary
/// entry packed. Every other section pads the entry to four bytes.
fn dictionary_padding(fmtid: [u8; 16], code_page: Option<u16>) -> NamePadding {
    if code_page == Some(1252)
        && matches!(fmtid, SUMMARY_INFORMATION | DOCUMENT_SUMMARY_INFORMATION)
    {
        NamePadding::Packed
    } else {
        NamePadding::Zero
    }
}

fn parse_dictionary(
    view: View<'_>,
    code_page: Option<u16>,
    fmtid: [u8; 16],
) -> Result<BTreeMap<u32, String>, CodecError> {
    let mut entries = Dictionary::read(
        view,
        code_page.unwrap_or(DEFAULT_CODE_PAGE),
        dictionary_padding(fmtid, code_page),
    )?;
    let count = entries.left();
    if count > MAX_PROPERTIES {
        return Err(CodecError::NotImplemented(format!(
            "OLE property dictionary entry count {count} is above the decoder's bound {MAX_PROPERTIES}"
        )));
    }
    let mut names = BTreeMap::new();
    let mut folded_names = BTreeSet::new();
    for entry in entries.by_ref() {
        let (id, name) = entry?;
        let name = name.decode()?;
        if !folded_names.insert(name.to_uppercase()) {
            return Err(CodecError::malformed(
                "OLE property dictionary duplicates a name",
            ));
        }
        if id == PID_DICTIONARY || names.insert(id, name).is_some() {
            return Err(CodecError::malformed(
                "OLE property dictionary duplicates or names a reserved id",
            ));
        }
    }
    require_zero(entries.rest(), "dictionary padding")?;
    Ok(names)
}

fn parse_typed_value(slot: View<'_>, code_page: u16) -> Result<(u16, Value<'_>), CodecError> {
    let mut cursor = slot;
    let type_code = ValueHeader::read_padded(&mut cursor)?.type_code;
    let value = Value::read(&mut cursor, type_code, code_page)?;
    if matches!(value, Value::Bool(stored) if !matches!(stored, 0 | -1)) {
        return Err(CodecError::malformed(
            "OLE VT_BOOL is neither false nor true",
        ));
    }
    require_zero(cursor.unread(), "value padding")?;
    Ok((type_code, value))
}

/// The text of `value`, or `None` when it is not one scalar.
fn scalar_text(value: Value<'_>) -> Result<Option<String>, Fault> {
    Ok(Some(match value {
        Value::Signed(value) => value.to_string(),
        Value::Unsigned(value) | Value::Filetime(value) => value.to_string(),
        Value::Float(value) if value.is_finite() => value.to_string(),
        Value::Bool(value) => (value != 0).to_string(),
        Value::Text(text) => text.decode()?,
        Value::Guid(value) => cadmpeg_core::text::lower_hex(&value),
        Value::Empty
        | Value::Float(_)
        | Value::Binary(_)
        | Value::Clipboard { .. }
        | Value::Vector { .. }
        | Value::Unknown => return Ok(None),
    }))
}

/// The property kind selected by the OLE type code.
pub(crate) fn property_kind_name(type_code: u16) -> &'static str {
    match Form::of(type_code) {
        Form::Empty => "empty",
        Form::I1 | Form::I2 | Form::I4 | Form::I8 => "signed",
        Form::R4 | Form::R8 => "float",
        Form::Bool => "bool",
        Form::Ui1 | Form::Ui2 | Form::Ui4 | Form::Ui8 => "unsigned",
        Form::CodePageText | Form::UnicodeText => "string",
        Form::Filetime => "filetime",
        Form::Binary => "binary",
        Form::Clipboard => "clipboard",
        Form::Guid => "guid",
        Form::Vector => "vector",
        Form::Unknown => "unknown",
    }
}

fn require_zero(bytes: &[u8], field: &str) -> Result<(), CodecError> {
    if bytes.iter().any(|byte| *byte != 0) {
        return Err(CodecError::malformed(format_args!(
            "OLE property-set {field} is nonzero"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use cadmpeg_container::compound::CompoundSnapshot;
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};

    use crate::test_support::truncation::located_truncation;

    use super::{parse_property_set_stream, PropertySetStream, PropertyValue, SUMMARY_INFORMATION};
    use cadmpeg_container::property_set::frame::Section;
    use cadmpeg_container::property_set::value::Value;
    use cadmpeg_core::decode::DecodeContext;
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
            let section = Section::read(root, 0)
                .map_err(CodecError::from)
                .and_then(|section| super::parse_section(&ctx, section, fmtid))
                .expect("packed dictionary");
            assert_eq!(section.code_page, Some(1252));
            assert_eq!(section.dictionary_entries, 2);
            assert_eq!(section.properties[2].name.as_deref(), Some("Title"));
            assert_eq!(section.properties[3].name.as_deref(), Some("Subject"));
        };
        admit(super::SUMMARY_INFORMATION);
        admit(super::DOCUMENT_SUMMARY_INFORMATION);

        let reject = |fmtid: [u8; 16]| {
            let arena = DecodeArena::new();
            let (ctx, root) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
                    .expect("synthetic section fits policy");
            let error = Section::read(root, 0)
                .map_err(CodecError::from)
                .and_then(|section| super::parse_section(&ctx, section, fmtid))
                .expect_err("alignment required");
            assert!(matches!(
                error,
                CodecError::Malformed(detail) if detail.contains("padding bytes are not zero")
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
        let section = super::parse_section(
            &ctx,
            Section::read(root, 0).expect("section frames"),
            [0; 16],
        )
        .expect("section parses");
        assert!(section.code_page_assumed);
        assert_eq!(section.code_page, None);
        assert_eq!(section.properties[0].scalar.as_deref(), Some("€"));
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
    }

    /// A vector of code-page text needs the code page that the section omits.
    #[test]
    fn a_vector_of_code_page_text_marks_the_assumption() {
        for (element, assumed) in [(0x1e_u16, true), (0x1f, false)] {
            let mut bytes = Vec::new();
            bytes.extend_from_slice(&36_u32.to_le_bytes());
            bytes.extend_from_slice(&1_u32.to_le_bytes());
            bytes.extend_from_slice(&7_u32.to_le_bytes());
            bytes.extend_from_slice(&16_u32.to_le_bytes());
            bytes.extend_from_slice(&(u32::from(element) | 0x1000).to_le_bytes());
            bytes.extend_from_slice(&1_u32.to_le_bytes());
            bytes.extend_from_slice(&2_u32.to_le_bytes());
            bytes.extend_from_slice(&[b'a', 0, 0, 0]);
            bytes.extend_from_slice(&[0; 4]);
            let arena = DecodeArena::new();
            let (ctx, root) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
                    .expect("synthetic section fits policy");
            let section = super::parse_section(
                &ctx,
                Section::read(root, 0).expect("section frames"),
                [0; 16],
            )
            .expect("section parses");
            assert_eq!(section.code_page_assumed, assumed, "{element:#x}");
        }
    }

    #[test]
    fn a_signed_number_is_its_decimal_text() {
        assert_eq!(
            super::scalar_text(Value::Signed(-42)).expect("a number has text"),
            Some("-42".into())
        );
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
        assert_eq!(
            section.properties[1].scalar.as_deref(),
            Some("Synthetic title")
        );
        assert!(matches!(
            &section.properties[2].value,
            PropertyValue::Typed { value: Value::Binary(value), .. } if value.window().starts_with(b"\x89PNG\r\n\x1a\n")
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

    /// A one-section stream header naming `offset` as the section's start.
    fn one_section_header(offset: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&0xfffe_u16.to_le_bytes());
        bytes.extend_from_slice(&0_u16.to_le_bytes());
        bytes.extend_from_slice(&0x0002_0006_u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 16]);
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        bytes.extend_from_slice(&SUMMARY_INFORMATION);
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
                "Truncated property directory at offset 56"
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
        bytes.extend_from_slice(&0xfffe_u16.to_le_bytes());
        bytes.extend_from_slice(&0_u16.to_le_bytes());
        bytes.extend_from_slice(&0x0002_0006_u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 16]);
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        bytes.extend_from_slice(&SUMMARY_INFORMATION);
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
}
