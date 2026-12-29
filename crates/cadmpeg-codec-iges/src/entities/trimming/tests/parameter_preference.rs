// SPDX-License-Identifier: Apache-2.0
//! Type 142 boundaries whose preferred parameter curve and model curve differ,
//! and parameter curves that pass a support bound.

use crate::loss::IgesLossCode;
use crate::test_support::test_drawing_and_trimming::{
    subrange_nurbs_surface_boundary_file_with_pcurve,
    trimmed_plane_with_inner_loop_and_outer_pcurve,
};
use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};
use crate::test_support::{code_count, coedges_of, decode, reported_count};
use cadmpeg_ir::codec::DecodeResult;

fn shifted_outer(preference: u8) -> DecodeResult {
    let bytes =
        trimmed_plane_with_inner_loop_and_outer_pcurve("106,1,5,0,0.1,0,1.1,0,1.1,1,0.1,1,0.1,0;");
    let outer = "142,0,1,5,3,3;";
    let text = String::from_utf8(bytes).expect("an ASCII fixture");
    assert_eq!(text.matches(outer).count(), 1);
    decode(
        text.replace(outer, &format!("142,0,1,5,3,{preference};"))
            .into_bytes(),
    )
}

#[test]
fn a_preferred_parameter_curve_bounds_the_face_without_its_disagreeing_model_curve() {
    let result = shifted_outer(1);

    let ir = result.ir();
    assert_eq!(ir.geometry.faces.len(), 1);
    assert_eq!(
        code_count(result.report(), IgesLossCode::BoundaryPcurveDisagrees),
        1
    );
    let outer = ir.geometry.faces[0].loops.stated().next().expect("a loop");
    let outer = ir
        .geometry
        .loops
        .iter()
        .find(|loop_| loop_.id == *outer)
        .expect("the outer loop");
    for coedge in coedges_of(ir, outer) {
        assert_eq!(coedge.pcurves.len(), 1);
        let edge = ir
            .geometry
            .edges
            .iter()
            .find(|edge| edge.id == coedge.edge)
            .expect("the outer edge");
        assert!(edge.curve().is_none());
        let start = ir
            .geometry
            .vertices
            .iter()
            .find(|vertex| Some(&vertex.id) == edge.start())
            .and_then(|vertex| {
                ir.geometry
                    .points
                    .iter()
                    .find(|point| point.id == vertex.point)
            })
            .expect("the start point");
        assert_eq!(start.position().get().x, 0.1);
    }
    let validation =
        cadmpeg_check::validate::validate_neutral(ir).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn disagreeing_curves_with_no_stated_preference_project_no_face() {
    for preference in [0, 3] {
        let result = shifted_outer(preference);
        assert!(result.ir().geometry.faces.is_empty());
        assert_eq!(
            code_count(result.report(), IgesLossCode::BoundaryPcurveDisagrees),
            0
        );
        assert!(crate::test_support::mentions(
            result.report(),
            "carriers disagree beyond the minimum resolution"
        ));
    }
}

fn composite_square(preference: u8, model: &str, parameter: &str) -> DecodeResult {
    let line = |status, parameters: &str| OwnedTestEntity::new(110, 0, "LINE", status, parameters);
    decode(owned_test_file(&[
        OwnedTestEntity::new(108, 0, "PLANE", "00010000", "108,0,0,1,0,0,0,0,0,0;"),
        line("00010000", "110,0,0,0,1,0,0;"),
        line("00010000", "110,1,0,0,1,1,0;"),
        line("00010000", model),
        OwnedTestEntity::new(102, 0, "MODEL", "00010000", "102,3,3,5,7;"),
        line("00010500", "110,0,0,0,1,0,0;"),
        line("00010500", "110,1,0,0,1,1,0;"),
        line("00010500", parameter),
        OwnedTestEntity::new(102, 0, "PCURVE", "00010500", "102,3,11,13,15;"),
        OwnedTestEntity::new(
            142,
            0,
            "ONSURF",
            "00010000",
            format!("142,0,1,17,9,{preference};"),
        ),
        OwnedTestEntity::new(144, 0, "TRIMMED", "00000000", "144,1,1,0,19;"),
    ]))
}

const CLOSING_LINE: &str = "110,1,1,0,0,0,0;";
const LINE_WITH_A_GAP: &str = "110,1.1,1,0,0,0,0;";

#[test]
fn a_model_curve_with_a_gap_does_not_refuse_its_preferred_parameter_curve() {
    let result = composite_square(1, LINE_WITH_A_GAP, CLOSING_LINE);
    assert_eq!(
        result.ir().geometry.faces.len(),
        1,
        "{:#?}",
        result.report().losses
    );
    assert!(code_count(result.report(), IgesLossCode::BoundaryPcurveDisagrees) > 0);

    let result = composite_square(3, LINE_WITH_A_GAP, CLOSING_LINE);
    assert!(result.ir().geometry.faces.is_empty());
}

#[test]
fn a_preferred_parameter_curve_with_a_gap_projects_no_face() {
    let result = composite_square(1, CLOSING_LINE, LINE_WITH_A_GAP);
    assert!(result.ir().geometry.faces.is_empty());
}

fn passing_the_lower_bound(preference: i64, u: &str) -> DecodeResult {
    decode(subrange_nurbs_surface_boundary_file_with_pcurve(
        preference,
        &format!("126,2,2,1,1,1,0,0,0,0,1,1,1,1,1,1,0.2,0.2,0,{u},0.5,0,0.2,0.2,0,0,1,0,0,1;"),
    ))
}

#[test]
fn a_pcurve_past_a_support_bound_by_less_than_the_resolution_is_kept() {
    for preference in 0..=3 {
        let result = passing_the_lower_bound(preference, "0.1995");
        assert_eq!(
            result.ir().geometry.faces.len(),
            1,
            "{:#?}",
            result.report().losses
        );
        assert_eq!(
            reported_count(
                result.report(),
                IgesLossCode::BoundaryPcurveOutsideSupportDomain
            ),
            0
        );
        let coedge = crate::test_support::test_lookups::coedge_by_id(
            result.ir(),
            "iges:model:coedge#D9:0:0",
        );
        assert_eq!(coedge.pcurves.len(), 1);
    }
}

#[test]
fn a_pcurve_past_a_support_bound_by_the_resolution_leaves_the_domain() {
    for preference in 0..=3 {
        let result = passing_the_lower_bound(preference, "0.1978");
        assert_eq!(result.ir().geometry.faces.len(), 1);
        let coedge = crate::test_support::test_lookups::coedge_by_id(
            result.ir(),
            "iges:model:coedge#D9:0:0",
        );
        assert!(coedge.pcurves.is_empty());
        assert!(
            reported_count(
                result.report(),
                IgesLossCode::BoundaryPcurveOutsideSupportDomain
            ) > 0
        );
    }
}

#[test]
fn cubic_pcurve_with_interior_control_bulge_inside_domain_is_admitted() {
    use crate::test_support::test_owned::{owned_test_file_with_global, OwnedTestEntity};
    // Cubic Bézier from (0.5, 0.2) to (0.5, 0.8) with interior controls at u=0.15
    // (outside [0.2, 0.8] by 0.05 >> 0.001 min res), while actual curve minimum is
    // u(0.5) = 0.2375 > 0.2, strictly inside [0.2, 0.8].
    let pcurve = "126,3,3,1,0,1,0,0,0,0,0,1,1,1,1,1,1,1,1,0.5,0.2,0,0.15,0.4,0,0.15,0.6,0,0.5,0.8,0,0,1,0,0,1;";
    // Build a closed loop using two curves: this cubic and the closing line back to (0.5, 0.2).
    let global = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,64,38,6,308,15,0H,1.0,2,2HMM,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,0H,0H;";
    let bytes = owned_test_file_with_global(
        &[
            OwnedTestEntity::new(
                128,
                0,
                "SURF",
                "00010000",
                "128,1,1,1,1,0,0,1,0,0,0,0,1,1,0,0,1,1,1,1,1,1,0,0,0,10,0,0,0,10,0,10,10,0,0.2,0.8,0.2,0.8;",
            ),
            OwnedTestEntity::new(126, 0, "PC1", "00010500", pcurve),
            OwnedTestEntity::new(110, 0, "PC2", "00010500", "110,0.5,0.8,0,0.5,0.2,0;"),
            OwnedTestEntity::new(102, 0, "PCC", "00010500", "102,2,3,5;"),
            OwnedTestEntity::new(142, 0, "ONS", "00010000", "142,1,1,7,0,1;"),
            OwnedTestEntity::new(144, 0, "TRM", "00000000", "144,1,1,0,9;"),
        ],
        global,
    );
    let result = decode(bytes);
    assert_eq!(
        result.ir().geometry.faces.len(),
        1,
        "losses={:#?}",
        result.report().losses
    );
    assert_eq!(
        reported_count(
            result.report(),
            IgesLossCode::BoundaryPcurveOutsideSupportDomain
        ),
        0
    );
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn pcurve_with_nine_decimal_rounding_at_steep_support_bound_is_admitted_and_larger_excess_refused()
{
    use crate::test_support::test_owned::{owned_test_file_with_global, OwnedTestEntity};
    let global = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,308,15,308,15,0H,1.0,2,2HMM,1,1.0,15H20260714.000000,1E-008,1000.0,6Hauthor,3Horg,11,0,0H,0H;";
    let build = |u_high: &str| {
        owned_test_file_with_global(
            &[
                // Steep surface: u in [0.0126219892015229, 0.0228740635627415] spans 1000 mm -> dS/du ~ 1e5
                OwnedTestEntity::new(
                    128,
                    0,
                    "SURF",
                    "00010000",
                    "128,1,1,1,1,0,0,1,0,0,0.0126219892015229,0.0126219892015229,0.0228740635627415,0.0228740635627415,0,0,1,1,1,1,1,1,0,0,0,1000,0,0,0,100,0,1000,100,0,0.0126219892015229,0.0228740635627415,0,1;",
                ),
                OwnedTestEntity::new(
                    126,
                    0,
                    "E1",
                    "00010500",
                    format!("126,1,1,1,0,1,0,0,0,1,1,1,1,{u_high},0,0,{u_high},1,0,0,1,0,0,1;"),
                ),
                OwnedTestEntity::new(
                    126,
                    0,
                    "E2",
                    "00010500",
                    format!("126,1,1,1,0,1,0,0,0,1,1,1,1,{u_high},1,0,0.015,1,0,0,1,0,0,1;"),
                ),
                OwnedTestEntity::new(
                    126,
                    0,
                    "E3",
                    "00010500",
                    "126,1,1,1,0,1,0,0,0,1,1,1,1,0.015,1,0,0.015,0,0,0,1,0,0,1;",
                ),
                OwnedTestEntity::new(
                    126,
                    0,
                    "E4",
                    "00010500",
                    format!("126,1,1,1,0,1,0,0,0,1,1,1,1,0.015,0,0,{u_high},0,0,0,1,0,0,1;"),
                ),
                OwnedTestEntity::new(102, 0, "LOOP", "00010500", "102,4,3,5,7,9;"),
                OwnedTestEntity::new(142, 0, "ONS", "00010000", "142,1,1,11,0,1;"),
                OwnedTestEntity::new(144, 0, "TRM", "00000000", "144,1,1,0,13;"),
            ],
            global,
        )
    };
    // 0.022874064 is the nearest 9-decimal rounding of 0.0228740635627415 (excess 4.37e-10 <= 5e-10)
    let rounded = decode(build("0.022874064"));
    assert_eq!(
        rounded.ir().geometry.faces.len(),
        1,
        "losses={:#?}",
        rounded.report().losses
    );
    assert_eq!(
        reported_count(
            rounded.report(),
            IgesLossCode::BoundaryPcurveOutsideSupportDomain
        ),
        0
    );
    // 0.022874065 exceeds 0.0228740635627415 by 1.44e-9 > 5e-10 half-ULP -> refused
    let beyond = decode(build("0.022874065"));
    assert!(beyond.ir().geometry.faces.is_empty());
    assert!(
        reported_count(
            beyond.report(),
            IgesLossCode::BoundaryPcurveOutsideSupportDomain
        ) > 0
    );
}

#[test]
fn type102_pcurve_with_reversed_child_pairs_with_clean_type102_model_curve() {
    use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};

    let bytes = owned_test_file(&[
        // D1: Planar NURBS [0,10]x[0,10] -> (u, v, 0)
        OwnedTestEntity::new(
            128,
            0,
            "SURF",
            "00010000",
            "128,1,1,1,1,0,0,1,0,0,0,0,10,10,0,0,10,10,1,1,1,1,0,0,0,10,0,0,0,10,0,10,10,0,0,10,0,10;",
        ),
        // D3..D9: Clean 3D head-to-tail rectangle [1,9]x[1,9]
        OwnedTestEntity::new(110, 0, "M1", "00010000", "110,1,1,0,9,1,0;"),
        OwnedTestEntity::new(110, 0, "M2", "00010000", "110,9,1,0,9,9,0;"),
        OwnedTestEntity::new(110, 0, "M3", "00010000", "110,9,9,0,1,9,0;"),
        OwnedTestEntity::new(110, 0, "M4", "00010000", "110,1,9,0,1,1,0;"),
        // D11: Clean 3D Type 102 composite curve
        OwnedTestEntity::new(102, 0, "MC", "00010000", "102,4,3,5,7,9;"),
        // D13..D19: 2D pcurve segments with P3 serialized reversed (1,9)->(9,9)
        OwnedTestEntity::new(110, 0, "P1", "00010500", "110,1,1,0,9,1,0;"),
        OwnedTestEntity::new(110, 0, "P2", "00010500", "110,9,1,0,9,9,0;"),
        OwnedTestEntity::new(110, 0, "P3", "00010500", "110,1,9,0,9,9,0;"),
        OwnedTestEntity::new(110, 0, "P4", "00010500", "110,1,9,0,1,1,0;"),
        // D21: 2D Type 102 composite curve whose children join once P3 is reversed
        OwnedTestEntity::new(102, 0, "PC", "00010500", "102,4,13,15,17,19;"),
        // D23: Type 142 (PREF=0: both representations required)
        OwnedTestEntity::new(142, 0, "ONS", "00010000", "142,0,1,21,11,0;"),
        // D25: Type 144 trimmed surface
        OwnedTestEntity::new(144, 0, "TRM", "00000000", "144,1,1,0,23;"),
    ]);
    let result = decode(bytes);
    assert_eq!(
        result.ir().geometry.faces.len(),
        1,
        "losses={:#?}",
        result.report().losses
    );
    assert_eq!(
        reported_count(result.report(), IgesLossCode::CompositeChildSenseAssumed),
        1
    );
    assert_eq!(
        reported_count(result.report(), IgesLossCode::CompositeCarrierDegraded),
        0
    );
    assert_eq!(
        reported_count(result.report(), IgesLossCode::BoundaryPcurveDisagrees),
        0
    );
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn linear_pcurve_with_scientific_notation_half_ulp_rounding_is_admitted_on_steep_surface() {
    use crate::test_support::test_owned::{owned_test_file_with_global, OwnedTestEntity};

    let global = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,308,15,308,15,7Hproduct,1.,2,2HMM,1,1.,13H260714.000000,1E-008,1000.,6Hauthor,3Horg,11,0,13H260714.000000;";
    let build = |u_high: &str, use_type110: bool| {
        let e1 = if use_type110 {
            OwnedTestEntity::new(
                110,
                0,
                "E1",
                "00010500",
                format!("110,{u_high},0,0,{u_high},1,0;"),
            )
        } else {
            OwnedTestEntity::new(
                126,
                0,
                "E1",
                "00010500",
                format!("126,1,1,1,0,1,0,0,0,1,1,1,1,{u_high},0,0,{u_high},1,0,0,1,0,0,1;"),
            )
        };
        owned_test_file_with_global(
            &[
                // Steep surface: u in [5.80217568869196E-019, 2.28528839019192E-005] spans 1000 mm
                // Tests both zero-endpoint coincidence against 5.8e-19 U_min and scientific half-ULP at U_max
                OwnedTestEntity::new(
                    128,
                    0,
                    "SURF",
                    "00010000",
                    "128,1,1,1,1,0,0,1,0,0,5.80217568869196E-019,5.80217568869196E-019,2.28528839019192E-005,2.28528839019192E-005,0,0,1,1,1,1,1,1,0,0,0,1000,0,0,0,100,0,1000,100,0,5.80217568869196E-019,2.28528839019192E-005,0,1;",
                ),
                e1,
                OwnedTestEntity::new(
                    126,
                    0,
                    "E2",
                    "00010500",
                    format!("126,1,1,1,0,1,0,0,0,1,1,1,1,{u_high},1,0,0,1,0,0,1,0,0,1;"),
                ),
                OwnedTestEntity::new(
                    126,
                    0,
                    "E3",
                    "00010500",
                    "126,1,1,1,0,1,0,0,0,1,1,1,1,0,1,0,0,0,0,0,1,0,0,1;",
                ),
                OwnedTestEntity::new(
                    126,
                    0,
                    "E4",
                    "00010500",
                    format!("126,1,1,1,0,1,0,0,0,1,1,1,1,0,0,0,{u_high},0,0,0,1,0,0,1;"),
                ),
                OwnedTestEntity::new(102, 0, "LOOP", "00010500", "102,4,3,5,7,9;"),
                OwnedTestEntity::new(142, 0, "ONS", "00010000", "142,1,1,11,0,1;"),
                OwnedTestEntity::new(144, 0, "TRM", "00000000", "144,1,1,0,13;"),
            ],
            global,
        )
    };
    // 2.2853E-005 has power = -5 - 4 = -9 and 5 significant digits -> half-ULP 5e-10 >= excess 1.16e-10
    for use_type110 in [false, true] {
        let rounded = decode(build("2.2853E-005", use_type110));
        assert_eq!(
            rounded.ir().geometry.faces.len(),
            1,
            "use_type110={use_type110} losses={:#?}",
            rounded.report().losses
        );
        assert_eq!(
            reported_count(
                rounded.report(),
                IgesLossCode::BoundaryPcurveOutsideSupportDomain
            ),
            0
        );
    }
    // 2.2854E-005 exceeds bound by 1.12e-9 > 5e-10 half-ULP -> refused
    let beyond = decode(build("2.2854E-005", false));
    assert!(beyond.ir().geometry.faces.is_empty());
    assert!(
        reported_count(
            beyond.report(),
            IgesLossCode::BoundaryPcurveOutsideSupportDomain
        ) > 0
    );
}

#[test]
fn type102_model_curve_with_reversed_child_pairs_with_clean_type102_pcurve() {
    use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};

    let bytes = owned_test_file(&[
        // D1: Planar NURBS [0,10]x[0,10] -> (u, v, 0)
        OwnedTestEntity::new(
            128,
            0,
            "SURF",
            "00010000",
            "128,1,1,1,1,0,0,1,0,0,0,0,10,10,0,0,10,10,1,1,1,1,0,0,0,10,0,0,0,10,0,10,10,0,0,10,0,10;",
        ),
        // D3..D9: 3D segments with M3 serialized reversed (1,9)->(9,9)
        OwnedTestEntity::new(110, 0, "M1", "00010000", "110,1,1,0,9,1,0;"),
        OwnedTestEntity::new(110, 0, "M2", "00010000", "110,9,1,0,9,9,0;"),
        OwnedTestEntity::new(110, 0, "M3", "00010000", "110,1,9,0,9,9,0;"),
        OwnedTestEntity::new(110, 0, "M4", "00010000", "110,1,9,0,1,1,0;"),
        // D11: 3D Type 102 composite curve whose children join once M3 is reversed
        OwnedTestEntity::new(102, 0, "MC", "00010000", "102,4,3,5,7,9;"),
        // D13..D19: Clean head-to-tail 2D pcurve rectangle [1,9]x[1,9]
        OwnedTestEntity::new(110, 0, "P1", "00010500", "110,1,1,0,9,1,0;"),
        OwnedTestEntity::new(110, 0, "P2", "00010500", "110,9,1,0,9,9,0;"),
        OwnedTestEntity::new(110, 0, "P3", "00010500", "110,9,9,0,1,9,0;"),
        OwnedTestEntity::new(110, 0, "P4", "00010500", "110,1,9,0,1,1,0;"),
        // D21: Clean (joined) 2D Type 102 composite curve
        OwnedTestEntity::new(102, 0, "PC", "00010500", "102,4,13,15,17,19;"),
        // D23: Type 142 (PREF=0: both representations required)
        OwnedTestEntity::new(142, 0, "ONS", "00010000", "142,0,1,21,11,0;"),
        // D25: Type 144 trimmed surface
        OwnedTestEntity::new(144, 0, "TRM", "00000000", "144,1,1,0,23;"),
    ]);
    let result = decode(bytes);
    assert_eq!(
        result.ir().geometry.faces.len(),
        1,
        "losses={:#?}",
        result.report().losses
    );
    assert_eq!(
        reported_count(result.report(), IgesLossCode::CompositeChildSenseAssumed),
        1
    );
    assert_eq!(
        reported_count(result.report(), IgesLossCode::CompositeCarrierDegraded),
        0
    );
    assert_eq!(
        reported_count(result.report(), IgesLossCode::BoundaryPcurveDisagrees),
        0
    );
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn preferred_pcurve_with_coincident_overshoot_on_revolution_support_recovers_face() {
    use crate::test_support::test_owned::{owned_test_file_with_global, OwnedTestEntity};

    let global = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,308,15,308,15,0H,1.0,2,2HMM,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,0H,0H;";
    let build = |u_end: &str| {
        owned_test_file_with_global(
            &[
                // D1: Revolution axis along Z
                OwnedTestEntity::new(110, 0, "AXIS", "00010000", "110,0,0,0,0,0,10;"),
                // D3: Line directrix at x=5 from z=0 to z=10 (arc length 10 mm, source u in [0, 1])
                OwnedTestEntity::new(110, 0, "GEN", "00010000", "110,5,0,0,5,0,10;"),
                // D5: Type 120 revolution surface, full 2*pi
                OwnedTestEntity::new(120, 0, "REV", "00010000", "120,1,3,0.0,6.28318530717959;"),
                // D7..D13: Closed pcurve rectangle in (u in [0,1], v in [0.5,1.5]) with overshoot at u_end
                OwnedTestEntity::new(
                    126,
                    0,
                    "P1",
                    "00010500",
                    "126,1,1,1,0,1,0,0,0,1,1,1,1,0,0.5,0,0,1.5,0,0,1,0,0,1;",
                ),
                OwnedTestEntity::new(
                    126,
                    0,
                    "P2",
                    "00010500",
                    "126,1,1,1,0,1,0,0,0,1,1,1,1,0,1.5,0,1,1.5,0,0,1,0,0,1;",
                ),
                OwnedTestEntity::new(
                    126,
                    0,
                    "P3",
                    "00010500",
                    "126,1,1,1,0,1,0,0,0,1,1,1,1,1,1.5,0,1,0.5,0,0,1,0,0,1;",
                ),
                OwnedTestEntity::new(
                    126,
                    0,
                    "P4",
                    "00010500",
                    format!("126,1,1,1,0,1,0,0,0,1,1,1,1,1,0.5,0,{u_end},0.5,0,0,1,0,0,1;"),
                ),
                OwnedTestEntity::new(102, 0, "PC", "00010500", "102,4,7,9,11,13;"),
                // D17: Disagreeing model-space curve (shifted off the surface endpoint)
                OwnedTestEntity::new(110, 0, "MC", "00010000", "110,5,0,0,5,0,1;"),
                // D19: Type 142 with PREF=1 (parameter curve preferred)
                OwnedTestEntity::new(142, 0, "ONS", "00010000", "142,1,5,15,17,1;"),
                // D21: Type 144 trimmed surface
                OwnedTestEntity::new(144, 0, "TRM", "00000000", "144,5,1,0,19;"),
            ],
            global,
        )
    };

    // -1e-5 in [0,1] on a 10 mm directrix moves the point by 1e-4 mm < 0.001 mm resolution.
    let kept = decode(build("-1e-5"));
    assert_eq!(
        kept.ir().geometry.faces.len(),
        1,
        "losses={:#?}",
        kept.report().losses
    );
    assert_eq!(
        reported_count(kept.report(), IgesLossCode::BoundaryPcurveDisagrees),
        1
    );
    assert_eq!(
        reported_count(
            kept.report(),
            IgesLossCode::BoundaryPcurveOutsideSupportDomain
        ),
        0
    );
    let validation =
        cadmpeg_check::validate::validate_neutral(kept.ir()).expect("validate neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);

    // -0.05 in [0,1] on a 10 mm directrix moves the point by 0.5 mm >> 0.001 mm resolution -> refused.
    let refused = decode(build("-0.05"));
    assert!(refused.ir().geometry.faces.is_empty());
    assert!(
        reported_count(
            refused.report(),
            IgesLossCode::BoundaryPcurveOutsideSupportDomain
        ) > 0
    );
}

#[test]
fn collapsed_pole_pcurve_composite_detects_reversed_child_in_model_space() {
    use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};

    let build = |apex_v1: &str| {
        owned_test_file(&[
            // D1: Type 128 bilinear surface; u=1 collapses to (10, 5, 0) when apex_v1 == "10,5,0".
            OwnedTestEntity::new(
                128,
                0,
                "SURF",
                "00010000",
                format!(
                    "128,1,1,1,1,0,0,1,0,0,0,0,1,1,0,0,1,1,1,1,1,1,0,0,0,10,5,0,0,10,0,{apex_v1},0,1,0,1;"
                ),
            ),
            // D3..D7: Clean 3D triangular model-space loop
            OwnedTestEntity::new(110, 0, "M1", "00010000", "110,0,10,0,10,5,0;"),
            OwnedTestEntity::new(110, 0, "M2", "00010000", "110,10,5,0,0,0,0;"),
            OwnedTestEntity::new(110, 0, "M3", "00010000", "110,0,0,0,0,10,0;"),
            // D9: Model-space Type 102
            OwnedTestEntity::new(102, 0, "MC", "00010000", "102,3,3,5,7;"),
            // D11..D15: UV pcurve segments where P2 runs backward and (1,1)/(1,0) meet only at the collapsed apex
            OwnedTestEntity::new(110, 0, "P1", "00010500", "110,0,1,0,1,1,0;"),
            OwnedTestEntity::new(110, 0, "P2", "00010500", "110,0,0,0,1,0,0;"),
            OwnedTestEntity::new(110, 0, "P3", "00010500", "110,0,0,0,0,1,0;"),
            // D17: Parameter-space Type 102
            OwnedTestEntity::new(102, 0, "PC", "00010500", "102,3,11,13,15;"),
            // D19: Type 142 (PREF=2: model curve preferred)
            OwnedTestEntity::new(142, 0, "ONS", "00010000", "142,0,1,17,9,2;"),
            // D21: Type 144 trimmed surface
            OwnedTestEntity::new(144, 0, "TRM", "00000000", "144,1,1,0,19;"),
        ])
    };

    let joined = decode(build("10,5,0"));
    assert_eq!(
        reported_count(joined.report(), IgesLossCode::CompositeChildSenseAssumed),
        1,
        "losses={:#?}",
        joined.report().losses
    );
    assert_eq!(
        reported_count(joined.report(), IgesLossCode::CompositeCarrierDegraded),
        0,
        "losses={:#?}",
        joined.report().losses
    );
    let composite = joined
        .ir()
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id.as_str() == "iges:model:curve#D17")
        .expect("D17 composite curve");
    let CurveGeometry::Solved(SolvedCurveGeometry::Composite { segments, .. }) =
        &composite.geometry
    else {
        panic!("expected solved composite geometry for D17");
    };
    let senses: Vec<bool> = segments.iter().map(|segment| segment.same_sense).collect();
    assert_eq!(senses, vec![true, false, true]);
    let transitions: Vec<_> = segments.iter().map(|segment| segment.transition).collect();
    assert_eq!(
        transitions,
        vec![cadmpeg_ir::geometry::CompositeCurveTransition::Continuous; 3]
    );
    let validation =
        cadmpeg_check::validate::validate_neutral(joined.ir()).expect("validate neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);

    let gapped = decode(build("10,6,0"));
    assert_eq!(
        reported_count(gapped.report(), IgesLossCode::CompositeCarrierDegraded),
        1,
        "losses={:#?}",
        gapped.report().losses
    );
    assert_eq!(
        reported_count(gapped.report(), IgesLossCode::CompositeChildSenseAssumed),
        0,
        "losses={:#?}",
        gapped.report().losses
    );
}

#[test]
fn collapsed_pole_pcurve_composite_forward_marks_transitions_continuous() {
    use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};
    use cadmpeg_ir::geometry::{CompositeCurveTransition, CurveGeometry, SolvedCurveGeometry};

    let result = decode(owned_test_file(&[
        // D1: Type 128 bilinear surface; u=1 collapses to (10, 5, 0).
        OwnedTestEntity::new(
            128,
            0,
            "SURF",
            "00010000",
            "128,1,1,1,1,0,0,1,0,0,0,0,1,1,0,0,1,1,1,1,1,1,0,0,0,10,5,0,0,10,0,10,5,0,0,1,0,1;",
        ),
        // D3..D7: Clean 3D triangular model-space loop
        OwnedTestEntity::new(110, 0, "M1", "00010000", "110,0,10,0,10,5,0;"),
        OwnedTestEntity::new(110, 0, "M2", "00010000", "110,10,5,0,0,0,0;"),
        OwnedTestEntity::new(110, 0, "M3", "00010000", "110,0,0,0,0,10,0;"),
        // D9: Model-space Type 102
        OwnedTestEntity::new(102, 0, "MC", "00010000", "102,3,3,5,7;"),
        // D11..D15: UV pcurve segments running forward, meeting only at the collapsed apex in 3D
        OwnedTestEntity::new(110, 0, "P1", "00010500", "110,0,1,0,1,1,0;"),
        OwnedTestEntity::new(110, 0, "P2", "00010500", "110,1,0,0,0,0,0;"),
        OwnedTestEntity::new(110, 0, "P3", "00010500", "110,0,0,0,0,1,0;"),
        // D17: Parameter-space Type 102
        OwnedTestEntity::new(102, 0, "PC", "00010500", "102,3,11,13,15;"),
        // D19: Type 142 (PREF=2: model curve preferred)
        OwnedTestEntity::new(142, 0, "ONS", "00010000", "142,0,1,17,9,2;"),
        // D21: Type 144 trimmed surface
        OwnedTestEntity::new(144, 0, "TRM", "00000000", "144,1,1,0,19;"),
    ]));
    assert_eq!(
        reported_count(result.report(), IgesLossCode::CompositeChildSenseAssumed),
        0,
        "losses={:#?}",
        result.report().losses
    );
    assert_eq!(
        reported_count(result.report(), IgesLossCode::CompositeCarrierDegraded),
        0,
        "losses={:#?}",
        result.report().losses
    );
    let composite = result
        .ir()
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id.as_str() == "iges:model:curve#D17")
        .expect("D17 composite curve");
    let CurveGeometry::Solved(SolvedCurveGeometry::Composite { segments, .. }) =
        &composite.geometry
    else {
        panic!("expected solved composite geometry for D17");
    };
    let senses: Vec<bool> = segments.iter().map(|segment| segment.same_sense).collect();
    assert_eq!(senses, vec![true, true, true]);
    let transitions: Vec<_> = segments.iter().map(|segment| segment.transition).collect();
    assert_eq!(transitions, vec![CompositeCurveTransition::Continuous; 3]);
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}
