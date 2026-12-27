// SPDX-License-Identifier: Apache-2.0
//! The counted owner run of an `Assemble` or `As-built` scope, and the choice
//! between the grammar and the fixed layout of a scope that both read.

use super::super::assembly_v3;
use super::super::parameter_scope::parse_parameter_scope_with_type_guid;
use super::{exact_assembly_alignment_with_types, read_owner_run};
use crate::design::decode::joint_motion::JOINT_TYPE_GUID;
use crate::design::decode::meta::StreamTypes;
use crate::design::test_support::{indexed_record_offsets_for_test, parameter_owner_wire};
use crate::test_support::{
    indexed_header, lp_utf16, push_reference_u64, typed_local_reference, with_decode_context,
};
use cadmpeg_f3d_native::records::feature::assembly::DesignJointFrameSense;
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_f3d_native::records::parameters::{DesignParameterOwner, DesignParameterOwnerWire};

const STREAM: &str = "f3d:Design/BulkStream.dat";
const OWNER_GUID: &str = "11111111-2222-4333-8444-555555555555";

fn run(typed: bool, count: u32) -> Option<Vec<u32>> {
    let mut bytes = count.to_le_bytes().to_vec();
    for owner in [7, 9] {
        if typed {
            typed_local_reference(&mut bytes, owner, OWNER_GUID);
        } else {
            push_reference_u64(&mut bytes, owner);
        }
    }
    let stride = (bytes.len() - 4) / 2;
    let count = Located {
        value: count,
        offset: 0,
    };
    with_decode_context(|ctx| read_owner_run(ctx, &bytes, count, stride))
        .unwrap()
        .map(|run| run.references.iter().map(|owner| owner.value).collect())
}

#[test]
fn an_owner_run_reads_both_reference_forms_within_its_record() {
    for typed in [false, true] {
        assert_eq!(run(typed, 2), Some(vec![7, 9]));
        assert_eq!(run(typed, 3), None);
        assert_eq!(run(typed, u32::MAX), None);
    }
}

const SCOPE: u32 = 90;
const JOINT: u32 = 89;
const CONNECTORS: [u32; 2] = [70, 71];
const LOCATORS: [u32; 2] = [72, 73];
const TAIL: u32 = 74;
const ADDITIONAL_TAIL: u32 = 75;
const ADDITIONAL_TAIL_TYPE_GUID: &str = "074F9459-89C2-4B7D-8AB4-DCE67AE944FE";

/// A 604-byte version-3 scope with an angle, three offsets and four limits.
fn limited_scope(owners: [u32; 8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    let reference = |bytes: &mut Vec<u8>, target: u32| push_reference_u64(bytes, target.into());
    indexed_header(&mut bytes, *b"301", SCOPE);
    bytes.extend([0; 9]);
    bytes.extend([0, 1, 0, 0]);
    reference(&mut bytes, CONNECTORS[0]);
    bytes.push(0);
    for row in 0..4 {
        for column in 0..4 {
            bytes.extend(f64::from(u8::from(row == column)).to_le_bytes());
        }
    }
    reference(&mut bytes, CONNECTORS[1]);
    bytes.push(1);
    bytes.extend([0; 4]);
    let [angle, x, y, z, limits @ ..] = owners;
    for owner in [angle, z, x, y] {
        reference(&mut bytes, owner);
    }
    bytes.extend([0; 2]);
    bytes.extend(4_u32.to_le_bytes());
    for owner in limits {
        reference(&mut bytes, owner);
    }
    bytes.extend(2_u32.to_le_bytes());
    for record in [LOCATORS[0], LOCATORS[1], JOINT] {
        reference(&mut bytes, record);
    }
    lp_utf16(&mut bytes, OWNER_GUID);
    bytes.extend([0; 3]);
    bytes.extend(9_u32.to_le_bytes());
    reference(&mut bytes, CONNECTORS[0]);
    for owner in owners {
        reference(&mut bytes, owner);
    }
    bytes.extend(4_u32.to_le_bytes());
    lp_utf16(&mut bytes, "Assemble");
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend([0; 8 + 4 + 3]);
    reference(&mut bytes, TAIL);
    reference(&mut bytes, ADDITIONAL_TAIL);
    bytes.extend([0; 4 + 4 + 8 + 4]);
    reference(&mut bytes, TAIL);
    bytes.extend([0; 2]);
    reference(&mut bytes, TAIL);
    bytes.extend([0; 2]);
    assert_eq!(bytes.len(), 604);
    indexed_header(&mut bytes, *b"262", SCOPE);
    bytes
}

#[test]
fn a_scope_that_the_grammar_reads_takes_its_angle_from_the_stated_owner() {
    let records = [10, 13, 16, 19, 22, 25, 28, 31];
    let bytes = limited_scope(records);
    let offsets = indexed_record_offsets_for_test(&bytes);
    let types = CONNECTORS
        .into_iter()
        .chain(LOCATORS)
        .map(|record| (u64::from(record), (OWNER_GUID, 1)))
        .chain([
            (u64::from(SCOPE), (assembly_v3::TYPE_GUID, 3)),
            (u64::from(JOINT), (JOINT_TYPE_GUID, 5)),
            (u64::from(ADDITIONAL_TAIL), (ADDITIONAL_TAIL_TYPE_GUID, 1)),
        ])
        .collect::<StreamTypes<'_>>();
    let mut scope = parse_parameter_scope_with_type_guid(
        &bytes,
        &offsets,
        SCOPE,
        &"301".to_owned().try_into().unwrap(),
        0,
        Some(assembly_v3::TYPE_GUID),
    )
    .unwrap()
    .expect("a parameter scope");
    scope.id = format!("{STREAM}:design-parameter-scope#{SCOPE}");
    let owners = (0_u32..)
        .zip(records)
        .map(|(local_ordinal, record)| {
            DesignParameterOwner::try_from(DesignParameterOwnerWire {
                local_ordinal,
                evaluated_value: f64::from(local_ordinal) + 1.0,
                ..parameter_owner_wire(STREAM, SCOPE, record)
            })
            .unwrap()
        })
        .collect::<Vec<_>>();
    let grammar = assembly_v3::parse(&bytes, &scope, &types).expect("the grammar of version 3");
    let alignment = with_decode_context(|ctx| {
        exact_assembly_alignment_with_types(
            ctx,
            &bytes,
            &offsets,
            &scope,
            &owners,
            &types,
            Some(&grammar),
        )
    })
    .unwrap()
    .expect("an alignment");
    assert_eq!(alignment.angle(), 1.0);
    assert_eq!(alignment.offset(), [2.0, 3.0, 4.0]);
    assert_eq!(alignment.frame_sense, Some(DesignJointFrameSense::Opposed));
    assert_eq!(
        alignment
            .operand_frames()
            .map(|frames| frames.each_ref().map(|frame| frame.reference_record_index)),
        Some(CONNECTORS)
    );
}
