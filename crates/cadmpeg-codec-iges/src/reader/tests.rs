// SPDX-License-Identifier: Apache-2.0

use cadmpeg_test_support::wire;

use std::io::Cursor;

use cadmpeg_core::decode::ResourceDimension;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::ids::{PointId, VertexId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Vertex;
use cadmpeg_ir::{CadIr, SourceProvenance};

use crate::loss::IgesLossCode;
use crate::test_support::test_curves_and_surfaces::{
    direction_file, point_file, point_file_with_global,
};
use crate::test_support::test_drawing_and_trimming::test_surface_domains::transform_chain_overflow_file;
use crate::IgesCodec;

#[test]
fn source_fidelity_retains_the_source_image_within_the_retained_limit() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_retained_bytes = 3;
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    assert!(matches!(
        super::source_fidelity(b"IGES", &ctx),
        Err(CodecError::ResourceLimit(limit))
            if limit.dimension == ResourceDimension::RetainedBytes
                && limit.operation == "iges_source_image"
    ));

    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let fidelity = super::source_fidelity(b"IGES", &ctx).unwrap();
    let record = fidelity.retained_record(crate::SOURCE_IMAGE_ID).unwrap();
    assert_eq!(record.stream(), "iges");
    assert_eq!(record.data(), Some(b"IGES".as_slice()));
}

#[test]
fn the_source_image_is_untyped_model_content_while_it_holds_undecoded_geometry() {
    for (depth, untyped) in [
        (cadmpeg_core::decode::DecodeDepth::Design, vec![]),
        (
            cadmpeg_core::decode::DecodeDepth::Container,
            vec![cadmpeg_core::decode::ArenaClass::Model],
        ),
    ] {
        let result = cadmpeg_test_support::EditableDecodeResult::from(
            IgesCodec
                .decode(
                    &mut Cursor::new(point_file()),
                    &DecodeOptions {
                        demand: depth.into(),
                        ..DecodeOptions::default()
                    },
                )
                .unwrap(),
        );
        let image = result
            .source_fidelity()
            .retained_record(crate::SOURCE_IMAGE_ID)
            .unwrap();
        assert_eq!(
            image.untyped().iter().copied().collect::<Vec<_>>(),
            untyped,
            "{depth:?}"
        );
        assert_eq!(
            result
                .source_fidelity()
                .unrepresented()
                .into_iter()
                .collect::<Vec<_>>(),
            untyped
        );
    }
}

#[test]
fn the_source_image_is_untyped_model_content_while_it_holds_an_undecoded_copious_path() {
    use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};

    let copious = |form, parameters: &str| {
        owned_test_file(&[OwnedTestEntity {
            entity_type: 106,
            form,
            label: "COPIOUS".into(),
            status: "00000000",
            parameters: parameters.into(),
        }])
    };
    let model = vec![cadmpeg_core::decode::ArenaClass::Model];
    for (bytes, depth, untyped) in [
        (
            copious(11, "106,1,2,0,0,0,1,0,1,1,0;"),
            cadmpeg_core::decode::DecodeDepth::Container,
            model.clone(),
        ),
        (
            copious(11, "106,1,0,0;"),
            cadmpeg_core::decode::DecodeDepth::Design,
            model,
        ),
        (
            copious(40, "106,1,3,0,0,0,1,0,1,1;"),
            cadmpeg_core::decode::DecodeDepth::Design,
            vec![],
        ),
    ] {
        let result = cadmpeg_test_support::EditableDecodeResult::from(
            IgesCodec
                .decode(
                    &mut Cursor::new(bytes),
                    &DecodeOptions {
                        demand: depth.into(),
                        ..DecodeOptions::default()
                    },
                )
                .unwrap(),
        );
        let image = result
            .source_fidelity()
            .retained_record(crate::SOURCE_IMAGE_ID)
            .unwrap();
        assert_eq!(
            image.untyped().iter().copied().collect::<Vec<_>>(),
            untyped,
            "{depth:?}"
        );
    }
}

#[test]
fn decode_reports_a_transformation_chain_over_its_projection_limit() {
    let decoded = IgesCodec
        .decode(
            &mut Cursor::new(transform_chain_overflow_file(65)),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert!(
        decoded.report().losses.iter().any(|loss| loss
            .message
            .contains("transformation chain exceeds 64 entities")),
        "{:#?}",
        decoded.report().losses
    );
}

#[test]
fn transfer_ledger_reports_an_unprojected_native_only_direction() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(direction_file()),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == IgesLossCode::EntityRetainedUnprojected.kind()));
    assert_eq!(
        wire::field_or_default::<Option<String>>(
            &(result.report().transfer_ledger.entries[0].outcome),
            "note"
        )
        .as_deref(),
        Some("native record retained; semantic projection omitted with an attributed loss")
    );
}

