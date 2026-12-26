// SPDX-License-Identifier: Apache-2.0

use super::{assert_valid, decode};
use crate::test_support::build_prt;
use cadmpeg_ir::geometry::analytic::CylinderSurface;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_test_support::EditableDecodeResult;

const FRAME: [f64; 12] = [
    1.0, 0.0, 0.0, 0.0, 0.8, 0.6, 0.0, -0.6, 0.8, 10.0, 20.0, 30.0,
];
const OUTLINE: [f64; 6] = [5.0, 16.6, 27.8, 15.0, 26.4, 36.2];

fn scalars(values: &[f64]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for value in values {
        bytes.push(0xed);
        bytes.extend(value.to_be_bytes());
    }
    bytes
}

const LIMITS: [f64; 4] = [0.0, 1.0, std::f64::consts::TAU, 4.0];

fn named_first_row(outline: [f64; 6], limits: [f64; 4]) -> Vec<u8> {
    let mut payload = b"srf_array\0\xf8\x01\
        \xe0\x01geom_id\0\x09\xe0\x01geom_type\0\x24\
        \xe0\x01feat_id\0\x04\xe0\x01orient\0\x01\
        \xe0\x01boundary_type\0\x00\xe0\x01next_geom_ptr\0\x00\
        \xe0\x02envlp\0\xf9\x02\x02"
        .to_vec();
    payload.extend(scalars(&limits));
    payload.extend(b"\xe0\x02outline\0\xf9\x02\x03");
    payload.extend(scalars(&outline));
    payload.extend(cylinder_prototype(5.0));
    payload
}

fn cylinder_prototype(radius: f64) -> Vec<u8> {
    let mut payload = Vec::new();
    payload.extend(b"\xe0\x00srf_prim_ptr(cylinder)\0\xe3\xe0\x02local_sys\0\xf9\x04\x03");
    payload.extend(scalars(&FRAME));
    payload.extend(b"\xe0\x02radius\0");
    payload.extend(scalars(&[radius]));
    payload.extend(b"\xf1\xf7\x0e\xe3");
    payload.extend(b"crv_array\0\xf3\xf8\0");
    payload
}

fn positional_envelope(outline: [f64; 6], limits: [f64; 4]) -> Vec<u8> {
    positional_envelope_of_radius(outline, limits, 5.0)
}

fn positional_envelope_of_radius(outline: [f64; 6], limits: [f64; 4], radius: f64) -> Vec<u8> {
    let mut payload = b"srf_array\0\xf8\x01".to_vec();
    payload.extend([9, 0x24, 4, 0x01, 0, 0]);
    payload.extend(scalars(&limits));
    payload.extend(scalars(&outline));
    payload.extend(cylinder_prototype(radius));
    payload
}

/// The box of the full turn of `FRAME` with `radius` between the axial limits 1
/// and `upper`.
fn full_turn_outline(upper: f64, radius: f64) -> [f64; 6] {
    [
        10.0 - radius,
        20.6 - 0.8 * radius,
        30.8 - 0.6 * radius,
        10.0 + radius,
        20.0 + 0.6 * upper + 0.8 * radius,
        30.0 + 0.8 * upper + 0.6 * radius,
    ]
}

fn positional_row(outline: [f64; 6], limits: [f64; 4]) -> Vec<u8> {
    let mut payload = b"srf_array\0\xf8\x01".to_vec();
    payload.extend([9, 0x24, 4, 0x01, 0, 0]);
    payload.extend(scalars(&limits));
    payload.extend(scalars(&outline));
    payload.push(0xe3);
    payload.extend(scalars(&FRAME));
    payload.extend(scalars(&[5.0]));
    payload.extend([0xe1, 0xe3]);
    payload.extend(b"crv_array\0\xf3\xf8\0");
    payload
}

fn cylinder(result: &EditableDecodeResult, id: &str) -> Option<CylinderSurface> {
    result
        .ir()
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id.as_str() == id)
        .and_then(|surface| match &surface.geometry {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) => Some(*cylinder),
            _ => None,
        })
}

fn assert_oblique(cylinder: CylinderSurface) {
    assert_eq!(cylinder.origin().get(), [10.0, 20.0, 30.0].into());
    let axis = cylinder.frame().axis().as_raw();
    for (actual, expected) in [axis.x, axis.y, axis.z].into_iter().zip([0.0, 0.6, 0.8]) {
        assert!((actual - expected).abs() < 1.0e-12);
    }
    assert_eq!(cylinder.radius().get(), 5.0);
}

#[test]
fn an_oblique_positional_row_transfers_in_both_namespaces() {
    for (section, id) in [
        ("ND:0:VisibGeom:0", "creo:visibgeom:surface#9"),
        ("ND:0:NovisGeom:0", "creo:novisgeom:surface#9"),
    ] {
        let result = decode(build_prt(
            "c",
            &[(section, positional_row(OUTLINE, LIMITS))],
        ));
        assert_valid(&result);
        assert_oblique(cylinder(&result, id).expect("stored cylinder"));
        assert!(!result.report().losses.iter().any(|loss| {
            loss.code == crate::loss::CreoLossCode::CylinderPointOutlineAssumed.kind()
        }));
    }
}

