// SPDX-License-Identifier: Apache-2.0

use cadmpeg_test_support::design::bare_feature;
use cadmpeg_test_support::ids::mint;
use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::annotations::FieldName;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::{
    Evaluation, EvaluationStatus, HeldState, StateBase, StateContent, StateDelta,
};
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::EvaluationId;
use cadmpeg_ir::design::ids::{ConfigurationId, ContainerId, FeatureId};
use cadmpeg_ir::design::names::{NameEntry, NativeNameValue};
use cadmpeg_ir::design::ops::sheet_metal::{CornerBreak, SheetMetalKind};
use cadmpeg_ir::design::refs::{EntityRef, Evaluated, Member, Position};
use cadmpeg_ir::design::selection::{Anchor, Picks, Selection};
use cadmpeg_ir::geometry::analytic::{CylinderSurface, PlaneSurface};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{FaceId, ProductDefinitionId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::Exactness;
use serde_json::Value;

use super::super::{carriers, Between, End, Held, Reader, Resolved};
use super::{has_source_geometry, Resolution};

fn resolve_operation(operation: &FeatureOperation, state: &HeldState) -> Resolution {
    resolve_stored(operation, state, &identities(state))
}

/// [`super::resolve_operation`] under the limits of a service.
fn resolve_stored(
    operation: &FeatureOperation,
    state: &HeldState,
    identities: &[NativeIdentity<FaceId>],
) -> Resolution {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    super::resolve_operation(&ctx, operation, state, identities).unwrap()
}

fn resolved(
    operation: &FeatureOperation,
    state: &HeldState,
) -> Option<(FeatureOperation, Vec<FieldName>)> {
    resolve_operation(operation, state).resolved
}

fn identities(state: &HeldState) -> Vec<NativeIdentity<FaceId>> {
    let face = |(entity, entry): (&EntityRef, &NameEntry)| {
        let EntityRef::Face(face) = entity else {
            return None;
        };
        let NativeNameValue::Integers(values) = &entry.native.as_ref()?.value else {
            return None;
        };
        Some(NativeIdentity {
            target: face.clone(),
            values: values
                .iter()
                .map(|value| u32::try_from(*value).ok())
                .collect::<Option<_>>()?,
        })
    };
    state.names.iter().filter_map(face).collect()
}
use crate::brep::attrib::NativeIdentity;
use crate::design_v11::names::{native, Names, Persistent};
use crate::loss::SldprtLossCode;

fn list(local: u32) -> Vec<u32> {
    vec![74, 9, 100, 0, local]
}

fn cube(faces: &[(&str, u32)]) -> HeldState {
    let faces = faces
        .iter()
        .map(|(face, local)| (*face, vec![list(*local)]))
        .collect::<Vec<_>>();
    merged_cube(&faces).0
}

fn merged_cube(faces: &[(&str, Vec<Vec<u32>>)]) -> (HeldState, Vec<NativeIdentity<FaceId>>) {
    let records = cadmpeg_ir::examples::unit_cube().unwrap().geometry;
    let mut identities = Vec::new();
    let mut names = BTreeMap::new();
    for face in &records.faces {
        let Some(name) = face.id.as_str().rsplit('#').next() else {
            continue;
        };
        let Some((_, lists)) = faces.iter().find(|(face, _)| *face == name) else {
            continue;
        };
        let entry = NameEntry {
            native: Some(native(&lists.concat())),
            ..NameEntry::new()
        };
        names.insert(EntityRef::Face(face.id.clone()), entry);
        identities.extend(lists.iter().map(|values| NativeIdentity {
            target: face.id.clone(),
            values: values.clone(),
        }));
    }
    (
        HeldState {
            names,
            ..HeldState::new(records)
        },
        identities,
    )
}

const FACES: [(&str, u32); 6] = [
    ("bottom", 1),
    ("top", 2),
    ("front", 3),
    ("right", 4),
    ("back", 5),
    ("left", 6),
];

fn picks(locals: &[u32]) -> Value {
    let values = locals.iter().copied().flat_map(list).collect::<Vec<_>>();
    json!({"at": {"kind": "input"}, "picks": {"kind": "named", "value": [{
        "target": {"kind": "native", "value": {}},
        "native": {"codec": "sldprt", "value": {"kind": "integers", "value": values}}
    }]}})
}

fn operation(kind: &str, mut value: Value) -> FeatureOperation {
    value["native_options"] = json!({});
    value["source_settings"] = json!({});
    json::from_value(json!({"kind": kind, "value": value})).unwrap()
}

fn controls() -> Value {
    json!({"corners": [], "limits": [], "transitions": []})
}

fn chamfer(locals: &[u32]) -> FeatureOperation {
    operation(
        "chamfer",
        json!({"sets": [{"edges": picks(locals)}], "controls": controls()}),
    )
}

fn dome(locals: &[u32]) -> FeatureOperation {
    operation("dome", json!({"faces": picks(locals)}))
}

fn one(operation: &FeatureOperation, state: &HeldState) -> Option<(String, Vec<String>)> {
    stored_one(operation, state, &identities(state))
}

fn stored_one(
    operation: &FeatureOperation,
    state: &HeldState,
    identities: &[NativeIdentity<FaceId>],
) -> Option<(String, Vec<String>)> {
    let (operation, derived) = resolve_stored(operation, state, identities).resolved?;
    let value = json::to_value(operation).unwrap();
    let value = &value["value"];
    let selection = value.get("faces").unwrap_or(&value["sets"][0]["edges"]);
    let entities = &selection["picks"]["value"][0]["resolved"];
    let [entity] = entities.as_array().unwrap().as_slice() else {
        panic!("expected one record: {entities}")
    };
    let key = entity["value"].as_str().unwrap().rsplit('#').next();
    let entity = format!("{} {}", entity["kind"].as_str().unwrap(), key.unwrap());
    let derived = derived.into_iter().map(String::from).collect();
    Some((entity, derived))
}

/// A surface runs up to the faces of a body, whose list is that of one of its
/// faces. The list of the set of a feature's faces names the face that carries
/// it.
#[test]
fn an_extension_up_to_a_body_resolves_to_no_single_face() {
    let up_to = |list: &[u32]| {
        let mut target = picks(&[]);
        let pick = &mut target["picks"]["value"][0];
        pick["target"] = json!({"kind": "entity", "value": {"kind": "generated", "value": {
            "kind": "face", "feature": "sldprt:model:feature#9"
        }}});
        pick["native"]["value"]["value"] = json!(list);
        operation(
            "extend",
            json!({
                "edges": {"at": {"kind": "input"}, "picks": {"kind": "unread"}},
                "limit": {"kind": "up_to", "value": target}
            }),
        )
    };
    let set = vec![36, 9, 100, 0];
    let (state, identities) = merged_cube(&with_top(&[list(2), set.clone()]));
    let face = |list: &[u32]| resolve_stored(&up_to(list), &state, &identities).resolved;
    assert!(face(&list(2)).is_none());
    let (extend, derived) = face(&set).unwrap();
    let value = json::to_value(extend).unwrap();
    let face = &value["value"]["limit"]["value"]["picks"]["value"][0]["resolved"][0];
    assert!(face["value"].as_str().unwrap().ends_with("#top"));
    assert!(derived.is_empty());
}

fn with_top(top: &[Vec<u32>]) -> Vec<(&'static str, Vec<Vec<u32>>)> {
    FACES
        .map(|(face, local)| match face {
            "top" => (face, top.to_vec()),
            _ => (face, vec![list(local)]),
        })
        .to_vec()
}

#[test]
fn each_list_of_a_face_of_merged_faces_names_it() {
    let (state, identities) = merged_cube(&with_top(&[list(2), list(8)]));
    let one = |operation: &FeatureOperation| {
        stored_one(operation, &state, &identities).map(|(record, _)| record)
    };
    for local in [2, 8] {
        assert_eq!(one(&dome(&[local])).as_deref(), Some("face top"));
    }
    assert_eq!(one(&chamfer(&[3, 8, 4, 6])).as_deref(), Some("edge 4"));
}

#[test]
fn each_list_of_a_merged_face_names_it_whatever_its_class() {
    let (mirror, pattern) = (vec![59, 9, 101, 0], vec![57, 9, 102, 0, 1, 2]);
    let (state, identities) = merged_cube(&with_top(&[list(2), mirror.clone(), pattern.clone()]));
    let one = |operation: &FeatureOperation| {
        stored_one(operation, &state, &identities).map(|(record, _)| record)
    };
    assert_eq!(one(&dome(&[2])).as_deref(), Some("face top"));
    assert_eq!(one(&chamfer(&[3, 2, 4, 6])).as_deref(), Some("edge 4"));
    let records = super::Records::new(&state, &identities);
    for stored in [mirror, pattern] {
        let stored = stored.into_iter().map(i64::from).collect::<Vec<_>>();
        let faces = records.faces(&stored);
        assert_eq!(faces.len(), 1);
        assert!(faces[0].as_str().ends_with("#top"));
    }
}

#[test]
fn a_list_that_a_piece_and_a_face_of_merged_faces_carry_names_neither() {
    let (state, identities) =
        merged_cube(&[("front", vec![list(3)]), ("back", vec![list(3), list(5)])]);
    let one = |operation: &FeatureOperation| {
        stored_one(operation, &state, &identities).map(|(record, _)| record)
    };
    assert_eq!(one(&dome(&[3])), None);
    assert_eq!(one(&dome(&[5])).as_deref(), Some("face back"));
}

#[test]
fn a_hole_start_face_resolves_only_in_a_matching_input_state() {
    let hole = operation(
        "hole",
        json!({
            "positions": {"kind": "placed", "value": []},
            "start": picks(&[2]),
            "shape": {"kind": "bore"},
            "series": []
        }),
    );
    let (resolved_hole, _) = resolved(&hole, &cube(&FACES)).unwrap();
    let value = json::to_value(resolved_hole).unwrap();
    let face = &value["value"]["start"]["picks"]["value"][0]["resolved"][0];
    assert_eq!(face["kind"], "face");
    assert!(face["value"].as_str().unwrap().ends_with("#top"));
    assert!(resolved(&hole, &cube(&[])).is_none());
}

fn part_names() -> Names<'static> {
    Names::new(
        Persistent {
            faces: &[],
            wrapped: &[],
            bodies: &[],
        },
        &[],
        &HashMap::new(),
    )
}

