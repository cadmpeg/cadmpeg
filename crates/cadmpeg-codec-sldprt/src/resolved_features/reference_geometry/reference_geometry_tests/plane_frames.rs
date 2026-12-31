//! Tests for the `reference_geometry` module's plane-frame pairs.

use super::super::super::datums::{Datums, Plane, PlaneDataForm};
use super::super::super::NAME_MARKER;
use super::super::{reference_planes, tagged_plane_data_frame, PlaneFrame};
use crate::layout::constructed_reference_plane_matrix_frame as matrix_plane;
use crate::records::{Feature, FeatureInputLane, FeatureInputName, FeatureSource, ObjectId};
use crate::resolved_features::stream_votes::StreamVotes;
use crate::test_support::history::bare_lane;
use crate::test_support::history::history;
use crate::test_support::records::{history_feature, input_class};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_test_support::bytes::push_fields;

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

fn plane(lanes: &[FeatureInputLane]) -> Plane {
    plane_of(lanes, None)
}

fn plane_of(lanes: &[FeatureInputLane], active: Option<usize>) -> Plane {
    let histories = vec![history(vec![Feature {
        source_id: FeatureSource::from_value(2080),
        ..history_feature("plane", "Plane3", "Plane", None)
    }])];
    reference_planes(&histories, lanes, None, &mut StreamVotes::new(active))
        .unwrap()
        .remove("plane")
        .unwrap()
}

fn ambiguous_tagged_plane() -> Vec<u8> {
    let (mut payload, _) = tagged_plane_object(0x816d, &matrix_only(0.0125));
    push_fields(&mut payload, "00*24 f64:1.0 aa*16");
    payload.extend_from_slice(&matrix_only(0.5));
    payload.extend([0xaa; 16]);
    payload
}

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

#[test]
fn a_plane_takes_the_frame_of_the_active_configuration() {
    let untagged = |x| {
        let mut payload = plane_name();
        payload.extend([0xaa; 16]);
        payload.extend_from_slice(&matrix_only(x));
        payload.extend([0xaa; 16]);
        payload
    };
    let lanes = [
        ("0", untagged(0.25)),
        ("1", untagged(0.75)),
        ("2", ambiguous_tagged_plane()),
    ];
    let lanes = lanes.map(|(slot, payload)| FeatureInputLane {
        configuration: Some(slot.into()),
        ..plane_lane(slot, payload)
    });
    for (active, x) in [
        (Some(0), 250.0),
        (Some(1), 750.0),
        (Some(2), 12.5),
        (None, 250.0),
    ] {
        let (origin, ..) = plane_of(&lanes, active).frame.unwrap();
        assert_eq!(origin, Point3::new(x, 0.0, 0.0));
    }
}

/// The frame of a plane whose data object starts with the bytes `head` and stores `frame`.
fn plane_behind(head: &[u8], class: Option<&str>, frame: &[u8]) -> Option<PlaneFrame> {
    plane(&[lane_behind(head, class, frame)]).frame
}

fn lane_behind(head: &[u8], class: Option<&str>, frame: &[u8]) -> FeatureInputLane {
    let mut payload = plane_name();
    payload.extend([0xaa; 16]);
    let at = payload.len();
    payload.extend_from_slice(head);
    payload.extend_from_slice(frame);
    push_fields(&mut payload, "00*24 f64:1.0 aa*160");
    // Another frame in the object, which a search over it also meets.
    payload.extend_from_slice(&matrix_only(0.5));
    payload.extend([0xaa; 16]);
    let mut lane = plane_lane("lane", payload);
    let class = class.map(|class| input_class("class", "lane", at.try_into().unwrap(), class));
    lane.classes.extend(class);
    lane
}

#[test]
fn a_mid_plane_lies_at_its_stored_origin() {
    let class = "moConstraintMidPlaneRefplaneData_c";
    let mut head = vec![0xff, 0xff, 1, 0, 34, 0];
    head.extend(class.as_bytes());
    let whole = matrix_only(0.0125);
    let mut broken = whole;
    // A first row that is no unit vector.
    broken[49..57].copy_from_slice(&3.0_f64.to_le_bytes());
    for (frame, constructed) in [(whole, false), (broken, true)] {
        let read = plane(&[lane_behind(&head, Some(class), &frame)]);
        let (origin, normal, u_axis) = read.frame.unwrap();
        assert_eq!(origin, Point3::new(12.5, 0.0, 0.0));
        assert_eq!(normal, Vector3::new(1.0, 0.0, 0.0));
        assert_eq!(read.constructed, constructed);
        if !constructed {
            assert_eq!(u_axis, Vector3::new(0.0, 1.0, 0.0));
        }
    }
}

#[test]
fn a_plane_data_object_of_any_class_has_the_form_that_its_flag_states() {
    let mut minimal = Vec::new();
    for value in [0.0, 0.0, 0.25, 0.0, 0.0, 1.0_f64] {
        minimal.extend(value.to_le_bytes());
    }
    minimal.push(0);
    for value in [-0.0, -0.0, -0.25, 1.0_f64] {
        minimal.extend(value.to_le_bytes());
    }
    let level = Some((
        Point3::new(0.0, 0.0, 250.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    ));
    let turned = Some((
        Point3::new(12.5, 0.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
    ));
    let matrix = matrix_only(0.0125);
    for (frame, expected) in [(&minimal[..], level), (&matrix[..], turned)] {
        for class in [
            "moFacePtRefPlnData_c",
            "moConstraintCoincPlaneRefplaneData_c",
            "moConstraintCoincTwoPointsPerpPlnRefplaneData_c",
        ] {
            let mut head = vec![0xff, 0xff, 1, 0];
            head.extend(u16::try_from(class.len()).unwrap().to_le_bytes());
            head.extend(class.as_bytes());
            assert_eq!(plane_behind(&head, Some(class), frame), expected);
        }
        let tag = [0xff, 0x7f, 0xf9, 0x93, 0x00, 0x80];
        assert_eq!(plane_behind(&tag, None, frame), expected);
        // The highest bit of a class index is set.
        let tag = [0xff, 0x7f, 0xf9, 0x93, 0x00, 0x00];
        assert_ne!(plane_behind(&tag, None, frame), expected);
    }
}

fn ambiguous_plane_with(frame: &[u8]) -> Vec<u8> {
    let (mut payload, _) = tagged_plane_object(0x816d, frame);
    push_fields(&mut payload, "00*24 f64:1.0 aa*8");
    payload.extend_from_slice(&matrix_only(0.5));
    payload.extend([0xaa; 16]);
    payload
}
