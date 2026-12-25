// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;

fn native() -> crate::native::F3dNative {
    use crate::records::{
        feature::scope::{DesignFeatureKind, DesignParameterScope},
        topology::{
            construction::DesignConstructionOperandRole, extrude_selection::DesignOperandRole,
        },
    };
    let mut native = super::construction_group::native(true, false);
    native.design_parameter_scopes.clear();
    native
        .design_parameter_scopes
        .push(DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#10",
            DesignFeatureKind::Fillet,
            10,
        ));
    native.design_construction_operand_groups[0].operand_role =
        DesignConstructionOperandRole::Other(DesignOperandRole::BODIES_B);
    native
}

pub(super) fn add_radius_parameter(
    native: &mut crate::native::F3dNative,
    record_index: u32,
    source_kind: &str,
    value: f64,
    unit: Option<&str>,
) {
    use crate::records::{
        identity::RecordedValue,
        parameters::{
            DesignParameter, DesignParameterDraft, DesignParameterOwner, DesignParameterOwnerWire,
            DesignParameterSource,
        },
    };
    let owner_index = record_index - 1;
    let base = 10_000 + u64::from(record_index) * 100;
    let parameter = DesignParameter::try_from(DesignParameterDraft {
        id: format!("f3d:Design/BulkStream.dat:design-parameter#{record_index}"),
        byte_offset: base,
        class_tag: "305".to_owned().try_into().unwrap(),
        record_index,
        source_ordinal: 0,
        source: DesignParameterSource::new(source_kind.to_owned(), Some(owner_index), None)
            .unwrap(),
        expression: format!("{value}"),
        expression_offset: base + 12,
        source_kind_offset: base + 32,
        unit: unit.map(|unit| RecordedValue {
            value: unit.into(),
            offset: base + 52,
        }),
        name: source_kind.into(),
        name_offset: base + 62,
        evaluated_value: value,
        evaluated_value_offset: base + 72,
    })
    .unwrap();
    let owner = DesignParameterOwner::try_from(DesignParameterOwnerWire {
        id: format!("f3d:Design/BulkStream.dat:design-parameter-owner#{owner_index}"),
        byte_offset: base - 99,
        frame_length: 99,
        class_tag: "268".to_owned().try_into().unwrap(),
        record_index: owner_index,
        scope_record_index: 10,
        local_ordinal: 0,
        evaluated_value: value,
        evaluated_value_offset: base - 59,
        parameter_record_index: record_index,
        owned_ordinal: 0,
        variant: None,
        companion_record_index: record_index + 1,
    })
    .unwrap();
    native.design_parameters.push(parameter);
    native.design_parameter_owners.push(owner);
    let scope = native
        .design_parameter_scopes
        .iter_mut()
        .find(|scope| scope.record_index == 10)
        .expect("the Fillet scope fixture");
    crate::design::test_support::name_scope_references(scope, [owner_index]);
}

pub(super) fn radius_native(valid: bool) -> crate::native::F3dNative {
    use crate::records::topology::fillet::{DesignFilletRadiusGroup, DesignFilletRadiusLaw};
    let mut native = native();
    if valid {
        add_radius_parameter(&mut native, 201, "Radius", 2.0, Some("mm"));
    }
    native
        .design_fillet_radius_groups
        .push(DesignFilletRadiusGroup {
            id: "f3d:Design/BulkStream.dat:design-fillet-radius-group#100".into(),
            scope_record_index: 10,
            group_ordinal: 0,
            group_record_index: 100,
            edge_operand_record_indices: vec![101],
            law: DesignFilletRadiusLaw::Constant {
                radius_parameter_record_index: 201,
            },
            tangency_weight_parameter_record_index: None,
        });
    native
}

