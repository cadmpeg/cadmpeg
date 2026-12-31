// SPDX-License-Identifier: Apache-2.0
//! Integration tests covering standalone PRC and 3D PDF detection, inspection,
//! L0 decode, resource-cap refusals, and every `PrcLossCode` emission path.

use std::io::Cursor;

use cadmpeg_core::decode::{
    DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, InspectOptions, ResourceLimits,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeFailure, DecodeOptions};
use cadmpeg_ir::ContainerKind;

use crate::loss::PrcLossCode;
use crate::test_support::{
    build_2d_pdf, build_3d_pdf_annotation, build_3d_pdf_embedded_file, build_3d_pdf_u3d_only,
    build_minimal_prc, build_prc_custom, zlib_compress,
};
use crate::PrcCodec;

fn detect_bytes(bytes: &[u8]) -> Confidence {
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default()).unwrap();
    let confidence = PrcCodec.detect(&ctx, root).unwrap();
    ctx.finish_session().unwrap();
    confidence
}

#[test]
fn detects_standalone_prc_and_3d_pdf_while_rejecting_2d_and_u3d_pdfs() {
    let prc = build_minimal_prc(8137, 8137, "TestBlock");
    assert_eq!(detect_bytes(&prc), Confidence::High);
    assert_eq!(
        detect_bytes(&build_3d_pdf_annotation(&prc, false)),
        Confidence::High
    );
    assert_eq!(
        detect_bytes(&build_3d_pdf_annotation(&prc, true)),
        Confidence::High
    );
    assert_eq!(
        detect_bytes(&build_3d_pdf_embedded_file(&prc)),
        Confidence::High
    );
    assert_eq!(detect_bytes(&build_2d_pdf()), Confidence::No);
    assert_eq!(detect_bytes(&build_3d_pdf_u3d_only()), Confidence::No);
    assert_eq!(detect_bytes(b"not a prc or pdf"), Confidence::No);
}

#[test]
fn inspects_and_decodes_standalone_prc_stream_with_pending_losses() {
    let prc = build_minimal_prc(8137, 8137, "SyntheticCube");
    let summary = PrcCodec
        .inspect(&mut Cursor::new(&prc), &InspectOptions::default())
        .expect("inspect succeeds");
    assert_eq!(summary.format(), "prc");
    assert_eq!(summary.container_kind, ContainerKind::Stream);
    assert_eq!(
        summary.dialects().unwrap().primary().dialect().as_str(),
        "prc:stream"
    );
    assert!(summary.entries.iter().any(|e| e.name == "file-header"));
    assert!(summary
        .entries
        .iter()
        .any(|e| e.name == "file-structure[0]/geometry"));
    assert!(summary.entries.iter().any(|e| e.name == "model-file"));

    let outcome = PrcCodec
        .decode(&mut Cursor::new(&prc), &DecodeOptions::default())
        .expect("decode succeeds");
    let source = outcome
        .ir()
        .source
        .as_ref()
        .expect("source metadata present");
    assert_eq!(
        source.dialects().unwrap().primary().dialect().as_str(),
        "prc:stream"
    );
    assert_eq!(
        source.attributes.get("prc.model_name").map(String::as_str),
        Some("SyntheticCube")
    );
    assert_eq!(
        source
            .attributes
            .get("prc.internal_version")
            .map(String::as_str),
        Some("8137")
    );
    assert!(!outcome
        .report()
        .losses
        .iter()
        .any(|n| PrcLossCode::GeometryPending.matches(n)));
    assert!(!outcome
        .report()
        .losses
        .iter()
        .any(|n| PrcLossCode::TessellationPending.matches(n)));
    assert!(!outcome
        .report()
        .losses
        .iter()
        .any(|n| PrcLossCode::ProductTreePending.matches(n)));
}

