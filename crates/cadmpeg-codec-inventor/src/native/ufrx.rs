// SPDX-License-Identifier: Apache-2.0
//! `UFRx` document states and their owned child records.

use cadmpeg_ir::native::bytes::NativeBytes;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::hash::digest::Sha256Digest;

use cadmpeg_ir::native::{NativeConvertError, NativeNamespace};
use serde::{de::Error as _, ser::SerializeStruct, Deserialize, Serialize};
use std::num::NonZeroU64;

fn is_blank(value: &str) -> bool {
    value.chars().all(char::is_whitespace)
}

pub(crate) fn model_state_issue(suffix_len: u64, name: &str) -> Option<&'static str> {
    if !matches!(suffix_len, 77 | 81) {
        Some("suffix_len must be 77 or 81")
    } else if is_blank(name) {
        Some("name must not be empty")
    } else {
        None
    }
}

pub(crate) fn external_reference_issue(path: &str, has_document_id: bool) -> Option<&'static str> {
    (is_blank(path) && !has_document_id).then_some("path or a nonzero document_id is required")
}

/// Hexadecimal text for exactly sixteen identifier bytes.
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

/// Nonzero document identity for an external reference with no path.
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
    /// The active design-view name of a schema that stores no design-view
    /// list beside it.
    pub(crate) legacy_active_design_view: Option<String>,
    pub(crate) model_states: Vec<UfrxModelStateRecord>,
    pub(crate) levels_of_detail: Vec<UfrxLevelOfDetailRecord>,
    pub(crate) external_references: Vec<ExternalReferenceRecord>,
    pub(crate) embedded_references: Vec<EmbeddedReferenceRecord>,
    pub(crate) occurrences: Vec<UfrxOccurrenceRecord>,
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
    suffix_len: u64,
    suffix_sha256: Sha256Digest,
}

impl Serialize for UfrxModelStateRecord {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut fields = serializer.serialize_struct("UfrxModelStateRecordWire", 9)?;
        fields.serialize_field("id", &self.id)?;
        fields.serialize_field("ordinal", &self.ordinal)?;
        fields.serialize_field("prefix", &self.prefix)?;
        fields.serialize_field("name", self.name.as_str())?;
        fields.serialize_field("state", &self.state)?;
        fields.serialize_field("prefix_count", &self.prefix_count)?;
        fields.serialize_field("parameters", &self.parameters)?;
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
    pub(crate) suffix_len: u64,
    pub(crate) suffix_sha256: String,
}

impl TryFrom<UfrxModelStateRecordWire> for UfrxModelStateRecord {
    type Error = String;
    fn try_from(wire: UfrxModelStateRecordWire) -> Result<Self, Self::Error> {
        if let Some(issue) = model_state_issue(wire.suffix_len, &wire.name) {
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
            suffix_len: wire.suffix_len,
            suffix_sha256: Sha256Digest::try_from(wire.suffix_sha256)
                .map_err(|error| format!("suffix_sha256: {error}"))?,
        })
    }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum UfrxRecordState {
    Absent,
    ParsedPrefix,
    Unsupported,
    Malformed,
}

#[derive(Deserialize)]
struct UfrxRecordWire {
    id: String,
    state: UfrxRecordState,
    directory_id: Option<u32>,
    schema: Option<u16>,
    section_versions: Vec<u16>,
    original_file_name: Option<String>,
    caption: Option<String>,
    representation: Option<UfrxRepresentationRecord>,
    #[serde(default, deserialize_with = "deserialize_legacy_active_design_view")]
    legacy_active_design_view: Option<String>,
    model_state_count: u64,
    #[serde(default)]
    levels_of_detail: Vec<UfrxLevelOfDetailRecord>,
    reference_count: u64,
    embedded_reference_count: u64,
    occurrence_count: u64,
    tail_len: u64,
    tail_sha256: Option<String>,
    detail: Option<String>,
}

#[derive(Serialize)]
struct UfrxRecordView<'a> {
    id: &'a str,
    state: UfrxRecordState,
    directory_id: Option<u32>,
    schema: Option<u16>,
    section_versions: &'a [u16],
    original_file_name: Option<&'a str>,
    caption: Option<&'a str>,
    representation: Option<&'a UfrxRepresentationRecord>,
    #[serde(skip_serializing_if = "Option::is_none")]
    legacy_active_design_view: Option<&'a str>,
    model_state_count: u64,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    levels_of_detail: &'a [UfrxLevelOfDetailRecord],
    reference_count: u64,
    embedded_reference_count: u64,
    occurrence_count: u64,
    tail_len: u64,
    tail_sha256: Option<&'a Sha256Digest>,
    detail: Option<&'a str>,
}

