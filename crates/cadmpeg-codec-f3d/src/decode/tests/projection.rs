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
use cadmpeg_ir::report::decode::DecodeTransfer;

use super::super::{mesh_texture_assignments, report_design_projection_gaps};
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::native::F3dNative;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
const TRANSFERRED_DESIGN: DecodeTransfer = DecodeTransfer::at(DecodeDepth::Design, true);

fn with_test_ctx<T>(run: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> T) -> T {
    cadmpeg_core::decode::test_support::with_decode_context(
        &[0],
        &cadmpeg_core::decode::DecodePolicy::default(),
        run,
    )
}

fn report_gaps(report: &mut cadmpeg_ir::codec::DecodeBody, native: &F3dNative) {
    report_design_projection_gaps(
        report,
        native,
        &crate::design::sketches::Sketches::default(),
    );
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
    let mut report = cadmpeg_ir::codec::DecodeBody::new(TRANSFERRED_DESIGN);

    report_gaps(&mut report, &native);

    let loss = report
        .losses
        .iter()
        .find(|loss| loss.code == F3dLossCode::SketchGeometryFlagUnprojected.kind())
        .expect("sketch geometry flag loss");
    assert!(loss
        .message
        .contains(&native.design_sketch_placements[0].id));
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
    let mut report = cadmpeg_ir::codec::DecodeBody::new(TRANSFERRED_DESIGN);

    report_gaps(&mut report, &native);

    let loss = report
        .losses
        .iter()
        .find(|loss| loss.code == F3dLossCode::HistoryBindingBudgetExceeded.kind())
        .expect("history binding loss");
    assert!(loss.message.contains("f3d:test:asm-history#0"));
}

#[test]
fn recipe_side_search_past_its_work_cap_reports_a_loss() {
    let mut native = F3dNative::default();
    let mut operand: cadmpeg_f3d_native::records::topology::face::DesignFaceOperand =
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
    let mut program = vec![-1, -1, 2, 1, -1, 0, -1, 2, -1, 2, 5, -1, 7, -1];
    for _ in 0..950 {
        program.extend_from_slice(&[1, 0, 1, 1, 1, 1, 1, 1, 1, 0, 2, -1, 0, 0, -1]);
    }
    let structure = crate::design::decode::operands::recipe_structure::scan_face_recipe_node(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &program,
        &mut operand.recipe_search_exhaustions,
    )
    .unwrap();
    assert!(structure.is_none());
    native.design_face_operands.push(operand);
    let mut report = cadmpeg_ir::codec::DecodeBody::new(TRANSFERRED_DESIGN);

    report_gaps(&mut report, &native);

    let loss = report
        .losses
        .iter()
        .find(|loss| loss.code == F3dLossCode::RecipeSideSearchBudgetExceeded.kind())
        .expect("recipe search loss");
    assert!(loss.message.contains("f3d:test:face-operand#200"));
}

#[test]
fn a_sketch_derivation_whose_recipe_search_stopped_reports_a_loss() {
    let mut native = F3dNative::default();
    native.sketch_derivations.push(
        cadmpeg_f3d_native::records::sketch_geometry::SketchDerivation {
            id: "f3d:test:sketch-derivation#100".to_owned(),
            record_index: 100,
            byte_offset: 100,
            version: 1,
            projected: true,
            kind: 3,
            sketch_reference: 1,
            source_reference: 2,
            results: Vec::new(),
            resolved_source: None,
            resolved_sketch_source: None,
            datum_source: None,
            sibling_candidates: Vec::new(),
            recipe_search_exhausted: true,
            sibling_occurrence_records: Vec::new(),
            assumed_source: None,
            source_places: None,
        },
    );
    let mut report = cadmpeg_ir::codec::DecodeBody::new(TRANSFERRED_DESIGN);

    report_gaps(&mut report, &native);

    let loss = report
        .losses
        .iter()
        .find(|loss| loss.code == F3dLossCode::FaceRecipeMatchWorkExceeded.kind())
        .expect("stopped derivation loss");
    assert!(loss.message.contains("f3d:test:sketch-derivation#100"));
}

