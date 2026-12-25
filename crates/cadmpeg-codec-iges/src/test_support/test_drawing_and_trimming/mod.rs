// SPDX-License-Identifier: Apache-2.0
//! Drawing, annotation, and trimming byte fixtures for crate tests.

use crate::test_support::test_owned::{
    owned_test_file, owned_test_file_with_display, owned_test_file_with_global,
    owned_test_file_with_global_and_line_fonts, OwnedTestEntity, FIXTURE_GLOBAL,
};
use crate::test_support::test_owned::{owned_test_file_with_fields, DirectoryFields};
pub(crate) mod test_boundary_direction;
pub(crate) mod test_legacy_plane_children;
pub(crate) mod test_mixed_sense;
pub(crate) mod test_surface_domains;

pub(crate) fn dimension_forms_file() -> Vec<u8> {
    dimension_forms_file_with_note_form(0)
}

/// Dimensions whose note is a general note of `form` with one string.
pub(crate) fn dimension_forms_file_with_note_form(form: i64) -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(
            212,
            form,
            "DIMNOTE",
            "00010100",
            "212,1,1,1,1,1,1.5707963267948966,0,0,0,0,0,0,1HA;",
        ),
        OwnedTestEntity::new(214, 1, "ARROW", "00010100", "214,3,2,1,0,0,0,2,0,2,2,4,2;"),
        OwnedTestEntity::new(106, 40, "WITNESS", "00010100", "106,1,3,0,0,0,1,0,1,1;"),
        OwnedTestEntity::new(100, 0, "ENCLOSE", "00010100", "100,0,0,0,1,0,0,1;"),
        OwnedTestEntity::new(214, 4, "NOARROW", "00010100", "214,1,0,0,0,0,0,2,0;"),
        OwnedTestEntity::new(216, 0, "LINEAR0", "00000100", "216,1,3,3,5,0;"),
        OwnedTestEntity::new(216, 1, "LINEAR1", "00000100", "216,1,3,3,0,0;"),
        OwnedTestEntity::new(216, 2, "LINEAR2", "00000100", "216,1,3,3,5,5;"),
        OwnedTestEntity::new(218, 0, "ORD0", "00000100", "218,1,5;"),
        OwnedTestEntity::new(218, 1, "ORD1", "00000100", "218,1,5,3;"),
        OwnedTestEntity::new(220, 0, "POINTDIM", "00000100", "220,1,3,7;"),
        OwnedTestEntity::new(222, 0, "RADIUS0", "00000100", "222,1,3,10,20;"),
        OwnedTestEntity::new(222, 1, "RADIUS1", "00000100", "222,1,3,10,20,9;"),
    ])
}

pub(crate) fn legacy_dimension_and_label_forms_file() -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(
            212,
            0,
            "NOTE",
            "00010100",
            "212,1,1,1,1,1,1.5707963267948966,0,0,0,0,0,0,1HA;",
        ),
        OwnedTestEntity::new(214, 1, "LEADER1", "00010100", "214,1,2,1,0,0,0,2,0;"),
        OwnedTestEntity::new(214, 1, "LEADER2", "00010100", "214,1,2,1,0,1,0,3,0;"),
        OwnedTestEntity::new(106, 40, "WITNESS", "00010100", "106,1,3,0,0,0,1,0,1,1;"),
        OwnedTestEntity::new(110, 0, "CURVE1", "00010100", "110,0,0,0,1,0,0;"),
        OwnedTestEntity::new(100, 0, "CURVE2", "00010100", "100,0,0,0,1,0,0,1;"),
        OwnedTestEntity::new(202, 0, "ANGULAR", "00000100", "202,1,7,0,0,0,2,3,5;"),
        OwnedTestEntity::new(204, 0, "CURVEDIM", "00000100", "204,1,9,11,3,5,7,0;"),
        OwnedTestEntity::new(206, 0, "DIAMETER", "00000100", "206,1,3,0,0,0;"),
        OwnedTestEntity::new(208, 0, "FLAGNOTE", "00000100", "208,0,0,0,0,1,2,3,5;"),
        OwnedTestEntity::new(210, 0, "LABEL", "00000100", "210,1,1,3;"),
    ])
}

pub(crate) fn symbol_and_sectioned_area_file() -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(
            212,
            0,
            "SYMNOTE",
            "00010100",
            "212,1,1,1,1,1,1.5707963267948966,0,0,0,0,0,0,1HS;",
        ),
        OwnedTestEntity::new(100, 0, "SYMGEOM", "00010100", "100,0,0,0,1,0,1,0;"),
        OwnedTestEntity::new(214, 2, "SYMLEAD", "00010100", "214,1,2,1,0,0,0,2,0;"),
        OwnedTestEntity::new(228, 0, "SYMBOL", "00000100", "228,1,1,3,1,5;"),
        OwnedTestEntity::new(100, 0, "BOUNDARY", "00000000", "100,0,0,0,5,0,5,0;"),
        OwnedTestEntity::new(100, 0, "ISLAND", "00000000", "100,0,0,0,1,0,1,0;"),
        OwnedTestEntity::new(
            230,
            0,
            "SECTION",
            "00000100",
            "230,9,2,0,0,0,1,0.7853981633974483,1,11;",
        ),
    ])
}

pub(crate) fn general_symbol_form_file(form: i64, global: &[u8]) -> Vec<u8> {
    owned_test_file_with_global_and_line_fonts(
        &[
            OwnedTestEntity::new(
                212,
                0,
                "SYMNOTE",
                "00010100",
                "212,1,1,1,1,1,1.5707963267948966,0,0,0,0,0,0,1HS;",
            ),
            OwnedTestEntity::new(100, 0, "SYMGEOM", "00010100", "100,0,0,0,1,0,1,0;"),
            OwnedTestEntity::new(214, 2, "SYMLEAD", "00010100", "214,1,2,1,0,0,0,2,0;"),
            OwnedTestEntity::new(228, form, "SYMBOL", "00000100", "228,1,1,3,1,5;"),
        ],
        global,
        &[(3, 1)],
    )
}

