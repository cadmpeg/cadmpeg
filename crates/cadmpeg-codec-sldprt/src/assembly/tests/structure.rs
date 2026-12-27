// SPDX-License-Identifier: Apache-2.0

use super::{
    affine, assert_structure_given_up, codes, ctx, named_block, owned, project_of, projection_of,
    prototype, reference, synthetic_scan, tree, tree_with, unresolved, IDENTITY,
};
use crate::loss::SldprtLossCode;
use cadmpeg_ir::products::{ExternalDocument, ProductDefinitionKind, Storage};
use cadmpeg_ir::transform::Transform;
use cadmpeg_test_support::ids::mint;

#[test]
fn the_component_tree_records_native_structure_and_projects_it() {
    let text = tree();
    let native = crate::assembly::native_project(
        &ctx(),
        &text,
        &[crate::assembly::test_tree(&text)],
        &std::collections::BTreeMap::new(),
        None,
    )
    .expect("native project");
    let root_definition = mint::<cadmpeg_ir::ids::ProductDefinitionId>("sldprt:assembly:model#2");
    let sub_definition = mint::<cadmpeg_ir::ids::ProductDefinitionId>("sldprt:assembly:model#5");
    let definitions = native.definitions();
    assert_eq!(definitions.len(), 2);
    assert_eq!(definitions[0].id(), &root_definition);
    assert_eq!(definitions[0].source_name(), Some("Top"));
    assert_eq!(definitions[1].id(), &sub_definition);
    assert_eq!(definitions[1].source_name(), Some("Sub"));

    let placements = native.placements();
    assert_eq!(
        placements
            .iter()
            .map(|placement| placement.id().as_str())
            .collect::<Vec<_>>(),
        [
            "sldprt:assembly:occurrence#4",
            "sldprt:assembly:occurrence#14",
            "sldprt:assembly:occurrence#7",
            "sldprt:assembly:occurrence#10",
            "sldprt:assembly:occurrence#11",
        ]
    );
    assert!(matches!(
        placements[0].prototype(),
        crate::assembly::native::NativePrototype::Local(definition) if definition == &sub_definition
    ));
    assert_eq!(placements[0].owner(), &root_definition);
    assert_eq!(
        placements[0].transform(),
        affine([
            [1.0, 0.0, 0.0, 10.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0]
        ])
    );
    assert_eq!(placements[0].name(), Some("Sub-1"));
    match placements[1].prototype() {
        crate::assembly::native::NativePrototype::External { document, object } => {
            assert_eq!(&**document, r"C:\work\Pin.SLDPRT");
            assert_eq!(object.as_deref(), Some("Long"));
        }
        other => panic!("the pin is an external placement, got {other:?}"),
    }
    assert_eq!(placements[1].owner(), &sub_definition);
    assert_eq!(placements[1].ordinal(), 0);
    assert_eq!(
        placements[1].transform(),
        affine([
            [1.0, 0.0, 0.0, 3.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0]
        ])
    );
    assert_eq!(placements[1].name(), Some("Pin-1"));
    assert_eq!(placements[2].owner(), &root_definition);
    assert_eq!(
        placements[2].transform(),
        affine([
            [0.0, -1.0, 0.0, 0.0],
            [1.0, 0.0, 0.0, 20.0],
            [0.0, 0.0, 1.0, 0.0]
        ])
    );
    assert_eq!(placements[2].name(), Some("Sub-2"));
    assert_eq!(placements[3].name(), Some("Pin-2"));
    assert_eq!(placements[3].suppressed(), Some(true));
    assert!(matches!(
        placements[4].prototype(),
        crate::assembly::native::NativePrototype::Unresolved
    ));
    assert_eq!(placements[4].owner(), &root_definition);
    assert_eq!(placements[4].ordinal(), 3);
    assert_eq!(placements[4].transform(), Transform::identity());
    assert_eq!(placements[4].name(), Some("Box-1"));
    assert_eq!(placements[4].visible(), Some(false));
    assert_eq!(placements[4].suppressed(), Some(false));

    let expected_codes = [
        SldprtLossCode::AssemblyConfigurationsNotTransferred.kind(),
        SldprtLossCode::AssemblyDocumentLinkNative.kind(),
        SldprtLossCode::AssemblyComponentsExternal.kind(),
        SldprtLossCode::AssemblyVirtualComponentsNotTransferred.kind(),
    ];
    let expected_tokens: &[&[&str]] = &[
        &["Default-_flexible1"],
        &["sldprt:assembly:model#5"],
        &["2", "1"],
        &["Box-1"],
    ];
    let assert_losses = |losses: &[cadmpeg_ir::report::loss::LossNote]| {
        assert_eq!(
            losses
                .iter()
                .map(|loss| loss.code.clone())
                .collect::<Vec<_>>(),
            expected_codes
        );
        for (loss, tokens) in losses.iter().zip(expected_tokens) {
            for token in *tokens {
                assert!(
                    loss.message.contains(token),
                    "expected {token:?} in {:?} ({})",
                    loss.code,
                    loss.message
                );
            }
        }
    };
    assert_losses(native.losses());

    let projected = native.into_projection();
    let definitions = projected.definitions();
    assert_eq!(definitions.len(), 4);
    assert_eq!(definitions[0].id, root_definition.clone());
    assert!(definitions[0].is_root());
    assert_eq!(definitions[0].kind, Some(ProductDefinitionKind::Assembly));
    assert_eq!(definitions[0].source_name.as_deref(), Some("Top"));
    assert!(definitions[0].bodies.is_empty());
    assert_eq!(definitions[1].id, sub_definition.clone());
    assert_eq!(definitions[1].source_name.as_deref(), Some("Sub"));

    let occurrences = projected.occurrences();
    assert_eq!(
        occurrences
            .iter()
            .map(|occurrence| occurrence.id.as_str())
            .collect::<Vec<_>>(),
        [
            "sldprt:assembly:occurrence#4",
            "sldprt:assembly:occurrence#14",
            "sldprt:assembly:occurrence#7",
            "sldprt:assembly:occurrence#10",
            "sldprt:assembly:occurrence#11",
        ]
    );
    assert_eq!(
        owned(&projected, root_definition.as_str()),
        [
            "sldprt:assembly:occurrence#4",
            "sldprt:assembly:occurrence#7",
            "sldprt:assembly:occurrence#10",
            "sldprt:assembly:occurrence#11",
        ]
    );
    assert_eq!(
        owned(&projected, sub_definition.as_str()),
        ["sldprt:assembly:occurrence#14"]
    );
    assert_eq!(occurrences[0].prototype, sub_definition);
    assert_eq!(
        occurrences[0].transform,
        Some(affine([
            [1.0, 0.0, 0.0, 10.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0]
        ]))
    );
    assert_eq!(occurrences[0].name.as_deref(), Some("Sub-1"));
    assert_eq!(
        prototype(&projected, occurrences[1].id.as_str()).storage,
        Storage::External(ExternalDocument::path(r"C:\work\Pin.SLDPRT").with_object("Long"))
    );
    assert_eq!(
        occurrences[1].transform,
        Some(affine([
            [1.0, 0.0, 0.0, 3.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0]
        ]))
    );
    assert_eq!(occurrences[1].name.as_deref(), Some("Pin-1"));
    assert_eq!(occurrences[1].visible, Some(true));
    assert_eq!(
        occurrences[2].transform,
        Some(affine([
            [0.0, -1.0, 0.0, 0.0],
            [1.0, 0.0, 0.0, 20.0],
            [0.0, 0.0, 1.0, 0.0]
        ]))
    );
    assert_eq!(occurrences[2].name.as_deref(), Some("Sub-2"));
    assert_eq!(occurrences[3].name.as_deref(), Some("Pin-2"));
    assert_eq!(occurrences[3].suppressed, Some(true));
    assert_eq!(occurrences[3].prototype, occurrences[1].prototype);
    assert_eq!(
        prototype(&projected, occurrences[4].id.as_str()).storage,
        unresolved()
    );
    assert_eq!(occurrences[4].name.as_deref(), Some("Box-1"));
    assert_eq!(occurrences[4].visible, Some(false));
    assert_eq!(occurrences[4].suppressed, Some(false));
    assert_eq!(occurrences[4].transform, Some(Transform::identity()));
    assert_losses(projected.losses());
}

