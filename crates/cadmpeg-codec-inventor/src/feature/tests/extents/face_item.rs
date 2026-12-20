// SPDX-License-Identifier: Apache-2.0
//! Extent-7 targets that a face item names.

use super::*;

fn face_item(ordinal: u32, selector: u32) -> PmDcFeatureProperty {
    test_property(
        ordinal,
        PmDcFeaturePropertyKind::FaceItem {
            index_references: PmDcU32List::new(
                2,
                Some(crate::pmdc::PmDcListMetadata::U32([1, 0])),
                vec![selector],
            )
            .expect("index list"),
        },
    )
}

#[test]
fn a_face_item_target_is_a_native_face_termination() {
    let item = face_item(21, 9);
    let feature = extent_extrusion(
        7,
        false,
        &[(12, 21), (13, 20)],
        vec![
            test_property(20, PmDcFeaturePropertyKind::TerminationFlag { value: 0 }),
            item.clone(),
        ],
    )
    .expect("face item target");
    let (extent, start) = extrude_definition(&feature);
    assert!(matches!(start, ExtrudeOrigin::ProfilePlane));
    let Extent::One(side) = extent else {
        panic!("one-sided extrusion")
    };
    let Termination::ToFace { native, source } = &side.termination else {
        panic!("native face termination")
    };
    assert_eq!(*native, item.id());
    assert_eq!(*source, crate::feature::operation::FaceSelection::Item);
    assert_eq!(
        super::face_targets::native_selected_face_targets(&feature),
        1
    );
    assert_eq!(super::face_targets::native_face_targets(&feature), 0);
}

#[test]
fn a_face_item_without_the_value_zero_flag_stays_native() {
    for flag in [1u8, 2] {
        assert!(
            extent_extrusion(
                7,
                false,
                &[(12, 21), (13, 20)],
                vec![
                    test_property(20, PmDcFeaturePropertyKind::TerminationFlag { value: flag }),
                    face_item(21, 9),
                ],
            )
            .is_none(),
            "flag value {flag}"
        );
    }
}

#[test]
fn a_face_item_with_a_stored_surface_stays_native() {
    assert!(extent_extrusion(
        7,
        false,
        &[(12, 21), (13, 20), (18, 22)],
        vec![
            test_property(20, PmDcFeaturePropertyKind::TerminationFlag { value: 0 }),
            face_item(21, 9),
            plane_surface(22),
        ],
    )
    .is_none());
}

#[test]
fn a_face_item_of_two_selectors_stays_native() {
    assert!(extent_extrusion(
        7,
        false,
        &[(12, 21), (13, 20)],
        vec![
            test_property(20, PmDcFeaturePropertyKind::TerminationFlag { value: 0 }),
            test_property(
                21,
                PmDcFeaturePropertyKind::FaceItem {
                    index_references: PmDcU32List::new(
                        2,
                        Some(crate::pmdc::PmDcListMetadata::U32([2, 0])),
                        vec![8, 9],
                    )
                    .expect("index list"),
                },
            ),
        ],
    )
    .is_none());
}

#[test]
fn a_face_item_target_makes_an_extent_six_extrusion_native() {
    assert!(extent_extrusion(
        6,
        false,
        &[(8, 41), (12, 21), (13, 20)],
        vec![
            test_property(20, PmDcFeaturePropertyKind::TerminationFlag { value: 0 }),
            face_item(21, 9),
        ],
    )
    .is_none());
}
