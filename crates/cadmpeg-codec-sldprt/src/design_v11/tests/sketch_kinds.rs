// SPDX-License-Identifier: Apache-2.0
//! The sketches a timeline feature owns besides a placed planar sketch: a
//! block definition, a spatial sketch, a sketch read from the records of one
//! configuration's lane, a reference dimension whose parameter the tree
//! does not list, a reference-dimension parameter no dimension binds, a
//! relation on a curve locus the sketch does not store, a curve point two
//! point entities hold alike, the center record a circle names, the operands
//! of a native relation, and a coincidence of one point entity with itself
//! (§5.2, §6.1).

use cadmpeg_core::serde_erase::json;
use cadmpeg_test_support::ids::mint;

use cadmpeg_ir::design::construction::ScalarDimension;
use cadmpeg_ir::design::container::{Container, UnorderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::ops::sketch::{
    EntityDefinition, Operand, Planar, SketchPlane, SketchRelation,
};
use cadmpeg_ir::design::parameter::{ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::{Anchor, PickTarget, Picks};
use cadmpeg_ir::document::CadIr;

use super::outside_history::project_read;
use super::part_with_history;
use super::sketch_and_extrude;
use crate::design_read::nodes::Role;
use crate::design_read::DesignRead;
use crate::loss::SldprtLossCode;

const EPS_VALUE: f64 = 1.0e-9;

const SKETCH: &str = "sldprt:model:sketch#test";

fn bind_diameter(read: &mut DesignRead, parameter: &str) {
    use crate::design_read::relations::SketchConstraintDefinitionInput as Kind;
    let constraint = read
        .sketch_constraints
        .iter_mut()
        .find(|constraint| constraint.id.as_str() == "sldprt:model:sketch-constraint#test:4")
        .unwrap();
    let Kind::Diameter { entity, .. } = constraint.definition.kind() else {
        panic!("diameter")
    };
    constraint.definition = Kind::Diameter {
        entity: entity.clone(),
        parameter: cadmpeg_ir::design::ids::ParameterId::mint(parameter).unwrap(),
    }
    .try_into()
    .unwrap();
    constraint.driving = Some(false);
}

fn entity_id(key: &str) -> cadmpeg_ir::design::ids::SketchEntityId {
    cadmpeg_ir::design::ids::SketchEntityId::mint(format!("sldprt:model:sketch-entity#test:{key}"))
        .unwrap()
}

fn add_constraint(
    read: &mut DesignRead,
    id: &str,
    kind: crate::design_read::relations::SketchConstraintDefinitionInput,
) {
    read.sketch_constraints
        .push(crate::design_read::relations::SketchConstraint {
            id: cadmpeg_ir::design::ids::SketchConstraintId::mint(id).unwrap(),
            sketch: cadmpeg_ir::design::ids::SketchId::mint(SKETCH).unwrap(),
            definition: kind.try_into().unwrap(),
            driving: None,
            native_ref: None,
        });
}

fn add_center_points(read: &mut DesignRead) {
    use crate::design_read::sketches::{
        SketchEntity, SketchGeometry, SketchGeometryDefinition as Geometry,
    };
    for key in ["center0", "center1"] {
        read.sketch_entities.push(
            SketchEntity::new(
                entity_id(key),
                cadmpeg_ir::design::ids::SketchId::mint(SKETCH).unwrap(),
                SketchGeometry::try_from(Geometry::Point {
                    position: cadmpeg_ir::math::Point2::new(25.0, 15.0),
                })
                .unwrap(),
            )
            .with_native_ref(Some(format!("native:{key}"))),
        );
    }
}

fn has_group(ir: &CadIr) -> bool {
    ir.design.containers.iter().any(|container| {
        matches!(
            container,
            Container::Unordered {
                kind: UnorderedKind::Group,
                ..
            }
        )
    })
}

fn in_timeline(ir: &CadIr, feature: &FeatureId) -> bool {
    ir.design.containers.iter().any(|container| {
        matches!(container, Container::Ordered { members, .. }
            if members.contains(&Member::Feature(feature.clone())))
    })
}

#[test]
fn a_block_definition_is_a_sketch_without_a_plane_that_its_timeline_feature_owns() {
    let (mut ir, native, mut read) = sketch_and_extrude();
    let node = read
        .nodes
        .iter_mut()
        .find(|node| node.name.as_deref() == Some("Sketch1"))
        .unwrap();
    let owner = node.id.clone();
    node.role = Role::Block(Some(read.sketches[0].id.clone()));
    project_read(
        &mut ir,
        &read,
        &native.feature_histories,
        &native.feature_input_lanes,
    );

    let sketch = ir
        .design
        .sketches
        .iter()
        .find(|sketch| sketch.id.as_str() == SKETCH)
        .unwrap();
    assert_eq!(sketch.plane, SketchPlane::Block);
    assert_eq!(sketch.owner, owner);
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.id == owner)
        .unwrap();
    assert_eq!(
        feature.definition.operation,
        FeatureOperation::Sketch(sketch.id.clone())
    );
    assert!(in_timeline(&ir, &owner), "{:#?}", ir.design.containers);
    assert!(!has_group(&ir), "{:#?}", ir.design.containers);
}

/// `docs/formats/sldprt.md`, "Sketch objects": a dimension with an operand or a parameter that the
/// design does not name states no relation, and a loss counts it.
#[test]
fn a_dimension_without_a_named_operand_or_parameter_is_counted() {
    use crate::design_read::relations::RowDimension;

    let (mut ir, native, mut read) = sketch_and_extrude();
    let sketch = read.sketches[0].id.clone();
    read.sketch_constraints.clear();
    let dimension = |key: &str, name: &str, operands| RowDimension {
        id: mint(&format!("sldprt:model:sketch-constraint#dimension:{key}")),
        sketch: sketch.clone(),
        class: "sgPntPntDist".to_owned(),
        name: name.to_owned(),
        value: None,
        measure: Some(1),
        operands,
        sides: None,
        direction: None,
    };
    read.row_relations.dimensions = vec![
        dimension("operand", "D1", None),
        dimension("parameter", "D99", Some(Vec::new())),
    ];
    let losses = project_read(
        &mut ir,
        &read,
        &native.feature_histories,
        &native.feature_input_lanes,
    );
    let code = SldprtLossCode::DesignSketchDimensionUnstated.kind();
    let note = losses.iter().find(|note| note.code == code);
    let note = note.expect("a loss for the dimensions");
    assert!(note.message.starts_with("2 "), "{note:#?}");
}

/// `docs/formats/sldprt.md`, "Sketch objects": the relation code says whether a distance is a doubled
/// one, and a dimension whose value the geometry does not have is stated and charged.
#[test]
fn a_dimension_of_another_value_than_the_geometry_is_stated_and_charged() {
    use crate::design_read::relations::{ArrayKind, RowDimension, RowPlace};
    use cadmpeg_ir::design::ops::sketch::SketchRelation;
    use cadmpeg_ir::design::stated_relation::SketchLocus;

    const ID: &str = "sldprt:model:sketch-constraint#dimension:sized";
    let stated = |value: f64, measure: u32, lines: [usize; 2]| {
        let (mut ir, native, mut read) = sketch_and_extrude();
        read.sketch_constraints.clear();
        let place = |line: usize| {
            let entity = mint(&format!("sldprt:model:sketch-entity#test:l{line}"));
            (ArrayKind::Line, RowPlace::Own(SketchLocus::Entity(entity)))
        };
        read.row_relations.dimensions = vec![RowDimension {
            id: mint(ID),
            sketch: read.sketches[0].id.clone(),
            class: "sgLLDist".to_owned(),
            name: "D1".to_owned(),
            value: Some(value),
            measure: Some(measure),
            operands: Some(lines.map(place).to_vec()),
            sides: None,
            direction: None,
        }];
        let losses = project_read(
            &mut ir,
            &read,
            &native.feature_histories,
            &native.feature_input_lanes,
        );
        let unstated = SldprtLossCode::DesignSketchDimensionUnstated.kind();
        assert!(losses.iter().all(|note| note.code != unstated));
        let mut constraints = ir.design.sketch_constraints.iter();
        let found = constraints.find(|constraint| constraint.id.as_str() == ID);
        let SketchRelation::Distance { doubled, value, .. } =
            &found.expect("a stated dimension").relation
        else {
            panic!("a distance");
        };
        assert!(matches!(value, Dimension::Parameter(_)));
        let differs = SldprtLossCode::DesignSketchDimensionDiffers.kind();
        let differs = losses.iter().any(|note| note.code == differs);
        (*doubled, differs)
    };
    assert_eq!(stated(0.05, 1, [1, 3]), (None, false));
    assert_eq!(stated(0.03, 1, [0, 2]), (None, false));
    assert_eq!(stated(0.03, 41, [0, 2]), (Some(true), true));
}

#[test]
fn a_spatial_sketch_is_the_operation_of_its_timeline_feature() {
    const SPATIAL: &str = "sldprt:model:spatial-sketch#path";
    use crate::design_read::relations::SketchNativeOperand;
    use crate::design_read::spatial_sketches::{
        SpatialSketch, SpatialSketchConstraint, SpatialSketchConstraintDefinitionInput as Kind,
        SpatialSketchEntity, SpatialSketchGeometry, SpatialSketchGeometryDefinition as Geometry,
    };
    use cadmpeg_ir::design::ids::SpatialSketchConstraintId;
    use cadmpeg_ir::design::ids::{SpatialSketchEntityId, SpatialSketchId};
    use cadmpeg_ir::math::Point3;
    const UNAPPLIED: &str = "sldprt:feature-input:relation-instance#path:2";

    let ir = part_with_history(
        br#"<Keywords Name="Block"><Feature Name="Front" id="2"/><Feature Name="Top" id="3"/><Feature Name="Right" id="4"/><Sketch Name="Origin" Type="OriginProfileFeature" id="106"/><Sketch Name="Sketch1" Type="3DSketch" id="8"><Dimension Name="D1">50</Dimension><Dimension Name="D2">30</Dimension><Dimension Name="D3">&lt;MOD-DIAM&gt;10</Dimension></Sketch><Extrusion Name="Boss" Type="BossExtrude" id="7"><Dimension Name="D1">10</Dimension></Extrusion></Keywords>"#,
        &[("moRefPlane_c", "Front", 2), ("moRefPlane_c", "Top", 3), ("moRefPlane_c", "Right", 4), ("moOriginProfileFeature_c", "Origin", 106), ("mo3DProfileFeature_c", "Sketch1", 8), ("moExtrusion_c", "Boss", 7)],
    );
    let (mut ir, mut read) = super::state_zero::read_fixture_for(ir);
    let native = crate::test_support::native::sldprt_native(&ir);
    let node = read
        .nodes
        .iter_mut()
        .find(|node| node.name.as_deref() == Some("Sketch1"))
        .unwrap();
    let owner = node.id.clone();
    let spatial = SpatialSketchId::mint(SPATIAL).unwrap();
    node.role = Role::SpatialSketch(Some(spatial.clone()));
    let length = read
        .parameters
        .iter()
        .find(|parameter| parameter.owner.as_ref() == Some(&owner) && parameter.name == "D1")
        .unwrap()
        .id
        .clone();
    read.sketches.clear();
    read.sketch_entities.clear();
    read.sketch_constraints.clear();
    read.spatial_sketches.push(SpatialSketch {
        id: spatial.clone(),
        name: Some("Sketch1".into()),
        configuration: None,
        native_ref: None,
    });
    let line = mint::<SpatialSketchEntityId>("sldprt:model:spatial-sketch-entity#path:l");
    let point = mint::<SpatialSketchEntityId>("sldprt:model:spatial-sketch-entity#path:p");
    read.spatial_sketch_entities = vec![
        SpatialSketchEntity::new(
            line.clone(),
            spatial.clone(),
            SpatialSketchGeometry::try_from(Geometry::Line {
                start: Point3::new(0.0, 0.0, 0.0),
                end: Point3::new(0.0, 30.0, 40.0),
            })
            .unwrap(),
        )
        .with_construction(false),
        SpatialSketchEntity::new(
            point.clone(),
            spatial.clone(),
            SpatialSketchGeometry::try_from(Geometry::Point {
                position: Point3::new(50.0, 0.0, 0.0),
            })
            .unwrap(),
        )
        .with_construction(true)
        .with_native_ref(Some("point".into())),
        SpatialSketchEntity::new(
            mint::<SpatialSketchEntityId>("sldprt:model:spatial-sketch-entity#path:unread"),
            spatial.clone(),
            SpatialSketchGeometry::try_from(Geometry::Line {
                start: Point3::new(0.0, 0.0, 0.0),
                end: Point3::new(10.0, 0.0, 0.0),
            })
            .unwrap(),
        ),
    ];
    for (suffix, geometry, construction) in [
        (
            "point-ordinary",
            Geometry::Point {
                position: Point3::new(1.0, 2.0, 3.0),
            },
            Some(false),
        ),
        (
            "point-unread",
            Geometry::Point {
                position: Point3::new(4.0, 5.0, 6.0),
            },
            None,
        ),
        (
            "path-construction",
            Geometry::Line {
                start: Point3::new(1.0, 0.0, 0.0),
                end: Point3::new(2.0, 0.0, 0.0),
            },
            Some(true),
        ),
    ] {
        let mut entity = SpatialSketchEntity::new(
            SpatialSketchEntityId::mint(format!("{SPATIAL}:{suffix}")).unwrap(),
            spatial.clone(),
            SpatialSketchGeometry::try_from(geometry).unwrap(),
        );
        entity.construction = construction;
        read.spatial_sketch_entities.push(entity);
    }
    let constraint = |key: &str, kind: Kind| SpatialSketchConstraint {
        id: SpatialSketchConstraintId::mint(format!("sldprt:model:sketch-constraint#path:{key}"))
            .unwrap(),
        sketch: spatial.clone(),
        definition: kind.try_into().unwrap(),
        driving: None,
        native_ref: None,
    };
    read.spatial_sketch_constraints = vec![
        constraint(
            "0",
            Kind::PointLineDistance {
                point,
                line,
                parameter: length.clone(),
            },
        ),
        constraint(
            "1",
            Kind::Native {
                native_kind: cadmpeg_core::nonblank_literal!("sgCoincident"),
                parameter: None,
                operands: vec![
                    SketchNativeOperand {
                        native_kind: cadmpeg_core::nonblank_literal!("point"),
                        object_index: None,
                        native_ref: Some("point".into()),
                    },
                    SketchNativeOperand {
                        native_kind: cadmpeg_core::nonblank_literal!("line"),
                        object_index: Some(4),
                        native_ref: None,
                    },
                ],
            },
        ),
    ];
    let mut unapplied = constraint(
        "2",
        Kind::Native {
            native_kind: cadmpeg_core::nonblank_literal!("sgPntPntDist"),
            parameter: Some(length.clone()),
            operands: vec![SketchNativeOperand {
                native_kind: cadmpeg_core::nonblank_literal!("point"),
                object_index: Some(0),
                native_ref: None,
            }],
        },
    );
    unapplied.native_ref = Some(UNAPPLIED.to_owned());
    read.spatial_sketch_constraints.push(unapplied);
    read.row_relations.unapplied.insert(UNAPPLIED.to_owned());
    let losses = project_read(
        &mut ir,
        &read,
        &native.feature_histories,
        &native.feature_input_lanes,
    );

    let [sketch] = ir.design.spatial_sketches.as_slice() else {
        panic!("one spatial sketch: {:#?}", ir.design.spatial_sketches);
    };
    assert_eq!(sketch.id.as_str(), SPATIAL);
    assert_eq!(sketch.owner, owner);
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.id == owner)
        .unwrap();
    assert_eq!(
        feature.definition.operation,
        FeatureOperation::SpatialSketch(sketch.id.clone())
    );
    // The extrusion takes the whole sketch as its profile.
    let extrusions =
        ir.design
            .features
            .iter()
            .filter_map(|feature| match &feature.definition.operation {
                FeatureOperation::Extrude(extrude) => Some(&extrude.profile.picks),
                _ => None,
            });
    let [Picks::Named(profile)] = extrusions.collect::<Vec<_>>()[..] else {
        panic!("one extrusion with a named profile")
    };
    let whole = PickTarget::FeatureResult(owner.clone());
    assert!(matches!(profile.as_slice(), [pick] if pick.target == whole));
    assert!(in_timeline(&ir, &owner));
    assert!(!has_group(&ir), "{:#?}", ir.design.containers);
    assert_eq!(ir.design.spatial_sketch_entities.len(), 6);
    assert_eq!(
        ir.design
            .spatial_sketch_entities
            .iter()
            .map(|entity| entity.construction)
            .collect::<Vec<_>>(),
        vec![Some(false), Some(true), None, Some(false), None, Some(true)]
    );
    for entity in &ir.design.spatial_sketch_entities {
        assert!(matches!(entity.definition, EntityDefinition::Free(_)));
    }
    let [constraint, native] = ir.design.spatial_sketch_constraints.as_slice() else {
        panic!("two constraints");
    };
    let SketchRelation::Native { kind, operands, .. } = &native.relation else {
        panic!("a native relation: {:?}", native.relation);
    };
    assert_eq!(kind.as_str(), "sldprt:sgCoincident");
    let [Operand::Entity(point), Operand::Model(_)] = operands.as_slice() else {
        panic!("the point and an operand no entity states: {operands:?}");
    };
    assert_eq!(point.as_str(), "sldprt:model:spatial-sketch-entity#path:p");
    assert!(
        losses.iter().any(
            |note| note.code == SldprtLossCode::DesignSketchRelationNative.kind()
                && note.message.contains(native.id.as_str())
        ),
        "{losses:#?}"
    );
    let not_applied = SldprtLossCode::DesignSketchRelationNotApplied.kind();
    let not_applied = losses.iter().find(|note| note.code == not_applied);
    let not_applied = not_applied.expect("a loss for the dimension that is not applied");
    assert!(not_applied.message.contains("path:2"), "{not_applied:#?}");
    let SketchRelation::Distance {
        value: Dimension::Parameter(parameter),
        ..
    } = &constraint.relation
    else {
        panic!("a distance bound to D1: {:?}", constraint.relation);
    };
    assert_eq!(parameter, &length);
}

