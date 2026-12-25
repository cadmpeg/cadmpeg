// SPDX-License-Identifier: Apache-2.0

use cadmpeg_test_support::design::push_defining_point;
use cadmpeg_test_support::ids::mint;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::configuration::{DesignConfiguration, FeatureStateOverride, Overrides};
use cadmpeg_ir::design::construction::Construction;
use cadmpeg_ir::design::container::{Container, Rollback, UnorderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::{ConfigurationId, ContainerId};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, DistanceAxis, EntityRole, Operand as DesignOperand, Planar, PlanarCurve,
    SketchLoop, SketchRelation,
};
use cadmpeg_ir::design::ops::swept::ExtrudeDirection;
use cadmpeg_ir::design::options::{Boolean, BooleanOp, LoopNesting, Targets};
use cadmpeg_ir::design::parameter::ParameterDefinition;
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::selection::{
    BoundaryUse, Members, PickTarget, Picked, Picks, SketchRegion,
};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::{Length, PositiveLength};
use cadmpeg_ir::units::UnitVector3;
use cadmpeg_ir::CadIr;

use super::super::extrude::Extrusion;
use super::super::sketch::{Curve, Operand};
use super::{sketch, Feature, Plan};
use cadmpeg_test_support::design::{
    self, cube_with_constrained_sketches, cube_with_extrusion, cube_with_sketches, entity_id, line,
    point, sketch_id,
};

fn extrusions(plan: &Plan<'_>) -> Vec<Extrusion> {
    plan.features
        .iter()
        .filter_map(|feature| match feature {
            Feature::Extrusion(extrusion) => Some(extrusion.clone()),
            Feature::Sketch(_) => None,
        })
        .collect()
}

fn names(plan: &Plan<'_>) -> Vec<String> {
    plan.features
        .iter()
        .map(|feature| match feature {
            Feature::Extrusion(extrusion) => extrusion.name.clone(),
            Feature::Sketch(sketch) => sketch.name.clone(),
        })
        .collect()
}

/// The messages of the plan's losses, by code.
fn losses(ir: &CadIr) -> Vec<(String, String)> {
    Plan::of(ir)
        .losses(ir)
        .into_iter()
        .map(|loss| (loss.code.local_code().to_owned(), loss.message))
        .collect()
}

/// The codes of the losses that name `record`.
fn codes_naming(ir: &CadIr, record: &str) -> Vec<String> {
    losses(ir)
        .into_iter()
        .filter(|(_, message)| message.contains(record))
        .map(|(code, _)| code)
        .collect()
}

/// The plan writes the sketches of `ir`, leaves out its extrusion `Boss` and
/// says why.
#[track_caller]
fn assert_boss_left_out_because(ir: &CadIr, reason: &str) {
    let plan = Plan::of(ir);
    assert!(extrusions(&plan).is_empty());
    assert_eq!(
        plan.features.len(),
        ir.design.sketches.len(),
        "sketches stay native"
    );
    let named = losses(ir)
        .into_iter()
        .find(|(code, _)| code == "writer.features-omitted")
        .expect("the extrusion is named")
        .1;
    let expected = format!("synthetic:test:feature#Boss ({reason})");
    assert!(named.contains(&expected), "{expected} in {named}");
}

#[test]
fn a_sketch_and_its_extrusion_plan_the_same_through_json() {
    let ir = cube_with_extrusion();
    let saved = CadIr::from_json(&ir.to_canonical_json().expect("JSON")).expect("CADIR");
    let (direct, saved) = (Plan::of(&ir), Plan::of(&saved));
    assert_eq!(direct.features, saved.features);
    assert_eq!(direct.losses(&ir), saved.losses(&ir));
    let [boss] = extrusions(&direct).try_into().expect("one extrusion");
    assert!((boss.depth - 0.01).abs() < 1.0e-15);
    assert!(!boss.reversed);
    assert!(!direct.stale);
}

#[test]
fn an_extrusion_with_unread_operands_is_left_out() {
    let mut ir = cube_with_extrusion();
    design::feature(&mut ir, "Boss").unstated = Some(cadmpeg_ir::topology::Unstated::Members);
    assert_boss_left_out_because(&ir, "it has unread operands");
}

