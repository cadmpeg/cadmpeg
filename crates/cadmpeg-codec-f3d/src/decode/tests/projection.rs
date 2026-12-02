// SPDX-License-Identifier: Apache-2.0
//! Decode-module projection and completeness unit tests.

#![allow(
    clippy::cloned_ref_to_slice_refs,
    clippy::default_trait_access,
    clippy::if_not_else,
    clippy::needless_pass_by_value,
    clippy::range_plus_one,
    clippy::semicolon_if_nothing_returned,
    clippy::trivially_copy_pass_by_ref
)]

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_core::serde_erase::json as json_wire;
use cadmpeg_ir::features::{Feature, FeatureDefinition, FeatureId, FeatureOperation};
use cadmpeg_ir::report::decode::DecodeTransfer;

use cadmpeg_test_support::wire;

use super::super::{
    mesh_attribute_channels, mesh_texture_asset, mesh_texture_assignments,
    report_design_projection_gaps, MeshProjection,
};
use crate::loss::F3dLossCode;
use crate::native::F3dNative;
use crate::records::feature::scope::DesignParameterScope;
const TRANSFERRED_DESIGN: DecodeTransfer = DecodeTransfer::at(DecodeDepth::Design, true);

fn with_test_ctx<T>(run: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> T) -> T {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[0], &arena, &policy)
        .expect("test decode context");
    run(&ctx)
}

fn report_gaps(report: &mut cadmpeg_ir::codec::DecodeBody, native: &F3dNative) {
    report_design_projection_gaps(
        report,
        &cadmpeg_core::decode::test_support::service_decode_context(),
        native,
        &crate::design::sketches::Sketches::default(),
    )
    .unwrap();
}

#[test]
fn sketch_geometry_flag_is_retained_with_a_loss_note() {
    let mut native = F3dNative::default();
    native.design_sketch_placements.push(
        json_wire::from_value(cadmpeg_core::json!({
            "id": "f3d:native:sketch-placement#0",
            "entity_id": "0_35",
            "byte_offset": 100,
            "class_tag": "305",
            "record_index": 5,
            "frame_length": 201,
            "transform": [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0]
            ],
            "paired_class_tag": "306",
            "paired_byte_offset": 301,
            "visibility": {
                "stream_ordinal": 1,
                "stream_ordinal_offset": 330,
                "visible_offset": 335,
                "visible": true,
                "sketch_flag": true
            }
        }))
        .expect("flagged sketch placement"),
    );
    assert!(native.design_sketch_placements[0]
        .visibility
        .is_some_and(|visibility| visibility.sketch_flag));
    let mut report = cadmpeg_ir::codec::DecodeBody {
        transfer: TRANSFERRED_DESIGN,
        coverage: cadmpeg_ir::report::decode::Coverage::default(),
        losses: Vec::new(),
        notes: Vec::new(),
        transfer_ledger: Default::default(),
    };

    report_gaps(&mut report, &native);

    let loss = report
        .losses
        .iter()
        .find(|loss| loss.code == F3dLossCode::SketchGeometryFlagUnprojected.kind())
        .expect("sketch geometry flag loss");
    assert_eq!(
        loss.message,
        "1 sketch Geometry member(s) set the byte-34 flag; the native sketch visibility keeps it as sketch_flag."
    );
}

#[test]
fn history_past_its_binding_bound_reports_a_loss() {
    let mut native = F3dNative::default();
    native
        .asm_histories
        .push(crate::test_support::history::history(
            "f3d:test:asm-history#0".into(),
            0,
            None,
            true,
            Vec::new(),
        ));
    let mut report = cadmpeg_ir::codec::DecodeBody {
        transfer: TRANSFERRED_DESIGN,
        coverage: cadmpeg_ir::report::decode::Coverage::default(),
        losses: Vec::new(),
        notes: Vec::new(),
        transfer_ledger: Default::default(),
    };

    report_gaps(&mut report, &native);

    let loss = report
        .losses
        .iter()
        .find(|loss| loss.code == F3dLossCode::HistoryBindingBudgetExceeded.kind())
        .expect("history binding loss");
    assert_eq!(loss.message, "1 ASM history stream(s) retain only their state headers, with no bulletin boards, history records or historical topology, because their estimated retained size exceeded the decode session's remaining retained-byte allowance.");
}

