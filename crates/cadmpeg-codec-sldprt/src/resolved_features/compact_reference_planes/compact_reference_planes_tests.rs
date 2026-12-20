//! Tests for the `compact_reference_planes` module.

use super::{
    compact_reference_plane_source, principal_sketch_frame, CompactReferencePlaneIndex,
    ComponentFrame, PlaneSource,
};
use crate::classification::PrincipalPlane;
use crate::resolved_features::curves::SketchPlaneFrame;
use crate::test_support::plane_records::{
    principal_record_bytes, Second, QUARTER_TURN, TOP_TURNED,
};
use cadmpeg_ir::math::{Point3, Vector3};
use std::collections::HashMap;

/// The plane table of a lane whose principal planes have the feature numbers
/// `first`, `first + 1` and `first + 2`.
fn principal_table(first: u32) -> HashMap<u32, SketchPlaneFrame> {
    HashMap::from([
        (first, SketchPlaneFrame::principal(PrincipalPlane::Front)),
        (first + 1, SketchPlaneFrame::principal(PrincipalPlane::Top)),
        (
            first + 2,
            SketchPlaneFrame::principal(PrincipalPlane::Right),
        ),
    ])
}

#[test]
fn compact_reference_plane_source_requires_the_complete_trailer() {
    let mut payload = b"moCompRefPlane_c".to_vec();
    payload.extend([0; 12]);
    let start = payload.len();
    payload.extend(2u32.to_le_bytes());
    payload.extend(0x6554_f1b8_u32.to_le_bytes());
    payload.extend([0, 0, 3, 0]);
    payload.extend([0; 27]);
    payload.extend(1.0f64.to_le_bytes());
    payload.extend([
        0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0xf9, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00,
        0x65,
    ]);
    payload.extend([0; 4]);
    assert_eq!(
        compact_reference_plane_source(&payload),
        Some(PlaneSource::Feature(2))
    );
    payload[start + 50] = 3;
    payload[start + 54] = 0xff;
    assert_eq!(
        compact_reference_plane_source(&payload),
        Some(PlaneSource::Feature(2))
    );
    payload[start + 50] = 1;
    assert_eq!(compact_reference_plane_source(&payload), None);
    payload[start + 50] = 3;
    payload[start + 59] ^= 1;
    assert_eq!(compact_reference_plane_source(&payload), None);
}

/// A zero u32 at +4 selects the padded declared record: a time stamp at +0,
/// the principal-plane selector at +10, and the plane's feature number, as a
/// cross-check, in the u32 before the record where it follows the class name
/// (`sldprt.md` §2). A record whose u32 at +0 is no time stamp is not padded.
#[test]
fn padded_declared_record_names_its_plane_by_the_selector() {
    let record = |prefix: usize, before: Option<u32>, first: u32, selector: u16| {
        let mut payload = b"moCompRefPlane_c".to_vec();
        payload.resize(payload.len() + prefix, 0);
        if let Some(before) = before {
            payload.extend(before.to_le_bytes());
        }
        payload.extend(first.to_le_bytes());
        payload.extend([0; 6]);
        payload.extend(selector.to_le_bytes());
        payload.extend([0; 27]);
        payload.extend(1.0f64.to_le_bytes());
        payload.extend([
            0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0xf9, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00,
            0x00, 0x68,
        ]);
        payload.extend([0; 4]);
        payload
    };
    let stamp = 0x4f96_6817;
    let padded = |plane, before| Some(PlaneSource::Padded { plane, before });
    for (prefix, before, first, selector, expected) in [
        (8, Some(2), stamp, 3, padded(PrincipalPlane::Front, Some(2))),
        (8, Some(3), stamp, 3, padded(PrincipalPlane::Front, Some(3))),
        (8, Some(0), stamp, 3, padded(PrincipalPlane::Front, None)),
        (
            8,
            Some(0x0002_0000),
            stamp,
            3,
            padded(PrincipalPlane::Front, None),
        ),
        (8, Some(2), stamp, 2, padded(PrincipalPlane::Top, Some(2))),
        (8, Some(2), stamp, 1, padded(PrincipalPlane::Right, Some(2))),
        (8, Some(2), stamp, 0, None),
        (8, Some(2), stamp, 4, None),
        (8, Some(2), 89, 3, None),
        (8, Some(2), u32::MAX, 3, None),
        (0, Some(2), stamp, 3, padded(PrincipalPlane::Front, Some(2))),
        // The word before lies in the class name: no cross-check.
        (0, None, stamp, 3, padded(PrincipalPlane::Front, None)),
    ] {
        assert_eq!(
            compact_reference_plane_source(&record(prefix, before, first, selector)),
            expected,
            "before {before:?}, first {first:#x}, selector {selector}"
        );
    }
}

