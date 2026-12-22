// SPDX-License-Identifier: Apache-2.0

use super::*;

/// The edge selection of the one set of a Chamfer.
#[derive(Clone, Copy, Debug)]
struct Treated {
    /// The edge slots that the set treats: the member alone, or with the edges
    /// of its tangent chain.
    slots: &'static [i64],
    plain_edge: bool,
    face_group: bool,
    /// Whether the selection assumes what the records do not show.
    inferred: bool,
    /// The state that the slots name. State 4 is the state before the Chamfer.
    state: i64,
    entry_count: u32,
}

const ONE: Treated = Treated {
    slots: &[7],
    plain_edge: true,
    face_group: false,
    inferred: false,
    state: 4,
    entry_count: 1,
};

const DISTANCES: [&str; 2] = ["Distance 1", "Distance 2"];

fn two_distances() -> Value {
    cadmpeg_core::json!({
        "kind": "two_distances",
        "first_owner_record_index": 20, "second_owner_record_index": 24
    })
}

fn distance_angle() -> Value {
    cadmpeg_core::json!({
        "kind": "distance_angle",
        "distance_owner_record_index": 20, "angle_owner_record_index": 24
    })
}

/// A Chamfer of one set of `spec`, whose parameters have the source kinds
/// `roles`.
fn sided(treated: Treated, spec: &Value, roles: [&str; 2]) -> Stated {
    let mut set = bevel(200, 100, spec);
    set["entry_count"] = treated.entry_count.into();
    let mut scope = chamfer_scope(&cadmpeg_core::json!([set]));
    scope
        .try_edit(|draft| {
            draft.previous_history_state_id = Some(4);
            draft.layout_fixture_tail();
        })
        .unwrap();
    let interior = |x| FinitePoint3::new(Point3::new(x, 0.0, 0.0)).unwrap();
    let mut edges = vec![edge_at(7, interior(7.0)), edge_at(8, interior(8.0))];
    for edge in &mut edges {
        edge.plain_edge = treated.plain_edge;
    }
    scope.input_states = vec![state(treated.state, edges)];
    let mut edges = group(0, 100, &[101], EDGES);
    edges.selected = Some(DesignGroupSelection {
        entity: DesignGroupEntity::Edge,
        state_id: treated.state,
        member_slots: vec![Some(7)],
        slots: treated.slots.to_vec(),
        inferred: treated.inferred,
        member_evidence: Vec::new(),
    });
    let faces = treated
        .face_group
        .then(|| group(1, 110, &[111], DesignOperandRole::ROLE_0X10));
    let mut document = Document::new([scope])
        .groups(std::iter::once(edges).chain(faces))
        .owners([(20, 0.1), (24, 0.5)]);
    for role in roles {
        let quantity = if role.ends_with("Angle") {
            Quantity::ANGLE
        } else {
            Quantity::LENGTH
        };
        document = document.parameter(
            role,
            ValueKind::Quantity(quantity),
            cadmpeg_ir::design::parameter::ParameterValue::Number(FiniteReal::new(0.5).unwrap()),
        );
    }
    document.stated()
}

#[test]
fn the_reference_side_of_one_plain_edge_is_no_assumption() {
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
                plain_edge: false,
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
        let stated = sided(treated, &two_distances(), DISTANCES);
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
fn a_rotate_angle_at_one_plain_edge_is_no_assumption() {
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
        let stated = sided(treated, &distance_angle(), ["Distance", role]);
        assert_eq!(
            stated.noted(F3dLossCode::ChamferAngleReferenceAssumed),
            assumed,
            "{treated:?} {role}"
        );
    }
}

/// The saves that show the side have the current parameter names.
#[test]
fn the_reference_side_under_older_parameter_names_is_an_assumption() {
    for (spec, roles, assumed) in [
        (two_distances(), DISTANCES, false),
        (two_distances(), ["leftDistance", "rightDistance"], true),
        (distance_angle(), ["Distance", "Rotate Angle"], false),
        (distance_angle(), ["leftDistance", "Rotate Angle"], true),
        (distance_angle(), ["leftDistance", "rotateAngle"], true),
        (distance_angle(), ["Distance", "Angle"], true),
    ] {
        let stated = sided(ONE, &spec, roles);
        assert_eq!(
            stated.noted(F3dLossCode::ChamferReferenceFaceAssumed),
            assumed,
            "{roles:?}"
        );
        assert_eq!(
            chamfer(&stated).sets[0].flip,
            Some(Dimension::Literal(true)),
            "{roles:?}"
        );
    }
}

/// The side is shown only where the records show the one edge of the set in the
/// state before the Chamfer.
#[test]
fn the_reference_side_of_an_edge_that_is_not_shown_is_an_assumption() {
    for treated in [
        Treated {
            inferred: true,
            ..ONE
        },
        Treated { state: 3, ..ONE },
        Treated { slots: &[], ..ONE },
        Treated {
            entry_count: 2,
            ..ONE
        },
    ] {
        let stated = sided(treated, &two_distances(), DISTANCES);
        assert!(
            stated.noted(F3dLossCode::ChamferReferenceFaceAssumed),
            "{treated:?}"
        );
    }
}