#[test]
fn recipe_side_search_past_its_work_cap_reports_a_loss() {
    let mut native = F3dNative::default();
    let mut operand: crate::records::topology::face::DesignFaceOperand =
        json_wire::from_value(cadmpeg_core::json!({
            "id": "f3d:test:face-operand#200",
            "scope_record_index": 100,
            "scope_reference_ordinal": 0,
            "record_index": 200,
            "byte_offset": 0,
            "class_tag": "346",
            "paired_byte_offset": 325,
            "paired_class_tag": "262",
            "recipe_record_index": 203,
            "recipe_record_byte_offset": 341,
            "recipe_id": "f3d:test:recipe#201",
            "recipe_prefix_offset": 352,
            "recipe_prefix_bytes": "",
            "recipe_references": [],
            "recipe_kind": "bounded_face",
            "recipe_program_offset": 0,
            "recipe_program": [],
            "recipe_node_offsets": [],
            "recipe_nodes": [],
            "next_record_index": 202,
            "next_byte_offset": 469
        }))
        .expect("face operand");
    // One counted side with 3,000 payload-prefix splits needs more search
    // work than the cap allows.
    let mut program = vec![-1, -1, 2, 1, -1, 0, -1, 1, -1, 2, 5, -1, 7, -1];
    program.extend_from_slice(&[0; 3000]);
    operand
        .recipe_nodes
        .push(crate::records::topology::face::DesignFaceRecipeNode {
            byte_offset: 0,
            end_byte_offset: 4 * u64::try_from(program.len()).unwrap(),
            program,
            recipe_structure: None,
        });
    native.design_face_operands.push(operand);
    let mut report = cadmpeg_ir::codec::DecodeBody {
        transfer: TRANSFERRED_DESIGN,
        coverage: cadmpeg_ir::report::decode::Coverage::default(),
        losses: Vec::new(),
        notes: Vec::new(),
        transfer_ledger: Default::default(),
    };

    report_gaps(&mut report, &native);

    let loss = report
        .losses
        .iter()
        .find(|loss| loss.code == F3dLossCode::RecipeSideSearchBudgetExceeded.kind())
        .expect("recipe search loss");
    assert_eq!(loss.message, "1 Design recipe program(s) retain no recipe structure because their side-sequence search exceeded the local work cap RECIPE_SIDE_SEARCH_WORK (4194304).");
}

#[test]
fn capped_rectangular_pattern_instance_search_reports_a_loss() {
    let mut native = F3dNative::default();
    let mut scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:parameter-scope#10",
        crate::records::feature::scope::DesignFeatureKind::RPattern,
        10,
    );
    if let crate::records::feature::scope::DesignScopePayloadMut::RPattern(slot)
    | crate::records::feature::scope::DesignScopePayloadMut::RectangularPattern(slot) =
        scope.payload_mut()
    {
        *slot = Some(
            crate::records::feature::patterns::DesignRectangularPatternConstruction::try_from(
                crate::records::feature::patterns::DesignRectangularPatternConstructionWire {
                    u_count: 3,
                    v_count: 1,
                    u_extent: 10.0,
                    v_extent: 0.0,
                    owner_record_indices: [11, 12, 13, 14],
                    value_offsets: [101, 102, 103, 104],
                    instances: None,
                    instance_search_cap: Some(
                        crate::records::feature::patterns::RectangularPatternSearchCap::RunWork,
                    ),
                    directions: Vec::new(),
                    secondary_direction: None,
                    distribution: None,
                },
            )
            .unwrap(),
        );
    }
    native.design_parameter_scopes.push(scope);
    let mut report = cadmpeg_ir::codec::DecodeBody {
        transfer: TRANSFERRED_DESIGN,
        coverage: cadmpeg_ir::report::decode::Coverage::default(),
        losses: Vec::new(),
        notes: Vec::new(),
        transfer_ledger: Default::default(),
    };

    report_gaps(&mut report, &native);

    let loss = report
        .losses
        .iter()
        .find(|loss| loss.code == F3dLossCode::FeaturePatternInstanceSearchCapped.kind())
        .expect("pattern instance search loss");
    assert_eq!(loss.message, "1 rectangular pattern(s) have no instance transforms or direction because their instance search exceeded the local cap RECTANGULAR_PATTERN_RUN_WORK (1048576).");
}

