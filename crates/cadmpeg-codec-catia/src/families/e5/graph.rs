// SPDX-License-Identifier: Apache-2.0
//! Native topology records in the E5 `0D 03` stream family.

use std::collections::{hash_map::Entry, BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::{index_from_u32, u64_from_index};

use cadmpeg_core::decode::View;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::native::bytes::NativeBytes;
use cadmpeg_ir::scalar::{FiniteReal, PositiveReal};

use super::conics::ChartFunction;
use super::records::E5Surface;
use super::support::E5EdgeSupport;
use crate::families::chart_curve::{ChartCurve, ChartShape};
use crate::wire;

const EPS_PARAMETER_ENDPOINT: f64 = 1.0e-9;
/// Class of a line in model space: origin, direction, scale, and two limits.
const SPACE_LINE_CLASS: u8 = 0x64;
const SPACE_LINE_BYTES: usize = 73;
/// The supports that one facet reference can pass.
// resource-cap: MAX_NESTED_SUPPORTS = 2
const MAX_NESTED_SUPPORTS: usize = 64;

/// Resolved graph of an E5 `0D 03` record stream: the selected result bodies and
/// the geometry records their faces reach. Produced by [`E5Graph::resolve`],
/// which returns `None` when that closure does not parse ([spec §9](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/catia.md#9-e5-0d-03-stream-variant)).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct E5Topology {
    /// The result bodies.
    pub(super) bodies: Vec<E5Body>,
    /// Class-`0x00` advanced-face records, each resolved to its surface and
    /// loops.
    pub(super) faces: Vec<E5Face>,
    /// Class-`0xff` trimmed edge-use records, keyed by their `record_id`.
    /// Only edges reachable from a resolved face's loops are retained.
    pub(super) edges: BTreeMap<u32, E5Edge>,
    /// Pcurve records ([`is_pcurve_class`]) reached from the result body,
    /// keyed by `record_id`.
    pub(super) pcurves: BTreeMap<u32, E5Pcurve>,
    /// Class-`0x0e` parameter-bound records reached from the result body,
    /// keyed by `record_id`.
    pub(super) bounds: BTreeMap<u32, E5Bounds>,
    /// Class-`0xc0`, `0xbf`, and `0xc1` curve-support records reached from the
    /// result body, keyed by `record_id`.
    pub(super) curve_supports: BTreeMap<u32, E5EdgeSupport>,
    /// Sorted, deduplicated `record_id`s of every class-`0xfe` vertex record
    /// referenced as an edge endpoint.
    pub(super) vertex_refs: Vec<u32>,
}

impl E5Topology {
    /// State each face of `faces` without its carrier. The face keeps its loops
    /// and takes its curves and vertices from its neighbours.
    pub(super) fn detach_carriers(&mut self, faces: &HashSet<u32>) {
        for face in &mut self.faces {
            if !faces.contains(&face.record_id) {
                continue;
            }
            face.surface = face.record_id;
            for loop_ in &mut face.loops {
                loop_.surface = face.record_id;
                for member in &loop_.members {
                    if let Some(pcurve) = self.pcurves.get_mut(&member.pcurve) {
                        pcurve.set_surface(face.record_id);
                    }
                }
            }
        }
    }

    /// Remove `faces`, and the bodies and records that no other face reaches.
    pub(super) fn remove_faces(&mut self, faces: &HashSet<u32>) {
        self.faces.retain(|face| !faces.contains(&face.record_id));
        for body in &mut self.bodies {
            body.faces.retain(|face| !faces.contains(&face.record_id));
        }
        self.bodies.retain(|body| !body.faces.is_empty());
        let used: HashSet<u32> = self
            .faces
            .iter()
            .flat_map(|face| &face.loops)
            .flat_map(|loop_| &loop_.members)
            .map(|member| member.edge_use)
            .collect();
        self.edges.retain(|id, _| used.contains(id));
        self.vertex_refs = edge_vertices(&self.edges);
        let bounds: HashSet<u32> = self
            .edges
            .values()
            .flat_map(|edge| [edge.parameter_start, edge.parameter_end])
            .collect();
        self.bounds.retain(|id, _| bounds.contains(id));
        let mut reached: HashSet<u32> = self
            .faces
            .iter()
            .flat_map(|face| &face.loops)
            .flat_map(|loop_| &loop_.members)
            .map(|member| member.pcurve)
            .collect();
        let mut pending: Vec<u32> = self.edges.values().map(|edge| edge.support).collect();
        while let Some(reference) = pending.pop() {
            if reached.insert(reference) {
                let support = self.curve_supports.get(&reference);
                pending.extend(support.into_iter().flat_map(E5EdgeSupport::pcurves));
            }
        }
        self.pcurves.retain(|id, _| reached.contains(id));
        self.curve_supports.retain(|id, _| reached.contains(id));
    }

    /// The p-curves that do not lie on a face without a carrier.
    fn carried_pcurves(&self) -> impl Iterator<Item = &E5Pcurve> {
        let detached: HashSet<u32> = self
            .faces
            .iter()
            .filter(|face| !face.has_carrier())
            .map(|face| face.record_id)
            .collect();
        self.pcurves
            .values()
            .filter(move |pcurve| !detached.contains(&pcurve.surface_record_id()))
    }

    /// The end vertices of the loop edges of `face`.
    pub(super) fn face_vertices(&self, face: &E5Face) -> HashSet<u32> {
        face.loops
            .iter()
            .flat_map(|loop_| &loop_.members)
            .filter_map(|member| self.edges.get(&member.edge_use))
            .flat_map(|edge| [edge.start_vertex, edge.end_vertex])
            .collect()
    }

    /// Resolve one edge's start/end parameter records for a referenced
    /// representation. Each bound must contain that representation exactly
    /// once.
    pub(super) fn edge_representation_parameters(
        &self,
        edge_ref: u32,
        representation: u32,
    ) -> Option<[FiniteReal; 2]> {
        Some([
            self.edge_representation_parameter(edge_ref, representation, true)?,
            self.edge_representation_parameter(edge_ref, representation, false)?,
        ])
    }

    /// Resolve one edge end for a referenced representation. A bound that names
    /// the edge's curve support states the parameter of its reference facet.
    pub(super) fn edge_representation_parameter(
        &self,
        edge_ref: u32,
        representation: u32,
        start: bool,
    ) -> Option<FiniteReal> {
        let edge = self.edges.get(&edge_ref)?;
        let bound = if start {
            edge.parameter_start
        } else {
            edge.parameter_end
        };
        let named = |name| {
            bound_representation_parameter(&self.bounds, &self.pcurves, bound, name, representation)
        };
        named(representation).or_else(|| {
            if self.facet_pcurve(edge.support)? != representation {
                return None;
            }
            named(edge.support)
        })
    }

    /// The p-curve that a facet reference reaches: the p-curve it names, or the
    /// reference facet of the support it names.
    pub(super) fn facet_pcurve(&self, mut reference: u32) -> Option<u32> {
        for _ in 0..MAX_NESTED_SUPPORTS {
            if self.pcurves.contains_key(&reference) {
                return Some(reference);
            }
            reference = *self.curve_supports.get(&reference)?.pcurves().first()?;
        }
        None
    }

    /// One edge end on a p-curve that its bound does not name: the image,
    /// through the correspondence of the edge's support or of a support that it
    /// names, of the parameter that the bound names on the other facet.
    pub(super) fn edge_corresponding_parameter(
        &self,
        edge_ref: u32,
        pcurve_ref: u32,
        start: bool,
    ) -> Option<FiniteReal> {
        let image = |support: &E5EdgeSupport| {
            let other = self.facet_pcurve(support.other_facet(pcurve_ref)?)?;
            let named = self.edge_representation_parameter(edge_ref, other, start)?;
            FiniteReal::new(support.corresponding_parameter(pcurve_ref, named.get())?)
        };
        let mut reached = vec![self.edges.get(&edge_ref)?.support];
        let mut next = 0;
        while let Some(&reference) = reached.get(next) {
            next += 1;
            let Some(support) = self.curve_supports.get(&reference) else {
                continue;
            };
            if let Some(parameter) = image(support) {
                return Some(parameter);
            }
            for facet in support.pcurves() {
                if reached.len() < MAX_NESTED_SUPPORTS && !reached.contains(facet) {
                    reached.push(*facet);
                }
            }
        }
        None
    }
}

/// The sorted distinct end vertices of `edges`.
fn edge_vertices(edges: &BTreeMap<u32, E5Edge>) -> Vec<u32> {
    let mut vertices: Vec<u32> = edges
        .values()
        .flat_map(|edge| [edge.start_vertex, edge.end_vertex])
        .collect();
    vertices.sort_unstable();
    vertices.dedup();
    vertices
}

/// A class-`0x0e` parameter-bound record: a list of representation
/// references each paired with a bound parameter ([spec §9](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/catia.md#9-e5-0d-03-stream-variant)).
#[derive(Debug, Clone, PartialEq)]
pub(super) struct E5Bounds {
    /// Ordered `(representation, parameter, code)` entries, one per
    /// referenced representation.
    pub(super) entries: Vec<E5BoundEntry>,
}

/// One entry of an [`E5Bounds`] record.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct E5BoundEntry {
    /// Referenced representation's `record_id`.
    pub(super) representation: u32,
    /// Finite LE-f64 bound parameter for this representation.
    pub(super) parameter: FiniteReal,
    /// Raw arc-number bits. Jet and NURBS arcs use one-based distinct
    /// knot spans; the other productions use arc one.
    pub(super) code: u32,
}

/// One knot of a degree-5 E5 UV jet.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::families::e5) struct E5PcurveJetSite {
    /// Distinct knot.
    pub(super) knot: FiniteReal,
    /// Multiplicity of this distinct knot.
    multiplicity: u32,
    /// `(u, v)` position.
    pub(super) point: [FiniteReal; 2],
    /// `(u, v)` first derivative.
    pub(super) first_derivatives: [FiniteReal; 2],
    /// `(u, v)` second derivative.
    pub(super) second_derivatives: [FiniteReal; 2],
}

#[cfg(test)]
impl E5PcurveJetSite {
    pub(super) fn zip(
        knots: Vec<FiniteReal>,
        multiplicities: Vec<u32>,
        points: Vec<[FiniteReal; 2]>,
        first_derivatives: Vec<[FiniteReal; 2]>,
        second_derivatives: Vec<[FiniteReal; 2]>,
    ) -> Vec<Self> {
        knots
            .into_iter()
            .zip(multiplicities)
            .zip(points)
            .zip(first_derivatives)
            .zip(second_derivatives)
            .map(
                |((((knot, multiplicity), point), first_derivatives), second_derivatives)| Self {
                    knot,
                    multiplicity,
                    point,
                    first_derivatives,
                    second_derivatives,
                },
            )
            .collect()
    }
}

