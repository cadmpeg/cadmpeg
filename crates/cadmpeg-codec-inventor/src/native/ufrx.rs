// SPDX-License-Identifier: Apache-2.0
//! `UFRx` document states and their owned child records.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::layout::{
    ufrx_model_state_suffix_head as suffix_head, ufrx_model_state_suffix_tail as suffix_tail,
    ufrx_occurrence_pattern as pattern, ufrx_occurrence_pattern_copy as pattern_copy,
    ufrx_occurrence_pattern_source as pattern_source,
    ufrx_occurrence_pattern_table as pattern_table,
};
use cadmpeg_core::text::lower_hex;
use cadmpeg_ir::native::bytes::NativeBytes;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::hash::digest::Sha256Digest;

use cadmpeg_ir::native::{NativeConvertError, NativeNamespace};
use serde::{ser::SerializeStruct, Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::num::NonZeroU64;

/// The highest entry count of an occurrence table that the reader accepts.
// resource-cap: MAX_OCCURRENCES = 2
pub(crate) const MAX_OCCURRENCES: usize = 1_000_000;

fn is_blank(value: &str) -> bool {
    value.chars().all(char::is_whitespace)
}

const SUFFIX_WITH_TABLE_LEN: usize = suffix_head::LEN + pattern_table::LEN + suffix_tail::LEN;
const SUFFIX_WITHOUT_TABLE_LEN: usize = suffix_head::LEN + suffix_tail::LEN;
pub(crate) const SHORT_LEGACY_SUFFIX_LEN: usize = 11;

/// The bytes of a model-state suffix whose occurrence-pattern table holds
/// `patterns`.
fn suffix_len_with(patterns: &[UfrxOccurrencePatternRecord]) -> Option<u64> {
    let size = cadmpeg_core::decode::u64_from_index;
    let sources = patterns.iter().flat_map(|pattern| &pattern.sources);
    let copies = sources.clone().try_fold(0_u64, |acc, source| {
        acc.checked_add(size(source.copies.len()))
    })?;
    let base = size(SUFFIX_WITH_TABLE_LEN);
    let pattern_bytes = size(patterns.len()).checked_mul(size(pattern::LEN))?;
    let source_bytes = size(sources.count()).checked_mul(size(pattern_source::LEN))?;
    let copy_bytes = copies.checked_mul(size(pattern_copy::LEN))?;
    base.checked_add(pattern_bytes)?
        .checked_add(source_bytes)?
        .checked_add(copy_bytes)
}

pub(crate) fn model_state_issue(
    suffix_len: u64,
    patterns: &[UfrxOccurrencePatternRecord],
    name: &str,
) -> Option<&'static str> {
    let without_table = cadmpeg_core::decode::u64_from_index(SUFFIX_WITHOUT_TABLE_LEN);
    let short_legacy = cadmpeg_core::decode::u64_from_index(SHORT_LEGACY_SUFFIX_LEN);
    let stores_no_table =
        patterns.is_empty() && (suffix_len == without_table || suffix_len == short_legacy);
    if !stores_no_table && suffix_len_with(patterns) != Some(suffix_len) {
        Some("suffix_len must be the length of the suffix that holds occurrence_patterns")
    } else if is_blank(name) {
        Some("name must not be empty")
    } else {
        None
    }
}

pub(crate) fn external_reference_issue(path: &str, has_document_id: bool) -> Option<&'static str> {
    (is_blank(path) && !has_document_id).then_some("path or a nonzero document_id is required")
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Identifier16(NonBlankString);

impl Identifier16 {
    fn try_new(value: String) -> Result<Self, String> {
        if value.len() != 32 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err("identifier must contain 32 hexadecimal digits".to_owned());
        }
        NonBlankString::new(value)
            .map(Self)
            .ok_or_else(|| "identifier must contain 32 hexadecimal digits".to_owned())
    }

    fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct NonzeroDocumentId(Identifier16);

impl NonzeroDocumentId {
    fn try_new(value: Identifier16) -> Result<Self, String> {
        if value.as_str().bytes().all(|byte| byte == b'0') {
            Err("document_id must be nonzero".to_owned())
        } else {
            Ok(Self(value))
        }
    }

    fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

pub(crate) fn embedded_reference_issue(record_len: u64) -> Option<&'static str> {
    (record_len == 0).then_some("record_len must not be zero")
}

pub(crate) fn occurrence_issue(header_padding_words: u8, record_len: u64) -> Option<&'static str> {
    if header_padding_words > 8 {
        Some("header_padding_words must not exceed 8")
    } else {
        embedded_reference_issue(record_len)
    }
}

pub(crate) fn representation_issue(
    design_views: Option<&[UfrxDesignView]>,
    active_design_view: &str,
) -> Option<&'static str> {
    for view in design_views.unwrap_or_default() {
        if is_blank(&view.name) {
            return Some("design view name must not be empty");
        }
        if is_blank(&view.kind) {
            return Some("design view kind must not be empty");
        }
    }
    is_blank(active_design_view).then_some("active_design_view must not be empty")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum UfrxRecord {
    Absent {
        id: String,
    },
    ParsedPrefix(Box<UfrxParsedPrefix>),
    Unsupported {
        id: String,
        directory_id: u32,
        schema: u16,
        section_versions: Vec<u16>,
        tail_len: u64,
        tail_sha256: Sha256Digest,
        detail: String,
    },
    Malformed {
        id: String,
        directory_id: u32,
        detail: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UfrxParsedPrefix {
    pub(crate) id: String,
    pub(crate) directory_id: u32,
    pub(crate) schema: u16,
    pub(crate) section_versions: Vec<u16>,
    pub(crate) original_file_name: String,
    pub(crate) caption: String,
    pub(crate) representation: Option<UfrxRepresentationRecord>,
    pub(crate) legacy_active_design_view: Option<String>,
    pub(crate) model_states: Vec<UfrxModelStateRecord>,
    pub(crate) levels_of_detail: Vec<UfrxLevelOfDetailRecord>,
    pub(crate) external_references: Vec<ExternalReferenceRecord>,
    pub(crate) embedded_references: Vec<EmbeddedReferenceRecord>,
    pub(crate) occurrences: Vec<UfrxOccurrenceRecord>,
    /// Entries of the occurrence table from the record on that ended its read.
    pub(crate) unread_occurrence_count: Option<std::num::NonZeroU64>,
    pub(crate) tail_len: u64,
    pub(crate) tail_sha256: Sha256Digest,
}

/// One entry of the design-view list that a `UFRxDoc` assembly header stores.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct UfrxDesignView {
    pub(crate) name: String,
    pub(crate) kind: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "UfrxRepresentationRecordWire")]
pub(crate) struct UfrxRepresentationRecord {
    prefix: u16,
    pub(crate) design_views: Option<Vec<UfrxDesignView>>,
    secondary_active_lod_state: [u16; 2],
    pub(crate) active_design_view: NonBlankString,
    active_design_view_state: [u16; 2],
}

