// SPDX-License-Identifier: Apache-2.0

use crate::test_support::test_lookups::{face_by_id, first_coedge, first_loop};
use crate::test_support::{assert_lossless, assert_single_loss, assert_valid_model, decode};

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::topology::Face;

use crate::loss::IgesLossCode;
use crate::test_support::test_procedural_surfaces::line_revolution_trimmed_across_file;
use crate::test_support::test_procedural_surfaces::trimmed_procedural_line_surface_of_revolution_file;
use crate::test_support::test_procedural_surfaces::trimmed_procedural_line_surface_of_revolution_file_with_global;
use crate::test_support::test_surface_fixtures::bounded_plane_file;
use crate::test_support::test_surface_fixtures::bounded_plane_with_resolution_gap_file;
use crate::test_support::test_surface_fixtures::bounded_plane_with_significance_gap_file;
use crate::test_support::test_surface_fixtures::centimetre_bounded_plane_with_resolution_gap_file;
use crate::test_support::test_surface_fixtures::model_curve_only_trimmed_plane_file;
use crate::test_support::test_surface_fixtures::trimmed_circle_pcurve_file;

const EPS_BOUNDARY_ENDPOINT_MATCH: f64 = 1.0e-9;

#[track_caller]
fn assert_sewn_with_tolerance(result: &DecodeResult, face: &Face, millimetres: f64) {
    let is_stated =
        |tolerance: Option<PositiveLength>| tolerance.map(PositiveLength::get) == Some(millimetres);
    assert_eq!(face.tolerance.map(PositiveLength::get), Some(millimetres));
    let geometry = &result.ir().geometry;
    assert!(geometry
        .vertices
        .iter()
        .any(|vertex| is_stated(vertex.tolerance)));
    assert!(geometry.edges.iter().any(|edge| is_stated(edge.tolerance)));
}

#[test]
fn decode_accepts_a_bounded_sheet_join_within_global_resolution() {
    let result = decode(bounded_plane_with_resolution_gap_file());

    let face = face_by_id(result.ir(), "iges:model:face#D13");
    let loop_ = first_loop(result.ir(), face);
    assert_eq!(loop_.coedges().len(), 4);
    assert_sewn_with_tolerance(&result, face, 0.001);
    assert_lossless(&result);
    assert_valid_model(result.ir());
}

/// The unit-square sheet with the end of its first edge moved `gap` along the
/// second edge.
fn bounded_plane_with_gap(gap: &str) -> Vec<u8> {
    let mut bytes = bounded_plane_file();
    let original = b"110,1,1,0,1,0,0;";
    let replacement = format!("110,1,1,0,1,{gap},0;").into_bytes();
    let start = bytes
        .windows(original.len())
        .position(|window| window == original)
        .expect("bounded-plane edge parameter record");
    let line_start = bytes[..start]
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |index| index + 1);
    let payload_end = line_start + 64;
    bytes[start..start + replacement.len()].copy_from_slice(&replacement);
    bytes[start + replacement.len()..payload_end].fill(b' ');
    bytes
}

#[test]
fn decode_takes_a_small_sheet_join_gap_as_the_tolerance_and_reports_it() {
    let result = decode(bounded_plane_with_gap("0.0025"));

    let face = face_by_id(result.ir(), "iges:model:face#D13");
    assert_eq!(first_loop(result.ir(), face).coedges().len(), 4);
    assert_sewn_with_tolerance(&result, face, 0.0025);
    assert_single_loss(&result, IgesLossCode::BoundaryCurvesApart);
    assert_valid_model(result.ir());
}

#[test]
fn decode_rejects_a_sheet_join_gap_beyond_the_boundary_fraction() {
    // The boundary diagonal is √2, so the widest admitted gap is √2/500.
    let result = decode(bounded_plane_with_gap("0.0029"));
    assert!(result
        .ir()
        .geometry
        .faces
        .iter()
        .all(|face| face.id.as_str() != "iges:model:face#D13"));
    assert!(
        result.report().losses.iter().any(|loss| {
            loss.message
                .contains("boundary segments do not form a closed ring")
        }),
        "{:#?}",
        result.report().losses
    );
}