/// A resolved E5 pcurve: a 2D curve in a surface's parameter space, decoded
/// from a class-`0x96` (line), `0x97` (circle), `0x98` (ellipse), `0x9b`
/// (chart functions), `0xa0` (spline jet), or `0xaa` (NURBS)
/// record ([spec §9](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/catia.md#9-e5-0d-03-stream-variant)).
#[derive(Debug, Clone, PartialEq)]
pub(super) enum E5Pcurve {
    /// Class `0x96`: a UV line. The 48-byte remainder is
    /// `origin_u, origin_v, dir_u, dir_v, param_lo, param_hi`. The 64-byte
    /// remainder inserts a sentinel after the origin and appends a unit scale.
    Line {
        /// `record_id` of the owning surface carrier.
        surface: u32,
        /// `(u, v)` origin of the line in surface parameter space.
        origin: [FiniteReal; 2],
        /// `(u, v)` direction of the line in surface parameter space.
        direction: [FiniteReal; 2],
        /// `[param_lo, param_hi]` domain along `direction` from `origin`.
        range: [FiniteReal; 2],
    },
    /// Class `0x97`: `<surface_ref>, center_u, center_v, radius, param_lo,
    /// param_hi` with two intervening `u32` fields (`arcs`). The 64-byte
    /// remainder stores two tail scalars. The 56-byte remainder stores one
    /// unit scale in their place.
    Circle {
        /// `record_id` of the owning surface carrier.
        surface: u32,
        /// `(u, v)` center of the circle, local to the knot spans `arcs`.
        /// [`E5Graph::resolve`] states it in surface parameter space.
        center: [FiniteReal; 2],
        /// One-based knot spans of the surface that hold the center, one per
        /// chart axis. A surface without knots has one span.
        arcs: [u32; 2],
        /// Circle radius in surface parameter units.
        radius: PositiveReal,
        /// `[param_lo, param_hi]` angular domain.
        range: [FiniteReal; 2],
        /// Trailing scalars after the parameter range. The 64-byte remainder
        /// stores two independent values. The 56-byte remainder stores one
        /// unit scale, retained in both slots.
        tail: [FiniteReal; 2],
    },
    /// Class `0x98`: `<surface_ref>, center_u, center_v`, the two `arcs`
    /// fields, the two radii, the axis rotation, the parameter range, and one
    /// unit scale. The 80-byte remainder appends one scalar.
    Ellipse {
        /// `record_id` of the owning surface carrier.
        surface: u32,
        /// Center, stated as the center of a circle.
        center: [FiniteReal; 2],
        /// One-based knot spans that hold the center, as for a circle.
        arcs: [u32; 2],
        /// Radii along the rotated U and V axes.
        radii: [PositiveReal; 2],
        /// Angle from the U axis to the axis of the first radius.
        rotation: FiniteReal,
        /// Parameter range. One radian is the hypotenuse of the radii.
        range: [FiniteReal; 2],
    },
    /// Class `0x9b`: one chart function per axis over one parameter.
    Functions {
        /// `record_id` of the owning surface carrier.
        surface: u32,
        /// The U and the V coordinate.
        chart: [ChartFunction; 2],
        /// Parameter range of the stored facet.
        range: [FiniteReal; 2],
    },
    /// Class `0xa0`: a nonperiodic degree-5 C2 B-spline p-curve encoded as a
    /// per-knot position/first-derivative/second-derivative jet ([spec §9](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/catia.md#9-e5-0d-03-stream-variant)).
    Jet {
        /// `record_id` of the owning surface carrier.
        surface: u32,
        /// Index of the knot where arc one of the parameter bounds starts.
        first_arc: i32,
        /// Knot-aligned UV jet samples.
        sites: Vec<E5PcurveJetSite>,
        /// Stored native parameter range. The interval is increasing and
        /// lies inside the knot domain.
        range: [FiniteReal; 2],
    },
    /// Class `0xaa`: a tensor-product-free NURBS p-curve with one surface
    /// reference, distinct knots and multiplicities, and 2D control points.
    Nurbs {
        /// `record_id` of the owning surface carrier.
        surface: u32,
        /// B-spline degree.
        degree: u32,
        /// The full knot vector: each stored distinct knot, in strictly
        /// increasing order, repeated by its stored multiplicity.
        knots: Vec<FiniteReal>,
        /// `(u, v)` control points in parameter order.
        control_points: Vec<[FiniteReal; 2]>,
        /// One weight per control point of a rational p-curve.
        weights: Option<Vec<FiniteReal>>,
        /// Current parameter interval from the arc-local limit program.
        range: [FiniteReal; 2],
    },
}

impl E5Pcurve {
    pub(super) const JET_DEGREE: u32 = 5;

    /// The `record_id` of the surface carrier this p-curve lies on, which every
    /// variant states.
    #[must_use]
    pub(super) fn surface_record_id(&self) -> u32 {
        match self {
            Self::Line { surface, .. }
            | Self::Circle { surface, .. }
            | Self::Ellipse { surface, .. }
            | Self::Functions { surface, .. }
            | Self::Jet { surface, .. }
            | Self::Nurbs { surface, .. } => *surface,
        }
    }

    /// Stored native parameter interval of this pcurve.
    pub(super) fn native_range(&self) -> [f64; 2] {
        match self {
            Self::Line { range, .. }
            | Self::Circle { range, .. }
            | Self::Ellipse { range, .. }
            | Self::Functions { range, .. }
            | Self::Jet { range, .. }
            | Self::Nurbs { range, .. } => range.map(FiniteReal::get),
        }
    }

    fn set_surface(&mut self, resolved: u32) {
        match self {
            Self::Line { surface, .. }
            | Self::Circle { surface, .. }
            | Self::Ellipse { surface, .. }
            | Self::Functions { surface, .. }
            | Self::Jet { surface, .. }
            | Self::Nurbs { surface, .. } => *surface = resolved,
        }
    }

    /// Move a span-local center into the chart of `carrier`.
    fn resolve_center(&mut self, carrier: &Record<'_>) -> Option<()> {
        let (Self::Circle { center, arcs, .. } | Self::Ellipse { center, arcs, .. }) = self else {
            return Some(());
        };
        if carrier.class != NURBS_SURFACE_CLASS {
            return (*arcs == [1; 2]).then_some(());
        }
        let starts = super::records::nurbs_surface_arc_starts(carrier.payload, *arcs)?;
        for (value, start) in center.iter_mut().zip(starts) {
            *value = FiniteReal::new(value.get() + start)?;
        }
        *arcs = [1; 2];
        Some(())
    }
}

/// A class-`0x01` body record resolved through its class-`0x08` root record:
/// the body's validated face roster
/// ([spec §9](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/catia.md#9-e5-0d-03-stream-variant)).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::families::e5) struct E5Body {
    /// Stream-assigned `record_id` of the class-`0x01` body, or of the
    /// class-`0x08` root when the stream stores no class-`0x01` body.
    pub(super) record_id: u32,
    /// Whether the root is a skin (`H_root=+3`), which bounds no volume.
    pub(super) skin: bool,
    /// Faces in root-record order.
    pub(super) faces: Vec<E5BodyFace>,
}

/// One face occurrence in a class-`0x08` root roster.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct E5BodyFace {
    /// Referenced class-`0x00` face identity.
    pub(super) record_id: u32,
    /// Face-aligned root sign composed with the final root sign.
    pub(super) orientation: Sign,
}

/// An orientation sign.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::families) enum Sign {
    /// Positive orientation.
    Positive,
    /// Negative orientation.
    Negative,
}

impl Sign {
    fn from_i16(value: i16) -> Option<Self> {
        match value {
            1 => Some(Self::Positive),
            -1 => Some(Self::Negative),
            _ => None,
        }
    }

    pub(super) fn flipped(self) -> Self {
        match self {
            Self::Positive => Self::Negative,
            Self::Negative => Self::Positive,
        }
    }

    fn combine(self, other: Self) -> Self {
        match self {
            Self::Positive => other,
            Self::Negative => other.flipped(),
        }
    }
}

/// A resolved class-`0x00` advanced-face record: its surface, loops, and
/// face-local orientation sign ([spec §9](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/catia.md#9-e5-0d-03-stream-variant)).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct E5Face {
    /// This face record's `record_id`.
    pub(super) record_id: u32,
    /// `record_id` of the face's surface carrier. A face whose carrier is not
    /// read states its own `record_id`.
    pub(super) surface: u32,
    /// The final signed word of this class-`0x00` face record.
    pub(super) trailer_sign: Sign,
    /// The face's loops, first entry outer-bounded, remaining entries
    /// holes.
    pub(super) loops: Vec<E5Loop>,
}

impl E5Face {
    pub(super) fn has_carrier(&self) -> bool {
        self.surface != self.record_id
    }
}

/// One pcurve/edge-use occurrence of a class-`0x09` loop, with its unique
/// head-to-tail traversal sense.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct E5LoopMember {
    /// `record_id` of the member pcurve.
    pub(super) pcurve: u32,
    /// `record_id` of the member edge-use.
    pub(super) edge_use: u32,
    /// Traversal sense from [`solve_loop_chain`]; `true` means the edge is
    /// traversed end-to-start.
    pub(super) reversed: bool,
}

/// A resolved class-`0x09` loop record: its member pcurve/edge-use pairs and
/// derived orientation ([spec §9](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/catia.md#9-e5-0d-03-stream-variant)).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct E5Loop {
    /// This loop record's `record_id`.
    pub(super) record_id: u32,
    /// `record_id` of the loop's surface, matched against the owning
    /// face's surface during resolution.
    pub(super) surface: u32,
    /// Pcurve/edge-use occurrences in serialized order, each with its
    /// unique head-to-tail traversal sense.
    pub(super) members: Vec<E5LoopMember>,
    /// Member order and traversal senses after folding in the loop's global
    /// orientation sign. `None` before the loop takes that sign.
    pub(super) oriented_members: Option<Vec<E5OrientedMember>>,
    /// Loop role from the complete trailing sign tape: true for an outer
    /// boundary, false for an inner boundary.
    pub(super) outer: bool,
    /// Absolute traversal sign from the loop, face and owning root relation.
    pub(super) absolute_orientation: Sign,
}

impl E5Loop {
    /// The sense in which the body traverses the edge of `member`.
    fn edge_sense(&self, member: &E5LoopMember) -> Sign {
        if member.reversed {
            self.absolute_orientation.flipped()
        } else {
            self.absolute_orientation
        }
    }

    /// Member order and senses in the traversal of the body.
    #[must_use]
    pub(super) fn resolved_members(&self) -> Option<&[E5OrientedMember]> {
        self.oriented_members.as_deref()
    }
}

/// One E5 loop member in the traversal order of the body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct E5OrientedMember {
    /// Index of the member in the serialized loop arrays.
    pub(super) serialized_index: usize,
    /// Whether the physical edge is traversed end-to-start.
    pub(super) reversed: bool,
}

/// A resolved class-`0xff` trimmed edge-use record ([spec §9](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/catia.md#9-e5-0d-03-stream-variant), grammar `85
/// <curve_support_ref> <start_vertex> <end_vertex> <param_start>
/// <param_end> <tail>`). The native record keeps the tail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct E5Edge {
    /// `record_id` of the owning [`E5EdgeSupport`].
    pub(super) support: u32,
    /// `record_id` of the class-`0xfe` start vertex.
    pub(super) start_vertex: u32,
    /// `record_id` of the class-`0xfe` end vertex.
    pub(super) end_vertex: u32,
    /// Reference to the start-parameter representation on the curve
    /// support.
    pub(super) parameter_start: u32,
    /// Reference to the end-parameter representation on the curve support.
    pub(super) parameter_end: u32,
}

#[derive(Debug, Clone, Copy)]
struct Record<'a> {
    class: u8,
    id: u32,
    payload: &'a [u8],
}

#[derive(Debug)]
struct RawFace {
    id: u32,
    surface: u32,
    loops: Vec<u32>,
    trailer_sign: Sign,
    /// Whether the byte after the sign is `01`, which marks the face of a datum
    /// plane when no body names the face.
    datum: bool,
}

#[derive(Debug)]
struct RawLoop<'a> {
    id: u32,
    /// `None` when the loop record omits the surface reference. The face
    /// reference supplies it.
    surface: Option<u32>,
    pcurves: Vec<u32>,
    edges: Vec<u32>,
    outer: bool,
    /// Sign words after the repeated edge count.
    signs: &'a [u8],
}

/// Resolve the result body that the stored rosters alone select, without the
/// stored coordinates of [`super::select`].
pub(crate) fn parse_topology(bytes: &[u8]) -> Option<E5Topology> {
    let graph = E5Graph::read(bytes)?;
    let rosters = graph.rosters()?;
    let result = rosters.result()?.clone();
    let (topology, unread) = graph.resolve_readable(vec![result])?;
    unread.is_empty().then_some(topology)
}

