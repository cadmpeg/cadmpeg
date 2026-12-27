// SPDX-License-Identifier: Apache-2.0
//! Removes of the component occurrences of a synthetic design.

use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::CadIr;

use crate::loss::F3dLossCode;
use crate::test_support::body_map_fixture::f3d_with_breps_design_and_assets;
use crate::test_support::component_design::{removed_component_design, ExtraRecord};
use crate::test_support::configuration_table::{
    bool_cell, object_target, root_record, table_document, with_root_segment, ROOT_RECORD,
};
use crate::test_support::native_fixture::f3d_native;
use crate::test_support::occurrence_appearance_fixture::Record;
use crate::test_support::protein_fixture::generated_instance_properties_for;
use crate::test_support::remove_instance::{State, APPLIED, REMOVE};
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;
use crate::test_support::zip_fixture::protein_asset;

/// Serializer magic of a stream whose operation tables name no carrier.
const MODERN: u32 = 1234;
/// The carrier of a module of the root component.
const MODULE: u32 = 401;
/// The carrier of a part inside the module, which the root places two times.
const PART: u32 = 402;

/// The state of a Remove that is suppressed.
const SUPPRESSED: State = ([0, 1, 0], 1, 0);

fn archive(
    carrier: u32,
    state: State,
    magic: u32,
    extra: &[ExtraRecord],
    assets: &[(&str, &[u8])],
) -> Vec<u8> {
    let (bulk, meta) = removed_component_design(u64::from(carrier), state, magic, extra);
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
    for (carrier, magic, assumed) in [
        (MODULE, MODERN, false),
        (PART, MODERN, true),
        (MODULE, MODERN - 1, true),
        (PART, MODERN - 1, true),
    ] {
        let decoded = super::decode(archive(carrier, APPLIED, magic, &[], &[]));
        assert_eq!(suppressed(decoded.ir()), [carrier], "{magic}");
        let code = if assumed {
            F3dLossCode::RemovedOccurrenceAssumed
        } else {
            F3dLossCode::RemovedOccurrenceSuppressed
        };
        let notes = decoded
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == code.kind())
            .collect::<Vec<_>>();
        let [note] = notes[..] else {
            panic!("one note: {notes:?}")
        };
        assert_eq!(note.message.contains("DR-4344"), assumed, "{magic}");
        assert_eq!(
            note.message.contains("The serializer generation"),
            magic != MODERN
        );
        assert_eq!(note.message.contains("every placement"), carrier == PART);
        assert!(note.provenance.is_some());
    }
}

#[test]
fn a_remove_and_an_unplaced_mirror_copy_each_suppress_their_own_occurrence() {
    const REMOVED: &str = "bf54234d-95ec-4b76-8f86-be89bc2e0567";
    const UNPLACED_COPY: &str = "601f1223-9b43-49dc-88d8-05099dbf5b20";
    let decoded = super::decode(
        include_bytes!("../../../../corpus/f3d/mirror_component_with_removed_child.f3d").to_vec(),
    );
    let occurrences = &decoded.ir().model.occurrences;
    let mut out = occurrences
        .iter()
        .filter(|occurrence| occurrence.suppressed == Some(true))
        .filter_map(|occurrence| occurrence.id.as_str().rsplit('#').next())
        .collect::<Vec<_>>();
    out.sort_unstable();
    assert_eq!(out, [UNPLACED_COPY, REMOVED]);
    assert_eq!(occurrences.len() - out.len(), 5);
    let messages = |code: F3dLossCode| {
        decoded
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == code.kind())
            .map(|loss| loss.message.as_str())
            .collect::<Vec<_>>()
    };
    let removes = messages(F3dLossCode::RemovedOccurrenceAssumed);
    let [remove] = removes[..] else {
        panic!("one Remove: {removes:?}")
    };
    assert!(remove.contains(" 1 occurrence record(s) of it are stated"));
    assert!(!remove.contains("another operation"));
    assert_eq!(
        messages(F3dLossCode::FeatureDerivedInstanceUnplacedSuppressed).len(),
        1
    );
}

#[test]
fn a_suppressed_remove_leaves_every_occurrence() {
    let decoded = super::decode(archive(MODULE, SUPPRESSED, MODERN, &[], &[]));
    assert!(suppressed(decoded.ir()).is_empty());
    for code in [
        F3dLossCode::RemovedOccurrenceSuppressed,
        F3dLossCode::RemovedOccurrenceAssumed,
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
        &[],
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
    let cells = losses
        .iter()
        .find(|loss| loss.code == F3dLossCode::ConfigurationOverrideUnstated.kind());
    assert!(
        cells.is_some_and(|loss| loss.message.starts_with("2 ")),
        "the cells of the Remove: {losses:#?}"
    );
}

/// The appearance set on an occurrence holds for it, removed or not.
#[test]
fn a_remove_keeps_the_appearances_of_the_occurrences() {
    const VISUAL: &str = "11111111-2222-3333-4444-555555555555";
    let asset = protein_asset(&generated_instance_properties_for(VISUAL));
    for path in [&[MODULE][..], &[MODULE, PART]] {
        let path = path.iter().copied().map(u64::from).collect::<Vec<_>>();
        for carrier in [MODULE, PART] {
            let read = |state| {
                super::decode(archive(
                    carrier,
                    state,
                    MODERN,
                    &[Record::set(&path, VISUAL).at(600)],
                    &[(
                        "FusionAssetName[Active]/ProteinAssets.BlobParts/ProteinAsset.0.protein",
                        &asset,
                    )],
                ))
            };
            let (removed, present) = (read(APPLIED), read(SUPPRESSED));
            assert_eq!(suppressed(removed.ir()), [carrier]);
            assert!(suppressed(present.ir()).is_empty());
            let bindings = &removed.ir().model.appearance_bindings;
            assert!(bindings.iter().any(|binding| binding.target.path.is_some()));
            assert_eq!(bindings, &present.ir().model.appearance_bindings);
            let validation =
                cadmpeg_check::validate::validate_neutral(removed.ir()).expect("validate");
            assert!(validation.is_ok(), "{validation:#?}");
        }
    }
}