/// A native tree holds the sketch an extrusion takes directly before it.
#[test]
fn the_extruded_sketch_stands_directly_before_its_extrusion() {
    let ir = cube_with_extrusion();
    let plan = Plan::of(&ir);
    assert_eq!(names(&plan), ["Arcs", "Rectangle", "Boss"]);
    let [boss] = extrusions(&plan).try_into().expect("one extrusion");
    assert_eq!(boss.sketch_id, plan.features[1].id());
    assert_eq!(
        codes_naming(&ir, "synthetic:test:feature#Rectangle"),
        ["writer.feature-fields-omitted"]
    );
}

#[test]
fn a_design_the_tree_holds_whole_charges_only_what_it_restates() {
    let ir = cube_with_constrained_sketches();
    assert!(losses(&ir).is_empty(), "{:?}", losses(&ir));
}

#[test]
fn an_extrusion_before_its_sketch_is_left_out() {
    let mut ir = cube_with_extrusion();
    design::members(&mut ir).rotate_right(1);
    ir.design.scopes[0].current[0].at = cadmpeg_ir::design::refs::Position::After(
        design::members(&mut ir).last().expect("a member").clone(),
    );
    assert_boss_left_out_because(
        &ir,
        "the tree does not write sketch synthetic:test:sketch#Rectangle before it",
    );
}

#[test]
fn a_suppressed_extrusion_is_left_out() {
    let mut ir = cube_with_extrusion();
    design::feature(&mut ir, "Boss").suppressed = Some(Dimension::Literal(true));
    assert_boss_left_out_because(&ir, "it is suppressed");
}

#[test]
fn an_extrusion_after_the_rollback_bar_is_left_out() {
    let mut ir = cube_with_extrusion();
    let boss = design::members(&mut ir)[2].clone();
    let Container::Ordered { rollback, .. } = &mut ir.design.containers[0] else {
        panic!("the timeline is ordered");
    };
    *rollback = Some(Rollback::Before(boss));
    assert_boss_left_out_because(&ir, "it lies after the rollback bar");
}

#[test]
fn a_second_feature_of_the_body_leaves_the_extrusion_out() {
    for op in [BooleanOp::Join, BooleanOp::Cut] {
        let boolean = Boolean::Apply {
            op,
            targets: Some(Targets::All),
        };
        let mut ir = cube_with_extrusion();
        design::push_extrusion(&mut ir, "Second", "Arcs", boolean, 2.0);
        assert_boss_left_out_because(
            &ir,
            "feature synthetic:test:feature#Second also makes the part's body, and the tree \
             writes one extrusion as the whole of it",
        );
    }
}

#[test]
fn an_extrusion_whose_result_the_design_does_not_state_is_written_stale() {
    let mut ir = cube_with_extrusion();
    ir.design.scopes[0].current.clear();
    let plan = Plan::of(&ir);
    assert_eq!(extrusions(&plan).len(), 1);
    assert!(plan.stale);
    assert_eq!(
        codes_naming(&ir, "synthetic:test:feature#Boss"),
        ["evaluation.missing"]
    );
}

/// The state of a root with an unstated rollback is the state after the
/// extrusion in its child container.
#[test]
fn an_extrusion_in_a_nested_container_with_an_unstated_rollback_is_written_stale() {
    let mut ir = cube_with_extrusion();
    let inner = ContainerId::mint("synthetic:test:container#inner").expect("an id");
    let mut child = ir.design.containers[0].clone();
    let Container::Ordered { id, .. } = &mut child else {
        panic!("the timeline is ordered");
    };
    *id = inner.clone();
    let Container::Ordered {
        id,
        members,
        rollback,
        ..
    } = &mut ir.design.containers[0]
    else {
        panic!("the timeline is ordered");
    };
    *members = vec![Member::Container(inner)];
    *rollback = None;
    ir.design.scopes[0].current[0].at = Position::After(Member::Container(id.clone()));
    ir.design.containers.push(child);
    let plan = Plan::of(&ir);
    assert_eq!(extrusions(&plan).len(), 1);
    assert!(plan.stale);
    assert_eq!(
        codes_naming(&ir, "synthetic:test:feature#Boss"),
        ["evaluation.missing"]
    );
}

