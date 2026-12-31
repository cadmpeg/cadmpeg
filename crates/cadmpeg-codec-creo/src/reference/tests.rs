// SPDX-License-Identifier: Apache-2.0
use cadmpeg_test_support::{wire, EditableDecodeResult};

use crate::test_support::assert_annotation;
use crate::test_support::build_prt;
use cadmpeg_ir::geometry::SolvedCurveGeometry;

use cadmpeg_ir::Exactness;

use crate::container::{self};

use super::{conic_local_system, line3d_fields, ConicType, ReferenceConic, ReferenceEllipse};
use crate::scalar::ScalarCache;
use cadmpeg_ir::scalar::{PositiveLength, PositiveReal};

#[test]
fn diameter_arc_center_uses_finite_midpoint_for_large_endpoints() {
    let first = f64::MAX * 0.75;
    let second = f64::from_bits(first.to_bits() + 2);
    let radius = (second - first) * 0.5;
    let mut body = Vec::new();
    for value in [radius, first, 0.0, 0.0, second, 0.0, 0.0] {
        body.push(0xed);
        body.extend_from_slice(&value.to_be_bytes());
    }

    let circle = super::arc_z_fields(&body, &ScalarCache::from_section(&body), 7)
        .expect("diameter-compressed circle");
    assert_eq!(
        <[f64; 3]>::from(circle.center().get()),
        [f64::midpoint(first, second), 0.0, 0.0]
    );
    assert!(!circle.center_stored());
}

#[test]
fn decodes_named_conic_fields_without_classifying_the_conic() {
    let local_body = b"\x18\xe4\x0f\xe4\x18\xe5\x0f\x18\xe6";
    assert!(conic_local_system(local_body, &ScalarCache::from_section(local_body)).is_some());
    let payload = b"ent_list(conic)\0\
            \xe0\x01id\0\x2a\xe0\x01type\0\x1e\
            \xe0\x00gen_info\0\xe2\xf7\x13\x02\x48\x10\x00\xeb\x10\x00\x00\x00\x00\
            \xe0\x01flip\0\x01\
            \xe0\x02end1\0\xf8\x03\xe4\x0f\x0f\
            \xe0\x02end2\0\xf8\x03\x43\xf0\x00\x0f\x0f\
            \xe0\x02t0\0\x0f\xe0\x02t1\0\x11\
            \xe0\x02c1\0\x43\xf0\x00\xe0\x02c2\0\xe4\
            \xe0\x02local_sys\0\xf9\x04\x03\x18\xe4\x0f\xe4\x18\xe5\x0f\x18\xe6\
            \xf2\xf7\x0e\xe3";

    let decoded = super::named_conics(payload);
    let [Ok(conic)] = decoded.as_slice() else {
        panic!("one conic");
    };
    assert_eq!(conic.entity_id, 42);
    assert_eq!(conic.type_id, ConicType::Ellipse);
    assert_eq!(conic.flip, 1);
    assert_eq!(<[f64; 3]>::from(conic.start.get()), [1.0, 0.0, 0.0]);
    assert_eq!(<[f64; 3]>::from(conic.end.get()), [-1.0, 0.0, 0.0]);
    assert_eq!(
        conic
            .parameter_start
            .map(cadmpeg_ir::scalar::FiniteReal::get),
        Some(0.0)
    );
    assert_eq!(
        conic.parameter_end.map(cadmpeg_ir::scalar::FiniteReal::get),
        Some(std::f64::consts::PI)
    );
    assert_eq!(
        [conic.coefficient_1.get(), conic.coefficient_2.get()],
        [-1.0, 1.0]
    );
    assert_eq!(
        conic
            .local_system
            .map(cadmpeg_ir::scalar::FiniteVector::get),
        Some([0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0])
    );
}

#[test]
fn named_conic_local_system_ignores_a_terminator_inside_an_ieee_coordinate() {
    let payload = b"ent_list(conic)\0\
            \xe0\x01id\0\x2a\xe0\x01type\0\x1e\xe0\x01flip\0\x01\
            \xe0\x02end1\0\xf8\x03\xe4\x0f\x0f\
            \xe0\x02end2\0\xf8\x03\x43\xf0\x00\x0f\x0f\
            \xe0\x02c1\0\x43\xf0\x00\xe0\x02c2\0\xe4\
            \xe0\x02local_sys\0\xf9\x04\x03\
            \x32\xf2\xf7\0\0\0\0\0\x0f\x0f\x0f\x0f\x0f\x0f\x0f\x0f\x0f\x0f\x0f\
            \xf2\xf7\x0e\xe3";

    let decoded = super::named_conics(payload);
    let [Ok(conic)] = decoded.as_slice() else {
        panic!("one conic")
    };
    assert!(conic.local_system.is_some());
    assert!(conic.body.ends_with(&[0x0f; 11]));
}

