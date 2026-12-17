// SPDX-License-Identifier: Apache-2.0
//! Resolution of a symmetric `Extrude` span's measurement convention (`Total`
//! vs `PerSide`) from unambiguous stored input and after evaluation states.

use std::collections::{HashMap, HashSet};

use super::history::{ContainerOrder, History};
use crate::design::construction::Construction;
use crate::design::container::{Container, Rollback};
use crate::design::dimension::Dimension;
use crate::design::evaluation::{EvaluationStatus, StateBase, StateDelta};
use crate::design::feature::FeatureOperation;
use crate::design::ids::{ConfigurationId, FeatureId};
use crate::design::ops::sketch::SketchPlane;
use crate::design::ops::swept::{Extrude, ExtrudeDirection, ExtrudeOrigin};
use crate::design::options::{Boolean, SymmetricMeasure};
use crate::design::refs::{EntityRef, Evaluated, Member, Position, RecordRef};
use crate::design::scope::DesignScope;
use crate::design::selection::{NativeOwner, PickTarget, Picks};
use crate::document::Topology;
use crate::geometry::analytic::PlaneSurface;
use crate::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use crate::ids::{BodyId, FaceId, ProductDefinitionId, RegionId, ShellId, SurfaceId};
use crate::index::identities::FastBuildHasher;
use crate::math::portable::Portable;
use crate::math::{Point3, Vector3};
use crate::topology::Face;
use crate::transform::Transform;
use crate::units::{FinitePoint3, UnitVector3};
use crate::CadIr;
use cadmpeg_core::decode::ResourceLimits;

type FastMap<K, V> = HashMap<K, V, FastBuildHasher>;
type FastSet<K> = HashSet<K, FastBuildHasher>;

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

    /// Resolves the [`SymmetricMeasure`] of each symmetric `Extrude` request
    /// in `requests` in a single incremental pass per scope evaluation tree.
    ///
    /// Produces the exact same result per entry as calling
    /// [`Self::resolve_symmetric_extrude_measure_with_policy`] on each request.
    #[must_use]
    pub fn resolve_symmetric_extrude_measures_with_policy(
        &self,
        requests: &[(&FeatureId, Option<&ConfigurationId>, SymmetricStartPolicy)],
        limits: &ResourceLimits,
    ) -> Vec<Option<SymmetricMeasure>> {
        resolve_batch(self, requests, limits)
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
    let before_index = TopologyPlaneIndex::raw(before_topo);
    resolve_extrude_origin_and_axis_with(ir, scope, extrude, configuration, |face_id| {
        before_index.face_plane(face_id)
    })
}

