// SPDX-License-Identifier: Apache-2.0
//! Sketch-arrangement and profile-containment computational geometry.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::design::sketches::{neutral_curve, SketchEntityUse, SketchGeometry};
use cadmpeg_core::convert::{f64_from_index, truncate_f64_to_usize};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;

use crate::design::trimmed_regions::TrimmedRegions;
use crate::loss::named_records::NamedRecords;
use crate::loss::F3dLossCode;
use cadmpeg_core::decode::AtomicWorkPool;
use cadmpeg_core::decode::{DecodeContext, WorkBudget};
use cadmpeg_core::matching;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_ir::design::regions::chains::{bounds_area, chains, Chain};
use cadmpeg_ir::design::regions::linear_form::{LinearForm, Side};
use cadmpeg_ir::design::regions::nesting::Nesting;
use cadmpeg_ir::geometry::nurbs::crossings::{Bend, PlanarSpans, MAX_PAIR_EVALS};
use cadmpeg_ir::geometry::pcurve::evaluator::PcurveEvaluatorLanes;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::point_grid::PointGrid;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::numeric::planar::segment::{
    chord_distance, chords_meet, directed_angle_parameter, loop_winding, on_circle,
    point_chord_distance, PlanarSegment,
};
use cadmpeg_ir::numeric::planar::{
    boxes_overlap, encloses, joined_bounds, merged_bounds, point_in_box, points_bounds, same_circle,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::Angle;
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock, PoisonError, RwLock};

const EPS_GEOMETRY_TANGENT_NESTED_LINE_PROFILE_E10: f64 = 1.0e-10;

macro_rules! geometric {
    ($value:expr) => {
        match $value {
            Some(value) => value,
            None => return Ok(None),
        }
    };
}

pub(super) mod counted_incidence;
mod curve_pieces;
mod detached_curves;
pub(super) mod elliptical_arcs;
pub(super) mod entity_positions;
pub(super) mod loop_nesting;
pub(super) mod member_loop_union;
pub(super) mod profile_notes;

use profile_notes::ProfileNotes;

pub(crate) use detached_curves::detached_curves;

use curve_pieces::{circle_angles, split_parameters};
use elliptical_arcs::EllipticalArcs;

const ARRANGEMENT_TANGENT_TOLERANCE: f64 = 1.0e-9;
const ARRANGEMENT_CURVATURE_TOLERANCE: f64 = 1.0e-12;
const CHORD_ROUNDING_FACTOR: f64 = 128.0;
const CERTIFIED_SWEEP_BOUNDS_SLACK: f64 = 1.0e-9;

// resource-cap: MAX_ARRANGEMENT_WALK_WORK = 4
pub(crate) const MAX_ARRANGEMENT_WALK_WORK: usize = 50_000_000;

// resource-cap: MAX_CROSSING_RUN_MATCH_WORK = 4
const MAX_CROSSING_RUN_MATCH_WORK: usize = 50_000_000;

// resource-cap: MAX_SUBDIVISIONS = 4
const MAX_SUBDIVISIONS: usize = 100_000;

// resource-cap: MAX_CACHED_ARRANGEMENT_SPAN_BYTES = N
const MAX_CACHED_ARRANGEMENT_SPAN_BYTES: usize = 32 * 1024 * 1024;

type MemberFaceCacheKey = (
    crate::design::sketches::Sketch,
    Vec<crate::design::sketches::SketchEntity>,
    u64,
);
type MemberFaceCache = (MemberFaceCacheKey, Arc<Vec<SketchArrangementFace>>);

/// The skips that leave an answer open for the caller of an isolated search.
const LEFT_OUT: ProfileNotes = ProfileNotes::SKIPS.without(ProfileNotes::CROSSING_LOOP_SKIPPED);

pub(crate) struct ProfileGeometryWork {
    pub(crate) isolated_limit: usize,
    join_envelope_limit: Cell<Option<usize>>,
    join_envelope_capped: Cell<bool>,
    join_envelope_features: RefCell<NamedRecords>,
    arrangement: WorkBudget,
    member_faces: std::cell::RefCell<Option<MemberFaceCache>>,
    crossing_run_matches: WorkBudget,
    /// What the open selection skipped or assumes.
    notes: Cell<ProfileNotes>,
    /// The closed selections that hold each note.
    counts: Cell<[usize; ProfileNotes::COUNT]>,
    counted_features: RefCell<[NamedRecords; ProfileNotes::COUNT]>,
    sampled_regions: RefCell<FastMap<u64, Vec<RegionSampleEntry>>>,
    arrangement_reuse: RefCell<Option<ArrangementReuse>>,
    shared_arrangements: RefCell<Option<Arc<SharedArrangements>>>,
    paid_builds: RefCell<PaidBuilds>,
}

/// The assumptions of a reading that no selection holds yet.
#[derive(Clone, Copy)]
pub(crate) struct ReadingAssumptions {
    notes: ProfileNotes,
    inferred: (usize, usize),
}

type PaidBuilds = FastMap<(ArrangementMode, ArrangementKey), usize>;

struct ArrangementReuse {
    key: ArrangementKey,
    built: Option<ArrangementBuild<ArrangementFaces>>,
}

enum ArrangementBuild<T> {
    Charged(Option<Arc<T>>, usize),
    Exhausted(Option<Arc<T>>, ProfileNotes),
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
    fn into_faces(self) -> Option<Arc<T>> {
        match self {
            Self::Charged(faces, _) | Self::Exhausted(faces, _) => faces,
        }
    }
}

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

type ArrangementKey = (usize, usize, usize, u64, EllipticalArcs);

struct SharedArrangements {
    sketches: std::ops::Range<usize>,
    entities: (usize, usize),
    built: RwLock<FastMap<ArrangementKey, ArrangementBuild<ArrangementFaces>>>,
    positions: OnceLock<FastMap<String, usize>>,
    sketch_members: OnceLock<
        HashMap<
            cadmpeg_ir::design::ids::SketchId,
            Vec<usize>,
            cadmpeg_ir::identity_hash::FastBuildHasher,
        >,
    >,
    layouts: RwLock<FastMap<ArrangementKey, ProfileLayoutBuild>>,
    atomic_regions: RwLock<FastMap<ArrangementKey, ArrangementBuild<Vec<AtomicSketchRegion>>>>,
    atomic_locks: std::sync::Mutex<FastMap<ArrangementKey, Arc<std::sync::Mutex<()>>>>,
    refined_samples: RwLock<RefinedSamplesMap>,
    refined_locks: std::sync::Mutex<FastMap<ArrangementKey, Arc<std::sync::Mutex<()>>>>,
    trimmed: OnceLock<TrimmedRegions>,
}

/// A point well inside a region, where it has one, and the regions nested in it.
pub(super) type RegionSample = (Option<Point2>, Vec<usize>);
type RegionSamples = Arc<[RegionSample]>;
type RefinedSamplesMap = FastMap<ArrangementKey, RegionSamples>;

/// The box of a curve and of the points within `tolerance` of it.
fn padded_bounds(geometry: &SketchGeometry, tolerance: f64) -> Option<[Point2; 2]> {
    let bounds = geometry.bounds()?;
    let rounding = 64.0 * f64::EPSILON * magnitude(&bounds).max(tolerance);
    Some(widened(bounds, tolerance + rounding))
}

struct ProfileEntitiesBounds {
    bounds: Option<[Point2; 2]>,
    members: Vec<(usize, Option<[Point2; 2]>)>,
}

struct ProfileLayout {
    boundaries: Vec<ProfileBoundary>,
    nesting: Nesting,
    profile_entities: Vec<ProfileEntitiesBounds>,
}

type ProfileLayoutBuild = (Option<Arc<ProfileLayout>>, bool);

impl SharedArrangements {
    fn holds(&self, key: ArrangementKey) -> bool {
        let (sketch, entities, len, ..) = key;
        self.sketches.contains(&sketch) && self.entities == (entities, len)
    }
}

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
        EllipticalArcs::Edges,
    )
}

struct RegionSampleEntry {
    tolerance: u64,
    polylines: Vec<Vec<Point2>>,
    samples: RegionSamples,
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
    join_envelope_features: NamedRecords,
    counts: [usize; ProfileNotes::COUNT],
    counted_features: [NamedRecords; ProfileNotes::COUNT],
    arrangement: usize,
    crossing: usize,
    paid_builds: Vec<((ArrangementMode, ArrangementKey), usize)>,
}

/// One open profile selection of [`ProfileGeometryWork::open_selection`].
pub(super) struct OpenSelection<'a> {
    work: &'a ProfileGeometryWork,
    owner: String,
    before: [usize; ProfileNotes::COUNT],
    coincident: [usize; 2],
    losses: &'a RefCell<Vec<LossNote>>,
}