#[test]
fn an_extrusion_before_the_stated_state_of_the_body_is_left_out() {
    let mut ir = cube_with_extrusion();
    let first = design::members(&mut ir)[0].clone();
    ir.design.scopes[0].current[0].at = cadmpeg_ir::design::refs::Position::After(first);
    let body = ir.geometry.bodies[0].id.clone();
    assert_boss_left_out_because(
        &ir,
        &format!("the design does not state body {body} as the state after it"),
    );
}

#[test]
fn an_extrusion_of_a_body_no_feature_produces_is_left_out() {
    let mut ir = cube_with_extrusion();
    let body = ir.geometry.bodies[0].id.clone();
    ir.design.scopes[0].unproduced.insert(body.clone());
    assert_boss_left_out_because(&ir, &format!("body {body} is no solid that it makes"));
}

#[test]
fn an_extrusion_into_no_stated_new_body_is_left_out() {
    let mut ir = cube_with_extrusion();
    design::extrude(&mut ir, "Boss").output.boolean = None;
    assert_boss_left_out_because(&ir, "it does not make a new solid body");
}

#[test]
fn an_extrusion_of_an_unread_profile_is_left_out() {
    let mut ir = cube_with_extrusion();
    design::extrude(&mut ir, "Boss").profile.picks = Picks::Unread;
    assert_boss_left_out_because(&ir, "it names no profile");
}

/// An unstated reversal or direction is the profile normal, and a span
/// against it, a reversal and a negative depth each turn it over
/// (cadir-v11.md section 3.4).
#[test]
fn the_direction_follows_the_span_the_reversal_and_the_depth_sign() {
    let along = |reversed| Some(ExtrudeDirection::ProfileNormal { reversed });
    let fixed = |z| {
        Some(ExtrudeDirection::Along {
            direction: Box::new(Construction::new(
                Vec::new(),
                UnitVector3::new(Vector3::new(0.0, 0.0, z)),
            )),
            lengths_along_normal: None,
        })
    };
    let amount = |value| {
        Box::new(Limit::Amount(Dimension::Literal(
            Length::new(value).expect("a length"),
        )))
    };
    let forward = |value| Span::Between {
        start: Box::new(Limit::AtOrigin),
        end: amount(value),
    };
    let backward = |value| Span::Between {
        start: amount(value),
        end: Box::new(Limit::AtOrigin),
    };
    for (direction, span, reversed) in [
        (None, forward(10.0), false),
        (along(None), forward(10.0), false),
        (along(Some(Dimension::Literal(true))), forward(10.0), true),
        (along(None), backward(10.0), true),
        (along(None), forward(-10.0), true),
        (along(Some(Dimension::Literal(true))), backward(10.0), false),
        (fixed(1.0), forward(10.0), false),
        (fixed(-1.0), forward(10.0), true),
    ] {
        let mut ir = cube_with_extrusion();
        let extrude = design::extrude(&mut ir, "Boss");
        extrude.direction = direction;
        extrude.span = Some(span);
        let plan = Plan::of(&ir);
        let [boss] = extrusions(&plan).try_into().expect("one extrusion");
        assert_eq!(boss.reversed, reversed, "{:?}", ir.design.features);
        assert!((boss.depth - 0.01).abs() < 1.0e-15);
    }
}

fn region(sketch: &str, entities: &[&str]) -> Picked {
    picked(PickTarget::SketchRegion {
        sketch: sketch_id(sketch),
        region: SketchRegion {
            outer: entities
                .iter()
                .map(|key| BoundaryUse::whole(entity_id(key)))
                .collect(),
            holes: Vec::new(),
        },
    })
}

fn picked(target: PickTarget) -> Picked {
    Picked::new(target)
}

