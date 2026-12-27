// SPDX-License-Identifier: Apache-2.0

use super::super::stored_path_replaces_polar;
use cadmpeg_ir::geometry::pcurve::{
    PcurveGeometry, PolarNurbsPole, PolarNurbsPoles, PolarPcurveNurbs,
};
use cadmpeg_ir::math::Point2;

fn polar(radial_v: f64) -> PcurveGeometry {
    let pole = |u, v, axial| PolarNurbsPole {
        radial: Point2::new(u, v),
        axial,
    };
    PcurveGeometry::PolarNurbs {
        nurbs: PolarPcurveNurbs::new(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            PolarNurbsPoles::Polynomial {
                poles: vec![pole(1.0, 0.0, 0.0), pole(0.5, radial_v, 1.0)],
            },
            false,
        )
        .expect("polar line"),
    }
}

#[test]
fn a_projection_on_the_negative_branch_yields_only_to_an_admitted_stored_path() {
    let negative = polar(-0.5);
    assert!(stored_path_replaces_polar(
        Some("sampled_chart_pcurve"),
        Some(&negative)
    ));
    // A stored path that misses its corner leaves no stored path behind.
    assert!(!stored_path_replaces_polar(None, Some(&negative)));
    assert!(!stored_path_replaces_polar(
        Some("native_endpoint_pcurve"),
        Some(&negative)
    ));
}

#[test]
fn a_projection_on_the_positive_branch_is_kept_and_a_missing_one_is_not() {
    let positive = polar(0.5);
    assert!(!stored_path_replaces_polar(
        Some("sampled_chart_pcurve"),
        Some(&positive)
    ));
    assert!(stored_path_replaces_polar(None, None));
    assert!(stored_path_replaces_polar(
        Some("sampled_chart_pcurve"),
        None
    ));
}
