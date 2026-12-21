// SPDX-License-Identifier: Apache-2.0

use super::*;

#[test]
fn a_work_point_names_an_origin_plane_only_when_coincident() {
    use crate::records::feature::work_geometry::{
        DesignWorkPointConstruction, DesignWorkPointInput, DesignWorkPointInputCarrier,
        DesignWorkPointOriginPlaneSelection, DesignWorkPointOriginPlaneSelectionDraft,
        DesignWorkPointRule, DesignWorkPointRuleForm,
    };

    let origin_input = |record_index: u32, primary_identity: u64, plane: u8| {
        let selection = DesignWorkPointOriginPlaneSelection::try_new(
            record_index,
            DesignWorkPointOriginPlaneSelectionDraft {
                class_tag: crate::records::references::DesignClassTag::try_from("296".to_owned())
                    .unwrap(),
                asset_id: "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee"
                    .to_owned()
                    .try_into()
                    .unwrap(),
                asset_id_offset: 10,
                context_id: "ffffffff-eeee-4ddd-8ccc-bbbbbbbbbbbb"
                    .to_owned()
                    .try_into()
                    .unwrap(),
                context_id_offset: 50,
                serialization_form:
                    crate::records::topology::entity_selection::SelectionSerializationForm::Zero,
                identity_record_index: record_index + 3,
                identity_record_offset: 100,
                primary_identity,
                primary_identity_offset: 121,
                plane,
                next_record_index: record_index + 4,
                next_byte_offset: 129,
            },
        )
        .unwrap();
        DesignWorkPointInput::try_new(
            record_index,
            0,
            Some(Box::new(DesignWorkPointInputCarrier::OriginPlane {
                selection,
            })),
        )
        .unwrap()
    };

    let check = |pos_cm: [f64; 3], plane: u8, primary_identity: u64| {
        let mut point_scope = scope(DesignFeatureKind::WorkPoint);
        if let DesignScopePayloadMut::WorkPoint(slot) = point_scope.payload_mut() {
            *slot = Some(DesignWorkPointConstruction {
                point_record_index: 41,
                point_record_byte_offset: 0,
                position: crate::test_support::reals(pos_cm),
                position_offset: 0,
                rule: DesignWorkPointRule::try_from(
                    DesignWorkPointRuleForm::ThreePlaneIntersection {
                        inputs: [
                            origin_input(42, 42, 0),
                            origin_input(46, primary_identity, plane),
                            origin_input(50, 44, 2),
                        ],
                    },
                )
                .unwrap(),
                reference_type_offset: 0,
            });
        }
        let mut document = Document::new([point_scope]);
        document.records.design_types =
            crate::test_support::origin_types::origin_design_types("f3d:Design/MetaStream.dat", 39);
        document
            .records
            .design_types
            .push(crate::test_support::origin_types::component_row(
                "f3d:Design/MetaStream.dat",
                [1],
            ));
        let FeatureOperation::Datum(datum) = document.stated().operation else {
            panic!("datum")
        };
        let DatumElement::Points(points) = datum.element else {
            panic!("points")
        };
        let Some(InputReference::Picks(selection)) = &points[0].inputs[1].reference else {
            panic!("picks")
        };
        let Picks::Named(picks) = &selection.picks else {
            panic!("named")
        };
        picks.as_slice()[0].target.clone()
    };

    // Origin run starting at 39 => axes 39, 40, 41; planes 42 (XY), 43 (XZ), 44 (YZ).
    assert_eq!(
        check([0.0, 0.0, 0.0], 1, 43),
        PickTarget::Principal {
            entity: cadmpeg_ir::design::selection::PrincipalEntity::XzPlane,
            container: None,
        }
    );
    // Misaligned point (y = 50 mm != 0) must stay native.
    assert_eq!(
        check([0.0, 5.0, 0.0], 1, 43),
        PickTarget::Native { within: None }
    );
    // Mismatched plane ordinal (says XY=0 for identity 43 which is XZ=1) must stay native.
    assert_eq!(
        check([0.0, 0.0, 0.0], 0, 43),
        PickTarget::Native { within: None }
    );
}
