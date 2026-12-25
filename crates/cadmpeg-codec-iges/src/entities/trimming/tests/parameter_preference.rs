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

/// A trimmed plane whose outer parameter curve lies 0.1 from its model curve.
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
    let validation = cadmpeg_ir::validate_neutral(ir).expect("validate the neutral model");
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

/// A unit square on a plane. `model` and `parameter` state the line that each
/// boundary representation runs from `(1, 1)`.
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

/// The support is the plane `S(u, v) = (u, v, 0)` with `u` from 0.2, and the
/// middle pole of the parameter curve lies at `u`.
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
    for (preference, faces) in [(2, 1), (3, 0)] {
        let result = passing_the_lower_bound(preference, "0.1989");
        assert_eq!(result.ir().geometry.faces.len(), faces);
        assert!(
            reported_count(
                result.report(),
                IgesLossCode::BoundaryPcurveOutsideSupportDomain
            ) > 0
        );
    }
}
