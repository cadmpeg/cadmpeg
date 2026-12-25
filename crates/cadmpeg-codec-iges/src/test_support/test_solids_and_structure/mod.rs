// SPDX-License-Identifier: Apache-2.0
//! Solid, B-rep, and structure byte fixtures for crate tests.

use crate::test_support::test_owned::{
    owned_spec, owned_spec_with_global, owned_spec_with_structures, owned_test_file,
    owned_test_file_with_colors, owned_test_file_with_display, owned_test_file_with_levels,
    owned_test_file_with_line_weights, OwnedTestEntity, FIXTURE_GLOBAL,
};
use crate::test_support::test_owned::{owned_test_file_with_fields, DirectoryFields};
use crate::test_support::test_solids_and_structure::test_general_note_variants::{
    new_general_note_file_with_character_metrics, new_general_note_file_with_fields,
    new_general_note_file_with_font, new_general_note_file_with_font_and_character_set,
    new_general_note_parameters,
};
pub(crate) mod test_annotation_variants;
pub(crate) mod test_drawing_views;
mod test_general_note_variants;

pub(crate) fn parametrically_bounded_plane_file() -> Vec<u8> {
    owned_spec_with_global(
        "\
PLANE@00010000 108,0,0,1,0,0,0,0,0,0;
MODEL/63@00010000 106,1,5,0,0,0,1,0,1,1,0,1,0,0;
PCURVE/63@00010500 106,1,5,0,0,0,1,0,1,1,0,1,0,0;
BOUNDARY@00010000 141,1,3,1,1,3,1,1,5;
BOUNDED 143,1,1,1,7;",
        FIXTURE_GLOBAL,
    )
}

pub(crate) fn explicit_open_shell_file() -> Vec<u8> {
    owned_spec_with_global(
        "\
LOCATION@00010000 116,0,0,0,0;
NORMAL@00010000 123,0,0,1;
SURFACE@00010000 190,1,3;
EDGE1@00010000 110,0,0,0,1,0,0;
EDGE2@00010000 110,1,0,0,1,1,0;
EDGE3@00010000 110,1,1,0,0,1,0;
EDGE4@00010000 110,0,1,0,0,0,0;
VERTICES/1@00010000 502,4,0,0,0,1,0,0,1,1,0,0,1,0;
EDGES/1@00010001 504,4,7,15,1,15,2,9,15,2,15,3,11,15,3,15,4,13,15,4,15,1;
LOOP/1@00010000 508,4,0,17,1,1,0,0,17,2,1,0,0,17,3,1,0,0,17,4,1,0;
FACE/1@00010000 510,5,1,1,19;
SHELL/2 514,1,21,1;",
        FIXTURE_GLOBAL,
    )
}

pub(crate) fn explicit_non_manifold_open_shell_file() -> Vec<u8> {
    let mut entities = vec![
        OwnedTestEntity::new(116, 0, "LOCATION", "00010000", "116,0,0,0,0;"),
        OwnedTestEntity::new(123, 0, "NORMAL", "00010000", "123,0,0,1;"),
        OwnedTestEntity::new(190, 0, "SURFACE", "00010000", "190,1,3;"),
    ];
    for (index, parameters) in [
        "110,0,0,0,1,0,0;",
        "110,1,0,0,0,1,0;",
        "110,0,1,0,0,0,0;",
        "110,0,0,0,0,-1,0;",
        "110,0,-1,0,1,0,0;",
        "110,1,0,0,0.5,1,0;",
        "110,0.5,1,0,0,0,0;",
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
        OwnedTestEntity::new(502, 1, "VERTICES", "00010000", "502,5,0,0,0,1,0,0,0,1,0,0,-1,0,0.5,1,0;"),
        OwnedTestEntity::new(504, 1, "EDGES", "00010001", "504,7,7,21,1,21,2,9,21,2,21,3,11,21,3,21,1,13,21,1,21,4,15,21,4,21,2,17,21,2,21,5,19,21,5,21,1;"),
        OwnedTestEntity::new(508, 1, "LOOP1", "00010000", "508,3,0,23,1,1,0,0,23,2,1,0,0,23,3,1,0;"),
        OwnedTestEntity::new(508, 1, "LOOP2", "00010000", "508,3,0,23,1,0,0,0,23,4,1,0,0,23,5,1,0;"),
        OwnedTestEntity::new(508, 1, "LOOP3", "00010000", "508,3,0,23,1,1,0,0,23,6,1,0,0,23,7,1,0;"),
        OwnedTestEntity::new(510, 1, "FACE1", "00010000", "510,5,1,1,25;"),
        OwnedTestEntity::new(510, 1, "FACE2", "00010000", "510,5,1,1,27;"),
        OwnedTestEntity::new(510, 1, "FACE3", "00010000", "510,5,1,1,29;"),
        OwnedTestEntity::new(514, 2, "SHELL", "00000000", "514,3,31,1,33,1,35,1;"),
    ]);
    owned_test_file(&entities)
}