fn entry_table(state: &HeldState) -> BTreeMap<EntityRef, Option<NameEntry>> {
    state
        .names
        .iter()
        .map(|(entity, entry)| (entity.clone(), Some(entry.clone())))
        .collect()
}

#[test]
fn a_stored_state_delimits_the_lists_its_face_names_hold() {
    let (state, _) = merged_cube(&with_top(&[list(2), list(8)]));
    let table = entry_table(&state);
    let names = part_names();
    let lists = Held::Evaluation {
        records: &state.records,
        names: &table,
    }
    .identities(&names);
    let top = |lists: &[NativeIdentity<FaceId>]| {
        lists
            .iter()
            .filter(|identity| identity.target.as_str().ends_with("#top"))
            .map(|identity| identity.values.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(top(&lists), vec![list(2), list(8)]);

    let (state, _) = merged_cube(&with_top(&[list(2), vec![59, 9, 101, 0]]));
    let table = entry_table(&state);
    let lists = Held::Evaluation {
        records: &state.records,
        names: &table,
    }
    .identities(&names);
    assert_eq!(top(&lists), vec![list(2)]);
}

#[test]
fn an_edge_is_the_one_between_the_two_faces_its_lists_name() {
    let derived = "definition.operation.value.sets.0.edges.picks.value.0.resolved".to_owned();
    for locals in [[3, 2, 4, 6], [2, 3, 6, 4]] {
        assert_eq!(
            one(&chamfer(&locals), &cube(&FACES)),
            Some(("edge 4".to_owned(), vec![derived.clone()]))
        );
    }
    assert_eq!(one(&chamfer(&[1, 2, 4, 6]), &cube(&FACES)), None);
}

#[test]
fn the_faces_at_its_ends_tell_an_edge_from_the_others_between_its_faces() {
    let mut faces = FACES;
    faces[4].1 = 4;
    let state = cube(&faces);
    let edge = |locals: &[u32]| one(&chamfer(locals), &state).map(|(edge, _)| edge);
    assert_eq!(edge(&[2, 4, 3, 4]).as_deref(), Some("edge 5"));
    assert_eq!(edge(&[2, 4, 4, 6]).as_deref(), Some("edge 6"));
    assert_eq!(edge(&[2, 4, 4, 2]), None);
    assert_eq!(edge(&[2, 4]), None);
}

#[test]
fn an_edge_that_a_fillet_selects_beside_a_face_resolves() {
    let named = |locals: &[u32]| picks(locals)["picks"]["value"].clone();
    let terms = json!([
        {"rule": {"kind": "explicit"}, "seeds": named(&[3, 2, 4, 6])},
        {"rule": {"kind": "of", "value": {"kind": "edge"}}, "seeds": named(&[2])},
    ]);
    let fillet = operation(
        "fillet",
        json!({
            "sets": [{
                "kind": "edges",
                "edges": {
                    "at": {"kind": "input"},
                    "picks": {"kind": "rule", "value": {"terms": terms, "excluded": []}}
                },
                "section": {},
                "hold": [null, null]
            }],
            "controls": controls()
        }),
    );
    let (fillet, derived) = resolved(&fillet, &cube(&FACES)).unwrap();
    let value = json::to_value(fillet).unwrap();
    let terms = &value["value"]["sets"][0]["edges"]["picks"]["value"]["terms"];
    let edge = &terms[0]["seeds"][0];
    assert_eq!(edge["resolved"][0]["kind"], "edge");
    assert!(edge["resolved"][0]["value"]
        .as_str()
        .unwrap()
        .ends_with("#4"));
    assert!(edge.get("witness").is_some());
    assert!(terms[1]["seeds"][0].get("resolved").is_none());
    let path = "definition.operation.value.sets.0.edges.picks.value.terms.0.seeds.0.resolved";
    assert_eq!(derived, [FieldName::try_from(path.to_owned()).unwrap()]);
}

fn variable_fillet(start: &Value) -> FeatureOperation {
    let station = |fraction: f64, radius: f64| {
        json!({
            "at": {"kind": "parameter", "value": {
                "along": {"kind": "chain"},
                "fraction": {"kind": "literal", "value": fraction}
            }},
            "value": {"kind": "literal", "value": radius}
        })
    };
    let size = json!({"kind": "variable", "value": {
        "points": [station(0.0, 2.0), station(1.0, 5.0)],
        "chain_start": start
    }});
    operation(
        "fillet",
        json!({
            "sets": [{
                "kind": "edges",
                "edges": picks(&[3, 2, 4, 6]),
                "section": {"size": size},
                "hold": [null, null]
            }],
            "controls": controls()
        }),
    )
}

fn chain_start(start: &Value, state: &HeldState) -> (Option<[f64; 3]>, Vec<String>) {
    let (operation, derived) = resolved(&variable_fillet(start), state).unwrap();
    let value = json::to_value(operation).unwrap();
    let start = &value["value"]["sets"][0]["section"]["size"]["value"]["chain_start"];
    let position = start["picks"]["value"][0].get("resolved").map(|entities| {
        assert_eq!(entities.as_array().unwrap().len(), 1);
        assert_eq!(entities[0]["kind"], "vertex");
        let vertices = &state.records.vertices;
        let vertex = vertices
            .iter()
            .find(|vertex| entities[0]["value"] == vertex.id.as_str())
            .unwrap();
        let points = &state.records.points;
        let point = points.iter().find(|point| point.id == vertex.point);
        let position = point.unwrap().position().get();
        [position.x, position.y, position.z]
    });
    (position, derived.into_iter().map(String::from).collect())
}

#[test]
fn a_chain_start_is_the_end_of_its_edge_at_the_face_it_names() {
    let state = cube(&FACES);
    let edge = "definition.operation.value.sets.0.edges.picks.value.0.resolved";
    let start =
        "definition.operation.value.sets.0.section.size.value.chain_start.picks.value.0.resolved";
    for (faces, position) in [
        ([3, 2, 4], [10.0, 0.0, 10.0]),
        ([2, 3, 4], [10.0, 0.0, 10.0]),
        ([3, 2, 6], [0.0, 0.0, 10.0]),
    ] {
        assert_eq!(
            chain_start(&picks(&faces), &state),
            (Some(position), vec![edge.to_owned(), start.to_owned()])
        );
    }
}

#[test]
fn a_chain_start_that_names_no_one_vertex_stays_unresolved() {
    let state = cube(&FACES);
    let text = json!({"at": {"kind": "input"}, "picks": {"kind": "named", "value": [{
        "target": {"kind": "native", "value": {}},
        "native": {"codec": "sldprt", "value": {"kind": "text", "value": "a vertex"}}
    }]}});
    for start in [
        picks(&[3, 2, 1]),
        picks(&[3, 2, 5]),
        picks(&[3, 2, 2]),
        picks(&[3, 2, 9]),
        picks(&[3, 2]),
        picks(&[3, 2, 4, 6]),
        text,
    ] {
        let (position, derived) = chain_start(&start, &state);
        assert_eq!(position, None);
        assert_eq!(derived.len(), 1);
    }
}

#[test]
fn every_operand_resolves_and_its_path_names_it() {
    let one = || picks(&[3, 2, 4, 6]);
    let coincident = || json!({"inputs": [{"reference": {"kind": "picks", "value": one()}}], "after": [], "resolved_in": {}});
    let limit = || json!({"kind": "to_geometry", "value": {"target": one()}});
    let unread = json!({"at": {"kind": "input"}, "picks": {"kind": "unread"}});
    let operations = [
        (
            "extrude",
            json!({
                "profile": unread,
                "span": {"kind": "between", "start": limit(), "end": limit()},
                "output": {}
            }),
            2,
        ),
        (
            "fillet",
            json!({"sets": [
                {"kind": "edges", "edges": one(), "section": {}, "hold": [null, null]},
                {"kind": "full_round", "center": one(),
                 "first": {"kind": "faces", "at": one()["at"], "picks": one()["picks"]},
                 "second": {"kind": "faces", "at": one()["at"], "picks": one()["picks"]}}
            ], "controls": controls()}),
            4,
        ),
        (
            "chamfer",
            json!({"sets": [{"edges": one()}], "controls": controls()}),
            1,
        ),
        ("shell", json!({"removed": one(), "faces": []}), 1),
        (
            "draft",
            json!({"sets": [{"faces": one()}], "neutral": coincident(), "parting": one()}),
            3,
        ),
        ("dome", json!({"faces": one()}), 1),
        (
            "emboss",
            json!({"profile": unread, "effect": {"kind": "native", "value": "x"}, "face": one()}),
            1,
        ),
        (
            "thread",
            json!({"face": one(), "start": one(), "spec": {}}),
            2,
        ),
        ("thicken", json!({"faces": one()}), 1),
        (
            "offset",
            json!({"sets": [{"faces": one()}], "result": {"kind": "copy"}}),
            1,
        ),
        ("knit", json!({"elements": one(), "output": {}}), 1),
        (
            "patch",
            json!({"bounds": {"kind": "loops", "outer": [{"curve": one()}], "inner": []}, "output": {}}),
            1,
        ),
        (
            "split",
            json!({"mode": {"kind": "by_tools", "targets": one(),
                "tools": {"kind": "geometry", "tools": one()}}}),
            2,
        ),
        ("delete_faces", json!({"faces": one()}), 1),
        (
            "move_faces",
            json!({"faces": one(), "transformation": {"steps": []}}),
            1,
        ),
        (
            "pattern",
            json!({
                "seeds": {"kind": "features", "features": unread},
                "layout": {"kind": "mirror", "value": {"plane": coincident()}},
                "instances": {"kind": "implicit", "value": []}
            }),
            1,
        ),
    ];
    for (kind, value, operands) in operations {
        let read = operation(kind, value);
        let (stated, derived) = resolved(&read, &cube(&FACES)).unwrap();
        assert_eq!(derived.len(), operands, "{kind}");
        let stated = json!({"definition": {"operation": json::to_value(stated).unwrap()}});
        for path in derived {
            let pointer = format!("/{}", path.as_str().replace('.', "/"));
            assert_eq!(
                stated.pointer(&pointer),
                Some(&json!([{"kind": "edge", "value": "synthetic:cube:edge#4"}])),
                "{kind}: {}",
                path.as_str()
            );
        }
    }
}

/// A list that a pick of a body stores can be the list of a face.
#[test]
fn a_pick_resolves_to_no_entity_of_another_kind_than_its_name() {
    let named = |kind: &str| {
        let mut faces = picks(&[2]);
        faces["picks"]["value"][0]["target"] = json!({"kind": "entity", "value": {
            "kind": "generated",
            "value": {"kind": kind, "feature": "sldprt:model:feature#a", "role": {"kind": "side"}}
        }});
        operation("dome", json!({"faces": faces}))
    };
    assert!(resolved(&named("face"), &cube(&FACES)).is_some());
    assert!(resolved(&named("body"), &cube(&FACES)).is_none());
}

fn feature(name: &str, operation: FeatureOperation) -> Feature {
    bare_feature(
        FeatureId::mint(format!("sldprt:model:feature#{name}")).unwrap(),
        operation,
    )
}

fn after(feature: &Feature) -> Evaluated {
    Evaluated::State(Position::After(Member::Feature(feature.id.clone())))
}

fn read(features: &[Feature], base: StateBase, status: EvaluationStatus) -> Vec<Resolved> {
    read_state(features, base, status, &cube(&FACES)).resolved
}

fn read_state(
    features: &[Feature],
    base: StateBase,
    status: EvaluationStatus,
    state: &HeldState,
) -> super::super::ResolvedFromState {
    let records = HashMap::new();
    let persistent = Persistent {
        faces: &[],
        wrapped: &[],
        bodies: &[],
    };
    let names = Names::new(persistent, &[], &records);
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let reader = Reader {
        ctx: &ctx,
        workers: 1,
        names: &names,
        definition: &mint::<ProductDefinitionId>("sldprt:model:product-definition#root"),
        features,
        solves: &cadmpeg_parasolid::xt::emitted::replay_solves::ReplaySolves::default(),
        caps: None,
        corner_breaks: &BTreeMap::new(),
    };
    let end = End {
        configuration: None,
        base,
        status,
        held: Held::Empty,
    };
    reader
        .resolve_state(&end, &features[0].id, state, &identities(state))
        .unwrap()
}

#[test]
fn the_feature_after_a_state_of_the_active_configuration_resolves_in_it() {
    let features = [
        feature("a", dome(&[1])),
        feature("b", dome(&[2])),
        feature("c", dome(&[3])),
    ];
    let current = EvaluationStatus::Current;
    let found = read(&features, StateBase::Empty, current);
    assert_eq!(found.len(), 1);
    let found = &found[0];
    assert_eq!(found.feature, features[1].id);
    assert_eq!(found.at, after(&features[0]));
    assert!(read(&features[..1], StateBase::Empty, current).is_empty());
    assert!(read(&features, StateBase::Empty, EvaluationStatus::Stale).is_empty());
    let other = mint::<EvaluationId>("sldprt:model:evaluation#other");
    assert!(read(&features, StateBase::Evaluation(other), current).is_empty());
}

#[test]
fn the_first_feature_after_a_state_that_is_not_stateless_resolves_in_it() {
    let sketch = |name: &str| {
        let id =
            cadmpeg_ir::design::ids::SketchId::mint(format!("sldprt:model:sketch#{name}")).unwrap();
        feature(name, FeatureOperation::Sketch(id))
    };
    let features = [
        feature("a", dome(&[1])),
        sketch("s"),
        sketch("t"),
        feature("b", dome(&[2])),
    ];
    let found = read(&features, StateBase::Empty, EvaluationStatus::Current);
    assert_eq!(found.len(), 1);
    let found = &found[0];
    assert_eq!(found.feature, features[3].id);
    assert_eq!(found.at, after(&features[0]));
    assert!(read(&features[..3], StateBase::Empty, EvaluationStatus::Current).is_empty());
}

/// A suppressed feature is stateless (§5.4): it reads the state its
/// predecessor leaves, and so does the first feature after it that is not
/// stateless.
#[test]
fn a_suppressed_feature_and_the_feature_after_it_resolve_in_the_same_state() {
    let mut suppressed = feature("s", dome(&[2]));
    suppressed.suppressed = Some(Dimension::Literal(true));
    let features = [
        feature("a", dome(&[1])),
        suppressed,
        feature("b", dome(&[3])),
        feature("c", dome(&[4])),
    ];
    let found = read(&features, StateBase::Empty, EvaluationStatus::Current);
    let resolved = found
        .iter()
        .map(|found| found.feature.clone())
        .collect::<Vec<_>>();
    assert_eq!(resolved, [features[1].id.clone(), features[2].id.clone()]);
    assert!(found.iter().all(|found| found.at == after(&features[0])));
}

#[test]
fn picks_whose_state_another_configuration_stores_do_not_resolve() {
    let a = feature("a", dome(&[1]));
    let stored = |configuration: Option<&ConfigurationId>, content| Evaluation {
        configuration: configuration.cloned(),
        content,
        ..Evaluation::new(
            mint::<EvaluationId>("sldprt:model:evaluation#stored"),
            mint::<ProductDefinitionId>("sldprt:model:product-definition#root"),
            after(&a),
            EvaluationStatus::Current,
        )
    };
    let content = || {
        Some(StateContent {
            base: StateBase::Empty,
            delta: StateDelta::default(),
        })
    };
    let kept = |stored: Evaluation, inputs: &HashSet<FeatureId>| {
        let mut between = Between {
            resolved: vec![Resolved {
                feature: mint::<FeatureId>("sldprt:model:feature#b"),
                operation: dome(&[2]),
                at: after(&a),
                derived: vec![cadmpeg_ir::field_name!("definition")],
                geometry_only: None,
            }],
            ..Between::default()
        };
        between.settle(None, &[stored], inputs);
        (
            between.resolved.len(),
            between.annotations.exactness().len(),
        )
    };
    let other = mint::<ConfigurationId>("sldprt:model:configuration#other");
    let none = HashSet::new();
    assert_eq!(kept(stored(None, content()), &none), (1, 1));
    assert_eq!(kept(stored(Some(&other), None), &none), (1, 1));
    assert_eq!(kept(stored(Some(&other), content()), &none), (0, 0));
    // The input state of the feature stands elsewhere in the other configuration.
    let inputs = HashSet::from([mint::<FeatureId>("sldprt:model:feature#b")]);
    assert_eq!(kept(stored(None, content()), &inputs), (0, 0));

    // The regions of a profile come from the state after the feature.
    let b = mint::<FeatureId>("sldprt:model:feature#b");
    let settled = |at: &Feature| {
        let regions = super::super::Regions {
            feature: b.clone(),
            picks: Selection::new(Anchor::Input, Picks::Unread),
            at: after(at),
        };
        let starts = super::super::HoleStartCarriers {
            feature: b.clone(),
            faces: Vec::new(),
            at: after(at),
        };
        let mut between = Between {
            regions: vec![regions],
            hole_start_carriers: vec![starts],
            ..Between::default()
        };
        between.settle(None, &[stored(Some(&other), content())], &inputs);
        assert!(between.hole_start_carriers.is_empty());
        assert_eq!(between.stored_elsewhere, inputs);
        between.regions.len()
    };
    let c = feature("c", dome(&[1]));
    assert_eq!([settled(&a), settled(&c)], [0, 1]);
}

/// A suppressed feature changes no state, so a later feature takes its input from before it.
#[test]
fn the_input_state_of_a_feature_leaves_out_the_stateless_ones() {
    let timeline = mint::<ContainerId>("sldprt:model:container#timeline");
    let ids = ["a", "b", "c", "d"].map(|key| feature(key, dome(&[1])).id);
    let [a, b, c, d] = &ids;
    let state =
        |feature: &FeatureId| Evaluated::State(Position::After(Member::Feature(feature.clone())));
    let inputs = |suppressed: bool, stored: &Evaluated| {
        let features = [(a, false), (b, suppressed), (c, suppressed), (d, false)];
        let states = HashSet::from([stored]);
        super::super::stored_inputs(&timeline, &features, &states).collect::<Vec<_>>()
    };
    assert_eq!(inputs(false, &state(a)), [b]);
    assert_eq!(inputs(true, &state(a)), [b, c, d]);
    assert!(inputs(true, &state(c)).is_empty());
    let start = Evaluated::State(Position::Start(timeline.clone()));
    assert_eq!(inputs(true, &start), [a]);
}

/// `docs/formats/sldprt.md`: a hole takes no face of an input state that no configuration stores.
#[test]
fn a_feature_after_one_without_a_stored_state_has_no_input_state() {
    let timeline = mint::<ContainerId>("sldprt:model:container#timeline");
    let features = ["a", "b", "c"].map(|key| feature(key, dome(&[1])));
    let stored = Evaluation::new(
        mint::<EvaluationId>("sldprt:model:evaluation#stored"),
        mint::<ProductDefinitionId>("sldprt:model:product-definition#root"),
        Evaluated::State(Position::After(Member::Feature(features[0].id.clone()))),
        EvaluationStatus::Current,
    );
    let unstored = super::super::unstored_inputs(&timeline, &features, std::iter::once(&stored));
    let [first, _, third] = &features;
    assert_eq!(unstored.collect::<Vec<_>>(), [&first.id, &third.id]);
}

fn configuration_state(
    configuration: &ConfigurationId,
    feature: &Feature,
    state: &HeldState,
) -> Evaluation {
    Evaluation {
        configuration: Some(configuration.clone()),
        content: Some(StateContent {
            base: StateBase::Empty,
            delta: StateDelta {
                records: state.records.clone(),
                names: entry_table(state),
                ..StateDelta::default()
            },
        }),
        ..Evaluation::new(
            EvaluationId::mint(format!(
                "sldprt:model:evaluation#{}",
                configuration.as_str().rsplit('#').next().unwrap()
            ))
            .unwrap(),
            mint::<ProductDefinitionId>("test:model:product-definition#document"),
            after(feature),
            EvaluationStatus::Current,
        )
    }
}

fn larger_cube() -> HeldState {
    use cadmpeg_ir::geometry::analytic::LineCurve;
    use cadmpeg_ir::scalar::FinitePoint3;
    use cadmpeg_ir::topology::{EdgeCarrier, Point};

    let mut state = cube(&FACES);
    let doubled = |point: Point3| {
        FinitePoint3::new(Point3::new(2.0 * point.x, 2.0 * point.y, 2.0 * point.z)).unwrap()
    };
    for point in &mut state.records.points {
        *point = Point::new(point.id.clone(), doubled(point.position().get()), None);
    }
    for curve in &mut state.records.curves {
        let Some(SolvedCurveGeometry::Line(line)) = curve.geometry.solved() else {
            panic!("the cube has line carriers")
        };
        curve.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Line(LineCurve::new(
            doubled(line.origin().get()),
            line.direction(),
        )));
    }
    for edge in &mut state.records.edges {
        edge.carrier = EdgeCarrier::new(
            edge.curve().cloned(),
            edge.param_range()
                .map(|range| range.get().map(|value| 2.0 * value)),
        )
        .unwrap();
    }
    for surface in &mut state.records.surfaces {
        let Some(SolvedSurfaceGeometry::Plane(plane)) = surface.geometry.solved() else {
            panic!("the cube has plane carriers")
        };
        surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::new(doubled(plane.origin().get()), *plane.frame()),
        ));
    }
    let records = json::to_value(&state.records).unwrap().to_string();
    state.records = json::from_value(
        serde_json::from_str(&records.replace("synthetic:cube:", "synthetic:larger:")).unwrap(),
    )
    .unwrap();
    state.names = state
        .names
        .into_iter()
        .map(|(entity, name)| {
            let EntityRef::Face(face) = entity else {
                panic!("the cube names only faces")
            };
            let renamed = face
                .as_str()
                .replace("synthetic:cube:", "synthetic:larger:");
            let face = FaceId::mint(renamed).unwrap();
            (EntityRef::Face(face), name)
        })
        .collect();
    state
}

