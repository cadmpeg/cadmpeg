// SPDX-License-Identifier: Apache-2.0
//! Edges that a `Fillet` feature rounds, from the blend faces of its transition,
//! and the binding of `Fillet` and `Chamfer` edges from their transitions.

use super::blend_spine::{
    blend_spines, cylinder_axes, edge_ends, edge_geometry, edge_points, plane_rows, BlendSpine,
    CylinderAxis, EdgeGeometry, SurfaceIndex,
};
use crate::design::edge_resolve::group_edges::{
    GroupEdges, Treatment, TreatmentReading, TreatmentSet, TreatmentSize,
};
use crate::history_records::{AsmHistoricalTopology, AsmHistoricalTransition, AsmHistory};
use crate::loss::F3dLossCode;
use crate::records::feature::scope::DesignParameterScope;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// Millimetres between a blend radius and the radius of its group.
const FILLET_BLEND_RADIUS_TOLERANCE: f64 = 1.0e-6;
/// Millimetres by which an edge may pass the axial extent of a blend's
/// boundary and still lie within it.
const FILLET_BLEND_EXTENT_TOLERANCE: f64 = 1.0e-6;
/// Millimetres by which the span of an edge may fall short of an end of the
/// axial extent of a blend's boundary and still cover it.
const FILLET_BLEND_COVER_TOLERANCE: f64 = 1.0e-6;

/// One new blend face: its radius, the deleted edge along its spine, and how
/// the proof found that edge.
#[derive(Clone, Debug, PartialEq)]
struct Blend {
    radius: f64,
    edge: i64,
    found: Found,
}

/// How the proof found a blend's edge.
#[derive(Clone, Debug, PartialEq)]
enum Found {
    /// Two supports of the blend share the edge.
    Shared,
    /// The sole shared edge whose span intersects the cylinder blend extent.
    Overlapping,
    /// Supports of the blend share several edges along its axis; `shared`
    /// lists those within the blend extent in slot order, and the edge is the one that covers the
    /// blend's axial extent.
    Covering { shared: Vec<SharedEdge> },
    /// The supports share no edge along the axis; `candidates` are the
    /// candidates of `BlendRows::rounded_edge` in rank order, and the edge is
    /// the best-ranked deleted one.
    Inferred { candidates: Vec<Candidate> },
}

/// One candidate edge of `BlendRows::rounded_edge`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Candidate {
    edge: i64,
    /// Whether the edge has two owner faces and its other owner is a removed
    /// face that `BlendRows::reaches` another support.
    linked: bool,
    /// Whether the transition deletes the edge.
    deleted: bool,
}

/// One edge along the axis of a cylinder blend that two of its supports share.
#[derive(Clone, Copy, Debug, PartialEq)]
struct SharedEdge {
    edge: i64,
    /// Whether the span of the edge between its end points covers the axial
    /// extent of the blend's boundary.
    covers: bool,
    /// Whether the transition deletes the edge.
    deleted: bool,
}

/// The boundary edges of each face whose boundary rebuilds.
pub(super) type Boundaries = HashMap<i64, HashSet<i64>>;

/// The spine, axis, radius, and axial extent of one cylinder blend.
#[derive(Clone, Copy)]
struct CylinderBlend {
    spine: BlendSpine,
    axis: CylinderAxis,
    radius: f64,
    low: f64,
    high: f64,
}

impl CylinderBlend {
    /// Whether `point` lies within the axial extent of the blend's boundary.
    fn spans(self, point: Point3) -> bool {
        let position = self.axis.position(point);
        position >= self.low - FILLET_BLEND_EXTENT_TOLERANCE
            && position <= self.high + FILLET_BLEND_EXTENT_TOLERANCE
    }

    /// Whether an edge runs along the axis: `None` when its rows cannot show
    /// it.
    fn runs_along(self, geometry: EdgeGeometry) -> Option<bool> {
        if self.spine.rules_out(geometry) {
            return Some(false);
        }
        geometry
            .is_classified()
            .then(|| self.spine.admits(geometry))
    }
}

