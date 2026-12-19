// SPDX-License-Identifier: Apache-2.0
//! Assembly constraint and joint records of the `AmDc` segment.
//!
//! One constraint node record stores a constraint or a joint of the assembly:
//! its kind byte, its flags, the references to its sides and parameter
//! holders, its status byte, the number of its default name, and its option
//! bits. A side record names the occurrence state record of the occurrence
//! the side belongs to and the geometry copy the side uses. The copy stores
//! the geometry in the coordinates of the document that owns it, in
//! centimetres, and references a context record that stores the occurrence
//! path to that document as text. A parameter holder binds a parameter
//! record to a role: the value, or a limit of it.
//!
//! The field offsets of the node header, of the copy header, and of the
//! parameter record depend on the major version of the save that wrote the
//! document ([`Epoch`]). A document whose save major version is unknown
//! keeps its constraint records unread.

use std::collections::HashMap;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;

use cadmpeg_ir::scalar::FiniteReal;

use crate::compact_matrix::CompactMatrix;
use crate::record_issue::{RecordIssue, RecordIssueFamily};
use crate::records::RseRecordTable;
use crate::rse::{
    DatabaseState, RecordFrameState, RecordReferenceTargets, RseInventory, SegmentBulkState,
    SegmentKind,
};

/// The constraint node that any kind uses.
pub(crate) const CONSTRAINT_NODE_TYPE: [u8; 16] = [
    0x47, 0xf0, 0x86, 0x4e, 0xd1, 0x11, 0xc3, 0x6c, 0x00, 0x08, 0x5c, 0xbb, 0x0f, 0xed, 0xdc, 0x09,
];
/// The constraint node of an angle.
pub(crate) const CONSTRAINT_ANGLE_NODE_TYPE: [u8; 16] = [
    0x4b, 0xf0, 0x86, 0x4e, 0xd1, 0x11, 0xc3, 0x6c, 0x00, 0x08, 0x5c, 0xbb, 0x0f, 0xed, 0xdc, 0x09,
];
/// The constraint node of an insert.
pub(crate) const CONSTRAINT_INSERT_NODE_TYPE: [u8; 16] = [
    0x0f, 0x29, 0xd4, 0xb2, 0xd3, 0x11, 0xa5, 0x12, 0x60, 0x00, 0x1a, 0x9b, 0xf1, 0xbc, 0x87, 0xb0,
];
/// The group record that lists the constraints of the assembly.
pub(crate) const CONSTRAINT_GROUP_TYPE: [u8; 16] = [
    0x7c, 0xbc, 0x2d, 0x57, 0xd1, 0x11, 0xbe, 0x6c, 0x00, 0x08, 0x5c, 0xbb, 0x0f, 0xed, 0xdc, 0x09,
];
/// The folder record that owns the constraint records.
pub(crate) const CONSTRAINT_FOLDER_TYPE: [u8; 16] = [
    0x63, 0x4d, 0x87, 0x90, 0xd0, 0x11, 0xf8, 0xd1, 0x00, 0x08, 0xca, 0xbc, 0x06, 0x63, 0xdc, 0x09,
];
/// A constraint side.
pub(crate) const CONSTRAINT_SIDE_TYPE: [u8; 16] = [
    0x52, 0xce, 0x1f, 0xb9, 0x51, 0x4f, 0x50, 0x91, 0xde, 0x31, 0xed, 0xb4, 0x20, 0xf0, 0x4d, 0x7f,
];
/// The side of a tangent or transitional constraint.
pub(crate) const CONSTRAINT_SIDE_TANGENT_TYPE: [u8; 16] = [
    0xb8, 0x61, 0xc7, 0xf2, 0xfd, 0x49, 0x79, 0x18, 0x6a, 0x13, 0xdc, 0x91, 0xf4, 0xbc, 0x31, 0x24,
];
/// The side of a constraint made from iMates.
pub(crate) const CONSTRAINT_SIDE_IMATE_TYPE: [u8; 16] = [
    0x09, 0xfc, 0xae, 0x1c, 0xe6, 0x40, 0x10, 0xd0, 0x4d, 0x85, 0xb8, 0xae, 0xfb, 0x05, 0xd6, 0xf1,
];
/// A parameter holder.
pub(crate) const PARAMETER_HOLDER_TYPE: [u8; 16] = [
    0xe1, 0xc6, 0x8e, 0x25, 0x3d, 0x4f, 0x53, 0x30, 0xcc, 0x06, 0x27, 0xaf, 0x50, 0x9e, 0xe4, 0x44,
];
/// An assembly parameter.
pub(crate) const ASSEMBLY_PARAMETER_TYPE: [u8; 16] = [
    0x26, 0x4d, 0x87, 0x90, 0xd0, 0x11, 0xf8, 0xd1, 0x00, 0x08, 0xca, 0xbc, 0x06, 0x63, 0xdc, 0x09,
];
/// The unit record a parameter reference selects.
pub(crate) const PARAMETER_UNIT_TYPE: [u8; 16] = [
    0xfd, 0x79, 0xa7, 0xf8, 0xd2, 0x11, 0x8f, 0x09, 0xc0, 0x00, 0x5a, 0x9a, 0x23, 0x78, 0xd0, 0x4f,
];
/// A context record: the occurrence path of a geometry copy.
pub(crate) const CONTEXT_TYPE: [u8; 16] = [
    0xe5, 0xae, 0x5e, 0x37, 0xd1, 0x11, 0xe6, 0xf4, 0x60, 0x00, 0xe5, 0xb1, 0xf1, 0xbc, 0x87, 0xb0,
];
/// A plane geometry copy.
pub(crate) const COPY_PLANE_TYPE: [u8; 16] = [
    0x42, 0xdf, 0x52, 0xce, 0xd0, 0x11, 0xd0, 0xd2, 0x00, 0x08, 0xcc, 0xbc, 0x06, 0x63, 0xdc, 0x09,
];
/// A line geometry copy.
pub(crate) const COPY_LINE_TYPE: [u8; 16] = [
    0x89, 0x6c, 0xf0, 0x8e, 0xd1, 0x11, 0x3c, 0x04, 0x60, 0x00, 0x7c, 0xb8, 0x01, 0xf3, 0x1b, 0xb0,
];
/// A direction geometry copy.
pub(crate) const COPY_DIRECTION_TYPE: [u8; 16] = [
    0x40, 0xdf, 0x52, 0xce, 0xd0, 0x11, 0xd0, 0xd2, 0x00, 0x08, 0xcc, 0xbc, 0x06, 0x63, 0xdc, 0x09,
];
/// A point geometry copy.
pub(crate) const COPY_POINT_TYPE: [u8; 16] = [
    0x3e, 0xdf, 0x52, 0xce, 0xd0, 0x11, 0xd0, 0xd2, 0x00, 0x08, 0xcc, 0xbc, 0x06, 0x63, 0xdc, 0x09,
];
/// A circle geometry copy.
pub(crate) const COPY_CIRCLE_TYPE: [u8; 16] = [
    0x6a, 0x71, 0x43, 0x9e, 0xd2, 0x11, 0xa5, 0x0f, 0x60, 0x00, 0x84, 0xb7, 0xb0, 0x35, 0xc3, 0xb0,
];
/// A cylinder geometry copy.
pub(crate) const COPY_CYLINDER_TYPE: [u8; 16] = [
    0x9e, 0xda, 0x16, 0x41, 0xd1, 0x11, 0x97, 0xbf, 0x60, 0x00, 0xb2, 0xb8, 0x01, 0xf3, 0x1b, 0xb0,
];
/// A frame geometry copy: a compact matrix at the copy data offset.
pub(crate) const COPY_FRAME_TYPE: [u8; 16] = [
    0x23, 0x9b, 0xce, 0x55, 0x0b, 0x4e, 0x7d, 0x04, 0x6d, 0x6d, 0x94, 0x95, 0xb2, 0x04, 0x88, 0x22,
];

/// Flag bit: the constraint is suppressed.
pub(crate) const SUPPRESSED_FLAG: u32 = 0x0000_0100;
/// Flag bit: side 1 is turned (its normal or direction is reversed).
pub(crate) const TURNED_FIRST_FLAG: u32 = 0x0040_0000;
/// Flag bit: side 2 is turned.
pub(crate) const TURNED_SECOND_FLAG: u32 = 0x0080_0000;
/// Flag bit: an insert is opposed, or an angle is undirected.
pub(crate) const OPPOSED_OR_UNDIRECTED_FLAG: u32 = 0x0100_0000;
/// Flag bit: an angle stores an explicit reference vector as its third side.
pub(crate) const EXPLICIT_REFERENCE_FLAG: u32 = 0x0200_0000;
/// Bit of the node option bits: a joint's frame z axes are opposed.
pub(crate) const JOINT_OPPOSED_BIT: u32 = 0x0000_0200;