/// A 10 by 10 sheet on a plane whose top boundary runs through a chamfer edge
/// `chamfer` long, with the last side ending `gap` short of the first corner.
fn chamfered_sheet(chamfer: &str, gap: &str) -> DecodeResult {
    use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};

    let line = |label, from: &str, to: &str| {
        OwnedTestEntity::new(110, 0, label, "00010000", format!("110,{from},0,{to},0;"))
    };
    decode(owned_test_file(&[
        OwnedTestEntity::new(108, 0, "PLANE", "00010000", "108,0,0,1,0,0,0,0,0,0;"),
        line("A", "0,0", "10,0"),
        line("B", "10,0", "10,10"),
        line("C", "10,10", &format!("{chamfer},10")),
        line("D", &format!("{chamfer},10"), "0,10"),
        line("E", "0,10", &format!("0,{gap}")),
        OwnedTestEntity::new(
            141,
            0,
            "BOUND",
            "00010000",
            "141,0,1,1,5,3,1,0,5,1,0,7,1,0,9,1,0,11,1,0;",
        ),
        OwnedTestEntity::new(143, 0, "SHEET", "00000000", "143,0,1,1,13;"),
    ]))
}

#[test]
fn decode_rejects_a_join_gap_that_covers_an_edge_of_the_boundary() {
    let admitted = chamfered_sheet("0.05", "0.02");
    assert_eq!(admitted.ir().geometry.faces.len(), 1);
    assert_single_loss(&admitted, IgesLossCode::BoundaryCurvesApart);
    assert_valid_model(admitted.ir());

    let covered = chamfered_sheet("0.03", "0.02");
    assert!(covered.ir().geometry.faces.is_empty());
}

#[test]
fn decode_converts_non_millimetre_resolution_before_sewing_a_bounded_sheet() {
    let result = decode(centimetre_bounded_plane_with_resolution_gap_file());

    let face = face_by_id(result.ir(), "iges:model:face#D13");
    assert_sewn_with_tolerance(&result, face, 0.01);
    assert_lossless(&result);
    assert_valid_model(result.ir());
}

#[test]
fn decode_sews_boundary_roundoff_with_declared_coordinate_significance() {
    let result = decode(bounded_plane_with_significance_gap_file());

    let face = face_by_id(result.ir(), "iges:model:face#D13");
    assert_eq!(
        face.tolerance.map(cadmpeg_ir::scalar::PositiveLength::get),
        Some(0.01)
    );
    assert!(result
        .ir()
        .geometry
        .pcurves
        .iter()
        .all(|pcurve| pcurve.fit_tolerance().is_none()));
    assert_lossless(&result);
    assert_valid_model(result.ir());
}

#[test]
fn decode_builds_a_trimmed_sheet_from_a_native_circle_pcurve() {
    let result = decode(trimmed_circle_pcurve_file());

    let face = result
        .ir()
        .geometry
        .faces
        .iter()
        .find(|face| face.id.as_str() == "iges:model:face#D9")
        .unwrap_or_else(|| panic!("losses={:#?}", result.report().losses));
    let loop_ = first_loop(result.ir(), face);
    let coedge = first_coedge(result.ir(), loop_);
    assert_eq!(coedge.pcurves.len(), 1);
    assert_lossless(&result);
    assert_valid_model(result.ir());
}

