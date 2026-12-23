// SPDX-License-Identifier: Apache-2.0
//! Curve and surface byte fixtures for crate tests.

use crate::test_support::test_owned::{
    owned_test_file, owned_test_file_with_fields, owned_test_file_with_global, DirectoryFields,
    OwnedTestEntity, FIXTURE_GLOBAL,
};

pub(crate) fn point_file() -> Vec<u8> {
    point_file_with_global(FIXTURE_GLOBAL)
}

pub(crate) fn point_file_with_global(global: &[u8]) -> Vec<u8> {
    owned_test_file_with_global(
        &[OwnedTestEntity::new(
            116,
            0,
            "POINT",
            "00000000",
            "116,1.0,2.0,3.0;",
        )],
        global,
    )
}

pub(crate) fn direction_file() -> Vec<u8> {
    owned_test_file_with_global(
        &[OwnedTestEntity::new(
            123,
            0,
            "VECTOR",
            "00030000",
            "123,2,-3,4;",
        )],
        FIXTURE_GLOBAL,
    )
}

pub(crate) fn line_file(form: i64) -> Vec<u8> {
    let status = if form == 0 { "00000000" } else { "00000600" };
    owned_test_file_with_fields(
        &[OwnedTestEntity::new(
            110,
            form,
            "LINE",
            status,
            "110,1,2,3,4,6,3;",
        )],
        FIXTURE_GLOBAL,
        DirectoryFields {
            levels: &[(1, 4)],
            ..DirectoryFields::default()
        },
    )
}

pub(crate) fn circular_arc_file() -> Vec<u8> {
    owned_test_file_with_global(
        &[OwnedTestEntity::new(
            100,
            0,
            "ARC",
            "00000000",
            "100,0,0,0,1,0,0,1;",
        )],
        FIXTURE_GLOBAL,
    )
}

pub(crate) fn transformed_circular_arc_file(matrix: &[u8], arc: &[u8]) -> Vec<u8> {
    transformed_circular_arc_file_with_form(0, matrix, arc)
}

pub(crate) fn transformed_circular_arc_file_with_form(
    form: i64,
    matrix: &[u8],
    arc: &[u8],
) -> Vec<u8> {
    transformed_circular_arc_file_with_global(form, matrix, arc, FIXTURE_GLOBAL)
}

/// A transformed circular arc with the supplied Global record.
pub(crate) fn transformed_circular_arc_file_with_global(
    form: i64,
    matrix: &[u8],
    arc: &[u8],
    global: &[u8],
) -> Vec<u8> {
    owned_test_file_with_fields(
        &[
            OwnedTestEntity::new(124, form, "FRAME", "00000000", matrix),
            OwnedTestEntity::new(100, 0, "ARC", "00000000", arc),
        ],
        global,
        DirectoryFields {
            transforms: &[(3, 1)],
            ..DirectoryFields::default()
        },
    )
}

pub(crate) fn uniform_offset_circle_file() -> Vec<u8> {
    uniform_offset_circle_file_with_parameters(b"130,1,1,0,,,0.5,,,,0,0,1,0,1.5707963267948966;")
}

pub(crate) fn uniform_offset_circle_file_with_parameters(offset: &[u8]) -> Vec<u8> {
    offset_file_with_source("100", b"100,0,0,0,2,0,0,2;", offset)
}

/// A Type 130 offset curve at D3 whose source is the entity of type
/// `source_type` with the Parameter Data `source` at D1.
pub(crate) fn offset_file_with_source(source_type: &str, source: &[u8], offset: &[u8]) -> Vec<u8> {
    owned_test_file_with_global(
        &[
            OwnedTestEntity::new(
                source_type.parse().expect("entity type number"),
                0,
                "ARC",
                "00010000",
                source,
            ),
            OwnedTestEntity::new(130, 0, "OFFSET", "00000000", offset),
        ],
        FIXTURE_GLOBAL,
    )
}