impl Serialize for UfrxRepresentationRecord {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut fields = serializer.serialize_struct("UfrxRepresentationRecordWire", 5)?;
        fields.serialize_field("prefix", &self.prefix)?;
        fields.serialize_field("design_views", &self.design_views)?;
        fields.serialize_field(
            "secondary_active_lod_state",
            &self.secondary_active_lod_state,
        )?;
        fields.serialize_field("active_design_view", self.active_design_view.as_str())?;
        fields.serialize_field("active_design_view_state", &self.active_design_view_state)?;
        fields.end()
    }
}

#[derive(Deserialize)]
pub(crate) struct UfrxRepresentationRecordWire {
    pub(crate) prefix: u16,
    pub(crate) design_views: Option<Vec<UfrxDesignView>>,
    pub(crate) secondary_active_lod_state: [u16; 2],
    pub(crate) active_design_view: String,
    pub(crate) active_design_view_state: [u16; 2],
}

impl TryFrom<UfrxRepresentationRecordWire> for UfrxRepresentationRecord {
    type Error = String;
    fn try_from(wire: UfrxRepresentationRecordWire) -> Result<Self, Self::Error> {
        if let Some(issue) =
            representation_issue(wire.design_views.as_deref(), &wire.active_design_view)
        {
            return Err(issue.into());
        }
        Ok(Self {
            prefix: wire.prefix,
            design_views: wire.design_views,
            secondary_active_lod_state: wire.secondary_active_lod_state,
            active_design_view: NonBlankString::new(wire.active_design_view)
                .ok_or("active_design_view must not be empty")?,
            active_design_view_state: wire.active_design_view_state,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "UfrxModelStateRecordWire")]
pub(crate) struct UfrxModelStateRecord {
    id: String,
    pub(crate) ordinal: u32,
    prefix: u8,
    name: NonBlankString,
    state: [u16; 2],
    prefix_count: u32,
    parameters: Vec<UfrxModelStateParameterRecord>,
    occurrence_patterns: Vec<UfrxOccurrencePatternRecord>,
    suffix_len: u64,
    suffix_sha256: Sha256Digest,
}

impl UfrxModelStateRecord {
    pub(crate) fn occurrence_patterns(&self) -> &[UfrxOccurrencePatternRecord] {
        &self.occurrence_patterns
    }
}

impl Serialize for UfrxModelStateRecord {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let stores_patterns = !self.occurrence_patterns.is_empty();
        let field_count = 9_usize
            .checked_add(usize::from(stores_patterns))
            .ok_or_else(|| serde::ser::Error::custom("model state field count overflow"))?;
        let mut fields = serializer.serialize_struct("UfrxModelStateRecordWire", field_count)?;
        fields.serialize_field("id", &self.id)?;
        fields.serialize_field("ordinal", &self.ordinal)?;
        fields.serialize_field("prefix", &self.prefix)?;
        fields.serialize_field("name", self.name.as_str())?;
        fields.serialize_field("state", &self.state)?;
        fields.serialize_field("prefix_count", &self.prefix_count)?;
        fields.serialize_field("parameters", &self.parameters)?;
        if stores_patterns {
            fields.serialize_field("occurrence_patterns", &self.occurrence_patterns)?;
        }
        fields.serialize_field("suffix_len", &self.suffix_len)?;
        fields.serialize_field("suffix_sha256", &self.suffix_sha256)?;
        fields.end()
    }
}

#[derive(Deserialize)]
pub(crate) struct UfrxModelStateRecordWire {
    pub(crate) id: String,
    pub(crate) ordinal: u32,
    pub(crate) prefix: u8,
    pub(crate) name: String,
    pub(crate) state: [u16; 2],
    pub(crate) prefix_count: u32,
    pub(crate) parameters: Vec<UfrxModelStateParameterRecord>,
    #[serde(default)]
    pub(crate) occurrence_patterns: Vec<UfrxOccurrencePatternRecord>,
    pub(crate) suffix_len: u64,
    pub(crate) suffix_sha256: String,
}

impl TryFrom<UfrxModelStateRecordWire> for UfrxModelStateRecord {
    type Error = String;
    fn try_from(wire: UfrxModelStateRecordWire) -> Result<Self, Self::Error> {
        if let Some(issue) =
            model_state_issue(wire.suffix_len, &wire.occurrence_patterns, &wire.name)
        {
            return Err(issue.into());
        }
        Ok(Self {
            id: wire.id,
            ordinal: wire.ordinal,
            prefix: wire.prefix,
            name: NonBlankString::new(wire.name).ok_or("name must not be empty")?,
            state: wire.state,
            prefix_count: wire.prefix_count,
            parameters: wire.parameters,
            occurrence_patterns: wire.occurrence_patterns,
            suffix_len: wire.suffix_len,
            suffix_sha256: Sha256Digest::try_from(wire.suffix_sha256)
                .map_err(|error| format!("suffix_sha256: {error}"))?,
        })
    }
}

/// An occurrence pattern of an assembly's model state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct UfrxOccurrencePatternRecord {
    pub(crate) number: u32,
    pub(crate) extents: [u32; 2],
    pub(crate) sources: Vec<UfrxOccurrencePatternSourceRecord>,
}

impl UfrxOccurrencePatternRecord {
    /// Whether the pattern has a source, each source has one copy at each grid
    /// position other than (0, 0), and no occurrence is named twice.
    fn fills_its_grid(&self) -> bool {
        let [first, second] = self.extents;
        let Some(positions) = u64::from(first).checked_mul(u64::from(second)) else {
            return false;
        };
        let mut named = HashSet::new();
        !self.sources.is_empty()
            && self
                .sources
                .iter()
                .flat_map(UfrxOccurrencePatternSourceRecord::occurrence_ids)
                .all(|id| named.insert(id))
            && self.sources.iter().all(|source| {
                let mut taken = HashSet::from([[0, 0]]);
                source.copies.iter().all(|copy| {
                    let [row, column] = copy.position;
                    row < first && column < second && taken.insert(copy.position)
                }) && u64::try_from(taken.len()).is_ok_and(|taken| taken == positions)
            })
    }
}

/// How the occurrence patterns of the model states agree with the rest of the
/// document.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OccurrencePatternAgreement {
    pub(crate) patterns: usize,
    /// The different ids that the occurrence table does not have once. A record
    /// that stands for a document is no occurrence.
    pub(crate) unlinked_ids: usize,
    /// The patterns that do not fill their grid.
    pub(crate) unmatched_grids: usize,
    /// The patterns with a source and copies that instantiate more than one
    /// external reference.
    pub(crate) unlike_prototypes: usize,
    /// The copies with a state word other than the known one.
    pub(crate) other_states: usize,
}