#[test]
fn lowercase_fillet_radius_valid_assignment_has_no_finding() {
    let mut native = radius_native(false);
    add_radius_parameter(&mut native, 201, "radius", 2.0, Some("mm"));
    let findings = super::findings_of(&native, |ctx, findings| {
        super::super::fillets::validate_fillet_radius_groups(ctx, findings);
    });
    assert!(findings.is_empty());
}

fn variable_radius_native(increasing: bool) -> crate::native::F3dNative {
    use crate::records::topology::fillet::{DesignFilletMidpoint, DesignFilletRadiusLaw};
    let mut native = radius_native(true);
    for (index, kind, value, unit) in [
        (202, "StartRadius", 0.0, Some("mm")),
        (203, "EndRadius", 0.0, Some("mm")),
        (204, "MidRadius", 1.0, Some("mm")),
        (205, "MidParams", 0.25, None),
        (206, "MidRadius", 1.0, Some("mm")),
        (207, "MidParams", if increasing { 0.75 } else { 0.1 }, None),
    ] {
        add_radius_parameter(&mut native, index, kind, value, unit);
    }
    native.design_fillet_radius_groups[0].law = DesignFilletRadiusLaw::Variable {
        start_radius_parameter_record_index: 202,
        end_radius_parameter_record_index: 203,
        middle: vec![
            DesignFilletMidpoint {
                radius_parameter_record_index: 204,
                parameter_record_index: 205,
            },
            DesignFilletMidpoint {
                radius_parameter_record_index: 206,
                parameter_record_index: 207,
            },
        ],
    };
    native
}

#[test]
fn fillet_variable_radius_midpoints_keep_order_validation() {
    crate::test_support::with_decode_context(|service_ctx| {
        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let valid_native = variable_radius_native(true);
        let valid_ctx = super::validation_ctx(&ir, &valid_native, service_ctx);
        let mut valid_findings = Vec::new();
        super::super::fillets::validate_fillet_radius_groups(&valid_ctx, &mut valid_findings);
        assert!(valid_findings.is_empty());

        let invalid_native = variable_radius_native(false);
        let invalid_ctx = super::validation_ctx(&ir, &invalid_native, service_ctx);
        let mut invalid_findings = Vec::new();
        super::super::fillets::validate_fillet_radius_groups(&invalid_ctx, &mut invalid_findings);
        assert!(invalid_findings.iter().any(|finding| finding.message
            == "Fusion Design Fillet radius group has an invalid parameter assignment"));
    })
}

#[test]
fn fillet_multiple_variable_runs_assign_and_validate_each_group() {
    use crate::records::parameters::DesignParameterOwnerWire;
    use crate::records::topology::fillet::DesignFilletRadiusLaw;
    let mut native = native();
    let mut second = native.design_construction_operand_groups[0].clone();
    second.record_index = 110;
    second.id = "f3d:Design/BulkStream.dat:design-construction-operand-group#110".into();
    second.scope_reference_ordinal += 1;
    native.design_construction_operand_groups.push(second);
    for (ordinal, kind) in [
        "TangencyWeight",
        "StartRadius",
        "EndRadius",
        "MidRadius",
        "MidParams",
    ]
    .into_iter()
    .cycle()
    .take(10)
    .enumerate()
    {
        let index = 301 + u32::try_from(ordinal).unwrap() * 3;
        let unit = matches!(kind, "StartRadius" | "EndRadius" | "MidRadius").then_some("mm");
        add_radius_parameter(&mut native, index, kind, 0.4, unit);
        let owner = native.design_parameter_owners.pop().unwrap();
        let mut wire = DesignParameterOwnerWire::from(owner);
        wire.local_ordinal = u32::try_from(ordinal).unwrap();
        native
            .design_parameter_owners
            .push(wire.try_into().unwrap());
    }
    native.design_fillet_radius_groups =
        crate::design::decode::operands::fillets::decode_fillet_radius_groups(
            &native.design_parameter_scopes,
            &native.design_construction_operand_groups,
            &native.design_parameter_owners,
            &native.design_parameters,
        );
    assert_eq!(native.design_fillet_radius_groups.len(), 2);
    for (ordinal, assignment) in native.design_fillet_radius_groups.iter().enumerate() {
        let base = 301 + u32::try_from(ordinal).unwrap() * 15;
        assert_eq!(
            assignment.tangency_weight_parameter_record_index,
            Some(base)
        );
        assert!(matches!(&assignment.law, DesignFilletRadiusLaw::Variable {
            start_radius_parameter_record_index, end_radius_parameter_record_index, middle,
        } if *start_radius_parameter_record_index == base + 3
            && *end_radius_parameter_record_index == base + 6
            && middle.len() == 1
            && middle[0].radius_parameter_record_index == base + 9
            && middle[0].parameter_record_index == base + 12));
    }
    crate::test_support::with_decode_context(|decode| {
        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let ctx = super::validation_ctx(&ir, &native, decode);
        let mut findings = Vec::new();
        let assignments = super::super::fillets::validate_fillet_radius_groups(&ctx, &mut findings);
        super::super::fillets::validate_fillet_operand_groups(&ctx, &mut findings, &assignments);
        assert!(findings.is_empty(), "{findings:?}");
    });
    native.design_parameters.pop();
    assert!(
        crate::design::decode::operands::fillets::decode_fillet_radius_groups(
            &native.design_parameter_scopes,
            &native.design_construction_operand_groups,
            &native.design_parameter_owners,
            &native.design_parameters,
        )
        .is_empty()
    );
}

