// SPDX-License-Identifier: Apache-2.0
//! Object-id topology in the CATIA `b5 03` short-frame family.

use cadmpeg_core::convert::{f64_from_index, truncate_f64_to_i64, truncate_f64_to_usize};

type VertexComponentOutput = (HashMap<u32, usize>, Vec<usize>, bool);
type LoopReferencesOutput = Option<(Vec<u32>, B5LoopMetadata, Vec<[i16; 3]>)>;

use std::collections::{hash_map::Entry, BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Range;

use cadmpeg_core::decode::{DecodeContext, View, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::{nurbs_pcurve_uv, rolling_ball_jet_point};
use cadmpeg_ir::geometry::analytic::ConeSurface;
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{
    Angle, FiniteReal, NonNegativeLength, PositiveAngle, PositiveLength, PositiveReal,
};
use cadmpeg_ir::topology::{IncreasingParameterInterval, Sense};
use cadmpeg_ir::units::{
    FinitePoint3, FiniteVector, FiniteVector3, OrthonormalFrame3, UnitVector3,
    COINCIDENCE_TOLERANCE,
};

/// Bodies that class-`5b` groups own.
pub(in crate::families) mod body_groups;
/// Geometry closure over every object run of a stream.
pub(in crate::families) mod closure;
/// Admitted topology control bytes.
pub(in crate::families) mod controls;
mod curve_wrapper;
mod placement;
/// Source-closed shell orientation for selected standard plane charts.
pub(in crate::families) mod shell_orientation;
mod spline_pcurve;
/// Copies of a surface under a similarity.
pub(in crate::families) mod surface_copy;
/// Vertex tables and typed endpoint references.
pub(in crate::families) mod vertex_refs;
use vertex_refs::{B5VertexRef, B5Vertices};

use body_groups::B5BodyGroup;
use controls::{B5EdgeTerminalControl, B5FramingControl, B5VertexIncidenceControl};
use placement::SurfacePlacement;

use super::vecmath::{add, components, coordinates, scale};
use crate::analytic::{
    periodic_angular_range_is_valid, sphere_angular_ranges_are_valid, torus_tube_range_is_valid,
};
use crate::checked::ExactUnitVector3;
use crate::families::chamfer::{ChamferParameters, ChamferResultKind};
use crate::families::knot_lane::{arc_start, limit_ordinals, KnotLane};
use crate::layout::{
    b5_arc_profile, b5_cone_payload, b5_cylinder_payload, b5_ellipse_pcurve_tail, b5_line_profile,
    b5_loop_numeric_terminal, b5_plane_payload, b5_revolution_carrier_tail, b5_sphere_payload,
    b5_torus_payload, b5_wide_fillet_tail,
};
use crate::wire;
use crate::wire::bytes::{f64_le, f64_point, read_f64_array};

const EPS_B5_GRAPH_GEOMETRY: f64 = 1.0e-9;
const EPS_B5_GRAPH_DEGENERATE: f64 = 1.0e-10;
const EPS_B5_GRAPH_EXACT_GEOMETRY: f64 = 1.0e-12;

/// Maximum frame-index, record-materialization, census, and graph-selection
/// operations admitted for one free-form object population. The allowance
/// covers one indexed-frame pass, topology materialization, dependency
/// closure, and one bounded graph-resolution pass.
// resource-cap: MAX_OBJECT_STREAM_SELECTION_WORK = 4
pub(in crate::families) const MAX_OBJECT_STREAM_SELECTION_WORK: usize = 2_000_000;

/// Resolved `b5 03` object-stream topology graph: faces, loops, pcurves, and
/// surfaces bound through the in-stream `object_id` map ([spec §6.6](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/catia.md#66-object-stream-topology-b5-03)),
/// together with the `05 08 01` vertex points used to bind edge endpoints.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct B5Graph {
    /// `true` when every serialized face and loop node belongs to the resolved
    /// reference-closed graph; `false` when the graph is its maximal closed
    /// subset.
    pub(in crate::families) complete: bool,
    /// `b5 03 5f` face nodes, in stream declaration order (equal to STEP
    /// `ADVANCED_FACE` order, [spec §6.6](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/catia.md#66-object-stream-topology-b5-03)).
    pub(in crate::families) faces: Vec<B5Face>,
    /// Structurally complete `b5 03 5f` records, keyed by object id.
    pub(in crate::families) face_records: BTreeMap<u32, B5FaceRecord>,
    /// `b5 03 62` loop nodes, keyed by `object_id`.
    pub(in crate::families) loops: BTreeMap<u32, B5Loop>,
    /// `b5 03 21` pcurve nodes, keyed by `object_id`.
    pub(in crate::families) pcurves: BTreeMap<u32, B5Pcurve>,
    /// Structurally bounded pcurve records whose parameter-space geometry is
    /// not yet assigned, keyed by `object_id`.
    pub(in crate::families) opaque_pcurves: BTreeMap<u32, B5OpaquePcurve>,
    /// Pcurve occurrence ids whose support is bound by a loop and both native
    /// edge-endpoint incidence records, but which have no standalone geometry
    /// record.
    pub(in crate::families) implicit_pcurves: BTreeMap<u32, u32>,
    /// `b5 03 27/28/2d` analytic surface nodes and `a8 03 34` NURBS
    /// surfaces, keyed by `object_id`.
    pub(in crate::families) surfaces: BTreeMap<u32, B5Surface>,
    /// Resolved class-`2e`/`38` surface alias targets, keyed by alias identity.
    pub(in crate::families) surface_aliases: BTreeMap<u32, u32>,
    /// Class-`3d` surfaces resolved by the placement of another surface.
    pub(in crate::families) placed_surfaces: BTreeSet<u32>,
    /// `b5 03 30` offset constructions, keyed by their result surface id.
    pub(in crate::families) offset_surfaces: BTreeMap<u32, B5OffsetSurface>,
    /// `b5 03 2c` extrusion constructions, keyed by their result surface id.
    pub(in crate::families) extrusion_surfaces: BTreeMap<u32, B5ExtrusionSurface>,
    /// Constructions of the revolution profiles that no line or arc record
    /// states, keyed by their curve id.
    pub(in crate::families) revolution_profiles: BTreeMap<u32, B5ExtrusionDirectrix>,
    /// `b5 03 37/3b` support-bound constructions, keyed by result surface id.
    pub(in crate::families) supported_surfaces: BTreeMap<u32, B5SupportedSurface>,
    /// Native class-`06` curve-parameter incidences, keyed by object id.
    pub(in crate::families) parameter_incidences: BTreeMap<u32, B5ParameterIncidence>,
    /// Native class-`5e` physical-edge records, keyed by object id.
    pub(in crate::families) edges: BTreeMap<u32, B5Edge>,
    /// Sense of each face with one signed shell-roster member, relative to the
    /// normal `∂P/∂U × ∂P/∂V` of its native surface chart.
    pub(in crate::families) chart_senses: BTreeMap<u32, Sense>,
    /// Native class-`5d` vertex-to-incidence links, keyed by object id.
    pub(in crate::families) vertex_incidence_links: BTreeMap<u32, B5VertexIncidenceLink>,
    /// Vertex tables with bounds-checked edge bindings.
    pub(in crate::families) vertices: B5Vertices,
    /// Ordered class-`06` start/end parameter-incidence references from each
    /// native class-`5e` edge.
    pub(in crate::families) edge_parameter_incidences: BTreeMap<u32, [u32; 2]>,
    /// Maximum incident endpoint residual for each logical vertex, keyed by
    /// the combined vertex index used by `edge_vertices`.
    pub(in crate::families) vertex_residuals: BTreeMap<usize, PositiveReal>,
    /// Greatest distance of a class-`06` station from its class-`5d` vertex,
    /// by vertex object id, where it exceeds the coincidence bound.
    pub(in crate::families) vertex_gaps: BTreeMap<u32, PositiveLength>,
    /// `b5 03 0e`/`0f` line and arc profile curves, keyed by `object_id`;
    /// referenced by `B5Surface::Revolution::profile_curve`.
    pub(in crate::families) profiles: BTreeMap<u32, B5Profile>,
}

/// The part of an object-stream graph that a caller reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::families) enum B5GraphScope {
    /// The complete graph, absent without a face or a loop.
    Topology,
    /// The graph without its vertices, absent without a face or a loop. It is
    /// not complete.
    TopologyCarriers,
    /// The graph of any construction records without its vertices.
    Carriers,
}

/// One native `5d` logical vertex: its object id and resolved world-frame
/// coordinate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::families) struct B5LogicalVertex {
    /// Native `5d` object id.
    pub(in crate::families) object_id: u32,
    /// World-frame coordinate resolved from native incidence.
    pub(in crate::families) point: FinitePoint3,
}

impl B5Graph {
    /// Follow surface aliases to their canonical terminal identity.
    #[must_use]
    pub(super) fn canonical_surface_id(&self, object_id: u32) -> Option<u32> {
        canonical_surface_id(&self.surface_aliases, object_id)
    }

    /// Return the length of the section coordinate of a rolling-ball surface.
    pub(super) fn rolling_ball_width(&self, object_id: u32) -> Option<PositiveLength> {
        rolling_ball_width(
            &self.surfaces,
            &self.supported_surfaces,
            object_id,
            self.canonical_surface_id(object_id),
        )
    }

    /// Greatest vertex gap at the ends of one edge.
    pub(super) fn edge_gap(&self, edge: u32) -> f64 {
        self.edges.get(&edge).map_or(0.0, |edge| {
            edge.vertices
                .iter()
                .filter_map(|vertex| self.vertex_gaps.get(vertex))
                .map(|gap| gap.get())
                .fold(0.0, f64::max)
        })
    }

    /// Object ids of the vertices with a gap on the edges of the graph faces.
    pub(in crate::families) fn gapped_vertices(&self) -> BTreeSet<u32> {
        self.loops
            .values()
            .flat_map(|ring| &ring.members)
            .filter_map(|member| self.edges.get(&member.edge))
            .flat_map(|edge| edge.vertices)
            .filter(|vertex| self.vertex_gaps.contains_key(vertex))
            .collect()
    }

    /// Object ids of the faces whose surface is a placement of another surface.
    pub(in crate::families) fn placed_faces(&self) -> HashSet<u32> {
        self.faces
            .iter()
            .filter(|face| {
                self.canonical_surface_id(face.surface)
                    .is_some_and(|surface| self.placed_surfaces.contains(&surface))
            })
            .map(|face| face.object_id)
            .collect()
    }

    /// Object ids of the faces whose sense no roster states.
    pub(in crate::families) fn gauged_faces(&self) -> HashSet<u32> {
        self.faces
            .iter()
            .map(|face| face.object_id)
            .filter(|face| !self.chart_senses.contains_key(face))
            .collect()
    }

    /// Return whether one face owns each loop, each loop member lies on the
    /// surface of its loop, and the edges of each loop close.
    pub(in crate::families) fn closes(&self) -> bool {
        let owners = face_loop_owner_counts(&self.faces);
        let edges = self.vertices.edges();
        owners.iter().all(|(loop_id, count)| {
            *count == 1
                && self.loops.get(loop_id).is_some_and(|loop_| {
                    loop_.members.iter().all(|member| {
                        (self
                            .pcurves
                            .get(&member.pcurve)
                            .is_some_and(|pcurve| pcurve.surface == loop_.surface)
                            || self
                                .opaque_pcurves
                                .get(&member.pcurve)
                                .is_some_and(|pcurve| pcurve.surface == loop_.surface)
                            || self.implicit_pcurves.get(&member.pcurve) == Some(&loop_.surface))
                            && edges.contains_key(&member.edge)
                    }) && loop_chain_closes(loop_, edges)
                })
        })
    }
}

/// Return the ordered start/end stations for one edge's occurrence of a
/// pcurve when both native endpoint incidences name that pcurve consistently.
pub(super) fn edge_pcurve_parameters(
    graph: &B5Graph,
    edge: u32,
    pcurve: u32,
) -> Option<[FiniteReal; 2]> {
    edge_pcurve_parameter_values(
        &graph.pcurves,
        &graph.edge_parameter_incidences,
        &graph.parameter_incidences,
        edge,
        pcurve,
    )
}

fn edge_pcurve_parameter_values(
    pcurves: &BTreeMap<u32, B5Pcurve>,
    edge_parameter_incidences: &BTreeMap<u32, [u32; 2]>,
    parameter_incidences: &BTreeMap<u32, B5ParameterIncidence>,
    edge: u32,
    pcurve: u32,
) -> Option<[FiniteReal; 2]> {
    let incidences = edge_parameter_incidences.get(&edge)?;
    let endpoints = incidences.map(|incidence_id| {
        let incidence = parameter_incidences.get(&incidence_id)?;
        let mut parameters = incidence
            .lanes
            .iter()
            .filter_map(|lane| (lane.curve == pcurve).then_some((lane.parameter, lane.control)));
        let parameter = parameters.next()?;
        parameters.all(|other| other == parameter).then_some(())?;
        pcurve_parameter(pcurves, pcurve, parameter)
    });
    Some([endpoints[0]?, endpoints[1]?])
}

/// Return the end of an interval that a station passes by at most the
/// incidence tolerance.
pub(super) fn interval_end(
    station: FiniteReal,
    [lower, upper]: [FiniteReal; 2],
) -> Option<FiniteReal> {
    let past = |over: f64| over > 0.0 && over <= POINT_TOLERANCE;
    if past(lower.get() - station.get()) {
        Some(lower)
    } else if past(station.get() - upper.get()) {
        Some(upper)
    } else {
        None
    }
}

/// Return the curve parameter of one class-`06` station. An arc number that
/// names no knot counts from arc 1. A station that passes an end of the curve
/// interval by at most the incidence tolerance is that end.
fn pcurve_parameter(
    pcurves: &BTreeMap<u32, B5Pcurve>,
    pcurve: u32,
    (local, arc): (FiniteReal, u32),
) -> Option<FiniteReal> {
    match pcurves.get(&pcurve) {
        Some(pcurve) => {
            let parameter = |arc| {
                pcurve
                    .parameterization
                    .parameter(&pcurve.distinct_knots, arc, local)
            };
            let station = parameter(arc).or_else(|| parameter(1))?;
            Some(
                pcurve_parameter_domain(pcurve)
                    .and_then(|domain| interval_end(station, domain))
                    .unwrap_or(station),
            )
        }
        None => Some(local),
    }
}

/// Return the section width of a rolling-ball surface. The pcurves of the
/// surface run from zero at the first limit to this length at the second limit.
fn rolling_ball_width(
    surfaces: &BTreeMap<u32, B5Surface>,
    supported: &BTreeMap<u32, B5SupportedSurface>,
    object_id: u32,
    canonical: Option<u32>,
) -> Option<PositiveLength> {
    let Some(B5Surface::RollingBall { definition, .. }) = surfaces.get(&object_id) else {
        return None;
    };
    let entry = supported
        .get(&object_id)
        .or_else(|| supported.get(&canonical?));
    if let Some(B5SupportedSurfaceParameters::Radius {
        construction_radius,
        ..
    }) = entry.map(|entry| &entry.parameters)
    {
        return Some(*construction_radius);
    }
    constant_rolling_ball_radius(definition)
}

fn constant_rolling_ball_radius(
    definition: &cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition,
) -> Option<PositiveLength> {
    const RELATIVE_TOLERANCE: f64 = 1.0e-5;
    let cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::RollingBallJet(jet) =
        definition
    else {
        return None;
    };
    let first = &jet.stations().first()?.site;
    let radius = first.first_limit.get().distance(first.center.get());
    if !radius.is_finite() || radius <= 0.0 {
        return None;
    }
    let matches = |distance: f64| {
        distance.is_finite() && (distance - radius).abs() <= RELATIVE_TOLERANCE * radius
    };
    jet.stations()
        .iter()
        .all(|station| {
            let center = station.site.center.get();
            matches(station.site.first_limit.get().distance(center))
                && matches(station.site.second_limit.get().distance(center))
        })
        .then(|| PositiveLength::new(radius))
        .flatten()
}

/// Follow a functional chain of ids with memoized outcomes so each node is
/// visited once; cycles resolve to `None`.
fn follow_chain(
    object_id: u32,
    resolved: &mut HashMap<u32, Option<u32>>,
    next: impl Fn(u32) -> Option<u32>,
) -> Option<u32> {
    let mut passed = Vec::new();
    let mut current = object_id;
    let target = loop {
        match resolved.entry(current) {
            Entry::Occupied(known) => break *known.get(),
            Entry::Vacant(place) => place.insert(None),
        };
        passed.push(current);
        let Some(step) = next(current) else {
            break Some(current);
        };
        current = step;
    };
    for node in passed {
        resolved.insert(node, target);
    }
    target
}

/// Follow one surface identity through a direct alias map.
pub(in crate::families) fn canonical_surface_id(
    aliases: &BTreeMap<u32, u32>,
    mut object_id: u32,
) -> Option<u32> {
    for _ in 0..=aliases.len() {
        match aliases.get(&object_id) {
            Some(&target) => object_id = target,
            None => return Some(object_id),
        }
    }
    None
}

fn canonical_surface_id_cached(
    aliases: &BTreeMap<u32, u32>,
    object_id: u32,
    resolved: &mut HashMap<u32, Option<u32>>,
) -> Option<u32> {
    follow_chain(object_id, resolved, |id| aliases.get(&id).copied())
}

/// A profile curve swept by a `b5 03 2d` surface of revolution.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::families) enum B5Profile {
    /// `b5 03 0e`: a line through `point` along `direction`.
    Line {
        /// A point on the line.
        point: FinitePoint3,
        /// Unit direction of the line.
        direction: ExactUnitVector3,
        /// Complete native line parameter interval.
        parameter_range: IncreasingParameterInterval,
    },
    /// `b5 03 0f`: an arc with a positive radius.
    Arc {
        /// Arc center.
        center: FinitePoint3,
        /// Unit vector from `center` toward the zero-angle point.
        direction_x: ExactUnitVector3,
        /// Unit vector orthogonal to `direction_x` completing the arc
        /// plane's basis.
        direction_y: ExactUnitVector3,
        /// Positive arc radius.
        radius: PositiveLength,
        /// Complete native arc-length parameter interval.
        parameter_range: IncreasingParameterInterval,
    },
    /// `b5 03 24` over a circle or an ellipse pcurve of a plane: the point at
    /// `t` is `center + scale·(cos(t/scale)·directions[0] +
    /// sin(t/scale)·directions[1])`.
    Conic {
        /// Center of the conic.
        center: FinitePoint3,
        /// The two orthogonal semi-axes divided by `scale`.
        directions: [FiniteVector3; 2],
        /// Quotient of the native parameter and the conic angle.
        scale: PositiveReal,
        /// Native parameter interval of the wrapper.
        parameter_range: IncreasingParameterInterval,
    },
}

impl B5Profile {
    pub(super) fn parameter_range(&self) -> IncreasingParameterInterval {
        match self {
            Self::Line {
                parameter_range, ..
            }
            | Self::Arc {
                parameter_range, ..
            }
            | Self::Conic {
                parameter_range, ..
            } => *parameter_range,
        }
    }
}

/// A resolved `b5 03` surface node ([spec §6.6](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/catia.md#66-object-stream-topology-b5-03)).
#[derive(Debug, Clone, PartialEq)]
pub(in crate::families) enum B5Surface {
    /// A NURBS surface whose parameter lattice is decoded but whose pole
    /// representation remains opaque.
    UnresolvedNurbs {
        /// Decoded degree, knot, multiplicity, and pole-cardinality fields.
        header: crate::families::a5a8::records::A8SurfaceHeader,
        /// Exact source payload, including the opaque pole representation.
        payload: Vec<u8>,
    },
    /// An identity-bearing surface record whose carrier geometry remains opaque.
    Unknown {
        /// Source record family.
        family: u8,
        /// Source surface class.
        class: u8,
        /// Exact source payload.
        payload: Vec<u8>,
    },
    /// `b5 03 27`: a plane spanned by `origin`, the stored first in-plane
    /// direction and `direction_v`.
    Plane {
        /// A point on the plane.
        origin: FinitePoint3,
        /// The unit normal `direction_u × direction_v`, normalized by its
        /// largest component, and the stored first in-plane unit direction
        /// `direction_u`.
        frame: OrthonormalFrame3,
        /// Second in-plane unit direction.
        direction_v: ExactUnitVector3,
        /// Active native U interval.
        u_range: IncreasingParameterInterval,
        /// Active native V interval.
        v_range: IncreasingParameterInterval,
    },
    /// `b5 03 28`: a cylinder with a positive radius.
    Cylinder {
        /// A point on the cylinder axis.
        origin: FinitePoint3,
        /// The unit cylinder axis `stored_u × stored_v`, normalized by its
        /// largest component, and the stored unit direction `stored_u`, the
        /// zero-angle ray.
        frame: OrthonormalFrame3,
        /// Positive cylinder radius.
        radius: PositiveLength,
        /// Active native circumferential interval.
        u_range: IncreasingParameterInterval,
        /// Active native axial interval.
        v_range: IncreasingParameterInterval,
        /// Divisor mapping native U to azimuth.
        angular_scale: FiniteReal,
        /// Origin of the full-turn native U chart.
        chart_origin: FiniteReal,
    },
    /// `b5 03 29`: a circular cone in its native arc-length/slant chart.
    Cone {
        /// Axis origin of the reference-radius cross section.
        origin: FinitePoint3,
        /// The stored cone-axis unit direction and the stored first transverse
        /// unit direction, the zero-angle ray.
        frame: OrthonormalFrame3,
        /// The stored second transverse unit direction.
        direction_y: UnitVector3,
        /// Generator angle from the radial plane, strictly between zero and a quarter
        /// turn.
        radial_angle: PositiveAngle,
        /// Reference radius of the conical surface, independent of the active chart ranges.
        reference_radius: FiniteReal,
        /// Active azimuth interval.
        angular_range: IncreasingParameterInterval,
        /// Native slant-coordinate range.
        slant_range: IncreasingParameterInterval,
        /// Subtract this value from native V to obtain local generator length.
        slant_shift: FiniteReal,
        /// Positive divisor mapping native U to azimuth.
        angular_scale: PositiveReal,
        /// Full-turn azimuth chart domain.
        angular_domain: IncreasingParameterInterval,
        /// Neutral carrier: its origin is the axis point at the slant-interval
        /// start and its radius is the cross-section radius there. Absent
        /// when the origin or radius cannot be admitted.
        surface: Option<ConeSurface>,
    },
    /// `b5 03 2a`: a sphere with a radius-scaled right-handed frame.
    Sphere {
        /// Sphere center.
        center: FinitePoint3,
        /// The polar-axis unit direction and the zero-azimuth unit direction.
        frame: OrthonormalFrame3,
        /// Quarter-turn azimuth unit direction.
        direction_y: UnitVector3,
        /// Positive sphere radius.
        radius: PositiveLength,
        /// Active azimuth interval, in radians.
        azimuth_range: IncreasingParameterInterval,
        /// Active latitude interval, in radians.
        latitude_range: IncreasingParameterInterval,
        /// Positive radius of the enclosing support-bound construction.
        construction_radius: PositiveLength,
        /// Origin of the native periodic V coordinate, in length units.
        chart_origin: FiniteReal,
    },
    /// `b5 03 2b`: a torus in its two arc-length angular coordinates.
    Torus {
        /// Torus center.
        center: FinitePoint3,
        /// The torus axis and the zero-major-angle direction.
        frame: OrthonormalFrame3,
        /// Quarter-turn major-angle direction.
        direction_y: ExactUnitVector3,
        /// Positive major radius.
        major_radius: PositiveLength,
        /// Positive minor radius.
        minor_radius: PositiveLength,
        /// Active major-angle interval.
        major_angular_range: IncreasingParameterInterval,
        /// Full-turn major-angle chart domain.
        major_angular_domain: IncreasingParameterInterval,
        /// Active minor-angle interval.
        minor_angular_range: IncreasingParameterInterval,
        /// Minor-angle chart domain: a full turn, or the arc of the tube outside
        /// the axis when the minor radius is greater than the major radius.
        minor_angular_domain: IncreasingParameterInterval,
        /// Positive divisor mapping native U to the major angle.
        major_scale: PositiveReal,
        /// Positive divisor mapping native V to the minor angle.
        minor_scale: PositiveReal,
    },
    /// `b5 03 2d`: a surface of revolution sweeping `profile_curve` about
    /// `axis_origin`/`axis_direction`.
    Revolution {
        /// `object_id` of the swept [`B5Profile`].
        profile_curve: u32,
        /// A point on the revolution axis.
        axis_origin: FinitePoint3,
        /// Unit revolution axis of the stored right-handed frame.
        axis_direction: UnitVector3,
        /// Active parameter interval of the swept profile.
        profile_range: IncreasingParameterInterval,
        /// Active native arc-length interval of the revolution.
        angular_range: IncreasingParameterInterval,
        /// Positive divisor mapping native V to a revolution angle.
        angular_scale: PositiveReal,
    },
    /// An `a8 03 34` inline-pole B-spline surface, resolved through
    /// [`crate::families::a5a8::records::a8_surfaces`] and merged into the same
    /// `object_id` namespace.
    Nurbs(NurbsSurface),
    /// An `a8 03 32` rolling-ball result carrier, resolved through its exact
    /// stored value and derivative jet.
    RollingBall {
        /// Persistent object id of the `a8 03 32` result carrier.
        carrier_object_id: u32,
        /// Exact procedural definition decoded from the stored jet.
        definition: Box<ProceduralSurfaceDefinition>,
    },
}

/// An offset result carrier kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum B5OffsetCarrierKind {
    /// The cache carrier form.
    Cache,
    /// The cylinder carrier form.
    Cylinder,
    /// The sphere carrier form.
    Sphere,
    /// The torus carrier form.
    Torus,
    /// The canonical cone carrier form.
    Cone,
    /// The plane carrier form.
    Plane,
    /// The rollingball carrier form.
    RollingBall,
    /// The extrusion carrier form.
    Extrusion,
}

impl B5OffsetCarrierKind {
    fn from_byte(byte: u8) -> Option<Self> {
        match byte {
            0x01 => Some(Self::Cache),
            0x05 => Some(Self::Cylinder),
            0x09 => Some(Self::Sphere),
            0x0d => Some(Self::Torus),
            0x11 => Some(Self::Cone),
            0x15 => Some(Self::Plane),
            0x19 => Some(Self::RollingBall),
            0x21 => Some(Self::Extrusion),
            _ => None,
        }
    }
}

/// A `b5 03 30` offset construction with an explicit result carrier.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::families) struct B5OffsetSurface {
    /// This construction's result surface id.
    pub(super) object_id: u32,
    /// Explicit analytic carrier for the offset result.
    pub(super) carrier_surface: u32,
    /// Surface from which the result is offset.
    pub(super) source_surface: u32,
    /// Signed offset distance in millimetres.
    pub(super) distance: FiniteReal,
    /// Native carrier-kind discriminator.
    pub(super) carrier_kind: B5OffsetCarrierKind,
    /// Increasing native U and V bounds.
    pub(super) parameter_bounds: [IncreasingParameterInterval; 2],
}

/// A `b5 03 2c` extrusion construction with an exact directrix.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::families) struct B5ExtrusionSurface {
    /// This construction's result surface id.
    pub(super) object_id: u32,
    /// Unit world-space extrusion direction.
    pub(super) direction: UnitVector3,
    /// Directrix parameter interval, then signed extrusion distance interval.
    pub(super) parameter_bounds: [IncreasingParameterInterval; 2],
    /// Exact directrix construction.
    pub(super) directrix: B5ExtrusionDirectrix,
}

/// Exact directrix construction selected by a `b5 03 2c` extrusion.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::families) enum B5ExtrusionDirectrix {
    /// One-support lift selected by a surface-curve wrapper or sampled map.
    SurfaceCurve {
        /// Persistent directrix object id.
        object_id: u32,
        /// `(surface, pcurve, pcurve range)` support side.
        support: (u32, u32, [FiniteReal; 2]),
        /// Increasing curve parameter range.
        parameter_range: IncreasingParameterInterval,
    },
    /// Fixed-direction offset carried by a `b5 03 14` record.
    Offset {
        /// Persistent offset-curve object id.
        object_id: u32,
        /// Complete source curve construction.
        source: Box<B5ExtrusionDirectrix>,
        /// Increasing interval on the source curve.
        source_parameter_range: IncreasingParameterInterval,
        /// Signed nonzero offset distance.
        distance: FiniteReal,
        /// Unit direction defining the positive offset side.
        direction: UnitVector3,
        /// Increasing result-curve parameter range.
        parameter_range: IncreasingParameterInterval,
    },
}

impl B5ExtrusionDirectrix {
    pub(super) fn object_id(&self) -> u32 {
        match self {
            Self::SurfaceCurve { object_id, .. } | Self::Offset { object_id, .. } => *object_id,
        }
    }

    fn parameter_range(&self) -> IncreasingParameterInterval {
        match self {
            Self::SurfaceCurve {
                parameter_range, ..
            }
            | Self::Offset {
                parameter_range, ..
            } => *parameter_range,
        }
    }

    /// The curve on one support that this construction starts from.
    fn source(&self) -> &Self {
        match self {
            Self::SurfaceCurve { .. } => self,
            Self::Offset { source, .. } => source.source(),
        }
    }

    pub(super) fn support(&self) -> &(u32, u32, [FiniteReal; 2]) {
        match self {
            Self::SurfaceCurve { support, .. } => support,
            Self::Offset { source, .. } => source.support(),
        }
    }
}

/// A two-support fillet or chamfer construction with an explicit result carrier.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::families) struct B5SupportedSurface {
    /// This construction's result surface id.
    pub(super) object_id: u32,
    /// Explicit carrier for the result geometry and chart.
    pub(super) carrier_surface: u32,
    /// Ordered construction support surfaces.
    pub(super) support_surfaces: [u32; 2],
    /// Ordered pcurves, one bound to each support surface.
    pub(super) support_pcurves: [u32; 2],
    /// Class-specific native controls and scalar parameters.
    pub(super) parameters: B5SupportedSurfaceParameters,
}

/// Native parameter layouts of a support-bound surface construction.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum B5SupportedSurfaceParameters {
    /// Class `37`: constant-radius fillet controls and construction radius.
    Radius {
        /// Result selector, sentinel, two support sides, bound order, and closure.
        controls: [u8; 6],
        /// Positive radius of the support-bound construction.
        construction_radius: PositiveLength,
    },
    /// Class `3b`: two-support chamfer controls and definition.
    Chamfer(ChamferParameters),
}

/// One class-`06` incidence lane connecting curves to parameters at a vertex.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::families) struct B5ParameterIncidence {
    /// This record's stream object id.
    pub(super) object_id: u32,
    /// Curve, local parameter, and arc number in serialized order.
    pub(in crate::families) lanes: Vec<B5IncidenceLane>,
}

/// One curve station of a class-`06` incidence record.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::families) struct B5IncidenceLane {
    /// Referenced curve or pcurve object id.
    pub(super) curve: u32,
    /// Finite native parameter on that curve.
    pub(super) parameter: FiniteReal,
    /// Compact arc number; together with the local parameter, a `CATCrvParam`.
    pub(super) control: u32,
}

/// One complete class-`5e` physical-edge reference production.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::families) struct B5Edge {
    /// This record's stream object id.
    object_id: u32,
    /// Referenced curve-support wrapper.
    support: u32,
    /// Ordered start/end class-`5d` vertex identities.
    vertices: [u32; 2],
    /// Ordered start/end class-`06` parameter-incidence identities.
    parameter_incidences: [u32; 2],
    /// Exact admitted terminal control.
    pub(in crate::families) terminal_control: B5EdgeTerminalControl,
}

/// One complete class-`5d` vertex-to-incidence reference production.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::families) struct B5VertexIncidenceLink {
    /// This record's stream object id.
    object_id: u32,
    /// Referenced counted class-`05` incidence roster.
    incidence: u32,
    /// Exact admitted terminal control.
    pub(in crate::families) terminal_control: B5VertexIncidenceControl,
}

/// A resolved `b5 03 18`, `b5 03 19`, or `b5 03 21` pcurve node, represented as a 2D
/// B-spline curve in a surface's
/// parameter space ([spec §6.6](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/catia.md#66-object-stream-topology-b5-03)).
#[derive(Debug, Clone, PartialEq)]
pub(in crate::families) struct B5Pcurve {
    /// This record's stream `object_id`.
    pub(super) object_id: u32,
    /// `object_id` of the owning surface, taken directly from the pcurve's
    /// `catia_support_ref` ([spec §6.6](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/catia.md#66-object-stream-topology-b5-03)).
    pub(super) surface: u32,
    /// B-spline degree.
    pub(super) degree: u32,
    /// Distinct knot values, strictly increasing.
    pub(super) distinct_knots: Vec<FiniteReal>,
    /// Per-knot multiplicities, index-aligned with `distinct_knots`.
    pub(super) multiplicities: Vec<u32>,
    /// `(u, v)` control points in the surface's parameter space.
    pub(super) control_points: Vec<FiniteVector<2>>,
    /// Positive per-pole rational weights. `None` denotes a polynomial
    /// pcurve.
    pub(super) weights: Option<Vec<PositiveReal>>,
    /// Explicit occurrence parameter interval when the pcurve record stores one.
    pub(super) parameter_range: Option<[FiniteReal; 2]>,
    /// Coordinate convention for evaluating the stored knot vector.
    pub(super) parameterization: B5PcurveParameterization,
    /// Positive arc-local parameter that ends the active range of a class-`21`
    /// pcurve.
    pub(in crate::families) class_21_suffix_scalar: Option<PositiveReal>,
    /// The curve's two clamped-end poles lifted through `surface` into
    /// world-frame 3D points, or `None` before [`parse`] resolves them or
    /// when the lift fails (unresolved surface, degenerate revolution
    /// scale, or NURBS evaluation failure).
    pub(super) lifted_endpoints: Option<[FinitePoint3; 2]>,
}

