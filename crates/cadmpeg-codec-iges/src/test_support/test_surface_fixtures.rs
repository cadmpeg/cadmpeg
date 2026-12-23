use crate::test_support::test_owned::{
    owned_test_file, owned_test_file_with_fields, owned_test_file_with_global,
    owned_test_file_with_global_and_line_fonts, DirectoryFields, OwnedTestEntity, FIXTURE_GLOBAL,
};

pub(crate) fn nurbs_surface_file() -> Vec<u8> {
    nurbs_surface_file_with_parameters(
        b"128,1,1,1,1,0,0,1,0,0,0,0,1,1,0,0,1,1,1,1,1,1,0,0,0,1,0,0,0,1,0,1,1,0,0,1,0,1;",
    )
}

pub(crate) fn degree_zero_nurbs_surface_file() -> Vec<u8> {
    nurbs_surface_file_with_parameters(b"128,0,0,0,0,1,1,1,0,0,0,1,0,1,1,1,2,3,0,1,0,1;")
}

pub(crate) fn multispan_degree_zero_nurbs_surface_file() -> Vec<u8> {
    nurbs_surface_file_with_parameters(b"128,1,0,0,0,0,1,1,0,0,0,1,2,0,1,1,1,1,2,3,4,5,6,0,2,0,1;")
}

fn nurbs_surface_file_with_parameters(parameters: &[u8]) -> Vec<u8> {
    owned_test_file_with_global(
        &[OwnedTestEntity::new(
            128, 0, "SURFACE", "00000000", parameters,
        )],
        FIXTURE_GLOBAL,
    )
}

pub(crate) fn ruled_surface_file() -> Vec<u8> {
    ruled_surface_file_with_developable_flag(1)
}

pub(crate) fn ruled_surface_file_with_developable_flag(developable_flag: i64) -> Vec<u8> {
    owned_test_file_with_global(
        &[
            OwnedTestEntity::new(110, 0, "RAIL1", "00010000", "110,0,0,0,1,0,0;"),
            OwnedTestEntity::new(110, 0, "RAIL2", "00010000", "110,0,1,0,1,1,0;"),
            OwnedTestEntity::new(
                118,
                1,
                "RULED",
                "00000000",
                format!("118,1,3,0,{developable_flag};"),
            ),
        ],
        FIXTURE_GLOBAL,
    )
}

pub(crate) fn rational_ruled_surface_file() -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(
            126,
            0,
            "RAT1",
            "00000000",
            "126,2,2,1,0,0,0,0,0,0,1,1,1,1,0.5,1,0,0,0,1,1,0,2,0,0,0,1,0,0,1;",
        ),
        OwnedTestEntity::new(
            126,
            0,
            "RAT2",
            "00000000",
            "126,2,2,1,0,0,0,0,0,0,1,1,1,1,0.25,1,0,0,1,1,1,1,2,0,1,0,1,0,0,1;",
        ),
        OwnedTestEntity::new(118, 1, "RRULED", "00000000", "118,1,3,0,1;"),
    ])
}

pub(crate) fn circular_ruled_surface_file() -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(100, 0, "CIRC1", "00000000", "100,0,0,0,1,0,1,0;"),
        OwnedTestEntity::new(100, 0, "CIRC2", "00000000", "100,0,0,2,1,2,1,2;"),
        OwnedTestEntity::new(118, 0, "CRULED", "00000000", "118,1,3,0,1;"),
    ])
}

pub(crate) fn composite_ruled_surface_file() -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(110, 0, "RAIL1A", "00010000", "110,0,0,0,1,0,0;"),
        OwnedTestEntity::new(110, 0, "RAIL1B", "00010000", "110,1,0,0,2,0,0;"),
        OwnedTestEntity::new(102, 0, "RAIL1", "00000000", "102,2,1,3;"),
        OwnedTestEntity::new(110, 0, "RAIL2A", "00010000", "110,0,1,0,1,1,0;"),
        OwnedTestEntity::new(110, 0, "RAIL2B", "00010000", "110,1,1,0,2,1,0;"),
        OwnedTestEntity::new(102, 0, "RAIL2", "00000000", "102,2,7,9;"),
        OwnedTestEntity::new(118, 1, "RULED", "00000000", "118,5,11,0,1;"),
    ])
}

