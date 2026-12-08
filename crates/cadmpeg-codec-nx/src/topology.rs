// SPDX-License-Identifier: Apache-2.0
//! Parse supported fixed-record Parasolid topology.
//!
//! [`Graph`] indexes records by type and stream-scoped XMT identifier. Record
//! offsets connect nodes to carriers returned by [`crate::geometry`] and
//! [`crate::nurbs`]. The parser covers the fixed-record families used by the
//! crate's B-rep reconstruction; unsupported framing and record types are absent
//! from the graph.

#![deny(clippy::disallowed_methods)]

use crate::framing::node_kind::NodeKind;
use cadmpeg_core::decode::View;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::Sense;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_parasolid::pointer;
use cadmpeg_parasolid::topology::fin::{FinForm, FinLinks};
use cadmpeg_parasolid::xmt::{NonNullXmt, XmtTarget};
use std::collections::{BTreeMap, BTreeSet};

use crate::framing::{
    fixed_record_boundary, fixed_record_candidates as framed_record_candidates, read_sequence_at,
    read_xmt, scanned_record_end, skip_sequence_at,
};
use crate::vec3_at::vec3_be_at;
pub(crate) mod trimmed_curve_state;
use trimmed_curve_state::TrimmedCurveState;
pub(crate) mod blend_surface_state;
use blend_surface_state::BlendSurfaceState;
pub(crate) mod offset_surface_state;
use offset_surface_state::OffsetSurfaceState;
pub(crate) mod surface_curve_state;
use surface_curve_state::SurfaceCurveState;

mod primary_edges;
use primary_edges::PrimaryFrames;

// resource-cap: MAX_MASKED_ATTRIBUTE_RECORD_BYTES = 2
const MAX_MASKED_ATTRIBUTE_RECORD_BYTES: usize = 16_384;

/// Type-38 first-use edit adding the support-UV `intersection_data` pointer.
/// The terminal ASCII `Z` ends the declaration; index data follows it.
pub(crate) const TYPE_38_SCHEMA_HEADER: &[u8] = &[
    0x00, 0x26, 0x0c, 0x43, 0x43, 0x43, 0x43, 0x43, 0x43, 0x43, 0x43, 0x43, 0x43, 0x43, 0x41, 0x11,
    0x69, 0x6e, 0x74, 0x65, 0x72, 0x73, 0x65, 0x63, 0x74, 0x69, 0x6f, 0x6e, 0x5f, 0x64, 0x61, 0x74,
    0x61, 0x00, 0xcc, 0x00, 0x01, 0x5a,
];

/// Return whether the complete type-38 schema header starts at `offset`.
pub(crate) fn intersection_data_schema_header_at(stream: &[u8], offset: usize) -> bool {
    offset
        .checked_add(TYPE_38_SCHEMA_HEADER.len())
        .and_then(|end| stream.get(offset..end))
        == Some(TYPE_38_SCHEMA_HEADER)
}

/// Return the offset of the first complete type-38 schema header in `stream`.
pub(crate) fn intersection_data_declaration(stream: &[u8]) -> Option<usize> {
    stream
        .windows(TYPE_38_SCHEMA_HEADER.len())
        .position(|window| window == TYPE_38_SCHEMA_HEADER)
}

/// A supported fixed-record node with its XMT identifier and source offset.
#[derive(Debug, Clone)]
pub(crate) struct Node {
    /// Parasolid node type.
    kind: NodeKind,
    /// Stream-scoped XMT identifier.
    xmt: NonNullXmt,
    /// Checked source span in the inflated stream.
    pos: usize,
    end: usize,
    shift: usize,
    bytes: Vec<u8>,
}

/// Decoded fields needed from a sequentially framed FACE record.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FaceFields {
    /// Attribute-list reference.
    pub(crate) attributes: Option<XmtTarget>,
    /// Face tolerance in Parasolid metres.
    tolerance: FiniteReal,
    /// Next face in the owning shell, or the null reference.
    next_face: Option<XmtTarget>,
    /// First loop reference.
    pub(crate) loop_xmt: Option<XmtTarget>,
    /// Owning shell reference.
    pub(crate) shell: Option<XmtTarget>,
    /// Surface-carrier reference.
    pub(crate) surface: Option<XmtTarget>,
    /// Decoded orientation.
    pub(crate) sense: Sense,
}

/// Decoded fields needed from a sequentially framed EDGE record.
#[derive(Debug, Clone, Copy)]
pub(crate) struct EdgeFields {
    /// Attribute-list reference.
    pub(crate) attributes: Option<XmtTarget>,
    /// Edge tolerance in Parasolid metres.
    tolerance: FiniteReal,
    /// First fin reference.
    pub(crate) fin: Option<XmtTarget>,
    /// Curve-carrier reference.
    pub(crate) curve: Option<XmtTarget>,
}

/// Exact topology witnesses carried by the unique edge using one curve.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CurveEdgeWitness {
    /// Ordered model-space edge endpoints in millimetres.
    pub(crate) endpoints: [FinitePoint3; 2],
    /// Serialized edge tolerance in Parasolid metres.
    tolerance: FiniteReal,
}

/// Sequentially decoded SHELL references.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ShellFields {
    /// Attribute-list reference.
    pub(crate) attributes: Option<XmtTarget>,
    /// Owning body.
    pub(crate) body: Option<XmtTarget>,
    /// Next shell in the owning body.
    next_shell: Option<XmtTarget>,
    /// First face in the shell.
    first_face: Option<XmtTarget>,
    /// First fixed shell sentinel.
    sentinel_0: Option<XmtTarget>,
    /// Second fixed shell sentinel.
    sentinel_1: Option<XmtTarget>,
    /// Owning region.
    pub(crate) region: Option<XmtTarget>,
    /// Face ownership anchor, or null when ownership uses the FACE chain.
    last_face: Option<XmtTarget>,
}

/// Sequentially decoded LOOP references.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LoopFields {
    /// Attribute-list reference.
    pub(crate) attributes: Option<XmtTarget>,
    /// First fin in the loop.
    fin: Option<XmtTarget>,
    /// Owning face.
    pub(crate) face: Option<XmtTarget>,
    /// Next loop owned by the same face, or the null reference.
    next_loop: Option<XmtTarget>,
}

/// Sequentially decoded FIN references and sense.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FinFields {
    /// Attribute-list reference.
    pub(crate) attributes: Option<XmtTarget>,
    /// Owning loop.
    pub(crate) loop_xmt: Option<XmtTarget>,
    /// Forward fin in the ring.
    pub(crate) forward: Option<XmtTarget>,
    /// Backward fin in the ring.
    pub(crate) backward: Option<XmtTarget>,
    /// Vertex at this fin.
    pub(crate) vertex: Option<XmtTarget>,
    /// Edge carried by this fin.
    pub(crate) edge: Option<XmtTarget>,
    /// Partner fin on the opposite side of the edge.
    pub(crate) other: Option<XmtTarget>,
    /// Curve carried by this fin.
    pub(crate) curve_xmt: Option<XmtTarget>,
    /// Decoded orientation.
    pub(crate) sense: Sense,
}

/// Sequentially decoded references of the single FIN of a vertex loop.
#[derive(Debug, Clone, Copy)]
pub(crate) struct VertexLoopFinFields {
    /// Owning loop.
    pub(crate) loop_xmt: Option<XmtTarget>,
    /// The vertex that the loop bounds the face at.
    pub(crate) vertex: Option<XmtTarget>,
}

/// One validated LOOP of a face's loop chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FaceLoop {
    /// A closed ring of edge FINs.
    Ring(Vec<u32>),
    /// A vertex loop: its single FIN and that FIN's vertex reference.
    Vertex {
        fin_xmt: u32,
        vertex: Option<XmtTarget>,
    },
}

/// Why a face's linked loop boundary cannot be admitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FaceLoopFailure {
    InvalidFace {
        face_xmt: u32,
    },
    InvalidLoopChain {
        loop_xmt: u32,
    },
    InvalidFinRing {
        loop_xmt: u32,
        fin_xmt: u32,
    },
    UnresolvedFinEdge {
        loop_xmt: u32,
        fin_xmt: u32,
        edge_xmt: Option<u32>,
    },
}

impl std::fmt::Display for FaceLoopFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidFace { face_xmt } => write!(f, "FACE {face_xmt} has no decoded record"),
            Self::InvalidLoopChain { loop_xmt } => {
                write!(f, "LOOP {loop_xmt} breaks the face loop chain")
            }
            Self::InvalidFinRing { loop_xmt, fin_xmt } => {
                write!(f, "FIN {fin_xmt} breaks LOOP {loop_xmt}'s ring")
            }
            Self::UnresolvedFinEdge {
                loop_xmt,
                fin_xmt,
                edge_xmt,
            } => match edge_xmt {
                Some(edge_xmt) => write!(
                    f,
                    "FIN {fin_xmt} in LOOP {loop_xmt} refers to unresolved EDGE {edge_xmt}"
                ),
                None => write!(f, "FIN {fin_xmt} in LOOP {loop_xmt} has no EDGE reference"),
            },
        }
    }
}

