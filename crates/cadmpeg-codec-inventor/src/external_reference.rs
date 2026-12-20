// SPDX-License-Identifier: Apache-2.0
//! Bounded `UFRxDoc` document and external-reference inventory.

use cadmpeg_container::compound::{CompoundSnapshot, CompoundStreamId};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;

use crate::rse::DocumentKind;

#[derive(Debug)]
pub(crate) enum UfrxState<'a> {
    Absent,
    Parsed(Box<UfrxDocument<'a>>),
    Unsupported {
        stream: CompoundStreamId,
        schema: u16,
        section_versions: Vec<u16>,
        source: View<'a>,
        detail: String,
    },
    Malformed {
        stream: CompoundStreamId,
        detail: String,
    },
}

#[derive(Debug)]
pub(crate) struct UfrxDocument<'a> {
    pub(crate) stream: CompoundStreamId,
    pub(crate) schema: u16,
    pub(crate) section_versions: Vec<u16>,
    pub(crate) original_file_name: String,
    pub(crate) caption: String,
    pub(crate) extended_lod_table_entries: usize,
    pub(crate) representation: Option<UfrxRepresentationState>,
    /// The active design-view name of a schema that stores no design-view
    /// list beside it.
    pub(crate) legacy_active_design_view: Option<String>,
    pub(crate) model_states: Vec<UfrxModelState<'a>>,
    pub(crate) levels_of_detail: Vec<UfrxLevelOfDetail>,
    pub(crate) references: Vec<InventorExternalReference>,
    pub(crate) embedded_references: Vec<InventorEmbeddedReference<'a>>,
    pub(crate) occurrences: Vec<UfrxOccurrence<'a>>,
    /// Set when an occurrence record did not match the known layout; the
    /// unparsed tail then starts at that record.
    pub(crate) occurrence_stop: Option<UfrxOccurrenceStop>,
    pub(crate) unparsed_tail: View<'a>,
}

/// The occurrence record at which the table read ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UfrxOccurrenceStop {
    /// Zero-based index of the record that did not parse.
    pub(crate) index: usize,
    /// Record count that the table declares.
    pub(crate) count: usize,
    /// Offset of the record's first byte in the stream.
    pub(crate) offset: usize,
    pub(crate) detail: String,
}

/// The occurrences read before the table ended, and the reason it ended early.
#[derive(Debug)]
struct OccurrenceTable<'a> {
    occurrences: Vec<UfrxOccurrence<'a>>,
    stop: Option<UfrxOccurrenceStop>,
}

#[derive(Debug)]
pub(crate) struct UfrxOccurrence<'a> {
    /// `reference_id` of the external reference the occurrence instantiates.
    pub(crate) reference_id: u32,
    pub(crate) occurrence_id: u32,
    pub(crate) occurrence_key: u32,
    pub(crate) header_value: u32,
    pub(crate) title: Option<String>,
    pub(crate) header_padding_words: u8,
    pub(crate) header_name: Option<String>,
    /// First-section property `0x03`: the referenced document's identifier.
    pub(crate) prototype_document_id: Option<[u8; 16]>,
    /// First-section property `0x05`: the referenced file's name stem.
    pub(crate) component_name: Option<String>,
    pub(crate) source: View<'a>,
}

/// Values of the first occurrence property section that join an occurrence
/// to its external reference. A tag that repeats with different values is
/// ambiguous and is kept as `None`.
#[derive(Debug, Default)]
struct OccurrenceJoinProperties {
    document_id: PropertySlot<[u8; 16]>,
    component_name: PropertySlot<String>,
}

#[derive(Debug, Default)]
enum PropertySlot<T> {
    #[default]
    Empty,
    Value(T),
    Ambiguous,
}

impl<T: PartialEq> PropertySlot<T> {
    fn offer(&mut self, value: T) {
        *self = match std::mem::take(self) {
            Self::Empty => Self::Value(value),
            Self::Value(existing) if existing == value => Self::Value(existing),
            Self::Value(_) | Self::Ambiguous => Self::Ambiguous,
        };
    }

    fn into_value(self) -> Option<T> {
        match self {
            Self::Value(value) => Some(value),
            Self::Empty | Self::Ambiguous => None,
        }
    }
}

#[derive(Debug)]
pub(crate) struct UfrxModelState<'a> {
    pub(crate) prefix: u8,
    pub(crate) name: String,
    pub(crate) state: [u16; 2],
    pub(crate) prefix_count: u32,
    pub(crate) parameters: Vec<UfrxModelStateParameter>,
    pub(crate) suffix: View<'a>,
}

/// One pre-schema-15 level-of-detail record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UfrxLevelOfDetail {
    pub(crate) prefix: u8,
    pub(crate) name: String,
    pub(crate) state: [u16; 2],
    pub(crate) members: Vec<UfrxLevelOfDetailMember>,
}

/// One occurrence entry of a level-of-detail record, keyed by its decimal
/// occurrence-id string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UfrxLevelOfDetailMember {
    pub(crate) occurrence: String,
    pub(crate) kind: UfrxLevelOfDetailMemberKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum UfrxLevelOfDetailMemberKind {
    /// Kind 1: the entry carries no payload.
    Listed,
    /// Kind 2: the entry names a level of detail of the referenced
    /// subassembly.
    Nested {
        state: [u16; 2],
        level_of_detail: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UfrxRepresentationState {
    pub(crate) prefix: u16,
    /// The stored `(name, kind)` representation list of an assembly; a part stores none.
    pub(crate) design_views: Option<Vec<(String, String)>>,
    pub(crate) secondary_active_lod_state: [u16; 2],
    pub(crate) active_design_view: String,
    pub(crate) active_design_view_state: [u16; 2],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UfrxModelStateParameter {
    pub(crate) name: String,
    pub(crate) tag: u8,
    pub(crate) kind: u16,
    pub(crate) state: u16,
    pub(crate) value: String,
    pub(crate) trailer: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InventorExternalReference {
    pub(crate) path: String,
    pub(crate) library_id: i32,
    pub(crate) library_name: String,
    pub(crate) display_name: String,
    pub(crate) state_groups: Vec<[u16; 3]>,
    pub(crate) state: [u16; 2],
    pub(crate) document_id: [u8; 16],
    pub(crate) database_id: [u8; 16],
    pub(crate) reference_id: u32,
    pub(crate) occurrence_count: u32,
    pub(crate) version: u32,
    pub(crate) flags: u32,
    /// The family-table row of a reference entry that names a family member.
    pub(crate) member: Option<InventorFamilyMember>,
}

/// The trailer of an external-reference entry that names a family member.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InventorFamilyMember {
    /// The member's row in the family table.
    pub(crate) row: String,
    pub(crate) value: u32,
}

/// The external-reference flag bit that marks an entry as a family member.
const FAMILY_MEMBER_FLAG: u32 = 0x20;

#[derive(Debug)]
pub(crate) struct InventorEmbeddedReference<'a> {
    pub(crate) value_0: u32,
    pub(crate) filetime: u64,
    pub(crate) value_1: u32,
    pub(crate) extended_value: Option<u32>,
    pub(crate) value_2: u32,
    pub(crate) path: String,
    pub(crate) library_id: i32,
    pub(crate) library_name: String,
    pub(crate) state: u16,
    pub(crate) display_name: String,
    pub(crate) state_values: [u8; 8],
    pub(crate) source: View<'a>,
}

pub(crate) fn parse<'a>(
    ctx: &DecodeContext<'a>,
    snapshot: &CompoundSnapshot<'a>,
    streams: &mut crate::container::streams::Streams<'a>,
    document_kind: &DocumentKind,
) -> Result<UfrxState<'a>, CodecError> {
    let Some(stream) = snapshot.stream("UFRxDoc") else {
        return Ok(UfrxState::Absent);
    };
    let mut unsupported = None;
    let read = streams.read(ctx, snapshot, stream, "ufrx-stream", |source| {
        let document = parse_stream(ctx, source, stream.id(), document_kind);
        if matches!(&document, Err(CodecError::NotImplemented(_))) {
            let (schema, section_versions) = parse_schema_table(source)?;
            unsupported = Some((source, schema, section_versions));
        }
        document
    });
    Ok(match (read, unsupported) {
        (Ok(document), _) => UfrxState::Parsed(Box::new(document)),
        (Err(CodecError::NotImplemented(detail)), Some((source, schema, section_versions))) => {
            UfrxState::Unsupported {
                stream: stream.id(),
                schema,
                section_versions,
                source,
                detail,
            }
        }
        (Err(error), _) => UfrxState::Malformed {
            stream: stream.id(),
            detail: crate::issue_detail(error)?,
        },
    })
}

fn parse_stream<'a>(
    ctx: &DecodeContext<'a>,
    source: View<'a>,
    stream: CompoundStreamId,
    document_kind: &DocumentKind,
) -> Result<UfrxDocument<'a>, CodecError> {
    let mut declaration = Cursor::new(source);
    let schema = declaration.u16("schema")?;
    match parse_stream_grammar(ctx, source, stream, document_kind) {
        Ok(document) => Ok(document),
        Err(error) if !matches!(schema, 9 | 11..=15) => match error {
            CodecError::ResourceLimit(_) => Err(error),
            _ => Err(CodecError::NotImplemented(format!(
                "UFRxDoc schema 9 and 11-15 grammar does not fit; foreign schema {schema} is the probable cause: {error}"
            ))),
        },
        Err(error) => Err(error),
    }
}

fn parse_stream_grammar<'a>(
    ctx: &DecodeContext<'a>,
    source: View<'a>,
    stream: CompoundStreamId,
    document_kind: &DocumentKind,
) -> Result<UfrxDocument<'a>, CodecError> {
    let mut cursor = Cursor::new(source);
    let schema = cursor.u16("schema")?;
    let section_count = cursor.count16("section-version count", 256)?;
    if section_count < 5 {
        return Err(CodecError::Malformed(
            "UFRxDoc section-version table is too short".into(),
        ));
    }
    let mut section_versions = Vec::new();
    for _ in 0..section_count {
        section_versions.push(cursor.u16("section version")?);
    }
    let save_version = cursor.array::<8>("save version")?;
    cursor.take(8, "save FILETIME")?;
    cursor.take(8, "secondary version")?;
    cursor.take(8, "secondary FILETIME")?;
    cursor.utf16(ctx, "comment", 65_536)?;
    cursor.take(8, "creation version")?;
    cursor.take(8, "creation FILETIME")?;
    cursor.take(8, "origin version")?;
    cursor.take(8, "origin FILETIME")?;
    cursor.take(16, "database revision id")?;
    cursor.u32("database revision state")?;
    cursor.take(16, "internal document id")?;
    let original_file_name = cursor.utf16(ctx, "original file name", 65_536)?;
    let file_name_state = cursor.u16("original file-name state")?;

    let extended_lod_table = schema == 15
        && matches!(document_kind, DocumentKind::Assembly)
        && section_versions[2] == 16
        && file_name_state == 0x0100;
    let model_state_toc = section_versions[2] == 17 || extended_lod_table;
    let lod_toc_count = cursor.count32("LOD table count", 65_536)?;
    for _ in 0..lod_toc_count {
        cursor.u16("LOD entry kind")?;
        cursor.u16("LOD entry state")?;
        cursor.utf16(ctx, "LOD name", 65_536)?;
        cursor.take(2, "LOD state")?;
        if model_state_toc {
            cursor.u16("LOD entry extended state")?;
            cursor.utf16(ctx, "LOD id", 65_536)?;
        }
    }

    if !model_state_toc {
        let pair_count = cursor.count32("header pair count", 65_536)?;
        for _ in 0..pair_count {
            cursor.utf16(ctx, "header pair key", 65_536)?;
            cursor.utf16(ctx, "header pair value", 65_536)?;
        }
        cursor.u16("active LOD state")?;
    }
    let design_view_count = usize::from(cursor.u16("design-view count")?);
    if schema == 15 {
        match document_kind {
            DocumentKind::Assembly | DocumentKind::Part => {}
            DocumentKind::Mixed | DocumentKind::Unknown => {
                return Err(CodecError::NotImplemented(format!(
                    "UFRxDoc schema 15 {} header is not implemented",
                    document_kind.label()
                )));
            }
        }
    }
    let mut legacy_active_design_view = None;
    let representation = if schema == 15 {
        let prefix = cursor.u16("representation prefix")?;
        let mut design_views = Vec::new();
        for _ in 0..design_view_count {
            design_views.push((
                cursor.utf16(ctx, "design view", 65_536)?,
                cursor.utf16(ctx, "design view kind", 65_536)?,
            ));
        }
        Some(UfrxRepresentationState {
            prefix,
            design_views: Some(design_views),
            secondary_active_lod_state: [
                cursor.u16("secondary active LOD state")?,
                cursor.u16("secondary active LOD state")?,
            ],
            active_design_view: cursor.utf16(ctx, "active design view", 65_536)?,
            active_design_view_state: [
                cursor.u16("active design-view state")?,
                cursor.u16("active design-view state")?,
            ],
        })
    } else {
        if section_versions[2] >= 12 {
            legacy_active_design_view = Some(cursor.utf16(ctx, "active design view", 65_536)?);
        }
        if section_versions[2] >= 7 {
            cursor.take(4, "secondary active LOD state")?;
        }
        cursor.u16("legacy representation state")?;
        None
    };
    cursor.u32("header state 0")?;
    cursor.u16("header state 1")?;
    let state_extension = section_versions[2] >= 16
        || (section_versions[2] == 15 && save_year(save_version[2]) >= 2023);
    if schema == 15 && state_extension {
        cursor.u32("header state 1 extension")?;
    }
    let invariant = cursor.u16("header invariant")?;
    if invariant != 1 {
        return Err(CodecError::malformed(format_args!(
            "UFRxDoc header invariant is {invariant}, expected 1"
        )));
    }
    cursor.u32("header state 2")?;
    cursor.u32("header state 3")?;
    if section_versions[2] >= 13 {
        cursor.take(32, "document subtype ids")?;
    }

    let lod_count = cursor.count32("LOD count", 65_536)?;
    let (model_states, levels_of_detail) = if schema == 15 {
        (
            parse_model_states(
                ctx,
                source,
                &mut cursor,
                if model_state_toc {
                    lod_count.min(1)
                } else {
                    lod_count
                },
                section_versions[2],
                matches!(document_kind, DocumentKind::Assembly),
            )?,
            Vec::new(),
        )
    } else {
        (
            Vec::new(),
            parse_levels_of_detail(ctx, &mut cursor, lod_count, schema)?,
        )
    };

    let reference_count = cursor.count32("external-reference count", 1_000_000)?;
    let caption = cursor.utf16(ctx, "external-reference caption", 65_536)?;
    cursor.u32("external-reference table state")?;
    let mut references = Vec::new();
    for _ in 0..reference_count {
        let path = cursor.utf16(ctx, "external path", 65_536)?;
        let library_id = cursor.i32("reference library id")?;
        let library_name = cursor.utf16(ctx, "library name", 65_536)?;
        cursor.u16("reference library state")?;
        let display_prefix = cursor.peek_u32("reference display-name prefix")?;
        if display_prefix & 0xffff_0000 != 0 && cursor.u16("reference display-name padding")? != 0 {
            return Err(CodecError::Malformed(
                "UFRxDoc reference display-name padding is nonzero".into(),
            ));
        }
        let display_name = cursor.utf16(ctx, "reference display name", 65_536)?;
        let state_count = cursor.count32("reference state-group count", 65_536)?;
        let mut state_groups = Vec::new();
        for _ in 0..state_count {
            state_groups.push([
                cursor.u16("reference state-group entry")?,
                cursor.u16("reference state-group entry")?,
                cursor.u16("reference state-group entry")?,
            ]);
        }
        let state = [
            cursor.u16("reference state")?,
            cursor.u16("reference state")?,
        ];
        let document_id = cursor.array("referenced document id")?;
        let database_id = cursor.array("referenced database id")?;
        let reference_id = cursor.u32("reference id")?;
        let occurrence_count = cursor.u32("reference occurrence count")?;
        let version = cursor.u32("reference version")?;
        let flags = cursor.u32("reference flags")?;
        let member = if flags & FAMILY_MEMBER_FLAG != 0 {
            Some(InventorFamilyMember {
                row: cursor.utf16(ctx, "family member row", 65_536)?,
                value: cursor.u32("family member value")?,
            })
        } else {
            None
        };
        references.push(InventorExternalReference {
            path,
            library_id,
            library_name,
            display_name,
            state_groups,
            state,
            document_id,
            database_id,
            reference_id,
            occurrence_count,
            version,
            flags,
            member,
        });
    }
    if section_versions[4] >= 2 && cursor.u8("external-reference terminator")? != 0 {
        return Err(CodecError::Malformed(
            "UFRxDoc external-reference terminator is nonzero".into(),
        ));
    }
    let embedded_references = parse_embedded_references(
        ctx,
        source,
        &mut cursor,
        section_versions.get(15).copied().unwrap_or_default(),
    )?;
    let OccurrenceTable {
        occurrences,
        stop: occurrence_stop,
    } = parse_occurrences(
        ctx,
        source,
        &mut cursor,
        section_versions[3],
        save_year(save_version[2]),
        schema,
    )?;
    let unparsed_tail = source
        .child(source.start() + cursor.position(), source.end())
        .ok_or_else(|| CodecError::Malformed("UFRxDoc tail range is invalid".into()))?;
    Ok(UfrxDocument {
        stream,
        schema,
        section_versions,
        original_file_name,
        caption,
        extended_lod_table_entries: if extended_lod_table { lod_toc_count } else { 0 },
        representation,
        legacy_active_design_view,
        model_states,
        levels_of_detail,
        references,
        embedded_references,
        occurrences,
        occurrence_stop,
        unparsed_tail,
    })
}