/// `operation` with its first edge pick targeting a generated name.
fn by_generated_name(operation: &FeatureOperation) -> FeatureOperation {
    let mut named = json::to_value(operation).unwrap();
    named["value"]["sets"][0]["edges"]["picks"]["value"][0]["target"] = json!({
        "kind": "entity", "value": {
            "kind": "generated", "value": {
                "kind": "edge", "feature": "sldprt:model:feature#a", "index": 4
            }
        }
    });
    json::from_value(named).unwrap()
}

#[test]
fn shared_configuration_states_keep_the_active_blend_witness() {
    for operation in [
        variable_fillet(&picks(&[3, 2, 6])),
        chamfer(&[3, 2, 4, 6]),
        by_generated_name(&variable_fillet(&picks(&[3, 2, 6]))),
    ] {
        let features = [feature("a", dome(&[1])), feature("b", operation)];
        let active = mint::<ConfigurationId>("sldprt:model:configuration#active");
        let other = mint::<ConfigurationId>("sldprt:model:configuration#other");
        let mut small = cube(&FACES);
        let mut large = larger_cube();
        for state in [&mut small, &mut large] {
            for pick in super::blend_picks(&features[1].definition.operation) {
                let cadmpeg_ir::design::selection::PickTarget::Entity(name) = &pick.target else {
                    continue;
                };
                let edge = state
                    .records
                    .edges
                    .iter()
                    .find(|edge| edge.id.as_str().ends_with("#4"))
                    .unwrap();
                state.names.insert(
                    EntityRef::Edge(edge.id.clone()),
                    NameEntry {
                        name: Some(name.clone()),
                        ..NameEntry::new()
                    },
                );
            }
        }
        for (state, inactive, midpoint) in [
            (&small, &large, Point3::new(5.0, 0.0, 10.0)),
            (&large, &small, Point3::new(10.0, 0.0, 20.0)),
        ] {
            let found = read_state(
                &features,
                StateBase::Empty,
                EvaluationStatus::Current,
                state,
            );
            let mut between = Between {
                resolved: found.resolved,
                blend_unavailable: found.blend_unavailable,
                evaluations: vec![configuration_state(&active, &features[0], state)],
                ..Between::default()
            };
            between.settle(
                Some(&active),
                &[configuration_state(&other, &features[0], inactive)],
                &HashSet::new(),
            );
            let [kept] = between.resolved.as_slice() else {
                panic!("the active configuration's edge geometry must survive settlement")
            };
            let value = json::to_value(&kept.operation).unwrap();
            let edge = &value["value"]["sets"][0]["edges"]["picks"]["value"][0];
            assert!(edge.get("resolved").is_none());
            assert!(edge.get("resolution").is_none());
            let witness: cadmpeg_ir::design::selection::Witness =
                json::from_value(edge["witness"].clone()).unwrap();
            assert!(has_source_geometry(&witness));
            assert_eq!(witness.point.unwrap().get(), midpoint);
            assert!(witness.endpoints.is_some());
            assert!(witness.direction.is_some());
            assert!(!witness.curves.is_empty());
            assert!(witness.body.is_none());
            let mut without_witness = value.clone();
            without_witness["value"]["sets"][0]["edges"]["picks"]["value"][0]
                .as_object_mut()
                .unwrap()
                .remove("witness");
            assert_eq!(
                without_witness,
                json::to_value(&features[1].definition.operation).unwrap()
            );
            let expected = cadmpeg_ir::field_name!(
                "definition.operation.value.sets.0.edges.picks.value.0.witness"
            );
            assert_eq!(kept.derived, std::slice::from_ref(&expected));
            let fields = between.annotations.exactness()[kept.feature.as_str()].fields();
            assert_eq!(fields.len(), 1);
            assert_eq!(fields.get(&expected), Some(&Exactness::Derived));
            let mut final_features = features.clone();
            final_features[1].definition.operation = kept.operation.clone();
            assert!(super::super::blend_edge_geometry_losses(
                &final_features,
                &between.blend_unavailable,
            )
            .is_none());
            assert_clean_settlement(&final_features, state, inactive, &active, &other);
        }
    }
}

