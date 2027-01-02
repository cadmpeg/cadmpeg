// SPDX-License-Identifier: Apache-2.0
//! Infer an Extrude's face profile from its own transition when face recipes
//! leave members unresolved.
//!
//! A blind Extrude from planar faces inserts, at its length from their plane,
//! planar end caps that repeat the swept region: the floor of a cut or the
//! top of a join. The preceding faces on that plane whose interiors lie
//! inside the caps are the profile when they are as many as the group's
//! members, include every resolved face, cover the caps' area, and have an
//! outline on the caps' boundary through every cap vertex, and when no other
//! plane, side or face that could be the profile contradicts that set. When
//! the faces inside the caps fail these conditions, the ones whose outward
//! normal is the profile normal of the stored travel take their place. A
//! face could be the profile when it is resolved, when the transition
//! deletes or updates it, or when the Extrude makes a new body. When no cap
//! selects such a face, the faces on the plane of the resolved members that the
//! transition deletes are the profile when they are as many as the group's
//! members and include the resolved faces. When both rules give a set and the
//! transition deletes no other face, the two sets agree or the profile stays
//! native. A face with several
//! surface bindings, no surface binding or several plane rows, and an
//! inserted face on a surface without geometry rows, keep the profile native.
//! A preceding face on a surface without geometry rows counts on every plane
//! that holds all its vertices, as a face that cannot be read.
//!
//! Resolved members keep their faces at their member positions. The other
//! faces fill the remaining positions in face-slot order.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::design::edge_resolve::group_edges::unstated_slots;
use crate::design::scope_histories::ScopeHistories;
use std::collections::HashSet;

use crate::design::scope_members::{Operands, ScopeGroups};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::{Point2, Vector3};
use cadmpeg_ir::numeric::planar::segment::point_chord_distance;
use cadmpeg_ir::numeric::planar::{encloses, points_bounds};
use cadmpeg_ir::report::loss::LossNote;

use super::cap_regions::{
    face_cap, face_outlines_cover_caps, oriented_loops, parallel_vectors, Cap,
    HistoricalTopologyIndex, PlaneFrame, AREA_AGREEMENT, CAP_EDGES,
};
use crate::design::extrude_travel::{TravelSides, TravelStart};
use crate::design::extrusions::Extrusion;
use crate::design::face_resolve::{
    extrude_profile_group_operand_indices, extrude_profile_group_roots,
};
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::history_records::fast_map::FastSet;
use cadmpeg_f3d_native::history_records::keyed_rows::Several;
use cadmpeg_f3d_native::history_records::{AsmHistoricalPlane, AsmHistoricalTopology, AsmHistory};
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::extrude::{
    DesignExtrudeOperation, DesignExtrudePrologue,
};
use cadmpeg_f3d_native::records::topology::{
    extrude_selection::DesignExtrudeOperandRole, face::DesignFaceOperand,
};

const FACE_SAMPLE_GRID: u32 = 24;
const FACE_CLEARANCE: f64 = 10.0;

const STATED_SIDE_JOIN_CUT_OFFSETS: std::ops::RangeInclusive<u64> = 26..=28;

const STATED_SIDE_NEW_BODY_OFFSET: u64 = 28;

const FAILED_SELECTION: &str = "a selection that can be the profile fails the member count, resolved face, area or outline check";

#[derive(Clone, Copy)]
struct SearchLimits {
    pool_faces: usize,
    outline_points: usize,
    face_edges: usize,
    cap_faces: usize,
}

const SEARCH_LIMITS: SearchLimits = SearchLimits {
    pool_faces: 256,
    outline_points: 4096,
    face_edges: CAP_EDGES,
    cap_faces: 256,
};

pub(crate) struct FaceProfileSetResolution<'a> {
    pub(crate) groups: &'a ScopeGroups<'a>,
    pub(crate) operands: &'a Operands<'a, DesignFaceOperand>,
    pub(crate) histories: &'a [AsmHistory],
    pub(crate) scope_histories: &'a ScopeHistories,
    pub(crate) linear_tolerance: f64,
    pub(crate) ctx: &'a DecodeContext<'a>,
}

