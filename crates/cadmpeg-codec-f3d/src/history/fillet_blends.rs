// SPDX-License-Identifier: Apache-2.0
//! Edges that a `Fillet` feature rounds, from the blend faces of its transition,
//! and the binding of `Fillet` and `Chamfer` edges from their transitions.

use super::blend_spine::{
    blend_spines, cylinder_axes, edge_points, plane_rows, BlendSpine, CylinderAxis, EdgeGeometry,
    EdgeRows,
};
use super::tied_members::ReplacedEdges;
use super::topology_cache::BoundaryEdges;
use super::treatment_candidates::shared_support_edges;
use crate::design::edge_resolve::group_edges::{
    GroupEdges, Treatment, TreatmentSet, TreatmentSize,
};
use crate::design::scope_histories::HistoryDraft;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::history_records::face_points::VertexPositions;
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_f3d_native::history_records::keyed_rows::unique_rows;
use cadmpeg_f3d_native::history_records::surface_rows::StateRows;
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalTopology, AsmHistoricalTransition, AsmHistory,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

pub(super) const FILLET_BLEND_RADIUS_TOLERANCE: f64 = 1.0e-6;
pub(super) const FILLET_BLEND_EXTENT_TOLERANCE: f64 = 1.0e-6;
const FILLET_BLEND_COVER_TOLERANCE: f64 = 1.0e-6;

#[derive(Clone, Debug, PartialEq)]
struct Blend {
    radius: f64,
    edge: i64,
    found: Found,
}

