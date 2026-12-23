// SPDX-License-Identifier: Apache-2.0
//! The plane each offset plane is offset from, and its side.

use super::{Datums, Offset, OffsetReference, Plane};
use crate::records::Feature;
use crate::test_support::datums::{frame, placed, plane_record, storing};
use crate::test_support::history::history;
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
fn unresolved_face_frame_resolves_one_preceding_parallel_plane() {
    let datums = read(
        vec![
            plane_record("reference", 30, 0, None),
            plane_record("offset", 31, 1, Some("6mm")),
        ],
        [
            ("reference", storing(frame(ORIGIN, X, BACK))),
            ("offset", offset_with_support()),
        ],
    );
    assert_eq!(datums.offsets["offset"], offset_from("reference", 6.0));
}

#[test]
fn unresolved_face_frame_resolves_a_later_principal_plane_from_support_geometry() {
    for source in [None, Some("missing".to_owned())] {
        let datums = read(
            vec![
                plane_record("offset", 31, 0, Some("6mm")),
                plane_record("right", 4, 1, None),
            ],
            [(
                "offset",
                Plane {
                    source,
                    ..offset_with_support()
                },
            )],
        );
        assert_eq!(datums.offsets["offset"], offset_from("right", 6.0));
    }
}

#[test]
fn unresolved_face_frame_collapses_a_zero_offset_plane_alias() {
    let datums = read(
        vec![
            plane_record("base", 30, 0, None),
            plane_record("alias", 31, 1, Some("0mm")),
            plane_record("offset", 32, 2, Some("6mm")),
        ],
        [
            ("base", storing(frame(ORIGIN, X, BACK))),
            (
                "alias",
                Plane {
                    source: Some("base".into()),
                    ..storing(frame(ORIGIN, X, BACK))
                },
            ),
            ("offset", offset_with_support()),
        ],
    );
    assert_eq!(datums.offsets["alias"], offset_from("base", 0.0));
    assert_eq!(datums.offsets["offset"], offset_from("base", 6.0));
}