struct CapSearch<'a, S: std::hash::BuildHasher = cadmpeg_ir::identity_hash::FastBuildHasher> {
    preceding: &'a AsmHistoricalTopology,
    topology: &'a AsmHistoricalTopology,
    inserted: &'a [i64],
    length: f64,
    members: usize,
    resolved: &'a [i64],
    changed: &'a HashSet<i64, S>,
    new_body: bool,
    reversed: bool,
    tolerance: f64,
    limits: SearchLimits,
}

#[derive(Debug, PartialEq)]
enum CapReading {
    Selected(Vec<i64>, PassedOver),
    Disputed(&'static str),
    Different,
    Absent(PassedOver),
    Capped,
}

#[derive(Debug, Default, PartialEq)]
struct PassedOver {
    outside: Vec<i64>,
    clear: Vec<i64>,
    turned: Vec<i64>,
    skipped: usize,
}

#[derive(Debug, PartialEq)]
struct DeletedFaces {
    faces: Vec<i64>,
    beside: Vec<i64>,
    updated: Vec<i64>,
    kept: Vec<i64>,
}

#[derive(Clone, Copy)]
enum SetRule {
    EndCaps,
    DeletedFaces,
}

impl PassedOver {
    fn describe(&self) -> String {
        format!(
            "The end-cap search passes over faces {:?} outside the caps, unreadable faces {:?} clear of the caps, faces {:?} inside the caps that look against the profile normal, and {} planes or sides whose faces no member resolves and the transition neither deletes nor updates.",
            self.outside, self.clear, self.turned, self.skipped,
        )
    }
}

impl SetRule {
    fn name(self) -> &'static str {
        match self {
            Self::EndCaps => "end caps",
            Self::DeletedFaces => "deleted faces",
        }
    }
}

/// What a loss says of a profile group of an Extrude that keeps no faces.
pub(crate) fn stays_native_text(group: &str, reason: &str) -> String {
    format!("Extrude profile group {group} stays native: {reason}.")
}

pub(crate) fn disputed(group: &str, reason: &str) -> LossNote {
    F3dLossCode::FeatureExtrudeProfileFaceSetDisputed
        .note(stays_native_text(group, reason))
        .about(group)
        .with_fields([reason])
}