#[test]
fn a_container_only_decode_reads_no_assembly_structure() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let context = cadmpeg_core::decode::DecodeContext::new(
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
        cadmpeg_core::decode::DecodeDepth::Container,
    );
    let scan = synthetic_scan(
        vec![named_block(
            crate::assembly::TREE_SECTION,
            tree().into_bytes(),
        )],
        Vec::new(),
    );
    assert!(crate::assembly::read(&context, &scan)
        .expect("read")
        .is_none());
}

#[test]
fn wrapped_section_names_are_the_tree_a_mate_list_and_an_embedded_document() {
    let scan = synthetic_scan(
        vec![
            named_block("swXmlContents/COMPINSTANCETREE__ZLB", tree().into_bytes()),
            named_block("Box.SLDASM__ZLB", vec![0]),
            named_block(
                "Contents/Config-0-MatesList__ZLB",
                b"\0\0\0\0\0\0moMateCoincident".to_vec(),
            ),
        ],
        Vec::new(),
    );
    let projection = projection_of(&scan);
    assert_eq!(projection.occurrences().len(), 5);
    let codes = codes(&projection);
    for code in [
        SldprtLossCode::AssemblyEmbeddedDocumentsNotTransferred,
        SldprtLossCode::AssemblyMatesNotTransferred,
    ] {
        assert!(codes.contains(&code.kind().local_code().to_string()));
    }
}