pub(crate) fn placed_uniform_offset_circle_file(form: i64, matrix: &[u8]) -> Vec<u8> {
    placed_uniform_offset_file(
        100,
        b"100,0,0,0,2,0,0,2;",
        b"130,1,1,0,,,0.5,,,,0,0,1,0,1.5707963267948966;",
        form,
        matrix,
    )
}

pub(crate) fn placed_uniform_offset_line_file(form: i64, matrix: &[u8]) -> Vec<u8> {
    placed_uniform_offset_file(
        110,
        b"110,0,0,0,2,0,0;",
        b"130,1,1,0,,,0.5,,,,0,0,1,0,1;",
        form,
        matrix,
    )
}

fn placed_uniform_offset_file(
    source_type: i64,
    source_parameters: &[u8],
    offset_parameters: &[u8],
    form: i64,
    matrix: &[u8],
) -> Vec<u8> {
    owned_test_file_with_fields(
        &[
            OwnedTestEntity::new(source_type, 0, "SOURCE", "00010000", source_parameters),
            OwnedTestEntity::new(130, 0, "OFFSET", "00000000", offset_parameters),
            OwnedTestEntity::new(124, form, "FRAME", "00000000", matrix),
        ],
        FIXTURE_GLOBAL,
        DirectoryFields {
            transforms: &[(3, 5)],
            ..DirectoryFields::default()
        },
    )
}

pub(crate) fn offset_quarter_circle_with_absolute_native_parameters() -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(100, 0, "ARC", "00010000", "100,0,0,0,0,2,-2,0;"),
        OwnedTestEntity::new(
            130,
            0,
            "OFFSET",
            "00000000",
            format!(
                "130,1,1,0,,,0.5,,,,0,0,1,{},{};",
                std::f64::consts::FRAC_PI_2,
                std::f64::consts::PI
            ),
        ),
    ])
}

pub(crate) fn linear_offset_line_file(basis: i64) -> Vec<u8> {
    let control_end = if basis == 1 { 10 } else { 1 };
    owned_test_file_with_global(
        &[
            OwnedTestEntity::new(110, 0, "LINE", "00010000", "110,0,0,0,10,0,0;"),
            OwnedTestEntity::new(
                130,
                0,
                "OFFSET",
                "00000000",
                format!("130,1,2,0,0,{basis},1,0,3,{control_end},0,0,1,0,1;"),
            ),
        ],
        FIXTURE_GLOBAL,
    )
}

pub(crate) fn wide_control_linear_offset_line_file() -> Vec<u8> {
    wide_linear_offset_line_file("130,1,2,0,0,2,1,-9D306,3,9D306,0,0,1,0,1;")
}

pub(crate) fn wide_distance_linear_offset_line_file() -> Vec<u8> {
    wide_linear_offset_line_file("130,1,2,0,0,2,-9D307,0,9D307,1,0,0,1,0,1;")
}

fn wide_linear_offset_line_file(parameters: &'static str) -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(110, 0, "LINE", "00010000", "110,0,0,0,10,0,0;"),
        OwnedTestEntity::new(130, 0, "OFFSET", "00000000", parameters),
    ])
}

pub(crate) fn function_offset_line_file() -> Vec<u8> {
    owned_test_file_with_global(
        &[
            OwnedTestEntity::new(110, 0, "LINE", "00010000", "110,0,0,0,10,0,0;"),
            OwnedTestEntity::new(
                126,
                0,
                "LAW",
                "00010000",
                "126,1,1,1,0,1,0,0,0,1,1,1,1,0,1,0,1,3,0,0,1,0,0,1;",
            ),
            OwnedTestEntity::new(
                130,
                0,
                "OFFSET",
                "00000000",
                "130,1,3,3,2,2,0,0,0,0,0,0,1,0,1;",
            ),
        ],
        FIXTURE_GLOBAL,
    )
}