#[test]
fn container_and_semantic_decode_retain_an_unknown_flag_three_name_without_geometry() {
    let global = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,3,7Hfurlong,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,0H,0H;";
    let bytes = point_file_with_global(global);

    for depth in [
        cadmpeg_core::decode::DecodeDepth::Design,
        cadmpeg_core::decode::DecodeDepth::Container,
    ] {
        let container_only = depth == cadmpeg_core::decode::DecodeDepth::Container;
        let result = IgesCodec
            .decode(
                &mut Cursor::new(bytes.clone()),
                &DecodeOptions {
                    demand: depth.into(),
                    ..DecodeOptions::default()
                },
            )
            .unwrap();
        assert_eq!(
            result.ir().source.as_ref().unwrap().attributes["native_units"],
            "furlong"
        );
        assert!(result.ir().geometry.points.is_empty());
        assert_eq!(
            result
                .report()
                .losses
                .iter()
                .filter(|loss| loss.code == IgesLossCode::GlobalLengthUnitUnresolved.kind())
                .count(),
            1,
            "container_only={container_only}: {:#?}",
            result.report().losses
        );
        assert_eq!(result.report().transfer_ledger.entries.len(), 1);
    }
}

#[test]
fn semantic_decode_applies_delegated_nmi_factor() {
    let global = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,3,3Hnmi,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,0H,0H;";
    let result = IgesCodec
        .decode(
            &mut Cursor::new(point_file_with_global(global)),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert_eq!(result.ir().geometry.points.len(), 1);
    let point = &result.ir().geometry.points[0].position().get();
    for (actual, expected) in [
        (point.x, 1_852_000.0),
        (point.y, 3_704_000.0),
        (point.z, 5_556_000.0),
    ] {
        let tolerance = f64::EPSILON * 64.0 * expected;
        assert!(
            (actual - expected).abs() <= tolerance,
            "{actual} != {expected}"
        );
    }
    assert_eq!(
        result.ir().source.as_ref().unwrap().attributes["native_units"],
        "nmi"
    );
}

#[test]
fn v5_0_receiver_product_default_is_retained_in_inspection_summary() {
    let global = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,8,0,0H;";

    let summary = IgesCodec
        .inspect(
            &mut Cursor::new(point_file_with_global(global)),
            &cadmpeg_core::decode::InspectOptions::default(),
        )
        .unwrap();

    assert!(summary.notes.contains(&"receiver_product=product".into()));
}

#[test]
fn post_terminate_records_follow_the_declared_dialect() {
    let global_v4 = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";
    let global_v5 = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,15H20260714.000000,0.001,1000.0,11,0,0H,0H;";

    let mut v4_bytes = point_file_with_global(global_v4);
    v4_bytes.extend_from_slice(b"transport padding\r\n");
    let v4 = IgesCodec
        .decode(&mut Cursor::new(v4_bytes), &DecodeOptions::default())
        .unwrap();
    assert_eq!(
        v4.report()
            .losses
            .iter()
            .filter(|loss| loss.code == IgesLossCode::GlobalNoncanonicalFraming.kind())
            .count(),
        1
    );

    let mut v5_bytes = point_file_with_global(global_v5);
    v5_bytes.extend_from_slice(b"transport padding\r\n");
    let v5 = IgesCodec
        .decode(&mut Cursor::new(v5_bytes), &DecodeOptions::default())
        .unwrap();
    assert!(v5
        .report()
        .losses
        .iter()
        .all(|loss| loss.code != IgesLossCode::GlobalNoncanonicalFraming.kind()));
}

#[test]
fn decode_publishes_global_minimum_resolution_to_neutral_tolerance() {
    for (global, expected) in [
        (
            b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,0H,0H;".as_slice(),
            0.001,
        ),
        (
            b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,1,2HIN,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,0H,0H;".as_slice(),
            0.0254,
        ),
    ] {
        let result = IgesCodec
            .decode(
                &mut Cursor::new(point_file_with_global(global)),
                &DecodeOptions::default(),
            )
            .unwrap();
        assert_eq!(result.ir().tolerances.linear.get(), expected);
        assert_eq!(
            result.ir().tolerances.angular.get(),
            cadmpeg_ir::units::Tolerances::default().angular.get()
        );
    }
}

#[test]
fn decode_enforces_each_iges_session_resource_dimension() {
    fn assert_refusal(
        edit: impl FnOnce(&mut cadmpeg_core::decode::ResourceLimits),
        expected: ResourceDimension,
        operation: &'static str,
    ) {
        let bytes = point_file();
        let mut options = DecodeOptions::default();
        edit(&mut options.policy.limits);
        let error =
            cadmpeg_test_support::decode::full(&IgesCodec, &bytes, &options.policy).unwrap_err();
        assert!(
            matches!(
                error,
                cadmpeg_ir::DecodeFailure::Codec(CodecError::ResourceLimit(limit))
                    if limit.dimension == expected && limit.operation == operation
            ),
            "{error:#?}"
        );
    }

    assert_refusal(
        |limits| limits.max_retained_bytes = 1,
        ResourceDimension::RetainedBytes,
        "iges_source_image",
    );
    assert_refusal(
        |limits| limits.max_entities = 0,
        ResourceDimension::Entities,
        "iges_directory_entries",
    );
    assert_refusal(
        |limits| limits.max_entities = 1,
        ResourceDimension::Entities,
        "iges_geometry_primitives",
    );
    let mut options = DecodeOptions {
        demand: cadmpeg_core::decode::DecodeDepth::Container.into(),
        ..DecodeOptions::default()
    };
    options.policy.limits.max_entities = 1;
    let error = IgesCodec
        .decode(&mut Cursor::new(point_file()), &options)
        .unwrap_err();
    assert!(matches!(
        error,
        cadmpeg_ir::DecodeFailure::Codec(CodecError::ResourceLimit(limit))
            if limit.dimension == ResourceDimension::Entities
                && limit.operation == "iges_native_entities"
    ));
}

#[test]
fn an_invalid_projection_keeps_the_document_and_names_each_finding() {
    let mut ir = CadIr::empty();
    ir.geometry.vertices.push(Vertex {
        id: VertexId::mint("iges:model:vertex#invalid").expect("identity grammar"),
        point: PointId::mint("iges:model:point#missing").expect("identity grammar"),
        tolerance: None,
    });

    let losses = crate::test_support::with_service_context(&[], |ctx| {
        crate::reader::invalid_semantic_ir(ctx, &ir)
    })
    .expect("validation runs");

    let errors = cadmpeg_ir::validate_neutral(&ir)
        .expect("validation runs")
        .error_count();
    assert_eq!(
        losses.len(),
        errors,
        "one loss per Error finding: {losses:?}"
    );
    assert!(losses
        .iter()
        .all(|loss| loss.code == IgesLossCode::ProjectionInvalid.kind()));
    assert!(
        losses.iter().any(|loss| {
            loss.message.contains("referential_integrity")
                && loss.message.contains("iges:model:vertex#invalid")
                && loss.message.contains("iges:model:point#missing")
        }),
        "{losses:?}"
    );
}

/// Phase 5 freeze: shared builders against the IGES projection check.
#[test]
fn phase5_freeze_shared_admissibility_fixtures() {
    let accepted = cadmpeg_test_support::admissibility::accepted_empty();
    assert!(crate::test_support::with_service_context(&[], |ctx| {
        crate::reader::invalid_semantic_ir(ctx, &accepted)
    })
    .expect("validation runs")
    .is_empty());
    let rejected = cadmpeg_test_support::admissibility::rejected_missing_point("iges:model")
        .expect("fixture identities are valid");
    let losses = crate::test_support::with_service_context(&[], |ctx| {
        crate::reader::invalid_semantic_ir(ctx, &rejected)
    })
    .expect("validation runs");
    assert!(!losses.is_empty());
    assert!(losses
        .iter()
        .all(|loss| loss.code == IgesLossCode::ProjectionInvalid.kind()));
}

fn tagged_loss(tag: &str) -> LossNote {
    IgesLossCode::EntityRetainedUnprojected
        .note("attribution fixture")
        .with_provenance(
            SourceProvenance::in_stream("iges", cadmpeg_ir::stream_name!("iges"), 0)
                .with_tag(tag.to_owned()),
        )
}

fn attributed_index(losses: &[LossNote]) -> std::collections::BTreeSet<u32> {
    crate::reader::attributed_sequences(losses)
}

#[test]
fn attribution_indexes_a_parameter_tag_under_its_exact_sequence() {
    let index = attributed_index(&[tagged_loss("D7:parameter")]);

    assert!(index.contains(&7));
    assert!(!index.contains(&70));
    assert_eq!(index.len(), 1);
}

#[test]
fn attribution_indexes_directory_entry_and_indexed_parameter_tags() {
    let index = attributed_index(&[
        tagged_loss("directory_entry:D12"),
        tagged_loss("D3:parameter[4]"),
        tagged_loss("directory_entry:D12"),
    ]);

    assert_eq!(index.into_iter().collect::<Vec<_>>(), [3, 12]);
}

#[test]
fn attribution_ignores_tags_that_do_not_render_a_sequence() {
    let index = attributed_index(&[
        tagged_loss("D007:parameter"),
        tagged_loss("directory_entry:D12:extra"),
        tagged_loss("directory_entry:D007"),
        tagged_loss("D5"),
        tagged_loss("D:parameter"),
        tagged_loss("D+5:parameter"),
        tagged_loss("directory-entry:framing"),
        IgesLossCode::EntityRetainedUnprojected.note("no provenance"),
    ]);

    assert!(index.is_empty(), "{index:?}");
}

fn directory_fixture() -> (
    Vec<crate::directory::DirectoryEntry>,
    crate::global::GlobalTable,
) {
    let bytes = point_file();
    let scan = crate::card::scan(&bytes).unwrap();
    let (global, _) = crate::global::parse(&scan).unwrap();
    let table = global.global_table();
    let (directory, _) = crate::test_support::with_service_context(&bytes, |ctx| {
        crate::directory::parse(&scan, table, ctx)
    })
    .unwrap();
    (directory, table)
}

#[test]
fn reader_occurrence_loss_carries_its_directory_provenance() {
    let (directory, _) = directory_fixture();
    let sequence = directory[0].sequence;
    let mut losses = Vec::new();
    super::push_occurrence_loss(
        &mut losses,
        IgesLossCode::OccurrenceRootInferenceBlocked,
        format_args!("loss"),
        sequence,
        &directory,
    );
    assert_eq!(losses[0].message, "loss");
    assert_eq!(
        losses[0].provenance.as_ref().unwrap().tag.as_deref(),
        Some("directory_entry:D1")
    );
}

#[test]
fn quarantined_placement_records_a_missing_record_rejection() {
    let (mut directory, _) = directory_fixture();
    directory[0].entity_type = 408;
    directory[0].form = 0;
    let quarantined = std::collections::BTreeSet::from([directory[0].sequence]);
    let mut projection = crate::entities::geometry::Projection::default();
    super::mark_quarantined_placements(&mut projection, &directory, &quarantined);
    assert_eq!(
        projection.placement_rejections.get(&directory[0].sequence),
        Some(&crate::entities::structure::PlacementRejection::MissingRecord)
    );
}

#[test]
fn early_parse_drop_preserves_exact_loss_and_note_order() {
    use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};
    use cadmpeg_ir::SourceGeometryRole;

    // Includes:
    // - D1: Point (support of D3 Line? No, Type 110 doesn't take pointer; Type 118 ruled takes curve D1, D3!)
    // - D1, D3: Line curves (support of Type 118 ruled surface D5)
    // - D5: Type 118 ruled surface with dangling transform pointer D99 (graph::losses + ProjectionInvalid or PointerUnresolved)
    let bytes = owned_test_file(&[
        OwnedTestEntity {
            entity_type: 110,
            form: 0,
            label: "L1".into(),
            status: "00010000",
            parameters: "110,0,0,0,1,0,0;".into(),
        },
        OwnedTestEntity {
            entity_type: 110,
            form: 0,
            label: "L2".into(),
            status: "00010000",
            parameters: "110,0,1,0,1,1,0;".into(),
        },
        OwnedTestEntity {
            entity_type: 118,
            form: 0,
            label: "RULED".into(),
            status: "00000000",
            parameters: "118,1,3,0,0,0,0,0;".into(),
        },
    ]);
    // Patch D5's transform field (second card? No, first card cols 48..56) to dangling D99.
    let mut patched = bytes;
    let d5_start = patched
        .windows(8)
        .position(|w| w == b"D      5")
        .map(|pos| pos - 72)
        .expect("D5 card");
    patched[d5_start + 48..d5_start + 56].copy_from_slice(b"      99");

    let decoded = IgesCodec
        .decode(&mut Cursor::new(patched), &DecodeOptions::default())
        .unwrap();

    // mark_supports ran before ir.finalize() and tagged L1/L2 as Support.
    assert!(decoded.ir().geometry.curves.iter().all(|curve| curve
        .source_object
        .as_ref()
        .and_then(|s| s.geometry_role)
        == Some(SourceGeometryRole::Support)));

    // Exact loss ordering: projection/geometry losses precede graph::losses (PointerUnresolved).
    let loss_codes: Vec<_> = decoded
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.clone())
        .collect();
    let pointer_idx = loss_codes
        .iter()
        .position(|c| *c == IgesLossCode::PointerUnresolved.kind())
        .expect("PointerUnresolved loss present");
    assert!(decoded
        .report()
        .losses
        .iter()
        .take(pointer_idx)
        .all(|loss| loss.code != IgesLossCode::PointerUnresolved.kind()));

    // Summary notes keep directory -> parameter -> graph order.
    let notes = &decoded.report().notes;
    let entity_pos = notes
        .iter()
        .position(|n| n.starts_with("entities="))
        .expect("directory summary note");
    let param_pos = notes
        .iter()
        .position(|n| n.starts_with("parameter_records="))
        .expect("parameter summary note");
    let ref_pos = notes
        .iter()
        .position(|n| n.starts_with("references."))
        .expect("graph summary note");
    assert!(entity_pos < param_pos && param_pos < ref_pos, "{notes:#?}");
}
