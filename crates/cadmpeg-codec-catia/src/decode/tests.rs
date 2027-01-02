// SPDX-License-Identifier: Apache-2.0
//! Decode-scope tests over synthetic CATPart streams.

#![allow(clippy::doc_markdown)]

use cadmpeg_test_support::{wire, EditableDecodeResult};

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use super::{modeling_graph_scope, points_lie_on_rows};
use crate::native::{CatiaObjectGraph, CatiaOuterContainerBinding};
use crate::test_support::test_container::standard_catpart;
use crate::test_support::test_object_graph::outer_container_object_graph_catpart;
use crate::CatiaCodec;

fn graph(id: &str, stream_name: &str, class_name: &str) -> CatiaObjectGraph {
    CatiaObjectGraph {
        id: id.to_string(),
        byte_offset: 0,
        byte_len: 10,
        finjpl_segment: None,
        outer_container: Some(CatiaOuterContainerBinding {
            data_offset: 0,
            ordinal: 1,
            class_name: class_name.to_string(),
            base_class: "CATFeatCont".to_string(),
            stream_name: stream_name.to_string(),
        }),
        catalog_byte_offset: None,
        catalog: None,
        legacy_run: None,
        records: Vec::new(),
    }
}

#[test]
fn modeling_scope_includes_only_the_declared_part_graph() {
    let graphs = vec![
        graph("part-graph", "part", "CATPrtCont"),
        graph("shape-graph", "shape", "CATSm_Nom_User_Container"),
        graph("design-graph", "design", "CATSmd_Nom_User_Container"),
        graph("camera-graph", "camera", "CameraStartupContainer"),
    ];

    assert_eq!(
        modeling_graph_scope(true, &graphs),
        crate::object_graph::ModelingGraphScope::Scoped("part-graph".to_string())
    );
}

#[test]
fn modeling_scope_does_not_promote_application_extension_graphs() {
    let graphs = vec![
        graph("shape-graph", "shape", "CATSm_Nom_User_Container"),
        graph("design-graph", "design", "CATSmd_Nom_User_Container"),
    ];

    assert_eq!(
        modeling_graph_scope(true, &graphs),
        crate::object_graph::ModelingGraphScope::Unresolved
    );
}

#[test]
fn modeling_scope_rejects_multiple_declared_part_graphs() {
    let graphs = vec![
        graph("first", "first-part", "CATPrtCont"),
        graph("second", "second-part", "CATPrtCont"),
    ];

    assert_eq!(
        modeling_graph_scope(true, &graphs),
        crate::object_graph::ModelingGraphScope::Unresolved
    );
}

#[test]
fn modeling_scope_without_outer_declarations_remains_unbounded() {
    let graphs = vec![graph("fragment-graph", "part", "CATPrtCont")];

    assert_eq!(
        modeling_graph_scope(false, &graphs),
        crate::object_graph::ModelingGraphScope::Unscoped
    );
}

#[test]
fn container_only_stops_before_geometry() {
    let f = standard_catpart();
    let mut cur = Cursor::new(f);
    let opts = DecodeOptions {
        demand: cadmpeg_core::decode::DecodeDepth::Container.into(),
        ..DecodeOptions::default()
    };
    let result = EditableDecodeResult::from(CatiaCodec.decode(&mut cur, &opts).unwrap());
    assert!(!result.report().geometry_transferred());
    assert!(result.report().container_only());
    let unknowns = result.ir().native_unknowns("catia").unwrap();
    assert_eq!(unknowns.len(), 1);
    let retained = &result
        .source_fidelity()
        .retained_records()
        .values()
        .next()
        .expect("retained record");
    assert_eq!(retained.sha256().len(), 64);
    assert!(retained.data().is_some());
    assert_eq!(
        retained.untyped().iter().copied().collect::<Vec<_>>(),
        [cadmpeg_core::decode::ArenaClass::Model]
    );
}

#[test]
fn records_a_route_decoded_carry_no_untyped_mark() {
    let result = EditableDecodeResult::from(
        CatiaCodec
            .decode(
                &mut Cursor::new(standard_catpart()),
                &DecodeOptions::default(),
            )
            .unwrap(),
    );
    assert!(result.report().geometry_transferred());
    assert!(result.source_fidelity().unrepresented().is_empty());
}

