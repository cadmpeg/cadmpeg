// SPDX-License-Identifier: Apache-2.0

use crate::design::scope_members::{Operands, ScopeGroups};
use crate::test_support::history::referencing_history_scope;
use cadmpeg_core::serde_erase::json;
use std::collections::HashSet;

use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;

use crate::design::extrude_travel::{ExtrudeTravel, TravelEnd, TravelSides};
use crate::loss::F3dLossCode;
use crate::test_support::extrusion::{distance, extrusion, shifted_prologue, travel};
use cadmpeg_f3d_native::history_records::{
    AsmDeltaState, AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalCurveAxis,
    AsmHistoricalEdge, AsmHistoricalFaceSense, AsmHistoricalOptionalCarrierBinding,
    AsmHistoricalPlane, AsmHistoricalPoint, AsmHistoricalRelation, AsmHistoricalTopology,
    AsmHistory,
};
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::scope::{
    DesignExtrudeScope, DesignFeatureKind, DesignParameterScope, DesignScopePayload,
};
use cadmpeg_f3d_native::records::topology::{
    construction::DesignConstructionOperandGroup, face::DesignFaceOperand,
};

use super::{
    bind_extrude_face_profile_sets, bind_one, cap_profile_faces, deleted_profile_faces, CapReading,
    CapSearch, FaceProfileSetResolution, PassedOver, SearchLimits,
};

const TOLERANCE: f64 = 1e-6;
const LIMITS: SearchLimits = SearchLimits {
    pool_faces: 256,
    outline_points: 4096,
    face_edges: 4096,
    cap_faces: 256,
};

#[derive(Debug, PartialEq)]
enum Reading {
    Selected(Vec<i64>),
    Disputed,
    Absent,
    Capped,
}

fn read<S: std::hash::BuildHasher>(search: &CapSearch<'_, S>) -> Reading {
    match cap_profile_faces(search) {
        CapReading::Selected(faces, _) => Reading::Selected(faces),
        CapReading::Disputed(_) | CapReading::Different => Reading::Disputed,
        CapReading::Absent(_) => Reading::Absent,
        CapReading::Capped => Reading::Capped,
    }
}

fn deleted(
    preceding: &AsmHistoricalTopology,
    faces: &[i64],
    members: usize,
    resolved: &[i64],
) -> Option<Vec<i64>> {
    deleted_profile_faces(preceding, (faces, &[]), members, resolved, TOLERANCE)
        .map(|deleted| deleted.faces)
}

fn caps(
    preceding: &AsmHistoricalTopology,
    topology: &AsmHistoricalTopology,
    inserted: &[i64],
    length: f64,
    members: usize,
    resolved: &[i64],
) -> Reading {
    caps_within(
        preceding, topology, inserted, length, members, resolved, LIMITS,
    )
}

fn caps_within(
    preceding: &AsmHistoricalTopology,
    topology: &AsmHistoricalTopology,
    inserted: &[i64],
    length: f64,
    members: usize,
    resolved: &[i64],
    limits: SearchLimits,
) -> Reading {
    let changed: HashSet<i64> = preceding.faces.iter().copied().collect();
    read(&CapSearch {
        preceding,
        topology,
        inserted,
        length,
        members,
        resolved,
        changed: &changed,
        new_body: false,
        reversed: true,
        tolerance: TOLERANCE,
        limits,
    })
}

fn caps_given(
    preceding: &AsmHistoricalTopology,
    topology: &AsmHistoricalTopology,
    (inserted, length, members): (&[i64], f64, usize),
    changed: &HashSet<i64>,
    new_body: bool,
    limits: SearchLimits,
) -> Reading {
    read(&CapSearch {
        preceding,
        topology,
        inserted,
        length,
        members,
        resolved: &[],
        changed,
        new_body,
        reversed: true,
        tolerance: TOLERANCE,
        limits,
    })
}

struct Faces {
    topology: AsmHistoricalTopology,
    next: i64,
}

impl Faces {
    fn new() -> Self {
        Self {
            topology: AsmHistoricalTopology::default(),
            next: 1000,
        }
    }

    fn id(&mut self) -> i64 {
        self.next += 1;
        self.next
    }

    fn rectangle(self, face: i64, (u0, v0): (f64, f64), (u1, v1): (f64, f64), z: f64) -> Self {
        self.polygon(face, &[(u0, v0), (u1, v0), (u1, v1), (u0, v1)], z)
    }

    fn polygon(self, face: i64, corners: &[(f64, f64)], z: f64) -> Self {
        self.face_with_loops(face, &[corners], z)
    }

