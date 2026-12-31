// SPDX-License-Identifier: Apache-2.0
//! Bounded `UFRxDoc` document and external-reference inventory.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_container::compound::ledger::StreamLedger;
use cadmpeg_container::compound::{CompoundSnapshot, CompoundStreamId};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;

use crate::layout::{
    ufrx_model_state_suffix_head as suffix_head, ufrx_model_state_suffix_tail as suffix_tail,
    ufrx_occurrence_pattern as pattern, ufrx_occurrence_pattern_copy as pattern_copy,
    ufrx_occurrence_pattern_source as pattern_source,
    ufrx_occurrence_pattern_table as pattern_table,
};
use crate::native::ufrx::{
    UfrxOccurrencePatternCopyRecord, UfrxOccurrencePatternRecord,
    UfrxOccurrencePatternSourceRecord, MAX_OCCURRENCES,
};
use crate::reader::Cursor;
use crate::rse::DocumentKind;
use crate::streams::stream_part;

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
    /// The model-state count does not settle the form of the level-of-detail
    /// table.
    pub(crate) lod_table_form_assumed: bool,
    pub(crate) representation: Option<UfrxRepresentationState>,
    pub(crate) legacy_active_design_view: Option<String>,
    pub(crate) model_states: Vec<UfrxModelState<'a>>,
    /// Model states with an occurrence-pattern count that is not zero, in a
    /// stream that is read without the tables.
    pub(crate) pattern_counts_without_table: usize,
    pub(crate) levels_of_detail: Vec<UfrxLevelOfDetail>,
    pub(crate) references: Vec<InventorExternalReference>,
    pub(crate) embedded_references: Vec<InventorEmbeddedReference<'a>>,
    pub(crate) occurrences: Vec<UfrxOccurrence<'a>>,
    pub(crate) occurrence_stop: Option<UfrxOccurrenceStop>,
    pub(crate) unparsed_tail: View<'a>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UfrxOccurrenceStop {
    pub(crate) index: usize,
    pub(crate) count: usize,
    pub(crate) offset: usize,
    pub(crate) detail: String,
}

#[derive(Debug)]
struct OccurrenceTable<'a> {
    occurrences: Vec<UfrxOccurrence<'a>>,
    stop: Option<UfrxOccurrenceStop>,
}

#[derive(Debug)]
pub(crate) struct UfrxOccurrence<'a> {
    pub(crate) reference_id: u32,
    pub(crate) occurrence_id: u32,
    pub(crate) occurrence_key: u32,
    pub(crate) header_value: u32,
    pub(crate) title: Option<String>,
    pub(crate) header_padding_words: u8,
    /// First-section property `0x03`: the referenced document's identifier.
    pub(crate) prototype_document_id: Option<[u8; 16]>,
    /// First-section property `0x05`: the referenced file's name stem.
    pub(crate) component_name: Option<String>,
    /// The end of a record of kind 1. A record of kind 0 has none.
    pub(crate) document: Option<UfrxOccurrenceDocument>,
    pub(crate) source: View<'a>,
}

/// The name and the identifier that end a record of kind 1, which stands for a
/// document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UfrxOccurrenceDocument {
    pub(crate) name: String,
    pub(crate) id: [u8; 16],
}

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
    pub(crate) occurrence_patterns: Vec<UfrxOccurrencePatternRecord>,
    pub(crate) suffix: View<'a>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UfrxLevelOfDetail {
    pub(crate) prefix: u8,
    pub(crate) name: String,
    pub(crate) state: [u16; 2],
    pub(crate) members: Vec<UfrxLevelOfDetailMember>,
}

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
    pub(crate) member: Option<InventorFamilyMember>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InventorFamilyMember {
    pub(crate) row: String,
    pub(crate) value: u32,
}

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
    streams: &mut StreamLedger<'a>,
    document_kind: &DocumentKind,
) -> Result<UfrxState<'a>, CodecError> {
    let Some(stream) = snapshot.stream("UFRxDoc") else {
        return Ok(UfrxState::Absent);
    };
    let mut unsupported = None;
    let read = streams.read(
        ctx,
        snapshot,
        stream,
        stream_part(stream, "ufrx-stream"),
        |source| {
            let document = parse_stream(ctx, source, stream.id(), document_kind);
            if matches!(&document, Err(CodecError::NotImplemented(_))) {
                let (schema, section_versions) = parse_schema_table(source)?;
                unsupported = Some((source, schema, section_versions));
            }
            document
        },
    )?;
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
    let mut declaration = Cursor::scoped("UFRxDoc", source);
    let schema = declaration.u16("schema")?;
    match parse_stream_with_patterns(ctx, source, stream, document_kind) {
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

/// How a nonzero occurrence-pattern count is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PatternTableForm {
    /// The counted patterns follow.
    Counted,
    /// No pattern follows.
    Absent,
}

/// The form of the occurrence-pattern tables in one reading of a stream.
struct PatternTables {
    form: PatternTableForm,
    /// The counts met that are not zero.
    nonzero_counts: usize,
}

/// Reads the stream with the occurrence-pattern tables that its counts state.
/// Unless every count is zero, the stream is read once more without tables.
/// That reading is taken when it is the only one, or when it has more
/// occurrences, or as many and more external references; when both numbers are
/// equal, it is taken if the patterns name no occurrence. When both fail, the
/// error is that of the first, unless the second stops the decode.
fn parse_stream_with_patterns<'a>(
    ctx: &DecodeContext<'a>,
    source: View<'a>,
    stream: CompoundStreamId,
    document_kind: &DocumentKind,
) -> Result<UfrxDocument<'a>, CodecError> {
    let read = |form| {
        let mut tables = PatternTables {
            form,
            nonzero_counts: 0,
        };
        let document = parse_stream_grammar(ctx, source, stream, document_kind, &mut tables);
        (document, tables.nonzero_counts)
    };
    let (counted, nonzero_counts) = read(PatternTableForm::Counted);
    if nonzero_counts == 0 {
        return counted;
    }
    let size =
        |document: &UfrxDocument<'_>| (document.occurrences.len(), document.references.len());
    // The least size of a reading without tables that is taken.
    let least = match &counted {
        Ok(document) => {
            let (occurrences, references) = size(document);
            let names_occurrences = document
                .model_states
                .iter()
                .flat_map(|state| &state.occurrence_patterns)
                .any(|pattern| !pattern.sources.is_empty());
            let least_references = references
                .checked_add(usize::from(names_occurrences))
                .ok_or_else(|| {
                    CodecError::malformed("UFRxDoc reference comparison count overflows")
                })?;
            (occurrences, least_references)
        }
        Err(error) if stops_the_decode(error) => return counted,
        Err(_) => (0, 0),
    };
    let (absent, pattern_counts_without_table) = read(PatternTableForm::Absent);
    match absent {
        Ok(document) if size(&document) >= least => Ok(UfrxDocument {
            pattern_counts_without_table,
            ..document
        }),
        Err(error) if stops_the_decode(&error) => Err(error),
        Ok(_) | Err(_) => counted,
    }
}

fn stops_the_decode(error: &CodecError) -> bool {
    matches!(error, CodecError::ResourceLimit(_) | CodecError::Io(_))
}

/// The fields before the level-of-detail table.
struct Prologue {
    schema: u16,
    section_versions: Vec<u16>,
    save_version: [u8; 8],
    original_file_name: String,
    file_name_state: u16,
}

/// The two layouts of a level-of-detail table entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LodTableForm {
    /// A header-pair table and the active state follow the entries.
    Short,
    /// Each entry has a second state and an identifier.
    Extended,
}

/// The fields from the level-of-detail table to the model-state count.
struct Header<'a> {
    form: LodTableForm,
    lod_entry_count: usize,
    lod_table_end: usize,
    representation: Option<UfrxRepresentationState>,
    legacy_active_design_view: Option<String>,
    lod_count: usize,
    /// The fields after the model-state count.
    rest: Cursor<'a>,
}

impl Header<'_> {
    /// The model-state count includes every entry of the level-of-detail table.
    fn count_agrees(&self) -> bool {
        self.lod_count == self.lod_entry_count
    }

    /// The count speaks for the form. The extended form of a table without
    /// entries has no field that the other form lacks, so its zero count does not.
    fn count_selects(&self) -> bool {
        self.count_agrees() && (self.form == LodTableForm::Short || self.lod_entry_count > 0)
    }
}

fn parse_stream_grammar<'a>(
    ctx: &DecodeContext<'a>,
    source: View<'a>,
    stream: CompoundStreamId,
    document_kind: &DocumentKind,
    pattern_tables: &mut PatternTables,
) -> Result<UfrxDocument<'a>, CodecError> {
    let mut cursor = Cursor::scoped("UFRxDoc", source);
    let prologue = parse_prologue(ctx, &mut cursor)?;
    let stores_file_name_state = prologue.schema == 15
        && matches!(document_kind, DocumentKind::Assembly)
        && prologue.file_name_state == 0x0100;
    let header = |form| {
        let mut end = cursor;
        let header = parse_header(ctx, &mut end, document_kind, &prologue, form);
        (header, end.position())
    };
    let mut body = |header| {
        parse_body(
            ctx,
            source,
            stream,
            document_kind,
            &prologue,
            header,
            pattern_tables,
        )
    };
    let form = match prologue.section_versions[2] {
        17 => LodTableForm::Extended,
        16 if stores_file_name_state => LodTableForm::Extended,
        15 if stores_file_name_state => {
            let short = header(LodTableForm::Short);
            let extended = header(LodTableForm::Extended);
            return parse_counted_form(short, extended, body);
        }
        _ => LodTableForm::Short,
    };
    body(header(form).0?)
}

/// One reading of the header, and the offset where it ended.
type HeaderRead<'a> = (Result<Header<'a>, CodecError>, usize);

/// Reads on in the form of the level-of-detail table whose entry count equals
/// the model-state count. A form is assumed when the count speaks for both or
/// for neither, and when the stream does not fit the extended form after its
/// header: the short form where the header fits it, else the extended form. Two
/// forms that read the same bytes of one entry with a model-state count of 1
/// are the extended form.
fn parse_counted_form<'a>(
    (short, short_end): HeaderRead<'a>,
    (extended, extended_end): HeaderRead<'a>,
    mut body: impl FnMut(Header<'a>) -> Result<UfrxDocument<'a>, CodecError>,
) -> Result<UfrxDocument<'a>, CodecError> {
    let assumed = |document| UfrxDocument {
        lod_table_form_assumed: true,
        ..document
    };
    match (short, extended) {
        (Err(error @ CodecError::ResourceLimit(_)), _)
        | (_, Err(error @ CodecError::ResourceLimit(_))) => Err(error),
        (Ok(short), Ok(extended))
            if short.lod_table_end == extended.lod_table_end && short.lod_count == 1 =>
        {
            body(extended)
        }
        (Ok(short), Ok(extended)) if extended.count_selects() && !short.count_agrees() => {
            match body(extended) {
                Err(error) if !matches!(error, CodecError::ResourceLimit(_)) => {
                    match body(short).map(assumed) {
                        Err(CodecError::ResourceLimit(limit)) => {
                            Err(CodecError::ResourceLimit(limit))
                        }
                        read => read.or(Err(error)),
                    }
                }
                read => read,
            }
        }
        (Err(_), Ok(extended)) if extended.count_selects() => body(extended),
        (Err(_), Ok(extended)) => body(extended).map(assumed),
        (Ok(short), Ok(extended)) if extended.count_agrees() || !short.count_agrees() => {
            body(short).map(assumed)
        }
        (Ok(short), Ok(_)) => body(short),
        (Ok(short), Err(_)) if short.count_agrees() => body(short),
        (Ok(short), Err(_)) => body(short).map(assumed),
        (Err(_), Err(extended)) if extended_end > short_end => Err(extended),
        (Err(short), Err(_)) => Err(short),
    }
}

