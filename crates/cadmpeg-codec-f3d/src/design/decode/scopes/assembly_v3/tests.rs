// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::records::feature::scope::DesignScopePayloadMut;
use crate::records::identity::ReferenceRun;
use crate::records::parameters::DesignParameterOwnerWire;
use crate::test_support::indexed_header;

mod extended_tails;
mod fixed_spans;
mod owner_runs;
mod separate_joint;
mod short_closing;
mod skipped_wrapper_index;

const OTHER_GUID: &str = "11111111-1111-1111-1111-111111111111";
const EPS_ALIGNMENT: f64 = 1e-12;

fn reference(bytes: &mut Vec<u8>, index: u32, typed: bool) {
    bytes.push(1);
    bytes.extend(u64::from(index).to_le_bytes());
    if typed {
        bytes.extend(36_u32.to_le_bytes());
        bytes.extend(if index == 29 {
            "7F5A0426-1D2A-4DC4-9F06-58631F69D2F5".as_bytes()
        } else {
            OTHER_GUID.as_bytes()
        });
    }
    bytes.extend([0; 2]);
}

fn versioned_fixture(
    version: u32,
    reference_count: u32,
    typed: bool,
    expanded: bool,
    identity: bool,
    first_owner: u32,
) -> (
    Vec<u8>,
    DesignParameterScope,
    Vec<DesignParameterOwner>,
    StreamTypes<'static>,
) {
    named_fixture(
        version,
        reference_count,
        typed,
        expanded,
        identity,
        first_owner,
        "Assemble",
    )
}

/// The `versioned_fixture` scope storing family name `name`.
fn named_fixture(
    version: u32,
    reference_count: u32,
    typed: bool,
    expanded: bool,
    identity: bool,
    first_owner: u32,
    name: &str,
) -> (
    Vec<u8>,
    DesignParameterScope,
    Vec<DesignParameterOwner>,
    StreamTypes<'static>,
) {
    let extended = version >= 4;
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, if version == 5 { *b"332" } else { *b"499" }, 30);
    bytes.extend([0; 9]);
    bytes.push(u8::from(expanded));
    if expanded {
        bytes.extend([0; 4]);
    }
    bytes.extend([1, 0, 0]);
    if version == 5 {
        bytes.extend([0; 9]);
    } else if version == 4 {
        bytes.extend([0; 8]);
    }
    for (ordinal, index) in [10, 20].into_iter().enumerate() {
        reference(&mut bytes, index, typed);
        if extended {
            bytes.extend([0; 6]);
        }
        let omitted = identity && ordinal == 0;
        bytes.push(u8::from(omitted));
        if !omitted {
            let matrix = if ordinal == 0 {
                [
                    [1.0_f64, 0.0, 0.0, 0.0],
                    [0.0, 1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                    [0.0, 0.0, 0.0, 1.0],
                ]
            } else {
                [
                    [0.0, 1.0, 0.0, 3.0],
                    [1.0, 0.0, 0.0, -2.0],
                    [0.0, 0.0, -1.0, 4.0],
                    [0.0, 0.0, 0.0, 1.0],
                ]
            };
            for value in matrix.into_iter().flatten() {
                bytes.extend(value.to_le_bytes());
            }
        }
        if version == 5 {
            bytes.extend(crate::bytes::lp_utf16_bytes(OTHER_GUID).unwrap());
        }
    }
    bytes.extend([0; 4]);
    for lane in [0, 3, 1, 2] {
        reference(&mut bytes, 100 + 3 * (first_owner + lane), typed);
        if version == 5 && lane == 0 {
            bytes.extend([0; 2]);
        }
    }
    bytes.extend([0; 6]);
    bytes.extend(2_u32.to_le_bytes());
    reference(&mut bytes, 40, typed);
    reference(&mut bytes, 50, typed);
    reference(&mut bytes, 29, typed);
    bytes.extend(crate::bytes::lp_utf16_bytes(OTHER_GUID).unwrap());
    bytes.extend([0; 3]);
    let reference_count_offset = bytes.len();
    bytes.extend(reference_count.to_le_bytes());
    let mut refs = Vec::new();
    for ordinal in 0..reference_count {
        let index = 100 + 3 * ordinal;
        refs.push(Located {
            value: index,
            offset: u64_from_index(bytes.len() + 1),
        });
        reference(&mut bytes, index, typed);
    }
    bytes.extend(0_u32.to_le_bytes());
    let kind_offset = bytes.len() + 4;
    bytes.extend(crate::bytes::lp_utf16_bytes(name).unwrap());
    let feature_ordinal_offset = bytes.len();
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend([0; 15]);
    reference(&mut bytes, 60, typed);
    if extended {
        reference(&mut bytes, 63, typed);
    }
    let separator = usize::from(!typed && version == 3);
    bytes.extend(std::iter::repeat_n(0, separator));
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend(7_u32.to_le_bytes());
    bytes.extend(0_f64.to_le_bytes());
    bytes.extend(9_u32.to_le_bytes());
    reference(&mut bytes, 61, typed);
    if extended {
        bytes.extend([1, 0, 0]);
    } else {
        bytes.extend([0, 0]);
    }
    reference(&mut bytes, 62, typed);
    bytes.extend([0; 2]);
    let end = bytes.len();
    indexed_header(&mut bytes, if version == 5 { *b"264" } else { *b"498" }, 30);
    let mut scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#0",
        DesignFeatureKind::Assemble,
        30,
    );
    scope.class_tag = if version == 5 { "332" } else { "499" }
        .to_owned()
        .try_into()
        .unwrap();
    scope.paired_class_tag = if version == 5 { "264" } else { "498" }
        .to_owned()
        .try_into()
        .unwrap();
    scope
        .try_edit(|draft| {
            draft.byte_offset = 0;
            draft.frame_length = u64_from_index(end);
            draft.paired_byte_offset = u64_from_index(end);
            draft.reference_count_offset = u64_from_index(reference_count_offset);
            draft.reference_members = ReferenceRun::located(refs);
            draft.kind_offset = u64_from_index(kind_offset);
            draft.feature_ordinal_offset = u64_from_index(feature_ordinal_offset);
        })
        .unwrap();
    if name != "Assemble" {
        scope.source_kind = Some(name.to_owned());
    }
    let owners = (0..if extended { 4 } else { 12 })
        .map(|ordinal| {
            let index = 100 + 3 * ordinal;
            let evaluated_value = if ordinal == first_owner {
                std::f64::consts::FRAC_PI_2
            } else if ordinal == first_owner + 1 {
                2.0
            } else if ordinal == first_owner + 2 {
                -3.0
            } else if ordinal == first_owner + 3 {
                4.0
            } else {
                100.0
            };
            DesignParameterOwner::try_from(DesignParameterOwnerWire {
                id: format!("f3d:Design/BulkStream.dat:design-parameter-owner#{index}"),
                byte_offset: u64::from(index) * 200,
                frame_length: 104,
                class_tag: "457".to_owned().try_into().unwrap(),
                record_index: index,
                scope_record_index: 30,
                local_ordinal: ordinal,
                evaluated_value,
                evaluated_value_offset: u64::from(index) * 200 + 40,
                parameter_record_index: index + 1,
                owned_ordinal: ordinal,
                variant: Some(0),
                companion_record_index: index + 2,
            })
            .unwrap()
        })
        .collect();
    let mut types = (1..200)
        .map(|index| (index, (OTHER_GUID, 0)))
        .collect::<StreamTypes<'_>>();
    types.insert(
        29,
        (
            "7F5A0426-1D2A-4DC4-9F06-58631F69D2F5",
            match version {
                5 => 6,
                4 => 5,
                _ => 4,
            },
        ),
    );
    types.insert(30, (TYPE_GUID, version));
    (bytes, scope, owners, types)
}

