// SPDX-License-Identifier: Apache-2.0
//! Integration tests covering standalone U3D and 3D PDF detection, inspection,
//! bounded decoding, resource-cap refusals, and every `U3dLossCode` emission
//! path.

use std::io::Cursor;

use cadmpeg_core::decode::{
    DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, InspectOptions, ResourceLimits,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeFailure, DecodeOptions};
use cadmpeg_ir::ContainerKind;

use crate::loss::U3dLossCode;
use crate::test_support::{
    assemble_pdf, build_2d_pdf, build_3d_pdf_annotation, build_3d_pdf_embedded_file,
    build_3d_pdf_prc_only, build_block, build_minimal_u3d, build_u3d_file,
    build_u3d_with_compressed_and_pending_blocks, build_u3d_with_uncompressed_triangle,
    pdf_dict_obj, pdf_stream_obj,
};
use crate::U3dCodec;

fn detect_bytes(bytes: &[u8]) -> Confidence {
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default()).unwrap();
    let confidence = U3dCodec.detect(&ctx, root).unwrap();
    ctx.finish_session().unwrap();
    confidence
}

#[test]
fn detects_standalone_u3d_and_3d_pdf_while_rejecting_2d_and_prc_pdfs() {
    let u3d = build_minimal_u3d(false, Some(0.001));
    assert_eq!(detect_bytes(&u3d), Confidence::High);
    assert_eq!(
        detect_bytes(&build_3d_pdf_annotation(&u3d, false)),
        Confidence::High
    );
    assert_eq!(
        detect_bytes(&build_3d_pdf_annotation(&u3d, true)),
        Confidence::High
    );
    assert_eq!(
        detect_bytes(&build_3d_pdf_embedded_file(&u3d)),
        Confidence::High
    );
    assert_eq!(detect_bytes(&build_2d_pdf()), Confidence::No);
    assert_eq!(detect_bytes(&build_3d_pdf_prc_only()), Confidence::No);
    assert_eq!(detect_bytes(b"not a u3d or pdf"), Confidence::No);
}

#[test]
fn each_attached_file_of_a_u3d_pdf_is_named_and_not_decoded() {
    let u3d = build_u3d_with_uncompressed_triangle(Some(0.001));
    let pdf = assemble_pdf(&[
        pdf_dict_obj(
            1,
            0,
            "<< /Type /Catalog /Names << /EmbeddedFiles << /Names [(part.stp) 5 0 R] >> >> >>",
        ),
        pdf_stream_obj(3, 0, "/Type /3D /Subtype /U3D", &u3d, false),
        pdf_dict_obj(
            5,
            0,
            "<< /Type /Filespec /F (part.stp) /EF << /F 6 0 R >> >>",
        ),
        pdf_stream_obj(6, 0, "/Type /EmbeddedFile", b"ISO-10303-21;", false),
    ]);
    let decoded = U3dCodec
        .decode(&mut Cursor::new(pdf), &DecodeOptions::default())
        .expect("decode");
    let named: Vec<_> = decoded
        .report()
        .losses
        .iter()
        .filter(|note| U3dLossCode::PdfAttachmentNotDecoded.matches(note))
        .collect();
    assert_eq!(named.len(), 1);
    assert!(named[0].message.contains("`part.stp` (CAD file)"));
}

