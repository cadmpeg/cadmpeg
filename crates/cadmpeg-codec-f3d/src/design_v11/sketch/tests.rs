// SPDX-License-Identifier: Apache-2.0
//! Tests of the planar and spatial sketches of a Fusion design.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::construction::InputReference;
use cadmpeg_ir::design::construction::ScalarDimension;
use cadmpeg_ir::design::container::{Container, OrderedKind, UnorderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::ids::{
    SketchConstraintId, SketchEntityId, SketchId, SpatialSketchEntityId, SpatialSketchId,
};
use cadmpeg_ir::design::names::InstanceIndex;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::ops::shared::Spacing;
use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, DistanceAxis, EntityDefinition, EntityForm, EntityRole, Operand, Planar,
    RadialMeasure, SketchConstraint as Stated, SketchOffset, SketchPattern, SketchPatternAxis,
    SketchPatternDirection as PatternDirection, SketchPatternInstance, SketchPatternLayout,
    SketchPlane, SketchPolygon, SketchRelation,
};
use cadmpeg_ir::design::parameter::{ParameterDefinition, ParameterOwner, ParameterValue};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::Anchor;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, Length, NonZeroAngle};
use cadmpeg_ir::units::UnitVector2;

use super::super::states::{Tail, Tails};
use crate::design::features::Feature as Stored;
use crate::design::parameters::Parameter;
use crate::design::sketches::{
    NativeOperandField, OffsetParameter, Sketch, SketchAxis, SketchCircularPattern,
    SketchCircularPatternInstance, SketchConstraint, SketchConstraintDefinition, SketchEntity,
    SketchGeometry, SketchLocus, SketchNativeOperand, SketchOffsetPair, SketchPatternDirection,
    SketchPatternDistance, SketchRectangularPattern, Sketches, SpatialSketch,
    SpatialSketchConstraint, SpatialSketchConstraintDefinition, SpatialSketchEntity,
    SpatialSketchGeometry,
};
use crate::loss::F3dLossCode;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

const STREAM: &str = "f3d:FusionAssetName[Active]/Design1/BulkStream.dat";
const OWNER: &str = "f3d:model:feature#sketch:20";
const SKETCH: &str = "f3d:model:sketch#20";
const SPATIAL: &str = "f3d:model:spatial-sketch#20";

fn entity(key: &str) -> String {
    format!("f3d:model:sketch-entity#20:{key}")
}

fn constraint(key: &str) -> String {
    format!("f3d:model:sketch-constraint#20:{key}")
}

fn parameter_id(key: &str) -> String {
    format!("f3d:model:parameter#{key}")
}

fn eid(key: &str) -> SketchEntityId {
    SketchEntityId::mint(entity(key)).unwrap()
}

fn at(key: &str) -> SketchLocus {
    SketchLocus::Entity(eid(key))
}

fn bind(key: &str) -> ParameterId {
    ParameterId::mint(parameter_id(key)).unwrap()
}

fn drawn(key: &str, geometry: Option<SketchGeometry>) -> SketchEntity {
    SketchEntity::new(eid(key), SketchId::mint(SKETCH).unwrap(), geometry.unwrap())
}

fn point(key: &str, u: f64) -> SketchEntity {
    drawn(key, SketchGeometry::point(Point2::new(u, 0.0)))
}

fn recorded(entity: SketchEntity, record: &str) -> SketchEntity {
    entity.with_native_ref(Some(format!("{STREAM}:sketch-{record}")))
}

fn related(key: &str, definition: SketchConstraintDefinition) -> SketchConstraint {
    SketchConstraint {
        id: SketchConstraintId::mint(constraint(key)).unwrap(),
        sketch: SketchId::mint(SKETCH).unwrap(),
        definition,
        driving: None,
        native_ref: None,
    }
}

fn native(
    kind: &str,
    entities: &[&str],
    operands: Vec<SketchNativeOperand>,
) -> SketchConstraintDefinition {
    SketchConstraintDefinition::Native {
        native_kind: cadmpeg_core::text::NonBlankString::new(kind).unwrap(),
        native_state: None,
        native_properties: BTreeMap::new(),
        entities: entities.iter().map(|key| eid(key)).collect(),
        parameter: None,
        operands,
    }
}

/// The coincidence of `locus` and the entity `on`.
fn coincident(locus: SketchLocus, on: &str) -> SketchConstraintDefinition {
    SketchConstraintDefinition::CoincidentLoci {
        loci: vec![locus, at(on)],
    }
}

static SCOPE: std::sync::LazyLock<DesignParameterScope> = std::sync::LazyLock::new(|| {
    DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#20"),
        DesignFeatureKind::Sketch,
        20,
    )
});

/// The planar and the spatial sketch that the Sketch feature [`OWNER`] places.
static PLACES: std::sync::LazyLock<(SketchId, SpatialSketchId)> = std::sync::LazyLock::new(|| {
    (
        SketchId::mint(SKETCH).unwrap(),
        SpatialSketchId::mint(SPATIAL).unwrap(),
    )
});

static OWNER_ID: std::sync::LazyLock<FeatureId> =
    std::sync::LazyLock::new(|| FeatureId::mint(OWNER).unwrap());

static PLACED: std::sync::LazyLock<super::Placed<'static>> =
    std::sync::LazyLock::new(|| HashMap::from([(&*OWNER_ID, &*PLACES)]));

/// The Sketch feature [`OWNER`].
fn sketch_feature() -> Stored<'static> {
    Stored {
        scope: &SCOPE,
        id: OWNER_ID.clone(),
        ordinal: 0,
        name: "Sketch1".to_owned(),
        suppressed: false,
        sketch: Some(PLACES.clone()),
    }
}

fn work_point() -> DesignParameterScope {
    DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#21"),
        DesignFeatureKind::WorkPoint,
        21,
    )
}

/// A length parameter `key` of the sketch feature that the source lists
/// under a linear dimension.
fn length(key: &str, value: f64) -> Parameter {
    Parameter {
        role: Some("Linear Dimension-3".to_owned()),
        ..super::super::tests::parameter(
            key,
            Some(OWNER),
            &format!("{value} mm"),
            "mm",
            value / 10.0,
        )
    }
}

/// The parameters that the records of [`model`] state, with `gap`.
fn stated() -> [Parameter; 3] {
    [
        length("width", 30.0),
        length("radius", 5.0),
        length("gap", 7.0),
    ]
}

/// A sketch on the XY plane with two points 30 mm apart along `u`, a circle
/// of radius 5 mm, and a text entity, constrained by a horizontal distance
/// bound to `width`, a radius bound to `radius`, a distance bound to
/// `absent`, which no record stores, and a horizontal relation.
fn model() -> Sketches {
    let text = crate::test_support::sketch_text::neutral_text_record();
    Sketches {
        planar: vec![Sketch {
            id: SketchId::mint(SKETCH).unwrap(),
            name: Some("Sketch1".to_owned()),
            visible: None,
            frame: crate::design::test_support::sketch_frame(),
            profiles: Vec::new(),
            native_ref: None,
        }],
        entities: vec![
            point("p0", 0.0),
            point("p1", 30.0),
            drawn("line", line_to(30.0)),
            drawn(
                "circle",
                SketchGeometry::circle(Point2::new(15.0, 10.0), Length::new(5.0).unwrap()),
            )
            .with_construction(true),
            drawn("text", Some(SketchGeometry::Text(Box::new(text)))),
        ],
        constraints: vec![
            related(
                "width",
                SketchConstraintDefinition::HorizontalDistance {
                    first: at("p1"),
                    second: at("p0"),
                    parameter: bind("width"),
                },
            ),
            related(
                "linear_diameter",
                SketchConstraintDefinition::LinearDiameter {
                    entities: [eid("line"), eid("side")],
                    parameter: bind("width"),
                },
            ),
            related(
                "radius",
                SketchConstraintDefinition::Radius {
                    entity: eid("circle"),
                    parameter: bind("radius"),
                },
            ),
            related(
                "absent",
                SketchConstraintDefinition::Distance {
                    entities: vec![eid("p0"), eid("line")],
                    parameter: bind("absent"),
                },
            ),
            related(
                "horizontal",
                SketchConstraintDefinition::Horizontal {
                    entity: eid("line"),
                },
            ),
        ],
        ..Sketches::default()
    }
}

/// The line from the origin to `u` on the `u` axis.
fn line_to(u: f64) -> Option<SketchGeometry> {
    SketchGeometry::line(Point2::new(0.0, 0.0), Point2::new(u, 0.0))
}