/// Regions that are all of a sketch's regions are the whole sketch; part of
/// them is not.
#[test]
fn the_regions_of_a_whole_sketch_extrude_as_the_sketch() {
    let mut single = cube_with_extrusion();
    design::extrude(&mut single, "Boss").loops = Some(LoopNesting::EveryLevel);
    assert_eq!(extrusions(&Plan::of(&single)).len(), 1);
    single.design.sketch_entities.push(design::entity(
        &sketch_id("Rectangle"),
        "hole",
        design::circle([5.0, 5.0], 1.0),
    ));
    assert_boss_left_out_because(
        &single,
        "the profile's loop nesting is not established as alternating",
    );
    let disc = ["Arcs-0", "Arcs-1", "Arcs-2"];
    let arcs = |picks| {
        let mut ir = cube_with_sketches(10.0, 10.0);
        design::push_extrusion(&mut ir, "Boss", "Arcs", Boolean::NewBody, 2.0);
        design::extrude(&mut ir, "Boss").profile.picks =
            Picks::Named(Members::new(picks).expect("picks"));
        ir
    };
    let whole = arcs(vec![region("Arcs", &disc), region("Arcs", &["Arcs-3"])]);
    assert_eq!(extrusions(&Plan::of(&whole)).len(), 1);
    let indexed = |outer| {
        picked(PickTarget::SketchLoopRegion {
            sketch: sketch_id("Arcs"),
            outer,
            holes: vec![],
        })
    };
    let mut by_loop = arcs(vec![indexed(1), indexed(0)]);
    let sketch = by_loop
        .design
        .sketches
        .iter_mut()
        .find(|s| s.id == sketch_id("Arcs"))
        .unwrap();
    sketch.loops = vec![
        SketchLoop::Boundary(vec![BoundaryUse::whole(entity_id("Arcs-3"))]),
        SketchLoop::Boundary(disc.map(|key| BoundaryUse::whole(entity_id(key))).into()),
    ];
    assert_eq!(extrusions(&Plan::of(&by_loop)).len(), 1);
    design::extrude(&mut by_loop, "Boss").profile.picks =
        Picks::Named(Members::new(vec![indexed(1)]).unwrap());
    assert_boss_left_out_because(&by_loop, "it extrudes a part of its sketch's regions");
    assert_boss_left_out_because(
        &arcs(vec![region("Arcs", &disc)]),
        "it extrudes a part of its sketch's regions",
    );

    let curve = |key: &&str| picked(PickTarget::SketchEntity(entity_id(key)));
    let all = [disc.as_slice(), &["Arcs-3"]].concat();
    let whole = arcs(all.iter().map(curve).collect());
    assert_eq!(extrusions(&Plan::of(&whole)).len(), 1);
    assert_boss_left_out_because(
        &arcs(disc.iter().map(curve).collect()),
        "it extrudes a part of its sketch's regions",
    );
}

/// A pick of another sketch or of a part of a region is not one of the
/// sketch's regions.
#[test]
fn a_profile_outside_the_regions_of_its_sketch_is_left_out() {
    let mut ir = cube_with_extrusion();
    let profile = |picks| Picks::Named(Members::new(picks).expect("picks"));
    design::extrude(&mut ir, "Boss").profile.picks = profile(vec![
        picked(PickTarget::Sketch(sketch_id("Rectangle"))),
        picked(PickTarget::Sketch(sketch_id("Arcs"))),
    ]);
    assert!(extrusions(&Plan::of(&ir)).is_empty());
    design::extrude(&mut ir, "Boss").profile.picks = profile(vec![picked(
        PickTarget::SketchEntity(entity_id("Rectangle-0")),
    )]);
    assert!(extrusions(&Plan::of(&ir)).is_empty());
}

#[test]
fn an_extrusion_of_open_curves_is_left_out() {
    let mut ir = cube_with_extrusion();
    ir.design
        .sketch_entities
        .retain(|entity| entity.id != entity_id("Rectangle-3"));
    assert_boss_left_out_because(
        &ir,
        "the curves of sketch synthetic:test:sketch#Rectangle are not closed chains that touch \
         nothing",
    );
}

/// A configuration of the root scope of `ir` that overrides nothing.
fn configuration(ir: &CadIr, name: &str) -> DesignConfiguration {
    DesignConfiguration {
        unstated: None,
        id: ConfigurationId::mint(format!("synthetic:test:configuration#{name}")).expect("id"),
        scope: ir.design.scopes[0].definition.clone(),
        name: cadmpeg_core::text::NonBlankString::new(name.to_owned()),
        position: None,
        parent: None,
        comment: None,
        overrides: Overrides::default(),
        active_arrangements: BTreeSet::new(),
        materials: Vec::new(),
        native_ref: None,
    }
}

