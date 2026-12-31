// SPDX-License-Identifier: Apache-2.0
use super::{joint_trees, link_trees, JointTree};
use crate::design::construction::FrameAxis;
use crate::design::dimension::Dimension;
use crate::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use crate::design::ids::FeatureId;
use crate::design::ops::shared::{Joint, JointConnector, JointKind, JointMotion, JointOffset};
use crate::design::selection::Anchor;
use crate::document::CadIr;
use crate::ids::{ArticulationId, OccurrenceId, ProductDefinitionId};
use crate::physics::{Articulation, PhysicsTarget};
use crate::products::Occurrence;
use crate::transform::Transform;

const HINGE: JointMotion = JointMotion::Revolute { axis: FrameAxis::Z };

fn occurrence(key: &str) -> OccurrenceId {
    OccurrenceId::try_from(format!("test:model:occurrence#{key}").as_str()).unwrap()
}

/// A document with a joint for each row: its key, the components of its
/// connectors, and its motion. An empty key is the world.
fn document(rows: &[(&str, [&str; 2], JointMotion)]) -> CadIr {
    let mut ir = CadIr::empty();
    for (key, sides, motion) in rows {
        let connector = |side: &str| {
            let path = (!side.is_empty()).then(|| [occurrence(side)].into_iter().collect());
            JointConnector::on_component(path, Anchor::Current, Transform::identity())
        };
        let kind = JointKind::Motion {
            motion: motion.clone(),
            axes: None,
            offset: JointOffset::new(),
            limits: Vec::new(),
            drives: Vec::new(),
        };
        let joint = Joint::new(sides.map(connector), kind);
        ir.design.features.push(Feature::new(
            FeatureId::try_from(format!("test:design:feature#{key}").as_str()).unwrap(),
            FeatureDefinition::new(FeatureOperation::Joint(Box::new(joint))),
        ));
        for side in sides.iter().filter(|side| !side.is_empty()) {
            let id = occurrence(side);
            if ir.model.occurrences.iter().all(|placed| placed.id != id) {
                let part = ProductDefinitionId::try_from("test:model:definition#part").unwrap();
                ir.model.occurrences.push(Occurrence::new(id, part, None));
            }
        }
    }
    ir
}

fn key(id: &str) -> &str {
    id.rsplit('#').next().unwrap()
}

/// The parent, the child, and the joint of each tree joint.
fn held<'a>(tree: &JointTree<'a>) -> Vec<(&'a str, &'a str, &'a str)> {
    tree.joints
        .iter()
        .map(|held| {
            (
                held.parent.map_or("", |parent| key(parent.as_str())),
                key(held.child.as_str()),
                key(held.feature.id.as_str()),
            )
        })
        .collect()
}

fn closing<'a>(tree: &JointTree<'a>) -> Vec<&'a str> {
    let ids = tree.closing.iter();
    ids.map(|feature| key(feature.id.as_str())).collect()
}

#[test]
fn a_chain_runs_from_the_world_whatever_the_order_of_the_connectors() {
    let ir = document(&[
        ("1", ["tool", "arm"], HINGE),
        ("2", ["arm", "base"], HINGE),
        ("3", ["base", ""], JointMotion::Rigid),
    ]);
    let trees = joint_trees(&ir);
    assert_eq!(trees.len(), 1);
    assert_eq!(
        held(&trees[0]),
        [
            ("", "base", "3"),
            ("base", "arm", "2"),
            ("arm", "tool", "1")
        ]
    );
    assert!(trees[0].joints.iter().all(|held| held.child_side == 0));
    assert!(closing(&trees[0]).is_empty());
}

#[test]
fn a_loop_opens_at_a_joint_that_moves_and_farthest_from_the_world() {
    let ir = document(&[
        ("1", ["", "ground"], JointMotion::Rigid),
        ("2", ["ground", "crank"], HINGE),
        ("3", ["crank", "coupler"], HINGE),
        ("4", ["coupler", "bracket"], HINGE),
        ("5", ["bracket", "rocker"], JointMotion::Rigid),
        ("6", ["ground", "rocker"], HINGE),
    ]);
    let trees = joint_trees(&ir);
    assert_eq!(trees.len(), 1);
    assert!(held(&trees[0]).contains(&("rocker", "bracket", "5")));
    assert_eq!(trees[0].joints.len(), 5);
    assert_eq!(closing(&trees[0]), ["4"]);
}

#[test]
fn one_joint_holds_connected_parts_to_the_world() {
    let ir = document(&[
        ("1", ["a", "b"], HINGE),
        ("2", ["", "a"], HINGE),
        ("3", ["", "b"], JointMotion::Rigid),
        ("4", ["", "c"], JointMotion::Rigid),
    ]);
    let trees = joint_trees(&ir);
    assert_eq!(held(&trees[0]), [("", "b", "3"), ("b", "a", "1")]);
    assert_eq!(closing(&trees[0]), ["2"]);
    assert_eq!(held(&trees[1]), [("", "c", "4")]);
}

#[test]
fn a_free_tree_starts_at_the_root_of_its_articulation_or_at_a_parent() {
    let mut ir = document(&[("1", ["c", "a"], HINGE), ("2", ["a", "b"], HINGE)]);
    let expected = [("c", "a", "1"), ("a", "b", "2")];
    assert_eq!(held(&joint_trees(&ir)[0]), expected);
    ir.model.articulations.push(Articulation {
        id: ArticulationId::try_from("test:model:articulation#0").unwrap(),
        root: PhysicsTarget::Occurrence {
            occurrence: occurrence("b"),
        }
        .into(),
        joint: None,
    });
    let expected = [("b", "a", "2"), ("a", "c", "1")];
    assert_eq!(held(&joint_trees(&ir)[0]), expected);
}

