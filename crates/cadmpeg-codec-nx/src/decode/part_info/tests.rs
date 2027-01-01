// SPDX-License-Identifier: Apache-2.0
//! What a decoded part states about itself.

use cadmpeg_ir::attributes::AttributeValue;
use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_test_support::losses::charged_kind;

use crate::layout::part_header_record as record;
use crate::loss::NxLossCode;
use crate::test_support::test_prt::prt_with_header_record;
use crate::test_support::{assert_valid_ir, decode_prt};

/// A part without occurrences, whose header record has `words` and `text`.
fn plain(words: &[(usize, u16)], text: &[u8]) -> DecodeResult {
    let payload = ("/Root/UG_PART/UG_PART", vec![0; 16]);
    decode_prt(prt_with_header_record(&[payload], words, text))
}

fn root(result: &DecodeResult) -> &ProductDefinition {
    let definitions = &result.ir().model.product_definitions;
    definitions.iter().find(|found| found.is_root()).unwrap()
}

fn attribute<'r>(result: &'r DecodeResult, name: &str) -> Option<&'r AttributeValue> {
    let attributes = &result.ir().model.attributes;
    let found = attributes.iter().find(|attribute| attribute.name == name)?;
    found.values.first()?.as_ref()
}

fn charges(result: &DecodeResult, code: NxLossCode) -> usize {
    charged_kind(&result.report().losses, &code.kind()).len()
}

#[test]
fn a_part_has_its_description_and_its_status() {
    let words = [(record::STATUS, 2), (record::DESCRIPTION_LENGTH, 8)];
    let result = plain(&words, b"Bracket A");
    assert_valid_ir(result.ir());
    assert_eq!(root(&result).description.as_deref(), Some("Bracket "));
    assert_eq!(
        attribute(&result, "status"),
        Some(&AttributeValue::Integer(2))
    );

    let other = plain(&[], b"");
    assert_eq!(root(&other).description, None);
    assert_eq!(attribute(&other, "status"), None);

    for (length, text, code) in [
        (200, &b""[..], NxLossCode::DescriptionUnread),
        (1, b"\xe4", NxLossCode::DescriptionEncodingAssumed),
    ] {
        let words = [(record::DESCRIPTION_LENGTH, length)];
        let result = plain(&words, text);
        assert_eq!(charges(&result, code), 1);
    }
}
