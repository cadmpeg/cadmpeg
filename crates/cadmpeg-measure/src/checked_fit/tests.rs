// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::model_surface_point_by_id;
use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::Point3;

use super::CheckedFit;
use crate::test_support::builders::service_context;

/// The error of a fit of a cube's face over [0, 1] x [0, 1] whose poles lie
/// `off` from the plane, where the fit states `stated`.
fn error(off: f64, stated: f64) -> f64 {
    let ir = cadmpeg_ir::examples::unit_cube().expect("the cube is admitted");
    let index = ModelIndex::new_model_only(&ir);
    let surface = ir
        .geometry
        .surfaces
        .iter()
        .find(|surface| match surface.geometry.solved() {
            Some(SolvedSurfaceGeometry::Plane(plane)) => {
                plane.frame().axis().as_raw().z.abs() > 0.5
            }
            _ => false,
        })
        .expect("a horizontal face");
    let pole = |u: f64, v: f64| {
        let at =
            model_surface_point_by_id(EvaluationAdmission::Standard, &index, &surface.id, u, v)
                .expect("a plane has every point")
                .get();
        Point3::new(at.x, at.y, at.z + off)
    };
    let axis = || NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false);
    let fit = NurbsSurface::new(
        axis(),
        axis(),
        NurbsPoleGrid::Polynomial {
            rows: vec![
                vec![pole(0.0, 0.0), pole(0.0, 1.0)],
                vec![pole(1.0, 0.0), pole(1.0, 1.0)],
            ],
        },
        false,
    )
    .expect("a bilinear patch");
    CheckedFit::checked(
        &service_context(),
        &index,
        &surface.id,
        SolvedSurfaceGeometry::Nurbs(fit),
        stated,
    )
    .expect("within the limits")
    .expect("a plane has a point at each check")
    .error()
}

#[test]
fn a_fit_that_understates_its_error_is_charged_the_observed_one() {
    let observed = error(0.5, 1.0e-4);
    assert!((observed - 0.5).abs() < 1.0e-12, "{observed}");
}

#[test]
fn a_fit_keeps_the_error_that_it_states_where_the_checks_see_less() {
    assert_eq!(error(0.0, 1.0e-4).to_bits(), 1.0e-4_f64.to_bits());
}