pub(crate) fn explicit_tetrahedron_solid_file() -> Vec<u8> {
    explicit_tetrahedron_solid_file_with_options(false, false)
}

pub(crate) fn explicit_tetrahedron_solid_file_with_transform(transformed: bool) -> Vec<u8> {
    explicit_tetrahedron_solid_file_with_options(transformed, false)
}

pub(crate) fn explicit_tetrahedron_solid_file_with_options(
    transformed: bool,
    inconsistent_radial_sense: bool,
) -> Vec<u8> {
    explicit_tetrahedron_solid_file_extended(transformed, inconsistent_radial_sense, Vec::new())
}

pub(crate) fn explicit_tetrahedron_solid_with_boolean_file() -> Vec<u8> {
    explicit_tetrahedron_solid_file_extended(
        false,
        false,
        vec![
            OwnedTestEntity::new(158, 0, "SPHERE", "00000000", "158,1,2,2,2;"),
            OwnedTestEntity::new(180, 1, "MIXED", "00000000", "180,3,-55,-57,1;"),
            OwnedTestEntity::new(184, 1, "ASSEMBLY", "00000200", "184,2,55,57,0,0;"),
            OwnedTestEntity::new(430, 1, "BREPINST", "00000000", "430,55;"),
        ],
    )
}

/// Two Type 186 solids, at D55 and D57, of one shell.
pub(crate) fn two_solids_of_one_shell_file() -> Vec<u8> {
    explicit_tetrahedron_solid_file_extended(
        false,
        false,
        vec![OwnedTestEntity::new(
            186,
            0,
            "SOLID2",
            "00000000",
            "186,53,1,0;",
        )],
    )
}

fn explicit_tetrahedron_solid_file_extended(
    transformed: bool,
    inconsistent_radial_sense: bool,
    more: Vec<OwnedTestEntity>,
) -> Vec<u8> {
    let mut entities =
        vec![
        OwnedTestEntity::new(116, 0, "POINTA", "00010000", "116,0,0,0,0;"),
        OwnedTestEntity::new(116, 0, "POINTB", "00010000", "116,1,0,0,0;"),
        OwnedTestEntity::new(123, 0, "NEGZ", "00010000", "123,0,0,-1;"),
        OwnedTestEntity::new(123, 0, "NEGY", "00010000", "123,0,-1,0;"),
        OwnedTestEntity::new(123, 0, "NEGX", "00010000", "123,-1,0,0;"),
        OwnedTestEntity::new(123, 0, "DIAG",
            "00010000",
            "123,0.5773502691896258,0.5773502691896258,0.5773502691896258;",
        ),
        OwnedTestEntity::new(190, 0, "SURF1", "00010000", "190,1,5;"),
        OwnedTestEntity::new(190, 0, "SURF2", "00010000", "190,1,7;"),
        OwnedTestEntity::new(190, 0, "SURF3", "00010000", "190,1,9;"),
        OwnedTestEntity::new(190, 0, "SURF4", "00010000", "190,3,11;"),
        OwnedTestEntity::new(110, 0, "AB", "00010000", "110,0,0,0,1,0,0;"),
        OwnedTestEntity::new(110, 0, "AC", "00010000", "110,0,0,0,0,1,0;"),
        OwnedTestEntity::new(110, 0, "AD", "00010000", "110,0,0,0,0,0,1;"),
        OwnedTestEntity::new(110, 0, "BC", "00010000", "110,1,0,0,0,1,0;"),
        OwnedTestEntity::new(110, 0, "BD", "00010000", "110,1,0,0,0,0,1;"),
        OwnedTestEntity::new(110, 0, "CD", "00010000", "110,0,1,0,0,0,1;"),
        OwnedTestEntity::new(502, 1, "VERTICES",
            "00010000",
            "502,4,0,0,0,1,0,0,0,1,0,0,0,1;",
        ),
        OwnedTestEntity::new(504, 1, "EDGES",
            "00010001",
            "504,6,21,33,1,33,2,23,33,1,33,3,25,33,1,33,4,27,33,2,33,3,29,33,2,33,4,31,33,3,33,4;",
        ),
        OwnedTestEntity::new(508, 1, "LOOP1",
            "00010000",
            "508,3,0,35,2,1,0,0,35,4,0,0,0,35,1,0,0;",
        ),
        OwnedTestEntity::new(508, 1, "LOOP2",
            "00010000",
            "508,3,0,35,1,1,0,0,35,5,1,0,0,35,3,0,0;",
        ),
        OwnedTestEntity::new(508, 1, "LOOP3",
            "00010000",
            "508,3,0,35,3,1,0,0,35,6,0,0,0,35,2,0,0;",
        ),
        if inconsistent_radial_sense {
            OwnedTestEntity::new(508, 1, "LOOP4",
                "00010000",
                "508,3,0,35,4,1,0,0,35,6,0,0,0,35,5,0,0;",
            )
        } else {
            OwnedTestEntity::new(508, 1, "LOOP4",
                "00010000",
                "508,3,0,35,4,1,0,0,35,6,1,0,0,35,5,0,0;",
            )
        },
        OwnedTestEntity::new(510, 1, "FACE1", "00010000", "510,13,1,1,37;"),
        OwnedTestEntity::new(510, 1, "FACE2", "00010000", "510,15,1,1,39;"),
        OwnedTestEntity::new(510, 1, "FACE3", "00010000", "510,17,1,1,41;"),
        OwnedTestEntity::new(510, 1, "FACE4", "00010000", "510,19,1,1,43;"),
        OwnedTestEntity::new(514, 1, "SHELL", "00010000", "514,4,45,1,47,1,49,1,51,1;"),
        OwnedTestEntity::new(186, 0, "SOLID", "00000000", "186,53,1,0;"),
    ];
    if transformed {
        entities.push(OwnedTestEntity::new(
            124,
            0,
            "PLACE",
            "00010000",
            "124,1,0,0,10,0,1,0,20,0,0,1,30;",
        ));
    }
    entities.extend(more);
    let transforms: &[(u32, i64)] = if transformed { &[(55, 57)] } else { &[] };
    owned_test_file_with_fields(
        &entities,
        FIXTURE_GLOBAL,
        DirectoryFields {
            transforms,
            ..DirectoryFields::default()
        },
    )
}

