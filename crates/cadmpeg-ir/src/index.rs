// SPDX-License-Identifier: Apache-2.0
//! Borrowed identity index over a complete CAD model.

pub(crate) mod identities;

use identities::{hash_str, FlatStrMap};
use std::collections::HashMap;

pub use identities::{FastBuildHasher, IdentityHasher};
use std::sync::OnceLock;

use crate::appearance::Appearance;
use crate::document::CadIr;
use crate::geometry::{pcurve::Pcurve, Curve, ProceduralCurve, ProceduralSurface, Surface};
use crate::math::Point3;
use crate::schema::{EntityKind, EntitySchema};
use crate::subd::SubdSurface;
use crate::tessellation::Tessellation;
use crate::topology::{Body, Coedge, Edge, Face, Loop, Point, Region, Shell, Vertex};

/// Digits of the longest record ordinal a lookup charges as one step: the
/// decimal length of `u64::MAX`.
const ORDINAL_DIGITS: usize = 20;

/// Work of one hash or one comparison of `identity` in a lookup: one step for
/// each byte before its trailing decimal ordinal, and one step for an ordinal
/// of at most [`ORDINAL_DIGITS`] digits. The work does not depend on the
/// value of such an ordinal, so the work of a model evaluation is the same for
/// every numbering of the model records. A longer trailing digit run is
/// charged one step for each digit past the bound.
fn identity_text_work(identity: &str) -> usize {
    let ordinal = identity
        .bytes()
        .rev()
        .take(ORDINAL_DIGITS)
        .take_while(u8::is_ascii_digit)
        .count();
    identity.len() - ordinal + usize::from(ordinal > 0)
}

#[inline]
fn charge_identity_start<P: IndexQuery>(
    query: &P,
    text_work: usize,
    hash: &'static str,
    slot: &'static str,
) -> Result<(), P::Error> {
    query.work(text_work, hash)?;
    query.work(1, slot)
}

#[inline]
fn charge_identity_found<P: IndexQuery>(
    query: &P,
    text_work: usize,
    collision: &'static str,
    comparison: &'static str,
) -> Result<(), P::Error> {
    query.work(1, collision)?;
    query.work(1, comparison)?;
    query.work(text_work, comparison)
}

/// Borrowed identity text mapped to its first inserted value.
struct BorrowedIdentityIndex<'ir, V> {
    slots: FlatStrMap<'ir, V>,
}

impl<'ir, V> BorrowedIdentityIndex<'ir, V> {
    #[cfg(test)]
    fn new() -> Self {
        Self {
            slots: FlatStrMap::new(),
        }
    }

    fn with_capacity(capacity: usize) -> Self {
        Self {
            slots: FlatStrMap::with_capacity(capacity),
        }
    }

    fn entry(&mut self, identity: &'ir str, value: impl FnOnce() -> V) -> &mut V {
        self.slots.entry_or_insert_with(identity, value)
    }

    fn entry_with_hash(
        &mut self,
        identity: &'ir str,
        hash: u64,
        value: impl FnOnce() -> V,
    ) -> &mut V {
        self.slots.entry_or_insert_with_hash(identity, hash, value)
    }

    fn get<P: IndexQuery>(
        &self,
        identity: &str,
        query: &P,
        operation: &'static str,
    ) -> Result<Option<&V>, P::Error> {
        query.work(identity_text_work(identity), operation)?;
        query.work(1, operation)?;
        let Some(value) = self.slots.get(identity) else {
            return Ok(None);
        };
        query.work(1, operation)?;
        query.work(1, operation)?;
        query.work(identity_text_work(identity), operation)?;
        Ok(Some(value))
    }

    fn get_with_hash<P: IndexQuery>(
        &self,
        identity: &str,
        hash: u64,
        query: &P,
        operation: &'static str,
    ) -> Result<Option<&V>, P::Error> {
        query.work(identity_text_work(identity), operation)?;
        query.work(1, operation)?;
        let Some(value) = self.slots.get_with_hash(identity, hash) else {
            return Ok(None);
        };
        query.work(1, operation)?;
        query.work(1, operation)?;
        query.work(identity_text_work(identity), operation)?;
        Ok(Some(value))
    }

    fn identities(&self) -> impl Iterator<Item = &'ir str> + '_ {
        self.slots.keys()
    }
}

type IdentityIndex<'a> = FlatStrMap<'a, usize>;

/// The identities of a model's entities and, when indexed, its native records,
/// split into shards that separate threads build.
struct IdentityUniverse<'ir> {
    shards: Vec<BorrowedIdentityIndex<'ir, IdentityOwner>>,
    /// Whether every model entity and native record has its own identity.
    distinct: bool,
}

impl IdentityUniverse<'_> {
    fn owner(&self, identity: &str) -> Option<&IdentityOwner> {
        let hash = hash_str(identity);
        let shard = shard_of_hash(hash, self.shards.len());
        self.shards[shard].slots.get_with_hash(identity, hash)
    }
}

/// The identities from which the universe is built on more than one thread.
const PARALLEL_UNIVERSE: usize = 1 << 16;

/// The shards of a large identity universe, built on up to as many threads.
const UNIVERSE_SHARDS: usize = 4;

/// The shard of `hash` among `count` shards.
#[inline]
fn shard_of_hash(hash: u64, count: usize) -> usize {
    if count <= 1 {
        return 0;
    }
    if count.is_power_of_two() {
        let mask = cadmpeg_core::decode::u64_from_index(count - 1);
        return usize::try_from((hash >> 56) & mask).unwrap_or(0);
    }
    let count_u64 = cadmpeg_core::decode::u64_from_index(count);
    usize::try_from(((hash >> 32) * count_u64) >> 32).unwrap_or(0)
}

#[derive(Clone, Copy, Default)]
struct IdentityOwner {
    native: bool,
    kind: Option<EntityKind>,
}

impl IdentityOwner {
    fn neutral<T: EntitySchema>(_: &T) -> Self {
        Self {
            native: false,
            kind: Some(T::KIND),
        }
    }
}

pub(crate) fn public_result<T>(value: Result<T, std::convert::Infallible>) -> T {
    match value {
        Ok(value) => value,
        Err(never) => match never {},
    }
}

fn build_identity_index<T: EntitySchema>(entities: &[T]) -> IdentityIndex<'_> {
    let mut index = FlatStrMap::with_capacity(entities.len());
    for (slot, entity) in entities.iter().enumerate() {
        index.insert(entity.identity(), slot);
    }
    index
}

