// SPDX-License-Identifier: Apache-2.0
//! An F3Z archive written to a format that stores one definition per file
//! (§3.4, Encode sets).

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Write};
use std::sync::Mutex;

use cadmpeg_core::decode::{DecodeContext, DecodeDemand, DecodeDepth};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::target::DialectFree;
use cadmpeg_ir::codec::write::{
    ArenaCoverage, EditSupport, EncodeInput, Encoder, EncoderBackend, ExportBody,
    NativeDispositions, OutputNames, Outputs,
};
use cadmpeg_ir::codec::FormatId;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::products::Storage;
use cadmpeg_ir::CadIr;

use super::decode;
use crate::test_support::assembly_fixture::{f3d_without_brep, f3z_archive, XREF_ROLE};
use crate::test_support::manifest_fixture::write_synthetic_manifests;
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_with_history_smbh;
use crate::test_support::zip_fixture::{
    f3d_with_smbh_and_protein_with_generated_base_feature,
    f3d_with_smbh_and_protein_with_generated_sketch_dimension,
};

/// A writer of a format that stores one definition per file. It keeps the
/// document of each output it plans.
#[derive(Default)]
struct PlannedDocuments {
    documents: Mutex<Vec<CadIr>>,
    selected_output: Option<(ProductDefinitionId, bool)>,
}

impl EncoderBackend for PlannedDocuments {
    const FORMAT: FormatId = cadmpeg_ir::format_id!("cadir");
    const NAME: &'static str = "CADIR";
    const DEMAND: DecodeDemand = DecodeDemand::at(DecodeDepth::Design);
    const REUSES_SOURCE: bool = false;
    const EDIT_SUPPORT: EditSupport = EditSupport::EvaluatedOnly;
    const DEFINITION_PER_FILE: bool = true;
    type Target = DialectFree;
    const TARGET: DialectFree = DialectFree;

    fn plan_resolved(
        &self,
        _: &DecodeContext<'_>,
        _token: cadmpeg_ir::native::NativeToken,
        input: EncodeInput<'_>,
        (): (),
    ) -> Result<ExportBody, CodecError> {
        if let Some((selected, include)) = &self.selected_output {
            let is_selected = input
                .ir
                .model
                .product_definitions
                .iter()
                .any(|definition| definition.id == *selected && definition.is_root());
            if is_selected != *include {
                return Err(CodecError::malformed("excluded test output"));
            }
        }
        self.documents.lock().unwrap().push(input.ir.clone());
        Ok(ExportBody::synthesized(
            Vec::new(),
            input.ir,
            ArenaCoverage::Complete,
            NativeDispositions::written(),
        ))
    }
}