pub(crate) fn bind_extrude_face_profile_sets(
    extrusions: &mut [Extrusion<'_>],
    resolution: &FaceProfileSetResolution<'_>,
    contradicted: &mut HashSet<String>,
) -> Result<Vec<LossNote>, CodecError> {
    let FaceProfileSetResolution {
        groups,
        operands,
        histories,
        scope_histories,
        linear_tolerance,
        ctx,
    } = *resolution;
    let eligible: Vec<usize> = extrusions
        .iter()
        .enumerate()
        .filter(|(_, extrusion)| {
            matches!(
                extrusion.profile,
                crate::design::profiles::ProfileRef::Planar(
                    crate::design::profiles::PlanarProfileRef::Native(_)
                )
            )
        })
        .map(|(idx, _)| idx)
        .collect();
    let bound = ctx.try_map_ordered_with(
        Schedule::at_once(cadmpeg_core::parallelism()),
        &eligible,
        |ctx, &idx| {
            let mut extrusion = extrusions[idx].clone();
            let resolution = FaceProfileSetResolution {
                groups,
                operands,
                histories,
                scope_histories,
                linear_tolerance,
                ctx,
            };
            let mut contradicted = HashSet::new();
            let notes = bind_one(
                &mut extrusion,
                &resolution,
                SEARCH_LIMITS,
                &mut contradicted,
            )?;
            Ok::<_, CodecError>((extrusion, notes, contradicted))
        },
    )?;
    let mut losses = Vec::new();
    for (idx, (extrusion, notes, groups)) in eligible.into_iter().zip(bound) {
        extrusions[idx] = extrusion;
        contradicted.extend(groups);
        losses.extend(notes);
    }
    Ok(losses)
}

fn bind_one(
    extrusion: &mut Extrusion<'_>,
    resolution: &FaceProfileSetResolution<'_>,
    limits: SearchLimits,
    contradicted: &mut HashSet<String>,
) -> Result<Vec<LossNote>, CodecError> {
    use crate::design::profiles::{PlanarProfileRef, ProfileRef};

    let Extrusion {
        scope,
        profile,
        inferred,
        travel,
        ..
    } = extrusion;
    let scope = *scope;
    let (TravelStart::ProfilePlane, Some(reversed), TravelSides::One(end)) =
        (&travel.start, travel.reversed, &travel.sides)
    else {
        return Ok(Vec::new());
    };
    let Some(length) = end.blind() else {
        return Ok(Vec::new());
    };
    let ProfileRef::Planar(PlanarProfileRef::Native(native)) = profile else {
        return Ok(Vec::new());
    };
    let ctx = resolution.ctx;
    let Some(roots) = extrude_profile_group_roots(ctx, scope, resolution.groups)? else {
        return Ok(Vec::new());
    };
    let [root] = roots.as_slice() else {
        return Ok(Vec::new());
    };
    if root.id != *native
        || native_stream(&root.id) != native_stream(&scope.id)
        || root.extrude_role() != Some(DesignExtrudeOperandRole::Profile)
    {
        return Ok(Vec::new());
    }
    let Some(indices) =
        extrude_profile_group_operand_indices(ctx, root, resolution.groups, resolution.operands)?
    else {
        return Ok(Vec::new());
    };
    let mut members = Vec::new();
    for index in indices {
        let Some(operand) = resolution.operands.get(index) else {
            return Ok(Vec::new());
        };
        match (
            operand.resolved_face_slots.as_slice(),
            &operand.resolved_active_face,
        ) {
            ([], None) => members.push(None),
            ([slot], None) => members.push(Some(*slot)),
            _ => return Ok(Vec::new()),
        }
    }
    if members.iter().all(Option::is_some) {
        return Ok(Vec::new());
    }
    let resolved: Vec<i64> = members.iter().flatten().copied().collect();
    if (1..resolved.len()).any(|k| resolved[..k].contains(&resolved[k])) {
        return Ok(Vec::new());
    }
    let (Some(state_id), Some(previous_state_id)) =
        (scope.history_state_id(), scope.previous_history_state_id())
    else {
        return Ok(Vec::new());
    };
    let histories = cadmpeg_f3d_native::history_records::states::histories_of_scope(
        resolution.scope_histories.of(&scope.id),
        resolution.histories,
    );
    let Some((history, state, previous_state)) =
        cadmpeg_f3d_native::history_records::states::unique_history_state_pair(
            histories,
            state_id,
            previous_state_id,
        )
    else {
        return Ok(Vec::new());
    };
    let Some(transition) = state
        .transition
        .as_ref()
        .filter(|transition| transition.previous_state_id == Some(previous_state_id))
    else {
        return Ok(Vec::new());
    };
    let (Some(topology), Some(preceding)) =
        (history.topology(state), history.topology(previous_state))
    else {
        return Ok(Vec::new());
    };
    let tolerance = resolution.linear_tolerance;
    let changes = &transition.topology.faces;
    let changed: FastSet<i64> = changes
        .deleted
        .iter()
        .chain(&changes.updated)
        .copied()
        .collect();
    let group = root.id.clone();
    let deleted = deleted_profile_faces(
        &preceding,
        (&changes.deleted, &changes.updated),
        members.len(),
        &resolved,
        tolerance,
    );
    let mut turned = Vec::new();
    let (rule, faces, inference) = match cap_profile_faces(&CapSearch {
        preceding: &preceding,
        topology: &topology,
        inserted: &changes.inserted,
        length,
        members: members.len(),
        resolved: &resolved,
        changed: &changed,
        new_body: travel.operation == DesignExtrudeOperation::NewBody,
        reversed,
        tolerance,
        limits,
    }) {
        CapReading::Selected(faces, passed) => {
            if let Some(other) =
                deleted.filter(|other| other.beside.is_empty() && other.faces != faces)
            {
                contradicted.insert(group.clone());
                return Ok(vec![disputed(
                    &group,
                    &format!(
                        "the faces {:?} that its transition deletes differ from the faces {faces:?} that its end caps cover",
                        other.faces
                    ),
                )]);
            }
            let note = F3dLossCode::FeatureExtrudeProfileCapFacesInferred.note(format!(
                "Extrude profile group {group} takes faces {faces:?}: the transition's end caps at the blind length cover these preceding faces. {}",
                passed.describe(),
            )).about(&group);
            turned = passed.turned;
            (SetRule::EndCaps, faces, note)
        }
        CapReading::Absent(passed) => {
            let Some(deleted) = deleted else {
                return Ok(Vec::new());
            };
            let note = F3dLossCode::FeatureExtrudeProfileDeletedFacesInferred.note(format!(
                "Extrude profile group {group} takes faces {:?}: no end cap selects a face set that a member resolves or the transition deletes or updates, and the transition deletes these faces, one per member, on the plane of the resolved faces {resolved:?}. It passes over the deleted faces {:?} on other surfaces, and over the coplanar faces {:?} that the transition updates and {:?} that it keeps. {}",
                deleted.faces, deleted.beside, deleted.updated, deleted.kept, passed.describe(),
            )).about(&group);
            (SetRule::DeletedFaces, deleted.faces, note)
        }
        CapReading::Disputed(reason) => return Ok(vec![disputed(&group, reason)]),
        CapReading::Different => {
            contradicted.insert(group.clone());
            return Ok(vec![disputed(
                &group,
                "two selections that can be the profile differ",
            )]);
        }
        CapReading::Capped => {
            let reason = format!(
                "its end-cap search passed a local cap of {} faces or {} caps on one plane, {} outline points, or {} edges on one face",
                limits.pool_faces, limits.cap_faces, limits.outline_points, limits.face_edges,
            );
            return Ok(vec![F3dLossCode::FeatureExtrudeProfileFaceSearchCapped
                .note(stays_native_text(&group, &reason))
                .about(&group)]);
        }
    };
    let Some(ordered) = member_order(&members, &faces) else {
        contradicted.insert(group.clone());
        return Ok(vec![disputed(
            &group,
            &format!("its inferred faces {faces:?} do not fill its members"),
        )]);
    };
    let Ok(selected) =
        PlanarProfileRef::historical_faces(previous_state_id, ordered, vec![root.id.clone()])
    else {
        return Ok(vec![disputed(
            &group,
            "its inferred faces form no historical face selection",
        )]);
    };
    let unresolved = members.iter().filter(|member| member.is_none()).count();
    *profile = ProfileRef::Planar(selected);
    *inferred = true;
    let mut losses = vec![inference];
    if !turned.is_empty() && !side_is_stated(scope.extrude_prologue(), scope.byte_offset()) {
        losses.push(F3dLossCode::FeatureExtrudeProfileFaceSideAssumed.note(format!(
            "Extrude profile group {group} passes over faces {turned:?} at the place of its profile: it assumes that the outward normal of the profile face is the profile normal, which this form of the Extrude leaves open (DR-262)."
        )).about(&group));
    }
    if unresolved > 1 {
        losses.push(F3dLossCode::FeatureExtrudeProfileFaceOrderAssumed.note(format!(
            "Extrude profile group {group}: the transition's {} give its {} faces; its {unresolved} unresolved members take the faces left after the resolved members in face-slot order.",
            rule.name(),
            members.len(),
        )).about(&group));
    }
    Ok(losses)
}

pub(crate) fn side_is_stated(prologue: Option<DesignExtrudePrologue>, scope: u64) -> bool {
    prologue.is_some_and(|prologue| {
        !prologue.direction_reversed()
            && prologue.solid_operation()
            && prologue
                .operation_offset()
                .checked_sub(scope)
                .is_some_and(|offset| match prologue.operation() {
                    DesignExtrudeOperation::Join | DesignExtrudeOperation::Cut => {
                        STATED_SIDE_JOIN_CUT_OFFSETS.contains(&offset)
                    }
                    DesignExtrudeOperation::NewBody => offset == STATED_SIDE_NEW_BODY_OFFSET,
                    DesignExtrudeOperation::Intersect => false,
                })
    })
}

fn member_order(members: &[Option<i64>], faces: &[i64]) -> Option<Vec<i64>> {
    let open = members.iter().filter(|member| member.is_none()).count();
    let mut rest = unstated_slots(members, faces, open)?;
    rest.sort_unstable();
    let mut rest = rest.into_iter();
    members
        .iter()
        .map(|member| member.or_else(|| rest.next()))
        .collect()
}

enum Carrier<'a> {
    Plane(&'a AsmHistoricalPlane),
    Curved,
    Unknown,
    Unreadable,
}

pub(super) struct FacePlanes<'a> {
    index: HistoricalTopologyIndex<'a>,
    curved: FastSet<i64>,
}