#[test]
fn a_reference_dimension_of_a_spatial_sketch_binds_a_driven_parameter() {
    use crate::classification::FeatureInputRelationFamily;
    use crate::design_read::parameters::{Parameter, ParameterValue};
    use crate::design_read::spatial_sketches::SpatialSketch;
    use crate::records::{
        FeatureInputOperand, FeatureInputOperandKind, FeatureInputRelationInstance,
        FeatureInputScalar, FeatureInputScalarRole,
    };
    use cadmpeg_ir::design::ids::{ParameterId, SpatialSketchId};

    let ir = part_with_history(
        br#"<Keywords Name="Block"><Feature Name="Front" id="2"/><Feature Name="Top" id="3"/><Feature Name="Right" id="4"/><Sketch Name="Origin" Type="OriginProfileFeature" id="106"/><Sketch Name="Sketch1" Type="3DSketch" id="8"><Dimension Name="D1">50</Dimension><Dimension Name="D2">30</Dimension><Dimension Name="D3">&lt;MOD-DIAM&gt;10</Dimension></Sketch><Extrusion Name="Boss" Type="BossExtrude" id="7"><Dimension Name="D1">10</Dimension></Extrusion></Keywords>"#,
        &[("moRefPlane_c", "Front", 2), ("moRefPlane_c", "Top", 3), ("moRefPlane_c", "Right", 4), ("moOriginProfileFeature_c", "Origin", 106), ("mo3DProfileFeature_c", "Sketch1", 8), ("moExtrusion_c", "Boss", 7)],
    );
    let (mut ir, mut read) = super::state_zero::read_fixture_for(ir);
    let native = crate::test_support::native::sldprt_native(&ir);
    let spatial = SpatialSketch {
        id: mint::<SpatialSketchId>("sldprt:model:spatial-sketch#path"),
        name: Some("Sketch1".into()),
        configuration: None,
        native_ref: None,
    };
    let node = read
        .nodes
        .iter_mut()
        .find(|node| node.name.as_deref() == Some("Sketch1"))
        .unwrap();
    node.role = Role::SpatialSketch(Some(spatial.id.clone()));
    let (owner, feature_ref) = (node.id.clone(), node.native_ref.clone());
    let measured = Parameter {
        id: mint::<ParameterId>("sldprt:model:parameter#reference"),
        owner: None,
        ordinal: 0,
        name: "RD1".into(),
        expression: String::new(),
        display: None,
        value: Some(ParameterValue::Length(
            cadmpeg_ir::scalar::Length::new(7.0).unwrap(),
        )),
        dependencies: Vec::new(),
        properties: std::collections::BTreeMap::new(),
        pmi: None,
        native_ref: Some("measured".into()),
    };
    let mut lanes = native.feature_input_lanes.clone();
    let parent = lanes[0].id.clone();
    lanes[0].scalars.push(FeatureInputScalar {
        id: "measured".into(),
        parent: parent.clone(),
        feature_ref: Some(feature_ref.clone()),
        ordinal: 900,
        offset: 900,
        object_id: None,
        name: "name".into(),
        value: cadmpeg_ir::scalar::FiniteReal::new(0.007),
        role: FeatureInputScalarRole::Display,
        operands: Vec::new(),
        archive_class: None,
        archive_object_id: None,
    });
    lanes[0]
        .relation_instances
        .push(FeatureInputRelationInstance {
            id: "relation".into(),
            parent,
            ordinal: 900,
            offset: 900,
            family: FeatureInputRelationFamily::PointLineDistance,
            class_ref: "class".into(),
            feature_ref,
            scalars: crate::records::relation_scalars::RelationScalars::from_refs(
                vec!["measured".into()],
                None,
                Some("measured".into()),
            )
            .unwrap(),
            operands: [0, 1]
                .map(|index| FeatureInputOperand {
                    offset: u64::from(index),
                    reference_ref: format!("reference-{index}"),
                    kind: FeatureInputOperandKind::E1,
                    entity_index: index,
                    entity_ref: None,
                })
                .to_vec(),
        });
    read.parameters.push(measured.clone());
    crate::resolved_features::relation_geometry::project_spatial_relation_bindings(
        &mut read.spatial_sketch_constraints,
        &mut read.spatial_sketch_entities,
        std::slice::from_ref(&spatial),
        &read.nodes,
        &read.parameters,
        &lanes,
    );
    read.sketches.clear();
    read.sketch_entities.clear();
    read.sketch_constraints.clear();
    read.spatial_sketches.push(spatial);
    project_read(
        &mut ir,
        &read,
        &native.feature_histories,
        &native.feature_input_lanes,
    );

    let [constraint] = ir.design.spatial_sketch_constraints.as_slice() else {
        panic!(
            "one constraint: {:#?}",
            ir.design.spatial_sketch_constraints
        );
    };
    let SketchRelation::Native { values, .. } = &constraint.relation else {
        panic!("a native relation: {constraint:#?}");
    };
    assert_eq!(
        *values,
        [ScalarDimension::Length(Dimension::Parameter(
            measured.id.clone()
        ))]
    );
    let held = ir
        .design
        .parameters
        .iter()
        .find(|held| held.id == measured.id)
        .expect("the parameter of the reference dimension");
    assert_eq!(held.definition, ParameterDefinition::Driven);
    assert_eq!(
        held.owner,
        Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(
            owner
        ))
    );
}