impl<'a> TryFrom<&'a UfrxRecord> for UfrxRecordView<'a> {
    type Error = std::num::TryFromIntError;

    fn try_from(value: &'a UfrxRecord) -> Result<Self, Self::Error> {
        Ok(match value {
            UfrxRecord::Absent { id } => Self {
                id,
                state: UfrxRecordState::Absent,
                directory_id: None,
                schema: None,
                section_versions: &[],
                original_file_name: None,
                caption: None,
                representation: None,
                legacy_active_design_view: None,
                model_state_count: 0,
                levels_of_detail: &[],
                reference_count: 0,
                embedded_reference_count: 0,
                occurrence_count: 0,
                tail_len: 0,
                tail_sha256: None,
                detail: None,
            },
            UfrxRecord::ParsedPrefix(payload) => {
                let UfrxParsedPrefix {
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
                    tail_len,
                    tail_sha256,
                } = payload.as_ref();
                Self {
                    id,
                    state: UfrxRecordState::ParsedPrefix,
                    directory_id: Some(*directory_id),
                    schema: Some(*schema),
                    section_versions,
                    original_file_name: Some(original_file_name),
                    caption: Some(caption),
                    representation: representation.as_ref(),
                    legacy_active_design_view: legacy_active_design_view.as_deref(),
                    model_state_count: cadmpeg_core::decode::u64_from_index(model_states.len()),
                    levels_of_detail,
                    reference_count: cadmpeg_core::decode::u64_from_index(
                        external_references.len(),
                    ),
                    embedded_reference_count: cadmpeg_core::decode::u64_from_index(
                        embedded_references.len(),
                    ),
                    occurrence_count: cadmpeg_core::decode::u64_from_index(occurrences.len()),
                    tail_len: *tail_len,
                    tail_sha256: Some(tail_sha256),
                    detail: None,
                }
            }
            UfrxRecord::Unsupported {
                id,
                directory_id,
                schema,
                section_versions,
                tail_len,
                tail_sha256,
                detail,
            } => Self {
                id,
                state: UfrxRecordState::Unsupported,
                directory_id: Some(*directory_id),
                schema: Some(*schema),
                section_versions,
                original_file_name: None,
                caption: None,
                representation: None,
                legacy_active_design_view: None,
                model_state_count: 0,
                levels_of_detail: &[],
                reference_count: 0,
                embedded_reference_count: 0,
                occurrence_count: 0,
                tail_len: *tail_len,
                tail_sha256: Some(tail_sha256),
                detail: Some(detail),
            },
            UfrxRecord::Malformed {
                id,
                directory_id,
                detail,
            } => Self {
                id,
                state: UfrxRecordState::Malformed,
                directory_id: Some(*directory_id),
                schema: None,
                section_versions: &[],
                original_file_name: None,
                caption: None,
                representation: None,
                legacy_active_design_view: None,
                model_state_count: 0,
                levels_of_detail: &[],
                reference_count: 0,
                embedded_reference_count: 0,
                occurrence_count: 0,
                tail_len: 0,
                tail_sha256: None,
                detail: Some(detail),
            },
        })
    }
}

