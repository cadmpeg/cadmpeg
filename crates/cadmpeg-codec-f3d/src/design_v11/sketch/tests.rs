// SPDX-License-Identifier: Apache-2.0
//! Tests of the planar and spatial sketches of a Fusion design.

use cadmpeg_test_support::design::bare_feature;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_ir::design::construction::InputReference;
use cadmpeg_ir::design::construction::ScalarDimension;
use cadmpeg_ir::design::container::{Container, OrderedKind, UnorderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, OperationFamily};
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
    SketchPlane, SketchPolygon, SketchRelation, TextAlign, TextLayout,
};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::parameter::{ParameterDefinition, ParameterOwner, ParameterValue};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::{
    Anchor, OrderedSelection, PickTarget, Picked, PrincipalEntity,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, Length, NonZeroAngle};
use cadmpeg_ir::scalar::{UnitVector2, UnitVector3};
use cadmpeg_ir::transform::Transform;

use super::super::parameters::OwnerPlace;
use super::super::states::{Tail, Tails};
use crate::design::features::Feature as Stored;
use crate::design::parameters::Parameter;
use crate::design::sketches::{
    CircularStep, NativeOperandField, OffsetParameter, Sketch, SketchAxis, SketchCircularPattern,
    SketchCircularPatternInstance, SketchConstraint, SketchConstraintDefinition, SketchEntity,
    SketchGeometry, SketchNativeOperand, SketchOffsetPair, SketchPatternDirection,
    SketchPatternDistance, SketchRectangularPattern, Sketches, SpatialSketch,
    SpatialSketchConstraint, SpatialSketchConstraintDefinition, SpatialSketchEntity,
    SpatialSketchGeometry,
};
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::sketch_geometry::{
    SketchCurveGeometry, SketchCurveIdentity, SketchTextLayout,
};
use cadmpeg_ir::design::stated_relation::SketchLocus;

mod derivations;
mod loci;
mod ownership;
mod patterns;
mod poles;
mod relations;
mod text;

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

fn coincident(locus: SketchLocus, on: &str) -> SketchConstraintDefinition {
    SketchConstraintDefinition::CoincidentLoci {
        loci: vec![locus, at(on)],
    }
}

static SCOPE: std::sync::LazyLock<DesignParameterScope> = std::sync::LazyLock::new(|| {
    DesignParameterScope::try_empty(
        &format!("{STREAM}:design-parameter-scope#20"),
        DesignFeatureKind::Sketch,
        20,
    )
    .unwrap()
});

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
    DesignParameterScope::try_empty(
        &format!("{STREAM}:design-parameter-scope#21"),
        DesignFeatureKind::WorkPoint,
        21,
    )
    .unwrap()
}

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

fn stated() -> [Parameter; 3] {
    [
        length("width", 30.0),
        length("radius", 5.0),
        length("gap", 7.0),
    ]
}

