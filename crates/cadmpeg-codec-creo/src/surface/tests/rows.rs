// SPDX-License-Identifier: Apache-2.0

mod prototype_close;
mod row_bounds;

use crate::surface::complete_surface_array_bounds;
use crate::surface::counted_row_bounds;
use crate::surface::rows;
use crate::surface::SurfaceKind;
use crate::surface::TabulatedCylinderFrame;
use crate::test_support::surface_row;

#[test]
fn rejects_duplicate_surface_ids() {
    let duplicate_ids = [7, 0x22, 4, 0x01, 0, 0, 7, 0x24, 4, 0x01, 0, 0];
    assert!(rows(&duplicate_ids).is_empty());
}

#[test]
fn a_header_inside_a_row_body_does_not_repeat_the_id_of_a_row() {
    let mut payload = b"srf_array\0\xf8\x01".to_vec();
    payload.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0]);
    payload.extend_from_slice(&[0x0f, 7, 0x24, 5, 0x01, 0, 0, 0xe3]);
    payload.extend_from_slice(b"crv_array\0\xf8\x00");

    let ids_and_features: Vec<_> = rows(&payload)
        .iter()
        .map(|row| (row.id, row.feature_id))
        .collect();
    assert_eq!(ids_and_features, [(7, 4)]);
}

#[test]
fn a_header_inside_the_header_of_a_row_is_not_a_row() {
    let mut payload = b"srf_array\0\xf8\x01".to_vec();
    payload.extend_from_slice(&[0x27, 0x22, 0x26, 0x01, 0xf6, 0, 0x18, 0xe3]);
    payload.extend_from_slice(b"crv_array\0\xf8\x00");

    let ids_and_features: Vec<_> = rows(&payload)
        .iter()
        .map(|row| (row.id, row.feature_id))
        .collect();
    assert_eq!(ids_and_features, [(0x27, 0x26)]);
}

#[test]
fn decode_reports_rows_that_share_one_surface_id() {
    let mut payload = b"srf_array\0\xf8\x02".to_vec();
    payload.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0, 0x0f, 0xe3]);
    payload.extend_from_slice(&[7, 0x24, 5, 0x01, 0, 0, 0x0f, 0xe3]);
    payload.extend_from_slice(b"crv_array\0\xf3\xf8\0");

    let prt = crate::test_support::build_prt("c", &[("ND:0:VisibGeom:0", payload.clone())]);
    let base = prt
        .windows(payload.len())
        .position(|w| w == payload.as_slice())
        .expect("section payload offset in fixture");
    let result = crate::test_support::decode_prt(&prt);
    let repeated: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == crate::loss::CreoLossCode::SurfaceRowRepeated.kind())
        .collect();
    assert_eq!(repeated.len(), 1);
    assert!(repeated[0].message.contains("has 2 rows"));
    assert!(
        repeated[0]
            .message
            .contains(&format!("id 7 at byte {}", base + 12)),
        "{}",
        repeated[0].message
    );
    assert!(
        repeated[0]
            .message
            .contains(&format!("id 7 at byte {}", base + 20)),
        "{}",
        repeated[0].message
    );
}

#[test]
fn repeated_surface_row_reports_file_offset_when_base_is_nonzero() {
    let mut payload = b"srf_array\0\xf8\x02".to_vec();
    payload.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0, 0x0f, 0xe3]);
    payload.extend_from_slice(&[7, 0x24, 5, 0x01, 0, 0, 0x0f, 0xe3]);
    let (_, readings) = crate::surface::rows_with_packed_readings(&payload);
    let mut losses = Vec::new();
    crate::container::charge_packed_row_readings(100, readings, &mut losses);
    let repeated: Vec<_> = losses
        .iter()
        .filter(|loss| loss.code == crate::loss::CreoLossCode::SurfaceRowRepeated.kind())
        .collect();
    assert_eq!(repeated.len(), 1);
    assert!(
        repeated[0].message.contains("id 7 at byte 112"),
        "{}",
        repeated[0].message
    );
    assert!(
        repeated[0].message.contains("id 7 at byte 120"),
        "{}",
        repeated[0].message
    );
}