fn unresolved_sketch(id: &str) -> Feature {
    Feature {
        unstated: None,
        id: FeatureId::mint(id).unwrap(),
        name: Some("Sketch1".to_owned()),
        suppressed: None,
        definition: FeatureDefinition {
            operation: FeatureOperation::unresolved(OperationFamily::Sketch),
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

static ROOT: std::sync::LazyLock<cadmpeg_ir::ids::ProductDefinitionId> =
    std::sync::LazyLock::new(crate::tree::file_root_id);

static NO_INCIDENCE: std::sync::LazyLock<super::Incidence> =
    std::sync::LazyLock::new(super::Incidence::default);

/// The scope of the root definition, whose design parameters are
/// `parameters` and whose unordered members are `unordered`.
fn scope<'a>(
    model: &'a Sketches,
    unordered: &'a BTreeSet<FeatureId>,
    parameters: &'a [&'a cadmpeg_ir::design::parameter::DesignParameter],
) -> super::Scope<'a> {
    scope_with(model, &NO_INCIDENCE, unordered, parameters)
}

/// The scope of [`scope`] whose curve records name the point records
/// `incidence` gives.
fn scope_with<'a>(
    model: &'a Sketches,
    incidence: &'a super::Incidence,
    unordered: &'a BTreeSet<FeatureId>,
    parameters: &'a [&'a cadmpeg_ir::design::parameter::DesignParameter],
) -> super::Scope<'a> {
    super::Scope {
        ctx: Box::leak(Box::new(
            cadmpeg_core::decode::test_support::service_decode_context(),
        )),
        placed: &PLACED,
        records: Box::leak(Box::new(super::Records::new(
            model,
            Box::leak(Box::new(stated())),
        ))),
        incidence,
        linear: 1.0e-6,
        definition: &ROOT,
        unordered,
        parameters,
    }
}

fn names(losses: &[LossNote], code: F3dLossCode, record: &str) -> bool {
    losses
        .iter()
        .any(|loss| loss.code == code.kind() && loss.message.contains(record))
}

#[test]
fn a_sketch_whose_owner_has_no_timeline_item_is_owned_by_its_feature_or_a_minted_one() {
    let mut model = model();
    let mut loose = model.planar[0].clone();
    loose.id = SketchId::mint("f3d:model:sketch#21").unwrap();
    loose.name = Some("Loose".to_owned());
    model.planar.push(loose);

    let stored = [sketch_feature()];
    let outside = super::outside(&model, &stored, &BTreeSet::new(), &BTreeSet::new());
    let owners = outside.get("").unwrap();
    let [owned, minted] = owners.as_slice() else {
        panic!("two owners: {owners:#?}");
    };
    assert_eq!(owned.id.as_str(), OWNER);
    assert_eq!(
        owned.definition.operation,
        FeatureOperation::Sketch(SketchId::mint(SKETCH).unwrap())
    );
    assert!(minted.id.as_str().starts_with("f3d:design:sketch-owner#"));
    assert_eq!(minted.name.as_deref(), Some("Loose"));
    assert_eq!(
        minted.definition.operation,
        FeatureOperation::Sketch(SketchId::mint("f3d:model:sketch#21").unwrap())
    );

    let timeline = BTreeSet::from([FeatureId::mint(OWNER).unwrap()]);
    let outside = super::outside(&model, &stored, &timeline, &BTreeSet::new());
    let [minted] = outside.get("").unwrap().as_slice() else {
        panic!("one owner: {outside:#?}");
    };
    assert_eq!(minted.name.as_deref(), Some("Loose"));
}

#[test]
fn the_group_and_a_minted_owner_of_an_archive_member_take_the_member_key() {
    assert_eq!(
        super::group_id("").as_str(),
        "f3d:design:container#sketches"
    );
    assert_eq!(
        super::group_id("member.f3d@").as_str(),
        "f3d:member.f3d@design:container#sketches"
    );

    let mut model = model();
    model.planar[0].id = SketchId::mint("f3d:member.f3d@model:sketch#21").unwrap();
    let outside = super::outside(&model, &[], &BTreeSet::new(), &BTreeSet::new());
    let [minted] = outside.values().flatten().collect::<Vec<_>>()[..] else {
        panic!("one owner: {outside:#?}");
    };
    assert!(minted
        .id
        .as_str()
        .starts_with("f3d:member.f3d@design:sketch-owner#"));
}

#[test]
fn unlisted_owners_join_the_first_timeline_or_stay_in_a_root_group() {
    const GROUP: &str = "f3d:design:container#sketches";
    let hold = |into: &mut super::timeline::Projected| {
        crate::test_support::with_decode_context(|ctx| {
            super::hold(
                ctx,
                "",
                vec![unresolved_sketch(OWNER)],
                &[],
                &Tails::new(),
                into,
                &mut Vec::new(),
            )
        })
        .unwrap();
    };
    let group = |into: &super::timeline::Projected| {
        into.containers
            .iter()
            .find_map(|container| match container {
                Container::Unordered {
                    id, kind, members, ..
                } if id.as_str() == GROUP => Some((*kind, members.clone())),
                _ => None,
            })
    };
    let owner = Member::Feature(FeatureId::mint(OWNER).unwrap());

    let mut alone = super::timeline::Projected::default();
    hold(&mut alone);
    assert_eq!(
        group(&alone),
        Some((UnorderedKind::Group, BTreeSet::from([owner.clone()])))
    );
    assert_eq!(alone.features.len(), 1);

    let mut beside = super::timeline::Projected::default();
    beside.containers.push(Container::Ordered {
        name: None,
        id: ContainerId::mint("f3d:design:container#timeline").unwrap(),
        kind: OrderedKind::Timeline,
        members: Vec::new(),
        folders: Vec::new(),
        rollback: None,
        placement: None,
    });
    hold(&mut beside);
    assert_eq!(group(&beside), None);
    assert_eq!(beside.containers.len(), 1);
    let Container::Ordered { id, members, .. } = &beside.containers[0] else {
        panic!("timeline")
    };
    assert_eq!(members, &[owner]);
    assert_eq!(beside.roots(), vec![id.clone()]);
}

const FIRST: &str = "f3d:model:feature#extrude:1";
const SECOND: &str = "f3d:model:feature#extrude:2";
const HISTORY: &str = "history-a";

