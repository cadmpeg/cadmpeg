use crate::families::standard::fbb::fbb_population_layouts;
use crate::families::standard::fbb::parse_edge_tables;
use crate::families::standard::fbb::parse_trim_chain;
use crate::families::standard::fbb::population_spine;
use crate::families::standard::fbb::standard_edge_count;
use crate::families::standard::fbb::standard_face_count;
use crate::families::standard::fbb::standard_fbb_groups;
use crate::families::standard::fbb::EDGE_DELIMITER;
use crate::families::standard::tests::{triangle_packet, trim_record_at, Spine};
use crate::families::standard::trim_packet::trim_sequence;

#[test]
fn trim_chain_requires_exact_packet_count_and_boundary_landing() {
    let incidental = triangle_packet([90, 91, 92]);
    let first = triangle_packet([0, 1, 2]);
    let second = triangle_packet([3, 4, 5]);
    let mut bytes = incidental;
    bytes.push(0);
    bytes.extend_from_slice(&first);
    bytes.extend_from_slice(&second);

    let records = { parse_trim_chain(&bytes, bytes.len(), 2, 2) }.expect("exact chain");
    assert_eq!(records[0].packet.handles(), [0, 1, 2]);
    assert_eq!(records[1].packet.handles(), [3, 4, 5]);
    assert_eq!(records[0].packet.independent_count(), 1);
    assert!(records[0].packet.strip_lengths().is_empty());
    assert!(records[0].packet.fan_lengths().is_empty());
    assert!(parse_trim_chain(&bytes, bytes.len(), 2, 3).is_none());
}

#[test]
fn trim_chain_reads_the_empty_packet_of_a_face_without_triangles() {
    let normal = [0.0f32, 0.0, 1.0].map(f32::to_le_bytes).concat();
    for (kind, frame) in [(0x40, &[][..]), (0x48, normal.as_slice())] {
        let mut bytes = triangle_packet([0, 1, 2]);
        bytes.extend_from_slice(&[0x01, kind, 0xff, 0, 0, 0, 0]);
        bytes.extend_from_slice(frame);
        bytes.extend_from_slice(&triangle_packet([3, 4, 5]));

        let records = parse_trim_chain(&bytes, bytes.len(), 3, 2).expect("complete chain");
        let handles = records
            .iter()
            .map(|record| record.packet.handles())
            .collect::<Vec<_>>();
        assert_eq!(handles, [&[0, 1, 2][..], &[], &[3, 4, 5]]);
        assert!(records[1].packet.triangles().is_empty());

        let budget = cadmpeg_core::decode::WorkBudget::new(1_000);
        let (forward, end) =
            trim_sequence(&bytes, 0, 3, 256, &budget).expect("the same chain from its start");
        assert_eq!(end, bytes.len());
        assert_eq!(forward, records);
    }
}

#[test]
fn trim_record_is_empty_exactly_when_its_kind_names_no_block() {
    assert!(trim_record_at(&[0x01, 0x40, 0xff, 1, 0, 0, 0, 0, 7], 2).is_none());
    assert!(trim_record_at(&[0x01, 0x41, 0, 0xff, 0, 0, 0, 0], 2).is_none());
}

#[test]
fn trim_record_ends_after_its_handles() {
    let bytes = triangle_packet([10, 11, 12]);
    let (record, end) = trim_record_at(&bytes, 2).expect("trim packet");
    assert_eq!(end, bytes.len());
    assert_eq!(record.packet.triangles(), [[10, 11, 12]]);
}

#[test]
fn trim_record_uses_the_complete_handle_span_as_its_count_bound() {
    let handle_count = 500_001u32;
    let strip_length = handle_count - 3;
    let mut bytes = vec![0x01, 0x43, 0x01, 0x01, 0xff];
    bytes.extend_from_slice(&handle_count.to_le_bytes());
    bytes.push(0xff);
    bytes.extend_from_slice(&strip_length.to_le_bytes());
    bytes.extend(std::iter::repeat_n(
        0,
        cadmpeg_core::decode::index_from_u32(handle_count),
    ));

    let (record, end) = trim_record_at(&bytes, 1).expect("complete handle span");
    assert_eq!(
        record.packet.handles().len(),
        cadmpeg_core::decode::index_from_u32(handle_count)
    );
    assert_eq!(end, bytes.len());
}

#[test]
fn trim_record_rejects_invalid_present_frame_vector() {
    let mut bytes = vec![0x01, 0x49, 0x01, 0xff, 0x03, 0x00, 0x00, 0x00];
    for value in [2.0f32, 0.0, 0.0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&[0, 10, 0, 11, 0, 12]);

    assert!(trim_record_at(&bytes, 2).is_none());
    assert!(parse_trim_chain(&bytes, bytes.len(), 1, 2).is_none());

    let mut non_finite = bytes[..8].to_vec();
    for value in [f32::NAN, 0.0, 1.0] {
        non_finite.extend_from_slice(&value.to_le_bytes());
    }
    non_finite.extend_from_slice(&[0, 10, 0, 11, 0, 12]);
    assert!(trim_record_at(&non_finite, 2).is_none());
}