fn save_year(major: u8) -> u16 {
    if major > 11 {
        u16::from(major) + 1996
    } else {
        u16::from(major)
    }
}

fn parse_embedded_references<'a>(
    ctx: &DecodeContext<'a>,
    source: View<'a>,
    cursor: &mut Cursor<'_>,
    section_version: u16,
) -> Result<Vec<InventorEmbeddedReference<'a>>, CodecError> {
    let count = cursor.count32("embedded-reference count", 1_000_000)?;
    let mut references = Vec::new();
    for _ in 0..count {
        let start = cursor.position();
        let value_0 = cursor.u32("embedded-reference value 0")?;
        let filetime = cursor.u64("embedded-reference FILETIME")?;
        let value_1 = cursor.u32("embedded-reference value 1")?;
        let extended_value = if section_version >= 7 {
            Some(cursor.u32("embedded-reference extended value")?)
        } else {
            None
        };
        let value_2 = cursor.u32("embedded-reference value 2")?;
        let path = cursor.utf16(ctx, "embedded-reference path", 65_536)?;
        let library_id = cursor.i32("embedded-reference library id")?;
        let library_name = cursor.utf16(ctx, "embedded-reference library name", 65_536)?;
        let state = cursor.u16("embedded-reference state")?;
        let display_name = cursor.utf16(ctx, "embedded-reference display name", 65_536)?;
        let state_values = cursor.array("embedded-reference state values")?;
        let record = source
            .child(source.start() + start, source.start() + cursor.position())
            .ok_or_else(|| {
                CodecError::Malformed("UFRxDoc embedded-reference range is invalid".into())
            })?;
        references.push(InventorEmbeddedReference {
            value_0,
            filetime,
            value_1,
            extended_value,
            value_2,
            path,
            library_id,
            library_name,
            state,
            display_name,
            state_values,
            source: record,
        });
    }
    if section_version >= 6 && cursor.u8("embedded-reference terminator")? != 0 {
        return Err(CodecError::Malformed(
            "UFRxDoc embedded-reference terminator is nonzero".into(),
        ));
    }
    Ok(references)
}

fn parse_occurrences<'a>(
    ctx: &DecodeContext<'a>,
    source: View<'a>,
    cursor: &mut Cursor<'_>,
    section_version: u16,
    save_year: u16,
    schema: u16,
) -> Result<OccurrenceTable<'a>, CodecError> {
    let count = cursor.count32("occurrence count", 1_000_000)?;
    let mut occurrences = Vec::new();
    // Before section version 28 the word after the count is the first block's
    // kind, and each later block repeats it. The reserved word exists only
    // from section version 28.
    if section_version >= 28 {
        let table_state = cursor.u32("occurrence table reserved value")?;
        if save_year < 2026 || table_state > 1 {
            require_u32(table_state, 0, "occurrence table reserved value")?;
        }
    }
    let mut stop = None;
    let mut index = 0;
    while index < count {
        let checkpoint = cursor.view;
        let start = cursor.position();
        let read = parse_occurrence_record(ctx, source, cursor, section_version, save_year, schema)
            .and_then(|(occurrence, name_error)| match name_error {
                // A trailer that also matched a name block's fixed words is the
                // trailer only when another record follows it.
                Some(name_error)
                    if index + 1 < count
                        && !record_follows(
                            ctx,
                            source,
                            cursor,
                            section_version,
                            save_year,
                            schema,
                        )? =>
                {
                    Err(name_error)
                }
                _ => Ok(occurrence),
            });
        match read {
            Ok(occurrence) => {
                index += 1 + usize::from(occurrence.header_name.is_some());
                if index > count {
                    cursor.view = checkpoint;
                    stop = Some(UfrxOccurrenceStop {
                        index: index - 1,
                        count,
                        offset: start,
                        detail: "UFRxDoc occurrence name block exceeds the occurrence count".into(),
                    });
                    break;
                }
                occurrences.push(occurrence);
            }
            Err(error) => {
                let detail = crate::issue_detail(error)?;
                cursor.view = checkpoint;
                stop = Some(UfrxOccurrenceStop {
                    index,
                    count,
                    offset: start,
                    detail,
                });
                break;
            }
        }
    }
    Ok(OccurrenceTable { occurrences, stop })
}

/// Whether an occurrence record parses at the cursor. The cursor does not move.
fn record_follows(
    ctx: &DecodeContext<'_>,
    source: View<'_>,
    cursor: &mut Cursor<'_>,
    section_version: u16,
    save_year: u16,
    schema: u16,
) -> Result<bool, CodecError> {
    let checkpoint = cursor.view;
    let read = parse_occurrence_record(ctx, source, cursor, section_version, save_year, schema);
    cursor.view = checkpoint;
    match read {
        Ok(_) => Ok(true),
        Err(error) => crate::issue_detail(error).map(|_| false),
    }
}

struct ExtendedHeader {
    padding_words: u8,
    state: [u32; 3],
}

fn parse_extended_header(
    cursor: &mut Cursor<'_>,
    save_year: u16,
) -> Result<ExtendedHeader, CodecError> {
    let mut padding_words = 0_u8;
    while cursor.peek_u16("occurrence extended-header padding")? == 0 {
        if padding_words == 8 {
            return Err(CodecError::Malformed(
                "UFRxDoc occurrence extended-header padding exceeds eight words".into(),
            ));
        }
        cursor.u16("occurrence extended-header padding")?;
        padding_words += 1;
    }
    let marker_offset = cursor.position();
    let marker = cursor.u16("occurrence extended-header marker")?;
    if marker != 0x2080 {
        return Err(CodecError::malformed(format_args!(
            "UFRxDoc occurrence extended-header marker at offset {marker_offset} is {marker:#06x}, expected 0x2080"
        )));
    }
    let first_state_mask = if save_year >= 2026 { !2 } else { !0 };
    let state = [
        cursor.u32("occurrence extended-header state")?,
        cursor.u32("occurrence extended-header state")?,
        cursor.u32("occurrence extended-header state")?,
    ];
    require_u32(
        state[0] & first_state_mask,
        0,
        "occurrence extended-header state",
    )?;
    if state[1] > 1 {
        return Err(CodecError::malformed(format_args!(
            "UFRxDoc occurrence extended-header state is {:#010x}, expected 0x00000000 or 0x00000001",
            state[1]
        )));
    }
    require_u32(state[2], 0, "occurrence extended-header state")?;
    Ok(ExtendedHeader {
        padding_words,
        state,
    })
}

fn parse_short_occurrence_header(
    cursor: &mut Cursor<'_>,
    section_version: u16,
) -> Result<(), CodecError> {
    require_u32(
        cursor.u32("occurrence header state")?,
        0,
        "occurrence header state",
    )?;
    require_u32(
        u32::from(cursor.u8("occurrence header marker")?),
        1,
        "occurrence header marker",
    )?;
    if section_version >= 20 {
        let flag = cursor.u8("occurrence header flag")?;
        if flag > 1 {
            return Err(CodecError::malformed(format_args!(
                "UFRxDoc occurrence header flag is {flag:#04x}, expected 0x00 or 0x01"
            )));
        }
    }
    if section_version >= 21 {
        require_u32(
            u32::from(cursor.u8("occurrence header state")?),
            0,
            "occurrence header state",
        )?;
    }
    Ok(())
}

/// Property sections, the link list, and the zero tail of a block from before
/// section version 28. The block has no export section.
fn parse_short_occurrence_body(
    ctx: &DecodeContext<'_>,
    cursor: &mut Cursor<'_>,
    section_version: u16,
    reference_id: u32,
    join: &mut OccurrenceJoinProperties,
) -> Result<(), CodecError> {
    if reference_id != 0 {
        parse_occurrence_section(ctx, cursor, Some(join))?;
        parse_occurrence_section(ctx, cursor, None)?;
    }
    parse_occurrence_settings(ctx, cursor)?;
    require_u32(
        cursor.u32("occurrence block trailer")?,
        0,
        "occurrence block trailer",
    )?;
    // The member has no settled role.
    let _member = cursor.u32("occurrence block member")?;
    let end_len = if section_version < 20 { 2 } else { 3 };
    let end = cursor.take(end_len, "occurrence block end")?;
    if end.iter().any(|byte| *byte != 0) {
        return Err(CodecError::Malformed(
            "UFRxDoc occurrence block end is nonzero".into(),
        ));
    }
    Ok(())
}

