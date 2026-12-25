// SPDX-License-Identifier: Apache-2.0
//! The plane each offset plane is offset from, and its side.

use super::{Datums, Offset, OffsetReference, Plane};
use crate::records::{Feature, FeatureInputLane, FeatureInputName, ObjectId};
use crate::test_support::datums::{frame, placed, plane_record, storing};
use crate::test_support::history::history;
use crate::test_support::records::{feature_lane, input_name};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::Length;

/// The datums of the planes `records` that store `planes`.
fn read<const N: usize>(records: Vec<Feature>, planes: [(&str, Plane); N]) -> Datums {
    placed(&[history(records)], planes)
}

fn offset_from(plane: &str, distance: f64) -> Offset {
    Offset {
        distance: Length::new(distance).unwrap(),
        reference: Some(OffsetReference::Plane(plane.into())),
    }
}

const ORIGIN: [f64; 3] = [0.0; 3];
const X: [f64; 3] = [1.0, 0.0, 0.0];
const Y: [f64; 3] = [0.0, 1.0, 0.0];
const Z: [f64; 3] = [0.0, 0.0, 1.0];
const BACK: [f64; 3] = [0.0, 0.0, -1.0];

#[test]
fn offset_plane_frame_resolves_one_preceding_parallel_plane() {
    let datums = read(
        vec![
            plane_record("reference", 30, 0, None),
            plane_record("offset", 31, 1, Some("6mm")),
        ],
        [
            ("reference", storing(frame(ORIGIN, X, BACK))),
            ("offset", storing(frame([6.0, 0.0, 0.0], X, Z))),
        ],
    );
    assert_eq!(datums.offsets["offset"], offset_from("reference", 6.0));
}

/// A plane at 6 mm whose object names a plane that the part does not hold and
/// stores the frame of that plane beside its own.
fn offset_with_support() -> Plane {
    Plane {
        source: Some("missing".into()),
        support: Some(frame(ORIGIN, X, BACK)),
        ..storing(frame([6.0, 0.0, 0.0], X, BACK))
    }
}

#[test]
fn unresolved_face_frame_does_not_resolve_ambiguous_parallel_planes() {
    let reference = storing(frame(ORIGIN, X, BACK));
    let datums = read(
        vec![
            plane_record("reference", 30, 0, None),
            plane_record("duplicate", 31, 1, None),
            plane_record("offset", 32, 2, Some("6mm")),
        ],
        [
            ("reference", reference.clone()),
            ("duplicate", reference),
            ("offset", offset_with_support()),
        ],
    );
    assert_eq!(
        datums.offsets["offset"],
        Offset {
            distance: Length::new(6.0).unwrap(),
            reference: Some(OffsetReference::Support(frame(ORIGIN, X, BACK))),
        }
    );
}

#[test]
fn coincident_plane_frame_does_not_infer_an_offset_reference() {
    let datums = read(
        vec![
            plane_record("reference", 30, 0, None),
            plane_record("offset", 31, 1, Some("0mm")),
        ],
        [
            ("reference", storing(frame(ORIGIN, X, BACK))),
            ("offset", storing(frame(ORIGIN, X, BACK))),
        ],
    );
    assert_eq!(
        datums.offsets["offset"],
        Offset {
            distance: Length::ZERO,
            reference: None,
        }
    );
}

#[test]
fn explicit_offset_plane_reference_cannot_bind_itself() {
    let datums = read(
        vec![plane_record("offset", 35, 0, Some("0mm"))],
        [(
            "offset",
            Plane {
                source: Some("offset".into()),
                ..storing(frame(ORIGIN, Z, X))
            },
        )],
    );
    assert_eq!(
        datums.offsets["offset"],
        Offset {
            distance: Length::ZERO,
            reference: None,
        }
    );
}

#[test]
fn incompatible_later_principal_falls_back_to_the_serialized_face_frame() {
    let support = frame([0.0, 5.0, 0.0], Y, X);
    let datums = read(
        vec![
            plane_record("offset", 35, 0, Some("0mm")),
            plane_record("right", 4, 1, None),
        ],
        [(
            "offset",
            Plane {
                source: Some("right".into()),
                support: Some(support),
                ..storing(support)
            },
        )],
    );
    assert_eq!(
        datums.offsets["offset"],
        Offset {
            distance: Length::ZERO,
            reference: Some(OffsetReference::Support(support)),
        }
    );
}

/// The datums of a plane at 5 mm from the Front plane, whose object stores
/// `plane`.
fn front_and_offset(plane: Plane) -> Datums {
    read(
        vec![
            plane_record("front", 2, 0, None),
            plane_record("offset", 7, 1, Some("5mm")),
        ],
        [(
            "offset",
            Plane {
                source: Some("front".into()),
                ..plane
            },
        )],
    )
}

/// A plane parallel to the Front plane whose frame lies at `z` from it.
fn at(z: f64) -> Plane {
    storing(frame([0.0, 0.0, z], Z, X))
}

fn distance(datums: &Datums) -> f64 {
    datums.offsets["offset"].distance.get()
}

