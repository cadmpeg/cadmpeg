// SPDX-License-Identifier: Apache-2.0
//! Verification of dimension presentations (explicit text, conflicting text,
//! and stroke-only / mesh-only geometry) during STEP export and round-trip.

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::geometry::analytic::LineCurve;
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::{CurveId, PmiId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::pmi::{
    DimensionDisplay, Placement, PmiAnnotation, PmiDefinition, PmiDimension, PmiDimensionKind,
    PmiQuantity, PmiTarget, PmiValue, Presentation, PresentationForm,
};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::export::ExportReport;
use cadmpeg_ir::scalar::Angle;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use super::nist_pmi_conformance::decode_specimen;
use crate::export::write_step;
use crate::loss::StepLossCode;
use crate::test_support::exchange::decode_source;
use crate::{StepSchema, StepWriteOptions};

fn write_ap242_e2(ir: &CadIr) -> (String, ExportReport) {
    let mut output = Vec::new();
    let report = write_step(
        ir,
        &mut output,
        StepSchema::Ap242Edition2,
        &StepWriteOptions::default(),
    )
    .expect("write AP242 E2");
    (String::from_utf8(output).expect("UTF-8 STEP"), report)
}

fn verification_losses(report: &ExportReport) -> Vec<(StepLossCode, &str)> {
    let mut losses = Vec::new();
    for code in [
        StepLossCode::PmiPresentationUnchecked,
        StepLossCode::PmiPresentationTextConflict,
    ] {
        for loss in report.losses.iter().filter(|loss| loss.code == code.kind()) {
            losses.push((code, loss.message.as_str()));
        }
    }
    losses
}

fn plane_at(x: f64, y: f64, z: f64) -> Placement {
    let transform = Transform::affine([[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, z]])
        .expect("rigid plane");
    Placement::Plane {
        plane: transform,
        at: None,
        rotation: None,
    }
}

fn cube_with_dimension(
    kind: PmiDimensionKind,
    nominal: f64,
    quantity: PmiQuantity,
    presentation: Presentation,
) -> (CadIr, String, String) {
    let mut ir = unit_cube().expect("unit cube");
    let face_id = ir.geometry.faces[0].id.clone();
    let dim_id = PmiId::mint("test:pmi:dimension#1").expect("dim id");
    let pres_id = PmiId::mint("test:pmi:presentation#1").expect("pres id");
    let mut dimension = PmiDimension::new(kind);
    dimension.nominal = Some(Dimension::Literal(
        PmiValue::new(nominal, quantity).expect("nominal"),
    ));
    let dim_ann = PmiAnnotation::new(
        dim_id.clone(),
        vec![InstanceTarget::new(PmiTarget::Face { face: face_id })],
        PmiDefinition::Dimension(dimension),
    );
    let pres_ann = PmiAnnotation::new(
        pres_id.clone(),
        Vec::new(),
        PmiDefinition::Presentation(presentation),
    );
    ir.model.pmi = vec![dim_ann, pres_ann];
    ir.model.pmi.sort_by(|a, b| a.id.cmp(&b.id));
    (ir, dim_id.as_str().to_owned(), pres_id.as_str().to_owned())
}

fn stroke_curve(id: &str) -> Curve {
    let line =
        LineCurve::try_new(Point3::new(0.0, 0.0, 5.0), Vector3::new(1.0, 0.0, 0.0)).expect("line");
    let mut curve = Curve::new(
        CurveId::mint(id).expect("curve id"),
        CurveGeometry::Solved(SolvedCurveGeometry::Line(line)),
    );
    curve.source_object = Some(cadmpeg_ir::SourceObjectAssociation::new(
        cadmpeg_ir::codec_id!("step"),
        cadmpeg_core::nonblank_literal!("1"),
    ));
    curve.parameter_range =
        cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!([0.0, 10.0]))
            .expect("range");
    curve
}

fn find_linked_dimension_nominal(ir: &CadIr, expected_nominal: f64) -> (PmiId, PmiId) {
    let pres = ir.model.pmi.iter().find_map(|ann| match &ann.definition {
        PmiDefinition::Presentation(presentation) => {
            presentation.semantics.iter().find_map(|sem_id| {
                let dim = ir.model.pmi.iter().find(|d| d.id == *sem_id)?;
                match &dim.definition {
                    PmiDefinition::Dimension(d) => {
                        let val = d.literal_nominal()?.value.get();
                        ((val - expected_nominal).abs() < 1.0e-9)
                            .then(|| (dim.id.clone(), ann.id.clone()))
                    }
                    _ => None,
                }
            })
        }
        _ => None,
    });
    pres.unwrap_or_else(|| {
        panic!("expected retained link to dimension with nominal {expected_nominal}")
    })
}

