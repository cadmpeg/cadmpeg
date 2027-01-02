// SPDX-License-Identifier: Apache-2.0
//! Complete fillet and chamfer sets whose members keep several candidate edges
//! or have lost their reference.

use super::blend_spine::{
    blend_spines, cylinder_axes, edge_points, plane_rows, BlendSpine, EdgeRows,
};
use super::chamfer_blends::CHAMFER_ALONG_TOLERANCE;
use super::fillet_blends::{
    replaceable, FILLET_BLEND_EXTENT_TOLERANCE, FILLET_BLEND_RADIUS_TOLERANCE,
};
use super::topology_cache::BoundaryEdges;
use super::treatment_candidates::{
    shared_support_edges, treatment_face_supports, unique_face_carriers,
};
use crate::design::edge_resolve::group_edges::{
    GroupEdges, Treatment, TreatmentSet, TreatmentSize,
};
use crate::design::edge_resolve::{
    first_side_pair_note, first_side_shared_edges, is_edge_of_sole_faces, member_edge_readings,
    resolved_edge_operand, treated_pieces_note,
};
use crate::design::scope_members::Operands;
use cadmpeg_f3d_native::history_records::face_points::VertexPositions;
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_f3d_native::history_records::keyed_rows::unique_rows;
use cadmpeg_f3d_native::history_records::{AsmHistoricalTopology, AsmHistoricalTransition};
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::edge_identity::{
    DesignEdgeIdentityOperand, DesignEdgeOperand,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use std::collections::{BTreeSet, HashMap};

/// What the new faces of a transition show of the edges that it deletes.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ReplacedEdges {
    /// Each edge that a blend or a bevel replaces, with the radius of the blend.
    replaced: Vec<(i64, Option<f64>)>,
    /// The edges that two supports of a blend or a bevel share along it and
    /// that no blend or bevel replaces.
    passed: BTreeSet<i64>,
    /// The edges that two kept supports of a blend or a bevel share across it,
    /// where no blend or bevel replaces them and every new face beside them is
    /// read.
    crossed: BTreeSet<i64>,
    /// The deleted edges of the faces beside a new face whose supports are not
    /// all read, where no blend or bevel replaces them.
    open: BTreeSet<i64>,
}

impl ReplacedEdges {
    /// Whether the new faces allow that a set of `size` treats `edge`.
    fn allows(&self, edge: i64, size: TreatmentSize) -> bool {
        if self.passed.contains(&edge) || self.open.contains(&edge) {
            return false;
        }
        let TreatmentSize::Radius(radius) = size else {
            return true;
        };
        self.replaced
            .iter()
            .filter(|(replaced, _)| *replaced == edge)
            .filter_map(|(_, blend)| *blend)
            .all(|blend| (blend - radius).abs() <= FILLET_BLEND_RADIUS_TOLERANCE)
    }

    /// Those of the edges `candidates` of one member that a set of `size`
    /// treats. `None` where the new faces leave a candidate open.
    fn treated(&self, candidates: &[i64], size: TreatmentSize) -> Option<BTreeSet<i64>> {
        let mut treated = BTreeSet::new();
        for &edge in candidates {
            if self.replaced.iter().any(|(replaced, _)| *replaced == edge) {
                if !self.allows(edge, size) {
                    return None;
                }
                treated.insert(edge);
            } else if !self.crossed.contains(&edge) {
                return None;
            }
        }
        (!treated.is_empty()).then_some(treated)
    }
}

/// The surface of a new face that can replace an edge.
#[derive(Clone, Copy)]
enum Strip {
    Blend(BlendSpine),
    Bevel {
        origin: Point3,
        normal: Vector3,
    },
    /// The bevel of a circular edge: a cone about the axis of the edge.
    ConeBevel(BlendSpine),
}

/// The rows of both states that locate the edge along a new face.
struct StripRows<'a> {
    edges: EdgeRows<'a>,
    points: FastMap<i64, Option<Point3>>,
    ends: VertexPositions,
    output_points: FastMap<i64, Option<Point3>>,
}