fn parse_occurrence_record<'a>(
    ctx: &DecodeContext<'a>,
    source: View<'a>,
    cursor: &mut Cursor<'_>,
    section_version: u16,
    save_year: u16,
    schema: u16,
) -> Result<(UfrxOccurrence<'a>, Option<CodecError>), CodecError> {
    let start = cursor.position();
    if section_version < 28 {
        require_u32(
            cursor.u32("occurrence block kind")?,
            0,
            "occurrence block kind",
        )?;
    }
    let reference_id = cursor.u32("occurrence reference id")?;
    let header_id = cursor.u32("occurrence id")?;
    let occurrence_key = cursor.u32("occurrence key")?;
    let header_value = cursor.u32("occurrence header value")?;
    let title_count = cursor.count32("occurrence title", 65_536)?;
    let title = if title_count == 0 {
        None
    } else {
        Some(cursor.utf16_counted(ctx, "occurrence title", title_count)?)
    };
    let mut header_name = None;
    let mut closed_without_sections = false;
    let mut name_block_error = None;
    let header_padding_words = if section_version >= 28 {
        let mut header = parse_extended_header(cursor, save_year)?;
        if header.state[1] == 0 {
            let checkpoint = cursor.view;
            // A name block is followed by an extended header whose second
            // state word is 1. Other bytes can be the no-section trailer, whose
            // prefix also reads as a name block's first words.
            match parse_name_block(ctx, cursor).and_then(|name| {
                let next = parse_extended_header(cursor, save_year)?;
                Ok((name, next))
            }) {
                Ok((name, next)) if next.state[1] == 1 => {
                    header_name = Some(name);
                    header = next;
                }
                read => {
                    let name_error = read.err().unwrap_or_else(|| {
                        CodecError::Malformed(
                            "UFRxDoc occurrence name block is followed by a second name block"
                                .into(),
                        )
                    });
                    cursor.view = checkpoint;
                    let matched_prefix = name_block_matches_through_state_words(cursor);
                    cursor.view = checkpoint;
                    if parse_no_section_trailer(ctx, cursor).is_err() {
                        return Err(name_error);
                    }
                    closed_without_sections = true;
                    if matched_prefix {
                        name_block_error = Some(name_error);
                    }
                }
            }
        }
        header.padding_words
    } else {
        parse_short_occurrence_header(cursor, section_version)?;
        0
    };
    let occurrence_id = if header_name.is_some() {
        header_id.checked_add(1).ok_or_else(|| {
            CodecError::Malformed("UFRxDoc occurrence name block id overflows".into())
        })?
    } else {
        header_id
    };
    let mut join = OccurrenceJoinProperties::default();
    if section_version < 28 {
        parse_short_occurrence_body(ctx, cursor, section_version, reference_id, &mut join)?;
    } else if !closed_without_sections {
        parse_occurrence_section(ctx, cursor, Some(&mut join))?;
        parse_occurrence_section(ctx, cursor, None)?;
        parse_occurrence_settings(ctx, cursor)?;
        parse_occurrence_export(ctx, cursor, save_year, schema, reference_id)?;
    }
    let record = source
        .child(source.start() + start, source.start() + cursor.position())
        .ok_or_else(|| CodecError::Malformed("UFRxDoc occurrence range is invalid".into()))?;
    let occurrence = UfrxOccurrence {
        reference_id,
        occurrence_id,
        occurrence_key,
        header_value,
        title,
        header_padding_words,
        header_name,
        prototype_document_id: join.document_id.into_value(),
        component_name: join.component_name.into_value(),
        source: record,
    };
    Ok((occurrence, name_block_error))
}

/// Whether the following bytes match a name block through its `1, 2, 2, 1`
/// state words.
fn name_block_matches_through_state_words(cursor: &mut Cursor<'_>) -> bool {
    let zero_u16 =
        |cursor: &mut Cursor<'_>| cursor.u16("occurrence name block padding").ok() == Some(0);
    let word = |cursor: &mut Cursor<'_>, expected| {
        cursor.u32("occurrence name block state").ok() == Some(expected)
    };
    (0..3).all(|_| zero_u16(cursor))
        && word(cursor, u32::MAX)
        && word(cursor, 0)
        && word(cursor, 0)
        && cursor.u8("occurrence name block state").ok() == Some(0)
        && [1, 2, 2, 1]
            .into_iter()
            .all(|expected| word(cursor, expected))
}

/// The name block between the two extended headers of one record.
fn parse_name_block(
    ctx: &DecodeContext<'_>,
    cursor: &mut Cursor<'_>,
) -> Result<String, CodecError> {
    for _ in 0..3 {
        require_u32(
            u32::from(cursor.u16("occurrence name block padding")?),
            0,
            "occurrence name block padding",
        )?;
    }
    require_u32(
        cursor.u32("occurrence name block marker")?,
        u32::MAX,
        "occurrence name block marker",
    )?;
    require_u32(
        cursor.u32("occurrence name block state")?,
        0,
        "occurrence name block state",
    )?;
    require_u32(
        cursor.u32("occurrence name block state")?,
        0,
        "occurrence name block state",
    )?;
    require_u32(
        u32::from(cursor.u8("occurrence name block state")?),
        0,
        "occurrence name block state",
    )?;
    for expected in [1, 2, 2, 1] {
        require_u32(
            cursor.u32("occurrence name block state")?,
            expected,
            "occurrence name block state",
        )?;
    }
    let units = cursor.count32("occurrence name block length", 65_536)?;
    cursor.utf16_counted(ctx, "occurrence name block", units)
}

/// The record ending that replaces the property sections when the extended
/// header's second state word is 0 and the following bytes are not a name block.
fn parse_no_section_trailer(
    ctx: &DecodeContext<'_>,
    cursor: &mut Cursor<'_>,
) -> Result<(), CodecError> {
    let _member = cursor.u32("occurrence trailer member")?;
    require_u32(
        u32::from(cursor.u16("occurrence trailer padding")?),
        0,
        "occurrence trailer padding",
    )?;
    require_u32(
        cursor.u32("occurrence trailer marker")?,
        u32::MAX,
        "occurrence trailer marker",
    )?;
    // The text has no settled role. Reading it fixes the record boundary.
    let _text = cursor.utf16(ctx, "occurrence trailer text", 65_536)?;
    require_u32(
        u32::from(cursor.u8("occurrence trailer end")?),
        0,
        "occurrence trailer end",
    )?;
    Ok(())
}

fn parse_occurrence_section(
    ctx: &DecodeContext<'_>,
    cursor: &mut Cursor<'_>,
    mut join: Option<&mut OccurrenceJoinProperties>,
) -> Result<(), CodecError> {
    cursor.u32("occurrence section state")?;
    let count = cursor.count32("occurrence section property count", 65_536)?;
    for _ in 0..count {
        cursor.boolean("occurrence property presence")?;
        let tag = cursor.u8("occurrence property tag")?;
        cursor.u32("occurrence property state")?;
        require_tag(cursor.u8("occurrence property repeated tag")?, tag)?;
        let value = parse_occurrence_value(ctx, cursor, tag)?;
        if let Some(join) = join.as_deref_mut() {
            match (tag, value) {
                (0x03, OccurrenceValue::Id(id)) => join.document_id.offer(id),
                (0x05, OccurrenceValue::Text(name)) => join.component_name.offer(name),
                _ => {}
            }
        }
        cursor.u32("occurrence property trailer")?;
    }
    Ok(())
}

fn parse_occurrence_settings(
    ctx: &DecodeContext<'_>,
    cursor: &mut Cursor<'_>,
) -> Result<(), CodecError> {
    let count = cursor.count32("occurrence setting count", 65_536)?;
    for _ in 0..count {
        cursor.utf16(ctx, "occurrence setting name", 65_536)?;
        cursor.take(16, "occurrence setting id")?;
        cursor.utf8("occurrence setting value", 65_536)?;
    }
    Ok(())
}

fn parse_occurrence_export(
    ctx: &DecodeContext<'_>,
    cursor: &mut Cursor<'_>,
    save_year: u16,
    schema: u16,
    reference_id: u32,
) -> Result<(), CodecError> {
    cursor.take(10, "occurrence export state")?;
    if (2015..2022).contains(&save_year) {
        cursor.u8("occurrence export padding")?;
    }
    let count = cursor.peek_u32("occurrence export count")?;
    let next = cursor.peek_u32_at(4, "occurrence export discriminator")?;
    if matches!(count, 0x00ff_ffff | u32::MAX) {
        cursor.u32("occurrence export sentinel")?;
        if cursor.u32("occurrence export sentinel trailer")? != 0 {
            return Err(CodecError::Malformed(
                "UFRxDoc occurrence export sentinel trailer is nonzero".into(),
            ));
        }
    } else if count > 1 || (count == 1 && next > 1) {
        if next > 0xffff {
            cursor.utf16(ctx, "occurrence export name", 65_536)?;
            cursor.take(16, "occurrence export id")?;
            cursor.utf8("occurrence export value", 65_536)?;
        } else {
            let count = cursor.count32("occurrence export count", 65_536)?;
            for _ in 0..count {
                cursor.utf16(ctx, "occurrence export name", 65_536)?;
                parse_occurrence_items(cursor)?;
                cursor.take(8, "occurrence export trailer")?;
                // Schema 9 ends an export entry after its eight state bytes;
                // the linked-name list is absent.
                if schema != 9 {
                    let linked = cursor.count32("occurrence export linked-name count", 65_536)?;
                    for _ in 0..linked {
                        cursor.utf16(ctx, "occurrence export linked name", 65_536)?;
                    }
                }
                if save_year >= 2015 {
                    cursor.u8("occurrence export padding")?;
                }
            }
        }
    } else {
        cursor.u32("occurrence export empty state")?;
    }
    if save_year >= 2022 {
        cursor.u8("occurrence export padding")?;
        cursor.u32("occurrence export trailer")?;
        if save_year >= 2026 && reference_id == 0 {
            cursor.take(16, "occurrence export document id")?;
            cursor.u32("occurrence export document state")?;
        }
    }
    Ok(())
}

fn parse_occurrence_items(cursor: &mut Cursor<'_>) -> Result<(), CodecError> {
    let count = cursor.count32("occurrence export item count", 65_536)?;
    let repeated = cursor.count32("occurrence export repeated item count", 65_536)?;
    if repeated != count {
        return Err(CodecError::malformed(format_args!(
            "UFRxDoc occurrence export item counts differ: {count} and {repeated}"
        )));
    }
    for _ in 0..count {
        cursor.boolean("occurrence export item presence")?;
        let tag = cursor.u8("occurrence export item tag")?;
        let value_count = cursor.count32("occurrence export item value count", 65_536)?;
        for _ in 0..value_count {
            require_tag(cursor.u8("occurrence export repeated tag")?, tag)?;
            parse_occurrence_item_value(cursor, tag)?;
        }
        cursor.u32("occurrence export item trailer")?;
    }
    Ok(())
}

/// A decoded occurrence property value; only the join tags are kept.
#[derive(Debug)]
enum OccurrenceValue {
    Text(String),
    Id([u8; 16]),
    Other,
}

fn parse_occurrence_value(
    ctx: &DecodeContext<'_>,
    cursor: &mut Cursor<'_>,
    tag: u8,
) -> Result<OccurrenceValue, CodecError> {
    match tag {
        0x05 => {
            return Ok(OccurrenceValue::Text(cursor.utf16(
                ctx,
                "occurrence property string",
                65_536,
            )?));
        }
        0x1e => {
            cursor.utf16(ctx, "occurrence property string", 65_536)?;
        }
        0x07 | 0x0d | 0x0f | 0x10 | 0x1d => {
            cursor.u8("occurrence property byte")?;
        }
        0x19 => {
            cursor.u32("occurrence property value")?;
        }
        0x03 => {
            return Ok(OccurrenceValue::Id(
                cursor.array("occurrence property document id")?,
            ));
        }
        0x02 | 0x11 | 0x12 | 0x13 | 0x15 | 0x16 | 0x17 | 0x18 | 0x1c | 0x1f | 0x20 | 0x22
        | 0x23 | 0x24 | 0x25 | 0x2a | 0x2b | 0x2c | 0x2d | 0x2e => {
            cursor.take(16, "occurrence property id")?;
        }
        _ => {
            return Err(CodecError::NotImplemented(format!(
                "UFRxDoc occurrence property tag {tag:#04x} is not implemented"
            )));
        }
    }
    Ok(OccurrenceValue::Other)
}

fn parse_occurrence_item_value(cursor: &mut Cursor<'_>, tag: u8) -> Result<(), CodecError> {
    match tag {
        0x05 | 0x1e => {
            let units = cursor.count32("occurrence export item string", 65_536)?;
            cursor.take(units * 2, "occurrence export item string")?;
        }
        0x07 => {
            cursor.u8("occurrence export item byte")?;
        }
        0x19 => {
            cursor.u32("occurrence export item value")?;
        }
        0x12 | 0x16 | 0x17 | 0x18 | 0x1a | 0x23 | 0x24 | 0x25 | 0x2a => {
            cursor.take(16, "occurrence export item id")?;
        }
        _ => {
            return Err(CodecError::NotImplemented(format!(
                "UFRxDoc occurrence export item tag {tag:#04x} is not implemented"
            )));
        }
    }
    Ok(())
}

fn require_tag(actual: u8, expected: u8) -> Result<(), CodecError> {
    if actual != expected {
        return Err(CodecError::malformed(format_args!(
            "UFRxDoc repeated occurrence tag is {actual:#04x}, expected {expected:#04x}"
        )));
    }
    Ok(())
}

fn require_u32(actual: u32, expected: u32, field: &'static str) -> Result<(), CodecError> {
    if actual != expected {
        return Err(CodecError::malformed(format_args!(
            "UFRxDoc {field} is {actual:#010x}, expected {expected:#010x}"
        )));
    }
    Ok(())
}