pub(crate) fn composite_curve_file() -> Vec<u8> {
    owned_test_file_with_global(
        &[
            OwnedTestEntity::new(110, 0, "CHILD1", "00010000", "110,0,0,0,1,0,0;"),
            OwnedTestEntity::new(110, 0, "CHILD2", "00010000", "110,1,0,0,1,1,0;"),
            OwnedTestEntity::new(102, 0, "COMPOSIT", "00000000", "102,2,1,3;"),
        ],
        FIXTURE_GLOBAL,
    )
}

pub(crate) fn composite_curve_with_join_gap(gap: f64) -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(110, 0, "CHILD1", "00010000", "110,0,0,0,1,0,0;"),
        OwnedTestEntity::new(
            110,
            0,
            "CHILD2",
            "00010000",
            format!("110,{},0,0,2,0,0;", 1.0 + gap),
        ),
        OwnedTestEntity::new(102, 0, "COMPOSIT", "00000000", "102,2,1,3;"),
    ])
}

pub(crate) fn mixed_analytic_composite_curve_file() -> Vec<u8> {
    owned_test_file_with_global(
        &[
            OwnedTestEntity::new(100, 0, "ARC", "00010000", "100,0,0,0,1,0,0,1;"),
            OwnedTestEntity::new(110, 0, "LINE", "00010000", "110,0,1,0,0,2,0;"),
            OwnedTestEntity::new(102, 0, "COMPOSIT", "00000000", "102,2,1,3;"),
        ],
        FIXTURE_GLOBAL,
    )
}

pub(crate) fn heterogeneous_composite_curve_file() -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(
            104,
            0,
            "ELLIPSE",
            "00010000",
            "104,0.25,0,1,0,0,-1,0,2,0,0,1;",
        ),
        OwnedTestEntity::new(110, 0, "LINE", "00010000", "110,0,1,0,0,2,0;"),
        OwnedTestEntity::new(102, 0, "COMPOSIT", "00000000", "102,2,1,3;"),
    ])
}

pub(crate) fn mixed_degree_composite_pcurve_file() -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(108, 0, "PLANE", "00010000", "108,0,0,1,0,0,0,0,0,0;"),
        OwnedTestEntity::new(
            126,
            0,
            "CUBIC",
            "00010000",
            "126,3,3,1,0,1,0,0,0,0,0,1,1,1,1,1,1,1,1,0,0,0,0,1,0,1,1,0,1,0,0,0,1,0,0,1;",
        ),
        OwnedTestEntity::new(110, 0, "LINE", "00010000", "110,1,0,0,0,0,0;"),
        OwnedTestEntity::new(102, 0, "BCURVE", "00010500", "102,2,3,5;"),
        OwnedTestEntity::new(142, 0, "BOUNDARY", "00010000", "142,0,1,7,7,1;"),
        OwnedTestEntity::new(144, 0, "TRIMMED", "00000000", "144,1,1,0,9;"),
    ])
}

pub(crate) fn parametric_spline_composite_curve_file() -> Vec<u8> {
    let values = [
        "112", "3", "1", "3", "1", "0", "1", // Header and breakpoints.
        "0", "1", "0", "0", "0", "0", "0", "0", "0", "0", "0", "0", // Polynomial.
        "1.5", "1", "0", "0", "0", "0", "0", "0", "0", "0", "0",
        "0", // Inconsistent terminal block.
    ];
    owned_test_file(&[
        OwnedTestEntity::new(
            112,
            0,
            "SPLINE",
            "00010000",
            format!("{};", values.join(",")),
        ),
        OwnedTestEntity::new(102, 0, "COMPOSIT", "00000000", "102,1,1;"),
    ])
}

pub(crate) fn copious_data_file(form: i64, parameters: &[u8], status: &'static str) -> Vec<u8> {
    owned_test_file_with_global(
        &[OwnedTestEntity::new(
            106, form, "COPIOUS", status, parameters,
        )],
        FIXTURE_GLOBAL,
    )
}