    fn face_with_loops(mut self, face: i64, loops: &[&[(f64, f64)]], z: f64) -> Self {
        let loop_ids: Vec<i64> = loops.iter().map(|_| self.id()).collect();
        let surface = self.id();
        for (corners, loop_) in loops.iter().zip(loop_ids.iter().copied()) {
            self.add_loop(corners, loop_, z);
        }
        self.topology.face_loops.push(AsmHistoricalRelation {
            owner_ref: face,
            member_refs: loop_ids,
        });
        self.topology
            .face_surfaces
            .push(AsmHistoricalCarrierBinding {
                entity: face,
                carrier: surface,
            });
        self.topology.surface_planes.push(AsmHistoricalPlane {
            surface,
            origin: Point3::new(0.0, 0.0, z),
            normal: Vector3::new(0.0, 0.0, 1.0),
        });
        self.topology.faces.push(face);
        self
    }

    fn add_loop(&mut self, corners: &[(f64, f64)], loop_: i64, z: f64) {
        let corners: Vec<Point3> = corners
            .iter()
            .map(|(u, v)| Point3::new(*u, *v, z))
            .collect();
        let count = corners.len();
        let mut vertices = Vec::new();
        for corner in corners.iter().copied() {
            let (vertex, point) = (self.id(), self.id());
            self.topology
                .vertex_points
                .push(AsmHistoricalCarrierBinding {
                    entity: vertex,
                    carrier: point,
                });
            self.topology.point_positions.push(AsmHistoricalPoint {
                point,
                position: corner,
            });
            vertices.push(vertex);
        }
        let mut coedges = Vec::new();
        for k in 0..count {
            let (coedge, edge, curve) = (self.id(), self.id(), self.id());
            self.topology.coedge_topology.push(AsmHistoricalCoedge {
                coedge,
                owner_loop: loop_,
                edge,
                next: 0,
                previous: 0,
                radial_next: 0,
            });
            self.topology.edge_vertices.push(AsmHistoricalEdge {
                edge,
                start_vertex: vertices[k],
                end_vertex: vertices[(k + 1) % count],
            });
            self.topology
                .edge_curves
                .push(AsmHistoricalOptionalCarrierBinding {
                    entity: edge,
                    carrier: Some(curve),
                });
            self.topology.curve_axes.push(AsmHistoricalCurveAxis {
                curve,
                origin: corners[k],
                direction: corners[(k + 1) % count].vector_from(corners[k]),
            });
            coedges.push(coedge);
        }
        self.topology.loop_coedges.push(AsmHistoricalRelation {
            owner_ref: loop_,
            member_refs: coedges,
        });
    }
}

fn preceding() -> AsmHistoricalTopology {
    Faces::new()
        .rectangle(1, (0.0, 0.0), (1.0, 1.0), 0.0)
        .rectangle(2, (1.0, 0.0), (2.0, 1.0), 0.0)
        .rectangle(3, (2.0, 0.0), (3.0, 1.0), 0.0)
        .rectangle(4, (0.0, 0.0), (3.0, 1.0), -5.0)
        .topology
}

fn capped(u: f64) -> AsmHistoricalTopology {
    Faces::new()
        .rectangle(10, (0.0, 0.0), (u, 1.0), -2.0)
        .topology
}

#[test]
fn a_cap_proves_the_coplanar_faces_it_repeats() {
    let preceding = preceding();
    let cap = capped(2.0);
    assert_eq!(
        caps(&preceding, &cap, &[10], 2.0, 2, &[]),
        Reading::Selected(vec![1, 2])
    );
    assert_eq!(
        caps(&preceding, &cap, &[10], 2.0, 2, &[2]),
        Reading::Selected(vec![1, 2])
    );
}

#[test]
fn a_cap_proves_nothing_against_another_member_count_or_resolved_face() {
    let preceding = preceding();
    let cap = capped(2.0);
    assert_eq!(
        caps(&preceding, &cap, &[10], 2.0, 3, &[]),
        Reading::Disputed
    );
    assert_eq!(
        caps(&preceding, &cap, &[10], 2.0, 2, &[3]),
        Reading::Disputed
    );
    assert_eq!(
        caps(&preceding, &cap, &[10], 3.0, 2, &[]),
        Reading::Disputed
    );
}

#[test]
fn a_cap_that_two_planes_repeat_proves_only_the_plane_of_a_resolved_or_changed_face() {
    let preceding = Faces::new()
        .rectangle(1, (0.0, 0.0), (1.0, 1.0), 0.0)
        .rectangle(5, (0.0, 0.0), (1.0, 1.0), -4.0)
        .topology;
    let cap = capped(1.0);
    assert_eq!(
        caps(&preceding, &cap, &[10], 2.0, 1, &[]),
        Reading::Disputed
    );
    assert_eq!(
        caps(&preceding, &cap, &[10], 2.0, 1, &[1]),
        Reading::Disputed
    );
    let one = HashSet::from([1]);
    let given = |changed: &HashSet<i64>, new_body| {
        caps_given(&preceding, &cap, (&[10], 2.0, 1), changed, new_body, LIMITS)
    };
    assert_eq!(given(&one, false), Reading::Selected(vec![1]));
    assert_eq!(given(&one, true), Reading::Disputed);
    assert_eq!(given(&HashSet::new(), false), Reading::Absent);
}

