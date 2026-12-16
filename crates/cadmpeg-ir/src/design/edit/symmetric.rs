// SPDX-License-Identifier: Apache-2.0
//! Resolution of a symmetric `Extrude` span's measurement convention (`Total`
//! vs `PerSide`) from unambiguous stored input and after evaluation states.

use std::collections::{HashMap, HashSet};

use super::history::{ContainerOrder, History};
use crate::design::construction::Construction;
use crate::design::container::{Container, Rollback};
use crate::design::dimension::Dimension;
use crate::design::evaluation::{EvaluationStatus, StateBase};
use crate::design::feature::FeatureOperation;
use crate::design::ids::{ConfigurationId, FeatureId};
use crate::design::ops::sketch::SketchPlane;
use crate::design::ops::swept::{Extrude, ExtrudeDirection, ExtrudeOrigin};
use crate::design::options::{Boolean, SymmetricMeasure};
use crate::design::refs::{EntityRef, Evaluated, Member, Position};
use crate::design::scope::DesignScope;
use crate::design::selection::{NativeOwner, PickTarget, Picks};
use crate::document::Topology;
use crate::geometry::analytic::PlaneSurface;
use crate::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use crate::ids::{BodyId, FaceId, ProductDefinitionId, RegionId, ShellId, SurfaceId};
use crate::math::portable::Portable;
use crate::math::{Point3, Vector3};
use crate::topology::Face;
use crate::transform::Transform;
use crate::units::{FinitePoint3, UnitVector3};
use crate::CadIr;
use cadmpeg_core::decode::ResourceLimits;

/// Minimum linear cap-plane match tolerance (mm) used even when document
/// tolerances are narrower.
const MIN_CAP_LINEAR_TOLERANCE_MM: f64 = 1.0e-6;
/// Minimum sine-of-angle tolerance used to classify cap planes as parallel to
/// the extrusion axis under finite affine transforms.
const MIN_CAP_ANGULAR_SIN_TOLERANCE: f64 = 1.0e-9;

fn cap_match_tolerances(ir: &CadIr) -> (f64, f64) {
    (
        ir.tolerances.linear.get().max(MIN_CAP_LINEAR_TOLERANCE_MM),
        ir.tolerances
            .angular
            .get()
            .portable_sin()
            .max(MIN_CAP_ANGULAR_SIN_TOLERANCE),
    )
}

/// How an empty input state is handled when a feature sits at the start of its
/// root ordered container with no stored `Start` evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SymmetricStartPolicy {
    /// Require a stored evaluation or current state at `Position::Start`.
    RequireStoredState,
    /// Permit an empty starting body set when no preceding evaluation exists at
    /// `Position::Start` (used when the source decoder already verified that
    /// the timeline scope begins from an empty modeling state).
    VerifiedEmptyStart,
}

impl CadIr {
    /// Resolves the [`SymmetricMeasure`] of symmetric `Extrude` feature
    /// `feature` in `configuration`.
    ///
    /// Explicit measures (`Some(Total)` or `Some(PerSide)`) are returned
    /// unchanged. When the measure is `None` and the positive `amount` evaluates
    /// to a positive finite length, this checks the feature's own stored input
    /// and immediate-after evaluation states for unambiguous cap planes at
    /// `±amount/2` (`Total`) or `±amount` (`PerSide`) relative to the resolved
    /// measurement origin plane along the extrusion axis.
    ///
    /// Returns `None` when evidence is missing, duplicate, non-current,
    /// ambiguous, off-center, or conflicting.
    #[must_use]
    pub fn resolve_symmetric_extrude_measure(
        &self,
        feature: &FeatureId,
        configuration: Option<&ConfigurationId>,
        limits: &ResourceLimits,
    ) -> Option<SymmetricMeasure> {
        self.resolve_symmetric_extrude_measure_with_policy(
            feature,
            configuration,
            limits,
            SymmetricStartPolicy::RequireStoredState,
        )
    }