/// The geometry is that of the active configuration (cadir-v11.md section
/// 5.5), and so are the features written beside it.
#[test]
fn the_active_configuration_states_the_written_features() {
    let mut ir = cube_with_extrusion();
    let definition = design::feature(&mut ir, "Boss").definition.clone();
    let base = design::feature(&mut ir, "Boss");
    base.suppressed = Some(Dimension::Literal(true));
    design::extrude(&mut ir, "Boss").span = Some(Span::Between {
        start: Box::new(Limit::AtOrigin),
        end: Box::new(Limit::Amount(Dimension::Literal(
            Length::new(25.0).expect("a length"),
        ))),
    });
    let mut active = configuration(&ir, "Active");
    active.overrides.features.insert(
        design::feature_id("Boss"),
        FeatureStateOverride {
            suppressed: Some(false),
            definition: Some(definition),
        },
    );
    ir.design.scopes[0].active_configuration = Some(active.id.clone());
    ir.design.configurations.push(active);
    let [boss] = extrusions(&Plan::of(&ir))
        .try_into()
        .expect("one extrusion");
    assert!((boss.depth - 0.01).abs() < 1.0e-15);

    design::feature(&mut ir, "Boss").suppressed = None;
    ir.design.configurations[0]
        .overrides
        .features
        .get_mut(&design::feature_id("Boss"))
        .expect("the override")
        .suppressed = Some(true);
    assert_boss_left_out_because(&ir, "it is suppressed");
}

#[test]
fn a_marked_scope_with_no_configuration_keeps_its_features() {
    let mut ir = cube_with_extrusion();
    ir.design.scopes[0].unstated = Some(cadmpeg_ir::topology::Unstated::Members);
    assert_eq!(extrusions(&Plan::of(&ir)).len(), 1);
}

#[test]
fn the_configuration_takes_the_active_configuration_name() {
    let mut ir = cube_with_extrusion();
    assert_eq!(Plan::of(&ir).configuration, "Default");
    for name in ["Large", "Small"] {
        let configuration = configuration(&ir, name);
        ir.design.configurations.push(configuration);
    }
    ir.design.scopes[0].active_configuration = Some(ir.design.configurations[1].id.clone());
    assert_eq!(Plan::of(&ir).configuration, "Small");
    assert!(codes_naming(&ir, "synthetic:test:configuration#Small").is_empty());
    assert_eq!(
        codes_naming(&ir, "synthetic:test:configuration#Large"),
        ["writer.design-records-omitted"]
    );
}

/// The tree is the history of the root scope. A container inside its roots and
/// the scope of another definition have no place there.
#[test]
fn a_nested_container_and_another_scope_are_named() {
    let mut ir = cube_with_extrusion();
    let root = ir.design.scopes[0].definition.to_string();
    assert!(codes_naming(&ir, &root).is_empty());
    let group = mint::<ContainerId>("synthetic:test:container#group");
    let mut scope = ir.design.scopes[0].clone();
    scope.definition =
        mint::<cadmpeg_ir::ids::ProductDefinitionId>("synthetic:test:definition#part");
    scope.roots = vec![group.clone()];
    ir.design.scopes.push(scope);
    ir.design.containers.push(Container::Unordered {
        id: group,
        name: None,
        kind: UnorderedKind::Group,
        members: BTreeSet::new(),
    });
    for record in [
        "synthetic:test:container#group",
        "synthetic:test:definition#part",
    ] {
        assert_eq!(
            codes_naming(&ir, record),
            ["writer.design-records-omitted"],
            "{record}"
        );
    }
}

/// A sketch the tree has no form for takes its entities and constraints with
/// it, each named once.
#[test]
fn a_sketch_on_no_default_plane_is_named_with_its_records() {
    let mut ir = cube_with_constrained_sketches();
    let cadmpeg_ir::design::ops::sketch::SketchPlane::Placed(placement) =
        &mut ir.design.sketches[0].plane
    else {
        panic!("the sketch is placed");
    };
    placement.resolved.as_mut().expect("a frame").origin =
        cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(0.0, 0.0, 5.0))
            .expect("a point");
    assert_eq!(names(&Plan::of(&ir)), ["Arcs"]);
    assert_eq!(
        codes_naming(&ir, "synthetic:test:feature#Rectangle"),
        ["writer.features-omitted"]
    );
    for record in [
        "synthetic:test:sketch-entity#Rectangle-2",
        "synthetic:test:constraint#vertical",
    ] {
        assert_eq!(
            codes_naming(&ir, record),
            ["writer.design-records-omitted"],
            "{record}"
        );
    }
}