#[test]
fn decode_reports_a_refused_prototype_field_of_a_cross_section() {
    let mut payload = b"Sld_Xsections\0srf_array\0\xf8\x01".to_vec();
    payload.extend_from_slice(&[7, 0x24, 4, 0x01, 0, 0]);
    payload.extend_from_slice(b"\xe0\x00srf_prim_ptr(cylinder)\0\xe0\x02local_sys\0\xf9\x04\x03");
    payload.extend_from_slice(&[0x0f, 0x18, 0xe3]);
    payload.extend_from_slice(b"crv_array\0\xf3\xf8\0");

    let result = crate::test_support::decode_section("ND:0:Xsections:0", payload);
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == crate::loss::CreoLossCode::SurfacePrototypeFieldRetained.kind()
    }));
}

#[test]
fn unique_surface_projection_excludes_every_collided_identity() {
    let row = |id, offset| surface_row(id, SurfaceKind::Plane, 4, offset);
    let rows = [row(7, 10), row(8, 20), row(7, 30)];

    assert_eq!(
        crate::identity::uniquely_identified_rows(&rows, |row| row.id)
            .iter()
            .map(|row| row.id)
            .collect::<Vec<_>>(),
        [8]
    );
}

#[test]
fn a_surface_array_memo_gives_the_spans_of_its_section() {
    let mut payload = b"srf_array\0\xf8\x01".to_vec();
    payload.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0]);
    payload.extend_from_slice(b"crv_array\0\xf8\x00");
    let spans = complete_surface_array_bounds(&payload);
    assert_eq!(spans.len(), 1);
    let memo = crate::surface::SurfaceArrayMemo::on();
    for memo in [&memo, &memo, &crate::surface::SurfaceArrayMemo::default()] {
        assert_eq!(memo.of(3, &payload)[..], spans);
    }
    assert!(memo.of(4, b"crv_array\0").is_empty());
}

#[test]
fn a_surface_array_frame_withholds_more_rows_than_the_slots_it_declares() {
    let mut payload = b"srf_array\0\xf8\x01".to_vec();
    payload.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0]);
    payload.extend_from_slice(&[8, 0x24, 5, 0x01, 0, 0]);
    payload.extend_from_slice(b"crv_array\0\xf8\x00");

    assert!(rows(&payload).is_empty());
    assert!(counted_row_bounds(&payload).is_empty());
    assert!(complete_surface_array_bounds(&payload).is_empty());
}

#[test]
fn a_header_inside_a_prototype_parameter_does_not_repeat_the_id_of_a_row() {
    let payload = b"srf_array\0\xf8\x01srf_prim_ptr(torus)\0\xe3\
        \xe0\x02radius1\0\x07\x26\x04\x01\x00\x00\
        \xe0\x02radius2\0\xe4\xe3\x07\x26\x05\x01\x00\x00";

    let ids_and_features: Vec<_> = rows(payload)
        .iter()
        .map(|row| (row.id, row.feature_id))
        .collect();
    assert_eq!(ids_and_features, [(7, 5)]);
}

#[test]
fn empty_surface_table_ignores_header_shaped_bytes_in_curve_table() {
    let mut payload = b"srf_array\0\xf8\x00crv_array\0\xf8\x01".to_vec();
    payload.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0]);
    assert!(rows(&payload).is_empty());
}

#[test]
fn curve_table_collision_does_not_drop_real_surface_row() {
    let mut payload = b"srf_array\0\xf8\x01".to_vec();
    payload.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0]);
    payload.extend_from_slice(b"crv_array\0\xf8\x01");
    payload.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0]);
    let found = rows(&payload);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id, 7);
}

#[test]
fn overfull_surface_array_reports_overfull_reading() {
    let mut payload = b"srf_array\0\xf8\x01".to_vec();
    payload.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0]);
    payload.extend_from_slice(&[8, 0x24, 5, 0x01, 0, 0]);
    payload.extend_from_slice(b"crv_array\0\xf8\x00");

    let (found, readings) = crate::surface::rows_with_packed_readings(&payload);
    assert!(found.is_empty());
    assert!(readings.iter().any(|reading| {
        reading.kept == crate::surface::KeptRowReading::Overfull { declared: 1 }
            && reading.replaced == 2
    }));
}

/// A section with the bytes of `rows` in its surface array and an edge between
/// each pair of `edges`.
fn section_with_edges(count: u8, rows: &[&[u8]], edges: &[[u8; 2]]) -> Vec<u8> {
    let edge_count = u8::try_from(edges.len()).expect("edge count");
    section_with_edge_count(count, rows, edge_count, edges)
}