#[test]
fn decode_maps_a_line_generatrix_pcurve_to_the_neutral_distance_parameter() {
    let result = decode(trimmed_procedural_line_surface_of_revolution_file());

    let face = result
        .ir()
        .geometry
        .faces
        .iter()
        .find(|face| face.id.as_str() == "iges:model:face#D13")
        .unwrap_or_else(|| panic!("losses={:#?}", result.report().losses));
    let surface = result
        .ir()
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id.as_str() == "iges:model:surface#D5")
        .unwrap();
    let SurfaceGeometry::Procedural { construction, .. } = &surface.geometry else {
        panic!("expected a procedural revolution surface");
    };
    let procedural = result
        .ir()
        .geometry
        .procedural_surfaces
        .iter()
        .find(|procedural| procedural.id == *construction)
        .unwrap();
    let ProceduralSurfaceDefinition::Revolution(definition_payload_0) = procedural.definition()
    else {
        panic!("expected a bounded procedural revolution");
    };
    let Some(parameter_interval) = &definition_payload_0
        .parameter_interval()
        .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints)
    else {
        panic!("expected a bounded procedural revolution");
    };
    assert_eq!(*parameter_interval, [0.0, 1.0]);
    let carrier_interval = procedural.record_bounds().unwrap().get();
    assert!(carrier_interval[1].is_some_and(|value| value > 3.0));

    let loop_ = first_loop(result.ir(), face);
    let coedge = first_coedge(result.ir(), loop_);
    assert_eq!(coedge.pcurves.len(), 1);
    let pcurve = result
        .ir()
        .geometry
        .pcurves
        .iter()
        .find(|pcurve| pcurve.id == coedge.pcurves[0].pcurve)
        .unwrap();
    let PcurveGeometry::Nurbs { nurbs } = &pcurve.geometry else {
        panic!("expected a NURBS pcurve, got {:?}", pcurve.geometry);
    };
    let expected_u =
        (11.762_109_22_f64 - 6.814_348_186).hypot(-6.969_522_429_f64 - -2.592_356_749_f64) * 0.5;
    assert!((nurbs.control_points()[0].u - expected_u).abs() <= EPS_BOUNDARY_ENDPOINT_MATCH);
    assert!(nurbs.control_points()[0].v.abs() <= EPS_BOUNDARY_ENDPOINT_MATCH);
    assert!(
        matches!(
            result.report().losses.as_slice(),
            [loss] if loss.code == IgesLossCode::BoundaryWindingUnresolved.kind()
        ),
        "a boundary with no closed parameter-space image keeps its source traversal with one loss"
    );
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

const INCH_GLOBAL: &[u8] = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,64,38,6,308,15,0H,1.0,1,4HINCH,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,0H,0H;";

#[test]
fn decode_keeps_a_pcurve_on_the_end_of_a_line_generatrix_on_its_surface() {
    let refused: Vec<_> = (0..64)
        .map(|step| -7.0 - 0.1 * f64::from(step))
        .filter(|end| {
            let profile_end = [-108.981_294_9, 11.762_109_22, *end];
            let result = decode(line_revolution_trimmed_across_file(
                INCH_GLOBAL,
                profile_end,
                1.0,
            ));
            result.ir().geometry.faces.is_empty()
        })
        .collect();

    assert_eq!(refused, [0.0; 0], "the pcurve left the generatrix");
}

#[test]
fn decode_unscales_procedural_pcurve_coordinates_before_neutral_mapping() {
    let result =
        decode(trimmed_procedural_line_surface_of_revolution_file_with_global(INCH_GLOBAL));

    let face = result
        .ir()
        .geometry
        .faces
        .iter()
        .find(|face| face.id.as_str() == "iges:model:face#D13")
        .unwrap_or_else(|| panic!("losses={:#?}", result.report().losses));
    let loop_ = first_loop(result.ir(), face);
    let coedge = first_coedge(result.ir(), loop_);
    let pcurve = result
        .ir()
        .geometry
        .pcurves
        .iter()
        .find(|pcurve| pcurve.id == coedge.pcurves[0].pcurve)
        .unwrap();
    let PcurveGeometry::Nurbs { nurbs } = &pcurve.geometry else {
        panic!("expected a NURBS pcurve, got {:?}", pcurve.geometry);
    };
    let expected_u = (11.762_109_22_f64 - 6.814_348_186)
        .hypot(-6.969_522_429_f64 - -2.592_356_749_f64)
        * 0.5
        * 25.4;
    assert!((nurbs.control_points()[0].u - expected_u).abs() <= EPS_BOUNDARY_ENDPOINT_MATCH);
    assert!(nurbs.control_points()[0].v.abs() <= EPS_BOUNDARY_ENDPOINT_MATCH);
    assert!(
        matches!(
            result.report().losses.as_slice(),
            [loss] if loss.code == IgesLossCode::BoundaryWindingUnresolved.kind()
        ),
        "a boundary with no closed parameter-space image keeps its source traversal with one loss"
    );
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn decode_builds_a_model_curve_only_trimmed_sheet() {
    let result = decode(model_curve_only_trimmed_plane_file());

    let face = face_by_id(result.ir(), "iges:model:face#D9");
    let loop_ = first_loop(result.ir(), face);
    let coedge = first_coedge(result.ir(), loop_);
    assert!(coedge.pcurves.is_empty());
    assert_lossless(&result);
    assert_valid_model(result.ir());
}