impl Drop for OpenSelection<'_> {
    fn drop(&mut self) {
        self.work.finish_selection();
        self.work.name_counted(&self.owner, self.before);
        let mut losses = self.losses.borrow_mut();
        for loss in self.work.coincident_losses(self.coincident, &self.owner) {
            // Several selections of one owner give one loss.
            if !losses.contains(&loss) {
                losses.push(loss);
            }
        }
    }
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
    /// Run `run` on a leading prefix of `items` in parallel, merging the work
    /// of each committed item in order.
    pub(super) fn fork_prefix<I: Sync, T: Send>(
        &self,
        ctx: &DecodeContext<'_>,
        items: &[I],
        run: impl Fn(&DecodeContext<'_>, &Self, &I) -> Option<T> + Sync,
    ) -> Vec<T> {
        let workers = cadmpeg_core::parallelism().min(items.len());
        if workers < 2 {
            return Vec::new();
        }
        let Some(forks) = self.forks(workers) else {
            return Vec::new();
        };
        let results = ctx.fork_prefix(workers, items, |local_ctx, item| {
            let local = forks.local();
            let value = run(local_ctx, &local, item)?;
            Some((value, local.completed(&forks)?))
        });
        results
            .into_iter()
            .map(|(value, used)| {
                self.merge(&used);
                value
            })
            .collect()
    }

    /// Commit one completed fork and merge its spent work into `self`.
    pub(super) fn commit_fork<T>(
        &self,
        ctx: &DecodeContext<'_>,
        result: Option<cadmpeg_core::decode::Forked<(T, SelectionWork)>>,
    ) -> Option<T> {
        let result = result?;
        if !ctx.commit_fork(&result) {
            return None;
        }
        let (value, used) = result.value;
        self.merge(&used);
        Some(value)
    }

    pub(super) fn forks(&self, workers: usize) -> Option<ProfileForks> {
        if self.notes.get() != ProfileNotes::NONE {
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
            join_envelope_features: self.join_envelope_features.borrow().clone(),
            counts: self.counts(),
            counted_features: self.counted_features.borrow().clone(),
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

    pub(super) fn merge(&self, work: &SelectionWork) {
        if let Some(limit) = work.join_envelope_limit {
            self.join_envelope_limit.set(Some(limit));
        }
        self.join_envelope_features
            .borrow_mut()
            .append(&work.join_envelope_features);
        let mut paid_builds = self.paid_builds.borrow_mut();
        let repeated: usize = work
            .paid_builds
            .iter()
            .filter(|(build, charged)| paid_builds.insert(*build, *charged).is_some())
            .map(|(_, charged)| charged)
            .sum();
        match work.arrangement.checked_sub(repeated) {
            Some(0) => {}
            Some(arrangement) => {
                self.arrangement.charge_by(arrangement);
            }
            None => self.arrangement.exhaust(),
        }
        if work.crossing > 0 {
            self.crossing_run_matches.charge_by(work.crossing);
        }
        self.add_counts(work.counts);
        let mut counted_features = self.counted_features.borrow_mut();
        for (features, add) in counted_features.iter_mut().zip(&work.counted_features) {
            features.append(add);
        }
    }

    pub(super) fn counts(&self) -> [usize; ProfileNotes::COUNT] {
        self.counts.get()
    }

    fn add_counts(&self, add: [usize; ProfileNotes::COUNT]) {
        let mut counts = self.counts.get();
        for (count, extra) in counts.iter_mut().zip(add) {
            if let Some(next) = count.checked_add(extra) {
                *count = next;
            }
        }
        self.counts.set(counts);
    }

    /// The closed selections that hold `note`.
    pub(crate) fn count(&self, note: ProfileNotes) -> usize {
        note.ordinals().map(|note| self.counts.get()[note]).sum()
    }

    /// Add `note` to the open selection.
    pub(crate) fn note(&self, note: ProfileNotes) {
        self.notes.set(self.notes.get() | note);
    }

    /// Count `note` once more, also when the open selection holds it.
    pub(crate) fn record(&self, note: ProfileNotes) {
        let mut counts = self.counts.get();
        note.ordinals().for_each(|note| {
            if let Some(next) = counts[note].checked_add(1_usize) {
                counts[note] = next;
            }
        });
        self.counts.set(counts);
    }

    pub(super) fn name_counted(&self, feature: &str, before: [usize; ProfileNotes::COUNT]) {
        if self.join_envelope_capped.take() {
            self.join_envelope_features.borrow_mut().push(feature);
        }
        let mut counted_features = self.counted_features.borrow_mut();
        for ((features, count), before) in
            counted_features.iter_mut().zip(self.counts()).zip(before)
        {
            if count > before {
                features.push(feature);
            }
        }
    }

    pub(crate) fn note_join_envelope_capped(&self, limit: usize) {
        self.join_envelope_limit.set(Some(limit));
        self.join_envelope_capped.set(true);
    }

    pub(crate) fn new() -> Self {
        Self::with_arrangement_work(MAX_ARRANGEMENT_WALK_WORK)
    }

    pub(crate) fn with_isolated_flags(&self) -> Self {
        let mut work = Self::with_arrangement_work(self.isolated_limit);
        work.isolated_limit = self.isolated_limit;
        work.shared_arrangements
            .borrow_mut()
            .clone_from(&self.shared_arrangements.borrow());
        work
    }

    /// Counts the selections that `other` finished as selections of this work.
    pub(super) fn count_notes_of(&self, other: &Self) {
        if let Some(limit) = other.join_envelope_limit.get() {
            self.note_join_envelope_capped(limit);
        }
        self.add_counts(other.counts());
    }

    pub(super) fn note_skips_of(&self, other: &Self) {
        self.note(other.notes.get() & LEFT_OUT);
    }

    pub(super) fn skipped(&self) -> bool {
        self.notes.get().meets(LEFT_OUT)
    }

    pub(super) fn charge_walks(&self, curves: Option<usize>) -> bool {
        let charged = curves.is_some_and(|curves| self.arrangement.charge_by(curves));
        if !charged {
            self.note(ProfileNotes::ARRANGEMENT_SKIPPED);
        }
        charged
    }

    pub(crate) fn with_arrangement_work(limit: usize) -> Self {
        Self {
            isolated_limit: MAX_ARRANGEMENT_WALK_WORK,
            join_envelope_limit: Cell::new(None),
            join_envelope_capped: Cell::new(false),
            join_envelope_features: RefCell::default(),
            arrangement: WorkBudget::new(limit),
            member_faces: std::cell::RefCell::new(None),
            crossing_run_matches: WorkBudget::new(MAX_CROSSING_RUN_MATCH_WORK),
            notes: Cell::default(),
            counts: Cell::default(),
            counted_features: RefCell::default(),
            sampled_regions: RefCell::new(FastMap::default()),
            arrangement_reuse: RefCell::new(None),
            shared_arrangements: RefCell::new(None),
            paid_builds: RefCell::default(),
        }
    }

    pub(crate) fn find_entity<'a>(
        &self,
        entities: &'a [crate::design::sketches::SketchEntity],
        id: &cadmpeg_ir::design::ids::SketchEntityId,
    ) -> Option<&'a crate::design::sketches::SketchEntity> {
        entities.get(self.entity_position(entities, id)?)
    }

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
                positions: OnceLock::new(),
                sketch_members: OnceLock::new(),
                layouts: RwLock::default(),
                atomic_regions: RwLock::default(),
                atomic_locks: std::sync::Mutex::default(),
                refined_samples: RwLock::default(),
                refined_locks: std::sync::Mutex::default(),
                trimmed: OnceLock::new(),
            })));
        let outer_paid = self.paid_builds.take();
        let result = run();
        self.paid_builds.replace(outer_paid);
        self.shared_arrangements.replace(outer);
        result
    }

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
                let mut positions = FastMap::with_capacity_and_hasher(
                    entities.len(),
                    cadmpeg_ir::identity_hash::FastBuildHasher::default(),
                );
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

    fn profile_layout(
        &self,
        key: ArrangementKey,
        compute: impl FnOnce() -> Option<ProfileLayout>,
    ) -> Option<Arc<ProfileLayout>> {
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
                self.note(ProfileNotes::DENSIFICATION_SKIPPED);
            }
            return layout;
        }
        let outer = self.notes.get();
        self.notes
            .set(outer.without(ProfileNotes::DENSIFICATION_SKIPPED));
        let layout = compute();
        let skipped = self.notes.get().holds(ProfileNotes::DENSIFICATION_SKIPPED);
        self.note(outer);
        let layout = layout.map(Arc::new);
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
        layout
    }

    pub(crate) fn trimmed_sketch_region<H>(
        &self,
        sketch: &crate::design::sketches::Sketch,
        entities: &[crate::design::sketches::SketchEntity],
        outer: &[crate::design::profiles::SketchProfileBoundaryUse],
        holes: &[H],
        tolerance: f64,
    ) -> Option<cadmpeg_ir::design::selection::SketchRegion>
    where
        H: std::ops::Deref<Target = [crate::design::profiles::SketchProfileBoundaryUse]>,
    {
        let shared = self.shared_arrangements.borrow().clone();
        let shared = shared
            .as_ref()
            .filter(|shared| shared.holds(arrangement_key(sketch, entities, tolerance)))
            .map(|shared| {
                shared
                    .trimmed
                    .get_or_init(|| TrimmedRegions::within(tolerance))
            })
            .filter(|regions| regions.tolerance().to_bits() == tolerance.to_bits());
        match shared {
            Some(regions) => regions.region(entities, &sketch.id, outer, holes),
            None => TrimmedRegions::within(tolerance).region(entities, &sketch.id, outer, holes),
        }
    }

    pub(super) fn refined_region_samples(
        &self,
        sketch: &crate::design::sketches::Sketch,
        entities: &[crate::design::sketches::SketchEntity],
        arcs: EllipticalArcs,
        tolerance: f64,
        compute: impl FnOnce() -> Vec<RegionSample>,
    ) -> RegionSamples {
        let mut key = arrangement_key(sketch, entities, tolerance);
        key.4 = arcs.within(sketch, entities, self);
        let shared = self
            .shared_arrangements
            .borrow()
            .as_ref()
            .filter(|shared| shared.holds(key))
            .cloned();
        let Some(shared) = shared else {
            return compute().into();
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
        let built = compute().into();
        let samples = Arc::clone(
            shared
                .refined_samples
                .write()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(key)
                .or_insert(built),
        );
        samples
    }

    fn arrangement_faces(
        &self,
        key: ArrangementKey,
        build: impl FnOnce() -> Result<Option<ArrangementFaces>, CodecError>,
    ) -> Result<Option<Arc<ArrangementFaces>>, CodecError> {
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
                self.note(*set);
                true
            }
        }
    }

    fn run_build<T>(
        &self,
        key: (ArrangementMode, ArrangementKey),
        build: impl FnOnce() -> Result<Option<T>, CodecError>,
        keep: impl FnOnce(ArrangementBuild<T>),
    ) -> Result<Option<Arc<T>>, CodecError> {
        let exhausted = self.arrangement.exhausted();
        let outer = self.notes.take();
        let inferred = self.inferred_counts();
        let consumed = self.arrangement.consumed();
        let faces = build();
        let set = self.notes.get();
        let reusable = self.inferred_counts() == inferred
            && (exhausted || !(self.arrangement.exhausted() || set != ProfileNotes::NONE));
        let charged = self
            .arrangement
            .consumed()
            .checked_sub(consumed)
            .ok_or_else(|| CodecError::malformed("arrangement work budget underflow"))?;
        self.note(outer);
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

    pub(super) fn region_samples(
        &self,
        regions: &[AtomicSketchRegion],
        tolerance: f64,
        sample: impl FnOnce() -> Vec<RegionSample>,
    ) -> RegionSamples {
        use std::hash::{BuildHasher, Hasher};

        let same_points = |left: &[Point2], right: &[Point2]| {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right)
                    .all(|(a, b)| a.u.to_bits() == b.u.to_bits() && a.v.to_bits() == b.v.to_bits())
        };
        let tol_bits = tolerance.to_bits();
        let mut hasher = cadmpeg_ir::identity_hash::FastBuildHasher::default().build_hasher();
        hasher.write_u64(tol_bits);
        hasher.write_usize(regions.len());
        for region in regions {
            hasher.write_usize(region.polyline.len());
            for point in &region.polyline {
                hasher.write_u64(point.u.to_bits());
                hasher.write_u64(point.v.to_bits());
            }
        }
        let hash = hasher.finish();
        let hit = self
            .sampled_regions
            .borrow()
            .get(&hash)
            .and_then(|bucket| {
                bucket.iter().find(|entry| {
                    entry.tolerance == tol_bits
                        && entry.polylines.len() == regions.len()
                        && entry
                            .polylines
                            .iter()
                            .zip(regions)
                            .all(|(polyline, region)| same_points(polyline, &region.polyline))
                })
            })
            .map(|entry| entry.samples.clone());
        if let Some(samples) = hit {
            return samples;
        }
        let samples: RegionSamples = sample().into();
        self.sampled_regions
            .borrow_mut()
            .entry(hash)
            .or_default()
            .push(RegionSampleEntry {
                tolerance: tol_bits,
                polylines: regions
                    .iter()
                    .map(|region| region.polyline.clone())
                    .collect(),
                samples: samples.clone(),
            });
        samples
    }

    pub(crate) fn inferred_counts(&self) -> (usize, usize) {
        (
            self.count(ProfileNotes::HOLE_BOUNDARY_INFERRED),
            self.count(ProfileNotes::REGION_HOLE_INFERRED),
        )
    }

    pub(crate) fn set_inferred_counts(&self, inferred: (usize, usize)) {
        let mut counts = self.counts.get();
        for (note, count) in [
            (ProfileNotes::HOLE_BOUNDARY_INFERRED, inferred.0),
            (ProfileNotes::REGION_HOLE_INFERRED, inferred.1),
        ] {
            note.ordinals().for_each(|note| counts[note] = count);
        }
        self.counts.set(counts);
    }

    /// The assumptions that the open selection holds.
    pub(crate) fn assumed(&self) -> ProfileNotes {
        self.notes.get().without(ProfileNotes::SKIPS)
    }

    pub(crate) fn set_assumed(&self, assumed: ProfileNotes) {
        self.notes
            .set((self.notes.get() & ProfileNotes::SKIPS) | assumed);
    }

    /// The result of `read` and its assumptions, which the open selection does
    /// not hold until [`Self::assume`] adds them.
    pub(crate) fn reading<T>(&self, read: impl FnOnce() -> T) -> (T, ReadingAssumptions) {
        let outer = (self.assumed(), self.inferred_counts());
        self.set_assumed(ProfileNotes::NONE);
        self.set_inferred_counts((0, 0));
        let result = read();
        let assumptions = ReadingAssumptions {
            notes: self.assumed(),
            inferred: self.inferred_counts(),
        };
        self.set_assumed(outer.0);
        self.set_inferred_counts(outer.1);
        (result, assumptions)
    }

    /// Add the assumptions of a reading to the open selection.
    pub(crate) fn assume(&self, assumptions: ReadingAssumptions) {
        self.note(assumptions.notes);
        let (hole, region) = self.inferred_counts();
        if let (Some(holes), Some(regions)) = (
            hole.checked_add(assumptions.inferred.0),
            region.checked_add(assumptions.inferred.1),
        ) {
            self.set_inferred_counts((holes, regions));
        }
    }

    pub(crate) fn coincident_selections(&self) -> [usize; 2] {
        [
            self.count(ProfileNotes::COINCIDENT),
            self.count(ProfileNotes::COINCIDENT_CIRCLE_PIECE),
        ]
    }

    /// One loss that names `owner` for each assumption on coincident curves
    /// that a selection closed after the counts `before` made.
    pub(crate) fn coincident_losses(&self, before: [usize; 2], owner: &str) -> Vec<LossNote> {
        let [direction, circle_piece] = self.coincident_selections();
        let mut losses = Vec::new();
        if direction != before[0] {
            losses.push(F3dLossCode::FeatureProfileCoincidentDirectionAssumed.note(format!(
                "{owner} selects a profile that depends on the member flags of an edge of coincident curves: a selected ring has such an edge, or a ring with such an edge has the curves of a member list. The reading accepts such an edge when one distinct member that names one of its curves has that curve's traversal direction, and it checks no flag of the edge's other members; which curve's direction sets the flag is open (DR-124)."
            )));
        }
        if circle_piece != before[1] {
            losses.push(F3dLossCode::FeatureProfileCoincidentCirclePieceAssumed.note(format!(
                "{owner} selects a profile through a member of a circle whose coincident twin has a member with the same words, where the piece count exceeds the nodes of the member-list partition by one. The reading adds a node at angle pi and takes a piece that this node does not bound; the cause and position of the extra piece are open (DR-500)."
            )));
        }
        losses
    }

    pub(crate) fn assumptions(&self) -> usize {
        let mut counts = self.counts.get();
        for ordinal in ProfileNotes::SKIPS.ordinals() {
            if let Some(slot) = counts.get_mut(ordinal) {
                *slot = 0_usize;
            }
        }
        let mut total = 0_usize;
        for count in counts {
            if let Some(next) = total.checked_add(count) {
                total = next;
            }
        }
        total
    }

    pub(crate) fn assuming<T>(&self, run: impl FnOnce() -> T) -> (T, bool) {
        let outer = self.assumed();
        let counted = self.assumptions();
        self.set_assumed(ProfileNotes::NONE);
        let result = run();
        let assumed = self.assumed() != ProfileNotes::NONE || self.assumptions() != counted;
        self.note(outer);
        (result, assumed)
    }

    /// Open a selection of `owner`. The end of the returned value closes it as
    /// [`Self::finish_selection`] does, and adds its
    /// [`Self::coincident_losses`] to `losses`.
    pub(super) fn open_selection<'a>(
        &'a self,
        owner: String,
        losses: &'a RefCell<Vec<LossNote>>,
    ) -> OpenSelection<'a> {
        OpenSelection {
            work: self,
            owner,
            before: self.counts(),
            coincident: self.coincident_selections(),
            losses,
        }
    }

    pub(crate) fn finish_selection(&self) {
        self.record(self.notes.take());
    }

    pub(crate) fn discard_island_assumptions(&self) {
        let island = ProfileNotes::ISLAND_ABSENCE | ProfileNotes::POLYLINE_SIDE;
        self.notes.set(self.notes.get().without(island));
    }

    pub(crate) fn losses(&self) -> Vec<LossNote> {
        use counted_incidence::named_pieces::MAX_CHANGED_RING_CHOICES;
        let named = |features: &NamedRecords| {
            if features.is_empty() {
                String::new()
            } else {
                format!(" Records: {features}.")
            }
        };
        let mut losses = Vec::new();
        if let Some(limit) = self.join_envelope_limit.get() {
            let named = named(&self.join_envelope_features.borrow());
            losses.push(F3dLossCode::FeatureProfileJoinEnvelopeCapped.note(format!(
                "Join profile envelope searches exceeded MAX_JOIN_ENVELOPE_COMPARISONS ({limit}); their selections retain native identities.{named}"
            )));
        }
        let counts = self.counts.get();
        let counted_features = self.counted_features.borrow();
        for (note, code, text) in [
            (
                ProfileNotes::ARRANGEMENT_SKIPPED,
                F3dLossCode::FeatureProfileArrangementCapped,
                format!("profile selection(s) skipped the sketch arrangement search because the arrangement walks exceeded MAX_ARRANGEMENT_WALK_WORK ({MAX_ARRANGEMENT_WALK_WORK}), or skipped a stored ring because its changed curves have more than MAX_CHANGED_RING_CHOICES ({MAX_CHANGED_RING_CHOICES}) choices of pieces.").as_str(),
            ),
            (
                ProfileNotes::DENSIFICATION_SKIPPED,
                F3dLossCode::FeatureProfileDensificationCapped,
                "profile selection(s) skipped a certified profile test because a curve could not be divided into chords close enough to it within the limits.",
            ),
            (
                ProfileNotes::CROSSING_LOOP_SKIPPED,
                F3dLossCode::FeatureProfileCrossingLoopCapped,
                format!("profile selection(s) skipped the self-crossing loop split because more than MAX_CROSSING_LOOP_CANDIDATES ({MAX_CROSSING_LOOP_CANDIDATES}) atomic regions lie in one stored loop.").as_str(),
            ),
            (
                ProfileNotes::CROSSING_LOOP,
                F3dLossCode::FeatureProfileCrossingLoopAssumed,
                "profile selection(s) split a self-crossing stored loop into atomic regions by curve-use counts; the stored curve order of the loop was not checked, and atomic faces that enclose an island were assumed not to be selected.",
            ),
            (
                ProfileNotes::LOOP_FLAGS,
                F3dLossCode::FeatureProfileLoopFlagsAssumed,
                "profile selection(s) joined stored loops to atomic faces by reading each entry's first operand as a traversal flag; that reading is assumed (DR-124), and the listed entry order was not checked.",
            ),
            (
                ProfileNotes::CUT_REGIONS,
                F3dLossCode::FeatureProfileCutRegionsAssumed,
                "profile selection(s) took atomic regions bounded by the stored profile's curves from the faces the cut changed on planes parallel to the Sketch: a region is selected when one interior point lay on such a face before the cut and on none after it. The region boundaries were not compared with the face boundaries.",
            ),
            (
                ProfileNotes::CUT_REGIONS_BEYOND_PROFILE,
                F3dLossCode::FeatureProfileCutRegionsAssumed,
                "profile selection(s) took the atomic regions a cut removed from the planes it changed, in place of a stored profile reading that covers other regions: a region is removed when one interior point lay on such a face before the cut and on none after it. The extrude is a Cut, and at least one taken region is bounded by curves outside the stored profile. A region over no face of those planes before or after the cut is left unselected, and the region boundaries were not compared with the face boundaries.",
            ),
            (
                ProfileNotes::PIECE_PARTITION,
                F3dLossCode::FeatureProfilePiecePartitionAssumed,
                "profile selection(s) matched counted members to a face whose edges curves outside the member list split. The reading takes the participating curves of each member's piece words from its member list; whether the serialized tracking graph names other curves is open (DR-500).",
            ),
            (
                ProfileNotes::LATER_CURVE_BOUNDARY,
                F3dLossCode::FeatureProfileLaterCurveBoundaryAssumed,
                "profile selection(s) took the one atomic face that every named curve bounds, although the face boundary also holds curves that the member list does not name and whose persistent identities are above every named identity. Whether the Sketch gained those curves after the selection was stored is open (DR-1076).",
            ),
            (
                ProfileNotes::REVOLVE_AXIS_SIDE,
                F3dLossCode::FeatureProfileRevolveAxisSideAssumed,
                "Revolve profile selection(s) took the faces on one side of the Revolve axis. When both sides fit, the faces of each ring on the two sides are mirror images about the axis within the linear tolerance, and the Revolve turns fully, so both sides give one body; the choice of side is not stored (DR-1076).",
            ),
            (
                ProfileNotes::ISLAND_ABSENCE,
                F3dLossCode::FeatureProfileIslandAbsenceAssumed,
                "profile selection(s) took a face that a curve outside the arrangement can lie in: a periodic NURBS or an ellipse whose box meets or holds a piece of the face boundary or lies in a face with islands, an open elliptical arc in the face, or another curve without a box. The region was taken without an island of that curve (DR-124).",
            ),
            (
                ProfileNotes::POLYLINE_SIDE,
                F3dLossCode::FeatureProfilePolylineSideAssumed,
                "profile selection(s) took the side of a face polyline for a projected point within the linear tolerance of a certified NURBS tube of the face boundary. The boundary curve can lie on the other side of the point (DR-124).",
            ),
            (
                ProfileNotes::CAP_OUTLINE,
                F3dLossCode::FeatureProfileCapOutlineAssumed,
                "profile selection(s) were read from an end cap whose outline has a sketch curve that is not a line or circular arc. The boundary comparison is incomplete: only that curve's ends were checked on the cap boundary, and the cap edges it should cover were checked against its samples at their end and interior points.",
            ),
            (
                ProfileNotes::CAP_CARRIER,
                F3dLossCode::FeatureProfileCapCarrierAssumed,
                "profile selection(s) were read from an end cap with an edge whose carrier is not proven. The reading assumes, from the edge's end points and interior sample, that the edge is the straight line between its ends, or the circular arc through its ends and the sample.",
            ),
            (
                ProfileNotes::SHORTEST_LOOP,
                F3dLossCode::FeatureProfileShortestLoopAssumed,
                "profile selection(s) pick a Sketch curve that several profile loops use, and no history state selects one of the loops. The loop with the fewest curves was taken.",
            ),
            (
                ProfileNotes::CUT_FACE_UNREAD,
                F3dLossCode::FeatureProfileCutFaceUnread,
                "profile selection(s) of a cut took regions from some of the planes it changed, while a changed face on another plane has an outline that is not read. The regions are assumed to be complete, as the edges that this face gains and loses show no other removed area.",
            ),
            (
                ProfileNotes::HALF_LINE_SPAN,
                F3dLossCode::FeatureProfileHalfLineSpanAssumed,
                "profile selection(s) matched a profile loop from two boundary points spanning at least half of one line segment without checking the rest of the loop.",
            ),
            (
                ProfileNotes::HOLE_BOUNDARY_INFERRED,
                F3dLossCode::FeatureProfileHoleBoundaryInferred,
                "profile selection(s) assume that the supported hole boundary of an inserted region identifies the selected profile.",
            ),
            (
                ProfileNotes::REGION_HOLE_INFERRED,
                F3dLossCode::FeatureProfileRegionHoleInferred,
                "profile selection(s) assume that an inserted region's holes belong to the selected profile.",
            ),
            (
                ProfileNotes::CROSSING_RUNS_SKIPPED,
                F3dLossCode::FeatureProfileCrossingRunsCapped,
                format!("profile selection(s) skipped crossing-run member matching at MAX_CROSSING_RUN_MATCH_WORK ({MAX_CROSSING_RUN_MATCH_WORK}).").as_str(),
            ),
            (
                ProfileNotes::CROSSING_RUNS,
                F3dLossCode::FeatureProfileCrossingRunsAssumed,
                "profile selection(s) count consecutive pieces of a curve across a pruned interior crossing as one member use. The reading assumes that this crossing preserves the stored member multiplicity.",
            ),
            (
                ProfileNotes::COMPOSED_GROUPS,
                F3dLossCode::FeatureExtrudeProfileGroupUnionAssumed,
                "extrude profile group(s) compose multiple same-sketch region operands as the union of their regions (DR-165).",
            ),
            (
                ProfileNotes::BODY_CIRCLE_RINGS,
                F3dLossCode::FeatureProfileBodyCircleRingsAssumed,
                "profile selection(s) assume the smallest concentric sketch-circle ring set covering a cap bounded by a preceding body cylinder.",
            ),
        ] {
            for ordinal in note.ordinals().filter(|ordinal| counts[*ordinal] != 0) {
                let records = named(&counted_features[ordinal]);
                losses.push(code.note(format!("{} {text}{records}", counts[ordinal])));
            }
        }
        losses
    }
}

#[derive(Clone)]
struct SketchArrangementEdge {
    nodes: [usize; 2],
    boundary: crate::design::profiles::SketchProfileBoundaryUse,
    entity: usize,
    polyline: Vec<Point2>,
    coincident: Vec<crate::design::sketches::SketchEntityUse>,
}

#[derive(Clone)]
struct ArrangementFragment {
    crossing_join: bool,
    curve: crate::design::sketches::SketchEntityUse,
    coincident: Vec<crate::design::sketches::SketchEntityUse>,
    range: Option<[f64; 2]>,
    joint_curves: Vec<cadmpeg_ir::design::ids::SketchEntityId>,
}

impl ArrangementFragment {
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

    fn names(&self, member: &crate::design::sketches::SketchEntityUse) -> bool {
        std::iter::once(&self.curve)
            .chain(&self.coincident)
            .any(|curve| curve == member)
    }

    fn names_entity(&self, entity: &cadmpeg_ir::design::ids::SketchEntityId) -> bool {
        std::iter::once(&self.curve)
            .chain(&self.coincident)
            .any(|curve| &curve.entity == entity)
    }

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

#[derive(Clone)]
struct ArrangementRing {
    boundary: Vec<crate::design::profiles::SketchProfileBoundaryUse>,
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
            work.note(ProfileNotes::CROSSING_RUNS_SKIPPED);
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

    fn curves(&self) -> impl Iterator<Item = &cadmpeg_ir::design::ids::SketchEntityId> {
        self.fragments.iter().flat_map(|fragment| {
            std::iter::once(&fragment.curve.entity)
                .chain(fragment.coincident.iter().map(|use_| &use_.entity))
        })
    }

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
        let named = |fragment: usize| {
            let fragment: &ArrangementFragment = shared[fragment];
            (0..free.len()).filter(|member| fragment.names(free[*member]))
        };
        matching::complete(shared.len(), named).is_some()
    }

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

    /// The ring without the uses of the `excluded` curves. `None` when that
    /// leaves no fragment, or with `every_fragment` when it takes one away.
    fn without(
        &self,
        excluded: &HashSet<cadmpeg_ir::design::ids::SketchEntityId>,
        every_fragment: bool,
    ) -> Option<Cow<'_, Self>> {
        if excluded.is_empty() || !self.curves().any(|entity| excluded.contains(entity)) {
            return Some(Cow::Borrowed(self));
        }
        let fragments: Vec<_> = self
            .fragments
            .iter()
            .filter_map(|fragment| fragment.without(excluded))
            .collect();
        let held =
            !fragments.is_empty() && (!every_fragment || fragments.len() == self.fragments.len());
        held.then(|| {
            Cow::Owned(Self {
                boundary: self.boundary.clone(),
                fragments,
            })
        })
    }

    fn without_unnamed_or_later(
        &self,
        unnamed: &HashSet<cadmpeg_ir::design::ids::SketchEntityId>,
        later: &HashSet<cadmpeg_ir::design::ids::SketchEntityId>,
    ) -> Option<Cow<'_, Self>> {
        match self.without(later, false)? {
            Cow::Borrowed(ring) => ring.without(unnamed, true),
            Cow::Owned(ring) => ring
                .without(unnamed, true)
                .map(|ring| Cow::Owned(ring.into_owned())),
        }
    }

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

    pub(super) fn shared_fragments(&self) -> usize {
        self.fragments
            .iter()
            .filter(|fragment| !fragment.coincident.is_empty())
            .count()
    }
}

impl SketchArrangementFace {
    fn holds(&self, point: Point2, tolerance: f64) -> Option<bool> {
        pieces_hold(&self.pieces, point, tolerance)
    }

    /// The outer ring, then the holes.
    fn rings(&self) -> impl Iterator<Item = &ArrangementRing> {
        std::iter::once(&self.ring).chain(self.holes.iter().flatten())
    }

    fn on_ring(
        &self,
        point: Point2,
        entities: &[crate::design::sketches::SketchEntity],
        nurbs_spans: &CachedCurveSpans,
        tolerance: f64,
    ) -> bool {
        (self.ring.boundary.iter().zip(&self.boundary_entities)).any(|(use_, &entity)| {
            let entry = &entities[entity];
            match entry.geometry.curve() {
                Some(PlanarCurve::Nurbs(curve)) => {
                    let range = use_.parameter_range.endpoints();
                    nurbs_spans
                        .with_spans(entity, curve, |spans| spans.passes(range, point, tolerance))
                }
                _ => point_on_profile_boundary_use(point, use_, entry, tolerance),
            }
        })
    }

    fn may_hold(&self, points: &[Point2], tolerance: f64) -> bool {
        points
            .iter()
            .all(|point| point_in_box(*point, self.bounds, tolerance))
    }

    fn holds_component(&self, members: &[Point2], tolerance: f64) -> Option<bool> {
        members.iter().find_map(|node| self.holds(*node, tolerance))
    }
}

struct CachedCurveSpans {
    slots: FastMap<usize, OnceLock<Option<PlanarSpans>>>,
}

impl CachedCurveSpans {
    fn new(
        faces: &[SketchArrangementFace],
        entities: &[crate::design::sketches::SketchEntity],
        byte_limit: usize,
    ) -> Self {
        let mut slots = FastMap::default();
        let mut used_bytes = 0_usize;
        for face in faces {
            for &entity in &face.boundary_entities {
                if slots.contains_key(&entity) {
                    continue;
                }
                let Some(PlanarCurve::Nurbs(curve)) =
                    entities.get(entity).and_then(|e| e.geometry.curve())
                else {
                    continue;
                };
                let Some(est_bytes) = estimated_nurbs_spans_bytes(curve).and_then(|bytes| {
                    bytes.checked_add(std::mem::size_of::<(usize, OnceLock<Option<PlanarSpans>>)>())
                }) else {
                    continue;
                };
                let Some(next_bytes) = used_bytes.checked_add(est_bytes) else {
                    continue;
                };
                if next_bytes > byte_limit {
                    continue;
                }
                used_bytes = next_bytes;
                slots.insert(entity, OnceLock::new());
            }
        }
        Self { slots }
    }

    fn with_spans(
        &self,
        entity: usize,
        curve: &PcurveNurbs,
        check: impl FnOnce(&PlanarSpans) -> bool,
    ) -> bool {
        if let Some(slot) = self.slots.get(&entity) {
            return slot
                .get_or_init(|| PlanarSpans::build(curve))
                .as_ref()
                .is_some_and(check);
        }
        PlanarSpans::build(curve).is_some_and(|spans| check(&spans))
    }
}

fn estimated_nurbs_spans_bytes(curve: &PcurveNurbs) -> Option<usize> {
    let degree = usize::try_from(curve.degree()).ok()?;
    let count = curve.pole_rows().count();
    let knots = curve.knots().as_slice();
    if curve.periodic()
        || degree == 0
        || count <= degree
        || knots.len() != count.checked_add(degree)?.checked_add(1)?
    {
        return Some(0);
    }
    let domain = [knots[degree], knots[count]];
    if domain[0] >= domain[1] {
        return Some(0);
    }
    let spans = cadmpeg_ir::geometry::nurbs::bezier::bezier_span_count(knots, domain);
    let piece_bytes = degree
        .checked_add(1)?
        .checked_mul(std::mem::size_of::<[f64; 3]>())?
        .checked_add(128)?;
    spans.checked_mul(piece_bytes)
}

struct ArrangementFaces {
    faces: Vec<SketchArrangementFace>,
    nurbs_spans: CachedCurveSpans,
}