fn parse_model_states<'a>(
    ctx: &DecodeContext<'a>,
    source: View<'a>,
    cursor: &mut Cursor<'_>,
    count: usize,
    header_section_version: u16,
    assembly: bool,
) -> Result<Vec<UfrxModelState<'a>>, CodecError> {
    let suffix_len = match header_section_version {
        _ if count == 0 => 0,
        _ if !assembly => 77,
        0..=16 => 77,
        _ => 81,
    };
    // Header section version 17 counts every model state but stores a record
    // only for the primary one; the others live in the table entries.
    let version_17 = header_section_version == 17;
    let record_count = if version_17 { count.min(1) } else { count };
    let mut states = Vec::new();
    for _ in 0..record_count {
        let prefix = cursor.u8("model-state prefix")?;
        let name = cursor.utf16(ctx, "model-state name", 65_536)?;
        let state = [
            cursor.u16("model-state state")?,
            cursor.u16("model-state state")?,
        ];
        let prefix_count = cursor.u32("model-state prefix count")?;
        let parameter_count = cursor.count32("model-state parameter count", 1_000_000)?;
        let mut parameters = Vec::new();
        for _ in 0..parameter_count {
            let name = cursor.utf16(ctx, "model-state parameter name", 65_536)?;
            let tag = cursor.u8("model-state parameter tag")?;
            let kind = cursor.u16("model-state parameter kind")?;
            let state = cursor.u16("model-state parameter state")?;
            let value = match (header_section_version, tag) {
                (16..=18, 1) => String::new(),
                (17, tag) => {
                    return Err(CodecError::NotImplemented(format!(
                        "UFRxDoc version 17 model-state parameter tag {tag} is not implemented"
                    )));
                }
                _ => cursor.utf16(ctx, "model-state parameter value", 65_536)?,
            };
            parameters.push(UfrxModelStateParameter {
                name,
                tag,
                kind,
                state,
                value,
                trailer: cursor.u16("model-state parameter trailer")?,
            });
        }
        let suffix_start = cursor.position();
        cursor.take(suffix_len, "model-state suffix")?;
        let suffix = source
            .child(
                source.start() + suffix_start,
                source.start() + cursor.position(),
            )
            .ok_or_else(|| {
                CodecError::Malformed("UFRxDoc model-state suffix range is invalid".into())
            })?;
        states.push(UfrxModelState {
            prefix,
            name,
            state,
            prefix_count,
            parameters,
            suffix,
        });
    }
    Ok(states)
}

fn parse_levels_of_detail(
    ctx: &DecodeContext<'_>,
    cursor: &mut Cursor<'_>,
    count: usize,
    schema: u16,
) -> Result<Vec<UfrxLevelOfDetail>, CodecError> {
    // Schema 11 stores neither the member trailer nor the record terminator.
    let stores_framing_bytes = schema != 11;
    let mut levels = Vec::new();
    for _ in 0..count {
        let prefix = cursor.u8("level-of-detail prefix")?;
        let name = cursor.utf16(ctx, "level-of-detail name", 65_536)?;
        let state = [
            cursor.u16("level-of-detail state")?,
            cursor.u16("level-of-detail state")?,
        ];
        let member_count = cursor.count32("level-of-detail member count", 1_000_000)?;
        let mut members = Vec::new();
        for _ in 0..member_count {
            let occurrence = cursor.utf16(ctx, "level-of-detail occurrence", 65_536)?;
            let kind_byte = cursor.u8("level-of-detail member kind")?;
            let kind = match kind_byte {
                1 => UfrxLevelOfDetailMemberKind::Listed,
                2 => UfrxLevelOfDetailMemberKind::Nested {
                    state: [
                        cursor.u16("nested level-of-detail state")?,
                        cursor.u16("nested level-of-detail state")?,
                    ],
                    level_of_detail: cursor.utf16(ctx, "nested level-of-detail name", 65_536)?,
                },
                kind => {
                    return Err(CodecError::NotImplemented(format!(
                        "UFRxDoc level-of-detail member kind {kind} is not implemented"
                    )));
                }
            };
            if stores_framing_bytes && cursor.u8("level-of-detail member trailer")? != 0 {
                return Err(CodecError::Malformed(
                    "UFRxDoc level-of-detail member trailer is nonzero".into(),
                ));
            }
            members.push(UfrxLevelOfDetailMember { occurrence, kind });
        }
        if stores_framing_bytes && cursor.u8("level-of-detail terminator")? != 0 {
            return Err(CodecError::Malformed(
                "UFRxDoc level-of-detail terminator is nonzero".into(),
            ));
        }
        levels.push(UfrxLevelOfDetail {
            prefix,
            name,
            state,
            members,
        });
    }
    Ok(levels)
}

/// The schema and section-version table of a stream that the decoder does
/// not read. The u16 count bounds the table, so it takes no decoder cap.
fn parse_schema_table(source: View<'_>) -> Result<(u16, Vec<u16>), CodecError> {
    let mut cursor = Cursor::new(source);
    let schema = cursor.u16("schema")?;
    let section_count = usize::from(cursor.u16("section-version count")?);
    let mut section_versions = Vec::new();
    for _ in 0..section_count {
        section_versions.push(cursor.u16("section version")?);
    }
    Ok((schema, section_versions))
}

/// A count above the decoder's cap. The format states no maximum for it, so
/// the stream holds a form that the decoder does not read.
fn bound(
    field: &'static str,
    value: impl std::fmt::Display,
    offset: usize,
    maximum: usize,
) -> CodecError {
    CodecError::NotImplemented(format!(
        "UFRxDoc {field} value {value} at offset {offset} is above the decoder's bound {maximum}"
    ))
}

struct Cursor<'a> {
    view: View<'a>,
}

impl<'a> Cursor<'a> {
    const fn new(view: View<'a>) -> Self {
        Self { view }
    }

