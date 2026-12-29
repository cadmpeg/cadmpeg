// SPDX-License-Identifier: Apache-2.0
//! Record-decoder tests for the `a5a8` family over synthetic byte fixtures.

#![allow(clippy::doc_markdown)]

use std::io::Cursor;

use cadmpeg_ir::codec::DecodeOptions;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};

use crate::families::object_frames::{object_stream_frames, ObjectFrame};
use crate::test_support::test_a5a8::{
    a5_freeform_curve_stream, a5_guide_curve_stream, a5_surface_stream,
    a5_surface_stream_with_tail, a5_surface_tail, a8_freeform_curve_stream,
    a8_inline_tail_surface_stream, a8_surface_stream, a8_surface_stream_with_pcurve,
    inner_no_directory_a8_catpart,
};

mod curve_and_guide_records;
mod decode_transfer;
mod rolling_ball;
mod spline_headers;
mod surface_suffix;
mod weight_program;

fn a8_freeform_curves(bytes: &[u8]) -> Vec<super::A8FreeformCurve> {
    super::a8_freeform_curves(bytes, object_stream_frames(bytes))
}

use crate::test_support::test_bytes::le_f64;
use crate::variant::Variant;
use crate::CatiaCodec;

#[test]
fn selected_nested_a8_surface_frame_decodes_without_a_flat_rescan() {
    let inner = a8_surface_stream();
    let inner_object_id = u32::from_le_bytes(inner[7..11].try_into().unwrap());
    let mut bytes = vec![0xa8, 0x03, 0x62];
    bytes.extend_from_slice(&u32::try_from(inner.len()).unwrap().to_le_bytes());
    bytes.extend_from_slice(&0x1234_u32.to_le_bytes());
    let inner_start = bytes.len();
    bytes.extend_from_slice(&inner);
    let inner_end = bytes.len();

    assert!(crate::test_support::with_service_context(|ctx| {
        crate::families::a5a8::records::a8_surfaces(
            ctx,
            &bytes,
            &mut crate::nurbs::LaneRefusals::new(),
        )
        .expect("service decode")
    })
    .is_empty());
    let inner_frame = ObjectFrame::at(&bytes, inner_start).expect("the nested frame");
    assert_eq!(
        (inner_frame.end, inner_frame.object_id),
        (inner_end, inner_object_id)
    );
    let header = super::a8_surface_header(&bytes, &inner_frame).expect("service decode");
    assert_eq!(
        (
            crate::test_support::with_service_context(|_ctx| header.u_count())
                .expect("pole count admission"),
            crate::test_support::with_service_context(|_ctx| header.v_count())
                .expect("pole count admission")
        ),
        (3, 3)
    );
    let surface = crate::test_support::with_service_context(|ctx| {
        super::a8_surface(
            ctx,
            &bytes,
            &inner_frame,
            &mut crate::nurbs::LaneRefusals::new(),
        )
        .expect("service decode")
    })
    .expect("selected nested surface");
    let surface = surface.geometry;
    assert_eq!(surface.poles().into_iter().nth(8).unwrap().x, 8.0);
    assert_eq!(ObjectFrame::at(&bytes[..inner_end - 1], inner_start), None);
}

#[test]
fn a8_logical_source_reconstruction_retains_physical_offsets() {
    use crate::wire::records::SourceExtent;

    let logical = a8_inline_tail_surface_stream();
    let split = 100;
    let mut bytes = logical[split..].to_vec();
    bytes.extend_from_slice(&logical[..split]);
    let header_start = logical.len() - split;
    let sources = [vec![
        SourceExtent::within(&bytes, header_start, bytes.len()).unwrap(),
        SourceExtent::within(&bytes, 0, header_start).unwrap(),
    ]];
    let (decoded, expected, independent_empty) = crate::test_support::with_service_context(|ctx| {
        let decoded = super::a8_surfaces_in_sources(
            ctx,
            &bytes,
            &sources,
            &mut crate::nurbs::LaneRefusals::new(),
        )
        .expect("decode the reordered logical source");
        let expected = super::a8_surfaces(ctx, &logical, &mut crate::nurbs::LaneRefusals::new())
            .expect("decode the contiguous surface");
        let independent_sources = [vec![sources[0][0].clone()], vec![sources[0][1].clone()]];
        let independent_empty = super::a8_surfaces_in_sources(
            ctx,
            &bytes,
            &independent_sources,
            &mut crate::nurbs::LaneRefusals::new(),
        )
        .expect("decode the split sources independently")
        .is_empty();
        (decoded, expected, independent_empty)
    });
    let [surface] = decoded.as_slice() else {
        panic!("one reconstructed surface")
    };
    assert_eq!(surface.pos, header_start);
    assert_eq!(surface.geometry, expected[0].geometry);
    assert!(independent_empty);
}