fn lookup_identity<'a, T: EntitySchema, S: IndexQuery>(
    entities: &'a [T],
    index: &OnceLock<IdentityIndex<'a>>,
    identity: &str,
    storage: &S,
) -> Result<Option<&'a T>, S::Error> {
    let index = index.get_or_init(|| build_identity_index(entities));
    storage.work(identity_text_work(identity), "model identity lookup hash")?;
    storage.work(1, "model identity lookup slot")?;
    let Some(entity) = index.get(identity).and_then(|slot| entities.get(*slot)) else {
        return Ok(None);
    };
    storage.work(1, "model identity lookup collision")?;
    storage.work(1, "model identity lookup comparison")?;
    storage.work(
        identity_text_work(identity),
        "model identity lookup comparison",
    )?;
    Ok(Some(entity))
}

pub(crate) mod sealed {
    pub trait IndexQuery {}
    impl IndexQuery for super::StandardIndex {}
}

/// Query policy for model indexes built without a decode context.
#[derive(Debug, Clone, Copy)]
pub struct StandardIndex;

impl crate::ids::comparison::sealed::TextWork for StandardIndex {}

impl crate::ids::comparison::TextWork for StandardIndex {
    type Error = std::convert::Infallible;
    fn comparison_work(&self, _count: u64, _operation: &'static str) -> Result<(), Self::Error> {
        Ok(())
    }
}

