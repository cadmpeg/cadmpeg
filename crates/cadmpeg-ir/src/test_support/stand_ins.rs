// SPDX-License-Identifier: Apache-2.0
//! Builders that the tests of `document::read::stand_ins` in
//! cadmpeg-ir and cadmpeg-check share.

use crate::design::configuration::{Arrangement, ArrangementKind, Overrides};
use crate::design::container::{Container, OrderedKind, Rollback};
use crate::design::evaluation::EvaluationStatus;
use crate::design::feature::{FeatureOperation, OperationFamily};
use crate::design::ops::sketch::{
    EntityDefinition, Operand, Planar, PlanarCurve, Sketch, SketchConstraint, SketchEntity,
    SketchPlane, SketchRelation, SketchSolve,
};
use crate::design::refs::Member;
use crate::give_up::stand_in;
use crate::products::{Occurrence, ProductDefinition};
use crate::test_support::design::{document, id, parameter};
use crate::units::FinitePoint2;
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_core::text::NonBlankString;
use serde_json::Value;
use std::collections::BTreeMap;

pub fn fixture() -> Value {
    let mut ir = document();
    let mut other = crate::examples::unit_cube().unwrap().geometry;
    let text = json::to_value(&other).unwrap().to_string();
    other = serde_json::from_str(&text.replace(":cube:", ":other:")).unwrap();
    let body = other.bodies[0].id.clone();
    ir.geometry.append(other);
    let root = ir
        .model
        .product_definitions
        .iter_mut()
        .find(|definition| ProductDefinition::is_root(definition))
        .unwrap();
    root.bodies.push(body);
    for key in ["a", "b"] {
        root.occurrences.push(id("occurrence", key));
        ir.model.occurrences.push(Occurrence::new(
            id("occurrence", key),
            id("definition", "part"),
            None,
        ));
    }
    let design = &mut ir.design;
    let mut sketch = design.features[0].clone();
    let mut nested = sketch.clone();
    sketch.id = id("feature", "sketch");
    sketch.definition.operation = FeatureOperation::Sketch(id("sketch", "profile"));
    nested.id = id("feature", "nested");
    nested.definition.operation = FeatureOperation::unresolved(OperationFamily::Chamfer);
    design.features[0].definition.operation = json::from_value(json!({
        "kind": "extrude",
        "value": {
            "profile": {
                "at": {"kind": "input"},
                "picks": {"kind": "named", "value": [
                    {"target": {"kind": "sketch", "value": "test:design:sketch#profile"}}
                ]}
            },
            "output": {}, "native_options": {}, "source_settings": {}
        }
    }))
    .unwrap();
    design.features.extend([sketch, nested]);
    let Container::Ordered { members, .. } = &mut design.containers[0] else {
        panic!("the fixture's timeline");
    };
    members.insert(0, Member::Feature(id("feature", "sketch")));
    members.insert(1, Member::Container(id("container", "nested")));
    design.containers.push(Container::Ordered {
        name: None,
        id: id("container", "nested"),
        kind: OrderedKind::Timeline,
        members: vec![Member::Feature(id("feature", "nested"))],
        folders: Vec::new(),
        rollback: Some(Rollback::End),
        placement: None,
    });
    design.sketches.push(Sketch {
        loops: Vec::new(),
        id: id("sketch", "profile"),
        owner: id("feature", "sketch"),
        name: None,
        plane: SketchPlane::Block,
        origin: None,
        solve: SketchSolve {
            state: None,
            status: EvaluationStatus::Current,
        },
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    });
    let point = |x: f64| FinitePoint2::new(crate::math::Point2::new(x, 0.0)).unwrap();
    design.sketch_entities.push(SketchEntity::<Planar> {
        id: id("sketch-entity", "line"),
        sketch: id("sketch", "profile"),
        definition: EntityDefinition::Free(PlanarCurve::Line {
            start: point(0.0),
            end: point(1.0),
        }),
        roles: Vec::new(),
        construction: None,
        centerline: None,
        native: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    });
    design.sketch_constraints.push(SketchConstraint::<Planar> {
        id: id("sketch-constraint", "horizontal"),
        sketch: id("sketch", "profile"),
        relation: SketchRelation::Horizontal {
            a: Operand::Entity(id("sketch-entity", "line")),
            b: None,
        },
        name: None,
        active: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    });
    design.arrangements.push(Arrangement {
        id: id("arrangement", "shown"),
        scope: id("definition", "part"),
        name: NonBlankString::new("shown"),
        kind: Some(ArrangementKind::Display),
        configuration: None,
        overrides: Overrides::default(),
        appearances: Vec::new(),
        moves: Vec::new(),
        nested: Vec::new(),
        native_ref: None,
        unstated: None,
    });
    let mut width = parameter("width", crate::design::units::ValueKind::Boolean);
    width.owner = Some(crate::design::parameter::ParameterOwner::Feature(id(
        "feature", "extrude",
    )));
    design.parameters.push(width);
    ir.finalize();
    json::to_value(&ir).unwrap()
}

pub fn record_id(arena: &str, record: &Value) -> String {
    let id = stand_in::id_path(arena)
        .split('.')
        .fold(record, |value, key| &value[key]);
    id.as_str().unwrap().to_owned()
}

pub fn record<'v>(value: &'v mut Value, arena: &str, key: &str) -> &'v mut Value {
    let (home, field) = arena.split_once('.').unwrap();
    value[home][field]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|record| record_id(arena, record).ends_with(key))
        .unwrap_or_else(|| panic!("{arena} holds {key}"))
}

pub fn at<'v>(value: &'v mut Value, path: &str) -> &'v mut Value {
    path.split('.').fold(value, |value, key| &mut value[key])
}

#[derive(Clone, Copy, PartialEq)]
pub enum Break {
    Type,
    Member,
    Arm,
}

impl Break {
    pub const ALL: [Self; 3] = [Self::Type, Self::Member, Self::Arm];

    pub fn apply(self, record: &mut Value, path: &str) -> Option<&'static str> {
        let (holder, member) = match path.rsplit_once('.') {
            Some((holder, member)) => (at(record, holder), member),
            None => (record, path),
        };
        match self {
            Self::Type => {
                holder[member] = json!([[7]]);
                return Some("decode/record.unreadable");
            }
            Self::Member => holder["later_member"] = json!(1),
            Self::Arm => {
                let value = &mut holder[member];
                if ["kind", "sense", "status"].contains(&member) {
                    *value = json!("later_arm");
                } else if value.get("kind").is_some() {
                    value["kind"] = json!("later_arm");
                } else {
                    return None;
                }
            }
        }
        Some("decode/record.undecoded")
    }
}