#[test]
fn a8_pool_refusal_gives_up_the_frame_at_its_image_offset() {
    use crate::wire::records::SourceExtent;

    let mut logical = a8_inline_tail_surface_stream();
    let frame = ObjectFrame::at(&logical, 0).expect("one class-34 frame");
    let pole_start = super::parse_a8_surface_header(&logical, &frame)
        .expect("a parsed lattice")
        .pole_start;
    logical[pole_start..pole_start + 8].copy_from_slice(&le_f64(f64::INFINITY));
    let split = 100;
    let mut bytes = logical[split..].to_vec();
    bytes.extend_from_slice(&logical[..split]);
    let header_start = logical.len() - split;
    let sources = [vec![
        SourceExtent::within(&bytes, header_start, bytes.len()).unwrap(),
        SourceExtent::within(&bytes, 0, header_start).unwrap(),
    ]];
    let mut refusal = crate::nurbs::LaneRefusals::new();
    let parts = crate::test_support::with_service_context(|ctx| {
        assert!(
            super::a8_surfaces_in_sources(ctx, &bytes, &sources, &mut refusal)
                .expect("decode the reordered logical source")
                .is_empty()
        );
        refusal.take_given_up(ctx, None)
    })
    .expect("give up the refused frame");
    let [part] = parts.as_slice() else {
        panic!("one given-up frame: {parts:?}");
    };
    let expected = cadmpeg_ir::unknown::part::Part::at(
        "catia",
        "a8-nurbs-surface",
        u64::try_from(header_start).expect("an offset in range"),
        &logical[frame.start..frame.end],
        [cadmpeg_core::decode::ArenaClass::Model],
    )
    .id()
    .expect("part id");
    assert_eq!(part.id(), &expected);
}

#[test]
fn a8_surface_header_survives_an_opaque_pole_representation() {
    let mut bytes = a8_surface_stream();
    bytes[59..67].copy_from_slice(&f64::NAN.to_le_bytes());
    assert!(crate::test_support::with_service_context(|ctx| {
        crate::families::a5a8::records::a8_surfaces(
            ctx,
            &bytes,
            &mut crate::nurbs::LaneRefusals::new(),
        )
    })
    .expect("decode the A8 surfaces")
    .is_empty());
    let headers =
        { crate::families::a5a8::records::a8_surface_headers(&bytes).collect::<Vec<_>>() };
    assert_eq!(headers.len(), 1);
    assert_eq!(headers[0].object_id, 0xdeca_fbad);
    assert_eq!((headers[0].u_degree, headers[0].v_degree), (2, 2));
    assert_eq!(
        (
            headers[0]
                .u_count()
                .expect("fixture U lattice has a valid pole count"),
            headers[0]
                .v_count()
                .expect("fixture V lattice has a valid pole count")
        ),
        (3, 3)
    );
    assert_eq!(headers[0].u_knots.multiplicities(), [3, 3]);
    assert_eq!(headers[0].v_knots.multiplicities(), [3, 3]);
}

/// The object graph keeps a class-34 object whose poles the IR refuses as an
/// unresolved surface, so the refusal is a note and gives up no record.
#[test]
fn an_a8_object_the_graph_keeps_states_its_refusal_as_a_note() {
    let mut bytes = a8_surface_stream_with_pcurve();
    let pole_start = 59;
    bytes[pole_start..pole_start + 8].copy_from_slice(&le_f64(f64::NAN));
    let frame = ObjectFrame::at(&bytes, 0).expect("one class-34 frame");
    let mut refusal = crate::nurbs::LaneRefusals::new();
    assert!(crate::test_support::with_service_context(|ctx| {
        super::a8_surface(ctx, &bytes, &frame, &mut refusal)
    })
    .expect("service decode")
    .is_none());
    let codes = refusal
        .take_notes()
        .into_iter()
        .map(|note| note.code)
        .collect::<Vec<_>>();
    assert_eq!(
        codes,
        [crate::loss::CatiaLossCode::GeometryAnalyticPayloadInvalid.kind()]
    );
}