#[test]
fn inspects_and_decodes_uncompressed_u3d_scene_and_mesh() {
    let u3d = build_u3d_with_uncompressed_triangle(Some(0.001));
    let summary = U3dCodec
        .inspect(&mut Cursor::new(&u3d), &InspectOptions::default())
        .expect("inspect succeeds");
    assert_eq!(summary.format(), "u3d");
    assert_eq!(summary.container_kind, ContainerKind::Stream);
    assert_eq!(
        summary.dialects().unwrap().primary().dialect().as_str(),
        "u3d:stream"
    );
    assert!(summary.entries.iter().any(|e| e.name == "file-header"));
    assert!(summary
        .entries
        .iter()
        .any(|e| e.name.ends_with("/modifier-chain")));
    assert!(summary
        .entries
        .iter()
        .any(|e| e.name.ends_with("/clod-base-mesh-continuation")));

    let outcome = U3dCodec
        .decode(&mut Cursor::new(&u3d), &DecodeOptions::default())
        .expect("decode succeeds");
    assert!(outcome.report().geometry_transferred());
    assert!(
        outcome.report().losses.is_empty(),
        "{:?}",
        outcome.report().losses
    );
    let source = outcome
        .ir()
        .source
        .as_ref()
        .expect("source metadata present");
    assert_eq!(
        source.dialects().unwrap().primary().dialect().as_str(),
        "u3d:stream"
    );
    assert_eq!(
        source.attributes.get("u3d.meta.Title").map(String::as_str),
        Some("TriangleTest")
    );
    assert_eq!(
        source
            .attributes
            .get("u3d.units_scaling_factor")
            .map(String::as_str),
        Some("0.001")
    );
    assert_eq!(outcome.ir().model.product_definitions.len(), 3);
    assert_eq!(outcome.ir().model.occurrences.len(), 2);
    assert_eq!(outcome.ir().model.tessellations.len(), 1);
    let tess = &outcome.ir().model.tessellations[0];
    assert_eq!(tess.vertex_count(), 3);
    assert_eq!(tess.triangle_count(), 1);
}

#[test]
fn decodes_uncompressed_u3d_without_defined_units_with_units_unspecified_loss() {
    let u3d = build_u3d_with_uncompressed_triangle(None);
    let outcome = U3dCodec
        .decode(&mut Cursor::new(&u3d), &DecodeOptions::default())
        .expect("decode succeeds");
    assert_eq!(outcome.ir().model.tessellations.len(), 1);
    assert!(outcome
        .report()
        .losses
        .iter()
        .any(|note| U3dLossCode::UnitsUnspecified.matches(note)));
}

#[test]
fn inspects_and_decodes_3d_pdf_with_raw_and_flate_u3d_streams() {
    let u3d = build_u3d_with_uncompressed_triangle(Some(0.001));
    for compressed in [false, true] {
        let pdf = build_3d_pdf_annotation(&u3d, compressed);
        let summary = U3dCodec
            .inspect(&mut Cursor::new(&pdf), &InspectOptions::default())
            .expect("inspect succeeds");
        assert_eq!(summary.format(), "u3d");
        assert_eq!(summary.container_kind, ContainerKind::Binary);
        assert_eq!(
            summary.dialects().unwrap().primary().dialect().as_str(),
            "u3d:pdf-3d"
        );
        assert!(summary.losses.is_empty(), "{:?}", summary.losses);
        assert!(summary
            .entries
            .iter()
            .any(|e| e.name.starts_with("u3d-stream[0]")));

        let outcome = U3dCodec
            .decode(&mut Cursor::new(&pdf), &DecodeOptions::default())
            .expect("decode succeeds");
        assert!(
            outcome.report().losses.is_empty(),
            "{:?}",
            outcome.report().losses
        );
        let source = outcome
            .ir()
            .source
            .as_ref()
            .expect("source metadata present");
        assert_eq!(
            source.dialects().unwrap().primary().dialect().as_str(),
            "u3d:pdf-3d"
        );
        assert_eq!(
            source.attributes.get("u3d.pdf_version").map(String::as_str),
            Some("1.7")
        );
        assert_eq!(
            source
                .attributes
                .get("u3d.pdf_embedding")
                .map(String::as_str),
            Some("3d-annotation")
        );
        assert_eq!(outcome.ir().model.tessellations.len(), 1);
    }
}

