// SPDX-License-Identifier: Apache-2.0
//! What a read keeps of a document when it cannot read one of its records
//! (§3.3): each test states what it loses and what it marks, and the rest is
//! the input's.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_core::text::NonBlankString;
use serde_json::Value;

use super::{codes, listed, read};
use crate::design::configuration::{Arrangement, ArrangementKind, Overrides};
use crate::design::container::{Container, OrderedKind, Rollback};
use crate::design::dimension::Dimension;
use crate::design::edit::EditError;
use crate::design::evaluation::EvaluationStatus;
use crate::design::feature::{FeatureOperation, OperationFamily};
use crate::design::ops::sketch::{
    EntityDefinition, Operand, Planar, PlanarCurve, Sketch, SketchConstraint, SketchEntity,
    SketchPlane, SketchRelation, SketchSolve,
};
use crate::design::refs::Member;
use crate::document::read::{ReadFailure, ReadOptions};
use crate::give_up::stand_in;
use crate::products::{Occurrence, ProductDefinition};
use crate::report::check::Check;
use crate::report::strictness::Strictness;
use crate::scalar::Length;
use crate::units::FinitePoint2;
use crate::validate::design::fixture::{document, id, parameter};
use crate::CadIr;

const UNREAD: &str = "cadir:unread";

/// Two bodies, the second with ids of its own; a part placed twice by the
/// root; a timeline of a sketch, an extrude of it, a fillet, and a nested
/// body of one feature; a parameter; two configurations, the second on the
/// first; an arrangement; and two named faces.
fn fixture() -> Value {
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

/// The arenas of a document, by path.
fn arenas(value: &Value) -> impl Iterator<Item = (String, &Vec<Value>)> {
    ["geometry", "model", "design"]
        .into_iter()
        .flat_map(|home| {
            value[home]
                .as_object()
                .unwrap()
                .iter()
                .filter_map(move |(field, records)| {
                    Some((format!("{home}.{field}"), records.as_array()?))
                })
        })
}

/// The id of a record of the arena at `arena`.
fn record_id(arena: &str, record: &Value) -> String {
    let id = stand_in::id_path(arena)
        .split('.')
        .fold(record, |value, key| &value[key]);
    id.as_str().unwrap().to_owned()
}

/// Each record by its arena and its id. An entry of the name table is keyed
/// by its entity.
fn records(value: &Value) -> BTreeMap<(String, String), Value> {
    arenas(value)
        .flat_map(|(arena, records)| {
            records.iter().map(move |record| {
                let id = if arena == "design.names" {
                    record[0].to_string()
                } else {
                    record_id(&arena, record)
                };
                ((arena.clone(), id), record.clone())
            })
        })
        .collect()
}

/// The record of `value` in the arena at `arena` whose id ends with `key`.
fn record<'v>(value: &'v mut Value, arena: &str, key: &str) -> &'v mut Value {
    let (home, field) = arena.split_once('.').unwrap();
    value[home][field]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|record| record_id(arena, record).ends_with(key))
        .unwrap_or_else(|| panic!("{arena} holds {key}"))
}

fn at<'v>(value: &'v mut Value, path: &str) -> &'v mut Value {
    path.split('.').fold(value, |value, key| &mut value[key])
}

/// The findings of `ir` that are no Info, by message and entity, without the
/// one that names each partial topology record.
fn findings(ir: &CadIr) -> BTreeSet<(String, Option<String>)> {
    crate::validate::validate_neutral(ir)
        .unwrap()
        .findings
        .into_iter()
        .filter(|finding| {
            finding.severity > crate::report::Severity::Info
                && finding.check != Check::TopologyPartial
        })
        .map(|finding| (finding.message, finding.entity))
        .collect()
}

/// What a read of a broken document left of the document.
struct Left {
    ir: CadIr,
    value: Value,
    report: Vec<crate::report::loss::LossNote>,
    /// The ids of the records it does not state.
    lost: BTreeSet<String>,
    /// The ids of the records it states otherwise than the input.
    changed: BTreeSet<String>,
    /// The findings the input does not have.
    findings: BTreeSet<(String, Option<String>)>,
}