impl OccurrencePatternAgreement {
    pub(crate) fn new(
        states: &[UfrxModelStateRecord],
        occurrences: &[UfrxOccurrenceRecord],
        references: &[ExternalReferenceRecord],
    ) -> Self {
        let resolve = occurrence_resolver(references);
        let table = cadmpeg_core::decode::unique_index(
            occurrences
                .iter()
                .filter(|occurrence| {
                    !occurrence.is_document_entry() && !occurrence.stands_for_a_document()
                })
                .map(|occurrence| (occurrence.occurrence_id, occurrence)),
        );
        let occurrence = |id: u32| table.get(&id).copied().flatten();
        let mut unlinked = HashSet::new();
        let mut agreement = Self::default();
        for pattern in states
            .iter()
            .flat_map(UfrxModelStateRecord::occurrence_patterns)
        {
            if let Some(next) = agreement.patterns.checked_add(1) {
                agreement.patterns = next;
            }
            if let Some(next) = agreement
                .unmatched_grids
                .checked_add(usize::from(!pattern.fills_its_grid()))
            {
                agreement.unmatched_grids = next;
            }
            let mut alike = true;
            for source in &pattern.sources {
                unlinked.extend(
                    source
                        .occurrence_ids()
                        .filter(|&id| occurrence(id).is_none()),
                );
                let mut prototypes = source
                    .occurrence_ids()
                    .filter_map(|id| resolve(occurrence(id)?))
                    .map(ExternalReferenceRecord::ordinal);
                let first = prototypes.next();
                alike &= prototypes.all(|other| Some(other) == first);
                let other = source
                    .copies
                    .iter()
                    .filter(|copy| copy.state != UfrxOccurrencePatternCopyRecord::KNOWN_STATE)
                    .count();
                if let Some(next) = agreement.other_states.checked_add(other) {
                    agreement.other_states = next;
                }
            }
            if let Some(next) = agreement.unlike_prototypes.checked_add(usize::from(!alike)) {
                agreement.unlike_prototypes = next;
            }
        }
        agreement.unlinked_ids = unlinked.len();
        agreement
    }
}

/// An occurrence that a pattern repeats.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct UfrxOccurrencePatternSourceRecord {
    pub(crate) occurrence_id: u32,
    pub(crate) copies: Vec<UfrxOccurrencePatternCopyRecord>,
}

impl UfrxOccurrencePatternSourceRecord {
    /// The occurrence ids of the source and of its copies.
    fn occurrence_ids(&self) -> impl Iterator<Item = u32> + '_ {
        let copies = self.copies.iter().map(|copy| copy.occurrence_id);
        std::iter::once(self.occurrence_id).chain(copies)
    }
}

/// An occurrence that a pattern makes of a source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct UfrxOccurrencePatternCopyRecord {
    pub(crate) state: u32,
    pub(crate) position: [u32; 2],
    pub(crate) occurrence_id: u32,
}

impl UfrxOccurrencePatternCopyRecord {
    /// The state word that known copies store.
    const KNOWN_STATE: u32 = 1;
}

/// A pre-schema-15 level-of-detail record, kept inline in its `UFRx` record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct UfrxLevelOfDetailRecord {
    pub(crate) prefix: u8,
    pub(crate) name: String,
    pub(crate) state: [u16; 2],
    pub(crate) members: Vec<UfrxLevelOfDetailMemberRecord>,
}

/// One level-of-detail member. Kind 2 members carry the nested state and
/// the subassembly level-of-detail name; kind 1 members carry neither.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct UfrxLevelOfDetailMemberRecord {
    pub(crate) occurrence: String,
    pub(crate) kind: u8,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_nested_state"
    )]
    pub(crate) nested_state: Option<[u16; 2]>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_nested_level_of_detail"
    )]
    pub(crate) nested_level_of_detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct UfrxModelStateParameterRecord {
    pub(crate) name: String,
    pub(crate) tag: u8,
    pub(crate) kind: u16,
    pub(crate) state: u16,
    pub(crate) value: String,
    pub(crate) trailer: u16,
}

/// The name and the identifier that end an occurrence record of kind 1. Such a
/// record stands for a document and not for a component: for the document that
/// stores the table, or for the factory of its family.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UfrxOccurrenceDocumentRecord {
    pub(crate) name: String,
    pub(crate) id: NativeBytes<[u8; 16]>,
}

/// Why `name` cannot be the name in the record of a document. The record of a
/// factory, which has a reference id, stores the name of the family member.
pub(crate) fn document_name_issue(reference_id: u32, name: &str) -> Option<&'static str> {
    if name.chars().any(char::is_control) {
        Some("the document name of an occurrence record has a control character")
    } else if reference_id != 0 && name.is_empty() {
        Some("the member name of a factory occurrence record is empty")
    } else {
        None
    }
}

#[derive(Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
enum UfrxRecordWire {
    Absent {
        id: String,
    },
    ParsedPrefix {
        id: String,
        directory_id: u32,
        schema: u16,
        section_versions: Vec<u16>,
        original_file_name: String,
        caption: String,
        representation: Option<UfrxRepresentationRecord>,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_legacy_active_design_view"
        )]
        legacy_active_design_view: Option<String>,
        model_state_count: u64,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        levels_of_detail: Vec<UfrxLevelOfDetailRecord>,
        reference_count: u64,
        embedded_reference_count: u64,
        occurrence_count: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unread_occurrence_count: Option<std::num::NonZeroU64>,
        tail_len: u64,
        tail_sha256: Sha256Digest,
    },
    Unsupported {
        id: String,
        directory_id: u32,
        schema: u16,
        section_versions: Vec<u16>,
        tail_len: u64,
        tail_sha256: Sha256Digest,
        detail: String,
    },
    Malformed {
        id: String,
        directory_id: u32,
        detail: String,
    },
}