/// Work policy for one borrowed model identity query.
pub trait IndexQuery: sealed::IndexQuery {
    /// The refusal type selected by this policy.
    type Error;
    /// An infallible value or a value carrying the resource refusal.
    type Output<T>;
    #[doc(hidden)]
    fn finish<T>(&self, result: Result<T, Self::Error>) -> Self::Output<T>;
    #[doc(hidden)]
    fn work(&self, count: usize, operation: &'static str) -> Result<(), Self::Error>;
}

impl IndexQuery for StandardIndex {
    type Error = std::convert::Infallible;
    type Output<T> = T;
    fn finish<T>(&self, result: Result<T, Self::Error>) -> T {
        public_result(result)
    }
    fn work(&self, _count: usize, _operation: &'static str) -> Result<(), Self::Error> {
        Ok(())
    }
}

macro_rules! define_model_index {
    ($( $field:ident: $element:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?; )*) => {
        define_model_index! {
            @generate [$($field $home),*];
            [
                bodies: Body, geometry;
                regions: Region, geometry;
                shells: Shell, geometry;
                faces: Face, geometry;
                loops: Loop, geometry;
                coedges: Coedge, geometry;
                edges: Edge, geometry;
                vertices: Vertex, geometry;
                points: Point, geometry;
                surfaces: Surface, geometry;
                curves: Curve, geometry;
                subds: SubdSurface, geometry;
                pcurves: Pcurve, geometry;
                procedural_surfaces: ProceduralSurface, geometry;
                procedural_curves: ProceduralCurve, geometry;
                tessellations: Tessellation, model;
                appearances: Appearance, model;
            ]
        }
    };
    (@generate [$($field:ident $home:ident),*]; [$($lookup:ident: $element:ty, $lookup_home:ident;)*]) => {
        /// One-pass borrowed lookup index for neutral and native identities.
        pub struct ModelIndex<'a> {
            ir: &'a CadIr,
            $($lookup: OnceLock<IdentityIndex<'a>>,)*
            curve_use_hulls: OnceLock<HashMap<&'a str, Option<[f64; 2]>, FastBuildHasher>>,
            edge_ranges: OnceLock<HashMap<&'a str, Option<crate::units::FiniteVector<2>>, FastBuildHasher>>,
            vertex_positions: OnceLock<HashMap<&'a str, (Point3, Option<f64>), FastBuildHasher>>,
            single_use_edges: OnceLock<HashMap<&'a str, bool, FastBuildHasher>>,
            child_lists: OnceLock<crate::topology::ChildLists<'a>>,
            procedural: OnceLock<ProceduralLookups<'a>>,
            identities: OnceLock<IdentityUniverse<'a>>,
            include_native: bool,
            additional_native_identities: Vec<&'a str>,
            native_unknowns: Option<(&'a str, &'a [crate::unknown::UnknownRecord], &'a [usize])>,
        }

        impl<'a> ModelIndex<'a> {
            /// Build borrowed model and native lookups.
            pub fn build(ir: &'a CadIr) -> Self {
                Self::with_identity_sources(ir, true, std::iter::empty(), None)
            }

            /// Build model lookups without indexing native namespaces.
            pub fn new_model_only(ir: &'a CadIr) -> Self {
                Self::with_identity_sources(ir, false, std::iter::empty(), None)
            }

            /// Build lookups with native identities staged outside the document.
            pub fn with_additional_native_identities(
                ir: &'a CadIr,
                additional: impl IntoIterator<Item = &'a str>,
            ) -> Self {
                Self::with_identity_sources(ir, true, additional, None)
            }

            /// Build lookups with one native unknown arena replaced by borrowed source facts.
            pub(crate) fn with_native_unknowns(
                ir: &'a CadIr,
                format: &'a str,
                records: &'a [crate::unknown::UnknownRecord],
                order: &'a [usize],
            ) -> Self {
                Self::with_identity_sources(ir, true, std::iter::empty(), Some((format, records, order)))
            }

            pub(crate) fn native_view(&self) -> crate::native::view::NativeView<'a> {
                crate::native::view::NativeView::new(self.ir, self.native_unknowns)
            }

            fn with_identity_sources(
                ir: &'a CadIr,
                include_native: bool,
                additional: impl IntoIterator<Item = &'a str>,
                native_unknowns: Option<(&'a str, &'a [crate::unknown::UnknownRecord], &'a [usize])>,
            ) -> Self {
                Self {
                    ir,
                    $($lookup: OnceLock::new(),)*
                    curve_use_hulls: OnceLock::new(),
                    edge_ranges: OnceLock::new(),
                    vertex_positions: OnceLock::new(),
                    single_use_edges: OnceLock::new(),
                    child_lists: OnceLock::new(),
                    procedural: OnceLock::new(),
                    identities: OnceLock::new(),
                    include_native,
                    additional_native_identities: additional.into_iter().collect(),
                    native_unknowns,
                }
            }

            fn procedural(&self) -> &ProceduralLookups<'a> {
                self.procedural.get_or_init(|| ProceduralLookups::build(self.ir))
            }

            /// Builds the procedural construction index ahead of parallel queries.
            pub fn warm_procedural(&self) {
                self.procedural();
            }

            /// Builds an identity universe large enough to be built in parallel,
            /// ahead of queries from worker threads.
            pub(crate) fn warm_identities(&self) {
                if self.identity_slots() >= PARALLEL_UNIVERSE {
                    self.identity_universe();
                }
            }

            /// Builds all independent geometry indexes in parallel on large documents.
            pub fn warm_geometry(&self) {
                self.warm_geometry_with_workers(cadmpeg_core::parallelism::parallelism());
            }

            pub(crate) fn warm_geometry_with_workers(&self, workers: usize) {
                const TASKS: usize = 12;
                if workers <= 1 {
                    return;
                }
                let total = self.ir.geometry.faces.len()
                    + self.ir.geometry.loops.len()
                    + self.ir.geometry.coedges.len()
                    + self.ir.geometry.edges.len()
                    + self.ir.geometry.vertices.len()
                    + self.ir.geometry.points.len()
                    + self.ir.geometry.surfaces.len()
                    + self.ir.geometry.curves.len()
                    + self.ir.geometry.pcurves.len();
                if total < 8_192 {
                    return;
                }
                let next = std::sync::atomic::AtomicUsize::new(0);
                let worker = || loop {
                    let task = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if task >= TASKS {
                        break;
                    }
                    match task {
                        0 => {
                            self.procedural();
                        }
                        1 => {
                            self.coedges
                                .get_or_init(|| build_identity_index(&self.ir.geometry.coedges));
                        }
                        2 => {
                            self.edges
                                .get_or_init(|| build_identity_index(&self.ir.geometry.edges));
                        }
                        3 => {
                            self.curves
                                .get_or_init(|| build_identity_index(&self.ir.geometry.curves));
                        }
                        4 => {
                            self.pcurves
                                .get_or_init(|| build_identity_index(&self.ir.geometry.pcurves));
                        }
                        5 => {
                            self.points
                                .get_or_init(|| build_identity_index(&self.ir.geometry.points));
                        }
                        6 => {
                            self.vertices
                                .get_or_init(|| build_identity_index(&self.ir.geometry.vertices));
                        }
                        7 => {
                            self.faces
                                .get_or_init(|| build_identity_index(&self.ir.geometry.faces));
                        }
                        8 => {
                            self.loops
                                .get_or_init(|| build_identity_index(&self.ir.geometry.loops));
                        }
                        9 => {
                            self.surfaces
                                .get_or_init(|| build_identity_index(&self.ir.geometry.surfaces));
                        }
                        10 => {
                            self.child_lists();
                        }
                        11 => {
                            self.identity_universe();
                        }
                        _ => {}
                    }
                };
                let helpers = workers.min(TASKS) - 1;
                cadmpeg_core::parallelism::join_pool(helpers, &worker, worker);
            }

            /// The first explicit edge range if all explicit ranges agree in order.
            /// Missing ranges and coedge uses do not participate.
            pub(crate) fn agreed_edge_range(&self, curve: &str) -> Option<crate::units::FiniteVector<2>> {
                self.edge_ranges.get_or_init(|| {
                    let mut ranges = HashMap::default();
                    for edge in &self.ir.geometry.edges {
                        if let (Some(carrier), Some(range)) = (edge.curve(), edge.param_range()) {
                            ranges.entry(carrier.as_str())
                                .and_modify(|agreed| {
                                    if *agreed != Some(range) {
                                        *agreed = None;
                                    }
                                })
                                .or_insert(Some(range));
                        }
                    }
                    ranges
                }).get(curve).copied().flatten()
            }

            /// Parameter hull of the edges and coedge uses on this carrier.
            pub fn curve_use_hull(&self, curve: &str) -> Option<[f64; 2]> {
                self.curve_use_hulls.get_or_init(|| {
                    let mut hulls = HashMap::default();
                    for edge in &self.ir.geometry.edges {
                        if let Some(curve) = edge.curve() {
                            let range = edge.param_range().map(crate::units::FiniteVector::get);
                            merge_curve_use(&mut hulls, curve.as_str(), range);
                        }
                    }
                    for coedge in &self.ir.geometry.coedges {
                        if let Some(use_curve) = &coedge.use_curve {
                            merge_curve_use(&mut hulls, use_curve.curve.as_str(), Some(use_curve.parameter_range.endpoints()));
                        }
                    }
                    hulls
                }).get(curve).copied().flatten()
            }

            /// Every shell's faces and every body's regions of the indexed geometry.
            pub fn child_lists(&self) -> &crate::topology::ChildLists<'a> {
                self.child_lists.get_or_init(|| self.ir.geometry.child_lists())
            }

            /// The position of the point of the last vertex with `identity`
            /// whose point resolves, with the vertex tolerance.
            pub fn vertex_position(&self, identity: &str) -> Option<&(Point3, Option<f64>)> {
                self.vertex_positions.get_or_init(|| {
                    let mut positions = HashMap::default();
                    for vertex in &self.ir.geometry.vertices {
                        if let Some(point) = self.points(vertex.point.as_str(), StandardIndex) {
                            positions.insert(
                                vertex.id.as_str(),
                                (point.position().get(), vertex.tolerance.map(crate::scalar::PositiveLength::get)),
                            );
                        }
                    }
                    positions
                }).get(identity)
            }

            /// Whether exactly one coedge of the model uses `edge`.
            pub fn edge_has_one_use(&self, edge: &str) -> bool {
                self.single_use_edges.get_or_init(|| {
                    let mut single = HashMap::default();
                    for coedge in &self.ir.geometry.coedges {
                        single
                            .entry(coedge.edge.as_str())
                            .and_modify(|single| *single = false)
                            .or_insert(true);
                    }
                    single
                }).get(edge) == Some(&true)
            }

            fn identity_universe(&self) -> &IdentityUniverse<'a> {
                self.identities.get_or_init(|| {
                    // The shard count follows the model alone, so that the
                    // order of `identities` is the same at every thread count.
                    let count = if self.identity_slots() < PARALLEL_UNIVERSE {
                        1
                    } else {
                        UNIVERSE_SHARDS
                    };
                    self.build_identity_universe(count)
                })
            }

            /// The model entities and, when indexed, the native records and
            /// staged identities of the universe.
            fn identity_slots(&self) -> usize {
                let mut slots = 0_usize;
                $(slots += self.ir.$home.$field.len();)*
                if self.include_native {
                    self.native_view().for_each(|_, _, records| slots += records.len());
                    slots += self.additional_native_identities.len();
                }
                slots
            }

            /// The identity universe in `count` shards, built on as many threads.
            fn build_identity_universe(&self, count: usize) -> IdentityUniverse<'a> {
                let slots = self.identity_slots();
                // One shard of the universe, and the number of its identities
                // before the staged ones.
                let build = |shard: usize| {
                    let mut identities = BorrowedIdentityIndex::with_capacity(slots.div_ceil(count));
                    $(for entity in &self.ir.$home.$field {
                        let identity = entity.identity();
                        let hash = hash_str(identity);
                        if shard_of_hash(hash, count) != shard { continue; }
                        let declared = IdentityOwner::neutral(entity);
                        let owner = identities.entry_with_hash(identity, hash, || declared);
                        if owner.kind != declared.kind { owner.kind = None; }
                    })*
                    if !self.include_native {
                        return (identities, 0);
                    }
                    self.native_view().for_each(|_, _, records| {
                        for record in records.records() {
                            let identity = record.id();
                            let hash = hash_str(identity);
                            if shard_of_hash(hash, count) == shard {
                                identities.entry_with_hash(identity, hash, IdentityOwner::default).native = true;
                            }
                        }
                    });
                    let recorded = identities.slots.len();
                    for &identity in &self.additional_native_identities {
                        let hash = hash_str(identity);
                        if shard_of_hash(hash, count) == shard {
                            identities.entry_with_hash(identity, hash, IdentityOwner::default);
                        }
                    }
                    (identities, recorded)
                };
                let built: Vec<_> = if count == 1 || cadmpeg_core::parallelism::parallelism() == 1 {
                    (0..count).map(build).collect()
                } else {
                    let next = std::sync::atomic::AtomicUsize::new(1);
                    let ran = std::sync::Mutex::new(Vec::new());
                    let worker = || {
                        let mut local = Vec::new();
                        loop {
                            let shard = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            if shard >= count {
                                break;
                            }
                            local.push((shard, build(shard)));
                        }
                        ran.lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .append(&mut local);
                    };
                    let first = cadmpeg_core::parallelism::join_pool(count - 1, &worker, || {
                        let first = build(0);
                        worker();
                        first
                    });
                    let mut slots: Vec<Option<_>> = std::iter::repeat_with(|| None).take(count).collect();
                    slots[0] = Some(first);
                    for (shard, result) in ran
                        .into_inner()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                    {
                        slots[shard] = Some(result);
                    }
                    slots.into_iter().flatten().collect()
                };
                let recorded: usize = built.iter().map(|(_, recorded)| recorded).sum();
                // Each model entity and native record holds its own identity
                // when the shards hold one identity per record.
                let distinct = self.include_native && recorded == slots - self.additional_native_identities.len();
                IdentityUniverse { shards: built.into_iter().map(|(shard, _)| shard).collect(), distinct }
            }

