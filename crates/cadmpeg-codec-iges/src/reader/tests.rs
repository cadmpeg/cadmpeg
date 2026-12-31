// SPDX-License-Identifier: Apache-2.0

use crate::test_support::decode;

use std::io::Cursor;

use cadmpeg_core::decode::ResourceDimension;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::ids::{PointId, VertexId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Vertex;
use cadmpeg_ir::{CadIr, SourceProvenance};

use crate::loss::IgesLossCode;
use crate::test_support::test_curves_and_surfaces::{point_file, point_file_with_global};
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
        owned_test_file(&[OwnedTestEntity::new(
            106, form, "COPIOUS", "00000000", parameters,
        )])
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
    let decoded = decode(transform_chain_overflow_file(65));

    assert!(
        decoded.report().losses.iter().any(|loss| loss
            .message
            .contains("transformation chain exceeds 64 entities")),
        "{:#?}",
        decoded.report().losses
    );
}

#[test]
fn semantic_decode_applies_delegated_nmi_factor() {
    let global = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,3,3Hnmi,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,0H,0H;";
    let result = decode(point_file_with_global(global));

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
fn post_terminate_records_follow_the_declared_dialect() {
    let global_v4 = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";
    let global_v5 = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,15H20260714.000000,0.001,1000.0,11,0,0H,0H;";

    let mut v4_bytes = point_file_with_global(global_v4);
    v4_bytes.extend_from_slice(b"transport padding\r\n");
    let v4 = decode(v4_bytes);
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
    let v5 = decode(v5_bytes);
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
        let result = decode(point_file_with_global(global));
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
    ir.geometry.vertices.push(Vertex::new(
        VertexId::mint("iges:model:vertex#invalid").expect("identity grammar"),
        PointId::mint("iges:model:point#missing").expect("identity grammar"),
    ));

    let losses = crate::test_support::with_service_context(&[], |ctx| {
        crate::reader::invalid_semantic_ir(ctx, &ir)
    })
    .expect("validation runs");

    let errors = cadmpeg_check::validate::validate_neutral(&ir)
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

fn tagged_loss(tag: &str) -> LossNote {
    IgesLossCode::EntityRetainedUnprojected
        .note("attribution fixture")
        .with_provenance(
            SourceProvenance::in_stream("iges", cadmpeg_ir::stream_name!("iges"), 0)
                .with_tag(tag.to_owned()),
        )
}

fn attributed_index(losses: &[LossNote]) -> std::collections::BTreeSet<u32> {
    losses
        .iter()
        .filter_map(crate::directory::entry_named_by)
        .collect()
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

#[test]
fn early_parse_drop_preserves_exact_loss_and_note_order() {
    use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};
    use cadmpeg_ir::SourceGeometryRole;

    let bytes = owned_test_file(&[
        OwnedTestEntity::new(110, 0, "L1", "00010000", "110,0,0,0,1,0,0;"),
        OwnedTestEntity::new(110, 0, "L2", "00010000", "110,0,1,0,1,1,0;"),
        OwnedTestEntity::new(118, 0, "RULED", "00000000", "118,1,3,0,0,0,0,0;"),
    ]);
    let mut patched = bytes;
    let d5_start = patched
        .windows(8)
        .position(|w| w == b"D      5")
        .map(|pos| pos - 72)
        .expect("D5 card");
    patched[d5_start + 48..d5_start + 56].copy_from_slice(b"      99");

    let decoded = decode(patched);

    assert!(decoded.ir().geometry.curves.iter().all(|curve| curve
        .source_object
        .as_ref()
        .and_then(|s| s.geometry_role)
        == Some(SourceGeometryRole::Support)));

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

#[test]
fn spline_tokens_are_cleared_after_projection_and_summary_count_is_preserved() {
    use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    let bytes = owned_test_file(&[
        OwnedTestEntity::new(
            126,
            0,
            "BSPCRV",
            "00000000",
            "126,1,1,0,0,1,0,0.0,0.0,1.0,1.0,1.0,1.0,0.0,0.0,0.0,1.0,0.0,0.0,0.0,1.0,0.0,0.0,1.0;",
        ),
        OwnedTestEntity::new(
            128,
            0,
            "BSP_SURF",
            "00000000",
            "128,1,1,1,1,0,0,1,0,0,0.0,0.0,1.0,1.0,0.0,0.0,1.0,1.0,1.0,1.0,1.0,1.0,0.0,0.0,0.0,1.0,0.0,0.0,0.0,1.0,0.0,1.0,1.0,0.0,0.0,1.0,0.0,1.0;",
        ),
        OwnedTestEntity::new(110, 0, "LINE", "00000000", "110,0,0,0,1,0,0;"),
    ]);

    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
        .expect("decode context");
    let mut parsed = super::PhysicalParse::run(&bytes, &ctx).expect("parse physical IGES");
    let pre_clear_tokens: usize = parsed
        .parameters
        .iter()
        .map(|record| record.tokens().len())
        .sum();
    assert!(pre_clear_tokens > 0);
    assert!(parsed
        .parameters
        .iter()
        .all(|record| !record.tokens().is_empty()));

    super::clear_spline_tokens_after_projection(
        &parsed.directory,
        &mut parsed.parameters,
        &parsed.trailing,
    );

    // Type 126 (D1) and Type 128 (D3) tokens are cleared; Type 110 (D5) is retained.
    assert!(parsed.parameters[0].tokens().is_empty());
    assert!(parsed.parameters[1].tokens().is_empty());
    assert!(!parsed.parameters[2].tokens().is_empty());

    let expected_note = format!("parameter_tokens={pre_clear_tokens}");
    assert!(
        crate::parameter::summary_notes(&parsed.parameters).contains(&expected_note),
        "summary_notes must preserve pre-clear count: {:?}",
        crate::parameter::summary_notes(&parsed.parameters)
    );

    let decoded = decode(bytes);
    assert!(
        decoded.report().notes.contains(&expected_note),
        "decoded report notes must preserve pre-clear count: {:?}",
        decoded.report().notes
    );
}

#[test]
fn unresolved_directory_pointer_is_attributed_in_transfer_ledger() {
    use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};

    let bytes = owned_test_file(&[OwnedTestEntity::new(
        116,
        0,
        "PT",
        "00000000",
        "116,1,2,3,0;",
    )]);
    let mut patched = bytes;
    let d1_start = patched
        .windows(8)
        .position(|w| w == b"D      1")
        .map(|pos| pos - 72)
        .expect("D1 card");
    // Directory Entry field 8 (Label Display Associativity pointer) occupies columns 57..=64.
    patched[d1_start + 56..d1_start + 64].copy_from_slice(b"      99");

    let decoded = decode(patched);
    assert!(
        decoded
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == IgesLossCode::PointerUnresolved.kind()),
        "expected PointerUnresolved loss: {:?}",
        decoded.report().losses
    );
    let entry = decoded
        .report()
        .transfer_ledger
        .entries
        .iter()
        .find(|entry| entry.source == "D1")
        .expect("D1 ledger entry");
    let note = match &entry.outcome {
        cadmpeg_ir::report::decode::TransferOutcome::Retained { note, .. } => note.as_deref(),
        other => panic!("unexpected outcome: {other:#?}"),
    };
    assert_eq!(
        note,
        Some("native record retained; semantic projection emitted with an attributed loss"),
        "{entry:#?}"
    );
}

#[test]
fn consumed_transform_with_noncanonical_status_is_reported_as_consumed() {
    use crate::test_support::test_owned::{
        owned_test_file_with_fields, DirectoryFields, OwnedTestEntity, FIXTURE_GLOBAL,
    };

    // D1 is a Type 124 transform matrix with leading blank padding in its status field;
    // D3 is a Type 116 point referencing D1 as its Directory transformation matrix.
    let bytes = owned_test_file_with_fields(
        &[
            OwnedTestEntity::new(124, 0, "XFORM", "       0", "124,1,0,0,10,0,1,0,0,0,0,1,0;"),
            OwnedTestEntity::new(116, 0, "PT", "00000000", "116,1,2,3,0;"),
        ],
        FIXTURE_GLOBAL,
        DirectoryFields {
            transforms: &[(3, 1)],
            ..DirectoryFields::default()
        },
    );

    let decoded = decode(bytes);
    assert!(
        decoded.report().losses.iter().any(|loss| {
            loss.code == IgesLossCode::DirectoryMetadataNoncanonical.kind()
                && loss
                    .provenance
                    .as_ref()
                    .and_then(|prov| prov.tag.as_deref())
                    == Some("directory_entry:D1")
        }),
        "expected noncanonical metadata loss on D1: {:?}",
        decoded.report().losses
    );
    let entry = decoded
        .report()
        .transfer_ledger
        .entries
        .iter()
        .find(|entry| entry.source == "D1")
        .expect("D1 ledger entry");
    let note = match &entry.outcome {
        cadmpeg_ir::report::decode::TransferOutcome::Retained { note, .. } => note.as_deref(),
        other => panic!("unexpected outcome: {other:#?}"),
    };
    assert_eq!(
        note,
        Some(
            "native record retained; record was consumed as construction support with an attributed loss"
        ),
        "{entry:#?}"
    );
}
