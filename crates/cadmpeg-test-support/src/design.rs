// SPDX-License-Identifier: Apache-2.0
//! Parts stated by their neutral design alone: the unit cube with sketches and
//! extrusions of one timeline.

use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::design::ops::sketch::{DefiningRole, EntityRole};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::ids::ProductDefinitionId;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::{
    Construction, ConstructionInput, ConstructionKind, FrameValue, InputReference, InputRole,
    Relation, ScalarDimension, Subject,
};
use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::edit::Literal;
use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus};
use cadmpeg_ir::design::expr::{Expression, Neutral, Node};
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::{
    EntityDefinition, Operand, Planar, PlanarCurve, RadialMeasure, Sketch, SketchConstraint,
    SketchEntity, SketchPlane, SketchRelation, SketchSolve,
};
use cadmpeg_ir::design::ops::swept::{Extrude, ExtrudeDirection};
use cadmpeg_ir::design::options::{BodyForm, Boolean, SolidOutput};
use cadmpeg_ir::design::parameter::{
    DesignParameter, ParameterDefinition, ParameterOwner, ParameterValue,
};
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, Members, PickTarget, Picked, Picks, Selection,
};
use cadmpeg_ir::design::units::{Quantity, Unit, UnitSymbol, ValueKind};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length, NonNegativeReal, PositiveLength};
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::{FinitePoint2, UnitVector3};
use cadmpeg_ir::CadIr;

/// The messages of the validation errors of the design checks on `ir`.
///
/// # Panics
///
/// Panics if validation does not run.
#[track_caller]
pub fn design_errors(ir: &CadIr) -> Vec<String> {
    cadmpeg_ir::validate::validate_neutral(ir)
        .expect("validation")
        .findings
        .into_iter()
        .filter(|finding| {
            finding.check == cadmpeg_ir::report::check::Check::Design
                && finding.severity == cadmpeg_ir::report::Severity::Error
        })
        .map(|finding| finding.message)
        .collect()
}

/// The length literal of `value` millimetres.
///
/// # Panics
///
/// Panics if `value` is not finite.
#[track_caller]
pub fn millimetres(value: f64) -> Literal {
    Literal::Number {
        value: FiniteReal::new(value).expect("finite"),
        unit: Unit::from(UnitSymbol::Mm),
    }
}

/// The feature identity `key`.
pub fn feature_id(key: &str) -> FeatureId {
    FeatureId::mint(format!("synthetic:test:feature#{key}")).expect("id")
}

/// The sketch identity `key`.
pub fn sketch_id(key: &str) -> SketchId {
    SketchId::mint(format!("synthetic:test:sketch#{key}")).expect("id")
}

/// The sketch entity identity `key`.
pub fn entity_id(key: &str) -> SketchEntityId {
    SketchEntityId::mint(format!("synthetic:test:sketch-entity#{key}")).expect("id")
}

fn parameter_id(key: &str) -> ParameterId {
    ParameterId::mint(format!("synthetic:test:parameter#{key}")).expect("id")
}

/// The sketch point (`u`, `v`).
pub fn point(u: f64, v: f64) -> FinitePoint2 {
    FinitePoint2::new(Point2::new(u, v)).expect("point")
}

/// The line `from` one point `to` another.
pub fn line(from: [f64; 2], to: [f64; 2]) -> PlanarCurve {
    PlanarCurve::Line {
        start: point(from[0], from[1]),
        end: point(to[0], to[1]),
    }
}

/// The circle of `radius` about `center`.
pub fn circle(center: [f64; 2], radius: f64) -> PlanarCurve {
    PlanarCurve::Circle {
        center: point(center[0], center[1]),
        radius: PositiveLength::new(radius).expect("radius"),
    }
}

/// The arc of `radius` about `center` between two angles.
pub fn arc(center: [f64; 2], radius: f64, start: f64, end: f64) -> PlanarCurve {
    PlanarCurve::Arc {
        center: point(center[0], center[1]),
        radius: PositiveLength::new(radius).expect("radius"),
        start: Angle::new(start).expect("angle"),
        end: Angle::new(end).expect("angle"),
    }
}