pub(crate) fn explicit_vertex_loop_file() -> Vec<u8> {
    explicit_vertex_loop_file_with_outer_flag(true)
}

pub(crate) fn explicit_vertex_loop_file_with_outer_flag(has_outer_loop: bool) -> Vec<u8> {
    owned_spec(&format!(
        "\
CENTER@00010000 116,0,0,0,0;
SPHERE@00010000 196,1,1;
POLE/1@00010000 502,1,0,0,1;
VLOOP/1@00010000 508,1,1,5,1,0,0;
FACE/1@00010000 510,3,1,{},7;
SHELL/2 514,1,9,1;",
        i32::from(has_outer_loop),
    ))
}

pub(crate) fn colored_explicit_vertex_loop_file() -> Vec<u8> {
    explicit_vertex_loop_file_with_face_properties(&[])
}

/// [`colored_explicit_vertex_loop_file`] whose Type 510 face at D9 points to
/// one physically dependent Type 406 Form 15 property for each Parameter Data
/// of `names`, at D15, D17, and so on.
pub(crate) fn explicit_vertex_loop_file_with_face_properties(names: &[&str]) -> Vec<u8> {
    let face = if names.is_empty() {
        "510,3,1,1,7;".to_owned()
    } else {
        let pointers = (0..names.len())
            .map(|index| (15 + 2 * index).to_string())
            .collect::<Vec<_>>();
        format!("510,3,1,1,7,0,{},{};", names.len(), pointers.join(","))
    };
    let mut entities = vec![
        OwnedTestEntity::new(116, 0, "CENTER", "00010000", "116,0,0,0,0;"),
        OwnedTestEntity::new(196, 0, "SPHERE", "00010000", "196,1,1;"),
        OwnedTestEntity::new(502, 1, "POLE", "00010000", "502,1,0,0,1;"),
        OwnedTestEntity::new(508, 1, "VLOOP", "00010000", "508,1,1,5,1,0,0;"),
        OwnedTestEntity::new(510, 1, "FACE", "00010000", face),
        OwnedTestEntity::new(514, 2, "SHELL", "00000000", "514,1,9,1;"),
        OwnedTestEntity::new(314, 0, "COLOR", "00000200", "314,20,40,60,6Hcustom;"),
    ];
    entities.extend(
        names
            .iter()
            .map(|name| OwnedTestEntity::new(406, 15, "NAME", "00010000", *name)),
    );
    owned_test_file_with_colors(&entities, &[(9, -13), (11, 2), (13, 2)])
}

