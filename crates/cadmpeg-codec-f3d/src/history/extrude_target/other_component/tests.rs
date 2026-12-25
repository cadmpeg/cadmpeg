// SPDX-License-Identifier: Apache-2.0
use super::{bind, withdraw, Inputs, LimitFaces, Withdrawn};
use crate::design::decode::operands::limit_places::{LimitPlace, LimitPlaces};
use crate::design::extrude_travel::{TravelEnd, TravelSides};
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::history::extrude_target::tests::{add_plane, fixture, state};
use crate::history_records::{
    AsmHistoricalFaceSample, AsmHistoricalTopology, AsmHistory, HistoricalFaceSurface,
};
use crate::records::feature::extrude::limit_face::DesignOccurrencePlace;
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::scope::DesignFeatureKind;
use crate::records::recipes::{DesignComponentBodyContext, DesignComponentNamingSpace};
use crate::records::sketch_placement::SketchPlacementMatrix;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::face::DesignFaceOperand;
use crate::test_support::extrusion::{extrusion, travel};
use crate::test_support::history::{
    bounded_face_member, changed_boundary_operand, face_name_tag, history_scope,
    operand_group_wire, tetrahedron_topology, two_scope_timeline,
};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::math::{Point3, Vector3};
use std::collections::HashMap;

const STREAM: &str = "f3d:Design/BulkStream.dat";
const GROUP: &str = "f3d:Design/BulkStream.dat:design-construction-operand-group#100";
const OWN: &str = "11111111-1111-1111-1111-111111111111";
const TARGET: &str = "22222222-2222-2222-2222-222222222222";
/// The feature of the other component, and the Extrude.
const SOURCE_RECORD: u32 = 10;
const EXTRUDE_RECORD: u32 = 42;

fn history_id(source: &str) -> String {
    format!("f3d:Design/Breps.BlobParts/BREP.{source}.smbh:asm-history#0")
}

fn history(source: &str, states: Vec<crate::test_support::history::State>) -> AsmHistory {
    crate::test_support::history::history(history_id(source), 0, None, false, states)
}

/// The recipe names face 100, in the plane z = 0, and no face boundary holds
/// all of its nodes.
fn other_component() -> AsmHistory {
    other_component_with(None)
}