/// The records of one E5 stream, keyed by record identity.
pub(super) struct E5Graph<'a> {
    records: Vec<Record<'a>>,
    by_id: HashMap<u32, Record<'a>>,
    /// The index in `records` of each class-`0x00` record.
    faces: HashMap<u32, usize>,
    aliases: HashMap<u32, u32>,
}

/// The distinct face rosters of one stream, in record order. Rosters that name
/// the same face records are one roster.
pub(super) struct E5Rosters {
    /// Every distinct roster.
    pub(super) all: Vec<E5Body>,
    /// Indices in `all` of the rosters the record evidence leaves as results.
    pub(super) candidates: Vec<usize>,
    /// Whether class-`0x01` records name the rosters.
    pub(super) bound: bool,
}

impl E5Rosters {
    /// The roster the record evidence selects.
    pub(super) fn result(&self) -> Option<&E5Body> {
        match self.candidates.as_slice() {
            [index] => self.all.get(*index),
            _ => None,
        }
    }
}

impl<'a> E5Graph<'a> {
    /// `None` when two records carry the same identity.
    pub(super) fn read(bytes: &'a [u8]) -> Option<Self> {
        let mut admitted = Vec::new();
        let mut by_id = HashMap::new();
        let mut faces = HashMap::new();
        for record in records(bytes) {
            if by_id.insert(record.id, record).is_some() {
                return None;
            }
            if record.class == 0x00 {
                faces.insert(record.id, admitted.len());
            }
            admitted.push(record);
        }
        let aliases = carrier_aliases(&admitted, &by_id);
        Some(Self {
            records: admitted,
            by_id,
            faces,
            aliases,
        })
    }

    /// The face rosters of the class-`0x01` bodies, or of the unnamed
    /// `H_root=+3` roots when the stream stores no class-`0x01` record. The root
    /// of a datum plane or of an axis system is not a roster.
    pub(super) fn rosters(&self) -> Option<E5Rosters> {
        let bound = self.records.iter().any(|record| record.class == 0x01);
        let bodies = if bound {
            parse_bodies(&self.records, &self.by_id)?
        } else {
            parse_unbound_roots(&self.records, &self.by_id)
        };
        let mut all: Vec<E5Body> = Vec::new();
        let mut seen = HashSet::new();
        for body in bodies {
            if seen.insert(face_ids(&body)) {
                all.push(body);
            }
        }
        let candidates = if bound {
            longest_rosters(&all)
        } else {
            // An unnamed root is a result by itself only when it names every
            // stored face.
            let stored = boundary_face_ids(&self.records, &self.by_id);
            (0..all.len())
                .filter(|&index| {
                    let mut named = face_ids(&all[index]);
                    named.dedup();
                    named == stored
                })
                .collect()
        };
        (!all.is_empty()).then_some(E5Rosters {
            all,
            candidates,
            bound,
        })
    }

    /// Resolve face→loop→edge-use references of `bodies` and determine each
    /// serialized loop occurrence's unique head-to-tail traversal from stored
    /// vertex references. A face whose carrier has no reading stays without it.
    /// Two faces can state one sense for a shared edge.
    fn resolve(&self, bodies: Vec<E5Body>) -> Option<E5Topology> {
        let Self { by_id, aliases, .. } = self;
        let result_faces: BTreeSet<usize> = bodies
            .iter()
            .flat_map(|body| &body.faces)
            .filter_map(|face| self.faces.get(&face.record_id).copied())
            .collect();

        let mut edges = BTreeMap::new();
        let mut pcurves = BTreeMap::new();
        let mut bounds = BTreeMap::new();
        let mut curve_supports = BTreeMap::new();
        let mut loops = HashMap::new();
        let raw_faces = result_faces
            .iter()
            .map(|&index| parse_face(&self.records[index]))
            .collect::<Option<Vec<_>>>()?;
        let is_vertex = |id: u32| by_id.get(&id).is_some_and(|record| record.class == 0xfe);
        for face in &raw_faces {
            for loop_id in &face.loops {
                if loops.contains_key(loop_id) {
                    continue;
                }
                let record = *by_id.get(loop_id)?;
                if record.class != 0x09 {
                    return None;
                }
                loops.insert(*loop_id, parse_loop(&record)?);
            }
        }
        for face in &raw_faces {
            for loop_id in &face.loops {
                let raw = loops.get(loop_id)?;
                for edge_id in &raw.edges {
                    if edges.contains_key(edge_id) {
                        continue;
                    }
                    let record = *by_id.get(edge_id)?;
                    if record.class != 0xff {
                        return None;
                    }
                    edges.insert(*edge_id, parse_edge(record.payload)?);
                }
                for pcurve_id in &raw.pcurves {
                    if pcurves.contains_key(pcurve_id) {
                        continue;
                    }
                    let record = *by_id.get(pcurve_id)?;
                    if !is_pcurve_class(record.class) {
                        return None;
                    }
                    pcurves.insert(*pcurve_id, parse_pcurve(&record)?);
                }
            }
        }
        for edge in edges.values() {
            for bound_ref in [edge.parameter_start, edge.parameter_end] {
                if bounds.contains_key(&bound_ref) {
                    continue;
                }
                let record = *by_id.get(&bound_ref)?;
                if record.class != 0x0e {
                    return None;
                }
                bounds.insert(bound_ref, parse_bounds(&record)?);
            }
        }
        let mut pending_supports = Vec::new();
        for edge in edges.values() {
            pending_supports.push(edge.support);
        }
        let mut seen_supports = HashSet::new();
        let mut space_curves = HashSet::new();
        while let Some(support_id) = pending_supports.pop() {
            if !seen_supports.insert(support_id) || pcurves.contains_key(&support_id) {
                continue;
            }
            let record = *by_id.get(&support_id)?;
            if is_pcurve_class(record.class) {
                pcurves.insert(support_id, parse_pcurve(&record)?);
                continue;
            }
            if record.class == SPACE_LINE_CLASS {
                if record.payload.len() != SPACE_LINE_BYTES {
                    return None;
                }
                space_curves.insert(support_id);
                continue;
            }
            if !matches!(record.class, 0xbf..=0xc1) {
                return None;
            }
            let value = super::support::parse_edge_support(record.class, record.payload)?;
            let children = value.pcurves().to_vec();
            curve_supports.insert(support_id, value);
            for child in children {
                if !pcurves.contains_key(&child) && !seen_supports.contains(&child) {
                    pending_supports.push(child);
                }
            }
        }
        // A p-curve without a carrier states no chart.
        for pcurve in pcurves.values_mut() {
            if let Some(surface) = carrier_of(by_id, aliases, pcurve.surface_record_id()) {
                pcurve.set_surface(surface);
                pcurve.resolve_center(by_id.get(&surface)?)?;
            }
        }
        if raw_faces.is_empty() || loops.is_empty() || edges.is_empty() {
            return None;
        }

        let mut root_orientation = HashMap::new();
        for body in &bodies {
            for face in &body.faces {
                if root_orientation.contains_key(&face.record_id) {
                    return None;
                }
                root_orientation.insert(face.record_id, face.orientation);
            }
        }
        let mut faces = Vec::new();
        let mut closed_curve_supports = space_curves;
        let mut reachable_edges = HashSet::new();
        for face in raw_faces {
            let carrier = carrier_of(by_id, aliases, face.surface);
            let surface = carrier.unwrap_or(face.id);
            let mut resolved_loops = Vec::new();
            for (loop_position, loop_id) in face.loops.into_iter().enumerate() {
                let raw = loops.get(&loop_id)?;
                if let (Some(carrier), Some(named)) = (carrier, raw.surface) {
                    if carrier_of(by_id, aliases, named)? != carrier {
                        return None;
                    }
                }
                if raw.outer != (loop_position == 0) {
                    return None;
                }
                if raw.pcurves.len() != raw.edges.len() {
                    return None;
                }
                let reversed = solve_loop_chain(&raw.edges, &edges)?;
                if reversed.len() != raw.edges.len() {
                    return None;
                }
                for pcurve_id in &raw.pcurves {
                    let pcurve = pcurves.get_mut(pcurve_id)?;
                    if carrier.is_none() {
                        pcurve.set_surface(face.id);
                    } else if pcurve.surface_record_id() != surface {
                        return None;
                    }
                }
                for (pcurve_id, edge_id) in raw.pcurves.iter().zip(&raw.edges) {
                    let edge = edges.get(edge_id)?;
                    if !is_vertex(edge.start_vertex) || !is_vertex(edge.end_vertex) {
                        return None;
                    }
                    for bound_ref in [edge.parameter_start, edge.parameter_end] {
                        let record = bounds.get(&bound_ref)?;
                        let names_occurrence = record
                            .entries
                            .iter()
                            .any(|entry| entry.representation == *pcurve_id);
                        if names_occurrence {
                            bound_representation_parameter(
                                &bounds, &pcurves, bound_ref, *pcurve_id, *pcurve_id,
                            )?;
                        } else if record.entries.iter().any(|entry| {
                            pcurves.contains_key(&entry.representation)
                                && bound_representation_parameter(
                                    &bounds,
                                    &pcurves,
                                    bound_ref,
                                    entry.representation,
                                    entry.representation,
                                )
                                .is_none()
                        }) {
                            return None;
                        }
                    }
                    let support = curve_supports.get(&edge.support)?;
                    for reference in support.pcurves() {
                        if !curve_support_reference_closes(
                            *reference,
                            &pcurves,
                            &curve_supports,
                            &mut closed_curve_supports,
                        ) {
                            return None;
                        }
                    }
                    reachable_edges.insert(*edge_id);
                }
                let root_sign = *root_orientation.get(&face.id)?;
                let mut local_orientation = None;
                for (index, &reversed) in reversed.iter().enumerate() {
                    let local_sign =
                        View::i16_le_at(raw.signs, 2 * (3 + 3 * index)).and_then(Sign::from_i16)?;
                    let candidate = if reversed {
                        local_sign.flipped()
                    } else {
                        local_sign
                    };
                    if local_orientation.is_some_and(|existing| existing != candidate) {
                        return None;
                    }
                    local_orientation = Some(candidate);
                }
                let absolute_orientation = local_orientation?
                    .combine(face.trailer_sign)
                    .combine(root_sign);
                let mut members = Vec::new();
                for ((&pcurve, &edge_use), &reversed) in
                    raw.pcurves.iter().zip(&raw.edges).zip(&reversed)
                {
                    members.push(E5LoopMember {
                        pcurve,
                        edge_use,
                        reversed,
                    });
                }
                resolved_loops.push(E5Loop {
                    record_id: raw.id,
                    surface,
                    members,
                    oriented_members: None,
                    outer: raw.outer,
                    absolute_orientation,
                });
            }
            faces.push(E5Face {
                record_id: face.id,
                surface,
                trailer_sign: face.trailer_sign,
                loops: resolved_loops,
            });
        }
        orient_loops(&mut faces);
        edges.retain(|id, _| reachable_edges.contains(id));
        let vertex_refs = edge_vertices(&edges);
        let mut roster = Vec::new();
        for body in &bodies {
            for face in &body.faces {
                roster.push(face.record_id);
            }
        }
        let mut roster_set = HashSet::new();
        for &face in &roster {
            roster_set.insert(face);
        }
        let mut face_set = HashSet::new();
        for face in &faces {
            face_set.insert(face.record_id);
        }
        if roster.len() != roster_set.len() || roster_set != face_set {
            return None;
        }
        Some(E5Topology {
            bodies,
            faces,
            edges,
            pcurves,
            bounds,
            curve_supports,
            vertex_refs,
        })
    }

