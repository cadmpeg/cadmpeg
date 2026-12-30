// SPDX-License-Identifier: Apache-2.0
//! Independent cylinder headers and support bindings.

use crate::test_support::test_a5_bound::a5_native_edge_run_stream_with_support;
use crate::test_support::test_b2::b2_wide_cylinder_stream_with_operand;

#[test]
fn native_namespace_binds_cylinder_by_unique_pcurve_support_operand() {
    use crate::native::CatiaConsolidatedSupportBinding;

    let mut bytes = b2_wide_cylinder_stream_with_operand(0x5678);
    bytes.extend_from_slice(&b2_wide_cylinder_stream_with_operand(0x9abc));
    for point in [
        [1.0f32, 4.0, 3.0],
        [2.0, 2.0 + 2.0 * 0.5f32.cos(), 3.0 + 2.0 * 0.5f32.sin()],
    ] {
        bytes.extend_from_slice(&[0x05, 0x08, 0x01]);
        for value in point {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    bytes.extend_from_slice(&a5_native_edge_run_stream_with_support(6, 139, 142, 0x5678));

    let native = crate::native::CatiaNative::decode(&bytes);
    let [first, second] = native.consolidated_cylinders.as_slice() else {
        panic!("two consolidated cylinders");
    };
    assert_ne!(first.header, second.header);
    let [run] = native.consolidated_edge_runs.as_slice() else {
        panic!("one consolidated edge run");
    };
    let expected = Some(CatiaConsolidatedSupportBinding::Cylinder {
        byte_offset: first.byte_offset,
    });
    assert_eq!(run.support_bindings, [expected.clone(), expected]);
}

#[test]
fn native_namespace_withholds_duplicate_cylinder_support_operand() {
    let mut bytes = b2_wide_cylinder_stream_with_operand(0x5678);
    bytes.extend_from_slice(&b2_wide_cylinder_stream_with_operand(0x5678));
    for point in [
        [1.0f32, 4.0, 3.0],
        [2.0, 2.0 + 2.0 * 0.5f32.cos(), 3.0 + 2.0 * 0.5f32.sin()],
    ] {
        bytes.extend_from_slice(&[0x05, 0x08, 0x01]);
        for value in point {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    bytes.extend_from_slice(&a5_native_edge_run_stream_with_support(6, 139, 142, 0x5678));

    let native = crate::native::CatiaNative::decode(&bytes);
    let [run] = native.consolidated_edge_runs.as_slice() else {
        panic!("one consolidated edge run");
    };
    assert_eq!(run.support_bindings, [None, None]);
}
