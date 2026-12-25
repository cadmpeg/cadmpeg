// SPDX-License-Identifier: Apache-2.0
//! Resolution of a symmetric `Extrude` span's measurement convention (`Total`
//! vs `PerSide`) from unambiguous stored input and after evaluation states.

use std::borrow::Cow;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

use serde::de::DeserializeOwned;

use super::state_view::StateChains;
use crate::design::construction::Construction;
use crate::design::container::Container;
use crate::design::dimension::Dimension;
use crate::design::evaluation::StateDelta;
use crate::design::feature::FeatureOperation;
use crate::design::ids::{ConfigurationId, FeatureId};
use crate::design::ops::shared::Span;
use crate::design::ops::sketch::SketchPlane;
use crate::design::ops::swept::{Extrude, ExtrudeDirection, ExtrudeOrigin};
use crate::design::options::{Boolean, SymmetricMeasure};
use crate::design::refs::{EntityRef, Evaluated, Member, Position, RecordRef};
use crate::design::scope::DesignScope;
use crate::design::selection::{NativeOwner, PickTarget, Picks};
use crate::design::timeline::{ScopeTimeline, TimelineFeature, TimelineProblem, Timelines};
use crate::document::Topology;
use crate::geometry::analytic::PlaneSurface;
use crate::geometry::{parallel, SolvedSurfaceGeometry, SurfaceGeometry};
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
        match symmetric_span(self, feature, configuration)? {
            SymmetricSpan::Stated(measure) => Some(measure),
            SymmetricSpan::Unmeasured { extrude, amount } => {
                let mut states = StateSources::new(self, limits);
                let query = states.query(feature, configuration, extrude, amount, start_policy)?;
                states.measure(&query)
            }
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

    /// Reads a dimension of a feature in `feature_scope`. A parameter of another
    /// scope takes its active value when the configuration does not state one.
    fn eval_dimension_in<T: Clone + DeserializeOwned>(
        &self,
        dim: &Dimension<T>,
        feature_scope: &ProductDefinitionId,
        configuration: Option<&ConfigurationId>,
    ) -> Option<T> {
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

    fn eval_length_in(
        &self,
        dim: &Dimension<crate::scalar::Length>,
        feature_scope: &ProductDefinitionId,
        configuration: Option<&ConfigurationId>,
    ) -> Option<f64> {
        let len = self.eval_dimension_in(dim, feature_scope, configuration)?;
        Some(len.get())
    }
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

fn resolve_extrude_origin_and_axis<'a>(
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
                            if !same_plane(
                                (*p0, *n0),
                                (f_orig, f_norm),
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
                if !same_plane((*p0, *n0), (orig, norm), linear_tol, angular_sin_tol) {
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
                Some(dim) => ir.eval_dimension_in(dim, &scope.definition, configuration)?,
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
            parallel::directions(dir, profile_normal, angular_sin_tol)?;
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
            parallel::directions(plane.normal, profile_normal, angular_sin_tol)?;
            plane.origin
        }
        Some(ExtrudeOrigin::Point(pt_const)) => {
            *construction_value(pt_const, scope, configuration)?
        }
        Some(ExtrudeOrigin::Faces { .. }) => return None,
    };

    Some((origin_point, travel_dir))
}

fn same_plane(
    plane: (FinitePoint3, UnitVector3),
    other: (FinitePoint3, UnitVector3),
    linear_tol: f64,
    angular_sin_tol: f64,
) -> bool {
    signed_plane_offset(plane, other, angular_sin_tol)
        .is_some_and(|distance| distance.abs() <= linear_tol)
}

/// The signed distance from `plane` to `other` along the normal of `plane`,
/// or `None` where the planes are not parallel.
fn signed_plane_offset(
    plane: (FinitePoint3, UnitVector3),
    other: (FinitePoint3, UnitVector3),
    angular_sin_tol: f64,
) -> Option<f64> {
    let (_, distance) = parallel::planes(
        (plane.0.get(), plane.1),
        (other.0.get(), other.1),
        angular_sin_tol,
    )?;
    distance.is_finite().then_some(distance)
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
                if let Some(d) =
                    signed_plane_offset((ref_origin, axis), (f_orig, f_norm), angular_sin_tol)
                {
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

/// The place of a scope in the design and of a current state in the scope.
type CurrentPlace = (usize, usize);

/// Where a stored state comes from.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum StateSource {
    /// A current state, or the empty state.
    Root(Option<CurrentPlace>),
    /// The evaluation at this place in the design.
    Eval(usize),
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
        let mut seen_faces = std::collections::HashSet::new();
        for face in &delta.records.faces {
            let key = face.id.as_str();
            let entry = FaceEntry {
                surface: face.surface.as_str(),
                shell: face.shell.as_str(),
            };
            let prev = self.faces.insert(key, entry);
            if !seen_faces.insert(key) {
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
        let d = signed_plane_offset((ref_origin, axis), (f_orig, f_norm), angular_sin_tol)?;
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

/// A symmetric extrusion that states no measure, with the states on its two
/// sides.
struct SymmetricQuery<'a> {
    scope: &'a DesignScope,
    configuration: Option<&'a ConfigurationId>,
    extrude: &'a Extrude,
    amount: f64,
    before: StateSource,
    after: StateSource,
}

/// A query whose two states are on one base chain.
struct ChainedQuery<'a> {
    req_idx: usize,
    query: SymmetricQuery<'a>,
    /// The state that the chain starts from.
    root: Option<CurrentPlace>,
    direction: ChainDirection,
    origin_axis: Option<(FinitePoint3, UnitVector3)>,
}

enum StateSourceLookup {
    Found(StateSource),
    Absent,
    Invalid,
}

/// The stored states of a design by position, and the places of its features.
struct StateSources<'a> {
    ir: &'a CadIr,
    limits: &'a ResourceLimits,
    /// The timeline of each scope.
    timelines: Vec<ScopeTimeline<'a>>,
    /// The scope and the place in its timeline of each feature. `None` for a
    /// feature with more than one place.
    places: FastMap<&'a str, Option<(usize, usize)>>,
    /// The evaluation of each state. `None` for a state with more than one.
    evaluations: FastMap<(&'a str, Option<&'a str>, &'a Position), Option<usize>>,
    chains: StateChains<'a, CurrentPlace>,
}

impl<'a> StateSources<'a> {
    fn new(ir: &'a CadIr, limits: &'a ResourceLimits) -> Self {
        let design = &ir.design;
        let index = Timelines::new(design);
        let timelines: Vec<_> = design.scopes.iter().map(|scope| index.of(scope)).collect();
        let mut places =
            FastMap::with_capacity_and_hasher(design.features.len(), FastBuildHasher::default());
        for (scope, timeline) in timelines.iter().enumerate() {
            for (at, entry) in timeline.features.iter().enumerate() {
                places
                    .entry(entry.feature.as_str())
                    .and_modify(|place| *place = None)
                    .or_insert(Some((scope, at)));
            }
            for problem in &timeline.problems {
                if let TimelineProblem::RepeatedFeature(feature) = problem {
                    places.insert(feature.as_str(), None);
                }
            }
        }
        let mut evaluations =
            FastMap::with_capacity_and_hasher(design.evaluations.len(), FastBuildHasher::default());
        for (at, evaluation) in design.evaluations.iter().enumerate() {
            if let Evaluated::State(position) = &evaluation.of {
                let state = (
                    evaluation.scope.as_str(),
                    evaluation
                        .configuration
                        .as_ref()
                        .map(ConfigurationId::as_str),
                    position,
                );
                match evaluations.entry(state) {
                    Entry::Vacant(entry) => {
                        entry.insert(Some(at));
                    }
                    Entry::Occupied(mut entry) => {
                        entry.insert(None);
                    }
                }
            }
        }
        let chains = StateChains::new(
            &design.evaluations,
            design.scopes.iter().enumerate().flat_map(|(at, scope)| {
                let states = scope.current.iter().enumerate();
                states.map(move |(state, current)| (&scope.definition, &current.at, (at, state)))
            }),
        );
        Self {
            ir,
            limits,
            timelines,
            places,
            evaluations,
            chains,
        }
    }

    /// The query of an extrusion of `amount` to each side or in total. `None`
    /// where the design states no order around the feature, does not build
    /// it, or stores no single up-to-date state on one of its sides.
    fn query(
        &mut self,
        feature: &FeatureId,
        configuration: Option<&'a ConfigurationId>,
        extrude: &'a Extrude,
        amount: &Dimension<crate::scalar::Length>,
        start_policy: SymmetricStartPolicy,
    ) -> Option<SymmetricQuery<'a>> {
        // Stateless / suppressed features do not have meaningful geometric cap proofs.
        if self.ir.is_stateless(feature, configuration).ok()? {
            return None;
        }
        let (scope_idx, at) = (*self.places.get(feature.as_str())?)?;
        let timeline = &self.timelines[scope_idx];
        let entry = timeline.features[at];
        if entry.rolled_back
            || !timeline
                .around(&entry)
                .all(|(container, _)| matches!(container, Container::Ordered { .. }))
        {
            return None;
        }
        let scope = &self.ir.design.scopes[scope_idx];
        if scope.unstated.is_some() {
            return None;
        }
        let amount = self
            .ir
            .eval_length_in(amount, &scope.definition, configuration)?;
        if !amount.is_finite() || amount <= 0.0 {
            return None;
        }
        let position = Position::After(Member::Feature(feature.clone()));
        let StateSourceLookup::Found(after) = self.at(scope_idx, configuration, &position) else {
            return None;
        };
        let before = self.entering(scope_idx, &entry, configuration, start_policy)?;
        (before != after).then_some(SymmetricQuery {
            scope,
            configuration,
            extrude,
            amount,
            before,
            after,
        })
    }

    /// The stored state at `position`: its one evaluation, or the current
    /// state of the active configuration.
    fn at(
        &mut self,
        scope_idx: usize,
        configuration: Option<&ConfigurationId>,
        position: &Position,
    ) -> StateSourceLookup {
        let scope = &self.ir.design.scopes[scope_idx];
        let state = (
            scope.definition.as_str(),
            configuration.map(ConfigurationId::as_str),
            position,
        );
        if let Some(&evaluation) = self.evaluations.get(&state) {
            return match evaluation {
                Some(at)
                    if self.chains.is_current(at) && self.chains.root(at, self.limits).is_ok() =>
                {
                    StateSourceLookup::Found(StateSource::Eval(at))
                }
                _ => StateSourceLookup::Invalid,
            };
        }
        if configuration != scope.active_configuration.as_ref() {
            return StateSourceLookup::Absent;
        }
        let mut states = scope
            .current
            .iter()
            .enumerate()
            .filter(|(_, state)| &state.at == position);
        match (states.next(), states.next()) {
            (None, _) => StateSourceLookup::Absent,
            (Some((state, _)), None) => {
                StateSourceLookup::Found(StateSource::Root(Some((scope_idx, state))))
            }
            (Some(_), Some(_)) => StateSourceLookup::Invalid,
        }
    }

    /// The state that enters a feature whose containers are all ordered: the
    /// last stored state before it, over members that change no state.
    fn entering(
        &mut self,
        scope_idx: usize,
        entry: &TimelineFeature<'a>,
        configuration: Option<&ConfigurationId>,
        start_policy: SymmetricStartPolicy,
    ) -> Option<StateSource> {
        let ir = self.ir;
        let around: Vec<_> = self.timelines[scope_idx].around(entry).collect();
        for &(container, index) in &around {
            let Container::Ordered { members, .. } = container else {
                return None;
            };
            for member in members.get(..index)?.iter().rev() {
                match self.at(scope_idx, configuration, &Position::After(member.clone())) {
                    StateSourceLookup::Found(source) => return Some(source),
                    StateSourceLookup::Invalid => return None,
                    StateSourceLookup::Absent => {}
                }
                let stateless = match member {
                    Member::Feature(feature) => ir.is_stateless(feature, configuration).ok()?,
                    Member::Container(inner) => {
                        for held in self.timelines[scope_idx].under(inner) {
                            if !ir.is_stateless(held.feature, configuration).ok()? {
                                return None;
                            }
                        }
                        true
                    }
                };
                if !stateless {
                    return None;
                }
            }
        }
        let (root, _) = around.last()?;
        match self.at(
            scope_idx,
            configuration,
            &Position::Start(root.id().clone()),
        ) {
            StateSourceLookup::Found(source) => Some(source),
            StateSourceLookup::Invalid => None,
            StateSourceLookup::Absent => (start_policy == SymmetricStartPolicy::VerifiedEmptyStart)
                .then_some(StateSource::Root(None)),
        }
    }

    /// The state that the base chain of `source` starts from.
    fn root(&mut self, source: StateSource) -> Option<CurrentPlace> {
        match source {
            StateSource::Root(root) => root,
            StateSource::Eval(at) => self.chains.root(at, self.limits).ok()?.1,
        }
    }

    /// Whether `state` is on the base chain of `later`.
    fn is_ancestor(&mut self, state: StateSource, later: StateSource) -> bool {
        match (state, later) {
            (StateSource::Root(root), _) => self.root(later) == root,
            (StateSource::Eval(_), StateSource::Root(_)) => false,
            (StateSource::Eval(state), StateSource::Eval(later)) => {
                let depth = self.chains.walk(state).depth;
                let mut next = Some(later);
                while let Some(at) = next {
                    if at == state {
                        return true;
                    }
                    let chain = self.chains.walk(at);
                    if chain.depth <= depth {
                        return false;
                    }
                    next = chain.base;
                }
                false
            }
        }
    }

    /// The records of the state of `source`.
    fn records(&self, source: StateSource) -> Option<Cow<'a, Topology>> {
        let ir = self.ir;
        match source {
            StateSource::Root(None) => Some(Cow::Owned(Topology::default())),
            StateSource::Root(Some((scope, state))) => {
                let scope = &ir.design.scopes[scope];
                let (records, _) = ir
                    .extent_parts(&scope.definition, &scope.current[state])
                    .ok()?;
                Some(records)
            }
            StateSource::Eval(at) => {
                let id = &ir.design.evaluations[at].id;
                let state = ir.resolved_evaluation_state(id, self.limits).ok()?;
                Some(Cow::Owned(state.into_records()))
            }
        }
    }

    /// The measure that the records of the two states of `query` give.
    fn measure(&self, query: &SymmetricQuery<'a>) -> Option<SymmetricMeasure> {
        let after_topo = self.records(query.after)?;
        let before_topo = self.records(query.before)?;
        let before_planes = TopologyPlaneIndex::raw(&before_topo);
        let (origin_point, axis) = resolve_extrude_origin_and_axis(
            self.ir,
            query.scope,
            query.extrude,
            query.configuration,
            |face_id| before_planes.face_plane(face_id),
        )?;
        let (linear_tol, angular_sin_tol) = cap_match_tolerances(self.ir);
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

        let allows_split_faces =
            matches!(query.extrude.output.boolean, Some(Boolean::Apply { .. }));
        let matches = |half_span| {
            candidate_matches(
                half_span,
                &new_caps,
                &before_index,
                allows_split_faces,
                linear_tol,
            )
        };
        match (matches(query.amount * 0.5), matches(query.amount)) {
            (true, false) => Some(SymmetricMeasure::Total),
            (false, true) => Some(SymmetricMeasure::PerSide),
            _ => None,
        }
    }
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

    let mut states = StateSources::new(ir, limits);
    let mut queries = Vec::new();

    for (req_idx, &(feature, configuration, start_policy)) in requests.iter().enumerate() {
        let (extrude, amount) = match symmetric_span(ir, feature, configuration) {
            None => continue,
            Some(SymmetricSpan::Stated(measure)) => {
                results[req_idx] = Some(measure);
                continue;
            }
            Some(SymmetricSpan::Unmeasured { extrude, amount }) => (extrude, amount),
        };
        let Some(query) = states.query(feature, configuration, extrude, amount, start_policy)
        else {
            continue;
        };
        let direction = if states.is_ancestor(query.before, query.after) {
            ChainDirection::Forward
        } else if states.is_ancestor(query.after, query.before) {
            ChainDirection::Backward
        } else {
            results[req_idx] = states.measure(&query);
            continue;
        };
        queries.push(ChainedQuery {
            req_idx,
            root: states.root(query.before),
            query,
            direction,
            origin_axis: None,
        });
    }

    if queries.is_empty() {
        return results;
    }

    let mut needed_evals = FastSet::default();
    let mut root_children: FastMap<Option<CurrentPlace>, Vec<usize>> = FastMap::default();
    let mut eval_children: FastMap<usize, Vec<usize>> = FastMap::default();
    let mut at_forward_before: FastMap<StateSource, Vec<usize>> = FastMap::default();
    let mut at_forward_after: FastMap<StateSource, Vec<usize>> = FastMap::default();
    let mut at_backward_before: FastMap<StateSource, Vec<usize>> = FastMap::default();

    for (q_idx, chained) in queries.iter().enumerate() {
        let query = &chained.query;
        match chained.direction {
            ChainDirection::Forward => {
                at_forward_before
                    .entry(query.before)
                    .or_default()
                    .push(q_idx);
                at_forward_after.entry(query.after).or_default().push(q_idx);
            }
            ChainDirection::Backward => {
                at_backward_before
                    .entry(query.before)
                    .or_default()
                    .push(q_idx);
            }
        }
        for source in [query.before, query.after] {
            if let StateSource::Eval(mut cur) = source {
                while needed_evals.insert(cur) {
                    let Some(base) = states.chains.walk(cur).base else {
                        root_children.entry(chained.root).or_default().push(cur);
                        break;
                    };
                    eval_children.entry(base).or_default().push(cur);
                    cur = base;
                }
            }
        }
    }

    let mut roots: Vec<_> = root_children.into_iter().collect();
    roots.sort_unstable_by_key(|(root, _)| *root);

    let (linear_tol, angular_sin_tol) = cap_match_tolerances(ir);
    let mut eval_dfs_depth: FastMap<usize, usize> = FastMap::default();

    for (root, top_children) in roots {
        enum DfsStep {
            Enter(usize),
            Exit,
        }
        let Some(root_topo) = states.records(StateSource::Root(root)) else {
            continue;
        };
        let mut state = PlaneTopoState::from_topology(&root_topo);

        if state.has_dup_faces {
            measure_under_root(&states, &queries, root, &mut results);
            continue;
        }

        if let Some(q_indices) = at_forward_before.get(&StateSource::Root(root)) {
            for &q_idx in q_indices {
                let chained = &mut queries[q_idx];
                chained.origin_axis = resolve_extrude_origin_and_axis(
                    ir,
                    chained.query.scope,
                    chained.query.extrude,
                    chained.query.configuration,
                    |face_id| state.face_plane(face_id.as_str()),
                );
            }
        }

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
                            let chained = &mut queries[q_idx];
                            chained.origin_axis = resolve_extrude_origin_and_axis(
                                ir,
                                chained.query.scope,
                                chained.query.extrude,
                                chained.query.configuration,
                                |face_id| state.face_plane(face_id.as_str()),
                            );
                        }
                    }

                    if let Some(q_indices) = at_forward_after.get(&source) {
                        for &q_idx in q_indices {
                            let ChainedQuery {
                                req_idx,
                                query,
                                origin_axis: Some((origin_point, axis)),
                                ..
                            } = &queries[q_idx]
                            else {
                                continue;
                            };
                            let b_depth = match query.before {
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
                                    origin_point: *origin_point,
                                    axis: *axis,
                                    linear_tol,
                                    angular_sin_tol,
                                },
                                &mut state,
                                &dfs_path[b_depth..],
                                &mut undo_stack[b_depth..],
                            ) {
                                results[*req_idx] = Some(measured);
                            }
                        }
                    }

                    if let Some(q_indices) = at_backward_before.get(&source) {
                        for &q_idx in q_indices {
                            let ChainedQuery { req_idx, query, .. } = &queries[q_idx];
                            let Some((origin_point, axis)) = resolve_extrude_origin_and_axis(
                                ir,
                                query.scope,
                                query.extrude,
                                query.configuration,
                                |face_id| state.face_plane(face_id.as_str()),
                            ) else {
                                continue;
                            };
                            let a_depth = match query.after {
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
                                results[*req_idx] = Some(measured);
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
            measure_under_root(&states, &queries, root, &mut results);
        }
    }

    results
}