fn fixture(
    typed: bool,
    expanded: bool,
    identity: bool,
    first_owner: u32,
) -> (
    Vec<u8>,
    DesignParameterScope,
    Vec<DesignParameterOwner>,
    StreamTypes<'static>,
) {
    versioned_fixture(3, 12, typed, expanded, identity, first_owner)
}

#[test]
fn version_five_grammar_selects_lanes_with_variable_reference_counts() {
    for count in [4, 7, 11, 14, 16] {
        for expanded in [false, true] {
            let (bytes, scope, owners, types) =
                versioned_fixture(5, count, false, expanded, false, 0);
            let grammar = parse(&bytes, &scope, &types).unwrap();
            assert_eq!(grammar.owners, [100, 109, 103, 106]);
            let expected_span = 377 + (u64::from(count) + 12) * 11 + 256 + 4 * u64::from(expanded);
            assert_eq!(scope.frame_length(), expected_span);
            let decoded = crate::test_support::with_decode_context(|ctx| {
                super::super::assembly_alignment::exact_assembly_alignment_with_types(
                    ctx,
                    &bytes,
                    &IndexedRecordOffsets::build(&bytes),
                    &scope,
                    &owners,
                    &types,
                )
            })
            .unwrap()
            .unwrap();
            assert!((decoded.angle() - std::f64::consts::FRAC_PI_2).abs() < EPS_ALIGNMENT);
            assert_eq!(decoded.offset(), [2.0, -3.0, 4.0]);
            assert_eq!(decoded.frame_sense, Some(DesignJointFrameSense::Opposed));
            assert!(valid_alignment(&scope, &decoded, &types, &owners));
            assert_eq!(
                relation_only(&scope, &decoded, &types),
                expected_span != u64_from_index(five::LEN)
            );
            let mut damaged = decoded.clone();
            if let Some(DesignAssemblyAlignmentForm::Frames { frames }) = damaged.form.as_mut() {
                frames[1].transform_offset += 1;
            }
            assert!(!valid_alignment(&scope, &damaged, &types, &owners));
        }
    }
}

#[test]
fn version_five_grammar_refuses_wrong_version_truncation_and_unproved_extensions() {
    let (bytes, scope, owners, mut types) = versioned_fixture(5, 7, false, true, false, 0);
    types.insert(30, (TYPE_GUID, 4));
    assert!(parse(&bytes, &scope, &types).is_none());
    types.insert(30, (TYPE_GUID, 3));
    assert!(parse(&bytes, &scope, &types).is_none());
    types.insert(30, (TYPE_GUID, 5));
    assert!(parse(&bytes[..bytes.len() - 12], &scope, &types).is_none());
    for offset in [28, 48, 496, 183] {
        let mut damaged = bytes.clone();
        damaged[offset] = 2;
        assert!(parse(&damaged, &scope, &types).is_none());
    }
    let mut extra_owners = owners.clone();
    let (_, _, additional, _) = fixture(false, true, false, 4);
    extra_owners.push(additional[4].clone());
    assert!(crate::test_support::with_decode_context(|ctx| alignment(
        ctx,
        &bytes,
        &IndexedRecordOffsets::build(&bytes),
        &scope,
        &extra_owners,
        &types
    ))
    .unwrap()
    .is_none());
    let decoded = crate::test_support::with_decode_context(|ctx| {
        alignment(
            ctx,
            &bytes,
            &IndexedRecordOffsets::build(&bytes),
            &scope,
            &owners,
            &types,
        )
    })
    .unwrap()
    .unwrap();
    assert!(!valid_alignment(&scope, &decoded, &types, &extra_owners));
    let mut extended = bytes.clone();
    let end = usize::try_from(scope.paired_byte_offset()).unwrap();
    extended.splice(end..end, [0; 22]);
    let mut extended_scope = scope;
    extended_scope
        .try_edit(|draft| {
            draft.paired_byte_offset += 22;
            draft.frame_length += 22;
        })
        .unwrap();
    assert!(parse(&extended, &extended_scope, &types).is_none());
    assert!(!valid_alignment(&extended_scope, &decoded, &types, &owners));
}

#[test]
fn version_three_grammar_consumes_compact_typed_and_identity_forms() {
    for (typed, expanded, identity) in [
        (false, false, false),
        (false, true, false),
        (true, true, false),
        (false, false, true),
        (true, true, true),
    ] {
        let (bytes, scope, _, types) = fixture(typed, expanded, identity, 8);
        let grammar = parse(&bytes, &scope, &types).unwrap();
        assert_eq!(grammar.stride, if typed { 51 } else { 11 });
        assert_eq!(grammar.owners, [124, 133, 127, 130]);
        assert_eq!(grammar.facing, DesignJointFrameSense::Opposed);
        if identity {
            assert_eq!(
                grammar.frames[0].transform_offset,
                grammar.frames[0].reference_offset + u64_from_index(grammar.stride - 1)
            );
        }
    }
}