/// The kind byte of a mate.
pub(crate) const KIND_MATE: u8 = 1;
/// The kind byte of a projected reference. It is not a placement joint.
pub(crate) const KIND_PROJECTED: u8 = 11;
/// The kind byte of a flush.
pub(crate) const KIND_FLUSH: u8 = 2;
/// The kind byte of an angle.
pub(crate) const KIND_ANGLE: u8 = 3;
/// The kind byte of an insert.
pub(crate) const KIND_INSERT: u8 = 5;
/// The kind byte of a rotational joint.
pub(crate) const KIND_ROTATIONAL: u8 = 14;
/// The kind byte of a rigid joint.
pub(crate) const KIND_RIGID: u8 = 16;
/// The kind byte of a cylindrical joint.
pub(crate) const KIND_CYLINDRICAL: u8 = 18;

/// The role low byte of a length parameter.
pub(crate) const ROLE_LENGTH: u16 = 3;
/// The role low byte of an angle parameter.
pub(crate) const ROLE_ANGLE: u16 = 4;
/// The role high byte of the value parameter.
pub(crate) const ROLE_VALUE: u16 = 0;
/// The role high byte of the lower limit parameter.
pub(crate) const ROLE_LOWER: u16 = 1;
/// The role high byte of the upper limit parameter.
pub(crate) const ROLE_UPPER: u16 = 2;

/// Millimetres per stored centimetre.
pub(crate) const MM_PER_CM: f64 = 10.0;

/// The most units a counted text of these records stores.
// resource-cap: MAX_TEXT_UNITS = 2
const MAX_TEXT_UNITS: usize = 256;
/// The most references a counted list of these records stores.
// resource-cap: MAX_LIST_REFERENCES = 2
const MAX_LIST_REFERENCES: usize = 64;

/// The field offsets of the constraint records of one save major version.
///
/// The offsets hold for documents saved by major versions 15 through 31. A
/// document whose save major version is not known stores no epoch and keeps
/// its constraint records unread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Epoch {
    /// The byte offset of the context reference in a geometry copy.
    pub(crate) copy_context_offset: usize,
    /// The byte offset of the kind byte in a constraint node.
    pub(crate) node_kind_offset: usize,
    /// The byte offset of the name count in a parameter record.
    pub(crate) parameter_name_offset: usize,
    /// The u32 words between the context reference and the type-specific data
    /// of a geometry copy.
    pub(crate) copy_trailing_words: usize,
}

impl Epoch {
    /// The epoch of a document saved by `save_major`, or `None` when the save
    /// major version is unknown.
    pub(crate) fn of(save_major: Option<u8>) -> Option<Self> {
        let major = save_major?;
        if !(15..=31).contains(&major) {
            return None;
        }
        let (copy_context_offset, node_kind_offset, parameter_name_offset) = match major {
            15..=22 => (26, 30, 22),
            23..=24 => (30, 30, 26),
            25..=27 => (34, 30, 30),
            _ => (38, 34, 34),
        };
        Some(Self {
            copy_context_offset,
            node_kind_offset,
            parameter_name_offset,
            copy_trailing_words: if major <= 21 { 1 } else { 2 },
        })
    }

    /// The byte offset of the type-specific data of a geometry copy.
    fn copy_data_offset(&self) -> usize {
        self.copy_context_offset + 4 + 4 * self.copy_trailing_words
    }
}

/// The records of the assembly constraints of one document.
#[derive(Debug, Default)]
pub(crate) struct ConstraintInventory<'a> {
    pub(crate) constraints: Vec<ConstraintNode<'a>>,
    pub(crate) issues: Vec<RecordIssue>,
}

/// One constraint or joint node.
#[derive(Debug)]
pub(crate) struct ConstraintNode<'a> {
    pub(crate) segment_token: String,
    pub(crate) record_ordinal: u32,
    pub(crate) type_id: [u8; 16],
    pub(crate) header_value: u32,
    pub(crate) header_id: u16,
    pub(crate) label_reference: u32,
    pub(crate) flags: u32,
    pub(crate) owner_reference: u32,
    pub(crate) index: u32,
    pub(crate) invariant: u32,
    pub(crate) group_reference: u32,
    pub(crate) kind: u8,
    pub(crate) sides: Vec<ConstraintSide<'a>>,
    pub(crate) holders: Vec<ParameterHolder>,
    pub(crate) status: u8,
    pub(crate) number: u32,
    pub(crate) bits: u32,
    /// The bytes after the option bits, retained.
    pub(crate) suffix: View<'a>,
}

impl ConstraintNode<'_> {
    /// Whether the node is suppressed.
    pub(crate) fn suppressed(&self) -> bool {
        self.flags & SUPPRESSED_FLAG != 0
    }

    /// Whether side `index` (0 or 1) is turned.
    pub(crate) fn turned(&self, index: usize) -> bool {
        let flag = if index == 0 {
            TURNED_FIRST_FLAG
        } else {
            TURNED_SECOND_FLAG
        };
        self.flags & flag != 0
    }

    /// The value parameter of the node: the holder whose role high byte is
    /// the value and whose low byte is `unit`.
    pub(crate) fn value(&self, unit: u16) -> Option<&AssemblyParameter> {
        self.holders
            .iter()
            .find(|holder| holder.role >> 8 == ROLE_VALUE && holder.role & 0xff == unit)
            .map(|holder| &holder.parameter)
    }

    /// Whether the node stores limit parameters.
    pub(crate) fn has_limits(&self) -> bool {
        self.holders
            .iter()
            .any(|holder| holder.role >> 8 == ROLE_LOWER || holder.role >> 8 == ROLE_UPPER)
    }
}

/// One side of a constraint.
#[derive(Debug, Clone)]
pub(crate) struct ConstraintSide<'a> {
    pub(crate) segment_token: String,
    pub(crate) type_id: [u8; 16],
    pub(crate) header_value: u32,
    pub(crate) header_id: u16,
    /// The reference to the occurrence state record of the side's occurrence;
    /// zero when the side names no occurrence.
    pub(crate) occurrence_reference: u32,
    /// The block ordinal of the occurrence state record, when read.
    pub(crate) occurrence_ordinal: Option<u32>,
    /// The reference to the geometry copy record.
    pub(crate) copy_reference: u32,
    /// The block ordinal of the geometry copy record.
    pub(crate) copy_ordinal: u32,
    pub(crate) copy_type_id: [u8; 16],
    /// The payload of the geometry copy record, retained.
    pub(crate) copy_payload: View<'a>,
    /// The occurrence path of the copy, from its context record; empty when
    /// the copy stores no context reference (the assembly's own geometry).
    pub(crate) path: Vec<u32>,
    /// One compact matrix per path step after the first, in path order.
    /// `None` when the context stores no tail the reader accepts. A one-step
    /// path does not use these matrices.
    pub(crate) levels: Option<Vec<CompactMatrix>>,
    pub(crate) geometry: GeometryCopy,
    /// The bytes after the copy reference, retained.
    pub(crate) suffix: View<'a>,
}

/// The geometry copy a side uses, in the owner's coordinates, in centimetres.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum GeometryCopy {
    /// A plane: origin, u axis, v axis; the normal is u x v.
    Plane {
        origin: [f64; 3],
        u: [f64; 3],
        v: [f64; 3],
    },
    /// A line: a point and a direction.
    Line {
        point: [f64; 3],
        direction: [f64; 3],
    },
    /// A direction.
    Direction { direction: [f64; 3] },
    /// A point.
    Point { point: [f64; 3] },
    /// A circle: centre, normal, major direction, radius.
    Circle {
        centre: [f64; 3],
        normal: [f64; 3],
        major: [f64; 3],
        radius: f64,
    },
    /// A cylinder: radius, a point on the axis, the axis.
    Cylinder {
        radius: f64,
        point: [f64; 3],
        axis: [f64; 3],
    },
    /// A right-handed frame: origin and the x, y, and z axes.
    Frame {
        origin: [f64; 3],
        x_axis: [f64; 3],
        y_axis: [f64; 3],
        z_axis: [f64; 3],
    },
    /// A copy whose type the reader does not decode.
    Unread,
}

/// A parameter holder: a role and the parameter it binds.
#[derive(Debug, Clone)]
pub(crate) struct ParameterHolder {
    pub(crate) role: u16,
    pub(crate) parameter: AssemblyParameter,
}

/// An assembly parameter.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AssemblyParameter {
    pub(crate) name: String,
    pub(crate) nominal: f64,
    /// The stored value: centimetres for a length, radians for an angle.
    pub(crate) value: f64,
    pub(crate) unit_reference: u32,
    pub(crate) formula_reference: u32,
}

