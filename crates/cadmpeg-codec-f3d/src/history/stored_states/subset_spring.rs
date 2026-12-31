// SPDX-License-Identifier: Apache-2.0
//! Per-owner incremental subset localization, `AdmitsTracker`, and complete ordered
//! post-retention `geometry_admission` state.
//!
//! Responsibilities:
//! 1. **Per-owner incremental subset localization** under `FullPatch` logical mode:
//!    computes `shift = if *subset.sense() { -first } else { last }` (handling
//!    reversed `[0, 2]` subsets where `first == 0, shift = +2`) and re-localizes ONLY the
//!    owning curve and its incident edges/coedges from raw pre-localization rows.
//! 2. **Procedural carrier admission validation (`AdmitsTracker`)**: rejects duplicate
//!    procedural construction IDs, multi-owner carriers, and carriers stating a construction
//!    owned by another carrier.
//! 3. **Ordered post-retention admission (`RetentionAdmissionState`)**:
//!    - Sub-stage 1 (`project_edges`): explicit reverse deps **`Point -> Vertex -> Edge`** +
//!      `Edge.tolerance`, `Vertex.tolerance`, global `linear` tolerance, localized `LineCurve`,
//!      and raw pre-admission `Edge.param_range`. Invalidates ONLY affected retained edges and
//!      recomputes via `geometry_admission::compute_edge_projection`.
//!    - Sub-stage 2 (`support_notes`): per-retained-procedural-curve `support_notes`.
//!    - Sub-stage 3 (`spring_supports`, `cache_first`): ALWAYS evaluated from RAW pre-admission
//!      spring definition, keyed by unique-owner status + owning `Curve` + post-`project_edges`
//!      / post-subset `curve_use_hull` + support `Surface`s + `ProceduralSurface` rows + fit tol
//!      + surface-eval reached rows + support `Pcurve`s, replaying `DecodeTrace` on cache hit.
//!    - Emits `Note`s strictly in baseline order:
//!      **all edge notes -> all support notes -> all spring replacements**, source by source.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use cadmpeg_asm::brep::incremental::OrderKey;
#[cfg(test)]
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, DecodeTrace};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_ir::brep::ProceduralOwners;
#[cfg(test)]
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::curve_payloads::SpringCurvePayload;
use cadmpeg_ir::geometry::pcurve::Pcurve;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry, Surface,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    CoedgeId, CurveId, EdgeId, PcurveId, PointId, ProceduralCurveId, ProceduralSurfaceId,
    SurfaceId, VertexId,
};
use cadmpeg_ir::index::ModelIndex;
#[cfg(test)]
use cadmpeg_ir::native::unknown::UnknownRecord;
use cadmpeg_ir::scalar::{IncreasingParameterInterval, ParameterInterval};
#[cfg(test)]
use cadmpeg_ir::schema::rewrite::typed::IdentityMap;
use cadmpeg_ir::schema::rewrite::typed::RewriteIdentities;
use cadmpeg_ir::topology::{Coedge, Edge, EdgeCarrier, Point, Vertex};
use cadmpeg_ir::units::Tolerances;

use crate::geometry_admission::{self, Note, Projection};

// ---------------------------------------------------------------------------
// 1. Per-owner subset localization helpers (`cadmpeg-asm/src/brep/subsets.rs`)
// ---------------------------------------------------------------------------

/// Computes the exact CADIR local-parameter shift for a `Subset` procedural curve.
///
/// Reversed subsets such as `[0, 2]` with `sense == false` produce `shift = +last = +2.0`
/// (never `-first`).
#[inline]
pub(crate) fn subset_shift(procedural: &ProceduralCurve) -> Option<f64> {
    let ProceduralCurveDefinition::Subset(subset) = procedural.definition() else {
        return None;
    };
    let [first, last] = subset.parameter_range().endpoints();
    Some(if *subset.sense() { -first } else { last })
}

fn shift_interval([start, end]: [f64; 2], shift: f64) -> Result<ParameterInterval, CodecError> {
    ParameterInterval::new([start + shift, end + shift]).map_err(CodecError::malformed)
}

pub(crate) fn localize_curve_with_shift(raw: &Curve, shift: f64) -> Result<Curve, CodecError> {
    let mut curve = raw.clone();
    let nurbs = match &mut curve.geometry {
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(cache))
        | CurveGeometry::Procedural {
            cache: Some(SolvedCurveGeometry::Nurbs(cache)),
            ..
        } => Some(cache),
        _ => None,
    };
    if let Some(cache) = nurbs {
        cache
            .edit_knots(|knots| knots.iter_mut().for_each(|knot| *knot += shift))
            .map_err(|error| {
                CodecError::malformed(format_args!("subset curve {}: {error}", curve.id))
            })?;
    }
    if let Some(range) = curve.parameter_range {
        curve.parameter_range =
            IncreasingParameterInterval::new(shift_interval(range.endpoints(), shift)?.endpoints());
    }
    Ok(curve)
}

pub(crate) fn localize_edge_with_shift(raw: &Edge, shift: f64) -> Result<Edge, CodecError> {
    let mut edge = raw.clone();
    if let Some(range) = edge.param_range() {
        edge.set_param_range(Some(shift_interval(range.get(), shift)?));
    }
    Ok(edge)
}

pub(crate) fn localize_coedge_with_shift(raw: &Coedge, shift: f64) -> Result<Coedge, CodecError> {
    let mut coedge = raw.clone();
    if let Some(use_curve) = coedge.use_curve.as_mut() {
        use_curve.parameter_range = shift_interval(use_curve.parameter_range.endpoints(), shift)?;
    }
    Ok(coedge)
}

// ---------------------------------------------------------------------------
// 2. Clean `AdmitsTracker` rejecting duplicate / conflicting procedural records
// ---------------------------------------------------------------------------

/// Typed conflict reported by [`AdmitsTracker::validate`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AdmitsConflict {
    DuplicateProceduralCurve(String),
    DuplicateProceduralSurface(String),
    DuplicateCurveOwner {
        construction: String,
        owner: String,
    },
    DuplicateSurfaceOwner {
        construction: String,
        owner: String,
    },
    ConflictingCurveCarrier {
        construction: String,
        expected_owner: String,
    },
    ConflictingSurfaceCarrier {
        construction: String,
        expected_owner: String,
    },
}

impl fmt::Display for AdmitsConflict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateProceduralCurve(id) => {
                write!(f, "duplicate procedural curve construction id {id}")
            }
            Self::DuplicateProceduralSurface(id) => {
                write!(f, "duplicate procedural surface construction id {id}")
            }
            Self::DuplicateCurveOwner {
                construction,
                owner,
            } => write!(
                f,
                "procedural curve {construction} claims owner {owner}, which already owns another procedural curve"
            ),
            Self::DuplicateSurfaceOwner {
                construction,
                owner,
            } => write!(
                f,
                "procedural surface {construction} claims owner {owner}, which already owns another procedural surface"
            ),
            Self::ConflictingCurveCarrier {
                construction,
                expected_owner,
            } => write!(
                f,
                "procedural curve construction {construction} is stated by another carrier (expected {expected_owner})"
            ),
            Self::ConflictingSurfaceCarrier {
                construction,
                expected_owner,
            } => write!(
                f,
                "procedural surface construction {construction} is stated by another carrier (expected {expected_owner})"
            ),
        }
    }
}

impl std::error::Error for AdmitsConflict {}

impl From<AdmitsConflict> for CodecError {
    fn from(conflict: AdmitsConflict) -> Self {
        Self::malformed(conflict.to_string())
    }
}

#[derive(Clone, Debug)]
enum StatedCarriers {
    One(Box<str>),
    Many(Vec<Box<str>>),
}

#[derive(Clone, Debug, Default)]
struct CarrierAdmits {
    /// `construction_id` -> carrier id(s) currently stating that construction
    stated: FastMap<Box<str>, StatedCarriers>,
    /// `construction_id` -> owning carrier id(s) claiming this procedural record
    proc_owners: FastMap<Box<str>, StatedCarriers>,
    /// `owner_carrier_id` -> count of retained procedural records owned by this carrier
    owner_counts: FastMap<Box<str>, u32>,
    /// Number of construction IDs currently duplicated (`proc_owners[id]` has `>= 2` entries).
    proc_dups: usize,
    /// Number of owner carriers currently claimed by `>= 2` procedural records.
    owner_dups: usize,
    /// Number of uniquely owned procedural constructions whose stated carrier(s) conflict.
    carrier_conflicts: usize,
}

impl CarrierAdmits {
    fn is_conflicting(&self, construction: &str) -> bool {
        let Some(StatedCarriers::One(expected)) = self.proc_owners.get(construction) else {
            return false;
        };
        !self.stated_matches(construction, expected)
    }

    fn bump_usize(slot: &mut usize, add: bool) {
        let next = if add {
            slot.checked_add(1_usize)
        } else {
            slot.checked_sub(1_usize)
        };
        assert!(next.is_some(), "admission counter overflow");
        if let Some(next) = next {
            *slot = next;
        }
    }

    fn update_conflict(&mut self, before: bool, construction: &str) {
        let after = self.is_conflicting(construction);
        match (before, after) {
            (false, true) => Self::bump_usize(&mut self.carrier_conflicts, true),
            (true, false) => {
                if let Some(next) = self.carrier_conflicts.checked_sub(1_usize) {
                    self.carrier_conflicts = next;
                }
            }
            _ => {}
        }
    }

    fn add_stated(&mut self, construction: &str, carrier: &str) {
        let before = self.is_conflicting(construction);
        if let Some(entry) = self.stated.get_mut(construction) {
            match entry {
                StatedCarriers::One(first) => {
                    let first = first.clone();
                    *entry = StatedCarriers::Many(vec![first, carrier.into()]);
                }
                StatedCarriers::Many(list) => {
                    list.push(carrier.into());
                }
            }
        } else {
            self.stated
                .insert(construction.into(), StatedCarriers::One(carrier.into()));
        }
        self.update_conflict(before, construction);
    }

    fn remove_stated(&mut self, construction: &str, carrier: &str) {
        let before = self.is_conflicting(construction);
        let Some(entry) = self.stated.get_mut(construction) else {
            return;
        };
        match entry {
            StatedCarriers::One(first) => {
                if first.as_ref() == carrier {
                    self.stated.remove(construction);
                }
            }
            StatedCarriers::Many(list) => {
                if let Some(pos) = list.iter().position(|id| id.as_ref() == carrier) {
                    list.swap_remove(pos);
                }
                if list.len() == 1 {
                    let only = list.swap_remove(0);
                    *entry = StatedCarriers::One(only);
                } else if list.is_empty() {
                    self.stated.remove(construction);
                }
            }
        }
        self.update_conflict(before, construction);
    }

    fn add_proc(&mut self, construction: &str, owner: &str) {
        let before = self.is_conflicting(construction);
        if let Some(entry) = self.proc_owners.get_mut(construction) {
            match entry {
                StatedCarriers::One(first) => {
                    let first = first.clone();
                    *entry = StatedCarriers::Many(vec![first, owner.into()]);
                    Self::bump_usize(&mut self.proc_dups, true);
                }
                StatedCarriers::Many(list) => {
                    list.push(owner.into());
                }
            }
        } else {
            self.proc_owners
                .insert(construction.into(), StatedCarriers::One(owner.into()));
        }
        self.update_conflict(before, construction);

        let owner_count = self.owner_counts.entry(owner.into()).or_default();
        let next_owner = owner_count.checked_add(1_u32);
        assert!(next_owner.is_some(), "owner count overflow");
        if let Some(next_owner) = next_owner {
            *owner_count = next_owner;
            if next_owner == 2 {
                Self::bump_usize(&mut self.owner_dups, true);
            }
        }
    }

    fn remove_proc(&mut self, construction: &str, owner: &str) {
        let before = self.is_conflicting(construction);
        if let Some(entry) = self.proc_owners.get_mut(construction) {
            match entry {
                StatedCarriers::One(first) => {
                    if first.as_ref() == owner {
                        self.proc_owners.remove(construction);
                    }
                }
                StatedCarriers::Many(list) => {
                    if let Some(pos) = list.iter().position(|id| id.as_ref() == owner) {
                        list.swap_remove(pos);
                    }
                    if list.len() == 1 {
                        let only = list.swap_remove(0);
                        *entry = StatedCarriers::One(only);
                        if let Some(next) = self.proc_dups.checked_sub(1) {
                            self.proc_dups = next;
                        }
                    } else if list.is_empty() {
                        self.proc_owners.remove(construction);
                        if let Some(next) = self.proc_dups.checked_sub(1) {
                            self.proc_dups = next;
                        }
                    }
                }
            }
        }
        self.update_conflict(before, construction);
        if let Some(owner_count) = self.owner_counts.get_mut(owner) {
            if *owner_count == 2 {
                Self::bump_usize(&mut self.owner_dups, false);
            }
            if let Some(next) = owner_count.checked_sub(1_u32) {
                *owner_count = next;
            }
            if *owner_count == 0 {
                self.owner_counts.remove(owner);
            }
        }
    }

    fn stated_matches(&self, construction: &str, expected_owner: &str) -> bool {
        match self.stated.get(construction) {
            None => true,
            Some(StatedCarriers::One(carrier)) => carrier.as_ref() == expected_owner,
            Some(StatedCarriers::Many(_)) => false,
        }
    }

    fn first_duplicate_proc(&self) -> Option<String> {
        self.proc_owners
            .iter()
            .filter(|(_, owners)| matches!(owners, StatedCarriers::Many(_)))
            .map(|(id, _)| id.as_ref().to_owned())
            .min()
    }

    fn first_duplicate_owner(&self) -> Option<(String, String)> {
        let owner = self
            .owner_counts
            .iter()
            .filter(|&(_, &count)| count >= 2)
            .map(|(id, _)| id.as_ref().to_owned())
            .min()?;
        let construction = self
            .proc_owners
            .iter()
            .filter(|(_, owners)| match owners {
                StatedCarriers::One(o) => o.as_ref() == owner.as_str(),
                StatedCarriers::Many(list) => list.iter().any(|o| o.as_ref() == owner.as_str()),
            })
            .map(|(c, _)| c.as_ref().to_owned())
            .min()
            .unwrap_or_default();
        Some((construction, owner))
    }

    fn first_carrier_conflict(&self) -> Option<(String, String)> {
        self.proc_owners
            .iter()
            .filter_map(|(construction, owners)| {
                let StatedCarriers::One(expected) = owners else {
                    return None;
                };
                (!self.stated_matches(construction, expected)).then(|| {
                    (
                        construction.as_ref().to_owned(),
                        expected.as_ref().to_owned(),
                    )
                })
            })
            .min()
    }
}

/// Tracks procedural curve and surface ownership invariants incrementally across
/// retained topology updates, rejecting duplicate constructions, multi-procedural
/// carriers, and conflicting carrier references.
#[derive(Clone, Debug, Default)]
pub(crate) struct AdmitsTracker {
    curves: CarrierAdmits,
    surfaces: CarrierAdmits,
}

impl AdmitsTracker {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn add_curve_carrier(&mut self, curve: &Curve) {
        if let Some(construction) = curve.geometry.procedural_construction() {
            self.curves
                .add_stated(construction.as_str(), curve.id.as_str());
        }
    }

    pub(crate) fn remove_curve_carrier(&mut self, curve: &Curve) {
        if let Some(construction) = curve.geometry.procedural_construction() {
            self.curves
                .remove_stated(construction.as_str(), curve.id.as_str());
        }
    }

    pub(crate) fn add_procedural_curve(&mut self, owner: &CurveId, procedural: &ProceduralCurve) {
        self.curves.add_proc(procedural.id.as_str(), owner.as_str());
    }

    pub(crate) fn remove_procedural_curve(
        &mut self,
        owner: &CurveId,
        procedural: &ProceduralCurve,
    ) {
        self.curves
            .remove_proc(procedural.id.as_str(), owner.as_str());
    }

    pub(crate) fn add_surface_carrier(&mut self, surface: &Surface) {
        if let Some(construction) = surface.geometry.procedural_construction() {
            self.surfaces
                .add_stated(construction.as_str(), surface.id.as_str());
        }
    }

    pub(crate) fn remove_surface_carrier(&mut self, surface: &Surface) {
        if let Some(construction) = surface.geometry.procedural_construction() {
            self.surfaces
                .remove_stated(construction.as_str(), surface.id.as_str());
        }
    }

    pub(crate) fn add_procedural_surface(
        &mut self,
        owner: &SurfaceId,
        procedural: &ProceduralSurface,
    ) {
        self.surfaces
            .add_proc(procedural.id.as_str(), owner.as_str());
    }

    pub(crate) fn remove_procedural_surface(
        &mut self,
        owner: &SurfaceId,
        procedural: &ProceduralSurface,
    ) {
        self.surfaces
            .remove_proc(procedural.id.as_str(), owner.as_str());
    }