pub(crate) fn line_font_definitions_file() -> Vec<u8> {
    let entities = [
        OwnedTestEntity::new(308, 0, "TEMPLATE", "00000200", "308,0,4HMARK,0;"),
        OwnedTestEntity::new(304, 1, "SYMBOLS", "00000200", "304,1,1,2,0.5;"),
        OwnedTestEntity::new(304, 2, "PATTERN", "00000200", "304,5,2,1,2,1,2,2H16;"),
        OwnedTestEntity::new(110, 0, "LINE", "00000000", "110,0,0,0,1,0,0;"),
    ];
    owned_test_file_with_display(&entities, &[], &[(3, 1), (5, 2), (7, -5)])
}

/// [`leveled_line_file_on`] with the line on level 5.
pub(crate) fn leveled_line_file(properties: &[(i64, &str, i64)]) -> Vec<u8> {
    leveled_line_file_on(5, properties)
}

/// A Type 110 line at D1 with the Directory level `line_level`, then one
/// Type 406 property for each of `properties` (form, Parameter Data,
/// Directory level) at D3, D5, and so on.
pub(crate) fn leveled_line_file_on(line_level: i64, properties: &[(i64, &str, i64)]) -> Vec<u8> {
    let mut entities = vec![OwnedTestEntity::new(
        110,
        0,
        "LINE",
        "00000000",
        "110,0,0,0,1,0,0;",
    )];
    let mut levels = vec![(1, line_level)];
    for (index, (form, parameters, level)) in properties.iter().enumerate() {
        entities.push(OwnedTestEntity::new(
            406,
            *form,
            "PROPERTY",
            "00000200",
            *parameters,
        ));
        levels.push((u32::try_from(2 * index + 3).unwrap(), *level));
    }
    owned_test_file_with_levels(&entities, &levels)
}

pub(crate) fn definition_levels_file() -> Vec<u8> {
    let entities = [
        OwnedTestEntity::new(406, 1, "LEVELS", "00000200", "406,3,2,7,11;"),
        OwnedTestEntity::new(110, 0, "LINE", "00000000", "110,0,0,0,1,0,0;"),
    ];
    owned_test_file_with_levels(&entities, &[(3, -1)])
}

pub(crate) fn weighted_line_file() -> Vec<u8> {
    let entities = [OwnedTestEntity::new(
        110,
        0,
        "LINE",
        "00000000",
        "110,0,0,0,1,0,0;",
    )];
    owned_test_file_with_line_weights(&entities, &[(1, 1)])
}

pub(crate) fn primitive_solids_file() -> Vec<u8> {
    owned_spec(
        "\
BLOCK 150,2,3,4,1,2,3,1,0,0,0,0,1;
DEFAULT 150,1,2,3,,,,,,,,,;
WEDGE 152,4,3,2,1,0,0,0,1,0,0,0,0,1;
CYLINDER 154,5,2,1,2,3,0,0,1;
FRUSTUM 156,5,3,1,1,2,3,0,0,1;
SPHERE 158,2,1,2,3;
TORUS 160,4,1,1,2,3,0,0,1;
ELLIPSO 168,4,3,2,1,2,3,1,0,0,0,0,1;",
    )
}

pub(crate) fn procedural_and_boolean_solids_file() -> Vec<u8> {
    owned_spec(
        "\
PROFILE1@00010000 110,1,0,0,2,0,0;
PROFILE2@00010000 100,0,0,0,1,0,1,0;
REVOPEN 162,1,0.5,0,0,0,0,1,0;
REVCLOSE/1 162,3,1,0,0,0,0,1,0;
EXTRUDE 164,3,5,0,0,1;
SPHERE1 158,2,0,0,0;
SPHERE2 158,1,3,0,0;
UNION 180,3,-11,-13,1;
SELECT@00000300 182,15,1,0,0;",
    )
}

pub(crate) fn solid_assembly_file() -> Vec<u8> {
    owned_spec(
        "\
SPHERE1 158,1,0,0,0;
SPHERE2 158,1,3,0,0;
MOVE@00010000 124,1,0,0,10,0,1,0,0,0,0,1,0;
ASSEMBLY@00000200 184,2,1,3,0,5;",
    )
}