#[test]
fn deleted_faces_prove_nothing_off_the_plane_without_a_resolved_face_or_by_count() {
    let preceding = preceding();
    assert_eq!(deleted(&preceding, &[1, 4], 2, &[1]), None);
    assert_eq!(deleted(&preceding, &[1, 2], 2, &[]), None);
    assert_eq!(deleted(&preceding, &[1, 2], 3, &[1]), None);
    assert_eq!(deleted(&preceding, &[1, 2], 2, &[3]), None);
    assert_eq!(deleted(&preceding, &[1, 1], 2, &[1]), None);
    assert_eq!(deleted(&preceding, &[1, 1, 2], 2, &[1]), None);
}

#[test]
fn a_deleted_face_off_the_plane_is_no_face_of_the_profile() {
    let preceding = preceding();
    assert_eq!(deleted(&preceding, &[1, 2, 4], 2, &[1]), Some(vec![1, 2]));
    assert_eq!(deleted(&preceding, &[1, 2, 4], 3, &[1]), None);
    assert_eq!(deleted(&preceding, &[1, 2, 4], 2, &[4]), None);
}

#[test]
fn one_unreadable_cap_voids_the_caps_beside_it() {
    let preceding = preceding();
    let readable = Faces::new().rectangle(10, (0.0, 0.0), (2.0, 1.0), -2.0);
    let last_readable = readable.next;
    let mut cap_faces = readable
        .rectangle(11, (2.0, 0.0), (3.0, 1.0), -2.0)
        .topology;
    assert_eq!(
        caps(&preceding, &cap_faces, &[10, 11], 2.0, 3, &[]),
        Reading::Selected(vec![1, 2, 3])
    );
    cap_faces
        .edge_curves
        .retain(|row| row.entity <= last_readable);
    assert_eq!(
        caps(&preceding, &cap_faces, &[10], 2.0, 2, &[]),
        Reading::Selected(vec![1, 2])
    );
    assert_eq!(
        caps(&preceding, &cap_faces, &[10, 11], 2.0, 2, &[]),
        Reading::Disputed
    );
}

#[test]
fn faces_that_miss_a_cap_corner_prove_nothing() {
    let preceding = Faces::new()
        .rectangle(1, (0.0, 0.0), (1.0, 1.0), 0.0)
        .polygon(
            2,
            &[
                (1.0, 0.0),
                (2.0, 0.0),
                (2.0, 0.999),
                (1.999, 1.0),
                (1.0, 1.0),
            ],
            0.0,
        )
        .topology;
    let cap = capped(2.0);
    assert_eq!(
        caps(&preceding, &cap, &[10], 2.0, 2, &[]),
        Reading::Disputed
    );
}

#[test]
fn a_dent_off_the_cap_boundary_proves_nothing() {
    let preceding = Faces::new()
        .rectangle(1, (0.0, 0.0), (1.0, 1.0), 0.0)
        .polygon(
            2,
            &[
                (1.0, 0.0),
                (2.0, 0.0),
                (2.0, 1.0),
                (1.501, 1.0),
                (1.5005, 0.9995),
                (1.5, 1.0),
                (1.0, 1.0),
            ],
            0.0,
        )
        .topology;
    let cap = capped(2.0);
    assert_eq!(
        caps(&preceding, &cap, &[10], 2.0, 2, &[]),
        Reading::Disputed
    );
}

fn with_unreadable(lo: (f64, f64), hi: (f64, f64)) -> AsmHistoricalTopology {
    let readable = Faces::new().rectangle(1, (0.0, 0.0), (1.0, 1.0), 0.0);
    let last_readable = readable.next;
    let mut topology = readable.rectangle(2, lo, hi, 0.0).topology;
    topology
        .edge_curves
        .retain(|row| row.entity <= last_readable);
    topology
}

#[test]
fn an_unreadable_face_around_a_cap_voids_the_cap_proof() {
    let preceding = with_unreadable((-0.5, -0.5), (1.5, 1.5));
    assert_eq!(
        caps(&preceding, &capped(1.0), &[10], 2.0, 1, &[]),
        Reading::Disputed
    );
}