pub(crate) fn composite_tabulated_cylinder_file() -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(110, 0, "DIRECT1", "00010000", "110,0,0,0,1,0,0;"),
        OwnedTestEntity::new(110, 0, "DIRECT2", "00010000", "110,1,0,0,2,0,0;"),
        OwnedTestEntity::new(102, 0, "DIRECT", "00000000", "102,2,1,3;"),
        OwnedTestEntity::new(122, 0, "TABULATE", "00000000", "122,5,0,0,2;"),
    ])
}

pub(crate) fn tabulated_cylinder_file() -> Vec<u8> {
    owned_test_file_with_global(
        &[
            OwnedTestEntity::new(110, 0, "DIRECTRX", "00010000", "110,0,0,0,1,0,0;"),
            OwnedTestEntity::new(122, 0, "TABULATE", "00000000", "122,1,0,0,2;"),
        ],
        FIXTURE_GLOBAL,
    )
}

pub(crate) fn tabulated_hyperbola_file() -> Vec<u8> {
    owned_test_file(&tabulated_hyperbola_entities())
}

pub(crate) fn tabulated_hyperbola_file_with_global(global: &[u8]) -> Vec<u8> {
    owned_test_file_with_global_and_line_fonts(
        &tabulated_hyperbola_entities(),
        global,
        &[(1, 1), (3, 1)],
    )
}

fn tabulated_hyperbola_entities() -> Vec<OwnedTestEntity> {
    vec![
        OwnedTestEntity::new(
            104,
            2,
            "HYPERBOL",
            "00010000",
            "104,0.25,0,-0.1111111111111111,0,0,-1,0,2,0,3.086161269630487,3.525603580931404;",
        ),
        OwnedTestEntity::new(
            122,
            0,
            "TABULATE",
            "00000000",
            "122,1,3.086161269630487,3.525603580931404,2;",
        ),
    ]
}

pub(crate) fn surface_of_revolution_file() -> Vec<u8> {
    owned_test_file_with_global(
        &[
            OwnedTestEntity::new(110, 0, "AXIS", "00010000", "110,0,0,0,0,0,2;"),
            OwnedTestEntity::new(110, 0, "PROFILE", "00010000", "110,1,0,0,1,0,2;"),
            OwnedTestEntity::new(
                120,
                0,
                "REVOLVE",
                "00000000",
                "120,1,3,0,1.5707963267948966;",
            ),
        ],
        FIXTURE_GLOBAL,
    )
}

pub(crate) fn ellipse_surface_of_revolution_file() -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(110, 0, "AXIS", "00010000", "110,0,0,0,0,0,1;"),
        OwnedTestEntity::new(
            104,
            0,
            "ELLIPSE",
            "00010000",
            "104,0.25,0,1,0,0,-1,0,2,0,0,1;",
        ),
        OwnedTestEntity::new(
            120,
            0,
            "REVOLVE",
            "00000000",
            "120,1,3,0,1.5707963267948966;",
        ),
    ])
}

pub(crate) fn line_surface_of_revolution_file() -> Vec<u8> {
    owned_test_file(&line_surface_of_revolution_entities())
}

pub(crate) fn line_surface_of_revolution_file_with_global(global: &[u8]) -> Vec<u8> {
    owned_test_file_with_global(&line_surface_of_revolution_entities(), global)
}

fn line_surface_of_revolution_entities() -> Vec<OwnedTestEntity> {
    vec![
        OwnedTestEntity::new(110, 0, "AXIS", "00010000", "110,0,0,0,0,0,1;"),
        OwnedTestEntity::new(
            110,
            0,
            "PROFILE",
            "00010000",
            "110,-108.9812949,6.814348186,-2.592356749,-108.9812949,11.76210922,-6.969522429;",
        ),
        OwnedTestEntity::new(
            120,
            0,
            "REVOLVE",
            "00000000",
            "120,1,3,0,1.5707963267948966;",
        ),
    ]
}

