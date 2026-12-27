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
/// The carrier of the other placement of the module.
const OTHER_MODULE: u32 = 404;

/// The state of a Remove that is suppressed.
const SUPPRESSED: State = ([0, 1, 0], 1, 0);
/// The state of a Remove after the rollback marker.
const ROLLED_BACK: State = ([0; 3], 0, 1);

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

fn selected_paths(ir: &CadIr) -> Option<Vec<Vec<cadmpeg_ir::ids::OccurrenceId>>> {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::options::NativeOption;
    use cadmpeg_ir::design::selection::{Anchor, PickContext, PickTarget, Picks, StepRef};

    let mut removes =
        ir.design
            .features
            .iter()
            .filter_map(|feature| match &feature.definition.operation {
                FeatureOperation::Native {
                    kind,
                    native_options,
                    ..
                } if kind.as_str() == "f3d:D3DC9613-9714-4DBE-99C4-0A76DB3327F1" => {
                    Some(native_options)
                }
                _ => None,
            });
    let options = removes.next().expect("a Remove item");
    assert!(removes.next().is_none());
    let option = options.get("f3d:occurrence")?;
    let NativeOption::Selection(selection) = option else {
        panic!("an occurrence selection")
    };
    assert_eq!(selection.at, Anchor::Input);
    let Picks::Named(picks) = &selection.picks else {
        panic!("named occurrences")
    };
    Some(
        picks
            .as_slice()
            .iter()
            .map(|pick| {
                assert_eq!(pick.target, PickTarget::Component);
                let Some(PickContext::Occurrence(path)) = &pick.context else {
                    panic!("an occurrence path")
                };
                path.0
                    .iter()
                    .map(|step| match &step.occurrence {
                        StepRef::Occurrence(id) => id.clone(),
                        StepRef::Native(_) => panic!("a declared occurrence"),
                    })
                    .collect()
            })
            .collect(),
    )
}

#[test]
fn a_remove_names_its_occurrence_also_when_suppressed_or_rolled_back() {
    for carrier in [MODULE, PART] {
        for state in [APPLIED, SUPPRESSED, ROLLED_BACK] {
            let decoded = super::decode(archive(carrier, state, MODERN, &[], &[]));
            super::assert_valid(&decoded);
            let ir = decoded.ir();
            let native = f3d_native(ir);
            let placed = |record: u32| {
                let target = native
                    .design_component_occurrences
                    .iter()
                    .find(|item| item.record_index == record)
                    .expect("the target carrier");
                let mut placed = ir.model.occurrences.iter().filter(|occurrence| {
                    occurrence
                        .native_ref
                        .as_ref()
                        .is_some_and(|id| id.as_str() == target.id)
                });
                let only = placed.next().expect("an occurrence").id.clone();
                assert!(placed.next().is_none());
                only
            };
            // An applied Remove takes the part out of both placements of its
            // module. The source does not state which one an inactive one names.
            let expected = match (carrier, state) {
                (MODULE, _) => Some(vec![vec![placed(MODULE)]]),
                (_, APPLIED) => Some(vec![
                    vec![placed(MODULE), placed(PART)],
                    vec![placed(OTHER_MODULE), placed(PART)],
                ]),
                _ => None,
            };
            let selected = selected_paths(ir).map(|mut paths| {
                paths.sort();
                paths
            });
            assert_eq!(selected, expected);
            assert_eq!(
                suppressed(ir),
                if state == APPLIED {
                    vec![carrier]
                } else {
                    vec![]
                }
            );
            let omitted = decoded
                .report()
                .losses
                .iter()
                .any(|loss| loss.code == F3dLossCode::FeatureNativeValueOmitted.kind());
            assert_eq!(omitted, expected.is_none());
        }
    }
}

#[test]
fn a_remove_without_a_declared_occurrence_keeps_its_omission_loss() {
    let decoded = super::decode(archive(999, APPLIED, MODERN, &[], &[]));
    super::assert_valid(&decoded);
    assert_eq!(selected_paths(decoded.ir()), None);
    assert!(suppressed(decoded.ir()).is_empty());
    for code in [
        F3dLossCode::FeatureNativeValueOmitted,
        F3dLossCode::RemovedOccurrenceNative,
    ] {
        assert!(decoded
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == code.kind()));
    }
}

#[test]
fn a_remove_in_an_archive_names_the_occurrence_in_its_member_document() {
    use crate::test_support::assembly_fixture::{f3d_with_identity_xrefs, f3z_archive, XREF_ROLE};

    for (carrier, paths) in [(MODULE, 1), (PART, 2)] {
        let root =
            f3d_with_identity_xrefs("assembly-design", "root.f3d", &[("module.f3d", XREF_ROLE)]);
        let member = archive(carrier, APPLIED, MODERN, &[], &[]);
        let decoded = super::decode(f3z_archive(
            "root.f3d",
            &[("root.f3d", &root), ("module.f3d", &member)],
        ));
        super::assert_valid(&decoded);
        let selected = selected_paths(decoded.ir()).expect("a named occurrence");
        assert_eq!(selected.len(), paths);
        for path in selected {
            let id = path.last().expect("a target");
            assert!(id.as_str().starts_with("f3d:module.f3d@"));
            let occurrence = decoded
                .ir()
                .model
                .occurrences
                .iter()
                .find(|occurrence| occurrence.id == *id)
                .expect("the renamed occurrence is declared");
            assert_eq!(occurrence.suppressed, Some(true));
        }
        assert!(!decoded
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == F3dLossCode::FeatureNativeValueOmitted.kind()));
    }
}

#[test]
fn an_unread_remove_reference_keeps_the_item_and_its_omission_loss() {
    use crate::test_support::remove_instance::RELATION;
    use crate::test_support::{local_reference, lp_utf16};

    let (mut bulk, meta) = removed_component_design(u64::from(MODULE), APPLIED, MODERN, &[]);
    let mut reference_and_key = local_reference(u64::from(RELATION));
    lp_utf16(
        &mut reference_and_key,
        "00000000-0000-0000-0000-000000000000",
    );
    let at = bulk
        .windows(reference_and_key.len())
        .position(|bytes| bytes == reference_and_key)
        .expect("the source relation followed by the null key");
    *bulk.get_mut(at).expect("the reference marker") = 0;
    let decoded = super::decode(f3d_with_breps_design_and_assets(
        &[("BREP.module.smbh", &synthetic_geometry_smbh())],
        &bulk,
        &meta,
        &[],
    ));
    super::assert_valid(&decoded);
    assert_eq!(selected_paths(decoded.ir()), None);
    assert!(suppressed(decoded.ir()).is_empty());
    for code in [
        F3dLossCode::FeatureNativeValueOmitted,
        F3dLossCode::RemovedOccurrenceNative,
    ] {
        assert!(decoded
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == code.kind()));
    }
}
