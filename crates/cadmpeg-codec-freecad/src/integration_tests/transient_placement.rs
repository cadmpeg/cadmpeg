// SPDX-License-Identifier: Apache-2.0
//! Restoration of status-only placement declarations.

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::transform::Transform;

use super::shape_placement::{
    assert_world, decode_result, located_vertex, shape, world_vertices, Frame,
};
use crate::test_support::link_list_property;

const NO_ENTRIES: [(&str, &str); 0] = [];

fn transient(name: &str) -> String {
    format!(r#"<_Property name="{name}" type="App::PropertyPlacement" status="1"/>"#)
}

fn occurrence_transform(result: &DecodeResult, object: &str) -> Option<Transform> {
    let object = format!("fcstd:native:object#{object}");
    result
        .ir()
        .model
        .occurrences
        .iter()
        .find(|occurrence| {
            occurrence
                .native_ref
                .as_ref()
                .is_some_and(|id| id.as_str() == object)
        })
        .expect("object occurrence")
        .transform
}

fn assert_no_placement_loss(result: &DecodeResult) {
    let alias_loss = crate::loss::FreecadLossCode::AssemblyPlacementAliasNoncanonical
        .note(String::new())
        .code;
    assert!(
        result.report().losses.iter().all(|loss| {
            loss.code != cadmpeg_ir::unknown::part::record_unreadable_kind()
                && loss.code != alias_loss
        }),
        "{:?}",
        result.report().losses
    );
}

#[test]
fn transient_shape_placement_restores_the_root_location_once() {
    let moved = Frame {
        position: [10.0, 20.0, 30.0],
        quarter_turn: true,
    };
    for kind in ["PartDesign::Body", "Part::Feature"] {
        let result = decode_result(
            &[
                (
                    "Container",
                    "App::Part",
                    vec![
                        link_list_property("Group", &["Moved"]),
                        transient("Placement"),
                    ],
                ),
                ("Moved", kind, vec![shape("Moved"), transient("Placement")]),
            ],
            &[("Moved.Shape.brp", located_vertex(&moved, [1.0, 0.0, 0.0]))],
        );
        assert_no_placement_loss(&result);
        assert_eq!(
            occurrence_transform(&result, "Container"),
            Some(Transform::identity())
        );
        let rows = occurrence_transform(&result, "Moved")
            .expect("restored placement")
            .affine_rows();
        assert_eq!(
            rows,
            [
                [0.0, -1.0, 0.0, 10.0],
                [1.0, 0.0, 0.0, 20.0],
                [0.0, 0.0, 1.0, 30.0],
            ]
        );
        assert_world(
            &world_vertices(result.ir()),
            "Moved.Shape.brp",
            &[[10.0, 21.0, 30.0]],
        );
        assert!(result
            .ir()
            .geometry
            .bodies
            .iter()
            .all(|body| body.transform.is_none()));
    }
}

#[test]
fn transient_part_without_shape_restores_identity() {
    let result = decode_result(
        &[("Part", "App::Part", vec![transient("Placement")])],
        &NO_ENTRIES,
    );
    assert_no_placement_loss(&result);
    assert_eq!(
        occurrence_transform(&result, "Part"),
        Some(Transform::identity())
    );
}

#[test]
fn transient_link_alias_uses_the_stored_placement_without_loss() {
    let moved = Frame {
        position: [10.0, 20.0, 30.0],
        quarter_turn: true,
    };
    let origin = Frame {
        position: [0.0; 3],
        quarter_turn: false,
    };
    let target = r#"<Property name="LinkedObject" type="App::PropertyXLink"><XLink file="" name="Source"/></Property>"#;
    for (saved, unsaved) in [
        ("LinkPlacement", "Placement"),
        ("Placement", "LinkPlacement"),
    ] {
        let result = decode_result(
            &[
                (
                    "Source",
                    "Part::Feature",
                    vec![shape("Source"), origin.property("Placement")],
                ),
                (
                    "Link",
                    "App::Link",
                    vec![target.to_owned(), moved.property(saved), transient(unsaved)],
                ),
            ],
            &[("Source.Shape.brp", located_vertex(&origin, [1.0, 0.0, 0.0]))],
        );
        assert_no_placement_loss(&result);
        let rows = occurrence_transform(&result, "Link")
            .expect("stored alias placement")
            .affine_rows();
        assert_eq!([rows[0][3], rows[1][3], rows[2][3]], moved.position);
        assert_world(
            &world_vertices(result.ir()),
            "Source.Shape.brp",
            &[[1.0, 0.0, 0.0], [10.0, 21.0, 30.0]],
        );
    }
}

#[test]
fn ordinary_placement_without_a_value_is_still_malformed() {
    let result = decode_result(
        &[(
            "Part",
            "App::Part",
            vec![r#"<Property name="Placement" type="App::PropertyPlacement"/>"#.to_owned()],
        )],
        &NO_ENTRIES,
    );
    assert_eq!(occurrence_transform(&result, "Part"), None);
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind()
            && loss.message.contains("Part:Placement")
            && loss.message.contains("requires one placement value")
    }));
}

#[test]
fn unreadable_shape_leaves_transient_placement_unknown_with_a_reason() {
    let result = decode_result(
        &[(
            "Body",
            "PartDesign::Body",
            vec![shape("Body"), transient("Placement")],
        )],
        &[("Body.Shape.brp", "invalid shape")],
    );
    assert_eq!(occurrence_transform(&result, "Body"), None);
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind()
            && loss.message.contains("Body:Shape")
            && loss
                .message
                .contains("Shape has no readable rigid root location")
    }));
    assert!(result
        .report()
        .losses
        .iter()
        .all(|loss| !loss.message.contains("Body:Placement given up")));
}
