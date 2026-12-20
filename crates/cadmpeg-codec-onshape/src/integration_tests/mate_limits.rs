// SPDX-License-Identifier: Apache-2.0
//! The work bound and the diagnostic aggregation of assembly mate projection.
use crate::test_support::{assembly::*, read_bytes, Charge, Report};
use cadmpeg_core::json;
use serde_json::Value;
use std::path::Path;

/// The row limit that bounds expanded mate and parameter work.
const ROWS: usize = 10_000;
/// The mate diagnostics kept for one assembly level.
const NOTES_PER_LEVEL: usize = 16;

fn decode(definition: Value) -> Report {
    let mut report = Report::default();
    read_bytes(
        Path::new("synthetic.onshape-bundle"),
        &bundle(definition),
        &mut report,
    )
    .unwrap();
    report
}

fn count(report: &Report, code: &str) -> usize {
    report
        .losses()
        .iter()
        .filter(|loss| loss.states(code, Charge::Note))
        .count()
}

fn unsupported_features(count: usize) -> Value {
    json!((0..count)
        .map(|ordinal| json!({"id":format!("gear-{ordinal}"),"featureType":"gearRelation"}))
        .collect::<Vec<_>>())
}

/// A root assembly with two placed instances of one sub-assembly, each
/// instance expanding the `features` of that sub-assembly.
fn two_instances(features: Value) -> Value {
    let mut definition = nested();
    definition["rootAssembly"]["instances"] = json!([]);
    definition["rootAssembly"]["occurrences"] = json!([]);
    for sub in ["sub-a", "sub-b"] {
        definition["rootAssembly"]["instances"].as_array_mut().unwrap().push(json!({"id":sub,"name":sub,"type":"Assembly","documentId":"document","elementId":"nested","configuration":"default"}));
        for path in [
            vec![sub.to_owned()],
            vec![sub.to_owned(), "first".into()],
            vec![sub.to_owned(), "second".into()],
        ] {
            definition["rootAssembly"]["occurrences"]
                .as_array_mut()
                .unwrap()
                .push(json!({"path":path,"transform":placement(0.,0.)}));
        }
    }
    definition["subAssemblies"][0]["features"] = features;
    definition
}

#[test]
fn work_within_the_row_limit_charges_no_work_limit() {
    let report = decode(two_instances(unsupported_features(ROWS / 2)));
    assert_eq!(count(&report, "onshape/assembly.mate-work-limited"), 0);
}

#[test]
fn work_beyond_the_row_limit_charges_one_work_limit() {
    let report = decode(two_instances(unsupported_features(ROWS * 3 / 5)));
    assert_eq!(count(&report, "onshape/assembly.mate-work-limited"), 1);
}

#[test]
fn diagnostics_beyond_the_level_cap_charge_one_aggregate() {
    let extra = 24;
    let mut definition = definition();
    definition["rootAssembly"]["features"] = unsupported_features(NOTES_PER_LEVEL + extra);
    let report = decode(definition);
    assert_eq!(
        count(&report, "onshape/assembly.feature-unsupported"),
        NOTES_PER_LEVEL
    );
    assert_eq!(
        count(&report, "onshape/assembly.mate-diagnostics-aggregated"),
        1
    );
    assert!(report.losses().iter().any(|loss| loss
        .detail
        .starts_with(&format!("{extra} additional mate diagnostics"))));
}

#[test]
fn diagnostics_within_the_level_cap_charge_no_aggregate() {
    let mut definition = definition();
    definition["rootAssembly"]["features"] = unsupported_features(NOTES_PER_LEVEL);
    let report = decode(definition);
    assert_eq!(
        count(&report, "onshape/assembly.feature-unsupported"),
        NOTES_PER_LEVEL
    );
    assert_eq!(
        count(&report, "onshape/assembly.mate-diagnostics-aggregated"),
        0
    );
}
