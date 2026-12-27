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

#[test]
fn transient_link_with_a_shape_is_placed_by_its_shape_root() {
    let origin = Frame::new([0.0; 3], false);
    let moved = Frame::new([10.0, 20.0, 30.0], true);
    let target = r#"<Property name="LinkedObject" type="App::PropertyXLink"><XLink file="" name="Source"/></Property>"#;
    for placement in ["LinkPlacement", "Placement"] {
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
                    vec![target.to_owned(), shape("Link"), transient(placement)],
                ),
            ],
            &[
                ("Source.Shape.brp", located_vertex(&origin, [1.0, 0.0, 0.0])),
                ("Link.Shape.brp", located_vertex(&moved, [1.0, 0.0, 0.0])),
            ],
        );
        assert_no_placement_loss(&result);
        assert_eq!(
            occurrence_transform(&result, "Link")
                .expect("restored link placement")
                .affine_rows(),
            [
                [0.0, -1.0, 0.0, 10.0],
                [1.0, 0.0, 0.0, 20.0],
                [0.0, 0.0, 1.0, 30.0],
            ],
            "{placement}"
        );
    }
}

#[test]
fn transient_attachment_offset_is_reported() {
    let result = decode_result(
        &[(
            "Sketch",
            "Sketcher::SketchObject",
            vec![
                r#"<Property name="MapMode" type="App::PropertyEnumeration"><Integer value="0"/></Property>"#.to_owned(),
                transient("AttachmentOffset"),
            ],
        )],
        &NO_ENTRIES,
    );
    assert!(
        result.report().losses.iter().any(|loss| {
            loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind()
                && loss.message.contains("Sketch:AttachmentOffset")
                && loss.message.contains("requires one placement value")
        }),
        "{:?}",
        result.report().losses
    );
}

#[test]
fn a_joint_reports_a_transient_placement_and_keeps_its_references() {
    let base = || ("Base", "Assembly::AssemblyObject", Vec::new());
    let pair = |unsaved: &str| {
        let mut properties = vec![
            r#"<Property name="JointType" type="App::PropertyEnumeration"><Integer value="0" CustomEnum="true"/><CustomEnumList count="1"><Enum value="Fixed"/></CustomEnumList></Property>"#.to_owned(),
            r#"<Property name="Reference1" type="App::PropertyXLinkSub"><XLink file="" name="Base"/></Property>"#.to_owned(),
            r#"<Property name="Reference2" type="App::PropertyXLinkSub"><XLink file="" name="Base"/></Property>"#.to_owned(),
        ];
        properties.push(transient(unsaved));
        properties
    };
    let grounded = vec![
        r#"<Property name="ObjectToGround" type="App::PropertyLink"><Link value="Base"/></Property>"#.to_owned(),
        transient("Placement"),
    ];
    let joints = ["Placement1", "Placement2", "Offset1", "Offset2"]
        .map(|unsaved| (unsaved, pair(unsaved)))
        .into_iter()
        .chain([("Placement", grounded)]);
    for (unsaved, properties) in joints {
        let result = decode_result(
            &[base(), ("Joint", "App::FeaturePython", properties)],
            &NO_ENTRIES,
        );
        assert_eq!(
            crate::test_support::charged_properties(&result, "decode/record.unreadable"),
            [format!("Joint:{unsaved}")]
        );
        let joints: Vec<crate::native::joint::JointRecord> =
            crate::test_support::native_arena(result.ir(), "joints");
        let [joint] = joints.as_slice() else {
            panic!("{unsaved}: {joints:?}")
        };
        let references = if unsaved == "Placement" { 1 } else { 2 };
        assert_eq!(joint.references().count(), references, "{unsaved}");
    }
}
