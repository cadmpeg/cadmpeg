// SPDX-License-Identifier: Apache-2.0
//! Sketch-arrangement and profile-containment computational geometry.

use crate::design::sketches::{SketchEntityUse, SketchGeometry};
use crate::history_records::sole_relation_members;
use cadmpeg_core::convert::{f64_from_index, truncate_f64_to_i64, truncate_f64_to_usize};
use cadmpeg_core::decode::index_from_u32;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;

use crate::design::profile_select::historical_face_points;
use crate::history_records::fast_map::FastMap;
use crate::loss::F3dLossCode;
use crate::records::{
    sketch_relations::SketchRelationOperand,
    topology::extrude_selection::DesignExtrudeSelectionMember,
};
use cadmpeg_core::decode::AtomicWorkPool;
use cadmpeg_core::decode::{DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::disjoint_set;
use cadmpeg_ir::geometry::pcurve::evaluator::PcurveEvaluatorLanes;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::PositiveLength;
use std::cell::{Cell, RefCell};
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock, PoisonError, RwLock};

const EPS_GEOMETRY_HORIZONTAL_RAY_ARC_WINDING_E12: f64 = 1.0e-12;
const EPS_GEOMETRY_TANGENT_NESTED_LINE_PROFILE_E10: f64 = 1.0e-10;
const EPS_GEOMETRY_ARC_ANGULAR_TOLERANCE_E9: f64 = 1.0e-9;
const EPS_GEOMETRY_TANGENT_RAY_ANGLE_E9: f64 = 1.0e-9;

macro_rules! geometric {
    ($value:expr) => {
        match $value {
            Some(value) => value,
            None => return Ok(None),
        }
    };
}

mod counted_incidence;
mod ellipse;
pub(super) mod loop_nesting;
pub(super) mod member_loop_union;
mod nurbs_intersections;
mod trimmed_region;

use ellipse::{ClosedCurve, EllipseArc};
pub(crate) use trimmed_region::{
    detached_curves, trimmed_sketch_region, trimmed_sketch_region_cached, TrimmedSketchCache,
};

/// Radians between the departure tangents of two arrangement edges at one
/// node that leave in the same direction.
const ARRANGEMENT_TANGENT_TOLERANCE: f64 = 1.0e-9;
/// Inverse millimetres between the signed curvatures of two arrangement
/// edges that leave a node with the same tangent and bend alike.
const ARRANGEMENT_CURVATURE_TOLERANCE: f64 = 1.0e-12;
/// Fraction of a piece's coordinate magnitude that widens its bounds in
/// the separation sweep.
const CERTIFIED_SWEEP_BOUNDS_SLACK: f64 = 1.0e-9;

/// Local work cap for arrangement edge retention walks, shared by every walk
/// of one decode. An exhausted cap skips the arrangement.
// resource-cap: MAX_ARRANGEMENT_WALK_WORK = 4
pub(crate) const MAX_ARRANGEMENT_WALK_WORK: usize = 50_000_000;

// resource-cap: MAX_CROSSING_RUN_MATCH_WORK = 4
const MAX_CROSSING_RUN_MATCH_WORK: usize = 50_000_000;

/// Local cap on the certified tubes of one NURBS span. A span that needs
/// more skips the certification that uses it.
// resource-cap: MAX_SUBDIVISIONS = 4
const MAX_SUBDIVISIONS: f64 = 100_000.0;

type MemberFaceCacheKey = (
    crate::design::sketches::Sketch,
    Vec<crate::design::sketches::SketchEntity>,
    u64,
);
type MemberFaceCache = (MemberFaceCacheKey, Arc<Vec<SketchArrangementFace>>);

/// Local work caps of the sketch-profile geometry that binds extrude profile
/// selections, and the selections that skipped a search at each cap.
pub(crate) struct ProfileGeometryWork {
    /// The arrangement budget of each tracker of [`Self::with_isolated_flags`].
    pub(crate) isolated_limit: usize,
    join_envelope_limit: Cell<Option<usize>>,
    arrangement: WorkBudget,
    member_faces: std::cell::RefCell<Option<MemberFaceCache>>,
    crossing_run_matches: WorkBudget,
    crossing_run_skipped: Cell<bool>,
    crossing_run_skipped_selections: Cell<usize>,
    arrangement_skipped: Cell<bool>,
    densification_skipped: Cell<bool>,
    arrangement_skipped_selections: Cell<usize>,
    densification_skipped_selections: Cell<usize>,
    crossing_loop_skipped: Cell<bool>,
    crossing_loop_skipped_selections: Cell<usize>,
    crossing_loop_assumed: Cell<bool>,
    crossing_loop_assumed_selections: Cell<usize>,
    loop_flags_assumed: Cell<bool>,
    loop_flags_assumed_selections: Cell<usize>,
    coincident_direction_assumed: Cell<bool>,
    coincident_direction_assumed_selections: Cell<usize>,
    cut_regions_assumed: Cell<bool>,
    cut_regions_assumed_selections: Cell<usize>,
    cut_regions_beyond_profile: Cell<bool>,
    cut_regions_beyond_profile_selections: Cell<usize>,
    island_absence_assumed: Cell<bool>,
    island_absence_assumed_selections: Cell<usize>,
    piece_partition_assumed: Cell<bool>,
    piece_partition_assumed_selections: Cell<usize>,
    later_curve_boundary_assumed: Cell<bool>,
    later_curve_boundary_assumed_selections: Cell<usize>,
    revolve_axis_side_assumed: Cell<bool>,
    revolve_axis_side_assumed_selections: Cell<usize>,
    coincident_circle_piece_assumed: Cell<bool>,
    coincident_circle_piece_assumed_selections: Cell<usize>,
    polyline_side_assumed: Cell<bool>,
    polyline_side_assumed_selections: Cell<usize>,
    cap_outline_assumed: Cell<bool>,
    cap_outline_assumed_selections: Cell<usize>,
    cap_carrier_assumed: Cell<bool>,
    cap_carrier_assumed_selections: Cell<usize>,
    spatial_transition_assumed: Cell<bool>,
    spatial_transition_assumed_selections: Cell<usize>,
    hole_boundary_inferred_selections: Cell<usize>,
    region_hole_inferred_selections: Cell<usize>,
    crossing_runs_assumed: Cell<bool>,
    crossing_runs_assumed_selections: Cell<usize>,
    unresolved_profile_groups: Cell<usize>,
    composed_profile_groups: Cell<usize>,
    body_circle_rings_assumed_selections: Cell<usize>,
    sampled_regions: RefCell<Vec<RegionSampleEntry>>,
    arrangement_reuse: RefCell<Option<ArrangementReuse>>,
    shared_arrangements: RefCell<Option<Arc<SharedArrangements>>>,
    /// The builds this work has charged, with the work of each.
    paid_builds: RefCell<PaidBuilds>,
}

type PaidBuilds = FastMap<(ArrangementMode, ArrangementKey), usize>;

/// The arrangement that the profile lookups inside one
/// [`ProfileGeometryWork::reusing_arrangement`] call share, once built.
struct ArrangementReuse {
    key: ArrangementKey,
    built: Option<ArrangementBuild<SketchArrangementFace>>,
}

/// One arrangement build that a later call for its key takes in place of
/// building again.
enum ArrangementBuild<T> {
    /// The faces of a build that left the cap unexhausted and set no flag or
    /// inferred count, and the arrangement work it charged.
    Charged(Option<Arc<Vec<T>>>, usize),
    /// The faces of a build that began with the cap exhausted and set no
    /// inferred count, and the flags it set.
    Exhausted(Option<Arc<Vec<T>>>, [bool; SEARCH_FLAGS]),
}

impl<T> Clone for ArrangementBuild<T> {
    fn clone(&self) -> Self {
        match self {
            Self::Charged(faces, charged) => Self::Charged(faces.clone(), *charged),
            Self::Exhausted(faces, set) => Self::Exhausted(faces.clone(), *set),
        }
    }
}

impl<T> ArrangementBuild<T> {
    fn into_faces(self) -> Option<Arc<Vec<T>>> {
        match self {
            Self::Charged(faces, _) | Self::Exhausted(faces, _) => faces,
        }
    }
}

/// Keep `build` for `key`. A build of an exhausted cap states less, so it
/// does not replace a charged one.
fn keep_build<T, S: std::hash::BuildHasher>(
    builds: &RwLock<HashMap<ArrangementKey, ArrangementBuild<T>, S>>,
    key: ArrangementKey,
    build: ArrangementBuild<T>,
) {
    let mut builds = builds.write().unwrap_or_else(PoisonError::into_inner);
    if matches!(build, ArrangementBuild::Charged(..))
        || !matches!(builds.get(&key), Some(ArrangementBuild::Charged(..)))
    {
        builds.insert(key, build);
    }
}

/// The number of flags a search sets for the open selection.
const SEARCH_FLAGS: usize = 13;

/// The addresses of a sketch and of its entity slice, the slice length, and
/// the bits of a tolerance.
type ArrangementKey = (usize, usize, usize, u64);

/// The arrangements that [`ProfileGeometryWork::reusing_arrangement`] calls
/// inside one [`ProfileGeometryWork::sharing_arrangements`] call left
/// reusable, for keys of the sketches and entities that call holds borrowed.
struct SharedArrangements {
    /// The addresses the borrowed sketches occupy.
    sketches: std::ops::Range<usize>,
    /// The address and length of the borrowed entity slice.
    entities: (usize, usize),
    built: RwLock<HashMap<ArrangementKey, ArrangementBuild<SketchArrangementFace>>>,
    /// The endpoint scale of the borrowed entities, once a profile loop
    /// needs it.
    scale: OnceLock<f64>,
    /// The index of the first borrowed entity of each id, once a lookup
    /// needs it.
    positions: OnceLock<HashMap<String, usize>>,
    /// The positions of the borrowed entities of each sketch, in slice
    /// order, once a lookup needs them.
    sketch_members: OnceLock<
        HashMap<cadmpeg_ir::design::ids::SketchId, Vec<usize>, cadmpeg_ir::index::FastBuildHasher>,
    >,
    /// The profile layout of each key that a region test read.
    layouts: RwLock<HashMap<ArrangementKey, ProfileLayoutBuild>>,
    /// The atomic sketch regions of each key.
    atomic_regions: RwLock<FastMap<ArrangementKey, ArrangementBuild<AtomicSketchRegion>>>,
    /// Per-key single-flight locks for atomic arrangement computation.
    atomic_locks: std::sync::Mutex<FastMap<ArrangementKey, Arc<std::sync::Mutex<()>>>>,
    /// Cached carrier-refined region sample points per `(sketch, entities, tol)`.
    refined_samples: RwLock<RefinedSamplesMap>,
    /// Per-key single-flight locks for refined region sample computation.
    refined_locks: std::sync::Mutex<FastMap<ArrangementKey, Arc<std::sync::Mutex<()>>>>,
    /// Shared trimmed-sketch intersection cache for this scope.
    trimmed: TrimmedSketchCache,
}

type RefinedSamples = Arc<Vec<(Point2, Vec<usize>)>>;
type RefinedSamplesMap = FastMap<ArrangementKey, Option<RefinedSamples>>;

#[derive(Clone, Copy)]
struct Bounds {
    low: Point2,
    high: Point2,
}

impl Bounds {
    fn union(self, other: Self) -> Self {
        Self {
            low: Point2::new(self.low.u.min(other.low.u), self.low.v.min(other.low.v)),
            high: Point2::new(self.high.u.max(other.high.u), self.high.v.max(other.high.v)),
        }
    }

    fn excludes(self, point: Point2) -> bool {
        point.u < self.low.u
            || point.v < self.low.v
            || point.u > self.high.u
            || point.v > self.high.v
    }

    fn entity(entity: &crate::design::sketches::SketchEntity, tolerance: f64) -> Option<Self> {
        let (mut low, mut high, mut pad) = match &entity.geometry {
            SketchGeometry::Curve(PlanarCurve::Line { start, end }) => (
                Point2::new(start.u.min(end.u), start.v.min(end.v)),
                Point2::new(start.u.max(end.u), start.v.max(end.v)),
                tolerance * (1.0 + (end.u - start.u).abs().max((end.v - start.v).abs())),
            ),
            SketchGeometry::Curve(
                PlanarCurve::Circle { center, radius } | PlanarCurve::Arc { center, radius, .. },
            ) => (center.get(), center.get(), radius.get() + tolerance),
            SketchGeometry::Curve(PlanarCurve::Ellipse { center, radii, .. }) => (
                center.get(),
                center.get(),
                radii[0].get().max(radii[1].get()) + tolerance,
            ),
            SketchGeometry::Curve(PlanarCurve::Nurbs(curve)) => {
                let poles = curve.pole_rows();
                let mut low = poles.point_at(0)?.get();
                let mut high = low;
                for i in 0..poles.count() {
                    if poles.weight_at(i).is_some_and(|weight| weight <= 0.0) {
                        return None;
                    }
                    let p = poles.point_at(i)?;
                    low.u = low.u.min(p.u);
                    low.v = low.v.min(p.v);
                    high.u = high.u.max(p.u);
                    high.v = high.v.max(p.v);
                }
                (low, high, tolerance)
            }
            _ => return None,
        };
        let scale = low
            .u
            .abs()
            .max(low.v.abs())
            .max(high.u.abs())
            .max(high.v.abs())
            .max(pad)
            .max(1.0);
        pad += 64.0 * f64::EPSILON * scale;
        low.u -= pad;
        low.v -= pad;
        high.u += pad;
        high.v += pad;
        Some(Self { low, high })
    }
}

struct ProfileEntitiesBounds {
    bounds: Option<Bounds>,
    members: Vec<(usize, Option<Bounds>)>,
}

/// The boundaries of the profiles of one sketch, which of them strictly
/// contains which, and the positions of the entities of each profile.
struct ProfileLayout {
    boundaries: Vec<ProfileBoundary>,
    containment: Vec<Vec<bool>>,
    /// The profiles each profile immediately contains.
    holes: Vec<Vec<usize>>,
    profile_entities: Vec<ProfileEntitiesBounds>,
}

/// A profile layout, `None` when a profile has no boundary, and whether its
/// computation skipped a densification.
type ProfileLayoutBuild = (Option<Arc<ProfileLayout>>, bool);

impl SharedArrangements {
    /// Whether `key` names a sketch of the borrowed sketches over the
    /// borrowed entities, so that it names the same arrangement for as long
    /// as the call lasts.
    fn holds(&self, key: ArrangementKey) -> bool {
        let (sketch, entities, len, _) = key;
        self.sketches.contains(&sketch) && self.entities == (entities, len)
    }
}

/// The key of `sketch`, `entities`, and `tolerance`. The scope that holds a
/// key keeps the sketch and the slice borrowed, so an equal key names the
/// same sketch and entities.
fn arrangement_key(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    tolerance: f64,
) -> ArrangementKey {
    (
        std::ptr::from_ref(sketch).addr(),
        entities.as_ptr().addr(),
        entities.len(),
        tolerance.to_bits(),
    )
}

/// The samples of one set of atomic regions, keyed by the bits of the
/// tolerance and of each region polyline.
struct RegionSampleEntry {
    tolerance: u64,
    polylines: Vec<Vec<Point2>>,
    samples: Option<Vec<(Point2, Vec<usize>)>>,
}

pub(super) struct ProfileForks {
    shared: Arc<SharedArrangements>,
    arrangement: Arc<AtomicWorkPool>,
    crossing: Arc<AtomicWorkPool>,
    limits: [usize; 2],
    isolated_limit: usize,
    exhausted: [bool; 2],
    paid_builds: PaidBuilds,
}

pub(super) struct SelectionWork {
    join_envelope_limit: Option<usize>,
    counts: [usize; 24],
    arrangement: usize,
    crossing: usize,
    /// The builds that `arrangement` counts, with the work of each.
    paid_builds: Vec<((ArrangementMode, ArrangementKey), usize)>,
}

impl ProfileForks {
    pub(super) fn local(&self) -> ProfileGeometryWork {
        let local = ProfileGeometryWork {
            isolated_limit: self.isolated_limit,
            shared_arrangements: RefCell::new(Some(Arc::clone(&self.shared))),
            arrangement: WorkBudget::drawing_from(&self.arrangement, self.limits[0]),
            crossing_run_matches: WorkBudget::drawing_from(&self.crossing, self.limits[1]),
            paid_builds: RefCell::new(self.paid_builds.clone()),
            ..ProfileGeometryWork::new()
        };
        if self.exhausted[0] {
            local.arrangement.exhaust();
        }
        if self.exhausted[1] {
            local.crossing_run_matches.exhaust();
        }
        local
    }
}

impl ProfileGeometryWork {
    pub(super) fn forks(&self, workers: usize) -> Option<ProfileForks> {
        if self.selection_flags().iter().any(|(flag, _)| flag.get()) {
            return None;
        }
        let limits = [
            self.arrangement.remaining(),
            self.crossing_run_matches.remaining(),
        ];
        Some(ProfileForks {
            shared: self.shared_arrangements.borrow().clone()?,
            arrangement: Arc::new(AtomicWorkPool::new(limits[0], workers)),
            crossing: Arc::new(AtomicWorkPool::new(limits[1], workers)),
            limits,
            isolated_limit: self.isolated_limit,
            exhausted: [
                self.arrangement.exhausted(),
                self.crossing_run_matches.exhausted(),
            ],
            paid_builds: self.paid_builds.borrow().clone(),
        })
    }

    fn counters(&self) -> [&Cell<usize>; 24] {
        [
            &self.crossing_run_skipped_selections,
            &self.arrangement_skipped_selections,
            &self.densification_skipped_selections,
            &self.crossing_loop_skipped_selections,
            &self.crossing_loop_assumed_selections,
            &self.loop_flags_assumed_selections,
            &self.coincident_direction_assumed_selections,
            &self.cut_regions_assumed_selections,
            &self.cut_regions_beyond_profile_selections,
            &self.island_absence_assumed_selections,
            &self.piece_partition_assumed_selections,
            &self.later_curve_boundary_assumed_selections,
            &self.revolve_axis_side_assumed_selections,
            &self.coincident_circle_piece_assumed_selections,
            &self.polyline_side_assumed_selections,
            &self.cap_outline_assumed_selections,
            &self.cap_carrier_assumed_selections,
            &self.spatial_transition_assumed_selections,
            &self.hole_boundary_inferred_selections,
            &self.region_hole_inferred_selections,
            &self.crossing_runs_assumed_selections,
            &self.unresolved_profile_groups,
            &self.composed_profile_groups,
            &self.body_circle_rings_assumed_selections,
        ]
    }

    pub(super) fn completed(&self, forks: &ProfileForks) -> Option<SelectionWork> {
        if [
            self.arrangement.exhausted(),
            self.crossing_run_matches.exhausted(),
        ] != forks.exhausted
        {
            return None;
        }
        Some(SelectionWork {
            join_envelope_limit: self.join_envelope_limit.get(),
            counts: self.counters().map(Cell::get),
            arrangement: self.arrangement.consumed(),
            crossing: self.crossing_run_matches.consumed(),
            paid_builds: self
                .paid_builds
                .borrow()
                .iter()
                .filter(|(build, _)| !forks.paid_builds.contains_key(build))
                .map(|(build, charged)| (*build, *charged))
                .collect(),
        })
    }

    /// Add the work of a forked selection. A build that an earlier selection
    /// has charged is not charged again.
    pub(super) fn merge(&self, work: &SelectionWork) {
        if let Some(limit) = work.join_envelope_limit {
            self.note_join_envelope_capped(limit);
        }
        let mut paid_builds = self.paid_builds.borrow_mut();
        let repeated: usize = work
            .paid_builds
            .iter()
            .filter(|(build, charged)| paid_builds.insert(*build, *charged).is_some())
            .map(|(_, charged)| charged)
            .sum();
        let arrangement = work.arrangement - repeated;
        if arrangement > 0 {
            self.arrangement.charge_by(arrangement);
        }
        if work.crossing > 0 {
            self.crossing_run_matches.charge_by(work.crossing);
        }
        for (count, add) in self.counters().into_iter().zip(work.counts) {
            count.set(count.get() + add);
        }
    }

    pub(crate) fn note_join_envelope_capped(&self, limit: usize) {
        self.join_envelope_limit.set(Some(limit));
    }

    pub(crate) fn new() -> Self {
        Self::with_arrangement_work(MAX_ARRANGEMENT_WALK_WORK)
    }

    /// Creates a fresh work tracker with isolated flags and budgets while
    /// reusing the caller's shared sketch arrangement cache.
    pub(crate) fn with_isolated_flags(&self) -> Self {
        let mut work = Self::with_arrangement_work(self.isolated_limit);
        work.isolated_limit = self.isolated_limit;
        work.shared_arrangements
            .borrow_mut()
            .clone_from(&self.shared_arrangements.borrow());
        work
    }

    /// Note for the open selection each search that `other`, a tracker with a
    /// budget of its own, skipped at a work cap.
    pub(super) fn note_skips_of(&self, other: &Self) {
        for (flag, skipped) in [
            (&self.arrangement_skipped, &other.arrangement_skipped),
            (&self.crossing_run_skipped, &other.crossing_run_skipped),
            (&self.densification_skipped, &other.densification_skipped),
        ] {
            flag.set(flag.get() || skipped.get());
        }
    }

    /// Whether the open selection skipped a search at a work cap.
    pub(super) fn skipped(&self) -> bool {
        self.arrangement_skipped.get()
            || self.crossing_run_skipped.get()
            || self.densification_skipped.get()
    }

    /// Charge walks over `curves` curves to the arrangement cap. `None` is a
    /// number that overflows. A refusal notes that the open selection skipped
    /// a search.
    pub(super) fn charge_walks(&self, curves: Option<usize>) -> bool {
        let charged = curves.is_some_and(|curves| self.arrangement.charge_by(curves));
        if !charged {
            self.arrangement_skipped.set(true);
        }
        charged
    }

    pub(crate) fn with_arrangement_work(limit: usize) -> Self {
        Self {
            isolated_limit: MAX_ARRANGEMENT_WALK_WORK,
            join_envelope_limit: Cell::new(None),
            arrangement: WorkBudget::new(limit),
            member_faces: std::cell::RefCell::new(None),
            crossing_run_matches: WorkBudget::new(MAX_CROSSING_RUN_MATCH_WORK),
            crossing_run_skipped: Cell::new(false),
            crossing_run_skipped_selections: Cell::new(0),
            arrangement_skipped: Cell::new(false),
            densification_skipped: Cell::new(false),
            arrangement_skipped_selections: Cell::new(0),
            densification_skipped_selections: Cell::new(0),
            crossing_loop_skipped: Cell::new(false),
            crossing_loop_skipped_selections: Cell::new(0),
            crossing_loop_assumed: Cell::new(false),
            crossing_loop_assumed_selections: Cell::new(0),
            loop_flags_assumed: Cell::new(false),
            loop_flags_assumed_selections: Cell::new(0),
            coincident_direction_assumed: Cell::new(false),
            coincident_direction_assumed_selections: Cell::new(0),
            cut_regions_assumed: Cell::new(false),
            cut_regions_assumed_selections: Cell::new(0),
            cut_regions_beyond_profile: Cell::new(false),
            cut_regions_beyond_profile_selections: Cell::new(0),
            island_absence_assumed: Cell::new(false),
            island_absence_assumed_selections: Cell::new(0),
            piece_partition_assumed: Cell::new(false),
            piece_partition_assumed_selections: Cell::new(0),
            later_curve_boundary_assumed: Cell::new(false),
            later_curve_boundary_assumed_selections: Cell::new(0),
            revolve_axis_side_assumed: Cell::new(false),
            revolve_axis_side_assumed_selections: Cell::new(0),
            coincident_circle_piece_assumed: Cell::new(false),
            coincident_circle_piece_assumed_selections: Cell::new(0),
            polyline_side_assumed: Cell::new(false),
            polyline_side_assumed_selections: Cell::new(0),
            cap_outline_assumed: Cell::new(false),
            cap_outline_assumed_selections: Cell::new(0),
            cap_carrier_assumed: Cell::new(false),
            cap_carrier_assumed_selections: Cell::new(0),
            spatial_transition_assumed: Cell::new(false),
            spatial_transition_assumed_selections: Cell::new(0),
            hole_boundary_inferred_selections: Cell::new(0),
            region_hole_inferred_selections: Cell::new(0),
            crossing_runs_assumed: Cell::new(false),
            crossing_runs_assumed_selections: Cell::new(0),
            unresolved_profile_groups: Cell::new(0),
            composed_profile_groups: Cell::new(0),
            body_circle_rings_assumed_selections: Cell::new(0),
            sampled_regions: RefCell::new(Vec::new()),
            arrangement_reuse: RefCell::new(None),
            shared_arrangements: RefCell::new(None),
            paid_builds: RefCell::default(),
        }
    }

    /// The first entity of `entities` with `id`, through
    /// [`Self::entity_position`].
    pub(crate) fn find_entity<'a>(
        &self,
        entities: &'a [crate::design::sketches::SketchEntity],
        id: &cadmpeg_ir::design::ids::SketchEntityId,
    ) -> Option<&'a crate::design::sketches::SketchEntity> {
        entities.get(self.entity_position(entities, id)?)
    }

    /// A same-sketch extrude profile group did not resolve to one selection.
    pub(crate) fn note_unresolved_profile_group(&self) {
        self.unresolved_profile_groups
            .set(self.unresolved_profile_groups.get() + 1);
    }

    /// A same-sketch extrude profile group composed its operand regions as their union.
    pub(crate) fn note_composed_profile_group(&self) {
        self.composed_profile_groups
            .set(self.composed_profile_groups.get() + 1);
    }

    /// Run `run` with one shared build of the arrangement of `sketch` and
    /// `entities` at `tolerance` for the region lookups inside it. Inside a
    /// [`Self::sharing_arrangements`] call that holds the sketch and the
    /// entities, the build is shared with the other calls for the same key.
    pub(super) fn reusing_arrangement<T>(
        &self,
        sketch: &crate::design::sketches::Sketch,
        entities: &[crate::design::sketches::SketchEntity],
        tolerance: f64,
        run: impl FnOnce() -> T,
    ) -> T {
        let key = arrangement_key(sketch, entities, tolerance);
        let built = self
            .shared_arrangements
            .borrow()
            .as_ref()
            .filter(|shared| shared.holds(key))
            .and_then(|shared| {
                shared
                    .built
                    .read()
                    .unwrap_or_else(PoisonError::into_inner)
                    .get(&key)
                    .cloned()
            });
        let outer = self
            .arrangement_reuse
            .replace(Some(ArrangementReuse { key, built }));
        let result = run();
        let reuse = self.arrangement_reuse.replace(outer);
        if let (
            Some(shared),
            Some(ArrangementReuse {
                built: Some(built), ..
            }),
        ) = (self.shared_arrangements.borrow_mut().as_mut(), reuse)
        {
            if shared.holds(key) {
                keep_build(&shared.built, key, built);
            }
        }
        result
    }

    /// Run `run` with the arrangement builds that
    /// [`Self::reusing_arrangement`] shares across its calls for sketches of
    /// `sketches` over `entities`.
    pub(crate) fn sharing_arrangements<T>(
        &self,
        sketches: &[crate::design::sketches::Sketch],
        entities: &[crate::design::sketches::SketchEntity],
        run: impl FnOnce() -> T,
    ) -> T {
        let range = sketches.as_ptr_range();
        let outer = self
            .shared_arrangements
            .replace(Some(Arc::new(SharedArrangements {
                sketches: range.start.addr()..range.end.addr(),
                entities: (entities.as_ptr().addr(), entities.len()),
                built: RwLock::default(),
                scale: OnceLock::new(),
                positions: OnceLock::new(),
                sketch_members: OnceLock::new(),
                layouts: RwLock::default(),
                atomic_regions: RwLock::default(),
                atomic_locks: std::sync::Mutex::default(),
                refined_samples: RwLock::default(),
                refined_locks: std::sync::Mutex::default(),
                trimmed: TrimmedSketchCache::new(),
            })));
        let outer_paid = self.paid_builds.take();
        let result = run();
        self.paid_builds.replace(outer_paid);
        self.shared_arrangements.replace(outer);
        result
    }

    /// The index of the first entity of `entities` with `id`. Inside a
    /// [`Self::sharing_arrangements`] call that holds `entities`, the
    /// positions of the borrowed slice are indexed once for the call.
    fn entity_position(
        &self,
        entities: &[crate::design::sketches::SketchEntity],
        id: &cadmpeg_ir::design::ids::SketchEntityId,
    ) -> Option<usize> {
        let shared = self.shared_arrangements.borrow();
        let Some(shared) = shared
            .as_ref()
            .filter(|shared| shared.entities == (entities.as_ptr().addr(), entities.len()))
        else {
            return entities.iter().position(|entity| entity.id() == id);
        };
        shared
            .positions
            .get_or_init(|| {
                let mut positions = HashMap::with_capacity(entities.len());
                for (index, entity) in entities.iter().enumerate() {
                    positions
                        .entry(entity.id().as_str().to_owned())
                        .or_insert(index);
                }
                positions
            })
            .get(id.as_str())
            .copied()
    }

    /// The entities of `entities` that belong to `sketch`, in slice order.
    /// Inside a [`Self::sharing_arrangements`] call that holds `entities`,
    /// the borrowed entities are grouped by sketch once for the call.
    fn sketch_members<'e>(
        &self,
        sketch: &crate::design::sketches::Sketch,
        entities: &'e [crate::design::sketches::SketchEntity],
    ) -> Vec<&'e crate::design::sketches::SketchEntity> {
        let shared = self.shared_arrangements.borrow();
        let Some(shared) = shared
            .as_ref()
            .filter(|shared| shared.entities == (entities.as_ptr().addr(), entities.len()))
        else {
            return entities
                .iter()
                .filter(|entity| entity.sketch == sketch.id)
                .collect();
        };
        shared
            .sketch_members
            .get_or_init(|| {
                let mut members = HashMap::<_, Vec<usize>, _>::default();
                for (index, entity) in entities.iter().enumerate() {
                    members
                        .entry(entity.sketch.clone())
                        .or_default()
                        .push(index);
                }
                members
            })
            .get(&sketch.id)
            .map_or_else(Vec::new, |positions| {
                positions.iter().map(|&index| &entities[index]).collect()
            })
    }

    /// The profile layout `compute` gives for `key`. Inside a
    /// [`Self::sharing_arrangements`] call that holds the sketch and the
    /// entities of `key`, it is computed once for the call, and each later
    /// lookup sets the densification flag that the computation set.
    fn profile_layout(
        &self,
        key: ArrangementKey,
        compute: impl FnOnce() -> Result<Option<ProfileLayout>, CodecError>,
    ) -> Result<Option<Arc<ProfileLayout>>, CodecError> {
        let cached = self
            .shared_arrangements
            .borrow()
            .as_ref()
            .filter(|shared| shared.holds(key))
            .and_then(|shared| {
                shared
                    .layouts
                    .read()
                    .unwrap_or_else(PoisonError::into_inner)
                    .get(&key)
                    .cloned()
            });
        if let Some((layout, densification_skipped)) = cached {
            if densification_skipped {
                self.densification_skipped.set(true);
            }
            return Ok(layout);
        }
        let outer = self.densification_skipped.replace(false);
        let layout = compute();
        let skipped = self.densification_skipped.get();
        self.densification_skipped.set(outer || skipped);
        let layout = layout?.map(Arc::new);
        if let Some(shared) = self
            .shared_arrangements
            .borrow()
            .as_ref()
            .filter(|shared| shared.holds(key))
        {
            shared
                .layouts
                .write()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(key, (layout.clone(), skipped));
        }
        Ok(layout)
    }

    /// Resolves a trimmed sketch region using the shared
    /// [`TrimmedSketchCache`] when inside [`Self::sharing_arrangements`].
    pub(crate) fn trimmed_sketch_region(
        &self,
        sketch: &crate::design::sketches::Sketch,
        entities: &[crate::design::sketches::SketchEntity],
        outer: &[crate::design::profiles::SketchProfileBoundaryUse],
        holes: &[Vec<crate::design::profiles::SketchProfileBoundaryUse>],
        tolerance: f64,
    ) -> Option<cadmpeg_ir::design::selection::SketchRegion> {
        let shared = self.shared_arrangements.borrow().clone();
        match shared {
            Some(shared) if shared.holds(arrangement_key(sketch, entities, tolerance)) => {
                trimmed_sketch_region_cached(
                    &shared.trimmed,
                    sketch,
                    entities,
                    outer,
                    holes,
                    tolerance,
                )
            }
            _ => trimmed_sketch_region(sketch, entities, outer, holes, tolerance),
        }
    }

    /// Cached carrier-refined samples for `(sketch, entities, tolerance)` inside
    /// [`Self::sharing_arrangements`].
    pub(super) fn refined_region_samples(
        &self,
        sketch: &crate::design::sketches::Sketch,
        entities: &[crate::design::sketches::SketchEntity],
        tolerance: f64,
        compute: impl FnOnce() -> Option<Vec<(Point2, Vec<usize>)>>,
    ) -> Option<RefinedSamples> {
        let key = arrangement_key(sketch, entities, tolerance);
        let shared = self
            .shared_arrangements
            .borrow()
            .as_ref()
            .filter(|shared| shared.holds(key))
            .cloned();
        let Some(shared) = shared else {
            return compute().map(Arc::new);
        };
        if let Some(hit) = shared
            .refined_samples
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            .cloned()
        {
            return hit;
        }
        let key_lock = Arc::clone(
            shared
                .refined_locks
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(key)
                .or_insert_with(|| Arc::new(std::sync::Mutex::new(()))),
        );
        let _flight = key_lock.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(hit) = shared
            .refined_samples
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            .cloned()
        {
            return hit;
        }
        let built = compute().map(Arc::new);
        let result = shared
            .refined_samples
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(key)
            .or_insert_with(|| built.clone())
            .clone();
        result
    }

    /// The endpoint scale `compute` gives for `entities`. Inside a
    /// [`Self::sharing_arrangements`] call that holds `entities`, it is
    /// computed once for the call.
    fn entity_scale(
        &self,
        entities: &[crate::design::sketches::SketchEntity],
        compute: impl FnOnce() -> Result<f64, CodecError>,
    ) -> Result<f64, CodecError> {
        let shared = self.shared_arrangements.borrow();
        let Some(shared) = shared
            .as_ref()
            .filter(|shared| shared.entities == (entities.as_ptr().addr(), entities.len()))
        else {
            return compute();
        };
        if let Some(scale) = shared.scale.get() {
            return Ok(*scale);
        }
        let scale = compute()?;
        Ok(*shared.scale.get_or_init(|| scale))
    }

    /// The faces `build` makes for `key`. Inside a
    /// [`Self::reusing_arrangement`] call for `key`, a later call takes the
    /// faces of an earlier build that [`Self::takes_build`].
    fn arrangement_faces(
        &self,
        key: ArrangementKey,
        build: impl FnOnce() -> Result<Option<Vec<SketchArrangementFace>>, CodecError>,
    ) -> Result<Option<Arc<Vec<SketchArrangementFace>>>, CodecError> {
        let scoped = self
            .arrangement_reuse
            .borrow()
            .as_ref()
            .filter(|reuse| reuse.key == key)
            .map(|reuse| reuse.built.clone());
        let Some(built) = scoped else {
            return Ok(build()?.map(Arc::new));
        };
        let build_key = (ArrangementMode::ProfileLoops, key);
        if let Some(built) = built.filter(|built| self.takes_build(build_key, built)) {
            return Ok(built.into_faces());
        }
        self.run_build(build_key, build, |built| {
            if let Some(reuse) = self.arrangement_reuse.borrow_mut().as_mut() {
                reuse.built = Some(built);
            }
        })
    }

    /// Whether a call can take `built`, which another call made for `key`.
    /// This work charges a build once, whichever thread ran it, so its total
    /// does not depend on the timing of the threads. False when the cap does
    /// not hold that work, or when the build is of an exhausted cap and this
    /// cap is not exhausted.
    fn takes_build<T>(
        &self,
        key: (ArrangementMode, ArrangementKey),
        built: &ArrangementBuild<T>,
    ) -> bool {
        match built {
            ArrangementBuild::Charged(_, charged) => {
                if let Entry::Vacant(unpaid) = self.paid_builds.borrow_mut().entry(key) {
                    if self.arrangement.exhausted()
                        || self.arrangement.remaining() < *charged
                        || (*charged > 0 && !self.arrangement.charge_by(*charged))
                    {
                        return false;
                    }
                    unpaid.insert(*charged);
                }
                true
            }
            ArrangementBuild::Exhausted(_, set) => {
                if !self.arrangement.exhausted() {
                    return false;
                }
                for (flag, set) in self.flag_cells().into_iter().zip(set) {
                    flag.set(flag.get() || *set);
                }
                true
            }
        }
    }

    /// Run `build` for `key`, and give it to `keep` for later calls unless
    /// its outcome holds for this call alone.
    fn run_build<T>(
        &self,
        key: (ArrangementMode, ArrangementKey),
        build: impl FnOnce() -> Result<Option<Vec<T>>, CodecError>,
        keep: impl FnOnce(ArrangementBuild<T>),
    ) -> Result<Option<Arc<Vec<T>>>, CodecError> {
        let exhausted = self.arrangement.exhausted();
        let flags = self.flag_cells();
        let outer_flags = flags.map(Cell::take);
        let inferred = self.inferred_counts();
        let consumed = self.arrangement.consumed();
        let faces = build();
        let set = flags.map(Cell::get);
        let reusable = self.inferred_counts() == inferred
            && (exhausted || !(self.arrangement.exhausted() || set.contains(&true)));
        let charged = self.arrangement.consumed() - consumed;
        for (flag, outer) in flags.iter().zip(outer_flags) {
            flag.set(flag.get() || outer);
        }
        let faces = faces?.map(Arc::new);
        if reusable {
            keep(if exhausted {
                ArrangementBuild::Exhausted(faces.clone(), set)
            } else {
                self.paid_builds.borrow_mut().insert(key, charged);
                ArrangementBuild::Charged(faces.clone(), charged)
            });
        }
        Ok(faces)
    }

    /// Every flag a search sets for the open selection.
    fn flag_cells(&self) -> [&Cell<bool>; SEARCH_FLAGS] {
        [
            &self.arrangement_skipped,
            &self.densification_skipped,
            &self.crossing_loop_skipped,
            &self.crossing_loop_assumed,
            &self.loop_flags_assumed,
            &self.coincident_direction_assumed,
            &self.cut_regions_assumed,
            &self.cut_regions_beyond_profile,
            &self.island_absence_assumed,
            &self.polyline_side_assumed,
            &self.cap_outline_assumed,
            &self.cap_carrier_assumed,
            &self.spatial_transition_assumed,
        ]
    }

    /// The samples `sample` takes of `regions` at `tolerance`. Each distinct
    /// tolerance and set of region polylines is sampled once.
    pub(super) fn region_samples(
        &self,
        regions: &[AtomicSketchRegion],
        tolerance: f64,
        sample: impl FnOnce() -> Option<Vec<(Point2, Vec<usize>)>>,
    ) -> Option<Vec<(Point2, Vec<usize>)>> {
        let same_points = |left: &[Point2], right: &[Point2]| {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right)
                    .all(|(a, b)| a.u.to_bits() == b.u.to_bits() && a.v.to_bits() == b.v.to_bits())
        };
        let hit = self
            .sampled_regions
            .borrow()
            .iter()
            .find(|entry| {
                entry.tolerance == tolerance.to_bits()
                    && entry.polylines.len() == regions.len()
                    && entry
                        .polylines
                        .iter()
                        .zip(regions)
                        .all(|(polyline, region)| same_points(polyline, &region.polyline))
            })
            .map(|entry| entry.samples.clone());
        if let Some(samples) = hit {
            return samples;
        }
        let samples = sample();
        self.sampled_regions.borrow_mut().push(RegionSampleEntry {
            tolerance: tolerance.to_bits(),
            polylines: regions
                .iter()
                .map(|region| region.polyline.clone())
                .collect(),
            samples: samples.clone(),
        });
        samples
    }

    pub(crate) fn record_hole_boundary_profile_inferred(&self) {
        self.hole_boundary_inferred_selections
            .set(self.hole_boundary_inferred_selections.get() + 1);
    }

    pub(crate) fn record_region_hole_profile_inferred(&self) {
        self.region_hole_inferred_selections
            .set(self.region_hole_inferred_selections.get() + 1);
    }

    pub(crate) fn record_body_circle_rings_assumed(&self) {
        self.body_circle_rings_assumed_selections
            .set(self.body_circle_rings_assumed_selections.get() + 1);
    }

    pub(crate) fn inferred_counts(&self) -> (usize, usize) {
        (
            self.hole_boundary_inferred_selections.get(),
            self.region_hole_inferred_selections.get(),
        )
    }

    pub(crate) fn set_inferred_counts(&self, counts: (usize, usize)) {
        self.hole_boundary_inferred_selections.set(counts.0);
        self.region_hole_inferred_selections.set(counts.1);
    }

    pub(crate) fn assumed_flags(&self) -> [bool; 13] {
        [
            self.crossing_loop_assumed.get(),
            self.loop_flags_assumed.get(),
            self.coincident_direction_assumed.get(),
            self.cut_regions_assumed.get(),
            self.cut_regions_beyond_profile.get(),
            self.island_absence_assumed.get(),
            self.polyline_side_assumed.get(),
            self.cap_outline_assumed.get(),
            self.cap_carrier_assumed.get(),
            self.crossing_runs_assumed.get(),
            self.piece_partition_assumed.get(),
            self.coincident_circle_piece_assumed.get(),
            self.later_curve_boundary_assumed.get(),
        ]
    }

    pub(crate) fn set_assumed_flags(&self, flags: [bool; 13]) {
        self.crossing_loop_assumed.set(flags[0]);
        self.loop_flags_assumed.set(flags[1]);
        self.coincident_direction_assumed.set(flags[2]);
        self.cut_regions_assumed.set(flags[3]);
        self.cut_regions_beyond_profile.set(flags[4]);
        self.island_absence_assumed.set(flags[5]);
        self.polyline_side_assumed.set(flags[6]);
        self.cap_outline_assumed.set(flags[7]);
        self.cap_carrier_assumed.set(flags[8]);
        self.crossing_runs_assumed.set(flags[9]);
        self.piece_partition_assumed.set(flags[10]);
        self.coincident_circle_piece_assumed.set(flags[11]);
        self.later_curve_boundary_assumed.set(flags[12]);
    }

    /// The number of assumptions that the closed selections made.
    pub(crate) fn assumptions(&self) -> usize {
        [
            &self.crossing_runs_assumed_selections,
            &self.crossing_loop_assumed_selections,
            &self.coincident_direction_assumed_selections,
            &self.loop_flags_assumed_selections,
            &self.cut_regions_assumed_selections,
            &self.cut_regions_beyond_profile_selections,
            &self.island_absence_assumed_selections,
            &self.piece_partition_assumed_selections,
            &self.coincident_circle_piece_assumed_selections,
            &self.later_curve_boundary_assumed_selections,
            &self.polyline_side_assumed_selections,
            &self.cap_outline_assumed_selections,
            &self.cap_carrier_assumed_selections,
            &self.spatial_transition_assumed_selections,
            &self.hole_boundary_inferred_selections,
            &self.region_hole_inferred_selections,
            &self.composed_profile_groups,
            &self.body_circle_rings_assumed_selections,
        ]
        .into_iter()
        .map(Cell::get)
        .sum()
    }

    /// The result of `run`, and whether it made an assumption.
    pub(crate) fn assuming<T>(&self, run: impl FnOnce() -> T) -> (T, bool) {
        let outer = self.assumed_flags();
        let counted = self.assumptions();
        self.set_assumed_flags(Default::default());
        let result = run();
        let flags = self.assumed_flags();
        let assumed = flags.contains(&true) || self.assumptions() != counted;
        self.set_assumed_flags(std::array::from_fn(|flag| outer[flag] || flags[flag]));
        (result, assumed)
    }

    /// Each flag that the open selection can set, with the count of closed
    /// selections that set it.
    fn selection_flags(&self) -> [(&Cell<bool>, &Cell<usize>); 19] {
        [
            (
                &self.crossing_run_skipped,
                &self.crossing_run_skipped_selections,
            ),
            (
                &self.crossing_runs_assumed,
                &self.crossing_runs_assumed_selections,
            ),
            (
                &self.arrangement_skipped,
                &self.arrangement_skipped_selections,
            ),
            (
                &self.densification_skipped,
                &self.densification_skipped_selections,
            ),
            (
                &self.crossing_loop_skipped,
                &self.crossing_loop_skipped_selections,
            ),
            (
                &self.crossing_loop_assumed,
                &self.crossing_loop_assumed_selections,
            ),
            (
                &self.coincident_direction_assumed,
                &self.coincident_direction_assumed_selections,
            ),
            (
                &self.loop_flags_assumed,
                &self.loop_flags_assumed_selections,
            ),
            (
                &self.cut_regions_assumed,
                &self.cut_regions_assumed_selections,
            ),
            (
                &self.cut_regions_beyond_profile,
                &self.cut_regions_beyond_profile_selections,
            ),
            (
                &self.island_absence_assumed,
                &self.island_absence_assumed_selections,
            ),
            (
                &self.piece_partition_assumed,
                &self.piece_partition_assumed_selections,
            ),
            (
                &self.later_curve_boundary_assumed,
                &self.later_curve_boundary_assumed_selections,
            ),
            (
                &self.revolve_axis_side_assumed,
                &self.revolve_axis_side_assumed_selections,
            ),
            (
                &self.coincident_circle_piece_assumed,
                &self.coincident_circle_piece_assumed_selections,
            ),
            (
                &self.polyline_side_assumed,
                &self.polyline_side_assumed_selections,
            ),
            (
                &self.cap_outline_assumed,
                &self.cap_outline_assumed_selections,
            ),
            (
                &self.cap_carrier_assumed,
                &self.cap_carrier_assumed_selections,
            ),
            (
                &self.spatial_transition_assumed,
                &self.spatial_transition_assumed_selections,
            ),
        ]
    }

    /// Close one profile selection. Count it against each cap that skipped a
    /// search since the previous selection closed.
    pub(crate) fn finish_selection(&self) {
        for (skipped, selections) in self.selection_flags() {
            if skipped.take() {
                selections.set(selections.get() + 1);
            }
        }
    }

    /// Record that the open selection took regions from a self-crossing
    /// stored loop split by curve-use counts.
    pub(crate) fn note_crossing_loop_assumed(&self) {
        self.crossing_loop_assumed.set(true);
    }

    pub(crate) fn note_crossing_runs_assumed(&self) {
        self.crossing_runs_assumed.set(true);
    }

    /// Record that the member flags of an edge of coincident curves decided
    /// a counted member ring of the open selection.
    /// Record that the open selection joined stored loops to faces through
    /// the assumed reading of each entry's first operand.
    pub(crate) fn note_loop_flags_assumed(&self) {
        self.loop_flags_assumed.set(true);
    }

    pub(crate) fn note_coincident_direction_assumed(&self) {
        self.coincident_direction_assumed.set(true);
    }

    /// Record that the open selection took regions from the faces a cut
    /// changed.
    pub(crate) fn note_cut_regions_assumed(&self) {
        self.cut_regions_assumed.set(true);
    }

    /// Record that the open selection took the regions a cut removed from the
    /// planes it changed in place of the stored profile reading, with region
    /// boundaries that include curves outside the stored profile.
    pub(crate) fn note_cut_regions_beyond_profile(&self) {
        self.cut_regions_beyond_profile.set(true);
    }

    /// Record that the open selection took a face that a curve outside the
    /// arrangement can lie inside, as a face without that curve's island.
    pub(crate) fn note_island_absence_assumed(&self) {
        self.island_absence_assumed.set(true);
    }

    /// Record that the open selection matched counted members to a joined
    /// face ring through the member-list piece partition.
    pub(crate) fn note_piece_partition_assumed(&self) {
        self.piece_partition_assumed.set(true);
    }

    /// Record that the open selection took the one face that every named
    /// curve bounds, with boundary curves that the member list does not name.
    pub(crate) fn note_later_curve_boundary_assumed(&self) {
        self.later_curve_boundary_assumed.set(true);
    }

    /// Record that the open selection took the one of several equal faces
    /// that lies on one side of the Revolve axis.
    pub(crate) fn note_revolve_axis_side_assumed(&self) {
        self.revolve_axis_side_assumed.set(true);
    }

    /// Record that the open selection read a piece of a circle with a
    /// coincident twin over a partition with an assumed node at angle pi.
    pub(crate) fn note_coincident_circle_piece_assumed(&self) {
        self.coincident_circle_piece_assumed.set(true);
    }

    /// Record that the polyline side of a projected point decided the face
    /// of the open selection.
    pub(crate) fn note_polyline_side_assumed(&self) {
        self.polyline_side_assumed.set(true);
    }

    /// Drop the island assumptions of the open selection, whose profile took
    /// no sketch regions.
    pub(crate) fn discard_island_assumptions(&self) {
        self.island_absence_assumed.set(false);
        self.polyline_side_assumed.set(false);
    }

    /// Record that the open selection took regions from an end cap whose
    /// outline was compared partly by samples.
    pub(crate) fn note_cap_outline_assumed(&self) {
        self.cap_outline_assumed.set(true);
    }

    /// Record that the open selection took regions from an end cap with an
    /// edge read from its samples.
    pub(crate) fn note_cap_carrier_assumed(&self) {
        self.cap_carrier_assumed.set(true);
    }

    /// Record that the open selection stated the stored spatial profiles of a
    /// spatial Sketch frame that the Extrude transition did not certify.
    pub(crate) fn note_spatial_transition_assumed(&self) {
        self.spatial_transition_assumed.set(true);
    }

    /// One loss for each cap that made a closed selection skip a search.
    pub(crate) fn losses(&self) -> Vec<LossNote> {
        let mut losses = Vec::new();
        if let Some(limit) = self.join_envelope_limit.get() {
            losses.push(F3dLossCode::FeatureProfileJoinEnvelopeCapped.note(format!(
                "Join profile envelope searches exceeded MAX_JOIN_ENVELOPE_COMPARISONS ({limit}); their selections retain native identities.",
            )));
        }
        let arrangement = self.arrangement_skipped_selections.get();
        if arrangement != 0 {
            losses.push(F3dLossCode::FeatureProfileArrangementCapped.note(format!(
                "{arrangement} extrude profile selection(s) skipped the sketch arrangement search because the arrangement walks exceeded MAX_ARRANGEMENT_WALK_WORK ({MAX_ARRANGEMENT_WALK_WORK})."
            )));
        }
        let densification = self.densification_skipped_selections.get();
        if densification != 0 {
            losses.push(F3dLossCode::FeatureProfileDensificationCapped.note(format!(
                "{densification} extrude profile selection(s) skipped a certified profile test because a curve span needed more than MAX_SUBDIVISIONS ({MAX_SUBDIVISIONS}) tubes."
            )));
        }
        let crossing_skipped = self.crossing_loop_skipped_selections.get();
        if crossing_skipped != 0 {
            losses.push(F3dLossCode::FeatureProfileCrossingLoopCapped.note(format!(
                "{crossing_skipped} extrude profile selection(s) skipped the self-crossing loop split because more than MAX_CROSSING_LOOP_CANDIDATES ({MAX_CROSSING_LOOP_CANDIDATES}) atomic regions lie in one stored loop."
            )));
        }
        let crossing_assumed = self.crossing_loop_assumed_selections.get();
        if crossing_assumed != 0 {
            losses.push(F3dLossCode::FeatureProfileCrossingLoopAssumed.note(format!(
                "{crossing_assumed} extrude profile selection(s) split a self-crossing stored loop into atomic regions by curve-use counts; the stored curve order of the loop was not checked, and atomic faces that enclose an island were assumed not to be selected."
            )));
        }
        let flags = self.loop_flags_assumed_selections.get();
        if flags != 0 {
            losses.push(F3dLossCode::FeatureProfileLoopFlagsAssumed.note(format!(
                "{flags} extrude profile selection(s) joined stored loops to atomic faces by reading each entry's first operand as a traversal flag; that reading is assumed (DR-124), and the listed entry order was not checked."
            )));
        }
        let coincident = self.coincident_direction_assumed_selections.get();
        if coincident != 0 {
            losses.push(F3dLossCode::FeatureProfileCoincidentDirectionAssumed.note(format!(
                "{coincident} extrude profile selection(s) depended on the member flags of an edge of coincident curves: a selected ring has such an edge, or a ring with such an edge has the curves of a member list. The reading accepts such an edge when one distinct member that names one of its curves has that curve's traversal direction, and it checks no flag of the edge's other members; which curve's direction sets the flag is open (DR-124)."
            )));
        }
        let cut_assumed = self.cut_regions_assumed_selections.get();
        if cut_assumed != 0 {
            losses.push(F3dLossCode::FeatureProfileCutRegionsAssumed.note(format!(
                "{cut_assumed} extrude profile selection(s) took atomic regions bounded by the stored profile's curves from the faces the cut changed on planes parallel to the Sketch: a region is selected when one interior point lay on such a face before the cut and on none after it. The region boundaries were not compared with the face boundaries."
            )));
        }
        let beyond = self.cut_regions_beyond_profile_selections.get();
        if beyond != 0 {
            losses.push(F3dLossCode::FeatureProfileCutRegionsAssumed.note(format!(
                "{beyond} extrude profile selection(s) took the atomic regions a cut removed from the planes it changed, in place of a stored profile reading that covers other regions: a region is removed when one interior point lay on such a face before the cut and on none after it. The extrude is a Cut, and at least one taken region is bounded by curves outside the stored profile. A region over no face of those planes before or after the cut is left unselected, and the region boundaries were not compared with the face boundaries."
            )));
        }
        let piece_partition = self.piece_partition_assumed_selections.get();
        if piece_partition != 0 {
            losses.push(F3dLossCode::FeatureProfilePiecePartitionAssumed.note(format!(
                "{piece_partition} extrude profile selection(s) matched counted members to a face whose edges curves outside the member list split. The reading takes the participating curves of each member's piece words from its member list; whether the serialized tracking graph names other curves is open (DR-500)."
            )));
        }
        let later_curve = self.later_curve_boundary_assumed_selections.get();
        if later_curve != 0 {
            losses.push(F3dLossCode::FeatureProfileLaterCurveBoundaryAssumed.note(format!(
                "{later_curve} profile selection(s) took the one atomic face that every named curve bounds, although the face boundary also holds curves that the member list does not name and whose persistent identities are above every named identity. Whether the Sketch gained those curves after the selection was stored is open (DR-1076)."
            )));
        }
        let axis_side = self.revolve_axis_side_assumed_selections.get();
        if axis_side != 0 {
            losses.push(F3dLossCode::FeatureProfileRevolveAxisSideAssumed.note(format!(
                "{axis_side} Revolve profile selection(s) took the faces on one side of the Revolve axis. When both sides fit, the faces of each ring on the two sides are mirror images about the axis within the linear tolerance, and the Revolve turns fully, so both sides give one body; the choice of side is not stored (DR-1076)."
            )));
        }
        let coincident_circle = self.coincident_circle_piece_assumed_selections.get();
        if coincident_circle != 0 {
            losses.push(F3dLossCode::FeatureProfileCoincidentCirclePieceAssumed.note(format!(
                "{coincident_circle} extrude profile selection(s) read a member of a circle whose coincident twin has a member with the same words, where the piece count exceeds the nodes of the member-list partition by one. The reading adds a node at angle pi and takes a piece that this node does not bound; the cause and position of the extra piece are open (DR-500)."
            )));
        }
        let island_absence = self.island_absence_assumed_selections.get();
        if island_absence != 0 {
            losses.push(F3dLossCode::FeatureProfileIslandAbsenceAssumed.note(format!(
                "{island_absence} extrude profile selection(s) took a face that a curve outside the arrangement can lie in: a periodic NURBS whose box meets or holds a piece of the face boundary or lies in a face with islands, or another curve without a box. The region was taken without an island of that curve (DR-124)."
            )));
        }
        let polyline_side = self.polyline_side_assumed_selections.get();
        if polyline_side != 0 {
            losses.push(F3dLossCode::FeatureProfilePolylineSideAssumed.note(format!(
                "{polyline_side} extrude profile selection(s) took the side of a face polyline for a projected point within the linear tolerance of a certified NURBS tube of the face boundary. The boundary curve can lie on the other side of the point (DR-124)."
            )));
        }
        let cap_outline = self.cap_outline_assumed_selections.get();
        if cap_outline != 0 {
            losses.push(F3dLossCode::FeatureProfileCapOutlineAssumed.note(format!(
                "{cap_outline} extrude profile selection(s) were read from an end cap whose outline has a sketch curve that is not a line or circular arc. The boundary comparison is incomplete: only that curve's ends were checked on the cap boundary, and the cap edges it should cover were checked against its samples at their end and interior points."
            )));
        }
        let cap_carrier = self.cap_carrier_assumed_selections.get();
        if cap_carrier != 0 {
            losses.push(F3dLossCode::FeatureProfileCapCarrierAssumed.note(format!(
                "{cap_carrier} extrude profile selection(s) were read from an end cap with an edge whose carrier is not proven. The reading assumes, from the edge's end points and interior sample, that the edge is the straight line between its ends, or the circular arc through its ends and the sample."
            )));
        }
        let spatial_transition = self.spatial_transition_assumed_selections.get();
        if spatial_transition != 0 {
            losses.push(F3dLossCode::FeatureSpatialProfileTransitionAssumed.note(format!(
                "{spatial_transition} extrude profile selection(s) stated the spatial profiles that the stored selection of a spatial Sketch frame names, or the one profile of the Sketch. The Extrude transition did not certify the stored spatial selection: its far caps were not compared with the union of the profiles (DR-780)."
            )));
        }
        let hole_inferred = self.hole_boundary_inferred_selections.get();
        if hole_inferred != 0 {
            losses.push(F3dLossCode::FeatureProfileHoleBoundaryInferred.note(format!(
                "{hole_inferred} extrude profile selection(s) assume that the supported hole boundary of an inserted region identifies the selected profile."
            )));
        }
        let region_hole_inferred = self.region_hole_inferred_selections.get();
        if region_hole_inferred != 0 {
            losses.push(F3dLossCode::FeatureProfileRegionHoleInferred.note(format!(
                "{region_hole_inferred} extrude profile selection(s) assume that an inserted region's holes belong to the selected profile."
            )));
        }
        let crossing_capped = self.crossing_run_skipped_selections.get();
        if crossing_capped != 0 {
            losses.push(F3dLossCode::FeatureProfileCrossingRunsCapped.note(format!(
                "{crossing_capped} profile selection(s) skipped crossing-run member matching at MAX_CROSSING_RUN_MATCH_WORK ({MAX_CROSSING_RUN_MATCH_WORK})."
            )));
        }
        let crossing_runs = self.crossing_runs_assumed_selections.get();
        if crossing_runs != 0 {
            losses.push(F3dLossCode::FeatureProfileCrossingRunsAssumed.note(format!(
                "{crossing_runs} profile selection(s) count consecutive pieces of a curve across a pruned interior crossing as one member use. The reading assumes that this crossing preserves the stored member multiplicity."
            )));
        }
        let unresolved_groups = self.unresolved_profile_groups.get();
        if unresolved_groups != 0 {
            losses.push(F3dLossCode::FeatureExtrudeProfileGroupNative.note(format!(
                "{unresolved_groups} extrude profile group(s) remain native because their sketch-profile regions did not resolve to one selection."
            )));
        }
        let composed_groups = self.composed_profile_groups.get();
        if composed_groups != 0 {
            losses.push(F3dLossCode::FeatureExtrudeProfileGroupUnionAssumed.note(format!(
                "{composed_groups} extrude profile group(s) compose multiple same-sketch region operands as the union of their regions (DR-165)."
            )));
        }
        let body_circle_rings_assumed = self.body_circle_rings_assumed_selections.get();
        if body_circle_rings_assumed != 0 {
            losses.push(F3dLossCode::FeatureProfileBodyCircleRingsAssumed.note(format!(
                "{body_circle_rings_assumed} extrude profile selection(s) assume the smallest concentric sketch-circle ring set covering a cap bounded by a preceding body cylinder."
            )));
        }
        losses
    }
}

#[derive(Clone)]
struct SketchArrangementEdge {
    nodes: [usize; 2],
    boundary: crate::design::profiles::SketchProfileBoundaryUse,
    /// The index of the boundary curve in the entities the arrangement was
    /// built from.
    entity: usize,
    polyline: Vec<Point2>,
    /// Curves of coincident edges merged into this edge, each with its
    /// direction along the edge from its first node to its second.
    coincident: Vec<crate::design::sketches::SketchEntityUse>,
}

/// One stored fragment of a ring: consecutive edges of one curve that meet
/// at a synthetic circle split node are one fragment.
#[derive(Clone)]
struct ArrangementFragment {
    crossing_join: bool,
    /// The fragment's curve and traversal direction.
    curve: crate::design::sketches::SketchEntityUse,
    /// Curves of coincident edges merged into the fragment's edges, each
    /// with its traversal direction.
    coincident: Vec<crate::design::sketches::SketchEntityUse>,
    /// The fragment's parameter interval of `curve`, low end first. A
    /// circle interval is modulo a full turn. `None` when `curve` replaced
    /// an unnamed curve.
    range: Option<[f64; 2]>,
    /// The curve of each edge that meets the node where the walk enters
    /// the fragment, `curve` included, once per edge.
    joint_curves: Vec<cadmpeg_ir::design::ids::SketchEntityId>,
}

impl ArrangementFragment {
    /// The fragment without the curves in `removed`. It keeps its curve and
    /// traversal range when that curve stays; otherwise its first remaining
    /// coincident curve takes its place. `None` when no curve remains.
    fn without(&self, removed: &HashSet<cadmpeg_ir::design::ids::SketchEntityId>) -> Option<Self> {
        let mut kept = std::iter::once(&self.curve)
            .chain(&self.coincident)
            .filter(|use_| !removed.contains(&use_.entity))
            .cloned();
        let curve = kept.next()?;
        let range = self.range.filter(|_| curve == self.curve);
        Some(Self {
            crossing_join: self.crossing_join,
            curve,
            coincident: kept.collect(),
            range,
            joint_curves: self.joint_curves.clone(),
        })
    }

    /// Whether `member` names one of the fragment's curves with that curve's
    /// traversal direction.
    fn names(&self, member: &crate::design::sketches::SketchEntityUse) -> bool {
        std::iter::once(&self.curve)
            .chain(&self.coincident)
            .any(|curve| curve == member)
    }

    /// Whether `entity` is named by any curve on this fragment.
    fn names_entity(&self, entity: &cadmpeg_ir::design::ids::SketchEntityId) -> bool {
        std::iter::once(&self.curve)
            .chain(&self.coincident)
            .any(|curve| &curve.entity == entity)
    }

    /// The interval of `curve` that the walk covers along `first` and then
    /// along `second`, which continues it.
    fn joined_range(
        first: Option<[f64; 2]>,
        second: Option<[f64; 2]>,
        reversed: bool,
    ) -> Option<[f64; 2]> {
        let ([first_low, first_high], [second_low, second_high]) = (first?, second?);
        let span = (first_high - first_low) + (second_high - second_low);
        Some(if reversed {
            [first_high - span, first_high]
        } else {
            [first_low, first_low + span]
        })
    }
}

/// One closed boundary walk of an arrangement.
#[derive(Clone)]
struct ArrangementRing {
    boundary: Vec<crate::design::profiles::SketchProfileBoundaryUse>,
    /// Boundary fragments in walk order.
    fragments: Vec<ArrangementFragment>,
}

impl ArrangementRing {
    fn crossing_runs(&self, work: &ProfileGeometryWork) -> Option<Self> {
        if !self.fragments.iter().any(|fragment| fragment.crossing_join) {
            return None;
        }
        let charged = self
            .boundary
            .len()
            .checked_add(self.fragments.len())
            .is_some_and(|count| work.crossing_run_matches.charge_by(count));
        if !charged {
            work.crossing_run_skipped.set(true);
            return None;
        }
        let mut fragments = Vec::<ArrangementFragment>::new();
        for fragment in &self.fragments {
            match fragments.last_mut() {
                Some(previous)
                    if fragment.crossing_join && previous.curve.entity == fragment.curve.entity =>
                {
                    for other in &fragment.coincident {
                        if !merge_coincident(&mut previous.coincident, other.clone()) {
                            return None;
                        }
                    }
                }
                _ => {
                    let mut fragment = fragment.clone();
                    fragment.crossing_join = false;
                    fragments.push(fragment);
                }
            }
        }
        if self.fragments.first()?.crossing_join
            && fragments.len() > 1
            && fragments.first()?.curve.entity == fragments.last()?.curve.entity
        {
            let last = fragments.pop()?;
            for other in last.coincident {
                if !merge_coincident(&mut fragments[0].coincident, other) {
                    return None;
                }
            }
        }
        Some(Self {
            boundary: self.boundary.clone(),
            fragments,
        })
    }

    /// The fragment and coincident curves of the ring.
    fn curves(&self) -> impl Iterator<Item = &cadmpeg_ir::design::ids::SketchEntityId> {
        self.fragments.iter().flat_map(|fragment| {
            std::iter::once(&fragment.curve.entity)
                .chain(fragment.coincident.iter().map(|use_| &use_.entity))
        })
    }

    /// Whether `members` name the ring's fragment and coincident curves with
    /// their multiplicities.
    fn has_curves(&self, members: &[crate::design::sketches::SketchEntityUse]) -> bool {
        let mut curves = self.curves().collect::<Vec<_>>();
        if curves.len() != members.len() {
            return false;
        }
        curves.sort_unstable();
        let mut named = members.iter().map(|use_| &use_.entity).collect::<Vec<_>>();
        named.sort_unstable();
        curves == named
    }

    /// Whether `members` have the ring's curves, and each fragment has a
    /// distinct member that names one of its curves with that curve's
    /// traversal direction.
    fn matches_members(&self, members: &[crate::design::sketches::SketchEntityUse]) -> bool {
        if !self.has_curves(members) {
            return false;
        }
        let mut free = members.iter().collect::<Vec<_>>();
        let mut shared = Vec::new();
        for fragment in &self.fragments {
            if !fragment.coincident.is_empty() {
                shared.push(fragment);
                continue;
            }
            let Some(index) = free.iter().position(|member| **member == fragment.curve) else {
                return false;
            };
            free.swap_remove(index);
        }
        let mut owners = vec![None; free.len()];
        (0..shared.len()).all(|fragment| {
            let mut seen = vec![false; free.len()];
            assign_fragment(fragment, &shared, &free, &mut owners, &mut seen)
        })
    }

    /// Whether `members` match every non-coincident fragment 1-to-1 and every
    /// remaining coincident member/fragment mutually covers at least one counterpart,
    /// leaving interval coverage verification to `counted_incidence::ring_holds`.
    pub(super) fn matches_counted_coincident_members(
        &self,
        members: &[crate::design::sketches::SketchEntityUse],
    ) -> bool {
        let mut free = members.iter().collect::<Vec<_>>();
        let mut shared = Vec::new();
        for fragment in &self.fragments {
            if !fragment.coincident.is_empty() {
                shared.push(fragment);
                continue;
            }
            let Some(index) = free.iter().position(|member| **member == fragment.curve) else {
                return false;
            };
            free.swap_remove(index);
        }
        !shared.is_empty()
            && !free.is_empty()
            && shared
                .iter()
                .all(|fragment| free.iter().any(|member| fragment.names(member)))
            && free.iter().all(|member| {
                shared
                    .iter()
                    .any(|fragment| fragment.names_entity(&member.entity))
            })
    }

    /// The ring that remains when the curves in `later` are removed from every
    /// fragment. A fragment with no other curve leaves the ring. `None` when
    /// no fragment remains.
    fn without_later(
        &self,
        later: &HashSet<cadmpeg_ir::design::ids::SketchEntityId>,
    ) -> Option<std::borrow::Cow<'_, Self>> {
        if later.is_empty() || !self.curves().any(|entity| later.contains(entity)) {
            return Some(std::borrow::Cow::Borrowed(self));
        }
        let fragments: Vec<_> = self
            .fragments
            .iter()
            .filter_map(|fragment| fragment.without(later))
            .collect();
        (!fragments.is_empty()).then(|| {
            std::borrow::Cow::Owned(Self {
                boundary: self.boundary.clone(),
                fragments,
            })
        })
    }

    /// The ring without the `later` curves, then without the `unnamed`
    /// curves.
    fn without_unnamed_or_later(
        &self,
        unnamed: &HashSet<cadmpeg_ir::design::ids::SketchEntityId>,
        later: &HashSet<cadmpeg_ir::design::ids::SketchEntityId>,
    ) -> Option<std::borrow::Cow<'_, Self>> {
        match self.without_later(later)? {
            std::borrow::Cow::Borrowed(ring) => ring.without_unnamed(unnamed),
            std::borrow::Cow::Owned(ring) => ring
                .without_unnamed(unnamed)
                .map(|ring| std::borrow::Cow::Owned(ring.into_owned())),
        }
    }

    /// The ring that remains when the curves in `unnamed` are removed from
    /// every fragment. `None` when a fragment has no named curve.
    fn without_unnamed(
        &self,
        unnamed: &HashSet<cadmpeg_ir::design::ids::SketchEntityId>,
    ) -> Option<std::borrow::Cow<'_, Self>> {
        if unnamed.is_empty() || !self.curves().any(|entity| unnamed.contains(entity)) {
            return Some(std::borrow::Cow::Borrowed(self));
        }
        let fragments = self
            .fragments
            .iter()
            .map(|fragment| fragment.without(unnamed))
            .collect::<Option<Vec<_>>>()?;
        Some(std::borrow::Cow::Owned(Self {
            boundary: self.boundary.clone(),
            fragments,
        }))
    }

    /// The ring in which consecutive fragments with one curve and direction
    /// join where only curves outside the ring meet that curve. `None` when
    /// no fragments join.
    fn joined_at_foreign_nodes(&self) -> Option<Self> {
        let ring_curves = self.curves().collect::<HashSet<_>>();
        let joins = |previous: &ArrangementFragment, fragment: &ArrangementFragment| {
            let own = &fragment.curve.entity;
            previous.curve == fragment.curve
                && previous.coincident.is_empty()
                && fragment.coincident.is_empty()
                && fragment
                    .joint_curves
                    .iter()
                    .filter(|curve| *curve == own)
                    .count()
                    == 2
                && fragment
                    .joint_curves
                    .iter()
                    .all(|curve| curve == own || !ring_curves.contains(curve))
        };
        let mut fragments = Vec::<ArrangementFragment>::new();
        for fragment in &self.fragments {
            match fragments.last_mut() {
                Some(previous) if joins(previous, fragment) => {
                    previous.range = ArrangementFragment::joined_range(
                        previous.range,
                        fragment.range,
                        fragment.curve.reversed,
                    );
                }
                _ => fragments.push(fragment.clone()),
            }
        }
        let wraps = match (fragments.first(), fragments.last()) {
            (Some(first), Some(last)) if fragments.len() > 1 => joins(last, first),
            _ => false,
        };
        if wraps {
            if let Some(last) = fragments.pop() {
                let first = fragments.first_mut()?;
                first.range =
                    ArrangementFragment::joined_range(last.range, first.range, last.curve.reversed);
                first.joint_curves = last.joint_curves;
            }
        }
        (fragments.len() < self.fragments.len()).then(|| Self {
            boundary: self.boundary.clone(),
            fragments,
        })
    }

    /// The number of fragments with a coincident curve.
    pub(super) fn shared_fragments(&self) -> usize {
        self.fragments
            .iter()
            .filter(|fragment| !fragment.coincident.is_empty())
            .count()
    }
}

/// Whether `shared[fragment]` takes a member of `free` that no other fragment
/// of `shared` holds, moving earlier assignments in `owners` along an
/// augmenting path.
fn assign_fragment(
    fragment: usize,
    shared: &[&ArrangementFragment],
    free: &[&crate::design::sketches::SketchEntityUse],
    owners: &mut [Option<usize>],
    seen: &mut [bool],
) -> bool {
    for (index, member) in free.iter().enumerate() {
        if seen[index] || !shared[fragment].names(member) {
            continue;
        }
        seen[index] = true;
        let owner = owners[index];
        if owner.is_none_or(|owner| assign_fragment(owner, shared, free, owners, seen)) {
            owners[index] = Some(fragment);
            return true;
        }
    }
    false
}

impl SketchArrangementFace {
    /// Whether the face holds `point`, decided by the exact lines and arcs
    /// and the certified NURBS tubes of its boundary. `None` when a piece
    /// lies within `tolerance` of the point.
    fn holds(&self, point: Point2, tolerance: f64) -> Option<bool> {
        self.pieces
            .iter()
            .all(|piece| piece.clears_point_by(point, tolerance))
            .then(|| point_in_segment_loop(point, self.loop_segments()))
    }

    /// Whether the face holds the component of `members`, decided by the
    /// first member node that lies farther than `tolerance` from every
    /// boundary piece. `None` when no member node does.
    fn holds_component(&self, members: &[Point2], tolerance: f64) -> Option<bool> {
        members.iter().find_map(|node| self.holds(*node, tolerance))
    }

    /// The segments of the boundary pieces, each followed by a line to the
    /// start of the next piece, so that the loop closes where adjacent
    /// pieces evaluate a shared node differently.
    fn loop_segments(&self) -> impl Iterator<Item = ProfileBoundarySegment> + '_ {
        self.pieces
            .iter()
            .zip(self.pieces.iter().cycle().skip(1))
            .flat_map(|(piece, next)| {
                [
                    piece.segment(),
                    ProfileBoundarySegment::Line {
                        start: piece.end(),
                        end: next.start(),
                    },
                ]
            })
    }
}

/// How the non-construction curves outside the arrangement relate to a face.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ExcludedIsland {
    /// Each such curve lies outside the face.
    Absent,
    /// Such a curve can lie inside the face.
    Possible,
    /// Such a curve lies inside the face, which holds no island.
    Present,
}

struct SketchArrangementFace {
    ring: ArrangementRing,
    /// The index of the curve of each `ring.boundary` use in the entities
    /// the arrangement was built from.
    boundary_entities: Vec<usize>,
    polyline: Vec<Point2>,
    /// The outer walk of each arrangement component that lies inside the
    /// face and inside no smaller face. `None` when such a component has no
    /// unique outer walk, when the face belongs to a component that has no
    /// unique outer walk and lies inside another face, when no node of
    /// another component clears the face's boundary pieces, or when no face
    /// around a component inside the face is the innermost.
    holes: Option<Vec<ArrangementRing>>,
    excluded_island: ExcludedIsland,
    /// The certified pieces of the boundary curves in walk order.
    pieces: Vec<CertifiedPiece>,
    /// The lowest and highest corners of a box that holds the face's
    /// boundary curves: exact for lines and circular arcs, and the certified
    /// tube bounds for other curves.
    bounds: [Point2; 2],
}

pub(super) fn arrangement_region_containing_points(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    points: &[Point2],
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<Option<ArrangementRegion>, CodecError> {
    let Some(faces) = work
        .arrangement_faces(arrangement_key(sketch, entities, tolerance), || {
            sketch_arrangement_faces(sketch, entities, tolerance, work, ctx)
        })?
    else {
        return Ok(None);
    };
    let faces: &[SketchArrangementFace] = &faces;
    let point_in_bounds = |bounds: [Point2; 2], point: Point2| {
        point.u >= bounds[0].u - tolerance
            && point.u <= bounds[1].u + tolerance
            && point.v >= bounds[0].v - tolerance
            && point.v <= bounds[1].v + tolerance
    };
    let mut boundary = None;
    let mut boundary_count = 0;
    for face in faces {
        if !points
            .iter()
            .all(|point| point_in_bounds(face.bounds, *point))
        {
            continue;
        }
        let mut matches = true;
        for point in points {
            let mut on_boundary = false;
            for (use_, &entity) in face.ring.boundary.iter().zip(&face.boundary_entities) {
                if point_on_profile_boundary_use(*point, use_, &entities[entity], tolerance) {
                    on_boundary = true;
                    break;
                }
            }
            if !on_boundary {
                matches = false;
                break;
            }
        }
        if matches {
            boundary_count += 1;
            boundary = Some(face);
            if boundary_count == 2 {
                break;
            }
        }
    }
    if boundary_count == 1 {
        return Ok(arrangement_face_region(geometric!(boundary)));
    }
    let mut interior = None;
    let mut interior_count = 0;
    let mut assumed = false;
    for face in faces {
        if !points
            .iter()
            .all(|point| point_in_bounds(face.bounds, *point))
        {
            continue;
        }
        let mut excluded = false;
        let mut assumed_out = false;
        let mut assumed_in = false;
        for point in points {
            let mut on_boundary = false;
            for (use_, &entity) in face.ring.boundary.iter().zip(&face.boundary_entities) {
                if point_on_profile_boundary_use(*point, use_, &entities[entity], tolerance) {
                    on_boundary = true;
                    break;
                }
            }
            if on_boundary {
                excluded = true;
                break;
            }
            match face.holds(*point, tolerance) {
                Some(false) => {
                    excluded = true;
                    break;
                }
                Some(true) => {}
                None if point_in_polygon(*point, &face.polyline) => assumed_in = true,
                None => assumed_out = true,
            }
        }
        if excluded {
            continue;
        }
        if assumed_out {
            assumed = true;
            continue;
        }
        assumed |= assumed_in;
        interior_count += 1;
        interior = Some(face);
        if interior_count == 2 {
            break;
        }
    }
    if interior_count != 1 {
        return Ok(None);
    }
    Ok(
        arrangement_face_region(geometric!(interior)).map(|mut found| {
            found.polyline_side_assumed |= assumed;
            found
        }),
    )
}

/// A box that holds the whole of `entity`, or `None` when the curve has no
/// bounded box this reading knows, such as a reference line.
fn arrangement_focus_bounds(entity: &crate::design::sketches::SketchEntity) -> Option<[Point2; 2]> {
    match &entity.geometry {
        SketchGeometry::Curve(PlanarCurve::Point(position)) => {
            let point = position.get();
            Some([point, point])
        }
        SketchGeometry::Curve(PlanarCurve::Line { start, end }) => {
            polyline_bounds(&[start.get(), end.get()])
        }
        SketchGeometry::Curve(
            PlanarCurve::Circle { center, radius } | PlanarCurve::Arc { center, radius, .. },
        ) => {
            let (center, radius) = (center.get(), radius.get());
            Some([
                Point2::new(center.u - radius, center.v - radius),
                Point2::new(center.u + radius, center.v + radius),
            ])
        }
        geometry => match EllipseArc::of(geometry) {
            Some(ellipse) => Some(ellipse.bounds()),
            None => outside_curve_bounds(entity),
        },
    }
}

/// Whether the box `outer` holds the box `inner` within `tolerance`.
fn box_holds(outer: [Point2; 2], inner: [Point2; 2], tolerance: f64) -> bool {
    outer[0].u <= inner[0].u + tolerance
        && outer[0].v <= inner[0].v + tolerance
        && outer[1].u + tolerance >= inner[1].u
        && outer[1].v + tolerance >= inner[1].v
}

/// The sketch and entities restricted to the units that can change the faces
/// of the `focus` curves. A unit is a profile loop or a curve in no loop. The
/// box that holds the focus units grows over every unit whose box meets it
/// within `tolerance`: such a unit can cross a focus face or lie inside it.
/// A unit whose box misses that box does neither. A loop whose box holds that
/// box can hold the focus faces as islands and stays. Every other unit drops,
/// so the kept faces are the faces of the whole arrangement, up to the faces
/// that drop units would split or fill. Text stays. `None` when a curve has
/// no box, no focus curve is in the sketch, or every unit stays.
fn arrangement_focus(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    focus: &HashSet<cadmpeg_ir::design::ids::SketchEntityId>,
    tolerance: f64,
) -> Option<(
    crate::design::sketches::Sketch,
    Vec<crate::design::sketches::SketchEntity>,
)> {
    use cadmpeg_ir::design::ids::SketchEntityId;

    let members = entities
        .iter()
        .filter(|entity| entity.sketch == sketch.id && !entity.construction)
        .filter(|entity| !matches!(&entity.geometry, SketchGeometry::Text(_)))
        .collect::<Vec<_>>();
    let mut curve_box = HashMap::<&SketchEntityId, [Point2; 2]>::new();
    for entity in &members {
        curve_box.insert(entity.id(), arrangement_focus_bounds(entity)?);
    }
    let merge = |left: [Point2; 2], right: [Point2; 2]| {
        [
            Point2::new(left[0].u.min(right[0].u), left[0].v.min(right[0].v)),
            Point2::new(left[1].u.max(right[1].u), left[1].v.max(right[1].v)),
        ]
    };
    // Units: the profile loops, then the curves in no loop.
    let mut units = Vec::<(Vec<&SketchEntityId>, [Point2; 2], bool)>::new();
    let mut in_loop = HashSet::new();
    for profile in &sketch.profiles {
        let mut ids = Vec::new();
        let mut hull = None;
        for use_ in profile {
            let (id, bounds) = curve_box.get_key_value(&use_.entity)?;
            in_loop.insert(*id);
            ids.push(*id);
            hull = Some(hull.map_or(*bounds, |hull| merge(hull, *bounds)));
        }
        units.push((ids, hull?, true));
    }
    for entity in &members {
        if !in_loop.contains(entity.id()) {
            units.push((vec![entity.id()], curve_box[entity.id()], false));
        }
    }
    let mut kept = units
        .iter()
        .map(|(ids, _, _)| ids.iter().any(|id| focus.contains(*id)))
        .collect::<Vec<_>>();
    if !kept.iter().any(|keep| *keep) {
        return None;
    }
    let hull_of = |kept: &[bool]| {
        units
            .iter()
            .zip(kept)
            .filter(|(_, keep)| **keep)
            .map(|(unit, _)| unit.1)
            .reduce(merge)
    };
    loop {
        let hull = hull_of(&kept)?;
        let mut grew = false;
        for (index, unit) in units.iter().enumerate() {
            let container = unit.2 && box_holds(unit.1, hull, tolerance);
            if !kept[index] && !container && bounds_meet(unit.1, hull, tolerance) {
                kept[index] = true;
                grew = true;
            }
        }
        if !grew {
            break;
        }
    }
    let hull = hull_of(&kept)?;
    for (index, unit) in units.iter().enumerate() {
        if unit.2 && box_holds(unit.1, hull, tolerance) {
            kept[index] = true;
        }
    }
    if kept.iter().all(|keep| *keep) {
        return None;
    }
    let keep_ids = units
        .iter()
        .zip(&kept)
        .filter(|(_, keep)| **keep)
        .flat_map(|(unit, _)| unit.0.iter().map(|id| (*id).clone()))
        .collect::<HashSet<_>>();
    let filtered = entities
        .iter()
        .filter(|entity| {
            entity.sketch != sketch.id
                || entity.construction
                || keep_ids.contains(entity.id())
                || matches!(&entity.geometry, SketchGeometry::Text(_))
        })
        .cloned()
        .collect::<Vec<_>>();
    let loops = sketch
        .profiles
        .iter()
        .filter(|profile| profile.iter().all(|use_| keep_ids.contains(&use_.entity)))
        .cloned()
        .collect::<Vec<_>>();
    let mut restricted = sketch.clone();
    restricted.profiles = loops;
    Some((restricted, filtered))
}

pub(super) fn arrangement_region_matching_curve_program(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    program: &[cadmpeg_ir::design::ids::SketchEntityId],
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<Option<ArrangementRegion>, CodecError> {
    if program.is_empty() {
        return Ok(None);
    }
    let focus = program.iter().cloned().collect::<HashSet<_>>();
    let focused = arrangement_focus(sketch, entities, &focus, tolerance);
    let (sketch, entities) = match &focused {
        Some((sketch, entities)) => (sketch, entities.as_slice()),
        None => (sketch, entities),
    };
    let faces = geometric!(curve_arrangement_faces(
        sketch, entities, tolerance, work, ctx, false
    )?);
    let mut selected = None;
    for face in &faces {
        let mut boundary = Vec::new();
        for use_ in &face.ring.boundary {
            if boundary.last().copied() != Some(&use_.entity) {
                boundary.push(&use_.entity);
            }
        }
        if boundary.len() > 1 && boundary.first() == boundary.last() {
            boundary.pop();
        }
        if boundary.len() != program.len() {
            continue;
        }
        let count = program.len();
        let charged = count
            .checked_mul(count)
            .and_then(|count| count.checked_mul(2))
            .is_some_and(|count| work.arrangement.charge_by(count));
        if !charged {
            work.arrangement_skipped.set(true);
            return Ok(None);
        }
        let matches = (0..count).any(|start| {
            (0..count).all(|index| *boundary[(start + index) % count] == program[index])
                || (0..count)
                    .all(|index| *boundary[(start + count - index) % count] == program[index])
        });
        if !matches {
            continue;
        }
        if selected.is_some() {
            return Ok(None);
        }
        selected = Some(face);
    }
    Ok(selected.and_then(arrangement_face_region))
}

/// The regions that counted member rings select in the arrangement of the
/// non-construction lines, circles, circular arcs, ellipses, and
/// nonperiodic NURBS of `sketch`. Each ring names its curves and whether the
/// boundary traverses each against the curve's direction. A ring that
/// matches the outer ring of a face selects that face, and a ring that
/// matches the outer walk of an island of a selected face is a hole ring of
/// that face's region. `None` when the rings are empty, the arrangement is
/// undefined, a ring matches no walk or several walks, two rings match one
/// face or one hole ring, a hole ring belongs to a face that no ring
/// selects, a selected face has an island that no ring names or `None`
/// holes, a curve outside the arrangement lies inside a selected face, a
/// region does not form, or the work budget runs out, which also marks
/// `arrangement_skipped`.
pub(super) fn arrangement_regions_matching_member_rings(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    rings: &[Vec<crate::design::sketches::SketchEntityUse>],
    unnamed: &HashSet<cadmpeg_ir::design::ids::SketchEntityId>,
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<Option<MemberRingRegions>, CodecError> {
    member_ring_regions(
        sketch,
        entities,
        MemberRings {
            uses: rings,
            counted: None,
            every_ring_counted: false,
            later: &HashSet::new(),
        },
        unnamed,
        tolerance,
        work,
        ctx,
    )
}

/// The regions that counted member rings select, as
/// [`arrangement_regions_matching_member_rings`] states, where each member
/// also carries its piece ordinal and piece count. A face ring also matches
/// when its consecutive fragments of one curve, joined where only curves
/// outside the ring meet that curve, match the ring and every member names
/// its piece of the ring's own partition.
pub(super) fn arrangement_regions_matching_counted_rings(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    rings: &CountedMemberRings,
    (unnamed, later): (
        &HashSet<cadmpeg_ir::design::ids::SketchEntityId>,
        &HashSet<cadmpeg_ir::design::ids::SketchEntityId>,
    ),
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<Option<MemberRingRegions>, CodecError> {
    let uses = rings
        .iter()
        .map(|ring| {
            ring.iter()
                .map(|(use_, _)| use_.clone())
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    member_ring_regions(
        sketch,
        entities,
        MemberRings {
            uses: &uses,
            counted: Some(rings),
            every_ring_counted: false,
            later,
        },
        unnamed,
        tolerance,
        work,
        ctx,
    )
}

/// The regions that counted member rings select in the arrangement of `own`,
/// the curves of the rings themselves. Every member names its piece of the
/// partition of its ring.
pub(super) fn arrangement_regions_of_own_rings(
    sketch: &crate::design::sketches::Sketch,
    own: &[crate::design::sketches::SketchEntity],
    rings: &CountedMemberRings,
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<Option<MemberRingRegions>, CodecError> {
    let uses = rings
        .iter()
        .map(|ring| ring.iter().map(|(use_, _)| use_.clone()).collect())
        .collect::<Vec<Vec<_>>>();
    let none = HashSet::new();
    member_ring_regions(
        sketch,
        own,
        MemberRings {
            uses: &uses,
            counted: Some(rings),
            every_ring_counted: true,
            later: &none,
        },
        &none,
        tolerance,
        work,
        ctx,
    )
}

/// Whether two or more non-construction sketch entities lie on the same
/// geometric line or circle within `tolerance`.
pub(super) fn entities_share_carrier(
    entities: &[&crate::design::sketches::SketchEntity],
    tolerance: f64,
) -> bool {
    let Some((first, rest)) = entities.split_first() else {
        return false;
    };
    if rest.is_empty() || first.construction || rest.iter().any(|entity| entity.construction) {
        return false;
    }
    match &first.geometry {
        SketchGeometry::Curve(PlanarCurve::Line { start, end }) => {
            let first_seg = ProfileBoundarySegment::Line {
                start: start.get(),
                end: end.get(),
            };
            if point_distance(start.get(), end.get()) <= tolerance {
                return false;
            }
            rest.iter().all(|other| {
                matches!(
                    &other.geometry,
                    SketchGeometry::Curve(PlanarCurve::Line { start, end })
                        if point_distance(start.get(), end.get()) > tolerance
                            && collinear_line_segments(
                                &first_seg,
                                &ProfileBoundarySegment::Line {
                                    start: start.get(),
                                    end: end.get(),
                                },
                                tolerance,
                            )
                            .is_some()
                )
            })
        }
        SketchGeometry::Curve(
            PlanarCurve::Arc { center, radius, .. } | PlanarCurve::Circle { center, radius },
        ) => rest.iter().all(|other| {
            matches!(
                &other.geometry,
                SketchGeometry::Curve(
                    PlanarCurve::Arc {
                        center: c2,
                        radius: r2,
                        ..
                    } | PlanarCurve::Circle {
                        center: c2,
                        radius: r2,
                    }
                ) if point_distance(center.get(), c2.get()) <= tolerance
                    && (radius.get() - r2.get()).abs() <= tolerance
            )
        }),
        _ => false,
    }
}

/// One member ring where curves split from a single primary identity are
/// represented as their shared geometric carrier set.
pub(super) struct SplitMemberRing {
    pub(super) concrete: Vec<cadmpeg_ir::design::ids::SketchEntityId>,
    pub(super) split_carriers: Vec<Vec<cadmpeg_ir::design::ids::SketchEntityId>>,
}

fn ring_matches_split_spec(ring: &ArrangementRing, spec: &SplitMemberRing) -> bool {
    if ring.fragments.iter().any(|fragment| fragment.crossing_join) {
        return false;
    }
    let ring_entities: Vec<&cadmpeg_ir::design::ids::SketchEntityId> = ring.curves().collect();
    let split_set: HashSet<&cadmpeg_ir::design::ids::SketchEntityId> =
        spec.split_carriers.iter().flatten().collect();
    if !spec.concrete.iter().all(|id| {
        if split_set.contains(id) {
            ring_entities.contains(&id)
        } else {
            ring_entities
                .iter()
                .filter(|candidate| **candidate == id)
                .count()
                == spec
                    .concrete
                    .iter()
                    .filter(|candidate| *candidate == id)
                    .count()
        }
    }) {
        return false;
    }
    if !spec
        .split_carriers
        .iter()
        .all(|group| group.iter().any(|id| ring_entities.contains(&id)))
    {
        return false;
    }
    ring_entities
        .iter()
        .all(|id| spec.concrete.contains(id) || split_set.contains(id))
}

/// Resolve member rings where at least one curve primary identity was split
/// into same-carrier sub-curves in the current sketch.
pub(super) fn arrangement_regions_matching_split_rings(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    split_rings: &[SplitMemberRing],
    unnamed: &HashSet<cadmpeg_ir::design::ids::SketchEntityId>,
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<crate::design::profiles::SketchProfileRegion>>, CodecError> {
    if split_rings.is_empty() {
        return Ok(None);
    }
    let focus = split_rings
        .iter()
        .flat_map(|spec| {
            spec.concrete
                .iter()
                .chain(spec.split_carriers.iter().flatten())
                .cloned()
        })
        .chain(unnamed.iter().cloned())
        .collect::<HashSet<_>>();
    let focused = arrangement_focus(sketch, entities, &focus, tolerance);
    let (sketch, entities) = match &focused {
        Some((sketch, entities)) => (sketch, entities.as_slice()),
        None => (sketch, entities),
    };
    let Some(faces) = curve_arrangement_faces_with_mode(
        sketch,
        entities,
        tolerance,
        work,
        ctx,
        ArrangementMode::CrossingRuns,
    )?
    else {
        return Ok(None);
    };
    let mut outers = Vec::new();
    let mut holes = Vec::new();
    for spec in split_rings {
        let mut matched: Vec<(usize, Option<usize>)> = Vec::new();
        for (face_index, face) in faces.iter().enumerate() {
            if ring_matches_split_spec(&face.ring, spec) {
                matched.push((face_index, None));
            }
            if let Some(islands) = &face.holes {
                for (hole_index, hole_ring) in islands.iter().enumerate() {
                    if ring_matches_split_spec(hole_ring, spec) {
                        matched.push((face_index, Some(hole_index)));
                    }
                }
            }
        }
        let [(face, hole)] = matched.as_slice() else {
            return Ok(None);
        };
        match hole {
            None if !outers.contains(face) => outers.push(*face),
            Some(hole_idx) if !holes.contains(&(*face, *hole_idx)) => {
                holes.push((*face, *hole_idx));
            }
            _ => return Ok(None),
        }
    }
    if holes.iter().any(|(face, _)| !outers.contains(face)) {
        return Ok(None);
    }
    let mut regions = Vec::new();
    for face_index in outers {
        let face = &faces[face_index];
        if face.excluded_island != ExcludedIsland::Absent {
            return Ok(None);
        }
        let Some(islands) = face.holes.as_ref() else {
            return Ok(None);
        };
        let named = holes
            .iter()
            .filter(|(face, _)| *face == face_index)
            .map(|(_, hole)| islands[*hole].boundary.clone())
            .collect::<Vec<_>>();
        if named.len() != islands.len() {
            return Ok(None);
        }
        let Ok(region) = crate::design::profiles::SketchProfileRegion::trimmed(
            face.ring.boundary.clone(),
            named,
        ) else {
            return Ok(None);
        };
        regions.push(region);
    }
    Ok(Some(regions))
}

/// Resolve named boundaries only when unnamed curves split their faces and
/// the full arrangement has no walk on the same boundary curves.
pub(super) fn arrangement_regions_matching_counted_named_rings(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    rings: &CountedMemberRings,
    unnamed: &HashSet<cadmpeg_ir::design::ids::SketchEntityId>,
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<Option<MemberRingRegions>, CodecError> {
    if rings.is_empty() || rings.iter().any(Vec::is_empty) {
        return Ok(None);
    }
    if rings
        .iter()
        .flatten()
        .any(|(_, words)| words.iter().any(|word| *word == 0 || *word > 2))
    {
        return Ok(None);
    }
    let named = rings
        .iter()
        .flatten()
        .map(|(use_, _)| use_.entity.clone())
        .collect::<HashSet<_>>();
    let omitted = entities
        .iter()
        .filter(|entity| {
            entity.sketch == sketch.id
                && !entity.construction
                && unnamed.contains(entity.id())
                && !named.contains(entity.id())
                && entity.geometry.curve().is_some()
                && !matches!(
                    entity.geometry,
                    SketchGeometry::Curve(PlanarCurve::Point(_))
                )
        })
        .map(|entity| entity.id().clone())
        .collect::<HashSet<_>>();
    if omitted.is_empty() {
        return Ok(None);
    }
    let kept = entities
        .iter()
        .filter(|entity| !omitted.contains(entity.id()))
        .cloned()
        .collect::<Vec<_>>();
    let named_faces = geometric!(curve_arrangement_faces_with_mode(
        sketch,
        &kept,
        tolerance,
        work,
        ctx,
        ArrangementMode::CrossingRuns
    )?);
    let key = (sketch.clone(), entities.to_vec(), tolerance.to_bits());
    let cached = work
        .member_faces
        .borrow()
        .as_ref()
        .filter(|(stored, _)| stored == &key)
        .map(|(_, faces)| faces.clone());
    let full_faces = match cached {
        Some(faces) => faces,
        None => Arc::new(geometric!(curve_arrangement_faces_with_mode(
            sketch,
            entities,
            tolerance,
            work,
            ctx,
            ArrangementMode::CrossingRuns
        )?)),
    };
    for ring in rings {
        let ids = ring
            .iter()
            .map(|(use_, _)| &use_.entity)
            .collect::<HashSet<_>>();
        if full_faces.iter().any(|face| {
            std::iter::once(&face.ring)
                .chain(face.holes.iter().flatten())
                .any(|walk| walk.curves().collect::<HashSet<_>>() == ids)
        }) {
            return Ok(None);
        }
        let members = ring
            .iter()
            .map(|(use_, words)| (use_.entity.clone(), *words))
            .collect::<Vec<_>>();
        let mut valid = false;
        for walk in named_faces
            .iter()
            .flat_map(|face| std::iter::once(&face.ring).chain(face.holes.iter().flatten()))
        {
            if walk.curves().collect::<HashSet<_>>() == ids
                && member_loop_union::first_region_pieces_lie_on_boundary(
                    &kept,
                    &members,
                    &walk.boundary,
                    tolerance,
                    work,
                    ctx,
                )?
            {
                let Some(face) = named_faces
                    .iter()
                    .find(|face| face.ring.curves().collect::<HashSet<_>>() == ids)
                else {
                    return Ok(None);
                };
                let mut inside = 0;
                for atomic in full_faces.iter() {
                    let Some(contained) =
                        member_loop_union::interior_side(atomic, face, tolerance, work)
                    else {
                        return Ok(None);
                    };
                    if contained {
                        inside += 1;
                    }
                }
                if inside <= 1 {
                    return Ok(None);
                }
                valid = true;
            }
        }
        if !valid {
            return Ok(None);
        }
    }
    let uses = rings
        .iter()
        .map(|ring| ring.iter().map(|(use_, _)| use_.clone()).collect())
        .collect::<Vec<_>>();
    let selected = match_member_rings(
        &named_faces,
        MemberRings {
            uses: &uses,
            counted: Some(rings),
            every_ring_counted: false,
            later: &HashSet::new(),
        },
        &HashSet::new(),
        &kept,
        (tolerance, false),
        work,
        ctx,
    )?;
    Ok(selected.map(|mut selected| {
        selected.unnamed_split_ignored = true;
        selected.assumptions.island_absence |= full_faces.iter().any(|face| {
            face.excluded_island == ExcludedIsland::Possible
                || face.holes.as_ref().is_none_or(|holes| !holes.is_empty())
        });
        selected
    }))
}

fn member_ring_regions(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    MemberRings {
        uses: rings,
        counted,
        every_ring_counted,
        later,
    }: MemberRings<'_>,
    unnamed: &HashSet<cadmpeg_ir::design::ids::SketchEntityId>,
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<Option<MemberRingRegions>, CodecError> {
    if rings.is_empty() {
        return Ok(None);
    }
    let focus = rings
        .iter()
        .flatten()
        .map(|use_| use_.entity.clone())
        .chain(unnamed.iter().cloned())
        .chain(later.iter().cloned())
        .collect::<HashSet<_>>();
    let focused = arrangement_focus(sketch, entities, &focus, tolerance);
    let (sketch, entities) = match &focused {
        Some((sketch, entities)) => (sketch, entities.as_slice()),
        None => (sketch, entities),
    };
    let Some(faces) = curve_arrangement_faces_with_mode(
        sketch,
        entities,
        tolerance,
        work,
        ctx,
        ArrangementMode::CrossingRuns,
    )?
    else {
        return Ok(None);
    };
    let faces = Arc::new(faces);
    *work.member_faces.borrow_mut() = Some((
        (sketch.clone(), entities.to_vec(), tolerance.to_bits()),
        faces.clone(),
    ));
    let rings = MemberRings {
        uses: rings,
        counted,
        every_ring_counted,
        later,
    };
    if let Some(selected) = match_member_rings(
        &faces,
        rings,
        unnamed,
        entities,
        (tolerance, false),
        work,
        ctx,
    )? {
        return Ok(Some(selected));
    }
    if work.arrangement.exhausted()
        || !faces.iter().any(|face| {
            std::iter::once(&face.ring)
                .chain(face.holes.iter().flatten())
                .any(|ring| ring.fragments.iter().any(|fragment| fragment.crossing_join))
        })
    {
        return Ok(None);
    }
    match_member_rings(
        &faces,
        rings,
        unnamed,
        entities,
        (tolerance, true),
        work,
        ctx,
    )
}

struct MemberRingCandidate<'a> {
    face: usize,
    hole: Option<usize>,
    ring: std::borrow::Cow<'a, ArrangementRing>,
    curves: usize,
    joined: bool,
}

fn member_ring_candidates<'a>(
    faces: &'a [SketchArrangementFace],
    unnamed: &HashSet<cadmpeg_ir::design::ids::SketchEntityId>,
    later: &HashSet<cadmpeg_ir::design::ids::SketchEntityId>,
    work: &ProfileGeometryWork,
    crossing: bool,
    counted: bool,
) -> Option<Vec<MemberRingCandidate<'a>>> {
    let mut candidates = Vec::new();
    for (index, face) in faces.iter().enumerate() {
        for (hole, ring) in std::iter::once((None, &face.ring)).chain(
            face.holes
                .iter()
                .flatten()
                .enumerate()
                .map(|(hole, ring)| (Some(hole), ring)),
        ) {
            let ring = if crossing {
                let Some(base) = ring.without_later(later) else {
                    continue;
                };
                if !base.fragments.iter().any(|fragment| fragment.crossing_join) {
                    continue;
                }
                let alternative = base.crossing_runs(work)?;
                let Some(filtered) = alternative.without_unnamed(unnamed) else {
                    continue;
                };
                std::borrow::Cow::Owned(filtered.into_owned())
            } else {
                let Some(filtered) = ring.without_unnamed_or_later(unnamed, later) else {
                    continue;
                };
                filtered
            };
            let joined = if counted && !crossing {
                ring.joined_at_foreign_nodes()
            } else {
                None
            };
            candidates.push(MemberRingCandidate {
                face: index,
                hole,
                curves: ring.curves().count(),
                ring,
                joined: false,
            });
            if let Some(joined) = joined {
                candidates.push(MemberRingCandidate {
                    face: index,
                    hole,
                    curves: joined.curves().count(),
                    ring: std::borrow::Cow::Owned(joined),
                    joined: true,
                });
            }
        }
    }
    Some(candidates)
}

fn match_member_rings(
    faces: &[SketchArrangementFace],
    MemberRings {
        uses: rings,
        counted,
        every_ring_counted,
        later,
    }: MemberRings<'_>,
    unnamed: &HashSet<cadmpeg_ir::design::ids::SketchEntityId>,
    entities: &[crate::design::sketches::SketchEntity],
    (tolerance, fallback): (f64, bool),
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<Option<MemberRingRegions>, CodecError> {
    if fallback {
        let count = faces
            .iter()
            .flat_map(|face| std::iter::once(&face.ring).chain(face.holes.iter().flatten()))
            .try_fold(0usize, |count, ring| {
                count
                    .checked_add(ring.boundary.len())?
                    .checked_add(ring.fragments.len())
            });
        if !count.is_some_and(|count| work.crossing_run_matches.charge_by(count)) {
            work.crossing_run_skipped.set(true);
            return Ok(None);
        }
    }
    let candidates = geometric!(member_ring_candidates(
        faces,
        unnamed,
        later,
        work,
        false,
        counted.is_some()
    ));
    let mut alternatives = None;
    let mut outers = Vec::new();
    let mut holes = Vec::new();
    let mut joined_rings = 0usize;
    let mut crossing_runs = false;
    let mut coincident = false;
    let mut coincident_circle_piece = false;
    let mut identity_unique = true;
    for (ring_index, members) in rings.iter().enumerate() {
        let mut found = None;
        for crossing in [false, true] {
            if crossing && !fallback {
                break;
            }
            let source: &[MemberRingCandidate<'_>] = if crossing {
                geometric!(alternatives
                    .get_or_insert_with(|| member_ring_candidates(
                        faces, unnamed, later, work, true, false
                    ))
                    .as_deref())
            } else {
                &candidates
            };
            let mut identity_matches = 0usize;
            for MemberRingCandidate {
                face: index,
                hole,
                ring,
                curves,
                joined,
            } in source
            {
                if !(counted.is_some() && ring.shared_fragments() != 0) && *curves != members.len()
                {
                    continue;
                }
                let charged = members
                    .len()
                    .checked_mul(members.len())
                    .and_then(|count| count.checked_mul(ring.shared_fragments().checked_add(2)?))
                    .is_some_and(|count| {
                        if fallback {
                            work.crossing_run_matches.charge_by(count)
                        } else {
                            work.arrangement.charge_by(count)
                        }
                    });
                if !charged {
                    if fallback {
                        work.crossing_run_skipped.set(true);
                    } else {
                        work.arrangement_skipped.set(true);
                    }
                    return Ok(None);
                }
                let counted_coincident =
                    counted.is_some() && ring.shared_fragments() != 0 && !crossing;
                let has_curves = if counted_coincident {
                    ring.matches_counted_coincident_members(members)
                } else {
                    ring.has_curves(members)
                };
                identity_matches += usize::from(has_curves);
                coincident |= ring.shared_fragments() != 0 && has_curves;
                let ring_matched = if counted_coincident {
                    has_curves
                } else {
                    ring.matches_members(members)
                };
                if !ring_matched {
                    continue;
                }
                if *joined
                    || every_ring_counted
                    || (counted.is_some() && ring.shared_fragments() != 0)
                {
                    let program = geometric!(counted.and_then(|counted| counted.get(ring_index)));
                    let mut holds = counted_incidence::ring_holds(
                        ring, program, entities, tolerance, work, ctx,
                    )?;
                    let mut used_twin_pi = false;
                    if !holds && counted_coincident {
                        holds = counted_incidence::ring_holds_without_circle_seams(
                            ring, program, entities, tolerance, work, ctx,
                        )?;
                        if !holds {
                            let named = program
                                .iter()
                                .map(|(use_, _)| &use_.entity)
                                .collect::<HashSet<_>>();
                            let selected = entities
                                .iter()
                                .filter(|entity| named.contains(entity.id()))
                                .cloned()
                                .collect::<Vec<_>>();
                            if member_loop_union::validate_twin_circle_coincident(
                                ring, &selected, program, tolerance, work, ctx,
                            )? {
                                holds = true;
                                used_twin_pi = true;
                            }
                        }
                    }
                    if !holds {
                        continue;
                    }
                    coincident_circle_piece |= used_twin_pi;
                }
                if found.is_some() {
                    return Ok(None);
                }
                found = Some((*index, *hole, *joined));
            }
            if found.is_some() {
                identity_unique &= identity_matches == 1;
                crossing_runs |= crossing;
                break;
            }
        }
        let (face, hole, joined) = geometric!(found);
        joined_rings += usize::from(joined);
        match hole {
            None if !outers.contains(&face) => outers.push(face),
            Some(hole) if !holes.contains(&(face, hole)) => holes.push((face, hole)),
            _ => return Ok(None),
        }
    }
    if holes.iter().any(|(face, _)| !outers.contains(face)) {
        return Ok(None);
    }
    let mut regions = Vec::new();
    let mut island_absence = false;
    for face_index in outers {
        let face = &faces[face_index];
        match face.excluded_island {
            ExcludedIsland::Present => return Ok(None),
            ExcludedIsland::Possible => island_absence = true,
            ExcludedIsland::Absent => {}
        }
        let islands = geometric!(face.holes.as_ref());
        let named = holes
            .iter()
            .filter(|(face, _)| *face == face_index)
            .map(|(_, hole)| islands[*hole].boundary.clone())
            .collect::<Vec<_>>();
        if named.len() != islands.len() {
            return Ok(None);
        }
        regions.push(geometric!(
            crate::design::profiles::SketchProfileRegion::trimmed(
                face.ring.boundary.clone(),
                named
            )
            .ok()
        ));
    }
    Ok(Some(MemberRingRegions {
        multiplicity: if crossing_runs {
            MemberRingMultiplicity::CrossingRuns
        } else {
            MemberRingMultiplicity::Fragments
        },
        unnamed_split_ignored: false,
        identity_unique,
        regions,
        assumptions: MemberRingAssumptions {
            coincident,
            island_absence,
            coincident_circle_piece,
        },
        joined_rings,
    }))
}

/// Member rings, each member with its piece ordinal and piece count.
type CountedMemberRings = [Vec<(crate::design::sketches::SketchEntityUse, [u32; 2])>];

/// The members of each ring, and for counted rings the same members with
/// their piece ordinals and piece counts.
#[derive(Clone, Copy)]
struct MemberRings<'a> {
    uses: &'a [Vec<crate::design::sketches::SketchEntityUse>],
    counted: Option<&'a CountedMemberRings>,
    /// Whether each ring must hold the counted pieces of its members, also a
    /// ring that matches a face ring by its curves alone.
    every_ring_counted: bool,
    later: &'a HashSet<cadmpeg_ir::design::ids::SketchEntityId>,
}

enum MemberRingMultiplicity {
    Fragments,
    CrossingRuns,
}

/// The regions that counted member rings select.
pub(super) struct MemberRingRegions {
    multiplicity: MemberRingMultiplicity,
    pub(super) unnamed_split_ignored: bool,
    pub(super) identity_unique: bool,
    pub(super) regions: Vec<crate::design::profiles::SketchProfileRegion>,
    pub(super) assumptions: MemberRingAssumptions,
    /// The number of rings that matched a joined face ring through the
    /// member-list piece partition.
    pub(super) joined_rings: usize,
}

/// The selection assumptions that the loss policy charges.
pub(super) struct MemberRingAssumptions {
    /// Keep coincident-edge matches for the selection loss policy.
    pub(super) coincident: bool,
    /// Whether a curve outside the arrangement can lie inside a selected
    /// face, so that its region assumes that the curve makes no island in it.
    pub(super) island_absence: bool,
    /// Whether a coincident twin circle took an assumed node at angle pi
    /// that canceled across adjacent pieces.
    pub(super) coincident_circle_piece: bool,
}

impl MemberRingRegions {
    pub(super) fn permits_named_assumption(&self, allow_assumptions: bool) -> bool {
        allow_assumptions || !self.unnamed_split_ignored
    }

    pub(super) fn crossing_runs_assumed(&self) -> bool {
        matches!(self.multiplicity, MemberRingMultiplicity::CrossingRuns)
    }
}

/// Whether the arrangement of every curve holds `entity`: a line, circle,
/// circular arc, ellipse, or nonperiodic NURBS, or a point or text,
/// which bound no face.
fn arrangement_family(entity: &crate::design::sketches::SketchEntity) -> bool {
    matches!(
        &entity.geometry,
        SketchGeometry::Curve(
            PlanarCurve::Point(_) | PlanarCurve::Circle { .. } | PlanarCurve::Ellipse { .. }
        ) | SketchGeometry::Text(_)
    ) || sketch_geometry_parameter_range(&entity.geometry).is_some()
}

/// The lowest and highest corners of a box that holds a curve outside the
/// arrangement families: the box of the control points of a periodic NURBS
/// without a negative weight. `None` for every other curve.
fn outside_curve_bounds(entity: &crate::design::sketches::SketchEntity) -> Option<[Point2; 2]> {
    match &entity.geometry {
        SketchGeometry::Curve(PlanarCurve::Nurbs(curve))
            if curve
                .weights()
                .is_none_or(|weights| weights.iter().all(|weight| weight.get() > 0.0)) =>
        {
            polyline_bounds(
                &curve
                    .control_points()
                    .into_iter()
                    .map(cadmpeg_ir::units::FinitePoint2::get)
                    .collect::<Vec<_>>(),
            )
        }
        _ => None,
    }
}

/// Whether the face holds a curve outside the arrangement with the box
/// `bounds`. The box, widened by `tolerance`, lies wholly inside or outside
/// the face when it meets and holds no boundary piece. `None` when the box
/// meets or holds a piece, or the curve has no box.
fn excluded_side(
    face: &SketchArrangementFace,
    bounds: Option<[Point2; 2]>,
    tolerance: f64,
) -> Option<bool> {
    let bounds = bounds?;
    if !bounds_meet(bounds, face.bounds, tolerance) {
        return Some(false);
    }
    let low = Point2::new(bounds[0].u - tolerance, bounds[0].v - tolerance);
    let high = Point2::new(bounds[1].u + tolerance, bounds[1].v + tolerance);
    let corners = [
        low,
        Point2::new(high.u, low.v),
        high,
        Point2::new(low.u, high.v),
    ];
    let sides = polygon_edges(&corners)
        .map(|(start, end)| CertifiedPiece::Exact(ProfileBoundarySegment::Line { start, end }))
        .collect::<Vec<_>>();
    let held =
        |point: Point2| low.u < point.u && point.u < high.u && low.v < point.v && point.v < high.v;
    if !certified_pieces_separated(&face.pieces, &sides)
        || face.pieces.iter().any(|piece| held(piece.start()))
    {
        return None;
    }
    let center = Point2::new(f64::midpoint(low.u, high.u), f64::midpoint(low.v, high.v));
    face.holds(center, tolerance)
}

/// How one curve outside the arrangement relates to each face, from its
/// side of each face in `sides`. When every side is decided, the curve lies
/// in the region of the smallest face that holds it and outside every
/// other face. Otherwise each face that holds or can hold it can have it as
/// an island.
fn excluded_islands(
    faces: &[SketchArrangementFace],
    sides: &[Option<bool>],
) -> Vec<ExcludedIsland> {
    if sides.iter().any(Option::is_none) {
        return sides
            .iter()
            .map(|side| match side {
                Some(false) => ExcludedIsland::Absent,
                Some(true) | None => ExcludedIsland::Possible,
            })
            .collect();
    }
    let smallest = sides
        .iter()
        .zip(faces)
        .enumerate()
        .filter(|(_, (side, _))| **side == Some(true))
        .min_by(|(_, (_, left)), (_, (_, right))| {
            signed_polygon_area(&left.polyline).total_cmp(&signed_polygon_area(&right.polyline))
        })
        .map(|(index, _)| index);
    (0..faces.len())
        .map(|index| {
            if Some(index) == smallest {
                ExcludedIsland::Present
            } else {
                ExcludedIsland::Absent
            }
        })
        .collect()
}

/// The lowest and highest corners of the box of `points`, or `None` when
/// there is no point.
fn polyline_bounds(points: &[Point2]) -> Option<[Point2; 2]> {
    let first = *points.first()?;
    Some(points.iter().fold([first, first], |[low, high], point| {
        [
            Point2::new(low.u.min(point.u), low.v.min(point.v)),
            Point2::new(high.u.max(point.u), high.v.max(point.v)),
        ]
    }))
}

/// Whether two boxes overlap or lie within `tolerance` of each other.
fn bounds_meet(left: [Point2; 2], right: [Point2; 2], tolerance: f64) -> bool {
    left[0].u <= right[1].u + tolerance
        && right[0].u <= left[1].u + tolerance
        && left[0].v <= right[1].v + tolerance
        && right[0].v <= left[1].v + tolerance
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum ArrangementMode {
    ProfileLoops,
    AllCurves,
    CrossingRuns,
}

/// The bounded faces of the arrangement of the non-construction lines,
/// circles, circular arcs, ellipses, and nonperiodic NURBS of
/// `sketch` when `all_curves` holds or the sketch has no profile loop, and
/// otherwise of the curves of its profile loops. The nodes are the end points
/// of these curves and the intersection points of every two non-construction
/// curves that are not collinear line segments. A node splits a curve that
/// passes through it.
/// `None` when the arrangement is undefined, which includes two edges that
/// meet away from their common nodes.
fn curve_arrangement_faces(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
    all_curves: bool,
) -> Result<Option<Vec<SketchArrangementFace>>, CodecError> {
    let mode = if all_curves {
        ArrangementMode::AllCurves
    } else {
        ArrangementMode::ProfileLoops
    };
    curve_arrangement_faces_with_mode(sketch, entities, tolerance, work, ctx, mode)
}

fn curve_arrangement_faces_with_mode(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
    mode: ArrangementMode,
) -> Result<Option<Vec<SketchArrangementFace>>, CodecError> {
    let Some(nodes) = arrangement_intersection_nodes(sketch, entities, true, tolerance, work)
    else {
        return Ok(None);
    };
    sketch_arrangement_faces_with_nodes(sketch, entities, tolerance, work, ctx, nodes, mode)
}

/// A region that one arrangement face bounds.
pub(super) struct ArrangementRegion {
    pub(super) region: crate::design::profiles::SketchProfileRegion,
    /// Whether the polyline side of a projected point within the tolerance
    /// of a NURBS tube of the face boundary decided the face.
    pub(super) polyline_side_assumed: bool,
    /// Whether a curve outside the arrangement can lie inside the face.
    pub(super) island_absence_assumed: bool,
}

/// The region `face` bounds when no arrangement component and no curve
/// outside the arrangement lies inside it.
fn arrangement_face_region(face: &SketchArrangementFace) -> Option<ArrangementRegion> {
    use crate::design::profiles::SketchProfileRegion;

    if face.holes.as_ref().is_none_or(|holes| !holes.is_empty())
        || face.excluded_island == ExcludedIsland::Present
    {
        return None;
    }
    Some(ArrangementRegion {
        region: SketchProfileRegion::trimmed(face.ring.boundary.clone(), Vec::new()).ok()?,
        polyline_side_assumed: false,
        island_absence_assumed: face.excluded_island == ExcludedIsland::Possible,
    })
}

fn sketch_arrangement_faces(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<SketchArrangementFace>>, CodecError> {
    sketch_arrangement_faces_with_nodes(
        sketch,
        entities,
        tolerance,
        work,
        ctx,
        Vec::new(),
        ArrangementMode::ProfileLoops,
    )
}

/// One bounded face of the arrangement every non-construction curve of a
/// sketch makes: its directed boundary and its boundary polyline.
#[derive(Clone)]
pub(super) struct AtomicSketchRegion {
    pub(super) boundary: Vec<crate::design::profiles::SketchProfileBoundaryUse>,
    pub(super) polyline: Vec<Point2>,
    /// Whether an island lies inside the face, so its boundary is not the
    /// whole region.
    pub(super) encloses_island: bool,
    /// Whether a curve outside the arrangement can lie inside the face.
    pub(super) island_absence_assumed: bool,
}

/// The bounded faces of the arrangement of every non-construction curve of
/// `sketch`, profiled or not, split at every crossing, cached on
/// [`SharedArrangements`].
pub(super) fn atomic_sketch_regions_cached(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Arc<Vec<AtomicSketchRegion>>>, CodecError> {
    let key = arrangement_key(sketch, entities, tolerance);
    let shared = work
        .shared_arrangements
        .borrow()
        .as_ref()
        .filter(|shared| shared.holds(key))
        .cloned();
    let build_key = (ArrangementMode::AllCurves, key);
    let lookup_atomic = |shared: &SharedArrangements| {
        let hit = shared
            .atomic_regions
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            .cloned();
        hit.filter(|built| work.takes_build(build_key, built))
    };
    if let Some(shared) = &shared {
        if let Some(built) = lookup_atomic(shared) {
            return Ok(built.into_faces());
        }
    }
    let flight = shared.as_ref().map(|shared| {
        Arc::clone(
            shared
                .atomic_locks
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(key)
                .or_insert_with(|| Arc::new(std::sync::Mutex::new(()))),
        )
    });
    let _flight_guard = flight
        .as_ref()
        .map(|lock| lock.lock().unwrap_or_else(PoisonError::into_inner));
    if let Some(shared) = &shared {
        if let Some(built) = lookup_atomic(shared) {
            return Ok(built.into_faces());
        }
    }
    let build = || {
        let Some(nodes) = arrangement_intersection_nodes(sketch, entities, false, tolerance, work)
        else {
            return Ok(None);
        };
        let faces = geometric!(sketch_arrangement_faces_with_nodes(
            sketch,
            entities,
            tolerance,
            work,
            ctx,
            nodes,
            ArrangementMode::AllCurves
        )?);
        Ok(Some(
            faces
                .into_iter()
                .map(|face| AtomicSketchRegion {
                    boundary: face.ring.boundary,
                    polyline: face.polyline,
                    encloses_island: face.holes.as_ref().is_none_or(|holes| !holes.is_empty())
                        || face.excluded_island == ExcludedIsland::Present,
                    island_absence_assumed: face.excluded_island == ExcludedIsland::Possible,
                })
                .collect(),
        ))
    };
    work.run_build(build_key, build, |built| {
        if let Some(shared) = shared {
            keep_build(&shared.atomic_regions, key, built);
        }
    })
}

/// The bounded faces of the arrangement of every non-construction curve of
/// `sketch`, profiled or not, split at every crossing.
pub(super) fn atomic_sketch_regions(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<AtomicSketchRegion>>, CodecError> {
    Ok(
        atomic_sketch_regions_cached(sketch, entities, tolerance, work, ctx)?
            .map(|arc| arc.as_ref().clone()),
    )
}

enum ArrangementCurveKind {
    Analytic(ProfileBoundarySegment),
    Nurbs(nurbs_intersections::NurbsSpans),
}

fn arrangement_curve_bounds(curve: &ArrangementCurveKind) -> Option<[Point2; 2]> {
    let raw = match curve {
        ArrangementCurveKind::Analytic(ProfileBoundarySegment::Line { start, end }) => [
            Point2::new(start.u.min(end.u), start.v.min(end.v)),
            Point2::new(start.u.max(end.u), start.v.max(end.v)),
        ],
        ArrangementCurveKind::Analytic(ProfileBoundarySegment::Arc { center, radius, .. }) => {
            let r = radius.get();
            [
                Point2::new(center.u - r, center.v - r),
                Point2::new(center.u + r, center.v + r),
            ]
        }
        ArrangementCurveKind::Nurbs(spans) => spans.bounds(),
    };
    (raw[0].u.is_finite() && raw[0].v.is_finite() && raw[1].u.is_finite() && raw[1].v.is_finite())
        .then_some(raw)
}

fn sweep_candidate_pairs(bounds: &[Option<[Point2; 2]>], tolerance: f64) -> Vec<(usize, usize)> {
    let tol_ok = tolerance.is_finite() && tolerance >= 0.0;
    let mut bounded = Vec::with_capacity(bounds.len());
    let mut unbounded = Vec::new();
    let mut expanded = Vec::with_capacity(bounds.len());
    for (index, item) in bounds.iter().enumerate() {
        match (*item, tol_ok) {
            (Some([lo, hi]), true) => {
                let scale = lo.u.abs().max(hi.u.abs()).max(lo.v.abs()).max(hi.v.abs());
                let pad = 0.5 * tolerance + scale * CERTIFIED_SWEEP_BOUNDS_SLACK;
                if pad.is_finite() {
                    let min_u = lo.u - pad;
                    let min_v = lo.v - pad;
                    let max_u = hi.u + pad;
                    let max_v = hi.v + pad;
                    if min_u.is_finite()
                        && min_v.is_finite()
                        && max_u.is_finite()
                        && max_v.is_finite()
                    {
                        expanded.push(Some((min_u, min_v, max_u, max_v)));
                        bounded.push(index);
                        continue;
                    }
                }
                expanded.push(None);
                unbounded.push(index);
            }
            _ => {
                expanded.push(None);
                unbounded.push(index);
            }
        }
    }
    bounded.sort_unstable_by(|&a, &b| {
        let Some((au, _, _, _)) = expanded[a] else {
            return a.cmp(&b);
        };
        let Some((bu, _, _, _)) = expanded[b] else {
            return a.cmp(&b);
        };
        au.total_cmp(&bu).then_with(|| a.cmp(&b))
    });
    let mut pairs = Vec::new();
    let mut active: Vec<usize> = Vec::new();
    for i in bounded {
        let Some((min_u, min_v, _, max_v)) = expanded[i] else {
            continue;
        };
        active.retain(|&j| expanded[j].is_some_and(|(_, _, j_max_u, _)| j_max_u >= min_u));
        for &j in &active {
            let Some((_, j_min_v, _, j_max_v)) = expanded[j] else {
                continue;
            };
            if !(j_max_v < min_v || max_v < j_min_v) {
                let pair = if i < j { (i, j) } else { (j, i) };
                pairs.push(pair);
            }
        }
        active.push(i);
    }
    for &i in &unbounded {
        for j in 0..bounds.len() {
            if i != j {
                let pair = if i < j { (i, j) } else { (j, i) };
                pairs.push(pair);
            }
        }
    }
    pairs.sort_unstable();
    pairs.dedup();
    pairs
}

fn arrangement_intersection_nodes(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    skip_collinear_lines: bool,
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> Option<Vec<Point2>> {
    let curves = work
        .sketch_members(sketch, entities)
        .into_iter()
        .filter(|entity| !entity.construction)
        .filter_map(|entity| match &entity.geometry {
            SketchGeometry::Curve(PlanarCurve::Circle { center, radius }) => Some(
                ArrangementCurveKind::Analytic(ProfileBoundarySegment::Arc {
                    center: center.get(),
                    radius: *radius,
                    start_angle: 0.0,
                    end_angle: std::f64::consts::TAU,
                }),
            ),
            SketchGeometry::Curve(PlanarCurve::Nurbs(curve)) => {
                nurbs_intersections::NurbsSpans::build(curve).map(ArrangementCurveKind::Nurbs)
            }
            SketchGeometry::Curve(PlanarCurve::Ellipse { .. }) => EllipseArc::of(&entity.geometry)?
                .spans()
                .map(ArrangementCurveKind::Nurbs),
            _ => profile_use_segment(entity, false).map(ArrangementCurveKind::Analytic),
        })
        .collect::<Vec<_>>();
    let charged = curves
        .len()
        .checked_mul(curves.len())
        .is_some_and(|count| work.arrangement.charge_by(count));
    if !charged {
        work.arrangement_skipped.set(true);
        return None;
    }
    let bounds: Vec<Option<[Point2; 2]>> = curves.iter().map(arrangement_curve_bounds).collect();
    let pairs = sweep_candidate_pairs(&bounds, tolerance);
    let mut node_index = NodeIndex::new(tolerance);
    for (index, other) in pairs {
        let left = &curves[index];
        let right = &curves[other];
        match (left, right) {
            (
                ArrangementCurveKind::Analytic(left_seg),
                ArrangementCurveKind::Analytic(right_seg),
            ) => {
                if skip_collinear_lines
                    && collinear_line_segments(left_seg, right_seg, tolerance).is_some()
                {
                    continue;
                }
                let mut found = false;
                if let Some(points) = analytic_segment_intersections(left_seg, right_seg) {
                    for point in points.into_iter().flatten() {
                        node_index.insert_or_get(point, tolerance);
                        found = true;
                    }
                }
                if !found {
                    if let Some(point) =
                        segment_roundoff_touch_point(left_seg, right_seg, tolerance)
                    {
                        node_index.insert_or_get(point, tolerance);
                    }
                }
            }
            (ArrangementCurveKind::Nurbs(spans), ArrangementCurveKind::Analytic(segment))
            | (ArrangementCurveKind::Analytic(segment), ArrangementCurveKind::Nurbs(spans)) => {
                let points = nurbs_intersections::nurbs_analytic_intersections(
                    spans, None, segment, tolerance,
                )?;
                for point in points {
                    node_index.insert_or_get(point, tolerance);
                }
            }
            (ArrangementCurveKind::Nurbs(left_spans), ArrangementCurveKind::Nurbs(right_spans)) => {
                let points = nurbs_intersections::nurbs_nurbs_intersections(
                    left_spans,
                    None,
                    right_spans,
                    None,
                    tolerance,
                )?;
                for point in points {
                    node_index.insert_or_get(point, tolerance);
                }
            }
        }
    }
    Some(node_index.nodes)
}

/// The boundary curves that no member list names: curves the Sketch gained
/// after the named ones, and curves that a member list never names.
pub(super) struct UnnamedBoundaryCurves {
    pub(super) later: HashSet<cadmpeg_ir::design::ids::SketchEntityId>,
    pub(super) ignored: HashSet<cadmpeg_ir::design::ids::SketchEntityId>,
    /// The axis of a Revolve that turns fully, in the Sketch plane. It
    /// separates faces that mirror one another about it.
    pub(super) mirror_axis: Option<MirrorAxis>,
}

/// A Revolve axis in the coordinates of the Sketch.
#[derive(Clone, Copy)]
pub(super) struct MirrorAxis {
    pub(super) origin: Point2,
    /// The unit direction of the axis.
    pub(super) direction: Point2,
    pub(super) tolerance: f64,
}

impl MirrorAxis {
    fn mirrors(&self, left: &[Point2], right: &[Point2]) -> bool {
        let reflected = left
            .iter()
            .map(|point| {
                let u = point.u - self.origin.u;
                let v = point.v - self.origin.v;
                let along = u * self.direction.u + v * self.direction.v;
                Point2::new(
                    self.origin.u + 2.0 * along * self.direction.u - u,
                    self.origin.v + 2.0 * along * self.direction.v - v,
                )
            })
            .collect::<Vec<_>>();
        let matches = |a: &[Point2], b: &[Point2]| {
            a.iter().all(|point| {
                b.iter()
                    .any(|other| sketch_endpoints_close(*point, *other, self.tolerance))
            })
        };
        matches(&reflected, right) && matches(right, &reflected)
    }

    /// Which side of the axis a polyline lies on: `Some(true)` for the left
    /// of the direction. `None` when the polyline crosses the axis or lies on
    /// it.
    fn side(&self, polyline: &[Point2]) -> Option<bool> {
        let mut side = None;
        for point in polyline {
            let offset = (point.u - self.origin.u) * self.direction.v
                - (point.v - self.origin.v) * self.direction.u;
            if offset.abs() <= self.tolerance {
                continue;
            }
            if *side.get_or_insert(offset < 0.0) != (offset < 0.0) {
                return None;
            }
        }
        side
    }
}

/// The regions that counted member rings select when no face walk matches a
/// ring because curves that the member lists do not name also bound the
/// face. Each ring selects the one atomic face whose boundary holds every
/// curve of the ring, where every other boundary curve is in `later` or
/// `ignored`. A neighbouring face across a
/// later boundary curve that holds a curve of the ring is part of the region
/// that the later curve split: it joins the ring's selection as a further
/// region when only curves of the ring, later curves and ignored curves bound
/// it, and any other such neighbour leaves the selection native.
/// A ring can also select a face that only its curves bound, when another
/// selected face holds a later curve. When several faces hold a ring and the
/// Revolve axis is known, the selection takes one face of each ring on one
/// side of the axis, and a neighbour on the other side joins no face.
/// `None` when a ring is empty, a ring has no such face or several, a face
/// has an island or can hold an unlisted curve, two rings select one face,
/// or the work budget runs out. The arrangement is built here and not
/// before.
pub(super) fn arrangement_regions_holding_named_curves(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    rings: &[HashSet<cadmpeg_ir::design::ids::SketchEntityId>],
    unnamed: &UnnamedBoundaryCurves,
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<crate::design::profiles::SketchProfileRegion>>, CodecError> {
    use crate::design::profiles::SketchProfileRegion;

    let UnnamedBoundaryCurves {
        later,
        ignored,
        mirror_axis,
    } = unnamed;
    if rings.is_empty() || later.is_empty() || rings.iter().any(HashSet::is_empty) {
        return Ok(None);
    }
    let Some(faces) = atomic_sketch_regions(sketch, entities, tolerance, work, ctx)? else {
        return Ok(None);
    };
    let boundaries = faces
        .iter()
        .map(|face| {
            face.boundary
                .iter()
                .map(|use_| &use_.entity)
                .collect::<HashSet<_>>()
        })
        .collect::<Vec<_>>();
    let holding = rings
        .iter()
        .map(|named| {
            let holds = boundaries
                .iter()
                .enumerate()
                .filter(|(_, boundary)| {
                    named.iter().all(|entity| boundary.contains(entity))
                        && boundary.iter().all(|entity| {
                            named.contains(*entity)
                                || later.contains(*entity)
                                || ignored.contains(*entity)
                        })
                })
                .map(|(index, _)| index)
                .collect::<Vec<_>>();
            let with_later = holds
                .iter()
                .copied()
                .filter(|index| {
                    boundaries[*index]
                        .iter()
                        .any(|entity| later.contains(*entity))
                })
                .collect::<Vec<_>>();
            if with_later.is_empty() {
                holds
            } else {
                with_later
            }
        })
        .collect::<Vec<_>>();
    if holding.iter().any(Vec::is_empty) {
        return Ok(None);
    }
    let sides = mirror_axis.map(|axis| {
        faces
            .iter()
            .map(|face| axis.side(&face.polyline))
            .collect::<Vec<_>>()
    });
    let mut chosen_side = None;
    let chosen = if holding.iter().all(|faces| faces.len() == 1) {
        holding.iter().map(|faces| faces[0]).collect::<Vec<_>>()
    } else {
        let Some(sides) = &sides else {
            return Ok(None);
        };
        let on = |side: bool| {
            holding
                .iter()
                .map(|candidates| {
                    let mut on_side = candidates
                        .iter()
                        .copied()
                        .filter(|index| sides[*index] == Some(side));
                    let only = on_side.next()?;
                    on_side.next().is_none().then_some(only)
                })
                .collect::<Option<Vec<_>>>()
        };
        let (picked, side) = match (on(true), on(false)) {
            (Some(left), Some(right)) => {
                let Some(axis) = mirror_axis else {
                    return Ok(None);
                };
                if !left.iter().zip(&right).all(|(left, right)| {
                    axis.mirrors(&faces[*left].polyline, &faces[*right].polyline)
                }) {
                    return Ok(None);
                }
                (left, true)
            }
            (Some(picked), None) => (picked, true),
            (None, Some(picked)) => (picked, false),
            (None, None) => return Ok(None),
        };
        chosen_side = Some(side);
        picked
    };
    let mut selected = Vec::new();
    for (named, index) in rings.iter().zip(chosen) {
        let face = &faces[index];
        if face.encloses_island || face.island_absence_assumed || selected.contains(&index) {
            return Ok(None);
        }
        // A neighbouring face across a later curve that holds a named curve
        // of this ring is a part of the region that the later curve divided:
        // it joins the selection when only named, later and ignored curves
        // bound it. Any other neighbour that holds a named curve leaves the
        // selection native. After a choice of side, a neighbour on the other
        // side of the axis is no part of the region.
        let mut group = vec![index];
        let mut at = 0;
        while at < group.len() {
            let member = group[at];
            at += 1;
            for entity in boundaries[member]
                .iter()
                .filter(|entity| later.contains(**entity))
            {
                for (other, boundary) in boundaries.iter().enumerate() {
                    if group.contains(&other)
                        || !boundary.contains(*entity)
                        || !rings.iter().flatten().any(|named| boundary.contains(named))
                    {
                        continue;
                    }
                    if let (Some(side), Some(sides)) = (chosen_side, &sides) {
                        match sides[other] {
                            Some(other_side) if other_side != side => continue,
                            Some(_) => {}
                            None => return Ok(None),
                        }
                    }
                    let joins = boundary.iter().any(|curve| named.contains(*curve))
                        && boundary.iter().all(|curve| {
                            named.contains(*curve)
                                || later.contains(*curve)
                                || ignored.contains(*curve)
                        })
                        && !faces[other].encloses_island
                        && !faces[other].island_absence_assumed;
                    if !joins {
                        return Ok(None);
                    }
                    group.push(other);
                }
            }
        }
        if group.iter().any(|face| selected.contains(face)) {
            return Ok(None);
        }
        selected.extend(group);
    }
    if !selected.iter().any(|index| {
        boundaries[*index]
            .iter()
            .any(|entity| later.contains(*entity))
    }) {
        return Ok(None);
    }
    let mut regions = Vec::with_capacity(selected.len());
    for index in selected {
        let Ok(region) = SketchProfileRegion::trimmed(faces[index].boundary.clone(), Vec::new())
        else {
            return Ok(None);
        };
        regions.push(region);
    }
    if chosen_side.is_some() {
        work.note_revolve_axis_side_assumed();
    }
    Ok(Some(regions))
}

/// Most atomic regions whose boundaries lie in one stored loop that the
/// subset search weighs.
// resource-cap: MAX_CROSSING_LOOP_CANDIDATES = 4
const MAX_CROSSING_LOOP_CANDIDATES: usize = 16;

/// The regions a self-crossing stored loop bounds.
pub(super) struct CrossingLoopRegions {
    pub(super) regions: Vec<crate::design::profiles::SketchProfileRegion>,
    /// Whether a curve outside the arrangement can lie inside a selected
    /// face.
    pub(super) island_absence_assumed: bool,
}

/// The atomic regions a stored loop bounds when the loop crosses itself.
///
/// The loop lists one sketch curve per boundary use. The selected regions are
/// the unique non-empty set of atomic regions of the sketch whose boundaries
/// use only loop curves and use every loop curve as often as the loop lists
/// it. `None` when a loop curve is not a line or circular arc, when a
/// selected region encloses an island, or when no set or more than one set
/// satisfies the counts.
pub(super) fn arrangement_regions_of_crossing_loop(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    program: &[cadmpeg_ir::design::ids::SketchEntityId],
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<Option<CrossingLoopRegions>, CodecError> {
    use crate::design::profiles::SketchProfileRegion;

    if program.len() < 2 {
        return Ok(None);
    }
    let mut wanted = HashMap::<&cadmpeg_ir::design::ids::SketchEntityId, usize>::new();
    for curve in program {
        let carrier = entities.iter().find(|entity| {
            entity.sketch == sketch.id && entity.id() == curve && !entity.construction
        });
        if !carrier.is_some_and(|entity| {
            matches!(
                &entity.geometry,
                SketchGeometry::Curve(PlanarCurve::Line { .. } | PlanarCurve::Arc { .. })
            ) && sketch_geometry_parameter_range(&entity.geometry).is_some()
        }) {
            return Ok(None);
        }
        *wanted.entry(curve).or_insert(0) += 1;
    }
    let regions = geometric!(atomic_sketch_regions(
        sketch, entities, tolerance, work, ctx
    )?);
    // Boundary uses per entity of each candidate region, with consecutive
    // pieces of one carrier counted once, as the loop lists them.
    let mut candidates = Vec::new();
    let mut candidate_regions = Vec::new();
    for region in &regions {
        let mut curves = Vec::<&cadmpeg_ir::design::ids::SketchEntityId>::new();
        for use_ in &region.boundary {
            if curves.last().copied() != Some(&use_.entity) {
                curves.push(&use_.entity);
            }
        }
        if curves.len() > 1 && curves.first() == curves.last() {
            curves.pop();
        }
        // A face that encloses an island is never selected, so it is no
        // candidate; the other faces are still weighed.
        if !region.encloses_island && curves.iter().all(|curve| wanted.contains_key(curve)) {
            candidates.push(curves);
            candidate_regions.push(region);
        }
    }
    if candidates.len() > MAX_CROSSING_LOOP_CANDIDATES {
        work.crossing_loop_skipped.set(true);
        return Ok(None);
    }
    if candidates.len() < 2 {
        return Ok(None);
    }
    // Each subset traverses the runs of its candidates and compares the
    // counts of every wanted curve.
    let runs = candidates
        .iter()
        .map(Vec::len)
        .try_fold(wanted.len(), usize::checked_add);
    let charged = runs
        .and_then(|runs| (1usize << candidates.len()).checked_mul(runs))
        .is_some_and(|count| work.arrangement.charge_by(count));
    if !charged {
        work.arrangement_skipped.set(true);
        return Ok(None);
    }
    let mut chosen = None;
    for mask in 1usize..(1usize << candidates.len()) {
        let mut counts = FastMap::<&cadmpeg_ir::design::ids::SketchEntityId, usize>::default();
        for (index, curves) in candidates.iter().enumerate() {
            if mask >> index & 1 == 1 {
                for curve in curves {
                    *counts.entry(*curve).or_insert(0) += 1;
                }
            }
        }
        if counts.len() == wanted.len()
            && counts.iter().all(|(curve, n)| wanted.get(curve) == Some(n))
            && chosen.replace(mask).is_some()
        {
            return Ok(None);
        }
    }
    let mask = geometric!(chosen);
    // The mask indexes the same filtered candidates the search weighed.
    let mut selected = Vec::new();
    let mut island_absence_assumed = false;
    for (index, region) in candidate_regions.iter().enumerate() {
        if mask >> index & 1 == 1 {
            island_absence_assumed |= region.island_absence_assumed;
            selected.push(geometric!(SketchProfileRegion::trimmed(
                region.boundary.clone(),
                Vec::new()
            )
            .ok()));
        }
    }
    Ok(Some(CrossingLoopRegions {
        regions: selected,
        island_absence_assumed,
    }))
}

fn sketch_arrangement_faces_with_nodes(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
    mut nodes: Vec<Point2>,
    mode: ArrangementMode,
) -> Result<Option<Vec<SketchArrangementFace>>, CodecError> {
    use crate::design::profiles::SketchProfileBoundaryUse;

    let all_curves = !matches!(mode, ArrangementMode::ProfileLoops);
    let intersection_count = nodes.len();
    let mut endpoint_nodes = crate::history_records::fast_map::FastSet::default();
    let mut pending = Vec::<(SketchProfileBoundaryUse, usize)>::new();
    let mut closed_curves = Vec::new();
    let mut closed_nurbs = Vec::new();
    let mut candidate_uses = Vec::new();
    if all_curves || sketch.profiles.is_empty() {
        for entity in work
            .sketch_members(sketch, entities)
            .into_iter()
            .filter(|entity| !entity.construction)
            .filter(|entity| {
                ClosedCurve::of(&entity.geometry).is_some()
                    || sketch_geometry_parameter_range(&entity.geometry).is_some()
            })
        {
            let entity = entity.id().clone();
            candidate_uses.push(SketchEntityUse {
                entity,
                reversed: false,
            });
        }
    } else {
        for use_ in sketch.profiles.iter().flat_map(|profile| profile.iter()) {
            let entity = use_.entity.clone();
            candidate_uses.push(SketchEntityUse {
                entity,
                reversed: use_.reversed,
            });
        }
    }
    let mut entity_map: FastMap<
        &cadmpeg_ir::design::ids::SketchEntityId,
        &crate::design::sketches::SketchEntity,
    > = FastMap::default();
    for entity in work.sketch_members(sketch, entities) {
        entity_map.entry(entity.id()).or_insert(entity);
    }
    for use_ in candidate_uses {
        let index = geometric!(work.entity_position(entities, &use_.entity));
        let entity = &entities[index];
        entity_map.entry(entity.id()).or_insert(entity);
        if let Some(closed) = ClosedCurve::of(&entity.geometry) {
            closed_curves.push((use_, index, closed));
            continue;
        }
        let range = geometric!(sketch_geometry_parameter_range(&entity.geometry));
        let start_node = arrangement_node(
            &mut nodes,
            geometric!(sketch_geometry_point(&entity.geometry, range[0], ctx)?),
            tolerance,
        );
        let end_node = arrangement_node(
            &mut nodes,
            geometric!(sketch_geometry_point(&entity.geometry, range[1], ctx)?),
            tolerance,
        );
        endpoint_nodes.insert(start_node);
        endpoint_nodes.insert(end_node);
        if start_node == end_node
            && matches!(
                &entity.geometry,
                SketchGeometry::Curve(PlanarCurve::Nurbs(_))
            )
        {
            closed_nurbs.push((index, range));
        }
        let id = entity.id().clone();
        pending.push((
            SketchProfileBoundaryUse {
                entity: id,
                parameter_range: geometric!(
                    cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange::new(range)
                        .ok()
                ),
                reversed: use_.reversed,
            },
            index,
        ));
    }
    let mut synthetic_nodes = Vec::new();
    for (use_, curve, closed) in closed_curves {
        if closed.smallest_radius() <= tolerance {
            return Ok(None);
        }
        let mut angles = closed.angles(&nodes, tolerance);
        if angles.len() < 2 {
            let additional = if angles.is_empty() {
                [Some(0.0), Some(std::f64::consts::PI)]
            } else {
                [Some(angles[0] + std::f64::consts::PI), None]
            };
            for angle in additional.into_iter().flatten() {
                let count = nodes.len();
                let index = arrangement_node(&mut nodes, closed.point(angle), tolerance);
                if nodes.len() > count {
                    synthetic_nodes.push(index);
                }
            }
            angles = closed.angles(&nodes, tolerance);
        }
        if angles.len() < 2 {
            return Ok(None);
        }
        for index in 0..angles.len() {
            let start = angles[index];
            let mut end = angles[(index + 1) % angles.len()];
            if index + 1 == angles.len() {
                end += std::f64::consts::TAU;
            }
            let range = [start, end];
            let id = use_.entity.clone();
            pending.push((
                SketchProfileBoundaryUse {
                    entity: id,
                    parameter_range: geometric!(
                        cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange::new(range)
                            .ok()
                    ),
                    reversed: use_.reversed,
                },
                curve,
            ));
        }
    }
    for (index, range) in closed_nurbs {
        let entity = &entities[index];
        // A closed nonperiodic NURBS with only its coinciding endpoint node
        // deduplicates to a single parameter in `split_parameters_for_nodes`,
        // returning `None`; treat both `None` and `< 3` parameters as needing
        // a synthetic interior split node so it forms two distinct-node edges.
        let parameters = arrangement_split_parameters_with_context(
            &entity.geometry,
            range,
            &nodes,
            tolerance,
            ctx,
        )?;
        if parameters.is_some_and(|parameters| parameters.len() >= 3) {
            continue;
        }
        let mut added = false;
        for fraction in [0.5, 0.25, 0.75] {
            let ordinary = range[0] + (range[1] - range[0]) * fraction;
            let parameter = if ordinary.is_finite() {
                ordinary
            } else {
                geometric!(cadmpeg_ir::math::interpolate(range[0], range[1], fraction)).get()
            };
            let point = geometric!(sketch_geometry_point(&entity.geometry, parameter, ctx)?);
            let count = nodes.len();
            let node = arrangement_node(&mut nodes, point, tolerance);
            if nodes.len() > count {
                synthetic_nodes.push(node);
                added = true;
                break;
            }
        }
        if !added {
            return Ok(None);
        }
    }
    let mut split_pending = Vec::new();
    for (boundary, index) in pending {
        let entity = &entities[index];
        let Some(parameters) = arrangement_split_parameters_with_context(
            &entity.geometry,
            boundary.parameter_range.endpoints(),
            &nodes,
            tolerance,
            ctx,
        )?
        else {
            return Ok(None);
        };
        for parameters in parameters.windows(2) {
            let range = [parameters[0], parameters[1]];
            let id = boundary.entity.clone();
            let parameter_range = geometric!(
                cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange::new(range).ok()
            );
            let polyline = geometric!(profile_use_polyline(
                entity,
                range,
                boundary.reversed,
                tolerance,
                ctx,
            )?);
            split_pending.push((
                SketchProfileBoundaryUse {
                    entity: id,
                    parameter_range,
                    reversed: boundary.reversed,
                },
                polyline,
                index,
            ));
        }
    }
    let mut edges = Vec::<SketchArrangementEdge>::new();
    for (boundary, polyline, entity) in split_pending {
        let edge = SketchArrangementEdge {
            nodes: [
                arrangement_node(&mut nodes, *geometric!(polyline.first()), tolerance),
                arrangement_node(&mut nodes, *geometric!(polyline.last()), tolerance),
            ],
            boundary,
            entity,
            polyline,
            coincident: Vec::new(),
        };
        if edge.nodes[0] == edge.nodes[1] {
            return Ok(None);
        }
        let mut coincident = false;
        for candidate in &mut edges {
            if (candidate.nodes == edge.nodes || candidate.nodes == [edge.nodes[1], edge.nodes[0]])
                && arrangement_edges_coincident(candidate, &edge, entities, tolerance, ctx)?
            {
                if candidate.boundary.entity == edge.boundary.entity
                    || candidate
                        .coincident
                        .iter()
                        .any(|use_| use_.entity == edge.boundary.entity)
                {
                    return Ok(None);
                }
                candidate
                    .coincident
                    .push(crate::design::sketches::SketchEntityUse {
                        entity: edge.boundary.entity.clone(),
                        reversed: edge.boundary.reversed != (candidate.nodes != edge.nodes),
                    });
                coincident = true;
                break;
            }
        }
        if coincident {
            continue;
        }
        edges.push(edge);
    }
    let crossing_nodes = if matches!(mode, ArrangementMode::CrossingRuns) {
        interior_crossing_nodes(&edges, intersection_count, &endpoint_nodes, entities)
    } else {
        HashSet::new()
    };
    arrangement_retain_cycle_edges(&mut edges, nodes.len(), &work.arrangement, ctx)?;
    let mut crossing_joins = HashSet::new();
    for node in crossing_nodes {
        let mut incident = edges.iter().filter(|edge| edge.nodes.contains(&node));
        if matches!(
            (incident.next(), incident.next(), incident.next()),
            (Some(first), Some(second), None)
                if first.boundary.entity == second.boundary.entity
                    && first.coincident.is_empty() && second.coincident.is_empty()
        ) {
            crossing_joins.insert(node);
        }
    }
    if work.arrangement.exhausted() {
        work.arrangement_skipped.set(true);
        return Ok(None);
    }
    // Two edges close a face: a circle split at two nodes, or a lens.
    if edges.len() < 2 {
        return Ok(None);
    }
    let mut edge_pieces = Vec::new();
    for edge in &edges {
        let Some(pieces) = arrangement_edge_pieces(edge, entities, tolerance, work, ctx)? else {
            return Ok(None);
        };
        edge_pieces.push(pieces);
    }
    let mut edge_bounds = Vec::with_capacity(edge_pieces.len());
    let mut edge_bound_opts = Vec::with_capacity(edge_pieces.len());
    for pieces in &edge_pieces {
        let bounds = geometric!(certified_pieces_bounds(pieces));
        edge_bound_opts.push(Some(bounds));
        edge_bounds.push(bounds);
    }
    let mut edge_pairs = sweep_candidate_pairs(&edge_bound_opts, 0.0);
    let mut incident_by_node = FastMap::<usize, Vec<usize>>::default();
    for (edge_index, edge) in edges.iter().enumerate() {
        for node in edge.nodes {
            incident_by_node.entry(node).or_default().push(edge_index);
        }
    }
    for members in incident_by_node.values() {
        for (i, &left) in members.iter().enumerate() {
            for &right in &members[i + 1..] {
                let pair = if left < right {
                    (left, right)
                } else {
                    (right, left)
                };
                edge_pairs.push(pair);
            }
        }
    }
    edge_pairs.sort_unstable();
    edge_pairs.dedup();
    for (left_index, right_index) in edge_pairs {
        let left = &edges[left_index];
        let right = &edges[right_index];
        let mut shared_nodes = [0; 2];
        let mut shared_count = 0;
        for node in left.nodes {
            if right.nodes.contains(&node) {
                shared_nodes[shared_count] = node;
                shared_count += 1;
            }
        }
        if shared_count != 0 {
            if !arrangement_edges_meet_only_at_nodes(
                left,
                right,
                &entity_map,
                &nodes,
                &shared_nodes[..shared_count],
                tolerance,
            ) {
                return Ok(None);
            }
            continue;
        }
        let left_bounds = edge_bounds[left_index];
        let right_bounds = edge_bounds[right_index];
        if left_bounds[1].u < right_bounds[0].u
            || right_bounds[1].u < left_bounds[0].u
            || left_bounds[1].v < right_bounds[0].v
            || right_bounds[1].v < left_bounds[0].v
        {
            continue;
        }
        if !certified_pieces_separated(&edge_pieces[left_index], &edge_pieces[right_index])
            && !arrangement_edges_meet_only_at_nodes(
                left,
                right,
                &entity_map,
                &nodes,
                &[],
                tolerance,
            )
        {
            return Ok(None);
        }
    }
    let mut outgoing = ctx.alloc_filled(
        nodes.len(),
        Vec::<(usize, bool, f64)>::new(),
        "f3d_arrangement_outgoing",
    )?;
    let mut departures = ctx.alloc_filled(
        nodes.len(),
        Vec::<Departure>::new(),
        "f3d_arrangement_departures",
    )?;
    for (edge_index, edge) in edges.iter().enumerate() {
        for reverse in [false, true] {
            let node = edge.nodes[usize::from(reverse)];
            let departure = geometric!(arrangement_departure(edge, reverse, entities));
            outgoing[node].push((edge_index, reverse, departure.angle));
            departures[node].push(departure);
        }
    }
    if edges
        .iter()
        .any(|edge| edge.nodes.iter().any(|node| outgoing[*node].len() < 2))
    {
        return Ok(None);
    }
    for (uses, departures) in outgoing.iter_mut().zip(departures.iter()) {
        let mut order = (0..uses.len()).collect::<Vec<_>>();
        if !order_departures(&mut order, departures, tolerance) {
            return Ok(None);
        }
        let sorted = order.iter().map(|index| uses[*index]).collect::<Vec<_>>();
        *uses = sorted;
    }
    let mut component = ctx.alloc_filled(nodes.len(), usize::MAX, "f3d arrangement components")?;
    let mut component_roots = Vec::new();
    for root in 0..nodes.len() {
        if component[root] != usize::MAX || outgoing[root].is_empty() {
            continue;
        }
        component[root] = root;
        component_roots.push(root);
        let mut pending = vec![root];
        while let Some(node) = pending.pop() {
            for (edge_index, reverse, _) in &outgoing[node] {
                let next = edges[*edge_index].nodes[usize::from(!*reverse)];
                if component[next] == usize::MAX {
                    component[next] = root;
                    pending.push(next);
                }
            }
        }
    }
    let mut edge_boxes = Vec::new();
    for (edge, certified) in edges.iter().zip(&edge_bounds) {
        edge_boxes.push(geometric!(arrangement_edge_box(edge, entities, *certified)));
    }
    let mut visited = ctx.alloc_filled(edges.len(), [false; 2], "f3d arrangement edge visits")?;
    let mut faces = Vec::new();
    let mut face_components = Vec::new();
    let mut outer_walks = Vec::new();
    for edge_index in 0..edges.len() {
        for reversed in [false, true] {
            if visited[edge_index][usize::from(reversed)] {
                continue;
            }
            let start = (edge_index, reversed);
            let mut current = start;
            let mut boundary = Vec::new();
            let mut boundary_entities = Vec::new();
            let mut runs = Vec::<ArrangementFragment>::new();
            let mut polyline = Vec::new();
            let mut pieces = Vec::new();
            let mut bounds = None::<[Point2; 2]>;
            loop {
                let (index, reverse) = current;
                if visited[index][usize::from(reverse)] {
                    if current != start {
                        return Ok(None);
                    }
                    break;
                }
                visited[index][usize::from(reverse)] = true;
                let edge = &edges[index];
                let [low, high] = edge_boxes[index];
                bounds = Some(bounds.map_or([low, high], |[face_low, face_high]| {
                    [
                        Point2::new(face_low.u.min(low.u), face_low.v.min(low.v)),
                        Point2::new(face_high.u.max(high.u), face_high.v.max(high.v)),
                    ]
                }));
                let mut use_ = edge.boundary.clone();
                if reverse {
                    use_.reversed = !use_.reversed;
                }
                let joint = edge.nodes[usize::from(reverse)];
                let coincident =
                    edge.coincident
                        .iter()
                        .map(|other| crate::design::sketches::SketchEntityUse {
                            entity: other.entity.clone(),
                            reversed: other.reversed != reverse,
                        });
                let range = Some(use_.parameter_range.endpoints());
                match runs.last_mut() {
                    Some(run)
                        if synthetic_nodes.contains(&joint) && run.curve.entity == use_.entity =>
                    {
                        for other in coincident {
                            if !merge_coincident(&mut run.coincident, other) {
                                return Ok(None);
                            }
                        }
                        run.range =
                            ArrangementFragment::joined_range(run.range, range, use_.reversed);
                    }
                    _ => runs.push(ArrangementFragment {
                        crossing_join: crossing_joins.contains(&joint),
                        curve: crate::design::sketches::SketchEntityUse {
                            entity: use_.entity.clone(),
                            reversed: use_.reversed,
                        },
                        coincident: coincident.collect(),
                        range,
                        joint_curves: outgoing[joint]
                            .iter()
                            .flat_map(|(edge, _, _)| {
                                std::iter::once(&edges[*edge].boundary.entity).chain(
                                    edges[*edge].coincident.iter().map(|other| &other.entity),
                                )
                            })
                            .cloned()
                            .collect(),
                    }),
                }
                boundary.push(use_);
                boundary_entities.push(edge.entity);
                if reverse {
                    for point in edge.polyline.iter().rev().take(edge.polyline.len() - 1) {
                        polyline.push(*point);
                    }
                    pieces.extend(
                        edge_pieces[index]
                            .iter()
                            .rev()
                            .map(CertifiedPiece::reversed),
                    );
                } else {
                    for point in edge.polyline.iter().take(edge.polyline.len() - 1) {
                        polyline.push(*point);
                    }
                    pieces.extend(edge_pieces[index].iter().copied());
                }
                let destination = edge.nodes[usize::from(!reverse)];
                let uses = &outgoing[destination];
                let twin = geometric!(uses.iter().position(|(candidate, candidate_reverse, _)| {
                    *candidate == index && *candidate_reverse != reverse
                }));
                let next = uses[(twin + uses.len() - 1) % uses.len()];
                current = (next.0, next.1);
            }
            if runs.len() > 1
                && runs.first().map(|run| &run.curve.entity)
                    == runs.last().map(|run| &run.curve.entity)
                && synthetic_nodes.contains(&edges[edge_index].nodes[usize::from(reversed)])
            {
                if let Some(last) = runs.pop() {
                    runs[0].crossing_join = last.crossing_join;
                    for other in last.coincident {
                        if !merge_coincident(&mut runs[0].coincident, other) {
                            return Ok(None);
                        }
                    }
                    runs[0].range = ArrangementFragment::joined_range(
                        last.range,
                        runs[0].range,
                        runs[0].curve.reversed,
                    );
                    runs[0].joint_curves = last.joint_curves;
                }
            }
            let ring = ArrangementRing {
                boundary,
                fragments: runs,
            };
            if polyline.len() < 3 {
                continue;
            }
            let own = component[edges[edge_index].nodes[0]];
            let area = signed_polygon_area(&polyline);
            if area > tolerance * tolerance {
                faces.push(SketchArrangementFace {
                    ring,
                    boundary_entities,
                    polyline,
                    holes: Some(Vec::new()),
                    excluded_island: ExcludedIsland::Absent,
                    pieces,
                    bounds: geometric!(bounds),
                });
                face_components.push(own);
            } else if area < -(tolerance * tolerance) {
                outer_walks.push((own, ring));
            }
        }
    }
    let mut component_nodes = HashMap::<usize, Vec<Point2>>::new();
    for (node, owner) in component.iter().enumerate() {
        if *owner != usize::MAX {
            component_nodes.entry(*owner).or_default().push(nodes[node]);
        }
    }
    for root in &component_roots {
        let members = geometric!(component_nodes.get(root));
        let mut containers = Vec::new();
        let mut undecided = Vec::new();
        for (index, face) in faces.iter().enumerate() {
            if face_components[index] == *root {
                continue;
            }
            match face.holds_component(members, tolerance) {
                Some(true) => containers.push(index),
                Some(false) => {}
                None => undecided.push(index),
            }
        }
        // Containers nest, and the innermost lies inside every other one.
        let mut innermost = Vec::new();
        for candidate in &containers {
            let inner = geometric!(component_nodes.get(&face_components[*candidate]));
            let mut inside_every = Some(true);
            for other in containers.iter().filter(|other| *other != candidate) {
                match faces[*other].holds_component(inner, tolerance) {
                    Some(true) => {}
                    Some(false) => {
                        inside_every = Some(false);
                        break;
                    }
                    None => inside_every = None,
                }
            }
            match inside_every {
                Some(true) => innermost.push(*candidate),
                Some(false) => {}
                None => undecided.push(*candidate),
            }
        }
        let container = match innermost.as_slice() {
            [only] if undecided.is_empty() => Some(*only),
            _ => None,
        };
        if containers.is_empty() && undecided.is_empty() {
            continue;
        }
        let mut walks = outer_walks.iter().filter(|(own, _)| own == root);
        let walk = walks
            .next()
            .filter(|_| walks.next().is_none())
            .map(|(_, walk)| walk.clone());
        match (container, walk) {
            (Some(container), Some(walk)) => {
                if let Some(holes) = faces[container].holes.as_mut() {
                    holes.push(walk);
                }
            }
            (container, walk) => {
                let unwalked = walk.is_none();
                for (index, face) in faces.iter_mut().enumerate() {
                    let holds = match container {
                        Some(container) => index == container,
                        None => containers.contains(&index) || undecided.contains(&index),
                    };
                    if holds || (unwalked && face_components[index] == *root) {
                        face.holes = None;
                    }
                }
            }
        }
    }
    if all_curves || sketch.profiles.is_empty() {
        let outside = work
            .sketch_members(sketch, entities)
            .into_iter()
            .filter(|entity| !entity.construction && !arrangement_family(entity))
            .map(outside_curve_bounds)
            .collect::<Vec<_>>();
        let mut relations = faces
            .iter()
            .map(|_| ExcludedIsland::Absent)
            .collect::<Vec<_>>();
        for bounds in &outside {
            let sides = faces
                .iter()
                .map(|face| excluded_side(face, *bounds, tolerance))
                .collect::<Vec<_>>();
            for (relation, island) in relations.iter_mut().zip(excluded_islands(&faces, &sides)) {
                *relation = (*relation).max(island);
            }
        }
        for (face, relation) in faces.iter_mut().zip(relations) {
            face.excluded_island = relation;
        }
    }
    Ok((!faces.is_empty()).then_some(faces))
}

/// The direction in which an arrangement edge leaves a node, and its signed
/// curvature there, positive when it turns left.
#[derive(Clone, Copy)]
struct Departure {
    angle: f64,
    curvature: DepartureCurvature,
}

#[derive(Clone, Copy)]
enum DepartureCurvature {
    /// The signed curvature in inverse millimetres.
    Exact(f64),
    /// The sign of the curvature: -1, 0, or 1.
    Sign(f64),
    /// The departure is the direction of the polyline's first chord.
    Unknown,
}

impl DepartureCurvature {
    fn sign(self) -> Option<f64> {
        match self {
            Self::Exact(curvature) => Some(if curvature == 0.0 {
                0.0
            } else {
                curvature.signum()
            }),
            Self::Sign(sign) => Some(sign),
            Self::Unknown => None,
        }
    }
}

/// How `edge` leaves its start node, or its end node when `reverse`. A line
/// leaves along its direction with curvature zero, a circular arc along its
/// tangent with curvature `1 / r` signed by its turn, and a clamped NURBS end
/// along its first nonzero control leg with the sign of its first turn. An
/// ellipse leaves along its tangent with its curvature.
/// Another edge leaves along the first chord of its polyline with an unknown
/// curvature. `None` when the edge has no polyline step.
fn arrangement_departure(
    edge: &SketchArrangementEdge,
    reverse: bool,
    entities: &[crate::design::sketches::SketchEntity],
) -> Option<Departure> {
    let polyline = &edge.polyline;
    let (from, to) = if reverse {
        (
            *polyline.last()?,
            *polyline.get(polyline.len().checked_sub(2)?)?,
        )
    } else {
        (*polyline.first()?, *polyline.get(1)?)
    };
    let chord = (to.u - from.u, to.v - from.v);
    let chord_departure = Departure {
        angle: chord.1.atan2(chord.0),
        curvature: DepartureCurvature::Unknown,
    };
    let entity = entities.get(edge.entity)?;
    match &entity.geometry {
        SketchGeometry::Curve(PlanarCurve::Line { .. }) => Some(Departure {
            angle: chord_departure.angle,
            curvature: DepartureCurvature::Exact(0.0),
        }),
        SketchGeometry::Curve(
            PlanarCurve::Circle { center, radius } | PlanarCurve::Arc { center, radius, .. },
        ) => {
            let center = center.get();
            let radial = (from.u - center.u, from.v - center.v);
            let counterclockwise = (-radial.1, radial.0);
            let turns_left = counterclockwise.0 * chord.0 + counterclockwise.1 * chord.1 > 0.0;
            let (u, v) = if turns_left {
                counterclockwise
            } else {
                (-counterclockwise.0, -counterclockwise.1)
            };
            let curvature = 1.0 / radius.get();
            Some(Departure {
                angle: v.atan2(u),
                curvature: DepartureCurvature::Exact(if turns_left {
                    curvature
                } else {
                    -curvature
                }),
            })
        }
        SketchGeometry::Curve(PlanarCurve::Nurbs(curve)) => {
            let forward_t = reverse == edge.boundary.reversed;
            if let Some((angle, curvature)) = nurbs_intersections::nurbs_departure_at(
                curve,
                edge.boundary.parameter_range.endpoints(),
                forward_t,
            ) {
                return Some(Departure {
                    angle,
                    curvature: curvature
                        .map_or(DepartureCurvature::Sign(0.0), DepartureCurvature::Exact),
                });
            }
            Some(nurbs_departure(curve, forward_t).unwrap_or(chord_departure))
        }
        SketchGeometry::Curve(PlanarCurve::Ellipse { .. }) => {
            let (angle, curvature) = EllipseArc::of(&entity.geometry)?
                .part(edge.boundary.parameter_range.endpoints())
                .ray(reverse == edge.boundary.reversed);
            Some(Departure {
                angle,
                curvature: DepartureCurvature::Exact(curvature),
            })
        }
        _ => Some(chord_departure),
    }
}

/// How a clamped NURBS leaves its start, or its end: along its first nonzero
/// control leg, with the sign of the turn to the first later leg that is not
/// parallel to it. `None` when that end is not clamped, a weight is not
/// positive, or every leg is zero.
fn nurbs_departure(
    curve: &cadmpeg_ir::geometry::pcurve::PcurveNurbs,
    at_start: bool,
) -> Option<Departure> {
    if curve
        .weights()
        .is_some_and(|weights| weights.iter().any(|weight| weight.get() <= 0.0))
    {
        return None;
    }
    let degree = usize::try_from(curve.degree()).ok()?;
    let knots = curve.knots().as_slice();
    let end = if at_start {
        knots.get(..=degree)?
    } else {
        knots.get(knots.len().checked_sub(degree + 1)?..)?
    };
    if end.iter().any(|knot| *knot != end[0]) {
        return None;
    }
    let mut points = curve
        .control_points()
        .into_iter()
        .map(cadmpeg_ir::units::FinitePoint2::get)
        .collect::<Vec<_>>();
    if !at_start {
        points.reverse();
    }
    let mut legs = points
        .windows(2)
        .map(|pair| (pair[1].u - pair[0].u, pair[1].v - pair[0].v))
        .filter(|leg| leg.0 != 0.0 || leg.1 != 0.0);
    let leg = legs.next()?;
    let turn = legs
        .map(|next| leg.0 * next.1 - leg.1 * next.0)
        .find(|cross| *cross != 0.0)
        .map_or(0.0, f64::signum);
    Some(Departure {
        angle: leg.1.atan2(leg.0),
        curvature: DepartureCurvature::Sign(turn),
    })
}

/// Order `order`, indices into `departures`, counterclockwise around their
/// node. A departure's key is its angle, plus half the turn of an exact
/// curvature over `tolerance`, where it leaves the node's ball. The cyclic
/// order starts after the widest gap between keys, so no group straddles
/// the start. Neighbours whose keys or tangent angles are equal form a
/// group, and groups order by increasing signed curvature. Two departures need no order. `false` when a departure along a
/// polyline chord meets more than one other edge, or when a group with the
/// same key cannot be ordered.
fn order_departures(order: &mut [usize], departures: &[Departure], tolerance: f64) -> bool {
    let key = |index: usize| {
        let departure = departures[index];
        match departure.curvature {
            DepartureCurvature::Exact(curvature) => departure.angle + curvature * tolerance / 2.0,
            DepartureCurvature::Sign(_) | DepartureCurvature::Unknown => departure.angle,
        }
    };
    order.sort_by(|left, right| key(*left).total_cmp(&key(*right)));
    let count = order.len();
    if count <= 2 {
        return true;
    }
    if order
        .iter()
        .any(|index| matches!(departures[*index].curvature, DepartureCurvature::Unknown))
    {
        return false;
    }
    let gap = |position: usize| {
        let next = (position + 1) % count;
        let mut gap = key(order[next]) - key(order[position]);
        if next == 0 {
            gap += std::f64::consts::TAU;
        }
        gap
    };
    let Some(widest) = (0..count).max_by(|left, right| gap(*left).total_cmp(&gap(*right))) else {
        return false;
    };
    order.rotate_left((widest + 1) % count);
    let mut keys = Vec::<(f64, f64)>::with_capacity(count);
    let mut turns = 0.0;
    for index in order.iter() {
        if keys
            .last()
            .is_some_and(|previous| key(*index) + turns < previous.0)
        {
            turns += std::f64::consts::TAU;
        }
        keys.push((key(*index) + turns, departures[*index].angle + turns));
    }
    let tied = |left: (f64, f64), right: (f64, f64)| {
        right.0 - left.0 <= ARRANGEMENT_TANGENT_TOLERANCE
            || (right.1 - left.1).abs() <= ARRANGEMENT_TANGENT_TOLERANCE
    };
    let mut start = 0;
    while start < count {
        let mut end = start + 1;
        while end < count && tied(keys[end - 1], keys[end]) {
            end += 1;
        }
        if end - start > 1 && !order_by_curvature(&mut order[start..end], departures) {
            return false;
        }
        start = end;
    }
    true
}

/// Order a group of departures with the same tangent by increasing signed
/// curvature. `false` when two of them cannot be told apart.
fn order_by_curvature(group: &mut [usize], departures: &[Departure]) -> bool {
    let exact = group
        .iter()
        .map(|index| match departures[*index].curvature {
            DepartureCurvature::Exact(curvature) => Some(curvature),
            DepartureCurvature::Sign(_) | DepartureCurvature::Unknown => None,
        })
        .collect::<Option<Vec<_>>>();
    if let Some(mut curvatures) = exact {
        let mut pairs = group
            .iter()
            .copied()
            .zip(curvatures.drain(..))
            .collect::<Vec<_>>();
        pairs.sort_by(|left, right| left.1.total_cmp(&right.1));
        if pairs
            .windows(2)
            .any(|pair| pair[1].1 - pair[0].1 <= ARRANGEMENT_CURVATURE_TOLERANCE)
        {
            return false;
        }
        for (slot, (index, _)) in group.iter_mut().zip(pairs) {
            *slot = index;
        }
        return true;
    }
    let signs = group
        .iter()
        .map(|index| departures[*index].curvature.sign())
        .collect::<Option<Vec<_>>>();
    let Some(signs) = signs else {
        return false;
    };
    let mut pairs = group.iter().copied().zip(signs).collect::<Vec<_>>();
    pairs.sort_by(|left, right| left.1.total_cmp(&right.1));
    if pairs.windows(2).any(|pair| pair[1].1 <= pair[0].1) {
        return false;
    }
    for (slot, (index, _)) in group.iter_mut().zip(pairs) {
        *slot = index;
    }
    true
}

/// The lowest and highest corners of a box that holds `edge`: its end
/// points for a line, its end points and the axis extremes inside its swept
/// angle for a circular arc, and the `certified` tube bounds otherwise.
fn arrangement_edge_box(
    edge: &SketchArrangementEdge,
    entities: &[crate::design::sketches::SketchEntity],
    certified: [Point2; 2],
) -> Option<[Point2; 2]> {
    let entity = entities.get(edge.entity)?;
    match &entity.geometry {
        SketchGeometry::Curve(PlanarCurve::Line { .. }) => {
            polyline_bounds(&[*edge.polyline.first()?, *edge.polyline.last()?])
        }
        SketchGeometry::Curve(
            PlanarCurve::Circle { center, radius } | PlanarCurve::Arc { center, radius, .. },
        ) => {
            let [start, end] = edge.boundary.parameter_range.endpoints();
            let (low, high) = (start.min(end), start.max(end));
            let quarter = std::f64::consts::FRAC_PI_2;
            let first = (low / quarter).ceil();
            let last = (high / quarter).floor();
            if !(first.is_finite() && last.is_finite()) || last - first > 8.0 {
                return Some(certified);
            }
            let mut angles = vec![start, end];
            let mut step = first;
            while step <= last {
                angles.push(step * quarter);
                step += 1.0;
            }
            let center = center.get();
            let points = angles
                .into_iter()
                .map(|angle| {
                    Point2::new(
                        center.u + radius.get() * angle.cos(),
                        center.v + radius.get() * angle.sin(),
                    )
                })
                .collect::<Vec<_>>();
            polyline_bounds(&points)
        }
        _ => Some(certified),
    }
}

/// Add `other` to the coincident curves of a fragment. `false` when the
/// fragment already holds the curve in the other direction.
fn merge_coincident(
    coincident: &mut Vec<crate::design::sketches::SketchEntityUse>,
    other: crate::design::sketches::SketchEntityUse,
) -> bool {
    match coincident.iter().find(|use_| use_.entity == other.entity) {
        Some(held) => held.reversed == other.reversed,
        None => {
            coincident.push(other);
            true
        }
    }
}

fn arrangement_edges_meet_only_at_nodes(
    left: &SketchArrangementEdge,
    right: &SketchArrangementEdge,
    entities: &FastMap<
        &cadmpeg_ir::design::ids::SketchEntityId,
        &crate::design::sketches::SketchEntity,
    >,
    nodes: &[Point2],
    shared_nodes: &[usize],
    tolerance: f64,
) -> bool {
    if arrangement_line_nurbs_meet_only_at_endpoint(
        left,
        right,
        entities,
        nodes,
        shared_nodes,
        tolerance,
    ) || arrangement_line_nurbs_meet_only_at_endpoint(
        right,
        left,
        entities,
        nodes,
        shared_nodes,
        tolerance,
    ) {
        return true;
    }
    if arrangement_arc_nurbs_meet_only_at_endpoint(
        left,
        right,
        entities,
        nodes,
        shared_nodes,
        tolerance,
    ) || arrangement_arc_nurbs_meet_only_at_endpoint(
        right,
        left,
        entities,
        nodes,
        shared_nodes,
        tolerance,
    ) {
        return true;
    }
    if left.boundary.entity == right.boundary.entity
        && entities.get(&left.boundary.entity).is_some_and(|entity| {
            matches!(
                &entity.geometry,
                SketchGeometry::Curve(PlanarCurve::Line { .. })
            )
        })
    {
        let left = left.boundary.parameter_range.endpoints();
        let right = right.boundary.parameter_range.endpoints();
        return left[0].max(left[1]) <= right[0].min(right[1])
            || right[0].max(right[1]) <= left[0].min(left[1]);
    }
    if let Some(nurbs_result) = arrangement_nurbs_edges_meet_only_at_nodes(
        left,
        right,
        entities,
        nodes,
        shared_nodes,
        tolerance,
    ) {
        return nurbs_result;
    }
    let Some(left_segment) = arrangement_analytic_segment_mapped(left, entities) else {
        return false;
    };
    let Some(right_segment) = arrangement_analytic_segment_mapped(right, entities) else {
        return false;
    };
    if let Some(overlap) = collinear_line_segments(&left_segment, &right_segment, tolerance) {
        return overlap <= tolerance;
    }
    if let (
        ProfileBoundarySegment::Arc {
            center: left_center,
            radius: left_radius,
            start_angle: left_start,
            end_angle: left_end,
            ..
        },
        ProfileBoundarySegment::Arc {
            center: right_center,
            radius: right_radius,
            start_angle: right_start,
            end_angle: right_end,
            ..
        },
    ) = (&left_segment, &right_segment)
    {
        if left_center == right_center && left_radius == right_radius {
            let strictly_inside = |angle: f64, start: f64, end: f64| {
                angle_strictly_inside_arc(angle, start, end, left_radius.get(), tolerance)
            };
            return !strictly_inside(*left_start, *right_start, *right_end)
                && !strictly_inside(*left_end, *right_start, *right_end)
                && !strictly_inside(*right_start, *left_start, *left_end)
                && !strictly_inside(*right_end, *left_start, *left_end);
        }
    }
    analytic_segment_intersections(&left_segment, &right_segment).is_some_and(|intersections| {
        intersections.iter().flatten().all(|intersection| {
            shared_nodes
                .iter()
                .any(|node| point_distance(*intersection, nodes[*node]) <= tolerance)
        })
    })
}

fn arrangement_nurbs_edges_meet_only_at_nodes(
    left: &SketchArrangementEdge,
    right: &SketchArrangementEdge,
    entities: &FastMap<
        &cadmpeg_ir::design::ids::SketchEntityId,
        &crate::design::sketches::SketchEntity,
    >,
    nodes: &[Point2],
    shared_nodes: &[usize],
    tolerance: f64,
) -> Option<bool> {
    let left_entity = entities.get(&left.boundary.entity).copied()?;
    let right_entity = entities.get(&right.boundary.entity).copied()?;
    let left_range = left.boundary.parameter_range.endpoints();
    let right_range = right.boundary.parameter_range.endpoints();
    if left.boundary.entity == right.boundary.entity
        && matches!(
            &left_entity.geometry,
            SketchGeometry::Curve(PlanarCurve::Nurbs(_) | PlanarCurve::Ellipse { .. })
        )
        && (left_range[0].max(left_range[1]) <= right_range[0].min(right_range[1])
            || right_range[0].max(right_range[1]) <= left_range[0].min(left_range[1]))
    {
        return Some(true);
    }
    // The spans of a NURBS or an elliptical edge, and the part of these spans
    // that the edge takes.
    let edge_spans = |geometry: &SketchGeometry, range: [f64; 2]| match geometry {
        SketchGeometry::Curve(PlanarCurve::Nurbs(curve)) => {
            Some((nurbs_intersections::NurbsSpans::build(curve), Some(range)))
        }
        _ => EllipseArc::of(geometry).map(|ellipse| (ellipse.part(range).spans(), None)),
    };
    let hits = match (
        edge_spans(&left_entity.geometry, left_range),
        edge_spans(&right_entity.geometry, right_range),
    ) {
        (Some((left_spans, left_part)), Some((right_spans, right_part))) => {
            let (Some(left_spans), Some(right_spans)) = (left_spans, right_spans) else {
                return Some(false);
            };
            nurbs_intersections::nurbs_nurbs_intersections(
                &left_spans,
                left_part,
                &right_spans,
                right_part,
                tolerance,
            )
        }
        (Some((spans, part)), None) => {
            let (Some(segment), Some(spans)) =
                (arrangement_analytic_segment_mapped(right, entities), spans)
            else {
                return Some(false);
            };
            nurbs_intersections::nurbs_analytic_intersections(&spans, part, &segment, tolerance)
        }
        (None, Some((spans, part))) => {
            let (Some(segment), Some(spans)) =
                (arrangement_analytic_segment_mapped(left, entities), spans)
            else {
                return Some(false);
            };
            nurbs_intersections::nurbs_analytic_intersections(&spans, part, &segment, tolerance)
        }
        (None, None) => return None,
    };
    let Some(hits) = hits else {
        return Some(false);
    };
    Some(hits.iter().all(|intersection| {
        shared_nodes
            .iter()
            .any(|node| point_distance(*intersection, nodes[*node]) <= 2.0 * tolerance)
    }))
}

/// Whether `angle` lies strictly inside the directed arc from `start` to `end`
/// on a circle of radius `radius`, with `tolerance` a length on that circle.
///
/// The arc's length is positive and finite: a sketch circle or arc has a
/// positive finite radius and a parameter range with distinct finite
/// endpoints. An arc no longer than twice the tolerance has no strict
/// interior, because every point of it is then within `tolerance` of an
/// endpoint; that is the state the arc-length fraction has no answer for, and
/// it is answered here rather than capped.
fn angle_strictly_inside_arc(
    angle: f64,
    start: f64,
    end: f64,
    radius: f64,
    tolerance: f64,
) -> bool {
    let arc_length = radius * (end - start).abs();
    if arc_length <= 2.0 * tolerance {
        return false;
    }
    let parameter_tolerance = tolerance / arc_length;
    directed_angle_parameter(angle, start, end).is_some_and(|parameter| {
        parameter > parameter_tolerance && parameter < 1.0 - parameter_tolerance
    })
}

fn arrangement_arc_nurbs_meet_only_at_endpoint(
    arc: &SketchArrangementEdge,
    nurbs: &SketchArrangementEdge,
    entities: &FastMap<
        &cadmpeg_ir::design::ids::SketchEntityId,
        &crate::design::sketches::SketchEntity,
    >,
    nodes: &[Point2],
    shared_nodes: &[usize],
    tolerance: f64,
) -> bool {
    if shared_nodes.len() != 1 {
        return false;
    }
    let Some(arc_entity) = entities.get(&arc.boundary.entity).copied() else {
        return false;
    };
    let Some(nurbs_entity) = entities.get(&nurbs.boundary.entity).copied() else {
        return false;
    };
    let (center, radius) = match arc_entity.geometry {
        SketchGeometry::Curve(
            PlanarCurve::Circle { center, radius } | PlanarCurve::Arc { center, radius, .. },
        ) => (center.get(), radius.get()),
        _ => return false,
    };
    let SketchGeometry::Curve(PlanarCurve::Nurbs(curve)) = &nurbs_entity.geometry else {
        return false;
    };
    if curve.periodic() {
        return false;
    }
    let shared = nodes[shared_nodes[0]];
    if shared.u < center.u - radius - tolerance
        || shared.u > center.u + radius + tolerance
        || shared.v < center.v - radius - tolerance
        || shared.v > center.v + radius + tolerance
    {
        return false;
    }
    if curve
        .weights()
        .is_some_and(|weights| weights.iter().any(|weight| weight.get() <= 0.0))
        || sketch_geometry_parameter_range(&nurbs_entity.geometry)
            != Some(nurbs.boundary.parameter_range.endpoints())
    {
        return false;
    }
    if (point_distance(center, shared) - radius).abs() > tolerance {
        return false;
    }
    let first_shared = point_distance(curve.control_points()[0].get(), shared) <= tolerance;
    let last_shared = curve
        .control_points()
        .last()
        .is_some_and(|point| point_distance(point.get(), shared) <= tolerance);
    if first_shared == last_shared {
        return false;
    }
    let endpoint = if first_shared {
        0
    } else {
        curve.pole_rows().count() - 1
    };
    let normal = Point2::new(shared.u - center.u, shared.v - center.v);
    let support = |point: Point2| normal.u * (point.u - shared.u) + normal.v * (point.v - shared.v);
    let threshold = tolerance * radius;
    support(curve.control_points()[endpoint].get()).abs() <= threshold
        && (curve
            .control_points()
            .iter()
            .enumerate()
            .filter(|(index, _)| *index != endpoint)
            .all(|(_, point)| support(point.get()) > threshold)
            || curve
                .control_points()
                .iter()
                .enumerate()
                .filter(|(index, _)| *index != endpoint)
                .all(|(_, point)| point_distance(center, point.get()) < radius - tolerance))
}

fn arrangement_line_nurbs_meet_only_at_endpoint(
    line: &SketchArrangementEdge,
    nurbs: &SketchArrangementEdge,
    entities: &FastMap<
        &cadmpeg_ir::design::ids::SketchEntityId,
        &crate::design::sketches::SketchEntity,
    >,
    nodes: &[Point2],
    shared_nodes: &[usize],
    tolerance: f64,
) -> bool {
    if shared_nodes.len() != 1 {
        return false;
    }
    let Some(line_entity) = entities.get(&line.boundary.entity).copied() else {
        return false;
    };
    let Some(nurbs_entity) = entities.get(&nurbs.boundary.entity).copied() else {
        return false;
    };
    let SketchGeometry::Curve(PlanarCurve::Line { start, end }) = line_entity.geometry else {
        return false;
    };
    let (start, end) = (start.get(), end.get());
    let SketchGeometry::Curve(PlanarCurve::Nurbs(curve)) = &nurbs_entity.geometry else {
        return false;
    };
    if curve.periodic() {
        return false;
    }
    let shared = nodes[shared_nodes[0]];
    if shared.u < start.u.min(end.u) - tolerance
        || shared.u > start.u.max(end.u) + tolerance
        || shared.v < start.v.min(end.v) - tolerance
        || shared.v > start.v.max(end.v) + tolerance
    {
        return false;
    }
    if curve
        .weights()
        .is_some_and(|weights| weights.iter().any(|weight| weight.get() <= 0.0))
    {
        return false;
    }
    let Some(domain) = sketch_geometry_parameter_range(&nurbs_entity.geometry) else {
        return false;
    };
    if nurbs.boundary.parameter_range.endpoints() != domain {
        return false;
    }
    let control_points = curve.pole_rows().raw_points();
    let first_shared = point_distance(control_points[0], shared) <= tolerance;
    let last_shared = control_points
        .last()
        .is_some_and(|point| point_distance(*point, shared) <= tolerance);
    if first_shared == last_shared {
        return false;
    }
    let direction = Point2::new(end.u - start.u, end.v - start.v);
    let line_length = point_distance(start, end);
    if line_length <= tolerance {
        return false;
    }
    let side =
        |point: Point2| direction.u * (point.v - start.v) - direction.v * (point.u - start.u);
    let endpoint = if first_shared {
        0
    } else {
        control_points.len() - 1
    };
    let threshold = tolerance * line_length;
    if side(control_points[endpoint]).abs() > threshold {
        return false;
    }
    let mut rest_min_u = f64::INFINITY;
    let mut rest_max_u = f64::NEG_INFINITY;
    let mut rest_min_v = f64::INFINITY;
    let mut rest_max_v = f64::NEG_INFINITY;
    for (idx, point) in control_points.iter().enumerate() {
        if idx != endpoint {
            rest_min_u = rest_min_u.min(point.u);
            rest_max_u = rest_max_u.max(point.u);
            rest_min_v = rest_min_v.min(point.v);
            rest_max_v = rest_max_v.max(point.v);
        }
    }
    let line_near = point_distance(start, shared).min(point_distance(end, shared));
    let other_end = if point_distance(start, shared) >= point_distance(end, shared) {
        start
    } else {
        end
    };
    if line_near <= tolerance
        && ((other_end.u > shared.u + tolerance && rest_max_u < shared.u - tolerance)
            || (other_end.u < shared.u - tolerance && rest_min_u > shared.u + tolerance)
            || (other_end.v > shared.v + tolerance && rest_max_v < shared.v - tolerance)
            || (other_end.v < shared.v - tolerance && rest_min_v > shared.v + tolerance))
    {
        return true;
    }
    let mut signs = control_points
        .iter()
        .enumerate()
        .filter(|(index, _)| *index != endpoint)
        .map(|(_, point)| side(*point));
    let Some(first_side) = signs.next() else {
        return false;
    };
    first_side.abs() > threshold
        && signs.all(|candidate| {
            candidate.abs() > threshold
                && candidate.is_sign_positive() == first_side.is_sign_positive()
        })
}

/// The overlap length of two line segments that lie on one line within
/// `tolerance`, or `None` when either segment is not a line or the lines
/// diverge by more than `tolerance`.
pub(super) fn collinear_line_segments(
    left: &ProfileBoundarySegment,
    right: &ProfileBoundarySegment,
    tolerance: f64,
) -> Option<f64> {
    let (
        ProfileBoundarySegment::Line { start: a, end: b },
        ProfileBoundarySegment::Line { start: c, end: d },
    ) = (left, right)
    else {
        return None;
    };
    let length = point_distance(*a, *b);
    if length <= tolerance {
        return None;
    }
    let direction = ((b.u - a.u) / length, (b.v - a.v) / length);
    let offset = |point: &Point2| {
        let (du, dv) = (point.u - a.u, point.v - a.v);
        (
            du * direction.0 + dv * direction.1,
            du * direction.1 - dv * direction.0,
        )
    };
    let (c_along, c_across) = offset(c);
    let (d_along, d_across) = offset(d);
    if c_across.abs() > tolerance || d_across.abs() > tolerance {
        return None;
    }
    Some(length.min(c_along.max(d_along)) - 0.0_f64.max(c_along.min(d_along)))
}

/// Angular tolerance in radians for treating an arc span as a full circle.
const FULL_CIRCLE_SPAN_TOLERANCE: f64 = 1.0e-9;

/// ULP multiplier for IEEE-754 rounding tolerance in segment touch recovery.
const ROUNDOFF_TOUCH_ULP_FACTOR: f64 = 128.0;

/// Return a single touch point when two analytic segments miss exact
/// intersection only by IEEE-754 rounding noise (capped at `tolerance`):
/// either a line–arc/circle tangency with a slightly negative discriminant, or
/// a non-collinear line–line endpoint landing just off the other segment.
pub(super) fn segment_roundoff_touch_point(
    left: &ProfileBoundarySegment,
    right: &ProfileBoundarySegment,
    tolerance: f64,
) -> Option<Point2> {
    if !tolerance.is_finite() || tolerance <= 0.0 {
        return None;
    }
    match (left, right) {
        (ProfileBoundarySegment::Line { start, end }, arc @ ProfileBoundarySegment::Arc { .. })
        | (arc @ ProfileBoundarySegment::Arc { .. }, ProfileBoundarySegment::Line { start, end }) =>
        {
            let ProfileBoundarySegment::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } = arc
            else {
                return None;
            };
            let r = radius.get();
            let dx = end.u - start.u;
            let dy = end.v - start.v;
            let len_sq = dx * dx + dy * dy;
            if len_sq == 0.0 || !len_sq.is_finite() {
                return None;
            }
            let scale = [r, center.u, center.v, start.u, start.v, end.u, end.v]
                .into_iter()
                .map(f64::abs)
                .fold(1.0_f64, f64::max);
            let eps = (ROUNDOFF_TOUCH_ULP_FACTOR * f64::EPSILON * scale).min(tolerance);
            let t = ((center.u - start.u) * dx + (center.v - start.v) * dy) / len_sq;
            if !(0.0..=1.0).contains(&t) {
                return None;
            }
            let point = Point2::new(start.u + t * dx, start.v + t * dy);
            if (point_distance(point, *center) - r).abs() > eps {
                return None;
            }
            let full_turn = (*end_angle - *start_angle).abs()
                >= std::f64::consts::TAU - FULL_CIRCLE_SPAN_TOLERANCE;
            if !full_turn {
                let angle = (point.v - center.v).atan2(point.u - center.u);
                directed_angle_parameter(angle, *start_angle, *end_angle)?;
            }
            Some(point)
        }
        (
            ProfileBoundarySegment::Line { start: a, end: b },
            ProfileBoundarySegment::Line { start: c, end: d },
        ) => {
            if collinear_line_segments(left, right, tolerance).is_some() {
                return None;
            }
            let scale = [a.u, a.v, b.u, b.v, c.u, c.v, d.u, d.v]
                .into_iter()
                .map(f64::abs)
                .fold(1.0_f64, f64::max);
            let eps = (ROUNDOFF_TOUCH_ULP_FACTOR * f64::EPSILON * scale).min(tolerance);
            for (pt, s0, s1) in [(*a, *c, *d), (*b, *c, *d), (*c, *a, *b), (*d, *a, *b)] {
                if point_segment_distance(pt, (s0, s1)) <= eps {
                    return Some(pt);
                }
            }
            None
        }
        _ => None,
    }
}

pub(super) fn analytic_segment_intersections(
    left: &ProfileBoundarySegment,
    right: &ProfileBoundarySegment,
) -> Option<[Option<Point2>; 2]> {
    match (left, right) {
        (
            ProfileBoundarySegment::Line { start: a, end: b },
            ProfileBoundarySegment::Line { start: c, end: d },
        ) => {
            let [parameter, other_parameter] =
                cadmpeg_ir::math::planar::line_line_parameters(*a, *b, *c, *d)?
                    .map(cadmpeg_ir::scalar::FiniteReal::get);
            if !(0.0..=1.0).contains(&parameter) || !(0.0..=1.0).contains(&other_parameter) {
                return Some([None; 2]);
            }
            Some([
                Some(Point2::new(
                    cadmpeg_ir::math::interpolate(a.u, b.u, parameter)?.get(),
                    cadmpeg_ir::math::interpolate(a.v, b.v, parameter)?.get(),
                )),
                None,
            ])
        }
        (ProfileBoundarySegment::Line { start, end }, arc @ ProfileBoundarySegment::Arc { .. })
        | (arc @ ProfileBoundarySegment::Arc { .. }, ProfileBoundarySegment::Line { start, end }) => {
            line_arc_intersection_points((*start, *end), arc)
        }
        (left @ ProfileBoundarySegment::Arc { .. }, right @ ProfileBoundarySegment::Arc { .. }) => {
            arc_intersection_points(left, right)
        }
    }
}

fn line_arc_intersection_points(
    (start, end): (Point2, Point2),
    arc: &ProfileBoundarySegment,
) -> Option<[Option<Point2>; 2]> {
    let ProfileBoundarySegment::Arc {
        center,
        radius,
        start_angle,
        end_angle,
    } = arc
    else {
        return None;
    };
    let radius = radius.get();
    let offset = Point2::new(start.u - center.u, start.v - center.v);
    if start == end {
        return Some([
            (offset.u.hypot(offset.v) == radius
                && directed_angle_parameter(offset.v.atan2(offset.u), *start_angle, *end_angle)
                    .is_some())
            .then_some(start),
            None,
        ]);
    }
    let mut points = [None; 2];
    let mut point_count = 0;
    let Some(parameters) =
        cadmpeg_ir::math::planar::line_circle_intersections(start, end, *center, radius)
    else {
        return Some(points);
    };
    // A segment end that is not finite has no distance to measure.
    let segment =
        cadmpeg_ir::units::FinitePoint2::new(start).zip(cadmpeg_ir::units::FinitePoint2::new(end));
    for (_, finite_point) in parameters {
        let point = finite_point.get();
        if segment.is_some_and(|(start, end)| {
            cadmpeg_ir::math::planar::point_segment_distance(finite_point, start, end)
                <= 128.0 * f64::EPSILON * radius
        }) {
            let radial = (point.u - center.u).hypot(point.v - center.v);
            if (radial - radius).abs() <= 128.0 * f64::EPSILON * radius
                && directed_angle_parameter(
                    (point.v - center.v).atan2(point.u - center.u),
                    *start_angle,
                    *end_angle,
                )
                .is_some()
                && !points.contains(&Some(point))
            {
                points[point_count] = Some(point);
                point_count += 1;
            }
        }
    }
    Some(points)
}

fn arc_intersection_points(
    left: &ProfileBoundarySegment,
    right: &ProfileBoundarySegment,
) -> Option<[Option<Point2>; 2]> {
    let ProfileBoundarySegment::Arc {
        center: lc,
        radius: lr,
        start_angle: ls,
        end_angle: le,
    } = left
    else {
        return None;
    };
    let ProfileBoundarySegment::Arc {
        center: rc,
        radius: rr,
        start_angle: rs,
        end_angle: re,
    } = right
    else {
        return None;
    };
    Some(
        cadmpeg_ir::math::planar::circle_intersections(*lc, lr.get(), *rc, rr.get())?.map(
            |point| {
                point
                    .map(cadmpeg_ir::units::FinitePoint2::get)
                    .filter(|point| {
                        directed_angle_parameter((point.v - lc.v).atan2(point.u - lc.u), *ls, *le)
                            .is_some()
                            && directed_angle_parameter(
                                (point.v - rc.v).atan2(point.u - rc.u),
                                *rs,
                                *re,
                            )
                            .is_some()
                    })
            },
        ),
    )
}

pub(super) fn arrangement_split_parameters_with_context(
    geometry: &crate::design::sketches::SketchGeometry,
    range: [f64; 2],
    nodes: &[Point2],
    tolerance: f64,
    _ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<f64>>, CodecError> {
    if let SketchGeometry::Curve(PlanarCurve::Nurbs(curve)) = geometry {
        return Ok(nurbs_intersections::split_parameters_for_nodes(
            curve, range, nodes, tolerance,
        ));
    }
    arrangement_split_parameters(geometry, range, nodes, tolerance)
}

fn arrangement_split_parameters(
    geometry: &crate::design::sketches::SketchGeometry,
    range: [f64; 2],
    nodes: &[Point2],
    tolerance: f64,
) -> Result<Option<Vec<f64>>, CodecError> {
    let mut parameters = Vec::new();
    parameters.extend(range);
    match geometry {
        SketchGeometry::Curve(PlanarCurve::Line { start, end }) => {
            if point_distance(start.get(), end.get()) <= tolerance {
                return Ok(None);
            }
            for point in nodes {
                let parameter = geometric!(cadmpeg_ir::math::planar::line_projection_parameter(
                    start.get(),
                    end.get(),
                    *point,
                ))
                .get();
                if parameter > 0.0
                    && parameter < 1.0
                    && point_segment_distance(*point, (start.get(), end.get())) <= tolerance
                {
                    parameters.push(parameter);
                }
            }
        }
        SketchGeometry::Curve(PlanarCurve::Arc { center, radius, .. }) => {
            for point in nodes {
                if (point_distance(*point, center.get()) - radius.get()).abs() > tolerance {
                    continue;
                }
                let angle = (point.v - center.v).atan2(point.u - center.u);
                if let Some(parameter) = directed_angle_parameter(angle, range[0], range[1]) {
                    if parameter > 0.0 && parameter < 1.0 {
                        parameters.push(range[0] + parameter * (range[1] - range[0]));
                    }
                }
            }
        }
        SketchGeometry::Curve(PlanarCurve::Ellipse { .. }) => {
            let ellipse = geometric!(EllipseArc::of(geometry));
            for point in nodes {
                if let Some(parameter) = ellipse.fraction_of(*point, range, tolerance) {
                    if parameter > 0.0 && parameter < 1.0 {
                        parameters.push(range[0] + parameter * (range[1] - range[0]));
                    }
                }
            }
        }
        _ => {}
    }
    parameters.sort_by(|left, right| {
        ((left - range[0]) / (range[1] - range[0]))
            .total_cmp(&((right - range[0]) / (range[1] - range[0])))
    });
    let parameter_tolerance =
        tolerance / geometric!(sketch_geometry_speed_bound(geometry, range)).max(tolerance);
    parameters.dedup_by(|left, right| (*left - *right).abs() <= parameter_tolerance);
    Ok((parameters.len() >= 2).then_some(parameters))
}

fn arrangement_circle_angles(
    nodes: &[Point2],
    center: Point2,
    radius: PositiveLength,
    tolerance: f64,
) -> Vec<f64> {
    let mut angles = Vec::new();
    for point in nodes
        .iter()
        .filter(|point| (point_distance(**point, center) - radius.get()).abs() <= tolerance)
    {
        let angle = (point.v - center.v)
            .atan2(point.u - center.u)
            .rem_euclid(std::f64::consts::TAU);
        angles.push(angle);
    }
    angles.sort_by(f64::total_cmp);
    angles.dedup_by(|left, right| (*left - *right).abs() <= tolerance / radius.get());
    angles
}

/// Minimum grid cell width in millimetres for the spatial arrangement node index.
const NODE_INDEX_MIN_CELL_MM: f64 = 1.0e-6;

/// Spatial-grid index mirroring [`arrangement_node`] with identical
/// lowest-index match semantics.
struct NodeIndex {
    nodes: Vec<Point2>,
    cell: f64,
    grid: FastMap<(i64, i64), Vec<usize>>,
    fallback: Vec<usize>,
}

impl NodeIndex {
    fn new(tolerance: f64) -> Self {
        let cell = if tolerance.is_finite() && tolerance > 0.0 {
            (4.0 * tolerance).max(NODE_INDEX_MIN_CELL_MM)
        } else {
            NODE_INDEX_MIN_CELL_MM
        };
        Self {
            nodes: Vec::new(),
            cell,
            grid: FastMap::default(),
            fallback: Vec::new(),
        }
    }

    fn cell_key(&self, point: Point2) -> Option<(i64, i64)> {
        if !point.u.is_finite() || !point.v.is_finite() {
            return None;
        }
        let cx = (point.u / self.cell).floor();
        let cy = (point.v / self.cell).floor();
        if !cx.is_finite()
            || !cy.is_finite()
            || !(-4.0e18..=4.0e18).contains(&cx)
            || !(-4.0e18..=4.0e18).contains(&cy)
        {
            return None;
        }
        Some((truncate_f64_to_i64(cx)?, truncate_f64_to_i64(cy)?))
    }

    fn insert_or_get(&mut self, point: Point2, tolerance: f64) -> usize {
        if !tolerance.is_finite() || tolerance < 0.0 {
            return arrangement_node(&mut self.nodes, point, tolerance);
        }
        let Some((cx, cy)) = self.cell_key(point) else {
            if let Some(index) = self
                .nodes
                .iter()
                .position(|candidate| point_distance(*candidate, point) <= tolerance)
            {
                return index;
            }
            let index = self.nodes.len();
            self.nodes.push(point);
            self.fallback.push(index);
            return index;
        };
        let mut best: Option<usize> = None;
        for dx in -1_i64..=1 {
            for dy in -1_i64..=1 {
                if let (Some(nx), Some(ny)) = (cx.checked_add(dx), cy.checked_add(dy)) {
                    if let Some(bucket) = self.grid.get(&(nx, ny)) {
                        for &index in bucket {
                            if best.is_some_and(|prev| index >= prev) {
                                break;
                            }
                            if point_distance(self.nodes[index], point) <= tolerance {
                                best = Some(index);
                                break;
                            }
                        }
                    }
                }
            }
        }
        for &index in &self.fallback {
            if best.is_some_and(|prev| index >= prev) {
                break;
            }
            if point_distance(self.nodes[index], point) <= tolerance {
                best = Some(index);
                break;
            }
        }
        if let Some(index) = best {
            return index;
        }
        let index = self.nodes.len();
        self.nodes.push(point);
        self.grid.entry((cx, cy)).or_default().push(index);
        index
    }
}

fn arrangement_node(nodes: &mut Vec<Point2>, point: Point2, tolerance: f64) -> usize {
    if let Some(index) = nodes
        .iter()
        .position(|candidate| point_distance(*candidate, point) <= tolerance)
    {
        return index;
    }
    nodes.push(point);
    nodes.len() - 1
}

/// The cycle-search work for `edge_count` edges over `node_count` nodes, or
/// `None` when the count leaves `usize`.
fn arrangement_cycle_work(edge_count: usize, node_count: usize) -> Option<usize> {
    node_count.checked_add(edge_count)?.checked_add(1)
}

fn interior_crossing_nodes(
    edges: &[SketchArrangementEdge],
    intersection_count: usize,
    endpoints: &crate::history_records::fast_map::FastSet<usize>,
    entities: &[crate::design::sketches::SketchEntity],
) -> HashSet<usize> {
    let mut incident = FastMap::<usize, Vec<&SketchArrangementEdge>>::default();
    for edge in edges {
        for node in edge.nodes {
            if node < intersection_count && !endpoints.contains(&node) {
                incident.entry(node).or_default().push(edge);
            }
        }
    }
    incident
        .into_iter()
        .filter_map(|(node, arms)| {
            if arms.len() != 4 || arms.iter().any(|edge| !edge.coincident.is_empty()) {
                return None;
            }
            let first = arms[0];
            let same = arms
                .iter()
                .filter(|edge| edge.boundary.entity == first.boundary.entity)
                .count();
            let other = *arms
                .iter()
                .find(|edge| edge.boundary.entity != first.boundary.entity)?;
            if same != 2
                || arms
                    .iter()
                    .filter(|edge| edge.boundary.entity == other.boundary.entity)
                    .count()
                    != 2
            {
                return None;
            }
            let a = arrangement_departure(first, first.nodes[1] == node, entities)?;
            let b = arrangement_departure(other, other.nodes[1] == node, entities)?;
            if matches!(
                a.curvature,
                DepartureCurvature::Unknown | DepartureCurvature::Sign(_)
            ) || matches!(
                b.curvature,
                DepartureCurvature::Unknown | DepartureCurvature::Sign(_)
            ) || (a.angle - b.angle).sin().abs() <= ARRANGEMENT_TANGENT_TOLERANCE
            {
                return None;
            }
            Some(node)
        })
        .collect()
}

/// Remove curve fragments that cannot bound a planar face.
///
/// A sketch can contain construction-like open branches in the solved entity
/// stream even when the source profile table is empty. Such branches are graph
/// bridges, not profile boundaries. Retaining only edges with an alternate
/// path between their endpoints leaves the bounded-face arrangement intact
/// while preserving intersections and nested loops.
fn arrangement_retain_cycle_edges(
    edges: &mut Vec<SketchArrangementEdge>,
    node_count: usize,
    budget: &WorkBudget,
    ctx: &DecodeContext<'_>,
) -> Result<(), CodecError> {
    // Linear Tarjan bridge-finding over the undirected multigraph: O(V + E).
    // A work count past `usize` exhausts the slice like any count above it.
    let charged =
        arrangement_cycle_work(edges.len(), node_count).is_some_and(|work| budget.charge_by(work));
    if !charged {
        // An exhausted budget leaves the edges as they are; the caller
        // then projects no arrangement.
        budget.exhaust();
        return Ok(());
    }
    if edges.is_empty() || node_count == 0 {
        return Ok(());
    }
    let Some(bridges) = arrangement_bridge_marks(edges, node_count, ctx)? else {
        return Ok(());
    };
    let mut index = 0usize;
    edges.retain(|_| {
        let keep = !bridges[index];
        index += 1;
        keep
    });
    Ok(())
}

/// Identifies bridge edges of the undirected arrangement multigraph in `O(V + E)` time.
///
/// Self-loops and parallel edges between the same endpoints lie on cycles and are
/// never marked as bridges. Returns `None` if every edge stays retained (all endpoints
/// out of range — unreachable on well-formed arrangements).
fn arrangement_bridge_marks(
    edges: &[SketchArrangementEdge],
    node_count: usize,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<bool>>, CodecError> {
    const UNVISITED: usize = 0;

    let mut degree = ctx.alloc_filled(node_count, 0usize, "f3d arrangement node degrees")?;
    for edge in edges {
        let [a, b] = edge.nodes;
        if a >= node_count || b >= node_count {
            return Ok(None);
        }
        if a != b {
            degree[a] += 1;
            degree[b] += 1;
        }
    }
    let mut offsets = ctx.alloc_filled(node_count + 1, 0usize, "f3d arrangement csr offsets")?;
    for node in 0..node_count {
        offsets[node + 1] = offsets[node] + degree[node];
    }
    let adj_len = offsets[node_count];
    let mut adj = ctx.alloc_filled(adj_len, (0usize, 0usize), "f3d arrangement adjacency")?;
    let mut fill = offsets[..node_count].to_vec();
    for (edge_index, edge) in edges.iter().enumerate() {
        let [a, b] = edge.nodes;
        if a == b {
            continue;
        }
        adj[fill[a]] = (edge_index, b);
        fill[a] += 1;
        adj[fill[b]] = (edge_index, a);
        fill[b] += 1;
    }
    drop(degree);
    drop(fill);

    let mut tin = ctx.alloc_filled(node_count, UNVISITED, "f3d arrangement entry times")?;
    let mut low = ctx.alloc_filled(node_count, 0usize, "f3d arrangement low links")?;
    let mut bridges = ctx.alloc_filled(edges.len(), false, "f3d arrangement bridge marks")?;
    let mut timer = 0usize;
    let mut stack: Vec<(usize, Option<usize>, usize)> = Vec::new();

    for root in 0..node_count {
        if tin[root] != UNVISITED {
            continue;
        }
        timer += 1;
        tin[root] = timer;
        low[root] = timer;
        stack.push((root, None, offsets[root]));
        while let Some((node, parent_edge, cursor)) = stack.last_mut() {
            let u = *node;
            let pe = *parent_edge;
            let end = offsets[u + 1];
            let mut descended = false;
            while *cursor < end {
                let (edge_index, next) = adj[*cursor];
                *cursor += 1;
                if Some(edge_index) == pe {
                    continue;
                }
                if tin[next] == UNVISITED {
                    timer += 1;
                    tin[next] = timer;
                    low[next] = timer;
                    stack.push((next, Some(edge_index), offsets[next]));
                    descended = true;
                    break;
                }
                low[u] = low[u].min(tin[next]);
            }
            if !descended {
                let Some((finished, finished_edge, _)) = stack.pop() else {
                    break;
                };
                if let (Some(edge_index), Some(&(parent, _, _))) = (finished_edge, stack.last()) {
                    low[parent] = low[parent].min(low[finished]);
                    if low[finished] > tin[parent] {
                        bridges[edge_index] = true;
                    }
                }
            }
        }
    }
    Ok(Some(bridges))
}

fn arrangement_edges_coincident(
    left: &SketchArrangementEdge,
    right: &SketchArrangementEdge,
    entities: &[crate::design::sketches::SketchEntity],
    tolerance: f64,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    if left.boundary.entity == right.boundary.entity
        && left.boundary.parameter_range.endpoints() == right.boundary.parameter_range.endpoints()
    {
        return Ok(true);
    }
    let Some(left_entity) = entities.get(left.entity) else {
        return Ok(false);
    };
    let Some(right_entity) = entities.get(right.entity) else {
        return Ok(false);
    };
    Ok(match (&left_entity.geometry, &right_entity.geometry) {
        (
            SketchGeometry::Curve(PlanarCurve::Line { .. }),
            SketchGeometry::Curve(PlanarCurve::Line { .. }),
        ) => {
            let left_midpoint = sketch_geometry_point(
                &left_entity.geometry,
                (left.boundary.parameter_range.endpoints()[0]
                    + left.boundary.parameter_range.endpoints()[1])
                    * 0.5,
                ctx,
            )?;
            left_midpoint
                .zip(right.polyline.last().copied())
                .is_some_and(|(point, end)| {
                    point_segment_distance(point, (right.polyline[0], end)) <= tolerance
                })
        }
        (
            SketchGeometry::Curve(
                PlanarCurve::Circle {
                    center: left_center,
                    radius: left_radius,
                }
                | PlanarCurve::Arc {
                    center: left_center,
                    radius: left_radius,
                    ..
                },
            ),
            SketchGeometry::Curve(
                PlanarCurve::Circle {
                    center: right_center,
                    radius: right_radius,
                }
                | PlanarCurve::Arc {
                    center: right_center,
                    radius: right_radius,
                    ..
                },
            ),
        ) => {
            point_distance(left_center.get(), right_center.get()) <= tolerance
                && (left_radius.get() - right_radius.get()).abs() <= tolerance
                && ((left.boundary.parameter_range.endpoints()[1]
                    - left.boundary.parameter_range.endpoints()[0])
                    .abs()
                    - (right.boundary.parameter_range.endpoints()[1]
                        - right.boundary.parameter_range.endpoints()[0])
                        .abs())
                .abs()
                    <= tolerance / left_radius.get()
                && sketch_geometry_point(
                    &left_entity.geometry,
                    (left.boundary.parameter_range.endpoints()[0]
                        + left.boundary.parameter_range.endpoints()[1])
                        * 0.5,
                    ctx,
                )?
                .zip(sketch_geometry_point(
                    &right_entity.geometry,
                    (right.boundary.parameter_range.endpoints()[0]
                        + right.boundary.parameter_range.endpoints()[1])
                        * 0.5,
                    ctx,
                )?)
                .is_some_and(|(left, right)| point_distance(left, right) <= tolerance)
        }
        (
            SketchGeometry::Curve(PlanarCurve::Nurbs(left_curve)),
            SketchGeometry::Curve(PlanarCurve::Nurbs(right_curve)),
        ) => nurbs_intersections::nurbs_edges_coincident(
            left_curve,
            left.boundary.parameter_range.endpoints(),
            right_curve,
            right.boundary.parameter_range.endpoints(),
            tolerance,
        ),
        (left_geometry, right_geometry) => EllipseArc::of(left_geometry)
            .zip(EllipseArc::of(right_geometry))
            .is_some_and(|(left_ellipse, right_ellipse)| {
                left_ellipse
                    .part(left.boundary.parameter_range.endpoints())
                    .covers_interior_of(
                        &right_ellipse.part(right.boundary.parameter_range.endpoints()),
                        tolerance,
                    )
            }),
    })
}

fn certified_pieces_bounds(pieces: &[CertifiedPiece]) -> Option<[Point2; 2]> {
    let mut bounds = pieces.iter().map(CertifiedPiece::bounds);
    let first = bounds.next()?;
    Some(bounds.fold(first, |[low, high], [piece_low, piece_high]| {
        [
            Point2::new(low.u.min(piece_low.u), low.v.min(piece_low.v)),
            Point2::new(high.u.max(piece_high.u), high.v.max(piece_high.v)),
        ]
    }))
}

/// Certify one arrangement edge in its direction: a line or arc exactly, or
/// an ellipse or a whole non-periodic NURBS as chord tubes.
fn arrangement_edge_pieces(
    edge: &SketchArrangementEdge,
    entities: &[crate::design::sketches::SketchEntity],
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<CertifiedPiece>>, CodecError> {
    let entity = geometric!(entities.get(edge.entity));
    if let Some(segment) = analytic_segment_for_entity(edge, entity) {
        let piece = CertifiedPiece::Exact(segment);
        if edge.boundary.reversed && piece.is_arc() {
            return Ok(Some(vec![piece.reversed()]));
        }
        return Ok(Some(vec![piece]));
    }
    let scale = edge
        .polyline
        .iter()
        .flat_map(|point| [point.u.abs(), point.v.abs()])
        .fold(1.0_f64, f64::max);
    let target_error = (tolerance * scale).sqrt().max(64.0 * f64::EPSILON * scale);
    if let Some(ellipse) = EllipseArc::of(&entity.geometry) {
        return Ok(ellipse_pieces(
            &ellipse.part(edge.boundary.parameter_range.endpoints()),
            edge.boundary.reversed,
            target_error,
            work,
        ));
    }
    let SketchGeometry::Curve(PlanarCurve::Nurbs(curve)) = &entity.geometry else {
        return Ok(None);
    };
    let Some(domain) = sketch_geometry_parameter_range(&entity.geometry) else {
        return Ok(None);
    };
    let [edge_lo, edge_hi] = edge.boundary.parameter_range.endpoints();
    let [edge_min, edge_max] = [edge_lo.min(edge_hi), edge_lo.max(edge_hi)];
    if curve.periodic()
        || edge_min >= edge_max
        || edge_min < domain[0].min(domain[1])
        || edge_max > domain[0].max(domain[1])
    {
        return Ok(None);
    }
    let tubes = geometric!(certified_nurbs_tubes_in_range(
        curve,
        Some([edge_min, edge_max]),
        target_error,
        work,
        ctx,
    )?);
    let pieces = tubes.into_iter().map(CertifiedPiece::Tube);
    if edge.boundary.reversed {
        return Ok(Some(pieces.rev().map(|piece| piece.reversed()).collect()));
    }
    Ok(Some(pieces.collect()))
}

/// The chord tubes of an ellipse or elliptical arc in the direction of its
/// use. `None` when the tubes are too many, which marks `work`.
fn ellipse_pieces(
    ellipse: &EllipseArc,
    reversed: bool,
    target_error: f64,
    work: &ProfileGeometryWork,
) -> Option<Vec<CertifiedPiece>> {
    let Some(tubes) = ellipse.tubes(target_error) else {
        work.densification_skipped.set(true);
        return None;
    };
    let pieces = tubes.into_iter().map(CertifiedPiece::Tube);
    Some(if reversed {
        pieces.rev().map(|piece| piece.reversed()).collect()
    } else {
        pieces.collect()
    })
}

fn arrangement_analytic_segment_mapped(
    edge: &SketchArrangementEdge,
    entities: &FastMap<
        &cadmpeg_ir::design::ids::SketchEntityId,
        &crate::design::sketches::SketchEntity,
    >,
) -> Option<ProfileBoundarySegment> {
    let entity = entities.get(&edge.boundary.entity).copied()?;
    analytic_segment_for_entity(edge, entity)
}

fn analytic_segment_for_entity(
    edge: &SketchArrangementEdge,
    entity: &crate::design::sketches::SketchEntity,
) -> Option<ProfileBoundarySegment> {
    match &entity.geometry {
        SketchGeometry::Curve(PlanarCurve::Line { .. }) => Some(ProfileBoundarySegment::Line {
            start: edge.polyline[0],
            end: *edge.polyline.last()?,
        }),
        SketchGeometry::Curve(
            PlanarCurve::Circle { center, radius } | PlanarCurve::Arc { center, radius, .. },
        ) => Some(ProfileBoundarySegment::Arc {
            center: center.get(),
            radius: *radius,
            start_angle: edge.boundary.parameter_range.endpoints()[0],
            end_angle: edge.boundary.parameter_range.endpoints()[1],
        }),
        _ => None,
    }
}

pub(super) fn sketch_geometry_parameter_range(
    geometry: &crate::design::sketches::SketchGeometry,
) -> Option<[f64; 2]> {
    match geometry {
        SketchGeometry::Curve(PlanarCurve::Line { .. }) => Some([0.0, 1.0]),
        SketchGeometry::Curve(PlanarCurve::Arc {
            start: start_angle,
            end: end_angle,
            ..
        }) => Some([start_angle.get(), end_angle.get()]),
        SketchGeometry::Curve(PlanarCurve::Nurbs(curve)) if !curve.periodic() => Some([
            curve.knots()[index_from_u32(curve.degree())],
            curve.knots()[curve.pole_rows().count()],
        ]),
        SketchGeometry::Curve(PlanarCurve::Ellipse {
            range: Some([start, end]),
            ..
        }) => Some([start.get(), end.get()]),
        _ => None,
    }
}

fn profile_use_polyline(
    entity: &crate::design::sketches::SketchEntity,
    range: [f64; 2],
    reversed: bool,
    tolerance: f64,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<Point2>>, CodecError> {
    let travel = geometric!(sketch_geometry_speed_bound(&entity.geometry, range))
        * (range[1] - range[0]).abs();
    let ordinary_midpoint = (range[0] + range[1]) * 0.5;
    let midpoint = if ordinary_midpoint.is_finite() {
        ordinary_midpoint
    } else {
        geometric!(cadmpeg_ir::math::interpolate(range[0], range[1], 0.5)).get()
    };
    let scale = [
        geometric!(sketch_geometry_point(&entity.geometry, range[0], ctx)?),
        geometric!(sketch_geometry_point(&entity.geometry, range[1], ctx)?),
        geometric!(sketch_geometry_point(&entity.geometry, midpoint, ctx)?),
    ]
    .into_iter()
    .flat_map(|point| [point.u.abs(), point.v.abs()])
    .fold(1.0_f64, f64::max);
    let target = (tolerance * scale).sqrt().max(64.0 * f64::EPSILON * scale);
    // This bounded polyline supplies tangent order, winding sign, and
    // intersection witnesses only. Exact output retains source parameter
    // intervals rather than this derived representation.
    let count = if travel.is_finite() {
        geometric!(truncate_f64_to_usize(
            (travel / target).ceil().clamp(2.0, 256.0)
        ))
    } else {
        256
    };
    let mut points = Vec::new();
    for index in 0..=count {
        let fraction = geometric!(f64_from_index(index)) / geometric!(f64_from_index(count));
        let ordinary = range[0] + (range[1] - range[0]) * fraction;
        let parameter = if ordinary.is_finite() {
            ordinary
        } else {
            geometric!(cadmpeg_ir::math::interpolate(range[0], range[1], fraction)).get()
        };
        let point = geometric!(sketch_geometry_point(&entity.geometry, parameter, ctx)?);
        points.push(point);
    }
    if reversed {
        points.reverse();
    }
    Ok(Some(points))
}

fn sketch_geometry_speed_bound(
    geometry: &crate::design::sketches::SketchGeometry,
    range: [f64; 2],
) -> Option<f64> {
    match geometry {
        SketchGeometry::Curve(PlanarCurve::Line { start, end }) => {
            Some(point_distance(start.get(), end.get()))
        }
        SketchGeometry::Curve(
            PlanarCurve::Circle { radius, .. } | PlanarCurve::Arc { radius, .. },
        ) => Some(radius.get()),
        SketchGeometry::Curve(PlanarCurve::Nurbs(curve)) if !curve.periodic() => {
            nurbs_speed_bound(curve)
        }
        SketchGeometry::Curve(PlanarCurve::Ellipse { .. }) => {
            EllipseArc::of(geometry).map(|ellipse| ellipse.largest_radius())
        }
        _ if range[0] == range[1] => None,
        _ => None,
    }
}

pub(super) fn sketch_geometry_point(
    geometry: &crate::design::sketches::SketchGeometry,
    parameter: f64,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Point2>, CodecError> {
    Ok(match geometry {
        SketchGeometry::Curve(PlanarCurve::Line { start, end }) => Some(Point2::new(
            start.u + parameter * (end.u - start.u),
            start.v + parameter * (end.v - start.v),
        )),
        SketchGeometry::Curve(
            PlanarCurve::Circle { center, radius } | PlanarCurve::Arc { center, radius, .. },
        ) => Some(Point2::new(
            center.u + radius.get() * parameter.cos(),
            center.v + radius.get() * parameter.sin(),
        )),
        SketchGeometry::Curve(PlanarCurve::Nurbs(curve)) if !curve.periodic() => {
            let lanes = PcurveEvaluatorLanes::new(curve.pole_rows());
            cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::nurbs_pcurve_uv(
                ctx,
                curve.degree(),
                curve.knots(),
                lanes.points(),
                lanes.weights(),
                parameter,
            ))?
            .map(Point2::from)
        }
        _ => EllipseArc::of(geometry).map(|ellipse| ellipse.point(parameter)),
    })
}

/// Whether `point` lies on the part of `entity`, the curve of `use_`, that
/// the use's parameter interval bounds.
fn point_on_profile_boundary_use(
    point: Point2,
    use_: &crate::design::profiles::SketchProfileBoundaryUse,
    entity: &crate::design::sketches::SketchEntity,
    tolerance: f64,
) -> bool {
    if !point_on_sketch_entity(point, entity, tolerance) {
        return false;
    }
    match &entity.geometry {
        SketchGeometry::Curve(
            PlanarCurve::Circle { center, radius } | PlanarCurve::Arc { center, radius, .. },
        ) => {
            let angle = (point.v - center.v).atan2(point.u - center.u);
            directed_angle_parameter(
                angle,
                use_.parameter_range.endpoints()[0],
                use_.parameter_range.endpoints()[1],
            )
            .is_some_and(|parameter| {
                parameter >= -tolerance / radius.get()
                    && parameter <= 1.0 + tolerance / radius.get()
            })
        }
        SketchGeometry::Curve(PlanarCurve::Ellipse { .. }) => EllipseArc::of(&entity.geometry)
            .is_some_and(|ellipse| {
                ellipse
                    .part(use_.parameter_range.endpoints())
                    .holds(point, tolerance)
            }),
        _ => true,
    }
}

/// The exact carrier one profile boundary use traces over its parameter
/// interval, in the interval's stored direction.
pub(super) enum BoundaryCarrier {
    Line {
        start: Point2,
        end: Point2,
    },
    /// From `start` radians through `sweep` radians about `center`; a
    /// negative sweep turns clockwise.
    Arc {
        center: Point2,
        radius: f64,
        start: f64,
        sweep: f64,
    },
}

/// `count + 1` points evenly spaced in parameter along `use_`, from its
/// first end to its last. `None` when the curve cannot be evaluated there.
pub(super) fn boundary_use_samples(
    use_: &crate::design::profiles::SketchProfileBoundaryUse,
    entities: &[crate::design::sketches::SketchEntity],
    count: u32,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<Point2>>, CodecError> {
    let entity = geometric!(entities.iter().find(|entity| entity.id() == &use_.entity));
    boundary_use_samples_entity(entity, use_, count, ctx)
}

/// Indexed variant of [`boundary_use_samples`] using `work`'s entity map.
pub(super) fn boundary_use_samples_indexed(
    use_: &crate::design::profiles::SketchProfileBoundaryUse,
    entities: &[crate::design::sketches::SketchEntity],
    work: &ProfileGeometryWork,
    count: u32,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<Point2>>, CodecError> {
    let entity = geometric!(work.find_entity(entities, &use_.entity));
    boundary_use_samples_entity(entity, use_, count, ctx)
}

fn boundary_use_samples_entity(
    entity: &crate::design::sketches::SketchEntity,
    use_: &crate::design::profiles::SketchProfileBoundaryUse,
    count: u32,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<Point2>>, CodecError> {
    let [from, to] = use_.parameter_range.endpoints();
    let mut points = Vec::new();
    for k in 0..=count {
        let parameter = from + (to - from) * f64::from(k) / f64::from(count);
        points.push(geometric!(sketch_geometry_point(
            &entity.geometry,
            parameter,
            ctx
        )?));
    }
    Ok(Some(points))
}

/// The line or circular arc `use_` traces. `None` for any other curve.
pub(super) fn boundary_use_carrier(
    use_: &crate::design::profiles::SketchProfileBoundaryUse,
    entities: &[crate::design::sketches::SketchEntity],
) -> Option<BoundaryCarrier> {
    let entity = entities.iter().find(|entity| entity.id() == &use_.entity)?;
    boundary_use_carrier_entity(entity, use_)
}

/// Indexed variant of [`boundary_use_carrier`] using `work`'s entity map.
pub(super) fn boundary_use_carrier_indexed(
    use_: &crate::design::profiles::SketchProfileBoundaryUse,
    entities: &[crate::design::sketches::SketchEntity],
    work: &ProfileGeometryWork,
) -> Option<BoundaryCarrier> {
    let entity = work.find_entity(entities, &use_.entity)?;
    boundary_use_carrier_entity(entity, use_)
}

fn boundary_use_carrier_entity(
    entity: &crate::design::sketches::SketchEntity,
    use_: &crate::design::profiles::SketchProfileBoundaryUse,
) -> Option<BoundaryCarrier> {
    let [from, to] = use_.parameter_range.endpoints();
    match entity.geometry {
        SketchGeometry::Curve(PlanarCurve::Line { start, end }) => {
            let (start, end) = (start.get(), end.get());
            let at = |parameter: f64| {
                Point2::new(
                    start.u + parameter * (end.u - start.u),
                    start.v + parameter * (end.v - start.v),
                )
            };
            Some(BoundaryCarrier::Line {
                start: at(from),
                end: at(to),
            })
        }
        SketchGeometry::Curve(
            PlanarCurve::Circle { center, radius } | PlanarCurve::Arc { center, radius, .. },
        ) => Some(BoundaryCarrier::Arc {
            center: center.get(),
            radius: radius.get(),
            start: from,
            sweep: to - from,
        }),
        _ => None,
    }
}

pub(super) fn curve_overlaps_boundary_use(
    curve: &crate::design::sketches::SketchEntity,
    use_: &crate::design::profiles::SketchProfileBoundaryUse,
    entities: &[crate::design::sketches::SketchEntity],
    tolerance: f64,
) -> bool {
    let Some(carrier) = boundary_use_carrier(use_, entities) else {
        return false;
    };
    match (&curve.geometry, carrier) {
        (
            SketchGeometry::Curve(PlanarCurve::Line { start, end }),
            BoundaryCarrier::Line { start: a, end: b },
        ) => collinear_line_segments(
            &ProfileBoundarySegment::Line {
                start: start.get(),
                end: end.get(),
            },
            &ProfileBoundarySegment::Line { start: a, end: b },
            tolerance,
        )
        .is_some_and(|overlap| overlap > tolerance),
        (
            SketchGeometry::Curve(PlanarCurve::Circle { center, radius }),
            BoundaryCarrier::Arc {
                center: other,
                radius: other_radius,
                sweep,
                ..
            },
        ) => {
            point_distance(center.get(), other) <= tolerance
                && (radius.get() - other_radius).abs() <= tolerance
                && sweep.abs() * other_radius > tolerance
        }
        _ => false,
    }
}

fn signed_polygon_area(vertices: &[Point2]) -> f64 {
    cadmpeg_ir::math::planar::polygon_area_twice(vertices)
        .map_or(f64::NAN, cadmpeg_ir::scalar::FiniteReal::get)
        * 0.5
}

/// The profile layout of `sketch` over `entities`. `None` when a profile has
/// no boundary.
fn profile_layout(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<Option<ProfileLayout>, CodecError> {
    let mut boundaries = Vec::new();
    let sources = ProfileEntities::new(entities);
    for profile in &sketch.profiles {
        let Some(boundary) = profile_boundary(profile, &sources, tolerance, work, ctx)? else {
            return Ok(None);
        };
        boundaries.push(boundary);
    }
    let mut containment = Vec::new();
    for (outer_index, outer) in boundaries.iter().enumerate() {
        let mut row = Vec::new();
        for (inner_index, inner) in boundaries.iter().enumerate() {
            let contains = outer_index != inner_index && outer.strictly_contains(inner);
            row.push(contains);
        }
        containment.push(row);
    }
    let profile_entities = sketch
        .profiles
        .iter()
        .map(|profile| {
            let members = profile
                .iter()
                .filter_map(|use_| work.entity_position(entities, &use_.entity))
                .map(|i| (i, Bounds::entity(&entities[i], tolerance)))
                .collect::<Vec<_>>();
            let bounds = members
                .iter()
                .map(|&(_, bounds)| bounds)
                .reduce(|a, b| Some(a?.union(b?)))
                .flatten();
            ProfileEntitiesBounds { bounds, members }
        })
        .collect();
    let holes = (0..boundaries.len())
        .map(|outer| immediate_containment_children(outer, &containment))
        .collect();
    Ok(Some(ProfileLayout {
        boundaries,
        containment,
        holes,
        profile_entities,
    }))
}

pub(super) fn region_containing_points(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    points: &[Point3],
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<Option<crate::design::profiles::SketchProfileRegion>, CodecError> {
    use crate::design::profiles::SketchProfileRegion;

    let Some(layout) = work.profile_layout(arrangement_key(sketch, entities, tolerance), || {
        profile_layout(sketch, entities, tolerance, work, ctx)
    })?
    else {
        return Ok(None);
    };
    let ProfileLayout {
        boundaries,
        containment,
        holes,
        profile_entities,
    } = &*layout;
    let mut projected = Vec::new();
    for point in points {
        let projected_point = project_to_sketch(sketch, *point);
        projected.push(projected_point);
    }
    let mut incidences = Vec::new();
    for point in &projected {
        let mut incident = HashSet::new();
        for (index, profile) in profile_entities.iter().enumerate() {
            if profile.bounds.is_some_and(|bounds| bounds.excludes(*point)) {
                continue;
            }
            for &(entity, bounds) in &profile.members {
                if !bounds.is_some_and(|bounds| bounds.excludes(*point))
                    && point_on_sketch_entity(*point, &entities[entity], tolerance)
                {
                    incident.insert(index);
                    break;
                }
            }
        }
        incidences.push(incident);
    }
    let covers = |outer: usize| {
        let holes = &holes[outer];
        projected.iter().zip(&incidences).all(|(point, incident)| {
            incident.contains(&outer)
                || holes.iter().any(|hole| incident.contains(hole))
                || incident.is_empty()
                    && boundaries[outer].contains_point(*point)
                    && holes
                        .iter()
                        .all(|hole| !boundaries[*hole].contains_point(*point))
        })
    };
    let closure_matches = (0..boundaries.len())
        .filter(|&outer| covers(outer))
        .collect::<Vec<_>>();
    if let [outer] = closure_matches.as_slice() {
        let mut converted_holes = Vec::new();
        for hole in &holes[*outer] {
            let hole = geometric!(u32::try_from(*hole).ok());
            converted_holes.push(hole);
        }
        return Ok(SketchProfileRegion::loops(
            geometric!(u32::try_from(*outer).ok()),
            converted_holes,
        )
        .ok());
    }
    if incidences.iter().any(|incident| !incident.is_empty()) {
        return Ok(None);
    }
    let mut containing = Vec::new();
    for (index, boundary) in boundaries.iter().enumerate() {
        if projected
            .iter()
            .all(|point| boundary.contains_point(*point))
        {
            containing.push(index);
        }
    }
    if containing.iter().enumerate().any(|(left_index, left)| {
        containing
            .iter()
            .skip(left_index + 1)
            .any(|right| !containment[*left][*right] && !containment[*right][*left])
    }) {
        return Ok(None);
    }
    let &outer = geometric!(containing.iter().find(|candidate| {
        containing
            .iter()
            .all(|other| other == *candidate || containment[*other][**candidate])
    }));
    let mut converted_holes = Vec::new();
    for hole in &holes[outer] {
        let hole = geometric!(u32::try_from(*hole).ok());
        converted_holes.push(hole);
    }
    Ok(SketchProfileRegion::loops(geometric!(u32::try_from(outer).ok()), converted_holes).ok())
}

/// Return true when every selected closed profile bounds a disjoint region.
/// Nested or intersecting loops require explicit region semantics.
pub(super) fn profile_loops_are_independent(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    profiles: &[u32],
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    let mut boundaries = Vec::new();
    let sources = ProfileEntities::new(entities);
    for profile in profiles {
        let Ok(index) = usize::try_from(*profile) else {
            return Ok(false);
        };
        let Some(profile) = sketch.profiles.get(index) else {
            return Ok(false);
        };
        let Some(boundary) = profile_boundary(profile, &sources, tolerance, work, ctx)? else {
            return Ok(false);
        };
        boundaries.push(boundary);
    }
    for (left_index, left) in boundaries.iter().enumerate() {
        for right in boundaries.iter().skip(left_index + 1) {
            if !left.is_provably_disjoint(right) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

pub(crate) fn profile_nesting(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    tolerance: f64,
) -> Option<Vec<Vec<usize>>> {
    let work = ProfileGeometryWork::new();
    let mut boundaries = Vec::new();
    for profile in &sketch.profiles {
        if profile.iter().any(|use_| {
            work.find_entity(entities, &use_.entity)
                .is_none_or(|entity| entity.sketch != sketch.id)
        }) {
            return None;
        }
        let circle = if let [use_] = profile.as_slice() {
            let entity = work.find_entity(entities, &use_.entity)?;
            if let SketchGeometry::Curve(PlanarCurve::Circle { center, radius }) = entity.geometry {
                Some(ProfileBoundary::Circle {
                    center: center.get(),
                    radius,
                })
            } else {
                None
            }
        } else {
            None
        };
        let boundary = circle
            .or_else(|| {
                line_profile_vertices(profile, entities, tolerance, &work)
                    .map(ProfileBoundary::Polygon)
            })
            .or_else(|| {
                circular_arc_profile_segments(profile, entities, tolerance, &work)
                    .map(ProfileBoundary::CircularArcLoop)
            })
            .or_else(|| {
                nesting_spline_loop(profile, entities, tolerance, &work)
                    .map(ProfileBoundary::CertifiedLoop)
            })?;
        if let ProfileBoundary::Polygon(vertices) = &boundary {
            let area = polygon_edges(vertices)
                .map(|(a, b)| a.u * b.v - b.u * a.v)
                .sum::<f64>();
            if !area.is_finite() || area == 0.0 {
                return None;
            }
        }
        let segments = match &boundary {
            ProfileBoundary::Polygon(vertices) => polygon_edges(vertices)
                .map(|(start, end)| ProfileBoundarySegment::Line { start, end })
                .collect(),
            ProfileBoundary::CircularArcLoop(segments) => segments.clone(),
            ProfileBoundary::CertifiedLoop(_) => Vec::new(),
            ProfileBoundary::Circle { .. } => Vec::new(),
        };
        if segments.iter().any(|segment| {
            let (start, end) = boundary_segment_endpoints(segment);
            start == end
        }) {
            return None;
        }
        for i in 0..segments.len() {
            for j in i + 1..segments.len() {
                if j != i + 1
                    && !(i == 0 && j + 1 == segments.len())
                    && boundary_segments_intersect(&segments[i], &segments[j])
                {
                    return None;
                }
            }
        }
        if let ProfileBoundary::CertifiedLoop(loop_) = &boundary {
            let mut events: Vec<_> = loop_
                .pieces
                .iter()
                .enumerate()
                .map(|(index, piece)| Some((index, sweep_bounds(piece)?)))
                .collect::<Option<_>>()?;
            events.sort_by(|a, b| a.1[0].u.total_cmp(&b.1[0].u));
            let mut active: Vec<(usize, [Point2; 2])> = Vec::new();
            for (index, bounds) in events {
                active.retain(|(_, previous)| previous[1].u >= bounds[0].u);
                for (other, previous) in &active {
                    let adjacent = index.abs_diff(*other) == 1
                        || index.abs_diff(*other) + 1 == loop_.pieces.len();
                    if !adjacent
                        && previous[0].v <= bounds[1].v
                        && bounds[0].v <= previous[1].v
                        && !loop_.pieces[index].separated_from(&loop_.pieces[*other])
                    {
                        return None;
                    }
                }
                active.push((index, bounds));
            }
        }
        boundaries.push(boundary);
    }
    let mut containment = vec![vec![false; boundaries.len()]; boundaries.len()];
    for i in 0..boundaries.len() {
        for j in i + 1..boundaries.len() {
            let a = boundaries[i].strictly_contains(&boundaries[j]);
            let b = boundaries[j].strictly_contains(&boundaries[i]);
            if !a && !b && !boundaries[i].is_provably_disjoint(&boundaries[j]) {
                return None;
            }
            containment[i][j] = a;
            containment[j][i] = b;
        }
    }
    Some(
        (0..boundaries.len())
            .map(|outer| immediate_containment_children(outer, &containment))
            .collect(),
    )
}

fn nesting_spline_loop(
    profile: &[crate::design::sketches::SketchEntityUse],
    entities: &[crate::design::sketches::SketchEntity],
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> Option<CertifiedProfileLoop> {
    use cadmpeg_ir::geometry::nurbs::bezier::{homogeneous_spans, positive_controls};
    let mut pieces = Vec::new();
    for usage in profile {
        let entity = work.find_entity(entities, &usage.entity)?;
        let mut added = Vec::new();
        if let Some(segment) = profile_use_segment(entity, usage.reversed) {
            added.push(CertifiedPiece::Exact(segment));
        } else if let Some(ellipse) = EllipseArc::of(&entity.geometry) {
            let scale = ellipse
                .bounds()
                .iter()
                .flat_map(|corner| [corner.u.abs(), corner.v.abs()])
                .fold(1.0_f64, f64::max);
            let target_error = (tolerance * scale).sqrt().max(64.0 * f64::EPSILON * scale);
            added = ellipse_pieces(&ellipse, usage.reversed, target_error, work)?;
        } else {
            let SketchGeometry::Curve(PlanarCurve::Nurbs(curve)) = &entity.geometry else {
                return None;
            };
            let lifted = curve.lift(|p| Point3::new(p.u, p.v, 0.0)).ok()?;
            let weights = lifted.weights().map(|weights| {
                weights
                    .into_iter()
                    .map(cadmpeg_ir::scalar::NonZeroReal::get)
                    .collect::<Vec<_>>()
            });
            let scale = lifted
                .control_points()
                .iter()
                .fold(1.0_f64, |scale, p| scale.max(p.x.abs()).max(p.y.abs()));
            let target_error = (tolerance * scale).sqrt().max(64.0 * f64::EPSILON * scale);
            let controls = positive_controls(&lifted.control_points(), weights.as_deref())?;
            let spans =
                homogeneous_spans(index_from_u32(curve.degree()), curve.knots(), &controls)?;
            for span in spans {
                let mut pending = vec![(span.controls, 0usize)];
                while let Some((controls, depth)) = pending.pop() {
                    let points: Option<Vec<_>> = controls
                        .iter()
                        .map(|p| {
                            let point = Point2::new(p[0] / p[3], p[1] / p[3]);
                            (p[3] > 0.0 && point.is_finite()).then_some(point)
                        })
                        .collect();
                    let points = points?;
                    let start = *points.first()?;
                    let end = *points.last()?;
                    let error = points
                        .iter()
                        .map(|p| point_segment_distance(*p, (start, end)))
                        .fold(0.0_f64, f64::max);
                    if error <= target_error {
                        if start == end {
                            return None;
                        }
                        added.push(CertifiedPiece::Tube(CertifiedCurveTube {
                            start,
                            end,
                            error,
                        }));
                        if f64_from_index(added.len())? > MAX_SUBDIVISIONS {
                            return None;
                        }
                    } else {
                        if depth >= 32 {
                            return None;
                        }
                        let mut row = controls;
                        let mut left = vec![*row.first()?];
                        let mut right = vec![*row.last()?];
                        while row.len() > 1 {
                            row = row
                                .windows(2)
                                .map(|pair| {
                                    std::array::from_fn(|axis| {
                                        pair[0][axis] * 0.5 + pair[1][axis] * 0.5
                                    })
                                })
                                .collect();
                            left.push(*row.first()?);
                            right.push(*row.last()?);
                        }
                        right.reverse();
                        pending.push((right, depth + 1));
                        pending.push((left, depth + 1));
                    }
                }
            }
            if usage.reversed {
                added.reverse();
                for piece in &mut added {
                    if let CertifiedPiece::Tube(tube) = piece {
                        std::mem::swap(&mut tube.start, &mut tube.end);
                    }
                }
            }
        }
        pieces.extend(added);
        if f64_from_index(pieces.len())? > MAX_SUBDIVISIONS {
            return None;
        }
    }
    if pieces.is_empty()
        || pieces
            .iter()
            .zip(pieces.iter().cycle().skip(1))
            .any(|(a, b)| point_distance(a.end(), b.start()) > tolerance)
    {
        return None;
    }
    CertifiedProfileLoop::new(pieces)
}

fn immediate_containment_children(outer: usize, containment: &[Vec<bool>]) -> Vec<usize> {
    let mut children = Vec::new();
    for candidate in 0..containment.len() {
        if candidate != outer
            && containment[outer][candidate]
            && !(0..containment.len()).any(|intermediate| {
                intermediate != outer
                    && intermediate != candidate
                    && containment[outer][intermediate]
                    && containment[intermediate][candidate]
            })
        {
            children.push(candidate);
        }
    }
    children
}

enum ProfileBoundary {
    Polygon(Vec<Point2>),
    CircularArcLoop(Vec<ProfileBoundarySegment>),
    Circle {
        center: Point2,
        radius: PositiveLength,
    },
    CertifiedLoop(CertifiedProfileLoop),
}

#[derive(Clone)]
struct CertifiedProfileLoop {
    pieces: Vec<CertifiedPiece>,
}

/// One piece of a certified boundary curve.
#[derive(Clone, Copy)]
enum CertifiedPiece {
    /// A sketch line or circular arc, which the tests use exactly.
    Exact(ProfileBoundarySegment),
    /// A chord within `error` of one NURBS span or one part of an ellipse.
    Tube(CertifiedCurveTube),
}

#[derive(Clone, Copy)]
struct CertifiedCurveTube {
    start: Point2,
    end: Point2,
    error: f64,
}

#[derive(Clone, Copy)]
pub(super) enum ProfileBoundarySegment {
    Line {
        start: Point2,
        end: Point2,
    },
    Arc {
        center: Point2,
        radius: PositiveLength,
        start_angle: f64,
        end_angle: f64,
    },
}

impl ProfileBoundary {
    /// Conservative outer bounding box `(min, max)` containing every point of
    /// the boundary (exact for polygons and circles).
    fn outer_bounds(&self) -> Option<(Point2, Point2)> {
        match self {
            Self::Polygon(vertices) => {
                let first = *vertices.first()?;
                let (mut min_u, mut min_v, mut max_u, mut max_v) =
                    (first.u, first.v, first.u, first.v);
                for p in &vertices[1..] {
                    min_u = min_u.min(p.u);
                    min_v = min_v.min(p.v);
                    max_u = max_u.max(p.u);
                    max_v = max_v.max(p.v);
                }
                Some((Point2::new(min_u, min_v), Point2::new(max_u, max_v)))
            }
            Self::Circle { center, radius } => {
                let r = radius.get();
                Some((
                    Point2::new(center.u - r, center.v - r),
                    Point2::new(center.u + r, center.v + r),
                ))
            }
            Self::CircularArcLoop(segments) => {
                if segments.is_empty() {
                    return None;
                }
                let (mut min_u, mut min_v, mut max_u, mut max_v) = (
                    f64::INFINITY,
                    f64::INFINITY,
                    f64::NEG_INFINITY,
                    f64::NEG_INFINITY,
                );
                for segment in segments {
                    match segment {
                        ProfileBoundarySegment::Line { start, end } => {
                            min_u = min_u.min(start.u).min(end.u);
                            min_v = min_v.min(start.v).min(end.v);
                            max_u = max_u.max(start.u).max(end.u);
                            max_v = max_v.max(start.v).max(end.v);
                        }
                        ProfileBoundarySegment::Arc { center, radius, .. } => {
                            let r = radius.get();
                            min_u = min_u.min(center.u - r);
                            min_v = min_v.min(center.v - r);
                            max_u = max_u.max(center.u + r);
                            max_v = max_v.max(center.v + r);
                        }
                    }
                }
                Some((Point2::new(min_u, min_v), Point2::new(max_u, max_v)))
            }
            Self::CertifiedLoop(_) => None,
        }
    }

    /// Bounding box of guaranteed points on the boundary (exact for polygons
    /// and circles; endpoint box for arc loops).
    fn sample_bounds(&self) -> Option<(Point2, Point2)> {
        match self {
            Self::Polygon(_) | Self::Circle { .. } => self.outer_bounds(),
            Self::CircularArcLoop(segments) => {
                if segments.is_empty() {
                    return None;
                }
                let (mut min_u, mut min_v, mut max_u, mut max_v) = (
                    f64::INFINITY,
                    f64::INFINITY,
                    f64::NEG_INFINITY,
                    f64::NEG_INFINITY,
                );
                for segment in segments {
                    let (start, end) = boundary_segment_endpoints(segment);
                    min_u = min_u.min(start.u).min(end.u);
                    min_v = min_v.min(start.v).min(end.v);
                    max_u = max_u.max(start.u).max(end.u);
                    max_v = max_v.max(start.v).max(end.v);
                }
                Some((Point2::new(min_u, min_v), Point2::new(max_u, max_v)))
            }
            Self::CertifiedLoop(_) => None,
        }
    }

    fn contains_point(&self, point: Point2) -> bool {
        if let Some((min, max)) = self.outer_bounds() {
            if point.u < min.u || point.u > max.u || point.v < min.v || point.v > max.v {
                return false;
            }
        }
        match self {
            Self::Polygon(vertices) => point_in_polygon(point, vertices),
            Self::CircularArcLoop(segments) => point_in_circular_arc_loop(point, segments),
            Self::Circle { center, radius } => point_distance(*center, point) < radius.get(),
            Self::CertifiedLoop(loop_) => loop_.contains_point(point),
        }
    }

    fn strictly_contains(&self, inner: &Self) -> bool {
        if let (Some((outer_min, outer_max)), Some((inner_min, inner_max))) =
            (self.outer_bounds(), inner.sample_bounds())
        {
            if inner_min.u <= outer_min.u
                || inner_max.u >= outer_max.u
                || inner_min.v <= outer_min.v
                || inner_max.v >= outer_max.v
            {
                return false;
            }
        }
        match (self, inner) {
            (Self::Polygon(outer), Self::Polygon(inner)) => polygon_strictly_contains(outer, inner),
            (
                Self::Circle {
                    center: outer_center,
                    radius: outer_radius,
                },
                Self::Circle {
                    center: inner_center,
                    radius: inner_radius,
                },
            ) => {
                point_distance(*outer_center, *inner_center) + inner_radius.get()
                    < outer_radius.get()
            }
            (Self::Polygon(outer), Self::Circle { center, radius }) => {
                point_in_polygon(*center, outer)
                    && polygon_edges(outer)
                        .all(|edge| point_segment_distance(*center, edge) > radius.get())
            }
            (Self::CircularArcLoop(outer), Self::Circle { center, radius }) => {
                point_in_circular_arc_loop(*center, outer)
                    && outer.iter().all(|segment| {
                        point_boundary_segment_distance(*center, segment) > radius.get()
                    })
            }
            (Self::Circle { center, radius }, Self::Polygon(inner)) => inner
                .iter()
                .all(|point| point_distance(*center, *point) < radius.get()),
            (Self::Circle { center, radius }, Self::CircularArcLoop(inner)) => inner
                .iter()
                .all(|segment| boundary_segment_max_distance(*center, segment) < radius.get()),
            (Self::Polygon(outer), Self::CircularArcLoop(inner)) => {
                !polygon_arc_loop_intersects(outer, inner)
                    && inner.first().is_some_and(|segment| {
                        point_in_polygon(boundary_segment_endpoints(segment).0, outer)
                    })
            }
            (Self::CircularArcLoop(outer), Self::Polygon(inner)) => {
                !polygon_arc_loop_intersects(inner, outer)
                    && inner
                        .first()
                        .is_some_and(|point| point_in_circular_arc_loop(*point, outer))
            }
            (Self::CircularArcLoop(outer), Self::CircularArcLoop(inner)) => {
                !arc_loops_intersect(outer, inner)
                    && inner.first().is_some_and(|segment| {
                        point_in_circular_arc_loop(boundary_segment_endpoints(segment).0, outer)
                    })
            }
            (outer, inner) => {
                let Some(outer) = outer.certified_loop() else {
                    return false;
                };
                let Some(inner) = inner.certified_loop() else {
                    return false;
                };
                outer.strictly_contains(&inner)
            }
        }
    }

    fn is_provably_disjoint(&self, other: &Self) -> bool {
        if !matches!(self, Self::CertifiedLoop(_)) && !matches!(other, Self::CertifiedLoop(_)) {
            if let (Some((a_min, a_max)), Some((b_min, b_max))) =
                (self.outer_bounds(), other.outer_bounds())
            {
                if a_max.u < b_min.u || b_max.u < a_min.u || a_max.v < b_min.v || b_max.v < a_min.v
                {
                    return true;
                }
            }
        }
        let intersects = match (self, other) {
            (Self::Polygon(left), Self::Polygon(right)) => polygon_edges(left).any(|left_edge| {
                polygon_edges(right).any(|right_edge| segments_intersect(left_edge, right_edge))
            }),
            (
                Self::Circle {
                    center: left_center,
                    radius: left_radius,
                },
                Self::Circle {
                    center: right_center,
                    radius: right_radius,
                },
            ) => {
                point_distance(*left_center, *right_center)
                    <= left_radius.get() + right_radius.get()
            }
            (Self::Polygon(polygon), Self::Circle { center, radius })
            | (Self::Circle { center, radius }, Self::Polygon(polygon)) => polygon_edges(polygon)
                .any(|edge| point_segment_distance(*center, edge) <= radius.get()),
            (Self::Polygon(polygon), Self::CircularArcLoop(arc_loop))
            | (Self::CircularArcLoop(arc_loop), Self::Polygon(polygon)) => {
                polygon_arc_loop_intersects(polygon, arc_loop)
            }
            (Self::CircularArcLoop(left), Self::CircularArcLoop(right)) => {
                arc_loops_intersect(left, right)
            }
            (Self::CircularArcLoop(arc_loop), Self::Circle { center, radius })
            | (Self::Circle { center, radius }, Self::CircularArcLoop(arc_loop)) => arc_loop
                .iter()
                .any(|segment| point_boundary_segment_distance(*center, segment) <= radius.get()),
            (Self::CertifiedLoop(_), _) | (_, Self::CertifiedLoop(_)) => {
                let (Some(left), Some(right)) = (self.certified_loop(), other.certified_loop())
                else {
                    return false;
                };
                !certified_pieces_separated(&left.pieces, &right.pieces)
            }
        };
        !intersects && !self.strictly_contains(other) && !other.strictly_contains(self)
    }

    fn certified_loop(&self) -> Option<std::borrow::Cow<'_, CertifiedProfileLoop>> {
        use std::borrow::Cow;

        match self {
            Self::Polygon(vertices) => {
                CertifiedProfileLoop::from_vertices(vertices).map(Cow::Owned)
            }
            Self::CircularArcLoop(segments) => {
                CertifiedProfileLoop::from_segments(segments.iter().copied()).map(Cow::Owned)
            }
            Self::Circle { center, radius } => {
                CertifiedProfileLoop::from_segments([ProfileBoundarySegment::Arc {
                    center: *center,
                    radius: *radius,
                    start_angle: 0.0,
                    end_angle: std::f64::consts::TAU,
                }])
                .map(Cow::Owned)
            }
            Self::CertifiedLoop(loop_) => Some(Cow::Borrowed(loop_)),
        }
    }
}

impl CertifiedProfileLoop {
    /// Fewer than three chords bound no area; one arc can close a loop.
    fn new(pieces: Vec<CertifiedPiece>) -> Option<Self> {
        (pieces.len() >= 3 || pieces.iter().any(CertifiedPiece::is_arc)).then_some(Self { pieces })
    }

    fn from_vertices(vertices: &[Point2]) -> Option<Self> {
        Self::from_segments(
            polygon_edges(vertices).map(|(start, end)| ProfileBoundarySegment::Line { start, end }),
        )
    }

    fn from_segments(segments: impl IntoIterator<Item = ProfileBoundarySegment>) -> Option<Self> {
        Self::new(segments.into_iter().map(CertifiedPiece::Exact).collect())
    }

    /// A point outside every tube has the winding number of the chord and
    /// exact-segment loop, because each span deforms to its chord inside its
    /// own tube without crossing the point.
    fn contains_point(&self, point: Point2) -> bool {
        self.pieces.iter().all(|piece| piece.clears_point(point))
            && point_in_segment_loop(point, self.pieces.iter().map(CertifiedPiece::segment))
    }

    fn strictly_contains(&self, inner: &Self) -> bool {
        inner
            .pieces
            .first()
            .is_some_and(|piece| self.contains_point(piece.start()))
            && certified_pieces_separated(&self.pieces, &inner.pieces)
    }
}

impl CertifiedPiece {
    fn is_arc(&self) -> bool {
        matches!(self, Self::Exact(ProfileBoundarySegment::Arc { .. }))
    }

    /// The exact segment, or the chord of a tube.
    fn segment(&self) -> ProfileBoundarySegment {
        match *self {
            Self::Exact(segment) => segment,
            Self::Tube(tube) => ProfileBoundarySegment::Line {
                start: tube.start,
                end: tube.end,
            },
        }
    }

    fn start(&self) -> Point2 {
        boundary_segment_endpoints(&self.segment()).0
    }

    fn end(&self) -> Point2 {
        boundary_segment_endpoints(&self.segment()).1
    }

    /// A box around the piece: an arc's whole circle, or a tube's chord
    /// widened by its error.
    fn bounds(&self) -> [Point2; 2] {
        let (first, second, margin) = match *self {
            Self::Exact(ProfileBoundarySegment::Line { start, end }) => (start, end, 0.0),
            Self::Exact(ProfileBoundarySegment::Arc { center, radius, .. }) => {
                (center, center, radius.get())
            }
            Self::Tube(tube) => (tube.start, tube.end, tube.error),
        };
        [
            Point2::new(
                first.u.min(second.u) - margin,
                first.v.min(second.v) - margin,
            ),
            Point2::new(
                first.u.max(second.u) + margin,
                first.v.max(second.v) + margin,
            ),
        ]
    }

    /// Whether `point` is off the piece, or outside the tube of a NURBS span.
    fn clears_point(&self, point: Point2) -> bool {
        self.clears_point_by(point, 0.0)
    }

    /// Whether `point` lies farther than `margin` from the piece, or from the
    /// tube of a NURBS span.
    fn clears_point_by(&self, point: Point2, margin: f64) -> bool {
        match self {
            Self::Exact(segment) => point_boundary_segment_distance(point, segment) > margin,
            Self::Tube(tube) => {
                point_segment_distance(point, (tube.start, tube.end)) > tube.error + margin
            }
        }
    }

    /// The piece traversed from its end to its start.
    fn reversed(&self) -> Self {
        match *self {
            Self::Exact(ProfileBoundarySegment::Line { start, end }) => {
                Self::Exact(ProfileBoundarySegment::Line {
                    start: end,
                    end: start,
                })
            }
            Self::Exact(ProfileBoundarySegment::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            }) => Self::Exact(ProfileBoundarySegment::Arc {
                center,
                radius,
                start_angle: end_angle,
                end_angle: start_angle,
            }),
            Self::Tube(tube) => Self::Tube(CertifiedCurveTube {
                start: tube.end,
                end: tube.start,
                error: tube.error,
            }),
        }
    }

    /// Whether the two pieces provably have no common point.
    fn separated_from(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Exact(left), Self::Exact(right)) => !boundary_segments_intersect(left, right),
            (Self::Exact(segment), Self::Tube(tube)) | (Self::Tube(tube), Self::Exact(segment)) => {
                chord_boundary_segment_distance((tube.start, tube.end), segment) > tube.error
            }
            (Self::Tube(left), Self::Tube(right)) => {
                segment_distance((left.start, left.end), (right.start, right.end))
                    > left.error + right.error
            }
        }
    }
}

/// Tests only the piece pairs whose widened bounds overlap, by a sweep
/// along `u`.
fn certified_pieces_separated(left: &[CertifiedPiece], right: &[CertifiedPiece]) -> bool {
    let mut events = Vec::with_capacity(left.len() + right.len());
    for (side, pieces) in [(0_usize, left), (1, right)] {
        for piece in pieces {
            let Some(bounds) = sweep_bounds(piece) else {
                return left
                    .iter()
                    .all(|left| right.iter().all(|right| left.separated_from(right)));
            };
            events.push((side, bounds, piece));
        }
    }
    events.sort_by(|first, second| first.1[0].u.total_cmp(&second.1[0].u));
    let mut active: [Vec<([Point2; 2], &CertifiedPiece)>; 2] = [Vec::new(), Vec::new()];
    for (side, bounds, piece) in events {
        let [low, high] = bounds;
        let others = &mut active[1 - side];
        others.retain(|([_, other_high], _)| other_high.u >= low.u);
        let touches = others.iter().any(|([other_low, other_high], other)| {
            other_low.v <= high.v
                && low.v <= other_high.v
                && !if side == 0 {
                    piece.separated_from(other)
                } else {
                    other.separated_from(piece)
                }
        });
        if touches {
            return false;
        }
        active[side].push((bounds, piece));
    }
    true
}

/// The bounds of `piece` widened by `CERTIFIED_SWEEP_BOUNDS_SLACK` of their
/// magnitude, so that a pair the sweep skips is apart by more than the
/// rounding of `CertifiedPiece::separated_from`; `None` for a bound that
/// is not finite.
fn sweep_bounds(piece: &CertifiedPiece) -> Option<[Point2; 2]> {
    let [low, high] = piece.bounds();
    let magnitude = [low.u, low.v, high.u, high.v]
        .into_iter()
        .map(f64::abs)
        .fold(1.0_f64, f64::max);
    let slack = CERTIFIED_SWEEP_BOUNDS_SLACK * magnitude;
    let widened = [
        Point2::new(low.u - slack, low.v - slack),
        Point2::new(high.u + slack, high.v + slack),
    ];
    widened
        .iter()
        .all(|point| point.u.is_finite() && point.v.is_finite())
        .then_some(widened)
}

/// Whether each of `points` lies inside the closed profile loop `profile`;
/// `None` when the loop's boundary is not resolved.
pub(super) fn profile_loop_contains_points(
    profile: &[crate::design::sketches::SketchEntityUse],
    entities: &[crate::design::sketches::SketchEntity],
    points: &[Point2],
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<bool>>, CodecError> {
    let boundary = geometric!(profile_boundary(
        profile,
        &ProfileEntities::new(entities),
        tolerance,
        work,
        ctx
    )?);
    Ok(Some(
        points
            .iter()
            .map(|point| boundary.contains_point(*point))
            .collect(),
    ))
}

fn profile_boundary(
    profile: &[crate::design::sketches::SketchEntityUse],
    sources: &ProfileEntities<'_>,
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<Option<ProfileBoundary>, CodecError> {
    let entities = sources.entities;
    if let [use_] = profile {
        let entity = geometric!(work.find_entity(entities, &use_.entity));
        if let SketchGeometry::Curve(PlanarCurve::Circle { center, radius }) = entity.geometry {
            return Ok(Some(ProfileBoundary::Circle {
                center: center.get(),
                radius,
            }));
        }
    }
    if let Some(polygon) = line_profile_vertices(profile, entities, tolerance, work) {
        return Ok(Some(ProfileBoundary::Polygon(polygon)));
    }
    if let Some(arc_loop) = circular_arc_profile_segments(profile, entities, tolerance, work) {
        return Ok(Some(ProfileBoundary::CircularArcLoop(arc_loop)));
    }
    Ok(
        certified_profile_loop(profile, sources, tolerance, work, ctx)?
            .map(ProfileBoundary::CertifiedLoop),
    )
}

/// The entities that profile loops are read from, with the scale of their
/// endpoints computed once, on first use.
struct ProfileEntities<'a> {
    entities: &'a [crate::design::sketches::SketchEntity],
    scale: Cell<Option<f64>>,
}

impl<'a> ProfileEntities<'a> {
    fn new(entities: &'a [crate::design::sketches::SketchEntity]) -> Self {
        Self {
            entities,
            scale: Cell::new(None),
        }
    }

    /// The largest endpoint coordinate magnitude of the entities, and at
    /// least 1.
    fn scale(
        &self,
        work: &ProfileGeometryWork,
        ctx: &DecodeContext<'_>,
    ) -> Result<f64, CodecError> {
        if let Some(scale) = self.scale.get() {
            return Ok(scale);
        }
        let scale = work.entity_scale(self.entities, || {
            let mut scale = 1.0_f64;
            for entity in self.entities {
                if let Some(ends) = sketch_entity_endpoints(entity, ctx)? {
                    for point in ends {
                        scale = scale.max(point.u.abs()).max(point.v.abs());
                    }
                }
            }
            Ok(scale)
        })?;
        self.scale.set(Some(scale));
        Ok(scale)
    }
}

fn certified_profile_loop(
    profile: &[crate::design::sketches::SketchEntityUse],
    sources: &ProfileEntities<'_>,
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<Option<CertifiedProfileLoop>, CodecError> {
    let entities = sources.entities;
    let scale = sources.scale(work, ctx)?;
    // The tube need only separate the selected point and peer boundaries; it
    // is not a geometric approximation exposed by the codec.  A square-root
    // scale keeps the conservative tube practical while exact boundary tests
    // continue to govern the source linear tolerance.
    let target_error = (tolerance * scale).sqrt().max(64.0 * f64::EPSILON * scale);
    let mut pieces = Vec::new();
    let mut previous_end = None;
    for use_ in profile {
        let entity = geometric!(work.find_entity(entities, &use_.entity));
        let entity_pieces = if let Some(segment) = profile_use_segment(entity, use_.reversed) {
            vec![CertifiedPiece::Exact(segment)]
        } else if let Some(ellipse) = EllipseArc::of(&entity.geometry) {
            geometric!(ellipse_pieces(&ellipse, use_.reversed, target_error, work))
        } else {
            let SketchGeometry::Curve(PlanarCurve::Nurbs(curve)) = &entity.geometry else {
                return Ok(None);
            };
            if curve.periodic() {
                return Ok(None);
            }
            let mut tubes = geometric!(certified_nurbs_tubes(curve, target_error, work, ctx)?);
            if use_.reversed {
                tubes.reverse();
                for tube in &mut tubes {
                    std::mem::swap(&mut tube.start, &mut tube.end);
                }
            }
            tubes.into_iter().map(CertifiedPiece::Tube).collect()
        };
        let first = geometric!(entity_pieces.first()).start();
        if previous_end.is_some_and(|end| point_distance(end, first) > tolerance) {
            return Ok(None);
        }
        previous_end = entity_pieces.last().map(CertifiedPiece::end);
        pieces.extend(entity_pieces);
    }
    if previous_end.is_none_or(|end| {
        pieces
            .first()
            .is_none_or(|first| point_distance(end, first.start()) > tolerance)
    }) {
        return Ok(None);
    }
    Ok(CertifiedProfileLoop::new(pieces))
}

fn certified_nurbs_tubes(
    curve: &PcurveNurbs,
    target_error: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<CertifiedCurveTube>>, CodecError> {
    certified_nurbs_tubes_in_range(curve, None, target_error, work, ctx)
}

fn certified_nurbs_tubes_in_range(
    curve: &PcurveNurbs,
    parameter_range: Option<[f64; 2]>,
    target_error: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<CertifiedCurveTube>>, CodecError> {
    let speed = geometric!(nurbs_speed_bound(curve));
    let degree = index_from_u32(curve.degree());
    let knots = curve.knots();
    let lanes = PcurveEvaluatorLanes::new(curve.pole_rows());
    let count = lanes.points().len();
    let mut tubes = Vec::new();
    for span in knots[degree..=count].windows(2) {
        let (a, b) = match parameter_range {
            Some([sub_lo, sub_hi]) => {
                let lo = span[0].max(sub_lo.min(sub_hi));
                let hi = span[1].min(sub_lo.max(sub_hi));
                if lo >= hi {
                    continue;
                }
                (lo, hi)
            }
            None => {
                if span[0] == span[1] {
                    continue;
                }
                (span[0], span[1])
            }
        };
        let width = b - a;
        let travel_bound = if width.is_finite() {
            speed * width
        } else if speed <= 1.0 {
            speed * b - speed * a
        } else {
            return Ok(None);
        };
        let subdivisions = geometric!(subdivision_count(travel_bound, target_error, work));
        let subdivisions_float = geometric!(f64_from_index(subdivisions));
        let error = travel_bound / subdivisions_float;
        for index in 0..subdivisions {
            let parameter = |ordinal: usize| {
                let ordinal = f64_from_index(ordinal)?;
                let fraction = ordinal / subdivisions_float;
                if width.is_finite() {
                    Some(a + width * ordinal / subdivisions_float)
                } else {
                    Some(a.mul_add(1.0 - fraction, b * fraction))
                }
            };
            let start = *geometric!(cadmpeg_ir::eval::finite_or_refusal(
                cadmpeg_ir::eval::nurbs_pcurve_uv(
                    ctx,
                    curve.degree(),
                    knots,
                    lanes.points(),
                    lanes.weights(),
                    geometric!(parameter(index)),
                )
            )?)
            .as_raw();
            let end = *geometric!(cadmpeg_ir::eval::finite_or_refusal(
                cadmpeg_ir::eval::nurbs_pcurve_uv(
                    ctx,
                    curve.degree(),
                    knots,
                    lanes.points(),
                    lanes.weights(),
                    geometric!(parameter(index + 1)),
                )
            )?)
            .as_raw();
            tubes.push(CertifiedCurveTube { start, end, error });
        }
    }
    Ok((!tubes.is_empty()).then_some(tubes))
}

fn subdivision_count(
    travel_bound: f64,
    target_error: f64,
    work: &ProfileGeometryWork,
) -> Option<usize> {
    if !travel_bound.is_finite()
        || travel_bound < 0.0
        || !target_error.is_finite()
        || target_error <= 0.0
    {
        return None;
    }
    let count = (travel_bound / target_error).ceil().max(1.0);
    if count > MAX_SUBDIVISIONS {
        work.densification_skipped.set(true);
        return None;
    }
    truncate_f64_to_usize(count)
}

fn nurbs_speed_bound(curve: &PcurveNurbs) -> Option<f64> {
    cadmpeg_ir::geometry::nurbs::bounds::speed_bound_by(
        curve.degree(),
        curve.knots(),
        curve.pole_rows().count(),
        |index| {
            curve.pole_rows().point_at(index).map(|point| {
                let point = point.get();
                [point.u, point.v]
            })
        },
        |index| curve.pole_rows().weight_at(index).unwrap_or(1.0),
        [0.0, 0.0],
    )
    .map(cadmpeg_ir::scalar::FiniteReal::get)
}

fn circular_arc_profile_segments(
    profile: &[crate::design::sketches::SketchEntityUse],
    entities: &[crate::design::sketches::SketchEntity],
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> Option<Vec<ProfileBoundarySegment>> {
    let mut segments = Vec::new();
    let mut previous_end = None;
    for use_ in profile {
        let entity = work.find_entity(entities, &use_.entity)?;
        let segment = profile_use_segment(entity, use_.reversed)?;
        let (start, end) = boundary_segment_endpoints(&segment);
        if previous_end.is_some_and(|previous| point_distance(previous, start) > tolerance) {
            return None;
        }
        previous_end = Some(end);
        segments.push(segment);
    }
    let first_start = segments.first().map(boundary_segment_endpoints)?.0;
    (segments.len() >= 2
        && previous_end.is_some_and(|end| point_distance(end, first_start) <= tolerance))
    .then_some(segments)
}

/// The sketch line or circular arc of one profile use, in use direction.
fn profile_use_segment(
    entity: &crate::design::sketches::SketchEntity,
    reversed: bool,
) -> Option<ProfileBoundarySegment> {
    match entity.geometry {
        SketchGeometry::Curve(PlanarCurve::Line { start, end }) => {
            let [start, end] = if reversed { [end, start] } else { [start, end] };
            Some(ProfileBoundarySegment::Line {
                start: start.get(),
                end: end.get(),
            })
        }
        SketchGeometry::Curve(PlanarCurve::Arc {
            center,
            radius,
            start: start_angle,
            end: end_angle,
        }) => {
            let (start_angle, end_angle) = if reversed {
                (end_angle.get(), start_angle.get())
            } else {
                (start_angle.get(), end_angle.get())
            };
            Some(ProfileBoundarySegment::Arc {
                center: center.get(),
                radius,
                start_angle,
                end_angle,
            })
        }
        _ => None,
    }
}

fn line_profile_vertices(
    profile: &[crate::design::sketches::SketchEntityUse],
    entities: &[crate::design::sketches::SketchEntity],
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> Option<Vec<Point2>> {
    let mut vertices = Vec::new();
    let mut previous_end = None;
    for use_ in profile {
        let entity = work.find_entity(entities, &use_.entity)?;
        let SketchGeometry::Curve(PlanarCurve::Line { start, end }) = entity.geometry else {
            return None;
        };
        let (start, end) = (start.get(), end.get());
        let [start, end] = if use_.reversed {
            [end, start]
        } else {
            [start, end]
        };
        if previous_end.is_some_and(|previous| point_distance(previous, start) > tolerance) {
            return None;
        }
        vertices.push(start);
        previous_end = Some(end);
    }
    if vertices.len() < 3
        || previous_end.is_none_or(|end| point_distance(end, vertices[0]) > tolerance)
    {
        return None;
    }
    Some(vertices)
}

fn boundary_segment_endpoints(segment: &ProfileBoundarySegment) -> (Point2, Point2) {
    match segment {
        ProfileBoundarySegment::Line { start, end } => (*start, *end),
        ProfileBoundarySegment::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => {
            let radius = radius.get();
            (
                Point2::new(
                    center.u + radius * start_angle.cos(),
                    center.v + radius * start_angle.sin(),
                ),
                Point2::new(
                    center.u + radius * end_angle.cos(),
                    center.v + radius * end_angle.sin(),
                ),
            )
        }
    }
}

fn point_in_circular_arc_loop(point: Point2, segments: &[ProfileBoundarySegment]) -> bool {
    point_in_segment_loop(point, segments.iter().copied())
}

fn point_in_segment_loop(
    point: Point2,
    segments: impl Iterator<Item = ProfileBoundarySegment>,
) -> bool {
    segments
        .map(|segment| match segment {
            ProfileBoundarySegment::Line { start, end } => {
                let crosses_up = start.v <= point.v && point.v < end.v;
                let crosses_down = end.v <= point.v && point.v < start.v;
                if !(crosses_up || crosses_down)
                    || point.u
                        >= start.u + (point.v - start.v) * (end.u - start.u) / (end.v - start.v)
                {
                    0
                } else if crosses_up {
                    1
                } else {
                    -1
                }
            }
            ProfileBoundarySegment::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } => horizontal_ray_arc_winding(point, center, radius.get(), start_angle, end_angle),
        })
        .sum::<i32>()
        != 0
}

fn horizontal_ray_arc_winding(
    point: Point2,
    center: Point2,
    radius: f64,
    start_angle: f64,
    end_angle: f64,
) -> i32 {
    let ordinate = (point.v - center.v) / radius;
    if ordinate.abs() > 1.0 {
        return 0;
    }
    let principal = ordinate.asin();
    let sweep = end_angle - start_angle;
    let angles = if principal.cos().abs() <= EPS_GEOMETRY_HORIZONTAL_RAY_ARC_WINDING_E12 {
        [Some(principal), None]
    } else {
        [Some(principal), Some(std::f64::consts::PI - principal)]
    };
    angles
        .into_iter()
        .flatten()
        .filter(|angle| center.u + radius * angle.cos() > point.u)
        .filter_map(|angle| {
            let parameter = directed_angle_parameter(angle, start_angle, end_angle)?;
            let derivative = radius * angle.cos() * sweep;
            let second_derivative = -radius * angle.sin() * sweep * sweep;
            let direction = if parameter <= EPS_GEOMETRY_HORIZONTAL_RAY_ARC_WINDING_E12
                && derivative.abs() <= EPS_GEOMETRY_HORIZONTAL_RAY_ARC_WINDING_E12
            {
                second_derivative
            } else if parameter >= 1.0 - EPS_GEOMETRY_HORIZONTAL_RAY_ARC_WINDING_E12
                && derivative.abs() <= EPS_GEOMETRY_HORIZONTAL_RAY_ARC_WINDING_E12
            {
                -second_derivative
            } else {
                derivative
            };
            if parameter <= EPS_GEOMETRY_HORIZONTAL_RAY_ARC_WINDING_E12 {
                (direction > 0.0).then_some(1)
            } else if parameter >= 1.0 - EPS_GEOMETRY_HORIZONTAL_RAY_ARC_WINDING_E12 {
                (direction < 0.0).then_some(-1)
            } else if direction > EPS_GEOMETRY_HORIZONTAL_RAY_ARC_WINDING_E12 {
                Some(1)
            } else if direction < -EPS_GEOMETRY_HORIZONTAL_RAY_ARC_WINDING_E12 {
                Some(-1)
            } else {
                None
            }
        })
        .sum()
}

pub(super) fn directed_angle_parameter(angle: f64, start: f64, end: f64) -> Option<f64> {
    let sweep = end - start;
    if sweep == 0.0 || sweep.abs() > std::f64::consts::TAU {
        return None;
    }
    let displacement = if sweep > 0.0 {
        (angle - start).rem_euclid(std::f64::consts::TAU)
    } else {
        -(start - angle).rem_euclid(std::f64::consts::TAU)
    };
    (displacement.abs() <= sweep.abs()).then_some(displacement / sweep)
}

fn point_boundary_segment_distance(point: Point2, segment: &ProfileBoundarySegment) -> f64 {
    match segment {
        ProfileBoundarySegment::Line { start, end } => {
            point_segment_distance(point, (*start, *end))
        }
        ProfileBoundarySegment::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => {
            let radius = radius.get();
            let endpoint_distance = [*start_angle, *end_angle]
                .into_iter()
                .map(|angle| {
                    point_distance(
                        point,
                        Point2::new(
                            center.u + radius * angle.cos(),
                            center.v + radius * angle.sin(),
                        ),
                    )
                })
                .fold(f64::INFINITY, f64::min);
            let angle = (point.v - center.v).atan2(point.u - center.u);
            if directed_angle_parameter(angle, *start_angle, *end_angle).is_some() {
                endpoint_distance.min((point_distance(point, *center) - radius).abs())
            } else {
                endpoint_distance
            }
        }
    }
}

/// Answer the distance from the segment `chord` to a sketch line or arc.
///
/// A chord that does not meet the arc is nearest to it at an end of either
/// curve, or at the arc point nearest the chord's supporting line: an interior
/// pair is a local minimum only where the joining segment is normal to both
/// curves, which puts the arc point on the line's perpendicular through the
/// center, on the side toward the line.
fn chord_boundary_segment_distance(
    chord: (Point2, Point2),
    segment: &ProfileBoundarySegment,
) -> f64 {
    let ProfileBoundarySegment::Arc {
        center,
        radius,
        start_angle,
        end_angle,
    } = *segment
    else {
        let (start, end) = boundary_segment_endpoints(segment);
        return segment_distance(chord, (start, end));
    };
    // A chord wholly outside or wholly inside the circle cannot meet the arc;
    // only a chord across it needs the exact intersection test.
    let farthest = point_distance(center, chord.0).max(point_distance(center, chord.1));
    if point_segment_distance(center, chord) <= radius.get()
        && radius.get() <= farthest
        && line_arc_intersection_points(chord, segment)
            .is_some_and(|points| points.iter().any(Option::is_some))
    {
        return 0.0;
    }
    let (arc_start, arc_end) = boundary_segment_endpoints(segment);
    let mut distance = [
        point_boundary_segment_distance(chord.0, segment),
        point_boundary_segment_distance(chord.1, segment),
        point_segment_distance(arc_start, chord),
        point_segment_distance(arc_end, chord),
    ]
    .into_iter()
    .fold(f64::INFINITY, f64::min);
    let foot = cadmpeg_ir::math::planar::line_projection_parameter(chord.0, chord.1, center)
        .and_then(|parameter| {
            Some(Point2::new(
                cadmpeg_ir::math::interpolate(chord.0.u, chord.1.u, parameter.get())?.get(),
                cadmpeg_ir::math::interpolate(chord.0.v, chord.1.v, parameter.get())?.get(),
            ))
        });
    if let Some(foot) = foot {
        let angle = (foot.v - center.v).atan2(foot.u - center.u);
        if directed_angle_parameter(angle, start_angle, end_angle).is_some() {
            let nearest = Point2::new(
                center.u + radius.get() * angle.cos(),
                center.v + radius.get() * angle.sin(),
            );
            distance = distance.min(point_segment_distance(nearest, chord));
        }
    }
    distance
}

fn boundary_segment_max_distance(point: Point2, segment: &ProfileBoundarySegment) -> f64 {
    let (start, end) = boundary_segment_endpoints(segment);
    let endpoint_distance = point_distance(point, start).max(point_distance(point, end));
    let ProfileBoundarySegment::Arc {
        center,
        radius,
        start_angle,
        end_angle,
    } = segment
    else {
        return endpoint_distance;
    };
    let radius = radius.get();
    let farthest_angle = (point.v - center.v).atan2(point.u - center.u) + std::f64::consts::PI;
    if directed_angle_parameter(farthest_angle, *start_angle, *end_angle).is_some() {
        endpoint_distance.max(point_distance(point, *center) + radius)
    } else {
        endpoint_distance
    }
}

pub(super) fn ray_crosses(point: Point2, start: Point2, end: Point2) -> bool {
    (start.v > point.v) != (end.v > point.v)
        && point.u < start.u + (point.v - start.v) * (end.u - start.u) / (end.v - start.v)
}

pub(super) fn point_in_polygon(point: Point2, vertices: &[Point2]) -> bool {
    let Some(&last) = vertices.last() else {
        return false;
    };
    let mut inside = false;
    let mut start = last;
    for &end in vertices {
        if ray_crosses(point, start, end) {
            inside = !inside;
        }
        start = end;
    }
    inside
}

fn polygon_strictly_contains(outer: &[Point2], inner: &[Point2]) -> bool {
    inner.iter().all(|point| point_in_polygon(*point, outer))
        && !polygon_edges(outer).any(|outer_edge| {
            polygon_edges(inner).any(|inner_edge| segments_intersect(outer_edge, inner_edge))
        })
}

fn polygon_edges(vertices: &[Point2]) -> impl Iterator<Item = (Point2, Point2)> + '_ {
    vertices
        .iter()
        .copied()
        .zip(vertices.iter().copied().cycle().skip(1))
        .take(vertices.len())
}

/// Answer the distance from `point` to the segment `start`-`end`.
///
/// The segment carries the parameter interval `[0, 1]`, so restricting the
/// projection parameter to that interval is the segment's own definition
/// rather than a correction. A projection outside the interval is not an
/// error: it states that the point projects onto the supporting line beyond an
/// end, and the nearest point of the segment is then that end.
pub(super) fn point_segment_distance(point: Point2, (start, end): (Point2, Point2)) -> f64 {
    const SAFE_BOUND: f64 = 1.0e100;
    const SAFE_MIN_LEN_SQ: f64 = 1.0e-100;
    let dx = end.u - start.u;
    let dy = end.v - start.v;
    let px = point.u - start.u;
    let py = point.v - start.v;
    if dx.abs() < SAFE_BOUND
        && dy.abs() < SAFE_BOUND
        && px.abs() < SAFE_BOUND
        && py.abs() < SAFE_BOUND
    {
        let len_sq = dx * dx + dy * dy;
        if len_sq > SAFE_MIN_LEN_SQ {
            let t = ((px * dx + py * dy) / len_sq).clamp(0.0, 1.0);
            let rx = px - t * dx;
            let ry = py - t * dy;
            let dist_sq = rx * rx + ry * ry;
            if dist_sq == 0.0 {
                return 0.0;
            }
            if dist_sq > SAFE_MIN_LEN_SQ && dist_sq.is_finite() {
                return dist_sq.sqrt();
            }
        }
    }
    let Some(parameter) = cadmpeg_ir::math::planar::line_projection_parameter(start, end, point)
    else {
        return point_distance(point, start).min(point_distance(point, end));
    };
    let parameter = parameter.get().clamp(0.0, 1.0);
    let (Some(u), Some(v)) = (
        cadmpeg_ir::math::interpolate(start.u, end.u, parameter),
        cadmpeg_ir::math::interpolate(start.v, end.v, parameter),
    ) else {
        return f64::INFINITY;
    };
    point_distance(point, Point2::new(u.get(), v.get()))
}

fn segment_distance(left: (Point2, Point2), right: (Point2, Point2)) -> f64 {
    if segments_intersect(left, right) {
        0.0
    } else {
        [
            point_segment_distance(left.0, right),
            point_segment_distance(left.1, right),
            point_segment_distance(right.0, left),
            point_segment_distance(right.1, left),
        ]
        .into_iter()
        .fold(f64::INFINITY, f64::min)
    }
}

fn segments_intersect(left: (Point2, Point2), right: (Point2, Point2)) -> bool {
    use cadmpeg_ir::math::planar::orientation;
    use std::cmp::Ordering::Equal;
    let overlaps = |a: f64, b: f64, c: f64, d: f64| a.min(b) <= c.max(d) && c.min(d) <= a.max(b);
    if !overlaps(left.0.u, left.1.u, right.0.u, right.1.u)
        || !overlaps(left.0.v, left.1.v, right.0.v, right.1.v)
    {
        return false;
    }
    let [Some(a), Some(b), Some(c), Some(d)] = [
        orientation(left.0, left.1, right.0),
        orientation(left.0, left.1, right.1),
        orientation(right.0, right.1, left.0),
        orientation(right.0, right.1, left.1),
    ] else {
        return false;
    };
    (a == Equal || b == Equal || a != b) && (c == Equal || d == Equal || c != d)
}

fn polygon_arc_loop_intersects(polygon: &[Point2], arc_loop: &[ProfileBoundarySegment]) -> bool {
    polygon_edges(polygon).any(|(start, end)| {
        let line = ProfileBoundarySegment::Line { start, end };
        arc_loop
            .iter()
            .any(|segment| boundary_segments_intersect(&line, segment))
    })
}

fn arc_loops_intersect(left: &[ProfileBoundarySegment], right: &[ProfileBoundarySegment]) -> bool {
    left.iter().any(|left| {
        right
            .iter()
            .any(|right| boundary_segments_intersect(left, right))
    })
}

fn boundary_segments_intersect(
    left: &ProfileBoundarySegment,
    right: &ProfileBoundarySegment,
) -> bool {
    match (left, right) {
        (
            ProfileBoundarySegment::Line {
                start: left_start,
                end: left_end,
            },
            ProfileBoundarySegment::Line {
                start: right_start,
                end: right_end,
            },
        ) => segments_intersect((*left_start, *left_end), (*right_start, *right_end)),
        (ProfileBoundarySegment::Line { start, end }, arc @ ProfileBoundarySegment::Arc { .. })
        | (arc @ ProfileBoundarySegment::Arc { .. }, ProfileBoundarySegment::Line { start, end }) => {
            line_arc_intersection_points((*start, *end), arc)
                .is_some_and(|points| points.iter().any(Option::is_some))
        }
        (
            ProfileBoundarySegment::Arc {
                center: left_center,
                radius: left_radius,
                start_angle: left_start,
                end_angle: left_end,
            },
            ProfileBoundarySegment::Arc {
                center: right_center,
                radius: right_radius,
                start_angle: right_start,
                end_angle: right_end,
            },
        ) => arcs_intersect(
            (*left_center, *left_radius, *left_start, *left_end),
            (*right_center, *right_radius, *right_start, *right_end),
        ),
    }
}

fn arcs_intersect(
    left: (Point2, PositiveLength, f64, f64),
    right: (Point2, PositiveLength, f64, f64),
) -> bool {
    let (left_center, left_radius, left_start, left_end) = left;
    let (right_center, right_radius, right_start, right_end) = right;
    if left_center == right_center && left_radius == right_radius {
        return [left_start, left_end]
            .into_iter()
            .any(|angle| directed_angle_parameter(angle, right_start, right_end).is_some())
            || [right_start, right_end]
                .into_iter()
                .any(|angle| directed_angle_parameter(angle, left_start, left_end).is_some());
    }
    let left = ProfileBoundarySegment::Arc {
        center: left_center,
        radius: left_radius,
        start_angle: left_start,
        end_angle: left_end,
    };
    let right = ProfileBoundarySegment::Arc {
        center: right_center,
        radius: right_radius,
        start_angle: right_start,
        end_angle: right_end,
    };
    arc_intersection_points(&left, &right).is_some_and(|points| points.iter().any(Option::is_some))
}

pub(super) fn historical_member_points_in_state(
    member: &DesignExtrudeSelectionMember,
    topology: &crate::history_records::AsmHistoricalTopology,
) -> Option<Vec<Point3>> {
    use crate::records::topology::body_recipe::AsmHistoricalEntityKind;

    let (kind, entity_ref) = match &member.historical {
        Some(binding) => (binding.kind, binding.entity_ref),
        None => {
            let geometry = member.resolved_geometry.as_ref()?;
            let kind = match geometry {
                SketchRelationOperand::Point { .. } => AsmHistoricalEntityKind::Point,
                SketchRelationOperand::Curve { .. } => AsmHistoricalEntityKind::Curve,
                SketchRelationOperand::Surface { .. } | SketchRelationOperand::Record { .. } => {
                    return None;
                }
            };
            let Ok(entity_ref) = i64::try_from(member.local_id) else {
                return None;
            };
            (kind, entity_ref)
        }
    };
    historical_entity_positions(kind, entity_ref, topology)
}

fn historical_entity_positions(
    kind: crate::records::topology::body_recipe::AsmHistoricalEntityKind,
    local_id: i64,
    topology: &crate::history_records::AsmHistoricalTopology,
) -> Option<Vec<Point3>> {
    use crate::records::topology::body_recipe::AsmHistoricalEntityKind;

    let mut positions = Vec::new();
    let mut edge_refs = Vec::new();
    match kind {
        AsmHistoricalEntityKind::Coedge => {
            for coedge in topology
                .coedge_topology
                .iter()
                .filter(|coedge| coedge.coedge == local_id)
            {
                edge_refs.push(coedge.edge);
            }
        }
        AsmHistoricalEntityKind::Edge => {
            edge_refs.push(local_id);
        }
        AsmHistoricalEntityKind::Curve => {
            for binding in topology
                .edge_curves
                .iter()
                .filter(|binding| binding.carrier == Some(local_id))
            {
                edge_refs.push(binding.entity);
            }
        }
        AsmHistoricalEntityKind::Loop => {
            for coedge in topology
                .coedge_topology
                .iter()
                .filter(|coedge| coedge.owner_loop == local_id)
            {
                edge_refs.push(coedge.edge);
            }
        }
        AsmHistoricalEntityKind::Pcurve => {
            for binding in topology
                .coedge_pcurves
                .iter()
                .filter(|binding| binding.carrier == Some(local_id))
            {
                if let Some(coedge) = topology
                    .coedge_topology
                    .iter()
                    .find(|coedge| coedge.coedge == binding.entity)
                {
                    edge_refs.push(coedge.edge);
                }
            }
        }
        AsmHistoricalEntityKind::Vertex => {
            for point in historical_vertex_positions(topology, local_id) {
                positions.push(point);
            }
        }
        AsmHistoricalEntityKind::Point => {
            for point in topology
                .point_positions
                .iter()
                .filter(|point| point.point == local_id)
            {
                positions.push(point.position);
            }
        }
        AsmHistoricalEntityKind::Face => {
            let points = historical_face_points(local_id, topology)?;
            for point in points {
                positions.push(point);
            }
        }
        AsmHistoricalEntityKind::Surface => {
            let mut found = false;
            for binding in topology
                .face_surfaces
                .iter()
                .filter(|binding| binding.carrier == local_id)
            {
                found = true;
                let points = historical_face_points(binding.entity, topology)?;
                for point in points {
                    positions.push(point);
                }
            }
            if !found {
                return None;
            }
        }
        AsmHistoricalEntityKind::Body
        | AsmHistoricalEntityKind::Region
        | AsmHistoricalEntityKind::Shell => {
            let faces = historical_owned_faces(kind, local_id, topology)?;
            for face in faces {
                let points = historical_face_points(face, topology)?;
                for point in points {
                    positions.push(point);
                }
            }
        }
    }
    for edge_ref in edge_refs {
        let edge = topology
            .edge_vertices
            .iter()
            .find(|edge| edge.edge == edge_ref)?;
        let mut start = historical_vertex_positions(topology, edge.start_vertex).peekable();
        let mut end = historical_vertex_positions(topology, edge.end_vertex).peekable();
        if start.peek().is_none() || end.peek().is_none() {
            return None;
        }
        for point in start.chain(end) {
            positions.push(point);
        }
    }
    (!positions.is_empty()).then_some(positions)
}

fn historical_owned_faces(
    kind: crate::records::topology::body_recipe::AsmHistoricalEntityKind,
    local_id: i64,
    topology: &crate::history_records::AsmHistoricalTopology,
) -> Option<Vec<i64>> {
    use crate::records::topology::body_recipe::AsmHistoricalEntityKind;

    let mut faces = Vec::new();
    match kind {
        AsmHistoricalEntityKind::Body => {
            let regions = sole_relation_members(&topology.body_regions, local_id)?;
            for region in regions {
                let shells = sole_relation_members(&topology.region_shells, *region)?;
                for shell in shells {
                    if !append_historical_shell_faces(*shell, topology, &mut faces) {
                        return None;
                    }
                }
            }
        }
        AsmHistoricalEntityKind::Region => {
            let shells = sole_relation_members(&topology.region_shells, local_id)?;
            for shell in shells {
                if !append_historical_shell_faces(*shell, topology, &mut faces) {
                    return None;
                }
            }
        }
        AsmHistoricalEntityKind::Shell => {
            if !append_historical_shell_faces(local_id, topology, &mut faces) {
                return None;
            }
        }
        _ => return None,
    }
    faces.sort_unstable_by(Ord::cmp);
    faces.dedup();
    (!faces.is_empty()).then_some(faces)
}

fn append_historical_shell_faces(
    shell: i64,
    topology: &crate::history_records::AsmHistoricalTopology,
    faces: &mut Vec<i64>,
) -> bool {
    let Some(members) = sole_relation_members(&topology.shell_faces, shell) else {
        return false;
    };
    for face in members {
        faces.push(*face);
    }
    true
}

fn historical_vertex_positions(
    topology: &crate::history_records::AsmHistoricalTopology,
    vertex_ref: i64,
) -> impl Iterator<Item = Point3> + '_ {
    topology
        .vertex_points
        .iter()
        .filter(move |binding| binding.entity == vertex_ref)
        .filter_map(|binding| {
            topology
                .point_positions
                .iter()
                .find(|point| point.point == binding.carrier)
                .map(|point| point.position)
        })
}

pub(super) fn project_to_sketch(sketch: &crate::design::sketches::Sketch, point: Point3) -> Point2 {
    let crate::design::sketches::SketchFrame {
        origin,
        normal,
        u_axis,
    } = sketch.frame;
    let offset = point.vector_from(origin.get());
    let v_axis = normal.cross(u_axis.get());
    Point2::new(offset.dot(u_axis.get()), offset.dot(v_axis))
}

pub(super) fn point_on_sketch_entity(
    point: Point2,
    entity: &crate::design::sketches::SketchEntity,
    tolerance: f64,
) -> bool {
    if let SketchGeometry::Curve(PlanarCurve::Nurbs(curve)) = &entity.geometry {
        if curve.periodic()
            || Bounds::entity(entity, tolerance).is_some_and(|bounds| bounds.excludes(point))
        {
            return false;
        }
        let lanes = PcurveEvaluatorLanes::new(curve.pole_rows());
        return cadmpeg_ir::eval::nurbs_pcurve_contains_point(
            curve.degree(),
            curve.knots(),
            lanes.points(),
            lanes.weights(),
            point,
            tolerance,
        )
        .unwrap_or(false);
    }
    (|| match &entity.geometry {
        SketchGeometry::Curve(PlanarCurve::Line { start, end }) => {
            let dx = end.u - start.u;
            let dy = end.v - start.v;
            let length_squared = dx * dx + dy * dy;
            if length_squared == 0.0 {
                return point_distance(point, start.get()) <= tolerance;
            }
            let t = ((point.u - start.u) * dx + (point.v - start.v) * dy) / length_squared;
            if !(-tolerance..=1.0 + tolerance).contains(&t) {
                return false;
            }
            point_distance(point, Point2::new(start.u + t * dx, start.v + t * dy)) <= tolerance
        }
        SketchGeometry::Curve(PlanarCurve::Circle { center, radius }) => {
            (point_distance(point, center.get()) - radius.get()).abs() <= tolerance
        }
        SketchGeometry::Curve(PlanarCurve::Arc {
            center,
            radius,
            start: start_angle,
            end: end_angle,
        }) => {
            let radial_error = (point_distance(point, center.get()) - radius.get()).abs();
            if radial_error > tolerance {
                return false;
            }
            let angle = (point.v - center.v).atan2(point.u - center.u);
            angle_in_sweep(
                angle,
                start_angle.get(),
                end_angle.get(),
                tolerance / radius.get(),
            )
        }
        geometry => EllipseArc::of(geometry).is_some_and(|ellipse| ellipse.holds(point, tolerance)),
    })()
}

pub(super) fn angle_in_sweep(angle: f64, start: f64, end: f64, tolerance: f64) -> bool {
    let sweep = end - start;
    if sweep.abs() >= std::f64::consts::TAU - tolerance {
        return true;
    }
    if sweep >= 0.0 {
        (angle - start).rem_euclid(std::f64::consts::TAU) <= sweep + tolerance
    } else {
        (start - angle).rem_euclid(std::f64::consts::TAU) <= -sweep + tolerance
    }
}

fn point_distance(a: Point2, b: Point2) -> f64 {
    (a.u - b.u).hypot(a.v - b.v)
}

/// Closed profile loops and unprofiled curves for one planar sketch.
#[derive(Debug, Default, Clone)]
pub(super) struct ClosedSketchProfiles {
    pub(super) profiles: Vec<Vec<crate::design::sketches::SketchEntityUse>>,
    /// Curves in no closed profile loop, each with its loss. The caller emits
    /// the loss after it knows whether a feature selects a region the curve bounds.
    pub(super) unprofiled: Vec<(
        cadmpeg_ir::design::ids::SketchEntityId,
        cadmpeg_ir::report::loss::LossNote,
    )>,
}

impl std::ops::Deref for ClosedSketchProfiles {
    type Target = [Vec<crate::design::sketches::SketchEntityUse>];

    fn deref(&self) -> &Self::Target {
        &self.profiles
    }
}

impl IntoIterator for ClosedSketchProfiles {
    type Item = Vec<crate::design::sketches::SketchEntityUse>;
    type IntoIter = std::vec::IntoIter<Vec<crate::design::sketches::SketchEntityUse>>;

    fn into_iter(self) -> Self::IntoIter {
        self.profiles.into_iter()
    }
}

impl<'a> IntoIterator for &'a ClosedSketchProfiles {
    type Item = &'a Vec<crate::design::sketches::SketchEntityUse>;
    type IntoIter = std::slice::Iter<'a, Vec<crate::design::sketches::SketchEntityUse>>;

    fn into_iter(self) -> Self::IntoIter {
        self.profiles.iter()
    }
}

pub(super) fn closed_sketch_profiles<'a>(
    ctx: &DecodeContext<'_>,
    sketch: &cadmpeg_ir::design::ids::SketchId,
    entities: impl IntoIterator<Item = &'a crate::design::sketches::SketchEntity>,
    linear_tolerance: f64,
) -> Result<ClosedSketchProfiles, CodecError> {
    if !linear_tolerance.is_finite() || linear_tolerance <= 0.0 {
        return Ok(ClosedSketchProfiles::default());
    }
    let mut profiles = Vec::new();
    let mut unprofiled_notes = Vec::new();
    let mut edges = Vec::new();
    for entity in entities
        .into_iter()
        .filter(|entity| &entity.sketch == sketch && !entity.construction)
    {
        if ClosedCurve::of(&entity.geometry).is_some() {
            let id = entity.id().clone();
            let profile = vec![SketchEntityUse {
                entity: id,
                reversed: false,
            }];
            profiles.push(profile);
        }
        if let Some(ends) = sketch_entity_endpoints(entity, ctx)? {
            edges.push((entity, ends));
        }
    }
    if edges.is_empty() {
        profiles.sort_by(|a, b| a[0].entity.cmp(&b[0].entity));
        return Ok(ClosedSketchProfiles {
            profiles,
            unprofiled: Vec::new(),
        });
    }

    let mut endpoints = Vec::new();
    for (_, [start, end]) in &edges {
        endpoints.push(*start);
        endpoints.push(*end);
    }
    let mut parents = Vec::new();
    for index in 0..endpoints.len() {
        parents.push(index);
    }
    let mut endpoint_cells = HashMap::<(i64, i64), Vec<usize>>::new();
    for (endpoint, point) in endpoints.iter().copied().enumerate() {
        let Some(u) = truncate_f64_to_i64((point.u / linear_tolerance).floor()) else {
            return Ok(ClosedSketchProfiles::default());
        };
        let Some(v) = truncate_f64_to_i64((point.v / linear_tolerance).floor()) else {
            return Ok(ClosedSketchProfiles::default());
        };
        let cell = (u, v);
        for u_offset in -1..=1 {
            for v_offset in -1..=1 {
                let Some(adjacent_u) = cell.0.checked_add(u_offset) else {
                    continue;
                };
                let Some(adjacent_v) = cell.1.checked_add(v_offset) else {
                    continue;
                };
                let adjacent = (adjacent_u, adjacent_v);
                for candidate in endpoint_cells.get(&adjacent).into_iter().flatten() {
                    if sketch_endpoints_close(point, endpoints[*candidate], linear_tolerance) {
                        disjoint_set::union(&mut parents, endpoint, *candidate);
                    }
                }
            }
        }
        endpoint_cells.entry(cell).or_default().push(endpoint);
    }
    let mut edge_nodes = Vec::new();
    for edge in 0..edges.len() {
        let nodes = [
            disjoint_set::root(&mut parents, edge * 2),
            disjoint_set::root(&mut parents, edge * 2 + 1),
        ];
        edge_nodes.push(nodes);
    }
    let mut adjacency = HashMap::<usize, Vec<usize>>::new();
    for (edge, [start, end]) in edge_nodes.iter().copied().enumerate() {
        adjacency.entry(start).or_default().push(edge);
        adjacency.entry(end).or_default().push(edge);
    }
    for incident in adjacency.values_mut() {
        incident.sort_by(|a, b| edges[*a].0.id().cmp(edges[*b].0.id()));
    }

    let mut visited = ctx.alloc_filled(edges.len(), false, "f3d edge component marks")?;
    let mut order = Vec::new();
    for edge in 0..edges.len() {
        order.push(edge);
    }
    order.sort_by(|a, b| edges[*a].0.id().cmp(edges[*b].0.id()));
    for first_edge in order {
        if visited[first_edge] {
            continue;
        }
        let mut component = Vec::new();
        let mut pending = Vec::new();
        pending.push(first_edge);
        let mut component_seen = HashSet::new();
        while let Some(edge) = pending.pop() {
            if !component_seen.insert(edge) {
                continue;
            }
            component.push(edge);
            for node in edge_nodes[edge] {
                for next in adjacency[&node].iter().copied() {
                    pending.push(next);
                }
            }
        }
        if component
            .iter()
            .flat_map(|edge| edge_nodes[*edge])
            .any(|node| adjacency[&node].len() != 2)
        {
            if component.iter().all(|edge| {
                matches!(
                    &edges[*edge].0.geometry,
                    SketchGeometry::Curve(
                        PlanarCurve::Line { .. }
                            | PlanarCurve::Arc { .. }
                            | PlanarCurve::Ellipse { .. }
                    )
                )
            }) {
                let mut pruned = component.clone();
                pruned.sort_by(|a, b| edges[*a].0.id().cmp(edges[*b].0.id()));
                let mut deduped: Vec<usize> = Vec::with_capacity(pruned.len());
                let mut dup_replacement = HashMap::<
                    cadmpeg_ir::design::ids::SketchEntityId,
                    Vec<(cadmpeg_ir::design::ids::SketchEntityId, bool)>,
                >::new();
                for &edge in &pruned {
                    let [u0, v0] = edge_nodes[edge];
                    let pair = if u0 <= v0 { [u0, v0] } else { [v0, u0] };
                    let dup_of = deduped.iter().copied().find(|&other| {
                        let [ou0, ov0] = edge_nodes[other];
                        let opair = if ou0 <= ov0 { [ou0, ov0] } else { [ov0, ou0] };
                        if pair != opair {
                            return false;
                        }
                        match (&edges[edge].0.geometry, &edges[other].0.geometry) {
                            (
                                SketchGeometry::Curve(PlanarCurve::Line { .. }),
                                SketchGeometry::Curve(PlanarCurve::Line { .. }),
                            ) => true,
                            (
                                SketchGeometry::Curve(PlanarCurve::Arc {
                                    center: c1,
                                    radius: r1,
                                    start: s1,
                                    end: e1,
                                }),
                                SketchGeometry::Curve(PlanarCurve::Arc {
                                    center: c2,
                                    radius: r2,
                                    start: s2,
                                    end: e2,
                                }),
                            ) => {
                                if point_distance(c1.get(), c2.get()) > linear_tolerance
                                    || (r1.get() - r2.get()).abs() > linear_tolerance
                                {
                                    return false;
                                }
                                let angular_tolerance = (linear_tolerance
                                    / r1.get().max(linear_tolerance))
                                .max(EPS_GEOMETRY_ARC_ANGULAR_TOLERANCE_E9);
                                let sweep1 = e1.get() - s1.get();
                                let sweep2 = e2.get() - s2.get();
                                let angle_dist = |a: f64, b: f64| {
                                    let diff = (a - b).rem_euclid(std::f64::consts::TAU);
                                    diff.min(std::f64::consts::TAU - diff)
                                };
                                let same_sweep =
                                    (sweep1.abs() - sweep2.abs()).abs() <= angular_tolerance;
                                let same_dir = (sweep1 > 0.0) == (sweep2 > 0.0)
                                    && angle_dist(s1.get(), s2.get()) <= angular_tolerance
                                    && angle_dist(e1.get(), e2.get()) <= angular_tolerance;
                                let opp_dir = (sweep1 > 0.0) != (sweep2 > 0.0)
                                    && angle_dist(s1.get(), e2.get()) <= angular_tolerance
                                    && angle_dist(e1.get(), s2.get()) <= angular_tolerance;
                                same_sweep && (same_dir || opp_dir)
                            }
                            (first, second) => EllipseArc::of(first)
                                .zip(EllipseArc::of(second))
                                .is_some_and(|(first, second)| {
                                    first.covers_interior_of(&second, linear_tolerance)
                                }),
                        }
                    });
                    if let Some(canon_edge) = dup_of {
                        let flip_dir = edge_nodes[edge][0] != edge_nodes[canon_edge][0];
                        dup_replacement
                            .entry(edges[canon_edge].0.id().clone())
                            .or_default()
                            .push((edges[edge].0.id().clone(), flip_dir));
                    } else {
                        deduped.push(edge);
                    }
                }
                pruned = deduped;
                loop {
                    let mut deg = HashMap::<usize, usize>::new();
                    for &edge in &pruned {
                        for node in edge_nodes[edge] {
                            *deg.entry(node).or_insert(0) += 1;
                        }
                    }
                    let before = pruned.len();
                    pruned.retain(|&edge| {
                        let [a, b] = edge_nodes[edge];
                        deg.get(&a).copied().unwrap_or(0) >= 2
                            && deg.get(&b).copied().unwrap_or(0) >= 2
                    });
                    if pruned.len() == before {
                        break;
                    }
                }
                retain_profile_cycle_edges(&mut pruned, &edge_nodes, endpoints.len(), ctx)?;
                let mut b_profiles: Vec<Vec<SketchEntityUse>> = Vec::new();
                for profile in
                    branched_line_profiles(&pruned, &edges, &edge_nodes, linear_tolerance)
                {
                    let mut counts =
                        HashMap::<cadmpeg_ir::design::ids::SketchEntityId, usize>::new();
                    for u in &profile {
                        *counts.entry(u.entity.clone()).or_insert(0) += 1;
                    }
                    if counts.values().all(|&c| c == 1) {
                        b_profiles.push(profile);
                    }
                }
                if b_profiles.len() > 1 && !dup_replacement.is_empty() {
                    for (canon_id, dups) in &dup_replacement {
                        let sharing: Vec<usize> = b_profiles
                            .iter()
                            .enumerate()
                            .filter_map(|(i, p)| {
                                if p.iter().any(|u| &u.entity == canon_id) {
                                    Some(i)
                                } else {
                                    None
                                }
                            })
                            .collect();
                        if sharing.len() >= 2 {
                            for (dup_idx, (dup_id, flip_dir)) in dups.iter().enumerate() {
                                if let Some(&target_idx) = sharing.get(1 + dup_idx) {
                                    for u in &mut b_profiles[target_idx] {
                                        if &u.entity == canon_id {
                                            u.entity = dup_id.clone();
                                            if *flip_dir {
                                                u.reversed = !u.reversed;
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                for profile in &mut b_profiles {
                    if let Some(min_idx) = profile
                        .iter()
                        .enumerate()
                        .min_by(|(_, a), (_, b)| a.entity.cmp(&b.entity))
                        .map(|(i, _)| i)
                    {
                        profile.rotate_left(min_idx);
                    }
                }
                b_profiles.sort_by(|a, b| a[0].entity.cmp(&b[0].entity));

                if b_profiles.is_empty()
                    && component.iter().all(|edge| {
                        matches!(
                            &edges[*edge].0.geometry,
                            SketchGeometry::Curve(PlanarCurve::Line { .. })
                        )
                    })
                {
                    if let Some(profile) = tangent_nested_line_profile(
                        &component,
                        &edges,
                        &edge_nodes,
                        &adjacency,
                        linear_tolerance,
                    ) {
                        b_profiles.push(profile);
                    }
                }

                let mut candidate_entities =
                    HashSet::<cadmpeg_ir::design::ids::SketchEntityId>::new();
                for &edge in &component {
                    candidate_entities.insert(edges[edge].0.id().clone());
                }
                for dups in dup_replacement.values() {
                    for (dup_id, _) in dups {
                        candidate_entities.insert(dup_id.clone());
                    }
                }
                let mut profiled_entities =
                    HashSet::<cadmpeg_ir::design::ids::SketchEntityId>::new();
                for profile in &b_profiles {
                    for u in profile {
                        profiled_entities.insert(u.entity.clone());
                    }
                }
                let mut unprofiled: Vec<_> = candidate_entities
                    .into_iter()
                    .filter(|id| !profiled_entities.contains(id))
                    .collect();
                unprofiled.sort();
                for id in unprofiled {
                    let note = crate::loss::F3dLossCode::SketchCurveUnprofiled.note(format!(
                        "sketch entity {id}: curve is not part of any closed profile loop"
                    ));
                    unprofiled_notes.push((id, note));
                }
                profiles.extend(b_profiles);
            }
            for edge in component {
                visited[edge] = true;
            }
            continue;
        }

        component.sort_by(|a, b| edges[*a].0.id().cmp(edges[*b].0.id()));
        let first_edge = component[0];
        let start_node = edge_nodes[first_edge][0];
        let mut current_node = edge_nodes[first_edge][1];
        let mut profile = Vec::new();
        let first_id = edges[first_edge].0.id().clone();
        profile.push(SketchEntityUse {
            entity: first_id,
            reversed: false,
        });
        visited[first_edge] = true;
        while current_node != start_node {
            let Some(next_edge) = adjacency[&current_node]
                .iter()
                .copied()
                .find(|edge| !visited[*edge])
            else {
                profile.clear();
                break;
            };
            let [stored_start, stored_end] = edge_nodes[next_edge];
            let reversed = stored_end == current_node;
            current_node = if reversed { stored_start } else { stored_end };
            visited[next_edge] = true;
            let id = edges[next_edge].0.id().clone();
            profile.push(SketchEntityUse {
                entity: id,
                reversed,
            });
        }
        if !profile.is_empty() && component.iter().all(|edge| visited[*edge]) {
            profiles.push(profile);
        }
    }
    profiles.sort_by(|a, b| a[0].entity.cmp(&b[0].entity));
    Ok(ClosedSketchProfiles {
        profiles,
        unprofiled: unprofiled_notes,
    })
}

fn retain_profile_cycle_edges(
    component: &mut Vec<usize>,
    edge_nodes: &[[usize; 2]],
    node_count: usize,
    ctx: &DecodeContext<'_>,
) -> Result<(), CodecError> {
    let mut adjacency = HashMap::<usize, Vec<(usize, usize)>>::new();
    for &edge in component.iter() {
        let [start, end] = edge_nodes[edge];
        adjacency.entry(start).or_default().push((end, edge));
        adjacency.entry(end).or_default().push((start, edge));
    }
    let mut discovery = ctx.alloc_filled(node_count, None, "f3d profile discovery order")?;
    let mut low = ctx.alloc_filled(node_count, 0usize, "f3d profile low links")?;
    let mut parents = HashMap::new();
    let mut bridges = HashSet::new();
    let mut ordinal = 0usize;
    for &edge in component.iter() {
        let root = edge_nodes[edge][0];
        if discovery[root].is_some() {
            continue;
        }
        discovery[root] = Some(ordinal);
        low[root] = ordinal;
        ordinal += 1;
        let mut pending = vec![(root, 0usize)];
        while let Some((node, cursor)) = pending.last_mut() {
            let node = *node;
            if let Some(&(next, next_edge)) = adjacency[&node].get(*cursor) {
                *cursor += 1;
                if parents
                    .get(&node)
                    .is_some_and(|&(_, edge)| edge == next_edge)
                {
                    continue;
                }
                if let Some(order) = discovery[next] {
                    low[node] = low[node].min(order);
                } else {
                    parents.insert(next, (node, next_edge));
                    discovery[next] = Some(ordinal);
                    low[next] = ordinal;
                    ordinal += 1;
                    pending.push((next, 0));
                }
            } else {
                pending.pop();
                if let Some(&(parent, edge)) = parents.get(&node) {
                    if discovery[parent].is_some_and(|order| low[node] > order) {
                        bridges.insert(edge);
                    }
                    low[parent] = low[parent].min(low[node]);
                }
            }
        }
    }
    component.retain(|edge| !bridges.contains(edge));
    Ok(())
}

/// Direction and signed curvature of a half-edge where it leaves its start node.
fn outgoing_half_edge_ray(
    half_edge: usize,
    edges: &[(&crate::design::sketches::SketchEntity, [Point2; 2])],
) -> (f64, f64) {
    let edge = half_edge / 2;
    let reversed = !half_edge.is_multiple_of(2);
    let [start, end] = edges[edge].1;
    match &edges[edge].0.geometry {
        SketchGeometry::Curve(PlanarCurve::Arc {
            radius,
            start: start_angle,
            end: end_angle,
            ..
        }) => {
            let counterclockwise = (end_angle.get() >= start_angle.get()) != reversed;
            let at = if reversed {
                end_angle.get()
            } else {
                start_angle.get()
            };
            let turn = if counterclockwise { 1.0 } else { -1.0 };
            (
                (turn * at.cos()).atan2(-turn * at.sin()),
                turn / radius.get(),
            )
        }
        geometry => {
            if let Some(ellipse) = EllipseArc::of(geometry) {
                return ellipse.ray(!reversed);
            }
            let (from, to) = if reversed { (end, start) } else { (start, end) };
            ((to.v - from.v).atan2(to.u - from.u), 0.0)
        }
    }
}

/// Sort the half-edges leaving one node counterclockwise. Rays with one
/// direction separate by curvature, because the ray that turns further left
/// lies counterclockwise of the other next to the node.
fn order_outgoing_half_edges(
    half_edges: &mut [usize],
    edges: &[(&crate::design::sketches::SketchEntity, [Point2; 2])],
) {
    half_edges.sort_by(|first, second| {
        outgoing_half_edge_ray(*first, edges)
            .0
            .total_cmp(&outgoing_half_edge_ray(*second, edges).0)
    });
    let gap_after = |index: usize, half_edges: &[usize]| {
        let next = (index + 1) % half_edges.len();
        (outgoing_half_edge_ray(half_edges[next], edges).0
            - outgoing_half_edge_ray(half_edges[index], edges).0)
            .rem_euclid(std::f64::consts::TAU)
    };
    if let Some(group_end) = (0..half_edges.len())
        .find(|index| gap_after(*index, half_edges) > EPS_GEOMETRY_TANGENT_RAY_ANGLE_E9)
    {
        half_edges.rotate_left(group_end + 1);
    }
    let mut group_start = 0;
    for index in 0..half_edges.len() {
        if index + 1 == half_edges.len()
            || gap_after(index, half_edges) > EPS_GEOMETRY_TANGENT_RAY_ANGLE_E9
        {
            half_edges[group_start..=index].sort_by(|first, second| {
                outgoing_half_edge_ray(*first, edges)
                    .1
                    .total_cmp(&outgoing_half_edge_ray(*second, edges).1)
                    .then_with(|| edges[*first / 2].0.id().cmp(edges[*second / 2].0.id()))
                    .then_with(|| first.cmp(second))
            });
            group_start = index + 1;
        }
    }
}

/// Half-edge walk over one branched line component. The local `outgoing` map
/// is the only adjacency this walk needs: it is built here from `edge_nodes`,
/// so every half-edge reaches its twin by construction.
fn branched_line_profiles(
    component: &[usize],
    edges: &[(&crate::design::sketches::SketchEntity, [Point2; 2])],
    edge_nodes: &[[usize; 2]],
    linear_tolerance: f64,
) -> Vec<Vec<crate::design::sketches::SketchEntityUse>> {
    let mut component_set = HashSet::new();
    for edge in component.iter().copied() {
        component_set.insert(edge);
    }
    let mut outgoing = HashMap::<usize, Vec<usize>>::new();
    for edge in &component_set {
        outgoing
            .entry(edge_nodes[*edge][0])
            .or_default()
            .push(edge * 2);
        outgoing
            .entry(edge_nodes[*edge][1])
            .or_default()
            .push(edge * 2 + 1);
    }
    for half_edges in outgoing.values_mut() {
        order_outgoing_half_edges(half_edges, edges);
    }

    let mut next = HashMap::new();
    for around in outgoing.values() {
        for (&previous, &twin) in around.iter().zip(around.iter().cycle().skip(1)) {
            next.insert(twin ^ 1, previous);
        }
    }

    let mut profiles = Vec::new();
    let mut visited = HashSet::new();
    let mut starts = Vec::new();
    for edge in &component_set {
        starts.push(edge * 2);
        starts.push(edge * 2 + 1);
    }
    starts.sort_by(|a, b| (edges[*a / 2].0.id(), *a % 2).cmp(&(edges[*b / 2].0.id(), *b % 2)));
    for start in starts {
        if visited.contains(&start) {
            continue;
        }
        let mut current = start;
        let mut profile = Vec::new();
        let mut twice_area = 0.0;
        loop {
            if !visited.insert(current) {
                if current != start {
                    profile.clear();
                }
                break;
            }
            let edge = current / 2;
            let [stored_start, stored_end] = edges[edge].1;
            let reversed = !current.is_multiple_of(2);
            let (from, to) = if reversed {
                (stored_end, stored_start)
            } else {
                (stored_start, stored_end)
            };
            match &edges[edge].0.geometry {
                SketchGeometry::Curve(PlanarCurve::Arc {
                    center,
                    radius,
                    start: start_angle,
                    end: end_angle,
                }) => {
                    let s = start_angle.get();
                    let e = end_angle.get();
                    let d_theta = if reversed { s - e } else { e - s };
                    let r = radius.get();
                    let c = center.get();
                    twice_area += r * r * d_theta + c.u * (to.v - from.v) - c.v * (to.u - from.u);
                }
                geometry => {
                    twice_area +=
                        EllipseArc::of(geometry).map_or(from.u * to.v - from.v * to.u, |ellipse| {
                            let [start, end] = ellipse.range();
                            let [start, end] = if reversed { [end, start] } else { [start, end] };
                            ellipse.doubled_area(start, end, Point2::new(0.0, 0.0))
                        });
                }
            }
            let id = edges[edge].0.id().clone();
            profile.push(SketchEntityUse {
                entity: id,
                reversed,
            });
            current = next[&current];
        }
        if !profile.is_empty() && twice_area > 2.0 * linear_tolerance * linear_tolerance {
            profiles.push(profile);
        }
    }

    profiles
}

/// Resolve a tangent nested pair that has one shared corner.
///
/// The ordinary half-edge walk needs a strict angular order at every node.
/// Two profile boundaries that touch at a corner have coincident outgoing
/// rays, so that walk can consume both boundaries as one zero-area exterior
/// traversal. A neutral profile can still represent the saved face when the
/// graph proves one source-oriented outer cycle and one contained
/// oppositely-oriented inner cycle. The two cycles are then one connected
/// boundary with a tangent notch. Other tangent branch shapes remain
/// unresolved rather than choosing a profile by geometry alone.
fn tangent_nested_line_profile(
    component: &[usize],
    edges: &[(&crate::design::sketches::SketchEntity, [Point2; 2])],
    edge_nodes: &[[usize; 2]],
    adjacency: &HashMap<usize, Vec<usize>>,
    tolerance: f64,
) -> Option<Vec<crate::design::sketches::SketchEntityUse>> {
    let mut junction = None;
    for edge in component {
        for node in edge_nodes[*edge] {
            let degree = adjacency[&node].len();
            if !matches!(degree, 2 | 4) {
                return None;
            }
            if degree > 2 {
                if junction.is_some_and(|existing| existing != node) {
                    return None;
                }
                junction = Some(node);
            }
        }
    }
    let junction = junction?;
    if adjacency[&junction].len() != 4 {
        return None;
    }
    let mut directions = [(0.0, 0.0); 4];
    for (index, edge) in adjacency[&junction].iter().enumerate() {
        let [start, end] = edges[*edge].1;
        let (from, to) = if edge_nodes[*edge][0] == junction {
            (start, end)
        } else {
            (end, start)
        };
        let (du, dv) = (to.u - from.u, to.v - from.v);
        let length = du.hypot(dv);
        if !length.is_finite() || length <= tolerance {
            return None;
        }
        directions[index] = (du / length, dv / length);
    }
    let same_ray = |left: (f64, f64), right: (f64, f64)| {
        let dot = left.0 * right.0 + left.1 * right.1;
        let cross = left.0 * right.1 - left.1 * right.0;
        dot > 1.0 - EPS_GEOMETRY_TANGENT_NESTED_LINE_PROFILE_E10
            && cross.abs() <= EPS_GEOMETRY_TANGENT_NESTED_LINE_PROFILE_E10
    };
    if directions.iter().enumerate().any(|(index, direction)| {
        directions
            .iter()
            .enumerate()
            .filter(|(other, _)| *other != index)
            .filter(|(_, other)| same_ray(*direction, **other))
            .count()
            != 1
    }) {
        return None;
    }

    let mut cycles = Vec::new();
    for first_edge in component
        .iter()
        .copied()
        .filter(|edge| edge_nodes[*edge][0] == junction)
    {
        let mut used = HashSet::new();
        let mut current = junction;
        let mut cycle = Vec::new();
        loop {
            let mut candidates = component
                .iter()
                .copied()
                .filter(|edge| !used.contains(edge) && edge_nodes[*edge][0] == current);
            let edge = if cycle.is_empty() {
                if edge_nodes[first_edge][0] != current {
                    return None;
                }
                first_edge
            } else {
                let edge = candidates.next()?;
                if candidates.next().is_some() {
                    cycle.clear();
                    break;
                }
                edge
            };
            if !used.insert(edge) {
                cycle.clear();
                break;
            }
            cycle.push(edge);
            current = edge_nodes[edge][1];
            if current == junction {
                break;
            }
        }
        if !cycle.is_empty()
            && cycle.len() >= 3
            && cycle.iter().all(|edge| component.contains(edge))
            && !cycles
                .iter()
                .any(|candidate: &Vec<usize>| candidate == &cycle)
        {
            cycles.push(cycle);
        }
    }
    if cycles.len() != 2
        || cycles[0].iter().any(|edge| cycles[1].contains(edge))
        || cycles.iter().flatten().count() != component.len()
    {
        return None;
    }

    let cycle_points = |cycle: &[usize]| {
        let mut points = Vec::new();
        for edge in cycle {
            points.push(edges[*edge].1[0]);
        }
        points
    };
    let points = [cycle_points(&cycles[0]), cycle_points(&cycles[1])];
    let areas = [
        signed_polygon_area(&points[0]),
        signed_polygon_area(&points[1]),
    ];
    if areas
        .iter()
        .any(|area| !area.is_finite() || area.abs() <= tolerance * tolerance)
        || areas[0].signum() == areas[1].signum()
    {
        return None;
    }

    let probe = |cycle: &[usize]| {
        cycle.iter().find_map(|edge| {
            let [start, end] = edges[*edge].1;
            if edge_nodes[*edge].contains(&junction) {
                return None;
            }
            Some(Point2::new(
                (start.u + end.u) * 0.5,
                (start.v + end.v) * 0.5,
            ))
        })
    };
    let contains = |outer: usize, inner: usize| {
        probe(&cycles[inner]).is_some_and(|point| point_in_polygon(point, &points[outer]))
    };
    let outer = if areas[0].abs() > areas[1].abs() && contains(0, 1) {
        0
    } else if areas[1].abs() > areas[0].abs() && contains(1, 0) {
        1
    } else {
        return None;
    };
    let inner = 1 - outer;

    let mut profile = Vec::new();
    for (index, positive) in [(outer, true), (inner, false)] {
        let reverse = (areas[index] > 0.0) != positive;
        for position in 0..cycles[index].len() {
            let offset = if reverse {
                cycles[index].len() - 1 - position
            } else {
                position
            };
            let edge = cycles[index][offset];
            let entity = edges[edge].0.id().clone();
            profile.push(SketchEntityUse {
                entity,
                reversed: reverse,
            });
        }
    }
    let mut profile_points = Vec::new();
    for use_ in &profile {
        let Some(entity) = edges
            .iter()
            .find(|(entity, _)| entity.id() == &use_.entity)
            .map(|(entity, _)| entity)
        else {
            continue;
        };
        if let SketchGeometry::Curve(PlanarCurve::Line { start, end }) = entity.geometry {
            let point = if use_.reversed {
                end.get()
            } else {
                start.get()
            };
            profile_points.push(point);
        }
    }
    (profile_points.len() == profile.len()
        && signed_polygon_area(&profile_points) > 2.0 * tolerance * tolerance)
        .then_some(profile)
}

pub(super) fn sketch_entity_endpoints(
    entity: &crate::design::sketches::SketchEntity,
    ctx: &DecodeContext<'_>,
) -> Result<Option<[Point2; 2]>, CodecError> {
    Ok(match &entity.geometry {
        SketchGeometry::Curve(PlanarCurve::Line { start, end }) => Some([start.get(), end.get()]),
        SketchGeometry::Curve(PlanarCurve::Arc {
            center,
            radius,
            start: start_angle,
            end: end_angle,
        }) => Some([
            Point2::new(
                center.u + radius.get() * start_angle.get().cos(),
                center.v + radius.get() * start_angle.get().sin(),
            ),
            Point2::new(
                center.u + radius.get() * end_angle.get().cos(),
                center.v + radius.get() * end_angle.get().sin(),
            ),
        ]),
        SketchGeometry::Curve(PlanarCurve::Nurbs(curve)) if !curve.periodic() => {
            let lanes = PcurveEvaluatorLanes::new(curve.pole_rows());
            let start_parameter = curve.knots()[index_from_u32(curve.degree())];
            let end_parameter = curve.knots()[lanes.points().len()];
            let start = cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::nurbs_pcurve_uv(
                ctx,
                curve.degree(),
                curve.knots(),
                lanes.points(),
                lanes.weights(),
                start_parameter,
            ))?;
            let end = cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::nurbs_pcurve_uv(
                ctx,
                curve.degree(),
                curve.knots(),
                lanes.points(),
                lanes.weights(),
                end_parameter,
            ))?;
            start
                .zip(end)
                .map(|(start, end)| [*start.as_raw(), *end.as_raw()])
        }
        geometry => EllipseArc::of(geometry)
            .filter(|ellipse| !ellipse.is_closed())
            .map(|ellipse| ellipse.range().map(|angle| ellipse.point(angle))),
    })
}

fn sketch_endpoints_close(first: Point2, second: Point2, tolerance: f64) -> bool {
    (first.u - second.u).hypot(first.v - second.v) <= tolerance
}

#[cfg(test)]
mod tests;