            /// Returns whether a native record owns `identity`. Staged identities are not
            /// native records, and a model-only index holds no native record.
            pub(crate) fn native_record_owns(&self, identity: &str) -> bool {
                self.identity_universe().owner(identity).is_some_and(|owner| owner.native)
            }

            /// The kind of the model record that owns `identity`; `None` where no
            /// record or records of two kinds own it.
            pub fn neutral_kind(&self, identity: &str) -> Option<EntityKind> {
                self.identity_universe().owner(identity).and_then(|owner| owner.kind)
            }

            /// Returns whether every model entity and native record has its own identity.
            /// A model-only index does not know and returns false.
            pub(crate) fn entity_identities_distinct(&self) -> bool {
                self.identity_universe().distinct
            }

            /// Returns the indexed document.
            pub fn ir(&self) -> &'a CadIr {
                self.ir
            }

            /// Returns whether any neutral or native entity owns `identity`.
            pub fn contains<P: IndexQuery>(&self, identity: &str, query: P) -> P::Output<bool> {
                let universe = self.identity_universe();
                let hash = hash_str(identity);
                let shard = shard_of_hash(hash, universe.shards.len());
                query.finish(universe.shards[shard].get_with_hash(identity, hash, &query, "model identity universe query").map(|value| value.is_some()))
            }

            /// Iterates every neutral and native identity.
            pub fn identities<'index, P: IndexQuery + 'index>(
                &'index self, query: P,
            ) -> impl Iterator<Item = P::Output<&'a str>> + 'index {
                let mut identities = self.identity_universe().shards.iter().flat_map(BorrowedIdentityIndex::identities);
                let mut finished = false;
                std::iter::from_fn(move || {
                    if finished { return None; }
                    if let Err(error) = query.work(1, "model identity universe iteration") {
                        finished = true;
                        return Some(query.finish(Err(error)));
                    }
                    match identities.next() {
                        Some(identity) => Some(query.finish(Ok(identity))),
                        None => { finished = true; None }
                    }
                })
            }

            /// Looks up the procedural construction that owns a surface.
            pub fn procedural_surface_for_surface<P: IndexQuery>(
                &self, surface: &str, query: P,
            ) -> P::Output<Option<&'a ProceduralSurface>> {
                query.finish(self.procedural().surface_by_surface.get(surface, &query, "model procedural surface query").map(|value| value.copied()))
            }

            /// Looks up the first procedural surface construction with `identity`.
            pub(crate) fn procedural_surface_construction<P: IndexQuery>(
                &self, identity: &str, query: P,
            ) -> P::Output<Option<&'a ProceduralSurface>> {
                query.finish(self.procedural().surfaces_by_id.get(identity, &query, "model surface construction identity").map(|value| value.copied()))
            }

            /// Looks up procedural constructions that own a curve in arena order.
            pub fn procedural_curves_for_curve<P: IndexQuery>(
                &self, curve: &str, query: P,
            ) -> P::Output<Option<&[&'a ProceduralCurve]>> {
                query.finish(self.procedural().curves_by_curve.get(curve, &query, "model procedural curve query").map(|value| value.map(Vec::as_slice)))
            }

            $(
                #[doc = concat!("Looks up an entity in the `", stringify!($lookup), "` arena.")]
                pub fn $lookup<P: IndexQuery>(&self, identity: &str, admission: P) -> P::Output<Option<&'a $element>> {
                    admission.finish(lookup_identity(&self.ir.$lookup_home.$lookup, &self.$lookup, identity, &admission))
                }
            )*
        }
    };
}

crate::document::arena_registry!(define_model_index);

/// The model records selected by one surface identity.
pub(crate) struct SurfaceLookup<'ir> {
    surface: &'ir Surface,
    procedural: Option<&'ir ProceduralSurface>,
    text_work: usize,
}