impl UfrxRecordWire {
    fn into_record(
        self,
        model_states: Vec<UfrxModelStateRecord>,
        external_references: Vec<ExternalReferenceRecord>,
        embedded_references: Vec<EmbeddedReferenceRecord>,
        occurrences: Vec<UfrxOccurrenceRecord>,
    ) -> Result<UfrxRecord, String> {
        let wire = self;
        if wire.model_state_count != cadmpeg_core::decode::u64_from_index(model_states.len()) {
            return Err("UFRx model_state_count does not match its arena".into());
        }
        if wire.reference_count != cadmpeg_core::decode::u64_from_index(external_references.len()) {
            return Err("UFRx reference_count does not match its arena".into());
        }
        if wire.embedded_reference_count
            != cadmpeg_core::decode::u64_from_index(embedded_references.len())
        {
            return Err("UFRx embedded_reference_count does not match its arena".into());
        }
        if wire.occurrence_count != cadmpeg_core::decode::u64_from_index(occurrences.len()) {
            return Err("UFRx occurrence_count does not match its arena".into());
        }
        let has_children = !model_states.is_empty()
            || !wire.levels_of_detail.is_empty()
            || !external_references.is_empty()
            || !embedded_references.is_empty()
            || !occurrences.is_empty();
        let has_parsed_fields = wire.original_file_name.is_some()
            || wire.caption.is_some()
            || wire.representation.is_some()
            || has_children;
        let has_tail = wire.tail_len != 0 || wire.tail_sha256.is_some();
        let invalid = match wire.state {
            UfrxRecordState::Absent => {
                wire.directory_id.is_some()
                    || wire.schema.is_some()
                    || !wire.section_versions.is_empty()
                    || has_parsed_fields
                    || has_tail
                    || wire.detail.is_some()
            }
            UfrxRecordState::Malformed => {
                wire.schema.is_some()
                    || !wire.section_versions.is_empty()
                    || has_parsed_fields
                    || has_tail
            }
            UfrxRecordState::Unsupported => has_parsed_fields,
            UfrxRecordState::ParsedPrefix => wire.detail.is_some(),
        };
        if invalid {
            return Err("UFRx state carries incompatible fields".into());
        }
        match wire.state {
            UfrxRecordState::Absent => Ok(UfrxRecord::Absent { id: wire.id }),
            UfrxRecordState::ParsedPrefix => {
                Ok(UfrxRecord::ParsedPrefix(Box::new(UfrxParsedPrefix {
                    id: wire.id,
                    directory_id: wire
                        .directory_id
                        .ok_or_else(|| "parsed UFRxDoc requires directory_id".to_owned())?,
                    schema: wire
                        .schema
                        .ok_or_else(|| "parsed UFRxDoc requires schema".to_owned())?,
                    section_versions: wire.section_versions,
                    original_file_name: wire
                        .original_file_name
                        .ok_or_else(|| "parsed UFRxDoc requires original_file_name".to_owned())?,
                    caption: wire
                        .caption
                        .ok_or_else(|| "parsed UFRxDoc requires caption".to_owned())?,
                    representation: wire.representation,
                    legacy_active_design_view: wire.legacy_active_design_view,
                    model_states,
                    levels_of_detail: wire.levels_of_detail,
                    external_references,
                    embedded_references,
                    occurrences,
                    tail_len: wire.tail_len,
                    tail_sha256: Sha256Digest::try_from(
                        wire.tail_sha256
                            .ok_or_else(|| "parsed UFRxDoc requires tail_sha256".to_owned())?,
                    )
                    .map_err(|detail| format!("tail_sha256: {detail}"))?,
                })))
            }
            UfrxRecordState::Unsupported => Ok(UfrxRecord::Unsupported {
                id: wire.id,
                directory_id: wire
                    .directory_id
                    .ok_or_else(|| "unsupported UFRxDoc requires directory_id".to_owned())?,
                schema: wire
                    .schema
                    .ok_or_else(|| "unsupported UFRxDoc requires schema".to_owned())?,
                section_versions: wire.section_versions,
                tail_len: wire.tail_len,
                tail_sha256: Sha256Digest::try_from(
                    wire.tail_sha256
                        .ok_or_else(|| "unsupported UFRxDoc requires tail_sha256".to_owned())?,
                )
                .map_err(|detail| format!("tail_sha256: {detail}"))?,
                detail: wire
                    .detail
                    .ok_or_else(|| "unsupported UFRxDoc requires detail".to_owned())?,
            }),
            UfrxRecordState::Malformed => Ok(UfrxRecord::Malformed {
                id: wire.id,
                directory_id: wire
                    .directory_id
                    .ok_or_else(|| "malformed UFRxDoc requires directory_id".to_owned())?,
                detail: wire
                    .detail
                    .ok_or_else(|| "malformed UFRxDoc requires detail".to_owned())?,
            }),
        }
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

    pub(crate) fn ordinal(&self) -> u32 {
        self.ordinal
    }

    fn document_id(&self) -> Option<&str> {
        match &self.identity {
            ExternalReferenceIdentity::Path { document_id, .. } => {
                document_id.as_ref().map(NonzeroDocumentId::as_str)
            }
            ExternalReferenceIdentity::DocumentId(document_id) => Some(document_id.as_str()),
        }
    }

    /// Every identity the reference records for its document.
    pub(crate) fn document(&self) -> cadmpeg_ir::products::ExternalDocument {
        use cadmpeg_ir::products::ExternalDocument;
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

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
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

impl Serialize for EmbeddedReferenceRecord {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut fields = serializer.serialize_struct("EmbeddedReferenceRecordWire", 15)?;
        fields.serialize_field("id", &self.id)?;
        fields.serialize_field("ordinal", &self.ordinal)?;
        fields.serialize_field("value_0", &self.value_0)?;
        fields.serialize_field("filetime", &self.filetime)?;
        fields.serialize_field("value_1", &self.value_1)?;
        fields.serialize_field("extended_value", &self.extended_value)?;
        fields.serialize_field("value_2", &self.value_2)?;
        fields.serialize_field("path", &self.path)?;
        fields.serialize_field("library_id", &self.library_id)?;
        fields.serialize_field("library_name", &self.library_name)?;
        fields.serialize_field("state", &self.state)?;
        fields.serialize_field("display_name", &self.display_name)?;
        fields.serialize_field("state_values", &self.state_values)?;
        fields.serialize_field("record_len", &self.record_len.get())?;
        fields.serialize_field("record_sha256", &self.record_sha256)?;
        fields.end()
    }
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

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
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
    pub(crate) header_name: Option<String>,
    pub(crate) prototype_document_id: Option<NativeBytes<[u8; 16]>>,
    pub(crate) component_name: Option<String>,
    record_len: NonZeroU64,
    record_sha256: Sha256Digest,
}

impl Serialize for UfrxOccurrenceRecord {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut fields = serializer.serialize_struct("UfrxOccurrenceRecordWire", 13)?;
        fields.serialize_field("id", &self.id)?;
        fields.serialize_field("ordinal", &self.ordinal)?;
        fields.serialize_field("reference_id", &self.reference_id)?;
        fields.serialize_field("occurrence_id", &self.occurrence_id)?;
        fields.serialize_field("occurrence_key", &self.occurrence_key)?;
        fields.serialize_field("header_value", &self.header_value)?;
        fields.serialize_field("title", &self.title)?;
        fields.serialize_field("header_padding_words", &self.header_padding_words)?;
        match &self.header_name {
            Some(name) => fields.serialize_field("header_name", name)?,
            None => fields.skip_field("header_name")?,
        }
        match &self.prototype_document_id {
            Some(id) => fields.serialize_field("prototype_document_id", id)?,
            None => fields.skip_field("prototype_document_id")?,
        }
        match &self.component_name {
            Some(name) => fields.serialize_field("component_name", name)?,
            None => fields.skip_field("component_name")?,
        }
        fields.serialize_field("record_len", &self.record_len.get())?;
        fields.serialize_field("record_sha256", &self.record_sha256)?;
        fields.end()
    }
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
    #[serde(default, deserialize_with = "deserialize_header_name")]
    pub(crate) header_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_prototype_document_id")]
    pub(crate) prototype_document_id: Option<NativeBytes<[u8; 16]>>,
    #[serde(default, deserialize_with = "deserialize_component_name")]
    pub(crate) component_name: Option<String>,
    pub(crate) record_len: u64,
    pub(crate) record_sha256: String,
}

impl UfrxOccurrenceRecord {
    /// The entry that stands for the document that stores the table: its
    /// `reference_id` is 0 and it stores no prototype document identifier.
    pub(crate) fn is_document_entry(&self) -> bool {
        self.reference_id == 0 && self.prototype_document_id.is_none()
    }
}

/// Resolves the external reference that an occurrence instantiates.
///
/// The occurrence's `reference_id` selects the external reference with the
/// same `reference_id`. An occurrence with `reference_id` 0 selects the
/// external reference that stores its prototype document identifier. When the
/// occurrence stores a prototype document identifier, the selected reference
/// must store the same identifier. Anything other than exactly one such
/// reference is unresolved.
#[cfg(test)]
fn resolve_occurrence_reference<'r>(
    occurrence: &UfrxOccurrenceRecord,
    references: &'r [ExternalReferenceRecord],
) -> Option<&'r ExternalReferenceRecord> {
    occurrence_resolver(references)(occurrence)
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
            .map(|id| hex_id(id));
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

