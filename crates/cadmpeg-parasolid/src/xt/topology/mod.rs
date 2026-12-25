// SPDX-License-Identifier: Apache-2.0
//! Parse supported fixed-record Parasolid topology.
//!
//! [`Graph`] indexes records by type and stream-scoped XMT identifier. Record
//! offsets connect nodes to analytic carriers in [`crate::xt::carrier`]. The
//! parser covers the fixed-record families used by a host's B-rep
//! reconstruction; unsupported framing and record types are absent from the
//! graph.
//!
//! The graph reads three host inputs: the fixed-record [`FixedLayout`], the
//! host's missing-value tolerance for spun-surface limits, and the
//! [`XtKind`] of the stream. One shared grammar serves every fixed-record profile.

#![deny(clippy::disallowed_methods)]

use cadmpeg_core::decode::View;
use cadmpeg_ir::geometry::surface_payloads::AxisRevolutionSurfaceConstruction;
use cadmpeg_ir::ids::{BodyId, CurveId};
use cadmpeg_ir::index::FastBuildHasher;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::Sense;
use cadmpeg_ir::units::{FinitePoint3, SumSquaresUnitVector3, UnitVector3};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::pointer;
use crate::precision::MM_PER_METRE;
use crate::xmt::{NonNullXmt, XmtTarget};
use crate::xt::framing::{
    first_schema_declaration, fixed_record_boundary, fixed_record_frames, read_sequence_at,
    read_xmt, scanned_record_end, skip_sequence_at,
};
use crate::xt::grouping::group_pairs;
use crate::xt::identity::XtIdScope;
use crate::xt::node_kind::NodeKind;
use crate::xt::record::FixedLayout;
use crate::xt::vec3_at::vec3_be_at;
use crate::xt::XtKind;

/// The largest attribute record whose bytes a byte scan masks (`parasolid.md` §4.1).
// resource-cap: MAX_MASKED_ATTRIBUTE_RECORD_BYTES = 2
const MAX_MASKED_ATTRIBUTE_RECORD_BYTES: usize = 16_384;

pub mod blend_surface_state;
use blend_surface_state::BlendSurfaceState;
pub mod offset_surface_state;
use offset_surface_state::OffsetSurfaceState;
mod primary_edges;
pub mod shell_roles;
use primary_edges::PrimaryFrames;
pub mod surface_curve_state;
use surface_curve_state::SurfaceCurveState;
pub mod trimmed_curve_state;
use trimmed_curve_state::TrimmedCurveState;

/// A supported fixed-record node with its XMT identifier and source offset.
#[derive(Debug, Clone)]
pub struct Node {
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
pub struct FaceFields {
    /// Attribute-list reference.
    pub attributes: Option<XmtTarget>,
    /// Face tolerance in Parasolid metres.
    tolerance: FiniteReal,
    /// Next face in the owning shell, or the null reference.
    next_face: Option<XmtTarget>,
    /// First loop reference.
    pub(crate) loop_xmt: Option<XmtTarget>,
    /// Owning shell reference.
    pub shell: Option<XmtTarget>,
    /// Surface-carrier reference.
    pub(crate) surface: Option<XmtTarget>,
    /// Decoded orientation: reversed for `-`, forward for any other byte.
    pub(crate) sense: Sense,
    /// Whether the sense byte is `+` or `-`.
    pub(crate) sense_stated: bool,
}

/// Decoded fields needed from a sequentially framed EDGE record.
#[derive(Debug, Clone, Copy)]
pub struct EdgeFields {
    /// Attribute-list reference.
    pub attributes: Option<XmtTarget>,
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
pub struct ShellFields {
    /// Attribute-list reference.
    pub attributes: Option<XmtTarget>,
    /// Owning body.
    pub body: Option<XmtTarget>,
    /// Next shell in the owning region.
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
pub struct LoopFields {
    /// Attribute-list reference.
    pub attributes: Option<XmtTarget>,
    /// First fin in the loop.
    fin: Option<XmtTarget>,
    /// Owning face.
    pub face: Option<XmtTarget>,
    /// Next loop owned by the same face, or the null reference.
    next_loop: Option<XmtTarget>,
}

/// The most references a BODY record's schema places before `res_size`.
const BODY_LEADING_REFERENCES_MAX: usize = 32;

/// The references of a vertex-loop FIN.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VertexLoopFinFields {
    /// Owning LOOP.
    pub loop_xmt: Option<XmtTarget>,
    /// The VERTEX the loop bounds the face at.
    pub vertex: Option<XmtTarget>,
}

/// Sequentially decoded FIN references and sense.
#[derive(Debug, Clone, Copy)]
pub struct FinFields {
    /// Attribute-list reference.
    pub attributes: Option<XmtTarget>,
    /// Owning loop.
    pub loop_xmt: Option<XmtTarget>,
    /// Forward fin in the ring.
    pub(crate) forward: Option<XmtTarget>,
    /// Backward fin in the ring.
    pub(crate) backward: Option<XmtTarget>,
    /// Vertex at this fin.
    pub vertex: Option<XmtTarget>,
    /// Edge carried by this fin.
    pub edge: Option<XmtTarget>,
    /// Partner fin on the opposite side of the edge.
    pub(crate) other: Option<XmtTarget>,
    /// Curve carried by this fin.
    pub(crate) curve_xmt: Option<XmtTarget>,
    /// Next fin in the fin ring of the vertex at this fin.
    pub(crate) next_at_vertex: Option<XmtTarget>,
    /// Decoded orientation.
    pub(crate) sense: Sense,
}

impl FinFields {
    /// The FIN whose vertex this FIN begins at: its partner, or the
    /// predecessor in its ring where it names no partner.
    pub(crate) fn opening_fin(&self) -> Option<XmtTarget> {
        self.other
            .filter(|target| u32::from(*target) > 1)
            .or(self.backward)
    }
}

/// The host reading of a LOOP whose FINs all state a forward link but whose
/// forward links are not all reciprocal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnpairedFinLink {
    /// The ring does not resolve.
    Refused,
    /// The ring follows its closed backward links, and the unpaired forward
    /// link is not read.
    BackwardRing,
}

/// The host reading of the end of a sheet-boundary dummy FIN whose vertex
/// is null.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DummyFinEnd {
    /// The end is unread, and the EDGE is withheld.
    Unread,
    /// The one VERTEX whose fin ring names the FIN gives its end, when that
    /// VERTEX is the partner FIN's start.
    VertexFinRing,
}

/// Why a face's linked loop boundary cannot be admitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaceLoopFailure {
    /// The face has no decoded FACE record.
    InvalidFace {
        /// FACE identity.
        face_xmt: u32,
    },
    /// The face's loop chain breaks.
    InvalidLoopChain {
        /// LOOP identity.
        loop_xmt: u32,
    },
    /// A FIN ring breaks.
    InvalidFinRing {
        /// LOOP identity.
        loop_xmt: u32,
        /// FIN identity.
        fin_xmt: u32,
    },
    /// The vertex-loop FIN of a LOOP references a VERTEX with no decoded
    /// record.
    UnresolvedLoopVertex {
        /// LOOP identity.
        loop_xmt: u32,
        /// FIN identity.
        fin_xmt: u32,
        /// VERTEX identity, or none when the FIN states no reference.
        vertex_xmt: Option<u32>,
    },
    /// A FIN references an EDGE with no decoded record.
    UnresolvedFinEdge {
        /// LOOP identity.
        loop_xmt: u32,
        /// FIN identity.
        fin_xmt: u32,
        /// EDGE identity, or none when the FIN states no reference.
        edge_xmt: Option<u32>,
    },
    /// The chain names a LOOP that is missing, that names no FACE, or that
    /// another FACE owns. The loops before that LOOP stay.
    LoopChainCut {
        /// LOOP identity.
        loop_xmt: u32,
        /// The LOOP whose `next_loop` pointer names it, when the chain reaches
        /// it after another LOOP.
        previous_xmt: Option<u32>,
    },
}

impl FaceLoopFailure {
    /// The LOOP whose own ring fails, when the failure is confined to one
    /// LOOP of an intact loop chain.
    #[must_use]
    pub(crate) const fn ring_loop(&self) -> Option<u32> {
        match self {
            Self::InvalidFinRing { loop_xmt, .. }
            | Self::UnresolvedLoopVertex { loop_xmt, .. }
            | Self::UnresolvedFinEdge { loop_xmt, .. } => Some(*loop_xmt),
            Self::InvalidFace { .. }
            | Self::InvalidLoopChain { .. }
            | Self::LoopChainCut { .. } => None,
        }
    }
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
            Self::UnresolvedLoopVertex {
                loop_xmt,
                fin_xmt,
                vertex_xmt,
            } => match vertex_xmt {
                Some(vertex_xmt) => write!(
                    f,
                    "vertex-loop FIN {fin_xmt} of LOOP {loop_xmt} refers to unresolved VERTEX {vertex_xmt}"
                ),
                None => write!(
                    f,
                    "vertex-loop FIN {fin_xmt} of LOOP {loop_xmt} has no VERTEX reference"
                ),
            },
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
            Self::LoopChainCut { loop_xmt, .. } => write!(
                f,
                "LOOP {loop_xmt} is missing, names no FACE, or another FACE owns it; the loops \
                 before it stay"
            ),
        }
    }
}