    /// The topology of the faces of `bodies` that resolve and that agree on the
    /// senses of their shared edges, with the record ids of the other faces.
    pub(super) fn resolve_readable(&self, bodies: Vec<E5Body>) -> Option<(E5Topology, Vec<u32>)> {
        let mut dropped = Vec::new();
        let mut topology = if let Some(topology) = self.resolve(bodies.clone()) {
            topology
        } else {
            let mut readable = Vec::new();
            for mut body in bodies {
                let named = std::mem::take(&mut body.faces);
                for face in named {
                    let alone = E5Body {
                        faces: vec![face],
                        ..body.clone()
                    };
                    if self.resolve(vec![alone]).is_some() {
                        body.faces.push(face);
                    } else {
                        dropped.push(face.record_id);
                    }
                }
                if !body.faces.is_empty() {
                    readable.push(body);
                }
            }
            self.resolve(readable)?
        };
        let contradictory = contradictory_faces(&topology.faces);
        if !contradictory.is_empty() {
            topology.remove_faces(&contradictory.iter().copied().collect());
            dropped.extend(contradictory);
        }
        (!topology.faces.is_empty()).then_some((topology, dropped))
    }

    /// Whether two resolved results store the same carriers, trims, and
    /// parameter curves, record identities apart.
    pub(super) fn same_shape(&self, left: &E5Topology, right: &E5Topology) -> bool {
        let occurrence = |topology: &E5Topology, member: &E5LoopMember| {
            let mut pcurve = topology.pcurves.get(&member.pcurve)?.clone();
            pcurve.set_surface(0);
            Some((
                pcurve,
                member.reversed,
                topology.edge_representation_parameters(member.edge_use, member.pcurve),
            ))
        };
        left.faces.len() == right.faces.len()
            && left.faces.iter().zip(&right.faces).all(|(one, other)| {
                self.same_carrier(one, other)
                    && one.trailer_sign == other.trailer_sign
                    && one.loops.len() == other.loops.len()
                    && one.loops.iter().zip(&other.loops).all(|(one, other)| {
                        one.absolute_orientation == other.absolute_orientation
                            && one.members.len() == other.members.len()
                            && one.members.iter().zip(&other.members).all(|(one, other)| {
                                let stored = occurrence(left, one);
                                stored.is_some() && stored == occurrence(right, other)
                            })
                    })
            })
    }

    /// Whether two faces lie on equal carrier records.
    pub(super) fn same_carrier(&self, left: &E5Face, right: &E5Face) -> bool {
        let carrier = |face: &E5Face| {
            self.by_id
                .get(&face.surface)
                .filter(|_| face.has_carrier())
                .map(|record| (record.class, record.payload))
        };
        carrier(left).is_some() && carrier(left) == carrier(right)
    }
}

fn face_ids(body: &E5Body) -> Vec<u32> {
    let mut ids: Vec<u32> = body.faces.iter().map(|face| face.record_id).collect();
    ids.sort_unstable();
    ids
}

/// The ids of the face records that do not bound a datum plane or an axis
/// system.
fn boundary_face_ids(records: &[Record<'_>], by_id: &HashMap<u32, Record<'_>>) -> Vec<u32> {
    let axis_systems: HashSet<u32> = records
        .iter()
        .filter_map(|record| skin_faces(record))
        .filter(|faces| is_axis_system(faces, by_id))
        .flatten()
        .map(|face| face.record_id)
        .collect();
    let mut ids: Vec<u32> = records
        .iter()
        .filter(|record| {
            record.class == 0x00 && !is_datum_face(record) && !axis_systems.contains(&record.id)
        })
        .map(|record| record.id)
        .collect();
    ids.sort_unstable();
    ids
}

/// Indices of the rosters with the most faces, in record order.
pub(super) fn longest_rosters(bodies: &[E5Body]) -> Vec<usize> {
    let length = bodies.iter().map(|body| body.faces.len()).max();
    (0..bodies.len())
        .filter(|&index| Some(bodies[index].faces.len()) == length)
        .collect()
}

/// Return the serialized surface reference for each valid class-`0x00` face.
///
/// This is the narrow face-to-carrier relation used by standard freeform
/// aliases. It does not claim that the complete E5 topology graph is closed.
pub(in crate::families) fn face_surface_references(
    bytes: &[u8],
) -> impl Iterator<Item = (u32, u32)> + '_ {
    records(bytes)
        .filter(|record| record.class == 0x00)
        .filter_map(|record| parse_face(&record))
        .map(|face| (face.id, face.surface))
}

/// The classes of the records that the faces of the result body name as their
/// surface.
pub(super) fn named_surface_classes(bytes: &[u8], topology: &E5Topology) -> HashSet<u8> {
    let faces: HashSet<u32> = topology.faces.iter().map(|face| face.record_id).collect();
    let classes = unique_record_classes(bytes);
    face_surface_references(bytes)
        .filter(|(face, _)| faces.contains(face))
        .filter_map(|(_, surface)| classes.get(&surface).copied().flatten())
        .collect()
}

pub(in crate::families) fn unique_record_classes(bytes: &[u8]) -> HashMap<u32, Option<u8>> {
    let mut classes = HashMap::<u32, Option<u8>>::new();
    for record in records(bytes) {
        classes
            .entry(record.id)
            .and_modify(|stored| *stored = None)
            .or_insert(Some(record.class));
    }
    classes
}

/// Class of a tensor-product NURBS surface.
const NURBS_SURFACE_CLASS: u8 = 0xe7;
/// Class of an unevaluated offset surface.
const OFFSET_SURFACE_CLASS: u8 = 0xd7;
/// Class of a ruled surface.
const RULED_SURFACE_CLASS: u8 = 0xf3;

fn is_direct_surface_carrier(class: u8) -> bool {
    matches!(
        class,
        0xc8..=0xcc
            | 0xd2
            | 0xd3
            | OFFSET_SURFACE_CLASS
            | 0xd8
            | RULED_SURFACE_CLASS
            | NURBS_SURFACE_CLASS
    )
}

/// Whether `class` is a curve in the chart of one surface.
fn is_pcurve_class(class: u8) -> bool {
    matches!(class, 0x96..=0x98 | 0x9b | 0xa0 | 0xaa)
}

/// Parsed class-`0xf1` wrapper: five references and the interpreted tail words.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct E5FilletWrapper {
    /// References in serialized order. The first names the underlying carrier.
    pub(crate) references: [u32; 5],
    /// Tail kind. `1` cylinder, `2` torus, `3` sphere, `4` rolling-ball jet.
    pub(crate) kind: u16,
    /// Stored flag word.
    pub(crate) flag: u16,
    /// Construction scalar. Kinds 1–3 store the carrier radius.
    pub(crate) scalar: f64,
    /// First bounding-surface sense.
    pub(crate) sense0: i16,
    /// Second bounding-surface sense.
    pub(crate) sense1: i16,
}

/// Read a class-`0xf1` payload: five references and a 28-byte tail.
pub(crate) fn parse_e5_fillet_wrapper(payload: &[u8]) -> Option<E5FilletWrapper> {
    use crate::layout::e5_fillet_wrapper_tail as tail;
    use crate::wire::bytes::f64_le;
    if payload.first() != Some(&0x85) {
        return None;
    }
    let mut next = 1;
    let mut references = [0u32; 5];
    for reference in &mut references {
        *reference = e5_object_ref(payload, &mut next)?;
    }
    let bytes = payload.get(next..)?;
    if bytes.len() != tail::LEN {
        return None;
    }
    let _extra = f64_le(bytes, tail::EXTRA)?;
    let _mark0 = View::i16_le_at(bytes, tail::MARK0)?;
    let _mark1 = View::i16_le_at(bytes, tail::MARK1)?;
    Some(E5FilletWrapper {
        references,
        kind: View::u16_le_at(bytes, tail::KIND)?,
        flag: View::u16_le_at(bytes, tail::FLAG)?,
        scalar: f64_le(bytes, tail::SCALAR)?.get(),
        sense0: View::i16_le_at(bytes, tail::SENSE0)?,
        sense1: View::i16_le_at(bytes, tail::SENSE1)?,
    })
}

/// The carrier reference and the tail kind of a class-`0xf1` payload in each
/// of its forms. Six and seven references add a facet of the wrapped result.
fn fillet_wrapper_carrier(payload: &[u8]) -> Option<(u32, u16)> {
    use crate::layout::e5_fillet_wrapper_tail as tail;
    let (references, end) = wire::tokens::counted_refs(payload)?;
    let bytes = payload.get(end..)?;
    let length = match references.len() {
        5 | 6 => tail::LEN,
        7 => FILLET_WRAPPER_SHORT_TAIL_LEN,
        _ => return None,
    };
    if bytes.len() != length {
        return None;
    }
    Some((*references.first()?, View::u16_le_at(bytes, tail::KIND)?))
}

/// Tail length of a class-`0xf1` payload with seven references.
const FILLET_WRAPPER_SHORT_TAIL_LEN: usize = 22;

/// A class-`0xd6` offset result: `references[0]` is the evaluated offset of
/// `references[1]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct E5OffsetResult {
    /// The result carrier, then the base carrier.
    pub(super) references: [u32; 2],
    /// Signed offset distance along the normal of the base chart.
    pub(super) distance: FiniteReal,
    kind: u16,
}

/// Tail kind of a class-`0xd6` result that is a plane.
const OFFSET_PLANE_KIND: u16 = 5;

/// Read a class-`0xd6` payload: two references and a fixed tail.
pub(super) fn parse_offset_result(payload: &[u8]) -> Option<E5OffsetResult> {
    use crate::layout::e5_offset_result_tail as tail;
    let (references, end) = wire::tokens::counted_refs(payload)?;
    let bytes = payload.get(end..)?;
    if bytes.len() != tail::LEN {
        return None;
    }
    Some(E5OffsetResult {
        references: <[u32; 2]>::try_from(references.as_slice()).ok()?,
        distance: crate::wire::bytes::f64_le(bytes, tail::DISTANCE)?,
        kind: View::u16_le_at(bytes, tail::KIND)?,
    })
}

/// Numeric bytes of a class-`0xf2` payload after its plane reference.
const PLANE_WRAPPER_TAIL_LEN: usize = 60;

/// Wrapper record id to the direct carrier it names, for classes `0xf1`,
/// `0xf2`, `0xd4`, and `0xd6`, and the five-reference `0xf4` form.
#[cfg(test)]
pub(crate) fn e5_carrier_aliases(bytes: &[u8]) -> HashMap<u32, u32> {
    let records = records(bytes).collect::<Vec<_>>();
    let mut by_id = HashMap::new();
    for record in &records {
        if by_id.insert(record.id, *record).is_some() {
            return HashMap::new();
        }
    }
    carrier_aliases(&records, &by_id)
}