impl StripRows<'_> {
    /// The edges of `shared` along `strip`, or `None` where an edge has no
    /// usable axis row or tangent. The tangent alone can show that an edge does
    /// not run along a cone.
    fn along(&self, strip: Strip, shared: &BTreeSet<i64>) -> Option<Vec<i64>> {
        let mut along = Vec::new();
        for &edge in shared {
            let geometry = self.edges.geometry(edge);
            if matches!(strip, Strip::ConeBevel(spine) if spine.rules_out(geometry)) {
                continue;
            }
            if !geometry.is_classified() {
                return None;
            }
            let runs = match strip {
                Strip::Blend(spine) | Strip::ConeBevel(spine) => spine.admits(geometry),
                Strip::Bevel { normal, .. } => {
                    let tangent = geometry.tangent()?.unit()?;
                    normal.unit()?.dot(tangent).abs() <= CHAMFER_ALONG_TOLERANCE
                }
            };
            if runs {
                along.push(edge);
            }
        }
        Some(along)
    }

    /// The length by which the new face with `boundary` runs beside the
    /// straight `edge`.
    fn overlap(&self, edge: i64, boundary: &[i64]) -> Option<f64> {
        let direction = self.edges.geometry(edge).tangent()?.unit()?;
        let [start, end] = self.ends.edge_ends(edge)?;
        let position = |point: Point3| point.vector_from(start).dot(direction);
        let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
        for side in boundary {
            let at = position(self.output_points.get(side).copied().flatten()?);
            low = low.min(at);
            high = high.max(at);
        }
        let end = position(end);
        Some(high.min(end.max(0.0)) - low.max(end.min(0.0)))
    }

    /// The edges of `along` beside which the new face runs longest, and of
    /// edges with one length the nearest. `None` where a row is absent.
    fn longest(
        &self,
        along: &[i64],
        boundary: &[i64],
        distance: impl Fn(Point3) -> f64,
    ) -> Option<Vec<i64>> {
        let mut beside = Vec::new();
        for &edge in along {
            let point = self.points.get(&edge).copied().flatten()?;
            beside.push((edge, self.overlap(edge, boundary)?, distance(point)));
        }
        let length = beside.iter().map(|row| row.1).fold(0.0, f64::max);
        if length <= FILLET_BLEND_EXTENT_TOLERANCE {
            return Some(Vec::new());
        }
        beside.retain(|row| row.1 >= length - FILLET_BLEND_EXTENT_TOLERANCE);
        let nearest = beside.iter().map(|row| row.2).fold(f64::INFINITY, f64::min);
        beside.retain(|row| row.2 <= nearest + FILLET_BLEND_EXTENT_TOLERANCE);
        Some(beside.into_iter().map(|row| row.0).collect())
    }

    /// Whether the straight edge `piece` lies on the line of the straight
    /// `edge` and the new face with `boundary` runs beside its whole length.
    fn is_piece_beside(&self, piece: i64, edge: i64, boundary: &[i64]) -> bool {
        let read = || {
            let [start, end] = self.ends.edge_ends(edge)?;
            let direction = end.vector_from(start).unit()?;
            let [first, last] = self.ends.edge_ends(piece)?;
            let middle = |edge: i64| self.points.get(&edge).copied().flatten();
            let on_line = [middle(edge)?, first, middle(piece)?, last]
                .into_iter()
                .all(|point| {
                    point.vector_from(start).cross(direction).norm()
                        <= FILLET_BLEND_EXTENT_TOLERANCE
                });
            let length = last.vector_from(first).norm();
            let beside = self.overlap(piece, boundary)?;
            Some(on_line && beside >= length - FILLET_BLEND_EXTENT_TOLERANCE)
        };
        read().unwrap_or(false)
    }
}

/// The deleted edges of the input state by the surfaces of their two faces.
struct DeletedEdges {
    faces: FastMap<i64, Vec<i64>>,
    carriers: FastMap<i64, Option<i64>>,
}

