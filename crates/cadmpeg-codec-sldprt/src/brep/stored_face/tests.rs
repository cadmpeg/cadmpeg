// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::test_support::service_decode_context;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::math::{Point3, Vector3};

use super::stored_faces;
use crate::test_support::parasolid::{triangle_sheet, Triangle};
use crate::test_support::stored_face::{
    compressed, curved_sheet, flat_sheet, stored, stored_with_lengths,
};

/// The plane of each stored face in `record`.
fn planes(record: &[u8]) -> Vec<Option<PlaneSurface>> {
    let ctx = service_decode_context();
    stored_faces(record)
        .map(|face| face.plane(&ctx).expect("read"))
        .collect()
}

fn plane(origin: [f64; 3]) -> PlaneSurface {
    PlaneSurface::try_new(
        Point3::from(origin),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .expect("a plane")
}

#[test]
fn a_flat_stored_face_gives_its_plane_in_millimetres() {
    let record = [
        vec![7; 9],
        stored(&flat_sheet([0.25, 0.5, -0.125])),
        vec![3; 5],
    ]
    .concat();
    assert_eq!(planes(&record), [Some(plane([250.0, 500.0, -125.0]))]);
}

#[test]
fn a_curved_stored_face_gives_no_plane() {
    assert_eq!(planes(&stored(&curved_sheet())), [None]);
}

#[test]
fn two_sheets_in_one_stored_face_give_no_plane() {
    let sheet = triangle_sheet(&[
        Triangle::at(10, [0.0; 3]),
        Triangle::at(310, [0.0, 0.0, 0.5]),
    ]);
    assert_eq!(planes(&stored(&sheet)), [None]);
}

#[test]
fn a_solid_body_gives_no_plane() {
    let solid = triangle_sheet(&[Triangle::at(10, [0.0; 3]).of_body_type(1)]);
    assert_eq!(planes(&stored(&solid)), [None]);
}

#[test]
fn a_stored_face_whose_lengths_disagree_is_none() {
    let stream = compressed(&flat_sheet([0.0; 3]));
    let length = u32::try_from(stream.len()).unwrap();
    let found = |outer, inner| planes(&stored_with_lengths(&stream, outer, inner)).len();
    assert_eq!(found(length + 5, length), 1);
    assert_eq!(found(length + 4, length), 0);
    assert_eq!(found(length, length), 0);
    assert_eq!(found(4, length), 0);
    // The stream is longer than the record, or shorter than its member.
    assert_eq!(found(length + 6, length + 1), 0);
    assert_eq!(found(length + 4, length - 1), 0);
    assert_eq!(found(5, 0), 0);
}

#[test]
fn a_member_that_does_not_inflate_to_its_length_gives_no_plane() {
    let mut stream = compressed(&flat_sheet([0.0; 3]));
    stream[16] ^= 1;
    let length = u32::try_from(stream.len()).unwrap();
    assert_eq!(
        planes(&stored_with_lengths(&stream, length + 5, length)),
        [None]
    );
}

#[test]
fn a_stored_face_with_another_head_is_none() {
    let whole = stored(&flat_sheet([0.0; 3]));
    for at in [0, 11, 36, 40, 45] {
        let mut record = whole.clone();
        record[at] ^= 1;
        assert!(planes(&record).is_empty(), "byte {at}");
    }
    assert!(planes(&whole[1..]).is_empty());
}
