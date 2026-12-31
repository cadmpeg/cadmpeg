// SPDX-License-Identifier: Apache-2.0

use crate::design::scope_members::ScopeGroups;
use cadmpeg_core::decode::u64_from_index;

use crate::design::decode::parameters::parse_design_parameter_record;
use crate::design::decode::parameters::parse_parameter_owner;
use crate::design::test_support::parameter_owner_frame;
use crate::design::test_support::parameter_record;
use crate::test_support::operand_group_frame;
use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScopeDraft;
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_f3d_native::records::identity::ReferenceRun;
use cadmpeg_f3d_native::records::parameters::DesignParameter;
use cadmpeg_f3d_native::records::parameters::DesignParameterOwner;
use cadmpeg_f3d_native::records::parameters::DesignParameterOwnerWire;
use cadmpeg_f3d_native::records::references::DesignClassTag;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroupDraft;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroupFrame;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroupFrameDraft;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandRole;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_f3d_native::records::topology::fillet::DesignFilletRadiusLaw;

fn decode_fillet_radius_groups(
    scopes: &[DesignParameterScope],
    groups: &[DesignConstructionOperandGroup],
    owners: &[DesignParameterOwner],
    parameters: &[DesignParameter],
) -> Vec<cadmpeg_f3d_native::records::topology::fillet::DesignFilletRadiusGroup> {
    crate::design::decode::operands::fillets::decode_fillet_radius_groups(
        scopes, groups, owners, parameters,
    )
}

fn localized_fillet_scope() -> DesignParameterScope {
    let mut scope = localized_fillet_scope_without_owners();
    crate::design::test_support::name_scope_references(&mut scope, (10..=150).step_by(10));
    scope
}

fn localized_fillet_scope_without_owners() -> DesignParameterScope {
    let mut scope = DesignParameterScope::try_new(
        DesignParameterScopeDraft {
            id: "f3d:native/BulkStream.dat:scope#12".into(),
            byte_offset: 100,
            class_tag: DesignClassTag::try_from("301".to_owned()).unwrap(),
            record_index: 12,
            frame_length: 200,
            kind_offset: 210,
            feature_ordinal: std::num::NonZeroU32::MIN,
            feature_ordinal_offset: 0,
            label: None,
            history_state_id: None,

            previous_history_state_id: None,
            previous_history_state_id_offset: None,
            reference_count_offset: 180,
            reference_members: ReferenceRun::from_columns(
                vec![100, 101],
                vec![185, 196],
                "reference_members",
            )
            .unwrap(),
            payload: DesignFeatureKind::Fillet.try_into().unwrap(),
            unclosed_construction_operand_groups: Vec::new(),
            deleted_members: None,
            paired_class_tag: DesignClassTag::try_from("261".to_owned()).unwrap(),
            paired_byte_offset: 300,
        }
        .with_fixture_layout(),
    )
    .unwrap();
    scope.source_kind = Some("Congé".to_owned());
    scope
}

fn localized_fillet_group(
    record_index: u32,
    ordinal: u32,
    members: Vec<u32>,
) -> DesignConstructionOperandGroup {
    localized_fillet_group_with_role(record_index, ordinal, members, DesignOperandRole::BODIES_B)
}