#[test]
fn a_route_that_refuses_and_falls_through_states_both_notes_in_the_report() {
    const ROUTES: &[crate::families::Route] = &[crate::families::Route {
        name: "the test route",
        applicable: |_| true,
        decode: |_ctx, _scan, _, refusal| {
            let lanes = cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![
                    cadmpeg_ir::math::Point2::new(0.0, 0.0),
                    cadmpeg_ir::math::Point2::new(1.0, 0.0),
                ],
                Some(vec![1.0]),
                false,
            );
            if crate::nurbs::note_refusal(lanes, refusal, "e5 NURBS pcurve record at byte 96")
                .is_none()
            {
                return Ok(None);
            }
            Ok(Some(crate::families::FamilyOutput {
                ir: cadmpeg_ir::CadIr::empty(),
                report: cadmpeg_ir::codec::DecodeBody::new(
                    cadmpeg_ir::report::decode::DecodeTransfer::ContainerOnly {},
                ),
                annotations: cadmpeg_ir::Annotations::default(),
                unknowns: Vec::new(),
                given_up: Vec::new(),
                admitted_model_entities: 0,
                face_families: crate::face_family::FaceFamilies::default(),
            }))
        },
        standard_face_population: false,
    }];

    let bytes = standard_catpart();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, root) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&bytes, &arena, &policy)
        .expect("a context over the synthetic container");
    let mut refusal = crate::nurbs::LaneRefusals::new();
    let decoded = super::decode_over_routes(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::CatiaCodec),
        root,
        ROUTES,
        &mut refusal,
    )
    .expect("the metadata fallback finishes the decode");

    let messages: Vec<&str> = decoded
        .body
        .losses
        .iter()
        .map(|note| note.message.as_str())
        .collect();
    assert!(
        messages
            .iter()
            .any(|message| message.contains("e5 NURBS pcurve record at byte 96")),
        "the refusal the fallen-through route stated: {messages:?}"
    );
    assert!(
        messages.iter().any(|message| {
            message.contains("the test route refused 1 CATIA record(s)")
                && message.contains("the decode continued to the metadata fallback")
        }),
        "the fall-through statement: {messages:?}"
    );
    let payloads = decoded
        .ir
        .native_unknowns("catia")
        .expect("the native unknowns deserialize")
        .into_iter()
        .map(|record| record.id.as_str().to_owned())
        .collect::<Vec<_>>();
    assert!(!payloads.is_empty(), "the fallback keeps the payload");
    assert!(
        decoded
            .body
            .losses
            .iter()
            .filter(|note| cadmpeg_ir::unknown::part::gives_up(&note.code))
            .all(|note| payloads.iter().all(|payload| !note
                .message
                .split_whitespace()
                .any(|token| token == payload))),
        "no give-up names the kept payload: {messages:?}"
    );
    assert!(
        refusal.take_notes().is_empty(),
        "the sink is drained into the report"
    );
}

#[test]
fn unresolved_outer_stream_identity_withholds_every_modeling_graph() {
    let (mut bytes, _) = outer_container_object_graph_catpart();
    let name = "4bbc295c_1048_62eb7b6f_1825"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<_>>();
    let offset = bytes
        .windows(name.len())
        .position(|window| window == name.as_slice())
        .expect("synthetic outer stream descriptor");
    bytes[offset] = b'x';
    let scan = crate::test_support::scan_service(bytes.clone());
    assert!(scan.has_outer_container_declarations);
    assert!(scan.outer_container_declarations.is_empty());
    let decoded = CatiaCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("complete source without an admitted part stream");
    for (key, expected) in [
        (crate::coverage::DECODED_OBJECT_GRAPH_COUNT, 1),
        (crate::coverage::DECODED_OBJECT_RECORD_COUNT, 2),
        (crate::coverage::MODELING_OBJECT_GRAPH_COUNT, 0),
        (crate::coverage::MODELING_OBJECT_RECORD_COUNT, 0),
        (crate::coverage::RETAINED_UNSCOPED_OBJECT_GRAPH_COUNT, 1),
        (crate::coverage::RETAINED_UNSCOPED_OBJECT_RECORD_COUNT, 2),
    ] {
        assert_eq!(
            wire::coverage_count(decoded.report(), key.as_str()),
            expected
        );
    }
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code == crate::loss::CatiaLossCode::HistoryModelingScopeUnresolved.kind()
    }));
}