#[test]
fn emits_typed_losses_for_compressed_progressive_point_line_shading_modifier_and_extension_blocks()
{
    let u3d = build_u3d_with_compressed_and_pending_blocks();
    let outcome = U3dCodec
        .decode(&mut Cursor::new(&u3d), &DecodeOptions::default())
        .expect("decode succeeds with explicit losses");
    let losses = &outcome.report().losses;
    for expected in [
        U3dLossCode::MeshUnreadable,
        U3dLossCode::ProgressiveContinuationPending,
        U3dLossCode::PointSetPending,
        U3dLossCode::LineSetPending,
        U3dLossCode::UnsupportedModifier,
        U3dLossCode::UnsupportedBlock,
    ] {
        assert!(
            losses.iter().any(|note| expected.matches(note)),
            "missing expected loss {expected:?} in {losses:?}"
        );
    }
    // Material Resource (`0xFFFFFF54`) now lowers directly to a CADIR Appearance.
    assert_eq!(outcome.ir().model.appearances.len(), 1);
    assert!(!losses
        .iter()
        .any(|note| U3dLossCode::ShadingResourcesPending.matches(note)));
}

#[test]
fn forced_open_of_2d_and_prc_only_pdf_returns_wrong_format() {
    for pdf in [build_2d_pdf(), build_3d_pdf_prc_only()] {
        let error = U3dCodec
            .inspect(&mut Cursor::new(&pdf), &InspectOptions::default())
            .expect_err("non-U3D PDF must be refused");
        assert!(matches!(error, CodecError::WrongFormat(_)), "{error}");
    }
}

#[test]
fn emits_unsupported_filter_and_unreadable_stream_losses_for_broken_3d_pdfs() {
    let unsupported_filter_pdf = b"%PDF-1.7\n1 0 obj\n<< /Type /3D /Subtype /U3D /Filter /JBIG2Decode /Length 4 >>\nstream\nU3D\0\nendstream\nendobj\n%%EOF\n";
    let outcome = U3dCodec
        .decode(
            &mut Cursor::new(unsupported_filter_pdf),
            &DecodeOptions::default(),
        )
        .expect("broken filter emits loss instead of panicking");
    assert!(outcome
        .report()
        .losses
        .iter()
        .any(|n| U3dLossCode::PdfXrefRebuilt.matches(n)));
    assert!(outcome
        .report()
        .losses
        .iter()
        .any(|n| U3dLossCode::PdfStreamFilterUnsupported.matches(n)));

    let broken_flate_pdf = b"%PDF-1.7\n1 0 obj\n<< /Type /3D /Subtype /U3D /Filter /FlateDecode /Length 6 >>\nstream\n\x78\x9c\xff\xff\xff\xff\nendstream\nendobj\n%%EOF\n";
    let outcome = U3dCodec
        .decode(
            &mut Cursor::new(broken_flate_pdf),
            &DecodeOptions::default(),
        )
        .expect("broken flate emits loss instead of panicking");
    assert!(outcome
        .report()
        .losses
        .iter()
        .any(|n| U3dLossCode::PdfStreamUnreadable.matches(n)));
}

#[test]
fn emits_metadata_unreadable_and_block_unreadable_losses_on_truncated_sections() {
    // Header metadata claims 99 pairs in 4 bytes.
    let bad_meta = build_u3d_file(0, None, &99_u32.to_le_bytes(), &[], &[]);
    let outcome = U3dCodec
        .decode(&mut Cursor::new(&bad_meta), &DecodeOptions::default())
        .expect("corrupt header metadata emits MetadataUnreadable");
    assert!(outcome
        .report()
        .losses
        .iter()
        .any(|n| U3dLossCode::MetadataUnreadable.matches(n)));

    // Truncated trailing block header.
    let mut truncated = build_minimal_u3d(false, None);
    let new_len = u64::try_from(truncated.len() + 4).unwrap();
    truncated[24..32].copy_from_slice(&new_len.to_le_bytes());
    truncated.extend_from_slice(&[0x14, 0xff, 0xff, 0xff]);
    let outcome = U3dCodec
        .decode(&mut Cursor::new(&truncated), &DecodeOptions::default())
        .expect("truncated trailing block emits BlockUnreadable");
    assert!(outcome
        .report()
        .losses
        .iter()
        .any(|n| U3dLossCode::BlockUnreadable.matches(n)));
}