fn localized_fillet_group_with_role(
    record_index: u32,
    ordinal: u32,
    members: Vec<u32>,
    role: DesignOperandRole,
) -> DesignConstructionOperandGroup {
    DesignConstructionOperandGroup::try_from(DesignConstructionOperandGroupDraft {
        scope_reference_ordinal: ordinal,
        byte_offset: 1000 + u64::from(ordinal) * 200,
        class_tag: DesignClassTag::try_from("288".to_owned()).unwrap(),
        frame: DesignConstructionOperandGroupFrame::try_from(
            DesignConstructionOperandGroupFrameDraft {
                trailing_records: vec![Located {
                    value: 300 + ordinal,
                    offset: 1100 + u64::from(ordinal) * 200,
                }],
                opaque_index: 100,
                opaque_scalar: 0.5,
                ..operand_group_frame(
                    1021 + u64::from(ordinal) * 200,
                    1128 + u64::from(ordinal) * 200,
                )
            },
        )
        .unwrap(),
        role_offset: 1110 + u64::from(ordinal) * 200,
        paired_class_tag: DesignClassTag::try_from("259".to_owned()).unwrap(),
        paired_byte_offset: 1200 + u64::from(ordinal) * 200,
        ..crate::design::test_support::operand_group_draft(
            format!("f3d:native/BulkStream.dat:construction-group#{record_index}"),
            12,
            record_index,
            members
                .into_iter()
                .enumerate()
                .map(|(index, value)| Located {
                    value,
                    offset: 1026 + u64::from(ordinal) * 200 + u64_from_index(index) * 11,
                })
                .collect(),
            DesignConstructionOperandRole::Other(role),
        )
    })
    .unwrap()
}

fn fillet_parameter(
    owner_index: u32,
    record_index: u32,
    source_kind: &str,
    unit: Option<&str>,
    value: f64,
    name: &str,
) -> DesignParameter {
    let mut parameter = parse_design_parameter_record(&parameter_record(
        Some(owner_index),
        "value",
        source_kind,
        unit,
        name,
        value,
    ))
    .expect("canonical localized Fillet parameter");
    parameter.id = format!("f3d:native/BulkStream.dat:parameter#{record_index}");
    parameter.record_index = record_index;
    parameter
}

fn localized_fillet_parameter(
    owner_index: u32,
    record_index: u32,
    source_kind: &str,
    unit: Option<&str>,
    value: f64,
) -> DesignParameter {
    fillet_parameter(owner_index, record_index, source_kind, unit, value, "d1")
}

fn localized_fillet_owner(
    record_index: u32,
    parameter_record_index: u32,
    local_ordinal: u32,
) -> DesignParameterOwner {
    let mut owner = parse_parameter_owner(&parameter_owner_frame())
        .unwrap()
        .into_record("Design/BulkStream.dat", 0)
        .unwrap();
    {
        let mut wire = DesignParameterOwnerWire::from(owner.clone());
        wire.id = format!("f3d:native/BulkStream.dat:owner#{record_index}");
        wire.record_index = record_index;
        wire.scope_record_index = 12;
        wire.parameter_record_index = parameter_record_index;
        wire.companion_record_index = parameter_record_index + 1;
        wire.local_ordinal = local_ordinal;
        owner = DesignParameterOwner::try_from(wire).unwrap();
    }
    owner
}

fn named_fillet_parameter(
    owner_index: u32,
    record_index: u32,
    source_kind: &str,
    unit: Option<&str>,
    value: f64,
) -> DesignParameter {
    let name = format!("d{record_index}");
    fillet_parameter(owner_index, record_index, source_kind, unit, value, &name)
}

#[test]
fn fillet_with_owners_and_no_radius_assignment_keeps_its_set_list_native() {
    use crate::design::decode::operands::fillets::{
        fillet_set_list_is_unadmitted, fillet_set_list_losses,
    };
    let scope = localized_fillet_scope();
    let groups = [
        localized_fillet_group(100, 0, vec![200]),
        localized_fillet_group(101, 1, vec![201]),
    ];
    let parameters = [
        localized_fillet_parameter(10, 11, "TangencyWeight", None, 1.0),
        localized_fillet_parameter(20, 21, "ChordLen", Some("mm"), 0.3),
    ];
    let owners = [
        localized_fillet_owner(10, 11, 0),
        localized_fillet_owner(20, 21, 1),
    ];
    let assignments =
        decode_fillet_radius_groups(std::slice::from_ref(&scope), &groups, &owners, &parameters);
    assert!(assignments.is_empty());
    assert!(fillet_set_list_is_unadmitted(
        &scope,
        &ScopeGroups::of(&groups),
        &assignments,
        &owners
    ));
    let losses =
        fillet_set_list_losses(std::slice::from_ref(&scope), &groups, &assignments, &owners);
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert_eq!(
        losses[0].code,
        crate::loss::F3dLossCode::FeatureFilletSetListNative.kind()
    );
    assert!(losses[0].message.contains(&scope.id), "{losses:?}");
    assert!(!fillet_set_list_is_unadmitted(
        &scope,
        &ScopeGroups::of(&groups),
        &assignments,
        &[]
    ));
}