/// Sequentially decoded VERTEX fields.
#[derive(Debug, Clone, Copy)]
pub(crate) struct VertexFields {
    /// Attribute-list reference.
    pub(crate) attributes: Option<XmtTarget>,
    /// Referenced point record.
    pub(crate) point: Option<XmtTarget>,
    /// Vertex tolerance in Parasolid metres.
    tolerance: FiniteReal,
}

impl FaceFields {
    pub(crate) fn tolerance(self) -> f64 {
        self.tolerance.get()
    }
}

impl EdgeFields {
    pub(crate) fn tolerance(self) -> f64 {
        self.tolerance.get()
    }
}

impl CurveEdgeWitness {
    pub(crate) fn tolerance(self) -> f64 {
        self.tolerance.get()
    }
}

impl VertexFields {
    pub(crate) fn tolerance(self) -> f64 {
        self.tolerance.get()
    }
}

impl Node {
    pub(crate) fn xmt(&self) -> u32 {
        u32::from(self.xmt)
    }
    pub(crate) fn pos(&self) -> usize {
        self.pos
    }
    /// Kernel node identity serialized by fixed topology families.
    pub(crate) fn node_id(&self) -> Option<u32> {
        matches!(
            self.kind,
            NodeKind::Body
                | NodeKind::Shell
                | NodeKind::Face
                | NodeKind::Loop
                | NodeKind::Edge
                | NodeKind::Vertex
                | NodeKind::Region
        )
        .then(|| self.u32_at(4))
        .flatten()
    }

    /// Inflated-stream offset of this topology record's attribute-list field.
    pub(crate) fn attribute_field_offset(&self) -> Option<usize> {
        match self.kind {
            NodeKind::Shell
            | NodeKind::Face
            | NodeKind::Loop
            | NodeKind::Edge
            | NodeKind::Vertex => self
                .pos
                .checked_add(8)?
                .checked_add(self.shift)
                .filter(|at| *at < self.end),
            NodeKind::Fin => self
                .pos
                .checked_add(4)?
                .checked_add(self.shift)
                .filter(|at| *at < self.end),
            _ => None,
        }
    }

    /// First byte after this complete record in its source stream.
    pub(crate) fn end(&self) -> usize {
        self.end
    }

    /// The record's bytes, from its position to its end.
    pub(crate) fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Decode the common-header sense and the following payload offset.
    pub(crate) fn common_header(&self) -> Option<(Sense, usize)> {
        let mut at = 8 + self.shift;
        skip_sequence_at(&self.bytes, &mut at, 5)?;
        let sense = match self.bytes.get(at) {
            Some(b'+') => Sense::Forward,
            Some(b'-') => Sense::Reversed,
            _ => return None,
        };
        Some((sense, at + 1))
    }

    /// Decode adjacent references at the start of a compact geometry payload.
    pub(crate) fn compact_tail_references<const N: usize>(&self) -> Option<[u32; N]> {
        let mut at = self.common_header()?.1;
        read_sequence_at::<N>(&self.bytes, &mut at)
    }

    /// Read a byte at its logical record offset.
    pub(crate) fn byte_at(&self, offset: usize) -> Option<u8> {
        self.bytes.get(offset + self.shift).copied()
    }

    /// Read a big-endian floating-point field at its logical record offset.
    pub(crate) fn f64_at(&self, offset: usize) -> Option<f64> {
        View::f64_be_at(&self.bytes, offset + self.shift)
    }

    /// Read a big-endian unsigned 32-bit field at a logical record offset.
    pub(crate) fn u32_at(&self, offset: usize) -> Option<u32> {
        View::u32_be_at(&self.bytes, offset + self.shift)
    }

    /// Decode FACE fields while accumulating every preceding large-index shift.
    pub(crate) fn face_fields(&self) -> Option<FaceFields> {
        (self.kind == NodeKind::Face).then_some(())?;
        let mut at = 8 + self.shift;
        let attributes = pointer::read_at(&self.bytes, &mut at)?;
        let tolerance = FiniteReal::new(View::f64_be_at(&self.bytes, at)?)?;
        at += 8;
        let refs = read_sequence_at::<5>(&self.bytes, &mut at)?;
        let sense = match self.bytes.get(at) {
            Some(b'+') => Sense::Forward,
            Some(b'-') => Sense::Reversed,
            _ => return None,
        };
        Some(FaceFields {
            attributes: XmtTarget::from_wire(attributes),
            tolerance,
            next_face: XmtTarget::from_wire(refs[0]),
            loop_xmt: XmtTarget::from_wire(refs[2]),
            shell: XmtTarget::from_wire(refs[3]),
            surface: XmtTarget::from_wire(refs[4]),
            sense,
        })
    }

    /// Decode EDGE fields while accumulating every preceding large-index shift.
    pub(crate) fn edge_fields(&self) -> Option<EdgeFields> {
        (self.kind == NodeKind::Edge).then_some(())?;
        let mut at = 8 + self.shift;
        let attributes = pointer::read_at(&self.bytes, &mut at)?;
        let tolerance = FiniteReal::new(View::f64_be_at(&self.bytes, at)?)?;
        at += 8;
        let refs = read_sequence_at::<7>(&self.bytes, &mut at)?;
        Some(EdgeFields {
            attributes: XmtTarget::from_wire(attributes),
            tolerance,
            fin: XmtTarget::from_wire(refs[0]),
            curve: XmtTarget::from_wire(refs[3]),
        })
    }

    /// Decode SHELL references with cumulative large-index shifts.
    pub(crate) fn shell_fields(&self) -> Option<ShellFields> {
        (self.kind == NodeKind::Shell).then_some(())?;
        let mut at = 8 + self.shift;
        let refs = read_sequence_at::<8>(&self.bytes, &mut at)?;
        Some(ShellFields {
            attributes: XmtTarget::from_wire(refs[0]),
            body: XmtTarget::from_wire(refs[1]),
            next_shell: XmtTarget::from_wire(refs[2]),
            first_face: XmtTarget::from_wire(refs[3]),
            sentinel_0: XmtTarget::from_wire(refs[4]),
            sentinel_1: XmtTarget::from_wire(refs[5]),
            region: XmtTarget::from_wire(refs[6]),
            last_face: XmtTarget::from_wire(refs[7]),
        })
    }

    /// Decode LOOP references with cumulative large-index shifts.
    pub(crate) fn loop_fields(&self) -> Option<LoopFields> {
        (self.kind == NodeKind::Loop).then_some(())?;
        let mut at = 8 + self.shift;
        let refs = read_sequence_at::<4>(&self.bytes, &mut at)?;
        Some(LoopFields {
            attributes: XmtTarget::from_wire(refs[0]),
            fin: XmtTarget::from_wire(refs[1]),
            face: XmtTarget::from_wire(refs[2]),
            next_loop: XmtTarget::from_wire(refs[3]),
        })
    }

    /// Decode the references of an edge FIN with cumulative large-index shifts.
    pub(crate) fn fin_fields(&self) -> Option<FinFields> {
        (self.kind == NodeKind::Fin).then_some(())?;
        let (form, refs) = fin_record_at(&self.bytes, 4 + self.shift, self.xmt())?;
        let FinForm::Edge(sense) = form else {
            return None;
        };
        Some(FinFields {
            attributes: XmtTarget::from_wire(refs[0]),
            loop_xmt: XmtTarget::from_wire(refs[1]),
            forward: XmtTarget::from_wire(refs[2]),
            backward: XmtTarget::from_wire(refs[3]),
            vertex: XmtTarget::from_wire(refs[4]),
            other: XmtTarget::from_wire(refs[5]),
            edge: XmtTarget::from_wire(refs[6]),
            curve_xmt: XmtTarget::from_wire(refs[7]),
            sense,
        })
    }

    /// Decode the references of a vertex-loop FIN with cumulative large-index shifts.
    pub(crate) fn vertex_loop_fin_fields(&self) -> Option<VertexLoopFinFields> {
        (self.kind == NodeKind::Fin).then_some(())?;
        let (form, refs) = fin_record_at(&self.bytes, 4 + self.shift, self.xmt())?;
        (form == FinForm::VertexLoop).then_some(VertexLoopFinFields {
            loop_xmt: XmtTarget::from_wire(refs[1]),
            vertex: XmtTarget::from_wire(refs[4]),
        })
    }

    /// Decode VERTEX fields with cumulative large-index shifts.
    pub(crate) fn vertex_fields(&self) -> Option<VertexFields> {
        (self.kind == NodeKind::Vertex).then_some(())?;
        let mut at = 8 + self.shift;
        let refs = read_sequence_at::<5>(&self.bytes, &mut at)?;
        let tolerance = FiniteReal::new(View::f64_be_at(&self.bytes, at)?)?;
        Some(VertexFields {
            attributes: XmtTarget::from_wire(refs[0]),
            point: XmtTarget::from_wire(refs[4]),
            tolerance,
        })
    }

    /// Decode a fully framed POINT position into model millimeters.
    pub(crate) fn point_position(&self) -> Option<FinitePoint3> {
        (self.kind == NodeKind::Point).then_some(())?;
        let mut at = 8 + self.shift;
        skip_sequence_at(&self.bytes, &mut at, 4)?;
        let xyz = vec3_be_at(&self.bytes, at)?;
        FinitePoint3::new(Point3::new(
            xyz[0] * 1000.0,
            xyz[1] * 1000.0,
            xyz[2] * 1000.0,
        ))
    }