#[test]
fn a_reference_dimension_on_several_circles_states_no_equality() {
    use crate::design_read::relations::SketchConstraintDefinitionInput as Kind;
    use crate::design_read::sketches::{
        SketchEntity, SketchGeometry, SketchGeometryDefinition as Geometry,
    };
    const REFERENCE: &str = "sldprt:model:parameter#reference";
    const DIAMETER: &str = "sldprt:model:sketch-constraint#test:4";
    let (mut ir, native, mut read) = sketch_and_extrude();
    let other = Geometry::Circle {
        center: cadmpeg_ir::math::Point2::new(10.0, 15.0),
        radius: cadmpeg_ir::scalar::Length::new(5.0).unwrap(),
    };
    read.sketch_entities.push(SketchEntity::new(
        entity_id("other"),
        cadmpeg_ir::design::ids::SketchId::mint(SKETCH).unwrap(),
        SketchGeometry::try_from(other).unwrap(),
    ));
    let parameter = cadmpeg_ir::design::ids::ParameterId::mint(REFERENCE).unwrap();
    let mut reference = read.parameters[0].clone();
    reference.id = parameter.clone();
    reference.name = "RD1".into();
    reference.owner = None;
    reference.value = Some(crate::design_read::parameters::ParameterValue::Length(
        cadmpeg_ir::scalar::Length::new(10.0).unwrap(),
    ));
    read.parameters.push(reference);
    let constraint = read
        .sketch_constraints
        .iter_mut()
        .find(|constraint| constraint.id.as_str() == DIAMETER)
        .unwrap();
    constraint.driving = Some(false);
    constraint.definition = Kind::RepeatedDiameter {
        entities: vec![entity_id("hole"), entity_id("other")],
        parameter: parameter.clone(),
    }
    .try_into()
    .unwrap();
    project_read(
        &mut ir,
        &read,
        &native.feature_histories,
        &native.feature_input_lanes,
    );

    let stated = ir
        .design
        .sketch_constraints
        .iter()
        .filter(|constraint| constraint.id.as_str().starts_with(DIAMETER))
        .collect::<Vec<_>>();
    let [diameter] = stated.as_slice() else {
        panic!("one relation: {stated:#?}");
    };
    let SketchRelation::Native {
        operands, values, ..
    } = &diameter.relation
    else {
        panic!("a native relation: {diameter:#?}");
    };
    assert_eq!(
        *operands,
        ["hole", "other"].map(|key| Operand::Entity(entity_id(key)))
    );
    assert_eq!(
        *values,
        [ScalarDimension::Length(Dimension::Parameter(
            parameter.clone()
        ))]
    );
    let held = ir
        .design
        .parameters
        .iter()
        .find(|held| held.id == parameter)
        .unwrap();
    assert_eq!(held.definition, ParameterDefinition::Driven);
}