#[test]
fn nist_ctc_01_flags_stroke_only_dimension_presentation_unchanged_and_edited() {
    let base = decode_specimen("nist_ctc_01_asme1_ap242-e1.stp");
    let dim_id = "step:presentation:pmi#120";
    let pres_id = "step:presentation:pmi#607";

    let control = base.ir().clone();
    let mut typed = control.clone();
    let dim_ann = typed
        .model
        .pmi
        .iter_mut()
        .find(|ann| ann.id.as_str() == dim_id)
        .expect("dimension #120");
    let PmiDefinition::Dimension(dim) = &mut dim_ann.definition else {
        panic!("expected dimension #120");
    };
    let orig_nominal = dim.literal_nominal().expect("nominal").value.get();
    assert!((orig_nominal - 35.0).abs() < 1.0e-9);
    dim.nominal = Some(Dimension::Literal(
        PmiValue::new(35.125, PmiQuantity::Length).expect("edited nominal"),
    ));

    for (label, ir, expected_nominal) in [("control", &control, 35.0), ("typed", &typed, 35.125)] {
        let (step_text, report) = write_ap242_e2(ir);
        let losses = verification_losses(&report);
        let match_loss = losses.iter().find(|(code, msg)| {
            *code == StepLossCode::PmiPresentationUnchecked
                && msg.contains(dim_id)
                && msg.contains(pres_id)
        });
        assert!(
            match_loss.is_some(),
            "{label}: expected pmi.presentation-unchecked naming {dim_id} and {pres_id}, got: {losses:#?}"
        );
        let (_, message) = match_loss.unwrap();
        assert!(
            !message.contains("edited") && !message.contains("changed"),
            "{label}: message must not assume source was edited: {message}"
        );
        assert!(
            !losses.iter().any(
                |(code, msg)| *code == StepLossCode::PmiPresentationTextConflict
                    && msg.contains(dim_id)
                    && msg.contains(pres_id)
            ),
            "{label}: stroke-only presentation must not be flagged as text conflict: {losses:#?}"
        );

        let redecoded = decode_source(step_text);
        find_linked_dimension_nominal(redecoded.ir(), expected_nominal);
    }
}

#[test]
fn explicit_text_control_stays_clean_across_camera_edits_and_flags_value_conflicts() {
    let dim_id = PmiId::mint("test:pmi:dimension#1").expect("dim id");
    let make_pres = |text: &str, placement: Placement| {
        let mut pres =
            Presentation::new(Some(text.to_owned()), Some(placement), vec![dim_id.clone()]);
        pres.form = Some(PresentationForm::Dimension(DimensionDisplay::new()));
        pres
    };

    // Matching explicit text `35.000` for nominal `35.0` is clean.
    let (ir, _, _) = cube_with_dimension(
        PmiDimensionKind::Size,
        35.0,
        PmiQuantity::Length,
        make_pres("35.000", plane_at(0.0, 0.0, 10.0)),
    );
    let (_, report) = write_ap242_e2(&ir);
    assert_eq!(verification_losses(&report), []);

    // A plane / camera-frame-only change leaves the consistent label clean.
    let moved_plane = Transform::affine([
        [0.0, -1.0, 0.0, 25.0],
        [1.0, 0.0, 0.0, -15.0],
        [0.0, 0.0, 1.0, 40.0],
    ])
    .expect("rotated plane");
    let (moved_ir, _, _) = cube_with_dimension(
        PmiDimensionKind::Size,
        35.0,
        PmiQuantity::Length,
        make_pres(
            "35.000",
            Placement::Plane {
                plane: moved_plane,
                at: None,
                rotation: Angle::new(0.5),
            },
        ),
    );
    let (_, moved_report) = write_ap242_e2(&moved_ir);
    assert_eq!(verification_losses(&moved_report), []);

    // Editing the nominal from `35.0` to `35.125` while text stays `35.000`
    // must never silently bless the text; retain association and report conflict.
    let (edited_ir, dim_str, pres_str) = cube_with_dimension(
        PmiDimensionKind::Size,
        35.125,
        PmiQuantity::Length,
        make_pres("35.000", plane_at(0.0, 0.0, 10.0)),
    );
    let (step_text, edited_report) = write_ap242_e2(&edited_ir);
    let losses = verification_losses(&edited_report);
    assert_eq!(losses.len(), 1, "{losses:#?}");
    assert_eq!(losses[0].0, StepLossCode::PmiPresentationTextConflict);
    assert!(losses[0].1.contains(&dim_str), "{}", losses[0].1);
    assert!(losses[0].1.contains(&pres_str), "{}", losses[0].1);
    assert!(losses[0].1.contains("35.000"), "{}", losses[0].1);
    assert!(losses[0].1.contains("35.125"), "{}", losses[0].1);

    let redecoded = decode_source(step_text);
    find_linked_dimension_nominal(redecoded.ir(), 35.125);
}

