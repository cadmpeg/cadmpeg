// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::{model_surface_point, model_surface_point_by_id};
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_test_support::ids::mint;

use super::coordinate_range;
use crate::loss::CreoLossCode;
use crate::test_support::tab_cyl_rows::TabCylRow;
use crate::test_support::{build_prt, decode_prt};

const ARCH: [[f64; 2]; 4] = [[10.0, 30.0], [10.0, 26.0], [18.0, 26.0], [18.0, 30.0]];

fn decode(rows: &[(u8, TabCylRow)]) -> DecodeResult {
    let mut payload = b"srf_array\0\xf8".to_vec();
    payload.push(u8::try_from(rows.len()).expect("few rows"));
    for (id, row) in rows {
        payload.extend([*id, 0x2c, 4, 1, 0, 0]);
        payload.extend(row.body());
    }
    payload.extend(b"crv_array\0\xf3\xf8\0");
    decode_prt(&build_prt("tab-cyl-rows", &[("ND:0:VisibGeom:0", payload)]))
}

fn surface(result: &DecodeResult, id: u8) -> Option<&NurbsSurface> {
    let id = format!("creo:visibgeom:surface#{id}");
    let surfaces = &result.ir().geometry.surfaces;
    let surface = surfaces.iter().find(|surface| surface.id.as_str() == id)?;
    match surface.geometry.solved() {
        Some(SolvedSurfaceGeometry::Nurbs(nurbs)) => Some(nurbs),
        _ => None,
    }
}

fn unverified(result: &DecodeResult) -> usize {
    let code = CreoLossCode::TabulatedCylinderRowUnverified.kind();
    let losses = &result.report().losses;
    losses.iter().filter(|loss| loss.code == code).count()
}

#[test]
fn named_and_positional_rows_transfer_their_stored_chart() {
    let row = TabCylRow::default();
    let result = decode(&[
        (
            7,
            TabCylRow {
                named: [true; 2],
                ..row.clone()
            },
        ),
        (8, row),
    ]);
    for id in [7, 8] {
        let nurbs = surface(&result, id).expect("row surface");
        assert_eq!((nurbs.u_degree(), nurbs.v_degree()), (3, 1));
        assert_eq!(nurbs.v_knots().to_vec(), [-5.0, -5.0, 2.0, 2.0]);
        for (u, [x, z]) in ARCH.into_iter().enumerate() {
            for (v, y) in [15.0, 22.0].into_iter().enumerate() {
                let pole = nurbs.pole(u, v).expect("pole");
                assert_eq!([pole.x, pole.y, pole.z], [x, y, z]);
            }
        }
        let geometry = &result.ir().geometry;
        let suffix = format!("tabulated_extrusion#{id}");
        let construction = geometry
            .procedural_surfaces
            .iter()
            .find(|construction| construction.id.as_str().ends_with(&suffix))
            .expect("row construction");
        let ProceduralSurfaceDefinition::Extrusion(extrusion) = construction.definition() else {
            panic!("extrusion construction");
        };
        assert_eq!(
            <[f64; 3]>::from(extrusion.direction().get()),
            [0.0, 1.0, 0.0]
        );
        let directrix = geometry
            .curves
            .iter()
            .find(|curve| curve.id == *extrusion.directrix())
            .expect("directrix curve");
        let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(directrix)) = &directrix.geometry
        else {
            panic!("cubic directrix");
        };
        for (pole, [x, z]) in directrix.control_points().iter().zip(ARCH) {
            assert_eq!([pole.x, pole.y, pole.z], [x, 20.0, z]);
        }
    }
    assert_eq!(unverified(&result), 0);
}

/// The point that the construction of the surface `id` gives, and the point of
/// its solved geometry.
fn evaluated(result: &DecodeResult, id: u8, [u, v]: [f64; 2]) -> [[f64; 3]; 2] {
    let ir = result.ir();
    let id = mint::<SurfaceId>(&format!("creo:visibgeom:surface#{id}"));
    let index = ModelIndex::build(ir);
    let surfaces = &ir.geometry.surfaces;
    let surface = surfaces.iter().find(|surface| surface.id == id);
    let geometry = &surface.expect("row surface").geometry;
    let standard = EvaluationAdmission::Standard;
    [
        model_surface_point_by_id(standard, &index, &id, u, v),
        model_surface_point(standard, &index, geometry, u, v),
    ]
    .map(|point| <[f64; 3]>::from(point.expect("surface point").get()))
}