    /// Validates that no duplicate procedural constructions, duplicate owners, or
    /// cross-carrier construction conflicts exist.
    pub(crate) fn validate(&self) -> Result<(), AdmitsConflict> {
        if self.curves.proc_dups != 0 {
            if let Some(id) = self.curves.first_duplicate_proc() {
                return Err(AdmitsConflict::DuplicateProceduralCurve(id));
            }
        }
        if self.surfaces.proc_dups != 0 {
            if let Some(id) = self.surfaces.first_duplicate_proc() {
                return Err(AdmitsConflict::DuplicateProceduralSurface(id));
            }
        }
        if self.curves.owner_dups != 0 {
            if let Some((construction, owner)) = self.curves.first_duplicate_owner() {
                return Err(AdmitsConflict::DuplicateCurveOwner {
                    construction,
                    owner,
                });
            }
        }
        if self.surfaces.owner_dups != 0 {
            if let Some((construction, owner)) = self.surfaces.first_duplicate_owner() {
                return Err(AdmitsConflict::DuplicateSurfaceOwner {
                    construction,
                    owner,
                });
            }
        }
        if self.curves.carrier_conflicts != 0 {
            if let Some((construction, expected_owner)) = self.curves.first_carrier_conflict() {
                return Err(AdmitsConflict::ConflictingCurveCarrier {
                    construction,
                    expected_owner,
                });
            }
        }
        if self.surfaces.carrier_conflicts != 0 {
            if let Some((construction, expected_owner)) = self.surfaces.first_carrier_conflict() {
                return Err(AdmitsConflict::ConflictingSurfaceCarrier {
                    construction,
                    expected_owner,
                });
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// 3. Ordered Post-Retention `RetentionAdmissionState`
// ---------------------------------------------------------------------------

fn bump_counter(slot: &mut u64) {
    if let Some(next) = slot.checked_add(1_u64) {
        *slot = next;
    }
}

/// Instrumentation counters for incremental subset localization and admission (`T13`, `T14`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct AdmissionCounters {
    pub(crate) subset_curve_localizations: u64,
    pub(crate) subset_edge_localizations: u64,
    pub(crate) subset_coedge_localizations: u64,
    pub(crate) edge_projections: u64,
    pub(crate) support_note_evals: u64,
    pub(crate) spring_evals: u64,
    pub(crate) spring_cache_hits: u64,
}

/// Output of one post-retention admission pass over retained rows.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AdmissionOutcome {
    /// Total count of projected line-edge endpoints across retained edges.
    pub(crate) projected_ends: usize,
    /// Notes in exact baseline order: all edge notes -> all support notes -> all spring notes.
    pub(crate) notes: Vec<Note>,
    /// Procedural curve IDs whose cache-first spring supports had unresolved pcurves stripped.
    pub(crate) replaced_springs: Vec<ProceduralCurveId>,
}

/// One admitted source's note bundle for multi-source emission verification.
#[cfg(test)]
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SourceAdmissionOutput {
    pub(crate) projected_ends: usize,
    pub(crate) notes: Vec<Note>,
}

/// Combines multiple sources' admission outputs in exact baseline order:
/// `(edge -> support -> spring)` for source 1, then `(edge -> support -> spring)` for source 2, ...
#[cfg(test)]
pub(crate) fn merge_multi_source_notes(sources: &[SourceAdmissionOutput]) -> (usize, Vec<Note>) {
    let mut projected_ends = 0usize;
    let mut notes = Vec::new();
    for source in sources {
        projected_ends += source.projected_ends;
        notes.extend(source.notes.iter().cloned());
    }
    (projected_ends, notes)
}

#[inline]
fn arc_eq<T: PartialEq>(a: &Arc<T>, b: &Arc<T>) -> bool {
    Arc::ptr_eq(a, b) || **a == **b
}

#[derive(Clone, Debug)]
struct SpringEvalKey {
    owner: CurveId,
    raw_procedural: Arc<ProceduralCurve>,
    owner_curve: Arc<Curve>,
    curve_use_hull: Option<[u64; 2]>,
    linear_tol_bits: u64,
    support_surfaces: Vec<(SurfaceId, Arc<Surface>)>,
    support_proc_surfaces: Vec<(ProceduralSurfaceId, Arc<ProceduralSurface>)>,
    support_curves: Vec<(CurveId, Arc<Curve>)>,
    support_proc_curves: Vec<(ProceduralCurveId, Arc<ProceduralCurve>)>,
    support_points: Vec<(PointId, Arc<Point>)>,
    support_pcurves: Vec<(PcurveId, Arc<Pcurve>)>,
}

impl PartialEq for SpringEvalKey {
    fn eq(&self, other: &Self) -> bool {
        fn slice_eq<K: PartialEq, V: PartialEq>(a: &[(K, Arc<V>)], b: &[(K, Arc<V>)]) -> bool {
            a.len() == b.len()
                && a.iter()
                    .zip(b)
                    .all(|((ka, va), (kb, vb))| ka == kb && arc_eq(va, vb))
        }
        self.owner == other.owner
            && self.curve_use_hull == other.curve_use_hull
            && self.linear_tol_bits == other.linear_tol_bits
            && arc_eq(&self.raw_procedural, &other.raw_procedural)
            && arc_eq(&self.owner_curve, &other.owner_curve)
            && slice_eq(&self.support_surfaces, &other.support_surfaces)
            && slice_eq(&self.support_proc_surfaces, &other.support_proc_surfaces)
            && slice_eq(&self.support_curves, &other.support_curves)
            && slice_eq(&self.support_proc_curves, &other.support_proc_curves)
            && slice_eq(&self.support_points, &other.support_points)
            && slice_eq(&self.support_pcurves, &other.support_pcurves)
    }
}

#[derive(Clone, Debug)]
struct SpringCacheEntry {
    key: SpringEvalKey,
    replacement: Option<SpringCurvePayload>,
    trace: DecodeTrace,
}

/// Ordering key inside [`OrderedIdSet`]: either canonical `OrderKey` from
/// `AsmStepOutput` or monotonic insertion sequence (used by unit tests).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum OrderSlot {
    Key(OrderKey),
    Seq(u64),
}

/// Indexed deterministic-order ID set with `O(log N)` insert/remove and `O(1)` membership.
#[derive(Clone, Debug)]
struct OrderedIdSet<Id: Eq + std::hash::Hash + Clone> {
    by_slot: BTreeMap<OrderSlot, Id>,
    slot_by_id: FastMap<Id, OrderSlot>,
    next_seq: u64,
}

impl<Id: Eq + std::hash::Hash + Clone> Default for OrderedIdSet<Id> {
    fn default() -> Self {
        Self {
            by_slot: BTreeMap::new(),
            slot_by_id: FastMap::default(),
            next_seq: 0,
        }
    }
}

impl<Id: Eq + std::hash::Hash + Clone> OrderedIdSet<Id> {
    fn insert(&mut self, id: Id) -> OrderSlot {
        if let Some(&slot) = self.slot_by_id.get(&id) {
            return slot;
        }
        let seq = self.next_seq;
        let next_seq = self.next_seq.checked_add(1_u64);
        assert!(next_seq.is_some(), "OrderedIdSet sequence overflow");
        if let Some(next_seq) = next_seq {
            self.next_seq = next_seq;
        }
        let slot = OrderSlot::Seq(seq);
        self.by_slot.insert(slot, id.clone());
        self.slot_by_id.insert(id, slot);
        slot
    }

    fn insert_ordered(&mut self, key: OrderKey, id: Id) -> OrderSlot {
        let slot = OrderSlot::Key(key);
        if let Some(&old) = self.slot_by_id.get(&id) {
            if old == slot {
                return slot;
            }
            self.by_slot.remove(&old);
        }
        self.by_slot.insert(slot, id.clone());
        self.slot_by_id.insert(id, slot);
        slot
    }

    fn remove(&mut self, id: &Id) -> Option<OrderSlot> {
        let slot = self.slot_by_id.remove(id)?;
        self.by_slot.remove(&slot);
        Some(slot)
    }

    fn slot_of(&self, id: &Id) -> Option<OrderSlot> {
        self.slot_by_id.get(id).copied()
    }

    fn iter(&self) -> impl Iterator<Item = &Id> {
        self.by_slot.values()
    }
}

/// Dirty IDs whose admitted/localized `Arc<Row>` changed during one
/// [`RetentionAdmissionState`] admission pass, for `O(Δ)` writeback into
/// `PagedArcIrArenas`.
#[derive(Clone, Debug, Default)]
pub(crate) struct AdmittedWritebacks {
    pub(crate) surfaces: Vec<SurfaceId>,
    pub(crate) curves: Vec<CurveId>,
    pub(crate) edges: Vec<EdgeId>,
    pub(crate) coedges: Vec<CoedgeId>,
    pub(crate) proc_curves: Vec<ProceduralCurveId>,
}

#[derive(Clone, Debug)]
struct RetainedProcCurve {
    owner: Option<CurveId>,
    raw: Arc<ProceduralCurve>,
    admitted: Arc<ProceduralCurve>,
    support_notes: Vec<Note>,
    spring_replaced: bool,
}

/// Complete incremental post-retention subset localization, `AdmitsTracker`, and
/// `geometry_admission` state (`project_edges`, `support_notes`, `spring_supports`).
#[derive(Clone, Debug)]
pub(crate) struct RetentionAdmissionState {
    tolerances: Tolerances,

    // Raw pre-localization / pre-admission rows keyed by typed ID.
    raw_points: FastMap<PointId, Arc<Point>>,
    raw_vertices: FastMap<VertexId, Arc<Vertex>>,
    raw_edges: FastMap<EdgeId, Arc<Edge>>,
    raw_coedges: FastMap<CoedgeId, Arc<Coedge>>,
    raw_curves: FastMap<CurveId, Arc<Curve>>,
    raw_surfaces: FastMap<SurfaceId, Arc<Surface>>,
    raw_pcurves: FastMap<PcurveId, Arc<Pcurve>>,
    raw_proc_surfaces: FastMap<ProceduralSurfaceId, (Option<SurfaceId>, Arc<ProceduralSurface>)>,
    proc_curves: FastMap<ProceduralCurveId, RetainedProcCurve>,

    // Post-subset-localization (pre-projection) rows for curves, edges, coedges,
    // and post-attachment surfaces (kept separate from `raw_surfaces` so
    // unretaining a ProceduralSurface cleanly restores the raw surface).
    attached_surfaces: FastMap<SurfaceId, Arc<Surface>>,
    localized_curves: FastMap<CurveId, Arc<Curve>>,
    localized_edges: FastMap<EdgeId, Arc<Edge>>,
    localized_coedges: FastMap<CoedgeId, Arc<Coedge>>,

    // Post-`project_edges` rows & cached projections.
    admitted_edges: FastMap<EdgeId, Arc<Edge>>,
    edge_projections: FastMap<EdgeId, Projection>,

    // Active subset shift per owning curve (stored as f64 bits for exact change detection),
    // backed by per-owner subset list so removing a duplicate subset restores any survivor.
    owner_subsets: FastMap<CurveId, Vec<(ProceduralCurveId, u64)>>,
    subset_shifts: FastMap<CurveId, u64>,

    // Explicit reverse dependency maps:
    //   Point -> Vertex -> Edge
    //   Curve -> Edge, Curve -> Coedge
    //   ProceduralCurveId -> CurveId(s) stating it
    point_to_vertices: FastMap<PointId, FastSet<VertexId>>,
    vertex_to_edges: FastMap<VertexId, FastSet<EdgeId>>,
    curve_to_edges: FastMap<CurveId, FastSet<EdgeId>>,
    curve_to_coedges: FastMap<CurveId, FastSet<CoedgeId>>,
    construction_to_curves: FastMap<ProceduralCurveId, FastSet<CurveId>>,
    owner_to_proc_surfaces: FastMap<SurfaceId, FastSet<ProceduralSurfaceId>>,
    owner_to_proc_curves: FastMap<CurveId, FastSet<ProceduralCurveId>>,

    // Dirty queues populated incrementally on row mutations.
    dirty_subset_owners: FastSet<CurveId>,
    dirty_edges: FastSet<EdgeId>,
    dirty_support_curves: FastSet<ProceduralCurveId>,
    dirty_attach_proc_surfaces: FastSet<ProceduralSurfaceId>,
    dirty_attach_proc_curves: FastSet<ProceduralCurveId>,
    all_edges_dirty: bool,

    // Sparse indices for O(|notes| + |springs|) admission note assembly.
    projected_ends_total: usize,
    edges_with_notes: BTreeMap<OrderSlot, EdgeId>,
    procs_with_support_notes: BTreeMap<OrderSlot, ProceduralCurveId>,
    cache_first_springs: BTreeMap<OrderSlot, ProceduralCurveId>,

    // Spring cache keyed per ProceduralCurveId, retaining the exact SpringEvalKey + DecodeTrace.
    spring_cache: FastMap<ProceduralCurveId, SpringCacheEntry>,
    dirty_springs: FastSet<ProceduralCurveId>,
    spring_watch_to_springs: FastMap<Box<str>, FastSet<ProceduralCurveId>>,
    spring_watched_ids: FastMap<ProceduralCurveId, Vec<Box<str>>>,

    // Stable retained emission orders for edges and procedural curves (`O(log N)` insert/remove).
    edge_order: OrderedIdSet<EdgeId>,
    proc_curve_order: OrderedIdSet<ProceduralCurveId>,

    // Dirty writeback IDs updated during the latest `localize_dirty_subsets` / `attach` / `admit`.
    writebacks: AdmittedWritebacks,

    // Procedural carrier/construction validation tracker.
    admits_tracker: AdmitsTracker,

    counters: AdmissionCounters,
}

impl RetentionAdmissionState {
    pub(crate) fn new(tolerances: Tolerances) -> Self {
        Self {
            tolerances,
            raw_points: FastMap::default(),
            raw_vertices: FastMap::default(),
            raw_edges: FastMap::default(),
            raw_coedges: FastMap::default(),
            raw_curves: FastMap::default(),
            raw_surfaces: FastMap::default(),
            raw_pcurves: FastMap::default(),
            raw_proc_surfaces: FastMap::default(),
            proc_curves: FastMap::default(),
            attached_surfaces: FastMap::default(),
            localized_curves: FastMap::default(),
            localized_edges: FastMap::default(),
            localized_coedges: FastMap::default(),
            admitted_edges: FastMap::default(),
            edge_projections: FastMap::default(),
            owner_subsets: FastMap::default(),
            subset_shifts: FastMap::default(),
            point_to_vertices: FastMap::default(),
            vertex_to_edges: FastMap::default(),
            curve_to_edges: FastMap::default(),
            curve_to_coedges: FastMap::default(),
            construction_to_curves: FastMap::default(),
            owner_to_proc_surfaces: FastMap::default(),
            owner_to_proc_curves: FastMap::default(),
            dirty_subset_owners: FastSet::default(),
            dirty_edges: FastSet::default(),
            dirty_support_curves: FastSet::default(),
            dirty_attach_proc_surfaces: FastSet::default(),
            dirty_attach_proc_curves: FastSet::default(),
            all_edges_dirty: false,
            projected_ends_total: 0,
            edges_with_notes: BTreeMap::new(),
            procs_with_support_notes: BTreeMap::new(),
            cache_first_springs: BTreeMap::new(),
            spring_cache: FastMap::default(),
            dirty_springs: FastSet::default(),
            spring_watch_to_springs: FastMap::default(),
            spring_watched_ids: FastMap::default(),
            edge_order: OrderedIdSet::default(),
            proc_curve_order: OrderedIdSet::default(),
            writebacks: AdmittedWritebacks::default(),
            admits_tracker: AdmitsTracker::new(),
            counters: AdmissionCounters::default(),
        }
    }

    #[cfg(test)]
    pub(crate) const fn counters(&self) -> AdmissionCounters {
        self.counters
    }

    #[cfg(test)]
    pub(crate) fn reset_counters(&mut self) {
        self.counters = AdmissionCounters::default();
    }

    pub(crate) fn has_retained_subsets(&self) -> bool {
        !self.subset_shifts.is_empty()
    }

    pub(crate) fn take_writebacks(&mut self) -> AdmittedWritebacks {
        std::mem::take(&mut self.writebacks)
    }

    #[cfg(test)]
    pub(crate) fn admits_tracker(&self) -> &AdmitsTracker {
        &self.admits_tracker
    }

    // --- Incremental Row Upserts / Removals ---

    #[cfg(test)]
    pub(crate) fn upsert_point(&mut self, point: Point) {
        self.upsert_point_arc(Arc::new(point));
    }

    pub(crate) fn upsert_point_arc(&mut self, point: Arc<Point>) {
        let id = point.id.clone();
        if self
            .raw_points
            .get(&id)
            .is_some_and(|old| arc_eq(old, &point))
        {
            return;
        }
        self.raw_points.insert(id.clone(), point);
        self.invalidate_edges_for_point(&id);
        self.notify_spring_watchers(id.as_str());
    }

    pub(crate) fn remove_point(&mut self, id: &PointId) {
        if self.raw_points.remove(id).is_some() {
            self.invalidate_edges_for_point(id);
            self.notify_spring_watchers(id.as_str());
        }
    }

    #[cfg(test)]
    pub(crate) fn upsert_vertex(&mut self, vertex: Vertex) {
        self.upsert_vertex_arc(Arc::new(vertex));
    }

    pub(crate) fn upsert_vertex_arc(&mut self, vertex: Arc<Vertex>) {
        let id = vertex.id.clone();
        if self
            .raw_vertices
            .get(&id)
            .is_some_and(|old| arc_eq(old, &vertex))
        {
            return;
        }
        if let Some(old) = self.raw_vertices.get(&id) {
            if old.point != vertex.point {
                if let Some(set) = self.point_to_vertices.get_mut(&old.point) {
                    set.remove(&id);
                    if set.is_empty() {
                        self.point_to_vertices.remove(&old.point);
                    }
                }
            }
        }
        self.point_to_vertices
            .entry(vertex.point.clone())
            .or_default()
            .insert(id.clone());
        self.raw_vertices.insert(id.clone(), vertex);
        self.invalidate_edges_for_vertex(&id);
    }

    pub(crate) fn remove_vertex(&mut self, id: &VertexId) {
        if let Some(old) = self.raw_vertices.remove(id) {
            if let Some(set) = self.point_to_vertices.get_mut(&old.point) {
                set.remove(id);
                if set.is_empty() {
                    self.point_to_vertices.remove(&old.point);
                }
            }
            self.invalidate_edges_for_vertex(id);
        }
    }

    #[cfg(test)]
    pub(crate) fn upsert_curve(&mut self, curve: Curve) {
        self.upsert_curve_arc(Arc::new(curve));
    }

