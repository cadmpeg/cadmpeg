// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves of circular patterns: each Compute option, and
//! suppressed instances.

use cadmpeg_core::serde_erase::json;
use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};

use crate::test_support::design_facts::{feature, operation, rows, scalar, wire};
use crate::F3dCodec;

/// The IR as JSON and the loss codes of a corpus file, after checking that
/// the neutral model validates.
fn decoded(bytes: &[u8]) -> (serde_json::Value, Vec<String>) {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation =
        cadmpeg_ir::validate_neutral(result.ir(), result.report().losses.clone()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let mut codes = Vec::new();
    loss_codes(
        &json::to_value(&result.report().losses).expect("serialize the losses"),
        &mut codes,
    );
    assert!(!codes.is_empty(), "the report names loss codes");
    (wire(result.ir()), codes)
}

/// Every `code` string in a serialized loss list.
fn loss_codes(value: &serde_json::Value, codes: &mut Vec<String>) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, value) in map {
                match value.as_str() {
                    Some(code) if key == "code" => codes.push(code.to_owned()),
                    _ => loss_codes(value, codes),
                }
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                loss_codes(item, codes);
            }
        }
        _ => {}
    }
}

/// The symmetric byte of every circular-pattern payload.
fn payload_symmetry(ir: &serde_json::Value) -> Vec<bool> {
    ir["native"]["f3d"]["design_parameter_scopes"]
        .as_array()
        .expect("scopes")
        .iter()
        .filter_map(|scope| scope["circular_pattern_construction"]["symmetric"].as_object())
        .map(|symmetric| symmetric["value"] == true)
        .collect()
}

#[test]
fn every_compute_option_of_a_circular_pattern_reads_its_payload() {
    let files: [(&[u8], f64, bool); 3] = [
        (
            include_bytes!("../../../../corpus/f3d/circular_compute_optimized.f3d"),
            std::f64::consts::TAU,
            false,
        ),
        (
            include_bytes!("../../../../corpus/f3d/circular_compute_identical.f3d"),
            std::f64::consts::TAU,
            false,
        ),
        (
            include_bytes!("../../../../corpus/f3d/circular_symmetric_optimized.f3d"),
            std::f64::consts::FRAC_PI_2,
            true,
        ),
    ];
    for (bytes, angle, symmetric) in files {
        let (ir, codes) = decoded(bytes);
        assert_eq!(payload_symmetry(&ir), [symmetric]);
        assert!(
            !codes
                .iter()
                .any(|code| code == "feature.circular-pattern-distribution-assumed"),
            "{codes:?}"
        );
        // The neutral circular pattern has no symmetric field.
        assert_eq!(
            codes
                .iter()
                .any(|code| code == "feature.circular-pattern-placement-not-transferred"),
            symmetric,
            "{codes:?}"
        );
        let (count, span, stated_symmetric) = angular(&ir, circular_pattern(&ir));
        assert_eq!((count, span, stated_symmetric), (4.0, angle, symmetric));
    }
}

/// The circular pattern of the feature named `C-Pattern1`.
fn circular_pattern(ir: &serde_json::Value) -> &serde_json::Value {
    let pattern = operation(feature(ir, "C-Pattern1"), "pattern");
    assert_eq!(pattern["layout"]["kind"], "circular", "{pattern}");
    pattern
}

/// The count, the total angle and the symmetric state of the angular run of a
/// circular pattern.
fn angular(ir: &serde_json::Value, pattern: &serde_json::Value) -> (f64, f64, bool) {
    let run = &pattern["layout"]["value"]["angular"];
    let spacing = &run["spacing"];
    assert_eq!(spacing["kind"], "span", "{pattern}");
    let symmetric = match run["sides"]["kind"].as_str() {
        Some("one") => false,
        Some("symmetric") => true,
        other => panic!("sides {other:?}"),
    };
    (
        scalar(ir, &spacing["value"]["count"]),
        scalar(ir, &spacing["value"]["span"]),
        symmetric,
    )
}

#[test]
fn a_one_sided_circular_pattern_leaves_out_its_suppressed_instances() {
    // The instances at 180 and 300 degrees of six over a full turn are
    // suppressed.
    let (ir, _) = decoded(include_bytes!(
        "../../../../corpus/f3d/circular_suppressed.f3d"
    ));
    let pattern = circular_pattern(&ir);
    assert_eq!(
        pattern["layout"]["value"]["axis"]["resolved"]["direction"],
        cadmpeg_core::json!({"x": 0.0, "y": 0.0, "z": 1.0})
    );
    assert_eq!(angular(&ir, pattern), (6.0, std::f64::consts::TAU, false));
    let skipped = rows(&pattern["instances"]["value"])
        .iter()
        .map(|instance| {
            assert_eq!(
                instance["change"],
                cadmpeg_core::json!({"kind": "skipped"}),
                "{pattern}"
            );
            instance["index"].clone()
        })
        .collect::<Vec<_>>();
    assert_eq!(
        cadmpeg_core::json!(skipped),
        cadmpeg_core::json!([[3], [5]])
    );
}

#[test]
fn a_symmetric_circular_pattern_keeps_and_charges_its_suppressed_instances() {
    let (ir, codes) = decoded(include_bytes!(
        "../../../../corpus/f3d/circular_suppressed_symmetric.f3d"
    ));
    let suppressed = ir["native"]["f3d"]["design_parameter_scopes"]
        .as_array()
        .expect("scopes")
        .iter()
        .find_map(|scope| scope["circular_pattern_construction"]["suppressed"]["value"].as_array())
        .expect("suppressed keys");
    assert_eq!(
        suppressed,
        &[cadmpeg_core::json!(2), cadmpeg_core::json!(5)]
    );
    let pattern = circular_pattern(&ir);
    let (count, _, symmetric) = angular(&ir, pattern);
    assert_eq!((count, symmetric), (5.0, true), "{pattern}");
    assert_eq!(
        pattern["instances"],
        cadmpeg_core::json!({"kind": "implicit", "value": []})
    );
    assert_eq!(feature(&ir, "C-Pattern1")["unstated"], "members");
    for code in [
        "feature.circular-pattern-placement-not-transferred",
        "feature.circular-pattern-suppression-not-transferred",
    ] {
        assert!(codes.iter().any(|found| found == code), "{codes:?}");
    }
}
