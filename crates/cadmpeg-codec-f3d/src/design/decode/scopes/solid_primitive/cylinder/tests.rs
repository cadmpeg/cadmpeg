// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::View;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::identity::ReferenceRun;

use super::{expanded, read_typed_prologue, typed, TYPED_ROLES, TYPE_GUID_CYLINDER_TAIL};

const MEMBERS: [u32; 5] = [11, 12, 13, 14, 15];

fn put(frame: &mut [u8], at: usize, bytes: &[u8]) {
    frame[at..at + bytes.len()].copy_from_slice(bytes);
}

fn put_typed_reference(frame: &mut [u8], at: usize, record: u32, guid: &str) {
    put(frame, at, &[1]);
    put(frame, at + 1, &u64::from(record).to_le_bytes());
    put(frame, at + 9, &36_u32.to_le_bytes());
    put(frame, at + 13, guid.as_bytes());
}

/// A typed prologue whose tail reference names the type `tail_guid`.
fn typed_frame(tail_guid: &str) -> Vec<u8> {
    let mut frame = vec![0; typed::LEN + 5 * 51];
    put(&mut frame, expanded::FORM_MARKER, &[1]);
    put(&mut frame, expanded::OPERATION, &4_u32.to_le_bytes());
    put(&mut frame, typed::NESTED_MARKER, &[1]);
    let roles = MEMBERS.into_iter().zip(TYPED_ROLES);
    for (ordinal, (record, guid)) in roles.clone().enumerate() {
        put_typed_reference(&mut frame, typed::LEN + ordinal * 51, record, guid);
    }
    for (ordinal, (record, guid)) in roles.rev().take(4).enumerate() {
        put_typed_reference(
            &mut frame,
            typed::TYPED_REFERENCES + ordinal * 51,
            record,
            guid,
        );
    }
    for diagonal in 0..4 {
        put(
            &mut frame,
            typed::MATRIX + diagonal * 40,
            &1.0_f64.to_le_bytes(),
        );
    }
    put(&mut frame, typed::ONE_COUNT, &1_u32.to_le_bytes());
    put_typed_reference(&mut frame, typed::TAIL_REFERENCE, 16, tail_guid);
    put(
        &mut frame,
        typed::GUID_CODE_UNIT_COUNT,
        &36_u32.to_le_bytes(),
    );
    for unit in 0..36 {
        put(&mut frame, typed::GUID_CODE_UNIT_COUNT + 4 + unit * 2, b"a");
    }
    put(&mut frame, typed::REFERENCE_COUNT, &5_u32.to_le_bytes());
    frame
}

#[test]
fn a_typed_prologue_reads_its_tail_type_in_either_letter_case() {
    let mut scope =
        DesignParameterScope::try_empty("generated:cylinder#0", DesignFeatureKind::Hole, 1)
            .unwrap();
    scope
        .try_edit(|draft| {
            draft.reference_members = ReferenceRun::unlocated(MEMBERS.to_vec());
            draft.layout_fixture_frame();
        })
        .unwrap();
    for guid in [
        TYPE_GUID_CYLINDER_TAIL.to_string(),
        TYPE_GUID_CYLINDER_TAIL.to_ascii_lowercase(),
    ] {
        let frame = typed_frame(&guid);
        let read = read_typed_prologue(View::over_retained(&frame), &scope);
        assert!(read.is_some(), "{guid}");
    }
}
