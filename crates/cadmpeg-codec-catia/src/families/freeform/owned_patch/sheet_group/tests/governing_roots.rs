// SPDX-License-Identifier: Apache-2.0

pub(super) fn group(reference: u8) -> Vec<u8> {
    let mut payload = vec![0x81, reference, 5, 1];
    for value in [-1.0_f32, 1.0, -1.0, 1.0, -1.0, 1.0] {
        payload.extend(value.to_le_bytes());
    }
    payload.push(3);
    let mut bytes = vec![
        0xb2,
        0x13,
        0x5b,
        u8::try_from(payload.len()).expect("short root"),
        5,
    ];
    bytes.extend(payload);
    bytes
}

#[test]
fn a_family_body_group_is_admitted_by_selection_functions() {
    use super::super::{
        selected_groups_by_identity_tokens, selected_indices, Allocations, Journal,
    };
    use crate::container::body_selection::BodySelection;
    use crate::wire::records::LogicalExtents;

    let token = 42_u32;
    let end = usize::try_from(token).expect("token fits in usize");
    // `0xa8` is A-family with raw width 4 (`0xa4 + 4`); flag `0x13` has no suffix.
    let mut bytes = vec![0xa8, 0x13, 0x5b, 0, 0, 0, 0];
    bytes.extend_from_slice(&token.to_le_bytes());
    let alloc = Allocations::read_journal(&bytes, 0, Some(bytes.len()), Journal::Identity);
    assert_eq!(alloc.records.len(), 1);
    assert!(alloc.records[0].is_body_group());
    assert_eq!(selected_indices(&alloc, &[end]), Some(vec![0]));
    let extents =
        LogicalExtents::from_ranges(std::iter::once(0..bytes.len()).collect()).expect("extents");
    let selection = BodySelection {
        source: 0,
        allocation_ends: vec![end],
    };
    let selected = selected_groups_by_identity_tokens(&bytes, &extents, &selection, &[0])
        .expect("A-family class-5b flag-13 body group must be selected");
    assert_eq!(selected.groups.into_iter().collect::<Vec<_>>(), vec![0]);
}

#[test]
fn distant_root_resolves_slot_zero_non_adjacent_shell_and_a_family_sheet() {
    use super::super::{has_distant_sheet_root, Allocations};
    use crate::test_support::test_b2::b2_frame;
    use crate::wire::records::consolidated_records;

    // Slot layout: face 0..1, shell 1..2, root 2..3, lump 3..4, A-family sheet 4..7.
    let face = b2_frame(0x5f, 0x05, &[0x82, 0x03, 0x03, 0x05]);
    let shell = b2_frame(0x60, 0x05, &[0x81, 0x13]); // end of width-3 sheet (+4)
    let root = group(0x03); // owned-child 0 -> adjacent width-1 lump
    let lump = b2_frame(0x65, 0x05, &[0x81, 0x09, 0x05, 0x0d]); // backward 2 -> shell
    let sheet_payload = [0x81, 0x19, 0x00, 0x01, 0x03]; // backward 6 -> face
    let mut sheet = vec![0xa5, 0x03, 0x61];
    sheet.extend(
        u32::try_from(sheet_payload.len())
            .expect("len")
            .to_le_bytes(),
    );
    sheet.push(0x0d); // allocation width 3
    sheet.extend(sheet_payload);

    let bytes = [face.as_slice(), &shell, &root, &lump, &sheet].concat();
    let records = consolidated_records(&bytes);
    assert!(has_distant_sheet_root(&bytes, &records));
    let alloc =
        Allocations::read_journal(&bytes, 0, Some(bytes.len()), super::super::Journal::Compact);
    let members = alloc
        .distant_faces(&bytes, &alloc.records[2])
        .expect("slot-0 lump resolves through non-adjacent shell and A-family sheet");
    assert_eq!(members, vec![(4, 0, false)]);
}

