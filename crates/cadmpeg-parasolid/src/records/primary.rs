// SPDX-License-Identifier: Apache-2.0
//! The node sequence of a partition or plain stream.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{
    base, node_type, positive, read_definition, AssumedFieldLists, AssumedSchema, BaseVersion,
    BorrowedField, DataType, SchemaBase, SchemaField, SchemaPlan,
};
use crate::xmt::NonNullXmt;
use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use std::collections::BTreeMap;
use std::ops::Range;
use std::rc::Rc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PrimaryEnd {
    Terminated {
        terminator: Range<usize>,
        suffix: Range<usize>,
    },
    Stopped {
        offset: usize,
        reason: StopReason,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StopReason {
    MissingTerminator,
    InvalidKind,
    InvalidDefinition,
    InvalidIdentity,
    IncompleteField,
    UnsupportedScalar,
}

/// One framed node: its effective field list, identity, and field byte ranges.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrimaryRecord {
    definition: Rc<SchemaPlan>,
    xmt: NonNullXmt,
    range: Range<usize>,
    identity_at: usize,
    variable_length: Option<u32>,
    fields: Vec<Range<usize>>,
}

/// The framed node sequence of one partition or plain stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrimaryRecords<'a> {
    source: &'a [u8],
    version: BaseVersion,
    header: Header,
    schemas: BTreeMap<u16, Rc<SchemaPlan>>,
    records: Vec<PrimaryRecord>,
    end: PrimaryEnd,
    terminator_required: bool,
    assumed: Option<AssumedSchema>,
    user_fields: u32,
    nonzero_user_fields: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Header {
    pub(super) version: BaseVersion,
    pub(super) maximum: u16,
    pub(super) embedded: bool,
    pub(super) assumed: Option<AssumedSchema>,
    pub(super) user_fields: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Sequence {
    Transmit,
    Mesh,
}

pub(super) enum HeaderRead {
    Framed(Header, usize),
    UnestablishedBase {
        base: u32,
        body_offset: usize,
        embedded: bool,
    },
    Assumed(Header, usize),
    NotPrimary,
}

/// The node framing one header read produces.
///
/// `PrimaryRecords::read_source` distinguishes a payload that is not a
/// primary stream from a stream whose schema base has no established field
/// lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrimaryRead<'a> {
    /// The header names an established base and the nodes are framed.
    Framed(PrimaryRecords<'a>),
    /// The header names a numeric base without established field lists.
    UnestablishedBase {
        /// Base schema number from the schema token.
        base: u32,
        /// Byte offset of the first body byte.
        body_offset: usize,
        /// Whether the stream declares embedded schema edits.
        embedded: bool,
    },
    /// The payload is not a primary stream this reading admits.
    NotPrimary,
}

impl<'a> PrimaryRead<'a> {
    fn into_framed(self) -> Option<PrimaryRecords<'a>> {
        match self {
            Self::Framed(records) => Some(records),
            Self::UnestablishedBase { .. } | Self::NotPrimary => None,
        }
    }
}

/// What a framed [`PrimaryRecords`] read did not carry over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrimaryReadLosses {
    /// Declared 4-byte user-field words skipped after each node, when at least
    /// one skipped byte was nonzero.
    pub nonzero_user_fields: Option<u32>,
    /// Byte offset where framing stopped before the terminator.
    pub stop_offset: Option<usize>,
    /// Count of complete framed nodes retained before a stop.
    pub framed_nodes: usize,
}

impl PrimaryReadLosses {
    /// Whether any user-field words were nonzero or framing stopped early.
    #[must_use]
    pub const fn any(&self) -> bool {
        self.nonzero_user_fields.is_some() || self.stop_offset.is_some()
    }

    /// Formats the nonzero user-field trailer warning clause.
    #[must_use]
    pub fn user_field_clause(words: u32) -> String {
        format!(
            "Parasolid user-field trailer ({words} word(s) per node) contains nonzero bytes not transferred"
        )
    }

    /// Formats the partial-stop warning clause without `Option::Debug`.
    #[must_use]
    pub fn stop_clause(&self) -> String {
        match self.stop_offset {
            Some(offset) => format!(
                "Parasolid transmit stopped at byte {offset} before its terminator; keeping {} complete node(s)",
                self.framed_nodes
            ),
            None => format!(
                "Parasolid transmit stopped before its terminator; keeping {} complete node(s)",
                self.framed_nodes
            ),
        }
    }
}

