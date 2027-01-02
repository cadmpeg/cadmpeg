// SPDX-License-Identifier: Apache-2.0

use super::{
    complete, complete_by_members, remaining_candidate_note, replaced_edges, ReplacedEdges,
};
use crate::design::edge_resolve::group_edges::{
    GroupEdges, Treatment, TreatmentSet, TreatmentSize,
};
use crate::design::edge_resolve::{first_side_pair_note, treated_pieces_note};
use crate::loss::F3dLossCode;
use crate::test_support::history::{
    edge_sample, face_edge_transition, history_scope, operand_group_wire, recipe_operand_reference,
    single_loop_faces,
};
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalCarrierBinding, AsmHistoricalCone, AsmHistoricalCurveAxis, AsmHistoricalCylinder,
    AsmHistoricalEdge, AsmHistoricalOptionalCarrierBinding, AsmHistoricalPlane, AsmHistoricalPoint,
    AsmHistoricalSurfaceRadius, AsmHistoricalTopology, AsmHistoricalTransition,
};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::edge_identity::{
    DesignEdgeIdentityLayout, DesignEdgeIdentityOperand, DesignEdgeIdentityOperandDraft,
    DesignEdgeOperand,
};
use cadmpeg_f3d_native::records::topology::edge_recipe::{
    DesignEdgeRecipeStructure, DesignTopologyRecipeSide,
};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use std::collections::{BTreeSet, HashMap};

const SCOPE_ID: &str = "f3d:Design/BulkStream.dat:scope#42";

fn z() -> Vector3 {
    Vector3::new(0.0, 0.0, 1.0)
}

/// Edge `edge` along z at (`x`, 0) from height `start` to height `end`.
fn upright(topology: &mut AsmHistoricalTopology, edge: i64, x: f64, [start, end]: [f64; 2]) {
    let ends = [start, end].map(|height| Point3::new(x, 0.0, height));
    straight(topology, edge, ends, z());
}

/// The straight edge `edge` between `ends` along the unit vector `direction`.
fn straight(
    topology: &mut AsmHistoricalTopology,
    edge: i64,
    ends: [Point3; 2],
    direction: Vector3,
) {
    let [start, end] = ends;
    let middle = Point3::new(
        f64::midpoint(start.x, end.x),
        f64::midpoint(start.y, end.y),
        f64::midpoint(start.z, end.z),
    );
    topology.edges.push(edge);
    topology
        .edge_curves
        .push(AsmHistoricalOptionalCarrierBinding {
            entity: edge,
            carrier: Some(100 + edge),
        });
    topology.curve_axes.push(AsmHistoricalCurveAxis {
        curve: 100 + edge,
        origin: middle,
        direction,
    });
    topology
        .edge_samples
        .push(edge_sample(edge, middle, Some(direction)));
    let (start_vertex, end_vertex) = (1_000 * edge + 1, 1_000 * edge + 2);
    topology.edge_vertices.push(AsmHistoricalEdge {
        edge,
        start_vertex,
        end_vertex,
    });
    for (vertex, position) in [(start_vertex, start), (end_vertex, end)] {
        topology.vertex_points.push(AsmHistoricalCarrierBinding {
            entity: vertex,
            carrier: vertex + 500,
        });
        topology.point_positions.push(AsmHistoricalPoint {
            point: vertex + 500,
            position,
        });
    }
}

/// Faces 10 and 11 share edges 17 and 18, each given by its x and its span.
fn input(edges: [(f64, [f64; 2]); 2]) -> AsmHistoricalTopology {
    let mut topology = single_loop_faces(&[(10, &[17, 18]), (11, &[17, 18])]);
    for (edge, (x, span)) in [17, 18].into_iter().zip(edges) {
        upright(&mut topology, edge, x, span);
    }
    topology
}

/// Two edges on one line, one above the other.
fn stacked() -> AsmHistoricalTopology {
    input([(0.0, [0.0, 4.0]), (0.0, [6.0, 10.0])])
}

/// Faces 10 and 11 with a new face between them for each of `spans`: face 20
/// with the boundary edges 30 and 31, face 21 with 32 and 33.
fn output(spans: &[[f64; 2]]) -> AsmHistoricalTopology {
    let topology = match spans {
        [_] => single_loop_faces(&[(10, &[30]), (11, &[31]), (20, &[30, 31])]),
        _ => single_loop_faces(&[
            (10, &[30, 32]),
            (11, &[31, 33]),
            (20, &[30, 31]),
            (21, &[32, 33]),
        ]),
    };
    with_ends(topology, spans)
}

/// `topology` with the points of the boundary edges 30 and 31 at the ends of
/// the first of `spans`, and of 32 and 33 at the ends of the second.
fn with_ends(mut topology: AsmHistoricalTopology, spans: &[[f64; 2]]) -> AsmHistoricalTopology {
    for (first, span) in [30, 32].into_iter().zip(spans) {
        for (edge, height) in [first, first + 1].into_iter().zip(span) {
            topology.edge_samples.push(edge_sample(
                edge,
                Point3::new(1.0, 1.0, *height),
                Some(Vector3::new(1.0, 0.0, 0.0)),
            ));
        }
    }
    topology
}

/// Make the surface of `face` a cylinder of `radius` along z.
fn cylinder(topology: &mut AsmHistoricalTopology, face: i64, radius: f64) {
    let surface = 100 + face;
    topology.surface_cylinders.push(AsmHistoricalCylinder {
        surface,
        origin: Point3::new(radius, radius, 0.0),
        axis: z(),
        radius,
    });
    topology
        .surface_radii
        .push(AsmHistoricalSurfaceRadius { surface, radius });
}

