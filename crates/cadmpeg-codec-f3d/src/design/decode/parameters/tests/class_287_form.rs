// SPDX-License-Identifier: Apache-2.0
//! The class-287 owned parameter form under other class tags.

use super::super::parse_design_parameter_record;
use super::class_287_parameter_record_with_expression_trailer;

#[test]
fn the_class_287_form_reads_under_each_class_tag() {
    for class_tag in [b"256", b"319", b"999"] {
        let mut frame =
            class_287_parameter_record_with_expression_trailer("OffsetX", "d63", [0, 0, 0, 1, 0]);
        frame[4..7].copy_from_slice(class_tag);
        let parameter = parse_design_parameter_record(&frame).expect("class-287 form");
        assert_eq!(parameter.class_tag.as_str().as_bytes(), class_tag);
        assert_eq!(parameter.record_index, 887);
        assert_eq!(parameter.owner_record_index(), Some(886));
        assert_eq!(parameter.source_ordinal, 20);
        assert_eq!(parameter.expression(), "0.4375 in");
        assert_eq!(parameter.source_kind(), "OffsetX");
        assert_eq!(
            parameter.unit().map(|field| field.value.as_str()),
            Some("in")
        );
        assert_eq!(parameter.name(), "d63");
        assert_eq!(parameter.evaluated_value().get(), 1.11125);

        frame[30] = 2;
        assert!(parse_design_parameter_record(&frame).is_none());
    }
    let mut malformed =
        class_287_parameter_record_with_expression_trailer("OffsetX", "d63", [0, 0, 0, 2, 0]);
    malformed[4..7].copy_from_slice(b"319");
    assert!(parse_design_parameter_record(&malformed).is_none());
}
