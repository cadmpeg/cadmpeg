// SPDX-License-Identifier: Apache-2.0

use crate::loss::F3dLossCode;
use crate::test_support::placement_construction::{placement, primitive_scope, reflected};
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};

fn scope() -> DesignParameterScope {
    let primitive = json::from_value(cadmpeg_core::json!({
        "height": 2.6, "height_record_index": 259,
        "height_offset": 1000, "diameter": 0.5, "diameter_record_index": 262,
        "diameter_offset": 1100, "operation": "join", "operation_offset": 20,
    }))
    .unwrap();
    primitive_scope(
        "f3d:Design/BulkStream.dat:design-parameter-scope#1",
        DesignFeatureKind::CylinderPrimitive,
        vec![251, 255, 259, 262, 264],
        cadmpeg_f3d_native::records::feature::primitives::DesignSolidPrimitive::Cylinder(primitive),
    )
}

#[test]
fn named_cylinder_reports_unbound_placement() {
    let placement = placement();
    let mut foreign = placement.clone();
    foreign.id = "f3d:Other/BulkStream.dat:design-placement-construction#0".into();
    let mut flipped = placement.clone();
    flipped.fields.axis_flipped.as_mut().unwrap().value = 1;
    let mut other_version = placement.clone();
    other_version.type_version = 7;
    for placements in [
        vec![],
        vec![foreign],
        vec![placement.clone(), placement.clone()],
        vec![flipped],
        vec![other_version],
    ] {
        let mut scope = scope();
        let losses = super::bind(std::slice::from_mut(&mut scope), &placements);
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            crate::loss::F3dLossCode::CylinderPlacementUnbound
                .note("")
                .code
        );
        let cadmpeg_f3d_native::records::feature::scope::DesignScopePayload::CylinderPrimitive(
            Some(cylinder),
        ) = scope.payload()
        else {
            panic!("expected cylinder");
        };
        assert!(cylinder.transform.is_none());
    }
}

#[test]
fn a_named_cylinder_whose_placement_is_a_reflection_keeps_dimensions_unplaced() {
    for version in [8, 9, 16] {
        let mut placement = reflected(placement());
        placement.type_version = version;
        let mut scope = scope();
        let losses = super::bind(std::slice::from_mut(&mut scope), &[placement]);
        assert_eq!(
            losses.iter().map(|loss| &loss.code).collect::<Vec<_>>(),
            [&F3dLossCode::CylinderPlacementUnbound.kind()],
            "version {version}"
        );
        let cadmpeg_f3d_native::records::feature::scope::DesignScopePayload::CylinderPrimitive(
            Some(cylinder),
        ) = scope.payload()
        else {
            panic!("expected cylinder");
        };
        assert!(cylinder.transform.is_none(), "version {version}");
        assert_eq!(cylinder.height.get(), 2.6);
        assert_eq!(cylinder.diameter.get(), 0.5);
    }
}

#[test]
fn extended_cylinder_composes_the_explicit_same_stream_support_on_the_left() {
    let mut support = placement();
    support.type_version = 6;
    let selected = u32::try_from(support.record_index).unwrap();
    let mut decoy = support.clone();
    decoy.record_index = 251;
    let mut foreign = support.clone();
    foreign.id = "f3d:Other/BulkStream.dat:design-placement-construction#0".into();
    let local = cadmpeg_f3d_native::records::identity::Located {
        value: [
            [0.0, -1.0, 0.0, 1.0],
            [1.0, 0.0, 0.0, 2.0],
            [0.0, 0.0, 1.0, 3.0],
            [0.0, 0.0, 0.0, 1.0],
        ]
        .try_into()
        .unwrap(),
        offset: 76,
    };
    let mut scope = scope();
    let DesignScopePayloadMut::CylinderPrimitive(Some(cylinder)) = scope.payload_mut() else {
        panic!("expected cylinder");
    };
    cylinder.construction = Some(
        cadmpeg_f3d_native::records::feature::primitives::DesignCylinderConstruction {
            placement_record_index: selected,
            bodies: Some(
                cadmpeg_f3d_native::records::feature::primitives::DesignCylinderBodies::default(),
            ),
            local_frame: Some(local),
        },
    );
    let mut ambiguous = scope.clone();
    let losses = super::bind(
        std::slice::from_mut(&mut ambiguous),
        &[support.clone(), support.clone()],
    );
    assert_eq!(
        losses[0].code,
        F3dLossCode::CylinderPlacementUnbound.note("").code
    );
    let losses = super::bind(std::slice::from_mut(&mut scope), &[decoy, foreign, support]);
    assert!(losses.is_empty(), "{losses:#?}");
    let DesignScopePayloadMut::CylinderPrimitive(Some(cylinder)) = scope.payload_mut() else {
        panic!("expected cylinder");
    };
    assert_eq!(
        cylinder.construction.as_ref().unwrap().local_frame,
        Some(local)
    );
    assert_eq!(
        cylinder.transform.unwrap().value.rows(),
        [
            [0.0, -1.0, 0.0, 1.1],
            [0.0, 0.0, 1.0, 3.2],
            [-1.0, 0.0, 0.0, -1.7],
            [0.0, 0.0, 0.0, 1.0],
        ],
    );
    let restored: DesignParameterScope =
        cadmpeg_f3d_native::native::parameter_scope_from_json_value(
            cadmpeg_f3d_native::native::parameter_scope_to_json_value(&scope).unwrap(),
        )
        .unwrap();
    assert_eq!(restored, scope);
}

#[test]
fn a_cylinder_whose_body_runs_do_not_read_keeps_its_placement_and_reports_them() {
    let support = placement();
    let mut scope = scope();
    let DesignScopePayloadMut::CylinderPrimitive(Some(cylinder)) = scope.payload_mut() else {
        panic!("expected cylinder");
    };
    cylinder.construction = Some(
        cadmpeg_f3d_native::records::feature::primitives::DesignCylinderConstruction {
            placement_record_index: u32::try_from(support.record_index).unwrap(),
            bodies: None,
            local_frame: Some(cadmpeg_f3d_native::records::identity::Located {
                value: [
                    [1.0, 0.0, 0.0, 2.0],
                    [0.0, 1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                    [0.0, 0.0, 0.0, 1.0],
                ]
                .try_into()
                .unwrap(),
                offset: 72,
            }),
        },
    );
    let losses = super::bind(std::slice::from_mut(&mut scope), &[support]);
    assert_eq!(losses.len(), 1, "{losses:#?}");
    assert_eq!(losses[0].code, F3dLossCode::CylinderBodiesUnparsed.kind());
    let DesignScopePayloadMut::CylinderPrimitive(Some(cylinder)) = scope.payload_mut() else {
        panic!("expected cylinder");
    };
    assert!(cylinder.transform.is_some());
}
