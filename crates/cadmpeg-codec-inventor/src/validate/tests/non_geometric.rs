// SPDX-License-Identifier: Apache-2.0

use super::{empty_data, TestResult};
use crate::pmdc::PmDcReference;
use cadmpeg_core::serde_erase::json;

#[test]
fn a_polygon_control_relation_with_two_different_vertices_still_requires_resolution() -> TestResult
{
    let null_reference = PmDcReference::from_packed(0);
    let other_reference = PmDcReference::from_packed(0x8000_0002);
    // (second vertex reference, whether its target record exists, expected finding)
    for (second, target_exists, expect_finding) in [
        (null_reference, false, false),
        (other_reference, true, false),
        (other_reference, false, true),
    ] {
        let mut wire = json::to_value(crate::test_support::sketch_curves::spline_midpoint())?;
        wire["header"]["content"]["context"] = cadmpeg_core::json!(null_reference);
        wire["header"]["group"] = cadmpeg_core::json!(null_reference);
        wire["kind"] = cadmpeg_core::json!({"form": "polygon_control", "value": 7,
            "reference": null_reference, "vertex": [null_reference, second],
            "position": [0.0, 0.0], "flags": "000001"});
        wire["type_id"] = cadmpeg_core::json!("845c3bbfd2112ae960004bb38932edb0");
        let source: crate::sketch::PmDcSketchConstraint = json::from_value(wire)?;
        let token = source.identity.segment_token.as_str().to_owned();
        let own = source.identity.record_ordinal;
        let type_id = source.identity.type_id.as_str().to_owned();
        let mut data = empty_data();
        data.pm_dc_sketch_constraints.push(source);
        let ordinals = if target_exists {
            vec![own, 1]
        } else {
            vec![own]
        };
        for ordinal in ordinals {
            data.records.push(json::from_value(cadmpeg_core::json!({
                "id": format!("inventor:rse:record#{token}-{ordinal}"),
                "token": token, "ordinal": ordinal, "selector": 0, "type_index": 0,
                "type_id": type_id,
                "payload_offset": 0, "payload_len": 0, "payload_sha256": "",
                "trailing_payload_len": 0, "trailer_len": 0, "trailer_sha256": ""
            }))?);
        }
        let mut findings = Vec::new();
        super::super::validate_sketches(
            &data,
            &super::super::StoredTypes::new(&data.records),
            &mut findings,
        );
        assert_eq!(!findings.is_empty(), expect_finding, "{findings:?}");
        assert!(
            findings
                .iter()
                .all(|finding| !finding.message.contains("two different vertex points")),
            "{findings:?}"
        );
    }
    Ok(())
}
