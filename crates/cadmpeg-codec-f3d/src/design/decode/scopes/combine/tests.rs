// SPDX-License-Identifier: Apache-2.0

use super::{combine_operation_identity_role, CombineOperandRole};
use crate::test_support::{indexed_header, lp_ascii, push_marked_reference, with_another_property};

const SELECTION: u32 = 92;

/// The operation-identity record of an operand, with a `flag` property of the
/// type `flag.0` and the value `flag.1`.
fn operand(flag: Option<(&str, &[u8])>) -> Vec<u8> {
    let mut record = Vec::new();
    indexed_header(&mut record, *b"283", 91);
    record.extend_from_slice(&[0; 9]);
    record.push(1);
    record.extend_from_slice(&u32::from(flag.is_some()).to_le_bytes());
    if let Some((type_name, value)) = flag {
        lp_ascii(&mut record, "DcFeatureOperationIdFlag");
        lp_ascii(&mut record, type_name);
        record.extend_from_slice(value);
    }
    record.extend_from_slice(&1u32.to_le_bytes());
    push_marked_reference(&mut record, SELECTION);
    record
}

#[test]
fn the_operation_flag_separates_a_tool_from_the_target_beside_another_property() {
    let target = operand(None);
    let tool = operand(Some(("IntrinsicMetaTypeuint64", &7u64.to_le_bytes())));
    for (target, tool) in [
        (target.clone(), tool.clone()),
        (
            with_another_property(&target, 21),
            with_another_property(&tool, 21),
        ),
    ] {
        assert!(matches!(
            combine_operation_identity_role(&target, SELECTION),
            Some(CombineOperandRole::Target)
        ));
        assert!(matches!(
            combine_operation_identity_role(&tool, SELECTION),
            Some(CombineOperandRole::Tool { identity: 7 })
        ));
    }
    let untyped = operand(Some(("IntrinsicMetaTypebool", &[1])));
    assert!(combine_operation_identity_role(&untyped, SELECTION).is_none());
}