impl<'a> FacePlanes<'a> {
    pub(super) fn of(topology: &'a AsmHistoricalTopology) -> Self {
        Self {
            index: HistoricalTopologyIndex::new(topology),
            curved: topology
                .surface_cylinders
                .iter()
                .map(|row| row.surface)
                .chain(topology.surface_axes.iter().map(|row| row.surface))
                .chain(topology.surface_radii.iter().map(|row| row.surface))
                .collect(),
        }
    }

    fn carrier(&self, face: i64) -> Carrier<'a> {
        let Ok(Some(surface)) = self.index.face_surface(face) else {
            return Carrier::Unreadable;
        };
        match self.index.surface_plane(surface) {
            Ok(Some(plane)) => Carrier::Plane(plane),
            Err(Several) => Carrier::Unreadable,
            Ok(None) if self.curved.contains(&surface) => Carrier::Curved,
            Ok(None) => Carrier::Unknown,
        }
    }

    pub(super) fn is_curved(&self, face: i64) -> bool {
        matches!(self.carrier(face), Carrier::Curved)
    }

    fn get(&self, face: i64) -> Option<&'a AsmHistoricalPlane> {
        match self.carrier(face) {
            Carrier::Plane(plane) => Some(plane),
            Carrier::Curved | Carrier::Unknown | Carrier::Unreadable => None,
        }
    }

    fn at_height(&self, face: i64, frame: &PlaneFrame, height: f64, tolerance: f64) -> bool {
        match self.carrier(face) {
            Carrier::Plane(plane) => {
                parallel(plane.normal, frame)
                    && (frame.height(plane.origin) - height).abs() <= tolerance
            }
            Carrier::Unknown => oriented_loops(&self.index, face).is_none_or(|loops| {
                loops
                    .iter()
                    .flatten()
                    .all(|(_, from, _)| (frame.height(*from) - height).abs() <= tolerance)
            }),
            Carrier::Curved | Carrier::Unreadable => false,
        }
    }
}