#[test]
fn fixed_fillet_unassigned_group_laws_retain_native_validation() {
    use crate::records::feature::scope::DesignScopePayloadMut;
    let mut native = native();
    let fixed = json::from_value(cadmpeg_core::json!({"groups": [{
        "radii": [0.2], "radius_offsets": [2020], "radius_record_indexes": [202]
    }]}))
    .unwrap();
    let DesignScopePayloadMut::Fillet(slot) = native.design_parameter_scopes[0].payload_mut()
    else {
        panic!("Fillet fixture");
    };
    slot.fixed = Some(fixed);
    let mut second = native.design_construction_operand_groups[0].clone();
    second.record_index += 1;
    second.id.push_str("-second");
    native.design_construction_operand_groups.push(second);
    assert!(
        crate::design::decode::operands::fillets::fixed_fillet_assignment_is_unresolved(
            &native.design_parameter_scopes[0],
            &native.design_construction_operand_groups,
            &crate::design::decode::operands::fillets::edge_operand_keys(
                &native.design_edge_operands,
            ),
        )
    );
    let findings = super::findings_of(&native, |ctx, findings| {
        super::super::fillets::validate_fillet_operand_groups(ctx, findings, &Default::default());
    });
    assert!(findings.is_empty());
}

/// DR-321: a sole face-role group with no owner and no fixed lane.
#[test]
fn a_sole_face_group_without_a_stored_radius_has_no_finding() {
    use crate::records::topology::construction::DesignConstructionOperandRole;
    use crate::records::topology::extrude_selection::DesignOperandRole;
    let finding_count = |role: DesignOperandRole| {
        let mut native = super::operand_group_carrier::native_with_identity();
        native.design_parameter_scopes = self::native().design_parameter_scopes;
        native.design_parameter_owners.clear();
        native.design_construction_operand_groups.truncate(1);
        native.design_construction_operand_groups[0].operand_role =
            DesignConstructionOperandRole::Other(role);
        crate::test_support::with_decode_context(|decode| {
            let ir = cadmpeg_ir::examples::unit_cube().unwrap();
            let ctx = super::validation_ctx(&ir, &native, decode);
            let mut findings = Vec::new();
            super::super::fillets::validate_fillet_operand_groups(
                &ctx,
                &mut findings,
                &Default::default(),
            );
            findings.len()
        })
    };
    assert_eq!(finding_count(DesignOperandRole::ROLE_0X10), 0);
    assert_eq!(finding_count(DesignOperandRole::BODIES_B), 1);
}