fn section_with_edge_count(
    count: u8,
    rows: &[&[u8]],
    edge_count: u8,
    edges: &[[u8; 2]],
) -> Vec<u8> {
    let mut payload = [&b"srf_array\0\xf8"[..], &[count]].concat();
    payload.extend(rows.concat());
    payload.extend([&b"crv_array\0\xf3\xf8"[..], &[edge_count]].concat());
    payload.extend(b"topol_ref_data\0");
    for (id, faces) in (70..).zip(edges) {
        crate::test_support::push_generated_topology_row(&mut payload, id, *faces, [id, id]);
    }
    payload
}

/// The row identifiers of `payload`, and what its one frame charges.
fn read(payload: &[u8]) -> (Vec<u32>, Vec<(crate::surface::KeptRowReading, usize)>) {
    let (rows, readings) = crate::surface::rows_with_packed_readings(payload);
    let charged = readings.iter().map(|row| (row.kept, row.replaced));
    (rows.iter().map(|row| row.id).collect(), charged.collect())
}

/// A row 9 that ends at `e3`, a row 11 whose body goes on after its header, and
/// a header 5 in that body or after it.
const HEADER_AFTER_ROW_11: [&[u8]; 3] = [
    &[9, 0x24, 4, 0x01, 0, 11, 0x18, 0xe3],
    &[11, 0x24, 4, 0x01, 0, 0, 0x18, 0x72],
    &[5, 0x28, 6, 0xf6, 1, 7, 0xe3],
];

#[test]
fn edges_that_name_the_rows_at_row_starts_select_the_rows_of_an_overfull_frame() {
    use crate::surface::KeptRowReading::RowStarts;
    let table = |count, edges| read(&section_with_edges(count, &HEADER_AFTER_ROW_11, edges));
    assert_eq!(table(2, &[[9, 11]]), (vec![9, 11], vec![(RowStarts, 1)]));
    // An edge can name a surface that has no row.
    let further = table(2, &[[9, 40], [11, 40]]);
    assert_eq!(further, (vec![9, 11], vec![(RowStarts, 1)]));
    // The count has a place for the third header.
    assert_eq!(table(3, &[[9, 11]]), (vec![9, 11, 5], Vec::new()));
}

#[test]
fn an_overfull_frame_that_its_edges_do_not_settle_keeps_no_row() {
    use crate::surface::KeptRowReading::{Neither, Overfull};
    let withheld = |declared, rows| (Vec::new(), vec![(Overfull { declared }, rows)]);
    let table = |count, edges| read(&section_with_edges(count, &HEADER_AFTER_ROW_11, edges));
    // An edge names the header that is not at a row start: a row can follow a
    // body without a row close.
    assert_eq!(table(2, &[[9, 11], [11, 5]]), withheld(2, 3));
    // No edge names row 11, or any row.
    assert_eq!(table(2, &[[9, 40]]), withheld(2, 3));
    assert_eq!(table(2, &[]), withheld(2, 3));
    // The table counts an edge that is not read, and it can name any header.
    let unread = section_with_edge_count(2, &HEADER_AFTER_ROW_11, 2, &[[9, 11]]);
    assert_eq!(read(&unread), withheld(2, 3));
    // Two edge arrays, and none.
    let mut two_arrays = section_with_edges(2, &HEADER_AFTER_ROW_11, &[[9, 11]]);
    two_arrays.extend(b"crv_array\0\xf3\xf8\0");
    assert_eq!(read(&two_arrays), withheld(2, 3));
    let no_array = [&b"srf_array\0\xf8\x02"[..], &HEADER_AFTER_ROW_11.concat()].concat();
    assert_eq!(read(&no_array), withheld(2, 3));
    // Fewer or more headers at row starts than the count.
    assert_eq!(table(1, &[[9, 11]]), withheld(1, 3));
    let one_start: [&[u8]; 3] = [
        &[9, 0x24, 4, 0x01, 0, 11, 0x18],
        &[11, 0x24, 4, 0x01, 0, 0, 0x18],
        &[5, 0x28, 6, 0xf6, 1, 7, 0xe3],
    ];
    let payload = section_with_edges(2, &one_start, &[[9, 11]]);
    assert_eq!(read(&payload), withheld(2, 3));
    // Bytes after an `e3` of a body repeat the identifier of row 5, which
    // follows a body without a row close.
    let same_id: [&[u8]; 4] = [
        &[9, 0x24, 4, 0x01, 0, 5, 0x18, 0xe3],
        &[5, 0x28, 6, 0xf6, 1, 7, 0x18],
        &[5, 0x24, 4, 0x01, 0, 0, 0x18],
        &[3, 0x24, 6, 0x01, 0, 0, 0x18, 0xe3],
    ];
    let payload = section_with_edges(2, &same_id, &[[9, 5]]);
    assert_eq!(read(&payload), withheld(2, 3));
    // Row 13 starts at two row starts, so four headers do that and not two.
    let mut repeated = HEADER_AFTER_ROW_11.to_vec();
    repeated.push(&[13, 0x24, 4, 0x01, 0, 0, 0x18, 0xe3]);
    repeated.push(&[13, 0x24, 6, 0x01, 0, 0, 0x18, 0xe3]);
    let (rows, charged) = read(&section_with_edges(2, &repeated, &[[9, 11]]));
    assert!(rows.is_empty());
    assert_eq!(charged, [(Neither, 2), (Overfull { declared: 2 }, 3)]);
    // An empty frame has no row for the edges to name.
    let empty = section_with_edges(0, &[&[0x0f, 5, 0x24, 6, 0x01, 0, 0]], &[[9, 11]]);
    assert_eq!(read(&empty), withheld(0, 1));
}