    /// Decode this graph-owned fixed analytic surface carrier.
    pub(crate) fn surface_geometry(&self) -> Option<cadmpeg_ir::geometry::SurfaceGeometry> {
        self.surface_record()?.ok()
    }

    /// Why this graph-owned fixed analytic surface carrier has no surface.
    pub(crate) fn surface_refusal(&self) -> Option<crate::geometry::SurfaceRefusal> {
        self.surface_record()?.err()
    }

    fn surface_record(
        &self,
    ) -> Option<Result<cadmpeg_ir::geometry::SurfaceGeometry, crate::geometry::SurfaceRefusal>>
    {
        matches!(
            self.kind,
            NodeKind::Plane
                | NodeKind::Cylinder
                | NodeKind::Cone
                | NodeKind::Sphere
                | NodeKind::Torus
        )
        .then_some(())?;
        let payload_shift = self.common_header()?.1.checked_sub(19)?;
        Some(crate::geometry::decode_surface_record(
            &self.bytes,
            self.kind,
            payload_shift,
        ))
    }

    /// Decode this graph-owned fixed analytic curve carrier.
    pub(crate) fn curve_geometry(&self) -> Option<cadmpeg_ir::geometry::CurveGeometry> {
        matches!(
            self.kind,
            NodeKind::Line | NodeKind::Circle | NodeKind::Ellipse
        )
        .then_some(())?;
        let payload_shift = self.common_header()?.1.checked_sub(19)?;
        crate::geometry::decode_curve_record(&self.bytes, self.kind, payload_shift)
    }

    fn reference_targets(&self) -> Vec<(ReferenceRole, u32)> {
        let references = match self.kind {
            NodeKind::Shell => self.shell_fields().map_or_else(Vec::new, |fields| {
                vec![
                    (ReferenceRole::Body, fields.body),
                    (ReferenceRole::Region, fields.region),
                ]
            }),
            NodeKind::Face => self.face_fields().map_or_else(Vec::new, |fields| {
                vec![(ReferenceRole::Surface, fields.surface)]
            }),
            NodeKind::Edge => self.edge_fields().map_or_else(Vec::new, |fields| {
                vec![(ReferenceRole::Curve, fields.curve)]
            }),
            NodeKind::Fin => self.fin_fields().map_or_else(Vec::new, |fields| {
                vec![(ReferenceRole::Curve, fields.curve_xmt)]
            }),
            NodeKind::Vertex => self.vertex_fields().map_or_else(Vec::new, |fields| {
                vec![(ReferenceRole::Point, fields.point)]
            }),
            NodeKind::BlendSurface => {
                let Some((_, mut at)) = self.common_header() else {
                    return Vec::new();
                };
                if !matches!(self.bytes.get(at), Some(b'R' | b'E')) {
                    return Vec::new();
                }
                at += 1;
                read_sequence_at::<3>(&self.bytes, &mut at).map_or_else(Vec::new, |references| {
                    vec![
                        (ReferenceRole::Surface, XmtTarget::from_wire(references[0])),
                        (ReferenceRole::Surface, XmtTarget::from_wire(references[1])),
                        (ReferenceRole::Curve, XmtTarget::from_wire(references[2])),
                    ]
                })
            }
            NodeKind::OffsetSurface => {
                let Some((_, mut at)) = self.common_header() else {
                    return Vec::new();
                };
                if !matches!(self.bytes.get(at), Some(b'V' | b'I' | b'U'))
                    || !matches!(self.bytes.get(at + 1), Some(0 | 1))
                {
                    return Vec::new();
                }
                at += 2;
                pointer::read_at(&self.bytes, &mut at).map_or_else(Vec::new, |reference| {
                    vec![(ReferenceRole::Surface, XmtTarget::from_wire(reference))]
                })
            }
            NodeKind::TrimmedCurve | NodeKind::SweptSurface => {
                let Some((_, mut at)) = self.common_header() else {
                    return Vec::new();
                };
                pointer::read_at(&self.bytes, &mut at).map_or_else(Vec::new, |reference| {
                    vec![(ReferenceRole::Curve, XmtTarget::from_wire(reference))]
                })
            }
            NodeKind::SpCurve => {
                let Some((_, mut at)) = self.common_header() else {
                    return Vec::new();
                };
                read_sequence_at::<3>(&self.bytes, &mut at).map_or_else(Vec::new, |references| {
                    vec![
                        (ReferenceRole::Surface, XmtTarget::from_wire(references[0])),
                        (ReferenceRole::Curve, XmtTarget::from_wire(references[1])),
                        (ReferenceRole::Curve, XmtTarget::from_wire(references[2])),
                    ]
                })
            }
            _ => Vec::new(),
        };
        references
            .into_iter()
            .filter_map(|(role, reference)| Some((role, u32::from(reference?))))
            .collect()
    }
}

/// An index of supported records keyed by `(node type, XMT identifier)`.
#[derive(Debug, Default)]
pub(crate) struct Graph {
    nodes: BTreeMap<(NodeKind, u32), Node>,
    by_pos: BTreeMap<usize, (NodeKind, u32)>,
    /// Record keys grouped by kind in their physical stream order.
    by_kind: BTreeMap<NodeKind, Vec<(NodeKind, u32)>>,
    /// FACE identities grouped by their SHELL reference, in physical order.
    faces_by_shell: BTreeMap<u32, Vec<u32>>,
    /// The framed EDGE records that the graph leaves out, by XMT index and
    /// range.
    primary_edge_refusals: Vec<(u32, std::ops::Range<usize>)>,
    /// Supported non-EDGE nodes of a terminated sequence that the graph
    /// leaves out, by kind, XMT index, and range.
    primary_node_refusals: Vec<(NodeKind, u32, std::ops::Range<usize>)>,
    primary_unread_from: Option<usize>,
    /// The node ranges of a terminated primary sequence.
    primary_records: Option<Vec<std::ops::Range<usize>>>,
    /// Whether the stream's LIMIT schema carries the inserted `term_use`
    /// field.
    primary_limit_term_use: bool,
    /// The stored `res_linear` (metres) of each framed BODY node, by XMT.
    body_linear_resolutions: BTreeMap<u32, f64>,
    /// The fields of each framed BODY node, by XMT, that hold a value the
    /// decode does not project.
    body_unprojected_fields: BTreeMap<u32, Vec<&'static str>>,
    /// The child BODY nodes, in list order, of each BODY whose `child` list
    /// reads as the parts of its regions, by XMT.
    body_child_parts: BTreeMap<u32, Vec<u32>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ReferenceRole {
    Body,
    Point,
    Curve,
    Region,
    Surface,
}

/// A type-133 parameter restriction over a basis curve.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TrimmedCurve {
    /// Cross-reference index (XMT) of the tag-133 record.
    pub(crate) xmt: u32,
    pub(crate) state: TrimmedCurveState,
    /// Record type-tag offset in the inflated stream.
    pub(crate) pos: usize,
}

/// A type-137 curve-on-surface wrapper.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SurfaceCurve {
    /// Cross-reference index of the `SP_CURVE` record.
    pub(crate) xmt: u32,
    pub(crate) state: SurfaceCurveState,
    /// Record type-tag offset in the inflated stream.
    pub(crate) pos: usize,
}

/// Admitted serialized offset-surface status discriminator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "char", into = "char")]
pub(crate) enum OffsetSurfaceDiscriminator {
    V,
    I,
    U,
}

impl From<OffsetSurfaceDiscriminator> for char {
    fn from(value: OffsetSurfaceDiscriminator) -> Self {
        match value {
            OffsetSurfaceDiscriminator::V => 'V',
            OffsetSurfaceDiscriminator::I => 'I',
            OffsetSurfaceDiscriminator::U => 'U',
        }
    }
}

impl TryFrom<char> for OffsetSurfaceDiscriminator {
    type Error = &'static str;
    fn try_from(value: char) -> Result<Self, Self::Error> {
        match value {
            'V' => Ok(Self::V),
            'I' => Ok(Self::I),
            'U' => Ok(Self::U),
            _ => Err("invalid offset-surface discriminator"),
        }
    }
}

/// A type-60 offset surface referencing its support carrier.
#[derive(Debug, Clone, Copy)]
pub(crate) struct OffsetSurface {
    /// Cross-reference index of the offset surface record.
    pub(crate) xmt: u32,
    /// Serialized `V`, `I`, or `U` discriminator.
    pub(crate) discriminator: OffsetSurfaceDiscriminator,
    /// Serialized true-offset flag.
    pub(crate) true_offset: bool,
    /// Checked support reference and signed model distance.
    pub(crate) state: OffsetSurfaceState,
    /// Record type-tag offset in the inflated stream.
    pub(crate) pos: usize,
}

/// A type-67 surface swept along a straight line from a section curve.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SweptSurface {
    /// Cross-reference index of the swept surface record.
    pub(crate) xmt: u32,
    /// Reference to the section curve.
    pub(crate) section: u32,
    /// Sweep vector in millimetres: the unit `sweep` field multiplied by `scale`.
    pub(crate) direction: [f64; 3],
    /// Record type-tag offset in the inflated stream.
    pub(crate) pos: usize,
}

