// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves of through-all Cuts with a taper.
//!
//! Each Cut takes a circle of radius 4 mm out of a block that spans z 0..10.

use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::CadIr;

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{feature, operation, scalar, wire};
use crate::test_support::native_fixture::decode_full;

const EPS_MM: f64 = 1.0e-6;
const EPS_ANGLE: f64 = 1.0e-9;

/// The radii of the circles of the final body at height `z`.
fn rim_radii(ir: &CadIr, z: f64) -> Vec<f64> {
    ir.geometry
        .curves
        .iter()
        .filter_map(|curve| match &curve.geometry {
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) => Some(circle),
            _ => None,
        })
        .filter(|circle| (circle.center().get().z - z).abs() < EPS_MM)
        .map(|circle| circle.radius().get())
        .collect()
}

/// The Cut states its direction and the `draft` angles of its end and its
/// start in degrees, and the hole has the radii `rims` at z 0 and z 10.
fn assert_cut(bytes: &[u8], reversed: bool, draft: [Option<f64>; 2], rims: [f64; 2]) {
    let result = decode_full(bytes);
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let losses = &result.report().losses;
    assert!(
        !losses
            .iter()
            .any(|loss| loss.code == F3dLossCode::FeatureExtrudeToolTaperAssumed.kind()),
        "{losses:#?}"
    );

    let ir = wire(result.ir());
    let cut = operation(feature(&ir, "Extrude2"), "extrude");
    assert_eq!(cut["output"]["boolean"]["op"]["kind"], "cut", "{cut}");
    assert_eq!(cut["origin"]["kind"], "profile_plane", "{cut}");
    assert_eq!(cut["direction"]["kind"], "profile_normal", "{cut}");
    assert_eq!(cut["direction"]["reversed"]["value"], reversed, "{cut}");
    for (side, expected) in ["end", "start"].into_iter().zip(draft) {
        let stated = cut["draft"].get(side).map(|angle| scalar(&ir, angle));
        let agrees = match (stated, expected) {
            (Some(stated), Some(expected)) => (stated - expected.to_radians()).abs() < EPS_ANGLE,
            (None, None) => true,
            _ => false,
        };
        assert!(agrees, "{side}: {stated:?}, expected {expected:?}: {cut}");
    }

    for (z, expected) in [0.0, 10.0].into_iter().zip(rims) {
        let radii = rim_radii(result.ir(), z);
        assert!(
            !radii.is_empty()
                && radii
                    .iter()
                    .all(|radius| (radius - expected).abs() < EPS_MM),
            "z {z}: {radii:?}, expected {expected}"
        );
    }
}

/// The sketch lies on the top face, z 10, and the Cut runs against its normal
/// with a taper angle of 5 degrees. The hole is wider at the bottom face. A
/// `draft` of the design narrows with a positive angle, so its sign is the
/// opposite of the stored one.
#[test]
fn a_positive_taper_widens_a_cut_away_from_its_profile_plane() {
    assert_cut(
        include_bytes!("../../../../corpus/f3d/extrude_cut_taper_one_sided.f3d"),
        true,
        [Some(-5.0), None],
        [4.0 + 10.0 * 5_f64.to_radians().tan(), 4.0],
    );
}

/// The sketch lies at z 5. The first side runs up with a taper angle of 5
/// degrees, and the second side runs down with -5 degrees.
#[test]
fn each_side_of_a_cut_widens_or_narrows_by_the_sign_of_its_own_taper() {
    let change = 5.0 * 5_f64.to_radians().tan();
    assert_cut(
        include_bytes!("../../../../corpus/f3d/extrude_cut_taper_two_sided.f3d"),
        false,
        [Some(-5.0), Some(5.0)],
        [4.0 - change, 4.0 + change],
    );
}