/// The closed polygon through `corners`.
pub fn polygon(corners: &[[f64; 2]]) -> Vec<PlanarCurve> {
    (0..corners.len())
        .map(|index| line(corners[index], corners[(index + 1) % corners.len()]))
        .collect()
}

/// The frame through the origin with `normal` and the u axis +X.
pub fn frame(normal: UnitVector3) -> FrameValue {
    let y = normal.as_raw().cross(*UnitVector3::X_AXIS.as_raw());
    FrameValue {
        origin: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).expect("point"),
        x_axis: UnitVector3::X_AXIS,
        y_axis: UnitVector3::new(y).expect("a normal across +X"),
        z_axis: normal,
    }
}

/// The unit cube with an empty timeline.
pub fn cube() -> CadIr {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
    let root = ContainerId::mint("synthetic:test:container#timeline").expect("id");
    ir.design.scopes.push(DesignScope {
        definition: ir.model.product_definitions[0].id.clone(),
        roots: vec![root.clone()],
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: Vec::new(),
        unproduced: BTreeSet::new(),
        unstated: None,
    });
    ir.design.containers.push(Container::Ordered {
        name: None,
        id: root,
        kind: OrderedKind::Timeline,
        members: Vec::new(),
        folders: Vec::new(),
        rollback: Some(Rollback::End),
        placement: None,
    });
    ir
}

/// The timeline's members.
pub fn members(ir: &mut CadIr) -> &mut Vec<Member> {
    match &mut ir.design.containers[0] {
        Container::Ordered { members, .. } => members,
        Container::Unordered { .. } | Container::Unstated { .. } => {
            panic!("the timeline is ordered")
        }
    }
}

/// A driven parameter of `scope` that states nothing else.
#[must_use]
pub fn driven_parameter(id: ParameterId, scope: ProductDefinitionId) -> DesignParameter {
    DesignParameter {
        id,
        scope,
        owner: None,
        position: None,
        name: None,
        kind: None,
        unit: None,
        definition: ParameterDefinition::Driven,
        value: None,
        display: None,
        tolerance: None,
        decimals: None,
        comment: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
        native_ref: None,
    }
}