/// Two features of one name take distinct names in the tree, as `SolidWorks`
/// names are unique in a part.
#[test]
fn a_repeated_feature_name_is_made_unique_and_named() {
    let mut ir = cube_with_sketches(10.0, 10.0);
    design::feature(&mut ir, "Arcs").name = Some("Rectangle".into());
    let written = names(&Plan::of(&ir));
    assert_eq!(written[0], "Rectangle");
    assert_ne!(written[1], "Rectangle");
    assert_eq!(
        codes_naming(&ir, &written[1]),
        ["writer.feature-fields-omitted"]
    );
}

#[test]
fn a_made_feature_name_steps_over_a_name_the_tree_holds() {
    let mut ir = cube_with_sketches(10.0, 10.0);
    design::push_sketch(
        &mut ir,
        "Third",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]]),
    );
    let third = super::super::ids::FIRST_USER + 2;
    let taken = format!("Boss{third}");
    for (key, name) in [("Rectangle", &*taken), ("Arcs", "Boss"), ("Third", "Boss")] {
        design::feature(&mut ir, key).name = Some(name.into());
    }
    assert_eq!(
        names(&Plan::of(&ir)),
        [taken, "Boss".to_owned(), format!("Boss{}", third + 1)]
    );
}

#[test]
fn the_depth_parameter_takes_the_dimension_name() {
    let mut ir = design::cube();
    design::push_sketch(
        &mut ir,
        "Rectangle",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]),
    );
    design::push_extrusion(&mut ir, "Boss", "Rectangle", Boolean::NewBody, 10.0);
    let depth = design::push_length(&mut ir, "Boss", "Height", 10.0);
    design::extrude(&mut ir, "Boss").span = Some(Span::Between {
        start: Box::new(Limit::AtOrigin),
        end: Box::new(Limit::Amount(depth)),
    });
    assert_eq!(
        losses(&ir)
            .into_iter()
            .map(|(code, _)| code)
            .collect::<Vec<_>>(),
        ["parameter.renamed"]
    );
    assert_eq!(codes_naming(&ir, "Height"), ["parameter.renamed"]);
}

#[test]
fn a_driven_dimension_is_left_out_with_its_parameter() {
    let mut ir = cube_with_constrained_sketches();
    ir.design
        .parameters
        .iter_mut()
        .find(|parameter| parameter.id.as_str().ends_with("#Bore"))
        .expect("the parameter is there")
        .definition = ParameterDefinition::Driven;
    let Feature::Sketch(arcs) = &Plan::of(&ir).features[1] else {
        panic!("a sketch");
    };
    let written = arcs
        .dimensions
        .iter()
        .map(|dimension| dimension.name.as_str());
    assert_eq!(written.collect::<Vec<_>>(), ["Turn"]);
    assert_eq!(
        codes_naming(&ir, "synthetic:test:constraint#bore"),
        ["writer.sketch-constraints-omitted"]
    );
    assert_eq!(
        codes_naming(&ir, "synthetic:test:parameter#Bore"),
        ["writer.design-records-omitted"]
    );
}

#[test]
fn a_feature_with_no_native_form_is_left_out_alone() {
    let mut ir = cube_with_sketches(10.0, 10.0);
    design::feature(&mut ir, "Rectangle").definition.operation = FeatureOperation::Native {
        kind: CodecName::new(&cadmpeg_ir::codec_id!("fusion"), "component_insert")
            .expect("a codec name"),
        marker: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    };
    assert_eq!(names(&Plan::of(&ir)), ["Arcs"]);
}

/// A sketch `One` of the line from (3, 0) to (10, 0), whose start is the
/// point entity at (1, 0).
fn line_with_a_start_point() -> CadIr {
    let mut ir = design::cube();
    design::push_sketch(
        &mut ir,
        "One",
        design::frame(UnitVector3::Z_AXIS),
        vec![line([3.0, 0.0], [10.0, 0.0])],
    );
    let start = start_point("start", "One-0");
    ir.design.sketch_entities.push(start);
    ir
}