impl B5Pcurve {
    /// The knots that the stored parameters of this curve count from.
    fn lane(&self) -> Option<KnotLane> {
        match self.parameterization {
            B5PcurveParameterization::Native => None,
            B5PcurveParameterization::Arcs { origin } => Some(KnotLane {
                knots: self.distinct_knots.iter().map(|knot| knot.get()).collect(),
                first_active: origin,
            }),
        }
    }
}

/// Parameter coordinates used by one B5 pcurve record.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum B5PcurveParameterization {
    /// The stored parameter is the curve parameter.
    Native,
    /// The stored parameter is local to a numbered arc between two knots.
    Arcs {
        /// Index of the distinct knot that starts arc 1.
        origin: usize,
    },
}

impl B5PcurveParameterization {
    /// Return the curve parameter of a stored arc number and local parameter.
    fn parameter(self, knots: &[FiniteReal], arc: u32, local: FiniteReal) -> Option<FiniteReal> {
        match self {
            Self::Native => Some(local),
            Self::Arcs { origin } => {
                let start = knots.get(arc_start(origin, arc)?)?;
                FiniteReal::new(start.get() + local.get())
            }
        }
    }
}

/// Exact great-circle fields carried by a class-`1d` sphere pcurve.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct B5SphereGreatCirclePcurve {
    /// Increasing length-valued U bounds of the curve in the sphere chart.
    pub(super) u_bounds: IncreasingParameterInterval,
    /// Length-valued V bounds of the curve in the sphere chart.
    pub(super) v_bounds: [FiniteReal; 2],
    /// Length-valued shift contributing to the great-circle plane phase.
    pub(super) chart_shift: FiniteReal,
    /// Positive length scale converting the sphere chart's angular
    /// coordinates.
    pub(super) chart_scale: PositiveReal,
    /// Signed slope in `tan(latitude) = slope * cos(azimuth - phase)`.
    pub(super) slope: FiniteReal,
    /// Stored phase term. The geometric phase is `chart_shift / chart_scale + phase`.
    pub(super) phase: FiniteReal,
    /// Intrinsic parameter direction and interval when the curve is
    /// equator-reflected (`U = chart_shift + direction * t`); `None` selects
    /// the principal branch where the station is `U`.
    pub(super) reflected: Option<(FiniteReal, IncreasingParameterInterval)>,
}

/// An identity- and support-resolved pcurve whose native chart equation is
/// opaque or only partly assigned.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::families) struct B5OpaquePcurve {
    /// This record's stream `object_id`.
    pub(super) object_id: u32,
    /// Owning surface object id.
    pub(super) surface: u32,
    /// Native pcurve class.
    pub(super) class: u8,
    /// Exact source payload.
    pub(super) payload: Vec<u8>,
    /// Exact great-circle carrier fields when this is a validated class-`1d`
    /// sphere pcurve.
    pub(super) sphere_great_circle: Option<B5SphereGreatCirclePcurve>,
}

/// One length-framed `b5 03` record as found by the stream walk ([spec §6](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/catia.md#6-object-stream-record-framing-a5-03-a8-03-b5-03)).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::families) struct B5Record {
    /// Byte offset of the `b5 03` marker in the source stream.
    pub(in crate::families) offset: usize,
    /// Record family byte (`0xb5` or `0xa8`).
    pub(in crate::families) family: u8,
    /// Third header byte: the record's type/class code (`0x5f` face,
    /// `0x62` loop, `0x21` pcurve, `0x27`/`0x28`/`0x2d` surface, `0x5e`
    /// edge, `0x18` line pcurve, `0x0e`/`0x0f` profile, ...).
    pub(in crate::families) class: u8,
    /// Dense creation-order `object_id` stored inline at `+4` ([spec §6.5](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/catia.md#65-a8-03-common-object-stream-freeform-class)).
    pub(in crate::families) object_id: u32,
    /// Raw record payload after the 8-byte header.
    pub(in crate::families) payload: Vec<u8>,
}

#[derive(Clone, Copy)]
pub(in crate::families) struct ObjectFrame {
    pub(in crate::families) start: usize,
    pub(in crate::families) end: usize,
    family: u8,
    pub(in crate::families) class: u8,
    pub(in crate::families) object_id: u32,
}

type DependencyCandidates = HashMap<u32, Option<ObjectFrame>>;

/// A resolved `b5 03 5f` face node ([spec §6.6](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/catia.md#66-object-stream-topology-b5-03)).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::families) struct B5Face {
    /// This record's stream `object_id`.
    pub(in crate::families) object_id: u32,
    /// `object_id` of the face's surface, taken from the first reference
    /// token.
    pub(super) surface: u32,
    /// `object_id`s of the face's `b5 03 62` loop nodes, in reference
    /// order.
    pub(super) loops: Vec<u32>,
    /// Exact terminal control of the counted face production. Uncounted face
    /// framing has no terminal control.
    pub(in crate::families) terminal_control: Option<B5FramingControl>,
}

/// Count the face incidences for each object-stream loop.
pub(super) fn face_loop_owner_counts(faces: &[B5Face]) -> HashMap<u32, usize> {
    let mut owners = HashMap::new();
    for face in faces {
        for &loop_id in &face.loops {
            if let Some(count) = owners.get_mut(&loop_id) {
                *count += 1;
            } else {
                owners.insert(loop_id, 1);
            }
        }
    }
    owners
}

/// One structurally complete class-`5f` face reference production.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::families) struct B5FaceRecord {
    /// This record's stream object id.
    pub(in crate::families) object_id: u32,
    /// Ordered native references.
    pub(in crate::families) references: Vec<u32>,
    /// Exact counted-production terminal control. Uncounted framing has no
    /// terminal control.
    pub(in crate::families) terminal_control: Option<B5FramingControl>,
}

/// A resolved `b5 03 62` loop node: payload `<0x80 + n_refs>
/// (pcurve_ref edge_ref)* surface_ref` ([spec §6.6](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/catia.md#66-object-stream-topology-b5-03)).
#[derive(Debug, Clone, PartialEq)]
pub(in crate::families) struct B5Loop {
    /// This record's stream `object_id`.
    pub(super) object_id: u32,
    /// Pcurve/edge occurrences in serialized order, each with its native
    /// control triple.
    pub(super) members: Vec<B5LoopMember>,
    /// Source-native framing and optional numeric extension.
    pub(in crate::families) metadata: B5LoopMetadata,
    /// `object_id` of the loop's surface (the trailing reference token).
    pub(super) surface: u32,
}

/// One pcurve/edge occurrence of a class-`62` loop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct B5LoopMember {
    /// `object_id` of the member pcurve (or `0x18` line).
    pub(super) pcurve: u32,
    /// `object_id` of the member `b5 03 5e` edge.
    pub(super) edge: u32,
    /// Edge occurrence, pcurve-to-edge parameter orientation, and pcurve
    /// occurrence signs, in source order. The middle sign compares composite
    /// stations by arc first, then local parameter within the same arc.
    pub(super) controls: [i16; 3],
}

/// Complete metadata following a class-`62` loop's reference lanes.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::families) struct B5LoopMetadata {
    /// Primary and secondary loop framing controls.
    pub(in crate::families) framing_controls: [B5FramingControl; 2],
    /// Optional fixed-width numeric extension.
    pub(in crate::families) extension: Option<B5LoopMetadataExtension>,
}

/// Optional fixed-width numeric extension of a class-`62` loop.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::families) struct B5LoopMetadataExtension {
    /// Local rectangle coordinates U0, V0, U1, V1. The paired patch IDs
    /// occupy controls 1 through 4; coordinates order within each patch.
    scalars: [FiniteReal; 4],
    /// Canonical compact lead, U0/V0/U1/V1 patch IDs, and compact zero.
    controls: [u8; 6],
    /// Conservative Cartesian rectangle-image box, as X/Y/Z low/high pairs.
    floats: [f32; 6],
}

impl B5Loop {
    pub(super) fn edge_senses(&self) -> Vec<bool> {
        self.members
            .iter()
            .map(|member| member.controls[0] == -1)
            .collect::<Vec<_>>()
    }

    pub(super) fn pcurve_senses(&self) -> Vec<bool> {
        self.members
            .iter()
            .map(|member| member.controls[2] == -1)
            .collect::<Vec<_>>()
    }
}