fn parallel(normal: Vector3, frame: &PlaneFrame) -> bool {
    parallel_vectors(normal, frame.normal())
}

fn cap_profile_faces<S: std::hash::BuildHasher>(search: &CapSearch<'_, S>) -> CapReading {
    let &CapSearch {
        preceding,
        topology,
        inserted,
        length,
        members,
        resolved,
        changed,
        new_body,
        reversed,
        tolerance,
        limits,
    } = search;
    let could_be_profile = |faces: &[i64]| {
        new_body
            || faces
                .iter()
                .any(|face| resolved.contains(face) || changed.contains(face))
    };
    let oversized = |planes: &FacePlanes<'_>, face: i64| {
        edge_count(&planes.index, face).is_some_and(|edges| edges > limits.face_edges)
    };
    let preceding_planes = FacePlanes::of(preceding);
    let current_planes = FacePlanes::of(topology);
    if inserted.iter().any(|face| {
        matches!(
            current_planes.carrier(*face),
            Carrier::Unknown | Carrier::Unreadable
        )
    }) || preceding
        .faces
        .iter()
        .any(|face| matches!(preceding_planes.carrier(*face), Carrier::Unreadable))
    {
        return CapReading::Disputed(
            "a face has several surface bindings, no surface binding or several plane rows, or an inserted face has a surface without geometry rows",
        );
    }
    let planar: Vec<(i64, &AsmHistoricalPlane)> = inserted
        .iter()
        .filter_map(|face| current_planes.get(*face).map(|plane| (*face, plane)))
        .collect();
    let mut grouped = vec![false; planar.len()];
    let mut selections: Vec<Vec<i64>> = Vec::new();
    let mut passed = PassedOver::default();
    for (first, (_, first_plane)) in planar.iter().enumerate() {
        if grouped[first] {
            continue;
        }
        let Some(frame) = PlaneFrame::of_plane(first_plane.origin, first_plane.normal) else {
            return CapReading::Disputed("an inserted planar face has no unit normal");
        };
        let mut cap_faces = Vec::new();
        for (index, (face, plane)) in planar.iter().enumerate() {
            if !grouped[index]
                && parallel(plane.normal, &frame)
                && frame.height(plane.origin).abs() <= tolerance
            {
                grouped[index] = true;
                cap_faces.push(*face);
            }
        }
        for height in [length, -length] {
            let pool: Vec<i64> = preceding
                .faces
                .iter()
                .copied()
                .filter(|face| preceding_planes.at_height(*face, &frame, height, tolerance))
                .collect();
            if pool.is_empty() {
                continue;
            }
            if !could_be_profile(&pool) {
                let Some(skipped) = passed.skipped.checked_add(1_usize) else {
                    return CapReading::Capped;
                };
                passed.skipped = skipped;
                continue;
            }
            if pool.len() > limits.pool_faces
                || cap_faces.len() > limits.cap_faces
                || cap_faces
                    .iter()
                    .any(|face| oversized(&current_planes, *face))
            {
                return CapReading::Capped;
            }
            let Some(caps) = cap_faces
                .iter()
                .map(|face| face_cap(&frame, &current_planes.index, *face, tolerance))
                .collect::<Option<Vec<Cap>>>()
            else {
                return CapReading::Disputed(
                    "a cap over faces that can be the profile cannot be read",
                );
            };
            let mut selected = Vec::new();
            let mut outlines = Vec::new();
            let mut unread_in_cap = false;
            let mut unread_oversized = false;
            for face in pool {
                if oversized(&preceding_planes, face) {
                    if could_be_profile(&[face]) {
                        return CapReading::Capped;
                    }
                    unread_oversized = true;
                    continue;
                }
                let outline = preceding_planes
                    .get(face)
                    .and_then(|_| face_cap(&frame, &preceding_planes.index, face, tolerance));
                match outline
                    .as_ref()
                    .and_then(|outline| outline.deepest_point(tolerance))
                    .filter(|(_, room)| *room > FACE_CLEARANCE * tolerance)
                {
                    Some((point, _)) => {
                        if caps.iter().any(|cap| cap.contains(point)) {
                            selected.push(face);
                            outlines.extend(outline);
                        } else {
                            passed.outside.push(face);
                        }
                    }
                    None => {
                        let rings = match outline {
                            Some(outline) => Some(outline.loops),
                            None => face_vertex_rings(&frame, &preceding_planes.index, face),
                        };
                        if rings.is_none_or(|rings| reaches_a_cap(&rings, &caps, tolerance)) {
                            if could_be_profile(&[face]) {
                                return CapReading::Disputed(
                                    "a face that can be the profile cannot be read and reaches into a cap",
                                );
                            }
                            unread_in_cap = true;
                        } else {
                            passed.clear.push(face);
                        }
                    }
                }
            }
            if selected.is_empty() {
                continue;
            }
            if !could_be_profile(&selected) {
                let Some(skipped) = passed.skipped.checked_add(1_usize) else {
                    return CapReading::Capped;
                };
                passed.skipped = skipped;
                continue;
            }
            if unread_oversized {
                return CapReading::Capped;
            }
            if unread_in_cap {
                return CapReading::Disputed(
                    "a face that cannot be read reaches into the caps of a selection that can be the profile",
                );
            }
            let points: usize = outlines
                .iter()
                .flat_map(|outline| outline.loops.iter())
                .map(Vec::len)
                .sum();
            if points > limits.outline_points {
                return CapReading::Capped;
            }
            let cap_area: f64 = caps.iter().map(|cap| cap.area).sum();
            let around: f64 = caps.iter().map(Cap::perimeter).sum();
            let area_slack = AREA_AGREEMENT * cap_area + tolerance * around;
            let repeats_caps = |faces: &[i64], outlines: &[Cap]| {
                let area: f64 = outlines.iter().map(|outline| outline.area).sum();
                faces.len() == members
                    && resolved.iter().all(|face| faces.contains(face))
                    && (area - cap_area).abs() <= area_slack
                    && face_outlines_cover_caps(&caps, outlines, tolerance)
            };
            if !repeats_caps(&selected, &outlines) {
                let along = if reversed { height } else { -height };
                let Some(facing) = selected
                    .iter()
                    .map(|face| {
                        preceding
                            .outward_normal(*face)
                            .map(|outward| outward.dot(frame.normal()) * along > 0.0)
                    })
                    .collect::<Option<Vec<bool>>>()
                else {
                    return CapReading::Disputed(FAILED_SELECTION);
                };
                let mut kept = Vec::new();
                let mut kept_outlines = Vec::new();
                for ((face, outline), facing) in selected.into_iter().zip(outlines).zip(facing) {
                    if facing {
                        kept.push(face);
                        kept_outlines.push(outline);
                    } else {
                        passed.turned.push(face);
                    }
                }
                if !could_be_profile(&kept) || !repeats_caps(&kept, &kept_outlines) {
                    return CapReading::Disputed(FAILED_SELECTION);
                }
                selected = kept;
            }
            selected.sort_unstable();
            if !selections.contains(&selected) {
                selections.push(selected);
            }
        }
    }
    passed.outside.sort_unstable();
    passed.outside.dedup();
    passed.clear.sort_unstable();
    passed.clear.dedup();
    passed.turned.sort_unstable();
    passed.turned.dedup();
    let mut selections = selections.into_iter();
    match (selections.next(), selections.next()) {
        (Some(faces), None) => CapReading::Selected(faces, passed),
        (None, _) => CapReading::Absent(passed),
        (Some(_), Some(_)) => CapReading::Different,
    }
}