/// A type-56 rolling-ball blend surface.
#[derive(Debug, Clone, Copy)]
pub(crate) struct BlendSurface {
    /// Cross-reference index of the blend surface record.
    pub(crate) xmt: u32,
    /// Checked supports, source-admitted offsets, and thumb weights.
    pub(crate) state: BlendSurfaceState,
    /// Record type-tag offset in the inflated stream.
    pub(crate) pos: usize,
}

/// A type-38 surface-intersection construction record.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CompositeCurve {
    /// Cross-reference index of the curve record.
    pub(crate) xmt: u32,
    /// Five ordered common-header references.
    pub(crate) header_references: [Option<XmtTarget>; 5],
    /// Serialized orientation sense.
    pub(crate) sense: bool,
    /// Six ordered construction references.
    pub(crate) references: [Option<XmtTarget>; 6],
    /// Record type-tag offset in the inflated stream.
    pub(crate) pos: usize,
    /// The offset past the record's last read field.
    pub(crate) end: usize,
}

/// Decode validated type-38 surface-intersection construction records.
pub(crate) fn composite_curves(stream: &[u8]) -> Vec<CompositeCurve> {
    Graph::parse(stream).composite_curves()
}

impl Graph {
    pub(crate) fn composite_curves(&self) -> Vec<CompositeCurve> {
        (self.of_kind(NodeKind::Intersection).filter_map(|node| {
            let mut at = 8 + node.shift;
            let header = read_sequence_at::<5>(&node.bytes, &mut at)?;
            let sense = match node.bytes.get(at) {
                Some(b'+') => true,
                Some(b'-') => false,
                _ => return None,
            };
            at += 1;
            let [surface0, surface1, chart, start, end] =
                read_sequence_at::<5>(&node.bytes, &mut at)?;
            let intersection_data = if at < node.bytes.len() {
                pointer::read_at(&node.bytes, &mut at)?
            } else {
                1
            };
            let references = [surface0, surface1, chart, start, end, intersection_data];
            let chart_with_optional_terms =
                references[2] > 1 && references[3..=4].iter().all(|reference| *reference >= 1);
            let null_witness = references[2..=4].iter().all(|reference| *reference == 1);
            (references.iter().all(|reference| *reference != 0)
                && (chart_with_optional_terms || null_witness)
                && (references[0] > 1 || references[1] > 1))
                .then_some(CompositeCurve {
                    xmt: node.xmt(),
                    header_references: header.map(XmtTarget::from_wire),
                    sense,
                    references: references.map(XmtTarget::from_wire),
                    pos: node.pos(),
                    end: node.end(),
                })
        }))
        .collect::<Vec<_>>()
    }
}

/// Decode compact first instances bound to their complete type-38 declaration.
/// Status-framed Deltas instances belong to the schema-node reader.
pub(crate) fn declared_composite_curves(stream: &[u8]) -> Vec<CompositeCurve> {
    if matches!(
        crate::parasolid::classify(stream),
        crate::parasolid::StreamBody::Parasolid {
            subtype: crate::parasolid::ParasolidSubtype::Deltas
                | crate::parasolid::ParasolidSubtype::Unresolved,
            ..
        }
    ) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (pos, header) in stream.windows(TYPE_38_SCHEMA_HEADER.len()).enumerate() {
        if header != TYPE_38_SCHEMA_HEADER {
            continue;
        }
        let Some(curve) = declared_composite_curve_at(stream, pos) else {
            continue;
        };
        out.push(curve);
    }
    out
}

fn declared_composite_curve_at(stream: &[u8], pos: usize) -> Option<CompositeCurve> {
    let identity_at = pos.checked_add(TYPE_38_SCHEMA_HEADER.len())?;
    (stream.get(pos..identity_at) == Some(TYPE_38_SCHEMA_HEADER)).then_some(())?;
    let (xmt, xmt_extra) = read_xmt(stream, identity_at)?;
    (xmt > 1).then_some(())?;
    let mut at = identity_at.checked_add(6 + xmt_extra)?;
    let header_references = read_sequence_at::<5>(stream, &mut at)?;
    (header_references[0] == 1).then_some(())?;
    let sense = match stream.get(at) {
        Some(b'+') => true,
        Some(b'-') => false,
        _ => return None,
    };
    at += 1;
    let references = read_sequence_at::<6>(stream, &mut at)?;
    let complete_witness = references[2..=4].iter().all(|reference| *reference > 1);
    let null_witness = references[2..=4].iter().all(|reference| *reference == 1);
    (references.iter().all(|reference| *reference != 0)
        && (complete_witness || null_witness)
        && (references[0] > 1 || references[1] > 1))
        .then_some(CompositeCurve {
            xmt,
            header_references: header_references.map(XmtTarget::from_wire),
            sense,
            references: references.map(XmtTarget::from_wire),
            pos,
            end: at,
        })
}

/// Decode validated type-56 rolling-ball blend surfaces.
pub(crate) fn blend_surfaces(stream: &[u8]) -> Vec<BlendSurface> {
    Graph::parse(stream).blend_surfaces()
}

impl Graph {
    pub(crate) fn blend_surfaces(&self) -> Vec<BlendSurface> {
        self.of_kind(NodeKind::BlendSurface)
            .filter_map(|node| {
                let mut at = node.common_header()?.1;
                matches!(node.bytes.get(at), Some(b'R' | b'E')).then_some(())?;
                at += 1;
                let refs = read_sequence_at::<3>(&node.bytes, &mut at)?;
                let values = [
                    View::f64_be_at(&node.bytes, at)?,
                    View::f64_be_at(&node.bytes, at + 8)?,
                    View::f64_be_at(&node.bytes, at + 16)?,
                    View::f64_be_at(&node.bytes, at + 24)?,
                ];
                (node.bytes.get(at + 32..at + 40)? == [0, 1, 0, 1, 0, 1, 0, 1]).then_some(())?;
                Some(BlendSurface {
                    xmt: node.xmt(),
                    state: BlendSurfaceState::from_metres(
                        [refs[0], refs[1]],
                        refs[2],
                        [values[0], values[1]],
                        [values[2], values[3]],
                    )
                    .ok()?,
                    pos: node.pos(),
                })
            })
            .collect()
    }
}

/// A type-56 rolling-ball record with zero offsets. It has collapsed onto its spine, which is the
/// cliff edge a cliff-edge blend passes through.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ZeroRadiusBlend {
    /// Cross-reference index of the blend record.
    pub(crate) xmt: u32,
    /// Reference to the curve the blend collapsed onto.
    pub(crate) spine: u32,
    /// Record type-tag offset in the inflated stream.
    pub(crate) pos: usize,
}

impl Graph {
    pub(crate) fn zero_radius_blends(&self) -> Vec<ZeroRadiusBlend> {
        self.of_kind(NodeKind::BlendSurface)
            .filter_map(|node| {
                let mut at = node.common_header()?.1;
                (node.bytes.get(at) == Some(&b'R')).then_some(())?;
                at += 1;
                let refs = read_sequence_at::<3>(&node.bytes, &mut at)?;
                let offsets = [
                    View::f64_be_at(&node.bytes, at)?,
                    View::f64_be_at(&node.bytes, at + 8)?,
                ];
                (offsets == [0.0, 0.0] && refs[2] > 1).then_some(ZeroRadiusBlend {
                    xmt: node.xmt(),
                    spine: refs[2],
                    pos: node.pos(),
                })
            })
            .collect()
    }
}

/// Decode validated type-60 offset-surface records.
pub(crate) fn offset_surfaces(stream: &[u8]) -> Vec<OffsetSurface> {
    Graph::parse(stream).offset_surfaces()
}

impl Graph {
    pub(crate) fn offset_surfaces(&self) -> Vec<OffsetSurface> {
        self.of_kind(NodeKind::OffsetSurface)
            .filter_map(|node| {
                let mut at = node.common_header()?.1;
                let discriminator =
                    OffsetSurfaceDiscriminator::try_from(char::from(*node.bytes.get(at)?)).ok()?;
                at += 1;
                let true_offset = match node.bytes.get(at)? {
                    0 => false,
                    1 => true,
                    _ => return None,
                };
                at += 1;
                let support = pointer::read_at(&node.bytes, &mut at)?;
                let distance = View::f64_be_at(&node.bytes, at)?;
                let distance = distance * 1000.0;
                Some(OffsetSurface {
                    xmt: node.xmt(),
                    discriminator,
                    true_offset,
                    state: OffsetSurfaceState::new(support, distance).ok()?,
                    pos: node.pos(),
                })
            })
            .collect()
    }
}

impl Graph {
    pub(crate) fn swept_surfaces(&self) -> Vec<SweptSurface> {
        self.of_kind(NodeKind::SweptSurface)
            .filter_map(|node| {
                let mut at = node.common_header()?.1;
                let section = pointer::read_at(&node.bytes, &mut at)?;
                let sweep = crate::vec3_at::vec3_be_at(&node.bytes, at)?;
                let scale = View::f64_be_at(&node.bytes, at + 24)?;
                Some(SweptSurface {
                    xmt: node.xmt(),
                    section,
                    direction: sweep.map(|component| component * scale * 1000.0),
                    pos: node.pos(),
                })
            })
            .collect()
    }
}

/// Decode type-137 surface-curve records as aliases of their 3D basis curves.
pub(crate) fn surface_curves(stream: &[u8]) -> Vec<SurfaceCurve> {
    Graph::parse(stream).surface_curves()
}