/// Resolve the dominant object-stream topology graph through inline object ids.
pub(crate) fn parse(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<B5Graph>, CodecError> {
    let mut graphs = topology_runs(ctx, bytes, refusal)?
        .into_iter()
        .map(|(_, graph)| graph);
    let Some(graph) = graphs.next() else {
        return Ok(None);
    };
    Ok(graphs.next().is_none().then_some(graph))
}

/// Resolve each contiguous object-stream run independently.
fn topology_runs(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Vec<(Range<usize>, B5Graph)>, CodecError> {
    let mut populations = StreamPopulations::new(bytes);
    let root_runs = topology_root_run_ranges_from_runs(bytes, &populations.runs);
    let candidates = if root_runs.is_empty() {
        populations.runs.clone()
    } else {
        root_runs
    };
    let mut graphs = Vec::new();
    for range in candidates {
        let population = populations.population(range.clone());
        if let Some(graph) = parse_flat(ctx, &population, refusal)? {
            graphs.push((range, graph));
        }
    }
    refusal.push_b5_population_bounded(populations.bounded_runs);
    Ok(graphs)
}

fn parse_flat(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<B5Graph>, CodecError> {
    let frames = collect_object_stream_frames(bytes);
    let records = records_from_frames(bytes, &frames, None);
    let scope = B5GraphScope::Topology;
    parse_from_records(ctx, bytes, &records, &frames, scope, None, refusal)
}

/// The topology graph of `frames` without its vertices.
pub(in crate::families) fn topology_carriers_from_frames(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    frames: &[ObjectFrame],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<B5Graph>, CodecError> {
    let records = records_from_frames(bytes, frames, None);
    let scope = B5GraphScope::TopologyCarriers;
    parse_from_records(ctx, bytes, &records, frames, scope, None, refusal)
}

pub(in crate::families) fn parse_from_records(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &[B5Record],
    frames: &[ObjectFrame],
    scope: B5GraphScope,
    budget: Option<&WorkBudget>,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<B5Graph>, CodecError> {
    let mut by_id = HashMap::with_capacity(records.len());

    for record in records {
        by_id.insert(record.object_id, record);
    }
    if records.is_empty() || by_id.len() != records.len() {
        return Ok(None);
    }
    let class21_candidates = spline_pcurve::a8_pcurves(bytes, frames);
    let object_stream_pcurve_jets = crate::families::a5a8::records::object_stream_pcurves(bytes);
    let mut object_stream_pcurve_candidates = Vec::new();
    for jet in &object_stream_pcurve_jets {
        if let Some(candidate) = object_stream_pcurve_candidate(ctx, jet)? {
            object_stream_pcurve_candidates.push(candidate);
        }
    }
    parse_from_records_with_class21(
        ctx,
        bytes,
        (records, frames),
        scope,
        budget,
        refusal,
        PreparedB5Graph {
            class21_candidates,
            object_stream_pcurve_candidates,
            by_id: &by_id,
        },
    )
}

struct PreparedB5Graph<'a, 'b> {
    class21_candidates: Vec<B5Pcurve>,
    object_stream_pcurve_candidates: Vec<B5Pcurve>,
    by_id: &'a HashMap<u32, &'b B5Record>,
}

fn parse_from_records_with_class21(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    (records, frames): (&[B5Record], &[ObjectFrame]),
    scope: B5GraphScope,
    budget: Option<&WorkBudget>,
    refusal: &mut crate::nurbs::LaneRefusals,
    prepared: PreparedB5Graph<'_, '_>,
) -> Result<Option<B5Graph>, CodecError> {
    let PreparedB5Graph {
        class21_candidates,
        object_stream_pcurve_candidates: object_stream_candidates,
        by_id,
    } = prepared;
    let mut object_stream_pcurve_candidates = BTreeMap::new();
    let mut conflicting_object_stream_pcurves = HashSet::new();
    for candidate in object_stream_candidates {
        merge_pcurve_candidate(
            &mut object_stream_pcurve_candidates,
            &mut conflicting_object_stream_pcurves,
            candidate,
        );
    }
    for candidate in class21_candidates {
        merge_pcurve_candidate(
            &mut object_stream_pcurve_candidates,
            &mut conflicting_object_stream_pcurves,
            candidate,
        );
    }
    let mut a8_pcurve_supports = HashMap::new();
    for (&object_id, pcurve) in &object_stream_pcurve_candidates {
        a8_pcurve_supports.insert(object_id, pcurve.surface);
    }
    let mut a8_headers = BTreeMap::new();
    for frame in frames {
        if let Some(header) = crate::families::a5a8::records::a8_surface_header_from_object_frame(
            bytes,
            frame.start,
            frame.end,
            frame.object_id,
        ) {
            a8_headers.insert(header.object_id, header);
        }
    }
    let mut surfaces = BTreeMap::new();
    for record in records {
        if let Some(surface) = surface_node(record, a8_headers.get(&record.object_id)) {
            surfaces.insert(record.object_id, surface);
        }
    }
    for record in records {
        if let Some(surface) = ruled_surface(record, |guide| by_id.get(&guide).copied()) {
            surfaces.insert(record.object_id, surface);
        }
    }
    for construction in records.iter().filter_map(parse_supported_surface) {
        let carrier = construction.carrier_surface;
        if let Some(surface) = by_id.get(&carrier).copied().and_then(guide_surface) {
            surfaces.insert(carrier, surface);
        }
    }
    let mut conflicting_surfaces = HashSet::new();
    for surface_id in topology_surface_references(records) {
        if surfaces.contains_key(&surface_id) {
            continue;
        }
        let Some(record) = by_id
            .get(&surface_id)
            .filter(|record| record.family == 0xb5 && is_opaque_surface_class(record.class))
        else {
            continue;
        };
        let payload = record.payload.clone();
        surfaces.insert(
            surface_id,
            B5Surface::Unknown {
                family: record.family,
                class: record.class,
                payload,
            },
        );
    }

    for frame in frames {
        let Some(surface) = crate::families::a5a8::records::a8_surface_from_object_frame(
            bytes,
            frame.start,
            frame.end,
            frame.object_id,
            refusal,
        )?
        else {
            continue;
        };
        if let Some(object_id) = surface.object_id() {
            merge_surface_candidate(
                &mut surfaces,
                &mut conflicting_surfaces,
                object_id,
                B5Surface::Nurbs(surface.geometry),
            );
        }
    }
    for jet in crate::families::a5a8::records::a8_freeform_curves(bytes) {
        if let Some(definition) = crate::families::a5a8::records::rolling_ball_jet_definition(&jet)
        {
            jet.charge_assumptions(refusal);
            merge_surface_candidate(
                &mut surfaces,
                &mut conflicting_surfaces,
                jet.object_id,
                B5Surface::RollingBall {
                    carrier_object_id: jet.object_id,
                    definition: Box::new(definition),
                },
            );
        }
    }
    let mut extrusion_surfaces = BTreeMap::new();
    let mut revolution_profiles = BTreeMap::new();
    let object_stream_pcurves = object_stream_curve_sides(&object_stream_pcurve_candidates);
    if records
        .iter()
        .any(|record| record.family == 0xb5 && matches!(record.class, 0x2c | 0x2d))
    {
        if budget.is_some_and(|budget| !budget.charge_by(records.len())) {
            return Ok(None);
        }
        for record in records {
            if let Some(extrusion) =
                parse_extrusion_surface(ctx, record, by_id, &object_stream_pcurves)?
            {
                extrusion_surfaces.insert(record.object_id, extrusion);
            }
        }
        for surface in surfaces.values_mut() {
            let B5Surface::Revolution {
                profile_curve,
                profile_range,
                ..
            } = surface
            else {
                continue;
            };
            let Some(directrix) =
                parse_swept_curve(ctx, *profile_curve, by_id, &object_stream_pcurves)?
            else {
                continue;
            };
            let Some(limits) = directrix_limits(
                &directrix,
                [1, 1],
                profile_range.endpoints(),
                by_id,
                &object_stream_pcurves,
            ) else {
                continue;
            };
            *profile_range = limits;
            revolution_profiles.insert(*profile_curve, directrix);
        }
    }
    let mut placed_profiles = BTreeMap::new();
    let mut placed_surfaces = BTreeSet::new();
    if records
        .iter()
        .any(|record| record.family == 0xb5 && record.class == 0x3d)
    {
        loop {
            if budget.is_some_and(|budget| !budget.charge_by(records.len())) {
                return Ok(None);
            }
            let mut changed = false;
            for record in records {
                if placed_surfaces.contains(&record.object_id) {
                    continue;
                }
                let Some(placement) = SurfacePlacement::parse(record) else {
                    continue;
                };
                let Some(source) = surfaces.get(&placement.source) else {
                    continue;
                };
                let profile = match source {
                    B5Surface::Revolution { profile_curve, .. } => {
                        let Some(profile) = placed_profiles
                            .get(&placement.source)
                            .cloned()
                            .or_else(|| {
                                by_id.get(profile_curve).and_then(|record| {
                                    swept_profile(record, by_id, &object_stream_pcurves)
                                })
                            })
                            .and_then(|profile| placement.profile(&profile))
                        else {
                            continue;
                        };
                        Some(profile)
                    }
                    _ => None,
                };
                let Some(surface) = placement.surface(source, record.object_id) else {
                    continue;
                };
                if let Some(profile) = profile {
                    placed_profiles.insert(record.object_id, profile);
                }
                surfaces.insert(record.object_id, surface);
                placed_surfaces.insert(record.object_id);
                changed = true;
            }
            if !changed {
                break;
            }
        }
    }

    let directrix_pcurves = extrusion_surfaces
        .values()
        .map(|extrusion| &extrusion.directrix)
        .chain(revolution_profiles.values())
        .map(|directrix| directrix.support().1)
        .collect::<HashSet<_>>();
    let mut offset_surfaces = BTreeMap::new();
    let mut supported_surfaces = BTreeMap::new();
    let mut offset_supports = HashMap::new();
    let has_surface_fixpoint_candidates = records.iter().any(|record| {
        record.family == 0xb5 && matches!(record.class, 0x2e | 0x30 | 0x37 | 0x38 | 0x3b)
    });
    if has_surface_fixpoint_candidates {
        loop {
            if budget.is_some_and(|budget| !budget.charge_by(records.len())) {
                return Ok(None);
            }
            let mut changed =
                resolve_surface_aliases(records, by_id, &mut surfaces, &mut conflicting_surfaces)?;
            for record in records {
                let Some(offset) = parse_offset_surface_cached(
                    record,
                    &surfaces,
                    &extrusion_surfaces,
                    by_id,
                    &mut offset_supports,
                ) else {
                    continue;
                };
                let carrier = if let Some(carrier) = surfaces.get(&offset.carrier_surface) {
                    copy_surface(carrier)?
                } else {
                    let Some(record) = by_id.get(&offset.carrier_surface) else {
                        continue;
                    };
                    B5Surface::Unknown {
                        family: record.family,
                        class: record.class,
                        payload: record.payload.clone(),
                    }
                };
                let surface_changed = surfaces.get(&record.object_id) != Some(&carrier);
                if !merge_surface_candidate(
                    &mut surfaces,
                    &mut conflicting_surfaces,
                    offset.carrier_surface,
                    copy_surface(&carrier)?,
                ) || !merge_surface_candidate(
                    &mut surfaces,
                    &mut conflicting_surfaces,
                    record.object_id,
                    carrier,
                ) {
                    continue;
                }
                let metadata_changed = offset_surfaces.get(&record.object_id) != Some(&offset);
                offset_surfaces.insert(record.object_id, offset);
                changed |= surface_changed || metadata_changed;
            }
            for record in records {
                let Some(construction) = parse_supported_surface(record) else {
                    continue;
                };
                let Some(carrier) = surfaces.get(&construction.carrier_surface) else {
                    continue;
                };
                if !supported_surface_parameters_match_carrier(&construction.parameters, carrier) {
                    continue;
                }
                let carrier = copy_surface(carrier)?;
                let surface_changed = surfaces.get(&record.object_id) != Some(&carrier);
                if merge_surface_candidate(
                    &mut surfaces,
                    &mut conflicting_surfaces,
                    record.object_id,
                    carrier,
                ) && supported_surface_pcurves_match(&construction, by_id, &a8_pcurve_supports)
                    && construction
                        .support_surfaces
                        .iter()
                        .all(|surface| surfaces.contains_key(surface))
                {
                    let metadata_changed =
                        supported_surfaces.get(&record.object_id) != Some(&construction);
                    supported_surfaces.insert(record.object_id, construction);
                    changed |= surface_changed || metadata_changed;
                }
            }
            changed |=
                resolve_surface_aliases(records, by_id, &mut surfaces, &mut conflicting_surfaces)?;
            if !changed {
                break;
            }
        }
    }
    offset_surfaces.retain(|object_id, offset| {
        surfaces.get(object_id) == surfaces.get(&offset.carrier_surface)
    });
    supported_surfaces.retain(|object_id, construction| {
        surfaces.get(object_id) == surfaces.get(&construction.carrier_surface)
    });
    let mut profiles = placed_profiles;
    for record in records {
        if let Some(profile) = swept_profile(record, by_id, &object_stream_pcurves) {
            profiles.insert(record.object_id, profile);
        }
    }
    let mut parameter_incidences = BTreeMap::new();
    for record in records {
        if let Some(incidence) = parameter_incidence(record) {
            parameter_incidences.insert(record.object_id, incidence);
        }
    }
    let mut pcurves = BTreeMap::new();
    let mut conflicting_pcurves = HashSet::new();
    for record in records.iter().filter(|record| record.class == 0x21) {
        if let Some(pcurve) = record_pcurve(record, &[]) {
            pcurves.insert(record.object_id, pcurve);
        }
    }
    let parsed_loops = records
        .iter()
        .filter(|record| record.class == 0x62)
        .filter_map(parse_loop_record)
        .collect::<Vec<_>>();
    let loop_pcurves = parsed_loops
        .iter()
        .flat_map(|parsed| &parsed.members)
        .map(|member| member.pcurve)
        .collect::<HashSet<_>>();
    let mut edges = BTreeMap::new();
    for record in records.iter().filter(|record| record.class == 0x5e) {
        if let Some(edge) = parse_edge(record) {
            edges.insert(record.object_id, edge);
        }
    }
    let wrapper_pcurves = curve_wrapper::referenced_pcurves(&edges, by_id);
    for candidate in object_stream_pcurve_candidates.into_values() {
        if !directrix_pcurves.contains(&candidate.object_id)
            && !loop_pcurves.contains(&candidate.object_id)
            && !wrapper_pcurves.contains(&candidate.object_id)
            && by_id
                .get(&candidate.object_id)
                .is_none_or(|record| record.class != 0x20)
        {
            continue;
        }
        merge_pcurve_candidate(&mut pcurves, &mut conflicting_pcurves, candidate);
    }
    curve_wrapper::complete_incidences(&edges, by_id, &pcurves, &mut parameter_incidences);
    let stations = pcurve_stations(&parameter_incidences, by_id);
    for record in records
        .iter()
        .filter(|record| matches!(record.class, 0x18..=0x1a))
    {
        let stations = stations
            .get(&record.object_id)
            .map_or(&[][..], Vec::as_slice);
        if let Some(pcurve) = record_pcurve(record, stations) {
            merge_pcurve_candidate(&mut pcurves, &mut conflicting_pcurves, pcurve);
        }
    }
    let mut circle_candidates = BTreeMap::<u32, Vec<B5Pcurve>>::new();
    for pcurve in circle_pcurves_from_frames(bytes, frames, &stations) {
        if surfaces.contains_key(&pcurve.surface) {
            circle_candidates
                .entry(pcurve.object_id)
                .or_default()
                .push(pcurve);
        }
    }
    for (object_id, candidates) in circle_candidates {
        let mut distinct = candidates.into_iter();
        let Some(candidate) = distinct.next() else {
            continue;
        };
        if distinct.all(|other| other == candidate) {
            merge_pcurve_candidate(&mut pcurves, &mut conflicting_pcurves, candidate);
        } else {
            pcurves.remove(&object_id);
            conflicting_pcurves.insert(object_id);
        }
    }
    let mut opaque_pcurves = BTreeMap::new();
    for record in records {
        if let Some(pcurve) = parse_opaque_pcurve(record) {
            opaque_pcurves.insert(record.object_id, pcurve);
        }
    }
    for pcurve in opaque_pcurves.values_mut() {
        let Some(record) = by_id.get(&pcurve.object_id) else {
            continue;
        };
        pcurve.sphere_great_circle = surfaces
            .get(&pcurve.surface)
            .and_then(|surface| parse_sphere_great_circle_pcurve(record, surface));
    }
    let mut edge_parameter_incidences = BTreeMap::new();
    for (&object_id, edge) in &edges {
        if edge
            .parameter_incidences
            .iter()
            .all(|parameter| parameter_incidences.contains_key(parameter))
        {
            edge_parameter_incidences.insert(object_id, edge.parameter_incidences);
        }
    }
    let implicit_pcurves =
        implicit_pcurve_bindings(records, by_id, &pcurves, &opaque_pcurves, &surfaces);
    for pcurve in pcurves.values_mut() {
        pcurve.lifted_endpoints = if let (Some(surface), Some(first), Some(last)) = (
            surfaces.get(&pcurve.surface),
            pcurve.control_points.first(),
            pcurve.control_points.last(),
        ) {
            lift_pcurve_endpoints(ctx, surface, &profiles, [first.get(), last.get()])?
        } else {
            None
        };
    }
    let mut surface_aliases = BTreeMap::new();
    for record in records
        .iter()
        .filter(|record| surfaces.contains_key(&record.object_id))
    {
        if let Some(target) = surface_alias_target(record) {
            surface_aliases.insert(record.object_id, target);
        }
    }
    let mut canonical_aliases = HashMap::new();
    let extrusions = surfaces
        .keys()
        .filter_map(|&surface| {
            let construction =
                canonical_surface_id_cached(&surface_aliases, surface, &mut canonical_aliases)?;
            Some((surface, extrusion_surfaces.get(&construction)?))
        })
        .collect::<BTreeMap<_, _>>();
    let rolling_ball_widths = surfaces
        .keys()
        .filter_map(|&surface| {
            let canonical =
                canonical_surface_id_cached(&surface_aliases, surface, &mut canonical_aliases);
            let width = rolling_ball_width(&surfaces, &supported_surfaces, surface, canonical)?;
            Some((surface, width))
        })
        .collect::<BTreeMap<_, _>>();
    let geometry = B5PcurveContext {
        pcurves: &pcurves,
        opaque_pcurves: &opaque_pcurves,
        surfaces: &surfaces,
        profiles: &profiles,
        extrusions: &extrusions,
        rolling_ball_widths: &rolling_ball_widths,
        edge_parameter_incidences: &edge_parameter_incidences,
        parameter_incidences: &parameter_incidences,
    };
    let source_face_count = records.iter().filter(|record| record.class == 0x5f).count();
    let mut loops = BTreeMap::new();
    for parsed in &parsed_loops {
        let Some(loop_) = parse_loop(
            parsed,
            by_id,
            &pcurves,
            &opaque_pcurves,
            &implicit_pcurves,
            &surfaces,
        ) else {
            continue;
        };
        loops.insert(parsed.object_id, loop_);
    }
    for loop_ in loops.values_mut() {
        settle_occurrence_senses(
            loop_,
            &edges,
            &pcurves,
            &edge_parameter_incidences,
            &parameter_incidences,
        );
    }
    let mut face_records = BTreeMap::new();
    for record in records.iter().filter(|record| record.class == 0x5f) {
        if let Some(face) = parse_face_record(record) {
            face_records.insert(record.object_id, face);
        }
    }
    let mut faces = Vec::new();
    for record in records
        .iter()
        .filter_map(|record| face_records.get(&record.object_id))
    {
        if let Some(face) = parse_face(
            record,
            &loops,
            &surfaces,
            &mut canonical_aliases,
            &surface_aliases,
        ) {
            faces.push(face);
        }
    }
    if scope != B5GraphScope::Carriers && (faces.is_empty() || loops.is_empty()) {
        return Ok(None);
    }
    let mut vertex_incidence_links = BTreeMap::new();
    for record in records.iter().filter(|record| record.class == 0x5d) {
        if let Some(link) = parse_vertex_incidence_link(record) {
            vertex_incidence_links.insert(record.object_id, link);
        }
    }
    let mut bound = BoundVertices::default();
    if scope == B5GraphScope::Topology {
        bound = bind_vertices(
            ctx,
            bytes,
            &loops,
            &edges,
            &vertex_incidence_links,
            by_id,
            &geometry,
        )?;
    }
    let BoundVertices {
        points: vertex_points,
        edges: edge_vertices,
        vertices: logical_vertices,
        tolerances: vertex_residuals,
        gaps: vertex_gaps,
    } = bound;
    let mut referenced_loops = HashSet::new();
    for face in &faces {
        for &loop_id in &face.loops {
            referenced_loops.insert(loop_id);
        }
    }
    loops.retain(|loop_id, _| referenced_loops.contains(loop_id));
    let Some(vertices) = B5Vertices::try_new(vertex_points, logical_vertices, edge_vertices).ok()
    else {
        return Ok(None);
    };
    let mut graph = B5Graph {
        complete: false,
        faces,
        face_records,
        loops,
        pcurves,
        opaque_pcurves,
        implicit_pcurves,
        surfaces,
        surface_aliases,
        placed_surfaces,
        offset_surfaces,
        extrusion_surfaces,
        revolution_profiles,
        supported_surfaces,
        parameter_incidences,
        edges,
        chart_senses: shell_orientation::chart_senses(bytes, frames),
        vertex_incidence_links,
        vertices,
        edge_parameter_incidences,
        vertex_residuals,
        vertex_gaps,
        profiles,
    };
    graph.complete = graph.faces.len() == source_face_count && graph.closes();
    Ok(Some(graph))
}

/// Increasing vertex parameters of each line, circle, and ellipse pcurve record.
fn pcurve_stations(
    incidences: &BTreeMap<u32, B5ParameterIncidence>,
    by_id: &HashMap<u32, &B5Record>,
) -> HashMap<u32, Vec<FiniteReal>> {
    let mut stations = HashMap::<u32, Vec<FiniteReal>>::new();
    for lane in incidences.values().flat_map(|incidence| &incidence.lanes) {
        if by_id
            .get(&lane.curve)
            .is_some_and(|record| matches!(record.class, 0x18..=0x1a))
        {
            stations.entry(lane.curve).or_default().push(lane.parameter);
        }
    }
    for parameters in stations.values_mut() {
        parameters.sort_by(|left, right| left.get().total_cmp(&right.get()));
    }
    stations
}

fn merge_pcurve_candidate(
    pcurves: &mut BTreeMap<u32, B5Pcurve>,
    conflicts: &mut HashSet<u32>,
    candidate: B5Pcurve,
) {
    let object_id = candidate.object_id;
    if conflicts.contains(&object_id) {
        return;
    }
    match pcurves.get(&object_id) {
        None => {
            pcurves.insert(object_id, candidate);
        }
        Some(existing) if existing == &candidate => {}
        Some(_) => {
            pcurves.remove(&object_id);
            conflicts.insert(object_id);
        }
    }
}

fn merge_surface_candidate(
    surfaces: &mut BTreeMap<u32, B5Surface>,
    conflicts: &mut HashSet<u32>,
    object_id: u32,
    candidate: B5Surface,
) -> bool {
    if conflicts.contains(&object_id) {
        return false;
    }
    match surfaces.get(&object_id) {
        None => {
            surfaces.insert(object_id, candidate);
        }
        Some(existing) if unresolved_surface_candidate(existing) => {
            surfaces.insert(object_id, candidate);
        }
        Some(existing) if unresolved_surface_candidate(&candidate) || existing == &candidate => {}
        Some(_) => {
            surfaces.remove(&object_id);
            conflicts.insert(object_id);
            return false;
        }
    }
    true
}

fn unresolved_surface_candidate(surface: &B5Surface) -> bool {
    matches!(
        surface,
        B5Surface::Unknown { .. } | B5Surface::UnresolvedNurbs { .. }
    )
}

fn copy_surface(surface: &B5Surface) -> Result<B5Surface, CodecError> {
    Ok(match surface {
        B5Surface::UnresolvedNurbs { header, payload } => B5Surface::UnresolvedNurbs {
            header: header.clone(),
            payload: payload.clone(),
        },
        B5Surface::Unknown {
            family,
            class,
            payload,
        } => B5Surface::Unknown {
            family: *family,
            class: *class,
            payload: payload.clone(),
        },
        B5Surface::Nurbs(nurbs) => B5Surface::Nurbs(nurbs.clone()),
        B5Surface::RollingBall {
            carrier_object_id,
            definition,
        } => {
            let ProceduralSurfaceDefinition::RollingBallJet(jet) = definition.as_ref() else {
                return Ok(surface.clone());
            };
            let stations = jet.stations().to_vec();
            let jet = cadmpeg_ir::geometry::blends::RollingBallJetStations::from_parts(
                jet.degree(),
                stations,
            )
            .map_err(CodecError::malformed)?;

            B5Surface::RollingBall {
                carrier_object_id: *carrier_object_id,
                definition: Box::new(ProceduralSurfaceDefinition::RollingBallJet(jet)),
            }
        }
        other => other.clone(),
    })
}

fn resolve_surface_aliases(
    records: &[B5Record],
    by_id: &HashMap<u32, &B5Record>,
    surfaces: &mut BTreeMap<u32, B5Surface>,
    conflicts: &mut HashSet<u32>,
) -> Result<bool, CodecError> {
    let mut changed = false;
    let mut resolved = HashMap::new();
    for record in records {
        if surface_alias_target(record).is_none() {
            continue;
        }
        let Some(target) = surface_alias_carrier_id(record.object_id, by_id, &mut resolved) else {
            continue;
        };
        let Some(surface) = surfaces
            .get(&target)
            .filter(|surface| !unresolved_surface_candidate(surface))
        else {
            continue;
        };
        if surfaces.get(&record.object_id) == Some(surface) || conflicts.contains(&record.object_id)
        {
            continue;
        }
        let candidate = copy_surface(surface)?;
        if merge_surface_candidate(surfaces, conflicts, record.object_id, candidate) {
            changed = true;
        }
    }
    Ok(changed)
}

/// The non-alias record at the end of the alias chain from `object_id`.
/// `resolved` stores the outcome of every visited record so each record is
/// followed once.
fn surface_alias_carrier_id(
    object_id: u32,
    by_id: &HashMap<u32, &B5Record>,
    resolved: &mut HashMap<u32, Option<u32>>,
) -> Option<u32> {
    follow_chain(object_id, resolved, |id| {
        by_id
            .get(&id)
            .and_then(|record| surface_alias_target(record))
    })
}

#[cfg(test)]
fn surface_alias_carrier(
    object_id: u32,
    by_id: &HashMap<u32, &B5Record>,
    surfaces: &BTreeMap<u32, B5Surface>,
) -> Result<Option<B5Surface>, CodecError> {
    let Some(target) = surface_alias_carrier_id(object_id, by_id, &mut HashMap::new()) else {
        return Ok(None);
    };
    surfaces
        .get(&target)
        .filter(|surface| !unresolved_surface_candidate(surface))
        .map(copy_surface)
        .transpose()
}

fn object_stream_pcurve_candidate(
    ctx: &DecodeContext<'_>,
    jet: &crate::families::a5a8::records::A8Pcurve,
) -> Result<Option<B5Pcurve>, CodecError> {
    let Some((_, control_points)) = jet.bspline() else {
        return Ok(None);
    };
    Ok(Some(B5Pcurve {
        object_id: jet.object_id,
        surface: jet.support_id,
        degree: crate::families::a5a8::records::A8Pcurve::DEGREE,
        distinct_knots: jet.knots(),
        multiplicities: ctx.alloc_filled(
            jet.sites.len(),
            crate::families::a5a8::records::A8Pcurve::DEGREE + 1,
            "catia_B5_object_pcurve_multiplicities",
        )?,
        control_points,
        weights: None,
        parameter_range: Some(jet.range),
        parameterization: B5PcurveParameterization::Arcs { origin: jet.origin },
        class_21_suffix_scalar: None,
        lifted_endpoints: None,
    }))
}

/// Return the ordered pcurve pair owned by each requested native edge's
/// class-`23` curve-support wrapper.
#[must_use]
#[cfg(test)]
fn edge_support_pcurve_references(
    bytes: &[u8],
    edge_ids: &HashSet<u32>,
) -> BTreeMap<u32, [u32; 2]> {
    let frames = object_stream_frames(bytes).collect::<Vec<_>>();
    edge_support_pcurve_references_from_frames(bytes, edge_ids, &frames)
}

pub(in crate::families) fn edge_support_pcurve_references_from_frames(
    bytes: &[u8],
    edge_ids: &HashSet<u32>,
    frames: &[ObjectFrame],
) -> BTreeMap<u32, [u32; 2]> {
    let mut edge_wrappers = HashMap::<u32, Option<u32>>::new();
    let mut wrappers = HashMap::<u32, Option<[u32; 2]>>::new();
    for frame in frames {
        if !((frame.class == 0x5e && edge_ids.contains(&frame.object_id))
            || (frame.family == 0xb5 && frame.class == 0x23))
        {
            continue;
        }
        let Some(payload) = frame_payload(bytes, frame) else {
            continue;
        };
        let record = B5Record {
            offset: frame.start,
            family: frame.family,
            class: frame.class,
            object_id: frame.object_id,
            payload: payload.to_vec(),
        };
        if frame.class == 0x5e && edge_ids.contains(&frame.object_id) {
            let Some(wrapper) = parse_edge(&record).map(|edge| edge.support) else {
                continue;
            };

            edge_wrappers
                .entry(frame.object_id)
                .and_modify(|stored| {
                    if stored.is_some_and(|stored| stored != wrapper) {
                        *stored = None;
                    }
                })
                .or_insert(Some(wrapper));
        } else if frame.family == 0xb5 && frame.class == 0x23 {
            let mut references = record_references(&record);
            let (Some(first), Some(second), None) =
                (references.next(), references.next(), references.next())
            else {
                continue;
            };
            let references = [first, second];

            wrappers
                .entry(frame.object_id)
                .and_modify(|stored| {
                    if stored.is_some_and(|stored| stored != references) {
                        *stored = None;
                    }
                })
                .or_insert(Some(references));
        }
    }
    let mut resolved = BTreeMap::new();
    for (edge, wrapper) in edge_wrappers {
        if let Some(references) = wrapper
            .and_then(|wrapper| wrappers.get(&wrapper))
            .and_then(Option::as_ref)
        {
            resolved.insert(edge, *references);
        }
    }
    resolved
}

pub(in crate::families) fn targeted_surfaces_from_frames(
    bytes: &[u8],
    object_ids: &HashSet<u32>,
    frames: &[ObjectFrame],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<BTreeMap<u32, B5Surface>, CodecError> {
    let mut resolved = HashMap::<u32, Option<B5Surface>>::new();

    for frame in frames {
        let Some(surface) = crate::families::a5a8::records::a8_surface_from_object_frame(
            bytes,
            frame.start,
            frame.end,
            frame.object_id,
            refusal,
        )?
        else {
            continue;
        };
        let Some(object_id) = surface.object_id() else {
            continue;
        };
        merge_targeted_surface(&mut resolved, object_id, B5Surface::Nurbs(surface.geometry));
    }
    let mut headers = HashMap::new();
    for frame in frames {
        if let Some(header) = crate::families::a5a8::records::a8_surface_header_from_object_frame(
            bytes,
            frame.start,
            frame.end,
            frame.object_id,
        ) {
            headers.insert(header.object_id, header);
        }
    }
    let mut records = HashMap::<u32, Option<B5Record>>::new();
    for frame in frames {
        if !is_surface_class(frame.class) && !is_guide_class(frame.family, frame.class) {
            continue;
        }
        let Some(record) = record_from_frame(bytes, frame) else {
            continue;
        };

        records
            .entry(frame.object_id)
            .and_modify(|stored| {
                if stored.as_ref().is_some_and(|stored| {
                    stored.family != record.family
                        || stored.class != record.class
                        || stored.payload != record.payload
                }) {
                    *stored = None;
                }
            })
            .or_insert(Some(record));
    }
    let mut rolling = HashMap::<u32, Option<B5Surface>>::new();
    let jets = crate::families::a5a8::records::a8_freeform_curves(bytes);
    for jet in &jets {
        let Some(definition) = crate::families::a5a8::records::rolling_ball_jet_definition(jet)
        else {
            continue;
        };
        merge_targeted_surface(
            &mut rolling,
            jet.object_id,
            B5Surface::RollingBall {
                carrier_object_id: jet.object_id,
                definition: Box::new(definition),
            },
        );
    }
    let mut surfaces = BTreeMap::new();
    let mut bounded = 0usize;
    for &object_id in object_ids {
        let budget = WorkBudget::new(MAX_TARGETED_SURFACE_RESOLUTION_STEPS);
        let surface =
            resolve_targeted_surface(object_id, &records, &headers, &resolved, &rolling, &budget)?;
        if budget.exhausted() {
            bounded += 1;
        } else if let Some(surface) = surface {
            surfaces.insert(object_id, surface);
        }
    }
    let stated = surfaces
        .values()
        .filter_map(|surface| match surface {
            B5Surface::RollingBall {
                carrier_object_id, ..
            } => Some(*carrier_object_id),
            _ => None,
        })
        .collect::<HashSet<_>>();
    for jet in jets.iter().filter(|jet| stated.contains(&jet.object_id)) {
        jet.charge_assumptions(refusal);
    }
    if bounded > 0 {
        refusal.push_standard_search_bounded(format_args!(
            "The targeted B5 surface resolution reached its bound of \
             {MAX_TARGETED_SURFACE_RESOLUTION_STEPS} steps for {bounded} requested surfaces; \
             those surfaces stay unresolved."
        ));
    }
    Ok(surfaces)
}

/// Resolve the unique length-closed geometry construction frames independently
/// of the dominant topology run.
#[cfg(test)]
fn targeted_geometry_graph(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<Option<B5Graph>, CodecError> {
    let frames = collect_object_stream_frames(bytes);
    targeted_geometry_graph_from_frames(ctx, bytes, &frames, &mut crate::nurbs::LaneRefusals::new())
}

pub(in crate::families) fn targeted_geometry_graph_from_frames(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    frames: &[ObjectFrame],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<B5Graph>, CodecError> {
    let mut candidates = HashMap::<u32, Option<B5Record>>::new();
    for frame in frames {
        if !is_targeted_geometry_class(frame.family, frame.class) {
            continue;
        }
        let Some(record) = record_from_frame(bytes, frame) else {
            continue;
        };

        candidates
            .entry(frame.object_id)
            .and_modify(|stored| {
                if stored.as_ref().is_some_and(|stored| {
                    stored.family != record.family
                        || stored.class != record.class
                        || stored.payload != record.payload
                }) {
                    *stored = None;
                }
            })
            .or_insert(Some(record));
    }
    let mut records = Vec::new();
    for record in candidates.into_values().flatten() {
        records.push(record);
    }
    records.sort_by_key(|left| left.offset);
    let scope = B5GraphScope::Carriers;
    parse_from_records(ctx, bytes, &records, frames, scope, None, refusal)
}

fn is_targeted_geometry_class(family: u8, class: u8) -> bool {
    match family {
        0xb5 => matches!(
            class,
            0x0e | 0x0f
                | 0x14
                | 0x18
                | 0x19
                | 0x1a
                | 0x1d
                | 0x21
                | 0x24
                | 0x27
                | 0x28
                | 0x29
                | 0x2a
                | 0x2b
                | 0x2c
                | 0x2d
                | 0x2e
                | 0x30
                | 0x31
                | 0x37
                | 0x38
                | 0x3b
                | 0x40
        ),
        0xa8 => matches!(class, 0x20 | 0x21 | 0x25 | 0x32 | 0x34 | 0x39),
        _ => false,
    }
}

fn merge_targeted_surface(
    candidates: &mut HashMap<u32, Option<B5Surface>>,
    object_id: u32,
    surface: B5Surface,
) {
    candidates
        .entry(object_id)
        .and_modify(|stored| {
            if stored.as_ref().is_some_and(|stored| stored != &surface) {
                *stored = None;
            }
        })
        .or_insert(Some(surface));
}

/// Resolution calls for one requested surface. An analytic offset resolves
/// both its carrier and its source, so shared offsets can branch.
// resource-cap: MAX_TARGETED_SURFACE_RESOLUTION_STEPS = 4
pub(crate) const MAX_TARGETED_SURFACE_RESOLUTION_STEPS: usize = 4_096;
/// Analytic offsets one requested surface may resolve through before its
/// resolution stops; each level holds two resolution frames on the stack.
// resource-cap: MAX_TARGETED_SURFACE_OFFSET_DEPTH = 4
pub(crate) const MAX_TARGETED_SURFACE_OFFSET_DEPTH: usize = 64;

/// Resolve one requested surface through aliases, constructions and analytic
/// offsets. `None` when it does not resolve; `budget` is exhausted when the
/// resolution stopped at its bound instead.
fn resolve_targeted_surface(
    object_id: u32,
    records: &HashMap<u32, Option<B5Record>>,
    headers: &HashMap<u32, crate::families::a5a8::records::A8SurfaceHeader>,
    resolved: &HashMap<u32, Option<B5Surface>>,
    rolling: &HashMap<u32, Option<B5Surface>>,
    budget: &WorkBudget,
) -> Result<Option<B5Surface>, CodecError> {
    let mut resolver = TargetedSurfaceResolver {
        records,
        headers,
        resolved,
        rolling,
        budget,
        active: HashSet::new(),
    };
    resolver.resolve(object_id, 0)
}

struct TargetedSurfaceResolver<'a> {
    records: &'a HashMap<u32, Option<B5Record>>,
    headers: &'a HashMap<u32, crate::families::a5a8::records::A8SurfaceHeader>,
    resolved: &'a HashMap<u32, Option<B5Surface>>,
    rolling: &'a HashMap<u32, Option<B5Surface>>,
    budget: &'a WorkBudget,
    /// Objects on the current resolution path.
    active: HashSet<u32>,
}

impl TargetedSurfaceResolver<'_> {
    fn resolve(&mut self, object_id: u32, depth: usize) -> Result<Option<B5Surface>, CodecError> {
        if depth >= MAX_TARGETED_SURFACE_OFFSET_DEPTH {
            self.budget.exhaust();
            return Ok(None);
        }
        if !self.budget.charge() {
            return Ok(None);
        }
        let mut path = Vec::new();
        let surface = self.resolve_path(object_id, depth, &mut path)?;
        for member in path {
            self.active.remove(&member);
        }
        Ok(surface)
    }

    /// Follow aliases from `object_id`, adding each object to `path` and to the
    /// active set, up to the object that carries or constructs the surface.
    fn resolve_path(
        &mut self,
        mut object_id: u32,
        depth: usize,
        path: &mut Vec<u32>,
    ) -> Result<Option<B5Surface>, CodecError> {
        loop {
            if !self.active.insert(object_id) {
                return Ok(None);
            }
            path.push(object_id);
            if self.records.get(&object_id).is_some_and(Option::is_none) {
                return Ok(None);
            }
            let rolling_surface = self.rolling.get(&object_id).and_then(Option::as_ref);
            let resolved_surface = self.resolved.get(&object_id).and_then(Option::as_ref);
            match (rolling_surface, resolved_surface) {
                (Some(left), Some(right)) if left != right => return Ok(None),
                (Some(surface), _) | (_, Some(surface)) => return copy_surface(surface).map(Some),
                (None, None) => {}
            }
            let Some(record) = self.records.get(&object_id).and_then(Option::as_ref) else {
                return Ok(None);
            };
            if let Some(target) = surface_alias_target(record) {
                object_id = target;
                continue;
            }
            if let Some(construction) = parse_supported_surface(record) {
                let carrier = self.resolve(construction.carrier_surface, depth + 1)?;
                return Ok(carrier.filter(|carrier| {
                    supported_surface_parameters_match_carrier(&construction.parameters, carrier)
                }));
            }
            if record.family == 0xb5 && record.class == 0x30 {
                return self.resolve_analytic_offset(record, depth);
            }
            let ruled = ruled_surface(record, |guide| self.records.get(&guide)?.as_ref())
                .or_else(|| guide_surface(record));
            return Ok(ruled.or_else(|| surface_node(record, self.headers.get(&object_id))));
        }
    }

    fn resolve_analytic_offset(
        &mut self,
        record: &B5Record,
        depth: usize,
    ) -> Result<Option<B5Surface>, CodecError> {
        if record.payload.first() != Some(&0x82) {
            return Ok(None);
        }
        let mut position = 1;
        let Some(carrier_id) = wire::tokens::object_ref(&record.payload, &mut position) else {
            return Ok(None);
        };
        let Some(source_id) = wire::tokens::object_ref(&record.payload, &mut position) else {
            return Ok(None);
        };
        let Some(carrier) = self.resolve(carrier_id, depth + 1)? else {
            return Ok(None);
        };
        let mut surfaces = BTreeMap::new();
        surfaces.insert(carrier_id, copy_surface(&carrier)?);
        if !matches!(carrier, B5Surface::RollingBall { .. }) {
            let Some(source) = self.resolve(source_id, depth + 1)? else {
                return Ok(None);
            };
            surfaces.insert(source_id, source);
        }
        Ok(
            parse_offset_surface(record, &surfaces, &BTreeMap::new(), &HashMap::new())
                .is_some()
                .then_some(carrier),
        )
    }
}

fn parse_edge(record: &B5Record) -> Option<B5Edge> {
    (record.class == 0x5e && record.payload.first() == Some(&0x85)).then_some(())?;
    let mut position = 1;
    let references = [
        wire::tokens::object_ref(&record.payload, &mut position)?,
        wire::tokens::object_ref(&record.payload, &mut position)?,
        wire::tokens::object_ref(&record.payload, &mut position)?,
        wire::tokens::object_ref(&record.payload, &mut position)?,
        wire::tokens::object_ref(&record.payload, &mut position)?,
    ];
    let &[terminal_control] = record.payload.get(position..)? else {
        return None;
    };
    let terminal_control = B5EdgeTerminalControl::from_byte(terminal_control)?;
    Some(B5Edge {
        object_id: record.object_id,
        support: references[0],
        vertices: [references[1], references[2]],
        parameter_incidences: [references[3], references[4]],
        terminal_control,
    })
}

struct B5PcurveContext<'a> {
    pcurves: &'a BTreeMap<u32, B5Pcurve>,
    opaque_pcurves: &'a BTreeMap<u32, B5OpaquePcurve>,
    surfaces: &'a BTreeMap<u32, B5Surface>,
    profiles: &'a BTreeMap<u32, B5Profile>,
    /// Extrusions by the object id of the surface and of each of its aliases.
    extrusions: &'a BTreeMap<u32, &'a B5ExtrusionSurface>,
    /// Section widths by the object id of the surface and of each of its
    /// aliases.
    rolling_ball_widths: &'a BTreeMap<u32, PositiveLength>,
    edge_parameter_incidences: &'a BTreeMap<u32, [u32; 2]>,
    parameter_incidences: &'a BTreeMap<u32, B5ParameterIncidence>,
}

impl B5PcurveContext<'_> {
    /// Whether the curve has a reader and a carrier that lifts its endpoints.
    fn evaluates(&self, curve: u32) -> bool {
        self.pcurves
            .get(&curve)
            .is_some_and(|pcurve| pcurve.lifted_endpoints.is_some())
            || self
                .opaque_pcurves
                .get(&curve)
                .is_some_and(|pcurve| pcurve.sphere_great_circle.is_some())
    }
}

/// Coordinates of class-`5d` vertices, by object id.
#[derive(Debug, Default, PartialEq)]
struct IncidenceVertices {
    points: BTreeMap<u32, FinitePoint3>,
    /// Greatest distance of a station from the vertex, where it exceeds the
    /// coincidence bound of the topology contract.
    gaps: BTreeMap<u32, PositiveLength>,
}

/// Return the coordinate of each vertex of `native_edges` whose class-`05`
/// roster has an evaluated member and whose evaluated members lie within
/// [`MAX_VERTEX_GAP_MM`] of it. The coordinate is the point that most members
/// share. A member on a curve without a reader states no coordinate.
fn incidence_vertex_coordinates(
    ctx: &DecodeContext<'_>,
    native_edges: &BTreeMap<u32, [u32; 2]>,
    vertex_incidence_links: &BTreeMap<u32, B5VertexIncidenceLink>,
    by_id: &HashMap<u32, &B5Record>,
    geometry: &B5PcurveContext<'_>,
) -> Result<IncidenceVertices, CodecError> {
    let mut seen = HashSet::new();
    let mut vertices = IncidenceVertices::default();
    for vertex in native_edges.values().flatten().copied() {
        if !seen.insert(vertex) {
            continue;
        }
        let Some(link) = vertex_incidence_links.get(&vertex) else {
            continue;
        };
        let Some(roster_record) = by_id.get(&link.incidence) else {
            continue;
        };
        let Some(incidence_records) = counted_references(roster_record, 0x05) else {
            continue;
        };
        let Some(incidences) = incidence_records
            .iter()
            .map(|incidence| parameter_incidence(by_id.get(incidence)?))
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        let mut stations = Vec::new();
        let mut complete = true;
        for lane in incidences.iter().flat_map(|incidence| &incidence.lanes) {
            match lift_parameter_incidence_status(ctx, lane, geometry)? {
                IncidenceLift::Point(point) => stations.push(point),
                IncidenceLift::NoCarrier => {}
                IncidenceLift::Failed => complete = false,
            }
        }
        if !complete {
            continue;
        }
        let Some((point, gap)) = shared_point(&stations) else {
            continue;
        };
        if gap > COINCIDENCE_TOLERANCE {
            let Some(gap) = PositiveLength::new(gap + EPS_B5_GRAPH_GEOMETRY)
                .filter(|_| gap <= MAX_VERTEX_GAP_MM)
            else {
                continue;
            };
            vertices.gaps.insert(vertex, gap);
        }
        vertices.points.insert(vertex, point);
    }
    Ok(vertices)
}

/// Return the first point that the most points share, and the distance of the
/// farthest point from it.
fn shared_point(points: &[FinitePoint3]) -> Option<(FinitePoint3, f64)> {
    let distances = |from: FinitePoint3| {
        points
            .iter()
            .map(move |&to| distance_squared(coordinates(from), coordinates(to)).sqrt())
    };
    let gap = |from| distances(from).fold(0.0, f64::max);
    let first = *points.first()?;
    let first_gap = gap(first);
    if first_gap <= POINT_TOLERANCE {
        return Some((first, first_gap));
    }
    let linear = || {
        let shares = |from| {
            distances(from)
                .filter(|&far| far <= POINT_TOLERANCE)
                .count()
        };
        points
            .iter()
            .rev()
            .copied()
            .max_by_key(|&point| shares(point))
    };
    let shared = if points.len() > 32 {
        let bin = |value: f64| {
            cadmpeg_core::convert::truncate_f64_to_i64((value / POINT_TOLERANCE).floor())
        };
        let mut grid = HashMap::<[i64; 3], Vec<usize>>::new();
        let mut cells = Vec::with_capacity(points.len());
        let mut indexed = true;
        for (index, &point) in points.iter().enumerate() {
            let [x, y, z] = coordinates(point);
            let (Some(cx), Some(cy), Some(cz)) = (bin(x), bin(y), bin(z)) else {
                indexed = false;
                break;
            };
            grid.entry([cx, cy, cz]).or_default().push(index);
            cells.push([cx, cy, cz]);
        }
        if indexed {
            let mut best = (0usize, first);
            for (index, (&point, &key)) in points.iter().zip(&cells).enumerate() {
                let from = coordinates(point);
                let mut count = 0usize;
                for dx in -1..=1 {
                    for dy in -1..=1 {
                        for dz in -1..=1 {
                            let (Some(cx), Some(cy), Some(cz)) = (
                                key[0].checked_add(dx),
                                key[1].checked_add(dy),
                                key[2].checked_add(dz),
                            ) else {
                                continue;
                            };
                            if let Some(bucket) = grid.get(&[cx, cy, cz]) {
                                count += bucket
                                    .iter()
                                    .filter(|&&other| {
                                        distance_squared(from, coordinates(points[other])).sqrt()
                                            <= POINT_TOLERANCE
                                    })
                                    .count();
                            }
                        }
                    }
                }
                if index == 0 || count > best.0 {
                    best = (count, point);
                }
            }
            best.1
        } else {
            linear()?
        }
    } else {
        linear()?
    };
    Some((shared, gap(shared)))
}

enum IncidenceLift {
    Point(FinitePoint3),
    NoCarrier,
    Failed,
}

/// Evaluate one class-`06` curve/parameter pair at its native parameter
/// domain. `None` means that the pair names a curve without a reader, a curve
/// on a surface without a carrier, or a parameter outside the curve.
#[cfg(test)]
fn lift_parameter_incidence(
    ctx: &DecodeContext<'_>,
    lane: &B5IncidenceLane,
    geometry: &B5PcurveContext<'_>,
) -> Result<Option<FinitePoint3>, CodecError> {
    Ok(
        match lift_parameter_incidence_status(ctx, lane, geometry)? {
            IncidenceLift::Point(point) => Some(point),
            IncidenceLift::NoCarrier | IncidenceLift::Failed => None,
        },
    )
}

fn lift_parameter_incidence_status(
    ctx: &DecodeContext<'_>,
    lane: &B5IncidenceLane,
    geometry: &B5PcurveContext<'_>,
) -> Result<IncidenceLift, CodecError> {
    let pcurve_id = lane.curve;
    let Some(parameter) =
        pcurve_parameter(geometry.pcurves, pcurve_id, (lane.parameter, lane.control))
    else {
        return Ok(
            if geometry.evaluates(pcurve_id) || geometry.pcurves.contains_key(&pcurve_id) {
                IncidenceLift::Failed
            } else {
                IncidenceLift::NoCarrier
            },
        );
    };
    if let Some(pcurve) = geometry.pcurves.get(&pcurve_id) {
        let Some(parameter) = pcurve_parameter_domain(pcurve)
            .and_then(|domain| parameter_in_occurrence_domain(parameter, domain))
        else {
            return Ok(IncidenceLift::Failed);
        };
        let Some(uv) = evaluate_pcurve(ctx, pcurve, parameter.get())? else {
            return Ok(if pcurve.lifted_endpoints.is_some() {
                IncidenceLift::Failed
            } else {
                IncidenceLift::NoCarrier
            });
        };
        return Ok(
            match lift_surface_points(ctx, pcurve.surface, [uv, uv], geometry)? {
                Some([point, _]) => IncidenceLift::Point(point),
                None if pcurve.lifted_endpoints.is_some() => IncidenceLift::Failed,
                None => IncidenceLift::NoCarrier,
            },
        );
    }
    let Some(opaque) = geometry.opaque_pcurves.get(&pcurve_id) else {
        return Ok(IncidenceLift::NoCarrier);
    };
    let Some(pcurve) = opaque.sphere_great_circle.as_ref() else {
        return Ok(IncidenceLift::NoCarrier);
    };
    let Some(surface) = geometry.surfaces.get(&opaque.surface) else {
        return Ok(IncidenceLift::NoCarrier);
    };
    Ok(
        match sphere_great_circle_point(pcurve, surface, parameter) {
            Some(point) => IncidenceLift::Point(point),
            None => IncidenceLift::Failed,
        },
    )
}

fn parse_vertex_incidence_link(record: &B5Record) -> Option<B5VertexIncidenceLink> {
    (record.class == 0x5d && record.payload.first() == Some(&0x81)).then_some(())?;
    let mut position = 1;
    let incidence = wire::tokens::object_ref(&record.payload, &mut position)?;
    let &[terminal_control] = record.payload.get(position..)? else {
        return None;
    };
    let terminal_control = B5VertexIncidenceControl::from_byte(terminal_control)?;
    Some(B5VertexIncidenceLink {
        object_id: record.object_id,
        incidence,
        terminal_control,
    })
}

fn counted_references(record: &B5Record, class: u8) -> Option<Vec<u32>> {
    if record.class != class {
        return None;
    }
    let (references, position) = wire::tokens::counted_refs(&record.payload)?;
    (position == record.payload.len()).then_some(references)
}

fn parameter_incidence(record: &B5Record) -> Option<B5ParameterIncidence> {
    if record.class != 0x06 {
        return None;
    }
    let count = record
        .payload
        .first()
        .and_then(|lead| lead.checked_sub(0x80))?;
    let count = usize::from(count);
    let mut position = 1;
    let references = (0..count)
        .map(|_| wire::tokens::object_ref(&record.payload, &mut position))
        .collect::<Option<Vec<_>>>()?;
    let expected = u8::try_from(count)
        .ok()
        .and_then(|count| 0x80u8.checked_add(count))?;
    if record.payload.get(position) != Some(&expected) {
        return None;
    }
    position += 1;
    let mut lanes = Vec::new();
    for curve in references {
        let parameter = f64_le(&record.payload, position)?;
        let next = position.checked_add(8)?;
        position = next;
        let control = wire::tokens::compact_uint(&record.payload, &mut position)?;
        lanes.push(B5IncidenceLane {
            curve,
            parameter,
            control,
        });
    }
    (position == record.payload.len()).then_some(B5ParameterIncidence {
        object_id: record.object_id,
        lanes,
    })
}

fn implicit_pcurve_bindings(
    records: &[B5Record],
    by_id: &HashMap<u32, &B5Record>,
    pcurves: &BTreeMap<u32, B5Pcurve>,
    opaque_pcurves: &BTreeMap<u32, B5OpaquePcurve>,
    surfaces: &BTreeMap<u32, B5Surface>,
) -> BTreeMap<u32, u32> {
    let mut bindings = BTreeMap::new();
    let mut ambiguous = HashSet::new();
    for record in records.iter().filter(|record| record.class == 0x62) {
        let Some((references, _, _)) = loop_references_and_metadata(record) else {
            continue;
        };
        let Some((&surface, occurrences)) = references.split_last() else {
            continue;
        };
        if !surfaces.contains_key(&surface) {
            continue;
        }
        for occurrence in occurrences.chunks_exact(2) {
            let pcurve = occurrence[0];
            if pcurves.contains_key(&pcurve)
                || opaque_pcurves.contains_key(&pcurve)
                || by_id.contains_key(&pcurve)
            {
                continue;
            }
            let Some(edge) = by_id.get(&occurrence[1]).and_then(|edge| parse_edge(edge)) else {
                continue;
            };
            let endpoint_incidence_contains = |reference_id| {
                by_id
                    .get(&reference_id)
                    .and_then(|record| parameter_incidence(record))
                    .is_some_and(|incidence| {
                        incidence.lanes.iter().any(|lane| lane.curve == pcurve)
                    })
            };
            let curve_wrapper_contains = by_id.get(&edge.support).is_some_and(|wrapper| {
                matches!(wrapper.class, 0x23..=0x25)
                    && record_references(wrapper).any(|reference| reference == pcurve)
            });
            if !(curve_wrapper_contains
                || endpoint_incidence_contains(edge.parameter_incidences[0])
                    && endpoint_incidence_contains(edge.parameter_incidences[1]))
            {
                continue;
            }
            if bindings
                .insert(pcurve, surface)
                .is_some_and(|existing| existing != surface)
            {
                ambiguous.insert(pcurve);
            }
        }
    }
    bindings.retain(|pcurve, _| !ambiguous.contains(pcurve));
    bindings
}

pub(super) fn evaluate_pcurve(
    ctx: &DecodeContext<'_>,
    pcurve: &B5Pcurve,
    parameter: f64,
) -> Result<Option<[f64; 2]>, CodecError> {
    let Some(knots) = pcurve_nurbs_knots(pcurve) else {
        return Ok(None);
    };
    let knots = knots.into_iter().map(FiniteReal::get).collect::<Vec<_>>();
    let control_points = pcurve
        .control_points
        .iter()
        .map(|point| Point2::new(point[0], point[1]))
        .collect::<Vec<_>>();
    let weights = pcurve.weights.as_ref().map(|weights| {
        weights
            .iter()
            .copied()
            .map(PositiveReal::get)
            .collect::<Vec<_>>()
    });
    let point = cadmpeg_ir::eval::finite_or_refusal(nurbs_pcurve_uv(
        ctx,
        pcurve.degree,
        &knots,
        &control_points,
        weights.as_deref(),
        parameter,
    ))?
    .map(Point2::from);
    Ok(point.map(|point| [point.u, point.v]))
}

/// Return the knot vector with each distinct knot at its multiplicity.
pub(super) fn pcurve_nurbs_knots(pcurve: &B5Pcurve) -> Option<Vec<FiniteReal>> {
    let mut knots = Vec::new();

    for (&knot, &multiplicity) in pcurve.distinct_knots.iter().zip(&pcurve.multiplicities) {
        let multiplicity = usize::try_from(multiplicity).ok()?;
        knots.extend(std::iter::repeat_with(|| knot).take(multiplicity));
    }
    Some(knots)
}

pub(super) fn pcurve_parameter_domain(pcurve: &B5Pcurve) -> Option<[FiniteReal; 2]> {
    let degree = usize::try_from(pcurve.degree).ok()?;
    let total = pcurve
        .distinct_knots
        .iter()
        .zip(&pcurve.multiplicities)
        .try_fold(0usize, |count, (_, multiplicity)| {
            count.checked_add(usize::try_from(*multiplicity).ok()?)
        })?;
    let last = total.checked_sub(degree.checked_add(1)?)?;
    let mut first_knot = None;
    let mut last_knot = None;
    let mut index = 0usize;
    for (&knot, &multiplicity) in pcurve.distinct_knots.iter().zip(&pcurve.multiplicities) {
        let next = index.checked_add(usize::try_from(multiplicity).ok()?)?;
        if index < next {
            if index <= degree && degree < next {
                first_knot = Some(knot);
            }
            if index <= last && last < next {
                last_knot = Some(knot);
            }
        }
        index = next;
    }
    let spline_domain = [first_knot?, last_knot?];
    if spline_domain[0] >= spline_domain[1] {
        return None;
    }
    match pcurve.parameter_range {
        Some(range) => bounded_occurrence_range(range, spline_domain),
        None => Some(spline_domain),
    }
}

/// Clamp an occurrence range to an increasing native domain.
pub(super) fn bounded_occurrence_range(
    parameters: [FiniteReal; 2],
    domain: [FiniteReal; 2],
) -> Option<[FiniteReal; 2]> {
    if parameters[0] == parameters[1] {
        return None;
    }
    let [start, end] =
        parameters.map(|parameter| parameter_in_occurrence_domain(parameter, domain));
    Some([start?, end?])
}

/// Clamp one parameter to an increasing native domain that contains it.
fn parameter_in_occurrence_domain(
    parameter: FiniteReal,
    [lower, upper]: [FiniteReal; 2],
) -> Option<FiniteReal> {
    const RELATIVE_PARAMETER_TOLERANCE: f64 = EPS_B5_GRAPH_DEGENERATE;

    let span = upper.get() - lower.get();
    let tolerance = RELATIVE_PARAMETER_TOLERANCE * span;
    (span.is_finite()
        && span > 0.0
        && parameter.get() >= lower.get() - tolerance
        && parameter.get() <= upper.get() + tolerance)
        .then_some(())?;
    Some(if parameter < lower {
        lower
    } else if parameter > upper {
        upper
    } else {
        parameter
    })
}

#[derive(Default)]
struct BoundVertices {
    points: Vec<FinitePoint3>,
    edges: BTreeMap<u32, [B5VertexRef; 2]>,
    vertices: Vec<B5LogicalVertex>,
    tolerances: BTreeMap<usize, PositiveReal>,
    /// The gaps of the native vertices ([`IncidenceVertices`]).
    gaps: BTreeMap<u32, PositiveLength>,
}

/// The lifted endpoints of each loop member, by its edge and its pcurve.
type MemberEndpoints = HashMap<(u32, u32), [FinitePoint3; 2]>;

fn member_endpoints(
    ctx: &DecodeContext<'_>,
    loops: &BTreeMap<u32, B5Loop>,
    geometry: &B5PcurveContext<'_>,
) -> Result<MemberEndpoints, CodecError> {
    let mut endpoints = MemberEndpoints::new();
    for member in loops.values().flat_map(|loop_| &loop_.members) {
        let key = (member.edge, member.pcurve);
        if endpoints.contains_key(&key) {
            continue;
        }
        if let Some(ends) = pcurve_endpoints(ctx, member.pcurve, member.edge, geometry)? {
            endpoints.insert(key, ends);
        }
    }
    Ok(endpoints)
}

fn bind_vertices(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    loops: &BTreeMap<u32, B5Loop>,
    edges: &BTreeMap<u32, B5Edge>,
    links: &BTreeMap<u32, B5VertexIncidenceLink>,
    by_id: &HashMap<u32, &B5Record>,
    geometry: &B5PcurveContext<'_>,
) -> Result<BoundVertices, CodecError> {
    let points = crate::families::consolidated::records::object_stream_vertices(bytes)?;
    let endpoints = member_endpoints(ctx, loops, geometry)?;
    let geometric_edges = bind_edge_vertices(loops, &endpoints, &points)?;
    let native_edges = edges
        .iter()
        .map(|(&object_id, edge)| (object_id, edge.vertices))
        .collect();
    let native = incidence_vertex_coordinates(ctx, &native_edges, links, by_id, geometry)?;
    Ok(BoundVertices {
        gaps: native.gaps,
        ..bind_native_vertices(
            loops,
            &endpoints,
            &native_edges,
            &geometric_edges,
            &native.points,
            points,
        )
    })
}

fn bind_native_vertices(
    loops: &BTreeMap<u32, B5Loop>,
    endpoints: &MemberEndpoints,
    native_edges: &BTreeMap<u32, [u32; 2]>,
    geometric_edges: &BTreeMap<u32, [usize; 2]>,
    native_coordinates: &BTreeMap<u32, FinitePoint3>,
    points: Vec<FinitePoint3>,
) -> BoundVertices {
    let mut constraints = Vec::new();
    for (edge, vertices) in native_edges {
        if let Some(points) = geometric_edges.get(edge) {
            constraints.push((*vertices, *points));
        }
    }
    let mut adjacency = HashMap::<u32, Vec<usize>>::new();
    for (index, (vertices, _)) in constraints.iter().enumerate() {
        for vertex in vertices {
            adjacency.entry(*vertex).or_default().push(index);
        }
    }
    let vertex_points = propagate_vertex_points(&constraints, &adjacency, &points);
    let mut logical_coordinates = HashMap::new();
    for (vertex, point) in vertex_points {
        logical_coordinates.insert(vertex, points[point]);
    }
    for (&vertex, &point) in native_coordinates {
        logical_coordinates.insert(vertex, point);
    }
    // Native vertex identity fixes topology even when incident lifted endpoints
    // are separated. Keep the first deterministic finite lift as the logical
    // coordinate; the pass below records every separation in vertex tolerance.
    for loop_ in loops.values() {
        for member in &loop_.members {
            let (Some(vertices), Some(lifted)) = (
                native_edges.get(&member.edge),
                endpoints.get(&(member.edge, member.pcurve)),
            ) else {
                continue;
            };
            for lane in 0..2 {
                logical_coordinates
                    .entry(vertices[lane])
                    .or_insert(lifted[lane]);
            }
        }
    }
    let mut ranked = logical_coordinates.into_iter().collect::<Vec<_>>();
    ranked.sort_unstable_by_key(|(left, _)| *left);
    let mut logical_vertex_indices = HashMap::new();
    let mut logical_vertices = Vec::new();
    for (rank, (object_id, point)) in ranked.into_iter().enumerate() {
        logical_vertex_indices.insert(object_id, B5VertexRef::Logical(rank));
        logical_vertices.push(B5LogicalVertex { object_id, point });
    }
    let mut edge_vertices = BTreeMap::new();
    for (&edge, vertices) in geometric_edges {
        edge_vertices.insert(edge, vertices.map(B5VertexRef::Raw));
    }
    for (&edge, vertices) in native_edges {
        if let (Some(&start), Some(&end)) = (
            logical_vertex_indices.get(&vertices[0]),
            logical_vertex_indices.get(&vertices[1]),
        ) {
            edge_vertices.insert(edge, [start, end]);
        }
    }
    let mut tolerances = BTreeMap::<usize, PositiveReal>::new();
    for loop_ in loops.values() {
        for member in &loop_.members {
            let Some(lifted) = endpoints.get(&(member.edge, member.pcurve)) else {
                continue;
            };
            let lifted = lifted.map(coordinates);
            let Some(&loci) = edge_vertices.get(&member.edge) else {
                continue;
            };
            let residuals = [
                (
                    loci[0],
                    distance_squared(
                        vertex_coordinate(&points, &logical_vertices, loci[0]),
                        lifted[0],
                    )
                    .sqrt(),
                ),
                (
                    loci[1],
                    distance_squared(
                        vertex_coordinate(&points, &logical_vertices, loci[1]),
                        lifted[1],
                    )
                    .sqrt(),
                ),
            ];
            for (locus, residual) in residuals {
                if residual <= POINT_TOLERANCE {
                    continue;
                }
                let Some(candidate) = PositiveReal::new(residual + EPS_B5_GRAPH_GEOMETRY) else {
                    continue;
                };

                tolerances
                    .entry(locus.combined_index(points.len()))
                    .and_modify(|tolerance| {
                        if candidate > *tolerance {
                            *tolerance = candidate;
                        }
                    })
                    .or_insert(candidate);
            }
        }
    }
    BoundVertices {
        points,
        edges: edge_vertices,
        vertices: logical_vertices,
        tolerances,
        gaps: BTreeMap::new(),
    }
}

fn propagate_vertex_points(
    constraints: &[([u32; 2], [usize; 2])],
    adjacency: &HashMap<u32, Vec<usize>>,
    points: &[FinitePoint3],
) -> HashMap<u32, usize> {
    let mut mapping = HashMap::<u32, usize>::new();
    let mut completed = HashSet::new();
    for seed in 0..constraints.len() {
        if completed.contains(&seed) {
            continue;
        }
        let (component, members, consistent) =
            propagate_vertex_component(seed, constraints, adjacency, points);
        for member in members {
            completed.insert(member);
        }
        if consistent {
            for (vertex, locus) in component {
                mapping.insert(vertex, locus);
            }
        }
    }
    mapping
}

fn propagate_vertex_component(
    seed: usize,
    constraints: &[([u32; 2], [usize; 2])],
    adjacency: &HashMap<u32, Vec<usize>>,
    points: &[FinitePoint3],
) -> VertexComponentOutput {
    let mut mapping = HashMap::new();
    let mut members = Vec::new();
    let mut pending = std::collections::VecDeque::new();
    let mut visited = HashSet::new();
    let mut consistent = true;
    let assign = |mapping: &mut HashMap<u32, usize>,
                  pending: &mut std::collections::VecDeque<u32>,
                  consistent: &mut bool,
                  vertex,
                  locus| {
        if let Some(&previous) = mapping.get(&vertex) {
            let residual =
                distance_squared(coordinates(points[previous]), coordinates(points[locus]));
            if !residual.is_finite() || residual > POINT_TOLERANCE * POINT_TOLERANCE {
                *consistent = false;
            }
        } else {
            mapping.insert(vertex, locus);
            pending.push_back(vertex);
        }
    };
    let (seed_vertices, seed_loci) = constraints[seed];
    assign(
        &mut mapping,
        &mut pending,
        &mut consistent,
        seed_vertices[0],
        seed_loci[0],
    );
    assign(
        &mut mapping,
        &mut pending,
        &mut consistent,
        seed_vertices[1],
        seed_loci[1],
    );
    while let Some(vertex) = pending.pop_front() {
        for &index in adjacency.get(&vertex).into_iter().flatten() {
            if !visited.insert(index) {
                continue;
            }
            members.push(index);
            let (vertices, loci) = constraints[index];
            for lane in 0..2 {
                assign(
                    &mut mapping,
                    &mut pending,
                    &mut consistent,
                    vertices[lane],
                    loci[lane],
                );
            }
        }
    }
    (mapping, members, consistent)
}

fn vertex_coordinate(
    points: &[FinitePoint3],
    logical_vertices: &[B5LogicalVertex],
    vertex: B5VertexRef,
) -> [f64; 3] {
    coordinates(match vertex {
        B5VertexRef::Raw(index) => points[index],
        B5VertexRef::Logical(index) => logical_vertices[index].point,
    })
}

/// Read the edge occurrence senses of one loop against the stored endpoint
/// order of its edges.
///
/// The member order and the pcurve occurrence senses are common to every loop.
/// The edge occurrence senses of a loop agree with them or oppose them as a
/// whole. The native vertex chain selects the reading. When the chain closes
/// under both, the pcurve occurrence senses select it.
fn settle_occurrence_senses(
    loop_: &mut B5Loop,
    edges: &BTreeMap<u32, B5Edge>,
    pcurves: &BTreeMap<u32, B5Pcurve>,
    edge_parameter_incidences: &BTreeMap<u32, [u32; 2]>,
    parameter_incidences: &BTreeMap<u32, B5ParameterIncidence>,
) {
    let chain = |opposed: bool| {
        let ends = loop_
            .members
            .iter()
            .map(|member| {
                let [start, end] = edges.get(&member.edge)?.vertices;
                Some(if (member.controls[0] == -1) == opposed {
                    [start, end]
                } else {
                    [end, start]
                })
            })
            .collect::<Option<Vec<_>>>()?;
        Some((0..ends.len()).all(|member| ends[member][1] == ends[(member + 1) % ends.len()][0]))
    };
    let opposed = match (chain(false), chain(true)) {
        (Some(false), Some(true)) => true,
        (Some(true), Some(true)) => {
            let mut occurrences = loop_
                .members
                .iter()
                .filter_map(|member| {
                    let [start, end] = edge_pcurve_parameter_values(
                        pcurves,
                        edge_parameter_incidences,
                        parameter_incidences,
                        member.edge,
                        member.pcurve,
                    )?;
                    (start != end)
                        .then_some((start < end) == (member.controls[0] == member.controls[2]))
                })
                .peekable();
            occurrences.peek().is_some() && occurrences.all(|agrees| !agrees)
        }
        _ => false,
    };
    if opposed {
        for member in &mut loop_.members {
            member.controls[0] = -member.controls[0];
        }
    }
}

pub(super) fn loop_chain_closes(
    loop_: &B5Loop,
    edge_vertices: &BTreeMap<u32, [B5VertexRef; 2]>,
) -> bool {
    let mut members = loop_.members.iter();
    let Some(first_member) = members.next() else {
        return false;
    };
    let Some(first) = edge_vertices.get(&first_member.edge) else {
        return false;
    };
    let first_reversed = usize::from(first_member.controls[0] == -1);
    let initial = first[first_reversed];
    let mut current = first[1 - first_reversed];
    for member in members {
        let Some(endpoints) = edge_vertices.get(&member.edge) else {
            return false;
        };
        let reversed = usize::from(member.controls[0] == -1);
        if endpoints[reversed] != current {
            return false;
        }
        current = endpoints[1 - reversed];
    }
    current == initial
}

/// Read a line, an arc, or a plane conic that a revolution names as its
/// profile.
fn swept_profile(
    record: &B5Record,
    by_id: &HashMap<u32, &B5Record>,
    object_stream_pcurves: &BTreeMap<u32, B5ObjectStreamPcurve>,
) -> Option<B5Profile> {
    parse_profile(record).or_else(|| plane_conic_profile(record, by_id, object_stream_pcurves))
}

fn parse_profile(record: &B5Record) -> Option<B5Profile> {
    (record.family == 0xb5).then_some(())?;
    match record.class {
        0x0e => {
            (record.payload.len() == b5_line_profile::LEN && record.payload.first() == Some(&0x80))
                .then_some(())?;
            let direction = ExactUnitVector3::new(
                read_f64_array::<3>(&record.payload, b5_line_profile::DIRECTION)?
                    .map(FiniteReal::get),
            )?;
            let parameter_range = IncreasingParameterInterval::new([
                f64_le(&record.payload, b5_line_profile::PARAMETER_RANGE)?.get(),
                f64_le(
                    &record.payload,
                    b5_line_profile::PARAMETER_RANGE + std::mem::size_of::<f64>(),
                )?
                .get(),
            ])?;
            (f64_le(&record.payload, b5_line_profile::ONE)?.get() == 1.0).then_some(
                B5Profile::Line {
                    point: f64_point(&record.payload, b5_line_profile::POINT)?,
                    direction,
                    parameter_range,
                },
            )
        }
        0x0f => {
            (record.payload.len() == b5_arc_profile::LEN && record.payload.first() == Some(&0x80))
                .then_some(())?;
            let [direction_x, direction_y] = unit_and_orthogonal_directions(
                read_f64_array::<3>(&record.payload, b5_arc_profile::DIRECTION_X)?
                    .map(FiniteReal::get),
                read_f64_array::<3>(&record.payload, b5_arc_profile::DIRECTION_Y)?
                    .map(FiniteReal::get),
            )?;
            let radius =
                PositiveLength::new(f64_le(&record.payload, b5_arc_profile::RADIUS)?.get())?;
            let parameter_range = [
                f64_le(&record.payload, b5_arc_profile::PARAMETER_RANGE)?.get(),
                f64_le(
                    &record.payload,
                    b5_arc_profile::PARAMETER_RANGE + std::mem::size_of::<f64>(),
                )?
                .get(),
            ];
            let chart_origin = f64_le(&record.payload, b5_arc_profile::CHART_ORIGIN)?.get();
            let scaled = |value: f64| value / radius.get();
            (periodic_angular_range_is_valid(
                parameter_range.map(scaled),
                [
                    scaled(chart_origin),
                    scaled(chart_origin) + std::f64::consts::TAU,
                ],
            ) && f64_le(&record.payload, b5_arc_profile::ONE)?.get() == 1.0)
                .then_some(())?;
            Some(B5Profile::Arc {
                center: f64_point(&record.payload, b5_arc_profile::CENTER)?,
                direction_x,
                direction_y,
                radius,
                // The angular check divides both endpoints by the positive
                // radius and finds them strictly increasing, so the stored
                // endpoints are strictly increasing too.
                parameter_range: IncreasingParameterInterval::new(parameter_range)?,
            })
        }
        _ => None,
    }
}

/// Read the class-`24` curve over a circle or an ellipse pcurve of a plane.
fn plane_conic_profile(
    record: &B5Record,
    by_id: &HashMap<u32, &B5Record>,
    object_stream_pcurves: &BTreeMap<u32, B5ObjectStreamPcurve>,
) -> Option<B5Profile> {
    (record.family == 0xb5 && record.class == 0x24).then_some(())?;
    let B5ExtrusionDirectrix::SurfaceCurve {
        support: (surface, pcurve, _),
        parameter_range,
        ..
    } = parse_surface_curve_directrix(record, by_id, object_stream_pcurves)?
    else {
        return None;
    };
    let pcurve = by_id.get(&pcurve)?;
    let conic =
        parse_circle_pcurve_fields(pcurve).or_else(|| parse_class_1a_pcurve_fields(pcurve))?;
    let B5Surface::Plane {
        origin,
        frame,
        direction_v,
        ..
    } = parse_surface(by_id.get(&surface)?)?
    else {
        return None;
    };
    let along = |[u, v]: [f64; 2]| {
        add(
            scale(super::vecmath::components(frame.reference()), u),
            scale(direction_v.get(), v),
        )
    };
    let extent = conic.radius / conic.angle_scale.abs();
    let sense = conic.angle_scale.signum();
    Some(B5Profile::Conic {
        center: FinitePoint3::new(Point3::from(add(coordinates(origin), along(conic.center))))?,
        directions: [
            FiniteVector3::new(Vector3::from(scale(along(conic.directions[0]), extent)))?,
            FiniteVector3::new(Vector3::from(scale(
                along(conic.directions[1]),
                extent * sense,
            )))?,
        ],
        scale: PositiveReal::new(conic.angle_scale.abs())?,
        parameter_range,
    })
}

fn bind_edge_vertices(
    loops: &BTreeMap<u32, B5Loop>,
    member_endpoints: &MemberEndpoints,
    points: &[FinitePoint3],
) -> Result<BTreeMap<u32, [usize; 2]>, CodecError> {
    let point_index = point_index(points)?;
    let mut edges: BTreeMap<u32, [usize; 2]> = BTreeMap::new();
    let mut conflicts = HashSet::new();
    for loop_ in loops.values() {
        for member in &loop_.members {
            if conflicts.contains(&member.edge) {
                continue;
            }
            let Some(endpoints) = member_endpoints.get(&(member.edge, member.pcurve)) else {
                continue;
            };
            let [Some(start), Some(end)] = endpoints
                .map(|endpoint| canonical_point(points, &point_index, coordinates(endpoint)))
            else {
                continue;
            };
            let indices = [start, end];
            if let Some(previous) = edges.get(&member.edge) {
                let mut previous_sorted = *previous;
                let mut current_sorted = indices;
                previous_sorted.sort_unstable_by(Ord::cmp);
                current_sorted.sort_unstable_by(Ord::cmp);
                if previous_sorted != current_sorted {
                    edges.remove(&member.edge);
                    conflicts.insert(member.edge);
                }
            } else {
                edges.insert(member.edge, indices);
            }
        }
    }
    Ok(edges)
}

fn pcurve_endpoints(
    ctx: &DecodeContext<'_>,
    pcurve_id: u32,
    edge_id: u32,
    geometry: &B5PcurveContext<'_>,
) -> Result<Option<[FinitePoint3; 2]>, CodecError> {
    if let Some(pcurve) = geometry.pcurves.get(&pcurve_id) {
        let parameters = edge_pcurve_parameter_values(
            geometry.pcurves,
            geometry.edge_parameter_incidences,
            geometry.parameter_incidences,
            edge_id,
            pcurve_id,
        )
        .and_then(|parameters| {
            bounded_occurrence_range(parameters, pcurve_parameter_domain(pcurve)?)
        })
        // A missing or invalid edge incidence selects the complete pcurve
        // knot domain. This is the native object-stream fallback; it is not
        // permission to use an arbitrary control-polygon endpoint.
        .or_else(|| pcurve_parameter_domain(pcurve));
        let Some(parameters) = parameters else {
            return Ok(pcurve.lifted_endpoints);
        };
        let Some(first) = evaluate_pcurve(ctx, pcurve, parameters[0].get())? else {
            return Ok(None);
        };
        let Some(second) = evaluate_pcurve(ctx, pcurve, parameters[1].get())? else {
            return Ok(None);
        };
        let uv = [first, second];
        return Ok(
            lift_surface_points(ctx, pcurve.surface, uv, geometry)?.or(pcurve.lifted_endpoints)
        );
    }
    let Some(opaque) = geometry.opaque_pcurves.get(&pcurve_id) else {
        return Ok(None);
    };
    let Some(pcurve) = opaque.sphere_great_circle.as_ref() else {
        return Ok(None);
    };
    let Some(surface) = geometry.surfaces.get(&opaque.surface) else {
        return Ok(None);
    };
    let [start, end] = edge_pcurve_parameter_values(
        geometry.pcurves,
        geometry.edge_parameter_incidences,
        geometry.parameter_incidences,
        edge_id,
        pcurve_id,
    )
    .and_then(|parameters| bounded_occurrence_range(parameters, pcurve.u_bounds.finite_endpoints()))
    .unwrap_or(pcurve.u_bounds.finite_endpoints());
    Ok(sphere_great_circle_point(pcurve, surface, start)
        .zip(sphere_great_circle_point(pcurve, surface, end))
        .map(|(start, end)| [start, end]))
}

/// CATIA's object-stream on-carrier incidence tolerance, in millimetres.
const POINT_TOLERANCE: f64 = 1e-3;

/// Greatest distance between a vertex and a station that names it.
// resource-cap: MAX_VERTEX_GAP_MM = N
const MAX_VERTEX_GAP_MM: f64 = 0.1;

fn point_cell(point: [f64; 3]) -> Option<[i64; 3]> {
    let [x, y, z] =
        point.map(|coordinate| truncate_f64_to_i64((coordinate / POINT_TOLERANCE).floor()));
    Some([x?, y?, z?])
}

fn point_index(points: &[FinitePoint3]) -> Result<HashMap<[i64; 3], Vec<usize>>, CodecError> {
    let mut index = HashMap::<[i64; 3], Vec<usize>>::new();
    for (point_index, point) in points.iter().enumerate() {
        let cell = point_cell(coordinates(*point))
            .ok_or_else(|| CodecError::malformed("B5 point exceeds spatial index range"))?;

        index.entry(cell).or_default().push(point_index);
    }
    Ok(index)
}

fn canonical_point(
    points: &[FinitePoint3],
    index: &HashMap<[i64; 3], Vec<usize>>,
    endpoint: [f64; 3],
) -> Option<usize> {
    let cell = point_cell(endpoint)?;
    let mut best = None;
    for dx in -1..=1 {
        for dy in -1..=1 {
            for dz in -1..=1 {
                let (Some(x), Some(y), Some(z)) = (
                    cell[0].checked_add(dx),
                    cell[1].checked_add(dy),
                    cell[2].checked_add(dz),
                ) else {
                    continue;
                };
                let neighbor = [x, y, z];
                for &point_index in index.get(&neighbor).into_iter().flatten() {
                    if distance_squared(coordinates(points[point_index]), endpoint)
                        <= POINT_TOLERANCE * POINT_TOLERANCE
                    {
                        best = Some(
                            best.map_or(point_index, |previous: usize| previous.min(point_index)),
                        );
                    }
                }
            }
        }
    }
    best
}

fn distance_squared(left: [f64; 3], right: [f64; 3]) -> f64 {
    (left[0] - right[0]).powi(2) + (left[1] - right[1]).powi(2) + (left[2] - right[2]).powi(2)
}

/// Admit two directions whose squared lengths are one and whose dot product
/// is zero, each within `1e-12`.
fn unit_and_orthogonal_directions(
    first: [f64; 3],
    second: [f64; 3],
) -> Option<[ExactUnitVector3; 2]> {
    let dot = first
        .iter()
        .zip(second)
        .map(|(left, right)| left * right)
        .sum::<f64>();
    let directions = [
        ExactUnitVector3::new(first)?,
        ExactUnitVector3::new(second)?,
    ];
    (dot.abs() <= EPS_B5_GRAPH_EXACT_GEOMETRY).then_some(directions)
}

/// Admit a `b5 03 2b` or `2d` frame: the two transverse directions are unit
/// length, perpendicular, and `direction_x × direction_y` lies within `1e-12`
/// of the axis. The frame holds the stored axis and `direction_x`; the
/// admitted `direction_y` is returned beside it.
fn right_handed_frame(
    axis: [f64; 3],
    direction_x: [f64; 3],
    direction_y: [f64; 3],
) -> Option<(OrthonormalFrame3, ExactUnitVector3)> {
    let direction_y = ExactUnitVector3::new(direction_y)?;
    let frame = OrthonormalFrame3::right_handed_euclidean_1e12(
        UnitVector3::new(Vector3::from(axis))?,
        ExactUnitVector3::new(direction_x)?.into(),
        direction_y.into(),
    )?;
    Some((frame, direction_y))
}

/// Admit a `b5 03 27` or `28` frame: the two stored directions are unit
/// length and perpendicular. The frame holds the unit normal of
/// `first × second` and the stored `first` direction.
fn completed_frame(first: [f64; 3], second: ExactUnitVector3) -> Option<OrthonormalFrame3> {
    OrthonormalFrame3::completing_by_largest_component(
        ExactUnitVector3::new(first)?.into(),
        second.into(),
    )
}

/// Largest distance of a stored cone axis from the normal of its two
/// transverse directions.
const CONE_AXIS_DEVIATION: f64 = 1.0e-7;

/// Admit a `b5 03 29` cone frame: the directions are unit length, the two
/// transverse directions are perpendicular, and `direction_x × direction_y`
/// lies near the axis or its reverse. The frame holds `direction_x` and the
/// stored axis within `2e-12` of that product, and otherwise the product.
fn cone_frame(
    axis: [f64; 3],
    direction_x: [f64; 3],
    direction_y: [f64; 3],
) -> Option<(OrthonormalFrame3, UnitVector3)> {
    let axis = UnitVector3::new(Vector3::from(axis))?;
    let direction_x = ExactUnitVector3::new(direction_x)?.into();
    let direction_y = ExactUnitVector3::new(direction_y)?.into();
    let frame =
        OrthonormalFrame3::right_handed_euclidean(axis, direction_x, direction_y).or_else(|| {
            let mut frame = OrthonormalFrame3::right_handed_euclidean(
                axis.reversed(),
                direction_x,
                direction_y,
            )?;
            frame.reverse_axis();
            Some(frame)
        });
    let frame = frame.or_else(|| {
        let mut frame =
            OrthonormalFrame3::completing_by_largest_component(direction_x, direction_y)?;
        let normal = components(frame.axis());
        let stored = components(&axis);
        if normal
            .into_iter()
            .zip(stored)
            .map(|(x, a)| x * a)
            .sum::<f64>()
            < 0.0
        {
            frame.reverse_axis();
        }
        let deviation = distance_squared(components(frame.axis()), stored);
        (deviation <= CONE_AXIS_DEVIATION * CONE_AXIS_DEVIATION).then_some(frame)
    })?;
    Some((frame, direction_y))
}

fn parse_surface(record: &B5Record) -> Option<B5Surface> {
    (record.family == 0xb5).then_some(())?;
    match record.class {
        0x27 => {
            (record.payload.len() == b5_plane_payload::LEN
                && record.payload.get(b5_plane_payload::LEAD) == Some(&0x80))
            .then_some(())?;
            let direction_u = read_f64_array::<3>(&record.payload, b5_plane_payload::DIRECTION_U)?
                .map(FiniteReal::get);
            let direction_v = ExactUnitVector3::new(
                read_f64_array::<3>(&record.payload, b5_plane_payload::DIRECTION_V)?
                    .map(FiniteReal::get),
            )?;
            let u_range = IncreasingParameterInterval::new([
                f64_le(&record.payload, b5_plane_payload::U_RANGE)?.get(),
                f64_le(&record.payload, b5_plane_payload::U_RANGE + 8)?.get(),
            ])?;
            let v_range = IncreasingParameterInterval::new([
                f64_le(&record.payload, b5_plane_payload::V_RANGE)?.get(),
                f64_le(&record.payload, b5_plane_payload::V_RANGE + 8)?.get(),
            ])?;
            let frame = completed_frame(direction_u, direction_v)?;
            (f64_le(&record.payload, b5_plane_payload::FIXED_VALUES)?.get() == 1.0
                && f64_le(&record.payload, b5_plane_payload::FIXED_VALUES + 8)?.get() == 1.0)
                .then_some(B5Surface::Plane {
                    origin: f64_point(&record.payload, b5_plane_payload::ORIGIN)?,
                    frame,
                    direction_v,
                    u_range,
                    v_range,
                })
        }
        0x28 => {
            (record.payload.len() == b5_cylinder_payload::LEN
                && record.payload.get(b5_cylinder_payload::LEAD) == Some(&0x80))
            .then_some(())?;
            let stored_u = read_f64_array::<3>(&record.payload, b5_cylinder_payload::REFERENCE_X)?
                .map(FiniteReal::get);
            let stored_v = read_f64_array::<3>(&record.payload, b5_cylinder_payload::STORED_V)?
                .map(FiniteReal::get);
            let radius = f64_le(&record.payload, b5_cylinder_payload::RADIUS)?.get();
            let u_range = [
                f64_le(&record.payload, b5_cylinder_payload::U_RANGE)?.get(),
                f64_le(&record.payload, b5_cylinder_payload::U_RANGE + 8)?.get(),
            ];
            let v_range = IncreasingParameterInterval::new([
                f64_le(&record.payload, b5_cylinder_payload::V_RANGE)?.get(),
                f64_le(&record.payload, b5_cylinder_payload::V_RANGE + 8)?.get(),
            ])?;
            let angular_factor =
                f64_le(&record.payload, b5_cylinder_payload::ANGULAR_FACTOR)?.get();
            let chart_origin = f64_le(&record.payload, b5_cylinder_payload::CHART_ORIGIN)?;
            let angular_scale = FiniteReal::new(radius / angular_factor)?;
            let chart_domain = [
                chart_origin.get(),
                chart_origin.get() + std::f64::consts::TAU * angular_scale.get(),
            ];
            chart_domain[1].is_finite().then_some(())?;
            let chart_tolerance = EPS_B5_GRAPH_EXACT_GEOMETRY
                * u_range
                    .into_iter()
                    .chain(chart_domain)
                    .chain([angular_scale.get()])
                    .map(f64::abs)
                    .fold(1.0, f64::max);
            let admitted_radius = PositiveLength::new(radius)?;
            let frame = completed_frame(stored_u, ExactUnitVector3::new(stored_v)?)?;
            (angular_factor > 0.0
                && f64_le(&record.payload, b5_cylinder_payload::ONE)?.get() == 1.0
                && u_range[0] >= chart_domain[0] - chart_tolerance
                && u_range[1] <= chart_domain[1] + chart_tolerance)
                .then_some(())?;
            let u_range = IncreasingParameterInterval::new(u_range)?;
            Some(B5Surface::Cylinder {
                origin: f64_point(&record.payload, b5_cylinder_payload::ORIGIN)?,
                frame,
                radius: admitted_radius,
                u_range,
                v_range,
                angular_scale,
                chart_origin,
            })
        }
        0x29 => {
            (record.payload.len() == b5_cone_payload::LEN
                && record.payload.get(b5_cone_payload::LEAD) == Some(&0x80))
            .then_some(())?;
            let chart_origin = f64_point(&record.payload, b5_cone_payload::ORIGIN)?;
            let direction_x = read_f64_array::<3>(&record.payload, b5_cone_payload::DIRECTION_X)?
                .map(FiniteReal::get);
            let direction_y = read_f64_array::<3>(&record.payload, b5_cone_payload::DIRECTION_Y)?
                .map(FiniteReal::get);
            let axis =
                read_f64_array::<3>(&record.payload, b5_cone_payload::AXIS)?.map(FiniteReal::get);
            let radial_angle = f64_le(&record.payload, b5_cone_payload::RADIAL_ANGLE)?;
            let reference_radius = f64_le(&record.payload, b5_cone_payload::REFERENCE_RADIUS)?;
            let angular_range = [
                f64_le(&record.payload, b5_cone_payload::ANGULAR_RANGE)?.get(),
                f64_le(&record.payload, b5_cone_payload::ANGULAR_RANGE + 8)?.get(),
            ];
            let mut slant_range = [
                f64_le(&record.payload, b5_cone_payload::SLANT_RANGE)?.get(),
                f64_le(&record.payload, b5_cone_payload::SLANT_RANGE + 8)?.get(),
            ];
            if slant_range[0].abs() <= EPS_B5_GRAPH_EXACT_GEOMETRY {
                slant_range[0] = 0.0;
            }
            let angular_scale =
                PositiveReal::new(f64_le(&record.payload, b5_cone_payload::ANGULAR_SCALE)?.get())?;
            let angular_domain = [
                f64_le(&record.payload, b5_cone_payload::ANGULAR_DOMAIN)?.get(),
                f64_le(&record.payload, b5_cone_payload::ANGULAR_DOMAIN + 8)?.get(),
            ];
            let slant_shift = f64_le(&record.payload, b5_cone_payload::PARAMETER_SHIFT)?;
            let (frame, direction_y) = cone_frame(axis, direction_x, direction_y)?;
            let positive_radial_angle = PositiveAngle::new(radial_angle.get())?;
            (radial_angle.get() < std::f64::consts::FRAC_PI_2
                && periodic_angular_range_is_valid(angular_range, angular_domain)
                && f64_le(&record.payload, b5_cone_payload::PARAMETER_SCALE)?.get() == 1.0)
                .then_some(())?;
            // The angular check admits a strictly increasing range inside a
            // strictly increasing full-turn domain.
            let angular_range = IncreasingParameterInterval::new(angular_range)?;
            let angular_domain = IncreasingParameterInterval::new(angular_domain)?;
            let slant_range = IncreasingParameterInterval::new(slant_range)?;
            let origin = add(
                coordinates(chart_origin),
                scale(
                    components(frame.axis()),
                    slant_range.lower() * radial_angle.get().sin(),
                ),
            );
            let radius = NonNegativeLength::new(
                reference_radius.get() + slant_range.lower() * radial_angle.get().cos(),
            );
            let half_angle = Angle::from_assigned_real(FiniteReal::new(
                std::f64::consts::FRAC_PI_2 - radial_angle.get(),
            )?);
            Some(B5Surface::Cone {
                origin: chart_origin,
                frame,
                direction_y,
                radial_angle: positive_radial_angle,
                reference_radius,
                angular_range,
                slant_range,
                slant_shift,
                angular_scale,
                angular_domain,
                surface: FinitePoint3::new(Point3::from(origin)).zip(radius).map(
                    |(origin, radius)| {
                        ConeSurface::new(origin, frame, radius, PositiveReal::ONE, half_angle)
                    },
                ),
            })
        }
        0x2a => {
            (record.payload.len() == b5_sphere_payload::LEN
                && record.payload.get(b5_sphere_payload::LEAD) == Some(&0x80))
            .then_some(())?;
            let center = f64_point(&record.payload, b5_sphere_payload::CENTER)?;
            let stored_x = read_f64_array::<3>(&record.payload, b5_sphere_payload::SCALED_X)?
                .map(FiniteReal::get);
            let stored_y = read_f64_array::<3>(&record.payload, b5_sphere_payload::SCALED_Y)?
                .map(FiniteReal::get);
            let stored_axis = read_f64_array::<3>(&record.payload, b5_sphere_payload::SCALED_AXIS)?
                .map(FiniteReal::get);
            let radius = f64_le(&record.payload, b5_sphere_payload::RADIUS)?.get();
            let azimuth_range =
                read_f64_array::<2>(&record.payload, b5_sphere_payload::AZIMUTH_RANGE)?
                    .map(FiniteReal::get);
            let latitude_range =
                read_f64_array::<2>(&record.payload, b5_sphere_payload::LATITUDE_RANGE)?
                    .map(FiniteReal::get);
            let construction_radius =
                f64_le(&record.payload, b5_sphere_payload::CONSTRUCTION_RADIUS)?.get();
            let chart_origin = f64_le(&record.payload, b5_sphere_payload::CHART_ORIGIN)?;
            let vector_length = |value: [f64; 3]| value[0].hypot(value[1]).hypot(value[2]);
            let direction_x =
                UnitVector3::normalized_by_largest_component(Vector3::from(stored_x))?;
            let direction_y =
                UnitVector3::normalized_by_largest_component(Vector3::from(stored_y))?;
            let axis = UnitVector3::normalized_by_largest_component(Vector3::from(stored_axis))?;
            let expected_chart_angle =
                (azimuth_range[0] + azimuth_range[1]) * 0.5 - std::f64::consts::PI;
            let expected_chart_origin = construction_radius * expected_chart_angle;
            let chart_origin_tolerance = 2.0
                * f64::EPSILON
                * chart_origin
                    .get()
                    .abs()
                    .max(expected_chart_origin.abs())
                    .max(1.0);
            let admitted_radius = PositiveLength::new(radius)?;
            let frame =
                OrthonormalFrame3::right_handed_euclidean_1e12(axis, direction_x, direction_y)?;
            let admitted_construction_radius = PositiveLength::new(construction_radius)?;
            (sphere_angular_ranges_are_valid(azimuth_range, latitude_range)
                && expected_chart_origin.is_finite()
                && (chart_origin.get() - expected_chart_origin).abs() <= chart_origin_tolerance
                && [stored_x, stored_y, stored_axis].iter().all(|direction| {
                    ((vector_length(*direction) / radius) - 1.0).abs()
                        <= EPS_B5_GRAPH_EXACT_GEOMETRY
                }))
            .then_some(())?;
            // The sphere chart check admits strictly increasing azimuth and
            // latitude ranges.
            Some(B5Surface::Sphere {
                center,
                frame,
                direction_y,
                radius: admitted_radius,
                azimuth_range: IncreasingParameterInterval::new(azimuth_range)?,
                latitude_range: IncreasingParameterInterval::new(latitude_range)?,
                construction_radius: admitted_construction_radius,
                chart_origin,
            })
        }
        0x2b => {
            (record.payload.len() == b5_torus_payload::LEN
                && record.payload.get(b5_torus_payload::LEAD) == Some(&0x80))
            .then_some(())?;
            let major_shift = f64_le(&record.payload, b5_torus_payload::MAJOR_SHIFT)?.get();
            [0.0, -std::f64::consts::TAU]
                .contains(&major_shift)
                .then_some(())?;
            let direction_x = read_f64_array::<3>(&record.payload, b5_torus_payload::DIRECTION_X)?
                .map(FiniteReal::get);
            let direction_y = read_f64_array::<3>(&record.payload, b5_torus_payload::DIRECTION_Y)?
                .map(FiniteReal::get);
            let axis =
                read_f64_array::<3>(&record.payload, b5_torus_payload::AXIS)?.map(FiniteReal::get);
            let major_radius = f64_le(&record.payload, b5_torus_payload::MAJOR_RADIUS)?.get();
            let minor_radius = f64_le(&record.payload, b5_torus_payload::MINOR_RADIUS)?.get();
            let major_angular_range = [
                f64_le(&record.payload, b5_torus_payload::MAJOR_RANGE)?.get(),
                f64_le(&record.payload, b5_torus_payload::MAJOR_RANGE + 8)?.get(),
            ];
            let major_angular_domain = [
                f64_le(&record.payload, b5_torus_payload::MAJOR_DOMAIN)?.get(),
                f64_le(&record.payload, b5_torus_payload::MAJOR_DOMAIN + 8)?.get(),
            ];
            let minor_angular_range = [
                f64_le(&record.payload, b5_torus_payload::MINOR_RANGE)?.get(),
                f64_le(&record.payload, b5_torus_payload::MINOR_RANGE + 8)?.get(),
            ];
            let minor_angular_domain = [
                f64_le(&record.payload, b5_torus_payload::MINOR_DOMAIN)?.get(),
                f64_le(&record.payload, b5_torus_payload::MINOR_DOMAIN + 8)?.get(),
            ];
            let major_scale =
                PositiveReal::new(f64_le(&record.payload, b5_torus_payload::MAJOR_SCALE)?.get())?;
            let minor_scale =
                PositiveReal::new(f64_le(&record.payload, b5_torus_payload::MINOR_SCALE)?.get())?;
            let (frame, direction_y) =
                right_handed_frame(axis, direction_x, direction_y).or_else(|| {
                    let (mut frame, direction_y) =
                        right_handed_frame(scale(axis, -1.0), direction_x, direction_y)?;
                    frame.reverse_axis();
                    Some((frame, direction_y))
                })?;
            let admitted_major_radius = PositiveLength::new(major_radius)?;
            let admitted_minor_radius = PositiveLength::new(minor_radius)?;
            (periodic_angular_range_is_valid(major_angular_range, major_angular_domain)
                && torus_tube_range_is_valid(
                    [major_radius, minor_radius],
                    minor_angular_range,
                    minor_angular_domain,
                ))
            .then_some(())?;
            // Each angular check admits a strictly increasing range inside a
            // strictly increasing domain.
            Some(B5Surface::Torus {
                center: f64_point(&record.payload, b5_torus_payload::CENTER)?,
                frame,
                direction_y,
                major_radius: admitted_major_radius,
                minor_radius: admitted_minor_radius,
                major_angular_range: IncreasingParameterInterval::new(major_angular_range)?,
                major_angular_domain: IncreasingParameterInterval::new(major_angular_domain)?,
                minor_angular_range: IncreasingParameterInterval::new(minor_angular_range)?,
                minor_angular_domain: IncreasingParameterInterval::new(minor_angular_domain)?,
                major_scale,
                minor_scale,
            })
        }
        0x2d => {
            let mut position = 1;
            let profile_curve = wire::tokens::object_ref(&record.payload, &mut position)?;
            (record.payload.len() == position.checked_add(b5_revolution_carrier_tail::LEN)?
                && record.payload.first() == Some(&0x81))
            .then_some(())?;
            let angular_range = [
                f64_le(
                    &record.payload,
                    position.checked_add(b5_revolution_carrier_tail::ANGULAR_RANGE)?,
                )?
                .get(),
                f64_le(
                    &record.payload,
                    position.checked_add(
                        b5_revolution_carrier_tail::ANGULAR_RANGE + std::mem::size_of::<f64>(),
                    )?,
                )?
                .get(),
            ];
            let profile_range = [
                f64_le(
                    &record.payload,
                    position.checked_add(b5_revolution_carrier_tail::PROFILE_RANGE)?,
                )?
                .get(),
                f64_le(
                    &record.payload,
                    position.checked_add(
                        b5_revolution_carrier_tail::PROFILE_RANGE + std::mem::size_of::<f64>(),
                    )?,
                )?
                .get(),
            ];
            let angular_scale = PositiveReal::new(
                f64_le(
                    &record.payload,
                    position.checked_add(b5_revolution_carrier_tail::ANGULAR_SCALE)?,
                )?
                .get(),
            )?;
            let reference_x = read_f64_array::<3>(
                &record.payload,
                position.checked_add(b5_revolution_carrier_tail::REFERENCE_X)?,
            )?
            .map(FiniteReal::get);
            let reference_y = read_f64_array::<3>(
                &record.payload,
                position.checked_add(b5_revolution_carrier_tail::REFERENCE_Y)?,
            )?
            .map(FiniteReal::get);
            let axis_direction = read_f64_array::<3>(
                &record.payload,
                position.checked_add(b5_revolution_carrier_tail::AXIS)?,
            )?
            .map(FiniteReal::get);
            (record.payload.get(
                position + b5_revolution_carrier_tail::CONTROLS
                    ..position + b5_revolution_carrier_tail::ANGULAR_SCALE,
            ) == Some(&[0x05, 0x05]))
            .then_some(())?;
            let (frame, _) = right_handed_frame(axis_direction, reference_x, reference_y)?;
            let angular_range = IncreasingParameterInterval::new(angular_range)?;
            let profile_range = IncreasingParameterInterval::new(profile_range)?;
            let [lower, upper] = angular_range.endpoints();
            (upper / angular_scale.get() - lower / angular_scale.get()
                <= std::f64::consts::TAU + REVOLUTION_SPAN_TOLERANCE
                && f64_le(&record.payload, position + b5_revolution_carrier_tail::ONE0)?.get()
                    == 1.0
                && f64_le(&record.payload, position + b5_revolution_carrier_tail::ONE1)?.get()
                    == 1.0
                && f64_le(&record.payload, position + b5_revolution_carrier_tail::ZERO)?.get()
                    == 0.0
                && record
                    .payload
                    .get(position + b5_revolution_carrier_tail::TERMINAL)
                    == Some(&0x01))
            .then_some(B5Surface::Revolution {
                profile_curve,
                axis_origin: f64_point(&record.payload, position)?,
                axis_direction: *frame.axis(),
                profile_range,
                angular_range,
                angular_scale,
            })
        }
        _ => None,
    }
}

/// Angle in radians over one turn at which a revolution still counts as closed.
const REVOLUTION_SPAN_TOLERANCE: f64 = 1.0e-6;

fn surface_node(
    record: &B5Record,
    header: Option<&crate::families::a5a8::records::A8SurfaceHeader>,
) -> Option<B5Surface> {
    if let Some(surface) = parse_surface(record) {
        return Some(surface);
    }
    if record.family != 0xa8 || record.class != 0x34 {
        return None;
    }
    let payload = record.payload.clone();
    Some(match header {
        Some(header) => B5Surface::UnresolvedNurbs {
            header: header.clone(),
            payload,
        },
        None => B5Surface::Unknown {
            family: record.family,
            class: record.class,
            payload,
        },
    })
}

/// Build the surface of a class-`40` record over the guide that it names.
fn ruled_surface<'a>(
    record: &B5Record,
    resolve: impl FnOnce(u32) -> Option<&'a B5Record>,
) -> Option<B5Surface> {
    (record.family == 0xb5 && record.class == 0x40).then_some(())?;
    let (references, position) = wire::tokens::counted_refs(&record.payload)?;
    let [guide, _profile] = references[..] else {
        return None;
    };
    let (guide, limits) = guide_and_limits(resolve(guide)?)?;
    crate::families::freeform::standard_carriers::ruled_carrier(
        &guide,
        limits,
        record.payload.get(position..)?,
    )
    .map(B5Surface::Nurbs)
}

/// Build the ruled surface of a class-`39` guide jet that a construction names
/// as its result.
fn guide_surface(record: &B5Record) -> Option<B5Surface> {
    let (guide, limits) = guide_and_limits(record)?;
    crate::families::freeform::standard_carriers::guide_surface(&guide, limits)
        .map(B5Surface::Nurbs)
}

fn guide_and_limits(
    record: &B5Record,
) -> Option<(
    crate::families::a5a8::records::A5GuideCurve,
    crate::families::a5a8::records::GuideLimits,
)> {
    is_guide_class(record.family, record.class).then_some(())?;
    crate::families::a5a8::records::a8_guide_and_limits(
        &record.payload,
        record.offset,
        record.object_id,
    )
}

/// The surface that a wrapper record names as its own geometry.
fn surface_alias_target(record: &B5Record) -> Option<u32> {
    if record.class == 0x37 {
        return extended_fillet_result(record);
    }
    (record.family == 0xb5 && matches!(record.class, 0x2e | 0x38)).then_some(())?;
    let mut position = 0;
    if record.payload.first() == Some(&0x81) {
        position += 1;
    }
    let target = wire::tokens::object_ref(&record.payload, &mut position)?;
    if record.class == 0x38 {
        (record.payload.get(position..) == Some(&[0x05, 0x05, 0x09])).then_some(())?;
        position += 3;
    }
    (position == record.payload.len()).then_some(target)
}

/// The result surface of a class-`37` record with seven or eight references.
/// Such a record states no radius.
fn extended_fillet_result(record: &B5Record) -> Option<u32> {
    (record.family == 0xb5).then_some(())?;
    let (references, position) = wire::tokens::counted_refs(&record.payload)?;
    let (literal, sides) = match references.len() {
        7 => (0x0d, 3),
        8 => (0x09, 2),
        _ => return None,
    };
    let (selector, tail) = record.payload.get(position..)?.split_first()?;
    let (sides, tail) = tail.strip_prefix(&[literal])?.split_at_checked(sides)?;
    let terminal = tail.strip_prefix(&[0; 8])?;
    (matches!(selector, 0x05 | 0x09 | 0x0d | 0x11)
        && sides.iter().all(|side| matches!(side, 0x03 | 0x05))
        && matches!(terminal, [0x01 | 0x05, 0x05 | 0x09 | 0x11 | 0x81]))
    .then(|| references.first().copied())?
}

fn parse_offset_surface_fields(record: &B5Record) -> Option<B5OffsetSurface> {
    (record.family == 0xb5 && record.class == 0x30 && record.payload.first() == Some(&0x82))
        .then_some(())?;
    let mut position = 1;
    let carrier_surface = wire::tokens::object_ref(&record.payload, &mut position)?;
    let source_surface = wire::tokens::object_ref(&record.payload, &mut position)?;
    let distance = f64_le(&record.payload, position)?;
    position += 8;
    let carrier_kind = B5OffsetCarrierKind::from_byte(*record.payload.get(position)?)?;
    position += 1;
    let [u0, u1, v0, v1] = read_f64_array::<4>(&record.payload, position)?.map(FiniteReal::get);
    position += 32;
    (position == record.payload.len()).then_some(())?;
    Some(B5OffsetSurface {
        object_id: record.object_id,
        carrier_surface,
        source_surface,
        distance,
        carrier_kind,
        parameter_bounds: [
            IncreasingParameterInterval::new([u0, u1])?,
            IncreasingParameterInterval::new([v0, v1])?,
        ],
    })
}

fn parse_offset_surface(
    record: &B5Record,
    surfaces: &BTreeMap<u32, B5Surface>,
    extrusion_surfaces: &BTreeMap<u32, B5ExtrusionSurface>,
    records: &HashMap<u32, &B5Record>,
) -> Option<B5OffsetSurface> {
    parse_offset_surface_cached(
        record,
        surfaces,
        extrusion_surfaces,
        records,
        &mut HashMap::new(),
    )
}

fn parse_offset_surface_cached(
    record: &B5Record,
    surfaces: &BTreeMap<u32, B5Surface>,
    extrusion_surfaces: &BTreeMap<u32, B5ExtrusionSurface>,
    records: &HashMap<u32, &B5Record>,
    offset_supports: &mut HashMap<u32, Option<(u32, FiniteReal)>>,
) -> Option<B5OffsetSurface> {
    let fields = parse_offset_surface_fields(record)?;
    let B5OffsetSurface {
        carrier_surface,
        source_surface,
        distance,
        carrier_kind,
        parameter_bounds: [u_bounds, v_bounds],
        ..
    } = fields;
    if carrier_kind == B5OffsetCarrierKind::Extrusion {
        if let (Some(source), Some(carrier)) = (
            extrusion_surfaces.get(&source_surface),
            extrusion_surfaces.get(&carrier_surface),
        ) {
            return extrusion_offset_construction_agrees(
                source,
                carrier,
                distance,
                [u_bounds, v_bounds],
            )
            .then_some(fields);
        }
    }
    let expected_kind = match surfaces.get(&carrier_surface) {
        Some(carrier @ B5Surface::Cone { .. }) => cone_offset_construction_agrees(
            surfaces.get(&source_surface)?,
            carrier,
            distance.get(),
            [u_bounds, v_bounds],
        )
        .then_some(B5OffsetCarrierKind::Cone)?,
        Some(carrier @ B5Surface::Plane { .. }) => analytic_offset_magnitude_agrees(
            carrier,
            surfaces.get(&source_surface)?,
            distance.get(),
        )
        .then_some(B5OffsetCarrierKind::Plane)?,
        Some(carrier @ B5Surface::Cylinder { .. }) => analytic_offset_magnitude_agrees(
            carrier,
            surfaces.get(&source_surface)?,
            distance.get(),
        )
        .then_some(B5OffsetCarrierKind::Cylinder)?,
        Some(carrier @ B5Surface::Sphere { .. }) => analytic_offset_magnitude_agrees(
            carrier,
            surfaces.get(&source_surface)?,
            distance.get(),
        )
        .then_some(B5OffsetCarrierKind::Sphere)?,
        Some(carrier @ B5Surface::Torus { .. }) => analytic_offset_magnitude_agrees(
            carrier,
            surfaces.get(&source_surface)?,
            distance.get(),
        )
        .then_some(B5OffsetCarrierKind::Torus)?,
        Some(B5Surface::RollingBall { .. }) => B5OffsetCarrierKind::RollingBall,
        Some(B5Surface::Unknown {
            family: 0xb5,
            class: 0x2c,
            ..
        }) => return None,
        Some(_) => return None,
        None => {
            if let (Some(source), Some(carrier)) = (
                extrusion_surfaces.get(&source_surface),
                records
                    .get(&carrier_surface)
                    .and_then(|record| extrusion_carrier(record)),
            ) {
                if carrier.direction != source.direction
                    || carrier.sweep != v_bounds
                    || carrier.ordinals != [1, 1]
                    || carrier.offsets != u_bounds.endpoints()
                {
                    return None;
                }
                return (carrier_kind == B5OffsetCarrierKind::Extrusion).then_some(fields);
            }
            let cache = parse_offset_cache(records.get(&carrier_surface)?)?;
            let cached_source = surfaces.get(&cache.source_surface)?;
            let states = |(source, distance): (u32, FiniteReal)| {
                surfaces.get(&source) == Some(cached_source)
                    && distance.get().to_bits() == cache.distance.get().to_bits()
            };
            let [u0, u1] = u_bounds.endpoints();
            let [v0, v1] = v_bounds.endpoints();
            if !(states((source_surface, distance))
                || first_offset_support(source_surface, distance, records, offset_supports)
                    .is_some_and(states))
                || [u0, v0, u1, v1]
                    .into_iter()
                    .zip(cache.interleaved_bounds)
                    .any(|(left, right)| left.to_bits() != right.get().to_bits())
            {
                return None;
            }
            B5OffsetCarrierKind::Cache
        }
    };
    (carrier_kind == expected_kind).then_some(fields)
}

/// The first support of a chain of offsets that starts at `surface`, and the
/// sum of `distance` and the distances of the chain. `resolved` stores the
/// outcome of every visited record so each record is followed once.
fn first_offset_support(
    surface: u32,
    distance: FiniteReal,
    records: &HashMap<u32, &B5Record>,
    resolved: &mut HashMap<u32, Option<(u32, FiniteReal)>>,
) -> Option<(u32, FiniteReal)> {
    let (root, delta) = offset_support_root(surface, records, resolved)?;
    if delta.get() == 0.0 {
        return Some((root, distance));
    }
    Some((root, FiniteReal::new(distance.get() + delta.get())?))
}

fn offset_support_root(
    surface: u32,
    records: &HashMap<u32, &B5Record>,
    resolved: &mut HashMap<u32, Option<(u32, FiniteReal)>>,
) -> Option<(u32, FiniteReal)> {
    let mut passed = Vec::<(u32, Option<f64>)>::new();
    let mut current = surface;
    let base = loop {
        match resolved.entry(current) {
            Entry::Occupied(known) => break *known.get(),
            Entry::Vacant(place) => place.insert(None),
        };
        let record = records.get(&current);
        if let Some(target) = record.and_then(|record| surface_alias_target(record)) {
            passed.push((current, None));
            current = target;
        } else if let Some(layer) = record.and_then(|record| parse_offset_surface_fields(record)) {
            passed.push((current, Some(layer.distance.get())));
            current = layer.source_surface;
        } else {
            passed.push((current, None));
            break FiniteReal::new(0.0).map(|zero| (current, zero));
        }
    };
    if let Some((root, mut total)) = base {
        for (id, step) in passed.into_iter().rev() {
            if let Some(step) = step {
                let Some(next) = FiniteReal::new(step + total.get()) else {
                    break;
                };
                total = next;
            }
            resolved.insert(id, Some((root, total)));
        }
    }
    resolved.get(&surface).copied().flatten()
}

fn cone_offset_construction_agrees(
    source: &B5Surface,
    carrier: &B5Surface,
    distance: f64,
    [u_bounds, v_bounds]: [IncreasingParameterInterval; 2],
) -> bool {
    let (
        B5Surface::Cone {
            origin: source_origin,
            frame: source_frame,
            direction_y: source_y,
            radial_angle: source_angle,
            reference_radius: source_radius,
            angular_scale: source_scale,
            slant_shift: source_shift,
            surface: Some(_),
            ..
        },
        B5Surface::Cone {
            origin,
            frame,
            direction_y,
            radial_angle,
            reference_radius,
            angular_scale,
            angular_range,
            slant_range,
            slant_shift,
            surface: Some(_),
            ..
        },
    ) = (source, carrier)
    else {
        return false;
    };
    if frame != source_frame
        || direction_y != source_y
        || radial_angle != source_angle
        || angular_scale != source_scale
    {
        return false;
    }
    let source_origin = coordinates(*source_origin);
    let origin = coordinates(*origin);
    let delta = std::array::from_fn::<_, 3, _>(|i| origin[i] - source_origin[i]);
    let axis = components(frame.axis());
    let axial = delta.into_iter().zip(axis).map(|(x, a)| x * a).sum::<f64>();
    let radial = reference_radius.get() - source_radius.get();
    let (sin, cos) = radial_angle.get().sin_cos();
    let handedness = <[f64; 3]>::from(
        Vector3::from(components(frame.reference())).cross(Vector3::from(components(direction_y))),
    )
    .into_iter()
    .zip(axis)
    .map(|(x, a)| x * a)
    .sum::<f64>()
    .signum();
    let translation = axial * sin + radial * cos;
    let measured = handedness * (radial * sin - axial * cos);
    let transverse = std::array::from_fn::<_, 3, _>(|i| delta[i] - axial * axis[i]);
    let transverse_length = transverse[0].hypot(transverse[1]).hypot(transverse[2]);
    let length_scale = axial.abs().max(radial.abs()).max(distance.abs());
    let arithmetic_tolerance = 4.0 * f64::EPSILON * length_scale;
    let transverse_tolerance = EPS_B5_GRAPH_DEGENERATE * length_scale;
    let distance_tolerance =
        EPS_B5_GRAPH_DEGENERATE * measured.abs().max(distance.abs()) + arithmetic_tolerance;
    let shift = slant_shift.get() - source_shift.get();
    let shift_tolerance =
        EPS_B5_GRAPH_DEGENERATE * translation.abs().max(shift.abs()) + arithmetic_tolerance;
    if ![
        translation,
        measured,
        transverse_length,
        distance_tolerance,
        shift_tolerance,
    ]
    .into_iter()
    .all(f64::is_finite)
        || transverse_length > transverse_tolerance
        || (measured - distance).abs() > distance_tolerance
        || (shift - translation).abs() > shift_tolerance
    {
        return false;
    }
    let [u0, u1] = u_bounds.endpoints().map(|u| u / angular_scale.get());
    u0 >= angular_range.lower() - EPS_B5_GRAPH_GEOMETRY
        && u1 <= angular_range.upper() + EPS_B5_GRAPH_GEOMETRY
        && slant_range
            .endpoints()
            .into_iter()
            .zip(v_bounds.endpoints())
            .all(|(local, native)| {
                let tolerance = EPS_B5_GRAPH_DEGENERATE
                    * local.abs().max(native.abs()).max(slant_shift.get().abs());
                (local - (native - slant_shift.get())).abs() <= tolerance
            })
}

fn extrusion_offset_construction_agrees(
    source: &B5ExtrusionSurface,
    carrier: &B5ExtrusionSurface,
    distance: FiniteReal,
    [u_bounds, v_bounds]: [IncreasingParameterInterval; 2],
) -> bool {
    if carrier.direction != source.direction {
        return false;
    }
    let B5ExtrusionDirectrix::Offset {
        source: offset_source,
        source_parameter_range,
        distance: curve_distance,
        direction,
        parameter_range,
        ..
    } = &carrier.directrix
    else {
        return carrier
            .parameter_bounds
            .into_iter()
            .zip([u_bounds, v_bounds])
            .all(|(left, right)| {
                parameters_agree(left.lower(), right.lower())
                    && parameters_agree(left.upper(), right.upper())
            });
    };
    offset_source.object_id() == source.directrix.object_id()
        && source_parameter_range
            .endpoints()
            .into_iter()
            .zip(offset_source.parameter_range().endpoints())
            .all(|(left, right)| left.to_bits() == right.to_bits())
        && curve_distance.get().to_bits() == distance.get().to_bits()
        && *direction == source.direction
        && carrier.parameter_bounds[1]
            .endpoints()
            .into_iter()
            .zip(v_bounds.endpoints())
            .all(|(left, right)| left.to_bits() == right.to_bits())
        && parameter_range
            .endpoints()
            .into_iter()
            .zip(u_bounds.endpoints())
            .all(|(left, right)| left.to_bits() == right.to_bits())
}

fn analytic_offset_magnitude_agrees(
    carrier: &B5Surface,
    source: &B5Surface,
    distance: f64,
) -> bool {
    const RELATIVE_TOLERANCE: f64 = EPS_B5_GRAPH_DEGENERATE;
    let relative_close = |left: f64, right: f64| {
        (left - right).abs() <= RELATIVE_TOLERANCE * left.abs().max(right.abs())
    };
    let dot = |left: [f64; 3], right: [f64; 3]| {
        left.into_iter().zip(right).map(|(a, b)| a * b).sum::<f64>()
    };
    let difference = |left: [f64; 3], right: [f64; 3]| {
        [left[0] - right[0], left[1] - right[1], left[2] - right[2]]
    };
    let length = |value: [f64; 3]| value[0].hypot(value[1]).hypot(value[2]);
    let parallel = |left: [f64; 3], right: [f64; 3]| relative_close(dot(left, right).abs(), 1.0);
    let projected_distance_close = |measured: f64, expected: f64, delta_length: f64| {
        (measured - expected).abs()
            <= RELATIVE_TOLERANCE * measured.abs().max(expected.abs())
                + 4.0 * f64::EPSILON * delta_length
    };
    let collinear = |delta: [f64; 3], axis: [f64; 3]| {
        let delta_length = length(delta);
        if delta_length == 0.0 {
            return true;
        }
        let axial_distance = dot(delta, axis);
        let transverse = [
            delta[0] - axial_distance * axis[0],
            delta[1] - axial_distance * axis[1],
            delta[2] - axial_distance * axis[2],
        ];
        length(transverse) <= RELATIVE_TOLERANCE * delta_length
    };
    let same_point = |left: [f64; 3], right: [f64; 3], geometric_scale: f64| {
        length(difference(left, right)) <= RELATIVE_TOLERANCE * geometric_scale
    };
    match (carrier, source) {
        (
            B5Surface::Plane {
                origin: carrier_origin,
                frame: carrier_frame,
                ..
            },
            B5Surface::Plane {
                origin: source_origin,
                frame: source_frame,
                ..
            },
        ) => {
            let source_normal = components(source_frame.axis());
            let delta = difference(coordinates(*carrier_origin), coordinates(*source_origin));
            parallel(components(carrier_frame.axis()), source_normal)
                && projected_distance_close(
                    dot(delta, source_normal).abs(),
                    distance.abs(),
                    length(delta),
                )
        }
        (
            B5Surface::Cylinder {
                origin: carrier_origin,
                frame: carrier_frame,
                radius: carrier_radius,
                ..
            },
            B5Surface::Cylinder {
                origin: source_origin,
                frame: source_frame,
                radius: source_radius,
                ..
            },
        ) => {
            let source_axis = components(source_frame.axis());
            let delta = difference(coordinates(*carrier_origin), coordinates(*source_origin));
            parallel(components(carrier_frame.axis()), source_axis)
                && collinear(delta, source_axis)
                && relative_close(
                    (carrier_radius.get() - source_radius.get()).abs(),
                    distance.abs(),
                )
        }
        (
            B5Surface::Sphere {
                center: carrier_center,
                radius: carrier_radius,
                ..
            },
            B5Surface::Sphere {
                center: source_center,
                radius: source_radius,
                ..
            },
        ) => {
            let (carrier_radius, source_radius) = (carrier_radius.get(), source_radius.get());
            let geometric_scale = carrier_radius
                .abs()
                .max(source_radius.abs())
                .max(distance.abs());
            same_point(
                coordinates(*carrier_center),
                coordinates(*source_center),
                geometric_scale,
            ) && relative_close((carrier_radius - source_radius).abs(), distance.abs())
        }
        (
            B5Surface::Torus {
                center: carrier_center,
                frame: carrier_frame,
                major_radius: carrier_major,
                minor_radius: carrier_minor,
                ..
            },
            B5Surface::Torus {
                center: source_center,
                frame: source_frame,
                major_radius: source_major,
                minor_radius: source_minor,
                ..
            },
        ) => {
            let (carrier_major, source_major) = (carrier_major.get(), source_major.get());
            let (carrier_minor, source_minor) = (carrier_minor.get(), source_minor.get());
            let geometric_scale = carrier_major
                .abs()
                .max(source_major.abs())
                .max(carrier_minor.abs())
                .max(source_minor.abs())
                .max(distance.abs());
            same_point(
                coordinates(*carrier_center),
                coordinates(*source_center),
                geometric_scale,
            ) && parallel(
                components(carrier_frame.axis()),
                components(source_frame.axis()),
            ) && relative_close(carrier_major, source_major)
                && relative_close((carrier_minor - source_minor).abs(), distance.abs())
        }
        _ => false,
    }
}

struct B5OffsetCache {
    source_surface: u32,
    distance: FiniteReal,
    interleaved_bounds: [FiniteReal; 4],
}

/// A class-`20` or class-`21` pcurve as one side of a model curve.
struct B5ObjectStreamPcurve {
    surface: u32,
    parameter_range: [FiniteReal; 2],
    lane: KnotLane,
}

/// The object-stream pcurves that state knots, by object id.
fn object_stream_curve_sides(
    pcurves: &BTreeMap<u32, B5Pcurve>,
) -> BTreeMap<u32, B5ObjectStreamPcurve> {
    pcurves
        .values()
        .filter_map(|pcurve| {
            let side = B5ObjectStreamPcurve {
                surface: pcurve.surface,
                parameter_range: pcurve.parameter_range?,
                lane: pcurve.lane()?,
            };
            Some((pcurve.object_id, side))
        })
        .collect()
}

fn parse_offset_cache(record: &B5Record) -> Option<B5OffsetCache> {
    (record.family == 0xb5 && record.class == 0x31 && record.payload.first() == Some(&0x81))
        .then_some(())?;
    let mut position = 1;
    let source_surface = wire::tokens::object_ref(&record.payload, &mut position)?;
    let [distance, u0, v0, u1, v1] = read_f64_array::<5>(&record.payload, position)?;
    position += 40;
    (position == record.payload.len() && u0 < u1 && v0 < v1).then_some(B5OffsetCache {
        source_surface,
        distance,
        interleaved_bounds: [u0, v0, u1, v1],
    })
}

fn parse_extrusion_surface(
    ctx: &DecodeContext<'_>,
    record: &B5Record,
    records: &HashMap<u32, &B5Record>,
    object_stream_pcurves: &BTreeMap<u32, B5ObjectStreamPcurve>,
) -> Result<Option<B5ExtrusionSurface>, CodecError> {
    let Some(carrier) = extrusion_carrier(record) else {
        return Ok(None);
    };
    let Some(directrix) =
        parse_swept_curve(ctx, carrier.directrix_id, records, object_stream_pcurves)?
    else {
        return Ok(None);
    };
    Ok(directrix_limits(
        &directrix,
        carrier.ordinals,
        carrier.offsets,
        records,
        object_stream_pcurves,
    )
    .map(|limits| B5ExtrusionSurface {
        object_id: record.object_id,
        direction: carrier.direction,
        parameter_bounds: [limits, carrier.sweep],
        directrix,
    }))
}

/// Resolve the curve that a swept surface names: a curve construction, or one
/// pcurve.
fn parse_swept_curve(
    ctx: &DecodeContext<'_>,
    object_id: u32,
    records: &HashMap<u32, &B5Record>,
    object_stream_pcurves: &BTreeMap<u32, B5ObjectStreamPcurve>,
) -> Result<Option<B5ExtrusionDirectrix>, CodecError> {
    if let Some(record) = records
        .get(&object_id)
        .filter(|record| matches!(record.class, 0x14 | 0x24 | 0x25))
    {
        return parse_extrusion_directrix(ctx, record, records, object_stream_pcurves);
    }
    Ok((|| {
        let support = pcurve_side(object_id, records, object_stream_pcurves)?;
        Some(B5ExtrusionDirectrix::SurfaceCurve {
            object_id,
            support,
            parameter_range: IncreasingParameterInterval::between(support.2[0], support.2[1])?,
        })
    })())
}

/// Resolve the limits of a swept surface to parameters of its directrix.
///
/// A spline states knots, and each limit counts from the knot that its
/// ordinal selects. The limits on a line, an arc, or a sampled parameter map
/// are parameters. Ordinals other than one on such a curve name arcs that the
/// record of the curve does not state, and the limits are then its complete
/// interval.
fn directrix_limits(
    directrix: &B5ExtrusionDirectrix,
    ordinals: [u32; 2],
    offsets: [f64; 2],
    records: &HashMap<u32, &B5Record>,
    object_stream_pcurves: &BTreeMap<u32, B5ObjectStreamPcurve>,
) -> Option<IncreasingParameterInterval> {
    let mapped = records
        .get(&directrix.source().object_id())
        .is_some_and(|record| record.family == 0xa8 && record.class == 0x25);
    if !mapped {
        let pcurve = directrix.support().1;
        if let Some(side) = object_stream_pcurves.get(&pcurve) {
            return IncreasingParameterInterval::new(side.lane.limits(ordinals, offsets)?);
        }
        if let Some(lane) = records
            .get(&pcurve)
            .and_then(|record| spline_pcurve::parse(record)?.lane())
        {
            return IncreasingParameterInterval::new(lane.limits(ordinals, offsets)?);
        }
    }
    let domain = directrix.parameter_range();
    let limits = IncreasingParameterInterval::new(offsets)
        .and_then(|limits| {
            bounded_occurrence_range(limits.finite_endpoints(), domain.finite_endpoints())
        })
        .and_then(|limits| IncreasingParameterInterval::between(limits[0], limits[1]));
    match ordinals {
        [1, 1] => limits,
        [start, end] => (start <= end).then_some(domain),
    }
}

fn parameters_agree(left: f64, right: f64) -> bool {
    let scale = left.abs().max(right.abs()).max(1.0);
    (left - right).abs() <= 64.0 * f64::EPSILON * scale
}

struct B5ExtrusionCarrier {
    directrix_id: u32,
    direction: UnitVector3,
    /// Signed distances along `direction` that bound the surface.
    sweep: IncreasingParameterInterval,
    /// Directrix limits, each an offset from the knot that `ordinals` selects.
    offsets: [f64; 2],
    ordinals: [u32; 2],
}

fn extrusion_carrier(record: &B5Record) -> Option<B5ExtrusionCarrier> {
    (record.family == 0xb5 && record.class == 0x2c && record.payload.first() == Some(&0x81))
        .then_some(())?;
    let mut position = 1;
    let directrix_id = wire::tokens::object_ref(&record.payload, &mut position)?;
    let values = read_f64_array::<9>(&record.payload, position)?.map(FiniteReal::get);
    position += 72;
    (values[5].to_bits() == 1.0f64.to_bits() && values[6].to_bits() == 0.0f64.to_bits())
        .then_some(())?;
    Some(B5ExtrusionCarrier {
        directrix_id,
        direction: ExactUnitVector3::new([values[0], values[1], values[2]])?.into(),
        sweep: IncreasingParameterInterval::new([values[3], values[4]])?,
        offsets: [values[7], values[8]],
        ordinals: limit_ordinals(record.payload.get(position..)?)?,
    })
}

fn parse_extrusion_directrix(
    ctx: &DecodeContext<'_>,
    record: &B5Record,
    records: &HashMap<u32, &B5Record>,
    object_stream_pcurves: &BTreeMap<u32, B5ObjectStreamPcurve>,
) -> Result<Option<B5ExtrusionDirectrix>, CodecError> {
    if record.family == 0xb5 && record.class == 0x24 {
        return Ok(parse_surface_curve_directrix(
            record,
            records,
            object_stream_pcurves,
        ));
    }
    if record.family == 0xb5 && record.class == 0x14 {
        return parse_offset_curve_directrix(ctx, record, records, object_stream_pcurves);
    }
    if record.family != 0xa8 || record.class != 0x25 {
        return Ok(None);
    }
    let map = super::parameter_map::parse(&record.payload);
    let Some(map) = map else {
        return Ok(None);
    };
    let Some(first) = parameter_map_support(map.reference, records, object_stream_pcurves) else {
        return Ok(None);
    };
    // Both operands must resolve. Either side may name a surface-curve wrapper.
    let Some(_second) = parameter_map_support(map.co_curve, records, object_stream_pcurves) else {
        return Ok(None);
    };
    if !map
        .active_reference_range
        .endpoints()
        .into_iter()
        .all(|value| {
            cadmpeg_ir::math::parameter_in_domain(
                value,
                first.2.map(FiniteReal::get),
                64.0 * f64::EPSILON,
            )
        })
    {
        return Ok(None);
    }
    Ok(Some(B5ExtrusionDirectrix::SurfaceCurve {
        object_id: record.object_id,
        support: first,
        parameter_range: map.active_reference_range,
    }))
}

fn parameter_map_support(
    object_id: u32,
    records: &HashMap<u32, &B5Record>,
    object_stream_pcurves: &BTreeMap<u32, B5ObjectStreamPcurve>,
) -> Option<(u32, u32, [FiniteReal; 2])> {
    if let Some(record) = records
        .get(&object_id)
        .filter(|record| record.family == 0xb5 && record.class == 0x24)
    {
        return match parse_surface_curve_directrix(record, records, object_stream_pcurves) {
            Some(B5ExtrusionDirectrix::SurfaceCurve { support, .. }) => Some(support),
            _ => None,
        };
    }
    pcurve_side(object_id, records, object_stream_pcurves)
}

/// The support surface, identity, and native range of one pcurve.
fn pcurve_side(
    object_id: u32,
    records: &HashMap<u32, &B5Record>,
    object_stream_pcurves: &BTreeMap<u32, B5ObjectStreamPcurve>,
) -> Option<(u32, u32, [FiniteReal; 2])> {
    if let Some(pcurve) = object_stream_pcurves.get(&object_id) {
        return Some((pcurve.surface, object_id, pcurve.parameter_range));
    }
    let record = records.get(&object_id)?;
    let surface = pcurve_surface_reference(record)?;
    record_pcurve_range(record).map(|range| (surface, object_id, range))
}

fn parse_surface_curve_directrix(
    record: &B5Record,
    records: &HashMap<u32, &B5Record>,
    object_stream_pcurves: &BTreeMap<u32, B5ObjectStreamPcurve>,
) -> Option<B5ExtrusionDirectrix> {
    let parsed = (|| -> Option<_> {
        (record.family == 0xb5 && record.class == 0x24 && record.payload.first() == Some(&0x81))
            .then_some(())?;
        let mut position = 1;
        let pcurve = wire::tokens::object_ref(&record.payload, &mut position)?;
        if record.payload.get(position..position + 2) != Some(&[0x81, 0x01]) {
            return None;
        }
        position += 2;
        let [start, end, zero] = read_f64_array::<3>(&record.payload, position)?;
        position += 24;
        let interval = IncreasingParameterInterval::new([start.get(), end.get()])?;
        if record.payload.get(position..) != Some(&[0x01])
            || zero.get().to_bits() != 0.0f64.to_bits()
        {
            return None;
        }
        Some((pcurve, start, end, interval))
    })();
    let (pcurve, start, end, interval) = parsed?;
    let (surface, _, pcurve_range) = pcurve_side(pcurve, records, object_stream_pcurves)?;
    let parameter_range = [start, end];
    parameter_range
        .into_iter()
        .all(|value| {
            cadmpeg_ir::math::parameter_in_domain(
                value.get(),
                pcurve_range.map(FiniteReal::get),
                64.0 * f64::EPSILON,
            )
        })
        .then_some(B5ExtrusionDirectrix::SurfaceCurve {
            object_id: record.object_id,
            support: (surface, pcurve, parameter_range),
            parameter_range: interval,
        })
}

fn parse_offset_curve_directrix(
    ctx: &DecodeContext<'_>,
    record: &B5Record,
    records: &HashMap<u32, &B5Record>,
    object_stream_pcurves: &BTreeMap<u32, B5ObjectStreamPcurve>,
) -> Result<Option<B5ExtrusionDirectrix>, CodecError> {
    let parsed = (|| -> Option<_> {
        (record.family == 0xb5 && record.class == 0x14 && record.payload.first() == Some(&0x81))
            .then_some(())?;
        let mut position = 1;
        let source_id = wire::tokens::object_ref(&record.payload, &mut position)?;
        let source_parameter_range = IncreasingParameterInterval::new(
            read_f64_array::<2>(&record.payload, position)?.map(FiniteReal::get),
        )?;
        position += 16;
        if record.payload.get(position) != Some(&0x05) {
            return None;
        }
        position += 1;
        let [distance, x, y, z, start, end] = read_f64_array::<6>(&record.payload, position)?;
        let [x, y, z, start, end] = [x, y, z, start, end].map(FiniteReal::get);
        let parameter_range = IncreasingParameterInterval::new([start, end])?;
        position += 48;
        let source_record = records.get(&source_id)?;
        if !((source_record.family == 0xb5 && source_record.class == 0x24)
            || (source_record.family == 0xa8 && source_record.class == 0x25))
        {
            return None;
        }
        let direction = ExactUnitVector3::new([x, y, z])?.into();
        if position != record.payload.len() || distance.get() == 0.0 {
            return None;
        }
        Some((
            source_record,
            source_parameter_range,
            distance,
            direction,
            parameter_range,
        ))
    })();
    let Some((source_record, source_parameter_range, distance, direction, parameter_range)) =
        parsed
    else {
        return Ok(None);
    };
    let Some(source) =
        parse_extrusion_directrix(ctx, source_record, records, object_stream_pcurves)?
    else {
        return Ok(None);
    };
    if !source
        .parameter_range()
        .endpoints()
        .into_iter()
        .zip(source_parameter_range.endpoints())
        .all(|(left, right)| left.to_bits() == right.to_bits())
    {
        return Ok(None);
    }

    Ok(Some(B5ExtrusionDirectrix::Offset {
        object_id: record.object_id,
        source: Box::new(source),
        source_parameter_range,
        distance,
        direction,
        parameter_range,
    }))
}

fn pcurve_surface_reference(record: &B5Record) -> Option<u32> {
    (matches!(record.class, 0x18..=0x21)).then_some(())?;
    let mut position = usize::from(record.payload.first() == Some(&0x81));
    wire::tokens::object_ref(&record.payload, &mut position)
}

fn record_pcurve(record: &B5Record, stations: &[FiniteReal]) -> Option<B5Pcurve> {
    match record.class {
        0x18 => parse_line_pcurve(record, stations),
        0x19 => parse_circle_pcurve(record, stations),
        0x1a => parse_class_1a_pcurve(record, stations),
        0x21 => spline_pcurve::parse(record),
        _ => None,
    }
}

fn record_pcurve_range(record: &B5Record) -> Option<[FiniteReal; 2]> {
    let pcurve = record_pcurve(record, &[])?;
    Some([
        *pcurve.distinct_knots.first()?,
        *pcurve.distinct_knots.last()?,
    ])
}

fn parse_supported_surface(record: &B5Record) -> Option<B5SupportedSurface> {
    (record.family == 0xb5 && record.payload.first() == Some(&0x85)).then_some(())?;
    if record.class == 0x3b {
        let (references, parameters) = super::chamfer::payload(&record.payload)?;
        let references = references.map(crate::wire::object_reference::ObjectReference::value);
        return Some(B5SupportedSurface {
            object_id: record.object_id,
            carrier_surface: references[0],
            support_surfaces: [references[1], references[2]],
            support_pcurves: [references[3], references[4]],
            parameters: B5SupportedSurfaceParameters::Chamfer(parameters),
        });
    }
    let mut position = 1;
    let references = [
        wire::tokens::object_ref(&record.payload, &mut position)?,
        wire::tokens::object_ref(&record.payload, &mut position)?,
        wire::tokens::object_ref(&record.payload, &mut position)?,
        wire::tokens::object_ref(&record.payload, &mut position)?,
        wire::tokens::object_ref(&record.payload, &mut position)?,
    ];
    let parameters = match record.class {
        0x37 => {
            let (controls, radius, zero) = fillet_tail(record.payload.get(position..)?)?;
            (matches!(controls[0], 0x05 | 0x09 | 0x0d | 0x11)
                && controls[1] == 0x05
                && matches!(controls[2], 0x03 | 0x05)
                && matches!(controls[3], 0x03 | 0x05)
                && matches!(controls[4], 0x01 | 0x05)
                && if controls[0] == 0x0d {
                    matches!(
                        (controls[4], controls[5]),
                        (0x01, 0x11 | 0x81) | (0x05, 0x09 | 0x81)
                    )
                } else {
                    controls[5] == 0x05
                })
            .then_some(())?;
            let construction_radius = PositiveLength::new(radius.get())?;
            (zero.get().to_bits() == 0.0f64.to_bits()).then_some(())?;
            B5SupportedSurfaceParameters::Radius {
                controls,
                construction_radius,
            }
        }
        _ => return None,
    };
    Some(B5SupportedSurface {
        object_id: record.object_id,
        carrier_surface: references[0],
        support_surfaces: [references[1], references[2]],
        support_pcurves: [references[3], references[4]],
        parameters,
    })
}

/// Read the controls, the radius, and the zero of a class-`37` tail. The wide
/// form stores the integers as `u16le`; they return in compact form.
fn fillet_tail(tail: &[u8]) -> Option<([u8; 6], FiniteReal, FiniteReal)> {
    if tail.len() == b5_wide_fillet_tail::LEN {
        let word = |at: usize| View::u16_le_at(tail, at);
        let compact = |at: usize| u8::try_from(word(at)?.checked_mul(4)?.checked_add(1)?).ok();
        let side = |at: usize| match word(at)? {
            1 => Some(0x05),
            0xffff => Some(0x03),
            _ => None,
        };
        return Some((
            [
                compact(b5_wide_fillet_tail::RESULT)?,
                compact(b5_wide_fillet_tail::LITERAL)?,
                side(b5_wide_fillet_tail::SUPPORT0_SIDE)?,
                side(b5_wide_fillet_tail::SUPPORT1_SIDE)?,
                compact(b5_wide_fillet_tail::CONTACT_ORDER)?,
                compact(b5_wide_fillet_tail::CLOSURE)?,
            ],
            f64_le(tail, b5_wide_fillet_tail::RADIUS)?,
            f64_le(tail, b5_wide_fillet_tail::ZERO)?,
        ));
    }
    (tail.len() == 22).then_some(())?;
    Some((
        [tail[0], tail[1], tail[10], tail[11], tail[20], tail[21]],
        f64_le(tail, 2)?,
        f64_le(tail, 12)?,
    ))
}

fn supported_surface_parameters_match_carrier(
    parameters: &B5SupportedSurfaceParameters,
    carrier: &B5Surface,
) -> bool {
    const SPHERE_RADIUS_RELATIVE_TOLERANCE: f64 = 1.0e-5;
    let relative_close = |left: f64, right: f64, tolerance: f64| {
        (left - right).abs() <= tolerance * left.abs().max(right.abs())
    };
    match (parameters, carrier) {
        (
            B5SupportedSurfaceParameters::Radius {
                construction_radius,
                controls,
            },
            B5Surface::Cylinder { radius, .. },
        ) => {
            controls[0] == 0x05
                && relative_close(
                    construction_radius.get(),
                    radius.get(),
                    EPS_B5_GRAPH_EXACT_GEOMETRY,
                )
        }
        (
            B5SupportedSurfaceParameters::Radius {
                construction_radius,
                controls,
            },
            B5Surface::Torus { minor_radius, .. },
        ) => {
            controls[0] == 0x09
                && relative_close(
                    construction_radius.get(),
                    minor_radius.get(),
                    EPS_B5_GRAPH_EXACT_GEOMETRY,
                )
        }
        (
            B5SupportedSurfaceParameters::Radius {
                construction_radius,
                controls,
            },
            B5Surface::Sphere {
                construction_radius: carrier_radius,
                latitude_range,
                ..
            },
        ) => {
            let [lower, upper] = latitude_range.endpoints();
            let pole = std::f64::consts::FRAC_PI_2;
            let both_poles = lower == -pole && upper == pole;
            let one_pole = lower == -pole || upper == pole;
            let closure = if both_poles {
                0x81
            } else if controls[4] == 0x01 {
                0x11
            } else {
                0x09
            };
            controls[0] == 0x0d
                && one_pole
                && controls[5] == closure
                && relative_close(
                    construction_radius.get(),
                    carrier_radius.get(),
                    SPHERE_RADIUS_RELATIVE_TOLERANCE,
                )
        }
        (B5SupportedSurfaceParameters::Radius { controls, .. }, B5Surface::RollingBall { .. }) => {
            controls[0] == 0x11
        }
        (B5SupportedSurfaceParameters::Chamfer(parameters), B5Surface::Plane { .. }) => {
            parameters.result_kind == ChamferResultKind::Plane
        }
        (B5SupportedSurfaceParameters::Chamfer(parameters), B5Surface::Cone { .. }) => {
            parameters.result_kind == ChamferResultKind::Cone
        }
        (B5SupportedSurfaceParameters::Chamfer(parameters), B5Surface::Nurbs(_)) => {
            parameters.result_kind == ChamferResultKind::Ruled
        }
        _ => false,
    }
}

fn supported_surface_pcurves_match(
    construction: &B5SupportedSurface,
    by_id: &HashMap<u32, &B5Record>,
    a8_pcurve_supports: &HashMap<u32, u32>,
) -> bool {
    construction
        .support_pcurves
        .iter()
        .zip(construction.support_surfaces)
        .all(|(pcurve_id, support_id)| {
            let Some(pcurve) = by_id.get(pcurve_id) else {
                return false;
            };
            if pcurve.family == 0xa8 && pcurve.class == 0x20 {
                return a8_pcurve_supports.get(pcurve_id) == Some(&support_id);
            }
            let mut position = 1;
            pcurve.payload.first() == Some(&0x81)
                && wire::tokens::object_ref(&pcurve.payload, &mut position) == Some(support_id)
        })
}

/// Evaluate two parameter points of a surface, or of the surface that an
/// extrusion sweeps from a curve on one support surface.
fn lift_surface_points(
    ctx: &DecodeContext<'_>,
    surface_id: u32,
    points: [[f64; 2]; 2],
    geometry: &B5PcurveContext<'_>,
) -> Result<Option<[FinitePoint3; 2]>, CodecError> {
    let Some(extrusion) = geometry.extrusions.get(&surface_id) else {
        let Some(surface) = geometry.surfaces.get(&surface_id) else {
            return Ok(None);
        };
        if let (B5Surface::RollingBall { definition, .. }, Some(width)) =
            (surface, geometry.rolling_ball_widths.get(&surface_id))
        {
            let mut lifted = [None; 2];
            for (lift, [station, section]) in lifted.iter_mut().zip(points) {
                *lift = cadmpeg_ir::eval::finite_or_refusal(rolling_ball_jet_point(
                    definition,
                    station,
                    section / width.get(),
                ))?;
            }
            return Ok(lifted[0]
                .zip(lifted[1])
                .map(|(first, second)| [first, second]));
        }
        return Ok(lift_pcurve_endpoints(
            ctx,
            surface,
            geometry.profiles,
            points,
        )?);
    };
    let B5ExtrusionDirectrix::SurfaceCurve {
        support: (support, pcurve, _),
        ..
    } = &extrusion.directrix
    else {
        return Ok(None);
    };
    let (Some(support), Some(pcurve)) =
        (geometry.surfaces.get(support), geometry.pcurves.get(pcurve))
    else {
        return Ok(None);
    };
    let mut directrix = [[0.0; 2]; 2];
    for (uv, [parameter, _]) in directrix.iter_mut().zip(points) {
        let Some(point) = evaluate_pcurve(ctx, pcurve, parameter)? else {
            return Ok(None);
        };
        *uv = point;
    }
    let Some(directrix) = lift_pcurve_endpoints(ctx, support, geometry.profiles, directrix)? else {
        return Ok(None);
    };
    let swept = |lane: usize| {
        FinitePoint3::new(Point3::from(add(
            coordinates(directrix[lane]),
            scale(components(&extrusion.direction), points[lane][1]),
        )))
    };
    Ok(swept(0)
        .zip(swept(1))
        .map(|(first, second)| [first, second]))
}

fn lift_pcurve_endpoints(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    surface: &B5Surface,
    profiles: &BTreeMap<u32, B5Profile>,
    endpoints: [[f64; 2]; 2],
) -> Result<Option<[FinitePoint3; 2]>, cadmpeg_core::decode::ResourceLimit> {
    if let B5Surface::Nurbs(surface) = surface {
        let Some(start) =
            cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                cadmpeg_ir::eval::decode::nurbs_surface_point(
                    ctx,
                    surface,
                    endpoints[0][0],
                    endpoints[0][1],
                ),
            )?)?
        else {
            return Ok(None);
        };
        if endpoints[0] == endpoints[1] {
            return Ok(Some([start, start]));
        }
        let Some(end) =
            cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                cadmpeg_ir::eval::decode::nurbs_surface_point(
                    ctx,
                    surface,
                    endpoints[1][0],
                    endpoints[1][1],
                ),
            )?)?
        else {
            return Ok(None);
        };
        return Ok(Some([start, end]));
    }
    Ok((|| {
        let lifted = match surface {
            B5Surface::UnresolvedNurbs { .. }
            | B5Surface::Unknown { .. }
            | B5Surface::RollingBall { .. } => None,
            B5Surface::Plane {
                origin,
                frame,
                direction_v,
                ..
            } => {
                let (origin, direction_u) = (coordinates(*origin), components(frame.reference()));
                Some(endpoints.map(|[u, v]| {
                    add(
                        origin,
                        add(scale(direction_u, u), scale(direction_v.get(), v)),
                    )
                }))
            }
            B5Surface::Cylinder {
                origin,
                frame,
                radius,
                angular_scale,
                ..
            } => {
                let (origin, axis, reference_x) = (
                    coordinates(*origin),
                    components(frame.axis()),
                    components(frame.reference()),
                );
                let reference_y = Vector3::from(axis).cross(Vector3::from(reference_x)).into();
                Some(endpoints.map(|[u, v]| {
                    let angle = u / angular_scale.get();
                    add(
                        origin,
                        add(
                            scale(
                                add(
                                    scale(reference_x, angle.cos()),
                                    scale(reference_y, angle.sin()),
                                ),
                                radius.get(),
                            ),
                            scale(axis, v),
                        ),
                    )
                }))
            }
            B5Surface::Cone {
                origin,
                frame,
                direction_y,
                radial_angle,
                angular_scale,
                reference_radius,
                slant_shift,
                ..
            } => Some(endpoints.map(|[u, v]| {
                let v = v - slant_shift.get();
                let angle = u / angular_scale.get();
                let radial = add(
                    scale(components(frame.reference()), angle.cos()),
                    scale(components(direction_y), angle.sin()),
                );
                add(
                    coordinates(*origin),
                    add(
                        scale(radial, reference_radius.get()),
                        scale(
                            add(
                                scale(components(frame.axis()), radial_angle.get().sin()),
                                scale(radial, radial_angle.get().cos()),
                            ),
                            v,
                        ),
                    ),
                )
            })),
            B5Surface::Torus {
                center,
                frame,
                direction_y,
                major_radius,
                minor_radius,
                major_scale,
                minor_scale,
                ..
            } => {
                let (center, axis, direction_x) = (
                    coordinates(*center),
                    components(frame.axis()),
                    components(frame.reference()),
                );
                let (major_radius, minor_radius) = (major_radius.get(), minor_radius.get());
                Some(endpoints.map(|[u, v]| {
                    let major_angle = u / major_scale.get();
                    let minor_angle = v / minor_scale.get();
                    let radial = add(
                        scale(direction_x, major_angle.cos()),
                        scale(direction_y.get(), major_angle.sin()),
                    );
                    add(
                        center,
                        add(
                            scale(radial, major_radius + minor_radius * minor_angle.cos()),
                            scale(axis, minor_radius * minor_angle.sin()),
                        ),
                    )
                }))
            }
            B5Surface::Sphere {
                center,
                frame,
                direction_y,
                radius,
                construction_radius,
                ..
            } => Some(endpoints.map(|[u, v]| {
                let azimuth = u / construction_radius.get();
                let latitude = v / construction_radius.get();
                let radial = add(
                    scale(components(frame.reference()), azimuth.cos()),
                    scale(components(direction_y), azimuth.sin()),
                );
                add(
                    coordinates(*center),
                    scale(
                        add(
                            scale(radial, latitude.cos()),
                            scale(components(frame.axis()), latitude.sin()),
                        ),
                        radius.get(),
                    ),
                )
            })),
            B5Surface::Revolution {
                profile_curve,
                axis_origin,
                axis_direction,
                profile_range,
                angular_scale,
                ..
            } => {
                let profile = profiles.get(profile_curve)?;
                (profile
                    .parameter_range()
                    .endpoints()
                    .into_iter()
                    .zip(profile_range.endpoints())
                    .all(|(profile, surface)| profile.to_bits() == surface.to_bits()))
                .then_some(())?;
                Some(endpoints.map(|[u, v]| {
                    let point = match profile {
                        B5Profile::Line {
                            point, direction, ..
                        } => add(coordinates(*point), scale(direction.get(), u)),
                        B5Profile::Conic {
                            center,
                            directions,
                            scale: angle_scale,
                            ..
                        } => {
                            let angle = u / angle_scale.get();
                            let [x, y] =
                                directions.map(|direction| <[f64; 3]>::from(direction.get()));
                            add(
                                coordinates(*center),
                                scale(
                                    add(scale(x, angle.cos()), scale(y, angle.sin())),
                                    angle_scale.get(),
                                ),
                            )
                        }
                        B5Profile::Arc {
                            center,
                            direction_x,
                            direction_y,
                            radius,
                            ..
                        } => {
                            let angle = u / radius.get();
                            add(
                                coordinates(*center),
                                scale(
                                    add(
                                        scale(direction_x.get(), angle.cos()),
                                        scale(direction_y.get(), angle.sin()),
                                    ),
                                    radius.get(),
                                ),
                            )
                        }
                    };
                    rotate_about_axis(
                        point,
                        coordinates(*axis_origin),
                        components(axis_direction),
                        v / angular_scale.get(),
                    )
                }))
            }
            B5Surface::Nurbs(_) => None,
        };
        let [start, end] = lifted?;
        Some([
            FinitePoint3::new(Point3::from(start))?,
            FinitePoint3::new(Point3::from(end))?,
        ])
    })())
}