pub(crate) fn solid_instance_file() -> Vec<u8> {
    owned_spec("SPHERE 158,2,1,2,3;\nINSTANCE 430,1;")
}

pub(crate) fn nested_brep_boolean_file() -> Vec<u8> {
    owned_spec(
        "\
BREP 186,0,1,0;
BREPINST/1 430,1;
SPHERE 158,1,0,0,0;
INSF0 180,3,-3,-5,1;
INSF1/1 180,3,-3,-5,1;
DIRECT/1 180,3,-1,-5,1;
NESTF0 180,3,-11,-5,1;
NESTF1/1 180,3,-11,-5,1;
BADNEST 180,3,-9,-5,1;",
    )
}

pub(crate) fn patterned_instance_file() -> Vec<u8> {
    owned_spec(
        "\
BASE 116,0,0,0,0;
RECT 412,1,2,1,2,3,2,3,10,5,0.25,1,0,2;
CIRCLE 414,3,4,10,20,30,8,0.5,1.25,2,1,1,3;",
    )
}

pub(crate) fn external_reference_forms_file() -> Vec<u8> {
    owned_spec(
        "\
EXTDEF 416,8Hpart.igs,7HBRACKET;
EXTFILE/1 416,12Hassembly.igs;
EXTLOGIC/2 416,9Hsheet.igs,7HFLANGE1;
NATIVE/3 416,5HMOTOR;
LIBRARY/4 416,7HDEVICES,5HRELAY;",
    )
}

pub(crate) fn group_forms_file() -> Vec<u8> {
    owned_spec(
        "\
ORDERED 116,1,2,3,0,1,3,0;
GROUP1/14 402,1,1;
UNORDER 116,4,5,6,0;
GROUP2/7 402,1,5;",
    )
}

pub(crate) fn attribute_definition_forms_file() -> Vec<u8> {
    owned_spec(
        "\
ATTRDEF 322,4HMETA,1,2,10,1,1,11,3,1;
ATTRROW/1 322,4HROW1,1,2,10,1,1,42,11,3,1,5HSTEEL;
ATTRDSP/2 322,4HROW2,1,2,10,2,1,3.5,0,11,6,1,1,0;",
    )
}

pub(crate) fn attribute_instance_forms_file() -> Vec<u8> {
    owned_spec_with_structures(
        "\
ATTRDEF 322,4HMETA,1,2,10,1,1,11,3,1;
ATTRONE 422,7,5HSTEEL;
ATTRTAB/1 422,2,8,4HIRON,9,5HBRASS;",
        &[(3, -1), (5, -1)],
    )
}

pub(crate) fn attribute_instance_ignored_structures_file() -> Vec<u8> {
    owned_spec_with_structures(
        "\
ATTRDEF 322,4HMETA,1,1,10,1,1;
BLANK 422,7;
POSITIVE 422,8;",
        &[(5, 1)],
    )
}

pub(crate) fn structure_target_rules_file() -> Vec<u8> {
    owned_spec_with_structures(
        "\
WRNGATTR/1 322,1HX,0,0;
ATTRINST 422;
ASSOCDEF/5001@00000200 302,0;
ASSOC/5001@00000200 402;
OTHERDEF/5002@00000200 302,0;
BADASSOC/5001@00000200 402;
MACRODEF@00000200 306;
MACRO 600;
BADOWNER 116,0,0,0,0;",
        &[(3, -1), (7, -5), (11, -9), (15, -13), (17, -1)],
    )
}

pub(crate) fn product_property_file() -> Vec<u8> {
    owned_spec(
        "\
COMP 116,0,0,0,0,0,2,3,5;
REFDES/7@00010000 406,1,2HR1;
NAME/15@00010000 406,1,7HBRACKET;",
    )
}

pub(crate) fn scalar_property_forms_file() -> Vec<u8> {
    let cases = [
        (2, "406,3,0,1,2;"),
        (3, "406,2,17,5HPOWER;"),
        (4, "406,2,1,0;"),
        (5, "406,5,0.25,0,2,1,0.1;"),
        (6, "406,5,0.5,0.45,1,2,8;"),
        (8, "406,1,3HPA7;"),
        (9, "406,4,7HGENERIC,6HMIL123,6HVEND42,5HINT99;"),
        (10, "406,6,1,0,1,0,1,0;"),
        (12, "406,2,8HBASE.IGS,10HDETAIL.IGS;"),
        (13, "406,3,2.5,3HAWG,7HANSI123;"),
        (14, "406,2,4HMAIN,3HHOT;"),
        (18, "406,1,12.5;"),
        (19, "406,1,223;"),
        (20, "406,1,1;"),
        (21, "406,1,0;"),
    ];
    let entities = cases
        .into_iter()
        .map(|(form, parameters)| {
            OwnedTestEntity::new(406, form, format!("PROP{form}"), "00000000", parameters)
        })
        .collect::<Vec<_>>();
    owned_test_file(&entities)
}

