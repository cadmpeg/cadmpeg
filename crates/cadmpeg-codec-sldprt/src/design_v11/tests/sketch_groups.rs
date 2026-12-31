// SPDX-License-Identifier: Apache-2.0
//! The circular patterns that the relation groups of a sketch state.

use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::{Operand, SketchPatternLayout, SketchRelation};
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::design::stated_relation::SketchLocus;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::FinitePoint2;
use cadmpeg_ir::scalar::Length;

use super::*;
use crate::carchive::reader::{WalkedEntry, WalkedForm, WalkedGroup, WalkedMember, WalkedRow};
use crate::design_read::relations::{
    ArrayKind, RowGroup, RowPlace, RowRelation, SketchConstraint, SketchConstraintDefinitionInput,
    SketchNativeOperand,
};
use crate::design_read::sketches::{SketchEntity, SketchGeometry, SketchGeometryDefinition};
use crate::loss::SldprtLossCode;
use crate::resolved_features::relation_table::{row_id, SKETCH_OFFSET};

const LANE: &str = "7";

/// The centers of the instances of a pattern of four about (30, 20), the seed first.
const INSTANCES: [[f64; 2]; 4] = [[30.0, 28.0], [38.0, 20.0], [30.0, 12.0], [22.0, 20.0]];

/// The pattern of a group of one entry of `sides` whose center, `at` in millimetres, no handle
/// names, with the seed as its first entity, and whether the design assumes its center.
/// `instances` are the centers of the circles, and `point` that of the point of the sketch.
fn pattern(
    instances: &[[f64; 2]],
    sides: u16,
    at: [f64; 2],
    point: Option<[f64; 2]>,
) -> (
    Option<Operand<cadmpeg_ir::design::ops::sketch::Planar>>,
    bool,
) {
    pattern_of(instances, sides, at, point, false)
}

/// [`pattern`], of the sketch of the feature or, where `configured`, of a sketch that only another
/// configuration draws.
fn pattern_of(
    instances: &[[f64; 2]],
    sides: u16,
    at: [f64; 2],
    point: Option<[f64; 2]>,
    configured: bool,
) -> (
    Option<Operand<cadmpeg_ir::design::ops::sketch::Planar>>,
    bool,
) {
    let (stated, assumed) = applied_pattern(instances, (sides, sides), at, point, configured);
    let (center, copies) = stated.unzip();
    assert!(copies.is_none_or(|copies| copies == instances.len() - 1));
    (center, assumed)
}

