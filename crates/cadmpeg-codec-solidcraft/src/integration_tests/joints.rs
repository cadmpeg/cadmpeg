// SPDX-License-Identifier: Apache-2.0
//! Joints of a design whose components are placed several times.

use std::io::Cursor;

use cadmpeg_core::json;
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::{Joint, JointKind, JointOffset};
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_ir::CadIr;

use crate::loss::SolidcraftLossCode;
use crate::SolidcraftCodec;

/// A leaf that the design places twice, with a pin placed inside the leaf, and
/// one revolute joint from the pin, with `limits`.
fn pinned_leaves(limits: &serde_json::Value) -> DecodeResult {
    let snap = json!({"type": "point", "point": [0.0, 0.0, 0.0]});
    let document = json!({
        "format": "solidcraft/57", "name": "Leaves", "units": "mm", "params": [], "features": [],
        "components": [
            {"id": 1, "name": "Leaf", "parent": 0},
            {"id": 5, "name": "Pin", "parent": 1}
        ],
        "occurrences": [
            {"id": 2, "component": 1, "parent": 0, "name": "Leaf:1"},
            {"id": 3, "component": 1, "parent": 0, "name": "Leaf:2"},
            {"id": 6, "component": 5, "parent": 1, "name": "Pin:1"},
            {"id": 7, "component": 5, "parent": 9, "name": "Pin:2"}
        ],
        "assembly": {"joints": [
            {"id": 1, "name": "Hinge", "kind": "revolute", "values": [0.0], "limits": limits,
             "a": {"occurrence": 6, "snap": snap}, "b": {"occurrence": 3, "snap": snap}}
        ]}
    });
    SolidcraftCodec
        .decode(
            &mut Cursor::new(serde_json::to_vec(&document).unwrap()),
            &DecodeOptions::default(),
        )
        .unwrap()
}

fn charges(result: &DecodeResult, code: SolidcraftLossCode) -> usize {
    cadmpeg_test_support::losses::charged_kind(&result.report().losses, &code.kind()).len()
}

/// The first joint of a document.
fn first_joint(ir: &CadIr) -> &Joint {
    ir.design
        .features
        .iter()
        .find_map(|feature| match &feature.definition.operation {
            FeatureOperation::Joint(joint) => Some(joint.as_ref()),
            _ => None,
        })
        .expect("a joint")
}

#[test]
fn a_joint_inside_a_repeated_component_is_stated_on_the_first_placement() {
    let result = pinned_leaves(&json!([null]));
    let joint = first_joint(result.ir());
    let paths = joint.connectors.each_ref().map(|connector| {
        let (path, _) = connector.component_frame().expect("a component frame");
        path.expect("a path").clone()
    });
    let occurrence =
        |key: &str| OccurrenceId::mint(format!("solidcraft:design:occurrence#{key}")).unwrap();
    assert_eq!(
        paths,
        [
            [occurrence("2"), occurrence("6")].into_iter().collect(),
            [occurrence("3")].into_iter().collect()
        ]
    );
    assert_eq!(
        charges(&result, SolidcraftLossCode::AssemblyJointCopyAssumed),
        1
    );
}

#[test]
fn an_occurrence_inside_an_unknown_component_is_not_placed() {
    let result = pinned_leaves(&json!([null]));
    let ids: Vec<_> = result
        .ir()
        .model
        .occurrences
        .iter()
        .map(|occurrence| occurrence.id.as_str())
        .collect();
    assert_eq!(
        ids,
        [
            "solidcraft:design:occurrence#2",
            "solidcraft:design:occurrence#3",
            "solidcraft:design:occurrence#6"
        ]
    );
    assert_eq!(
        charges(&result, SolidcraftLossCode::AssemblyOccurrenceUnplaced),
        1
    );
}

#[test]
fn a_joint_limit_that_is_no_range_is_charged() {
    for (limits, stated, charged) in [
        (json!([null]), 0, 0),
        (json!([[-1.0, 1.0]]), 1, 0),
        (json!([[1.0, -1.0]]), 0, 1),
        (json!([[1.0]]), 0, 1),
    ] {
        let result = pinned_leaves(&limits);
        let JointKind::Motion { limits: found, .. } = &first_joint(result.ir()).kind else {
            panic!("a motion joint")
        };
        assert_eq!(found.len(), stated, "{limits}");
        assert_eq!(
            charges(&result, SolidcraftLossCode::AssemblyJointLimitsUnread),
            charged,
            "{limits}"
        );
    }
}

/// A joint record moves `a` by `offset_xy`, and `b` by `offset` and `angle`.
/// The neutral offset is that of `b` from `a`, so it keeps the two values of
/// `b` where the z axes oppose and reverses them where the axes agree.
#[test]
fn the_offset_of_a_joint_is_that_of_its_second_frame_from_the_first() {
    for (flip, z, angle) in [(false, 10.0, 0.5), (true, -10.0, -0.5)] {
        let snap = json!({"type": "point", "point": [0.0, 0.0, 0.0]});
        let document = json!({
            "format": "solidcraft/57", "name": "Pair", "units": "mm", "params": [], "features": [],
            "components": [{"id": 1, "name": "Part", "parent": 0}],
            "occurrences": [
                {"id": 2, "component": 1, "parent": 0},
                {"id": 3, "component": 1, "parent": 0}
            ],
            "assembly": {"joints": [
                {"id": 1, "name": "Fixed", "kind": "rigid", "flip": flip,
                 "offset_xy": [1.0, 2.0], "offset": 10.0, "angle": 0.5,
                 "a": {"occurrence": 2, "snap": snap}, "b": {"occurrence": 3, "snap": snap}}
            ]}
        });
        let result = SolidcraftCodec
            .decode(
                &mut Cursor::new(serde_json::to_vec(&document).unwrap()),
                &DecodeOptions::default(),
            )
            .unwrap();
        let JointKind::Motion { offset, .. } = &first_joint(result.ir()).kind else {
            panic!("a motion joint")
        };
        let length = |value| Some(Dimension::Literal(Length::new(value).unwrap()));
        assert_eq!(
            offset,
            &JointOffset {
                x: length(1.0),
                y: length(2.0),
                z: length(z),
                angle: Some(Dimension::Literal(Angle::new(angle).unwrap())),
            },
            "flip {flip}"
        );
    }
}