/// Sequentially decoded VERTEX fields.
#[derive(Debug, Clone, Copy)]
pub struct VertexFields {
    /// Attribute-list reference.
    pub attributes: Option<XmtTarget>,
    /// First fin of the vertex's fin ring.
    pub(crate) fin: Option<XmtTarget>,
    /// Referenced point record.
    pub(crate) point: Option<XmtTarget>,
    /// Vertex tolerance in Parasolid metres.
    tolerance: FiniteReal,
}

impl FaceFields {
    /// The face tolerance in Parasolid metres.
    pub(crate) fn tolerance(self) -> f64 {
        self.tolerance.get()
    }
}

impl EdgeFields {
    /// The edge tolerance in Parasolid metres.
    pub(crate) fn tolerance(self) -> f64 {
        self.tolerance.get()
    }
}

impl CurveEdgeWitness {
    /// The serialized edge tolerance in Parasolid metres.
    pub(crate) fn tolerance(self) -> f64 {
        self.tolerance.get()
    }
}

impl VertexFields {
    /// The vertex tolerance in Parasolid metres.
    pub(crate) fn tolerance(self) -> f64 {
        self.tolerance.get()
    }
}

impl Node {
    #[cfg(any(test, feature = "test-support"))]
    /// Bytes the identity encoding takes past its first word.
    pub fn shift(&self) -> usize {
        self.shift
    }