/// [`pattern_of`] with the count of its copies, where the sketch applies the relations of the first
/// `applied` copies.
fn applied_pattern(
    instances: &[[f64; 2]],
    (sides, applied): (u16, u16),
    at: [f64; 2],
    point: Option<[f64; 2]>,
    configured: bool,
) -> (
    Option<(Operand<cadmpeg_ir::design::ops::sketch::Planar>, usize)>,
    bool,
) {
    let keywords = br#"<Keywords Name="Block">
        <Sketch Name="Sketch1" Type="ProfileFeature" id="8">
            <Dimension Name="D1">50</Dimension>
            <Dimension Name="D2">30</Dimension>
            <Dimension Name="D3">10</Dimension>
        </Sketch>
        <Extrusion Name="Boss" Type="BossExtrude" id="7"/>
    </Keywords>"#;
    let classes = [
        ("moProfileFeature_c", "Sketch1", 8),
        ("moExtrusion_c", "Boss", 7),
    ];
    let ir = part_with_history(keywords, &classes);
    let (mut ir, mut read) = super::state_zero::read_fixture_for(ir);
    ir.geometry = Topology::default();
    read.sketch_entities.clear();
    read.sketch_constraints.clear();
    let native = crate::test_support::native::sldprt_native(&ir);
    let mut sketch = read.sketches[0].id.clone();
    if configured {
        let mut nodes = read.nodes.iter();
        let holder = nodes.find(|node| node.owned_sketch().is_some_and(|(id, _)| id == &sketch));
        let record = holder
            .expect("the feature of the sketch")
            .native_ref
            .clone();
        let mut drawn = read.sketches[0].clone();
        drawn.id = mint("sldprt:model:sketch#configured");
        sketch = drawn.id.clone();
        read.sketches.push(drawn);
        let held = (sketch.clone(), record);
        read.row_relations.sketch_features.extend([held]);
    }
    let planar = |[u, v]: [f64; 2]| FinitePoint2::new(Point2::new(u, v)).unwrap();
    let mut entity = |key: String, geometry| {
        let id: SketchEntityId = mint(&format!("sldprt:model:sketch-entity#test:{key}"));
        let geometry = SketchGeometry::try_from(geometry).unwrap();
        let entity = SketchEntity::new(id.clone(), sketch.clone(), geometry);
        read.sketch_entities.push(entity);
        id
    };
    if let Some(point) = point {
        let position = planar(point).get();
        entity(
            "center".to_owned(),
            SketchGeometryDefinition::Point { position },
        );
    }
    for (slot, &center) in (0_u16..).zip(instances) {
        let circle = SketchGeometryDefinition::Circle {
            center: planar(center).get(),
            radius: Length::new(2.0).unwrap(),
        };
        let id = entity(slot.to_string(), circle);
        let place = (sketch.clone(), ArrayKind::Arc, slot);
        read.row_relations.slots.insert(place, id);
    }
    for (copy, _) in (1_usize..).zip(&instances[1..]) {
        let definition = SketchConstraintDefinitionInput::Native {
            native_kind: cadmpeg_core::nonblank_literal!("sldprt:sketch-relation:57"),
            native_flags: Some(0),
            native_properties: std::collections::BTreeMap::new(),
            entities: Vec::new(),
            parameter: None,
            operands: vec![SketchNativeOperand {
                native_kind: cadmpeg_core::nonblank_literal!("sldprt:relation-operand:arc"),
                object_index: Some(0),
                native_ref: None,
            }],
        };
        read.sketch_constraints.push(SketchConstraint {
            id: mint(&row_id(LANE, 100 * copy)),
            sketch: sketch.clone(),
            definition: definition.try_into().unwrap(),
            driving: None,
            native_ref: None,
        });
    }
    let copies = (1_u16..).zip(&instances[1..]).map(|(copy, _)| copy);
    let members = copies.map(|copy| WalkedMember {
        row: WalkedRow {
            at: 100 * usize::from(copy),
            cells: 0,
            place: None,
            applied: copy <= applied,
            index: 0,
            operands: [0, copy]
                .map(|slot| ("sgArcHandle".to_owned(), Some(slot)))
                .into(),
        },
        entry: 0,
        steps: [copy, 0],
    });
    let form = WalkedForm::Polygon {
        ordinal: 0,
        sides,
        circle: None,
        center: None,
        at: at.map(|value| value / 1000.0),
    };
    read.row_relations.groups.push(RowGroup {
        sketch,
        lane: LANE.to_owned(),
        centers: vec![None],
        group: WalkedGroup {
            entries: vec![WalkedEntry {
                id: Some(5),
                count: None,
                form,
            }],
            members: members.collect(),
        },
    });
    let objects = objects(&native.feature_histories, &native.feature_input_lanes);
    let (_, _, typed) = typed_timeline_with_ids(&ir, &native, None, objects, &read, None, no_ids());
    let mut relations = typed.sketches.constraints.iter();
    let center = relations.find_map(|constraint| match &constraint.relation {
        SketchRelation::Pattern(pattern) => match &pattern.layout {
            SketchPatternLayout::Circular { center, .. } => {
                Some((center.clone(), pattern.instances.len()))
            }
            _ => None,
        },
        _ => None,
    });
    let notes = typed.operation_notes();
    let assumed = noted(&notes, SldprtLossCode::DesignSketchPatternCenterAssumed).is_some();
    (center, assumed)
}

/// `docs/formats/sldprt.md`, "Sketch objects": an entry whose relations bind circles is a
/// circular pattern, and turns about the point of the sketch at the stored center.
#[test]
fn a_pattern_without_a_center_handle_turns_about_the_point_at_its_center() {
    let center = [30.0, 20.0];
    let (operand, assumed) = pattern(&INSTANCES, 4, center, Some(center));
    let point: SketchEntityId = mint("sldprt:model:sketch-entity#test:center");
    assert_eq!((operand, assumed), (Some(Operand::Entity(point)), true));
    assert_eq!(
        pattern(&INSTANCES, 4, center, Some([30.0, 21.0])),
        (None, false)
    );
    assert_eq!(pattern(&INSTANCES, 4, center, None), (None, false));
}

#[test]
fn a_pattern_about_the_origin_of_its_sketch_turns_about_the_origin() {
    let instances = INSTANCES.map(|[u, v]| [u - 30.0, v - 20.0]);
    let origin = Some(Operand::Frame(PrincipalEntity::Origin));
    assert_eq!(pattern(&instances, 4, [0.0; 2], None), (origin, true));
}