#[test]
fn an_unreadable_face_in_a_cap_disputes_a_selection_that_can_be_the_profile() {
    let cap = capped(1.0);
    let given = |preceding: &AsmHistoricalTopology, changed: &HashSet<i64>| {
        caps_given(preceding, &cap, (&[10], 2.0, 1), changed, false, LIMITS)
    };
    let inside = with_unreadable((0.5, 0.2), (1.5, 0.8));
    assert_eq!(given(&inside, &HashSet::from([1])), Reading::Disputed);
    assert_eq!(given(&inside, &HashSet::from([1, 2])), Reading::Disputed);
    assert_eq!(given(&inside, &HashSet::new()), Reading::Absent);
    assert_eq!(
        given(
            &with_unreadable((1.5, 0.2), (2.5, 0.8)),
            &HashSet::from([1])
        ),
        Reading::Selected(vec![1])
    );
}

#[test]
fn an_oversized_face_on_the_plane_caps_a_selection_that_can_be_the_profile() {
    let preceding = Faces::new()
        .rectangle(1, (0.0, 0.0), (1.0, 1.0), 0.0)
        .rectangle(2, (1.0, 0.0), (2.0, 1.0), 0.0)
        .polygon(
            3,
            &[(2.0, 0.0), (3.0, 0.0), (3.0, 1.0), (2.5, 1.0), (2.0, 1.0)],
            0.0,
        )
        .topology;
    let cap = capped(2.0);
    let limits = SearchLimits {
        face_edges: 4,
        ..LIMITS
    };
    let given = |changed: &HashSet<i64>| {
        caps_given(&preceding, &cap, (&[10], 2.0, 2), changed, false, limits)
    };
    assert_eq!(given(&HashSet::from([1, 2])), Reading::Capped);
    assert_eq!(given(&HashSet::from([1, 2, 3])), Reading::Capped);
    assert_eq!(given(&HashSet::new()), Reading::Absent);
    let small = SearchLimits {
        face_edges: 3,
        ..LIMITS
    };
    assert_eq!(
        caps_given(
            &preceding,
            &cap,
            (&[10], 2.0, 2),
            &HashSet::from([1, 2]),
            false,
            small
        ),
        Reading::Capped
    );
}

#[test]
fn an_unreadable_face_around_a_cap_in_its_hole_does_not_reach_it() {
    let readable = Faces::new().rectangle(1, (0.5, 0.5), (1.5, 1.5), 0.0);
    let last_readable = readable.next;
    let mut preceding = readable
        .face_with_loops(
            2,
            &[
                &[(-1.0, -1.0), (3.0, -1.0), (3.0, 3.0), (-1.0, 3.0)],
                &[(0.0, 0.0), (0.0, 2.0), (2.0, 2.0), (2.0, 0.0)],
            ],
            0.0,
        )
        .topology;
    preceding
        .edge_curves
        .retain(|row| row.entity <= last_readable);
    let cap = Faces::new()
        .rectangle(10, (0.5, 0.5), (1.5, 1.5), -2.0)
        .topology;
    assert_eq!(
        caps_given(
            &preceding,
            &cap,
            (&[10], 2.0, 1),
            &HashSet::from([1]),
            false,
            LIMITS
        ),
        Reading::Selected(vec![1])
    );
}

fn meeting_faces() -> AsmHistoricalTopology {
    let mut topology = Faces::new()
        .rectangle(1, (0.0, 0.0), (1.0, 1.0), 0.0)
        .rectangle(2, (0.0, 0.0), (1.0, 1.0), 0.0)
        .topology;
    for (face, forward) in [(1, true), (2, false)] {
        topology
            .face_senses
            .push(AsmHistoricalFaceSense { face, forward });
    }
    topology
}

#[test]
fn of_two_faces_at_one_place_the_travel_takes_the_one_that_faces_its_profile_normal() {
    let preceding = meeting_faces();
    let mut unsensed = meeting_faces();
    unsensed.face_senses.pop();
    let mut alike = meeting_faces();
    alike.face_senses[1].forward = true;
    let below = capped(1.0);
    let above = Faces::new()
        .rectangle(10, (0.0, 0.0), (1.0, 1.0), 2.0)
        .topology;
    let selected = |face, turned| {
        CapReading::Selected(
            vec![face],
            PassedOver {
                turned: vec![turned],
                ..PassedOver::default()
            },
        )
    };
    for (preceding, cap, reversed, changed, expected) in [
        (&preceding, &below, true, vec![1], Some(selected(1, 2))),
        (&preceding, &below, false, vec![2], Some(selected(2, 1))),
        (&preceding, &above, false, vec![1], Some(selected(1, 2))),
        (&preceding, &above, true, vec![2], Some(selected(2, 1))),
        (&preceding, &above, false, vec![1, 2], Some(selected(1, 2))),
        (&preceding, &above, false, vec![2], None),
        (&unsensed, &above, false, vec![1], None),
        (&alike, &above, false, vec![1], None),
    ] {
        let reading = cap_profile_faces(&CapSearch {
            preceding,
            topology: cap,
            inserted: &[10],
            length: 2.0,
            members: 1,
            resolved: &[],
            changed: &changed.iter().copied().collect::<HashSet<_>>(),
            new_body: false,
            reversed,
            tolerance: TOLERANCE,
            limits: LIMITS,
        });
        match expected {
            Some(expected) => assert_eq!(reading, expected, "changed {changed:?}"),
            None => assert!(
                matches!(reading, CapReading::Disputed(_)),
                "changed {changed:?}: {reading:?}"
            ),
        }
    }
}

