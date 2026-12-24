// SPDX-License-Identifier: Apache-2.0
//! The place that the target word of a side selects.

use super::direction_to_target::with_plane;
use super::*;
use crate::design_v11::hole::tests::body_recipe;
use crate::records::feature::extrude::DesignExtrudeTargetWords;

const ASSUMED: F3dLossCode = F3dLossCode::FeatureExtrudeTargetWordAssumed;

fn worded(mut document: Document, first: Option<u32>, second: Option<u32>) -> Stated {
    document.records.design_parameter_scopes[0]
        .extrude_mut()
        .unwrap()
        .extrude_target_words = Some(DesignExtrudeTargetWords { first, second });
    document.stated()
}

fn far(limit: &Limit<Length>) -> Option<bool> {
    let Limit::ToGeometry { far, .. } = limit else {
        panic!("expected a target")
    };
    far.as_ref().map(|far| match far {
        Dimension::Literal(far) => *far,
        other => panic!("expected a literal, got {other:?}"),
    })
}

#[test]
fn the_target_word_selects_the_nearest_or_the_farthest_place() {
    for (word, farthest, assumed) in [
        (Some(1), Some(false), false),
        (Some(2), Some(true), false),
        (Some(0), Some(false), true),
        (Some(3), Some(false), true),
        (None, None, false),
    ] {
        let document = document(to(DesignExtrudeExtent::OneSidedToFace)).groups([end(1, 120, 121)]);
        let stated = worded(document, word, None);
        assert_eq!(far(limits(&stated).1), farthest, "{word:?}");
        assert_eq!(charged(&stated, ASSUMED), assumed, "{word:?}");
    }
}

#[test]
fn each_side_has_its_own_place_and_the_second_is_assumed() {
    for (first, second) in [(1, 1), (2, 1), (1, 2)] {
        let targets = [end(1, 120, 121), end(2, 130, 131)];
        let document = document(to(DesignExtrudeExtent::TwoSidedToFaces)).groups(targets);
        let stated = worded(document, Some(first), Some(second));
        let (start, end) = limits(&stated);
        assert_eq!(far(start), Some(second == 2));
        assert_eq!(far(end), Some(first == 2));
        assert!(charged(&stated, ASSUMED), "{first} {second}");
    }
}

/// The plane of the second side at z 12 is farther than the face of the first
/// side at z 5 and ends the span. Each target keeps the word of its own side.
#[test]
fn a_farther_second_target_leaves_the_first_side_its_word() {
    let form = to(DesignExtrudeExtent::TwoSidedToFaces);
    let document = with_plane(over_face_at(5.0, form, UP, false), 12.0)
        .groups([end(1, 120, 121), end(2, 130, 131)]);
    let stated = worded(document, Some(2), Some(1));
    let (start, end) = limits(&stated);
    assert_eq!(far(start), Some(true));
    assert!(matches!(end, Limit::ToPlane(_)));
}

#[test]
fn a_distance_side_leaves_the_word_to_the_target_side() {
    let document =
        document(to(DesignExtrudeExtent::TwoSidedDistanceToFace)).groups([end(1, 120, 121)]);
    let stated = worded(length(document, "AlongDistance", 3.0), None, Some(1));
    let (start, end) = limits(&stated);
    assert_eq!(far(start), Some(false));
    assert_eq!(end, &Limit::Amount(parameter(0)));
    assert!(charged(&stated, ASSUMED));
}

#[test]
fn the_place_in_a_body_target_is_assumed() {
    for (word, farthest) in [(1, false), (2, true)] {
        let mut document =
            document(to(DesignExtrudeExtent::OneSidedToFace)).groups([end(1, 120, 121)]);
        document
            .records
            .design_body_recipe_operands
            .push(body_recipe(121, 1, &[1]));
        let stated = worded(document, Some(word), None);
        assert_eq!(far(limits(&stated).1), Some(farthest), "{word}");
        assert!(charged(&stated, ASSUMED), "{word}");
    }
}

#[test]
fn a_plane_face_is_met_at_one_place() {
    let document =
        over_face(to(DesignExtrudeExtent::OneSidedToFace), UP, false).groups([end(1, 120, 121)]);
    let stated = worded(document, Some(0), None);
    assert_eq!(far(limits(&stated).1), Some(false));
    assert!(!charged(&stated, ASSUMED));
}

#[test]
fn the_legacy_shifted_spelling_charges_the_target_word() {
    let mut stored = stored(to(DesignExtrudeExtent::OneSidedToFace));
    stored.extrude_prologue = Some(DesignExtrudePrologue::LegacyShifted {
        operation_prefix_marker_offset: None,
        operation: DesignExtrudeOperation::NewBody,
        operation_offset: 27,
        direction_face_extend_values: [1, 1],
        side_extent_discriminators: [2, 0],
        side_extent_discriminator_offsets: [116, 258],
        extent: Some(DesignExtrudeExtent::OneSidedToFace),
        distance_tail: None,
        direction_face_extend_offsets: [31, 35],
        direction_reversed: false,
        direction_reversed_offset: 39,
        solid_operation: true,
        solid_operation_offset: 40,
        start: DesignExtrudeStart::ProfilePlane,
        start_offset: 41,
    });
    let document = with(extrusion(stored)).groups([end(1, 120, 121)]);
    let stated = worded(document, Some(2), None);
    assert_eq!(far(limits(&stated).1), Some(true));
    assert!(charged(&stated, ASSUMED));
}