fn parse_prologue(
    ctx: &DecodeContext<'_>,
    cursor: &mut Cursor<'_>,
) -> Result<Prologue, CodecError> {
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
    cursor.utf16_max(ctx, "comment", 65_536)?;
    cursor.take(8, "creation version")?;
    cursor.take(8, "creation FILETIME")?;
    cursor.take(8, "origin version")?;
    cursor.take(8, "origin FILETIME")?;
    cursor.take(16, "database revision id")?;
    cursor.u32("database revision state")?;
    cursor.take(16, "internal document id")?;
    let original_file_name = cursor.utf16_max(ctx, "original file name", 65_536)?;
    let file_name_state = cursor.u16("original file-name state")?;
    Ok(Prologue {
        schema,
        section_versions,
        save_version,
        original_file_name,
        file_name_state,
    })
}

fn parse_header<'a>(
    ctx: &DecodeContext<'a>,
    cursor: &mut Cursor<'a>,
    document_kind: &DocumentKind,
    prologue: &Prologue,
    form: LodTableForm,
) -> Result<Header<'a>, CodecError> {
    let Prologue {
        schema,
        section_versions,
        save_version,
        ..
    } = prologue;
    let schema = *schema;
    let model_state_toc = form == LodTableForm::Extended;
    let lod_toc_count = cursor.count("LOD table count", 65_536)?;
    for _ in 0..lod_toc_count {
        cursor.u16("LOD entry kind")?;
        cursor.u16("LOD entry state")?;
        cursor.utf16_max(ctx, "LOD name", 65_536)?;
        cursor.take(2, "LOD state")?;
        if model_state_toc {
            cursor.u16("LOD entry extended state")?;
            cursor.utf16_max(ctx, "LOD id", 65_536)?;
        }
    }

    if !model_state_toc {
        let pair_count = cursor.count("header pair count", 65_536)?;
        for _ in 0..pair_count {
            cursor.utf16_max(ctx, "header pair key", 65_536)?;
            cursor.utf16_max(ctx, "header pair value", 65_536)?;
        }
        cursor.u16("active LOD state")?;
    }
    let lod_table_end = cursor.position();
    let design_view_count = usize::from(cursor.u16("design-view count")?);
    if schema == 15 {
        match document_kind {
            DocumentKind::Assembly | DocumentKind::Part => {}
            DocumentKind::Drawing
            | DocumentKind::Presentation
            | DocumentKind::Mixed
            | DocumentKind::Unknown => {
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
                cursor.utf16_max(ctx, "design view", 65_536)?,
                cursor.utf16_max(ctx, "design view kind", 65_536)?,
            ));
        }
        Some(UfrxRepresentationState {
            prefix,
            design_views: Some(design_views),
            secondary_active_lod_state: [
                cursor.u16("secondary active LOD state")?,
                cursor.u16("secondary active LOD state")?,
            ],
            active_design_view: cursor.utf16_max(ctx, "active design view", 65_536)?,
            active_design_view_state: [
                cursor.u16("active design-view state")?,
                cursor.u16("active design-view state")?,
            ],
        })
    } else {
        if section_versions[2] >= 12 {
            legacy_active_design_view =
                Some(cursor.utf16_max(ctx, "active design view", 65_536)?);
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
        || (section_versions[2] == 15 && save_year(save_version[2])? >= 2023);
    if schema == 15 && state_extension {
        cursor.u32("header state 1 extension")?;
    }
    let invariant = cursor.u16("header invariant")?;
    let invariant = if invariant == 0
        && schema == 15
        && section_versions[2] == 15
        && save_year(save_version[2])? == 2022
    {
        // Some schema-15 section-version-15 2022 saves store a zero u16
        // between header state 1 and the invariant. A four-byte zero extension
        // still fails because the next u16 is 0 rather than 1.
        cursor.u16("header invariant")?
    } else {
        invariant
    };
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

    let lod_count = cursor.count("LOD count", 65_536)?;
    Ok(Header {
        form,
        lod_entry_count: lod_toc_count,
        lod_table_end,
        representation,
        legacy_active_design_view,
        lod_count,
        rest: *cursor,
    })
}

fn parse_body<'a>(
    ctx: &DecodeContext<'a>,
    source: View<'a>,
    stream: CompoundStreamId,
    document_kind: &DocumentKind,
    prologue: &Prologue,
    header: Header<'a>,
    pattern_tables: &mut PatternTables,
) -> Result<UfrxDocument<'a>, CodecError> {
    let Prologue {
        schema,
        section_versions,
        save_version,
        original_file_name,
        ..
    } = prologue;
    let schema = *schema;
    let Header {
        form,
        lod_entry_count,
        representation,
        legacy_active_design_view,
        lod_count,
        rest: mut cursor,
        ..
    } = header;
    let (model_states, levels_of_detail) = if schema == 15 {
        (
            parse_model_states(
                ctx,
                source,
                &mut cursor,
                match form {
                    LodTableForm::Extended => lod_count.min(1),
                    LodTableForm::Short => lod_count,
                },
                section_versions[2],
                matches!(document_kind, DocumentKind::Assembly),
                pattern_tables,
            )?,
            Vec::new(),
        )
    } else {
        (
            Vec::new(),
            parse_levels_of_detail(ctx, &mut cursor, lod_count, schema)?,
        )
    };

    let reference_count = cursor.count("external-reference count", 1_000_000)?;
    let caption = cursor.utf16_max(ctx, "external-reference caption", 65_536)?;
    cursor.u32("external-reference table state")?;
    let mut references = Vec::new();
    for _ in 0..reference_count {
        let path = cursor.utf16_max(ctx, "external path", 65_536)?;
        let library_id = cursor.i32("reference library id")?;
        let library_name = cursor.utf16_max(ctx, "library name", 65_536)?;
        cursor.u16("reference library state")?;
        let display_prefix = cursor.peek_u32("reference display-name prefix")?;
        if display_prefix & 0xffff_0000 != 0 && cursor.u16("reference display-name padding")? != 0 {
            return Err(CodecError::Malformed(
                "UFRxDoc reference display-name padding is nonzero".into(),
            ));
        }
        let display_name = cursor.utf16_max(ctx, "reference display name", 65_536)?;
        let state_count = cursor.count("reference state-group count", 65_536)?;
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
                row: cursor.utf16_max(ctx, "family member row", 65_536)?,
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
        save_year(save_version[2])?,
        schema,
    )?;
    let tail_start = source
        .start()
        .checked_add(cursor.position())
        .ok_or_else(|| CodecError::Malformed("UFRxDoc tail range overflows".into()))?;
    let unparsed_tail = source
        .child(tail_start, source.end())
        .ok_or_else(|| CodecError::Malformed("UFRxDoc tail range is invalid".into()))?;
    Ok(UfrxDocument {
        stream,
        schema,
        section_versions: section_versions.clone(),
        original_file_name: original_file_name.clone(),
        caption,
        extended_lod_table_entries: match form {
            LodTableForm::Extended if section_versions[2] != 17 => lod_entry_count,
            LodTableForm::Extended | LodTableForm::Short => 0,
        },
        lod_table_form_assumed: false,
        representation,
        legacy_active_design_view,
        model_states,
        pattern_counts_without_table: 0,
        levels_of_detail,
        references,
        embedded_references,
        occurrences,
        occurrence_stop,
        unparsed_tail,
    })
}

fn save_year(major: u8) -> Result<u16, CodecError> {
    if major > 11 {
        u16::from(major)
            .checked_add(1996)
            .ok_or_else(|| CodecError::Malformed("UFRxDoc save year overflows".into()))
    } else {
        Ok(u16::from(major))
    }
}