fn tail(state: i64, history: Option<&'static str>) -> Tail<'static> {
    Tail {
        state: Some(state),
        previous: Some(state - 1),
        flags: None,
        history,
    }
}

/// A timeline of two items, whose tails store the states 10 and 20 of one
/// history, and the tails of those items and of the owner `owner`.
fn two_items(owner: Option<Tail<'static>>) -> (super::timeline::Projected, Tails<'static>) {
    let mut projected = super::timeline::Projected::default();
    projected.containers.push(Container::Ordered {
        name: None,
        id: ContainerId::mint("f3d:design:container#timeline").unwrap(),
        kind: OrderedKind::Timeline,
        members: [FIRST, SECOND]
            .into_iter()
            .map(|id| Member::Feature(FeatureId::mint(id).unwrap()))
            .collect(),
        folders: Vec::new(),
        rollback: None,
        placement: None,
    });
    let mut tails = Tails::new();
    for (record, id, state) in [(1, FIRST, 10), (2, SECOND, 20)] {
        projected
            .items
            .insert(FeatureId::mint(id).unwrap(), (STREAM.to_owned(), record));
        projected.features.push(unresolved_sketch(id));
        tails.insert((STREAM, record), tail(state, Some(HISTORY)));
    }
    tails.extend(owner.map(|owner| ((STREAM, 20), owner)));
    (projected, tails)
}

fn held(tail: Option<Tail<'static>>) -> (Vec<String>, Vec<LossNote>) {
    let (mut projected, tails) = two_items(tail);
    let mut losses = Vec::new();
    crate::test_support::with_decode_context(|ctx| {
        super::hold(
            ctx,
            "",
            vec![unresolved_sketch(OWNER)],
            &[sketch_feature()],
            &tails,
            &mut projected,
            &mut losses,
        )
    })
    .unwrap();
    let Container::Ordered { members, .. } = &projected.containers[0] else {
        panic!("expected timeline")
    };
    let order = members
        .iter()
        .map(|member| match member {
            Member::Feature(id) => id.as_str().to_owned(),
            Member::Container(id) => id.as_str().to_owned(),
        })
        .collect();
    (order, losses)
}

#[test]
fn an_unlisted_owner_takes_its_place_from_the_state_its_scope_tail_stores() {
    let (order, losses) = held(Some(tail(15, Some(HISTORY))));
    assert_eq!(order, [FIRST, OWNER, SECOND]);
    assert!(losses.is_empty(), "{losses:#?}");

    let (order, losses) = held(Some(tail(5, Some(HISTORY))));
    assert_eq!(order, [OWNER, FIRST, SECOND]);
    assert!(losses.is_empty(), "{losses:#?}");

    let (order, losses) = held(Some(tail(25, Some(HISTORY))));
    assert_eq!(order, [FIRST, SECOND, OWNER]);
    assert!(losses.is_empty(), "{losses:#?}");
}

#[test]
fn a_synthesized_owner_beside_timeline_items_is_a_member_of_the_timeline_not_a_nested_group() {
    let (mut projected, tails) = two_items(None);
    let mut losses = Vec::new();
    crate::test_support::with_decode_context(|ctx| {
        super::hold(
            ctx,
            "",
            vec![unresolved_sketch(OWNER)],
            &[],
            &tails,
            &mut projected,
            &mut losses,
        )
    })
    .unwrap();
    let [Container::Ordered { id, members, .. }] = projected.containers.as_slice() else {
        panic!("one ordered container: {:#?}", projected.containers);
    };
    assert_eq!(
        members,
        &[OWNER, FIRST, SECOND].map(|id| Member::Feature(FeatureId::mint(id).unwrap()))
    );
    assert_eq!(projected.roots(), vec![id.clone()]);
    assert!(projected.features.iter().any(|f| f.id.as_str() == OWNER));
    assert_eq!(losses.len(), 1, "{losses:#?}");
}

#[test]
fn an_unlisted_owner_whose_tail_names_no_listed_state_takes_the_first_place_with_a_loss() {
    for owner in [
        None,
        Some(tail(15, Some("history-b"))),
        Some(tail(15, None)),
    ] {
        let (order, losses) = held(owner);
        assert_eq!(order, [OWNER, FIRST, SECOND]);
        let [loss] = losses.as_slice() else {
            panic!("one loss: {losses:#?}");
        };
        assert_eq!(loss.code, F3dLossCode::HistorySketchOwnerAssumed.kind());
        assert!(loss.message.contains(OWNER), "{loss:#?}");
    }
}

#[test]
fn a_sketch_states_its_entities_and_binds_its_dimensions_to_parameters_of_its_scope() {
    let model = model();
    let definitions = BTreeMap::from([(String::new(), crate::tree::file_root_id())]);
    let mut losses = Vec::new();
    let parameters = super::super::parameters::project(
        &stated(),
        &HashMap::new(),
        &definitions,
        &BTreeSet::new(),
        &BTreeSet::from([OWNER]),
        &mut losses,
    );
    let in_scope = parameters
        .iter()
        .filter(|parameter| parameter.id.as_str() == parameter_id("width"))
        .collect::<Vec<_>>();
    assert_eq!(in_scope.len(), 1, "{parameters:#?}");

    let mut features = [unresolved_sketch(OWNER)];
    let mut out = super::Sketches::default();
    super::project(
        &scope(&model, &BTreeSet::new(), &in_scope),
        &mut features,
        &mut out,
        &mut losses,
    )
    .expect("the session admits the evaluation");

    let sketch = SketchId::mint(SKETCH).unwrap();
    assert_eq!(
        features[0].definition.operation,
        FeatureOperation::Sketch(sketch.clone())
    );
    let [record] = out.records.as_slice() else {
        panic!("one sketch: {:#?}", out.records);
    };
    assert_eq!(record.owner.as_str(), OWNER);
    let SketchPlane::Placed(plane) = &record.plane else {
        panic!("a placed plane");
    };
    let Some(InputReference::Picks(selection)) = &plane.inputs[0].reference else {
        panic!("an unread input");
    };
    assert_eq!(selection.at, Anchor::Input);
    assert!(plane.resolved.is_some());

    assert_eq!(out.entities.len(), 5);
    let text = out
        .entities
        .iter()
        .find(|candidate| candidate.id.as_str() == entity("text"))
        .unwrap();
    let EntityDefinition::Defined { form, solved: None } = &text.definition else {
        panic!("a native entity: {:#?}", text.definition);
    };
    assert!(matches!(form.as_ref(), EntityForm::Native(kind) if kind.as_str() == "f3d:text"));
    assert!(names(
        &losses,
        F3dLossCode::DesignSketchEntityNative,
        &entity("text")
    ));
    let circle = out
        .entities
        .iter()
        .find(|candidate| candidate.id.as_str() == entity("circle"))
        .unwrap();
    assert_eq!(circle.construction, Some(true));

    let relation = |key: &str| {
        &out.constraints
            .iter()
            .find(|candidate| candidate.id.as_str() == constraint(key))
            .unwrap()
            .relation
    };
    let point = |key: &str| Operand::Entity(eid(key));
    assert_eq!(
        relation("width"),
        &SketchRelation::Distance {
            a: point("p0"),
            b: point("p1"),
            along: Some(DistanceAxis::Horizontal),
            doubled: None,
            value: Dimension::Parameter(ParameterId::mint(parameter_id("width")).unwrap()),
        }
    );
    assert!(!names(
        &losses,
        F3dLossCode::DesignSketchDimensionUnbound,
        &constraint("width")
    ));
    assert_eq!(
        relation("linear_diameter"),
        &SketchRelation::Distance {
            a: point("line"),
            b: point("side"),
            along: Some(DistanceAxis::Aligned),
            doubled: Some(true),
            value: Dimension::Parameter(ParameterId::mint(parameter_id("width")).unwrap()),
        }
    );
    let SketchRelation::Radial {
        measure: RadialMeasure::Radius,
        value: Dimension::Literal(radius),
        ..
    } = relation("radius")
    else {
        panic!("a radius of the stored value: {:#?}", relation("radius"));
    };
    assert_eq!(radius.get(), 5.0);
    assert!(names(
        &losses,
        F3dLossCode::DesignSketchDimensionUnbound,
        &constraint("radius")
    ));
    assert!(
        matches!(relation("absent"), SketchRelation::Native { kind, values, .. }
            if kind.as_str() == "f3d:distance" && values.is_empty()),
        "{:#?}",
        relation("absent")
    );
    assert!(names(
        &losses,
        F3dLossCode::DesignSketchDimensionUnbound,
        &constraint("absent")
    ));
    assert!(matches!(
        relation("horizontal"),
        SketchRelation::Horizontal { b: None, .. }
    ));
}

#[test]
fn a_sketch_of_an_unordered_member_anchors_its_plane_in_the_current_state() {
    let model = model();
    let mut features = [unresolved_sketch(OWNER)];
    let mut out = super::Sketches::default();
    let unordered = BTreeSet::from([FeatureId::mint(OWNER).unwrap()]);
    super::project(
        &scope(&model, &unordered, &[]),
        &mut features,
        &mut out,
        &mut Vec::new(),
    )
    .expect("the session admits the evaluation");
    let SketchPlane::Placed(plane) = &out.records[0].plane else {
        panic!("a placed plane");
    };
    let Some(InputReference::Picks(selection)) = &plane.inputs[0].reference else {
        panic!("an unread input");
    };
    assert_eq!(selection.at, Anchor::Current);
}

/// The design parameters of the scope of `model` whose ids are `keys`.
fn in_scope(keys: &[&str]) -> Vec<cadmpeg_ir::design::parameter::DesignParameter> {
    let definitions = BTreeMap::from([(String::new(), crate::tree::file_root_id())]);
    super::super::parameters::project(
        &stated(),
        &HashMap::new(),
        &definitions,
        &BTreeSet::new(),
        &BTreeSet::from([OWNER]),
        &mut Vec::new(),
    )
    .into_iter()
    .filter(|parameter| {
        keys.iter()
            .any(|key| parameter.id.as_str() == parameter_id(key))
    })
    .collect()
}

/// The relations and losses of [`model`] with the point entities `keys` and
/// the relations `relations`, where `width` is a design parameter of the
/// scope.
fn patterned(
    keys: &[&str],
    relations: Vec<(&str, SketchConstraintDefinition)>,
) -> (Vec<Stated<Planar>>, Vec<LossNote>) {
    let mut model = model();
    for (key, u) in keys.iter().zip(1..) {
        model.entities.push(drawn(
            key,
            SketchGeometry::point(Point2::new(f64::from(u), 80.0)),
        ));
    }
    for (key, definition) in relations {
        model.constraints.push(related(key, definition));
    }
    let parameters = in_scope(&["width"]);
    let parameters = parameters.iter().collect::<Vec<_>>();
    let mut features = [unresolved_sketch(OWNER)];
    let mut out = super::Sketches::default();
    let mut losses = Vec::new();
    super::project(
        &scope(&model, &BTreeSet::new(), &parameters),
        &mut features,
        &mut out,
        &mut losses,
    )
    .expect("the session admits the evaluation");
    (out.constraints, losses)
}

fn pattern_of(constraints: &[Stated<Planar>], key: &str) -> SketchPattern<Planar> {
    match &constraints
        .iter()
        .find(|candidate| candidate.id.as_str() == constraint(key))
        .unwrap()
        .relation
    {
        SketchRelation::Pattern(pattern) => (**pattern).clone(),
        relation => panic!("a pattern: {relation:#?}"),
    }
}

fn circular(angle: f64, instances: &[(&str, f64)]) -> SketchConstraintDefinition {
    SketchConstraintDefinition::CircularPattern {
        pattern: SketchCircularPattern {
            center: eid("pc"),
            angle: Angle::new(angle).unwrap(),
            angle_parameter: None,
            count_parameter: None,
            seed: vec![eid("s0")],
            instances: instances
                .iter()
                .map(|(key, angle)| SketchCircularPatternInstance {
                    angle: NonZeroAngle::new(*angle).unwrap(),
                    entities: vec![eid(key)],
                })
                .collect(),
        },
    }
}

#[test]
fn a_circular_pattern_fits_a_whole_turn_or_spans_its_angle() {
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};
    let (constraints, losses) = patterned(
        &["pc", "s0", "s1", "s2", "s3"],
        vec![
            (
                "turn",
                circular(
                    2.0 * PI,
                    &[("s1", FRAC_PI_2), ("s2", PI), ("s3", 3.0 * FRAC_PI_2)],
                ),
            ),
            (
                "arc",
                circular(FRAC_PI_2, &[("s1", FRAC_PI_4), ("s2", FRAC_PI_2)]),
            ),
        ],
    );
    let instances = |keys: &[&str]| {
        keys.iter()
            .zip(1..)
            .map(|(key, index)| SketchPatternInstance {
                index: InstanceIndex(vec![index]),
                entities: vec![eid(key)],
                suppressed: None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        pattern_of(&constraints, "turn"),
        SketchPattern {
            seeds: vec![eid("s0")],
            layout: SketchPatternLayout::Circular {
                center: Operand::Entity(eid("pc")),
                spacing: Spacing::Fit {
                    count: Some(Dimension::Literal(4)),
                },
                sides: None,
            },
            instances: instances(&["s1", "s2", "s3"]),
        }
    );
    assert_eq!(
        pattern_of(&constraints, "arc"),
        SketchPattern {
            seeds: vec![eid("s0")],
            layout: SketchPatternLayout::Circular {
                center: Operand::Entity(eid("pc")),
                spacing: Spacing::Span {
                    count: Some(Dimension::Literal(3)),
                    span: Some(Dimension::Literal(Angle::new(FRAC_PI_2).unwrap())),
                },
                sides: None,
            },
            instances: instances(&["s1", "s2"]),
        }
    );
    for key in ["turn", "arc"] {
        assert!(!names(
            &losses,
            F3dLossCode::DesignSketchRelationNative,
            &constraint(key)
        ));
    }
}

#[test]
fn a_rectangular_pattern_runs_against_a_negative_spacing_and_binds_its_distance() {
    let direction = |u: f64, v: f64, spacing: f64, distance| SketchPatternDirection {
        direction: UnitVector2::new([u, v]).unwrap(),
        spacing: Length::new(spacing).unwrap(),
        distance,
        count_parameter: None,
    };
    let (constraints, losses) = patterned(
        &["r00", "r10", "r01", "r11"],
        vec![(
            "grid",
            SketchConstraintDefinition::RectangularPattern {
                pattern: SketchRectangularPattern {
                    directions: [
                        direction(
                            1.0,
                            0.0,
                            -30.0,
                            Some(SketchPatternDistance::Spacing {
                                parameter: bind("width"),
                            }),
                        ),
                        direction(0.0, 1.0, 4.0, None),
                    ],
                    rows: vec![
                        vec![vec![eid("r00")], vec![eid("r01")]],
                        vec![vec![eid("r10")], vec![eid("r11")]],
                    ],
                },
            },
        )],
    );
    let instance = |index: [i32; 2], key: &str| SketchPatternInstance {
        index: InstanceIndex(index.to_vec()),
        entities: vec![eid(key)],
        suppressed: None,
    };
    assert_eq!(
        pattern_of(&constraints, "grid"),
        SketchPattern {
            seeds: vec![eid("r00")],
            layout: SketchPatternLayout::Linear {
                directions: vec![
                    SketchPatternAxis {
                        direction: Some(PatternDirection::Angle(Dimension::Literal(
                            Angle::new(std::f64::consts::PI).unwrap()
                        ))),
                        spacing: Spacing::Pitch {
                            count: Some(Dimension::Literal(2)),
                            pitch: Some(Dimension::Parameter(bind("width"))),
                        },
                        sides: None,
                    },
                    SketchPatternAxis {
                        direction: Some(PatternDirection::Angle(Dimension::Literal(
                            Angle::new(std::f64::consts::FRAC_PI_2).unwrap()
                        ))),
                        spacing: Spacing::Pitch {
                            count: Some(Dimension::Literal(2)),
                            pitch: Some(Dimension::Literal(Length::new(4.0).unwrap())),
                        },
                        sides: None,
                    },
                ],
            },
            instances: vec![
                instance([0, 1], "r01"),
                instance([1, 0], "r10"),
                instance([1, 1], "r11"),
            ],
        }
    );
    for code in [
        F3dLossCode::DesignSketchRelationNative,
        F3dLossCode::DesignSketchDimensionUnbound,
    ] {
        assert!(!names(&losses, code, &constraint("grid")), "{losses:#?}");
    }
}

/// The relations that [`model`] with the offsets `offsets` of the lines
/// `a` and `b` to the lines `c` and `d` states, and its losses, where
/// `width` is a design parameter of the scope.
fn offsets(offsets: Vec<(&str, [bool; 2], Option<bool>)>) -> (Vec<Stated<Planar>>, Vec<LossNote>) {
    let mut model = model();
    for (key, v) in [("a", 0.0), ("b", 4.0), ("c", 2.0), ("d", 6.0)] {
        model.entities.push(drawn(
            key,
            SketchGeometry::line(Point2::new(0.0, v), Point2::new(10.0, v)),
        ));
    }
    for (key, reversed, negated) in offsets {
        let pair = |source: &str, result: &str, source_reversed| SketchOffsetPair {
            source: eid(source),
            result: eid(result),
            source_reversed,
        };
        model.constraints.push(related(
            key,
            SketchConstraintDefinition::Offset {
                pairs: vec![pair("a", "c", reversed[0]), pair("b", "d", reversed[1])],
                distance: Length::new(2.0).unwrap(),
                parameter: negated.map(|negated| OffsetParameter {
                    id: bind("width"),
                    negated,
                }),
            },
        ));
    }
    let parameters = in_scope(&["width"]);
    let parameters = parameters.iter().collect::<Vec<_>>();
    let mut features = [unresolved_sketch(OWNER)];
    let mut out = super::Sketches::default();
    let mut losses = Vec::new();
    super::project(
        &scope(&model, &BTreeSet::new(), &parameters),
        &mut features,
        &mut out,
        &mut losses,
    )
    .expect("the session admits the evaluation");
    (out.constraints, losses)
}

fn offset_relation(constraints: &[Stated<Planar>], key: &str) -> SketchRelation<Planar> {
    constraints
        .iter()
        .find(|candidate| candidate.id.as_str() == constraint(key))
        .unwrap()
        .relation
        .clone()
}

fn offset_of(distance: Dimension<Length>) -> SketchRelation<Planar> {
    SketchRelation::Offset(SketchOffset {
        pairs: vec![[eid("a"), eid("c")], [eid("b"), eid("d")]],
        distance,
    })
}

#[test]
fn an_offset_binds_its_parameter_with_the_sign_of_its_source_orientation() {
    let width = bind("width");
    let cases = [
        ("forward", false, false, Dimension::Parameter(width.clone())),
        ("against", false, true, Dimension::Negated(width.clone())),
        ("reversed", true, false, Dimension::Negated(width.clone())),
        ("both", true, true, Dimension::Parameter(width.clone())),
    ];
    let (constraints, losses) = offsets(
        cases
            .iter()
            .map(|(key, reversed, negated, _)| (*key, [*reversed; 2], Some(*negated)))
            .collect(),
    );
    for (key, _, _, distance) in cases {
        assert_eq!(offset_relation(&constraints, key), offset_of(distance));
        for code in [
            F3dLossCode::DesignSketchRelationNative,
            F3dLossCode::DesignSketchDimensionUnbound,
        ] {
            assert!(!names(&losses, code, &constraint(key)), "{losses:#?}");
        }
    }
}

#[test]
fn an_offset_without_a_parameter_states_its_signed_distance() {
    let (constraints, _) = offsets(vec![
        ("forward", [false; 2], None),
        ("reversed", [true; 2], None),
    ]);
    for (key, distance) in [("forward", 2.0), ("reversed", -2.0)] {
        assert_eq!(
            offset_relation(&constraints, key),
            offset_of(Dimension::Literal(Length::new(distance).unwrap()))
        );
    }
}

#[test]
fn an_offset_that_reverses_its_sources_unequally_states_its_native_pairs() {
    let (constraints, losses) = offsets(vec![("mixed", [false, true], Some(false))]);
    let SketchRelation::Native { kind, operands, .. } = offset_relation(&constraints, "mixed")
    else {
        panic!("a native relation: {constraints:#?}");
    };
    assert_eq!(kind.as_str(), "f3d:offset");
    assert_eq!(
        operands,
        ["a", "c", "b", "d"]
            .map(|key| Operand::Entity(eid(key)))
            .to_vec()
    );
    assert!(names(
        &losses,
        F3dLossCode::DesignSketchRelationNative,
        &constraint("mixed")
    ));
}

#[test]
fn a_polygon_states_the_lines_that_join_its_vertices_as_edges_around_its_center() {
    let mut model = model();
    let corners = [
        ("q0", 0.0, 50.0),
        ("q1", 10.0, 50.0),
        ("q2", 10.0, 60.0),
        ("q3", 0.0, 60.0),
    ];
    for (key, u, v) in corners {
        model
            .entities
            .push(drawn(key, SketchGeometry::point(Point2::new(u, v))));
    }
    model
        .entities
        .push(drawn("q", SketchGeometry::point(Point2::new(5.0, 55.0))));
    let corner = |key: &str| {
        let (_, u, v) = corners.iter().find(|(name, ..)| *name == key).unwrap();
        Point2::new(*u, *v)
    };
    for (key, start, end) in [
        ("e0", "q0", "q1"),
        ("e1", "q2", "q1"),
        ("e2", "q2", "q3"),
        ("e3", "q3", "q0"),
    ] {
        model
            .entities
            .push(drawn(key, SketchGeometry::line(corner(start), corner(end))));
    }
    let polygon = |members: &[&str]| SketchConstraintDefinition::Polygon {
        entities: members.iter().map(|key| eid(key)).collect(),
    };
    model
        .constraints
        .push(related("square", polygon(&["q0", "q1", "q2", "q3", "q"])));
    model
        .constraints
        .push(related("open", polygon(&["q0", "q1", "q3", "q2", "q"])));
    model
        .constraints
        .push(related("led", polygon(&["q", "q0", "q1", "q2", "q3"])));
    model
        .constraints
        .push(related("short", polygon(&["q0", "q1", "q"])));
    model
        .constraints
        .push(related("centerless", polygon(&["q0", "q1", "q2", "q3"])));
    let mut features = [unresolved_sketch(OWNER)];
    let mut out = super::Sketches::default();
    let mut losses = Vec::new();
    super::project(
        &scope(&model, &BTreeSet::new(), &[]),
        &mut features,
        &mut out,
        &mut losses,
    )
    .expect("the session admits the evaluation");
    let relation = |key: &str| {
        &out.constraints
            .iter()
            .find(|candidate| candidate.id.as_str() == constraint(key))
            .unwrap()
            .relation
    };
    assert_eq!(
        relation("square"),
        &SketchRelation::Polygon(SketchPolygon {
            center: eid("q"),
            edges: ["e0", "e1", "e2", "e3"].map(eid).to_vec(),
            circle: None,
            inscribed: None,
        })
    );
    assert_eq!(relation("led"), relation("square"));
    for key in ["open", "short", "centerless"] {
        assert!(
            matches!(relation(key), SketchRelation::Native { kind, .. } if kind.as_str() == "f3d:polygon"),
            "{key}: {:#?}",
            relation(key)
        );
    }
    assert!(!names(
        &losses,
        F3dLossCode::DesignSketchRelationNative,
        &constraint("square")
    ));
}

#[test]
fn a_native_dimension_binds_its_parameter_and_a_reference_dimension_binds_a_driven_one() {
    let mut model = model();
    model.constraints.push(related(
        "native",
        SketchConstraintDefinition::Native {
            native_kind: cadmpeg_core::nonblank_literal!("Linear Dimension"),
            native_state: Some(5),
            native_properties: BTreeMap::new(),
            entities: vec![eid("line")],
            parameter: Some(bind("width")),
            operands: Vec::new(),
        },
    ));
    model.constraints.push(SketchConstraint {
        driving: Some(false),
        ..related(
            "gap",
            SketchConstraintDefinition::Distance {
                entities: vec![eid("p0"), eid("p1")],
                parameter: bind("gap"),
            },
        )
    });
    let parameters = in_scope(&["width"]);
    let parameters = parameters.iter().collect::<Vec<_>>();
    let mut features = [unresolved_sketch(OWNER)];
    let mut out = super::Sketches::default();
    let mut losses = Vec::new();
    super::project(
        &scope(&model, &BTreeSet::new(), &parameters),
        &mut features,
        &mut out,
        &mut losses,
    )
    .expect("the session admits the evaluation");
    let relation = |key: &str| {
        &out.constraints
            .iter()
            .find(|candidate| candidate.id.as_str() == constraint(key))
            .unwrap()
            .relation
    };
    let width = ParameterId::mint(parameter_id("width")).unwrap();
    let SketchRelation::Native { kind, values, .. } = relation("native") else {
        panic!("a native dimension: {:#?}", relation("native"));
    };
    assert_eq!(kind.as_str(), "f3d:Linear Dimension");
    assert_eq!(
        values,
        &vec![ScalarDimension::Length(Dimension::Parameter(width))]
    );
    assert!(!names(
        &losses,
        F3dLossCode::DesignSketchDimensionUnbound,
        &constraint("native")
    ));
    assert!(names(
        &losses,
        F3dLossCode::DesignSketchRelationNative,
        &constraint("native")
    ));
    let native = out
        .constraints
        .iter()
        .find(|candidate| candidate.id.as_str() == constraint("native"))
        .unwrap();
    assert_eq!(
        native
            .native_options
            .iter()
            .map(|(name, value)| (name.as_str(), value.clone()))
            .collect::<Vec<_>>(),
        [(
            "f3d:native_state",
            cadmpeg_ir::design::options::NativeOption::Integer(Dimension::Literal(5))
        )]
    );

    let gap = ParameterId::mint(parameter_id("gap")).unwrap();
    let SketchRelation::Distance { value, .. } = relation("gap") else {
        panic!("a distance: {:#?}", relation("gap"));
    };
    assert_eq!(value, &Dimension::Parameter(gap.clone()));
    let [minted] = out.parameters.as_slice() else {
        panic!("one minted parameter: {:#?}", out.parameters);
    };
    assert_eq!(minted.id, gap);
    assert_eq!(minted.definition, ParameterDefinition::Driven);
    assert_eq!(
        minted
            .name
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        Some("gap")
    );
    assert_eq!(
        minted.owner,
        Some(ParameterOwner::Feature(FeatureId::mint(OWNER).unwrap()))
    );
    assert!(matches!(
        minted.value,
        Some(ParameterValue::Number(value)) if value.get() == 7.0
    ));
    assert!(!names(
        &losses,
        F3dLossCode::DesignSketchDimensionUnbound,
        &constraint("gap")
    ));
}

#[test]
fn a_relation_on_a_line_end_names_a_point_minted_there() {
    let mut model = model();
    model.entities[2].geometry = line_to(40.0).unwrap();
    model.constraints.push(related(
        "on",
        coincident(SketchLocus::End(eid("line")), "circle"),
    ));
    let mut features = [unresolved_sketch(OWNER)];
    let mut out = super::Sketches::default();
    super::project(
        &scope(&model, &BTreeSet::new(), &[]),
        &mut features,
        &mut out,
        &mut Vec::new(),
    )
    .expect("the session admits the evaluation");
    let end = format!("{}:end", entity("line"));
    let point = out
        .entities
        .iter()
        .find(|candidate| candidate.id.as_str() == end)
        .unwrap();
    assert_eq!(
        point.roles,
        vec![EntityRole {
            of: cadmpeg_ir::design::ids::SketchEntityId::mint(entity("line")).unwrap(),
            role: DefiningRole::End,
        }]
    );
    let on = out
        .constraints
        .iter()
        .find(|candidate| candidate.id.as_str() == constraint("on"))
        .unwrap();
    assert!(
        matches!(&on.relation, SketchRelation::Coincident {
            a: Operand::Entity(a), ..
        } if a.as_str() == end),
        "{:#?}",
        on.relation
    );
}

#[test]
fn a_spatial_sketch_is_the_operation_of_its_feature_and_construction_joins_its_group() {
    let mut model = model();
    model.planar.clear();
    model.entities.clear();
    model.constraints.clear();
    let point_scope = work_point();
    let point = FeatureId::mint("f3d:model:feature#point:21").unwrap();
    let stored = [
        sketch_feature(),
        Stored {
            scope: &point_scope,
            id: point.clone(),
            sketch: None,
            ..sketch_feature()
        },
    ];
    let sketch = SpatialSketchId::mint(SPATIAL).unwrap();
    let line = |key: &str, start, end| {
        SpatialSketchEntity::new(
            SpatialSketchEntityId::mint(format!("f3d:model:spatial-sketch-entity#20:{key}"))
                .unwrap(),
            sketch.clone(),
            SpatialSketchGeometry::line(start, end).unwrap(),
        )
    };
    let rise = Point3::new(0.0, 0.0, 2.0);
    model.spatial = vec![SpatialSketch {
        id: sketch.clone(),
        name: Some("Path".to_owned()),
        visible: None,
        profiles: Vec::new(),
        native_ref: None,
    }];
    model.spatial_entities = vec![
        line("line", Point3::new(0.0, 0.0, 0.0), rise),
        line("rise", rise, Point3::new(1.0, 0.0, 3.0)),
    ];
    model.spatial_constraints = vec![SpatialSketchConstraint {
        id: SketchConstraintId::mint(constraint("group")).unwrap(),
        sketch: sketch.clone(),
        definition: SpatialSketchConstraintDefinition::SplineGroup {
            entities: model
                .spatial_entities
                .iter()
                .map(|entity| entity.id().clone())
                .collect(),
        },
        native_ref: None,
    }];

    let mut losses = Vec::new();
    let outside = super::outside(&model, &stored, &BTreeSet::new(), &BTreeSet::new());
    let [owner, construction] = outside.get("").unwrap().as_slice() else {
        panic!("a sketch owner and a construction point: {outside:#?}");
    };
    assert_eq!(owner.id.as_str(), OWNER);
    assert_eq!(
        owner.definition.operation,
        FeatureOperation::SpatialSketch(SpatialSketchId::mint(SPATIAL).unwrap())
    );
    assert_eq!(construction.id, point);
    assert_eq!(
        construction.definition.operation,
        FeatureOperation::unresolved(OperationFamily::Datum)
    );
    let listing = BTreeSet::from([String::new()]);
    let beside = super::outside(&model, &stored, &BTreeSet::new(), &listing);
    assert_eq!(beside.get("").unwrap().len(), 1, "{beside:#?}");

    let mut features = [owner.clone()];
    let mut out = super::Sketches::default();
    super::project(
        &scope(&model, &BTreeSet::new(), &[]),
        &mut features,
        &mut out,
        &mut losses,
    )
    .expect("the session admits the evaluation");
    let [sketch] = out.spatial.as_slice() else {
        panic!("one spatial sketch: {:#?}", out.spatial);
    };
    assert_eq!(sketch.owner.as_str(), OWNER);
    assert_eq!(sketch.name.as_deref(), Some("Path"));
    assert_eq!(out.spatial_entities.len(), 2);
    assert!(out.records.is_empty());
    assert!(names(
        &losses,
        F3dLossCode::DesignSketchRelationNative,
        &constraint("group")
    ));
}

#[test]
fn a_relation_on_the_start_of_a_circle_states_the_circle_and_is_charged() {
    let mut model = model();
    model.constraints.push(related(
        "on",
        coincident(SketchLocus::Start(eid("circle")), "line"),
    ));
    let mut features = [unresolved_sketch(OWNER)];
    let mut out = super::Sketches::default();
    let mut losses = Vec::new();
    super::project(
        &scope(&model, &BTreeSet::new(), &[]),
        &mut features,
        &mut out,
        &mut losses,
    )
    .expect("the session admits the evaluation");
    assert!(
        out.constraints
            .iter()
            .any(|candidate| candidate.id.as_str() == constraint("on")),
        "{:#?}",
        out.constraints
    );
    assert!(names(
        &losses,
        F3dLossCode::DesignSketchLocusUnplaced,
        &constraint("on")
    ));
}

/// The point records of [`model`] with native records, a construction arc
/// about `p0` from `p1`, a point `stray` at `p0` whose record names no
/// curve, and a coincidence of the line's start and the arc's center. The
/// points `p0` and `p1` name the curves `incident` gives them.
fn stored_points_model(incident: [&[u32]; 2]) -> (Sketches, super::Incidence) {
    let mut model = model();
    for (entity, record) in model
        .entities
        .iter_mut()
        .zip(["point#1", "point#2", "curve#10"])
    {
        *entity = recorded(entity.clone(), record);
    }
    let arc = SketchGeometry::arc(
        Point2::new(0.0, 0.0),
        Length::new(30.0).unwrap(),
        Angle::new(0.0).unwrap(),
        Angle::new(1.5).unwrap(),
    );
    model.entities.extend([
        recorded(drawn("arc", arc).with_construction(true), "curve#11"),
        recorded(point("stray", 0.0), "point#3"),
    ]);
    model.constraints.extend([
        related("end", coincident(SketchLocus::End(eid("line")), "circle")),
        related(
            "center",
            coincident(SketchLocus::Center(eid("arc")), "circle"),
        ),
        related(
            "same",
            SketchConstraintDefinition::CoincidentLoci {
                loci: vec![
                    SketchLocus::Start(eid("line")),
                    SketchLocus::Center(eid("arc")),
                ],
            },
        ),
    ]);
    let curves = [10, 11].map(|index| (format!("{STREAM}:sketch-curve#{index}"), index));
    let points = [1, 2, 3].map(|index| format!("{STREAM}:sketch-point#{index}"));
    let incidence = super::Incidence::new(
        curves.iter().map(|(id, index)| (id.as_str(), *index)),
        points
            .iter()
            .map(String::as_str)
            .zip([incident[0], incident[1], &[]])
            .map(|(point, incident)| (point, incident, false)),
    );
    (model, incidence)
}

/// The sketch of `model` restated with `incidence`, and its losses.
fn restated(model: &Sketches, incidence: &super::Incidence) -> (super::Sketches, Vec<LossNote>) {
    let mut features = [unresolved_sketch(OWNER)];
    let mut out = super::Sketches::default();
    let mut losses = Vec::new();
    super::project(
        &scope_with(model, incidence, &BTreeSet::new(), &[]),
        &mut features,
        &mut out,
        &mut losses,
    )
    .expect("the session admits the evaluation");
    (out, losses)
}

/// The roles of the entity `key` of `out`.
fn roles_of(
    out: &super::Sketches,
    key: &str,
) -> Vec<EntityRole<cadmpeg_ir::design::ops::sketch::Planar>> {
    out.entities
        .iter()
        .find(|candidate| candidate.id.as_str() == entity(key))
        .unwrap()
        .roles
        .clone()
}

fn role(of: &str, role: DefiningRole) -> EntityRole<cadmpeg_ir::design::ops::sketch::Planar> {
    EntityRole { of: eid(of), role }
}

#[test]
fn a_line_with_stored_end_points_and_an_arc_with_a_stored_center_name_those_points() {
    let (model, incidence) = stored_points_model([&[10, 11], &[10, 11]]);
    let (out, losses) = restated(&model, &incidence);
    let id = |key: &str| eid(key);
    let roles = |key: &str| roles_of(&out, key);
    assert_eq!(
        roles("p0"),
        vec![
            role("arc", DefiningRole::Center),
            role("line", DefiningRole::Start)
        ]
    );
    assert_eq!(
        roles("p1"),
        vec![
            role("arc", DefiningRole::Start),
            role("line", DefiningRole::End)
        ]
    );
    assert!(roles("stray").is_empty());
    assert_eq!(
        out.entities.len(),
        7,
        "no point is minted: {:#?}",
        out.entities
    );
    let named = |key: &str| {
        let relation = &out
            .constraints
            .iter()
            .find(|candidate| candidate.id.as_str() == constraint(key))
            .unwrap()
            .relation;
        match relation {
            SketchRelation::Coincident {
                a: Operand::Entity(a),
                ..
            } => a.clone(),
            _ => panic!("a coincidence: {relation:#?}"),
        }
    };
    assert_eq!(named("end"), id("p1"));
    assert_eq!(named("center"), id("p0"));
    assert!(!names(
        &losses,
        F3dLossCode::DesignSketchLocusUnplaced,
        &constraint("center")
    ));
    assert!(!losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::DesignSketchLocusAmbiguous.kind()));
    assert!(out
        .constraints
        .iter()
        .all(|candidate| candidate.id.as_str() != constraint("same")));
    assert!(names(
        &losses,
        F3dLossCode::DesignSketchRelationSinglePoint,
        &constraint("same")
    ));
}

#[test]
fn a_point_that_names_no_curve_holds_the_end_no_point_names() {
    let (model, incidence) = stored_points_model([&[10], &[]]);
    let (out, losses) = restated(&model, &incidence);
    assert_eq!(
        roles_of(&out, "p0"),
        vec![role("line", DefiningRole::Start)]
    );
    assert_eq!(
        roles_of(&out, "p1"),
        vec![
            role("arc", DefiningRole::Start),
            role("line", DefiningRole::End)
        ]
    );
    assert_eq!(
        roles_of(&out, "stray"),
        vec![role("arc", DefiningRole::Center)]
    );
    assert_eq!(
        out.entities.len(),
        7,
        "no point is minted: {:#?}",
        out.entities
    );
    assert!(!losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::DesignSketchLocusAmbiguous.kind()));
}