pub(crate) fn inverted_sectioned_area_file() -> Vec<u8> {
    inverted_sectioned_area_file_with_global(FIXTURE_GLOBAL)
}

pub(crate) fn inverted_sectioned_area_file_with_global(global: &[u8]) -> Vec<u8> {
    owned_test_file_with_global(
        &[
            OwnedTestEntity::new(100, 0, "ISLAND", "00000000", "100,0,0,0,1,0,1,0;"),
            OwnedTestEntity::new(
                230,
                1,
                "INVERTED",
                "00000100",
                "230,0,2,0,0,0,1,0.7853981633974483,1,1;",
            ),
        ],
        global,
    )
}

pub(crate) fn out_of_table_sectioned_area_pattern_file() -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(100, 0, "BOUNDARY", "00000000", "100,0,0,0,5,0,5,0;"),
        OwnedTestEntity::new(230, 0, "BADPAT", "00000100", "230,1,21,0,0,0,0,0;"),
    ])
}

pub(crate) fn associativity_definition_file() -> Vec<u8> {
    owned_test_file(&[OwnedTestEntity::new(
        302,
        5001,
        "ASSOCDEF",
        "00000200",
        "302,2,1,1,2,1,2,2,2,1,3;",
    )])
}

pub(crate) fn bounded_associativity_forms_file() -> Vec<u8> {
    bounded_associativity_forms_file_with_global(FIXTURE_GLOBAL)
}

pub(crate) fn bounded_associativity_forms_file_with_global(global: &[u8]) -> Vec<u8> {
    owned_test_file_with_global(
        &[
            OwnedTestEntity::new(410, 0, "VIEW", "00000100", "410,1,1,0,0,0,0,0,0;"),
            OwnedTestEntity::new(214, 1, "LABELARR", "00010100", "214,1,2,1,0,0,0,2,0;"),
            OwnedTestEntity::new(116, 0, "LABELED", "00000000", "116,1,2,3,0;"),
            OwnedTestEntity::new(402, 5, "LABELDSP", "00000200", "402,1,1,1,2,3,3,0,5;"),
            OwnedTestEntity::new(116, 0, "PARENT", "00000000", "116,0,0,0,0,1,13,0;"),
            OwnedTestEntity::new(116, 0, "CHILD", "00000000", "116,1,0,0,0,1,13,0;"),
            OwnedTestEntity::new(402, 9, "PARENTCH", "00000200", "402,1,1,9,11;"),
            OwnedTestEntity::new(402, 12, "EXTINDEX", "00000200", "402,1,4HNAME,9;"),
            OwnedTestEntity::new(
                212,
                0,
                "DIMNOTE",
                "00010100",
                "212,1,1,1,1,1,1.5707963267948966,0,0,0,0,0,0,1HD;",
            ),
            OwnedTestEntity::new(214, 1, "DIMARR", "00010100", "214,1,2,1,0,0,0,2,0;"),
            OwnedTestEntity::new(216, 0, "DIMENS", "00000100", "216,17,19,19,0,0,1,23,0;"),
            OwnedTestEntity::new(402, 13, "DIMGEOM", "00000200", "402,1,1,21,9;"),
            OwnedTestEntity::new(402, 16, "PLANAR", "00000200", "402,1,2,0,9,11;"),
            OwnedTestEntity::new(402, 2, "EXTLOGIC", "00000200", "402,1,4HNAME,9;"),
        ],
        global,
    )
}

fn legacy_perforated_plane_entities() -> Vec<OwnedTestEntity> {
    vec![
        OwnedTestEntity::new(108, 1, "PPLANE", "00000000", "108,0,0,1,0,5,0,0,0,0,1,9,0;"),
        OwnedTestEntity::new(
            108,
            -1,
            "CPLANE",
            "00010000",
            "108,0,0,1,0,7,0,0,0,0,1,9,0;",
        ),
        OwnedTestEntity::new(
            106,
            63,
            "OUTER",
            "00010000",
            "106,1,5,0,0,0,10,0,10,10,0,10,0,0;",
        ),
        OwnedTestEntity::new(
            106,
            63,
            "INNER",
            "00010000",
            "106,1,5,0,2,2,4,2,4,4,2,4,2,2;",
        ),
        OwnedTestEntity::new(402, 9, "PERFOR8", "00000200", "402,1,1,1,3;"),
    ]
}

pub(crate) fn legacy_perforated_plane_file(global: &[u8]) -> Vec<u8> {
    owned_test_file_with_global_and_line_fonts(
        &legacy_perforated_plane_entities(),
        global,
        &[(1, 1), (3, 1), (5, 1), (7, 1)],
    )
}

/// [`legacy_perforated_plane_file`] with a second Form 9 child, a Type 116
/// point at DE 11, beside its Type 108 hole.
pub(crate) fn legacy_mixed_single_parent_file(global: &[u8]) -> Vec<u8> {
    let mut entities = legacy_perforated_plane_entities();
    entities[4].parameters = "402,1,2,1,3,11;".into();
    entities.push(OwnedTestEntity::new(
        116,
        0,
        "CHILD",
        "00000000",
        "116,1,2,3,0,1,9,0;",
    ));
    owned_test_file_with_global_and_line_fonts(&entities, global, &[(1, 1), (3, 1), (5, 1), (7, 1)])
}