/// [`other_component`], where a further face 104 in the plane z = `twin` has
/// the name of face 100 also.
fn other_component_with(twin: Option<f64>) -> AsmHistory {
    let mut topology = tetrahedron_topology();
    topology.faces.clear();
    topology.surfaces.clear();
    let mut samples = Vec::new();
    let named = (0..).zip([0.0, 4.0, 5.0, 6.0]);
    let faces = named.map(|(ordinal, z)| (100 + ordinal, ordinal, z));
    for (face, ordinal, z) in faces.chain(twin.map(|z| (104, 0, z))) {
        add_plane(&mut topology, face, z);
        topology.persistent_subentity_tags.push(face_name_tag(
            face,
            &format!("face{ordinal}"),
            &[ordinal],
        ));
        let plane = PlaneSurface::try_new(
            Point3::new(0.0, 0.0, z),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap();
        samples.push(AsmHistoricalFaceSample {
            face,
            surface: HistoricalFaceSurface::Plane(plane),
            reversed: true,
        });
    }
    topology.face_samples = samples.into();
    history(
        "a",
        vec![
            state(3, topology),
            state(2, AsmHistoricalTopology::default()),
        ],
    )
}

/// The Extrude makes a cap in the plane z = `cap`.
fn own_component(cap: f64) -> AsmHistory {
    let mut after = AsmHistoricalTopology::default();
    add_plane(&mut after, 500, 0.0);
    add_plane(&mut after, 501, cap);
    history(
        "b",
        vec![state(2, after), state(1, AsmHistoricalTopology::default())],
    )
}

fn naming_space(record: u64, context: &str, source: &str) -> DesignComponentNamingSpace {
    DesignComponentNamingSpace {
        id: format!("{STREAM}:component-naming-space#{record}"),
        byte_offset: 0,
        component_record_index: record,
        context_uuid: format!("{record:08}-3333-3333-3333-333333333333")
            .try_into()
            .unwrap(),
        context_uuid_offset: 0,
        name: None,
        name_offset: None,
        body_context: Some(DesignComponentBodyContext {
            uuid: context.to_owned().try_into().unwrap(),
            uuid_offset: 0,
            blob_names: vec![format!("BREP.{source}.smbh")],
        }),
    }
}

/// The component `context`, `z` centimetres above the root component.
fn place(context: &str, z: f64) -> LimitPlace {
    let mut rows = SketchPlacementMatrix::IDENTITY.rows();
    rows[2][3] = z;
    LimitPlace {
        context: context.to_owned().try_into().unwrap(),
        place: DesignOccurrencePlace {
            keys: vec![context.to_owned().try_into().unwrap()],
            placement: rows.try_into().unwrap(),
        },
    }
}

fn operand() -> DesignFaceOperand {
    let recipe = changed_boundary_operand();
    let mut operand = bounded_face_member(100, 110, 0);
    operand.recipe_prefix_bytes = recipe.recipe_prefix_bytes;
    operand.recipe_references = recipe.recipe_references;
    operand.recipe_program = recipe.recipe_program;
    operand.recipe_nodes = recipe.recipe_nodes;
    for reference in &mut operand.recipe_references {
        reference.candidate_faces.clear();
    }
    operand.resolved_active_face = Some(crate::ids::brep_face_id(501));
    operand
}

/// Bind the Extrude to the face in [`other_component`], where its history is
/// [`own_component`].
fn run(operand: &mut DesignFaceOperand, (cap, offset): (f64, f64), order: [u32; 2]) -> LimitFaces {
    run_in(
        &[other_component(), own_component(cap)],
        operand,
        offset,
        order,
    )
}

/// Bind the Extrude, which starts at z = 0 along +Z in a component 1 cm above
/// the root component and ends `offset` from its target, a face of a component
/// 1.7 cm above it.
fn run_in(
    histories: &[AsmHistory],
    operand: &mut DesignFaceOperand,
    offset: f64,
    order: [u32; 2],
) -> LimitFaces {
    run_from(OWN, histories, operand, offset, order)
}

/// [`run_in`], where the first locator names the component `own`.
fn run_from(
    own: &str,
    histories: &[AsmHistory],
    operand: &mut DesignFaceOperand,
    offset: f64,
    order: [u32; 2],
) -> LimitFaces {
    run_withdrawn(own, histories, operand, (offset, order), &Withdrawn::new())
}

/// [`run_from`], where the operand selected the faces `withdrawn` in the
/// occurrence of the Extrude.
fn run_withdrawn(
    own: &str,
    histories: &[AsmHistory],
    operand: &mut DesignFaceOperand,
    (offset, order): (f64, [u32; 2]),
    withdrawn: &Withdrawn,
) -> LimitFaces {
    let sketch = fixture().1;
    let kind = DesignFeatureKind::Extrude;
    let source = format!("{STREAM}:scope#{SOURCE_RECORD}");
    let scope = format!("{STREAM}:scope#{EXTRUDE_RECORD}");
    let scopes = [
        history_scope(&source, kind.clone(), SOURCE_RECORD, Some(3), Some(2)),
        history_scope(&scope, kind, EXTRUDE_RECORD, Some(2), Some(1)),
    ];
    let mut group: DesignConstructionOperandGroup =
        json::from_value(operand_group_wire(GROUP, EXTRUDE_RECORD, &[110])).unwrap();
    group.record_index = 100;
    let end = TravelEnd::Faces {
        group: GROUP.into(),
        offset: Some(offset),
    };
    let extrusion = extrusion(
        &scopes[1],
        ProfileRef::Planar(PlanarProfileRef::Sketch(sketch.id.clone())),
        travel(DesignExtrudeOperation::NewBody, TravelSides::One(end)),
    );
    bind(
        std::slice::from_ref(&extrusion),
        std::slice::from_mut(operand),
        &Inputs {
            sketches: &[sketch],
            groups: &[group],
            places: &HashMap::from([(
                GROUP.to_owned(),
                LimitPlaces {
                    own: place(own, 1.0),
                    target: place(TARGET, 1.7),
                },
            )]),
            withdrawn,
            naming_spaces: &[naming_space(20, TARGET, "a"), naming_space(30, OWN, "b")],
            scopes: &scopes,
            timelines: &[two_scope_timeline(STREAM, order.map(u64::from))],
            histories,
            scope_histories: &HashMap::from([(source, history_id("a")), (scope, history_id("b"))]),
            linear_tolerance: 1.0e-8,
            angular_tolerance: 1.0e-9,
        },
    )
    .unwrap()
}

const AUTHORED: [u32; 2] = [SOURCE_RECORD, EXTRUDE_RECORD];

#[test]
fn a_cap_in_the_plane_of_the_named_face_at_its_stored_placement_confirms_it() {
    for ends in [(7.0, 0.0), (9.0, -2.0), (5.0, 2.0)] {
        let mut operand = operand();
        let faces = run(&mut operand, ends, AUTHORED);
        let [(scope, face)] = faces.as_slice() else {
            panic!("one limit face: {faces:?}");
        };
        assert_eq!(*scope, format!("{STREAM}:scope#{EXTRUDE_RECORD}"));
        assert_eq!((face.group_record_index, face.record_index), (100, 110));
        assert_eq!((face.brep_source.as_str(), face.state_id), ("a.smbh", 3));
        assert_eq!((face.face.slot, face.face.reversed), (100, true));
        assert_eq!(face.target.keys[0].as_str(), TARGET);
        assert!(!face.by_own_name);
        assert_eq!(operand.resolved_active_face, None);
    }
}

/// The outward normal of the face is -Z, and its plane lies at 7.
#[test]
fn a_cap_at_the_offset_against_the_outward_normal_does_not_confirm_the_face() {
    for ends in [(9.0, 2.0), (5.0, -2.0)] {
        let faces = run(&mut operand(), ends, AUTHORED);
        let [(_, face)] = faces.as_slice() else {
            panic!("one limit face: {faces:?}");
        };
        assert_eq!((face.face.slot, face.by_own_name), (100, true), "{ends:?}");
    }
}

#[test]
fn a_named_face_that_no_cap_confirms_is_selected_by_its_own_name() {
    // 17 is the plane of the face in the root component.
    for cap in [6.0, 17.0] {
        let faces = run(&mut operand(), (cap, 0.0), AUTHORED);
        let [(_, face)] = faces.as_slice() else {
            panic!("one limit face: {faces:?}");
        };
        assert_eq!((face.face.slot, face.state_id), (100, 3));
        assert!(face.by_own_name);
    }
}

#[test]
fn a_component_without_a_state_before_the_extrude_gives_no_face() {
    let mut operand = operand();
    let faces = run(&mut operand, (7.0, 0.0), [EXTRUDE_RECORD, SOURCE_RECORD]);
    assert!(faces.is_empty());
    assert!(operand.resolved_active_face.is_some());
}

#[test]
fn a_recipe_that_names_a_face_of_its_own_history_keeps_its_reading() {
    let mut operand = operand();
    operand.recipe_references[0].candidate_faces = vec![crate::ids::brep_face_id(500)];
    let faces = run(&mut operand, (7.0, 0.0), AUTHORED);
    assert!(faces.is_empty());
    assert!(operand.resolved_active_face.is_some());
}

/// The recipe names a face in the history of the Extrude. That is the place of
/// the target only where the target lies in no other occurrence.
#[test]
fn a_face_in_another_occurrence_of_the_same_component_takes_the_place_of_that_one() {
    for (own, own_slots, count) in [(TARGET, &[][..], 1), (OWN, &[500], 0)] {
        let mut operand = operand();
        operand.recipe_references[0].candidate_faces = vec![crate::ids::brep_face_id(500)];
        operand.resolved_face_slots = vec![500];
        let faces = run_from(
            own,
            &[other_component(), own_component(7.0)],
            &mut operand,
            0.0,
            AUTHORED,
        );
        assert_eq!(faces.len(), count, "{own}");
        assert!(faces.iter().all(|(_, face)| !face.by_own_name));
        assert_eq!(operand.resolved_face_slots, own_slots, "{own}");
    }
}

/// No state of the component stands before the Extrude.
#[test]
fn a_face_in_another_occurrence_without_a_state_keeps_no_own_reading() {
    let mut operand = operand();
    operand.resolved_face_slots = vec![500];
    let histories = [other_component(), own_component(7.0)];
    let order = [EXTRUDE_RECORD, SOURCE_RECORD];
    let faces = run_from(TARGET, &histories, &mut operand, 0.0, order);
    assert!(faces.is_empty() && operand.resolved_face_slots.is_empty());
}

/// The target is face 100, 7 mm above the start. Face 104 has the same name.
#[test]
fn only_an_end_cap_tells_two_faces_of_one_name_apart() {
    // The start plane, and a plane beyond the target.
    for twin in [-7.0, 4.0] {
        let histories = [other_component_with(Some(twin)), own_component(7.0)];
        let faces = run_in(&histories, &mut operand(), 0.0, AUTHORED);
        let [(_, face)] = faces.as_slice() else {
            panic!("one limit face: {faces:?}");
        };
        assert_eq!(face.face.slot, 100, "{twin}");
        assert!(!face.by_own_name);
    }
}

/// The Extrude cuts the body between the planes z = 0 and z = 11, updates its
/// upper face and leaves no end cap. Face 104 touches the upper face.
#[test]
fn an_updated_face_of_the_cut_body_confirms_no_target() {
    let mut before = AsmHistoricalTopology::default();
    add_plane(&mut before, 600, 11.0);
    let mut after = before.clone();
    // A piece that the cut splits off the updated face.
    add_plane(&mut after, 601, 11.0);
    let mut after = state(2, after);
    let updated = after
        .2
        .iter_mut()
        .find(|version| version.entity_ref == 600)
        .unwrap();
    updated.record_ref = 1600;
    let own = history("b", vec![after, state(1, before)]);
    let histories = [other_component_with(Some(4.0)), own];
    let faces = run_in(&histories, &mut operand(), 0.0, AUTHORED);
    assert!(
        faces.iter().all(|(_, face)| face.face.slot != 104),
        "{faces:?}"
    );
    assert!(faces.iter().all(|(_, face)| face.by_own_name));
}

/// The history of the Extrude, which holds the faces of [`other_component`] in
/// the state before it and makes a cap in the plane z = `cap`.
fn own_body(cap: f64) -> AsmHistory {
    let other = other_component();
    let before = other.topology(&other.states()[0]).unwrap();
    let mut after = (*before).clone();
    add_plane(&mut after, 501, cap);
    history("b", vec![state(2, after), state(1, (*before).clone())])
}

/// No history has the name that the body context of the component gives, so
/// that name shows no state. The history of the Extrude does.
#[test]
fn a_face_in_another_occurrence_is_read_in_the_state_before_the_extrude() {
    for order in [AUTHORED, [EXTRUDE_RECORD, SOURCE_RECORD]] {
        for (cap, by_own_name) in [(7.0, false), (6.5, true)] {
            let mut operand = operand();
            let faces = run_from(TARGET, &[own_body(cap)], &mut operand, 0.0, order);
            let [(_, face)] = faces.as_slice() else {
                panic!("one limit face: {faces:?}");
            };
            assert_eq!((face.brep_source.as_str(), face.state_id), ("b.smbh", 1));
            assert_eq!((face.face.slot, face.by_own_name), (100, by_own_name));
        }
    }
}

/// The recipe names no face. Face 103 lies 13 mm above the start.
#[test]
fn a_withdrawn_face_without_a_name_stays_the_target_in_the_other_occurrence() {
    for (cap, by_own_name) in [(13.0, false), (6.5, true)] {
        let mut operand = operand();
        for reference in &mut operand.recipe_references {
            reference.token = "gone".into();
        }
        let withdrawn = Withdrawn::from([(operand.id.clone(), 103)]);
        let limit = (0.0, AUTHORED);
        let faces = run_withdrawn(TARGET, &[own_body(cap)], &mut operand, limit, &withdrawn);
        let [(_, face)] = faces.as_slice() else {
            panic!("one limit face: {faces:?}");
        };
        assert_eq!((face.face.slot, face.by_own_name), (103, by_own_name));
    }
}

/// The recipe of the operand names face 3484, with which the cap at 18.5
/// agrees in the occurrence of the Extrude.
#[test]
fn a_group_that_selects_in_another_occurrence_takes_no_target_of_the_own_one() {
    for (own, elsewhere) in [(TARGET, true), (OWN, false)] {
        let (travel, sketch, scope, group, mut operand) = fixture();
        operand.resolved_active_face = Some(crate::ids::brep_face_id(3465));
        let id = operand.id.clone();
        let places = HashMap::from([(
            group.id.clone(),
            LimitPlaces {
                own: place(own, 1.0),
                target: place(TARGET, 1.7),
            },
        )]);
        let groups = [group];
        let operands = std::slice::from_mut(&mut operand);
        let withdrawn = withdraw(operands, &groups, &places);
        assert_eq!(withdrawn.get(&id), elsewhere.then_some(&3465));
        assert_eq!(operands[0].resolved_active_face.is_none(), elsewhere);

        let mut before = AsmHistoricalTopology::default();
        add_plane(&mut before, 3465, 0.0);
        add_plane(&mut before, 3484, 20.0);
        let mut after = before.clone();
        add_plane(&mut after, 394, 18.5);
        let history = crate::test_support::history::history(
            "f3d:history".into(),
            0,
            None,
            false,
            vec![state(22, after), state(6, before)],
        );
        let profile = ProfileRef::Planar(PlanarProfileRef::Sketch(sketch.id.clone()));
        let (targets, losses) = crate::history::extrude_target::bind(
            &[extrusion(&scope, profile, travel)],
            &[sketch],
            &HashMap::new(),
            &mut crate::history::extrude_target::Inputs {
                groups: &groups,
                places: &places,
                operands,
                own_names: &mut Vec::new(),
                histories: &[history],
                scope_histories: &HashMap::new(),
                linear_tolerance: 1.0e-8,
                angular_tolerance: 1.0e-9,
            },
        )
        .unwrap();
        assert_eq!(targets.is_empty(), elsewhere);
        assert!(!elsewhere || losses.is_empty(), "{losses:?}");
        let slots: &[i64] = if elsewhere { &[] } else { &[3484] };
        assert_eq!(operand.resolved_face_slots, slots);
    }
}