#[test]
fn the_named_record_row_is_a_row_at_a_row_start() {
    // No `e3` stands before its identifier.
    let mut named = b"geom_id\0\x09geom_type\0\x24feat_id\0\x04orient\0\x01".to_vec();
    named.extend(b"boundary_type\0\x00next_geom_ptr\0\x0b\x18\xe3");
    let rows = [&named, HEADER_AFTER_ROW_11[1], HEADER_AFTER_ROW_11[2]];
    let ids = |count, edges| read(&section_with_edges(count, &rows, edges)).0;
    assert_eq!(ids(2, &[[9, 11]]), [9, 11]);
    assert!(ids(2, &[[11, 40]]).is_empty());
}

#[test]
fn a_full_frame_counts_only_rows_that_its_section_keeps() {
    // The header at the row start has a boundary type that cross sections do
    // not keep.
    let mut payload = b"Sld_Xsections\0srf_array\0\xf8\x02".to_vec();
    payload.extend([7, 0x22, 4, 0x01, 0, 8, 0x0f, 0xe3]);
    payload.extend([5, 0x24, 6, 0x01, 1, 0, 0x18]);
    payload.extend([8, 0x22, 4, 0x01, 0, 0, 0x0f, 0xe3]);
    payload.extend(b"crv_array\0\xf3\xf8\0");
    let (rows, readings) = crate::surface::cross_section_rows_with_packed_readings(&payload);
    assert_eq!(rows.iter().map(|row| row.id).collect::<Vec<_>>(), [7, 8]);
    assert!(readings.is_empty(), "{readings:?}");
}

#[test]
fn decode_charges_the_reading_of_an_overfull_frame_and_places_its_rows() {
    use crate::loss::CreoLossCode;
    let decode = |edges: &[[u8; 2]]| {
        let payload = section_with_edges(2, &HEADER_AFTER_ROW_11, edges);
        let result = crate::test_support::decode_section("ND:0:VisibGeom:0", payload);
        let charged = |code: CreoLossCode| {
            let losses = result.report().losses.iter();
            losses.filter(|loss| loss.code == code.kind()).count()
        };
        [
            result.ir().geometry.surfaces.len(),
            charged(CreoLossCode::SurfaceRowStartReading),
            charged(CreoLossCode::SurfaceArrayOverfull),
        ]
    };
    assert_eq!(decode(&[[9, 11]]), [2, 1, 0]);
    assert_eq!(decode(&[[9, 11], [11, 5]]), [0, 0, 1]);
}

#[test]
fn a_header_inside_a_prototype_parameter_gap_does_not_remove_a_real_row() {
    let payload = b"srf_array\0\xf8\x01srf_prim_ptr(torus)\0\xe3\
        \xe0\x02radius1\0\x0e\xe3\x07\x26\x04\x01\x00\x00\
        \xe0\x02radius2\0\x0e\xe3\x07\x26\x05\x01\x00\x00";

    let ids_and_features: Vec<_> = rows(payload)
        .iter()
        .map(|row| (row.id, row.feature_id))
        .collect();
    assert_eq!(ids_and_features, [(7, 5)]);
}

