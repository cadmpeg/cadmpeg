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
    a5_freeform_curve_stream, a5_guide_curve_stream, a5_surface_extrapolated_tail,
    a5_surface_stream, a5_surface_stream_with_tail, a5_surface_tail, a8_freeform_curve_stream,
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

    assert!(crate::test_support::with_service_context(|_ctx| {
        crate::families::a5a8::records::a8_surfaces(&bytes, &mut crate::nurbs::LaneRefusals::new())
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
    let surface = crate::test_support::with_service_context(|_ctx| {
        super::a8_surface(&bytes, &inner_frame, &mut crate::nurbs::LaneRefusals::new())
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
    let decoded =
        super::a8_surfaces_in_sources(&bytes, &sources, &mut crate::nurbs::LaneRefusals::new())
            .expect("decode the reordered logical source");
    let [surface] = decoded.as_slice() else {
        panic!("one reconstructed surface")
    };
    assert_eq!(surface.pos, header_start);
    let expected = super::a8_surfaces(&logical, &mut crate::nurbs::LaneRefusals::new())
        .expect("decode the contiguous surface");
    assert_eq!(surface.geometry, expected[0].geometry);
    let independent_sources = [vec![sources[0][0].clone()], vec![sources[0][1].clone()]];
    assert!(super::a8_surfaces_in_sources(
        &bytes,
        &independent_sources,
        &mut crate::nurbs::LaneRefusals::new(),
    )
    .expect("decode the split sources independently")
    .is_empty());
}

/// A frame the pool path refuses leaves the document; the decode gives up
/// the frame's bytes at the frame's offset in the `CATPart` image.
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
    assert!(
        super::a8_surfaces_in_sources(&bytes, &sources, &mut refusal)
            .expect("decode the reordered logical source")
            .is_empty()
    );
    let parts = crate::test_support::with_service_context(|ctx| refusal.take_given_up(ctx, None))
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
    assert!(crate::families::a5a8::records::a8_surfaces(
        &bytes,
        &mut crate::nurbs::LaneRefusals::new()
    )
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
    assert!(super::a8_surface(&bytes, &frame, &mut refusal)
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
    assert!(crate::test_support::with_service_context(|_ctx| {
        super::a8_surfaces(&bytes, &mut crate::nurbs::LaneRefusals::new())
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
    let surface = super::a5_surface_from_record_in_sources(
        &data,
        std::slice::from_ref(&extents),
        record,
        &mut refusal,
    )
    .expect("decode succeeds")
    .expect("padded spanning A_34 decodes");
    assert_eq!(surface.pos, record_offset);
}

#[test]
fn a5_surface_interior_knot_span_tail_charges_surface_parameters_not_transferred() {
    use crate::layout::surface_terminal_span_tail as layout;

    let build_multispan = |tail: &[u8]| -> Vec<u8> {
        let mut bytes = vec![0xa5, 0x03, 0x34];
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.push(0x05);
        for _ in 0..2 {
            // degree=1, 3 distinct knots [0.0, 1.0, 3.0] => 3 control points per axis
            bytes.extend_from_slice(&[0x05, 0x0d, 0x0c]);
            bytes.extend([0.0_f64, 1.0, 3.0].into_iter().flat_map(le_f64));
        }
        bytes.push(0x01);
        for pole in 0..9 {
            bytes.extend(
                [f64::from(pole), f64::from(pole % 3), f64::from(pole / 3)]
                    .into_iter()
                    .flat_map(le_f64),
            );
        }
        bytes.extend_from_slice(tail);
        let payload_len = u32::try_from(bytes.len() - 8).unwrap();
        bytes[3..7].copy_from_slice(&payload_len.to_le_bytes());
        bytes
    };

    // Fixed-suffix tail with interior-span limits [0, 1] on knots [0, 1, 3]
    // must NOT be treated as an identity chart; it still charges parameters-not-transferred.
    let mut fixed_tail = a5_surface_tail();
    fixed_tail[layout::PARAMETERS..layout::PARAMETERS + 8].copy_from_slice(&le_f64(0.0));
    fixed_tail[layout::PARAMETERS + 8..layout::PARAMETERS + 16].copy_from_slice(&le_f64(1.0));
    fixed_tail[layout::PARAMETERS + 16..layout::PARAMETERS + 24].copy_from_slice(&le_f64(0.0));
    fixed_tail[layout::PARAMETERS + 24..layout::PARAMETERS + 32].copy_from_slice(&le_f64(1.0));
    let fixed_stream = build_multispan(&fixed_tail);
    let mut fixed_refusal = crate::nurbs::LaneRefusals::new();
    let fixed_surfaces =
        super::a5_surfaces(&fixed_stream, &mut fixed_refusal).expect("decode fixed");
    assert_eq!(fixed_surfaces.len(), 1);
    let fixed_notes = fixed_refusal.take_notes();
    assert!(
        fixed_notes.iter().any(|note| note.code
            == crate::loss::CatiaLossCode::GeometrySurfaceParametersNotTransferred.kind()),
        "expected surface-parameters-not-transferred for interior-span fixed tail: {fixed_notes:?}"
    );

    // Non-fixed-suffix tail with interior-span limits [0, 1] on knots [0, 1, 3]
    // is admitted with the same parameters-not-transferred loss note.
    let mut non_fixed_tail = a5_surface_extrapolated_tail();
    non_fixed_tail[layout::PARAMETERS..layout::PARAMETERS + 8].copy_from_slice(&le_f64(0.0));
    non_fixed_tail[layout::PARAMETERS + 8..layout::PARAMETERS + 16].copy_from_slice(&le_f64(1.0));
    non_fixed_tail[layout::PARAMETERS + 16..layout::PARAMETERS + 24].copy_from_slice(&le_f64(0.0));
    non_fixed_tail[layout::PARAMETERS + 24..layout::PARAMETERS + 32].copy_from_slice(&le_f64(1.0));
    let non_fixed_stream = build_multispan(&non_fixed_tail);
    let mut non_fixed_refusal = crate::nurbs::LaneRefusals::new();
    let non_fixed_surfaces =
        super::a5_surfaces(&non_fixed_stream, &mut non_fixed_refusal).expect("decode non-fixed");
    assert_eq!(non_fixed_surfaces.len(), 1);
    let non_fixed_notes = non_fixed_refusal.take_notes();
    assert!(
        non_fixed_notes
            .iter()
            .any(|note| note.code == crate::loss::CatiaLossCode::GeometrySurfaceParametersNotTransferred.kind()),
        "expected surface-parameters-not-transferred for interior-span non-fixed tail: {non_fixed_notes:?}"
    );
}
