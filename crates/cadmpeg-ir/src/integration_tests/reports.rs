// SPDX-License-Identifier: Apache-2.0
use crate::report::{
    decode::{DecodeReport, DecodeTransfer, TransferLedger},
    export::{CensusBasis, EntityCensus, ExportReport},
};
use cadmpeg_core::serde_erase::json;
use std::collections::BTreeMap;

/// A report that names no dialect states its format inside its identity.
#[test]
fn unclassified_reports_serialize_empty_dialect_keys() {
    let decode = DecodeReport::unclassified(
        crate::codec_id!("rhino"),
        DecodeTransfer::at(cadmpeg_core::decode::DecodeDepth::Design, true),
        BTreeMap::new(),
        Vec::new(),
        Vec::new(),
        TransferLedger::default(),
    );
    let rendered = json::to_string(&decode).unwrap();
    assert!(
        rendered.contains("\"identity\":{\"kind\":\"unclassified\",\"format\":\"rhino\"}"),
        "{rendered}"
    );
    assert_eq!(
        serde_json::from_str::<DecodeReport>(&rendered).unwrap(),
        decode
    );

    let export = ExportReport::cadir(
        EntityCensus {
            basis: CensusBasis::TargetRecords,
            counts: BTreeMap::new(),
        },
        crate::report::export::WritePath::Synthesized {
            fidelity: crate::report::export::SynthesisFidelity::NotProvided {},
        },
        Vec::new(),
        Vec::new(),
    );
    let rendered = json::to_string(&export).unwrap();
    assert!(
        rendered.contains("\"identity\":{\"kind\":\"cadir\"}"),
        "{rendered}"
    );
    assert!(!rendered.contains("\"target\""), "{rendered}");
    assert_eq!(
        serde_json::from_str::<ExportReport>(&rendered).unwrap(),
        export
    );
}