#[test]
fn two_points_that_name_no_curve_at_a_center_leave_it_to_a_minted_point_with_a_loss() {
    let (model, _) = stored_points_model([&[], &[]]);
    let (out, losses) = restated(&model, &NO_INCIDENCE);
    assert!(losses.iter().any(|loss| {
        loss.code == F3dLossCode::DesignSketchLocusAmbiguous.kind()
            && loss
                .message
                .contains(&format!("center of sketch curve {}", entity("arc")))
            && loss.message.contains(&entity("p0"))
            && loss.message.contains(&entity("stray"))
    }));
    let center = format!("{}:center", entity("arc"));
    assert!(
        out.entities
            .iter()
            .any(|candidate| candidate.id.as_str() == center),
        "{:#?}",
        out.entities
    );
}

/// A native relation's operand of `kind` in `field` at `index` that names
/// the record `native`.
fn native_operand(
    kind: &str,
    field: &str,
    index: Option<u32>,
    native: Option<String>,
) -> SketchNativeOperand {
    let text = |text: &str| cadmpeg_core::text::NonBlankString::new(text).unwrap();
    SketchNativeOperand {
        native_kind: text(kind),
        field: Some(NativeOperandField {
            name: text(field),
            role: None,
        }),
        object_index: index,
        native_ref: native,
    }
}

