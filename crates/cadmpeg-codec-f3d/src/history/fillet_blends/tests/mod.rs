// SPDX-License-Identifier: Apache-2.0

use super::{group_edges, transition_blends, Blend, Candidate, Found};
use crate::design::edge_resolve::group_edges::Treatment;
use crate::history_records::{
    AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalCurveAxis,
    AsmHistoricalCylinder, AsmHistoricalOptionalCarrierBinding, AsmHistoricalPlane,
    AsmHistoricalRelation, AsmHistoricalSurfaceRadius, AsmHistoricalTopology,
};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::test_support::history::face_edge_transition;
use crate::test_support::history::history_scope;
use crate::test_support::history::single_loop_faces;
use crate::test_support::history::{edge_sample, operand_group_wire};
use crate::test_support::treatments::historical_slots;
use crate::test_support::treatments::{self, Definition, EdgeSelection, FilletGroup, RadiusSpec};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::math::{Point3, Vector3};
const SCOPE_ID: &str = "f3d:Design/BulkStream.dat:scope#42";
const GROUP_ID: &str = "f3d:Design/BulkStream.dat:group#43";
/// A blend whose supports share its edge.
fn proven(radius: f64, edge: i64) -> Blend {
    Blend {
        radius,
        edge,
        found: Found::Shared,
    }
}
fn z() -> Vector3 {
    Vector3::new(0.0, 0.0, 1.0)
}
fn y() -> Vector3 {
    Vector3::new(0.0, 1.0, 0.0)
}
/// A straight edge with its axis row and midpoint tangent along `direction`.
fn line(topology: &mut AsmHistoricalTopology, edge: i64, direction: Vector3) {
    topology.edges.push(edge);
    topology
        .edge_curves
        .push(AsmHistoricalOptionalCarrierBinding {
            entity: edge,
            carrier: Some(100 + edge),
        });
    topology.curve_axes.push(AsmHistoricalCurveAxis {
        curve: 100 + edge,
        origin: Point3::new(0.0, 0.0, 0.0),
        direction,
    });
    topology.edge_samples.push(edge_sample(
        edge,
        Point3::new(0.0, 0.0, 0.0),
        Some(direction),
    ));
}
/// Faces 10 and 11 meet at edge 17 along z; face 12 caps both at edge 18
/// along y and edge 19 along y.
fn input(edge_17: Vector3) -> AsmHistoricalTopology {
    let mut topology = single_loop_faces(&[(10, &[17, 18]), (11, &[17, 19]), (12, &[18, 19])]);
    line(&mut topology, 17, edge_17);
    line(&mut topology, 18, y());
    line(&mut topology, 19, y());
    topology
}
/// Give `surface` the cylinder and radius rows of one blend.
fn blend_cylinder(
    topology: &mut AsmHistoricalTopology,
    surface: i64,
    origin: Point3,
    axis: Vector3,
    radius: f64,
) {
    topology.surface_cylinders.push(AsmHistoricalCylinder {
        surface,
        origin,
        axis,
        radius,
    });
    topology
        .surface_radii
        .push(AsmHistoricalSurfaceRadius { surface, radius });
}
/// The fillet of edge 17: blend face 20 meets faces 10, 11, and 12.
fn output() -> AsmHistoricalTopology {
    let mut topology =
        single_loop_faces(&[(10, &[30]), (11, &[31]), (12, &[32]), (20, &[30, 31, 32])]);
    blend_cylinder(&mut topology, 120, Point3::new(3.0, 3.0, 0.0), z(), 3.0);
    topology
}
fn blends(input: &AsmHistoricalTopology, output: &AsmHistoricalTopology) -> Option<Vec<Blend>> {
    transition_blends(&face_edge_transition(&[20], &[17, 18, 19]), input, output)
}
#[test]
fn a_blend_replaces_the_deleted_edge_along_its_spine() {
    assert_eq!(blends(&input(z()), &output()), Some(vec![proven(3.0, 17)]));
}
fn x() -> Vector3 {
    Vector3::new(1.0, 0.0, 0.0)
}
/// A straight edge through `at`, with its axis row and midpoint tangent along
/// `direction`.
fn line_at(topology: &mut AsmHistoricalTopology, edge: i64, at: Point3, direction: Vector3) {
    line(topology, edge, direction);
    topology.curve_axes.last_mut().unwrap().origin = at;
    topology.edge_samples.last_mut().unwrap().interior = at;
}
fn plane(topology: &mut AsmHistoricalTopology, surface: i64, origin: Point3, normal: Vector3) {
    topology.surface_planes.push(AsmHistoricalPlane {
        surface,
        origin,
        normal,
    });
}
/// A plate whose top face 10 (z = 0) meets the side face 11 (y = 0) of a rib
/// at edge 17. Rib side 11 meets rib top 12 (z = 0.5) at edge 18. Both edges
/// run along x; edges 19 and 20 cross it.
fn rib() -> AsmHistoricalTopology {
    let mut topology = single_loop_faces(&[(10, &[17, 19]), (11, &[17, 18]), (12, &[18, 20])]);
    line_at(&mut topology, 17, Point3::new(1.0, 0.0, 0.0), x());
    line_at(&mut topology, 18, Point3::new(1.0, 0.0, 0.5), x());
    line_at(&mut topology, 19, Point3::new(0.0, -2.0, 0.0), y());
    line_at(&mut topology, 20, Point3::new(0.0, 0.5, 0.5), y());
    plane(&mut topology, 110, Point3::new(0.0, 0.0, 0.0), z());
    plane(&mut topology, 111, Point3::new(0.0, 0.0, 0.0), y());
    plane(&mut topology, 112, Point3::new(0.0, 0.0, 0.5), z());
    topology
}
/// The fillet of edge 17 at radius 1, taller than the rib: blend face 20
/// touches plate top 10, passes through edge 18, and consumes rib side 11.
/// Its boundary edges 30 and 31 span x = 1 to 1.5.
fn rib_fillet() -> AsmHistoricalTopology {
    let mut topology = single_loop_faces(&[(10, &[30]), (12, &[31]), (20, &[30, 31])]);
    let centre = Point3::new(0.0, -(0.75_f64.sqrt()), 1.0);
    blend_cylinder(&mut topology, 120, centre, x(), 1.0);
    for (edge, position) in [(30, 1.0), (31, 1.5)] {
        let interior = Point3::new(position, centre.y, 0.0);
        topology
            .edge_samples
            .push(edge_sample(edge, interior, Some(x())));
    }
    topology
}
fn rib_blends(input: &AsmHistoricalTopology, output: &AsmHistoricalTopology) -> Option<Vec<Blend>> {
    transition_blends(&face_edge_transition(&[20], &[17, 18, 21]), input, output)
}
/// The blend of `rib_fillet()` that reads the best-ranked deleted one of
/// `candidates`, each an edge with its link and deletion status, in rank
/// order.
fn rib_reading(candidates: &[(i64, bool, bool)]) -> Vec<Blend> {
    let candidates = candidates
        .iter()
        .map(|(edge, linked, deleted)| Candidate {
            edge: *edge,
            linked: *linked,
            deleted: *deleted,
        })
        .collect::<Vec<_>>();
    let edge = candidates
        .iter()
        .find(|candidate| candidate.deleted)
        .unwrap()
        .edge;
    vec![Blend {
        radius: 1.0,
        edge,
        found: Found::Inferred { candidates },
    }]
}
/// Add edge `edge` to the loop of `face`.
fn add_coedge(topology: &mut AsmHistoricalTopology, face: i64, edge: i64) {
    let coedge = 10_000 * face + edge;
    topology
        .loop_coedges
        .iter_mut()
        .find(|relation| relation.owner_ref == 1_000 + face)
        .unwrap()
        .member_refs
        .push(coedge);
    topology.coedge_topology.push(AsmHistoricalCoedge {
        coedge,
        owner_loop: 1_000 + face,
        edge,
        next: coedge,
        previous: coedge,
        radial_next: coedge,
    });
}
/// A point of rib top 12 on the cylinder of `rib_fillet()`.
fn on_rib_top() -> Point3 {
    Point3::new(1.0, -(3.0_f64.sqrt()), 0.5)
}
/// A point of plate top 10 on the cylinder of `rib_fillet()`.
fn on_plate_top() -> Point3 {
    Point3::new(1.0, -(0.75_f64.sqrt()), 0.0)
}
/// `rib()` with edge 21 through `at` along x between face `on` and face 13,
/// which the fillet removes. When `beside` gives a face and a point, face 13
/// also meets that face at edge 22 through the point along x.
fn rib_with_edge_21(at: Point3, on: i64, beside: Option<(i64, Point3)>) -> AsmHistoricalTopology {
    let mut topology = rib();
    add_coedge(&mut topology, on, 21);
    let edges: &[i64] = if beside.is_some() { &[21, 22] } else { &[21] };
    let extra = single_loop_faces(&[(13, edges)]);
    topology.faces.extend(extra.faces);
    topology.surfaces.extend(extra.surfaces);
    topology.face_surfaces.extend(extra.face_surfaces);
    topology.face_loops.extend(extra.face_loops);
    topology.loop_coedges.extend(extra.loop_coedges);
    topology.coedge_topology.extend(extra.coedge_topology);
    line_at(&mut topology, 21, at, x());
    if let Some((face, point)) = beside {
        add_coedge(&mut topology, face, 22);
        line_at(&mut topology, 22, point, x());
    }
    topology
}
#[test]
fn a_cylinder_blend_ranks_a_candidate_that_its_other_support_does_not_reach_last() {
    let nearer = || Point3::new(1.0, -0.5, 0.0);
    let mut unlinked = vec![
        (
            "face 13 meets no other support",
            rib_with_edge_21(nearer(), 10, None),
        ),
        (
            "face 13 meets rib top 12 away from the cylinder",
            rib_with_edge_21(nearer(), 10, Some((12, Point3::new(1.0, 3.0, 0.5)))),
        ),
        (
            "face 13 meets rib top 12 beyond the blend's extent",
            rib_with_edge_21(
                nearer(),
                10,
                Some((12, Point3::new(3.0, -(3.0_f64.sqrt()), 0.5))),
            ),
        ),
        (
            "face 13 meets only plate top 10, which owns edge 21",
            rib_with_edge_21(nearer(), 10, Some((10, on_plate_top()))),
        ),
    ];
    let mut across = rib_with_edge_21(nearer(), 10, Some((12, on_rib_top())));
    across.curve_axes.retain(|row| row.curve != 122);
    across
        .edge_samples
        .iter_mut()
        .find(|row| row.edge == 22)
        .unwrap()
        .tangent = Some(y());
    unlinked.push((
        "edge 22 between face 13 and rib top 12 crosses the axis",
        across,
    ));
    for (case, input) in &unlinked {
        assert_eq!(
            rib_blends(input, &rib_fillet()),
            Some(rib_reading(&[(17, true, true), (21, false, true)])),
            "edge 21 lies nearer the axis, but {case}"
        );
    }
    let (_, mut alone) = unlinked.swap_remove(0);
    alone.edge_samples[0].interior = Point3::new(2.0, 0.0, 0.0);
    assert_eq!(
        rib_blends(&alone, &rib_fillet()),
        Some(rib_reading(&[(21, false, true)])),
        "edge 17 lies outside the blend's extent"
    );
    let persisting = rib_with_edge_21(nearer(), 10, Some((12, on_rib_top())));
    let mut result_13 = rib_fillet();
    let extra = single_loop_faces(&[(13, &[32])]);
    result_13.faces.extend(extra.faces);
    result_13.surfaces.extend(extra.surfaces);
    result_13.face_surfaces.extend(extra.face_surfaces);
    result_13.face_loops.extend(extra.face_loops);
    result_13.loop_coedges.extend(extra.loop_coedges);
    result_13.coedge_topology.extend(extra.coedge_topology);
    assert_eq!(
        rib_blends(&persisting, &result_13),
        Some(rib_reading(&[(17, true, true), (21, false, true)])),
        "face 13 persists"
    );
}
#[test]
fn a_blend_radius_that_is_not_finite_and_positive_states_nothing() {
    for radius in [f64::NAN, f64::INFINITY, 0.0, -3.0] {
        let mut unusable = output();
        unusable.surface_radii[0].radius = radius;
        assert_eq!(blends(&input(z()), &unusable), None, "radius {radius}");
    }
}
/// Renames loop slot `from` to `to` in `topology`.
fn rename_loop(topology: &mut AsmHistoricalTopology, from: i64, to: i64) {
    for relation in &mut topology.face_loops {
        for member in &mut relation.member_refs {
            if *member == from {
                *member = to;
            }
        }
    }
    for relation in &mut topology.loop_coedges {
        if relation.owner_ref == from {
            relation.owner_ref = to;
        }
    }
    for coedge in &mut topology.coedge_topology {
        if coedge.owner_loop == from {
            coedge.owner_loop = to;
        }
    }
}
/// Blend face 20 meets faces 10, 12, and a new face 14 on carrier 111 that owns
/// `loops_14`. In the input, faces 10 and 11 meet at edge 17 and faces 10 and
/// 13 at edge 16, both along z; face 11 is on carrier 111 and face 13 on
/// `carrier_13`. Face 11 is removed, and face 13 persists with loop 1113 when
/// `keep_13`. A removed face 15 on carrier 111 that owns `loops_15` joins the
/// input when they are given.
fn new_support(
    keep_13: bool,
    carrier_13: i64,
    loops_14: &[i64],
    loops_15: Option<&[i64]>,
) -> Option<Vec<Blend>> {
    let mut input = single_loop_faces(&[
        (10, &[16, 17, 18]),
        (11, &[17, 19]),
        (12, &[18, 19]),
        (13, &[16]),
    ]);
    line(&mut input, 16, z());
    line(&mut input, 17, z());
    line(&mut input, 18, y());
    line(&mut input, 19, y());
    if let Some(loops_15) = loops_15 {
        let face_15 = single_loop_faces(&[(15, &[])]);
        input.faces.extend(face_15.faces);
        input.surfaces.extend(face_15.surfaces);
        input.face_surfaces.extend(face_15.face_surfaces);
        input.face_loops.push(AsmHistoricalRelation {
            owner_ref: 15,
            member_refs: loops_15.to_vec(),
        });
        input.loop_coedges.extend(face_15.loop_coedges);
        for loop_slot in loops_15 {
            if !input
                .loop_coedges
                .iter()
                .any(|relation| relation.owner_ref == *loop_slot)
            {
                input.loop_coedges.push(AsmHistoricalRelation {
                    owner_ref: *loop_slot,
                    member_refs: Vec::new(),
                });
            }
        }
    }
    for binding in &mut input.face_surfaces {
        match binding.entity {
            13 => binding.carrier = carrier_13,
            15 => binding.carrier = 111,
            _ => {}
        }
    }
    let mut output =
        single_loop_faces(&[(10, &[30]), (14, &[31]), (12, &[32]), (20, &[30, 31, 32])]);
    for binding in &mut output.face_surfaces {
        if binding.entity == 14 {
            binding.carrier = 111;
        }
    }
    rename_loop(&mut output, 1_014, loops_14[0]);
    for relation in &mut output.face_loops {
        if relation.owner_ref == 14 {
            relation.member_refs = loops_14.to_vec();
        }
    }
    for extra in &loops_14[1..] {
        output.loop_coedges.push(AsmHistoricalRelation {
            owner_ref: *extra,
            member_refs: Vec::new(),
        });
    }
    if keep_13 {
        output.faces.push(13);
        output.face_surfaces.push(AsmHistoricalCarrierBinding {
            entity: 13,
            carrier: carrier_13,
        });
        output.face_loops.push(AsmHistoricalRelation {
            owner_ref: 13,
            member_refs: vec![1_113],
        });
        output.loop_coedges.push(AsmHistoricalRelation {
            owner_ref: 1_113,
            member_refs: Vec::new(),
        });
    }
    let original = self::output();
    output.surface_cylinders = original.surface_cylinders;
    output.surface_radii = original.surface_radii;
    transition_blends(
        &face_edge_transition(&[20], &[16, 17, 18, 19]),
        &input,
        &output,
    )
}
#[test]
fn a_replaced_support_stands_for_the_removed_face_whose_loop_it_keeps() {
    for keep_13 in [true, false] {
        assert_eq!(
            new_support(keep_13, 111, &[1_011], None),
            Some(vec![proven(3.0, 17)]),
            "keep_13 {keep_13}"
        );
    }
}
#[test]
fn a_new_face_with_a_loop_from_any_other_source_stands_for_no_face() {
    assert_eq!(
        new_support(true, 111, &[1_011, 1_013], None),
        None,
        "persisting 13"
    );
    assert_eq!(
        new_support(false, 113, &[1_011, 1_013], Some(&[1_015])),
        None,
        "13 on another carrier"
    );
    assert_eq!(
        new_support(false, 111, &[1_013, 1_011], Some(&[1_015, 1_011])),
        None,
        "loop 1011 owned by 11 and 15"
    );
}
#[test]
fn two_blends_that_replace_one_edge_state_nothing() {
    let mut output = output();
    output.faces.push(21);
    output.surfaces.push(121);
    output.face_surfaces.push(AsmHistoricalCarrierBinding {
        entity: 21,
        carrier: 121,
    });
    output.face_loops.push(AsmHistoricalRelation {
        owner_ref: 21,
        member_refs: vec![1_021],
    });
    output.loop_coedges.push(AsmHistoricalRelation {
        owner_ref: 1_021,
        member_refs: vec![210_030, 210_031],
    });
    for (coedge, edge) in [(210_030, 30), (210_031, 31)] {
        output.coedge_topology.push(AsmHistoricalCoedge {
            coedge,
            owner_loop: 1_021,
            edge,
            next: coedge,
            previous: coedge,
            radial_next: coedge,
        });
    }
    blend_cylinder(&mut output, 121, Point3::new(3.0, 3.0, 0.0), z(), 3.0);
    assert_eq!(
        transition_blends(
            &face_edge_transition(&[20, 21], &[17, 18, 19]),
            &input(z()),
            &output
        ),
        None
    );
}
#[test]
fn each_blend_belongs_to_the_one_group_of_its_radius() {
    let blends = [
        proven(3.0, 9),
        proven(2.0, 7),
        proven(3.000_000_000_000_000_4, 8),
    ];
    assert_eq!(
        group_edges(&[Some(3.0), Some(2.0), None], &blends),
        Some(vec![vec![8, 9], vec![7], Vec::new()])
    );
    assert_eq!(group_edges(&[Some(3.0), Some(3.0)], &blends[..1]), None);
    assert_eq!(group_edges(&[Some(2.0), None], &blends[..1]), None);
    assert_eq!(group_edges(&[Some(3.000_01)], &blends[..1]), None);
}
fn scope(record_index: u32) -> DesignParameterScope {
    history_scope(
        SCOPE_ID,
        DesignFeatureKind::Fillet,
        record_index,
        Some(2),
        Some(1),
    )
}
fn group(scope_record_index: u32, members: &[u32]) -> DesignConstructionOperandGroup {
    let mut wire = operand_group_wire(GROUP_ID, scope_record_index, members);
    wire["class_tag"] = "325".into();
    wire["role"] = 34_359_738_368_u64.into();
    wire["paired_class_tag"] = "258".into();
    json::from_value(wire).unwrap()
}
fn fillet(edges: EdgeSelection, radius: RadiusSpec) -> Definition {
    Definition::Fillet {
        groups: vec![FilletGroup { edges, radius }],
    }
}
fn three_mm() -> RadiusSpec {
    RadiusSpec::Constant {
        radius: cadmpeg_ir::scalar::PositiveLength::new(3.0).unwrap(),
    }
}
fn native() -> EdgeSelection {
    EdgeSelection::Native(GROUP_ID.into())
}
/// The fixture history under `id`, with `output` as its state-2 topology.
fn named_history(id: &str, output: AsmHistoricalTopology) -> crate::history_records::AsmHistory {
    history_between(id, input(z()), output)
}
/// The fixture history under `id` from state 1 with `input` to state 2 with
/// `output`.
fn history_between(
    id: &str,
    input: AsmHistoricalTopology,
    output: AsmHistoricalTopology,
) -> crate::history_records::AsmHistory {
    let state = |state_id: i64, topology: AsmHistoricalTopology, next_ref| {
        let versions = topology
            .faces
            .iter()
            .chain(&topology.edges)
            .map(|&entity_ref| crate::history_records::AsmEntityVersion {
                entity_ref,
                record_ref: 1,
            })
            .collect();
        (
            crate::history_records::AsmDeltaState {
                id: format!("history:state#{state_id}"),
                parent: "history".into(),
                byte_offset: 0,
                state_id,
                version_flag: 1,
                state_flag: 0,
                previous_ref: None,
                next_ref,
                node_index: state_id,
                partner_ref: None,
                owner_ref: 0,
                bulletin_boards: Vec::new(),
                records: Vec::new(),
                transition: None,
            },
            Some(topology),
            versions,
        )
    };
    crate::test_support::history::history(
        id.into(),
        0,
        None,
        false,
        vec![state(2, output, Some(1)), state(1, input, None)],
    )
}
/// The edges of the fixture fillet whose scope has no bound history, after
/// binding from `histories`, and the bindings.
fn bind_unbound(
    histories: &mut [crate::history_records::AsmHistory],
) -> (EdgeSelection, super::TreatmentBlendBindings) {
    bind_unbound_fillet(fillet(native(), three_mm()), histories)
}
/// The edges of the fixture feature with `definition` whose scope has no
/// bound history, after binding from `histories`, and the bindings.
fn bind_unbound_fillet(
    definition: Definition,
    histories: &mut [crate::history_records::AsmHistory],
) -> (EdgeSelection, super::TreatmentBlendBindings) {
    let feature = FeatureId::mint("f3d:test:feature#42").expect("identity grammar");
    let scope = scope(42);
    let groups = [group(42, &[7])];
    let mut treatment = Treatment {
        scope: &scope,
        sets: treatments::sets(&definition, &feature, &scope, &groups),
        feature: feature.clone(),
        fillet: true,
    };
    let bindings = super::bind_treatment_edges(
        std::slice::from_mut(&mut treatment),
        histories,
        &std::collections::HashMap::new(),
    );
    let mut definition = definition;
    treatments::write(&mut definition, &feature, treatment.sets);
    let Definition::Fillet { groups } = definition else {
        panic!("expected a fillet");
    };
    (groups[0].edges.clone(), bindings)
}
#[test]
fn an_unbound_fillet_takes_the_one_history_in_which_its_edges_resolve() {
    // The second history holds the same state pair, but its transition adds
    // no blend, so only the first resolves the fillet's edges.
    let (edges, bindings) = bind_unbound(&mut [
        named_history("f3d:history", output()),
        named_history("f3d:other-history", input(z())),
    ]);
    assert_eq!(historical_slots(&edges), ["17"]);
    assert_eq!(
        bindings.inferred_scope_histories,
        [(SCOPE_ID.to_owned(), "f3d:history".to_owned())]
    );
    assert!(bindings.notes.iter().any(|note| {
        note.code == crate::loss::F3dLossCode::HistoricalEdgeHistoryInferred.kind()
    }));
    // When both histories resolve the edges, neither is taken.
    let (edges, bindings) = bind_unbound(&mut [
        named_history("f3d:history", output()),
        named_history("f3d:other-history", output()),
    ]);
    assert_eq!(edges, native());
    assert!(bindings.inferred_scope_histories.is_empty());
}
mod covering;