/// A neutral-binary primary stream rewritten without its per-node user-field
/// trailer words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StrippedUserFields {
    /// Rewritten stream bytes with header `user_fields` set to `0`.
    pub bytes: Vec<u8>,
    /// Number of 4-byte user-field words removed after each node.
    pub user_field_words: u32,
    /// Whether any removed user-field byte was nonzero.
    pub any_nonzero: bool,
}

/// Remove fixed per-node user-field trailer words from a neutral-binary primary
/// stream so downstream readers that require zero user fields can decode it.
///
/// Returns `Ok(None)` when the stream already declares zero user fields, lacks
/// an established primary header, or stops before any complete node frames.
/// Complete nodes before an early stop are kept in the returned stream.
pub fn strip_user_fields(stream: &[u8]) -> Result<Option<StrippedUserFields>, CodecError> {
    use crate::stream::{read, DescriptionKind, TransmitForm};
    let Some(parsed) = read(stream, TransmitForm::Transmit) else {
        return Ok(None);
    };
    let Some(user_fields) = parsed.user_fields.filter(|&uf| uf != 0) else {
        return Ok(None);
    };
    if !matches!(
        crate::stream::description_kind(parsed.description),
        DescriptionKind::Partition | DescriptionKind::Plain | DescriptionKind::Unresolved
    ) {
        return Ok(None);
    }
    let Some(schema) = parsed.schema else {
        return Ok(None);
    };
    let Some(trailer_len) = usize::try_from(user_fields)
        .ok()
        .and_then(|words| words.checked_mul(4))
        .filter(|&len| len <= stream.len())
    else {
        return Ok(None);
    };
    let (header, body_offset) = match schema_header(
        schema.value(),
        parsed.embedded,
        parsed.maximum,
        parsed.body_offset(),
        user_fields,
    ) {
        HeaderRead::Framed(header, offset) | HeaderRead::Assumed(header, offset) => {
            (header, offset)
        }
        HeaderRead::UnestablishedBase { .. } | HeaderRead::NotPrimary => return Ok(None),
    };
    let Some(uf_offset) = body_offset.checked_sub(4) else {
        return Ok(None);
    };
    let mut view = View::over_retained(stream);
    let Some(()) = view.seek(body_offset) else {
        return Ok(None);
    };
    let mut schemas = BTreeMap::<u16, Rc<SchemaPlan>>::new();
    let mut out = Vec::with_capacity(stream.len());
    let Some(prefix) = stream.get(..uf_offset) else {
        return Ok(None);
    };
    out.extend_from_slice(prefix);
    out.extend_from_slice(&0_u32.to_be_bytes());
    let mut any_nonzero = false;

    let mut saw_record = false;

    loop {
        let start = view.position();
        match step(&mut view, header, &mut schemas)? {
            Step::Record(record) => {
                let Some(node_bytes) = stream.get(record.range) else {
                    return Ok(saw_record.then_some(StrippedUserFields {
                        bytes: out,
                        user_field_words: user_fields,
                        any_nonzero,
                    }));
                };
                out.extend_from_slice(node_bytes);
                saw_record = true;
                let Some(trailer) = view.take(trailer_len) else {
                    return Ok(Some(StrippedUserFields {
                        bytes: out,
                        user_field_words: user_fields,
                        any_nonzero,
                    }));
                };
                any_nonzero |= trailer.iter().any(|&byte| byte != 0);
            }
            Step::Terminator => {
                let Some(rest) = stream.get(start..) else {
                    return Ok(saw_record.then_some(StrippedUserFields {
                        bytes: out,
                        user_field_words: user_fields,
                        any_nonzero,
                    }));
                };
                out.extend_from_slice(rest);
                return Ok(Some(StrippedUserFields {
                    bytes: out,
                    user_field_words: user_fields,
                    any_nonzero,
                }));
            }
            Step::Stop(_) => {
                return Ok(saw_record.then_some(StrippedUserFields {
                    bytes: out,
                    user_field_words: user_fields,
                    any_nonzero,
                }));
            }
        }
    }
}