#[test]
fn trim_record_accepts_binary32_round_trip_frame_vector() {
    let mut bytes = vec![0x01, 0x49, 0x01, 0xff, 0x03, 0x00, 0x00, 0x00];
    for value in [0.577_350_26f32, 0.577_350_26, 0.577_350_26] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&[0, 10, 0, 11, 0, 12]);

    let (record, _) = trim_record_at(&bytes, 2).expect("binary32 unit vector");
    assert!(record.frame_vector.is_some());
}

#[test]
fn trim_record_rejects_frame_vector_outside_binary32_round_trip_bound() {
    let mut bytes = vec![0x01, 0x49, 0x01, 0xff, 0x03, 0x00, 0x00, 0x00];
    for value in [1.00001f32, 0.0, 0.0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&[0, 10, 0, 11, 0, 12]);

    assert!(trim_record_at(&bytes, 2).is_none());
}

#[test]
fn forced_trim_chain_has_no_recursive_depth_limit() {
    const RECORD_COUNT: usize = 10_000;
    let packet = triangle_packet([0, 0, 0]);
    let bytes = packet.repeat(RECORD_COUNT);

    let records = { parse_trim_chain(&bytes, bytes.len(), RECORD_COUNT, 2) }
        .expect("forced trim packet chain");

    assert_eq!(records.len(), RECORD_COUNT);
    assert!(records
        .iter()
        .all(|record| record.packet.handles() == [0, 0, 0]));
}

#[test]
fn trim_packet_retains_primitive_partition_lengths() {
    let mut bytes = vec![
        0x01, 0x47, 0x01, 0x01, 0x01, 0xff, 0x0a, 0x00, 0x00, 0x00, 0x03, 0x04,
    ];
    for handle in 0u16..10 {
        bytes.extend_from_slice(&handle.to_be_bytes());
    }
    let [record] = { parse_trim_chain(&bytes, bytes.len(), 1, 2) }
        .expect("mixed primitive packet")
        .try_into()
        .expect("one packet");
    assert_eq!(record.packet.independent_count(), 1);
    assert_eq!(record.packet.strip_lengths(), [3]);
    assert_eq!(record.packet.fan_lengths(), [4]);
}

#[test]
fn trim_chain_accepts_width_matched_u16be_primitive_lengths() {
    let mut bytes = vec![0x01, 0x4b, 0x01, 0x01, 0xff];
    bytes.extend_from_slice(&6u32.to_le_bytes());
    for value in [1.0f32, 0.0, 0.0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&3u16.to_be_bytes());
    for handle in 10u16..16 {
        bytes.extend_from_slice(&handle.to_be_bytes());
    }

    let [record] = { parse_trim_chain(&bytes, bytes.len(), 1, 2) }
        .expect("width-matched primitive packet")
        .try_into()
        .expect("one packet");
    assert_eq!(record.packet.independent_count(), 1);
    assert_eq!(record.packet.strip_lengths(), [3]);
    assert!(record.packet.fan_lengths().is_empty());
    assert_eq!(
        record.frame_vector,
        Some(crate::test_support::test_b5::finite_vector([1.0, 0.0, 0.0]))
    );
}

#[test]
fn standard_edge_row_arity_uses_widened_count_form() {
    let mut bytes = Vec::new();
    for (kind, handles) in [(1, [10u16, 11]), (2, [20, 21])] {
        bytes.extend_from_slice(&[0x01, kind, 1, 0x02, 0xff]);
        bytes.extend_from_slice(&2u32.to_le_bytes());
        for handle in handles {
            bytes.extend_from_slice(&handle.to_be_bytes());
        }
        bytes.extend_from_slice(&EDGE_DELIMITER);
    }
    bytes.extend_from_slice(&[0x01, 0x06, 0]);

    let tables = parse_edge_tables(&bytes, 0).expect("widened row arity");
    assert_eq!(tables.rows, [[10, 11], [20, 21]]);
    assert_eq!(tables.vertex_table, bytes.len() - 3);
}

#[test]
fn two_handle_standard_rows_select_one_byte_handles() {
    let mut bytes = vec![
        0x01, 0x01, 0x02, // two kind-1 rows
        0x02, 0x02, 0x02, 0x00, // edge 2 -> 0
        0x02, 0x02, 0x00, 0x01, // edge 0 -> 1
    ];
    bytes.extend_from_slice(&EDGE_DELIMITER);
    bytes.extend_from_slice(&[0x01, 0x06, 0x00]);

    let tables = parse_edge_tables(&bytes, 0).expect("u8 edge rows");
    assert_eq!(tables.rows, [[2, 0], [0, 1]]);
    assert_eq!(tables.handle_width, 1);
    assert_eq!(tables.vertex_table, bytes.len() - 3);
}