    fn position(&self) -> usize {
        self.view.read_len()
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

    fn u32(&mut self, field: &'static str) -> Result<u32, CodecError> {
        crate::reader::u32(&mut self.view, field)
    }

    fn i32(&mut self, field: &'static str) -> Result<i32, CodecError> {
        crate::reader::i32(&mut self.view, field)
    }

    fn u64(&mut self, field: &'static str) -> Result<u64, CodecError> {
        crate::reader::u64(&mut self.view, field)
    }

    fn array<const N: usize>(&mut self, field: &'static str) -> Result<[u8; N], CodecError> {
        crate::reader::array(&mut self.view, field)
    }

    fn peek_u32(&self, field: &'static str) -> Result<u32, CodecError> {
        self.peek_u32_at(0, field)
    }

    fn peek_u16(&self, field: &'static str) -> Result<u16, CodecError> {
        let mut view = self.view;
        crate::reader::u16(&mut view, field)
    }

    fn peek_u32_at(&self, relative: usize, field: &'static str) -> Result<u32, CodecError> {
        let mut view = self.view;
        crate::reader::take(&mut view, relative, field)?;
        crate::reader::u32(&mut view, field)
    }

    fn count16(&mut self, field: &'static str, maximum: usize) -> Result<usize, CodecError> {
        let offset = self.position();
        let value = usize::from(self.u16(field)?);
        if value > maximum {
            return Err(bound(field, value, offset, maximum));
        }
        Ok(value)
    }

    fn count32(&mut self, field: &'static str, maximum: usize) -> Result<usize, CodecError> {
        let offset = self.position();
        let value = self.u32(field)?;
        match usize::try_from(value) {
            Ok(value) if value <= maximum => Ok(value),
            _ => Err(bound(field, value, offset, maximum)),
        }
    }

    fn utf16(
        &mut self,
        ctx: &DecodeContext<'_>,
        field: &'static str,
        maximum: usize,
    ) -> Result<String, CodecError> {
        let count = self.count32(field, maximum)?;
        self.utf16_counted(ctx, field, count)
    }

    fn utf16_counted(
        &mut self,
        ctx: &DecodeContext<'_>,
        field: &'static str,
        count: usize,
    ) -> Result<String, CodecError> {
        crate::reader::utf16_text(ctx, &mut self.view, count, field, "retain UFRxDoc string")
    }

    fn utf8(&mut self, field: &'static str, maximum: usize) -> Result<String, CodecError> {
        let count = self.count32(field, maximum)?;
        let value = self.take(count, field)?;
        std::str::from_utf8(value)
            .map(str::to_owned)
            .map_err(|_| CodecError::malformed(format_args!("UFRxDoc {field} is not UTF-8")))
    }

    fn boolean(&mut self, field: &'static str) -> Result<bool, CodecError> {
        match self.u8(field)? {
            0 => Ok(false),
            1 => Ok(true),
            value => Err(CodecError::malformed(format_args!(
                "UFRxDoc {field} is {value}, expected 0 or 1"
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::test_support::test_fixtures::push_u16;
    use crate::test_support::test_fixtures::push_u32;
    use crate::test_support::test_fixtures::push_utf16;
    use cadmpeg_container::compound::CompoundStreamId;
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};

    use super::{
        parse_embedded_references, parse_occurrence_item_value, parse_occurrence_value,
        parse_occurrences, parse_schema_table, parse_stream, Cursor, OccurrenceTable,
        UfrxLevelOfDetail, UfrxLevelOfDetailMember, UfrxLevelOfDetailMemberKind,
        UfrxOccurrenceStop, UfrxState,
    };
    use crate::rse::DocumentKind;
    use crate::test_support::truncation::{displayed_truncation, located_truncation};
    use cadmpeg_container::compound::CompoundSnapshot;
    use cadmpeg_core::decode::{DecodeContext, View};
    use cadmpeg_core::CodecError;

    #[test]
    fn ufrx_unknown_property_tags_are_not_implemented() {
        let arena = DecodeArena::new();
        let (service, root) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("empty root fits service policy");
        let property_error = parse_occurrence_value(&service, &mut Cursor::new(root), 0xff)
            .expect_err("unknown property tag rejected");
        let item_error = parse_occurrence_item_value(&mut Cursor::new(root), 0xff)
            .expect_err("unknown export tag rejected");
        assert!(property_error.to_string().contains("tag 0xff"));
        assert!(item_error.to_string().contains("tag 0xff"));
    }

    #[test]
    fn malformed_ufrx_remains_an_inventory_state() {
        // Schema 15 with a section-version table shorter than five entries.
        let bytes = crate::test_support::test_fixtures::fixture_with_ufrx(&[15, 0, 3, 0]);
        let arena = DecodeArena::new();
        let (setup, root) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
                .expect("compound input fits service policy");
        let snapshot = CompoundSnapshot::new(&setup, root).expect("synthetic compound parses");
        assert!(matches!(
            super::parse(
                &setup,
                &snapshot,
                &mut crate::container::streams::Streams::default(),
                &DocumentKind::Part
            )
            .expect("malformed UFRx remains an inventory state"),
            UfrxState::Malformed { .. }
        ));
    }

    #[test]
    fn utf16_string_decodes_counted_units() {
        let bytes = [b'A', 0];
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
            .expect("build the decode context");
        assert_eq!(
            Cursor::new(root)
                .utf16_counted(&ctx, "value", 1)
                .expect("one UTF-16 unit"),
            "A"
        );
    }

    fn stream_id() -> CompoundStreamId {
        let bytes = crate::test_support::test_fixtures::fixture(true);
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic compound file fits policy");
        let snapshot = CompoundSnapshot::new(&ctx, root).expect("synthetic compound file parses");
        snapshot
            .stream("RSeStorage/RSeSegInfo")
            .expect("validated stream entry")
            .id()
    }

    fn assert_diagnostic_not_implemented(bytes: &[u8], document_kind: &DocumentKind) {
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::service())
            .expect("build the decode context");
        assert!(matches!(
            parse_stream(&ctx, root, stream_id(), document_kind),
            Err(CodecError::NotImplemented(_))
        ));
    }

    #[test]
    fn schema_15_document_kind_is_not_implemented() {
        let (bytes, _) = fixture(15);
        assert_diagnostic_not_implemented(&bytes, &DocumentKind::Unknown);
    }

    #[test]
    fn pre_schema_15_levels_of_detail_are_framed() {
        let expected = vec![
            UfrxLevelOfDetail {
                prefix: 2,
                name: "Reduced".into(),
                state: [2, 1],
                members: vec![
                    UfrxLevelOfDetailMember {
                        occurrence: "20".into(),
                        kind: UfrxLevelOfDetailMemberKind::Listed,
                    },
                    UfrxLevelOfDetailMember {
                        occurrence: "21".into(),
                        kind: UfrxLevelOfDetailMemberKind::Nested {
                            state: [2, 0],
                            level_of_detail: "Master".into(),
                        },
                    },
                ],
            },
            UfrxLevelOfDetail {
                prefix: 2,
                name: "Empty".into(),
                state: [3, 1],
                members: vec![],
            },
        ];
        for (schema, framed) in [(11_u16, false), (12, true)] {
            let bytes = with_levels_of_detail(schema, &level_of_detail_records(1, framed));
            let arena = DecodeArena::new();
            let (ctx, root) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
                    .expect("synthetic UFRxDoc fits policy");
            let document = parse_stream(&ctx, root, stream_id(), &DocumentKind::Assembly)
                .expect("levels of detail frame");
            assert_eq!(document.schema, schema);
            assert_eq!(document.levels_of_detail, expected);
            assert_eq!(document.references.len(), 1);
            assert_eq!(document.occurrences.len(), 1);
            assert_eq!(document.unparsed_tail.window(), b"tail");
        }

        let bytes = with_levels_of_detail(11, &level_of_detail_records(9, false));
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic UFRxDoc fits policy");
        assert!(matches!(
            parse_stream(&ctx, root, stream_id(), &DocumentKind::Assembly),
            Err(CodecError::NotImplemented(detail)) if detail.contains("member kind 9")
        ));
    }

    #[test]
    fn model_state_member_parameters_have_no_value() {
        for version in [16, 17, 18] {
            let mut bytes = vec![0];
            push_utf16(&mut bytes, "Primary");
            push_u16(&mut bytes, 2);
            push_u16(&mut bytes, 0);
            push_u32(&mut bytes, 0);
            push_u32(&mut bytes, 1);
            push_utf16(&mut bytes, "20");
            bytes.push(1);
            push_u16(&mut bytes, 0);
            push_u16(&mut bytes, 0);
            push_u16(&mut bytes, 0);
            let suffix_len = if version == 16 { 77 } else { 81 };
            bytes.extend(std::iter::repeat_n(0, suffix_len));
            push_u32(&mut bytes, 3);
            let arena = DecodeArena::new();
            let (ctx, root) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
                    .expect("synthetic UFRxDoc fits policy");
            let mut cursor = Cursor::new(root);
            let states = super::parse_model_states(&ctx, root, &mut cursor, 1, version, true)
                .expect("member parameter frames");
            assert_eq!(states.len(), 1);
            assert_eq!(states[0].parameters.len(), 1);
            assert_eq!(states[0].parameters[0].name, "20");
            assert_eq!(states[0].parameters[0].value, "");
            assert_eq!(states[0].parameters[0].trailer, 0);
            assert_eq!(states[0].suffix.window(), vec![0; suffix_len]);
            assert_eq!(cursor.u32("external-reference count").unwrap(), 3);
            assert_eq!(cursor.position(), bytes.len());
        }
    }

    #[test]
    fn levels_of_detail_reject_nonzero_record_terminator() {
        for terminator in [1, 2, 255] {
            let mut records = Vec::new();
            push_u32(&mut records, 1);
            records.push(2);
            push_utf16(&mut records, "Reduced");
            push_u16(&mut records, 2);
            push_u16(&mut records, 1);
            push_u32(&mut records, 0);
            records.push(terminator);
            assert_level_of_detail_malformed(&records, "level-of-detail terminator is nonzero");
        }
    }

    #[test]
    fn levels_of_detail_reject_nonzero_member_trailer() {
        for kind in [1, 2] {
            let mut records = Vec::new();
            push_u32(&mut records, 1);
            records.push(2);
            push_utf16(&mut records, "Reduced");
            push_u16(&mut records, 2);
            push_u16(&mut records, 1);
            push_u32(&mut records, 1);
            push_utf16(&mut records, "20");
            records.push(kind);
            if kind == 2 {
                push_u16(&mut records, 2);
                push_u16(&mut records, 0);
                push_utf16(&mut records, "Master");
            }
            records.push(1);
            records.push(0);
            assert_level_of_detail_malformed(&records, "level-of-detail member trailer is nonzero");
        }
    }

    fn assert_level_of_detail_malformed(records: &[u8], expected: &str) {
        let bytes = with_levels_of_detail(12, records);
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic UFRxDoc fits policy");
        assert!(matches!(
            parse_stream(&ctx, root, stream_id(), &DocumentKind::Assembly),
            Err(CodecError::Malformed(detail)) if detail.contains(expected)
        ));
    }

    /// Two level-of-detail records whose first member uses `first_kind`.
    /// `framed` stores the zero byte after each member and after each record.
    fn level_of_detail_records(first_kind: u8, framed: bool) -> Vec<u8> {
        let mut bytes = Vec::new();
        push_u32(&mut bytes, 2);
        bytes.push(2);
        push_utf16(&mut bytes, "Reduced");
        push_u16(&mut bytes, 2);
        push_u16(&mut bytes, 1);
        push_u32(&mut bytes, 2);
        push_utf16(&mut bytes, "20");
        bytes.push(first_kind);
        if framed {
            bytes.push(0);
        }
        push_utf16(&mut bytes, "21");
        bytes.push(2);
        push_u16(&mut bytes, 2);
        push_u16(&mut bytes, 0);
        push_utf16(&mut bytes, "Master");
        if framed {
            bytes.push(0);
            bytes.push(0);
        }
        bytes.push(2);
        push_utf16(&mut bytes, "Empty");
        push_u16(&mut bytes, 3);
        push_u16(&mut bytes, 1);
        push_u32(&mut bytes, 0);
        if framed {
            bytes.push(0);
        }
        bytes
    }

    /// Replaces the empty LOD count of a pre-schema-15 fixture with `records`.
    fn with_levels_of_detail(schema: u16, records: &[u8]) -> Vec<u8> {
        with_levels_of_detail_at(schema, if schema == 15 { 16 } else { 12 }, records)
    }

    fn with_levels_of_detail_at(schema: u16, header_version: u16, records: &[u8]) -> Vec<u8> {
        let (mut bytes, invariant_offset) =
            fixture_with_header_version(schema, header_version, true);
        let mut lod_count_offset = invariant_offset + 2 + 4 + 4;
        if header_version >= 13 {
            lod_count_offset += 32;
        }
        bytes.splice(
            lod_count_offset..lod_count_offset + 4,
            records.iter().copied(),
        );
        bytes
    }

    #[test]
    fn supported_schemas_frame_external_references_and_retain_the_tail() {
        for schema in 11..=15 {
            let (bytes, _) = fixture(schema);
            let arena = DecodeArena::new();
            let (ctx, root) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
                    .expect("synthetic UFRxDoc fits policy");
            let document = parse_stream(&ctx, root, stream_id(), &DocumentKind::Assembly)
                .unwrap_or_else(|error| panic!("synthetic UFRxDoc schema {schema}: {error}"));
            assert_eq!(document.schema, schema);
            assert_eq!(document.original_file_name, "synthetic.ipt");
            assert_eq!(document.references.len(), 1);
            assert_eq!(document.references[0].path, "relative/component.ipt");
            assert_eq!(document.references[0].occurrence_count, 1);
            assert_eq!(document.occurrences.len(), 1);
            assert_eq!(document.occurrences[0].occurrence_id, 7);
            assert_eq!(document.occurrences[0].occurrence_key, 42);
            assert_eq!(document.occurrences[0].title.as_deref(), Some("placed"));
            if schema == 15 {
                let representation = document
                    .representation
                    .as_ref()
                    .expect("schema 15 representation state");
                assert_eq!(representation.active_design_view, "Master");
                assert_eq!(
                    representation.design_views,
                    Some(vec![("Default".to_owned(), "DesignView".to_owned())])
                );
                assert_eq!(document.model_states.len(), 1);
                assert_eq!(document.model_states[0].prefix, 0);
                assert_eq!(document.model_states[0].name, "Master");
                assert_eq!(document.model_states[0].parameters[0].name, "width");
                assert_eq!(document.model_states[0].parameters[0].value, "12.5");
                assert_eq!(document.model_states[0].suffix.window(), &[0x5a; 77]);
            } else {
                assert!(document.representation.is_none());
                assert!(document.model_states.is_empty());
            }
            assert_eq!(document.unparsed_tail.window(), b"tail");
        }
    }

    #[test]
    fn header_section_version_17_frames_model_state_ids_and_primary_record() {
        for (header_version, file_state, suffix_len) in [(16, 0x0100, 77), (17, 0, 81)] {
            let mut bytes = Vec::new();
            push_u16(&mut bytes, 15);
            push_u16(&mut bytes, 27);
            for value in [
                31,
                19,
                header_version,
                18,
                1,
                2,
                4,
                2,
                1,
                3,
                1,
                2,
                6,
                2,
                2,
                5,
                0,
                1,
                2,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
            ] {
                push_u16(&mut bytes, value);
            }
            bytes.extend_from_slice(&[0; 32]);
            push_utf16(&mut bytes, "comment");
            bytes.extend_from_slice(&[0; 32]);
            bytes.extend_from_slice(&[0x10; 16]);
            push_u32(&mut bytes, 0);
            bytes.extend_from_slice(&[0x20; 16]);
            push_utf16(&mut bytes, "synthetic.iam");
            push_u16(&mut bytes, file_state);
            push_u32(&mut bytes, 2);
            for (kind, name, id) in [(2, "", ""), (0, "State1", "xAaaa")] {
                push_u16(&mut bytes, kind);
                push_u16(&mut bytes, 1);
                push_utf16(&mut bytes, name);
                push_u16(&mut bytes, 0x0101);
                push_u16(&mut bytes, 0);
                push_utf16(&mut bytes, id);
            }
            push_u16(&mut bytes, 1);
            push_u16(&mut bytes, 0);
            push_utf16(&mut bytes, "Default");
            push_utf16(&mut bytes, "DesignView");
            bytes.extend_from_slice(&[0; 4]);
            push_utf16(&mut bytes, "Default");
            bytes.extend_from_slice(&[0; 4]);
            push_u32(&mut bytes, 3);
            push_u16(&mut bytes, 0);
            push_u32(&mut bytes, 0);
            push_u16(&mut bytes, 1);
            push_u32(&mut bytes, 1);
            push_u32(&mut bytes, 0);
            bytes.extend_from_slice(&[0; 32]);
            push_u32(&mut bytes, 2);
            bytes.push(0);
            push_utf16(&mut bytes, "[Primary]");
            push_u16(&mut bytes, 2);
            push_u16(&mut bytes, 0);
            push_u32(&mut bytes, 0);
            push_u32(&mut bytes, 1);
            push_utf16(&mut bytes, "4");
            bytes.push(1);
            push_u16(&mut bytes, 0);
            push_u16(&mut bytes, 0);
            push_u16(&mut bytes, 1);
            bytes.extend(std::iter::repeat_n(0x5a, suffix_len));
            push_u32(&mut bytes, 0);
            push_utf16(&mut bytes, "References");
            push_u32(&mut bytes, 0);
            push_u32(&mut bytes, 0);
            // Occurrence count 0. Before section version 28 there is no
            // reserved word when the table has no block.
            push_u32(&mut bytes, 0);
            bytes.extend_from_slice(b"tail");
            let arena = DecodeArena::new();
            let (ctx, root) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
                    .expect("synthetic UFRxDoc fits policy");
            let document = parse_stream(&ctx, root, stream_id(), &DocumentKind::Assembly)
                .expect("header section version 17 UFRxDoc parses");
            assert_eq!(document.model_states.len(), 1);
            assert_eq!(document.model_states[0].name, "[Primary]");
            assert_eq!(document.model_states[0].parameters[0].name, "4");
            assert_eq!(document.model_states[0].parameters[0].tag, 1);
            assert_eq!(document.model_states[0].parameters[0].trailer, 1);
            assert_eq!(
                document.model_states[0].suffix.window(),
                vec![0x5a; suffix_len]
            );
            assert_eq!(
                document.extended_lod_table_entries,
                if header_version == 16 { 2 } else { 0 }
            );
            assert_eq!(document.caption, "References");
            assert_eq!(document.unparsed_tail.window(), b"tail");
        }
    }

    #[test]
    fn schema_15_part_stores_the_counted_design_view_list() {
        let (bytes, _) = fixture_for_kind(15, false);
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic part UFRxDoc fits policy");

        let document = parse_stream(&ctx, root, stream_id(), &DocumentKind::Part)
            .expect("schema-15 part UFRxDoc parses");

        let representation = document.representation.expect("model-state header parses");
        assert_eq!(
            representation.design_views,
            Some(vec![
                ("Default".to_owned(), "DesignView".to_owned()),
                ("Shipping".to_owned(), "Export".to_owned()),
            ])
        );
        assert_eq!(representation.active_design_view, "Master");
        assert_eq!(document.model_states.len(), 1);
        assert_eq!(document.references.len(), 1);
    }

    #[test]
    fn a_count_above_the_decoder_bound_is_an_unread_form() {
        let mut bytes = vec![15, 0];
        bytes.extend_from_slice(&300_u16.to_le_bytes());
        bytes.extend(std::iter::repeat_n(1_u8, 600));
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic UFRxDoc fits policy");
        assert!(matches!(
            parse_stream(&ctx, root, stream_id(), &DocumentKind::Assembly),
            Err(CodecError::NotImplemented(detail))
                if detail.contains("section-version count value 300")
        ));
    }

    #[test]
    fn a_foreign_schema_is_parsed_with_the_11_to_15_grammar() {
        let (bytes, _) = fixture(16);
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic UFRxDoc fits policy");
        let document = parse_stream(&ctx, root, stream_id(), &DocumentKind::Assembly)
            .expect("foreign schema uses the residual grammar");
        assert_eq!(document.schema, 16);
        assert_eq!(document.original_file_name, "synthetic.ipt");
        assert_eq!(document.references.len(), 1);
    }

    #[test]
    fn a_broken_foreign_schema_names_the_schema_as_the_probable_cause() {
        let (mut bytes, invariant_offset) = fixture(16);
        bytes[invariant_offset..invariant_offset + 2].copy_from_slice(&2_u16.to_le_bytes());
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic UFRxDoc fits policy");
        let Err(error) = parse_stream(&ctx, root, stream_id(), &DocumentKind::Assembly) else {
            panic!("broken foreign schema must recover as unsupported");
        };
        assert!(
            matches!(&error, CodecError::NotImplemented(message)
                if message.contains("foreign schema 16 is the probable cause")
                    && !message.contains("schema 16 is not implemented")),
            "expected an attempted-grammar recovery, found {error:?}"
        );
    }

    #[test]
    fn schema_11_rejects_nonzero_header_invariant() {
        let (mut bytes, invariant_offset) = fixture(11);
        bytes[invariant_offset..invariant_offset + 2].copy_from_slice(&2_u16.to_le_bytes());
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic UFRxDoc fits policy");
        assert!(parse_stream(&ctx, root, stream_id(), &DocumentKind::Assembly,).is_err());
    }

    #[test]
    fn frames_extended_occurrence_header() {
        let mut bytes = Vec::new();
        push_u32(&mut bytes, 1);
        push_u32(&mut bytes, 0);
        push_occurrence(&mut bytes, 28, 2020, 9, 17, "extended");
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic occurrence fits policy");
        let mut cursor = Cursor::new(root);

        let occurrences = parse_occurrences(&ctx, root, &mut cursor, 28, 2020, 15)
            .expect("extended occurrence parses")
            .occurrences;

        assert_eq!(occurrences.len(), 1);
        assert_eq!(occurrences[0].occurrence_id, 9);
        assert_eq!(occurrences[0].occurrence_key, 17);
        assert_eq!(occurrences[0].title.as_deref(), Some("extended"));
        assert_eq!(occurrences[0].header_padding_words, 2);
        assert_eq!(cursor.position(), bytes.len());
    }

    #[test]
    fn a_record_that_does_not_parse_ends_the_table_and_keeps_the_earlier_ones() {
        let mut bytes = Vec::new();
        push_u32(&mut bytes, 1);
        push_u32(&mut bytes, 0);
        push_occurrence(&mut bytes, 18, 2009, 9, 17, "kept");
        bytes[0..4].copy_from_slice(&2_u32.to_le_bytes());
        let second_start = bytes.len();
        push_u32(&mut bytes, 3);
        push_u32(&mut bytes, 10);
        push_u32(&mut bytes, 18);
        push_u32(&mut bytes, 0);
        push_u32(&mut bytes, 3_100_000);
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic occurrence fits policy");
        let mut cursor = Cursor::new(root);

        let table = parse_occurrences(&ctx, root, &mut cursor, 18, 2009, 11)
            .expect("a record that does not parse ends the table");

        assert_eq!(table.occurrences.len(), 1);
        assert_eq!(table.occurrences[0].occurrence_id, 9);
        let stop = table.stop.expect("the stop is reported");
        assert_eq!((stop.index, stop.count, stop.offset), (1, 2, second_start));
        assert!(stop.detail.contains("occurrence block kind"));
        assert_eq!(cursor.position(), second_start);
    }

    /// One block from before section version 28. The kind word is inside the
    /// record. Property sections are present only when `reference_id` is not 0.
    fn push_short_block(
        bytes: &mut Vec<u8>,
        section_version: u16,
        reference_id: u32,
        occurrence_id: u32,
        title: Option<&str>,
        with_join: bool,
        with_link: bool,
    ) -> Option<usize> {
        push_u32(bytes, 0);
        push_u32(bytes, reference_id);
        push_u32(bytes, occurrence_id);
        push_u32(bytes, 3);
        push_u32(bytes, 1);
        if let Some(title) = title {
            push_utf16(bytes, title);
        } else {
            push_u32(bytes, 0);
        }
        push_u32(bytes, 0);
        bytes.push(1);
        let flag_at = if section_version >= 20 {
            let at = bytes.len();
            bytes.push(0);
            Some(at)
        } else {
            None
        };
        if section_version >= 21 {
            bytes.push(0);
        }
        if reference_id != 0 {
            if with_join {
                push_u32(bytes, 2);
                push_u32(bytes, 2);
                bytes.extend_from_slice(&[1, 0x03]);
                push_u32(bytes, 1);
                bytes.push(0x03);
                bytes.extend_from_slice(&[0x44; 16]);
                push_u32(bytes, 0);
                bytes.extend_from_slice(&[1, 0x05]);
                push_u32(bytes, 1);
                bytes.push(0x05);
                push_utf16(bytes, "bracket");
                push_u32(bytes, 0);
            } else {
                for _ in 0..2 {
                    push_u32(bytes, 0);
                    push_u32(bytes, 0);
                }
            }
            if with_join {
                push_u32(bytes, 0);
                push_u32(bytes, 0);
            }
        }
        if with_link {
            push_u32(bytes, 1);
            push_utf16(bytes, "mate");
            bytes.extend_from_slice(&[0x11; 16]);
            push_u32(bytes, 3);
            bytes.extend_from_slice(b"1:2");
        } else {
            push_u32(bytes, 0);
        }
        push_u32(bytes, 0);
        push_u32(bytes, 7);
        for _ in 0..(if section_version < 20 { 2 } else { 3 }) {
            bytes.push(0);
        }
        flag_at
    }

    fn with_short_table(
        bytes: &[u8],
        section_version: u16,
        check: impl FnOnce(&OccurrenceTable<'_>),
    ) {
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default())
            .expect("synthetic occurrence fits policy");
        let mut cursor = Cursor::new(root);
        let table = parse_occurrences(&ctx, root, &mut cursor, section_version, 2014, 11)
            .expect("short occurrence parses");
        assert_eq!(cursor.position(), bytes.len());
        check(&table);
    }

    #[test]
    fn a_legacy_occurrence_frames_its_title_join_properties_and_links() {
        let mut bytes = Vec::new();
        push_u32(&mut bytes, 1);
        let _flag_at = push_short_block(&mut bytes, 18, 3, 9, Some("Part4"), true, true);
        with_short_table(&bytes, 18, |table| {
            let [occurrence] = table.occurrences.as_slice() else {
                panic!("one occurrence");
            };
            assert_eq!(occurrence.title.as_deref(), Some("Part4"));
            assert_eq!(occurrence.occurrence_id, 9);
            assert_eq!(occurrence.occurrence_key, 3);
            assert_eq!(occurrence.prototype_document_id, Some([0x44; 16]));
            assert_eq!(occurrence.component_name.as_deref(), Some("bracket"));
            assert_eq!(occurrence.source.window().len(), bytes.len() - 4);
        });

        let mut untitled = Vec::new();
        push_u32(&mut untitled, 1);
        let _flag_at = push_short_block(&mut untitled, 21, 3, 9, None, true, false);
        with_short_table(&untitled, 21, |table| {
            assert_eq!(table.occurrences[0].title, None);
            assert_eq!(
                table.occurrences[0].component_name.as_deref(),
                Some("bracket")
            );
        });

        // Section version 20 admits a flag of 1.
        let mut flagged = Vec::new();
        push_u32(&mut flagged, 1);
        let flag_at = push_short_block(&mut flagged, 20, 3, 9, None, true, false)
            .expect("section version 20 stores a flag");
        flagged[flag_at] = 1;
        with_short_table(&flagged, 20, |table| {
            assert_eq!(table.occurrences.len(), 1);
        });

        // A kind other than 0 ends the table at that block.
        let mut rejected = Vec::new();
        push_u32(&mut rejected, 1);
        let kind_at = rejected.len();
        let _flag_at = push_short_block(&mut rejected, 18, 3, 9, None, false, false);
        rejected[kind_at..kind_at + 4].copy_from_slice(&7_u32.to_le_bytes());
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&rejected, &arena, &DecodePolicy::default())
                .expect("synthetic occurrence fits policy");
        let mut cursor = Cursor::new(root);
        let table = parse_occurrences(&ctx, root, &mut cursor, 18, 2014, 11)
            .expect("a bad kind ends the table");
        assert!(table.occurrences.is_empty());
        let stop = table.stop.expect("the stop is reported");
        assert_eq!(stop.offset, kind_at);
        assert!(stop.detail.contains("occurrence block kind"));
        assert_eq!(cursor.position(), kind_at);

        // A nonzero tail byte ends the table at that block.
        {
            let mut dirty = Vec::new();
            push_u32(&mut dirty, 1);
            let _flag_at = push_short_block(&mut dirty, 18, 3, 9, None, false, false);
            let last = dirty.len() - 1;
            dirty[last] = 1;
            let arena = DecodeArena::new();
            let (ctx, root) =
                DecodeContext::from_root_bytes(&dirty, &arena, &DecodePolicy::default())
                    .expect("synthetic occurrence fits policy");
            let mut cursor = Cursor::new(root);
            let table = parse_occurrences(&ctx, root, &mut cursor, 18, 2014, 11)
                .expect("a nonzero block end stops the table");
            assert!(table.occurrences.is_empty());
            assert!(table
                .stop
                .expect("the stop is reported")
                .detail
                .contains("occurrence block end"));
        }
    }

    #[test]
    fn a_block_without_a_reference_has_no_property_sections() {
        let mut bytes = Vec::new();
        push_u32(&mut bytes, 2);
        let _flag_at = push_short_block(&mut bytes, 18, 3, 9, None, true, false);
        let _flag_at = push_short_block(&mut bytes, 18, 0, 10, None, false, false);
        with_short_table(&bytes, 18, |table| {
            assert_eq!(table.occurrences.len(), 2);
            assert_eq!(table.occurrences[0].reference_id, 3);
            assert_eq!(table.occurrences[0].prototype_document_id, Some([0x44; 16]));
            assert_eq!(table.occurrences[1].reference_id, 0);
            assert_eq!(table.occurrences[1].occurrence_id, 10);
            assert_eq!(table.occurrences[1].prototype_document_id, None);
            assert_eq!(table.occurrences[1].component_name, None);
        });
    }

    /// One section-28 occurrence record whose export table holds two entries
    /// that end after their eight state bytes.
    fn schema_9_occurrence() -> Vec<u8> {
        let mut bytes = Vec::new();
        push_u32(&mut bytes, 1);
        push_u32(&mut bytes, 0);
        push_u32(&mut bytes, 3);
        push_u32(&mut bytes, 9);
        push_u32(&mut bytes, 3);
        push_u32(&mut bytes, 1);
        push_u32(&mut bytes, 0);
        push_extended_header(&mut bytes, 2, [0, 1, 0]);
        for _ in 0..2 {
            push_u32(&mut bytes, 0);
            push_u32(&mut bytes, 0);
        }
        push_u32(&mut bytes, 0);
        bytes.extend_from_slice(&[0; 10]);
        push_u32(&mut bytes, 2);
        for name in ["1", "2"] {
            push_utf16(&mut bytes, name);
            push_u32(&mut bytes, 1);
            push_u32(&mut bytes, 1);
            bytes.extend_from_slice(&[1, 0x19]);
            push_u32(&mut bytes, 1);
            bytes.push(0x19);
            push_u32(&mut bytes, 1);
            push_u32(&mut bytes, 0);
            bytes.extend_from_slice(&[0; 8]);
        }
        bytes
    }

    #[test]
    fn a_schema_9_export_entry_has_no_linked_names() {
        let bytes = schema_9_occurrence();
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic occurrence fits policy");
        let mut cursor = Cursor::new(root);
        let occurrences = parse_occurrences(&ctx, root, &mut cursor, 28, 2009, 9)
            .expect("schema 9 occurrence parses")
            .occurrences;
        assert_eq!(occurrences.len(), 1);
        assert_eq!(occurrences[0].reference_id, 3);
        assert_eq!(occurrences[0].occurrence_id, 9);
        assert_eq!(cursor.position(), bytes.len());

        // Schema 11 reads the second entry's name as a linked-name count.
        let mut cursor = Cursor::new(root);
        let table = parse_occurrences(&ctx, root, &mut cursor, 28, 2009, 11)
            .expect("a record that does not parse ends the table");
        assert!(table.occurrences.is_empty());
        assert_eq!(table.stop.expect("stop is reported").index, 0);
    }

    #[test]
    fn schema_9_is_read_with_the_supported_grammar() {
        let (mut bytes, invariant_offset) = fixture(9);
        bytes[invariant_offset..invariant_offset + 2].copy_from_slice(&2_u16.to_le_bytes());
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic UFRxDoc fits policy");
        assert!(matches!(
            parse_stream(&ctx, root, stream_id(), &DocumentKind::Assembly),
            Err(CodecError::Malformed(_))
        ));
    }

    #[test]
    fn frames_extended_embedded_reference() {
        let mut bytes = Vec::new();
        push_u32(&mut bytes, 1);
        push_u32(&mut bytes, 3);
        bytes.extend_from_slice(&44_u64.to_le_bytes());
        push_u32(&mut bytes, 5);
        push_u32(&mut bytes, 6);
        push_u32(&mut bytes, 7);
        push_utf16(&mut bytes, "embedded/component.ipt");
        bytes.extend_from_slice(&(-2_i32).to_le_bytes());
        push_utf16(&mut bytes, "library");
        push_u16(&mut bytes, 8);
        push_utf16(&mut bytes, "component");
        bytes.extend_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
        bytes.push(0);
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic embedded reference fits policy");
        let mut cursor = Cursor::new(root);

        let references = parse_embedded_references(&ctx, root, &mut cursor, 7)
            .expect("extended embedded reference parses");

        let [reference] = references.as_slice() else {
            panic!("one embedded reference must parse");
        };
        assert_eq!(reference.value_0, 3);
        assert_eq!(reference.filetime, 44);
        assert_eq!(reference.extended_value, Some(6));
        assert_eq!(reference.path, "embedded/component.ipt");
        assert_eq!(reference.state_values, [1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(reference.source.window().len() + 5, bytes.len());
        assert_eq!(cursor.position(), bytes.len());
    }

    fn fixture(schema: u16) -> (Vec<u8>, usize) {
        fixture_for_kind(schema, true)
    }

    fn fixture_for_kind(schema: u16, assembly: bool) -> (Vec<u8>, usize) {
        let header_section_version = if schema == 15 { 16 } else { 12 };
        fixture_with_header_version(schema, header_section_version, assembly)
    }

    fn fixture_with_header_version(
        schema: u16,
        header_section_version: u16,
        assembly: bool,
    ) -> (Vec<u8>, usize) {
        let mut bytes = Vec::new();
        push_u16(&mut bytes, schema);
        push_u16(&mut bytes, if schema == 15 { 27 } else { 23 });
        for value in [
            31,
            19,
            header_section_version,
            18,
            1,
            2,
            4,
            2,
            1,
            3,
            1,
            2,
            6,
            2,
            2,
            5,
            0,
            1,
            2,
            0,
            0,
            0,
            0,
        ] {
            push_u16(&mut bytes, value);
        }
        if schema == 15 {
            for _ in 0..4 {
                push_u16(&mut bytes, 0);
            }
        }
        bytes.extend_from_slice(&[0; 32]);
        push_utf16(&mut bytes, "comment");
        bytes.extend_from_slice(&[0; 32]);
        bytes.extend_from_slice(&[0x10; 16]);
        push_u32(&mut bytes, 0);
        bytes.extend_from_slice(&[0x20; 16]);
        push_utf16(&mut bytes, "synthetic.ipt");
        push_u16(&mut bytes, 0);
        push_u32(&mut bytes, 0);
        push_u32(&mut bytes, 0);
        push_u16(&mut bytes, 0);
        let design_view_count = match (schema, assembly) {
            (15, true) => 1,
            (15, false) => 2,
            _ => 0,
        };
        push_u16(&mut bytes, design_view_count);
        if schema == 15 {
            push_u16(&mut bytes, 0);
            push_utf16(&mut bytes, "Default");
            push_utf16(&mut bytes, "DesignView");
            if !assembly {
                push_utf16(&mut bytes, "Shipping");
                push_utf16(&mut bytes, "Export");
            }
            bytes.extend_from_slice(&[0; 4]);
            push_utf16(&mut bytes, "Master");
            bytes.extend_from_slice(&[0; 4]);
        } else {
            push_utf16(&mut bytes, "Default");
            bytes.extend_from_slice(&[0; 4]);
            push_u16(&mut bytes, 0);
        }
        push_u32(&mut bytes, 3);
        push_u16(&mut bytes, 0);
        if schema == 15 && header_section_version >= 16 {
            push_u32(&mut bytes, 0);
        }
        let invariant_offset = bytes.len();
        push_u16(&mut bytes, 1);
        push_u32(&mut bytes, 1);
        push_u32(&mut bytes, 0);
        if header_section_version >= 13 {
            bytes.extend_from_slice(&[0; 32]);
        }
        if schema == 15 {
            push_u32(&mut bytes, 1);
            bytes.push(0);
            push_utf16(&mut bytes, "Master");
            push_u16(&mut bytes, 2);
            push_u16(&mut bytes, 0);
            push_u32(&mut bytes, 0);
            push_u32(&mut bytes, 1);
            push_utf16(&mut bytes, "width");
            bytes.push(2);
            push_u16(&mut bytes, 0x48);
            push_u16(&mut bytes, 1);
            push_utf16(&mut bytes, "12.5");
            push_u16(&mut bytes, 0);
            bytes.extend_from_slice(&[0x5a; 77]);
        } else {
            push_u32(&mut bytes, 0);
        }
        push_u32(&mut bytes, 1);
        push_utf16(&mut bytes, "References");
        push_u32(&mut bytes, 0);
        push_utf16(&mut bytes, "relative/component.ipt");
        bytes.extend_from_slice(&(-1_i32).to_le_bytes());
        push_utf16(&mut bytes, "library");
        push_u16(&mut bytes, 0);
        push_utf16(&mut bytes, "component");
        push_u32(&mut bytes, 0);
        push_u16(&mut bytes, 1);
        push_u16(&mut bytes, 2);
        bytes.extend_from_slice(&[0x31; 16]);
        bytes.extend_from_slice(&[0x32; 16]);
        push_u32(&mut bytes, 7);
        push_u32(&mut bytes, 1);
        push_u32(&mut bytes, 12);
        push_u32(&mut bytes, 4);
        push_u32(&mut bytes, 0);
        push_u32(&mut bytes, 1);
        push_u32(&mut bytes, 0);
        push_occurrence(&mut bytes, 18, 0, 7, 42, "placed");
        bytes.extend_from_slice(b"tail");
        (bytes, invariant_offset)
    }

    #[test]
    fn a_family_member_reference_ends_in_its_row_and_a_u32() {
        let (bytes, _) = fixture(12);
        let mut record_tail = Vec::new();
        for value in [7_u32, 1, 12, 4] {
            push_u32(&mut record_tail, value);
        }
        let at = bytes
            .windows(record_tail.len())
            .position(|window| window == record_tail)
            .expect("the fixture reference identifiers")
            + record_tail.len();
        let mut flagged = bytes.clone();
        flagged[at - 4..at].copy_from_slice(&0x24_u32.to_le_bytes());
        let mut trailer = Vec::new();
        push_utf16(&mut trailer, "component-02");
        push_u32(&mut trailer, 2);
        flagged.splice(at..at, trailer);
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&flagged, &arena, &DecodePolicy::default())
                .expect("synthetic UFRxDoc fits policy");

        let document = parse_stream(&ctx, root, stream_id(), &DocumentKind::Assembly)
            .expect("the trailer keeps the reference table framed");

        assert_eq!(
            document.references[0].member,
            Some(super::InventorFamilyMember {
                row: "component-02".to_owned(),
                value: 2,
            })
        );
        assert_eq!(document.references[0].flags, 0x24);
        assert_eq!(document.occurrences.len(), 1);
        assert_eq!(document.unparsed_tail.window(), b"tail");

        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic UFRxDoc fits policy");
        let plain = parse_stream(&ctx, root, stream_id(), &DocumentKind::Assembly)
            .expect("an unflagged reference parses");
        assert_eq!(plain.references[0].member, None);
    }

    #[test]
    fn schema_15_header_section_version_15_omits_header_state_1_extension() {
        for (assembly, kind) in [(true, DocumentKind::Assembly), (false, DocumentKind::Part)] {
            let (bytes, invariant_offset) = fixture_with_header_version(15, 15, assembly);
            let arena = DecodeArena::new();
            let (ctx, root) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
                    .expect("synthetic schema-15 v15 UFRxDoc fits policy");

            let document = parse_stream(&ctx, root, stream_id(), &kind)
                .expect("schema-15 UFRxDoc at section-version entry 2 value 15 parses");

            assert_eq!(document.schema, 15);
            assert_eq!(document.section_versions[2], 15);
            assert_eq!(document.model_states.len(), 1);
            assert_eq!(document.references.len(), 1);
            assert_eq!(document.occurrences.len(), 1);
            assert_eq!(document.unparsed_tail.window(), b"tail");

            // Inserting the entry-2-version-16 extension shifts the invariant word to 0.
            let mut with_extension = bytes;
            with_extension.splice(invariant_offset..invariant_offset, 0_u32.to_le_bytes());
            let (ctx, root) =
                DecodeContext::from_root_bytes(&with_extension, &arena, &DecodePolicy::default())
                    .expect("synthetic UFRxDoc fits policy");
            assert!(matches!(
                parse_stream(&ctx, root, stream_id(), &kind),
                Err(CodecError::Malformed(_))
            ));
        }
    }

    #[test]
    fn a_2023_save_stores_the_header_state_1_extension_at_section_version_15() {
        const SAVE_MAJOR_OFFSET: usize = 4 + 27 * 2 + 2;
        for (assembly, kind) in [(true, DocumentKind::Assembly), (false, DocumentKind::Part)] {
            for (major, stores_extension) in [(26, false), (27, true)] {
                let (mut bytes, invariant_offset) = fixture_with_header_version(15, 15, assembly);
                bytes[SAVE_MAJOR_OFFSET] = major;
                let mut extended = bytes.clone();
                extended.splice(invariant_offset..invariant_offset, 0_u32.to_le_bytes());
                for (source, has_extension) in [(&bytes, false), (&extended, true)] {
                    let arena = DecodeArena::new();
                    let (ctx, root) =
                        DecodeContext::from_root_bytes(source, &arena, &DecodePolicy::default())
                            .expect("synthetic UFRxDoc fits policy");
                    let parsed = parse_stream(&ctx, root, stream_id(), &kind);
                    if has_extension == stores_extension {
                        let document = parsed.expect("the save year selects this header form");
                        assert_eq!(document.model_states.len(), 1);
                        assert_eq!(document.references.len(), 1);
                        assert_eq!(document.references[0].path, "relative/component.ipt");
                    } else {
                        assert!(matches!(parsed, Err(CodecError::Malformed(_))));
                    }
                }
            }
        }
    }

    fn push_occurrence(
        bytes: &mut Vec<u8>,
        section_version: u16,
        save_year: u16,
        occurrence_id: u32,
        occurrence_key: u32,
        title: &str,
    ) {
        push_named_occurrence(
            bytes,
            section_version,
            save_year,
            (occurrence_id, occurrence_key, title),
            None,
        );
    }

    /// The extended header: zero padding, marker `0x2080`, and the state words.
    fn push_extended_header(bytes: &mut Vec<u8>, padding_words: usize, state: [u32; 3]) {
        for _ in 0..padding_words {
            push_u16(bytes, 0);
        }
        push_u16(bytes, 0x2080);
        for word in state {
            push_u32(bytes, word);
        }
    }

    /// The name block that follows the first extended header of a record whose
    /// second state word is 0.
    fn push_name_block(bytes: &mut Vec<u8>, name: &str) {
        for _ in 0..3 {
            push_u16(bytes, 0);
        }
        push_u32(bytes, u32::MAX);
        push_u32(bytes, 0);
        push_u32(bytes, 0);
        bytes.push(0);
        for word in [1, 2, 2, 1] {
            push_u32(bytes, word);
        }
        push_utf16(bytes, name);
    }

    /// An occurrence record. Before section version 28 the caller writes the
    /// block kind, and the record ends at the link-list trailer. At section
    /// version 28 or later a name block, when given, sits between two extended
    /// headers.
    fn push_named_occurrence(
        bytes: &mut Vec<u8>,
        section_version: u16,
        save_year: u16,
        (occurrence_id, occurrence_key, title): (u32, u32, &str),
        name_block: Option<&str>,
    ) {
        push_u32(bytes, 1);
        push_u32(bytes, occurrence_id);
        push_u32(bytes, occurrence_key);
        push_u32(bytes, 0);
        push_utf16(bytes, title);
        if section_version >= 28 {
            match name_block {
                Some(name) => {
                    push_extended_header(bytes, 2, [0, 0, 0]);
                    push_name_block(bytes, name);
                    push_extended_header(bytes, 3, [0, 1, 0]);
                }
                None => push_extended_header(bytes, 2, [0, 1, 0]),
            }
        } else {
            push_u32(bytes, 0);
            bytes.push(1);
            if section_version >= 20 {
                bytes.push(0);
            }
            if section_version >= 21 {
                bytes.push(0);
            }
        }
        for _ in 0..2 {
            push_u32(bytes, 0);
            push_u32(bytes, 0);
        }
        push_u32(bytes, 0);
        if section_version < 28 {
            push_u32(bytes, 0);
            push_u32(bytes, 0);
            for _ in 0..(if section_version < 20 { 2 } else { 3 }) {
                bytes.push(0);
            }
        } else {
            bytes.extend_from_slice(&[0; 10]);
            if (2015..2022).contains(&save_year) {
                bytes.push(0);
            }
            push_u32(bytes, 0x00ff_ffff);
            push_u32(bytes, 0);
            if save_year >= 2022 {
                bytes.push(0);
                push_u32(bytes, 0);
            }
        }
    }

    #[test]
    fn a_2022_or_later_export_section_moves_its_padding_to_the_end() {
        for save_year in [2022, 2025] {
            let mut bytes = Vec::new();
            push_u32(&mut bytes, 1);
            push_u32(&mut bytes, 0);
            push_occurrence(&mut bytes, 28, save_year, 9, 17, "current");
            let arena = DecodeArena::new();
            let (ctx, root) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
                    .expect("synthetic occurrence fits policy");
            let mut cursor = Cursor::new(root);
            let occurrences = parse_occurrences(&ctx, root, &mut cursor, 28, save_year, 15)
                .expect("2022+ occurrence parses")
                .occurrences;
            assert_eq!(occurrences.len(), 1);
            assert_eq!(cursor.position(), bytes.len());

            // The 2021 layout reads the padding byte where the 2022+ sentinel starts.
            let mut cursor = Cursor::new(root);
            assert!(parse_occurrences(&ctx, root, &mut cursor, 28, 2021, 15)
                .map_or(true, |_| cursor.position() != bytes.len()));
        }
    }

    /// Parses `count` entries over `bytes` with section version 28.
    fn parse_table(bytes: &[u8], save_year: u16) -> Result<OccurrenceTableShape, CodecError> {
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default())
            .expect("synthetic occurrence fits policy");
        let mut cursor = Cursor::new(root);
        let table = parse_occurrences(&ctx, root, &mut cursor, 28, save_year, 15)?;
        Ok(OccurrenceTableShape {
            names: table
                .occurrences
                .iter()
                .map(|occurrence| occurrence.header_name.clone())
                .collect(),
            titles: table
                .occurrences
                .iter()
                .map(|occurrence| occurrence.title.clone())
                .collect(),
            padding: table
                .occurrences
                .iter()
                .map(|occurrence| occurrence.header_padding_words)
                .collect(),
            ids: table
                .occurrences
                .iter()
                .map(|occurrence| occurrence.occurrence_id)
                .collect(),
            stopped: table.stop.is_some(),
            end: cursor.position(),
            len: bytes.len(),
        })
    }

    struct OccurrenceTableShape {
        names: Vec<Option<String>>,
        titles: Vec<Option<String>>,
        padding: Vec<u8>,
        ids: Vec<u32>,
        stopped: bool,
        end: usize,
        len: usize,
    }

    fn table_with_name_block(count: u32, save_year: u16) -> Vec<u8> {
        let mut bytes = Vec::new();
        push_u32(&mut bytes, count);
        push_u32(&mut bytes, 0);
        push_named_occurrence(&mut bytes, 28, save_year, (1, 1, ""), Some("root"));
        push_occurrence(&mut bytes, 28, save_year, 3, 3, "leaf");
        bytes
    }

    #[test]
    fn a_name_block_counts_as_a_table_entry_and_is_retained() {
        let bytes = table_with_name_block(3, 2025);
        let table = parse_table(&bytes, 2025).expect("the table parses");
        assert!(!table.stopped);
        assert_eq!(table.end, table.len);
        assert_eq!(
            table.names,
            [Some("root".to_owned()), None],
            "the block belongs to the first record only"
        );
        assert_eq!(table.titles, [None, Some("leaf".to_owned())]);
        assert_eq!(table.padding, [3, 2]);
        assert_eq!(table.ids, [2, 3], "the block entry takes the next id");
    }

    #[test]
    fn a_name_block_beyond_the_declared_count_ends_the_table() {
        for count in [1_u32, 2] {
            let records = usize::try_from(count).expect("the count fits usize");
            let mut bytes = Vec::new();
            push_u32(&mut bytes, count);
            push_u32(&mut bytes, 0);
            if count == 2 {
                push_occurrence(&mut bytes, 28, 2025, 1, 1, "leaf");
            }
            let stop_offset = bytes.len();
            push_named_occurrence(&mut bytes, 28, 2025, (2, 2, ""), Some("root"));
            let arena = DecodeArena::new();
            let (ctx, root) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
                    .expect("synthetic occurrence fits policy");
            let mut cursor = Cursor::new(root);
            let table = parse_occurrences(&ctx, root, &mut cursor, 28, 2025, 15)
                .expect("the preceding occurrences are kept");
            assert_eq!(table.occurrences.len(), records - 1);
            if count == 2 {
                assert_eq!(table.occurrences[0].occurrence_id, 1);
                assert_eq!(table.occurrences[0].title.as_deref(), Some("leaf"));
            }
            assert_eq!(cursor.position(), stop_offset);
            assert_eq!(
                table.stop,
                Some(UfrxOccurrenceStop {
                    index: records,
                    count: records,
                    offset: stop_offset,
                    detail: "UFRxDoc occurrence name block exceeds the occurrence count".into(),
                })
            );
        }
    }

    #[test]
    fn an_extended_header_state_outside_the_observed_domain_ends_the_table() {
        for second_word in [2_u32, 3, u32::MAX] {
            let mut bytes = Vec::new();
            push_u32(&mut bytes, 1);
            push_u32(&mut bytes, 0);
            push_occurrence(&mut bytes, 28, 2025, 9, 17, "bad");
            let marker = bytes
                .windows(2)
                .position(|pair| pair == [0x80, 0x20])
                .expect("marker present");
            bytes[marker + 6..marker + 10].copy_from_slice(&second_word.to_le_bytes());
            let table = parse_table(&bytes, 2025).expect("a bad record ends the table");
            assert!(table.stopped, "second word {second_word:#x}");
            assert!(table.names.is_empty());
        }
    }

    #[test]
    fn a_malformed_name_block_ends_the_table() {
        for (offset, replacement) in [(0, 1_u32), (4, 0xffff_fffe), (8, 1)] {
            let mut bytes = table_with_name_block(3, 2025);
            let marker = bytes
                .windows(2)
                .position(|pair| pair == [0x80, 0x20])
                .expect("marker present");
            let block = marker + 2 + 12 + 6;
            bytes[block + offset..block + offset + 4].copy_from_slice(&replacement.to_le_bytes());
            let table = parse_table(&bytes, 2025).expect("a bad record ends the table");
            assert!(table.stopped, "offset {offset}");
            assert!(table.names.is_empty());
        }
    }

    #[test]
    fn a_name_block_followed_by_a_second_name_block_ends_the_table() {
        let mut bytes = Vec::new();
        push_u32(&mut bytes, 3);
        push_u32(&mut bytes, 0);
        push_u32(&mut bytes, 1);
        push_u32(&mut bytes, 1);
        push_u32(&mut bytes, 1);
        push_u32(&mut bytes, 0);
        push_u32(&mut bytes, 0);
        push_extended_header(&mut bytes, 2, [0, 0, 0]);
        push_name_block(&mut bytes, "root");
        push_extended_header(&mut bytes, 2, [0, 0, 0]);
        let table = parse_table(&bytes, 2025).expect("a bad record ends the table");
        assert!(table.stopped);
        assert!(table.names.is_empty());
        assert_eq!(table.end, 8);
    }

    #[test]
    fn a_title_count_is_the_code_unit_count_in_every_save_year() {
        for (year, title) in [(2022, "before"), (2024, "current"), (2025, "later")] {
            let mut bytes = Vec::new();
            push_u32(&mut bytes, 1);
            push_u32(&mut bytes, 0);
            push_occurrence(&mut bytes, 28, year, 9, 17, title);
            let table = parse_table(&bytes, year).expect("the table parses");
            assert!(!table.stopped, "year {year}");
            assert_eq!(table.end, table.len, "year {year}");
            assert_eq!(table.titles, [Some(title.to_owned())], "year {year}");
        }
    }

    /// A separately counted title after a marker word is not the record.
    #[test]
    fn a_separately_counted_title_does_not_parse() {
        let mut bytes = Vec::new();
        push_u32(&mut bytes, 1);
        push_u32(&mut bytes, 0);
        push_u32(&mut bytes, 1);
        push_u32(&mut bytes, 9);
        push_u32(&mut bytes, 17);
        push_u32(&mut bytes, 0);
        push_u32(&mut bytes, 1);
        push_utf16(&mut bytes, "before");
        push_extended_header(&mut bytes, 2, [0, 1, 0]);
        let table = parse_table(&bytes, 2024).expect("a bad record ends the table");
        assert!(table.stopped);
        assert!(table.titles.is_empty());
    }

    #[test]
    fn a_name_block_with_an_unreadable_name_ends_the_table() {
        let mut bytes = table_with_name_block(3, 2025);
        let marker = bytes
            .windows(2)
            .position(|pair| pair == [0x80, 0x20])
            .expect("marker present");
        let block = marker + 2 + 12 + 6;
        // The name length, after the `1, 2, 2, 1` words.
        let length = block + 13 + 16;
        bytes[length..length + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        let table = parse_table(&bytes, 2025).expect("a bad record ends the table");
        assert!(table.stopped);
        assert!(table.names.is_empty());
        assert_eq!(table.end, 8);
    }

    #[test]
    fn an_empty_trailer_before_a_zero_reference_id_ends_the_record() {
        let mut bytes = Vec::new();
        push_u32(&mut bytes, 2);
        push_u32(&mut bytes, 0);
        push_u32(&mut bytes, 4);
        push_u32(&mut bytes, 9);
        push_u32(&mut bytes, 3);
        push_u32(&mut bytes, 1);
        push_u32(&mut bytes, 0);
        push_extended_header(&mut bytes, 3, [0, 0, 0]);
        push_u32(&mut bytes, 0);
        push_u16(&mut bytes, 0);
        push_u32(&mut bytes, u32::MAX);
        push_utf16(&mut bytes, "");
        bytes.push(0);
        // The next record has `reference_id` 0 and the words `1, 2, 2, 1`, so
        // the trailer and that record's first twenty bytes match a name block
        // through its state words.
        let next = bytes.len();
        push_named_occurrence(&mut bytes, 28, 2023, (1, 2, "A"), None);
        bytes[next..next + 4].copy_from_slice(&0_u32.to_le_bytes());
        bytes[next + 12..next + 16].copy_from_slice(&2_u32.to_le_bytes());
        let table = parse_table(&bytes, 2023).expect("the table parses");
        assert!(!table.stopped);
        assert_eq!(table.ids, [9, 1]);
        assert_eq!(table.names, [None, None]);
        assert_eq!(table.end, bytes.len());
    }

    #[test]
    fn a_no_section_trailer_with_text_ends_the_record() {
        let mut bytes = Vec::new();
        push_u32(&mut bytes, 1);
        push_u32(&mut bytes, 0);
        push_u32(&mut bytes, 4);
        push_u32(&mut bytes, 9);
        push_u32(&mut bytes, 3);
        push_u32(&mut bytes, 1);
        push_u32(&mut bytes, 0);
        push_extended_header(&mut bytes, 3, [0, 0, 0]);
        push_u32(&mut bytes, 7);
        push_u16(&mut bytes, 0);
        push_u32(&mut bytes, u32::MAX);
        push_utf16(&mut bytes, "n");
        bytes.push(0);
        let end = bytes.len();
        let table = parse_table(&bytes, 2023).expect("the trailer record parses");
        assert!(!table.stopped);
        assert_eq!(table.end, end);
        assert_eq!(table.ids, [9]);
        assert_eq!(table.names, [None]);
        assert_eq!(table.titles, [None]);
    }

    #[test]
    fn a_second_state_word_of_zero_without_a_name_block_ends_the_record() {
        let mut bytes = Vec::new();
        push_u32(&mut bytes, 1);
        push_u32(&mut bytes, 0);
        push_u32(&mut bytes, 4);
        push_u32(&mut bytes, 9);
        push_u32(&mut bytes, 3);
        push_u32(&mut bytes, 1);
        push_u32(&mut bytes, 0);
        push_extended_header(&mut bytes, 3, [0, 0, 0]);
        push_u32(&mut bytes, 0);
        push_u16(&mut bytes, 0);
        push_u32(&mut bytes, u32::MAX);
        push_utf16(&mut bytes, "");
        bytes.push(0);
        let end = bytes.len();
        bytes.push(0xff);
        let table = parse_table(&bytes, 2023).expect("the trailer record parses");
        assert!(!table.stopped);
        assert_eq!(table.end, end);
        assert_eq!(table.ids, [9]);
        assert_eq!(table.names, [None]);
        assert_eq!(table.titles, [None]);
    }

    #[test]
    fn occurrence_property_tag_0x2e_holds_a_16_byte_identifier() {
        let mut bytes = vec![0x2e; 16];
        bytes.push(0xff);
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic property fits policy");
        let mut cursor = Cursor::new(root);
        parse_occurrence_value(&ctx, &mut cursor, 0x2e).expect("tag 0x2e parses");
        assert_eq!(cursor.position(), 16);
    }

    /// One model state named "Master" with no parameters, a `suffix_len`-byte
    /// suffix, and four trailing bytes.
    fn model_state_record(suffix_len: usize) -> Vec<u8> {
        let mut bytes = vec![0];
        push_utf16(&mut bytes, "Master");
        push_u16(&mut bytes, 2);
        push_u16(&mut bytes, 0);
        push_u32(&mut bytes, 0);
        push_u32(&mut bytes, 0);
        bytes.extend(std::iter::repeat_n(0x5a, suffix_len));
        bytes.extend_from_slice(b"tail");
        bytes
    }

    #[test]
    fn model_state_suffix_length_follows_document_kind_and_section_version_entry_2() {
        for (version, assembly, suffix_len) in [
            (16, true, 77),
            (18, true, 81),
            (19, true, 81),
            (16, false, 77),
            (17, false, 77),
            (18, false, 77),
            (19, false, 77),
        ] {
            let bytes = model_state_record(suffix_len);
            let arena = DecodeArena::new();
            let (ctx, root) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
                    .expect("synthetic model state fits policy");
            let mut cursor = Cursor::new(root);
            let states = super::parse_model_states(&ctx, root, &mut cursor, 1, version, assembly)
                .expect("model state parses");
            assert_eq!(states[0].suffix.window().len(), suffix_len);
            assert_eq!(cursor.position(), bytes.len() - 4);
        }
        let bytes = model_state_record(81);
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic model state fits policy");
        let mut cursor = Cursor::new(root);
        let states = super::parse_model_states(&ctx, root, &mut cursor, 3, 17, true)
            .expect("entry 2 value 17 stores the primary model state only");
        assert_eq!(states.len(), 1);
        assert_eq!(states[0].suffix.window().len(), 81);
        assert_eq!(cursor.position(), bytes.len() - 4);
        let mut cursor = Cursor::new(root);
        assert!(
            super::parse_model_states(&ctx, root, &mut cursor, 0, 17, true)
                .expect("no model states at entry 2 value 17")
                .is_empty()
        );
        assert_eq!(cursor.position(), 0);
    }

    #[test]
    fn truncated_ufrxdoc_scalar_reads_name_the_field() {
        let empty = &[];
        for (field, text) in [
            (
                "header state 1",
                displayed_truncation(Cursor::new(View::over_retained(empty)).u16("header state 1")),
            ),
            (
                "reference version",
                displayed_truncation(
                    Cursor::new(View::over_retained(empty)).u32("reference version"),
                ),
            ),
            (
                "reference library id",
                displayed_truncation(
                    Cursor::new(View::over_retained(empty)).i32("reference library id"),
                ),
            ),
            (
                "embedded-reference FILETIME",
                displayed_truncation(
                    Cursor::new(View::over_retained(empty)).u64("embedded-reference FILETIME"),
                ),
            ),
        ] {
            assert_eq!(
                text,
                format!("truncated input during {field} at space 0 offset 0")
            );
        }
    }

    #[test]
    fn a_truncated_ufrxdoc_byte_read_is_located_and_names_its_field() {
        let empty: &[u8] = &[];
        for (field, text) in [
            (
                "reference kind",
                located_truncation(Cursor::new(View::over_retained(empty)).u8("reference kind")),
            ),
            (
                "referenced document id",
                located_truncation(
                    Cursor::new(View::over_retained(empty)).array::<16>("referenced document id"),
                ),
            ),
            (
                "reference name",
                located_truncation(
                    Cursor::new(View::over_retained(empty)).take(4, "reference name"),
                ),
            ),
            (
                "reference marker",
                located_truncation(
                    Cursor::new(View::over_retained(empty)).peek_u16("reference marker"),
                ),
            ),
            (
                "reference version",
                located_truncation(
                    Cursor::new(View::over_retained(empty)).peek_u32("reference version"),
                ),
            ),
        ] {
            assert_eq!(text, format!("Truncated {field} at offset 0"));
        }
    }

    #[test]
    fn a_truncated_ufrxdoc_utf16_string_is_located_and_names_its_field() {
        let bytes = [0x41, 0x00];
        let arena = DecodeArena::new();
        let text = match DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default()) {
            Ok((ctx, root)) => {
                located_truncation(Cursor::new(root).utf16_counted(&ctx, "reference name", 4))
            }
            Err(error) => error.to_string(),
        };
        assert_eq!(text, "Truncated reference name at offset 0");
    }

    #[test]
    fn a_truncated_schema_table_names_the_field_it_stopped_in() {
        let bytes = 11_u16.to_le_bytes();
        let arena = DecodeArena::new();
        let text = match DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default()) {
            Ok((_, root)) => displayed_truncation(parse_schema_table(root)),
            Err(error) => error.to_string(),
        };
        assert_eq!(
            text,
            "truncated input during section-version count at space 0 offset 2"
        );
    }
}
