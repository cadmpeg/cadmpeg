// SPDX-License-Identifier: Apache-2.0
//! The node sequence of a partition or plain stream.

use super::{
    base, own_definition, positive, read_definition, BaseVersion, BorrowedField, DataType,
    SchemaField, SchemaPlan,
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Header {
    version: BaseVersion,
    maximum: u16,
    embedded: bool,
}

fn header(view: &mut View<'_>) -> Option<Header> {
    (view.take(2)? == b"PS").then_some(())?;
    let length = usize::try_from(view.u32_be()?).ok()?;
    let description = std::str::from_utf8(view.take(length)?).ok()?;
    (super::is_partition_description(description.as_bytes())
        || description.starts_with(": TRANSMIT FILE created "))
    .then_some(())?;
    let length = usize::try_from(view.u32_be()?).ok()?;
    let schema_bytes = view.take(length)?;
    let token = crate::find_schema_token(schema_bytes)?;
    (token.value().as_bytes() == schema_bytes).then_some(())?;
    let embedded = match token.value().split('_').count() {
        3 => false,
        4 => true,
        _ => return None,
    };
    let version = match token.value().rsplit('_').next()? {
        "11004" => BaseVersion::V11004,
        "13006" => BaseVersion::V13006,
        _ => return None,
    };
    let maximum = if embedded {
        view.u16_be()?
    } else {
        base::maximum(version)
    };
    (view.u32_be()? == 0).then_some(())?;
    Some(Header {
        version,
        maximum,
        embedded,
    })
}

impl PrimaryRecord {
    /// The node's byte range in the stream.
    #[must_use]
    pub fn range(&self) -> Range<usize> {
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

/// Whether a BODY's effective field list is the 34-, 35-, or 36-field list:
/// [`MESH_BODY_FIELDS`] without both lattice fields, without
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
    if boundary_lattice && !lattice {
        return false;
    }
    let expected = MESH_BODY_FIELDS.iter().filter(|name| match **name {
        "lattice" => lattice,
        "boundary_lattice" => boundary_lattice,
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
    /// schema names a base other than 11004 or 13006.
    ///
    /// # Errors
    ///
    /// Returns an error when an embedded field name is outside printable ASCII.
    pub fn read(stream: &'a [u8]) -> Result<Option<Self>, CodecError> {
        let mut view = View::over_retained(stream);
        let Some(header) = header(&mut view) else {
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
        }))
    }

    /// The node that starts at `offset`, read with the field lists the
    /// sequence declares before its end. `None` where no complete node of a
    /// declared or declaring type starts there.
    #[must_use]
    pub fn read_at(&self, offset: usize) -> Option<PrimaryRecord> {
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
        Rc::clone(definition)
    } else {
        let definition = if header.embedded {
            let Some(count) = view.u8() else {
                return Ok(Step::Stop(StopReason::InvalidDefinition));
            };
            read_definition(view, header.version, kind, count)?
        } else {
            base::fields(header.version, kind)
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
    let mut fields = Vec::new();
    for field in &definition.fields {
        let field_start = view.position();
        if field.transmit {
            let count = if field.n_elements == 1 {
                variable_length.unwrap_or(0)
            } else {
                field.n_elements.max(1)
            };
            if let Err(reason) = consume_field(view, field.data_type, count) {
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

fn consume_field(view: &mut View<'_>, data_type: DataType, count: u32) -> Result<(), StopReason> {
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
                if positive(view).is_none() {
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
pub use group::PrimaryGroup;
mod node;
pub use node::Node;
mod membership;