fn rotate_about_axis(point: [f64; 3], origin: [f64; 3], axis: [f64; 3], angle: f64) -> [f64; 3] {
    let relative = [
        point[0] - origin[0],
        point[1] - origin[1],
        point[2] - origin[2],
    ];
    let cross_term = Vector3::from(axis).cross(Vector3::from(relative)).into();
    let dot = axis[0] * relative[0] + axis[1] * relative[1] + axis[2] * relative[2];
    add(
        origin,
        add(
            scale(relative, angle.cos()),
            add(
                scale(cross_term, angle.sin()),
                scale(axis, dot * (1.0 - angle.cos())),
            ),
        ),
    )
}

/// A class-`19` circle or class-`1a` ellipse pcurve: the point at parameter `t`
/// is `center + radius·(cos(a)·directions[0] + sin(a)·directions[1])` with
/// `a = t/angle_scale`.
struct ConicPcurve {
    surface: u32,
    center: [f64; 2],
    directions: [[f64; 2]; 2],
    radius: f64,
    angle_scale: f64,
    range: [f64; 2],
}

fn parse_circle_pcurve(record: &B5Record, stations: &[FiniteReal]) -> Option<B5Pcurve> {
    conic_pcurve(record, &parse_circle_pcurve_fields(record)?, stations)
}