#[test]
fn standard_face_population_ignores_shorter_fbb_marker_runs() {
    let row = [0x30, 0x04, 0x04, 0xff, 0xff, 0xff, 0xd2, 0xd2];
    let mut bytes = row.to_vec();
    bytes.push(0);
    bytes.extend_from_slice(&row);
    bytes.extend_from_slice(&row);
    bytes.extend_from_slice(&row);

    assert_eq!(
        crate::test_support::with_service_context(|ctx| standard_face_count(ctx, &bytes))
            .expect("compute the standard face count"),
        Some(3)
    );
}

#[test]
fn standard_face_population_accepts_flagged_fbb_rows() {
    let row = [0xb0, 0x04, 0x04, 0xff, 0x99, 0x1f, 0x1a, 0xd1];
    assert_eq!(
        crate::test_support::with_service_context(|ctx| standard_face_count(ctx, &row.repeat(6)))
            .expect("compute the standard face count"),
        Some(6)
    );
}

#[test]
fn standard_face_population_rejects_equal_largest_fbb_runs() {
    let row = [0x30, 0x04, 0x04, 0xff, 0xff, 0xff, 0xd2, 0xd2];
    let mut bytes = row.repeat(2);
    bytes.push(0);
    bytes.extend_from_slice(&row.repeat(2));

    assert_eq!(
        crate::test_support::with_service_context(|ctx| standard_face_count(ctx, &bytes))
            .expect("compute the standard face count"),
        None
    );
}

#[test]
fn standard_face_population_withholds_multiple_complete_fbb_groups() {
    let mut bytes = crate::test_support::test_topology::standard_quad_topology_stream();
    bytes.extend(crate::test_support::test_topology::standard_quad_topology_stream());

    let groups = crate::test_support::with_service_context(|ctx| standard_fbb_groups(ctx, &bytes))
        .expect("compute the standard FBB groups");
    assert_eq!(groups.len(), 2);
    assert!(groups.iter().all(|group| {
        let layout = fbb_population_layouts(&bytes)
            .into_iter()
            .find(|layout| layout.face_run == *group)
            .expect("matching population layout");
        let spine = population_spine(&bytes, &layout).expect("complete population spine");
        let spine = Spine::read(spine).expect("complete group spine");
        group.face_count() == 1 && spine.trims.len() == 1 && spine.tables.rows.len() == 4
    }));
    assert_eq!(
        crate::test_support::with_service_context(|ctx| standard_face_count(ctx, &bytes))
            .expect("compute the standard face count"),
        None
    );
    assert!(Spine::read(&bytes).is_none());
}

#[test]
fn fbb_population_layout_keeps_counts_before_endpoint_solving() {
    let mut bytes = crate::test_support::test_topology::fbb_only_quad_topology_stream();
    bytes.push(0);
    bytes.extend(crate::test_support::test_topology::fbb_only_quad_topology_stream());

    let layouts = fbb_population_layouts(&bytes);
    assert_eq!(layouts.len(), 2);
    assert!(layouts.iter().all(|layout| {
        layout.face_run.face_count() == 1 && layout.edge_count == 4 && layout.vertex_count == 4
    }));
}

#[test]
fn fbb_population_spine_retains_the_preceding_trim_chain() {
    let bytes = crate::test_support::test_topology::fbb_only_quad_topology_stream();
    let layouts = fbb_population_layouts(&bytes);
    let [layout] = layouts.as_slice() else {
        panic!("one source-closed FBB population");
    };

    let spine = population_spine(&bytes, layout).expect("isolated FBB spine");
    let isolated_layouts = fbb_population_layouts(spine);
    let [isolated] = isolated_layouts.as_slice() else {
        panic!("isolated spine remains source-closed");
    };
    assert_eq!(isolated.face_run.face_count(), layout.face_run.face_count());
    assert_eq!(isolated.edge_count, layout.edge_count);
    assert_eq!(isolated.vertex_count, layout.vertex_count);
    assert_eq!(isolated.edge_table_form, layout.edge_table_form);
}

#[test]
fn standard_helpers_share_the_source_closed_face_population() {
    let mut bytes = crate::test_support::test_topology::standard_quad_topology_stream();
    bytes.extend_from_slice(&[0x30, 0x04, 0x04, 0xff, 0xaa, 0xbb, 0xcc, 0xdd]);
    bytes.extend_from_slice(&[0x30, 0x04, 0x04, 0xff, 0x11, 0x22, 0x33, 0x44]);

    assert_eq!(
        crate::test_support::with_service_context(|ctx| standard_face_count(ctx, &bytes))
            .expect("compute the standard face count"),
        Some(1)
    );
    assert_eq!(
        crate::test_support::with_service_context(|ctx| standard_edge_count(ctx, &bytes))
            .expect("compute the standard edge count"),
        Some(4)
    );
    let spine = Spine::read(&bytes).expect("selected spine");
    assert_eq!(spine.tables.rows.len(), 4);
    assert_eq!(spine.trims.len(), 1);
}
