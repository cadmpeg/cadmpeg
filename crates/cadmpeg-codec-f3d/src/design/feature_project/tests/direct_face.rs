// SPDX-License-Identifier: Apache-2.0

use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use crate::records::parameters::DesignParameterOwner;
use cadmpeg_core::serde_erase::json;

fn move_owner(record_index: u32, local_ordinal: u32, value: f64) -> DesignParameterOwner {
    owner_in("f3d:test", 12, record_index, local_ordinal, value)
}

fn owner_in(
    stream: &str,
    scope_record_index: u32,
    record_index: u32,
    local_ordinal: u32,
    value: f64,
) -> DesignParameterOwner {
    json::from_value(cadmpeg_core::json!({
        "id": format!("{stream}:design-parameter-owner#{record_index}"),
        "byte_offset": 2000 + record_index,
        "frame_length": 104,
        "class_tag": "351",
        "record_index": record_index,
        "scope_record_index": scope_record_index,
        "local_ordinal": local_ordinal,
        "evaluated_value": value,
        "evaluated_value_offset": 2040 + record_index,
        "parameter_record_index": record_index + 2,
        "owned_ordinal": 1,
        "variant": 0,
        "companion_record_index": record_index + 1,
    }))
    .unwrap()
}

/// A `Move` scope with body group 100, transform 71, and further references
/// 900, 901 and 902.
fn move_scope(
    form: crate::records::feature::direct_face::DesignMoveForm,
    transform: [[f64; 4]; 4],
    codes: Option<[u32; 2]>,
) -> DesignParameterScope {
    use crate::records::feature::direct_face::{
        DesignMoveOperation, DesignMovePrefix, DesignMoveReference,
    };
    let mut scope = DesignParameterScope::empty("f3d:test:scope#12", DesignFeatureKind::Move, 12);
    scope
        .try_edit(|draft| {
            draft.reference_count_offset = 50;
            draft.frame_length = 350;
            draft.paired_byte_offset = 350;
            draft.reference_members = crate::records::identity::ReferenceRun::unlocated(vec![
                100, 200, 71, 900, 901, 902,
            ]);
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    let DesignScopePayloadMut::Move(slot) = scope.payload_mut() else {
        panic!("Move payload");
    };
    *slot = Some(DesignMoveOperation {
        transform: transform.try_into().unwrap(),
        transform_record_index: 71,
        form,
        prefix: codes.map(|codes| DesignMovePrefix {
            references: std::array::from_fn(|_| DesignMoveReference::Null),
            codes,
            matrix_omitted: false,
            leading: None,
        }),
        ..DesignMoveOperation::default()
    });
    scope
}

fn unclassified_references(
    scope: &DesignParameterScope,
    owners: &[DesignParameterOwner],
) -> Option<String> {
    let operation = scope.move_operation().unwrap();
    let parameters = crate::design::feature_project::move_owners::move_parameter_owners(
        scope, operation, owners,
    );
    let classified = match &parameters {
        Some((records, true)) => records.as_slice(),
        _ => &[],
    };
    let rest = scope
        .reference_members()
        .values()
        .copied()
        .filter(|record| ![100, 200, 71].contains(record) && !classified.contains(record))
        .collect::<Vec<_>>();
    let disagreement = match &parameters {
        Some((records, false)) => format!("; parameter owners {records:?} disagree"),
        _ => String::new(),
    };
    (!rest.is_empty()).then(|| format!("{rest:?}{disagreement}"))
}

const MOVE_TRANSLATION: [[f64; 4]; 4] = [
    [1., 0., 0., 0.7],
    [0., 1., 0., -0.3],
    [0., 0., 1., 0.2],
    [0., 0., 0., 1.],
];

#[test]
fn translation_distance_owners_that_equal_the_matrix_translation_are_classified() {
    use crate::records::feature::direct_face::DesignMoveForm;
    let owners = [
        move_owner(900, 0, 0.7),
        move_owner(901, 1, -0.3),
        move_owner(902, 2, 0.2),
    ];
    for codes in [None, Some([0, 0]), Some([0, 1])] {
        let scope = move_scope(DesignMoveForm::Form0, MOVE_TRANSLATION, codes);
        assert_eq!(unclassified_references(&scope, &owners), None, "{codes:?}");
    }
}

#[test]
fn world_translation_distance_owners_agree_with_the_matrix_by_length() {
    use crate::records::feature::direct_face::DesignMoveForm;
    let component = [
        [1., 0., 0., -0.3],
        [0., 1., 0., -0.7],
        [0., 0., 1., 0.2],
        [0., 0., 0., 1.],
    ];
    let owners = [
        move_owner(900, 0, 0.7),
        move_owner(901, 1, -0.3),
        move_owner(902, 2, 0.2),
    ];
    let world = move_scope(DesignMoveForm::Form0, component, Some([0, 1]));
    assert_eq!(unclassified_references(&world, &owners), None);
    let local = move_scope(DesignMoveForm::Form0, component, Some([0, 0]));
    assert!(unclassified_references(&local, &owners)
        .unwrap()
        .contains("[900, 901, 902]"));
}

#[test]
fn translation_owners_that_disagree_with_the_matrix_stay_auxiliary() {
    use crate::records::feature::direct_face::DesignMoveForm;
    let scope = move_scope(DesignMoveForm::Form0, MOVE_TRANSLATION, Some([0, 1]));
    for owners in [
        vec![
            move_owner(900, 0, 0.7),
            move_owner(901, 1, -0.3),
            move_owner(902, 2, 0.5),
        ],
        vec![move_owner(900, 0, 0.7), move_owner(901, 1, -0.3)],
        vec![
            move_owner(900, 0, 0.7),
            move_owner(901, 1, -0.3),
            move_owner(902, 3, 0.2),
        ],
    ] {
        assert!(unclassified_references(&scope, &owners)
            .unwrap()
            .contains("[900, 901, 902]"));
    }
    let disagreeing = [
        move_owner(900, 0, 0.7),
        move_owner(901, 1, -0.3),
        move_owner(902, 2, 0.5),
    ];
    let message = unclassified_references(&scope, &disagreeing).unwrap();
    assert!(
        message.contains("parameter owners [900, 901, 902] disagree"),
        "{message}"
    );
    let rotation = move_scope(DesignMoveForm::Form1, MOVE_TRANSLATION, None);
    let owners = [
        move_owner(900, 0, 0.7),
        move_owner(901, 1, -0.3),
        move_owner(902, 2, 0.2),
    ];
    assert!(unclassified_references(&rotation, &owners)
        .unwrap()
        .contains("[900, 901, 902]"));
}

#[test]
fn world_distances_of_a_rotated_component_agree_with_the_component_translation() {
    use crate::records::feature::direct_face::DesignMoveForm;
    let component = [
        [1., 0., 0., 0.],
        [0., 1., 0., 0.],
        [0., 0., 1., 0.5],
        [0., 0., 0., 1.],
    ];
    let owners = [
        move_owner(900, 0, 0.3),
        move_owner(901, 1, 0.4),
        move_owner(902, 2, 0.),
    ];
    let world = move_scope(DesignMoveForm::Form0, component, Some([0, 1]));
    assert_eq!(unclassified_references(&world, &owners), None);
}

#[test]
fn translation_owners_with_unknown_codes_or_outside_the_scope_stay_auxiliary() {
    use crate::records::feature::direct_face::DesignMoveForm;
    let unknown = move_scope(DesignMoveForm::Form0, MOVE_TRANSLATION, Some([0, 2]));
    let owners = [
        move_owner(900, 0, 0.7),
        move_owner(901, 1, -0.3),
        move_owner(902, 2, 0.2),
    ];
    let message = unclassified_references(&unknown, &owners).unwrap();
    assert!(message.contains("[900, 901, 902]") && !message.contains("disagree"));
    let scope = move_scope(DesignMoveForm::Form0, MOVE_TRANSLATION, None);
    for third in [
        owner_in("f3d:other", 12, 902, 2, 0.2),
        owner_in("f3d:test", 13, 902, 2, 0.2),
        move_owner(950, 2, 0.2),
        move_owner(902, 1, 0.2),
    ] {
        let owners = [move_owner(900, 0, 0.7), move_owner(901, 1, -0.3), third];
        let message = unclassified_references(&scope, &owners).unwrap();
        assert!(message.contains("[900, 901, 902]"), "{message}");
    }
}

#[test]
fn a_rotation_angle_owner_is_compared_in_radians_modulo_a_full_turn() {
    use crate::records::feature::direct_face::DesignMoveForm;
    let (sine, cosine) = std::f64::consts::FRAC_PI_4.sin_cos();
    let rotation = [
        [cosine, -sine, 0., 0.],
        [sine, cosine, 0., 0.],
        [0., 0., 1., 0.],
        [0., 0., 0., 1.],
    ];
    let scope = move_scope(DesignMoveForm::Form1, rotation, None);
    for angle in [
        -std::f64::consts::FRAC_PI_4,
        std::f64::consts::TAU - std::f64::consts::FRAC_PI_4,
        std::f64::consts::TAU + std::f64::consts::FRAC_PI_4,
    ] {
        assert!(
            unclassified_references(&scope, &[move_owner(900, 0, angle)])
                .unwrap()
                .contains("[901, 902]")
        );
    }
    let identity = move_scope(
        DesignMoveForm::Form1,
        [
            [1., 0., 0., 0.],
            [0., 1., 0., 0.],
            [0., 0., 1., 0.],
            [0., 0., 0., 1.],
        ],
        None,
    );
    assert!(
        unclassified_references(&identity, &[move_owner(900, 0, 4.0e-5)])
            .unwrap()
            .contains("parameter owners [900] disagree")
    );
}

#[test]
fn a_rotation_angle_owner_that_equals_the_matrix_angle_is_classified() {
    use crate::records::feature::direct_face::DesignMoveForm;
    let (sine, cosine) = std::f64::consts::FRAC_PI_4.sin_cos();
    let rotation = [
        [cosine, -sine, 0., 0.],
        [sine, cosine, 0., 0.],
        [0., 0., 1., 0.],
        [0., 0., 0., 1.],
    ];
    let scope = move_scope(DesignMoveForm::Form1, rotation, None);
    let agreed = [move_owner(900, 0, std::f64::consts::FRAC_PI_4)];
    assert!(unclassified_references(&scope, &agreed)
        .unwrap()
        .contains("[901, 902]"));
    let other = [move_owner(900, 0, std::f64::consts::FRAC_PI_6)];
    assert!(unclassified_references(&scope, &other)
        .unwrap()
        .contains("[900, 901, 902]"));
}