impl Graph {
    pub(crate) fn surface_curves(&self) -> Vec<SurfaceCurve> {
        self.of_kind(NodeKind::SpCurve)
            .filter_map(|node| {
                let mut at = node.common_header()?.1;
                let refs = read_sequence_at::<3>(&node.bytes, &mut at)?;
                let tolerance = View::f64_be_at(&node.bytes, at)?;
                Some(SurfaceCurve {
                    xmt: node.xmt(),
                    state: SurfaceCurveState::new(refs[0], refs[1], refs[2], tolerance).ok()?,
                    pos: node.pos(),
                })
            })
            .collect()
    }
}

/// Decode supported type-133 trimmed-curve records.
///
/// The result retains the basis-curve reference and parameter range. Topological
/// endpoints come from the corresponding edge and vertex records.
pub(crate) fn trimmed_curves(stream: &[u8]) -> Vec<TrimmedCurve> {
    Graph::parse(stream).trimmed_curves()
}

impl Graph {
    pub(crate) fn trimmed_curves(&self) -> Vec<TrimmedCurve> {
        self.of_kind(NodeKind::TrimmedCurve)
            .filter_map(|node| {
                let mut at = node.common_header()?.1;
                let basis = pointer::read_at(&node.bytes, &mut at)?;
                let point_0 = vec3_be_at(&node.bytes, at)?;
                let point_1 = vec3_be_at(&node.bytes, at + 24)?;
                let p0 = View::f64_be_at(&node.bytes, at + 48)?;
                let p1 = View::f64_be_at(&node.bytes, at + 56)?;
                Some(TrimmedCurve {
                    xmt: node.xmt(),
                    state: TrimmedCurveState::from_metres(basis, [point_0, point_1], [p0, p1])
                        .ok()?,
                    pos: node.pos(),
                })
            })
            .collect()
    }
}

impl Graph {
    /// Parse supported fixed-record nodes from a neutral-binary stream.
    pub(crate) fn parse(stream: &[u8]) -> Graph {
        Self::parse_fixed(stream, None)
    }

    fn parse_fixed(stream: &[u8], frames: Option<&PrimaryFrames>) -> Graph {
        let declaration = intersection_data_declaration(stream);
        let baseline_records = Self::select_fixed_records(stream, false, frames, declaration);
        let full_records = Self::select_fixed_records(stream, true, frames, declaration);
        if full_records.matches_selection(&baseline_records) {
            return baseline_records.materialize(stream);
        }
        let mut baseline = baseline_records.materialize(stream);
        let full_domain = full_records.materialize(stream);
        let preserves_baseline = baseline.nodes.iter().all(|(key, node)| {
            full_domain.nodes.get(key).is_some_and(|candidate| {
                candidate.pos() == node.pos() && candidate.bytes == node.bytes
            })
        });
        if !preserves_baseline {
            return baseline;
        }
        if !baseline.has_complete_body_topology()
            && full_domain.has_complete_body_topology()
            && full_domain.body_shape_face_count() != 0
        {
            full_domain
        } else {
            baseline.admit_referenced_full_domain_nodes(&full_domain);
            baseline
        }
    }

    /// Admit full-domain nodes through unique typed XMT references.
    fn admit_referenced_full_domain_nodes(&mut self, full_domain: &Self) {
        let mut candidates = BTreeMap::<(ReferenceRole, u32), Option<&Node>>::new();
        for node in full_domain.nodes.values() {
            let Some(role) = ReferenceRole::for_kind(node.kind) else {
                continue;
            };

            candidates
                .entry((role, node.xmt()))
                .and_modify(|candidate| *candidate = None)
                .or_insert(Some(node));
        }
        let mut required = BTreeSet::new();
        for target in self
            .nodes
            .values()
            .flat_map(Node::reference_targets)
            .filter(|(_, xmt)| *xmt > 1)
        {
            required.insert(target);
        }
        let mut changed = false;
        while let Some(target) = required.pop_first() {
            let Some(Some(candidate)) = candidates.get(&target) else {
                continue;
            };
            let key = (candidate.kind, candidate.xmt());
            if self.nodes.contains_key(&key) {
                continue;
            }
            for target in candidate
                .reference_targets()
                .into_iter()
                .filter(|(_, xmt)| *xmt > 1)
            {
                required.insert(target);
            }

            let bytes = candidate.bytes.clone();
            self.by_pos.insert(candidate.pos(), key);
            self.nodes.insert(
                key,
                Node {
                    kind: candidate.kind,
                    xmt: candidate.xmt,
                    pos: candidate.pos(),
                    end: candidate.end(),
                    shift: candidate.shift,
                    bytes,
                },
            );
            changed = true;
        }
        if changed {
            self.index_kinds();
        }
    }

    /// Rebuild the kind and shell-face indices from the position index.
    fn index_kinds(&mut self) {
        self.by_kind.clear();
        for &key in self.by_pos.values() {
            self.by_kind.entry(key.0).or_default().push(key);
        }
        self.faces_by_shell.clear();
        for key in self.by_kind.get(&NodeKind::Face).into_iter().flatten() {
            let Some(face) = self.nodes.get(key) else {
                continue;
            };
            let Some(shell) = face.face_fields().and_then(|fields| fields.shell) else {
                continue;
            };
            self.faces_by_shell
                .entry(u32::from(shell))
                .or_default()
                .push(face.xmt());
        }
    }

    /// Mark the bytes inside complete numeric attribute records (types 81, 82
    /// and 83) that end at a record boundary. Their references, counts and
    /// values can read as node tags, and a tag match there can otherwise take
    /// the bytes of the node that follows or duplicate a real node's identity.
    fn attribute_record_interiors(stream: &[u8], declaration: Option<usize>) -> Vec<bool> {
        let mut interior = vec![false; stream.len()];
        for pos in 0..stream.len() {
            if stream[pos] != 0 || !matches!(stream.get(pos + 1), Some(0x51..=0x53)) {
                continue;
            }
            // The index of a complete node can have the same bytes as the tag.
            let is_node_index = pos.checked_sub(2).is_some_and(|start| {
                stream[start] == 0
                    && !interior[start]
                    && NodeKind::try_from(stream[start + 1]).is_ok_and(|kind| {
                        framed_record_candidates(stream, start, kind)
                            .into_iter()
                            .flatten()
                            .any(|frame| {
                                let end =
                                    scanned_record_end(stream, start, kind, frame, declaration);
                                fixed_record_boundary(stream, end)
                            })
                    })
            });
            if is_node_index {
                continue;
            }
            let Some(end) = crate::parasolid::attribute_record_end(stream, pos) else {
                continue;
            };
            // Schema text and node fields can read as a tag with a huge count. Masking that span
            // would hide every real node inside it, which costs far more than one stray tag match.
            if end - pos > MAX_MASKED_ATTRIBUTE_RECORD_BYTES {
                continue;
            }
            if fixed_record_boundary(stream, end) {
                if let Some(bytes) = interior.get_mut(pos + 1..end) {
                    bytes.fill(true);
                }
            }
        }
        interior
    }

    fn select_fixed_records(
        stream: &[u8],
        full_node_id_domain: bool,
        frames: Option<&PrimaryFrames>,
        declaration: Option<usize>,
    ) -> FixedRecordSelection {
        let mut candidates = Vec::new();
        let mut ownership_candidates = Vec::new();
        let mut admit = |pos: usize, end: Option<usize>| {
            if stream.get(pos) != Some(&0) {
                return;
            }
            let Some(Ok(kind)) = stream.get(pos + 1).map(|&code| NodeKind::try_from(code)) else {
                return;
            };
            if frames.is_some() && kind == NodeKind::Edge {
                return;
            }
            for candidate in
                Self::fixed_record_candidates(stream, pos, kind, full_node_id_domain, declaration)
                    .into_iter()
                    .flatten()
            {
                if end.is_some_and(|end| candidate.end() > end)
                    || frames.is_some_and(|frames| frames.exclude(&candidate))
                {
                    continue;
                }
                if matches!(kind, NodeKind::Body | NodeKind::Region) {
                    ownership_candidates.push(candidate);
                } else {
                    candidates.push(candidate);
                }
            }
        };
        match frames.and_then(PrimaryFrames::terminated_records) {
            Some(records) => {
                for record in records {
                    admit(record.start, Some(record.end));
                }
            }
            None => {
                let attribute_interiors = Self::attribute_record_interiors(stream, declaration);
                for pos in stream
                    .len()
                    .checked_sub(3)
                    .into_iter()
                    .flat_map(|last| 0..last)
                {
                    if attribute_interiors[pos] {
                        continue;
                    }
                    admit(pos, None);
                }
                // Counted lane values can spell a BODY or REGION type and identity.
                let inside = within_any(crate::nurbs::counted_lane_extents(stream));
                ownership_candidates.retain(|candidate| !inside(candidate.pos()));
            }
        }

        // Resolve physical overlap before identity uniqueness. A candidate
        // that is wholly contained in a selected record is payload data, not
        // a second serialized node. Counting it first can invalidate the real
        // node and make otherwise stable identities depend on unrelated bytes.
        let non_overlapping = Self::select_non_overlapping_candidates(stream, candidates);
        let resolved = Self::without_unbounded_duplicates(stream, non_overlapping);
        let mut selected = Self::select_unique_candidates(resolved);
        if let Some(frames) = frames {
            selected.extend(
                frames
                    .edges
                    .iter()
                    .filter_map(|frame| Self::primary_edge_candidate(stream, frame)),
            );
        }
        // BODY and REGION carry ownership identity only. Their opaque fixed
        // payloads can contain complete-looking typed tags, so they are
        // admitted after typed topology/carrier selection and never veto a
        // typed candidate. An ownership node that shares bytes with a typed
        // node is ambiguous and is omitted; shells retain the identity even
        // when the optional BODY or REGION record is absent.
        let non_overlapping_ownership =
            Self::select_non_overlapping_candidates(stream, ownership_candidates);
        let ownership = Self::select_unique_candidates(non_overlapping_ownership);
        let admitted_ownership = Self::admit_disjoint_ownership(ownership, &selected);
        FixedRecordSelection {
            typed: selected,
            ownership: admitted_ownership,
        }
    }