#[test]
fn a_list_with_an_unnamed_weight_and_no_radius_group_is_charged_as_native() {
    use crate::design::decode::operands::fillets::fillet_set_list_losses;
    use cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut;

    let mut scope = localized_fillet_scope();
    let DesignScopePayloadMut::Fillet(slot) = scope.payload_mut() else {
        panic!("fillet scope")
    };
    slot.sets = Some(
        cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
            "form": "compact", "rolling_ball_corner": true,
            "sets": [
                {
                    "record_index": 300, "byte_offset": 0, "frame_length": 97,
                    "group_record_index": 100,
                    "law": {"kind": "chordal", "chord_length_owner_record_index": 20},
                    "tangency_weight_owner_record_index": 10,
                    "tangent_chain": true, "curvature_continuity": false
                },
                {
                    "record_index": 301, "byte_offset": 0, "frame_length": 80,
                    "group_record_index": 101,
                    "law": {"kind": "constant", "radius_owner_record_index": 30},
                    "tangent_chain": true
                }
            ]
        }))
        .unwrap(),
    );
    let groups = [
        localized_fillet_group(100, 0, vec![200]),
        localized_fillet_group(101, 1, vec![201]),
    ];
    let parameters = [
        localized_fillet_parameter(10, 11, "TangencyWeight", None, 1.0),
        localized_fillet_parameter(20, 21, "ChordLen", Some("mm"), 0.3),
        localized_fillet_parameter(30, 31, "Radius", Some("mm"), 0.2),
    ];
    let owners = [
        localized_fillet_owner(10, 11, 0),
        localized_fillet_owner(20, 21, 1),
        localized_fillet_owner(30, 31, 2),
    ];
    let scopes = std::slice::from_ref(&scope);
    let assignments = decode_fillet_radius_groups(scopes, &groups, &owners, &parameters);
    assert!(assignments.is_empty());
    let losses = fillet_set_list_losses(scopes, &groups, &assignments, &owners);
    let codes = losses.iter().map(|loss| &loss.code).collect::<Vec<_>>();
    let native = crate::loss::F3dLossCode::FeatureFilletSetListNative.kind();
    assert_eq!(codes, [&native]);
}

#[test]
fn detached_fillet_owner_supplies_no_radius() {
    let scope = localized_fillet_scope();
    let operand_groups = [localized_fillet_group(100, 0, vec![200])];
    let parameters = [
        localized_fillet_parameter(20, 21, "Radius", Some("mm"), 0.3),
        localized_fillet_parameter(170, 171, "Radius", Some("mm"), 0.9),
    ];
    let owners = [
        localized_fillet_owner(20, 21, 1),
        localized_fillet_owner(170, 171, 1),
    ];
    let assignments = decode_fillet_radius_groups(
        std::slice::from_ref(&scope),
        &operand_groups,
        &owners,
        &parameters,
    );
    assert_eq!(
        assignments
            .iter()
            .map(|assignment| &assignment.law)
            .collect::<Vec<_>>(),
        [&DesignFilletRadiusLaw::Constant {
            radius_parameter_record_index: 21,
        }]
    );
}