fn deleted_profile_faces(
    preceding: &AsmHistoricalTopology,
    (deleted, updated): (&[i64], &[i64]),
    members: usize,
    resolved: &[i64],
    tolerance: f64,
) -> Option<DeletedFaces> {
    let mut faces = deleted.to_vec();
    faces.sort_unstable();
    faces.dedup();
    if faces.len() != deleted.len() || !faces.iter().all(|face| preceding.faces.contains(face)) {
        return None;
    }
    let planes = FacePlanes::of(preceding);
    let plane = planes.get(*resolved.first()?)?;
    let frame = PlaneFrame::of_plane(plane.origin, plane.normal)?;
    if !faces
        .iter()
        .all(|face| planes.get(*face).is_some() || planes.is_curved(*face))
    {
        return None;
    }
    let (faces, beside): (Vec<i64>, Vec<i64>) = faces
        .into_iter()
        .partition(|face| planes.at_height(*face, &frame, 0.0, tolerance));
    if faces.len() != members || !resolved.iter().all(|face| faces.contains(face)) {
        return None;
    }
    let (mut changed, mut kept): (Vec<i64>, Vec<i64>) = preceding
        .faces
        .iter()
        .copied()
        .filter(|face| !faces.contains(face) && planes.at_height(*face, &frame, 0.0, tolerance))
        .partition(|face| updated.contains(face));
    changed.sort_unstable();
    kept.sort_unstable();
    Some(DeletedFaces {
        faces,
        beside,
        updated: changed,
        kept,
    })
}