#[test]
fn contour_records_report_a_loss_for_a_truncated_contour_chain() {
    let mut payload = b"srf_array\0\xf8\x01".to_vec();
    payload.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0]);
    payload.extend_from_slice(&[0x18, 0xe3, 0x18, 0xe3]);
    // Canonical 2-byte curve header id (0x80, 0x01), trv = 0x01, truncated envelope.
    payload.extend_from_slice(&[0x80, 0x01, 0x01, 0x18]);
    let parsed_rows = rows(&payload);
    assert_eq!(parsed_rows.len(), 1);
    let mut losses = Vec::new();
    let mut contours = Vec::new();
    let mut unresolved = crate::surface::UnresolvedContourChains::default();
    super::with_decode_ctx(&payload, |ctx| {
        crate::surface::parameter_records_for_rows_cached(
            ctx,
            &crate::scalar::ScalarCache::from_section(&payload),
            &payload,
            &parsed_rows,
            &[],
            Some((&mut contours, &mut unresolved)),
            &mut losses,
        )
    });
    unresolved.finish(&mut losses);
    assert!(contours.is_empty());
    assert!(
        losses.iter().any(
            |loss| loss.code == crate::loss::CreoLossCode::SurfaceContourChainUnresolved.kind()
        ),
        "truncated contour chain must push SurfaceContourChainUnresolved"
    );
}

#[test]
fn contour_records_use_frame_bounded_row_end_when_parameter_pass_spans_past_frame() {
    let mut payload = b"srf_array\0\xf8\x01".to_vec();
    payload.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0]);
    payload.extend_from_slice(&[0x18, 0xe3, 0x18, 0xe3]);
    // Complete contour chain inside the first frame: curve id 1, trv = 0x01, 4 zero scalars, 0xe1.
    payload.extend_from_slice(&[0x80, 0x01, 0x01, 0x18, 0x18, 0x18, 0x18, 0xe1]);
    // Second frame causes headers' next_row to point past the first frame's end.
    payload.extend_from_slice(b"srf_array\0\xf8\x01");
    payload.extend_from_slice(&[8, 0x22, 4, 0x01, 0, 0, 0x18, 0xe3]);

    let parsed_rows = rows(&payload);
    assert_eq!(parsed_rows.len(), 2);
    let mut losses = Vec::new();
    let mut contours = Vec::new();
    let mut unresolved = crate::surface::UnresolvedContourChains::default();
    super::with_decode_ctx(&payload, |ctx| {
        crate::surface::parameter_records_for_rows_cached(
            ctx,
            &crate::scalar::ScalarCache::from_section(&payload),
            &payload,
            &parsed_rows,
            &[],
            Some((&mut contours, &mut unresolved)),
            &mut losses,
        )
    });
    unresolved.finish(&mut losses);
    assert_eq!(contours.len(), 1);
    assert_eq!(contours[0].surface_id, 7);
    assert_eq!(contours[0].curve_header_id, 1);
    assert_eq!(contours[0].trv, 0x01);
    assert!(!losses
        .iter()
        .any(|loss| loss.code == crate::loss::CreoLossCode::SurfaceContourChainUnresolved.kind()));
}

#[test]
fn shared_local_system_token_refuses_truncated_zero_unit_y_pair() {
    let result =
        crate::scalar::decode_shared_local_system_token(&[0x18, 0xe5], 0, false, true, 2, || false);
    assert!(matches!(
        result,
        crate::scalar::SharedLocalSystemToken::Refuse
    ));
}

#[test]
fn contour_chain_keeps_prior_contours_and_reports_truncation() {
    // First contour: curve_header_id 0x80 0x07 (7), trv 0x01, 4 scalar slots (0x18 each), close e3.
    // Second contour: truncated (0xff invalid header).
    let mut payload = b"srf_array\0\xf8\x01".to_vec();
    payload.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0, 0x18, 0xe3, 0x18, 0xe3]);
    payload.extend_from_slice(&[0x80, 0x07, 0x01, 0x18, 0x18, 0x18, 0x18, 0xe3, 0xff]);
    let parsed_rows = rows(&payload);
    assert_eq!(parsed_rows.len(), 1);
    let mut losses = Vec::new();
    let mut contours = Vec::new();
    let mut unresolved = crate::surface::UnresolvedContourChains::default();
    super::with_decode_ctx(&payload, |ctx| {
        crate::surface::parameter_records_for_rows_cached(
            ctx,
            &crate::scalar::ScalarCache::from_section(&payload),
            &payload,
            &parsed_rows,
            &[],
            Some((&mut contours, &mut unresolved)),
            &mut losses,
        )
    });
    unresolved.finish(&mut losses);
    assert_eq!(contours.len(), 1);
    assert_eq!(contours[0].curve_header_id, 7);
    assert!(losses
        .iter()
        .any(|loss| loss.code == crate::loss::CreoLossCode::SurfaceContourChainUnresolved.kind()));
}