fn fillet_set_native(radius_owner_record_index: u32) -> crate::native::F3dNative {
    fillet_set_native_with(radius_owner_record_index, 202)
}

fn fillet_set_native_with(
    radius_owner_record_index: u32,
    tangency_weight_owner_record_index: u32,
) -> crate::native::F3dNative {
    use crate::records::feature::fillet_set::{
        DesignFilletSet, DesignFilletSetLaw, DesignFilletSetList, DesignFilletSetListForm,
    };
    use crate::records::feature::scope::DesignScopePayloadMut;
    let mut native = radius_native(true);
    add_radius_parameter(&mut native, 203, "TangencyWeight", 1.0, None);
    native.design_fillet_radius_groups[0].tangency_weight_parameter_record_index = Some(203);
    let DesignScopePayloadMut::Fillet(slot) = native.design_parameter_scopes[0].payload_mut()
    else {
        panic!("Fillet fixture");
    };
    slot.sets = Some(DesignFilletSetList {
        form: DesignFilletSetListForm::Current,
        rolling_ball_corner: true,
        sets: vec![DesignFilletSet {
            record_index: 11,
            byte_offset: 500,
            frame_length: 97,
            group_record_index: 100,
            law: DesignFilletSetLaw::Constant {
                radius_owner_record_index,
            },
            tangency_weight_owner_record_index: Some(tangency_weight_owner_record_index),
            tangent_chain: Some(false),
            curvature_continuity: Some(false),
        }],
    });
    native
}

fn fillet_radius_findings(native: &crate::native::F3dNative) -> usize {
    super::findings_of(native, |ctx, findings| {
        super::super::fillets::validate_fillet_radius_groups(ctx, findings);
    })
    .len()
}

#[test]
fn fillet_set_owners_agree_with_the_radius_group() {
    assert_eq!(fillet_radius_findings(&fillet_set_native(200)), 0);
}

#[test]
fn fillet_set_radius_owner_of_another_parameter_is_a_finding() {
    assert_eq!(fillet_radius_findings(&fillet_set_native(202)), 1);
}

#[test]
fn fillet_set_tangency_owner_of_another_parameter_is_a_finding() {
    assert_eq!(fillet_radius_findings(&fillet_set_native_with(200, 200)), 1);
}

fn fillet_set_findings(native: &crate::native::F3dNative) -> usize {
    super::findings_of(native, |ctx, findings| {
        super::super::fillets::validate_fillet_sets(ctx, findings);
    })
    .len()
}

#[test]
fn fillet_sets_name_scope_members_and_owners_of_their_kinds() {
    let mut native = fillet_set_native(200);
    assert_eq!(fillet_set_findings(&native), 1);
    crate::design::test_support::name_scope_references(
        &mut native.design_parameter_scopes[0],
        [100],
    );
    assert_eq!(fillet_set_findings(&native), 0);
    for (radius_owner, tangency_owner) in [(202, 202), (200, 200), (999, 202), (200, 999)] {
        let mut native = fillet_set_native_with(radius_owner, tangency_owner);
        crate::design::test_support::name_scope_references(
            &mut native.design_parameter_scopes[0],
            [100],
        );
        assert_eq!(
            fillet_set_findings(&native),
            1,
            "{radius_owner} {tangency_owner}"
        );
    }
}

