// SPDX-License-Identifier: Apache-2.0
//! Product slicing keeps the solved model and the assembly's design facts.

use cadmpeg_core::decode::{DecodeDemand, DecodeDepth, NativeDemand, Product};
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::parameter::ParameterOwner;
use cadmpeg_ir::{Codec, DecodeOptions, DecodeResult};
use std::io::Cursor;

use crate::test_support::assembly_fixture::f3z_archive;
use crate::test_support::zip_fixture::f3d_with_deflated_smbh;
use crate::F3dCodec;

fn decode(bytes: &[u8], demand: DecodeDemand) -> DecodeResult {
    let result = F3dCodec
        .decode(
            &mut Cursor::new(bytes),
            &DecodeOptions {
                demand,
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    let validation = cadmpeg_check::validate::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    result
}

fn joints(result: &DecodeResult) -> Vec<&Feature> {
    result
        .ir()
        .design
        .features
        .iter()
        .filter(|feature| {
            matches!(
                feature.definition.operation,
                FeatureOperation::Joint(_) | FeatureOperation::RigidGroup(_)
            )
        })
        .collect()
}

fn joint_losses(result: &DecodeResult) -> Vec<&cadmpeg_ir::report::loss::LossNote> {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code().contains("joint"))
        .collect()
}

fn compare(bytes: &[u8]) {
    let everything = DecodeDemand::everything();
    let full = decode(bytes, everything);
    let geometry = decode(
        bytes,
        DecodeDemand::at(DecodeDepth::Geometry).with_native(NativeDemand::None),
    );
    assert_eq!(geometry.ir().geometry, full.ir().geometry);
    assert_eq!(geometry.ir().model, full.ir().model);
    let expected = &full.ir().design;
    let selected = joints(&full);
    let parameters = expected
        .parameters
        .iter()
        .filter(|p| match &p.owner {
            None => true,
            Some(ParameterOwner::Feature(id)) => selected.iter().any(|f| &f.id == id),
            _ => false,
        })
        .collect::<Vec<_>>();
    let active = expected
        .configurations
        .iter()
        .filter(|row| {
            expected
                .scopes
                .iter()
                .any(|s| s.active_configuration.as_ref() == Some(&row.id))
        })
        .collect::<Vec<_>>();
    let slice = everything.without(Product::ModelingHistory);
    for demand in [
        everything.without(Product::StoredStates),
        slice,
        slice.with_native(NativeDemand::None),
    ] {
        let result = decode(bytes, demand);
        let ir = result.ir();
        assert_eq!(ir.geometry, full.ir().geometry);
        assert_eq!(ir.model, full.ir().model);
        assert_eq!(joints(&result), selected);
        assert_eq!(joint_losses(&result), joint_losses(&full));
        assert!(ir.design.evaluations.is_empty());
        if !expected.evaluations.is_empty() {
            assert!(ir.omitted().contains(Product::StoredStates));
        }
        if !demand.wants(Product::ModelingHistory) {
            assert_eq!(ir.design.parameters.iter().collect::<Vec<_>>(), parameters);
            assert_eq!(ir.design.configurations.iter().collect::<Vec<_>>(), active);
            assert!(ir
                .design
                .scopes
                .iter()
                .all(|scope| scope.current.is_empty()));
            assert_eq!(ir.design.features.len(), selected.len());
            if expected.features.len() > selected.len() {
                assert!(ir.omitted().contains(Product::ModelingHistory));
            }
        }
        if demand.native() == NativeDemand::None {
            assert!(ir
                .native
                .iter_any()
                .all(|(_, ns)| ns.arenas().keys().all(|k| matches!(
                    k.as_str(),
                    "unknowns"
                        | "design_parameters"
                        | "design_configurations"
                        | "design_parameter_scopes"
                        | "design_component_occurrences"
                        | "xref_references"
                ))));
        }
    }
}

#[test]
fn assembly_joints_and_parameters_survive_slicing() {
    compare(include_bytes!(
        "../../../../corpus/f3d/joint_revolute_limits.f3d"
    ));
    compare(include_bytes!(
        "../../../../corpus/f3d/component_insert_moved_by_joint.f3z"
    ));
    compare(include_bytes!(
        "../../../../corpus/f3d/extrude_sign_user_parameter.f3d"
    ));
}

#[test]
fn stored_history_is_omitted_alone_and_in_an_archive() {
    let document = include_bytes!("../../../../corpus/f3d/combine_join_control.f3d");
    compare(document);
    compare(&f3z_archive("root.f3d", &[("root.f3d", document)]));
}

#[test]
fn neutral_design_keeps_the_delta_states_its_evaluations_name() {
    let document = include_bytes!("../../../../corpus/f3d/join_absorbs_new_body.f3d");
    let archive = f3z_archive("root.f3d", &[("root.f3d", document)]);
    let demand = DecodeDemand::everything().with_native(NativeDemand::None);
    for bytes in [document.as_slice(), archive.as_slice()] {
        let full = decode(bytes, DecodeDemand::everything());
        let selected = decode(bytes, demand);
        let evaluations = &selected.ir().design.evaluations;
        assert_eq!(evaluations, &full.ir().design.evaluations);
        let linked = evaluations
            .iter()
            .filter_map(|evaluation| evaluation.native_ref.as_ref())
            .map(cadmpeg_ir::ids::Identity::as_str)
            .collect::<std::collections::BTreeSet<_>>();
        assert!(!linked.is_empty());
        let arenas = selected.ir().native.namespace_any("f3d").unwrap().arenas();
        let states = arenas["asm_delta_states"]
            .iter()
            .map(cadmpeg_ir::NativeRecord::id)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(states, linked);
        for arena in [
            "asm_history_records",
            "asm_bulletin_boards",
            "asm_entity_changes",
        ] {
            assert!(!arenas.contains_key(arena));
        }

        let skipped = decode(bytes, demand.without(Product::StoredStates));
        assert!(skipped.ir().design.evaluations.is_empty());
        assert!(!skipped
            .ir()
            .native
            .namespace_any("f3d")
            .unwrap()
            .arenas()
            .contains_key("asm_delta_states"));
    }
}

#[test]
fn only_the_active_configuration_survives() {
    let (configured, _) = super::configuration_wire::fixture(true);
    let source = configured
        .source_fidelity()
        .retained_record(cadmpeg_f3d_native::ids::FILE_SOURCE_IMAGE_ID)
        .unwrap();
    compare(source.data().unwrap());
}

#[test]
fn compressed_geometry_needs_no_history_partition() {
    for smbh in [
        super::synthetic_geometry_smbh(),
        super::synthetic_geometry_with_history_smbh(),
    ] {
        let bytes = f3d_with_deflated_smbh(&smbh);
        let full = decode(&bytes, DecodeDemand::everything());
        let geometry = decode(
            &bytes,
            DecodeDemand::from(DecodeDepth::Geometry).with_native(NativeDemand::None),
        );
        assert_eq!(geometry.ir().geometry, full.ir().geometry);
        assert_eq!(geometry.ir().model, full.ir().model);
        let exactness = full.source_fidelity().annotations.exactness();
        assert!(!exactness.is_empty());
        assert_eq!(
            geometry.source_fidelity().annotations.exactness(),
            exactness
        );
    }
}

#[test]
fn a_writer_that_skips_history_warns_about_the_omitted_products() {
    use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
    use cadmpeg_ir::report::Severity;
    let decoded = decode(
        include_bytes!("../../../../corpus/f3d/combine_join_control.f3d"),
        DecodeDemand::everything()
            .without(Product::ModelingHistory)
            .with_native(NativeDemand::None),
    );
    let plan = cadmpeg_codec_step::StepCodec::default()
        .plan(EncodeInput::new(decoded.ir(), None))
        .unwrap();
    for product in [Product::ModelingHistory, Product::StoredStates] {
        assert!(plan.report().losses.iter().any(|loss| {
            loss.code.local_code() == "product.omitted"
                && loss.severity == Severity::Warning
                && loss.message.contains(&product.to_string())
        }));
    }
}