fn carrier_aliases(records: &[Record<'_>], by_id: &HashMap<u32, Record<'_>>) -> HashMap<u32, u32> {
    let mut aliases = HashMap::new();
    let mut resolved = HashMap::new();
    for record in records {
        if !matches!(record.class, 0xf1 | 0xf2 | 0xf4 | 0xd4 | 0xd6) {
            continue;
        }
        if let Some(carrier) = resolves_to_carrier(by_id, &mut resolved, record.id) {
            if record.class == 0xf4
                && !matches!(
                    by_id.get(&carrier).map(|target| target.class),
                    Some(0xc8 | 0xca | RULED_SURFACE_CLASS)
                )
            {
                continue;
            }
            aliases.insert(record.id, carrier);
        }
    }
    aliases
}

/// The direct carrier a face, loop, or p-curve surface reference names.
fn carrier_of(
    by_id: &HashMap<u32, Record<'_>>,
    aliases: &HashMap<u32, u32>,
    id: u32,
) -> Option<u32> {
    if is_direct_surface_carrier(by_id.get(&id)?.class) {
        return Some(id);
    }
    aliases.get(&id).copied()
}

/// The direct carrier at the end of the references from `id`. `resolved` has
/// the outcome of each record that a chain passed, so that every record is
/// followed once.
fn resolves_to_carrier(
    by_id: &HashMap<u32, Record<'_>>,
    resolved: &mut HashMap<u32, Option<u32>>,
    id: u32,
) -> Option<u32> {
    let mut passed = Vec::new();
    let mut current = id;
    let carrier = loop {
        // A record without an outcome that the chain meets again closes a cycle.
        match resolved.entry(current) {
            Entry::Occupied(known) => break *known.get(),
            Entry::Vacant(place) => place.insert(None),
        };
        passed.push(current);
        let Some(record) = by_id.get(&current) else {
            break None;
        };
        if is_direct_surface_carrier(record.class) {
            break Some(current);
        }
        let Some(next) = referenced_carrier(record, by_id) else {
            break None;
        };
        current = next;
    };
    for record in passed {
        resolved.insert(record, carrier);
    }
    carrier
}

fn referenced_carrier(record: &Record<'_>, by_id: &HashMap<u32, Record<'_>>) -> Option<u32> {
    match record.class {
        0xf1 => {
            let (carrier, kind) = fillet_wrapper_carrier(record.payload)?;
            let target = *by_id.get(&carrier)?;
            let expected = match kind {
                1 => 0xc9,
                2 => 0xcc,
                3 => 0xcb,
                4 => 0xd8,
                _ => return None,
            };
            (target.class == expected).then_some(carrier)
        }
        0xf2 => {
            let (references, position) = wire::tokens::counted_refs(record.payload)?;
            let [plane] = references.as_slice() else {
                return None;
            };
            (record.payload.len() == position + PLANE_WRAPPER_TAIL_LEN
                && by_id.get(plane)?.class == 0xc8)
                .then_some(*plane)
        }
        0xd6 => {
            let parsed = parse_offset_result(record.payload)?;
            let [carrier, _] = parsed.references;
            let class = by_id.get(&carrier)?.class;
            let agrees = match parsed.kind {
                0 => matches!(class, 0xd2 | OFFSET_SURFACE_CLASS | NURBS_SURFACE_CLASS),
                1 => class == 0xc9,
                3 => class == 0xcc,
                OFFSET_PLANE_KIND => class == 0xc8,
                6 => class == 0xd8,
                8 => class == 0xd2,
                _ => false,
            };
            agrees.then_some(carrier)
        }
        0xf4 => {
            if record.payload.first() != Some(&0x85) {
                return None;
            }
            let mut position = 1;
            let mut references = [0u32; 5];
            for reference in &mut references {
                *reference = e5_object_ref(record.payload, &mut position)?;
            }
            if record.payload.len() != position + 9 {
                return None;
            }
            Some(references[0])
        }
        0xd4 => {
            let (references, position) = wire::tokens::counted_refs(record.payload)?;
            if references.len() != 1 || position != record.payload.len() {
                return None;
            }
            let target = *by_id.get(&references[0])?;
            (target.class == NURBS_SURFACE_CLASS).then_some(references[0])
        }
        _ => None,
    }
}

/// Checks that a curve-support side resolves to a direct p-curve or to a
/// finite, acyclic chain of curve-support records.
///
/// `closed` holds the supports already proven to close. Calls that share it
/// walk each support once.
fn curve_support_reference_closes(
    reference: u32,
    pcurves: &BTreeMap<u32, E5Pcurve>,
    supports: &BTreeMap<u32, E5EdgeSupport>,
    closed: &mut HashSet<u32>,
) -> bool {
    if pcurves.contains_key(&reference) || closed.contains(&reference) {
        return true;
    }
    let mut visiting = HashSet::new();
    let mut stack = Vec::new();
    stack.push((reference, false));
    while let Some((reference, leaving)) = stack.pop() {
        if pcurves.contains_key(&reference) {
            continue;
        }
        let Some(support) = supports.get(&reference) else {
            return false;
        };
        if leaving {
            visiting.remove(&reference);
            closed.insert(reference);
            continue;
        }
        if closed.contains(&reference) {
            continue;
        }
        if !visiting.insert(reference) {
            return false;
        }
        stack.push((reference, true));
        for child in support.pcurves().iter().rev() {
            if pcurves.contains_key(child) || closed.contains(child) {
                continue;
            }
            if !supports.contains_key(child) || visiting.contains(child) {
                return false;
            }
            stack.push((*child, false));
        }
    }
    true
}

/// The parameter that a bound states for `representation`, on the arcs of
/// `pcurve`.
fn bound_representation_parameter(
    bounds: &BTreeMap<u32, E5Bounds>,
    pcurves: &BTreeMap<u32, E5Pcurve>,
    bound_ref: u32,
    representation: u32,
    pcurve: u32,
) -> Option<FiniteReal> {
    let bounds = bounds.get(&bound_ref)?;
    let mut entries = bounds
        .entries
        .iter()
        .filter(|entry| entry.representation == representation);
    let entry = entries.next()?;
    if entries.any(|repeated| repeated != entry) {
        return None;
    }
    let (start, end) = match pcurves.get(&pcurve)? {
        E5Pcurve::Jet {
            first_arc, sites, ..
        } => {
            let span = super::parameters::arc_span(*first_arc, entry.code)?;
            (
                sites.get(span)?.knot.get(),
                sites.get(span.checked_add(1)?)?.knot.get(),
            )
        }
        E5Pcurve::Nurbs { knots, .. } => {
            let span = super::parameters::arc_span(0, entry.code)?;
            let interval = knots
                .windows(2)
                .filter(|pair| pair[0] < pair[1])
                .nth(span)?;
            (interval[0].get(), interval[1].get())
        }
        E5Pcurve::Line { .. }
        | E5Pcurve::Circle { .. }
        | E5Pcurve::Ellipse { .. }
        | E5Pcurve::Functions { .. } => {
            return (entry.code == 1).then_some(entry.parameter);
        }
    };
    super::parameters::arc_local_parameter(start, end, entry.parameter.get())
}

fn parse_bounds(record: &Record<'_>) -> Option<E5Bounds> {
    let count = record
        .payload
        .first()
        .and_then(|lead| lead.checked_sub(0x80))
        .map(usize::from)?;
    let mut position = 1;
    let mut representations = Vec::new();
    for _ in 0..count {
        let reference = e5_object_ref(record.payload, &mut position)?;
        representations.push(reference);
    }
    let count_byte = u8::try_from(count).ok()?;
    let byte_head = 0x80u8.checked_add(count_byte)?;
    let head = *record.payload.get(position)?;
    let mut view = View::over_retained(record.payload);
    if head == byte_head {
        position += 1;
        view.seek(position)?;
    } else if head < 0x80 {
        view.seek(position)?;
        let word = view.u32_le()?;
        if usize::try_from(word).ok()? != count {
            return None;
        }
    } else {
        return None;
    }
    let mut entries = Vec::new();
    for representation in representations {
        let (parameter, code) = (|| Some((FiniteReal::new(view.f64_le()?)?, view.u32_le()?)))()?;
        entries.push(E5BoundEntry {
            representation,
            parameter,
            code,
        });
    }
    view.is_empty().then_some(E5Bounds { entries })
}

fn parse_pcurve(record: &Record<'_>) -> Option<E5Pcurve> {
    parse_pcurve_payload(record.class, record.payload)
}

/// Read one p-curve payload of a class that [`is_pcurve_class`] admits.
pub(super) fn parse_pcurve_payload(class: u8, payload: &[u8]) -> Option<E5Pcurve> {
    if payload.first() != Some(&0x81) {
        return None;
    }
    let mut position = 1;
    let surface = e5_object_ref(payload, &mut position)?;
    let mut view = View::over_retained(payload);
    view.seek(position)?;
    match class {
        0x96 => parse_line_pcurve(surface, &mut view),
        0x97 => parse_circle_pcurve(surface, &mut view),
        0x98 => parse_ellipse_pcurve(surface, &mut view),
        0x9b => parse_function_pcurve(surface, &mut view),
        0xa0 => parse_jet_pcurve(payload, position, surface),
        0xaa => parse_nurbs_pcurve(payload, position, surface),
        _ => None,
    }
}

/// The class-`0x97` circle or the class-`0x96` line that `payload` stores.
pub(in crate::families) fn chart_curve(circle: bool, payload: &[u8]) -> Option<ChartCurve> {
    let raw = |pair: [FiniteReal; 2]| pair.map(FiniteReal::get);
    let class = if circle { 0x97 } else { 0x96 };
    match parse_pcurve_payload(class, payload)? {
        E5Pcurve::Line {
            origin,
            direction,
            range,
            ..
        } => Some(ChartCurve {
            shape: ChartShape::Line {
                origin: raw(origin),
                direction: raw(direction),
            },
            range: raw(range),
        }),
        E5Pcurve::Circle {
            center,
            radius,
            range,
            ..
        } => Some(ChartCurve {
            shape: ChartShape::Circle {
                center: raw(center),
                radius: radius.get(),
            },
            range: raw(range),
        }),
        _ => None,
    }
}

/// Third f64 of a 64-byte class-`0x96` remainder.
const E5_LINE_SENTINEL: [u8; 8] = [0xcd, 0xf8, 0xce, 0xfe, 0xcd, 0xf8, 0xce, 0xfe];

/// Largest difference of a stored unit scale from one.
const UNIT_SCALE_ROUNDING: f64 = 1.0e-12;

fn unit_scale(value: FiniteReal) -> bool {
    (value.get() - 1.0).abs() <= UNIT_SCALE_ROUNDING
}

fn parse_line_pcurve(surface: u32, view: &mut View<'_>) -> Option<E5Pcurve> {
    let numeric = view.remaining();
    let coefficients = if numeric == 48 {
        Some([
            finite_f64_le(view)?,
            finite_f64_le(view)?,
            finite_f64_le(view)?,
            finite_f64_le(view)?,
            finite_f64_le(view)?,
            finite_f64_le(view)?,
        ])
    } else if numeric == 64 {
        let origin_u = finite_f64_le(view)?;
        let origin_v = finite_f64_le(view)?;
        let sentinel = view.f64_le()?;
        if sentinel.to_le_bytes() != E5_LINE_SENTINEL {
            return None;
        }
        let direction_u = finite_f64_le(view)?;
        let direction_v = finite_f64_le(view)?;
        let param_lo = finite_f64_le(view)?;
        let param_hi = finite_f64_le(view)?;
        let marker = finite_f64_le(view)?;
        if !unit_scale(marker) {
            return None;
        }
        Some([
            origin_u,
            origin_v,
            direction_u,
            direction_v,
            param_lo,
            param_hi,
        ])
    } else {
        None
    }?;
    view.is_empty().then_some(E5Pcurve::Line {
        surface,
        origin: [coefficients[0], coefficients[1]],
        direction: [coefficients[2], coefficients[3]],
        range: [coefficients[4], coefficients[5]],
    })
}

fn parse_circle_pcurve(surface: u32, view: &mut View<'_>) -> Option<E5Pcurve> {
    let numeric = view.remaining();
    if numeric != 64 && numeric != 56 {
        return None;
    }
    let center = [finite_f64_le(view)?, finite_f64_le(view)?];
    let arcs = [view.u32_le()?, view.u32_le()?];
    let radius = PositiveReal::new(finite_f64_le(view)?.get())?;
    let range = [finite_f64_le(view)?, finite_f64_le(view)?];
    let tail = if numeric == 64 {
        [finite_f64_le(view)?, finite_f64_le(view)?]
    } else {
        let marker = finite_f64_le(view)?;
        if !unit_scale(marker) {
            return None;
        }
        [marker, marker]
    };
    view.is_empty().then_some(E5Pcurve::Circle {
        surface,
        center,
        arcs,
        radius,
        range,
        tail,
    })
}

fn parse_ellipse_pcurve(surface: u32, view: &mut View<'_>) -> Option<E5Pcurve> {
    let numeric = view.remaining();
    if numeric != 72 && numeric != 80 {
        return None;
    }
    let center = [finite_f64_le(view)?, finite_f64_le(view)?];
    let arcs = [view.u32_le()?, view.u32_le()?];
    let radii = [
        PositiveReal::new(finite_f64_le(view)?.get())?,
        PositiveReal::new(finite_f64_le(view)?.get())?,
    ];
    let rotation = finite_f64_le(view)?;
    let range = [finite_f64_le(view)?, finite_f64_le(view)?];
    if !unit_scale(finite_f64_le(view)?) {
        return None;
    }
    if numeric == 80 {
        finite_f64_le(view)?;
    }
    (view.is_empty() && range[0] < range[1]).then_some(E5Pcurve::Ellipse {
        surface,
        center,
        arcs,
        radii,
        rotation,
        range,
    })
}

/// The facet range, the wider range of the functions, and one function per
/// chart axis.
fn parse_function_pcurve(surface: u32, view: &mut View<'_>) -> Option<E5Pcurve> {
    let range = [finite_f64_le(view)?, finite_f64_le(view)?];
    let _domain = [finite_f64_le(view)?, finite_f64_le(view)?];
    let chart = [ChartFunction::read(view)?, ChartFunction::read(view)?];
    (view.is_empty() && range[0] < range[1]).then_some(E5Pcurve::Functions {
        surface,
        chart,
        range,
    })
}

const E5_NURBS_PCURVE_TAIL_BYTES: usize = super::limit_program::CurveLimits::LEN;

pub(super) fn finite_f64_le(view: &mut View<'_>) -> Option<FiniteReal> {
    FiniteReal::new(view.f64_le()?)
}

fn parse_nurbs_pcurve(payload: &[u8], position: usize, surface: u32) -> Option<E5Pcurve> {
    let mut view = View::over_retained(payload);
    view.seek(position)?;
    let rational = match view.u16_le()? {
        0 => false,
        1 => true,
        _ => return None,
    };
    let (degree, zero0, zero1, knot_count, zero2) = (|| {
        Some((
            view.u32_le()?,
            view.u32_le()?,
            view.u32_le()?,
            usize::try_from(view.u32_le()?).ok()?,
            view.u32_le()?,
        ))
    })()?;
    if degree == 0 || knot_count == 0 || [zero0, zero1, zero2] != [0; 3] {
        return None;
    }
    let knot_count_u64 = u64_from_index(knot_count);
    view.counted(knot_count_u64, 12)?;
    let mut knots = Vec::new();

    for _ in 0..knot_count {
        let knot = finite_f64_le(&mut view)?;
        knots.push(knot);
    }
    let mut multiplicities = Vec::new();

    for _ in 0..knot_count {
        let multiplicity = view.u32_le()?;
        multiplicities.push(multiplicity);
    }
    let max_control_count = view
        .remaining()
        .checked_sub(E5_NURBS_PCURVE_TAIL_BYTES)
        .map(|remaining| remaining / if rational { 24 } else { 16 })?;
    let (expanded_knots, control_count) =
        expand_nurbs_knots_limited(degree, &knots, &multiplicities, max_control_count)?;
    let control_count_u64 = u64_from_index(control_count);
    view.counted(control_count_u64, 16)?;

    let mut control_points = Vec::new();

    for _ in 0..control_count {
        let point = (|| Some([finite_f64_le(&mut view)?, finite_f64_le(&mut view)?]))()?;
        control_points.push(point);
    }
    let weights = if rational {
        let weights = read_finite_lane(&mut view, control_count)?;
        if weights.iter().any(|weight| weight.get() <= 0.0) {
            return None;
        }
        Some(weights)
    } else {
        None
    };
    let program = super::limit_program::CurveLimits::read(&mut view)?;
    if !program.is_disabled_identity() {
        return None;
    }
    let arcs = program.arcs();
    let locals = program.locals();
    let range = super::parameters::current_limits(arcs, 0, locals, |arc| {
        let next = knots.get(arc.checked_add(1)?)?;
        // A rational p-curve can state both limits from the start of arc one.
        let end = if rational { knots.last()? } else { next };
        Some([knots.get(arc)?.get(), end.get()])
    })?;
    let degree_index = usize::try_from(degree).ok()?;
    let domain_start = expanded_knots[degree_index].get();
    let domain_end = expanded_knots[control_count].get();
    let tolerance = EPS_PARAMETER_ENDPOINT * (1.0 + (domain_end - domain_start).abs());
    if domain_start >= domain_end
        || !tolerance.is_finite()
        || range[0].get() < domain_start - tolerance
        || range[1].get() > domain_end + tolerance
    {
        return None;
    }
    view.is_empty().then_some(E5Pcurve::Nurbs {
        surface,
        degree,
        knots: expanded_knots,
        control_points,
        weights,
        range,
    })
}

fn expand_nurbs_knots_limited(
    degree: u32,
    knots: &[FiniteReal],
    multiplicities: &[u32],
    max_control_count: usize,
) -> Option<(Vec<FiniteReal>, usize)> {
    if knots.len() != multiplicities.len()
        || knots.is_empty()
        || knots.windows(2).any(|pair| pair[0] >= pair[1])
        || multiplicities.contains(&0)
    {
        return None;
    }

    let total = multiplicities
        .iter()
        .try_fold(0usize, |total, &multiplicity| {
            total.checked_add(index_from_u32(multiplicity))
        })?;
    let (degree, control_count) = usize::try_from(degree)
        .ok()
        .and_then(|degree| Some((degree, total.checked_sub(degree.checked_add(1)?)?)))?;
    if control_count <= degree || control_count > max_control_count {
        return None;
    }

    let mut expanded = Vec::new();

    for (knot, multiplicity) in knots.iter().zip(multiplicities) {
        expanded.extend(std::iter::repeat_with(|| *knot).take(index_from_u32(*multiplicity)));
    }
    (expanded.len() == total).then_some((expanded, control_count))
}

fn read_finite_lane(view: &mut View<'_>, count: usize) -> Option<Vec<FiniteReal>> {
    let count_u64 = u64_from_index(count);
    view.counted(count_u64, 8)?;
    let mut values = Vec::new();

    for _ in 0..count {
        let value = finite_f64_le(view)?;
        values.push(value);
    }
    Some(values)
}

fn read_u32_lane(view: &mut View<'_>, count: usize) -> Option<Vec<u32>> {
    let count_u64 = u64_from_index(count);
    view.counted(count_u64, 4)?;
    let mut values = Vec::new();

    for _ in 0..count {
        let value = view.u32_le()?;
        values.push(value);
    }
    Some(values)
}

fn parse_jet_pcurve(payload: &[u8], position: usize, surface: u32) -> Option<E5Pcurve> {
    let mut view = View::over_retained(payload);
    view.seek(position)?;
    let (degree, zero0, zero1, site_count, first_arc) = (|| {
        Some((
            view.u32_le()?,
            view.u32_le()?,
            view.u32_le()?,
            usize::try_from(view.u32_le()?).ok()?,
            view.i32_le()?,
        ))
    })()?;
    if degree != 5 || site_count == 0 || [zero0, zero1] != [0; 2] {
        return None;
    }
    let knots = read_finite_lane(&mut view, site_count)?;
    let multiplicities = read_u32_lane(&mut view, site_count)?;
    let repeats_count = view.u16_le().map(usize::from) == Some(site_count);
    if !repeats_count || view.i16_le().map(i32::from) != Some(first_arc) {
        return None;
    }
    let x = read_finite_lane(&mut view, site_count)?;
    let y = read_finite_lane(&mut view, site_count)?;
    let dx = read_finite_lane(&mut view, site_count)?;
    let dy = read_finite_lane(&mut view, site_count)?;
    if view.u16_le() != Some(1) {
        return None;
    }
    let ddx = read_finite_lane(&mut view, site_count)?;
    let ddy = read_finite_lane(&mut view, site_count)?;
    let range_values = (|| Some([finite_f64_le(&mut view)?, finite_f64_le(&mut view)?]))()?;
    let first_knot = knots.first()?.get();
    let final_knot = knots.last()?.get();
    let expected_sum = u32::try_from(site_count)
        .ok()
        .and_then(|count| count.checked_mul(3))
        .and_then(|interior| (degree + 1).checked_add(interior));
    let range_tolerance = EPS_PARAMETER_ENDPOINT * (1.0 + first_knot.abs().max(final_knot.abs()));
    if !view.is_empty()
        || knots.windows(2).any(|pair| pair[0] >= pair[1])
        || multiplicities
            .iter()
            .enumerate()
            .any(|(index, multiplicity)| {
                *multiplicity
                    != if site_count == 1 || index == 0 || index == site_count - 1 {
                        degree + 1
                    } else {
                        3
                    }
            })
        || multiplicities
            .iter()
            .try_fold(0_u32, |sum, multiplicity| sum.checked_add(*multiplicity))
            != expected_sum
        || !range_tolerance.is_finite()
        || range_values[0].get() >= range_values[1].get()
        || range_values[0].get() < first_knot - range_tolerance
        || range_values[1].get() > final_knot + range_tolerance
    {
        return None;
    }

    let mut sites = Vec::new();

    for ((((((knot, multiplicity), u), v), du), dv), (ddu, ddv)) in knots
        .into_iter()
        .zip(multiplicities)
        .zip(x)
        .zip(y)
        .zip(dx)
        .zip(dy)
        .zip(ddx.into_iter().zip(ddy))
    {
        sites.push(E5PcurveJetSite {
            knot,
            multiplicity,
            point: [u, v],
            first_derivatives: [du, dv],
            second_derivatives: [ddu, ddv],
        });
    }
    Some(E5Pcurve::Jet {
        surface,
        first_arc,
        sites,
        range: [range_values[0], range_values[1]],
    })
}

/// The faces to leave out so that the two uses of each shared edge have
/// opposite senses: one after the other, the face with the most uses that
/// contradict another one. Of several such faces, the one with the highest record id is left out.
fn contradictory_faces(faces: &[E5Face]) -> Vec<u32> {
    let mut edge_indices = HashMap::<u32, usize>::new();
    let mut uses = Vec::<Vec<(u32, Sign)>>::new();
    let mut face_edges = HashMap::<u32, Vec<usize>>::new();
    for face in faces {
        for loop_ in &face.loops {
            for member in &loop_.members {
                let next = uses.len();
                let edge_index = *edge_indices.entry(member.edge_use).or_insert_with(|| {
                    uses.push(Vec::new());
                    next
                });
                uses[edge_index].push((face.record_id, loop_.edge_sense(member)));
                face_edges
                    .entry(face.record_id)
                    .or_default()
                    .push(edge_index);
            }
        }
    }
    let contradiction_pair = |edge_uses: &[(u32, Sign)]| match edge_uses {
        [(one, sense), (other, opposite)] if sense == opposite => Some([*one, *other]),
        _ => None,
    };
    let mut contradictions = HashMap::<u32, usize>::new();
    let mut ranked = BTreeSet::<(usize, u32)>::new();
    let adjust = |contradictions: &mut HashMap<u32, usize>,
                  ranked: &mut BTreeSet<(usize, u32)>,
                  face: u32,
                  delta: isize,
                  removed: &HashSet<u32>| {
        if removed.contains(&face) {
            return;
        }
        let old = contradictions.get(&face).copied().unwrap_or(0);
        if old > 0 {
            ranked.remove(&(old, face));
        }
        let new = if delta > 0 {
            old + 1
        } else {
            let Some(next) = old.checked_sub(1) else {
                return;
            };
            next
        };
        if new > 0 {
            contradictions.insert(face, new);
            ranked.insert((new, face));
        } else {
            contradictions.remove(&face);
        }
    };
    let empty_removed = HashSet::new();
    for edge_uses in &uses {
        if let Some(pair) = contradiction_pair(edge_uses) {
            for face in pair {
                adjust(&mut contradictions, &mut ranked, face, 1, &empty_removed);
            }
        }
    }
    let mut left_out = Vec::new();
    let mut removed = HashSet::new();
    while let Some((_, face)) = ranked.pop_last() {
        left_out.push(face);
        removed.insert(face);
        contradictions.remove(&face);
        let Some(mut incident) = face_edges.remove(&face) else {
            continue;
        };
        incident.sort_unstable();
        incident.dedup();
        for edge_index in incident {
            let edge_uses = &mut uses[edge_index];
            if let Some(pair) = contradiction_pair(edge_uses) {
                for other in pair {
                    adjust(&mut contradictions, &mut ranked, other, -1, &removed);
                }
            }
            edge_uses.retain(|(user, _)| *user != face);
            if let Some(pair) = contradiction_pair(edge_uses) {
                for other in pair {
                    adjust(&mut contradictions, &mut ranked, other, 1, &removed);
                }
            }
        }
    }
    left_out
}

/// Apply the root-context sign of each loop to the order and the senses of its
/// members.
fn orient_loops(faces: &mut [E5Face]) {
    for face in faces {
        for loop_ in &mut face.loops {
            let flip = loop_.absolute_orientation == Sign::Negative;
            let mut oriented = Vec::new();
            for index in 0..loop_.members.len() {
                let serialized_index = if flip {
                    loop_.members.len() - 1 - index
                } else {
                    index
                };
                oriented.push(E5OrientedMember {
                    serialized_index,
                    reversed: loop_.members[serialized_index].reversed ^ flip,
                });
            }
            loop_.oriented_members = Some(oriented);
        }
    }
}

fn parse_bodies(records: &[Record<'_>], by_id: &HashMap<u32, Record<'_>>) -> Option<Vec<E5Body>> {
    let mut bodies = Vec::new();
    for record in records.iter().filter(|record| record.class == 0x01) {
        if record.payload.first() != Some(&0x81) {
            return None;
        }
        let mut position = 1;
        let root_id = e5_object_ref(record.payload, &mut position)?;
        if position != record.payload.len() {
            return None;
        }
        let root = by_id.get(&root_id)?;
        if root.class != 0x08 {
            return None;
        }
        let faces = parse_body_root(root.payload)?;
        if faces.iter().any(|face| {
            by_id
                .get(&face.record_id)
                .is_none_or(|target| target.class != 0x00)
        }) {
            return None;
        }
        bodies.push(E5Body {
            record_id: record.id,
            skin: false,
            faces,
        });
    }
    Some(bodies)
}

fn parse_unbound_roots(records: &[Record<'_>], by_id: &HashMap<u32, Record<'_>>) -> Vec<E5Body> {
    records
        .iter()
        .filter_map(|record| Some((record.id, skin_faces(record)?)))
        .filter(|(_, faces)| {
            faces.iter().all(|face| {
                by_id
                    .get(&face.record_id)
                    .is_some_and(|target| target.class == 0x00 && !is_datum_face(target))
            }) && !is_axis_system(faces, by_id)
        })
        .map(|(record_id, faces)| E5Body {
            record_id,
            skin: true,
            faces,
        })
        .collect()
}

/// The faces of a class-`0x08` root that is a skin.
fn skin_faces(record: &Record<'_>) -> Option<Vec<E5BodyFace>> {
    if record.class != 0x08 {
        return None;
    }
    parse_root_with_head(record.payload, 3)
}

/// Whether the faces of a skin are the coordinate planes of an axis system:
/// three perpendicular planes with one origin and one unbounded extent.
fn is_axis_system(faces: &[E5BodyFace], by_id: &HashMap<u32, Record<'_>>) -> bool {
    let plane = |face: &E5BodyFace| {
        let face = parse_face(by_id.get(&face.record_id)?)?;
        let carrier = by_id
            .get(&face.surface)
            .filter(|carrier| carrier.class == 0xc8 && face.loops.len() == 1)?;
        let (u_axis, v_axis) = super::records::stored_plane_axes(carrier.payload)?;
        let bounds = carrier.payload.len().checked_sub(32)?;
        let mut extents = (0..4).map(|index| {
            Some(
                crate::wire::bytes::f64_le(carrier.payload, bounds + 8 * index)?
                    .get()
                    .abs(),
            )
        });
        let extent = extents.next()??;
        extents.all(|other| other == Some(extent)).then_some((
            carrier.payload.get(1..25)?,
            extent,
            u_axis.as_raw().cross(*v_axis.as_raw()),
        ))
    };
    let planes = faces.iter().map(plane).collect::<Option<Vec<_>>>();
    let Some([one, two, three]) = planes.as_deref() else {
        return false;
    };
    let perpendicular = |left: &(&[u8], f64, Vector3), right: &(&[u8], f64, Vector3)| {
        left.0 == right.0
            && left.1 == right.1
            && left.2.dot(right.2).abs() <= AXIS_SYSTEM_COSINE_TOLERANCE
    };
    perpendicular(one, two) && perpendicular(two, three) && perpendicular(three, one)
}

/// Largest cosine between two planes of an axis system.
const AXIS_SYSTEM_COSINE_TOLERANCE: f64 = 1.0e-9;

/// Whether a face that no body names bounds a datum plane.
fn is_datum_face(record: &Record<'_>) -> bool {
    parse_face(record).is_some_and(|face| face.datum)
}

/// Whether `bytes` holds a body record, or a face record that does not bound a
/// datum plane or an axis system.
pub(crate) fn stores_boundary_records(bytes: &[u8]) -> bool {
    let records: Vec<Record<'_>> = records(bytes).collect();
    let by_id = records.iter().map(|record| (record.id, *record)).collect();
    records.iter().any(|record| record.class == 0x01)
        || !boundary_face_ids(&records, &by_id).is_empty()
}

fn parse_body_root(payload: &[u8]) -> Option<Vec<E5BodyFace>> {
    parse_root_with_head(payload, 1)
}

fn parse_root_with_head(payload: &[u8], head: i16) -> Option<Vec<E5BodyFace>> {
    let mut position = 0;
    let count = e5_count(payload, &mut position)?;
    let count_token = payload.get(..position)?;
    let mut faces = Vec::new();
    for _ in 0..count {
        faces.push(e5_object_ref(payload, &mut position)?);
    }
    let sign_marker = payload.get(position..)?;
    if !sign_marker.starts_with(count_token) {
        return None;
    }
    position += count_token.len();
    let sign_bytes = payload.get(position..)?;
    if sign_bytes.len() != (faces.len() + 2) * 2 {
        return None;
    }
    if View::i16_le_at(sign_bytes, 0) != Some(head)
        || View::i16_le_at(sign_bytes, 2 * (faces.len() + 1)) != Some(-1)
    {
        return None;
    }
    let mut occurrences = Vec::new();
    for (index, record_id) in faces.into_iter().enumerate() {
        let sign = View::i16_le_at(sign_bytes, 2 * (index + 1)).and_then(Sign::from_i16)?;
        occurrences.push(E5BodyFace {
            record_id,
            orientation: sign.flipped(),
        });
    }
    Some(occurrences)
}

/// The ids of the face records (class `0x00`) among the E5 records of
/// `bytes`.
pub(crate) fn face_record_ids(bytes: &[u8]) -> std::collections::BTreeSet<u32> {
    records(bytes)
        .filter(|record| record.class == 0x00)
        .map(|record| record.id)
        .collect()
}

fn records(bytes: &[u8]) -> impl Iterator<Item = Record<'_>> + '_ {
    crate::container::all_e5_record_spans(bytes).filter_map(|span| {
        let start = span.start;
        Some(Record {
            class: bytes[start + 3],
            id: View::u32_le_at(bytes, start + 9)?,
            payload: &bytes[start + 13..span.end],
        })
    })
}

fn parse_face(record: &Record<'_>) -> Option<RawFace> {
    let count = record
        .payload
        .first()
        .and_then(|lead| lead.checked_sub(0x81))
        .map(usize::from)?;
    if count == 0 {
        return None;
    }
    let mut position = 1;
    let surface = e5_object_ref(record.payload, &mut position)?;
    let mut loops = Vec::new();
    for _ in 0..count {
        let loop_id = e5_object_ref(record.payload, &mut position)?;
        loops.push(loop_id);
    }
    let trailer_sign = View::i16_le_at(record.payload, position).and_then(Sign::from_i16)?;
    let datum = match record.payload.get(position + 2..)? {
        [] | [0] => false,
        [1] => true,
        _ => return None,
    };
    Some(RawFace {
        id: record.id,
        surface,
        loops,
        trailer_sign,
        datum,
    })
}

/// Read one E5 token: a record identity or a member count.
pub(crate) fn e5_object_ref(payload: &[u8], position: &mut usize) -> Option<u32> {
    wire::tokens::object_ref(payload, position)
}

fn e5_count(payload: &[u8], position: &mut usize) -> Option<usize> {
    usize::try_from(e5_object_ref(payload, position)?).ok()
}

fn parse_loop<'a>(record: &Record<'a>) -> Option<RawLoop<'a>> {
    let mut position = 0;
    let member_count = e5_count(record.payload, &mut position)?;
    let edge_count = member_count / 2;
    if edge_count == 0 {
        return None;
    }
    let mut pcurves = Vec::new();
    let mut edges = Vec::new();
    for _ in 0..edge_count {
        pcurves.push(e5_object_ref(record.payload, &mut position)?);
        edges.push(e5_object_ref(record.payload, &mut position)?);
    }
    let surface = if member_count % 2 == 1 {
        Some(e5_object_ref(record.payload, &mut position)?)
    } else {
        None
    };
    if e5_count(record.payload, &mut position)? != edge_count {
        return None;
    }
    let signs = record.payload.get(position..)?;
    let outer = if surface.is_some() {
        loop_signs(signs, edge_count)?
    } else {
        omitted_loop_signs(signs, edge_count)?
    };
    Some(RawLoop {
        id: record.id,
        surface,
        pcurves,
        edges,
        outer,
        signs,
    })
}

/// Bytes after the sign words of a long class-`0x09` trailer.
const E5_LOOP_LONG_SUFFIX_LEN: usize = 73;
const E5_LOOP_LONG_TERMINAL: i16 = 3;

/// Loop role from the sign words of a loop that omits its surface reference.
fn omitted_loop_signs(signs: &[u8], edge_count: usize) -> Option<bool> {
    let expected = edge_count.checked_mul(6)?.checked_add(6)?;
    (signs.len() == expected)
        .then(|| loop_role(signs))
        .flatten()
}

/// Loop role from the sign words of a loop that names its surface: the shared
/// words and one terminal word, with an optional suffix.
fn loop_signs(signs: &[u8], edge_count: usize) -> Option<bool> {
    let frame = edge_count.checked_mul(6)?.checked_add(8)?;
    let long = signs.len() == frame.checked_add(E5_LOOP_LONG_SUFFIX_LEN)?;
    if !long && signs.len() != frame {
        return None;
    }
    let terminal = if long { E5_LOOP_LONG_TERMINAL } else { 0 };
    if View::i16_le_at(signs, frame - 2) != Some(terminal) {
        return None;
    }
    loop_role(signs.get(..frame - 2)?)
}

/// `true` for an outer loop. Words 0 and 1 are signs, word 2 is `-1`, and each
/// other word is a sign or zero.
fn loop_role(signs: &[u8]) -> Option<bool> {
    let word = |index: usize| View::i16_le_at(signs, 2 * index);
    Sign::from_i16(word(0)?)?;
    let role = Sign::from_i16(word(1)?)?;
    let valid = word(2) == Some(-1)
        && (0..signs.len() / 2).all(|index| matches!(word(index), Some(-1..=1)));
    valid.then_some(role == Sign::Positive)
}

/// Circle and loop forms that transfer with a loss.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct E5UncertainForms {
    /// A class-`0x97` record used the 56-byte numeric remainder.
    pub(super) short_circle: bool,
    /// A class-`0x09` record omitted its surface reference.
    pub(super) omitted_loop_surface: bool,
}

