// SPDX-License-Identifier: Apache-2.0
use super::{bind, Inputs, LimitFaces};
use crate::design::decode::operands::limit_places::{LimitPlace, LimitPlaces};
use crate::design::extrude_travel::{TravelEnd, TravelSides};
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::history::extrude_target::tests::{add_plane, state};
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
use cadmpeg_ir::report::loss::LossNote;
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
    let mut topology = tetrahedron_topology();
    topology.faces.clear();
    topology.surfaces.clear();
    let mut samples = Vec::new();
    for (ordinal, z) in (0..).zip([0.0, 4.0, 5.0, 6.0]) {
        let face = 100 + ordinal;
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

/// Bind the Extrude, which works 1 cm above the root component and ends
/// `offset` from its target, a face of a component 1.7 cm above it.
fn run(
    operand: &mut DesignFaceOperand,
    (cap, offset): (f64, f64),
    order: [u32; 2],
) -> (LimitFaces, Vec<LossNote>) {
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
        offset,
    };
    let extrusion = extrusion(
        &scopes[1],
        ProfileRef::Planar(PlanarProfileRef::Native("profile".into())),
        travel(DesignExtrudeOperation::NewBody, TravelSides::One(end)),
    );
    bind(
        std::slice::from_ref(&extrusion),
        std::slice::from_mut(operand),
        &Inputs {
            groups: &[group],
            places: &HashMap::from([(
                GROUP.to_owned(),
                LimitPlaces {
                    own: place(OWN, 1.0),
                    target: place(TARGET, 1.7),
                },
            )]),
            naming_spaces: &[naming_space(20, TARGET, "a"), naming_space(30, OWN, "b")],
            scopes: &scopes,
            timelines: &[two_scope_timeline(STREAM, order.map(u64::from))],
            histories: &[other_component(), own_component(cap)],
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
    for ends in [(7.0, 0.0), (9.0, 2.0), (5.0, -2.0)] {
        let mut operand = operand();
        let (faces, losses) = run(&mut operand, ends, AUTHORED);
        let [(scope, face)] = faces.as_slice() else {
            panic!("one limit face: {faces:?}");
        };
        assert_eq!(*scope, format!("{STREAM}:scope#{EXTRUDE_RECORD}"));
        assert_eq!((face.group_record_index, face.record_index), (100, 110));
        assert_eq!((face.brep_source.as_str(), face.state_id), ("a.smbh", 3));
        assert_eq!((face.face.slot, face.face.reversed), (100, true));
        assert_eq!(face.target.keys[0].as_str(), TARGET);
        assert!(losses.is_empty(), "{losses:?}");
        assert_eq!(operand.resolved_active_face, None);
    }
}

#[test]
fn a_named_face_that_no_cap_confirms_is_charged() {
    // 17 is the plane of the face in the root component.
    for cap in [6.0, 17.0] {
        let (faces, losses) = run(&mut operand(), (cap, 0.0), AUTHORED);
        assert_eq!(faces.len(), 1);
        let [loss] = losses.as_slice() else {
            panic!("one loss: {losses:?}");
        };
        assert_eq!(
            loss.code.local_code(),
            "feature.face-recipe-own-name-assumed"
        );
        assert!(loss.message.contains("face 100 of state 3"), "{loss:?}");
    }
}

#[test]
fn a_component_without_a_state_before_the_extrude_gives_no_face() {
    let mut operand = operand();
    let (faces, losses) = run(&mut operand, (7.0, 0.0), [EXTRUDE_RECORD, SOURCE_RECORD]);
    assert!(faces.is_empty() && losses.is_empty());
    assert!(operand.resolved_active_face.is_some());
}

#[test]
fn a_recipe_that_names_a_face_of_its_own_history_keeps_its_reading() {
    let mut operand = operand();
    operand.recipe_references[0].candidate_faces = vec![crate::ids::brep_face_id(500)];
    let (faces, losses) = run(&mut operand, (7.0, 0.0), AUTHORED);
    assert!(faces.is_empty() && losses.is_empty());
    assert!(operand.resolved_active_face.is_some());
}