pub(crate) fn invalid_drilled_hole_layer_order_file() -> Vec<u8> {
    owned_test_file(&[OwnedTestEntity::new(
        406,
        6,
        "DRILL",
        "00000000",
        "406,5,0.5,0.45,1,8,2;",
    )])
}

pub(crate) fn equal_drilled_hole_layer_range_file() -> Vec<u8> {
    owned_test_file(&[OwnedTestEntity::new(
        406,
        6,
        "DRILL",
        "00000000",
        "406,5,0.5,0.45,1,2,2;",
    )])
}

pub(crate) fn grid_property_file() -> Vec<u8> {
    owned_spec(
        "\
VIEW@00020100 410,1,1,0,0,0,0,0,0;
GRID/22@00010000 406,9,1,1,0,0,0,5,10,20,30;
DRAWING/1@00000100 404,1,1,0,0,0,0,0,1,3;",
    )
}

pub(crate) fn group_type_property_file() -> Vec<u8> {
    owned_spec(
        "\
ITEM 116,0,0,0;
GROUP/7 402,1,1,0,1,5;
GROUPTYP/23@00010000 406,2,5,5HDRILL;",
    )
}

pub(crate) fn lep_property_forms_file() -> Vec<u8> {
    owned_spec(
        "\
LAYERMAP/24 406,9,2,10,4HTOP1,1,8HSIGNAL_T,20,4HCORE,0,9HUNDEFINED;
STACKUP/25 406,5,5HBOARD,3,10,20,30;
HOLE 116,0,0,0,0,0,1,7;
DRILL/26@00010000 406,3,0.8,0.7,5;",
    )
}

pub(crate) fn variable_schema_property_forms_file() -> Vec<u8> {
    owned_spec(
        "\
OWNER 116,0,0,0,0,0,1,3;
GENERIC/27@00010000 406,14,4HMETA,6,0,,1,42,2,3.5,3,5HSTEEL,4,1,6,1;
TABULAR/11 406,9,5,1,1,2,2,50,25,33,46;",
    )
}

pub(crate) fn dimension_property_forms_file() -> Vec<u8> {
    owned_spec(
        "\
DIMNOTE@00010100 212,1,1,1,1,1,1.5707963267948966,0,0,0,0,0,0,1HA;
ARROW/1@00010100 214,1,2,1,0,0,0,2,0;
DIMENS@00000100 216,1,3,3,0,0,0,4,7,9,11,13;
DIMUNITS/28 406,6,0,2,,2HMM,0,3;
DIMTOL/29 406,8,0,2,,0.1,-0.1,0,0,3;
BASICDIM/31@00010000 406,8,0,0,2,0,2,1,0,1;
DIMDISP/30@00010000 406,14,2,1,1,3HDIA,0,1.5707963267948966,1,0,0,0,12.5,1,1,1,1;",
    )
}

pub(crate) fn drawing_metadata_property_forms_file() -> Vec<u8> {
    owned_spec(
        "\
VIEW@00020100 410,1,1,0,0,0,0,0,0;
APPROVAL/32 406,3,4HJANE,3HENG,15H20260714.123456;
SHEETID/33 406,2,2,1HC;
DRAWING/1@00000100 404,1,1,0,0,0,0,0,2,3,5;",
    )
}

pub(crate) fn duplicate_drawing_sheet_ids_file() -> Vec<u8> {
    drawing_sheet_ids_file("C", false)
}

pub(crate) fn distinct_drawing_sheet_ids_file() -> Vec<u8> {
    drawing_sheet_ids_file("D", false)
}

pub(crate) fn shared_drawing_sheet_id_file() -> Vec<u8> {
    drawing_sheet_ids_file("C", true)
}

