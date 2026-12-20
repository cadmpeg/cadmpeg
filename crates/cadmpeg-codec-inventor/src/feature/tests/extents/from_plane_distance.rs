// SPDX-License-Identifier: Apache-2.0
//! Extent-12 sides: a length that runs from a start plane.

use super::*;

#[test]
fn an_extent_twelve_starts_at_its_work_plane_and_runs_the_length() {
    let feature = extent_extrusion(12, false, &[(8, 41)], Vec::new()).expect("extent 12");
    let (extent, start) = extrude_definition(&feature);
    let ExtrudeOrigin::Plane(target) = start else {
        panic!("an extent-12 extrusion starts at its start plane")
    };
    assert_eq!(target.source, PlaneSource::WorkPlane);
    assert_eq!(target.native.as_str(), work_plane(41).id());
    assert_eq!(target.plane.origin.get(), Point3::new(10.0, -20.0, 5.0));
    let Extent::One(Side {
        termination: Termination::Blind(length),
        draft,
    }) = extent
    else {
        panic!("one blind side")
    };
    assert_eq!(length.get(), 12.0);
    assert!(draft.is_none());
}

#[test]
fn a_face_start_plane_is_the_extent_twelve_start() {
    let feature = extent_extrusion(
        12,
        false,
        &[(10, 20), (17, 21)],
        vec![
            test_property(20, PmDcFeaturePropertyKind::TerminationFlag { value: 1 }),
            plane_surface(21),
        ],
    )
    .expect("extent 12 from a face");
    let (extent, start) = extrude_definition(&feature);
    let ExtrudeOrigin::Plane(target) = start else {
        panic!("an extent-12 extrusion starts at its start face")
    };
    assert_eq!(target.source, PlaneSource::FaceSurface);
    assert_eq!(target.native.as_str(), plane_surface(21).id());
    assert_eq!(target.plane.origin.get(), Point3::new(0.0, 0.0, 40.0));
    assert!(matches!(
        extent,
        Extent::One(Side {
            termination: Termination::Blind(_),
            ..
        })
    ));
}

#[test]
fn a_second_side_runs_the_other_way_from_the_same_plane() {
    let feature = extent_extrusion(
        12,
        false,
        &[(8, 41), (27, 72), (28, 71), (29, 22)],
        vec![enum_property(22, PmDcFeatureEnumFamily::Extent, 1)],
    )
    .expect("two-sided extent 12");
    let (extent, start) = extrude_definition(&feature);
    let Extent::Two { first, second } = extent else {
        panic!("two sides")
    };
    assert!(
        matches!(first.termination, Termination::Blind(length) if length.get() == 12.0),
        "the first side runs the slot-4 length"
    );
    assert!(
        matches!(second.termination, Termination::Blind(length) if length.get() == 3.0),
        "the second side runs the slot-27 length"
    );
    assert!(matches!(start, ExtrudeOrigin::Plane(_)));
}

#[test]
fn extent_twelve_needs_a_start_target_and_no_symmetric_span() {
    assert!(extent_extrusion(12, false, &[], Vec::new()).is_none());
    assert!(extent_extrusion(12, true, &[(8, 41)], Vec::new()).is_none());
    assert!(extent_extrusion(
        12,
        false,
        &[(8, 41), (27, 72), (28, 71), (29, 22)],
        vec![enum_property(22, PmDcFeatureEnumFamily::Extent, 7)],
    )
    .is_none());
}