impl UfrxRecordWire {
    fn into_record(
        self,
        model_states: Vec<UfrxModelStateRecord>,
        external_references: Vec<ExternalReferenceRecord>,
        embedded_references: Vec<EmbeddedReferenceRecord>,
        occurrences: Vec<UfrxOccurrenceRecord>,
    ) -> Result<UfrxRecord, String> {
        let count_ok = |expected, actual: usize, name| {
            if expected == cadmpeg_core::decode::u64_from_index(actual) {
                Ok(())
            } else {
                Err(format!("UFRx {name} does not match its arena"))
            }
        };
        let (mc, rc, ec, oc) = match &self {
            Self::ParsedPrefix {
                model_state_count,
                reference_count,
                embedded_reference_count,
                occurrence_count,
                ..
            } => (
                *model_state_count,
                *reference_count,
                *embedded_reference_count,
                *occurrence_count,
            ),
            Self::Absent { .. } | Self::Unsupported { .. } | Self::Malformed { .. } => (0, 0, 0, 0),
        };
        count_ok(mc, model_states.len(), "model_state_count")?;
        count_ok(rc, external_references.len(), "reference_count")?;
        count_ok(ec, embedded_references.len(), "embedded_reference_count")?;
        count_ok(oc, occurrences.len(), "occurrence_count")?;
        if let Self::ParsedPrefix {
            unread_occurrence_count: Some(unread),
            ..
        } = &self
        {
            let entries = oc.checked_add(unread.get());
            let limit = cadmpeg_core::decode::u64_from_index(MAX_OCCURRENCES);
            if entries.is_none_or(|entries| entries > limit) {
                return Err("UFRx unread_occurrence_count exceeds the table limit".into());
            }
        }
        Ok(match self {
            Self::Absent { id } => UfrxRecord::Absent { id },
            Self::ParsedPrefix {
                id,
                directory_id,
                schema,
                section_versions,
                original_file_name,
                caption,
                representation,
                legacy_active_design_view,
                levels_of_detail,
                unread_occurrence_count,
                tail_len,
                tail_sha256,
                ..
            } => UfrxRecord::ParsedPrefix(Box::new(UfrxParsedPrefix {
                id,
                directory_id,
                schema,
                section_versions,
                original_file_name,
                caption,
                representation,
                legacy_active_design_view,
                model_states,
                levels_of_detail,
                external_references,
                embedded_references,
                occurrences,
                unread_occurrence_count,
                tail_len,
                tail_sha256,
            })),
            Self::Unsupported {
                id,
                directory_id,
                schema,
                section_versions,
                tail_len,
                tail_sha256,
                detail,
            } => UfrxRecord::Unsupported {
                id,
                directory_id,
                schema,
                section_versions,
                tail_len,
                tail_sha256,
                detail,
            },
            Self::Malformed {
                id,
                directory_id,
                detail,
            } => UfrxRecord::Malformed {
                id,
                directory_id,
                detail,
            },
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "ExternalReferenceRecordWire")]
pub(crate) struct ExternalReferenceRecord {
    id: String,
    ordinal: u32,
    identity: ExternalReferenceIdentity,
    library_id: i32,
    library_name: String,
    display_name: String,
    state_groups: Vec<[u16; 3]>,
    pub(crate) state: [u16; 2],
    database_id: Identifier16,
    pub(crate) reference_id: u32,
    pub(crate) occurrence_count: u32,
    version: u32,
    flags: u32,
    /// The family-table row of a reference entry that names a family member.
    member_row: Option<String>,
    /// The u32 trailer that follows the family-table row of a member entry.
    member_value: Option<u32>,
}

impl Serialize for ExternalReferenceRecord {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (path, document_id) = match &self.identity {
            ExternalReferenceIdentity::Path { path, document_id } => (
                path.as_str(),
                document_id.as_ref().map(NonzeroDocumentId::as_str),
            ),
            ExternalReferenceIdentity::DocumentId(document_id) => ("", Some(document_id.as_str())),
        };
        let mut fields = serializer.serialize_struct(
            "ExternalReferenceRecordWire",
            if document_id.is_some() { 14 } else { 13 },
        )?;
        fields.serialize_field("id", &self.id)?;
        fields.serialize_field("ordinal", &self.ordinal)?;
        fields.serialize_field("path", path)?;
        fields.serialize_field("library_id", &self.library_id)?;
        fields.serialize_field("library_name", &self.library_name)?;
        fields.serialize_field("display_name", &self.display_name)?;
        fields.serialize_field("state_groups", &self.state_groups)?;
        fields.serialize_field("state", &self.state)?;
        if let Some(document_id) = document_id {
            fields.serialize_field("document_id", document_id)?;
        }
        fields.serialize_field("database_id", self.database_id.as_str())?;
        fields.serialize_field("reference_id", &self.reference_id)?;
        fields.serialize_field("occurrence_count", &self.occurrence_count)?;
        fields.serialize_field("version", &self.version)?;
        fields.serialize_field("flags", &self.flags)?;
        if let Some(member_row) = &self.member_row {
            fields.serialize_field("member_row", member_row)?;
        }
        if let Some(member_value) = &self.member_value {
            fields.serialize_field("member_value", member_value)?;
        }
        fields.end()
    }
}

#[derive(Deserialize)]
pub(crate) struct ExternalReferenceRecordWire {
    pub(crate) id: String,
    pub(crate) ordinal: u32,
    pub(crate) path: String,
    pub(crate) library_id: i32,
    pub(crate) library_name: String,
    pub(crate) display_name: String,
    pub(crate) state_groups: Vec<[u16; 3]>,
    pub(crate) state: [u16; 2],
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_document_id"
    )]
    pub(crate) document_id: Option<String>,
    pub(crate) database_id: String,
    pub(crate) reference_id: u32,
    pub(crate) occurrence_count: u32,
    pub(crate) version: u32,
    pub(crate) flags: u32,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_member_row"
    )]
    pub(crate) member_row: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_member_value"
    )]
    pub(crate) member_value: Option<u32>,
}

