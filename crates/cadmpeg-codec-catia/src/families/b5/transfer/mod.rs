// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::families::FamilyEntityAdmission;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::arc_chart::{ArcChart, CoordinateArcs};
use cadmpeg_ir::geometry::nurbs::arc::RationalArc;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    CurveGeometry, RecordBounds, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::UnknownId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FiniteReal, PositiveReal};
use cadmpeg_ir::topology::{BodyKind, IncreasingParameterInterval, Sense};
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::UnitVector3;
use cadmpeg_ir::AnnotationBuilder;

use super::graph::body_groups::B5BodyGroup;
use super::graph::{
    bounded_occurrence_range, edge_pcurve_parameters, loop_chain_closes, pcurve_nurbs_knots,
    pcurve_parameter_domain, B5ExtrusionDirectrix, B5ExtrusionSurface, B5Graph, B5OffsetSurface,
    B5Pcurve, B5PcurveParameterization, B5SupportedSurface, B5Surface,
};

mod edges;
mod faces;
mod pcurves;
pub(in crate::families) mod surfaces;
mod vertices;

use edges::{
    b5_supports_agree, b5_supports_follow_curve, b5_supports_follow_edge, merge_curve_plan,
    orient_b5_supports_to_edge,
};
use faces::{orient_loop_members, ownership_plan};
use pcurves::{
    cylinder_helix, isocurve_endpoint_parameters, lifted_curve_geometry, neutral_pcurve_point,
    nurbs_isocurve, oriented_circle_plan, oriented_line_plan, oriented_nurbs_range,
    sphere_great_circle_geometry, sphere_great_circle_pcurve,
};
use vertices::{endpoint_gate_residuals, stations_reach_vertices};

/// CATIA's object-stream on-carrier incidence tolerance, in millimetres.
const POINT_TOLERANCE: f64 = 1e-3;

/// Acceptance radius for matching one lifted support endpoint to its edge
/// endpoint.
///
/// `endpoint_gate_residuals` holds no source-stated tolerance. Every entry is an
/// evaluation residual this decoder computed from lifted pcurve geometry, and a
/// vertex with no entry produced no residual at all. The radius is therefore
/// the larger of that residual and the object-stream incidence tolerance: the
/// gate never runs tighter than the format's own incidence tolerance, and a
/// stated tolerance is never floored, because none reaches here.
fn endpoint_gate_radius(residual: Option<PositiveReal>) -> f64 {
    match residual.map(PositiveReal::get) {
        Some(residual) if residual > POINT_TOLERANCE => residual,
        _ => POINT_TOLERANCE,
    }
}

type B5Support = (u32, u32, [FiniteReal; 2]);
type B5SupportPlan = HashMap<u32, Vec<B5Support>>;

struct RevolutionPlan {
    directrix: NurbsCurve,
    axis_origin: FinitePoint3,
    axis_direction: UnitVector3,
    /// The arc along the native parameter of a circular or elliptical profile.
    profile_arc: Option<RationalArc>,
    /// The angular interval over the native angular parameter interval.
    turn: RationalArc,
    parameter_interval: [f64; 2],
}

enum SurfaceProcedure {
    Extrusion(Box<ResolvedExtrusionSurface>),
    Revolution(RevolutionPlan),
    RollingBall {
        carrier_object_id: u32,
        definition: Box<ProceduralSurfaceDefinition>,
    },
}

struct SurfacePlan {
    geometry: SurfaceGeometry,
    procedure: Option<SurfaceProcedure>,
}

/// The arcs along the native parameters of a surface.
///
/// The construction of a revolution has the parameter of its spline directrix
/// and the native angular parameter. Its solved spline has a spline parameter
/// along both.
#[derive(Clone, Copy, Default)]
pub(in crate::families) struct NativeArcs {
    profile: Option<RationalArc>,
    turn: Option<RationalArc>,
}

impl NativeArcs {
    /// The map from the native parameters to those of the construction.
    fn native_to_construction(self) -> ArcChart {
        ArcChart::new(self.profile.into(), CoordinateArcs::default())
    }

    /// The map from the parameters of the construction to those of the carrier.
    fn construction_to_carrier(self) -> ArcChart {
        ArcChart::new(CoordinateArcs::default(), self.turn.into())
    }

    /// The map from the native parameters to those of the carrier.
    fn native_to_carrier(self) -> ArcChart {
        ArcChart::new(self.profile.into(), self.turn.into())
    }
}

impl SurfacePlan {
    fn arcs(&self) -> NativeArcs {
        match &self.procedure {
            Some(SurfaceProcedure::Revolution(plan)) => NativeArcs {
                profile: plan.profile_arc,
                turn: Some(plan.turn),
            },
            _ => NativeArcs::default(),
        }
    }

    /// The carrier, unless it is unknown.
    fn known_geometry(self) -> Option<SurfaceGeometry> {
        (!matches!(
            self.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
        ))
        .then_some(self.geometry)
    }
}

#[derive(Debug, Clone, PartialEq)]
struct CurvePlan {
    geometry: CurveGeometry,
    parameter_range: Option<[f64; 2]>,
    cache_fit_tolerance: Option<cadmpeg_ir::geometry::legacy_cache::FitTolerance>,
}

#[derive(Debug, Clone, PartialEq)]
struct HelixPlan {
    definition: ProceduralCurveDefinition,
    cache: NurbsCurve,
    parameter_range: [f64; 2],
    fit_tolerance: cadmpeg_ir::geometry::legacy_cache::FitTolerance,
}

/// One body of the plan, which owns a range of face components.
struct BodyPlan {
    /// Object id of the class-`5b` group, when the graph names its groups.
    group: Option<u32>,
    kind: BodyKind,
    hidden: bool,
    components: std::ops::Range<usize>,
}

struct OwnershipPlan {
    bodies: Vec<BodyPlan>,
    face_components: Vec<usize>,
    loop_owners: HashMap<u32, usize>,
}

impl OwnershipPlan {
    fn components(&self) -> BTreeMap<usize, Vec<usize>> {
        let mut components = BTreeMap::<usize, Vec<usize>>::new();
        for (face, &component) in self.face_components.iter().enumerate() {
            components.entry(component).or_default().push(face);
        }
        components
    }

    /// Append the bodies of `other` after the bodies of `self`.
    fn append(&mut self, other: Self) {
        let faces = self.face_components.len();
        let components = self.bodies.last().map_or(0, |body| body.components.end);
        self.bodies
            .extend(other.bodies.into_iter().map(|body| BodyPlan {
                components: components + body.components.start..components + body.components.end,
                ..body
            }));
        self.face_components.extend(
            other
                .face_components
                .into_iter()
                .map(|component| components + component),
        );
        self.loop_owners.extend(
            other
                .loop_owners
                .into_iter()
                .map(|(loop_id, face)| (loop_id, faces + face)),
        );
    }
}

struct OrientedLoop {
    flipped: bool,
    members: Vec<OrientedLoopMember>,
}

#[derive(Clone, Copy)]
struct OrientedLoopMember {
    reversed: bool,
    pcurve_reversed: bool,
}