/// [`legacy_perforated_plane_file`] with a second Type 108 hole at DE 11,
/// bounded by the curve at DE 13, whose plane is not the parent's.
pub(crate) fn legacy_two_hole_single_parent_file(global: &[u8]) -> Vec<u8> {
    owned_test_file_with_global_and_line_fonts(
        &legacy_two_hole_entities(),
        global,
        &[(1, 1), (3, 1), (5, 1), (7, 1), (11, 1), (13, 1)],
    )
}

fn legacy_two_hole_entities() -> Vec<OwnedTestEntity> {
    let mut entities = legacy_perforated_plane_entities();
    entities[4].parameters = "402,1,2,1,3,11;".into();
    entities.push(OwnedTestEntity::new(
        108,
        -1,
        "CPLANE2",
        "00010000",
        "108,0,1,0,0,13,0,0,0,0,1,9,0;",
    ));
    entities.push(OwnedTestEntity::new(
        106,
        63,
        "INNER2",
        "00010000",
        "106,1,5,0,6,6,8,6,8,8,6,8,6,6;",
    ));
    entities
}

pub(crate) fn legacy_generic_single_parent_file(global: &[u8]) -> Vec<u8> {
    owned_test_file_with_global_and_line_fonts(
        &[
            OwnedTestEntity::new(
                108,
                1,
                "GENPARN",
                "00000000",
                "108,0,0,1,0,3,0,0,0,0,1,7,0;",
            ),
            OwnedTestEntity::new(
                106,
                63,
                "OUTER",
                "00010000",
                "106,1,5,0,0,0,10,0,10,10,0,10,0,0;",
            ),
            OwnedTestEntity::new(116, 0, "CHILD", "00000000", "116,1,2,3,0,1,7,0;"),
            OwnedTestEntity::new(402, 9, "GENASSOC", "00000200", "402,1,1,1,5;"),
        ],
        global,
        &[(1, 1), (3, 1)],
    )
}

pub(crate) fn label_display_without_leader_file() -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(410, 0, "VIEW", "00000100", "410,1,1,0,0,0,0,0,0;"),
        OwnedTestEntity::new(116, 0, "LABELED", "00000000", "116,1,2,3,0;"),
        OwnedTestEntity::new(402, 5, "LABELDSP", "00000200", "402,1,1,1,2,3,0,0,3;"),
    ])
}

fn view_list_associativity_entities(back_pointers: bool) -> Vec<OwnedTestEntity> {
    let suffix = if back_pointers { ",1,3,0" } else { "" };
    vec![
        OwnedTestEntity::new(
            410,
            0,
            "VIEW",
            "00000100",
            format!("410,1,1,0,0,0,0,0,0{suffix};"),
        ),
        OwnedTestEntity::new(402, 6, "VIEWLIST", "00000200", "402,1,1,1,5;"),
        OwnedTestEntity::new(
            116,
            0,
            "VISIBLE",
            "00000000",
            format!("116,1,2,3,0{suffix};"),
        ),
    ]
}

pub(crate) fn view_list_associativity_file(back_pointers: bool) -> Vec<u8> {
    owned_test_file(&view_list_associativity_entities(back_pointers))
}

pub(crate) fn view_list_associativity_file_with_global(
    back_pointers: bool,
    global: &[u8],
) -> Vec<u8> {
    owned_test_file_with_global(&view_list_associativity_entities(back_pointers), global)
}

fn legacy_associativity_entities() -> Vec<OwnedTestEntity> {
    vec![
        OwnedTestEntity::new(116, 0, "NODEPT", "00000000", "116,0,0,0,0,1,3,0;"),
        OwnedTestEntity::new(402, 11, "NODE", "00000400", "402,1,2,1,6HCONSTR,42,1,9,0;"),
        OwnedTestEntity::new(116, 0, "TEXTPT", "00000000", "116,1,2,3,0,1,7,0;"),
        OwnedTestEntity::new(
            402,
            10,
            "TEXTNODE",
            "00000400",
            "402,1,1,5,1.0,2.0,1,1.5708,0,0,0;",
        ),
        OwnedTestEntity::new(402, 8, "SIGNAL", "00000400", "402,1,1,1,1,3HNET,3,11,11;"),
        OwnedTestEntity::new(110, 0, "SIGCURVE", "00000000", "110,0,0,0,1,0,0,1,9,0;"),
    ]
}

pub(crate) fn legacy_associativity_forms_file() -> Vec<u8> {
    owned_test_file_with_display(&legacy_associativity_entities(), &[], &[(11, 1)])
}

pub(crate) fn legacy_associativity_forms_file_with_global(global: &[u8]) -> Vec<u8> {
    owned_test_file_with_global_and_line_fonts(&legacy_associativity_entities(), global, &[(11, 1)])
}

pub(crate) fn legacy_text_node_font_pointer_file() -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(310, 0, "FONT", "00000200", "310,101,4HBASE,,10,1,65,8,0,0;"),
        OwnedTestEntity::new(116, 0, "TEXTPT", "00000000", "116,0,0,0,0,1,5,0;"),
        OwnedTestEntity::new(
            402,
            10,
            "TEXTNODE",
            "00000400",
            "402,1,1,3,1.0,2.0,-1,1.5708,0,0,0;",
        ),
    ])
}