pub(super) fn header(stream: &[u8], sequence: Sequence) -> HeaderRead {
    use crate::stream::DescriptionKind;
    let Some(parsed) = crate::stream::read(stream, crate::stream::TransmitForm::Transmit) else {
        return HeaderRead::NotPrimary;
    };
    let admitted = match crate::stream::description_kind(parsed.description) {
        DescriptionKind::Partition | DescriptionKind::Plain | DescriptionKind::Unresolved => {
            sequence == Sequence::Transmit
        }
        DescriptionKind::Mesh => sequence == Sequence::Mesh,
        DescriptionKind::Deltas => false,
    };
    if !admitted {
        return HeaderRead::NotPrimary;
    }
    let Some(user_fields) = parsed.user_fields else {
        return HeaderRead::NotPrimary;
    };
    let Some(schema) = parsed.schema else {
        return HeaderRead::NotPrimary;
    };
    schema_header(
        schema.value(),
        parsed.embedded,
        parsed.maximum,
        parsed.body_offset(),
        user_fields,
    )
}

fn schema_header(
    token: &str,
    embedded: bool,
    maximum: Option<u16>,
    offset: usize,
    user_fields: u32,
) -> HeaderRead {
    match SchemaBase::parse(token) {
        None => HeaderRead::NotPrimary,
        Some(SchemaBase::Unestablished { base }) => {
            match AssumedFieldLists::for_schema(base).filter(|_| !embedded) {
                Some(lists) => HeaderRead::Assumed(
                    Header {
                        version: lists.base(),
                        maximum: base::assumed_maximum(lists),
                        embedded: false,
                        assumed: Some(AssumedSchema {
                            schema: base,
                            lists,
                        }),
                        user_fields,
                    },
                    offset,
                ),
                None => HeaderRead::UnestablishedBase {
                    base,
                    body_offset: offset,
                    embedded,
                },
            }
        }
        // The transmit form reads the basis its callers declare. Base 11000 is
        // the embedded carrier form's base and is read only through
        // [`PrimaryRecords::read_carrier`].
        Some(SchemaBase::Known(BaseVersion::V11000)) => HeaderRead::NotPrimary,
        Some(SchemaBase::Known(version)) => {
            let maximum = maximum.unwrap_or_else(|| base::maximum(version));
            HeaderRead::Framed(
                Header {
                    version,
                    maximum,
                    embedded,
                    assumed: None,
                    user_fields,
                },
                offset,
            )
        }
    }
}

impl PrimaryRecord {
    #[must_use]
    pub(crate) fn range(&self) -> Range<usize> {
        self.range.clone()
    }
}

const ROLE_PRESERVING_CLASS_EDITS: [(u16, &str, u16, u16); 1] = [(12, "owner", 101, 1040)];

fn keeps_pointer_role(kind: u16, actual: &SchemaField, base: &BorrowedField<'_>) -> bool {
    actual.pointer_class == base.pointer_class
        || ROLE_PRESERVING_CLASS_EDITS.contains(&(
            kind,
            base.name,
            base.pointer_class,
            actual.pointer_class,
        ))
}

fn has_base_layout(version: BaseVersion, record: &PrimaryRecord) -> bool {
    let kind = record.definition.kind;
    let Some(expected) = base::fields(version, kind) else {
        return false;
    };
    record.definition.fields.len() >= expected.len()
        && record
            .definition
            .fields
            .iter()
            .zip(expected)
            .all(|(actual, base)| {
                actual.name.as_str() == base.name
                    && actual.data_type == base.data_type
                    && keeps_pointer_role(kind, actual, base)
                    && actual.n_elements == base.n_elements
                    && actual.transmit == base.transmit
            })
}

const MESH_BODY_FIELDS: [&str; 36] = [
    "highest_node_id",
    "attributes_features",
    "attribute_chains",
    "lattice",
    "surface",
    "curve",
    "point",
    "mesh",
    "polyline",
    "key",
    "res_size",
    "res_linear",
    "ref_instance",
    "next",
    "previous",
    "state",
    "owner",
    "body_type",
    "nom_geom_state",
    "shell",
    "boundary_lattice",
    "boundary_surface",
    "boundary_curve",
    "boundary_point",
    "boundary_mesh",
    "boundary_polyline",
    "region",
    "edge",
    "vertex",
    "index_map_offset",
    "index_map",
    "node_id_index_map",
    "schema_embedding_map",
    "child",
    "lowest_node_id",
    "mesh_offset_data",
];