/// A padded record names the plane of the lane's plane table that is the
/// principal plane of its selector, whatever its feature number; a word
/// before it that is the feature number of another plane of the table
/// contradicts it.
#[test]
fn padded_source_resolves_through_the_principal_plane_table() {
    for first in [2u32, 3] {
        let frames = principal_table(first);
        let source = |plane, before| PlaneSource::Padded { plane, before };
        assert_eq!(
            source(PrincipalPlane::Front, None).feature(&frames),
            Some(first)
        );
        assert_eq!(
            source(PrincipalPlane::Front, Some(first)).feature(&frames),
            Some(first)
        );
        assert_eq!(
            source(PrincipalPlane::Top, Some(900)).feature(&frames),
            Some(first + 1)
        );
        assert_eq!(
            source(PrincipalPlane::Front, Some(first + 1)).feature(&frames),
            None
        );
        assert_eq!(PlaneSource::Feature(77).feature(&frames), Some(77));
    }
}

/// A padded and an unpadded declared record of one profile name one plane
/// where the plane that the padded selector names has the unpadded record's
/// feature number; otherwise they name two planes and give none.
#[test]
fn padded_and_unpadded_records_of_one_plane_agree() {
    let record = |first: u32, identity: u32| {
        let mut bytes = first.to_le_bytes().to_vec();
        bytes.extend(identity.to_le_bytes());
        bytes.extend([0, 0, 3, 0]);
        bytes.extend([0; 27]);
        bytes.extend(1.0f64.to_le_bytes());
        bytes.extend([
            0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0xf9, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00,
            0x00, 0x68,
        ]);
        bytes
    };
    for before in [2u32, 0] {
        let mut payload = b"moCompRefPlane_c".to_vec();
        payload.extend([0; 8]);
        payload.extend(before.to_le_bytes());
        payload.extend(record(0x4f96_6817, 0));
        payload.extend([0; 4]);
        payload.extend(record(2, 0x6554_f1b8));
        payload.extend([0; 4]);
        let index = CompactReferencePlaneIndex::new(&payload);
        let interval = [0, 0, payload.len()];
        assert_eq!(
            index.profile_source(interval, &principal_table(2)),
            Some(PlaneSource::Feature(2)),
            "before {before}"
        );
        assert_eq!(
            index.profile_source(interval, &principal_table(3)),
            None,
            "before {before}"
        );
        assert_eq!(index.profile_source(interval, &HashMap::new()), None);
    }
}

#[test]
fn compact_profile_uses_a_unique_lane_scoped_reference_plane() {
    let mut payload = b"moCompRefPlane_c".to_vec();
    payload.extend([0; 11]);
    payload.extend(2u32.to_le_bytes());
    payload.extend(19u32.to_le_bytes());
    payload.extend([0, 0, 3, 0]);
    payload.extend([0; 27]);
    payload.extend(1.0f64.to_le_bytes());
    payload.extend([
        0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0xf9, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00,
        0x65,
    ]);
    payload.extend([0; 80]);
    let component_start = payload.len();
    let mut component = [0u8; 138];
    component[..4].copy_from_slice(&549u32.to_le_bytes());
    component[14] = 1;
    for (offset, value) in [
        (15, 1.0),
        (23, 0.0),
        (31, 0.0),
        (39, 0.0),
        (47, 1.0),
        (55, 0.0),
        (63, 0.0),
        (71, 0.0),
        (79, 1.0),
        (111, 1.0),
    ] {
        component[offset..offset + 8].copy_from_slice(&f64::to_le_bytes(value));
    }
    component[122..126].copy_from_slice(&4u32.to_le_bytes());
    component[126..130].fill(0xff);
    payload.extend(component);
    let profile_start = payload.len();
    payload.extend([0xaa; 64]);
    let plane_index = CompactReferencePlaneIndex::new(&payload);

    assert_eq!(
        plane_index.profile_source(
            [profile_start, profile_start, payload.len()],
            &HashMap::new()
        ),
        Some(PlaneSource::Feature(2))
    );
    assert_eq!(
        plane_index.profile_source(
            [component_start, component_start, payload.len()],
            &HashMap::new()
        ),
        Some(PlaneSource::Feature(549))
    );
}