#[test]
fn the_construction_and_the_solved_surface_give_one_point() {
    const EPS_POINT: f64 = 1.0e-12;
    let arch = |u: f64| {
        let side = 3.0 * u * u - 2.0 * u * u * u;
        [10.0 + 8.0 * side, 30.0 - 12.0 * u * (1.0 - u)]
    };
    for named in [[true; 2], [false; 2]] {
        for u_range in [[0.0, 1.0], [0.0, 0.5], [0.25, 1.0], [-1.0e-7, 1.0 + 1.0e-7]] {
            let [[x_start, z_start], [x_end, z_end]] = u_range.map(arch);
            for v_range in [[-5.0, 2.0], [0.0, 1.0], [3.0, 10.0], [-9.0, -2.0]] {
                let [low, high] = v_range.map(|v| 20.0 + v);
                let corners = [[x_start, low, 27.0], [x_end, high, z_start.max(z_end)]];
                for corners in [corners, [corners[1], corners[0]]] {
                    let result = decode(&[(
                        7,
                        TabCylRow {
                            named,
                            ranges: [u_range[0], v_range[0], u_range[1], v_range[1]],
                            corners,
                            ..TabCylRow::default()
                        },
                    )]);
                    assert_eq!(unverified(&result), 0, "{u_range:?} {v_range:?}");
                    for s in [0.0, 0.25, 0.5, 1.0] {
                        for t in [0.0, 0.25, 0.5, 1.0] {
                            let u = u_range[0] + s * (u_range[1] - u_range[0]);
                            let v = v_range[0] + t * (v_range[1] - v_range[0]);
                            let [x, z] = arch(u);
                            for point in evaluated(&result, 7, [u, v]) {
                                for (value, expected) in point.into_iter().zip([x, 20.0 + v, z]) {
                                    assert!(
                                        (value - expected).abs() <= EPS_POINT,
                                        "{point:?} at {u} {v} of {v_range:?}"
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn corners_bound_the_used_part_of_the_directrix() {
    let half = TabCylRow {
        ranges: [0.0, -5.0, 0.5, 2.0],
        corners: [[10.0, 15.0, 27.0], [14.0, 22.0, 30.0]],
        ..TabCylRow::default()
    };
    let result = decode(&[(7, half.clone())]);
    assert!(surface(&result, 7).is_some());
    assert_eq!(unverified(&result), 0);

    let whole = TabCylRow {
        ranges: [0.0, -5.0, 1.0, 2.0],
        ..half
    };
    let result = decode(&[(7, whole)]);
    assert!(surface(&result, 7).is_none());
    assert_eq!(unverified(&result), 1);
}

#[test]
fn a_corner_that_the_surface_does_not_meet_is_a_loss() {
    for corner in 0..2 {
        for axis in 0..3 {
            for (gap, accepted) in [(5.0e-9, true), (5.0e-8, false), (-5.0e-8, false)] {
                let mut row = TabCylRow::default();
                row.corners[corner][axis] += gap;
                let result = decode(&[(7, row)]);
                assert_eq!(
                    surface(&result, 7).is_some(),
                    accepted,
                    "{corner} {axis} {gap}"
                );
                assert_eq!(unverified(&result), usize::from(!accepted));
            }
        }
    }
}

#[test]
fn chart_intervals_increase_inside_the_directrix_domain() {
    for (ranges, accepted) in [
        ([1.0, -5.0, 0.0, 2.0], false),
        ([0.5, -5.0, 0.5, 2.0], false),
        ([0.0, 2.0, 1.0, -5.0], false),
        ([0.0, 2.0, 1.0, 2.0], false),
        ([-0.25, -5.0, 1.0, 2.0], false),
        ([0.0, -5.0, 1.25, 2.0], false),
        ([0.0, -5.0, 1.0 + 1.0e-10, 2.0], true),
    ] {
        let result = decode(&[(
            7,
            TabCylRow {
                ranges,
                ..TabCylRow::default()
            },
        )]);
        assert_eq!(surface(&result, 7).is_some(), accepted, "{ranges:?}");
        assert_eq!(unverified(&result), usize::from(!accepted), "{ranges:?}");
    }
}

#[test]
fn rows_that_share_an_identifier_transfer_no_surface() {
    let row = TabCylRow::default();
    let result = decode(&[(7, row.clone()), (7, row)]);
    assert!(surface(&result, 7).is_none());
}

#[test]
fn a_cubic_coordinate_reaches_its_interior_turns() {
    const EPS_TURN: f64 = 1.0e-12;
    for (coefficients, interval, [low, high]) in [
        ([0.0, 4.0, 4.0, 0.0], [0.0, 1.0], [0.0, 3.0]),
        ([0.0, 4.0, 4.0, 0.0], [0.0, 0.25], [0.0, 2.25]),
        ([0.0, 1.0, 2.0, 3.0], [0.0, 1.0], [0.0, 3.0]),
        ([5.0; 4], [0.0, 1.0], [5.0, 5.0]),
    ] {
        let range = coordinate_range(coefficients, interval);
        assert!(
            (range[0] - low).abs() <= EPS_TURN,
            "{coefficients:?} {range:?}"
        );
        assert!(
            (range[1] - high).abs() <= EPS_TURN,
            "{coefficients:?} {range:?}"
        );
    }
}