fn assert_clean_settlement(
    features: &[Feature; 2],
    state: &HeldState,
    inactive: &HeldState,
    active: &ConfigurationId,
    other: &ConfigurationId,
) {
    use cadmpeg_ir::design::configuration::{DesignConfiguration, Overrides};
    use cadmpeg_ir::design::evaluation::CurrentState;
    use cadmpeg_test_support::design::members;

    let mut ir = cadmpeg_test_support::design::cube();
    ir.geometry = state.records.clone();
    let bodies = state
        .records
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect::<Vec<_>>();
    ir.model.product_definitions[0].bodies.clone_from(&bodies);
    members(&mut ir).extend(
        features
            .iter()
            .map(|feature| Member::Feature(feature.id.clone())),
    );
    ir.design.features = features.to_vec();
    let scope = &mut ir.design.scopes[0];
    scope.active_configuration = Some(active.clone());
    scope.current.push(CurrentState {
        bodies,
        ..CurrentState::new(
            Position::After(Member::Feature(features[1].id.clone())),
            EvaluationStatus::Current,
        )
    });
    for configuration in [active, other] {
        ir.design.configurations.push(DesignConfiguration::new(
            configuration.clone(),
            scope.definition.clone(),
            Overrides::default(),
        ));
    }
    for (configuration, state) in [(active, state), (other, inactive)] {
        let mut evaluation = configuration_state(configuration, &features[0], state);
        evaluation.scope = scope.definition.clone();
        ir.design.evaluations.push(evaluation);
    }
    let checked = cadmpeg_check::validate::validate_neutral(&ir).unwrap();
    assert!(checked.findings.is_empty(), "{:#?}", checked.findings);
}