#[derive(Clone, Debug, PartialEq)]
enum Found {
    Shared,
    Overlapping,
    Covering { shared: Vec<SharedEdge> },
    Inferred { candidates: Vec<Candidate> },
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Candidate {
    edge: i64,
    linked: bool,
    deleted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct SharedEdge {
    edge: i64,
    covers: bool,
    deleted: bool,
}

#[derive(Clone, Copy)]
struct CylinderBlend {
    spine: BlendSpine,
    axis: CylinderAxis,
    radius: f64,
    low: f64,
    high: f64,
}

impl CylinderBlend {
    fn spans(self, point: Point3) -> bool {
        let position = self.axis.position(point);
        position >= self.low - FILLET_BLEND_EXTENT_TOLERANCE
            && position <= self.high + FILLET_BLEND_EXTENT_TOLERANCE
    }

    fn runs_along(self, geometry: EdgeGeometry) -> Option<bool> {
        if self.spine.rules_out(geometry) {
            return Some(false);
        }
        geometry
            .is_classified()
            .then(|| self.spine.admits(geometry))
    }
}

struct BlendRows<'a> {
    edges: EdgeRows<'a>,
    deleted: FastSet<i64>,
    input_boundaries: &'a BoundaryEdges,
    output_boundaries: &'a BoundaryEdges,
    input_carriers: &'a FastMap<i64, Option<i64>>,
    input_points: FastMap<i64, Option<Point3>>,
    input_ends: VertexPositions,
    output_points: FastMap<i64, Option<Point3>>,
    planes: FastMap<i64, Option<(Point3, Vector3)>>,
    owners: FastMap<i64, Vec<i64>>,
    output_faces: FastSet<i64>,
}

impl<'a> BlendRows<'a> {
    fn new(
        transition: &AsmHistoricalTransition,
        (input, output): (&'a AsmHistoricalTopology, &AsmHistoricalTopology),
        (input_boundaries, output_boundaries): (&'a BoundaryEdges, &'a BoundaryEdges),
        input_carriers: &'a FastMap<i64, Option<i64>>,
    ) -> Self {
        let mut owners = FastMap::<i64, Vec<i64>>::default();
        for (face, boundary) in input_boundaries.iter() {
            for edge in boundary {
                owners.entry(*edge).or_default().push(face);
            }
        }
        Self {
            edges: EdgeRows::new(input),
            deleted: transition.topology.edges.deleted.iter().copied().collect(),
            input_boundaries,
            output_boundaries,
            input_carriers,
            input_points: edge_points(input),
            input_ends: VertexPositions::new(input),
            output_points: edge_points(output),
            planes: plane_rows(input),
            owners,
            output_faces: output.faces.iter().copied().collect(),
        }
    }

    fn extent(&self, blend_face: i64, axis: CylinderAxis) -> Option<(f64, f64)> {
        let mut extent = None::<(f64, f64)>;
        for edge in self.output_boundaries.get(blend_face)? {
            let position = axis.position(self.output_points.get(edge).copied().flatten()?);
            let (low, high) = extent.unwrap_or((position, position));
            extent = Some((low.min(position), high.max(position)));
        }
        extent
    }

    fn covering_edge(
        &self,
        blend_face: i64,
        (axis, radius): (CylinderAxis, f64),
        shared: &BTreeSet<i64>,
    ) -> Option<Vec<SharedEdge>> {
        let (low, high) = self.extent(blend_face, axis)?;
        let mut edges = Vec::new();
        for edge in shared {
            let [start, end] = self.input_ends.edge_ends(*edge)?;
            let (start, end) = (axis.position(start), axis.position(end));
            if start.min(end) > high + FILLET_BLEND_COVER_TOLERANCE
                || start.max(end) < low - FILLET_BLEND_COVER_TOLERANCE
            {
                continue;
            }
            edges.push(SharedEdge {
                edge: *edge,
                covers: start.min(end) <= low + FILLET_BLEND_COVER_TOLERANCE
                    && start.max(end) >= high - FILLET_BLEND_COVER_TOLERANCE,
                deleted: self.deleted.contains(edge),
            });
        }
        let mut covering = edges.iter().filter(|edge| edge.covers);
        let edge = match (covering.next(), covering.next()) {
            (Some(edge), None) => edge,
            (None, None) if edges.len() == 1 => &edges[0],
            _ => return None,
        };
        let point = self.input_points.get(&edge.edge).copied().flatten()?;
        axis.clears(radius, point).then_some(edges)
    }

    fn rounded_edge(
        &self,
        blend_face: i64,
        spine: BlendSpine,
        axis: CylinderAxis,
        radius: f64,
        supports: &[i64],
    ) -> Option<Vec<Candidate>> {
        let (low, high) = self.extent(blend_face, axis)?;
        let blend = CylinderBlend {
            spine,
            axis,
            radius,
            low,
            high,
        };
        let mut pool = BTreeSet::<i64>::new();
        for support in supports {
            pool.extend(self.input_boundaries.get(*support)?);
        }
        let mut along = BTreeMap::new();
        for edge in pool {
            if blend.runs_along(self.edges.geometry(edge))? {
                along.insert(edge, self.input_points.get(&edge).copied().flatten()?);
            }
        }
        let mut candidates = Vec::new();
        for (edge, point) in &along {
            if !axis.clears(radius, *point) || !blend.spans(*point) {
                continue;
            }
            let owners = self.owners.get(edge).map_or(&[][..], Vec::as_slice);
            let (mut touching, mut unknown, mut linked) = (false, false, false);
            for near in owners.iter().filter(|owner| supports.contains(owner)) {
                let carrier = self.input_carriers.get(near).copied().flatten()?;
                let Some(plane) = self.planes.get(&carrier) else {
                    unknown = true;
                    continue;
                };
                if axis.touches(radius, (*plane)?)? {
                    touching = true;
                    let other = owners.iter().find(|owner| *owner != near);
                    linked |= owners.len() == 2
                        && other.is_some_and(|other| {
                            self.reaches(*other, *near, supports, (blend, &along))
                        });
                }
            }
            if !touching {
                if unknown {
                    return None;
                }
                continue;
            }
            candidates.push((!linked, axis.distance(*point), *edge));
        }
        candidates.sort_by(|left, right| {
            left.0
                .cmp(&right.0)
                .then(left.1.total_cmp(&right.1))
                .then(left.2.cmp(&right.2))
        });
        let ranked = candidates
            .into_iter()
            .map(|(unlinked, _, edge)| Candidate {
                edge,
                linked: !unlinked,
                deleted: self.deleted.contains(&edge),
            })
            .collect::<Vec<_>>();
        ranked
            .iter()
            .any(|candidate| candidate.deleted)
            .then_some(ranked)
    }

    /// Whether the transition removes `face` and `face` meets a support other
    /// than `support` at an edge of `along` that lies on the blend's cylinder
    /// and within its axial extent: the edge that an overflow blend rolls
    /// over. `along` holds the point of each support edge that runs along the
    /// blend's axis.
    fn reaches(
        &self,
        face: i64,
        support: i64,
        supports: &[i64],
        (blend, along): (CylinderBlend, &BTreeMap<i64, Point3>),
    ) -> bool {
        !self.output_faces.contains(&face)
            && supports
                .iter()
                .filter(|other| **other != support)
                .flat_map(|other| self.input_boundaries.shared(face, *other))
                .filter_map(|edge| along.get(&edge))
                .any(|point| blend.axis.meets(blend.radius, *point) && blend.spans(*point))
    }
}

pub(super) struct TreatmentFaces {
    pub(super) input_boundaries: BoundaryEdges,
    pub(super) output_boundaries: BoundaryEdges,
    pub(super) input_carriers: FastMap<i64, Option<i64>>,
    pub(super) supports: Vec<(i64, i64, Vec<i64>, bool)>,
}

pub(super) fn treatment_faces(
    transition: &AsmHistoricalTransition,
    input: &AsmHistoricalTopology,
    output: &AsmHistoricalTopology,
) -> Option<TreatmentFaces> {
    let inserted = &transition.topology.faces.inserted;
    let carriers = super::treatment_candidates::unique_face_carriers(output);
    let input_surfaces = input.surfaces.iter().copied().collect::<FastSet<_>>();
    let input_faces = input.faces.iter().copied().collect::<FastSet<_>>();
    let listed = inserted.iter().copied().collect::<FastSet<_>>();
    let preceding_carriers = super::treatment_candidates::unique_face_carriers(input);
    let mut surfaces = None;
    for face in &output.faces {
        let carrier = carriers.get(face).copied().flatten()?;
        if !input_surfaces.contains(&carrier)
            && (input_faces.contains(face) || !listed.contains(face))
        {
            let rerecorded = !listed.contains(face)
                && preceding_carriers
                    .get(face)
                    .copied()
                    .flatten()
                    .is_some_and(|before| {
                        let (old, new) = surfaces
                            .get_or_insert_with(|| (StateRows::new(input), StateRows::new(output)));
                        super::blend_spine::same_surface((old, before), (new, carrier))
                    });
            if rerecorded {
                continue;
            }
            return None;
        }
    }
    let mut blend_faces = Vec::new();
    for face in inserted {
        let carrier = carriers.get(face).copied().flatten()?;
        if !input_surfaces.contains(&carrier) {
            blend_faces.push(*face);
        }
    }
    if blend_faces.is_empty() {
        return None;
    }
    let output_boundaries = BoundaryEdges::new(output);
    let input_boundaries = BoundaryEdges::new(input);
    let input_carriers = super::treatment_candidates::unique_face_carriers(input);
    let rebuilt =
        |faces: &[i64], boundaries: &BoundaryEdges, carriers: &FastMap<i64, Option<i64>>| {
            faces.iter().all(|face| {
                boundaries.contains(*face) && carriers.get(face).copied().flatten().is_some()
            })
        };
    let output_faces = output.faces.to_vec();
    let input_faces = input.faces.to_vec();
    if !rebuilt(&output_faces, &output_boundaries, &carriers)
        || !rebuilt(&input_faces, &input_boundaries, &input_carriers)
    {
        return None;
    }
    let supports = super::treatment_candidates::treatment_face_supports(
        &blend_faces,
        output,
        input,
        &output_boundaries,
    );
    if supports.len() != blend_faces.len() {
        return None;
    }
    Some(TreatmentFaces {
        input_boundaries,
        output_boundaries,
        input_carriers,
        supports,
    })
}

fn transition_blends(
    transition: &AsmHistoricalTransition,
    input: &AsmHistoricalTopology,
    output: &AsmHistoricalTopology,
) -> Option<Vec<Blend>> {
    let TreatmentFaces {
        input_boundaries,
        output_boundaries,
        input_carriers,
        supports,
    } = treatment_faces(transition, input, output)?;
    let spines = blend_spines(output);
    let radii = unique_rows(
        output
            .surface_radii
            .iter()
            .map(|row| (row.surface, row.radius)),
    );
    let rows = BlendRows::new(
        transition,
        (input, output),
        (&input_boundaries, &output_boundaries),
        &input_carriers,
    );
    let axes = cylinder_axes(output);
    let mut blends = Vec::new();
    let mut replaced = FastSet::default();
    for (blend, carrier, supports, complete) in supports {
        if !complete {
            return None;
        }
        let spine = spines.get(&carrier)?;
        let radius = radii
            .get(&carrier)
            .copied()
            .flatten()
            .filter(|radius| radius.is_finite() && *radius > 0.0)?;
        let mut candidates = BTreeSet::new();
        for (_, edge) in shared_support_edges(&supports, &input_boundaries) {
            let geometry = rows.edges.geometry(edge);
            if !geometry.is_classified() {
                return None;
            }
            if spine.admits(geometry) {
                candidates.insert(edge);
            }
        }
        let axis = || {
            axes.get(&carrier)
                .copied()
                .filter(|axis| axis.has_radius(radius))
        };
        let (edge, found) = match candidates.len() {
            0 => {
                let candidates = rows.rounded_edge(blend, *spine, axis()?, radius, &supports)?;
                (
                    candidates.iter().find(|candidate| candidate.deleted)?.edge,
                    Found::Inferred { candidates },
                )
            }
            1 => (candidates.pop_first()?, Found::Shared),
            _ => {
                let shared = rows.covering_edge(blend, (axis()?, radius), &candidates)?;
                (
                    shared
                        .iter()
                        .find(|edge| edge.covers)
                        .or_else(|| (shared.len() == 1).then(|| &shared[0]))?
                        .edge,
                    if shared.iter().any(|edge| edge.covers) {
                        Found::Covering { shared }
                    } else {
                        Found::Overlapping
                    },
                )
            }
        };
        if !take_deleted_edge(edge, &rows.deleted, &mut replaced) {
            return None;
        }
        blends.push(Blend {
            radius,
            edge,
            found,
        });
    }
    (!consumption_conflicts(&blends, &replaced)).then_some(blends)
}

fn consumption_conflicts(blends: &[Blend], replaced: &FastSet<i64>) -> bool {
    let mut consumed = FastSet::default();
    blends.iter().any(|blend| match &blend.found {
        Found::Covering { shared } => shared
            .iter()
            .filter(|edge| !edge.covers && edge.deleted)
            .any(|edge| replaced.contains(&edge.edge) || !consumed.insert(edge.edge)),
        Found::Shared | Found::Overlapping | Found::Inferred { .. } => false,
    })
}

pub(super) fn edges_by_sole_spec<S, V: Copy>(
    specs: &[Option<S>],
    edges: impl IntoIterator<Item = (i64, V)>,
    owns: impl Fn(&S, V) -> bool,
) -> Option<Vec<Vec<i64>>> {
    let mut groups = vec![Vec::new(); specs.len()];
    for (edge, value) in edges {
        let mut owners = specs
            .iter()
            .enumerate()
            .filter(|(_, spec)| spec.as_ref().is_some_and(|spec| owns(spec, value)));
        let (Some((owner, _)), None) = (owners.next(), owners.next()) else {
            return None;
        };
        groups.get_mut(owner)?.push(edge);
    }
    for group in &mut groups {
        group.sort_unstable();
    }
    Some(groups)
}

fn group_edges(radii: &[Option<f64>], blends: &[Blend]) -> Option<Vec<Vec<i64>>> {
    edges_by_sole_spec(
        radii,
        blends.iter().map(|blend| (blend.edge, blend.radius)),
        |radius, have| (radius - have).abs() <= FILLET_BLEND_RADIUS_TOLERANCE,
    )
}

pub(super) fn agrees(edges: &GroupEdges, previous_state_id: i64, slots: &[i64]) -> bool {
    match edges {
        GroupEdges::Unread | GroupEdges::Unresolved => true,
        GroupEdges::State {
            state_id,
            slots: stated,
            unresolved,
            ..
        } => {
            *state_id == previous_state_id
                && stated.iter().all(|slot| slots.contains(slot))
                && (!unresolved.is_empty() || slots.iter().all(|slot| stated.contains(slot)))
        }
        GroupEdges::Current(_) => false,
    }
}

pub(super) fn take_deleted_edge(
    edge: i64,
    deleted: &FastSet<i64>,
    replaced: &mut FastSet<i64>,
) -> bool {
    deleted.contains(&edge) && replaced.insert(edge)
}

pub(super) fn replaceable<'a>(
    set: &TreatmentSet<'a>,
) -> Option<&'a cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup>
{
    let replaced = match &set.edges {
        GroupEdges::Unread => true,
        GroupEdges::State { unresolved, .. } => !unresolved.is_empty(),
        GroupEdges::Unresolved | GroupEdges::Current(_) => false,
    };
    set.group
        .filter(|group| replaced && !group.members().is_empty())
}

pub(super) fn apply_group_edges(
    sets: &mut [TreatmentSet<'_>],
    previous_state_id: i64,
    edges: Vec<Vec<i64>>,
    notes: &mut Vec<LossNote>,
    mut validate_and_note: impl FnMut(usize, &[i64], &[i64]) -> Option<Vec<LossNote>>,
) -> bool {
    if !sets
        .iter()
        .zip(&edges)
        .all(|(set, slots)| agrees(&set.edges, previous_state_id, slots))
    {
        return false;
    }
    let mut rebound = false;
    for (index, (set, slots)) in sets.iter_mut().zip(edges).enumerate() {
        if replaceable(set).is_none() {
            continue;
        }
        let stated = match &set.edges {
            GroupEdges::State { slots, .. } => slots.as_slice(),
            _ => &[],
        };
        let Some(mut inferred) = validate_and_note(index, &slots, stated) else {
            continue;
        };
        let bound = GroupEdges::state(previous_state_id, slots);
        if bound != GroupEdges::Unread {
            set.edges = if inferred.is_empty() {
                bound
            } else {
                bound.assumed()
            };
            notes.append(&mut inferred);
            rebound = true;
        }
    }
    rebound
}

pub(super) fn bind_fillet_groups(
    sets: &mut [TreatmentSet<'_>],
    feature_id: &cadmpeg_ir::design::ids::FeatureId,
    previous_state_id: i64,
    states: (
        &AsmHistoricalTransition,
        &AsmHistoricalTopology,
        &AsmHistoricalTopology,
    ),
    notes: &mut Vec<LossNote>,
) -> GroupBinding {
    let (transition, input, output) = states;
    let Some(blends) = transition_blends(transition, input, output) else {
        return GroupBinding::Unbound;
    };
    let covering = blends
        .iter()
        .any(|blend| matches!(blend.found, Found::Covering { .. }));
    let radii = sets
        .iter()
        .map(|set| match set.size {
            TreatmentSize::Radius(radius) => Some(radius),
            _ => None,
        })
        .collect::<Vec<_>>();
    let Some(edges) = group_edges(&radii, &blends) else {
        return GroupBinding::Unbound;
    };
    if !sets
        .iter()
        .zip(&edges)
        .all(|(set, slots)| agrees(&set.edges, previous_state_id, slots))
    {
        return GroupBinding::Unbound;
    }
    let found = blends
        .iter()
        .map(|blend| (blend.edge, &blend.found))
        .collect::<HashMap<_, _>>();
    let overlapping = blends
        .iter()
        .any(|blend| matches!(blend.found, Found::Overlapping));
    if sets.iter().zip(&edges).any(|(set, slots)| {
        slots
            .iter()
            .any(|slot| matches!(found.get(slot), Some(Found::Overlapping)))
            && set
                .group
                .is_none_or(|group| group.members().len() != slots.len())
    }) {
        return GroupBinding::Unbound;
    }
    let rebound = apply_group_edges(
        sets,
        previous_state_id,
        edges,
        notes,
        |index, slots, stated| {
            let mut inferred = Vec::new();
            for slot in slots {
                let at = format!(
                "Fillet group {index} of feature {}: the edge at slot {slot} of history state {previous_state_id}",
                feature_id.as_str()
            );
                match found.get(slot) {
                    Some(Found::Inferred { candidates }) if !stated.contains(slot) => {
                        inferred.extend(inferred_edge_notes(&at, candidates)?);
                    }
                    Some(Found::Overlapping) if !stated.contains(slot) => {
                        inferred.push(F3dLossCode::HistoricalFilletEdgeOverlapAssumed.note(format!(
                        "{at} is the sole deleted shared edge along the cylinder axis whose endpoint span intersects the blend's axial extent within 1e-6 mm. The reading assumes that this edge is rounded although its span does not cover the extent. The group has one constant radius and one blend edge per member."
                    )));
                    }
                    Some(Found::Overlapping) => {}
                    Some(Found::Covering { shared }) => {
                        inferred.push(covering_edge_note(&at, shared));
                    }
                    Some(Found::Shared | Found::Inferred { .. }) | None => {}
                }
            }
            Some(inferred)
        },
    );
    if rebound && overlapping {
        return GroupBinding::BoundOverlapping;
    }
    match (rebound, covering) {
        (false, _) => GroupBinding::Unbound,
        (true, false) => GroupBinding::Bound,
        (true, true) => GroupBinding::BoundCovering,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GroupBinding {
    Unbound,
    Bound,
    BoundCovering,
    BoundOverlapping,
}

fn inferred_edge_notes(at: &str, candidates: &[Candidate]) -> Option<Vec<LossNote>> {
    let selected = candidates.iter().position(|candidate| candidate.deleted)?;
    let mut notes = vec![F3dLossCode::HistoricalFilletEdgeInferred.note(format!(
        "{at} is inferred from the blend geometry, because the blend's supports share no edge along its axis. The reading assumes the following about the rounded edge. It is an edge of a support in the preceding state. It runs along the axis. Its interior sample point lies farther than the radius from the axis line and within the blend's axial extent. A support that owns it lies on a plane that touches the blend cylinder. The transition deletes it."
    ))];
    if candidates.len() > 1 {
        let status = candidates
            .iter()
            .enumerate()
            .map(|(position, candidate)| {
                format!(
                    "slot {} ({}, {}{})",
                    candidate.edge,
                    if candidate.linked {
                        "linked"
                    } else {
                        "unlinked"
                    },
                    if candidate.deleted { "deleted" } else { "kept" },
                    if position == selected {
                        ", selected"
                    } else {
                        ""
                    }
                )
            })
            .collect::<crate::loss::named_records::NamedRecords>();
        let kept = candidates
            .iter()
            .take(selected)
            .filter(|candidate| !candidate.deleted)
            .map(|candidate| candidate.edge.to_string())
            .collect::<Vec<_>>();
        let skip = match kept.as_slice() {
            [] => String::new(),
            [slot] => format!(
                " The transition keeps the higher-ranked candidate at slot {slot}, and the reading skips it because it assumes that the transition deletes the rounded edge."
            ),
            slots => format!(
                " The transition keeps the higher-ranked candidates at slots {}, and the reading skips them because it assumes that the transition deletes the rounded edge.",
                slots.iter().collect::<crate::loss::named_records::NamedRecords>()
            ),
        };
        notes.push(F3dLossCode::HistoricalFilletEdgeAmbiguous.note(format!(
            "{at} is the best-ranked deleted candidate of {} candidates. The reading assumes that the rounded edge is the best-ranked deleted candidate. The rank puts linked candidates first, then candidates nearer the axis line, then lower slots. A linked candidate has two owner faces, and its other owner is a removed face that meets another support at an edge along the axis whose interior sample point lies on the blend cylinder and within the blend's axial extent.{skip} Candidates in rank order: {status}.",
            candidates.len()
        )));
    }
    Some(notes)
}

fn covering_edge_note(at: &str, shared: &[SharedEdge]) -> LossNote {
    let status = shared
        .iter()
        .map(|edge| {
            format!(
                "slot {} ({}{})",
                edge.edge,
                if edge.deleted { "deleted" } else { "kept" },
                if edge.covers {
                    ", covers the extent, selected"
                } else {
                    ""
                }
            )
        })
        .collect::<crate::loss::named_records::NamedRecords>();
    F3dLossCode::HistoricalFilletEdgeCovering.note(format!(
        "{at} is inferred from the blend geometry, because the blend's supports share {} edges along its axis. The reading assumes the following about the rounded edge. It is the one shared edge whose span between its end points covers the blend's axial extent within 1e-6 mm at each end. Its interior sample point lies more than 1e-6 mm beyond the radius from the axis line. The transition deletes it. The reading also assumes that the blend consumes the other shared edges within its axial extent that the transition deletes. Shared edges within the axial extent in slot order: {status}.",
        shared.len()
    ))
}

pub(crate) struct TreatmentBlendBindings {
    pub(crate) notes: Vec<LossNote>,
    pub(crate) equal_radius_blend_groups: HashSet<String>,
    pub(crate) inferred_scope_histories: Vec<(String, String)>,
    /// What the transition of each scope with an open set shows of its deleted
    /// edges, by scope id.
    pub(crate) replaced_edges: HashMap<String, ReplacedEdges>,
}

pub(crate) fn bind_treatment_edges(
    treatments: &mut [Treatment<'_>],
    histories: &mut [AsmHistory],
    scope_histories: &HistoryDraft,
) -> TreatmentBlendBindings {
    let partial_groups = treatments
        .iter()
        .filter(|treatment| treatment.fillet)
        .flat_map(|treatment| &treatment.sets)
        .filter_map(|set| match set.size {
            TreatmentSize::Radius(radius) if radius.is_finite() && radius > 0.0 => {
                replaceable(set).map(|group| group.id.clone())
            }
            _ => None,
        })
        .collect::<HashSet<_>>();
    let states = treatments
        .iter()
        .map(|treatment| {
            super::face_selections::scope_selection_state(
                treatment.scope,
                scope_histories.of(&treatment.scope.id),
                histories,
                |_, _| false,
            )
        })
        .collect::<Vec<_>>();
    let candidates = treatments
        .iter()
        .zip(&states)
        .map(|(treatment, state)| {
            if state.is_none() {
                super::face_selections::unbound_selection_candidates(
                    treatment.scope,
                    scope_histories.of(&treatment.scope.id),
                    histories,
                )
            } else {
                Vec::new()
            }
        })
        .collect::<Vec<_>>();
    let histories = &*histories;
    let mut jobs = Vec::new();
    for (position, (state, candidate_states)) in states.iter().zip(&candidates).enumerate() {
        if let Some(state) = state {
            jobs.push((state.history, state.previous, (position, None, *state)));
        } else {
            for (candidate, state) in candidate_states.iter().enumerate() {
                jobs.push((
                    state.history,
                    state.previous,
                    (position, Some(candidate), *state),
                ));
            }
        }
    }
    let treatments_ref: &[Treatment<'_>] = treatments;
    let batches = super::binding_histories::visit_histories_with_topology(
        histories,
        jobs,
        true,
        |all,
         history_index,
         previous_index,
         input,
         group,
         out: &mut Vec<(usize, Option<usize>, _, Vec<LossNote>, _)>| {
            let Some(history) = all.get(history_index) else {
                return;
            };
            let Some(previous_state) = history.states().get(previous_index) else {
                return;
            };
            let mut stepped_outputs: FastMap<usize, Option<AsmHistoricalTopology>> =
                FastMap::default();
            for (position, candidate, state) in group {
                let Some(output_state) = history.states().get(state.state) else {
                    continue;
                };
                let Some(transition) = output_state.transition.as_ref() else {
                    continue;
                };
                let held_arc;
                let output = if transition.previous_state_id == Some(previous_state.state_id) {
                    let entry = stepped_outputs.entry(state.state).or_insert_with(|| {
                        let mut next = input.clone();
                        transition
                            .apply_topology_without_envelopes(&mut next)
                            .ok()?;
                        (history.topology_scope
                            != cadmpeg_f3d_native::history_records::AsmTopologyScope::Retained
                            || next.has_retained_rows())
                        .then_some(next)
                    });
                    let Some(next) = entry.as_ref() else {
                        continue;
                    };
                    next
                } else {
                    let Some(arc) = history.topology(output_state) else {
                        continue;
                    };
                    held_arc = arc;
                    held_arc.as_ref()
                };
                let mut bound = treatments_ref[position].clone();
                let mut local_notes = Vec::new();
                let binding = bind_treatment_groups(
                    &mut bound,
                    state.previous_state_id,
                    (transition, input, output),
                    &mut local_notes,
                );
                let open =
                    candidate.is_none() && bound.sets.iter().any(|set| replaceable(set).is_some());
                let replaced = open
                    .then(|| super::tied_members::replaced_edges(transition, input, output))
                    .flatten();
                out.push((
                    position,
                    candidate,
                    bound.sets,
                    local_notes,
                    (binding, replaced),
                ));
            }
        },
    );
    let mut primary_results: FastMap<usize, _> = FastMap::default();
    let mut candidate_results = FastMap::default();
    for batch in batches {
        for (position, candidate, sets, local_notes, (binding, replaced)) in batch {
            match candidate {
                None => {
                    primary_results.insert(position, (sets, local_notes, replaced));
                }
                Some(idx) => {
                    candidate_results
                        .entry(position)
                        .or_insert_with(Vec::new)
                        .push((idx, sets, local_notes, binding));
                }
            }
        }
    }
    let mut notes = Vec::new();
    let mut inferred_scope_histories = Vec::new();
    let mut replaced_edges = HashMap::new();
    for (position, ((treatment, state), candidates)) in treatments
        .iter_mut()
        .zip(states)
        .zip(candidates)
        .enumerate()
    {
        if state.is_some() {
            if let Some((sets, mut primary_notes, replaced)) = primary_results.remove(&position) {
                treatment.sets = sets;
                notes.append(&mut primary_notes);
                replaced_edges
                    .extend(replaced.map(|replaced| (treatment.scope.id.clone(), replaced)));
            }
            continue;
        }
        let mut results_for_pos = candidate_results.remove(&position).unwrap_or_default();
        results_for_pos.sort_unstable_by_key(|(idx, ..)| *idx);
        let mut resolved = Vec::new();
        for (candidate, sets, candidate_notes, binding) in results_for_pos {
            let Some(state) = candidates.get(candidate) else {
                continue;
            };
            if binding == GroupBinding::BoundOverlapping {
                continue;
            }
            let every_set_historical = sets
                .iter()
                .all(|set| matches!(set.edges, GroupEdges::State { .. }));
            if binding != GroupBinding::Unbound && every_set_historical {
                resolved.push((
                    state.history,
                    sets,
                    candidate_notes,
                    binding == GroupBinding::BoundCovering,
                ));
            }
        }
        let covering_only = resolved.iter().filter(|resolved| resolved.3).count();
        if covering_only < resolved.len() {
            resolved.retain(|resolved| !resolved.3);
        }
        if let [(history, sets, candidate_notes, covering)] = resolved.as_mut_slice() {
            treatment.sets.clone_from(sets);
            notes.append(candidate_notes);
            let history_id = histories
                .get(*history)
                .map_or("", |history| history.id.as_str());
            notes.push(F3dLossCode::HistoricalEdgeHistoryInferred.note(match covering_only {
                0 => format!(
                    "feature {}: its scope has no bound history and {} histories hold its state pair; its edges resolve only in {history_id}.",
                    treatment.feature.as_str(),
                    candidates.len(),
                ),
                _ if *covering => format!(
                    "feature {}: its scope has no bound history and {} histories hold its state pair; its edges resolve only in {history_id}, through the covering reading.",
                    treatment.feature.as_str(),
                    candidates.len(),
                ),
                _ => format!(
                    "feature {}: its scope has no bound history and {} histories hold its state pair; its edges resolve without the covering reading only in {history_id}, and through it in {covering_only} other {}.",
                    treatment.feature.as_str(),
                    candidates.len(),
                    if covering_only == 1 { "history" } else { "histories" },
                ),
            }).with_entity(treatment.feature.as_str()));
            if let Some(history) = histories.get(*history) {
                inferred_scope_histories.push((treatment.scope.id.clone(), history.id.clone()));
            }
        }
    }
    let equal_radius_blend_groups = treatments
        .iter()
        .filter(|treatment| treatment.fillet)
        .flat_map(|treatment| &treatment.sets)
        .filter(|set| set.edges.complete().is_some())
        .filter_map(|set| set.group)
        .filter(|group| partial_groups.contains(&group.id))
        .map(|group| group.id.clone())
        .collect();
    TreatmentBlendBindings {
        notes,
        equal_radius_blend_groups,
        inferred_scope_histories,
        replaced_edges,
    }
}

fn bind_treatment_groups(
    treatment: &mut Treatment<'_>,
    previous_state_id: i64,
    states: (
        &AsmHistoricalTransition,
        &AsmHistoricalTopology,
        &AsmHistoricalTopology,
    ),
    notes: &mut Vec<LossNote>,
) -> GroupBinding {
    if treatment.fillet {
        bind_fillet_groups(
            &mut treatment.sets,
            &treatment.feature,
            previous_state_id,
            states,
            notes,
        )
    } else {
        super::chamfer_blends::bind_chamfer_groups(&mut treatment.sets, previous_state_id, states)
    }
}

#[cfg(test)]
mod tests;