#[test]
fn a_reference_dimension_parameter_no_sketch_dimension_binds_is_driven() {
    const BOUND: &str = "sldprt:model:parameter#reference:1:2";
    const UNBOUND: &str = "sldprt:model:parameter#reference:1:3";
    const ORPHAN: &str = "sldprt:model:parameter#reference:1:4";
    let (mut ir, native, mut read) = sketch_and_extrude();
    let template = read.parameters[0].clone();
    let owner = template.owner.as_ref().unwrap().as_str().to_owned();
    let absent = format!("{}#absent", owner.split_once('#').unwrap().0);
    for (id, name, feature) in [
        (BOUND, "D1@reference", owner.as_str()),
        (UNBOUND, "D2@reference", owner.as_str()),
        (ORPHAN, "D3@reference", absent.as_str()),
    ] {
        let mut reference = template.clone();
        reference.id = cadmpeg_ir::design::ids::ParameterId::mint(id).unwrap();
        reference.owner = Some(FeatureId::mint(feature).unwrap());
        reference.name = name.into();
        reference.value = Some(crate::design_read::parameters::ParameterValue::Length(
            cadmpeg_ir::scalar::Length::new(6.5).unwrap(),
        ));
        reference.expression = "<MOD-DIAM>6.5mm".into();
        reference.display = Some(crate::design_read::parameters::DimensionDisplay::Diameter);
        reference.properties = std::collections::BTreeMap::from([(
            cadmpeg_core::nonblank_literal!("sldprt_relation_parameter_role"),
            "reference".into(),
        )]);
        read.parameters.push(reference);
    }
    bind_diameter(&mut read, BOUND);
    let losses = project_read(
        &mut ir,
        &read,
        &native.feature_histories,
        &native.feature_input_lanes,
    );

    let stated = |id: &str| {
        ir.design
            .parameters
            .iter()
            .find(|parameter| parameter.id.as_str() == id)
    };
    assert_eq!(
        stated(BOUND).map(|parameter| &parameter.definition),
        Some(&ParameterDefinition::Driven)
    );
    let unbound = stated(UNBOUND).expect("the unbound reference parameter is stated");
    assert_eq!(unbound.definition, ParameterDefinition::Driven);
    assert_eq!(
        unbound.owner,
        Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(
            json::from_value::<FeatureId>(cadmpeg_core::json!(owner)).unwrap()
        ))
    );
    assert_eq!(
        unbound
            .name
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        Some("D2@reference")
    );
    assert_eq!(
        unbound.kind,
        Some(cadmpeg_ir::design::units::ValueKind::Quantity(
            cadmpeg_ir::design::units::Quantity::LENGTH
        ))
    );
    let Some(ParameterValue::Number(value)) = &unbound.value else {
        panic!("a length: {unbound:#?}");
    };
    assert!((value.get() - 6.5).abs() < EPS_VALUE, "{unbound:#?}");
    assert_eq!(
        unbound.display,
        Some(cadmpeg_ir::design::parameter::DimensionDisplay::Diameter)
    );
    assert!(stated(ORPHAN).is_none());
    let charged = losses
        .iter()
        .filter(|note| note.code == SldprtLossCode::DesignParameterReferenceUnbound.kind())
        .collect::<Vec<_>>();
    let [note] = charged.as_slice() else {
        panic!("one unbound-reference note: {losses:#?}");
    };
    assert!(
        note.message
            .contains(&format!("{ORPHAN} = <MOD-DIAM>6.5mm")),
        "{note:#?}"
    );
    assert!(!note.message.contains(UNBOUND), "{note:#?}");
}