impl DeletedEdges {
    fn new(
        input: &AsmHistoricalTopology,
        boundaries: &BoundaryEdges,
        deleted: &FastSet<i64>,
    ) -> Self {
        let mut faces = FastMap::<i64, Vec<i64>>::default();
        for (face, boundary) in boundaries.iter() {
            for &edge in boundary {
                if deleted.contains(&edge) {
                    faces.entry(edge).or_default().push(face);
                }
            }
        }
        Self {
            faces,
            carriers: unique_face_carriers(input),
        }
    }

    /// The surfaces of the two faces of `edge`, in slot order.
    fn surfaces(&self, edge: i64) -> Option<[i64; 2]> {
        let [left, right] = *self.faces.get(&edge)?.as_slice() else {
            return None;
        };
        let carrier = |face: i64| self.carriers.get(&face).copied().flatten();
        let mut surfaces = [carrier(left)?, carrier(right)?];
        surfaces.sort_unstable();
        Some(surfaces)
    }

    /// The other edges between the two surfaces of `edge` whose faces are all
    /// `admitted`.
    fn between_the_surfaces_of(&self, edge: i64, admitted: impl Fn(i64) -> bool) -> Vec<i64> {
        let Some(surfaces) = self.surfaces(edge) else {
            return Vec::new();
        };
        let mut pieces = self
            .faces
            .iter()
            .filter(|(piece, faces)| {
                **piece != edge
                    && faces.iter().all(|face| admitted(*face))
                    && self.surfaces(**piece) == Some(surfaces)
            })
            .map(|(piece, _)| *piece)
            .collect::<Vec<_>>();
        pieces.sort_unstable();
        pieces
    }
}

/// Each edge of an input face that is absent from the output together with its
/// surface, with these faces.
fn removed_face_edges(
    transition: &AsmHistoricalTransition,
    input: &AsmHistoricalTopology,
    output: &AsmHistoricalTopology,
    input_boundaries: &BoundaryEdges,
) -> FastMap<i64, Vec<i64>> {
    let carriers = unique_face_carriers(input);
    let used = output
        .face_surfaces
        .iter()
        .map(|row| row.carrier)
        .collect::<FastSet<_>>();
    let mut edges = FastMap::<i64, Vec<i64>>::default();
    for &face in &transition.topology.faces.deleted {
        let carrier = carriers.get(&face).copied().flatten();
        if carrier.is_none_or(|carrier| used.contains(&carrier)) {
            continue;
        }
        for &edge in input_boundaries.get(face).unwrap_or_default() {
            edges.entry(edge).or_default().push(face);
        }
    }
    edges
}

/// The input edges of the kept faces beside the new face with `boundary`.
///
/// `None` where an edge of the new face has no other face, and where a face
/// beside it is neither a face of the input nor on a new surface.
fn edges_beside<'a>(
    face: i64,
    boundary: &[i64],
    owners: &FastMap<i64, Vec<i64>>,
    on_new_surface: &FastSet<i64>,
    input_boundaries: &'a BoundaryEdges,
) -> Option<Vec<&'a [i64]>> {
    let mut beside = Vec::new();
    for edge in boundary {
        let others = owners.get(edge)?.iter().filter(|other| **other != face);
        let before = beside.len();
        for other in others {
            beside.push(if on_new_surface.contains(other) {
                &[][..]
            } else {
                input_boundaries.get(*other)?
            });
        }
        if beside.len() == before {
            return None;
        }
    }
    Some(beside)
}

/// The circle about the axis of each cone of `output`, as a spine.
fn cone_spines(output: &AsmHistoricalTopology) -> FastMap<i64, BlendSpine> {
    unique_rows(
        output
            .surface_cones
            .iter()
            .map(|row| (row.surface, (row.apex, row.axis))),
    )
    .into_iter()
    .filter_map(|(surface, row)| {
        let (origin, axis) = row?;
        let direction = axis.unit()?;
        Some((surface, BlendSpine::Circle { origin, direction }))
    })
    .collect()
}

