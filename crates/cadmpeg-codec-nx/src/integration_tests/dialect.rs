// SPDX-License-Identifier: Apache-2.0
//! Dialect identification across the crate facade.
//!
//! The unit tests beside `NxDialect` pin classification against a hand-built
//! container. These pin that the real dispatch reaches the reports: that
//! `Codec::inspect` and `Codec::decode` carry exactly one match naming `nx`,
//! that the id agrees with the container parser that actually ran, and that
//! `SourceMeta` mirrors the same primary layer. Embedded kernel matches can
//! accompany it.

use crate::test_support::test_prt::prt_with_indexed_om_section;
use crate::test_support::test_prt::single_part_prt;
use std::io::Cursor;

use cadmpeg_core::decode::InspectOptions;
use cadmpeg_core::dialect::{Admission, DialectLayers, DialectMatch};
use cadmpeg_ir::codec::{Codec, DecodeOptions};

use super::decode;
use crate::test_support::test_cfb::legacy_cfb_with_ug_part;
use crate::NxCodec;

/// The one match naming the reporting format.
fn primary(dialects: Option<&DialectLayers>) -> &DialectMatch {
    let layers = dialects.expect("NX reports dialect layers");
    assert_eq!(
        layers
            .iter()
            .filter(|matched| matched.format() == "nx")
            .count(),
        1,
        "NX reports exactly one host layer"
    );
    layers.primary()
}

fn inspect(bytes: Vec<u8>) -> cadmpeg_ir::ContainerSummary {
    NxCodec
        .inspect(&mut Cursor::new(bytes), &InspectOptions::default())
        .expect("synthesized NX part should inspect")
}

#[test]
fn the_modern_container_reports_the_splmsstr_row_at_inspect_and_decode() {
    let summary = inspect(prt_with_indexed_om_section());
    let matched = primary(summary.dialects());
    assert_eq!(matched.dialect().as_str(), "nx:splmsstr");
    assert_eq!(matched.admission(), &Admission::Admitted);
    assert_eq!(matched.declared()["splmsstr_version"], "6");
    assert!(!matched.declared().contains_key("ugii_version"));
    assert_eq!(matched.declared().len(), 1);
    // The summary's container kind and its dialect id come from one enum.
    assert_eq!(summary.container_kind, "splmsstr");

    let result = decode(prt_with_indexed_om_section());
    assert_eq!(primary(result.report().dialects()), matched);
}

#[test]
fn the_legacy_container_reports_the_cfb_row_at_inspect_and_decode() {
    let summary = inspect(legacy_cfb_with_ug_part());
    let matched = primary(summary.dialects());
    assert_eq!(matched.dialect().as_str(), "nx:legacy-cfb");
    assert_eq!(matched.admission(), &Admission::Admitted);
    assert!(matched.declared().contains_key("ugii_version"));
    assert!(!matched.declared().contains_key("splmsstr_version"));
    assert_eq!(matched.declared().len(), 1);
    assert_eq!(summary.container_kind, "cfb");

    let result = decode(legacy_cfb_with_ug_part());
    assert_eq!(primary(result.report().dialects()), matched);
}

#[test]
fn source_meta_mirrors_the_primary_layer_on_every_decode_path() {
    for bytes in [prt_with_indexed_om_section(), legacy_cfb_with_ug_part()] {
        for options in [
            DecodeOptions::default(),
            DecodeOptions {
                demand: cadmpeg_core::decode::DecodeDepth::Container.into(),
                ..DecodeOptions::default()
            },
        ] {
            let result = NxCodec
                .decode(&mut Cursor::new(bytes.clone()), &options)
                .expect("synthesized NX part should decode");
            let matched = primary(result.report().dialects()).clone();
            let source = result
                .ir()
                .source
                .as_ref()
                .expect("NX emits source metadata");

            assert_eq!(source.format(), "nx");
            assert_eq!(source.dialect(), Some(&matched));
        }
    }
}

#[test]
fn residual_parasolid_layer_is_present_in_decode_losses() {
    let result = decode(single_part_prt());
    let kernel = result
        .report()
        .dialects()
        .expect("NX reports dialect layers")
        .iter()
        .find(|matched| matched.format() == cadmpeg_parasolid::registry_ids::FORMAT)
        .expect("fixture carries one Parasolid layer");
    assert_eq!(kernel.admission(), &Admission::Residual);
    assert!(result.report().losses.iter().any(|note| {
        note.code == crate::loss::NxLossCode::KernelDialectUnverified.kind()
            && note.message.contains("SCH_TEST_1_9999")
    }));
}

#[test]
fn a_file_matching_neither_container_never_reaches_a_dialect_match() {
    // `nx:unknown` is declared in the registry and refused here: the scan
    // returns an error, so no summary and no report exist to carry the row.
    let mut bytes = single_part_prt();
    bytes[..8].copy_from_slice(b"NOTSPLMS");

    assert!(NxCodec
        .inspect(&mut Cursor::new(bytes.clone()), &InspectOptions::default())
        .is_err());
    assert!(NxCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .is_err());
}