#[test]
fn the_stored_sketch_origin_is_the_frame_origin_and_no_entity() {
    let (mut model, _) = stored_points_model([&[10, 11], &[10, 11]]);
    let record = |index| Some(format!("{STREAM}:sketch-point#{index}"));
    model.constraints.extend([
        related(
            "on_origin",
            SketchConstraintDefinition::Coincident {
                entities: vec![eid("p1"), eid("stray")],
            },
        ),
        related(
            "from_origin",
            SketchConstraintDefinition::HorizontalDistance {
                first: at("stray"),
                second: at("p1"),
                parameter: bind("width"),
            },
        ),
        related(
            "native",
            native(
                "Bind",
                &[],
                vec![
                    native_operand("point", "member", Some(3), record(3)),
                    native_operand("point", "member", Some(2), record(2)),
                ],
            ),
        ),
        related(
            "horizontal_pair",
            SketchConstraintDefinition::SameCoordinate {
                first: at("stray"),
                second: at("p1"),
                axis: SketchAxis::Horizontal,
            },
        ),
        related(
            "vertical_pair",
            SketchConstraintDefinition::SameCoordinate {
                first: at("p0"),
                second: at("stray"),
                axis: SketchAxis::Vertical,
            },
        ),
    ]);
    let curves = [10, 11].map(|index| (format!("{STREAM}:sketch-curve#{index}"), index));
    let points = [1, 2, 3].map(|index| format!("{STREAM}:sketch-point#{index}"));
    let incidence = super::Incidence::new(
        curves.iter().map(|(id, index)| (id.as_str(), *index)),
        points
            .iter()
            .map(String::as_str)
            .zip([
                (&[10, 11][..], false),
                (&[10, 11][..], false),
                (&[][..], true),
            ])
            .map(|(point, (incident, origin))| (point, incident, origin)),
    );
    let (out, _) = restated(&model, &incidence);
    assert!(
        out.entities
            .iter()
            .all(|candidate| candidate.id.as_str() != entity("stray")),
        "{:#?}",
        out.entities
    );
    let relation = |key: &str| {
        &out.constraints
            .iter()
            .find(|candidate| candidate.id.as_str() == constraint(key))
            .unwrap()
            .relation
    };
    let origin = Operand::Frame(cadmpeg_ir::design::selection::PrincipalEntity::Origin);
    let p1 = Operand::Entity(cadmpeg_ir::design::ids::SketchEntityId::mint(entity("p1")).unwrap());
    assert!(
        matches!(relation("on_origin"), SketchRelation::Coincident { a, b } if *a == p1 && *b == origin),
        "{:#?}",
        relation("on_origin")
    );
    assert!(
        matches!(relation("from_origin"), SketchRelation::Distance { a, b, along: Some(DistanceAxis::Horizontal), .. }
            if *a == origin && *b == p1),
        "{:#?}",
        relation("from_origin")
    );
    assert!(matches!(
        relation("horizontal_pair"),
        SketchRelation::Horizontal { a, b: Some(b) } if *a == origin && *b == p1
    ));
    assert!(matches!(
        relation("vertical_pair"),
        SketchRelation::Vertical { a: Operand::Entity(a), b: Some(b) }
            if a.as_str() == entity("p0") && *b == origin
    ));
    assert!(
        matches!(relation("native"), SketchRelation::Native { operands, .. } if *operands == [origin, p1]),
        "{:#?}",
        relation("native")
    );
}