/// The span of a symmetric extrusion.
enum SymmetricSpan<'a> {
    /// It states its measure.
    Stated(SymmetricMeasure),
    /// It states an amount without a measure and without a limit.
    Unmeasured {
        extrude: &'a Extrude,
        amount: &'a Dimension<crate::scalar::Length>,
    },
}

/// The span of `feature` in `configuration`, where it is a symmetric
/// extrusion.
fn symmetric_span<'a>(
    ir: &'a CadIr,
    feature: &FeatureId,
    configuration: Option<&ConfigurationId>,
) -> Option<SymmetricSpan<'a>> {
    let definition = ir.feature_definition_in(feature, configuration).ok()?;
    let FeatureOperation::Extrude(extrude) = &definition.operation else {
        return None;
    };
    match extrude.span.as_ref()? {
        Span::Symmetric {
            measure: Some(measure),
            ..
        } => Some(SymmetricSpan::Stated(*measure)),
        Span::Symmetric {
            amount: Some(amount),
            measure: None,
            limit: None,
        } => Some(SymmetricSpan::Unmeasured { extrude, amount }),
        _ => None,
    }
}

/// Measures on their records the queries whose chain starts from `root`.
fn measure_under_root(
    states: &StateSources<'_>,
    queries: &[ChainedQuery<'_>],
    root: Option<CurrentPlace>,
    results: &mut [Option<SymmetricMeasure>],
) {
    for chained in queries.iter().filter(|chained| chained.root == root) {
        results[chained.req_idx] = states.measure(&chained.query);
    }
}

struct EvalAfterInput<'a, 'b> {
    ir: &'a CadIr,
    query: &'b SymmetricQuery<'a>,
    origin_point: FinitePoint3,
    axis: UnitVector3,
    linear_tol: f64,
    angular_sin_tol: f64,
}

fn match_new_caps_against_before<'a>(
    query: &SymmetricQuery<'a>,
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