    /// Resolves the [`SymmetricMeasure`] of symmetric `Extrude` feature
    /// `feature` using `start_policy` when the feature starts at the root of an
    /// ordered container with no explicit `Start` state.
    #[must_use]
    pub fn resolve_symmetric_extrude_measure_with_policy(
        &self,
        feature: &FeatureId,
        configuration: Option<&ConfigurationId>,
        limits: &ResourceLimits,
        start_policy: SymmetricStartPolicy,
    ) -> Option<SymmetricMeasure> {
        let def = self.feature_definition_in(feature, configuration).ok()?;
        let FeatureOperation::Extrude(extrude) = &def.operation else {
            return None;
        };
        let Some(crate::design::ops::shared::Span::Symmetric {
            amount: Some(amount_dim),
            measure,
            limit: None,
        }) = &extrude.span
        else {
            if let Some(crate::design::ops::shared::Span::Symmetric {
                measure: Some(explicit),
                ..
            }) = &extrude.span
            {
                return Some(*explicit);
            }
            return None;
        };
        if let Some(explicit) = *measure {
            return Some(explicit);
        }

        // Stateless / suppressed features do not have meaningful geometric cap proofs.
        if self.is_stateless(feature, configuration).ok()? {
            return None;
        }

        let ctx = resolve_feature_context(self, feature)?;
        if ctx.scope.unstated.is_some() {
            return None;
        }

        let amount = self.eval_length_in(amount_dim, &ctx.scope.definition, configuration)?;
        if !amount.is_finite() || amount <= 0.0 {
            return None;
        }

        let after_topo = resolve_unique_state_at(
            self,
            ctx.scope,
            configuration,
            &Position::After(Member::Feature(feature.clone())),
            limits,
        )?;
        let before_topo = resolve_input_state(
            self,
            &ctx.history,
            ctx.scope,
            &ctx.path,
            configuration,
            limits,
            start_policy,
        )?;

        let (origin_point, axis) =
            resolve_extrude_origin_and_axis(self, ctx.scope, extrude, &before_topo, configuration)?;

        let (linear_tol, angular_sin_tol) = cap_match_tolerances(self);

        let before_index =
            TopologyPlaneIndex::new(&before_topo, axis, origin_point, angular_sin_tol);
        let after_index = TopologyPlaneIndex::new(&after_topo, axis, origin_point, angular_sin_tol);

        let before_faces: HashSet<&FaceId> =
            before_topo.faces.iter().map(|face| &face.id).collect();
        let new_caps: Vec<(f64, Option<&BodyId>)> = after_topo
            .faces
            .iter()
            .filter(|face| !before_faces.contains(&face.id))
            .filter_map(|face| after_index.plane_offset(&face.id))
            .collect();

        if new_caps.is_empty() {
            return None;
        }

        let allows_split_faces = matches!(extrude.output.boolean, Some(Boolean::Apply { .. }));
        let matches_total = candidate_matches(
            amount * 0.5,
            &new_caps,
            &before_index,
            allows_split_faces,
            linear_tol,
        );
        let matches_per_side = candidate_matches(
            amount,
            &new_caps,
            &before_index,
            allows_split_faces,
            linear_tol,
        );

        match (matches_total, matches_per_side) {
            (true, false) => Some(SymmetricMeasure::Total),
            (false, true) => Some(SymmetricMeasure::PerSide),
            _ => None,
        }
    }

    fn eval_length_in(
        &self,
        dim: &Dimension<crate::scalar::Length>,
        feature_scope: &ProductDefinitionId,
        configuration: Option<&ConfigurationId>,
    ) -> Option<f64> {
        let use_active_fallback = match dim {
            Dimension::Literal(_) => false,
            Dimension::Parameter(p) | Dimension::Negated(p) => {
                let param = self.design_parameter(p).ok()?;
                &param.scope != feature_scope
            }
        };
        let len = self
            .dimension_value_in(dim, configuration, use_active_fallback)
            .ok()??;
        Some(len.get())
    }