pub(crate) fn flow_associativity_forms_file() -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(
            132,
            0,
            "SIGNALPT",
            "00000400",
            "132,0,0,0,0,101,1,2HP1,0,3HPIN,0,1,1,0,0,1,7,0;",
        ),
        OwnedTestEntity::new(110, 0, "SIGNAL", "00000000", "110,0,0,0,1,0,0,1,7,0;"),
        OwnedTestEntity::new(
            212,
            0,
            "FLOWNAME",
            "00000100",
            "212,1,4,4,1,1,1.5707963267948966,0,0,0,0,0,0,4HFLOW;",
        ),
        OwnedTestEntity::new(
            402,
            18,
            "FLOW",
            "00000200",
            "402,2,0,1,1,1,1,1,1,2,1,3,4HFLOW,5,9;",
        ),
        OwnedTestEntity::new(
            402,
            18,
            "FLOWTAIL",
            "00000200",
            "402,2,0,0,0,1,0,0,1,2,4HTAIL,1,7,0;",
        ),
        OwnedTestEntity::new(
            132,
            0,
            "PIPEPT",
            "00000400",
            "132,0,0,0,0,101,1,2HP2,0,4HPIPE,0,2,2,0,0;",
        ),
        OwnedTestEntity::new(110, 0, "PIPE", "00000000", "110,0,0,0,2,0,0;"),
        OwnedTestEntity::new(
            402,
            20,
            "PIPEFLOW",
            "00000200",
            "402,1,0,1,1,1,0,1,2,11,13,4HPIPE,17;",
        ),
        OwnedTestEntity::new(
            402,
            20,
            "PIPETAIL",
            "00000200",
            "402,1,0,0,0,1,0,0,2,4HTAIL;",
        ),
    ])
}

pub(crate) fn recalculable_dimension_associativity_file() -> Vec<u8> {
    recalculable_dimension_associativity_file_with_orientation(4)
}

pub(crate) fn recalculable_dimension_associativity_file_with_orientation(
    orientation: i64,
) -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(
            212,
            0,
            "DIMNOTE",
            "00010100",
            "212,1,1,1,1,1,1.5707963267948966,0,0,0,0,0,0,1HD;",
        ),
        OwnedTestEntity::new(214, 2, "ARROW1", "00010100", "214,1,2,1,0,0,0,2,0;"),
        OwnedTestEntity::new(214, 2, "ARROW2", "00010100", "214,1,2,1,0,4,0,2,0;"),
        OwnedTestEntity::new(110, 0, "GEOM1", "00000000", "110,0,0,0,0,4,0;"),
        OwnedTestEntity::new(110, 0, "GEOM2", "00000000", "110,4,0,0,4,4,0;"),
        OwnedTestEntity::new(216, 0, "DIMENS", "00000100", "216,1,3,5,0,0,1,13,0;"),
        OwnedTestEntity::new(
            402,
            21,
            "RECALCD",
            "00010200",
            format!("402,1,2,11,{orientation},0,7,0,0,0,0,9,1,4,0,0;"),
        ),
    ])
}

pub(crate) fn text_display_template_forms_file() -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(
            312,
            0,
            "ABSTEXT",
            "00000200",
            "312,4,2,1,1.5707963267948966,0,0,0,10,20,0;",
        ),
        OwnedTestEntity::new(
            312,
            1,
            "INCTEXT",
            "00000200",
            "312,3,1,18,1.5707963267948966,0.25,1,1,2,-1,0;",
        ),
    ])
}

pub(crate) fn out_of_table_text_template_font_file() -> Vec<u8> {
    owned_test_file(&[OwnedTestEntity::new(
        312,
        0,
        "BADFONT",
        "00000200",
        "312,4,2,4,1.5707963267948966,0,0,0,0,0,0;",
    )])
}

pub(crate) fn text_font_definition_file() -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(
            310,
            0,
            "BASEFONT",
            "00000200",
            "310,101,4HBASE,,10,2,65,8,0,3,,0,0,0,4,10,0,8,0,66,8,0,0;",
        ),
        OwnedTestEntity::new(
            310,
            0,
            "MODFONT",
            "00000200",
            "310,102,3HMOD,-1,10,1,67,8,0,2,1,0,0,,8,10;",
        ),
        OwnedTestEntity::new(
            312,
            0,
            "FONTUSE",
            "00000200",
            "312,4,2,-3,1.5707963267948966,0,0,0,0,0,0;",
        ),
    ])
}

pub(crate) fn units_data_file() -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(110, 0, "MEASURED", "00000000", "110,0,0,0,1,0,0,0,1,3;"),
        OwnedTestEntity::new(
            316,
            0,
            "UNITS",
            "00000200",
            "316,3,6HLENGTH,2HKN,1852,4HTIME,1HS,1,5HPLANE,1HD,0.017453292519943295;",
        ),
    ])
}

pub(crate) fn units_data_scope_file() -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(110, 0, "MEASURED", "00000000", "110,0,0,0,1,0,0,0,1,3;"),
        OwnedTestEntity::new(316, 0, "UNITS", "00000200", "316,1,6HLENGTH,2HKN,1852;"),
        OwnedTestEntity::new(110, 0, "UNMEAS", "00000000", "110,0,0,0,2,0,0;"),
    ])
}

pub(crate) fn nested_subfigure_file() -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(110, 0, "MEMBER", "00010000", "110,0,0,0,1,0,0;"),
        OwnedTestEntity::new(308, 0, "CHILD", "00000200", "308,0,5HCHILD,1,1;"),
        OwnedTestEntity::new(408, 0, "CHILDINS", "00000000", "408,3,1,2,3,0.5;"),
        OwnedTestEntity::new(308, 0, "PARENT", "00000200", "308,1,6HPARENT,1,5;"),
        OwnedTestEntity::new(408, 0, "PARENTIN", "00000000", "408,7,10,20,30,2;"),
    ])
}