#[test]
fn mesh_feature_binds_tessellations_in_design_body_order() {
    let scope_id = "f3d:Design/BulkStream.dat:design-parameter-scope#10";
    let mut scope = DesignParameterScope::empty(
        scope_id,
        crate::records::feature::scope::DesignFeatureKind::BaseMeshFeature,
        10,
    );
    // The feature's owning entity reference is distinct from its scope index.
    scope
        .try_edit(|draft| {
            draft.reference_members = crate::records::identity::ReferenceRun::unlocated(vec![221]);
            draft.layout_fixture_references();
            draft.paired_byte_offset = draft.paired_byte_offset.max(draft.kind_offset + 96);
            draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
            draft.layout_fixture_tail();
        })
        .unwrap();
    let mut features = vec![Feature {
        product_definition: None,
        id: FeatureId::mint("test:model:feature#mesh-import").expect("identity grammar"),
        ordinal: 0,
        name: None,
        suppressed: None,
        dependencies: Default::default(),
        source_properties: std::collections::BTreeMap::new(),
        source_tag: Some("Base Mesh Feature".into()),
        source_text: None,
        source_content: Default::default(),

        evaluation: cadmpeg_ir::features::evaluation::FeatureEvaluation::from_definition(
            FeatureDefinition::Operation(FeatureOperation::Native {
                kind: "Base Mesh Feature".into(),
                parameters: std::collections::BTreeMap::new(),
            }),
        ),
        native_ref: Some(scope_id.into()),
    }];
    let projection = MeshProjection {
        count: 2,
        unjoined: 0,
        tessellations_by_scope: std::collections::HashMap::from([(
            ("f3d:Design/BulkStream.dat".into(), 10),
            vec![
                "test:model:tessellation#z-body".into(),
                "test:model:tessellation#a-body".into(),
            ],
        )]),
    };

    let archive = crate::test_support::zip_fixture::synthetic_f3d(false);
    crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        with_test_ctx(|ctx| {
            super::super::mesh_import::bind_features(
                ctx,
                scan,
                &mut features,
                &[scope],
                &projection,
            )
            .unwrap();
        });
    });

    assert_eq!(
        *features[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::MeshImport {
            tessellations: cadmpeg_ir::features::mesh::MeshSelection::Tessellations(
                vec![
                    cadmpeg_ir::tessellation::TessellationId::mint(
                        "test:model:tessellation#z-body"
                    )
                    .unwrap(),
                    cadmpeg_ir::tessellation::TessellationId::mint(
                        "test:model:tessellation#a-body"
                    )
                    .unwrap(),
                ]
                .try_into()
                .unwrap()
            ),
        })
    );
}

#[test]
fn mesh_texture_ids_resolve_through_design_table_order() {
    use cadmpeg_ir::assets::AssetId;
    use cadmpeg_ir::tessellation::TessellationTextureAssignment;

    let first = AssetId::mint("synthetic:test:id#asset:first").expect("identity grammar");
    let second = AssetId::mint("synthetic:test:id#asset:second").expect("identity grammar");
    let textures = [
        ("resource:first".into(), first.clone()),
        ("resource:second".into(), second.clone()),
        ("resource:third".into(), first.clone()),
    ];
    assert_eq!(
        with_test_ctx(|ctx| mesh_texture_assignments(ctx, Some(&[0, 2, 1, 3, 2]), &textures, 5))
            .expect("texture assignments"),
        vec![
            TessellationTextureAssignment {
                source_id: Some("resource:first".into()),
                texture: first,
                triangles: vec![2],
            },
            TessellationTextureAssignment {
                source_id: Some("resource:second".into()),
                texture: second,
                triangles: vec![1, 4],
            },
            TessellationTextureAssignment {
                source_id: Some("resource:third".into()),
                texture: AssetId::mint("synthetic:test:id#asset:first").expect("identity grammar"),
                triangles: vec![3],
            },
        ]
    );
    assert!(matches!(
        with_test_ctx(|ctx| mesh_texture_assignments(
            ctx,
            Some(&[2]),
            &[(
                "resource:only".into(),
                AssetId::mint("synthetic:test:id#asset:only").expect("identity grammar")
            )],
            1,
        )),
        Err(cadmpeg_core::CodecError::Malformed(_))
    ));
}