#[test]
fn a8_surface_rejects_a_pole_grid_outside_its_declared_frame() {
    let mut bytes = a8_surface_stream_with_pcurve();
    let poles = bytes.drain(59..59 + 9 * 24).collect::<Vec<_>>();
    let payload_len = 48 + 141;
    bytes[3..7].copy_from_slice(&u32::try_from(payload_len).unwrap().to_le_bytes());
    let pcurve_start = 11 + payload_len;
    let pcurve_end = pcurve_start + 8 + usize::from(bytes[pcurve_start + 3]);
    bytes.splice(pcurve_end..pcurve_end, poles);
    assert!(crate::test_support::with_service_context(|ctx| {
        super::a8_surfaces(ctx, &bytes, &mut crate::nurbs::LaneRefusals::new())
    })
    .expect("bounded malformed surface")
    .is_empty());
    assert_eq!(
        super::a8_child_run_start(
            &bytes,
            &ObjectFrame::at(&bytes, 0).expect("a surface frame")
        ),
        None
    );
}

#[test]
fn a5_surface_from_record_in_sources_decodes_padded_and_spanning_records() {
    let record_bytes = a5_surface_stream();
    let pad_len = record_bytes.len() + 64;
    let mut data = vec![0xaa_u8; pad_len];
    let prelude = [0xb2_u8, 0x03, 0x20, 0x01, 0x05, 0x00];
    data.extend_from_slice(&prelude);
    let record_offset = data.len();
    data.extend_from_slice(&record_bytes);
    let split = record_offset + 24;
    let extents = vec![
        crate::wire::records::SourceExtent::within(&data, pad_len, split).expect("first extent"),
        crate::wire::records::SourceExtent::within(&data, split, data.len())
            .expect("second extent"),
    ];
    let records = crate::wire::records::consolidated_records_in_sources(
        &data,
        std::slice::from_ref(&extents),
    )
    .expect("scan spanning consolidated records");
    let record = records
        .iter()
        .find(|rec| rec.class() == 0x34)
        .expect("A_34 record");
    assert!(
        record.byte_offset()
            > record
                .payload_bytes(&data, std::slice::from_ref(&extents))
                .unwrap()
                .len()
    );
    let mut refusal = crate::nurbs::LaneRefusals::new();
    let surface = crate::test_support::with_service_context(|ctx| {
        super::a5_surface_from_record_in_sources(
            ctx,
            &data,
            std::slice::from_ref(&extents),
            record,
            &mut refusal,
        )
    })
    .expect("decode succeeds")
    .expect("padded spanning A_34 decodes");
    assert_eq!(surface.pos, record_offset);
}

#[test]
fn a5_surface_limits_select_patches_after_the_leading_knots() {
    use crate::layout::surface_terminal_span_tail as layout;

    let charged = |patches: [u8; 4], limits: [f64; 2], scale: f64| {
        let mut bytes = vec![0xa5, 0x03, 0x34];
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.push(0x05);
        for _ in 0..2 {
            bytes.extend_from_slice(&[0x05, 0x15, 0x08, 0x05]);
            bytes.extend([-2.0_f64, 0.0, 1.0, 3.0, 9.0].into_iter().flat_map(le_f64));
        }
        bytes.push(0x01);
        for pole in 0..25 {
            bytes.extend(
                [f64::from(pole), f64::from(pole % 5), f64::from(pole / 5)]
                    .into_iter()
                    .flat_map(le_f64),
            );
        }
        let mut tail = a5_surface_tail();
        for (slot, patch) in patches.into_iter().enumerate() {
            tail[layout::CONTROLS + slot] = 4 * patch + 1;
        }
        let parameters = [limits[0], limits[1], limits[0], limits[1], scale, 0.0];
        for (slot, value) in parameters.into_iter().enumerate() {
            let at = layout::PARAMETERS + 8 * slot;
            tail[at..at + 8].copy_from_slice(&le_f64(value));
        }
        bytes.extend_from_slice(&tail);
        let payload_len = u32::try_from(bytes.len() - 8).expect("short record");
        bytes[3..7].copy_from_slice(&payload_len.to_le_bytes());
        let mut refusal = crate::nurbs::LaneRefusals::new();
        let surfaces = crate::test_support::with_service_context(|ctx| {
            super::a5_surfaces(ctx, &bytes, &mut refusal)
        })
        .expect("decode");
        assert_eq!(surfaces.len(), 1);
        refusal.take_notes().iter().any(|note| {
            note.code == crate::loss::CatiaLossCode::GeometrySurfaceParametersNotTransferred.kind()
        })
    };

    assert!(!charged([1, 1, 1, 1], [0.0, 1.0], 1.0));
    assert!(!charged([1, 3, 1, 3], [0.0, 6.0], 1.0));
    assert!(charged([1, 3, 1, 3], [0.0, 6.5], 1.0));
    assert!(charged([1, 3, 1, 3], [0.0, 5.0], 1.0));
    assert!(charged([1, 5, 1, 5], [0.0, 1.0], 1.0));
    assert!(charged([1, 1, 1, 1], [0.0, 1.0], 2.0));
}