/// Reads the constraint records of the `AmDc` segments of `document`.
///
/// `save_major` is the major version of the save that wrote the document; it
/// selects the field offsets of the records. A document whose save major
/// version is unknown keeps its constraint records unread. A record that does
/// not match its layout produces an issue and stays unread; the records that
/// parse are joined through the record references of their segment.
pub(crate) fn inventory<'a>(
    ctx: &DecodeContext<'a>,
    document: &RseInventory<'a>,
    save_major: Option<u8>,
) -> Result<ConstraintInventory<'a>, CodecError> {
    let mut inventory = ConstraintInventory::default();
    let Some(epoch) = Epoch::of(save_major) else {
        return Ok(inventory);
    };
    for segment in &document.segments {
        if segment.kind != SegmentKind::AmDc {
            continue;
        }
        let SegmentBulkState::Framed(bulk) = &segment.bulk else {
            continue;
        };
        let RecordFrameState::Framed(table) = &bulk.records else {
            continue;
        };
        read_segment(
            ctx,
            segment.pair.token.as_str(),
            segment.pair.token.key(),
            segment.registry.map(|join| join.version_major),
            table,
            epoch,
            &mut inventory,
        )?;
    }
    Ok(inventory)
}

/// The save major version of the document, from its parsed database records.
pub(crate) fn save_major(document: &RseInventory<'_>) -> Option<u8> {
    document.databases.iter().find_map(|descriptor| {
        let DatabaseState::Parsed(database) = &descriptor.state else {
            return None;
        };
        Some(database.saved_by.major)
    })
}

/// A constraint node whose header is parsed, with its side and holder
/// references resolved to block ordinals.
struct PartialNode<'a> {
    record: RecordRef<'a>,
    header_value: u32,
    header_id: u16,
    label_reference: u32,
    flags: u32,
    owner_reference: u32,
    index: u32,
    invariant: u32,
    group_reference: u32,
    kind: u8,
    side_ordinals: Vec<u32>,
    holder_ordinals: Vec<u32>,
    status: u8,
    number: u32,
    bits: u32,
    suffix: View<'a>,
}

/// The fields of one record frame the reader copies out of the table.
#[derive(Debug, Clone, Copy)]
struct RecordRef<'a> {
    ordinal: u32,
    type_id: [u8; 16],
    payload: View<'a>,
}

/// The joined records of one segment: its token, its reference targets, and
/// its records by block ordinal.
struct Segment<'a> {
    token: String,
    targets: RecordReferenceTargets,
    by_ordinal: HashMap<u32, RecordRef<'a>>,
}

impl<'a> Segment<'a> {
    /// The segment of `token` and major version `version` over `records`.
    ///
    /// A segment with no registry join stores no major version; its references
    /// resolve as a current segment, index `n` to block ordinal `n - 1`, like
    /// a segment absent from the major-version map of
    /// [`RecordReferenceTargets::from_records`].
    fn new(token: &str, version: Option<u8>, records: Vec<RecordRef<'a>>) -> Self {
        let mut targets = RecordReferenceTargets::default();
        if let Some(version) = version {
            targets.add_segment(token, version, records.iter().map(|record| record.ordinal));
        }
        let by_ordinal = records
            .into_iter()
            .map(|record| (record.ordinal, record))
            .collect();
        Self {
            token: token.to_owned(),
            targets,
            by_ordinal,
        }
    }

    /// The record reference `reference` resolved in this segment.
    fn resolve(&self, reference: u32) -> Option<u32> {
        self.targets.resolve(&self.token, reference)
    }
}

fn read_segment<'a>(
    ctx: &DecodeContext<'a>,
    token: &str,
    token_key: &cadmpeg_ir::ids::IdentityKey,
    version: Option<u8>,
    table: &RseRecordTable<'a>,
    epoch: Epoch,
    inventory: &mut ConstraintInventory<'a>,
) -> Result<(), CodecError> {
    let segment = Segment::new(
        token,
        version,
        table
            .records
            .iter()
            .map(|record| RecordRef {
                ordinal: record.ordinal,
                type_id: record.type_id,
                payload: record.payload,
            })
            .collect(),
    );
    // Pass 1: the node headers, with their references resolved.
    let mut partials = Vec::new();
    for record in &table.records {
        let frame = RecordRef {
            ordinal: record.ordinal,
            type_id: record.type_id,
            payload: record.payload,
        };
        if !is_node_type(frame.type_id) {
            continue;
        }
        match parse_node_header(&segment, frame, epoch) {
            Ok(partial) => partials.push(partial),
            Err(error) => {
                charge_issue(ctx, token_key.clone(), frame.ordinal, error, inventory)?;
            }
        }
    }
    // Pass 2: join the sides and holders each node references.
    let mut sides: HashMap<u32, ConstraintSide<'a>> = HashMap::new();
    let mut holders: HashMap<u32, ParameterHolder> = HashMap::new();
    for partial in &partials {
        match join_node(ctx, &segment, partial, epoch, &mut sides, &mut holders) {
            Ok(node) => {
                ctx.charge_entities(1, "admit Inventor assembly constraint")?;
                inventory.constraints.push(node);
            }
            Err(JoinError::Resource(error)) => {
                return Err(error);
            }
            Err(JoinError::Record(ordinal, error)) => {
                charge_issue(ctx, token_key.clone(), ordinal, error, inventory)?;
            }
        }
    }
    Ok(())
}

/// The failure of a node join: the record that failed to parse, or a resource
/// limit that stops the decode.
#[derive(Debug)]
enum JoinError {
    Record(u32, CodecError),
    Resource(CodecError),
}

/// The join failure of the node `ordinal` for the parse error `error`.
fn join_error(ordinal: u32, error: CodecError) -> JoinError {
    if matches!(error, CodecError::ResourceLimit(_) | CodecError::Io(_)) {
        JoinError::Resource(error)
    } else {
        JoinError::Record(ordinal, error)
    }
}

fn charge_issue(
    ctx: &DecodeContext<'_>,
    token_key: cadmpeg_ir::ids::IdentityKey,
    ordinal: u32,
    error: CodecError,
    inventory: &mut ConstraintInventory<'_>,
) -> Result<(), CodecError> {
    if matches!(error, CodecError::ResourceLimit(_) | CodecError::Io(_)) {
        return Err(error);
    }
    ctx.charge_entities(1, "admit Inventor assembly constraint issue")?;
    inventory.issues.push(RecordIssue {
        family: RecordIssueFamily::Assembly,
        segment_token: token_key,
        record_ordinal: ordinal,
        detail: crate::issue_detail(error)?,
    });
    Ok(())
}

/// Whether a type identifier is a constraint node type.
fn is_node_type(type_id: [u8; 16]) -> bool {
    type_id == CONSTRAINT_NODE_TYPE
        || type_id == CONSTRAINT_ANGLE_NODE_TYPE
        || type_id == CONSTRAINT_INSERT_NODE_TYPE
}

/// Whether a type identifier is a constraint side type.
fn is_side_type(type_id: [u8; 16]) -> bool {
    type_id == CONSTRAINT_SIDE_TYPE
        || type_id == CONSTRAINT_SIDE_TANGENT_TYPE
        || type_id == CONSTRAINT_SIDE_IMATE_TYPE
}

/// A cursor over a record payload.
struct Cursor<'a> {
    source: View<'a>,
}

impl<'a> Cursor<'a> {
    const fn new(source: View<'a>) -> Self {
        Self { source }
    }

    fn u8(&mut self, field: &'static str) -> Result<u8, CodecError> {
        crate::reader::u8(&mut self.source, field)
    }

    fn u16(&mut self, field: &'static str) -> Result<u16, CodecError> {
        crate::reader::u16(&mut self.source, field)
    }

    fn u32(&mut self, field: &'static str) -> Result<u32, CodecError> {
        crate::reader::u32(&mut self.source, field)
    }

    fn f64(&mut self, field: &'static str) -> Result<f64, CodecError> {
        let value = self
            .source
            .req_f64_le()
            .map_err(|error| error.during(field))?;
        finite(value, field)
    }

    fn skip(&mut self, len: usize, field: &'static str) -> Result<(), CodecError> {
        self.source
            .skip(len)
            .ok_or_else(|| CodecError::malformed(format_args!("truncated Inventor {field}")))
    }

    /// The offset of the next unread byte from the start of the record payload.
    fn payload_offset(&self) -> usize {
        self.source.position() - self.source.start()
    }

    /// The bytes from the cursor to the end of the payload.
    fn remaining(&mut self, field: &'static str) -> Result<View<'a>, CodecError> {
        let view = self
            .source
            .child(self.source.position(), self.source.end())
            .ok_or_else(|| {
                CodecError::malformed(format_args!("Inventor {field} range is invalid"))
            })?;
        self.source.seek(self.source.end()).ok_or_else(|| {
            CodecError::malformed(format_args!("Inventor {field} range is invalid"))
        })?;
        Ok(view)
    }
}

/// A finite f64 or a malformed error that names the field.
fn finite(value: f64, field: &'static str) -> Result<f64, CodecError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(CodecError::malformed(format_args!(
            "Inventor {field} is not finite"
        )))
    }
}