/// A single-frame component record: matrix-present byte `1`, the row-major
/// matrix and translation `fields`, and the trailer kind `4` and sentinel.
fn component_record(fields: [f64; 12]) -> Vec<u8> {
    let mut payload = vec![0; 138];
    payload[..4].copy_from_slice(&89u32.to_le_bytes());
    payload[14] = 1;
    for (index, value) in fields.into_iter().chain([1.0]).enumerate() {
        let offset = 15 + index * 8;
        payload[offset..offset + 8].copy_from_slice(&f64::to_le_bytes(value));
    }
    payload[122..126].copy_from_slice(&4u32.to_le_bytes());
    payload[126..130].copy_from_slice(&[0xff; 4]);
    payload
}

/// The columns of the component matrix are the sketch's u-axis, v-axis and
/// normal, and the origin is `-M * t` (`sldprt.md` §2): the Top rotation with
/// `t = (0, 0, -0.031)` m places the sketch on the plane 31 mm above Top.
#[test]
fn compact_component_matrix_places_a_sketch_plane() {
    let payload = component_record([
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, -0.031,
    ]);
    let index = CompactReferencePlaneIndex::new(&payload);
    assert_eq!(
        index.profile_component_frame(0, 0, payload.len()),
        Some((
            Point3::new(0.0, 31.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0)
        ))
    );
}

/// The Right rotation of `sldprt.md` §2 with `t = (0, 0, -0.012)` m places
/// the sketch on the Right frame 12 mm along +X.
#[test]
fn compact_component_right_matrix_places_an_offset_sketch_plane() {
    let payload = component_record([
        -0.0, 0.0, 1.0, -0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, -0.012,
    ]);
    let index = CompactReferencePlaneIndex::new(&payload);
    let (origin, normal, u_axis) = index
        .profile_component_frame(0, 0, payload.len())
        .expect("component frame");
    assert!((origin.x - 12.0).abs() < 1e-9 && origin.y == 0.0 && origin.z == 0.0);
    assert_eq!(normal, Vector3::new(1.0, 0.0, 0.0));
    assert_eq!(u_axis, Vector3::new(0.0, 0.0, -1.0));
}

