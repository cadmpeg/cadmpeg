//! Tests for the `reference_geometry` module's plane-frame pairs.

use super::super::super::datums::{Datums, Plane, PlaneDataForm};
use super::super::super::NAME_MARKER;
use super::super::{reference_planes, tagged_plane_data_frame};
use crate::layout::constructed_reference_plane_matrix_frame as matrix_plane;
use crate::records::{Feature, FeatureInputLane, FeatureInputName, FeatureSource, ObjectId};
use crate::test_support::history::bare_lane;
use crate::test_support::history::history;
use crate::test_support::records::history_feature;
use cadmpeg_ir::math::{Point3, Vector3};

/// A matrix frame at origin `(x, 0, 0)` m whose rows are `rows`.
fn matrix_rows(x: f64, normal: [f64; 3], rows: [[f64; 3]; 3]) -> [u8; matrix_plane::LEN] {
    let mut frame = [0; matrix_plane::LEN];
    let values = [x, 0.0, 0.0]
        .into_iter()
        .chain(normal)
        .enumerate()
        .map(|(index, value)| (8 * index, value))
        .chain(
            rows.into_iter()
                .flatten()
                .enumerate()
                .map(|(index, value)| (49 + 8 * index, value)),
        );
    for (offset, value) in values {
        frame[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    frame[48] = 1;
    frame
}

/// A matrix frame whose rows read in no other frame form.
fn matrix_only(x: f64) -> [u8; matrix_plane::LEN] {
    matrix_rows(
        x,
        [1.0, 0.0, 0.0],
        [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
    )
}

/// A plane object named `Plane3` whose plane-data object is written as
/// `token` behind six zero bytes and stores `frame`, and the offset of the
/// frame.
fn tagged_plane_object(token: u16, frame: &[u8]) -> (Vec<u8>, usize) {
    let mut payload = plane_name();
    payload.extend([0x05, 0x01, 0x02]);
    payload.extend([0; 6]);
    payload.extend(token.to_le_bytes());
    let at = payload.len();
    payload.extend_from_slice(frame);
    (payload, at)
}

fn plane_name() -> Vec<u8> {
    let mut payload = NAME_MARKER.to_vec();
    payload.push(6);
    payload.extend("Plane3".encode_utf16().flat_map(u16::to_le_bytes));
    payload
}

fn plane_lane(id: &str, payload: Vec<u8>) -> FeatureInputLane {
    FeatureInputLane {
        native_payload: payload.into(),
        names: vec![FeatureInputName {
            id: format!("{id} name"),
            parent: id.into(),
            ordinal: 0,
            offset: 0,
            object_id: ObjectId::from_value(2080),
            value: "Plane3".into(),
        }],
        ..bare_lane(id)
    }
}

/// What a plane named `Plane3` stores in `lanes`.
fn plane(lanes: &[FeatureInputLane]) -> Plane {
    let histories = vec![history(vec![Feature {
        source_id: FeatureSource::from_value(2080),
        ..history_feature("plane", "Plane3", "Plane", None)
    }])];
    reference_planes(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &histories,
        lanes,
        None,
    )
    .unwrap()
    .remove("plane")
    .unwrap()
}

/// A tagged plane object whose interval also holds a second, different frame.
fn ambiguous_tagged_plane() -> Vec<u8> {
    let (mut payload, _) = tagged_plane_object(0x816d, &matrix_only(0.0125));
    payload.extend([0xaa; 16]);
    payload.extend_from_slice(&matrix_only(0.5));
    payload.extend([0xaa; 16]);
    payload
}

/// A matrix frame whose first two rows, read as the u- and v-axes of the
/// 97-byte fixed form, give u-axis `+y` where the matrix's first column is
/// `-y`.
fn matrix_and_fixed_differ() -> [u8; matrix_plane::LEN] {
    matrix_rows(
        0.0125,
        [0.0, 0.0, 1.0],
        [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
    )
}

#[test]
fn a_tagged_plane_frame_read_in_two_forms_that_differ_takes_the_matrix_frame() {
    let (payload, _) = tagged_plane_object(0x816d, &matrix_and_fixed_differ());
    let end = payload.len();
    assert_eq!(
        tagged_plane_data_frame(&plane_lane("lane", payload), 0, end),
        Some((
            (
                Point3::new(12.5, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(0.0, -1.0, 0.0),
            ),
            PlaneDataForm::MatrixAssumed,
        ))
    );
    let (payload, _) = tagged_plane_object(0x816d, &matrix_only(0.0125));
    let end = payload.len();
    assert!(matches!(
        tagged_plane_data_frame(&plane_lane("lane", payload), 0, end),
        Some((_, PlaneDataForm::Agreed))
    ));
}

/// The interval of each plane also holds a second, different frame, so the
/// plane takes the frame of its tagged plane-data object.
#[test]
fn a_plane_whose_tagged_frame_takes_the_matrix_form_charges_the_assumption() {
    let assumed = plane(&[plane_lane(
        "lane",
        ambiguous_plane_with(&matrix_and_fixed_differ()),
    )]);
    assert_eq!(
        assumed.frame,
        Some((
            Point3::new(12.5, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(0.0, -1.0, 0.0),
        ))
    );
    assert_eq!(assumed.frame_form, PlaneDataForm::MatrixAssumed);
    let agreed = plane(&[plane_lane("lane", ambiguous_tagged_plane())]);
    assert!(agreed.frame.is_some());
    assert_eq!(agreed.frame_form, PlaneDataForm::Agreed);

    let mut datums = Datums::default();
    datums.planes.insert("plane".into(), assumed);
    let losses = datums.plane_form_losses();
    let [loss] = losses.as_slice() else {
        panic!("one loss names the planes: {losses:?}");
    };
    assert_eq!(
        loss.code,
        crate::loss::SldprtLossCode::FeaturePlaneDataMatrixFormAssumed.kind()
    );
    assert!(
        loss.message.starts_with("1 reference plane(s) (plane)"),
        "{}",
        loss.message
    );
}

#[test]
fn a_frame_another_lane_reads_without_a_token_precedes_a_tagged_frame() {
    let mut untagged = plane_name();
    untagged.extend([0xaa; 16]);
    untagged.extend_from_slice(&matrix_only(0.25));
    untagged.extend([0xaa; 16]);
    assert_eq!(
        plane(&[
            plane_lane("lane", untagged),
            plane_lane("other", ambiguous_tagged_plane()),
        ])
        .frame,
        Some((
            Point3::new(250.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
        ))
    );
}

/// A plane object whose tagged plane-data object stores `frame`, followed by
/// a second, different frame in its interval.
fn ambiguous_plane_with(frame: &[u8]) -> Vec<u8> {
    let (mut payload, _) = tagged_plane_object(0x816d, frame);
    payload.extend([0xaa; 40]);
    payload.extend_from_slice(&matrix_only(0.5));
    payload.extend([0xaa; 16]);
    payload
}