    /// Stream-scoped XMT identifier.
    pub fn xmt(&self) -> u32 {
        u32::from(self.xmt)
    }
    /// Record type-tag offset in the inflated stream.
    pub fn pos(&self) -> usize {
        self.pos
    }
    /// Parasolid node type.
    pub fn kind(&self) -> NodeKind {
        self.kind
    }
    /// Retained record bytes, starting at the type tag.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
    /// Kernel node identity serialized by fixed topology families.
    pub fn node_id(&self) -> Option<u32> {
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
    pub fn attribute_field_offset(&self) -> Option<usize> {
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
    pub fn end(&self) -> usize {
        self.end
    }

    /// Decode the common-header sense and the following payload offset.
    pub fn common_header(&self) -> Option<(Sense, usize)> {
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
    pub fn byte_at(&self, offset: usize) -> Option<u8> {
        self.bytes.get(offset + self.shift).copied()
    }

    /// Read a big-endian floating-point field at its logical record offset.
    pub fn f64_at(&self, offset: usize) -> Option<f64> {
        View::f64_be_at(&self.bytes, offset + self.shift)
    }

    /// Read a big-endian unsigned 32-bit field at a logical record offset.
    pub fn u32_at(&self, offset: usize) -> Option<u32> {
        View::u32_be_at(&self.bytes, offset + self.shift)
    }

    /// Decode FACE fields while accumulating every preceding large-index shift.
    pub fn face_fields(&self) -> Option<FaceFields> {
        (self.kind == NodeKind::Face).then_some(())?;
        let mut at = 8 + self.shift;
        let attributes = pointer::read_at(&self.bytes, &mut at)?;
        let tolerance = FiniteReal::new(View::f64_be_at(&self.bytes, at)?)?;
        at += 8;
        let refs = read_sequence_at::<5>(&self.bytes, &mut at)?;
        let marker = *self.bytes.get(at)?;
        let sense = if marker == b'-' {
            Sense::Reversed
        } else {
            Sense::Forward
        };
        Some(FaceFields {
            attributes: XmtTarget::from_wire(attributes),
            tolerance,
            next_face: XmtTarget::from_wire(refs[0]),
            loop_xmt: XmtTarget::from_wire(refs[2]),
            shell: XmtTarget::from_wire(refs[3]),
            surface: XmtTarget::from_wire(refs[4]),
            sense,
            sense_stated: matches!(marker, b'+' | b'-'),
        })
    }

    /// The `res_linear` (metres) and `body_type` byte of a BODY record read
    /// from its fixed fields: some leading references, `res_size`,
    /// `res_linear`, three references, the byte `1`, the owner reference, the
    /// body type (`1`, `2`, `3`, or `6`), the state byte, and seven topology
    /// references. The count of leading references varies with the schema, so
    /// the reading is the one count whose `res_size` lies in `[1, 1e6]` and
    /// whose `res_linear` lies in `(0, 1e-2]`, where exactly one count does.
    ///
    /// `stream` holds the record at the node's position: the node keeps only
    /// the fixed prefix that its layout frames.
    pub(crate) fn fixed_body_resolution(&self, stream: &[u8]) -> Option<(f64, u8)> {
        (self.kind == NodeKind::Body).then_some(())?;
        let bytes = stream.get(self.pos..)?;
        let read = |leading: usize| -> Option<(f64, u8)> {
            let mut at = 8 + self.shift;
            skip_sequence_at(bytes, &mut at, leading)?;
            let size = View::f64_be_at(bytes, at)?;
            let linear = View::f64_be_at(bytes, at + 8)?;
            at += 16;
            skip_sequence_at(bytes, &mut at, 3)?;
            (bytes.get(at) == Some(&1)).then_some(())?;
            at += 1;
            pointer::read_at(bytes, &mut at)?;
            let body_type = *bytes.get(at)?;
            matches!(body_type, 1 | 2 | 3 | 6).then_some(())?;
            at += 2;
            skip_sequence_at(bytes, &mut at, 7)?;
            ((1.0..=1.0e6).contains(&size) && linear > 0.0 && linear <= 1.0e-2)
                .then_some((linear, body_type))
        };
        let mut readings = (0..=BODY_LEADING_REFERENCES_MAX).filter_map(read);
        let reading = readings.next()?;
        readings.next().is_none().then_some(reading)
    }

    /// Decode EDGE fields while accumulating every preceding large-index shift.
    pub fn edge_fields(&self) -> Option<EdgeFields> {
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
    pub fn shell_fields(&self) -> Option<ShellFields> {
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
    pub fn loop_fields(&self) -> Option<LoopFields> {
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

    /// The FIN references and the sense byte that select the form of this
    /// FIN, with cumulative large-index shifts.
    fn fin_form(&self) -> Option<([u32; 9], u8, Option<crate::topology::fin::FinForm>)> {
        (self.kind == NodeKind::Fin).then_some(())?;
        let mut at = 4 + self.shift;
        let refs = read_sequence_at::<9>(&self.bytes, &mut at)?;
        let sense = *self.bytes.get(at)?;
        let links = crate::topology::fin::FinLinks {
            fin: self.xmt(),
            forward_fin: refs[2],
            backward_fin: refs[3],
            other_fin: XmtTarget::from_wire(refs[5]).map(u32::from),
            edge: XmtTarget::from_wire(refs[6]).map(u32::from),
        };
        Some((
            refs,
            sense,
            crate::topology::fin::FinForm::classify(&links, sense),
        ))
    }

    fn decoded_fin(&self) -> Option<DecodedFin> {
        let (refs, _, Some(form)) = self.fin_form()? else {
            return None;
        };
        Some(match form {
            crate::topology::fin::FinForm::Edge(sense) => DecodedFin::Edge(FinFields {
                attributes: XmtTarget::from_wire(refs[0]),
                loop_xmt: XmtTarget::from_wire(refs[1]),
                forward: XmtTarget::from_wire(refs[2]),
                backward: XmtTarget::from_wire(refs[3]),
                vertex: XmtTarget::from_wire(refs[4]),
                other: XmtTarget::from_wire(refs[5]),
                edge: XmtTarget::from_wire(refs[6]),
                curve_xmt: XmtTarget::from_wire(refs[7]),
                next_at_vertex: XmtTarget::from_wire(refs[8]),
                sense,
            }),
            crate::topology::fin::FinForm::VertexLoop => {
                DecodedFin::VertexLoop(VertexLoopFinFields {
                    loop_xmt: XmtTarget::from_wire(refs[1]),
                    vertex: XmtTarget::from_wire(refs[4]),
                })
            }
        })
    }

    /// Decode the references of an edge FIN with cumulative large-index
    /// shifts: a FIN that `crate::topology::fin::FinForm` classifies as an
    /// edge FIN.
    pub fn fin_fields(&self) -> Option<FinFields> {
        match self.decoded_fin()? {
            DecodedFin::Edge(fields) => Some(fields),
            DecodedFin::VertexLoop(_) => None,
        }
    }

    /// Decode the references of a vertex-loop FIN with cumulative
    /// large-index shifts: a FIN that `crate::topology::fin::FinForm`
    /// classifies as the single FIN of a vertex loop.
    pub fn vertex_loop_fin_fields(&self) -> Option<VertexLoopFinFields> {
        match self.decoded_fin()? {
            DecodedFin::VertexLoop(fields) => Some(fields),
            DecodedFin::Edge(_) => None,
        }
    }

    /// Decode VERTEX fields with cumulative large-index shifts.
    pub fn vertex_fields(&self) -> Option<VertexFields> {
        (self.kind == NodeKind::Vertex).then_some(())?;
        let mut at = 8 + self.shift;
        let refs = read_sequence_at::<5>(&self.bytes, &mut at)?;
        let tolerance = FiniteReal::new(View::f64_be_at(&self.bytes, at)?)?;
        Some(VertexFields {
            attributes: XmtTarget::from_wire(refs[0]),
            fin: XmtTarget::from_wire(refs[1]),
            point: XmtTarget::from_wire(refs[4]),
            tolerance,
        })
    }

    /// The stream offset of a POINT's coordinate vector.
    pub fn point_coordinate_offset(&self) -> Option<usize> {
        (self.kind == NodeKind::Point).then_some(())?;
        let mut at = 8 + self.shift;
        skip_sequence_at(&self.bytes, &mut at, 4)?;
        vec3_be_at(&self.bytes, at)?;
        self.pos.checked_add(at)
    }

    /// Decode a fully framed POINT position into model millimeters.
    pub fn point_position(&self) -> Option<FinitePoint3> {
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
    pub fn surface_geometry(&self) -> Option<cadmpeg_ir::geometry::SurfaceGeometry> {
        self.surface_record()?.ok()
    }

    /// The support surface reference of this `OFFSET_SURF` record.
    pub(crate) fn offset_support(&self) -> Option<u32> {
        if self.kind != NodeKind::OffsetSurface {
            return None;
        }
        self.reference_targets()
            .into_iter()
            .find_map(|(role, target)| (role == ReferenceRole::Surface).then_some(target))
    }

    /// Why this graph-owned fixed analytic surface carrier has no surface.
    pub(crate) fn surface_refusal(&self) -> Option<crate::xt::carrier::SurfaceRefusal> {
        self.surface_record()?.err()
    }

    fn surface_record(
        &self,
    ) -> Option<Result<cadmpeg_ir::geometry::SurfaceGeometry, crate::xt::carrier::SurfaceRefusal>>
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
        Some(crate::xt::carrier::decode_surface_record(
            &self.bytes,
            self.kind,
            payload_shift,
        ))
    }

    /// Decode this graph-owned fixed analytic curve carrier.
    pub fn curve_geometry(&self) -> Option<cadmpeg_ir::geometry::CurveGeometry> {
        matches!(
            self.kind,
            NodeKind::Line | NodeKind::Circle | NodeKind::Ellipse
        )
        .then_some(())?;
        let payload_shift = self.common_header()?.1.checked_sub(19)?;
        crate::xt::carrier::decode_curve_record(&self.bytes, self.kind, payload_shift)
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
                if self.bytes.get(at) != Some(&b'R') {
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
            NodeKind::TrimmedCurve => {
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

#[derive(Debug, Clone, Copy)]
enum DecodedFin {
    Edge(FinFields),
    VertexLoop(VertexLoopFinFields),
}

/// An index of supported records keyed by `(node type, XMT identifier)`.
#[derive(Debug, Default)]
pub struct Graph {
    nodes: BTreeMap<(NodeKind, u32), Node>,
    by_pos: BTreeMap<usize, (NodeKind, u32)>,
    /// Record keys grouped by kind in their physical stream order.
    by_kind: BTreeMap<NodeKind, Vec<(NodeKind, u32)>>,
    /// Pre-decoded FIN forms keyed by FIN XMT identifier.
    fin_cache: HashMap<u32, DecodedFin, FastBuildHasher>,
    /// XMT identifiers of admitted EDGE records.
    edge_xmts: HashSet<u32, FastBuildHasher>,
    /// Sole EDGE XMT per curve, or None for multiple edges even if a FIN is invalid.
    edge_by_curve: HashMap<u32, Option<u32>, FastBuildHasher>,
    /// XMT identifiers of admitted VERTEX records.
    vertex_xmts: HashSet<u32, FastBuildHasher>,
    /// FACE identities grouped by their SHELL reference, in physical order.
    faces_by_shell: BTreeMap<u32, Vec<u32>>,
    primary_edge_refusals: Vec<(u32, std::ops::Range<usize>)>,
    /// Supported non-EDGE nodes of a terminated sequence that the graph
    /// leaves out, by kind, XMT, and byte range.
    primary_node_refusals: Vec<(NodeKind, u32, std::ops::Range<usize>)>,
    /// The stored `res_linear` (metres) of each BODY node, by XMT.
    body_linear_resolutions: BTreeMap<u32, f64>,
    /// The stored `body_type` byte of each BODY node, by XMT.
    body_types: BTreeMap<u32, u8>,
    primary_unread_from: Option<usize>,
    /// Whether the stream opens with no transmit header that primary framing
    /// reads.
    primary_header_unread: bool,
    /// The node ranges of a terminated primary sequence.
    primary_records: Option<Vec<std::ops::Range<usize>>>,
    /// Framed primary node families that state model content no consumer
    /// reads, by node type.
    primary_family_counts: BTreeMap<u16, u32>,
    /// Whether the stream's LIMIT schema carries the inserted `term_use`
    /// field.
    primary_limit_term_use: bool,
    /// The fields of each framed BODY node, by XMT, that hold a value the
    /// decode does not project.
    body_unprojected_fields: BTreeMap<u32, Vec<&'static str>>,
    /// The child BODY nodes, in list order, of each BODY whose `child` list
    /// reads as the parts of its regions, by XMT.
    body_child_parts: BTreeMap<u32, Vec<u32>>,
    /// Numeric schema base without established field lists, when the stream
    /// declares one.
    unestablished_base: Option<crate::records::UnestablishedBase>,
    /// Direct schema whose node sequence frames with an assumed field-list
    /// set.
    assumed_schema: Option<crate::records::AssumedSchema>,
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
pub struct TrimmedCurve {
    /// Cross-reference index (XMT) of the tag-133 record.
    pub xmt: u32,
    /// Checked basis reference and trim parameter range.
    pub state: TrimmedCurveState,
    /// Record type-tag offset in the inflated stream.
    pub pos: usize,
}

/// A type-137 curve-on-surface wrapper.
#[derive(Debug, Clone, Copy)]
pub struct SurfaceCurve {
    /// Cross-reference index of the `SP_CURVE` record.
    pub xmt: u32,
    /// Checked surface, pcurve, and original-curve references.
    pub state: SurfaceCurveState,
    /// Record type-tag offset in the inflated stream.
    pub pos: usize,
}

/// Admitted serialized offset-surface status discriminator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "char", into = "char")]
pub enum OffsetSurfaceDiscriminator {
    /// Standard serialized status.
    V,
    /// Standard serialized status.
    I,
    /// Standard serialized status.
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
pub struct OffsetSurface {
    /// Cross-reference index of the offset surface record.
    pub xmt: u32,
    /// Serialized `V`, `I`, or `U` discriminator.
    pub discriminator: OffsetSurfaceDiscriminator,
    /// Serialized true-offset flag.
    pub true_offset: bool,
    /// Checked support reference and signed model distance.
    pub state: OffsetSurfaceState,
    /// Surface sense of the record header, which equals the sense of the
    /// support.
    pub(crate) sense: Sense,
    /// Record type-tag offset in the inflated stream.
    pub pos: usize,
}

/// A type-56 rolling-ball blend surface.
#[derive(Debug, Clone, Copy)]
pub struct BlendSurface {
    /// Cross-reference index of the blend surface record.
    pub xmt: u32,
    /// Serialized subtype byte.
    pub(crate) subtype: u8,
    /// Checked supports, source-admitted offsets, and thumb weights.
    pub state: BlendSurfaceState,
    /// Record type-tag offset in the inflated stream.
    pub pos: usize,
}

/// A type-67 swept surface: a section curve translated along a unit direction.
#[derive(Debug, Clone, Copy)]
pub struct SweptSurface {
    /// Cross-reference index of the swept surface record.
    pub xmt: u32,
    /// Section curve reference.
    pub section: u32,
    /// Unit sweep direction.
    pub direction: SumSquaresUnitVector3,
    /// Whether the record states a scale, which the sweep does not apply.
    pub scale_stated: bool,
    /// Record type-tag offset in the inflated stream.
    pub pos: usize,
}

/// A type-68 spun surface: a profile revolved about an axis.
#[derive(Debug, Clone, Copy)]
pub struct SpunSurface {
    /// Cross-reference index of the spun surface record.
    pub xmt: u32,
    /// Profile curve reference.
    pub profile: u32,
    /// A point on the spin axis, in metres.
    pub(crate) base: [f64; 3],
    /// Unit spin-axis direction.
    pub axis: SumSquaresUnitVector3,
    /// Whether the angular limit fields are all null.
    pub full_revolution: bool,
    /// Record type-tag offset in the inflated stream.
    pub(crate) pos: usize,
}

/// A type-38 surface-intersection construction record.
#[derive(Debug, Clone, Copy)]
pub struct CompositeCurve {
    /// Cross-reference index of the curve record.
    pub xmt: u32,
    /// Five ordered common-header references.
    pub header_references: [Option<XmtTarget>; 5],
    /// Serialized orientation sense.
    pub sense: bool,
    /// Six ordered construction references.
    pub references: [Option<XmtTarget>; 6],
    /// Record type-tag offset in the inflated stream.
    pub pos: usize,
    /// The offset past the record's last read field.
    pub(crate) end: usize,
}

/// Decode validated type-38 surface-intersection construction records.
pub fn composite_curves(stream: &[u8], layout: &dyn FixedLayout) -> Vec<CompositeCurve> {
    Graph::parse(stream, layout).composite_curves()
}

impl Graph {
    /// Decode validated type-38 surface-intersection construction records.
    pub fn composite_curves(&self) -> Vec<CompositeCurve> {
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
///
/// `kind` is the stream form the host classified. A Deltas overlay and an
/// unresolved payload carry no compact first-use instance.
pub fn declared_composite_curves(
    stream: &[u8],
    layout: &dyn FixedLayout,
    kind: XtKind,
) -> Vec<CompositeCurve> {
    if matches!(kind, XtKind::Deltas | XtKind::Unresolved) {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some((at, identity_at)) = layout.find_schema_declaration(stream, pos) {
        if let Some(curve) = declared_composite_curve_at(stream, at, identity_at) {
            out.push(curve);
        }
        pos = at + 1;
    }
    out
}

fn declared_composite_curve_at(
    stream: &[u8],
    pos: usize,
    identity_at: usize,
) -> Option<CompositeCurve> {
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
pub fn blend_surfaces(stream: &[u8], layout: &dyn FixedLayout) -> Vec<BlendSurface> {
    Graph::parse(stream, layout).blend_surfaces()
}

impl Graph {
    /// Decode validated type-56 rolling-ball blend surfaces.
    pub(crate) fn blend_surfaces(&self) -> Vec<BlendSurface> {
        self.of_kind(NodeKind::BlendSurface)
            .filter_map(|node| {
                let mut at = node.common_header()?.1;
                let subtype = *node.bytes.get(at)?;
                matches!(subtype, b'R' | b'E').then_some(())?;
                at += 1;
                let refs = read_sequence_at::<3>(&node.bytes, &mut at)?;
                let values = [
                    View::f64_be_at(&node.bytes, at)?,
                    View::f64_be_at(&node.bytes, at + 8)?,
                    View::f64_be_at(&node.bytes, at + 16)?,
                    View::f64_be_at(&node.bytes, at + 24)?,
                ];
                at = at.checked_add(32)?;
                let _tail = read_sequence_at::<4>(&node.bytes, &mut at)?;
                Some(BlendSurface {
                    xmt: node.xmt(),
                    subtype,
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

/// Decode validated type-60 offset-surface records.
pub fn offset_surfaces(stream: &[u8], layout: &dyn FixedLayout) -> Vec<OffsetSurface> {
    Graph::parse(stream, layout).offset_surfaces()
}

impl Graph {
    /// Decode validated type-60 offset-surface records.
    pub fn offset_surfaces(&self) -> Vec<OffsetSurface> {
        self.of_kind(NodeKind::OffsetSurface)
            .filter_map(|node| {
                let (sense, mut at) = node.common_header()?;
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
                    sense,
                    pos: node.pos(),
                })
            })
            .collect()
    }
}

/// Whether `value` is the null real of the format.
fn is_null_real(value: f64) -> bool {
    value.to_bits() == crate::xt::driver::MISSING_TOLERANCE.to_bits()
}

/// Whether the limits of a `SPUN_SURF` select a full revolution: the first
/// components of `start` and `end`, then `start_param` and `end_param`.
#[must_use]
pub fn is_full_revolution(limits: [f64; 4]) -> bool {
    limits.into_iter().all(is_null_real)
}

/// The full revolution of `profile` about the unit `axis` through `base`, a
/// point in metres. `None` where the axis is not a unit vector or the point is
/// not finite.
#[must_use]
pub fn spun_construction(
    profile: CurveId,
    base: [f64; 3],
    axis: [f64; 3],
) -> Option<AxisRevolutionSurfaceConstruction> {
    let origin = FinitePoint3::new(Point3::new(
        base[0] * MM_PER_METRE,
        base[1] * MM_PER_METRE,
        base[2] * MM_PER_METRE,
    ))?;
    let axis = SumSquaresUnitVector3::new(Vector3::new(axis[0], axis[1], axis[2]))?;
    let direction = UnitVector3::new(*axis.as_raw())?;
    Some(AxisRevolutionSurfaceConstruction::from_parts(
        profile, origin, direction,
    ))
}

impl Graph {
    /// Decode validated type-67 swept-surface records.
    pub fn swept_surfaces(&self) -> Vec<SweptSurface> {
        self.of_kind(NodeKind::SweptSurface)
            .filter_map(|node| {
                let mut at = node.common_header()?.1;
                let section = pointer::read_at(&node.bytes, &mut at)?;
                let direction = vec3_be_at(&node.bytes, at)?;
                let direction = SumSquaresUnitVector3::new(Vector3::new(
                    direction[0],
                    direction[1],
                    direction[2],
                ))?;
                let scale = View::f64_be_at(&node.bytes, at + 24)?;
                (section > 1 && scale.is_finite()).then_some(())?;
                Some(SweptSurface {
                    xmt: node.xmt(),
                    section,
                    direction,
                    scale_stated: !is_null_real(scale),
                    pos: node.pos(),
                })
            })
            .collect()
    }
}

impl Graph {
    /// Decode validated type-68 spun-surface records.
    pub fn spun_surfaces(&self) -> Vec<SpunSurface> {
        self.of_kind(NodeKind::SpunSurface)
            .filter_map(|node| {
                let mut at = node.common_header()?.1;
                let profile = pointer::read_at(&node.bytes, &mut at)?;
                let base = vec3_be_at(&node.bytes, at)?;
                let axis = vec3_be_at(&node.bytes, at + 24)?;
                let limits = [
                    View::f64_be_at(&node.bytes, at + 48)?,
                    View::f64_be_at(&node.bytes, at + 72)?,
                    View::f64_be_at(&node.bytes, at + 96)?,
                    View::f64_be_at(&node.bytes, at + 104)?,
                ];
                let axis = SumSquaresUnitVector3::new(Vector3::new(axis[0], axis[1], axis[2]))?;
                (profile > 1 && base.iter().all(|value| value.is_finite())).then_some(())?;
                Some(SpunSurface {
                    xmt: node.xmt(),
                    profile,
                    base,
                    axis,
                    full_revolution: is_full_revolution(limits),
                    pos: node.pos(),
                })
            })
            .collect()
    }
}

/// Decode type-137 surface-curve records as aliases of their 3D basis curves.
pub fn surface_curves(stream: &[u8], layout: &dyn FixedLayout) -> Vec<SurfaceCurve> {
    Graph::parse(stream, layout).surface_curves()
}

impl Graph {
    /// Decode validated type-137 surface-curve records.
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
pub fn trimmed_curves(stream: &[u8], layout: &dyn FixedLayout) -> Vec<TrimmedCurve> {
    Graph::parse(stream, layout).trimmed_curves()
}

impl Graph {
    /// Decode validated type-133 trimmed-curve records.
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
    ///
    /// `layout` supplies the fixed-record lengths and payload shifts.
    pub fn parse(stream: &[u8], layout: &dyn FixedLayout) -> Graph {
        Self::parse_fixed(stream, None, layout)
    }

    fn parse_fixed(
        stream: &[u8],
        frames: Option<&PrimaryFrames>,
        layout: &dyn FixedLayout,
    ) -> Graph {
        let declaration = first_schema_declaration(layout, stream);
        let baseline_records =
            Self::select_fixed_records(stream, false, frames, layout, declaration);
        let full_records = Self::select_fixed_records(stream, true, frames, layout, declaration);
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
        self.fin_cache.clear();
        let fin_keys = self.by_kind.get(&NodeKind::Fin);
        let fin_count = fin_keys.map_or(0, Vec::len);
        if self.fin_cache.capacity() < fin_count {
            self.fin_cache
                .reserve(fin_count - self.fin_cache.capacity());
        }
        for key in fin_keys.into_iter().flatten() {
            if let Some(decoded) = self.nodes.get(key).and_then(Node::decoded_fin) {
                self.fin_cache.insert(key.1, decoded);
            }
        }
        self.edge_xmts.clear();
        self.edge_by_curve.clear();
        for key in self.by_kind.get(&NodeKind::Edge).into_iter().flatten() {
            self.edge_xmts.insert(key.1);
            if let Some(curve) = self
                .nodes
                .get(key)
                .and_then(Node::edge_fields)
                .and_then(|edge| edge.curve)
            {
                self.edge_by_curve
                    .entry(u32::from(curve))
                    .and_modify(|edge| *edge = None)
                    .or_insert(Some(key.1));
            }
        }
        self.vertex_xmts.clear();
        for key in self.by_kind.get(&NodeKind::Vertex).into_iter().flatten() {
            self.vertex_xmts.insert(key.1);
        }
    }

    /// Mark the bytes inside complete numeric attribute records (types 81, 82
    /// and 83) that end at a record boundary (`parasolid.md` §4.1). Their
    /// references, counts and values can read as node tags, and a tag match
    /// there can otherwise take the bytes of the node that follows or
    /// duplicate a real node's identity.
    fn attribute_record_interiors(
        stream: &[u8],
        layout: &dyn FixedLayout,
        declaration: Option<usize>,
    ) -> Vec<bool> {
        let mut interior: Vec<_> = stream.iter().map(|_| false).collect();
        for pos in 0..stream.len() {
            if stream[pos] != 0 || !matches!(stream.get(pos + 1), Some(0x51..=0x53)) {
                continue;
            }
            // The index of a complete node can have the same bytes as the tag.
            let is_node_index = pos.checked_sub(2).is_some_and(|start| {
                stream[start] == 0
                    && !interior[start]
                    && NodeKind::try_from(stream[start + 1]).is_ok_and(|kind| {
                        fixed_record_frames(layout, stream, start).any(|frame| {
                            let end =
                                scanned_record_end(layout, stream, start, kind, frame, declaration);
                            fixed_record_boundary(layout, stream, end)
                        })
                    })
            });
            if is_node_index {
                continue;
            }
            let Some(end) = crate::xt::attribute::attribute_record_end(stream, pos) else {
                continue;
            };
            // Schema text and node fields can read as a tag with a huge count. Masking that span
            // would hide every real node inside it.
            if end - pos > MAX_MASKED_ATTRIBUTE_RECORD_BYTES {
                continue;
            }
            if fixed_record_boundary(layout, stream, end) {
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
        layout: &dyn FixedLayout,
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
            for candidate in Self::fixed_record_candidates(
                stream,
                pos,
                kind,
                full_node_id_domain,
                layout,
                declaration,
            )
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
                let attribute_interiors =
                    Self::attribute_record_interiors(stream, layout, declaration);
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
                let inside = within_any(crate::xt::lane::counted_lane_extents(stream));
                ownership_candidates.retain(|candidate| !inside(candidate.pos()));
            }
        }

        // Resolve physical overlap before identity uniqueness. A candidate
        // that is wholly contained in a selected record is payload data, not
        // a second serialized node. Counting it first can invalidate the real
        // node and make otherwise stable identities depend on unrelated bytes.
        let non_overlapping = Self::select_non_overlapping_candidates(stream, candidates, layout);
        let resolved = Self::without_unbounded_duplicates(stream, non_overlapping, layout);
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
            Self::select_non_overlapping_candidates(stream, ownership_candidates, layout);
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
        layout: &dyn FixedLayout,
    ) -> Vec<NodeCandidate> {
        let mut bounded = BTreeMap::<(NodeKind, u32), (usize, usize)>::new();
        for node in &candidates {
            let (total, at_boundary) = bounded.entry((node.kind, node.xmt())).or_default();
            *total += 1;
            if fixed_record_boundary(layout, stream, node.end()) {
                *at_boundary += 1;
            }
        }
        candidates
            .into_iter()
            .filter(|node| {
                bounded
                    .get(&(node.kind, node.xmt()))
                    .is_none_or(|&(total, at_boundary)| {
                        total == 1
                            || at_boundary != 1
                            || fixed_record_boundary(layout, stream, node.end())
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
        layout: &dyn FixedLayout,
        declaration: Option<usize>,
    ) -> [Option<NodeCandidate>; 2] {
        let mut candidates = [None; 2];
        let mut count = 0;
        for frame in fixed_record_frames(layout, stream, pos) {
            let end = scanned_record_end(layout, stream, pos, kind, frame, declaration);
            let Some(()) = candidate_has_valid_family_framing(
                stream,
                pos,
                (kind, u32::from(frame.xmt())),
                frame.shift(),
                end,
                full_node_id_domain,
                false,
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
            .filter(|candidate| fixed_record_boundary(layout, stream, candidate.end()));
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
        layout: &dyn FixedLayout,
    ) -> Vec<NodeCandidate> {
        nodes.sort_by(|left, right| {
            left.pos()
                .cmp(&right.pos())
                .then_with(|| left.end().cmp(&right.end()))
        });
        let mut selected = Vec::new();
        let mut start = 0;
        while let Some(first) = nodes.get(start).copied() {
            if fixed_record_boundary(layout, stream, first.end()) {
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
                    .filter(|candidate| fixed_record_boundary(layout, stream, candidate.end()))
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

    /// Return pre-decoded edge-FIN fields for `xmt` in O(1).
    pub(crate) fn fin_fields_of(&self, xmt: u32) -> Option<FinFields> {
        match self.fin_cache.get(&xmt)? {
            DecodedFin::Edge(fields) => Some(*fields),
            DecodedFin::VertexLoop(_) => None,
        }
    }

    /// Return pre-decoded vertex-loop-FIN fields for `xmt` in O(1).
    pub(crate) fn vertex_loop_fin_fields_of(&self, xmt: u32) -> Option<VertexLoopFinFields> {
        match self.fin_cache.get(&xmt)? {
            DecodedFin::VertexLoop(fields) => Some(*fields),
            DecodedFin::Edge(_) => None,
        }
    }

    fn fin_target_fields(&self, target: Option<XmtTarget>) -> Option<FinFields> {
        self.fin_fields_of(u32::from(target?))
    }

    fn has_edge_target(&self, target: Option<XmtTarget>) -> bool {
        target.is_some_and(|xmt| self.edge_xmts.contains(&u32::from(xmt)))
    }

    fn has_vertex_target(&self, target: Option<XmtTarget>) -> bool {
        target.is_some_and(|xmt| self.vertex_xmts.contains(&u32::from(xmt)))
    }

    /// Look up a node by record type and XMT identifier.
    pub fn get(&self, kind: NodeKind, xmt: u32) -> Option<&Node> {
        self.nodes.get(&(kind, xmt))
    }

    /// Look up a node by record type and serialized reference.
    pub(crate) fn get_target(&self, kind: NodeKind, target: Option<XmtTarget>) -> Option<&Node> {
        self.get(kind, u32::from(target?))
    }

    /// Look up the node whose type tag starts at `pos`.
    pub fn at_pos(&self, pos: usize) -> Option<&Node> {
        let &(kind, xmt) = self.by_pos.get(&pos)?;
        self.get(kind, xmt)
    }

    /// Iterate every admitted node in `(kind, XMT)` key order.
    pub fn nodes(&self) -> impl Iterator<Item = &Node> {
        self.nodes.values()
    }

    /// Iterate nodes of one record type in physical record order.
    pub fn of_kind(&self, kind: NodeKind) -> impl Iterator<Item = &Node> {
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
    pub fn kind_count(&self, kind: NodeKind) -> usize {
        self.by_kind.get(&kind).map_or(0, Vec::len)
    }

    /// Resolve one current XMT identity from a unique kernel node identity.
    pub fn unique_xmt_by_node_id(&self, kind: NodeKind, node_id: u32) -> Option<u32> {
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
        for fields in self.fin_cache.values().filter_map(|decoded| match decoded {
            DecodedFin::Edge(fields) => Some(fields),
            DecodedFin::VertexLoop(_) => None,
        }) {
            if let Some(reference) = fields
                .curve_xmt
                .map(u32::from)
                .filter(|reference| *reference > 1)
            {
                references.insert(reference);
            }
        }
        for node in self.of_kind(NodeKind::BlendSurface) {
            let Some((_, mut at)) = node.common_header() else {
                continue;
            };
            if node.bytes.get(at) != Some(&b'R') {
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

    /// Resolve the exact witnesses of the unique edge carrying a curve.
    pub(crate) fn unique_curve_edge_witness(&self, curve_xmt: u32) -> Option<CurveEdgeWitness> {
        let edge_xmt = (*self.edge_by_curve.get(&curve_xmt)?)?;
        let edge = self.nodes.get(&(NodeKind::Edge, edge_xmt))?.edge_fields()?;
        let first_fin = self.fin_target_fields(edge.fin)?;
        let second_fin = self.fin_target_fields(first_fin.other.or(first_fin.forward))?;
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
    pub fn body_shape_shells(&self) -> impl Iterator<Item = &Node> + '_ {
        self.of_kind(NodeKind::Shell)
            .filter(|shell| self.is_body_shape_shell(shell))
    }

    /// Return the SHELL nodes that define a body shape, with the shells whose
    /// BODY reference is null and whose REGION names a BODY record, which then
    /// owns the shell.
    pub(crate) fn projected_shells(&self) -> Vec<&Node> {
        self.of_kind(NodeKind::Shell)
            .filter(|shell| self.is_body_shape_shell(shell) || self.is_region_owned_shell(shell))
            .collect()
    }

    /// The BODY record that owns `shell`: the one its BODY reference names,
    /// or, when that reference is null, the one its REGION names.
    pub(crate) fn shell_owner_body(&self, shell: &Node) -> Option<u32> {
        let fields = shell.shell_fields()?;
        match fields.body.map(u32::from) {
            Some(body) => Some(body),
            None => self.region_body(fields.region.map(u32::from)?),
        }
    }

    /// The BODY record that the REGION `region` names, when the REGION and
    /// the BODY are both stored.
    pub(crate) fn region_body(&self, region: u32) -> Option<u32> {
        let node = self.get(NodeKind::Region, region)?;
        let mut at = 8 + node.shift;
        let [_, body] = read_sequence_at::<2>(&node.bytes, &mut at)?;
        (body > 1 && self.get(NodeKind::Body, body).is_some()).then_some(body)
    }

    /// The BODY records that some REGION record names.
    pub(crate) fn region_named_bodies(&self) -> BTreeSet<u32> {
        self.of_kind(NodeKind::Region)
            .filter_map(|region| self.region_body(region.xmt()))
            .collect()
    }

    /// The FACE records that name `shell` as their SHELL, in physical order,
    /// whether or not the shell's face chain reaches them.
    pub(crate) fn faces_naming_shell(&self, shell: u32) -> &[u32] {
        self.faces_by_shell.get(&shell).map_or(&[], Vec::as_slice)
    }

    /// The faces that a LOOP record names as its face.
    pub(crate) fn loop_named_faces(&self) -> BTreeSet<u32> {
        self.of_kind(NodeKind::Loop)
            .filter_map(|node| node.loop_fields()?.face.map(u32::from))
            .collect()
    }

    fn is_region_owned_shell(&self, shell: &Node) -> bool {
        let Some(fields) = shell.shell_fields() else {
            return false;
        };
        fields.sentinel_0.is_none()
            && fields.sentinel_1.is_none()
            && fields.body.is_none()
            && fields
                .region
                .is_some_and(|region| self.region_body(u32::from(region)).is_some())
            && self.shell_face_count(shell).is_some()
    }

    /// The number of FACE records of the stream. Where no schema frames the
    /// nodes, a FACE counts when it names a stored surface carrier or a LOOP
    /// names it.
    pub(crate) fn stated_face_count(&self) -> usize {
        if self.primary_records.is_some() {
            return self.kind_count(NodeKind::Face);
        }
        let surfaces: BTreeSet<u32> = self
            .nodes
            .keys()
            .filter(|(kind, _)| ReferenceRole::for_kind(*kind) == Some(ReferenceRole::Surface))
            .map(|(_, xmt)| *xmt)
            .collect();
        let bounded = self.loop_named_faces();
        self.of_kind(NodeKind::Face)
            .filter(|face| {
                bounded.contains(&face.xmt())
                    || face
                        .face_fields()
                        .and_then(|fields| fields.surface.map(u32::from))
                        .is_some_and(|surface| surfaces.contains(&surface))
            })
            .count()
    }

    /// Why the stream has no SHELL to project, or `None` when it has one.
    pub(crate) fn shell_refusal(&self) -> Option<ShellRefusal> {
        let mut first = None;
        let mut others = 0;
        for shell in self.of_kind(NodeKind::Shell) {
            if self.is_body_shape_shell(shell) || self.is_region_owned_shell(shell) {
                return None;
            }
            if first.is_none() {
                first = Some((shell.xmt(), self.shell_defect(shell)));
            } else {
                others += 1;
            }
        }
        Some(match first {
            Some((shell_xmt, defect)) => ShellRefusal::Refused {
                shell_xmt,
                defect,
                others,
            },
            None => ShellRefusal::Absent,
        })
    }

    /// The first condition of a projected shell that `shell` breaks.
    fn shell_defect(&self, shell: &Node) -> ShellDefect {
        let Some(fields) = shell.shell_fields() else {
            return ShellDefect::Fields;
        };
        if fields.sentinel_0.is_some() || fields.sentinel_1.is_some() {
            ShellDefect::WireMembers
        } else if fields.region.is_none_or(|target| u32::from(target) == 0) {
            ShellDefect::Region
        } else if self.shell_owner_body(shell).is_none_or(|body| body == 0) {
            ShellDefect::Body
        } else {
            ShellDefect::FaceChain
        }
    }

    /// Return whether every body-shape face has a non-empty valid loop chain
    /// and every non-null radial FIN partner belongs to the same reachable
    /// body topology.
    pub fn has_complete_body_topology(&self) -> bool {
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
                let Ok(rings) = self.face_loop_rings(face_xmt) else {
                    return false;
                };
                if rings.is_empty() {
                    return false;
                }
                for (_, ring) in rings {
                    for xmt in ring {
                        reachable_fins.insert(xmt);
                    }
                }
            }
        }
        reachable_fins
            .iter()
            .all(|xmt| match self.fin_cache.get(xmt) {
                Some(DecodedFin::VertexLoop(_)) => true,
                Some(DecodedFin::Edge(fields)) => fields
                    .other
                    .is_none_or(|other| reachable_fins.contains(&u32::from(other))),
                None => false,
            })
    }

    /// Count faces owned by validated body-shape shells.
    pub fn body_shape_face_count(&self) -> usize {
        self.body_shape_shells()
            .filter_map(|shell| self.shell_face_count(shell))
            .sum()
    }

    /// Return the validated loop-to-FIN rings owned by a face.
    ///
    /// The face's loop chain must terminate at the null reference. Each loop
    /// points back to the face. Each FIN cycle closes at its first FIN, stays in
    /// the loop, and has reciprocal forward/backward links. Every FIN resolves
    /// its edge; an isolated FIN carries a resolvable vertex and no edge. A
    /// LOOP or FIN reference to node `0` is the null reference.
    pub fn face_loop_rings(&self, face_xmt: u32) -> Result<Vec<(u32, Vec<u32>)>, FaceLoopFailure> {
        self.face_loop_rings_reading(face_xmt, UnpairedFinLink::Refused)
    }

    /// [`Self::face_loop_rings`] with `unpaired` as the host reading of a
    /// ring whose forward links are not all reciprocal.
    pub fn face_loop_rings_reading(
        &self,
        face_xmt: u32,
        unpaired: UnpairedFinLink,
    ) -> Result<Vec<(u32, Vec<u32>)>, FaceLoopFailure> {
        self.face_loop_rings_omitting(face_xmt, &BTreeSet::new(), unpaired)
    }

    /// [`Self::face_loop_rings_reading`] without the FIN rings of the LOOPs
    /// `omitted`, which stay in the loop chain.
    pub(crate) fn face_loop_rings_omitting(
        &self,
        face_xmt: u32,
        omitted: &BTreeSet<u32>,
        unpaired: UnpairedFinLink,
    ) -> Result<Vec<(u32, Vec<u32>)>, FaceLoopFailure> {
        self.face_loop_rings_until(face_xmt, omitted, unpaired, None)
    }

    /// The rings [`Self::face_loop_rings_omitting`] admits before `stop_before`.
    ///
    /// The LOOP `stop_before` is not entered. A chain that never names it
    /// returns every admitted ring.
    pub(crate) fn face_loop_rings_before(
        &self,
        face_xmt: u32,
        stop_before: u32,
        omitted: &BTreeSet<u32>,
        unpaired: UnpairedFinLink,
    ) -> Result<Vec<(u32, Vec<u32>)>, FaceLoopFailure> {
        self.face_loop_rings_until(face_xmt, omitted, unpaired, Some(stop_before))
    }

    /// The LOOP whose `next_loop` pointer names `loop_xmt` in the chain of
    /// `face_xmt`, when the chain reaches it after another LOOP.
    pub(crate) fn loop_chain_predecessor(&self, face_xmt: u32, loop_xmt: u32) -> Option<u32> {
        let mut current = self
            .get(NodeKind::Face, face_xmt)
            .and_then(Node::face_fields)
            .and_then(|fields| fields.loop_xmt);
        let mut previous = None;
        let mut seen = BTreeSet::new();
        while let Some(target) = current {
            let here = u32::from(target);
            if here == loop_xmt {
                return previous;
            }
            if !seen.insert(here) {
                return None;
            }
            let fields = self.get(NodeKind::Loop, here).and_then(Node::loop_fields)?;
            previous = Some(here);
            current = fields.next_loop.filter(|target| u32::from(*target) > 1);
        }
        None
    }

    fn face_loop_rings_until(
        &self,
        face_xmt: u32,
        omitted: &BTreeSet<u32>,
        unpaired: UnpairedFinLink,
        stop_before: Option<u32>,
    ) -> Result<Vec<(u32, Vec<u32>)>, FaceLoopFailure> {
        let stated = |target: Option<XmtTarget>| target.filter(|target| u32::from(*target) > 1);
        let face = self
            .get(NodeKind::Face, face_xmt)
            .and_then(Node::face_fields)
            .ok_or(FaceLoopFailure::InvalidFace { face_xmt })?;
        let mut loop_xmt = face.loop_xmt;
        let mut seen_loops = BTreeSet::new();
        let mut rings = Vec::new();
        while let Some(target) = loop_xmt {
            let current = u32::from(target);
            if stop_before == Some(current) {
                return Ok(rings);
            }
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
            if !omitted.contains(&current) {
                rings.push((current, self.fin_ring(current, first_fin, unpaired)?));
            }
            loop_xmt = stated(fields.next_loop);
        }
        Ok(rings)
    }

    /// The FIN ring of a LOOP in forward order. By
    /// [`UnpairedFinLink::BackwardRing`], a ring whose forward links are all
    /// stated but not all reciprocal follows its closed backward links
    /// instead.
    fn fin_ring(
        &self,
        loop_xmt: u32,
        first: XmtTarget,
        unpaired: UnpairedFinLink,
    ) -> Result<Vec<u32>, FaceLoopFailure> {
        self.forward_fin_ring(loop_xmt, first)
            .or_else(|failure| match unpaired {
                UnpairedFinLink::Refused => Err(failure),
                UnpairedFinLink::BackwardRing => self
                    .backward_fin_ring(loop_xmt, u32::from(first))
                    .ok_or(failure),
            })
    }

    /// Whether a FIN of `ring` states a forward link that names no FIN of
    /// `loop_xmt` whose backward link returns to it.
    pub(crate) fn ring_forward_link_unpaired(&self, loop_xmt: u32, ring: &[u32]) -> bool {
        ring.iter().any(|fin_xmt| {
            let Some(fields) = self.fin_fields_of(*fin_xmt) else {
                return false;
            };
            let Some(forward) = fields.forward.filter(|target| u32::from(*target) > 1) else {
                return false;
            };
            !self.fin_target_fields(Some(forward)).is_some_and(|next| {
                next.loop_xmt.map(u32::from) == Some(loop_xmt)
                    && next.backward.map(u32::from) == Some(*fin_xmt)
            })
        })
    }

    /// The ring that the backward links of a LOOP close, in forward order,
    /// when every FIN of it states a forward link and no forward link names a
    /// FIN of the LOOP outside the ring.
    fn backward_fin_ring(&self, loop_xmt: u32, first: u32) -> Option<Vec<u32>> {
        let mut current = first;
        let mut seen = BTreeSet::new();
        let mut walked = Vec::new();
        loop {
            if seen.contains(&current) {
                if current != first || self.ring_leaves_out_loop_fin(loop_xmt, &walked) {
                    return None;
                }
                walked[1..].reverse();
                return Some(walked);
            }
            seen.insert(current);
            walked.push(current);
            let fields = self.fin_fields_of(current)?;
            if fields.forward.is_none_or(|target| u32::from(target) <= 1)
                || fields.loop_xmt.map(u32::from) != Some(loop_xmt)
                || !self.has_edge_target(fields.edge)
                || !self.has_vertex_target(fields.vertex)
            {
                return None;
            }
            if let Some(other_xmt) = fields.other.filter(|target| u32::from(*target) > 1) {
                let other = self.fin_fields_of(u32::from(other_xmt))?;
                if other.other.map(u32::from) != Some(current) || other.edge != fields.edge {
                    return None;
                }
            }
            let backward = fields.backward.filter(|target| u32::from(*target) > 1)?;
            self.fin_target_fields(Some(backward))?;
            current = u32::from(backward);
        }
    }

    /// Whether a forward link of `ring` names a FIN of `loop_xmt` that the
    /// ring does not hold.
    fn ring_leaves_out_loop_fin(&self, loop_xmt: u32, ring: &[u32]) -> bool {
        ring.iter().any(|fin_xmt| {
            self.fin_fields_of(*fin_xmt)
                .and_then(|fields| fields.forward)
                .filter(|forward| !ring.contains(&u32::from(*forward)))
                .and_then(|forward| self.fin_target_fields(Some(forward)))
                .is_some_and(|next| next.loop_xmt.map(u32::from) == Some(loop_xmt))
        })
    }

    fn forward_fin_ring(
        &self,
        loop_xmt: u32,
        first: XmtTarget,
    ) -> Result<Vec<u32>, FaceLoopFailure> {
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
            if let Some(vertex_loop) = self.vertex_loop_fin_fields_of(current) {
                if current != first || vertex_loop.loop_xmt.map(u32::from) != Some(loop_xmt) {
                    return Err(invalid_fin);
                }
                if !self.has_vertex_target(vertex_loop.vertex) {
                    return Err(FaceLoopFailure::UnresolvedLoopVertex {
                        loop_xmt,
                        fin_xmt: current,
                        vertex_xmt: vertex_loop.vertex.map(u32::from),
                    });
                }
                return Ok(ring);
            }
            let fields = self.fin_fields_of(current).ok_or(invalid_fin)?;
            let vertex_resolves = self.has_vertex_target(fields.vertex)
                || (fields.vertex.is_none()
                    && fields.forward.map(u32::from) == Some(current)
                    && fields.backward.map(u32::from) == Some(current));
            if !self.has_edge_target(fields.edge) && !self.is_isolated_fin(&fields, current) {
                return Err(FaceLoopFailure::UnresolvedFinEdge {
                    loop_xmt,
                    fin_xmt: current,
                    edge_xmt: fields.edge.map(u32::from),
                });
            }
            if fields.loop_xmt.map(u32::from) != Some(loop_xmt) || !vertex_resolves {
                return Err(invalid_fin);
            }
            if let Some(other_xmt) = fields.other.filter(|target| u32::from(*target) > 1) {
                let other = self
                    .fin_fields_of(u32::from(other_xmt))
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
            let next = self.fin_target_fields(fields.forward).ok_or(invalid_fin)?;
            if next.backward.map(u32::from) != Some(current) {
                return Err(invalid_fin);
            }
            previous = Some(current);
            current = u32::from(fields.forward.ok_or(invalid_fin)?);
        }
    }

    /// Whether one FIN has the reference's isolated shape.
    ///
    /// An isolated loop is one vertex. Its FIN is its own forward and backward
    /// partner, carries a resolvable vertex, and states null `other_fin`,
    /// `edge`, and `curve` references.
    fn is_isolated_fin(&self, fields: &FinFields, fin_xmt: u32) -> bool {
        fields.forward.map(u32::from) == Some(fin_xmt)
            && fields.backward.map(u32::from) == Some(fin_xmt)
            && fields.other.is_none()
            && fields.edge.is_none()
            && fields.curve_xmt.is_none()
            && self.has_vertex_target(fields.vertex)
    }

    /// Whether `EDGE.fin` `fin_xmt` witnesses a closed EDGE without a vertex.
    ///
    /// The witness FIN states a null vertex and is its own forward and
    /// backward partner. The loopless FIN of a closed laminar EDGE states a
    /// null vertex and null links, and its partner FIN of the same EDGE is
    /// the witness.
    pub(crate) fn closed_null_fin_edge(&self, fin_xmt: u32) -> bool {
        let self_closed = |xmt: u32, fields: &FinFields| {
            fields.vertex.is_none()
                && fields.forward.map(u32::from) == Some(xmt)
                && fields.backward.map(u32::from) == Some(xmt)
        };
        let Some(fields) = self.fin_fields_of(fin_xmt) else {
            return false;
        };
        if self_closed(fin_xmt, &fields) {
            return true;
        }
        fields.vertex.is_none()
            && fields.loop_xmt.is_none()
            && fields.forward.is_none()
            && fields.backward.is_none()
            && fields.other.map(u32::from).is_some_and(|other| {
                self.fin_fields_of(other).is_some_and(|partner| {
                    partner.edge == fields.edge && self_closed(other, &partner)
                })
            })
    }

    /// Unique ring owner per FIN. A second distinct owner makes the suffix
    /// ambiguous; subsequent walks can stop at that suffix.
    pub(crate) fn fin_ring_vertices(&self) -> BTreeMap<u32, Option<u32>> {
        let mut owners = BTreeMap::new();
        for vertex in self.of_kind(NodeKind::Vertex) {
            let mut current = vertex.vertex_fields().and_then(|fields| fields.fin);
            for _ in 0..self.kind_count(NodeKind::Fin) {
                let Some(fin) = current.map(u32::from).filter(|&id| id > 1) else {
                    break;
                };
                match owners.entry(fin) {
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        entry.insert(Some(vertex.xmt()));
                    }
                    std::collections::btree_map::Entry::Occupied(mut entry) => {
                        if entry.get().is_none() || *entry.get() == Some(vertex.xmt()) {
                            break;
                        }
                        entry.insert(None);
                    }
                }
                current = self
                    .fin_fields_of(fin)
                    .and_then(|fields| fields.next_at_vertex);
            }
        }
        owners
    }

    /// The fields of VERTEX `vertex_xmt` and the XMT of its POINT, when the
    /// POINT resolves to a position.
    pub(crate) fn resolved_vertex(&self, vertex_xmt: u32) -> Option<(VertexFields, u32)> {
        let fields = self.get(NodeKind::Vertex, vertex_xmt)?.vertex_fields()?;
        let point = self.get_target(NodeKind::Point, fields.point)?;
        point.point_position()?;
        Some((fields, point.xmt()))
    }

    /// The vertex xmt of one isolated FIN: a vertex-loop FIN, or an edge FIN
    /// of the isolated shape.
    pub(crate) fn isolated_fin_vertex(&self, fin_xmt: u32) -> Option<u32> {
        if let Some(vertex_loop) = self.vertex_loop_fin_fields_of(fin_xmt) {
            let vertex = vertex_loop.vertex.map(u32::from)?;
            return self.has_vertex_target(vertex_loop.vertex).then_some(vertex);
        }
        let fields = self.fin_fields_of(fin_xmt)?;
        let vertex = fields.vertex.map(u32::from)?;
        self.is_isolated_fin(&fields, fin_xmt).then_some(vertex)
    }

    fn is_body_shape_shell(&self, shell: &Node) -> bool {
        let Some(fields) = shell.shell_fields() else {
            return false;
        };
        if fields.sentinel_0.is_some()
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

    /// Face identities owned by a validated body-shape shell.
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

/// Why no SHELL of a stream is projected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellRefusal {
    /// The stream holds no SHELL record.
    Absent,
    /// The stream holds SHELL records and each one is refused.
    Refused {
        /// Identity of the first refused SHELL record.
        shell_xmt: u32,
        /// The condition that the first refused SHELL breaks.
        defect: ShellDefect,
        /// The number of further refused SHELL records.
        others: usize,
    },
}

/// The condition of a projected shell that a SHELL record breaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellDefect {
    /// The fields of the record do not decode.
    Fields,
    /// The SHELL names an EDGE or a VERTEX of its own.
    WireMembers,
    /// The SHELL names no REGION.
    Region,
    /// Neither the SHELL nor its REGION names a BODY.
    Body,
    /// The face chain does not close over faces that name the SHELL.
    FaceChain,
}

impl std::fmt::Display for ShellRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Absent => f.write_str("the stream holds no SHELL record"),
            Self::Refused {
                shell_xmt,
                defect,
                others,
            } => {
                write!(f, "SHELL {shell_xmt} {defect}")?;
                if *others > 0 {
                    write!(f, ", and {others} further SHELL record(s) are refused")?;
                }
                Ok(())
            }
        }
    }
}

impl std::fmt::Display for ShellDefect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Fields => "has fields that do not decode",
            Self::WireMembers => "names an EDGE or a VERTEX of its own",
            Self::Region => "names no REGION",
            Self::Body => "names no BODY, and its REGION names none",
            Self::FaceChain => "has a face chain that does not close over its own faces",
        })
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

fn candidate_has_valid_family_framing(
    stream: &[u8],
    pos: usize,
    (kind, xmt): (NodeKind, u32),
    shift: usize,
    end: usize,
    full_node_id_domain: bool,
    schema_framed: bool,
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
            // A scanned FACE frames only with a stated sense; a schema frames it with any byte.
            let sense = bytes.get(at)?;
            (schema_framed || matches!(sense, b'+' | b'-')).then_some(())?;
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
            let mut at = 4 + shift;
            let refs = read_sequence_at::<9>(bytes, &mut at)?;
            let links = crate::topology::fin::FinLinks {
                fin: xmt,
                forward_fin: refs[2],
                backward_fin: refs[3],
                other_fin: XmtTarget::from_wire(refs[5]).map(u32::from),
                edge: XmtTarget::from_wire(refs[6]).map(u32::from),
            };
            crate::topology::fin::FinForm::classify(&links, *bytes.get(at)?)?;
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

/// Body images and the source node identities their complete topology uses.
///
/// The map is keyed by the body identity `scope` mints under the host `kind`
/// text. Each value is the set of non-null record identities the body's
/// complete shell, face, loop, fin, edge, and vertex chain states. A body whose
/// chain breaks or whose referenced records are absent is left out.
///
/// # Errors
///
/// Returns [`cadmpeg_core::CodecError::Malformed`] when a body identity leaves
/// the identity grammar.
pub fn body_node_ids(
    graph: &Graph,
    scope: &XtIdScope,
    kind: &str,
) -> Result<BTreeMap<BodyId, BTreeSet<u32>>, cadmpeg_core::CodecError> {
    let mut body_xmts = BTreeSet::new();
    for shell in graph.body_shape_shells() {
        if let Some(body_xmt) = shell
            .shell_fields()
            .and_then(|fields| fields.body.map(u32::from))
        {
            body_xmts.insert(body_xmt);
        }
    }
    let shells_by_body = group_pairs(
        graph
            .of_kind(NodeKind::Shell)
            .filter_map(|shell| Some((u32::from(shell.shell_fields()?.body?), shell.xmt()))),
    );
    let faces_by_shell = group_pairs(
        graph
            .of_kind(NodeKind::Face)
            .filter_map(|face| Some((u32::from(face.face_fields()?.shell?), face))),
    );
    let loops_by_face = group_pairs(
        graph
            .of_kind(NodeKind::Loop)
            .filter_map(|loop_| Some((u32::from(loop_.loop_fields()?.face?), loop_.xmt()))),
    );
    let fins_by_loop = group_pairs(graph.of_kind(NodeKind::Fin).filter_map(|fin| {
        if fin.vertex_loop_fin_fields().is_some() {
            return None;
        }
        let fields = fin.fin_fields()?;
        Some((u32::from(fields.loop_xmt?), (fields.edge, fields.vertex)))
    }));
    let vertex_loop_fins_by_loop = group_pairs(graph.of_kind(NodeKind::Fin).filter_map(|fin| {
        let fields = fin.vertex_loop_fin_fields()?;
        Some((u32::from(fields.loop_xmt?), fields.vertex))
    }));
    let edges_by_xmt = group_pairs(graph.of_kind(NodeKind::Edge).map(|edge| (edge.xmt(), edge)));
    let vertices_by_xmt = group_pairs(
        graph
            .of_kind(NodeKind::Vertex)
            .map(|vertex| (vertex.xmt(), vertex)),
    );
    let children = |groups: &BTreeMap<u32, Vec<u32>>, parent: &u32| {
        groups
            .get(parent)
            .into_iter()
            .flatten()
            .copied()
            .collect::<Vec<_>>()
    };
    let mut bodies = BTreeMap::new();
    'body: for body_xmt in body_xmts {
        let shells = children(&shells_by_body, &body_xmt);
        let faces = shells
            .iter()
            .flat_map(|shell| faces_by_shell.get(shell).into_iter().flatten().copied())
            .collect::<Vec<_>>();
        let loops = faces
            .iter()
            .flat_map(|face| children(&loops_by_face, &face.xmt()))
            .collect::<Vec<_>>();
        let mut edge_xmts = BTreeSet::new();
        let mut vertex_xmts = BTreeSet::new();
        for &(edge, vertex) in loops
            .iter()
            .flat_map(|loop_xmt| fins_by_loop.get(loop_xmt).into_iter().flatten())
        {
            let (Some(edge), Some(vertex)) = (edge, vertex) else {
                continue 'body;
            };
            edge_xmts.insert(u32::from(edge));
            vertex_xmts.insert(u32::from(vertex));
        }
        vertex_xmts.extend(
            loops
                .iter()
                .flat_map(|loop_xmt| vertex_loop_fins_by_loop.get(loop_xmt).into_iter().flatten())
                .filter_map(|vertex| vertex.map(u32::from))
                .filter(|vertex| graph.resolved_vertex(*vertex).is_some()),
        );
        let mut ids = BTreeSet::new();
        for face in faces {
            let Some(id) = face.u32_at(4) else {
                continue 'body;
            };
            ids.insert(id);
        }
        for (nodes_by_xmt, xmts) in [(&edges_by_xmt, edge_xmts), (&vertices_by_xmt, vertex_xmts)] {
            let mut count = 0;
            for node in xmts
                .iter()
                .flat_map(|xmt| nodes_by_xmt.get(xmt).into_iter().flatten())
            {
                count += 1;
                let Some(id) = node.u32_at(4) else {
                    continue 'body;
                };
                ids.insert(id);
            }
            if count != xmts.len() {
                continue 'body;
            }
        }
        bodies.insert(scope.id_from_display_kind::<BodyId>(kind, body_xmt)?, ids);
    }
    Ok(bodies)
}

#[cfg(test)]
mod tests;