#[test]
fn shared_states_preserve_stated_pick_fields_and_annotate_only_new_geometry() {
    let mut original = json::to_value(chamfer(&[3, 2, 4, 6])).unwrap();
    let pick = &mut original["value"]["sets"][0]["edges"]["picks"]["value"][0];
    pick["resolved"] = json!([{"kind": "edge", "value": "synthetic:cube:edge#4"}]);
    let operation = json::from_value(original.clone()).unwrap();
    let resolution = resolve_operation(&operation, &cube(&FACES));
    let (kept, derived) = resolution.geometry_only.unwrap();
    let mut kept = json::to_value(kept).unwrap();
    let pick = kept["value"]["sets"][0]["edges"]["picks"]["value"][0]
        .as_object_mut()
        .unwrap();
    assert!(pick.remove("witness").is_some());
    assert_eq!(kept, original);
    assert_eq!(
        derived,
        [cadmpeg_ir::field_name!(
            "definition.operation.value.sets.0.edges.picks.value.0.witness"
        )]
    );
}

#[test]
fn shared_states_keep_the_active_failure_reason() {
    let features = [
        feature("a", dome(&[1])),
        feature("b", by_generated_name(&chamfer(&[99, 2, 4, 6]))),
    ];
    let active = read_state(
        &features,
        StateBase::Empty,
        EvaluationStatus::Current,
        &cube(&FACES),
    );
    let inactive = read_state(
        &features,
        StateBase::Evaluation(mint::<EvaluationId>("sldprt:model:evaluation#other")),
        EvaluationStatus::Current,
        &larger_cube(),
    );
    let mut between = Between {
        blend_unavailable: active.blend_unavailable,
        ..Between::default()
    };
    between.blend_unavailable.extend(inactive.blend_unavailable);
    let other = mint::<ConfigurationId>("sldprt:model:configuration#other");
    between.settle(
        None,
        &[configuration_state(&other, &features[0], &larger_cube())],
        &HashSet::new(),
    );
    let [entry] = between.blend_unavailable.as_slice() else {
        panic!("the active failure must survive settlement")
    };
    assert!(entry.from_active);
    assert_eq!(entry.feature, features[1].id);
    let loss =
        super::super::blend_edge_geometry_losses(&features, &between.blend_unavailable).unwrap();
    assert_eq!(
        loss.code,
        SldprtLossCode::DesignBlendEdgeGeometryUnavailable.kind()
    );
}