#[test]
fn a_relation_on_the_start_of_a_circle_states_the_circle_and_is_charged() {
    const ON: &str = "sldprt:model:sketch-constraint#test:on";
    use crate::design_read::relations::SketchConstraintDefinitionInput as Kind;
    use cadmpeg_ir::design::stated_relation::SketchLocus;
    let (mut ir, native, mut read) = sketch_and_extrude();
    add_constraint(
        &mut read,
        ON,
        Kind::PointOnObject {
            point: SketchLocus::Start(entity_id("hole")),
            entity: entity_id("l0"),
        },
    );
    let losses = project_read(
        &mut ir,
        &read,
        &native.feature_histories,
        &native.feature_input_lanes,
    );

    assert!(
        ir.design
            .sketch_constraints
            .iter()
            .any(|constraint| constraint.id.as_str() == ON),
        "{:#?}",
        ir.design.sketch_constraints
    );
    assert!(
        losses.iter().any(
            |note| note.code == SldprtLossCode::DesignSketchLocusUnplaced.kind()
                && note.message.contains(ON)
        ),
        "{losses:#?}"
    );
}

#[test]
fn two_points_at_the_center_of_a_circle_leave_the_center_to_a_minted_point_with_a_loss() {
    let (mut ir, native, mut read) = sketch_and_extrude();
    add_center_points(&mut read);
    let losses = project_read(
        &mut ir,
        &read,
        &native.feature_histories,
        &native.feature_input_lanes,
    );

    let roleless = |key: &str| {
        ir.design
            .sketch_entities
            .iter()
            .find(|entity| entity.id.as_str().ends_with(key))
            .unwrap()
            .roles
            .is_empty()
    };
    assert!(roleless(":center0") && roleless(":center1"));
    assert!(
        losses.iter().any(
            |note| note.code == SldprtLossCode::DesignSketchLocusAmbiguous.kind()
                && note.message.contains("test:hole")
                && note.message.contains("test:center0")
                && note.message.contains("test:center1")
        ),
        "{losses:#?}"
    );
}