#[test]
fn wire_merge_preserves_standard_records_and_charges_one_unlinked_note() {
    let bytes = crate::test_support::test_container::standard_catpart_from_streams(
        &[],
        &crate::test_support::test_b2::b2_line_profile_stream(),
    );
    crate::test_support::with_service_context(|ctx| {
        let scan = crate::families::scan::FamilyScan::read(ctx, bytes).expect("complete container");
        let mut fallback = crate::families::try_decode_wire_fallback(
            ctx,
            &scan,
            &mut crate::nurbs::LaneRefusals::new(),
        )
        .expect("wire decode")
        .expect("wire result");
        let vertex = fallback.ir.geometry.vertices[0].id.clone();
        let cause = cadmpeg_ir::unknown::part::Cause::Undecoded;
        fallback.report.losses.push(
            cadmpeg_ir::unknown::part::GivenUpRecord::new(vertex.clone(), cause, "no reading")
                .loss(),
        );
        let mut ir = fallback.ir.clone();
        ir.geometry.edges.clear();
        let shell = &ir.geometry.shells[0];
        ir.geometry.shells[0] = cadmpeg_ir::topology::Shell::with_members(
            shell.id.clone(),
            ir.geometry.regions[0].id.clone(),
            Vec::new(),
            ir.geometry
                .vertices
                .iter()
                .map(|vertex| vertex.id.clone())
                .collect(),
        );
        let mut unique_curve = ir.geometry.curves[0].clone();
        unique_curve.id =
            cadmpeg_ir::ids::CurveId::mint("catia:test:curve#standard-only".to_owned())
                .expect("curve id");
        ir.geometry.curves.push(unique_curve.clone());
        let standard = crate::families::FamilyOutput {
            ir: ir.clone(),
            report: cadmpeg_ir::codec::DecodeBody::new(
                cadmpeg_ir::report::decode::DecodeTransfer::at(
                    cadmpeg_core::decode::DecodeDepth::Design,
                    true,
                ),
            ),
            annotations: fallback.annotations.clone(),
            unknowns: Vec::new(),
            given_up: Vec::new(),
            admitted_model_entities: 0,
            face_families: crate::face_family::FaceFamilies::default(),
        };
        let original = fallback.ir.geometry.shells[0].id.clone();
        fallback
            .face_families
            .selected_sheets
            .insert(original.clone());
        let output = super::merge_standard_with_wire(ctx, standard, fallback).expect("merge");
        let renamed = &output.ir.geometry.shells[1].id;
        assert_ne!(renamed, &original);
        assert!(output.face_families.selected_sheets.contains(renamed));
        assert!(!output.face_families.selected_sheets.contains(&original));
        assert_eq!(output.ir.geometry.edges.len(), 1);
        assert_eq!(output.ir.geometry.points.len(), 4);
        assert_eq!(output.ir.geometry.vertices.len(), 4);
        assert_eq!(output.ir.geometry.bodies.len(), 2);
        assert_eq!(output.ir.geometry.curves.len(), 2);
        assert!(output.ir.geometry.curves.contains(&unique_curve));
        for point in ir.geometry.points {
            assert!(output.ir.geometry.points.contains(&point));
        }
        for vertex in ir.geometry.vertices {
            assert!(output.ir.geometry.vertices.contains(&vertex));
        }
        let notes: Vec<_> = output
            .report
            .losses
            .iter()
            .filter(|note| {
                note.code == crate::loss::CatiaLossCode::TopologyStandardPointsUnlinked.kind()
            })
            .collect();
        let given_up = output
            .report
            .losses
            .iter()
            .find(|loss| cadmpeg_ir::unknown::part::gives_up(&loss.code))
            .expect("the loss of the wire part");
        let moved = vertex.as_str().replacen('#', "#wire-merge-1/", 1);
        assert!(given_up.message.contains(&moved), "{}", given_up.message);
        assert_eq!(notes.len(), 1);
        assert_eq!(
            notes[0].message,
            "Standard vertices and points remain unlinked to the wire edges."
        );
        assert!(!output.report.losses.iter().any(|note| {
            note.code == crate::loss::CatiaLossCode::GeometryBrepNotTransferred.kind()
        }));
        let mut merged = output.ir;
        cadmpeg_ir::examples::add_document_root(&mut merged);
        merged.finalize();
        let validation = cadmpeg_check::validate::validate_neutral(&merged).expect("validate");
        assert!(validation.is_ok(), "{:?}", validation.findings);
    });
}