impl TryFrom<ExternalReferenceRecordWire> for ExternalReferenceRecord {
    type Error = String;
    fn try_from(wire: ExternalReferenceRecordWire) -> Result<Self, Self::Error> {
        let suffix = wire
            .id
            .strip_prefix("inventor:ufrx:external-reference#")
            .ok_or_else(|| "external reference id has an invalid namespace".to_owned())?;
        if suffix.is_empty()
            || !suffix.bytes().all(|byte| byte.is_ascii_digit())
            || (suffix.len() > 1 && suffix.starts_with('0'))
            || suffix.parse::<u32>().ok() != Some(wire.ordinal)
        {
            return Err("external reference id disagrees with ordinal".to_owned());
        }
        let database_id = Identifier16::try_new(wire.database_id)
            .map_err(|error| format!("database_id: {error}"))?;
        let document_id = wire
            .document_id
            .map(Identifier16::try_new)
            .transpose()
            .map_err(|error| format!("document_id: {error}"))?
            .filter(|value| !value.as_str().bytes().all(|byte| byte == b'0'))
            .map(NonzeroDocumentId::try_new)
            .transpose()?;
        if let Some(issue) = external_reference_issue(&wire.path, document_id.is_some()) {
            return Err(issue.into());
        }
        Ok(Self {
            id: wire.id,
            ordinal: wire.ordinal,
            identity: match NonBlankString::new(wire.path) {
                Some(path) => ExternalReferenceIdentity::Path { path, document_id },
                None => ExternalReferenceIdentity::DocumentId(
                    document_id.ok_or("path or a nonzero document_id is required")?,
                ),
            },
            library_id: wire.library_id,
            library_name: wire.library_name,
            display_name: wire.display_name,
            state_groups: wire.state_groups,
            state: wire.state,
            database_id,
            reference_id: wire.reference_id,
            occurrence_count: wire.occurrence_count,
            version: wire.version,
            flags: wire.flags,
            member_row: wire.member_row.filter(|row| !row.is_empty()),
            member_value: wire.member_value,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ExternalReferenceIdentity {
    Path {
        path: NonBlankString,
        document_id: Option<NonzeroDocumentId>,
    },
    DocumentId(NonzeroDocumentId),
}

impl ExternalReferenceRecord {
    pub(crate) fn id(&self) -> &String {
        &self.id
    }

    pub(crate) fn path(&self) -> &str {
        match &self.identity {
            ExternalReferenceIdentity::Path { path, .. } => path.as_str(),
            ExternalReferenceIdentity::DocumentId(_) => "",
        }
    }

    pub(crate) fn display_name(&self) -> &str {
        &self.display_name
    }

    pub(crate) fn ordinal(&self) -> u32 {
        self.ordinal
    }

    /// State bit `0x2000`, whose role is unknown. The document can list an
    /// occurrence of a reference that sets it without an `AmDc` record and
    /// without a placement.
    fn sets_state_2000(&self) -> bool {
        self.state[0] & 0x2000 != 0
    }

    /// Flag bit `0x10`, which a reference sets when member references name it.
    fn has_factory_flag(&self) -> bool {
        self.flags & 0x10 != 0
    }

    #[cfg(test)]
    pub(crate) fn set_member(&mut self, factory: u32) {
        self.member_row = Some("part-02".into());
        self.member_value = Some(factory);
    }

    fn document_id(&self) -> Option<&str> {
        match &self.identity {
            ExternalReferenceIdentity::Path { document_id, .. } => {
                document_id.as_ref().map(NonzeroDocumentId::as_str)
            }
            ExternalReferenceIdentity::DocumentId(document_id) => Some(document_id.as_str()),
        }
    }

    pub(crate) fn document(&self) -> cadmpeg_ir::ExternalDocument {
        use cadmpeg_ir::ExternalDocument;
        match &self.identity {
            ExternalReferenceIdentity::Path { path, .. } => ExternalDocument {
                path: Some(path.clone()),
                document_id: self
                    .document_id()
                    .and_then(cadmpeg_core::text::NonBlankString::new),
                ..ExternalDocument::default()
            },
            ExternalReferenceIdentity::DocumentId(document_id) => ExternalDocument {
                document_id: Some(document_id.0 .0.clone()),
                ..ExternalDocument::default()
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "EmbeddedReferenceRecordWire")]
pub(crate) struct EmbeddedReferenceRecord {
    id: String,
    pub(crate) ordinal: u32,
    value_0: u32,
    filetime: u64,
    value_1: u32,
    extended_value: Option<u32>,
    value_2: u32,
    path: String,
    library_id: i32,
    library_name: String,
    state: u16,
    display_name: String,
    state_values: NativeBytes<[u8; 8]>,
    record_len: NonZeroU64,
    record_sha256: Sha256Digest,
}

#[derive(Deserialize)]
pub(crate) struct EmbeddedReferenceRecordWire {
    pub(crate) id: String,
    pub(crate) ordinal: u32,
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
    pub(crate) state_values: NativeBytes<[u8; 8]>,
    pub(crate) record_len: u64,
    pub(crate) record_sha256: String,
}

impl TryFrom<EmbeddedReferenceRecordWire> for EmbeddedReferenceRecord {
    type Error = String;
    fn try_from(wire: EmbeddedReferenceRecordWire) -> Result<Self, Self::Error> {
        if let Some(issue) = embedded_reference_issue(wire.record_len) {
            return Err(issue.into());
        }
        Ok(Self {
            id: wire.id,
            ordinal: wire.ordinal,
            value_0: wire.value_0,
            filetime: wire.filetime,
            value_1: wire.value_1,
            extended_value: wire.extended_value,
            value_2: wire.value_2,
            path: wire.path,
            library_id: wire.library_id,
            library_name: wire.library_name,
            state: wire.state,
            display_name: wire.display_name,
            state_values: (wire.state_values),
            record_len: NonZeroU64::new(wire.record_len).ok_or("record_len must not be zero")?,
            record_sha256: Sha256Digest::try_from(wire.record_sha256)
                .map_err(|error| format!("record_sha256: {error}"))?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "UfrxOccurrenceRecordWire")]
pub(crate) struct UfrxOccurrenceRecord {
    pub(crate) id: String,
    pub(crate) ordinal: u32,
    reference_id: u32,
    pub(crate) occurrence_id: u32,
    pub(crate) occurrence_key: u32,
    header_value: u32,
    pub(crate) title: Option<String>,
    header_padding_words: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) prototype_document_id: Option<NativeBytes<[u8; 16]>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) component_name: Option<String>,
    /// Present in a record of kind 1, absent in one of kind 0.
    #[serde(skip_serializing_if = "Option::is_none")]
    document: Option<UfrxOccurrenceDocumentRecord>,
    record_len: NonZeroU64,
    record_sha256: Sha256Digest,
}

#[derive(Deserialize)]
pub(crate) struct UfrxOccurrenceRecordWire {
    pub(crate) id: String,
    pub(crate) ordinal: u32,
    pub(crate) reference_id: u32,
    pub(crate) occurrence_id: u32,
    pub(crate) occurrence_key: u32,
    pub(crate) header_value: u32,
    pub(crate) title: Option<String>,
    pub(crate) header_padding_words: u8,
    #[serde(default, deserialize_with = "deserialize_prototype_document_id")]
    pub(crate) prototype_document_id: Option<NativeBytes<[u8; 16]>>,
    #[serde(default, deserialize_with = "deserialize_component_name")]
    pub(crate) component_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_document")]
    pub(crate) document: Option<UfrxOccurrenceDocumentRecord>,
    pub(crate) record_len: u64,
    pub(crate) record_sha256: String,
}

impl UfrxOccurrenceRecord {
    pub(crate) fn is_document_entry(&self) -> bool {
        self.reference_id == 0 && self.prototype_document_id.is_none()
    }

    #[cfg(test)]
    pub(crate) fn set_document(&mut self, name: &str) {
        self.document = Some(UfrxOccurrenceDocumentRecord {
            name: name.to_owned(),
            id: [7; 16].into(),
        });
    }

    #[cfg(test)]
    pub(crate) fn document_name(&self) -> Option<&str> {
        self.document
            .as_ref()
            .map(|document| document.name.as_str())
    }

    /// Whether the record stands for a document and not for a component.
    pub(crate) fn stands_for_a_document(&self) -> bool {
        self.document.is_some()
    }
}

#[cfg(test)]
fn resolve_occurrence_reference<'r>(
    occurrence: &UfrxOccurrenceRecord,
    references: &'r [ExternalReferenceRecord],
) -> Option<&'r ExternalReferenceRecord> {
    occurrence_resolver(references)(occurrence)
}

/// The family links between the external references of one document. A member reference stores
/// the `reference_id` of its factory after its family-table row.
pub(crate) struct FamilyMembers {
    /// The number of member references of each factory, by `reference_id`.
    members: HashMap<u32, u64>,
    unlinked: usize,
}

impl FamilyMembers {
    pub(crate) fn of(references: &[ExternalReferenceRecord]) -> Self {
        // Whether exactly one reference has the id and that reference is no member.
        let mut candidates = HashMap::<u32, bool>::new();
        for reference in references {
            candidates
                .entry(reference.reference_id)
                .and_modify(|alone| *alone = false)
                .or_insert(reference.member_value.is_none());
        }
        let is_factory = |id: u32| candidates.get(&id) == Some(&true);
        let mut members = HashMap::<u32, u64>::new();
        for factory in references
            .iter()
            .filter_map(|reference| reference.member_value)
            .filter(|id| is_factory(*id))
        {
            let count: &mut u64 = members.entry(factory).or_default();
            debug_assert!(*count < u64::MAX);
            if let Some(next) = count.checked_add(1_u64) {
                *count = next;
            }
        }
        let unlinked = references
            .iter()
            .filter(|reference| {
                reference.member_value.is_some_and(|id| !is_factory(id))
                    || reference.has_factory_flag() != members.contains_key(&reference.reference_id)
            })
            .count();
        Self { members, unlinked }
    }

    /// The part of the occurrence count of `reference` that its member references make up.
    pub(crate) fn count(&self, reference: &ExternalReferenceRecord) -> u64 {
        self.members
            .get(&reference.reference_id)
            .copied()
            .unwrap_or_default()
    }

    /// The references whose family link does not close: a member whose value names no single
    /// reference that is not a member itself, and a reference whose factory flag does not agree
    /// with the members that name it.
    pub(crate) fn unlinked(&self) -> usize {
        self.unlinked
    }

    /// Whether an occurrence of `reference` can lack an `AmDc` record and a placement: the
    /// reference is the factory of a member, or it sets state bit `0x2000`.
    pub(crate) fn allow_no_record(&self, reference: &ExternalReferenceRecord) -> bool {
        self.count(reference) != 0 || reference.sets_state_2000()
    }
}

pub(crate) fn occurrence_resolver<'r>(
    references: &'r [ExternalReferenceRecord],
) -> impl Fn(&UfrxOccurrenceRecord) -> Option<&'r ExternalReferenceRecord> {
    let ids = cadmpeg_core::decode::unique_index(references.iter().map(|r| (r.reference_id, r)));
    let documents = cadmpeg_core::decode::unique_index(
        references
            .iter()
            .filter_map(|r| Some((r.document_id()?.to_ascii_lowercase(), r))),
    );
    move |occurrence| {
        let document = occurrence
            .prototype_document_id
            .as_ref()
            .map(|id| lower_hex(id.as_ref()));
        let stores_document = |reference: &ExternalReferenceRecord| {
            document.as_ref().is_some_and(|document| {
                reference
                    .document_id()
                    .is_some_and(|id| id.eq_ignore_ascii_case(document))
            })
        };
        if occurrence.reference_id == 0 {
            return *documents.get(document.as_ref()?)?;
        }
        let found = (*ids.get(&occurrence.reference_id)?)?;
        if document.is_some() && !stores_document(found) {
            return None;
        }
        Some(found)
    }
}

impl TryFrom<UfrxOccurrenceRecordWire> for UfrxOccurrenceRecord {
    type Error = String;
    fn try_from(wire: UfrxOccurrenceRecordWire) -> Result<Self, Self::Error> {
        if let Some(issue) = occurrence_issue(wire.header_padding_words, wire.record_len) {
            return Err(issue.into());
        }
        if let Some(issue) = wire
            .document
            .as_ref()
            .and_then(|document| document_name_issue(wire.reference_id, &document.name))
        {
            return Err(issue.into());
        }
        Ok(Self {
            id: wire.id,
            ordinal: wire.ordinal,
            reference_id: wire.reference_id,
            occurrence_id: wire.occurrence_id,
            occurrence_key: wire.occurrence_key,
            header_value: wire.header_value,
            title: wire.title,
            header_padding_words: wire.header_padding_words,
            prototype_document_id: wire.prototype_document_id,
            component_name: wire.component_name,
            document: wire.document,
            record_len: NonZeroU64::new(wire.record_len).ok_or("record_len must not be zero")?,
            record_sha256: Sha256Digest::try_from(wire.record_sha256)
                .map_err(|error| format!("record_sha256: {error}"))?,
        })
    }
}

impl Serialize for UfrxRecord {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let wire = match self {
            Self::Absent { id } => UfrxRecordWire::Absent { id: id.clone() },
            Self::ParsedPrefix(payload) => {
                let payload = payload.as_ref();
                UfrxRecordWire::ParsedPrefix {
                    id: payload.id.clone(),
                    directory_id: payload.directory_id,
                    schema: payload.schema,
                    section_versions: payload.section_versions.clone(),
                    original_file_name: payload.original_file_name.clone(),
                    caption: payload.caption.clone(),
                    representation: payload.representation.clone(),
                    legacy_active_design_view: payload.legacy_active_design_view.clone(),
                    model_state_count: cadmpeg_core::decode::u64_from_index(
                        payload.model_states.len(),
                    ),
                    levels_of_detail: payload.levels_of_detail.clone(),
                    reference_count: cadmpeg_core::decode::u64_from_index(
                        payload.external_references.len(),
                    ),
                    embedded_reference_count: cadmpeg_core::decode::u64_from_index(
                        payload.embedded_references.len(),
                    ),
                    occurrence_count: cadmpeg_core::decode::u64_from_index(
                        payload.occurrences.len(),
                    ),
                    unread_occurrence_count: payload.unread_occurrence_count,
                    tail_len: payload.tail_len,
                    tail_sha256: payload.tail_sha256.clone(),
                }
            }
            Self::Unsupported {
                id,
                directory_id,
                schema,
                section_versions,
                tail_len,
                tail_sha256,
                detail,
            } => UfrxRecordWire::Unsupported {
                id: id.clone(),
                directory_id: *directory_id,
                schema: *schema,
                section_versions: section_versions.clone(),
                tail_len: *tail_len,
                tail_sha256: tail_sha256.clone(),
                detail: detail.clone(),
            },
            Self::Malformed {
                id,
                directory_id,
                detail,
            } => UfrxRecordWire::Malformed {
                id: id.clone(),
                directory_id: *directory_id,
                detail: detail.clone(),
            },
        };
        wire.serialize(serializer)
    }
}
impl UfrxRecord {
    pub(crate) fn active_design_view(&self) -> Option<&str> {
        match self {
            Self::ParsedPrefix(payload) => match &payload.representation {
                Some(representation) => Some(representation.active_design_view.as_str()),
                None => payload.legacy_active_design_view.as_deref(),
            },
            _ => None,
        }
    }
    pub(crate) fn model_states(&self) -> &[UfrxModelStateRecord] {
        match self {
            Self::ParsedPrefix(payload) => &payload.model_states,
            _ => &[],
        }
    }
    pub(crate) fn external_references(&self) -> &[ExternalReferenceRecord] {
        match self {
            Self::ParsedPrefix(payload) => &payload.external_references,
            _ => &[],
        }
    }
    pub(crate) fn embedded_references(&self) -> &[EmbeddedReferenceRecord] {
        match self {
            Self::ParsedPrefix(payload) => &payload.embedded_references,
            _ => &[],
        }
    }
    pub(crate) fn occurrences(&self) -> &[UfrxOccurrenceRecord] {
        match self {
            Self::ParsedPrefix(payload) => &payload.occurrences,
            _ => &[],
        }
    }
    pub(crate) fn unread_occurrence_count(&self) -> u64 {
        match self {
            Self::ParsedPrefix(payload) => payload
                .unread_occurrence_count
                .map_or(0, std::num::NonZeroU64::get),
            _ => 0,
        }
    }
    pub(crate) fn install(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        namespace: &mut NativeNamespace,
    ) -> Result<(), NativeConvertError> {
        namespace.set_arena(
            ctx,
            crate::validate::arena::UFRX,
            std::slice::from_ref(self),
        )?;
        namespace.set_arena(
            ctx,
            crate::validate::arena::UFRX_MODEL_STATES,
            self.model_states(),
        )?;
        namespace.set_arena(
            ctx,
            crate::validate::arena::EXTERNAL_REFERENCES,
            self.external_references(),
        )?;
        namespace.set_arena(
            ctx,
            crate::validate::arena::EMBEDDED_REFERENCES,
            self.embedded_references(),
        )?;
        namespace.set_arena(
            ctx,
            crate::validate::arena::UFRX_OCCURRENCES,
            self.occurrences(),
        )?;
        Ok(())
    }
    pub(crate) fn read(
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        namespace: &NativeNamespace,
    ) -> Result<Self, NativeConvertError> {
        super::read_state_record(
            ctx,
            namespace,
            crate::validate::arena::UFRX,
            "UFRxDoc",
            |wire: UfrxRecordWire| {
                Ok(wire.into_record(
                    namespace
                        .arena_as_for_decode(ctx, crate::validate::arena::UFRX_MODEL_STATES)?,
                    namespace
                        .arena_as_for_decode(ctx, crate::validate::arena::EXTERNAL_REFERENCES)?,
                    namespace
                        .arena_as_for_decode(ctx, crate::validate::arena::EMBEDDED_REFERENCES)?,
                    namespace.arena_as_for_decode(ctx, crate::validate::arena::UFRX_OCCURRENCES)?,
                ))
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        resolve_occurrence_reference, ExternalReferenceRecord, UfrxModelStateRecord,
        UfrxModelStateRecordWire, UfrxOccurrenceRecord, UfrxOccurrenceRecordWire, UfrxParsedPrefix,
        UfrxRecord,
    };
    use cadmpeg_core::serde_erase::json;
    use cadmpeg_ir::hash::digest::Sha256Digest;
    use cadmpeg_ir::native::NativeNamespace;

    fn reference(reference_id: u32, document: u8) -> ExternalReferenceRecord {
        json::from_value(cadmpeg_core::json!({
            "id": format!("inventor:ufrx:external-reference#{reference_id}"),
            "ordinal": reference_id, "path": "part.ipt", "library_id": 0,
            "library_name": "", "display_name": "", "state_groups": [],
            "state": [0, 0], "document_id": format!("{document:02x}").repeat(16),
            "database_id": "0".repeat(32), "reference_id": reference_id,
            "occurrence_count": 1, "version": 0, "flags": 0
        }))
        .expect("valid fixture")
    }

    fn occurrence(reference_id: u32, document: Option<u8>) -> UfrxOccurrenceRecord {
        UfrxOccurrenceRecord::try_from(UfrxOccurrenceRecordWire {
            id: "inventor:ufrx:occurrence#0".into(),
            ordinal: 0,
            reference_id,
            occurrence_id: 1,
            occurrence_key: 1,
            header_value: 1,
            title: None,
            header_padding_words: 0,
            prototype_document_id: document.map(|byte| [byte; 16].into()),
            component_name: None,
            document: None,
            record_len: 1,
            record_sha256: "a".repeat(64),
        })
        .expect("valid fixture")
    }

    #[test]
    fn an_occurrence_joins_the_reference_with_its_reference_id() {
        let references = [reference(1, 0xa1), reference(2, 0xb2)];
        let found = resolve_occurrence_reference(&occurrence(2, Some(0xb2)), &references);
        assert_eq!(found.map(|found| found.reference_id), Some(2));
        let found = resolve_occurrence_reference(&occurrence(2, None), &references);
        assert_eq!(found.map(|found| found.reference_id), Some(2));
        assert!(resolve_occurrence_reference(&occurrence(2, Some(0xa1)), &references).is_none());
        assert!(resolve_occurrence_reference(&occurrence(3, None), &references).is_none());
    }

    #[test]
    fn reference_id_0_without_one_matching_document_is_unresolved() {
        let references = [reference(1, 0xa1), reference(2, 0xa1), reference(3, 0xb2)];
        assert!(resolve_occurrence_reference(&occurrence(0, None), &references).is_none());
        assert!(resolve_occurrence_reference(&occurrence(0, Some(0xc3)), &references).is_none());
        assert!(
            resolve_occurrence_reference(&occurrence(0, Some(0xa1)), &references).is_none(),
            "two references store the document"
        );
    }

    #[test]
    fn external_reference_requires_path_or_nonzero_document_id() {
        let valid = cadmpeg_core::json!({
            "id": "inventor:ufrx:external-reference#0", "ordinal": 0, "path": "part.ipt", "library_id": 0,
            "library_name": "", "display_name": "", "state_groups": [], "state": [0,0],
            "document_id": "0".repeat(32), "database_id": "0".repeat(32), "reference_id": 1,
            "occurrence_count": 0, "version": 0, "flags": 0
        });
        for (path, document_id, accepted) in [
            ("part.ipt", "0000", false),
            ("part.ipt", "", false),
            ("", "0001", false),
            ("part.ipt", "0001", false),
            ("", "0000", false),
            ("", "", false),
            ("", "garbage", false),
            ("part.ipt", "00000000000000000000000000000000", true),
            ("", "00000000000000000000000000000001", true),
            ("part.ipt", "00000000000000000000000000000001", true),
            ("", "00000000000000000000000000000000", false),
        ] {
            let mut wire = valid.clone();
            wire["path"] = cadmpeg_core::json!(path);
            wire["document_id"] = cadmpeg_core::json!(document_id);
            let record = json::from_value::<ExternalReferenceRecord>(wire.clone());
            if accepted {
                if document_id.chars().all(|character| character == '0') {
                    wire.as_object_mut()
                        .expect("external-reference object fixture")
                        .remove("document_id");
                }
                assert_eq!(
                    json::to_value(record.expect("valid native record fixture"))
                        .expect("valid native record fixture"),
                    wire
                );
            } else {
                assert!(record
                    .expect_err("invalid native record fixture")
                    .to_string()
                    .contains("document_id"));
            }
        }
    }

    #[test]
    fn a_model_state_suffix_has_the_length_of_its_occurrence_patterns() {
        use super::{
            UfrxOccurrencePatternCopyRecord, UfrxOccurrencePatternRecord,
            UfrxOccurrencePatternSourceRecord,
        };
        let source = |copies| UfrxOccurrencePatternSourceRecord {
            occurrence_id: 7,
            copies: vec![
                UfrxOccurrencePatternCopyRecord {
                    state: 1,
                    position: [1, 0],
                    occurrence_id: 8,
                };
                copies
            ],
        };
        let pattern = |sources| UfrxOccurrencePatternRecord {
            number: 1,
            extents: [2, 1],
            sources,
        };
        // 11 is the short schema-15 section-version-15 part suffix, 77 has no
        // table, and 81 has an empty table. A pattern adds 16 bytes, a source
        // 8, and a copy 16.
        for (patterns, stored) in [
            (vec![], &[11, 77, 81][..]),
            (vec![pattern(vec![])], &[97]),
            (vec![pattern(vec![source(0)])], &[105]),
            (
                vec![pattern(vec![source(1), source(2)]), pattern(vec![])],
                &[177],
            ),
        ] {
            for len in 0..200 {
                assert_eq!(
                    super::model_state_issue(len, &patterns, "Primary").is_none(),
                    stored.contains(&len),
                    "{len} {patterns:?}"
                );
            }
        }
    }

    #[test]
    fn parsed_state_owns_arenas_and_checks_wire_counts() {
        let record = UfrxRecord::ParsedPrefix(Box::new(UfrxParsedPrefix {
            id: "inventor:ufrx:state#root".into(),
            directory_id: 3,
            schema: 1,
            section_versions: vec![1],
            original_file_name: "part.ipt".into(),
            caption: "part".into(),
            representation: None,
            legacy_active_design_view: None,
            levels_of_detail: vec![],
            model_states: vec![UfrxModelStateRecord::try_from(UfrxModelStateRecordWire {
                id: "inventor:ufrx:model-state#0".into(),
                ordinal: 0,
                prefix: 0,
                name: "Primary".into(),
                state: [0, 0],
                prefix_count: 0,
                parameters: vec![],
                occurrence_patterns: vec![],
                suffix_len: 77,
                suffix_sha256: "0".repeat(64),
            })
            .expect("valid native record fixture")],
            external_references: vec![],
            embedded_references: vec![],
            occurrences: vec![],
            unread_occurrence_count: None,
            tail_len: 0,
            tail_sha256: Sha256Digest::try_from("0".repeat(64)).expect("64 hexadecimal digits"),
        }));
        let mut namespace = NativeNamespace::default();
        record
            .install(&crate::native::test_ctx(), &mut namespace)
            .expect("valid test fixture");
        assert_eq!(
            UfrxRecord::read(&crate::native::test_ctx(), &namespace).expect("valid test fixture"),
            record
        );
        let mut wire = namespace
            .arena_as::<serde_json::Value>("ufrx")
            .expect("valid test fixture");
        assert_eq!(wire[0]["model_state_count"], 1);
        wire[0]["model_state_count"] = cadmpeg_core::json!(0);
        namespace
            .set_arena(&crate::native::test_ctx(), "ufrx", &wire)
            .expect("valid test fixture");
        assert!(UfrxRecord::read(&crate::native::test_ctx(), &namespace)
            .expect_err("invalid test fixture")
            .to_string()
            .contains("model_state_count"));
        wire[0]["model_state_count"] = cadmpeg_core::json!(1);
        for (unread, reads) in [(1_000_000, true), (1_000_001, false), (u64::MAX, false)] {
            wire[0]["unread_occurrence_count"] = cadmpeg_core::json!(unread);
            namespace
                .set_arena(&crate::native::test_ctx(), "ufrx", &wire)
                .expect("valid test fixture");
            match UfrxRecord::read(&crate::native::test_ctx(), &namespace) {
                Ok(record) => assert!(reads && record.unread_occurrence_count() == unread),
                Err(error) => assert!(
                    !reads && error.to_string().contains("exceeds the table limit"),
                    "{unread}: {error}"
                ),
            }
        }
        let absent = UfrxRecord::Absent {
            id: "inventor:ufrx:state#root".into(),
        };
        namespace
            .set_arena(&crate::native::test_ctx(), "ufrx", &[absent])
            .expect("valid test fixture");
        assert!(UfrxRecord::read(&crate::native::test_ctx(), &namespace).is_err());

        let bad_absent = cadmpeg_core::json!({
            "id": "inventor:ufrx:state#root",
            "state": "absent",
            "legacy_active_design_view": "Master",
            "model_state_count": 0,
            "reference_count": 0,
            "embedded_reference_count": 0,
            "occurrence_count": 0,
            "tail_len": 0,
        });
        namespace
            .set_arena(&crate::native::test_ctx(), "ufrx", &[bad_absent])
            .expect("valid test fixture");
        assert!(
            UfrxRecord::read(&crate::native::test_ctx(), &namespace).is_err(),
            "absent UFRx record carrying legacy_active_design_view must fail"
        );
    }
}

cadmpeg_core::named_optional_field!(deserialize_document_id, String, "document_id");
cadmpeg_core::named_optional_field!(
    deserialize_legacy_active_design_view,
    String,
    "legacy_active_design_view"
);
cadmpeg_core::named_optional_field!(deserialize_member_row, String, "member_row");
cadmpeg_core::named_optional_field!(deserialize_member_value, u32, "member_value");
cadmpeg_core::named_optional_field!(deserialize_nested_state, [u16; 2], "nested_state");
cadmpeg_core::named_optional_field!(
    deserialize_nested_level_of_detail,
    String,
    "nested_level_of_detail"
);
cadmpeg_core::named_optional_field!(
    deserialize_prototype_document_id,
    NativeBytes<[u8; 16]>,
    "prototype_document_id"
);
cadmpeg_core::named_optional_field!(deserialize_component_name, String, "component_name");
cadmpeg_core::named_optional_field!(
    deserialize_document,
    UfrxOccurrenceDocumentRecord,
    "document"
);