pub(crate) fn hyperbola_surface_of_revolution_file() -> Vec<u8> {
    owned_test_file(&hyperbola_surface_of_revolution_entities())
}

pub(crate) fn hyperbola_surface_of_revolution_file_with_global(global: &[u8]) -> Vec<u8> {
    owned_test_file_with_global_and_line_fonts(
        &hyperbola_surface_of_revolution_entities(),
        global,
        &[(1, 1), (3, 1), (5, 1)],
    )
}

fn hyperbola_surface_of_revolution_entities() -> Vec<OwnedTestEntity> {
    vec![
        OwnedTestEntity::new(110, 0, "AXIS", "00010000", "110,0,0,0,0,0,1;"),
        OwnedTestEntity::new(
            104,
            2,
            "HYPERBOL",
            "00010000",
            "104,0.25,0,-0.1111111111111111,0,0,-1,0,2,0,3.086161269630487,3.525603580931404;",
        ),
        OwnedTestEntity::new(
            120,
            0,
            "REVOLVE",
            "00000000",
            "120,1,3,0,1.5707963267948966;",
        ),
    ]
}

pub(crate) fn trimmed_surface_of_revolution_file() -> Vec<u8> {
    let angle = 0.3_f64;
    let pcurve = format!(
        "126,1,1,1,0,1,0,0,0,1,1,1,1,0.5,{angle},0,0.5,{},0,0,1,0,0,1;",
        angle + std::f64::consts::TAU
    );
    owned_test_file(&[
        OwnedTestEntity::new(110, 0, "AXIS", "00010000", "110,0,0,0,0,0,1;"),
        OwnedTestEntity::new(110, 0, "PROFILE", "00010000", "110,1,0,0,1,0,2;"),
        OwnedTestEntity::new(
            120,
            0,
            "REVOLVE",
            "00000000",
            format!("120,1,3,0,{};", std::f64::consts::TAU),
        ),
        OwnedTestEntity::new(
            100,
            0,
            "MODEL",
            "00010000",
            format!(
                "100,1,0,0,{},{},{},{};",
                angle.cos(),
                angle.sin(),
                angle.cos(),
                angle.sin()
            ),
        ),
        OwnedTestEntity::new(126, 1, "PCURVE", "00010500", pcurve),
        OwnedTestEntity::new(142, 0, "ON_SURF", "00010000", "142,0,5,9,7,3;"),
        OwnedTestEntity::new(144, 0, "TRIMMED", "00000000", "144,5,1,0,11;"),
    ])
}

pub(crate) fn placed_surface_of_revolution_file() -> Vec<u8> {
    owned_test_file_with_fields(
        &[
            OwnedTestEntity::new(110, 0, "AXIS", "00010000", "110,0,0,0,0,0,2;"),
            OwnedTestEntity::new(110, 0, "PROFILE", "00010000", "110,1,0,0,1,0,2;"),
            OwnedTestEntity::new(124, 0, "PLACE", "00010000", "124,1,0,0,10,0,1,0,0,0,0,1,0;"),
            OwnedTestEntity::new(
                120,
                0,
                "REVOLVE",
                "00000000",
                "120,1,3,0,1.5707963267948966;",
            ),
        ],
        FIXTURE_GLOBAL,
        DirectoryFields {
            transforms: &[(7, 5)],
            ..DirectoryFields::default()
        },
    )
}

pub(crate) fn placed_hyperbola_surface_of_revolution_file() -> Vec<u8> {
    placed_exact_revolution_file(
        104,
        b"104,0.25,0,-0.1111111111111111,0,0,-1,0,2,0,3.086161269630487,3.525603580931404;",
        b"124,1,0,0,10,0,1,0,20,0,0,1,30;",
        b"120,1,3,0,1.5707963267948966;",
    )
}