/// A blend of 3 mm along each of the edges of `stacked()`.
fn two_blends() -> AsmHistoricalTopology {
    let mut topology = output(&[[0.0, 4.0], [6.0, 10.0]]);
    cylinder(&mut topology, 20, 3.0);
    cylinder(&mut topology, 21, 3.0);
    topology
}

fn shown(input: &AsmHistoricalTopology, output: &AsmHistoricalTopology) -> ReplacedEdges {
    replaced_edges(&inserted_faces(output), input, output).expect("read supports")
}

/// The transition that deletes edges 17 and 18 and inserts the new faces of
/// `output`.
fn inserted_faces(output: &AsmHistoricalTopology) -> AsmHistoricalTransition {
    let inserted = [20, 21]
        .into_iter()
        .filter(|face| output.faces.contains(face));
    face_edge_transition(&inserted.collect::<Vec<_>>(), &[17, 18])
}

fn found(replaced: &[(i64, Option<f64>)], passed: &[i64]) -> ReplacedEdges {
    ReplacedEdges {
        replaced: replaced.to_vec(),
        passed: passed.iter().copied().collect::<BTreeSet<_>>(),
        ..ReplacedEdges::default()
    }
}

fn scope() -> DesignParameterScope {
    history_scope(SCOPE_ID, DesignFeatureKind::Fillet, 42, Some(2), Some(1))
}

fn group(record_index: u32, members: &[u32]) -> DesignConstructionOperandGroup {
    let id = format!("f3d:Design/BulkStream.dat:group#{record_index}");
    let mut wire = operand_group_wire(&id, 42, members);
    wire["record_index"] = record_index.into();
    wire["role"] = 34_359_738_368_u64.into();
    json::from_value(wire).unwrap()
}

