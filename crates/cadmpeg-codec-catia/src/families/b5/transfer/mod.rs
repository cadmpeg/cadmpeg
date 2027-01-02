// SPDX-License-Identifier: Apache-2.0
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::admission::FamilyEntityAdmission;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::arc_chart::{ArcChart, CoordinateArcs};
use cadmpeg_ir::geometry::nurbs::arc::RationalArc;
use cadmpeg_ir::geometry::nurbs::{nurbs_domain_knots, NurbsCurve};
use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    CurveGeometry, RecordBounds, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::UnknownId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::IncreasingParameterInterval;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::scalar::{FiniteReal, PositiveReal};
use cadmpeg_ir::topology::{BodyKind, Sense};
use cadmpeg_ir::AnnotationBuilder;

use super::graph::body_groups::B5BodyGroup;
use super::graph::{
    bounded_occurrence_range, edge_pcurve_parameters, loop_chain_closes, pcurve_parameter_domain,
    B5ExtrusionDirectrix, B5ExtrusionSurface, B5Graph, B5OffsetSurface, B5Pcurve,
    B5PcurveParameterization, B5SupportedSurface, B5Surface, B5Topology, POINT_TOLERANCE,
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
    profile_arc: Option<RationalArc>,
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

#[derive(Clone, Copy, Default)]
pub(in crate::families) struct NativeArcs {
    profile: Option<RationalArc>,
    turn: Option<RationalArc>,
}

impl NativeArcs {
    fn native_to_construction(self) -> ArcChart {
        ArcChart::new(self.profile.into(), CoordinateArcs::default())
    }

    fn construction_to_carrier(self) -> ArcChart {
        ArcChart::new(CoordinateArcs::default(), self.turn.into())
    }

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

    fn append(&mut self, other: Self) -> Result<(), cadmpeg_core::CodecError> {
        let faces = self.face_components.len();
        let components = self
            .bodies
            .last()
            .map_or(0usize, |body| body.components.end);
        let overflow = || cadmpeg_core::CodecError::malformed("catia b5 ownership plan overflow");
        let bodies = other
            .bodies
            .into_iter()
            .map(|body| {
                Ok(BodyPlan {
                    components: components
                        .checked_add(body.components.start)
                        .ok_or_else(overflow)?
                        ..components
                            .checked_add(body.components.end)
                            .ok_or_else(overflow)?,
                    ..body
                })
            })
            .collect::<Result<Vec<_>, cadmpeg_core::CodecError>>()?;
        let face_components = other
            .face_components
            .into_iter()
            .map(|component| components.checked_add(component).ok_or_else(overflow))
            .collect::<Result<Vec<_>, cadmpeg_core::CodecError>>()?;
        let loop_owners = other
            .loop_owners
            .into_iter()
            .map(|(loop_id, face)| Ok((loop_id, faces.checked_add(face).ok_or_else(overflow)?)))
            .collect::<Result<Vec<_>, cadmpeg_core::CodecError>>()?;
        self.bodies.extend(bodies);
        self.face_components.extend(face_components);
        self.loop_owners.extend(loop_owners);
        Ok(())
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
        let indices = 0..self.members.len();
        let (forward, backward) = if self.flipped {
            (None, Some(indices.rev()))
        } else {
            (Some(indices), None)
        };
        forward
            .into_iter()
            .flatten()
            .chain(backward.into_iter().flatten())
    }
}

struct TransferPlan {
    ownership: OwnershipPlan,
    face_senses: Vec<Sense>,
    surface_plan: BTreeMap<u32, SurfacePlan>,
    pcurve_plan: BTreeMap<u32, (PcurveGeometry, bool, [FiniteReal; 2])>,
    edge_curve_plan: HashMap<u32, CurvePlan>,
    edge_helix_plan: HashMap<u32, HelixPlan>,
    edge_support_plan: B5SupportPlan,
    edge_ids: BTreeSet<u32>,
    loop_orientation: BTreeMap<u32, OrientedLoop>,
    exact_support_edges: HashSet<u32>,
    exact_support_curves: HashSet<u32>,
    used_vertices: HashSet<usize>,
}

impl TransferPlan {
    fn append(&mut self, other: Self) -> Result<(), cadmpeg_core::CodecError> {
        self.ownership.append(other.ownership)?;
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
        Ok(())
    }
}

#[derive(Default)]
pub(in crate::families) struct GroupTransfer {
    pub(in crate::families) transferred: Vec<u32>,
    pub(in crate::families) refused: Vec<u32>,
    pub(in crate::families) refused_alone: BTreeSet<u32>,
}

fn each_edge_has_even_uses(body: &B5Topology) -> bool {
    let mut odd = HashSet::new();
    for member in body.loops.values().flat_map(|loop_| &loop_.members) {
        if !odd.remove(&member.edge) {
            odd.insert(member.edge);
        }
    }
    odd.is_empty()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WithheldReason {
    CarrierSenseOrLoop,
    MissingSurface,
}

fn push_withheld_faces(
    refusal: &mut crate::nurbs::LaneRefusals,
    withheld: &[u32],
    kept_rest: bool,
    reason: WithheldReason,
) {
    let why = match reason {
        WithheldReason::CarrierSenseOrLoop => "have no admitted carrier sense or a flipped loop",
        WithheldReason::MissingSurface => "refer to a missing or unreadable surface",
    };
    let message = if kept_rest {
        format!(
            "{} b5 03 5f face record(s) {why}, by object id: {}. \
             Those faces are withheld; the remaining closed faces are emitted.",
            withheld.len(),
            cadmpeg_core::text::NamedCount::of(withheld)
        )
    } else {
        format!(
            "The B5 topology plan is withheld: {} b5 03 5f face record(s) {why}, by object id: {}. \
             The graph stays native.",
            withheld.len(),
            cadmpeg_core::text::NamedCount::of(withheld)
        )
    };
    refusal.push_note(crate::loss::CatiaLossCode::TopologyB5FacesWithheld, message);
}

fn filter_withheld_faces(graph: &B5Graph, body: &B5Topology, bad: &HashSet<u32>) -> B5Topology {
    let faces: Vec<_> = body
        .faces
        .iter()
        .filter(|face| !bad.contains(&face.object_id))
        .cloned()
        .collect();
    let loops = faces
        .iter()
        .flat_map(|face| &face.loops)
        .filter_map(|id| body.loops.get(id).map(|loop_| (*id, loop_.clone())))
        .collect();
    let mut chart_senses = body.chart_senses.clone();
    chart_senses.retain(|id, _| !bad.contains(id));
    let mut filtered = B5Topology {
        complete: false,
        faces,
        loops,
        chart_senses,
    };
    filtered.complete = !filtered.faces.is_empty() && graph.closes(&filtered);
    filtered
}

struct WithheldPlan<'a> {
    planned: Option<(Cow<'a, B5Topology>, TransferPlan)>,
    withheld: Vec<(WithheldReason, Vec<u32>)>,
}

fn plan_with_withholding<'a>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    graph: &B5Graph,
    initial: Cow<'a, B5Topology>,
    payload: &UnknownId,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<WithheldPlan<'a>, cadmpeg_core::CodecError> {
    let initial_faces = initial.faces.len();
    let mut current = initial;
    let mut withheld: Vec<(WithheldReason, Vec<u32>)> = Vec::new();
    for _ in 0..=initial_faces {
        if current.faces.is_empty() || !graph.closes(&current) {
            return Ok(WithheldPlan {
                planned: None,
                withheld,
            });
        }
        match build_plan(ctx, graph, &current, payload, refusal)? {
            PlanOutcome::Planned(plan) => {
                return Ok(WithheldPlan {
                    planned: Some((current, *plan)),
                    withheld,
                });
            }
            PlanOutcome::Withheld { faces, reason } => {
                let bad: HashSet<u32> = faces.iter().copied().collect();
                let before = current.faces.len();
                current = Cow::Owned(filter_withheld_faces(graph, &current, &bad));
                withheld.push((reason, faces));
                if current.faces.len() >= before {
                    return Ok(WithheldPlan {
                        planned: None,
                        withheld,
                    });
                }
            }
            PlanOutcome::Refused => {
                return Ok(WithheldPlan {
                    planned: None,
                    withheld,
                });
            }
        }
    }
    Ok(WithheldPlan {
        planned: None,
        withheld,
    })
}

pub(in crate::families) fn transfer_groups(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    graph: &mut B5Graph,
    groups: &[&B5BodyGroup],
    payload: &UnknownId,
    refusal: &mut crate::nurbs::LaneRefusals,
    admission: &mut FamilyEntityAdmission<'_, '_>,
) -> Result<GroupTransfer, cadmpeg_core::CodecError> {
    let whole = std::mem::take(&mut graph.topology);
    let mut faces = whole
        .faces
        .into_iter()
        .map(|face| (face.object_id, face))
        .collect::<HashMap<_, _>>();
    let mut loops = whole.loops;
    let base_chart_senses = whole.chart_senses;
    let mut planned: Option<TransferPlan> = None;
    let mut planned_faces = Vec::new();
    let mut planned_loops = BTreeMap::new();
    let mut planned_chart_senses = BTreeMap::new();
    let mut outcome = GroupTransfer::default();
    let mut deferred_withheld: Vec<(WithheldReason, Vec<u32>)> = Vec::new();
    for group in groups {
        let body_faces: Vec<_> = group
            .faces
            .iter()
            .filter_map(|id| faces.get(id).cloned())
            .collect();
        let body_loops = body_faces
            .iter()
            .flat_map(|face| &face.loops)
            .filter_map(|id| {
                loops
                    .get_key_value(id)
                    .map(|(&key, value)| (key, value.clone()))
            })
            .collect();
        let mut body = B5Topology {
            complete: false,
            faces: body_faces,
            loops: body_loops,
            chart_senses: group.chart_senses.clone(),
        };
        body.complete =
            group.complete && body.faces.len() == group.faces.len() && graph.closes(&body);
        let WithheldPlan {
            planned: plan_result,
            withheld: withheld_batches,
        } = if body.complete {
            plan_with_withholding(
                admission.context(),
                graph,
                Cow::Owned(body),
                payload,
                refusal,
            )?
        } else {
            WithheldPlan {
                planned: None,
                withheld: Vec::new(),
            }
        };
        let Some((kept, plan)) = plan_result else {
            for (reason, withheld) in &withheld_batches {
                push_withheld_faces(refusal, withheld, false, *reason);
            }
            outcome.refused.extend(&group.faces);
            outcome.refused_alone.insert(group.object_id);
            continue;
        };
        let mut kept = kept.into_owned();
        if planned
            .as_ref()
            .is_some_and(|planned| !planned.edge_ids.is_disjoint(&plan.edge_ids))
        {
            for (reason, withheld) in &withheld_batches {
                push_withheld_faces(refusal, withheld, false, *reason);
            }
            outcome.refused.extend(&group.faces);
            continue;
        }
        let mut plan = plan;
        for face in &kept.faces {
            faces.remove(&face.object_id);
        }
        for loop_id in kept.loops.keys() {
            loops.remove(loop_id);
        }
        for body in &mut plan.ownership.bodies {
            body.group = Some(group.object_id);
            body.hidden = !group.shown;
            if !group.solid && body.kind == BodyKind::Solid {
                body.kind = BodyKind::Sheet;
            } else if group.solid && each_edge_has_even_uses(&kept) {
                body.kind = BodyKind::Solid;
            }
        }
        let transferred_ids: Vec<u32> = kept.faces.iter().map(|face| face.object_id).collect();
        match &mut planned {
            Some(planned) => planned.append(plan)?,
            None => planned = Some(plan),
        }
        for (_, withheld) in &withheld_batches {
            outcome.refused.extend(withheld.iter().copied());
        }
        deferred_withheld.extend(withheld_batches);
        outcome.transferred.extend(transferred_ids);
        planned_faces.append(&mut kept.faces);
        planned_loops.append(&mut kept.loops);
        planned_chart_senses.append(&mut kept.chart_senses);
    }
    let Some(plan) = planned else {
        for (reason, withheld) in &deferred_withheld {
            push_withheld_faces(refusal, withheld, false, *reason);
        }
        graph.topology = B5Topology {
            complete: false,
            faces: faces.into_values().collect(),
            loops,
            chart_senses: base_chart_senses,
        };
        return Ok(outcome);
    };
    graph.topology = B5Topology {
        complete: false,
        faces: planned_faces,
        loops: planned_loops,
        chart_senses: planned_chart_senses,
    };
    let emitted = emit(
        ir,
        annotations,
        graph,
        (&graph.topology, plan),
        payload,
        refusal,
        admission,
    )?;
    if !emitted {
        outcome.refused.append(&mut outcome.transferred);
    }
    for (reason, withheld) in &deferred_withheld {
        push_withheld_faces(refusal, withheld, emitted, *reason);
    }
    Ok(outcome)
}

pub(in crate::families) fn transfer(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    graph: &B5Graph,
    payload: &UnknownId,
    refusal: &mut crate::nurbs::LaneRefusals,
    admission: &mut FamilyEntityAdmission<'_, '_>,
) -> Result<bool, cadmpeg_core::CodecError> {
    let topology = &graph.topology;
    if !topology.complete && (topology.faces.is_empty() || !graph.closes(topology)) {
        return Ok(false);
    }
    let WithheldPlan {
        planned: plan_result,
        withheld: withheld_batches,
    } = plan_with_withholding(
        admission.context(),
        graph,
        Cow::Borrowed(topology),
        payload,
        refusal,
    )?;
    let emitted = match plan_result {
        Some((kept, plan)) => emit(
            ir,
            annotations,
            graph,
            (&kept, plan),
            payload,
            refusal,
            admission,
        )?,
        None => false,
    };
    for (reason, withheld) in &withheld_batches {
        push_withheld_faces(refusal, withheld, emitted, *reason);
    }
    Ok(emitted)
}

fn emit(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    graph: &B5Graph,
    (body, mut plan): (&B5Topology, TransferPlan),
    payload: &UnknownId,
    refusal: &mut crate::nurbs::LaneRefusals,
    admission: &mut FamilyEntityAdmission<'_, '_>,
) -> Result<bool, cadmpeg_core::CodecError> {
    match crate::families::pass_or_limit(
        vertices::emit_vertices(ir, annotations, graph, &plan, admission),
        refusal,
        "b5 emit_vertices",
    ) {
        Some(Ok(())) => {}
        Some(Err(error)) => return Err(error),
        None => return Ok(false),
    }
    let surface_ids = match crate::families::pass_or_limit(
        surfaces::emit_surfaces(ir, annotations, graph, body, &mut plan, refusal, admission),
        refusal,
        "b5 emit_surfaces",
    ) {
        Some(Ok(ids)) => ids,
        Some(Err(error)) => return Err(error),
        None => return Ok(false),
    };
    let pcurve_uses = match crate::families::pass_or_limit(
        pcurves::emit_pcurves(ir, annotations, graph, body, &plan, admission),
        refusal,
        "b5 emit_pcurves",
    ) {
        Some(Ok(uses)) => uses,
        Some(Err(error)) => return Err(error),
        None => return Ok(false),
    };
    let edge_id_map = match crate::families::pass_or_limit(
        edges::emit_edges(
            ir,
            annotations,
            graph,
            payload,
            &mut plan,
            &surface_ids,
            admission,
        ),
        refusal,
        "b5 emit_edges",
    ) {
        Some(Ok(ids)) => ids,
        Some(Err(error)) => return Err(error),
        None => return Ok(false),
    };
    if !faces::emit_faces(
        ir,
        annotations,
        body,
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

enum PlanOutcome {
    Planned(Box<TransferPlan>),
    Withheld {
        faces: Vec<u32>,
        reason: WithheldReason,
    },
    Refused,
}

fn build_plan(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    graph: &B5Graph,
    body: &B5Topology,
    payload: &UnknownId,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<PlanOutcome, cadmpeg_core::CodecError> {
    match (|| -> Option<Result<PlanOutcome, cadmpeg_core::CodecError>> {
        macro_rules! admitted {
            ($result:expr) => {
                match $result {
                    Ok(value) => value,
                    Err(error) => return Some(Err(error)),
                }
            };
        }
        if body.faces.is_empty() {
            return None;
        }

        let ownership = match ownership_plan(ctx, graph, body) {
            Ok(Some(ownership)) => ownership,
            Ok(None) => return None,
            Err(error) => return Some(Err(error)),
        };

        let referenced_surfaces = referenced_surface_ids(
            body.faces.iter().map(|face| face.surface),
            &graph.offset_surfaces,
            &graph.supported_surfaces,
            &graph.extrusion_surfaces,
            &graph.surface_aliases,
        );
        let mut surface_plan = BTreeMap::new();
        let mut missing_surfaces = HashSet::new();
        for surface_id in referenced_surfaces {
            let Some(surface) = graph.surfaces.get(&surface_id) else {
                missing_surfaces.insert(surface_id);
                continue;
            };
            let plan = match surfaces::neutral_surface(
                ctx, surface, graph, surface_id, payload, refusal,
            ) {
                Ok(plan) => plan,
                Err(error) => return Some(Err(error)),
            };
            surface_plan.insert(surface_id, plan);
        }
        if !missing_surfaces.is_empty() {
            let withheld_faces = body
                .faces
                .iter()
                .filter(|face| {
                    referenced_surface_ids(
                        std::iter::once(face.surface),
                        &graph.offset_surfaces,
                        &graph.supported_surfaces,
                        &graph.extrusion_surfaces,
                        &graph.surface_aliases,
                    )
                    .iter()
                    .any(|id| missing_surfaces.contains(id))
                })
                .map(|face| face.object_id)
                .collect::<Vec<_>>();
            if !withheld_faces.is_empty() {
                return Some(Ok(PlanOutcome::Withheld {
                    faces: withheld_faces,
                    reason: WithheldReason::MissingSurface,
                }));
            }
            return None;
        }

        let mut pcurve_plan = BTreeMap::new();
        let mut edge_curve_plan = HashMap::<u32, CurvePlan>::new();
        let mut conflicting_edge_curves = HashSet::<u32>::new();
        let mut edge_helix_plan = HashMap::<u32, HelixPlan>::new();
        let mut edge_support_plan = B5SupportPlan::new();
        let mut loop_senses = BTreeMap::new();
        let mut edge_ids = BTreeSet::new();
        let mut unspanned_pcurves = BTreeSet::new();
        for loop_ in body.loops.values() {
            if loop_.members.is_empty() {
                return None;
            }
            let owner = ownership.loop_owners.get(&loop_.object_id).copied()?;
            if body.faces.get(owner)?.surface != loop_.surface {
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
                            admitted!(merge_curve_plan(
                                ctx,
                                &mut edge_curve_plan,
                                &mut conflicting_edge_curves,
                                edge_id,
                                CurvePlan {
                                    geometry,
                                    parameter_range: None,
                                    cache_fit_tolerance: None,
                                },
                            ));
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
                let surface = graph.surfaces.get(&loop_.surface)?;
                let width = graph.rolling_ball_width(loop_.surface);
                let Some(parameter_range) = pcurve_parameter_domain(pcurve).filter(|_| {
                    width.is_some() || !matches!(surface, B5Surface::RollingBall { .. })
                }) else {
                    unspanned_pcurves.insert(pcurve_id);
                    edge_ids.insert(edge_id);
                    continue;
                };
                let cylinder_reparameterized = matches!(surface, B5Surface::Cylinder { .. });
                let nurbs = crate::nurbs::note_refusal(
                    pcurves::record_spline(pcurve, |uv| neutral_pcurve_point(uv, surface, width))?,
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
                    admitted!(merge_curve_plan(
                        ctx,
                        &mut edge_curve_plan,
                        &mut conflicting_edge_curves,
                        edge_id,
                        plan,
                    ));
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
                        conflicting_edge_curves.insert(edge_id);
                        edge_curve_plan.remove(&edge_id);
                        edge_helix_plan.remove(&edge_id);
                        edge_ids.insert(edge_id);
                        continue;
                    }
                    admitted!(merge_curve_plan(
                        ctx,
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
                    ));
                    if conflicting_edge_curves.contains(&edge_id) {
                        edge_helix_plan.remove(&edge_id);
                    } else {
                        edge_helix_plan.entry(edge_id).or_insert(helix);
                    }
                }
                edge_ids.insert(edge_id);
            }
        }
        let loop_orientation = match orient_loop_members(ctx, body, loop_senses) {
            Ok(faces::LoopOrientation::Oriented(orientation)) => orientation,
            Ok(faces::LoopOrientation::Withheld(bad_loops)) => {
                let withheld_faces = body
                    .faces
                    .iter()
                    .filter(|face| face.loops.iter().any(|id| bad_loops.contains(id)))
                    .map(|face| face.object_id)
                    .collect();
                return Some(Ok(PlanOutcome::Withheld {
                    faces: withheld_faces,
                    reason: WithheldReason::CarrierSenseOrLoop,
                }));
            }
            Ok(faces::LoopOrientation::Refused) => return None,
            Err(error) => return Some(Err(error)),
        };
        let mut face_senses =
            admitted!(ctx.alloc_filled(body.faces.len(), Sense::Forward, "catia b5 face senses"));
        let mut withheld_faces = Vec::new();
        for (index, face) in body.faces.iter().enumerate() {
            match faces::native_carrier_face_sense(graph, body, face, &loop_orientation) {
                Some(sense) => face_senses[index] = sense,
                None if matches!(
                    graph.surfaces.get(&face.surface),
                    Some(B5Surface::UnresolvedNurbs { .. } | B5Surface::Unknown { .. })
                ) => {}
                None => withheld_faces.push(face.object_id),
            }
        }
        if !withheld_faces.is_empty() {
            return Some(Ok(PlanOutcome::Withheld {
                faces: withheld_faces,
                reason: WithheldReason::CarrierSenseOrLoop,
            }));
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
                    vertex
                        .combined_index(graph.vertices.raw_points().len())
                        .and_then(|index| gate_residuals.get(&index).copied()),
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
                used_vertices.insert(vertex.combined_index(graph.vertices.raw_points().len())?);
            }
        }

        if !unspanned_pcurves.is_empty() {
            let ids = Vec::from_iter(unspanned_pcurves);
            refusal.push_note(
                crate::loss::CatiaLossCode::GeometryPcurveSourceUseUntransferred,
                format!(
                    "{} B5 pcurve(s) store an interval that is not a span of their curve or lie on a \
                     rolling ball of unknown width, by object id: {}. The edge uses that name them state no pcurve.",
                    ids.len(),
                    cadmpeg_core::text::NamedCount::of(&ids)
                ),
            );
        }
        Some(Ok(PlanOutcome::Planned(Box::new(TransferPlan {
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
        }))))
    })() {
        Some(result) => result,
        None => Ok(PlanOutcome::Refused),
    }
}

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

#[derive(Clone, PartialEq)]
pub(in crate::families) struct ResolvedRevolutionSurface {
    pub(in crate::families) directrix: NurbsCurve,
    pub(in crate::families) axis_origin: FinitePoint3,
    pub(in crate::families) axis_direction: UnitVector3,
    pub(in crate::families) angular_interval: [f64; 2],
    pub(in crate::families) angular_parameter_interval: [f64; 2],
    pub(in crate::families) parameter_interval: [f64; 2],
}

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
pub(in crate::families) struct ResolvedObjectStreamPcurve {
    pub(in crate::families) surface_object_id: u32,
    pub(in crate::families) carrier: ResolvedPcurveSurface,
    pub(in crate::families) chart: ArcChart,
    pub(in crate::families) geometry: PcurveGeometry,
    pub(in crate::families) parameter_range: [f64; 2],
}

#[derive(Clone, PartialEq)]
pub(in crate::families) enum ResolvedPcurveSurface {
    Geometry(SurfaceGeometry),
    RollingBall {
        carrier_object_id: u32,
        definition: Box<ProceduralSurfaceDefinition>,
    },
}

pub(in crate::families) fn resolved_object_stream_pcurve(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    pcurve: &crate::families::a5a8::records::A8Pcurve,
    graph: &B5Graph,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<ResolvedObjectStreamPcurve>, cadmpeg_core::CodecError> {
    let (Some(surface), Some(plan)) = (
        graph.surfaces.get(&pcurve.support_id),
        resolved_neutral_surface(ctx, graph, pcurve.support_id, refusal)?,
    ) else {
        return Ok(None);
    };
    let arcs = plan.arcs();
    let carrier = match plan {
        SurfacePlan {
            procedure:
                Some(SurfaceProcedure::RollingBall {
                    carrier_object_id,
                    definition,
                }),
            ..
        } => ResolvedPcurveSurface::RollingBall {
            carrier_object_id,
            definition,
        },
        plan => match plan.known_geometry() {
            Some(geometry) => ResolvedPcurveSurface::Geometry(geometry),
            None => return Ok(None),
        },
    };
    let Some((knots, control_points)) = pcurve.bspline() else {
        return Ok(None);
    };
    let rolling_ball_width = graph.rolling_ball_width(pcurve.support_id);
    let Some(control_points) = control_points
        .into_iter()
        .map(|point| pcurves::neutral_pcurve_point(point.get(), surface, rolling_ball_width))
        .collect::<Option<Vec<_>>>()
    else {
        return Ok(None);
    };
    let Some(nurbs) = crate::nurbs::note_refusal(
        PcurveNurbs::from_lanes(
            crate::families::a5a8::records::A8Pcurve::DEGREE,
            knots,
            control_points,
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

#[derive(Clone, PartialEq)]
pub(in crate::families) struct ResolvedExtrusionSupport {
    pub(in crate::families) surface_object_id: u32,
    pub(in crate::families) surface: SurfaceGeometry,
}

#[derive(Clone, PartialEq)]
pub(in crate::families) enum ResolvedExtrusionDirectrix {
    SurfaceCurve {
        support: ResolvedExtrusionSupport,
        curve: CurveGeometry,
    },
    Offset {
        source_object_id: u32,
        support: ResolvedExtrusionSupport,
        source_curve: CurveGeometry,
        source_parameter_range: IncreasingParameterInterval,
        distance: FiniteReal,
        direction: UnitVector3,
    },
}

#[derive(Clone, PartialEq)]
pub(in crate::families) struct ResolvedExtrusionSurface {
    pub(in crate::families) surface_object_id: u32,
    pub(in crate::families) directrix_object_id: u32,
    pub(in crate::families) directrix_parameter_range: IncreasingParameterInterval,
    pub(in crate::families) direction: UnitVector3,
    pub(in crate::families) parameter_bounds: [IncreasingParameterInterval; 2],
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

#[derive(Clone, PartialEq)]
pub(in crate::families) enum ResolvedOffsetSupport {
    Geometry(SurfaceGeometry),
    Extrusion(Box<ResolvedExtrusionSurface>),
}

/// Exact offset construction resolved from a B5 class-`30` object.
#[derive(Clone, PartialEq)]
pub(in crate::families) struct ResolvedOffsetSurface {
    pub(in crate::families) carrier_object_id: u32,
    pub(in crate::families) support_object_id: u32,
    pub(in crate::families) support: ResolvedOffsetSupport,
    pub(in crate::families) distance: FiniteReal,
    pub(in crate::families) parameter_bounds: [IncreasingParameterInterval; 2],
}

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
    let curve =
        pcurves::parameterized_lift(ctx, &pcurve, source_surface, &graph.profiles, refusal)?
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
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)) => {
            nurbs_domain_knots(curve.degree(), curve.knots(), curve.pole_count()).is_some_and(
                |domain| {
                    range.endpoints().into_iter().all(|value| {
                        cadmpeg_ir::scalar::parameter_in_domain(value, domain, 64.0 * f64::EPSILON)
                    })
                },
            )
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Line(_) | SolvedCurveGeometry::Circle(_)) => {
            true
        }
        _ => false,
    }
}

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
    Ok(
        nurbs_domain_knots(curve.degree(), curve.knots(), curve.pole_count())
            .is_some_and(|domain| {
                domain.into_iter().all(|value| {
                    cadmpeg_ir::scalar::parameter_in_domain(
                        value,
                        interval.endpoints(),
                        64.0 * f64::EPSILON,
                    )
                })
            })
            .then_some(curve),
    )
}

/// The class-`30` construction of a surface and its record id. The chart of a
/// cone carrier does not state the offset, so that construction is reported.
fn transferred_offset<'a>(
    graph: &'a B5Graph,
    surface_id: u32,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Option<(u32, &'a B5OffsetSurface)> {
    let construction_id = graph.canonical_surface_id(surface_id)?;
    let offset = graph.offset_surfaces.get(&construction_id)?;
    if offset.carrier_kind == super::graph::B5OffsetCarrierKind::Cone {
        refusal.push_b5_cone_offset(construction_id);
        return None;
    }
    Some((construction_id, offset))
}

pub(in crate::families) fn resolved_offset_surface(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    graph: &B5Graph,
    surface_id: u32,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<ResolvedOffsetSurface>, cadmpeg_core::CodecError> {
    let Some((construction_id, offset)) = transferred_offset(graph, surface_id, refusal) else {
        return Ok(None);
    };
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
        let Some((id, inner)) = transferred_offset(graph, source, refusal) else {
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
        let offset = cadmpeg_ir::math::array::sub(*point, center);
        (cadmpeg_ir::math::array::norm(offset) - radius).abs() <= POINT_TOLERANCE
            && cadmpeg_ir::math::array::dot(offset, axis).abs() <= POINT_TOLERANCE
    })
}

#[cfg(test)]
mod tests;
