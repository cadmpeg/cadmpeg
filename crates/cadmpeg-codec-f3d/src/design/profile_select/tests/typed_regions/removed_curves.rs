// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::loss::F3dLossCode;
use cadmpeg_core::json;

fn scope(identities: &[u32]) -> cadmpeg_f3d_native::records::feature::scope::DesignParameterScope {
    let members = identities
        .iter()
        .map(|primary| {
            json!({
                "kind": 3, "kind_offset": 0, "curve_primary_id": primary,
                "curve_primary_id_offset": 4, "incidence_words_offset": 8,
                "incidence_words": [0, 0, 0, 0, 1, 1, 0, 0],
            })
        })
        .collect::<Vec<_>>();
    typed_region_scope(&[json!({
        "region_ordinal": 0, "hole": false, "member_count_offset": 340,
        "members": members,
    })])
}

#[test]
fn an_extrude_reads_a_surviving_disc_and_reports_stale_identities() {
    let scope = scope(&[2, 5]);
    let native = scope.extrude_profile().unwrap().clone();
    let circle = SketchGeometry::circle(Point2::new(0., 0.), Length::new(1.).unwrap()).unwrap();
    let (profile, inferred, losses) =
        bind_typed_region(&[(2, circle)], &[2], Vec::new(), &scope, None, 1.0e-7);
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { sketch, regions }) = profile else {
        panic!("the surviving disc");
    };
    let [SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    }] = regions.as_slice()
    else {
        panic!("one trimmed disc");
    };
    assert!(hole_boundaries.is_empty());
    assert!(!outer_boundary.is_empty());
    assert!(outer_boundary
        .iter()
        .all(|use_| use_.entity == neutral_sketch_curve_id(&sketch, 2, 0)));
    let covered: f64 = outer_boundary
        .iter()
        .map(|use_| {
            let [a, b] = use_.parameter_range.endpoints();
            (b - a).abs()
        })
        .sum();
    assert!((covered - std::f64::consts::TAU).abs() < 1.0e-7);
    assert!(inferred);
    assert_eq!(
        losses
            .iter()
            .map(|loss| loss.code.clone())
            .collect::<Vec<_>>(),
        [F3dLossCode::FeatureProfileRegionIdentitiesStale.kind()]
    );
    assert_eq!(scope.extrude_profile(), Some(&native));
}

#[test]
fn an_extrude_with_no_surviving_member_keeps_its_native_selection() {
    let scope = scope(&[5]);
    let native = scope.extrude_profile().unwrap().clone();
    let circle = SketchGeometry::circle(Point2::new(0., 0.), Length::new(1.).unwrap()).unwrap();
    let (profile, inferred, losses) =
        bind_typed_region(&[(2, circle)], &[2], Vec::new(), &scope, None, 1.0e-7);
    let ProfileRef::Planar(PlanarProfileRef::SketchSelection { selections, .. }) = profile else {
        panic!("the native selection");
    };
    assert_eq!(selections.as_slice(), std::slice::from_ref(&scope.id));
    assert!(!inferred);
    assert_eq!(
        losses
            .iter()
            .map(|loss| loss.code.clone())
            .collect::<Vec<_>>(),
        [F3dLossCode::FeatureProfileRegionUnresolved.kind()]
    );
    assert_eq!(scope.extrude_profile(), Some(&native));
}