#[test]
fn one_configuration_keeps_the_resolved_operation_byte_for_byte() {
    let features = [
        feature("a", dome(&[1])),
        feature("b", variable_fillet(&picks(&[3, 2, 6]))),
    ];
    let found = read(&features, StateBase::Empty, EvaluationStatus::Current);
    let before = json::to_value(&found[0].operation).unwrap().to_string();
    let fields = found[0].derived.clone();
    let mut between = Between {
        resolved: found,
        ..Between::default()
    };
    between.settle(None, &[], &HashSet::new());
    assert_eq!(
        json::to_value(&between.resolved[0].operation)
            .unwrap()
            .to_string(),
        before
    );
    assert_eq!(between.resolved[0].derived, fields);
}

#[test]
fn inactive_input_states_report_unavailable_geometry_without_a_witness() {
    let features = [
        feature("a", dome(&[1])),
        feature("b", by_generated_name(&chamfer(&[3, 2, 4, 6]))),
    ];
    let inactive = read_state(
        &features,
        StateBase::Evaluation(mint::<EvaluationId>("sldprt:model:evaluation#other")),
        EvaluationStatus::Current,
        &larger_cube(),
    );
    assert!(inactive.resolved.is_empty());
    assert_eq!(inactive.blend_unavailable.len(), 1);
    assert!(!inactive.blend_unavailable[0].from_active);
    let note =
        super::super::blend_edge_geometry_losses(&features, &inactive.blend_unavailable).unwrap();
    assert_eq!(
        note.code,
        SldprtLossCode::DesignBlendEdgeGeometryUnavailable.kind()
    );
    let value = json::to_value(&features[1].definition.operation).unwrap();
    assert!(value["value"]["sets"][0]["edges"]["picks"]["value"][0]
        .get("witness")
        .is_none());
}