#[test]
fn multiple_unresolved_contour_chains_collapse_to_one_counted_loss() {
    let mut payload = b"srf_array\0\xf8\x02".to_vec();
    // Row 7: truncated contour chain (kept 0).
    payload.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0, 0x18, 0xe3, 0x18, 0xe3]);
    payload.extend_from_slice(&[0x80, 0x01, 0x01, 0x18]);
    // Row 8: one valid contour followed by invalid header byte (kept 1).
    payload.extend_from_slice(&[8, 0x22, 4, 0x01, 0, 0, 0x18, 0xe3, 0x18, 0xe3]);
    payload.extend_from_slice(&[0x80, 0x07, 0x01, 0x18, 0x18, 0x18, 0x18, 0xe3, 0xff]);
    let parsed_rows = rows(&payload);
    assert_eq!(parsed_rows.len(), 2);
    let mut losses = vec![crate::loss::CreoLossCode::PlaneEnvelopeUnresolved.note("unrelated")];
    let mut contours = Vec::new();
    let mut unresolved = crate::surface::UnresolvedContourChains::default();
    super::with_decode_ctx(&payload, |ctx| {
        crate::surface::parameter_records_for_rows_cached(
            ctx,
            &crate::scalar::ScalarCache::from_section(&payload),
            &payload,
            &parsed_rows,
            &[],
            Some((&mut contours, &mut unresolved)),
            &mut losses,
        )
    });
    assert!(
        losses.iter().all(
            |loss| loss.code != crate::loss::CreoLossCode::SurfaceContourChainUnresolved.kind()
        ),
        "accumulator should not emit per-row contour notes before finish"
    );
    // Simulate a second section pass sharing the same accumulator.
    super::with_decode_ctx(&payload, |ctx| {
        crate::surface::parameter_records_for_rows_cached(
            ctx,
            &crate::scalar::ScalarCache::from_section(&payload),
            &payload,
            &parsed_rows[..1],
            &[],
            Some((&mut contours, &mut unresolved)),
            &mut losses,
        )
    });
    unresolved.finish(&mut losses);
    assert_eq!(contours.len(), 1);
    assert_eq!(contours[0].curve_header_id, 7);
    let kind = crate::loss::CreoLossCode::SurfaceContourChainUnresolved.kind();
    let contour_losses: Vec<_> = losses.iter().filter(|loss| loss.code == kind).collect();
    assert_eq!(contour_losses.len(), 1);
    assert_eq!(contour_losses[0].count, Some(3));
    assert!(losses
        .iter()
        .any(|loss| loss.code == crate::loss::CreoLossCode::PlaneEnvelopeUnresolved.kind()));
}

