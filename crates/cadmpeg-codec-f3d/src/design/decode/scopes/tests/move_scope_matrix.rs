// SPDX-License-Identifier: Apache-2.0
//! The `Move` scope that stores its rigid matrix itself.

use super::super::direct_face::{exact_move_operation, move_operation_links_hold};
use crate::design::test_support::{indexed_record_offsets_for_test, parse_scope_record};
use crate::test_support::{indexed_header, lp_utf16, push_marked_reference};
use cadmpeg_f3d_native::records::feature::direct_face::DesignMoveOperation;
use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopePayloadMut};
use cadmpeg_f3d_native::records::identity::Located;
use std::collections::HashMap;

const SCOPE: u32 = 500;
const GROUP: u32 = 510;
/// A half turn about the z axis, then a translation.
const TURNED: [[f64; 4]; 4] = [
    [-1.0, 0.0, 0.0, 1.5],
    [0.0, -1.0, 0.0, -2.0],
    [0.0, 0.0, 1.0, 0.25],
    [0.0, 0.0, 0.0, 1.0],
];

#[derive(Clone, Debug)]
struct Fixture {
    marker: u8,
    zero_word: u32,
    matrix: [[f64; 4]; 4],
    group_count: u32,
    group: u32,
    closing: usize,
}

const FIXTURE: Fixture = Fixture {
    marker: 1,
    zero_word: 0,
    matrix: TURNED,
    group_count: 1,
    group: GROUP,
    closing: 1,
};

impl Fixture {
    fn read(&self) -> (DesignParameterScope, Option<DesignMoveOperation>) {
        let mut bytes = Vec::new();
        indexed_header(&mut bytes, *b"294", SCOPE);
        bytes.extend_from_slice(&[0; 9]);
        bytes.push(self.marker);
        bytes.extend_from_slice(&self.zero_word.to_le_bytes());
        for value in self.matrix.iter().flatten() {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&self.group_count.to_le_bytes());
        push_marked_reference(&mut bytes, self.group);
        lp_utf16(&mut bytes, "00000000-0000-0000-0000-000000000000");
        bytes.extend(std::iter::repeat_n(0, self.closing));
        bytes.extend_from_slice(&2_u32.to_le_bytes());
        push_marked_reference(&mut bytes, GROUP);
        push_marked_reference(&mut bytes, GROUP + 1);
        bytes.extend_from_slice(&17_u32.to_le_bytes());
        lp_utf16(&mut bytes, "Move");
        let mut tail = [0; 72];
        tail[0..4].copy_from_slice(&2_u32.to_le_bytes());
        tail[30..34].copy_from_slice(&16_u32.to_le_bytes());
        bytes.extend_from_slice(&tail);
        indexed_header(&mut bytes, *b"266", SCOPE);
        let records = indexed_record_offsets_for_test(&bytes);
        let scope = parse_scope_record(&bytes, SCOPE, "294", 0).expect("Move scope");
        let operation = exact_move_operation(&bytes, &records, &scope, &HashMap::new());
        (scope, operation)
    }
}

#[test]
fn a_scope_that_stores_its_matrix_reads_the_motion_and_the_body_group() {
    for closing in [1, 3] {
        let fixture = Fixture { closing, ..FIXTURE };
        let (mut scope, operation) = fixture.read();
        let operation = operation.expect("the motion");
        assert_eq!(operation.transform.rows(), TURNED);
        assert_eq!(operation.transform_record_index, SCOPE);
        assert_eq!(
            operation.scope_body_group,
            Some(Located {
                value: GROUP,
                offset: 158
            })
        );
        let mut shifted = operation.clone();
        shifted.transform_offset += 4;
        for (stored, holds) in [(operation, true), (shifted, false)] {
            let DesignScopePayloadMut::Move(slot) = scope.payload_mut() else {
                panic!("Move payload")
            };
            *slot = Some(stored);
            assert_eq!(move_operation_links_hold(&scope, None), holds);
        }
    }
}

#[test]
fn a_scope_that_breaks_a_rule_of_its_matrix_prologue_has_no_motion() {
    let mut stretched = TURNED;
    stretched[2][2] = 2.0;
    for fixture in [
        Fixture {
            marker: 0,
            ..FIXTURE
        },
        Fixture {
            zero_word: 1,
            ..FIXTURE
        },
        Fixture {
            matrix: stretched,
            ..FIXTURE
        },
        Fixture {
            group_count: 2,
            ..FIXTURE
        },
        Fixture {
            group: GROUP + 1,
            ..FIXTURE
        },
        Fixture {
            closing: 2,
            ..FIXTURE
        },
    ] {
        assert_eq!(fixture.read().1, None, "{fixture:?}");
    }
}