#[test]
fn container_depth_omits_model_pending_losses() {
    let u3d = build_u3d_with_compressed_and_pending_blocks();
    let options = DecodeOptions {
        demand: DecodeDepth::Container.into(),
        ..DecodeOptions::default()
    };
    let outcome = U3dCodec
        .decode(&mut Cursor::new(&u3d), &options)
        .expect("container decode succeeds");
    assert!(outcome.ir().model.tessellations.is_empty());
    assert!(!outcome
        .report()
        .losses
        .iter()
        .any(|n| U3dLossCode::CompressedContinuationPending.matches(n)));
    assert!(!outcome
        .report()
        .losses
        .iter()
        .any(|n| U3dLossCode::PointSetPending.matches(n)));
}

#[test]
fn tight_input_limit_refuses_with_resource_limit() {
    let u3d = build_u3d_with_uncompressed_triangle(Some(0.001));
    let options = DecodeOptions {
        policy: DecodePolicy {
            limits: ResourceLimits {
                max_input_bytes: 24,
                ..ResourceLimits::desktop()
            },
        },
        ..DecodeOptions::default()
    };
    let error = U3dCodec
        .decode(&mut Cursor::new(&u3d), &options)
        .expect_err("input over cap must refuse");
    assert!(
        matches!(error, DecodeFailure::Codec(CodecError::ResourceLimit(_))),
        "{error}"
    );
}

#[test]
fn identifies_mixed_u3d_and_prc_annotations_separately_and_refuses_prc_only() {
    use crate::container;
    use crate::test_support::{
        assemble_pdf, build_minimal_prc_payload, pdf_dict_obj, pdf_stream_obj,
    };

    let u3d = build_minimal_u3d(false, Some(0.001));
    let prc = build_minimal_prc_payload();
    let pdf = assemble_pdf(&[
        pdf_stream_obj(10, 0, "/Type /3D /Subtype /U3D", &u3d, true),
        pdf_stream_obj(11, 0, "/Type /3D /Subtype /PRC", &prc, true),
        pdf_dict_obj(
            20,
            0,
            "<< /Type /Annot /Subtype /3D /NM (U3dAnnot) /3DD 10 0 R >>",
        ),
        pdf_dict_obj(
            21,
            0,
            "<< /Type /Annot /Subtype /3D /NM (PrcAnnot) /3DD 11 0 R >>",
        ),
    ]);

    assert_eq!(detect_bytes(&pdf), Confidence::High);
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(&pdf, &arena, &DecodePolicy::default()).unwrap();
    let opened = container::open(&ctx, root).expect("mixed PDF opens");
    assert_eq!(opened.streams.len(), 1);
    assert_eq!(opened.streams[0].object_id, Some((10, 0)));
    assert_eq!(opened.unsupported_streams().len(), 1);
    assert_eq!(opened.unsupported_streams()[0].object_id, Some((11, 0)));
    assert_eq!(opened.unsupported_streams()[0].subtype, "PRC");
    assert!(opened
        .losses
        .iter()
        .any(|n| U3dLossCode::PdfUnsupportedPayload.matches(n)));
    ctx.finish_session().unwrap();

    // PRC-only PDF must never count as U3D even on forced open.
    let err = U3dCodec
        .inspect(
            &mut Cursor::new(&build_3d_pdf_prc_only()),
            &InspectOptions::default(),
        )
        .expect_err("PRC-only PDF must be rejected by U3D");
    assert!(matches!(err, CodecError::WrongFormat(_)), "{err}");
}