#[test]
fn damaged_first_contour_reports_a_loss_while_absent_tails_do_not() {
    let kind = crate::loss::CreoLossCode::SurfaceContourChainUnresolved.kind();
    let decode = |tail: &[u8]| {
        let mut payload = b"srf_array\0\xf8\x01".to_vec();
        payload.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0]);
        payload.extend_from_slice(tail);
        let parsed_rows = rows(&payload);
        assert_eq!(parsed_rows.len(), 1);
        let mut losses = Vec::new();
        let mut contours = Vec::new();
        let mut unresolved = crate::surface::UnresolvedContourChains::default();
        super::with_decode_ctx(&payload, |ctx| {
            crate::surface::parameter_records_for_rows_cached(
                ctx,
                &crate::scalar::ScalarCache::from_section(&payload),
                &payload,
                &parsed_rows,
                &[],
                Some((&mut contours, &mut unresolved)),
                &mut losses,
            )
        });
        unresolved.finish(&mut losses);
        (contours, losses)
    };
    // Complete 10-slot plane envelope + 12-slot identity local_sys closed by e1 e3.
    let mut complete_plane_null_contour = vec![
        0x18, 0x18, 0x0f, 0x0f, 0x18, 0x18, 0x18, 0x0f, 0x0f, 0x18, 0xe3, // 10-slot envelope
        0x0f, 0x18, 0x18, 0x18, 0x0f, 0x18, 0x18, 0x18, 0x0f, 0x18, 0x18,
        0x18, // 12-slot local_sys
        0xe1, 0xe3, // null contour close
        0x84, 0x32, 0xe1, 0xe3, // datum tail
    ];
    let (contours, losses) = decode(&complete_plane_null_contour);
    assert!(contours.is_empty());
    assert!(!losses.iter().any(|loss| loss.code == kind));
    // Verify plane_rows::read_row actually recognized the null_contour close.
    let plane_body_len = complete_plane_null_contour.len() - 4;
    let plane_row =
        crate::surface::plane_rows::read_body(&complete_plane_null_contour[..plane_body_len])
            .expect("valid complete plane row");
    assert!(plane_row.compound_closed && plane_row.null_contour);
    // Even trailing bytes that look like a damaged contour after null_contour stay ignored.
    complete_plane_null_contour.truncate(plane_body_len);
    complete_plane_null_contour.extend_from_slice(&[0x80, 0x01, 0x99]);
    let (contours, losses) = decode(&complete_plane_null_contour);
    assert!(contours.is_empty());
    assert!(!losses.iter().any(|loss| loss.code == kind));

    for (name, tail) in [
        (
            "invalid trv byte",
            &[0x18, 0xe3, 0x18, 0xe3, 0x80, 0x01, 0x99][..],
        ),
        (
            "truncated 2-byte header",
            &[0x18, 0xe3, 0x18, 0xe3, 0x80][..],
        ),
        (
            "zero 2-byte header id",
            &[
                0x18, 0xe3, 0x18, 0xe3, 0x80, 0x00, 0x01, 0x18, 0x18, 0x18, 0x18, 0xe1,
            ][..],
        ),
        (
            "preceding scalar ending in 0xe1 before damaged contour",
            &[
                0x18, 0xe3, 0x46, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xe1, 0xe3, 0x80, 0x01, 0x99,
            ][..],
        ),
    ] {
        let (contours, losses) = decode(tail);
        assert!(contours.is_empty(), "{name}: expected no contours");
        assert!(
            losses.iter().any(|loss| loss.code == kind),
            "{name}: expected SurfaceContourChainUnresolved, got {losses:?}"
        );
    }
    for (name, tail) in [
        (
            "row tail e1",
            &[0x18, 0xe3, 0x18, 0xe3, 0xe1, 0x01, 0x02][..],
        ),
        ("null contour pointer", &[0x18, 0xe3, 0x18, 0xe3, 0xf1][..]),
        (
            "exact datum id-e1-e3 tail",
            &[0x18, 0xe3, 0x18, 0xe3, 0x84, 0x32, 0xe1, 0xe3][..],
        ),
        (
            "exact datum id-e1-f4 tail",
            &[0x18, 0xe3, 0x18, 0xe3, 0x84, 0x36, 0xe1, 0xf4, 0x05][..],
        ),
    ] {
        let (contours, losses) = decode(tail);
        assert!(contours.is_empty(), "{name}: expected no contours");
        assert!(
            !losses.iter().any(|loss| loss.code == kind),
            "{name}: expected no SurfaceContourChainUnresolved, got {losses:?}"
        );
    }
}

#[test]
fn tabulated_cylinder_curve_replay_reports_a_loss_when_damaged() {
    let mut payload = b"srf_array\0\xf8\x01".to_vec();
    payload.extend_from_slice(&[7, 0x2c, 4, 0x01, 0, 0, 0x18, 0xe3]);
    // Curve id 5 followed by the 12-byte tabulated replay SIGNATURE, then truncated bytes.
    payload.extend_from_slice(&[
        0x05, 0x13, 0xe2, 0x01, 0x00, 0x03, 0x18, 0xe6, 0x0f, 0xe6, 0xf8, 0x04, 0xf7,
    ]);
    payload.extend_from_slice(b"crv_array\0\xf8\x00");

    let result = crate::test_support::decode_section("ND:0:VisibGeom:0", payload);
    assert!(
        result.report().losses.iter().any(|loss| {
            loss.code == crate::loss::CreoLossCode::TabulatedCylinderReplayUnresolved.kind()
        }),
        "damaged tabulated cylinder replay must record TabulatedCylinderReplayUnresolved: {:?}",
        result.report().losses
    );
}