#[test]
fn the_edges_of_the_fillets_of_a_nist_part_resolve() {
    let part = crate::test_support::nist::ftc_08();
    assert!(!part
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == SldprtLossCode::DesignBlendEdgeGeometryUnavailable.kind()));
    let exactness = part.source_fidelity().annotations.exactness();
    for name in ["Fillet3", "Fillet4", "Fillet8", "Fillet9"] {
        let feature = part
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(name))
            .unwrap();
        let operation = json::to_value(&feature.definition.operation).unwrap();
        let fields = exactness[feature.id.as_str()].fields();
        let sets = operation["value"]["sets"].as_array().unwrap();
        for (set, edges) in sets
            .iter()
            .map(|set| &set["edges"]["picks"]["value"])
            .enumerate()
        {
            for (pick, edge) in edges.as_array().unwrap().iter().enumerate() {
                let entities = edge["resolved"].as_array().unwrap();
                assert!(
                    matches!(entities.as_slice(), [edge] if edge["kind"] == "edge"),
                    "{name}"
                );
                let witness: cadmpeg_ir::design::selection::Witness =
                    json::from_value(edge["witness"].clone()).unwrap_or_else(|error| {
                        panic!("{name} set {set} pick {pick} has no witness: {error}")
                    });
                assert!(
                    has_source_geometry(&witness),
                    "{name} set {set} pick {pick} witness lacks source geometry: {witness:?}"
                );
                assert!(
                    !witness.curves.is_empty() && witness.point.is_some(),
                    "{name} set {set} pick {pick} missing curves or point: {witness:?}"
                );
                let path = format!(
                    "definition.operation.value.sets.{set}.edges.picks.value.{pick}.resolved"
                );
                let field = fields.iter().find(|(field, _)| field.as_str() == path);
                assert_eq!(
                    field.map(|(_, how)| *how),
                    Some(Exactness::Derived),
                    "{name}"
                );
            }
        }
    }
}

fn break_corner_operation(shape: &str, corners: &Value) -> FeatureOperation {
    operation(
        "sheet_metal",
        json!({"kind": {"kind": "break_corner", "value": {
            "corners": corners, "size": {"kind": "literal", "value": 1.0},
            "shape": {"kind": shape}
        }}}),
    )
}

#[test]
fn break_corner_round_and_chamfer_join_the_unique_thickness_edge() {
    for shape in ["round", "chamfer"] {
        let operation = break_corner_operation(shape, &picks(&[3, 2]));
        let (joined, fields) = resolved(&operation, &cube(&FACES)).unwrap();
        let value = json::to_value(joined).unwrap();
        let edge = &value["value"]["kind"]["value"]["corners"]["picks"]["value"][0]["resolved"][0];
        assert_eq!(edge["kind"], "edge");
        assert_eq!(fields.len(), 1);
        assert_eq!(value["value"]["kind"]["value"]["shape"]["kind"], shape);
    }
}

#[test]
fn break_corner_with_one_unresolved_corner_does_not_partly_join() {
    let mut corners = picks(&[3, 2]);
    let missing = picks(&[99, 2])["picks"]["value"][0].clone();
    corners["picks"]["value"]
        .as_array_mut()
        .unwrap()
        .push(missing);
    let operation = break_corner_operation("round", &corners);
    assert!(resolved(&operation, &cube(&FACES)).is_none());
}

#[test]
fn break_corner_with_two_shared_edges_does_not_join() {
    let operation = break_corner_operation("chamfer", &picks(&[3, 2]));
    let state = cube(&[("front", 3), ("back", 3), ("top", 2)]);
    assert!(resolved(&operation, &state).is_none());
}

#[test]
fn break_corner_with_four_face_lists_uses_end_faces_to_disambiguate() {
    let operation = break_corner_operation("chamfer", &picks(&[3, 2, 4, 5]));
    let mut state = cube(&[
        ("front", 3),
        ("back", 3),
        ("top", 2),
        ("left", 4),
        ("right", 5),
        ("bottom", 6),
    ]);
    let face_of_loop: std::collections::HashMap<_, _> = state
        .records
        .loops
        .iter()
        .map(|l| (&l.id, &l.face))
        .collect();
    let mut beside = std::collections::HashMap::<_, Vec<_>>::new();
    for coedge in &state.records.coedges {
        if let Some(face) = face_of_loop.get(&coedge.owner_loop) {
            beside.entry(&coedge.edge).or_default().push(*face);
        }
    }
    let edge_between = |a: &str, b: &str| {
        beside
            .iter()
            .find(|(_, faces)| {
                faces.iter().any(|f| f.as_str().ends_with(a))
                    && faces.iter().any(|f| f.as_str().ends_with(b))
            })
            .map(|(edge, _)| (*edge).clone())
            .unwrap()
    };
    let back_top = edge_between("#back", "#top");
    let back_bottom = edge_between("#back", "#bottom");
    let other_vertex = state
        .records
        .edges
        .iter()
        .find(|edge| edge.id == back_bottom)
        .unwrap()
        .ends
        .as_ref()
        .unwrap()
        .end
        .clone();
    let edge = state
        .records
        .edges
        .iter_mut()
        .find(|edge| edge.id == back_top)
        .unwrap();
    if let Some(ends) = &mut edge.ends {
        ends.start = other_vertex.clone();
        ends.end = other_vertex;
    }
    let only_two = break_corner_operation("chamfer", &picks(&[3, 2]));
    assert!(resolved(&only_two, &state).is_none());
    assert!(resolved(&operation, &state).is_some());
}

fn cube_with(broken: SolvedSurfaceGeometry) -> HeldState {
    let mut state = cube(&FACES);
    let left = state
        .records
        .faces
        .iter()
        .find(|face| face.id.as_str().ends_with("#left"))
        .unwrap()
        .surface
        .clone();
    let surface = state.records.surfaces.iter_mut();
    let mut surface = surface.filter(|surface| surface.id == left);
    surface.next().unwrap().geometry = SurfaceGeometry::Solved(broken);
    state
}

fn settled(corners: &Value, after: &HeldState) -> (Option<Value>, Option<&'static str>) {
    settled_from(corners, Some(after), None)
}

fn settled_from(
    corners: &Value,
    after: Option<&HeldState>,
    current: Option<&HeldState>,
) -> (Option<Value>, Option<&'static str>) {
    let mut operation = break_corner_operation("round", corners);
    let FeatureOperation::SheetMetal(sheet) = &mut operation else {
        panic!("sheet metal")
    };
    let SheetMetalKind::BreakCorner { shape, size, .. } = &mut sheet.kind else {
        panic!("break corner")
    };
    *shape = CornerBreak::Native(cadmpeg_core::nonblank_literal!("sldprt:break_corner"));
    *size = Some(Dimension::Literal(PositiveLength::new(2.0).unwrap()));
    let features = [feature("a", dome(&[1])), feature("b", dome(&[2]))];
    let stated = BTreeMap::from([(features[1].id.clone(), operation)]);
    let records = HashMap::new();
    let persistent = Persistent {
        faces: &[],
        wrapped: &[],
        bodies: &[],
    };
    let names = Names::new(persistent, &[], &records);
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let reader = Reader {
        ctx: &ctx,
        workers: 1,
        names: &names,
        definition: &mint::<ProductDefinitionId>("sldprt:model:product-definition#root"),
        features: &features,
        solves: &cadmpeg_parasolid::xt::emitted::replay_solves::ReplaySolves::default(),
        caps: None,
        corner_breaks: &stated,
    };
    let end = End {
        configuration: None,
        base: StateBase::Empty,
        status: EvaluationStatus::Current,
        held: Held::Empty,
    };
    let mut between = Between::default();
    let before = cube(&FACES);
    let stored = std::iter::once(&before).chain(after);
    for (feature, state) in features.iter().zip(stored) {
        let found = reader
            .resolve_state(&end, &feature.id, state, &identities(state))
            .unwrap();
        between.corner_solids.extend(found.corner_solids);
    }
    let current = current.map(carriers);
    between.prove_corners(&stated, current.as_deref(), &[]);
    between.settle(None, &[], &HashSet::new());
    let operation = between.resolved.first().map(|resolved| {
        assert_eq!(resolved.derived.len(), 2);
        json::to_value(&resolved.operation).unwrap()["value"]["kind"]["value"].clone()
    });
    let missing = between.corners_unproven.get(&features[1].id).copied();
    (operation, missing)
}