#[test]
fn version_three_decoder_selects_owner_references_and_connector_facing() {
    for first_owner in [4, 8] {
        let (bytes, scope, owners, types) = fixture(false, true, true, first_owner);
        let decoded = crate::test_support::with_decode_context(|ctx| {
            super::super::assembly_alignment::exact_assembly_alignment_with_types(
                ctx,
                &bytes,
                &IndexedRecordOffsets::build(&bytes),
                &scope,
                &owners,
                &types,
            )
        })
        .unwrap()
        .unwrap();
        assert!((decoded.angle() - std::f64::consts::FRAC_PI_2).abs() < EPS_ALIGNMENT);
        assert_eq!(decoded.offset(), [2.0, -3.0, 4.0]);
        assert_eq!(decoded.frame_sense, Some(DesignJointFrameSense::Opposed));
        assert_eq!(decoded.owners[0].value, 100 + 3 * first_owner);
        assert_eq!(
            decoded.operand_frames().unwrap()[0].reference_record_index,
            10
        );
        let mut decoded_scope = scope.clone();
        if let DesignScopePayloadMut::Assemble(slot) = decoded_scope.payload_mut() {
            *slot = Some(decoded);
        }
        assert!(valid_alignment(
            &decoded_scope,
            decoded_scope.assembly_alignment().unwrap(),
            &types,
            &owners
        ));
    }
}

#[test]
fn version_three_grammar_refuses_wrong_types_versions_and_truncated_spans() {
    let (bytes, scope, _, mut types) = fixture(false, false, false, 4);
    types.insert(30, (OTHER_GUID, 3));
    assert!(parse(&bytes, &scope, &types).is_none());
    types.insert(30, (TYPE_GUID, 4));
    assert!(parse(&bytes, &scope, &types).is_none());
    types.insert(29, ("7F5A0426-1D2A-4DC4-9F06-58631F69D2F5", 4));
    types.insert(30, (TYPE_GUID, 3));
    assert!(parse(&bytes[..bytes.len() - 12], &scope, &types).is_none());
    let mut damaged = bytes;
    damaged[20] = 2;
    assert!(parse(&damaged, &scope, &types).is_none());
}

fn append_paths(bytes: &mut Vec<u8>, types: &mut StreamTypes<'static>) {
    append_locator_paths(bytes, types, None);
}

fn append_locator_paths(
    bytes: &mut Vec<u8>,
    types: &mut StreamTypes<'static>,
    wide: Option<(bool, u32)>,
) {
    for locator in [40, 50] {
        indexed_header(bytes, *b"497", locator);
        if let Some((null, word)) = wide {
            bytes.extend([0; 28]);
            bytes.extend(word.to_le_bytes());
            bytes.extend([0; 13]);
            if null {
                bytes.push(0);
            } else {
                reference(bytes, 10, false);
            }
            bytes.push(0);
            for row in 0..4 {
                for column in 0..4 {
                    bytes.extend(f64::from(u8::from(row == column)).to_le_bytes());
                }
            }
            bytes.push(0);
        } else {
            bytes.extend([0; 10]);
            reference(bytes, 10, false);
            bytes.extend([1, 0]);
        }
        reference(bytes, 30, false);
        reference(bytes, locator + 2, false);
        bytes.extend(2_u32.to_le_bytes());
        bytes.extend([0; 2]);
        indexed_header(bytes, *b"496", locator + 1);
        bytes.extend([0; 10]);
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend(crate::bytes::lp_utf16_bytes(OTHER_GUID).unwrap());
        for _ in 0..2 {
            bytes.extend(crate::bytes::lp_utf16_bytes(OTHER_GUID).unwrap());
        }
        bytes.extend(2_u64.to_le_bytes());
        for _ in 0..2 {
            bytes.extend(crate::bytes::lp_utf16_bytes(OTHER_GUID).unwrap());
        }
        bytes.extend(2_u32.to_le_bytes());
        bytes.extend([0; 8]);
        indexed_header(bytes, *b"495", locator + 2);
        bytes.extend([0; 10]);
        bytes.push(1);
        bytes.extend(1_u32.to_le_bytes());
        reference(bytes, locator + 1, false);
        types.insert(
            u64::from(locator),
            (
                super::super::assembly_operand_paths::WIDE_PATH_LOCATOR_TYPE_GUID,
                if wide.is_some() { 5 } else { 3 },
            ),
        );
        types.insert(
            u64::from(locator + 1),
            (
                crate::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID,
                4,
            ),
        );
    }
    indexed_header(bytes, *b"494", 200);
}