#[test]
fn fillet_set_flags_belong_to_their_forms() {
    use crate::records::feature::fillet_set::DesignFilletSetListForm;
    use crate::records::feature::scope::DesignScopePayloadMut;
    let edit = |change: &dyn Fn(&mut crate::records::feature::fillet_set::DesignFilletSetList)| {
        let mut native = fillet_set_native(200);
        crate::design::test_support::name_scope_references(
            &mut native.design_parameter_scopes[0],
            [100],
        );
        let DesignScopePayloadMut::Fillet(slot) = native.design_parameter_scopes[0].payload_mut()
        else {
            panic!("Fillet fixture");
        };
        change(slot.sets.as_mut().unwrap());
        fillet_set_findings(&native)
    };
    assert_eq!(edit(&|_| {}), 0);
    assert_eq!(edit(&|list| list.sets[0].curvature_continuity = None), 1);
    assert_eq!(
        edit(&|list| {
            list.sets[0].frame_length = 93;
        }),
        1
    );
    assert_eq!(
        edit(&|list| {
            list.form = DesignFilletSetListForm::Compact;
            list.rolling_ball_corner = false;
        }),
        1
    );
}

#[test]
fn a_fillet_set_has_the_frame_length_of_its_form_and_law() {
    use crate::records::feature::fillet_set::{
        DesignFilletMidpointOwners, DesignFilletSet, DesignFilletSetLaw,
    };
    let constant = DesignFilletSetLaw::Constant {
        radius_owner_record_index: 1,
    };
    let chordal = DesignFilletSetLaw::Chordal {
        chord_length_owner_record_index: 1,
    };
    let offsets = DesignFilletSetLaw::Asymmetric {
        offset_one_owner_record_index: 1,
        offset_two_owner_record_index: 2,
        reversed: false,
    };
    let variable = |midpoints: u32| DesignFilletSetLaw::Variable {
        start_radius_owner_record_index: 1,
        end_radius_owner_record_index: 2,
        middle: (0..midpoints)
            .map(|ordinal| DesignFilletMidpointOwners {
                radius_owner_record_index: 10 + ordinal,
                position_owner_record_index: 20 + ordinal,
            })
            .collect(),
    };
    // The law, whether the set stores a weight, a tangent-chain flag and a
    // curvature-continuity flag, and its frame length.
    for (law, [weight, chain, curvature], length) in [
        (constant.clone(), [true, true, true], 97),
        (constant.clone(), [true, true, false], 93),
        (constant, [false, false, false], 80),
        (chordal, [true, true, true], 97),
        (offsets.clone(), [true, true, true], 107),
        (offsets, [false, false, false], 97),
        (variable(0), [true, true, true], 109),
        (variable(1), [true, true, true], 131),
        (variable(2), [true, true, true], 153),
    ] {
        let mut set = DesignFilletSet {
            record_index: 11,
            byte_offset: 500,
            frame_length: length,
            group_record_index: 100,
            law,
            tangency_weight_owner_record_index: weight.then_some(30),
            tangent_chain: chain.then_some(true),
            curvature_continuity: curvature.then_some(false),
        };
        assert!(set.frame_length_matches_law(), "{set:?}");
        set.frame_length += 1;
        assert!(!set.frame_length_matches_law(), "{set:?}");
    }
}