fn parse_embedded_references<'a>(
    ctx: &DecodeContext<'a>,
    source: View<'a>,
    cursor: &mut Cursor<'_>,
    section_version: u16,
) -> Result<Vec<InventorEmbeddedReference<'a>>, CodecError> {
    let count = cursor.count("embedded-reference count", 1_000_000)?;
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
        let path = cursor.utf16_max(ctx, "embedded-reference path", 65_536)?;
        let library_id = cursor.i32("embedded-reference library id")?;
        let library_name = cursor.utf16_max(ctx, "embedded-reference library name", 65_536)?;
        let state = cursor.u16("embedded-reference state")?;
        let display_name = cursor.utf16_max(ctx, "embedded-reference display name", 65_536)?;
        let state_values = cursor.array("embedded-reference state values")?;
        let record_start = source.start().checked_add(start).ok_or_else(|| {
            CodecError::Malformed("UFRxDoc embedded-reference range overflows".into())
        })?;
        let record_end = source
            .start()
            .checked_add(cursor.position())
            .ok_or_else(|| {
                CodecError::Malformed("UFRxDoc embedded-reference range overflows".into())
            })?;
        let record = source.child(record_start, record_end).ok_or_else(|| {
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
    let count = cursor.count("occurrence count", MAX_OCCURRENCES)?;
    let mut occurrences = Vec::new();
    let mut stop = None;
    for index in 0..count {
        let checkpoint = cursor.view;
        let start = cursor.position();
        match parse_occurrence_record(ctx, source, cursor, section_version, save_year, schema) {
            Ok(occurrence) => occurrences.push(occurrence),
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

struct ExtendedHeader {
    padding_words: u8,
    state: [u32; 3],
}

fn parse_extended_header(
    cursor: &mut Cursor<'_>,
    admits_state_bit_1: bool,
) -> Result<ExtendedHeader, CodecError> {
    let mut padding_words = 0_u8;
    while cursor.peek_u16("occurrence extended-header padding")? == 0 {
        if padding_words == 8 {
            return Err(CodecError::Malformed(
                "UFRxDoc occurrence extended-header padding exceeds eight words".into(),
            ));
        }
        cursor.u16("occurrence extended-header padding")?;
        padding_words = padding_words.checked_add(1).ok_or_else(|| {
            CodecError::Malformed("UFRxDoc occurrence extended-header padding overflows".into())
        })?;
    }
    let marker_offset = cursor.position();
    let marker = cursor.u16("occurrence extended-header marker")?;
    if marker != 0x2080 {
        return Err(CodecError::malformed(format_args!(
            "UFRxDoc occurrence extended-header marker at offset {marker_offset} is {marker:#06x}, expected 0x2080"
        )));
    }
    let first_state_mask = if admits_state_bit_1 { !2 } else { !0 };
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

/// The kind of a record that stands for a document and not for a component.
const DOCUMENT_OCCURRENCE_KIND: u32 = 1;

/// The counted name and the identifier that end a record of kind 1.
fn parse_occurrence_document(
    ctx: &DecodeContext<'_>,
    cursor: &mut Cursor<'_>,
    reference_id: u32,
) -> Result<UfrxOccurrenceDocument, CodecError> {
    let name = cursor.utf16_max(ctx, "occurrence document name", 65_536)?;
    if let Some(issue) = crate::native::ufrx::document_name_issue(reference_id, &name) {
        return Err(CodecError::malformed(format_args!("UFRxDoc: {issue}")));
    }
    let id = cursor.array("occurrence document identifier")?;
    Ok(UfrxOccurrenceDocument { name, id })
}

fn parse_occurrence_record<'a>(
    ctx: &DecodeContext<'a>,
    source: View<'a>,
    cursor: &mut Cursor<'_>,
    section_version: u16,
    save_year: u16,
    schema: u16,
) -> Result<UfrxOccurrence<'a>, CodecError> {
    let start = cursor.position();
    let kind = cursor.u32("occurrence kind")?;
    if kind > DOCUMENT_OCCURRENCE_KIND {
        return Err(CodecError::malformed(format_args!(
            "UFRxDoc occurrence kind is {kind:#010x}, expected 0x00000000 or 0x00000001"
        )));
    }
    let stands_for_a_document = kind == DOCUMENT_OCCURRENCE_KIND;
    let reference_id = cursor.u32("occurrence reference id")?;
    let occurrence_id = cursor.u32("occurrence id")?;
    let occurrence_key = cursor.u32("occurrence key")?;
    let header_value = cursor.u32("occurrence header value")?;
    let title_count = cursor.count("occurrence title", 65_536)?;
    let title = if title_count == 0 {
        None
    } else {
        Some(cursor.utf16_counted(ctx, "occurrence title", title_count)?)
    };
    let (header_padding_words, stores_sections) = if section_version >= 28 {
        // From 2026 any record can set bit 1. Before, only the record of the
        // document that stores the table does.
        let own_document = stands_for_a_document && reference_id == 0;
        let header = parse_extended_header(cursor, save_year >= 2026 || own_document)?;
        (header.padding_words, header.state[1] == 1)
    } else {
        parse_short_occurrence_header(cursor, section_version)?;
        (0, reference_id != 0)
    };
    if stands_for_a_document && !stores_sections {
        return Err(CodecError::Malformed(
            "UFRxDoc occurrence of kind 1 stores no property sections".into(),
        ));
    }
    let mut join = OccurrenceJoinProperties::default();
    if section_version < 28 {
        parse_short_occurrence_body(ctx, cursor, section_version, reference_id, &mut join)?;
    } else if stores_sections {
        parse_occurrence_section(ctx, cursor, Some(&mut join))?;
        parse_occurrence_section(ctx, cursor, None)?;
        parse_occurrence_settings(ctx, cursor)?;
        parse_occurrence_export(ctx, cursor, save_year, schema)?;
    } else {
        parse_no_section_trailer(ctx, cursor)?;
    }
    let document = stands_for_a_document
        .then(|| parse_occurrence_document(ctx, cursor, reference_id))
        .transpose()?;
    let record_start = source
        .start()
        .checked_add(start)
        .ok_or_else(|| CodecError::Malformed("UFRxDoc occurrence range overflows".into()))?;
    let record_end = source
        .start()
        .checked_add(cursor.position())
        .ok_or_else(|| CodecError::Malformed("UFRxDoc occurrence range overflows".into()))?;
    let record = source
        .child(record_start, record_end)
        .ok_or_else(|| CodecError::Malformed("UFRxDoc occurrence range is invalid".into()))?;
    Ok(UfrxOccurrence {
        reference_id,
        occurrence_id,
        occurrence_key,
        header_value,
        title,
        header_padding_words,
        prototype_document_id: join.document_id.into_value(),
        component_name: join.component_name.into_value(),
        document,
        source: record,
    })
}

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
    let _text = cursor.utf16_max(ctx, "occurrence trailer text", 65_536)?;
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
    let count = cursor.count("occurrence section property count", 65_536)?;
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
    let count = cursor.count("occurrence setting count", 65_536)?;
    for _ in 0..count {
        cursor.utf16_max(ctx, "occurrence setting name", 65_536)?;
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
            cursor.utf16_max(ctx, "occurrence export name", 65_536)?;
            cursor.take(16, "occurrence export id")?;
            cursor.utf8("occurrence export value", 65_536)?;
        } else {
            let count = cursor.count("occurrence export count", 65_536)?;
            for _ in 0..count {
                cursor.utf16_max(ctx, "occurrence export name", 65_536)?;
                parse_occurrence_items(cursor)?;
                cursor.take(8, "occurrence export trailer")?;
                // Schema 9 ends an export entry after its eight state bytes;
                // the linked-name list is absent.
                if schema != 9 {
                    let linked = cursor.count("occurrence export linked-name count", 65_536)?;
                    for _ in 0..linked {
                        cursor.utf16_max(ctx, "occurrence export linked name", 65_536)?;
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
    }
    Ok(())
}

fn parse_occurrence_items(cursor: &mut Cursor<'_>) -> Result<(), CodecError> {
    let count = cursor.count("occurrence export item count", 65_536)?;
    let repeated = cursor.count("occurrence export repeated item count", 65_536)?;
    if repeated != count {
        return Err(CodecError::malformed(format_args!(
            "UFRxDoc occurrence export item counts differ: {count} and {repeated}"
        )));
    }
    for _ in 0..count {
        cursor.boolean("occurrence export item presence")?;
        let tag = cursor.u8("occurrence export item tag")?;
        let value_count = cursor.count("occurrence export item value count", 65_536)?;
        for _ in 0..value_count {
            require_tag(cursor.u8("occurrence export repeated tag")?, tag)?;
            parse_occurrence_item_value(cursor, tag)?;
        }
        cursor.u32("occurrence export item trailer")?;
    }
    Ok(())
}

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
            return Ok(OccurrenceValue::Text(cursor.utf16_max(
                ctx,
                "occurrence property string",
                65_536,
            )?));
        }
        0x1e => {
            cursor.utf16_max(ctx, "occurrence property string", 65_536)?;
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
            let units = cursor.count("occurrence export item string", 65_536)?;
            let byte_len = units.checked_mul(2).ok_or_else(|| {
                CodecError::Malformed(
                    "UFRxDoc occurrence export item string length overflows".into(),
                )
            })?;
            cursor.take(byte_len, "occurrence export item string")?;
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
    pattern_tables: &mut PatternTables,
) -> Result<Vec<UfrxModelState<'a>>, CodecError> {
    let stores_patterns = assembly && header_section_version >= 17;
    // Header section version 17 counts every model state but stores a record
    // only for the primary one; the others live in the table entries.
    let version_17 = header_section_version == 17;
    let record_count = if version_17 { count.min(1) } else { count };
    let mut states = Vec::new();
    for _ in 0..record_count {
        let prefix = cursor.u8("model-state prefix")?;
        let name = cursor.utf16_max(ctx, "model-state name", 65_536)?;
        let state = [
            cursor.u16("model-state state")?,
            cursor.u16("model-state state")?,
        ];
        let prefix_count = cursor.u32("model-state prefix count")?;
        let parameter_count = cursor.count("model-state parameter count", 1_000_000)?;
        let mut parameters = Vec::new();
        for _ in 0..parameter_count {
            let name = cursor.utf16_max(ctx, "model-state parameter name", 65_536)?;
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
                _ => cursor.utf16_max(ctx, "model-state parameter value", 65_536)?,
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
        let short_legacy_suffix = header_section_version == 15
            && !assembly
            && cursor.peek_u32("model-state suffix head")? == 0x80;
        let occurrence_patterns = if short_legacy_suffix {
            // Schema-15 section-version-15 part records whose suffix head word
            // is 0x80 store an 11-byte suffix without the 64-byte
            // version/FILETIME block and two tail bytes.
            cursor.skip(
                crate::native::ufrx::SHORT_LEGACY_SUFFIX_LEN,
                "model-state suffix",
            )?;
            Vec::new()
        } else {
            cursor.skip(suffix_head::LEN, "model-state suffix")?;
            let patterns = if stores_patterns {
                if cursor.peek_u32("occurrence pattern count")? != 0 {
                    pattern_tables.nonzero_counts = pattern_tables
                        .nonzero_counts
                        .checked_add(1)
                        .ok_or_else(|| {
                            CodecError::Malformed(
                                "UFRxDoc occurrence pattern count overflows".into(),
                            )
                        })?;
                }
                match pattern_tables.form {
                    PatternTableForm::Counted => parse_occurrence_patterns(ctx, cursor)?,
                    PatternTableForm::Absent => {
                        cursor.skip(pattern_table::LEN, "occurrence pattern count")?;
                        Vec::new()
                    }
                }
            } else {
                Vec::new()
            };
            cursor.skip(suffix_tail::LEN, "model-state suffix")?;
            patterns
        };
        let child_start = source.start().checked_add(suffix_start).ok_or_else(|| {
            CodecError::Malformed("UFRxDoc model-state suffix range overflows".into())
        })?;
        let child_end = source
            .start()
            .checked_add(cursor.position())
            .ok_or_else(|| {
                CodecError::Malformed("UFRxDoc model-state suffix range overflows".into())
            })?;
        let suffix = source.child(child_start, child_end).ok_or_else(|| {
            CodecError::Malformed("UFRxDoc model-state suffix range is invalid".into())
        })?;
        states.push(UfrxModelState {
            prefix,
            name,
            state,
            prefix_count,
            parameters,
            occurrence_patterns,
            suffix,
        });
    }
    Ok(states)
}

fn parse_occurrence_patterns(
    ctx: &DecodeContext<'_>,
    cursor: &mut Cursor<'_>,
) -> Result<Vec<UfrxOccurrencePatternRecord>, CodecError> {
    const ADMIT: &str = "admit Inventor UFRx occurrence pattern";
    let mut patterns = Vec::new();
    for _ in 0..entry_count(cursor, pattern::LEN, "occurrence pattern count")? {
        ctx.charge_entities(1, ADMIT)?;
        let number = cursor.u32("occurrence pattern number")?;
        let extents = cursor.u32_array("occurrence pattern extents")?;
        let mut sources = Vec::new();
        for _ in 0..entry_count(
            cursor,
            pattern_source::LEN,
            "occurrence pattern source count",
        )? {
            ctx.charge_entities(1, ADMIT)?;
            let occurrence_id = cursor.u32("occurrence pattern source")?;
            let mut copies = Vec::new();
            for _ in 0..entry_count(cursor, pattern_copy::LEN, "occurrence pattern copy count")? {
                ctx.charge_entities(1, ADMIT)?;
                copies.push(UfrxOccurrencePatternCopyRecord {
                    state: cursor.u32("occurrence pattern copy state")?,
                    position: cursor.u32_array("occurrence pattern copy position")?,
                    occurrence_id: cursor.u32("occurrence pattern copy")?,
                });
            }
            sources.push(UfrxOccurrencePatternSourceRecord {
                occurrence_id,
                copies,
            });
        }
        patterns.push(UfrxOccurrencePatternRecord {
            number,
            extents,
            sources,
        });
    }
    Ok(patterns)
}

/// A u32 count of entries that take `entry_len` bytes or more, refused when
/// the bytes left cannot hold them.
fn entry_count(
    cursor: &mut Cursor<'_>,
    entry_len: usize,
    field: &'static str,
) -> Result<usize, CodecError> {
    let count = cursor.u32(field)?;
    match cursor.view.counted(u64::from(count), entry_len) {
        Some(count) => Ok(count.get()),
        None => Err(CodecError::truncated(cursor.view.location(), field)),
    }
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
        let name = cursor.utf16_max(ctx, "level-of-detail name", 65_536)?;
        let state = [
            cursor.u16("level-of-detail state")?,
            cursor.u16("level-of-detail state")?,
        ];
        let member_count = cursor.count("level-of-detail member count", 1_000_000)?;
        let mut members = Vec::new();
        for _ in 0..member_count {
            let occurrence = cursor.utf16_max(ctx, "level-of-detail occurrence", 65_536)?;
            let kind_byte = cursor.u8("level-of-detail member kind")?;
            let kind = match kind_byte {
                1 => UfrxLevelOfDetailMemberKind::Listed,
                2 => UfrxLevelOfDetailMemberKind::Nested {
                    state: [
                        cursor.u16("nested level-of-detail state")?,
                        cursor.u16("nested level-of-detail state")?,
                    ],
                    level_of_detail: cursor.utf16_max(
                        ctx,
                        "nested level-of-detail name",
                        65_536,
                    )?,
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

fn parse_schema_table(source: View<'_>) -> Result<(u16, Vec<u16>), CodecError> {
    let mut cursor = Cursor::scoped("UFRxDoc", source);
    let schema = cursor.u16("schema")?;
    let section_count = usize::from(cursor.u16("section-version count")?);
    let mut section_versions = Vec::new();
    for _ in 0..section_count {
        section_versions.push(cursor.u16("section version")?);
    }
    Ok((schema, section_versions))
}

impl Cursor<'_> {
    fn peek_u16(&self, field: &'static str) -> Result<u16, CodecError> {
        let mut view = self.view;
        crate::reader::u16(&mut view, field)
    }

    fn peek_u32_at(&self, relative: usize, field: &'static str) -> Result<u32, CodecError> {
        let mut view = self.view;
        crate::reader::take(&mut view, relative, field)?;
        crate::reader::u32(&mut view, field)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::test_support::test_fixtures::push_u16;
    use crate::test_support::test_fixtures::push_u32;
    use crate::test_support::test_fixtures::push_utf16;
    use cadmpeg_container::compound::CompoundStreamId;
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
    use cadmpeg_test_support::bytes::push_fields;

    use crate::native::ufrx::{
        UfrxOccurrencePatternCopyRecord, UfrxOccurrencePatternRecord,
        UfrxOccurrencePatternSourceRecord,
    };

    use super::{
        parse_occurrences, parse_stream, parse_stream_grammar, Cursor, OccurrenceTable,
        PatternTableForm, PatternTables, UfrxDocument, UfrxLevelOfDetail, UfrxLevelOfDetailMember,
        UfrxLevelOfDetailMemberKind, UfrxState,
    };
    use crate::rse::DocumentKind;
    use cadmpeg_container::compound::ledger::StreamLedger;
    use cadmpeg_container::compound::CompoundSnapshot;
    use cadmpeg_core::decode::DecodeContext;
    use cadmpeg_core::CodecError;

    #[test]
    fn malformed_ufrx_remains_an_inventory_state() {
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
                &mut StreamLedger::default(),
                &DocumentKind::Part
            )
            .expect("malformed UFRx remains an inventory state"),
            UfrxState::Malformed { .. }
        ));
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

    fn level_of_detail_records(first_kind: u8, framed: bool) -> Vec<u8> {
        let mut bytes = Vec::new();
        push_u32(&mut bytes, 2);
        bytes.push(2);
        push_utf16(&mut bytes, "Reduced");
        push_fields(&mut bytes, "u16:2 u16:1 u32:2");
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
        push_fields(&mut bytes, "u16:3 u16:1 u32:0");
        if framed {
            bytes.push(0);
        }
        bytes
    }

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

    /// A schema-15 assembly stream whose model states are in the level-of-detail
    /// table, up to the end of the first model state, which ends with `suffix`.
    fn model_state_head(header_version: u16, file_state: u16, suffix: &[u8]) -> Vec<u8> {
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
        push_fields(&mut bytes, "00*32 10*16 u32:0 20*16");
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
        push_fields(
            &mut bytes,
            "00*4 u32:3 u16:0 u32:0 u16:1 u32:1 u32:0 00*32 u32:2",
        );
        bytes.push(0);
        push_utf16(&mut bytes, "[Primary]");
        push_fields(&mut bytes, "u16:2 u16:0 u32:0 u32:1");
        push_utf16(&mut bytes, "4");
        bytes.push(1);
        push_fields(&mut bytes, "u16:0 u16:0 u16:1");
        bytes.extend_from_slice(suffix);
        bytes
    }

    /// An assembly stream at section-version entry 2 of 17 with `patterns` as
    /// its occurrence-pattern table, one external reference, and one occurrence.
    pub(crate) fn fixture_with_occurrence_patterns(patterns: &[u8]) -> Vec<u8> {
        fixture_with_suffix_tail(patterns, &[0x5a; 67])
    }

    pub(crate) fn fixture_with_suffix_tail(patterns: &[u8], tail: &[u8; 67]) -> Vec<u8> {
        let suffix = [&[0x5a; 10], patterns, tail].concat();
        let mut bytes = model_state_head(17, 0, &suffix);
        push_reference_and_occurrence(&mut bytes);
        bytes
    }

    #[test]
    fn header_section_version_17_frames_model_state_ids_and_primary_record() {
        for (header_version, file_state, suffix_len) in [(16, 0x0100, 77), (17, 0, 81)] {
            let suffix = [
                &[0x5a; 10],
                vec![0; suffix_len - 77].as_slice(),
                &[0x5a; 67],
            ]
            .concat();
            let mut bytes = model_state_head(header_version, file_state, &suffix);
            push_u32(&mut bytes, 0);
            push_utf16(&mut bytes, "References");
            push_u32(&mut bytes, 0);
            push_u32(&mut bytes, 0);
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
            assert!(document.model_states[0].occurrence_patterns.is_empty());
            assert_eq!(document.model_states[0].parameters[0].name, "4");
            assert_eq!(document.model_states[0].parameters[0].tag, 1);
            assert_eq!(document.model_states[0].parameters[0].trailer, 1);
            assert_eq!(document.model_states[0].suffix.window(), suffix);
            assert_eq!(
                document.extended_lod_table_entries,
                if header_version == 16 { 2 } else { 0 }
            );
            assert_eq!(document.caption, "References");
            assert_eq!(document.unparsed_tail.window(), b"tail");
        }
    }

    #[test]
    fn occurrence_patterns_are_framed_by_their_counts() {
        // Extents 2 by 3 with the copies of two sources, extents 4 by 1 with
        // two copies, and a pattern without a source.
        let mut patterns = Vec::new();
        push_fields(&mut patterns, "u32:3 u32:1 u32:2 u32:3 u32:2");
        for source in [7, 20] {
            push_u32(&mut patterns, source);
            push_u32(&mut patterns, 5);
            for copy in 1..6 {
                push_u32(&mut patterns, 1);
                push_u32(&mut patterns, copy / 3);
                push_u32(&mut patterns, copy % 3);
                push_u32(&mut patterns, source + copy);
            }
        }
        push_fields(&mut patterns, "u32:2 u32:4 u32:1 u32:1 u32:30 u32:2");
        push_fields(&mut patterns, "u32:1 u32:1 u32:0 u32:31 u32:0 u32:3");
        push_fields(&mut patterns, "u32:0 u32:33 u32:5 u32:1 u32:1 u32:0");
        let bytes = fixture_with_occurrence_patterns(&patterns);
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic UFRxDoc fits policy");
        let document = parse_stream(&ctx, root, stream_id(), &DocumentKind::Assembly)
            .expect("the counts frame the table");
        let copies = |source: u32| {
            (1..6)
                .map(|copy| UfrxOccurrencePatternCopyRecord {
                    state: 1,
                    position: [copy / 3, copy % 3],
                    occurrence_id: source + copy,
                })
                .collect()
        };
        let read = &document.model_states[0].occurrence_patterns;
        assert_eq!(read.len(), 3);
        assert_eq!(
            read[0],
            UfrxOccurrencePatternRecord {
                number: 1,
                extents: [2, 3],
                sources: [7, 20]
                    .map(|occurrence_id| UfrxOccurrencePatternSourceRecord {
                        occurrence_id,
                        copies: copies(occurrence_id),
                    })
                    .into(),
            }
        );
        assert_eq!((read[1].number, read[1].extents), (2, [4, 1]));
        assert_eq!(read[1].sources[0].occurrence_id, 30);
        assert_eq!(read[1].sources[0].copies[1].state, 0);
        assert_eq!(read[1].sources[0].copies[1].position, [3, 0]);
        assert_eq!(read[1].sources[0].copies[1].occurrence_id, 33);
        assert_eq!((read[2].number, read[2].sources.len()), (5, 0));
        assert_eq!(
            document.model_states[0].suffix.window(),
            [&[0x5a; 10], patterns.as_slice(), &[0x5a; 67]].concat()
        );
        assert_eq!(document.references[0].path, "relative/component.ipt");
        assert_eq!(document.occurrences[0].occurrence_id, 7);
        assert!(document.unparsed_tail.window().is_empty());

        // The stream cut anywhere in the suffix.
        let suffix = document.model_states[0].suffix;
        for end in suffix.start()..suffix.end() {
            let arena = DecodeArena::new();
            let (ctx, root) =
                DecodeContext::from_root_bytes(&bytes[..end], &arena, &DecodePolicy::default())
                    .expect("synthetic UFRxDoc fits policy");
            assert!(
                matches!(
                    parse_stream(&ctx, root, stream_id(), &DocumentKind::Assembly),
                    Err(CodecError::Truncated { .. })
                ),
                "{end}"
            );
        }
    }

    /// An assembly stream at section-version entry 2 of 18 with one model
    /// state for each of `tables`, the external references 7 and 8, and the
    /// occurrences `ids`, which name `references`.
    pub(crate) fn fixture_with_pattern_states(
        tables: &[Vec<u8>],
        ids: [u32; 3],
        references: [u32; 3],
    ) -> Vec<u8> {
        let (mut bytes, invariant_offset) = fixture_with_header_version(15, 18, true);
        let mut replaced = Vec::new();
        push_reference_and_occurrence(&mut replaced);
        bytes.truncate(bytes.len() - b"tail".len() - replaced.len());
        push_u32(&mut bytes, 2);
        push_utf16(&mut bytes, "References");
        push_u32(&mut bytes, 0);
        push_external_reference(&mut bytes, 7);
        push_external_reference(&mut bytes, 8);
        push_fields(&mut bytes, "u32:0 u32:3");
        for (id, reference) in ids.into_iter().zip(references) {
            push_record(
                &mut bytes,
                18,
                0,
                [0, reference, id, id + 35],
                "placed",
                true,
            );
        }
        let count = invariant_offset + 2 + 4 + 4 + 32;
        let suffix = bytes
            .windows(77)
            .position(|window| window == [0x5a; 77])
            .expect("the suffix of the fixture");
        let record = bytes[count + 4..suffix].to_vec();
        let mut states = Vec::new();
        push_u32(
            &mut states,
            u32::try_from(tables.len()).expect("few model states"),
        );
        for table in tables {
            states.extend([&record, &[0x5a; 10][..], table, &[0x5a; 67]].concat());
        }
        bytes.splice(count..suffix + 77, states);
        bytes
    }

    #[test]
    fn each_model_state_of_section_version_18_stores_its_occurrence_patterns() {
        let bytes = fixture_with_pattern_states(
            &[4, 5].map(|number| {
                let mut table = Vec::new();
                push_fields(&mut table, "u32:1");
                push_u32(&mut table, number);
                push_fields(
                    &mut table,
                    "u32:2 u32:1 u32:1 u32:7 u32:1 u32:1 u32:1 u32:0 u32:8",
                );
                table
            }),
            [7, 8, 9],
            [7; 3],
        );
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic UFRxDoc fits policy");
        let document = parse_stream(&ctx, root, stream_id(), &DocumentKind::Assembly)
            .expect("both model states frame");
        let numbers = document
            .model_states
            .iter()
            .flat_map(|state| &state.occurrence_patterns)
            .map(|pattern| pattern.number)
            .collect::<Vec<_>>();
        assert_eq!(numbers, [4, 5]);
        assert_eq!(document.occurrences.len(), 3);
        assert!(document.unparsed_tail.window().is_empty());
    }

    /// A suffix tail that, read as a pattern table of one pattern, names the
    /// occurrence 99.
    fn tail_naming_99() -> [u8; 67] {
        let mut tail = [0; 67];
        tail[12] = 1;
        tail[16] = 99;
        tail
    }

    /// A stream that reads in both forms. With a table, a pattern names the
    /// occurrence 7, which is the only one. Without a table, the bytes of that
    /// reading are the caption, and the occurrences 7 and 8 follow.
    pub(crate) fn stream_with_more_occurrences_without_a_table() -> Vec<u8> {
        let tables = |caption: &str, ids: &[u32]| {
            let mut bytes = Vec::new();
            push_u32(&mut bytes, 0);
            push_utf16(&mut bytes, caption);
            push_fields(&mut bytes, "u32:0 u32:0");
            push_u32(
                &mut bytes,
                u32::try_from(ids.len()).expect("few occurrences"),
            );
            for &id in ids {
                push_fields(&mut bytes, "u32:0 u32:0");
                push_u32(&mut bytes, id);
                push_fields(&mut bytes, "u32:42 u32:0");
                push_utf16(&mut bytes, "placed");
                push_fields(&mut bytes, "u32:0 01 u32:0 u32:0 u32:5 00*2");
            }
            bytes
        };
        let mut tail = Vec::new();
        push_fields(&mut tail, "u32:1 u32:1 u32:1 u32:1 u32:7 u32:0");
        let pattern_len = tail.len();
        tail.resize(67, 0);
        let mut caption = vec![0; pattern_len - 8];
        caption.extend(tables("", &[7]));
        caption.resize(caption.len().next_multiple_of(2), 0);
        let units = caption
            .chunks_exact(2)
            .map(|unit| u16::from_le_bytes([unit[0], unit[1]]))
            .collect::<Vec<_>>();
        let caption = String::from_utf16(&units).expect("the caption has no surrogate");
        let suffix = [&[0; 10], &[1, 0, 0, 0][..], &tail].concat();
        let mut bytes = model_state_head(17, 0, &suffix);
        bytes.extend(tables(&caption, &[7, 8]));
        bytes
    }

    #[test]
    fn the_reading_with_more_occurrences_is_taken_when_each_named_one_is_read() {
        let bytes = stream_with_more_occurrences_without_a_table();
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic UFRxDoc fits policy");
        let ids = |document: &UfrxDocument<'_>| {
            let read = document.occurrences.iter().map(|found| found.occurrence_id);
            read.collect::<Vec<_>>()
        };
        let mut tables = PatternTables {
            form: PatternTableForm::Counted,
            nonzero_counts: 0,
        };
        let kind = DocumentKind::Assembly;
        let counted = parse_stream_grammar(&ctx, root, stream_id(), &kind, &mut tables)
            .expect("the stream reads with a table");
        assert_eq!(ids(&counted), [7]);
        let pattern = &counted.model_states[0].occurrence_patterns[0];
        assert_eq!(pattern.sources[0].occurrence_id, 7);

        let document = parse_stream(&ctx, root, stream_id(), &kind).expect("the stream reads");
        assert_eq!(ids(&document), [7, 8]);
        assert!(document.model_states[0].occurrence_patterns.is_empty());
        assert_eq!(document.pattern_counts_without_table, 1);
    }

    /// A stream without external references that stores `caption` and one
    /// occurrence without a reference.
    pub(crate) fn stream_without_references(
        patterns: &[u8],
        tail: &[u8; 67],
        caption: &str,
        ids: [u32; 2],
    ) -> Vec<u8> {
        let suffix = [&[0; 10], patterns, tail].concat();
        let mut bytes = model_state_head(17, 0, &suffix);
        push_u32(&mut bytes, 0);
        push_utf16(&mut bytes, caption);
        push_fields(&mut bytes, "u32:0 u32:0 u32:1 u32:0 u32:0");
        push_u32(&mut bytes, ids[0]);
        push_u32(&mut bytes, ids[1]);
        push_u32(&mut bytes, 0);
        push_utf16(&mut bytes, "placed");
        push_fields(&mut bytes, "u32:0 01 u32:0 u32:0 u32:5 00*2");
        bytes.extend_from_slice(&[0; 64]);
        bytes
    }

    #[test]
    fn a_table_that_names_no_read_occurrence_yields_to_the_form_with_more() {
        let nuls = "\0".repeat(40);
        let mut table = Vec::new();
        push_fields(
            &mut table,
            "u32:1 u32:1 u32:2 u32:1 u32:1 u32:7 u32:1 u32:1 u32:1 u32:0 u32:99",
        );
        for (patterns, tail, caption, ids, retained, without_table) in [
            (vec![2, 0, 0, 0], [0; 67], "References", [0, 0], 0, 1),
            (vec![2, 0, 0, 0], [0; 67], "References", [0, 3], 0, 1),
            (vec![1, 0, 0, 0], [0; 67], nuls.as_str(), [7, 42], 0, 1),
            // The tail names an occurrence that is not read.
            (
                vec![1, 0, 0, 0],
                tail_naming_99(),
                nuls.as_str(),
                [7, 42],
                0,
                1,
            ),
            // A table whose copy 99 is not an occurrence stays a table.
            (table, [0x5a; 67], "References", [7, 42], 1, 0),
        ] {
            let bytes = stream_without_references(&patterns, &tail, caption, ids);
            let arena = DecodeArena::new();
            let (ctx, root) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
                    .expect("synthetic UFRxDoc fits policy");
            let document = parse_stream(&ctx, root, stream_id(), &DocumentKind::Assembly)
                .expect("one form reads the stream");
            assert_eq!(document.caption, caption);
            assert_eq!(document.occurrences.len(), 1);
            assert_eq!(document.occurrences[0].occurrence_id, ids[0]);
            assert!(document.occurrence_stop.is_none());
            assert_eq!(document.model_states[0].occurrence_patterns.len(), retained);
            assert_eq!(document.pattern_counts_without_table, without_table);
        }
    }

    #[test]
    fn a_stream_without_occurrences_is_read_in_the_form_with_its_reference() {
        // The other form also reads, with zeros of the tail as an empty
        // reference table.
        let mut table = Vec::new();
        push_fields(&mut table, "u32:1 u32:1 u32:2 u32:1 u32:0");
        for (patterns, retained, without_table) in [(vec![1, 0, 0, 0], 0, 1), (table, 1, 0)] {
            let suffix = [&[0; 10], patterns.as_slice(), &[0; 67]].concat();
            let mut bytes = model_state_head(17, 0, &suffix);
            push_u32(&mut bytes, 1);
            push_utf16(&mut bytes, &"\0".repeat(40));
            push_u32(&mut bytes, 0);
            push_utf16(&mut bytes, "component.ipt");
            push_fields(&mut bytes, "ff*4 u32:0 00*2");
            push_utf16(&mut bytes, "component");
            push_fields(
                &mut bytes,
                "u32:0 u16:1 u16:2 31*16 32*16 u32:7 u32:1 u32:12 u32:4 u32:0 u32:0",
            );
            let arena = DecodeArena::new();
            let (ctx, root) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
                    .expect("synthetic UFRxDoc fits policy");
            let document = parse_stream(&ctx, root, stream_id(), &DocumentKind::Assembly)
                .expect("both forms read the stream");
            assert_eq!(document.references.len(), 1);
            assert_eq!(document.model_states[0].occurrence_patterns.len(), retained);
            assert_eq!(document.pattern_counts_without_table, without_table);
        }
    }

    /// A stream without external references and without a pattern table, whose
    /// count is `count`; `rest` follows the empty external reference table.
    fn stream_without_a_table(count: u8, tail: &[u8; 67], caption: &str, rest: &[u8]) -> Vec<u8> {
        let suffix = [&[0; 10], &[count, 0, 0, 0][..], tail].concat();
        let mut bytes = model_state_head(17, 0, &suffix);
        push_u32(&mut bytes, 0);
        push_utf16(&mut bytes, caption);
        push_u32(&mut bytes, 0);
        bytes.extend_from_slice(rest);
        bytes
    }

    fn embedded_reference_table() -> Vec<u8> {
        let mut bytes = Vec::new();
        push_fields(&mut bytes, "u32:1 u32:0 00*8 u32:0 u32:0");
        push_utf16(&mut bytes, "embedded.xls");
        push_fields(&mut bytes, "u32:0 u32:0 00*2");
        push_utf16(&mut bytes, "embedded");
        push_fields(&mut bytes, "00*8 u32:0 u32:0");
        bytes
    }

    #[test]
    fn patterns_that_name_an_unread_occurrence_stay_when_the_readings_are_equal() {
        let nuls = "\0".repeat(40);
        let rest = embedded_reference_table();
        for (tail, retained, without_table) in [([0; 67], 0, 1), (tail_naming_99(), 1, 0)] {
            let bytes = stream_without_a_table(1, &tail, &nuls, &rest);
            let arena = DecodeArena::new();
            let (ctx, root) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
                    .expect("synthetic UFRxDoc fits policy");
            let document = parse_stream(&ctx, root, stream_id(), &DocumentKind::Assembly)
                .expect("both forms read the stream");
            assert!(document.occurrences.is_empty());
            assert_eq!(document.model_states[0].occurrence_patterns.len(), retained);
            assert_eq!(document.pattern_counts_without_table, without_table);
        }
    }

    #[test]
    fn patterns_that_name_no_occurrence_yield_to_an_equal_reading_without_a_table() {
        let nuls = "\0".repeat(40);
        // An embedded reference, zeros, and an occurrence block of kind 9.
        for (count, caption, rest, embedded_references, stop_count) in [
            (1, nuls.as_str(), embedded_reference_table(), 1, None),
            (2, "References", vec![0; 80], 0, None),
            (
                2,
                "References",
                [&[0, 0, 0, 0, 1, 0, 0, 0, 9][..], &[0; 80]].concat(),
                0,
                Some(1),
            ),
        ] {
            let bytes = stream_without_a_table(count, &[0; 67], caption, &rest);
            let arena = DecodeArena::new();
            let (ctx, root) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
                    .expect("synthetic UFRxDoc fits policy");
            let document = parse_stream(&ctx, root, stream_id(), &DocumentKind::Assembly)
                .expect("both forms read the stream");
            assert_eq!(document.caption, caption);
            assert_eq!(document.embedded_references.len(), embedded_references);
            assert_eq!(document.occurrence_stop.map(|stop| stop.count), stop_count);
            assert!(document.model_states[0].occurrence_patterns.is_empty());
            assert_eq!(document.pattern_counts_without_table, 1);
        }
    }

    #[test]
    fn a_part_stores_no_occurrence_pattern_table() {
        let mut bytes = model_state_head(17, 0, &[0x5a; 77]);
        push_reference_and_occurrence(&mut bytes);
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic UFRxDoc fits policy");
        let document = parse_stream(&ctx, root, stream_id(), &DocumentKind::Part)
            .expect("a part suffix is head and tail");
        assert!(document.model_states[0].occurrence_patterns.is_empty());
        assert_eq!(document.model_states[0].suffix.window(), [0x5a; 77]);
        assert_eq!(document.occurrences.len(), 1);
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
    fn a_record_that_does_not_parse_ends_the_table_and_keeps_the_earlier_ones() {
        let mut bytes = Vec::new();
        push_u32(&mut bytes, 2);
        push_record(&mut bytes, 18, 2009, [0, 1, 9, 17], "kept", true);
        let second_start = bytes.len();
        push_fields(&mut bytes, "u32:3 u32:10 u32:18 u32:0 u32:3100000");
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic occurrence fits policy");
        let mut cursor = Cursor::scoped("UFRxDoc", root);

        let table = parse_occurrences(&ctx, root, &mut cursor, 18, 2009, 11)
            .expect("a record that does not parse ends the table");

        assert_eq!(table.occurrences.len(), 1);
        assert_eq!(table.occurrences[0].occurrence_id, 9);
        let stop = table.stop.expect("the stop is reported");
        assert_eq!((stop.index, stop.count, stop.offset), (1, 2, second_start));
        assert!(stop.detail.contains("occurrence kind is 0x00000003"));
        assert_eq!(cursor.position(), second_start);
    }

    fn fixture(schema: u16) -> (Vec<u8>, usize) {
        fixture_for_kind(schema, true)
    }

    pub(crate) fn fixture_for_kind(schema: u16, assembly: bool) -> (Vec<u8>, usize) {
        let header_section_version = if schema == 15 { 16 } else { 12 };
        fixture_with_header_version(schema, header_section_version, assembly)
    }

    fn push_reference_and_occurrence(bytes: &mut Vec<u8>) {
        push_u32(bytes, 1);
        push_utf16(bytes, "References");
        push_u32(bytes, 0);
        push_external_reference(bytes, 7);
        push_fields(bytes, "u32:0 u32:1");
        push_record(bytes, 18, 0, [0, 1, 7, 42], "placed", true);
    }

    fn push_external_reference(bytes: &mut Vec<u8>, id: u32) {
        push_external_reference_with(bytes, id, 1, 4);
    }

    fn push_external_reference_with(bytes: &mut Vec<u8>, id: u32, occurrences: u32, flags: u32) {
        push_utf16(bytes, "relative/component.ipt");
        bytes.extend_from_slice(&(-1_i32).to_le_bytes());
        push_utf16(bytes, "library");
        push_u16(bytes, 0);
        push_utf16(bytes, "component");
        push_fields(bytes, "u32:0 u16:1 u16:2 31*16 32*16");
        push_u32(bytes, id);
        push_u32(bytes, occurrences);
        push_u32(bytes, 12);
        push_u32(bytes, flags);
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
        push_fields(&mut bytes, "00*32 10*16 u32:0 20*16");
        push_utf16(&mut bytes, "synthetic.ipt");
        push_fields(&mut bytes, "u16:0 u32:0 u32:0 u16:0");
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
        push_fields(&mut bytes, "u16:1 u32:1 u32:0");
        if header_section_version >= 13 {
            bytes.extend_from_slice(&[0; 32]);
        }
        if schema == 15 {
            push_u32(&mut bytes, 1);
            bytes.push(0);
            push_utf16(&mut bytes, "Master");
            push_fields(&mut bytes, "u16:2 u16:0 u32:0 u32:1");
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
        push_reference_and_occurrence(&mut bytes);
        bytes.extend_from_slice(b"tail");
        (bytes, invariant_offset)
    }

    /// A schema-15 assembly with original file-name state `0x0100` and two entries in the
    /// extended level-of-detail table.
    pub(crate) fn fixture_with_extended_lod_table(header_section_version: u16) -> Vec<u8> {
        extended_lod_table_with_count(header_section_version, 2)
    }

    /// An extended table of two entries and this model-state count.
    pub(crate) fn extended_lod_table_with_count(
        header_section_version: u16,
        count: u32,
    ) -> Vec<u8> {
        let (mut bytes, invariant_offset) =
            fixture_with_header_version(15, header_section_version, true);
        let model_state_count = invariant_offset + 2 + 4 + 4 + 32;
        bytes[model_state_count..model_state_count + 4].copy_from_slice(&count.to_le_bytes());
        let mut name = Vec::new();
        push_utf16(&mut name, "synthetic.ipt");
        let state_offset = bytes
            .windows(name.len())
            .position(|window| window == name)
            .expect("the original file name")
            + name.len();
        let mut table = Vec::new();
        push_fields(&mut table, "u16:256 u32:2");
        for (kind, name, id) in [(2, "", ""), (0, "State1", "xAaaa")] {
            push_u16(&mut table, kind);
            push_u16(&mut table, 1);
            push_utf16(&mut table, name);
            push_u16(&mut table, 0x0101);
            push_u16(&mut table, 0);
            push_utf16(&mut table, id);
        }
        bytes.splice(state_offset..state_offset + 2 + 4 + 4 + 2, table);
        bytes
    }

    const SAVE_MAJOR_OFFSET: usize = 4 + 27 * 2 + 2;

    /// A 2022 assembly save with occurrence section version 28. Its table holds the
    /// document's own record, which stores a document identifier, and then the entry of
    /// the external reference.
    pub(crate) fn fixture_with_document_entry() -> Vec<u8> {
        let mut bytes = fixture_with_extended_lod_table(15);
        bytes[4 + 3 * 2] = 28;
        bytes[SAVE_MAJOR_OFFSET] = 26;
        let mut table = Vec::new();
        push_u32(&mut table, 1);
        push_record(&mut table, 18, 0, [0, 1, 7, 42], "placed", true);
        let offset = bytes
            .windows(table.len())
            .position(|window| window == table)
            .expect("the occurrence table");
        bytes.truncate(offset);
        push_u32(&mut bytes, 2);
        push_record(&mut bytes, 28, 2022, [1, 0, 8, 43], "", true);
        push_record(&mut bytes, 28, 2022, [0, 7, 7, 42], "placed", true);
        bytes.extend_from_slice(b"tail");
        bytes
    }

    /// How the last record of an occurrence table reads.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum LastRecord {
        Reads,
        /// The layout is unknown.
        Unknown,
    }

    /// The fixture above, whose external reference declares `declared`
    /// occurrences. The table read ends before the entry that joins it, unless
    /// `last` reads. `second` adds a reference without an entry that declares
    /// that number of occurrences.
    pub(crate) fn fixture_with_declared_occurrences(
        declared: u32,
        second: Option<u32>,
        last: LastRecord,
    ) -> Vec<u8> {
        let mut bytes = fixture_with_document_entry();
        let mut reference = Vec::new();
        push_fields(&mut reference, "32*16 u32:7 u32:1");
        let end = bytes
            .windows(reference.len())
            .position(|window| window == reference)
            .expect("the external reference")
            + reference.len();
        bytes[end - 4..end].copy_from_slice(&declared.to_le_bytes());
        match last {
            LastRecord::Reads => {}
            LastRecord::Unknown => {
                let marker = bytes
                    .windows(2)
                    .rposition(|window| window == [0x80, 0x20])
                    .expect("the last entry stores the marker");
                bytes[marker + 1] = 0x10;
            }
        }
        if let Some(second) = second {
            let mut caption = Vec::new();
            push_utf16(&mut caption, "References");
            let caption_offset = bytes
                .windows(caption.len())
                .position(|window| window == caption)
                .expect("the external-reference caption");
            bytes[caption_offset - 4..caption_offset].copy_from_slice(&2_u32.to_le_bytes());
            let first = caption_offset + caption.len() + 4;
            // The version and flag words follow the declared count.
            let record_end = end + 8;
            let mut record = bytes[first..record_end].to_vec();
            let words = record.len() - 16;
            record[words..words + 4].copy_from_slice(&9_u32.to_le_bytes());
            record[words + 4..words + 8].copy_from_slice(&second.to_le_bytes());
            bytes.splice(record_end..record_end, record);
        }
        bytes
    }

    /// The offset after the original file name of a fixture.
    fn after_file_name(bytes: &[u8]) -> usize {
        let mut name = Vec::new();
        push_utf16(&mut name, "synthetic.ipt");
        bytes
            .windows(name.len())
            .position(|window| window == name)
            .expect("the original file name")
            + name.len()
    }

    /// A schema-15 assembly at section version 15 with this original file-name state
    /// and a level-of-detail table in the form with header pairs.
    pub(crate) fn with_short_lod_table(
        file_name_state: u16,
        entries: u32,
        pairs: u32,
        active: u16,
    ) -> Vec<u8> {
        let (mut bytes, _) = fixture_with_header_version(15, 15, true);
        let offset = after_file_name(&bytes);
        let mut table = Vec::new();
        push_u16(&mut table, file_name_state);
        push_u32(&mut table, entries);
        for _ in 0..entries {
            push_fields(&mut table, "u16:2 u16:1 u32:0 u16:0");
        }
        push_u32(&mut table, pairs);
        for _ in 0..pairs {
            push_utf16(&mut table, "key");
            push_utf16(&mut table, "value");
        }
        push_u16(&mut table, active);
        bytes.splice(offset..offset + 2 + 4 + 4 + 2, table);
        bytes
    }

    fn with_ufrx<T>(
        bytes: &[u8],
        policy: &DecodePolicy,
        read: impl FnOnce(Result<UfrxDocument<'_>, CodecError>) -> T,
    ) -> T {
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, policy)
            .expect("synthetic UFRxDoc fits policy");
        read(parse_stream(
            &ctx,
            root,
            stream_id(),
            &DocumentKind::Assembly,
        ))
    }

    #[test]
    fn a_short_lod_table_reads_alike_with_and_without_the_file_name_state() {
        // The fixture counts one model state.
        for (entries, pairs, active, extended_entries, assumed) in [
            (0, 0, 0, 0, true),
            (1, 0, 0, 1, false),
            (1, 0, 1, 0, false),
            (1, 1, 0, 0, false),
            (2, 0, 0, 0, true),
        ] {
            let case = format!("{entries} {pairs} {active}");
            let [plain, stated] = [0, 0x0100].map(|state| {
                let bytes = with_short_lod_table(state, entries, pairs, active);
                with_ufrx(&bytes, &DecodePolicy::default(), |document| {
                    let document = document.expect("the short form parses");
                    let form = (state != 0).then_some((extended_entries, assumed));
                    let (entries, assumed) = form.unwrap_or_default();
                    assert_eq!(document.extended_lod_table_entries, entries, "{case}");
                    assert_eq!(document.lod_table_form_assumed, assumed, "{case}");
                    assert_eq!(document.references.len(), 1);
                    assert_eq!(document.occurrences.len(), 1);
                    (
                        document.representation,
                        document.unparsed_tail.window().to_vec(),
                    )
                })
            });
            assert_eq!(plain, stated, "{case}");
        }
    }

    #[test]
    fn the_model_state_count_chooses_the_lod_table_form() {
        use super::{Header, LodTableForm::Extended, LodTableForm::Short};
        const LIMIT: usize = usize::MAX;
        let limit = || {
            let mut policy = DecodePolicy::default();
            policy.limits.max_entities = 0;
            let arena = DecodeArena::new();
            let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
            ctx.charge_entities(1, "test")
                .expect_err("no entity is allowed")
        };
        let bytes = with_short_lod_table(0, 1, 0, 0);
        // Of each header: the entries, the end of the table, and the model-state
        // count; or the offset where the header stops, `LIMIT` for a resource limit.
        for (short, extended, unread, expected) in [
            (Ok((1, 10, 1)), Ok((1, 20, 3)), &[][..], Ok((Short, false))),
            (Ok((3, 10, 0)), Ok((3, 20, 3)), &[], Ok((Extended, false))),
            (Ok((3, 10, 3)), Ok((3, 20, 3)), &[], Ok((Short, true))),
            (Ok((3, 10, 0)), Ok((3, 20, 0)), &[], Ok((Short, true))),
            (Ok((1, 10, 1)), Ok((1, 10, 1)), &[], Ok((Extended, false))),
            (Ok((1, 10, 2)), Ok((1, 10, 2)), &[], Ok((Short, true))),
            (
                Ok((3, 10, 0)),
                Ok((3, 20, 3)),
                &[Extended],
                Ok((Short, true)),
            ),
            (
                Ok((3, 10, 0)),
                Ok((3, 20, 3)),
                &[Extended, Short],
                Err("Extended"),
            ),
            (Ok((3, 10, 3)), Ok((3, 20, 0)), &[Short], Err("Short")),
            (Ok((3, 10, 0)), Ok((3, 20, 0)), &[Short], Err("Short")),
            (Ok((1, 10, 1)), Err(99), &[], Ok((Short, false))),
            (Ok((2, 10, 1)), Err(99), &[], Ok((Short, true))),
            (Err(9), Ok((3, 20, 3)), &[], Ok((Extended, false))),
            (Err(9), Ok((3, 20, 0)), &[], Ok((Extended, true))),
            (Err(9), Ok((3, 20, 0)), &[Extended], Err("Extended")),
            // An extended table without entries does not agree with a count of 0.
            (Ok((0, 10, 2)), Ok((0, 4, 0)), &[], Ok((Short, true))),
            (Ok((0, 10, 0)), Ok((0, 4, 0)), &[], Ok((Short, true))),
            (Err(9), Ok((0, 4, 0)), &[], Ok((Extended, true))),
            (Ok((1, 10, 0)), Ok((1, 10, 0)), &[], Ok((Short, true))),
            (Err(9), Err(8), &[], Err("Short")),
            (Err(8), Err(9), &[], Err("Extended")),
            (Err(LIMIT), Ok((3, 20, 3)), &[], Err("limit")),
            (Ok((1, 10, 1)), Err(LIMIT), &[], Err("limit")),
        ] {
            let arena = DecodeArena::new();
            let (ctx, root) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
                    .expect("synthetic UFRxDoc fits policy");
            let stop = |form| CodecError::malformed(format_args!("{form:?}"));
            let header = |form, read: Result<(usize, usize, usize), usize>| match read {
                Ok((lod_entry_count, lod_table_end, lod_count)) => (
                    Ok(Header {
                        form,
                        lod_entry_count,
                        lod_table_end,
                        representation: None,
                        legacy_active_design_view: None,
                        lod_count,
                        rest: Cursor::scoped("UFRxDoc", root),
                    }),
                    0,
                ),
                Err(LIMIT) => (Err(limit()), 0),
                Err(end) => (Err(stop(form)), end),
            };
            let read = |unread_error: &dyn Fn(super::LodTableForm) -> CodecError| {
                super::parse_counted_form(
                    header(Short, short),
                    header(Extended, extended),
                    |header| {
                        if unread.contains(&header.form) {
                            return Err(unread_error(header.form));
                        }
                        let mut document =
                            parse_stream(&ctx, root, stream_id(), &DocumentKind::Assembly)?;
                        document.caption = format!("{:?}", header.form);
                        Ok(document)
                    },
                )
            };
            let case = format!("{short:?} {extended:?} {unread:?}");
            match (read(&stop), expected) {
                (Ok(document), Ok((form, assumed))) => {
                    assert_eq!(document.caption, format!("{form:?}"), "{case}");
                    assert_eq!(document.lod_table_form_assumed, assumed, "{case}");
                }
                (Err(CodecError::ResourceLimit(_)), Err("limit")) => {}
                (Err(CodecError::Malformed(detail)), Err(form)) => {
                    assert_eq!(detail, form, "{case}");
                }
                (read, _) => panic!("{case}: {:?}", read.map(|document| document.caption)),
            }
            if !unread.is_empty() {
                let read = read(&|_| limit());
                assert!(matches!(read, Err(CodecError::ResourceLimit(_))), "{case}");
            }
        }
    }

    #[test]
    fn a_damaged_short_stream_is_not_read_in_the_extended_form() {
        let stream = |state: u16| {
            let (mut bytes, _) = fixture_with_header_version(15, 15, true);
            bytes.truncate(after_file_name(&bytes));
            push_u16(&mut bytes, state);
            push_fields(
                &mut bytes,
                "u32:1 u16:1 u16:1 u32:0 u16:257 u32:1 u32:0 u32:0 u16:0 u16:0 u16:0 00*4 \
                 u32:0 u16:1 u16:1 u32:65536 u16:0 u16:1 00*120",
            );
            bytes
        };
        let start = stream(0).len() - 120;
        for offset in start..stream(0).len() {
            for value in [1, 2, 0x8f] {
                let [plain, stated] = [0, 0x0100].map(|state| {
                    let mut bytes = stream(state);
                    bytes[offset] = value;
                    with_ufrx(&bytes, &DecodePolicy::default(), |document| {
                        document
                            .map(|document| {
                                assert_eq!(document.extended_lod_table_entries, 0);
                                (document.representation, document.unparsed_tail.start())
                            })
                            .map_err(|_| "unread")
                    })
                });
                assert_eq!(plain, stated, "{value} at {offset}");
            }
        }
    }

    #[test]
    fn an_extended_lod_table_is_read_where_the_model_state_count_agrees() {
        let bytes = fixture_with_extended_lod_table(15);
        with_ufrx(&bytes, &DecodePolicy::default(), |document| {
            let document = document.expect("the extended form parses");
            assert_eq!(document.extended_lod_table_entries, 2);
            assert!(!document.lod_table_form_assumed);
            assert_eq!(document.references.len(), 1);
        });
        let mut neither = bytes;
        neither.truncate(after_file_name(&neither) + 8);
        with_ufrx(&neither, &DecodePolicy::default(), |document| {
            assert!(
                matches!(document, Err(CodecError::Truncated { .. })),
                "{document:?}"
            );
        });
    }

    #[test]
    fn an_extended_lod_table_with_another_model_state_count_is_assumed() {
        for count in [1, 4, 8] {
            let bytes = extended_lod_table_with_count(15, count);
            with_ufrx(&bytes, &DecodePolicy::default(), |document| {
                let document = document.expect("the extended form parses");
                assert_eq!(document.extended_lod_table_entries, 2);
                assert!(document.lod_table_form_assumed);
                assert_eq!(document.references.len(), 1);
            });
        }
    }

    #[test]
    fn a_table_without_entries_keeps_the_short_form() {
        let [plain, stated] = [0, 0x0100].map(|state| {
            let (mut bytes, _) = fixture_with_header_version(15, 15, true);
            bytes.truncate(after_file_name(&bytes));
            push_u16(&mut bytes, state);
            // The extended form starts at the pair count: the design-view prefix 8
            // is then the length of a name, the second word of 1 the invariant, and
            // the model-state count a zero word after the two that the short form has.
            push_fields(
                &mut bytes,
                "u32:0 u32:0 u16:0 u16:0 u16:8 00*18 u16:1 00*8 u16:1 00*30 u32:2 00*400",
            );
            with_ufrx(&bytes, &DecodePolicy::default(), |document| {
                let document = document.expect("the short form parses");
                assert_eq!(document.extended_lod_table_entries, 0);
                assert_eq!(document.lod_table_form_assumed, state != 0);
                assert_eq!(document.model_states.len(), 2);
                (document.representation, document.unparsed_tail.start())
            })
        });
        assert_eq!(plain, stated);
    }

    /// A stream that fits both forms of a table of two entries. The active
    /// design-view state of the short form is the secondary state of the other.
    pub(crate) fn stream_of_both_lod_table_forms() -> Vec<u8> {
        let (mut bytes, _) = fixture_with_header_version(15, 15, true);
        bytes.truncate(after_file_name(&bytes));
        push_fields(
            &mut bytes,
            "u16:256 u32:2 00*20 u32:0 u16:0 u16:0 u16:0 00*4 u32:0 u16:7 u16:0 u32:0 u16:0 \
             u16:1 u32:0 u32:1 00*32 u32:0 u32:0 u32:0 u32:0 u32:0 u32:0 00*16",
        );
        bytes
    }

    #[test]
    fn a_stream_whose_count_agrees_with_no_lod_table_form_keeps_the_short_one_and_says_so() {
        let bytes = stream_of_both_lod_table_forms();
        with_ufrx(&bytes, &DecodePolicy::default(), |document| {
            let document = document.expect("the stream parses");
            assert!(document.lod_table_form_assumed);
            assert_eq!(document.extended_lod_table_entries, 0);
            let representation = document.representation.expect("a schema-15 header");
            assert_eq!(representation.active_design_view_state, [7, 0]);
            assert_eq!(representation.secondary_active_lod_state, [0, 0]);
        });
    }

    #[test]
    fn reading_both_lod_table_forms_charges_no_session_limit() {
        let mut policy = DecodePolicy::default();
        policy.limits.max_retained_bytes = 0;
        policy.limits.max_entities = 0;
        for (bytes, assumed) in [
            (with_short_lod_table(0, 1, 0, 0), false),
            (with_short_lod_table(0x0100, 1, 0, 0), false),
            (stream_of_both_lod_table_forms(), true),
            (fixture_with_extended_lod_table(15), false),
        ] {
            with_ufrx(&bytes, &policy, |document| {
                let document = document.expect("the reader charges no session limit");
                assert_eq!(document.lod_table_form_assumed, assumed);
            });
        }
    }

    /// Set the first extended-header state word of the record that starts `record`.
    fn set_header_state(record: &mut [u8], state: u32) {
        let marker = record
            .windows(2)
            .position(|window| window == [0x80, 0x20])
            .expect("the record stores the marker");
        record[marker + 2..marker + 6].copy_from_slice(&state.to_le_bytes());
    }

    #[test]
    fn a_2023_save_stores_the_header_state_1_extension_at_section_version_15() {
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

    #[test]
    fn a_2022_part_save_with_two_zero_padding_bytes_and_short_0x80_suffix_parses() {
        let (mut bytes, invariant_offset) = fixture_with_header_version(15, 15, false);
        bytes[SAVE_MAJOR_OFFSET] = 26;
        let suffix_start = bytes
            .windows(77)
            .position(|window| window == [0x5a; 77])
            .expect("fixture stores the 77-byte model-state suffix");
        let mut short_suffix = [0_u8; 11];
        short_suffix[0] = 0x80;
        short_suffix[8] = 0x04;
        bytes.splice(suffix_start..suffix_start + 77, short_suffix);
        bytes.splice(invariant_offset..invariant_offset, 0_u16.to_le_bytes());

        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic UFRxDoc fits policy");
        let parsed = parse_stream(&ctx, root, stream_id(), &DocumentKind::Part)
            .expect("two-byte zero pad and short 0x80 suffix parse in 2022 sec_ver 15 part");
        assert_eq!(parsed.model_states.len(), 1);
        assert_eq!(parsed.model_states[0].suffix.window(), short_suffix);
        assert_eq!(parsed.references.len(), 1);
        assert_eq!(parsed.references[0].path, "relative/component.ipt");

        // Negative: an assembly does not admit the short 0x80 part suffix.
        let (mut asm, asm_invariant) = fixture_with_header_version(15, 15, true);
        asm[SAVE_MAJOR_OFFSET] = 26;
        let asm_suffix = asm
            .windows(77)
            .position(|window| window == [0x5a; 77])
            .expect("assembly fixture stores the 77-byte model-state suffix");
        asm.splice(asm_suffix..asm_suffix + 77, short_suffix);
        asm.splice(asm_invariant..asm_invariant, 0_u16.to_le_bytes());
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&asm, &arena, &DecodePolicy::default())
            .expect("synthetic assembly UFRxDoc fits policy");
        assert!(matches!(
            parse_stream(&ctx, root, stream_id(), &DocumentKind::Assembly),
            Err(CodecError::Malformed(_) | CodecError::Truncated { .. })
        ));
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

    /// An occurrence record with its kind, reference id, id, and key. A record
    /// without sections ends at the no-section trailer. A record of kind 1 ends
    /// with a name, which is empty without a reference id, and an identifier.
    fn push_record(
        bytes: &mut Vec<u8>,
        section_version: u16,
        save_year: u16,
        ids: [u32; 4],
        title: &str,
        sections: bool,
    ) {
        for value in ids {
            push_u32(bytes, value);
        }
        push_u32(bytes, 1);
        push_utf16(bytes, title);
        if section_version >= 28 {
            let own_document = ids[..2] == [1, 0];
            let state = [2 * u32::from(own_document), u32::from(sections), 0];
            push_extended_header(bytes, 3, state);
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
        if !sections {
            push_fields(bytes, "u32:0 u16:0");
            push_u32(bytes, u32::MAX);
            push_utf16(bytes, "");
            bytes.push(0);
            return;
        }
        for _ in 0..(if section_version < 28 && ids[1] == 0 {
            0
        } else {
            2
        }) {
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
            push_u32(bytes, 0x00ff_ffff);
            push_u32(bytes, 0);
            if save_year >= 2022 {
                bytes.push(0);
            }
        }
        if ids[0] == 1 {
            push_document(bytes, if ids[1] == 0 { "" } else { "bracket-02" });
        }
    }

    fn push_document(bytes: &mut Vec<u8>, name: &str) {
        push_utf16(bytes, name);
        bytes.extend_from_slice(&[0x33; 16]);
    }

    /// The record of a document whose name is `name`.
    fn push_document_record(bytes: &mut Vec<u8>, reference_id: u32, name: &str) {
        let start = bytes.len();
        push_record(bytes, 28, 2024, [1, reference_id, 9, 17], "", true);
        let stored = if reference_id == 0 { "" } else { "bracket-02" };
        let mut end = Vec::new();
        push_document(&mut end, stored);
        assert!(bytes[start..].ends_with(&end));
        bytes.truncate(bytes.len() - end.len());
        push_document(bytes, name);
    }

    fn occurrence_table<T>(
        bytes: &[u8],
        section_version: u16,
        save_year: u16,
        read: impl FnOnce(OccurrenceTable<'_>, usize) -> T,
    ) -> T {
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default())
            .expect("synthetic occurrence fits policy");
        let mut cursor = Cursor::scoped("UFRxDoc", root);
        let table = parse_occurrences(&ctx, root, &mut cursor, section_version, save_year, 15)
            .expect("the table reads or stops");
        read(table, cursor.position())
    }

    /// From 2026 any record can set bit 1 of its first state word. Before, only the
    /// record of kind 1 without a reference id does.
    #[test]
    fn bit_1_of_the_state_word_belongs_to_the_record_of_the_document() {
        let refused = |value: u32| {
            Some(format!(
                "malformed container: UFRxDoc occurrence extended-header state is {value:#010x}, expected 0x00000000"
            ))
        };
        for (save_year, kind, reference_id, state, stop) in [
            (2022, 1, 0, 2, None),
            (2022, 1, 0, 0, None),
            (2022, 1, 0, 4, refused(4)),
            (2022, 1, 7, 2, refused(2)),
            (2022, 0, 0, 2, refused(2)),
            (2022, 0, 1, 2, refused(2)),
            (2026, 0, 1, 2, None),
            (2026, 0, 0, 0, None),
        ] {
            let case = (save_year, kind, reference_id, state);
            let mut bytes = Vec::new();
            push_u32(&mut bytes, 2);
            let record = [kind, reference_id, 9, 17];
            push_record(&mut bytes, 28, save_year, record, "", true);
            set_header_state(&mut bytes[4..], state);
            push_record(&mut bytes, 28, save_year, [0, 1, 10, 18], "", true);
            occurrence_table(&bytes, 28, save_year, |table, end| {
                let read = table.occurrences.iter().map(|record| record.occurrence_id);
                let read = read.collect::<Vec<_>>();
                assert_eq!(table.stop.map(|stop| stop.detail), stop, "{case:?}");
                if stop.is_none() {
                    assert_eq!((read, end), (vec![9, 10], bytes.len()), "{case:?}");
                } else {
                    assert_eq!((read, end), (vec![], 4), "{case:?}");
                }
            });
        }
    }

    /// The name of a document ends its record, wherever the record stands, and the
    /// next record or the tail follows it.
    #[test]
    fn a_record_of_a_document_ends_with_its_name_and_identifier() {
        for (reference_id, name, accepted) in [
            (0, "", true),
            (0, "primary", true),
            (0, "pri\u{1}mary", false),
            (7, "bracket-02", true),
            (7, "", false),
            (7, "bracket\u{0}", false),
        ] {
            for followed in [false, true] {
                let mut bytes = Vec::new();
                push_u32(&mut bytes, 1 + u32::from(followed));
                push_document_record(&mut bytes, reference_id, name);
                let document_end = bytes.len();
                if followed {
                    push_record(&mut bytes, 28, 2024, [0, 1, 10, 18], "leaf", true);
                }
                let table_end = bytes.len();
                push_fields(&mut bytes, "u32:1 u32:3");
                occurrence_table(&bytes, 28, 2024, |table, end| {
                    let read = table.occurrences.len();
                    assert_eq!(table.stop.is_none(), accepted, "{name:?}");
                    if accepted {
                        assert_eq!((read, end), (1 + usize::from(followed), table_end));
                        let document = table.occurrences[0].document.as_ref();
                        let document = document.expect("a record of kind 1");
                        assert_eq!((document.name.as_str(), document.id), (name, [0x33; 16]));
                        assert!(table.occurrences[1..]
                            .iter()
                            .all(|record| record.document.is_none()));
                    } else {
                        assert_eq!((read, end), (0, 4), "{name:?}");
                    }
                });
                for len in document_end - 20..document_end {
                    occurrence_table(&bytes[..len], 28, 2024, |table, end| {
                        assert!(table.stop.is_some() && table.occurrences.is_empty());
                        assert_eq!(end, 4);
                    });
                }
            }
        }
    }

    /// The kind of an ordinary record changed to 1: the list after the table is no
    /// name, and neither is the next record.
    #[test]
    fn an_ordinary_record_with_kind_1_ends_the_table_read() {
        for followed in [false, true] {
            let mut bytes = Vec::new();
            push_u32(&mut bytes, 1 + u32::from(followed));
            push_record(&mut bytes, 28, 2024, [0, 1, 9, 17], "", true);
            bytes[4] = 1;
            if followed {
                push_record(&mut bytes, 28, 2024, [0, 1, 10, 18], "", true);
            }
            push_fields(&mut bytes, "u32:3 u32:1");
            push_utf16(&mut bytes, "a");
            bytes.extend_from_slice(&[0; 32]);
            occurrence_table(&bytes, 28, 2024, |table, end| {
                assert_eq!((table.occurrences.len(), end), (0, 4));
                let detail = table.stop.expect("the table read ends").detail;
                assert!(
                    detail.contains("the member name of a factory")
                        || detail.contains("control character"),
                    "{detail}"
                );
            });
        }
    }

    #[test]
    fn a_record_of_a_document_without_sections_is_not_read() {
        // Before section version 28 a record without a reference id stores none.
        for (version, save_year, reference_id, sections) in [
            (28, 2022, 0, false),
            (28, 2022, 7, false),
            (21, 2019, 0, true),
            (18, 2014, 0, true),
        ] {
            let mut bytes = Vec::new();
            push_u32(&mut bytes, 1);
            let ids = [1, reference_id, 9, 17];
            push_record(&mut bytes, version, save_year, ids, "", sections);
            occurrence_table(&bytes, version, save_year, |table, _| {
                assert!(table.occurrences.is_empty());
                assert_eq!(
                    table.stop.expect("the table read ends").detail,
                    "malformed container: UFRxDoc occurrence of kind 1 stores no property sections"
                );
            });
        }
    }

    /// The bytes that were read as a name block, an entry with a text of its
    /// own: they are the end of a record without sections, a kind, and the
    /// start of the next record, whose title is the text.
    #[test]
    fn the_words_of_a_name_block_are_a_trailer_a_kind_and_the_next_record() {
        let mut bytes = Vec::new();
        push_u32(&mut bytes, 3);
        push_fields(&mut bytes, "u32:0 u32:1 u32:1 u32:1 u32:0 u32:0");
        push_extended_header(&mut bytes, 2, [0, 0, 0]);
        push_fields(&mut bytes, "00*6 ff*4 00*9 u32:1 u32:2 u32:2 u32:1");
        push_utf16(&mut bytes, "root");
        push_extended_header(&mut bytes, 3, [0, 1, 0]);
        // Two sections, the settings, and the export section with its padding.
        push_fields(&mut bytes, "00*16 u32:0 00*10 u32:16777215 u32:0 00");
        push_record(&mut bytes, 28, 2025, [0, 1, 3, 3], "leaf", true);
        occurrence_table(&bytes, 28, 2025, |table, end| {
            assert!(table.stop.is_none());
            let read: Vec<_> = table
                .occurrences
                .iter()
                .map(|occurrence| {
                    let title = occurrence.title.as_deref().unwrap_or_default();
                    (occurrence.reference_id, occurrence.occurrence_id, title)
                })
                .collect();
            assert_eq!(read, [(1, 1, ""), (1, 2, "root"), (1, 3, "leaf")]);
            assert_eq!(end, bytes.len());
        });
    }

    #[test]
    fn a_kind_stands_before_every_occurrence_record() {
        // The position and the reference id of the record of kind 1. That of a
        // factory is the last of its table, that of the document can stand in the
        // middle.
        for (section_version, save_year, document) in [
            (18, 2014, None),
            (21, 2021, None),
            (21, 2019, Some((2, 7))),
            (27, 2021, None),
            (28, 2022, None),
            (28, 2022, Some((1, 0))),
            (28, 2023, Some((2, 0))),
            (28, 2023, Some((2, 7))),
            (28, 2027, Some((2, 7))),
        ] {
            let mut bytes = Vec::new();
            push_u32(&mut bytes, 3);
            for (index, id) in (0..).zip([11, 12, 13]) {
                let (kind, reference) = match document {
                    Some((position, reference)) if position == index => (1, reference),
                    _ => (0, 1),
                };
                let ids = [kind, reference, id, id + 20];
                push_record(&mut bytes, section_version, save_year, ids, "title", true);
            }
            let table_end = bytes.len();
            push_u32(&mut bytes, 1);
            occurrence_table(&bytes, section_version, save_year, |table, end| {
                assert!(table.stop.is_none());
                assert_eq!(end, table_end);
                for (index, (record, id)) in table.occurrences.iter().zip([11, 12, 13]).enumerate()
                {
                    assert_eq!(record.occurrence_id, id);
                    let name = document
                        .filter(|(position, _)| *position == index)
                        .map(|(_, reference)| if reference == 0 { "" } else { "bracket-02" });
                    let stored = record.document.as_ref().map(|stored| stored.name.as_str());
                    assert_eq!(stored, name);
                }
                assert_eq!(table.occurrences.len(), 3);
            });
        }
    }

    #[test]
    fn a_kind_follows_a_record_without_sections() {
        for (kind, reference_id) in [(0, 1), (0, 0), (1, 0)] {
            let mut bytes = Vec::new();
            push_u32(&mut bytes, 3);
            push_record(&mut bytes, 28, 2023, [0, 0, 1, 1], "", false);
            let ids = [kind, reference_id, 2, 2];
            push_record(&mut bytes, 28, 2023, ids, "root", true);
            push_record(&mut bytes, 28, 2023, [0, 0, 3, 3], "", false);
            occurrence_table(&bytes, 28, 2023, |table, end| {
                assert!(table.stop.is_none());
                let read: Vec<_> = table
                    .occurrences
                    .iter()
                    .map(|occurrence| {
                        let title = occurrence.title.as_deref().unwrap_or_default();
                        let document = occurrence.document.is_some();
                        (document, occurrence.occurrence_id, title)
                    })
                    .collect();
                assert_eq!(
                    read,
                    [(false, 1, ""), (kind == 1, 2, "root"), (false, 3, "")]
                );
                assert_eq!(end, bytes.len());
            });
        }
    }

    /// An assembly stream at section-version entries 28 and 17, saved with
    /// 2024, up to the pattern table `patterns`.
    fn head_saved_with_2024(patterns: &[u8]) -> Vec<u8> {
        const OCCURRENCE_VERSION_OFFSET: usize = 4 + 3 * 2;
        const SAVE_MAJOR_OFFSET: usize = 4 + 27 * 2 + 2;
        let suffix = [&[0x5a; 10], patterns, &[0x5a; 67]].concat();
        let mut bytes = model_state_head(17, 0, &suffix);
        bytes[OCCURRENCE_VERSION_OFFSET] = 28;
        bytes[SAVE_MAJOR_OFFSET] = 28;
        bytes
    }

    /// An external reference of [`stream_with_a_placed_family_member`].
    #[derive(Debug, Clone, Copy)]
    pub(crate) struct StoredReference {
        pub(crate) id: u32,
        pub(crate) occurrences: u32,
        pub(crate) flags: u32,
        /// The value after the family-table row, which flag `0x20` calls for.
        pub(crate) member_value: Option<u32>,
    }

    /// An assembly stream with `references` and the occurrence 11 of the
    /// reference 1 and 13 of the reference 5.
    pub(crate) fn stream_with_a_placed_family_member(references: &[StoredReference]) -> Vec<u8> {
        let mut bytes = head_saved_with_2024(&[0; 4]);
        push_u32(
            &mut bytes,
            u32::try_from(references.len()).expect("a reference count"),
        );
        push_utf16(&mut bytes, "References");
        push_u32(&mut bytes, 0);
        for reference in references {
            push_external_reference_with(
                &mut bytes,
                reference.id,
                reference.occurrences,
                reference.flags,
            );
            if let Some(value) = reference.member_value {
                push_utf16(&mut bytes, "bracket-02");
                push_u32(&mut bytes, value);
            }
        }
        push_fields(&mut bytes, "u32:0 u32:2");
        for record in [[0, 1, 11, 31], [0, 5, 13, 33]] {
            push_record(&mut bytes, 28, 2024, record, "title", true);
        }
        bytes.extend_from_slice(b"tail");
        bytes
    }

    /// An assembly stream at section-version entries 28 and 17, saved with
    /// 2024: the pattern table `patterns`, the occurrences 11 and 13, and the
    /// record 12 for the factory of the family.
    pub(crate) fn stream_of_a_family_member(patterns: &[u8]) -> Vec<u8> {
        let mut bytes = head_saved_with_2024(patterns);
        push_u32(&mut bytes, 2);
        push_utf16(&mut bytes, "References");
        push_u32(&mut bytes, 0);
        push_external_reference(&mut bytes, 1);
        push_external_reference(&mut bytes, 7);
        push_fields(&mut bytes, "u32:0 u32:3");
        for record in [[0, 1, 11, 31], [0, 1, 13, 33], [1, 7, 12, 32]] {
            push_record(&mut bytes, 28, 2024, record, "title", true);
        }
        bytes.extend_from_slice(b"tail");
        bytes
    }
}