    /// Keep the one candidate of a duplicated identity that ends at a record boundary. Bytes
    /// inside another record can read as a node with the identity of a real one, and treating
    /// the identity as ambiguous would then remove the real node with them.
    fn without_unbounded_duplicates(
        stream: &[u8],
        candidates: Vec<NodeCandidate>,
    ) -> Vec<NodeCandidate> {
        let mut bounded = BTreeMap::<(NodeKind, u32), (usize, usize)>::new();
        for node in &candidates {
            let (total, at_boundary) = bounded.entry((node.kind, node.xmt())).or_default();
            *total += 1;
            if fixed_record_boundary(stream, node.end()) {
                *at_boundary += 1;
            }
        }
        candidates
            .into_iter()
            .filter(|node| {
                bounded
                    .get(&(node.kind, node.xmt()))
                    .is_none_or(|&(total, at_boundary)| {
                        total == 1 || at_boundary != 1 || fixed_record_boundary(stream, node.end())
                    })
            })
            .collect()
    }

    fn admit_disjoint_ownership(
        ownership: Vec<NodeCandidate>,
        selected: &[NodeCandidate],
    ) -> Vec<NodeCandidate> {
        let mut spans = selected
            .iter()
            .map(|candidate| (candidate.pos(), candidate.end()))
            .collect::<Vec<_>>();
        spans.sort_unstable();
        // `reaches[i]` is the furthest end of the first `i + 1` spans by start.
        let mut reach = 0;
        let reaches = spans
            .iter()
            .map(|&(_, end)| {
                reach = reach.max(end);
                reach
            })
            .collect::<Vec<_>>();
        ownership
            .into_iter()
            .filter(|candidate| {
                let starts_before = spans.partition_point(|&(pos, _)| pos < candidate.end());
                starts_before
                    .checked_sub(1)
                    .and_then(|last| reaches.get(last))
                    .is_none_or(|&reach| reach <= candidate.pos())
            })
            .collect()
    }

    fn fixed_record_candidates(
        stream: &[u8],
        pos: usize,
        kind: NodeKind,
        full_node_id_domain: bool,
        declaration: Option<usize>,
    ) -> [Option<NodeCandidate>; 2] {
        let mut candidates = [None; 2];
        let mut count = 0;
        for frame in framed_record_candidates(stream, pos, kind)
            .into_iter()
            .flatten()
        {
            let end = scanned_record_end(stream, pos, kind, frame, declaration);
            let Some(()) = candidate_has_valid_family_framing(
                stream,
                pos,
                kind,
                frame.xmt(),
                frame.shift(),
                end,
                full_node_id_domain,
            ) else {
                continue;
            };
            candidates[count] = Some(NodeCandidate {
                kind,
                xmt: frame.xmt(),
                pos,
                shift: frame.shift(),
                end,
            });
            count += 1;
        }
        if count < 2 {
            return candidates;
        }

        let mut boundary_candidates = candidates
            .iter()
            .flatten()
            .copied()
            .filter(|candidate| fixed_record_boundary(stream, candidate.end()));
        let Some(candidate) = boundary_candidates.next() else {
            return [None; 2];
        };
        if boundary_candidates.next().is_none() {
            [Some(candidate), None]
        } else {
            [None; 2]
        }
    }