#[test]
fn version_three_decoder_keeps_qualified_scope_connectors_and_reports_partial_binding() {
    let (mut bytes, mut scope, owners, mut types) = fixture(false, true, true, 8);
    append_paths(&mut bytes, &mut types);
    let records = IndexedRecordOffsets::build(&bytes);
    let decoded = crate::test_support::with_decode_context(|ctx| {
        super::super::assembly_alignment::exact_assembly_alignment_with_types(
            ctx, &bytes, &records, &scope, &owners, &types,
        )
    })
    .unwrap()
    .unwrap();
    assert!(matches!(
        decoded.form,
        Some(DesignAssemblyAlignmentForm::Qualified(_))
    ));
    assert!(valid_alignment(&scope, &decoded, &types, &owners));
    assert_eq!(decoded.offset(), [2.0, -3.0, 4.0]);
    assert_eq!(decoded.frame_sense, Some(DesignJointFrameSense::Opposed));
    let expected: crate::records::sketch_placement::SketchPlacementMatrix = [
        [0.0, 1.0, 0.0, 3.0],
        [1.0, 0.0, 0.0, -2.0],
        [0.0, 0.0, -1.0, 4.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
    .try_into()
    .unwrap();
    assert_eq!(decoded.operand_frames().unwrap()[1].transform, expected);
    let mut changed = decoded.clone();
    if let Some(DesignAssemblyAlignmentForm::Qualified(operands)) = changed.form.as_mut() {
        operands[0].frame.transform_offset += 1;
    }
    assert!(!valid_alignment(&scope, &changed, &types, &owners));
    let grammar = parse(&bytes, &scope, &types).unwrap();
    let joint_at = grammar.locator_offsets[1] + grammar.stride;
    bytes[joint_at + 1..joint_at + 9].copy_from_slice(&28_u64.to_le_bytes());
    types.insert(28, ("7F5A0426-1D2A-4DC4-9F06-58631F69D2F5", 4));
    let partial = crate::test_support::with_decode_context(|ctx| {
        super::super::assembly_alignment::exact_assembly_alignment_with_types(
            ctx, &bytes, &records, &scope, &owners, &types,
        )
    })
    .unwrap()
    .unwrap();
    assert!(matches!(
        partial.form,
        Some(DesignAssemblyAlignmentForm::Frames { .. })
    ));
    if let DesignScopePayloadMut::Assemble(slot) = scope.payload_mut() {
        *slot = Some(partial);
    }
    assert!(!joint_binds_after_merge(&scope, &types));
    let projection = crate::design::assembly::project_assembly_joints(
        &[scope],
        &[],
        &crate::design::components::ComponentInserts::decide(&[], &[], &[]),
        &[],
    );
    assert_eq!(projection.joints.len(), 1);
    let joint = &projection.joints[0];
    let connectors = &joint.connectors;
    assert_eq!(
        connectors[0].operand.object,
        "f3d:Design/BulkStream.dat:design-parameter-scope#0"
    );
    assert_eq!(
        connectors[1].operand.object,
        "f3d:Design/BulkStream.dat:design-parameter-scope#0"
    );
    assert_eq!(
        connectors[0].operand.subelements,
        ["construction-record#10"]
    );
    assert_eq!(
        connectors[1].operand.subelements,
        ["construction-record#20"]
    );
    for connector in connectors {
        assert_eq!(
            connector.operand.container,
            crate::records::feature::scope_joint::OperandContainer::External { document: None }
        );
    }
    let rows = connectors[1].frame.rows();
    for (actual, expected) in [rows[0][3], rows[1][3], rows[2][3]]
        .into_iter()
        .zip([30.0, -20.0, 40.0])
    {
        assert!((actual - expected).abs() < EPS_ALIGNMENT);
    }
    assert_eq!(
        joint.sense,
        Some(crate::records::feature::assembly::DesignJointFrameSense::Opposed)
    );
    let crate::records::feature::scope_joint::JointForm::Fixed { angle, offset, .. } = &joint.form
    else {
        panic!("fixed relation with scope alignment");
    };
    assert!((angle.get() - std::f64::consts::FRAC_PI_2).abs() < EPS_ALIGNMENT);
    for (actual, expected) in offset.iter().zip([20.0, -30.0, 40.0]) {
        assert!((actual.get() - expected).abs() < EPS_ALIGNMENT);
    }
    for code in [
        crate::loss::F3dLossCode::AssemblyConnectorOperandsAssumed,
        crate::loss::F3dLossCode::AssemblyMotionBindingAssumed,
        crate::loss::F3dLossCode::AssemblyJointActivationAssumed,
    ] {
        assert!(projection
            .losses
            .iter()
            .any(|loss| loss.code == code.kind()));
    }
}

#[test]
fn version_three_nonzero_tail_state_projects_with_assumed_operand_context() {
    for state in [[0, 1], [1, 0], [1, 1]] {
        let (mut bytes, mut scope, owners, mut types) = fixture(false, false, false, 4);
        append_paths(&mut bytes, &mut types);
        let records = IndexedRecordOffsets::build(&bytes);
        assert!(matches!(
            crate::test_support::with_decode_context(|ctx| alignment(
                ctx, &bytes, &records, &scope, &owners, &types
            ))
            .unwrap()
            .unwrap()
            .form,
            Some(DesignAssemblyAlignmentForm::Qualified(_))
        ));
        let end = usize::try_from(scope.paired_byte_offset()).unwrap();
        let state_at = end - 11 - 4;
        bytes[state_at..state_at + 2].copy_from_slice(&state);
        assert_eq!(parse(&bytes, &scope, &types).unwrap().tail_state, state);
        let records = IndexedRecordOffsets::build(&bytes);
        let decoded = crate::test_support::with_decode_context(|ctx| {
            alignment(ctx, &bytes, &records, &scope, &owners, &types)
        })
        .unwrap()
        .unwrap();
        assert!(matches!(
            decoded.form,
            Some(DesignAssemblyAlignmentForm::Frames { .. })
        ));
        if let DesignScopePayloadMut::Assemble(slot) = scope.payload_mut() {
            *slot = Some(decoded);
        }
        let projection = crate::design::assembly::project_assembly_joints(
            &[scope],
            &[],
            &crate::design::components::ComponentInserts::decide(&[], &[], &[]),
            &[],
        );
        assert_eq!(projection.joints.len(), 1);
        assert!(projection
            .losses
            .iter()
            .any(|loss| loss.code
                == crate::loss::F3dLossCode::AssemblyConnectorOperandsAssumed.kind()));
    }
}

#[test]
fn version_five_decoder_keeps_connector_frames_with_qualified_paths() {
    let (mut bytes, scope, owners, mut types) = versioned_fixture(5, 7, false, false, false, 0);
    append_paths(&mut bytes, &mut types);
    let decoded = crate::test_support::with_decode_context(|ctx| {
        super::super::assembly_alignment::exact_assembly_alignment_with_types(
            ctx,
            &bytes,
            &IndexedRecordOffsets::build(&bytes),
            &scope,
            &owners,
            &types,
        )
    })
    .unwrap()
    .unwrap();
    assert!(matches!(
        decoded.form,
        Some(DesignAssemblyAlignmentForm::Qualified(_))
    ));
    assert!(valid_alignment(&scope, &decoded, &types, &owners));
    assert_eq!(
        std::array::from_fn::<_, 3, _>(
            |axis| decoded.operand_frames().unwrap()[1].transform[axis][3]
        ),
        [3.0, -2.0, 4.0]
    );
}

#[test]
fn a_nonzero_path_pair_word_projects_the_joint_and_charges_the_assumption() {
    let project = |word: u8| {
        let (mut bytes, mut scope, owners, mut types) =
            versioned_fixture(5, 7, false, false, false, 0);
        append_paths(&mut bytes, &mut types);
        let mut closing = Vec::new();
        indexed_header(&mut closing, *b"495", 0);
        let mut tail = 2_u32.to_le_bytes().to_vec();
        tail.extend([0; 8]);
        tail.extend(&closing[..7]);
        let words = bytes
            .windows(tail.len())
            .enumerate()
            .filter(|(_, window)| *window == tail.as_slice())
            .map(|(at, _)| at + 4)
            .collect::<Vec<_>>();
        assert_eq!(words.len(), 2);
        for at in words {
            bytes[at] = word;
        }
        let decoded = crate::test_support::with_decode_context(|ctx| {
            alignment(
                ctx,
                &bytes,
                &IndexedRecordOffsets::build(&bytes),
                &scope,
                &owners,
                &types,
            )
        })
        .unwrap()
        .unwrap();
        let words = decoded
            .operand_path_refs()
            .unwrap()
            .iter()
            .map(|path| {
                path.identity_pair_words()
                    .iter()
                    .map(|word| word.value)
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        assert_eq!(words, [[0, u32::from(word)]; 2]);
        if let DesignScopePayloadMut::Assemble(slot) = scope.payload_mut() {
            *slot = Some(decoded);
        }
        crate::design::assembly::project_assembly_joints(
            &[scope],
            &[],
            &crate::design::components::ComponentInserts::decide(&[], &[], &[]),
            &[],
        )
    };
    let zero = project(0);
    let one = project(1);
    assert_eq!(zero.joints.len(), 1);
    assert_eq!(one.joints, zero.joints);
    let word_losses = |projection: &crate::design::assembly::AssemblyJointProjection| {
        projection
            .losses
            .iter()
            .filter(|loss| {
                loss.code == crate::loss::F3dLossCode::AssemblyOperandPathWordAssumed.kind()
            })
            .count()
    };
    assert_eq!(word_losses(&zero), 0);
    assert_eq!(word_losses(&one), 1);
}

#[test]
fn version_five_compact_identity_at_legacy_length_remains_a_relation() {
    let (bytes, scope, owners, types) = versioned_fixture(5, 28, false, false, true, 0);
    assert_eq!(scope.frame_length(), u64_from_index(five::LEN));
    let decoded = crate::test_support::with_decode_context(|ctx| {
        alignment(
            ctx,
            &bytes,
            &IndexedRecordOffsets::build(&bytes),
            &scope,
            &owners,
            &types,
        )
    })
    .unwrap()
    .unwrap();
    assert!(valid_alignment(&scope, &decoded, &types, &owners));
    assert!(relation_only(&scope, &decoded, &types));
}

#[test]
fn version_five_locator_matrix_forms_qualify_validate_and_project() {
    for (null, word) in [(true, 2), (true, 3), (false, 2), (false, 3)] {
        let (mut bytes, mut scope, owners, mut types) =
            versioned_fixture(5, 7, false, false, false, 0);
        append_locator_paths(&mut bytes, &mut types, Some((null, word)));
        let decoded = crate::test_support::with_decode_context(|ctx| {
            alignment(
                ctx,
                &bytes,
                &IndexedRecordOffsets::build(&bytes),
                &scope,
                &owners,
                &types,
            )
        })
        .unwrap()
        .unwrap();
        assert!(matches!(
            decoded.form,
            Some(DesignAssemblyAlignmentForm::Qualified(_))
        ));
        assert!(valid_alignment(&scope, &decoded, &types, &owners));
        let frames = decoded.operand_frames().unwrap();
        assert_eq!(frames[0].reference_record_index, 10);
        assert_eq!(frames[1].reference_record_index, 20);
        assert_eq!(frames[1].transform[0][3], 3.0);
        if let DesignScopePayloadMut::Assemble(slot) = scope.payload_mut() {
            *slot = Some(decoded);
        }
        let projected = crate::design::assembly::project_assembly_joints(
            &[scope],
            &[],
            &crate::design::components::ComponentInserts::default(),
            &[],
        );
        assert_eq!(projected.joints.len(), 1);
    }
}

#[test]
fn version_five_locator_wrong_word_and_span_project_with_assumed_operand_context() {
    for wrong_span in [false, true] {
        let (mut bytes, mut scope, owners, mut types) =
            versioned_fixture(5, 7, false, false, false, 0);
        let locator_at = bytes.len();
        append_locator_paths(
            &mut bytes,
            &mut types,
            Some((true, if wrong_span { 2 } else { 4 })),
        );
        if wrong_span {
            bytes.insert(locator_at + 215, 0);
        }
        let decoded = crate::test_support::with_decode_context(|ctx| {
            alignment(
                ctx,
                &bytes,
                &IndexedRecordOffsets::build(&bytes),
                &scope,
                &owners,
                &types,
            )
        })
        .unwrap()
        .unwrap();
        assert!(matches!(
            decoded.form,
            Some(DesignAssemblyAlignmentForm::Frames { .. })
        ));
        assert!(valid_alignment(&scope, &decoded, &types, &owners));
        if let DesignScopePayloadMut::Assemble(slot) = scope.payload_mut() {
            *slot = Some(decoded);
        }
        let projection = crate::design::assembly::project_assembly_joints(
            &[scope],
            &[],
            &crate::design::components::ComponentInserts::default(),
            &[],
        );
        assert_eq!(projection.joints.len(), 1);
        assert_eq!(
            projection
                .losses
                .iter()
                .filter(|loss| loss.code
                    == crate::loss::F3dLossCode::AssemblyConnectorOperandsAssumed.kind())
                .count(),
            1
        );
    }
}

#[test]
fn version_three_span_counts_each_unit_of_the_stored_family_name() {
    let span = |name: &str| {
        let (bytes, scope, owners, types) = named_fixture(3, 12, false, false, false, 8, name);
        let decoded = crate::test_support::with_decode_context(|ctx| {
            alignment(
                ctx,
                &bytes,
                &IndexedRecordOffsets::build(&bytes),
                &scope,
                &owners,
                &types,
            )
        })
        .unwrap()
        .unwrap_or_else(|| panic!("the alignment of a scope named {name}"));
        assert!(valid_alignment(&scope, &decoded, &types, &owners), "{name}");
        scope.frame_length()
    };
    let units = u64_from_index("Zusammenfügen".encode_utf16().count());
    assert_eq!(span("Zusammenfügen"), span("Assemble") + 2 * (units - 8));
}

#[test]
fn version_four_grammar_reads_the_compact_extended_prologue_and_tail_marker() {
    for name in ["Assemble", "Zusammenfügen"] {
        for count in [4, 14, 22] {
            let (bytes, scope, owners, types) =
                named_fixture(4, count, false, false, false, 0, name);
            let units = u64_from_index(name.encode_utf16().count());
            assert_eq!(
                scope.frame_length(),
                222 + (u64::from(count) + 12) * 11 + 256 + 2 * units - 16
            );
            let grammar = parse(&bytes, &scope, &types).expect("version-4 grammar");
            assert_eq!(grammar.owners, [100, 109, 103, 106]);
            assert_eq!(grammar.tail_state, [0, 0]);
            assert_eq!(grammar.joint, 29);
            let decoded = crate::test_support::with_decode_context(|ctx| {
                alignment(
                    ctx,
                    &bytes,
                    &IndexedRecordOffsets::build(&bytes),
                    &scope,
                    &owners,
                    &types,
                )
            })
            .unwrap()
            .expect("version-4 alignment");
            assert!(valid_alignment(&scope, &decoded, &types, &owners));
            assert_eq!(decoded.offset(), [2.0, -3.0, 4.0]);
        }
    }
}

#[test]
fn version_four_joint_with_a_zero_tail_projects_as_assumed_active() {
    let (mut bytes, mut scope, owners, mut types) = versioned_fixture(4, 7, false, false, false, 0);
    append_locator_paths(&mut bytes, &mut types, Some((false, 2)));
    let decoded = crate::test_support::with_decode_context(|ctx| {
        alignment(
            ctx,
            &bytes,
            &IndexedRecordOffsets::build(&bytes),
            &scope,
            &owners,
            &types,
        )
    })
    .unwrap()
    .unwrap();
    assert!(matches!(
        decoded.form,
        Some(DesignAssemblyAlignmentForm::Qualified(_))
    ));
    if let DesignScopePayloadMut::Assemble(slot) = scope.payload_mut() {
        *slot = Some(decoded);
    }
    let projected = crate::design::assembly::project_assembly_joints(
        &[scope],
        &[],
        &crate::design::components::ComponentInserts::default(),
        &[],
    );
    assert_eq!(projected.joints.len(), 1);
    let [activation] = projected.losses.as_slice() else {
        panic!("one activation loss");
    };
    assert_eq!(
        activation.code,
        crate::loss::F3dLossCode::AssemblyJointActivationAssumed.kind()
    );
    assert!(activation.message.starts_with("1 projected"));
}

#[test]
fn version_four_grammar_refuses_other_versions_markers_and_names() {
    let (bytes, scope, _, mut types) =
        named_fixture(4, 14, false, false, false, 0, "Zusammenfügen");
    for version in [3, 5, 6] {
        types.insert(30, (TYPE_GUID, version));
        assert!(parse(&bytes, &scope, &types).is_none(), "{version}");
    }
    types.insert(30, (TYPE_GUID, 4));
    types.insert(29, ("7F5A0426-1D2A-4DC4-9F06-58631F69D2F5", 6));
    assert!(parse(&bytes, &scope, &types).is_none());
    types.insert(29, ("7F5A0426-1D2A-4DC4-9F06-58631F69D2F5", 5));
    let end = usize::try_from(scope.paired_byte_offset()).unwrap();
    let mut marker = bytes.clone();
    marker[end - 16] = 0;
    assert!(parse(&marker, &scope, &types).is_none());
    let mut renamed = scope.clone();
    renamed.source_kind = Some("Zusammenfugen".to_owned());
    assert!(parse(&bytes, &renamed, &types).is_none());
    let (five_bytes, five_scope, _, mut five_types) =
        versioned_fixture(5, 14, false, false, false, 0);
    five_types.insert(30, (TYPE_GUID, 4));
    assert!(parse(&five_bytes, &five_scope, &five_types).is_none());
}

#[test]
fn version_four_connectors_cover_identity_expansion_and_plain_references() {
    for expanded in [false, true] {
        for identity in [false, true] {
            let (bytes, scope, owners, types) =
                versioned_fixture(4, 4, false, expanded, identity, 0);
            assert_eq!(
                scope.frame_length(),
                654 + 4 * u64::from(expanded) - 128 * u64::from(identity)
            );
            let grammar = parse(&bytes, &scope, &types).unwrap();
            assert_eq!(grammar.frames[0].reference_record_index, 10);
            assert_eq!(grammar.frames[1].reference_record_index, 20);
            let decoded = crate::test_support::with_decode_context(|ctx| {
                alignment(
                    ctx,
                    &bytes,
                    &IndexedRecordOffsets::build(&bytes),
                    &scope,
                    &owners,
                    &types,
                )
            })
            .unwrap()
            .unwrap();
            assert!(valid_alignment(&scope, &decoded, &types, &owners));
            for end in 0..bytes.len() {
                assert!(parse(&bytes[..end], &scope, &types).is_none());
            }
            let first = usize::try_from(grammar.frames[0].reference_offset - 1).unwrap();
            let mut typed_bytes = bytes.clone();
            let mut typed_reference = Vec::new();
            reference(&mut typed_reference, 10, true);
            typed_bytes.splice(first..first + 11, typed_reference);
            let mut typed_scope = scope.clone();
            typed_scope
                .try_edit(|draft| {
                    draft.frame_length += 40;
                    draft.paired_byte_offset += 40;
                    draft.reference_count_offset += 40;
                    draft.kind_offset += 40;
                    draft.feature_ordinal_offset += 40;
                    draft.reference_members = ReferenceRun::located(
                        scope
                            .reference_members()
                            .values()
                            .zip(scope.reference_members().offsets())
                            .map(|(value, offset)| Located {
                                value: *value,
                                offset: *offset + 40,
                            })
                            .collect(),
                    );
                })
                .unwrap();
            assert!(parse(&typed_bytes, &typed_scope, &types).is_none());
        }
    }
}

#[test]
fn version_four_connectors_accept_five_zero_bytes_with_complete_scope_links() {
    for expanded in [false, true] {
        for identity in [false, true] {
            let (mut bytes, mut scope, owners, types) =
                versioned_fixture(4, 4, false, expanded, identity, 0);
            let grammar = parse(&bytes, &scope, &types).unwrap();
            let mut removed = grammar
                .frames
                .map(|frame| usize::try_from(frame.reference_offset - 1).unwrap() + 11);
            removed.sort_unstable();
            for at in removed.into_iter().rev() {
                assert_eq!(bytes.remove(at), 0);
            }
            let references = ReferenceRun::located(
                scope
                    .reference_members()
                    .values()
                    .zip(scope.reference_members().offsets())
                    .map(|(value, offset)| Located {
                        value: *value,
                        offset: *offset - 2,
                    })
                    .collect(),
            );
            scope
                .try_edit(|draft| {
                    draft.frame_length -= 2;
                    draft.paired_byte_offset -= 2;
                    draft.reference_count_offset -= 2;
                    draft.kind_offset -= 2;
                    draft.feature_ordinal_offset -= 2;
                    draft.reference_members = references;
                })
                .unwrap();
            let grammar = parse(&bytes, &scope, &types).expect("five-zero connector prefix");
            assert_eq!(grammar.frames[0].reference_record_index, 10);
            assert_eq!(grammar.frames[1].reference_record_index, 20);
            let decoded = crate::test_support::with_decode_context(|ctx| {
                alignment(
                    ctx,
                    &bytes,
                    &IndexedRecordOffsets::build(&bytes),
                    &scope,
                    &owners,
                    &types,
                )
            })
            .unwrap()
            .unwrap();
            assert!(valid_alignment(&scope, &decoded, &types, &owners));
            let zero = usize::try_from(grammar.frames[0].reference_offset - 1).unwrap() + 11;
            bytes[zero] = 1;
            assert!(parse(&bytes, &scope, &types).is_none());
        }
    }
}

#[test]
fn version_four_expanded_connector_guids_preserve_frames_and_alignment() {
    let (mut bytes, mut scope, owners, types) = versioned_fixture(4, 4, false, true, false, 0);
    let guid = crate::bytes::lp_utf16_bytes(OTHER_GUID).unwrap();
    for at in [
        four_guid::FIRST_CONNECTOR_GUID,
        four_guid::SECOND_CONNECTOR_GUID,
    ] {
        bytes.splice(at..at, guid.iter().copied());
    }
    scope
        .try_edit(|draft| {
            draft.frame_length += 152;
            draft.paired_byte_offset += 152;
            draft.reference_count_offset += 152;
            draft.kind_offset += 152;
            draft.feature_ordinal_offset += 152;
            draft.reference_members = ReferenceRun::located(
                draft
                    .reference_members
                    .values()
                    .zip(draft.reference_members.offsets())
                    .map(|(value, offset)| Located {
                        value: *value,
                        offset: offset + 152,
                    })
                    .collect(),
            );
        })
        .unwrap();
    assert_eq!(scope.frame_length(), u64_from_index(four_guid::LEN));
    let grammar = parse(&bytes, &scope, &types).unwrap();
    assert_eq!(grammar.frames[0].transform_offset, 54);
    assert_eq!(grammar.frames[1].transform_offset, 276);
    crate::test_support::with_decode_context(|ctx| {
        let decoded = alignment(
            ctx,
            &bytes,
            &IndexedRecordOffsets::build(&bytes),
            &scope,
            &owners,
            &types,
        )
        .unwrap()
        .unwrap();
        assert!(valid_alignment(&scope, &decoded, &types, &owners));
        assert!(decoded.operand_frames().is_some());
    });
    bytes[four_guid::FIRST_CONNECTOR_GUID] = 0;
    assert!(parse(&bytes, &scope, &types).is_none());
}

/// What a joint scope with stored state bytes states.
struct StatedJoint {
    scope: DesignParameterScope,
    alignment: Option<DesignAssemblyAlignment>,
    /// The codes of the losses of its tail state.
    assumed: Vec<cadmpeg_ir::report::loss::LossKind>,
}

/// A version-`version` joint with paths, whose three state bytes are `state`
/// and whose no-result and rolled-back flags are `flags`.
fn joint_with_state(version: u32, state: [u8; 3], flags: [u8; 2]) -> StatedJoint {
    joint_with_marker(version, state, None, flags)
}

/// As [`joint_with_state`], with `marker` in the byte before the two flags.
fn joint_with_marker(
    version: u32,
    state: [u8; 3],
    marker: Option<u8>,
    flags: [u8; 2],
) -> StatedJoint {
    let (mut bytes, scope, owners, mut types) =
        versioned_fixture(version, 7, false, false, false, 0);
    if version == 4 {
        append_locator_paths(&mut bytes, &mut types, Some((false, 2)));
    } else {
        append_paths(&mut bytes, &mut types);
    }
    // The ordinal, eight zero bytes and the associated-reference count precede
    // the state bytes.
    let state_at = usize::try_from(scope.feature_ordinal_offset()).unwrap() + 16;
    bytes[state_at..state_at + 3].copy_from_slice(&state);
    // A reference and two zero bytes follow the two flags.
    let end = usize::try_from(scope.paired_byte_offset()).unwrap();
    let flags_at = end - 2 - 11 - 2;
    bytes[flags_at..flags_at + 2].copy_from_slice(&flags);
    if let Some(marker) = marker {
        bytes[flags_at - 1] = marker;
    }
    let alignment = crate::test_support::with_decode_context(|ctx| {
        alignment(
            ctx,
            &bytes,
            &IndexedRecordOffsets::build(&bytes),
            &scope,
            &owners,
            &types,
        )
    })
    .unwrap();
    let assumed = super::assumed_tail_state(&bytes, &scope, &types)
        .into_iter()
        .map(|loss| loss.code)
        .collect();
    StatedJoint {
        scope,
        alignment,
        assumed,
    }
}

fn has_paths(joint: &StatedJoint) -> bool {
    matches!(
        joint.alignment.as_ref().unwrap().form,
        Some(DesignAssemblyAlignmentForm::Qualified(_))
    )
}

#[test]
fn a_suppressed_joint_keeps_its_connector_frames_and_paths() {
    for version in [3, 5] {
        let active = joint_with_state(version, [0; 3], [0; 2]);
        assert!(has_paths(&active));
        assert!(active.assumed.is_empty());
        for state in [[1, 0, 0], [0, 1, 0], [1, 1, 0]] {
            let suppressed = joint_with_state(version, state, [1, 0]);
            assert_eq!(
                suppressed.alignment, active.alignment,
                "version {version}, state {state:?}"
            );
            let settled =
                [(3, [0, 1, 0]), (3, [1, 1, 0]), (5, [1, 1, 0])].contains(&(version, state));
            assert_eq!(
                suppressed.assumed,
                (!settled)
                    .then(|| crate::loss::F3dLossCode::AssemblyJointSuppressionAssumed.kind())
                    .into_iter()
                    .collect::<Vec<_>>(),
                "version {version}, state {state:?}"
            );
        }
        assert_eq!(
            joint_with_state(version, [1, 1, 0], [1, 1]).assumed,
            [crate::loss::F3dLossCode::AssemblyJointSuppressionAssumed.kind()]
        );
    }
}

#[test]
fn a_version_five_tail_stores_a_marker_before_the_no_result_and_rolled_back_flags() {
    let (bytes, scope, _, types) = versioned_fixture(5, 7, false, false, false, 0);
    let end = usize::try_from(scope.paired_byte_offset()).unwrap();
    let marker_at = end - 2 - 11 - 3;
    let flags = |stored: [u8; 3]| {
        let mut bytes = bytes.clone();
        bytes[marker_at..marker_at + 3].copy_from_slice(&stored);
        parse(&bytes, &scope, &types).map(|grammar| grammar.tail_state)
    };
    assert_eq!(flags([1, 0, 0]), Some([0, 0]));
    assert_eq!(flags([1, 1, 0]), Some([1, 0]));
    assert_eq!(flags([1, 0, 1]), Some([0, 1]));
    assert_eq!(flags([1, 1, 1]), Some([1, 1]));
    assert_eq!(flags([0, 0, 0]), Some([0, 0]));
    assert_eq!(flags([0, 1, 0]), Some([1, 0]));
    assert_eq!(flags([2, 0, 0]), None);
    assert_eq!(flags([1, 2, 0]), None);
}

#[test]
fn a_version_five_tail_with_a_zero_marker_keeps_its_joint_and_names_the_marker() {
    use crate::loss::F3dLossCode::{AssemblyNoResultPathsAssumed, AssemblyTailMarkerAssumed};
    let active = joint_with_state(5, [0; 3], [0; 2]);
    let unmarked = joint_with_marker(5, [0; 3], Some(0), [0, 0]);
    assert!(has_paths(&unmarked));
    assert_eq!(unmarked.alignment, active.alignment);
    assert_eq!(unmarked.assumed, [AssemblyTailMarkerAssumed.kind()]);
    let without_result = joint_with_marker(5, [0; 3], Some(0), [1, 0]);
    assert_eq!(without_result.alignment, active.alignment);
    assert_eq!(
        without_result.assumed,
        [
            AssemblyTailMarkerAssumed.kind(),
            AssemblyNoResultPathsAssumed.kind()
        ]
    );
    for (version, state, marker) in [(4, [0; 3], 0), (5, [1, 1, 0], 0), (5, [0; 3], 2)] {
        let refused = joint_with_marker(version, state, Some(marker), [1, 0]);
        assert_eq!(refused.alignment, None, "version {version}, {state:?}");
        assert!(refused.assumed.is_empty());
    }
}

#[test]
fn a_joint_without_a_result_that_is_not_suppressed_assumes_no_suppression() {
    for state in [[0, 0, 0], [0, 0, 1]] {
        for version in [3, 4] {
            let joint = joint_with_state(version, state, [1, 0]);
            assert!(!has_paths(&joint), "version {version}, state {state:?}");
            assert!(joint.assumed.is_empty());
        }
        let joint = joint_with_state(5, state, [1, 0]);
        assert!(has_paths(&joint), "version 5, state {state:?}");
        assert_eq!(
            joint.assumed,
            [crate::loss::F3dLossCode::AssemblyNoResultPathsAssumed.kind()]
        );
    }
}

#[test]
fn a_joint_with_an_unproven_state_form_stays_native() {
    let cases: [(&[u32], [u8; 3], [u8; 2]); 11] = [
        // A suppressed version-4 scope.
        (&[4], [1, 0, 0], [1, 0]),
        (&[4], [0, 1, 0], [1, 0]),
        (&[4], [1, 1, 0], [1, 0]),
        // A set state byte without the no-result flag.
        (&[3, 4, 5], [1, 0, 0], [0, 0]),
        (&[3, 4, 5], [0, 1, 0], [0, 0]),
        (&[3, 4, 5], [1, 1, 0], [0, 1]),
        (&[3, 4, 5], [0, 0, 1], [0, 0]),
        // State byte 2 in a suppressed scope.
        (&[3, 4, 5], [1, 0, 1], [1, 0]),
        (&[3, 4, 5], [0, 1, 1], [1, 0]),
        (&[3, 4, 5], [1, 1, 1], [1, 0]),
        // A state byte above 1.
        (&[3, 4, 5], [2, 0, 0], [1, 0]),
    ];
    for (versions, state, flags) in cases {
        for version in versions {
            let joint = joint_with_state(*version, state, flags);
            assert_eq!(
                joint.alignment, None,
                "version {version}, state {state:?}, flags {flags:?}"
            );
            assert!(joint.assumed.is_empty());
        }
    }
}

#[test]
fn a_joint_that_its_scope_states_suppressed_is_not_assumed_active() {
    for (version, suppressed) in [(3, false), (3, true), (4, false), (5, false), (5, true)] {
        let StatedJoint {
            mut scope,
            alignment,
            ..
        } = joint_with_state(
            version,
            [0, u8::from(suppressed), 0],
            [u8::from(suppressed), 0],
        );
        if let DesignScopePayloadMut::Assemble(slot) = scope.payload_mut() {
            *slot = alignment;
        }
        scope.tail_flags = Some(crate::records::feature::scope::DesignScopeTailFlags {
            suppression: [false, suppressed],
            unevaluated: false,
            wide_state: None,
            state_offset: 0,
            no_result: suppressed,
            no_result_offset: 0,
            rolled_back: false,
            envelope_offset: None,
        });
        let projected = crate::design::assembly::project_assembly_joints(
            &[scope],
            &[],
            &crate::design::components::ComponentInserts::default(),
            &[],
        );
        assert_eq!(projected.joints.len(), 1);
        let charged = |code: crate::loss::F3dLossCode| {
            crate::test_support::loss_codes(&projected.losses).contains(&code.kind())
        };
        assert_eq!(
            charged(crate::loss::F3dLossCode::AssemblyJointActivationAssumed),
            !suppressed,
            "version {version}"
        );
        assert!(!charged(
            crate::loss::F3dLossCode::AssemblyConnectorOperandsAssumed
        ));
    }
}