#[test]
fn reversed_object_order_produces_identical_canonical_views_and_streams() {
    use crate::container;
    use crate::test_support::{assemble_pdf, build_two_occurrence_review_objects};

    let u3d = build_u3d_with_uncompressed_triangle(Some(0.001));
    let mut objects = build_two_occurrence_review_objects(&u3d);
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
    assert_eq!(open_f.annotations(), open_r.annotations());
    assert_eq!(open_f.views(), open_r.views());
    assert_eq!(open_f.callouts(), open_r.callouts());
    assert_eq!(open_f.unresolved_link_count(), 0);
    assert_eq!(open_r.unresolved_link_count(), 0);
    ctx_f.finish_session().unwrap();
    ctx_r.finish_session().unwrap();
}

#[test]
fn truncated_stream_and_unresolved_view_ref_report_failure_without_substitution() {
    use crate::container;
    use crate::test_support::{assemble_pdf, pdf_dict_obj, pdf_stream_obj};
    use cadmpeg_pdf::StreamLinkStatus;

    let u3d = build_minimal_u3d(false, Some(0.001));
    // Stream 12 declares 500 bytes but is truncated before EOF.
    let truncated_stream =
        b"12 0 obj\n<< /Type /3D /Subtype /U3D /Length 500 >>\nstream\nU3D\0\x01\nendstream\nendobj\n"
            .to_vec();
    let pdf = assemble_pdf(&[
        pdf_stream_obj(10, 0, "/Type /3D /Subtype /U3D", &u3d, false),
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
    assert_eq!(opened.annotations().len(), 1);
    // Annotation 50 references failed stream 12; must NEVER substitute stream 10.
    assert_eq!(
        opened.annotations()[0].stream_status,
        StreamLinkStatus::Failed((12, 0))
    );
    assert!(!opened.annotations()[0].default_view_resolved);
    assert!(opened
        .losses
        .iter()
        .any(|n| U3dLossCode::PdfStreamUnreadable.matches(n) && n.message.contains("obj 12 0")));
    assert!(opened
        .losses
        .iter()
        .any(|n| U3dLossCode::PdfLinkUnresolved.matches(n) && n.message.contains("obj 77 0")));
    assert!(opened
        .losses
        .iter()
        .any(|n| U3dLossCode::PdfLinkUnresolved.matches(n) && n.message.contains("obj 99 0")));
    assert!(opened
        .losses
        .iter()
        .any(|n| U3dLossCode::PdfLinkUnresolved.matches(n) && n.message.contains("obj 98 0")));
    ctx.finish_session().unwrap();

    // Full decode preserves original bytes/fidelity and emits PdfViewIncomplete.
    let outcome = U3dCodec
        .decode(&mut Cursor::new(&pdf), &DecodeOptions::default())
        .expect("decode retains archival fidelity");
    assert!(outcome
        .report()
        .losses
        .iter()
        .any(|n| U3dLossCode::PdfViewIncomplete.matches(n)));
    let outcome2 = U3dCodec
        .decode(&mut Cursor::new(&pdf), &DecodeOptions::default())
        .expect("second decode retains identical archival digest");
    assert_eq!(
        outcome.source_fidelity().decode_digest,
        outcome2.source_fidelity().decode_digest
    );
    assert_ne!(
        outcome.source_fidelity().decode_digest,
        U3dCodec
            .decode(&mut Cursor::new(&u3d), &DecodeOptions::default())
            .expect("standalone u3d decodes")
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
    assert!(caps.decode_tessellation);
    assert!(!caps.decode_exact_geometry);
    assert!(matches!(
        refuse_lossless_write("out.u3d"),
        Err(CodecError::NotImplemented(_))
    ));

    let u3d = build_u3d_with_uncompressed_triangle(Some(0.001));
    let pdf = assemble_pdf(&build_two_occurrence_review_objects(&u3d));

    // Decoded CADIR keeps both views with identical display names distinctly by PDF obj ID.
    let decoded = U3dCodec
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
        .any(|n| U3dLossCode::PmiSemanticsUnavailable.matches(n)));

    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(&pdf, &arena, &DecodePolicy::default()).unwrap();
    let opened = container::open(&ctx, root).unwrap();

    // 1. Without explicit mapping: documents remain strictly independent.
    let (r1_ir, def_id, occ1_id, occ2_id) = build_delivery_ir(20.0, true, 80.0);
    let r1 = DeliverySnapshot::from_cadir(&r1_ir, "R1", true);
    let unmapped = compare_review_with_delivery(
        opened.annotations(),
        opened.views(),
        opened.callouts(),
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
        opened.annotations(),
        opened.views(),
        opened.callouts(),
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
        .any(|n| U3dLossCode::ExactGeometryUnavailable.matches(n)
            && n.code.taxonomy() == LossTaxonomy::GeometryNotTransferred));
    assert!(cmp_r1
        .losses
        .iter()
        .any(|n| U3dLossCode::PmiSemanticsUnavailable.matches(n)
            && n.code.taxonomy() == LossTaxonomy::PmiOmitted));

    // 3. Move only occurrence 2 by +5 mm (x = 20 and x = 85 mm) in R2.
    let (r2_ir, _, _, _) = build_delivery_ir(20.0, true, 85.0);
    let r2 = DeliverySnapshot::from_cadir(&r2_ir, "R2", true);
    let cmp_r2_stale = compare_review_with_delivery(
        opened.annotations(),
        opened.views(),
        opened.callouts(),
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
        opened.annotations(),
        opened.views(),
        opened.callouts(),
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
        .any(|n| U3dLossCode::OccurrenceAssociationUnresolved.matches(n)
            && n.code.taxonomy() == LossTaxonomy::SourceAssociationOmitted));

    ctx.finish_session().unwrap();
}

#[test]
fn node_with_missing_parent_attaches_to_root_and_reports_loss() {
    let identity = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ];
    let node = crate::test_support::build_group_node("Orphan", "NoSuchParent", identity);
    let bytes = build_u3d_file(0, None, &[], &[node], &[]);
    let decoded = U3dCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .expect("decode succeeds");
    assert!(decoded.report().losses.iter().any(|n| {
        U3dLossCode::OccurrenceAssociationUnresolved.matches(n)
            && n.message.contains("Orphan")
            && n.message.contains("NoSuchParent")
    }));
}

#[test]
fn duplicate_node_name_self_parent_and_cycle_report_losses() {
    let identity = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ];
    let nodes = [
        crate::test_support::build_group_node("Dup", "", identity),
        crate::test_support::build_group_node("Dup", "", identity),
        crate::test_support::build_group_node("Self", "Self", identity),
        crate::test_support::build_group_node("A", "B", identity),
        crate::test_support::build_group_node("B", "A", identity),
    ];
    let bytes = build_u3d_file(0, None, &[], &nodes, &[]);
    let decoded = U3dCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .expect("decode succeeds");
    let msgs: Vec<_> = decoded
        .report()
        .losses
        .iter()
        .filter(|n| U3dLossCode::OccurrenceAssociationUnresolved.matches(n))
        .map(|n| n.message.as_str())
        .collect();
    assert!(msgs.iter().any(|m| m.contains("Dup")), "{msgs:?}");
    assert!(msgs.iter().any(|m| m.contains("Self")), "{msgs:?}");
    assert!(msgs.iter().any(|m| m.contains("cycle")), "{msgs:?}");
}