#[test]
fn a_face_whose_loops_cannot_be_read_reaches_every_cap() {
    let mut preceding = with_unreadable((1.5, 0.2), (2.5, 0.8));
    let loops: Vec<i64> = preceding
        .face_loops
        .iter()
        .filter(|row| row.owner_ref == 2)
        .flat_map(|row| row.member_refs.clone())
        .collect();
    preceding
        .loop_coedges
        .retain(|row| !loops.contains(&row.owner_ref));
    let given = |changed: &HashSet<i64>| {
        caps_given(
            &preceding,
            &capped(1.0),
            (&[10], 2.0, 1),
            changed,
            false,
            LIMITS,
        )
    };
    assert_eq!(given(&HashSet::from([1, 2])), Reading::Disputed);
    assert_eq!(given(&HashSet::from([1])), Reading::Disputed);
}

#[test]
fn a_sliver_face_on_the_cap_voids_the_cap_proof() {
    let preceding = Faces::new()
        .rectangle(1, (0.0, 0.0), (1.0, 1.0), 0.0)
        .rectangle(2, (1.0, 0.0), (1.000_005, 1.0), 0.0)
        .topology;
    let cap = Faces::new()
        .rectangle(10, (0.0, 0.0), (1.000_005, 1.0), -2.0)
        .topology;
    assert_eq!(
        caps(&preceding, &cap, &[10], 2.0, 2, &[]),
        Reading::Disputed
    );
}

#[test]
fn a_search_past_its_local_caps_states_capped() {
    let preceding = preceding();
    let cap = capped(2.0);
    let within = |pool_faces, outline_points, cap_faces| {
        caps_within(
            &preceding,
            &cap,
            &[10],
            2.0,
            2,
            &[],
            SearchLimits {
                pool_faces,
                outline_points,
                face_edges: 4096,
                cap_faces,
            },
        )
    };
    assert_eq!(within(2, 4096, 1), Reading::Capped);
    assert_eq!(within(3, 7, 1), Reading::Capped);
    assert_eq!(within(3, 8, 0), Reading::Capped);
    assert_eq!(within(3, 8, 1), Reading::Selected(vec![1, 2]));
}

#[test]
fn a_surface_with_two_plane_rows_is_no_plane() {
    let mut preceding = preceding();
    let surface = preceding.face_surfaces[0].carrier;
    preceding.surface_planes.insert(
        1,
        AsmHistoricalPlane {
            surface,
            origin: Point3::new(0.0, 0.0, 1.0),
            normal: Vector3::new(0.0, 0.0, 1.0),
        },
    );
    let cap = capped(2.0);
    assert_eq!(
        caps(&preceding, &cap, &[10], 2.0, 2, &[]),
        Reading::Disputed
    );
    assert_eq!(deleted(&preceding, &[1, 2], 2, &[2]), None);
}

const GROUP: &str = "f3d:Design/BulkStream.dat:design-construction-operand-group#100";

fn scope() -> DesignParameterScope {
    scope_between(2, 1)
}

fn scope_between(state: i64, previous: i64) -> DesignParameterScope {
    referencing_history_scope(
        "f3d:Design/BulkStream.dat:design-parameter-scope#42",
        DesignFeatureKind::Extrude,
        42,
        state,
        previous,
        vec![100, 110, 111],
    )
}

fn group() -> DesignConstructionOperandGroup {
    group_at(100, 0, &[110, 111])
}

fn group_at(record_index: u32, ordinal: u32, members: &[u32]) -> DesignConstructionOperandGroup {
    let id = format!("f3d:Design/BulkStream.dat:design-construction-operand-group#{record_index}");
    let mut wire = crate::test_support::history::operand_group_wire(&id, 42, members);
    wire["record_index"] = record_index.into();
    wire["scope_reference_ordinal"] = ordinal.into();
    wire["class_tag"] = "308".into();
    wire["role"] = 279_172_874_240_u64.into();
    wire["extrude_role"] = "profile".into();
    wire["paired_byte_offset"] = 0.into();
    json::from_value(wire).unwrap()
}

fn operand(record_index: u32, ordinal: u32, slots: Vec<i64>) -> DesignFaceOperand {
    operand_in(100, record_index, ordinal, slots)
}

fn operand_in(
    group_record_index: u32,
    record_index: u32,
    ordinal: u32,
    slots: Vec<i64>,
) -> DesignFaceOperand {
    let mut operand = crate::test_support::history::bounded_face_member(
        group_record_index,
        record_index,
        ordinal,
    );
    operand.resolved_face_slots = slots;
    operand
}