/// A feature of `operation` that states nothing beside its identity.
pub fn bare_feature(id: FeatureId, operation: FeatureOperation) -> Feature {
    Feature {
        unstated: None,
        id,
        name: None,
        suppressed: None,
        definition: FeatureDefinition {
            operation,
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        driven_by: None,
        native_ref: None,
    }
}

/// Append a feature to the timeline, with the cube as the state after it.
pub fn push_feature(ir: &mut CadIr, key: &str, operation: FeatureOperation) {
    let id = feature_id(key);
    members(ir).push(Member::Feature(id.clone()));
    ir.design.scopes[0].current = vec![CurrentState {
        at: Position::After(Member::Feature(id.clone())),
        bodies: ir
            .geometry
            .bodies
            .iter()
            .map(|body| body.id.clone())
            .collect(),
        poses: BTreeMap::new(),
        status: EvaluationStatus::Current,
        native_ref: None,
    }];
    ir.design.features.push(Feature {
        name: Some(key.into()),
        ..bare_feature(id, operation)
    });
}

/// Append a sketch `key` on `frame` of `curves`, entity `key-N` each, and its
/// feature.
pub fn push_sketch(ir: &mut CadIr, key: &str, frame: FrameValue, curves: Vec<PlanarCurve>) {
    let sketch = sketch_id(key);
    push_feature(ir, key, FeatureOperation::Sketch(sketch.clone()));
    ir.design.sketches.push(Sketch {
        loops: Vec::new(),
        id: sketch.clone(),
        owner: feature_id(key),
        name: None,
        plane: SketchPlane::Placed(Box::new(Construction {
            inputs: Vec::new(),
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved: Some(frame),
            resolved_in: BTreeMap::new(),
        })),
        origin: None,
        solve: SketchSolve {
            state: None,
            status: EvaluationStatus::Current,
        },
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    });
    for (index, curve) in curves.into_iter().enumerate() {
        ir.design
            .sketch_entities
            .push(entity(&sketch, &format!("{key}-{index}"), curve));
    }
}

/// The entity `key` of `sketch`.
pub fn entity(sketch: &SketchId, key: &str, curve: PlanarCurve) -> SketchEntity<Planar> {
    SketchEntity {
        id: entity_id(key),
        sketch: sketch.clone(),
        definition: EntityDefinition::Free(curve),
        roles: Vec::new(),
        construction: None,
        centerline: None,
        native: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    }
}

/// Appends the point `key` of `sketch` at `at`, which each `(curve, role)` in
/// `roles` names as its defining point.
pub fn push_defining_point(
    ir: &mut CadIr,
    sketch: &str,
    key: &str,
    at: [f64; 2],
    roles: &[(&str, DefiningRole)],
) {
    let mut point_entity = entity(
        &sketch_id(sketch),
        key,
        PlanarCurve::Point(point(at[0], at[1])),
    );
    point_entity.roles = roles
        .iter()
        .map(|(of, role)| EntityRole {
            of: entity_id(of),
            role: role.clone(),
        })
        .collect();
    ir.design.sketch_entities.push(point_entity);
}

/// Append the constraint `key` of the sketch `sketch`.
pub fn push_constraint(ir: &mut CadIr, sketch: &str, key: &str, relation: SketchRelation<Planar>) {
    ir.design.sketch_constraints.push(SketchConstraint {
        id: SketchConstraintId::mint(format!("synthetic:test:constraint#{key}")).expect("id"),
        sketch: sketch_id(sketch),
        relation,
        name: None,
        active: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    });
}

/// Append the parameter `key` of the feature `owner`, a literal number of
/// millimetres, and give the dimension that it drives.
pub fn push_length<T>(ir: &mut CadIr, owner: &str, key: &str, millimetres: f64) -> Dimension<T> {
    let id = parameter_id(key);
    ir.design.parameters.push(DesignParameter {
        id: id.clone(),
        scope: ir.design.scopes[0].definition.clone(),
        owner: Some(ParameterOwner::Feature(feature_id(owner))),
        position: None,
        name: NonBlankString::new(key),
        kind: Some(ValueKind::Quantity(Quantity::LENGTH)),
        unit: None,
        definition: ParameterDefinition::Expression(Expression::Neutral(Neutral(Node::Number {
            value: NonNegativeReal::new(millimetres).expect("a value"),
            unit: Unit::from(UnitSymbol::Mm),
        }))),
        value: Some(ParameterValue::Number(
            FiniteReal::new(millimetres).expect("a value"),
        )),
        display: None,
        tolerance: None,
        decimals: None,
        comment: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    });
    Dimension::Parameter(id)
}

/// Adds one parameter and one attribute on the first body: the design
/// content a part from a history-based system holds beside its shape.
pub fn with_design_content(ir: &mut CadIr) {
    ir.design.parameters.push(DesignParameter {
        id: ParameterId::mint("cadir:design:parameter#height").expect("identity"),
        scope: ProductDefinitionId::mint("cadir:model:product#root").expect("identity"),
        owner: None,
        position: None,
        name: None,
        kind: None,
        unit: None,
        definition: ParameterDefinition::Driven,
        value: None,
        display: None,
        tolerance: None,
        decimals: None,
        comment: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    });
    ir.model.attributes.push(SourceAttribute {
        id: "cadir:model:attribute#finish".try_into().expect("identity"),
        target: AttributeTarget::Body(ir.geometry.bodies[0].id.clone()).into(),
        name: "Finish".into(),
        values: vec![Some(AttributeValue::String("anodized".into()))],
    });
}

/// A length parameter of `scope` with `definition`, evaluated to `value`.
pub fn length_parameter(
    id: ParameterId,
    scope: ProductDefinitionId,
    name: &str,
    definition: ParameterDefinition,
    value: Option<f64>,
) -> DesignParameter {
    DesignParameter {
        id,
        scope,
        owner: None,
        position: None,
        name: NonBlankString::new(name.to_owned()),
        kind: Some(ValueKind::Quantity(Quantity::LENGTH)),
        unit: None,
        definition,
        value: value.map(|value| {
            ParameterValue::Number(
                FiniteReal::new(value).unwrap_or_else(|| panic!("{value} is not finite")),
            )
        }),
        display: None,
        tolerance: None,
        decimals: None,
        comment: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
        native_ref: None,
    }
}

/// The value of a length span end, read through the parameter that binds it.
#[track_caller]
pub fn resolved_length(ir: &CadIr, amount: &Dimension<Length>) -> f64 {
    match amount {
        Dimension::Literal(value) => value.get(),
        Dimension::Parameter(id) | Dimension::Negated(id) => {
            let parameter = ir
                .design
                .parameters
                .iter()
                .find(|parameter| &parameter.id == id)
                .expect("span parameter");
            let Some(ParameterValue::Number(value)) = &parameter.value else {
                panic!("numeric span parameter: {parameter:?}")
            };
            if matches!(amount, Dimension::Negated(_)) {
                -value.get()
            } else {
                value.get()
            }
        }
    }
}

/// The selection of `target` alone.
pub fn picked<O: MemberOrder>(target: PickTarget) -> Selection<O> {
    Selection {
        at: Anchor::Input,
        picks: Picks::Named(Members::new(vec![Picked::new(target)]).expect("one pick")),
        native: None,
    }
}

/// A construction of `inputs` that resolves to `resolved`.
#[must_use]
pub fn construction<K: ConstructionKind>(
    inputs: Vec<ConstructionInput>,
    resolved: Option<K::Value>,
) -> Construction<K> {
    Construction {
        inputs,
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved,
        resolved_in: BTreeMap::new(),
    }
}

/// The offset construction input of `distance` whose reference is not read.
#[must_use]
pub fn unread_offset(distance: Dimension<Length>, reversed: Option<bool>) -> ConstructionInput {
    ConstructionInput {
        role: Some(InputRole {
            subject: Subject::Whole,
            relation: Relation::Offset,
        }),
        reference: Some(InputReference::Picks(Selection {
            at: Anchor::Input,
            picks: Picks::Unread,
            native: None,
        })),
        value: Some(ScalarDimension::Length(distance)),
        reversed,
    }
}

/// The one-sided blind extrusion of the whole sketch `sketch` by `depth`
/// millimetres along its normal.
pub fn extrusion(sketch: SketchId, boolean: Boolean, depth: f64) -> Extrude {
    Extrude {
        profile: picked(PickTarget::Sketch(sketch)),
        loops: None,
        direction: Some(ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(false)),
        }),
        origin: None,
        span: Some(Span::Between {
            start: Box::new(Limit::AtOrigin),
            end: Box::new(Limit::Amount(Dimension::Literal(
                Length::new(depth).expect("length"),
            ))),
        }),
        draft: None,
        fit: None,
        outside: None,
        sheet_cut: None,
        output: SolidOutput {
            body: Some(BodyForm::Solid),
            boolean: Some(boolean),
        },
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }
}