fn hex_id(id: &[u8; 16]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(32);
    for byte in id {
        text.push(char::from(DIGITS[usize::from(byte >> 4)]));
        text.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    text
}

impl TryFrom<UfrxOccurrenceRecordWire> for UfrxOccurrenceRecord {
    type Error = String;
    fn try_from(wire: UfrxOccurrenceRecordWire) -> Result<Self, Self::Error> {
        if let Some(issue) = occurrence_issue(wire.header_padding_words, wire.record_len) {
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
            header_name: wire.header_name,
            prototype_document_id: wire.prototype_document_id,
            component_name: wire.component_name,
            record_len: NonZeroU64::new(wire.record_len).ok_or("record_len must not be zero")?,
            record_sha256: Sha256Digest::try_from(wire.record_sha256)
                .map_err(|error| format!("record_sha256: {error}"))?,
        })
    }
}

impl Serialize for UfrxRecord {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        UfrxRecordView::try_from(self)
            .map_err(serde::ser::Error::custom)?
            .serialize(serializer)
    }
}
impl UfrxRecord {
    /// The active design-view name: the schema-15 list entry that the header
    /// names, or the name that a schema without a design-view list stores.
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
    pub(crate) fn install(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        namespace: &mut NativeNamespace,
    ) -> Result<(), NativeConvertError> {
        namespace.set_arena(ctx, "ufrx", std::slice::from_ref(self))?;
        namespace.set_arena(ctx, "ufrx_model_states", self.model_states())?;
        namespace.set_arena(ctx, "external_references", self.external_references())?;
        namespace.set_arena(ctx, "embedded_references", self.embedded_references())?;
        namespace.set_arena(ctx, "ufrx_occurrences", self.occurrences())?;
        Ok(())
    }
    pub(crate) fn read(
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        namespace: &NativeNamespace,
    ) -> Result<Self, NativeConvertError> {
        let [wire] =
            <[_; 1]>::try_from(namespace.arena_as_for_decode::<UfrxRecordWire>(ctx, "ufrx")?)
                .map_err(|records: Vec<_>| {
                    serde_json::Error::custom(format!(
                        "Inventor native data has {} UFRxDoc state records",
                        records.len()
                    ))
                })?;
        wire.into_record(
            namespace.arena_as_for_decode(ctx, "ufrx_model_states")?,
            namespace.arena_as_for_decode(ctx, "external_references")?,
            namespace.arena_as_for_decode(ctx, "embedded_references")?,
            namespace.arena_as_for_decode(ctx, "ufrx_occurrences")?,
        )
        .map_err(|detail| serde_json::Error::custom(detail).into())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        embedded_reference_issue, external_reference_issue, model_state_issue, occurrence_issue,
        representation_issue, resolve_occurrence_reference, EmbeddedReferenceRecord,
        ExternalReferenceRecord, UfrxDesignView, UfrxModelStateRecord, UfrxModelStateRecordWire,
        UfrxOccurrenceRecord, UfrxOccurrenceRecordWire, UfrxParsedPrefix, UfrxRecord,
        UfrxRepresentationRecord,
    };
    use cadmpeg_core::serde_erase::json;
    use cadmpeg_ir::hash::digest::Sha256Digest;
    use cadmpeg_ir::native::NativeNamespace;
    use cadmpeg_test_support::native_serialization::assert_native_limit;
    use cadmpeg_test_support::refusal::{refusal, states_the_key};