    fn eval_bool_in(
        &self,
        dim: &Dimension<bool>,
        feature_scope: &ProductDefinitionId,
        configuration: Option<&ConfigurationId>,
    ) -> Option<bool> {
        let use_active_fallback = match dim {
            Dimension::Literal(_) => false,
            Dimension::Parameter(p) | Dimension::Negated(p) => {
                let param = self.design_parameter(p).ok()?;
                &param.scope != feature_scope
            }
        };
        self.dimension_value_in(dim, configuration, use_active_fallback)
            .ok()?
    }
}

struct FeatureContext<'a> {
    history: History,
    path: Vec<super::history::Step>,
    scope: &'a DesignScope,
}

fn resolve_feature_context<'a>(ir: &'a CadIr, feature: &FeatureId) -> Option<FeatureContext<'a>> {
    let target = Member::Feature(feature.clone());
    // Reject if the feature is omitted from containers or placed more than once.
    let mut placement_count = 0usize;
    let mut rolled_back = false;
    for container in &ir.design.containers {
        match container {
            Container::Ordered {
                members, rollback, ..
            } => {
                let matches: Vec<usize> = members
                    .iter()
                    .enumerate()
                    .filter_map(|(i, member)| (*member == target).then_some(i))
                    .collect();
                placement_count += matches.len();
                if let (Some(&idx), Some(Rollback::Before(mark))) = (matches.first(), rollback) {
                    let mark_idx = members.iter().position(|member| member == mark)?;
                    if idx >= mark_idx {
                        rolled_back = true;
                    }
                }
            }
            Container::Unordered { members, .. } | Container::Unstated { members, .. } => {
                if members.contains(&target) {
                    placement_count += 1;
                }
            }
        }
    }
    if placement_count != 1 || rolled_back {
        return None;
    }

    let history = History::new(&ir.design);
    let path = history.path(&target)?.to_vec();
    if path.is_empty()
        || !path
            .iter()
            .all(|step| step.order == ContainerOrder::Ordered)
    {
        return None;
    }
    let root_container = &path.first()?.container;
    let mut matching_scopes = ir
        .design
        .scopes
        .iter()
        .filter(|scope| scope.roots.iter().any(|root| root == root_container));
    let scope = matching_scopes.next()?;
    if matching_scopes.next().is_some() {
        return None;
    }
    Some(FeatureContext {
        history,
        path,
        scope,
    })
}

fn resolve_input_state(
    ir: &CadIr,
    history: &History,
    scope: &DesignScope,
    path: &[super::history::Step],
    configuration: Option<&ConfigurationId>,
    limits: &ResourceLimits,
    start_policy: SymmetricStartPolicy,
) -> Option<Topology> {
    let mut depth = path.len();
    while depth > 0 {
        let step = &path[depth - 1];
        let (ContainerOrder::Ordered, members) = history.members(step.container.as_str())? else {
            return None;
        };
        for member in members.get(..step.index)?.iter().rev() {
            let pos = Position::After(member.clone());
            match try_unique_state_at(ir, scope, configuration, &pos, limits) {
                StateLookup::Found(topo) => return Some(*topo),
                StateLookup::Invalid => return None,
                StateLookup::Absent => match member {
                    Member::Feature(prev_id) => {
                        if ir.is_stateless(prev_id, configuration).ok()? {
                            continue;
                        }
                        return None;
                    }
                    Member::Container(_) => {
                        if container_subtree_stateless(ir, history, member, configuration)? {
                            continue;
                        }
                        return None;
                    }
                },
            }
        }
        if depth == 1 {
            let start_pos = Position::Start(step.container.clone());
            return match try_unique_state_at(ir, scope, configuration, &start_pos, limits) {
                StateLookup::Found(topo) => Some(*topo),
                StateLookup::Invalid => None,
                StateLookup::Absent => {
                    if start_policy == SymmetricStartPolicy::VerifiedEmptyStart {
                        Some(Topology::default())
                    } else {
                        None
                    }
                }
            };
        }
        depth -= 1;
    }
    None
}

