// SPDX-License-Identifier: Apache-2.0
//! The counted owner run of an `Assemble` or `As-built` scope.

use super::read_owner_run;
use crate::test_support::{push_reference_u64, typed_local_reference, with_decode_context};
use cadmpeg_f3d_native::records::identity::Located;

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