fn model() -> Sketches {
    let text = crate::test_support::sketch_text::neutral_text_record();
    Sketches {
        planar: vec![Sketch {
            id: SketchId::mint(SKETCH).unwrap(),
            name: Some("Sketch1".to_owned()),
            visible: None,
            frame: crate::design::test_support::sketch_frame(),
            origin: None,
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

fn line_to(u: f64) -> Option<SketchGeometry> {
    SketchGeometry::line(Point2::new(0.0, 0.0), Point2::new(u, 0.0))
}

fn unresolved_sketch(id: &str) -> Feature {
    Feature {
        name: Some("Sketch1".to_owned()),
        ..bare_feature(
            FeatureId::mint(id).unwrap(),
            FeatureOperation::unresolved(OperationFamily::Sketch),
        )
    }
}

static ROOT: std::sync::LazyLock<cadmpeg_ir::ids::ProductDefinitionId> =
    std::sync::LazyLock::new(crate::tree::file_root_id);

static NO_INCIDENCE: std::sync::LazyLock<super::Incidence> =
    std::sync::LazyLock::new(super::Incidence::default);

fn scope<'a>(
    model: &'a Sketches,
    unordered: &'a BTreeSet<FeatureId>,
    parameters: &'a [&'a cadmpeg_ir::design::parameter::DesignParameter],
) -> super::Scope<'a> {
    scope_with(model, &NO_INCIDENCE, unordered, parameters)
}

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
            Box::leak(Box::default()),
            &mut Vec::new(),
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
fn one_text_frame_is_a_layout_but_ambiguous_frames_and_driven_content_stay_native() {
    let mut model = model();
    let frame = SketchConstraintDefinition::TextFrame {
        text: eid("text"),
        frame: vec![eid("line")],
    };
    model.constraints = vec![related("frame", frame.clone())];
    let (out, _) = restated(&model, &NO_INCIDENCE);
    assert!(out.constraints.is_empty());
    assert!(out.entities.iter().any(|entity| matches!(&entity.definition,
        EntityDefinition::Defined { form, solved: None }
        if matches!(form.as_ref(), EntityForm::Text(label) if label.layout == Some(TextLayout::Frame(vec![eid("line")]))))));

    model.constraints.push(related("second", frame));
    let (out, losses) = restated(&model, &NO_INCIDENCE);
    assert_eq!(out.constraints.len(), 2);
    assert!(names(
        &losses,
        F3dLossCode::DesignSketchEntityNative,
        &entity("text")
    ));

    model.constraints.clear();
    let SketchGeometry::Text(stored) = &mut model.entities[4].geometry else {
        panic!("unexpected branch")
    };
    let SketchTextLayout::TextexTag {
        second_reference, ..
    } = &mut stored.layout
    else {
        panic!("unexpected branch")
    };
    *second_reference = Some(7);
    let (out, losses) = restated(&model, &NO_INCIDENCE);
    assert!(names(
        &losses,
        F3dLossCode::DesignSketchEntityNative,
        &entity("text")
    ));
    assert!(matches!(&out.entities[4].definition,
        EntityDefinition::Defined { form, solved: None }
        if matches!(form.as_ref(), EntityForm::Native(kind) if kind.as_str() == "f3d:text")));
}

#[test]
fn a_text_height_binds_the_one_parameter_of_the_owner_that_the_text_names() {
    const HEIGHT_OWNER: u32 = 41;
    let place = |stream: &str, owner_index| OwnerPlace {
        list: (stream.to_owned(), 20),
        ordinal: 0,
        owner_index,
        evaluated: cadmpeg_ir::scalar::FiniteReal::new(1.0).unwrap(),
    };
    let other = STREAM.replace("Design1", "Design2");
    let read = |stated: &[Parameter], places: &[(&str, OwnerPlace)], keys: &[&str]| {
        let mut model = model();
        let SketchGeometry::Text(stored) = &mut model.entities[4].geometry else {
            panic!("unexpected branch")
        };
        stored.id = format!("{STREAM}:sketch-text#20");
        let SketchTextLayout::TextexTag {
            first_reference, ..
        } = &mut stored.layout
        else {
            panic!("unexpected branch")
        };
        *first_reference = Some(HEIGHT_OWNER);
        let parameters = in_scope_of(stated, keys);
        let parameters = parameters.iter().collect::<Vec<_>>();
        let places = places
            .iter()
            .map(|(key, place)| (format!("{STREAM}:design-parameter#{key}"), place.clone()))
            .collect();
        let records = super::Records::new(&model, stated, &places, &mut Vec::new());
        let unordered = BTreeSet::new();
        let mut scope = scope(&model, &unordered, &parameters);
        scope.records = &records;
        let mut out = super::Sketches::default();
        let mut losses = Vec::new();
        super::project(
            &scope,
            &mut [unresolved_sketch(OWNER)],
            &mut out,
            &mut losses,
        )
        .unwrap();
        let text = out.entities.iter().find(|e| e.id == eid("text")).unwrap();
        let EntityDefinition::Defined { form, .. } = &text.definition else {
            panic!("text")
        };
        let refused = names(
            &losses,
            F3dLossCode::DesignSketchEntityNative,
            &entity("text"),
        );
        match form.as_ref() {
            EntityForm::Text(label) => {
                assert!(!refused);
                label.text.height.clone()
            }
            form => {
                assert!(refused);
                assert!(matches!(form, EntityForm::Native(_)));
                None
            }
        }
    };
    let height = length("height", 10.0);
    let bound = |owner| [("height", owner)];
    let own = place(STREAM, HEIGHT_OWNER);
    assert_eq!(
        read(
            std::slice::from_ref(&height),
            &bound(own.clone()),
            &["height"]
        ),
        Some(Dimension::Parameter(bind("height")))
    );
    assert_eq!(
        read(std::slice::from_ref(&height), &bound(own.clone()), &[]),
        None
    );
    assert_eq!(
        read(&[length("height", 11.0)], &bound(own.clone()), &["height"]),
        None
    );
    let unitless = super::super::tests::parameter("height", Some(OWNER), "10", "", 10.0);
    assert_eq!(read(&[unitless], &bound(own.clone()), &["height"]), None);
    for stranger in [place(STREAM, HEIGHT_OWNER + 1), place(&other, HEIGHT_OWNER)] {
        assert_eq!(
            read(std::slice::from_ref(&height), &bound(stranger), &["height"]),
            None
        );
    }
    assert_eq!(
        read(
            &[height, length("twin", 10.0)],
            &[("height", own.clone()), ("twin", own)],
            &["height", "twin"]
        ),
        None
    );
}

#[test]
fn path_text_keeps_a_non_cap_size_as_a_typed_native_option() {
    let mut model = model();
    let SketchGeometry::Text(stored) = &mut model.entities[4].geometry else {
        panic!("unexpected branch")
    };
    stored.font_family = "Monotxt_IV50".to_owned();
    let SketchTextLayout::TextexTag { placement, .. } = &mut stored.layout else {
        panic!("unexpected branch")
    };
    *placement = None;
    model.constraints = vec![related(
        "path",
        SketchConstraintDefinition::TextPath {
            text: eid("text"),
            path: eid("line"),
            glyph_transforms: vec![Transform::identity()],
        },
    )];
    let (out, losses) = restated(&model, &NO_INCIDENCE);
    let entity = out.entities.iter().find(|e| e.id == eid("text")).unwrap();
    let EntityDefinition::Defined { form, .. } = &entity.definition else {
        panic!("text")
    };
    let EntityForm::Text(label) = form.as_ref() else {
        panic!("typed text")
    };
    assert_eq!(
        label.layout,
        Some(TextLayout::Path {
            curve: eid("line"),
            reversed: None
        })
    );
    assert_eq!(label.text.height, None);
    assert_eq!(
        entity
            .native_options
            .get(&cadmpeg_ir::codec_name!("f3d:text_height")),
        Some(&NativeOption::Length(Dimension::Literal(
            Length::new(10.0).unwrap()
        )))
    );
    assert!(out.constraints.is_empty());
    assert!(names(
        &losses,
        F3dLossCode::SketchTextStyleUnprojected,
        entity.id.as_str()
    ));
}

#[test]
fn coincidence_groups_chain_points_and_anchor_curves_with_the_source_record() {
    let mut model = model();
    model.entities.push(point("p2", 1.0));
    let mut group = related(
        "group",
        SketchConstraintDefinition::Coincident {
            entities: vec![eid("line"), eid("p0"), eid("p1")],
        },
    );
    let provenance = format!("{STREAM}:sketch-relation#7");
    group.native_ref = Some(provenance.clone());
    model.constraints = vec![
        group,
        related(
            "chain",
            SketchConstraintDefinition::CoincidentLoci {
                loci: vec![at("p0"), at("p1"), at("p2")],
            },
        ),
    ];
    let (out, losses) = restated(&model, &NO_INCIDENCE);
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(out.constraints.len(), 4);
    assert_eq!(out.constraints[0].id.as_str(), constraint("group"));
    assert_ne!(out.constraints[0].id, out.constraints[1].id);
    for record in &out.constraints[..2] {
        assert_eq!(record.native_ref.as_ref().unwrap().as_str(), provenance);
    }
    for (record, (a, b)) in
        out.constraints
            .iter()
            .zip([("p0", "line"), ("p0", "p1"), ("p0", "p1"), ("p1", "p2")])
    {
        assert_eq!(
            record.relation,
            SketchRelation::Coincident {
                a: Operand::Entity(eid(a)),
                b: Operand::Entity(eid(b))
            }
        );
    }
}

#[test]
fn a_group_without_a_known_point_or_with_an_unresolved_operand_stays_native() {
    let mut model = model();
    model.entities.push(drawn("other", line_to(15.0)));
    model.constraints = vec![
        related(
            "curves",
            SketchConstraintDefinition::Coincident {
                entities: vec![eid("line"), eid("circle"), eid("other")],
            },
        ),
        related(
            "missing",
            SketchConstraintDefinition::Coincident {
                entities: vec![eid("p0"), eid("line"), eid("unknown")],
            },
        ),
        related(
            "unplaced",
            SketchConstraintDefinition::CoincidentLoci {
                loci: vec![at("p0"), at("p1"), SketchLocus::Start(eid("circle"))],
            },
        ),
        related(
            "opaque",
            native("coincident", &["p0", "p1", "line"], vec![]),
        ),
    ];
    let (out, losses) = restated(&model, &NO_INCIDENCE);
    assert_eq!(out.constraints.len(), model.constraints.len());
    for record in out.constraints {
        assert!(matches!(record.relation, SketchRelation::Native { .. }));
        assert!(names(
            &losses,
            F3dLossCode::DesignSketchRelationNative,
            record.id.as_str()
        ));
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

    assert_eq!(out.entities.len(), 6);
    let text = out
        .entities
        .iter()
        .find(|candidate| candidate.id.as_str() == entity("text"))
        .unwrap();
    let EntityDefinition::Defined { form, solved: None } = &text.definition else {
        panic!("an unsolved text entity: {:#?}", text.definition);
    };
    let EntityForm::Text(label) = form.as_ref() else {
        panic!("typed sketch text");
    };
    assert_eq!(label.text.content.as_str(), "A");
    assert_eq!(label.text.font.as_ref().unwrap().as_str(), "Arial");
    assert_eq!(
        label.text.height,
        Some(Dimension::Literal(Length::new(10.0).unwrap()))
    );
    assert_eq!(label.text.horizontal, Some(TextAlign::Start));
    assert_eq!(label.text.vertical, Some(TextAlign::End));
    assert_eq!(
        label.text.angle,
        Some(Dimension::Literal(Angle::new(0.0).unwrap()))
    );
    assert_eq!(
        roles_of(&out, "text:anchor"),
        [role("text", DefiningRole::Anchor)]
    );
    assert!(!names(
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
            sides: None,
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
            sides: None,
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

fn in_scope(keys: &[&str]) -> Vec<cadmpeg_ir::design::parameter::DesignParameter> {
    in_scope_of(&stated(), keys)
}

fn in_scope_of(
    stated: &[Parameter],
    keys: &[&str],
) -> Vec<cadmpeg_ir::design::parameter::DesignParameter> {
    let definitions = BTreeMap::from([(String::new(), crate::tree::file_root_id())]);
    super::super::parameters::project(
        stated,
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
        driving: None,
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
    assert!(out
        .spatial_entities
        .iter()
        .all(|entity| entity.construction == Some(false)));
    for entity in &out.spatial_entities {
        assert!(names(
            &losses,
            F3dLossCode::SketchSpatialConstructionAssumed,
            entity.id.as_str()
        ));
    }
    let mut curves = [true, false].map(|construction| SketchCurveIdentity {
        id: format!("{STREAM}:curve#{}", if construction { 10 } else { 11 }),
        record_index: if construction { 10 } else { 11 },
        owner_reference: Some(20),
        geometry_group: None,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "301".to_owned(),
        )
        .unwrap(),
        byte_offset: 0,
        geometry_offset: 0,
        entity_genesis: None,
        primary_id: std::num::NonZeroU64::new(1).unwrap(),
        secondary_id: 0,
        geometry: Some(
            SketchCurveGeometry::line(
                Point3::new(0.0, 0.0, 0.0),
                rise,
                cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        ),
        planar_z_noise: None,
        tail_marker: None,
        construction: Some(construction),
        fixed: None,
    });
    for (entity, curve) in model.spatial_entities.iter_mut().zip(&curves) {
        entity.native_ref = Some(curve.id.clone());
    }
    crate::design::sketch_project::retain_construction(&mut curves, &[], &[]);
    let incidence = super::Incidence::from_records(&curves, &[]);
    let (decoded, decoded_losses) = restated(&model, &incidence);
    assert_eq!(
        decoded
            .spatial_entities
            .iter()
            .map(|entity| entity.construction)
            .collect::<Vec<_>>(),
        vec![Some(true), Some(false)]
    );
    for entity in &decoded.spatial_entities {
        assert!(!names(
            &decoded_losses,
            F3dLossCode::SketchSpatialConstructionAssumed,
            entity.id.as_str()
        ));
    }

    assert!(out.records.is_empty());
    assert!(names(
        &losses,
        F3dLossCode::DesignSketchRelationNative,
        &constraint("group")
    ));
}

fn spatial_length(driving: Option<bool>) -> (Sketches, super::Incidence) {
    let mut model = model();
    model.planar.clear();
    model.entities.clear();
    model.constraints.clear();
    let sketch = SpatialSketchId::mint(SPATIAL).unwrap();
    let id = |key: &str| {
        SpatialSketchEntityId::mint(format!("f3d:model:spatial-sketch-entity#20:{key}"))
    };
    let drawn = |key: &str, geometry: Option<SpatialSketchGeometry>| {
        SpatialSketchEntity::new(id(key).unwrap(), sketch.clone(), geometry.unwrap())
            .with_native_ref(Some(format!("{STREAM}:sketch-{key}")))
    };
    let [start, end] = [Point3::new(0.0, 0.0, 1.0), Point3::new(0.0, 0.0, 8.0)];
    model.spatial = vec![SpatialSketch {
        id: sketch.clone(),
        name: None,
        visible: None,
        profiles: Vec::new(),
        native_ref: None,
    }];
    model.spatial_entities = vec![
        drawn("line", SpatialSketchGeometry::line(start, end)),
        drawn("end", SpatialSketchGeometry::point(end)),
        drawn("start", SpatialSketchGeometry::point(start)),
    ];
    model.spatial_constraints = vec![SpatialSketchConstraint {
        id: SketchConstraintId::mint(constraint("length")).unwrap(),
        sketch,
        definition: SpatialSketchConstraintDefinition::LineLength {
            entity: id("line").unwrap(),
            parameter: bind("gap"),
        },
        driving,
        native_ref: None,
    }];
    let [line, start, end] = ["line", "start", "end"].map(|key| format!("{STREAM}:sketch-{key}"));
    let incidence = super::Incidence::new(
        [(line.as_str(), 1)],
        [
            (start.as_str(), &[1][..], false),
            (end.as_str(), &[1], false),
        ],
    );
    (model, incidence)
}

#[test]
fn a_driven_dimension_of_a_spatial_sketch_binds_a_driven_parameter() {
    let (model, incidence) = spatial_length(Some(false));
    let (out, losses) = restated(&model, &incidence);
    let SketchRelation::Distance { value, .. } = &out.spatial_constraints[0].relation else {
        panic!("a distance: {:#?}", out.spatial_constraints);
    };
    assert_eq!(*value, Dimension::Parameter(bind("gap")));
    let [parameter] = out.parameters.as_slice() else {
        panic!("one parameter: {:#?}", out.parameters);
    };
    assert_eq!(parameter.id, bind("gap"));
    assert!(matches!(parameter.definition, ParameterDefinition::Driven));
    assert!(!names(
        &losses,
        F3dLossCode::DesignSketchDimensionUnbound,
        &constraint("length")
    ));
}

#[test]
fn the_length_of_a_spatial_line_is_the_distance_of_the_points_at_its_ends() {
    let (mut model, incidence) = spatial_length(None);
    let point = |key: &str| {
        Operand::Entity(
            SpatialSketchEntityId::mint(format!("f3d:model:spatial-sketch-entity#20:{key}"))
                .unwrap(),
        )
    };
    let (out, losses) = restated(&model, &incidence);
    assert_eq!(
        out.spatial_constraints[0].relation,
        SketchRelation::Distance {
            a: point("start"),
            b: point("end"),
            along: Some(DistanceAxis::Aligned),
            doubled: None,
            sides: None,
            value: Dimension::Literal(Length::new(7.0).unwrap()),
        }
    );
    assert!(names(
        &losses,
        F3dLossCode::DesignSketchDimensionUnbound,
        &constraint("length")
    ));
    model.spatial_entities.pop();
    let (out, _) = restated(&model, &incidence);
    assert!(matches!(
        out.spatial_constraints[0].relation,
        SketchRelation::Length { .. }
    ));
}

#[test]
fn a_spatial_line_along_a_model_axis_is_parallel_to_that_axis() {
    let (mut model, incidence) = spatial_length(None);
    let line = SpatialSketchEntityId::mint("f3d:model:spatial-sketch-entity#20:line").unwrap();
    let length = model.spatial_constraints.pop().unwrap();
    let slope = std::f64::consts::FRAC_1_SQRT_2;
    model.spatial_constraints = [
        ("x", [1.0, 0.0, 0.0]),
        ("y", [0.0, -1.0, 0.0]),
        ("z", [0.0, 0.0, 1.0]),
        ("x-back", [-1.0, 0.0, 0.0]),
        ("y-back", [0.0, 1.0, 0.0]),
        ("z-back", [0.0, 0.0, -1.0]),
        ("slope", [0.0, slope, slope]),
    ]
    .into_iter()
    .map(|(key, [x, y, z])| SpatialSketchConstraint {
        id: SketchConstraintId::mint(constraint(key)).unwrap(),
        definition: SpatialSketchConstraintDefinition::ParallelToDirection {
            entity: line.clone(),
            direction: UnitVector3::new(Vector3::new(x, y, z)).unwrap(),
        },
        ..length.clone()
    })
    .collect();
    let (out, losses) = restated(&model, &incidence);
    let along = |entity| SketchRelation::Parallel {
        a: Operand::Entity(line.clone()),
        b: Operand::Model(Box::new(OrderedSelection::one(
            Anchor::Input,
            Picked::new(PickTarget::Principal {
                entity,
                container: None,
            }),
        ))),
    };
    let relations = out
        .spatial_constraints
        .iter()
        .map(|constraint| &constraint.relation)
        .collect::<Vec<_>>();
    let [axes @ .., native] = relations.as_slice() else {
        panic!("no relations");
    };
    let expected = [
        PrincipalEntity::XAxis,
        PrincipalEntity::YAxis,
        PrincipalEntity::ZAxis,
        PrincipalEntity::XAxis,
        PrincipalEntity::YAxis,
        PrincipalEntity::ZAxis,
    ]
    .map(along);
    assert_eq!(axes, expected.iter().collect::<Vec<_>>());
    assert!(matches!(native, SketchRelation::Native { .. }));
    let of = |code: F3dLossCode| {
        losses
            .iter()
            .filter(|loss| loss.code == code.kind())
            .collect::<Vec<_>>()
    };
    assert_eq!(of(F3dLossCode::SketchSpatialAxisAssumed).len(), 1);
    assert_eq!(of(F3dLossCode::DesignSketchRelationNative).len(), 1);
    assert!(names(
        &losses,
        F3dLossCode::DesignSketchRelationNative,
        &constraint("slope")
    ));
}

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
fn spatial_point_without_construction_flag_charges_no_loss_and_surface_charges_loss() {
    let mut model = model();
    model.planar.clear();
    let sketch = SpatialSketchId::mint(SPATIAL).unwrap();
    model.spatial = vec![SpatialSketch {
        id: sketch.clone(),
        name: Some("Path".to_owned()),
        visible: None,
        profiles: Vec::new(),
        native_ref: None,
    }];
    let point = SpatialSketchEntity::new(
        SpatialSketchEntityId::mint("f3d:model:spatial-sketch-entity#20:pt").unwrap(),
        sketch.clone(),
        SpatialSketchGeometry::point(Point3::new(0.0, 0.0, 0.0)).unwrap(),
    );
    let surface_geometry = cadmpeg_ir::geometry::nurbs::BsplineSurface::new(
        1,
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![0.0, 0.0, 1.0, 1.0],
        vec![
            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
            vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
        ],
    )
    .unwrap();
    let surface = SpatialSketchEntity::new(
        SpatialSketchEntityId::mint("f3d:model:spatial-sketch-entity#20:surf").unwrap(),
        sketch,
        SpatialSketchGeometry::NurbsSurface {
            surface: surface_geometry,
        },
    );
    model.spatial_entities = vec![point, surface];
    let (decoded, losses) = restated(&model, &super::Incidence::default());
    assert_eq!(decoded.spatial_entities.len(), 2);
    assert_eq!(decoded.spatial_entities[0].construction, Some(false));
    assert_eq!(decoded.spatial_entities[1].construction, Some(false));
    assert!(!names(
        &losses,
        F3dLossCode::SketchSpatialConstructionAssumed,
        decoded.spatial_entities[0].id.as_str()
    ));
    assert!(names(
        &losses,
        F3dLossCode::SketchSpatialConstructionAssumed,
        decoded.spatial_entities[1].id.as_str()
    ));
}

#[test]
fn a_spatial_elliptical_arc_is_its_ellipse_and_a_curve_without_one_states_its_kind() {
    let mut model = model();
    model.planar.clear();
    model.entities.clear();
    model.constraints.clear();
    let sketch = SpatialSketchId::mint(SPATIAL).unwrap();
    let stored = |key: &str, geometry| {
        SpatialSketchEntity::new(
            SpatialSketchEntityId::mint(format!("f3d:model:spatial-sketch-entity#20:{key}"))
                .unwrap(),
            sketch.clone(),
            geometry,
        )
    };
    let arc = SpatialSketchGeometry::ellipse(
        Point3::new(0.0, 0.0, 0.0),
        [
            cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
            cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
        ],
        [
            cadmpeg_ir::scalar::PositiveLength::new(4.0).unwrap(),
            cadmpeg_ir::scalar::PositiveLength::new(2.0).unwrap(),
        ],
        Some([Angle::new(0.5).unwrap(), Angle::new(1.5).unwrap()]),
    )
    .unwrap();
    model.spatial = vec![SpatialSketch {
        id: sketch.clone(),
        name: None,
        visible: None,
        profiles: Vec::new(),
        native_ref: None,
    }];
    model.spatial_entities = vec![
        stored("arc", arc),
        stored("curve", SpatialSketchGeometry::Native { kind: "curve" }),
    ];
    model.spatial_constraints.clear();

    let (out, losses) = restated(&model, &NO_INCIDENCE);
    let [arc, native] = out.spatial_entities.as_slice() else {
        panic!("two entities: {:#?}", out.spatial_entities);
    };
    let EntityDefinition::Free(cadmpeg_ir::design::ops::sketch::SpatialCurve::Bounded(bounded)) =
        &arc.definition
    else {
        panic!("a bounded curve: {arc:#?}");
    };
    let cadmpeg_ir::geometry::InlineCurve::Ellipse(ellipse) = &bounded.carrier else {
        panic!("an ellipse: {bounded:#?}");
    };
    assert_eq!(
        [ellipse.major_radius().get(), ellipse.minor_radius().get()],
        [4.0, 2.0]
    );
    assert_eq!(
        bounded.range.map(|range| [range.lower(), range.upper()]),
        Some([0.5, 1.5])
    );
    assert!(matches!(
        &native.definition,
        EntityDefinition::Defined { form, solved: None }
            if matches!(**form, EntityForm::Native(_))
    ));
    assert!(names(
        &losses,
        F3dLossCode::DesignSketchEntityNative,
        native.id.as_str()
    ));
    assert!(!names(
        &losses,
        F3dLossCode::DesignSketchEntityNative,
        arc.id.as_str()
    ));
}

#[test]
fn a_driven_parameter_keeps_a_name_that_only_another_owner_holds() {
    let (model, incidence) = spatial_length(Some(false));
    let mut held = cadmpeg_ir::design::parameter::DesignParameter::driven(
        bind("elsewhere"),
        ROOT.clone(),
        FeatureId::mint("f3d:design:feature#elsewhere").unwrap(),
        cadmpeg_ir::design::units::Quantity::LENGTH,
        None,
    );
    held.name = cadmpeg_core::text::NonBlankString::new("gap".to_owned());
    let mut features = [unresolved_sketch(OWNER)];
    let mut out = super::Sketches::default();
    super::project(
        &scope_with(&model, &incidence, &BTreeSet::new(), &[&held]),
        &mut features,
        &mut out,
        &mut Vec::new(),
    )
    .expect("the session admits the evaluation");
    let [minted] = out.parameters.as_slice() else {
        panic!("one parameter: {:#?}", out.parameters);
    };
    assert_eq!(
        minted
            .name
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        Some("gap")
    );
}