fn conic_pcurve(
    record: &B5Record,
    conic: &ConicPcurve,
    stations: &[FiniteReal],
) -> Option<B5Pcurve> {
    rational_arc_pcurve(RationalArcPcurveInputs {
        record,
        surface: conic.surface,
        center: conic.center,
        reference_x: conic.directions[0],
        reference_y: conic.directions[1],
        radius: conic.radius,
        parameter_range: conic.range,
        angle_range: conic.range.map(|parameter| parameter / conic.angle_scale),
        stations,
    })
}

fn parse_circle_pcurve_fields(record: &B5Record) -> Option<ConicPcurve> {
    if record.family != 0xb5 || record.class != 0x19 || record.payload.first() != Some(&0x81) {
        return None;
    }
    let mut position = 1;
    let surface = wire::tokens::object_ref(&record.payload, &mut position)?;
    if record.payload.len() != position.checked_add(58)? {
        return None;
    }
    let center = read_f64_array::<2>(&record.payload, position)?.map(FiniteReal::get);
    position += 16;
    if record.payload.get(position..position + 2) != Some(&[0x05, 0x05]) {
        return None;
    }
    position += 2;
    let [radius, start, end, orientation, _] =
        read_f64_array::<5>(&record.payload, position)?.map(FiniteReal::get);
    if radius <= 0.0 || start >= end || !matches!(orientation, -1.0 | 1.0) {
        return None;
    }
    Some(ConicPcurve {
        surface,
        center,
        directions: [[1.0, 0.0], [0.0, 1.0]],
        radius,
        angle_scale: orientation * radius,
        range: [start, end],
    })
}

