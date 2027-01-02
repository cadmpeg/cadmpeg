// SPDX-License-Identifier: Apache-2.0
//! The construction rules of a work point.

use super::super::super::body::tests::Stated;
use super::*;
use cadmpeg_f3d_native::records::feature::datum_input::{
    DesignDatumEntity, DesignDatumEntityKind, DesignDatumInput,
};
use cadmpeg_f3d_native::records::feature::work_geometry::{
    DesignVertexRecipe, DesignVertexRecipeDraft, DesignWorkPointConstruction, DesignWorkPointInput,
    DesignWorkPointInputCarrier, DesignWorkPointRule,
};

const STREAM: &str = "f3d:Design/BulkStream.dat";

pub(super) fn vertex_recipe() -> DesignVertexRecipe {
    let class_tag = |tag: &str| {
        cadmpeg_f3d_native::records::references::DesignClassTag::try_from(tag.to_owned()).unwrap()
    };
    DesignVertexRecipe::try_new(DesignVertexRecipeDraft {
        record_index: 42,
        byte_offset: 100,
        class_tag: class_tag("306"),
        paired_byte_offset: 120,
        paired_class_tag: class_tag("261"),
        recipe_record_index: 45,
        recipe_record_byte_offset: 140,
        recipe_id: format!("{STREAM}:construction-recipe#42"),
        recipe_prefix_offset: 151,
        recipe_prefix_bytes: Vec::new(),
        recipe_references: Vec::new(),
        recipe_program_offset: 160,
        recipe_program: vec![0, -1],
        resolution: None,
        next_record_index: 47,
        next_byte_offset: 180,
    })
    .unwrap()
}

fn vertex() -> DesignWorkPointInputCarrier {
    DesignWorkPointInputCarrier::VertexRecipe {
        recipe: vertex_recipe(),
    }
}

/// The work point that the rule `reference_type` constructs from one input
/// for each of `carriers`.
fn work_point(reference_type: u32, carriers: Vec<Option<DesignWorkPointInputCarrier>>) -> Document {
    let inputs = (42..)
        .zip(carriers)
        .map(|(record, carrier)| {
            DesignWorkPointInput::try_new(record, 0, carrier.map(Box::new)).unwrap()
        })
        .collect();
    let mut scope = scope(DesignFeatureKind::WorkPoint);
    let DesignScopePayloadMut::WorkPoint(stored) = scope.payload_mut() else {
        panic!("a work point scope")
    };
    *stored = Some(DesignWorkPointConstruction {
        point_record_index: 41,
        point_record_byte_offset: 0,
        position: crate::test_support::reals([1.0, 2.0, 3.0]),
        position_offset: 0,
        rule: DesignWorkPointRule::from_serialized(reference_type, inputs).unwrap(),
        reference_type_offset: 0,
    });
    Document::new([scope])
}

/// The relation of the first input of the one point of `stated`.
fn relation(stated: &Stated) -> Option<Relation> {
    let FeatureOperation::Datum(datum) = &stated.operation else {
        panic!("a datum")
    };
    let DatumElement::Points(points) = &datum.element else {
        panic!("points")
    };
    points
        .first()?
        .inputs
        .first()?
        .role
        .as_ref()
        .map(|role| role.relation.clone())
}

#[test]
fn rule_one_places_the_point_on_its_vertex() {
    let document = work_point(1, vec![Some(vertex())]);
    let stored = document.records.design_parameter_scopes.first().unwrap();
    assert_eq!(
        stored
            .work_point_construction()
            .unwrap()
            .rule
            .reference_type(),
        1
    );
    let stated = document.stated();
    assert_eq!(relation(&stated), Some(Relation::Coincident));
    assert!(!stated.noted(F3dLossCode::FeatureDesignOperandOmitted));
    assert!(!stated.marked);

    let FeatureOperation::Datum(datum) = &stated.operation else {
        panic!("a datum")
    };
    let DatumElement::Points(points) = &datum.element else {
        panic!("points")
    };
    let [point] = points.as_slice() else {
        panic!("one point")
    };
    let [input] = point.inputs.as_slice() else {
        panic!("one input")
    };
    let Some(InputReference::Picks(selection)) = &input.reference else {
        panic!("a selection")
    };
    let Picks::Named(members) = &selection.picks else {
        panic!("named picks")
    };
    let [pick] = members.as_slice() else {
        panic!("one pick")
    };
    assert_eq!(
        pick.native.as_ref().unwrap().value,
        NativeNameValue::Integers(vec![42])
    );
}

#[test]
fn rule_sixteen_places_the_point_at_the_centre_of_its_face() {
    for (rule, record_index, slot, expected) in [
        (16, 42, Some(7), Some(Relation::Center)),
        (16, 42, None, None),
        (16, 43, Some(7), None),
        (99, 42, Some(7), None),
    ] {
        let mut document = work_point(rule, vec![None]);
        document.records.design_parameter_scopes[0].datum_inputs = vec![DesignDatumInput {
            record_index,
            entity: slot.map(|slot| DesignDatumEntity {
                state_id: 4,
                kind: DesignDatumEntityKind::Face,
                slot,
                brep_source: None,
                ranked: false,
            }),
            ..DesignDatumInput::default()
        }];
        let stated = document.stated();
        assert_eq!(
            relation(&stated),
            expected,
            "{rule} {record_index} {slot:?}"
        );
        assert_eq!(
            stated.noted(F3dLossCode::FeatureDesignOperandOmitted),
            expected.is_none(),
            "{rule} {record_index} {slot:?}"
        );
    }
}

#[test]
fn a_rule_without_a_known_meaning_is_named() {
    for (rule, carriers) in [
        (1, vec![]),
        (1, vec![None]),
        (1, vec![Some(vertex()), Some(vertex())]),
        (1, vec![Some(vertex()), None]),
        (
            1,
            vec![Some(DesignWorkPointInputCarrier::EdgeRecipe {
                operand_id: format!("{STREAM}:construction-recipe#42"),
            })],
        ),
        (99, vec![Some(vertex())]),
    ] {
        let stated = work_point(rule, carriers).stated();
        assert_eq!(relation(&stated), None, "rule {rule}");
        assert!(stated.marked, "rule {rule}");
        assert!(
            stated.noted(F3dLossCode::FeatureDesignOperandOmitted),
            "rule {rule}"
        );
    }
}

#[test]
fn a_point_along_an_edge_without_its_distance_is_named() {
    let stated = work_point(20, vec![None]).stated();
    assert_eq!(relation(&stated), Some(Relation::AtParameter));
    assert!(stated.marked);
    assert!(
        stated.lost("the place of the point on its edge"),
        "{:?}",
        stated.losses
    );
}