#[test]
fn synthetic_stroke_only_presentation_is_unchecked_without_assuming_edit() {
    let dim_id = PmiId::mint("test:pmi:dimension#1").expect("dim id");
    let curve = stroke_curve("test:pmi:curve#1");
    let mut pres = Presentation::new(None, Some(plane_at(0.0, 0.0, 5.0)), vec![dim_id]);
    pres.curves.push(curve.id.clone());

    for nominal in [35.0, 35.125] {
        let (mut ir, dim_str, pres_str) = cube_with_dimension(
            PmiDimensionKind::Size,
            nominal,
            PmiQuantity::Length,
            pres.clone(),
        );
        ir.geometry.curves.push(curve.clone());
        let (step_text, report) = write_ap242_e2(&ir);
        let losses = verification_losses(&report);
        assert_eq!(losses.len(), 1, "{losses:#?}");
        assert_eq!(losses[0].0, StepLossCode::PmiPresentationUnchecked);
        assert!(losses[0].1.contains(&dim_str), "{}", losses[0].1);
        assert!(losses[0].1.contains(&pres_str), "{}", losses[0].1);
        assert!(
            !losses[0].1.contains("edited") && !losses[0].1.contains("changed"),
            "must not assume source was edited: {}",
            losses[0].1
        );
        let redecoded = decode_source(step_text);
        find_linked_dimension_nominal(redecoded.ir(), nominal);
    }
}

#[test]
fn unit_equivalence_prefixes_and_fail_closed_text_behave_explicitly() {
    let dim_id = PmiId::mint("test:pmi:dimension#1").expect("dim id");
    let check = |kind: PmiDimensionKind, nominal: f64, quantity: PmiQuantity, text: &str| {
        let pres = Presentation::new(
            Some(text.to_owned()),
            Some(plane_at(0.0, 0.0, 5.0)),
            vec![dim_id.clone()],
        );
        let (ir, _, _) = cube_with_dimension(kind, nominal, quantity, pres);
        let (_, report) = write_ap242_e2(&ir);
        verification_losses(&report)
            .into_iter()
            .map(|(code, _)| code)
            .collect::<Vec<_>>()
    };

    assert_eq!(
        check(PmiDimensionKind::Diameter, 8.0, PmiQuantity::Length, "Ø8.0"),
        []
    );
    assert_eq!(
        check(PmiDimensionKind::Radius, 5.0, PmiQuantity::Length, "R5.0"),
        []
    );
    assert_eq!(
        check(PmiDimensionKind::Size, 25.4, PmiQuantity::Length, "1.0 in"),
        []
    );
    assert_eq!(
        check(
            PmiDimensionKind::AngularSize,
            std::f64::consts::FRAC_PI_2,
            PmiQuantity::Angle,
            "90°"
        ),
        []
    );
    assert_eq!(
        check(
            PmiDimensionKind::Size,
            35.0,
            PmiQuantity::Length,
            "35 ± 0.1"
        ),
        [StepLossCode::PmiPresentationUnchecked]
    );
    assert_eq!(
        check(
            PmiDimensionKind::Size,
            35.0,
            PmiQuantity::Length,
            "SEE NOTE"
        ),
        [StepLossCode::PmiPresentationUnchecked]
    );
    assert_eq!(
        check(PmiDimensionKind::Diameter, 8.0, PmiQuantity::Length, "R8.0"),
        [StepLossCode::PmiPresentationUnchecked]
    );
    assert_eq!(
        check(
            PmiDimensionKind::Size,
            35.0,
            PmiQuantity::Length,
            "35.0 deg"
        ),
        [StepLossCode::PmiPresentationUnchecked]
    );
    assert_eq!(
        check(
            PmiDimensionKind::Size,
            35.125,
            PmiQuantity::Length,
            "35.000"
        ),
        [StepLossCode::PmiPresentationTextConflict]
    );
}

#[test]
fn unplaced_text_fails_closed_when_matching_and_flags_conflict_when_disagreeing() {
    let dim_id = PmiId::mint("test:pmi:dimension#1").expect("dim id");
    let curve = stroke_curve("test:pmi:curve#1");

    for (nominal, text, expected) in [
        (35.0, "35.000", StepLossCode::PmiPresentationUnchecked),
        (35.125, "35.000", StepLossCode::PmiPresentationTextConflict),
    ] {
        let mut pres = Presentation::new(Some(text.to_owned()), None, vec![dim_id.clone()]);
        pres.curves.push(curve.id.clone());
        let (mut ir, dim_str, pres_str) =
            cube_with_dimension(PmiDimensionKind::Size, nominal, PmiQuantity::Length, pres);
        ir.geometry.curves.push(curve.clone());
        let (_, report) = write_ap242_e2(&ir);
        let losses = verification_losses(&report);
        assert_eq!(losses.len(), 1, "{losses:#?}");
        assert_eq!(losses[0].0, expected);
        assert!(losses[0].1.contains(&dim_str), "{}", losses[0].1);
        assert!(losses[0].1.contains(&pres_str), "{}", losses[0].1);
    }
}