impl OrientedLoop {
    fn member_order(&self) -> impl DoubleEndedIterator<Item = usize> + '_ {
        let n = self.members.len();
        (0..n).map(move |i| if self.flipped { n - 1 - i } else { i })
    }
}

/// Cross-pass id tables and resolved geometry plans shared between the emit
/// passes. Each field is produced by [`build_plan`] and consumed by exactly the
/// passes named in its doc comment; `edge_curve_plan`, `edge_helix_plan`,
/// `edge_ids`, and `surface_plan` are drained by their consuming pass.
struct TransferPlan {
    /// Face ownership components and body kind (read by `faces`).
    ownership: OwnershipPlan,
    face_senses: Vec<Sense>,
    /// Neutral surface plans keyed by object id (drained by `surfaces`).
    surface_plan: BTreeMap<u32, SurfacePlan>,
    /// Pcurve geometry, cylinder-reparameterization flag, and native range
    /// keyed by object id (read by `pcurves` and `edges`).
    pcurve_plan: BTreeMap<u32, (PcurveGeometry, bool, [FiniteReal; 2])>,
    /// Oriented 3D curve plans keyed by edge id (drained by `edges`).
    edge_curve_plan: HashMap<u32, CurvePlan>,
    /// Cylinder helix procedural plans keyed by edge id (drained by `edges`).
    edge_helix_plan: HashMap<u32, HelixPlan>,
    /// Ordered support occurrences per edge (read by `edges`).
    edge_support_plan: B5SupportPlan,
    /// Every edge id used by a transferred loop member (drained by `edges`).
    edge_ids: BTreeSet<u32>,
    /// Solved member order and coedge senses per loop (read by `faces`).
    loop_orientation: BTreeMap<u32, OrientedLoop>,
    /// Edges whose supports reproduce the edge endpoints (read by `edges`).
    exact_support_edges: HashSet<u32>,
    /// Edges whose supports reproduce the lifted curve (read by `edges`).
    exact_support_curves: HashSet<u32>,
    /// Vertex indices referenced by a transferred edge (read by `vertices`).
    used_vertices: HashSet<usize>,
}

impl TransferPlan {
    /// Append the plan of a body that shares no edge with the bodies of `self`.
    fn append(&mut self, other: Self) {
        self.ownership.append(other.ownership);
        self.face_senses.extend(other.face_senses);
        self.surface_plan.extend(other.surface_plan);
        self.pcurve_plan.extend(other.pcurve_plan);
        self.edge_curve_plan.extend(other.edge_curve_plan);
        self.edge_helix_plan.extend(other.edge_helix_plan);
        self.edge_support_plan.extend(other.edge_support_plan);
        self.edge_ids.extend(other.edge_ids);
        self.loop_orientation.extend(other.loop_orientation);
        self.exact_support_edges.extend(other.exact_support_edges);
        self.exact_support_curves.extend(other.exact_support_curves);
        self.used_vertices.extend(other.used_vertices);
    }
}

/// Faces of the groups of a graph, by object id.
#[derive(Default)]
pub(in crate::families) struct GroupTransfer {
    pub(in crate::families) transferred: Vec<u32>,
    /// Faces of the groups that do not close alone.
    pub(in crate::families) refused: Vec<u32>,
    /// Group object ids that failed before the edge-disjointness check.
    pub(in crate::families) refused_alone: BTreeSet<u32>,
}

/// Transfer each group whose own faces, loops, and edges close as one body.
/// The graph keeps the faces and loops of the groups that transfer.
pub(in crate::families) fn transfer_groups(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    graph: &mut B5Graph,
    groups: &[&B5BodyGroup],
    payload: &UnknownId,
    refusal: &mut crate::nurbs::LaneRefusals,
    admission: &mut FamilyEntityAdmission<'_, '_>,
) -> Result<GroupTransfer, cadmpeg_core::CodecError> {
    let mut faces = std::mem::take(&mut graph.faces)
        .into_iter()
        .map(|face| (face.object_id, face))
        .collect::<HashMap<_, _>>();
    let mut loops = std::mem::take(&mut graph.loops);
    let base_chart_senses = std::mem::take(&mut graph.chart_senses);
    let mut planned: Option<TransferPlan> = None;
    let mut planned_faces = Vec::new();
    let mut planned_loops = BTreeMap::new();
    let mut planned_chart_senses = BTreeMap::new();
    let mut outcome = GroupTransfer::default();
    for group in groups {
        graph.faces = group
            .faces
            .iter()
            .filter_map(|id| faces.get(id).cloned())
            .collect();
        graph.loops = graph
            .faces
            .iter()
            .flat_map(|face| &face.loops)
            .filter_map(|id| {
                loops
                    .get_key_value(id)
                    .map(|(&key, value)| (key, value.clone()))
            })
            .collect();
        graph.chart_senses.clone_from(&group.chart_senses);
        graph.complete = group.complete && graph.faces.len() == group.faces.len() && graph.closes();
        let plan = if graph.complete {
            build_plan(admission.ctx, graph, payload, refusal)?
        } else {
            None
        };
        let Some(plan) = plan else {
            outcome.refused.extend(&group.faces);
            outcome.refused_alone.insert(group.object_id);
            continue;
        };
        if planned
            .as_ref()
            .is_some_and(|planned| !planned.edge_ids.is_disjoint(&plan.edge_ids))
        {
            outcome.refused.extend(&group.faces);
            continue;
        }
        let mut plan = plan;
        for face in &graph.faces {
            faces.remove(&face.object_id);
        }
        for loop_id in graph.loops.keys() {
            loops.remove(loop_id);
        }
        for body in &mut plan.ownership.bodies {
            body.group = Some(group.object_id);
            body.hidden = !group.shown;
            if body.kind == BodyKind::Solid && !group.solid {
                body.kind = BodyKind::Sheet;
            }
        }
        match &mut planned {
            Some(planned) => planned.append(plan),
            None => planned = Some(plan),
        }
        outcome.transferred.extend(&group.faces);
        planned_faces.append(&mut graph.faces);
        planned_loops.append(&mut graph.loops);
        planned_chart_senses.append(&mut graph.chart_senses);
    }
    let Some(plan) = planned else {
        graph.faces = faces.into_values().collect();
        graph.loops = loops;
        graph.chart_senses = base_chart_senses;
        return Ok(outcome);
    };
    graph.faces = planned_faces;
    graph.loops = planned_loops;
    graph.chart_senses = planned_chart_senses;
    if !emit(ir, annotations, graph, plan, payload, refusal, admission)? {
        outcome.refused.append(&mut outcome.transferred);
    }
    Ok(outcome)
}

/// Transfer a complete B5 graph as one body. Returns `false` without mutation
/// when any referenced face, pcurve, edge endpoint, or loop chain remains
/// unresolved.
pub(in crate::families) fn transfer(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    graph: &B5Graph,
    payload: &UnknownId,
    refusal: &mut crate::nurbs::LaneRefusals,
    admission: &mut FamilyEntityAdmission<'_, '_>,
) -> Result<bool, cadmpeg_core::CodecError> {
    if !graph.complete {
        return Ok(false);
    }
    let Some(plan) = build_plan(admission.ctx, graph, payload, refusal)? else {
        return Ok(false);
    };
    emit(ir, annotations, graph, plan, payload, refusal, admission)
}