fn has_mesh_body_layout(version: BaseVersion, record: &PrimaryRecord) -> bool {
    let kind = record.definition.kind;
    if kind != node_type::BODY {
        return false;
    }
    let Some(base) = base::fields(version, kind) else {
        return false;
    };
    let fields = &record.definition.fields;
    let declares = |name: &str| fields.iter().any(|field| field.name.as_str() == name);
    let (lattice, boundary_lattice) = (declares("lattice"), declares("boundary_lattice"));
    let mesh_offset_data = declares("mesh_offset_data");
    if (boundary_lattice && !lattice) || (lattice && !mesh_offset_data) {
        return false;
    }
    let expected = MESH_BODY_FIELDS.iter().filter(|name| match **name {
        "lattice" => lattice,
        "boundary_lattice" => boundary_lattice,
        "mesh_offset_data" => mesh_offset_data,
        _ => true,
    });
    fields.len() == expected.clone().count()
        && fields.iter().zip(expected).all(|(actual, name)| {
            actual.name.as_str() == *name
                && match base.iter().find(|field| field.name == *name) {
                    Some(base) => {
                        actual.data_type == base.data_type
                            && keeps_pointer_role(kind, actual, base)
                            && actual.n_elements == base.n_elements
                            && actual.transmit == base.transmit
                    }
                    None => {
                        let data_type = match *name {
                            "index_map_offset" | "lowest_node_id" => DataType::Integer,
                            _ => DataType::Pointer,
                        };
                        actual.data_type == data_type && actual.n_elements == 0 && actual.transmit
                    }
                }
        })
}

impl<'a> PrimaryRecords<'a> {
    fn matches_base(&self, record: &PrimaryRecord) -> bool {
        base::matches_base(self.version, &record.definition)
    }