/// Read the edges that the new faces of a transition replace.
///
/// A blend or a bevel replaces the deleted edge that two of its supports share
/// along it. Where they share several, it replaces the one beside which it
/// runs longest, and of edges with one length the nearest. A new face that
/// bounds an edge of a removed face took the place of that face there, so the
/// removed face is a support too, for the edge that the new face replaces.
/// Another deleted edge on the line of the replaced edge, between the same two
/// surfaces, is a further piece of it: the new face replaces the piece too
/// where it runs beside its whole length and each face of the piece is a
/// support or absent from the output. A cone replaces the one circular edge of
/// its supports about its axis, and is not read without such an edge. An edge
/// beside a new face that the rows do not read is neither replaced nor passed.
/// `None` where a face beside a new face is not read.
pub(super) fn replaced_edges(
    transition: &AsmHistoricalTransition,
    input: &AsmHistoricalTopology,
    output: &AsmHistoricalTopology,
) -> Option<ReplacedEdges> {
    let input_boundaries = BoundaryEdges::new(input);
    let output_boundaries = BoundaryEdges::new(output);
    let spines = blend_spines(output);
    let axes = cylinder_axes(output);
    let planes = plane_rows(output);
    let cones = cone_spines(output);
    let radii = unique_rows(
        output
            .surface_radii
            .iter()
            .map(|row| (row.surface, row.radius)),
    );
    let rows = StripRows {
        edges: EdgeRows::new(input),
        points: edge_points(input),
        ends: VertexPositions::new(input),
        output_points: edge_points(output),
    };
    let deleted = transition
        .topology
        .edges
        .deleted
        .iter()
        .copied()
        .collect::<FastSet<_>>();
    let mut found = ReplacedEdges::default();
    let mut unread = BTreeSet::new();
    let mut deleted_edges = None;
    let deleted_faces = transition
        .topology
        .faces
        .deleted
        .iter()
        .copied()
        .collect::<FastSet<_>>();
    let faces = treatment_face_supports(
        &transition.topology.faces.inserted,
        output,
        input,
        &output_boundaries,
    );
    let on_new_surface = faces.iter().map(|(face, ..)| *face).collect::<FastSet<_>>();
    let carriers = unique_face_carriers(output);
    let kept = input.surfaces.iter().copied().collect::<FastSet<_>>();
    let mut inserted = transition.topology.faces.inserted.iter();
    let every_surface_read = inserted.all(|face| {
        let carrier = carriers.get(face).copied().flatten();
        on_new_surface.contains(face) || carrier.is_some_and(|carrier| kept.contains(&carrier))
    });
    if !every_surface_read {
        return None;
    }
    let removed = removed_face_edges(transition, input, output, &input_boundaries);
    if faces.iter().any(|(.., complete)| !complete) {
        let mut owners = FastMap::<i64, Vec<i64>>::default();
        for (face, boundary) in output_boundaries.iter() {
            for &edge in boundary {
                owners.entry(edge).or_default().push(face);
            }
        }
        for (face, ..) in faces.iter().filter(|(.., complete)| !complete) {
            let boundary = output_boundaries.get(*face)?;
            let beside =
                edges_beside(*face, boundary, &owners, &on_new_surface, &input_boundaries)?;
            let beside = beside.into_iter().flatten().copied();
            found
                .open
                .extend(beside.filter(|edge| deleted.contains(edge)));
        }
        let between_removed = removed.iter().filter(|(_, faces)| faces.len() > 1);
        found.open.extend(
            between_removed
                .map(|(edge, _)| *edge)
                .filter(|edge| deleted.contains(edge)),
        );
    }
    for (face, carrier, kept_supports, _) in faces.iter().filter(|(.., complete)| *complete) {
        let boundary = output_boundaries.get(*face)?;
        let deleted_between = |supports: &[i64]| {
            shared_support_edges(supports, &input_boundaries)
                .map(|(_, edge)| edge)
                .filter(|edge| deleted.contains(edge))
                .collect::<BTreeSet<_>>()
        };
        let removed_supports = boundary
            .iter()
            .filter_map(|edge| removed.get(edge))
            .flatten()
            .copied()
            .collect::<BTreeSet<_>>();
        let replaces_face = !removed_supports.is_empty();
        let kept_shared = deleted_between(kept_supports);
        let mut supports = removed_supports;
        supports.extend(kept_supports);
        let shared = deleted_between(&supports.into_iter().collect::<Vec<_>>());
        let strip = spines
            .get(carrier)
            .copied()
            .map(Strip::Blend)
            .or_else(|| {
                let (origin, normal) = planes.get(carrier).copied().flatten()?;
                Some(Strip::Bevel { origin, normal })
            })
            .or_else(|| cones.get(carrier).copied().map(Strip::ConeBevel));
        let read = strip.and_then(|strip| {
            let along = rows.along(strip, &shared)?;
            if matches!(strip, Strip::ConeBevel(_)) && along.len() != 1 {
                return None;
            }
            if along.is_empty() || (along.len() == 1 && !replaces_face) {
                return Some((along.clone(), along));
            }
            let beside = match strip {
                Strip::Blend(BlendSpine::Line { .. }) => {
                    let axis = axes.get(carrier)?;
                    rows.longest(&along, boundary, |point| axis.distance(point))?
                }
                Strip::Blend(BlendSpine::Circle { .. }) | Strip::ConeBevel(_) => return None,
                Strip::Bevel { origin, normal } => {
                    let normal = normal.unit()?;
                    rows.longest(&along, boundary, |point| {
                        point.vector_from(origin).dot(normal).abs()
                    })?
                }
            };
            (!replaces_face || !beside.is_empty()).then_some((beside, along))
        });
        let Some((beside, along)) = read else {
            unread.extend(shared);
            continue;
        };
        let across = kept_shared.iter().filter(|edge| !along.contains(edge));
        found.crossed.extend(across);
        found.passed.extend(along);
        let Some((edge, others)) = beside.split_first() else {
            continue;
        };
        let pieces = deleted_edges
            .get_or_insert_with(|| DeletedEdges::new(input, &input_boundaries, &deleted))
            .between_the_surfaces_of(*edge, |face| {
                kept_supports.contains(&face) || deleted_faces.contains(&face)
            })
            .into_iter()
            .filter(|piece| rows.is_piece_beside(*piece, *edge, boundary))
            .collect::<Vec<_>>();
        if others.iter().all(|other| pieces.contains(other)) {
            let radius = match strip {
                Some(Strip::Blend(_)) => radii.get(carrier).copied().flatten(),
                _ => None,
            };
            found.replaced.push((*edge, radius));
            found
                .replaced
                .extend(pieces.into_iter().map(|piece| (piece, radius)));
        }
    }
    for (edge, _) in &found.replaced {
        found.passed.remove(edge);
        found.crossed.remove(edge);
        found.open.remove(edge);
    }
    found.passed.retain(|edge| !unread.contains(edge));
    let (passed, open) = (&found.passed, &found.open);
    found
        .crossed
        .retain(|edge| !unread.contains(edge) && !passed.contains(edge) && !open.contains(edge));
    Some(found)
}

