// SPDX-License-Identifier: Apache-2.0
//! Removes of the component occurrences of a synthetic design.

use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::CadIr;

use crate::loss::F3dLossCode;
use crate::test_support::body_map_fixture::f3d_with_breps_design_and_assets;
use crate::test_support::component_design::removed_component_design;
use crate::test_support::configuration_table::{
    bool_cell, object_target, root_record, table_document, with_root_segment, ROOT_RECORD,
};
use crate::test_support::native_fixture::f3d_native;
use crate::test_support::remove_instance::{State, APPLIED, REMOVE};
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;

/// Serializer magic of a stream that names no carrier in an operation table.
const MODERN: u32 = 1234;
/// The carrier of a module of the root component.
const MODULE: u32 = 401;
/// The carrier of a part inside the module, which the root places two times.
const PART: u32 = 402;

fn archive(carrier: u32, state: State, magic: u32, assets: &[(&str, &[u8])]) -> Vec<u8> {
    let (bulk, meta) = removed_component_design(u64::from(carrier), state, magic, &[]);
    f3d_with_breps_design_and_assets(
        &[("BREP.module.smbh", &synthetic_geometry_smbh())],
        &bulk,
        &meta,
        assets,
    )
}

/// The record indexes of the carriers of the suppressed occurrences.
fn suppressed(ir: &CadIr) -> Vec<u32> {
    let native = f3d_native(ir);
    let carrier = |occurrence: &Occurrence| {
        let id = occurrence.native_ref.as_ref()?;
        native
            .design_component_occurrences
            .iter()
            .find(|carrier| carrier.id == id.as_str())
            .map(|carrier| carrier.record_index)
    };
    ir.model
        .occurrences
        .iter()
        .filter(|occurrence| occurrence.suppressed.is_some())
        .map(|occurrence| {
            assert_eq!(occurrence.suppressed, Some(true));
            carrier(occurrence).expect("a placement carrier")
        })
        .collect()
}

#[test]
fn a_remove_suppresses_the_decoded_occurrence_of_its_carrier() {
    for (carrier, magic, path_assumed) in [
        (MODULE, MODERN, false),
        (PART, MODERN, false),
        (MODULE, MODERN - 1, false),
        (PART, MODERN - 1, true),
    ] {
        let decoded = super::decode(archive(carrier, APPLIED, magic, &[]));
        assert_eq!(suppressed(decoded.ir()), [carrier], "{magic}");
        let notes = decoded
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == F3dLossCode::RemovedOccurrenceSuppressed.kind())
            .collect::<Vec<_>>();
        let [note] = notes[..] else {
            panic!("one note: {notes:?}")
        };
        assert_eq!(note.message.contains("DR-4344"), path_assumed, "{magic}");
        assert!(note.provenance.is_some());
    }
}

#[test]
fn a_suppressed_remove_leaves_every_occurrence() {
    let decoded = super::decode(archive(MODULE, ([0, 1, 0], 1, 0), MODERN, &[]));
    assert!(suppressed(decoded.ir()).is_empty());
    for code in [
        F3dLossCode::RemovedOccurrenceSuppressed,
        F3dLossCode::RemovedOccurrenceNative,
    ] {
        assert!(!decoded
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == code.kind()));
    }
}

#[test]
fn a_configuration_cell_that_sets_a_remove_is_reported() {
    let record = REMOVE.to_string();
    let table = table_document(
        "1",
        &[("F", object_target(&record, "DcFeature"))],
        &[
            ("base", "Base", vec![("F", bool_cell(true))]),
            ("other", "Other", vec![("F", bool_cell(false))]),
        ],
        &["base", "other"],
    )
    .to_string();
    let archive = archive(
        MODULE,
        APPLIED,
        MODERN,
        &[(
            "FusionAssetName[Active]/DesignConfigurationTable.BlobParts/DesignConfigurationTable.synthetic.dsgcfg",
            table.as_bytes(),
        )],
    );
    let decoded = super::decode(with_root_segment(
        archive,
        root_record(*b"256", ROOT_RECORD, "1", "base"),
    ));
    assert_eq!(suppressed(decoded.ir()), [MODULE]);
    let losses = &decoded.report().losses;
    let message = losses
        .iter()
        .find(|loss| loss.code == F3dLossCode::ConfigurationOverrideUnstated.kind())
        .map(|loss| loss.message.as_str())
        .unwrap_or_else(|| panic!("the cells of the Remove: {losses:#?}"));
    assert!(message.starts_with("2 "), "{message}");
}
