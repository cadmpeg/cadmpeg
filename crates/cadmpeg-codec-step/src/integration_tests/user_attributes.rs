// SPDX-License-Identifier: Apache-2.0
//! User-defined attributes of the NIST MBE PMI STEP specimens in
//! `corpus/nist-pmi/step`, checked against their attribute validation
//! properties.

use std::io::Cursor;
use std::path::Path;

use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};

use crate::loss::StepLossCode;
use crate::StepCodec;

const SPECIMENS: [&str; 8] = [
    "nist_ctc_01_asme1_ap242-e1.stp",
    "nist_ctc_02_asme1_ap242-e2.stp",
    "nist_ctc_03_asme1_ap242-e2.stp",
    "nist_ctc_04_asme1_ap242-e1.stp",
    "nist_ctc_05_asme1_ap242-e1.stp",
    "nist_ftc_06_asme1_ap242-e2.stp",
    "nist_ftc_07_asme1_ap242-e2.stp",
    "nist_ftc_10_asme1_ap242-e2.stp",
];

fn decode(name: &str) -> DecodeResult {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/nist-pmi/step")
        .join(name);
    let bytes =
        std::fs::read(&path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    StepCodec::default()
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap_or_else(|error| panic!("decode {name}: {error}"))
}

fn text_attributes(result: &DecodeResult) -> Vec<(String, String)> {
    result
        .ir()
        .model
        .attributes
        .iter()
        .filter(|attribute| {
            attribute
                .id
                .as_str()
                .starts_with("step:data:user_attribute#")
        })
        .filter(|attribute| {
            matches!(
                attribute.target.entity,
                AttributeTarget::ProductDefinition(_)
            )
        })
        .filter_map(|attribute| match attribute.values.as_slice() {
            [Some(AttributeValue::String(value))] => Some((attribute.name.clone(), value.clone())),
            _ => None,
        })
        .collect()
}

/// Every user-defined attribute that a specimen's attribute validation
/// property counts on the part is found, read or reported: no part count
/// differs or fails to read.
#[test]
fn each_specimen_states_as_many_part_attributes_as_the_decode_finds() {
    for name in SPECIMENS {
        let result = decode(name);
        let differing: Vec<&str> = result
            .report()
            .losses
            .iter()
            .filter(|loss| {
                loss.code == StepLossCode::UserAttributeCountDiffers.kind()
                    || loss.code == StepLossCode::UserAttributeCountUnread.kind()
            })
            .map(|loss| loss.message.as_str())
            .collect();
        assert!(differing.is_empty(), "{name}: {differing:?}");
    }
}

#[test]
fn ctc_01_states_who_modelled_it() {
    let attributes = text_attributes(&decode("nist_ctc_01_asme1_ap242-e1.stp"));
    assert!(
        attributes.contains(&("Modeled By".to_owned(), "Engineer".to_owned())),
        "{attributes:?}"
    );
    assert!(
        attributes.contains(&("CAGE Code".to_owned(), "64JW1".to_owned())),
        "{attributes:?}"
    );
}
