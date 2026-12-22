// SPDX-License-Identifier: Apache-2.0

use super::*;

/// The edge selection of the one set of a Chamfer.
#[derive(Clone, Copy, Debug)]
struct Treated {
    /// The edge slots that the set treats: the member alone, or with the edges
    /// of its tangent chain.
    slots: &'static [i64],
    between_planes: bool,
    face_group: bool,
}

const ONE: Treated = Treated {
    slots: &[7],
    between_planes: true,
    face_group: false,
};

/// A Chamfer of one set of `spec`, whose angle has the source kind
/// `angle_role`.
fn sided(treated: Treated, spec: &Value, angle_role: Option<&str>) -> Stated {
    let mut scope = chamfer_scope(&cadmpeg_core::json!([bevel(200, 100, spec)]));
    scope
        .try_edit(|draft| {
            draft.previous_history_state_id = Some(4);
            draft.layout_fixture_tail();
        })
        .unwrap();
    let interior = |x| FinitePoint3::new(Point3::new(x, 0.0, 0.0)).unwrap();
    let mut edges = vec![edge_at(7, interior(7.0)), edge_at(8, interior(8.0))];
    for edge in &mut edges {
        edge.between_planes = treated.between_planes;
    }
    scope.input_states = vec![state(4, edges)];
    let mut edges = group(0, 100, &[101], EDGES);
    edges.selected = Some(DesignGroupSelection {
        entity: DesignGroupEntity::Edge,
        state_id: 4,
        member_slots: vec![Some(7)],
        slots: treated.slots.to_vec(),
        inferred: false,
        member_evidence: Vec::new(),
    });
    let faces = treated
        .face_group
        .then(|| group(1, 110, &[111], DesignOperandRole::ROLE_0X10));
    let mut document = Document::new([scope])
        .groups(std::iter::once(edges).chain(faces))
        .owners([(20, 0.1), (24, 0.5)]);
    if let Some(role) = angle_role {
        document = document.parameter(
            role,
            ValueKind::Quantity(Quantity::ANGLE),
            cadmpeg_ir::design::parameter::ParameterValue::Number(FiniteReal::new(0.5).unwrap()),
        );
    }
    document.stated()
}

#[test]
fn the_reference_side_of_one_edge_between_planes_is_no_assumption() {
    let distances = cadmpeg_core::json!({
        "kind": "two_distances",
        "first_owner_record_index": 20, "second_owner_record_index": 24
    });
    for (treated, assumed) in [
        (ONE, false),
        (
            Treated {
                slots: &[7, 8],
                ..ONE
            },
            true,
        ),
        (
            Treated {
                between_planes: false,
                ..ONE
            },
            true,
        ),
        (
            Treated {
                face_group: true,
                ..ONE
            },
            true,
        ),
    ] {
        let stated = sided(treated, &distances, None);
        assert_eq!(
            stated.noted(F3dLossCode::ChamferReferenceFaceAssumed),
            assumed,
            "{treated:?}"
        );
        assert_eq!(
            chamfer(&stated).sets[0].flip,
            Some(Dimension::Literal(true)),
            "{treated:?}"
        );
    }
}

#[test]
fn a_rotate_angle_at_one_edge_between_planes_is_no_assumption() {
    let angle = cadmpeg_core::json!({
        "kind": "distance_angle",
        "distance_owner_record_index": 20, "angle_owner_record_index": 24
    });
    let chained = Treated {
        slots: &[7, 8],
        ..ONE
    };
    for (treated, role, assumed) in [
        (ONE, "Rotate Angle", false),
        (ONE, "rotateAngle", true),
        (ONE, "Angle", true),
        (chained, "Rotate Angle", true),
    ] {
        let stated = sided(treated, &angle, Some(role));
        assert_eq!(
            stated.noted(F3dLossCode::ChamferAngleReferenceAssumed),
            assumed,
            "{treated:?} {role}"
        );
    }
}