pub(crate) fn conic_arc_file(form: i64, parameters: &[u8]) -> Vec<u8> {
    owned_test_file_with_global(
        &[OwnedTestEntity::new(
            104, form, "CONIC", "00000000", parameters,
        )],
        FIXTURE_GLOBAL,
    )
}

pub(crate) fn nurbs_curve_file() -> Vec<u8> {
    polynomial_nurbs_curve_file(b"126,1,1,1,0,1,0,0,0,1,1,1,1,0,0,0,2,0,0,0,1,0,0,1;")
}

pub(crate) fn polynomial_nurbs_curve_file(parameters: &[u8]) -> Vec<u8> {
    owned_test_file_with_global(
        &[OwnedTestEntity::new(
            126, 1, "NURBS", "00000000", parameters,
        )],
        FIXTURE_GLOBAL,
    )
}

pub(crate) fn parametric_spline_curve_file() -> Vec<u8> {
    let values = [
        "112", "3", "1", "3", "2", "0", "1", "2", // Header and breakpoints.
        "0", "1", "0", "0", "0", "0", "0", "0", "0", "0", "0", "0", // Segment 1.
        "1", "1", "0", "0", "0", "0", "0", "0", "0", "0", "0", "0", // Segment 2.
        "2", "1", "0", "0", "0", "0", "0", "0", "0", "0", "0", "0", // Terminal block.
    ];
    let parameters = format!("{};", values.join(","));
    parametric_spline_curve_file_with_parameters(parameters.as_bytes())
}

pub(crate) fn parametric_spline_curve_file_with_parameters(parameters: &[u8]) -> Vec<u8> {
    parametric_spline_curve_file_with_parameters_and_resolution(parameters, "0.001")
}

pub(crate) fn parametric_spline_curve_file_with_parameters_and_resolution(
    parameters: &[u8],
    resolution: &str,
) -> Vec<u8> {
    let global = format!(
        "1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,15H20260714.000000,{resolution},1000.0,6Hauthor,3Horg,11,0,0H,0H;"
    );
    owned_test_file_with_global(
        &[OwnedTestEntity::new(
            112, 0, "SPLINE", "00000000", parameters,
        )],
        global.as_bytes(),
    )
}

pub(crate) fn nonlinear_parametric_spline_curve_file() -> Vec<u8> {
    let values = [
        "112", "3", "1", "3", "1", "2", "5", // Header and breakpoints.
        "1", "2", "3", "4", // x(w)
        "-1", "0.5", "-2", "1", // y(w)
        "2", "-1", "0.25", "-0.5", // z(w)
        "142", "128", "39", "4", // x terminal jet at w=3
        "9.5", "15.5", "7", "1", // y terminal jet at w=3
        "-12.25", "-13", "-4.25", "-0.5", // z terminal jet at w=3
    ];
    let parameters = format!("{};", values.join(","));
    parametric_spline_curve_file_with_parameters(parameters.as_bytes())
}

/// One Type 114 whose Parameter Data is `values`.
fn spline_surface_file(values: &[String]) -> Vec<u8> {
    let parameters = format!("{};", values.join(","));
    owned_test_file_with_global(
        &[OwnedTestEntity::new(
            114, 0, "SPLSURF", "00000000", parameters,
        )],
        FIXTURE_GLOBAL,
    )
}

pub(crate) fn parametric_spline_surface_file() -> Vec<u8> {
    let mut values = vec![
        "114".to_owned(),
        "3".to_owned(),
        "1".to_owned(),
        "1".to_owned(),
        "1".to_owned(),
        "0".to_owned(),
        "1".to_owned(),
        "0".to_owned(),
        "1".to_owned(),
    ];
    let mut patch = vec!["0".to_owned(); 48];
    patch[1] = "1".into();
    patch[16 + 4] = "1".into();
    values.extend(patch);
    values.extend((0..48 * 3).map(|_| "0".to_owned()));
    spline_surface_file(&values)
}