#[test]
fn a_native_relation_states_each_operand_its_record_holds() {
    let mut model = model();
    model.entities[1] = recorded(model.entities[1].clone(), "point#2");
    let record = |record| Some(format!("{STREAM}:sketch-{record}"));
    model.constraints.push(related(
        "native",
        native(
            "Bind",
            &["p1", "line"],
            vec![
                native_operand("point", "member", Some(2), record("point#2")),
                native_operand("point", "member", Some(2), record("point#2")),
                native_operand("curve", "auxiliary", Some(40), record("curve#40")),
                native_operand("record", "return", Some(41), None),
                native_operand("null_locus", "return", None, None),
            ],
        ),
    ));
    let (out, _) = restated(&model, &NO_INCIDENCE);
    let native = out
        .constraints
        .iter()
        .find(|candidate| candidate.id.as_str() == constraint("native"))
        .unwrap();
    let SketchRelation::Native { operands, .. } = &native.relation else {
        panic!("a native relation: {:#?}", native.relation);
    };
    let entity_operand = |key: &str| Operand::Entity(eid(key));
    let picked = |operand: &Operand<cadmpeg_ir::design::ops::sketch::Planar>| {
        let Operand::Model(selection) = operand else {
            return None;
        };
        assert_eq!(selection.at, Anchor::Input);
        let cadmpeg_ir::design::selection::Picks::Named(picks) = &selection.picks else {
            return None;
        };
        let [pick] = picks.as_slice() else {
            return None;
        };
        assert_eq!(
            pick.target,
            cadmpeg_ir::design::selection::PickTarget::Native { within: None }
        );
        pick.native.as_ref().map(|name| name.value.clone())
    };
    let text = |value: String| {
        Some(NativeNameValue::Text(
            cadmpeg_core::text::NonBlankString::new(value).unwrap(),
        ))
    };
    assert_eq!(operands.len(), 6, "{operands:#?}");
    assert_eq!(operands[0], entity_operand("p1"));
    assert_eq!(operands[1], entity_operand("p1"));
    assert_eq!(
        picked(&operands[2]),
        text(format!("{STREAM}:sketch-curve#40"))
    );
    assert_eq!(
        picked(&operands[3]),
        Some(NativeNameValue::Integers(vec![41]))
    );
    assert_eq!(picked(&operands[4]), text("null_locus".to_owned()));
    assert_eq!(operands[5], entity_operand("line"));
    let option = |name: &str| {
        native
            .native_options
            .iter()
            .find(|(key, _)| key.as_str() == format!("f3d:{name}"))
            .map(|(_, value)| value.clone())
    };
    let text_option = |value: &str| {
        Some(cadmpeg_ir::design::options::NativeOption::Text(
            Dimension::Literal(cadmpeg_core::text::NonBlankString::new(value).unwrap()),
        ))
    };
    assert_eq!(option("operand.2.kind"), text_option("curve"));
    assert_eq!(option("operand.2.field"), text_option("auxiliary"));
    assert_eq!(
        option("operand.3.index"),
        Some(cadmpeg_ir::design::options::NativeOption::Integer(
            Dimension::Literal(41)
        ))
    );
    assert_eq!(option("operand.4.field"), text_option("return"));
    assert_eq!(option("operand.4.index"), None);
}