#[test]
fn distant_root_resolves_multiple_lumps_and_multiple_sheets() {
    use super::super::{has_distant_sheet_root, Allocations};
    use crate::test_support::test_b2::b2_frame;
    use crate::wire::records::consolidated_records;

    let face_a = b2_frame(0x5f, 0x05, &[0x82, 0x03, 0x03, 0x05]);
    let face_b = b2_frame(0x5f, 0x05, &[0x82, 0x03, 0x03, 0x03]);
    // Group with two owned-child slots: 0 -> lump_a (width 1), 1 -> lump_b (width 1).
    let mut gpay = vec![0x82, 0x03, 0x07, 0x09, 0x01];
    for value in [-1.0_f32, 1.0, -1.0, 1.0, -1.0, 1.0] {
        gpay.extend(value.to_le_bytes());
    }
    gpay.push(3);
    let mut root = vec![
        0xb2,
        0x13,
        0x5b,
        u8::try_from(gpay.len()).expect("len"),
        0x05,
    ];
    root.extend(gpay);
    let lump_a = b2_frame(0x65, 0x05, &[0x81, 0x07, 0x05, 0x0d]); // end of shell_a (+1)
    let lump_b = b2_frame(0x65, 0x05, &[0x81, 0x07, 0x05, 0x0d]); // end of shell_b (+1)
    let shell_a = b2_frame(0x60, 0x05, &[0x81, 0x07]); // forward +1 -> sheet_a
    let shell_b = b2_frame(0x60, 0x05, &[0x81, 0x07]); // forward +1 -> sheet_b
    let sheet_a = b2_frame(0x61, 0x05, &[0x81, 0x1d, 0x00, 0x01, 0x03]); // bwd 7 -> face_a
    let sheet_b = b2_frame(0x61, 0x05, &[0x81, 0x1d, 0x00, 0x11, 0x03]); // bwd 7 -> face_b

    let bytes = [
        face_a.as_slice(),
        &face_b,
        &root,
        &lump_a,
        &lump_b,
        &shell_a,
        &shell_b,
        &sheet_a,
        &sheet_b,
    ]
    .concat();
    let records = consolidated_records(&bytes);
    assert!(has_distant_sheet_root(&bytes, &records));
    let alloc =
        Allocations::read_journal(&bytes, 0, Some(bytes.len()), super::super::Journal::Compact);
    let members = alloc
        .distant_faces(&bytes, &alloc.records[2])
        .expect("multi-lump group resolves both sheets");
    assert_eq!(members, vec![(7, 0, false), (8, 1, true)]);
}

#[test]
fn distant_root_resolves_lump_sheet_with_control_nibble_8() {
    use super::super::{has_distant_sheet_root, Allocations};
    use crate::test_support::test_b2::b2_frame;
    use crate::wire::records::consolidated_records;

    let face_a = b2_frame(0x5f, 0x05, &[0x82, 0x03, 0x03, 0x05]);
    let face_b = b2_frame(0x5f, 0x05, &[0x82, 0x03, 0x03, 0x03]);
    let root = group(0x03); // owned-child 0 -> lump
    let lump = b2_frame(0x65, 0x05, &[0x81, 0x03, 0x05, 0x0d]); // forward +0 -> shell
    let shell = b2_frame(0x60, 0x05, &[0x82, 0x03, 0x07]); // sheets +0, +1
    let sheet_a = b2_frame(0x61, 0x05, &[0x81, 0x15, 0x00, 0x01, 0x03]); // ctrl 1, bwd 5 -> face_a
    let sheet_b = b2_frame(0x61, 0x05, &[0x81, 0x15, 0x00, 0x18, 0x03]); // ctrl 8, bwd 5 -> face_b

    let bytes = [
        face_a.as_slice(),
        &face_b,
        &root,
        &lump,
        &shell,
        &sheet_a,
        &sheet_b,
    ]
    .concat();
    let records = consolidated_records(&bytes);
    assert!(has_distant_sheet_root(&bytes, &records));
    let alloc =
        Allocations::read_journal(&bytes, 0, Some(bytes.len()), super::super::Journal::Compact);
    let members = alloc
        .distant_faces(&bytes, &alloc.records[2])
        .expect("lump sheet with control nibble 8 resolves");
    assert_eq!(members, vec![(5, 0, false), (6, 1, true)]);
}

#[test]
fn distant_root_resolves_a_family_face() {
    use super::super::{has_distant_sheet_root, Allocations};
    use crate::test_support::test_b2::b2_frame;
    use crate::wire::records::consolidated_records;

    let face_payload = [0x82, 0x03, 0x03, 0x05];
    let mut face = vec![0xa5, 0x03, 0x5f];
    face.extend(
        u32::try_from(face_payload.len())
            .expect("len")
            .to_le_bytes(),
    );
    face.push(0x05); // allocation width 1
    face.extend(face_payload);
    let root = group(0x03);
    let lump = b2_frame(0x65, 0x05, &[0x81, 0x03, 0x05, 0x0d]);
    let shell = b2_frame(0x60, 0x05, &[0x81, 0x03]);
    let sheet = b2_frame(0x61, 0x05, &[0x81, 0x11, 0x00, 0x01, 0x03]); // bwd 4 -> face

    let bytes = [face.as_slice(), &root, &lump, &shell, &sheet].concat();
    let records = consolidated_records(&bytes);
    assert!(has_distant_sheet_root(&bytes, &records));
    let alloc =
        Allocations::read_journal(&bytes, 0, Some(bytes.len()), super::super::Journal::Compact);
    let members = alloc
        .distant_faces(&bytes, &alloc.records[1])
        .expect("A-family class-5f face resolves");
    assert_eq!(members, vec![(4, 0, false)]);
}
