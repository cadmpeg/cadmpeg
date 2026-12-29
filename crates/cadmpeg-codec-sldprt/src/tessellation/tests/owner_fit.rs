// SPDX-License-Identifier: Apache-2.0
//! The owner fit's shortcuts state what the general measure states.

use super::test_nurbs_surface;
use crate::tessellation::{identity_point, polygon_boundary_within};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::analytic::{
    ConeSurface, CylinderSurface, PlaneSurface, SphereSurface, TorusSurface,
};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::numeric::planar::point_segment_distance;
use cadmpeg_ir::scalar::FinitePoint2;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::transform::Transform;
use cadmpeg_test_support::ids::mint;

fn xorshift(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

#[test]
fn identity_point_is_the_identity_transform_image_bit_for_bit() {
    let edges = [
        0.0,
        -0.0,
        f64::from_bits(1),
        -f64::from_bits(1),
        f64::from_bits(0x000f_ffff_ffff_ffff),
        -f64::from_bits(0x0008_0000_0000_0001),
        f64::MIN_POSITIVE,
        -f64::MIN_POSITIVE,
        1.0,
        -1.5,
        1.0e-300,
        1.0e300,
        f64::MAX,
        -f64::MAX,
    ];
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut coordinates = edges.to_vec();
    while coordinates.len() < 64 {
        let value = f64::from_bits(xorshift(&mut state));
        if value.is_finite() {
            coordinates.push(value);
        }
    }
    let bits = |point: Point3| [point.x, point.y, point.z].map(f64::to_bits);
    for &x in &coordinates {
        for &y in &edges {
            for &z in &coordinates[..16] {
                let point = FinitePoint3::new(Point3::new(x, y, z)).expect("finite point");
                let transformed = Transform::identity()
                    .apply_point(point.get())
                    .expect("the identity keeps a finite point finite")
                    .get();
                assert_eq!(
                    bits(identity_point(point)),
                    bits(transformed),
                    "{x:e} {y:e} {z:e}"
                );
            }
        }
    }
}

fn measured_boundary_within(polygon: &[Point2], point: Point2, tolerance: f64) -> bool {
    polygon.iter().enumerate().any(|(index, start)| {
        match [point, *start, polygon[(index + 1) % polygon.len()]].map(FinitePoint2::new) {
            [Some(point), Some(start), Some(end)] => {
                point_segment_distance(point, start, end) <= tolerance
            }
            _ => false,
        }
    })
}

#[test]
fn boxed_boundary_test_matches_measuring_every_edge() {
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let unit = |state: &mut u64| {
        f64::from(u32::try_from(xorshift(state) >> 40).expect("24 bits")) / f64::from(1_u32 << 24)
    };
    let mut cases = 0_usize;
    let mut near = 0_usize;
    for scale in [1.0e-300, 1.0e-6, 1.0, 3.0e4, 1.0e150, 1.0e300] {
        for _ in 0..300 {
            let vertices = 3 + usize::try_from(xorshift(&mut state) % 5).expect("small");
            let mut polygon = (0..vertices)
                .map(|_| {
                    Point2::new(
                        (unit(&mut state) - 0.5) * scale,
                        (unit(&mut state) - 0.5) * scale,
                    )
                })
                .collect::<Vec<_>>();
            if xorshift(&mut state).is_multiple_of(4) {
                polygon[0] = Point2::new(polygon[1].u + scale * 1.0e-12, polygon[1].v);
            }
            if xorshift(&mut state).is_multiple_of(8) {
                polygon[1] = Point2::new(f64::NAN, 0.0);
            }
            let tolerance = match xorshift(&mut state) % 8 {
                0 => 0.0,
                1 => -0.0,
                2 => f64::NAN,
                3 => f64::INFINITY,
                4 => scale * 1.0e-12,
                _ => scale * f64::from(f32::EPSILON) * unit(&mut state),
            };
            let edge = usize::try_from(xorshift(&mut state)).expect("index") % vertices;
            let (start, end) = (polygon[edge], polygon[(edge + 1) % vertices]);
            let (du, dv) = (end.u - start.u, end.v - start.v);
            let length = du.hypot(dv);
            let (nu, nv) = if length > 0.0 && length.is_finite() {
                (-dv / length, du / length)
            } else {
                (0.0, 1.0)
            };
            let along = unit(&mut state) * 1.2 - 0.1;
            let offset = if tolerance.is_finite() {
                tolerance.abs() * (1.0 + (unit(&mut state) - 0.5) * 1.0e-6)
            } else {
                scale * unit(&mut state)
            };
            let points = [
                Point2::new(
                    start.u + along * du + offset * nu,
                    start.v + along * dv + offset * nv,
                ),
                Point2::new(start.u - offset, start.v),
                Point2::new(end.u, end.v + offset),
                Point2::new(
                    end.u + du / length * offset * (1.0 + 1.0e-9),
                    end.v + dv / length * offset * (1.0 + 1.0e-9),
                ),
                Point2::new(
                    (unit(&mut state) - 0.5) * 2.0 * scale,
                    (unit(&mut state) - 0.5) * 2.0 * scale,
                ),
            ];
            for point in points {
                let measured = measured_boundary_within(&polygon, point, tolerance);
                assert_eq!(
                    polygon_boundary_within(&polygon, point, tolerance),
                    measured,
                    "{polygon:?} {point:?} {tolerance:e}"
                );
                cases += 1;
                near += usize::from(measured);
            }
        }
    }
    assert!(
        near > cases / 10,
        "{near} of {cases} cases lie near the boundary"
    );
}

#[test]
fn surface_residual_is_the_measured_residual() {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("test context");
    let axis = Vector3::new(0.0, 0.6, 0.8).unit().unwrap();
    let reference = Vector3::new(1.0, 0.0, 0.0);
    let origin = Point3::new(0.25, -0.5, 1.0);
    let surfaces = [
        SolvedSurfaceGeometry::Plane(PlaneSurface::try_new(origin, axis, reference).unwrap()),
        SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(origin, axis, reference, 0.75).unwrap(),
        ),
        SolvedSurfaceGeometry::Sphere(
            SphereSurface::try_new(origin, axis, reference, 0.75).unwrap(),
        ),
        SolvedSurfaceGeometry::Torus(
            TorusSurface::try_new(origin, axis, reference, 1.0, 0.25).unwrap(),
        ),
        SolvedSurfaceGeometry::Cone(
            ConeSurface::try_new(
                origin,
                axis,
                reference,
                0.5,
                0.75,
                std::f64::consts::FRAC_PI_6,
            )
            .unwrap(),
        ),
        SolvedSurfaceGeometry::Nurbs(test_nurbs_surface()),
    ];
    let steps = [-1.0, 0.0, 1.0];
    for surface in &surfaces {
        for x in steps {
            for y in steps {
                for z in steps {
                    let point = Point3::new(x, y, z);
                    for tolerance in [1.0e-3, 0.5, 4.0] {
                        let measured = super::super::surface_measure_with(
                            &ctx,
                            surface,
                            point,
                            Some(tolerance),
                            super::super::SurfaceMeasureMode::WithNormal,
                        )
                        .expect("measure within the test budget")
                        .map(|measure| measure.residual.to_bits());
                        let residual = super::super::surface_measure_with(
                            &ctx,
                            surface,
                            point,
                            Some(tolerance),
                            super::super::SurfaceMeasureMode::ResidualOnly,
                        )
                        .expect("residual within the test budget")
                        .map(|measure| measure.residual.to_bits());
                        assert_eq!(residual, measured, "{surface:?} {point:?} {tolerance}");
                    }
                }
            }
        }
    }
}

