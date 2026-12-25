// SPDX-License-Identifier: Apache-2.0
use crate::test_support::decode_section;
use crate::test_support::visible_surface;
use cadmpeg_test_support::wire;

use crate::test_support::assert_unknown_visible_surface;
use crate::test_support::build_prt;
use crate::test_support::push_generated_scalar;
use crate::test_support::push_named_analytic_prototype;
use crate::test_support::visibgeom_payload;
use crate::test_support::world;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::CreoCodec;

/// The number of surfaces the decode placed from a first-instance named prototype.
fn first_instance_transfers(result: &cadmpeg_ir::codec::DecodeResult) -> usize {
    wire::coverage_count(
        result.report(),
        crate::coverage::TRANSFERRED_FIRST_INSTANCE_PROTOTYPE_SURFACE_COUNT.as_str(),
    )
}

#[test]
fn decode_withholds_positional_line_extrusion_for_duplicate_surface_id() {
    let mut extrusion = visibgeom_payload(1, 0);
    extrusion.extend_from_slice(&[7, 0x2c, 4, 0x01, 0, 0]);
    for value in [0.0, 0.0, 1.0] {
        push_generated_scalar(&mut extrusion, value);
    }
    extrusion.extend_from_slice(&[0x00, 0x0c, 0x9a]);
    for value in [0.0, 0.0, 0.0, 2.0, 0.0, 0.0] {
        push_generated_scalar(&mut extrusion, value);
    }
    extrusion.push(0xe3);

    let mut plane = visibgeom_payload(1, 0);
    plane.extend_from_slice(&[7, 0x26, 5, 0x01, 0, 0, 0xe4, 0xe3]);
    let result = crate::test_support::decode_prt(&build_prt(
        "c",
        &[("ND:0:VisibGeom:0", extrusion), ("ND:1:VisibGeom:0", plane)],
    ));

    assert!(result
        .ir()
        .geometry
        .surfaces
        .iter()
        .all(|surface| surface.id.as_str() != "creo:visibgeom:surface#7"));
    assert!(result
        .ir()
        .geometry
        .curves
        .iter()
        .all(|curve| curve.id.as_str() != "creo:visibgeom:surface_directrix#7"));
    assert!(result
        .ir()
        .geometry
        .procedural_surfaces
        .iter()
        .all(|surface| surface.id.as_str() != "creo:visibgeom:surface_extrusion#7"));
    let rows = result
        .ir()
        .native
        .namespace_any("creo")
        .and_then(|namespace| namespace.arenas().get("surface_rows"))
        .expect("surface rows");
    assert_eq!(
        rows.iter()
            .filter(|row| row.id() == "creo:visibgeom:surface_row#7")
            .count(),
        1,
        "the first row of a repeated surface id is stated once"
    );
    assert_eq!(
        result
            .report()
            .losses
            .iter()
            .filter(
                |loss| loss.code == crate::loss::CreoLossCode::SurfaceRowRepeated.kind()
                    && loss.message.contains("creo:visibgeom:surface_row#7")
            )
            .count(),
        1
    );
}

#[test]
fn decode_withholds_complete_cylinder_prototype_without_positive_radius() {
    for fields in [Vec::new(), vec![("radius", -1.0)]] {
        let mut payload = b"srf_array\0\xf8\x01".to_vec();
        payload.extend_from_slice(&[7, 0x24, 4, 0x01, 0, 0]);
        push_named_analytic_prototype(&mut payload, "cylinder", &fields);
        payload.extend_from_slice(b"crv_array\0\xf3\xf8\0");

        let result = decode_section("ND:0:VisibGeom:0", payload);
        assert_unknown_visible_surface(&result.ir().geometry.surfaces, 7);
    }
}

#[test]
fn decode_does_not_cross_counted_surface_array_frames_for_prototypes() {
    let mut payload = b"srf_array\0\xf8\x01".to_vec();
    push_named_analytic_prototype(&mut payload, "plane", &[]);
    payload.push(0xe3);
    payload.extend_from_slice(b"srf_array\0\xf8\x01");
    payload.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0]);
    payload.extend_from_slice(b"crv_array\0\xf3\xf8\0");

    let result = decode_section("ND:0:VisibGeom:0", payload);

    assert_unknown_visible_surface(&result.ir().geometry.surfaces, 7);
    assert_eq!(first_instance_transfers(&result), 0);
}