#[test]
fn a_circle_that_names_its_center_record_gives_the_center_to_that_point() {
    let (mut ir, native, mut read) = sketch_and_extrude();
    add_center_points(&mut read);
    read.sketch_entities
        .iter_mut()
        .find(|entity| entity.id() == &entity_id("hole"))
        .unwrap()
        .center_ref = Some("native:center1".into());
    let losses = project_read(
        &mut ir,
        &read,
        &native.feature_histories,
        &native.feature_input_lanes,
    );

    let roles = |key: &str| {
        ir.design
            .sketch_entities
            .iter()
            .find(|entity| entity.id.as_str().ends_with(key))
            .unwrap()
            .roles
            .clone()
    };
    assert!(roles(":center0").is_empty());
    assert_eq!(
        roles(":center1"),
        vec![cadmpeg_ir::design::ops::sketch::EntityRole {
            of: mint::<cadmpeg_ir::design::ids::SketchEntityId>(
                "sldprt:model:sketch-entity#test:hole"
            ),
            role: cadmpeg_ir::design::ops::sketch::DefiningRole::Center,
        }]
    );
    assert!(
        losses
            .iter()
            .all(|note| note.code != SldprtLossCode::DesignSketchLocusAmbiguous.kind()),
        "{losses:#?}"
    );
}