    pub(crate) fn upsert_curve_arc(&mut self, curve: Arc<Curve>) {
        let id = curve.id.clone();
        if self
            .raw_curves
            .get(&id)
            .is_some_and(|old| arc_eq(old, &curve))
        {
            return;
        }
        if let Some(old) = self.localized_curves.get(&id).cloned() {
            self.unlink_curve_construction(&id, &old);
        }
        self.link_curve_construction(&id, &curve);
        self.raw_curves.insert(id.clone(), Arc::clone(&curve));
        self.localized_curves.insert(id.clone(), curve);
        if self.subset_shifts.contains_key(&id) {
            self.dirty_subset_owners.insert(id.clone());
        }
        if let Some(pcs) = self.owner_to_proc_curves.get(&id) {
            for pc_id in pcs {
                self.dirty_attach_proc_curves.insert(pc_id.clone());
            }
        }
        self.invalidate_edges_for_curve(&id);
        self.notify_spring_watchers(id.as_str());
    }

    pub(crate) fn remove_curve(&mut self, id: &CurveId) {
        self.raw_curves.remove(id);
        if let Some(old) = self.localized_curves.remove(id) {
            self.unlink_curve_construction(id, &old);
            self.invalidate_edges_for_curve(id);
            self.notify_spring_watchers(id.as_str());
        }
    }

    #[cfg(test)]
    pub(crate) fn upsert_edge(&mut self, edge: Edge) {
        self.upsert_edge_inner(None, Arc::new(edge));
    }

    pub(crate) fn upsert_edge_ordered(&mut self, key: OrderKey, edge: Arc<Edge>) {
        self.upsert_edge_inner(Some(key), edge);
    }

    fn upsert_edge_inner(&mut self, order_key: Option<OrderKey>, edge: Arc<Edge>) {
        let id = edge.id.clone();
        let old_slot = self.edge_order.slot_of(&id);
        let new_slot = match order_key {
            Some(key) => self.edge_order.insert_ordered(key, id.clone()),
            None => self.edge_order.insert(id.clone()),
        };
        if let Some(prev_slot) = old_slot {
            if prev_slot != new_slot {
                if let Some(moved) = self.edges_with_notes.remove(&prev_slot) {
                    self.edges_with_notes.insert(new_slot, moved);
                }
            }
        }
        if self
            .raw_edges
            .get(&id)
            .is_some_and(|old| arc_eq(old, &edge))
        {
            return;
        }
        if let Some(old) = self.raw_edges.get(&id).cloned() {
            self.unlink_edge_deps(&id, &old);
            if let Some(old_curve) = old.curve() {
                self.notify_spring_watchers(old_curve.as_str());
            }
        }
        if let Some(curve_id) = edge.curve() {
            self.curve_to_edges
                .entry(curve_id.clone())
                .or_default()
                .insert(id.clone());
            self.notify_spring_watchers(curve_id.as_str());
        }
        if let Some(ends) = edge.ends.as_ref() {
            self.vertex_to_edges
                .entry(ends.start.clone())
                .or_default()
                .insert(id.clone());
            self.vertex_to_edges
                .entry(ends.end.clone())
                .or_default()
                .insert(id.clone());
        }
        let curve_has_subset = edge
            .curve()
            .is_some_and(|c| self.subset_shifts.contains_key(c));
        self.raw_edges.insert(id.clone(), Arc::clone(&edge));
        if curve_has_subset {
            if let Some(c) = edge.curve() {
                self.dirty_subset_owners.insert(c.clone());
            }
        } else {
            self.localized_edges.insert(id.clone(), edge);
        }
        self.dirty_edges.insert(id);
    }

