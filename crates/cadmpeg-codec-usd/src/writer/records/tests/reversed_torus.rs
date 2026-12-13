// SPDX-License-Identifier: Apache-2.0
//! A reversed torus record and the chart that maps stated parameters to it.

use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::surface_point_solved;
use cadmpeg_ir::geometry::analytic::TorusSurface;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::{Point3, Vector3};

use super::super::{solved_surface, SurfaceRecord};
use crate::brep::SurfaceKind;

/// Distance within which a record point and its stated point agree.
const POINT_AGREEMENT_MM: f64 = 1e-9;

#[test]
fn a_reversed_torus_record_takes_its_points_through_the_chart() {
    let origin = Point3::new(1.0, -2.0, 0.5);
    let axis = Vector3::new(0.0, 0.6, 0.8);
    let reference = Vector3::new(1.0, 0.0, 0.0);
    for minor in [1.0, -1.0] {
        let standard = TorusSurface::try_new(origin, axis, reference, 4.0, minor).expect("torus");
        let reversed = SolvedSurfaceGeometry::Torus(TorusSurface::with_parameter_frame_reversed(
            standard.center(),
            *standard.frame(),
            standard.major_radius(),
            standard.minor_radius(),
            true,
        ));
        let (SurfaceRecord::Analytic(record), chart) =
            solved_surface(&reversed).expect("the torus has a record")
        else {
            panic!("the torus record is analytic");
        };
        assert_eq!(record.kind, SurfaceKind::Torus);
        assert!(chart.normal_flipped);
        let [x, y, z] = record.frame.position;
        let [ax, ay, az] = record.frame.axis;
        let [rx, ry, rz] = record.frame.ref_direction;
        let written = SolvedSurfaceGeometry::Torus(
            TorusSurface::try_new(
                Point3::new(x, y, z),
                Vector3::new(ax, ay, az),
                Vector3::new(rx, ry, rz),
                record.params[0],
                record.params[1],
            )
            .expect("the record states a torus"),
        );
        for (u, v) in [(0.0, 0.0), (0.7, 1.9), (-2.5, 4.0), (3.0, -0.4)] {
            let stated = surface_point_solved(EvaluationAdmission::Standard, &reversed, u, v)
                .expect("the stated torus has a point")
                .get();
            let recorded = surface_point_solved(
                EvaluationAdmission::Standard,
                &written,
                chart.u.apply(u),
                chart.v.apply(v),
            )
            .expect("the record has a point")
            .get();
            assert!(
                stated.distance(recorded) <= POINT_AGREEMENT_MM,
                "minor {minor} at ({u}, {v})"
            );
        }
    }
}