pub(super) fn uncertain_e5_forms(bytes: &[u8]) -> E5UncertainForms {
    let mut forms = E5UncertainForms::default();
    for record in records(bytes) {
        if record.class == 0x97
            && matches!(parse_pcurve(&record), Some(E5Pcurve::Circle { .. }))
            && circle_numeric_len(&record) == Some(56)
        {
            forms.short_circle = true;
        }
        if record.class == 0x09
            && matches!(parse_loop(&record), Some(loop_record) if loop_record.surface.is_none())
        {
            forms.omitted_loop_surface = true;
        }
    }
    forms
}

pub(super) fn topology_uses_jet_subrange(topology: &E5Topology) -> bool {
    topology.carried_pcurves().any(|pcurve| match pcurve {
        E5Pcurve::Jet { sites, range, .. } => {
            let [Some(first_knot), Some(final_knot)] =
                [sites.first(), sites.last()].map(|site| site.map(|site| site.knot.get()))
            else {
                return false;
            };
            range[0].get() != first_knot
                || (range[1].get() - final_knot).abs() > EPS_PARAMETER_ENDPOINT * final_knot.abs()
        }
        _ => false,
    })
}

/// Supports of the result body whose correspondence program is not read, or
/// that name a space curve as a facet.
pub(super) fn unread_support_programs(topology: &E5Topology) -> usize {
    topology
        .curve_supports
        .values()
        .filter(|support| {
            matches!(support, E5EdgeSupport::Facets { .. })
                || support.pcurves().iter().any(|facet| {
                    !topology.pcurves.contains_key(facet)
                        && !topology.curve_supports.contains_key(facet)
                })
        })
        .count()
}