#[test]
fn every_transferred_vertex_needs_a_stored_row_and_not_the_reverse() {
    let rows = [
        cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
        cadmpeg_ir::math::Point3::new(10.0, -0.0, 5.0),
        cadmpeg_ir::math::Point3::new(7.0, 7.0, 7.0),
    ];
    let on_rows = |points: &[cadmpeg_ir::math::Point3]| {
        points_lie_on_rows(points.iter().copied(), &rows, 1.0e-5)
    };
    assert!(on_rows(&rows[..2]));
    assert!(on_rows(&[rows[1], rows[1]]));
    assert!(on_rows(&[cadmpeg_ir::math::Point3::new(
        10.0 + 4.0e-6,
        0.0,
        5.0 - 4.0e-6
    )]));
    assert!(!on_rows(&[
        rows[0],
        cadmpeg_ir::math::Point3::new(10.0, 0.0, 5.001)
    ]));
    assert!(!points_lie_on_rows(rows.iter().copied(), &[], 1.0e-5));
    for miss in [
        cadmpeg_ir::math::Point3::new(1.9e-5, 0.0, 0.0),
        cadmpeg_ir::math::Point3::new(7.0e-6, 7.0e-6, 7.0e-6),
    ] {
        assert!(!on_rows(&[miss]));
    }
    assert_eq!(
        super::points_lie_on_rows_bounded(rows.iter().copied(), &rows, 1.0e-5, 1),
        super::RowCheck::Bounded
    );
}

#[test]
fn preview_refused_by_budget_is_charged_and_omitted() {
    use crate::test_support::test_container::{outer_package_catpart, preview_stream, sample_jpeg};

    // Add a JPEG comment segment so the preview is much larger than the native
    // unknown record text attached after decode_result.
    let mut jpeg = sample_jpeg();
    let mut comment = vec![0xff, 0xfe, 0x02, 0x00];
    comment.resize(4 + 510, 0);
    jpeg.splice(2..2, comment);

    let bytes = outer_package_catpart(&[("CATPreview", &preview_stream(&jpeg))]);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    policy.limits.max_retained_bytes =
        cadmpeg_core::decode::u64_from_index(bytes.len() + jpeg.len() - 1);
    let (ctx, root) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&bytes, &arena, &policy)
        .expect("a context over the synthetic container");
    let mut refusal = crate::nurbs::LaneRefusals::new();
    let decoded = super::decode_over_routes(
        &ctx,
        Codec::native_token(&CatiaCodec),
        root,
        crate::families::ROUTES,
        &mut refusal,
    )
    .expect("budget refusal omits only the preview");

    assert!(decoded.ir.model.assets.is_empty());
    let losses: Vec<_> = decoded
        .body
        .losses
        .iter()
        .filter(|note| note.code == crate::loss::CatiaLossCode::PreviewAssetOmitted.kind())
        .collect();
    assert_eq!(losses.len(), 1, "{:?}", decoded.body.losses);
    assert!(
        losses[0].message.contains("retained_bytes"),
        "{}",
        losses[0].message
    );
}

#[test]
fn author_with_control_character_is_stripped_and_charged() {
    use crate::test_support::test_container::{outer_package_catpart, property_sets_stream};

    let props = property_sets_stream(
        false,
        &[(
            "CATSummaryInformation",
            &[("Author", 14, b"Author\x07Name")],
        )],
    );
    let bytes = outer_package_catpart(&[("CATPropertySets", &props)]);
    let decoded = CatiaCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode container with control character in author");
    let source = decoded.ir().source.as_ref().expect("source metadata");
    let author_key = cadmpeg_core::nonblank_literal!("author");
    assert_eq!(source.attributes[&author_key], "AuthorName");
    let losses: Vec<_> = decoded
        .report()
        .losses
        .iter()
        .filter(|note| note.code == crate::loss::CatiaLossCode::HeaderControlsOmitted.kind())
        .collect();
    assert_eq!(losses.len(), 1, "{:?}", decoded.report().losses);
}