/// A first frame followed by `00 01 00` and a second frame keeps the first
/// frame as the sketch frame and its feature number as the plane source. The
/// second rotation is the identity or a half turn about one axis; a record
/// with another second rotation places nothing. A half turn about the u-axis
/// or the v-axis marks a normal that points into the face. The trailer-kind
/// word after the second frame is `4` or `3`.
#[test]
fn compact_component_second_frame_keeps_the_first_frame() {
    let first = component_record([
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, -0.005,
    ]);
    let expected = (
        Point3::new(0.0, 5.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
    );
    let trailer = |payload: &mut Vec<u8>, kind: u32| {
        payload.push(0);
        payload.extend(kind.to_le_bytes());
        payload.extend([0xff; 4]);
        payload.extend([0; 8]);
    };
    let quarter_turn = vec![0.0, -1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];
    for (second, placed, inward) in [
        (vec![0.0, 0.0, 0.0], true, false),
        (
            vec![1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
            true,
            false,
        ),
        (
            vec![-1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0],
            true,
            true,
        ),
        (
            vec![1.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0],
            true,
            true,
        ),
        (
            vec![-1.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
            true,
            false,
        ),
        (quarter_turn, false, false),
    ] {
        for (kind, read) in [(4, true), (3, true), (2, false)] {
            let placed = placed && read;
            let mut payload = first[..119].to_vec();
            payload.extend([0, 1, 0, u8::from(second.len() == 12)]);
            for value in second.iter().copied().chain([1.0]) {
                payload.extend(f64::to_le_bytes(value));
            }
            trailer(&mut payload, kind);
            let index = CompactReferencePlaneIndex::new(&payload);
            let end = payload.len();
            assert_eq!(
                index.profile_component_frame(0, 0, end),
                placed.then_some(expected),
                "kind {kind}"
            );
            assert_eq!(
                index.profile_source([0, 0, end], &HashMap::new()),
                placed.then_some(PlaneSource::Feature(89))
            );
            assert_eq!(index.inward_normal([0, 0, end], expected), inward && read);
            assert_eq!(index.holds_unread_frame_record(0, end), !placed);
        }
    }
}

/// A rotated second frame can move the origin within the sketch plane: the
/// record keeps the first frame as the sketch frame and its inward mark. A
/// translation off the sketch plane reads no record, and a second frame
/// without a rotation stores a zero translation.
#[test]
fn a_rotated_second_frame_can_translate_within_the_sketch_plane() {
    let first = component_record([
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, -0.005,
    ]);
    let expected = (
        Point3::new(0.0, 5.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
    );
    let record = |second: &[f64]| {
        let mut payload = first[..119].to_vec();
        payload.extend([0, 1, 0, u8::from(second.len() == 12)]);
        for value in second.iter().copied().chain([1.0]) {
            payload.extend(f64::to_le_bytes(value));
        }
        payload.push(0);
        payload.extend(4u32.to_le_bytes());
        payload.extend([0xff; 4]);
        payload.extend([0; 8]);
        payload
    };
    let half_turn = |translation: [f64; 3]| {
        let mut second = vec![-1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, -1.0];
        second.extend(translation);
        second
    };
    let placed = |payload: &[u8]| {
        let index = CompactReferencePlaneIndex::new(payload);
        let frame = index.profile_component_frame(0, 0, payload.len());
        (frame, index.inward_normal([0, 0, payload.len()], expected))
    };
    assert_eq!(
        placed(&record(&half_turn([-0.11, 0.0, 0.0]))),
        (Some(expected), true)
    );
    assert_eq!(
        placed(&record(&half_turn([0.0, 0.0, 0.002]))),
        (None, false)
    );
    assert_eq!(placed(&record(&[-0.11, 0.0, 0.0])), (None, false));
}

/// The rotated second frame of a principal-plane component record stores a
/// zero translation (`sldprt.md` §2): a record with a translation within the
/// sketch plane places no profile.
#[test]
fn a_principal_rotated_second_frame_with_a_translation_reads_no_record() {
    use crate::layout::compact_principal_plane_component_second_rotation as layout;
    let mut record = principal_record_bytes(2, TOP_TURNED, Second::Rotation(QUARTER_TURN));
    assert!(CompactReferencePlaneIndex::new(&record)
        .principal_profile_plane(0, record.len())
        .is_some());
    record[layout::SECOND_TRANSLATION..layout::SECOND_TRANSLATION + 8]
        .copy_from_slice(&0.01f64.to_le_bytes());
    let index = CompactReferencePlaneIndex::new(&record);
    assert_eq!(index.principal_profile_plane(0, record.len()), None);
}

/// Two profiles on the same frame, one whose record turns it by a half turn
/// and one whose record does not, each read the mark of their own record.
#[test]
fn each_profile_reads_the_inward_mark_of_its_own_frame_record() {
    let first = component_record([
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, -0.005,
    ]);
    let expected = (
        Point3::new(0.0, 5.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
    );
    let record = |second: [f64; 12]| {
        let mut payload = first[..119].to_vec();
        payload.extend([0, 1, 0, 1]);
        for value in second.into_iter().chain([1.0]) {
            payload.extend(f64::to_le_bytes(value));
        }
        payload.push(0);
        payload.extend(4u32.to_le_bytes());
        payload.extend([0xff; 4]);
        payload.extend([0; 8]);
        payload
    };
    let inward = record([-1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0]);
    let outward = record([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]);
    let split = inward.len();
    let payload = [inward, outward].concat();
    let end = payload.len();
    let index = CompactReferencePlaneIndex::new(&payload);
    assert!(index.inward_normal([0, 0, split], expected));
    assert!(!index.inward_normal([0, split, end], expected));
    assert!(!index.inward_normal([0, 0, end], expected));
}

/// A matrix-free component record with translation `t` places the sketch on
/// the Front axes at the origin `-t`.
#[test]
fn compact_offset_front_record_places_a_front_parallel_sketch_plane() {
    let mut payload = 0x7du32.to_le_bytes().to_vec();
    payload.extend(0x54b0_d60bu32.to_le_bytes());
    payload.extend([0; 7]);
    for value in [0.0, 0.0, 0.012, 1.0] {
        payload.extend(f64::to_le_bytes(value));
    }
    payload.extend([
        0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00,
        0x67,
    ]);
    payload.extend([0; 4]);
    let index = CompactReferencePlaneIndex::new(&payload);
    assert_eq!(
        index.profile_source([0, 0, payload.len()], &HashMap::new()),
        Some(PlaneSource::Feature(0x7d))
    );
    assert_eq!(
        index.profile_component_frame(0, 0, payload.len()),
        Some((
            Point3::new(0.0, 0.0, -12.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0)
        ))
    );
}

#[test]
fn indexed_profile_frames_resolve_each_record_interval() {
    let frame = principal_sketch_frame(PrincipalPlane::Top);
    let records = 16;
    let width = super::COMPACT_COMPONENT_PLANE_RECORD_LEN;
    let index = CompactReferencePlaneIndex {
        payload_len: records * width,
        class_end: None,
        declared: Vec::new(),
        frame_heads: Vec::new(),
        principal_components: Vec::new(),
        component_frames: (0..records)
            .map(|i| {
                (
                    i * width,
                    ComponentFrame {
                        source: 7,
                        end: i * width + width,
                        frame,
                        inward: false,
                        kind_three: false,
                    },
                )
            })
            .collect(),
    };
    for i in 0..records {
        let start = i * width;
        let end = start + width;
        assert_eq!(
            index.profile_source([start, start, end], &HashMap::new()),
            Some(PlaneSource::Feature(7))
        );
        assert_eq!(
            index.profile_component_frame(start, start, end),
            Some(frame)
        );
    }
}

#[test]
fn indexed_component_frames_keep_complete_boundaries_and_ambiguity() {
    let first = principal_sketch_frame(PrincipalPlane::Right);
    let second = principal_sketch_frame(PrincipalPlane::Front);
    let width = super::COMPACT_COMPONENT_PLANE_RECORD_LEN;
    let index = CompactReferencePlaneIndex {
        payload_len: width * 3,
        class_end: None,
        declared: Vec::new(),
        frame_heads: Vec::new(),
        principal_components: Vec::new(),
        component_frames: [(0, 7, first), (width, 7, first), (width * 2, 9, second)]
            .into_iter()
            .map(|(start, source, frame)| {
                (
                    start,
                    ComponentFrame {
                        source,
                        end: start + width,
                        frame,
                        inward: false,
                        kind_three: false,
                    },
                )
            })
            .collect(),
    };
    assert_eq!(index.profile_component_frame(0, 0, width - 1), None);
    assert_eq!(index.profile_component_frame(0, 1, width), Some(first));
    assert_eq!(index.profile_component_frame(0, 0, width * 2), Some(first));
    assert_eq!(index.profile_component_frame(0, 0, width * 3), None);
    assert_eq!(
        index.profile_component_frame(0, width * 2, width * 3),
        Some(second)
    );
    assert_eq!(index.profile_component_frame(0, 0, width * 3 + 1), None);
}

#[test]
fn front_frame_uses_model_xy_with_positive_z_normal() {
    let (origin, normal, u_axis) = principal_sketch_frame(PrincipalPlane::Front);
    assert_eq!(origin, Point3::new(0.0, 0.0, 0.0));
    assert_eq!(normal, Vector3::new(0.0, 0.0, 1.0));
    assert_eq!(u_axis, Vector3::new(1.0, 0.0, 0.0));
    assert_eq!(normal.cross(u_axis), Vector3::new(0.0, 1.0, 0.0));
}

#[test]
fn principal_top_uses_positive_y_normal() {
    assert_eq!(
        principal_sketch_frame(PrincipalPlane::Top),
        (
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0)
        )
    );
    assert_eq!(
        principal_sketch_frame(PrincipalPlane::Right),
        (
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, -1.0)
        )
    );
}

#[test]
fn top_component_frame_requires_a_complete_local_unmixed_record() {
    use crate::layout::compact_principal_plane_component as layout;
    let mut record = [0u8; super::COMPACT_COMPONENT_PLANE_RECORD_LEN];
    record[layout::SOURCE..layout::SOURCE + 4].copy_from_slice(&3u32.to_le_bytes());
    record[layout::SELECTOR..layout::SELECTOR + 4].copy_from_slice(&2u32.to_le_bytes());
    record[layout::MATRIX_PRESENT] = 1;
    for (index, value) in [
        1.0f64, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ]
    .into_iter()
    .enumerate()
    {
        let offset = layout::BASIS + index * 8;
        record[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    record[layout::TRAILER_KIND..layout::TRAILER_KIND + 4].copy_from_slice(&4u32.to_le_bytes());
    record[layout::TRAILER_SENTINEL..layout::TRAILER_SENTINEL + 4].fill(0xff);
    let index = CompactReferencePlaneIndex::new(&record);
    assert_eq!(
        index
            .principal_profile_plane(0, record.len())
            .map(|placement| placement.plane),
        Some(PrincipalPlane::Top)
    );
    assert_eq!(
        index
            .principal_profile_plane(1, record.len())
            .map(|placement| placement.plane),
        None
    );
    assert_eq!(
        index
            .principal_profile_plane(0, record.len() - 1)
            .map(|placement| placement.plane),
        None
    );
    // The trailer count word is 2, 3 or 4.
    for (count, expected) in [
        (1u32, None),
        (2, Some(PrincipalPlane::Top)),
        (3, Some(PrincipalPlane::Top)),
        (5, None),
    ] {
        let mut counted = record;
        counted[layout::TRAILER_KIND..layout::TRAILER_KIND + 4]
            .copy_from_slice(&count.to_le_bytes());
        assert_eq!(
            CompactReferencePlaneIndex::new(&counted)
                .principal_profile_plane(0, counted.len())
                .map(|placement| placement.plane),
            expected,
            "trailer count {count}"
        );
    }
    let top = record;
    let mut right = record;
    right[layout::SOURCE..layout::SOURCE + 4].copy_from_slice(&4u32.to_le_bytes());
    right[layout::SELECTOR..layout::SELECTOR + 4].copy_from_slice(&1u32.to_le_bytes());
    for (index, value) in [0.0f64, 0.0, 1.0, 0.0, 1.0, 0.0, -1.0, 0.0, 0.0]
        .into_iter()
        .enumerate()
    {
        let offset = layout::BASIS + index * 8;
        right[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    assert_eq!(
        CompactReferencePlaneIndex::new(&right)
            .principal_profile_plane(0, right.len())
            .map(|placement| placement.plane),
        Some(PrincipalPlane::Right)
    );
    // The selector names the plane; the source is the plane's feature number,
    // which is one higher in parts that number the planes from 3.
    let mut shifted_top = top;
    shifted_top[layout::SOURCE..layout::SOURCE + 4].copy_from_slice(&4u32.to_le_bytes());
    let mut shifted_right = right;
    shifted_right[layout::SOURCE..layout::SOURCE + 4].copy_from_slice(&5u32.to_le_bytes());
    assert_eq!(
        CompactReferencePlaneIndex::new(&shifted_top)
            .principal_profile_plane(0, top.len())
            .map(|placement| placement.plane),
        Some(PrincipalPlane::Top)
    );
    assert_eq!(
        CompactReferencePlaneIndex::new(&shifted_right)
            .principal_profile_plane(0, right.len())
            .map(|placement| placement.plane),
        Some(PrincipalPlane::Right)
    );
    let mut both_right = right.to_vec();
    both_right.extend_from_slice(&right);
    assert_eq!(
        CompactReferencePlaneIndex::new(&both_right)
            .principal_profile_plane(0, both_right.len())
            .map(|placement| placement.plane),
        Some(PrincipalPlane::Right)
    );
    let mut mixed = top.to_vec();
    mixed.extend_from_slice(&right);
    assert_eq!(
        CompactReferencePlaneIndex::new(&mixed)
            .principal_profile_plane(0, mixed.len())
            .map(|placement| placement.plane),
        None
    );
    let mut custom = top;
    custom[layout::SELECTOR..layout::SELECTOR + 4].fill(0);
    for (index, value) in [1.0f64, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 1.0, 0.0]
        .into_iter()
        .enumerate()
    {
        let offset = layout::BASIS + index * 8;
        custom[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    let mut mixed = top.to_vec();
    mixed.extend_from_slice(&custom);
    assert_eq!(
        CompactReferencePlaneIndex::new(&mixed)
            .principal_profile_plane(0, mixed.len())
            .map(|placement| placement.plane),
        None
    );
    // A Right selector with the Top matrix is no principal record.
    record[layout::SELECTOR] = 1;
    assert_eq!(
        CompactReferencePlaneIndex::new(&record)
            .principal_profile_plane(0, record.len())
            .map(|placement| placement.plane),
        None
    );
}

/// The padded form writes the plane's feature number one word before the
/// record, a time stamp at +0 and a zero word at +4 (`sldprt.md` §2). Its
/// selector names the plane as in the first form.
#[test]
fn padded_principal_component_record_names_its_plane_by_the_selector() {
    use crate::layout::compact_principal_plane_component_padded as layout;
    let mut record = [0u8; 142];
    record[layout::FEATURE_NUMBER..layout::FEATURE_NUMBER + 4].copy_from_slice(&4u32.to_le_bytes());
    record[layout::TIME_STAMP..layout::TIME_STAMP + 4]
        .copy_from_slice(&0x4d5e_6f70u32.to_le_bytes());
    record[layout::PADDING..layout::PADDING + 4]
        .copy_from_slice(&layout::PADDING_VALUE.to_le_bytes());
    record[layout::SELECTOR..layout::SELECTOR + 4].copy_from_slice(&1u32.to_le_bytes());
    record[layout::MATRIX_PRESENT] = 1;
    for (index, value) in [
        0.0f64, 0.0, 1.0, 0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ]
    .into_iter()
    .enumerate()
    {
        let offset = layout::BASIS + index * 8;
        record[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    record[layout::TRAILER_KIND..layout::TRAILER_KIND + 4].copy_from_slice(&4u32.to_le_bytes());
    record[layout::TRAILER_SENTINEL..layout::TRAILER_SENTINEL + 4].fill(0xff);
    let index = CompactReferencePlaneIndex::new(&record);
    // The 138-byte record starts at the time stamp, so an object that starts
    // there holds it whole.
    for start in [0, layout::TIME_STAMP] {
        assert_eq!(
            index
                .principal_profile_plane(start, record.len())
                .map(|placement| placement.plane),
            Some(PrincipalPlane::Right)
        );
    }
    assert_eq!(
        index
            .principal_profile_plane(layout::TIME_STAMP + 1, record.len())
            .map(|placement| placement.plane),
        None
    );
}

/// A lane that writes the `moCompRefPlane_c` class name writes it once, so a
/// later profile's own declared record follows the name without holding it; it
/// is still that profile's own record. The decoder reads no declared record in
/// a lane without the class name (DI-73).
#[test]
fn own_declared_record_after_the_lane_class_name_is_the_profile_source() {
    use super::SourceRoute;
    let declared = |source: u32| {
        let mut record = Vec::new();
        record.extend(source.to_le_bytes());
        record.extend(19u32.to_le_bytes());
        record.extend([0, 0, 3, 0]);
        record.extend([0; 27]);
        record.extend(1.0f64.to_le_bytes());
        record.extend([
            0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0xf9, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00,
            0x00, 0x65,
        ]);
        record.extend([0; 4]);
        record
    };
    let mut payload = b"moCompRefPlane_c".to_vec();
    payload.extend([0; 11]);
    payload.extend(declared(2));
    payload.extend([0xaa; 32]);
    let second = payload.len();
    payload.extend([0xbb; 16]);
    payload.extend(declared(2));
    payload.extend([0xaa; 32]);
    let index = CompactReferencePlaneIndex::new(&payload);
    assert_eq!(
        index.profile_source_route([0, second, payload.len()], &HashMap::new()),
        Some((PlaneSource::Feature(2), SourceRoute::Profile))
    );
    assert!(index.holds_plane_record(second, payload.len()));
    assert!(!index.holds_plane_record(second + 16 + 67, payload.len()));

    let unnamed = payload[b"moCompRefPlane_c".len()..].to_vec();
    let index = CompactReferencePlaneIndex::new(&unnamed);
    assert_eq!(
        index.profile_source_route([0, 0, unnamed.len()], &HashMap::new()),
        None
    );
    assert!(!index.holds_plane_record(0, unnamed.len()));
}

/// A principal-plane component record whose matrix turns the principal axes
/// about the plane's normal gives the turned axes as the sketch axes on the
/// plane the selector names, without a second frame and with a second frame
/// that is the identity, a half turn or a turn about the normal; a half turn
/// about the u-axis or the v-axis marks the normal inward (`sldprt.md` §2). A
/// matrix with another normal, or a second rotation that tilts the normal by
/// another angle, gives none.
#[test]
fn turned_principal_record_gives_its_axes_on_the_named_plane() {
    // Right turned a quarter turn: u = (0,-1,0), v = (0,0,-1), n = (1,0,0).
    let right_turned = [-0.0, -0.0, 1.0, -1.0, 0.0, 0.0, 0.0, -1.0, 0.0];
    let half_turn_about_u = [1.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, -1.0];
    let half_turn_about_n = [-1.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 1.0];
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let tilt = [1.0, 0.0, 0.0, 0.0, s, -s, 0.0, s, s];
    let origin = Point3::new(0.0, 0.0, 0.0);
    let top = (
        PrincipalPlane::Top,
        (
            origin,
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 0.0, -1.0),
        ),
    );
    let right = (
        PrincipalPlane::Right,
        (
            origin,
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, -1.0, 0.0),
        ),
    );
    for (selector, matrix, second, expected) in [
        (2, TOP_TURNED, Second::None, Some((top, false))),
        (2, TOP_TURNED, Second::Translation, Some((top, false))),
        (
            2,
            TOP_TURNED,
            Second::Rotation(QUARTER_TURN),
            Some((top, false)),
        ),
        (
            2,
            TOP_TURNED,
            Second::Rotation(half_turn_about_n),
            Some((top, false)),
        ),
        (
            2,
            TOP_TURNED,
            Second::Rotation(half_turn_about_u),
            Some((top, true)),
        ),
        (
            1,
            right_turned,
            Second::Rotation(QUARTER_TURN),
            Some((right, false)),
        ),
        (2, TOP_TURNED, Second::Rotation(tilt), None),
        (1, TOP_TURNED, Second::None, None),
        (2, right_turned, Second::Rotation(QUARTER_TURN), None),
    ] {
        let record = principal_record_bytes(selector, matrix, second);
        let index = CompactReferencePlaneIndex::new(&record);
        let placement = index.principal_profile_plane(0, record.len());
        assert_eq!(
            placement.map(|placement| ((placement.plane, placement.frame), placement.inward)),
            expected,
            "selector {selector}, second {second:?}"
        );
        if let Some(((_, frame), inward)) = expected {
            assert_eq!(index.inward_normal([0, 0, record.len()], frame), inward);
        }
    }
    // The principal matrix gives the principal frame.
    let right_principal = [-0.0, 0.0, 1.0, -0.0, 1.0, 0.0, -1.0, 0.0, 0.0];
    let record = principal_record_bytes(1, right_principal, Second::None);
    assert_eq!(
        CompactReferencePlaneIndex::new(&record)
            .principal_profile_plane(0, record.len())
            .map(|placement| (placement.plane, placement.frame)),
        Some((
            PrincipalPlane::Right,
            principal_sketch_frame(PrincipalPlane::Right)
        ))
    );
    // A record that ends past the interval gives none, and no plane record.
    let record = principal_record_bytes(2, TOP_TURNED, Second::Rotation(QUARTER_TURN));
    let index = CompactReferencePlaneIndex::new(&record);
    assert_eq!(index.principal_profile_plane(0, record.len() - 9), None);
    assert!(!index.holds_plane_record(0, record.len() - 9));
    assert_eq!(
        index.preserved_principal_fallback(0, record.len() - 9),
        None
    );
}

/// Records of one plane that turn its axes in different ways give the
/// plane's principal frame, marked as assumed; records of two planes give
/// none.
#[test]
fn principal_records_with_different_axes_give_the_principal_frame() {
    let principal_top = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -1.0, 0.0];
    let right_principal = [-0.0, 0.0, 1.0, -0.0, 1.0, 0.0, -1.0, 0.0, 0.0];
    let mixed = [
        principal_record_bytes(2, principal_top, Second::None),
        principal_record_bytes(2, TOP_TURNED, Second::None),
    ]
    .concat();
    let placement = CompactReferencePlaneIndex::new(&mixed)
        .principal_profile_plane(0, mixed.len())
        .expect("one plane");
    assert_eq!(placement.plane, PrincipalPlane::Top);
    assert_eq!(placement.frame, principal_sketch_frame(PrincipalPlane::Top));
    assert!(placement.axes_assumed);
    let two_planes = [
        principal_record_bytes(2, principal_top, Second::None),
        principal_record_bytes(1, right_principal, Second::None),
    ]
    .concat();
    assert_eq!(
        CompactReferencePlaneIndex::new(&two_planes).principal_profile_plane(0, two_planes.len()),
        None
    );
}

/// A single-frame component frame record places its profile with the
/// trailer-kind word `4` or `3`; other kind words give no record. A record
/// with the word `3` places only the profile whose object holds it.
#[test]
fn component_frame_record_reads_trailer_kinds_four_and_three() {
    let record = component_record([
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, -0.026,
    ]);
    let expected = (
        Point3::new(0.0, 26.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
    );
    for (kind, placed) in [(4u32, true), (3, true), (2, false), (5, false)] {
        let mut payload = record.clone();
        payload[122..126].copy_from_slice(&kind.to_le_bytes());
        let index = CompactReferencePlaneIndex::new(&payload);
        let end = payload.len();
        assert_eq!(
            index.profile_component_frame(0, 0, end),
            placed.then_some(expected),
            "trailer kind {kind}"
        );
        assert_eq!(
            index.profile_source([0, 0, end], &HashMap::new()),
            placed.then_some(PlaneSource::Feature(89)),
            "trailer kind {kind}"
        );
        assert_eq!(index.placed_by_kind_three(0, end), kind == 3);
        // A record of the preceding object places a profile that follows it
        // only with the trailer-kind word `4`.
        let mut lane = payload.clone();
        let profile = lane.len();
        lane.extend([0xaa; 32]);
        let index = CompactReferencePlaneIndex::new(&lane);
        let end = lane.len();
        assert_eq!(
            index.profile_component_frame(0, profile, end),
            (kind == 4).then_some(expected),
            "trailer kind {kind}"
        );
        assert_eq!(
            index.profile_source([0, profile, end], &HashMap::new()),
            (kind == 4).then_some(PlaneSource::Feature(89)),
            "trailer kind {kind}"
        );
        assert_eq!(index.has_component_frame([0, profile, end]), kind == 4);
        assert!(!index.placed_by_kind_three(profile, end));
    }
}