pub(crate) fn transformed_subfigure_definition_file(
    definition_type: i64,
    instance_type: i64,
    global: &[u8],
    line_font: i64,
    label_display: i64,
    definition_transform: i64,
) -> Vec<u8> {
    assert!(matches!(
        (definition_type, instance_type),
        (308, 408) | (320, 420)
    ));
    let definition_parameters: &str = match definition_type {
        308 => "308,0,3HDEF,1,3;",
        320 => "320,0,3HNET,1,3,1,,,0;",
        _ => panic!("unexpected branch"),
    };
    let instance_parameters: &str = match instance_type {
        408 => "408,5,0,0,0,1;",
        420 => "420,5,0,0,0,1,,,1,,,0;",
        _ => panic!("unexpected branch"),
    };
    let mut entities = vec![
        OwnedTestEntity::new(
            124,
            0,
            "MATRIX",
            "00010000",
            "124,1,0,0,10,0,1,0,20,0,0,1,30;",
        ),
        OwnedTestEntity::new(110, 0, "MEMBER", "00010000", "110,0,0,0,1,0,0;"),
        OwnedTestEntity::new(definition_type, 0, "DEF", "00000200", definition_parameters),
        OwnedTestEntity::new(
            instance_type,
            0,
            "INSTANCE",
            "00000000",
            instance_parameters,
        ),
    ];
    if label_display != 0 {
        entities.extend([
            OwnedTestEntity::new(402, 5, "LABELDSP", "00000200", "402,1,11,1,2,3,13,0,5;"),
            OwnedTestEntity::new(410, 0, "VIEW", "00000100", "410,1,1,0,0,0,0,0,0;"),
            OwnedTestEntity::new(214, 1, "LEADER", "00010100", "214,1,2,1,0,0,0,2,0;"),
        ]);
    }
    let line_fonts = (1..)
        .step_by(2)
        .take(entities.len())
        .map(|sequence| (sequence, line_font))
        .collect::<Vec<_>>();
    owned_test_file_with_fields(
        &entities,
        global,
        DirectoryFields {
            line_fonts: &line_fonts,
            transforms: &[(5, definition_transform)],
            label_displays: &[(5, label_display)],
            ..DirectoryFields::default()
        },
    )
}

pub(crate) fn malformed_occurrence_placement_file() -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(110, 0, "MEMBER", "00010000", "110,0,0,0,1,0,0;"),
        OwnedTestEntity::new(308, 0, "DEF", "00000200", "308,0,10HDEFINITION,1,1;"),
        OwnedTestEntity::new(408, 0, "INSTANCE", "00000000", "408,3,0,3Hbad,0,1;"),
    ])
}

pub(crate) fn occurrence_limit_file() -> Vec<u8> {
    let mut entities = vec![OwnedTestEntity::new(
        308,
        0,
        "EMPTYDEF",
        "00000200",
        "308,0,8HEMPTYDEF,0;",
    )];
    entities.extend(
        (0..101).map(|_| OwnedTestEntity::new(408, 0, "INSTANCE", "00000000", "408,1,0,0,0,1;")),
    );
    owned_test_file(&entities)
}

pub(crate) fn occurrence_depth_limit_file() -> Vec<u8> {
    const INSTANCE_COUNT: usize = 65;
    let mut entities = Vec::with_capacity(INSTANCE_COUNT * 2);
    for index in 0..INSTANCE_COUNT {
        let definition_sequence = 1 + u32::try_from(index).unwrap() * 4;
        let member = if index + 1 < INSTANCE_COUNT {
            format!(",{}", definition_sequence + 6)
        } else {
            String::new()
        };
        let member_count = usize::from(index + 1 < INSTANCE_COUNT);
        entities.push(OwnedTestEntity::new(
            308,
            0,
            format!("DEF{index}"),
            "00000200",
            format!(
                "308,{},1HD,{member_count}{member};",
                INSTANCE_COUNT - index - 1
            ),
        ));
        entities.push(OwnedTestEntity::new(
            408,
            0,
            format!("INS{index}"),
            "00000000",
            format!("408,{definition_sequence},0,0,0,1;"),
        ));
    }
    owned_test_file(&entities)
}

pub(crate) fn malformed_occurrence_definition_file() -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(308, 0, "CHILD", "00000200", "308,0,5HCHILD,0;"),
        OwnedTestEntity::new(408, 0, "CHILDINS", "00000000", "408,1,0,0,0,1;"),
        OwnedTestEntity::new(308, 0, "BROKEN", "00000200", "308,1,6HBROKEN,1,3.;"),
        OwnedTestEntity::new(308, 0, "DANGLING", "00000200", "308,1,8HDANGLING,1,99;"),
    ])
}

pub(crate) fn malformed_network_occurrence_definition_file() -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(
            320,
            0,
            "BROKEN",
            "00000200",
            "320,0,9HBROKENNET,1,3.,0,2HR1,0,0;",
        ),
        OwnedTestEntity::new(420, 0, "NETINST", "00000000", "420,1,0,0,0,1,,,,2HU1,0,0;"),
    ])
}

pub(crate) fn invalid_subfigure_depth_file() -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(308, 0, "CHILD", "00000200", "308,0,5HCHILD,0;"),
        OwnedTestEntity::new(408, 0, "INSTANCE", "00000000", "408,1,0,0,0,1;"),
        OwnedTestEntity::new(308, 0, "PARENT", "00000200", "308,0,6HPARENT,1,3;"),
    ])
}

pub(crate) fn invalid_top_level_occurrence_structure_file() -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(308, 0, "BADDEF", "00000100", "308,0,6HBADDEF,0;"),
        OwnedTestEntity::new(408, 0, "BADINS", "00000000", "408,1,0,0,0,1;"),
        OwnedTestEntity::new(
            320,
            0,
            "NETDEF",
            "00000200",
            "320,0,6HNETDEF,0,0,3HREF,0,0;",
        ),
        OwnedTestEntity::new(408, 0, "WRONGTGT", "00000000", "408,5,0,0,0,1;"),
        OwnedTestEntity::new(420, 0, "NETBAD", "00000000", "420,1,0,0,0,1,,,,2HNI,0,0;"),
    ])
}