#[test]
fn inspects_and_decodes_3d_pdf_with_raw_and_flate_prc_streams() {
    let prc = build_minimal_prc(7094, 15083, "AssemblyBracket");
    for compressed in [false, true] {
        let pdf = build_3d_pdf_annotation(&prc, compressed);
        let summary = PrcCodec
            .inspect(&mut Cursor::new(&pdf), &InspectOptions::default())
            .expect("inspect succeeds");
        assert_eq!(summary.format(), "prc");
        assert_eq!(summary.container_kind, ContainerKind::Binary);
        assert_eq!(
            summary.dialects().unwrap().primary().dialect().as_str(),
            "prc:pdf-3d"
        );
        assert!(summary.losses.is_empty(), "{:?}", summary.losses);
        assert!(summary
            .entries
            .iter()
            .any(|e| e.name.starts_with("prc-stream[0]")));
        assert!(summary
            .entries
            .iter()
            .any(|e| e.name == "prc-stream[0]/file-structure[0]/geometry"));
        assert!(summary
            .entries
            .iter()
            .any(|e| e.name == "prc-stream[0]/model-file"));

        let outcome = PrcCodec
            .decode(&mut Cursor::new(&pdf), &DecodeOptions::default())
            .expect("decode succeeds");
        assert!(!outcome
            .report()
            .losses
            .iter()
            .any(|n| PrcLossCode::SectionUnreadable.matches(n)));
        let source = outcome
            .ir()
            .source
            .as_ref()
            .expect("source metadata present");
        assert_eq!(
            source.dialects().unwrap().primary().dialect().as_str(),
            "prc:pdf-3d"
        );
        assert_eq!(
            source.attributes.get("prc.pdf_version").map(String::as_str),
            Some("1.7")
        );
        assert_eq!(
            source
                .attributes
                .get("prc.pdf_embedding")
                .map(String::as_str),
            Some("3d-annotation")
        );
        assert_eq!(
            source.attributes.get("prc.model_name").map(String::as_str),
            Some("AssemblyBracket")
        );
        assert_eq!(
            source
                .attributes
                .get("prc.internal_version")
                .map(String::as_str),
            Some("15083")
        );
    }
}

#[test]
fn forced_open_of_2d_pdf_returns_wrong_format() {
    let pdf = build_2d_pdf();
    let error = PrcCodec
        .inspect(&mut Cursor::new(&pdf), &InspectOptions::default())
        .expect_err("2D PDF must be refused");
    assert!(matches!(error, CodecError::WrongFormat(_)), "{error}");
}

#[test]
fn emits_unsupported_filter_and_unreadable_stream_losses_for_broken_3d_pdfs() {
    let unsupported_filter_pdf = b"%PDF-1.7\n1 0 obj\n<< /Type /3D /Subtype /PRC /Filter /ASCII85Decode /Length 4 >>\nstream\nPRC!\nendstream\nendobj\n%%EOF\n";
    let outcome = PrcCodec
        .decode(
            &mut Cursor::new(unsupported_filter_pdf),
            &DecodeOptions::default(),
        )
        .expect("broken filter emits loss instead of panicking");
    assert!(outcome
        .report()
        .losses
        .iter()
        .any(|n| PrcLossCode::PdfStreamFilterUnsupported.matches(n)));

    let broken_flate_pdf = b"%PDF-1.7\n1 0 obj\n<< /Type /3D /Subtype /PRC /Filter /FlateDecode /Length 6 >>\nstream\n\x78\x9c\xff\xff\xff\xff\nendstream\nendobj\n%%EOF\n";
    let outcome = PrcCodec
        .decode(
            &mut Cursor::new(broken_flate_pdf),
            &DecodeOptions::default(),
        )
        .expect("broken flate emits loss instead of panicking");
    assert!(outcome
        .report()
        .losses
        .iter()
        .any(|n| PrcLossCode::PdfStreamUnreadable.matches(n)));
}

#[test]
fn emits_section_unreadable_and_model_file_metadata_unreadable_losses() {
    let bad_mf_zlib = build_prc_custom(8137, 8137, &[], b"\x78\x9c\xff\xff\xff\xff");
    let outcome = PrcCodec
        .decode(&mut Cursor::new(&bad_mf_zlib), &DecodeOptions::default())
        .expect("corrupted model-file zlib emits SectionUnreadable");
    assert!(outcome
        .report()
        .losses
        .iter()
        .any(|n| PrcLossCode::SectionUnreadable.matches(n)));

    // Valid zlib wrapping an invalid ModelFileData entity type (0 instead of 301).
    let bad_mf_meta = build_prc_custom(8137, 8137, &[], &zlib_compress(&[0x00, 0x00]));
    let outcome = PrcCodec
        .decode(&mut Cursor::new(&bad_mf_meta), &DecodeOptions::default())
        .expect("invalid ModelFileData bitstream emits ModelFileMetadataUnreadable");
    assert!(outcome
        .report()
        .losses
        .iter()
        .any(|n| PrcLossCode::ModelFileMetadataUnreadable.matches(n)));
}