pub(crate) fn placed_overflow_surface_of_revolution_file() -> Vec<u8> {
    placed_exact_revolution_file(
        126,
        b"126,2,2,1,0,0,0,0,0,0,1,1,1,1,0.5,1,0,0,0,1,1,0,9D307,0,0,0,1,0,0,1;",
        b"124,1,0,0,9D307,0,1,0,0,0,0,1,0;",
        b"120,1,3,1.5707963267948966,3.141592653589793;",
    )
}

fn placed_exact_revolution_file(
    generatrix_type: i64,
    generatrix: &[u8],
    transform: &[u8],
    revolution: &[u8],
) -> Vec<u8> {
    owned_test_file_with_fields(
        &[
            OwnedTestEntity::new(110, 0, "AXIS", "00010000", "110,0,0,0,0,0,1;"),
            OwnedTestEntity::new(generatrix_type, 0, "GENERATX", "00010000", generatrix),
            OwnedTestEntity::new(124, 0, "PLACE", "00010000", transform),
            OwnedTestEntity::new(120, 0, "REVOLVE", "00000000", revolution),
        ],
        FIXTURE_GLOBAL,
        DirectoryFields {
            transforms: &[(7, 5)],
            ..DirectoryFields::default()
        },
    )
}

pub(crate) fn plane_file() -> Vec<u8> {
    owned_test_file_with_global(
        &[OwnedTestEntity::new(
            108,
            0,
            "PLANE",
            "00000000",
            "108,0,0,1,2,0,0,0,2,0;",
        )],
        FIXTURE_GLOBAL,
    )
}

pub(crate) fn bounded_plane_entity_file(
    global: &[u8],
    boundary_type: i64,
    boundary_parameters: &str,
) -> Vec<u8> {
    owned_test_file_with_global_and_line_fonts(
        &[
            OwnedTestEntity::new(108, 1, "PLANE", "00010000", "108,0,0,1,0,3,0,0,0,0;"),
            OwnedTestEntity::new(
                boundary_type,
                0,
                "BOUNDARY",
                "00010000",
                boundary_parameters,
            ),
        ],
        global,
        &[(1, 1), (3, 1)],
    )
}

pub(crate) fn offset_plane_file(indicator_z: f64, distance: f64) -> Vec<u8> {
    offset_plane_file_with_indicator("0", "0", &indicator_z.to_string(), distance)
}

pub(crate) fn offset_nurbs_surface_file(indicator: &str) -> Vec<u8> {
    let surface_parameters = [
        "128", "1", "1", "1", "1", "0", "0", "1", "0", "0", "0", "0", "1", "1", "0", "0", "1", "1",
        "1", "1", "1", "1", "0", "0", "0", "1", "0", "0", "0", "1", "0", "1", "1", "1", "0", "1",
        "0", "1",
    ]
    .join(",");
    owned_test_file(&[
        OwnedTestEntity::new(
            128,
            0,
            "SADDLE",
            "00000000",
            format!("{surface_parameters};"),
        ),
        OwnedTestEntity::new(
            140,
            0,
            "OFFSET",
            "00000000",
            format!("140,{indicator},1,1;"),
        ),
    ])
}

pub(crate) fn offset_plane_file_with_indicator(
    indicator_x: &str,
    indicator_y: &str,
    indicator_z: &str,
    distance: f64,
) -> Vec<u8> {
    owned_test_file_with_global(
        &[
            OwnedTestEntity::new(108, 0, "PLANE", "00010000", "108,0,0,1,0,0,0,0,0,0;"),
            OwnedTestEntity::new(
                140,
                0,
                "OFFSET",
                "00000000",
                format!("140,{indicator_x},{indicator_y},{indicator_z},{distance},1;"),
            ),
        ],
        FIXTURE_GLOBAL,
    )
}

pub(crate) fn offset_cylinder_file(indicator_x: f64) -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(116, 0, "ORIGIN", "00010000", "116,0,0,0,0;"),
        OwnedTestEntity::new(123, 0, "AXIS", "00010000", "123,0,0,1;"),
        OwnedTestEntity::new(192, 0, "CYLINDER", "00010000", "192,1,3,10;"),
        OwnedTestEntity::new(
            140,
            0,
            "OFFSET",
            "00000000",
            format!("140,{indicator_x},0,0,2,5;"),
        ),
    ])
}