/// Faces and p-curves of the result body in a record form whose reading is
/// assumed.
pub(super) fn assumed_forms(bytes: &[u8], topology: &E5Topology) -> usize {
    let mut assumed: HashSet<u32> = super::records::e5_rolling_ball_jets(bytes)
        .into_iter()
        .filter(|jet| jet.assumed_limits)
        .map(|jet| jet.record_id)
        .collect();
    let mut named = HashMap::new();
    for record in records(bytes) {
        let assumes = match record.class {
            0x00 => {
                if let Some(face) = parse_face(&record) {
                    named.insert(face.id, face.surface);
                }
                false
            }
            0xd2 | 0xd3 | OFFSET_SURFACE_CLASS | 0xf2 | RULED_SURFACE_CLASS => true,
            0xd6 => parse_offset_result(record.payload)
                .is_some_and(|offset| offset.kind != OFFSET_PLANE_KIND),
            0xf1 => parse_e5_fillet_wrapper(record.payload).is_none(),
            _ => false,
        };
        if assumes {
            assumed.insert(record.id);
        }
    }
    let faces = topology.faces.iter().filter(|face| {
        face.has_carrier()
            && (assumed.contains(&face.surface)
                || named
                    .get(&face.record_id)
                    .is_some_and(|surface| assumed.contains(surface)))
    });
    let pcurves = topology.carried_pcurves().filter(|pcurve| {
        matches!(
            pcurve,
            E5Pcurve::Ellipse { .. } | E5Pcurve::Functions { .. }
        )
    });
    faces.count() + pcurves.count()
}