#[test]
fn indexed_mesh_channels_project_default_and_override_selectors() {
    let attribute = crate::paramesh::MeshAttribute {
        role: 4,
        resource_guid: None,
        authored_name: None,
        groups: crate::paramesh::UniqueFaceGroups::default(),
        elements: crate::paramesh::MeshElements::Float {
            width: crate::paramesh::FloatWidth::Quad,
            values: (0..80).collect(),
        },
        addressing: crate::paramesh::MeshAttributeAddressing::Corner(vec![0, 2]),
    };
    let mut unresolved = std::collections::BTreeMap::new();
    let channels = {
        mesh_attribute_channels(&[attribute], 3, &[[0, 1, 2]], &mut unresolved)
            .expect("mesh attribute budget")
    };

    assert!(unresolved.is_empty());
    assert_eq!(channels.len(), 1);
    assert!(matches!(
        wire::field::<cadmpeg_ir::tessellation::ChannelAddressing>(&channels[0], "addressing"),
        cadmpeg_ir::tessellation::ChannelAddressing::Corner { .. }
    ));
    assert_eq!(channels[0].count(), 5);
    assert_eq!(channels[0].indices(), [3, 1, 4]);
    assert_eq!(channels[0].data(), (0..80).collect::<Vec<_>>());
}

#[test]
fn mesh_texture_bytes_refuse_one_byte_below_their_retained_ceiling() {
    use std::io::{Cursor, Write};

    const ENTRY: &str = "FusionAssetName[Active]/Textures/a.png";
    const DATA: &[u8] = b"PNG texture";
    let stored = crate::zip_write::file_options(zip::CompressionMethod::Stored);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    crate::test_support::manifest_fixture::write_synthetic_manifests(&mut zip, stored);
    zip.start_file(ENTRY, stored).unwrap();
    zip.write_all(DATA).unwrap();
    let archive = zip.finish().unwrap().into_inner();
    // The filename record holds the fixed prefix and the UTF-16 filename.
    let record = crate::records::mesh::DesignMeshRecordIdentity::new(
        crate::records::references::DesignClassTag::try_from("256".to_owned()).unwrap(),
        8,
        300,
        u64::try_from(crate::layout::paramesh_texture_filename_prefix::LEN + 2 * "a.png".len())
            .unwrap(),
    )
    .unwrap();
    let file = crate::records::mesh::DesignMeshTextureFile::new(record, "a.png", ENTRY.to_owned())
        .unwrap();
    let asset = cadmpeg_ir::assets::AssetId::mint("synthetic:test:id#asset:texture").unwrap();
    let ceiling = u64::try_from(DATA.len()).unwrap();
    crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        for (limit, admitted) in [(ceiling, true), (ceiling - 1, false)] {
            let arena = cadmpeg_core::decode::DecodeArena::new();
            let mut policy = cadmpeg_core::decode::DecodePolicy::service();
            policy.limits.max_retained_bytes = limit;
            let (ctx, _) =
                cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
            let result = mesh_texture_asset(&ctx, scan, &file, &asset);
            if admitted {
                let projected = result.unwrap();
                assert_eq!(projected.id, asset);
                assert_eq!(
                    projected.native_ref.as_deref(),
                    Some("f3d:FusionAssetName[Active]/Textures/a.png:mesh-texture#0")
                );
            } else {
                assert!(matches!(
                    result,
                    Err(cadmpeg_core::CodecError::ResourceLimit(limit))
                        if limit.dimension
                            == cadmpeg_core::decode::ResourceDimension::RetainedBytes
                            && limit.operation == "retain F3D mesh texture bytes"
                ));
            }
        }
    });
}

#[test]
fn refused_edge_flange_payload_reports_its_retained_scope_loss() {
    let mut native = F3dNative::default();
    native
        .design_parameter_scopes
        .push(DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:parameter-scope#70",
            crate::records::feature::scope::DesignFeatureKind::EdgeFlange,
            70,
        ));
    let mut report = cadmpeg_ir::codec::DecodeBody {
        transfer: TRANSFERRED_DESIGN,
        coverage: cadmpeg_ir::report::decode::Coverage::default(),
        losses: Vec::new(),
        notes: Vec::new(),
        transfer_ledger: Default::default(),
    };
    report_gaps(&mut report, &native);
    assert!(report.losses.iter().any(|loss| loss.code
        == F3dLossCode::FeatureScopePayloadUninterpreted.kind()
        && loss.message.starts_with("1 native feature scope(s)")));
}