#[test]
fn a_named_first_row_transfers_its_cylinder() {
    let result = decode(build_prt(
        "c",
        &[("ND:0:VisibGeom:0", named_first_row(OUTLINE, LIMITS))],
    ));
    assert_valid(&result);
    let cylinder = cylinder(&result, "creo:visibgeom:surface#9").expect("stored cylinder");
    assert_oblique(cylinder);
    assert!(!result.report().losses.iter().any(|loss| {
        loss.code == crate::loss::CreoLossCode::CylinderPointOutlineAssumed.kind()
    }));
}

#[test]
fn a_positional_envelope_uses_its_named_prototype_in_both_namespaces() {
    for (section, id) in [
        ("ND:0:VisibGeom:0", "creo:visibgeom:surface#9"),
        ("ND:0:NovisGeom:0", "creo:novisgeom:surface#9"),
    ] {
        let result = decode(build_prt(
            "c",
            &[(section, positional_envelope(OUTLINE, LIMITS))],
        ));
        assert_valid(&result);
        assert_oblique(cylinder(&result, id).expect("prototype cylinder"));
        assert!(!result.report().losses.iter().any(|loss| {
            loss.code == crate::loss::CreoLossCode::CylinderPointOutlineAssumed.kind()
        }));
    }
}

#[test]
fn an_oblique_row_with_a_conflicting_outline_stays_unresolved() {
    let mut outline = OUTLINE;
    *outline.get_mut(2).expect("outline coordinate") = 20.0;
    let result = decode(build_prt(
        "c",
        &[("ND:0:VisibGeom:0", positional_row(outline, LIMITS))],
    ));
    assert_valid(&result);
    assert!(cylinder(&result, "creo:visibgeom:surface#9").is_none());
}

#[test]
fn only_a_one_point_half_turn_charges_the_outline_assumption() {
    let limits = [0.0, 1.0, std::f64::consts::PI, 4.0];
    for (section, id, payload) in [
        (
            "ND:0:VisibGeom:0",
            "creo:visibgeom:surface#9",
            positional_row([7.0; 6], limits),
        ),
        (
            "ND:0:NovisGeom:0",
            "creo:novisgeom:surface#9",
            positional_row([7.0; 6], limits),
        ),
        (
            "ND:0:VisibGeom:0",
            "creo:visibgeom:surface#9",
            named_first_row([7.0; 6], limits),
        ),
        (
            "ND:0:VisibGeom:0",
            "creo:visibgeom:surface#9",
            positional_envelope([7.0; 6], limits),
        ),
    ] {
        let result = decode(build_prt("c", &[(section, payload)]));
        assert_valid(&result);
        assert_oblique(cylinder(&result, id).expect("half-turn cylinder"));
        assert_eq!(
            result
                .report()
                .losses
                .iter()
                .filter(|loss| {
                    loss.code == crate::loss::CreoLossCode::CylinderPointOutlineAssumed.kind()
                })
                .count(),
            1
        );
    }
}

#[test]
fn a_close_byte_inside_a_scalar_does_not_end_the_record() {
    // Both numbers hold the byte `e3`, which also closes a record.
    let (upper, radius) = (4.221_679_687_5, 5.221_679_687_5);
    for value in [upper, radius] {
        assert!(f64::to_be_bytes(value).contains(&0xe3));
    }
    for (upper, radius) in [(upper, 5.0), (4.0, radius), (upper, radius)] {
        let limits = [0.0, 1.0, std::f64::consts::TAU, upper];
        for (section, id) in [
            ("ND:0:VisibGeom:0", "creo:visibgeom:surface#9"),
            ("ND:0:NovisGeom:0", "creo:novisgeom:surface#9"),
        ] {
            let payload =
                positional_envelope_of_radius(full_turn_outline(upper, radius), limits, radius);
            let result = decode(build_prt("c", &[(section, payload)]));
            assert_valid(&result);
            let cylinder = cylinder(&result, id).expect("prototype cylinder");
            assert_eq!(cylinder.radius().get(), radius);
        }
    }
}

#[test]
fn the_outline_assumption_counts_the_written_cylinders() {
    let limits = [0.0, 1.0, std::f64::consts::PI, 4.0];
    let single = positional_row([7.0; 6], limits);
    let row = single
        .strip_prefix(b"srf_array\0\xf8\x01")
        .and_then(|rest| rest.strip_suffix(b"crv_array\0\xf3\xf8\0"))
        .expect("one row");
    let repeated = [
        b"srf_array\0\xf8\x02".as_slice(),
        row,
        row,
        b"crv_array\0\xf3\xf8\0",
    ]
    .concat();
    for sections in [
        vec![("ND:0:VisibGeom:0", repeated.clone())],
        vec![("ND:0:NovisGeom:0", repeated)],
        vec![
            ("ND:0:VisibGeom:0", single.clone()),
            ("ND:0:NovisGeom:0", single),
        ],
    ] {
        let result = decode(build_prt("c", &sections));
        let written = result
            .ir()
            .geometry
            .surfaces
            .iter()
            .filter(|surface| {
                matches!(
                    surface.geometry,
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(_))
                )
            })
            .count();
        let charged = result
            .report()
            .losses
            .iter()
            .filter(|loss| {
                loss.code == crate::loss::CreoLossCode::CylinderPointOutlineAssumed.kind()
            })
            .count();
        assert_eq!(charged, written);
    }
}
