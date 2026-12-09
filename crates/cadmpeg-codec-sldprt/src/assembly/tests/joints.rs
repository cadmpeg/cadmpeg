// SPDX-License-Identifier: Apache-2.0

use super::{ctx, decoded_without_a_model, named_block, synthetic_scan, tree};
use crate::assembly::{read, TREE_SECTION};
use crate::loss::SldprtLossCode;

/// A one-mate list: a coincident mate between one face of the instance `Sub-1`
/// and one face of `Sub-2`, in the `sides` order. `count` is the stored operand
/// count.
fn face_mate_list(count: u8, sides: &[(&str, &[&str])]) -> Vec<u8> {
    let framed = |text: &str| {
        let mut bytes = vec![0xff, 0xfe, 0xff, u8::try_from(text.len()).expect("short")];
        bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        bytes
    };
    let mut bytes = vec![0xc8, 0, 0, 0, 1, 0, 0xff, 0xff, 1, 0, 16, 0];
    bytes.extend(b"moMateCoincident");
    bytes.extend([0x06, 0x80]);
    bytes.extend(framed("Coincident1"));
    let mut tail = [0; 163];
    tail[7] = 0x40;
    tail[8] = 30;
    bytes.extend(tail);
    bytes.extend([1, 0, 1, 0, 0, count, 0, 0, 0, 0, 0, 0, 0]);
    for (index, (wrapper, texts)) in sides.iter().enumerate() {
        if index == 0 {
            bytes.extend([0xff, 0xff, 1, 0]);
            bytes.extend(u16::try_from(wrapper.len()).expect("short").to_le_bytes());
            bytes.extend(wrapper.as_bytes());
        } else {
            bytes.extend([0xcb, 0x80]);
        }
        bytes.extend([0x20, 0x81, 0x9a, 0x01, 2, 0]);
        bytes.extend([0; 16]);
        for text in *texts {
            bytes.extend([0x42, 0x80]);
            bytes.extend(framed(text));
        }
    }
    bytes
}

fn applied_mates(list: Vec<u8>) -> cadmpeg_ir::codec::Decoded {
    let scan = synthetic_scan(
        vec![
            named_block(TREE_SECTION, tree().into_bytes()),
            named_block("Contents/Config-0-MatesList", list),
        ],
        Vec::new(),
    );
    let mut decoded = decoded_without_a_model();
    read(&ctx(), &scan)
        .expect("read")
        .expect("an assembly document")
        .apply(&ctx(), &mut decoded)
        .expect("apply");
    decoded
}

#[test]
fn a_mate_between_two_faces_of_two_components_is_a_joint_in_the_root_design() {
    let decoded = applied_mates(face_mate_list(
        2,
        &[
            (
                "moPlaneRef_w",
                &["Sub-1@Earlier", "moEndFaceSurfIdRep_c,36,1,0,"],
            ),
            ("", &["Sub-2@Earlier", "moEndFaceSurfIdRep_c,40,1,0,"]),
        ],
    ));
    let design = &decoded.ir.design;
    let [feature] = design.features.as_slice() else {
        panic!("one joint feature");
    };
    assert_eq!(feature.name.as_deref(), Some("Coincident1"));
    assert!(matches!(
        &feature.definition.operation,
        cadmpeg_ir::design::feature::FeatureOperation::Joint(_)
    ));
    let [scope] = design.scopes.as_slice() else {
        panic!("one design scope");
    };
    let root = decoded
        .ir
        .model
        .product_definitions
        .iter()
        .find(|definition| {
            definition
                .occurrences
                .iter()
                .any(|occurrence| occurrence.as_str() == "sldprt:assembly:occurrence#4")
        })
        .expect("the root definition");
    assert_eq!(scope.definition, root.id);
    let codes = decoded
        .body
        .losses
        .iter()
        .map(|loss| loss.code.local_code().to_string())
        .collect::<Vec<_>>();
    assert!(codes.contains(
        &SldprtLossCode::AssemblyJointFacesUnresolved
            .kind()
            .local_code()
            .to_string()
    ));
    let validation = cadmpeg_ir::validate_neutral(&decoded.ir).expect("validate the neutral model");
    assert!(validation.is_ok(), "{validation:#?}");
}

#[test]
fn a_mate_with_a_side_that_is_not_a_listed_face_is_only_a_native_record() {
    for list in [
        face_mate_list(
            2,
            &[
                (
                    "moLineRef_w",
                    &["Sub-1@Earlier", "moEndFaceSurfIdRep_c,36,1,0,"],
                ),
                ("", &["Sub-2@Earlier", "moEndFaceSurfIdRep_c,40,1,0,"]),
            ],
        ),
        face_mate_list(
            1,
            &[
                (
                    "moPlaneRef_w",
                    &["Sub-1@Earlier", "moEndFaceSurfIdRep_c,36,1,0,"],
                ),
                ("", &[]),
            ],
        ),
    ] {
        let decoded = applied_mates(list);
        assert!(decoded.ir.design.features.is_empty());
        assert!(decoded.ir.design.scopes.is_empty());
        assert!(decoded.ir.native.namespace("sldprt").is_some());
    }
}