fn parse_class_1a_pcurve(record: &B5Record, stations: &[FiniteReal]) -> Option<B5Pcurve> {
    conic_pcurve(record, &parse_class_1a_pcurve_fields(record)?, stations)
}

fn parse_class_1a_pcurve_fields(record: &B5Record) -> Option<ConicPcurve> {
    if record.family != 0xb5 || record.class != 0x1a || record.payload.first() != Some(&0x81) {
        return None;
    }
    let mut position = 1;
    let surface = wire::tokens::object_ref(&record.payload, &mut position)?;
    let tail = record.payload.get(position..)?;
    if tail.len() != b5_ellipse_pcurve_tail::LEN
        || !tail[b5_ellipse_pcurve_tail::CONTROLS..].starts_with(&[0x05, 0x05])
    {
        return None;
    }
    let center = read_f64_array::<2>(tail, b5_ellipse_pcurve_tail::CENTER)?.map(FiniteReal::get);
    let [major_radius, minor_radius] =
        read_f64_array::<2>(tail, b5_ellipse_pcurve_tail::SEMI_AXES)?.map(FiniteReal::get);
    let rotation = f64_le(tail, b5_ellipse_pcurve_tail::ROTATION)?.get();
    let [start, end] =
        read_f64_array::<2>(tail, b5_ellipse_pcurve_tail::STATIONS)?.map(FiniteReal::get);
    let orientation = f64_le(tail, b5_ellipse_pcurve_tail::ORIENTATION)?.get();
    let period_origin = f64_le(tail, b5_ellipse_pcurve_tail::PERIOD_ORIGIN)?.get();
    let scale = major_radius.hypot(minor_radius);
    let half_period = std::f64::consts::PI * scale;
    let middle = start + (end - start) * 0.5;
    let tolerance = EPS_B5_GRAPH_GEOMETRY * half_period.max(middle.abs());
    if major_radius <= 0.0
        || minor_radius <= 0.0
        || !half_period.is_finite()
        || start >= end
        || (end - start) * 0.5 > half_period + tolerance
        || !matches!(orientation, -1.0 | 1.0)
        || (middle - half_period - period_origin).abs() > tolerance
    {
        return None;
    }
    let (sine, cosine) = rotation.sin_cos();
    Some(ConicPcurve {
        surface,
        center,
        directions: [
            [major_radius * cosine, major_radius * sine],
            [-minor_radius * sine, minor_radius * cosine],
        ],
        radius: 1.0,
        angle_scale: orientation * scale,
        range: [start, end],
    })
}

#[derive(Clone, Copy)]
struct RationalArcPcurveInputs<'input0> {
    record: &'input0 B5Record,
    surface: u32,
    center: [f64; 2],
    reference_x: [f64; 2],
    reference_y: [f64; 2],
    radius: f64,
    parameter_range: [f64; 2],
    angle_range: [f64; 2],
    /// Parameters of the vertices on the curve in increasing order. A rational
    /// span has the native parameterization only at its two ends.
    stations: &'input0 [FiniteReal],
}