    fn field(&self, record: &PrimaryRecord, index: usize) -> Option<View<'_>> {
        Some(View::over_retained(
            self.source.get(record.fields.get(index)?.clone())?,
        ))
    }

    fn pointer(&self, record: &PrimaryRecord, index: usize) -> Option<u32> {
        positive(&mut self.field(record, index)?).and_then(|value| value.checked_add(1))
    }

    /// The direct schema and the assumed field-list set the node sequence
    /// frames with.
    ///
    /// A set whose declarations state the list of every framed node type
    /// reports no assumed schema.
    #[must_use]
    pub fn assumed_schema(&self) -> Option<AssumedSchema> {
        self.assumed.filter(|assumed| {
            base::assumes_any(
                assumed.lists,
                self.records.iter().map(|record| record.definition.kind),
            )
        })
    }

    /// Framed nodes in stream order.
    pub fn records(&self) -> &[PrimaryRecord] {
        &self.records
    }

    pub(crate) const fn source_bytes(&self) -> &'a [u8] {
        self.source
    }

    /// Byte offset where framing stopped, or `None` when a terminator ended the sequence.
    #[must_use]
    pub fn stop_offset(&self) -> Option<usize> {
        match self.end {
            PrimaryEnd::Terminated { .. } => None,
            PrimaryEnd::Stopped { offset, .. } => Some(offset),
        }
    }

    /// Declared count of 4-byte user-field words skipped after each node.
    #[must_use]
    pub const fn user_field_words(&self) -> u32 {
        self.user_fields
    }

    /// Whether any skipped user-field byte was nonzero.
    #[must_use]
    pub const fn nonzero_user_fields(&self) -> bool {
        self.nonzero_user_fields
    }

    /// Whether this sequence holds complete framed nodes or reached its terminator.
    #[must_use]
    pub fn has_records_or_terminated(&self) -> bool {
        !self.records.is_empty() || self.is_terminated()
    }

    /// What this primary read did not carry over (nonzero user-field words
    /// and/or an early stop before the terminator).
    #[must_use]
    pub fn unread_losses(&self) -> PrimaryReadLosses {
        PrimaryReadLosses {
            nonzero_user_fields: self.nonzero_user_fields.then_some(self.user_fields),
            stop_offset: self.stop_offset(),
            framed_nodes: self.records.len(),
        }
    }

    /// Formats a partial-stop warning clause without `Option::Debug`.
    #[must_use]
    pub fn partial_stop_clause(&self) -> String {
        self.unread_losses().stop_clause()
    }

    /// Frame the node sequence of `stream`.
    ///
    /// Returns `None` when the transmit header is absent or invalid, its
    /// description names neither a partition nor a created transmit file, or its
    /// schema names an established base the transmit form does not read.
    /// `Self::read_source` reports an unestablished numeric base separately.
    ///
    /// # Errors
    ///
    /// Returns an error when an embedded field name is outside printable ASCII.
    pub fn read(stream: &'a [u8]) -> Result<Option<Self>, CodecError> {
        Ok(Self::read_source(stream)?.into_framed())
    }

    pub(crate) fn read_source(stream: &'a [u8]) -> Result<PrimaryRead<'a>, CodecError> {
        Self::read_sequence(stream, Sequence::Transmit)
    }

    /// Frame the node sequence of a `MESH FILE` stream.
    ///
    /// The header has the transmit form; its description begins
    /// `: MESH FILE created `. Returns `None` when the header is absent or
    /// invalid, its description names another sequence, or its schema names no
    /// established base.
    ///
    /// # Errors
    ///
    /// Returns an error when an embedded field name is outside printable ASCII.
    pub fn read_mesh_file(stream: &'a [u8]) -> Result<Option<Self>, CodecError> {
        Ok(Self::read_sequence(stream, Sequence::Mesh)?.into_framed())
    }

    /// Report whether `stream` frames at least one node record without
    /// framing the remainder of an established-base stream.
    ///
    /// # Errors
    ///
    /// Returns an error when an embedded field name is outside printable ASCII.
    pub fn has_record(stream: &'a [u8]) -> Result<bool, CodecError> {
        Self::has_sequence_record(stream, Sequence::Transmit)
    }

    /// Whether the nodes of `stream` read to its terminator and none of them is a BODY.
    ///
    /// # Errors
    ///
    /// Returns an error when an embedded field name is outside printable ASCII.
    pub fn states_no_body(stream: &'a [u8]) -> Result<bool, CodecError> {
        let read = Self::read(stream)?;
        Ok(read.is_some_and(|read| {
            let mut kinds = read.records.iter().map(|record| record.definition.kind);
            read.is_complete()
                && !read.records.is_empty()
                && kinds.all(|kind| kind != node_type::BODY)
        }))
    }

    /// Report whether a `MESH FILE` stream frames at least one node record
    /// without framing the remainder of an established-base stream.
    ///
    /// # Errors
    ///
    /// Returns an error when an embedded field name is outside printable ASCII.
    pub fn has_mesh_record(stream: &'a [u8]) -> Result<bool, CodecError> {
        Self::has_sequence_record(stream, Sequence::Mesh)
    }

    fn has_sequence_record(stream: &'a [u8], sequence: Sequence) -> Result<bool, CodecError> {
        match header(stream, sequence) {
            HeaderRead::NotPrimary | HeaderRead::UnestablishedBase { .. } => Ok(false),
            HeaderRead::Assumed(header, body_offset) => {
                Ok(Self::frame_body(stream, header, body_offset, true)?
                    .is_some_and(|records| records.is_complete() && !records.records().is_empty()))
            }
            HeaderRead::Framed(header, body_offset) => {
                let mut view = View::over_retained(stream);
                if view.seek(body_offset).is_none() {
                    return Ok(false);
                }
                let mut schemas = BTreeMap::<u16, Rc<SchemaPlan>>::new();
                Ok(matches!(
                    step(&mut view, header, &mut schemas)?,
                    Step::Record(_)
                ))
            }
        }
    }

    fn read_sequence(stream: &'a [u8], sequence: Sequence) -> Result<PrimaryRead<'a>, CodecError> {
        let (header, body_offset) = match header(stream, sequence) {
            HeaderRead::NotPrimary => return Ok(PrimaryRead::NotPrimary),
            HeaderRead::Assumed(header, body_offset) => {
                return Ok(match Self::frame_body(stream, header, body_offset, true)? {
                    Some(records) if records.is_complete() => PrimaryRead::Framed(records),
                    _ => match header.assumed {
                        Some(assumed) => PrimaryRead::UnestablishedBase {
                            base: assumed.schema,
                            body_offset,
                            embedded: false,
                        },
                        None => PrimaryRead::NotPrimary,
                    },
                });
            }
            HeaderRead::UnestablishedBase {
                base,
                body_offset,
                embedded,
            } => {
                return Ok(PrimaryRead::UnestablishedBase {
                    base,
                    body_offset,
                    embedded,
                })
            }
            HeaderRead::Framed(header, body_offset) => (header, body_offset),
        };
        Ok(match Self::frame_body(stream, header, body_offset, true)? {
            Some(records) => PrimaryRead::Framed(records),
            None => PrimaryRead::NotPrimary,
        })
    }

    fn frame_body(
        stream: &'a [u8],
        header: Header,
        body_offset: usize,
        terminator_required: bool,
    ) -> Result<Option<Self>, CodecError> {
        let mut view = View::over_retained(stream);
        let Some(()) = view.seek(body_offset) else {
            return Ok(None);
        };
        let Some(trailer_len) = usize::try_from(header.user_fields)
            .ok()
            .and_then(|words| words.checked_mul(4))
        else {
            return Ok(None);
        };
        let mut schemas = BTreeMap::<u16, Rc<SchemaPlan>>::new();
        let mut records = Vec::new();
        let mut nonzero_user_fields = false;
        let end = loop {
            let start = view.position();
            match step(&mut view, header, &mut schemas)? {
                Step::Record(record) => {
                    if trailer_len != 0 {
                        let Some(trailer) = view.take(trailer_len) else {
                            let offset = view.position();
                            records.push(record);
                            break PrimaryEnd::Stopped {
                                offset,
                                reason: StopReason::IncompleteField,
                            };
                        };
                        nonzero_user_fields |= trailer.iter().any(|&byte| byte != 0);
                    }
                    records.push(record);
                }
                Step::Terminator => {
                    break PrimaryEnd::Terminated {
                        terminator: start..view.position(),
                        suffix: view.position()..stream.len(),
                    }
                }
                Step::Stop(reason) => {
                    break PrimaryEnd::Stopped {
                        offset: start,
                        reason,
                    }
                }
            }
        };
        Ok(Some(Self {
            source: stream,
            version: header.version,
            header,
            schemas,
            records,
            end,
            terminator_required,
            assumed: header.assumed,
            user_fields: header.user_fields,
            nonzero_user_fields,
        }))
    }

    #[must_use]
    pub(crate) fn is_complete(&self) -> bool {
        match &self.end {
            PrimaryEnd::Terminated { .. } => true,
            PrimaryEnd::Stopped { offset, reason } => {
                !self.terminator_required
                    && *reason == StopReason::MissingTerminator
                    && *offset == self.source.len()
            }
        }
    }
    #[must_use]
    pub(crate) fn read_at(&self, offset: usize) -> Option<PrimaryRecord> {
        let mut view = View::over_retained(self.source);
        view.take(offset)?;
        let mut schemas = self.schemas.clone();
        match step(&mut view, self.header, &mut schemas).ok()? {
            Step::Record(record) => Some(record),
            Step::Terminator | Step::Stop(_) => None,
        }
    }
}

enum Step {
    Record(PrimaryRecord),
    Terminator,
    Stop(StopReason),
}

fn step(
    view: &mut View<'_>,
    header: Header,
    schemas: &mut BTreeMap<u16, Rc<SchemaPlan>>,
) -> Result<Step, CodecError> {
    let start = view.position();
    let Some(kind) = view.u16_be() else {
        return Ok(Step::Stop(StopReason::MissingTerminator));
    };
    if kind == node_type::TERMINATOR {
        return Ok(if positive(view) == Some(0) {
            Step::Terminator
        } else {
            Step::Stop(StopReason::InvalidIdentity)
        });
    }
    if kind <= 1 || kind > header.maximum {
        return Ok(Step::Stop(StopReason::InvalidKind));
    }
    let definition = if let Some(definition) = schemas.get(&kind) {
        if !skip_repeated_marker(view, header.version, definition) {
            return Ok(Step::Stop(StopReason::IncompleteField));
        }
        Rc::clone(definition)
    } else {
        let definition = if header.embedded {
            let Some(count) = view.u8() else {
                return Ok(Step::Stop(StopReason::InvalidDefinition));
            };
            read_definition(view, header.version, kind, count)
        } else {
            super::base_plan(
                header.version,
                header.assumed.map(|assumed| assumed.lists),
                kind,
            )?
        };
        let Some(definition) = definition else {
            return Ok(Step::Stop(StopReason::InvalidDefinition));
        };
        let definition = Rc::new(definition);
        schemas.insert(kind, Rc::clone(&definition));
        definition
    };
    let variable_length = if definition.fields.iter().any(|field| field.n_elements == 1) {
        let Some(count) = view.u32_be() else {
            return Ok(Step::Stop(StopReason::IncompleteField));
        };
        Some(count)
    } else {
        None
    };
    let identity_at = view.position();
    let Some(xmt) = positive(view)
        .and_then(|value| value.checked_add(1))
        .and_then(|value| NonNullXmt::try_from(value).ok())
    else {
        return Ok(Step::Stop(StopReason::InvalidIdentity));
    };
    let allow_null_pointer = header.version == BaseVersion::V11000;
    let mut fields = Vec::new();
    for field in &definition.fields {
        let field_start = view.position();
        if field.transmit {
            let count = if field.n_elements == 1 {
                variable_length.unwrap_or(0)
            } else {
                field.n_elements.max(1)
            };
            if let Err(reason) = consume_field(view, field.data_type, count, allow_null_pointer) {
                return Ok(Step::Stop(reason));
            }
        }
        fields.push(field_start..view.position());
    }
    Ok(Step::Record(PrimaryRecord {
        definition,
        xmt,
        range: start..view.position(),
        identity_at,
        variable_length,
        fields,
    }))
}

fn skip_repeated_marker(
    view: &mut View<'_>,
    version: BaseVersion,
    definition: &SchemaPlan,
) -> bool {
    if version != BaseVersion::V11000 || definition.fields.iter().any(|field| field.n_elements == 1)
    {
        return true;
    }
    let at = view.position();
    match view.u8() {
        Some(0xff) => true,
        _ => view.seek(at).is_some(),
    }
}

/// Consume one transmitted field's bytes.
///
/// A pointer field consumes its cell's own width: a first `i16` of zero is the
/// two-byte null-like cell that base 11000 admits, `1` through `0x7fff` is the
/// two-byte small form, and a negative first word is the four-byte extended
/// form. The extended form starts `0x8001` or above, so a wire-zero cell cannot
/// begin one.
fn consume_field(
    view: &mut View<'_>,
    data_type: DataType,
    count: u32,
    allow_null_pointer: bool,
) -> Result<(), StopReason> {
    let Some(count) = usize::try_from(count)
        .ok()
        .filter(|count| *count <= view.remaining())
    else {
        return Err(StopReason::IncompleteField);
    };
    if count == 0 {
        return Ok(());
    }
    let width = match data_type {
        DataType::Pointer => {
            for _ in 0..count {
                let Some(value) = crate::pointer::read(view) else {
                    return Err(StopReason::IncompleteField);
                };
                if value == 0 && !allow_null_pointer {
                    return Err(StopReason::IncompleteField);
                }
            }
            return Ok(());
        }
        DataType::Byte | DataType::Char | DataType::Logical => 1,
        DataType::Short | DataType::Word => 2,
        DataType::Integer => 4,
        DataType::Real => 8,
        DataType::Interval => 16,
        DataType::Vector | DataType::Hvec => 24,
        DataType::Box => 48,
        DataType::Unestablished(_) => return Err(StopReason::UnsupportedScalar),
    };
    if count
        .checked_mul(width)
        .and_then(|length| view.take(length))
        .is_some()
    {
        Ok(())
    } else {
        Err(StopReason::IncompleteField)
    }
}

#[cfg(test)]
mod tests;

mod edges;
mod group;
pub use edges::EdgeFrame;
pub mod bare;
pub(crate) mod node;
pub use node::Node;
mod membership;