/// Reads a little-endian u16 at `offset` of the payload `view`.
fn u16_at(view: View<'_>, offset: usize, field: &'static str) -> Result<u16, CodecError> {
    let mut child = child_at(view, offset, 2, field)?;
    crate::reader::u16(&mut child, field)
}

/// Reads a little-endian u32 at `offset` of the payload `view`.
fn u32_at(view: View<'_>, offset: usize, field: &'static str) -> Result<u32, CodecError> {
    let mut child = child_at(view, offset, 4, field)?;
    crate::reader::u32(&mut child, field)
}

/// Reads a little-endian f64 at `offset` of the payload `view`.
fn f64_at(view: View<'_>, offset: usize, field: &'static str) -> Result<f64, CodecError> {
    let mut child = child_at(view, offset, 8, field)?;
    let value = child.req_f64_le().map_err(|error| error.during(field))?;
    finite(value, field)
}

/// The `len`-byte window at `offset` of the payload `view`.
fn child_at<'a>(
    view: View<'a>,
    offset: usize,
    len: usize,
    field: &'static str,
) -> Result<View<'a>, CodecError> {
    let start = view.start() + offset;
    view.child(start, start + len)
        .ok_or_else(|| CodecError::truncated(view.location_at(start), field))
}

/// Reads a counted list of record references: marker u16 2, signature u16
/// 0x3000, count u32, two metadata u32 when the count is nonzero, then the
/// references.
fn read_list(cursor: &mut Cursor<'_>, field: &'static str) -> Result<Vec<u32>, CodecError> {
    let marker = cursor.u16(field)?;
    let signature = cursor.u16(field)?;
    if marker != 2 || signature != 0x3000 {
        return Err(CodecError::malformed(format_args!(
            "Inventor {field} marker is {marker:#06x}/{signature:#06x}, expected 0x0002/0x3000"
        )));
    }
    let count = usize::try_from(cursor.u32(field)?)
        .map_err(|_| CodecError::malformed(format_args!("Inventor {field} count is too large")))?;
    if count > MAX_LIST_REFERENCES {
        return Err(CodecError::malformed(format_args!(
            "Inventor {field} count {count} exceeds {MAX_LIST_REFERENCES}"
        )));
    }
    if count != 0 {
        cursor.skip(8, field)?;
    }
    let mut references = Vec::with_capacity(count);
    for _ in 0..count {
        references.push(cursor.u32(field)?);
    }
    Ok(references)
}

/// Resolves a record reference in the segment and requires the selected
/// record to have `type_id`. A zero reference is null.
fn resolve_typed(
    segment: &Segment<'_>,
    reference: u32,
    type_id: [u8; 16],
    field: &'static str,
) -> Result<Option<u32>, CodecError> {
    if reference == 0 {
        return Ok(None);
    }
    let ordinal = segment.resolve(reference).ok_or_else(|| {
        CodecError::malformed(format_args!(
            "Inventor {field} reference {reference:#010x} selects no record"
        ))
    })?;
    let record = segment.by_ordinal.get(&ordinal).ok_or_else(|| {
        CodecError::malformed(format_args!(
            "Inventor {field} reference {reference:#010x} selects no record of the segment"
        ))
    })?;
    if record.type_id != type_id {
        return Err(CodecError::malformed(format_args!(
            "Inventor {field} reference {reference:#010x} selects an unexpected record type"
        )));
    }
    Ok(Some(ordinal))
}

/// Parses the header of a constraint node and resolves its side and holder
/// references.
fn parse_node_header<'a>(
    segment: &Segment<'a>,
    record: RecordRef<'a>,
    epoch: Epoch,
) -> Result<PartialNode<'a>, CodecError> {
    let mut cursor = Cursor::new(record.payload);
    let header_value = cursor.u32("constraint header value")?;
    let header_id = cursor.u16("constraint header id")?;
    let label_reference = cursor.u32("constraint label reference")?;
    let flags = cursor.u32("constraint flags")?;
    if epoch.node_kind_offset == 34 {
        cursor.u32("constraint header extension")?;
    }
    let owner_reference = cursor.u32("constraint owner reference")?;
    let owner = resolve_typed(
        segment,
        owner_reference,
        CONSTRAINT_FOLDER_TYPE,
        "constraint owner",
    )?;
    if owner.is_none() {
        return Err(CodecError::malformed(
            "Inventor constraint owner reference is null",
        ));
    }
    let index = cursor.u32("constraint index")?;
    let invariant = cursor.u32("constraint invariant word")?;
    let group_reference = cursor.u32("constraint group reference")?;
    let group = resolve_typed(
        segment,
        group_reference,
        CONSTRAINT_GROUP_TYPE,
        "constraint group",
    )?;
    if group.is_none() {
        return Err(CodecError::malformed(
            "Inventor constraint group reference is null",
        ));
    }
    if cursor.payload_offset() != epoch.node_kind_offset {
        return Err(CodecError::malformed(format_args!(
            "Inventor constraint header ends at byte {}, expected {}",
            cursor.payload_offset(),
            epoch.node_kind_offset
        )));
    }
    let kind = cursor.u8("constraint kind")?;
    let side_refs = read_list(&mut cursor, "constraint sides")?;
    let holder_refs = read_list(&mut cursor, "constraint parameter holders")?;
    let status = cursor.u8("constraint status")?;
    let number = cursor.u32("constraint number")?;
    let bits = cursor.u32("constraint bits")?;
    let suffix = cursor.remaining("constraint suffix")?;
    let mut side_ordinals = Vec::with_capacity(side_refs.len());
    for reference in side_refs {
        let ordinal = segment.resolve(reference).ok_or_else(|| {
            CodecError::malformed(format_args!(
                "Inventor constraint side reference {reference:#010x} selects no record"
            ))
        })?;
        side_ordinals.push(ordinal);
    }
    let mut holder_ordinals = Vec::with_capacity(holder_refs.len());
    for reference in holder_refs {
        let ordinal = segment.resolve(reference).ok_or_else(|| {
            CodecError::malformed(format_args!(
                "Inventor constraint holder reference {reference:#010x} selects no record"
            ))
        })?;
        holder_ordinals.push(ordinal);
    }
    Ok(PartialNode {
        record,
        header_value,
        header_id,
        label_reference,
        flags,
        owner_reference,
        index,
        invariant,
        group_reference,
        kind,
        side_ordinals,
        holder_ordinals,
        status,
        number,
        bits,
        suffix,
    })
}

fn join_node<'a>(
    ctx: &DecodeContext<'a>,
    segment: &Segment<'a>,
    partial: &PartialNode<'a>,
    epoch: Epoch,
    sides: &mut HashMap<u32, ConstraintSide<'a>>,
    holders: &mut HashMap<u32, ParameterHolder>,
) -> Result<ConstraintNode<'a>, JoinError> {
    let ordinal = partial.record.ordinal;
    let mut node_sides = Vec::with_capacity(partial.side_ordinals.len());
    for side_ordinal in &partial.side_ordinals {
        let side = match sides.get(side_ordinal) {
            Some(side) => side.clone(),
            None => {
                let record = *segment.by_ordinal.get(side_ordinal).ok_or_else(|| {
                    join_error(
                        ordinal,
                        CodecError::malformed(format_args!(
                            "Inventor constraint side reference selects no record {side_ordinal}"
                        )),
                    )
                })?;
                if !is_side_type(record.type_id) {
                    return Err(join_error(
                        ordinal,
                        CodecError::malformed(format_args!(
                            "Inventor constraint side reference {side_ordinal} selects an unexpected record type"
                        )),
                    ));
                }
                let parsed = parse_side(ctx, segment, record, epoch)
                    .map_err(|error| join_error(ordinal, error))?;
                sides.insert(*side_ordinal, parsed.clone());
                parsed
            }
        };
        node_sides.push(side);
    }
    let mut node_holders = Vec::with_capacity(partial.holder_ordinals.len());
    for holder_ordinal in &partial.holder_ordinals {
        let holder = match holders.get(holder_ordinal) {
            Some(holder) => holder.clone(),
            None => {
                let record = *segment.by_ordinal.get(holder_ordinal).ok_or_else(|| {
                    join_error(
                        ordinal,
                        CodecError::malformed(format_args!(
                            "Inventor constraint holder reference selects no record {holder_ordinal}"
                        )),
                    )
                })?;
                if record.type_id != PARAMETER_HOLDER_TYPE {
                    return Err(join_error(
                        ordinal,
                        CodecError::malformed(format_args!(
                            "Inventor constraint holder reference {holder_ordinal} selects an unexpected record type"
                        )),
                    ));
                }
                let parsed = parse_holder(ctx, segment, record, epoch)
                    .map_err(|error| join_error(ordinal, error))?;
                holders.insert(*holder_ordinal, parsed.clone());
                parsed
            }
        };
        node_holders.push(holder);
    }
    Ok(ConstraintNode {
        segment_token: segment.token.clone(),
        record_ordinal: ordinal,
        type_id: partial.record.type_id,
        header_value: partial.header_value,
        header_id: partial.header_id,
        label_reference: partial.label_reference,
        flags: partial.flags,
        owner_reference: partial.owner_reference,
        index: partial.index,
        invariant: partial.invariant,
        group_reference: partial.group_reference,
        kind: partial.kind,
        sides: node_sides,
        holders: node_holders,
        status: partial.status,
        number: partial.number,
        bits: partial.bits,
        suffix: partial.suffix,
    })
}