fn rational_arc_pcurve(inputs: RationalArcPcurveInputs<'_>) -> Option<B5Pcurve> {
    let RationalArcPcurveInputs {
        record,
        surface,
        center,
        reference_x,
        reference_y,
        radius,
        parameter_range,
        angle_range,
        stations,
    } = inputs;

    let [start, end] = parameter_range;
    let [start_angle, end_angle] = angle_range;
    let angle_at = |parameter: f64| {
        if parameter == end {
            end_angle
        } else {
            start_angle + (end_angle - start_angle) * ((parameter - start) / (end - start))
        }
    };
    let mut breaks = vec![start];
    for &station in stations {
        let last = *breaks.last()?;
        let closest = EPS_B5_GRAPH_GEOMETRY * (end - start);
        if station.get() - last > closest && end - station.get() > closest {
            breaks.push(station.get());
        }
    }
    breaks.push(end);
    let mut control_points = Vec::new();
    let mut weights = Vec::new();
    let mut distinct_knots = Vec::new();
    let mut multiplicities = Vec::new();

    distinct_knots.push(start);
    multiplicities.push(3);
    let point = |scale: f64, angle: f64| {
        [0, 1].map(|axis| {
            center[axis]
                + scale * (reference_x[axis] * angle.cos() + reference_y[axis] * angle.sin())
        })
    };
    control_points.push(point(radius, start_angle));
    weights.push(1.0);
    let mut total_spans = 0.0;
    for section in breaks.windows(2) {
        let &[first, last] = section else {
            return None;
        };
        let [first_angle, last_angle] = [angle_at(first), angle_at(last)];
        let span_count = ((last_angle - first_angle).abs() / std::f64::consts::FRAC_PI_2).ceil();
        total_spans += span_count;
        if !total_spans.is_finite() || total_spans > crate::MAX_EXACT_ARC_SPANS {
            return None;
        }
        // `ceil` answers zero only for an angular span of exactly zero: an arc
        // that sweeps no angle states no span, which this route refuses as it
        // refuses every other degeneracy.
        let span_count = truncate_f64_to_usize(span_count).and_then(std::num::NonZeroUsize::new)?;
        let span_count = span_count.get();
        for span in 0..span_count {
            let fraction0 = f64_from_index(span)? / f64_from_index(span_count)?;
            let fraction1 = f64_from_index(span + 1)? / f64_from_index(span_count)?;
            let angle0 = first_angle + (last_angle - first_angle) * fraction0;
            let angle1 = first_angle + (last_angle - first_angle) * fraction1;
            let middle_weight = ((angle1 - angle0) * 0.5).cos();
            if middle_weight <= f64::EPSILON {
                return None;
            }
            control_points.push(point(radius / middle_weight, (angle0 + angle1) * 0.5));
            control_points.push(point(radius, angle1));
            weights.extend([middle_weight, 1.0]);
            if span + 1 < span_count {
                let ordinary = first + (last - first) * fraction1;
                let knot = if ordinary.is_finite() {
                    ordinary
                } else {
                    cadmpeg_ir::math::interpolate(first, last, fraction1)?.get()
                };
                distinct_knots.push(knot);
                multiplicities.push(2);
            } else if last != end {
                distinct_knots.push(last);
                multiplicities.push(2);
            }
        }
    }
    distinct_knots.push(end);
    multiplicities.push(3);
    let distinct_knots = distinct_knots
        .into_iter()
        .map(FiniteReal::new)
        .collect::<Option<Vec<_>>>()?;
    let weights = weights
        .into_iter()
        .map(PositiveReal::new)
        .collect::<Option<Vec<_>>>()?;
    let control_points = control_points
        .into_iter()
        .map(FiniteVector::new)
        .collect::<Option<Vec<_>>>()?;
    Some(B5Pcurve {
        object_id: record.object_id,
        surface,
        degree: 2,
        distinct_knots,
        multiplicities,
        control_points,
        weights: Some(weights),
        parameter_range: None,
        parameterization: B5PcurveParameterization::Native,
        class_21_suffix_scalar: None,
        lifted_endpoints: None,
    })
}

fn parse_opaque_pcurve(record: &B5Record) -> Option<B5OpaquePcurve> {
    if parse_class_1a_pcurve(record, &[]).is_some() {
        return None;
    }
    let surface = parse_opaque_pcurve_surface(record)?;
    Some(B5OpaquePcurve {
        object_id: record.object_id,
        surface,
        class: record.class,
        payload: record.payload.clone(),
        sphere_great_circle: None,
    })
}

/// The scalars that follow the support reference of a class-`1d` pcurve.
struct GreatCircleFields {
    bounds: [FiniteReal; 4],
    affine: [FiniteReal; 3],
    circle: [FiniteReal; 5],
    /// The latitude is the opposite of the latitude that `circle` states.
    reflected: bool,
}

/// Read the principal form, or the form of two coordinate expressions whose
/// second selector reverses the latitude.
fn great_circle_fields(bytes: &[u8]) -> Option<GreatCircleFields> {
    use crate::layout::b5_great_circle_pcurve_tail as principal;
    use crate::layout::b5_reflected_great_circle_pcurve_tail as reflected;

    let expression = match bytes.len() {
        principal::LEN => bytes.get(principal::AFFINE_TAG..)?,
        reflected::LEN => {
            let u = bytes.get(reflected::U_EXPRESSION..reflected::V_SELECTOR_TAG)?;
            let v = bytes.get(reflected::V_EXPRESSION..)?;
            let selector = |tag: usize, values: [f64; 3]| {
                bytes.get(tag..tag + 2) == Some(&reflected::U_SELECTOR_TAG_VALUE)
                    && read_f64_array::<3>(bytes, tag + 2)
                        .is_some_and(|stored| stored.map(FiniteReal::get) == values)
            };
            (u == v
                && selector(reflected::U_SELECTOR_TAG, [1.0, 0.0, 0.0])
                && selector(reflected::V_SELECTOR_TAG, [0.0, -1.0, 0.0]))
            .then_some(u)?
        }
        _ => return None,
    };
    let circle_tag = principal::CIRCLE_TAG - principal::AFFINE_TAG;
    (expression.get(..2) == Some(&principal::AFFINE_TAG_VALUE)
        && expression.get(circle_tag..circle_tag + 1) == Some(&principal::CIRCLE_TAG_VALUE))
    .then_some(())?;
    Some(GreatCircleFields {
        bounds: read_f64_array::<4>(bytes, 0)?,
        affine: read_f64_array::<3>(expression, 2)?,
        circle: read_f64_array::<5>(expression, circle_tag + 1)?,
        reflected: bytes.len() == reflected::LEN,
    })
}

fn parse_opaque_pcurve_surface(record: &B5Record) -> Option<u32> {
    if record.family != 0xb5 || record.payload.first() != Some(&0x81) {
        return None;
    }
    let mut position = 1;
    let surface = wire::tokens::object_ref(&record.payload, &mut position)?;
    match record.class {
        0x1a => {
            (record.payload.len() == position.checked_add(74)?).then_some(())?;
            read_f64_array::<2>(&record.payload, position)?;
            position += 16;
            (record.payload.get(position..position + 2) == Some(&[0x05, 0x05])).then_some(())?;
            read_f64_array::<7>(&record.payload, position + 2)?;
        }
        0x1d => {
            great_circle_fields(record.payload.get(position..)?)?;
        }
        _ => return None,
    }
    Some(surface)
}

fn parse_sphere_great_circle_pcurve(
    record: &B5Record,
    surface: &B5Surface,
) -> Option<B5SphereGreatCirclePcurve> {
    let B5Surface::Sphere {
        construction_radius: sphere_chart_scale,
        azimuth_range,
        chart_origin,
        ..
    } = surface
    else {
        return None;
    };
    (record.family == 0xb5 && record.class == 0x1d && record.payload.first() == Some(&0x81))
        .then_some(())?;
    let mut position = 1;
    wire::tokens::object_ref(&record.payload, &mut position)?;
    let GreatCircleFields {
        bounds: [u0, u1, v0, v1],
        affine: [chart_shift, direction, zero0],
        circle: [chart_scale, slope, reciprocal_scale, phase, zero1],
        reflected,
    } = great_circle_fields(record.payload.get(position..)?)?;
    let slope = if reflected {
        FiniteReal::new(-slope.get())?
    } else {
        slope
    };
    let (direction, zero0) = (direction.get(), zero0.get());
    let u_bounds = IncreasingParameterInterval::new([u0.get(), u1.get()])?;
    let v_bounds = [v0, v1];
    let chart_scale = PositiveReal::new(chart_scale.get())?;
    let (u0, u1, v0, v1) = (u0.get(), u1.get(), v0.get(), v1.get());
    let (reciprocal_scale, zero1) = (reciprocal_scale.get(), zero1.get());

    let surface_u_bounds = azimuth_range
        .endpoints()
        .map(|angle| chart_scale.get() * angle);
    let u_scale = surface_u_bounds
        .into_iter()
        .chain([u0, u1])
        .map(f64::abs)
        .fold(1.0, f64::max);
    let u_tolerance = EPS_B5_GRAPH_EXACT_GEOMETRY * u_scale;
    let reflected_state = if reflected {
        let shift = chart_shift.get();
        let [t0, t1] = if direction < 0.0 {
            [(u1 - shift) * direction, (u0 - shift) * direction]
        } else {
            [(u0 - shift) * direction, (u1 - shift) * direction]
        };
        let t_bounds = IncreasingParameterInterval::new([t0, t1])?;
        Some((FiniteReal::new(direction)?, t_bounds))
    } else {
        None
    };
    (direction.abs() == 1.0
        && zero0 == 0.0
        && zero1 == 0.0
        && chart_scale.get() == sphere_chart_scale.get()
        && reciprocal_scale == -direction / chart_scale.get()
        && u0 >= surface_u_bounds[0] - u_tolerance
        && u1 <= surface_u_bounds[1] + u_tolerance
        && v0 == chart_origin.get()
        && v1 == chart_origin.get() + std::f64::consts::TAU * chart_scale.get())
    .then_some(B5SphereGreatCirclePcurve {
        u_bounds,
        v_bounds,
        chart_shift,
        chart_scale,
        slope,
        phase,
        reflected: reflected_state,
    })
}

fn sphere_great_circle_point(
    pcurve: &B5SphereGreatCirclePcurve,
    surface: &B5Surface,
    parameter: FiniteReal,
) -> Option<FinitePoint3> {
    let B5Surface::Sphere {
        center,
        frame,
        direction_y,
        radius,
        construction_radius,
        ..
    } = surface
    else {
        return None;
    };
    let (center, direction_x, direction_y, axis, radius) = (
        coordinates(*center),
        components(frame.reference()),
        components(direction_y),
        components(frame.axis()),
        radius.get(),
    );
    let parameter = parameter.get();
    let chart_scale = pcurve.chart_scale.get();
    let u = match pcurve.reflected {
        Some((direction, t_bounds)) => {
            if parameter < t_bounds.lower() || parameter > t_bounds.upper() {
                return None;
            }
            pcurve.chart_shift.get() + direction.get() * parameter
        }
        None => {
            if parameter < pcurve.u_bounds.lower() || parameter > pcurve.u_bounds.upper() {
                return None;
            }
            parameter
        }
    };
    if !u.is_finite() || chart_scale != construction_radius.get() {
        return None;
    }
    let azimuth = u / chart_scale;
    let phase = pcurve.chart_shift.get() / chart_scale + pcurve.phase.get();
    let latitude = (pcurve.slope.get() * (azimuth - phase).cos()).atan();
    let cos_latitude = latitude.cos();
    let sin_latitude = latitude.sin();
    let cos_azimuth = azimuth.cos();
    let sin_azimuth = azimuth.sin();
    let point = [
        center[0]
            + radius
                * (cos_latitude * (cos_azimuth * direction_x[0] + sin_azimuth * direction_y[0])
                    + sin_latitude * axis[0]),
        center[1]
            + radius
                * (cos_latitude * (cos_azimuth * direction_x[1] + sin_azimuth * direction_y[1])
                    + sin_latitude * axis[1]),
        center[2]
            + radius
                * (cos_latitude * (cos_azimuth * direction_x[2] + sin_azimuth * direction_y[2])
                    + sin_latitude * axis[2]),
    ];
    FinitePoint3::new(Point3::from(point))
}

fn circle_pcurves_from_frames(
    bytes: &[u8],
    frames: &[ObjectFrame],
    stations: &HashMap<u32, Vec<FiniteReal>>,
) -> Vec<B5Pcurve> {
    let mut pcurves = Vec::new();
    for frame in frames {
        if frame.family != 0xb5 || frame.class != 0x19 {
            continue;
        }
        let Some(payload) = frame_payload(bytes, frame) else {
            continue;
        };
        let record = B5Record {
            offset: frame.start,
            family: 0xb5,
            class: 0x19,
            object_id: frame.object_id,
            payload: payload.to_vec(),
        };
        let stations = stations
            .get(&frame.object_id)
            .map_or(&[][..], Vec::as_slice);
        if let Some(pcurve) = parse_circle_pcurve(&record, stations) {
            pcurves.push(pcurve);
        }
    }
    pcurves
}

/// Read a line pcurve. The line has no end: a vertex station outside the stored
/// interval widens it.
fn parse_line_pcurve(record: &B5Record, stations: &[FiniteReal]) -> Option<B5Pcurve> {
    let line = parse_line_pcurve_fields(record)?;
    let mut range = line.range;
    for &station in stations {
        if parameter_in_occurrence_domain(station, line.range).is_some() {
            continue;
        }
        if station < range[0] {
            range[0] = station;
        } else if station > range[1] {
            range[1] = station;
        }
    }
    let point = |parameter: FiniteReal| {
        FiniteVector::new(
            [0, 1].map(|axis| line.origin[axis] + parameter.get() * line.direction[axis]),
        )
    };
    Some(B5Pcurve {
        object_id: record.object_id,
        surface: line.surface,
        degree: 1,
        distinct_knots: range.to_vec(),
        multiplicities: vec![2, 2],
        control_points: vec![point(range[0])?, point(range[1])?],
        weights: None,
        parameter_range: None,
        parameterization: B5PcurveParameterization::Native,
        class_21_suffix_scalar: None,
        lifted_endpoints: None,
    })
}

struct LinePcurve {
    surface: u32,
    origin: [f64; 2],
    direction: [f64; 2],
    range: [FiniteReal; 2],
}

fn parse_line_pcurve_fields(record: &B5Record) -> Option<LinePcurve> {
    if record.family != 0xb5 || record.class != 0x18 || record.payload.first() != Some(&0x81) {
        return None;
    }
    let mut position = 1;
    let surface = wire::tokens::object_ref(&record.payload, &mut position)?;
    let mode = *record.payload.get(position)?;
    position += 1;
    let (origin, direction, range) = match mode {
        0x01 if record.payload.len() == position.checked_add(48)? => {
            let [u, v, du, dv, start, end] = read_f64_array::<6>(&record.payload, position)?;
            ([u.get(), v.get()], [du.get(), dv.get()], [start, end])
        }
        0x05 if record.payload.len() == position.checked_add(24)? => {
            let [constant, start, end] = read_f64_array::<3>(&record.payload, position)?;
            ([constant.get(), 0.0], [0.0, 1.0], [start, end])
        }
        0x09 if record.payload.len() == position.checked_add(24)? => {
            let [constant, start, end] = read_f64_array::<3>(&record.payload, position)?;
            ([0.0, constant.get()], [1.0, 0.0], [start, end])
        }
        _ => return None,
    };
    (direction != [0.0, 0.0] && range[0] < range[1]).then_some(LinePcurve {
        surface,
        origin,
        direction,
        range,
    })
}

#[cfg(test)]
fn records(bytes: &[u8]) -> Vec<B5Record> {
    let frames = object_stream_frames(bytes).collect::<Vec<_>>();
    records_from_frames(bytes, &frames, None)
}

/// Dependency-admission fixpoint with an optional local work budget.
///
/// The dependency candidates are indexed once by object identity. Earlier
/// passes rescanned every frame for every newly discovered dependency, which
/// made a large population spend its bounded work slice on repeated scans
/// before the selected topology graph could be parsed.
fn records_from_frames(
    bytes: &[u8],
    frames: &[ObjectFrame],
    budget: Option<&WorkBudget>,
) -> Vec<B5Record> {
    let (mut records, candidates) = framed_records_and_dependency_candidates(bytes, frames, budget);
    admit_dependency_records(bytes, &mut records, &candidates, budget)
}

/// Materialize one already-indexed topology population.
///
/// Each materialized topology record and each admitted dependency in the
/// closure fixpoint spends one unit of the local work budget.
fn records_from_indexed_frames(
    bytes: &[u8],
    frames: &[ObjectFrame],
    budget: Option<&WorkBudget>,
) -> Option<Vec<B5Record>> {
    let (mut records, candidates) =
        indexed_topology_records_and_dependency_candidates(bytes, frames, budget)?;
    let records = admit_dependency_records(bytes, &mut records, &candidates, budget);
    if budget.is_some_and(WorkBudget::exhausted) {
        None
    } else {
        Some(records)
    }
}

fn admit_dependency_records(
    bytes: &[u8],
    records: &mut Vec<B5Record>,
    candidates: &DependencyCandidates,
    budget: Option<&WorkBudget>,
) -> Vec<B5Record> {
    let mut existing = HashSet::new();
    let mut pending = HashSet::new();
    for record in records.iter() {
        existing.insert(record.object_id);
    }
    for record in records.iter() {
        for reference in record_references(record) {
            if !existing.contains(&reference)
                && candidates.get(&reference).is_some_and(Option::is_some)
            {
                pending.insert(reference);
            }
        }
    }
    let mut admitted = HashSet::new();
    loop {
        pending.retain(|object_id| !existing.contains(object_id) && !admitted.contains(object_id));
        if pending.is_empty() {
            break;
        }
        if budget.is_some_and(|budget| !budget.charge_by(pending.len())) {
            break;
        }
        let mut found = Vec::new();
        for object_id in &pending {
            if let Some(frame) = candidates.get(object_id).and_then(Option::as_ref) {
                if frame_payload(bytes, frame).is_some() {
                    found.push(*frame);
                }
            }
        }
        if found.is_empty() {
            break;
        }
        found.sort_unstable_by_key(|left| left.start);
        pending.clear();
        for frame in found {
            let Some(candidate) = record_from_frame(bytes, &frame) else {
                continue;
            };
            admitted.insert(candidate.object_id);
            for reference in record_references(&candidate) {
                if !existing.contains(&reference)
                    && !admitted.contains(&reference)
                    && candidates.get(&reference).is_some_and(Option::is_some)
                {
                    pending.insert(reference);
                }
            }
            records.push(candidate);
        }
    }
    std::mem::take(records)
}

/// Build the topology records and the exact dependency index in one frame
/// pass. The two views used to scan the same frame slice independently, which
/// spent the bounded selection budget twice before dependency closure began.
fn framed_records_and_dependency_candidates(
    bytes: &[u8],
    frames: &[ObjectFrame],
    budget: Option<&WorkBudget>,
) -> (Vec<B5Record>, DependencyCandidates) {
    if budget.is_some_and(|budget| !budget.charge_by(frames.len())) {
        return (Vec::new(), HashMap::new());
    }

    let mut records = Vec::<(usize, B5Record)>::new();
    let mut seen = HashMap::<u32, ObjectFrame>::new();
    let mut candidates = DependencyCandidates::with_capacity(frames.len());
    for frame in frames {
        if is_reference_dependency_class(frame.family, frame.class)
            && frame_payload(bytes, frame).is_some()
        {
            if let Some(slot) = candidates.get_mut(&frame.object_id) {
                if slot
                    .as_ref()
                    .is_some_and(|existing| !same_object_frame(bytes, existing, frame))
                {
                    *slot = None;
                }
            } else {
                candidates.insert(frame.object_id, Some(*frame));
            }
        }
        if !((frame.family == 0xb5 && is_topology_class(frame.class))
            || (frame.family == 0xa8 && matches!(frame.class, 0x34 | 0x62)))
        {
            continue;
        }
        if let Some(previous) = seen.get(&frame.object_id) {
            if previous.class == frame.class {
                let left = frame_payload(bytes, previous);
                let right = frame_payload(bytes, frame);

                if left == right {
                    continue;
                }
            }
        }
        let Some(record) = record_from_frame(bytes, frame) else {
            continue;
        };
        seen.insert(frame.object_id, *frame);
        records.push((frame.end, record));
    }
    records.sort_unstable_by(|(left_end, left), (right_end, right)| {
        left_end
            .cmp(right_end)
            .then_with(|| right.offset.cmp(&left.offset))
    });
    let mut ordered = Vec::new();
    for (_, record) in records {
        ordered.push(record);
    }
    (ordered, candidates)
}

/// Build topology records and dependency candidates from an existing frame
/// index without charging a second frame walk. Candidate identity conflicts
/// remain ambiguous until the dependency is requested.
fn indexed_topology_records_and_dependency_candidates(
    bytes: &[u8],
    frames: &[ObjectFrame],
    budget: Option<&WorkBudget>,
) -> Option<(Vec<B5Record>, DependencyCandidates)> {
    let mut records = Vec::<(usize, B5Record)>::new();
    let mut seen = HashMap::<u32, ObjectFrame>::new();
    let mut candidates = DependencyCandidates::new();
    for frame in frames {
        if is_reference_dependency_class(frame.family, frame.class)
            && frame_payload(bytes, frame).is_some()
        {
            if let Some(slot) = candidates.get_mut(&frame.object_id) {
                if slot
                    .as_ref()
                    .is_some_and(|existing| !same_object_frame(bytes, existing, frame))
                {
                    *slot = None;
                }
            } else {
                candidates.insert(frame.object_id, Some(*frame));
            }
        }
        if !((frame.family == 0xb5 && is_topology_class(frame.class))
            || (frame.family == 0xa8 && matches!(frame.class, 0x34 | 0x62)))
        {
            continue;
        }
        if budget.is_some_and(|budget| !budget.charge()) {
            return None;
        }
        if let Some(previous) = seen.get(&frame.object_id) {
            if previous.class == frame.class {
                let left = frame_payload(bytes, previous);
                let right = frame_payload(bytes, frame);

                if left == right {
                    continue;
                }
            }
        }
        let record = record_from_frame(bytes, frame)?;
        seen.insert(frame.object_id, *frame);
        records.push((frame.end, record));
    }
    records.sort_unstable_by(|(left_end, left), (right_end, right)| {
        left_end
            .cmp(right_end)
            .then_with(|| right.offset.cmp(&left.offset))
    });
    let mut ordered = Vec::new();
    for (_, record) in records {
        ordered.push(record);
    }
    Some((ordered, candidates))
}

pub(super) fn same_object_frame(bytes: &[u8], left: &ObjectFrame, right: &ObjectFrame) -> bool {
    left.family == right.family
        && left.class == right.class
        && bytes
            .get(left.start..left.end)
            .zip(bytes.get(right.start..right.end))
            .is_some_and(|(left, right)| left == right)
}

fn frame_payload<'a>(bytes: &'a [u8], frame: &ObjectFrame) -> Option<&'a [u8]> {
    let header = match (frame.family, *bytes.get(frame.start)?) {
        (0xa8, _) => 11,
        (_, WORD_LEAD) => 10,
        _ => 8,
    };
    bytes.get(frame.start.checked_add(header)?..frame.end)
}

fn record_from_frame(bytes: &[u8], frame: &ObjectFrame) -> Option<B5Record> {
    if !record_from_frame_accepts(bytes, frame) {
        return None;
    }
    let payload = frame_payload(bytes, frame)?;
    Some(B5Record {
        offset: frame.start,
        family: frame.family,
        class: frame.class,
        object_id: frame.object_id,
        payload: payload.to_vec(),
    })
}

#[cfg(test)]
fn framed_records(bytes: &[u8], frames: &[ObjectFrame]) -> Vec<B5Record> {
    let mut records = Vec::new();
    let mut seen = HashMap::<u32, (u8, Vec<u8>)>::new();
    for ObjectFrame {
        start,
        end,
        family,
        class,
        object_id,
    } in frames.iter().copied()
    {
        if !((family == 0xb5 && is_topology_class(class))
            || (family == 0xa8 && matches!(class, 0x34 | 0x62)))
        {
            continue;
        }
        let frame = ObjectFrame {
            start,
            end,
            family,
            class,
            object_id,
        };
        let Some(record) = record_from_frame(bytes, &frame) else {
            continue;
        };
        if seen
            .get(&object_id)
            .is_some_and(|(seen_class, seen_payload)| {
                *seen_class == record.class && *seen_payload == record.payload
            })
        {
            continue;
        }
        seen.insert(object_id, (record.class, record.payload.clone()));
        records.push((end, record));
    }
    // Preserve the historical child-before-wrapper order for records nested in
    // an A8 frame while retaining the walker's bounded admission rules.
    records.sort_unstable_by(|(left_end, left), (right_end, right)| {
        left_end
            .cmp(right_end)
            .then_with(|| right.offset.cmp(&left.offset))
    });
    records.into_iter().map(|(_, record)| record).collect()
}

/// Return complete byte ranges for length-closed object-stream records.
pub(in crate::families) fn framed_ranges(bytes: &[u8]) -> impl Iterator<Item = Range<usize>> + '_ {
    object_stream_frames(bytes).map(|frame| frame.start..frame.end)
}

struct ObjectFrames<'a> {
    bytes: &'a [u8],
    position: usize,
    /// The position is the end of a frame.
    joined: bool,
    child: Option<(usize, usize, usize)>,
}

impl Iterator for ObjectFrames<'_> {
    type Item = ObjectFrame;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some((start, end, position)) = self.child {
                let child = &self.bytes[start..end];
                let relative = position - start;
                if relative
                    .checked_add(8)
                    .is_some_and(|next| next <= child.len())
                {
                    if let Some((frame_end, family, class, object_id)) =
                        object_frame(child, relative)
                    {
                        if family == 0xb5 {
                            self.child = Some((start, end, start + frame_end));
                            return Some(ObjectFrame {
                                start: position,
                                end: start + frame_end,
                                family,
                                class,
                                object_id,
                            });
                        }
                    }
                }
                self.child = None;
            }
            let joined = std::mem::take(&mut self.joined)
                .then(|| after_coordinates(self.bytes, self.position))
                .filter(|&position| object_frame(self.bytes, position).is_some());
            let position = if let Some(position) = joined {
                position
            } else {
                crate::families::a5a8::records::next_flagged_object_start(
                    self.bytes,
                    self.position,
                    self.bytes.len(),
                )?
            };
            self.position = position;
            let Some((end, family, class, object_id)) = object_frame(self.bytes, position) else {
                self.position += 1;
                continue;
            };
            match family {
                0xa8 => {
                    self.position = end;
                    if let Some(child_start) =
                        crate::families::a5a8::records::a8_nested_b5_run_start(
                            self.bytes, position, end,
                        )
                    {
                        self.child = Some((child_start, end, child_start));
                    }
                }
                0xb5 => self.position = end,
                _ => {
                    self.position += 1;
                    continue;
                }
            }
            self.joined = true;
            return Some(ObjectFrame {
                start: position,
                end,
                family,
                class,
                object_id,
            });
        }
    }
}

/// Scan frames without allocating a frame index.
pub(in crate::families) fn object_stream_frames(
    bytes: &[u8],
) -> impl Iterator<Item = ObjectFrame> + '_ {
    ObjectFrames {
        bytes,
        position: 0,
        joined: false,
        child: None,
    }
}

pub(in crate::families) fn collect_object_stream_frames(bytes: &[u8]) -> Vec<ObjectFrame> {
    object_stream_frames(bytes).collect::<Vec<_>>()
}

/// The end of the complete coordinate allocations that start at `position`.
fn after_coordinates(bytes: &[u8], mut position: usize) -> usize {
    while let Some(end) = position.checked_add(15).filter(|&end| {
        bytes.get(position..end).is_some_and(|row| {
            crate::wire::records::scan_vertex_record_ranges(row).eq(std::iter::once(0..15))
        })
    }) {
        position = end;
    }
    position
}

/// Return maximal contiguous top-level A8/B5 object-frame runs.
fn object_stream_run_ranges(bytes: &[u8]) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut position = 0usize;
    while position + 8 <= bytes.len() {
        let Some((end, _, _, _)) = object_frame(bytes, position) else {
            position += 1;
            let Some(next) = crate::families::a5a8::records::next_flagged_object_start(
                bytes,
                position,
                bytes.len(),
            ) else {
                break;
            };
            position = next;
            continue;
        };
        let start = position;
        position = end;
        loop {
            position = after_coordinates(bytes, position);
            let Some((end, _, _, _)) = object_frame(bytes, position) else {
                break;
            };
            position = end;
        }
        ranges.push(start..position);
    }
    ranges
}

/// Return runs that declare at least one face or loop topology root.
#[cfg(test)]
fn topology_root_run_ranges(bytes: &[u8]) -> Vec<Range<usize>> {
    let runs = object_stream_run_ranges(bytes);
    topology_root_run_ranges_from_runs(bytes, &runs)
}

fn topology_root_run_ranges_from_runs(bytes: &[u8], runs: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut roots = Vec::new();
    for range in runs {
        if object_stream_frames(&bytes[range.clone()]).any(is_topology_root_frame) {
            roots.push(range.clone());
        }
    }
    roots
}

/// Flag bit of a class-`5f` face that bounds a datum plane.
const DATUM_FACE_FLAG: u8 = 0x80;

/// Classes of the frames that precede the class-`5b` group of an axis system:
/// its three planes, then its three axes.
pub(in crate::families) const AXIS_SYSTEM_CARRIERS: [u8; 6] = [0x27, 0x27, 0x27, 0x0e, 0x0e, 0x0e];

/// Whether `faces`, the members of a class-`61` sheet, are the coordinate
/// planes of an axis system: `planes` are the first three carriers before the
/// group of the sheet, and each of them is the surface of one face.
pub(in crate::families) fn one_face_on_each_plane<Plane, Face>(
    planes: &[Plane; 3],
    faces: &[Face],
    mut lies_on: impl FnMut(&Face, &Plane) -> bool,
) -> bool {
    faces.len() == planes.len()
        && planes
            .iter()
            .all(|plane| faces.iter().filter(|face| lies_on(face, plane)).count() == 1)
}

/// The class-`5f` face of `frame`.
fn frame_face(stream: &[u8], frame: &ObjectFrame) -> Option<B5FaceRecord> {
    if frame.family != 0xb5 || frame.class != 0x5f {
        return None;
    }
    parse_face_payload(frame.object_id, frame_payload(stream, frame)?)
}

/// The face and surface identities of the axis systems in `frames`, or `None`
/// when `budget` ends.
fn axis_system_faces(
    stream: &[u8],
    frames: &[ObjectFrame],
    budget: Option<&WorkBudget>,
) -> Option<HashSet<(u32, u32)>> {
    let affords = |work: usize| budget.is_none_or(|budget| budget.charge_by(work));
    let members = |frame: &ObjectFrame| leading_references(frame_payload(stream, frame)?);
    let mut groups = Vec::new();
    for (index, frame) in frames.iter().enumerate() {
        if frame.family != 0xb5 || frame.class != 0x5b {
            continue;
        }
        let Some(carriers) = index
            .checked_sub(AXIS_SYSTEM_CARRIERS.len())
            .and_then(|start| frames.get(start..index))
        else {
            continue;
        };
        if carriers
            .iter()
            .map(|carrier| carrier.class)
            .eq(AXIS_SYSTEM_CARRIERS)
        {
            let planes = [0, 1, 2].map(|plane: usize| carriers[plane].object_id);
            groups.push((frame, planes));
        }
    }
    let mut axis_faces = HashSet::new();
    if groups.is_empty() {
        return Some(axis_faces);
    }
    if !affords(frames.len()) {
        return None;
    }
    let mut sheets = HashMap::<u32, Vec<Vec<u32>>>::new();
    let mut supports = HashSet::new();
    for frame in frames {
        if let Some(face) = frame_face(stream, frame) {
            supports.extend(
                face.references
                    .first()
                    .map(|&plane| (face.object_id, plane)),
            );
        } else if frame.family == 0xb5 && frame.class == 0x61 {
            if let Some(faces) = members(frame) {
                sheets.entry(frame.object_id).or_default().push(faces);
            }
        }
    }
    for (group, planes) in groups {
        for sheet in members(group).unwrap_or_default() {
            for faces in sheets.get(&sheet).into_iter().flatten() {
                if !affords(1) {
                    return None;
                }
                let on_plane = |&face: &u32, &plane: &u32| supports.contains(&(face, plane));
                if one_face_on_each_plane(&planes, faces, on_plane) {
                    axis_faces.extend(
                        faces
                            .iter()
                            .flat_map(|&face| planes.map(|plane| (face, plane))),
                    );
                }
            }
        }
    }
    Some(axis_faces)
}

/// Drop the faces of datum planes and axis systems from the frames of
/// `stream`, with the loops that bound them. Return the object ids of those
/// faces, or `None` when `budget` ends.
fn retain_result_faces(
    stream: &[u8],
    frames: &mut Vec<ObjectFrame>,
    budget: Option<&WorkBudget>,
) -> Option<HashSet<u32>> {
    let axis_faces = axis_system_faces(stream, frames, budget)?;
    let mut dropped = HashSet::new();
    let mut dropped_ids = HashSet::new();
    let mut loops = HashSet::new();
    for frame in frames.iter() {
        let Some(face) = frame_face(stream, frame) else {
            continue;
        };
        let Some((&surface, bounds)) = face.references.split_first() else {
            continue;
        };
        if stream
            .get(frame.start + 1)
            .is_some_and(|flag| flag & DATUM_FACE_FLAG != 0)
            || axis_faces.contains(&(frame.object_id, surface))
        {
            dropped.insert(frame.start);
            dropped_ids.insert(frame.object_id);
            loops.extend(bounds.iter().copied());
        }
    }
    if !dropped.is_empty() {
        frames.retain(|frame| {
            let loop_of_dropped = frame.class == 0x62 && loops.contains(&frame.object_id);
            !dropped.contains(&frame.start) && !loop_of_dropped
        });
    }
    Some(dropped_ids)
}

/// The counted references that start a payload.
fn leading_references(payload: &[u8]) -> Option<Vec<u32>> {
    let mut position = 0;
    let count = counted_cardinality(payload, &mut position)?;
    (0..count)
        .map(|_| wire::tokens::object_ref(payload, &mut position))
        .collect()
}

fn is_topology_root_frame(frame: ObjectFrame) -> bool {
    (frame.family == 0xb5 && frame.class == 0x5f)
        || ((frame.family == 0xb5 || frame.family == 0xa8) && frame.class == 0x62)
}

fn is_valid_topology_root_frame(stream: &[u8], frame: ObjectFrame) -> bool {
    if frame.family == 0xb5 && frame.class == 0x5f {
        return frame_payload(stream, &frame)
            .is_some_and(|payload| parse_face_payload(frame.object_id, payload).is_some());
    }
    is_topology_root_frame(frame)
}

/// Partition one logical stream into independently resolved object populations.
pub(in crate::families) fn object_stream_populations<'stream>(
    stream: &'stream [u8],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Vec<std::borrow::Cow<'stream, [u8]>> {
    let mut stream_populations = StreamPopulations::new(stream);
    let topology_runs = topology_root_run_ranges_from_runs(stream, &stream_populations.runs);
    let mut owned_populations = HashMap::new();
    let mut claimed_isolated_ids = HashSet::new();
    for range in &topology_runs {
        let mut root_ids = HashSet::new();

        for frame in object_stream_frames(&stream[range.clone()]) {
            root_ids.insert(frame.object_id);
        }
        let population = stream_populations.population(range.clone());

        for frame in object_stream_frames(&population) {
            if !root_ids.contains(&frame.object_id) {
                claimed_isolated_ids.insert(frame.object_id);
            }
        }
        owned_populations.insert(range.start, population);
    }
    refusal.push_b5_population_bounded(stream_populations.bounded_runs);
    let mut populations = Vec::new();
    for range in stream_populations.runs {
        if let Some(population) = owned_populations.remove(&range.start) {
            populations.push(population);
            continue;
        }
        let claimed =
            object_frame(stream, range.start).is_some_and(|(end, family, class, object_id)| {
                end == range.end
                    && is_referenced_geometry_class(family, class)
                    && claimed_isolated_ids.contains(&object_id)
            });
        if !claimed {
            let population = std::borrow::Cow::Borrowed(&stream[range]);
            populations.push(population);
        }
    }
    populations
}

