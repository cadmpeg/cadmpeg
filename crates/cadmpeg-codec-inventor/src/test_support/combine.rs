// SPDX-License-Identifier: Apache-2.0

use crate::test_support::reference_list::push_reference_list;
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::native::bytes::NativeBytes;

use super::base_envelope::label as root_label;
use super::test_fixtures::{
    acis_kernel_stream, content, primary_envelope_fixture_with_design, push_u16, push_u32,
    push_utf16,
};
use super::thicken::model_root_bytes;

fn guid(value: &str) -> [u8; 16] {
    json::from_value::<NativeBytes<[u8; 16]>>(json!(value))
        .expect("synthetic GUID")
        .into_inner()
}

/// A part whose one feature has label class `class` and the property vector
/// `slots`. Record 0 is the feature, and `operands` are the records from 1. The
/// model root lists the feature.
pub(crate) fn feature_document(
    class: &str,
    slots: &[u32],
    operands: Vec<([u8; 16], Vec<u8>)>,
) -> Vec<u8> {
    let mut feature = content(0);
    push_u32(&mut feature, 0);
    push_u32(&mut feature, 0);
    push_reference_list(&mut feature, slots);
    push_u32(&mut feature, 0);
    let mut label = Vec::new();
    push_u32(&mut label, 0);
    push_u16(&mut label, 0);
    for value in [0, 0, 1, 0, 0, 1] {
        push_u32(&mut label, value);
    }
    push_reference_list(&mut label, &[]);
    push_utf16(&mut label, "");
    label.extend(guid(class));
    let mut records = vec![(guid("914d8790d011f8d10008cabc0663dc09"), feature)];
    records.extend(operands);
    records.push((guid("2ba4482bd2115864600074b79b49ebb0"), label));
    records.push((
        crate::design::scope::MODEL_ROOT_TYPE,
        model_root_bytes(0, "PmBRepSegment", &[]),
    ));
    let root = u32::try_from(records.len()).expect("record count");
    records.push((
        guid("2ba4482bd2115864600074b79b49ebb0"),
        root_label(root, &[1], false),
    ));
    primary_envelope_fixture_with_design(&acis_kernel_stream(700), &records)
}

pub(crate) fn boolean(ordinal: u32, value: bool) -> ([u8; 16], Vec<u8>) {
    let mut record = content(ordinal);
    push_utf16(&mut record, "");
    push_u32(&mut record, 0);
    record.push(u8::from(value));
    (guid("284d8790d011f8d10008cabc0663dc09"), record)
}

/// A `DeleteFace` feature of one face item with the slot-1 and slot-2 Booleans
/// `controls`.
pub(crate) fn delete_face_document(controls: [bool; 2]) -> Vec<u8> {
    let mut faces = content(1);
    push_reference_list(&mut faces, &[0x8000_0006]);
    let mut selection = content(4);
    push_reference_list(&mut selection, &[0x8000_0007]);
    let mut item = content(5);
    push_reference_list(&mut item, &[9]);
    push_u32(&mut item, u32::MAX);
    let mut body = content(6);
    push_u32(&mut body, 0);
    feature_document(
        "686e16d3334f637161a6a19bdd3d2be8",
        &[2, 3, 4, 5],
        vec![
            (guid("f1b2bc24d01121dd0008d0bc0663dc09"), faces),
            boolean(2, controls[0]),
            boolean(3, controls[1]),
            (guid("83aadad54f4375dacd1003b260a8a422"), selection),
            (guid("ccb59f50d1114f6b0008a1ba32a3dc09"), item),
            (guid("474d8790d011f8d10008cabc0663dc09"), body),
        ],
    )
}

pub(crate) fn document(operation: u16, keep_tools: bool) -> Vec<u8> {
    let mut target = content(1);
    push_reference_list(&mut target, &[0x8000_0006]);
    let mut tools = content(2);
    push_reference_list(&mut tools, &[7]);
    let mut enumeration = content(3);
    push_u16(&mut enumeration, 5);
    push_u16(&mut enumeration, operation);
    let mut target_body = content(5);
    push_u32(&mut target_body, 0);
    let mut tool_body = content(6);
    push_u32(&mut tool_body, 0);

    let operands = vec![
        (guid("83aadad54f4375dacd1003b260a8a422"), target),
        (guid("ae70680ed14a1e86d76248b03c2a96e1"), tools),
        (guid("28be9a72d111440900084eba32a3dc09"), enumeration),
        boolean(4, keep_tools),
        (guid("474d8790d011f8d10008cabc0663dc09"), target_body),
        (guid("474d8790d011f8d10008cabc0663dc09"), tool_body),
    ];
    feature_document("336723c07e40eacb2eff669e9add87f8", &[2, 3, 4, 5], operands)
}
