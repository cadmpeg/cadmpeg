// SPDX-License-Identifier: Apache-2.0

use super::*;

const FACES: DesignOperandRole = DesignOperandRole::ROLE_0X10;

fn fixed_chamfer() -> DesignParameterScope {
    let mut scope = scope(DesignFeatureKind::Chamfer);
    let DesignScopePayloadMut::Chamfer(slot) = scope.payload_mut() else {
        panic!("chamfer scope")
    };
    slot.fixed = Some(DesignFixedChamferParameters::EqualDistance {
        distance: DesignFixedChamferDistance {
            value: PositiveReal::new(0.2).unwrap(),
            record_index: 20,
            value_offset: 0,
        },
    });
    scope
}

#[test]
fn a_fixed_size_beside_a_face_group_applies_to_both_groups_with_a_loss() {
    let code = F3dLossCode::ChamferFixedFaceGroupAssumed;
    let edges = || group(0, 100, &[101], EDGES);
    let stated = Document::new([fixed_chamfer()])
        .groups([edges(), group(1, 110, &[111], FACES)])
        .stated();
    assert!(stated.noted(code));
    assert!(!stated.noted(F3dLossCode::ChamferEdgeRoleAssumed));
    let [edge_set, face_set] = chamfer(&stated).sets.as_slice() else {
        panic!("expected two sets")
    };
    let size = Some(ChamferSize::Distance(Dimension::Literal(
        PositiveLength::new(2.0).unwrap(),
    )));
    assert_eq!((&edge_set.size, &face_set.size), (&size, &size));
    assert_eq!(names(&edge_set.edges), [101]);
    assert_eq!(seeds(&face_set.edges), [111]);

    let alone = Document::new([fixed_chamfer()]).groups([edges()]).stated();
    assert!(!alone.noted(code));
    assert_eq!(chamfer(&alone).sets[0].size, size);
}

#[test]
fn a_group_of_another_role_beside_a_face_group_is_the_edge_group_with_a_loss() {
    for (role, assumed) in [(EDGES, false), (DesignOperandRole::ROLE_0X5, true)] {
        let stated = Document::new([scope(DesignFeatureKind::Chamfer)])
            .groups([group(0, 100, &[101], role), group(1, 110, &[111], FACES)])
            .parameter(
                "Distance",
                ValueKind::Quantity(Quantity::LENGTH),
                ParameterValue::Number(FiniteReal::new(1.0).unwrap()),
            )
            .stated();
        assert_eq!(
            stated.noted(F3dLossCode::ChamferEdgeRoleAssumed),
            assumed,
            "{role:?}"
        );
        assert!(!stated.noted(F3dLossCode::ChamferFixedFaceGroupAssumed));
        let [edge_set, face_set] = chamfer(&stated).sets.as_slice() else {
            panic!("expected two sets")
        };
        assert_eq!(names(&edge_set.edges), [101]);
        assert_eq!(seeds(&face_set.edges), [111]);
        assert!(matches!(
            edge_set.size,
            Some(ChamferSize::Distance(Dimension::Parameter(_)))
        ));
        assert_eq!(edge_set.size, face_set.size);
    }
}

#[test]
fn a_chamfer_owner_with_an_untyped_parameter_reports_the_unit_assumption() {
    let scope = chamfer_scope(&cadmpeg_core::json!([bevel(
        200,
        100,
        &cadmpeg_core::json!({
            "kind": "equal_distance", "distance_owner_record_index": 20
        })
    )]));
    let document = Document::new([scope])
        .groups([group(0, 100, &[101], EDGES)])
        .owners([(20, 0.2)])
        .parameter("Distance", ValueKind::Integer, ParameterValue::Integer(2));
    let stated = place_last_parameter(document, 20, 0.2).stated();
    assert!(noted_with(
        &stated,
        F3dLossCode::ChamferParameterUnitAssumed,
        "owner record 20 "
    ));
    assert!(!stated.noted(F3dLossCode::ChamferParameterValueAssumed));
    assert_eq!(
        chamfer(&stated).sets[0].size,
        Some(ChamferSize::Distance(Dimension::Literal(
            PositiveLength::new(2.0).unwrap()
        )))
    );
}