/// Reads `broken` in place of `input`.
fn left(input: &Value, broken: &Value) -> Left {
    let result = read(broken.to_string().as_bytes());
    let (ir, report, _) = result.without_sidecar();
    let value = json::to_value(&ir).unwrap();
    let (before, after) = (records(input), records(&value));
    let differing = |keep: &dyn Fn(&(String, String)) -> bool| {
        before
            .keys()
            .filter(|key| keep(key))
            .map(|(_, id)| id.clone())
            .collect::<BTreeSet<_>>()
    };
    let known = findings(&json::from_value(input.clone()).unwrap());
    Left {
        lost: differing(&|key| !after.contains_key(key)),
        changed: differing(&|key| after.get(key).is_some_and(|record| *record != before[key])),
        findings: findings(&ir).difference(&known).cloned().collect(),
        ir,
        value,
        report,
    }
}

/// How a record comes not to read: by damage, or by what a later release adds
/// to its type.
#[derive(Clone, Copy, PartialEq)]
enum Break {
    Type,
    Member,
    Arm,
}

impl Break {
    const ALL: [Self; 3] = [Self::Type, Self::Member, Self::Arm];

    /// Breaks `record` at the value at `path`, or beside it, and returns the
    /// code the read charges: `None` where the value has no arm.
    fn apply(self, record: &mut Value, path: &str) -> Option<&'static str> {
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

/// Reads the fixture with the record of the arena at `arena` whose id ends
/// with `key` broken at `path`, in each way, and asserts that each read
/// charges one entry, which names each lost record and each of `marked`. A
/// member beside an operation leaves its family read.
#[track_caller]
fn without(arena: &str, key: &str, path: &str, marked: &[&str]) -> Vec<Left> {
    let input = fixture();
    let mut reads = Vec::new();
    for how in Break::ALL {
        let mut broken = input.clone();
        let Some(code) = how.apply(record(&mut broken, arena, key), path) else {
            continue;
        };
        if path == "definition.operation" && how == Break::Member {
            continue;
        }
        let left = left(&input, &broken);
        assert_eq!(codes(&left.report), [code], "{:?}", left.report);
        let message = &left.report[0].message;
        let lost: Vec<&str> = left.lost.iter().map(String::as_str).collect();
        let mut dropped = listed(message, "dropped");
        dropped.dedup();
        assert_eq!(dropped, lost, "{message}");
        assert_eq!(listed(message, "marked"), marked, "{message}");
        reads.push(left);
    }
    reads
}

/// The ids of `keys`, each the kind and key of a design record.
fn ids(keys: &[(&str, &str)]) -> BTreeSet<String> {
    keys.iter().map(|(kind, key)| id(kind, key)).collect()
}

fn native_operation() -> Value {
    json!({"kind": "native", "value": {"kind": UNREAD, "native_options": {}, "source_settings": {}}})
}

/// Each stand-in keeps the record's id, owner and children, so no other
/// record goes and no rule breaks.
#[test]
fn a_record_with_a_stand_in_loses_nothing_else() {
    let none = || json!({"parameters": {}, "features": {}, "occurrences": {}, "definitions": {}});
    for (arena, kind, key, path, expected) in [
        (
            "design.features",
            "feature",
            "sketch",
            "definition.operation",
            json!({"id": "test:design:feature#sketch", "definition": {"operation": native_operation()}}),
        ),
        (
            "design.features",
            "feature",
            "extrude",
            "definition.operation",
            json!({"id": "test:design:feature#extrude", "definition": {"operation": native_operation()}}),
        ),
        (
            "design.features",
            "feature",
            "extrude",
            "definition.operation.value",
            json!({"id": "test:design:feature#extrude", "definition": {"operation": {
                "kind": "unresolved",
                "value": {"family": "extrude", "native_options": {}, "source_settings": {}}
            }}}),
        ),
        (
            "design.containers",
            "container",
            "timeline",
            "value.rollback",
            json!({"kind": "unstated", "value": {"id": "test:design:container#timeline", "members": [
                {"kind": "feature", "value": "test:design:feature#extrude"},
                {"kind": "feature", "value": "test:design:feature#fillet"},
                {"kind": "feature", "value": "test:design:feature#sketch"},
                {"kind": "container", "value": "test:design:container#nested"}
            ]}}),
        ),
        (
            "design.containers",
            "container",
            "nested",
            "kind",
            json!({"kind": "unstated", "value": {"id": "test:design:container#nested", "members": [
                {"kind": "feature", "value": "test:design:feature#nested"}
            ]}}),
        ),
        (
            "design.scopes",
            "definition",
            "part",
            "current",
            json!({
                "definition": "test:design:definition#part",
                "roots": ["test:design:container#timeline"],
                "active_arrangements": [], "occurrences": {}, "current": [], "unproduced": [],
                "unstated": "members"
            }),
        ),
        (
            "design.configurations",
            "configuration",
            "base",
            "materials",
            json!({
                "id": "test:design:configuration#base", "scope": "test:design:definition#part",
                "name": "base", "overrides": none(), "active_arrangements": [], "materials": [],
                "unstated": "members"
            }),
        ),
        (
            "design.arrangements",
            "arrangement",
            "shown",
            "moves",
            json!({
                "id": "test:design:arrangement#shown", "scope": "test:design:definition#part",
                "name": "shown", "overrides": none(), "appearances": [], "moves": [], "nested": [],
                "unstated": "members"
            }),
        ),
        (
            "design.parameters",
            "parameter",
            "width",
            "definition",
            json!({
                "id": "test:design:parameter#width", "scope": "test:design:definition#part",
                "owner": {"kind": "feature", "value": "test:design:feature#extrude"},
                "name": "width", "kind": {"kind": "native", "value": UNREAD},
                "definition": {"kind": "expression", "value": {"kind": "source", "value": {
                    "dialect": {"kind": "native", "value": "test"}, "tokens": [], "unplaced": []
                }}},
                "native_options": {}, "source_settings": {}
            }),
        ),
        (
            "design.sketch_entities",
            "sketch-entity",
            "line",
            "definition",
            json!({
                "id": "test:design:sketch-entity#line", "sketch": "test:design:sketch#profile",
                "definition": {"kind": "defined", "value": {"form": {"kind": "native", "value": UNREAD}}},
                "roles": [], "native_options": {}, "source_settings": {}
            }),
        ),
        (
            "design.sketch_constraints",
            "sketch-constraint",
            "horizontal",
            "relation",
            json!({
                "id": "test:design:sketch-constraint#horizontal",
                "sketch": "test:design:sketch#profile",
                "relation": {"kind": "native", "value": {"kind": UNREAD, "operands": [], "values": []}},
                "native_options": {}, "source_settings": {}
            }),
        ),
        (
            "model.product_definitions",
            "definition",
            "part",
            "bom_properties",
            json!({
                "id": "test:design:definition#part", "storage": {"kind": "embedded"},
                "bodies": ["synthetic:cube:body#0"], "occurrences": [], "bom_properties": {},
                "instance_bodies": [], "unstated": "members"
            }),
        ),
    ] {
        let named: String = id(kind, key);
        for left in without(arena, &format!("#{key}"), path, &[&named]) {
            let mut input = fixture();
            *record(&mut input, arena, &format!("#{key}")) = expected.clone();
            let mut value = left.value;
            value["native"] = json!({});
            input["native"] = json!({});
            assert_eq!(value, input, "{arena} {path}");
            assert_eq!(left.findings, BTreeSet::new(), "{arena} {path}");
        }
    }
}

/// A read under `--no-salvage` refuses damage, and accepts what a later
/// release adds (§3.4).
#[test]
fn a_strict_read_accepts_what_a_later_release_adds() {
    let strict = ReadOptions {
        strictness: Strictness {
            pinned: true,
            ..Strictness::default()
        },
        ..ReadOptions::default()
    };
    for (arena, key, path) in [
        ("design.features", "#extrude", "definition.operation.value"),
        ("design.containers", "#nested", "kind"),
        ("geometry.bodies", ":other:body#0", "kind"),
        ("geometry.points", ":point#0", "position"),
    ] {
        for how in Break::ALL {
            let mut broken = fixture();
            let Some(code) = how.apply(record(&mut broken, arena, key), path) else {
                continue;
            };
            let read = CadIr::read(broken.to_string().as_bytes(), &strict);
            if code == "decode/record.undecoded" {
                assert_eq!(codes(&read.unwrap().report), [code], "{arena}");
            } else {
                assert!(
                    matches!(read, Err(ReadFailure::StrictRejected { .. })),
                    "{arena}"
                );
            }
        }
    }
    let mut later = fixture();
    let expected = read(later.to_string().as_bytes()).document;
    for home in ["geometry", "model", "design"] {
        later[home]["later_arena"] = json!([{"id": "test:later:record#1"}]);
    }
    later["later_member"] = json!(1);
    let read = CadIr::read(later.to_string().as_bytes(), &strict).unwrap();
    assert_eq!(read.document, expected);
    assert_eq!(codes(&read.report), ["read/member.ignored"; 4]);
}

#[test]
fn every_feature_that_does_not_read_keeps_its_place() {
    let input = fixture();
    let mut broken = input.clone();
    let mut expected = input.clone();
    let features = broken["design"]["features"].as_array_mut().unwrap();
    for (feature, expected) in features
        .iter_mut()
        .zip(expected["design"]["features"].as_array_mut().unwrap())
    {
        feature["definition"]["operation"] = json!([[7]]);
        *expected = json!({"id": expected["id"], "definition": {"operation": native_operation()}});
    }
    let left = left(&input, &broken);
    assert_eq!(codes(&left.report), ["decode/record.unreadable"; 4]);
    assert_eq!(left.value["design"], expected["design"]);
    assert_eq!(left.findings, BTreeSet::new());
}

#[test]
fn the_stand_ins_of_the_spatial_types_read_as_their_types() {
    use crate::design::ops::sketch::Spatial;

    let id = json!("test:design:record#1");
    let stated = |value: &Value| stand_in::Stated::Value(value.clone());
    let record = |arena| stand_in::stand_in(arena, &mut |_| stated(&id)).unwrap();
    json::from_value::<SketchEntity<Spatial>>(record("design.spatial_sketch_entities")).unwrap();
    json::from_value::<SketchConstraint<Spatial>>(record("design.spatial_sketch_constraints"))
        .unwrap();
}

/// The omitted collections of an operation's payload are stated in it, and
/// not beside its tag.
#[test]
fn the_omitted_collections_of_an_operation_are_read_as_empty() {
    let input = fixture();
    let mut omitted = input.clone();
    let fillet = record(&mut omitted, "design.features", "#fillet");
    let payload = at(fillet, "definition.operation.value")
        .as_object_mut()
        .unwrap();
    payload.remove("native_options").unwrap();
    payload.remove("source_settings").unwrap();
    let left = left(&input, &omitted);
    assert_eq!(codes(&left.report), ["read/spelling.normalized"; 2]);
    assert_eq!(left.value, input);
}

/// A carrier keeps its id as `Unknown`, so nothing built on it goes.
#[test]
fn a_carrier_that_does_not_read_is_unknown_and_loses_nothing_else() {
    let input = fixture();
    for field in ["surfaces", "curves"] {
        let arena = format!("geometry.{field}");
        let named = record_id(&arena, &input["geometry"][field][0]);
        for left in without(&arena, &named, "geometry", &[&named]) {
            assert_eq!(left.changed, BTreeSet::from([named.clone()]));
            assert_eq!(left.findings, BTreeSet::new());
            let mut value = left.value;
            assert_eq!(
                *record(&mut value, &arena, &named),
                json!({"id": named, "geometry": {"kind": "solved", "value": {"kind": "unknown"}}})
            );
        }
    }
    let mut broken = input.clone();
    for surface in broken["geometry"]["surfaces"].as_array_mut().unwrap() {
        surface["geometry"] = json!([[7]]);
    }
    let left = left(&input, &broken);
    assert_eq!(left.lost, BTreeSet::new());
    assert_eq!(
        left.report.len(),
        input["geometry"]["surfaces"].as_array().unwrap().len()
    );
}

/// The construction of a carrier names the carrier, so it stays where the
/// carrier does not read.
#[test]
fn the_construction_of_a_carrier_that_does_not_read_stays() {
    let input = json::to_value(crate::examples::directed_subd_sum().unwrap()).unwrap();
    let construction = input["geometry"]["procedural_surfaces"][0].clone();
    let surface = construction["surface"].as_str().unwrap().to_owned();
    let mut broken = input.clone();
    record(&mut broken, "geometry.surfaces", &surface)["geometry"] = json!([[7]]);
    let left = left(&input, &broken);
    assert_eq!(codes(&left.report), ["decode/record.unreadable"]);
    assert_eq!(left.lost, BTreeSet::new());
    assert_eq!(left.changed, BTreeSet::from([surface]));
    assert_eq!(
        left.value["geometry"]["procedural_surfaces"][0],
        construction
    );
    assert_eq!(left.findings, BTreeSet::new());
}

/// A container with no member list that reads states none, and no rule needs
/// its features in it.
#[test]
fn a_container_with_no_members_stated_states_an_empty_set() {
    let input = fixture();
    let mut broken = input.clone();
    let container = record(&mut broken, "design.containers", "#timeline");
    *container = json!({"kind": "future", "value": {"id": container["value"]["id"].clone()}});
    let left = left(&input, &broken);
    assert_eq!(left.lost, BTreeSet::new());
    assert_eq!(left.changed, ids(&[("container", "timeline")]));
    assert_eq!(
        left.ir
            .design
            .containers
            .iter()
            .find(|container| container.id().as_str().ends_with("#timeline")),
        Some(&Container::Unstated {
            id: id("container", "timeline"),
            members: BTreeSet::new()
        })
    );
    assert_eq!(left.findings, BTreeSet::new());
}

/// A value that resolves through a configuration that does not read is
/// unknown, and never the base value.
#[test]
fn a_value_through_a_configuration_that_does_not_read_is_unknown() {
    let bound = Dimension::<Length>::Parameter(id("parameter", "width"));
    for active in ["base", "large"] {
        let mut input = fixture();
        input["design"]["scopes"][0]["active_configuration"] =
            json!(format!("test:design:configuration#{active}"));
        let mut broken = input.clone();
        record(&mut broken, "design.configurations", "#base")["materials"] = json!(7);
        let left = left(&input, &broken);
        assert_eq!(left.changed, ids(&[("configuration", "base")]));
        assert_eq!(
            left.ir.dimension_value(&bound),
            Err(EditError::Unstated(id("configuration", "base")))
        );
    }
}

/// A record with no stand-in, or whose kept members do not read, goes with
/// what needs it, and each owner that lists it is marked.
#[test]
fn an_occurrence_that_does_not_read_marks_its_owner() {
    let root = "test:model:product-definition#document";
    for left in without("model.occurrences", "#a", "prototype", &[root]) {
        assert_eq!(left.lost, ids(&[("occurrence", "a")]));
        assert_eq!(left.changed, BTreeSet::from([root.to_owned()]));
        assert_eq!(left.findings, BTreeSet::new());
    }
}

#[test]
fn a_body_that_does_not_read_takes_only_its_topology() {
    let input = fixture();
    let root = "test:model:product-definition#document";
    for left in without("geometry.bodies", ":other:body#0", "kind", &[root]) {
        let other: BTreeSet<String> = records(&input)
            .into_keys()
            .map(|(_, id)| id)
            .filter(|id| id.contains(":other:"))
            .collect();
        assert_eq!(left.lost, other);
        assert_eq!(left.changed, BTreeSet::from([root.to_owned()]));
        assert_eq!(left.findings, BTreeSet::new());
    }
}

#[test]
fn a_sketch_that_does_not_read_takes_its_entities_and_unresolves_its_features() {
    let (sketch, extrude): (String, String) = (id("feature", "sketch"), id("feature", "extrude"));
    for left in without("design.sketches", "#profile", "plane", &[&extrude, &sketch]) {
        assert_eq!(
            left.lost,
            ids(&[
                ("sketch", "profile"),
                ("sketch-entity", "line"),
                ("sketch-constraint", "horizontal")
            ])
        );
        assert_eq!(
            left.changed,
            BTreeSet::from([sketch.clone(), extrude.clone()])
        );
        assert_eq!(left.findings, BTreeSet::new());
    }
}

/// The loops and the coedges of `face`.
fn boundary(input: &Value, face: &str) -> BTreeSet<String> {
    let of = |field: &str, member: &str, owners: &BTreeSet<String>| -> BTreeSet<String> {
        input["geometry"][field]
            .as_array()
            .unwrap()
            .iter()
            .filter(|record| owners.contains(record[member].as_str().unwrap()))
            .map(|record| record["id"].as_str().unwrap().to_owned())
            .collect()
    };
    let loops = of("loops", "face", &BTreeSet::from([face.to_owned()]));
    let mut boundary = of("coedges", "owner_loop", &loops);
    boundary.extend(loops);
    boundary
}

/// Each coedge of `value` names as its radial next one a coedge of its edge,
/// and the coedges of an edge form one ring.
fn assert_rings(ir: &CadIr) {
    let next: BTreeMap<&str, &str> = ir
        .geometry
        .coedges
        .iter()
        .map(|coedge| (coedge.id.as_str(), coedge.radial_next.as_str()))
        .collect();
    let named: BTreeSet<&str> = next.values().copied().collect();
    assert_eq!(named, next.keys().copied().collect());
}

/// A face that does not read takes its own boundary and the surface that only
/// it was on. Its neighbours keep theirs, and each ring closes past it.
#[test]
fn a_face_that_does_not_read_marks_its_shell_and_leaves_its_neighbours_whole() {
    let input = fixture();
    let face = input["geometry"]["faces"][0].clone();
    let key = face["id"].as_str().unwrap();
    let shell = face["shell"].as_str().unwrap();
    for left in without("geometry.faces", key, "sense", &[shell]) {
        assert_without_face(&input, &face, &left, &[shell]);
    }
}

/// A face whose shell does not read can be of any shell, so each is marked.
#[test]
fn a_face_whose_shell_does_not_read_marks_every_shell() {
    let input = fixture();
    let face = input["geometry"]["faces"][0].clone();
    let mut broken = input.clone();
    broken["geometry"]["faces"][0]["shell"] = json!([[7]]);
    let shells = ["synthetic:cube:shell#0", "synthetic:other:shell#0"];
    assert_without_face(&input, &face, &left(&input, &broken), &shells);
}

fn assert_without_face(input: &Value, face: &Value, left: &Left, marked: &[&str]) {
    let key = face["id"].as_str().unwrap();
    let mut lost = boundary(input, key);
    lost.extend([key.to_owned(), face["surface"].as_str().unwrap().to_owned()]);
    assert_eq!(left.lost, lost);
    assert_eq!(listed(&left.report[0].message, "marked"), marked);
    assert_rings(&left.ir);
    let (before, after) = (records(input), records(&left.value));
    for changed in &left.changed {
        if marked.contains(&changed.as_str()) {
            continue;
        }
        let record = ("geometry.coedges".to_owned(), changed.clone());
        let mut closed = after[&record].clone();
        closed["radial_next"] = before[&record]["radial_next"].clone();
        assert_eq!(closed, before[&record]);
    }
    assert_eq!(left.findings, BTreeSet::new());
}

#[test]
fn a_region_or_a_shell_that_does_not_read_marks_its_owner() {
    for (arena, key, path, owner) in [
        (
            "geometry.regions",
            ":other:region#0",
            "shells",
            "synthetic:other:body#0",
        ),
        (
            "geometry.shells",
            ":other:shell#0",
            "members",
            "synthetic:other:region#0",
        ),
    ] {
        for left in without(arena, key, path, &[owner]) {
            assert!(left.changed.contains(owner));
            assert!(
                left.lost.iter().all(|id| id.contains(":other:")),
                "{:?}",
                left.lost
            );
            assert_eq!(left.findings, BTreeSet::new(), "{arena}");
        }
    }
}

/// An edge of two uses that loses the record of one of them keeps the other.
#[test]
fn the_ring_of_an_edge_closes_past_a_coedge_that_does_not_read() {
    let input = fixture();
    let coedge = input["geometry"]["coedges"][0].clone();
    let key = coedge["id"].as_str().unwrap();
    let mut broken = input.clone();
    record(&mut broken, "geometry.coedges", key)["sense"] = json!([[7]]);
    let left = left(&input, &broken);
    let face = face_of(&input, key);
    let lost: BTreeSet<String> = boundary(&input, &face);
    let topology: BTreeSet<String> = left
        .lost
        .iter()
        .filter(|id| !id.contains("pcurve"))
        .cloned()
        .collect();
    assert_eq!(topology, lost);
    assert!(left.changed.contains(&face));
    assert_rings(&left.ir);
    assert_eq!(left.findings, BTreeSet::new());
}

/// The fixture with `cubes` more bodies, each a cube, that share one edge, and
/// the coedges of the edge in ring order.
fn cubes_on_one_edge(cubes: usize) -> (Value, Vec<String>) {
    let cube = json::to_value(&crate::examples::unit_cube().unwrap().geometry).unwrap();
    let edge = cube["edges"][0].clone();
    let shared: Vec<String> = ["id", "ends.start", "ends.end", "carrier.curve"]
        .iter()
        .map(|path| {
            let id = path.split('.').fold(&edge, |value, key| &value[key]);
            id.as_str().unwrap().to_owned()
        })
        .collect();
    let points: Vec<&str> = cube["vertices"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|vertex| shared.iter().any(|id| vertex["id"] == json!(id)))
        .map(|vertex| vertex["point"].as_str().unwrap())
        .collect();
    let mut ir: CadIr = json::from_value(fixture()).unwrap();
    let mut ring = Vec::new();
    for at in 0..cubes {
        let mut copy = cube.clone();
        if at > 0 {
            for records in copy.as_object_mut().unwrap().values_mut() {
                let Some(records) = records.as_array_mut() else {
                    continue;
                };
                records.retain(|record| {
                    let id = record["id"].as_str().unwrap();
                    !shared.iter().any(|shared| shared == id) && !points.contains(&id)
                });
            }
        }
        let mut text = copy.to_string();
        for id in &shared {
            let first = id.replace(":cube:", ":fan-0:");
            text = text.replace(&format!("\"{id}\""), &format!("\"{first}\""));
        }
        let text = text.replace(":cube:", &format!(":fan-{at}:"));
        let geometry: crate::document::Topology = serde_json::from_str(&text).unwrap();
        ring.extend(
            geometry
                .coedges
                .iter()
                .filter(|coedge| coedge.edge.as_str() == shared[0].replace(":cube:", ":fan-0:"))
                .map(|coedge| coedge.id.as_str().to_owned()),
        );
        let root = ir
            .model
            .product_definitions
            .iter_mut()
            .find(|definition| ProductDefinition::is_root(definition))
            .unwrap();
        root.bodies.push(geometry.bodies[0].id.clone());
        ir.geometry.append(geometry);
    }
    ir.finalize();
    let mut value = json::to_value(&ir).unwrap();
    for (at, id) in ring.iter().enumerate() {
        record(&mut value, "geometry.coedges", id)["radial_next"] =
            json!(ring[(at + 1) % ring.len()]);
    }
    (value, ring)
}

/// An edge of four uses that loses the records of two of them keeps the others
/// in their one cyclic order. Where three of six are lost between the others,
/// the order of those was not read, so their loops go too.
#[test]
fn a_ring_that_is_left_in_runs_closes_where_the_runs_have_one_order() {
    for (cubes, lost, closed) in [
        (2, vec![1], true),
        (2, vec![0, 2], true),
        (3, vec![0, 2, 4], false),
    ] {
        let (input, ring) = cubes_on_one_edge(cubes);
        assert_eq!(ring.len(), 2 * cubes);
        let mut broken = input.clone();
        for at in &lost {
            record(&mut broken, "geometry.coedges", &ring[*at])["sense"] = json!([[7]]);
        }
        let left = left(&input, &broken);
        let faces: BTreeSet<String> = ring
            .iter()
            .enumerate()
            .filter(|(at, _)| !closed || lost.contains(at))
            .map(|(_, coedge)| face_of(&input, coedge))
            .collect();
        let mut topology: BTreeSet<String> = faces
            .iter()
            .flat_map(|face| boundary(&input, face))
            .collect();
        if !closed {
            let edge = records(&input)
                .remove(&("geometry.coedges".to_owned(), ring[0].clone()))
                .unwrap()["edge"]
                .clone();
            topology.insert(edge.as_str().unwrap().to_owned());
        }
        let kept: BTreeSet<String> = left
            .lost
            .iter()
            .filter(|id| !id.contains("curve"))
            .cloned()
            .collect();
        assert_eq!(kept, topology);
        for face in &left.ir.geometry.faces {
            let partial = faces.contains(face.id.as_str());
            assert_eq!(face.loops.boundary().is_none(), partial, "{}", face.id);
        }
        assert_rings(&left.ir);
        assert_eq!(left.findings, BTreeSet::new());
    }
}

/// The face of `coedge`.
fn face_of(input: &Value, coedge: &str) -> String {
    let records = records(input);
    let of = |arena: &str, id: &str, member: &str| {
        records[&(arena.to_owned(), id.to_owned())][member]
            .as_str()
            .unwrap()
            .to_owned()
    };
    of(
        "geometry.loops",
        &of("geometry.coedges", coedge, "owner_loop"),
        "face",
    )
}

/// An edge that does not read leaves both its faces without the loop on it.
#[test]
fn an_edge_that_does_not_read_leaves_its_faces_partial() {
    let input = fixture();
    let edge = record_id("geometry.edges", &input["geometry"]["edges"][0]);
    let faces: BTreeSet<String> = input["geometry"]["coedges"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|coedge| coedge["edge"] == json!(edge))
        .map(|coedge| {
            let key = (
                "geometry.loops".to_owned(),
                coedge["owner_loop"].as_str().unwrap().to_owned(),
            );
            records(&input)[&key]["face"].as_str().unwrap().to_owned()
        })
        .collect();
    assert_eq!(faces.len(), 2);
    let marked: Vec<&str> = faces.iter().map(String::as_str).collect();
    for left in without("geometry.edges", &edge, "ends", &marked) {
        assert_eq!(left.findings, BTreeSet::new());
        assert_rings(&left.ir);
    }
}

/// Each record of one kind that does not read costs its own record and no
/// more, also where the reads of others fail beside it.
#[test]
fn one_record_of_each_kind_that_does_not_read_costs_the_sum() {
    let input = fixture();
    let mut broken = input.clone();
    let cases = [
        ("design.features", "#extrude", "definition.operation"),
        ("design.containers", "#timeline", "value.rollback"),
        ("design.scopes", "#part", "current"),
        ("design.configurations", "#base", "materials"),
        ("design.parameters", "#width", "definition"),
        ("model.product_definitions", "#part", "bom_properties"),
        ("model.occurrences", "#a", "prototype"),
        ("geometry.bodies", ":other:body#0", "kind"),
        ("design.evaluations", "#after-extrude", "status"),
    ];
    let mut lost = BTreeSet::new();
    for (arena, key, path) in cases {
        let mut one = input.clone();
        Break::Type.apply(record(&mut one, arena, key), path);
        lost.extend(left(&input, &one).lost);
        Break::Type.apply(record(&mut broken, arena, key), path);
    }
    let left = left(&input, &broken);
    assert_eq!(left.lost, lost);
    assert_eq!(codes(&left.report), ["decode/record.unreadable"; 9]);
    let again = read(left.value.to_string().as_bytes());
    assert!(again.report.is_empty(), "{:?}", again.report);
    assert_eq!(again.document, left.ir);
}

/// The copies of an id that state different records leave the stand-in they
/// agree on.
#[test]
fn an_id_restated_with_different_values_leaves_the_stand_in_its_copies_agree_on() {
    let input = fixture();
    let named: String = id("feature", "fillet");
    for (path, agree) in [("name", true), ("definition.operation.value.family", false)] {
        let mut broken = input.clone();
        let mut copy = record(&mut broken, "design.features", "#fillet").clone();
        *at(&mut copy, path) = json!("chamfer");
        broken["design"]["features"]
            .as_array_mut()
            .unwrap()
            .push(copy);
        let left = left(&input, &broken);
        assert!(codes(&left.report).contains(&"read/record.repeated".to_owned()));
        assert_eq!(left.lost.contains(&named), !agree, "{path}");
    }
}

/// A record whose kept members do not read has no stand-in.
#[test]
fn a_record_whose_kept_members_do_not_read_has_no_stand_in() {
    let root = "test:model:product-definition#document";
    let input = fixture();
    let mut broken = input.clone();
    record(&mut broken, "model.product_definitions", "#part")["storage"] = json!([[7]]);
    let left = left(&input, &broken);
    let part: String = id("definition", "part");
    assert!(left.lost.contains(&part));
    assert!(left.lost.contains(&id::<String>("occurrence", "a")));
    assert!(left.changed.contains(root));
}