pub(crate) fn pointer_defined_surface_file(entity_type: i64, form: i64) -> Vec<u8> {
    let include_axis = !(entity_type == 196 && form == 0);
    let include_reference = form == 1;
    let mut entities = vec![OwnedTestEntity::new(
        116,
        0,
        "LOCATION",
        "00010000",
        "116,1,2,3,0;",
    )];
    if include_axis {
        entities.push(OwnedTestEntity::new(
            123,
            0,
            "AXIS",
            "00010000",
            "123,0,0,1;",
        ));
    }
    if include_reference {
        entities.push(OwnedTestEntity::new(
            123,
            0,
            "REFDIR",
            "00010000",
            "123,1,0,0;",
        ));
    }
    let parameters = match (entity_type, form) {
        (190, 0) => "190,1,3;",
        (190, 1) => "190,1,3,5;",
        (192, 0) => "192,1,3,2;",
        (192, 1) => "192,1,3,2,5;",
        (194, 0) => "194,1,3,2,30;",
        (194, 1) => "194,1,3,2,30,5;",
        (196, 0) => "196,1,2;",
        (196, 1) => "196,1,2,3,5;",
        (198, 0) => "198,1,3,4,1;",
        (198, 1) => "198,1,3,4,1,5;",
        _ => panic!("unexpected branch"),
    };
    entities.push(OwnedTestEntity::new(
        entity_type,
        form,
        "SURFACE",
        "00000000",
        parameters,
    ));
    owned_test_file_with_global(&entities, FIXTURE_GLOBAL)
}

pub(crate) fn pointer_defined_surface_with_reference(
    entity_type: i64,
    reference_pointer: &str,
    reference_type: i64,
    reference_status: &'static str,
    reference_parameters: &str,
) -> Vec<u8> {
    let surface_parameters = match entity_type {
        190 => format!("190,1,3,{reference_pointer};"),
        192 => format!("192,1,3,2,{reference_pointer};"),
        194 => format!("194,1,3,2,30,{reference_pointer};"),
        196 => format!("196,1,2,3,{reference_pointer};"),
        198 => format!("198,1,3,4,1,{reference_pointer};"),
        _ => panic!("unexpected branch"),
    };
    owned_test_file(&[
        OwnedTestEntity::new(116, 0, "LOCATION", "00010000", "116,1,2,3,0;"),
        OwnedTestEntity::new(123, 0, "AXIS", "00010000", "123,0,0,1;"),
        OwnedTestEntity::new(
            reference_type,
            0,
            "REFDIR",
            reference_status,
            reference_parameters,
        ),
        OwnedTestEntity::new(entity_type, 1, "SURFACE", "00000000", surface_parameters),
    ])
}

pub(crate) fn trimmed_plane_file() -> Vec<u8> {
    let square = "106,1,5,0,0,0,1,0,1,1,0,1,0,0;";
    owned_test_file_with_global(
        &[
            OwnedTestEntity::new(108, 0, "PLANE", "00010000", "108,0,0,1,0,0,0,0,0,0;"),
            OwnedTestEntity::new(106, 63, "MODEL", "00010000", square),
            OwnedTestEntity::new(106, 63, "PCURVE", "00010500", square),
            OwnedTestEntity::new(142, 0, "ON_SURF", "00010000", "142,0,1,5,3,3;"),
            OwnedTestEntity::new(144, 0, "TRIMMED", "00000000", "144,1,1,0,7;"),
        ],
        FIXTURE_GLOBAL,
    )
}

pub(crate) fn trimmed_circle_pcurve_file() -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(108, 0, "PLANE", "00010000", "108,0,0,1,0,0,0,0,0,0;"),
        OwnedTestEntity::new(100, 0, "MODEL", "00010000", "100,0,0,0,0.5,0.5,0.5,0.5;"),
        OwnedTestEntity::new(100, 0, "PCURVE", "00010500", "100,0,0,0,0.5,0.5,0.5,0.5;"),
        OwnedTestEntity::new(142, 0, "ON_SURF", "00010000", "142,0,1,5,3,3;"),
        OwnedTestEntity::new(144, 0, "TRIMMED", "00000000", "144,1,1,0,7;"),
    ])
}