#[test]
fn a_document_with_no_timeline_item_and_no_sketch_holds_its_construction_features() {
    let point_scope = work_point();
    let stored = [Stored {
        scope: &point_scope,
        sketch: None,
        ..sketch_feature()
    }];
    let model = Sketches::default();
    let outside = super::outside(&model, &stored, &BTreeSet::new(), &BTreeSet::new());
    let [construction] = outside.get("").unwrap().as_slice() else {
        panic!("one construction point: {outside:#?}");
    };
    assert_eq!(construction.id.as_str(), OWNER);
    let listing = BTreeSet::from([String::new()]);
    let listed = super::outside(&model, &stored, &BTreeSet::new(), &listing);
    assert!(listed.is_empty(), "{listed:#?}");
}

#[test]
fn a_curvature_relation_names_both_curves() {
    let (mut model, incidence) = stored_points_model([&[], &[]]);
    model.constraints = vec![related(
        "curvature",
        SketchConstraintDefinition::Curvature {
            first: eid("arc"),
            second: eid("circle"),
        },
    )];
    let (out, _) = restated(&model, &incidence);
    let [relation] = out.constraints.as_slice() else {
        panic!("expected one curvature relation");
    };
    assert!(matches!(
        &relation.relation,
        SketchRelation::Curvature { a: Operand::Entity(a), b: Operand::Entity(b), contact: None }
            if a.as_str() == entity("arc") && b.as_str() == entity("circle")
    ));
}

