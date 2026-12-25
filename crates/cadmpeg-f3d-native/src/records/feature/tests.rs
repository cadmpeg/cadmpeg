// SPDX-License-Identifier: Apache-2.0

use crate::bytes::test_support::assert_wire_preserved;
use cadmpeg_core::serde_erase::json as json_wire;

use super::scope::{DesignFeatureKind, DesignParameterScope};

fn empty_scope(kind: DesignFeatureKind) -> serde_json::Value {
    json_wire::to_value(DesignParameterScope::try_empty("scope", kind, 1).unwrap())
        .expect("serialize scope")
}

#[test]
fn absent_flattened_scope_payloads_preserve_the_wire() {
    for kind in [
        DesignFeatureKind::Extrude,
        DesignFeatureKind::CoilPrimitive,
        DesignFeatureKind::BaseFlange,
        DesignFeatureKind::Loft,
        DesignFeatureKind::Sweep,
        DesignFeatureKind::WorkPlane,
        DesignFeatureKind::JointOrigin,
        DesignFeatureKind::Sketch,
    ] {
        let scope = DesignParameterScope::try_empty("scope", kind, 1).unwrap();
        let wire = json_wire::to_string(&scope).expect("serialize scope");
        assert_wire_preserved::<DesignParameterScope>(&wire);
    }
}

#[test]
fn thread_nominal_size_preserves_spelling_and_derives_numeric_wire_value() {
    let wire = |text: &str, number: &str| {
        format!("{{\"form\":\"standard\",\"class\":\"6g\",\"designation_offset\":38,\"designation\":\"M1\",\"nominal_size_text\":\"{text}\",\"nominal_size\":{number},\"profile\":\"ISO Metric profile\",\"major_diameter\":1.0,\"minor_diameter\":0.5,\"pitch\":0.1,\"pitch_diameter\":0.75,\"modeled\":false,\"angle\":60.0,\"face_group_record_indices\":[10]}}")
    };
    for (text, number) in [
        ("1.0", "1.0"),
        ("+1.00", "1.0"),
        ("1.25e1", "12.5"),
        ("0.125", "0.125"),
    ] {
        let json = wire(text, number);
        let thread: crate::records::feature::thread::DesignThreadConstruction =
            assert_wire_preserved(&json);
        assert_eq!(thread.nominal_size.text(), text);
    }
    for text in ["", "-", "0", "-0.0", "-1", "NaN", "inf", "1e9999"] {
        let error =
            serde_json::from_str::<crate::records::feature::thread::DesignThreadConstruction>(
                &wire(text, "1.0"),
            )
            .expect_err("invalid nominal-size spelling");
        assert!(error.to_string().contains("nominal_size_text"));
    }
    let error = serde_json::from_str::<crate::records::feature::thread::DesignThreadConstruction>(
        &wire("1.0", "2.0"),
    )
    .expect_err("derived nominal size");
    assert!(error.to_string().contains("nominal_size"));
    assert!(error.to_string().contains("nominal_size_text"));
    let compact = wire("1.0", "1.0").replace("\"standard\"", "\"compact\"");
    for index in [1, u32::MAX] {
        let json = compact.replace("\"face_group_record_indices\"", &format!("\"trailing_reference_record_index\":{index},\"trailing_reference_offset\":100,\"face_group_record_indices\""));
        assert_wire_preserved::<crate::records::feature::thread::DesignThreadConstruction>(&json);
    }
    let invalid = compact.replace("\"face_group_record_indices\"", "\"trailing_reference_record_index\":0,\"trailing_reference_offset\":100,\"face_group_record_indices\"");
    let error =
        serde_json::from_str::<crate::records::feature::thread::DesignThreadConstruction>(&invalid)
            .expect_err("nonzero compact trailer reference");
    assert!(error
        .to_string()
        .contains("trailing_reference_record_index"));
}

mod chamfer_sets;
mod fillet_law;
mod fillet_sets;

mod revolve_targets;

#[test]
fn required_surface_operations_reject_absence() {
    for (kind, field) in [
        (DesignFeatureKind::SurfaceStitch, "surface_stitch_operation"),
        (DesignFeatureKind::SurfaceRuled, "ruled_surface_operation"),
    ] {
        assert!(super::scope::DesignScopePayload::try_from(kind.clone()).is_err());
        let mut wire = empty_scope(DesignFeatureKind::Sketch);
        wire["kind"] = cadmpeg_core::json!(kind.as_str());
        let error = json_wire::from_value::<DesignParameterScope>(wire).unwrap_err();
        assert!(error.to_string().contains(field));
    }
}

mod three_point_planes;

mod thread_wire;
mod work_points;