pub(crate) fn model_curve_only_trimmed_plane_file() -> Vec<u8> {
    let mut bytes = trimmed_plane_file();
    let parameter = b"142,0,1,5,3,3;";
    let start = bytes
        .windows(parameter.len())
        .position(|window| window == parameter)
        .unwrap();
    bytes[start..start + parameter.len()].copy_from_slice(b"142,0,1,0,3,2;");
    bytes
}

pub(crate) fn bounded_plane_file() -> Vec<u8> {
    bounded_plane_file_with_global(FIXTURE_GLOBAL)
}

fn bounded_plane_file_with_global(global: &[u8]) -> Vec<u8> {
    owned_test_file_with_global(
        &[
            OwnedTestEntity::new(108, 0, "PLANE", "00010000", "108,0,0,1,0,0,0,0,0,0;"),
            OwnedTestEntity::new(110, 0, "EDGE1", "00010000", "110,0,0,0,1,0,0;"),
            OwnedTestEntity::new(110, 0, "EDGE2", "00010000", "110,1,1,0,1,0,0;"),
            OwnedTestEntity::new(110, 0, "EDGE3", "00010000", "110,1,1,0,0,1,0;"),
            OwnedTestEntity::new(110, 0, "EDGE4", "00010000", "110,0,1,0,0,0,0;"),
            OwnedTestEntity::new(
                141,
                0,
                "BOUNDARY",
                "00010000",
                "141,0,1,1,4,3,1,0,5,2,0,7,1,0,9,1,0;",
            ),
            OwnedTestEntity::new(143, 0, "BOUNDED", "00000000", "143,0,1,1,11;"),
        ],
        global,
    )
}

pub(crate) fn bounded_plane_with_resolution_gap_file() -> Vec<u8> {
    bounded_plane_with_resolution_gap(bounded_plane_file())
}

fn bounded_plane_with_resolution_gap(mut bytes: Vec<u8>) -> Vec<u8> {
    let original = b"110,1,1,0,1,0,0;";
    let replacement = b"110,1,1,0,1,0.000999,0;";
    let start = bytes
        .windows(original.len())
        .position(|window| window == original)
        .expect("bounded-plane edge parameter record");
    let line_start = bytes[..start]
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |index| index + 1);
    assert_eq!(start, line_start);
    let payload_end = line_start + 64;
    assert!(replacement.len() <= payload_end - start);
    bytes[start..start + replacement.len()].copy_from_slice(replacement);
    bytes[start + replacement.len()..payload_end].fill(b' ');
    bytes
}

pub(crate) fn centimetre_bounded_plane_with_resolution_gap_file() -> Vec<u8> {
    bounded_plane_with_resolution_gap(bounded_plane_file_with_global(
        b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,3,2Hcm,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,0H,0H;",
    ))
}

pub(crate) fn bounded_plane_with_significance_gap_file() -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(108, 0, "PLANE", "00010000", "108,0,0,1,0,0,0,0,0,0;"),
        OwnedTestEntity::new(110, 0, "EDGE1", "00010000", "110,1000,1000,0,1001,1000,0;"),
        OwnedTestEntity::new(
            110,
            0,
            "EDGE2",
            "00010000",
            "110,1001,1000.005,0,1001,1001,0;",
        ),
        OwnedTestEntity::new(110, 0, "EDGE3", "00010000", "110,1001,1001,0,1000,1001,0;"),
        OwnedTestEntity::new(110, 0, "EDGE4", "00010000", "110,1000,1001,0,1000,1000,0;"),
        OwnedTestEntity::new(
            141,
            0,
            "BOUNDARY",
            "00010000",
            "141,0,1,1,4,3,1,0,5,1,0,7,1,0,9,1,0;",
        ),
        OwnedTestEntity::new(143, 0, "BOUNDED", "00000000", "143,0,1,1,11;"),
    ])
}