pub(crate) fn nonlinear_parametric_spline_surface_file() -> Vec<u8> {
    let mut values = vec![
        "114".to_owned(),
        "3".to_owned(),
        "1".to_owned(),
        "1".to_owned(),
        "1".to_owned(),
        "1".to_owned(),
        "3".to_owned(),
        "-2".to_owned(),
        "1".to_owned(),
    ];
    values.extend((1..=16).map(|value| value.to_string()));
    values.extend((17..=32).map(|value| value.to_string()));
    values.extend((1..=16).map(|value| (-value).to_string()));
    values.extend((0..48 * 3).map(|_| "0".to_owned()));
    spline_surface_file(&values)
}

pub(crate) fn rational_nurbs_curve_file() -> Vec<u8> {
    owned_test_file_with_global(
        &[OwnedTestEntity::new(
            126,
            0,
            "RNURBS",
            "00000000",
            "126,2,2,1,0,0,0,0,0,0,1,1,1,1,0.5,1,0,0,0,1,1,0,2,0,0,0,1,0,0,1;",
        )],
        FIXTURE_GLOBAL,
    )
}

pub(crate) fn equal_weight_rational_nurbs_curve_file() -> Vec<u8> {
    let mut bytes = rational_nurbs_curve_file();
    let unequal = b",1,0.5,1,";
    let start = bytes
        .windows(unequal.len())
        .position(|window| window == unequal)
        .unwrap();
    bytes[start..start + unequal.len()].copy_from_slice(b",1,1.0,1,");
    bytes
}

/// Type 126 parameters of a clamped polynomial curve in `z = 0` with `spans`
/// unit knot spans, `degree`, and the controls `control(index)`.
pub(crate) fn planar_nurbs_parameters(
    degree: u32,
    spans: u32,
    closed: bool,
    control: impl Fn(u32) -> [f64; 2],
) -> String {
    use std::fmt::Write;

    let count = spans + degree;
    let mut parameters = format!("126,{},{degree},1,{},1,0", count - 1, u8::from(closed));
    for _ in 0..=degree {
        parameters.push_str(",0");
    }
    for knot in 1..spans {
        write!(parameters, ",{knot}").unwrap();
    }
    for _ in 0..=degree {
        write!(parameters, ",{spans}").unwrap();
    }
    for _ in 0..count {
        parameters.push_str(",1");
    }
    for index in 0..count {
        let [x, y] = control(index);
        write!(parameters, ",{x:.6},{y:.6},0").unwrap();
    }
    write!(parameters, ",0,{spans},0,0,1;").unwrap();
    parameters
}

/// The `index`th of `count` points of the circle of radius 1000 about the
/// origin, the last repeating the first.
pub(crate) fn closed_ring_point(index: u32, count: u32) -> [f64; 2] {
    let angle = std::f64::consts::TAU * f64::from(index % (count - 1)) / f64::from(count - 1);
    [1000.0 * angle.cos(), 1000.0 * angle.sin()]
}

/// Type 106 Form 63 parameters of the closed ring of `count` points.
pub(crate) fn closed_ring_copious_parameters(count: u32) -> String {
    use std::fmt::Write;

    let mut parameters = format!("106,1,{count},0");
    for index in 0..count {
        let [x, y] = closed_ring_point(index, count);
        write!(parameters, ",{x:.6},{y:.6}").unwrap();
    }
    parameters.push(';');
    parameters
}

/// Type 126 parameters of the closed degree-1 ring through `count` points.
pub(crate) fn closed_ring_linear_nurbs_parameters(count: u32) -> String {
    planar_nurbs_parameters(1, count - 1, true, |index| closed_ring_point(index, count))
}
