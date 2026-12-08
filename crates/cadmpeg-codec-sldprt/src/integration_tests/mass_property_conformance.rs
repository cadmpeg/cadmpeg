// SPDX-License-Identifier: Apache-2.0
//! Saved mass properties compare at their serialized precision.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::declared_measures::{
    DeclaredMeasure, DeclaredQuantity, DeclaredTarget, MeasureBasis,
};
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::CadIr;
use cadmpeg_measure::{MeasureInput, MeasureOptions, Measurer, Selection};

use crate::test_support::nist::{ftc_06, ftc_08};

const EPS_MASS_PROPERTY: f64 = 1.0e-8;

fn findings(ir: &CadIr) -> Vec<Finding> {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let findings = cadmpeg_measure::declared_findings(&ctx, ir, MeasureOptions::default())
        .expect("measure declarations");
    ctx.finish_session().expect("measurement session");
    assert!(findings
        .iter()
        .all(|finding| finding.check == Check::DeclaredMeasure));
    findings
}

fn assert_volume_unavailable_for_orientation(ir: &CadIr, body: &cadmpeg_ir::ids::BodyId) {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).expect("context");
    let input = MeasureInput {
        ir,
        fidelity: None,
        geometry_transferred: true,
    };
    let report = Measurer::new(input, MeasureOptions::default())
        .measure(
            &ctx,
            &Selection {
                bodies: vec![body.clone()],
                ..Selection::default()
            },
        )
        .expect("measure active body");
    let volume = report
        .bodies()
        .iter()
        .find(|row| row.body() == body.as_str())
        .expect("active body measure")
        .volume()
        .as_ref()
        .expect("volume quantity");
    assert_eq!(
        volume
            .unavailable()
            .expect("orientation-ambiguous volume")
            .reason()
            .code(),
        "volume.orientation-unverified"
    );
    ctx.finish_session().expect("measurement session");
}

fn assert_close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual} differs from {expected} by more than {tolerance}"
    );
}

fn assert_active_body_target(ir: &CadIr, measure: &DeclaredMeasure) {
    let scope = &ir.design.scopes[0];
    let mut active = ir
        .design
        .configurations
        .iter()
        .filter(|config| Some(&config.id) == scope.active_configuration.as_ref());
    let configuration = active.next().expect("active configuration");
    assert!(active.next().is_none(), "one active configuration");
    let native = crate::test_support::native::sldprt_native(ir);
    let record = native
        .feature_histories
        .iter()
        .flat_map(|history| &history.configurations)
        .find(|record| {
            configuration
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                == Some(record.id.as_str())
        })
        .expect("native configuration");
    assert!(
        record.partition_index().is_some(),
        "configuration source index"
    );
    let [body] = ir.geometry.bodies.as_slice() else {
        panic!("one current body")
    };
    let definition = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.id == scope.definition)
        .unwrap();
    assert_eq!(definition.bodies.as_slice(), std::slice::from_ref(&body.id));
    assert_eq!(
        measure.target,
        DeclaredTarget::Bodies {
            bodies: vec![body.id.clone()]
        }
    );
}

fn assert_volume(measure: &DeclaredMeasure, value: f64, precision: f64) {
    let DeclaredQuantity::Volume { value: actual } = &measure.quantity else {
        panic!("volume declaration")
    };
    assert_close(actual.get(), value, EPS_MASS_PROPERTY);
    assert_close(
        measure.precision.expect("source precision").get(),
        precision,
        EPS_MASS_PROPERTY,
    );
}

fn assert_area(measure: &DeclaredMeasure, value: f64, precision: f64) {
    let DeclaredQuantity::SolidArea { value: actual } = &measure.quantity else {
        panic!("solid-area declaration")
    };
    assert_close(actual.get(), value, EPS_MASS_PROPERTY);
    assert_close(
        measure.precision.expect("source precision").get(),
        precision,
        EPS_MASS_PROPERTY,
    );
}

#[test]
fn ftc_08_saved_mass_properties_agree_with_active_body_at_six_decimal_precision() {
    let result = ftc_08();
    let ir = result.ir();
    assert_eq!(ir.model.declared_measures.len(), 2);
    let volume = ir
        .model
        .declared_measures
        .iter()
        .find(|measure| measure.id.as_str().ends_with("-volume"))
        .expect("saved volume");
    let area = ir
        .model
        .declared_measures
        .iter()
        .find(|measure| measure.id.as_str().ends_with("-area"))
        .expect("saved area");
    assert_active_body_target(ir, volume);
    assert_active_body_target(ir, area);
    assert_eq!(volume.basis, Some(MeasureBasis::Cache));
    assert_eq!(area.basis, Some(MeasureBasis::Cache));
    assert_volume(volume, 504_000.0, 500.0);
    assert_area(area, 191_706.0, 0.5);
    assert!(findings(ir).is_empty());
}

#[test]
fn ftc_06_saved_area_mismatch_warns_while_orientation_keeps_volume_uncompared() {
    let result = ftc_06();
    let ir = result.ir();
    assert_eq!(ir.model.declared_measures.len(), 2);
    let volume = ir
        .model
        .declared_measures
        .iter()
        .find(|measure| measure.id.as_str().ends_with("-volume"))
        .expect("saved volume");
    let area = ir
        .model
        .declared_measures
        .iter()
        .find(|measure| measure.id.as_str().ends_with("-area"))
        .expect("saved area");
    assert_active_body_target(ir, volume);
    assert_active_body_target(ir, area);
    assert_eq!(volume.basis, Some(MeasureBasis::Cache));
    assert_eq!(area.basis, Some(MeasureBasis::Cache));
    assert_volume(volume, 3_325_000.0, 500.0);
    assert_area(area, 282_664.0, 0.5);
    let DeclaredTarget::Bodies { bodies } = &volume.target else {
        panic!("active body target")
    };
    assert_volume_unavailable_for_orientation(ir, &bodies[0]);

    let findings = findings(ir);
    let area_finding = findings
        .iter()
        .find(|finding| finding.entity.as_deref() == Some(area.id.as_str()))
        .expect("stale area finding");
    assert_eq!(area_finding.severity, Severity::Warning);
    let volume_finding = findings
        .iter()
        .find(|finding| finding.entity.as_deref() == Some(volume.id.as_str()))
        .expect("unresolved volume finding");
    assert_eq!(volume_finding.severity, Severity::Warning);
}