/// Append a one-sided blind extrusion of the whole sketch `sketch` by `depth`
/// millimetres along its normal.
pub fn push_extrusion(ir: &mut CadIr, key: &str, sketch: &str, boolean: Boolean, depth: f64) {
    let extrude = extrusion(sketch_id(sketch), boolean, depth);
    push_feature(ir, key, FeatureOperation::Extrude(Box::new(extrude)));
}

/// The extrusion `key`.
pub fn extrude<'a>(ir: &'a mut CadIr, key: &str) -> &'a mut Extrude {
    match &mut feature(ir, key).definition.operation {
        FeatureOperation::Extrude(extrude) => extrude,
        other => panic!("{key} is an extrusion: {other:?}"),
    }
}

/// The feature `key`.
pub fn feature<'a>(ir: &'a mut CadIr, key: &str) -> &'a mut Feature {
    let id = feature_id(key);
    ir.design
        .features
        .iter_mut()
        .find(|feature| feature.id == id)
        .expect("the feature is there")
}

/// The cube with two sketches: a rectangle of `width` by `height` on the XY
/// plane and, on the XZ plane, a quarter disc of radius 3 about (5, 5) and a
/// circle of radius 2 about (-4, 1), all in millimetres.
pub fn cube_with_sketches(width: f64, height: f64) -> CadIr {
    let mut ir = cube();
    push_sketch(
        &mut ir,
        "Rectangle",
        frame(UnitVector3::Z_AXIS),
        polygon(&[[0.0, 0.0], [width, 0.0], [width, height], [0.0, height]]),
    );
    push_sketch(
        &mut ir,
        "Arcs",
        frame(UnitVector3::Y_AXIS),
        vec![
            arc([5.0, 5.0], 3.0, 0.0, std::f64::consts::FRAC_PI_2),
            line([5.0, 8.0], [5.0, 5.0]),
            line([5.0, 5.0], [8.0, 5.0]),
            circle([-4.0, 1.0], 2.0),
        ],
    );
    ir
}

