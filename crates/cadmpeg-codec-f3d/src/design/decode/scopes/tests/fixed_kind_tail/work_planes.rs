// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::u64_from_index;

use crate::design::decode::scopes::work_geometry::exact_work_plane_frame;
use crate::layout::work_plane_legacy_321_opaque_matrix_frame as work_plane_321_opaque;
use crate::layout::work_plane_legacy_class_256_matrix_frame as work_plane_class_256;
use crate::layout::work_plane_legacy_class_337_325_matrix_frame as work_plane_class_337_325;
use crate::test_support::work_plane::{paired_record, scope_named, write_matrix};

#[test]
fn legacy_work_plane_class_380_frame_decodes_its_matrix() {
    let mut bytes = paired_record(325, b"380", b"262", 71);
    let transform = crate::records::sketch_placement::SketchPlacementMatrix::IDENTITY.rows();
    write_matrix(&mut bytes, 49, transform);

    let scope = scope_named("f3d:test:scope#1", 1, vec![71]);
    let (decoded, _) = exact_work_plane_frame(
        &bytes,
        &crate::design::test_support::indexed_record_offsets_for_test(&bytes),
        &scope,
    )
    .expect("class-380 WorkPlane frame");
    assert_eq!(decoded.transform, transform.try_into().unwrap());
    assert_eq!(decoded.transform_offset, 49);
    assert_eq!(decoded.reference, None);
}

#[test]
fn legacy_work_plane_class_256_frame_decodes_its_opaque_prefix_lane() {
    let transform: [[f64; 4]; 4] = [
        [0.0, -1.0, 0.0, 2.0],
        [1.0, 0.0, 0.0, 3.0],
        [0.0, 0.0, 1.0, 4.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    for opaque_u16 in [[0, 0], [0x9b, 0xdc]] {
        let mut bytes = paired_record(work_plane_class_256::LEN, b"256", b"262", 71);
        bytes
            [work_plane_class_256::OPAQUE_U16..work_plane_class_256::OPAQUE_U16 + opaque_u16.len()]
            .copy_from_slice(&opaque_u16);
        write_matrix(&mut bytes, work_plane_class_256::MATRIX, transform);

        let scope = scope_named("f3d:test:scope#1", 1, vec![71]);
        let (decoded, inferred_axes) = exact_work_plane_frame(
            &bytes,
            &crate::design::test_support::indexed_record_offsets_for_test(&bytes),
            &scope,
        )
        .expect("class-256 WorkPlane frame");
        assert_eq!(inferred_axes, opaque_u16);
        assert_eq!(decoded.transform, transform.try_into().unwrap());
        assert_eq!(
            decoded.transform_offset,
            u64_from_index(work_plane_class_256::MATRIX)
        );
        assert_eq!(decoded.reference, None);
    }

    let mut invalid = paired_record(work_plane_class_256::LEN, b"256", b"262", 71);
    invalid[work_plane_class_256::ZERO_PAIR] = 1;
    let scope = scope_named("f3d:test:scope#2", 2, vec![71]);
    assert_eq!(
        exact_work_plane_frame(
            &invalid,
            &crate::design::test_support::indexed_record_offsets_for_test(&invalid),
            &scope
        ),
        None
    );
}

#[test]
fn legacy_work_plane_opaque_prefix_frames_use_class_pair_admission() {
    type WorkPlaneOpaqueCase = (&'static [u8; 3], &'static [u8; 3], usize, [u8; 2], u32);

    let transform: [[f64; 4]; 4] = [
        [0.0, -1.0, 0.0, 2.0],
        [1.0, 0.0, 0.0, 3.0],
        [0.0, 0.0, 1.0, 4.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let cases: [WorkPlaneOpaqueCase; 3] = [
        (b"341", b"261", work_plane_321_opaque::LEN, [0xea, 0x20], 81),
        (b"346", b"262", work_plane_321_opaque::LEN, [0xae, 0x70], 82),
        (
            b"337",
            b"266",
            work_plane_class_337_325::LEN,
            [0x6d, 0x00],
            83,
        ),
    ];

    for (class_tag, paired_class_tag, frame_length, opaque_u16, record_index) in cases {
        let matrix = if frame_length == work_plane_321_opaque::LEN {
            work_plane_321_opaque::MATRIX
        } else {
            work_plane_class_337_325::MATRIX
        };
        let opaque = if frame_length == work_plane_321_opaque::LEN {
            work_plane_321_opaque::OPAQUE_U16
        } else {
            work_plane_class_337_325::OPAQUE_U16
        };
        let zero_pair = if frame_length == work_plane_321_opaque::LEN {
            work_plane_321_opaque::ZERO_PAIR
        } else {
            work_plane_class_337_325::ZERO_PAIR
        };
        let mut bytes = paired_record(frame_length, class_tag, paired_class_tag, record_index);
        bytes[opaque..opaque + opaque_u16.len()].copy_from_slice(&opaque_u16);
        assert_eq!(&bytes[zero_pair..zero_pair + 2], &[0, 0]);
        write_matrix(&mut bytes, matrix, transform);

        let scope = scope_named("f3d:test:scope#opaque", 1, vec![record_index]);
        let (decoded, inferred_axes) = exact_work_plane_frame(
            &bytes,
            &crate::design::test_support::indexed_record_offsets_for_test(&bytes),
            &scope,
        )
        .expect("opaque-prefix WorkPlane frame");
        assert_eq!(inferred_axes, opaque_u16);
        assert_eq!(decoded.transform, transform.try_into().unwrap());
        assert_eq!(decoded.transform_offset, u64_from_index(matrix));
        assert_eq!(decoded.reference, None);
    }

    let mut invalid = paired_record(work_plane_321_opaque::LEN, b"341", b"262", 84);
    invalid[work_plane_321_opaque::OPAQUE_U16..work_plane_321_opaque::OPAQUE_U16 + 2]
        .copy_from_slice(&[0xea, 0x20]);
    invalid[work_plane_321_opaque::ZERO_PAIR] = 1;
    let scope = scope_named("f3d:test:scope#invalid", 2, vec![84]);
    assert_eq!(
        exact_work_plane_frame(
            &invalid,
            &crate::design::test_support::indexed_record_offsets_for_test(&invalid),
            &scope
        ),
        None
    );
}