impl<'ir> SurfaceLookup<'ir> {
    pub(crate) fn record(&self) -> &'ir Surface {
        self.surface
    }
    pub(crate) fn surface<P: IndexQuery>(&self, query: &P) -> Result<&'ir Surface, P::Error> {
        charge_identity_start(
            query,
            self.text_work,
            "model identity lookup hash",
            "model identity lookup slot",
        )?;
        charge_identity_found(
            query,
            self.text_work,
            "model identity lookup collision",
            "model identity lookup comparison",
        )?;
        Ok(self.surface)
    }

    pub(crate) fn procedural<P: IndexQuery>(
        &self,
        query: &P,
    ) -> Result<Option<&'ir ProceduralSurface>, P::Error> {
        let operation = "model procedural surface query";
        charge_identity_start(query, self.text_work, operation, operation)?;
        if self.procedural.is_some() {
            charge_identity_found(query, self.text_work, operation, operation)?;
        }
        Ok(self.procedural)
    }
}

impl<'ir> ModelIndex<'ir> {
    pub(crate) fn resolve_surface(&self, identity: &str) -> Option<SurfaceLookup<'ir>> {
        Some(SurfaceLookup {
            surface: self.surfaces(identity, StandardIndex)?,
            procedural: self.procedural_surface_for_surface(identity, StandardIndex),
            text_work: identity_text_work(identity),
        })
    }
}

/// Procedural constructions by identity and by the carrier they own.
struct ProceduralLookups<'a> {
    surface_by_surface: BorrowedIdentityIndex<'a, &'a ProceduralSurface>,
    surfaces_by_id: BorrowedIdentityIndex<'a, &'a ProceduralSurface>,
    curves_by_curve: BorrowedIdentityIndex<'a, Vec<&'a ProceduralCurve>>,
}

impl<'a> ProceduralLookups<'a> {
    fn build(ir: &'a CadIr) -> Self {
        let mut surface_by_surface =
            BorrowedIdentityIndex::with_capacity(ir.geometry.procedural_surfaces.len());
        let mut curves_by_curve =
            BorrowedIdentityIndex::with_capacity(ir.geometry.procedural_curves.len());
        let mut surfaces_by_id =
            BorrowedIdentityIndex::with_capacity(ir.geometry.procedural_surfaces.len());
        for procedural in &ir.geometry.procedural_surfaces {
            surfaces_by_id.entry(procedural.id.as_str(), || procedural);
        }
        let mut curves_by_id =
            BorrowedIdentityIndex::with_capacity(ir.geometry.procedural_curves.len());
        for procedural in &ir.geometry.procedural_curves {
            curves_by_id.entry(procedural.id.as_str(), || procedural);
        }
        for carrier in &ir.geometry.surfaces {
            if let Some(construction) = carrier.geometry.procedural_construction() {
                if let Some(&procedural) = surfaces_by_id.slots.get(construction.as_str()) {
                    *surface_by_surface.entry(carrier.id.as_str(), || procedural) = procedural;
                }
            }
        }
        for carrier in &ir.geometry.curves {
            if let Some(construction) = carrier.geometry.procedural_construction() {
                if let Some(&procedural) = curves_by_id.slots.get(construction.as_str()) {
                    curves_by_curve
                        .entry(carrier.id.as_str(), Vec::new)
                        .push(procedural);
                }
            }
        }
        Self {
            surface_by_surface,
            surfaces_by_id,
            curves_by_curve,
        }
    }
}

fn merge_curve_use<'a>(
    hulls: &mut HashMap<&'a str, Option<[f64; 2]>, FastBuildHasher>,
    curve: &'a str,
    range: Option<[f64; 2]>,
) {
    hulls
        .entry(curve)
        .and_modify(|hull| {
            *hull = match (*hull, range) {
                (Some(a), Some(b)) => Some([a[0].min(b[0]).min(b[1]), a[1].max(b[0]).max(b[1])]),
                _ => None,
            };
        })
        .or_insert_with(|| range.map(|r| [r[0].min(r[1]), r[0].max(r[1])]));
}

#[cfg(test)]
mod tests {
    use super::ModelIndex;
    use crate::document::CadIr;
    use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use crate::geometry::{ProceduralSurface, Surface};
    use crate::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use crate::{NativeNamespace, NativeRecord};

    use serde_json::Map;

    #[test]
    fn repeated_borrowed_identity_keeps_the_first_value() {
        let first = String::from("test:native:record#same");
        let repeated = first.clone();
        let calls = std::cell::Cell::new(0);
        let mut index = super::BorrowedIdentityIndex::new();
        for identity in [&first, &repeated] {
            assert_eq!(
                *index.entry(identity, || {
                    calls.set(calls.get() + 1);
                    calls.get()
                }),
                1
            );
        }
        assert_eq!(calls.get(), 1);
        assert_eq!(index.identities().count(), 1);
        assert_eq!(
            index
                .get(&repeated, &super::StandardIndex, "test identity lookup")
                .unwrap(),
            Some(&1)
        );
        assert!(index
            .get(
                "test:native:record#missing",
                &super::StandardIndex,
                "test identity lookup"
            )
            .unwrap()
            .is_none());
    }

    #[test]
    fn an_evaluation_lookup_takes_the_same_work_for_every_record_ordinal() {
        use crate::eval::admission::EvaluationAdmission;
        use crate::eval::EvaluationFailure;
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, WorkBudget};