fn container_subtree_stateless(
    ir: &CadIr,
    history: &History,
    member: &Member,
    configuration: Option<&ConfigurationId>,
) -> Option<bool> {
    for inner in history.members_under(member) {
        if let Member::Feature(fid) = inner {
            if !ir.is_stateless(&fid, configuration).ok()? {
                return Some(false);
            }
        }
    }
    Some(true)
}

enum StateLookup {
    Found(Box<Topology>),
    Absent,
    Invalid,
}

fn resolve_unique_state_at(
    ir: &CadIr,
    scope: &DesignScope,
    configuration: Option<&ConfigurationId>,
    pos: &Position,
    limits: &ResourceLimits,
) -> Option<Topology> {
    match try_unique_state_at(ir, scope, configuration, pos, limits) {
        StateLookup::Found(topo) => Some(*topo),
        StateLookup::Absent | StateLookup::Invalid => None,
    }
}

fn try_unique_state_at(
    ir: &CadIr,
    scope: &DesignScope,
    configuration: Option<&ConfigurationId>,
    pos: &Position,
    limits: &ResourceLimits,
) -> StateLookup {
    let matches: Vec<_> = ir
        .design
        .evaluations
        .iter()
        .filter(|eval| {
            eval.scope == scope.definition
                && eval.configuration.as_ref() == configuration
                && matches!(&eval.of, Evaluated::State(eval_pos) if eval_pos == pos)
        })
        .collect();
    if matches.len() > 1 {
        return StateLookup::Invalid;
    }
    if let Some(eval) = matches.first() {
        if !evaluation_chain_is_current(ir, &eval.id, limits) {
            return StateLookup::Invalid;
        }
        return match ir.resolved_evaluation_state(&eval.id, limits) {
            Ok(resolved) => StateLookup::Found(Box::new(resolved.records().clone())),
            Err(_) => StateLookup::Invalid,
        };
    }

    // Fall back to `scope.current` only for the scope's active configuration.
    if configuration != scope.active_configuration.as_ref() {
        return StateLookup::Absent;
    }
    let current_count = scope
        .current
        .iter()
        .filter(|current| &current.at == pos)
        .count();
    if current_count > 1 {
        return StateLookup::Invalid;
    }
    if current_count == 1 {
        return match ir.resolved_current_state_view(&scope.definition, pos) {
            Ok(view) => StateLookup::Found(Box::new(view.records().clone())),
            Err(_) => StateLookup::Invalid,
        };
    }
    StateLookup::Absent
}

fn evaluation_chain_is_current(
    ir: &CadIr,
    start: &crate::design::ids::EvaluationId,
    limits: &ResourceLimits,
) -> bool {
    let mut cur = Some(start);
    let mut steps = 0u64;
    let mut seen = HashSet::new();
    while let Some(id) = cur {
        if !seen.insert(id) || steps > limits.max_state_chain_depth {
            return false;
        }
        steps += 1;
        let Some(eval) = ir.design.evaluations.iter().find(|e| &e.id == id) else {
            return false;
        };
        if eval.status != EvaluationStatus::Current {
            return false;
        }
        let Some(content) = &eval.content else {
            return false;
        };
        cur = match &content.base {
            StateBase::Evaluation(next) => Some(next),
            StateBase::Empty | StateBase::Current(_) => None,
        };
    }
    true
}

fn construction_value<'a, K: crate::design::construction::ConstructionKind>(
    construction: &'a Construction<K>,
    scope: &DesignScope,
    configuration: Option<&ConfigurationId>,
) -> Option<&'a K::Value> {
    if configuration == scope.active_configuration.as_ref() {
        construction.resolved.as_ref()
    } else {
        let cid = configuration?;
        construction.resolved_in.get(cid)
    }
}