#[test]
fn owner_work_scales_with_rows_above_the_floor() {
    use crate::tessellation::{
        tessellation_owner_work_limit, TESSELLATION_OWNER_WORK, TESSELLATION_OWNER_WORK_PER_ROW,
    };
    let past_floor = TESSELLATION_OWNER_WORK / TESSELLATION_OWNER_WORK_PER_ROW * 4;
    assert_eq!(
        tessellation_owner_work_limit(Some(10)),
        TESSELLATION_OWNER_WORK
    );
    assert_eq!(
        tessellation_owner_work_limit(Some(past_floor)),
        past_floor * TESSELLATION_OWNER_WORK_PER_ROW
    );
    assert_eq!(
        tessellation_owner_work_limit(Some(usize::MAX)),
        TESSELLATION_OWNER_WORK
    );
    assert_eq!(tessellation_owner_work_limit(None), TESSELLATION_OWNER_WORK);
}

#[test]
fn owner_rows_count_tables_that_already_have_an_owner() {
    use crate::tessellation::tessellation_owner_rows;
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.model
        .tessellations
        .push(super::persistent_mesh("synthetic:test:tessellation#open"));
    let open_only = tessellation_owner_rows(&ir);
    let mut owned = super::persistent_mesh("synthetic:test:tessellation#owned");
    owned.of = cadmpeg_ir::tessellation::Meshed::Body {
        body: mint::<cadmpeg_ir::ids::BodyId>("synthetic:test:body#owned"),
        faces: vec![mint::<cadmpeg_ir::ids::FaceId>(
            "synthetic:test:face#face-owned",
        )],
    };
    ir.model.tessellations.push(owned);
    assert_eq!(open_only, Some(4));
    assert_eq!(tessellation_owner_rows(&ir), Some(8));
}