#[test]
fn derives_ellipse_from_orthonormal_frame_and_non_antipodal_endpoints() {
    let conic = ReferenceConic {
        entity_id: 7,
        type_id: ConicType::Ellipse,
        flip: 1,
        start: cadmpeg_ir::scalar::FinitePoint3::new([-3.0, 2.0, 4.0].into())
            .expect("finite start"),
        end: cadmpeg_ir::scalar::FinitePoint3::new([2.0, 4.0, 4.0].into()).expect("finite end"),
        parameter_start: None,
        parameter_end: None,
        coefficient_1: cadmpeg_ir::scalar::FiniteReal::new(-5.0).expect("finite coefficient"),
        coefficient_2: cadmpeg_ir::scalar::FiniteReal::new(2.0).expect("finite coefficient"),
        local_system: cadmpeg_ir::scalar::FiniteVector::new([
            1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 2.0, 2.0, 4.0,
        ]),
        body: Vec::new(),
        offset: 10,
    };

    assert_eq!(
        super::ellipse_carrier(&conic),
        Some(
            ReferenceEllipse::try_new(
                7,
                cadmpeg_ir::scalar::FinitePoint3::new(
                    cadmpeg_ir::math::Point3::new(2.0, 2.0, 4.0,)
                )
                .expect("finite center"),
                cadmpeg_ir::scalar::UnitVector3::Z_AXIS,
                cadmpeg_ir::scalar::UnitVector3::X_AXIS.reversed(),
                [
                    PositiveLength::new(5.0).expect("positive radius"),
                    PositiveLength::new(2.0).expect("positive radius")
                ],
                10
            )
            .expect("checked reference geometry")
        )
    );

    let mut invalid = conic.clone();
    let mut invalid_frame = invalid.local_system.expect("complete local system").get();
    invalid_frame[3] = 1.0;
    invalid.local_system = cadmpeg_ir::scalar::FiniteVector::new(invalid_frame);
    assert!(super::ellipse_carrier(&invalid).is_none());

    let diagonal = (100.0_f64 / 29.0).sqrt();
    let ambiguous = ReferenceConic {
        local_system: cadmpeg_ir::scalar::FiniteVector::new([
            1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0,
        ]),
        start: cadmpeg_ir::scalar::FinitePoint3::new([diagonal, diagonal, 0.0].into())
            .expect("finite start"),
        end: cadmpeg_ir::scalar::FinitePoint3::new([-diagonal, -diagonal, 0.0].into())
            .expect("finite end"),
        ..conic
    };
    assert!(super::ellipse_carrier(&ambiguous).is_none());
}

#[test]
fn withholds_line3d_when_endpoint_norm_overflows() {
    let mut body = Vec::new();
    for value in [-f64::MAX, 0.0, 0.0, f64::MAX, 0.0, 0.0, f64::MAX] {
        body.push(0xed);
        body.extend_from_slice(&value.to_be_bytes());
    }
    assert!(line3d_fields(&body, &ScalarCache::from_section(&body)).is_none());
}

#[test]
fn decode_transfers_equation_verified_model_reference_circles() {
    let payload = b"ent_list(arc_z)\0\xe2\x2d\xe3\x2d\x0f\xe2\x01\
        \xe4\xe4\x0f\x0f\x43\xf0\x00\x0f\x0f\xe0\x00ent_list(line3d)\0"
        .to_vec();
    let data = build_prt("c", &[("MdlRefInfo", payload)]);
    let scan = container::scan_bytes_ok(data.clone());
    assert_eq!(scan.references.circles.len(), 1);
    assert_eq!(
        <[f64; 3]>::from(scan.references.circles[0].center().get()),
        [0.0; 3]
    );
    assert_eq!(scan.references.circles[0].radius.get(), 1.0);

    let result = EditableDecodeResult::from(crate::test_support::decode_prt(&data));
    assert!(result.ir().geometry.curves.iter().any(
        |curve| matches!(curve.geometry, cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve))
                if { circle_curve.radius().get() == 1.0 })
    ));
    let circle = result
        .ir()
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id.as_str() == "creo:mdl_ref_info:arc_z#45")
        .expect("canonically identified arc_z");
    assert_eq!(
        circle.source_object.as_ref().unwrap().object_id,
        "MdlRefInfo:arc_z:45"
    );
    let record =
        &result.ir().native.namespace_any("creo").unwrap().arenas()["reference_circles"][0];
    assert_eq!(record.fields().unwrap()["entity_id"], 45);
    assert_eq!(
        record.fields().unwrap()["center_source"],
        "endpoint_midpoint"
    );
    assert_annotation(
        &result.source_fidelity().annotations,
        record.id(),
        "creo:MdlRefInfo",
        cadmpeg_core::decode::u64_from_index(scan.references.circles[0].offset),
        "reference_circle_record",
        Exactness::Derived,
    );
}

