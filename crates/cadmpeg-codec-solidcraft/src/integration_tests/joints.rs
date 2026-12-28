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
        (json!([[1.0, -1.0]]), 1, 0),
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

#[test]
fn the_offset_of_a_joint_is_that_of_its_second_frame_from_the_first() {
    for flip in [false, true] {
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
                z: length(10.0),
                angle: Some(Dimension::Literal(Angle::new(0.5).unwrap())),
                ..JointOffset::new()
            },
            "flip {flip}"
        );
    }
}

#[test]
fn construction_axis_two_planes_decodes_and_resolves_axis_snap_joints() {
    use cadmpeg_ir::design::ops::datum::DatumElement;
    use cadmpeg_ir::design::ops::shared::Alignment;

    let make_axis = |id: u64, name: &str, component: u64, x_offset: &str| {
        json!({
            "id": id,
            "name": name,
            "component": component,
            "suppressed": false,
            "type": "construction_axis",
            "def": {
                "type": "two_planes",
                "a": {
                    "type": "plane",
                    "plane": {"type": "placed", "origin": [x_offset, "0 mm", "0 mm"], "x_dir": [0.0, 1.0, 0.0], "y_dir": [0.0, 0.0, 1.0]}
                },
                "b": {
                    "type": "plane",
                    "plane": {"type": "placed", "origin": ["0 mm", "10 mm", "0 mm"], "x_dir": [-1.0, 0.0, 0.0], "y_dir": [0.0, 0.0, 1.0]}
                }
            }
        })
    };
    let document = json!({
        "format": "solidcraft/87",
        "name": "Hinges",
        "units": "mm",
        "params": [{"name": "w", "expr": "40 mm", "unit": "mm", "model": false}],
        "features": [
            make_axis(10, "HingeSeat", 1, "w / 2"),
            make_axis(11, "HingePin", 2, "w / 2"),
            {
                "id": 12,
                "name": "Parallel",
                "component": 1,
                "suppressed": false,
                "type": "construction_axis",
                "def": {
                    "type": "two_planes",
                    "a": {"type": "plane", "plane": {"type": "origin", "name": "XY"}},
                    "b": {"type": "plane", "plane": {"type": "offset", "base": {"type": "origin", "name": "XY"}, "distance": "5 mm"}}
                }
            }
        ],
        "components": [
            {"id": 1, "name": "Frame", "parent": 0},
            {"id": 2, "name": "Door", "parent": 0}
        ],
        "occurrences": [
            {"id": 100, "component": 1, "parent": 0},
            {"id": 200, "component": 2, "parent": 0}
        ],
        "assembly": {"joints": [
            {
                "id": 1, "name": "ById", "kind": "revolute", "flip": false,
                "values": [0.0], "limits": [[0.0, 1.5]],
                "a": {"occurrence": 100, "snap": {"type": "axis", "axis": {"type": "construction", "feature": 10}, "x": [0.0, -1.0, 0.0]}},
                "b": {"occurrence": 200, "snap": {"type": "axis", "axis": {"type": "construction", "feature": 11}, "x": [0.0, -1.0, 0.0]}}
            },
            {
                "id": 2, "name": "ByNameFlipped", "kind": "revolute", "flip": true,
                "values": [0.0], "limits": [null],
                "a": {"occurrence": 100, "snap": {"type": "axis", "axis": {"type": "construction", "name": "HingeSeat"}, "x": [0.0, -1.0, 0.0]}},
                "b": {"occurrence": 200, "snap": {"type": "axis", "axis": {"type": "construction", "name": "HingePin"}, "x": [0.0, -1.0, 0.0]}}
            },
            {
                "id": 3, "name": "CrossComponent", "kind": "revolute",
                "values": [0.0], "limits": [null],
                "a": {"occurrence": 100, "snap": {"type": "axis", "axis": {"type": "construction", "feature": 11}, "x": [0.0, -1.0, 0.0]}},
                "b": {"occurrence": 200, "snap": {"type": "axis", "axis": {"type": "construction", "feature": 11}, "x": [0.0, -1.0, 0.0]}}
            }
        ]}
    });
    let result = SolidcraftCodec
        .decode(
            &mut Cursor::new(serde_json::to_vec(&document).unwrap()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let report = cadmpeg_check::validate::validate_neutral_with_source_fidelity(
        result.ir(),
        result.source_fidelity(),
    )
    .unwrap();
    assert!(report.is_ok(), "{:?}", report.findings);

    let axis_feature = result
        .ir()
        .design
        .features
        .iter()
        .find(|f| f.id.as_str().ends_with("#10"))
        .unwrap();
    let FeatureOperation::Datum(datum) = &axis_feature.definition.operation else {
        panic!("expected datum axis");
    };
    let DatumElement::Axis(axis) = &datum.element else {
        panic!("expected DatumElement::Axis");
    };
    let resolved = axis.resolved.as_ref().unwrap();
    assert!((resolved.origin.get().x - 20.0).abs() < 1e-9);
    assert!((resolved.origin.get().y - 10.0).abs() < 1e-9);
    assert!((resolved.origin.get().z - 0.0).abs() < 1e-9);
    assert!((resolved.direction.as_raw().z.abs() - 1.0).abs() < 1e-9);

    // Parallel-plane axis stays native.
    assert_eq!(charges(&result, SolidcraftLossCode::HistoryUndecoded), 1);

    // First two joints resolve with datum-to-datum flip semantics; cross-component is refused.
    let joints: Vec<_> = result
        .ir()
        .design
        .features
        .iter()
        .filter_map(|f| match &f.definition.operation {
            FeatureOperation::Joint(joint) => Some((f.name.as_deref(), joint.as_ref())),
            _ => None,
        })
        .collect();
    assert_eq!(joints.len(), 2);
    assert_eq!(joints[0].1.alignment, Some(Alignment::Aligned));
    assert_eq!(joints[1].1.alignment, Some(Alignment::Opposed));
    assert_eq!(
        charges(&result, SolidcraftLossCode::AssemblyJointUnresolved),
        1
    );
}

#[test]
fn malformed_non_array_joint_limits_charge_limits_unread() {
    let result = pinned_leaves(&json!({"min": 0.0, "max": 1.0}));
    assert_eq!(
        charges(&result, SolidcraftLossCode::AssemblyJointLimitsUnread),
        1,
        "{:?}",
        result.report().losses
    );
    assert!(result
        .source_fidelity()
        .unrepresented()
        .contains(&cadmpeg_core::decode::ArenaClass::Design));
}

#[test]
fn inverted_and_extra_joint_limits_charge_losses() {
    let inverted = pinned_leaves(&json!([[1.0, -0.5]]));
    assert_eq!(
        charges(&inverted, SolidcraftLossCode::AssemblyJointLimitsReordered),
        1,
        "{:?}",
        inverted.report().losses
    );
    let JointKind::Motion { limits, .. } = &first_joint(inverted.ir()).kind else {
        panic!("a motion")
    };
    assert_eq!(limits.len(), 1);

    let extra = pinned_leaves(&json!([null, [0.0, 1.0]]));
    assert_eq!(
        charges(&extra, SolidcraftLossCode::AssemblyJointLimitsUnread),
        1,
        "{:?}",
        extra.report().losses
    );

    let snap = json!({"type": "point", "point": [0.0, 0.0, 0.0]});
    let rigid_doc = json!({
        "format": "solidcraft/57", "name": "Rigid", "units": "mm", "params": [], "features": [],
        "components": [{"id": 1, "name": "Part", "parent": 0}],
        "occurrences": [{"id": 1, "component": 1, "parent": 0}, {"id": 2, "component": 1, "parent": 0}],
        "assembly": {"joints": [
            {"id": 1, "name": "Lock", "kind": "rigid", "limits": [[0.0, 1.0]],
             "a": {"occurrence": 1, "snap": snap}, "b": {"occurrence": 2, "snap": snap}}
        ]}
    });
    let rigid = SolidcraftCodec
        .decode(
            &mut Cursor::new(serde_json::to_vec(&rigid_doc).unwrap()),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert_eq!(
        charges(&rigid, SolidcraftLossCode::AssemblyJointLimitsUnread),
        1,
        "{:?}",
        rigid.report().losses
    );
}