fn start_point(key: &str, of: &str) -> cadmpeg_ir::design::ops::sketch::SketchEntity<Planar> {
    let mut entity = design::entity(&sketch_id("One"), key, PlanarCurve::Point(point(1.0, 0.0)));
    entity.roles.push(EntityRole {
        of: entity_id(of),
        role: DefiningRole::Start,
    });
    entity
}

fn second_line() -> cadmpeg_ir::design::ops::sketch::SketchEntity<Planar> {
    design::entity(&sketch_id("One"), "One-1", line([1.0, 0.0], [1.0, 5.0]))
}

fn written(ir: &CadIr) -> sketch::Written<'_> {
    sketch::sketch(ir, &ir.design.sketches[0], 23).expect("the sketch is written")
}

fn starts(written: &sketch::Written<'_>) -> Vec<usize> {
    written
        .sketch
        .curves
        .iter()
        .map(|curve| match curve {
            Curve::Line { start, .. } => *start,
            other => panic!("a line: {other:?}"),
        })
        .collect()
}

#[test]
fn a_curve_ends_at_its_defining_point_entity() {
    let mut ir = line_with_a_start_point();
    let sketch = written(&ir).sketch;
    let [Curve::Line { start, end }] = sketch.curves[..] else {
        panic!("one line: {:?}", sketch.curves);
    };
    assert_eq!(sketch.points[start].at, [0.001, 0.0]);
    assert_eq!(sketch.points[end].at, [0.01, 0.0]);
    ir.design.sketch_entities.reverse();
    assert_eq!(written(&ir).sketch, sketch, "the order follows identity");
}

const OPEN: &str = "the curves of sketch synthetic:test:sketch#Rectangle are not closed chains \
     that touch nothing";

#[test]
fn an_extrusion_is_left_out_where_a_defining_point_opens_its_profile() {
    let mut ir = cube_with_extrusion();
    push_defining_point(
        &mut ir,
        "Rectangle",
        "corner",
        [1.0, 0.0],
        &[("Rectangle-0", DefiningRole::Start)],
    );
    assert_boss_left_out_because(&ir, OPEN);
    let sketch = written(&ir).sketch;
    let [Curve::Line { start, .. }, ..] = sketch.curves[..] else {
        panic!("a line first: {:?}", sketch.curves);
    };
    assert_eq!(sketch.points[start].at, [0.001, 0.0]);
    assert!(sketch.chains.is_empty(), "{:?}", sketch.chains);
}

#[test]
fn a_profile_closes_on_the_defining_point_its_curves_share() {
    let mut ir = cube_with_extrusion();
    push_defining_point(
        &mut ir,
        "Rectangle",
        "corner",
        [-1.0, -2.0],
        &[
            ("Rectangle-0", DefiningRole::Start),
            ("Rectangle-3", DefiningRole::End),
        ],
    );
    assert_eq!(extrusions(&Plan::of(&ir)).len(), 1);
    assert_eq!(written(&ir).sketch.chains, [vec![0, 1, 2, 3]]);
}

#[test]
fn a_defining_point_within_the_linear_tolerance_opens_no_profile() {
    let mut ir = cube_with_extrusion();
    ir.tolerances.linear = PositiveLength::new(1.0e-3).expect("a tolerance");
    push_defining_point(
        &mut ir,
        "Rectangle",
        "corner",
        [9.0e-4, 0.0],
        &[("Rectangle-0", DefiningRole::Start)],
    );
    assert_eq!(extrusions(&Plan::of(&ir)).len(), 1);

    ir.tolerances.linear = PositiveLength::new(8.0e-4).expect("a tolerance");
    assert_boss_left_out_because(&ir, OPEN);
}

#[test]
fn an_arc_closes_no_profile_where_a_defining_point_leaves_its_circle() {
    for (at, chains) in [([5.0, 2.0], 2), ([9.0, 5.0], 0)] {
        let mut ir = cube_with_sketches(10.0, 10.0);
        for (key, of, role) in [
            ("arc-start", "Arcs-0", DefiningRole::Start),
            ("line-end", "Arcs-2", DefiningRole::End),
        ] {
            push_defining_point(&mut ir, "Arcs", key, at, &[(of, role)]);
        }
        let written = sketch::sketch(&ir, &ir.design.sketches[1], 23).expect("the sketch");
        assert_eq!(written.sketch.chains.len(), chains, "{at:?}");
    }
}

