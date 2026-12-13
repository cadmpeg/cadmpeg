// SPDX-License-Identifier: Apache-2.0
//! The node sequence of a partition or plain stream.

use super::{
    base, own_definition, positive, read_definition, AssumedFieldLists, AssumedSchema, BaseVersion,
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
    /// The field list of each node type the sequence declares.
    schemas: BTreeMap<u16, Rc<SchemaPlan>>,
    records: Vec<PrimaryRecord>,
    end: PrimaryEnd,
    terminator_required: bool,
    assumed: Option<AssumedSchema>,
}

/// The field-list state that one transmit header selects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Header {
    pub(super) version: BaseVersion,
    pub(super) maximum: u16,
    pub(super) embedded: bool,
    pub(super) assumed: Option<AssumedSchema>,
}

/// The node sequence a transmit-form header introduces.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Sequence {
    /// A partition or plain transmit body.
    Transmit,
    /// A `MESH FILE` sequence.
    Mesh,
}

/// One parsed transmit-header reading.
pub(super) enum HeaderRead {
    /// The header names an established base the reading admits.
    Framed(Header, usize),
    /// The header names a numeric base without established field lists.
    UnestablishedBase {
        base: u32,
        body_offset: usize,
        embedded: bool,
    },
    /// A direct token names a schema without established field lists; the
    /// header frames with the assumed list set when the node sequence ends
    /// at its terminator.
    Assumed(Header, usize),
    /// The payload is not a primary stream this reading admits.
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

/// Reads the transmit-form header.
pub(super) fn header(stream: &[u8], sequence: Sequence) -> HeaderRead {
    use crate::xt::stream::DescriptionKind;
    let Some(parsed) = crate::xt::stream::read(stream, crate::xt::stream::TransmitForm::Transmit)
    else {
        return HeaderRead::NotPrimary;
    };
    let Some(description) = std::str::from_utf8(parsed.description).ok() else {
        return HeaderRead::NotPrimary;
    };
    let admitted = match crate::xt::stream::description_kind(description.as_bytes()) {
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
    if user_fields != 0 {
        return HeaderRead::NotPrimary;
    }
    let Some(schema) = parsed.schema else {
        return HeaderRead::NotPrimary;
    };
    schema_header(
        schema.value(),
        parsed.embedded,
        parsed.maximum,
        parsed.body_offset(),
    )
}

/// The framing a transmit-form schema token selects for a node sequence at
/// `offset`.
///
/// `maximum` is the embedded-form maximum node type.
fn schema_header(token: &str, embedded: bool, maximum: Option<u16>, offset: usize) -> HeaderRead {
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
                },
                offset,
            )
        }
    }
}

impl PrimaryRecord {
    /// The node's byte range in the stream.
    #[must_use]
    pub(crate) fn range(&self) -> Range<usize> {
        self.range.clone()
    }
}

/// Whether a node's effective field list is the base field list of its type.
fn matches_base(version: BaseVersion, record: &PrimaryRecord) -> bool {
    let Some(expected) = base::fields(version, record.definition.kind) else {
        return false;
    };
    record.definition.fields.len() == expected.len()
        && record
            .definition
            .fields
            .iter()
            .zip(expected)
            .all(|(actual, base)| {
                actual.name.as_str() == base.name
                    && actual.data_type == base.data_type
                    && actual.pointer_class == base.pointer_class
                    && actual.n_elements == base.n_elements
                    && actual.transmit == base.transmit
            })
}

/// Pointer-class edits that keep a base field's role: node type, field name,
/// base class, and edited class.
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

/// Whether a node's effective field list starts with fields encoded as the
/// base fields of its type, each in its base role.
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

/// The BODY effective field list with both lattice fields.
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

/// Whether a BODY's effective field list is the 33-, 34-, 35-, or 36-field
/// list: [`MESH_BODY_FIELDS`] without both lattice fields and
/// `mesh_offset_data`, without both lattice fields, without
/// `boundary_lattice`, or whole. Each base field keeps its base encoding and
/// role; each other field is a transmitted scalar integer
/// (`index_map_offset`, `lowest_node_id`) or pointer.
fn has_mesh_body_layout(version: BaseVersion, record: &PrimaryRecord) -> bool {
    let kind = record.definition.kind;
    if kind != super::node_type::BODY {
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
        matches_base(self.version, record)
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

    /// Byte offset where framing stopped, or `None` when a terminator ended the sequence.
    #[must_use]
    pub fn stop_offset(&self) -> Option<usize> {
        match self.end {
            PrimaryEnd::Terminated { .. } => None,
            PrimaryEnd::Stopped { offset, .. } => Some(offset),
        }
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
        match Self::read_source(stream)? {
            PrimaryRead::Framed(records) => Ok(Some(records)),
            PrimaryRead::UnestablishedBase { .. } | PrimaryRead::NotPrimary => Ok(None),
        }
    }

    /// Reads one stream's primary node sequence, distinguishing an
    /// unestablished schema base from a payload that is not a primary stream.
    ///
    /// The transmit header gates match [`Self::read`]. A header whose schema
    /// token's last component is a decimal base without established field
    /// lists returns [`PrimaryRead::UnestablishedBase`] without framing.
    ///
    /// # Errors
    ///
    /// Returns an error when an embedded field name is outside printable ASCII.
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
        match Self::read_sequence(stream, Sequence::Mesh)? {
            PrimaryRead::Framed(records) => Ok(Some(records)),
            PrimaryRead::UnestablishedBase { .. } | PrimaryRead::NotPrimary => Ok(None),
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
        let mut schemas = BTreeMap::<u16, Rc<SchemaPlan>>::new();
        let mut records = Vec::new();
        let end = loop {
            let start = view.position();
            match step(&mut view, header, &mut schemas)? {
                Step::Record(record) => records.push(record),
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
        }))
    }

    /// Whether the node sequence reached its end.
    ///
    /// A terminator ends the sequence. A carrier-form stream that states no
    /// terminator also ends when the walk consumes every byte of the stream.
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
    /// The node that starts at `offset`, read with the field lists the
    /// sequence declares before its end. `None` where no complete node of a
    /// declared or declaring type starts there.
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

/// What one read at a node start finds.
enum Step {
    Record(PrimaryRecord),
    Terminator,
    Stop(StopReason),
}

/// Read the node, or the terminator, that starts at the view's position.
fn step(
    view: &mut View<'_>,
    header: Header,
    schemas: &mut BTreeMap<u16, Rc<SchemaPlan>>,
) -> Result<Step, CodecError> {
    let start = view.position();
    let Some(kind) = view.u16_be() else {
        return Ok(Step::Stop(StopReason::MissingTerminator));
    };
    if kind == 1 {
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
            read_definition(view, header.version, kind, count)?
        } else {
            match header.assumed {
                Some(assumed) => base::assumed_fields(assumed.lists, kind),
                None => base::fields(header.version, kind),
            }
            .map(|fields| own_definition(kind, fields))
            .transpose()?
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

/// Skip the first-use byte that the embedded carrier form repeats on every
/// typed node of base 11000.
///
/// The carrier form stores `ff` before every typed node, where the base grammar
/// writes it only at the first instance of a type. An emitted node identity is
/// a one-word cell, so a `ff` byte at the identity position is the repeated
/// marker. A type with a variable field reads a count before its identity, so
/// the byte before it can be that count and the skip does not apply.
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
mod node;
pub use node::Node;
mod membership;
