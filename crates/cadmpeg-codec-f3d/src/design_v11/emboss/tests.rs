// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design_v11::body::tests::{group, names, scope, Document, Stated};
use crate::loss::F3dLossCode;
use crate::records::feature::scope::{DesignFeatureKind, DesignScopePayload};
use crate::records::identity::ReferenceRun;
use crate::records::topology::extrude_selection::DesignOperandRole;
use crate::test_support::real;
use cadmpeg_core::serde_erase::json;

const LENGTH: ValueKind = ValueKind::Quantity(Quantity::LENGTH);

/// An emboss whose profile group is 41 and whose face group is 48, where its
/// construction is read.
fn document(read: bool) -> Document {
    let construction = json::from_value(cadmpeg_core::json!({
        "control_words": [1, 0],
        "native_pair": [17, 23],
        "depth_owner": {"value": 60, "offset": 29},
        "auxiliary_group": {"value": 72, "offset": 40},
        "horizontal_owner": {"value": 63, "offset": 51},
        "rotation_owner": {"value": 69, "offset": 82},
        "face_group": {"value": 48, "offset": 93},
        "vertical_owner": {"value": 66, "offset": 104},
        "profile_group": {"value": 41, "offset": 119},
    }))
    .unwrap();
    let mut scope = scope(DesignFeatureKind::Emboss);
    if read {
        scope
            .try_edit(|draft| {
                draft.frame_length = 430;
                draft.paired_byte_offset = 430;
                draft.reference_count_offset = 235;
                draft.reference_members =
                    ReferenceRun::unlocated(vec![41, 44, 48, 51, 60, 63, 66, 69, 72]);
                draft.layout_fixture_references();
                draft.layout_fixture_tail();
                draft.payload = DesignScopePayload::Emboss(Some(construction));
            })
            .unwrap();
    }
    Document::new([scope]).groups([
        group(0, 41, &[44], DesignOperandRole::PROFILE),
        group(2, 48, &[51], DesignOperandRole::ROLE_0X10),
    ])
}

fn emboss(stated: &Stated) -> &Emboss {
    let FeatureOperation::Emboss(emboss) = &stated.operation else {
        panic!("expected an emboss")
    };
    emboss
}

fn with_depth(depth: f64) -> Stated {
    document(true)
        .parameter("Depth", LENGTH, ParameterValue::Number(real(depth)))
        .parameter(
            "Rotation Angle",
            ValueKind::Quantity(Quantity::ANGLE),
            ParameterValue::Number(real(0.5)),
        )
        .stated()
}

#[test]
fn the_sign_of_the_depth_states_the_effect_of_an_emboss() {
    let stated = with_depth(2.0);
    assert!(stated.noted(F3dLossCode::EmbossDepthSignAssumed));
    assert!(stated.noted(F3dLossCode::EmbossScalarOwnerAssumed));
    assert!(stated.marked && stated.lost("the mapping"));
    let raised = emboss(&stated);
    assert_eq!(names(&raised.profile), [44]);
    assert_eq!(names(raised.face.as_ref().unwrap()), [51]);
    assert!(matches!(
        raised.effect,
        EmbossEffect::Emboss {
            depth: Some(Dimension::Parameter(_))
        }
    ));
    assert!(matches!(
        raised.native_options[&cadmpeg_ir::codec_name!("f3d:emboss_rotation")],
        NativeOption::Angle(Dimension::Parameter(_))
    ));
    assert!(matches!(
        emboss(&with_depth(-2.0)).effect,
        EmbossEffect::Engrave {
            depth: Some(Dimension::Negated(_))
        }
    ));
}

#[test]
fn a_depth_of_zero_states_no_effect() {
    let stated = with_depth(0.0);
    let emboss = emboss(&stated);
    assert_eq!(
        emboss.effect,
        EmbossEffect::Native(cadmpeg_core::nonblank_literal!("f3d:wrap_unresolved"))
    );
    assert!(emboss
        .native_options
        .contains_key(&cadmpeg_ir::codec_name!("f3d:wrap_depth")));
}