    /// Keep one complete physical record for each serialized identity.
    ///
    /// Ending at a record boundary is the one discriminator, and
    /// `without_unbounded_duplicates` has applied it. Invalidate an identity
    /// that still has a second record instead of ranking candidates by
    /// topology shape, reference counts, or scan position.
    fn select_unique_candidates(mut candidates: Vec<NodeCandidate>) -> Vec<NodeCandidate> {
        let mut by_key = BTreeMap::<(NodeKind, u32), Option<NodeCandidate>>::new();
        for &node in &candidates {
            match by_key.entry((node.kind, node.xmt())) {
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(Some(node));
                }
                std::collections::btree_map::Entry::Occupied(mut entry) => {
                    entry.insert(None);
                }
            }
        }
        // Reuse the admitted input storage. The tree already supplies key order
        // and invalidates every ambiguous identity, including identical rows.
        let mut selected = 0;
        for candidate in by_key.into_values().flatten() {
            candidates[selected] = candidate;
            selected += 1;
        }
        candidates.truncate(selected);
        candidates
    }

    /// Discard overlapping candidates when no serialized ownership boundary
    /// identifies which record owns the bytes.
    fn select_non_overlapping_candidates(
        stream: &[u8],
        mut nodes: Vec<NodeCandidate>,
    ) -> Vec<NodeCandidate> {
        nodes.sort_by(|left, right| {
            left.pos()
                .cmp(&right.pos())
                .then_with(|| left.end().cmp(&right.end()))
        });
        let mut selected = Vec::new();
        let mut start = 0;
        while let Some(first) = nodes.get(start).copied() {
            if fixed_record_boundary(stream, first.end()) {
                let end = first.end();
                selected.push(first);
                start += 1;
                while nodes
                    .get(start)
                    .is_some_and(|candidate| candidate.pos() < end)
                {
                    start += 1;
                }
                continue;
            }
            let mut end = start + 1;
            let mut cluster_end = first.end();
            while nodes
                .get(end)
                .is_some_and(|candidate| candidate.pos() < cluster_end)
            {
                cluster_end = cluster_end.max(nodes[end].end());
                end += 1;
            }
            let cluster = &nodes[start..end];
            if let [node] = cluster {
                selected.push(*node);
            } else {
                let bounded = cluster
                    .iter()
                    .copied()
                    .filter(|candidate| fixed_record_boundary(stream, candidate.end()))
                    .collect::<Vec<_>>();
                for node in bounded.iter().copied().filter(|node| {
                    bounded.iter().all(|other| {
                        other == node || !(other.pos() < node.end() && node.pos() < other.end())
                    })
                }) {
                    selected.push(node);
                }
            }
            start = end;
        }
        selected
    }

    /// Look up a node by record type and XMT identifier.
    pub(crate) fn get(&self, kind: NodeKind, xmt: u32) -> Option<&Node> {
        self.nodes.get(&(kind, xmt))
    }

    pub(crate) fn get_target(&self, kind: NodeKind, target: Option<XmtTarget>) -> Option<&Node> {
        self.get(kind, u32::from(target?))
    }

    /// Look up the node whose type tag starts at `pos`.
    pub(crate) fn at_pos(&self, pos: usize) -> Option<&Node> {
        let &(kind, xmt) = self.by_pos.get(&pos)?;
        self.get(kind, xmt)
    }

    /// Iterate nodes of one record type in physical record order.
    pub(crate) fn of_kind(&self, kind: NodeKind) -> impl Iterator<Item = &Node> {
        self.by_kind
            .get(&kind)
            .into_iter()
            .flat_map(|keys| keys.iter())
            .filter_map(|key| self.nodes.get(key))
    }

    /// Number of records in the graph.
    pub(crate) fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Cardinality retained by the kind index, without walking node identities.
    pub(crate) fn kind_count(&self, kind: NodeKind) -> usize {
        self.by_kind.get(&kind).map_or(0, Vec::len)
    }

    /// Resolve one current XMT identity from a unique kernel node identity.
    pub(crate) fn unique_xmt_by_node_id(&self, kind: NodeKind, node_id: u32) -> Option<u32> {
        let mut matches = self
            .of_kind(kind)
            .filter(|node| node.node_id() == Some(node_id))
            .map(Node::xmt);
        let xmt = matches.next()?;
        matches.next().is_none().then_some(xmt)
    }

    /// Curve identities occupying typed curve-reference slots in the fixed
    /// topology and procedural graph.
    pub(crate) fn referenced_curve_xmts(&self) -> BTreeSet<u32> {
        let mut references = BTreeSet::new();
        for reference in self
            .of_kind(NodeKind::Edge)
            .filter_map(Node::edge_fields)
            .filter_map(|fields| fields.curve.map(u32::from))
            .filter(|reference| *reference > 1)
        {
            references.insert(reference);
        }
        for reference in self
            .of_kind(NodeKind::Fin)
            .filter_map(Node::fin_fields)
            .filter_map(|fields| fields.curve_xmt.map(u32::from))
            .filter(|reference| *reference > 1)
        {
            references.insert(reference);
        }
        for node in self.of_kind(NodeKind::BlendSurface) {
            let Some((_, mut at)) = node.common_header() else {
                continue;
            };
            if !matches!(node.bytes.get(at), Some(b'R' | b'E')) {
                continue;
            }
            at += 1;
            if let Some(spine) = read_sequence_at::<3>(&node.bytes, &mut at)
                .and_then(|items| items.get(2).copied())
                .filter(|reference| *reference > 1)
            {
                references.insert(spine);
            }
        }
        for node in self.of_kind(NodeKind::TrimmedCurve) {
            if let Some(reference) = node
                .compact_tail_references::<1>()
                .and_then(|items| items.first().copied())
                .filter(|reference| *reference > 1)
            {
                references.insert(reference);
            }
        }
        for node in self.of_kind(NodeKind::SpCurve) {
            if let Some(reference) = node
                .compact_tail_references::<3>()
                .and_then(|items| items.get(2).copied())
                .filter(|reference| *reference > 1)
            {
                references.insert(reference);
            }
        }
        references
    }

    /// The fields and POINT xmt of a VERTEX whose POINT has a decoded position.
    pub(crate) fn resolved_vertex(&self, vertex_xmt: u32) -> Option<(VertexFields, u32)> {
        let fields = self.get(NodeKind::Vertex, vertex_xmt)?.vertex_fields()?;
        let point = self.get_target(NodeKind::Point, fields.point)?;
        point.point_position()?;
        Some((fields, point.xmt()))
    }

    /// Resolve the exact witnesses of the unique edge carrying a curve.
    pub(crate) fn unique_curve_edge_witness(&self, curve_xmt: u32) -> Option<CurveEdgeWitness> {
        let mut edges = self
            .of_kind(NodeKind::Edge)
            .filter_map(Node::edge_fields)
            .filter(|edge| edge.curve.map(u32::from) == Some(curve_xmt));
        let edge = edges.next()?;
        edges.next().is_none().then_some(())?;
        let first_fin = self.get_target(NodeKind::Fin, edge.fin)?.fin_fields()?;
        let second_fin = self
            .get_target(NodeKind::Fin, first_fin.other.or(first_fin.forward))?
            .fin_fields()?;
        let position = |vertex_xmt| {
            let point_xmt = self
                .get_target(NodeKind::Vertex, vertex_xmt)?
                .vertex_fields()?
                .point;
            self.get_target(NodeKind::Point, point_xmt)?
                .point_position()
        };
        Some(CurveEdgeWitness {
            endpoints: [position(first_fin.vertex)?, position(second_fin.vertex)?],
            tolerance: edge.tolerance,
        })
    }

    /// Return SHELL nodes whose ownership fields define a body shape.
    pub(crate) fn body_shape_shells(&self) -> impl Iterator<Item = &Node> + '_ {
        self.of_kind(NodeKind::Shell)
            .filter(|shell| self.is_body_shape_shell(shell))
    }

    /// Return whether every body-shape face has a non-empty valid loop chain
    /// and every non-null radial FIN partner belongs to the same reachable
    /// body topology.
    pub(crate) fn has_complete_body_topology(&self) -> bool {
        let mut shells = self.body_shape_shells().peekable();
        if shells.peek().is_none() {
            return false;
        }
        let mut reachable_fins = BTreeSet::new();
        for shell in shells {
            let Some(face_xmts) = self.shell_face_xmts(shell) else {
                return false;
            };
            for face_xmt in face_xmts {
                let Ok(loops) = self.face_loops(face_xmt) else {
                    return false;
                };
                if loops.is_empty() {
                    return false;
                }
                for (_, face_loop) in loops {
                    if let FaceLoop::Ring(ring) = face_loop {
                        for xmt in ring {
                            reachable_fins.insert(xmt);
                        }
                    }
                }
            }
        }
        reachable_fins.iter().all(|xmt| {
            self.get(NodeKind::Fin, *xmt)
                .and_then(Node::fin_fields)
                .is_some_and(|fields| {
                    fields
                        .other
                        .is_none_or(|other| reachable_fins.contains(&u32::from(other)))
                })
        })
    }

    /// Count faces owned by validated body-shape shells.
    pub(crate) fn body_shape_face_count(&self) -> usize {
        self.body_shape_shells()
            .filter_map(|shell| self.shell_face_count(shell))
            .sum()
    }

    /// Return the validated loops owned by a face, in loop-chain order.
    ///
    /// The face's loop chain must terminate at the null reference. Each loop
    /// points back to the face. A loop whose first FIN is a vertex-loop FIN
    /// of that loop is a vertex loop. Every other FIN cycle closes at its
    /// first FIN, stays in the loop, and has reciprocal forward/backward
    /// links, and every FIN resolves its edge and vertex.
    pub(crate) fn face_loops(
        &self,
        face_xmt: u32,
    ) -> Result<Vec<(u32, FaceLoop)>, FaceLoopFailure> {
        let face = self
            .get(NodeKind::Face, face_xmt)
            .and_then(Node::face_fields)
            .ok_or(FaceLoopFailure::InvalidFace { face_xmt })?;
        let mut loop_xmt = face.loop_xmt;
        let mut seen_loops = BTreeSet::new();
        let mut rings = Vec::new();
        while let Some(target) = loop_xmt {
            let current = u32::from(target);
            if seen_loops.contains(&current) {
                return Err(FaceLoopFailure::InvalidLoopChain { loop_xmt: current });
            }
            seen_loops.insert(current);
            let fields = self
                .get(NodeKind::Loop, current)
                .and_then(Node::loop_fields)
                .ok_or(FaceLoopFailure::InvalidLoopChain { loop_xmt: current })?;
            if fields.face.map(u32::from) != Some(face_xmt) {
                return Err(FaceLoopFailure::InvalidLoopChain { loop_xmt: current });
            }
            let first_fin = fields
                .fin
                .ok_or(FaceLoopFailure::InvalidLoopChain { loop_xmt: current })?;
            let vertex_loop = self
                .get_target(NodeKind::Fin, Some(first_fin))
                .and_then(Node::vertex_loop_fin_fields)
                .filter(|fields| fields.loop_xmt.map(u32::from) == Some(current));
            let face_loop = match vertex_loop {
                Some(fields) => FaceLoop::Vertex {
                    fin_xmt: u32::from(first_fin),
                    vertex: fields.vertex,
                },
                None => FaceLoop::Ring(self.fin_ring(current, first_fin)?),
            };
            rings.push((current, face_loop));
            loop_xmt = fields.next_loop;
        }
        Ok(rings)
    }

    fn fin_ring(&self, loop_xmt: u32, first: XmtTarget) -> Result<Vec<u32>, FaceLoopFailure> {
        let first = u32::from(first);
        let mut current = first;
        let mut previous = None;
        let mut seen = BTreeSet::new();
        let mut ring = Vec::new();
        loop {
            if seen.contains(&current) {
                return if current == first {
                    Ok(ring)
                } else {
                    Err(FaceLoopFailure::InvalidFinRing {
                        loop_xmt,
                        fin_xmt: current,
                    })
                };
            }
            seen.insert(current);

            ring.push(current);
            let invalid_fin = FaceLoopFailure::InvalidFinRing {
                loop_xmt,
                fin_xmt: current,
            };
            let fields = self
                .get(NodeKind::Fin, current)
                .and_then(Node::fin_fields)
                .ok_or(invalid_fin)?;
            let vertex_resolves = self.get_target(NodeKind::Vertex, fields.vertex).is_some()
                || (fields.vertex.is_none()
                    && fields.forward.map(u32::from) == Some(current)
                    && fields.backward.map(u32::from) == Some(current));
            if self.get_target(NodeKind::Edge, fields.edge).is_none() {
                return Err(FaceLoopFailure::UnresolvedFinEdge {
                    loop_xmt,
                    fin_xmt: current,
                    edge_xmt: fields.edge.map(u32::from),
                });
            }
            if fields.loop_xmt.map(u32::from) != Some(loop_xmt) || !vertex_resolves {
                return Err(invalid_fin);
            }
            if let Some(other_xmt) = fields.other {
                let other = self
                    .get(NodeKind::Fin, u32::from(other_xmt))
                    .and_then(Node::fin_fields)
                    .ok_or(invalid_fin)?;
                if other.other.map(u32::from) != Some(current) || other.edge != fields.edge {
                    return Err(invalid_fin);
                }
            }
            if let Some(previous) = previous {
                if fields.backward.map(u32::from) != Some(previous) {
                    return Err(invalid_fin);
                }
            }
            let next = self
                .get_target(NodeKind::Fin, fields.forward)
                .and_then(Node::fin_fields)
                .ok_or(invalid_fin)?;
            if next.backward.map(u32::from) != Some(current) {
                return Err(invalid_fin);
            }
            previous = Some(current);
            current = u32::from(fields.forward.ok_or(invalid_fin)?);
        }
    }

    fn is_body_shape_shell(&self, shell: &Node) -> bool {
        let Some(fields) = shell.shell_fields() else {
            return false;
        };
        if fields.attributes.is_some()
            || fields.next_shell.is_some()
            || fields.sentinel_0.is_some()
            || fields.sentinel_1.is_some()
            || fields.body.is_none_or(|target| u32::from(target) == 0)
            || fields.region.is_none_or(|target| u32::from(target) == 0)
        {
            return false;
        }

        self.shell_face_count(shell).is_some()
    }

    fn shell_face_count(&self, shell: &Node) -> Option<usize> {
        let fields = shell.shell_fields()?;
        if fields.last_face.is_some() {
            (fields.last_face == fields.first_face).then_some(())?;
            self.get_target(NodeKind::Face, fields.first_face)
                .and_then(Node::face_fields)
                .filter(|face| face.shell.map(u32::from) == Some(shell.xmt()))?;
            let count = self.faces_by_shell.get(&shell.xmt()).map_or(0, Vec::len);
            return (count != 0).then_some(count);
        }

        let mut face_xmt = fields.first_face;
        let face_limit = self.kind_count(NodeKind::Face);
        let mut walked = BTreeSet::new();
        let mut count = 0usize;
        while let Some(target) = face_xmt {
            let current = u32::from(target);
            count = count.checked_add(1)?;
            (count <= face_limit).then_some(())?;
            // A chain that revisits a face never reaches the null reference.
            walked.insert(current).then_some(())?;
            let face = self
                .get(NodeKind::Face, current)
                .and_then(Node::face_fields)?;
            if face.shell.map(u32::from) != Some(shell.xmt()) {
                return None;
            }
            face_xmt = face.next_face;
        }
        (count != 0).then_some(count)
    }

    pub(crate) fn shell_face_xmts(&self, shell: &Node) -> Option<Vec<u32>> {
        // The face census validates the chain walked below.
        self.shell_face_count(shell)?;
        let mut faces = Vec::new();
        let fields = shell.shell_fields()?;
        if fields.last_face.is_some() {
            faces.extend(
                self.faces_by_shell
                    .get(&shell.xmt())
                    .into_iter()
                    .flatten()
                    .copied(),
            );
        } else {
            let mut face_xmt = fields.first_face;
            while let Some(target) = face_xmt {
                let current = u32::from(target);
                faces.push(current);
                face_xmt = self
                    .get(NodeKind::Face, current)
                    .and_then(Node::face_fields)
                    .and_then(|face| face.next_face);
            }
            faces.sort_unstable_by(Ord::cmp);
        }
        Some(faces)
    }
}