#[test]
fn validated_explicit_chordal_sets_cover_their_operand_groups() {
    use crate::records::feature::fillet_set::{
        DesignFilletSet, DesignFilletSetLaw, DesignFilletSetList, DesignFilletSetListForm,
    };
    use crate::records::feature::scope::DesignScopePayloadMut;
    let mut native = native();
    for (index, kind, unit) in [
        (201, "ChordLen", Some("mm")),
        (204, "ChordLen", Some("mm")),
        (207, "TangencyWeight", None),
        (210, "TangencyWeight", None),
    ] {
        add_radius_parameter(&mut native, index, kind, 1.0, unit);
    }
    let scope = &mut native.design_parameter_scopes[0];
    crate::design::test_support::name_scope_references(scope, [100, 110]);
    let DesignScopePayloadMut::Fillet(slot) = scope.payload_mut() else {
        panic!("Fillet fixture");
    };
    let set = |record_index, group_record_index, chord_length_owner_record_index, weight_owner| {
        DesignFilletSet {
            record_index,
            byte_offset: u64::from(record_index) * 100,
            frame_length: 97,
            group_record_index,
            law: DesignFilletSetLaw::Chordal {
                chord_length_owner_record_index,
            },
            tangency_weight_owner_record_index: Some(weight_owner),
            tangent_chain: Some(true),
            curvature_continuity: Some(false),
        }
    };
    slot.sets = Some(DesignFilletSetList {
        form: DesignFilletSetListForm::Compact,
        rolling_ball_corner: true,
        sets: vec![set(12, 100, 200, 206), set(13, 110, 203, 209)],
    });
    crate::test_support::with_decode_context(|service_ctx| {
        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let ctx = super::validation_ctx(&ir, &native, service_ctx);
        let mut findings = Vec::new();
        let groups = super::super::fillets::validate_fillet_sets(&ctx, &mut findings);
        assert!(findings.is_empty());
        assert!(groups.contains(&("f3d:Design/BulkStream.dat", 100)));
        assert!(groups.contains(&("f3d:Design/BulkStream.dat", 110)));
        super::super::fillets::validate_fillet_operand_groups(&ctx, &mut findings, &groups);
        assert!(findings.is_empty());
    });
}

/// The Fillet fixture whose prefix lists one full round of `group` with `member`.
pub(super) fn full_round_native(group: u32, member: u32) -> crate::native::F3dNative {
    use crate::records::{
        feature::{full_round::DesignFullRoundList, scope::DesignScopePayloadMut},
        topology::{
            construction::DesignConstructionOperandRole, extrude_selection::DesignOperandRole,
        },
    };
    let face = |record_index: u32| {
        cadmpeg_core::json!({
            "record_index": record_index,
            "byte_offset": 0,
            "recipe_record_index": record_index - 1,
            "parameters": [0.0, 0.0],
            "point": [0.0, 0.0, 0.0]
        })
    };
    let list: DesignFullRoundList = json::from_value(cadmpeg_core::json!({"rounds": [{
        "record_index": 99,
        "byte_offset": 0,
        "group_record_index": group,
        "selection": {
            "record_index": member,
            "byte_offset": 0,
            "asset_id": "00000000-0000-0000-0000-00000000000a",
            "context_id": "00000000-0000-0000-0000-00000000000b",
            "identity_record_indices": [],
            "tail_record_index": 1,
            "tail_word": 0,
            "tail_scalar": 0.0,
            "center": face(member + 4),
            "sides": [face(member + 6), face(member + 8)]
        }
    }]}))
    .unwrap();
    let mut native = native();
    native.design_construction_operand_groups[0].operand_role =
        DesignConstructionOperandRole::Other(DesignOperandRole::BODIES_A);
    let DesignScopePayloadMut::Fillet(slot) = native.design_parameter_scopes[0].payload_mut()
    else {
        panic!("fillet scope")
    };
    slot.full_rounds = Some(list);
    native
}

#[test]
fn a_full_round_names_the_one_member_of_its_face_group() {
    use crate::records::topology::{
        construction::DesignConstructionOperandRole, extrude_selection::DesignOperandRole,
    };
    let findings = |native: &crate::native::F3dNative| {
        super::findings_of(native, |ctx, findings| {
            super::super::fillets::validate_fillet_operand_groups(
                ctx,
                findings,
                &std::collections::HashSet::new(),
            );
        })
        .len()
    };
    assert_eq!(findings(&full_round_native(100, 101)), 0);
    assert_eq!(findings(&full_round_native(100, 102)), 1);
    assert_eq!(findings(&full_round_native(110, 111)), 0);
    let mut other_role = full_round_native(100, 101);
    other_role.design_construction_operand_groups[0].operand_role =
        DesignConstructionOperandRole::Other(DesignOperandRole::BODIES_B);
    assert_eq!(findings(&other_role), 1);
}