fn containing_subfigure_file(containing_status: &'static str) -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(308, 0, "CHILD", "00000200", "308,0,5HCHILD,0;"),
        OwnedTestEntity::new(408, 0, "CHILDINS", "00000000", "408,1,10,20,30,2;"),
        OwnedTestEntity::new(
            308,
            0,
            "CONTNR",
            containing_status,
            "308,1,9HCONTAINER,1,3;",
        ),
        OwnedTestEntity::new(408, 0, "CONTINS", "00000000", "408,5,0,0,0,1;"),
    ])
}

pub(crate) fn rejected_containing_subfigure_file() -> Vec<u8> {
    containing_subfigure_file("00000100")
}

pub(crate) fn admitted_containing_subfigure_file() -> Vec<u8> {
    containing_subfigure_file("00000200")
}

fn containing_network_file(containing_status: &'static str) -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(320, 0, "CHILD", "00000200", "320,0,5HCHILD,0,0,3HREF,0,0;"),
        OwnedTestEntity::new(
            420,
            0,
            "CHILDINS",
            "00000000",
            "420,1,10,20,30,2,,,,5HCHILD,0,0;",
        ),
        OwnedTestEntity::new(
            320,
            0,
            "CONTNR",
            containing_status,
            "320,1,9HCONTAINER,1,3,0,3HREF,0,0;",
        ),
        OwnedTestEntity::new(
            420,
            0,
            "CONTINS",
            "00000000",
            "420,5,0,0,0,1,,,,6HCONTNR,0,0;",
        ),
    ])
}

pub(crate) fn rejected_containing_network_file() -> Vec<u8> {
    containing_network_file("00000100")
}

pub(crate) fn admitted_containing_network_file() -> Vec<u8> {
    containing_network_file("00000200")
}

pub(crate) fn network_subfigure_file() -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(
            320,
            0,
            "NETWORK",
            "00000200",
            "320,0,3HNET,0,1,2HR1,0,2,0,0;",
        ),
        OwnedTestEntity::new(
            420,
            0,
            "NETINST",
            "00000000",
            "420,1,1,2,3,2,,,,2HU1,0,2,0,0;",
        ),
    ])
}

pub(crate) fn wrong_typed_network_instance_file() -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(320, 0, "NETWORK", "00000200", "320,0,3HNET,0,1,2HR1,0,0;"),
        OwnedTestEntity::new(
            420,
            0,
            "NETINST",
            "00000000",
            "420,1,1,2,3,2,,,1HX,2HU1,0,0;",
        ),
    ])
}

pub(crate) fn wrong_typed_network_definition_file() -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(320, 0, "NETWORK", "00000200", "320,0,3HNET,0,1HX,2HR1,0,0;"),
        OwnedTestEntity::new(420, 0, "NETINST", "00000000", "420,1,1,2,3,2,,,,2HU1,0,0;"),
    ])
}

pub(crate) fn connected_network_subfigure_file() -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(
            132,
            0,
            "DEFPIN",
            "00000400",
            "132,0,0,0,0,101,1,2HP1,0,3HPIN,0,1,1,0,3;",
        ),
        OwnedTestEntity::new(320, 0, "NETWORK", "00000200", "320,0,3HNET,0,1,2HR1,0,1,1;"),
        OwnedTestEntity::new(
            132,
            0,
            "INSTPIN",
            "00000400",
            "132,1,2,3,0,101,1,2HP1,0,3HPIN,0,2,1,0,7;",
        ),
        OwnedTestEntity::new(
            420,
            0,
            "NETINST",
            "00000000",
            "420,3,10,20,30,1,,,1,2HU1,0,1,5;",
        ),
    ])
}

pub(crate) fn explicit_multi_pcurve_loop_file() -> Vec<u8> {
    explicit_multi_pcurve_loop_file_with_first_pcurve(
        "126,1,1,1,0,1,0,0,0,1,1,1,1,0,0,0,0.5,0,0,0,1,0,0,1;",
    )
}

pub(crate) fn explicit_multi_pcurve_loop_file_with_first_pcurve(first_pcurve: &str) -> Vec<u8> {
    explicit_multi_pcurve_loop_file_with_carriers(first_pcurve, "110,0,0,0,1,0,0;", true)
}

pub(crate) fn explicit_multi_pcurve_loop_file_with_first_edge(first_edge: &str) -> Vec<u8> {
    explicit_multi_pcurve_loop_file_with_carriers(
        "126,1,1,1,0,1,0,0,0,1,1,1,1,0,0,0,0.5,0,0,0,1,0,0,1;",
        first_edge,
        true,
    )
}

/// The multi-pcurve loop face used through a false Type 514 `OF` logical.
pub(crate) fn reversed_face_use_multi_pcurve_loop_file() -> Vec<u8> {
    explicit_multi_pcurve_loop_file_with_carriers(
        "126,1,1,1,0,1,0,0,0,1,1,1,1,0,0,0,0.5,0,0,0,1,0,0,1;",
        "110,0,0,0,1,0,0;",
        false,
    )
}