impl ArrangementFaces {
    fn new(
        faces: Vec<SketchArrangementFace>,
        entities: &[crate::design::sketches::SketchEntity],
        byte_limit: usize,
    ) -> Self {
        let nurbs_spans = CachedCurveSpans::new(&faces, entities, byte_limit);
        Self { faces, nurbs_spans }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ExcludedIsland {
    Absent,
    Possible,
    Present,
}

struct SketchArrangementFace {
    ring: ArrangementRing,
    boundary_entities: Vec<usize>,
    polyline: Vec<Point2>,
    holes: Option<Vec<ArrangementRing>>,
    excluded_island: ExcludedIsland,
    pieces: Vec<CertifiedPiece>,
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
    let Some(arranged) =
        work.arrangement_faces(arrangement_key(sketch, entities, tolerance), || {
            Ok(
                sketch_arrangement_faces(sketch, entities, tolerance, work, ctx)?.map(|faces| {
                    ArrangementFaces::new(faces, entities, MAX_CACHED_ARRANGEMENT_SPAN_BYTES)
                }),
            )
        })?
    else {
        return Ok(None);
    };
    let faces: &[SketchArrangementFace] = &arranged.faces;
    let nurbs_spans = &arranged.nurbs_spans;
    let mut boundary = None;
    let mut boundary_count = 0_usize;
    for face in faces {
        if !face.may_hold(points, tolerance) {
            continue;
        }
        if points
            .iter()
            .all(|point| face.on_ring(*point, entities, nurbs_spans, tolerance))
        {
            boundary_count = boundary_count
                .checked_add(1_usize)
                .ok_or_else(|| CodecError::malformed("boundary match count overflow"))?;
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
    let mut interior_count = 0_usize;
    let mut assumed = false;
    for face in faces {
        if !face.may_hold(points, tolerance) {
            continue;
        }
        let mut excluded = false;
        let mut assumed_out = false;
        let mut assumed_in = false;
        for point in points {
            if face.on_ring(*point, entities, nurbs_spans, tolerance) {
                excluded = true;
                break;
            }
            match face.holds(*point, tolerance) {
                Some(false) => {
                    excluded = true;
                    break;
                }
                Some(true) => {}
                None if encloses(face.polyline.iter().copied(), *point) => assumed_in = true,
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
        interior_count = interior_count
            .checked_add(1_usize)
            .ok_or_else(|| CodecError::malformed("interior match count overflow"))?;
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

fn box_holds(outer: [Point2; 2], inner: [Point2; 2], tolerance: f64) -> bool {
    outer[0].u <= inner[0].u + tolerance
        && outer[0].v <= inner[0].v + tolerance
        && outer[1].u + tolerance >= inner[1].u
        && outer[1].v + tolerance >= inner[1].v
}

/// The profile loops of a sketch and its curves in no loop. An arrangement
/// takes each of them whole or not at all.
struct ArrangementUnits<'a> {
    sketch: &'a crate::design::sketches::Sketch,
    entities: &'a [crate::design::sketches::SketchEntity],
    /// The curves of each unit, their box, and whether the unit is a loop.
    units: Vec<(
        Vec<&'a cadmpeg_ir::design::ids::SketchEntityId>,
        [Point2; 2],
        bool,
    )>,
}

impl<'a> ArrangementUnits<'a> {
    /// `None` when a curve has no box.
    fn of(
        sketch: &'a crate::design::sketches::Sketch,
        entities: &'a [crate::design::sketches::SketchEntity],
    ) -> Option<Self> {
        let members = entities
            .iter()
            .filter(|entity| entity.sketch == sketch.id && !entity.construction)
            .filter(|entity| !matches!(&entity.geometry, SketchGeometry::Text(_)))
            .collect::<Vec<_>>();
        let mut curve_box = FastMap::default();
        for entity in &members {
            curve_box.insert(entity.id(), entity.geometry.bounds()?);
        }
        let mut units = Vec::new();
        let mut in_loop = FastSet::default();
        for profile in &sketch.profiles {
            let mut ids = Vec::new();
            let mut boxes = Vec::new();
            for use_ in profile {
                let (id, bounds) = curve_box.get_key_value(&use_.entity)?;
                in_loop.insert(*id);
                ids.push(*id);
                boxes.push(*bounds);
            }
            units.push((ids, merged_bounds(boxes)?, true));
        }
        for entity in &members {
            if !in_loop.contains(entity.id()) {
                units.push((vec![entity.id()], curve_box[entity.id()], false));
            }
        }
        Some(Self {
            sketch,
            entities,
            units,
        })
    }

    /// Whether each unit holds a curve of `focus`. `None` when none does.
    fn holding(
        &self,
        focus: &HashSet<cadmpeg_ir::design::ids::SketchEntityId>,
    ) -> Option<Vec<bool>> {
        let kept = self
            .units
            .iter()
            .map(|(ids, _, _)| ids.iter().any(|id| focus.contains(*id)))
            .collect::<Vec<_>>();
        kept.contains(&true).then_some(kept)
    }

    /// The sketch and its entities without the units that `kept` leaves out.
    /// Text stays.
    fn restricted(
        &self,
        kept: &[bool],
    ) -> (
        crate::design::sketches::Sketch,
        Vec<crate::design::sketches::SketchEntity>,
    ) {
        let keep_ids = self
            .units
            .iter()
            .zip(kept)
            .filter(|(_, keep)| **keep)
            .flat_map(|(unit, _)| unit.0.iter().copied())
            .collect::<HashSet<_>>();
        let entities = self
            .entities
            .iter()
            .filter(|entity| {
                entity.sketch != self.sketch.id
                    || entity.construction
                    || keep_ids.contains(entity.id())
                    || matches!(&entity.geometry, SketchGeometry::Text(_))
            })
            .cloned()
            .collect::<Vec<_>>();
        let mut sketch = self.sketch.clone();
        sketch
            .profiles
            .retain(|profile| profile.iter().all(|use_| keep_ids.contains(&use_.entity)));
        (sketch, entities)
    }
}

fn arrangement_focus(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    focus: &HashSet<cadmpeg_ir::design::ids::SketchEntityId>,
    tolerance: f64,
) -> Option<(
    crate::design::sketches::Sketch,
    Vec<crate::design::sketches::SketchEntity>,
)> {
    let arranged = ArrangementUnits::of(sketch, entities)?;
    let units = &arranged.units;
    let mut kept = arranged.holding(focus)?;
    let hull_of = |kept: &[bool]| {
        let kept = units.iter().zip(kept).filter(|(_, keep)| **keep);
        merged_bounds(kept.map(|(unit, _)| unit.1))
    };
    loop {
        let hull = hull_of(&kept)?;
        let mut grew = false;
        for (index, unit) in units.iter().enumerate() {
            let container = unit.2 && box_holds(unit.1, hull, tolerance);
            if !kept[index] && !container && boxes_overlap(unit.1, hull, tolerance) {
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
    (!kept.iter().all(|keep| *keep)).then(|| arranged.restricted(&kept))
}

/// The faces of the arrangement near some curves, with the sketch and the
/// entities that they were built from.
struct FocusedFaces<'a> {
    sketch: Cow<'a, crate::design::sketches::Sketch>,
    entities: Cow<'a, [crate::design::sketches::SketchEntity]>,
    faces: Vec<SketchArrangementFace>,
    /// Whether only the units near the curves were searched, so that another
    /// walk of the arrangement can have the same curves.
    local: bool,
}

type Focus<'a> = (
    Cow<'a, crate::design::sketches::Sketch>,
    Cow<'a, [crate::design::sketches::SketchEntity]>,
);

/// The units that can change the faces of the `focus` curves, with their
/// arrangement faces where these are defined.
fn whole_focus_faces<'a>(
    sketch: &'a crate::design::sketches::Sketch,
    entities: &'a [crate::design::sketches::SketchEntity],
    focus: &HashSet<cadmpeg_ir::design::ids::SketchEntityId>,
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
    mode: ArrangementMode,
) -> Result<(Focus<'a>, Option<Vec<SketchArrangementFace>>), CodecError> {
    let (sketch, entities) = match arrangement_focus(sketch, entities, focus, tolerance) {
        Some((sketch, entities)) => (Cow::Owned(sketch), Cow::Owned(entities)),
        None => (Cow::Borrowed(sketch), Cow::Borrowed(entities)),
    };
    let faces = curve_arrangement_faces_with_mode(&sketch, &entities, tolerance, work, ctx, mode)?;
    Ok(((sketch, entities), faces))
}

/// The arrangement faces of the units that can change the faces of the
/// `focus` curves. Where these units have no defined arrangement, the faces
/// that only the `focus` curves bound are searched among the units near them.
fn focused_arrangement_faces<'a>(
    sketch: &'a crate::design::sketches::Sketch,
    entities: &'a [crate::design::sketches::SketchEntity],
    focus: &HashSet<cadmpeg_ir::design::ids::SketchEntityId>,
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
    mode: ArrangementMode,
) -> Result<Option<FocusedFaces<'a>>, CodecError> {
    let skipped = work.notes.get().holds(ProfileNotes::ARRANGEMENT_SKIPPED);
    let ((sketch, entities), faces) =
        whole_focus_faces(sketch, entities, focus, tolerance, work, ctx, mode)?;
    if let Some(faces) = faces {
        return Ok(Some(FocusedFaces {
            sketch,
            entities,
            faces,
            local: false,
        }));
    }
    if work.arrangement.exhausted()
        || work.notes.get().holds(ProfileNotes::ARRANGEMENT_SKIPPED) != skipped
    {
        return Ok(None);
    }
    local_arrangement_faces(&sketch, &entities, focus, tolerance, work, ctx, mode)
}

/// The arrangement of the units that hold a `focus` curve and of each unit
/// whose box meets, within `tolerance`, the box of a face that only `focus`
/// curves bound. No other unit changes such a face, and a face of the whole
/// arrangement that only these curves bound is one here. No other face is
/// returned. `None` when a curve has no box, no focus curve is in the
/// sketch, every unit joins, these units have no defined arrangement either,
/// or the work runs out.
fn local_arrangement_faces<'a>(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    focus: &HashSet<cadmpeg_ir::design::ids::SketchEntityId>,
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
    mode: ArrangementMode,
) -> Result<Option<FocusedFaces<'a>>, CodecError> {
    let arranged = geometric!(ArrangementUnits::of(sketch, entities));
    let mut kept = geometric!(arranged.holding(focus));
    let bounded_by_focus = |face: &SketchArrangementFace| {
        face.ring.fragments.iter().all(|fragment| {
            std::iter::once(&fragment.curve)
                .chain(&fragment.coincident)
                .any(|use_| focus.contains(&use_.entity))
        })
    };
    while kept.contains(&false) {
        let (sketch, entities) = arranged.restricted(&kept);
        let mut faces = geometric!(curve_arrangement_faces_with_mode(
            &sketch, &entities, tolerance, work, ctx, mode
        )?);
        faces.retain(bounded_by_focus);
        let charged = arranged
            .units
            .len()
            .checked_mul(faces.len())
            .is_some_and(|count| work.arrangement.charge_by(count));
        if !charged {
            work.note(ProfileNotes::ARRANGEMENT_SKIPPED);
            return Ok(None);
        }
        let mut grew = false;
        for (keep, unit) in kept.iter_mut().zip(&arranged.units) {
            let near = |face: &SketchArrangementFace| boxes_overlap(unit.1, face.bounds, tolerance);
            if !*keep && faces.iter().any(near) {
                *keep = true;
                grew = true;
            }
        }
        if !grew {
            return Ok(Some(FocusedFaces {
                sketch: Cow::Owned(sketch),
                entities: Cow::Owned(entities),
                faces,
                local: true,
            }));
        }
    }
    Ok(None)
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
    let FocusedFaces { faces, .. } = geometric!(focused_arrangement_faces(
        sketch,
        entities,
        &focus,
        tolerance,
        work,
        ctx,
        ArrangementMode::ProfileLoops,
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
            work.note(ProfileNotes::ARRANGEMENT_SKIPPED);
            return Ok(None);
        }
        let matches = (0..count).any(|start| {
            (0..count).all(|index| {
                start
                    .checked_add(index)
                    .and_then(|sum| sum.checked_rem(count))
                    .is_some_and(|at| *boundary[at] == program[index])
            }) || (0..count).all(|index| {
                start
                    .checked_add(count)
                    .and_then(|sum| sum.checked_sub(index))
                    .and_then(|diff| diff.checked_rem(count))
                    .is_some_and(|at| *boundary[at] == program[index])
            })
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

pub(super) fn arrangement_regions_matching_counted_rings(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    (rings, every_ring_counted): (&CountedMemberRings, bool),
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
            every_ring_counted,
            later,
        },
        unnamed,
        tolerance,
        work,
        ctx,
    )
}

pub(super) fn entities_share_carrier(
    entities: &[&crate::design::sketches::SketchEntity],
    tolerance: f64,
) -> bool {
    let segments = entities
        .iter()
        .map(|entity| (!entity.construction).then(|| entity.geometry.whole_segment())?)
        .collect::<Option<Vec<_>>>();
    match segments.as_deref() {
        Some([first, rest @ ..]) if !rest.is_empty() => rest
            .iter()
            .all(|other| segments_share_carrier(first, other, tolerance)),
        _ => false,
    }
}

/// Whether two splines, or two elliptical curves, that are no construction
/// geometry run along each other from end to end.
pub(super) fn run_together(
    left: &crate::design::sketches::SketchEntity,
    right: &crate::design::sketches::SketchEntity,
    tolerance: f64,
) -> bool {
    let whole = |entity: &crate::design::sketches::SketchEntity| {
        let is_curved = matches!(
            entity.geometry,
            SketchGeometry::Curve(PlanarCurve::Nurbs(_) | PlanarCurve::Ellipse { .. })
        );
        (is_curved && !entity.construction).then(|| whole_curve_range(&entity.geometry))?
    };
    let ranges = whole(left).zip(whole(right));
    ranges.is_some_and(|(left_range, right_range)| {
        runs_coincide(
            (&left.geometry, left_range),
            (&right.geometry, right_range),
            tolerance,
        )
    })
}

/// Whether two lines longer than `tolerance` lie on one line, or two arcs on
/// one circle.
fn segments_share_carrier(left: &PlanarSegment, right: &PlanarSegment, tolerance: f64) -> bool {
    let (start, end) = right.ends();
    on_same_circle(left, right, tolerance)
        || point_distance(start, end) > tolerance
            && collinear_line_segments(left, right, tolerance).is_some()
}

pub(super) struct SplitMemberRing {
    pub(super) concrete: Vec<SketchEntityUse>,
    /// Pieces of one stored member. They match by identity: that member has
    /// one traversal, and a piece may be stored either way along it.
    pub(super) split_carriers: Vec<Vec<cadmpeg_ir::design::ids::SketchEntityId>>,
}

fn ring_matches_split_spec(
    ring: &ArrangementRing,
    spec: &SplitMemberRing,
    match_traversal: bool,
) -> bool {
    if ring.fragments.iter().any(|fragment| fragment.crossing_join) {
        return false;
    }
    let ring_uses: Vec<&SketchEntityUse> = ring
        .fragments
        .iter()
        .flat_map(|fragment| std::iter::once(&fragment.curve).chain(&fragment.coincident))
        .collect();
    let ring_entities: Vec<&cadmpeg_ir::design::ids::SketchEntityId> =
        ring_uses.iter().map(|use_| &use_.entity).collect();
    let split_set: HashSet<&cadmpeg_ir::design::ids::SketchEntityId> =
        spec.split_carriers.iter().flatten().collect();
    if !spec.concrete.iter().all(|use_| {
        let same = |candidate: &&SketchEntityUse| {
            if match_traversal {
                *candidate == use_
            } else {
                candidate.entity == use_.entity
            }
        };
        let present = ring_uses.iter().copied().filter(same).count();
        if split_set.contains(&use_.entity) {
            present > 0
        } else {
            present
                == spec
                    .concrete
                    .iter()
                    .filter(|candidate| {
                        if match_traversal {
                            *candidate == use_
                        } else {
                            candidate.entity == use_.entity
                        }
                    })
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
        .all(|id| spec.concrete.iter().any(|use_| &use_.entity == *id) || split_set.contains(id))
}

/// The regions of the taken rings, each the outer ring of a face or one of its
/// holes, and whether a curve outside the arrangement can lie in one of them.
/// `None` when a ring is taken twice, a hole lies in no taken face, a face has
/// another hole, or such a curve does lie in a face.
fn regions_of_matches(
    faces: &[SketchArrangementFace],
    taken: &[(usize, Option<usize>)],
) -> Option<(
    Vec<crate::design::profiles::SketchProfileRegion>,
    ProfileNotes,
)> {
    let mut outers = Vec::new();
    let mut holes = Vec::new();
    for &(face, hole) in taken {
        match hole {
            None if !outers.contains(&face) => outers.push(face),
            Some(hole) if !holes.contains(&(face, hole)) => holes.push((face, hole)),
            _ => return None,
        }
    }
    if holes.iter().any(|(face, _)| !outers.contains(face)) {
        return None;
    }
    let mut assumptions = ProfileNotes::NONE;
    let mut regions = Vec::new();
    for face_index in &outers {
        let face = &faces[*face_index];
        if face.excluded_island == ExcludedIsland::Present {
            return None;
        }
        assumptions |=
            ProfileNotes::ISLAND_ABSENCE.when(face.excluded_island == ExcludedIsland::Possible);
        let islands = face.holes.as_ref()?;
        let named = holes
            .iter()
            .filter(|(face, _)| face == face_index)
            .map(|(_, hole)| islands[*hole].boundary.clone())
            .collect::<Vec<_>>();
        if named.len() != islands.len() {
            return None;
        }
        regions.push(
            crate::design::profiles::SketchProfileRegion::trimmed(
                face.ring.boundary.clone(),
                named,
            )
            .ok()?,
        );
    }
    Some((regions, assumptions))
}

pub(super) fn arrangement_regions_matching_split_rings(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    split_rings: &[SplitMemberRing],
    unnamed: &HashSet<cadmpeg_ir::design::ids::SketchEntityId>,
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<
    Option<(
        Vec<crate::design::profiles::SketchProfileRegion>,
        ProfileNotes,
    )>,
    CodecError,
> {
    if split_rings.is_empty() {
        return Ok(None);
    }
    let focus = split_rings
        .iter()
        .flat_map(|spec| {
            spec.concrete
                .iter()
                .map(|use_| &use_.entity)
                .chain(spec.split_carriers.iter().flatten())
                .cloned()
        })
        .chain(unnamed.iter().cloned())
        .collect::<HashSet<_>>();
    let (_, faces) = whole_focus_faces(
        sketch,
        entities,
        &focus,
        tolerance,
        work,
        ctx,
        ArrangementMode::CrossingRuns,
    )?;
    let faces = geometric!(faces);
    let mut taken = Vec::new();
    for spec in split_rings {
        let matching = |match_traversal| {
            let mut found: Vec<(usize, Option<usize>)> = Vec::new();
            for (face_index, face) in faces.iter().enumerate() {
                if ring_matches_split_spec(&face.ring, spec, match_traversal) {
                    found.push((face_index, None));
                }
                if let Some(islands) = &face.holes {
                    for (hole_index, hole_ring) in islands.iter().enumerate() {
                        if ring_matches_split_spec(hole_ring, spec, match_traversal) {
                            found.push((face_index, Some(hole_index)));
                        }
                    }
                }
            }
            found
        };
        let mut matched = matching(false);
        if matched.len() > 1 {
            matched = matching(true);
        }
        let [(face, hole)] = matched.as_slice() else {
            return Ok(None);
        };
        taken.push((*face, *hole));
    }
    Ok(regions_of_matches(&faces, &taken))
}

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
            face.rings()
                .any(|walk| walk.curves().collect::<HashSet<_>>() == ids)
        }) {
            return Ok(None);
        }
        let members = ring
            .iter()
            .map(|(use_, words)| (use_.entity.clone(), *words))
            .collect::<Vec<_>>();
        let mut valid = false;
        for walk in named_faces.iter().flat_map(SketchArrangementFace::rings) {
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
                let mut inside = 0_usize;
                for atomic in full_faces.iter() {
                    let Some(contained) =
                        member_loop_union::interior_side(atomic, face, tolerance, work)
                    else {
                        return Ok(None);
                    };
                    if contained {
                        inside = inside.checked_add(1_usize).ok_or_else(|| {
                            CodecError::malformed("contained face count overflow")
                        })?;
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
        let possible = full_faces.iter().any(|face| {
            face.excluded_island == ExcludedIsland::Possible
                || face.holes.as_ref().is_none_or(|holes| !holes.is_empty())
        });
        selected.assumptions |= ProfileNotes::ISLAND_ABSENCE.when(possible);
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
    let FocusedFaces {
        sketch,
        entities,
        faces,
        local,
    } = geometric!(focused_arrangement_faces(
        sketch,
        entities,
        &focus,
        tolerance,
        work,
        ctx,
        ArrangementMode::CrossingRuns,
    )?);
    let (sketch, entities) = (sketch.as_ref(), entities.as_ref());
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
    let settled = |mut selected: MemberRingRegions| {
        selected.identity_unique &= !local;
        selected.coincident_direction |=
            local && selected.assumptions.holds(ProfileNotes::COINCIDENT);
        selected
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
        return Ok(Some(settled(selected)));
    }
    if work.arrangement.exhausted()
        || !faces.iter().any(|face| {
            face.rings()
                .any(|ring| ring.fragments.iter().any(|fragment| fragment.crossing_join))
        })
    {
        return Ok(None);
    }
    Ok(match_member_rings(
        &faces,
        rings,
        unnamed,
        entities,
        (tolerance, true),
        work,
        ctx,
    )?
    .map(settled))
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
                let Some(base) = ring.without(later, false) else {
                    continue;
                };
                if !base.fragments.iter().any(|fragment| fragment.crossing_join) {
                    continue;
                }
                let alternative = base.crossing_runs(work)?;
                let Some(filtered) = alternative.without(unnamed, true) else {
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
            .flat_map(SketchArrangementFace::rings)
            .try_fold(0usize, |count, ring| {
                count
                    .checked_add(ring.boundary.len())?
                    .checked_add(ring.fragments.len())
            });
        if count.is_none_or(|count| !work.crossing_run_matches.charge_by(count)) {
            work.note(ProfileNotes::CROSSING_RUNS_SKIPPED);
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
    let mut taken = Vec::new();
    let mut assumptions = ProfileNotes::NONE;
    let mut identity_unique = true;
    let mut coincident_direction = false;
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
            let mut ring_coincident = false;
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
                        work.note(ProfileNotes::CROSSING_RUNS_SKIPPED);
                    } else {
                        work.note(ProfileNotes::ARRANGEMENT_SKIPPED);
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
                identity_matches = identity_matches
                    .checked_add(usize::from(has_curves))
                    .ok_or_else(|| CodecError::malformed("identity match count overflow"))?;
                ring_coincident |= ring.shared_fragments() != 0 && has_curves;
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
                        ring,
                        program,
                        entities,
                        tolerance,
                        work,
                        ctx,
                        counted_incidence::CircleSeams::Include,
                    )?;
                    let mut used_twin_pi = false;
                    if !holds && counted_coincident {
                        holds = counted_incidence::ring_holds(
                            ring,
                            program,
                            entities,
                            tolerance,
                            work,
                            ctx,
                            counted_incidence::CircleSeams::Omit,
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
                    assumptions |= ProfileNotes::COINCIDENT_CIRCLE_PIECE.when(used_twin_pi);
                }
                if found.is_some() {
                    return Ok(None);
                }
                found = Some((*index, *hole, *joined));
            }
            assumptions |= ProfileNotes::COINCIDENT.when(ring_coincident);
            if found.is_some() {
                identity_unique &= identity_matches == 1;
                coincident_direction |= ring_coincident && identity_matches != 1;
                assumptions |= ProfileNotes::CROSSING_RUNS.when(crossing);
                break;
            }
        }
        let (face, hole, joined) = geometric!(found);
        assumptions |= ProfileNotes::PIECE_PARTITION.when(joined);
        taken.push((face, hole));
    }
    let (regions, islands) = geometric!(regions_of_matches(faces, &taken));
    assumptions |= islands;
    Ok(Some(MemberRingRegions {
        unnamed_split_ignored: false,
        identity_unique,
        coincident_direction,
        regions,
        assumptions,
    }))
}

type CountedMemberRings = [Vec<(crate::design::sketches::SketchEntityUse, [u32; 2])>];

#[derive(Clone, Copy)]
struct MemberRings<'a> {
    uses: &'a [Vec<crate::design::sketches::SketchEntityUse>],
    counted: Option<&'a CountedMemberRings>,
    every_ring_counted: bool,
    later: &'a HashSet<cadmpeg_ir::design::ids::SketchEntityId>,
}

pub(super) struct MemberRingRegions {
    pub(super) unnamed_split_ignored: bool,
    pub(super) identity_unique: bool,
    coincident_direction: bool,
    pub(super) regions: Vec<crate::design::profiles::SketchProfileRegion>,
    pub(super) assumptions: ProfileNotes,
}

impl MemberRingRegions {
    pub(super) fn permits_named_assumption(&self, allow_assumptions: bool) -> bool {
        allow_assumptions || !self.unnamed_split_ignored
    }

    /// The assumptions that a selection reports. One ring with several walks
    /// keeps the coincident-direction assumption of every ring.
    pub(super) fn assumed(&self, allow_assumptions: bool) -> ProfileNotes {
        let by_identity = !allow_assumptions && self.identity_unique;
        self.assumptions
            .without(ProfileNotes::COINCIDENT.when(by_identity))
    }

    /// The assumptions that choose a region. A coincident edge on a ring with
    /// one walk chooses none.
    pub(super) fn deciding(&self, allow_assumptions: bool) -> ProfileNotes {
        let by_identity = !allow_assumptions && !self.coincident_direction;
        self.assumptions
            .without(ProfileNotes::COINCIDENT.when(by_identity))
    }
}

fn arrangement_family(
    entity: &crate::design::sketches::SketchEntity,
    arcs: EllipticalArcs,
) -> bool {
    matches!(
        &entity.geometry,
        SketchGeometry::Curve(PlanarCurve::Point(_) | PlanarCurve::Circle { .. })
            | SketchGeometry::Text(_)
    ) || arrangement_range(&entity.geometry, arcs).is_some()
}

/// The parameters between the ends of a curve that is an arrangement edge.
fn arrangement_range(geometry: &SketchGeometry, arcs: EllipticalArcs) -> Option<[f64; 2]> {
    sketch_geometry_parameter_range(geometry).or_else(|| {
        (arcs == EllipticalArcs::Edges)
            .then(|| elliptical_arcs::arc_range(geometry))
            .flatten()
    })
}

fn excluded_side(
    face: &SketchArrangementFace,
    bounds: Option<[Point2; 2]>,
    tolerance: f64,
) -> Option<bool> {
    let bounds = bounds?;
    if !boxes_overlap(bounds, face.bounds, tolerance) {
        return Some(false);
    }
    let [low, high] = widened(bounds, tolerance);
    let corners = [
        low,
        Point2::new(high.u, low.v),
        high,
        Point2::new(low.u, high.v),
    ];
    let sides = [
        (0_usize, 1_usize),
        (1_usize, 2_usize),
        (2_usize, 3_usize),
        (3_usize, 0_usize),
    ]
    .map(|(start_index, end_index)| {
        CertifiedPiece::Exact(PlanarSegment::Line {
            start: corners[start_index],
            end: corners[end_index],
        })
    });
    let held =
        |point: Point2| low.u < point.u && point.u < high.u && low.v < point.v && point.v < high.v;
    if !certified_pieces_separated(&face.pieces, &sides, tolerance)
        || face.pieces.iter().any(|piece| held(piece.start()))
    {
        return None;
    }
    let center = Point2::new(f64::midpoint(low.u, high.u), f64::midpoint(low.v, high.v));
    face.holds(center, tolerance)
}

fn excluded_islands(
    faces: &[SketchArrangementFace],
    sides: &[Option<bool>],
    closes: bool,
) -> Vec<ExcludedIsland> {
    if !closes || sides.iter().any(Option::is_none) {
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

fn widened([low, high]: [Point2; 2], margin: f64) -> [Point2; 2] {
    [
        Point2::new(low.u - margin, low.v - margin),
        Point2::new(high.u + margin, high.v + margin),
    ]
}

/// The largest coordinate of `points`, and at least 1.
fn magnitude(points: &[Point2]) -> f64 {
    points
        .iter()
        .flat_map(|point| [point.u.abs(), point.v.abs()])
        .fold(1.0, f64::max)
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum ArrangementMode {
    ProfileLoops,
    AllCurves,
    CrossingRuns,
}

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
    arranged_faces(sketch, entities, work, |arcs| {
        let nodes = geometric!(arrangement_intersection_nodes(
            sketch,
            entities,
            (true, arcs),
            tolerance,
            work
        ));
        sketch_arrangement_faces_with_nodes(
            sketch,
            entities,
            tolerance,
            work,
            ctx,
            nodes,
            (mode, arcs),
        )
    })
}

/// The faces that `build` gives with the elliptical arcs of the sketch as
/// edges. Where these have no defined arrangement, the arcs are outside it.
fn arranged_faces(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    work: &ProfileGeometryWork,
    build: impl Fn(EllipticalArcs) -> Result<Option<Vec<SketchArrangementFace>>, CodecError>,
) -> Result<Option<Vec<SketchArrangementFace>>, CodecError> {
    let faces = build(EllipticalArcs::Edges)?;
    if faces.is_some()
        || work.arrangement.exhausted()
        || !elliptical_arcs::holds_arc(sketch, entities, work)
    {
        return Ok(faces);
    }
    build(EllipticalArcs::Outside)
}

pub(super) struct ArrangementRegion {
    pub(super) region: crate::design::profiles::SketchProfileRegion,
    pub(super) polyline_side_assumed: bool,
    pub(super) island_absence_assumed: bool,
}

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
    arranged_faces(sketch, entities, work, |arcs| {
        sketch_arrangement_faces_with_nodes(
            sketch,
            entities,
            tolerance,
            work,
            ctx,
            PointGrid::new(tolerance),
            (ArrangementMode::ProfileLoops, arcs),
        )
    })
}

#[derive(Clone)]
pub(super) struct AtomicSketchRegion {
    pub(super) boundary: Vec<crate::design::profiles::SketchProfileBoundaryUse>,
    pub(super) polyline: Vec<Point2>,
    /// The outlines directly inside, each in hole direction. `None` when one
    /// is not read.
    pub(super) holes: Option<Vec<Vec<crate::design::profiles::SketchProfileBoundaryUse>>>,
    pub(super) island_absence_assumed: bool,
}

impl AtomicSketchRegion {
    pub(super) fn encloses_island(&self) -> bool {
        self.holes.as_ref().is_none_or(|holes| !holes.is_empty())
    }
}

pub(super) fn atomic_sketch_regions(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Arc<Vec<AtomicSketchRegion>>>, CodecError> {
    atomic_regions_with(
        sketch,
        entities,
        EllipticalArcs::Edges,
        tolerance,
        work,
        ctx,
    )
}

/// As [`atomic_sketch_regions`], where `arcs` states whether the elliptical
/// arcs of the sketch can bound a region.
pub(super) fn atomic_regions_with(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    arcs: EllipticalArcs,
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Arc<Vec<AtomicSketchRegion>>>, CodecError> {
    let arcs = arcs.within(sketch, entities, work);
    let mut key = arrangement_key(sketch, entities, tolerance);
    key.4 = arcs;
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
    let faces_with = |arcs: EllipticalArcs| {
        let nodes = geometric!(arrangement_intersection_nodes(
            sketch,
            entities,
            (false, arcs),
            tolerance,
            work
        ));
        sketch_arrangement_faces_with_nodes(
            sketch,
            entities,
            tolerance,
            work,
            ctx,
            nodes,
            (ArrangementMode::AllCurves, arcs),
        )
    };
    let build = || {
        let faces = geometric!(match arcs {
            EllipticalArcs::Edges => arranged_faces(sketch, entities, work, faces_with)?,
            EllipticalArcs::Outside => faces_with(arcs)?,
        });
        Ok(Some(
            faces
                .into_iter()
                .map(|face| AtomicSketchRegion {
                    boundary: face.ring.boundary,
                    polyline: face.polyline,
                    holes: face
                        .holes
                        .filter(|_| face.excluded_island != ExcludedIsland::Present)
                        .map(|holes| holes.into_iter().map(|hole| hole.boundary).collect()),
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

enum ArrangementCurveKind {
    Analytic(PlanarSegment),
    Nurbs {
        spans: PlanarSpans,
        range: Option<[f64; 2]>,
    },
}

impl ArrangementCurveKind {
    fn of(entity: &crate::design::sketches::SketchEntity) -> Option<Self> {
        match &entity.geometry {
            SketchGeometry::Curve(PlanarCurve::Nurbs(curve)) => {
                PlanarSpans::build(curve).map(|spans| Self::Nurbs { spans, range: None })
            }
            geometry => geometry.whole_segment().map(Self::Analytic),
        }
    }

    fn of_elliptical_arc(geometry: &SketchGeometry, range: [f64; 2]) -> Option<Self> {
        elliptical_arcs::spans(geometry.curve()?, range)
            .map(|spans| Self::Nurbs { spans, range: None })
    }

    fn of_edge(
        edge: &SketchArrangementEdge,
        entity: &crate::design::sketches::SketchEntity,
    ) -> Option<Self> {
        if let SketchGeometry::Curve(PlanarCurve::Nurbs(curve)) = &entity.geometry {
            return PlanarSpans::build(curve).map(|spans| Self::Nurbs {
                spans,
                range: Some(edge.boundary.parameter_range.endpoints()),
            });
        }
        if elliptical_arcs::arc_range(&entity.geometry).is_some() {
            let range = edge.boundary.parameter_range.endpoints();
            return Self::of_elliptical_arc(&entity.geometry, range);
        }
        analytic_segment_for_entity(edge, entity).map(Self::Analytic)
    }

    fn bounds(&self) -> Option<[Point2; 2]> {
        let bounds = match self {
            Self::Analytic(segment) => segment.bounds(),
            Self::Nurbs { spans, .. } => spans.bounds(),
        };
        bounds.iter().all(Point2::is_finite).then_some(bounds)
    }

    fn meet(&self, other: &Self, tolerance: f64, found: &mut Vec<Point2>) -> bool {
        let mut work = MAX_PAIR_EVALS;
        let points = match (self, other) {
            (Self::Analytic(left), Self::Analytic(right)) => {
                let points = analytic_segment_intersections(left, right).unwrap_or_default();
                if points == [None; 2] {
                    found.extend(segment_roundoff_touch_point(left, right, tolerance));
                } else {
                    found.extend(points.into_iter().flatten());
                }
                return true;
            }
            (Self::Nurbs { spans, range }, Self::Analytic(segment))
            | (Self::Analytic(segment), Self::Nurbs { spans, range }) => {
                PlanarSpans::of_segment(segment).and_then(|segment| {
                    spans.crossings(*range, &segment, None, tolerance, &mut work)
                })
            }
            (
                Self::Nurbs { spans, range },
                Self::Nurbs {
                    spans: other,
                    range: other_range,
                },
            ) => spans.crossings(*range, other, *other_range, tolerance, &mut work),
        };
        let all = points.is_some();
        found.extend(points.into_iter().flatten());
        all
    }
}

/// The index pairs of the curves whose boxes come within `tolerance`, in
/// ascending order. The search costs a unit for each curve and each pair.
fn near_pairs(
    bounds: &[Option<[Point2; 2]>],
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> Option<Vec<(usize, usize)>> {
    let pairs = sweep_candidate_pairs(bounds, tolerance, work.arrangement.remaining());
    if pairs.is_none() {
        work.arrangement.exhaust();
    }
    let paid = pairs.filter(|pairs| {
        bounds
            .len()
            .checked_add(pairs.len())
            .is_some_and(|cost| work.arrangement.charge_by(cost))
    });
    if paid.is_none() {
        work.note(ProfileNotes::ARRANGEMENT_SKIPPED);
    }
    paid
}

/// `None` for more than `limit` pairs.
fn sweep_candidate_pairs(
    bounds: &[Option<[Point2; 2]>],
    tolerance: f64,
    limit: usize,
) -> Option<Vec<(usize, usize)>> {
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
        if pairs.len() > limit {
            return None;
        }
        active.push(i);
    }
    if !unbounded.is_empty()
        && limit
            .checked_div(unbounded.len())
            .is_some_and(|cap| bounds.len() > cap)
    {
        return None;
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
    Some(pairs)
}

fn arrangement_intersection_nodes(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    (skip_collinear_lines, arcs): (bool, EllipticalArcs),
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> Option<PointGrid<Point2, 2>> {
    let curves = work
        .sketch_members(sketch, entities)
        .into_iter()
        .filter(|entity| !entity.construction)
        .filter_map(
            |entity| match elliptical_arcs::arc_range(&entity.geometry) {
                Some(_) if arcs == EllipticalArcs::Outside => None,
                Some(range) => ArrangementCurveKind::of_elliptical_arc(&entity.geometry, range),
                None => ArrangementCurveKind::of(entity),
            },
        )
        .collect::<Vec<_>>();
    let bounds: Vec<Option<[Point2; 2]>> =
        curves.iter().map(ArrangementCurveKind::bounds).collect();
    let pairs = near_pairs(&bounds, tolerance, work)?;
    let mut nodes = PointGrid::<_, 2>::new(tolerance);
    let mut met = Vec::new();
    for (index, other) in pairs {
        let left = &curves[index];
        let right = &curves[other];
        if let (ArrangementCurveKind::Analytic(left), ArrangementCurveKind::Analytic(right)) =
            (left, right)
        {
            if skip_collinear_lines && collinear_line_segments(left, right, tolerance).is_some() {
                continue;
            }
        }
        if !left.meet(right, tolerance, &mut met) {
            return None;
        }
        for point in met.drain(..) {
            nodes.weld(point);
        }
    }
    Some(nodes)
}

pub(super) struct UnnamedBoundaryCurves {
    pub(super) later: HashSet<cadmpeg_ir::design::ids::SketchEntityId>,
    pub(super) ignored: HashSet<cadmpeg_ir::design::ids::SketchEntityId>,
    pub(super) mirror_axis: Option<MirrorAxis>,
}

#[derive(Clone, Copy)]
pub(super) struct MirrorAxis {
    pub(super) origin: Point2,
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

    fn side(&self, polyline: &[Point2]) -> Option<bool> {
        let left = LinearForm::left_of(self.origin, [self.direction.u, self.direction.v]);
        Side::of(left.hull(polyline.iter().copied())?, self.tolerance).positive()
    }
}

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
    // The faces of each later curve that a curve of any ring also bounds.
    let mut across = FastMap::<_, Vec<usize>>::default();
    for (index, boundary) in boundaries.iter().enumerate() {
        if rings.iter().flatten().any(|named| boundary.contains(named)) {
            for entity in boundary.iter().filter(|entity| later.contains(**entity)) {
                across.entry(*entity).or_default().push(index);
            }
        }
    }
    let mut selected = Vec::new();
    let mut island_absence_assumed = false;
    for (named, index) in rings.iter().zip(chosen) {
        let face = &faces[index];
        if face.encloses_island() || selected.contains(&index) {
            return Ok(None);
        }
        island_absence_assumed |= face.island_absence_assumed;
        let mut group = vec![index];
        let mut at = 0_usize;
        while at < group.len() {
            let member = group[at];
            at = at
                .checked_add(1_usize)
                .ok_or_else(|| CodecError::malformed("component cursor overflow"))?;
            for use_ in &faces[member].boundary {
                for &other in across.get(&use_.entity).into_iter().flatten() {
                    if group.contains(&other) {
                        continue;
                    }
                    let boundary = &boundaries[other];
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
                        && !faces[other].encloses_island();
                    if !joins {
                        return Ok(None);
                    }
                    island_absence_assumed |= faces[other].island_absence_assumed;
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
        work.note(ProfileNotes::REVOLVE_AXIS_SIDE);
    }
    if island_absence_assumed {
        work.note(ProfileNotes::ISLAND_ABSENCE);
    }
    Ok(Some(regions))
}

// resource-cap: MAX_CROSSING_LOOP_CANDIDATES = 4
const MAX_CROSSING_LOOP_CANDIDATES: usize = 16;

pub(super) struct CrossingLoopRegions {
    pub(super) regions: Vec<crate::design::profiles::SketchProfileRegion>,
    pub(super) island_absence_assumed: bool,
}

fn crossing_loop_mask_limit(candidate_count: usize) -> Option<usize> {
    u32::try_from(candidate_count)
        .ok()
        .and_then(|shift| 1_usize.checked_shl(shift))
}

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
    let mut wanted = FastMap::<&cadmpeg_ir::design::ids::SketchEntityId, usize>::default();
    for curve in program {
        let carrier = entities.iter().find(|entity| {
            entity.sketch == sketch.id && entity.id() == curve && !entity.construction
        });
        if carrier.is_none_or(|entity| {
            !(matches!(
                &entity.geometry,
                SketchGeometry::Curve(PlanarCurve::Line { .. } | PlanarCurve::Arc { .. })
            ) && sketch_geometry_parameter_range(&entity.geometry).is_some())
        }) {
            return Ok(None);
        }
        let count = wanted.entry(curve).or_insert(0_usize);
        *count = count
            .checked_add(1_usize)
            .ok_or_else(|| CodecError::malformed("crossing loop curve count overflow"))?;
    }
    let regions = geometric!(atomic_sketch_regions(
        sketch, entities, tolerance, work, ctx
    )?);
    let mut candidates = Vec::new();
    let mut candidate_regions = Vec::new();
    for region in regions.iter() {
        let mut curves = Vec::<&cadmpeg_ir::design::ids::SketchEntityId>::new();
        for use_ in &region.boundary {
            if curves.last().copied() != Some(&use_.entity) {
                curves.push(&use_.entity);
            }
        }
        if curves.len() > 1 && curves.first() == curves.last() {
            curves.pop();
        }
        if !region.encloses_island() && curves.iter().all(|curve| wanted.contains_key(curve)) {
            candidates.push(curves);
            candidate_regions.push(region);
        }
    }
    if candidates.len() > MAX_CROSSING_LOOP_CANDIDATES {
        work.note(ProfileNotes::CROSSING_LOOP_SKIPPED);
        return Ok(None);
    }
    if candidates.len() < 2 {
        return Ok(None);
    }
    let runs = candidates
        .iter()
        .map(Vec::len)
        .try_fold(wanted.len(), usize::checked_add);
    let Some(mask_limit) = crossing_loop_mask_limit(candidates.len()) else {
        work.note(ProfileNotes::ARRANGEMENT_SKIPPED);
        return Ok(None);
    };
    let charged = runs
        .and_then(|runs| mask_limit.checked_mul(runs))
        .is_some_and(|count| work.arrangement.charge_by(count));
    if !charged {
        work.note(ProfileNotes::ARRANGEMENT_SKIPPED);
        return Ok(None);
    }
    let mut chosen = None;
    for mask in 1_usize..mask_limit {
        let mut counts = FastMap::<&cadmpeg_ir::design::ids::SketchEntityId, usize>::default();
        for (index, curves) in candidates.iter().enumerate() {
            let Some(flag) = u32::try_from(index)
                .ok()
                .and_then(|shift| 1_usize.checked_shl(shift))
            else {
                work.note(ProfileNotes::ARRANGEMENT_SKIPPED);
                return Ok(None);
            };
            if mask & flag != 0 {
                for curve in curves {
                    let count = counts.entry(*curve).or_insert(0_usize);
                    *count = count.checked_add(1_usize).ok_or_else(|| {
                        CodecError::malformed("crossing loop candidate count overflow")
                    })?;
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
    let mut selected = Vec::new();
    let mut island_absence_assumed = false;
    for (index, region) in candidate_regions.iter().enumerate() {
        let Some(flag) = u32::try_from(index)
            .ok()
            .and_then(|shift| 1_usize.checked_shl(shift))
        else {
            work.note(ProfileNotes::ARRANGEMENT_SKIPPED);
            return Ok(None);
        };
        if mask & flag != 0 {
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
    mut nodes: PointGrid<Point2, 2>,
    (mode, arcs): (ArrangementMode, EllipticalArcs),
) -> Result<Option<Vec<SketchArrangementFace>>, CodecError> {
    use crate::design::profiles::SketchProfileBoundaryUse;

    let intersection_count = nodes.points().len();
    let mut endpoint_nodes = Vec::new();
    let mut pending = Vec::<(SketchProfileBoundaryUse, usize)>::new();
    let mut circles = Vec::new();
    let mut closed_nurbs = Vec::new();
    let mut candidate_uses = Vec::new();
    let mut entity_map: FastMap<
        &cadmpeg_ir::design::ids::SketchEntityId,
        &crate::design::sketches::SketchEntity,
    > = FastMap::default();
    for entity in work.sketch_members(sketch, entities) {
        entity_map.entry(entity.id()).or_insert(entity);
    }
    let loops = sketch
        .profiles
        .iter()
        .filter(|profile| {
            profile.iter().all(|use_| {
                entity_map
                    .get(&use_.entity)
                    .is_none_or(|entity| arrangement_family(entity, arcs))
            })
        })
        .collect::<Vec<_>>();
    let every_curve = !matches!(mode, ArrangementMode::ProfileLoops) || loops.is_empty();
    if every_curve {
        for entity in work
            .sketch_members(sketch, entities)
            .into_iter()
            .filter(|entity| !entity.construction)
            .filter(|entity| {
                matches!(
                    &entity.geometry,
                    SketchGeometry::Curve(PlanarCurve::Circle { .. })
                ) || arrangement_range(&entity.geometry, arcs).is_some()
            })
        {
            let entity = entity.id().clone();
            candidate_uses.push(SketchEntityUse {
                entity,
                reversed: false,
            });
        }
    } else {
        candidate_uses.extend(loops.into_iter().flatten().cloned());
    }
    for use_ in candidate_uses {
        let index = geometric!(work.entity_position(entities, &use_.entity));
        let entity = &entities[index];
        entity_map.entry(entity.id()).or_insert(entity);
        if let SketchGeometry::Curve(PlanarCurve::Circle { center, radius }) = entity.geometry {
            circles.push((use_, index, center.get(), radius));
            continue;
        }
        let range = geometric!(arrangement_range(&entity.geometry, arcs));
        let [start, end] = [
            geometric!(sketch_geometry_point(&entity.geometry, range[0], ctx)?),
            geometric!(sketch_geometry_point(&entity.geometry, range[1], ctx)?),
        ];
        for point in [start, end] {
            let held = nodes.nearby(point).find(|(_, distance)| *distance == 0.0);
            endpoint_nodes.push(held.map_or_else(|| nodes.push(point), |(node, _)| node));
        }
        if point_distance(start, end) <= tolerance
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
                    cadmpeg_ir::scalar::DirectedParameterRange::new(range).ok()
                ),
                reversed: use_.reversed,
            },
            index,
        ));
    }
    let mut synthetic_nodes = Vec::new();
    for (use_, curve, center, radius) in circles {
        if radius.get() <= tolerance {
            return Ok(None);
        }
        let mut angles = circle_angles(nodes.points(), center, radius, tolerance);
        if angles.len() < 2 {
            let additional = if angles.is_empty() {
                [Some(0.0), Some(std::f64::consts::PI)]
            } else {
                [Some(angles[0] + std::f64::consts::PI), None]
            };
            for angle in additional.into_iter().flatten() {
                let count = nodes.points().len();
                let index = nodes.weld(on_circle(center, radius.get(), angle));
                if nodes.points().len() > count {
                    synthetic_nodes.push(index);
                }
            }
            angles = circle_angles(nodes.points(), center, radius, tolerance);
        }
        if angles.len() < 2 {
            return Ok(None);
        }
        for index in 0..angles.len() {
            let start = angles[index];
            let next = index
                .checked_add(1_usize)
                .ok_or_else(|| CodecError::malformed("circle split angle index overflow"))?;
            let next_wrapped = next
                .checked_rem(angles.len())
                .ok_or_else(|| CodecError::malformed("circle split angle wrap failed"))?;
            let mut end = angles[next_wrapped];
            if next == angles.len() {
                end += std::f64::consts::TAU;
            }
            let range = [start, end];
            let id = use_.entity.clone();
            pending.push((
                SketchProfileBoundaryUse {
                    entity: id,
                    parameter_range: geometric!(cadmpeg_ir::scalar::DirectedParameterRange::new(
                        range
                    )
                    .ok()),
                    reversed: use_.reversed,
                },
                curve,
            ));
        }
    }
    for (index, range) in closed_nurbs {
        let entity = &entities[index];
        let parameters = split_parameters(&entity.geometry, range, nodes.points(), tolerance);
        if parameters.is_some_and(|parameters| parameters.len() >= 3) {
            continue;
        }
        let mut added = false;
        for fraction in [0.5, 0.25, 0.75] {
            let ordinary = range[0] + (range[1] - range[0]) * fraction;
            let parameter = if ordinary.is_finite() {
                ordinary
            } else {
                geometric!(cadmpeg_ir::scalar::interpolate(
                    range[0], range[1], fraction
                ))
                .get()
            };
            let point = geometric!(sketch_geometry_point(&entity.geometry, parameter, ctx)?);
            let count = nodes.points().len();
            let node = nodes.weld(point);
            if nodes.points().len() > count {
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
        let Some(parameters) = split_parameters(
            &entity.geometry,
            boundary.parameter_range.endpoints(),
            nodes.points(),
            tolerance,
        ) else {
            return Ok(None);
        };
        for parameters in parameters.windows(2) {
            let range = [parameters[0], parameters[1]];
            let id = boundary.entity.clone();
            let parameter_range =
                geometric!(cadmpeg_ir::scalar::DirectedParameterRange::new(range).ok());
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
    let mut ends = Vec::with_capacity(split_pending.len());
    for (_, polyline, _) in &split_pending {
        ends.push([
            nodes.weld(*geometric!(polyline.first())),
            nodes.weld(*geometric!(polyline.last())),
        ]);
    }
    let joints = nodes.joints();
    let joined = |nodes: Vec<usize>| {
        nodes
            .into_iter()
            .map(|node| joints[node])
            .collect::<FastSet<_>>()
    };
    let endpoint_nodes = joined(endpoint_nodes);
    let synthetic_nodes = joined(synthetic_nodes);
    let mut edges = Vec::<SketchArrangementEdge>::new();
    let mut between = FastMap::<[usize; 2], Vec<usize>>::default();
    for ((boundary, polyline, entity), ends) in split_pending.into_iter().zip(ends) {
        let nodes = ends.map(|node| joints[node]);
        let [start, end] = nodes;
        if start == end {
            let first = polyline[0];
            let last_index = polyline
                .len()
                .checked_sub(1_usize)
                .ok_or_else(|| CodecError::malformed("empty arrangement edge polyline"))?;
            let across = point_distance(first, polyline[last_index]);
            let reach = across.max(2.0 * tolerance);
            if polyline
                .iter()
                .all(|point| point_distance(first, *point) <= reach)
            {
                continue;
            }
            return Ok(None);
        }
        let beside = between.entry([start.min(end), start.max(end)]).or_default();
        let range = boundary.parameter_range.endpoints();
        let twin = beside.iter().copied().find(|other| {
            let other: &SketchArrangementEdge = &edges[*other];
            runs_coincide(
                (
                    &entities[other.entity].geometry,
                    other.boundary.parameter_range.endpoints(),
                ),
                (&entities[entity].geometry, range),
                tolerance,
            )
        });
        if let Some(twin) = twin {
            let twin = &mut edges[twin];
            if twin.boundary.entity == boundary.entity
                || twin
                    .coincident
                    .iter()
                    .any(|use_| use_.entity == boundary.entity)
            {
                return Ok(None);
            }
            twin.coincident
                .push(crate::design::sketches::SketchEntityUse {
                    reversed: boundary.reversed != (twin.nodes != nodes),
                    entity: boundary.entity,
                });
            continue;
        }
        beside.push(edges.len());
        edges.push(SketchArrangementEdge {
            nodes,
            boundary,
            entity,
            polyline,
            coincident: Vec::new(),
        });
    }
    let crossing_nodes = if matches!(mode, ArrangementMode::CrossingRuns) {
        interior_crossing_nodes(&edges, intersection_count, &endpoint_nodes, entities)
    } else {
        FastSet::default()
    };
    let nodes = nodes.points();
    arrangement_retain_cycle_edges(&mut edges, nodes.len(), &work.arrangement, ctx)?;
    let mut crossing_joins = FastSet::default();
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
        work.note(ProfileNotes::ARRANGEMENT_SKIPPED);
        return Ok(None);
    }
    if edges.len() < 2 {
        return Ok(None);
    }
    let mut edge_pieces = Vec::new();
    for edge in &edges {
        edge_pieces.push(geometric!(arrangement_edge_pieces(
            edge, entities, tolerance, work
        )));
    }
    let edge_boxes = geometric!(edge_pieces
        .iter()
        .map(|pieces| merged_bounds(pieces.iter().map(CertifiedPiece::bounds)))
        .collect::<Option<Vec<_>>>());
    let mut edge_pairs = geometric!(near_pairs(
        &edge_boxes.iter().copied().map(Some).collect::<Vec<_>>(),
        0.0,
        work,
    ));
    let mut incident_by_node = FastMap::<usize, Vec<usize>>::default();
    for (edge_index, edge) in edges.iter().enumerate() {
        for node in edge.nodes {
            incident_by_node.entry(node).or_default().push(edge_index);
        }
    }
    for members in incident_by_node.values() {
        for (i, &left) in members.iter().enumerate() {
            let Some(rest) = i
                .checked_add(1_usize)
                .and_then(|start| members.get(start..))
            else {
                continue;
            };
            for &right in rest {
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
        let mut shared_nodes = [0_usize; 2];
        let mut shared_count = 0_usize;
        for node in left.nodes {
            if right.nodes.contains(&node) {
                shared_nodes[shared_count] = node;
                shared_count = shared_count
                    .checked_add(1_usize)
                    .ok_or_else(|| CodecError::malformed("shared node count overflow"))?;
            }
        }
        if shared_count != 0 {
            if !arrangement_edges_meet_only_at_nodes(
                left,
                right,
                &entity_map,
                nodes,
                &shared_nodes[..shared_count],
                tolerance,
            ) {
                return Ok(None);
            }
            continue;
        }
        if !boxes_overlap(edge_boxes[left_index], edge_boxes[right_index], 0.0) {
            continue;
        }
        if !arrangement_edges_meet_only_at_nodes(left, right, &entity_map, nodes, &[], tolerance)
            && !certified_pieces_separated(
                &edge_pieces[left_index],
                &edge_pieces[right_index],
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
    for (node, (uses, departures)) in outgoing.iter_mut().zip(departures.iter()).enumerate() {
        let mut order = (0..uses.len()).collect::<Vec<_>>();
        if !order_departures(&mut order, departures, tolerance) {
            return Ok(None);
        }
        let sorted = order.iter().map(|index| uses[*index]).collect::<Vec<_>>();
        *uses = sorted;
        order_around_slivers(uses, node, &edges, entities, nodes, tolerance);
    }
    let mut parents = ctx.alloc_filled(nodes.len(), 0_usize, "f3d arrangement components")?;
    for (node, parent) in parents.iter_mut().enumerate() {
        *parent = node;
    }
    for edge in &edges {
        cadmpeg_ir::disjoint_set::union_to_least(&mut parents, edge.nodes[0], edge.nodes[1]);
    }
    // A component is named by its least node; a node without an edge has none.
    let mut component = cadmpeg_ir::disjoint_set::roots(parents);
    let mut component_roots = Vec::new();
    for (node, owner) in component.iter_mut().enumerate() {
        if outgoing[node].is_empty() {
            *owner = usize::MAX;
        } else if *owner == node {
            component_roots.push(node);
        }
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
            let mut walked = Vec::new();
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
                walked.push(edge_boxes[index]);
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
                    let take_count =
                        edge.polyline.len().checked_sub(1_usize).ok_or_else(|| {
                            CodecError::malformed("empty arrangement edge polyline")
                        })?;
                    for point in edge.polyline.iter().rev().take(take_count) {
                        polyline.push(*point);
                    }
                    pieces.extend(
                        edge_pieces[index]
                            .iter()
                            .rev()
                            .map(CertifiedPiece::reversed),
                    );
                } else {
                    let take_count =
                        edge.polyline.len().checked_sub(1_usize).ok_or_else(|| {
                            CodecError::malformed("empty arrangement edge polyline")
                        })?;
                    for point in edge.polyline.iter().take(take_count) {
                        polyline.push(*point);
                    }
                    pieces.extend(edge_pieces[index].iter().copied());
                }
                let destination = edge.nodes[usize::from(!reverse)];
                let uses = &outgoing[destination];
                let twin = geometric!(uses.iter().position(|(candidate, candidate_reverse, _)| {
                    *candidate == index && *candidate_reverse != reverse
                }));
                let next_index = twin
                    .checked_add(uses.len())
                    .and_then(|sum| sum.checked_sub(1_usize))
                    .and_then(|diff| diff.checked_rem(uses.len()))
                    .ok_or_else(|| CodecError::malformed("arrangement half-edge wrap overflow"))?;
                let next = uses[next_index];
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
                    bounds: geometric!(merged_bounds(walked)),
                });
                face_components.push(own);
            } else if area < -(tolerance * tolerance) {
                outer_walks.push((own, ring));
            }
        }
    }
    let mut component_nodes = FastMap::<usize, Vec<Point2>>::default();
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
    let mut outside = Vec::new();
    let mut in_loops = FastSet::default();
    for profile in &sketch.profiles {
        let curves = profile
            .iter()
            .map(|use_| entity_map.get(&use_.entity).copied())
            .collect::<Vec<_>>();
        if curves
            .iter()
            .flatten()
            .all(|curve| arrangement_family(curve, arcs))
        {
            continue;
        }
        in_loops.extend(profile.iter().map(|use_| &use_.entity));
        let boxes = curves
            .into_iter()
            .map(|curve| curve?.geometry.bounds())
            .collect::<Option<Vec<_>>>();
        outside.push((boxes.and_then(merged_bounds), true));
    }
    if every_curve {
        outside.extend(
            work.sketch_members(sketch, entities)
                .into_iter()
                .filter(|entity| {
                    !entity.construction
                        && !arrangement_family(entity, arcs)
                        && !in_loops.contains(entity.id())
                })
                .map(|entity| {
                    (
                        entity.geometry.bounds(),
                        entity.geometry.curve().is_some_and(PlanarCurve::closes),
                    )
                }),
        );
    }
    if !outside.is_empty() {
        let mut relations = faces
            .iter()
            .map(|_| ExcludedIsland::Absent)
            .collect::<Vec<_>>();
        for (bounds, closes) in &outside {
            let sides = faces
                .iter()
                .map(|face| excluded_side(face, *bounds, tolerance))
                .collect::<Vec<_>>();
            let islands = excluded_islands(&faces, &sides, *closes);
            for (relation, island) in relations.iter_mut().zip(islands) {
                *relation = (*relation).max(island);
            }
        }
        for (face, relation) in faces.iter_mut().zip(relations) {
            face.excluded_island = relation;
        }
    }
    Ok((!faces.is_empty()).then_some(faces))
}

#[derive(Clone, Copy)]
struct Departure {
    angle: f64,
    /// Where the edge ends.
    end: Point2,
    /// `None` where the angle is that of a chord.
    bend: Option<Bend>,
}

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
    let end = if reverse {
        *polyline.first()?
    } else {
        *polyline.last()?
    };
    let chord = (to.u - from.u, to.v - from.v);
    let chord_departure = Departure {
        angle: chord.1.atan2(chord.0),
        end,
        bend: None,
    };
    let entity = entities.get(edge.entity)?;
    match &entity.geometry {
        SketchGeometry::Curve(PlanarCurve::Line { .. }) => Some(Departure {
            angle: chord_departure.angle,
            end,
            bend: Some(Bend::Curvature(0.0)),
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
                end,
                bend: Some(Bend::Curvature(if turns_left {
                    curvature
                } else {
                    -curvature
                })),
            })
        }
        SketchGeometry::Curve(PlanarCurve::Nurbs(curve)) => {
            let ascending = reverse == edge.boundary.reversed;
            let range = edge.boundary.parameter_range.endpoints();
            let departure =
                PlanarSpans::build(curve).and_then(|spans| spans.departure(range, ascending));
            Some(
                departure.map_or(chord_departure, |(angle, bend)| Departure {
                    angle,
                    end,
                    bend: Some(bend),
                }),
            )
        }
        SketchGeometry::Curve(PlanarCurve::Ellipse { major, radii, .. }) => {
            let forward = reverse == edge.boundary.reversed;
            let [first, last] = edge.boundary.parameter_range.endpoints();
            let at = if forward { first } else { last };
            let (angle, bend) =
                elliptical_arcs::departure(major.get(), *radii, at, (last >= first) == forward);
            Some(Departure {
                angle,
                end,
                bend: Some(bend),
            })
        }
        _ => Some(chord_departure),
    }
}

/// Order `order`, indices into `departures`, counterclockwise around their
/// node, and return whether that order is certain. A departure's key is its
/// angle, plus half the turn of an exact curvature over `tolerance`, where it
/// leaves the node's ball. The cyclic order starts after the widest gap between
/// keys, so no group straddles the start. Neighbours whose keys or tangent
/// angles are equal form a group, as do neighbours that [`bends_back`] names,
/// and groups order by increasing signed curvature. Two departures need no
/// order. The order is not certain when a departure along a polyline chord
/// meets more than one other edge, when two departures of a group cannot be
/// told apart, or when curvature exchanges two departures of a group that are
/// not neighbours by this rule. Those order by their indices.
fn order_departures(order: &mut [usize], departures: &[Departure], tolerance: f64) -> bool {
    let key = |index: usize| {
        let departure = departures[index];
        match departure.bend {
            Some(Bend::Curvature(curvature)) => departure.angle + curvature * tolerance / 2.0,
            Some(Bend::Side(_)) | None => departure.angle,
        }
    };
    order.sort_by(|left, right| key(*left).total_cmp(&key(*right)));
    let count = order.len();
    if count <= 2 {
        return true;
    }
    let mut certain = !order.iter().any(|index| departures[*index].bend.is_none());
    let gap = |position: usize| -> Option<f64> {
        let next = position.checked_add(1_usize)?.checked_rem(count)?;
        let mut gap = key(order[next]) - key(order[position]);
        if next == 0 {
            gap += std::f64::consts::TAU;
        }
        Some(gap)
    };
    let mut widest = 0_usize;
    let Some(mut widest_gap) = gap(0_usize) else {
        return false;
    };
    for position in 1..count {
        let Some(candidate) = gap(position) else {
            return false;
        };
        if candidate.total_cmp(&widest_gap).is_gt() {
            widest_gap = candidate;
            widest = position;
        }
    }
    let Some(rotate) = widest
        .checked_add(1_usize)
        .and_then(|next| next.checked_rem(count))
    else {
        return false;
    };
    order.rotate_left(rotate);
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
    let members = order
        .iter()
        .copied()
        .zip(keys)
        .collect::<Vec<(usize, (f64, f64))>>();
    let one_group = |left: (usize, (f64, f64)), right: (usize, (f64, f64))| {
        let turn = right.1 .1 - left.1 .1;
        tied(left.1, right.1)
            || bends_back(departures[left.0], departures[right.0], turn, tolerance)
    };
    let mut start = 0_usize;
    while start < count {
        let Some(mut end) = start.checked_add(1_usize) else {
            return false;
        };
        while end < count {
            let Some(prev) = end.checked_sub(1_usize) else {
                return false;
            };
            if !one_group(members[prev], members[end]) {
                break;
            }
            let Some(next_end) = end.checked_add(1_usize) else {
                return false;
            };
            end = next_end;
        }
        if end.checked_sub(start).is_some_and(|len| len > 1) {
            let group = &members[start..end];
            certain &= order_by_curvature(&mut order[start..end], departures);
            certain &= group.iter().enumerate().all(|(position, left)| {
                position
                    .checked_add(1_usize)
                    .and_then(|from| group.get(from..))
                    .is_some_and(|rest| {
                        rest.iter().all(|right| {
                            let place =
                                |member: usize| order.iter().position(|index| *index == member);
                            place(left.0) < place(right.0) || one_group(*left, *right)
                        })
                    })
            });
        }
        start = end;
    }
    certain
}

/// Order the neighbours among `uses`, the edges that leave `node` in
/// counterclockwise order, that end at one other node and run within `tolerance`
/// of each other. An end of such an edge can be as far off the node as the edges
/// are apart, so the directions there do not show which edge lies on the left.
/// The middles of the edges show it, and give one order at both nodes.
fn order_around_slivers(
    uses: &mut [(usize, bool, f64)],
    node: usize,
    edges: &[SketchArrangementEdge],
    entities: &[crate::design::sketches::SketchEntity],
    nodes: &[Point2],
    tolerance: f64,
) {
    let count = uses.len();
    if count <= 2 {
        return;
    }
    let middle = |edge: &SketchArrangementEdge| {
        let range = edge.boundary.parameter_range.endpoints();
        Some(curve_part(&entities.get(edge.entity)?.geometry, range)?.middle())
    };
    // Whether the first edge lies on the left of the second one, seen from the
    // node. `None` for edges that enclose no sliver.
    let is_left = |first: &(usize, bool, f64), second: &(usize, bool, f64)| {
        let [first, second] = [&edges[first.0], &edges[second.0]];
        let far = |edge: &SketchArrangementEdge| edge.nodes[usize::from(edge.nodes[0] == node)];
        if far(first) != far(second) {
            return None;
        }
        let [first_middle, second_middle] = [middle(first)?, middle(second)?];
        if point_distance(first_middle, second_middle) > tolerance {
            return None;
        }
        let [from, to] = [nodes[node], nodes[far(first)]];
        let along = (to.u - from.u, to.v - from.v);
        let beside = (
            first_middle.u - second_middle.u,
            first_middle.v - second_middle.v,
        );
        Some(along.0 * beside.1 - along.1 * beside.0 > 0.0)
    };
    let start = uses
        .last()
        .into_iter()
        .chain(uses.iter())
        .zip(uses.iter())
        .position(|(before, use_)| is_left(before, use_).is_none());
    uses.rotate_left(start.unwrap_or(0));
    for _ in 1..count {
        let mut is_ordered = true;
        for at in 1..count {
            let Some(before) = at.checked_sub(1_usize) else {
                continue;
            };
            if is_left(&uses[before], &uses[at]) == Some(true) {
                uses.swap(before, at);
                is_ordered = false;
            }
        }
        if is_ordered {
            return;
        }
    }
}

/// Whether `right`, which departs `turn` counterclockwise of `left`, comes back
/// across it before the two are `tolerance` apart. Two edges with one end
/// enclose a face there and keep the order of their tangents.
fn bends_back(left: Departure, right: Departure, turn: f64, tolerance: f64) -> bool {
    let (Some(Bend::Curvature(left_curvature)), Some(Bend::Curvature(right_curvature))) =
        (left.bend, right.bend)
    else {
        return false;
    };
    turn > 0.0
        && turn * turn <= 2.0 * (left_curvature - right_curvature) * tolerance
        && point_distance(left.end, right.end) > tolerance
}

fn order_by_curvature(group: &mut [usize], departures: &[Departure]) -> bool {
    let exact = group
        .iter()
        .all(|index| matches!(departures[*index].bend, Some(Bend::Curvature(_))));
    let key = |index: usize| match departures[index].bend? {
        Bend::Curvature(curvature) if exact => Some(curvature),
        bend => Some(bend.side()),
    };
    let keyed = group
        .iter()
        .map(|index| Some((key(*index)?, *index)))
        .collect::<Option<Vec<_>>>();
    let Some(mut keyed) = keyed else {
        return false;
    };
    keyed.sort_by(|left, right| left.0.total_cmp(&right.0).then(left.1.cmp(&right.1)));
    for (slot, (_, index)) in group.iter_mut().zip(&keyed) {
        *slot = *index;
    }
    let least = if exact {
        ARRANGEMENT_CURVATURE_TOLERANCE
    } else {
        0.0
    };
    keyed.windows(2).all(|pair| pair[1].0 - pair[0].0 > least)
}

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
        PlanarSegment::Arc {
            radius: left_radius,
            start_angle: left_start,
            end_angle: left_end,
            ..
        },
        PlanarSegment::Arc {
            start_angle: right_start,
            end_angle: right_end,
            ..
        },
    ) = (&left_segment, &right_segment)
    {
        if on_same_circle(&left_segment, &right_segment, tolerance) {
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
                .any(|node| point_distance(*intersection, nodes[*node]) <= 2.0 * tolerance)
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
    let has_spans = |entity: &crate::design::sketches::SketchEntity| {
        matches!(
            entity.geometry,
            SketchGeometry::Curve(PlanarCurve::Nurbs(_))
        ) || elliptical_arcs::arc_range(&entity.geometry).is_some()
    };
    if !has_spans(left_entity) && !has_spans(right_entity) {
        return None;
    }
    if left.boundary.entity == right.boundary.entity {
        let lr = left.boundary.parameter_range.endpoints();
        let rr = right.boundary.parameter_range.endpoints();
        if lr[0].max(lr[1]) <= rr[0].min(rr[1]) || rr[0].max(rr[1]) <= lr[0].min(lr[1]) {
            return Some(true);
        }
    }
    let (Some(left), Some(right)) = (
        ArrangementCurveKind::of_edge(left, left_entity),
        ArrangementCurveKind::of_edge(right, right_entity),
    ) else {
        return Some(false);
    };
    let mut hits = Vec::new();
    if !left.meet(&right, tolerance, &mut hits) {
        return Some(false);
    }
    Some(hits.iter().all(|intersection| {
        shared_nodes
            .iter()
            .any(|node| point_distance(*intersection, nodes[*node]) <= 2.0 * tolerance)
    }))
}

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
        0_usize
    } else {
        let Some(last) = curve.pole_rows().count().checked_sub(1_usize) else {
            return false;
        };
        last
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
    if !point_in_box(shared, joined_bounds([start; 2], [end; 2]), tolerance) {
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
        0_usize
    } else {
        let Some(last) = control_points.len().checked_sub(1_usize) else {
            return false;
        };
        last
    };
    let threshold = tolerance * line_length;
    if side(control_points[endpoint]).abs() > threshold {
        return false;
    }
    let rest = control_points
        .iter()
        .enumerate()
        .filter(|(index, _)| *index != endpoint)
        .map(|(_, point)| *point);
    let Some([rest_low, rest_high]) = points_bounds(rest) else {
        return false;
    };
    let line_near = point_distance(start, shared).min(point_distance(end, shared));
    let other_end = if point_distance(start, shared) >= point_distance(end, shared) {
        start
    } else {
        end
    };
    if line_near <= tolerance
        && ((other_end.u > shared.u + tolerance && rest_high.u < shared.u - tolerance)
            || (other_end.u < shared.u - tolerance && rest_low.u > shared.u + tolerance)
            || (other_end.v > shared.v + tolerance && rest_high.v < shared.v - tolerance)
            || (other_end.v < shared.v - tolerance && rest_low.v > shared.v + tolerance))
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

pub(super) fn collinear_line_segments(
    left: &PlanarSegment,
    right: &PlanarSegment,
    tolerance: f64,
) -> Option<f64> {
    let (PlanarSegment::Line { start: a, end: b }, PlanarSegment::Line { start: c, end: d }) =
        (left, right)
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

pub(crate) const FULL_CIRCLE_SPAN_TOLERANCE: f64 = 1.0e-9;

/// ULP multiplier for IEEE-754 rounding tolerance in segment touch recovery.
const ROUNDOFF_TOUCH_ULP_FACTOR: f64 = 128.0;

/// Return a single touch point when two analytic segments miss exact
/// intersection only by IEEE-754 rounding noise (capped at `tolerance`):
/// either a line–arc/circle tangency with a slightly negative discriminant, or
/// a non-collinear line–line endpoint landing just off the other segment.
pub(super) fn segment_roundoff_touch_point(
    left: &PlanarSegment,
    right: &PlanarSegment,
    tolerance: f64,
) -> Option<Point2> {
    if !tolerance.is_finite() || tolerance <= 0.0 {
        return None;
    }
    match (left, right) {
        (PlanarSegment::Line { start, end }, arc @ PlanarSegment::Arc { .. })
        | (arc @ PlanarSegment::Arc { .. }, PlanarSegment::Line { start, end }) => {
            let PlanarSegment::Arc {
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
        (PlanarSegment::Line { start: a, end: b }, PlanarSegment::Line { start: c, end: d }) => {
            if collinear_line_segments(left, right, tolerance).is_some() {
                return None;
            }
            let scale = [a.u, a.v, b.u, b.v, c.u, c.v, d.u, d.v]
                .into_iter()
                .map(f64::abs)
                .fold(1.0_f64, f64::max);
            let eps = (ROUNDOFF_TOUCH_ULP_FACTOR * f64::EPSILON * scale).min(tolerance);
            for (pt, s0, s1) in [(*a, *c, *d), (*b, *c, *d), (*c, *a, *b), (*d, *a, *b)] {
                if point_chord_distance(pt, (s0, s1)) <= eps {
                    return Some(pt);
                }
            }
            None
        }
        _ => None,
    }
}

pub(super) fn analytic_segment_intersections(
    left: &PlanarSegment,
    right: &PlanarSegment,
) -> Option<[Option<Point2>; 2]> {
    match (left, right) {
        (PlanarSegment::Line { start: a, end: b }, PlanarSegment::Line { start: c, end: d }) => {
            let [parameter, other_parameter] =
                cadmpeg_ir::numeric::planar::line_line_parameters(*a, *b, *c, *d)?
                    .map(cadmpeg_ir::scalar::FiniteReal::get);
            if !(0.0..=1.0).contains(&parameter) || !(0.0..=1.0).contains(&other_parameter) {
                return Some([None; 2]);
            }
            Some([
                Some(Point2::new(
                    cadmpeg_ir::scalar::interpolate(a.u, b.u, parameter)?.get(),
                    cadmpeg_ir::scalar::interpolate(a.v, b.v, parameter)?.get(),
                )),
                None,
            ])
        }
        (PlanarSegment::Line { start, end }, arc @ PlanarSegment::Arc { .. })
        | (arc @ PlanarSegment::Arc { .. }, PlanarSegment::Line { start, end }) => {
            arc.chord_crossings((*start, *end))
        }
        (left @ PlanarSegment::Arc { .. }, right @ PlanarSegment::Arc { .. }) => {
            arc_intersection_points(left, right)
        }
    }
}

fn arc_intersection_points(
    left: &PlanarSegment,
    right: &PlanarSegment,
) -> Option<[Option<Point2>; 2]> {
    let PlanarSegment::Arc {
        center: lc,
        radius: lr,
        start_angle: ls,
        end_angle: le,
    } = left
    else {
        return None;
    };
    let PlanarSegment::Arc {
        center: rc,
        radius: rr,
        start_angle: rs,
        end_angle: re,
    } = right
    else {
        return None;
    };
    Some(
        cadmpeg_ir::numeric::planar::circle_intersections(*lc, lr.get(), *rc, rr.get())?.map(
            |point| {
                point
                    .map(cadmpeg_ir::scalar::FinitePoint2::get)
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

fn arrangement_cycle_work(edge_count: usize, node_count: usize) -> Option<usize> {
    node_count.checked_add(edge_count)?.checked_add(1)
}

fn interior_crossing_nodes(
    edges: &[SketchArrangementEdge],
    intersection_count: usize,
    endpoints: &cadmpeg_f3d_native::history_records::fast_map::FastSet<usize>,
    entities: &[crate::design::sketches::SketchEntity],
) -> FastSet<usize> {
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
            if [a, b]
                .iter()
                .any(|departure| !matches!(departure.bend, Some(Bend::Curvature(_))))
                || (a.angle - b.angle).sin().abs() <= ARRANGEMENT_TANGENT_TOLERANCE
            {
                return None;
            }
            Some(node)
        })
        .collect()
}

fn arrangement_retain_cycle_edges(
    edges: &mut Vec<SketchArrangementEdge>,
    node_count: usize,
    budget: &WorkBudget,
    ctx: &DecodeContext<'_>,
) -> Result<(), CodecError> {
    let charged =
        arrangement_cycle_work(edges.len(), node_count).is_some_and(|work| budget.charge_by(work));
    if !charged {
        budget.exhaust();
        return Ok(());
    }
    if edges.is_empty() || node_count == 0 {
        return Ok(());
    }
    let bridges = bridge_marks(edges.iter().map(|edge| edge.nodes), node_count, ctx)?;
    let mut bridges = bridges.into_iter();
    edges.retain(|_| bridges.next() == Some(false));
    Ok(())
}

fn bridge_marks(
    edges: impl ExactSizeIterator<Item = [usize; 2]> + Clone,
    node_count: usize,
    ctx: &DecodeContext<'_>,
) -> Result<Vec<bool>, CodecError> {
    const UNVISITED: usize = 0;

    let mut degree = ctx.alloc_filled(node_count, 0_usize, "f3d arrangement node degrees")?;
    for [a, b] in edges.clone() {
        if a != b {
            degree[a] = degree[a]
                .checked_add(1_usize)
                .ok_or_else(|| CodecError::malformed("arrangement node degree overflow"))?;
            degree[b] = degree[b]
                .checked_add(1_usize)
                .ok_or_else(|| CodecError::malformed("arrangement node degree overflow"))?;
        }
    }
    let offset_count = node_count
        .checked_add(1_usize)
        .ok_or_else(|| CodecError::malformed("arrangement csr offset count overflow"))?;
    let mut offsets = ctx.alloc_filled(offset_count, 0_usize, "f3d arrangement csr offsets")?;
    for node in 0..node_count {
        let next_node = node
            .checked_add(1_usize)
            .ok_or_else(|| CodecError::malformed("arrangement node index overflow"))?;
        offsets[next_node] = offsets[node]
            .checked_add(degree[node])
            .ok_or_else(|| CodecError::malformed("arrangement csr offset overflow"))?;
    }
    let adj_len = offsets[node_count];
    let mut adj = ctx.alloc_filled(adj_len, (0_usize, 0_usize), "f3d arrangement adjacency")?;
    let mut fill = offsets[..node_count].to_vec();
    let edge_count = edges.len();
    for (edge_index, [a, b]) in edges.enumerate() {
        if a == b {
            continue;
        }
        adj[fill[a]] = (edge_index, b);
        fill[a] = fill[a]
            .checked_add(1_usize)
            .ok_or_else(|| CodecError::malformed("arrangement csr fill cursor overflow"))?;
        adj[fill[b]] = (edge_index, a);
        fill[b] = fill[b]
            .checked_add(1_usize)
            .ok_or_else(|| CodecError::malformed("arrangement csr fill cursor overflow"))?;
    }
    drop(degree);
    drop(fill);

    let mut tin = ctx.alloc_filled(node_count, UNVISITED, "f3d arrangement entry times")?;
    let mut low = ctx.alloc_filled(node_count, 0_usize, "f3d arrangement low links")?;
    let mut bridges = ctx.alloc_filled(edge_count, false, "f3d arrangement bridge marks")?;
    let mut timer = 0_usize;
    let mut stack: Vec<(usize, Option<usize>, usize)> = Vec::new();

    for root in 0..node_count {
        if tin[root] != UNVISITED {
            continue;
        }
        timer = timer
            .checked_add(1_usize)
            .ok_or_else(|| CodecError::malformed("arrangement dfs timer overflow"))?;
        tin[root] = timer;
        low[root] = timer;
        stack.push((root, None, offsets[root]));
        while let Some((node, parent_edge, cursor)) = stack.last_mut() {
            let u = *node;
            let pe = *parent_edge;
            let end_index = u
                .checked_add(1_usize)
                .ok_or_else(|| CodecError::malformed("arrangement node index overflow"))?;
            let end = offsets[end_index];
            let mut descended = false;
            while *cursor < end {
                let (edge_index, next) = adj[*cursor];
                *cursor = cursor
                    .checked_add(1_usize)
                    .ok_or_else(|| CodecError::malformed("arrangement dfs cursor overflow"))?;
                if Some(edge_index) == pe {
                    continue;
                }
                if tin[next] == UNVISITED {
                    timer = timer
                        .checked_add(1_usize)
                        .ok_or_else(|| CodecError::malformed("arrangement dfs timer overflow"))?;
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
    Ok(bridges)
}

/// Whether two curves between the same two joints run along each other. Each is
/// a curve and the part of its parameter between the joints.
fn runs_coincide(
    (left, left_range): (&SketchGeometry, [f64; 2]),
    (right, right_range): (&SketchGeometry, [f64; 2]),
    tolerance: f64,
) -> bool {
    match (left.curve(), right.curve()) {
        (Some(PlanarCurve::Line { .. }), Some(PlanarCurve::Line { .. })) => true,
        (Some(PlanarCurve::Nurbs(left)), Some(PlanarCurve::Nurbs(right))) => {
            PlanarSpans::build(left)
                .zip(PlanarSpans::build(right))
                .is_some_and(|(left, right)| {
                    left.runs_along(left_range, &right, right_range, tolerance)
                })
        }
        (Some(left @ PlanarCurve::Ellipse { .. }), Some(right @ PlanarCurve::Ellipse { .. })) => {
            elliptical_arcs::spans(left, left_range)
                .zip(elliptical_arcs::spans(right, right_range))
                .is_some_and(|(left, right)| {
                    left.runs_along(left.domain(), &right, right.domain(), tolerance)
                })
        }
        _ => match (curve_part(left, left_range), curve_part(right, right_range)) {
            (Some(left @ PlanarSegment::Arc { .. }), Some(right @ PlanarSegment::Arc { .. })) => {
                point_distance(left.middle(), right.middle()) <= tolerance
            }
            _ => false,
        },
    }
}

fn arrangement_edge_pieces(
    edge: &SketchArrangementEdge,
    entities: &[crate::design::sketches::SketchEntity],
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> Option<Vec<CertifiedPiece>> {
    let geometry = &entities.get(edge.entity)?.geometry;
    let pieces = match geometry.curve()? {
        PlanarCurve::Line { .. } => {
            let segment = analytic_segment_for_entity(edge, &entities[edge.entity])?;
            return Some(vec![CertifiedPiece::Exact(segment)]);
        }
        PlanarCurve::Nurbs(curve) if curve.periodic() => return None,
        _ => {
            let range = edge.boundary.parameter_range.endpoints();
            certified_curve_pieces(geometry, Some(range), tolerance, work)?
        }
    };
    (!pieces.is_empty()).then(|| directed_pieces(pieces, edge.boundary.reversed))
}

fn arrangement_analytic_segment_mapped(
    edge: &SketchArrangementEdge,
    entities: &FastMap<
        &cadmpeg_ir::design::ids::SketchEntityId,
        &crate::design::sketches::SketchEntity,
    >,
) -> Option<PlanarSegment> {
    let entity = entities.get(&edge.boundary.entity).copied()?;
    analytic_segment_for_entity(edge, entity)
}

fn analytic_segment_for_entity(
    edge: &SketchArrangementEdge,
    entity: &crate::design::sketches::SketchEntity,
) -> Option<PlanarSegment> {
    match &entity.geometry {
        SketchGeometry::Curve(PlanarCurve::Line { .. }) => Some(PlanarSegment::Line {
            start: edge.polyline[0],
            end: *edge.polyline.last()?,
        }),
        geometry => curve_part(geometry, edge.boundary.parameter_range.endpoints()),
    }
}

/// The part of a line, a circle or an arc between two of its parameters.
pub(super) fn curve_part(geometry: &SketchGeometry, [from, to]: [f64; 2]) -> Option<PlanarSegment> {
    match geometry.curve()? {
        line @ PlanarCurve::Line { .. } => Some(PlanarSegment::Line {
            start: line_or_arc_point(line, from)?,
            end: line_or_arc_point(line, to)?,
        }),
        PlanarCurve::Circle { center, radius } | PlanarCurve::Arc { center, radius, .. } => {
            Some(PlanarSegment::Arc {
                center: center.get(),
                radius: *radius,
                start_angle: from,
                end_angle: to,
            })
        }
        _ => None,
    }
}

/// The parameters over which a curve is whole, a full circle and a full
/// ellipse from zero to a full turn.
pub(super) fn whole_curve_range(
    geometry: &crate::design::sketches::SketchGeometry,
) -> Option<[f64; 2]> {
    match geometry {
        SketchGeometry::Curve(
            PlanarCurve::Circle { .. } | PlanarCurve::Ellipse { range: None, .. },
        ) => Some([0.0, std::f64::consts::TAU]),
        SketchGeometry::Curve(PlanarCurve::Ellipse {
            range: Some([start, end]),
            ..
        }) => Some([start.get(), end.get()]),
        _ => sketch_geometry_parameter_range(geometry),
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
        SketchGeometry::Curve(PlanarCurve::Nurbs(curve)) if !curve.periodic() => {
            cadmpeg_ir::geometry::nurbs::nurbs_domain_knots(
                curve.degree(),
                curve.knots(),
                curve.pole_rows().count(),
            )
        }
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
    let travel =
        geometric!(sketch_geometry_speed_bound(&entity.geometry)) * (range[1] - range[0]).abs();
    let ordinary_midpoint = (range[0] + range[1]) * 0.5;
    let midpoint = if ordinary_midpoint.is_finite() {
        ordinary_midpoint
    } else {
        geometric!(cadmpeg_ir::scalar::interpolate(range[0], range[1], 0.5)).get()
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
            geometric!(cadmpeg_ir::scalar::interpolate(
                range[0], range[1], fraction
            ))
            .get()
        };
        let point = geometric!(sketch_geometry_point(&entity.geometry, parameter, ctx)?);
        points.push(point);
    }
    if reversed {
        points.reverse();
    }
    Ok(Some(points))
}

fn sketch_geometry_speed_bound(geometry: &SketchGeometry) -> Option<f64> {
    match geometry {
        SketchGeometry::Curve(PlanarCurve::Line { start, end }) => {
            Some(point_distance(start.get(), end.get()))
        }
        SketchGeometry::Curve(
            PlanarCurve::Circle { radius, .. } | PlanarCurve::Arc { radius, .. },
        ) => Some(radius.get()),
        SketchGeometry::Curve(PlanarCurve::Ellipse { radii, .. }) => {
            Some(radii[0].get().max(radii[1].get()))
        }
        SketchGeometry::Curve(PlanarCurve::Nurbs(curve)) if !curve.periodic() => {
            nurbs_speed_bound(curve)
        }
        _ => None,
    }
}

pub(super) fn line_or_arc_point(curve: &PlanarCurve, parameter: f64) -> Option<Point2> {
    match curve {
        PlanarCurve::Line { start, end } => Some(Point2::new(
            start.u + parameter * (end.u - start.u),
            start.v + parameter * (end.v - start.v),
        )),
        PlanarCurve::Circle { .. } | PlanarCurve::Arc { .. } => curve
            .conic_point(parameter)
            .map(cadmpeg_ir::scalar::FinitePoint2::get),
        _ => None,
    }
}

pub(super) fn sketch_geometry_point(
    geometry: &crate::design::sketches::SketchGeometry,
    parameter: f64,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Point2>, CodecError> {
    Ok(match geometry {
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
        SketchGeometry::Curve(curve @ PlanarCurve::Ellipse { .. }) => {
            curve.conic_point(parameter).map(Point2::from)
        }
        SketchGeometry::Curve(curve) => line_or_arc_point(curve, parameter),
        SketchGeometry::Text(_) => None,
    })
}

fn point_on_profile_boundary_use(
    point: Point2,
    use_: &crate::design::profiles::SketchProfileBoundaryUse,
    entity: &crate::design::sketches::SketchEntity,
    tolerance: f64,
) -> bool {
    let range = use_.parameter_range.endpoints();
    match entity.geometry.curve() {
        Some(PlanarCurve::Nurbs(curve)) => {
            PlanarSpans::build(curve).is_some_and(|spans| spans.passes(range, point, tolerance))
        }
        Some(curve @ PlanarCurve::Ellipse { .. }) => elliptical_arcs::spans(curve, range)
            .is_some_and(|spans| spans.passes(spans.domain(), point, tolerance)),
        _ => match curve_part(&entity.geometry, range) {
            Some(part) => part.distance(point) <= tolerance,
            None => point_on_sketch_curve(point, &entity.geometry, tolerance),
        },
    }
}

fn boundary_use_entity<'a>(
    use_: &crate::design::profiles::SketchProfileBoundaryUse,
    entities: &'a [crate::design::sketches::SketchEntity],
    work: Option<&ProfileGeometryWork>,
) -> Option<&'a crate::design::sketches::SketchEntity> {
    match work {
        Some(work) => work.find_entity(entities, &use_.entity),
        None => entities.iter().find(|entity| entity.id() == &use_.entity),
    }
}

/// `count + 1` points of a boundary use in the direction of its parameter.
/// `work` holds the index of `entities`.
pub(super) fn boundary_use_samples(
    use_: &crate::design::profiles::SketchProfileBoundaryUse,
    entities: &[crate::design::sketches::SketchEntity],
    work: Option<&ProfileGeometryWork>,
    count: u32,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<Point2>>, CodecError> {
    let entity = geometric!(boundary_use_entity(use_, entities, work));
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

/// The line or arc of a boundary use in the direction of its parameter.
/// `work` holds the index of `entities`.
pub(super) fn boundary_use_carrier(
    use_: &crate::design::profiles::SketchProfileBoundaryUse,
    entities: &[crate::design::sketches::SketchEntity],
    work: Option<&ProfileGeometryWork>,
) -> Option<PlanarSegment> {
    let entity = boundary_use_entity(use_, entities, work)?;
    curve_part(&entity.geometry, use_.parameter_range.endpoints())
}

/// Chords along a boundary use on a spline or an ellipse, in ascending order of
/// its parameter, each off the curve by at most `error`. `work` holds the index
/// of `entities`.
pub(super) fn boundary_use_chords(
    use_: &crate::design::profiles::SketchProfileBoundaryUse,
    entities: &[crate::design::sketches::SketchEntity],
    work: &ProfileGeometryWork,
    error: f64,
) -> Option<Vec<PlanarSegment>> {
    let entity = boundary_use_entity(use_, entities, Some(work))?;
    let [from, to] = use_.parameter_range.endpoints();
    let (spans, range) = curve_spans(&entity.geometry, Some([from.min(to), from.max(to)]))?;
    let chords = spans.chords(range, error, MAX_SUBDIVISIONS);
    if chords.is_none() {
        work.note(ProfileNotes::DENSIFICATION_SKIPPED);
    }
    Some(
        chords?
            .into_iter()
            .map(|((start, end), _)| PlanarSegment::Line { start, end })
            .collect(),
    )
}

pub(super) fn curve_overlaps_boundary_use(
    curve: &crate::design::sketches::SketchEntity,
    use_: &crate::design::profiles::SketchProfileBoundaryUse,
    entities: &[crate::design::sketches::SketchEntity],
    tolerance: f64,
    work: Option<&ProfileGeometryWork>,
) -> bool {
    let Some((segment, carrier)) = curve
        .geometry
        .whole_segment()
        .zip(boundary_use_carrier(use_, entities, work))
    else {
        return false;
    };
    match (curve.geometry.curve(), carrier) {
        (Some(PlanarCurve::Line { .. }), PlanarSegment::Line { .. }) => {
            collinear_line_segments(&segment, &carrier, tolerance)
                .is_some_and(|overlap| overlap > tolerance)
        }
        (
            Some(PlanarCurve::Circle { .. }),
            PlanarSegment::Arc {
                radius,
                start_angle,
                end_angle,
                ..
            },
        ) => {
            on_same_circle(&segment, &carrier, tolerance)
                && (end_angle - start_angle).abs() * radius.get() > tolerance
        }
        _ => false,
    }
}

pub(super) fn signed_polygon_area(vertices: &[Point2]) -> f64 {
    cadmpeg_ir::numeric::planar::polygon_area_twice(vertices)
        .map_or(f64::NAN, cadmpeg_ir::scalar::FiniteReal::get)
        * 0.5
}

fn profile_layout(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> Option<ProfileLayout> {
    let boundaries = profile_boundaries(sketch, entities, tolerance, work)?;
    let nesting = strict_nesting(&boundaries);
    let profile_entities = sketch
        .profiles
        .iter()
        .map(|profile| {
            let members = profile
                .iter()
                .filter_map(|use_| work.entity_position(entities, &use_.entity))
                .map(|i| (i, padded_bounds(&entities[i].geometry, tolerance)))
                .collect::<Vec<_>>();
            let bounds = members
                .iter()
                .map(|&(_, bounds)| bounds)
                .collect::<Option<Vec<_>>>()
                .and_then(merged_bounds);
            ProfileEntitiesBounds { bounds, members }
        })
        .collect();
    Some(ProfileLayout {
        boundaries,
        nesting,
        profile_entities,
    })
}

fn profile_boundaries(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> Option<Vec<ProfileBoundary>> {
    sketch
        .profiles
        .iter()
        .map(|profile| profile_boundary(profile, entities, tolerance, work))
        .collect()
}

pub(super) fn region_containing_points(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    points: &[Point3],
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> Option<crate::design::profiles::SketchProfileRegion> {
    use crate::design::profiles::SketchProfileRegion;

    let layout = work.profile_layout(arrangement_key(sketch, entities, tolerance), || {
        profile_layout(sketch, entities, tolerance, work)
    })?;
    let ProfileLayout {
        boundaries,
        nesting,
        profile_entities,
    } = &*layout;
    let mut projected = Vec::new();
    for point in points {
        let projected_point = sketch.frame.project(*point);
        projected.push(projected_point);
    }
    let mut incidences = Vec::with_capacity(projected.len());
    for point in &projected {
        let mut incident = vec![false; profile_entities.len()];
        let mut any_incident = false;
        let excludes = |bounds| !point_in_box(*point, bounds, 0.0);
        for (index, profile) in profile_entities.iter().enumerate() {
            if profile.bounds.is_some_and(excludes) {
                continue;
            }
            let near = profile
                .members
                .iter()
                .filter(|(_, bounds)| bounds.is_none_or(|bounds| !excludes(bounds)))
                .map(|&(entity, _)| &entities[entity]);
            if any_curve_passes(*point, near, tolerance) {
                incident[index] = true;
                any_incident = true;
            }
        }
        incidences.push((incident, any_incident));
    }
    let covers = |outer: usize| {
        let holes = nesting.inside(outer);
        every(
            projected
                .iter()
                .zip(&incidences)
                .map(|(point, (incident, any_incident))| {
                    if incident[outer] || holes.iter().any(|&hole| incident[hole]) {
                        Some(true)
                    } else if !*any_incident {
                        every(
                            std::iter::once(boundaries[outer].contains_point(*point)).chain(
                                holes.iter().map(|hole| {
                                    boundaries[*hole]
                                        .contains_point(*point)
                                        .map(|inside| !inside)
                                }),
                            ),
                        )
                    } else {
                        Some(false)
                    }
                }),
        )
    };
    let mut closure_matches = Vec::new();
    for outer in 0..boundaries.len() {
        if covers(outer)? {
            closure_matches.push(outer);
        }
    }
    let outer = if let [outer] = closure_matches.as_slice() {
        *outer
    } else {
        if incidences.iter().any(|(_, any_incident)| *any_incident) {
            return None;
        }
        let mut containing = Vec::new();
        for (index, boundary) in boundaries.iter().enumerate() {
            let inside = every(
                projected
                    .iter()
                    .map(|point| boundary.contains_point(*point)),
            );
            if inside? {
                containing.push(index);
            }
        }
        if containing.iter().enumerate().any(|(left_index, left)| {
            left_index
                .checked_add(1_usize)
                .and_then(|start| containing.get(start..))
                .is_some_and(|rest| rest.iter().any(|right| !nesting.related(*left, *right)))
        }) {
            return None;
        }
        *containing.iter().find(|candidate| {
            containing
                .iter()
                .all(|other| other == *candidate || nesting.contains(*other, **candidate))
        })?
    };
    let bounds = |index: usize| profile_entities[index].bounds;
    let clear = (0..boundaries.len()).all(|other| {
        other == outer
            || bounds(outer)
                .zip(bounds(other))
                .is_some_and(|(outer, other)| !boxes_overlap(outer, other, 0.0))
            || nested_or_apart(nesting, boundaries, outer, other)
            || boundaries[outer].lies_beside(&boundaries[other])
    });
    if !clear {
        return None;
    }
    let mut converted_holes = Vec::new();
    for hole in nesting.inside(outer) {
        let hole = u32::try_from(*hole).ok()?;
        converted_holes.push(hole);
    }
    SketchProfileRegion::loops(u32::try_from(outer).ok()?, converted_holes).ok()
}

fn every(answers: impl IntoIterator<Item = Option<bool>>) -> Option<bool> {
    let mut all = Some(true);
    for answer in answers {
        match answer {
            Some(true) => {}
            Some(false) => return Some(false),
            None => all = None,
        }
    }
    all
}

pub(super) fn profile_loops_are_independent(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    profiles: &[u32],
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> bool {
    profiles
        .iter()
        .map(|profile| {
            let profile = sketch.profiles.get(usize::try_from(*profile).ok()?)?;
            profile_boundary(profile, entities, tolerance, work)
        })
        .collect::<Option<Vec<_>>>()
        .is_some_and(|boundaries| provably_disjoint(&boundaries))
}

fn provably_disjoint(boundaries: &[ProfileBoundary]) -> bool {
    boundaries.iter().enumerate().all(|(index, left)| {
        index
            .checked_add(1_usize)
            .and_then(|start| boundaries.get(start..))
            .is_some_and(|rest| rest.iter().all(|right| left.is_provably_disjoint(right)))
    })
}

pub(crate) fn profile_nesting(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> Option<Nesting> {
    if sketch.profiles.iter().flatten().any(|use_| {
        work.find_entity(entities, &use_.entity)
            .is_none_or(|entity| entity.sketch != sketch.id)
    }) {
        return None;
    }
    let boundaries = profile_boundaries(sketch, entities, tolerance, work)?;
    if boundaries.iter().any(ProfileBoundary::meets_itself) {
        return None;
    }
    let nesting = strict_nesting(&boundaries);
    (0..boundaries.len())
        .all(|left| {
            left.checked_add(1_usize).is_some_and(|start| {
                (start..boundaries.len())
                    .all(|right| nested_or_apart(&nesting, &boundaries, left, right))
            })
        })
        .then_some(nesting)
}

fn strict_nesting(boundaries: &[ProfileBoundary]) -> Nesting {
    Nesting::new(boundaries.len(), |outer, inner| {
        boundaries[outer].strictly_contains(&boundaries[inner])
    })
}

fn nested_or_apart(
    nesting: &Nesting,
    boundaries: &[ProfileBoundary],
    left: usize,
    right: usize,
) -> bool {
    nesting.related(left, right) || boundaries[left].is_provably_disjoint(&boundaries[right])
}

/// The outline of a profile: pieces of which each joins the next, and the last
/// the first, within `tolerance`.
struct ProfileBoundary {
    pieces: Vec<CertifiedPiece>,
    bounds: [Point2; 2],
    tolerance: f64,
}

#[derive(Clone, Copy)]
enum CertifiedPiece {
    Exact(PlanarSegment),
    Tube(CertifiedCurveTube),
}

#[derive(Clone, Copy)]
struct CertifiedCurveTube {
    start: Point2,
    end: Point2,
    error: f64,
}

impl ProfileBoundary {
    fn new(pieces: Vec<CertifiedPiece>, tolerance: f64) -> Option<Self> {
        Some(Self {
            bounds: merged_bounds(pieces.iter().map(CertifiedPiece::bounds))?,
            pieces,
            tolerance,
        })
    }

    fn of_segments(
        segments: impl IntoIterator<Item = PlanarSegment>,
        tolerance: f64,
    ) -> Option<Self> {
        let pieces = segments.into_iter().map(CertifiedPiece::Exact).collect();
        Self::new(pieces, tolerance)
    }

    /// Whether two pieces of the loop that are not neighbours can meet, or the
    /// loop encloses no area.
    fn meets_itself(&self) -> bool {
        let pieces = &self.pieces;
        let about = self.bounds[0];
        let area = pieces
            .iter()
            .map(|piece| piece.segment().doubled_area(about))
            .sum::<f64>();
        let neighbours = |left: usize, right: usize| {
            let apart = left.abs_diff(right);
            apart <= 1 || apart.checked_add(1_usize) == Some(pieces.len())
        };
        !area.is_finite()
            || area == 0.0
            || pieces.len() > 1 && pieces.iter().any(|piece| piece.start() == piece.end())
            || !certified_pieces_related(pieces, pieces, self.tolerance, neighbours)
    }

    fn contains_point(&self, point: Point2) -> Option<bool> {
        if !point_in_box(point, self.bounds, 0.0) {
            return Some(false);
        }
        pieces_hold(&self.pieces, point, 0.0)
    }

    fn holds_part_of(&self, pieces: &[CertifiedPiece], met: &[bool]) -> bool {
        met.iter().enumerate().any(|(index, &is_met)| {
            if !is_met {
                return false;
            }
            let piece = &pieces[index];
            let Some(next) = index
                .checked_add(1_usize)
                .and_then(|n| n.checked_rem(pieces.len()))
            else {
                return false;
            };
            let holds =
                |point: Point2, margin: f64| pieces_hold(&self.pieces, point, margin) == Some(true);
            piece
                .samples()
                .into_iter()
                .any(|point| holds(point, piece.error() + self.tolerance))
                || !met[next] && holds(pieces[next].start(), pieces[next].error())
        })
    }

    /// Whether `inner` lies inside, given that no two pieces of the loops meet.
    fn surrounds(&self, inner: &Self) -> bool {
        self.contains_point(inner.pieces[0].start()) == Some(true)
    }

    fn strictly_contains(&self, inner: &Self) -> bool {
        let ([low, high], [inner_low, inner_high]) = (self.bounds, inner.bounds);
        low.u < inner_low.u
            && low.v < inner_low.v
            && inner_high.u < high.u
            && inner_high.v < high.v
            && self.surrounds(inner)
            && certified_pieces_separated(&self.pieces, &inner.pieces, self.tolerance)
    }

    fn is_provably_disjoint(&self, other: &Self) -> bool {
        !boxes_overlap(self.bounds, other.bounds, 0.0)
            || !self.surrounds(other)
                && !other.surrounds(self)
                && certified_pieces_separated(&self.pieces, &other.pieces, self.tolerance)
    }

    fn lies_beside(&self, other: &Self) -> bool {
        let mut met = [
            vec![false; self.pieces.len()],
            vec![false; other.pieces.len()],
        ];
        let meet_at_ends = certified_pieces_related(
            &self.pieces,
            &other.pieces,
            self.tolerance,
            |left, right| {
                met[0][left] = true;
                met[1][right] = true;
                self.pieces[left].meets_at_ends(&other.pieces[right], self.tolerance)
            },
        );
        let [met_left, met_right] = met;
        meet_at_ends
            && met_left.contains(&true)
            && !self.holds_part_of(&other.pieces, &met_right)
            && !other.holds_part_of(&self.pieces, &met_left)
    }
}

impl CertifiedPiece {
    fn segment(&self) -> PlanarSegment {
        match *self {
            Self::Exact(segment) => segment,
            Self::Tube(tube) => PlanarSegment::Line {
                start: tube.start,
                end: tube.end,
            },
        }
    }

    fn start(&self) -> Point2 {
        self.segment().ends().0
    }

    fn end(&self) -> Point2 {
        self.segment().ends().1
    }

    fn bounds(&self) -> [Point2; 2] {
        widened(self.segment().bounds(), self.error())
    }

    fn error(&self) -> f64 {
        match self {
            Self::Exact(_) => 0.0,
            Self::Tube(tube) => tube.error,
        }
    }

    #[inline]
    fn clears_point_by(&self, point: Point2, margin: f64) -> bool {
        const SAFE_BOUND: f64 = 1.0e100;
        const SAFE_MIN_LEN_SQ: f64 = 1.0e-100;
        const AABB_MARGIN_PAD: f64 = 1.0e-12;
        let threshold = self.error() + margin;
        if threshold.is_finite() && threshold >= 0.0 {
            match *self {
                Self::Exact(PlanarSegment::Line { start, end })
                | Self::Tube(CertifiedCurveTube { start, end, .. }) => {
                    let dx = end.u - start.u;
                    let dy = end.v - start.v;
                    let px = point.u - start.u;
                    let py = point.v - start.v;
                    if dx.abs() < SAFE_BOUND
                        && dy.abs() < SAFE_BOUND
                        && px.abs() < SAFE_BOUND
                        && py.abs() < SAFE_BOUND
                    {
                        let aabb_margin = threshold * (1.0 + 8.0 * f64::EPSILON) + AABB_MARGIN_PAD;
                        let ends = joined_bounds([start; 2], [end; 2]);
                        if !point_in_box(point, ends, aabb_margin) {
                            return true;
                        }
                        let len_sq = dx * dx + dy * dy;
                        if len_sq > SAFE_MIN_LEN_SQ {
                            let t = ((px * dx + py * dy) / len_sq).clamp(0.0, 1.0);
                            let rx = px - t * dx;
                            let ry = py - t * dy;
                            let dist_sq = rx * rx + ry * ry;
                            if dist_sq == 0.0 {
                                return false;
                            }
                            if dist_sq > SAFE_MIN_LEN_SQ && dist_sq.is_finite() {
                                let thresh_sq = threshold * threshold;
                                if thresh_sq.is_finite() {
                                    let slack = 8.0 * f64::EPSILON * thresh_sq + 1.0e-300;
                                    if dist_sq > thresh_sq + slack {
                                        return true;
                                    }
                                    if dist_sq + slack < thresh_sq {
                                        return false;
                                    }
                                }
                                return dist_sq.sqrt() > threshold;
                            }
                        }
                    }
                    return point_chord_distance(point, (start, end)) > threshold;
                }
                Self::Exact(PlanarSegment::Arc { center, radius, .. }) => {
                    let du = (point.u - center.u).abs();
                    let dv = (point.v - center.v).abs();
                    let scale = radius.get() + threshold + center.u.abs().max(center.v.abs());
                    let r_margin =
                        radius.get() + threshold + 8.0 * f64::EPSILON * scale + AABB_MARGIN_PAD;
                    if du.is_finite()
                        && dv.is_finite()
                        && r_margin.is_finite()
                        && (du > r_margin || dv > r_margin)
                    {
                        return true;
                    }
                }
            }
        }
        self.segment().distance(point) > threshold
    }

    fn samples(&self) -> [Point2; 3] {
        let segment = self.segment();
        let (start, end) = segment.ends();
        [start, segment.middle(), end]
    }

    fn meets_at_ends(&self, other: &Self, tolerance: f64) -> bool {
        let near = |point: Point2, end: Point2| point_distance(point, end) <= tolerance;
        let ends = [self.start(), self.end(), other.start(), other.end()];
        match (self, other) {
            (Self::Exact(left), Self::Exact(right)) => analytic_segment_intersections(left, right)
                .is_none_or(|points| {
                    points
                        .into_iter()
                        .flatten()
                        .all(|point| ends.iter().any(|end| near(point, *end)))
                }),
            (Self::Exact(segment), Self::Tube(tube)) | (Self::Tube(tube), Self::Exact(segment)) => {
                [tube.start, tube.end]
                    .iter()
                    .any(|end| segment.distance(*end) <= tolerance)
            }
            (Self::Tube(left), Self::Tube(right)) => [left.start, left.end]
                .iter()
                .any(|end| near(*end, right.start) || near(*end, right.end)),
        }
    }

    fn reversed(&self) -> Self {
        match *self {
            Self::Exact(segment) => Self::Exact(segment.reversed()),
            Self::Tube(tube) => Self::Tube(CertifiedCurveTube {
                start: tube.end,
                end: tube.start,
                error: tube.error,
            }),
        }
    }

    fn separated_from(&self, other: &Self, tolerance: f64) -> bool {
        match (self, other) {
            (Self::Exact(left), Self::Exact(right)) => {
                !boundary_segments_intersect(left, right, tolerance)
            }
            (Self::Exact(segment), Self::Tube(tube)) | (Self::Tube(tube), Self::Exact(segment)) => {
                segment.chord_distance((tube.start, tube.end)) > tube.error
            }
            (Self::Tube(left), Self::Tube(right)) => {
                chord_distance((left.start, left.end), (right.start, right.end))
                    > left.error + right.error
            }
        }
    }
}

fn pieces_hold(pieces: &[CertifiedPiece], point: Point2, margin: f64) -> Option<bool> {
    pieces
        .iter()
        .all(|piece| piece.clears_point_by(point, margin))
        .then(|| loop_winding(point, pieces.iter().map(CertifiedPiece::segment)) != 0)
}

fn certified_pieces_separated(
    left: &[CertifiedPiece],
    right: &[CertifiedPiece],
    tolerance: f64,
) -> bool {
    certified_pieces_related(left, right, tolerance, |_, _| false)
}

fn certified_pieces_related(
    left: &[CertifiedPiece],
    right: &[CertifiedPiece],
    tolerance: f64,
    mut related: impl FnMut(usize, usize) -> bool,
) -> bool {
    let mut holds = |left_index: usize, right_index: usize| {
        left[left_index].separated_from(&right[right_index], tolerance)
            || related(left_index, right_index)
    };
    let Some(event_capacity) = left.len().checked_add(right.len()) else {
        return false;
    };
    let mut events = Vec::with_capacity(event_capacity);
    for (side, pieces) in [(0_usize, left), (1, right)] {
        for (index, piece) in pieces.iter().enumerate() {
            let Some(bounds) = sweep_bounds(piece) else {
                return (0..left.len())
                    .all(|left| (0..right.len()).all(|right| holds(left, right)));
            };
            events.push((side, bounds, index));
        }
    }
    events.sort_by(|first, second| first.1[0].u.total_cmp(&second.1[0].u));
    let mut active: [Vec<([Point2; 2], usize)>; 2] = [Vec::new(), Vec::new()];
    for (side, bounds, index) in events {
        let [low, high] = bounds;
        let Some(other_side) = 1_usize.checked_sub(side) else {
            return false;
        };
        let others = &mut active[other_side];
        others.retain(|([_, other_high], _)| other_high.u >= low.u);
        let unrelated = others.iter().any(|([other_low, other_high], other)| {
            other_low.v <= high.v
                && low.v <= other_high.v
                && !if side == 0 {
                    holds(index, *other)
                } else {
                    holds(*other, index)
                }
        });
        if unrelated {
            return false;
        }
        active[side].push((bounds, index));
    }
    true
}

/// The bounds of `piece` widened by `CERTIFIED_SWEEP_BOUNDS_SLACK` of their
/// magnitude, so that a pair the sweep skips is apart by more than the
/// rounding of `CertifiedPiece::separated_from`; `None` for a bound that
/// is not finite.
fn sweep_bounds(piece: &CertifiedPiece) -> Option<[Point2; 2]> {
    let bounds = piece.bounds();
    let widened = widened(bounds, CERTIFIED_SWEEP_BOUNDS_SLACK * magnitude(&bounds));
    widened.iter().all(Point2::is_finite).then_some(widened)
}

pub(super) fn profile_loop_contains_points(
    profile: &[crate::design::sketches::SketchEntityUse],
    entities: &[crate::design::sketches::SketchEntity],
    points: &[Point2],
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> Option<Vec<bool>> {
    let boundary = profile_boundary(profile, entities, tolerance, work)?;
    points
        .iter()
        .map(|point| boundary.contains_point(*point))
        .collect()
}

fn profile_boundary(
    profile: &[crate::design::sketches::SketchEntityUse],
    entities: &[crate::design::sketches::SketchEntity],
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> Option<ProfileBoundary> {
    let mut pieces = Vec::new();
    for use_ in profile {
        let entity = work.find_entity(entities, &use_.entity)?;
        pieces.extend(directed_pieces(
            certified_curve_pieces(&entity.geometry, None, tolerance, work)?,
            use_.reversed,
        ));
    }
    let full_circle = matches!(
        pieces[..],
        [CertifiedPiece::Exact(PlanarSegment::Arc { start_angle, end_angle, .. })]
            if (end_angle - start_angle).abs()
                >= std::f64::consts::TAU - FULL_CIRCLE_SPAN_TOLERANCE
    );
    let closed = full_circle
        || pieces
            .iter()
            .zip(pieces.iter().cycle().skip(1))
            .all(|(piece, next)| point_distance(piece.end(), next.start()) <= tolerance);
    closed
        .then_some(pieces)
        .and_then(|pieces| ProfileBoundary::new(pieces, tolerance))
}

fn directed_pieces(mut pieces: Vec<CertifiedPiece>, reversed: bool) -> Vec<CertifiedPiece> {
    if reversed {
        pieces.reverse();
        for piece in &mut pieces {
            *piece = piece.reversed();
        }
    }
    pieces
}

/// The spans of a spline or an ellipse, and the part of them in `range` where
/// one is given. `None` for that part stands for all spans.
fn curve_spans(
    geometry: &SketchGeometry,
    range: Option<[f64; 2]>,
) -> Option<(PlanarSpans, Option<[f64; 2]>)> {
    match geometry.curve()? {
        PlanarCurve::Nurbs(curve) => Some((PlanarSpans::of_period(curve)?, range)),
        curve @ PlanarCurve::Ellipse { range: own, .. } => {
            let own = own.map_or([0.0, std::f64::consts::TAU], |own| own.map(Angle::get));
            Some((elliptical_arcs::spans(curve, range.unwrap_or(own))?, None))
        }
        _ => None,
    }
}

/// The pieces of a curve in the direction of its parameter, in `range` where
/// one is given. The chords of a spline or an ellipse are off it by at most
/// the square root of the tolerance and the scale of the curve.
fn certified_curve_pieces(
    geometry: &SketchGeometry,
    range: Option<[f64; 2]>,
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> Option<Vec<CertifiedPiece>> {
    let segment = match range {
        Some(range) => curve_part(geometry, range),
        None => geometry.whole_segment(),
    };
    if let Some(segment) = segment {
        return Some(vec![CertifiedPiece::Exact(segment)]);
    }
    let (spans, range) = curve_spans(geometry, range)?;
    let scale = magnitude(&spans.bounds());
    let error = (tolerance * scale)
        .sqrt()
        .max(CHORD_ROUNDING_FACTOR * f64::EPSILON * scale);
    let chords = spans.chords(range, error, MAX_SUBDIVISIONS);
    if chords.is_none() {
        work.note(ProfileNotes::DENSIFICATION_SKIPPED);
    }
    Some(
        chords?
            .into_iter()
            .map(|((start, end), error)| {
                CertifiedPiece::Tube(CertifiedCurveTube { start, end, error })
            })
            .collect(),
    )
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

fn boundary_segments_intersect(
    left: &PlanarSegment,
    right: &PlanarSegment,
    tolerance: f64,
) -> bool {
    match (left, right) {
        (PlanarSegment::Line { .. }, PlanarSegment::Line { .. }) => {
            chords_meet(left.ends(), right.ends())
        }
        _ if on_same_circle(left, right, tolerance) => {
            let holds_an_end = |arc: &PlanarSegment, other: &PlanarSegment| {
                let (start, end) = other.ends();
                arc.distance(start).min(arc.distance(end)) <= 2.0 * tolerance
            };
            holds_an_end(left, right) || holds_an_end(right, left)
        }
        _ => analytic_segment_intersections(left, right)
            .is_some_and(|points| points.iter().any(Option::is_some)),
    }
}

/// Whether two arcs are parts of one circle within `tolerance`.
fn on_same_circle(left: &PlanarSegment, right: &PlanarSegment, tolerance: f64) -> bool {
    match (left, right) {
        (
            PlanarSegment::Arc { center, radius, .. },
            PlanarSegment::Arc {
                center: other_center,
                radius: other_radius,
                ..
            },
        ) => same_circle(
            (*center, radius.get()),
            (*other_center, other_radius.get()),
            tolerance,
        ),
        _ => false,
    }
}

/// Whether the point is on the boundary that whole curves make.
pub(super) fn any_curve_passes<'a>(
    point: Point2,
    curves: impl IntoIterator<Item = &'a crate::design::sketches::SketchEntity>,
    tolerance: f64,
) -> bool {
    curves
        .into_iter()
        .any(|curve| point_on_sketch_curve(point, &curve.geometry, tolerance))
}

pub(super) fn point_on_sketch_curve(
    point: Point2,
    geometry: &SketchGeometry,
    tolerance: f64,
) -> bool {
    geometry
        .curve()
        .is_some_and(|curve| neutral_curve(curve).passes_through(point, tolerance))
}

fn point_distance(a: Point2, b: Point2) -> f64 {
    (a.u - b.u).hypot(a.v - b.v)
}

#[derive(Debug, Default, Clone)]
pub(super) struct ClosedSketchProfiles {
    pub(super) profiles: Vec<Vec<crate::design::sketches::SketchEntityUse>>,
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
        if matches!(
            entity.geometry,
            SketchGeometry::Curve(
                PlanarCurve::Circle { .. } | PlanarCurve::Ellipse { range: None, .. }
            )
        ) {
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

    edges.sort_by(|a, b| a.0.id().cmp(b.0.id()));
    let ends = edges.iter().flat_map(|(_, ends)| *ends);
    let joints = PointGrid::<_, 2>::of(linear_tolerance, ends).joints();
    let edge_nodes = joints
        .chunks_exact(2)
        .map(|ends| [ends[0], ends[1]])
        .collect::<Vec<_>>();
    let is_line = |edge: usize| {
        matches!(
            edges[edge].0.geometry,
            SketchGeometry::Curve(PlanarCurve::Line { .. })
        )
    };
    for chain in chains(&edge_nodes) {
        let component = match chain {
            Chain::Closed(links) if bounds_area(&links, is_line) => {
                profiles.push(
                    links
                        .into_iter()
                        .map(|link| SketchEntityUse {
                            entity: edges[link.curve].0.id().clone(),
                            reversed: link.reversed,
                        })
                        .collect(),
                );
                continue;
            }
            Chain::Closed(links) | Chain::Open(links) => {
                let mut component = links.iter().map(|link| link.curve).collect::<Vec<_>>();
                component.sort_unstable();
                component
            }
            Chain::Branched(component) => component,
        };
        let lines_and_arcs = component.iter().all(|edge| {
            matches!(
                &edges[*edge].0.geometry,
                SketchGeometry::Curve(
                    PlanarCurve::Line { .. }
                        | PlanarCurve::Arc { .. }
                        | PlanarCurve::Ellipse { .. }
                )
            )
        });
        let mut pruned = Vec::new();
        let mut between = FastMap::<[usize; 2], Vec<usize>>::default();
        let mut dup_replacement = FastMap::<
            cadmpeg_ir::design::ids::SketchEntityId,
            Vec<(cadmpeg_ir::design::ids::SketchEntityId, bool)>,
        >::default();
        for &edge in component.iter().filter(|_| lines_and_arcs) {
            let [start, end] = edge_nodes[edge];
            let beside = between.entry([start.min(end), start.max(end)]).or_default();
            let run = |edge: usize| {
                let geometry = &edges[edge].0.geometry;
                Some((geometry, sketch_geometry_parameter_range(geometry)?))
            };
            let dup_of = beside.iter().copied().find(|&other| {
                run(edge)
                    .zip(run(other))
                    .is_some_and(|(edge, other)| runs_coincide(edge, other, linear_tolerance))
            });
            if let Some(canon_edge) = dup_of {
                let flip_dir = edge_nodes[edge][0] != edge_nodes[canon_edge][0];
                dup_replacement
                    .entry(edges[canon_edge].0.id().clone())
                    .or_default()
                    .push((edges[edge].0.id().clone(), flip_dir));
            } else {
                beside.push(edge);
                pruned.push(edge);
            }
        }
        let bridges = bridge_marks(
            pruned.iter().map(|edge| edge_nodes[*edge]),
            joints.len(),
            ctx,
        )?;
        let mut bridges = bridges.into_iter();
        pruned.retain(|_| bridges.next() == Some(false));
        let mut b_profiles: Vec<Vec<SketchEntityUse>> = Vec::new();
        for profile in branched_line_profiles(&pruned, &edges, &edge_nodes, linear_tolerance) {
            if cadmpeg_core::decode::repeated_keys(profile.iter().map(|u| &u.entity)).is_empty() {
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
                        if let Some(&target_idx) =
                            sharing.get(1..).and_then(|tail| tail.get(dup_idx))
                        {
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

        if b_profiles.is_empty() && component.iter().all(|edge| is_line(*edge)) {
            b_profiles.extend(tangent_nested_line_profile(
                &component,
                &edges,
                &edge_nodes,
                linear_tolerance,
            ));
        }

        let profiled = b_profiles
            .iter()
            .flatten()
            .map(|use_| &use_.entity)
            .collect::<FastSet<_>>();
        for &edge in &component {
            let id = edges[edge].0.id();
            if profiled.contains(id) {
                continue;
            }
            let note = crate::loss::F3dLossCode::SketchCurveUnprofiled.note(format!(
                "sketch entity {id}: curve is not part of any closed profile loop"
            ));
            unprofiled_notes.push((id.clone(), note));
        }
        profiles.extend(b_profiles);
    }
    profiles.sort_by(|a, b| a[0].entity.cmp(&b[0].entity));
    Ok(ClosedSketchProfiles {
        profiles,
        unprofiled: unprofiled_notes,
    })
}

fn half_edge_departure(
    half_edge: usize,
    edges: &[(&crate::design::sketches::SketchEntity, [Point2; 2])],
) -> Departure {
    let edge = half_edge / 2;
    let reversed = !half_edge.is_multiple_of(2);
    let [start, end] = edges[edge].1;
    let far = if reversed { start } else { end };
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
            Departure {
                angle: (turn * at.cos()).atan2(-turn * at.sin()),
                end: far,
                bend: Some(Bend::Curvature(turn / radius.get())),
            }
        }
        SketchGeometry::Curve(PlanarCurve::Ellipse {
            major,
            radii,
            range: Some(range),
            ..
        }) => {
            let counterclockwise = (range[1].get() >= range[0].get()) != reversed;
            let at = range[usize::from(reversed)].get();
            let (angle, bend) =
                elliptical_arcs::departure(major.get(), *radii, at, counterclockwise);
            Departure {
                angle,
                end: far,
                bend: Some(bend),
            }
        }
        _ => {
            let (from, to) = if reversed { (end, start) } else { (start, end) };
            Departure {
                angle: (to.v - from.v).atan2(to.u - from.u),
                end: far,
                bend: Some(Bend::Curvature(0.0)),
            }
        }
    }
}

/// Orders the half edges that leave a joint, and returns whether that order is
/// certain.
fn order_outgoing_half_edges(
    half_edges: &mut Vec<usize>,
    edges: &[(&crate::design::sketches::SketchEntity, [Point2; 2])],
    linear_tolerance: f64,
) -> bool {
    half_edges.sort_by(|a, b| (edges[*a / 2].0.id(), *a).cmp(&(edges[*b / 2].0.id(), *b)));
    let departures = half_edges
        .iter()
        .map(|half_edge| half_edge_departure(*half_edge, edges))
        .collect::<Vec<_>>();
    let mut order = (0..half_edges.len()).collect::<Vec<_>>();
    let certain = order_departures(&mut order, &departures, linear_tolerance);
    *half_edges = order.into_iter().map(|index| half_edges[index]).collect();
    certain
}

fn branched_line_profiles(
    component: &[usize],
    edges: &[(&crate::design::sketches::SketchEntity, [Point2; 2])],
    edge_nodes: &[[usize; 2]],
    linear_tolerance: f64,
) -> Vec<Vec<crate::design::sketches::SketchEntityUse>> {
    let mut component_set = HashSet::<_, cadmpeg_ir::identity_hash::FastBuildHasher>::default();
    for edge in component.iter().copied() {
        component_set.insert(edge);
    }
    let mut outgoing =
        HashMap::<usize, Vec<usize>, cadmpeg_ir::identity_hash::FastBuildHasher>::default();
    for edge in &component_set {
        let Some(even) = edge.checked_mul(2_usize) else {
            return Vec::new();
        };
        let Some(odd) = even.checked_add(1_usize) else {
            return Vec::new();
        };
        outgoing.entry(edge_nodes[*edge][0]).or_default().push(even);
        outgoing.entry(edge_nodes[*edge][1]).or_default().push(odd);
    }
    outgoing.retain(|_, half_edges| order_outgoing_half_edges(half_edges, edges, linear_tolerance));

    let mut next = HashMap::<_, _, cadmpeg_ir::identity_hash::FastBuildHasher>::default();
    for around in outgoing.values() {
        for (&previous, &twin) in around.iter().zip(around.iter().cycle().skip(1)) {
            next.insert(twin ^ 1, previous);
        }
    }

    let mut profiles = Vec::new();
    let mut visited = HashSet::<_, cadmpeg_ir::identity_hash::FastBuildHasher>::default();
    let mut starts = Vec::new();
    for edge in &component_set {
        let Some(even) = edge.checked_mul(2_usize) else {
            return Vec::new();
        };
        let Some(odd) = even.checked_add(1_usize) else {
            return Vec::new();
        };
        starts.push(even);
        starts.push(odd);
    }
    starts.sort_by(|a, b| (edges[*a / 2].0.id(), *a % 2).cmp(&(edges[*b / 2].0.id(), *b % 2)));
    for start in starts {
        if visited.contains(&start) {
            continue;
        }
        let mut current = start;
        let mut profile = Vec::new();
        let mut twice_area = 0.0;
        let mut about = None;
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
            let about = *about.get_or_insert(from);
            twice_area += match &edges[edge].0.geometry {
                SketchGeometry::Curve(PlanarCurve::Ellipse {
                    center,
                    radii: [along, across],
                    range: Some([start, end]),
                    ..
                }) => {
                    let swept = end.get() - start.get();
                    let swept = if reversed { -swept } else { swept };
                    along.get() * across.get() * swept + (center.u - about.u) * (to.v - from.v)
                        - (center.v - about.v) * (to.u - from.u)
                }
                geometry => match geometry.whole_segment() {
                    Some(segment) if reversed => -segment.doubled_area(about),
                    Some(segment) => segment.doubled_area(about),
                    None => PlanarSegment::Line {
                        start: from,
                        end: to,
                    }
                    .doubled_area(about),
                },
            };
            let id = edges[edge].0.id().clone();
            profile.push(SketchEntityUse {
                entity: id,
                reversed,
            });
            let Some(&following) = next.get(&current) else {
                profile.clear();
                break;
            };
            current = following;
        }
        if !profile.is_empty() && twice_area > 2.0 * linear_tolerance * linear_tolerance {
            profiles.push(profile);
        }
    }

    profiles
}

fn tangent_nested_line_profile(
    component: &[usize],
    edges: &[(&crate::design::sketches::SketchEntity, [Point2; 2])],
    edge_nodes: &[[usize; 2]],
    tolerance: f64,
) -> Option<Vec<crate::design::sketches::SketchEntityUse>> {
    let mut adjacency =
        HashMap::<usize, Vec<usize>, cadmpeg_ir::identity_hash::FastBuildHasher>::default();
    for edge in component {
        for node in edge_nodes[*edge] {
            adjacency.entry(node).or_default().push(*edge);
        }
    }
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
        let mut used = vec![false; edge_nodes.len()];
        let mut current = junction;
        let mut cycle = Vec::new();
        loop {
            let mut candidates = component
                .iter()
                .copied()
                .filter(|edge| !used[*edge] && edge_nodes[*edge][0] == current);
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
            if used[edge] {
                cycle.clear();
                break;
            }
            used[edge] = true;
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
        probe(&cycles[inner]).is_some_and(|point| encloses(points[outer].iter().copied(), point))
    };
    let outer = if areas[0].abs() > areas[1].abs() && contains(0, 1) {
        0
    } else if areas[1].abs() > areas[0].abs() && contains(1, 0) {
        1
    } else {
        return None;
    };
    let inner = 1_usize.checked_sub(outer)?;

    let mut profile = Vec::new();
    for (index, positive) in [(outer, true), (inner, false)] {
        let reverse = (areas[index] > 0.0) != positive;
        for position in 0..cycles[index].len() {
            let offset = if reverse {
                cycles[index]
                    .len()
                    .checked_sub(1_usize)?
                    .checked_sub(position)?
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
    let Some(curve) = entity.geometry.curve() else {
        return Ok(None);
    };
    Ok(curve
        .evaluated_ends(ctx)?
        .map(|ends| ends.map(cadmpeg_ir::scalar::FinitePoint2::get)))
}

fn sketch_endpoints_close(first: Point2, second: Point2, tolerance: f64) -> bool {
    (first.u - second.u).hypot(first.v - second.v) <= tolerance
}

#[cfg(test)]
mod tests;