/// Unique object population selected across reconstructed logical streams.
pub(in crate::families) enum ObjectStreamSelection {
    /// Work budget ran out before a population could be chosen.
    Exhausted {
        /// Number of object runs observed before exhaustion.
        run_count: usize,
    },
    /// No unique topology-root (or unique unrooted) run.
    Unselected {
        /// Number of object runs in the reconstructed streams.
        run_count: usize,
        /// Records scanned across every run for census.
        census_records: Vec<B5Record>,
    },
    /// One topology-root population, or the unique unrooted run.
    Selected {
        /// Bytes of the selected run, with isolated referenced geometry appended.
        source: Vec<u8>,
        /// Frames of the selected population, rebased to `source`.
        frames: Vec<ObjectFrame>,
        /// Records of the selected population, rebased to `source`.
        records: Vec<B5Record>,
        /// Bodies that the visible-body list selects in the population.
        groups: Vec<B5BodyGroup>,
        /// Closed class-`5b` body groups omitted because the visible-body list does not name them.
        excluded_groups: usize,
        /// Records scanned across every run for census.
        census_records: Vec<B5Record>,
        /// Number of object runs in the reconstructed streams.
        run_count: usize,
    },
}

#[cfg(test)]
impl ObjectStreamSelection {
    pub(in crate::families) fn run_count(&self) -> usize {
        match self {
            Self::Exhausted { run_count }
            | Self::Unselected { run_count, .. }
            | Self::Selected { run_count, .. } => *run_count,
        }
    }

    pub(in crate::families) fn selected(&self) -> bool {
        matches!(self, Self::Selected { .. })
    }

    pub(in crate::families) fn exhausted(&self) -> bool {
        matches!(self, Self::Exhausted { .. })
    }

    pub(in crate::families) fn source(&self) -> &[u8] {
        match self {
            Self::Selected { source, .. } => source,
            Self::Exhausted { .. } | Self::Unselected { .. } => &[],
        }
    }

    pub(in crate::families) fn records(&self) -> &[B5Record] {
        match self {
            Self::Selected { records, .. } => records,
            Self::Exhausted { .. } | Self::Unselected { .. } => &[],
        }
    }

    fn census_records(&self) -> &[B5Record] {
        match self {
            Self::Selected { census_records, .. } | Self::Unselected { census_records, .. } => {
                census_records
            }
            Self::Exhausted { .. } => &[],
        }
    }
}

struct IndexedObjectRun {
    stream_index: usize,
    range: Range<usize>,
    frame_range: Range<usize>,
    topology: bool,
}

/// Select one topology-root population, or one unrooted run when it is the
/// only object run in the reconstructed logical streams. The faces of datum
/// planes and axis systems are in no population and in no census.
///
/// Between several topology-root runs, the run that holds a group of `shown`
/// is the population.
pub(in crate::families) fn select_object_stream_population(
    streams: &[impl AsRef<[u8]>],
    shown: &HashSet<u32>,
    budget: Option<&WorkBudget>,
) -> ObjectStreamSelection {
    let mut stream_ranges = Vec::new();
    for stream in streams {
        let stream = stream.as_ref();
        stream_ranges.push(object_stream_run_ranges(stream));
    }
    let run_count = stream_ranges.iter().map(Vec::len).sum();
    let exhausted = || ObjectStreamSelection::Exhausted { run_count };
    let mut stream_frames = Vec::new();
    let mut stream_datum_faces = Vec::new();

    let mut runs = Vec::new();
    for (stream_index, (stream, ranges)) in streams.iter().zip(stream_ranges).enumerate() {
        let stream = stream.as_ref();
        let mut frames = collect_object_stream_frames(stream);
        if budget.is_some_and(|budget| !budget.charge_by(frames.len())) {
            return exhausted();
        }
        let Some(datum_faces) = retain_result_faces(stream, &mut frames, budget) else {
            return exhausted();
        };
        stream_datum_faces.push(datum_faces);
        let mut frame_cursor = 0;
        for range in ranges {
            while frame_cursor < frames.len() && frames[frame_cursor].start < range.start {
                frame_cursor += 1;
            }
            let frame_start = frame_cursor;
            while frame_cursor < frames.len() && frames[frame_cursor].end <= range.end {
                frame_cursor += 1;
            }
            let frame_range = frame_start..frame_cursor;
            let topology = frames[frame_range.clone()]
                .iter()
                .copied()
                .any(|frame| is_valid_topology_root_frame(stream, frame));
            runs.push(IndexedObjectRun {
                stream_index,
                range,
                frame_range,
                topology,
            });
        }
        stream_frames.push(frames);
    }
    let mut topology_runs = Vec::new();
    for (index, run) in runs.iter().enumerate() {
        if run.topology {
            topology_runs.push(index);
        }
    }
    let run_frames =
        |run: &IndexedObjectRun| &stream_frames[run.stream_index][run.frame_range.clone()];
    let selected_run = match topology_runs.as_slice() {
        [index] => Some((*index, true)),
        [] if runs.len() == 1 => Some((0, false)),
        _ => {
            let mut shown_runs = topology_runs
                .iter()
                .filter(|&&index| body_groups::holds_group(run_frames(&runs[index]), shown));
            shown_runs
                .next()
                .filter(|_| shown_runs.next().is_none())
                .map(|&index| (index, true))
        }
    };
    let Some((selected_index, topology)) = selected_run else {
        let mut census_records = Vec::new();
        for run in &runs {
            let frames = run_frames(run);
            let records = records_from_frames(streams[run.stream_index].as_ref(), frames, budget);
            if budget.is_some_and(WorkBudget::exhausted) {
                return exhausted();
            }

            census_records.extend(records);
        }
        return ObjectStreamSelection::Unselected {
            run_count,
            census_records,
        };
    };
    let selected = &runs[selected_index];
    let selected_stream = streams[selected.stream_index].as_ref();
    let selected_frames = run_frames(selected);
    let Some(selected_records) =
        records_from_indexed_frames(selected_stream, selected_frames, budget)
    else {
        return exhausted();
    };
    let mut census_records = Vec::new();
    for record in &selected_records {
        let payload = record.payload.clone();
        census_records.push(B5Record {
            offset: record.offset,
            family: record.family,
            class: record.class,
            object_id: record.object_id,
            payload,
        });
    }
    for (index, run) in runs.iter().enumerate() {
        if index == selected_index {
            continue;
        }
        let frames = run_frames(run);
        let records = records_from_frames(streams[run.stream_index].as_ref(), frames, budget);
        if budget.is_some_and(WorkBudget::exhausted) {
            return exhausted();
        }

        census_records.extend(records);
    }
    let groups = body_groups::body_groups(
        selected_stream,
        selected_frames,
        &stream_datum_faces[selected.stream_index],
        shown,
    );
    let mut source = selected_stream[selected.range.clone()].to_vec();
    let mut frames = Vec::new();
    for frame in selected_frames {
        let mut frame = *frame;
        frame.start -= selected.range.start;
        frame.end -= selected.range.start;
        frames.push(frame);
    }
    let mut records = selected_records;
    for record in &mut records {
        record.offset -= selected.range.start;
    }
    if topology {
        let referenced = topology_surface_references(&records);
        let mut owned_ids = HashSet::new();
        for record in &records {
            owned_ids.insert(record.object_id);
        }
        let mut isolated = HashMap::<u32, Option<usize>>::new();
        for (index, run) in runs.iter().enumerate() {
            if index == selected_index || run.stream_index != selected.stream_index {
                continue;
            }
            let stream = streams[run.stream_index].as_ref();
            let Some((end, family, class, object_id)) = object_frame(stream, run.range.start)
            else {
                continue;
            };
            if end != run.range.end
                || owned_ids.contains(&object_id)
                || !referenced.contains(&object_id)
                || !is_referenced_geometry_class(family, class)
            {
                continue;
            }

            isolated
                .entry(object_id)
                .and_modify(|stored| {
                    if stored.is_some_and(|stored| {
                        let stored = &runs[stored];
                        streams[stored.stream_index].as_ref()[stored.range.clone()]
                            != stream[run.range.clone()]
                    }) {
                        *stored = None;
                    }
                })
                .or_insert(Some(index));
        }
        let mut isolated_values = Vec::new();
        for value in isolated.into_values().flatten() {
            isolated_values.push(value);
        }
        let mut isolated = isolated_values;
        isolated.sort_unstable_by(|left, right| {
            let left_run = &runs[*left];
            let right_run = &runs[*right];
            (left_run.stream_index, left_run.range.start)
                .cmp(&(right_run.stream_index, right_run.range.start))
        });
        for index in isolated {
            let run = &runs[index];
            let stream = streams[run.stream_index].as_ref();
            let run_frames = run_frames(run);
            let destination = source.len();
            source.extend_from_slice(&stream[run.range.clone()]);
            for frame in run_frames {
                let mut frame = *frame;
                frame.start = destination + frame.start - run.range.start;
                frame.end = destination + frame.end - run.range.start;
                frames.push(frame);
            }
        }
        if source.len() != selected.range.len() {
            records = records_from_frames(&source, &frames, None);
        }
    }
    ObjectStreamSelection::Selected {
        source,
        frames,
        records,
        groups: groups.groups,
        excluded_groups: groups.excluded,
        census_records,
        run_count,
    }
}

/// Attached isolated-geometry bytes the topology runs of one logical stream may
/// copy into their populations, per stream byte.
// resource-cap: MAX_ATTACHED_GEOMETRY_PER_STREAM_BYTE = 4
pub(crate) const MAX_ATTACHED_GEOMETRY_PER_STREAM_BYTE: usize = 2;

/// The topology populations of one logical stream: its object runs, its
/// single-frame geometry runs by object id, and the attached bytes its
/// populations may still copy.
struct StreamPopulations<'stream> {
    stream: &'stream [u8],
    runs: Vec<Range<usize>>,
    /// An id stated by geometry runs of differing bytes maps to `None`.
    isolated: HashMap<u32, Option<Range<usize>>>,
    attach_allowance: usize,
    /// Topology runs read without their isolated geometry at the allowance.
    bounded_runs: usize,
}

impl<'stream> StreamPopulations<'stream> {
    fn new(stream: &'stream [u8]) -> Self {
        let runs = object_stream_run_ranges(stream);
        let mut isolated = HashMap::<u32, Option<Range<usize>>>::new();
        for range in &runs {
            let Some((end, frame_family, frame_class, object_id)) =
                object_frame(stream, range.start)
            else {
                continue;
            };
            if end != range.end || !is_referenced_geometry_class(frame_family, frame_class) {
                continue;
            }
            isolated
                .entry(object_id)
                .and_modify(|stored| {
                    if stored
                        .as_ref()
                        .is_some_and(|stored| stream[stored.clone()] != stream[range.clone()])
                    {
                        *stored = None;
                    }
                })
                .or_insert(Some(range.clone()));
        }
        let attach_allowance = stream
            .len()
            .checked_mul(MAX_ATTACHED_GEOMETRY_PER_STREAM_BYTE)
            .unwrap_or(stream.len());
        Self {
            stream,
            runs,
            isolated,
            attach_allowance,
            bounded_runs: 0,
        }
    }

    /// Build one topology population from its owning run and the uniquely
    /// stated geometry frames it references. A run never names its own
    /// single geometry frame: a run that references surfaces holds a face or
    /// loop root, so it is not a single geometry frame. Past the allowance the
    /// run is read alone and counted in `bounded_runs`.
    fn population(&mut self, topology_run: Range<usize>) -> std::borrow::Cow<'stream, [u8]> {
        let run = &self.stream[topology_run];
        let mut referenced = HashSet::<u32, cadmpeg_ir::index::FastBuildHasher>::default();
        for frame in object_stream_frames(run) {
            if let Some(reference) = population_surface_reference(run, &frame) {
                referenced.insert(reference);
            }
        }
        let mut owned =
            HashMap::<u32, PopulationOwner, cadmpeg_ir::index::FastBuildHasher>::default();
        if !referenced.is_empty() {
            for frame in object_stream_frames(run) {
                if !referenced.contains(&frame.object_id) {
                    continue;
                }
                let owner = owned.entry(frame.object_id).or_default();
                if population_topology_record(run, &frame) {
                    owner.topology = true;
                }
                owner.note_dependency(run, &frame);
            }
        }
        let mut isolated = Vec::new();
        for object_id in &referenced {
            if owned.get(object_id).is_some_and(|owner| owner.owns(run)) {
                continue;
            }
            if let Some(Some(range)) = self.isolated.get(object_id) {
                isolated.push(range.clone());
            }
        }
        isolated.sort_by_key(|range| range.start);

        if isolated.is_empty() {
            return std::borrow::Cow::Borrowed(run);
        }
        let attached = isolated.iter().map(ExactSizeIterator::len).sum::<usize>();
        let Some(remaining) = self.attach_allowance.checked_sub(attached) else {
            self.bounded_runs += 1;
            return std::borrow::Cow::Borrowed(run);
        };
        self.attach_allowance = remaining;
        let mut population = run.to_vec();
        for range in isolated {
            population.extend_from_slice(&self.stream[range]);
        }
        std::borrow::Cow::Owned(population)
    }
}

#[derive(Default)]
struct PopulationOwner {
    topology: bool,
    dependency: Option<ObjectFrame>,
    conflict: bool,
}

impl PopulationOwner {
    fn note_dependency(&mut self, bytes: &[u8], frame: &ObjectFrame) {
        if self.conflict
            || !is_reference_dependency_class(frame.family, frame.class)
            || frame_payload(bytes, frame).is_none()
        {
            return;
        }
        match self.dependency {
            Some(existing) if !same_object_frame(bytes, &existing, frame) => {
                self.dependency = None;
                self.conflict = true;
            }
            Some(_) => {}
            None => self.dependency = Some(*frame),
        }
    }

    fn owns(&self, bytes: &[u8]) -> bool {
        self.topology
            || self
                .dependency
                .is_some_and(|frame| record_from_frame_accepts(bytes, &frame))
    }
}

fn population_topology_record(bytes: &[u8], frame: &ObjectFrame) -> bool {
    let topology = (frame.family == 0xb5 && is_topology_class(frame.class))
        || (frame.family == 0xa8 && matches!(frame.class, 0x34 | 0x62));
    topology && record_from_frame_accepts(bytes, frame)
}

fn population_surface_reference(bytes: &[u8], frame: &ObjectFrame) -> Option<u32> {
    if !population_topology_record(bytes, frame) {
        return None;
    }
    if !matches!(frame.class, 0x5f | 0x62) {
        return None;
    }
    let payload = frame_payload(bytes, frame)?;
    let mut position = 0usize;
    let count = counted_cardinality(payload, &mut position).unwrap_or(0);
    if count == 0 {
        return None;
    }
    if frame.class == 0x5f {
        return wire::tokens::object_ref(payload, &mut position);
    }
    let mut chosen = None;
    for _ in 0..count {
        let Some(reference) = wire::tokens::object_ref(payload, &mut position) else {
            break;
        };
        chosen = Some(reference);
    }
    chosen
}

fn record_from_frame_accepts(bytes: &[u8], frame: &ObjectFrame) -> bool {
    if frame.family == 0xa8 && frame.class == 0x25 && bytes.get(frame.start + 1) != Some(&0x03) {
        return false;
    }
    frame_payload(bytes, frame).is_some()
}

fn record_references(record: &B5Record) -> impl Iterator<Item = u32> + '_ {
    let mut position = 0;
    let count = counted_cardinality(&record.payload, &mut position).unwrap_or_default();
    (0..count).map_while(move |_| wire::tokens::object_ref(&record.payload, &mut position))
}

fn topology_surface_references(records: &[B5Record]) -> HashSet<u32> {
    let mut surfaces = HashSet::new();
    for record in records {
        let reference = match record.class {
            0x5f => record_references(record).next(),
            0x62 => record_references(record).last(),
            _ => None,
        };
        if let Some(reference) = reference {
            surfaces.insert(reference);
        }
    }
    surfaces
}

fn is_referenced_geometry_class(family: u8, class: u8) -> bool {
    (family == 0xa8 && matches!(class, 0x25 | 0x32 | 0x34))
        || (family == 0xb5 && (matches!(class, 0x18..=0x21) || is_surface_class(class)))
}

fn is_reference_dependency_class(family: u8, class: u8) -> bool {
    is_referenced_geometry_class(family, class)
        || is_guide_class(family, class)
        || (family == 0xb5 && matches!(class, 0x05 | 0x06 | 0x14 | 0x23..=0x25 | 0x5d))
}

fn is_guide_class(family: u8, class: u8) -> bool {
    family == 0xa8 && class == 0x39
}

fn is_surface_class(class: u8) -> bool {
    matches!(
        class,
        0x27 | 0x28
            | 0x29
            | 0x2a
            | 0x2b
            | 0x2c
            | 0x2d
            | 0x2e
            | 0x30
            | 0x31
            | 0x34
            | 0x37
            | 0x38
            | 0x3b
            | 0x3d
            | 0x40
    )
}

fn is_opaque_surface_class(class: u8) -> bool {
    matches!(class, 0x2c | 0x2e | 0x30 | 0x37 | 0x38 | 0x3b | 0x3d | 0x40)
}

/// Lead byte of a B5 frame that stores a two-byte word after its object id.
pub(in crate::families) const WORD_LEAD: u8 = 0xb7;

/// Whether `byte` can be the first byte of an object frame.
pub(crate) fn object_frame_lead(byte: u8) -> bool {
    matches!(byte, 0xa8 | 0xb5 | WORD_LEAD)
}

/// The end, family, class, and object id of the frame at `start`. A frame with
/// a two-byte word has the family of the frame without that word.
pub(crate) fn object_frame(bytes: &[u8], start: usize) -> Option<(usize, u8, u8, u32)> {
    let class = *bytes.get(start + 2)?;
    let (family, header, length, object_id) = match (*bytes.get(start)?, *bytes.get(start + 1)?) {
        (lead @ 0xb5, 0x03 | 0x13 | 0x83 | 0x93) | (lead @ WORD_LEAD, 0x0b) => (
            0xb5,
            if lead == WORD_LEAD { 10usize } else { 8 },
            usize::from(*bytes.get(start + 3)?),
            View::u32_le_at(bytes, start + 4)?,
        ),
        (0xa8, 0x03 | 0x13 | 0x83 | 0x93) => (
            0xa8,
            11,
            usize::try_from(View::u32_le_at(bytes, start + 3)?).ok()?,
            View::u32_le_at(bytes, start + 7)?,
        ),
        _ => return None,
    };
    let end = start.checked_add(header)?.checked_add(length)?;
    (end <= bytes.len()).then_some((end, family, class, object_id))
}

fn is_topology_class(class: u8) -> bool {
    matches!(
        class,
        0x0e | 0x0f | 0x18 | 0x20 | 0x21 | 0x27 | 0x28 | 0x29 | 0x2b | 0x2d | 0x5e | 0x5f | 0x62
    )
}

fn parse_face(
    record: &B5FaceRecord,
    loops: &BTreeMap<u32, B5Loop>,
    surfaces: &BTreeMap<u32, B5Surface>,
    canonical_aliases: &mut HashMap<u32, Option<u32>>,
    surface_aliases: &BTreeMap<u32, u32>,
) -> Option<B5Face> {
    let references = &record.references;
    let &surface = references.first()?;
    if !surfaces.contains_key(&surface) {
        return None;
    }
    canonical_surface_id_cached(surface_aliases, surface, canonical_aliases)?;
    let mut loop_ids = Vec::new();
    for &reference in &references[1..] {
        if loops
            .get(&reference)
            .is_none_or(|loop_| loop_.surface != surface)
        {
            return None;
        }
        loop_ids.push(reference);
    }
    if loop_ids.is_empty() {
        return None;
    }
    Some(B5Face {
        object_id: record.object_id,
        surface,
        loops: loop_ids,
        terminal_control: record.terminal_control,
    })
}

/// Return whether a scanned object-stream record satisfies the structural
/// `b5 03 5f` face payload grammar.
pub(in crate::families) fn is_valid_face_record(record: &B5Record) -> bool {
    parse_face_record(record).is_some()
}

fn parse_face_record(record: &B5Record) -> Option<B5FaceRecord> {
    if record.class != 0x5f {
        return None;
    }
    parse_face_payload(record.object_id, &record.payload)
}

fn parse_face_payload(object_id: u32, payload: &[u8]) -> Option<B5FaceRecord> {
    if let Some(count) = payload.first().and_then(|lead| lead.checked_sub(0x80)) {
        if count == 0 {
            return None;
        }
        let mut position = 1;
        let references = (0..count)
            .map(|_| wire::tokens::object_ref(payload, &mut position))
            .collect::<Option<Vec<_>>>()?;
        let Some(&[terminal_control]) = payload.get(position..) else {
            return None;
        };
        let terminal_control = B5FramingControl::from_byte(terminal_control)?;
        Some(B5FaceRecord {
            object_id,
            references,
            terminal_control: Some(terminal_control),
        })
    } else {
        let references = uncounted_references(payload)?;
        (!references.is_empty()).then_some(B5FaceRecord {
            object_id,
            references,
            terminal_control: None,
        })
    }
}

/// Read every structurally complete face record independently of target
/// resolution.
#[cfg(test)]
fn typed_face_records(bytes: &[u8]) -> BTreeMap<u32, B5FaceRecord> {
    let frames = object_stream_frames(bytes).collect::<Vec<_>>();
    let records = records_from_frames(bytes, &frames, None);
    typed_face_records_from_records(&records)
}

pub(in crate::families) fn typed_face_records_from_records(
    records: &[B5Record],
) -> BTreeMap<u32, B5FaceRecord> {
    let mut faces = BTreeMap::new();
    for record in records {
        if let Some(face) = parse_face_record(record) {
            faces.insert(record.object_id, face);
        }
    }
    faces
}

/// Read every structurally complete loop record independently of target
/// resolution.
#[cfg(test)]
fn typed_loop_records(bytes: &[u8]) -> BTreeMap<u32, B5Loop> {
    let frames = object_stream_frames(bytes).collect::<Vec<_>>();
    let records = records_from_frames(bytes, &frames, None);
    typed_loop_records_from_records(&records)
}

pub(in crate::families) fn typed_loop_records_from_records(
    records: &[B5Record],
) -> BTreeMap<u32, B5Loop> {
    let mut loops = BTreeMap::new();
    for record in records {
        if let Some(loop_) = parse_loop_record(record) {
            loops.insert(record.object_id, loop_);
        }
    }
    loops
}

/// Read every structurally complete physical-edge record independently of
/// topology resolution.
#[cfg(test)]
fn typed_edge_records(bytes: &[u8]) -> BTreeMap<u32, B5Edge> {
    let frames = object_stream_frames(bytes).collect::<Vec<_>>();
    let records = records_from_frames(bytes, &frames, None);
    typed_edge_records_from_records(&records)
}

pub(in crate::families) fn typed_edge_records_from_records(
    records: &[B5Record],
) -> BTreeMap<u32, B5Edge> {
    let mut edges = BTreeMap::new();
    for record in records {
        if let Some(edge) = parse_edge(record) {
            edges.insert(record.object_id, edge);
        }
    }
    edges
}

/// Read every structurally complete vertex-incidence link independently of
/// topology resolution.
#[cfg(test)]
fn typed_vertex_incidence_links(bytes: &[u8]) -> BTreeMap<u32, B5VertexIncidenceLink> {
    let frames = object_stream_frames(bytes).collect::<Vec<_>>();
    let records = records_from_frames(bytes, &frames, None);
    typed_vertex_incidence_links_from_records(&records)
}

pub(in crate::families) fn typed_vertex_incidence_links_from_records(
    records: &[B5Record],
) -> BTreeMap<u32, B5VertexIncidenceLink> {
    let mut links = BTreeMap::new();
    for record in records {
        if let Some(link) = parse_vertex_incidence_link(record) {
            links.insert(record.object_id, link);
        }
    }
    links
}

/// Read every structurally complete class-`21` pcurve independently of
/// support and topology resolution.
#[cfg(test)]
fn typed_class_21_pcurves(bytes: &[u8]) -> BTreeMap<u32, B5Pcurve> {
    let frames = object_stream_frames(bytes).collect::<Vec<_>>();
    let records = records_from_frames(bytes, &frames, None);
    typed_class_21_pcurves_from_records(&records)
}

pub(in crate::families) fn typed_class_21_pcurves_from_records(
    records: &[B5Record],
) -> BTreeMap<u32, B5Pcurve> {
    let mut pcurves = BTreeMap::new();
    for record in records {
        if let Some(pcurve) = spline_pcurve::parse(record) {
            pcurves.insert(record.object_id, pcurve);
        }
    }
    pcurves
}

/// Read every structurally complete parameter incidence independently of
/// curve, edge, and topology resolution.
#[cfg(test)]
fn typed_parameter_incidences(bytes: &[u8]) -> BTreeMap<u32, B5ParameterIncidence> {
    let frames = object_stream_frames(bytes).collect::<Vec<_>>();
    let records = records_from_frames(bytes, &frames, None);
    typed_parameter_incidences_from_records(&records)
}

pub(in crate::families) fn typed_parameter_incidences_from_records(
    records: &[B5Record],
) -> BTreeMap<u32, B5ParameterIncidence> {
    let mut incidences = BTreeMap::new();
    for record in records {
        if let Some(incidence) = parameter_incidence(record) {
            incidences.insert(record.object_id, incidence);
        }
    }
    incidences
}

/// Read every structurally complete vertex-incidence roster independently of
/// member and topology resolution.
#[cfg(test)]
fn typed_vertex_incidence_rosters(bytes: &[u8]) -> BTreeMap<u32, Vec<u32>> {
    let frames = object_stream_frames(bytes).collect::<Vec<_>>();
    let records = records_from_frames(bytes, &frames, None);
    typed_vertex_incidence_rosters_from_records(&records)
}

pub(in crate::families) fn typed_vertex_incidence_rosters_from_records(
    records: &[B5Record],
) -> BTreeMap<u32, Vec<u32>> {
    let mut rosters = BTreeMap::new();
    for record in records {
        if let Some(members) = counted_references(record, 0x05) {
            rosters.insert(record.object_id, members);
        }
    }
    rosters
}

/// Read each face's leading surface reference independently of its loop grammar.
#[cfg(test)]
fn face_surface_references(bytes: &[u8]) -> Vec<(u32, u32)> {
    let frames = object_stream_frames(bytes).collect::<Vec<_>>();
    face_surface_references_from_frames(bytes, &frames)
}

pub(in crate::families) fn face_surface_references_from_frames(
    bytes: &[u8],
    frames: &[ObjectFrame],
) -> Vec<(u32, u32)> {
    let mut references = Vec::new();
    for frame in frames {
        if frame.family != 0xb5 || frame.class != 0x5f {
            continue;
        }
        let Some(payload) = frame_payload(bytes, frame) else {
            continue;
        };
        let Some(&lead) = payload.first() else {
            continue;
        };
        let mut position = usize::from(lead >= 0x80);
        if position == 1 && lead == 0x80 {
            continue;
        }
        let Some(surface) = wire::tokens::object_ref(payload, &mut position) else {
            continue;
        };
        references.push((frame.object_id, surface));
    }
    references
}

fn parse_loop(
    record: &B5Loop,
    by_id: &HashMap<u32, &B5Record>,
    parsed_pcurves: &BTreeMap<u32, B5Pcurve>,
    opaque_pcurves: &BTreeMap<u32, B5OpaquePcurve>,
    implicit_pcurves: &BTreeMap<u32, u32>,
    surfaces: &BTreeMap<u32, B5Surface>,
) -> Option<B5Loop> {
    let surface = record.surface;
    if !surfaces.contains_key(&surface) {
        return None;
    }
    for member in &record.members {
        if (parsed_pcurves
            .get(&member.pcurve)
            .is_none_or(|pcurve| pcurve.surface != surface)
            && opaque_pcurves
                .get(&member.pcurve)
                .is_none_or(|pcurve| pcurve.surface != surface)
            && implicit_pcurves.get(&member.pcurve) != Some(&surface))
            || by_id.get(&member.edge)?.class != 0x5e
        {
            return None;
        }
    }
    Some(record.clone())
}

fn parse_loop_record(record: &B5Record) -> Option<B5Loop> {
    let (references, metadata, edge_controls) = loop_references_and_metadata(record)?;
    let &surface = references.last()?;
    let pairs = &references[..references.len() - 1];
    if pairs.len() / 2 != edge_controls.len() {
        return None;
    }
    let members = pairs
        .chunks_exact(2)
        .zip(edge_controls)
        .map(|(pair, controls)| B5LoopMember {
            pcurve: pair[0],
            edge: pair[1],
            controls,
        })
        .collect::<Vec<_>>();
    Some(B5Loop {
        object_id: record.object_id,
        members,
        metadata,
        surface,
    })
}

#[cfg(test)]
fn loop_references(record: &B5Record) -> Option<Vec<u32>> {
    loop_references_and_metadata(record).map(|(references, _, _)| references)
}

fn loop_references_and_metadata(record: &B5Record) -> LoopReferencesOutput {
    if record.class != 0x62 {
        return None;
    }
    let mut position = 0;
    let count = counted_cardinality(&record.payload, &mut position)?;
    if count < 3 || count % 2 == 0 {
        return None;
    }
    let references = (0..count)
        .map(|_| wire::tokens::object_ref(&record.payload, &mut position))
        .collect::<Option<Vec<_>>>()?;
    let edge_count = (count - 1) / 2;
    if counted_cardinality(&record.payload, &mut position) != Some(edge_count) {
        return None;
    }
    let bytes = record.payload.get(position..)?;
    let (metadata, edge_controls) = loop_metadata(bytes, edge_count)?;
    Some((references, metadata, edge_controls))
}

fn loop_metadata(bytes: &[u8], edge_count: usize) -> Option<(B5LoopMetadata, Vec<[i16; 3]>)> {
    let (controls_end, framing_controls) = (|| {
        let controls_len = edge_count.checked_mul(3)?.checked_mul(2)?;
        let controls_end = 3usize.checked_add(controls_len)?;
        let framing_controls = [
            B5FramingControl::from_byte(*bytes.first()?)?,
            B5FramingControl::from_byte(*bytes.get(1)?)?,
        ];
        Some((controls_end, framing_controls))
    })()?;
    if bytes.get(2) != Some(&0x03) || controls_end > bytes.len() {
        return None;
    }
    let edge_controls = bytes[3..controls_end]
        .chunks_exact(6)
        .map(|controls| {
            let mut view = View::over_retained(controls);
            let controls = [view.i16_le()?, view.i16_le()?, view.i16_le()?];
            controls
                .iter()
                .all(|control| matches!(control, -1 | 1))
                .then_some(controls)
        })
        .collect::<Option<Vec<_>>>()?;
    let extension = (|| -> Option<_> {
        Some(match bytes.get(controls_end..)? {
            [0x01] => None,
            extended if extended.len() == b5_loop_numeric_terminal::LEN => {
                let mut controls = [0; 6];
                controls[0] = *extended.get(b5_loop_numeric_terminal::LEAD)?;
                controls[1..].copy_from_slice(extended.get(
                    b5_loop_numeric_terminal::TRAILING_CONTROLS..b5_loop_numeric_terminal::BOUNDS,
                )?);
                if controls.iter().any(|control| control % 4 != 1) || controls[5] != 0x01 {
                    return None;
                }
                let mut view = View::over_retained(extended);
                view.seek(b5_loop_numeric_terminal::SCALARS)?;
                let scalars = [
                    FiniteReal::new(view.f64_le()?)?,
                    FiniteReal::new(view.f64_le()?)?,
                    FiniteReal::new(view.f64_le()?)?,
                    FiniteReal::new(view.f64_le()?)?,
                ];
                // Canonical compact bytes preserve decoded patch-ID order.
                if (controls[1], scalars[0].get()) > (controls[3], scalars[2].get())
                    || (controls[2], scalars[1].get()) > (controls[4], scalars[3].get())
                {
                    return None;
                }
                view.seek(b5_loop_numeric_terminal::BOUNDS)?;
                let floats = [
                    view.f32_le()?,
                    view.f32_le()?,
                    view.f32_le()?,
                    view.f32_le()?,
                    view.f32_le()?,
                    view.f32_le()?,
                ];
                if floats.iter().any(|value| !value.is_finite())
                    || floats.chunks_exact(2).any(|pair| pair[0] > pair[1])
                {
                    return None;
                }
                Some(B5LoopMetadataExtension {
                    scalars,
                    controls,
                    floats,
                })
            }
            _ => return None,
        })
    })();
    let extension = extension?;
    Some((
        B5LoopMetadata {
            framing_controls,
            extension,
        },
        edge_controls,
    ))
}

fn counted_cardinality(bytes: &[u8], position: &mut usize) -> Option<usize> {
    let lead = *bytes.get(*position)?;
    if lead >= 0x80 {
        *position += 1;
        Some(usize::from(lead - 0x80))
    } else {
        usize::try_from(wire::tokens::object_ref(bytes, position)?).ok()
    }
}

fn uncounted_references(bytes: &[u8]) -> Option<Vec<u32>> {
    let mut position = 0;
    let mut references = Vec::new();
    while position < bytes.len() {
        let reference = wire::tokens::object_ref(bytes, &mut position)?;
        references.push(reference);
    }
    Some(references)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod nested_frame_work_tests {}
