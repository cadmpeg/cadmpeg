// SPDX-License-Identifier: Apache-2.0
//! Part 10, generators (§6.3): the container and generator of a pattern's
//! members, and the template inputs a member picks.

use std::collections::BTreeMap;

use cadmpeg_ir::test_support::design::id;

use super::super::super::fixture::{assert_finding, design_findings};
use super::{entity, extrude, feature, linear, named, pattern_of, profile_sketch, with};
use cadmpeg_ir::design::construction::Construction;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::names::{InstanceIndex, NameKind};
use cadmpeg_ir::design::ops::body::{PatternInstances, TemplateInput, TemplateInstance};
use cadmpeg_ir::design::ops::sketch::{Sketch, SketchPlane};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::{PickTarget, Picked};

#[test]
fn pattern_members_belong_to_its_container_and_to_one_generator() {
    use cadmpeg_ir::design::container::UnorderedKind;
    use cadmpeg_ir::design::ops::body::PatternMember;
    let members_of = |seed: &str| {
        let FeatureOperation::Pattern(mut pattern) = pattern_of(seed, linear(None, 3), Vec::new())
        else {
            panic!("unexpected branch")
        };
        pattern.instances = PatternInstances::Members(vec![PatternMember {
            features: vec![feature("copy")],
            ..PatternMember::new(InstanceIndex(vec![1]))
        }]);
        FeatureOperation::Pattern(pattern)
    };
    let mut ir = cadmpeg_ir::test_support::design::document();
    ir.design.containers[0] = Container::Unordered {
        name: None,
        id: id("container", "timeline"),
        kind: UnorderedKind::Group,
        members: [
            Member::Feature(feature("extrude")),
            Member::Feature(feature("fillet")),
        ]
        .into_iter()
        .collect(),
    };
    ir.design.features[0].definition.operation = members_of("fillet");
    ir.design
        .features
        .push(cadmpeg_ir::test_support::design::unresolved(
            "copy",
            OperationFamily::Fillet,
        ));
    assert_finding(&ir, "design.pattern-member-outside-pattern-container");
    let Container::Unordered { members, .. } = &mut ir.design.containers[0] else {
        panic!("unexpected branch")
    };
    members.insert(Member::Feature(feature("copy")));
    assert!(!design_findings(&ir).iter().any(|f| {
        f.rule.as_str() == "design.pattern-member-outside-pattern-container"
            || f.rule.as_str() == "design.member-listed-several-generators"
    }));
    ir.design.features[1].definition.operation = members_of("extrude");
    assert_finding(&ir, "design.member-listed-several-generators");
}

#[test]
fn a_template_input_pick_names_an_input_of_its_instance() {
    let instance = TemplateInstance {
        inputs: vec![TemplateInput::new(named(vec![entity(NameKind::Face, 1)]))],
        members: vec![feature("fillet")],
        ..TemplateInstance::new(cadmpeg_ir::design::ops::body::Template::new())
    };
    let mut ir = with(FeatureOperation::TemplateInstance(Box::new(instance)));
    let input = |input| {
        let mut picking = extrude();
        picking.profile = named(vec![Picked::new(PickTarget::TemplateInput {
            instance: feature("extrude"),
            input,
        })]);
        FeatureOperation::Extrude(Box::new(picking))
    };
    ir.design.features[1].definition.operation = input(0);
    assert!(!design_findings(&ir)
        .iter()
        .any(|f| f.rule.as_str() == "design.member-listed-several-generators"));
    ir.design.features[1].definition.operation = input(1);
    assert_finding(&ir, "design.templateinput-picks-input-no-input-instance");

    let plane = |input| {
        SketchPlane::Placed(Box::new(Construction {
            inputs: vec![cadmpeg_ir::design::construction::ConstructionInput {
                reference: Some(cadmpeg_ir::design::construction::InputReference::Picks(
                    named(vec![Picked::new(PickTarget::TemplateInput {
                        instance: feature("extrude"),
                        input,
                    })]),
                )),
                ..cadmpeg_ir::design::construction::ConstructionInput::new()
            }],
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved: None,
            resolved_in: BTreeMap::new(),
        }))
    };
    ir.design.features[1].definition.operation = input(0);
    ir.design.sketches.push(Sketch {
        owner: ir.design.features[1].id.clone(),
        plane: plane(0),
        ..profile_sketch()
    });
    assert!(!design_findings(&ir)
        .iter()
        .any(|f| f.rule.as_str() == "design.member-listed-several-generators"));
    ir.design.sketches[0].plane = plane(1);
    assert_finding(&ir, "design.templateinput-picks-input-no-input-instance");
}