#[test]
fn emboss_native_and_refused_prefixes_have_exact_scope_losses() {
    use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    let mut native = crate::native::F3dNative::default();
    let mut scope = DesignParameterScope::empty(
        "f3d:Design1/BulkStream.dat:design-parameter-scope#0",
        DesignFeatureKind::Emboss,
        40,
    );
    native.design_parameter_scopes.push(scope.clone());
    let mut report = cadmpeg_ir::codec::DecodeBody::new(TRANSFERRED_DESIGN);
    report_gaps(&mut report, &native);
    assert_eq!(
        report
            .losses
            .iter()
            .filter(|loss| loss.code == F3dLossCode::EmbossPrefixUnparsed.kind())
            .count(),
        1
    );
    scope
        .try_edit(|draft| {
            draft.frame_length = 430;
            draft.paired_byte_offset = 430;
            draft.reference_count_offset = 235;
            draft.reference_members = crate::records::identity::ReferenceRun::unlocated(vec![
                41, 44, 48, 51, 60, 63, 66, 69, 72,
            ]);
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
            draft.payload = crate::records::feature::scope::DesignScopePayload::Emboss(Some(
                json_wire::from_value(cadmpeg_core::json!({
                    "control_words": [7, 9], "native_pair": [17, 23],
                    "depth_owner": {"value": 60, "offset": 29},
                    "auxiliary_group": {"value": 72, "offset": 40},
                    "horizontal_owner": {"value": 63, "offset": 51},
                    "rotation_owner": {"value": 69, "offset": 82},
                    "face_group": {"value": 48, "offset": 93},
                    "vertical_owner": {"value": 66, "offset": 104},
                    "profile_group": {"value": 41, "offset": 119}
                }))
                .unwrap(),
            ));
        })
        .unwrap();
    native.design_parameter_scopes = vec![scope];
    let mut report = cadmpeg_ir::codec::DecodeBody::new(TRANSFERRED_DESIGN);
    report_gaps(&mut report, &native);
    assert_eq!(
        report
            .losses
            .iter()
            .filter(|loss| loss.code == F3dLossCode::EmbossControlsNative.kind())
            .count(),
        1
    );
    assert!(!report
        .losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::EmbossPrefixUnparsed.kind()));
    let retained = report
        .losses
        .iter()
        .find(|loss| loss.code == F3dLossCode::EmbossControlsNative.kind())
        .unwrap();
    assert!(retained
        .message
        .contains(&native.design_parameter_scopes[0].id));
    for carrier in [
        "control words",
        "native pairs",
        "scalar-owner links",
        "selection links",
        "contour membership",
        "placement",
    ] {
        assert!(retained.message.contains(carrier));
    }
}

#[test]
fn stored_body_scope_keeps_opaque_payload_loss_after_history_projection() {
    use crate::records::feature::scope::DesignFeatureKind;
    let scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#90",
        DesignFeatureKind::BaseFeature,
        90,
    );
    let box_scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#91",
        DesignFeatureKind::BoxPrimitive,
        91,
    );
    let mut native = F3dNative::default();
    native.design_parameter_scopes.push(scope);
    native.design_parameter_scopes.push(box_scope);
    let mut report = cadmpeg_ir::codec::DecodeBody {
        transfer: TRANSFERRED_DESIGN,
        coverage: Default::default(),
        losses: Vec::new(),
        notes: Vec::new(),
        transfer_ledger: Default::default(),
    };
    report_gaps(&mut report, &native);
    assert!(report
        .losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::FeatureScopePayloadUninterpreted.kind()));
}