#[test]
fn a_native_relation_states_each_operand_of_its_record() {
    const NATIVE: &str = "sldprt:model:sketch-constraint#test:native";
    use crate::design_read::relations::{
        SketchConstraintDefinitionInput as Kind, SketchNativeOperand,
    };
    let (mut ir, native, mut read) = sketch_and_extrude();
    let operand = |kind: &str, object_index, native_ref: Option<&str>| SketchNativeOperand {
        native_kind: cadmpeg_core::text::NonBlankString::new(kind).unwrap(),
        object_index,
        native_ref: native_ref.map(str::to_owned),
    };
    add_constraint(
        &mut read,
        NATIVE,
        Kind::Native {
            native_kind: cadmpeg_core::nonblank_literal!("sldprt:sketch-relation:9"),
            native_flags: None,
            native_properties: std::collections::BTreeMap::default(),
            entities: vec![entity_id("a")],
            parameter: None,
            operands: vec![
                operand("sldprt:relation-operand:point", Some(0), Some("native:a")),
                operand(
                    "sldprt:relation-operand:point:unresolved",
                    Some(7),
                    Some("native:gone"),
                ),
                operand("sldprt:relation-operand:unknown:unresolved", Some(2), None),
            ],
        },
    );
    let losses = project_read(
        &mut ir,
        &read,
        &native.feature_histories,
        &native.feature_input_lanes,
    );

    let relation = &ir
        .design
        .sketch_constraints
        .iter()
        .find(|constraint| constraint.id.as_str() == NATIVE)
        .unwrap_or_else(|| panic!("{losses:#?}"))
        .relation;
    let SketchRelation::Native { operands, .. } = relation else {
        panic!("a native relation: {relation:#?}");
    };
    let picked = |operand: &Operand<Planar>| {
        let Operand::Model(selection) = operand else {
            return None;
        };
        assert_eq!(selection.at, Anchor::Input);
        let Picks::Named(picks) = &selection.picks else {
            return None;
        };
        let [pick] = picks.as_slice() else {
            return None;
        };
        assert_eq!(pick.target, PickTarget::Native { within: None });
        pick.native.as_ref().map(|name| name.value.clone())
    };
    let [a, gone, unknown] = operands.as_slice() else {
        panic!("three operands: {operands:#?}");
    };
    assert_eq!(
        a,
        &Operand::Entity(mint::<cadmpeg_ir::design::ids::SketchEntityId>(
            "sldprt:model:sketch-entity#test:a"
        ))
    );
    assert_eq!(
        picked(gone),
        Some(NativeNameValue::Text(
            cadmpeg_core::text::NonBlankString::new("native:gone").unwrap()
        ))
    );
    assert_eq!(picked(unknown), Some(NativeNameValue::Integers(vec![2])));
}

#[test]
fn a_relation_row_of_flag_one_is_no_relation_of_the_design() {
    const ROW: &str = "sldprt:model:sketch-constraint#test:row";
    use crate::design_read::relations::SketchConstraintDefinitionInput as Kind;
    for (flag, stays) in [(0, true), (1, false)] {
        let (mut ir, native, mut read) = sketch_and_extrude();
        add_constraint(
            &mut read,
            ROW,
            Kind::Native {
                native_kind: cadmpeg_core::nonblank_literal!("sldprt:sketch-relation:9"),
                native_flags: Some(flag),
                native_properties: std::collections::BTreeMap::default(),
                entities: vec![entity_id("a")],
                parameter: None,
                operands: Vec::new(),
            },
        );
        let losses = project_read(
            &mut ir,
            &read,
            &native.feature_histories,
            &native.feature_input_lanes,
        );
        let charged = |code: SldprtLossCode| {
            losses
                .iter()
                .any(|note| note.code == code.kind() && note.message.contains(ROW))
        };
        let mut relations = ir.design.sketch_constraints.iter();
        assert_eq!(
            [
                relations.any(|relation| relation.id.as_str() == ROW),
                charged(SldprtLossCode::DesignSketchRelationNative),
                charged(SldprtLossCode::DesignSketchRelationNotApplied),
            ],
            [stays, stays, !stays],
            "{losses:#?}"
        );
    }
}

#[test]
fn a_coincidence_of_two_ends_one_point_holds_is_charged_and_not_restated() {
    const SAME: &str = "sldprt:model:sketch-constraint#test:0";
    let (mut ir, native, read) = sketch_and_extrude();
    let losses = project_read(
        &mut ir,
        &read,
        &native.feature_histories,
        &native.feature_input_lanes,
    );

    assert!(ir
        .design
        .sketch_constraints
        .iter()
        .all(|constraint| constraint.id.as_str() != SAME));
    assert!(
        losses.iter().any(|note| note.code
            == SldprtLossCode::DesignSketchRelationSinglePoint.kind()
            && note.message.contains(SAME)),
        "{losses:#?}"
    );
}