#[test]
fn an_emboss_without_a_read_construction_has_unread_operands() {
    let stated = document(false).stated();
    assert!(stated.lost("the profile") && stated.lost("the embossed face"));
}

#[test]
fn scalar_owner_links_resolve_duplicate_roles() {
    use crate::design_v11::body::tests::{SCOPE, STREAM};
    use crate::design_v11::parameters::OwnerPlace;

    let mut document = document(true);
    for (record, role, kind, value) in [
        (60, "Depth", LENGTH, -2.0),
        (63, "Horizontal Distance", LENGTH, 3.0),
        (66, "Vertical Distance", LENGTH, 4.0),
        (
            69,
            "Rotation Angle",
            ValueKind::Quantity(Quantity::ANGLE),
            0.5,
        ),
    ] {
        document = document
            .parameter(role, kind.clone(), ParameterValue::Number(real(value)))
            .parameter(role, kind, ParameterValue::Number(real(9.0)));
        let ordinal = document.parameters.len() - 2;
        let native = format!("{STREAM}:design-parameter#{record}");
        document.parameters[ordinal].native_ref =
            cadmpeg_ir::native::native_record_id(native.clone());
        document.places.insert(
            native,
            OwnerPlace {
                list: (STREAM.to_owned(), SCOPE),
                ordinal: u32::try_from(ordinal).unwrap(),
                owner_index: record,
                evaluated: real(value),
            },
        );
    }
    let stated = document.stated();
    assert!(!stated.noted(F3dLossCode::EmbossScalarOwnerAssumed));
    let emboss = emboss(&stated);
    assert_eq!(
        emboss.effect,
        EmbossEffect::Engrave {
            depth: Some(Dimension::Negated(document.parameters[0].id.clone())),
        }
    );
    for (name, ordinal) in [
        (cadmpeg_ir::codec_name!("f3d:emboss_horizontal_distance"), 2),
        (cadmpeg_ir::codec_name!("f3d:emboss_vertical_distance"), 4),
    ] {
        assert_eq!(
            emboss.native_options[&name],
            NativeOption::Length(Dimension::Parameter(
                document.parameters[ordinal].id.clone()
            ))
        );
    }
    assert_eq!(
        emboss.native_options[&cadmpeg_ir::codec_name!("f3d:emboss_rotation")],
        NativeOption::Angle(Dimension::Parameter(document.parameters[6].id.clone()))
    );
}

/// `document` where the last parameter is placed at owner record `record`.
fn place(mut document: Document, record: u32) -> Document {
    use crate::design_v11::body::tests::{SCOPE, STREAM};
    use crate::design_v11::parameters::OwnerPlace;

    let ordinal = document.parameters.len() - 1;
    let native = format!("{STREAM}:design-parameter#{ordinal}");
    document.parameters[ordinal].native_ref = cadmpeg_ir::native::native_record_id(native.clone());
    let Some(ParameterValue::Number(value)) = document.parameters[ordinal].value.clone() else {
        panic!("expected a number")
    };
    document.places.insert(
        native,
        OwnerPlace {
            list: (STREAM.to_owned(), SCOPE),
            ordinal: u32::try_from(ordinal).unwrap(),
            owner_index: record,
            evaluated: value,
        },
    );
    document
}

fn noted_with(stated: &Stated, code: F3dLossCode, text: &str) -> bool {
    stated
        .losses
        .iter()
        .any(|loss| loss.code == code.kind() && loss.message.contains(text))
}