#[test]
fn decode_retains_line3d_original_length() {
    let payload = b"ent_list(line3d)\0\x23\xe3\x23\x0d\xe2\x02\x48\x10\x00\
        \x0f\x0f\x0f\xe4\x0f\x0f\xe4"
        .to_vec();
    let data = build_prt("c", &[("MdlRefInfo", payload)]);
    let scan = container::scan_bytes_ok(data.clone());
    let [line] = scan.references.lines.as_slice() else {
        panic!("one line3d");
    };
    assert_eq!(
        line.kind,
        crate::reference::ReferenceLineKind::Line3d {
            entity_id: 35,
            original_length: PositiveReal::new(1.0).expect("positive source length")
        }
    );

    let result = crate::test_support::decode_prt(&data);
    let record = &result.ir().native.namespace_any("creo").unwrap().arenas()["reference_lines"][0];
    assert_eq!(record.fields().unwrap()["family"], "line3d");
    assert_eq!(record.fields().unwrap()["entity_id"], 35);
    assert_eq!(record.fields().unwrap()["original_length"], 1.0);
    let curve = result
        .ir()
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id.as_str() == "creo:mdl_ref_info:line3d#35")
        .expect("canonically identified line3d");
    assert_eq!(
        curve.source_object.as_ref().unwrap().object_id,
        "MdlRefInfo:line3d:35"
    );
}

#[test]
fn decode_disambiguates_repeated_line3d_entity_ids() {
    let payload = b"ent_list(line3d)\0\x23\xe3\x23\x0d\xe2\x02\x48\x10\x00\
        \x0f\x0f\x0f\xe4\x0f\x0f\xe4\
        \x23\xe3\x23\x0d\xe2\x02\x48\x10\x00\
        \x0f\x0f\x0f\x43\xf0\x00\x0f\x0f\xe4"
        .to_vec();
    let result = crate::test_support::decode_section("MdlRefInfo", payload);
    let ids = result
        .ir()
        .geometry
        .curves
        .iter()
        .filter(|curve| {
            curve
                .id
                .as_str()
                .starts_with("creo:mdl_ref_info:line3d#35@")
        })
        .map(|curve| curve.id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(ids.len(), 2);
    assert_ne!(ids[0], ids[1]);
}

#[test]
fn decode_reports_and_retains_invariant_complete_reference_ellipses() {
    let payload = b"ent_list(conic)\0\xf2\xf7\x0e\xe2\x2b\xe3\
        \x2b\x1e\xe2\x02\x48\x10\x00\xeb\x10\x00\x00\x00\x00\x01\
        \xe4\x0f\x0f\x43\xf0\x00\x0f\x0f\x0f\xe4\x43\xf0\x00\xe4\
        \xe4\x0f\x0f\x0f\xe4\x0f\x0f\x0f\xe4\x0f\x0f\x0f\
        \xe2\x2c\xf7\x10\xe3\xe0\x00ent_list(text)\0"
        .to_vec();
    let data = build_prt("c", &[("MdlRefInfo", payload)]);
    let scan = container::scan_bytes_ok(data.clone());
    assert_eq!(scan.references.conics.len(), 1);
    assert_eq!(scan.references.ellipses.len(), 1);

    let result = EditableDecodeResult::from(crate::test_support::decode_prt(&data));
    assert!(result.ir().geometry.curves.iter().any(
        |curve| matches!(curve.geometry, cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse_curve))
                if { (ellipse_curve.major_radius().get() == 1.0) && (ellipse_curve.minor_radius().get() == 1.0) })
    ));
    let record =
        &result.ir().native.namespace_any("creo").unwrap().arenas()["reference_ellipses"][0];
    assert_eq!(record.fields().unwrap()["source_entity_id"], 43);
    assert_eq!(record.fields().unwrap()["major_radius"], 1.0);
    assert_eq!(record.fields().unwrap()["minor_radius"], 1.0);
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_REFERENCE_ELLIPSE_COUNT.as_str()
        ),
        1
    );
    let ellipse = result
        .ir()
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id.as_str() == "creo:mdl_ref_info:conic#43")
        .expect("canonically identified conic");
    assert_eq!(
        ellipse.source_object.as_ref().unwrap().object_id,
        "MdlRefInfo:conic:43"
    );
    assert!(result.report().losses.iter().any(|loss| {
        loss.message
            .contains("Transferred 1 elliptical reference carrier")
    }));
    assert_annotation(
        &result.source_fidelity().annotations,
        record.id(),
        "creo:MdlRefInfo",
        cadmpeg_core::decode::u64_from_index(scan.references.ellipses[0].offset),
        "reference_ellipse_carrier",
        Exactness::Derived,
    );
}

mod carrier_admission;
