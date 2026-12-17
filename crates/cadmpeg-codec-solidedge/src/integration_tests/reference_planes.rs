// SPDX-License-Identifier: Apache-2.0
use super::*;

#[test]
fn user_reference_plane_is_a_valid_datum() {
    use cadmpeg_ir::design::{feature::FeatureOperation, ops::datum::DatumElement};
    let bytes = test_support::reference_plane_document([0.0, 0.0, 1.0], 526);
    let result = SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let feature = result
        .ir()
        .design
        .features
        .iter()
        .find(|f| f.id == crate::features::feature_id(20))
        .unwrap();
    let FeatureOperation::Datum(datum) = &feature.definition.operation else {
        panic!("expected datum")
    };
    let DatumElement::Plane(plane) = &datum.element else {
        panic!("expected plane")
    };
    assert_eq!(plane.resolved.as_ref().unwrap().origin.get().x, 25.0);
    assert_eq!(datum.native_options.len(), 4);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "feature.plane-construction-assumed"));
    let mut ir = result.ir().clone();
    ir.source = None;
    let report = cadmpeg_ir::validate::validate_neutral(&ir).unwrap();
    assert!(
        !report
            .findings
            .iter()
            .any(|f| f.severity >= cadmpeg_ir::report::Severity::Error),
        "{:?}",
        report.findings
    );
}

#[test]
fn invalid_reference_planes_stay_native() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    for (normal, length) in [
        ([0.0, 0.0, 2.0], 526),
        ([0.0, 0.0, 1.0], 40),
        ([f64::NAN, 0.0, 1.0], 526),
    ] {
        let bytes = test_support::reference_plane_document(normal, length);
        let result = SolidEdgeCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .unwrap();
        let feature = result
            .ir()
            .design
            .features
            .iter()
            .find(|f| f.id == crate::features::feature_id(20))
            .unwrap();
        assert!(matches!(
            feature.definition.operation,
            FeatureOperation::Native { .. }
        ));
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code.local_code() == "feature.plane-unread"));
    }
}

#[test]
fn plane_without_construction_slots_charges_unread_slots() {
    use cadmpeg_ir::design::{feature::FeatureOperation, ops::datum::DatumElement};
    let bytes = test_support::reference_plane_document([0.0, 0.0, 1.0], 61);
    let result = SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let feature = result
        .ir()
        .design
        .features
        .iter()
        .find(|f| f.id == crate::features::feature_id(20))
        .unwrap();
    let FeatureOperation::Datum(datum) = &feature.definition.operation else {
        panic!("expected datum")
    };
    assert!(matches!(datum.element, DatumElement::Plane(_)));
    assert!(datum.native_options.is_empty());
    assert_eq!(
        feature.unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "feature.plane-unread"));
}