fn drawing_sheet_ids_file(second_sid: &str, share_first_property: bool) -> Vec<u8> {
    let second_drawing_property = if share_first_property { 3 } else { 9 };
    let mut entities = vec![
        OwnedTestEntity::new(410, 0, "VIEW1", "00020100", "410,1,1,0,0,0,0,0,0;"),
        OwnedTestEntity::new(406, 33, "SHEET1", "00000000", "406,2,2,1HC;"),
        OwnedTestEntity::new(404, 1, "DRAWING1", "00000100", "404,1,1,0,0,0,0,0,1,3;"),
        OwnedTestEntity::new(410, 0, "VIEW2", "00020100", "410,2,1,0,0,0,0,0,0;"),
    ];
    if !share_first_property {
        entities.push(OwnedTestEntity::new(
            406,
            33,
            "SHEET2",
            "00000000",
            format!("406,2,2,1H{second_sid};"),
        ));
    }
    entities.push(OwnedTestEntity::new(
        404,
        1,
        "DRAWING2",
        "00000100",
        format!("404,1,7,0,0,0,0,0,1,{second_drawing_property};"),
    ));
    owned_test_file(&entities)
}

pub(crate) fn text_score_property_forms_file() -> Vec<u8> {
    owned_spec(
        "\
NOTE@00010100 212,1,5,1,1,1,1.5707963267948966,0,0,0,0,0,0,5HABCDE,0,2,3,5;
UNDER/34@00010000 406,4,1,1,2,4;
OVER/35@00010000 406,4,1,1,3,5;",
    )
}

pub(crate) fn closure_property_file() -> Vec<u8> {
    owned_spec(
        "\
SURFACE 108,0,0,1,0,0,0,0,0,0,0,1,3;
CLOSURE/36@00010000 406,2,0,1;",
    )
}

pub(crate) fn view_forms_file() -> Vec<u8> {
    owned_spec(
        "\
ORTHO@00000100 410,1,,0,0,0,0,0,0;
PERSP/1@00000100 410,2,1.5,0,0,1,0,0,0,0,0,10,0,1,0,5,-2,2,-1,1,3,-5,5;
SCALE/1@00000100 410,3,1,0,0,1E-200,0,0,0,0,0,10,0,1E-200,0,5,-2,2,-1,1,0,0,0;",
    )
}

pub(crate) fn out_of_table_depth_clipping_view_file() -> Vec<u8> {
    owned_spec("BADDCI/1@00000100 410,2,1.5,0,0,1,0,0,0,0,0,10,0,1,0,5,-2,2,-1,1,4,-5,5;")
}

pub(crate) fn out_of_table_segmented_display_file() -> Vec<u8> {
    owned_spec(
        "\
VIEW@00000100 410,1,1,0,0,0,0,0,0;
BADDF/19@00000100 402,1,1,0.5,2,0,0,0;",
    )
}

pub(crate) fn defaulted_text_and_view_fields_file() -> Vec<u8> {
    owned_spec(
        "\
NOTE@00000100 212,1,1,1,1,,,,,,,,,1HA;
TEMPLATE@00000200 312,0,0;
EMPTY@00000100 212,1,0;
NEWNOTE@00000100 213,0,0,0,0,0,0,0,0,0,0,0,1,0,2,3,-0.5,0,18,0,4HTUNL,1,0,0,1,1.5707963267948966,0,0,0,0,0,0,1HA;
VIEW@00000100 410,1,1.,,,,,,;",
    )
}

pub(crate) fn view_visibility_forms_file() -> Vec<u8> {
    owned_spec(
        "\
VIEW1@00000100 410,1,1,0,0,0,0,0,0,1,3,0;
VISIBLE/3@00000100 402,1,0,1;
VIEW2@00000100 410,2,1,0,0,0,0,0,0,1,7,0;
DISPLAY/4@00000100 402,1,0,5,1,0,2,3;",
    )
}

pub(crate) fn segmented_view_visibility_file() -> Vec<u8> {
    owned_spec(
        "\
VIEW@00000100 410,1,1,0,0,0,0,0,0;
SEGMENTS/19@00000100 402,2,1,0.5,0,,,1,1,1.0,1,2,3,4;",
    )
}

pub(crate) fn drawing_with_properties_file() -> Vec<u8> {
    owned_spec(
        "\
VIEW@00020100 410,1,1,0,0,0,0,0,0;
NOTELOC@00010100 116,5,6,0,0;
SIZE/16@00010000 406,2,210,297;
UNITS/17@00010000 406,2,2,2HMM;
NAME/15@00010000 406,1,7HDETAIL1;
DRAWING/1@00000100 404,1,1,10,20,0.5,1,3,0,3,5,7,9;",
    )
}

