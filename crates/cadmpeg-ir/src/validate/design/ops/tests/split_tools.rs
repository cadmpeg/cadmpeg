// SPDX-License-Identifier: Apache-2.0
//! The tools of a `ByTools` split.

use super::{
    assert_finding, assert_no_finding_containing, entity, feature, named, pick, split_by_tools,
    with,
};
use crate::design::feature::FeatureOperation;
use crate::design::names::NameKind;
use crate::design::ops::body::{SplitMode, SplitTool};
use crate::design::selection::{PickTarget, Picked};

fn split_by(tools: Vec<Picked>) -> FeatureOperation {
    let FeatureOperation::Split(mut split) =
        split_by_tools(Some(named(vec![entity(NameKind::Body, 1)])))
    else {
        unreachable!("split_by_tools builds a split");
    };
    if let SplitMode::ByTools {
        tools: SplitTool::Geometry { tools: picks, .. },
        ..
    } = &mut split.mode
    {
        *picks = named(tools);
    }
    FeatureOperation::Split(split)
}

#[test]
fn a_geometry_split_tool_is_not_one_datum_pick_alone() {
    let message = "SplitTool::Geometry picks one datum or principal entity alone";
    let datum = || {
        pick(PickTarget::Datum {
            feature: feature("plane"),
            part: None,
        })
    };
    assert_finding(&with(split_by(vec![datum()])), message);
    assert_no_finding_containing(
        &with(split_by(vec![datum(), entity(NameKind::Face, 2)])),
        message,
    );
    assert_no_finding_containing(&with(split_by(vec![entity(NameKind::Face, 2)])), message);
}

#[test]
fn split_body_path_requires_sketch_and_curve() {
    use super::{design_findings, fixture, id, profile_sketch, sketch_entity, sketch_id};
    use crate::design::container::Container;
    use crate::design::feature::OperationFamily;
    use crate::design::ops::sketch::PlanarCurve;
    use crate::design::refs::Member;

    let mut ir = with(split_by(vec![
        pick(PickTarget::Sketch(sketch_id("missing"))),
        pick(PickTarget::SketchEntity(id("sketch-entity", "missing"))),
    ]));
    let findings = design_findings(&ir);
    assert_eq!(
        findings
            .iter()
            .filter(|finding| finding.message.contains("a sketch that does not exist"))
            .count(),
        1
    );
    assert!(findings.iter().any(|finding| finding
        .message
        .contains("a sketch entity that does not exist")));

    let mut owner = fixture::unresolved("sketch-owner", OperationFamily::Sketch);
    owner.definition.operation = FeatureOperation::Sketch(sketch_id("profile"));
    ir.design.features.push(owner);
    ir.design.sketches.push(crate::design::ops::sketch::Sketch {
        owner: feature("sketch-owner"),
        ..profile_sketch()
    });
    ir.design.sketch_entities.push(sketch_entity(
        "line",
        PlanarCurve::Line {
            start: super::point(0.0, 0.0),
            end: super::point(1.0, 0.0),
        },
        Vec::new(),
    ));
    ir.design.features[0].definition.operation = split_by(vec![
        pick(PickTarget::Sketch(sketch_id("profile"))),
        pick(PickTarget::SketchEntity(id("sketch-entity", "line"))),
    ]);
    let Container::Ordered { members, .. } = &mut ir.design.containers[0] else {
        unreachable!()
    };
    members.push(Member::Feature(feature("sketch-owner")));
    let message = "which does not depend-order before its anchor";
    assert_finding(&ir, message);
    let Container::Ordered { members, .. } = &mut ir.design.containers[0] else {
        unreachable!()
    };
    let owner = members.pop().unwrap();
    members.insert(0, owner);
    assert_no_finding_containing(&ir, message);
    assert_no_finding_containing(&ir, "that does not exist");
}