fn resolve_extrude_origin_and_axis(
    ir: &CadIr,
    scope: &DesignScope,
    extrude: &Extrude,
    before_topo: &Topology,
    configuration: Option<&ConfigurationId>,
) -> Option<(FinitePoint3, UnitVector3)> {
    let Picks::Named(picks) = &extrude.profile.picks else {
        return None;
    };
    let picks = picks.as_slice();
    if picks.is_empty() {
        return None;
    }

    let (linear_tol, angular_sin_tol) = cap_match_tolerances(ir);
    let before_index = TopologyPlaneIndex::raw(before_topo);

    let mut profile_origin: Option<FinitePoint3> = None;
    let mut profile_normal: Option<UnitVector3> = None;

    for pick in picks {
        if pick.context.is_some() {
            return None;
        }
        let (orig, norm) = match &pick.target {
            PickTarget::Sketch(sketch_id)
            | PickTarget::SketchRegion {
                sketch: sketch_id, ..
            }
            | PickTarget::SketchLoopRegion {
                sketch: sketch_id, ..
            }
            | PickTarget::Native {
                within: Some(NativeOwner::Sketch(sketch_id)),
            } => {
                let mut matching = ir.design.sketches.iter().filter(|sk| &sk.id == sketch_id);
                let sketch = matching.next()?;
                if matching.next().is_some() {
                    return None;
                }
                let SketchPlane::Placed(frame_const) = &sketch.plane else {
                    return None;
                };
                let frame = construction_value(frame_const, scope, configuration)?;
                (frame.origin, frame.z_axis)
            }
            PickTarget::Entity(_)
            | PickTarget::Native {
                within: None | Some(NativeOwner::Feature(_) | NativeOwner::Container(_)),
            } => {
                let resolved_targets = pick.resolved.as_ref()?;
                if resolved_targets.is_empty() {
                    return None;
                }
                let mut found: Option<(FinitePoint3, UnitVector3)> = None;
                for item in resolved_targets {
                    let EntityRef::Face(face_id) = item else {
                        return None;
                    };
                    let (f_orig, f_norm, _) = before_index.face_plane(face_id)?;
                    match &found {
                        None => found = Some((f_orig, f_norm)),
                        Some((p0, n0)) => {
                            if !planes_coincident(
                                *p0,
                                *n0,
                                f_orig,
                                f_norm,
                                linear_tol,
                                angular_sin_tol,
                            ) {
                                return None;
                            }
                        }
                    }
                }
                found?
            }
            _ => return None,
        };

        match (&profile_origin, &profile_normal) {
            (None, None) => {
                profile_origin = Some(orig);
                profile_normal = Some(norm);
            }
            (Some(p0), Some(n0)) => {
                if !planes_coincident(*p0, *n0, orig, norm, linear_tol, angular_sin_tol) {
                    return None;
                }
            }
            _ => return None,
        }
    }

    let profile_origin = profile_origin?;
    let profile_normal = profile_normal?;

    let travel_dir = match &extrude.direction {
        None => profile_normal,
        Some(ExtrudeDirection::ProfileNormal { reversed }) => {
            let rev = match reversed {
                None => false,
                Some(dim) => ir.eval_bool_in(dim, &scope.definition, configuration)?,
            };
            if rev {
                let v: Vector3 = profile_normal.into();
                UnitVector3::new(Vector3::new(-v.x, -v.y, -v.z))?
            } else {
                profile_normal
            }
        }
        Some(ExtrudeDirection::Along { direction, .. }) => {
            let dir = *construction_value(direction, scope, configuration)?;
            if !vectors_parallel(dir, profile_normal, angular_sin_tol) {
                return None;
            }
            dir
        }
    };

    let origin_point = match &extrude.origin {
        None | Some(ExtrudeOrigin::ProfilePlane) => profile_origin,
        Some(ExtrudeOrigin::Offset(dim)) => {
            let offset = ir.eval_length_in(dim, &scope.definition, configuration)?;
            if !offset.is_finite() {
                return None;
            }
            let dir_vec: Vector3 = travel_dir.into();
            let base_pt: Point3 = profile_origin.into();
            let shifted = Point3::new(
                base_pt.x + dir_vec.x * offset,
                base_pt.y + dir_vec.y * offset,
                base_pt.z + dir_vec.z * offset,
            );
            FinitePoint3::new(shifted)?
        }
        Some(ExtrudeOrigin::Plane(plane_const)) => {
            let plane = construction_value(plane_const, scope, configuration)?;
            if !vectors_parallel(plane.normal, profile_normal, angular_sin_tol) {
                return None;
            }
            plane.origin
        }
        Some(ExtrudeOrigin::Point(pt_const)) => {
            *construction_value(pt_const, scope, configuration)?
        }
        Some(ExtrudeOrigin::Faces { .. }) => return None,
    };

    Some((origin_point, travel_dir))
}