/// Rows of both states that locate the edge a blend replaces.
struct BlendRows<'a> {
    edges: HashMap<i64, EdgeGeometry>,
    deleted: HashSet<i64>,
    input_boundaries: &'a Boundaries,
    output_boundaries: &'a Boundaries,
    input_carriers: &'a HashMap<i64, Option<i64>>,
    input_points: HashMap<i64, Option<Point3>>,
    input_ends: HashMap<i64, Option<[Point3; 2]>>,
    output_points: HashMap<i64, Option<Point3>>,
    planes: HashMap<i64, Option<(Point3, Vector3)>>,
    owners: HashMap<i64, Vec<i64>>,
    output_faces: HashSet<i64>,
}

impl<'a> BlendRows<'a> {
    fn new(
        transition: &AsmHistoricalTransition,
        (input, output): (&AsmHistoricalTopology, &AsmHistoricalTopology),
        (input_boundaries, output_boundaries): (&'a Boundaries, &'a Boundaries),
        input_carriers: &'a HashMap<i64, Option<i64>>,
    ) -> Self {
        let mut owners = HashMap::<i64, Vec<i64>>::new();
        for (face, boundary) in input_boundaries {
            for edge in boundary {
                owners.entry(*edge).or_default().push(*face);
            }
        }
        Self {
            edges: edge_geometry(input),
            deleted: transition.topology.edges.deleted.iter().copied().collect(),
            input_boundaries,
            output_boundaries,
            input_carriers,
            input_points: edge_points(input),
            input_ends: edge_ends(input),
            output_points: edge_points(output),
            planes: plane_rows(input),
            owners,
            output_faces: output.faces.iter().copied().collect(),
        }
    }

    /// The lowest and highest positions along `axis` of the interior sample
    /// points of the boundary edges of `blend_face`. `None` when the face has
    /// no rebuilt boundary or no boundary edge, or a boundary edge has no
    /// single finite interior sample.
    fn extent(&self, blend_face: i64, axis: CylinderAxis) -> Option<(f64, f64)> {
        let mut extent = None::<(f64, f64)>;
        for edge in self.output_boundaries.get(&blend_face)? {
            let position = axis.position(self.output_points.get(edge).copied().flatten()?);
            let (low, high) = extent.unwrap_or((position, position));
            extent = Some((low.min(position), high.max(position)));
        }
        extent
    }