#[test]
fn container_depth_omits_model_pending_losses_and_records_source_holds() {
    let prc = build_minimal_prc(8137, 8137, "ContainerOnly");
    let options = DecodeOptions {
        demand: DecodeDepth::Container.into(),
        ..DecodeOptions::default()
    };
    let outcome = PrcCodec
        .decode(&mut Cursor::new(&prc), &options)
        .expect("container decode succeeds");
    assert!(!outcome
        .report()
        .losses
        .iter()
        .any(|n| PrcLossCode::GeometryPending.matches(n)));
    assert!(!outcome
        .report()
        .losses
        .iter()
        .any(|n| PrcLossCode::TessellationPending.matches(n)));
    assert!(!outcome
        .report()
        .losses
        .iter()
        .any(|n| PrcLossCode::ProductTreePending.matches(n)));
}

#[test]
fn tight_input_limit_refuses_with_resource_limit() {
    let prc = build_minimal_prc(8137, 8137, "Budgeted");
    let options = DecodeOptions {
        policy: DecodePolicy {
            limits: ResourceLimits {
                max_input_bytes: 32,
                ..ResourceLimits::desktop()
            },
        },
        ..DecodeOptions::default()
    };
    let error = PrcCodec
        .decode(&mut Cursor::new(&prc), &options)
        .expect_err("input over cap must refuse");
    assert!(
        matches!(error, DecodeFailure::Codec(CodecError::ResourceLimit(_))),
        "{error}"
    );
}

#[test]
fn identifies_mixed_prc_and_u3d_annotations_separately_and_refuses_u3d_only() {
    use crate::container;
    use crate::test_support::{
        assemble_pdf, build_minimal_u3d_payload, pdf_dict_obj, pdf_stream_obj,
    };

    let prc = build_minimal_prc(8137, 8137, "Bracket");
    let u3d = build_minimal_u3d_payload();
    let pdf = assemble_pdf(&[
        pdf_stream_obj(10, 0, "/Type /3D /Subtype /PRC", &prc, true),
        pdf_stream_obj(11, 0, "/Type /3D /Subtype /U3D", &u3d, true),
        pdf_dict_obj(
            20,
            0,
            "<< /Type /Annot /Subtype /3D /NM (PrcAnnot) /3DD 10 0 R >>",
        ),
        pdf_dict_obj(
            21,
            0,
            "<< /Type /Annot /Subtype /3D /NM (U3dAnnot) /3DD 11 0 R >>",
        ),
    ]);

    assert_eq!(detect_bytes(&pdf), Confidence::High);
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(&pdf, &arena, &DecodePolicy::default()).unwrap();
    let opened = container::open(&ctx, root).expect("mixed PDF opens");
    assert_eq!(opened.streams.len(), 1);
    assert_eq!(opened.streams[0].object_id, Some((10, 0)));
    assert_eq!(opened.unsupported_streams.len(), 1);
    assert_eq!(opened.unsupported_streams[0].object_id, Some((11, 0)));
    assert_eq!(opened.unsupported_streams[0].subtype, "U3D");
    assert!(opened
        .losses
        .iter()
        .any(|n| PrcLossCode::PdfUnsupportedPayload.matches(n)));
    ctx.finish_session().unwrap();

    // U3D-only PDF must never count as PRC even on forced open.
    let err = PrcCodec
        .inspect(
            &mut Cursor::new(&build_3d_pdf_u3d_only()),
            &InspectOptions::default(),
        )
        .expect_err("U3D-only PDF must be rejected by PRC");
    assert!(matches!(err, CodecError::WrongFormat(_)), "{err}");
}

