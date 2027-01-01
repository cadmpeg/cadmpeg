// SPDX-License-Identifier: Apache-2.0
//! What a decoded part states about itself.

use cadmpeg_ir::attributes::AttributeValue;
use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::products::{ProductDefinition, Storage};
use cadmpeg_test_support::losses::charged_kind;

use crate::layout::part_header_record as record;
use crate::loss::NxLossCode;
use crate::test_support::test_occurrences::{self, main_object, To, MAIN, MEMBER};
use crate::test_support::test_prt::prt_with_header_record;
use crate::test_support::test_sections::{external_references, segmented_payload};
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
    // A record with fewer words.
    let result = plain(&[(record::WORD_COUNT, 200)], b"Bracket");
    assert_eq!(root(&result).description, None);
    assert_eq!(charges(&result, NxLossCode::DescriptionUnread), 1);
}

const OCCURRENCES_SEGMENT: u32 = 6;

/// A part with `family` as the link of its main object to a part family.
fn part(family: To, words: &[(usize, u16)], strings: &[&str]) -> DecodeResult {
    let mut objects = test_occurrences::objects(b"");
    objects[MAIN] = main_object(family);
    let section = test_occurrences::section(&objects);
    let references = external_references(OCCURRENCES_SEGMENT, &[1, 2], strings);
    decode_prt(prt_with_header_record(
        &[
            (
                "/Root/UG_PART/UG_PART",
                segmented_payload(&[(OCCURRENCES_SEGMENT, 6, section)]),
            ),
            ("/Root/UG_PART/ExternalReferences", references),
        ],
        words,
        b"",
    ))
}

const STRINGS: [&str; 3] = ["own.prt", "component.prt", "family.prt"];

#[test]
fn a_part_of_a_family_names_the_file_of_the_family() {
    let marks = [(record::MARKS, 0x4100)];
    let result = part(To::Object(MEMBER), &marks, &STRINGS);
    assert_valid_ir(result.ir());
    let generated = root(&result).generated_from.as_ref().unwrap();
    assert_eq!(generated.configuration, None);
    let family = generated.definition.as_ref().unwrap();
    let definitions = &result.ir().model.product_definitions;
    let family = definitions
        .iter()
        .find(|found| found.id == *family)
        .unwrap();
    let Storage::External(document) = &family.storage else {
        panic!("another file");
    };
    assert_eq!(document.path.as_ref().unwrap().to_string(), "family.prt");
    assert_eq!(charges(&result, NxLossCode::FamilyRowNotTransferred), 1);
    assert_eq!(charges(&result, NxLossCode::FamilyLinkUnread), 0);
    assert_eq!(attribute(&result, "holds_part_family"), None);

    let holder = part(To::Null, &[(record::MARKS, 0x4080)], &STRINGS);
    assert_eq!(
        attribute(&holder, "holds_part_family"),
        Some(&AttributeValue::Boolean(true))
    );
    assert_eq!(root(&holder).generated_from, None);
}

#[test]
fn a_family_link_that_does_not_read_is_charged() {
    let marks = [(record::MARKS, 0x4100)];
    for result in [
        // The mark without a link, and a file name that is none of a part.
        part(To::Null, &marks, &STRINGS),
        part(To::Object(MEMBER), &[], &["own.prt", "a.prt", "R"]),
        part(To::Object(MEMBER), &[], &["own.prt"]),
    ] {
        assert_eq!(root(&result).generated_from, None);
        assert_eq!(charges(&result, NxLossCode::FamilyLinkUnread), 1);
    }
}