fn explicit_multi_pcurve_loop_file_with_carriers(
    first_pcurve: &str,
    first_edge: &str,
    face_use_orientation: bool,
) -> Vec<u8> {
    let mut entities = vec![
        OwnedTestEntity::new(116, 0, "LOCATION", "00010000", "116,0,0,0,0;"),
        OwnedTestEntity::new(123, 0, "NORMAL", "00010000", "123,0,0,1;"),
        OwnedTestEntity::new(190, 0, "SURFACE", "00010000", "190,1,3;"),
    ];
    for (index, parameters) in [
        first_edge,
        "110,1,0,0,1,1,0;",
        "110,1,1,0,0,1,0;",
        "110,0,1,0,0,0,0;",
    ]
    .into_iter()
    .enumerate()
    {
        entities.push(OwnedTestEntity::new(
            110,
            0,
            format!("EDGE{}", index + 1),
            "00010000",
            parameters,
        ));
    }
    entities.extend([
        OwnedTestEntity::new(
            502,
            1,
            "VERTICES",
            "00010000",
            "502,4,0,0,0,1,0,0,1,1,0,0,1,0;",
        ),
        OwnedTestEntity::new(
            504,
            1,
            "EDGES",
            "00010001",
            "504,4,7,15,1,15,2,9,15,2,15,3,11,15,3,15,4,13,15,4,15,1;",
        ),
        OwnedTestEntity::new(126, 1, "PCURVE1", "00010500", first_pcurve),
        OwnedTestEntity::new(
            126,
            1,
            "PCURVE2",
            "00010500",
            "126,1,1,1,0,1,0,0,0,1,1,1,1,0.5,0,0,1,0,0,0,1,0,0,1;",
        ),
        OwnedTestEntity::new(
            508,
            1,
            "LOOP",
            "00010000",
            "508,5,0,17,1,1,2,1,19,0,21,1,15,2,0,0,0,17,2,1,0,0,17,3,1,0,0,17,4,1,0;",
        ),
        OwnedTestEntity::new(510, 1, "FACE", "00010000", "510,5,1,1,23;"),
        OwnedTestEntity::new(
            514,
            2,
            "SHELL",
            "00000000",
            format!("514,1,25,{};", i32::from(face_use_orientation)),
        ),
    ]);
    owned_test_file(&entities)
}

pub(crate) fn explicit_cylinder_seam_file() -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(116, 0, "ORIGIN", "00010000", "116,0,0,0,0;"),
        OwnedTestEntity::new(123, 0, "AXIS", "00010000", "123,0,0,1;"),
        OwnedTestEntity::new(192, 0, "CYLINDER", "00010000", "192,1,3,1;"),
        OwnedTestEntity::new(110, 0, "SEAMEDGE", "00010000", "110,1,0,0,1,0,1;"),
        OwnedTestEntity::new(502, 1, "VERTICES", "00010000", "502,2,1,0,0,1,0,1;"),
        OwnedTestEntity::new(504, 1, "EDGES", "00010001", "504,1,7,9,1,9,2;"),
        OwnedTestEntity::new(
            126,
            1,
            "SEAMUV0",
            "00010500",
            "126,1,1,1,0,1,0,0,0,1,1,1,1,0,0,0,0,1,0,0,1,0,0,1;",
        ),
        OwnedTestEntity::new(
            126,
            1,
            "SEAMUV1",
            "00010500",
            format!(
                "126,1,1,1,0,1,0,0,0,1,1,1,1,{},{},0,{},0,0,0,1,0,0,1;",
                std::f64::consts::TAU,
                1,
                std::f64::consts::TAU
            ),
        ),
        OwnedTestEntity::new(
            508,
            1,
            "SEAMLOOP",
            "00010000",
            "508,2,0,11,1,1,1,1,13,0,11,1,0,1,1,15;",
        ),
        OwnedTestEntity::new(510, 1, "SEAMFACE", "00010000", "510,5,1,1,17;"),
        OwnedTestEntity::new(514, 2, "SEAMSHEL", "00000000", "514,1,19,1;"),
    ])
}

pub(crate) fn multi_pcurve_boundary_file() -> Vec<u8> {
    multi_pcurve_boundary_file_with_first_pcurve(
        "126,1,1,1,0,1,0,0,0,1,1,1,1,0,0,0,1,1,0,0,1,0,0,1;",
    )
}

pub(crate) fn multi_pcurve_boundary_file_with_first_pcurve(first_pcurve: &str) -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(108, 0, "PLANE", "00010000", "108,0,0,1,0,0,0,0,0,0;"),
        OwnedTestEntity::new(
            106,
            63,
            "MODEL",
            "00010000",
            "106,1,5,0,0,0,1,0,1,1,0,1,0,0,0,0;",
        ),
        OwnedTestEntity::new(126, 1, "PCURVE1", "00010500", first_pcurve),
        OwnedTestEntity::new(
            126,
            1,
            "PCURVE2",
            "00010500",
            "126,1,1,1,0,1,0,0,0,1,1,1,1,1,1,0,0,0,0,0,1,0,0,1;",
        ),
        OwnedTestEntity::new(141, 0, "BOUNDARY", "00010000", "141,1,3,1,1,3,1,2,5,7;"),
        OwnedTestEntity::new(143, 0, "BOUNDED", "00000000", "143,1,1,1,9;"),
    ])
}

pub(crate) fn trimmed_plane_with_inner_loop_file() -> Vec<u8> {
    let outer = "106,1,5,0,0,0,1,0,1,1,0,1,0,0;";
    trimmed_plane_with_inner_loop_and_outer_pcurve(outer)
}

pub(crate) fn trimmed_plane_with_inner_loop_and_outer_pcurve(outer_pcurve: &str) -> Vec<u8> {
    trimmed_plane_with_boundaries(outer_pcurve, "144,1,1,1,7,13;")
}

pub(crate) fn trimmed_plane_with_boundaries(
    outer_pcurve: &str,
    trimmed_parameters: &str,
) -> Vec<u8> {
    trimmed_plane_with_boundaries_and_inner(
        outer_pcurve,
        "106,1,5,0,0.25,0.25,0.75,0.25,0.75,0.75,0.25,0.75,0.25,0.25;",
        trimmed_parameters,
    )
}

pub(crate) fn trimmed_plane_with_boundaries_and_inner(
    outer_pcurve: &str,
    inner: &str,
    trimmed_parameters: &str,
) -> Vec<u8> {
    test_boundary_direction::trimmed_plane_with_outer_and_inner(
        "106,1,5,0,0,0,1,0,1,1,0,1,0,0;",
        outer_pcurve,
        inner,
        trimmed_parameters,
    )
}