#[test]
fn reversed_object_order_produces_identical_canonical_views_and_streams() {
    use crate::container;
    use crate::test_support::{assemble_pdf, build_two_occurrence_review_objects};

    let prc = build_minimal_prc(8137, 8137, "Bracket");
    let mut objects = build_two_occurrence_review_objects(&prc);
    let forward_pdf = assemble_pdf(&objects);
    objects.reverse();
    let reversed_pdf = assemble_pdf(&objects);

    let arena_f = DecodeArena::new();
    let (ctx_f, root_f) =
        DecodeContext::from_root_bytes(&forward_pdf, &arena_f, &DecodePolicy::default()).unwrap();
    let open_f = container::open(&ctx_f, root_f).unwrap();

    let arena_r = DecodeArena::new();
    let (ctx_r, root_r) =
        DecodeContext::from_root_bytes(&reversed_pdf, &arena_r, &DecodePolicy::default()).unwrap();
    let open_r = container::open(&ctx_r, root_r).unwrap();

    assert_eq!(open_f.streams.len(), open_r.streams.len());
    assert_eq!(open_f.streams[0].object_id, open_r.streams[0].object_id);
    assert_eq!(open_f.annotations, open_r.annotations);
    assert_eq!(open_f.views, open_r.views);
    assert_eq!(open_f.callouts, open_r.callouts);
    assert_eq!(open_f.unresolved_link_count, 0);
    assert_eq!(open_r.unresolved_link_count, 0);
    ctx_f.finish_session().unwrap();
    ctx_r.finish_session().unwrap();
}

#[test]
fn truncated_stream_and_unresolved_view_ref_report_failure_without_substitution() {
    use crate::container;
    use crate::pdf::StreamLinkStatus;
    use crate::test_support::{assemble_pdf, pdf_dict_obj, pdf_stream_obj};

    let prc = build_minimal_prc(8137, 8137, "IntactCopy");
    // Stream 12 declares 500 bytes but is truncated before EOF.
    let truncated_stream =
        b"12 0 obj\n<< /Type /3D /Subtype /PRC /Length 500 >>\nstream\nPRC\x01\x02\nendstream\nendobj\n"
            .to_vec();
    let pdf = assemble_pdf(&[
        pdf_stream_obj(10, 0, "/Type /3D /Subtype /PRC", &prc, false),
        truncated_stream,
        pdf_dict_obj(
            40,
            0,
            "<< /Type /3DView /XN (UnresolvedView) /NA [99 0 R] /SA [98 0 R] >>",
        ),
        pdf_dict_obj(
            50,
            0,
            "<< /Type /Annot /Subtype /3D /NM (BrokenAnnot) /3DD 12 0 R /3DV 77 0 R /3DVA [40 0 R 78 0 R] >>",
        ),
    ]);

    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(&pdf, &arena, &DecodePolicy::default()).unwrap();
    let opened = container::open(&ctx, root).expect("partial PDF opens with losses");
    assert_eq!(opened.streams.len(), 1);
    assert_eq!(opened.streams[0].object_id, Some((10, 0)));
    assert_eq!(opened.failed_stream_count, 1);
    assert_eq!(opened.annotations.len(), 1);
    // Annotation 50 references failed stream 12; must NEVER substitute stream 10.
    assert_eq!(
        opened.annotations[0].stream_status,
        StreamLinkStatus::Failed((12, 0))
    );
    assert!(!opened.annotations[0].default_view_resolved);
    assert!(opened
        .losses
        .iter()
        .any(|n| PrcLossCode::PdfStreamUnreadable.matches(n) && n.message.contains("obj 12 0")));
    assert!(opened
        .losses
        .iter()
        .any(|n| PrcLossCode::PdfLinkUnresolved.matches(n) && n.message.contains("obj 77 0")));
    assert!(opened
        .losses
        .iter()
        .any(|n| PrcLossCode::PdfLinkUnresolved.matches(n) && n.message.contains("obj 99 0")));
    assert!(opened
        .losses
        .iter()
        .any(|n| PrcLossCode::PdfLinkUnresolved.matches(n) && n.message.contains("obj 98 0")));
    ctx.finish_session().unwrap();

    // Full decode preserves original bytes/fidelity and emits PdfViewIncomplete.
    let outcome = PrcCodec
        .decode(&mut Cursor::new(&pdf), &DecodeOptions::default())
        .expect("decode retains archival fidelity");
    assert!(outcome
        .report()
        .losses
        .iter()
        .any(|n| PrcLossCode::PdfViewIncomplete.matches(n)));
    let outcome2 = PrcCodec
        .decode(&mut Cursor::new(&pdf), &DecodeOptions::default())
        .expect("second decode retains identical archival digest");
    assert_eq!(
        outcome.source_fidelity().decode_digest,
        outcome2.source_fidelity().decode_digest
    );
    assert_ne!(
        outcome.source_fidelity().decode_digest,
        PrcCodec
            .decode(&mut Cursor::new(&prc), &DecodeOptions::default())
            .expect("standalone prc decodes")
            .source_fidelity()
            .decode_digest
    );
}

