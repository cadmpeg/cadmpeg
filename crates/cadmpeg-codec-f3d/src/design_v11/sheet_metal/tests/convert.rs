// SPDX-License-Identifier: Apache-2.0
//! The faces that a conversion to sheet metal states.

use super::*;

#[test]
fn a_conversion_states_its_fixed_face_and_keeps_the_second() {
    let stated = Document::new([scope(DesignFeatureKind::ConvertToSheetMetal)])
        .groups([
            group(0, 100, &[101], DesignOperandRole::ROLE_0X10),
            group(2, 110, &[111], DesignOperandRole::ROLE_0X10),
        ])
        .stated();
    let sheet = sheet(&stated);
    let SheetMetalKind::Convert(convert) = &sheet.kind else {
        panic!("expected a conversion")
    };
    assert_eq!(names(&convert.fixed), [101]);
    assert_eq!(convert.from, ConvertFrom::ThinSolid);
    assert!(convert.rips.is_empty());
    let NativeOption::Selection(second) =
        &sheet.source_settings[&cadmpeg_ir::codec_name!("f3d:convert_second_face")]
    else {
        panic!("expected a selection")
    };
    assert_eq!(names(second), [111]);
    for operand in [
        "the converted body",
        "the sheet-metal rule",
        "the thickness",
    ] {
        assert!(stated.lost(operand), "{operand}");
    }
}

#[test]
fn a_conversion_without_two_face_groups_states_no_face() {
    let stated = Document::new([scope(DesignFeatureKind::ConvertToSheetMetal)])
        .groups([group(0, 100, &[101], DesignOperandRole::ROLE_0X10)])
        .stated();
    let sheet = sheet(&stated);
    assert!(sheet.source_settings.is_empty());
    assert!(stated.lost("the face that stays in place"));
}