#[test]
fn a_document_with_different_trees_states_the_exact_structure_loss() {
    let scan = synthetic_scan(
        vec![
            named_block(crate::assembly::TREE_SECTION, tree().into_bytes()),
            named_block(
                "swXmlContents/COMPINSTANCETREE__ZLB",
                tree_with("", "").into_bytes(),
            ),
        ],
        Vec::new(),
    );
    let projection = projection_of(&scan);
    assert_structure_given_up(
        &projection,
        "The document holds different `swXmlContents/COMPINSTANCETREE` sections. No occurrence \
         is transferred.",
        &[
            crate::assembly::TREE_SECTION,
            "swXmlContents/COMPINSTANCETREE__ZLB",
        ],
        cadmpeg_ir::unknown::part::Cause::Undecoded,
    );
}

#[test]
fn a_repeated_model_identity_states_the_exact_structure_loss() {
    let models = r#"<swModel id="8" swFileRef="9"/>"#;
    let projection = project_of(&reference("4", "8", IDENTITY), models);
    assert_structure_given_up(
        &projection,
        "The component tree repeats the `swModel` id `8`. No occurrence is transferred.",
        &[crate::assembly::TREE_SECTION],
        cadmpeg_ir::unknown::part::Cause::Unreadable,
    );
}

#[test]
fn applying_assembly_repoints_cam_setup_scope_to_assembly_root() {
    use cadmpeg_ir::codec::Codec;
    use cadmpeg_ir::design::ids::SetupId;
    use cadmpeg_ir::process::setup::Setup;
    use cadmpeg_ir::process::stock::Wcs;

    let bytes = crate::test_support::container::synthetic_sldprt();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, root) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &bytes,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("ctx");
    let token = crate::SldprtCodec.native_token();
    let mut decoded = crate::decode::decode_without_digests(&ctx, token, root).expect("decode");
    let part_root = crate::assembly::root_definition_id();
    decoded.ir.design.scopes.clear();
    decoded.ir.process.setups.push(Setup {
        id: SetupId::mint("sldprt:process:setup#1".to_owned()).expect("setup id"),
        scope: part_root.clone(),
        name: None,
        job: None,
        axes: None,
        steps: Vec::new(),
        workpieces: Vec::new(),
        fixtures: None,
        stock: None,
        wcs: Wcs {
            orientation: None,
            origin: None,
            placement: None,
        },
        work_offsets: Vec::new(),
        machine: None,
        unstated: Some(cadmpeg_ir::topology::Unstated::Members),
        native_ref: None,
    });

    let projection = project_of(&reference("4", "8", IDENTITY), "");
    let expected_root = projection
        .definitions()
        .iter()
        .find(|d| d.is_root())
        .expect("assembly root")
        .id
        .clone();
    projection
        .apply(&ctx, token, &mut decoded)
        .expect("apply assembly");
    crate::decode::repoint_assembly_cam_setups(&mut decoded);
    assert_eq!(decoded.ir.process.setups[0].scope, expected_root);
    assert_ne!(decoded.ir.process.setups[0].scope, part_root);
    assert!(decoded
        .ir
        .design
        .scopes
        .iter()
        .any(|scope| scope.definition == expected_root));
}