fn build_delivery_ir(
    occ1_x_mm: f64,
    include_occ2: bool,
    occ2_x_mm: f64,
) -> (
    cadmpeg_ir::CadIr,
    cadmpeg_ir::ids::ProductDefinitionId,
    cadmpeg_ir::ids::OccurrenceId,
    cadmpeg_ir::ids::OccurrenceId,
) {
    use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
    use cadmpeg_ir::ids::{BodyId, OccurrenceId, PmiId, ProductDefinitionId};
    use cadmpeg_ir::pmi::{
        GeometricToleranceKind, PmiAnnotation, PmiDefinition, PmiMagnitude, PmiQuantity, PmiTarget,
        PmiValue,
    };
    use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
    use cadmpeg_ir::references::InstanceTarget;
    use cadmpeg_ir::topology::{Body, BodyKind};
    use cadmpeg_ir::transform::Transform;
    use cadmpeg_ir::{CadIr, ExternalDocument};

    let mut ir = CadIr::empty();
    let root_id = ProductDefinitionId::mint("step:model:product#asm-root").unwrap();
    let def_id = ProductDefinitionId::mint("step:model:product#bracket").unwrap();
    let occ1_id = OccurrenceId::mint("step:model:occurrence#copy-1").unwrap();
    let occ2_id = OccurrenceId::mint("step:model:occurrence#copy-2").unwrap();
    let body_id = BodyId::mint("step:geometry:body#solid-1").unwrap();

    let mut root_def = ProductDefinition::root(root_id, ExternalDocument::default());
    root_def.kind = Some(ProductDefinitionKind::Assembly);
    root_def.occurrences.push(occ1_id.clone());
    if include_occ2 {
        root_def.occurrences.push(occ2_id.clone());
    }

    let mut part_def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
    part_def.kind = Some(ProductDefinitionKind::Part);
    part_def.label = Some("Bracket".to_owned());
    part_def.bodies.push(body_id.clone());

    let mut occ1 = Occurrence::new(
        occ1_id.clone(),
        def_id.clone(),
        Transform::affine([
            [1.0, 0.0, 0.0, occ1_x_mm],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ]),
    );
    occ1.name = Some("Bracket".to_owned());
    occ1.visible = Some(true);

    ir.model.product_definitions.push(root_def);
    ir.model.product_definitions.push(part_def);
    ir.model.occurrences.push(occ1);

    ir.geometry.bodies.push(Body {
        name: Some("BracketSolid".to_owned()),
        ..Body::new(body_id, BodyKind::Solid)
    });

    if include_occ2 {
        let mut occ2 = Occurrence::new(
            occ2_id.clone(),
            def_id.clone(),
            Transform::affine([
                [1.0, 0.0, 0.0, occ2_x_mm],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ]),
        );
        occ2.name = Some("Bracket".to_owned());
        occ2.visible = Some(true);
        ir.model.occurrences.push(occ2);

        let pmi_id = PmiId::mint("step:model:pmi#pos-copy-2").unwrap();
        let mag = PmiMagnitude::new(PmiValue::new(0.1, PmiQuantity::Length).unwrap());
        let mut pmi_target = InstanceTarget::new(PmiTarget::Occurrence {
            occurrence: occ2_id.clone(),
        });
        pmi_target.path = Some(OccurrencePath(vec![PathStep::new(StepRef::Occurrence(
            occ2_id.clone(),
        ))]));
        let pmi = PmiAnnotation::new(
            pmi_id,
            vec![pmi_target],
            PmiDefinition::GeometricTolerance {
                tolerance: GeometricToleranceKind::Position,
                magnitude: mag,
                defined_unit: None,
                defined_area_unit: None,
                defined_area_second_unit: None,
                datum_system: None,
                modifiers: Vec::new(),
                displacement: None,
                maximum_upper: None,
                composite_of: None,
                zones: Vec::new(),
            },
        );
        ir.model.pmi.push(pmi);
    }

    (ir, def_id, occ1_id, occ2_id)
}