/// State the edges of each open set whose members have together as many
/// deleted candidate edges as the set has members.
///
/// The members of a set select distinct edges, so the set is all of these
/// edges, whichever member selects which. A set stays open where the new faces
/// of its transition pass one of the edges or replace it at another radius,
/// where another set of the feature holds one of them, and where its
/// transition is not read.
///
/// The only open set of a feature whose members have other candidates takes the
/// ones that the new faces replace, see [`treated_edges`].
pub(crate) fn complete(
    treatments: &mut [Treatment<'_>],
    operands: &[DesignEdgeOperand],
    identities: &[DesignEdgeIdentityOperand],
    replaced: &HashMap<String, ReplacedEdges>,
    losses: &mut Vec<LossNote>,
) {
    let operands = &Operands::of(operands);
    for treatment in treatments {
        let (Some(state_id), Some(replaced)) = (
            treatment.scope.previous_history_state_id(),
            replaced.get(&treatment.scope.id),
        ) else {
            continue;
        };
        let open = |set: &&TreatmentSet<'_>| set.edges.complete().is_none();
        let sole_open = treatment.sets.iter().filter(open).count() == 1;
        let covered = treatment
            .sets
            .iter()
            .map(|set| {
                let covered = covered_edges(set, state_id, operands, identities)
                    .filter(|edges| edges.iter().all(|edge| replaced.allows(*edge, set.size)));
                let note: SetNote = if covered.is_some() {
                    first_side_pair_note
                } else {
                    treated_pieces_note
                };
                let edges = match covered {
                    None if sole_open => {
                        treated_edges(set, state_id, operands, identities, replaced)
                    }
                    covered => covered,
                };
                edges.map(|edges| (edges, note))
            })
            .collect::<Vec<_>>();
        let held = treatment
            .sets
            .iter()
            .zip(&covered)
            .map(|(set, covered)| match (covered, &set.edges) {
                (Some((edges, _)), _) | (None, GroupEdges::State { slots: edges, .. }) => {
                    edges.clone()
                }
                (None, _) => Vec::new(),
            })
            .collect::<Vec<_>>();
        for (index, (set, covered)) in treatment.sets.iter_mut().zip(covered).enumerate() {
            let (Some(group), Some((edges, note))) = (set.group, covered) else {
                continue;
            };
            let shared = held.iter().enumerate().any(|(other, slots)| {
                other != index && slots.iter().any(|slot| edges.contains(slot))
            });
            if shared {
                continue;
            }
            set.edges = GroupEdges::state(state_id, edges).assumed();
            losses.push(note(group));
        }
    }
}

/// State the edges of each open set whose open members state no edge that the
/// other members leave open.
///
/// A member that is `lost` has no reference and selects no edge. The candidate
/// edges of another open member are all stated by the other members, or the
/// member selects the one that they do not state.
pub(crate) fn complete_by_members(
    treatments: &mut [Treatment<'_>],
    operands: &[DesignEdgeOperand],
    identities: &[DesignEdgeIdentityOperand],
    lost: impl Fn(&DesignConstructionOperandGroup, u32) -> bool,
    losses: &mut Vec<LossNote>,
) {
    let operands = &Operands::of(operands);
    for treatment in treatments {
        let Some(state_id) = treatment.scope.previous_history_state_id() else {
            continue;
        };
        let read = treatment
            .sets
            .iter()
            .map(|set| member_edges(set, state_id, operands, identities, &lost))
            .collect::<Vec<_>>();
        for (index, read) in read.into_iter().enumerate() {
            let Some(read) = read else {
                continue;
            };
            let shared = treatment.sets.iter().enumerate().any(|(other, set)| {
                other != index
                    && matches!(&set.edges, GroupEdges::State { slots, .. }
                        if slots.iter().any(|slot| read.edges.contains(slot)))
            });
            let Some(set) = treatment.sets.get_mut(index).filter(|_| !shared) else {
                continue;
            };
            let Some(group) = set.group else {
                continue;
            };
            set.edges = GroupEdges::state(state_id, read.edges).assumed();
            if read.candidates {
                losses.push(remaining_candidate_note(group));
            }
            if !read.lost.is_empty() {
                let records = read
                    .lost
                    .iter()
                    .map(ToString::to_string)
                    .collect::<crate::loss::named_records::NamedRecords>();
                losses.push(
                    crate::loss::F3dLossCode::FeatureSelectionReferenceLost
                        .note(format!(
                            "feature {}: the design lost the reference of its picks {records}: they select no edge, and the set is the edges of its other picks.",
                            treatment.feature
                        ))
                        .with_entity(treatment.feature.as_str()),
                );
            }
        }
    }
}

/// The loss of a set whose open members take what its other members leave.
fn remaining_candidate_note(group: &DesignConstructionOperandGroup) -> LossNote {
    crate::loss::F3dLossCode::HistoricalEdgeSelectionFirstSidePairAssumed.note(format!(
        "Group {} is read with the assumption that a member with several candidate edges selects the one that the other members leave, and adds no edge when they state each of them.",
        group.id
    ))
}

/// The edges of a set as its members state them.
struct MemberEdges {
    edges: Vec<i64>,
    /// The members without a reference.
    lost: Vec<u32>,
    /// A member has several candidate edges.
    candidates: bool,
}

/// The edges of an open set with an open member, as [`complete_by_members`]
/// reads them.
fn member_edges(
    set: &TreatmentSet<'_>,
    state_id: i64,
    operands: &Operands<'_, DesignEdgeOperand>,
    identities: &[DesignEdgeIdentityOperand],
    lost: impl Fn(&DesignConstructionOperandGroup, u32) -> bool,
) -> Option<MemberEdges> {
    let group = set.group?;
    let open = OpenSet::read(set, state_id, operands, identities, |record| {
        lost(group, record)
    })?;
    let mut read = MemberEdges {
        edges: Vec::new(),
        lost: open.lost.clone(),
        candidates: false,
    };
    let mut waiting = Vec::new();
    for operand in &open.members {
        let identity = || {
            let mut identities = open.identities.iter();
            identities
                .find(|identity| identity.record_index() == operand.record_index())?
                .resolved_edge_slot
        };
        if let Some(edge) = resolved_edge_operand(operand).or_else(identity) {
            if !read.edges.contains(&edge) {
                read.edges.push(edge);
            }
        } else if lost(group, operand.record_index()) {
            read.lost.push(operand.record_index());
        } else {
            waiting.push(*operand);
        }
    }
    if read.edges.is_empty() || (read.lost.is_empty() && waiting.is_empty()) {
        return None;
    }
    read.candidates = !waiting.is_empty();
    while !waiting.is_empty() {
        let before = waiting.len();
        let mut left = Vec::new();
        for operand in waiting {
            let mut readings = member_edge_readings(operand)
                .into_iter()
                .map(|candidates| {
                    let unstated = candidates.into_iter();
                    unstated
                        .filter(|edge| !read.edges.contains(edge))
                        .collect::<BTreeSet<_>>()
                })
                .collect::<Vec<_>>();
            readings.dedup();
            let [unstated] = readings.as_slice() else {
                return None;
            };
            match unstated.iter().copied().collect::<Vec<_>>().as_slice() {
                [] => {}
                [edge] if operand.transition_deleted_edge_slots.contains(edge) => {
                    read.edges.push(*edge);
                }
                _ => left.push(operand),
            }
        }
        if left.len() == before {
            return None;
        }
        waiting = left;
    }
    open.agrees_with(&read.edges).then_some(read)
}

/// The loss of a completed set.
type SetNote = fn(&DesignConstructionOperandGroup) -> LossNote;

/// The members of an open set and the edges that it states so far.
struct OpenSet<'a> {
    stated: &'a [i64],
    members: Vec<&'a DesignEdgeOperand>,
    /// The members without an edge operand that lost their reference.
    lost: Vec<u32>,
    identities: Vec<&'a DesignEdgeIdentityOperand>,
}

impl<'a> OpenSet<'a> {
    fn read(
        set: &'a TreatmentSet<'_>,
        state_id: i64,
        operands: &Operands<'a, DesignEdgeOperand>,
        identities: &'a [DesignEdgeIdentityOperand],
        is_lost: impl Fn(u32) -> bool,
    ) -> Option<Self> {
        let group = replaceable(set)?;
        let stated = match &set.edges {
            GroupEdges::State {
                state_id: stated,
                slots,
                ..
            } if *stated == state_id => slots.as_slice(),
            GroupEdges::Unread => &[],
            _ => return None,
        };
        let stream = native_stream(&group.id);
        let mut records = BTreeSet::new();
        let (mut members, mut lost) = (Vec::new(), Vec::new());
        for member in group.members() {
            if !records.insert(member.value) {
                return None;
            }
            match operands.sole(group, member.value) {
                Some(operand) => members.push(operand),
                None if is_lost(member.value) => lost.push(member.value),
                None => return None,
            }
        }
        let identities = identities
            .iter()
            .filter(|identity| {
                identity.scope_record_index == group.scope_record_index
                    && identity.group_record_index == group.record_index
                    && native_stream(&identity.id) == stream
            })
            .collect();
        Some(Self {
            stated,
            members,
            lost,
            identities,
        })
    }

    /// Whether `edges` hold every edge that the set states or that a persistent
    /// identity of a member names, and no identity names another edge than the
    /// recipe of its member.
    fn agrees_with(&self, edges: &[i64]) -> bool {
        let contradicted = self.members.iter().any(|operand| {
            resolved_edge_operand(operand).is_some_and(|recipe| {
                self.identities
                    .iter()
                    .filter(|identity| identity.record_index() == operand.record_index())
                    .any(|identity| {
                        let slots = &identity.resolved_edge_slots;
                        identity
                            .resolved_edge_slot
                            .is_some_and(|slot| slot != recipe)
                            || (!slots.is_empty() && !slots.contains(&recipe))
                    })
            })
        });
        let named = self.identities.iter().flat_map(|identity| {
            let sole = identity.resolved_edge_slot.iter();
            sole.chain(&identity.resolved_edge_slots)
        });
        !contradicted && named.chain(self.stated).all(|slot| edges.contains(slot))
    }
}

/// The edges that the members of an open set have together as candidates, when
/// they are as many as the members and each member can take one of its own.
fn covered_edges(
    set: &TreatmentSet<'_>,
    state_id: i64,
    operands: &Operands<'_, DesignEdgeOperand>,
    identities: &[DesignEdgeIdentityOperand],
) -> Option<Vec<i64>> {
    let open = OpenSet::read(set, state_id, operands, identities, |_| false)?;
    let edges = first_side_shared_edges(&open.members)?;
    open.agrees_with(&edges).then_some(edges)
}

/// The edges of an open set in which a member keeps several candidates: of each
/// such member the candidates that the new faces replace, of each other member
/// its edge.
///
/// Several members state one edge once where each of them names it by the only
/// two faces with its names, see [`is_edge_of_sole_faces`].
/// `None` where the readings of a recipe give a member other treated edges,
/// where a candidate is neither replaced nor crossed, where two members have
/// one edge in another way, and where no member has several candidates.
fn treated_edges(
    set: &TreatmentSet<'_>,
    state_id: i64,
    operands: &Operands<'_, DesignEdgeOperand>,
    identities: &[DesignEdgeIdentityOperand],
    replaced: &ReplacedEdges,
) -> Option<Vec<i64>> {
    let open = OpenSet::read(set, state_id, operands, identities, |_| false)?;
    let mut edges = Vec::new();
    let mut repeatable = BTreeSet::new();
    let mut several = false;
    for operand in &open.members {
        if let Some(edge) = resolved_edge_operand(operand) {
            let sole = is_edge_of_sole_faces(operand, edge);
            if !(sole && repeatable.contains(&edge)) {
                edges.push(edge);
            }
            if sole {
                repeatable.insert(edge);
            }
            continue;
        }
        let readings = member_edge_readings(operand);
        several |= readings.iter().any(|candidates| candidates.len() > 1);
        let mut treated = readings
            .iter()
            .map(|candidates| replaced.treated(candidates, set.size));
        let first = treated.next()??;
        if treated.any(|other| other.as_ref() != Some(&first)) {
            return None;
        }
        edges.extend(first);
    }
    let distinct = edges.iter().collect::<BTreeSet<_>>();
    (several && distinct.len() == edges.len() && open.agrees_with(&edges)).then_some(edges)
}

#[cfg(test)]
mod tests;