pub(crate) fn parameter_domain_trimmed_surface_file(trimmed_surface_parameters: &str) -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(
            128,
            0,
            "SURFACE",
            "00010000",
            "128,1,1,1,1,0,0,1,0,0,0,0,1,1,0,0,1,1,1,1,1,1,0,0,0,1,0,0,0,1,0,1,1,0,0,1,0,1;",
        ),
        OwnedTestEntity::new(144, 0, "DOMAIN", "00000000", trimmed_surface_parameters),
    ])
}

pub(crate) fn subrange_nurbs_surface_boundary_file(preference: i64) -> Vec<u8> {
    subrange_nurbs_surface_boundary_file_with_pcurve(
        preference,
        "126,2,2,1,1,1,0,0,0,0,1,1,1,1,1,1,0.2,0.2,0,0.1,0.5,0,0.2,0.2,0,0,1,0,0,1;",
    )
}

pub(crate) fn subrange_nurbs_surface_boundary_file_with_pcurve(
    preference: i64,
    pcurve_parameters: &str,
) -> Vec<u8> {
    subrange_nurbs_surface_boundary_file_with_global(
        preference,
        pcurve_parameters,
        b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,64,38,6,308,15,0H,1.0,2,2HMM,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,0H,0H;",
    )
}

pub(crate) fn subrange_nurbs_surface_boundary_file_with_source_precision() -> Vec<u8> {
    subrange_nurbs_surface_boundary_file_with_source_precision_at("0.1999999")
}

pub(crate) fn subrange_nurbs_surface_boundary_file_with_source_precision_outside_nominal() -> Vec<u8>
{
    subrange_nurbs_surface_boundary_file_with_source_precision_at("0.1999993")
}

fn subrange_nurbs_surface_boundary_file_with_source_precision_at(
    source_coordinate: &str,
) -> Vec<u8> {
    subrange_nurbs_surface_boundary_file_with_global(
        3,
        &format!("126,2,2,1,1,1,0,0,0,0,1,1,1,1,1,1,{source_coordinate},{source_coordinate},0,0.5,0.5,0,{source_coordinate},{source_coordinate},0,0,1,0,0,1;"),
        b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,64,38,6,308,6,0H,1.0,2,2HMM,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,0H,0H;",
    )
}

/// The trimmed-surface file of [`subrange_nurbs_surface_boundary_file_with_pcurve`]
/// with `faces` Type 144 entities that all bound the support by the one
/// curve on surface, so every face shares its parameter curve.
pub(crate) fn subrange_nurbs_surfaces_sharing_pcurve_file(
    preference: i64,
    pcurve_parameters: &str,
    faces: usize,
) -> Vec<u8> {
    subrange_nurbs_surface_boundary_faces_file(
        preference,
        pcurve_parameters,
        b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,64,38,6,308,15,0H,1.0,2,2HMM,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,0H,0H;",
        faces,
    )
}

fn subrange_nurbs_surface_boundary_file_with_global(
    preference: i64,
    pcurve_parameters: &str,
    global: &[u8],
) -> Vec<u8> {
    subrange_nurbs_surface_boundary_faces_file(preference, pcurve_parameters, global, 1)
}

fn subrange_nurbs_surface_boundary_faces_file(
    preference: i64,
    pcurve_parameters: &str,
    global: &[u8],
    faces: usize,
) -> Vec<u8> {
    let mut entities = vec![
        OwnedTestEntity::new(128, 0, "SURFACE", "00010000", "128,1,1,1,1,0,0,1,0,0,0,0,1,1,-1,-1,1,1,1,1,1,1,0,-1,0,1,-1,0,0,1,0,1,1,0,0.2,0.8,-1,1;"),
        OwnedTestEntity::new(106, 63, "MODEL", "00010000", "106,1,5,0,0.2,0.2,0.8,0.2,0.8,0.8,0.2,0.8,0.2,0.2;"),
        OwnedTestEntity::new(126, 2, "PCURVE", "00010500", pcurve_parameters),
        OwnedTestEntity::new(142, 0, "ONSURF", "00010000", format!("142,0,1,5,3,{preference};")),
    ];
    entities.extend(
        (0..faces).map(|_| OwnedTestEntity::new(144, 0, "TRIMMED", "00000000", "144,1,1,0,7;")),
    );
    owned_test_file_with_global(&entities, global)
}

pub(crate) fn independent_boundary_entities_file(include_failing_owner: bool) -> Vec<u8> {
    let mut entities = vec![
        OwnedTestEntity::new(108, 0, "PLANE", "00010000", "108,0,0,1,0,0,0,0,0,0;"),
        OwnedTestEntity::new(
            106,
            63,
            "MODEL",
            "00010000",
            "106,1,5,0,0,0,1,0,1,1,0,1,0,0;",
        ),
        OwnedTestEntity::new(
            106,
            63,
            "PCURVE",
            "00010500",
            "106,1,5,0,0,0,1,0,1,1,0,1,0,0;",
        ),
        OwnedTestEntity::new(142, 0, "CURVSRF", "00000000", "142,0,1,5,3,3;"),
        OwnedTestEntity::new(141, 0, "BOUNDARY", "00000000", "141,1,0,1,1,3,1,1,5;"),
    ];
    if include_failing_owner {
        entities.push(OwnedTestEntity::new(
            108,
            0,
            "PLANE2",
            "00010000",
            "108,0,0,1,0,0,0,0,0,0;",
        ));
        entities.push(OwnedTestEntity::new(
            144,
            0,
            "TRIMMED",
            "00000000",
            "144,11,1,0,7;",
        ));
    }
    owned_test_file(&entities)
}