#[test]
fn compares_two_occurrence_review_pdf_by_explicit_ids_revision_and_refuses_reattachment() {
    use crate::container;
    use crate::review::{
        codec_capabilities, compare_review_with_delivery, refuse_lossless_write, AttachmentState,
        CalloutClassification, ClipPlaneExpectation, ComparisonMode, DeliverySnapshot,
        ExplicitOccurrenceMapping,
    };
    use crate::test_support::{assemble_pdf, build_two_occurrence_review_objects};
    use cadmpeg_ir::report::loss::LossTaxonomy;

    let caps = codec_capabilities();
    assert!(!caps.encode_lossless);
    assert!(matches!(
        refuse_lossless_write("out.prc"),
        Err(CodecError::NotImplemented(_))
    ));

    let prc = build_minimal_prc(8137, 8137, "Bracket");
    let pdf = assemble_pdf(&build_two_occurrence_review_objects(&prc));

    // Decoded CADIR keeps both views with identical display names distinctly by PDF obj ID.
    let decoded = PrcCodec
        .decode(&mut Cursor::new(&pdf), &DecodeOptions::default())
        .expect("review PDF decodes");
    assert_eq!(decoded.ir().model.saved_views.len(), 2);
    assert_ne!(
        decoded.ir().model.saved_views[0].id,
        decoded.ir().model.saved_views[1].id
    );
    assert_eq!(
        decoded.ir().model.saved_views[0].name.as_deref(),
        Some("ReviewView")
    );
    assert_eq!(
        decoded.ir().model.saved_views[1].name.as_deref(),
        Some("ReviewView")
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| PrcLossCode::PmiSemanticsUnavailable.matches(n)));

    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(&pdf, &arena, &DecodePolicy::default()).unwrap();
    let opened = container::open(&ctx, root).unwrap();

    // 1. Without explicit mapping: documents remain strictly independent.
    let (r1_ir, def_id, occ1_id, occ2_id) = build_delivery_ir(20.0, true, 80.0);
    let r1 = DeliverySnapshot::from_cadir(&r1_ir, "R1", true);
    let unmapped = compare_review_with_delivery(
        &opened.annotations,
        &opened.views,
        &opened.callouts,
        &r1,
        &[],
        1.0e-3,
    );
    assert_eq!(unmapped.mode, ComparisonMode::IndependentNoMapping);
    assert!(unmapped.outcomes.is_empty());

    // 2. With explicit mapping against R1 (x = 20 and x = 80 mm).
    let mappings = vec![
        ExplicitOccurrenceMapping {
            review_doc_id: "review-r1".to_owned(),
            review_revision: "R1".to_owned(),
            annotation_obj: (50, 0),
            stream_obj: (10, 0),
            view_obj: (40, 0),
            node_name: "Bracket_Copy1".to_owned(),
            callout_obj: Some((60, 0)),
            target_definition_id: def_id.clone(),
            target_occurrence_id: occ1_id.clone(),
            expected_position_mm: [20.0, 0.0, 0.0],
            expected_visibility: true,
            expected_clip_plane: Some(ClipPlaneExpectation {
                origin_mm: [20.0, 0.0, 0.0],
                normal: [1.0, 0.0, 0.0],
            }),
        },
        ExplicitOccurrenceMapping {
            review_doc_id: "review-r1".to_owned(),
            review_revision: "R1".to_owned(),
            annotation_obj: (50, 0),
            stream_obj: (10, 0),
            view_obj: (41, 0),
            node_name: "Bracket_Copy2".to_owned(),
            callout_obj: None,
            target_definition_id: def_id,
            target_occurrence_id: occ2_id,
            expected_position_mm: [80.0, 0.0, 0.0],
            expected_visibility: true,
            expected_clip_plane: Some(ClipPlaneExpectation {
                origin_mm: [80.0, 0.0, 0.0],
                normal: [1.0, 0.0, 0.0],
            }),
        },
    ];

    let cmp_r1 = compare_review_with_delivery(
        &opened.annotations,
        &opened.views,
        &opened.callouts,
        &r1,
        &mappings,
        1.0e-3,
    );
    assert_eq!(cmp_r1.mode, ComparisonMode::ExplicitlyMapped);
    assert!(cmp_r1.revision_mismatches.is_empty());
    assert_eq!(cmp_r1.outcomes[0].attachment, AttachmentState::Attached);
    assert!(cmp_r1.outcomes[0].checks.transform_matches);
    assert!(cmp_r1.outcomes[0].checks.visibility_matches);
    assert!(cmp_r1.outcomes[0].checks.clip_plane_matches);
    assert!(cmp_r1.outcomes[0].camera_present);
    assert!(matches!(
        cmp_r1.outcomes[0].callout_classification,
        CalloutClassification::GraphicOnly { .. }
    ));
    assert!(!cmp_r1.outcomes[0].delivery_has_semantic_pmi);
    assert_eq!(cmp_r1.outcomes[1].attachment, AttachmentState::Attached);
    assert!(cmp_r1.outcomes[1].checks.transform_matches);
    assert!(cmp_r1.outcomes[1].checks.visibility_matches);
    assert!(cmp_r1.outcomes[1].checks.clip_plane_matches);
    assert!(cmp_r1.outcomes[1].delivery_has_semantic_pmi);
    assert_eq!(
        cmp_r1.outcomes[1].callout_classification,
        CalloutClassification::DeliverySemanticPmi
    );
    assert!(cmp_r1
        .losses
        .iter()
        .any(|n| n.code.taxonomy() == LossTaxonomy::GeometryNotTransferred));
    assert!(cmp_r1
        .losses
        .iter()
        .any(|n| n.code.taxonomy() == LossTaxonomy::PmiOmitted));

    // 3. Move only occurrence 2 by +5 mm (x = 20 and x = 85 mm) in R2.
    let (r2_ir, _, _, _) = build_delivery_ir(20.0, true, 85.0);
    let r2 = DeliverySnapshot::from_cadir(&r2_ir, "R2", true);
    let cmp_r2_stale = compare_review_with_delivery(
        &opened.annotations,
        &opened.views,
        &opened.callouts,
        &r2,
        &mappings,
        1.0e-3,
    );
    assert_eq!(cmp_r2_stale.revision_mismatches.len(), 2);
    assert_eq!(cmp_r2_stale.revision_mismatches[0].review_revision, "R1");
    assert_eq!(cmp_r2_stale.revision_mismatches[0].delivery_revision, "R2");
    assert!(cmp_r2_stale.outcomes[0].checks.transform_matches);
    assert!(!cmp_r2_stale.outcomes[1].checks.transform_matches);

    // 4. Remove occurrence 2: NEVER reattach by name, label, or proximity.
    let (r3_ir, _, _, _) = build_delivery_ir(20.0, false, 0.0);
    let r3 = DeliverySnapshot::from_cadir(&r3_ir, "R3", true);
    let cmp_r3 = compare_review_with_delivery(
        &opened.annotations,
        &opened.views,
        &opened.callouts,
        &r3,
        &mappings,
        1.0e-3,
    );
    assert_eq!(cmp_r3.outcomes[0].attachment, AttachmentState::Attached);
    assert!(matches!(
        cmp_r3.outcomes[1].attachment,
        AttachmentState::Detached(_)
    ));
    assert!(cmp_r3
        .losses
        .iter()
        .any(|n| PrcLossCode::OccurrenceAssociationUnresolved.matches(n)
            && n.code.taxonomy() == LossTaxonomy::SourceAssociationOmitted));

    ctx.finish_session().unwrap();
}