fn emit(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    graph: &B5Graph,
    mut plan: TransferPlan,
    payload: &UnknownId,
    refusal: &mut crate::nurbs::LaneRefusals,
    admission: &mut FamilyEntityAdmission<'_, '_>,
) -> Result<bool, cadmpeg_core::CodecError> {
    if let Err(error) = vertices::emit_vertices(ir, annotations, graph, &plan, admission) {
        return semantic_fallthrough_or_resource(error);
    }
    let surface_ids = match surfaces::emit_surfaces(ir, annotations, graph, &mut plan, admission) {
        Ok(ids) => ids,
        Err(error) => return semantic_fallthrough_or_resource(error),
    };
    let pcurve_uses = match pcurves::emit_pcurves(ir, annotations, graph, &plan, admission) {
        Ok(uses) => uses,
        Err(error) => return semantic_fallthrough_or_resource(error),
    };
    let edge_id_map = match edges::emit_edges(
        ir,
        annotations,
        graph,
        payload,
        &mut plan,
        &surface_ids,
        admission,
    ) {
        Ok(ids) => ids,
        Err(error) => return semantic_fallthrough_or_resource(error),
    };
    if !faces::emit_faces(
        ir,
        annotations,
        graph,
        &plan,
        &faces::EmittedFaceInputs {
            surface_ids: &surface_ids,
            pcurve_uses: &pcurve_uses,
            edge_ids: &edge_id_map,
        },
        refusal,
        admission,
    )? {
        return Ok(false);
    }
    Ok(true)
}

fn semantic_fallthrough_or_resource(
    error: cadmpeg_core::CodecError,
) -> Result<bool, cadmpeg_core::CodecError> {
    match error {
        cadmpeg_core::CodecError::ResourceLimit(_) => Err(error),
        _ => Ok(false),
    }
}

fn add_referenced_surface(referenced: &mut BTreeSet<u32>, pending: &mut Vec<u32>, surface_id: u32) {
    if referenced.insert(surface_id) {
        pending.push(surface_id);
    }
}

fn referenced_surface_ids(
    roots: impl IntoIterator<Item = u32>,
    offsets: &BTreeMap<u32, B5OffsetSurface>,
    supported: &BTreeMap<u32, B5SupportedSurface>,
    extrusions: &BTreeMap<u32, B5ExtrusionSurface>,
    aliases: &BTreeMap<u32, u32>,
) -> BTreeSet<u32> {
    let mut referenced = BTreeSet::new();
    let mut pending = Vec::new();
    for root in roots {
        add_referenced_surface(&mut referenced, &mut pending, root);
    }
    while let Some(surface_id) = pending.pop() {
        let Some(construction_id) = super::graph::canonical_surface_id(aliases, surface_id) else {
            continue;
        };
        if let Some(offset) = offsets.get(&construction_id) {
            add_referenced_surface(&mut referenced, &mut pending, offset.source_surface);
            add_referenced_surface(&mut referenced, &mut pending, offset.carrier_surface);
        } else if let Some(construction) = supported.get(&construction_id) {
            for &support in &construction.support_surfaces {
                add_referenced_surface(&mut referenced, &mut pending, support);
            }
            add_referenced_surface(&mut referenced, &mut pending, construction.carrier_surface);
        } else if let Some(extrusion) = extrusions.get(&construction_id) {
            let (support, _, _) = extrusion.directrix.support();
            add_referenced_surface(&mut referenced, &mut pending, *support);
        }
    }
    referenced
}