        let mut ir = CadIr::empty();
        let identities = ["test:model:surface#1", "test:model:surface#1000001"];
        for identity in identities {
            ir.geometry.surfaces.push(Surface {
                id: crate::ids::SurfaceId::mint(identity.to_string()).expect("valid identity"),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                    crate::geometry::analytic::PlaneSurface::try_new(
                        crate::math::Point3::new(0.0, 0.0, 0.0),
                        crate::math::Vector3::new(0.0, 0.0, 1.0),
                        crate::math::Vector3::new(1.0, 0.0, 0.0),
                    )
                    .unwrap(),
                )),
                source_object: None,
            });
        }
        let model = ModelIndex::new_model_only(&ir);
        let mut borrowed = super::BorrowedIdentityIndex::new();
        for identity in identities {
            borrowed.entry(identity, || ());
        }
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let work = |identity: &str| {
            let parent = WorkBudget::new(1024);
            let found: Result<bool, EvaluationFailure<()>> = EvaluationAdmission::Decode(&ctx)
                .within_work_slice(&parent, |admission| {
                    let surface = model.surfaces(identity, admission)?.is_some();
                    let borrowed = borrowed
                        .get(identity, &admission, "test identity lookup")?
                        .is_some();
                    Ok(surface && borrowed)
                });
            assert_eq!(found, Ok(true));
            parent.consumed()
        };
        assert_eq!(work(identities[0]), work(identities[1]));
        assert!(ctx.finish_session().is_ok());
    }

    #[test]
    fn a_trailing_digit_run_past_the_ordinal_bound_is_charged_per_digit() {
        let prefix = "test:model:surface#";
        let bounded = format!("{prefix}{}", "9".repeat(super::ORDINAL_DIGITS));
        assert_eq!(super::identity_text_work(&bounded), prefix.len() + 1);
        let long = format!("{prefix}{}", "9".repeat(4096));
        assert_eq!(
            super::identity_text_work(&long),
            long.len() - super::ORDINAL_DIGITS + 1
        );
        assert_eq!(
            super::identity_text_work("digits:only"),
            "digits:only".len()
        );
    }

    #[test]
    fn distinct_borrowed_identities_are_each_indexed() {
        let identities = (0..1_000)
            .map(|index| format!("test:native:record#{index}"))
            .collect::<Vec<_>>();
        let mut index = super::BorrowedIdentityIndex::new();
        for identity in &identities {
            index.entry(identity, || ());
        }
        assert_eq!(index.identities().count(), identities.len());
        for identity in [&identities[0], &identities[999]] {
            assert!(index
                .get(identity, &super::StandardIndex, "test identity lookup")
                .unwrap()
                .is_some());
        }
    }

    macro_rules! procedural_surface {
        (
            id: $id:expr,
            definition: $definition:expr,
            cache_fit_tolerance: $cache_fit_tolerance:expr,
            record_bounds: $record_bounds:expr $(,)?
        ) => {{
            let mut definition = $definition;
            definition
                .set_legacy_cache($cache_fit_tolerance.map(|value: f64| {
                    crate::geometry::legacy_cache::LegacyCache::try_new(value)
                        .expect("admissible fit tolerance fixture")
                }))
                .expect("valid procedural surface cache fixture");
            ProceduralSurface::new($id, definition, $record_bounds)
        }};
    }

    #[test]
    fn model_only_index_excludes_native_identity_universe() {
        let mut ir = CadIr::empty();
        let native_id = "test:fixture:native#0";
        let mut namespace = NativeNamespace::default();
        namespace.arenas_mut().insert(
            cadmpeg_core::nonblank_literal!("records"),
            vec![NativeRecord::new(
                crate::ids::Identity::new(native_id).expect("valid identity"),
                Map::new(),
            )
            .expect("valid native identity")],
        );
        ir.native.0.insert(crate::codec_id!("test"), namespace);
        let model_id = "test:fixture:model#0";
        ir.geometry.points.push(crate::topology::Point::new(
            crate::ids::PointId::mint(model_id).unwrap(),
            crate::units::FinitePoint3::ZERO,
            None,
        ));

        let full = ModelIndex::build(&ir);
        let model_only = ModelIndex::new_model_only(&ir);

        assert!(full.contains(native_id, crate::index::StandardIndex));
        assert!(full.contains(model_id, crate::index::StandardIndex));
        assert!(!model_only.contains(native_id, crate::index::StandardIndex));
        assert!(model_only.contains(model_id, crate::index::StandardIndex));
        assert!(!model_only
            .identities(crate::index::StandardIndex)
            .any(|identity| identity == native_id));
    }

    #[test]
    fn a_sharded_identity_universe_answers_as_one_shard_does() {
        let native_record = |id: &str| {
            NativeRecord::new(
                crate::ids::Identity::new(id).expect("valid identity"),
                Map::new(),
            )
            .expect("valid native identity")
        };
        let points: Vec<String> = (0..200)
            .map(|at| format!("test:fixture:point#{at}"))
            .collect();
        let natives: Vec<String> = (0..50)
            .map(|at| format!("test:fixture:native#{at}"))
            .collect();
        let staged = [
            "test:fixture:staged#7",
            "test:fixture:staged",
            natives[3].as_str(),
        ];
        let mut ir = CadIr::empty();
        for point in &points {
            ir.geometry.points.push(crate::topology::Point::new(
                crate::ids::PointId::mint(point.as_str()).unwrap(),
                crate::units::FinitePoint3::ZERO,
                None,
            ));
        }
        let mut namespace = NativeNamespace::default();
        namespace.arenas_mut().insert(
            cadmpeg_core::nonblank_literal!("records"),
            natives.iter().map(|id| native_record(id)).collect(),
        );
        ir.native.0.insert(crate::codec_id!("test"), namespace);
        let queried = || {
            points
                .iter()
                .chain(&natives)
                .map(String::as_str)
                .chain(staged)
                .chain(["test:fixture:point#200", ""])
        };
        let agree = |ir: &CadIr, distinct: bool| {
            let index = ModelIndex::with_additional_native_identities(ir, staged);
            let one = index.build_identity_universe(1);
            for count in 2..=super::UNIVERSE_SHARDS {
                let sharded = index.build_identity_universe(count);
                assert_eq!(sharded.distinct, distinct);
                assert_eq!(
                    sharded
                        .shards
                        .iter()
                        .map(|shard| shard.identities().count())
                        .sum::<usize>(),
                    one.shards[0].identities().count()
                );
                for identity in queried() {
                    let owner = |universe: &super::IdentityUniverse<'_>| {
                        universe
                            .owner(identity)
                            .map(|owner| (owner.native, owner.kind))
                    };
                    assert_eq!(owner(&sharded), owner(&one), "{identity}");
                }
            }
            assert_eq!(one.distinct, distinct);
        };
        agree(&ir, true);
        ir.native
            .namespace_any_mut(crate::codec_id!("test"))
            .arenas_mut()
            .get_mut("records")
            .unwrap()
            .push(native_record(&points[11]));
        agree(&ir, false);
    }

    #[test]
    fn identity_universe_tracks_native_owners_and_entity_distinctness() {
        let native_record = |id: &str| {
            NativeRecord::new(
                crate::ids::Identity::new(id).expect("valid identity"),
                Map::new(),
            )
            .expect("valid native identity")
        };
        let model_id = "test:fixture:point#0";
        let native_id = "test:fixture:native#0";
        let staged_id = "test:fixture:staged#0";
        let mut ir = CadIr::empty();
        ir.geometry.points.push(crate::topology::Point::new(
            crate::ids::PointId::mint(model_id).unwrap(),
            crate::units::FinitePoint3::ZERO,
            None,
        ));
        let mut namespace = NativeNamespace::default();
        namespace.arenas_mut().insert(
            cadmpeg_core::nonblank_literal!("records"),
            vec![native_record(native_id)],
        );
        ir.native.0.insert(crate::codec_id!("test"), namespace);

        let index = ModelIndex::with_additional_native_identities(&ir, [staged_id, native_id]);
        assert!(index.entity_identities_distinct());
        assert!(index.native_record_owns(native_id));
        assert!(!index.native_record_owns(model_id));
        assert!(!index.native_record_owns(staged_id));
        assert_eq!(
            index.neutral_kind(model_id),
            Some(crate::schema::EntityKind::Point)
        );
        assert_eq!(index.neutral_kind(native_id), None);
        assert_eq!(index.neutral_kind(staged_id), None);
        assert!(index.contains(staged_id, crate::index::StandardIndex));
        let model_only = ModelIndex::new_model_only(&ir);
        assert!(!model_only.entity_identities_distinct());
        assert!(!model_only.native_record_owns(native_id));

        ir.native
            .namespace_any_mut(crate::codec_id!("test"))
            .arenas_mut()
            .get_mut("records")
            .unwrap()
            .push(native_record(model_id));
        let index = ModelIndex::build(&ir);
        assert!(!index.entity_identities_distinct());
        assert!(index.native_record_owns(model_id));
        assert_eq!(
            index.neutral_kind(model_id),
            Some(crate::schema::EntityKind::Point)
        );
    }

    #[test]
    fn procedural_carrier_index_follows_the_owning_geometry() {
        let mut ir = CadIr::empty();
        let exact_surface = crate::ids::SurfaceId::mint("test:model:surface#exact".to_string())
            .expect("valid identity");
        let exact_construction =
            crate::ids::ProceduralSurfaceId::mint("test:model:procedural#exact")
                .expect("valid identity");
        ir.geometry.surfaces.push(Surface {
            id: exact_surface.clone(),
            geometry: SurfaceGeometry::Procedural {
                construction: exact_construction.clone(),
                cache: None,
            },
            source_object: None,
        });
        ir.geometry.procedural_surfaces.push(procedural_surface! {
            id: exact_construction.clone(),
            definition: ProceduralSurfaceDefinition::Unknown { record: None, cache: None },
            cache_fit_tolerance: None,
            record_bounds: None,
        });

        let cached_surface = crate::ids::SurfaceId::mint("test:model:surface#cached".to_string())
            .expect("valid identity");
        ir.geometry.surfaces.push(Surface {
            id: cached_surface.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                crate::geometry::analytic::PlaneSurface::try_new(
                    crate::math::Point3::new(0.0, 0.0, 0.0),
                    crate::math::Vector3::new(0.0, 0.0, 1.0),
                    crate::math::Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
            )),
            source_object: None,
        });
        ir.geometry
            .add_procedural_surface(&cached_surface, procedural_surface! {
                    id: crate::ids::ProceduralSurfaceId::mint("test:model:procedural#cached").expect("valid identity"),
                    definition: ProceduralSurfaceDefinition::Unknown { record: None, cache: None },
                    cache_fit_tolerance: Some(0.01),
                    record_bounds: None,
                }).unwrap()
            ;

        let index = ModelIndex::new_model_only(&ir);
        assert_eq!(
            index
                .procedural_surface_for_surface(exact_surface.as_str(), crate::index::StandardIndex)
                .map(|surface| surface.id.as_str()),
            Some("test:model:procedural#exact")
        );
        assert_eq!(
            index
                .procedural_surface_for_surface(
                    cached_surface.as_str(),
                    crate::index::StandardIndex
                )
                .map(|surface| surface.id.as_str()),
            Some("test:model:procedural#cached")
        );

        assert!(ir
            .geometry
            .add_procedural_surface(&cached_surface, procedural_surface! {
                    id: crate::ids::ProceduralSurfaceId::mint("test:model:procedural#cached-duplicate").expect("valid identity"),
                    definition: ProceduralSurfaceDefinition::Unknown { record: None, cache: None },
                    cache_fit_tolerance: Some(0.02),
                    record_bounds: None,
                })
            .is_err());
    }

    #[test]
    fn duplicate_identity_lookup_returns_the_last_entity() {
        let mut ir = CadIr::empty();
        let id = crate::ids::PointId::mint("test:model:point#duplicate").unwrap();
        for position in [
            crate::units::FinitePoint3::ZERO,
            crate::units::FinitePoint3::new(crate::math::Point3::new(1.0, 0.0, 0.0)).unwrap(),
        ] {
            ir.geometry
                .points
                .push(crate::topology::Point::new(id.clone(), position, None));
        }
        let index = ModelIndex::new_model_only(&ir);
        let found = index
            .points(id.as_str(), crate::index::StandardIndex)
            .unwrap();
        assert_eq!(found.id, id);
        assert_eq!(
            found.position().get(),
            crate::math::Point3::new(1.0, 0.0, 0.0)
        );
    }

    #[test]
    fn warm_geometry_matches_lazy_lookups_on_large_model() {
        use crate::geometry::analytic::LineCurve;
        use crate::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
        use crate::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
        use crate::geometry::procedural_curves::ProceduralCurveDefinition;
        use crate::geometry::{Curve, CurveGeometry, ProceduralCurve};
        use crate::ids::{
            CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, ProceduralCurveId,
            ProceduralSurfaceId, RegionId, ShellId, SurfaceId, VertexId,
        };
        use crate::math::{Point2, Point3, Vector3};
        use crate::topology::{
            Coedge, Edge, EdgeCarrier, Face, FaceLoops, Loop, LoopBoundary, LoopRing, Point,
            Region, Sense, Shell, Vertex,
        };
        use crate::units::{FinitePoint3, UnitVector3};

        let mut ir = CadIr::empty();
        let region_id = RegionId::mint("test:model:region#0").unwrap();
        let body_id = crate::ids::BodyId::mint("test:model:body#0").unwrap();
        let shell_id = ShellId::mint("test:model:shell#0").unwrap();
        ir.geometry.regions.push(Region::new(
            region_id.clone(),
            body_id,
            vec![shell_id.clone()],
        ));
        ir.geometry
            .shells
            .push(Shell::new(shell_id.clone(), region_id));

        let unit_dir = UnitVector3::normalized(Vector3::new(1.0, 0.0, 0.0)).unwrap();
        let plane = SolvedSurfaceGeometry::Nurbs(
            NurbsSurface::new(
                NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                NurbsPoleGrid::Polynomial {
                    rows: vec![
                        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                        vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
                    ],
                },
                false,
            )
            .unwrap(),
        );
        for i in 0..1_000_usize {
            let pid = PointId::mint(format!("test:model:point#{i}")).unwrap();
            let vid = VertexId::mint(format!("test:model:vertex#{i}")).unwrap();
            let cid = CurveId::mint(format!("test:model:curve#{i}")).unwrap();
            let eid = EdgeId::mint(format!("test:model:edge#{i}")).unwrap();
            let ceid = CoedgeId::mint(format!("test:model:coedge#{i}")).unwrap();
            let lid = LoopId::mint(format!("test:model:loop#{i}")).unwrap();
            let fid = FaceId::mint(format!("test:model:face#{i}")).unwrap();
            let sid = SurfaceId::mint(format!("test:model:surface#{i}")).unwrap();
            let pcid = PcurveId::mint(format!("test:model:pcurve#{i}")).unwrap();

            ir.geometry
                .points
                .push(Point::new(pid.clone(), FinitePoint3::ZERO, None));
            ir.geometry.vertices.push(Vertex {
                id: vid,
                point: pid,
                tolerance: None,
            });
            ir.geometry.curves.push(Curve {
                id: cid.clone(),
                geometry: CurveGeometry::Solved(crate::geometry::SolvedCurveGeometry::Line(
                    LineCurve::new(FinitePoint3::ZERO, unit_dir),
                )),
                parameter_range: None,
                source_object: None,
            });
            ir.geometry.edges.push(Edge {
                id: eid.clone(),
                carrier: EdgeCarrier::unbounded(Some(cid)),
                ends: None,
                tolerance: None,
            });
            ir.geometry.coedges.push(Coedge {
                id: ceid.clone(),
                owner_loop: lid.clone(),
                edge: eid,
                radial_next: ceid.clone(),
                sense: Sense::Forward,
                pcurves: Vec::new(),
                use_curve: None,
            });
            ir.geometry.loops.push(Loop {
                id: lid.clone(),
                face: fid.clone(),
                boundary: LoopBoundary::Ring(LoopRing::new(vec![ceid], Vec::new()).unwrap()),
            });
            ir.geometry.surfaces.push(Surface {
                id: sid.clone(),
                geometry: SurfaceGeometry::Solved(plane.clone()),
                source_object: None,
            });
            ir.geometry.faces.push(Face {
                id: fid,
                shell: shell_id.clone(),
                surface: sid,
                sense: Sense::Forward,
                loops: FaceLoops::unspecified(vec![lid]),
                name: None,
                color: None,
                tolerance: None,
            });
            ir.geometry.pcurves.push(Pcurve {
                id: pcid,
                geometry: PcurveGeometry::Line(
                    LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)).unwrap(),
                ),
                metadata: PcurveMetadata::default(),
            });
        }
        let proc_surf_id = ProceduralSurfaceId::mint("test:model:proc_surf#0").unwrap();
        let proc_surf_owner = ir.geometry.surfaces[0].id.clone();
        ir.geometry
            .add_procedural_surface(
                &proc_surf_owner,
                ProceduralSurface::new(
                    proc_surf_id,
                    ProceduralSurfaceDefinition::Unknown {
                        record: None,
                        cache: None,
                    },
                    None,
                ),
            )
            .unwrap();
        let proc_curve_id = ProceduralCurveId::mint("test:model:proc_curve#0").unwrap();
        let proc_curve_owner = ir.geometry.curves[0].id.clone();
        ir.geometry
            .add_procedural_curve(
                &proc_curve_owner,
                ProceduralCurve::new(
                    proc_curve_id,
                    ProceduralCurveDefinition::Unknown {
                        native_kind: None,
                        record: None,
                        cache: None,
                    },
                ),
            )
            .unwrap();

        let lazy = ModelIndex::new_model_only(&ir);
        let warmed = ModelIndex::new_model_only(&ir);
        warmed.warm_geometry_with_workers(8);

        for sample in [0_usize, 123, 500, 999] {
            let pt = format!("test:model:point#{sample}");
            let vt = format!("test:model:vertex#{sample}");
            let cr = format!("test:model:curve#{sample}");
            let ed = format!("test:model:edge#{sample}");
            let ce = format!("test:model:coedge#{sample}");
            let lp = format!("test:model:loop#{sample}");
            let fc = format!("test:model:face#{sample}");
            let sf = format!("test:model:surface#{sample}");
            let pc = format!("test:model:pcurve#{sample}");
            assert_eq!(
                warmed.points(&pt, super::StandardIndex).map(|r| &r.id),
                lazy.points(&pt, super::StandardIndex).map(|r| &r.id)
            );
            assert_eq!(
                warmed.vertices(&vt, super::StandardIndex).map(|r| &r.id),
                lazy.vertices(&vt, super::StandardIndex).map(|r| &r.id)
            );
            assert_eq!(
                warmed.curves(&cr, super::StandardIndex).map(|r| &r.id),
                lazy.curves(&cr, super::StandardIndex).map(|r| &r.id)
            );
            assert_eq!(
                warmed.edges(&ed, super::StandardIndex).map(|r| &r.id),
                lazy.edges(&ed, super::StandardIndex).map(|r| &r.id)
            );
            assert_eq!(
                warmed.coedges(&ce, super::StandardIndex).map(|r| &r.id),
                lazy.coedges(&ce, super::StandardIndex).map(|r| &r.id)
            );
            assert_eq!(
                warmed.loops(&lp, super::StandardIndex).map(|r| &r.id),
                lazy.loops(&lp, super::StandardIndex).map(|r| &r.id)
            );
            assert_eq!(
                warmed.faces(&fc, super::StandardIndex).map(|r| &r.id),
                lazy.faces(&fc, super::StandardIndex).map(|r| &r.id)
            );
            assert_eq!(
                warmed.surfaces(&sf, super::StandardIndex).map(|r| &r.id),
                lazy.surfaces(&sf, super::StandardIndex).map(|r| &r.id)
            );
            assert_eq!(
                warmed.pcurves(&pc, super::StandardIndex).map(|r| &r.id),
                lazy.pcurves(&pc, super::StandardIndex).map(|r| &r.id)
            );
        }
        assert_eq!(
            warmed
                .procedural_surface_for_surface(proc_surf_owner.as_str(), super::StandardIndex)
                .map(|s| &s.id),
            lazy.procedural_surface_for_surface(proc_surf_owner.as_str(), super::StandardIndex)
                .map(|s| &s.id)
        );
        assert_eq!(
            warmed
                .procedural_curves_for_curve(proc_curve_owner.as_str(), super::StandardIndex)
                .map(|cs| cs.iter().map(|c| &c.id).collect::<Vec<_>>()),
            lazy.procedural_curves_for_curve(proc_curve_owner.as_str(), super::StandardIndex)
                .map(|cs| cs.iter().map(|c| &c.id).collect::<Vec<_>>())
        );
        assert_eq!(
            warmed.child_lists().stated_shell_faces(&shell_id).len(),
            lazy.child_lists().stated_shell_faces(&shell_id).len()
        );
    }
}