/// A design whose one user parameter has no owner feature.
fn user_parameter_design() -> Vec<u8> {
    const TAIL_TYPE_GUID: &str = "B0556F58-EE09-46A7-B18F-E296F48E5B13";
    let target = 19u32;
    let mut frame = Vec::new();
    frame.extend_from_slice(&3u32.to_le_bytes());
    frame.extend_from_slice(b"372");
    frame.extend_from_slice(&901u32.to_le_bytes());
    frame.extend_from_slice(&[0; 15]);
    frame.extend_from_slice(&87u32.to_le_bytes());
    frame.push(0);
    crate::test_support::lp_utf16(&mut frame, "6.35 mm");
    frame.extend_from_slice(&[0, 0, 0, 1, 0]);
    crate::test_support::lp_utf16(&mut frame, "Linear Dimension-2");
    crate::test_support::lp_utf16(&mut frame, "mm");
    crate::test_support::lp_utf16(&mut frame, "d87");
    frame.extend_from_slice(&0.635f64.to_le_bytes());
    frame.extend_from_slice(&[0, 1]);
    frame.extend_from_slice(&target.to_le_bytes());
    frame.extend_from_slice(&[0; 6]);
    let metadata = crate::test_support::streams_fixture::design_metastream_with_records(
        &[(
            TAIL_TYPE_GUID,
            "A7AEA631-985B-4DD1-8CE2-DE2C-14B54081",
            3,
            "CommonData",
            &[u64::from(target)],
        )],
        &[],
    );
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = crate::zip_write::file_options(zip::CompressionMethod::Stored);
    write_synthetic_manifests(&mut zip, stored);
    for (name, payload) in [("BulkStream.dat", frame), ("MetaStream.dat", metadata)] {
        zip.start_file(format!("FusionAssetName[Active]/Design1/{name}"), stored)
            .unwrap();
        zip.write_all(&payload).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// The ids of the design records and bodies of `ir`.
fn record_ids(ir: &CadIr) -> BTreeSet<String> {
    let design = &ir.design;
    design
        .features
        .iter()
        .map(|row| row.id.as_str())
        .chain(design.parameters.iter().map(|row| row.id.as_str()))
        .chain(design.sketches.iter().map(|row| row.id.as_str()))
        .chain(ir.geometry.bodies.iter().map(|row| row.id.as_str()))
        .map(str::to_owned)
        .collect()
}

#[test]
fn each_output_of_an_archive_holds_the_records_its_definition_reaches() {
    let geometry = synthetic_geometry_with_history_smbh();
    for (part, has_sketch) in [
        (
            f3d_with_smbh_and_protein_with_generated_base_feature(&geometry),
            false,
        ),
        (
            f3d_with_smbh_and_protein_with_generated_sketch_dimension(&geometry),
            true,
        ),
    ] {
        let root = f3d_without_brep(
            "owner-root",
            "root.f3d",
            &[("part.f3d", XREF_ROLE), ("parameters.f3d", XREF_ROLE)],
        );
        let archive = f3z_archive(
            "root.f3d",
            &[
                ("root.f3d", &root),
                ("part.f3d", &part),
                ("parameters.f3d", &user_parameter_design()),
            ],
        );
        let decoded = decode(archive);
        let ir = decoded.ir();
        let native = crate::test_support::native_fixture::f3d_native(ir);
        let parameters = crate::design::parameters::read(
            &crate::design::parameters::Inputs {
                parameters: &native.design_parameters,
                owners: &native.design_parameter_owners,
                scopes: &native.design_parameter_scopes,
                ordinals: crate::design::features::ordinals(
                    &native.design_parameter_scopes,
                    &native.design_feature_timelines,
                ),
                ..Default::default()
            },
            &mut Vec::new(),
        )
        .unwrap();
        let unscoped = parameters
            .iter()
            .filter(|parameter| parameter.record.contains("parameters.f3d@"))
            .collect::<Vec<_>>();
        let [parameter] = unscoped.as_slice() else {
            panic!("one unscoped user parameter")
        };
        if has_sketch {
            assert!(decoded.report().losses.iter().any(|loss| loss.code
                == crate::loss::F3dLossCode::ParameterReferencedDesignUnscoped.kind()
                && loss.message.contains(parameter.id.as_str())));
        }
        assert!(matches!(
            parameter.owner,
            crate::design::parameters::Owner::Document
        ));
        assert!(!ir
            .design
            .parameters
            .iter()
            .any(|row| row.id == parameter.id));
        let root_definition = ir
            .model
            .product_definitions
            .iter()
            .find(|definition| definition.is_root())
            .map(|definition| definition.id.clone())
            .unwrap();
        let names: OutputNames = ir
            .model
            .product_definitions
            .iter()
            .filter(|definition| {
                definition.is_root()
                    || matches!(
                        &definition.storage,
                        Storage::File {
                            source: Some(_),
                            ..
                        }
                    )
            })
            .enumerate()
            .map(|(index, definition)| {
                (
                    definition.id.clone(),
                    NonBlankString::new(format!("output-{index}.out")).unwrap(),
                )
            })
            .collect();
        assert_eq!(names.len(), 3);
        let planned = PlannedDocuments::default();
        let plan = planned
            .plan(EncodeInput::new(ir, None).with_outputs(Outputs::Named(&names)))
            .unwrap();
        let documents = planned.documents.into_inner().unwrap();
        let outputs: BTreeMap<ProductDefinitionId, CadIr> = plan
            .outputs()
            .iter()
            .map(|output| output.definition.clone().unwrap())
            .zip(documents)
            .collect();
        assert_eq!(outputs.len(), 3, "{:#?}", plan.report().losses);

        let parameter_definition = names
            .keys()
            .find(|definition| {
                crate::ids::member_definition_key(definition.as_str()) == Some("parameters.f3d")
            })
            .expect("parameter member");
        for (include, held) in [(true, true), (false, false)] {
            let planned = PlannedDocuments {
                selected_output: Some((parameter_definition.clone(), include)),
                ..Default::default()
            };
            let partial = planned
                .plan(EncodeInput::new(ir, None).with_outputs(Outputs::Named(&names)))
                .unwrap();
            let unheld = partial.report().losses.iter().any(|loss| {
                loss.code.local_code() == "record.unheld"
                    && loss.message.contains(&parameter.record)
            });
            assert_eq!(!unheld, held, "{:#?}", partial.report().losses);
        }

        let mut placed: BTreeMap<String, Vec<&ProductDefinitionId>> = BTreeMap::new();
        for (definition, document) in &outputs {
            let design = &document.design;
            for scope in &design.scopes {
                assert_eq!(&scope.definition, definition);
            }
            if !design.features.is_empty() || !design.sketches.is_empty() {
                assert_eq!(design.scopes.len(), 1, "the output of {definition}");
            }
            for parameter in &design.parameters {
                assert_eq!(
                    &parameter.scope, definition,
                    "the output of {definition} holds parameter {}",
                    parameter.id
                );
            }
            for id in record_ids(document) {
                placed.entry(id).or_default().push(definition);
            }
        }
        if has_sketch {
            assert!(!ir.design.features.is_empty());
            assert!(!ir.design.sketches.is_empty());
            assert!(!ir.design.parameters.is_empty());
        } else {
            let scope = native
                .design_parameter_scopes
                .iter()
                .find(|scope| scope.id.contains("part.f3d@") && scope.kind_name() == "Base Feature")
                .expect("the member's base feature scope");
            assert_eq!(
                scope.product_owner,
                Some(crate::records::feature::owner::DesignScopeOwner::Document)
            );
            let part = outputs
                .iter()
                .find(|(definition, _)| {
                    crate::ids::member_definition_key(definition.as_str()) == Some("part.f3d")
                })
                .expect("the member output")
                .1;
            assert!(crate::test_support::native_fixture::f3d_native(part)
                .design_parameter_scopes
                .iter()
                .any(|row| row.id == scope.id));
        }
        for id in record_ids(ir) {
            assert_eq!(
                placed.get(&id).map_or(0, Vec::len),
                1,
                "record {id} is in one output: {:?}",
                placed.get(&id)
            );
        }
        let natives = |document: &CadIr| -> Vec<String> {
            document
                .native
                .namespace_any("f3d")
                .map(|namespace| {
                    namespace
                        .arenas()
                        .values()
                        .flatten()
                        .map(|record| record.id().to_owned())
                        .collect()
                })
                .unwrap_or_default()
        };
        let mut written: BTreeMap<String, usize> = BTreeMap::new();
        for (definition, document) in &outputs {
            let key = definition.as_str().split_once('#').unwrap().1;
            for id in natives(document) {
                let scope = id.split(':').nth(1).unwrap();
                let qualifier = scope.split_once('@').map(|(qualifier, _)| qualifier);
                if *definition == root_definition {
                    assert_eq!(qualifier, None, "the root output holds native record {id}");
                } else {
                    assert_eq!(
                        qualifier,
                        Some(key),
                        "the output of {definition} holds native record {id}"
                    );
                }
                *written.entry(id).or_default() += 1;
            }
        }
        for id in natives(ir) {
            assert_eq!(
                written.get(&id),
                Some(&1),
                "native record {id} is in one output"
            );
        }
    }
}