    /// Retain shared-edge extent evidence for the selected edge's loss note.
    fn covering_edge(
        &self,
        blend_face: i64,
        (axis, radius): (CylinderAxis, f64),
        shared: &BTreeSet<i64>,
    ) -> Option<Vec<SharedEdge>> {
        let (low, high) = self.extent(blend_face, axis)?;
        let mut edges = Vec::new();
        for edge in shared {
            let [start, end] = self.input_ends.get(edge).copied().flatten()?;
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

    /// The candidates of a cylinder blend whose supports share no edge along
    /// its axis, in rank order. A
    /// candidate lies on the preceding boundary of a support, runs along the
    /// axis, lies farther than the radius from the axis line and within the
    /// axial extent of the blend's boundary, and has a support owner whose
    /// plane touches the cylinder. Candidates rank first when their other
    /// owner is a face that the transition removes and that `reaches`
    /// another support, then by distance from the axis line, then by slot.
    /// The blend replaces the best-ranked deleted candidate. `None` when no
    /// candidate is deleted, or when a row that decides an edge is missing or
    /// unusable.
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
        let mut pool = BTreeSet::new();
        for support in supports {
            pool.extend(self.input_boundaries.get(support)?);
        }
        let mut along = BTreeMap::new();
        for edge in pool {
            if blend.runs_along(self.edges.get(edge).copied().unwrap_or_default())? {
                along.insert(*edge, self.input_points.get(edge).copied().flatten()?);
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
            && self.input_boundaries.get(&face).is_some_and(|boundary| {
                supports
                    .iter()
                    .filter(|other| **other != support)
                    .filter_map(|other| self.input_boundaries.get(other))
                    .flat_map(|edges| boundary.intersection(edges))
                    .filter_map(|edge| along.get(edge))
                    .any(|point| blend.axis.meets(blend.radius, *point) && blend.spans(*point))
            })
    }
}

/// The faces that a transition inserts on new carriers, with the face
/// boundaries and carriers of both states.
pub(super) struct TreatmentFaces {
    pub(super) input_boundaries: Boundaries,
    pub(super) output_boundaries: Boundaries,
    pub(super) input_carriers: HashMap<i64, Option<i64>>,
    /// Each inserted face on a new carrier, with its carrier, its input
    /// supports, and whether those supports are complete.
    pub(super) supports: Vec<(i64, i64, Vec<i64>, bool)>,
}

/// The inserted faces on new carriers of a transition with their supports,
/// or `None` when a face of either state has no rebuilt boundary or no single
/// carrier, a result face on a new carrier is not listed as inserted or
/// persists with a carrier of other geometry than before, the transition
/// inserts no face on a new carrier, or an inserted
/// face on a new carrier has no supports.
pub(super) fn treatment_faces(
    transition: &AsmHistoricalTransition,
    input: &AsmHistoricalTopology,
    output: &AsmHistoricalTopology,
) -> Option<TreatmentFaces> {
    let inserted = &transition.topology.faces.inserted;
    let carriers = super::treatment_candidates::unique_face_carriers(output);
    let input_surfaces = input.surfaces.iter().copied().collect::<HashSet<_>>();
    // A result face on a new carrier that persists from the preceding
    // topology, or that the transition does not list as inserted, could be
    // an unlisted blend.
    let input_faces = input.faces.iter().copied().collect::<HashSet<_>>();
    let listed = inserted.iter().copied().collect::<HashSet<_>>();
    let preceding_carriers = super::treatment_candidates::unique_face_carriers(input);
    let mut surfaces = None;
    for face in &output.faces {
        let carrier = carriers.get(face).copied().flatten()?;
        if !input_surfaces.contains(&carrier)
            && (input_faces.contains(face) || !listed.contains(face))
        {
            // A face that persists with a new carrier of its old geometry
            // is no blend: the transition only recorded the surface again.
            let rerecorded = !listed.contains(face)
                && preceding_carriers
                    .get(face)
                    .copied()
                    .flatten()
                    .is_some_and(|before| {
                        let (old, new) = surfaces.get_or_insert_with(|| {
                            (SurfaceIndex::new(input), SurfaceIndex::new(output))
                        });
                        old.matches(before, new, carrier)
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
    let output_boundaries = super::treatment_candidates::face_boundary_edge_index(output);
    let input_boundaries = super::treatment_candidates::face_boundary_edge_index(input);
    // A face whose boundary does not rebuild, or that has no single carrier,
    // could hide a support or a shared edge, in either state.
    let input_carriers = super::treatment_candidates::unique_face_carriers(input);
    let rebuilt = |faces: &[i64],
                   boundaries: &HashMap<i64, HashSet<i64>>,
                   carriers: &HashMap<i64, Option<i64>>| {
        faces.iter().all(|face| {
            boundaries.contains_key(face) && carriers.get(face).copied().flatten().is_some()
        })
    };
    if !rebuilt(&output.faces, &output_boundaries, &carriers)
        || !rebuilt(&input.faces, &input_boundaries, &input_carriers)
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

/// The blend faces that a transition inserts on new carriers, each with the
/// one deleted edge that it replaces, or `None` when a face of either state
/// has no rebuilt boundary or no single carrier, a result face on a new
/// carrier persists or is not listed as inserted, a new carrier has no spine
/// or finite positive radius row, an adjacent face of a blend maps to no single input
/// face or has no rebuilt boundary, a support has no input boundary, an edge
/// that two supports share has no axis row or tangent, a blend's supports
/// share more than one edge along its spine and the blend is not a cylinder
/// whose row radius is its radius and for which `BlendRows::covering_edge`
/// reads an edge, or none and the blend is not such a cylinder for which
/// `BlendRows::rounded_edge` reads an edge, the transition keeps that edge,
/// two blends replace one edge, or a deleted edge that the covering reading
/// of a blend assumes the blend consumes is replaced by a blend or consumed
/// by another blend.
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
    let mut radii = HashMap::<i64, Option<f64>>::new();
    for row in &output.surface_radii {
        radii
            .entry(row.surface)
            .and_modify(|radius| *radius = None)
            .or_insert(Some(row.radius));
    }
    let rows = BlendRows::new(
        transition,
        (input, output),
        (&input_boundaries, &output_boundaries),
        &input_carriers,
    );
    let axes = cylinder_axes(output);
    let mut blends = Vec::new();
    let mut replaced = HashSet::new();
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
        for (ordinal, left) in supports.iter().enumerate() {
            let left_edges = input_boundaries.get(left)?;
            for right in &supports[ordinal + 1..] {
                let right_edges = input_boundaries.get(right)?;
                let intersection = left_edges.intersection(right_edges);
                for edge in intersection {
                    let geometry = rows.edges.get(edge).copied().unwrap_or_default();
                    if !geometry.is_classified() {
                        return None;
                    }
                    if spine.admits(geometry) {
                        candidates.insert(*edge);
                    }
                }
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
        if !rows.deleted.contains(&edge) || !replaced.insert(edge) {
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

/// Whether a deleted edge that the covering reading of a blend assumes the
/// blend consumes is also `replaced` by a blend or consumed by another blend.
fn consumption_conflicts(blends: &[Blend], replaced: &HashSet<i64>) -> bool {
    let mut consumed = HashSet::new();
    blends.iter().any(|blend| match &blend.found {
        Found::Covering { shared } => shared
            .iter()
            .filter(|edge| !edge.covers && edge.deleted)
            .any(|edge| replaced.contains(&edge.edge) || !consumed.insert(edge.edge)),
        Found::Shared | Found::Overlapping | Found::Inferred { .. } => false,
    })
}

/// The edges each group rounds, sorted, by the constant radius of its blends,
/// or `None` when a blend matches no group radius or more than one.
fn group_edges(radii: &[Option<f64>], blends: &[Blend]) -> Option<Vec<Vec<i64>>> {
    let mut edges = vec![Vec::new(); radii.len()];
    for blend in blends {
        let mut owners = radii.iter().enumerate().filter(|(_, radius)| {
            radius.is_some_and(|radius| {
                (radius - blend.radius).abs() <= FILLET_BLEND_RADIUS_TOLERANCE
            })
        });
        let (Some((owner, _)), None) = (owners.next(), owners.next()) else {
            return None;
        };
        edges.get_mut(owner)?.push(blend.edge);
    }
    for group in &mut edges {
        group.sort_unstable();
    }
    Some(edges)
}

/// Whether the edges of a set agree with the blend edges `slots` at its
/// radius. A set whose records show no edge states none. A partial reading
/// agrees when every edge it states is in `slots`, and a complete one when it
/// states exactly `slots`. Edges outside the input topology are edges that
/// `slots` cannot confirm.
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

/// The group of a set whose edges the blend edges replace, or `None` when
/// they stay. A complete reading that agrees already states the blend edges,
/// in its operand order.
pub(super) fn replaceable<'a>(
    set: &TreatmentSet<'a>,
) -> Option<&'a crate::records::topology::construction::DesignConstructionOperandGroup> {
    let replaced = match &set.edges {
        GroupEdges::Unread => true,
        GroupEdges::State { unresolved, .. } => !unresolved.is_empty(),
        GroupEdges::Unresolved | GroupEdges::Current(_) => false,
    };
    set.group
        .filter(|group| replaced && !group.members().is_empty())
}

/// Bind each `Fillet` group whose operand proofs leave it native or partial
/// to the edges its blends replace.
///
/// A constant-radius fillet replaces each edge that it rounds with a blend
/// face at its group's radius. When every new carrier of the transition is a
/// blend whose supports share one edge along its spine and the transition
/// deletes that edge, those edges hold every rounded edge: a rounded edge
/// that kept its slot would leave its blend with a kept edge along its spine.
/// The blends at a group's radius therefore name exactly its edges, and a
/// tangent chain can give the group more or fewer members than edges. A
/// selection that disagrees with its blend edges contradicts that claim for
/// the whole transition, so then no group binds. A cylinder blend whose
/// supports share no edge along its axis gives its best-ranked deleted
/// candidate. A group that binds such an edge gets a note that states the
/// assumptions of the reading and, when other candidates exist, a note that
/// states the rank and the status of every candidate. A slot that the
/// replaced partial selection already states gets no such note. A cylinder
/// blend whose supports share several edges along its axis gives the one
/// whose span covers the blend's axial extent, with a note that states the
/// status of every shared edge; a stated slot keeps this note, because the
/// edges that the blend consumes stay assumed. Returns whether a group binds, and whether a blend of the transition takes the
/// covering reading.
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
    let mut rebound = false;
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
        return GroupBinding::Refused;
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
    'groups: for (index, (set, slots)) in sets.iter_mut().zip(edges).enumerate() {
        if replaceable(set).is_none() {
            continue;
        }
        let stated = match &set.edges {
            GroupEdges::State { slots, .. } => slots.as_slice(),
            _ => &[],
        };
        let mut inferred = Vec::new();
        for slot in &slots {
            let at = format!(
                "Fillet group {index} of feature {}: the edge at slot {slot} of history state {previous_state_id}",
                feature_id.as_str()
            );
            match found.get(slot) {
                Some(Found::Inferred { candidates }) if !stated.contains(slot) => {
                    let Some(notes) = inferred_edge_notes(&at, candidates) else {
                        continue 'groups;
                    };
                    inferred.extend(notes);
                }
                Some(Found::Overlapping) if !stated.contains(slot) => {
                    inferred.push(F3dLossCode::HistoricalFilletEdgeOverlapAssumed.note(format!(
                        "{at} is the sole deleted shared edge along the cylinder axis whose endpoint span intersects the blend's axial extent within 1e-6 mm. The reading assumes that this edge is rounded although its span does not cover the extent. The group has one constant radius and one blend edge per member."
                    )));
                }
                Some(Found::Overlapping) => {}
                Some(Found::Covering { shared }) => inferred.push(covering_edge_note(&at, shared)),
                Some(Found::Shared | Found::Inferred { .. }) | None => {}
            }
        }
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
    if rebound && overlapping {
        return GroupBinding::BoundOverlapping;
    }
    match (rebound, covering) {
        (false, _) => GroupBinding::Unbound,
        (true, false) => GroupBinding::Bound,
        (true, true) => GroupBinding::BoundCovering,
    }
}

/// What `bind_fillet_groups` or `bind_chamfer_groups` bound from one transition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GroupBinding {
    /// No group binds.
    Unbound,
    /// No group binds, because the edges of a set disagree with its blends or
    /// bevels.
    Refused,
    /// A group binds, and no blend of the transition takes the covering
    /// reading.
    Bound,
    /// A group binds, and a blend of the transition takes the covering
    /// reading.
    BoundCovering,
    /// A group binds through one intersecting edge without a covering edge.
    BoundOverlapping,
}

/// The notes of an edge that a blend reading infers from `candidates`, in
/// rank order: the assumptions of the reading and, when other candidates
/// exist, the rank and status of every candidate. `None` when no candidate
/// is deleted.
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
            .collect::<Vec<_>>()
            .join(", ");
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
                slots.join(", ")
            ),
        };
        notes.push(F3dLossCode::HistoricalFilletEdgeAmbiguous.note(format!(
            "{at} is the best-ranked deleted candidate of {} candidates. The reading assumes that the rounded edge is the best-ranked deleted candidate. The rank puts linked candidates first, then candidates nearer the axis line, then lower slots. A linked candidate has two owner faces, and its other owner is a removed face that meets another support at an edge along the axis whose interior sample point lies on the blend cylinder and within the blend's axial extent.{skip} Candidates in rank order: {status}.",
            candidates.len()
        )));
    }
    Some(notes)
}

/// The note of an edge that a blend reading takes from the edges `shared`
/// along the blend's axis that its supports share, in slot order.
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
        .collect::<Vec<_>>()
        .join(", ");
    F3dLossCode::HistoricalFilletEdgeCovering.note(format!(
        "{at} is inferred from the blend geometry, because the blend's supports share {} edges along its axis. The reading assumes the following about the rounded edge. It is the one shared edge whose span between its end points covers the blend's axial extent within 1e-6 mm at each end. Its interior sample point lies more than 1e-6 mm beyond the radius from the axis line. The transition deletes it. The reading also assumes that the blend consumes the other shared edges within its axial extent that the transition deletes. Shared edges within the axial extent in slot order: {status}.",
        shared.len()
    ))
}

/// Loss notes and inferred history bindings of `bind_treatment_edges`.
pub(crate) struct TreatmentBlendBindings {
    pub(crate) notes: Vec<LossNote>,
    pub(crate) equal_radius_blend_groups: HashSet<String>,
    /// Each unbound scope that took the one history in which its edges
    /// resolve, with that history's id.
    pub(crate) inferred_scope_histories: Vec<(String, String)>,
    /// The positions of the treatments whose edges disagree with the blends or
    /// bevels of their transition.
    pub(crate) refused: Vec<usize>,
}

/// Bind the edges of each fillet from the blend faces of its transition and
/// of each chamfer from the bevel faces of its transition, with a note for
/// each edge that the binding infers.
pub(crate) fn bind_treatment_edges(
    treatments: &mut [Treatment<'_>],
    histories: &mut [AsmHistory],
    scope_histories: &HashMap<String, String>,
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
                scope_histories,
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
                    scope_histories,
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
        super::binding_histories::BindingHistories::Shared(histories),
        jobs,
        true,
        |all,
         history_index,
         previous_index,
         input,
         group,
         out: &mut Vec<(usize, Option<usize>, _, Vec<LossNote>, GroupBinding)>| {
            let Some(history) = all.get(history_index) else {
                return;
            };
            let Some(previous_state) = history.states().get(previous_index) else {
                return;
            };
            let mut stepped_outputs: crate::history_records::fast_map::FastMap<
                usize,
                Option<AsmHistoricalTopology>,
            > = crate::history_records::fast_map::FastMap::default();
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
                            != crate::history_records::AsmTopologyScope::Retained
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
                out.push((position, candidate, bound.sets, local_notes, binding));
            }
        },
    );
    let mut primary_results: crate::history_records::fast_map::FastMap<usize, _> =
        crate::history_records::fast_map::FastMap::default();
    let mut candidate_results = crate::history_records::fast_map::FastMap::default();
    for batch in batches {
        for (position, candidate, sets, local_notes, binding) in batch {
            match candidate {
                None => {
                    primary_results.insert(position, (sets, local_notes, binding));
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
    let mut refused = Vec::new();
    for (position, ((treatment, state), candidates)) in treatments
        .iter_mut()
        .zip(states)
        .zip(candidates)
        .enumerate()
    {
        if state.is_some() {
            if let Some((sets, mut primary_notes, binding)) = primary_results.remove(&position) {
                treatment.sets = sets;
                notes.append(&mut primary_notes);
                if binding == GroupBinding::Refused {
                    refused.push(position);
                }
            }
            continue;
        }
        // An unbound scope whose state pair several histories hold takes the
        // one history whose blends bind a group and leave every group
        // historical, ranking histories that bind through the covering
        // reading below the others.
        let mut results_for_pos = candidate_results.remove(&position).unwrap_or_default();
        results_for_pos.sort_unstable_by_key(|(idx, ..)| *idx);
        let mut resolved = Vec::new();
        for (candidate, sets, candidate_notes, binding) in results_for_pos {
            let Some(state) = candidates.get(candidate) else {
                continue;
            };
            if !matches!(binding, GroupBinding::Bound | GroupBinding::BoundCovering) {
                continue;
            }
            let every_set_historical = sets
                .iter()
                .all(|set| matches!(set.edges, GroupEdges::State { .. }));
            if every_set_historical {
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
            }));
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
        refused,
    }
}

/// Settle the treatments whose edges come from recipe nodes against the edges
/// that the first sides of their members give in `readings`.
///
/// Each refused treatment of `bindings` binds again from the first sides: the
/// blends and bevels of a transition name exactly the treated edges, so a node
/// edge that contradicts them names a like-named copy. Where the first sides
/// contradict them too, the nodes stay with a note. A group whose nodes
/// replace a reading of its first sides together by other edges gets a note.
/// Returns the scopes that take the first sides.
pub(crate) fn settle_node_edges<'a>(
    treatments: &mut [Treatment<'a>],
    histories: &mut [AsmHistory],
    scope_histories: &HashMap<String, String>,
    readings: &HashMap<String, TreatmentReading>,
    bindings: &mut TreatmentBlendBindings,
) -> Vec<&'a DesignParameterScope> {
    let mut trials = Vec::new();
    let mut sources = Vec::new();
    for &position in &bindings.refused {
        let Some(reading) = readings.get(&treatments[position].scope.id) else {
            continue;
        };
        let mut trial = treatments[position].clone();
        for (set, edges) in trial.sets.iter_mut().zip(&reading.edges) {
            set.edges = edges.clone();
        }
        trials.push(trial);
        sources.push((position, reading));
    }
    let mut scopes = Vec::new();
    let mut settled = HashSet::new();
    if !trials.is_empty() {
        let rebound = bind_treatment_edges(&mut trials, histories, scope_histories);
        let refused = rebound.refused.into_iter().collect::<HashSet<_>>();
        for (index, (trial, (position, reading))) in trials.into_iter().zip(sources).enumerate() {
            if refused.contains(&index) {
                bindings
                    .notes
                    .push(node_against_faces_note(trial.feature.as_str()));
                continue;
            }
            scopes.push(trial.scope);
            settled.insert(position);
            treatments[position].sets = trial.sets;
            bindings.notes.extend(reading.notes.iter().cloned());
        }
        bindings.notes.extend(rebound.notes);
        bindings
            .equal_radius_blend_groups
            .extend(rebound.equal_radius_blend_groups);
    }
    for (position, treatment) in treatments.iter().enumerate() {
        if settled.contains(&position) {
            continue;
        }
        let Some(reading) = readings.get(&treatment.scope.id) else {
            continue;
        };
        let first_sides = reading.edges.iter().zip(&reading.member_edges);
        for (set, (first_side, member_edges)) in treatment.sets.iter().zip(first_sides) {
            if let Some(group) = set
                .group
                .filter(|_| replaces_group_reading(&set.edges, first_side, member_edges))
            {
                bindings.notes.push(node_over_group_note(&group.id));
            }
        }
    }
    scopes
}

/// Whether `edges` replaces edges that `first_side` reads from the members of a
/// group together: an assumed reading of the whole group with other edges, or
/// an edge that no member alone gives. `member_edges` holds the edges of the
/// single members of the group, which the reading of each node settles.
fn replaces_group_reading(
    edges: &GroupEdges,
    first_side: &GroupEdges,
    member_edges: &HashSet<i64>,
) -> bool {
    let GroupEdges::State {
        slots: replaced,
        unresolved,
        inferred,
        ..
    } = first_side
    else {
        return false;
    };
    let GroupEdges::State { slots, .. } = edges else {
        return false;
    };
    let assumed = *inferred
        && unresolved.is_empty()
        && slots.iter().collect::<BTreeSet<_>>() != replaced.iter().collect::<BTreeSet<_>>();
    assumed
        || replaced
            .iter()
            .any(|edge| !slots.contains(edge) && !member_edges.contains(edge))
}

fn node_against_faces_note(feature: &str) -> LossNote {
    F3dLossCode::HistoricalEdgeSelectionRecipeNodeAssumed.note(format!(
        "feature {feature} reads its edges from the recipes of its members as face-recipe nodes. The blend or bevel faces of the operation name other edges than the nodes, and other edges than the first-side readings of the recipes. The reading assumes that the nodes name the selected edges (DR-4191)."
    ))
}

fn node_over_group_note(group: &str) -> LossNote {
    F3dLossCode::HistoricalEdgeSelectionRecipeNodeAssumed.note(format!(
        "Group {group} reads its edges from the recipes of its members as face-recipe nodes, in place of other edges that the first-side readings select for the members of the group together. The reading assumes that the nodes name the selected edges (DR-4191)."
    ))
}

/// Bind the sets of a fillet or chamfer from the blends or bevels of its
/// transition. Only a fillet reports notes.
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
pub(super) mod tests;