#[test]
fn tabulated_cylinder_frame_rejects_nonfinite_coordinates() {
    let prefixes = [0x18; 6];
    for index in 0..6 {
        for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut values = [0.0; 6];
            values[index] = invalid;
            assert!(TabulatedCylinderFrame::new(values, prefixes).is_none());
        }
    }
    let values = [-1.0, 0.0, 1.0, 2.0, 3.0, 4.0];
    let frame = TabulatedCylinderFrame::new(values, prefixes).unwrap();
    assert_eq!(frame.values(), values);
    assert_eq!(frame.prefixes(), prefixes);
}

#[test]
fn forward_find_answers_each_query_as_find_from_does() {
    let haystack = b"..crv_array\0..crv_array\0crv_array\0..";
    let needle = b"crv_array\0";
    let mut forward = crate::surface::ForwardFind::new(haystack, needle);
    for from in [0, 0, 3, 2, 14, 15, 24, 25, 1, 36, 37, 100, 13] {
        assert_eq!(
            forward.at_or_after(from),
            cadmpeg_core::bytes::find_from(haystack, needle, from),
            "query at {from}"
        );
    }
}

#[test]
fn compact_cone_body_end_skips_ambiguous_early_close() {
    let cache = crate::scalar::ScalarCache::default();
    let angle = -0.5_f64;
    let raw = angle.to_be_bytes();
    assert_eq!(&raw[..2], &[0xbf, 0xe0]);
    // 0xb3 maps via dict_head to 0xbfe0.
    let mut angle_bytes = vec![0xb3];
    angle_bytes.extend_from_slice(&raw[2..]);

    let mut unique = vec![
        0x0f, 0x18, 0x18, 0x18, 0x0f, 0x18, 0x18, 0x18, 0x0f, 0x18, 0x18, 0x18,
    ];
    unique.extend_from_slice(&angle_bytes);
    assert!(
        crate::surface::decode_compact_matrix_cone_frame(&unique, &cache).is_some(),
        "baseline unique cone frame must decode"
    );

    // slot_start=0 reads b[0..8] as one 0x19 sub-unit scalar (~2e-19) and
    // b[8..15] as seven 1-byte scalars -> col0=(eps,-1,0), col1=(1,0,0), col2=(0,0,1).
    // slot_start=1 reads b[1..7] as seven scalars (0x18 0xe5 = three zeros) and
    // b[7..15] as one 0x19 sub-unit scalar -> col0=(1,0,0), col1=(0,1,eps), col2=(0,0,1).
    let mut ambiguous = vec![
        0x19, 0x0f, 0x18, 0xe5, 0x0f, 0x18, 0x18, 0x19, 0x0f, 0x18, 0x10, 0x18, 0x18, 0x18, 0x18,
        0x0f, 0x18, 0x18, 0x18,
    ];
    ambiguous.extend_from_slice(&angle_bytes);
    let first_close = ambiguous.len();
    assert!(
        crate::surface::decode_compact_matrix_cone_frame(&ambiguous, &cache).is_none(),
        "constructed early prefix must be ambiguous for decode_compact_matrix_cone_frame"
    );

    let mut full = ambiguous;
    full.push(crate::psb::token::COMPOUND_CLOSE);
    full.extend_from_slice(&unique);
    full.push(crate::psb::token::COMPOUND_CLOSE);
    let expected_close = full.len() - 1;
    assert_eq!(
        crate::surface::compact_cone_body_end(&full, &cache),
        Some(expected_close),
        "must skip ambiguous early close at {first_close}"
    );
}

#[test]
fn an_unmatched_counted_table_admits_no_header_outside_it() {
    let mut payload = b"srf_array\0\xf8\x01".to_vec();
    payload.extend_from_slice(&[0x0f, 0xe3]);
    payload.extend_from_slice(b"crv_array\0\xf8\x02\xe3");
    payload.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0, 0x0f, 0xe3]);
    payload.extend_from_slice(&[7, 0x24, 5, 0x01, 0, 0, 0x0f, 0xe3]);

    let (found, readings) = crate::surface::rows_with_packed_readings(&payload);
    assert_eq!(found, []);
    assert_eq!(readings, []);

    let mut payload = b"srf_array\0\xf8\x01\x0f\xe3crv_array\0\xf8\x01\xe3".to_vec();
    payload.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0]);
    assert_eq!(rows(&payload), []);
}