/// Parses a constraint side record: its occurrence state reference, its
/// geometry copy, and the occurrence path of the copy.
fn parse_side<'a>(
    ctx: &DecodeContext<'a>,
    segment: &Segment<'a>,
    record: RecordRef<'a>,
    epoch: Epoch,
) -> Result<ConstraintSide<'a>, CodecError> {
    let payload = record.payload;
    if payload.window().len() < 18 {
        return Err(CodecError::malformed(format_args!(
            "Inventor constraint side record is {} bytes, expected at least 18",
            payload.window().len()
        )));
    }
    let mut cursor = Cursor::new(payload);
    let header_value = cursor.u32("constraint side header value")?;
    let header_id = cursor.u16("constraint side header id")?;
    let occurrence_reference = cursor.u32("constraint side occurrence reference")?;
    let copy_reference = cursor.u32("constraint side copy reference")?;
    cursor.u32("constraint side state word")?;
    let suffix = cursor.remaining("constraint side suffix")?;
    // The occurrence state record the reference selects; zero reference means
    // the side names no occurrence.
    let occurrence_ordinal = resolve_typed(
        segment,
        occurrence_reference,
        super::OCCURRENCE_GROUNDING_TYPE,
        "constraint side occurrence",
    )?;
    // The geometry copy and its context path.
    let copy_ordinal = segment.resolve(copy_reference).ok_or_else(|| {
        CodecError::malformed(format_args!(
            "Inventor constraint side copy reference {copy_reference:#010x} selects no record"
        ))
    })?;
    let copy_record = segment.by_ordinal.get(&copy_ordinal).ok_or_else(|| {
        CodecError::malformed(format_args!(
            "Inventor constraint side copy reference {copy_reference:#010x} selects no record of the segment"
        ))
    })?;
    let copy_payload = copy_record.payload;
    if copy_payload.window().len() < epoch.copy_context_offset + 4 {
        return Err(CodecError::malformed(format_args!(
            "Inventor geometry copy record is {} bytes, too short for its header",
            copy_payload.window().len()
        )));
    }
    let context_reference = u32_at(
        copy_payload,
        epoch.copy_context_offset,
        "geometry copy context",
    )?;
    let (path, levels) = match resolve_typed(
        segment,
        context_reference,
        CONTEXT_TYPE,
        "geometry copy context",
    )? {
        None => (Vec::new(), None),
        Some(context_ordinal) => {
            let context = segment.by_ordinal.get(&context_ordinal).ok_or_else(|| {
                CodecError::malformed("Inventor geometry copy context selects no record")
            })?;
            read_context(ctx, context.payload)?
        }
    };
    let geometry = parse_copy(copy_record.type_id, copy_payload, epoch)?;
    Ok(ConstraintSide {
        segment_token: segment.token.clone(),
        type_id: record.type_id,
        header_value,
        header_id,
        occurrence_reference,
        occurrence_ordinal,
        copy_reference,
        copy_ordinal,
        copy_type_id: copy_record.type_id,
        copy_payload,
        path,
        levels,
        geometry,
        suffix,
    })
}

/// Reads the occurrence path text of a context record: the counted UTF-16LE
/// label `DCx` and the counted UTF-16LE path that follows it, whose
/// occurrence ids are joined by `:`.
pub(crate) fn read_context_path(
    ctx: &DecodeContext<'_>,
    payload: View<'_>,
) -> Result<Vec<u32>, CodecError> {
    Ok(read_context(ctx, payload)?.0)
}

/// The occurrence path of a context record and, when the tail matches, the
/// level matrices that place each step after the first.
fn read_context(
    ctx: &DecodeContext<'_>,
    payload: View<'_>,
) -> Result<(Vec<u32>, Option<Vec<CompactMatrix>>), CodecError> {
    let bytes = payload.window();
    let needle = b"D\x00C\x00x\x00";
    let end = bytes
        .len()
        .checked_sub(needle.len())
        .ok_or_else(|| CodecError::malformed("Inventor context record stores no \"DCx\" label"))?;
    let mut at = None;
    for start in 4..=end {
        if &bytes[start..start + needle.len()] == needle {
            at = Some(start);
            break;
        }
    }
    let at =
        at.ok_or_else(|| CodecError::malformed("Inventor context record stores no \"DCx\" label"))?;
    let label_count = u32_at(payload, at - 4, "context label count")?;
    if label_count != 3 {
        return Err(CodecError::malformed(format_args!(
            "Inventor context label count is {label_count}, expected 3"
        )));
    }
    let count = usize::try_from(u32_at(payload, at + needle.len(), "context path count")?)
        .map_err(|_| CodecError::malformed("Inventor context path count is too large"))?;
    if count > MAX_TEXT_UNITS {
        return Err(CodecError::malformed(format_args!(
            "Inventor context path count {count} exceeds {MAX_TEXT_UNITS}"
        )));
    }
    let text_at = at + needle.len() + 4;
    let mut text_view = child_at(payload, text_at, 2 * count, "context path")?;
    let text = crate::reader::utf16_text(
        ctx,
        &mut text_view,
        count,
        "context path",
        "retain Inventor assembly constraint path",
    )?;
    let mut path = Vec::new();
    if !text.is_empty() {
        for part in text.split(':') {
            let id = part.parse::<u32>().map_err(|_| {
                CodecError::malformed(format_args!(
                    "Inventor context path id {part:?} is not an integer"
                ))
            })?;
            path.push(id);
        }
    }
    let levels = context_levels(payload, text_at + 2 * count, path.len());
    Ok((path, levels))
}

/// The level matrices of a context tail, or `None` when the tail is absent
/// or does not match. A one-step path that stores a single identity matrix
/// yields an empty list: that matrix is not a placement.
fn context_levels(payload: View<'_>, tail_at: usize, steps: usize) -> Option<Vec<CompactMatrix>> {
    let tail_len = payload.window().len().checked_sub(tail_at)?;
    if tail_len < 22 {
        return None;
    }
    if u16_at(payload, tail_at, "context tail version").ok()? != 1 {
        return None;
    }
    if u32_at(payload, tail_at.checked_add(10)?, "context tail word").ok()? != 0 {
        return None;
    }
    let list_at = tail_at.checked_add(14)?;
    if u16_at(payload, list_at, "context tail list marker").ok()? != 2
        || u16_at(
            payload,
            list_at.checked_add(2)?,
            "context tail list signature",
        )
        .ok()?
            != 0x3000
    {
        return None;
    }
    let list_count =
        usize::try_from(u32_at(payload, list_at.checked_add(4)?, "context tail list count").ok()?)
            .ok()?;
    if list_count > MAX_LIST_REFERENCES {
        return None;
    }
    let mut cursor: usize = 22;
    if list_count != 0 {
        cursor = cursor.checked_add(8)?;
    }
    let mut matrices = Vec::with_capacity(list_count);
    for _ in 0..list_count {
        let (matrix, next) = read_compact_matrix(payload, tail_at.checked_add(cursor)?)?;
        matrices.push(matrix);
        cursor = next.checked_sub(tail_at)?;
    }
    let trailer_at = tail_at.checked_add(cursor)?;
    if trailer_at.checked_add(1)? != payload.window().len() {
        return None;
    }
    let mut trailer = child_at(payload, trailer_at, 1, "context tail trailer").ok()?;
    if !matches!(
        crate::reader::u8(&mut trailer, "context tail trailer").ok(),
        Some(0 | 1)
    ) {
        return None;
    }
    // An empty path has no later step. That is not a matrix count.
    let expected = steps.checked_sub(1)?;
    if list_count == expected {
        return Some(matrices);
    }
    if steps == 1 && matrices.len() == 1 && is_identity(&matrices[0]) {
        return Some(Vec::new());
    }
    None
}