    #[test]
    fn ufrx_representation_streams_once_with_retained_limit() {
        #[derive(serde::Serialize)]
        struct Row<'a> {
            id: &'static str,
            representation: &'a UfrxRepresentationRecord,
        }

        let representation = cadmpeg_core::json!({
            "prefix": 0, "design_views": [{"name": "Master", "kind": "LOD"}],
            "secondary_active_lod_state": [0, 0],
            "active_design_view": "Primary", "active_design_view_state": [0, 0]
        });
        let admitted: UfrxRepresentationRecord =
            json::from_value(representation.clone()).expect("valid fixture");
        let record = Row {
            id: "inventor:ufrx:representation#0",
            representation: &admitted,
        };
        assert_native_limit(
            &record,
            cadmpeg_core::json!({"id": record.id, "representation": representation}),
        );
    }

    #[test]
    fn ufrx_model_state_streams_once_with_retained_limit() {
        let expected = cadmpeg_core::json!({
            "id": "inventor:ufrx:model-state#0", "ordinal": 0, "prefix": 0,
            "name": "Primary", "state": [0, 0], "prefix_count": 0,
            "parameters": [], "suffix_len": 77, "suffix_sha256": "a".repeat(64)
        });
        let record: UfrxModelStateRecord =
            json::from_value(expected.clone()).expect("valid fixture");
        assert_native_limit(&record, expected);
    }

    #[test]
    fn ufrx_external_reference_streams_once_with_retained_limit() {
        let expected = cadmpeg_core::json!({
            "id": "inventor:ufrx:external-reference#0", "ordinal": 0,
            "path": "part.ipt", "library_id": 0, "library_name": "",
            "display_name": "", "state_groups": [], "state": [0, 0],
            "database_id": "0".repeat(32), "reference_id": 1, "occurrence_count": 0,
            "version": 0, "flags": 0
        });
        let record: ExternalReferenceRecord =
            json::from_value(expected.clone()).expect("valid fixture");
        assert_native_limit(&record, expected);
    }

    #[test]
    fn ufrx_embedded_reference_streams_once_with_retained_limit() {
        let expected = cadmpeg_core::json!({
            "id": "inventor:ufrx:embedded-reference#0", "ordinal": 0,
            "value_0": 0, "filetime": 0, "value_1": 0, "extended_value": null,
            "value_2": 0, "path": "", "library_id": 0,
            "library_name": "", "state": 0, "display_name": "",
            "state_values": "0000000000000000", "record_len": 1,
            "record_sha256": "a".repeat(64)
        });
        let record: EmbeddedReferenceRecord =
            json::from_value(expected.clone()).expect("valid fixture");
        assert_native_limit(&record, expected);
    }

    #[test]
    fn ufrx_occurrence_streams_once_with_retained_limit() {
        let expected = cadmpeg_core::json!({
            "id": "inventor:ufrx:occurrence#0", "ordinal": 0,
            "reference_id": 0, "occurrence_id": 1,
            "occurrence_key": 1, "header_value": 0, "title": null,
            "header_padding_words": 8, "record_len": 1,
            "record_sha256": "a".repeat(64)
        });
        let record: UfrxOccurrenceRecord =
            json::from_value(expected.clone()).expect("valid fixture");
        assert_native_limit(&record, expected);
    }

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
            header_name: None,
            prototype_document_id: document.map(|byte| [byte; 16].into()),
            component_name: None,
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
    fn reference_id_0_joins_the_reference_with_the_prototype_document_id() {
        let references = [reference(1, 0xa1), reference(2, 0xb2)];
        let found = resolve_occurrence_reference(&occurrence(0, Some(0xb2)), &references);
        assert_eq!(found.map(|found| found.reference_id), Some(2));
    }

    #[test]
    fn the_document_entry_has_reference_id_0_and_no_document_identifier() {
        assert!(occurrence(0, None).is_document_entry());
        assert!(!occurrence(0, Some(0xa1)).is_document_entry());
        assert!(!occurrence(1, None).is_document_entry());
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
    fn ufrx_state_streams_once_with_retained_limit() {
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
            model_states: vec![],
            external_references: vec![],
            embedded_references: vec![],
            occurrences: vec![],
            tail_len: 0,
            tail_sha256: Sha256Digest::try_from("0".repeat(64)).expect("valid fixture"),
        }));
        let expected = json::to_value(&record).expect("valid fixture");
        assert_native_limit(&record, expected);
    }

    #[test]
    fn ufrx_conversion_issues_preserve_wire_refusal_order() {
        assert_eq!(
            model_state_issue(76, " "),
            Some("suffix_len must be 77 or 81")
        );
        assert_eq!(model_state_issue(77, " "), Some("name must not be empty"));
        assert_eq!(
            embedded_reference_issue(0),
            Some("record_len must not be zero")
        );
        assert_eq!(
            occurrence_issue(9, 0),
            Some("header_padding_words must not exceed 8")
        );
        assert_eq!(occurrence_issue(8, 0), Some("record_len must not be zero"));
        let view = |name: &str, kind: &str| UfrxDesignView {
            name: name.into(),
            kind: kind.into(),
        };
        assert_eq!(
            representation_issue(Some(&[view(" ", "k")]), "a"),
            Some("design view name must not be empty")
        );
        assert_eq!(
            representation_issue(Some(&[view("name", " ")]), "a"),
            Some("design view kind must not be empty")
        );
        assert_eq!(
            representation_issue(None, " "),
            Some("active_design_view must not be empty")
        );
        assert_eq!(representation_issue(Some(&[view("n", "k")]), "a"), None);
        assert_eq!(
            external_reference_issue(" ", false),
            Some("path or a nonzero document_id is required")
        );
        assert_eq!(external_reference_issue(" ", true), None);
    }

    #[test]
    fn external_reference_database_identity_and_ordinal_are_checked() {
        let valid = cadmpeg_core::json!({
            "id": "inventor:ufrx:external-reference#0", "ordinal": 0,
            "path": "part.ipt", "library_id": 0, "library_name": "", "display_name": "",
            "state_groups": [], "state": [0, 0], "database_id": "0".repeat(32),
            "reference_id": 1, "occurrence_count": 0, "version": 0, "flags": 0
        });
        let record: ExternalReferenceRecord =
            json::from_value(valid.clone()).expect("zero database ID is valid");
        assert_eq!(json::to_value(record).expect("record"), valid);
        for database_id in ["", "not-hex", "0001", "g0000000000000000000000000000000"] {
            let mut wire = valid.clone();
            wire["database_id"] = cadmpeg_core::json!(database_id);
            assert!(json::from_value::<ExternalReferenceRecord>(wire).is_err());
        }
        for id in [
            "",
            "inventor:ufrx:external-reference#7",
            "inventor:ufrx:external-reference#00",
            "inventor:ufrx:external-reference#+0",
        ] {
            let mut wire = valid.clone();
            wire["id"] = cadmpeg_core::json!(id);
            assert!(json::from_value::<ExternalReferenceRecord>(wire).is_err());
        }
        let mut wrong_ordinal = valid;
        wrong_ordinal["ordinal"] = cadmpeg_core::json!(7);
        assert!(json::from_value::<ExternalReferenceRecord>(wrong_ordinal).is_err());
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
    fn reference_framing_admission_rejects_invalid_wire_values() {
        let occurrence = cadmpeg_core::json!({
            "id": "occurrence", "ordinal": 0, "reference_id": 0,
            "occurrence_id": 1, "occurrence_key": 1, "header_value": 0,
            "title": null, "header_padding_words": 8, "record_len": 1,
            "record_sha256": "a".repeat(64)
        });
        let embedded = cadmpeg_core::json!({
            "id": "embedded", "ordinal": 0, "value_0": 0, "filetime": 0,
            "value_1": 0, "extended_value": null, "value_2": 0, "path": "",
            "library_id": 0, "library_name": "", "state": 0, "display_name": "",
            "state_values": "0000000000000000", "record_len": 1,
            "record_sha256": "a".repeat(64)
        });
        let admitted: UfrxOccurrenceRecord =
            json::from_value(occurrence.clone()).expect("valid native record fixture");
        assert_eq!(
            json::to_value(admitted).expect("valid native record fixture"),
            occurrence
        );
        let admitted: EmbeddedReferenceRecord =
            json::from_value(embedded.clone()).expect("valid native record fixture");
        assert_eq!(
            json::to_value(admitted).expect("valid native record fixture"),
            embedded
        );
        for (field, value) in [
            ("record_len", cadmpeg_core::json!(0)),
            ("record_sha256", cadmpeg_core::json!("a".repeat(63))),
            ("record_sha256", cadmpeg_core::json!("g".repeat(64))),
            ("record_sha256", cadmpeg_core::json!("A".repeat(64))),
        ] {
            let mut wire = occurrence.clone();
            wire[field] = value.clone();
            assert!(json::from_value::<UfrxOccurrenceRecord>(wire)
                .expect_err("invalid native record fixture")
                .to_string()
                .contains(field));
            let mut wire = embedded.clone();
            wire[field] = value;
            assert!(json::from_value::<EmbeddedReferenceRecord>(wire)
                .expect_err("invalid native record fixture")
                .to_string()
                .contains(field));
        }
        let mut wire = occurrence;
        wire["header_padding_words"] = cadmpeg_core::json!(9);
        assert!(json::from_value::<UfrxOccurrenceRecord>(wire)
            .expect_err("invalid native record fixture")
            .to_string()
            .contains("header_padding_words"));
    }

    #[test]
    fn representation_admission_rejects_empty_names() {
        let valid = cadmpeg_core::json!({
            "prefix": 0, "design_views": [{"name": "Master", "kind": "LOD"}],
            "secondary_active_lod_state": [0, 0],
            "active_design_view": "Primary", "active_design_view_state": [0, 0]
        });
        let record: UfrxRepresentationRecord =
            json::from_value(valid.clone()).expect("valid native record fixture");
        assert_eq!(
            json::to_value(record).expect("valid native record fixture"),
            valid
        );
        let mut wire = valid.clone();
        wire["active_design_view"] = cadmpeg_core::json!("");
        assert!(json::from_value::<UfrxRepresentationRecord>(wire)
            .expect_err("invalid native record fixture")
            .to_string()
            .contains("active_design_view"));
        for field in ["name", "kind"] {
            let mut wire = valid.clone();
            wire["design_views"][0][field] = cadmpeg_core::json!("");
            assert!(json::from_value::<UfrxRepresentationRecord>(wire)
                .expect_err("invalid native record fixture")
                .to_string()
                .contains(field));
        }
        let mut wire = valid;
        wire["design_views"] = serde_json::Value::Null;
        assert!(json::from_value::<UfrxRepresentationRecord>(wire).is_ok());
    }

    #[test]
    fn model_state_admission_rejects_invalid_framing() {
        let valid = cadmpeg_core::json!({
            "id": "state", "ordinal": 0, "prefix": 0, "name": "Primary",
            "state": [0, 0], "prefix_count": 0, "parameters": [],
            "suffix_len": 77, "suffix_sha256": "a".repeat(64)
        });
        let record: UfrxModelStateRecord =
            json::from_value(valid.clone()).expect("valid native record fixture");
        assert_eq!(
            json::to_value(record).expect("valid native record fixture"),
            valid
        );
        for (field, value) in [
            ("name", cadmpeg_core::json!("")),
            ("suffix_len", cadmpeg_core::json!(76)),
            ("suffix_len", cadmpeg_core::json!(78)),
            ("suffix_sha256", cadmpeg_core::json!("a".repeat(63))),
            ("suffix_sha256", cadmpeg_core::json!("g".repeat(64))),
        ] {
            let mut wire = valid.clone();
            wire[field] = value;
            assert!(
                json::from_value::<UfrxModelStateRecord>(wire).is_err(),
                "{field}"
            );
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
                suffix_len: 77,
                suffix_sha256: "0".repeat(64),
            })
            .expect("valid native record fixture")],
            external_references: vec![],
            embedded_references: vec![],
            occurrences: vec![],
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
        let absent = UfrxRecord::Absent {
            id: "inventor:ufrx:state#root".into(),
        };
        namespace
            .set_arena(&crate::native::test_ctx(), "ufrx", &[absent])
            .expect("valid test fixture");
        assert!(UfrxRecord::read(&crate::native::test_ctx(), &namespace).is_err());
    }

    #[test]
    fn nonparsed_states_reject_incompatible_fields() {
        for record in [
            UfrxRecord::Absent {
                id: "inventor:ufrx:state#root".into(),
            },
            UfrxRecord::Malformed {
                id: "inventor:ufrx:state#root".into(),
                directory_id: 3,
                detail: "truncated".into(),
            },
            UfrxRecord::Unsupported {
                id: "inventor:ufrx:state#root".into(),
                directory_id: 3,
                schema: 1,
                section_versions: vec![1],
                tail_len: 0,
                tail_sha256: Sha256Digest::try_from("0".repeat(64)).expect("64 hexadecimal digits"),
                detail: "schema".into(),
            },
        ] {
            let mut namespace = NativeNamespace::default();
            record
                .install(&crate::native::test_ctx(), &mut namespace)
                .expect("valid test fixture");
            assert_eq!(
                UfrxRecord::read(&crate::native::test_ctx(), &namespace)
                    .expect("valid test fixture"),
                record
            );
            let mut wire = namespace
                .arena_as::<serde_json::Value>("ufrx")
                .expect("valid test fixture");
            wire[0]["caption"] = cadmpeg_core::json!("orphan");
            namespace
                .set_arena(&crate::native::test_ctx(), "ufrx", &wire)
                .expect("valid test fixture");
            assert!(UfrxRecord::read(&crate::native::test_ctx(), &namespace).is_err());
        }
    }

    /// A top-level optional key on a UFRX record names itself in its refusal.
    #[test]
    fn a_top_level_ufrx_key_names_itself_in_its_refusal() {
        states_the_key(
            "document_id",
            &refusal::<super::ExternalReferenceRecordWire>("document_id"),
        );
    }
}

// Each optional key below names itself in whatever it refuses.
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
cadmpeg_core::named_optional_field!(deserialize_header_name, String, "header_name");