#[test]
fn the_states_beside_a_break_corner_prove_its_round_or_its_chamfer() {
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let along = Vector3::new(0.0, 0.0, 1.0);
    let round = CylinderSurface::try_new(
        Point3::new(8.0, 2.0, 0.0),
        along,
        Vector3::new(1.0, 0.0, 0.0),
        2.0,
    );
    let chamfer = PlaneSurface::try_new(
        Point3::new(8.0, 0.0, 0.0),
        Vector3::new(half, -half, 0.0),
        along,
    );
    for (shape, surface) in [
        ("round", SolvedSurfaceGeometry::Cylinder(round.unwrap())),
        ("chamfer", SolvedSurfaceGeometry::Plane(chamfer.unwrap())),
    ] {
        let after = cube_with(surface);
        let (operation, missing) = settled(&picks(&[3, 4]), &after);
        assert_eq!(missing, None, "{shape}");
        let operation = operation.unwrap();
        assert_eq!(operation["shape"]["kind"], shape);
        assert_eq!(
            operation["corners"]["picks"]["value"][0]["resolved"][0]["kind"],
            "edge"
        );
        let (operation, missing) = settled(&picks(&[3, 99]), &after);
        assert_eq!(operation, None, "{shape}");
        assert!(missing.unwrap().contains("input state"), "{shape}");
    }
}

#[test]
fn the_current_state_stands_for_a_state_after_a_break_corner_that_is_not_stored() {
    let round = CylinderSurface::try_new(
        Point3::new(8.0, 2.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        2.0,
    );
    let broken = cube_with(SolvedSurfaceGeometry::Cylinder(round.unwrap()));
    let corners = picks(&[3, 4]);
    let (operation, missing) = settled_from(&corners, None, Some(&broken));
    assert_eq!(missing, None);
    assert_eq!(operation.unwrap()["shape"]["kind"], "round");

    let whole = cube(&FACES);
    let (operation, missing) = settled_from(&corners, Some(&whole), Some(&broken));
    assert_eq!(operation, None);
    assert!(missing.unwrap().contains("round"));

    let (operation, missing) = settled_from(&corners, None, None);
    assert_eq!(operation, None);
    assert!(missing.unwrap().contains("no state after"));
}

#[test]
fn single_end_face_disambiguates_multiple_edges_between_two_faces() {
    let mut state = cube(&FACES);
    let mut names = BTreeMap::new();
    for (index, face) in state.records.faces.iter().enumerate() {
        names.insert(
            EntityRef::Face(face.id.clone()),
            NameEntry {
                native: Some(native(&list(u32::try_from(index + 1).unwrap()))),
                ..NameEntry::new()
            },
        );
    }
    let bottom = state
        .records
        .faces
        .iter()
        .find(|f| f.id.as_str().ends_with("#bottom"))
        .unwrap()
        .id
        .clone();
    let top = state
        .records
        .faces
        .iter()
        .find(|f| f.id.as_str().ends_with("#top"))
        .unwrap()
        .id
        .clone();
    let right = state
        .records
        .faces
        .iter()
        .find(|f| f.id.as_str().ends_with("#right"))
        .unwrap()
        .id
        .clone();
    let left = state
        .records
        .faces
        .iter()
        .find(|f| f.id.as_str().ends_with("#left"))
        .unwrap()
        .id
        .clone();
    let front = state
        .records
        .faces
        .iter()
        .find(|f| f.id.as_str().ends_with("#front"))
        .unwrap()
        .id
        .clone();
    let _ = (bottom, left);
    let list_of = |target: &FaceId| -> Vec<i64> {
        let NativeNameValue::Integers(v) = &names[&EntityRef::Face(target.clone())]
            .native
            .as_ref()
            .unwrap()
            .value
        else {
            panic!("ints");
        };
        v.clone()
    };
    let top_list = list_of(&top);
    let front_list = list_of(&front);
    let right_list = list_of(&right);
    // Duplicate an edge between top and front with a different end vertex not on right.
    let shared_edge = state
        .records
        .coedges
        .iter()
        .filter_map(|c| {
            let l = state.records.loops.iter().find(|l| l.id == c.owner_loop)?;
            (l.face == top).then_some(&c.edge)
        })
        .find(|e| {
            state.records.coedges.iter().any(|c| {
                &c.edge == *e
                    && state
                        .records
                        .loops
                        .iter()
                        .any(|l| l.id == c.owner_loop && l.face == front)
            })
        })
        .cloned()
        .unwrap();
    let dup_edge_id = mint::<cadmpeg_ir::ids::EdgeId>("synthetic:test:edge#dup");
    let mut dup_edge = state
        .records
        .edges
        .iter()
        .find(|e| e.id == shared_edge)
        .unwrap()
        .clone();
    dup_edge.id = dup_edge_id.clone();
    let ends = dup_edge.ends.as_mut().unwrap();
    let on_right = |v: &cadmpeg_ir::ids::VertexId| {
        state.records.coedges.iter().any(|c| {
            state
                .records
                .loops
                .iter()
                .any(|l| l.id == c.owner_loop && l.face == right)
                && state
                    .records
                    .edges
                    .iter()
                    .find(|e| e.id == c.edge)
                    .and_then(|e| e.ends.as_ref())
                    .is_some_and(|e| &e.start == v || &e.end == v)
        })
    };
    let away = if on_right(&ends.start) {
        ends.end.clone()
    } else {
        ends.start.clone()
    };
    ends.start = away.clone();
    ends.end = away;
    state.records.edges.push(dup_edge);
    let top_loop = state
        .records
        .loops
        .iter()
        .find(|l| l.face == top)
        .unwrap()
        .id
        .clone();
    let front_loop = state
        .records
        .loops
        .iter()
        .find(|l| l.face == front)
        .unwrap()
        .id
        .clone();
    for (suffix, owner_loop) in [("top", top_loop), ("front", front_loop)] {
        let coedge_id =
            mint::<cadmpeg_ir::ids::CoedgeId>(&format!("synthetic:test:coedge#dup-{suffix}"));
        state
            .records
            .coedges
            .push(cadmpeg_ir::topology::Coedge::new(
                coedge_id.clone(),
                owner_loop,
                dup_edge_id.clone(),
                coedge_id,
                cadmpeg_ir::topology::Sense::Forward,
            ));
    }
    state.names = names;
    let ids = identities(&state);
    let records = super::Records::new(&state, &ids);
    let resolved = records.entity(&[
        top_list.as_slice(),
        front_list.as_slice(),
        right_list.as_slice(),
    ]);
    assert_eq!(resolved, Some(EntityRef::Edge(shared_edge)));
}