fn state(
    state_id: i64,
    topology: AsmHistoricalTopology,
    next_ref: Option<i64>,
) -> crate::test_support::history::State {
    (
        AsmDeltaState {
            next_ref,
            ..crate::test_support::history::delta_state(
                format!("f3d:history:state#{state_id}"),
                "f3d:history",
                state_id,
            )
        },
        Some(topology),
        Vec::new(),
    )
}

fn cut_history() -> AsmHistory {
    let mut current = capped(2.0);
    current.faces.extend([3, 4]);
    current.faces.sort_unstable();
    history_to(current)
}

fn through_history() -> AsmHistory {
    history_to(AsmHistoricalTopology {
        faces: vec![3, 4].into(),
        ..AsmHistoricalTopology::default()
    })
}

fn history_to(current: AsmHistoricalTopology) -> AsmHistory {
    crate::test_support::history::history(
        "f3d:history".into(),
        0,
        None,
        false,
        vec![state(1, preceding(), None), state(2, current, Some(1))],
    )
}

struct Extrude {
    profile: ProfileRef,
    travel: ExtrudeTravel,
}

fn extrude(end: TravelEnd) -> Extrude {
    let mut travel = travel(DesignExtrudeOperation::Cut, TravelSides::One(end));
    travel.reversed = Some(true);
    Extrude {
        profile: ProfileRef::Planar(PlanarProfileRef::Native(GROUP.into())),
        travel,
    }
}

fn blind() -> TravelEnd {
    distance(2.0)
}

fn bind(features: &mut [Extrude], operands: &[DesignFaceOperand]) -> Vec<LossNote> {
    bind_in(&cut_history(), features, operands)
}

fn bind_in(
    history: &AsmHistory,
    features: &mut [Extrude],
    operands: &[DesignFaceOperand],
) -> Vec<LossNote> {
    bind_with(&scope(), &[group()], history, features, operands)
}

fn bind_with(
    scope: &DesignParameterScope,
    groups: &[DesignConstructionOperandGroup],
    history: &AsmHistory,
    features: &mut [Extrude],
    operands: &[DesignFaceOperand],
) -> Vec<LossNote> {
    bind_noting(
        (scope, groups),
        history,
        features,
        operands,
        &mut HashSet::new(),
    )
}

fn bind_noting(
    (scope, groups): (&DesignParameterScope, &[DesignConstructionOperandGroup]),
    history: &AsmHistory,
    features: &mut [Extrude],
    operands: &[DesignFaceOperand],
    contradicted: &mut HashSet<String>,
) -> Vec<LossNote> {
    let scope_histories =
        crate::test_support::history::settled_histories([(scope.id.clone(), history.id.clone())]);
    let mut extrusions = features
        .iter()
        .map(|extrude| extrusion(scope, extrude.profile.clone(), extrude.travel.clone()))
        .collect::<Vec<_>>();
    let losses = crate::test_support::with_decode_context(|ctx| {
        bind_extrude_face_profile_sets(
            &mut extrusions,
            &FaceProfileSetResolution {
                groups: &ScopeGroups::of(groups),
                operands: &Operands::of(operands),
                histories: std::slice::from_ref(history),
                scope_histories: &scope_histories,
                linear_tolerance: TOLERANCE,
                ctx,
            },
            contradicted,
        )
    })
    .unwrap();
    for (extrude, extrusion) in features.iter_mut().zip(extrusions) {
        let bound = extrusion.profile != extrude.profile;
        assert_eq!(extrusion.inferred, bound);
        extrude.profile = extrusion.profile;
    }
    losses
}

fn loss_codes(losses: &[LossNote]) -> Vec<cadmpeg_ir::report::loss::LossKind> {
    losses.iter().map(|loss| loss.code.clone()).collect()
}

fn profile_faces(extrude: &Extrude) -> Option<Vec<i64>> {
    profile_faces_after(extrude, 1)
}

fn profile_faces_after(extrude: &Extrude, previous: i64) -> Option<Vec<i64>> {
    let ProfileRef::Planar(PlanarProfileRef::HistoricalFaces {
        state_id,
        slots,
        native,
    }) = &extrude.profile
    else {
        return None;
    };
    assert_eq!(*state_id, previous);
    assert_eq!(native.as_slice(), [GROUP.to_owned()]);
    Some(slots.to_vec())
}