#[test]
fn merge_standard_with_wire_renames_released_ids_on_given_up_parts() {
    use cadmpeg_ir::ids::{Identity, VertexId};
    use cadmpeg_ir::unknown::part::{Cause, DecodeParts, Part};

    let colliding = VertexId::mint("catia:test:vertex#0").expect("vertex id");
    let renamed = VertexId::mint("catia:wire:vertex#0").expect("renamed id");
    let mut standard = crate::families::FamilyOutput {
        ir: cadmpeg_ir::CadIr::empty(),
        report: cadmpeg_ir::codec::DecodeBody::new(
            cadmpeg_ir::report::decode::DecodeTransfer::ContainerOnly {},
        ),
        annotations: cadmpeg_ir::Annotations::default(),
        unknowns: Vec::new(),
        given_up: Vec::new(),
        admitted_model_entities: 0,
        face_families: crate::face_family::FaceFamilies::default(),
    };
    standard
        .ir
        .geometry
        .vertices
        .push(cadmpeg_ir::topology::Vertex::new(
            colliding.clone(),
            cadmpeg_ir::ids::PointId::mint("catia:test:point#0").expect("point id"),
        ));
    let mut fallback = crate::families::FamilyOutput {
        ir: cadmpeg_ir::CadIr::empty(),
        report: cadmpeg_ir::codec::DecodeBody::new(
            cadmpeg_ir::report::decode::DecodeTransfer::ContainerOnly {},
        ),
        annotations: cadmpeg_ir::Annotations::default(),
        unknowns: Vec::new(),
        given_up: Vec::new(),
        admitted_model_entities: 0,
        face_families: crate::face_family::FaceFamilies::default(),
    };
    fallback
        .ir
        .geometry
        .vertices
        .push(cadmpeg_ir::topology::Vertex::new(
            colliding.clone(),
            cadmpeg_ir::ids::PointId::mint("catia:test:point#0").expect("point id"),
        ));
    let part = crate::test_support::with_service_context(|ctx| {
        ctx.give_up_part(
            Part::at(
                "catia",
                "wire-part",
                0,
                b"wire",
                [cadmpeg_core::decode::ArenaClass::Model],
            )
            .dropping([Identity::from(colliding.clone())]),
            Cause::Undecoded,
            cadmpeg_core::CodecError::malformed("wire part failed"),
        )
    })
    .expect("given up part");
    fallback.given_up.push(part);

    let merged = crate::test_support::with_service_context(|ctx| {
        super::merge_standard_with_wire(ctx, standard, fallback)
    })
    .expect("merge succeeds");
    assert_eq!(merged.given_up.len(), 1);
    let loss_message = &merged.given_up[0].loss().message;
    assert!(
        !loss_message.contains(colliding.as_str()),
        "colliding id leaked into merged given-up part: {loss_message}"
    );
    assert!(
        loss_message.contains("catia:") && loss_message.contains('#'),
        "expected rewritten id in given-up part loss: {loss_message}"
    );
    let _ = renamed;
}

#[test]
fn a_wire_merge_moves_the_links_of_an_unknown_record_with_the_ids_that_it_renames() {
    let colliding = cadmpeg_ir::ids::VertexId::mint("catia:test:vertex#0").expect("vertex id");
    let side = || {
        let mut side = crate::families::FamilyOutput {
            ir: cadmpeg_ir::CadIr::empty(),
            report: cadmpeg_ir::codec::DecodeBody::new(
                cadmpeg_ir::report::decode::DecodeTransfer::ContainerOnly {},
            ),
            annotations: cadmpeg_ir::Annotations::default(),
            unknowns: Vec::new(),
            given_up: Vec::new(),
            admitted_model_entities: 0,
            face_families: crate::face_family::FaceFamilies::default(),
        };
        side.ir
            .geometry
            .vertices
            .push(cadmpeg_ir::topology::Vertex::new(
                colliding.clone(),
                cadmpeg_ir::ids::PointId::mint("catia:test:point#0").expect("point id"),
            ));
        side
    };
    let mut fallback = side();
    fallback
        .unknowns
        .push(cadmpeg_ir::native::unknown::UnknownRecord::retained(
            cadmpeg_ir::ids::UnknownId::mint("catia:test:unknown#0").expect("unknown id"),
            0,
            vec![1],
            vec![colliding.to_string()],
        ));

    let merged = crate::test_support::with_service_context(|ctx| {
        super::merge_standard_with_wire(ctx, side(), fallback)
    })
    .expect("merge succeeds");

    let renamed = merged.ir.geometry.vertices[1].id.to_string();
    assert_ne!(renamed, colliding.to_string());
    assert_eq!(merged.unknowns[0].links(), [renamed]);
}