#[test]
fn a5_surface_refuses_a_non_finite_pole_with_a_give_up() {
    let mut bytes = a5_surface_stream();
    bytes[47..55].copy_from_slice(&f64::NAN.to_le_bytes());
    let mut refusal = crate::nurbs::LaneRefusals::new();
    let parts = crate::test_support::with_service_context(|ctx| {
        assert!(super::a5_surfaces(ctx, &bytes, &mut refusal)
            .expect("decode")
            .is_empty());
        refusal.take_given_up(ctx, None)
    })
    .expect("given up");
    assert_eq!(parts.len(), 1);
    assert_eq!(refusal.note_count(), 1);
}

#[test]
fn a8_surface_parameters_not_transferred_reports_physical_offset() {
    let bytes = a8_inline_tail_surface_stream();
    let frame = ObjectFrame::at(&bytes, 0).expect("one class-34 frame");
    let mut parsed = super::parse_a8_surface_header(&bytes, &frame).expect("parsed header");
    let mut shifted = bytes.clone();
    let tail_start = parsed.pole_start + 9 * 24;
    let tail_end =
        super::a8_surface_suffix_start(&shifted, tail_start, parsed.end).expect("tail end");
    assert!(tail_end > tail_start);
    let patch_at = tail_start;
    if shifted[patch_at] == 0x05 {
        shifted[patch_at] = 0x09;
        shifted[patch_at + 1] = 0x09;
    }
    parsed.end = bytes.len();
    let mut refusal = crate::nurbs::LaneRefusals::new();
    let shift = |p: usize| p + 1000;
    let _ = crate::test_support::with_service_context(|ctx| {
        super::a8_surface_from_parsed(
            ctx,
            &shifted,
            parsed,
            &mut refusal,
            super::A8Refusal::GiveUp(&shift),
        )
    })
    .expect("decode");
    let notes = refusal.take_notes();
    let param_code = crate::loss::CatiaLossCode::GeometrySurfaceParametersNotTransferred.kind();
    let note = notes
        .iter()
        .find(|note| note.code == param_code)
        .expect("expected surface-parameters-not-transferred note");
    assert!(
        note.message.contains("1000"),
        "expected shifted physical offset 1000 in note: {}",
        note.message
    );
}

#[test]
fn a5_and_a8_surfaces_allocate_poles_through_decode_context() {
    let a5 = a5_surface_stream();
    let a5_decoded = crate::test_support::with_service_context(|ctx| {
        super::a5_surfaces(ctx, &a5, &mut crate::nurbs::LaneRefusals::new())
    })
    .expect("a5 pole grid allocates via DecodeContext");
    assert_eq!(a5_decoded.len(), 1);

    let a8 = a8_inline_tail_surface_stream();
    let a8_decoded = crate::test_support::with_service_context(|ctx| {
        super::a8_surfaces(ctx, &a8, &mut crate::nurbs::LaneRefusals::new())
    })
    .expect("a8 pole grid allocates via DecodeContext");
    assert_eq!(a8_decoded.len(), 1);
    assert!(crate::nurbs_surface_control_count(1001, 1000).is_none());
}
