// SPDX-License-Identifier: Apache-2.0
use super::decode;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::primitives::{DesignTorusPosition, DesignTorusPrimitive};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::identity::ReferenceRun;
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;

const FRAME_LENGTH: usize = 400;
const ROWS: [[f64; 4]; 4] = [
    [0.0, -1.0, 0.0, 2.0],
    [1.0, 0.0, 0.0, 1.5],
    [0.0, 0.0, 1.0, 0.5],
    [0.0, 0.0, 0.0, 1.0],
];

fn fixture(operation_at: usize, marker: u8, position: u32) -> (Vec<u8>, DesignParameterScope) {
    fixture_with(operation_at, marker, position, None)
}

/// A torus whose prefix references carry the type GUIDs `types`, where given.
fn fixture_with(
    operation_at: usize,
    marker: u8,
    position: u32,
    types: Option<[&str; 4]>,
) -> (Vec<u8>, DesignParameterScope) {
    let mut frame = vec![0; operation_at];
    frame.extend_from_slice(&2u32.to_le_bytes());
    frame.push(1);
    for (ordinal, target) in [50u32, 40, 45, 60].into_iter().enumerate() {
        match types {
            Some(types) => crate::test_support::typed_local_reference(
                &mut frame,
                u64::from(target),
                types[ordinal],
            ),
            None => crate::test_support::push_marked_reference(&mut frame, target),
        }
    }
    frame.push(marker);
    if marker != 1 {
        for value in ROWS.into_iter().flatten() {
            frame.extend_from_slice(&value.to_le_bytes());
        }
    }
    frame.extend_from_slice(&position.to_le_bytes());
    frame.resize(FRAME_LENGTH, 0);
    for (record, value) in [(50u32, 2.0_f64), (45, 0.4)] {
        let mut scalar = Vec::new();
        crate::test_support::indexed_header(&mut scalar, *b"123", record);
        scalar.resize(104, 0);
        scalar[40..48].copy_from_slice(&value.to_le_bytes());
        crate::test_support::indexed_header(&mut scalar, *b"124", record);
        frame.extend_from_slice(&scalar);
    }
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:scope#7",
        DesignFeatureKind::TorusPrimitive,
        7,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.frame_length = 400;
            draft.paired_byte_offset = 400;
            draft.reference_members = ReferenceRun::unlocated(vec![30, 40, 45, 50, 60]);
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    (frame, scope)
}

fn read(bytes: &[u8], scope: &DesignParameterScope) -> Option<DesignTorusPrimitive> {
    let records = crate::design::test_support::indexed_record_offsets_for_test(bytes);
    decode(bytes, &records, scope)
}

#[test]
fn each_prefix_of_a_torus_reads_its_operation_and_references() {
    for operation_at in [21, 25] {
        let (bytes, scope) = fixture(operation_at, 0, 0);
        let torus = read(&bytes, &scope).unwrap();
        assert_eq!(torus.operation, DesignExtrudeOperation::Cut);
        assert_eq!(
            torus.operation_offset,
            cadmpeg_core::decode::u64_from_index(operation_at)
        );
        assert_eq!(torus.placement_record_index, 40);
        assert_eq!(torus.major_diameter_record_index, 50);
        assert_eq!(torus.major_diameter.get(), 2.0);
        assert_eq!(torus.minor_diameter_record_index, 45);
        assert_eq!(torus.minor_diameter.get(), 0.4);
        assert_eq!(torus.transform, ROWS.try_into().unwrap());
        assert_eq!(
            torus.transform_offset,
            Some(cadmpeg_core::decode::u64_from_index(operation_at + 50))
        );
        assert_eq!(torus.position, DesignTorusPosition::OnCenter);
        assert!(!torus.local_frame_assumed);
    }
}

#[test]
fn a_torus_reads_prefix_references_that_carry_their_types() {
    const OWNER: &str = "D91D429C-1BB5-4640-B49F-69AF14F463E9";
    const PLACEMENT: &str = "7B6C3C2D-4096-4E6D-B225-699E8C2D9355";
    const RESULT: &str = "36D375CD-1C90-477B-963B-02D1CF4D0BD3";
    for (marker, transform) in [
        (1, SketchPlacementMatrix::IDENTITY),
        (0, ROWS.try_into().unwrap()),
    ] {
        let types = [OWNER, PLACEMENT, OWNER, RESULT];
        let (bytes, scope) = fixture_with(25, marker, 1, Some(types));
        let torus = read(&bytes, &scope).unwrap();
        assert_eq!(torus.operation, DesignExtrudeOperation::Cut);
        assert_eq!(torus.placement_record_index, 40);
        assert_eq!(torus.major_diameter.get(), 2.0);
        assert_eq!(torus.minor_diameter.get(), 0.4);
        assert_eq!(torus.transform, transform);
        assert_eq!(torus.position, DesignTorusPosition::Outside);
    }
    let lower = [OWNER, PLACEMENT, OWNER, RESULT].map(str::to_ascii_lowercase);
    let types = std::array::from_fn(|ordinal| lower[ordinal].as_str());
    let (bytes, scope) = fixture_with(25, 0, 1, Some(types));
    assert!(read(&bytes, &scope).is_some());
    let (bytes, scope) = fixture_with(25, 0, 1, Some([PLACEMENT, OWNER, OWNER, RESULT]));
    assert_eq!(read(&bytes, &scope), None);
}

#[test]
fn an_identity_marker_omits_the_matrix_before_the_position() {
    for operation_at in [21, 25] {
        for (code, position) in [
            (0, DesignTorusPosition::OnCenter),
            (1, DesignTorusPosition::Outside),
            (2, DesignTorusPosition::Inside),
            (3, DesignTorusPosition::Unknown(3)),
        ] {
            for marker in [0, 1] {
                let (bytes, scope) = fixture(operation_at, marker, code);
                let torus = read(&bytes, &scope).unwrap();
                assert_eq!(torus.position, position);
                if marker == 1 {
                    assert_eq!(torus.transform, SketchPlacementMatrix::IDENTITY);
                    assert_eq!(torus.transform_offset, None);
                }
            }
        }
    }
}

#[test]
fn a_rigid_matrix_after_an_unknown_marker_is_an_assumed_frame() {
    let (bytes, scope) = fixture(25, 9, 0);
    let torus = read(&bytes, &scope).unwrap();
    assert!(torus.local_frame_assumed);
    assert_eq!(torus.transform, ROWS.try_into().unwrap());
}

#[test]
fn a_torus_refuses_a_corrupt_prefix_and_a_reference_outside_its_table() {
    for operation_at in [21, 25] {
        let (bytes, scope) = fixture(operation_at, 0, 0);
        // The operation, the marker, a reference marker, a target, and the
        // homogeneous row of the matrix.
        for at in [0, 4, 5, 17, 50 + 15 * 8 + 7] {
            let mut corrupt = bytes.clone();
            corrupt[operation_at + at] = 9;
            assert_eq!(read(&corrupt, &scope), None, "{operation_at} {at}");
        }
    }
}