#[test]
fn a_blind_cut_profile_takes_the_faces_its_cap_covers_with_inference_and_order_losses() {
    let mut features = [extrude(blind())];
    let losses = bind(
        &mut features,
        &[operand(110, 0, vec![]), operand(111, 1, vec![])],
    );
    assert_eq!(profile_faces(&features[0]), Some(vec![1, 2]));
    assert_eq!(
        loss_codes(&losses),
        [
            F3dLossCode::FeatureExtrudeProfileCapFacesInferred.kind(),
            F3dLossCode::FeatureExtrudeProfileFaceOrderAssumed.kind()
        ]
    );
    assert!(losses.iter().all(|loss| loss.message.contains(GROUP)));
}

#[test]
fn a_resolved_member_keeps_its_face_and_one_unresolved_member_states_only_the_inference() {
    let mut features = [extrude(blind())];
    let losses = bind(
        &mut features,
        &[operand(110, 0, vec![2]), operand(111, 1, vec![])],
    );
    assert_eq!(profile_faces(&features[0]), Some(vec![2, 1]));
    assert_eq!(
        loss_codes(&losses),
        [F3dLossCode::FeatureExtrudeProfileCapFacesInferred.kind()]
    );
}

#[test]
fn a_profile_face_that_meets_another_body_charges_its_side_where_the_form_leaves_it_open() {
    use DesignExtrudeOperation::{Cut, NewBody};
    let mut current = capped(1.0);
    current.faces.push(2);
    current.faces.sort_unstable();
    let history = crate::test_support::history::history(
        "f3d:history".into(),
        0,
        None,
        false,
        vec![state(1, meeting_faces(), None), state(2, current, Some(1))],
    );
    let inferred = F3dLossCode::FeatureExtrudeProfileCapFacesInferred.kind();
    let assumed = F3dLossCode::FeatureExtrudeProfileFaceSideAssumed.kind();
    for (operation, offset, open) in [
        (Cut, None, true),
        (Cut, Some(26), false),
        (NewBody, Some(26), true),
        (NewBody, Some(27), true),
        (NewBody, Some(28), false),
    ] {
        let mut scope = scope();
        let extrude_prologue =
            offset.map(|offset| shifted_prologue(operation, offset, false, true));
        scope
            .try_edit(|draft| {
                draft.payload = DesignScopePayload::Extrude(Some(DesignExtrudeScope {
                    extrude_prologue,
                    ..DesignExtrudeScope::default()
                }));
            })
            .unwrap();
        let mut features = [extrude(blind())];
        features[0].travel.operation = operation;
        let group = group_at(100, 0, &[110]);
        let operand = operand(110, 0, vec![]);
        let losses = bind_with(&scope, &[group], &history, &mut features, &[operand]);
        assert_eq!(profile_faces(&features[0]), Some(vec![1]));
        let mut expected = vec![inferred.clone()];
        if open {
            expected.push(assumed.clone());
            assert!(losses[1].message.contains("faces [2]"));
        }
        assert_eq!(loss_codes(&losses), expected, "{operation:?} at {offset:?}");
    }
}

#[test]
fn without_a_cap_the_deleted_faces_on_the_resolved_plane_are_the_inferred_profile() {
    let history = through_history();
    let mut features = [extrude(blind())];
    let losses = bind_in(
        &history,
        &mut features,
        &[operand(110, 0, vec![]), operand(111, 1, vec![1])],
    );
    assert_eq!(profile_faces(&features[0]), Some(vec![2, 1]));
    assert_eq!(
        loss_codes(&losses),
        [F3dLossCode::FeatureExtrudeProfileDeletedFacesInferred.kind()]
    );
    assert!(losses[0].message.contains(GROUP));
    let mut features = [extrude(blind())];
    let losses = bind_in(
        &history,
        &mut features,
        &[operand(110, 0, vec![]), operand(111, 1, vec![])],
    );
    assert_eq!(profile_faces(&features[0]), None);
    assert!(losses.is_empty());
}

#[test]
fn the_deleted_faces_beside_the_profile_leave_the_profile_and_contradict_no_cap() {
    let operands = [operand(110, 0, vec![]), operand(111, 1, vec![1])];
    let history = history_to(AsmHistoricalTopology {
        faces: vec![3].into(),
        ..AsmHistoricalTopology::default()
    });
    let mut features = [extrude(blind())];
    let losses = bind_in(&history, &mut features, &operands);
    assert_eq!(profile_faces(&features[0]), Some(vec![2, 1]));
    assert_eq!(
        loss_codes(&losses),
        [F3dLossCode::FeatureExtrudeProfileDeletedFacesInferred.kind()]
    );
    assert!(losses[0].message.contains("deleted faces [4] on other"));

    let mut current = capped(2.0);
    current.faces.push(2);
    current.faces.sort_unstable();
    let mut features = [extrude(blind())];
    let losses = bind_in(&history_to(current), &mut features, &operands);
    assert_eq!(profile_faces(&features[0]), Some(vec![2, 1]));
    assert_eq!(
        loss_codes(&losses),
        [F3dLossCode::FeatureExtrudeProfileCapFacesInferred.kind()]
    );
}