impl ReferenceRole {
    fn for_kind(kind: NodeKind) -> Option<Self> {
        match kind {
            NodeKind::Body => Some(Self::Body),
            NodeKind::Region => Some(Self::Region),
            NodeKind::Point => Some(Self::Point),
            NodeKind::Line
            | NodeKind::Circle
            | NodeKind::Ellipse
            | NodeKind::Intersection
            | NodeKind::TrimmedCurve
            | NodeKind::BCurve
            | NodeKind::SpCurve => Some(Self::Curve),
            NodeKind::Plane
            | NodeKind::Cylinder
            | NodeKind::Cone
            | NodeKind::Sphere
            | NodeKind::Torus
            | NodeKind::BlendSurface
            | NodeKind::OffsetSurface
            | NodeKind::SweptSurface
            | NodeKind::BSurface => Some(Self::Surface),
            _ => None,
        }
    }
}

/// Selected typed and ownership record spans.
struct FixedRecordSelection {
    typed: Vec<NodeCandidate>,
    ownership: Vec<NodeCandidate>,
}

impl FixedRecordSelection {
    fn matches_selection(&self, other: &Self) -> bool {
        if self.typed.len() != other.typed.len() || self.ownership.len() != other.ownership.len() {
            return false;
        }
        // Identity selection sorts each family by kind and XMT. Equal spans
        // and framing shifts therefore establish equal nodes without copying
        // payload bytes or constructing graph indices.
        for (left, right) in self
            .typed
            .iter()
            .chain(&self.ownership)
            .zip(other.typed.iter().chain(&other.ownership))
        {
            if left != right {
                return false;
            }
        }
        true
    }

    fn materialize(self, stream: &[u8]) -> Graph {
        let mut graph = Graph::default();
        for candidate in self.typed.into_iter().chain(self.ownership) {
            let Some(node) = candidate.materialize(stream) else {
                continue;
            };
            let key = (node.kind, node.xmt());

            graph.by_pos.insert(node.pos(), key);
            graph.nodes.insert(key, node);
        }
        graph.index_kinds();
        graph
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct NodeCandidate {
    kind: NodeKind,
    xmt: NonNullXmt,
    pos: usize,
    shift: usize,
    end: usize,
}

impl NodeCandidate {
    fn xmt(self) -> u32 {
        u32::from(self.xmt)
    }
    fn pos(self) -> usize {
        self.pos
    }
    fn end(self) -> usize {
        self.end
    }

    fn materialize(self, stream: &[u8]) -> Option<Node> {
        Some(Node {
            kind: self.kind,
            xmt: self.xmt,
            pos: self.pos,
            end: self.end,
            shift: self.shift,
            bytes: stream.get(self.pos..self.end)?.to_vec(),
        })
    }
}

/// The form and nine references of the FIN `fin_xmt` whose references begin at `at`.
fn fin_record_at(bytes: &[u8], mut at: usize, fin_xmt: u32) -> Option<(FinForm, [u32; 9])> {
    let refs = read_sequence_at::<9>(bytes, &mut at)?;
    let links = FinLinks {
        fin: fin_xmt,
        forward_fin: refs[2],
        backward_fin: refs[3],
        other_fin: XmtTarget::from_wire(refs[5]).map(u32::from),
        edge: XmtTarget::from_wire(refs[6]).map(u32::from),
    };
    Some((FinForm::classify(&links, *bytes.get(at)?)?, refs))
}

fn candidate_has_valid_family_framing(
    stream: &[u8],
    pos: usize,
    kind: NodeKind,
    xmt: NonNullXmt,
    shift: usize,
    end: usize,
    full_node_id_domain: bool,
) -> Option<()> {
    let bytes = stream.get(pos..end)?;
    // A complete topology graph is the positive witness for the full u32
    // identity domain. The baseline excludes high-entropy payload matches so
    // they cannot displace framed records before that graph proof exists.
    if matches!(
        kind,
        NodeKind::Shell
            | NodeKind::Face
            | NodeKind::Loop
            | NodeKind::Edge
            | NodeKind::Vertex
            | NodeKind::Region
            | NodeKind::Point
            | NodeKind::Line
            | NodeKind::Circle
            | NodeKind::Ellipse
            | NodeKind::Intersection
            | NodeKind::Plane
            | NodeKind::Cylinder
            | NodeKind::Cone
            | NodeKind::Sphere
            | NodeKind::Torus
            | NodeKind::BlendSurface
            | NodeKind::OffsetSurface
            | NodeKind::SweptSurface
            | NodeKind::BSurface
            | NodeKind::TrimmedCurve
            | NodeKind::BCurve
            | NodeKind::SpCurve
    ) && !full_node_id_domain
        && View::u32_be_at(bytes, 4 + shift).is_none_or(|node_id| node_id > 1_000_000)
    {
        return None;
    }
    match kind {
        NodeKind::Shell => {
            let mut at = 8 + shift;
            skip_sequence_at(bytes, &mut at, 8)?;
        }
        NodeKind::Face => {
            let mut at = 8 + shift;
            pointer::read_at(bytes, &mut at)?;
            View::f64_be_at(bytes, at)?.is_finite().then_some(())?;
            at += 8;
            skip_sequence_at(bytes, &mut at, 5)?;
            matches!(bytes.get(at), Some(b'+' | b'-')).then_some(())?;
        }
        NodeKind::Loop => {
            let mut at = 8 + shift;
            skip_sequence_at(bytes, &mut at, 4)?;
        }
        NodeKind::Edge => {
            let mut at = 8 + shift;
            pointer::read_at(bytes, &mut at)?;
            View::f64_be_at(bytes, at)?.is_finite().then_some(())?;
            at += 8;
            skip_sequence_at(bytes, &mut at, 7)?;
        }
        NodeKind::Fin => {
            fin_record_at(bytes, 4 + shift, u32::from(xmt))?;
        }
        NodeKind::Vertex => {
            let mut at = 8 + shift;
            skip_sequence_at(bytes, &mut at, 5)?;
            View::f64_be_at(bytes, at)?.is_finite().then_some(())?;
        }
        NodeKind::Point => {
            let mut at = 8 + shift;
            skip_sequence_at(bytes, &mut at, 4)?;
            let point = vec3_be_at(bytes, at)?;
            point
                .iter()
                .all(|value| (*value * 1000.0).is_finite())
                .then_some(())?;
        }
        _ => {}
    }
    Some(())
}

/// Whether an offset lies inside one of `extents`.
fn within_any(mut extents: Vec<std::ops::Range<usize>>) -> impl Fn(usize) -> bool {
    extents.sort_unstable_by_key(|extent| extent.start);
    // `reaches[i]` is the furthest end of the first `i + 1` extents by start.
    let mut reach = 0;
    let reaches = extents
        .iter()
        .map(|extent| {
            reach = reach.max(extent.end);
            reach
        })
        .collect::<Vec<_>>();
    move |offset| {
        extents
            .partition_point(|extent| extent.start <= offset)
            .checked_sub(1)
            .and_then(|last| reaches.get(last))
            .is_some_and(|&reach| offset < reach)
    }
}

#[cfg(test)]
mod tests;