#[test]
fn a_circle_keeps_its_radius_about_its_defining_point() {
    let mut ir = cube_with_sketches(10.0, 10.0);
    push_defining_point(
        &mut ir,
        "Arcs",
        "centre",
        [-4.5, 1.0],
        &[("Arcs-3", DefiningRole::Center)],
    );
    let sketch = sketch::sketch(&ir, &ir.design.sketches[1], 23)
        .expect("the sketch")
        .sketch;
    let Some(&Curve::Circle { on, centre }) = sketch.curves.last() else {
        panic!("a circle last: {:?}", sketch.curves);
    };
    let [on, centre] = [sketch.points[on].at, sketch.points[centre].at];
    let radius = (on[0] - centre[0]).hypot(on[1] - centre[1]);
    assert!((radius - 0.002).abs() < 1.0e-15, "{radius}");
    assert_eq!(sketch.chains.len(), 2);
}

#[test]
fn coincident_points_keep_their_identities_and_relation() {
    let mut ir = line_with_a_start_point();
    ir.design.sketch_entities.push(second_line());
    ir.design
        .sketch_entities
        .push(start_point("other", "One-1"));
    design::push_constraint(
        &mut ir,
        "One",
        "coincident",
        SketchRelation::Coincident {
            a: DesignOperand::Entity(entity_id("start")),
            b: DesignOperand::Entity(entity_id("other")),
        },
    );
    let written = written(&ir);
    let starts = starts(&written);
    assert_ne!(starts[0], starts[1]);
    let [relation] = written.sketch.relations.as_slice() else {
        panic!("one relation: {:?}", written.sketch.relations);
    };
    let mut points = relation.operands.clone();
    points.sort_by_key(|operand| format!("{operand:?}"));
    let mut expected = starts.into_iter().map(Operand::Point).collect::<Vec<_>>();
    expected.sort_by_key(|operand| format!("{operand:?}"));
    assert_eq!(points, expected);
}

#[test]
fn curves_that_share_a_defining_point_share_its_record() {
    let mut ir = line_with_a_start_point();
    ir.design.sketch_entities.push(second_line());
    ir.design
        .sketch_entities
        .iter_mut()
        .find(|entity| entity.id == entity_id("start"))
        .expect("the point is there")
        .roles
        .push(EntityRole {
            of: entity_id("One-1"),
            role: DefiningRole::Start,
        });
    let starts = starts(&written(&ir));
    assert_eq!(starts[0], starts[1]);
}

#[test]
fn a_horizontal_distance_is_a_dimension_of_its_value() {
    let mut ir = line_with_a_start_point();
    ir.design.sketch_entities.push(design::entity(
        &sketch_id("One"),
        "far",
        PlanarCurve::Point(point(11.0, 0.0)),
    ));
    let value = design::push_length(&mut ir, "One", "width", 10.0);
    design::push_constraint(
        &mut ir,
        "One",
        "distance",
        SketchRelation::Distance {
            a: DesignOperand::Entity(entity_id("start")),
            b: DesignOperand::Entity(entity_id("far")),
            along: Some(DistanceAxis::Horizontal),
            doubled: None,
            value,
        },
    );
    let written = written(&ir);
    let [dimension] = written.sketch.dimensions.as_slice() else {
        panic!("one dimension: {:?}", written.sketch.dimensions);
    };
    assert_eq!(dimension.name, "width");
    assert!((dimension.value - 0.01).abs() < 1.0e-15);
}

#[test]
fn a_constraint_with_no_native_form_is_dropped_alone() {
    let mut ir = cube_with_constrained_sketches();
    design::push_constraint(
        &mut ir,
        "Rectangle",
        "midpoint",
        SketchRelation::Midpoint {
            point: entity_id("missing"),
            of: DesignOperand::Entity(entity_id("Rectangle-0")),
        },
    );
    let Feature::Sketch(rectangle) = &Plan::of(&ir).features[0] else {
        panic!("a sketch");
    };
    assert_eq!(rectangle.relations.len(), 2);
    assert_eq!(
        codes_naming(&ir, "synthetic:test:constraint#midpoint"),
        ["writer.sketch-constraints-omitted"]
    );
}