fn face_vertex_rings(
    frame: &PlaneFrame,
    index: &HistoricalTopologyIndex<'_>,
    face: i64,
) -> Option<Vec<Vec<Point2>>> {
    Some(
        oriented_loops(index, face)?
            .into_iter()
            .map(|steps| {
                steps
                    .into_iter()
                    .map(|(_, from, _)| frame.project(from))
                    .collect()
            })
            .collect(),
    )
}

fn edge_count(index: &HistoricalTopologyIndex<'_>, face: i64) -> Option<usize> {
    index
        .face_loops(face)
        .ok()??
        .iter()
        .try_fold(0usize, |edges, loop_| {
            edges.checked_add(index.loop_coedges(*loop_).ok()??.len())
        })
}

fn reaches_a_cap(rings: &[Vec<Point2>], caps: &[Cap], tolerance: f64) -> bool {
    if rings
        .iter()
        .flatten()
        .any(|point| !point.u.is_finite() || !point.v.is_finite())
    {
        return true;
    }
    let inside_a_cap = |point: Point2| {
        caps.iter()
            .any(|cap| cap.contains(point) && cap.boundary_distance(point) > tolerance)
    };
    let ring_area = |ring: &[Point2]| {
        cadmpeg_ir::numeric::planar::polygon_area_twice(ring).map_or(0.0, |area| area.get().abs())
    };
    let Some(largest) = rings
        .iter()
        .filter(|ring| ring.len() >= 3)
        .max_by(|a, b| ring_area(a).total_cmp(&ring_area(b)))
    else {
        return true;
    };
    let (u, v, count) = largest
        .iter()
        .fold((0.0, 0.0, 0.0), |(u, v, count), point| {
            (u + point.u, v + point.v, count + 1.0)
        });
    let mean = Point2::new(u / count, v / count);
    let inside_the_face = |point: Point2| {
        let parity = (rings
            .iter()
            .filter(|ring| encloses(ring.iter().copied(), point))
            .count()
            & 1_usize)
            == 1_usize;
        let clearance = rings
            .iter()
            .flat_map(|ring| {
                ring.iter()
                    .copied()
                    .zip(ring.iter().copied().cycle().skip(1))
            })
            .map(|segment| point_chord_distance(point, segment))
            .fold(f64::INFINITY, f64::min);
        parity && clearance > tolerance
    };
    let Some([low, high]) = points_bounds(rings.iter().flatten().copied()) else {
        return false;
    };
    let grid = (1..FACE_SAMPLE_GRID).flat_map(|i| {
        (1..FACE_SAMPLE_GRID).map(move |j| {
            Point2::new(
                low.u + (high.u - low.u) * f64::from(i) / f64::from(FACE_SAMPLE_GRID),
                low.v + (high.v - low.v) * f64::from(j) / f64::from(FACE_SAMPLE_GRID),
            )
        })
    });
    std::iter::once(mean)
        .chain(grid)
        .any(|point| inside_the_face(point) && inside_a_cap(point))
        || rings.iter().flatten().any(|point| inside_a_cap(*point))
        || caps
            .iter()
            .flat_map(|cap| cap.corners.iter())
            .any(|corner| inside_the_face(*corner))
}

#[cfg(test)]
mod tests;