#[test]
fn an_owner_record_binds_its_parameter_against_another_role_label() {
    let document = place(
        document(true).parameter(
            "Horizontal Distance",
            LENGTH,
            ParameterValue::Number(real(2.0)),
        ),
        60,
    );
    let stated = document.stated();
    assert!(noted_with(
        &stated,
        F3dLossCode::EmbossScalarOwnerAssumed,
        "the Depth parameter is read by owner record 60, whose parameter has the role label Horizontal Distance"
    ));
    assert!(stated.lost("a scalar whose parameter the owner record of another role holds"));
    let emboss = emboss(&stated);
    assert_eq!(
        emboss.effect,
        EmbossEffect::Emboss {
            depth: Some(Dimension::Parameter(document.parameters[0].id.clone())),
        }
    );
    assert!(!emboss
        .native_options
        .contains_key(&cadmpeg_ir::codec_name!("f3d:emboss_horizontal_distance")));
}

#[test]
fn an_owner_record_with_another_quantity_falls_back_to_the_role() {
    let document = place(
        document(true).parameter("Rotation Angle", LENGTH, ParameterValue::Number(real(1.0))),
        69,
    )
    .parameter(
        "Rotation Angle",
        ValueKind::Quantity(Quantity::ANGLE),
        ParameterValue::Number(real(0.5)),
    );
    let stated = document.stated();
    assert!(noted_with(
        &stated,
        F3dLossCode::EmbossScalarOwnerAssumed,
        "the Rotation Angle parameter is read by its role, because owner record 69"
    ));
    assert_eq!(
        emboss(&stated).native_options[&cadmpeg_ir::codec_name!("f3d:emboss_rotation")],
        NativeOption::Angle(Dimension::Parameter(document.parameters[1].id.clone()))
    );
}

#[test]
fn an_owner_record_with_two_parameters_falls_back_to_the_role() {
    let document = place(
        place(
            document(true).parameter("Depth", LENGTH, ParameterValue::Number(real(-2.0))),
            60,
        )
        .parameter(
            "Horizontal Distance",
            LENGTH,
            ParameterValue::Number(real(3.0)),
        ),
        60,
    );
    let stated = document.stated();
    assert!(noted_with(
        &stated,
        F3dLossCode::EmbossScalarOwnerAssumed,
        "the Depth parameter is read by its role, because owner record 60"
    ));
    assert!(stated.lost("a scalar whose parameter the owner record of another role holds"));
    let emboss = emboss(&stated);
    assert_eq!(
        emboss.effect,
        EmbossEffect::Engrave {
            depth: Some(Dimension::Negated(document.parameters[0].id.clone())),
        }
    );
    assert!(!emboss
        .native_options
        .contains_key(&cadmpeg_ir::codec_name!("f3d:emboss_horizontal_distance")));
}

#[test]
fn unplaced_duplicate_roles_are_ambiguous() {
    for read in [true, false] {
        let stated = document(read)
            .parameter("Depth", LENGTH, ParameterValue::Number(real(2.0)))
            .parameter("Depth", LENGTH, ParameterValue::Number(real(3.0)))
            .parameter(
                "Vertical Distance",
                LENGTH,
                ParameterValue::Number(real(4.0)),
            )
            .parameter(
                "Vertical Distance",
                LENGTH,
                ParameterValue::Number(real(5.0)),
            )
            .stated();
        assert!(!stated.noted(F3dLossCode::EmbossScalarOwnerAssumed));
        let losses = stated
            .losses
            .iter()
            .filter(|loss| loss.code == F3dLossCode::FeatureDesignOperandOmitted.kind())
            .map(|loss| loss.message.as_str())
            .collect::<Vec<_>>();
        assert!(losses
            .iter()
            .any(|message| message.contains("a scalar role that more than one parameter holds")));
        assert!(!losses
            .iter()
            .any(|message| message.contains("a scalar with no unit of its role")));
        let emboss = emboss(&stated);
        assert_eq!(
            emboss.effect,
            EmbossEffect::Native(cadmpeg_core::nonblank_literal!("f3d:wrap_unresolved"))
        );
        assert!(!emboss
            .native_options
            .contains_key(&cadmpeg_ir::codec_name!("f3d:emboss_vertical_distance")));
    }
}