#[test]
fn two_offsets_pair_with_the_one_group_with_or_without_a_weight() {
    let scope = localized_fillet_scope();
    let groups = [localized_fillet_group(100, 0, vec![200])];
    let parameters = [
        localized_fillet_parameter(10, 11, "EdgeOffset1", Some("mm"), 0.3),
        localized_fillet_parameter(20, 21, "EdgeOffset2", Some("mm"), 0.4),
        localized_fillet_parameter(30, 31, "TangencyWeight", None, 1.0),
    ];
    let owners = [
        localized_fillet_owner(10, 11, 0),
        localized_fillet_owner(20, 21, 1),
        localized_fillet_owner(30, 31, 2),
    ];
    for (count, weight) in [(2, None), (3, Some(31))] {
        let assignments = decode_fillet_radius_groups(
            std::slice::from_ref(&scope),
            &groups,
            &owners[..count],
            &parameters[..count],
        );
        let [assignment] = assignments.as_slice() else {
            panic!("one radius group: {assignments:?}");
        };
        assert_eq!(
            assignment.law,
            DesignFilletRadiusLaw::Asymmetric {
                offset_one_parameter_record_index: 11,
                offset_two_parameter_record_index: 21,
            }
        );
        assert_eq!(assignment.tangency_weight_parameter_record_index, weight);
    }
}

#[test]
fn fillet_edge_group_without_its_face_group_keeps_one_to_one_pairing() {
    let scope = localized_fillet_scope();
    let operand_groups = [
        localized_fillet_group(100, 0, vec![200]),
        localized_fillet_group(101, 1, vec![201]),
    ];
    let parameters = [localized_fillet_parameter(
        20,
        21,
        "Radius",
        Some("mm"),
        0.3,
    )];
    let owners = [localized_fillet_owner(20, 21, 0)];
    assert!(decode_fillet_radius_groups(
        std::slice::from_ref(&scope),
        &operand_groups,
        &owners,
        &parameters,
    )
    .is_empty());
}

#[test]
fn a_parameter_that_no_radius_law_uses_does_not_hide_the_law() {
    let scope = localized_fillet_scope();
    let groups = [localized_fillet_group(100, 0, vec![200])];
    let parameters = [
        localized_fillet_parameter(10, 11, "Radius", Some("mm"), 0.3),
        localized_fillet_parameter(20, 21, "SetbackDistance", Some("mm"), 0.1),
    ];
    let owners = [
        localized_fillet_owner(10, 11, 0),
        localized_fillet_owner(20, 21, 1),
    ];
    let assignments =
        decode_fillet_radius_groups(std::slice::from_ref(&scope), &groups, &owners, &parameters);
    assert_eq!(
        assignments
            .iter()
            .map(|assignment| &assignment.law)
            .collect::<Vec<_>>(),
        [&DesignFilletRadiusLaw::Constant {
            radius_parameter_record_index: 11,
        }]
    );
}

mod fillet_set_groups;

#[test]
fn a_parameter_of_no_law_leaves_each_fillet_group_its_radius() {
    let scope = localized_fillet_scope();
    let groups = [
        localized_fillet_group(100, 0, vec![200]),
        localized_fillet_group(101, 1, vec![201]),
    ];
    let parameters = [
        named_fillet_parameter(10, 11, "Radius", Some("mm"), 0.3),
        named_fillet_parameter(20, 21, "Radius", Some("mm"), 0.4),
        named_fillet_parameter(30, 31, "SetbackDistance", Some("mm"), 0.5),
    ];
    let owners = [
        localized_fillet_owner(10, 11, 0),
        localized_fillet_owner(20, 21, 1),
        localized_fillet_owner(30, 31, 2),
    ];
    let assignments =
        decode_fillet_radius_groups(std::slice::from_ref(&scope), &groups, &owners, &parameters);
    let laws = assignments
        .iter()
        .map(|group| group.law.clone())
        .collect::<Vec<_>>();
    assert_eq!(
        laws,
        [11, 21].map(
            |radius_parameter_record_index| DesignFilletRadiusLaw::Constant {
                radius_parameter_record_index
            }
        )
    );
}
