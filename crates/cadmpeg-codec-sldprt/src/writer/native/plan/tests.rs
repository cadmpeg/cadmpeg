// SPDX-License-Identifier: Apache-2.0

use cadmpeg_test_support::design::push_defining_point;

use cadmpeg_ir::design::configuration::{DesignConfiguration, FeatureStateOverride, Overrides};
use cadmpeg_ir::design::construction::{Construction, ConstructionInput};
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::{ConfigurationId, ContainerId};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, EntityRole, Operand, Planar, PlanarCurve, RadialMeasure, SketchLoop, SketchPlane,
    SketchRelation,
};
use cadmpeg_ir::design::ops::swept::ExtrudeDirection;
use cadmpeg_ir::design::options::{Boolean, LoopNesting};
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::selection::{
    BoundaryUse, Members, PickTarget, Picked, Picks, PrincipalEntity, SketchRegion,
};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::scalar::{Length, PositiveLength};
use cadmpeg_ir::CadIr;

use super::super::extrude::Extrusion;
use super::super::sketch::Curve;
use super::{sketch, Feature, Plan};
use cadmpeg_test_support::design::{
    self, cube_with_extrusion, cube_with_sketches, entity_id, line, point, sketch_id,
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

fn losses(ir: &CadIr) -> Vec<(String, String)> {
    Plan::of(ir)
        .losses(ir)
        .into_iter()
        .map(|loss| (loss.code.local_code().to_owned(), loss.message))
        .collect()
}

fn codes_naming(ir: &CadIr, record: &str) -> Vec<String> {
    losses(ir)
        .into_iter()
        .filter(|(_, message)| message.contains(record))
        .map(|(code, _)| code)
        .collect()
}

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
fn a_stale_current_state_is_not_planned_as_current() {
    let mut ir = cube_with_extrusion();
    ir.design.scopes[0].current[0].status = cadmpeg_ir::design::evaluation::EvaluationStatus::Stale;
    assert_boss_left_out_because(
        &ir,
        "the design does not state body synthetic:cube:body#0 as the state after it",
    );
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
    Picked::new(PickTarget::SketchRegion {
        sketch: sketch_id(sketch),
        region: SketchRegion {
            outer: entities
                .iter()
                .map(|key| BoundaryUse::whole(entity_id(key)))
                .collect(),
            ..SketchRegion::new()
        },
    })
}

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
        Picked::new(PickTarget::SketchLoopRegion {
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

    let curve = |key: &&str| Picked::new(PickTarget::SketchEntity(entity_id(key)));
    let all = [disc.as_slice(), &["Arcs-3"]].concat();
    let whole = arcs(all.iter().map(curve).collect());
    assert_eq!(extrusions(&Plan::of(&whole)).len(), 1);
    assert_boss_left_out_because(
        &arcs(disc.iter().map(curve).collect()),
        "it extrudes a part of its sketch's regions",
    );
}

fn configuration(ir: &CadIr, name: &str) -> DesignConfiguration {
    DesignConfiguration {
        name: cadmpeg_core::text::NonBlankString::new(name.to_owned()),
        ..DesignConfiguration::new(
            ConfigurationId::mint(format!("synthetic:test:configuration#{name}")).expect("id"),
            ir.design.scopes[0].definition.clone(),
            Overrides::default(),
        )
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
            ..FeatureStateOverride::new()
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
fn a_feature_that_a_parameter_suppresses_is_left_out() {
    let mut ir = cube_with_extrusion();
    cadmpeg_ir::test_support::suppress_by_parameter(&mut ir, &design::feature_id("Boss"));
    assert_boss_left_out_because(&ir, "it is suppressed");
}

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

fn written(ir: &CadIr) -> sketch::Written<'_> {
    sketch::sketch(ir, &ir.design.sketches[0], 23).expect("the sketch is written")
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

fn omitted_field(ir: &CadIr, field: &str) -> bool {
    losses(ir)
        .into_iter()
        .any(|(code, message)| code == "writer.feature-fields-omitted" && message.contains(field))
}

#[test]
fn an_arc_whose_moved_end_leaves_its_circle_closes_no_profile() {
    let mut ir = cube_with_sketches(10.0, 10.0);
    push_defining_point(
        &mut ir,
        "Arcs",
        "arc-end",
        [5.0, 9.0],
        &[("Arcs-0", DefiningRole::End)],
    );
    let written = sketch::sketch(&ir, &ir.design.sketches[1], 23).expect("the sketch");
    assert!(written.sketch.chains.is_empty(), "the ends lie 1 mm apart");
}

/// Fusion's writer holds an axis to a sine of 1e-9 too.
#[test]
fn a_sketch_turned_in_its_plane_keeps_no_axis_relation() {
    for (angle, dropped) in [(0.0_f64, 0), (4.0e-5, 1)] {
        let mut ir = design::cube();
        let mut frame = design::frame(UnitVector3::Z_AXIS);
        let (sin, cos) = angle.sin_cos();
        frame.x_axis = UnitVector3::new(Vector3::new(cos, sin, 0.0)).expect("an axis");
        frame.y_axis = UnitVector3::new(Vector3::new(-sin, cos, 0.0)).expect("an axis");
        design::push_sketch(&mut ir, "One", frame, vec![line([0.0, 0.0], [10.0, 0.0])]);
        design::push_constraint(
            &mut ir,
            "One",
            "level",
            SketchRelation::Horizontal {
                a: Operand::Entity(entity_id("One-0")),
                b: None,
            },
        );
        assert_eq!(written(&ir).dropped.len(), dropped, "turned by {angle}");
    }
}

#[test]
fn the_attachment_of_a_sketch_is_reported_unless_it_is_its_default_plane() {
    let attached = |entity| {
        let mut ir = cube_with_sketches(10.0, 10.0);
        let SketchPlane::Placed(placement) = &mut ir.design.sketches[0].plane else {
            panic!("the sketch is placed");
        };
        placement.inputs = vec![ConstructionInput::coincident(design::picked(
            PickTarget::Principal {
                entity,
                container: None,
            },
        ))];
        omitted_field(&ir, "synthetic:test:sketch#Rectangle: its attachment")
    };
    assert!(!attached(PrincipalEntity::XyPlane));
    assert!(attached(PrincipalEntity::XzPlane));
}

#[test]
fn dimensions_of_one_sketch_take_different_names_and_a_cut_name_is_reported() {
    let long = "n".repeat(200);
    let mut ir = cube_with_sketches(10.0, 10.0);
    for (key, of, name) in [
        ("first", "Arcs-0", "Size"),
        ("second", "Arcs-3", "Size"),
        ("third", "Arcs-3", long.as_str()),
    ] {
        design::push_constraint(
            &mut ir,
            "Arcs",
            key,
            SketchRelation::Radial {
                of: entity_id(of),
                measure: RadialMeasure::Radius,
                value: Dimension::Literal(Length::new(2.0).expect("a length")),
            },
        );
        let constraint = ir.design.sketch_constraints.last_mut().expect("pushed");
        constraint.name = Some(name.to_owned());
    }
    let plan = Plan::of(&ir);
    let names = plan
        .features
        .iter()
        .filter_map(|feature| match feature {
            Feature::Sketch(sketch) => Some(&sketch.dimensions),
            Feature::Extrusion(_) => None,
        })
        .flatten()
        .map(|dimension| dimension.name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(names, ["Size", "Size2", &long[..128]]);
    assert!(omitted_field(
        &ir,
        "synthetic:test:constraint#second: its name"
    ));
    assert_eq!(
        codes_naming(&ir, "synthetic:test:constraint#third"),
        ["value.unwritable"]
    );
}

#[test]
fn malformed_timeline_problem_is_reported_by_sldprt_plan() {
    let mut ir = cube_with_sketches(10.0, 10.0);
    let missing =
        ContainerId::mint("synthetic:test:container#missing").expect("valid container id");
    ir.design.scopes[0].roots.push(missing);
    assert!(
        losses(&ir)
            .iter()
            .any(|(_, message)| message.contains("malformed timeline")),
        "expected malformed timeline field loss, got {:#?}",
        losses(&ir)
    );
}