#[test]
fn capped_rectangular_pattern_instance_search_reports_a_loss() {
    let mut native = F3dNative::default();
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:parameter-scope#10",
        cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::RPattern,
        10,
    )
    .unwrap();
    if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::RPattern(slot)
    | cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::RectangularPattern(
        slot,
    ) = scope.payload_mut()
    {
        *slot = Some(
            cadmpeg_f3d_native::records::feature::patterns::DesignRectangularPatternConstruction::try_from(
                cadmpeg_f3d_native::records::feature::patterns::DesignRectangularPatternConstructionWire {
                    u_count: 3,
                    v_count: 1,
                    u_extent: 10.0,
                    v_extent: 0.0,
                    owner_record_indices: [11, 12, 13, 14],
                    value_offsets: [101, 102, 103, 104],
                    instances: None,
                    instance_search_cap: Some(
                        cadmpeg_f3d_native::records::feature::patterns::RectangularPatternSearchCap::RunWork,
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
    let mut report = cadmpeg_ir::codec::DecodeBody::new(TRANSFERRED_DESIGN);

    report_gaps(&mut report, &native);

    let loss = report
        .losses
        .iter()
        .find(|loss| loss.code == F3dLossCode::FeaturePatternInstanceSearchCapped.kind())
        .expect("pattern instance search loss");
    assert!(loss
        .message
        .contains("f3d:Design/BulkStream.dat:parameter-scope#10"));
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
        (
            vec![
                TessellationTextureAssignment {
                    source_id: Some("resource:first".into()),
                    triangles: vec![2],
                    ..TessellationTextureAssignment::new(first)
                },
                TessellationTextureAssignment {
                    source_id: Some("resource:second".into()),
                    triangles: vec![1, 4],
                    ..TessellationTextureAssignment::new(second)
                },
                TessellationTextureAssignment {
                    source_id: Some("resource:third".into()),
                    triangles: vec![3],
                    ..TessellationTextureAssignment::new(
                        AssetId::mint("synthetic:test:id#asset:first").expect("identity grammar")
                    )
                },
            ],
            0
        )
    );
    let only = AssetId::mint("synthetic:test:id#asset:only").expect("identity grammar");
    let assigned = |numbers: &[u32]| {
        let textures = [("resource:only".into(), only.clone())];
        let (assigned, unresolved) =
            with_test_ctx(|ctx| mesh_texture_assignments(ctx, Some(numbers), &textures, 2))
                .unwrap();
        let triangles = assigned.into_iter().flat_map(|texture| texture.triangles);
        (triangles.collect::<Vec<_>>(), unresolved)
    };
    assert_eq!(assigned(&[2, 1]), (vec![1], 1));
    assert_eq!(assigned(&[1]), (vec![], 2));
}

#[test]
fn emboss_native_and_refused_prefixes_have_exact_scope_losses() {
    use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    let mut native = cadmpeg_f3d_native::native::F3dNative::default();
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design1/BulkStream.dat:design-parameter-scope#0",
        DesignFeatureKind::Emboss,
        40,
    )
    .unwrap();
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
    crate::test_support::read_emboss_construction(&mut scope, [7, 9]);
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
fn a_paste_object_whose_owned_scope_names_its_sources_has_no_scope_loss() {
    use crate::design::feature_project::paste_copy::tests::paste_scope;
    let uninterpreted = |sources: &[u64], object_record: u32| {
        let owned = paste_scope(sources, &[30]);
        let stream = cadmpeg_f3d_native::ids::native_stream(&owned.id).unwrap();
        let object = DesignParameterScope::try_empty(
            &format!("{stream}:design-parameter-scope#90"),
            cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::CopyPasteBodies,
            object_record,
        )
        .unwrap();
        let mut native = F3dNative::default();
        native.design_parameter_scopes.extend([owned, object]);
        let mut report = cadmpeg_ir::codec::DecodeBody::new(TRANSFERRED_DESIGN);
        report_gaps(&mut report, &native);
        report
            .losses
            .iter()
            .any(|loss| loss.code == F3dLossCode::FeatureScopePayloadUninterpreted.kind())
    };
    assert!(!uninterpreted(&[20], 9));
    assert!(uninterpreted(&[], 9));
    assert!(uninterpreted(&[20], 10));
}

#[test]
fn refused_assemble_payloads_report_the_retained_scope_loss() {
    let mut native = F3dNative::default();
    for index in [70, 71] {
        native.design_parameter_scopes.push(
            DesignParameterScope::try_empty(
                &format!("f3d:Design/BulkStream.dat:parameter-scope#{index}"),
                cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Assemble,
                index,
            )
            .unwrap(),
        );
    }
    let mut report = cadmpeg_ir::codec::DecodeBody::new(TRANSFERRED_DESIGN);
    report_gaps(&mut report, &native);
    let losses = report
        .losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::FeatureScopePayloadUninterpreted.kind())
        .collect::<Vec<_>>();
    assert_eq!(losses.len(), 1);
    for scope in &native.design_parameter_scopes {
        assert!(losses[0].message.contains(&scope.id));
    }
}

#[test]
fn a_linked_reverse_normal_scope_without_a_timeline_position_charges_a_loss() {
    use crate::test_support::reverse_normal::{linked, timeline};
    const LINK: &str = "180f14e0-154e-434b-acff-8bfbd101803c";
    const OTHER_LINK: &str = "2a6b1c7d-0e3f-4a5b-9c8d-7e6f5a4b3c2d";
    let mut native = F3dNative::default();
    native.design_parameter_scopes = vec![
        linked(100, Some(LINK)),
        linked(200, Some(LINK)),
        linked(250, Some(LINK)),
        linked(400, Some(OTHER_LINK)),
    ];
    native.design_feature_timelines = vec![timeline(&[100, 200])];
    let mut report = cadmpeg_ir::codec::DecodeBody::new(TRANSFERRED_DESIGN);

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
}

#[test]
fn an_emboss_scope_without_a_timeline_position_is_uninterpreted() {
    use crate::test_support::reverse_normal::{timeline, STREAM};
    use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
    let mut native = F3dNative::default();
    native.design_parameter_scopes = [100, 200]
        .map(|record_index| {
            DesignParameterScope::try_empty(
                &format!("{STREAM}:design-parameter-scope#{record_index}"),
                DesignFeatureKind::Emboss,
                record_index,
            )
            .unwrap()
        })
        .to_vec();
    for (timelines, unpositioned) in [
        (vec![timeline(&[100, 200])], None),
        (vec![timeline(&[100])], Some("1 native feature scope(s)")),
        (vec![timeline(&[300])], Some("2 native feature scope(s)")),
    ] {
        native.design_feature_timelines = timelines;
        let mut report = cadmpeg_ir::codec::DecodeBody::new(TRANSFERRED_DESIGN);
        report_gaps(&mut report, &native);
        let counted = report
            .losses
            .iter()
            .filter(|loss| loss.code == F3dLossCode::FeatureScopePayloadUninterpreted.kind())
            .map(|loss| loss.message.as_str())
            .collect::<Vec<_>>();
        assert_eq!(counted.len(), usize::from(unpositioned.is_some()));
        for message in counted {
            assert!(message.contains(&native.design_parameter_scopes[1].id));
            assert_eq!(
                message.contains(&native.design_parameter_scopes[0].id),
                unpositioned == Some("2 native feature scope(s)")
            );
        }
    }
}

#[test]
fn an_emboss_is_interpreted_when_its_profile_face_and_depth_are_stated() {
    let sketch = cadmpeg_core::json!({"kind": "sketch", "value": "f3d:model:sketch#1"});
    let unnamed = cadmpeg_core::json!({"kind": "native", "value": {}});
    let resolved = cadmpeg_core::json!([{"kind": "face", "value": "f3d:brep:entity#1"}]);
    let named = |target: &serde_json::Value| cadmpeg_core::json!({"kind": "named", "value": [{"target": target}]});
    let face = cadmpeg_core::json!({
        "kind": "named",
        "value": [{"target": unnamed, "resolved": resolved}]
    });
    let unread = cadmpeg_core::json!({"kind": "unread"});
    let empty = cadmpeg_core::json!({"kind": "named", "value": []});
    let sunk = cadmpeg_core::json!({"kind": "engrave", "value": {"depth": {
        "kind": "negated", "value": "f3d:model:parameter#1"
    }}});
    let unread_depth = cadmpeg_core::json!({"kind": "native", "value": "f3d:wrap_unresolved"});
    for (label, profile, face, effect, stated) in [
        ("stated", named(&sketch), face.clone(), &sunk, true),
        ("unread profile", unread.clone(), face.clone(), &sunk, false),
        (
            "unnamed profile",
            named(&unnamed),
            face.clone(),
            &sunk,
            false,
        ),
        ("empty profile", empty.clone(), face.clone(), &sunk, false),
        ("unread face", named(&sketch), unread, &sunk, false),
        ("empty face", named(&sketch), empty, &sunk, false),
        (
            "unresolved face",
            named(&sketch),
            named(&unnamed),
            &sunk,
            false,
        ),
        ("unread depth", named(&sketch), face, &unread_depth, false),
    ] {
        let feature = json_wire::from_value(cadmpeg_core::json!({
            "id": "f3d:model:feature#1",
            "native_ref": "f3d:Design1/BulkStream.dat:design-parameter-scope#0",
            "definition": {"operation": {"kind": "emboss", "value": {
                "profile": {"at": {"kind": "input"}, "picks": profile},
                "face": {"at": {"kind": "input"}, "picks": face},
                "effect": effect,
                "native_options": {},
                "source_settings": {}
            }}}
        }))
        .expect("emboss feature");
        let mut ir = cadmpeg_ir::CadIr::empty();
        ir.design.features.push(feature);
        let mut losses = Vec::new();
        crate::decode::report_unstated_embosses(&ir, &mut losses);
        let counted = losses
            .iter()
            .any(|loss| loss.code == F3dLossCode::FeatureScopePayloadUninterpreted.kind());
        assert_eq!(counted, !stated, "{label}");
        for loss in losses
            .iter()
            .filter(|loss| loss.code == F3dLossCode::FeatureScopePayloadUninterpreted.kind())
        {
            assert!(loss.message.contains(ir.design.features[0].id.as_str()));
        }
    }
}