#[test]
fn unique_root_attached_u3d_nodes_emit_no_association_loss() {
    let identity = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ];
    let nodes = [
        crate::test_support::build_group_node("RootChild", "", identity),
        crate::test_support::build_group_node("Leaf", "RootChild", identity),
    ];
    let bytes = build_u3d_file(0, None, &[], &nodes, &[]);
    let decoded = U3dCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .expect("decode succeeds");
    assert!(
        !decoded
            .report()
            .losses
            .iter()
            .any(|n| U3dLossCode::OccurrenceAssociationUnresolved.matches(n)),
        "{:?}",
        decoded.report().losses
    );
}

#[test]
fn damaged_block_huge_counts_and_truncations_survive_without_panic() {
    use cadmpeg_core::decode::LimitScope;

    // Truncated prefixes of both standalone U3D and 3D PDF never panic.
    let u3d = build_u3d_with_uncompressed_triangle(Some(0.001));
    let pdf = build_3d_pdf_annotation(&u3d, false);
    for sample in [u3d.as_slice(), pdf.as_slice()] {
        for cut in [
            0_usize,
            1,
            8,
            32,
            sample.len() / 2,
            sample.len().saturating_sub(1),
        ] {
            let slice = sample.get(..cut).unwrap_or(sample);
            drop(U3dCodec.inspect(&mut Cursor::new(slice), &InspectOptions::default()));
            drop(U3dCodec.decode(&mut Cursor::new(slice), &DecodeOptions::default()));
        }
    }

    // Compressed CLOD Base Mesh Continuation claiming huge face_count with 2-byte payload
    // must fail cleanly per block without preallocating or panicking.
    let mut payload = Vec::new();
    payload.extend_from_slice(&4_u16.to_le_bytes()); // name len
    payload.extend_from_slice(b"Huge");
    payload.extend_from_slice(&0_u32.to_le_bytes()); // chain_index
    payload.extend_from_slice(&2_000_000_u32.to_le_bytes()); // base_face_count
    payload.extend_from_slice(&0_u32.to_le_bytes()); // base_position_count
    payload.extend_from_slice(&0_u32.to_le_bytes()); // base_normal_count
    payload.extend_from_slice(&0_u32.to_le_bytes()); // base_diffuse_count
    payload.extend_from_slice(&0_u32.to_le_bytes()); // base_specular_count
    payload.extend_from_slice(&0_u32.to_le_bytes()); // base_texcoord_count
    payload.extend_from_slice(&[0_u8; 2]); // truncated compressed stream
    let huge_u3d = build_u3d_file(
        0,
        Some(0.001),
        &[],
        &[],
        &[build_block(0xFFFF_FF3B, &payload, &[])],
    );
    let decoded = U3dCodec
        .decode(&mut Cursor::new(&huge_u3d), &DecodeOptions::default())
        .expect("huge declared face count in compressed block must not abort file");
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|note| U3dLossCode::MeshUnreadable.matches(note)));

    // Corrupt second stream in a 3D PDF does not abort decoding the valid first stream.
    let mut bad_u3d = build_minimal_u3d(false, Some(0.001));
    if let Some(byte) = bad_u3d.get_mut(24) {
        *byte = 4;
    }
    let two_stream_pdf = assemble_pdf(&[
        pdf_dict_obj(1, 0, "<< /Type /Catalog /Pages 2 0 R >>"),
        pdf_dict_obj(2, 0, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
        pdf_dict_obj(
            3,
            0,
            "<< /Type /Page /Parent 2 0 R /Annots [4 0 R 6 0 R] >>",
        ),
        pdf_dict_obj(4, 0, "<< /Type /Annot /Subtype /3D /3DD 5 0 R >>"),
        pdf_stream_obj(5, 0, "/Type /3D /Subtype /U3D", &u3d, false),
        pdf_dict_obj(6, 0, "<< /Type /Annot /Subtype /3D /3DD 7 0 R >>"),
        pdf_stream_obj(7, 0, "/Type /3D /Subtype /U3D", &bad_u3d, false),
    ]);
    let pdf_decoded = U3dCodec
        .decode(&mut Cursor::new(&two_stream_pdf), &DecodeOptions::default())
        .expect("valid stream in 3D PDF must survive bad sibling stream");
    assert_eq!(pdf_decoded.ir().model.tessellations.len(), 1);

    // Session-scoped max_input_bytes = 0 escapes ctx.run_part.
    let mut strict = DecodeOptions::default();
    strict.policy.limits.max_input_bytes = 0;
    let err = U3dCodec
        .decode(&mut Cursor::new(&u3d), &strict)
        .expect_err("max_input_bytes=0 must refuse");
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::ResourceLimit(limit)) if limit.scope == LimitScope::Session
    ));
}