#[test]
fn explicit_later_constructed_plane_survives_without_result_offset_frame() {
    let datums = read(
        vec![
            plane_record("offset", 30, 0, Some("6mm")),
            plane_record("reference", 31, 1, None),
        ],
        [
            (
                "offset",
                Plane {
                    source: Some("reference".into()),
                    ..storing(frame(ORIGIN, X, BACK))
                },
            ),
            ("reference", storing(frame(ORIGIN, X, BACK))),
        ],
    );
    assert_eq!(datums.offsets["offset"], offset_from("reference", 6.0));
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
fn offset_plane_frame_does_not_bind_a_later_builtin_principal_plane() {
    let datums = read(
        vec![
            plane_record("offset", 31, 0, Some("6mm")),
            plane_record("right", 4, 1, None),
        ],
        [("offset", storing(frame([6.0, 0.0, 0.0], X, Z)))],
    );
    assert_eq!(
        datums.offsets["offset"],
        Offset {
            distance: Length::new(6.0).unwrap(),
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

/// `D1` is a magnitude: a stored frame at `-D1` from the source plane places
/// the offset plane on the negative side of the source normal.
#[test]
fn offset_plane_takes_the_side_its_stored_frame_states() {
    for expected in [-5.0, 5.0] {
        let datums = front_and_offset(at(expected));
        assert_eq!(distance(&datums), expected);
        let report = &datums.offset_sides;
        assert!(report.unstated.is_empty() && report.contradicted.is_empty());
    }
}

/// A stored frame in the source plane states no side: the distance stays and
/// the plane is reported.
#[test]
fn offset_plane_whose_frame_states_no_side_keeps_its_distance_and_is_reported() {
    let datums = front_and_offset(at(0.0));
    assert_eq!(distance(&datums), 5.0);
    assert_eq!(datums.offset_sides.unstated.count(), 1);
    assert!(datums.offset_sides.contradicted.is_empty());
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

/// An offset plane whose source is a resolved plane frame (no source feature)
/// takes its side from its stored frame against that frame, and a stored
/// frame whose normal is not parallel to it is named as a disagreement.
#[test]
fn resolved_plane_offset_takes_the_side_its_stored_frame_states() {
    let resolved = |origin, normal| {
        let support = frame([0.0, 0.0, 10.0], Z, X);
        let datums = read(
            vec![plane_record("offset", 7, 0, Some("5mm"))],
            [(
                "offset",
                Plane {
                    support: Some(support),
                    ..storing(frame(origin, normal, X))
                },
            )],
        );
        assert_eq!(
            datums.offsets["offset"].reference,
            Some(OffsetReference::Support(support))
        );
        datums
    };
    let datums = resolved([0.0, 0.0, 5.0], Z);
    assert_eq!(distance(&datums), -5.0);
    let report = &datums.offset_sides;
    assert!(report.unstated.is_empty() && report.contradicted.is_empty());

    let datums = resolved([0.0, 0.0, 10.0], Z);
    assert_eq!(distance(&datums), 5.0);
    assert_eq!(datums.offset_sides.unstated.count(), 1);

    let datums = resolved([0.0, 0.0, 5.0], Y);
    assert_eq!(distance(&datums), 5.0);
    let report = &datums.offset_sides;
    assert!(report.unstated.is_empty());
    assert!(report
        .contradicted
        .to_string()
        .contains("normal not parallel to the source plane"));
}

/// A plane parallel to the Front plane whose frame lies at `z` from it and
/// whose plane-data object stores the point `point` with the Front normal.
fn with_plane_point(z: f64, point: Point3) -> Plane {
    Plane {
        head: Some((point, Vector3::new(0.0, 0.0, 1.0))),
        ..at(z)
    }
}

/// Where the stored frame is the source plane's, the point of the plane-data
/// object states the side, on either side of the source normal.
#[test]
fn offset_plane_takes_the_side_its_plane_data_point_states() {
    for (point, expected) in [
        (Point3::new(2.0, 1.0, -5.0), -5.0),
        (Point3::new(0.0, 0.0, 5.0), 5.0),
    ] {
        let datums = front_and_offset(with_plane_point(0.0, point));
        assert_eq!(distance(&datums), expected);
        let report = &datums.offset_sides;
        assert!(report.unstated.is_empty() && report.contradicted.is_empty());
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

/// A plane-data point at another distance than `D1` states no side: the sign
/// of `D1` stays and the disagreement is named.
#[test]
fn offset_plane_data_point_at_another_distance_is_named_and_states_no_side() {
    let datums = front_and_offset(with_plane_point(0.0, Point3::new(0.0, 0.0, -7.0)));
    assert_eq!(distance(&datums), 5.0);
    let report = &datums.offset_sides;
    assert!(report.unstated.is_empty());
    assert!(report
        .contradicted
        .to_string()
        .contains("plane-data point parallel at a distance other than D1"));
}

/// A plane whose distance is the `D1` display is reported.
#[test]
fn offset_plane_with_a_displayed_distance_is_reported() {
    let datums = front_and_offset(Plane {
        d1: Length::new(5.0),
        displayed: true,
        ..at(5.0)
    });
    assert_eq!(datums.offset_sides.displayed.count(), 1);
    assert_eq!(distance(&datums), 5.0);
}

/// A record that is no reference plane, at `ordinal`.
fn folder_record(id: &str, source: u32, ordinal: u32) -> Feature {
    Feature {
        input_class: Some("moDetailCabinet_c".into()),
        ..plane_record(id, source, ordinal, None)
    }
}

#[test]
fn offset_plane_does_not_bind_a_record_that_is_no_plane() {
    let datums = read(
        vec![
            folder_record("folder", 1, 0),
            plane_record("offset", 7, 1, Some("4mm")),
        ],
        [(
            "offset",
            Plane {
                source: Some("folder".into()),
                ..Plane::default()
            },
        )],
    );
    assert_eq!(datums.offsets["offset"].reference, None);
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