#[test]
fn an_arc_angle_a_coradial_pair_and_a_repeated_diameter_state_their_operands_and_values() {
    use crate::design_read::relations::SketchConstraintDefinitionInput as Kind;
    use crate::design_read::sketches::{
        SketchEntity, SketchGeometry, SketchGeometryDefinition as Geometry,
    };
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::{Angle, Length, PositiveAngle};
    let entity = |key: &str| format!("sldprt:model:sketch-entity#test:{key}");
    let (mut ir, native, mut read) = sketch_and_extrude();
    let sketch = cadmpeg_ir::design::ids::SketchId::mint(SKETCH).unwrap();
    for (key, geometry) in [
        (
            "other",
            Geometry::Circle {
                center: Point2::new(10.0, 15.0),
                radius: Length::new(5.0).unwrap(),
            },
        ),
        (
            "quarter",
            Geometry::Arc {
                center: Point2::new(25.0, 15.0),
                radius: Length::new(5.0).unwrap(),
                start_angle: Angle::new(0.0).unwrap(),
                end_angle: Angle::new(std::f64::consts::FRAC_PI_2).unwrap(),
            },
        ),
    ] {
        read.sketch_entities.push(
            SketchEntity::new(
                entity_id(key),
                sketch.clone(),
                SketchGeometry::try_from(geometry).unwrap(),
            )
            .with_construction(true),
        );
    }
    let constraint = read
        .sketch_constraints
        .iter_mut()
        .find(|constraint| constraint.id.as_str() == "sldprt:model:sketch-constraint#test:4")
        .unwrap();
    let Kind::Diameter { parameter, .. } = constraint.definition.kind() else {
        panic!("diameter")
    };
    let diameter = parameter.clone();
    constraint.definition = Kind::RepeatedDiameter {
        entities: vec![entity_id("hole"), entity_id("other")],
        parameter: diameter.clone(),
    }
    .try_into()
    .unwrap();
    add_constraint(
        &mut read,
        "sldprt:model:sketch-constraint#test:angle",
        Kind::ArcAngle {
            entity: entity_id("quarter"),
            angle: PositiveAngle::new(std::f64::consts::FRAC_PI_2).unwrap(),
        },
    );
    add_constraint(
        &mut read,
        "sldprt:model:sketch-constraint#test:coradial",
        Kind::Coradial {
            first: entity_id("hole"),
            second: entity_id("quarter"),
        },
    );
    project_read(
        &mut ir,
        &read,
        &native.feature_histories,
        &native.feature_input_lanes,
    );

    let relation = |key: &str| {
        let id = format!("sldprt:model:sketch-constraint#test:{key}");
        let constraint = ir
            .design
            .sketch_constraints
            .iter()
            .find(|constraint| constraint.id.as_str() == id);
        json::to_value(&constraint.unwrap().relation).unwrap()
    };
    let operand = |key: &str| cadmpeg_core::json!({"kind": "entity", "value": entity(key)});
    let angle = relation("angle");
    assert_eq!(
        angle["value"]["between"],
        cadmpeg_core::json!({"kind": "sweep", "value": entity("quarter")})
    );
    assert_eq!(
        angle["value"]["value"],
        cadmpeg_core::json!({"kind": "literal", "value": std::f64::consts::FRAC_PI_2})
    );
    let concentric = relation("coradial");
    assert_eq!(concentric["kind"], "concentric");
    assert_eq!(concentric["value"]["a"], operand("hole"));
    assert_eq!(concentric["value"]["b"], operand("quarter"));
    let equal = relation("coradial/equal");
    assert_eq!(equal["kind"], "equal");
    assert_eq!(
        equal["value"]["members"],
        cadmpeg_core::json!([operand("hole"), operand("quarter")])
    );
    let repeated = relation("4");
    assert_eq!(repeated["kind"], "radial");
    assert_eq!(repeated["value"]["of"], entity("hole"));
    assert_eq!(repeated["value"]["measure"], "diameter");
    assert_eq!(
        repeated["value"]["value"],
        cadmpeg_core::json!({"kind": "parameter", "value": diameter})
    );
    let equal = relation("4/equal");
    assert_eq!(equal["kind"], "equal");
    assert_eq!(
        equal["value"]["members"],
        cadmpeg_core::json!([operand("hole"), operand("other")])
    );
    super::assert_no_design_findings(&ir);
}

#[test]
fn a_point_at_an_intersection_lies_on_both_curves() {
    use crate::design_read::relations::SketchConstraintDefinitionInput as Kind;
    use cadmpeg_ir::design::ops::sketch::SketchRelation;
    use cadmpeg_ir::design::stated_relation::SketchLocus;
    const ID: &str = "sldprt:model:sketch-constraint#test:cross";
    let (mut ir, native, mut read) = sketch_and_extrude();
    add_constraint(
        &mut read,
        ID,
        Kind::AtIntersection {
            point: SketchLocus::Center(entity_id("hole")),
            first: entity_id("l0"),
            second: entity_id("l1"),
        },
    );
    project_read(
        &mut ir,
        &read,
        &native.feature_histories,
        &native.feature_input_lanes,
    );

    let constraints = &ir.design.sketch_constraints;
    let operands = |id: &str| {
        let held = constraints.iter().find(|held| held.id.as_str() == id);
        match &held.unwrap().relation {
            SketchRelation::Coincident { a, b } => (a.clone(), b.clone()),
            other => panic!("a coincidence, not {other:?}"),
        }
    };
    let (point, first) = operands(ID);
    let (again, second) = operands(&format!("{ID}/coincident/1"));
    assert_eq!(point, again);
    assert_eq!(
        [first, second],
        ["l0", "l1"].map(|key| Operand::Entity(entity_id(key)))
    );
}