#[test]
fn tessellation_owner_parallel_matches_serial() {
    let build_ir = || {
        let mut ir = super::model_with_body();
        let mut faces = Vec::new();
        for i in 0..72_usize {
            let x = f64::from(u32::try_from(i).unwrap()) * 4.0;
            faces.push(super::add_square_face(&mut ir, &format!("f{i}"), x));
            ir.model.tessellations.push(super::mesh_from(
                format!("synthetic:test:tessellation#m{i}"),
                vec![
                    Point3::new(x + 0.5, 0.0, 0.0),
                    Point3::new(x + 1.0, 0.0, 0.0),
                    Point3::new(x + 0.5, 0.5, 0.0),
                ],
                vec![[0, 1, 2]],
            ));
        }
        super::set_shell_faces(&mut ir, &faces);
        ir
    };

    let ctx_serial = cadmpeg_core::decode::test_support::service_decode_context();
    let ctx_parallel = cadmpeg_core::decode::test_support::service_decode_context();
    let stored = std::collections::HashSet::default();
    let mut serial_ir = build_ir();
    let mut parallel_ir = build_ir();
    let mut serial_losses = Vec::new();
    let mut parallel_losses = Vec::new();

    let serial_assigned = crate::tessellation::assign_unique_surface_owners_with_workers(
        &ctx_serial,
        &mut serial_ir,
        &stored,
        &mut serial_losses,
        1_000_000_000,
        1,
    )
    .unwrap();
    let parallel_assigned = crate::tessellation::assign_unique_surface_owners_with_workers(
        &ctx_parallel,
        &mut parallel_ir,
        &stored,
        &mut parallel_losses,
        1_000_000_000,
        8,
    )
    .unwrap();
    assert_eq!(serial_assigned.len(), 72);
    assert_eq!(serial_assigned, parallel_assigned);
    assert_eq!(serial_losses, parallel_losses);
    assert_eq!(
        serial_ir.model.tessellations,
        parallel_ir.model.tessellations
    );

    let mut serial_capped_ir = build_ir();
    let mut parallel_capped_ir = build_ir();
    let mut serial_capped_losses = Vec::new();
    let mut parallel_capped_losses = Vec::new();
    let s_cap = crate::tessellation::assign_unique_surface_owners_with_workers(
        &ctx_serial,
        &mut serial_capped_ir,
        &stored,
        &mut serial_capped_losses,
        500,
        1,
    )
    .unwrap();
    let p_cap = crate::tessellation::assign_unique_surface_owners_with_workers(
        &ctx_parallel,
        &mut parallel_capped_ir,
        &stored,
        &mut parallel_capped_losses,
        500,
        8,
    )
    .unwrap();
    assert_eq!(s_cap, p_cap);
    assert_eq!(serial_capped_losses, parallel_capped_losses);
    assert_eq!(
        serial_capped_ir.model.tessellations,
        parallel_capped_ir.model.tessellations
    );
}