/// `docs/formats/sldprt.md`, "Sketch objects": a relation of flag `1` binds no member.
#[test]
fn a_member_relation_that_the_sketch_does_not_apply_binds_no_copy() {
    let center = [30.0, 20.0];
    let (stated, _) = applied_pattern(&INSTANCES, (4, 2), center, Some(center), false);
    let point: SketchEntityId = mint("sldprt:model:sketch-entity#test:center");
    assert_eq!(stated, Some((Operand::Entity(point), 2)));
}

/// The rows and the groups of a sketch that only another configuration draws read from the feature
/// whose object holds it.
#[test]
fn a_pattern_of_the_sketch_of_another_configuration_is_stated() {
    let instances = INSTANCES.map(|[u, v]| [u - 30.0, v - 20.0]);
    let origin = Some(Operand::Frame(PrincipalEntity::Origin));
    let stated = pattern_of(&instances, 4, [0.0; 2], None, true);
    assert_eq!(stated, (origin, true));
}

/// The parameter has the value -30 and the result lies 30 to the left of its
/// source, so the offset states the negation of the parameter.
#[test]
fn an_offset_sized_by_a_parameter_of_the_other_sign_states_its_negation() {
    let keywords = br#"<Keywords Name="Block">
        <Sketch Name="Sketch1" Type="ProfileFeature" id="8">
            <Dimension Name="D1">50</Dimension>
            <Dimension Name="D2">-30</Dimension>
            <Dimension Name="D3">10</Dimension>
        </Sketch>
        <Extrusion Name="Boss" Type="BossExtrude" id="7"/>
    </Keywords>"#;
    let classes = [
        ("moProfileFeature_c", "Sketch1", 8),
        ("moExtrusion_c", "Boss", 7),
    ];
    let ir = part_with_history(keywords, &classes);
    let (mut ir, mut read) = super::state_zero::read_fixture_for(ir);
    ir.geometry = Topology::default();
    read.sketch_entities.clear();
    read.sketch_constraints.clear();
    let native = crate::test_support::native::sldprt_native(&ir);
    let sketch = read.sketches[0].id.clone();
    let operands = [("source", 0.0), ("result", 30.0)].map(|(key, v)| {
        let id: SketchEntityId = mint(&format!("sldprt:model:sketch-entity#test:{key}"));
        let line = SketchGeometryDefinition::Line {
            start: Point2::new(0.0, v),
            end: Point2::new(40.0, v),
        };
        let geometry = SketchGeometry::try_from(line).unwrap();
        read.sketch_entities
            .push(SketchEntity::new(id.clone(), sketch.clone(), geometry));
        (ArrayKind::Line, RowPlace::Own(SketchLocus::Entity(id)))
    });
    let definition = SketchConstraintDefinitionInput::Native {
        native_kind: cadmpeg_core::nonblank_literal!("sldprt:sketch-relation:47"),
        native_flags: Some(0),
        native_properties: std::collections::BTreeMap::new(),
        entities: Vec::new(),
        parameter: None,
        operands: [0, 1]
            .map(|object| SketchNativeOperand {
                native_kind: cadmpeg_core::nonblank_literal!("sldprt:relation-operand:line"),
                object_index: Some(object),
                native_ref: None,
            })
            .into(),
    };
    let relation: cadmpeg_ir::design::ids::SketchConstraintId = mint(&row_id(LANE, 100));
    read.sketch_constraints.push(SketchConstraint {
        id: relation.clone(),
        sketch,
        definition: definition.try_into().unwrap(),
        driving: None,
        native_ref: None,
    });
    let row = RowRelation {
        code: SKETCH_OFFSET,
        operands: operands.into(),
        size: Some("D2".to_owned()),
    };
    read.row_relations.rows.insert(relation, row);
    let objects = objects(&native.feature_histories, &native.feature_input_lanes);
    let (_, _, typed) = typed_timeline_with_ids(&ir, &native, None, objects, &read, None, no_ids());
    let distance =
        typed
            .sketches
            .constraints
            .iter()
            .find_map(|constraint| match &constraint.relation {
                SketchRelation::Offset(offset) => Some(offset.distance.clone()),
                _ => None,
            });
    assert!(
        matches!(distance, Some(Dimension::Negated(_))),
        "{distance:?}"
    );
}