#[test]
fn the_design_point_keeps_the_stored_flag_lanes() {
    use crate::records::sketch_geometry::SketchPoint;

    let (model, _) = stored_points_model([&[], &[]]);
    let point: SketchPoint = json::from_value(cadmpeg_core::json!({
        "id": format!("{STREAM}:sketch-point#2"), "record_index": 2,
        "owner_reference": 20, "class_tag": "000",
        "byte_offset": 0, "coordinate_offset": 1,
        "record_form": {"kind": "version11", "padded_paired_reference": false},
        "flags": "0100000100000000",
        "persistent_id": 4, "paired_reference": 4,
        "coordinates": {"u": 30.0, "v": 0.0}, "depth": 0.0,
        "closure": {"selector": 0, "state": 0}, "companion": {"incident_curves": []}
    }))
    .unwrap();
    let incidence = super::Incidence::from_records(&[], std::slice::from_ref(&point));
    let (out, _) = restated(&model, &incidence);
    let point = out
        .entities
        .iter()
        .find(|point| point.id.as_str() == entity("p1"))
        .unwrap();
    assert_eq!(
        point
            .native_options
            .get(&cadmpeg_ir::codec_name!("f3d:point_flags")),
        Some(&cadmpeg_ir::design::options::NativeOption::Text(
            Dimension::Literal(cadmpeg_core::nonblank_literal!("0100000100000000"))
        ))
    );
}

#[test]
fn an_unlisted_sketch_owner_precedes_an_extrude_profile_pick() {
    use cadmpeg_ir::design::ops::swept::Extrude;
    use cadmpeg_ir::design::options::SolidOutput;
    use cadmpeg_ir::design::selection::{Members, PickTarget, Picked, Picks, Selection};

    let model = model();
    let consumer = FeatureId::mint("f3d:model:feature#extrude").unwrap();
    let mut projected = super::timeline::Projected::default();
    let timeline = ContainerId::mint("f3d:design:container#profile-test").unwrap();
    projected.containers.push(Container::Ordered {
        name: None,
        id: timeline.clone(),
        kind: OrderedKind::Timeline,
        members: vec![Member::Feature(consumer.clone())],
        folders: Vec::new(),
        rollback: None,
        placement: None,
    });
    let mut feature = unresolved_sketch(consumer.as_str());
    feature.definition.operation = FeatureOperation::Extrude(Box::new(Extrude {
        profile: Selection {
            at: Anchor::Input,
            picks: Picks::Named(
                Members::new(vec![Picked {
                    target: PickTarget::Sketch(SketchId::mint(SKETCH).unwrap()),
                    context: None,
                    native: None,
                    domain: None,
                    witness: None,
                    resolved: None,
                }])
                .unwrap(),
            ),
            native: None,
        },
        loops: None,
        direction: None,
        origin: None,
        span: None,
        draft: None,
        fit: None,
        outside: None,
        sheet_cut: None,
        output: SolidOutput {
            body: None,
            boolean: None,
        },
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }));
    projected.features.push(feature);
    crate::test_support::with_decode_context(|ctx| {
        super::hold(
            ctx,
            "",
            vec![unresolved_sketch(OWNER)],
            &[],
            &Tails::new(),
            &mut projected,
            &mut Vec::new(),
        )
    })
    .unwrap();
    let mut sketches = super::Sketches::default();
    super::project(
        &scope(&model, &BTreeSet::new(), &[]),
        &mut projected.features,
        &mut sketches,
        &mut Vec::new(),
    )
    .unwrap();
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.design.features = projected.features;
    ir.design.containers = projected.containers;
    ir.design.sketches = sketches.records;
    ir.design.sketch_entities = sketches.entities;
    ir.design
        .scopes
        .push(cadmpeg_ir::design::scope::DesignScope {
            definition: ROOT.clone(),
            roots: vec![timeline],
            active_configuration: None,
            active_arrangements: BTreeSet::new(),
            occurrences: BTreeMap::new(),
            current: Vec::new(),
            unproduced: BTreeSet::new(),
            unstated: None,
        });
    let mut unordered = ir.clone();
    let Container::Ordered { members, .. } = &mut unordered.design.containers[0] else {
        panic!("expected timeline")
    };
    let owner = members.remove(0);
    let group = ContainerId::mint("f3d:design:container#unlisted-test").unwrap();
    unordered.design.containers.push(Container::Unordered {
        name: None,
        id: group.clone(),
        kind: UnorderedKind::Group,
        members: BTreeSet::from([owner]),
    });
    unordered.design.scopes[0].roots.push(group);
    let findings_of = |ir: &cadmpeg_ir::CadIr| {
        cadmpeg_ir::validate::validate_neutral(ir)
            .unwrap()
            .findings
            .iter()
            .filter(|finding| finding.rule.as_str() == "design.pick-names-feature-does-not-depend")
            .count()
    };
    assert_eq!(findings_of(&unordered), 1);
    assert_eq!(findings_of(&ir), 0);
}

#[test]
fn a_group_of_curves_states_its_members() {
    let mut model = model();
    model.constraints = vec![related(
        "group",
        SketchConstraintDefinition::SplineGroup {
            entities: vec![eid("line"), eid("circle")],
        },
    )];
    let (out, _) = restated(&model, &NO_INCIDENCE);
    let [group] = out.constraints.as_slice() else {
        panic!("one relation: {:#?}", out.constraints);
    };
    assert!(matches!(
        &group.relation,
        SketchRelation::Native { kind, operands, .. } if kind.as_str() == "f3d:spline_group"
            && *operands == [Operand::Entity(eid("line")), Operand::Entity(eid("circle"))]
    ));
}