/// Class-`0xe7` surfaces and class-`0xaa` p-curves of the result body in a
/// stored form with an unsettled reading.
pub(super) fn assumed_nurbs_forms(surfaces: &[E5Surface], topology: &E5Topology) -> usize {
    let named: HashSet<u32> = topology.faces.iter().map(|face| face.surface).collect();
    let assumed = surfaces
        .iter()
        .filter(|surface| surface.assumed_form && named.contains(&surface.record_id));
    let rational = topology.carried_pcurves().filter(|pcurve| {
        matches!(
            pcurve,
            E5Pcurve::Nurbs {
                weights: Some(_),
                ..
            }
        )
    });
    assumed.count() + rational.count()
}

pub(super) fn topology_uses_wide_sample_count(bytes: &[u8], topology: &E5Topology) -> bool {
    let mut by_id = HashMap::new();
    for record in records(bytes) {
        by_id.insert(record.id, record);
    }
    topology.curve_supports.keys().any(|id| {
        by_id.get(id).is_some_and(|record| {
            super::support::uses_wide_sample_count(record.class, record.payload)
        })
    })
}

fn circle_numeric_len(record: &Record<'_>) -> Option<usize> {
    if record.payload.first() != Some(&0x81) {
        return None;
    }
    let mut position = 1;
    e5_object_ref(record.payload, &mut position)?;
    record.payload.len().checked_sub(position)
}

/// Count byte of a class-`0xff` edge tail that stores no attribute.
const NO_EDGE_ATTRIBUTE: u8 = 0x80;
/// Packed-tail flag of a length-framed attribute.
const EDGE_ATTRIBUTE: u8 = 0x08;
/// Packed-tail flag of an attribute that stores a type word before its length.
const TYPED_EDGE_ATTRIBUTE: u8 = 0x04;
/// Packed-tail bits that are not the sense.
const EDGE_TAIL_FLAGS: u8 = 0x20 | EDGE_ATTRIBUTE | TYPED_EDGE_ATTRIBUTE;

/// The part of a class-`0xff` payload after its five references: the sense of
/// the edge on its curve support, then an optional attribute list.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "E5EdgeTailWire", into = "E5EdgeTailWire")]
pub(crate) struct E5EdgeTail {
    bytes: Vec<u8>,
    sense: Sign,
    unread: bool,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct E5EdgeTailWire {
    sense: i8,
    bytes: NativeBytes,
}

impl E5EdgeTail {
    fn read(tail: &[u8]) -> Option<Self> {
        let first = *tail.first()?;
        let packed = match first & !EDGE_TAIL_FLAGS {
            1 => Some(Sign::Positive),
            2 => Some(Sign::Negative),
            _ => None,
        }
        .filter(|_| tail.get(1) != Some(&0));
        let (sense, unread) = if let Some(sense) = packed {
            let attribute = &tail[1..];
            if !attribute.is_empty() && !is_edge_attribute(first, attribute) {
                return None;
            }
            (sense, !attribute.is_empty())
        } else {
            let sense = View::i16_le_at(tail, 0).and_then(Sign::from_i16)?;
            let unread = match tail.get(2..)? {
                [NO_EDGE_ATTRIBUTE] => false,
                [NO_EDGE_ATTRIBUTE, low, high, NO_EDGE_ATTRIBUTE] => *low != 0 || *high != 0,
                _ => return None,
            };
            (sense, unread)
        };
        Some(Self {
            bytes: tail.to_vec(),
            sense,
            unread,
        })
    }
}

/// Whether `bytes` is one attribute in the form that the packed tail byte
/// selects, and nothing else.
fn is_edge_attribute(packed: u8, bytes: &[u8]) -> bool {
    let length_at = match packed & (EDGE_ATTRIBUTE | TYPED_EDGE_ATTRIBUTE) {
        EDGE_ATTRIBUTE => 1,
        TYPED_EDGE_ATTRIBUTE => 3,
        _ => return false,
    };
    bytes.first() == Some(&0x81)
        && View::u32_le_at(bytes, length_at).and_then(|length| usize::try_from(length).ok())
            == bytes.len().checked_sub(length_at + 4)
}

impl From<E5EdgeTail> for E5EdgeTailWire {
    fn from(value: E5EdgeTail) -> Self {
        Self {
            sense: match value.sense {
                Sign::Positive => 1,
                Sign::Negative => -1,
            },
            bytes: value.bytes.into(),
        }
    }
}

impl TryFrom<E5EdgeTailWire> for E5EdgeTail {
    type Error = &'static str;
    fn try_from(wire: E5EdgeTailWire) -> Result<Self, Self::Error> {
        let parsed = Self::read(wire.bytes.as_ref()).ok_or("unsupported E5 edge tail")?;
        if Sign::from_i16(i16::from(wire.sense)) != Some(parsed.sense) {
            return Err("E5 edge tail sense disagrees with its bytes");
        }
        Ok(parsed)
    }
}

/// Edges and faces of the result body whose record tail stores content that
/// is not read.
pub(super) fn unread_record_tails(bytes: &[u8], topology: &E5Topology) -> usize {
    let mut unread = HashSet::new();
    for record in records(bytes) {
        let stores_unread = match record.class {
            0x00 => parse_face(&record).is_some_and(|face| face.datum),
            0xff => parse_edge_record(record.payload).is_some_and(|edge| edge.tail.unread),
            _ => false,
        };
        if stores_unread {
            unread.insert(record.id);
        }
    }
    let faces = topology.faces.iter().map(|face| face.record_id);
    faces
        .chain(topology.edges.keys().copied())
        .filter(|id| unread.contains(id))
        .count()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct E5EdgeRecord {
    pub(crate) references: [u32; 5],
    pub(crate) tail: E5EdgeTail,
}

pub(crate) fn parse_edge_record(payload: &[u8]) -> Option<E5EdgeRecord> {
    if payload.first() != Some(&0x85) {
        return None;
    }
    let mut position = 1;
    let mut references = [0; 5];
    for reference in &mut references {
        *reference = e5_object_ref(payload, &mut position)?;
    }
    Some(E5EdgeRecord {
        references,
        tail: E5EdgeTail::read(payload.get(position..)?)?,
    })
}

pub(super) fn parse_edge(payload: &[u8]) -> Option<E5Edge> {
    let parsed = parse_edge_record(payload)?;
    let references = parsed.references;
    let [support, start_vertex, end_vertex, parameter_start, parameter_end] = references;
    Some(E5Edge {
        support,
        start_vertex,
        end_vertex,
        parameter_start,
        parameter_end,
    })
}

fn solve_loop_chain(edge_ids: &[u32], edges: &BTreeMap<u32, E5Edge>) -> Option<Vec<bool>> {
    let first = edge_ids.first().and_then(|id| edges.get(id))?;
    let mut solutions = Vec::new();
    for first_reversed in [false, true] {
        let initial = if first_reversed {
            first.end_vertex
        } else {
            first.start_vertex
        };
        let mut current = if first_reversed {
            first.start_vertex
        } else {
            first.end_vertex
        };
        let mut senses = Vec::new();
        senses.push(first_reversed);
        let mut valid = true;
        for edge_id in &edge_ids[1..] {
            let edge = edges.get(edge_id)?;
            match (edge.start_vertex == current, edge.end_vertex == current) {
                (true, false) => {
                    senses.push(false);
                    current = edge.end_vertex;
                }
                (false, true) => {
                    senses.push(true);
                    current = edge.start_vertex;
                }
                _ => {
                    valid = false;
                    break;
                }
            }
        }
        if valid && current == initial {
            solutions.push(senses);
        }
    }
    if solutions.len() == 1 {
        return solutions.pop();
    }
    if edge_ids.len() == 2
        && solutions.len() == 2
        && solutions[0]
            .iter()
            .zip(&solutions[1])
            .all(|(left, right)| left != right)
    {
        return solutions.into_iter().find(|solution| !solution[0]);
    }
    None
}

#[cfg(test)]
mod tests;