/// The members of a set with their candidate edges, its edges and its radius.
type Set<'a> = (&'a [(u32, &'a [i64])], GroupEdges, f64);

const TIED: [i64; 2] = [17, 18];
const TIED_MEMBERS: [(u32, &[i64]); 2] = [(50, &TIED), (54, &TIED)];

/// A set of 3 mm whose two members share edges 17 and 18.
fn tied_set() -> Set<'static> {
    (&TIED_MEMBERS, GroupEdges::Unread, 3.0)
}

/// A member whose first side names two faces that share `edges`.
fn member(record_index: u32, edges: &[i64]) -> DesignEdgeOperand {
    let mut operand: DesignEdgeOperand = json::from_value(cadmpeg_core::json!({
        "id": format!("f3d:Design/BulkStream.dat:edge-operand#{record_index}"),
        "scope_record_index": 42,
        "scope_reference_ordinal": 0,
        "record_index": record_index,
        "byte_offset": 0,
        "class_tag": "297",
        "paired_byte_offset": 16,
        "paired_class_tag": "259",
        "recipe_record_index": record_index + 3,
        "recipe_record_byte_offset": 32,
        "recipe_id": "f3d:test:recipe",
        "recipe_prefix_offset": 43,
        "recipe_prefix_bytes": "",
        "recipe_references": [],
        "recipe_program_offset": 0,
        "recipe_program": [-1, -1, 2, 0, -1, 1, -1, 2, -1],
        "changed_boundary_edge_slots": [],
        "deleted_boundary_edge_slots": [],
        "next_record_index": record_index + 4,
        "next_byte_offset": 160,
    }))
    .unwrap();
    let side = |second| DesignTopologyRecipeSide {
        header_value: 1,
        scalars: vec![0, second],
        payload_prefix: vec![0],
        entries: Vec::new(),
    };
    operand.recipe_structure = Some(DesignEdgeRecipeStructure {
        root: 2,
        sides: vec![side(2), side(3)],
    });
    operand.recipe_reference_contexts = (0..2)
        .map(|ordinal| {
            json::from_value(cadmpeg_core::json!({
                "reference_ordinal": ordinal,
                "result_faces": [],
                "result_shared_edge_slots": [],
                "preceding_faces": [format!("f3d:brep:entity#{}", 10 + ordinal)],
                "shared_edge_slots": [],
                "changed_shared_edge_slots": [],
                "changed_reference_edge_slots": edges,
            }))
            .unwrap()
        })
        .collect();
    operand.transition_deleted_edge_slots = vec![17, 18, 19];
    operand
}

/// A member that has `edge`, at whose first end four faces meet. The first
/// clause of its recipe names them all.
fn member_with_four_faces_at_an_end(record_index: u32, edge: i64) -> DesignEdgeOperand {
    let mut operand = member(record_index, &[edge]);
    let side = &mut operand.recipe_structure.as_mut().unwrap().sides[0];
    side.header_value = 3;
    side.scalars = vec![2, 1, 0];
    operand.resolved_edge_slot = Some(edge);
    operand
}

/// The sets of a fillet after completion, where `shown` is what the new faces
/// show.
fn completed(sets: &[Set<'_>], shown: Option<ReplacedEdges>) -> (Vec<GroupEdges>, Vec<LossNote>) {
    let operands = sets
        .iter()
        .flat_map(|(members, ..)| *members)
        .map(|(record, edges)| member(*record, edges))
        .collect::<Vec<_>>();
    completed_of(sets, shown, &operands, &[])
}

fn completed_of(
    sets: &[Set<'_>],
    shown: Option<ReplacedEdges>,
    operands: &[DesignEdgeOperand],
    identities: &[DesignEdgeIdentityOperand],
) -> (Vec<GroupEdges>, Vec<LossNote>) {
    let replaced = shown
        .map(|shown| (SCOPE_ID.to_owned(), shown))
        .into_iter()
        .collect::<HashMap<_, _>>();
    let mut losses = Vec::new();
    let edges = treated(sets, |treatments| {
        complete(treatments, operands, identities, &replaced, &mut losses);
    });
    (edges, losses)
}

/// The edges of `sets`, the sets of one fillet, after `read`.
fn treated(sets: &[Set<'_>], read: impl FnOnce(&mut [Treatment<'_>])) -> Vec<GroupEdges> {
    let scope = scope();
    let groups = (43..)
        .zip(sets)
        .map(|(record, (members, ..))| {
            let members = members.iter().map(|member| member.0).collect::<Vec<_>>();
            group(record, &members)
        })
        .collect::<Vec<_>>();
    let mut treatment = Treatment {
        scope: &scope,
        feature: FeatureId::mint("f3d:test:feature#42").expect("identity grammar"),
        fillet: true,
        sets: groups
            .iter()
            .zip(sets)
            .map(|(group, (_, edges, radius))| TreatmentSet {
                group: Some(group),
                edges: edges.clone(),
                size: TreatmentSize::Radius(*radius),
            })
            .collect(),
    };
    read(std::slice::from_mut(&mut treatment));
    treatment.sets.into_iter().map(|set| set.edges).collect()
}

/// The sets of a fillet whose members `lost` have no reference, after the
/// completion by their members.
fn completed_by_members(sets: &[Set<'_>], lost: &[u32]) -> (Vec<GroupEdges>, Vec<LossNote>) {
    let operands = sets
        .iter()
        .flat_map(|(members, ..)| *members)
        .filter(|(record, _)| *record != WITHOUT_OPERAND)
        .map(|(record, edges)| member(*record, edges))
        .collect::<Vec<_>>();
    let mut losses = Vec::new();
    let edges = treated(sets, |treatments| {
        let lost = |_: &DesignConstructionOperandGroup, record: u32| lost.contains(&record);
        complete_by_members(treatments, &operands, &[], lost, &mut losses);
    });
    (edges, losses)
}

/// A member that no edge operand reads.
const WITHOUT_OPERAND: u32 = 62;

#[test]
fn a_member_that_lost_its_reference_selects_no_edge() {
    for record in [58, WITHOUT_OPERAND] {
        let members: [(u32, &[i64]); 3] = [(50, &[17]), (54, &[18]), (record, &[])];
        let set = || (&members[..], GroupEdges::Unread, 3.0);
        let (edges, losses) = completed_by_members(&[set()], &[record]);
        assert_eq!(edges, [GroupEdges::state(1, [17, 18]).assumed()]);
        let [loss] = losses.as_slice() else {
            panic!("one loss: {losses:?}")
        };
        assert_eq!(loss.code, F3dLossCode::FeatureSelectionReferenceLost.kind());
        assert!(loss.message.contains(&record.to_string()));

        let (edges, losses) = completed_by_members(&[set()], &[]);
        assert_eq!(edges, [GroupEdges::Unread]);
        assert!(losses.is_empty());
    }
}

#[test]
fn a_set_without_a_member_that_has_an_edge_stays_open() {
    let members: [(u32, &[i64]); 1] = [(58, &[])];
    let set = (&members[..], GroupEdges::Unread, 3.0);
    assert_eq!(completed_by_members(&[set], &[58]).0, [GroupEdges::Unread]);
}

/// The candidates of each member, and the edges of the set.
type Case<'a> = (&'a [(u32, &'a [i64])], Option<&'a [i64]>);

#[test]
fn candidates_that_other_members_state_leave_at_most_one_edge_to_a_member() {
    let cases: [Case<'_>; 5] = [
        // The other members state each candidate.
        (&[(50, &[17]), (54, &[18]), (58, &TIED)], Some(&TIED)),
        // Two members name one edge, and one candidate is left.
        (&[(50, &[17]), (54, &[17]), (58, &TIED)], Some(&TIED)),
        // The edge that one member takes leaves one to the next.
        (
            &[(50, &[17]), (54, &[18, 19]), (58, &TIED)],
            Some(&[17, 18, 19]),
        ),
        // Two candidates are left.
        (&[(50, &[19]), (58, &TIED)], None),
        // The step keeps the candidate that is left.
        (&[(50, &[17]), (58, &[17, 20])], None),
    ];
    for (members, expected) in cases {
        let set = (members, GroupEdges::Unread, 3.0);
        let (edges, losses) = completed_by_members(&[set], &[]);
        let Some(expected) = expected else {
            assert_eq!(edges, [GroupEdges::Unread], "{members:?}");
            assert!(losses.is_empty());
            continue;
        };
        let [GroupEdges::State {
            slots, unresolved, ..
        }] = edges.as_slice()
        else {
            panic!("a stated set: {edges:?}")
        };
        assert!(unresolved.is_empty());
        assert_eq!(
            slots.iter().collect::<BTreeSet<_>>(),
            expected.iter().collect::<BTreeSet<_>>(),
            "{members:?}"
        );
        let records = members.iter().map(|member| member.0).collect::<Vec<_>>();
        assert_eq!(losses, [remaining_candidate_note(&group(43, &records))]);
    }
}

#[test]
fn an_edge_of_another_set_leaves_a_set_open() {
    let members: [(u32, &[i64]); 2] = [(50, &[17]), (54, &TIED)];
    let other: [(u32, &[i64]); 1] = [(58, &[18])];
    let stated = GroupEdges::state(1, [18]);
    let (edges, _) = completed_by_members(
        &[
            (&members, GroupEdges::Unread, 3.0),
            (&other, stated.clone(), 3.0),
        ],
        &[],
    );
    assert_eq!(edges, [GroupEdges::Unread, stated]);
}

#[test]
fn tied_members_take_the_edges_that_each_have_a_blend() {
    let seen = shown(&stacked(), &two_blends());
    assert_eq!(seen, found(&[(17, Some(3.0)), (18, Some(3.0))], &[]));
    let (edges, losses) = completed(&[tied_set()], Some(seen));
    assert_eq!(edges, [GroupEdges::state(1, TIED).assumed()]);
    assert_eq!(losses, [first_side_pair_note(&group(43, &[50, 54]))]);
}

#[test]
fn a_member_with_an_edge_of_its_own_stays_beside_tied_members() {
    let stated = GroupEdges::State {
        state_id: 1,
        slots: vec![19],
        unresolved: vec!["f3d:Design/BulkStream.dat:edge-operand#54".into()],
        inferred: false,
    };
    let members: [(u32, &[i64]); 3] = [(50, &TIED), (54, &TIED), (58, &[19])];
    let (edges, _) = completed(&[(&members, stated, 3.0)], Some(ReplacedEdges::default()));
    assert_eq!(edges, [GroupEdges::state(1, [17, 18, 19]).assumed()]);
}

#[test]
fn an_edge_that_a_blend_consumes_leaves_the_set_open() {
    // Edge 18 runs beside half of the one blend, which rounds edge 17.
    let input = input([(0.0, [0.0, 4.0]), (1.5, [0.0, 2.0])]);
    let mut output = output(&[[0.0, 4.0]]);
    cylinder(&mut output, 20, 3.0);
    let seen = shown(&input, &output);
    assert_eq!(seen, found(&[(17, Some(3.0))], &[18]));
    let (edges, losses) = completed(&[tied_set()], Some(seen));
    assert_eq!(edges, [GroupEdges::Unread]);
    assert!(losses.is_empty());
}

#[test]
fn a_blend_replaces_the_nearest_of_two_edges_of_one_length() {
    let input = input([(0.0, [0.0, 4.0]), (-1.5, [0.0, 4.0])]);
    let mut output = output(&[[0.0, 4.0]]);
    cylinder(&mut output, 20, 3.0);
    assert_eq!(shown(&input, &output), found(&[(17, Some(3.0))], &[18]));
}

#[test]
fn an_edge_beside_an_unread_face_is_not_passed() {
    // Face 21 has no surface row, so it can replace edge 18.
    let mut output = output(&[[0.0, 4.0], [6.0, 10.0]]);
    cylinder(&mut output, 20, 3.0);
    assert_eq!(shown(&stacked(), &output), found(&[(17, Some(3.0))], &[]));
}

#[test]
fn bevels_replace_the_edges_beside_them() {
    let mut output = output(&[[0.0, 4.0], [6.0, 10.0]]);
    for surface in [120, 121] {
        output.surface_planes.push(AsmHistoricalPlane {
            surface,
            origin: Point3::new(1.0, 0.0, 0.0),
            normal: Vector3::new(1.0, 1.0, 0.0),
        });
    }
    assert_eq!(
        shown(&stacked(), &output),
        found(&[(17, None), (18, None)], &[])
    );
}

#[test]
fn an_edge_with_a_blend_of_another_radius_leaves_the_set_open() {
    let mut output = output(&[[0.0, 4.0], [6.0, 10.0]]);
    cylinder(&mut output, 20, 3.0);
    cylinder(&mut output, 21, 5.0);
    let seen = shown(&stacked(), &output);
    for radius in [3.0, 5.0] {
        let set = (&TIED_MEMBERS[..], GroupEdges::Unread, radius);
        let (edges, losses) = completed(&[set], Some(seen.clone()));
        assert_eq!(edges, [GroupEdges::Unread], "radius {radius}");
        assert!(losses.is_empty());
    }
}

#[test]
fn an_edge_belongs_to_one_set() {
    let seen = shown(&stacked(), &two_blends());
    let own: [(u32, &[i64]); 1] = [(58, &[18])];
    let stated = GroupEdges::state(1, [18]);
    let (edges, losses) = completed(
        &[tied_set(), (&own, stated.clone(), 3.0)],
        Some(seen.clone()),
    );
    assert_eq!(edges, [GroupEdges::Unread, stated]);
    assert!(losses.is_empty());

    let same: [(u32, &[i64]); 2] = [(58, &TIED), (62, &TIED)];
    let (edges, losses) = completed(&[tied_set(), (&same, GroupEdges::Unread, 3.0)], Some(seen));
    assert_eq!(edges, [GroupEdges::Unread, GroupEdges::Unread]);
    assert!(losses.is_empty());
}

#[test]
fn members_with_another_number_of_edges_leave_the_set_open() {
    let one: [(u32, &[i64]); 1] = [(50, &TIED)];
    let three: [(u32, &[i64]); 3] = [(50, &TIED), (54, &TIED), (58, &TIED)];
    let wide: [(u32, &[i64]); 2] = [(50, &TIED), (54, &[17, 18, 19])];
    for members in [&one[..], &three, &wide] {
        let set = (members, GroupEdges::Unread, 3.0);
        let (edges, _) = completed(&[set], Some(ReplacedEdges::default()));
        assert_eq!(edges, [GroupEdges::Unread], "{members:?}");
    }
}

#[test]
fn a_set_without_a_read_transition_stays_open() {
    let (edges, losses) = completed(&[tied_set()], None);
    assert_eq!(edges, [GroupEdges::Unread]);
    assert!(losses.is_empty());
}

#[test]
fn a_new_face_without_all_its_supports_leaves_the_transition_unread() {
    // No other face has edge 33 of face 21.
    let mut incomplete = single_loop_faces(&[
        (10, &[30, 32]),
        (11, &[31]),
        (20, &[30, 31]),
        (21, &[32, 33]),
    ]);
    cylinder(&mut incomplete, 20, 3.0);
    cylinder(&mut incomplete, 21, 5.0);
    let mut without_carrier = two_blends();
    without_carrier.face_surfaces.retain(|row| row.entity != 21);
    for output in [incomplete, without_carrier] {
        let transition = inserted_faces(&output);
        assert_eq!(replaced_edges(&transition, &stacked(), &output), None);
    }
}

fn identity(record_index: u32, slot: i64) -> DesignEdgeIdentityOperand {
    DesignEdgeIdentityOperand::try_new(DesignEdgeIdentityOperandDraft {
        id: format!("f3d:Design/BulkStream.dat:edge-identity#{record_index}"),
        scope_record_index: 42,
        group_record_index: 43,
        group_member_ordinal: 0,
        record_index,
        byte_offset: 0,
        class_tag: "369".to_owned().try_into().unwrap(),
        layout: DesignEdgeIdentityLayout::Full,
        local_id: 1,
        asset_id: "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d"
            .to_owned()
            .try_into()
            .unwrap(),
        asset_id_offset: 42,
        context_id: "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e"
            .to_owned()
            .try_into()
            .unwrap(),
        context_id_offset: 118,
        historical: None,
        treatment_radius_candidates: Vec::new(),
        transition_edge_candidates: Vec::new(),
        resolved_edge_slots: Vec::new(),
        resolved_edge_slot: Some(slot),
        resolution_identity_id: None,
    })
    .unwrap()
}

#[test]
fn a_member_whose_identity_names_another_edge_leaves_the_set_open() {
    let mut first = member(50, &TIED);
    first.resolved_edge_slot = Some(17);
    let operands = [first, member(54, &TIED)];
    for (slot, completes) in [(17, true), (18, false)] {
        let identity = identity(50, slot);
        let (edges, losses) = completed_of(
            &[tied_set()],
            Some(ReplacedEdges::default()),
            &operands,
            &[identity],
        );
        let expected = if completes {
            GroupEdges::state(1, TIED).assumed()
        } else {
            GroupEdges::Unread
        };
        assert_eq!(edges, [expected]);
        assert_eq!(losses.is_empty(), !completes);
    }
}

/// Edge 18 leaves the end of edge 17 at a right angle.
fn crossing() -> AsmHistoricalTopology {
    let mut topology = single_loop_faces(&[(10, &[17, 18]), (11, &[17, 18])]);
    upright(&mut topology, 17, 0.0, [0.0, 4.0]);
    let ends = [0.0, 5.0].map(|x| Point3::new(x, 0.0, 4.0));
    straight(&mut topology, 18, ends, Vector3::new(1.0, 0.0, 0.0));
    topology
}

/// A bevel along edge 17 of `crossing()`.
fn one_bevel() -> AsmHistoricalTopology {
    beveled(output(&[[0.0, 4.0]]))
}

/// `output` with a bevel along z as face 20.
fn beveled(mut output: AsmHistoricalTopology) -> AsmHistoricalTopology {
    output.surface_planes.push(AsmHistoricalPlane {
        surface: 120,
        origin: Point3::new(1.0, 0.0, 0.0),
        normal: Vector3::new(1.0, 1.0, 0.0),
    });
    output
}

const ONE_MEMBER: [(u32, &[i64]); 1] = [(50, &TIED)];

#[test]
fn a_member_takes_each_piece_that_the_step_treats() {
    let seen = shown(&stacked(), &two_blends());
    let members: [(u32, &[i64]); 2] = [(50, &TIED), (54, &[19])];
    let mut own = member(54, &[19]);
    own.resolved_edge_slot = Some(19);
    let operands = [member(50, &TIED), own];
    let set = (&members[..], GroupEdges::Unread, 3.0);
    let (edges, losses) = completed_of(&[set], Some(seen), &operands, &[]);
    assert_eq!(edges, [GroupEdges::state(1, [17, 18, 19]).assumed()]);
    assert_eq!(losses, [treated_pieces_note(&group(43, &[50, 54]))]);
}

#[test]
fn a_member_leaves_out_the_candidate_that_the_bevel_crosses() {
    let seen = shown(&crossing(), &one_bevel());
    assert_eq!(
        seen,
        ReplacedEdges {
            crossed: BTreeSet::from([18]),
            ..found(&[(17, None)], &[])
        }
    );
    let set = (&ONE_MEMBER[..], GroupEdges::Unread, 3.0);
    let (edges, losses) = completed(&[set], Some(seen));
    assert_eq!(edges, [GroupEdges::state(1, [17]).assumed()]);
    assert_eq!(losses, [treated_pieces_note(&group(43, &[50]))]);
}

#[test]
fn a_member_with_an_open_candidate_stays_open() {
    let set = || (&ONE_MEMBER[..], GroupEdges::Unread, 3.0);
    let untreated = ReplacedEdges {
        crossed: BTreeSet::from(TIED),
        ..ReplacedEdges::default()
    };
    // Edge 18 is beside a new face that is not read, runs along the blend of
    // edge 17, or has a blend of another radius.
    for shown in [
        untreated,
        found(&[(17, Some(3.0))], &[]),
        found(&[(17, Some(3.0))], &[18]),
        found(&[(17, Some(3.0)), (18, Some(5.0))], &[]),
    ] {
        let (edges, losses) = completed(&[set()], Some(shown.clone()));
        assert_eq!(edges, [GroupEdges::Unread], "{shown:?}");
        assert!(losses.is_empty());
    }
}

#[test]
fn pieces_that_two_sets_can_have_stay_open() {
    let seen = shown(&stacked(), &two_blends());
    let other: [(u32, &[i64]); 1] = [(58, &[17, 19])];
    let one = || (&ONE_MEMBER[..], GroupEdges::Unread, 3.0);
    let (edges, _) = completed(
        &[one(), (&other, GroupEdges::Unread, 3.0)],
        Some(seen.clone()),
    );
    assert_eq!(edges, [GroupEdges::Unread, GroupEdges::Unread]);

    let own: [(u32, &[i64]); 1] = [(58, &[18])];
    let stated = GroupEdges::state(1, [18]);
    let (edges, _) = completed(&[one(), (&own, stated.clone(), 3.0)], Some(seen));
    assert_eq!(edges, [GroupEdges::Unread, stated]);
}

#[test]
fn a_member_whose_readings_name_other_pieces_stays_open() {
    let blends = [17, 18, 19].map(|edge| (edge, Some(3.0)));
    // The clauses of the recipe name the edges of its references, and then
    // another edge with a blend in place of edge 17.
    for (clauses, completes) in [(TIED, true), ([18, 19], false)] {
        let mut operand = member(50, &TIED);
        operand.clause_edge_slots = clauses.to_vec();
        let set = (&ONE_MEMBER[..], GroupEdges::Unread, 3.0);
        let (edges, losses) = completed_of(&[set], Some(found(&blends, &[])), &[operand], &[]);
        let expected = if completes {
            GroupEdges::state(1, TIED).assumed()
        } else {
            GroupEdges::Unread
        };
        assert_eq!(edges, [expected], "{clauses:?}");
        assert_eq!(losses.is_empty(), !completes);
    }
}

#[test]
fn a_new_face_beside_a_rewritten_surface_opens_the_edges_of_its_neighbours() {
    let mut input =
        single_loop_faces(&[(10, &[17, 18]), (11, &[17, 18]), (12, &[19]), (13, &[19])]);
    upright(&mut input, 17, 0.0, [0.0, 4.0]);
    upright(&mut input, 18, 0.0, [6.0, 10.0]);
    // Face 13 has another surface without a row, so it is no read support of
    // the new face 22.
    let output = single_loop_faces(&[
        (10, &[30, 32]),
        (11, &[31, 33]),
        (12, &[34]),
        (13, &[35]),
        (20, &[30, 31]),
        (21, &[32, 33]),
        (22, &[34, 35]),
    ]);
    let mut output = with_ends(output, &[[0.0, 4.0], [6.0, 10.0]]);
    cylinder(&mut output, 20, 3.0);
    cylinder(&mut output, 21, 3.0);
    output.surfaces.push(213);
    for row in &mut output.face_surfaces {
        if row.entity == 13 {
            row.carrier = 213;
        }
    }
    let transition = face_edge_transition(&[20, 21, 22], &[17, 18, 19]);
    let seen = replaced_edges(&transition, &input, &output).expect("read neighbours");
    assert_eq!(
        seen,
        ReplacedEdges {
            open: BTreeSet::from([19]),
            ..found(&[(17, Some(3.0)), (18, Some(3.0))], &[])
        }
    );
    let beside: [(u32, &[i64]); 2] = [(50, &[17, 19]), (54, &[17, 19])];
    for (members, expected) in [
        (&ONE_MEMBER[..], GroupEdges::state(1, TIED).assumed()),
        (&beside[..], GroupEdges::Unread),
    ] {
        let set = (members, GroupEdges::Unread, 3.0);
        let (edges, _) = completed(&[set], Some(seen.clone()));
        assert_eq!(edges, [expected], "{members:?}");
    }
}

#[test]
fn a_replaced_edge_beside_a_new_face_without_all_its_supports_is_not_open() {
    let mut input = single_loop_faces(&[(10, &[17, 18, 19]), (11, &[17, 18]), (13, &[19])]);
    upright(&mut input, 17, 0.0, [0.0, 4.0]);
    upright(&mut input, 18, 0.0, [6.0, 10.0]);
    // The new face 22 lies beside the face 10 of the blends, and the surface
    // of the face 13 on its other side has no row.
    let output = single_loop_faces(&[
        (10, &[30, 32, 34]),
        (11, &[31, 33]),
        (13, &[35]),
        (20, &[30, 31]),
        (21, &[32, 33]),
        (22, &[34, 35]),
    ]);
    let mut output = with_ends(output, &[[0.0, 4.0], [6.0, 10.0]]);
    cylinder(&mut output, 20, 3.0);
    cylinder(&mut output, 21, 3.0);
    output.surfaces.push(213);
    for row in &mut output.face_surfaces {
        if row.entity == 13 {
            row.carrier = 213;
        }
    }
    let transition = face_edge_transition(&[20, 21, 22], &[17, 18, 19]);
    let seen = replaced_edges(&transition, &input, &output).expect("read neighbours");
    assert_eq!(
        seen,
        ReplacedEdges {
            open: BTreeSet::from([19]),
            ..found(&[(17, Some(3.0)), (18, Some(3.0))], &[])
        }
    );
    let (edges, _) = completed(&[tied_set()], Some(seen));
    assert_eq!(edges, [GroupEdges::state(1, TIED).assumed()]);
}

#[test]
fn a_bevel_that_consumes_a_face_replaces_the_edge_of_that_face() {
    // The bevel 20 runs from face 10 to edge 31, the far edge of face 14.
    let output = single_loop_faces(&[(10, &[30]), (12, &[31]), (20, &[30, 31])]);
    let output = beveled(with_ends(output, &[[0.0, 4.0]]));
    let seen = |span: [f64; 2], removed: &[i64]| {
        let mut input = single_loop_faces(&[(10, &[17, 18]), (12, &[31]), (14, &[17, 18, 31])]);
        upright(&mut input, 17, 0.0, span);
        let ends = [0.0, 5.0].map(|x| Point3::new(x, 0.0, 4.0));
        straight(&mut input, 18, ends, Vector3::new(1.0, 0.0, 0.0));
        let mut transition = face_edge_transition(&[20], &TIED);
        transition.topology.faces.deleted = removed.to_vec();
        replaced_edges(&transition, &input, &output).expect("read supports")
    };
    assert_eq!(seen([0.0, 4.0], &[14]), found(&[(17, None)], &[]));
    // The bevel is not beside the edge, or the face is not removed.
    assert_eq!(seen([6.0, 10.0], &[14]), ReplacedEdges::default());
    assert_eq!(seen([0.0, 4.0], &[]), ReplacedEdges::default());
}

/// Edges 17 and 18 on one line. Face 10 bounds both, face 11 bounds edge 17,
/// and face 14 on the surface of face 11 bounds edge 18. The blend 20 of 3 mm
/// runs beside the line over `blend`.
fn divided(second: (f64, [f64; 2]), blend: [f64; 2]) -> [AsmHistoricalTopology; 2] {
    let mut input = single_loop_faces(&[(10, &[17, 18]), (11, &[17]), (14, &[18])]);
    for row in &mut input.face_surfaces {
        if row.entity == 14 {
            row.carrier = 111;
        }
    }
    upright(&mut input, 17, 0.0, [0.0, 4.0]);
    upright(&mut input, 18, second.0, second.1);
    let mut output = output(&[blend]);
    cylinder(&mut output, 20, 3.0);
    [input, output]
}

fn seen_with_removed(
    [input, output]: &[AsmHistoricalTopology; 2],
    removed: &[i64],
) -> ReplacedEdges {
    let mut transition = inserted_faces(output);
    transition.topology.faces.deleted = removed.to_vec();
    replaced_edges(&transition, input, output).expect("read supports")
}

#[test]
fn a_blend_replaces_the_piece_of_its_edge_on_a_consumed_face() {
    let states = divided((0.0, [6.0, 10.0]), [0.0, 10.0]);
    let seen = seen_with_removed(&states, &[14]);
    assert_eq!(seen, found(&[(17, Some(3.0)), (18, Some(3.0))], &[]));
    let set = (&ONE_MEMBER[..], GroupEdges::Unread, 3.0);
    let (edges, losses) = completed(&[set], Some(seen));
    assert_eq!(edges, [GroupEdges::state(1, TIED).assumed()]);
    assert_eq!(losses, [treated_pieces_note(&group(43, &[50]))]);
}

#[test]
fn a_blend_replaces_both_pieces_of_an_edge_between_its_supports() {
    let mut output = output(&[[0.0, 10.0]]);
    cylinder(&mut output, 20, 3.0);
    assert_eq!(
        shown(&stacked(), &output),
        found(&[(17, Some(3.0)), (18, Some(3.0))], &[])
    );
}

#[test]
fn edges_of_one_length_between_other_surfaces_are_no_pieces_of_each_other() {
    // Face 14 keeps a surface of its own and bounds the blend beside edge 18.
    let [mut input, _] = divided((0.0, [6.0, 10.0]), [0.0, 10.0]);
    for row in &mut input.face_surfaces {
        if row.entity == 14 {
            row.carrier = 114;
        }
    }
    let output = single_loop_faces(&[(10, &[30]), (11, &[31]), (14, &[32]), (20, &[30, 31, 32])]);
    let mut output = with_ends(output, &[[0.0, 10.0], [0.0, 10.0]]);
    cylinder(&mut output, 20, 3.0);
    assert_eq!(shown(&input, &output), found(&[], &TIED));
}

#[test]
fn an_edge_that_is_no_whole_piece_beside_the_blend_is_not_replaced() {
    let first = found(&[(17, Some(3.0))], &[]);
    // The blend ends before the piece, or within it.
    for end in [5.0, 8.0] {
        let states = divided((0.0, [6.0, 10.0]), [0.0, end]);
        assert_eq!(seen_with_removed(&states, &[14]), first, "{end}");
    }
    // The second edge lies on a parallel line.
    let states = divided((0.5, [6.0, 10.0]), [0.0, 10.0]);
    assert_eq!(seen_with_removed(&states, &[14]), first);
    // The face of the second edge stays away from the blend.
    let states = divided((0.0, [6.0, 10.0]), [0.0, 10.0]);
    assert_eq!(seen_with_removed(&states, &[]), first);
    // The face of the second edge has another surface.
    let [mut input, output] = divided((0.0, [6.0, 10.0]), [0.0, 10.0]);
    for row in &mut input.face_surfaces {
        if row.entity == 14 {
            row.carrier = 114;
        }
    }
    assert_eq!(seen_with_removed(&[input, output], &[14]), first);
}

#[test]
fn two_members_state_one_edge_where_its_faces_are_the_only_ones_with_their_names() {
    let seen = shown(&stacked(), &two_blends());
    let members: [(u32, &[i64]); 3] = [(50, &TIED), (54, &[19]), (58, &[19])];
    let set = || (&members[..], GroupEdges::Unread, 3.0);
    let read = |operands: &[DesignEdgeOperand]| {
        let (edges, _) = completed_of(&[set()], Some(seen.clone()), operands, &[]);
        edges
    };
    let mut operands = [
        member(50, &TIED),
        member(54, &[19]),
        member_with_four_faces_at_an_end(58, 19),
    ];
    assert_eq!(
        read(&operands),
        [GroupEdges::state(1, [17, 18, 19]).assumed()]
    );
    // One Design reference of the second name of the last member joins another
    // face.
    let name = |faces: &[&[i64]]| {
        faces
            .iter()
            .map(|faces| recipe_operand_reference(2, "side", 7, faces))
            .collect::<Vec<_>>()
    };
    for (faces, completes) in [
        ([&[11][..], &[11][..]], true),
        ([&[11][..], &[11, 12][..]], false),
    ] {
        let mut references = vec![recipe_operand_reference(1, "top", 7, &[10])];
        references.extend(name(&faces));
        operands[2].recipe_references = references;
        let expected = if completes {
            GroupEdges::state(1, [17, 18, 19]).assumed()
        } else {
            GroupEdges::Unread
        };
        assert_eq!(read(&operands), [expected]);
    }
    operands[2].recipe_references.clear();
    // A second face has the first name of the last member.
    operands[2].recipe_reference_contexts[0]
        .preceding_faces
        .push(cadmpeg_ir::ids::FaceId::mint("f3d:brep:entity#12").expect("identity grammar"));
    assert_eq!(read(&operands), [GroupEdges::Unread]);
}

#[test]
fn a_divided_edge_and_an_edge_that_two_members_name_complete_one_set() {
    // The blend 20 replaces both pieces, one of them on a consumed face. The
    // members 54 and 58 named the pieces of edge 19, which is one edge now.
    let states = divided((0.0, [6.0, 10.0]), [0.0, 10.0]);
    let seen = seen_with_removed(&states, &[14]);
    let operands = [
        member_with_four_faces_at_an_end(54, 19),
        member(50, &TIED),
        member(58, &[19]),
    ];
    let members: [(u32, &[i64]); 3] = [(54, &[19]), (50, &TIED), (58, &[19])];
    let stated = GroupEdges::State {
        state_id: 1,
        slots: vec![19],
        unresolved: vec!["f3d:Design/BulkStream.dat:edge-operand#50".into()],
        inferred: false,
    };
    let (edges, losses) = completed_of(&[(&members, stated, 3.0)], Some(seen), &operands, &[]);
    assert_eq!(edges, [GroupEdges::state(1, [19, 17, 18]).assumed()]);
    assert_eq!(losses, [treated_pieces_note(&group(43, &[54, 50, 58]))]);
}

/// The edge `edge` with the unit `tangent` at its middle on the circle of 5 mm
/// about z, and with the axis of the circle where `has_axis`.
fn arc(topology: &mut AsmHistoricalTopology, edge: i64, tangent: Vector3, has_axis: bool) {
    topology.edges.push(edge);
    topology
        .edge_curves
        .push(AsmHistoricalOptionalCarrierBinding {
            entity: edge,
            carrier: Some(100 + edge),
        });
    if has_axis {
        topology.curve_axes.push(AsmHistoricalCurveAxis {
            curve: 100 + edge,
            origin: Point3::new(0.0, 0.0, 0.0),
            direction: z(),
        });
    }
    let middle = Point3::new(5.0, 0.0, 0.0);
    topology
        .edge_samples
        .push(edge_sample(edge, middle, Some(tangent)));
}

/// The step that bevels the arcs 17 and 18 of one circle with the cones 20 and
/// 21. The curve 19 without an axis ends at arc 17, and the axis of cone 20
/// lies at `x`.
fn bevels_of_arcs(x: f64) -> ReplacedEdges {
    let y = Vector3::new(0.0, 1.0, 0.0);
    let mut input =
        single_loop_faces(&[(10, &[17, 19]), (11, &[17, 19]), (12, &[18]), (13, &[18])]);
    arc(&mut input, 17, y, true);
    arc(&mut input, 18, y, true);
    arc(&mut input, 19, z(), false);
    let mut output = single_loop_faces(&[
        (10, &[30]),
        (11, &[31]),
        (12, &[32]),
        (13, &[33]),
        (20, &[30, 31]),
        (21, &[32, 33]),
    ]);
    for (surface, x) in [(120, x), (121, 0.0)] {
        output.surface_cones.push(AsmHistoricalCone {
            surface,
            apex: Point3::new(x, 0.0, 6.0),
            axis: z(),
            half_angle: std::f64::consts::FRAC_PI_4,
        });
    }
    let transition = face_edge_transition(&[20, 21], &[17, 18, 19]);
    replaced_edges(&transition, &input, &output).expect("read supports")
}

#[test]
fn a_cone_replaces_the_arc_about_its_axis() {
    let seen = bevels_of_arcs(0.0);
    assert_eq!(
        seen,
        ReplacedEdges {
            crossed: BTreeSet::from([19]),
            ..found(&[(17, None), (18, None)], &[])
        }
    );
    let set = (&ONE_MEMBER[..], GroupEdges::Unread, 3.0);
    let (edges, losses) = completed(&[set], Some(seen));
    assert_eq!(edges, [GroupEdges::state(1, TIED).assumed()]);
    assert_eq!(losses, [treated_pieces_note(&group(43, &[50]))]);
}

#[test]
fn a_cone_about_another_axis_shows_nothing_of_its_edges() {
    let seen = bevels_of_arcs(0.5);
    assert_eq!(seen, found(&[(18, None)], &[]));
    let set = (&ONE_MEMBER[..], GroupEdges::Unread, 3.0);
    let (edges, losses) = completed(&[set], Some(seen));
    assert_eq!(edges, [GroupEdges::Unread]);
    assert!(losses.is_empty());
}