fn resolve_extrude_origin_and_axis_with<'a>(
    ir: &CadIr,
    scope: &DesignScope,
    extrude: &Extrude,
    configuration: Option<&ConfigurationId>,
    face_plane: impl Fn(&FaceId) -> Option<(FinitePoint3, UnitVector3, Option<&'a BodyId>)>,
) -> Option<(FinitePoint3, UnitVector3)> {
    let Picks::Named(picks) = &extrude.profile.picks else {
        return None;
    };
    let picks = picks.as_slice();
    if picks.is_empty() {
        return None;
    }

    let (linear_tol, angular_sin_tol) = cap_match_tolerances(ir);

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
                    let (f_orig, f_norm, _) = face_plane(face_id)?;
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

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum BatchRoot {
    Empty,
    Current {
        scope_idx: usize,
        current_idx: usize,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum StateSource {
    Root(BatchRoot),
    Eval(usize),
}

#[derive(Clone, Copy)]
enum ChainInfo {
    Valid {
        depth: u64,
        root: BatchRoot,
        parent: Option<usize>,
    },
    Invalid,
}

#[derive(Clone, Copy)]
enum StateEvalMatch {
    Unique(usize),
    Duplicate,
}

#[derive(Default, Clone, Copy)]
struct PlacementStatus {
    count: usize,
    rolled_back: bool,
}

#[derive(Clone, Copy)]
struct PlaneSpec {
    origin: FinitePoint3,
    normal: UnitVector3,
    raw_axis: Vector3,
    surf_tx: Option<Transform>,
}

fn surface_plane_spec(geom: &SurfaceGeometry) -> Option<PlaneSpec> {
    let solved = match geom {
        SurfaceGeometry::Solved(sg) => sg,
        SurfaceGeometry::Procedural {
            cache: Some(sg), ..
        } => sg,
        SurfaceGeometry::Procedural { cache: None, .. } => return None,
    };
    let (local_plane, surf_tx) = leaf_plane(solved)?;
    let raw_axis = *local_plane.frame().axis().as_raw();
    let normal = UnitVector3::new(raw_axis)?;
    Some(PlaneSpec {
        origin: local_plane.origin(),
        normal,
        raw_axis,
        surf_tx,
    })
}

#[derive(Clone, Copy)]
struct BodyEntry {
    transform: Option<Transform>,
}

#[derive(Clone, Copy)]
struct SurfaceEntry {
    plane: Option<PlaneSpec>,
}

#[derive(Clone, Copy)]
struct FaceEntry<'a> {
    surface: &'a str,
    shell: &'a str,
}

#[derive(Default)]
struct UndoEntry<'a> {
    removed_bodies: Vec<(&'a str, Option<BodyEntry>)>,
    upserted_bodies: Vec<(&'a str, Option<BodyEntry>)>,
    removed_regions: Vec<(&'a str, Option<&'a BodyId>)>,
    upserted_regions: Vec<(&'a str, Option<&'a BodyId>)>,
    removed_shells: Vec<(&'a str, Option<&'a str>)>,
    upserted_shells: Vec<(&'a str, Option<&'a str>)>,
    removed_faces: Vec<(&'a str, Option<FaceEntry<'a>>)>,
    upserted_faces: Vec<(&'a str, Option<FaceEntry<'a>>)>,
    removed_surfaces: Vec<(&'a str, Option<SurfaceEntry>)>,
    upserted_surfaces: Vec<(&'a str, Option<SurfaceEntry>)>,
    prev_dup_faces: bool,
}

#[derive(Default)]
struct PlaneTopoState<'a> {
    bodies: FastMap<&'a str, BodyEntry>,
    regions: FastMap<&'a str, &'a BodyId>,
    shells: FastMap<&'a str, &'a str>,
    faces: FastMap<&'a str, FaceEntry<'a>>,
    surfaces: FastMap<&'a str, SurfaceEntry>,
    has_dup_faces: bool,
}

impl<'a> PlaneTopoState<'a> {
    fn from_topology(topo: &'a Topology) -> Self {
        let mut state = Self {
            bodies: FastMap::with_capacity_and_hasher(
                topo.bodies.len(),
                FastBuildHasher::default(),
            ),
            regions: FastMap::with_capacity_and_hasher(
                topo.regions.len(),
                FastBuildHasher::default(),
            ),
            shells: FastMap::with_capacity_and_hasher(
                topo.shells.len(),
                FastBuildHasher::default(),
            ),
            faces: FastMap::with_capacity_and_hasher(topo.faces.len(), FastBuildHasher::default()),
            surfaces: FastMap::with_capacity_and_hasher(
                topo.surfaces.len(),
                FastBuildHasher::default(),
            ),
            has_dup_faces: false,
        };
        for body in &topo.bodies {
            state.bodies.insert(
                body.id.as_str(),
                BodyEntry {
                    transform: body.transform,
                },
            );
        }
        for region in &topo.regions {
            state.regions.insert(region.id.as_str(), &region.body);
        }
        for shell in &topo.shells {
            state
                .shells
                .insert(shell.id.as_str(), shell.region.as_str());
        }
        for face in &topo.faces {
            let entry = FaceEntry {
                surface: face.surface.as_str(),
                shell: face.shell.as_str(),
            };
            if state.faces.insert(face.id.as_str(), entry).is_some() {
                state.has_dup_faces = true;
            }
        }
        for surface in &topo.surfaces {
            state.surfaces.insert(
                surface.id.as_str(),
                SurfaceEntry {
                    plane: surface_plane_spec(&surface.geometry),
                },
            );
        }
        state
    }

    fn apply_delta(&mut self, delta: &'a StateDelta) -> UndoEntry<'a> {
        let mut undo = UndoEntry {
            removed_bodies: Vec::new(),
            upserted_bodies: Vec::new(),
            removed_regions: Vec::new(),
            upserted_regions: Vec::new(),
            removed_shells: Vec::new(),
            upserted_shells: Vec::new(),
            removed_faces: Vec::new(),
            upserted_faces: Vec::new(),
            removed_surfaces: Vec::new(),
            upserted_surfaces: Vec::new(),
            prev_dup_faces: self.has_dup_faces,
        };
        for record in &delta.removed {
            match record {
                RecordRef::Body(id) => {
                    if let Some((k, v)) = self.bodies.remove_entry(id.as_str()) {
                        undo.removed_bodies.push((k, Some(v)));
                    }
                }
                RecordRef::Region(id) => {
                    if let Some((k, v)) = self.regions.remove_entry(id.as_str()) {
                        undo.removed_regions.push((k, Some(v)));
                    }
                }
                RecordRef::Shell(id) => {
                    if let Some((k, v)) = self.shells.remove_entry(id.as_str()) {
                        undo.removed_shells.push((k, Some(v)));
                    }
                }
                RecordRef::Face(id) => {
                    if let Some((k, v)) = self.faces.remove_entry(id.as_str()) {
                        undo.removed_faces.push((k, Some(v)));
                    }
                }
                RecordRef::Surface(id) => {
                    if let Some((k, v)) = self.surfaces.remove_entry(id.as_str()) {
                        undo.removed_surfaces.push((k, Some(v)));
                    }
                }
                _ => {}
            }
        }
        for body in &delta.records.bodies {
            let key = body.id.as_str();
            let prev = self.bodies.insert(
                key,
                BodyEntry {
                    transform: body.transform,
                },
            );
            undo.upserted_bodies.push((key, prev));
        }
        for region in &delta.records.regions {
            let key = region.id.as_str();
            let prev = self.regions.insert(key, &region.body);
            undo.upserted_regions.push((key, prev));
        }
        for shell in &delta.records.shells {
            let key = shell.id.as_str();
            let prev = self.shells.insert(key, shell.region.as_str());
            undo.upserted_shells.push((key, prev));
        }
        for face in &delta.records.faces {
            let key = face.id.as_str();
            let entry = FaceEntry {
                surface: face.surface.as_str(),
                shell: face.shell.as_str(),
            };
            let prev = self.faces.insert(key, entry);
            if prev.is_some()
                && undo
                    .upserted_faces
                    .iter()
                    .any(|(seen_key, _)| *seen_key == key)
            {
                self.has_dup_faces = true;
            }
            undo.upserted_faces.push((key, prev));
        }
        for surface in &delta.records.surfaces {
            let key = surface.id.as_str();
            let prev = self.surfaces.insert(
                key,
                SurfaceEntry {
                    plane: surface_plane_spec(&surface.geometry),
                },
            );
            undo.upserted_surfaces.push((key, prev));
        }
        undo
    }

    fn rollback(&mut self, undo: UndoEntry<'a>) {
        macro_rules! restore {
            ($map:ident, $upserted:expr, $removed:expr) => {
                for (key, prev) in $upserted.into_iter().rev() {
                    match prev {
                        Some(val) => {
                            self.$map.insert(key, val);
                        }
                        None => {
                            self.$map.remove(key);
                        }
                    }
                }
                for (key, prev) in $removed.into_iter().rev() {
                    if let Some(val) = prev {
                        self.$map.insert(key, val);
                    }
                }
            };
        }
        restore!(bodies, undo.upserted_bodies, undo.removed_bodies);
        restore!(regions, undo.upserted_regions, undo.removed_regions);
        restore!(shells, undo.upserted_shells, undo.removed_shells);
        restore!(faces, undo.upserted_faces, undo.removed_faces);
        restore!(surfaces, undo.upserted_surfaces, undo.removed_surfaces);
        self.has_dup_faces = undo.prev_dup_faces;
    }

    fn face_plane(&self, face_id: &str) -> Option<(FinitePoint3, UnitVector3, Option<&'a BodyId>)> {
        let face = self.faces.get(face_id)?;
        let spec = self.surfaces.get(face.surface)?.plane?;
        let body_id = self
            .shells
            .get(face.shell)
            .and_then(|region_id| self.regions.get(region_id).copied());
        let body_tx =
            body_id.and_then(|bid| self.bodies.get(bid.as_str()).and_then(|b| b.transform));
        let combined_tx = match (body_tx, spec.surf_tx) {
            (Some(btx), Some(stx)) => btx.compose(stx).ok()?,
            (Some(btx), None) => btx,
            (None, Some(stx)) => stx,
            (None, None) => {
                return Some((spec.origin, spec.normal, body_id));
            }
        };
        let origin = combined_tx.apply_point(spec.origin.into())?;
        let normal = combined_tx.apply_normal(spec.raw_axis)?;
        Some((origin, normal, body_id))
    }

    fn face_plane_offset(
        &self,
        face_id: &str,
        axis: UnitVector3,
        ref_origin: FinitePoint3,
        angular_sin_tol: f64,
    ) -> Option<(f64, Option<&'a BodyId>)> {
        let (f_orig, f_norm, body_id) = self.face_plane(face_id)?;
        if !vectors_parallel(f_norm, axis, angular_sin_tol) {
            return None;
        }
        let d = signed_plane_offset(f_orig, ref_origin, axis)?;
        Some((d, body_id))
    }

    fn check_planes_near(
        &self,
        queries: &[(f64, Option<&'a BodyId>)],
        axis: UnitVector3,
        ref_origin: FinitePoint3,
        angular_sin_tol: f64,
        linear_tol: f64,
    ) -> Vec<bool> {
        let mut body_has_parallel: FastSet<&'a str> = FastSet::default();
        let mut all_match = vec![false; queries.len()];
        let mut body_match = vec![false; queries.len()];
        for &face_key in self.faces.keys() {
            let Some((fd, f_body)) =
                self.face_plane_offset(face_key, axis, ref_origin, angular_sin_tol)
            else {
                continue;
            };
            if let Some(bid) = f_body {
                body_has_parallel.insert(bid.as_str());
            }
            for (idx, &(qd, q_body)) in queries.iter().enumerate() {
                if (fd - qd).abs() <= linear_tol {
                    all_match[idx] = true;
                    if let (Some(fb), Some(qb)) = (f_body, q_body) {
                        if fb == qb {
                            body_match[idx] = true;
                        }
                    }
                }
            }
        }
        queries
            .iter()
            .enumerate()
            .map(|(idx, &(_, q_body))| {
                if q_body.is_some_and(|qb| body_has_parallel.contains(qb.as_str())) {
                    body_match[idx]
                } else {
                    all_match[idx]
                }
            })
            .collect()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ChainDirection {
    Forward,
    Backward,
}

struct PendingBatchQuery<'a> {
    req_idx: usize,
    scope: &'a DesignScope,
    configuration: Option<&'a ConfigurationId>,
    extrude: &'a Extrude,
    amount: f64,
    before_source: StateSource,
    after_source: StateSource,
    direction: ChainDirection,
    origin_axis: Option<(FinitePoint3, UnitVector3)>,
}

struct BatchContext<'a> {
    ir: &'a CadIr,
    history: History,
    placements: FastMap<&'a str, PlacementStatus>,
    root_scope_by_container: FastMap<&'a str, Option<&'a DesignScope>>,
    eval_by_id: FastMap<&'a str, usize>,
    eval_at_state: FastMap<(&'a str, Option<&'a str>, &'a Position), StateEvalMatch>,
    scope_index: FastMap<&'a str, usize>,
    chains: Vec<Option<ChainInfo>>,
}

impl<'a> BatchContext<'a> {
    fn new(ir: &'a CadIr) -> Self {
        let mut placements: FastMap<&'a str, PlacementStatus> = FastMap::default();
        for container in &ir.design.containers {
            match container {
                Container::Ordered {
                    members, rollback, ..
                } => {
                    let mark_idx = match rollback {
                        Some(Rollback::Before(mark)) => {
                            Some(members.iter().position(|m| m == mark))
                        }
                        Some(Rollback::End) | None => None,
                    };
                    let mut seen_in_container: FastSet<&'a str> = FastSet::default();
                    for (idx, member) in members.iter().enumerate() {
                        if let Member::Feature(fid) = member {
                            let status = placements.entry(fid.as_str()).or_default();
                            status.count += 1;
                            if seen_in_container.insert(fid.as_str()) {
                                match mark_idx {
                                    Some(None) => status.rolled_back = true,
                                    Some(Some(mark_pos)) if idx >= mark_pos => {
                                        status.rolled_back = true;
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                }
                Container::Unordered { members, .. } | Container::Unstated { members, .. } => {
                    let mut seen_in_container: FastSet<&'a str> = FastSet::default();
                    for member in members {
                        if let Member::Feature(fid) = member {
                            if seen_in_container.insert(fid.as_str()) {
                                placements.entry(fid.as_str()).or_default().count += 1;
                            }
                        }
                    }
                }
            }
        }
        let history = History::new(&ir.design);
        let mut root_scope_by_container: FastMap<&'a str, Option<&'a DesignScope>> =
            FastMap::default();
        let mut scope_index =
            FastMap::with_capacity_and_hasher(ir.design.scopes.len(), FastBuildHasher::default());
        for (idx, scope) in ir.design.scopes.iter().enumerate() {
            scope_index.insert(scope.definition.as_str(), idx);
            for root in &scope.roots {
                match root_scope_by_container.entry(root.as_str()) {
                    std::collections::hash_map::Entry::Vacant(v) => {
                        v.insert(Some(scope));
                    }
                    std::collections::hash_map::Entry::Occupied(mut o) => {
                        o.insert(None);
                    }
                }
            }
        }
        let mut eval_by_id = FastMap::with_capacity_and_hasher(
            ir.design.evaluations.len(),
            FastBuildHasher::default(),
        );
        let mut eval_at_state = FastMap::with_capacity_and_hasher(
            ir.design.evaluations.len(),
            FastBuildHasher::default(),
        );
        for (idx, eval) in ir.design.evaluations.iter().enumerate() {
            eval_by_id.entry(eval.id.as_str()).or_insert(idx);
            if let Evaluated::State(pos) = &eval.of {
                let key = (
                    eval.scope.as_str(),
                    eval.configuration.as_ref().map(ConfigurationId::as_str),
                    pos,
                );
                match eval_at_state.entry(key) {
                    std::collections::hash_map::Entry::Vacant(v) => {
                        v.insert(StateEvalMatch::Unique(idx));
                    }
                    std::collections::hash_map::Entry::Occupied(mut o) => {
                        o.insert(StateEvalMatch::Duplicate);
                    }
                }
            }
        }
        let chains = vec![None; ir.design.evaluations.len()];
        Self {
            ir,
            history,
            placements,
            root_scope_by_container,
            eval_by_id,
            eval_at_state,
            scope_index,
            chains,
        }
    }

    fn feature_context(
        &self,
        feature: &FeatureId,
    ) -> Option<(Vec<super::history::Step>, &'a DesignScope)> {
        let status = self.placements.get(feature.as_str())?;
        if status.count != 1 || status.rolled_back {
            return None;
        }
        let target = Member::Feature(feature.clone());
        let path = self.history.path(&target)?.to_vec();
        if path.is_empty()
            || !path
                .iter()
                .all(|step| step.order == ContainerOrder::Ordered)
        {
            return None;
        }
        let root_container = path.first()?.container.as_str();
        let scope = (*self.root_scope_by_container.get(root_container)?)?;
        Some((path, scope))
    }

    fn chain_info(&mut self, start_idx: usize) -> ChainInfo {
        enum Outcome {
            Valid(BatchRoot),
            Invalid,
            FromDone(ChainInfo),
        }
        if let Some(info) = self.chains[start_idx] {
            return info;
        }
        let mut path = Vec::new();
        let mut in_path = FastSet::default();
        let mut cur = start_idx;
        let outcome = loop {
            if let Some(done) = self.chains[cur] {
                break Outcome::FromDone(done);
            }
            if !in_path.insert(cur) {
                break Outcome::Invalid;
            }
            path.push(cur);
            let eval = &self.ir.design.evaluations[cur];
            if eval.status != EvaluationStatus::Current {
                break Outcome::Invalid;
            }
            let Some(content) = &eval.content else {
                break Outcome::Invalid;
            };
            match &content.base {
                StateBase::Empty => break Outcome::Valid(BatchRoot::Empty),
                StateBase::Current(at) => {
                    let Some(&scope_idx) = self.scope_index.get(eval.scope.as_str()) else {
                        break Outcome::Invalid;
                    };
                    let Some(current_idx) = self.ir.design.scopes[scope_idx]
                        .current
                        .iter()
                        .position(|c| &c.at == at)
                    else {
                        break Outcome::Invalid;
                    };
                    break Outcome::Valid(BatchRoot::Current {
                        scope_idx,
                        current_idx,
                    });
                }
                StateBase::Evaluation(next_id) => {
                    let Some(&next_idx) = self.eval_by_id.get(next_id.as_str()) else {
                        break Outcome::Invalid;
                    };
                    cur = next_idx;
                }
            }
        };

        let n = path.len();
        match outcome {
            Outcome::Invalid => {
                for idx in path {
                    self.chains[idx] = Some(ChainInfo::Invalid);
                }
            }
            Outcome::Valid(root) => {
                for (i, &idx) in path.iter().enumerate() {
                    let depth = cadmpeg_core::decode::u64_from_index(n - i);
                    let parent = path.get(i + 1).copied();
                    self.chains[idx] = Some(ChainInfo::Valid {
                        depth,
                        root,
                        parent,
                    });
                }
            }
            Outcome::FromDone(ChainInfo::Invalid) => {
                for idx in path {
                    self.chains[idx] = Some(ChainInfo::Invalid);
                }
            }
            Outcome::FromDone(ChainInfo::Valid { depth, root, .. }) => {
                for (i, &idx) in path.iter().enumerate() {
                    let dist = cadmpeg_core::decode::u64_from_index(n - i);
                    let parent = Some(path.get(i + 1).copied().unwrap_or(cur));
                    self.chains[idx] = Some(ChainInfo::Valid {
                        depth: dist + depth,
                        root,
                        parent,
                    });
                }
            }
        }
        self.chains[start_idx].unwrap_or(ChainInfo::Invalid)
    }

    fn try_state_source(
        &mut self,
        scope: &'a DesignScope,
        configuration: Option<&ConfigurationId>,
        pos: &Position,
        limits: &ResourceLimits,
    ) -> StateSourceLookup {
        let key = (
            scope.definition.as_str(),
            configuration.map(ConfigurationId::as_str),
            pos,
        );
        if let Some(&matched) = self.eval_at_state.get(&key) {
            return match matched {
                StateEvalMatch::Duplicate => StateSourceLookup::Invalid,
                StateEvalMatch::Unique(eval_idx) => match self.chain_info(eval_idx) {
                    ChainInfo::Valid { depth, .. } if depth <= limits.max_state_chain_depth => {
                        StateSourceLookup::Found(StateSource::Eval(eval_idx))
                    }
                    _ => StateSourceLookup::Invalid,
                },
            };
        }
        if configuration != scope.active_configuration.as_ref() {
            return StateSourceLookup::Absent;
        }
        let mut found_idx = None;
        let mut count = 0_usize;
        for (idx, current) in scope.current.iter().enumerate() {
            if &current.at == pos {
                found_idx = Some(idx);
                count += 1;
                if count > 1 {
                    return StateSourceLookup::Invalid;
                }
            }
        }
        if let (Some(current_idx), Some(&scope_idx)) =
            (found_idx, self.scope_index.get(scope.definition.as_str()))
        {
            return StateSourceLookup::Found(StateSource::Root(BatchRoot::Current {
                scope_idx,
                current_idx,
            }));
        }
        StateSourceLookup::Absent
    }

    fn resolve_input_source(
        &mut self,
        scope: &'a DesignScope,
        path: &[super::history::Step],
        configuration: Option<&ConfigurationId>,
        limits: &ResourceLimits,
        start_policy: SymmetricStartPolicy,
    ) -> Option<StateSource> {
        let mut depth = path.len();
        while depth > 0 {
            let step = &path[depth - 1];
            let (ContainerOrder::Ordered, members) =
                self.history.members(step.container.as_str())?
            else {
                return None;
            };
            let prefix_len = members.get(..step.index)?.len();
            for member_idx in (0..prefix_len).rev() {
                let (ContainerOrder::Ordered, members) =
                    self.history.members(step.container.as_str())?
                else {
                    return None;
                };
                let member = &members[member_idx];
                let pos = Position::After(member.clone());
                match self.try_state_source(scope, configuration, &pos, limits) {
                    StateSourceLookup::Found(source) => return Some(source),
                    StateSourceLookup::Invalid => return None,
                    StateSourceLookup::Absent => {
                        let (ContainerOrder::Ordered, members) =
                            self.history.members(step.container.as_str())?
                        else {
                            return None;
                        };
                        let member = &members[member_idx];
                        match member {
                            Member::Feature(prev_id) => {
                                if self.ir.is_stateless(prev_id, configuration).ok()? {
                                    continue;
                                }
                                return None;
                            }
                            Member::Container(_) => {
                                if container_subtree_stateless(
                                    self.ir,
                                    &self.history,
                                    member,
                                    configuration,
                                )? {
                                    continue;
                                }
                                return None;
                            }
                        }
                    }
                }
            }
            if depth == 1 {
                let start_pos = Position::Start(step.container.clone());
                return match self.try_state_source(scope, configuration, &start_pos, limits) {
                    StateSourceLookup::Found(source) => Some(source),
                    StateSourceLookup::Invalid => None,
                    StateSourceLookup::Absent => {
                        if start_policy == SymmetricStartPolicy::VerifiedEmptyStart {
                            Some(StateSource::Root(BatchRoot::Empty))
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

    fn is_ancestor(&self, before: StateSource, after: StateSource) -> bool {
        match (before, after) {
            (StateSource::Root(rb), StateSource::Root(ra)) => rb == ra,
            (StateSource::Root(rb), StateSource::Eval(ea)) => {
                matches!(self.chains[ea], Some(ChainInfo::Valid { root, .. }) if root == rb)
            }
            (StateSource::Eval(_), StateSource::Root(_)) => false,
            (StateSource::Eval(eb), StateSource::Eval(ea)) => {
                let Some(ChainInfo::Valid { depth: db, .. }) = self.chains[eb] else {
                    return false;
                };
                let mut cur = Some(ea);
                while let Some(node) = cur {
                    if node == eb {
                        return true;
                    }
                    let Some(ChainInfo::Valid { depth, parent, .. }) = self.chains[node] else {
                        return false;
                    };
                    if depth <= db {
                        return false;
                    }
                    cur = parent;
                }
                false
            }
        }
    }
}

enum StateSourceLookup {
    Found(StateSource),
    Absent,
    Invalid,
}

fn resolve_batch<'a>(
    ir: &'a CadIr,
    requests: &[(
        &FeatureId,
        Option<&'a ConfigurationId>,
        SymmetricStartPolicy,
    )],
    limits: &ResourceLimits,
) -> Vec<Option<SymmetricMeasure>> {
    let mut results = vec![None; requests.len()];
    if requests.is_empty() {
        return results;
    }

    let mut ctx = BatchContext::new(ir);
    let mut queries = Vec::new();
    let mut fallback_indices = Vec::new();

    for (req_idx, &(feature, configuration, start_policy)) in requests.iter().enumerate() {
        let Ok(def) = ir.feature_definition_in(feature, configuration) else {
            continue;
        };
        let FeatureOperation::Extrude(extrude) = &def.operation else {
            continue;
        };
        let Some(SpanSymmetricMatch {
            amount_dim,
            explicit,
        }) = match_symmetric_span(extrude)
        else {
            continue;
        };
        if let Some(measure) = explicit {
            results[req_idx] = Some(measure);
            continue;
        }
        let Some(amount_dim) = amount_dim else {
            continue;
        };
        if ir.is_stateless(feature, configuration).unwrap_or(true) {
            continue;
        }
        let Some((path, scope)) = ctx.feature_context(feature) else {
            continue;
        };
        if scope.unstated.is_some() {
            continue;
        }
        let Some(amount) = ir.eval_length_in(amount_dim, &scope.definition, configuration) else {
            continue;
        };
        if !amount.is_finite() || amount <= 0.0 {
            continue;
        }
        let after_pos = Position::After(Member::Feature(feature.clone()));
        let StateSourceLookup::Found(after_source) =
            ctx.try_state_source(scope, configuration, &after_pos, limits)
        else {
            continue;
        };
        let Some(before_source) =
            ctx.resolve_input_source(scope, &path, configuration, limits, start_policy)
        else {
            continue;
        };
        if before_source == after_source {
            continue;
        }
        let direction = if ctx.is_ancestor(before_source, after_source) {
            ChainDirection::Forward
        } else if ctx.is_ancestor(after_source, before_source) {
            ChainDirection::Backward
        } else {
            fallback_indices.push(req_idx);
            continue;
        };
        queries.push(PendingBatchQuery {
            req_idx,
            scope,
            configuration,
            extrude,
            amount,
            before_source,
            after_source,
            direction,
            origin_axis: None,
        });
    }

    for req_idx in fallback_indices {
        let (feature, configuration, start_policy) = requests[req_idx];
        results[req_idx] = ir.resolve_symmetric_extrude_measure_with_policy(
            feature,
            configuration,
            limits,
            start_policy,
        );
    }

    if queries.is_empty() {
        return results;
    }

    let mut needed_evals = FastSet::default();
    let mut root_children: FastMap<BatchRoot, Vec<usize>> = FastMap::default();
    let mut eval_children: FastMap<usize, Vec<usize>> = FastMap::default();
    let mut at_forward_before: FastMap<StateSource, Vec<usize>> = FastMap::default();
    let mut at_forward_after: FastMap<StateSource, Vec<usize>> = FastMap::default();
    let mut at_backward_before: FastMap<StateSource, Vec<usize>> = FastMap::default();

    for (q_idx, query) in queries.iter().enumerate() {
        match query.direction {
            ChainDirection::Forward => {
                at_forward_before
                    .entry(query.before_source)
                    .or_default()
                    .push(q_idx);
                at_forward_after
                    .entry(query.after_source)
                    .or_default()
                    .push(q_idx);
            }
            ChainDirection::Backward => {
                at_backward_before
                    .entry(query.before_source)
                    .or_default()
                    .push(q_idx);
            }
        }
        for source in [query.before_source, query.after_source] {
            if let StateSource::Eval(mut cur) = source {
                while needed_evals.insert(cur) {
                    let Some(ChainInfo::Valid { root, parent, .. }) = ctx.chains[cur] else {
                        break;
                    };
                    match parent {
                        Some(p) => {
                            eval_children.entry(p).or_default().push(cur);
                            cur = p;
                        }
                        None => {
                            root_children.entry(root).or_default().push(cur);
                            break;
                        }
                    }
                }
            }
        }
    }

    let mut roots: Vec<BatchRoot> = root_children.keys().copied().collect();
    for query in &queries {
        if let StateSource::Root(r) = query.before_source {
            if !root_children.contains_key(&r) {
                roots.push(r);
            }
        }
    }
    roots.sort_by_key(|r| match r {
        BatchRoot::Empty => (0, 0, 0),
        BatchRoot::Current {
            scope_idx,
            current_idx,
        } => (1, *scope_idx, *current_idx),
    });
    roots.dedup();

    let (linear_tol, angular_sin_tol) = cap_match_tolerances(ir);
    let mut eval_dfs_depth: FastMap<usize, usize> = FastMap::default();

    for root in roots {
        enum DfsStep {
            Enter(usize),
            Exit,
        }
        let owned_topo;
        let mut state = match root {
            BatchRoot::Empty => PlaneTopoState::default(),
            BatchRoot::Current {
                scope_idx,
                current_idx,
            } => {
                let scope = &ir.design.scopes[scope_idx];
                let current = &scope.current[current_idx];
                let Ok((records, _)) = ir.extent_parts(&scope.definition, current) else {
                    continue;
                };
                match records {
                    std::borrow::Cow::Borrowed(topo) => PlaneTopoState::from_topology(topo),
                    std::borrow::Cow::Owned(topo) => {
                        owned_topo = topo;
                        PlaneTopoState::from_topology(&owned_topo)
                    }
                }
            }
        };

        if state.has_dup_faces {
            fallback_under_root(
                ir,
                requests,
                limits,
                &queries,
                &ctx.chains,
                root,
                &mut results,
            );
            continue;
        }

        if let Some(q_indices) = at_forward_before.get(&StateSource::Root(root)) {
            for &q_idx in q_indices {
                let query = &mut queries[q_idx];
                query.origin_axis = resolve_extrude_origin_and_axis_with(
                    ir,
                    query.scope,
                    query.extrude,
                    query.configuration,
                    |face_id| state.face_plane(face_id.as_str()),
                );
            }
        }

        let Some(top_children) = root_children.get(&root) else {
            continue;
        };

        let mut dfs_stack: Vec<DfsStep> = top_children
            .iter()
            .rev()
            .copied()
            .map(DfsStep::Enter)
            .collect();
        let mut dfs_path: Vec<usize> = Vec::new();
        let mut undo_stack: Vec<UndoEntry<'_>> = Vec::new();
        let mut dup_fallback_roots = false;

        while let Some(step) = dfs_stack.pop() {
            match step {
                DfsStep::Exit => {
                    if let Some(eval_idx) = dfs_path.pop() {
                        eval_dfs_depth.remove(&eval_idx);
                    }
                    if let Some(undo) = undo_stack.pop() {
                        state.rollback(undo);
                    }
                }
                DfsStep::Enter(eval_idx) => {
                    let Some(content) = &ir.design.evaluations[eval_idx].content else {
                        continue;
                    };
                    let undo = state.apply_delta(&content.delta);
                    undo_stack.push(undo);
                    dfs_path.push(eval_idx);
                    let cur_depth = dfs_path.len();
                    eval_dfs_depth.insert(eval_idx, cur_depth);
                    dfs_stack.push(DfsStep::Exit);

                    if state.has_dup_faces {
                        dup_fallback_roots = true;
                        break;
                    }

                    let source = StateSource::Eval(eval_idx);
                    if let Some(q_indices) = at_forward_before.get(&source) {
                        for &q_idx in q_indices {
                            let query = &mut queries[q_idx];
                            query.origin_axis = resolve_extrude_origin_and_axis_with(
                                ir,
                                query.scope,
                                query.extrude,
                                query.configuration,
                                |face_id| state.face_plane(face_id.as_str()),
                            );
                        }
                    }

                    if let Some(q_indices) = at_forward_after.get(&source) {
                        for &q_idx in q_indices {
                            let query = &queries[q_idx];
                            let Some((origin_point, axis)) = query.origin_axis else {
                                continue;
                            };
                            let b_depth = match query.before_source {
                                StateSource::Root(_) => 0,
                                StateSource::Eval(b_idx) => {
                                    let Some(&d) = eval_dfs_depth.get(&b_idx) else {
                                        continue;
                                    };
                                    d
                                }
                            };
                            if let Some(measured) = evaluate_after_on_incremental(
                                &EvalAfterInput {
                                    ir,
                                    query,
                                    origin_point,
                                    axis,
                                    linear_tol,
                                    angular_sin_tol,
                                },
                                &mut state,
                                &dfs_path[b_depth..],
                                &mut undo_stack[b_depth..],
                            ) {
                                results[query.req_idx] = Some(measured);
                            }
                        }
                    }

                    if let Some(q_indices) = at_backward_before.get(&source) {
                        for &q_idx in q_indices {
                            let query = &queries[q_idx];
                            let Some((origin_point, axis)) = resolve_extrude_origin_and_axis_with(
                                ir,
                                query.scope,
                                query.extrude,
                                query.configuration,
                                |face_id| state.face_plane(face_id.as_str()),
                            ) else {
                                continue;
                            };
                            let a_depth = match query.after_source {
                                StateSource::Root(_) => 0,
                                StateSource::Eval(a_idx) => {
                                    let Some(&d) = eval_dfs_depth.get(&a_idx) else {
                                        continue;
                                    };
                                    d
                                }
                            };
                            if let Some(measured) = evaluate_before_on_backward_incremental(
                                &EvalAfterInput {
                                    ir,
                                    query,
                                    origin_point,
                                    axis,
                                    linear_tol,
                                    angular_sin_tol,
                                },
                                &mut state,
                                &dfs_path[a_depth..],
                                &mut undo_stack[a_depth..],
                            ) {
                                results[query.req_idx] = Some(measured);
                            }
                        }
                    }

                    if let Some(children) = eval_children.get(&eval_idx) {
                        for &child_idx in children.iter().rev() {
                            dfs_stack.push(DfsStep::Enter(child_idx));
                        }
                    }
                }
            }
        }

        if dup_fallback_roots {
            fallback_under_root(
                ir,
                requests,
                limits,
                &queries,
                &ctx.chains,
                root,
                &mut results,
            );
        }
    }

    results
}

struct SpanSymmetricMatch<'a> {
    amount_dim: Option<&'a Dimension<crate::scalar::Length>>,
    explicit: Option<SymmetricMeasure>,
}

fn match_symmetric_span(extrude: &Extrude) -> Option<SpanSymmetricMatch<'_>> {
    match &extrude.span {
        Some(crate::design::ops::shared::Span::Symmetric {
            amount: Some(amount_dim),
            measure: None,
            limit: None,
        }) => Some(SpanSymmetricMatch {
            amount_dim: Some(amount_dim),
            explicit: None,
        }),
        Some(crate::design::ops::shared::Span::Symmetric {
            measure: Some(explicit),
            ..
        }) => Some(SpanSymmetricMatch {
            amount_dim: None,
            explicit: Some(*explicit),
        }),
        _ => None,
    }
}

fn fallback_under_root(
    ir: &CadIr,
    requests: &[(&FeatureId, Option<&ConfigurationId>, SymmetricStartPolicy)],
    limits: &ResourceLimits,
    queries: &[PendingBatchQuery<'_>],
    chains: &[Option<ChainInfo>],
    root: BatchRoot,
    results: &mut [Option<SymmetricMeasure>],
) {
    for query in queries {
        let belongs = match query.after_source {
            StateSource::Root(r) => r == root,
            StateSource::Eval(idx) => {
                matches!(chains[idx], Some(ChainInfo::Valid { root: r, .. }) if r == root)
            }
        };
        if belongs {
            let (feature, configuration, start_policy) = requests[query.req_idx];
            results[query.req_idx] = ir.resolve_symmetric_extrude_measure_with_policy(
                feature,
                configuration,
                limits,
                start_policy,
            );
        }
    }
}

struct EvalAfterInput<'a, 'b> {
    ir: &'a CadIr,
    query: &'b PendingBatchQuery<'a>,
    origin_point: FinitePoint3,
    axis: UnitVector3,
    linear_tol: f64,
    angular_sin_tol: f64,
}

fn match_new_caps_against_before<'a>(
    query: &PendingBatchQuery<'a>,
    new_caps: &[(f64, Option<&'a BodyId>)],
    linear_tol: f64,
    check_before: impl FnOnce(&[(f64, Option<&'a BodyId>)]) -> Vec<bool>,
) -> Option<SymmetricMeasure> {
    if new_caps.is_empty() {
        return None;
    }

    let allows_split_faces = matches!(query.extrude.output.boolean, Some(Boolean::Apply { .. }));
    let check_candidate = |half_span: f64| -> (bool, Vec<(f64, Option<&'a BodyId>)>) {
        let mut saw_pos = false;
        let mut saw_neg = false;
        let mut unmatched = Vec::new();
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
                if !allows_split_faces {
                    return (false, Vec::new());
                }
                unmatched.push((d, body_id));
            }
        }
        (saw_pos && saw_neg, unmatched)
    };

    let (total_ok, total_unmatched) = check_candidate(query.amount * 0.5);
    let (per_side_ok, per_side_unmatched) = check_candidate(query.amount);

    let (matches_total, matches_per_side) = if (total_ok && !total_unmatched.is_empty())
        || (per_side_ok && !per_side_unmatched.is_empty())
    {
        let mut all_queries = Vec::new();
        if total_ok {
            all_queries.extend_from_slice(&total_unmatched);
        }
        let split_at = all_queries.len();
        if per_side_ok {
            all_queries.extend_from_slice(&per_side_unmatched);
        }
        let matched = check_before(&all_queries);
        let total_matched = total_ok && matched[..split_at].iter().all(|&ok| ok);
        let per_side_matched = per_side_ok && matched[split_at..].iter().all(|&ok| ok);
        (total_matched, per_side_matched)
    } else {
        (total_ok, per_side_ok)
    };

    match (matches_total, matches_per_side) {
        (true, false) => Some(SymmetricMeasure::Total),
        (false, true) => Some(SymmetricMeasure::PerSide),
        _ => None,
    }
}

fn evaluate_after_on_incremental<'a>(
    input: &EvalAfterInput<'a, '_>,
    state: &mut PlaneTopoState<'a>,
    eval_slice: &[usize],
    undo_slice: &mut [UndoEntry<'a>],
) -> Option<SymmetricMeasure> {
    let EvalAfterInput {
        ir,
        query,
        origin_point,
        axis,
        linear_tol,
        angular_sin_tol,
    } = *input;
    let mut first_in_before: FastMap<&'a str, bool> = FastMap::default();
    for undo in undo_slice.iter() {
        for &(id, ref prev) in &undo.removed_faces {
            first_in_before.entry(id).or_insert(prev.is_some());
        }
        for &(id, ref prev) in &undo.upserted_faces {
            first_in_before.entry(id).or_insert(prev.is_some());
        }
    }

    let mut new_caps: Vec<(f64, Option<&'a BodyId>)> = Vec::new();
    for (face_id, was_in_before) in first_in_before {
        if !was_in_before && state.faces.contains_key(face_id) {
            if let Some(cap) = state.face_plane_offset(face_id, axis, origin_point, angular_sin_tol)
            {
                new_caps.push(cap);
            }
        }
    }

    match_new_caps_against_before(query, &new_caps, linear_tol, |all_queries| {
        for idx in (0..undo_slice.len()).rev() {
            let undo = std::mem::take(&mut undo_slice[idx]);
            state.rollback(undo);
        }
        let matched =
            state.check_planes_near(all_queries, axis, origin_point, angular_sin_tol, linear_tol);
        for (slot, &eval_idx) in eval_slice.iter().enumerate() {
            if let Some(content) = &ir.design.evaluations[eval_idx].content {
                undo_slice[slot] = state.apply_delta(&content.delta);
            }
        }
        matched
    })
}

fn evaluate_before_on_backward_incremental<'a>(
    input: &EvalAfterInput<'a, '_>,
    state: &mut PlaneTopoState<'a>,
    eval_slice: &[usize],
    undo_slice: &mut [UndoEntry<'a>],
) -> Option<SymmetricMeasure> {
    let EvalAfterInput {
        ir,
        query,
        origin_point,
        axis,
        linear_tol,
        angular_sin_tol,
    } = *input;
    let mut first_in_after: FastMap<&'a str, bool> = FastMap::default();
    for undo in undo_slice.iter() {
        for &(id, ref prev) in &undo.removed_faces {
            first_in_after.entry(id).or_insert(prev.is_some());
        }
        for &(id, ref prev) in &undo.upserted_faces {
            first_in_after.entry(id).or_insert(prev.is_some());
        }
    }

    let new_face_ids: Vec<&'a str> = first_in_after
        .into_iter()
        .filter_map(|(face_id, was_in_after)| {
            (was_in_after && !state.faces.contains_key(face_id)).then_some(face_id)
        })
        .collect();
    if new_face_ids.is_empty() {
        return None;
    }

    // Temporarily roll back to `after_topo` to evaluate `new_caps`, then restore `before_topo`.
    for idx in (0..undo_slice.len()).rev() {
        let undo = std::mem::take(&mut undo_slice[idx]);
        state.rollback(undo);
    }
    let mut new_caps: Vec<(f64, Option<&'a BodyId>)> = Vec::new();
    for face_id in new_face_ids {
        if state.faces.contains_key(face_id) {
            if let Some(cap) = state.face_plane_offset(face_id, axis, origin_point, angular_sin_tol)
            {
                new_caps.push(cap);
            }
        }
    }
    for (slot, &eval_idx) in eval_slice.iter().enumerate() {
        if let Some(content) = &ir.design.evaluations[eval_idx].content {
            undo_slice[slot] = state.apply_delta(&content.delta);
        }
    }

    match_new_caps_against_before(query, &new_caps, linear_tol, |all_queries| {
        state.check_planes_near(all_queries, axis, origin_point, angular_sin_tol, linear_tol)
    })
}