#[test]
fn dropped_legacy_run_count_tracks_runs_omitted_from_inventory() {
    assert_eq!(
        super::dropped_legacy_run_count(3, 2).expect("one dropped"),
        1
    );
    assert_eq!(
        super::dropped_legacy_run_count(2, 2).expect("none dropped"),
        0
    );
    assert!(super::dropped_legacy_run_count(1, 2).is_err());
}

#[test]
fn three_untransferred_pmi_tolerances_carry_their_count() {
    let transfer = crate::pmi::geometric_tolerance::Transfer {
        unresolved_candidates: 3,
        ..Default::default()
    };
    let notes = super::tolerance_losses(&transfer);
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].count, Some(3));
    assert_eq!(
        notes[0].code.local_code(),
        "attributes.pmi-tolerance-untransferred"
    );
    assert!(notes[0].message.contains('3'));
}

#[test]
fn route_part_refusal_falls_through_and_clears_fuse() {
    const ROUTES: &[crate::families::Route] = &[crate::families::Route {
        name: "the part-limited test route",
        applicable: |_| true,
        decode: |ctx, _, _, _| {
            let _outer = ctx.enter_nested("test outer")?;
            let _inner = ctx.enter_nested("test inner")?;
            Ok(None)
        },
        standard_face_population: false,
    }];

    let bytes = standard_catpart();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    policy.limits.max_recursion_depth = 1;
    let (ctx, root) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&bytes, &arena, &policy)
        .expect("a context over the synthetic container");
    let mut refusal = crate::nurbs::LaneRefusals::new();
    let decoded = super::decode_over_routes(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::CatiaCodec),
        root,
        ROUTES,
        &mut refusal,
    )
    .expect("part-scoped route refusal falls through to metadata fallback");
    assert!(ctx.resource_refusal().is_none());
    assert!(decoded
        .body
        .losses
        .iter()
        .any(|loss| { loss.code == crate::loss::CatiaLossCode::SourceRouteFellThrough.kind() }));
}

#[test]
fn isolate_section_recovers_part_refusal_and_propagates_session_and_io() {
    let bytes = standard_catpart();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    policy.limits.max_recursion_depth = 1;
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&bytes, &arena, &policy)
        .expect("context");
    let mut losses = Vec::new();
    let recovered = super::isolate_section(&ctx, &mut losses, "test section", || {
        let _guard = ctx.enter_nested("test outer")?;
        let _inner = ctx.enter_nested("test inner")?;
        Ok::<_, cadmpeg_core::CodecError>(7_u32)
    })
    .expect("part refusal must be isolated");
    assert_eq!(recovered, None);
    assert!(ctx.resource_refusal().is_none());
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        cadmpeg_ir::unknown::part::Cause::Undecoded.kind()
    );

    let io_err = super::isolate_section(&ctx, &mut losses, "io section", || {
        Err::<u32, _>(cadmpeg_core::CodecError::Io(std::io::Error::other(
            "disk error",
        )))
    })
    .expect_err("Io error must stay fatal");
    assert!(matches!(io_err, cadmpeg_core::CodecError::Io(_)));

    let mut session_policy = cadmpeg_core::decode::DecodePolicy::service();
    session_policy.limits.max_entities = 0;
    let (session_ctx, _) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(&bytes, &arena, &session_policy)
            .expect("session context");
    let session_err = super::isolate_section(&session_ctx, &mut losses, "session section", || {
        session_ctx.charge_entities(1, "test entity")?;
        Ok::<_, cadmpeg_core::CodecError>(1_u32)
    })
    .expect_err("Session limit must stay fatal");
    assert!(matches!(
        session_err,
        cadmpeg_core::CodecError::ResourceLimit(limit)
            if limit.scope == cadmpeg_core::decode::LimitScope::Session
    ));
}