/// A stored frame parallel to the source plane at another distance than `D1`
/// is not the placed plane: the distance stays and the disagreement is named.
#[test]
fn offset_plane_whose_frame_lies_at_another_distance_is_reported_as_contradicted() {
    let datums = front_and_offset(at(8.0));
    assert_eq!(distance(&datums), 5.0);
    let report = &datums.offset_sides;
    assert!(report.unstated.is_empty());
    assert_eq!(report.contradicted.count(), 1);
    assert!(report
        .contradicted
        .to_string()
        .contains("distance other than D1"));
}

/// A plane parallel to the Front plane whose frame lies at `z` from it and
/// whose plane-data object stores the point `point` with the Front normal.
fn with_plane_point(z: f64, point: Point3) -> Plane {
    Plane {
        head: Some((point, Vector3::new(0.0, 0.0, 1.0))),
        ..at(z)
    }
}

/// A stored frame that states one side outranks a plane-data point on the
/// other: the frame's side stays and the disagreement is named.
#[test]
fn offset_plane_keeps_its_frame_side_against_a_plane_data_point_and_names_it() {
    let datums = front_and_offset(with_plane_point(5.0, Point3::new(0.0, 0.0, -5.0)));
    assert_eq!(distance(&datums), 5.0);
    let report = &datums.offset_sides;
    assert!(report.unstated.is_empty());
    assert_eq!(report.contradicted.count(), 1);
    assert!(report
        .contradicted
        .to_string()
        .contains("plane-data point on the other side of the stored frame"));
}

#[test]
fn offset_planes_listed_before_their_references_bind_along_the_chain() {
    let datums = read(
        vec![
            plane_record("top", 32, 2, Some("14mm")),
            plane_record("middle", 31, 1, Some("6mm")),
            plane_record("reference", 30, 0, None),
        ],
        [
            ("top", storing(frame([20.0, 0.0, 0.0], X, Z))),
            ("middle", storing(frame([6.0, 0.0, 0.0], X, Z))),
            ("reference", storing(frame(ORIGIN, X, BACK))),
        ],
    );
    assert_eq!(datums.offsets["middle"], offset_from("reference", 6.0));
    assert_eq!(datums.offsets["top"], offset_from("middle", 14.0));
}

/// The unnamed plane lies 5 mm from the base and 5 mm from the end of a chain
/// of offsets on the base, so its stored frame shows no one plane.
#[test]
fn an_offset_plane_between_two_planes_binds_neither_in_any_listing_order() {
    let base = || plane_record("base", 30, 0, None);
    let near = || plane_record("near", 31, 1, Some("6mm"));
    let far = || plane_record("far", 32, 2, Some("4mm"));
    let between = || plane_record("between", 33, 3, Some("5mm"));
    let on = |source: &str, x: f64| Plane {
        source: Some(source.into()),
        ..storing(frame([x, 0.0, 0.0], X, BACK))
    };
    for records in [
        vec![base(), near(), far(), between()],
        vec![between(), far(), near(), base()],
    ] {
        let datums = read(
            records,
            [
                ("base", storing(frame(ORIGIN, X, BACK))),
                ("near", on("base", 6.0)),
                ("far", on("near", 10.0)),
                ("between", storing(frame([5.0, 0.0, 0.0], X, BACK))),
            ],
        );
        assert_eq!(datums.offsets["far"], offset_from("near", 4.0));
        assert_eq!(datums.offsets["between"].reference, None);
    }
}

#[test]
fn an_axis_that_names_a_repeated_plane_id_has_no_line() {
    let reference = |source: u32| {
        let mut bytes = vec![0; 46];
        bytes[..4].copy_from_slice(&source.to_le_bytes());
        bytes[14] = 1;
        bytes[22] = 0xb6;
        bytes[38..].copy_from_slice(&[0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff]);
        bytes
    };
    let mut payload = vec![0; 16];
    payload.extend(reference(30));
    payload.extend(reference(31));
    let lane = FeatureInputLane {
        names: vec![FeatureInputName {
            object_id: ObjectId::from_value(50),
            ..input_name("name", "lane", 0, "axis")
        }],
        ..feature_lane("lane", payload)
    };
    let line = |repeated: Option<Feature>| {
        let mut records = vec![
            plane_record("first", 30, 0, None),
            plane_record("second", 31, 1, None),
            Feature {
                input_class: Some("moRefAxis_c".into()),
                ..plane_record("axis", 50, 2, None)
            },
        ];
        records.extend(repeated);
        let mut datums = Datums {
            planes: [
                ("first", frame([2.0, 0.0, 0.0], X, Y)),
                ("second", frame([0.0, 3.0, 0.0], Y, X)),
                ("again", frame([7.0, 0.0, 0.0], X, Y)),
            ]
            .map(|(id, plane)| (id.to_owned(), storing(plane)))
            .into(),
            ..Datums::default()
        };
        datums
            .place(&[history(records)], std::slice::from_ref(&lane))
            .unwrap();
        assert_eq!(datums.axes["axis"].planes, Some([30, 31]));
        datums.axes["axis"].line
    };
    assert_eq!(
        line(None),
        Some((Point3::new(2.0, 3.0, 0.0), Vector3::new(0.0, 0.0, 1.0)))
    );
    assert_eq!(line(Some(plane_record("again", 30, 3, None))), None);
}