#[test]
fn decode_withholds_competing_named_prototypes_for_one_surface_row() {
    let mut payload = b"srf_array\0\xf8\x01".to_vec();
    payload.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0]);
    push_named_analytic_prototype(&mut payload, "plane", &[]);
    push_named_analytic_prototype(&mut payload, "plane", &[]);
    payload.extend_from_slice(b"crv_array\0\xf3\xf8\0");

    let result = decode_section("ND:0:VisibGeom:0", payload);

    assert_unknown_visible_surface(&result.ir().geometry.surfaces, 7);
}

#[test]
fn decode_places_x_axis_cylinder_from_outline_bound_cap_pair() {
    fn plane_row(payload: &mut Vec<u8>, id: u8, next: u8, x: f64) {
        payload.extend_from_slice(&[id, 0x22, 4, 0x01, 0, next]);
        for value in [0.0, 1.0, 0.0, 1.0, x, -1.0, -1.0, x, 1.0, 2.0] {
            push_generated_scalar(payload, value);
        }
        payload.push(0xe3);
    }
    fn circle_row(
        payload: &mut Vec<u8>,
        curve: u8,
        plane: u8,
        ordinate: f64,
        preserve_parameters: bool,
    ) {
        payload.extend_from_slice(&[curve, 0x09, 4, 0x01, 0xf6, 0xfc, 0x05]);
        for [a, b, parameter] in [
            [4.0, 5.0, 2.0],
            [3.0, 6.0, 2.0 + std::f64::consts::FRAC_PI_2],
            [2.0, 5.0, 2.0 + std::f64::consts::PI],
            [3.0, 4.0, 2.0 + 3.0 * std::f64::consts::FRAC_PI_2],
        ] {
            world(payload, a);
            world(payload, b);
            world(payload, if preserve_parameters { parameter } else { 2.0 });
            world(payload, ordinate);
        }
        payload.push(0xff);
        payload.extend_from_slice(&[10, plane, curve, curve, 0, 0, 0xe3]);
        payload.extend_from_slice(&[0xe1, 0xf5, 0x05, 0xf6, 0xe3]);
    }

    let mut payload = b"srf_array\0\xf8\x03".to_vec();
    payload.extend_from_slice(&[10, 0x24, 4, 0x01, 0, 11]);
    plane_row(&mut payload, 11, 12, 2.0);
    plane_row(&mut payload, 12, 0, -2.0);
    payload.extend_from_slice(b"crv_array\0\xf3\xf8\x02topol_ref_data\0");
    let mut one_cap_payload = payload.clone();
    circle_row(&mut one_cap_payload, 20, 11, -5.0, true);
    let one_cap = CreoCodec
        .decode(
            &mut Cursor::new(build_prt("c", &[("VisibGeom", one_cap_payload)])),
            &DecodeOptions::default(),
        )
        .expect("one-cap decode");
    let one_cap_cylinder = visible_surface(&one_cap.ir().geometry.surfaces, 10);
    assert!(match one_cap_cylinder.geometry {
        cadmpeg_ir::geometry::SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            cylinder_surface,
        )) if {
            matches!(
                (
                    cylinder_surface.origin().get(),
                    cylinder_surface.frame().axis().as_raw(),
                    cylinder_surface.frame().reference().as_raw(),
                    &cylinder_surface.radius().get(),
                ),
                (
                    cadmpeg_ir::math::Point3 {
                        x: 2.0,
                        y: 5.0,
                        z: 3.0,
                    },
                    _,
                    _,
                    _,
                )
            ) && cylinder_surface.radius().get() == 1.0
        } =>
        {
            matches!(
                (
                    cylinder_surface.origin().get(),
                    cylinder_surface.frame().axis().as_raw(),
                    cylinder_surface.frame().reference().as_raw(),
                    &cylinder_surface.radius().get(),
                ),
                (
                    cadmpeg_ir::math::Point3 {
                        x: 2.0,
                        y: 5.0,
                        z: 3.0,
                    },
                    _,
                    _,
                    _,
                )
            )
        }
        _ => false,
    });
    let one_cap_circle = one_cap
        .ir()
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id.as_str() == "creo:visibgeom:curve#20")
        .expect("placed one-cap circle");
    assert!(match one_cap_circle.geometry {
        cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve))
            if {
                matches!(
                    (
                        circle_curve.center().get(),
                        circle_curve.frame().axis().as_raw(),
                        circle_curve.frame().reference().as_raw(),
                        &circle_curve.radius().get(),
                    ),
                    (
                        cadmpeg_ir::math::Point3 {
                            x: 2.0,
                            y: 5.0,
                            z: 3.0,
                        },
                        cadmpeg_ir::math::Vector3 {
                            x: -1.0,
                            y: 0.0,
                            z: 0.0,
                        },
                        _,
                        _,
                    )
                ) && circle_curve.radius().get() == 1.0
            } =>
        {
            matches!(
                (
                    circle_curve.center().get(),
                    circle_curve.frame().axis().as_raw(),
                    circle_curve.frame().reference().as_raw(),
                    &circle_curve.radius().get(),
                ),
                (
                    cadmpeg_ir::math::Point3 {
                        x: 2.0,
                        y: 5.0,
                        z: 3.0,
                    },
                    cadmpeg_ir::math::Vector3 {
                        x: -1.0,
                        y: 0.0,
                        z: 0.0,
                    },
                    _,
                    _,
                )
            )
        }
        _ => false,
    });
    let mut neutral_chart_payload = payload.clone();
    circle_row(&mut neutral_chart_payload, 22, 11, -5.0, false);
    let neutral_chart = CreoCodec
        .decode(
            &mut Cursor::new(build_prt("c", &[("VisibGeom", neutral_chart_payload)])),
            &DecodeOptions::default(),
        )
        .expect("neutral-chart decode");
    let neutral_circle = neutral_chart
        .ir()
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id.as_str() == "creo:visibgeom:curve#22")
        .expect("circle with neutral sample chart");
    assert!(match neutral_circle.geometry {
        cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)) => {
            matches!(
                (
                    circle_curve.center().get(),
                    circle_curve.frame().axis().as_raw(),
                    circle_curve.frame().reference().as_raw(),
                    &circle_curve.radius().get(),
                ),
                (
                    _,
                    _,
                    cadmpeg_ir::math::Vector3 {
                        x: 0.0,
                        y: 0.0,
                        z: 1.0,
                    },
                    _,
                )
            )
        }
        _ => false,
    });

    circle_row(&mut payload, 20, 11, 2.0, true);
    circle_row(&mut payload, 21, 12, -2.0, true);
    let result = decode_section("VisibGeom", payload);
    let cap_pairs =
        &result.ir().native.namespace_any("creo").unwrap().arenas()["fc05_cylinder_cap_pairs"];
    assert_eq!(cap_pairs.len(), 1);
    assert_eq!(cap_pairs[0].fields().unwrap()["surface_id"], 10);
    assert_eq!(cap_pairs[0].fields().unwrap()["curve_ids"][0], 20);
    assert_eq!(cap_pairs[0].fields().unwrap()["curve_ids"][1], 21);
    assert_eq!(cap_pairs[0].fields().unwrap()["radius_mm"], 1.0);
    let cylinder = visible_surface(&result.ir().geometry.surfaces, 10);
    assert_eq!(
        cylinder.geometry,
        cadmpeg_ir::geometry::SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                cadmpeg_ir::math::Point3::new(0.0, 5.0, 3.0),
                cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                cadmpeg_ir::math::Vector3::new(0.0, (-2.0_f64).sin(), (-2.0_f64).cos(),),
                1.0
            )
            .unwrap()
        ))
    );
    assert_eq!(result.ir().geometry.curves.len(), 2);
    assert!(result
        .ir()
        .geometry
        .curves
        .iter()
        .all(|curve| match curve.geometry {
            cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                circle_curve,
            )) if {
                matches!(
                    (
                        circle_curve.center().get(),
                        circle_curve.frame().axis().as_raw(),
                        circle_curve.frame().reference().as_raw(),
                        &circle_curve.radius().get(),
                    ),
                    (
                        _,
                        cadmpeg_ir::math::Vector3 {
                            x: 1.0,
                            y: 0.0,
                            z: 0.0,
                        },
                        _,
                        _,
                    )
                ) && circle_curve.radius().get() == 1.0
            } =>
            {
                matches!(
                    (
                        circle_curve.center().get(),
                        circle_curve.frame().axis().as_raw(),
                        circle_curve.frame().reference().as_raw(),
                        &circle_curve.radius().get(),
                    ),
                    (
                        _,
                        cadmpeg_ir::math::Vector3 {
                            x: 1.0,
                            y: 0.0,
                            z: 0.0,
                        },
                        _,
                        _,
                    )
                )
            }
            _ => false,
        }));
}
