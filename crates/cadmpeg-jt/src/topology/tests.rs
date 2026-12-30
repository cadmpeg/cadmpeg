// SPDX-License-Identifier: Apache-2.0
//! Unit tests for JT topological dual-mesh reconstruction.

#[test]
fn jt_topological_dual_mesh_reconstructs_closed_tetrahedron() {
    cadmpeg_core::decode::test_support::with_decode_context_over(
        &[],
        |_| {},
        |ctx| {
            let polygons = super::decode(
                ctx,
                [&[3, 3, 3], &[3], &[], &[], &[], &[], &[], &[]],
                &[3, 3, 3, 3],
                &[10, 12, 11, 13],
                &[0, 0, 0, 0],
                super::SplitLanes {
                    faces: &[],
                    positions: &[],
                },
                super::AttributeMaskLanes {
                    small: [&[], &[1, 1, 1, 1], &[], &[], &[], &[], &[], &[]],
                    context_7_next_30: &[],
                    context_7_upper_4: &[],
                    large_words: &[],
                },
            )
            .expect("decode the dual mesh")
            .expect("valid closed dual mesh");

            assert_eq!(
                polygons
                    .iter()
                    .map(|polygon| polygon
                        .corners
                        .iter()
                        .map(|&(vertex, _)| vertex)
                        .collect::<Vec<_>>())
                    .collect::<Vec<_>>(),
                vec![&[0, 1, 2], &[2, 1, 3], &[2, 3, 0], &[3, 1, 0]]
            );
            assert_eq!(
                polygons
                    .iter()
                    .map(|polygon| polygon.group)
                    .collect::<Vec<_>>(),
                vec![10, 12, 11, 13]
            );
            assert_eq!(
                polygons[0]
                    .corners
                    .iter()
                    .map(|&(_, attribute)| attribute)
                    .collect::<Vec<_>>(),
                vec![Some(0), Some(1), Some(2)]
            );
        },
    );
}

#[test]
fn slot_stepping_handles_usize_max_and_empty_tables_without_overflow() {
    assert_eq!(super::prev_slot(0, 0), None);
    assert_eq!(super::next_slot(0, 0), None);
    assert_eq!(super::prev_slot(3, 3), None);
    assert_eq!(super::next_slot(3, 3), None);
    assert_eq!(super::prev_slot(0, 3), Some(2));
    assert_eq!(super::next_slot(2, 3), Some(0));
    assert_eq!(
        super::prev_slot(usize::MAX - 1, usize::MAX),
        Some(usize::MAX - 2)
    );
    assert_eq!(super::next_slot(usize::MAX - 1, usize::MAX), Some(0));
}