#[test]
fn tessellation_owner_parallel_matches_serial_on_indexed_cylinders_sphere_and_torus() {
    use cadmpeg_ir::geometry::SurfaceGeometry;

    let build_ir = || {
        let mut ir = super::model_with_body();
        let mut faces = Vec::new();
        // 64 parallel cylinders + 1 sphere + 1 torus (66 >= 64 triggers parallel waves).
        for i in 0..64_usize {
            let x = f64::from(u32::try_from(i).unwrap()) * 10.0;
            let cyl = CylinderSurface::try_new(
                Point3::new(x, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.0,
            )
            .unwrap();
            faces.push(super::add_face(
                &mut ir,
                &format!("cyl{i}"),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cyl)),
                [
                    Point3::new(x + 1.0, 0.0, 0.0),
                    Point3::new(x, 1.0, 0.0),
                    Point3::new(x, 1.0, 2.0),
                    Point3::new(x + 1.0, 0.0, 2.0),
                ],
            ));
            let s3 = (3.0_f64).sqrt() / 2.0;
            ir.model.tessellations.push(super::mesh_from(
                format!("synthetic:test:tessellation#cyl{i}"),
                vec![
                    Point3::new(x + 1.0, 0.0, 0.25),
                    Point3::new(x + s3, 0.5, 0.25),
                    Point3::new(x + 1.0, 0.0, 1.25),
                ],
                vec![[0, 1, 2]],
            ));
        }
        let sphere_center = Point3::new(-30.0, 0.0, 0.0);
        let sphere = SphereSurface::try_new(
            sphere_center,
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
        )
        .unwrap();
        faces.push(super::add_face(
            &mut ir,
            "sph",
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere)),
            [
                Point3::new(-28.0, 0.0, 0.0),
                Point3::new(-30.0, 2.0, 0.0),
                Point3::new(-30.0, 0.0, 2.0),
                Point3::new(-32.0, 0.0, 0.0),
            ],
        ));
        let d = (2.0_f64).sqrt();
        ir.model.tessellations.push(super::mesh_from(
            "synthetic:test:tessellation#sph".to_owned(),
            vec![
                Point3::new(-28.0, 0.0, 0.0),
                Point3::new(-30.0 + d, d, 0.0),
                Point3::new(-30.0 + d, 0.0, d),
            ],
            vec![[0, 1, 2]],
        ));
        let torus = TorusSurface::try_new(
            Point3::new(-60.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            4.0,
            1.0,
        )
        .unwrap();
        faces.push(super::add_face(
            &mut ir,
            "tor",
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus)),
            [
                Point3::new(-55.0, 0.0, 0.0),
                Point3::new(-60.0, 5.0, 0.0),
                Point3::new(-60.0, 4.0, 1.0),
                Point3::new(-56.0, 0.0, 1.0),
            ],
        ));
        ir.model.tessellations.push(super::mesh_from(
            "synthetic:test:tessellation#tor".to_owned(),
            vec![
                Point3::new(-55.0, 0.0, 0.0),
                Point3::new(-56.0, 0.0, 1.0),
                Point3::new(-60.0, 5.0, 0.0),
            ],
            vec![[0, 1, 2]],
        ));
        super::set_shell_faces(&mut ir, &faces);
        ir
    };

    let ctx_serial = cadmpeg_core::decode::test_support::service_decode_context();
    let ctx_parallel = cadmpeg_core::decode::test_support::service_decode_context();
    let stored = std::collections::HashSet::default();
    let mut serial_ir = build_ir();
    let mut parallel_ir = build_ir();
    let mut serial_losses = Vec::new();
    let mut parallel_losses = Vec::new();

    let serial_assigned = crate::tessellation::assign_unique_surface_owners_with_workers(
        &ctx_serial,
        &mut serial_ir,
        &stored,
        &mut serial_losses,
        1_000_000_000,
        1,
    )
    .unwrap();
    let parallel_assigned = crate::tessellation::assign_unique_surface_owners_with_workers(
        &ctx_parallel,
        &mut parallel_ir,
        &stored,
        &mut parallel_losses,
        1_000_000_000,
        8,
    )
    .unwrap();
    assert_eq!(serial_assigned.len(), 66);
    assert_eq!(serial_assigned, parallel_assigned);
    assert_eq!(serial_losses, parallel_losses);
    assert_eq!(
        serial_ir.model.tessellations,
        parallel_ir.model.tessellations
    );
}