/// Resolve the faces of the graph into the cross-pass [`TransferPlan`]. Returns `None`
/// when any referenced surface, pcurve, edge endpoint, or loop chain fails to
/// close so the caller leaves the model untouched.
fn build_plan(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    graph: &B5Graph,
    payload: &UnknownId,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<TransferPlan>, cadmpeg_core::CodecError> {
    (|| -> Option<Result<TransferPlan, cadmpeg_core::CodecError>> {
        macro_rules! admitted {
            ($result:expr) => {
                match $result {
                    Ok(value) => value,
                    Err(error) => return Some(Err(error)),
                }
            };
        }
        if graph.faces.is_empty() {
            return None;
        }

        let ownership = match ownership_plan(ctx, graph) {
            Ok(Some(ownership)) => ownership,
            Ok(None) => return None,
            Err(error) => return Some(Err(error)),
        };

        let referenced_surfaces = referenced_surface_ids(
            graph.faces.iter().map(|face| face.surface),
            &graph.offset_surfaces,
            &graph.supported_surfaces,
            &graph.extrusion_surfaces,
            &graph.surface_aliases,
        );
        let mut surface_plan = BTreeMap::new();
        for surface_id in referenced_surfaces {
            let surface = graph.surfaces.get(&surface_id)?;
            let plan = match surfaces::neutral_surface(
                ctx, surface, graph, surface_id, payload, refusal,
            ) {
                Ok(plan) => plan,
                Err(error) => return Some(Err(error)),
            };
            surface_plan.insert(surface_id, plan);
        }

        let mut pcurve_plan = BTreeMap::new();
        let mut edge_curve_plan = HashMap::<u32, CurvePlan>::new();
        let mut conflicting_edge_curves = HashSet::<u32>::new();
        let mut edge_helix_plan = HashMap::<u32, HelixPlan>::new();
        let mut edge_support_plan = B5SupportPlan::new();
        let mut loop_senses = BTreeMap::new();
        let mut edge_ids = BTreeSet::new();
        let mut unspanned_pcurves = BTreeSet::new();
        for loop_ in graph.loops.values() {
            if loop_.members.is_empty() {
                return None;
            }
            let owner = ownership.loop_owners.get(&loop_.object_id).copied()?;
            if graph.faces.get(owner)?.surface != loop_.surface {
                return None;
            }
            if !loop_chain_closes(loop_, graph.vertices.edges()) {
                return None;
            }
            let senses = loop_.edge_senses();
            loop_senses.insert(loop_.object_id, senses);
            for member in &loop_.members {
                let pcurve_id = member.pcurve;
                let edge_id = member.edge;
                let Some(pcurve) = graph.pcurves.get(&pcurve_id) else {
                    if let Some(opaque) = graph
                        .opaque_pcurves
                        .get(&pcurve_id)
                        .filter(|pcurve| pcurve.surface == loop_.surface)
                    {
                        if let Some((pcurve_geometry, parameter_range, geometry)) = opaque
                            .sphere_great_circle
                            .as_ref()
                            .and_then(|pcurve| {
                                let (pcurve_geometry, parameter_range) =
                                    sphere_great_circle_pcurve(pcurve)?;
                                let geometry = sphere_great_circle_geometry(
                                    pcurve,
                                    graph.surfaces.get(&loop_.surface)?,
                                )?;
                                Some((pcurve_geometry, parameter_range, geometry))
                            })
                            .filter(|(_, _, geometry)| {
                                let Some(points) = graph.vertices.edge_points(edge_id) else {
                                    return false;
                                };
                                circle_contains_points(geometry, &points)
                            })
                        {
                            pcurve_plan.entry(pcurve_id).or_insert((
                                pcurve_geometry,
                                false,
                                parameter_range,
                            ));
                            let support_range = edge_pcurve_parameters(graph, edge_id, pcurve_id)
                                .and_then(|parameters| {
                                    bounded_occurrence_range(parameters, parameter_range)
                                })
                                .unwrap_or(parameter_range);
                            let supports = edge_support_plan.entry(edge_id).or_default();
                            if !supports.iter().any(|(surface, pcurve, range)| {
                                *surface == loop_.surface
                                    && *pcurve == pcurve_id
                                    && *range == support_range
                            }) {
                                supports.push((loop_.surface, pcurve_id, support_range));
                            }
                            merge_curve_plan(
                                &mut edge_curve_plan,
                                &mut conflicting_edge_curves,
                                edge_id,
                                CurvePlan {
                                    geometry,
                                    parameter_range: None,
                                    cache_fit_tolerance: None,
                                },
                            );
                        }
                        edge_ids.insert(edge_id);
                        continue;
                    }
                    if graph.implicit_pcurves.get(&pcurve_id) == Some(&loop_.surface) {
                        edge_ids.insert(edge_id);
                        continue;
                    }
                    return None;
                };
                if pcurve.surface != loop_.surface || !graph.vertices.edges().contains_key(&edge_id)
                {
                    return None;
                }
                let Some(parameter_range) = pcurve_parameter_domain(pcurve) else {
                    unspanned_pcurves.insert(pcurve_id);
                    edge_ids.insert(edge_id);
                    continue;
                };
                let knots = pcurve_nurbs_knots(pcurve)?;
                let knots = knots.into_iter().map(FiniteReal::get).collect::<Vec<_>>();
                let surface = graph.surfaces.get(&loop_.surface)?;
                let cylinder_reparameterized = matches!(surface, B5Surface::Cylinder { .. });
                let points = pcurve
                    .control_points
                    .iter()
                    .map(|point| {
                        neutral_pcurve_point(
                            point.get(),
                            surface,
                            graph.rolling_ball_width(loop_.surface),
                        )
                    })
                    .collect::<Vec<_>>();
                let weights = pcurve.weights.as_ref().map(|weights| {
                    weights
                        .iter()
                        .copied()
                        .map(PositiveReal::get)
                        .collect::<Vec<_>>()
                });
                let nurbs = crate::nurbs::note_refusal(
                    PcurveNurbs::from_lanes(pcurve.degree, knots, points, weights, false),
                    refusal,
                    format_args!("b5 object-stream pcurve record #{}", pcurve.object_id),
                )?;
                let support_range = edge_pcurve_parameters(graph, edge_id, pcurve_id)
                    .and_then(|parameters| bounded_occurrence_range(parameters, parameter_range))
                    .unwrap_or(parameter_range);
                let arcs = surface_plan
                    .get(&loop_.surface)
                    .map(SurfacePlan::arcs)
                    .unwrap_or_default();
                let restated = arcs.native_to_construction().restate(
                    ctx,
                    nurbs,
                    support_range.map(FiniteReal::get),
                );
                let geometry = PcurveGeometry::Nurbs {
                    nurbs: match restated {
                        Ok(nurbs) => nurbs?,
                        Err(limit) => return Some(Err(limit.into())),
                    },
                };
                let carrier_chart = arcs.native_to_carrier();
                pcurve_plan.entry(pcurve_id).or_insert((
                    geometry,
                    cylinder_reparameterized,
                    parameter_range,
                ));
                let supports = edge_support_plan.entry(edge_id).or_default();
                if !supports.iter().any(|(surface, pcurve, range)| {
                    *surface == loop_.surface && *pcurve == pcurve_id && *range == support_range
                }) {
                    supports.push((loop_.surface, pcurve_id, support_range));
                }
                let lifted = match lifted_curve_geometry(ctx, pcurve, surface) {
                    Ok(lifted) => lifted,
                    Err(error) => return Some(Err(error)),
                };
                let lifted = if lifted.is_some() {
                    lifted
                } else {
                    match surface_plan.get(&loop_.surface) {
                        Some(SurfacePlan {
                            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(cache)),
                            ..
                        }) => match nurbs_isocurve(ctx, pcurve, cache, &carrier_chart) {
                            Ok(curve) => curve
                                .map(SolvedCurveGeometry::Nurbs)
                                .map(CurveGeometry::Solved),
                            Err(error) => return Some(Err(error)),
                        },
                        _ => None,
                    }
                };
                if let Some(geometry) = lifted {
                    let [edge_start, edge_end] = graph.vertices.edge_points(edge_id)?;
                    let reach = POINT_TOLERANCE.max(graph.edge_gap(edge_id));
                    let oriented_plan = if matches!(surface, B5Surface::Plane { .. }) {
                        match edge_pcurve_parameters(graph, edge_id, pcurve_id) {
                            Some(parameters) => admitted!(oriented_nurbs_range(
                                ctx,
                                &geometry,
                                parameters.map(FiniteReal::get),
                                edge_start,
                                edge_end,
                                reach
                            )),
                            None => None,
                        }
                    } else if matches!(surface, B5Surface::Nurbs(_) | B5Surface::Revolution { .. })
                    {
                        let parameters = edge_pcurve_parameters(graph, edge_id, pcurve_id)
                            .map(|parameters| parameters.map(FiniteReal::get));
                        let parameters = match parameters {
                            Some(parameters) => {
                                match isocurve_endpoint_parameters(
                                    ctx,
                                    pcurve,
                                    parameters,
                                    &carrier_chart,
                                ) {
                                    Ok(parameters) => parameters,
                                    Err(error) => return Some(Err(error)),
                                }
                            }
                            None => None,
                        };
                        match parameters {
                            Some(parameters) => admitted!(oriented_nurbs_range(
                                ctx, &geometry, parameters, edge_start, edge_end, reach
                            )),
                            None => None,
                        }
                    } else if matches!(
                        geometry,
                        CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
                    ) {
                        oriented_line_plan(&geometry, edge_start, edge_end, reach)
                    } else if matches!(
                        geometry,
                        CurveGeometry::Solved(SolvedCurveGeometry::Circle(_))
                    ) {
                        let parameters = edge_pcurve_parameters(graph, edge_id, pcurve_id);
                        match parameters {
                            Some(parameters) => match oriented_circle_plan(
                                ctx,
                                pcurve,
                                surface,
                                &geometry,
                                parameters.map(FiniteReal::get),
                                [edge_start, edge_end],
                                reach,
                            ) {
                                Ok(plan) => plan,
                                Err(error) => return Some(Err(error)),
                            },
                            None => None,
                        }
                    } else {
                        None
                    };
                    let plan = oriented_plan.unwrap_or(CurvePlan {
                        geometry,
                        parameter_range: None,
                        cache_fit_tolerance: None,
                    });
                    merge_curve_plan(
                        &mut edge_curve_plan,
                        &mut conflicting_edge_curves,
                        edge_id,
                        plan,
                    );
                    if conflicting_edge_curves.contains(&edge_id) {
                        edge_helix_plan.remove(&edge_id);
                    }
                } else {
                    let [edge_start, edge_end] = graph.vertices.edge_points(edge_id)?;
                    let Some(endpoint_parameters) =
                        edge_pcurve_parameters(graph, edge_id, pcurve_id)
                    else {
                        edge_ids.insert(edge_id);
                        continue;
                    };
                    let helix = match cylinder_helix(
                        ctx,
                        pcurve,
                        surface,
                        endpoint_parameters.map(FiniteReal::get),
                        edge_start,
                        edge_end,
                        refusal,
                    ) {
                        Ok(helix) => helix,
                        Err(error) => return Some(Err(error)),
                    };
                    let Some(helix) = helix else {
                        edge_ids.insert(edge_id);
                        continue;
                    };
                    if edge_helix_plan
                        .get(&edge_id)
                        .is_some_and(|existing| existing != &helix)
                    {
                        return None;
                    }
                    merge_curve_plan(
                        &mut edge_curve_plan,
                        &mut conflicting_edge_curves,
                        edge_id,
                        CurvePlan {
                            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                                helix.cache.clone(),
                            )),
                            parameter_range: Some(helix.parameter_range),
                            cache_fit_tolerance: Some(helix.fit_tolerance),
                        },
                    );
                    if conflicting_edge_curves.contains(&edge_id) {
                        edge_helix_plan.remove(&edge_id);
                    } else {
                        edge_helix_plan.entry(edge_id).or_insert(helix);
                    }
                }
                edge_ids.insert(edge_id);
            }
        }
        let loop_orientation = match orient_loop_members(ctx, graph, loop_senses) {
            Ok(Some(orientation)) => orientation,
            Ok(None) => return None,
            Err(error) => return Some(Err(error)),
        };
        let mut face_senses =
            admitted!(ctx.alloc_filled(graph.faces.len(), Sense::Forward, "catia b5 face senses"));
        let mut withheld_faces = Vec::new();
        for (index, face) in graph.faces.iter().enumerate() {
            match faces::native_carrier_face_sense(graph, face, &loop_orientation) {
                Some(sense) => face_senses[index] = sense,
                None if matches!(
                    graph.surfaces.get(&face.surface),
                    Some(
                        B5Surface::Plane { .. }
                            | B5Surface::Cylinder { .. }
                            | B5Surface::Cone { .. }
                            | B5Surface::Torus { .. }
                            | B5Surface::Nurbs(_)
                            | B5Surface::Revolution { .. }
                    )
                ) =>
                {
                    withheld_faces.push(face.object_id);
                }
                None => {}
            }
        }
        if !withheld_faces.is_empty() {
            refusal.push_b5_faces_withheld(&withheld_faces);
            return None;
        }
        let lifts = edges::SupportLifts::new(ctx, &surface_plan, &pcurve_plan);
        if !admitted!(stations_reach_vertices(
            &lifts,
            graph,
            &edge_support_plan,
            &surface_plan
        )) {
            return None;
        }
        let gate_residuals = admitted!(endpoint_gate_residuals(&lifts, graph, &edge_support_plan));
        for (&edge, supports) in &mut edge_support_plan {
            let vertices = graph.vertices.edges()[&edge];
            let [start, end] = graph.vertices.edge_points(edge)?;
            let tolerances = vertices.map(|vertex| {
                endpoint_gate_radius(
                    gate_residuals
                        .get(&vertex.combined_index(graph.vertices.raw_points().len()))
                        .copied(),
                )
            });
            if let Err(error) =
                orient_b5_supports_to_edge(&lifts, supports, [start, end], tolerances)
            {
                return Some(Err(error));
            }
        }
        let mut exact_support_edges = HashSet::new();
        for (&edge, supports) in &edge_support_plan {
            let Some([start, end]) = graph.vertices.edge_points(edge) else {
                continue;
            };
            let tolerances = [POINT_TOLERANCE.max(graph.edge_gap(edge)); 2];
            let follows = match b5_supports_follow_edge(&lifts, supports, [start, end], tolerances)
            {
                Ok(follows) => follows,
                Err(error) => return Some(Err(error)),
            };
            if follows {
                exact_support_edges.insert(edge);
            }
        }
        let mut exact_support_curves = HashSet::new();
        for (&edge, supports) in &edge_support_plan {
            let follows = match edge_curve_plan.get(&edge).map_or_else(
                || b5_supports_agree(&lifts, supports),
                |plan| b5_supports_follow_curve(&lifts, supports, plan),
            ) {
                Ok(follows) => follows,
                Err(error) => return Some(Err(error)),
            };
            if follows {
                exact_support_curves.insert(edge);
            }
        }

        let mut used_vertices = HashSet::new();
        for edge in &edge_ids {
            for vertex in graph.vertices.edges()[edge] {
                used_vertices.insert(vertex.combined_index(graph.vertices.raw_points().len()));
            }
        }

        if !unspanned_pcurves.is_empty() {
            refusal.push_b5_pcurves_unspanned(&Vec::from_iter(unspanned_pcurves));
        }
        Some(Ok(TransferPlan {
            ownership,
            face_senses,
            surface_plan,
            pcurve_plan,
            edge_curve_plan,
            edge_helix_plan,
            edge_support_plan,
            edge_ids,
            loop_orientation,
            exact_support_edges,
            exact_support_curves,
            used_vertices,
        }))
    })()
    .transpose()
}