/// A compact matrix at `offset`, and the offset of the byte after it.
fn read_compact_matrix(payload: View<'_>, offset: usize) -> Option<(CompactMatrix, usize)> {
    let value_mask = u16_at(payload, offset, "compact matrix value mask").ok()?;
    let zero_mask = u16_at(payload, offset.checked_add(2)?, "compact matrix zero mask").ok()?;
    let explicit = (0..16)
        .filter(|index| {
            let bit = 1u16 << index;
            value_mask & bit == 0 && zero_mask & bit == 0
        })
        .count();
    let cursor = offset.checked_add(4)?;
    let end = cursor.checked_add(explicit.checked_mul(8)?)?;
    if end > payload.window().len() {
        return None;
    }
    let mut next = 0;
    let matrix = CompactMatrix::try_new(value_mask, zero_mask, |_index| {
        let start = cursor + next;
        next += 8;
        let value = f64_at(payload, start, "compact matrix cell")?;
        FiniteReal::new(value)
            .ok_or_else(|| CodecError::malformed("Inventor compact matrix cell is not finite"))
    })
    .ok()?;
    if matrix.rows()[3] != [0.0, 0.0, 0.0, 1.0] {
        return None;
    }
    Some((matrix, end))
}

fn is_identity(matrix: &CompactMatrix) -> bool {
    matrix.rows()
        == [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ]
}

/// Parses a parameter holder record and the parameter record it binds.
fn parse_holder<'a>(
    ctx: &DecodeContext<'a>,
    segment: &Segment<'a>,
    record: RecordRef<'a>,
    epoch: Epoch,
) -> Result<ParameterHolder, CodecError> {
    let payload = record.payload;
    if payload.window().len() < 16 {
        return Err(CodecError::malformed(format_args!(
            "Inventor parameter holder record is {} bytes, expected at least 16",
            payload.window().len()
        )));
    }
    let mut cursor = Cursor::new(payload);
    cursor.u32("parameter holder header value")?;
    cursor.u16("parameter holder header id")?;
    let role = cursor.u16("parameter holder role")?;
    let parameter_reference = cursor.u32("parameter holder parameter reference")?;
    cursor.u32("parameter holder state word")?;
    let parameter_ordinal = resolve_typed(
        segment,
        parameter_reference,
        ASSEMBLY_PARAMETER_TYPE,
        "parameter holder parameter",
    )?
    .ok_or_else(|| {
        CodecError::malformed("Inventor parameter holder parameter reference is null")
    })?;
    let parameter_record = *segment.by_ordinal.get(&parameter_ordinal).ok_or_else(|| {
        CodecError::malformed("Inventor parameter holder parameter selects no record")
    })?;
    let parameter = parse_parameter(ctx, segment, parameter_record, epoch)?;
    Ok(ParameterHolder { role, parameter })
}

/// Parses an assembly parameter record: its name, its unit and formula
/// references, and its nominal and stored values.
fn parse_parameter(
    ctx: &DecodeContext<'_>,
    segment: &Segment<'_>,
    record: RecordRef<'_>,
    epoch: Epoch,
) -> Result<AssemblyParameter, CodecError> {
    let payload = record.payload;
    let name_offset = epoch.parameter_name_offset;
    if payload.window().len() < name_offset + 4 {
        return Err(CodecError::malformed(format_args!(
            "Inventor parameter record is {} bytes, too short for its name",
            payload.window().len()
        )));
    }
    let count = usize::try_from(u32_at(payload, name_offset, "parameter name count")?)
        .map_err(|_| CodecError::malformed("Inventor parameter name count is too large"))?;
    if count > MAX_TEXT_UNITS || name_offset + 4 + 2 * count + 28 > payload.window().len() {
        return Err(CodecError::malformed(format_args!(
            "Inventor parameter name count {count} does not fit the record"
        )));
    }
    let mut name_view = child_at(payload, name_offset + 4, 2 * count, "parameter name")?;
    let name = crate::reader::utf16_text(
        ctx,
        &mut name_view,
        count,
        "parameter name",
        "retain Inventor assembly constraint parameter name",
    )?;
    let fields = name_offset + 4 + 2 * count;
    let unit_reference = u32_at(payload, fields + 4, "parameter unit reference")?;
    let formula_reference = u32_at(payload, fields + 8, "parameter formula reference")?;
    let nominal = f64_at(payload, fields + 12, "parameter nominal value")?;
    let value = f64_at(payload, fields + 20, "parameter value")?;
    // The unit reference selects the unit record of the parameter.
    let unit = resolve_typed(
        segment,
        unit_reference,
        PARAMETER_UNIT_TYPE,
        "parameter unit",
    )?;
    if unit.is_none() {
        return Err(CodecError::malformed(
            "Inventor parameter unit reference is null",
        ));
    }
    Ok(AssemblyParameter {
        name,
        nominal,
        value,
        unit_reference,
        formula_reference,
    })
}