/// `cube_with_sketches` with the rectangle's first line horizontal, its second
/// vertical, the arc's radius dimensioned 3 by `Turn` and the circle's
/// diameter dimensioned 4 by `Bore`.
pub fn cube_with_constrained_sketches() -> CadIr {
    let mut ir = cube_with_sketches(10.0, 6.0);
    let of = |key: &str| Operand::Entity(entity_id(key));
    let turn = push_length(&mut ir, "Arcs", "Turn", 3.0);
    let bore = push_length(&mut ir, "Arcs", "Bore", 4.0);
    for (sketch, key, relation) in [
        (
            "Rectangle",
            "horizontal",
            SketchRelation::Horizontal {
                a: of("Rectangle-0"),
                b: None,
            },
        ),
        (
            "Rectangle",
            "vertical",
            SketchRelation::Vertical {
                a: of("Rectangle-1"),
                b: None,
            },
        ),
        (
            "Arcs",
            "turn",
            SketchRelation::Radial {
                of: entity_id("Arcs-0"),
                measure: RadialMeasure::Radius,
                value: turn,
            },
        ),
        (
            "Arcs",
            "bore",
            SketchRelation::Radial {
                of: entity_id("Arcs-3"),
                measure: RadialMeasure::Diameter,
                value: bore,
            },
        ),
    ] {
        push_constraint(&mut ir, sketch, key, relation);
    }
    ir
}

/// `cube_with_sketches` with the cube's base for the rectangle, and the
/// extrusion `Boss` of it into a new body, which is the cube.
pub fn cube_with_extrusion() -> CadIr {
    let mut ir = cube_with_sketches(10.0, 10.0);
    push_extrusion(&mut ir, "Boss", "Rectangle", Boolean::NewBody, 10.0);
    ir
}

/// Returns the first design parameter in `ir` whose name equals `name`.
///
/// # Panics
///
/// Panics if no parameter in `ir` has that name.
#[track_caller]
#[must_use]
pub fn parameter_named<'a>(ir: &'a CadIr, name: &str) -> &'a DesignParameter {
    ir.design
        .parameters
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|stated| stated.as_str() == name)
        })
        .unwrap_or_else(|| panic!("missing parameter {name}"))
}

/// Returns the first design configuration in `ir` whose name equals `name`.
///
/// # Panics
///
/// Panics if no configuration in `ir` has that name.
#[track_caller]
#[must_use]
pub fn configuration_named<'a>(
    ir: &'a CadIr,
    name: &str,
) -> &'a cadmpeg_ir::design::configuration::DesignConfiguration {
    ir.design
        .configurations
        .iter()
        .find(|configuration| {
            configuration
                .name
                .as_ref()
                .is_some_and(|stored| stored == name)
        })
        .unwrap_or_else(|| panic!("missing configuration {name}"))
}