/// The neutral lowering of one graph surface, absent for an unknown identity.
fn resolved_neutral_surface(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    graph: &B5Graph,
    surface_id: u32,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<SurfacePlan>, cadmpeg_core::CodecError> {
    let Some(surface) = graph.surfaces.get(&surface_id) else {
        return Ok(None);
    };
    let payload = UnknownId::compose(
        &cadmpeg_ir::identity_namespace!("catia", "payload", "unknown"),
        cadmpeg_ir::identity_key!("b5-surface"),
    );
    surfaces::neutral_surface(ctx, surface, graph, surface_id, &payload, refusal).map(Some)
}

pub(in crate::families) fn resolved_surface_geometry(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    graph: &B5Graph,
    surface_id: u32,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<SurfaceGeometry>, cadmpeg_core::CodecError> {
    Ok(resolved_neutral_surface(ctx, graph, surface_id, refusal)?
        .and_then(SurfacePlan::known_geometry))
}

/// Exact construction of a surface-of-revolution carrier.
#[derive(Clone, PartialEq)]
pub(in crate::families) struct ResolvedRevolutionSurface {
    /// Exact profile curve used as the revolution directrix.
    pub(in crate::families) directrix: NurbsCurve,
    /// Point on the revolution axis.
    pub(in crate::families) axis_origin: FinitePoint3,
    /// Unit revolution-axis direction.
    pub(in crate::families) axis_direction: UnitVector3,
    /// Angular interval in radians.
    pub(in crate::families) angular_interval: [f64; 2],
    /// Native angular surface-parameter interval mapped to `angular_interval`.
    pub(in crate::families) angular_parameter_interval: [f64; 2],
    /// Native profile parameter interval.
    pub(in crate::families) parameter_interval: [f64; 2],
}

/// Resolve a surface-of-revolution construction with an exact NURBS result.
pub(in crate::families) fn resolved_revolution_surface(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    graph: &B5Graph,
    surface_id: u32,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<ResolvedRevolutionSurface>, cadmpeg_core::CodecError> {
    let Some(SurfacePlan {
        geometry,
        procedure,
    }) = resolved_neutral_surface(ctx, graph, surface_id, refusal)?
    else {
        return Ok(None);
    };
    let Some(SurfaceProcedure::Revolution(plan)) = procedure else {
        return Ok(None);
    };
    if !matches!(
        geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
    ) {
        return Ok(None);
    }
    Ok(Some(ResolvedRevolutionSurface {
        directrix: plan.directrix,
        axis_origin: plan.axis_origin,
        axis_direction: plan.axis_direction,
        angular_interval: plan.turn.range(),
        angular_parameter_interval: plan.turn.domain(),
        parameter_interval: plan.parameter_interval,
    }))
}

#[derive(Clone, PartialEq)]
/// One object-stream pcurve lowered with its exact resolved support carrier.
pub(in crate::families) struct ResolvedObjectStreamPcurve {
    /// Persistent identity of the pcurve's support surface.
    pub(in crate::families) surface_object_id: u32,
    /// Exact neutral support construction.
    pub(in crate::families) carrier: ResolvedPcurveSurface,
    /// The map from the parameters of the construction of the support to those
    /// of `carrier`.
    pub(in crate::families) chart: ArcChart,
    /// Exact neutral parameter-space curve on the construction of the support.
    pub(in crate::families) geometry: PcurveGeometry,
    /// Native pcurve parameter interval.
    pub(in crate::families) parameter_range: [f64; 2],
}

/// Exact neutral carrier for an identity-bound object-stream pcurve.
#[derive(Clone, PartialEq)]
pub(in crate::families) enum ResolvedPcurveSurface {
    /// Direct neutral surface geometry.
    Geometry(SurfaceGeometry),
    /// Procedural rolling-ball carrier.
    RollingBall {
        /// Persistent result-carrier identity.
        carrier_object_id: u32,
        /// Exact rolling-ball definition.
        definition: Box<ProceduralSurfaceDefinition>,
    },
}

/// Lower one resolved object-stream surface to an exact neutral carrier.
pub(in crate::families) fn resolved_surface_carrier(
    surface: &B5Surface,
) -> Result<Option<ResolvedPcurveSurface>, cadmpeg_core::CodecError> {
    Ok(match surfaces::surface_carrier(surface) {
        surfaces::B5SurfaceCarrier::Analytic(geometry) => {
            Some(ResolvedPcurveSurface::Geometry(geometry))
        }
        surfaces::B5SurfaceCarrier::Procedural(surfaces::B5ProceduralSurface::RollingBall {
            carrier_object_id,
            definition,
        }) => Some(ResolvedPcurveSurface::RollingBall {
            carrier_object_id,
            definition: {
                let copy = surfaces::copy_rolling_ball_definition(definition)?;

                Box::new(copy)
            },
        }),
        surfaces::B5SurfaceCarrier::Procedural(
            surfaces::B5ProceduralSurface::Unresolved
            | surfaces::B5ProceduralSurface::Revolution { .. },
        ) => None,
    })
}

/// Resolve a pcurve support carrier with the graph context required by exact
/// constructed surfaces such as surface-of-revolution records.
pub(in crate::families) fn resolved_surface_carrier_in_graph(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    graph: &B5Graph,
    surface_object_id: u32,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<(ResolvedPcurveSurface, NativeArcs)>, cadmpeg_core::CodecError> {
    let Some(surface) = graph.surfaces.get(&surface_object_id) else {
        return Ok(None);
    };
    if let Some(carrier) = resolved_surface_carrier(surface)? {
        return Ok(Some((carrier, NativeArcs::default())));
    }
    Ok(
        resolved_neutral_surface(ctx, graph, surface_object_id, refusal)?.and_then(|plan| {
            let arcs = plan.arcs();
            let geometry = plan.known_geometry()?;
            Some((ResolvedPcurveSurface::Geometry(geometry), arcs))
        }),
    )
}

/// Lower one decoded degree-5 UV jet through its resolved native chart.
pub(in crate::families) fn resolved_object_stream_pcurve(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    pcurve: &crate::families::a5a8::records::A8Pcurve,
    surface: &B5Surface,
    graph: Option<&B5Graph>,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<ResolvedObjectStreamPcurve>, cadmpeg_core::CodecError> {
    let graph_carrier = match graph {
        Some(graph) => resolved_surface_carrier_in_graph(ctx, graph, pcurve.support_id, refusal)?,
        None => None,
    };
    let Some((carrier, arcs)) = (match graph_carrier {
        Some(resolved) => Some(resolved),
        None => resolved_surface_carrier(surface)?.map(|carrier| (carrier, NativeArcs::default())),
    }) else {
        return Ok(None);
    };
    let Some((knots, control_points)) = pcurve.bspline() else {
        return Ok(None);
    };
    let rolling_ball_width = graph.and_then(|graph| graph.rolling_ball_width(pcurve.support_id));
    let Some(nurbs) = crate::nurbs::note_refusal(
        PcurveNurbs::from_lanes(
            crate::families::a5a8::records::A8Pcurve::DEGREE,
            knots,
            control_points
                .into_iter()
                .map(|point| {
                    pcurves::neutral_pcurve_point(point.get(), surface, rolling_ball_width)
                })
                .collect::<Vec<_>>(),
            None,
            false,
        ),
        refusal,
        format_args!("a8 object-stream pcurve record #{}", pcurve.support_id),
    ) else {
        return Ok(None);
    };
    let parameter_range = pcurve.range.map(FiniteReal::get);
    let Some(nurbs) = arcs
        .native_to_construction()
        .restate(ctx, nurbs, parameter_range)?
    else {
        return Ok(None);
    };
    Ok(Some(ResolvedObjectStreamPcurve {
        surface_object_id: pcurve.support_id,
        carrier,
        chart: arcs.construction_to_carrier(),
        geometry: PcurveGeometry::Nurbs { nurbs },
        parameter_range,
    }))
}

pub(in crate::families) fn resolved_surface_procedural_definition(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    graph: &B5Graph,
    surface_id: u32,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<(u32, ProceduralSurfaceDefinition)>, cadmpeg_core::CodecError> {
    let Some(plan) = resolved_neutral_surface(ctx, graph, surface_id, refusal)? else {
        return Ok(None);
    };
    Ok(match plan.procedure {
        Some(SurfaceProcedure::RollingBall {
            carrier_object_id,
            definition,
        }) => Some((carrier_object_id, *definition)),
        Some(SurfaceProcedure::Extrusion(_) | SurfaceProcedure::Revolution(_)) | None => None,
    })
}

/// Neutral support evidence for an exact extrusion directrix.
#[derive(Clone, PartialEq)]
pub(in crate::families) struct ResolvedExtrusionSupport {
    /// Persistent support-surface identity.
    pub(in crate::families) surface_object_id: u32,
    /// Exact neutral support geometry.
    pub(in crate::families) surface: SurfaceGeometry,
}

/// Exact neutral construction of one extrusion directrix.
#[derive(Clone, PartialEq)]
pub(in crate::families) enum ResolvedExtrusionDirectrix {
    /// One pcurve lifted through its exact support surface.
    SurfaceCurve {
        /// Exact support side.
        support: ResolvedExtrusionSupport,
        /// Exact model-space curve lifted through the support.
        curve: CurveGeometry,
    },
    /// Fixed-direction offset of a one-support source curve.
    Offset {
        /// Persistent source-curve wrapper identity.
        source_object_id: u32,
        /// Exact source support side.
        support: ResolvedExtrusionSupport,
        /// Exact model-space source curve lifted through the support.
        source_curve: CurveGeometry,
        /// Increasing source-curve interval.
        source_parameter_range: IncreasingParameterInterval,
        /// Signed offset distance.
        distance: FiniteReal,
        /// Unit direction defining the positive offset side.
        direction: UnitVector3,
    },
}

/// Exact directrix and extrusion chart resolved from object-stream records.
#[derive(Clone, PartialEq)]
pub(in crate::families) struct ResolvedExtrusionSurface {
    /// Persistent extrusion-surface identity.
    pub(in crate::families) surface_object_id: u32,
    /// Persistent directrix identity.
    pub(in crate::families) directrix_object_id: u32,
    /// Solved directrix interval shared by the support mappings.
    pub(in crate::families) directrix_parameter_range: IncreasingParameterInterval,
    /// Unit world-space extrusion direction.
    pub(in crate::families) direction: UnitVector3,
    /// Directrix parameter interval, then signed extrusion distance interval.
    pub(in crate::families) parameter_bounds: [IncreasingParameterInterval; 2],
    /// Exact directrix construction.
    pub(in crate::families) directrix: ResolvedExtrusionDirectrix,
}

impl ResolvedExtrusionSurface {
    pub(in crate::families) fn support(&self) -> &ResolvedExtrusionSupport {
        match &self.directrix {
            ResolvedExtrusionDirectrix::SurfaceCurve { support, .. }
            | ResolvedExtrusionDirectrix::Offset { support, .. } => support,
        }
    }
}

fn copy_resolved_extrusion_support(support: &ResolvedExtrusionSupport) -> ResolvedExtrusionSupport {
    let surface = support.surface.clone();
    ResolvedExtrusionSupport {
        surface_object_id: support.surface_object_id,
        surface,
    }
}

pub(in crate::families) fn copy_resolved_extrusion_surface(
    value: &ResolvedExtrusionSurface,
) -> Result<ResolvedExtrusionSurface, cadmpeg_core::CodecError> {
    let directrix = match &value.directrix {
        ResolvedExtrusionDirectrix::SurfaceCurve { support, curve } => {
            ResolvedExtrusionDirectrix::SurfaceCurve {
                support: copy_resolved_extrusion_support(support),
                curve: copy_lifted_curve(curve)?,
            }
        }
        ResolvedExtrusionDirectrix::Offset {
            source_object_id,
            support,
            source_curve,
            source_parameter_range,
            distance,
            direction,
        } => ResolvedExtrusionDirectrix::Offset {
            source_object_id: *source_object_id,
            support: copy_resolved_extrusion_support(support),
            source_curve: copy_lifted_curve(source_curve)?,
            source_parameter_range: *source_parameter_range,
            distance: *distance,
            direction: *direction,
        },
    };
    Ok(ResolvedExtrusionSurface {
        surface_object_id: value.surface_object_id,
        directrix_object_id: value.directrix_object_id,
        directrix_parameter_range: value.directrix_parameter_range,
        direction: value.direction,
        parameter_bounds: value.parameter_bounds,
        directrix,
    })
}

/// Exact support construction of a resolved offset surface.
#[derive(Clone, PartialEq)]
pub(in crate::families) enum ResolvedOffsetSupport {
    /// Direct neutral support geometry.
    Geometry(SurfaceGeometry),
    /// Procedural extrusion support.
    Extrusion(Box<ResolvedExtrusionSurface>),
}

/// Exact offset construction resolved from a B5 class-`30` object.
#[derive(Clone, PartialEq)]
pub(in crate::families) struct ResolvedOffsetSurface {
    /// Persistent result-carrier identity.
    pub(in crate::families) carrier_object_id: u32,
    /// Persistent support-surface identity.
    pub(in crate::families) support_object_id: u32,
    /// Exact support construction.
    pub(in crate::families) support: ResolvedOffsetSupport,
    /// Signed offset distance.
    pub(in crate::families) distance: FiniteReal,
    /// Increasing native U and V chart bounds.
    pub(in crate::families) parameter_bounds: [IncreasingParameterInterval; 2],
}

/// Record bounds of a native U and V chart pair, in the native field order
/// `[u_lower, u_upper, v_lower, v_upper]`.
pub(in crate::families) fn parameter_record_bounds(
    [u_bounds, v_bounds]: [IncreasingParameterInterval; 2],
) -> RecordBounds {
    let [u0, u1] = u_bounds.finite_endpoints();
    let [v0, v1] = v_bounds.finite_endpoints();
    RecordBounds::from_finite([u0, u1, v0, v1])
}

pub(in crate::families) fn resolved_extrusion_surface(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    graph: &B5Graph,
    surface_id: u32,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<ResolvedExtrusionSurface>, cadmpeg_core::CodecError> {
    (|| -> Option<Result<ResolvedExtrusionSurface, cadmpeg_core::CodecError>> {
        let construction_id = graph.canonical_surface_id(surface_id)?;
        let extrusion = graph.extrusion_surfaces.get(&construction_id)?;
        let active = extrusion.parameter_bounds[0];
        let directrix = match &extrusion.directrix {
            B5ExtrusionDirectrix::SurfaceCurve { support, .. } => {
                let (support, curve) =
                    match resolved_directrix_side(ctx, graph, *support, active, refusal) {
                        Ok(Some(value)) => value,
                        Ok(None) => return None,
                        Err(error) => return Some(Err(error)),
                    };
                ResolvedExtrusionDirectrix::SurfaceCurve { support, curve }
            }
            B5ExtrusionDirectrix::Offset {
                source,
                distance,
                direction,
                ..
            } => {
                let B5ExtrusionDirectrix::SurfaceCurve {
                    object_id, support, ..
                } = source.as_ref()
                else {
                    return None;
                };
                let (support, source_curve) =
                    match resolved_directrix_side(ctx, graph, *support, active, refusal) {
                        Ok(Some(value)) => value,
                        Ok(None) => return None,
                        Err(error) => return Some(Err(error)),
                    };
                ResolvedExtrusionDirectrix::Offset {
                    source_object_id: *object_id,
                    support,
                    source_curve,
                    source_parameter_range: active,
                    distance: *distance,
                    direction: *direction,
                }
            }
        };
        Some(Ok(ResolvedExtrusionSurface {
            surface_object_id: surface_id,
            directrix_object_id: extrusion.directrix.object_id(),
            directrix_parameter_range: active,
            direction: extrusion.direction,
            parameter_bounds: extrusion.parameter_bounds,
            directrix,
        }))
    })()
    .transpose()
}

fn copy_lifted_curve(curve: &CurveGeometry) -> Result<CurveGeometry, cadmpeg_core::CodecError> {
    Ok(match curve {
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) => {
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs.clone()))
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) => {
            CurveGeometry::Solved(SolvedCurveGeometry::Line(*line))
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) => {
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(*circle))
        }
        _ => {
            return Err(cadmpeg_core::CodecError::malformed(
                "B5 lifted extrusion curve has unsupported geometry",
            ))
        }
    })
}

/// Lift one side of a directrix through its support surface, in the native
/// parameter of the pcurve. The curve covers `active`.
fn resolved_directrix_side(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    graph: &B5Graph,
    (surface_object_id, pcurve_object_id, pcurve_range): (u32, u32, [FiniteReal; 2]),
    active: IncreasingParameterInterval,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<(ResolvedExtrusionSupport, CurveGeometry)>, cadmpeg_core::CodecError> {
    let (Some(source_surface), Some(pcurve)) = (
        graph.surfaces.get(&surface_object_id),
        graph.pcurves.get(&pcurve_object_id),
    ) else {
        return Ok(None);
    };
    let pcurve = B5Pcurve {
        parameterization: B5PcurveParameterization::Native,
        ..pcurve.clone()
    };
    if pcurve_parameter_domain(&pcurve)
        .and_then(|domain| bounded_occurrence_range(pcurve_range, domain))
        .is_none()
    {
        return Ok(None);
    }
    let Some(surface) = resolved_surface_geometry(ctx, graph, surface_object_id, refusal)? else {
        return Ok(None);
    };
    let curve = pcurves::parameterized_lift(ctx, &pcurve, source_surface, refusal)?
        .filter(|curve| curve_covers(curve, active));
    Ok(curve.map(|curve| {
        (
            ResolvedExtrusionSupport {
                surface_object_id,
                surface,
            },
            curve,
        )
    }))
}

fn curve_covers(curve: &CurveGeometry, range: IncreasingParameterInterval) -> bool {
    match curve {
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)) => nurbs_curve_domain(curve)
            .is_some_and(|domain| {
                range.endpoints().into_iter().all(|value| {
                    cadmpeg_ir::math::parameter_in_domain(value, domain, 64.0 * f64::EPSILON)
                })
            }),
        CurveGeometry::Solved(SolvedCurveGeometry::Line(_) | SolvedCurveGeometry::Circle(_)) => {
            true
        }
        _ => false,
    }
}

fn nurbs_curve_domain(curve: &NurbsCurve) -> Option<[f64; 2]> {
    let knots = curve.knots().as_slice();
    Some([
        *knots.get(usize::try_from(curve.degree()).ok()?)?,
        *knots.get(curve.pole_count())?,
    ])
}

/// Lift the profile of a revolution whose curve lies on a plane. The curve
/// must state `interval` as its complete domain.
fn resolved_revolution_profile(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    graph: &B5Graph,
    profile_curve: u32,
    interval: IncreasingParameterInterval,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<NurbsCurve>, cadmpeg_core::CodecError> {
    let Some(B5ExtrusionDirectrix::SurfaceCurve { support, .. }) =
        graph.revolution_profiles.get(&profile_curve)
    else {
        return Ok(None);
    };
    if !matches!(
        graph.surfaces.get(&support.0),
        Some(B5Surface::Plane { .. })
    ) {
        return Ok(None);
    }
    let Some((_, CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)))) =
        resolved_directrix_side(ctx, graph, *support, interval, refusal)?
    else {
        return Ok(None);
    };
    Ok(nurbs_curve_domain(&curve)
        .is_some_and(|domain| {
            domain.into_iter().all(|value| {
                cadmpeg_ir::math::parameter_in_domain(
                    value,
                    interval.endpoints(),
                    64.0 * f64::EPSILON,
                )
            })
        })
        .then_some(curve))
}

pub(in crate::families) fn resolved_offset_surface(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    graph: &B5Graph,
    surface_id: u32,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<ResolvedOffsetSurface>, cadmpeg_core::CodecError> {
    let Some(construction_id) = graph.canonical_surface_id(surface_id) else {
        return Ok(None);
    };
    let Some(offset) = graph.offset_surfaces.get(&construction_id) else {
        return Ok(None);
    };
    // The explicit cone carries its translated native chart. An identity-chart
    // neutral offset would replace that chart and its stored normal orientation.
    if offset.carrier_kind == super::graph::B5OffsetCarrierKind::Cone {
        return Ok(None);
    }
    // An offset of an offset is the offset of the first support by the sum of
    // the distances.
    let mut layer = offset;
    let mut layers = BTreeSet::from([construction_id]);
    let mut distance = offset.distance;
    let support = loop {
        let source = layer.source_surface;
        if let Some(geometry) = resolved_surface_geometry(ctx, graph, source, refusal)? {
            break ResolvedOffsetSupport::Geometry(geometry);
        }
        if let Some(extrusion) = resolved_extrusion_surface(ctx, graph, source, refusal)? {
            break ResolvedOffsetSupport::Extrusion(Box::new(extrusion));
        }
        let Some((id, inner)) = graph
            .canonical_surface_id(source)
            .and_then(|id| Some((id, graph.offset_surfaces.get(&id)?)))
            .filter(|(_, inner)| inner.carrier_kind != super::graph::B5OffsetCarrierKind::Cone)
        else {
            return Ok(None);
        };
        let Some(sum) = FiniteReal::new(distance.get() + inner.distance.get()) else {
            return Ok(None);
        };
        if !layers.insert(id) {
            return Ok(None);
        }
        distance = sum;
        layer = inner;
    };
    Ok(Some(ResolvedOffsetSurface {
        carrier_object_id: offset.carrier_surface,
        support_object_id: layer.source_surface,
        support,
        distance,
        parameter_bounds: offset.parameter_bounds,
    }))
}

fn vector(value: [f64; 3]) -> Vector3 {
    Vector3::new(value[0], value[1], value[2])
}

fn point3(value: [f64; 3]) -> Point3 {
    Point3::new(value[0], value[1], value[2])
}

fn subtract(left: [f64; 3], right: [f64; 3]) -> [f64; 3] {
    (Vector3::from(left) - Vector3::from(right)).into()
}

fn dot(left: [f64; 3], right: [f64; 3]) -> f64 {
    Vector3::from(left).dot(Vector3::from(right))
}

fn length(value: [f64; 3]) -> f64 {
    Vector3::from(value).norm()
}

fn circle_contains_points(geometry: &CurveGeometry, points: &[[f64; 3]]) -> bool {
    let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)) = geometry else {
        return false;
    };
    let center = circle_curve.center().get();
    let axis = circle_curve.frame().axis().as_raw();
    let radius = circle_curve.radius().get();
    let center = [center.x, center.y, center.z];
    let axis = [axis.x, axis.y, axis.z];
    points.iter().all(|point| {
        let offset = subtract(*point, center);
        (length(offset) - radius).abs() <= POINT_TOLERANCE
            && dot(offset, axis).abs() <= POINT_TOLERANCE
    })
}

#[cfg(test)]
mod tests;