/// Parses the geometry of a copy record. A copy whose type the reader does
/// not decode stays unread. A tail-anchored copy stores its geometry in the
/// last bytes of the record; the tail starts at or after the copy data
/// offset, so a short record cannot overlap the header words with its
/// geometry.
fn parse_copy(
    type_id: [u8; 16],
    payload: View<'_>,
    epoch: Epoch,
) -> Result<GeometryCopy, CodecError> {
    let len = payload.window().len();
    let data_offset = epoch.copy_data_offset();
    let triple = |offset: usize, field: &'static str| -> Result<[f64; 3], CodecError> {
        Ok([
            f64_at(payload, offset, field)?,
            f64_at(payload, offset + 8, field)?,
            f64_at(payload, offset + 16, field)?,
        ])
    };
    if type_id == COPY_PLANE_TYPE {
        if len < data_offset + 72 {
            return Err(CodecError::malformed(format_args!(
                "Inventor plane copy is {len} bytes, too short for its header and 72-byte tail"
            )));
        }
        Ok(GeometryCopy::Plane {
            origin: triple(len - 72, "plane origin")?,
            u: triple(len - 48, "plane u axis")?,
            v: triple(len - 24, "plane v axis")?,
        })
    } else if type_id == COPY_LINE_TYPE {
        let mut cursor = Cursor::new(payload);
        cursor.skip(epoch.copy_data_offset(), "line copy header")?;
        read_list(&mut cursor, "line copy list")?;
        let point = [
            cursor.f64("line point")?,
            cursor.f64("line point")?,
            cursor.f64("line point")?,
        ];
        let direction = [
            cursor.f64("line direction")?,
            cursor.f64("line direction")?,
            cursor.f64("line direction")?,
        ];
        cursor.skip(1, "line copy trailer")?;
        if cursor.payload_offset() != len {
            return Err(CodecError::malformed(format_args!(
                "Inventor line copy stores {} trailing bytes",
                len - cursor.payload_offset()
            )));
        }
        Ok(GeometryCopy::Line { point, direction })
    } else if type_id == COPY_DIRECTION_TYPE {
        if len < data_offset + 24 {
            return Err(CodecError::malformed(format_args!(
                "Inventor direction copy is {len} bytes, too short for its header and 24-byte tail"
            )));
        }
        Ok(GeometryCopy::Direction {
            direction: triple(len - 24, "direction")?,
        })
    } else if type_id == COPY_POINT_TYPE {
        let mut cursor = Cursor::new(payload);
        cursor.skip(epoch.copy_data_offset(), "point copy header")?;
        let point = [
            cursor.f64("point")?,
            cursor.f64("point")?,
            cursor.f64("point")?,
        ];
        read_list(&mut cursor, "point copy first list")?;
        read_list(&mut cursor, "point copy second list")?;
        if cursor.payload_offset() != len {
            return Err(CodecError::malformed(format_args!(
                "Inventor point copy stores {} trailing bytes",
                len - cursor.payload_offset()
            )));
        }
        Ok(GeometryCopy::Point { point })
    } else if type_id == COPY_CIRCLE_TYPE {
        if len < data_offset + 100 {
            return Err(CodecError::malformed(format_args!(
                "Inventor circle copy is {len} bytes, too short for its header and 100-byte tail"
            )));
        }
        Ok(GeometryCopy::Circle {
            centre: triple(len - 100, "circle centre")?,
            normal: triple(len - 76, "circle normal")?,
            major: triple(len - 52, "circle major direction")?,
            radius: f64_at(payload, len - 28, "circle radius")?,
        })
    } else if type_id == COPY_CYLINDER_TYPE {
        if len < data_offset + 128 {
            return Err(CodecError::malformed(format_args!(
                "Inventor cylinder copy is {len} bytes, too short for its header and 128-byte tail"
            )));
        }
        Ok(GeometryCopy::Cylinder {
            radius: f64_at(payload, len - 128, "cylinder radius")?,
            point: triple(len - 120, "cylinder point")?,
            axis: triple(len - 96, "cylinder axis")?,
        })
    } else if type_id == COPY_FRAME_TYPE {
        // A frame that does not fill the record, or whose matrix is not a
        // placement, stays unread. The node itself still parses.
        match read_compact_matrix(payload, data_offset) {
            Some((matrix, end)) if end == len => {
                let rows = matrix.rows();
                Ok(GeometryCopy::Frame {
                    origin: [rows[0][3], rows[1][3], rows[2][3]],
                    x_axis: [rows[0][0], rows[1][0], rows[2][0]],
                    y_axis: [rows[0][1], rows[1][1], rows[2][1]],
                    z_axis: [rows[0][2], rows[1][2], rows[2][2]],
                })
            }
            _ => Ok(GeometryCopy::Unread),
        }
    } else {
        Ok(GeometryCopy::Unread)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::test_fixtures::{push_u16, push_u32, push_utf16};
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};

    fn push_f64(bytes: &mut Vec<u8>, value: f64) {
        bytes.extend_from_slice(&value.to_le_bytes());
    }

    /// The reference that selects the record at `position` of the segment.
    fn reference(position: u32) -> u32 {
        0x8000_0000 | (position + 1)
    }

    fn context(path: &str) -> Vec<u8> {
        let mut bytes = vec![0u8; 8];
        push_utf16(&mut bytes, "DCx");
        push_utf16(&mut bytes, path);
        bytes
    }

    /// A plane copy of `len` bytes whose context reference selects
    /// `context_ordinal` and whose last 72 bytes are origin, u, v.
    fn plane_copy(
        len: usize,
        context_ordinal: u32,
        origin: [f64; 3],
        u: [f64; 3],
        v: [f64; 3],
        epoch: Epoch,
    ) -> Vec<u8> {
        let mut bytes = vec![0u8; len];
        bytes[epoch.copy_context_offset..epoch.copy_context_offset + 4]
            .copy_from_slice(&reference(context_ordinal).to_le_bytes());
        let mut at = len - 72;
        for value in origin.into_iter().chain(u).chain(v) {
            bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
            at += 8;
        }
        bytes
    }

    #[test]
    fn epoch_offsets_follow_the_save_major() {
        assert_eq!(Epoch::of(None), None);
        assert_eq!(Epoch::of(Some(14)), None);
        assert_eq!(Epoch::of(Some(32)), None);
        let first = Epoch::of(Some(15)).expect("epoch of major 15");
        assert_eq!(
            (
                first.copy_context_offset,
                first.node_kind_offset,
                first.parameter_name_offset,
                first.copy_trailing_words
            ),
            (26, 30, 22, 1)
        );
        let last_of_first = Epoch::of(Some(22)).expect("epoch of major 22");
        assert_eq!(last_of_first.copy_trailing_words, 2);
        assert_eq!(
            (
                last_of_first.copy_context_offset,
                last_of_first.node_kind_offset,
                last_of_first.parameter_name_offset
            ),
            (26, 30, 22)
        );
        let second = Epoch::of(Some(23)).expect("epoch of major 23");
        assert_eq!(
            (
                second.copy_context_offset,
                second.node_kind_offset,
                second.parameter_name_offset
            ),
            (30, 30, 26)
        );
        let third = Epoch::of(Some(25)).expect("epoch of major 25");
        assert_eq!(
            (
                third.copy_context_offset,
                third.node_kind_offset,
                third.parameter_name_offset
            ),
            (34, 30, 30)
        );
        let fourth = Epoch::of(Some(28)).expect("epoch of major 28");
        assert_eq!(
            (
                fourth.copy_context_offset,
                fourth.node_kind_offset,
                fourth.parameter_name_offset
            ),
            (38, 34, 34)
        );
        assert_eq!(Epoch::of(Some(31)), Some(fourth));
    }

    #[test]
    fn a_mate_node_joins_its_sides_copy_paths_and_value_parameter() {
        let epoch = Epoch::of(Some(22)).expect("epoch");
        // The records of one segment, by block ordinal.
        let mut records: Vec<([u8; 16], Vec<u8>)> = Vec::new();
        records.push((CONSTRAINT_FOLDER_TYPE, Vec::new())); // 0 owner folder
        records.push((CONSTRAINT_GROUP_TYPE, Vec::new())); // 1 group
        records.push((super::super::OCCURRENCE_GROUNDING_TYPE, vec![0u8; 12])); // 2 state
        records.push((super::super::OCCURRENCE_GROUNDING_TYPE, vec![0u8; 12])); // 3 state
        records.push((CONTEXT_TYPE, context("1"))); // 4 context of side 1
        records.push((CONTEXT_TYPE, context("2"))); // 5 context of side 2
        records.push((PARAMETER_UNIT_TYPE, Vec::new())); // 6 unit
        records.push((ASSEMBLY_PARAMETER_TYPE, {
            // 7 parameter: name at offset 22, then the value fields
            let mut bytes = vec![0u8; 22];
            push_utf16(&mut bytes, "V");
            push_u32(&mut bytes, 0);
            push_u32(&mut bytes, reference(6));
            push_u32(&mut bytes, 0);
            push_f64(&mut bytes, 0.0);
            push_f64(&mut bytes, 0.5);
            bytes
        }));
        records.push((PARAMETER_HOLDER_TYPE, {
            // 8 holder: role value-length, parameter reference
            let mut bytes = Vec::new();
            push_u32(&mut bytes, 0);
            push_u16(&mut bytes, 3);
            push_u16(&mut bytes, ROLE_LENGTH);
            push_u32(&mut bytes, reference(7));
            push_u32(&mut bytes, 0);
            bytes
        }));
        records.push((CONSTRAINT_SIDE_TYPE, {
            // 9 side 1: occurrence state 2, plane copy 11
            let mut bytes = Vec::new();
            push_u32(&mut bytes, 0);
            push_u16(&mut bytes, 7);
            push_u32(&mut bytes, reference(2));
            push_u32(&mut bytes, reference(11));
            push_u32(&mut bytes, 0);
            bytes
        }));
        records.push((CONSTRAINT_SIDE_TYPE, {
            // 10 side 2: occurrence state 3, plane copy 12
            let mut bytes = Vec::new();
            push_u32(&mut bytes, 0);
            push_u16(&mut bytes, 7);
            push_u32(&mut bytes, reference(3));
            push_u32(&mut bytes, reference(12));
            push_u32(&mut bytes, 0);
            bytes
        }));
        records.push((
            COPY_PLANE_TYPE,
            plane_copy(
                110,
                4,
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                epoch,
            ),
        )); // 11
        records.push((
            COPY_PLANE_TYPE,
            plane_copy(
                110,
                5,
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                epoch,
            ),
        )); // 12
        records.push((CONSTRAINT_NODE_TYPE, {
            // 13 node: mate, sides 9 and 10, holder 8
            let mut bytes = Vec::new();
            push_u32(&mut bytes, 0);
            push_u16(&mut bytes, 9);
            push_u32(&mut bytes, 0);
            push_u32(&mut bytes, 0);
            push_u32(&mut bytes, reference(0));
            push_u32(&mut bytes, 0);
            push_u32(&mut bytes, 0xFFFF_FFFF);
            push_u32(&mut bytes, reference(1));
            bytes.push(KIND_MATE);
            push_u16(&mut bytes, 2);
            push_u16(&mut bytes, 0x3000);
            push_u32(&mut bytes, 2);
            push_u32(&mut bytes, 0);
            push_u32(&mut bytes, 0);
            push_u32(&mut bytes, reference(9));
            push_u32(&mut bytes, reference(10));
            push_u16(&mut bytes, 2);
            push_u16(&mut bytes, 0x3000);
            push_u32(&mut bytes, 1);
            push_u32(&mut bytes, 0);
            push_u32(&mut bytes, 0);
            push_u32(&mut bytes, reference(8));
            bytes.push(0);
            push_u32(&mut bytes, 1);
            push_u32(&mut bytes, 0);
            bytes.push(3);
            bytes
        }));
        let by_ordinal: HashMap<u32, RecordRef<'_>> = records
            .iter()
            .enumerate()
            .map(|(ordinal, (type_id, payload))| {
                let ordinal = u32::try_from(ordinal).expect("record ordinal fits u32");
                (
                    ordinal,
                    RecordRef {
                        ordinal,
                        type_id: *type_id,
                        payload: View::over_retained(payload),
                    },
                )
            })
            .collect();
        let mut targets = RecordReferenceTargets::default();
        let count = u32::try_from(records.len()).expect("record count fits u32");
        targets.count_segment("t", (0..count).collect::<Vec<_>>());
        let segment = Segment {
            token: "t".to_owned(),
            targets,
            by_ordinal,
        };
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        let node_ref = segment.by_ordinal[&13];
        let partial = parse_node_header(&segment, node_ref, epoch).expect("node header");
        assert_eq!(partial.kind, KIND_MATE);
        assert_eq!(partial.side_ordinals, vec![9, 10]);
        assert_eq!(partial.holder_ordinals, vec![8]);
        assert_eq!(partial.suffix.window(), &[3]);
        let node = join_node(
            &ctx,
            &segment,
            &partial,
            epoch,
            &mut HashMap::new(),
            &mut HashMap::new(),
        )
        .expect("joined node");
        assert_eq!(node.kind, KIND_MATE);
        assert_eq!(node.sides.len(), 2);
        assert_eq!(node.sides[0].path, vec![1]);
        assert_eq!(node.sides[1].path, vec![2]);
        assert_eq!(node.sides[0].occurrence_ordinal, Some(2));
        match &node.sides[0].geometry {
            GeometryCopy::Plane { origin, u, v } => {
                assert_eq!(*origin, [0.0, 0.0, 0.0]);
                assert_eq!(*u, [1.0, 0.0, 0.0]);
                assert_eq!(*v, [0.0, 1.0, 0.0]);
            }
            other => panic!("plane copy expected, got {other:?}"),
        }
        let value = node.value(ROLE_LENGTH).expect("value parameter");
        assert_eq!(value.name, "V");
        assert_eq!(value.value, 0.5);
        assert!(!node.has_limits());
        assert!(!node.suppressed());
    }

    #[test]
    fn a_tail_anchored_copy_overlapping_its_header_is_refused() {
        let epoch = Epoch::of(Some(22)).expect("epoch");
        // The header of a major-22 copy ends at byte 38. A plane copy shorter
        // than 38 + 72 would read its context word and trailing words as
        // geometry.
        let short = vec![0u8; 100];
        assert!(parse_copy(COPY_PLANE_TYPE, View::over_retained(&short), epoch).is_err());
        let short = vec![0u8; 60];
        assert!(parse_copy(COPY_DIRECTION_TYPE, View::over_retained(&short), epoch).is_err());
        let short = vec![0u8; 130];
        assert!(parse_copy(COPY_CIRCLE_TYPE, View::over_retained(&short), epoch).is_err());
        let short = vec![0u8; 160];
        assert!(parse_copy(COPY_CYLINDER_TYPE, View::over_retained(&short), epoch).is_err());
        // A copy whose tail starts exactly at the copy data offset is read.
        let exact = vec![0u8; 38 + 24];
        assert!(parse_copy(COPY_DIRECTION_TYPE, View::over_retained(&exact), epoch).is_ok());
    }

    #[test]
    fn a_circle_copy_reads_its_radius_before_the_two_angles() {
        let epoch = Epoch::of(Some(22)).expect("epoch");
        // The last 100 bytes are the centre, the normal, the major direction,
        // the radius, the start angle, the end angle, and a state word. The
        // values differ so a shifted radius offset cannot pass.
        let mut bytes = vec![0u8; 38 + 100];
        let mut at = bytes.len() - 100;
        for value in [
            1.0f64, 2.0, 3.0, // centre
            0.0, 0.0, 1.0, // normal
            1.0, 0.0, 0.0, // major direction
            2.5, // radius
            -3.0, 3.0, // start and end angle
        ] {
            bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
            at += 8;
        }
        bytes[at..at + 4].copy_from_slice(&7u32.to_le_bytes());
        let GeometryCopy::Circle {
            centre,
            normal,
            major,
            radius,
        } = parse_copy(COPY_CIRCLE_TYPE, View::over_retained(&bytes), epoch).expect("circle copy")
        else {
            panic!("circle copy expected")
        };
        assert_eq!(centre, [1.0, 2.0, 3.0]);
        assert_eq!(normal, [0.0, 0.0, 1.0]);
        assert_eq!(major, [1.0, 0.0, 0.0]);
        assert_eq!(radius, 2.5);
    }

    #[test]
    fn a_segment_without_a_registry_join_resolves_references_as_current() {
        // Records at block ordinals 2, 5, and 9: the stored positions differ
        // from the block ordinals.
        let records = [2u32, 5, 9]
            .map(|ordinal| RecordRef {
                ordinal,
                type_id: CONSTRAINT_SIDE_TYPE,
                payload: View::over_retained(&[]),
            })
            .to_vec();
        // A segment with no registry join resolves index 3 to block ordinal 2.
        let segment = Segment::new("t", None, records.clone());
        assert_eq!(segment.resolve(0x8000_0003), Some(2));
        // A segment of major version 15 counts stored records: index 3 selects
        // the third stored record, at block ordinal 9.
        let counted = Segment::new("t", Some(15), records);
        assert_eq!(counted.resolve(0x8000_0003), Some(9));
    }

    #[test]
    fn a_bad_list_marker_and_a_missing_context_label_are_refused() {
        let epoch = Epoch::of(Some(22)).expect("epoch");
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        // A context record without the "DCx" label.
        let payload = View::over_retained(&[0u8; 16]);
        assert!(read_context_path(&ctx, payload).is_err());
        // A list whose marker is not 2/0x3000.
        let mut bytes = Vec::new();
        push_u16(&mut bytes, 1);
        push_u16(&mut bytes, 0x3000);
        push_u32(&mut bytes, 0);
        let mut cursor = Cursor::new(View::over_retained(&bytes));
        assert!(read_list(&mut cursor, "test list").is_err());
        // A node header whose owner reference selects no folder record.
        let mut bytes = Vec::new();
        push_u32(&mut bytes, 0);
        push_u16(&mut bytes, 9);
        push_u32(&mut bytes, 0);
        push_u32(&mut bytes, 0);
        push_u32(&mut bytes, reference(0));
        let segment = Segment {
            token: "t".to_owned(),
            targets: RecordReferenceTargets::default(),
            by_ordinal: HashMap::new(),
        };
        let record = RecordRef {
            ordinal: 0,
            type_id: CONSTRAINT_NODE_TYPE,
            payload: View::over_retained(&bytes),
        };
        assert!(parse_node_header(&segment, record, epoch).is_err());
    }

    fn push_context_tail(bytes: &mut Vec<u8>, matrices: &[(u16, u16, &[f64])], trailer: u8) {
        push_u16(bytes, 1);
        push_u32(bytes, 0);
        push_u32(bytes, 0);
        push_u32(bytes, 0);
        push_u16(bytes, 2);
        push_u16(bytes, 0x3000);
        push_u32(bytes, u32::try_from(matrices.len()).expect("matrix count"));
        if !matrices.is_empty() {
            push_u32(bytes, 1);
            push_u32(bytes, 0x1000_0000);
        }
        for (ones, zeros, explicit) in matrices {
            push_u16(bytes, *ones);
            push_u16(bytes, *zeros);
            for value in *explicit {
                push_f64(bytes, *value);
            }
        }
        bytes.push(trailer);
    }

    #[test]
    fn a_context_tail_stores_one_matrix_per_later_step() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        let mut bytes = context("1:9");
        // A 1 cm translation on x. Cell (0, 3) is explicit; the diagonal is 1.
        push_context_tail(&mut bytes, &[(0x8421, 0x7bd6, &[1.0])], 1);
        let (path, levels) = read_context(&ctx, View::over_retained(&bytes)).expect("context path");
        assert_eq!(path, [1, 9]);
        let levels = levels.expect("level matrix");
        assert_eq!(levels.len(), 1);
        assert_eq!(levels[0].rows()[0][3], 1.0);
        // A tail the reader does not accept keeps the path and no matrices.
        let bare = context("4");
        let (path, levels) = read_context(&ctx, View::over_retained(&bare)).expect("bare context");
        assert_eq!(path, [4]);
        assert!(levels.is_none());
        // One identity matrix on a one-step path is not a placement.
        let mut identity = context("4");
        push_context_tail(&mut identity, &[(0x8421, 0x7bde, &[])], 0);
        let (path, levels) =
            read_context(&ctx, View::over_retained(&identity)).expect("identity tail");
        assert_eq!(path, [4]);
        assert_eq!(levels.expect("ignored identity").len(), 0);
    }

    #[test]
    fn a_frame_copy_is_the_matrix_at_the_copy_data_offset() {
        let epoch = Epoch::of(Some(29)).expect("epoch");
        let mut bytes = vec![0u8; epoch.copy_data_offset()];
        push_u16(&mut bytes, 0x8421);
        push_u16(&mut bytes, 0x7bde);
        let GeometryCopy::Frame {
            origin,
            x_axis,
            y_axis,
            z_axis,
        } = parse_copy(COPY_FRAME_TYPE, View::over_retained(&bytes), epoch).expect("frame")
        else {
            panic!("frame copy expected")
        };
        assert_eq!(origin, [0.0, 0.0, 0.0]);
        assert_eq!(x_axis, [1.0, 0.0, 0.0]);
        assert_eq!(y_axis, [0.0, 1.0, 0.0]);
        assert_eq!(z_axis, [0.0, 0.0, 1.0]);
        bytes.push(0);
        assert!(matches!(
            parse_copy(COPY_FRAME_TYPE, View::over_retained(&bytes), epoch).expect("unread"),
            GeometryCopy::Unread
        ));
    }
}