#[test]
fn refused_assemble_payloads_report_the_retained_scope_loss() {
    let mut native = F3dNative::default();
    for index in [70, 71] {
        native
            .design_parameter_scopes
            .push(DesignParameterScope::empty(
                &format!("f3d:Design/BulkStream.dat:parameter-scope#{index}"),
                crate::records::feature::scope::DesignFeatureKind::Assemble,
                index,
            ));
    }
    let mut report = cadmpeg_ir::codec::DecodeBody {
        transfer: TRANSFERRED_DESIGN,
        coverage: Default::default(),
        losses: Vec::new(),
        notes: Vec::new(),
        transfer_ledger: Default::default(),
    };
    report_gaps(&mut report, &native);
    let losses = report
        .losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::FeatureScopePayloadUninterpreted.kind())
        .collect::<Vec<_>>();
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].message, "2 native feature scope(s) retain their source envelope without interpreted specialized operation data.");
}
#[test]
fn file_root_mesh_bodies_belong_to_the_stated_root() {
    use cadmpeg_ir::tessellation::{Meshed, Tessellation, TessellationMesh};
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut ir = cadmpeg_ir::CadIr::empty();
    let root: cadmpeg_ir::ids::ProductDefinitionId =
        "f3d:test:product-definition#component".try_into().unwrap();
    ir.model
        .product_definitions
        .push(cadmpeg_ir::products::ProductDefinition::root(
            root.clone(),
            cadmpeg_ir::products::ExternalDocument::default(),
        ));
    ir.model.tessellations.push(
        Tessellation::new(
            "f3d:test:mesh-body#0".try_into().unwrap(),
            TessellationMesh::List {
                vertices: vec![
                    cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
                    cadmpeg_ir::math::Point3::new(1.0, 0.0, 0.0),
                    cadmpeg_ir::math::Point3::new(0.0, 1.0, 0.0),
                ],
                triangles: vec![[0, 1, 2]],
            },
            Vec::new(),
        )
        .unwrap()
        .with_of(Meshed::definition(crate::tree::file_root_id())),
    );
    crate::tree::state_root_definition(&ctx, &mut ir).unwrap();
    assert_eq!(ir.model.product_definitions.len(), 1);
    assert_eq!(ir.model.tessellations[0].of, Meshed::definition(root));
}

#[test]
fn a_linked_reverse_normal_scope_without_a_timeline_position_charges_a_loss() {
    use crate::test_support::reverse_normal::{linked, timeline};
    const LINK: &str = "180f14e0-154e-434b-acff-8bfbd101803c";
    const OTHER_LINK: &str = "2a6b1c7d-0e3f-4a5b-9c8d-7e6f5a4b3c2d";
    const ORDERED_LINK: &str = "3c7d2e8f-1a4b-4c6d-8e9f-0a1b2c3d4e5f";
    let mut native = F3dNative::default();
    native.design_parameter_scopes = vec![
        linked(100, Some(LINK)),
        linked(200, Some(LINK)),
        linked(250, Some(LINK)),
        linked(400, Some(OTHER_LINK)),
        linked(500, Some(ORDERED_LINK)),
        linked(550, Some(ORDERED_LINK)),
        linked(600, Some(ORDERED_LINK)),
    ];
    native.design_feature_timelines = vec![timeline(&[100, 200, 500])];
    let mut report = cadmpeg_ir::codec::DecodeBody {
        transfer: TRANSFERRED_DESIGN,
        coverage: cadmpeg_ir::report::decode::Coverage::default(),
        losses: Vec::new(),
        notes: Vec::new(),
        transfer_ledger: Default::default(),
    };

    report_gaps(&mut report, &native);

    let messages = |code: F3dLossCode| {
        report
            .losses
            .iter()
            .filter(|loss| loss.code == code.kind())
            .map(|loss| loss.message.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        messages(F3dLossCode::FeatureReverseNormalLinkShared),
        [format!(
            "Reverse Normal scope {} with link {LINK} takes no timeline position: several timeline items carry that link.",
            native.design_parameter_scopes[2].id
        )]
    );
    assert_eq!(
        messages(F3dLossCode::FeatureReverseNormalLinkUnplaced),
        [format!(
            "Reverse Normal scope {} with link {OTHER_LINK} takes no timeline position: no timeline item carries that link.",
            native.design_parameter_scopes[3].id
        )]
    );
    assert_eq!(
        messages(F3dLossCode::FeatureReverseNormalLinkOrderAssumed),
        [5, 6].map(|at| format!(
            "Reverse Normal scope {} with link {ORDERED_LINK} takes its timeline position by record order among the linked scopes of its timeline item.",
            native.design_parameter_scopes[at].id
        ))
    );
}