pub(crate) fn drawing_with_conflicting_size_properties_file() -> Vec<u8> {
    owned_spec(
        "\
VIEW@00020100 410,1,1,0,0,0,0,0,0;
NOTELOC@00010100 116,5,6,0,0;
SIZEA/16@00010000 406,2,210,297;
UNITS/17@00010000 406,2,2,2HMM;
NAME/15@00010000 406,1,7HDETAIL1;
SIZEB/16@00010000 406,2,216,297;
DRAWING/1@00000100 404,1,1,10,20,0.5,1,3,0,4,5,7,9,11;",
    )
}

pub(crate) fn text_annotation_file() -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(212, 0, "NOTE", "00000100", "212,2,5,20,4,1,1.5707963267948966,0,0,0,1,2,0,5HALPHA,3,12,3,18,1.5707963267948966,0.25,1,1,4,5,0,3HBET;"),
        OwnedTestEntity::new(213, 0, "NEWNOTE", "00000100", "213,40,20,2,0,20,0,0,0,18,0,-5,1,0,2,3,-0.5,0,18,0,4HTUNL,4,12,3,1,1.5707963267948966,0,0,0,2,18,0,4HTOL!;"),
    ])
}

pub(crate) fn defaulted_new_general_note_file() -> Vec<u8> {
    new_general_note_file_with_character_metrics("1", "1")
}

pub(crate) fn omitted_font_style_new_general_note_file() -> Vec<u8> {
    new_general_note_file_with_font("0", "1", "1", "", "0", "")
}

pub(crate) fn variable_spacing_default_new_general_note_file() -> Vec<u8> {
    new_general_note_file_with_fields("1", "1", "1", "", "0")
}

pub(crate) fn zero_character_metrics_new_general_note_file() -> Vec<u8> {
    new_general_note_file_with_character_metrics("0", "0")
}

pub(crate) fn omitted_character_metrics_new_general_note_file() -> Vec<u8> {
    new_general_note_file_with_character_metrics("", "")
}

pub(crate) fn omitted_character_count_new_general_note_file() -> Vec<u8> {
    new_general_note_file_with_fields("0", "1", "1", "", "")
}

pub(crate) fn new_general_note_character_set_file(character_set: &str) -> Vec<u8> {
    new_general_note_file_with_font_and_character_set("0", "1", "1", "0", "0", "1", character_set)
}

fn new_general_note_character_set_pointer_file(
    target_line: &str,
    note_label: &str,
    pointer: &str,
) -> Vec<u8> {
    owned_spec(&format!(
        "{target_line}\n{note_label}@00000100 {};",
        new_general_note_parameters("0", "1", "1", "0", "0", "1", pointer)
    ))
}

pub(crate) fn new_general_note_type_310_character_set_file() -> Vec<u8> {
    new_general_note_character_set_pointer_file(
        "FONT@00000200 310,101,4HBASE,,10,1,65,8,0,0;",
        "CUSTOM",
        "-1",
    )
}

pub(crate) fn new_general_note_even_character_set_pointer_file() -> Vec<u8> {
    new_general_note_character_set_pointer_file(
        "FONT@00000200 310,101,4HBASE,,10,1,65,8,0,0;",
        "EVEN",
        "-2",
    )
}

pub(crate) fn new_general_note_wrong_type_character_set_pointer_file() -> Vec<u8> {
    new_general_note_character_set_pointer_file(
        "COLOR@00000200 314,20,40,60,6HCUSTOM;",
        "WRONG",
        "-1",
    )
}

pub(crate) fn malformed_general_note_parameter_types_file() -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(212, 0, "BAD212", "00000100", "212,1,1,1,1,1.0,,,,,,,,1HA;"),
        OwnedTestEntity::new(
            213,
            0,
            "BAD213",
            "00000100",
            "213,0,0,2.0,0,0,0,0,0,0,0,0,1,0,1,1,,,,,0,,,,,,,,,,;",
        ),
    ])
}

pub(crate) fn malformed_view_parameter_type_file() -> Vec<u8> {
    owned_test_file(&[OwnedTestEntity::new(
        410,
        0,
        "BADVIEW",
        "00000100",
        "410,1.0,1.,,,,,,;",
    )])
}

pub(crate) fn negative_text_box_dimensions_file() -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(212, 0, "NEG212", "00000100", "212,1,1,-1,1,1.5707963267948966,0,0,0,0,0,0,1HA;"),
        OwnedTestEntity::new(213, 0, "NEG213", "00000100", "213,-10,10,0,0,0,0,0,0,0,0,0,1,0,1,1,0,0,1,0,0,1,-2,1,1,1.5707963267948966,0,0,0,0,0,0,1HA;"),
    ])
}