#[test]
fn a_suppressed_joint_and_a_joint_of_one_component_connect_nothing() {
    let mut ir = document(&[("1", ["a", "b"], HINGE), ("2", ["b", "b"], HINGE)]);
    ir.design.features[0].suppressed = Some(Dimension::Literal(true));
    assert!(joint_trees(&ir).is_empty());
}

#[test]
fn a_joint_that_a_parameter_suppresses_connects_nothing() {
    let mut ir = document(&[("1", ["a", "b"], HINGE)]);
    let id = ir.design.features[0].id.clone();
    crate::test_support::suppress_by_parameter(&mut ir, &id);
    assert!(joint_trees(&ir).is_empty());
}

fn joint(ir: &mut CadIr, index: usize) -> &mut Joint {
    match &mut ir.design.features[index].definition.operation {
        FeatureOperation::Joint(joint) => joint,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_joint_that_the_source_keeps_outside_leaves_its_loop_to_another() {
    let mut ir = document(&[
        ("1", ["", "a"], JointMotion::Rigid),
        ("2", ["a", "b"], HINGE),
        ("3", ["b", "c"], HINGE),
        ("4", ["a", "c"], HINGE),
    ]);
    joint(&mut ir, 1).outside_articulation = Some(true);
    let trees = joint_trees(&ir);
    let expected = [("", "a", "1"), ("a", "c", "4"), ("c", "b", "3")];
    assert_eq!(held(&trees[0]), expected);
    assert_eq!(closing(&trees[0]), ["2"]);
}

#[test]
fn a_joint_outside_the_articulation_holds_no_component_to_a_tree() {
    let mut ir = document(&[
        ("1", ["", "a"], JointMotion::Rigid),
        ("2", ["a", "b"], HINGE),
    ]);
    joint(&mut ir, 1).outside_articulation = Some(true);
    let trees = joint_trees(&ir);
    let bases: Vec<_> = trees.iter().map(|tree| key(tree.base.as_str())).collect();
    assert_eq!(bases, ["a", "b"]);
    assert_eq!(closing(&trees[0]), ["2"]);
    assert!(trees[1].joints.is_empty() && trees[1].closing.is_empty());
}

#[test]
fn a_joint_with_a_motion_of_its_first_frame_is_not_taken_from_its_second() {
    let slot = JointMotion::PinSlot {
        axis: FrameAxis::Z,
        slide: FrameAxis::X,
    };
    let base = ("1", ["", "a"], JointMotion::Rigid);
    let ir = document(&[base.clone(), ("2", ["a", "b"], slot.clone())]);
    assert_eq!(
        held(&joint_trees(&ir)[0]),
        [("", "a", "1"), ("a", "b", "2")]
    );
    let ir = document(&[base, ("2", ["b", "a"], slot)]);
    let trees = joint_trees(&ir);
    assert_eq!(held(&trees[0]), [("", "a", "1")]);
    assert_eq!(closing(&trees[1]), ["2"]);
}

#[test]
fn a_link_is_held_from_either_side_of_a_joint() {
    let slot = JointMotion::PinSlot {
        axis: FrameAxis::Z,
        slide: FrameAxis::X,
    };
    let ir = document(&[
        ("1", ["", "a"], JointMotion::Rigid),
        ("2", ["b", "a"], slot),
        ("3", ["b", "c"], HINGE),
    ]);
    let trees = link_trees(&ir, |_| true);
    assert_eq!(trees.len(), 1);
    let expected = [("", "a", "1"), ("a", "b", "2"), ("b", "c", "3")];
    assert_eq!(held(&trees[0]), expected);
    assert_eq!(trees[0].joints[1].child_side, 0);
}

#[test]
fn a_joint_outside_the_articulation_holds_a_link_that_no_other_joint_holds() {
    let mut ir = document(&[
        ("1", ["", "a"], JointMotion::Rigid),
        ("2", ["a", "b"], HINGE),
        ("3", ["c", "b"], HINGE),
        ("4", ["", "d"], HINGE),
        ("5", ["a", "d"], HINGE),
        ("6", ["", "e"], HINGE),
    ]);
    for index in [1, 4, 5] {
        joint(&mut ir, index).outside_articulation = Some(true);
    }
    let trees = link_trees(&ir, |_| true);
    let all: Vec<_> = trees.iter().map(held).collect();
    let first = vec![("", "a", "1"), ("a", "b", "2"), ("b", "c", "3")];
    assert_eq!(all, [first, vec![("", "d", "4")], vec![("", "e", "6")]]);
    assert_eq!(closing(&trees[0]), ["5"]);
}

#[test]
fn a_joint_that_is_not_read_holds_no_link() {
    let ir = document(&[
        ("1", ["", "a"], JointMotion::Rigid),
        ("2", ["a", "b"], JointMotion::Ball),
        ("3", ["a", "b"], HINGE),
    ]);
    let trees = link_trees(&ir, |feature| key(feature.id.as_str()) != "2");
    assert_eq!(held(&trees[0]), [("", "a", "1"), ("a", "b", "3")]);
    assert_eq!(closing(&trees[0]), ["2"]);
}