fn vectors_parallel(a: UnitVector3, b: UnitVector3, angular_sin_tol: f64) -> bool {
    let va: Vector3 = a.into();
    let vb: Vector3 = b.into();
    let cross = Vector3::new(
        va.y * vb.z - va.z * vb.y,
        va.z * vb.x - va.x * vb.z,
        va.x * vb.y - va.y * vb.x,
    );
    let cross_norm = (cross.x * cross.x + cross.y * cross.y + cross.z * cross.z).sqrt();
    cross_norm <= angular_sin_tol
}

fn planes_coincident(
    p0: FinitePoint3,
    n0: UnitVector3,
    p1: FinitePoint3,
    n1: UnitVector3,
    linear_tol: f64,
    angular_sin_tol: f64,
) -> bool {
    if !vectors_parallel(n0, n1, angular_sin_tol) {
        return false;
    }
    let delta = Vector3::new(p1.x - p0.x, p1.y - p0.y, p1.z - p0.z);
    let vn0: Vector3 = n0.into();
    let dist = (delta.x * vn0.x + delta.y * vn0.y + delta.z * vn0.z).abs();
    dist <= linear_tol
}

fn signed_plane_offset(
    face_origin: FinitePoint3,
    ref_origin: FinitePoint3,
    axis: UnitVector3,
) -> Option<f64> {
    let va: Vector3 = axis.into();
    let d = (face_origin.x - ref_origin.x) * va.x
        + (face_origin.y - ref_origin.y) * va.y
        + (face_origin.z - ref_origin.z) * va.z;
    d.is_finite().then_some(d)
}

struct TopologyPlaneIndex<'a> {
    faces: HashMap<&'a FaceId, &'a Face>,
    surfaces: HashMap<&'a SurfaceId, &'a crate::geometry::Surface>,
    shell_to_body: HashMap<&'a ShellId, &'a BodyId>,
    body_transforms: HashMap<&'a BodyId, Transform>,
    parallel_offsets_all: Vec<f64>,
    parallel_offsets_by_body: HashMap<&'a BodyId, Vec<f64>>,
    face_parallel_offset: HashMap<&'a FaceId, (f64, Option<&'a BodyId>)>,
}

impl<'a> TopologyPlaneIndex<'a> {
    fn raw(topo: &'a Topology) -> Self {
        let faces = topo.faces.iter().map(|f| (&f.id, f)).collect();
        let surfaces = topo.surfaces.iter().map(|s| (&s.id, s)).collect();
        let body_transforms = topo
            .bodies
            .iter()
            .filter_map(|b| b.transform.map(|t| (&b.id, t)))
            .collect();
        let region_to_body: HashMap<&RegionId, &BodyId> =
            topo.regions.iter().map(|r| (&r.id, &r.body)).collect();
        let shell_to_body = topo
            .shells
            .iter()
            .filter_map(|sh| region_to_body.get(&sh.region).map(|&bid| (&sh.id, bid)))
            .collect();
        Self {
            faces,
            surfaces,
            shell_to_body,
            body_transforms,
            parallel_offsets_all: Vec::new(),
            parallel_offsets_by_body: HashMap::new(),
            face_parallel_offset: HashMap::new(),
        }
    }