    pub(crate) fn remove_edge(&mut self, id: &EdgeId) {
        if let Some(old) = self.raw_edges.remove(id) {
            self.unlink_edge_deps(id, &old);
            if let Some(old_curve) = old.curve() {
                self.notify_spring_watchers(old_curve.as_str());
            }
            self.localized_edges.remove(id);
            self.admitted_edges.remove(id);
            if let Some(proj) = self.edge_projections.remove(id) {
                let next_total = self.projected_ends_total.checked_sub(proj.projected);
                assert!(next_total.is_some(), "projected_ends_total underflow");
                if let Some(next_total) = next_total {
                    self.projected_ends_total = next_total;
                }
            }
            self.dirty_edges.remove(id);
            if let Some(slot) = self.edge_order.remove(id) {
                self.edges_with_notes.remove(&slot);
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn upsert_coedge(&mut self, coedge: Coedge) {
        self.upsert_coedge_arc(Arc::new(coedge));
    }

    pub(crate) fn upsert_coedge_arc(&mut self, coedge: Arc<Coedge>) {
        let id = coedge.id.clone();
        if self
            .raw_coedges
            .get(&id)
            .is_some_and(|old| arc_eq(old, &coedge))
        {
            return;
        }
        if let Some(old) = self.raw_coedges.get(&id) {
            if let Some(old_use) = old.use_curve.as_ref() {
                let old_curve = old_use.curve.clone();
                if let Some(set) = self.curve_to_coedges.get_mut(&old_curve) {
                    set.remove(&id);
                    if set.is_empty() {
                        self.curve_to_coedges.remove(&old_curve);
                    }
                }
                self.notify_spring_watchers(old_curve.as_str());
            }
        }
        let use_curve_id = coedge.use_curve.as_ref().map(|u| u.curve.clone());
        if let Some(curve_id) = use_curve_id.as_ref() {
            self.curve_to_coedges
                .entry(curve_id.clone())
                .or_default()
                .insert(id.clone());
            self.notify_spring_watchers(curve_id.as_str());
        }
        self.raw_coedges.insert(id.clone(), Arc::clone(&coedge));
        if let Some(curve_id) = use_curve_id {
            if self.subset_shifts.contains_key(&curve_id) {
                self.dirty_subset_owners.insert(curve_id);
                return;
            }
        }
        self.localized_coedges.insert(id, coedge);
    }

    pub(crate) fn remove_coedge(&mut self, id: &CoedgeId) {
        if let Some(old) = self.raw_coedges.remove(id) {
            if let Some(old_use) = old.use_curve.as_ref() {
                if let Some(set) = self.curve_to_coedges.get_mut(&old_use.curve) {
                    set.remove(id);
                    if set.is_empty() {
                        self.curve_to_coedges.remove(&old_use.curve);
                    }
                }
                self.notify_spring_watchers(old_use.curve.as_str());
            }
            self.localized_coedges.remove(id);
        }
    }

    #[cfg(test)]
    pub(crate) fn upsert_surface(&mut self, surface: Surface) {
        self.upsert_surface_arc(Arc::new(surface));
    }

    pub(crate) fn upsert_surface_arc(&mut self, surface: Arc<Surface>) {
        let id = surface.id.clone();
        if self
            .raw_surfaces
            .get(&id)
            .is_some_and(|old| arc_eq(old, &surface))
        {
            return;
        }
        if let Some(old_carrier) = self
            .attached_surfaces
            .remove(&id)
            .or_else(|| self.raw_surfaces.get(&id).cloned())
        {
            self.admits_tracker.remove_surface_carrier(&old_carrier);
        }
        self.admits_tracker.add_surface_carrier(&surface);
        if let Some(ps_ids) = self.owner_to_proc_surfaces.get(&id) {
            for ps_id in ps_ids {
                self.dirty_attach_proc_surfaces.insert(ps_id.clone());
            }
        }
        self.attached_surfaces
            .insert(id.clone(), Arc::clone(&surface));
        self.raw_surfaces.insert(id.clone(), surface);
        self.notify_spring_watchers(id.as_str());
    }

    pub(crate) fn remove_surface(&mut self, id: &SurfaceId) {
        let attached = self.attached_surfaces.remove(id);
        let raw = self.raw_surfaces.remove(id);
        if let Some(old_carrier) = attached.or(raw) {
            self.admits_tracker.remove_surface_carrier(&old_carrier);
            self.notify_spring_watchers(id.as_str());
        }
    }

    pub(crate) fn upsert_pcurve_arc(&mut self, pcurve: Arc<Pcurve>) {
        let id = pcurve.id.clone();
        if self
            .raw_pcurves
            .get(&id)
            .is_some_and(|old| arc_eq(old, &pcurve))
        {
            return;
        }
        self.raw_pcurves.insert(id.clone(), pcurve);
        self.notify_spring_watchers(id.as_str());
    }

    pub(crate) fn remove_pcurve(&mut self, id: &PcurveId) {
        if self.raw_pcurves.remove(id).is_some() {
            self.notify_spring_watchers(id.as_str());
        }
    }

    #[cfg(test)]
    pub(crate) fn upsert_procedural_surface(
        &mut self,
        owner: Option<SurfaceId>,
        procedural: ProceduralSurface,
    ) {
        self.upsert_procedural_surface_arc(owner, Arc::new(procedural));
    }

    pub(crate) fn upsert_procedural_surface_arc(
        &mut self,
        owner: Option<SurfaceId>,
        procedural: Arc<ProceduralSurface>,
    ) {
        let id = procedural.id.clone();
        if let Some((old_owner, old)) = self.raw_proc_surfaces.get(&id).cloned() {
            if old_owner == owner && arc_eq(&old, &procedural) {
                return;
            }
            if let Some(old_owner) = old_owner {
                self.admits_tracker
                    .remove_procedural_surface(&old_owner, &old);
                if let Some(set) = self.owner_to_proc_surfaces.get_mut(&old_owner) {
                    set.remove(&id);
                    if set.is_empty() {
                        self.owner_to_proc_surfaces.remove(&old_owner);
                    }
                }
                self.notify_spring_watchers(old_owner.as_str());
            }
        }
        if let Some(owner_ref) = owner.as_ref() {
            self.admits_tracker
                .add_procedural_surface(owner_ref, &procedural);
            self.owner_to_proc_surfaces
                .entry(owner_ref.clone())
                .or_default()
                .insert(id.clone());
            self.dirty_attach_proc_surfaces.insert(id.clone());
            self.notify_spring_watchers(owner_ref.as_str());
        }
        self.raw_proc_surfaces
            .insert(id.clone(), (owner, procedural));
        self.notify_spring_watchers(id.as_str());
    }

    pub(crate) fn remove_procedural_surface(&mut self, id: &ProceduralSurfaceId) {
        self.dirty_attach_proc_surfaces.remove(id);
        if let Some((owner_opt, old)) = self.raw_proc_surfaces.remove(id) {
            self.notify_spring_watchers(id.as_str());
            if let Some(owner_ref) = owner_opt {
                self.admits_tracker
                    .remove_procedural_surface(&owner_ref, &old);
                if let Some(set) = self.owner_to_proc_surfaces.get_mut(&owner_ref) {
                    set.remove(id);
                    if set.is_empty() {
                        self.owner_to_proc_surfaces.remove(&owner_ref);
                    }
                }
                if let Some(raw_surface) = self.raw_surfaces.get(&owner_ref).cloned() {
                    if let Some(prev) = self
                        .attached_surfaces
                        .insert(owner_ref.clone(), Arc::clone(&raw_surface))
                    {
                        if !arc_eq(&prev, &raw_surface) {
                            self.admits_tracker.remove_surface_carrier(&prev);
                            self.admits_tracker.add_surface_carrier(&raw_surface);
                            self.writebacks.surfaces.push(owner_ref.clone());
                        }
                    }
                }
                self.notify_spring_watchers(owner_ref.as_str());
            }
        }
    }

    /// Upserts a RAW pre-admission `ProceduralCurve` (together with its owning `CurveId`,
    /// when known from ASM transfer / attachment).
    #[cfg(test)]
    pub(crate) fn upsert_procedural_curve(
        &mut self,
        owner: Option<CurveId>,
        raw_procedural: ProceduralCurve,
    ) {
        self.upsert_procedural_curve_inner(None, owner, Arc::new(raw_procedural));
    }

    pub(crate) fn upsert_procedural_curve_ordered(
        &mut self,
        key: OrderKey,
        owner: Option<CurveId>,
        raw_procedural: Arc<ProceduralCurve>,
    ) {
        self.upsert_procedural_curve_inner(Some(key), owner, raw_procedural);
    }

    fn upsert_procedural_curve_inner(
        &mut self,
        order_key: Option<OrderKey>,
        owner: Option<CurveId>,
        raw_procedural: Arc<ProceduralCurve>,
    ) {
        let id = raw_procedural.id.clone();
        let old_slot = self.proc_curve_order.slot_of(&id);
        let new_slot = match order_key {
            Some(key) => self.proc_curve_order.insert_ordered(key, id.clone()),
            None => self.proc_curve_order.insert(id.clone()),
        };
        if let Some(prev_slot) = old_slot {
            if prev_slot != new_slot {
                if let Some(moved) = self.procs_with_support_notes.remove(&prev_slot) {
                    self.procs_with_support_notes.insert(new_slot, moved);
                }
                if let Some(moved) = self.cache_first_springs.remove(&prev_slot) {
                    self.cache_first_springs.insert(new_slot, moved);
                }
            }
        }
        if let Some(existing) = self.proc_curves.get(&id).cloned() {
            if existing.owner == owner && arc_eq(&existing.raw, &raw_procedural) {
                return;
            }
            if let Some(old_owner) = existing.owner.as_ref() {
                self.admits_tracker
                    .remove_procedural_curve(old_owner, &existing.raw);
                if let Some(set) = self.owner_to_proc_curves.get_mut(old_owner) {
                    set.remove(&id);
                    if set.is_empty() {
                        self.owner_to_proc_curves.remove(old_owner);
                    }
                }
                if subset_shift(&existing.raw).is_some() {
                    self.unregister_owner_subset(old_owner, &id);
                }
                self.notify_spring_watchers(old_owner.as_str());
            }
            self.procs_with_support_notes.remove(&new_slot);
            self.cache_first_springs.remove(&new_slot);
        }

        if let Some(owner_ref) = owner.as_ref() {
            self.admits_tracker
                .add_procedural_curve(owner_ref, &raw_procedural);
            self.owner_to_proc_curves
                .entry(owner_ref.clone())
                .or_default()
                .insert(id.clone());
            if let Some(shift) = subset_shift(&raw_procedural) {
                self.register_owner_subset(owner_ref, &id, shift.to_bits());
            }
            self.dirty_attach_proc_curves.insert(id.clone());
            self.notify_spring_watchers(owner_ref.as_str());
        }

        if geometry_admission::cache_first(&raw_procedural) {
            self.cache_first_springs.insert(new_slot, id.clone());
            self.dirty_springs.insert(id.clone());
        } else {
            self.spring_cache.remove(&id);
            self.dirty_springs.remove(&id);
            self.clear_spring_watches(&id);
        }
        self.proc_curves.insert(
            id.clone(),
            RetainedProcCurve {
                owner,
                raw: Arc::clone(&raw_procedural),
                admitted: raw_procedural,
                support_notes: Vec::new(),
                spring_replaced: false,
            },
        );
        self.notify_spring_watchers(id.as_str());
        self.dirty_support_curves.insert(id);
    }

    pub(crate) fn remove_procedural_curve(&mut self, id: &ProceduralCurveId) {
        self.dirty_attach_proc_curves.remove(id);
        if let Some(old) = self.proc_curves.remove(id) {
            self.notify_spring_watchers(id.as_str());
            if let Some(old_owner) = old.owner.as_ref() {
                self.admits_tracker
                    .remove_procedural_curve(old_owner, &old.raw);
                if let Some(set) = self.owner_to_proc_curves.get_mut(old_owner) {
                    set.remove(id);
                    if set.is_empty() {
                        self.owner_to_proc_curves.remove(old_owner);
                    }
                }
                if subset_shift(&old.raw).is_some() {
                    self.unregister_owner_subset(old_owner, id);
                } else if let Some(raw_curve) = self.raw_curves.get(old_owner).cloned() {
                    if let Some(prev) = self
                        .localized_curves
                        .insert(old_owner.clone(), Arc::clone(&raw_curve))
                    {
                        if !arc_eq(&prev, &raw_curve) {
                            self.unlink_curve_construction(old_owner, &prev);
                            self.link_curve_construction(old_owner, &raw_curve);
                            self.writebacks.curves.push(old_owner.clone());
                            self.invalidate_edges_for_curve(old_owner);
                        }
                    }
                }
                self.notify_spring_watchers(old_owner.as_str());
            }
            self.dirty_support_curves.remove(id);
            self.spring_cache.remove(id);
            self.dirty_springs.remove(id);
            self.clear_spring_watches(id);
            if let Some(slot) = self.proc_curve_order.remove(id) {
                self.procs_with_support_notes.remove(&slot);
                self.cache_first_springs.remove(&slot);
            }
        }
    }

    // --- Accessors for Post-Localization / Post-Admission Rows ---

    #[cfg(test)]
    pub(crate) fn localized_curve(&self, id: &CurveId) -> Option<&Curve> {
        self.localized_curves.get(id).map(Arc::as_ref)
    }

    pub(crate) fn localized_curve_arc(&self, id: &CurveId) -> Option<Arc<Curve>> {
        self.localized_curves.get(id).cloned()
    }

    #[cfg(test)]
    pub(crate) fn admitted_edge(&self, id: &EdgeId) -> Option<&Edge> {
        self.admitted_edges.get(id).map(Arc::as_ref)
    }

    pub(crate) fn admitted_edge_arc(&self, id: &EdgeId) -> Option<Arc<Edge>> {
        self.admitted_edges.get(id).cloned()
    }

    #[cfg(test)]
    pub(crate) fn localized_coedge(&self, id: &CoedgeId) -> Option<&Coedge> {
        self.localized_coedges.get(id).map(Arc::as_ref)
    }

    pub(crate) fn localized_coedge_arc(&self, id: &CoedgeId) -> Option<Arc<Coedge>> {
        self.localized_coedges.get(id).cloned()
    }

    pub(crate) fn attached_surface_arc(&self, id: &SurfaceId) -> Option<Arc<Surface>> {
        self.attached_surfaces
            .get(id)
            .or_else(|| self.raw_surfaces.get(id))
            .cloned()
    }

    #[cfg(test)]
    pub(crate) fn admitted_procedural_curve(
        &self,
        id: &ProceduralCurveId,
    ) -> Option<&ProceduralCurve> {
        self.proc_curves
            .get(id)
            .map(|entry| entry.admitted.as_ref())
    }

    pub(crate) fn admitted_procedural_curve_arc(
        &self,
        id: &ProceduralCurveId,
    ) -> Option<Arc<ProceduralCurve>> {
        self.proc_curves
            .get(id)
            .map(|entry| Arc::clone(&entry.admitted))
    }

    // --- Execution: Per-Owner Localization + Complete 3-Substage Admission ---

    /// Applies per-owner incremental subset localization for every dirty subset owner.
    ///
    /// Dirty owners are removed only after succeeding, preserving remaining dirty entries
    /// if a mid-loop error occurs.
    pub(crate) fn localize_dirty_subsets(&mut self) -> Result<(), CodecError> {
        if self.dirty_subset_owners.is_empty() {
            return Ok(());
        }
        let owners: Vec<CurveId> = self.dirty_subset_owners.iter().cloned().collect();
        for owner in owners {
            let shift = self.subset_shifts.get(&owner).copied().map(f64::from_bits);
            if let Some(raw_curve) = self.raw_curves.get(&owner).cloned() {
                let localized = match shift {
                    Some(shift) => {
                        bump_counter(&mut self.counters.subset_curve_localizations);
                        Arc::new(localize_curve_with_shift(&raw_curve, shift)?)
                    }
                    None => raw_curve,
                };
                if let Some(prev) = self
                    .localized_curves
                    .insert(owner.clone(), Arc::clone(&localized))
                {
                    self.unlink_curve_construction(&owner, &prev);
                }
                self.link_curve_construction(&owner, &localized);
                self.writebacks.curves.push(owner.clone());
                if let Some(pcs) = self.owner_to_proc_curves.get(&owner) {
                    for pc_id in pcs {
                        self.dirty_attach_proc_curves.insert(pc_id.clone());
                    }
                }
            }
            if let Some(edges) = self.curve_to_edges.get(&owner) {
                let edge_ids: Vec<EdgeId> = edges.iter().cloned().collect();
                for edge_id in edge_ids {
                    if let Some(raw_edge) = self.raw_edges.get(&edge_id) {
                        let localized = match shift {
                            Some(shift) => {
                                bump_counter(&mut self.counters.subset_edge_localizations);
                                Arc::new(localize_edge_with_shift(raw_edge, shift)?)
                            }
                            None => Arc::clone(raw_edge),
                        };
                        self.localized_edges.insert(edge_id.clone(), localized);
                        self.dirty_edges.insert(edge_id);
                    }
                }
            }
            if let Some(coedges) = self.curve_to_coedges.get(&owner) {
                let coedge_ids: Vec<CoedgeId> = coedges.iter().cloned().collect();
                for coedge_id in coedge_ids {
                    if let Some(raw_coedge) = self.raw_coedges.get(&coedge_id) {
                        let localized = match shift {
                            Some(shift) => {
                                bump_counter(&mut self.counters.subset_coedge_localizations);
                                Arc::new(localize_coedge_with_shift(raw_coedge, shift)?)
                            }
                            None => Arc::clone(raw_coedge),
                        };
                        self.localized_coedges.insert(coedge_id.clone(), localized);
                        self.writebacks.coedges.push(coedge_id);
                    }
                }
            }
            self.notify_spring_watchers(owner.as_str());
            self.dirty_subset_owners.remove(&owner);
        }
        Ok(())
    }

    /// Runs the complete ordered post-retention admission pass:
    /// 1. Per-owner incremental subset localization (`localize_dirty_subsets`),
    /// 2. Sub-stage 1: incremental `project_edges` over dirty retained edges,
    /// 3. Sub-stage 2: per-retained-procedural-curve `support_notes`,
    /// 4. Sub-stage 3: `spring_supports` (evaluated strictly from RAW spring definition,
    ///    with complete cache key & `DecodeTrace` replay on hit),
    /// 5. Emits `Note`s strictly in baseline order:
    ///    **all edge notes -> all support notes -> all spring replacements**.
    pub(crate) fn admit(
        &mut self,
        ctx: &DecodeContext<'_>,
    ) -> Result<AdmissionOutcome, CodecError> {
        self.localize_dirty_subsets()?;

        // Sub-stage 1: Incremental `project_edges` from post-subset, pre-admission rows.
        // Dirty items are removed only after each edge succeeds.
        let linear = self.tolerances.linear.get();
        let projecting_all = self.all_edges_dirty;
        let edges_to_project: Vec<EdgeId> = if projecting_all {
            self.edge_order.iter().cloned().collect()
        } else {
            self.dirty_edges.iter().cloned().collect()
        };

        for edge_id in edges_to_project {
            let Some(localized) = self.localized_edges.get(&edge_id) else {
                self.dirty_edges.remove(&edge_id);
                continue;
            };
            bump_counter(&mut self.counters.edge_projections);
            let line = localized
                .curve()
                .and_then(|cid| self.localized_curves.get(cid))
                .and_then(|curve| geometry_admission::line(curve));
            let ends = localized
                .ends
                .as_ref()
                .map(|ends| {
                    [&ends.start, &ends.end].map(|vid| {
                        self.raw_vertices.get(vid).map(|vertex| {
                            let point = self.raw_points.get(&vertex.point).map(Arc::as_ref);
                            (vertex.as_ref(), point)
                        })
                    })
                })
                .unwrap_or_default();

            let (parameters, projection) =
                geometry_admission::compute_edge_projection(localized, linear, line, ends);
            let admitted = if let Some(parameters) = parameters {
                let mut updated = (**localized).clone();
                updated.carrier = EdgeCarrier::new(updated.curve().cloned(), Some(parameters))
                    .map_err(CodecError::malformed)?;
                Arc::new(updated)
            } else {
                Arc::clone(localized)
            };
            let prev_projected = self
                .edge_projections
                .get(&edge_id)
                .map_or(0, |prev| prev.projected);
            let Some(base) = self.projected_ends_total.checked_sub(prev_projected) else {
                return Err(CodecError::malformed("projected ends count underflow"));
            };
            let Some(next) = base.checked_add(projection.projected) else {
                return Err(CodecError::malformed("projected ends count overflow"));
            };
            self.projected_ends_total = next;
            if let Some(slot) = self.edge_order.slot_of(&edge_id) {
                if projection.notes.is_empty() {
                    self.edges_with_notes.remove(&slot);
                } else {
                    self.edges_with_notes.insert(slot, edge_id.clone());
                }
            }
            let admitted_curve = admitted.curve().cloned();
            self.admitted_edges.insert(edge_id.clone(), admitted);
            self.edge_projections.insert(edge_id.clone(), projection);
            self.writebacks.edges.push(edge_id.clone());
            self.dirty_edges.remove(&edge_id);
            if let Some(curve_id) = admitted_curve {
                self.notify_spring_watchers(curve_id.as_str());
            }
        }
        if projecting_all {
            self.all_edges_dirty = false;
            self.dirty_edges.clear();
        }

        // Sub-stage 2: Incremental `support_notes` on dirty procedural curves.
        let support_dirty: Vec<ProceduralCurveId> = self.dirty_support_curves.drain().collect();
        for pc_id in support_dirty {
            let slot = self.proc_curve_order.slot_of(&pc_id);
            if let Some(entry) = self.proc_curves.get_mut(&pc_id) {
                bump_counter(&mut self.counters.support_note_evals);
                entry.support_notes.clear();
                geometry_admission::support_notes(&entry.raw, &mut entry.support_notes);
                if let Some(slot) = slot {
                    if entry.support_notes.is_empty() {
                        self.procs_with_support_notes.remove(&slot);
                    } else {
                        self.procs_with_support_notes.insert(slot, pc_id.clone());
                    }
                }
            }
        }

        // Sub-stage 3: `spring_supports` evaluated strictly from RAW spring definition,
        // iterating ONLY `cache_first_springs` in exact `OrderSlot` order!
        // Clean springs whose watched dependencies are unchanged skip `build_spring_key`
        // completely and replay their cached `DecodeTrace` in `O(1)`.
        let mut replaced_springs = Vec::new();
        let spring_order: Vec<ProceduralCurveId> =
            self.cache_first_springs.values().cloned().collect();
        for pc_id in &spring_order {
            if !self.dirty_springs.contains(pc_id) {
                if let Some(cached) = self
                    .spring_cache
                    .get(pc_id)
                    .filter(|cached| !cached.trace.is_refused())
                {
                    if ctx.accept_trace(&cached.trace) {
                        bump_counter(&mut self.counters.spring_cache_hits);
                        if self
                            .proc_curves
                            .get(pc_id)
                            .is_some_and(|e| e.spring_replaced)
                        {
                            replaced_springs.push(pc_id.clone());
                        }
                        continue;
                    }
                } else if self.spring_watched_ids.contains_key(pc_id) {
                    // Clean spring previously confirmed ownerless / missing owner curve.
                    continue;
                }
            }

            let Some(raw_arc) = self.proc_curves.get(pc_id).map(|e| Arc::clone(&e.raw)) else {
                self.dirty_springs.remove(pc_id);
                continue;
            };

            let Some(owner_id) = self.unique_owner_for_construction(pc_id) else {
                self.spring_cache.remove(pc_id);
                if let Some(entry) = self.proc_curves.get_mut(pc_id) {
                    if entry.spring_replaced {
                        entry.admitted = Arc::clone(&entry.raw);
                        entry.spring_replaced = false;
                        self.writebacks.proc_curves.push(pc_id.clone());
                    }
                }
                self.set_spring_watches(pc_id, vec![pc_id.as_str().into()]);
                self.dirty_springs.remove(pc_id);
                continue;
            };
            let Some(owner_curve) = self.localized_curves.get(&owner_id).cloned() else {
                self.spring_cache.remove(pc_id);
                if let Some(entry) = self.proc_curves.get_mut(pc_id) {
                    if entry.spring_replaced {
                        entry.admitted = Arc::clone(&entry.raw);
                        entry.spring_replaced = false;
                        self.writebacks.proc_curves.push(pc_id.clone());
                    }
                }
                self.set_spring_watches(
                    pc_id,
                    vec![pc_id.as_str().into(), owner_id.as_str().into()],
                );
                self.dirty_springs.remove(pc_id);
                continue;
            };

            let hull = self.curve_use_hull(&owner_id);
            let (key, watched) =
                self.build_spring_key(owner_id.clone(), Arc::clone(&raw_arc), owner_curve, hull)?;
            self.set_spring_watches(pc_id, watched);

            let replacement = if let Some(cached) = self
                .spring_cache
                .get(pc_id)
                .filter(|cached| cached.key == key && !cached.trace.is_refused())
            {
                if ctx.accept_trace(&cached.trace) {
                    bump_counter(&mut self.counters.spring_cache_hits);
                    cached.replacement.clone()
                } else {
                    self.evaluate_spring_live(ctx, pc_id, key)?
                }
            } else {
                self.evaluate_spring_live(ctx, pc_id, key)?
            };

            if let Some(entry) = self.proc_curves.get_mut(pc_id) {
                match replacement {
                    Some(payload) => {
                        let mut updated = (*entry.raw).clone();
                        updated.replace_definition(ProceduralCurveDefinition::Spring(payload));
                        if *entry.admitted != updated {
                            entry.admitted = Arc::new(updated);
                            self.writebacks.proc_curves.push(pc_id.clone());
                        }
                        entry.spring_replaced = true;
                        replaced_springs.push(pc_id.clone());
                    }
                    None => {
                        if entry.spring_replaced {
                            entry.admitted = Arc::clone(&entry.raw);
                            entry.spring_replaced = false;
                            self.writebacks.proc_curves.push(pc_id.clone());
                        }
                    }
                }
            }
            self.dirty_springs.remove(pc_id);
        }

        // Emit notes strictly in baseline order:
        //   all edge notes -> all support notes -> all spring replacement notes,
        // touching ONLY `O(|notes|)` sparse entries (zero scan over all edges!).
        let projected_ends = self.projected_ends_total;
        let mut notes = Vec::new();
        for edge_id in self.edges_with_notes.values() {
            if let Some(proj) = self.edge_projections.get(edge_id) {
                notes.extend(proj.notes.iter().cloned());
            }
        }
        for pc_id in self.procs_with_support_notes.values() {
            if let Some(entry) = self.proc_curves.get(pc_id) {
                notes.extend(entry.support_notes.iter().cloned());
            }
        }
        for pc_id in &replaced_springs {
            notes.push(Note::SpringPcurve {
                curve: pc_id.as_str().to_owned(),
            });
        }

        Ok(AdmissionOutcome {
            projected_ends,
            notes,
            replaced_springs,
        })
    }

    /// Validates procedural carrier invariants and attaches only dirty
    /// unattached constructions in `O(Δ)`, recording modified owners into
    /// `self.writebacks`.
    pub(crate) fn validate_and_attach_dirty(&mut self) -> Result<(), CodecError> {
        self.admits_tracker.validate()?;
        self.attach_dirty_constructions()?;
        self.admits_tracker.validate()?;
        Ok(())
    }

    /// Executes the exact `FullPatch` logical mode schedule over the current retained state:
    /// 1. Per-owner incremental subset localization on namespace-qualified, member-unprefixed IDs,
    /// 2. `charge_entities` (exact retained entity count including `attributes`),
    /// 3. Procedural construction validation via [`AdmitsTracker`] + carrier attachment
    ///    (`Surface::attach` / `Curve::attach` onto unattached carriers, updating
    ///    `surface_to_proc_surface` / `construction_to_curves` and rejecting missing-owner or
    ///    direct-fit-tolerance conflicts),
    /// 4. Post-retention `geometry_admission` (`project_edges -> support_notes -> spring_supports`)
    ///    on member-unprefixed IDs,
    /// 5. Post-admission member prefixing (`prefix` applied ONLY after admission succeeds!).
    #[cfg(test)]
    pub(crate) fn run_full_patch_schedule(
        &mut self,
        ctx: &DecodeContext<'_>,
        topology: &mut Topology,
        unknowns: &mut Vec<UnknownRecord>,
        attributes: usize,
        member_prefix: &str,
    ) -> Result<AdmissionOutcome, CodecError> {
        // 1. Per-owner incremental subset localization.
        self.localize_dirty_subsets()?;

        // 2. Exact entity-count admission charge matching `finalize_state_topology`.
        let counts = [
            topology.bodies.len(),
            topology.regions.len(),
            topology.shells.len(),
            topology.faces.len(),
            topology.loops.len(),
            topology.coedges.len(),
            topology.edges.len(),
            topology.vertices.len(),
            topology.points.len(),
            topology.surfaces.len(),
            topology.curves.len(),
            topology.pcurves.len(),
            topology.procedural_surfaces.len(),
            topology.procedural_curves.len(),
            attributes,
        ];
        let total = counts.into_iter().try_fold(0_u64, |acc, count| {
            acc.checked_add(u64_from_index(count))
                .ok_or_else(|| CodecError::malformed("ASM entity count overflows u64"))
        })?;
        ctx.charge_entities(total, "admit ASM entities")?;

        // 3. Validate procedural carrier invariants and attach unattached carriers
        //    (matching `finalize_state_topology` -> `attach_constructions` before `admit_parts`).
        self.admits_tracker.validate()?;
        self.attach_retained_constructions()?;
        self.admits_tracker.validate()?;

        // 4. Run ordered post-retention admission on member-unprefixed IDs.
        let mut outcome = self.admit(ctx)?;

        // Write localized/attached/admitted rows into topology.
        for surface in &mut topology.surfaces {
            if let Some(attached) = self.raw_surfaces.get(&surface.id) {
                *surface = (**attached).clone();
            }
        }
        for curve in &mut topology.curves {
            if let Some(localized) = self.localized_curves.get(&curve.id) {
                *curve = (**localized).clone();
            }
        }
        for edge in &mut topology.edges {
            if let Some(admitted) = self.admitted_edges.get(&edge.id) {
                *edge = (**admitted).clone();
            }
        }
        for coedge in &mut topology.coedges {
            if let Some(localized) = self.localized_coedges.get(&coedge.id) {
                *coedge = (**localized).clone();
            }
        }
        for proc_curve in &mut topology.procedural_curves {
            if let Some(entry) = self.proc_curves.get(&proc_curve.id) {
                *proc_curve = (*entry.admitted).clone();
            }
        }

        // 5. Apply member prefix ONLY AFTER admission succeeds.
        if !member_prefix.is_empty() {
            apply_member_prefix(ctx, member_prefix, topology, unknowns, &mut outcome.notes)?;
        }

        Ok(outcome)
    }

    // --- Internal helpers ---

    #[inline]
    fn notify_spring_watchers(&mut self, id: &str) {
        if let Some(springs) = self.spring_watch_to_springs.get(id) {
            for pc_id in springs {
                self.dirty_springs.insert(pc_id.clone());
            }
        }
    }

    fn clear_spring_watches(&mut self, pc_id: &ProceduralCurveId) {
        if let Some(prev) = self.spring_watched_ids.remove(pc_id) {
            for id in prev {
                if let Some(set) = self.spring_watch_to_springs.get_mut(id.as_ref()) {
                    set.remove(pc_id);
                    if set.is_empty() {
                        self.spring_watch_to_springs.remove(id.as_ref());
                    }
                }
            }
        }
    }

    fn set_spring_watches(&mut self, pc_id: &ProceduralCurveId, watched: Vec<Box<str>>) {
        self.clear_spring_watches(pc_id);
        for id in &watched {
            self.spring_watch_to_springs
                .entry(id.clone())
                .or_default()
                .insert(pc_id.clone());
        }
        self.spring_watched_ids.insert(pc_id.clone(), watched);
    }

    fn link_curve_construction(&mut self, id: &CurveId, curve: &Curve) {
        self.admits_tracker.add_curve_carrier(curve);
        if let Some(new_c) = curve.geometry.procedural_construction() {
            self.construction_to_curves
                .entry(new_c.clone())
                .or_default()
                .insert(id.clone());
            self.notify_spring_watchers(new_c.as_str());
        }
    }

    fn unlink_curve_construction(&mut self, id: &CurveId, curve: &Curve) {
        self.admits_tracker.remove_curve_carrier(curve);
        if let Some(old_c) = curve.geometry.procedural_construction() {
            if let Some(set) = self.construction_to_curves.get_mut(old_c) {
                set.remove(id);
                if set.is_empty() {
                    self.construction_to_curves.remove(old_c);
                }
            }
            self.notify_spring_watchers(old_c.as_str());
        }
    }

    fn register_owner_subset(
        &mut self,
        owner: &CurveId,
        proc_id: &ProceduralCurveId,
        shift_bits: u64,
    ) {
        let list = self.owner_subsets.entry(owner.clone()).or_default();
        if let Some((_, existing)) = list.iter_mut().find(|(id, _)| id == proc_id) {
            *existing = shift_bits;
        } else {
            list.push((proc_id.clone(), shift_bits));
        }
        if self.subset_shifts.insert(owner.clone(), shift_bits) != Some(shift_bits) {
            self.dirty_subset_owners.insert(owner.clone());
        }
    }

    fn unregister_owner_subset(&mut self, owner: &CurveId, proc_id: &ProceduralCurveId) {
        let surviving = if let Some(list) = self.owner_subsets.get_mut(owner) {
            list.retain(|(id, _)| id != proc_id);
            let next = list.last().map(|&(_, bits)| bits);
            if list.is_empty() {
                self.owner_subsets.remove(owner);
            }
            next
        } else {
            None
        };
        match surviving {
            Some(bits) => {
                if self.subset_shifts.insert(owner.clone(), bits) != Some(bits) {
                    self.dirty_subset_owners.insert(owner.clone());
                }
            }
            None => {
                if self.subset_shifts.remove(owner).is_some() {
                    self.dirty_subset_owners.insert(owner.clone());
                }
            }
        }
    }

    fn attach_dirty_constructions(&mut self) -> Result<(), CodecError> {
        let dirty_ps: Vec<ProceduralSurfaceId> =
            self.dirty_attach_proc_surfaces.iter().cloned().collect();
        for ps_id in dirty_ps {
            let Some((Some(owner_id), ps_arc)) = self.raw_proc_surfaces.get(&ps_id).cloned() else {
                self.dirty_attach_proc_surfaces.remove(&ps_id);
                continue;
            };
            let Some(current_surface) = self
                .attached_surfaces
                .get(&owner_id)
                .or_else(|| self.raw_surfaces.get(&owner_id))
                .cloned()
            else {
                return Err(CodecError::malformed(format!(
                    "procedural surface {ps_id} names absent owner {owner_id}"
                )));
            };
            let already_attached_with_cache = matches!(
                &current_surface.geometry,
                SurfaceGeometry::Procedural {
                    construction,
                    cache: Some(_),
                } if *construction == ps_id
            );
            if !already_attached_with_cache {
                let mut attached = (*current_surface).clone();
                attached
                    .attach(&ps_arc)
                    .map_err(|err| CodecError::malformed(err.to_string()))?;
                if attached != *current_surface {
                    self.admits_tracker.remove_surface_carrier(&current_surface);
                    self.admits_tracker.add_surface_carrier(&attached);
                    self.attached_surfaces
                        .insert(owner_id.clone(), Arc::new(attached));
                    self.writebacks.surfaces.push(owner_id.clone());
                    self.notify_spring_watchers(owner_id.as_str());
                }
            }
            self.dirty_attach_proc_surfaces.remove(&ps_id);
        }

        let dirty_pc: Vec<ProceduralCurveId> =
            self.dirty_attach_proc_curves.iter().cloned().collect();
        for pc_id in dirty_pc {
            let Some((owner_id, pc_arc)) = self.proc_curves.get(&pc_id).and_then(|entry| {
                entry
                    .owner
                    .as_ref()
                    .map(|owner| (owner.clone(), Arc::clone(&entry.raw)))
            }) else {
                self.dirty_attach_proc_curves.remove(&pc_id);
                continue;
            };
            let Some(current_curve) = self.localized_curves.get(&owner_id).cloned() else {
                return Err(CodecError::malformed(format!(
                    "procedural curve {pc_id} names absent owner {owner_id}"
                )));
            };
            let already_attached_with_cache = matches!(
                &current_curve.geometry,
                CurveGeometry::Procedural {
                    construction,
                    cache: Some(_),
                } if *construction == pc_id
            );
            if !already_attached_with_cache {
                let mut attached = (*current_curve).clone();
                attached
                    .attach(&pc_arc)
                    .map_err(|err| CodecError::malformed(err.to_string()))?;
                if attached != *current_curve {
                    self.unlink_curve_construction(&owner_id, &current_curve);
                    self.link_curve_construction(&owner_id, &attached);
                    self.localized_curves
                        .insert(owner_id.clone(), Arc::new(attached));
                    self.writebacks.curves.push(owner_id.clone());
                    self.notify_spring_watchers(owner_id.as_str());
                }
            }
            self.construction_to_curves
                .entry(pc_id.clone())
                .or_default()
                .insert(owner_id);
            self.notify_spring_watchers(pc_id.as_str());
            self.dirty_attach_proc_curves.remove(&pc_id);
        }
        Ok(())
    }

    #[cfg(test)]
    fn attach_retained_constructions(&mut self) -> Result<(), CodecError> {
        let proc_surfaces: Vec<(ProceduralSurfaceId, SurfaceId, Arc<ProceduralSurface>)> = self
            .raw_proc_surfaces
            .iter()
            .filter_map(|(ps_id, (owner, ps))| {
                owner
                    .as_ref()
                    .map(|owner| (ps_id.clone(), owner.clone(), Arc::clone(ps)))
            })
            .collect();
        for (ps_id, owner_id, ps_arc) in proc_surfaces {
            let Some(current_surface) = self.raw_surfaces.get(&owner_id).cloned() else {
                return Err(CodecError::malformed(format!(
                    "procedural surface {ps_id} names absent owner {owner_id}"
                )));
            };
            let already_attached_with_cache = matches!(
                &current_surface.geometry,
                SurfaceGeometry::Procedural {
                    construction,
                    cache: Some(_),
                } if *construction == ps_id
            );
            if !already_attached_with_cache {
                let mut attached = (*current_surface).clone();
                attached
                    .attach(&ps_arc)
                    .map_err(|err| CodecError::malformed(err.to_string()))?;
                if attached != *current_surface {
                    self.admits_tracker.remove_surface_carrier(&current_surface);
                    self.admits_tracker.add_surface_carrier(&attached);
                    self.raw_surfaces
                        .insert(owner_id.clone(), Arc::new(attached));
                    self.notify_spring_watchers(owner_id.as_str());
                }
            }
            self.owner_to_proc_surfaces
                .entry(owner_id)
                .or_default()
                .insert(ps_id);
        }

        let proc_curves: Vec<(ProceduralCurveId, CurveId, Arc<ProceduralCurve>)> = self
            .proc_curve_order
            .iter()
            .filter_map(|pc_id| {
                let entry = self.proc_curves.get(pc_id)?;
                entry
                    .owner
                    .as_ref()
                    .map(|owner| (pc_id.clone(), owner.clone(), Arc::clone(&entry.raw)))
            })
            .collect();
        for (pc_id, owner_id, pc_arc) in proc_curves {
            let Some(current_curve) = self.localized_curves.get(&owner_id).cloned() else {
                return Err(CodecError::malformed(format!(
                    "procedural curve {pc_id} names absent owner {owner_id}"
                )));
            };
            let already_attached_with_cache = matches!(
                &current_curve.geometry,
                CurveGeometry::Procedural {
                    construction,
                    cache: Some(_),
                } if *construction == pc_id
            );
            if !already_attached_with_cache {
                let mut attached = (*current_curve).clone();
                attached
                    .attach(&pc_arc)
                    .map_err(|err| CodecError::malformed(err.to_string()))?;
                if attached != *current_curve {
                    self.unlink_curve_construction(&owner_id, &current_curve);
                    self.link_curve_construction(&owner_id, &attached);
                    self.localized_curves
                        .insert(owner_id.clone(), Arc::new(attached));
                    self.notify_spring_watchers(owner_id.as_str());
                }
            }
            self.construction_to_curves
                .entry(pc_id.clone())
                .or_default()
                .insert(owner_id);
            self.notify_spring_watchers(pc_id.as_str());
        }
        Ok(())
    }

    fn unlink_edge_deps(&mut self, id: &EdgeId, old: &Edge) {
        if let Some(old_curve) = old.curve() {
            if let Some(set) = self.curve_to_edges.get_mut(old_curve) {
                set.remove(id);
                if set.is_empty() {
                    self.curve_to_edges.remove(old_curve);
                }
            }
        }
        if let Some(ends) = old.ends.as_ref() {
            for vid in [&ends.start, &ends.end] {
                if let Some(set) = self.vertex_to_edges.get_mut(vid) {
                    set.remove(id);
                    if set.is_empty() {
                        self.vertex_to_edges.remove(vid);
                    }
                }
            }
        }
    }

    fn invalidate_edges_for_point(&mut self, point_id: &PointId) {
        if let Some(vertices) = self.point_to_vertices.get(point_id) {
            let vids: Vec<VertexId> = vertices.iter().cloned().collect();
            for vid in vids {
                self.invalidate_edges_for_vertex(&vid);
            }
        }
    }

    fn invalidate_edges_for_vertex(&mut self, vertex_id: &VertexId) {
        if let Some(edges) = self.vertex_to_edges.get(vertex_id) {
            for eid in edges {
                self.dirty_edges.insert(eid.clone());
            }
        }
    }

    fn invalidate_edges_for_curve(&mut self, curve_id: &CurveId) {
        if let Some(edges) = self.curve_to_edges.get(curve_id) {
            for eid in edges {
                self.dirty_edges.insert(eid.clone());
            }
        }
    }

    /// Returns the unique owning `CurveId` whose `geometry.procedural_construction()` names
    /// `pc_id` (`None` if zero or >= 2 curves state it), matching `geometry_admission.rs:193-201`.
    fn unique_owner_for_construction(&self, pc_id: &ProceduralCurveId) -> Option<CurveId> {
        let curves = self.construction_to_curves.get(pc_id)?;
        let claims = curves.iter().map(|curve| (pc_id.as_str(), curve));
        ProceduralOwners::from_claims(claims)
            .get(pc_id.as_str())
            .cloned()
    }

    /// Exact post-`project_edges`, post-subset `curve_use_hull` matching
    /// `cadmpeg_ir::index::ModelIndex::curve_use_hull` (`index.rs:448-463, 736-750`).
    fn curve_use_hull(&self, curve_id: &CurveId) -> Option<[f64; 2]> {
        let mut hull: Option<Option<[f64; 2]>> = None;
        let mut merge = |range: Option<[f64; 2]>| {
            hull = Some(match hull {
                None => range.map(|r| [r[0].min(r[1]), r[0].max(r[1])]),
                Some(Some(a)) => {
                    range.map(|b| [a[0].min(b[0]).min(b[1]), a[1].max(b[0]).max(b[1])])
                }
                Some(None) => None,
            });
        };
        if let Some(edges) = self.curve_to_edges.get(curve_id) {
            for eid in edges {
                if let Some(edge) = self.admitted_edges.get(eid) {
                    merge(
                        edge.param_range()
                            .map(cadmpeg_ir::scalar::FiniteVector::get),
                    );
                }
            }
        }
        if let Some(coedges) = self.curve_to_coedges.get(curve_id) {
            for cid in coedges {
                if let Some(coedge) = self.localized_coedges.get(cid) {
                    if let Some(use_curve) = coedge.use_curve.as_ref() {
                        merge(Some(use_curve.parameter_range.endpoints()));
                    }
                }
            }
        }
        hull.flatten()
    }

    fn build_spring_key(
        &self,
        owner: CurveId,
        raw_procedural: Arc<ProceduralCurve>,
        owner_curve: Arc<Curve>,
        hull: Option<[f64; 2]>,
    ) -> Result<(SpringEvalKey, Vec<Box<str>>), CodecError> {
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum SupportArenaProbe {
            Surface,
            ProcSurface,
            Curve,
            ProcCurve,
            Point,
            Pcurve,
        }
        const BASELINE_PROBES: [SupportArenaProbe; 6] = [
            SupportArenaProbe::Surface,
            SupportArenaProbe::ProcSurface,
            SupportArenaProbe::Curve,
            SupportArenaProbe::ProcCurve,
            SupportArenaProbe::Point,
            SupportArenaProbe::Pcurve,
        ];

        let mut worklist: Vec<String> = Vec::new();
        let mut seen: BTreeSet<String> = BTreeSet::new();

        if let ProceduralCurveDefinition::Spring(spring) = raw_procedural.definition() {
            for side in spring.support_context().sides() {
                if let Some(surface_id) = side.surface.as_ref() {
                    if seen.insert(surface_id.as_str().to_owned()) {
                        worklist.push(surface_id.as_str().to_owned());
                    }
                }
            }
        }

        let mut support_surfaces: Vec<(SurfaceId, Arc<Surface>)> = Vec::new();
        let mut support_proc_surfaces: Vec<(ProceduralSurfaceId, Arc<ProceduralSurface>)> =
            Vec::new();
        let mut support_curves: Vec<(CurveId, Arc<Curve>)> = Vec::new();
        let mut support_proc_curves: Vec<(ProceduralCurveId, Arc<ProceduralCurve>)> = Vec::new();
        let mut support_points: Vec<(PointId, Arc<Point>)> = Vec::new();
        let mut support_pcurves: Vec<(PcurveId, Arc<Pcurve>)> = Vec::new();

        // Use a dedicated scratch DecodeContext for identity-reference traversal so the
        // caller's real DecodeContext receives zero extra depth/entity charges.
        let scratch_arena = DecodeArena::new();
        let scratch_policy = DecodePolicy::default();
        let (scratch_ctx, _) =
            DecodeContext::from_root_bytes(&[], &scratch_arena, &scratch_policy)?;

        let enqueue = |target: &str, seen: &mut BTreeSet<String>, queue: &mut Vec<String>| {
            if seen.insert(target.to_owned()) {
                queue.push(target.to_owned());
            }
        };

        while let Some(id_str) = worklist.pop() {
            // Probe the kind-hinted arena first to avoid 5 redundant `try_from` + hash
            // probes on standard IDs, then fall back through the remaining arenas in exact
            // baseline priority order (support entities can reuse their parent kind prefix).
            let hint = match id_str
                .rsplit_once('#')
                .and_then(|(prefix, _)| prefix.rsplit([':', '/']).next())
            {
                Some("surface") => Some(SupportArenaProbe::Surface),
                Some("procedural_surface") => Some(SupportArenaProbe::ProcSurface),
                Some("curve") => Some(SupportArenaProbe::Curve),
                Some("procedural_curve") => Some(SupportArenaProbe::ProcCurve),
                Some("point") => Some(SupportArenaProbe::Point),
                Some("pcurve") => Some(SupportArenaProbe::Pcurve),
                _ => None,
            };

            let mut probe_order = [SupportArenaProbe::Surface; 6];
            let mut probe_len = 0_usize;
            if let Some(h) = hint {
                probe_order[probe_len] = h;
                probe_len = probe_len
                    .checked_add(1_usize)
                    .ok_or_else(|| CodecError::malformed("support probe index overflow"))?;
            }
            for arena in BASELINE_PROBES {
                if Some(arena) != hint {
                    probe_order[probe_len] = arena;
                    probe_len = probe_len
                        .checked_add(1_usize)
                        .ok_or_else(|| CodecError::malformed("support probe index overflow"))?;
                }
            }

            for arena in &probe_order[..probe_len] {
                match arena {
                    SupportArenaProbe::Surface => {
                        if let Ok(sid) = SurfaceId::try_from(id_str.clone()) {
                            if let Some(surface) = self
                                .attached_surfaces
                                .get(&sid)
                                .or_else(|| self.raw_surfaces.get(&sid))
                            {
                                support_surfaces.push((sid.clone(), Arc::clone(surface)));
                                if let Some(ps_ids) = self.owner_to_proc_surfaces.get(&sid) {
                                    for ps_id in ps_ids {
                                        enqueue(ps_id.as_str(), &mut seen, &mut worklist);
                                    }
                                }
                                if let Some(ps_id) = surface.geometry.procedural_construction() {
                                    enqueue(ps_id.as_str(), &mut seen, &mut worklist);
                                }
                                surface.visit_identity_references(&scratch_ctx, &mut |target| {
                                    enqueue(target, &mut seen, &mut worklist);
                                    Ok(())
                                })?;
                                break;
                            }
                        }
                    }
                    SupportArenaProbe::ProcSurface => {
                        if let Ok(ps_id) = ProceduralSurfaceId::try_from(id_str.clone()) {
                            if let Some((_, ps)) = self.raw_proc_surfaces.get(&ps_id) {
                                support_proc_surfaces.push((ps_id, Arc::clone(ps)));
                                ps.visit_identity_references(&scratch_ctx, &mut |target| {
                                    enqueue(target, &mut seen, &mut worklist);
                                    Ok(())
                                })?;
                                break;
                            }
                        }
                    }
                    SupportArenaProbe::Curve => {
                        if let Ok(cid) = CurveId::try_from(id_str.clone()) {
                            if let Some(curve) = self.localized_curves.get(&cid) {
                                support_curves.push((cid, Arc::clone(curve)));
                                if let Some(pc_id) = curve.geometry.procedural_construction() {
                                    enqueue(pc_id.as_str(), &mut seen, &mut worklist);
                                }
                                curve.visit_identity_references(&scratch_ctx, &mut |target| {
                                    enqueue(target, &mut seen, &mut worklist);
                                    Ok(())
                                })?;
                                break;
                            }
                        }
                    }
                    SupportArenaProbe::ProcCurve => {
                        if let Ok(pc_id) = ProceduralCurveId::try_from(id_str.clone()) {
                            if let Some(entry) = self.proc_curves.get(&pc_id) {
                                support_proc_curves.push((pc_id, Arc::clone(&entry.raw)));
                                entry.raw.visit_identity_references(
                                    &scratch_ctx,
                                    &mut |target| {
                                        enqueue(target, &mut seen, &mut worklist);
                                        Ok(())
                                    },
                                )?;
                                break;
                            }
                        }
                    }
                    SupportArenaProbe::Point => {
                        if let Ok(pt_id) = PointId::try_from(id_str.clone()) {
                            if let Some(pt) = self.raw_points.get(&pt_id) {
                                support_points.push((pt_id, Arc::clone(pt)));
                                break;
                            }
                        }
                    }
                    SupportArenaProbe::Pcurve => {
                        if let Ok(pcv_id) = PcurveId::try_from(id_str.clone()) {
                            if let Some(pcv) = self.raw_pcurves.get(&pcv_id) {
                                support_pcurves.push((pcv_id, Arc::clone(pcv)));
                                break;
                            }
                        }
                    }
                }
            }
        }

        support_surfaces.sort_by(|(a, _), (b, _)| a.cmp(b));
        support_proc_surfaces.sort_by(|(a, _), (b, _)| a.cmp(b));
        support_curves.sort_by(|(a, _), (b, _)| a.cmp(b));
        support_proc_curves.sort_by(|(a, _), (b, _)| a.cmp(b));
        support_points.sort_by(|(a, _), (b, _)| a.cmp(b));
        support_pcurves.sort_by(|(a, _), (b, _)| a.cmp(b));

        // Watch the spring itself, its owner curve, and every visited support ID.
        seen.insert(raw_procedural.id.as_str().to_owned());
        seen.insert(owner.as_str().to_owned());
        let watched: Vec<Box<str>> = seen.into_iter().map(String::into_boxed_str).collect();

        Ok((
            SpringEvalKey {
                owner,
                raw_procedural,
                owner_curve,
                curve_use_hull: hull.map(|[a, b]| [a.to_bits(), b.to_bits()]),
                linear_tol_bits: self.tolerances.linear.get().to_bits(),
                support_surfaces,
                support_proc_surfaces,
                support_curves,
                support_proc_curves,
                support_points,
                support_pcurves,
            },
            watched,
        ))
    }

    fn evaluate_spring_live(
        &mut self,
        ctx: &DecodeContext<'_>,
        pc_id: &ProceduralCurveId,
        key: SpringEvalKey,
    ) -> Result<Option<SpringCurvePayload>, CodecError> {
        bump_counter(&mut self.counters.spring_evals);
        let mut minimal = CadIr::empty();
        minimal.tolerances = self.tolerances;

        minimal.geometry.curves.push((*key.owner_curve).clone());
        for (_, curve) in &key.support_curves {
            if curve.id != key.owner_curve.id {
                minimal.geometry.curves.push((**curve).clone());
            }
        }
        minimal
            .geometry
            .procedural_curves
            .push((*key.raw_procedural).clone());
        for (_, proc_curve) in &key.support_proc_curves {
            if proc_curve.id != key.raw_procedural.id {
                minimal
                    .geometry
                    .procedural_curves
                    .push((**proc_curve).clone());
            }
        }
        for (_, surface) in &key.support_surfaces {
            minimal.geometry.surfaces.push((**surface).clone());
        }
        for (_, proc_surface) in &key.support_proc_surfaces {
            minimal
                .geometry
                .procedural_surfaces
                .push((**proc_surface).clone());
        }
        for (_, point) in &key.support_points {
            minimal.geometry.points.push((**point).clone());
        }
        for (_, pcurve) in &key.support_pcurves {
            minimal.geometry.pcurves.push((**pcurve).clone());
        }

        if let Some([lo_bits, hi_bits]) = key.curve_use_hull {
            let hull_edge_id = EdgeId::mint("f3d:brep:edge#hull").map_err(CodecError::malformed)?;
            minimal.geometry.edges.push(Edge::new(
                hull_edge_id,
                EdgeCarrier::new(
                    Some(key.owner.clone()),
                    Some([f64::from_bits(lo_bits), f64::from_bits(hi_bits)]),
                )
                .map_err(CodecError::malformed)?,
            ));
        }

        let index = ModelIndex::new_model_only(&minimal);
        let (result, trace) = ctx.record_trace(|| {
            geometry_admission::check_spring_candidate(
                ctx,
                &index,
                0,
                &minimal.geometry.procedural_curves[0],
                &minimal.geometry.curves[0],
            )
        });
        let replacement = result?.map(|(_, payload)| payload);
        if !trace.is_refused() {
            self.spring_cache.insert(
                pc_id.clone(),
                SpringCacheEntry {
                    key,
                    replacement: replacement.clone(),
                    trace,
                },
            );
        }
        Ok(replacement)
    }
}

#[cfg(test)]
fn prefixed_id(prefix: &str, id: &str) -> String {
    id.strip_prefix("f3d:")
        .map_or_else(|| id.to_owned(), |local| format!("f3d:{prefix}{local}"))
}

#[cfg(test)]
fn apply_member_prefix(
    ctx: &DecodeContext<'_>,
    prefix: &str,
    records: &mut Topology,
    unknowns: &mut Vec<UnknownRecord>,
    notes: &mut [Note],
) -> Result<(), CodecError> {
    if prefix.is_empty() {
        return Ok(());
    }
    let mut map = IdentityMap::new(|id: &str| Ok(prefixed_id(prefix, id)));
    *records = std::mem::take(records).rewrite_identities(ctx, &mut map)?;
    *unknowns = std::mem::take(unknowns).rewrite_identities(ctx, &mut map)?;
    map.finish()?;
    for note in notes {
        let id = match note {
            Note::LineEndpointOffCarrier { edge, .. } => edge,
            Note::SupportChart { curve, .. } | Note::SpringPcurve { curve } => curve,
        };
        *id = prefixed_id(prefix, id);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Tests (`T13`, `T14`)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_core::serde_erase::json;
    use cadmpeg_ir::geometry::analytic::LineCurve;
    use cadmpeg_ir::geometry::legacy_cache::LegacyCache;
    use cadmpeg_ir::geometry::nurbs::NurbsCurve;
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::FinitePoint3;
    use cadmpeg_ir::topology::{CoedgeUseCurve, EdgeEnds};

    fn make_line_curve(id: &str, origin: Point3, dir: Vector3) -> Curve {
        Curve::new(
            CurveId::mint(id).unwrap(),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(
                LineCurve::try_new(origin, dir).unwrap(),
            )),
        )
    }

    fn make_point(id: &str, pos: Point3) -> Point {
        Point::new(
            PointId::mint(id).unwrap(),
            FinitePoint3::new(pos).unwrap(),
            None,
        )
    }

    fn make_vertex(id: &str, point_id: &str) -> Vertex {
        Vertex::new(
            VertexId::mint(id).unwrap(),
            PointId::mint(point_id).unwrap(),
        )
    }

    fn make_edge(id: &str, curve_id: &str, range: [f64; 2], v0: &str, v1: &str) -> Edge {
        Edge {
            ends: Some(EdgeEnds::new(
                VertexId::mint(v0).unwrap(),
                VertexId::mint(v1).unwrap(),
            )),
            ..Edge::new(
                EdgeId::mint(id).unwrap(),
                EdgeCarrier::new(Some(CurveId::mint(curve_id).unwrap()), Some(range)).unwrap(),
            )
        }
    }

    /// Builds a spring curve whose solved NURBS line spans x in [0, 10] for t in [0, 10],
    /// with a support pcurve on z=0 plane matching x in [0, 5] at t in [0, 5], and diverging
    /// for t > 5 (e.g., pcurve maps t=10 to x=50 instead of x=10).
    ///
    /// - When `curve_use_hull` is `[0, 5]`: endpoints match -> NO replacement / NO spring note.
    /// - When `curve_use_hull` is `[0, 10]`: endpoint t=10 misses -> pcurve stripped & `SpringPcurve` note!
    fn make_spring_fixture() -> (Curve, Surface, ProceduralCurve) {
        let curve_id = CurveId::mint("f3d:brep:curve#spring").unwrap();
        let proc_id = ProceduralCurveId::mint("f3d:brep:construction#spring").unwrap();
        let surf_id = SurfaceId::mint("f3d:brep:surface#plane").unwrap();

        // Solved curve: linear NURBS x(t) = t on [0, 10].
        let curve = Curve {
            parameter_range: Some(IncreasingParameterInterval::new([0.0, 10.0]).unwrap()),
            ..Curve::new(
                curve_id.clone(),
                CurveGeometry::Procedural {
                    construction: proc_id.clone(),
                    cache: Some(SolvedCurveGeometry::Nurbs(
                        NurbsCurve::from_lanes(
                            1,
                            vec![0.0, 0.0, 10.0, 10.0],
                            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(10.0, 0.0, 0.0)],
                            None,
                            false,
                        )
                        .unwrap(),
                    )),
                },
            )
        };

        let surface: Surface = json::from_value(cadmpeg_core::json!({
            "id": surf_id.as_str(),
            "geometry": {
                "kind": "solved",
                "value": {
                    "kind": "plane",
                    "origin": {"x": 0.0, "y": 0.0, "z": 0.0},
                    "normal": {"x": 0.0, "y": 0.0, "z": 1.0},
                    "u_axis": {"x": 1.0, "y": 0.0, "z": 0.0}
                }
            }
        }))
        .unwrap();

        // Piecewise linear NURBS pcurve on [0, 10] with knot at 5.0:
        // t in [0, 5] -> (u=t, v=0) [exact match!]
        // t = 10 -> (u=50, v=0) [misses curve(10) = (10, 0, 0) by 40mm!]
        let def: ProceduralCurveDefinition = json::from_value(cadmpeg_core::json!({
            "kind": "spring",
            "direction": 0,
            "layout": {
                "kind": "cache_first",
                "context": {
                    "sides": [
                        {
                            "surface": surf_id.as_str(),
                            "pcurve": {
                                "geometry": {
                                    "kind": "nurbs",
                                    "degree": 1,
                                    "knots": [0.0, 0.0, 5.0, 10.0, 10.0],
                                    "periodic": false,
                                    "poles": {
                                        "kind": "polynomial",
                                        "points": [
                                            {"u": 0.0, "v": 0.0},
                                            {"u": 5.0, "v": 0.0},
                                            {"u": 50.0, "v": 0.0}
                                        ]
                                    }
                                }
                            }
                        },
                        {}
                    ],
                    "parameter_range": [0.0, 10.0],
                    "discontinuities": [[], [], []]
                },
                "form": {
                    "revision": 23000,
                    "cache": {"kind": "solved_cache", "fit_tolerance": 0.0},
                    "support_bounds": [[null, null, null, null], [null, null, null, null]],
                    "solved_range": [null, null],
                    "extension": 0
                }
            }
        }))
        .unwrap();

        let proc_curve = ProceduralCurve::new(proc_id, def);
        (curve, surface, proc_curve)
    }

    #[test]
    fn point_only_edit_on_unchanged_line_edge_updates_projection_and_off_carrier_notes() {
        // T13: Point-only edit on an unchanged ordinary line edge invalidates ONLY that
        // affected edge via Point -> Vertex -> Edge reverse deps, recomputing from raw
        // pre-admission Edge.param_range and updating both param_range and LineEndpointOffCarrier.
        crate::test_support::with_decode_context(|ctx| {
            let mut state = RetentionAdmissionState::new(Tolerances::default());

            // Unrelated line edge that MUST NOT be re-projected when p1 moves.
            state.upsert_curve(make_line_curve(
                "f3d:brep:curve#other",
                Point3::new(0.0, 100.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
            ));
            state.upsert_point(make_point(
                "f3d:brep:point#o0",
                Point3::new(0.0, 100.0, 0.0),
            ));
            state.upsert_point(make_point(
                "f3d:brep:point#o1",
                Point3::new(5.0, 100.0, 0.0),
            ));
            state.upsert_vertex(make_vertex("f3d:brep:vertex#o0", "f3d:brep:point#o0"));
            state.upsert_vertex(make_vertex("f3d:brep:vertex#o1", "f3d:brep:point#o1"));
            state.upsert_edge(make_edge(
                "f3d:brep:edge#other",
                "f3d:brep:curve#other",
                [0.0, 5.0],
                "f3d:brep:vertex#o0",
                "f3d:brep:vertex#o1",
            ));

            // Target line edge: origin (10, 0, 0), dir (1, 0, 0), stored range [-2, 4].
            state.upsert_curve(make_line_curve(
                "f3d:brep:curve#line",
                Point3::new(10.0, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
            ));
            state.upsert_point(make_point("f3d:brep:point#0", Point3::new(8.0, 0.0, 0.0)));
            state.upsert_point(make_point("f3d:brep:point#1", Point3::new(14.0, 0.0, 0.0)));
            state.upsert_vertex(make_vertex("f3d:brep:vertex#0", "f3d:brep:point#0"));
            state.upsert_vertex(make_vertex("f3d:brep:vertex#1", "f3d:brep:point#1"));
            let target_edge_id = EdgeId::mint("f3d:brep:edge#line").unwrap();
            state.upsert_edge(make_edge(
                "f3d:brep:edge#line",
                "f3d:brep:curve#line",
                [-2.0, 4.0],
                "f3d:brep:vertex#0",
                "f3d:brep:vertex#1",
            ));

            // Step 1: exact match -> 0 projected, 0 notes.
            let out1 = state.admit(ctx).unwrap();
            assert_eq!(out1.projected_ends, 0);
            assert!(out1.notes.is_empty());
            assert_eq!(
                state
                    .admitted_edge(&target_edge_id)
                    .unwrap()
                    .param_range()
                    .unwrap()
                    .get(),
                [-2.0, 4.0]
            );

            // Step 2: Point-only edit moving point#1 off the line to (20, 1, 0).
            // Edge & Vertex are UNCHANGED!
            state.reset_counters();
            state.upsert_point(make_point("f3d:brep:point#1", Point3::new(20.0, 1.0, 0.0)));
            let out2 = state.admit(ctx).unwrap();
            assert_eq!(
                state.counters().edge_projections,
                1,
                "only the 1 affected edge re-projected"
            );
            assert_eq!(out2.projected_ends, 1);
            assert_eq!(
                state
                    .admitted_edge(&target_edge_id)
                    .unwrap()
                    .param_range()
                    .unwrap()
                    .get(),
                [-2.0, 10.0]
            );
            assert_eq!(
                out2.notes,
                vec![Note::LineEndpointOffCarrier {
                    edge: "f3d:brep:edge#line".to_owned(),
                    end: 1,
                    retained: false,
                }]
            );

            // Step 3: Point-only edit moving point#1 back to (14, 0, 0).
            // MUST recompute from RAW pre-admission [-2, 4] (NOT previously projected [-2, 10]!),
            // clearing both projected_ends and LineEndpointOffCarrier notes!
            state.reset_counters();
            state.upsert_point(make_point("f3d:brep:point#1", Point3::new(14.0, 0.0, 0.0)));
            let out3 = state.admit(ctx).unwrap();
            assert_eq!(state.counters().edge_projections, 1);
            assert_eq!(out3.projected_ends, 0);
            assert!(out3.notes.is_empty());
            assert_eq!(
                state
                    .admitted_edge(&target_edge_id)
                    .unwrap()
                    .param_range()
                    .unwrap()
                    .get(),
                [-2.0, 4.0]
            );
        });
    }

    #[test]
    fn spring_supports_trim_edits_both_directions_and_second_edge_hull_with_trace_replay() {
        // T13: Edge trim-only edits [0, 5] <-> [0, 10] AND second edge joining/leaving carrier
        // invalidate curve_use_hull and ALWAYS re-evaluate from RAW spring definition, while
        // unchanged steps hit the spring cache and replay DecodeTrace!
        crate::test_support::with_decode_context(|ctx| {
            let (curve, surface, proc_curve) = make_spring_fixture();
            let curve_id = curve.id.clone();
            let proc_id = proc_curve.id.clone();

            let mut state = RetentionAdmissionState::new(Tolerances::default());
            state.upsert_surface(surface);
            state.upsert_curve(curve);
            state.upsert_procedural_curve(Some(curve_id.clone()), proc_curve);

            let e1_id = EdgeId::mint("f3d:brep:edge#1").unwrap();
            let e2_id = EdgeId::mint("f3d:brep:edge#2").unwrap();

            // Step 1: Edge 1 trim [0, 5] -> endpoints match -> NO spring replacement.
            state.upsert_edge(Edge::new(
                e1_id.clone(),
                EdgeCarrier::new(Some(curve_id.clone()), Some([0.0, 5.0])).unwrap(),
            ));
            let usage_before_miss = ctx.usage();
            let out1 = state.admit(ctx).unwrap();
            let usage_after_miss = ctx.usage();
            assert!(out1.notes.is_empty());
            assert!(out1.replaced_springs.is_empty());
            assert_eq!(state.counters().spring_evals, 1);
            assert_eq!(state.counters().spring_cache_hits, 0);

            // Step 1b: Re-admitting with unchanged inputs hits spring cache & replays exact DecodeTrace!
            let out1b = state.admit(ctx).unwrap();
            let usage_after_hit = ctx.usage();
            assert_eq!(out1b, out1);
            assert_eq!(state.counters().spring_evals, 1);
            assert_eq!(state.counters().spring_cache_hits, 1);
            assert_eq!(
                usage_after_hit.entities - usage_after_miss.entities,
                usage_after_miss.entities - usage_before_miss.entities,
                "spring cache hit must replay exact entity charges"
            );
            assert_eq!(
                usage_after_hit.retained - usage_after_miss.retained,
                usage_after_miss.retained - usage_before_miss.retained,
                "spring cache hit must replay exact retained-byte charges"
            );

            // Step 2: Trim-only edit [0, 5] -> [0, 10] -> endpoint 10 misses -> stripped!
            state.upsert_edge(Edge::new(
                e1_id.clone(),
                EdgeCarrier::new(Some(curve_id.clone()), Some([0.0, 10.0])).unwrap(),
            ));
            let out2 = state.admit(ctx).unwrap();
            assert_eq!(out2.replaced_springs, vec![proc_id.clone()]);
            assert_eq!(
                out2.notes,
                vec![Note::SpringPcurve {
                    curve: proc_id.as_str().to_owned(),
                }]
            );
            let ProceduralCurveDefinition::Spring(admitted_s2) = state
                .admitted_procedural_curve(&proc_id)
                .unwrap()
                .definition()
            else {
                panic!("spring");
            };
            assert!(admitted_s2.support_context().sides()[0].pcurve.is_none());

            // Step 3: Trim-only edit BACK [0, 10] -> [0, 5]!
            // MUST evaluate from RAW spring definition (whose pcurve is STILL present!) so
            // pcurve is restored and NO spring note is emitted!
            state.upsert_edge(Edge::new(
                e1_id.clone(),
                EdgeCarrier::new(Some(curve_id.clone()), Some([0.0, 5.0])).unwrap(),
            ));
            let out3 = state.admit(ctx).unwrap();
            assert!(out3.replaced_springs.is_empty());
            assert!(out3.notes.is_empty());
            let ProceduralCurveDefinition::Spring(admitted_s3) = state
                .admitted_procedural_curve(&proc_id)
                .unwrap()
                .definition()
            else {
                panic!("spring");
            };
            assert!(
                admitted_s3.support_context().sides()[0].pcurve.is_some(),
                "pcurve must be preserved from RAW spring definition after trim shrinks back"
            );

            // Step 4: Second edge joins carrier with range [5, 10] -> hull widens to [0, 10] -> stripped!
            state.upsert_edge(Edge::new(
                e2_id.clone(),
                EdgeCarrier::new(Some(curve_id.clone()), Some([5.0, 10.0])).unwrap(),
            ));
            let out4 = state.admit(ctx).unwrap();
            assert_eq!(out4.replaced_springs, vec![proc_id.clone()]);
            assert_eq!(
                out4.notes,
                vec![Note::SpringPcurve {
                    curve: proc_id.as_str().to_owned(),
                }]
            );

            // Step 5: Second edge leaves carrier -> hull shrinks back to [0, 5] -> passes again!
            state.remove_edge(&e2_id);
            let out5 = state.admit(ctx).unwrap();
            assert!(out5.replaced_springs.is_empty());
            assert!(out5.notes.is_empty());
        });
    }

    #[test]
    fn multi_curve_and_multi_source_emit_exact_baseline_edge_support_spring_order() {
        // T13: Curve c1 produces a SpringPcurve note, Curve c2 produces a SupportChart note,
        // and an edge produces a LineEndpointOffCarrier note.
        // Baseline order MUST be: all edge notes -> all support notes -> all spring notes,
        // source by source (even though c1 precedes c2 in procedural_curves!).
        crate::test_support::with_decode_context(|ctx| {
            let build_source = |tag: &str| -> SourceAdmissionOutput {
                let mut state = RetentionAdmissionState::new(Tolerances::default());

                // 1. Spring curve c1 (placed FIRST in procedural_curves!).
                let (mut spring_curve, surface, mut spring_proc) = make_spring_fixture();
                spring_curve.id = CurveId::mint(format!("f3d:{tag}:curve#c1")).unwrap();
                spring_proc.id = ProceduralCurveId::mint(format!("f3d:{tag}:proc#c1")).unwrap();
                if let CurveGeometry::Procedural { construction, .. } = &mut spring_curve.geometry {
                    *construction = spring_proc.id.clone();
                }
                state.upsert_surface(surface);
                state.upsert_curve(spring_curve.clone());
                state.upsert_procedural_curve(Some(spring_curve.id.clone()), spring_proc.clone());
                state.upsert_edge(Edge::new(
                    EdgeId::mint(format!("f3d:{tag}:edge#spring")).unwrap(),
                    EdgeCarrier::new(Some(spring_curve.id.clone()), Some([0.0, 10.0])).unwrap(),
                ));

                // 2. Support-note curve c2 (placed SECOND in procedural_curves!).
                let c2_ir = cadmpeg_test_support::intersection::unbound_support(false, true);
                let mut c2_proc = c2_ir.geometry.procedural_curves[0].clone();
                c2_proc.id = ProceduralCurveId::mint(format!("f3d:{tag}:proc#c2")).unwrap();
                state.upsert_procedural_curve(None, c2_proc);

                // 3. Off-carrier line edge (placed AFTER spring edge).
                let line_cid = format!("f3d:{tag}:curve#line");
                let p0 = format!("f3d:{tag}:point#0");
                let p1 = format!("f3d:{tag}:point#1");
                let v0 = format!("f3d:{tag}:vertex#0");
                let v1 = format!("f3d:{tag}:vertex#1");
                let eid = format!("f3d:{tag}:edge#line");
                state.upsert_curve(make_line_curve(
                    &line_cid,
                    Point3::new(10.0, 0.0, 0.0),
                    Vector3::new(1.0, 0.0, 0.0),
                ));
                state.upsert_point(make_point(&p0, Point3::new(8.0, 0.0, 0.0)));
                state.upsert_point(make_point(&p1, Point3::new(20.0, 1.0, 0.0)));
                state.upsert_vertex(make_vertex(&v0, &p0));
                state.upsert_vertex(make_vertex(&v1, &p1));
                state.upsert_edge(make_edge(&eid, &line_cid, [-2.0, 4.0], &v0, &v1));

                let out = state.admit(ctx).unwrap();
                SourceAdmissionOutput {
                    projected_ends: out.projected_ends,
                    notes: out.notes,
                }
            };

            let src_a = build_source("srca");
            assert_eq!(
                src_a.notes,
                vec![
                    Note::LineEndpointOffCarrier {
                        edge: "f3d:srca:edge#line".to_owned(),
                        end: 1,
                        retained: false,
                    },
                    Note::SupportChart {
                        curve: "f3d:srca:proc#c2".to_owned(),
                        side: 0,
                    },
                    Note::SpringPcurve {
                        curve: "f3d:srca:proc#c1".to_owned(),
                    },
                ]
            );

            let src_b = build_source("srcb");
            let (total_projected, merged) = merge_multi_source_notes(&[src_a, src_b]);
            assert_eq!(total_projected, 2);
            assert_eq!(
                merged,
                vec![
                    // Source A: edge -> support -> spring
                    Note::LineEndpointOffCarrier {
                        edge: "f3d:srca:edge#line".to_owned(),
                        end: 1,
                        retained: false,
                    },
                    Note::SupportChart {
                        curve: "f3d:srca:proc#c2".to_owned(),
                        side: 0,
                    },
                    Note::SpringPcurve {
                        curve: "f3d:srca:proc#c1".to_owned(),
                    },
                    // Source B: edge -> support -> spring
                    Note::LineEndpointOffCarrier {
                        edge: "f3d:srcb:edge#line".to_owned(),
                        end: 1,
                        retained: false,
                    },
                    Note::SupportChart {
                        curve: "f3d:srcb:proc#c2".to_owned(),
                        side: 0,
                    },
                    Note::SpringPcurve {
                        curve: "f3d:srcb:proc#c1".to_owned(),
                    },
                ]
            );
        });
    }

    #[test]
    fn reversed_zero_to_two_subset_localizes_with_plus_two_shift_and_full_patch_prefix_schedule() {
        // T14: Reversed subset [0, 2] has first == 0, sense == false => shift = +2.0.
        // Verifies per-owner incremental localization on Curve knots/range, Edge param_range,
        // and Coedge use_curve.parameter_range, plus FullPatch post-admission member prefixing.
        crate::test_support::with_decode_context(|ctx| {
            let curve_id = CurveId::mint("f3d:brep:curve#sub").unwrap();
            let proc_id = ProceduralCurveId::mint("f3d:brep:proc#sub").unwrap();
            let edge_id = EdgeId::mint("f3d:brep:edge#sub").unwrap();
            let coedge_id = CoedgeId::mint("f3d:brep:coedge#sub").unwrap();

            let raw_curve = Curve {
                parameter_range: Some(IncreasingParameterInterval::new([-2.0, 0.0]).unwrap()),
                ..Curve::new(
                    curve_id.clone(),
                    CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                        NurbsCurve::from_lanes(
                            1,
                            vec![-2.0, -2.0, 0.0, 0.0],
                            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(2.0, 0.0, 0.0)],
                            None,
                            false,
                        )
                        .unwrap(),
                    )),
                )
            };
            let subset_def: ProceduralCurveDefinition = json::from_value(cadmpeg_core::json!({
                "kind": "subset",
                "source": "f3d:brep:curve#base",
                "parameter_range": [0.0, 2.0],
                "sense": false
            }))
            .unwrap();
            let proc_curve = ProceduralCurve::new(proc_id.clone(), subset_def);
            assert_eq!(subset_shift(&proc_curve), Some(2.0));

            let raw_edge = Edge::new(
                edge_id.clone(),
                EdgeCarrier::new(Some(curve_id.clone()), Some([-2.0, 0.0])).unwrap(),
            );
            let raw_coedge = Coedge {
                use_curve: Some(CoedgeUseCurve {
                    curve: curve_id.clone(),
                    parameter_range: ParameterInterval::new([-2.0, 0.0]).unwrap(),
                }),
                ..Coedge::new(
                    coedge_id.clone(),
                    cadmpeg_ir::ids::LoopId::mint("f3d:brep:loop#1").unwrap(),
                    edge_id.clone(),
                    coedge_id.clone(),
                    cadmpeg_ir::topology::Sense::Forward,
                )
            };

            let mut state = RetentionAdmissionState::new(Tolerances::default());
            state.upsert_curve(raw_curve.clone());
            state.upsert_edge(raw_edge.clone());
            state.upsert_coedge(raw_coedge.clone());
            state.upsert_procedural_curve(Some(curve_id.clone()), proc_curve.clone());

            let mut topo = Topology::default();
            topo.curves.push(raw_curve);
            topo.edges.push(raw_edge);
            topo.coedges.push(raw_coedge);
            topo.procedural_curves.push(proc_curve);

            let mut unknowns = Vec::new();
            let outcome = state
                .run_full_patch_schedule(ctx, &mut topo, &mut unknowns, 0, "m1/")
                .unwrap();
            assert_eq!(outcome.projected_ends, 0);
            assert!(outcome.notes.is_empty());
            assert_eq!(state.counters().subset_curve_localizations, 1);
            assert_eq!(state.counters().subset_edge_localizations, 1);
            assert_eq!(state.counters().subset_coedge_localizations, 1);

            // Post-admission localized parameters shifted by +2.0: [-2, 0] -> [0, 2],
            // AND attached as `CurveGeometry::Procedural { construction, cache: Some(Nurbs) }`!
            assert_eq!(topo.curves[0].id.as_str(), "f3d:m1/brep:curve#sub");
            assert_eq!(
                topo.curves[0].parameter_range.unwrap().endpoints(),
                [0.0, 2.0]
            );
            let CurveGeometry::Procedural {
                construction,
                cache: Some(SolvedCurveGeometry::Nurbs(nurbs)),
            } = &topo.curves[0].geometry
            else {
                panic!("expected attached procedural subset curve with NURBS cache");
            };
            assert_eq!(construction.as_str(), "f3d:m1/brep:proc#sub");
            assert_eq!(nurbs.knots().as_slice(), &[0.0, 0.0, 2.0, 2.0]);
            assert_eq!(topo.edges[0].id.as_str(), "f3d:m1/brep:edge#sub");
            assert_eq!(topo.edges[0].param_range().unwrap().get(), [0.0, 2.0]);
            assert_eq!(
                topo.coedges[0]
                    .use_curve
                    .as_ref()
                    .unwrap()
                    .parameter_range
                    .endpoints(),
                [0.0, 2.0]
            );

            // Unlocalized internal state still keeps unprefixed IDs and exact localized curves.
            assert_eq!(
                state
                    .localized_curve(&curve_id)
                    .unwrap()
                    .parameter_range
                    .unwrap()
                    .endpoints(),
                [0.0, 2.0]
            );
            assert_eq!(
                state
                    .admitted_edge(&edge_id)
                    .unwrap()
                    .param_range()
                    .unwrap()
                    .get(),
                [0.0, 2.0]
            );
            assert_eq!(
                state
                    .localized_coedge(&coedge_id)
                    .unwrap()
                    .use_curve
                    .as_ref()
                    .unwrap()
                    .parameter_range
                    .endpoints(),
                [0.0, 2.0]
            );
        });
    }

    #[test]
    fn admits_tracker_rejects_duplicate_and_conflicting_procedural_constructions() {
        // T14: Duplicate procedural construction IDs, duplicate owning carriers, and
        // conflicting carrier references are all rejected cleanly, and removing the
        // offending record restores validity.
        let mut tracker = AdmitsTracker::new();

        let c1_id = CurveId::mint("f3d:brep:curve#1").unwrap();
        let c2_id = CurveId::mint("f3d:brep:curve#2").unwrap();
        let pc1_id = ProceduralCurveId::mint("f3d:brep:proc#1").unwrap();
        let pc2_id = ProceduralCurveId::mint("f3d:brep:proc#2").unwrap();

        let make_proc_curve = |id: &ProceduralCurveId| {
            ProceduralCurve::new(
                id.clone(),
                ProceduralCurveDefinition::Exact {
                    cache: Some(LegacyCache::try_new(0.0).unwrap()),
                },
            )
        };
        let make_carrier = |cid: &CurveId, pcid: &ProceduralCurveId| {
            Curve::new(
                cid.clone(),
                CurveGeometry::Procedural {
                    construction: pcid.clone(),
                    cache: None,
                },
            )
        };

        let c1 = make_carrier(&c1_id, &pc1_id);
        let c2_conflict = make_carrier(&c2_id, &pc1_id);
        let pc1 = make_proc_curve(&pc1_id);
        let pc2 = make_proc_curve(&pc2_id);

        // Valid single owner.
        tracker.add_curve_carrier(&c1);
        tracker.add_procedural_curve(&c1_id, &pc1);
        assert_eq!(tracker.validate(), Ok(()));

        // 1. Conflicting carrier: c2 also states pc1 which belongs to c1.
        tracker.add_curve_carrier(&c2_conflict);
        assert_eq!(
            tracker.validate(),
            Err(AdmitsConflict::ConflictingCurveCarrier {
                construction: pc1_id.as_str().to_owned(),
                expected_owner: c1_id.as_str().to_owned(),
            })
        );
        tracker.remove_curve_carrier(&c2_conflict);
        assert_eq!(tracker.validate(), Ok(()));

        // 2. Duplicate procedural construction ID.
        tracker.add_procedural_curve(&c2_id, &pc1);
        assert_eq!(
            tracker.validate(),
            Err(AdmitsConflict::DuplicateProceduralCurve(
                pc1_id.as_str().to_owned()
            ))
        );
        tracker.remove_procedural_curve(&c2_id, &pc1);
        assert_eq!(tracker.validate(), Ok(()));

        // 3. Duplicate owner carrier: c1 owns both pc1 and pc2.
        tracker.add_procedural_curve(&c1_id, &pc2);
        assert!(matches!(
            tracker.validate(),
            Err(AdmitsConflict::DuplicateCurveOwner { ref owner, .. }) if owner == c1_id.as_str()
        ));
        tracker.remove_procedural_curve(&c1_id, &pc2);
        assert_eq!(tracker.validate(), Ok(()));
        assert_eq!(tracker.curves.carrier_conflicts, 0);
    }

    #[test]
    fn full_patch_attaches_pre_attachment_subset_and_spring_carriers_and_admits_spring() {
        // Verifies FullPatch runs: localize -> charge_entities -> attach_constructions ->
        // admit (including spring_supports on a pre-attachment raw Solved spring curve!) ->
        // post-admission member prefixing.
        crate::test_support::with_decode_context(|ctx| {
            let sub_curve_id = CurveId::mint("f3d:brep:curve#sub").unwrap();
            let sub_proc_id = ProceduralCurveId::mint("f3d:brep:proc#sub").unwrap();
            let sub_raw_curve = Curve {
                parameter_range: Some(IncreasingParameterInterval::new([-2.0, 0.0]).unwrap()),
                ..Curve::new(
                    sub_curve_id.clone(),
                    CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                        NurbsCurve::from_lanes(
                            1,
                            vec![-2.0, -2.0, 0.0, 0.0],
                            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(2.0, 0.0, 0.0)],
                            None,
                            false,
                        )
                        .unwrap(),
                    )),
                )
            };
            let sub_proc = ProceduralCurve::new(
                sub_proc_id.clone(),
                json::from_value(cadmpeg_core::json!({
                    "kind": "subset",
                    "source": "f3d:brep:curve#base",
                    "parameter_range": [0.0, 2.0],
                    "sense": false
                }))
                .unwrap(),
            );

            // Pre-attachment raw Solved spring curve (NOT yet CurveGeometry::Procedural!).
            let (attached_spring_curve, surface, spring_proc) = make_spring_fixture();
            let spring_curve_id = attached_spring_curve.id.clone();
            let spring_proc_id = spring_proc.id.clone();
            let CurveGeometry::Procedural {
                cache: Some(solved_spring_geom),
                ..
            } = attached_spring_curve.geometry
            else {
                panic!("spring fixture has solved cache");
            };
            let spring_raw_curve = Curve {
                parameter_range: attached_spring_curve.parameter_range,
                ..Curve::new(
                    spring_curve_id.clone(),
                    CurveGeometry::Solved(solved_spring_geom),
                )
            };
            let spring_edge = Edge::new(
                EdgeId::mint("f3d:brep:edge#spring").unwrap(),
                EdgeCarrier::new(Some(spring_curve_id.clone()), Some([0.0, 10.0])).unwrap(),
            );

            let mut state = RetentionAdmissionState::new(Tolerances::default());
            state.upsert_surface(surface.clone());
            state.upsert_curve(sub_raw_curve.clone());
            state.upsert_procedural_curve(Some(sub_curve_id.clone()), sub_proc.clone());
            state.upsert_curve(spring_raw_curve.clone());
            state.upsert_procedural_curve(Some(spring_curve_id.clone()), spring_proc.clone());
            state.upsert_edge(spring_edge.clone());

            let mut topo = Topology::default();
            topo.surfaces.push(surface);
            topo.curves.push(sub_raw_curve);
            topo.curves.push(spring_raw_curve);
            topo.edges.push(spring_edge);
            topo.procedural_curves.push(sub_proc);
            topo.procedural_curves.push(spring_proc);

            let mut unknowns = Vec::new();
            let outcome = state
                .run_full_patch_schedule(ctx, &mut topo, &mut unknowns, 0, "m2/")
                .unwrap();

            // Both curves MUST be attached as CurveGeometry::Procedural with member prefix!
            assert!(matches!(
                &topo.curves[0].geometry,
                CurveGeometry::Procedural {
                    construction,
                    cache: Some(SolvedCurveGeometry::Nurbs(nurbs)),
                } if construction.as_str() == "f3d:m2/brep:proc#sub"
                    && nurbs.knots().as_slice() == [0.0, 0.0, 2.0, 2.0]
            ));
            assert!(matches!(
                &topo.curves[1].geometry,
                CurveGeometry::Procedural {
                    construction,
                    cache: Some(SolvedCurveGeometry::Nurbs(_)),
                } if construction.as_str() == "f3d:m2/brep:construction#spring"
            ));

            // Pre-attachment Spring MUST NOT be skipped: unresolved pcurve stripped + prefixed note!
            assert_eq!(outcome.replaced_springs, vec![spring_proc_id]);
            assert_eq!(
                outcome.notes,
                vec![Note::SpringPcurve {
                    curve: "f3d:m2/brep:construction#spring".to_owned(),
                }]
            );
            let ProceduralCurveDefinition::Spring(admitted_spring) =
                topo.procedural_curves[1].definition()
            else {
                panic!("spring");
            };
            assert!(admitted_spring.support_context().sides()[0]
                .pcurve
                .is_none());

            // Missing owner is cleanly rejected by FullPatch attachment.
            let mut missing_owner_state = RetentionAdmissionState::new(Tolerances::default());
            let orphan_pc = ProceduralCurve::new(
                ProceduralCurveId::mint("f3d:brep:proc#orphan").unwrap(),
                ProceduralCurveDefinition::Exact { cache: None },
            );
            missing_owner_state.upsert_procedural_curve(
                Some(CurveId::mint("f3d:brep:curve#absent").unwrap()),
                orphan_pc.clone(),
            );
            let mut empty_topo = Topology::default();
            empty_topo.procedural_curves.push(orphan_pc);
            assert!(missing_owner_state
                .run_full_patch_schedule(ctx, &mut empty_topo, &mut unknowns, 0, "")
                .is_err());

            // Direct procedural curve (cache: None) with fit tolerance is rejected on attach.
            let mut direct_fit_state = RetentionAdmissionState::new(Tolerances::default());
            let direct_cid = CurveId::mint("f3d:brep:curve#direct").unwrap();
            let direct_pcid = ProceduralCurveId::mint("f3d:brep:proc#direct").unwrap();
            let direct_curve = Curve::new(
                direct_cid.clone(),
                CurveGeometry::Procedural {
                    construction: direct_pcid.clone(),
                    cache: None,
                },
            );
            let fitted_pc = ProceduralCurve::new(
                direct_pcid,
                ProceduralCurveDefinition::Exact {
                    cache: Some(LegacyCache::try_new(1.0e-4).unwrap()),
                },
            );
            direct_fit_state.upsert_curve(direct_curve.clone());
            direct_fit_state.upsert_procedural_curve(Some(direct_cid), fitted_pc.clone());
            let mut direct_topo = Topology::default();
            direct_topo.curves.push(direct_curve);
            direct_topo.procedural_curves.push(fitted_pc);
            assert!(direct_fit_state
                .run_full_patch_schedule(ctx, &mut direct_topo, &mut unknowns, 0, "")
                .is_err());
        });
    }

    #[test]
    fn procedural_surface_owner_reassignment_clears_stale_surface_to_proc_surface() {
        let s1_id = SurfaceId::mint("f3d:brep:surface#1").unwrap();
        let s2_id = SurfaceId::mint("f3d:brep:surface#2").unwrap();
        let ps1_id = ProceduralSurfaceId::mint("f3d:brep:proc-surf#1").unwrap();

        let make_plane = |id: &SurfaceId| -> Surface {
            json::from_value(cadmpeg_core::json!({
                "id": id.as_str(),
                "geometry": {
                    "kind": "solved",
                    "value": {
                        "kind": "plane",
                        "origin": {"x": 0.0, "y": 0.0, "z": 0.0},
                        "normal": {"x": 0.0, "y": 0.0, "z": 1.0},
                        "u_axis": {"x": 1.0, "y": 0.0, "z": 0.0}
                    }
                }
            }))
            .unwrap()
        };
        let ps1: ProceduralSurface = json::from_value(cadmpeg_core::json!({
            "id": ps1_id.as_str(),
            "definition": {
                "kind": "offset",
                "support": s2_id.as_str(),
                "distance": 1.0
            }
        }))
        .unwrap();

        let mut state = RetentionAdmissionState::new(Tolerances::default());
        state.upsert_surface(make_plane(&s1_id));
        state.upsert_surface(make_plane(&s2_id));
        state.upsert_procedural_surface(Some(s1_id.clone()), ps1.clone());
        assert!(state
            .owner_to_proc_surfaces
            .get(&s1_id)
            .is_some_and(|set| set.contains(&ps1_id)));

        // Reassign ps1 from s1 to s2 -> s1 must be evicted from owner_to_proc_surfaces!
        state.upsert_procedural_surface(Some(s2_id.clone()), ps1.clone());
        assert!(
            !state.owner_to_proc_surfaces.contains_key(&s1_id),
            "stale s1 -> ps1 mapping leaked after owner reassignment"
        );
        assert!(state
            .owner_to_proc_surfaces
            .get(&s2_id)
            .is_some_and(|set| set.contains(&ps1_id)));

        // Detach ps1 via None -> s2 must also be evicted!
        state.upsert_procedural_surface(None, ps1);
        assert!(
            !state.owner_to_proc_surfaces.contains_key(&s2_id),
            "stale s2 -> ps1 mapping leaked after owner detachment"
        );
    }

    #[test]
    fn t14_updating_and_removing_attached_surface_reattaches_without_admits_leak() {
        let s1_id = SurfaceId::mint("f3d:brep:surf#reattach1").unwrap();
        let s2_id = SurfaceId::mint("f3d:brep:surf#reattach2").unwrap();
        let ps1_id = ProceduralSurfaceId::mint("f3d:brep:ps#reattach1").unwrap();

        let make_plane = |id: &SurfaceId, z: f64| -> Surface {
            json::from_value(cadmpeg_core::json!({
                "id": id.as_str(),
                "geometry": {
                    "kind": "solved",
                    "value": {
                        "kind": "plane",
                        "origin": {"x": 0.0, "y": 0.0, "z": z},
                        "normal": {"x": 0.0, "y": 0.0, "z": 1.0},
                        "u_axis": {"x": 1.0, "y": 0.0, "z": 0.0}
                    }
                }
            }))
            .unwrap()
        };
        let ps1: ProceduralSurface = json::from_value(cadmpeg_core::json!({
            "id": ps1_id.as_str(),
            "definition": {
                "kind": "offset",
                "support": s2_id.as_str(),
                "distance": 1.0
            }
        }))
        .unwrap();

        let mut state = RetentionAdmissionState::new(Tolerances::default());
        state.upsert_surface(make_plane(&s1_id, 0.0));
        state.upsert_surface(make_plane(&s2_id, 0.0));
        state.upsert_procedural_surface(Some(s1_id.clone()), ps1);
        state.validate_and_attach_dirty().unwrap();
        assert_eq!(
            state
                .attached_surface_arc(&s1_id)
                .unwrap()
                .geometry
                .procedural_construction(),
            Some(&ps1_id)
        );

        // Simulate `retention.rs` `dirty.upserted` flow on an updated surface:
        // `remove_surface` followed by `upsert_surface` with a fresh raw Solved surface
        // while `ps1` itself was unchanged. Must NOT leak in `admits_tracker` and MUST
        // re-attach `ps1` cleanly!
        state.remove_surface(&s1_id);
        state.upsert_surface(make_plane(&s1_id, 5.0));
        state.validate_and_attach_dirty().unwrap();
        assert_eq!(
            state
                .attached_surface_arc(&s1_id)
                .unwrap()
                .geometry
                .procedural_construction(),
            Some(&ps1_id),
            "updated surface must re-attach its unchanged retained ProceduralSurface"
        );
        assert_eq!(state.admits_tracker().validate(), Ok(()));

        // Direct in-place update of an already-attached surface must also re-attach
        // cleanly without ConflictingSurfaceCarrier.
        state.upsert_surface(make_plane(&s1_id, 9.0));
        state.validate_and_attach_dirty().unwrap();
        assert_eq!(
            state
                .attached_surface_arc(&s1_id)
                .unwrap()
                .geometry
                .procedural_construction(),
            Some(&ps1_id)
        );
        assert_eq!(state.admits_tracker().validate(), Ok(()));
    }

    #[test]
    fn duplicate_subset_removal_restores_surviving_subset_shift() {
        let curve_id = CurveId::mint("f3d:brep:curve#dup-sub").unwrap();
        let p1_id = ProceduralCurveId::mint("f3d:brep:proc#sub1").unwrap();
        let p2_id = ProceduralCurveId::mint("f3d:brep:proc#sub2").unwrap();

        let raw_curve = Curve {
            parameter_range: Some(IncreasingParameterInterval::new([-2.0, 0.0]).unwrap()),
            ..Curve::new(
                curve_id.clone(),
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                    NurbsCurve::from_lanes(
                        1,
                        vec![-2.0, -2.0, 0.0, 0.0],
                        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(2.0, 0.0, 0.0)],
                        None,
                        false,
                    )
                    .unwrap(),
                )),
            )
        };
        let sub1 = ProceduralCurve::new(
            p1_id,
            json::from_value(cadmpeg_core::json!({
                "kind": "subset",
                "source": "f3d:brep:curve#base",
                "parameter_range": [0.0, 2.0],
                "sense": false
            }))
            .unwrap(),
        );
        let sub2 = ProceduralCurve::new(
            p2_id.clone(),
            json::from_value(cadmpeg_core::json!({
                "kind": "subset",
                "source": "f3d:brep:curve#base",
                "parameter_range": [0.0, 5.0],
                "sense": false
            }))
            .unwrap(),
        );

        let mut state = RetentionAdmissionState::new(Tolerances::default());
        state.upsert_curve(raw_curve);
        state.upsert_procedural_curve(Some(curve_id.clone()), sub1);
        state.upsert_procedural_curve(Some(curve_id.clone()), sub2);
        // Removing duplicate sub2 MUST restore surviving sub1's shift (+2.0), NOT wipe it!
        state.remove_procedural_curve(&p2_id);
        state.localize_dirty_subsets().unwrap();
        assert_eq!(
            state
                .localized_curve(&curve_id)
                .unwrap()
                .parameter_range
                .unwrap()
                .endpoints(),
            [0.0, 2.0]
        );
    }

    #[test]
    fn attached_subset_curve_upserted_after_subset_proc_does_not_double_link_admits_tracker() {
        let curve_id = CurveId::mint("f3d:brep:curve#attached-sub").unwrap();
        let proc_id = ProceduralCurveId::mint("f3d:brep:proc#attached-sub").unwrap();

        let sub_proc = ProceduralCurve::new(
            proc_id.clone(),
            json::from_value(cadmpeg_core::json!({
                "kind": "subset",
                "source": "f3d:brep:curve#base",
                "parameter_range": [0.0, 2.0],
                "sense": false
            }))
            .unwrap(),
        );
        let nurbs = NurbsCurve::from_lanes(
            1,
            vec![-2.0, -2.0, 0.0, 0.0],
            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(2.0, 0.0, 0.0)],
            None,
            false,
        )
        .unwrap();
        let attached_curve = Curve {
            parameter_range: Some(IncreasingParameterInterval::new([-2.0, 0.0]).unwrap()),
            ..Curve::new(
                curve_id.clone(),
                CurveGeometry::Procedural {
                    construction: proc_id.clone(),
                    cache: Some(SolvedCurveGeometry::Nurbs(nurbs.clone())),
                },
            )
        };

        // Case 1: procedural subset registered BEFORE attached curve is upserted.
        let mut state = RetentionAdmissionState::new(Tolerances::default());
        state.upsert_procedural_curve(Some(curve_id.clone()), sub_proc.clone());
        state.upsert_curve(attached_curve.clone());
        state.localize_dirty_subsets().unwrap();
        assert_eq!(state.admits_tracker().validate(), Ok(()));
        assert_eq!(
            state
                .localized_curve(&curve_id)
                .unwrap()
                .parameter_range
                .unwrap()
                .endpoints(),
            [0.0, 2.0]
        );

        // Case 2: existing Solved curve updated to attached Procedural while subset_shifts holds it.
        let mut state2 = RetentionAdmissionState::new(Tolerances::default());
        let solved_curve = Curve {
            parameter_range: Some(IncreasingParameterInterval::new([-2.0, 0.0]).unwrap()),
            ..Curve::new(
                curve_id.clone(),
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)),
            )
        };
        state2.upsert_curve(solved_curve);
        state2.upsert_procedural_curve(Some(curve_id.clone()), sub_proc);
        state2.upsert_curve(attached_curve);
        state2.localize_dirty_subsets().unwrap();
        assert_eq!(state2.admits_tracker().validate(), Ok(()));
    }

    #[test]
    fn spring_support_surface_with_procedural_curve_prefix_is_included_and_evaluated() {
        crate::test_support::with_decode_context(|ctx| {
            let (curve, mut surface, proc_curve) = make_spring_fixture();
            let curve_id = curve.id.clone();
            let proc_id = proc_curve.id.clone();

            // Production ASM emits support surfaces with the parent's `procedural_curve` kind prefix.
            let support_surf_id = SurfaceId::mint("f3d:brep:procedural_curve#42:support0").unwrap();
            surface.id = support_surf_id.clone();
            let mut proc_json = json::to_value(&proc_curve).unwrap();
            proc_json["definition"]["layout"]["context"]["sides"][0]["surface"] =
                cadmpeg_core::json!(support_surf_id.as_str());
            let proc_curve: ProceduralCurve = json::from_value(proc_json).unwrap();

            let mut state = RetentionAdmissionState::new(Tolerances::default());
            state.upsert_surface(surface);
            state.upsert_curve(curve);
            state.upsert_procedural_curve(Some(curve_id.clone()), proc_curve);
            state.upsert_edge(Edge::new(
                EdgeId::mint("f3d:brep:edge#support-prefix").unwrap(),
                EdgeCarrier::new(Some(curve_id), Some([0.0, 10.0])).unwrap(),
            ));

            // With the support surface resolved, endpoint t=10 misses by 40mm and strips the pcurve!
            let out = state.admit(ctx).unwrap();
            assert_eq!(out.replaced_springs, vec![proc_id.clone()]);
            assert_eq!(
                out.notes,
                vec![Note::SpringPcurve {
                    curve: proc_id.as_str().to_owned(),
                }]
            );
            let ProceduralCurveDefinition::Spring(admitted) = state
                .admitted_procedural_curve(&proc_id)
                .unwrap()
                .definition()
            else {
                panic!("expected spring definition");
            };
            assert!(admitted.support_context().sides()[0].pcurve.is_none());
        });
    }

    #[test]
    fn ownerless_clean_spring_does_not_replay_stale_cache_trace() {
        crate::test_support::with_decode_context(|ctx| {
            let (curve, surface, proc_curve) = make_spring_fixture();
            let curve_id = curve.id.clone();
            let proc_id = proc_curve.id.clone();

            let mut state = RetentionAdmissionState::new(Tolerances::default());
            state.upsert_surface(surface);
            state.upsert_curve(curve);
            state.upsert_procedural_curve(Some(curve_id.clone()), proc_curve.clone());
            state.upsert_edge(Edge::new(
                EdgeId::mint("f3d:brep:edge#ownerless").unwrap(),
                EdgeCarrier::new(Some(curve_id.clone()), Some([0.0, 5.0])).unwrap(),
            ));

            // Step 1: evaluate live and populate `spring_cache`.
            let _ = state.admit(ctx).unwrap();
            assert_eq!(state.counters().spring_evals, 1);

            // Step 2: remove owner curve -> spring becomes ownerless and clears `spring_cache`.
            state.remove_curve(&curve_id);
            let out2 = state.admit(ctx).unwrap();
            assert!(out2.replaced_springs.is_empty());

            // Step 3: clean re-admit of ownerless spring MUST NOT replay stale trace charges!
            let hits_before = state.counters().spring_cache_hits;
            let usage_before = ctx.usage();
            let out3 = state.admit(ctx).unwrap();
            let usage_after = ctx.usage();
            assert!(out3.replaced_springs.is_empty());
            assert_eq!(state.counters().spring_cache_hits, hits_before);
            assert_eq!(usage_after.entities, usage_before.entities);
            assert_eq!(usage_after.retained, usage_before.retained);

            // Also test transitioning to `owner: None` directly.
            state.upsert_procedural_curve(None, proc_curve);
            let _ = state.admit(ctx).unwrap();
            let usage_before2 = ctx.usage();
            let _ = state.admit(ctx).unwrap();
            let usage_after2 = ctx.usage();
            assert_eq!(usage_after2.entities, usage_before2.entities);
            assert_eq!(usage_after2.retained, usage_before2.retained);
            assert!(state.admitted_procedural_curve(&proc_id).is_some());
        });
    }
}
