// SPDX-License-Identifier: Apache-2.0
//! The frame lengths that each `Combine` prologue form admits.

use crate::design::test_support::parse_scope_record;
use crate::test_support::combine_lists::{COMPACT_LENGTH, EXTENDED_LENGTH, SCOPE};
use crate::validate::assembly::combine_form_frame_holds;
use cadmpeg_f3d_native::records::feature::combine::DesignCombineForm;

#[test]
fn a_frame_of_another_prologue_length_admits_operand_lists_and_no_standard_form() {
    for (fixture, own) in [
        (&EXTENDED_LENGTH, DesignCombineForm::ExtendedReference),
        (&COMPACT_LENGTH, DesignCombineForm::Compact),
    ] {
        let bytes = fixture.bytes();
        let class_tag = std::str::from_utf8(&fixture.class_tag).unwrap();
        let scope = parse_scope_record(&bytes, SCOPE, class_tag, 0).expect("Combine scope");
        for form in [
            DesignCombineForm::Standard,
            DesignCombineForm::Compact,
            DesignCombineForm::ExtendedReference,
            DesignCombineForm::OperandLists,
        ] {
            assert_eq!(
                combine_form_frame_holds(&scope, form),
                form == own || form == DesignCombineForm::OperandLists,
                "{form:?} beside {own:?}"
            );
        }
    }
}