    fn new(
        topo: &'a Topology,
        axis: UnitVector3,
        ref_origin: FinitePoint3,
        angular_sin_tol: f64,
    ) -> Self {
        let mut index = Self::raw(topo);
        for face in &topo.faces {
            if let Some((f_orig, f_norm, body_id)) = index.face_plane(&face.id) {
                if vectors_parallel(f_norm, axis, angular_sin_tol) {
                    if let Some(d) = signed_plane_offset(f_orig, ref_origin, axis) {
                        index.face_parallel_offset.insert(&face.id, (d, body_id));
                        index.parallel_offsets_all.push(d);
                        if let Some(bid) = body_id {
                            index
                                .parallel_offsets_by_body
                                .entry(bid)
                                .or_default()
                                .push(d);
                        }
                    }
                }
            }
        }
        index
    }

    fn face_plane(
        &self,
        face_id: &FaceId,
    ) -> Option<(FinitePoint3, UnitVector3, Option<&'a BodyId>)> {
        let face = self.faces.get(face_id)?;
        let surface = self.surfaces.get(&face.surface)?;
        let solved = match &surface.geometry {
            SurfaceGeometry::Solved(sg) => sg,
            SurfaceGeometry::Procedural {
                cache: Some(sg), ..
            } => sg,
            SurfaceGeometry::Procedural { cache: None, .. } => return None,
        };
        let (local_plane, surf_tx) = leaf_plane(solved)?;
        let body_id = self.shell_to_body.get(&face.shell).copied();
        let local_normal = UnitVector3::new(*local_plane.frame().axis().as_raw())?;
        let combined_tx = match (
            body_id.and_then(|bid| self.body_transforms.get(bid)),
            surf_tx,
        ) {
            (Some(&btx), Some(stx)) => btx.compose(stx).ok()?,
            (Some(&btx), None) => btx,
            (None, Some(stx)) => stx,
            (None, None) => {
                return Some((local_plane.origin(), local_normal, body_id));
            }
        };
        let origin = combined_tx.apply_point(local_plane.origin().into())?;
        let normal = combined_tx.apply_normal(*local_plane.frame().axis().as_raw())?;
        Some((origin, normal, body_id))
    }

    fn plane_offset(&self, face_id: &FaceId) -> Option<(f64, Option<&'a BodyId>)> {
        self.face_parallel_offset.get(face_id).copied()
    }

    fn has_plane_near(&self, offset: f64, body_id: Option<&BodyId>, linear_tol: f64) -> bool {
        let list = body_id
            .and_then(|bid| self.parallel_offsets_by_body.get(bid))
            .unwrap_or(&self.parallel_offsets_all);
        list.iter().any(|&d| (d - offset).abs() <= linear_tol)
    }
}

fn leaf_plane(mut sg: &SolvedSurfaceGeometry) -> Option<(&PlaneSurface, Option<Transform>)> {
    let mut tx: Option<Transform> = None;
    loop {
        match sg {
            SolvedSurfaceGeometry::Plane(plane) => return Some((plane, tx)),
            SolvedSurfaceGeometry::Transformed(placed) => {
                let ptx = *placed.transform();
                tx = Some(match tx {
                    Some(prev) => prev.compose(ptx).ok()?,
                    None => ptx,
                });
                sg = placed.basis();
            }
            _ => return None,
        }
    }
}

fn candidate_matches(
    half_span: f64,
    new_caps: &[(f64, Option<&BodyId>)],
    before_index: &TopologyPlaneIndex<'_>,
    allows_split_faces: bool,
    linear_tol: f64,
) -> bool {
    let mut saw_pos = false;
    let mut saw_neg = false;
    for &(d, body_id) in new_caps {
        let near_pos = (d - half_span).abs() <= linear_tol;
        let near_neg = (d + half_span).abs() <= linear_tol;
        if near_pos {
            saw_pos = true;
        }
        if near_neg {
            saw_neg = true;
        }
        if !near_pos && !near_neg {
            // For a Boolean join/cut/intersect, existing planar target faces split
            // by the tool retain their plane offset on the modified body. Any
            // new parallel face on a plane not already in the input state (or on
            // a NewBody extrusion) is an off-center/conflicting cap.
            if !allows_split_faces || !before_index.has_plane_near(d, body_id, linear_tol) {
                return false;
            }
        }
    }
    saw_pos && saw_neg
}