#[test]
fn only_the_transition_from_the_previous_state_proves_a_profile() {
    let mut current = capped(2.0);
    current.faces.extend([3, 4]);
    current.faces.sort_unstable();
    let history = crate::test_support::history::history(
        "f3d:history".into(),
        0,
        None,
        false,
        vec![
            state(1, preceding(), None),
            state(2, preceding(), Some(1)),
            state(3, current, Some(2)),
        ],
    );
    let operands = [operand(110, 0, vec![]), operand(111, 1, vec![])];
    let mut features = [extrude(blind())];
    bind_with(
        &scope_between(3, 1),
        &[group()],
        &history,
        &mut features,
        &operands,
    );
    assert_eq!(profile_faces(&features[0]), None);
    let mut features = [extrude(blind())];
    bind_with(
        &scope_between(3, 2),
        &[group()],
        &history,
        &mut features,
        &operands,
    );
    assert!(profile_faces_after(&features[0], 2).is_some());
}

#[test]
fn a_cap_set_that_the_deleted_faces_contradict_stays_native() {
    let mut current = capped(2.0);
    current.faces.extend([2, 4]);
    current.faces.sort_unstable();
    let mut features = [extrude(blind())];
    let mut contradicted = HashSet::new();
    let losses = bind_noting(
        (&scope(), &[group()]),
        &history_to(current),
        &mut features,
        &[operand(110, 0, vec![]), operand(111, 1, vec![1])],
        &mut contradicted,
    );
    assert_eq!(profile_faces(&features[0]), None);
    assert_eq!(
        loss_codes(&losses),
        [F3dLossCode::FeatureExtrudeProfileFaceSetDisputed.kind()]
    );
    assert!(losses[0].message.contains("[1, 3]"));
    assert_eq!(contradicted, HashSet::from([GROUP.to_owned()]));
}

#[test]
fn a_disputed_cap_keeps_the_deleted_faces_from_proving_with_a_loss() {
    let mut current = capped(3.0);
    current.faces.extend([3, 4]);
    current.faces.sort_unstable();
    let mut features = [extrude(blind())];
    let mut contradicted = HashSet::new();
    let losses = bind_noting(
        (&scope(), &[group()]),
        &history_to(current),
        &mut features,
        &[operand(110, 0, vec![]), operand(111, 1, vec![1])],
        &mut contradicted,
    );
    assert_eq!(profile_faces(&features[0]), None);
    assert_eq!(
        loss_codes(&losses),
        [F3dLossCode::FeatureExtrudeProfileFaceSetDisputed.kind()]
    );
    assert!(losses[0].message.contains(GROUP));
    assert!(contradicted.is_empty(), "the caps state no set");
}

#[test]
fn a_capped_search_keeps_the_profile_native_with_a_loss() {
    let scope = scope();
    let history = cut_history();
    let scope_histories =
        crate::test_support::history::settled_histories([(scope.id.clone(), history.id.clone())]);
    let operands = [operand(110, 0, vec![]), operand(111, 1, vec![])];
    let mut feature = extrude(blind());
    let mut extrusion = extrusion(&scope, feature.profile, feature.travel.clone());
    let losses = crate::test_support::with_decode_context(|ctx| {
        bind_one(
            &mut extrusion,
            &FaceProfileSetResolution {
                groups: &ScopeGroups::of(&[group()]),
                operands: &Operands::of(&operands),
                histories: std::slice::from_ref(&history),
                scope_histories: &scope_histories,
                linear_tolerance: TOLERANCE,
                ctx,
            },
            SearchLimits {
                pool_faces: 1,
                outline_points: 4096,
                face_edges: 4096,
                cap_faces: 4096,
            },
            &mut HashSet::new(),
        )
    })
    .unwrap();
    feature.profile = extrusion.profile;
    assert_eq!(
        loss_codes(&losses),
        [F3dLossCode::FeatureExtrudeProfileFaceSearchCapped.kind()]
    );
    assert!(losses[0].message.contains(GROUP));
    assert_eq!(profile_faces(&feature), None);
}

#[test]
fn coincident_faces_do_not_repeat_a_cap_of_a_third_of_their_area() {
    let side = 0.02;
    let square = |faces: Faces, face, z| faces.rectangle(face, (0.0, 0.0), (side, side), z);
    let cap = square(Faces::new(), 10, -2.0).topology;
    let stacked = |count: i64| {
        (1..=count)
            .fold(Faces::new(), |faces, face| square(faces, face, 0.0))
            .topology
    };
    assert_eq!(
        caps(&stacked(1), &cap, &[10], 2.0, 1, &[]),
        Reading::Selected(vec![1])
    );
    assert_eq!(
        caps(&stacked(3), &cap, &[10], 2.0, 3, &[]),
        Reading::Disputed
    );
}
