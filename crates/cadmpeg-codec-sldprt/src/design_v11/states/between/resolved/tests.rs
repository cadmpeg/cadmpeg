// SPDX-License-Identifier: Apache-2.0

use cadmpeg_test_support::design::bare_feature;
use std::collections::{BTreeMap, HashMap};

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
use cadmpeg_ir::design::ids::{ConfigurationId, FeatureId};
use cadmpeg_ir::design::names::{NameEntry, NativeNameValue};
use cadmpeg_ir::design::ops::sheet_metal::{CornerBreak, SheetMetalKind};
use cadmpeg_ir::design::refs::{EntityRef, Evaluated, Member, Position};
use cadmpeg_ir::geometry::analytic::{CylinderSurface, PlaneSurface};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::{FaceId, ProductDefinitionId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::Exactness;
use serde_json::Value;

use super::super::{carriers, Between, BlendUnavailable, End, Held, Reader, Resolved};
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

/// `operation` with the records of `state` that its picks resolve to, and the
/// paths of the `resolved` fields that are derived. `None` where no pick
/// resolves.
fn resolved(
    operation: &FeatureOperation,
    state: &HeldState,
) -> Option<(FeatureOperation, Vec<FieldName>)> {
    resolve_operation(operation, state).resolved
}

/// The stored lists of `state`, each face of which carries one list: its
/// native name.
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
use cadmpeg_ir::document::Topology;

/// The list of the side face `local` of one feature.
fn list(local: u32) -> Vec<u32> {
    vec![74, 9, 100, 0, local]
}

/// A cube whose faces `faces` carry the lists of their locals.
fn cube(faces: &[(&str, u32)]) -> HeldState {
    let faces = faces
        .iter()
        .map(|(face, local)| (*face, vec![list(*local)]))
        .collect::<Vec<_>>();
    merged_cube(&faces).0
}

/// A cube whose faces `faces` carry their lists, and the stored lists. The
/// native name of a face of merged faces is its lists end to end.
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
            name: None,
            native: Some(native(&lists.concat())),
        };
        names.insert(EntityRef::Face(face.id.clone()), entry);
        identities.extend(lists.iter().map(|values| NativeIdentity {
            target: face.id.clone(),
            values: values.clone(),
        }));
    }
    (HeldState { records, names }, identities)
}

const FACES: [(&str, u32); 6] = [
    ("bottom", 1),
    ("top", 2),
    ("front", 3),
    ("right", 4),
    ("back", 5),
    ("left", 6),
];

/// A selection of one pick, whose native name is the lists of `locals`.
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

/// The records that the one pick of `operation` resolves to in `state`, as
/// their kind and key, and the fields that are derived.
fn one(operation: &FeatureOperation, state: &HeldState) -> Option<(String, Vec<String>)> {
    stored_one(operation, state, &identities(state))
}

/// [`one`] in `state`, whose faces carry the stored lists `identities`.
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

#[test]
fn a_face_is_the_record_that_carries_its_list() {
    assert_eq!(
        one(&dome(&[5]), &cube(&FACES)),
        Some(("face back".to_owned(), Vec::new()))
    );
    assert_eq!(one(&dome(&[7]), &cube(&FACES)), None);
}

#[test]
fn a_mirror_face_resolves_in_the_stored_input_state() {
    let plane = json!({"inputs": [{"reference": {"kind": "picks", "value": picks(&[2])}}], "after": [], "resolved_in": {}});
    let mirror = operation(
        "pattern",
        json!({
            "seeds": {"kind": "features", "features": {"at": {"kind": "input"}, "picks": {"kind": "unread"}}},
            "layout": {"kind": "mirror", "value": {"plane": plane}},
            "instances": {"kind": "implicit", "value": []}
        }),
    );
    let (resolved_mirror, _) = resolved(&mirror, &cube(&FACES)).unwrap();
    let value = json::to_value(resolved_mirror).unwrap();
    let picks = &value["value"]["layout"]["value"]["plane"]["inputs"][0]["reference"]["value"]
        ["picks"]["value"];
    let face = &picks[0]["resolved"][0];
    assert_eq!(face["kind"], "face");
    assert!(face["value"].as_str().unwrap().ends_with("#top"));
    assert!(resolved(&mirror, &cube(&[])).is_none());
}

#[test]
fn a_thread_face_resolves_only_in_a_matching_input_state() {
    let thread = operation("thread", json!({"face": picks(&[2]), "spec": {}}));
    let (resolved_thread, _) = resolved(&thread, &cube(&FACES)).unwrap();
    let value = json::to_value(resolved_thread).unwrap();
    let face = &value["value"]["face"]["picks"]["value"][0]["resolved"][0];
    assert_eq!(face["kind"], "face");
    assert!(face["value"].as_str().unwrap().ends_with("#top"));
    assert!(resolved(&thread, &cube(&[])).is_none());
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

/// The faces of the cube with their lists, the top with `top`.
fn with_top(top: &[Vec<u32>]) -> Vec<(&'static str, Vec<Vec<u32>>)> {
    FACES
        .map(|(face, local)| match face {
            "top" => (face, top.to_vec()),
            _ => (face, vec![list(local)]),
        })
        .to_vec()
}

/// The top of the cube merged the faces of lists 2 and 8.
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

/// The top of the cube merged a face of list 2 with two faces whose lists are
/// of classes that wrap a hop (`moMirPatternSurfIdRep_c`,
/// `moLPatternSurfIdRep_c`). Each stored list names the top, though its
/// native name does not split into lists.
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

/// The front is a piece of a split face that carries list 3; the back merged
/// that face with the face of list 5.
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

#[test]
fn a_list_that_two_faces_carry_names_neither() {
    let state = cube(&[("front", 3), ("back", 3)]);
    assert_eq!(one(&dome(&[3]), &state), None);
}

/// The part's lists, as the name table of the current state holds them.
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

/// The name entries of a state's faces, as a delta table holds them.
fn entry_table(state: &HeldState) -> BTreeMap<EntityRef, Option<NameEntry>> {
    state
        .names
        .iter()
        .map(|(entity, entry)| (entity.clone(), Some(entry.clone())))
        .collect()
}

/// A state that stores its records with the names of their faces keeps each
/// face's lists there, and a pick of a feature resolves in it through them.
#[test]
fn a_stored_state_names_its_faces_through_its_own_name_entries() {
    let state = cube(&FACES);
    let table = entry_table(&state);
    let names = part_names();
    let held = Held::Evaluation {
        records: &state.records,
        names: &table,
    };
    let lists = held.identities(&names);
    assert_eq!(lists.len(), FACES.len());
    let back = lists
        .iter()
        .find(|identity| identity.values == list(5))
        .expect("the lists name the face of list 5");
    assert!(back.target.as_str().ends_with("#back"));
    let record = |identities: &[NativeIdentity<FaceId>]| {
        stored_one(&dome(&[5]), &state, identities).map(|(record, _)| record)
    };
    assert_eq!(record(&lists).as_deref(), Some("face back"));
    assert_eq!(record(&Held::Empty.identities(&names)), None);
}

/// A face of merged faces is named by each list its native name holds end to
/// end; a list of a class whose own words the name does not state ends them.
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

/// A state takes the lists its own decode states, and the lists of the state
/// it rests on for each face its decode does not state.
#[test]
fn a_state_keeps_the_lists_of_the_state_it_rests_on() {
    let face = |name: &str| FaceId::mint(format!("sldprt:brep:face#{name}")).unwrap();
    let identity = |name: &str, local: u32| NativeIdentity {
        target: face(name),
        values: list(local),
    };
    let base = [identity("a", 1), identity("b", 2)];
    let restated = [identity("b", 3)];
    let identities = super::super::state_identities(&base, restated.to_vec());
    assert_eq!(identities.len(), 2);
    assert_eq!(
        (&identities[0].target, &identities[0].values),
        (&face("a"), &list(1))
    );
    assert_eq!(
        (&identities[1].target, &identities[1].values),
        (&face("b"), &list(3))
    );
}

/// The current geometry states its faces' lists as the part stores them, not
/// in the state's name table.
#[test]
fn the_current_state_keeps_the_lists_of_the_part() {
    let state = cube(&FACES);
    let face = state.records.faces[0].id.clone();
    let stored = vec![NativeIdentity {
        target: face.clone(),
        values: list(1),
    }];
    let records = HashMap::new();
    let body = cadmpeg_ir::ids::BodyId::mint("sldprt:brep:body#1").unwrap();
    let names = Names::new(
        Persistent {
            faces: &stored,
            wrapped: &[],
            bodies: &[],
        },
        &[],
        &records,
    );
    let geometry = Topology::default();
    let bodies = [body];
    let held = Held::Current {
        geometry: &geometry,
        names: &state.names,
        bodies: &bodies,
    };
    let lists = held.identities(&names);
    assert_eq!(lists.len(), 1);
    assert_eq!(lists[0].target, face);
    assert_eq!(lists[0].values, list(1));
}

/// Edge 4 of the cube lies between its front and its top.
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

/// The right and the back of the cube carry one list, so its edges 5 and 6
/// lie between faces of the same two lists. Edge 5, between the right and the
/// top, ends at the front and at the back; edge 6, between the back and the
/// top, ends at the right and at the left.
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

/// A fillet that selects edge 4 of the cube and the edges of its top.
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

/// A fillet of edge 4 of the cube, from corner 4 at the left to corner 5 at
/// the right, whose radii start at the vertex that `start` picks.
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

/// The position of the vertex that the chain start `start` resolves to in
/// `state`, and the fields that are derived.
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
    // The bottom and the back meet no end of the edge, the top meets both,
    // and list 9 names no face.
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

/// What the state after the first of `features` resolves, as the evaluation
/// of a site whose latest state has the base `base` and the status `status`.
fn read(features: &[Feature], base: StateBase, status: EvaluationStatus) -> Vec<Resolved> {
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
        definition: &ProductDefinitionId::mint("sldprt:model:product-definition#root").unwrap(),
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
    let state = cube(&FACES);
    reader.resolved(&end, &features[0].id, &state, &identities(&state))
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
    let other = EvaluationId::mint("sldprt:model:evaluation#other").unwrap();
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
        id: EvaluationId::mint("sldprt:model:evaluation#stored").unwrap(),
        scope: ProductDefinitionId::mint("sldprt:model:product-definition#root").unwrap(),
        configuration: configuration.cloned(),
        of: after(&a),
        status: EvaluationStatus::Current,
        content,
        native_ref: None,
    };
    let content = || {
        Some(StateContent {
            base: StateBase::Empty,
            delta: StateDelta::default(),
        })
    };
    let kept = |stored: Evaluation| {
        let mut between = Between {
            resolved: vec![Resolved {
                feature: FeatureId::mint("sldprt:model:feature#b").unwrap(),
                operation: dome(&[2]),
                at: after(&a),
                derived: vec![cadmpeg_ir::field_name!("definition")],
            }],
            ..Between::default()
        };
        between.settle(None, &[stored]);
        (
            between.resolved.len(),
            between.annotations.exactness().len(),
        )
    };
    let other = ConfigurationId::mint("sldprt:model:configuration#other").unwrap();
    assert_eq!(kept(stored(None, content())), (1, 1));
    assert_eq!(kept(stored(Some(&other), None)), (1, 1));
    assert_eq!(kept(stored(Some(&other), content())), (0, 0));
}

/// The part's fillets pick edges of the states between its features, which it
/// stores.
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

#[test]
fn face_operand_requires_one_input_face() {
    let state = cube(&[("top", 4)]);
    let faces = identities(&state);
    let records = super::Records::new(&state, &faces);
    let list = list(4).into_iter().map(i64::from).collect::<Vec<_>>();
    assert!(matches!(records.entity(&[&list]), Some(EntityRef::Face(_))));
    let ambiguous = cube(&[("top", 4), ("bottom", 4)]);
    let faces = identities(&ambiguous);
    assert!(super::Records::new(&ambiguous, &faces)
        .entity(&[&list])
        .is_none());
}

fn cube_with_edge4(
    carrier: cadmpeg_ir::topology::EdgeCarrier,
    ends: Option<cadmpeg_ir::topology::EdgeEnds>,
    extra_curve: Option<cadmpeg_ir::geometry::Curve>,
) -> HeldState {
    let mut state = cube(&FACES);
    if let Some(curve) = extra_curve {
        state.records.curves.push(curve);
    }
    let edge = state
        .records
        .edges
        .iter_mut()
        .find(|edge| edge.id.as_str() == "synthetic:cube:edge#4")
        .unwrap();
    edge.carrier = carrier;
    edge.ends = ends;
    state
}

fn fillet_op(locals: &[u32]) -> FeatureOperation {
    operation(
        "fillet",
        json!({
            "sets": [{"kind": "edges", "edges": picks(locals), "section": {}, "hold": [null, null]}],
            "controls": controls()
        }),
    )
}

fn first_pick(op: &FeatureOperation) -> cadmpeg_ir::design::selection::Picked {
    match op {
        FeatureOperation::Fillet(fillet) => {
            let cadmpeg_ir::design::ops::dressup::FilletSet::Edges { edges, .. } = &fillet.sets[0]
            else {
                panic!("expected edge set");
            };
            let cadmpeg_ir::design::selection::Picks::Named(picks) = &edges.picks else {
                panic!("expected named picks");
            };
            picks.as_slice()[0].clone()
        }
        FeatureOperation::Chamfer(chamfer) => {
            let cadmpeg_ir::design::selection::Picks::Named(picks) = &chamfer.sets[0].edges.picks
            else {
                panic!("expected named picks");
            };
            picks.as_slice()[0].clone()
        }
        _ => panic!("expected blend operation"),
    }
}

/// Binds the first of the named `picks` to an edge that no face or end names.
fn bind_first_to_bounded_edge<O: cadmpeg_ir::design::selection::MemberOrder>(
    picks: &mut cadmpeg_ir::design::selection::Picks<O>,
) {
    if let cadmpeg_ir::design::selection::Picks::Named(members) = picks {
        let mut v = members.as_slice().to_vec();
        v[0].target = cadmpeg_ir::design::selection::PickTarget::Entity(
            cadmpeg_ir::design::names::TopoName::Bounded {
                faces: std::collections::BTreeSet::new(),
                ends: std::collections::BTreeSet::new(),
                index: None,
            },
        );
        *members = cadmpeg_ir::design::selection::Members::new(v).unwrap();
    }
}

fn entity_fillet(locals: &[u32]) -> FeatureOperation {
    let mut op = fillet_op(locals);
    if let FeatureOperation::Fillet(fillet) = &mut op {
        if let cadmpeg_ir::design::ops::dressup::FilletSet::Edges { edges, .. } =
            &mut fillet.sets[0]
        {
            bind_first_to_bounded_edge(&mut edges.picks);
        }
    }
    op
}

fn entity_chamfer(locals: &[u32]) -> FeatureOperation {
    let mut op = chamfer(locals);
    if let FeatureOperation::Chamfer(chamfer) = &mut op {
        bind_first_to_bounded_edge(&mut chamfer.sets[0].edges.picks);
    }
    op
}

#[test]
fn blend_edge_witness_carries_line_circle_ellipse_nurbs_and_transformed_geometry() {
    use cadmpeg_ir::geometry::analytic::{
        CircleCurve, EllipseCurve, LineCurve, OrderedMajorRadius,
    };
    use cadmpeg_ir::geometry::nurbs::{KnotVector, NurbsCurve, NurbsPoles3};
    use cadmpeg_ir::geometry::{
        Curve, CurveGeometry, InlineCurve, PlacedCurve, SolvedCurveGeometry,
    };
    use cadmpeg_ir::ids::CurveId;
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::PositiveLength;
    use cadmpeg_ir::topology::{EdgeCarrier, EdgeEnds};
    use cadmpeg_ir::transform::Transform;
    use cadmpeg_ir::units::{FinitePoint3, OrthonormalFrame3, UnitVector3};

    let base_state = cube(&FACES);
    let edge4 = base_state
        .records
        .edges
        .iter()
        .find(|e| e.id.as_str() == "synthetic:cube:edge#4")
        .unwrap()
        .clone();
    let line_curve_id = edge4.carrier.curve().unwrap().clone();

    // 1. Unbounded Line with distinct endpoints -> Line inline curve + computed midpoint/direction.
    let state_line = cube_with_edge4(EdgeCarrier::Curve(line_curve_id), edge4.ends.clone(), None);
    let res = resolve_operation(&entity_fillet(&[3, 2, 4, 6]), &state_line);
    assert!(res.blend_unavailable.is_empty());
    let witness = first_pick(&res.resolved.unwrap().0).witness.unwrap();
    assert!(has_source_geometry(&witness));
    assert!(matches!(witness.curves.as_slice(), [InlineCurve::Line(_)]));
    assert_eq!(witness.point.unwrap().get(), Point3::new(5.0, 0.0, 10.0));
    assert!(witness.direction.is_some());
    assert!(witness.endpoints.is_some());

    // 2. Open circular arc (`Bounded`) -> Circle inline curve + arc midpoint + tangent.
    let circle_id = CurveId::mint("synthetic:test:curve#circle").unwrap();
    let frame = OrthonormalFrame3::new(
        Vector3::from(UnitVector3::Z_AXIS),
        Vector3::from(UnitVector3::X_AXIS),
    )
    .unwrap();
    let circle = CircleCurve::new(FinitePoint3::ZERO, frame, PositiveLength::new(2.0).unwrap());
    let circle_rec = Curve {
        id: circle_id.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)),
        parameter_range: None,
        source_object: None,
    };
    let state_arc = cube_with_edge4(
        EdgeCarrier::new(
            Some(circle_id.clone()),
            Some([0.0, std::f64::consts::FRAC_PI_2]),
        )
        .unwrap(),
        edge4.ends.clone(),
        Some(circle_rec.clone()),
    );
    let res = resolve_operation(&entity_chamfer(&[3, 2, 4, 6]), &state_arc);
    assert!(res.blend_unavailable.is_empty());
    let witness = first_pick(&res.resolved.unwrap().0).witness.unwrap();
    assert!(has_source_geometry(&witness));
    assert!(matches!(
        witness.curves.as_slice(),
        [InlineCurve::Circle(_)]
    ));
    let mid = witness.point.unwrap().get();
    let expected_coord = std::f64::consts::SQRT_2;
    assert!((mid.x - expected_coord).abs() < 1e-12 && (mid.y - expected_coord).abs() < 1e-12);
    assert!(witness.direction.is_some());

    // 3. Closed circle with no vertices and with equal start/end vertices.
    let closed_vertex = edge4
        .ends
        .as_ref()
        .map(|ends| EdgeEnds::new(ends.start.clone(), ends.start.clone()));
    for ends in [None, closed_vertex] {
        let state_closed = cube_with_edge4(
            EdgeCarrier::Curve(circle_id.clone()),
            ends.clone(),
            Some(circle_rec.clone()),
        );
        let res = resolve_operation(&entity_fillet(&[3, 2]), &state_closed);
        assert!(res.blend_unavailable.is_empty());
        let witness = first_pick(&res.resolved.unwrap().0).witness.unwrap();
        assert!(has_source_geometry(&witness));
        assert!(matches!(
            witness.curves.as_slice(),
            [InlineCurve::Circle(_)]
        ));
        let mid = witness.point.unwrap().get();
        assert!((mid.x + 2.0).abs() < 1e-12 && mid.y.abs() < 1e-12);
        assert_eq!(witness.endpoints.is_some(), ends.is_some());
    }

    // 4. Ellipse (`Bounded`).
    let ellipse_id = CurveId::mint("synthetic:test:curve#ellipse").unwrap();
    let radii = OrderedMajorRadius::new(
        PositiveLength::new(3.0).unwrap(),
        PositiveLength::new(1.5).unwrap(),
    )
    .unwrap();
    let ellipse = EllipseCurve::new(FinitePoint3::ZERO, frame, radii);
    let state_ellipse = cube_with_edge4(
        EdgeCarrier::new(Some(ellipse_id.clone()), Some([0.0, std::f64::consts::PI])).unwrap(),
        edge4.ends.clone(),
        Some(Curve {
            id: ellipse_id,
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse)),
            parameter_range: None,
            source_object: None,
        }),
    );
    let res = resolve_operation(&entity_fillet(&[3, 2, 4, 6]), &state_ellipse);
    assert!(res.blend_unavailable.is_empty());
    let witness = first_pick(&res.resolved.unwrap().0).witness.unwrap();
    assert!(matches!(
        witness.curves.as_slice(),
        [InlineCurve::Ellipse(_)]
    ));
    assert!(witness.point.is_some());

    // 5. Open NURBS (`Curve` with no interval) still carries InlineCurve::Nurbs + endpoints.
    let nurbs_id = CurveId::mint("synthetic:test:curve#nurbs").unwrap();
    let nurbs = NurbsCurve::new(
        1,
        KnotVector::new(vec![0.0, 0.0, 1.0, 1.0]).unwrap(),
        NurbsPoles3::from_lanes(
            vec![
                FinitePoint3::ZERO,
                FinitePoint3::new(Point3::new(10.0, 0.0, 0.0)).unwrap(),
            ],
            None,
        )
        .unwrap(),
        false,
    )
    .unwrap();
    let state_nurbs = cube_with_edge4(
        EdgeCarrier::Curve(nurbs_id.clone()),
        edge4.ends.clone(),
        Some(Curve {
            id: nurbs_id,
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)),
            parameter_range: None,
            source_object: None,
        }),
    );
    let res = resolve_operation(&entity_fillet(&[3, 2, 4, 6]), &state_nurbs);
    assert!(res.blend_unavailable.is_empty());
    let witness = first_pick(&res.resolved.unwrap().0).witness.unwrap();
    assert!(has_source_geometry(&witness));
    assert!(matches!(witness.curves.as_slice(), [InlineCurve::Nurbs(_)]));
    assert!(witness.endpoints.is_some());

    // 6. Transformed line -> InlineCurve::Transformed + midpoint + direction.
    let placed_id = CurveId::mint("synthetic:test:curve#placed").unwrap();
    let placed = PlacedCurve::try_new(
        Box::new(SolvedCurveGeometry::Line(LineCurve::new(
            FinitePoint3::ZERO,
            UnitVector3::X_AXIS,
        ))),
        Transform::identity(),
    )
    .unwrap();
    let state_placed = cube_with_edge4(
        EdgeCarrier::Curve(placed_id.clone()),
        edge4.ends,
        Some(Curve {
            id: placed_id,
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Transformed(placed)),
            parameter_range: None,
            source_object: None,
        }),
    );
    let res = resolve_operation(&entity_fillet(&[3, 2, 4, 6]), &state_placed);
    assert!(res.blend_unavailable.is_empty());
    let witness = first_pick(&res.resolved.unwrap().0).witness.unwrap();
    assert!(matches!(
        witness.curves.as_slice(),
        [InlineCurve::Transformed { .. }]
    ));
    assert_eq!(witness.point.unwrap().get(), Point3::new(5.0, 0.0, 10.0));
}

#[test]
fn unavailable_blend_edge_geometry_reports_each_cause() {
    use cadmpeg_ir::geometry::{Curve, CurveGeometry};
    use cadmpeg_ir::ids::{CurveId, ProceduralCurveId};
    use cadmpeg_ir::topology::EdgeCarrier;

    let base_state = cube(&FACES);
    let edge4 = base_state
        .records
        .edges
        .iter()
        .find(|e| e.id.as_str() == "synthetic:cube:edge#4")
        .unwrap()
        .clone();

    // Unsolved procedural curve: endpoints retained on witness, diagnostic emitted.
    let proc_id = CurveId::mint("synthetic:test:curve#proc").unwrap();
    let proc_curve = Curve {
        id: proc_id.clone(),
        geometry: CurveGeometry::Procedural {
            construction: ProceduralCurveId::mint("synthetic:test:proc#1").unwrap(),
            cache: None,
        },
        parameter_range: None,
        source_object: None,
    };
    let state_proc = cube_with_edge4(
        EdgeCarrier::Curve(proc_id),
        edge4.ends.clone(),
        Some(proc_curve),
    );
    let res = resolve_operation(&entity_fillet(&[3, 2, 4, 6]), &state_proc);
    assert_eq!(
        res.blend_unavailable,
        vec!["the resolved edge's carrier curve is unsolved"]
    );
    let witness = first_pick(&res.resolved.unwrap().0).witness.unwrap();
    assert!(witness.endpoints.is_some());
    assert!(!has_source_geometry(&witness));

    // Composite curve with no inline curve or midpoint reports its diagnostic.
    let comp_id = CurveId::mint("synthetic:test:curve#composite").unwrap();
    let line_curve_id = edge4.carrier.curve().unwrap().clone();
    let comp = cadmpeg_ir::geometry::SolvedCurveGeometry::Composite {
        segments: cadmpeg_ir::geometry::CompositeCurveSegments::try_from(vec![
            cadmpeg_ir::geometry::CompositeCurveSegment {
                curve: line_curve_id,
                same_sense: true,
                transition: cadmpeg_ir::geometry::CompositeCurveTransition::Continuous,
            },
        ])
        .unwrap(),
        self_intersect: None,
    };
    let state_comp = cube_with_edge4(
        EdgeCarrier::new(Some(comp_id.clone()), Some([0.0, 10.0])).unwrap(),
        edge4.ends,
        Some(Curve {
            id: comp_id,
            geometry: CurveGeometry::Solved(comp),
            parameter_range: None,
            source_object: None,
        }),
    );
    let res = resolve_operation(&entity_fillet(&[3, 2, 4, 6]), &state_comp);
    assert_eq!(
        res.blend_unavailable,
        vec!["the resolved edge has no inline curve or midpoint"]
    );

    // Free edge carrier without endpoints or curve.
    let state_free = cube_with_edge4(EdgeCarrier::Free, None, None);
    let res = resolve_operation(&entity_chamfer(&[3, 2, 4, 6]), &state_free);
    assert_eq!(
        res.blend_unavailable,
        vec!["the resolved edge carries no curve"]
    );

    // Missing bounding face in state.
    let res = resolve_operation(&entity_fillet(&[99, 2, 4, 6]), &base_state);
    assert!(res.resolved.is_none());
    assert_eq!(
        res.blend_unavailable,
        vec!["a bounding face is not in the stored input state"]
    );

    // No edge between bottom (1) and top (2).
    let res = resolve_operation(&entity_fillet(&[1, 2, 4, 6]), &base_state);
    assert!(res.resolved.is_none());
    assert_eq!(
        res.blend_unavailable,
        vec!["no edge lies between the bounding faces in the stored input state"]
    );

    // Multiple edges between faces without end faces / non-unique end faces.
    let mut faces = FACES;
    faces[4].1 = 4;
    let ambig_state = cube(&faces);
    let res = resolve_operation(&entity_chamfer(&[2, 4]), &ambig_state);
    assert_eq!(
        res.blend_unavailable,
        vec!["multiple edges lie between the bounding faces without end faces"]
    );
    let res = resolve_operation(&entity_chamfer(&[2, 4, 4, 2]), &ambig_state);
    assert_eq!(
        res.blend_unavailable,
        vec!["the end faces do not select one edge in the stored input state"]
    );

    // Non-blend operations do not record blend_unavailable.
    let split = operation(
        "split",
        json!({"mode": {"kind": "by_tools", "targets": picks(&[99, 2]), "tools": {"kind": "geometry", "tools": picks(&[99, 2])}}}),
    );
    assert!(resolve_operation(&split, &base_state)
        .blend_unavailable
        .is_empty());

    // Existing pick witness is preserved.
    let mut existing = entity_fillet(&[3, 2, 4, 6]);
    let preset = cadmpeg_ir::design::selection::Witness {
        point: Some(cadmpeg_ir::units::FinitePoint3::ZERO),
        endpoints: Some([
            cadmpeg_ir::units::FinitePoint3::ZERO,
            cadmpeg_ir::units::FinitePoint3::ZERO,
        ]),
        ..Default::default()
    };
    if let FeatureOperation::Fillet(fillet) = &mut existing {
        if let cadmpeg_ir::design::ops::dressup::FilletSet::Edges { edges, .. } =
            &mut fillet.sets[0]
        {
            if let cadmpeg_ir::design::selection::Picks::Named(members) = &mut edges.picks {
                let mut v = members.as_slice().to_vec();
                v[0].witness = Some(preset.clone());
                *members = cadmpeg_ir::design::selection::Members::new(v).unwrap();
            }
        }
    }
    let res = resolve_operation(&existing, &base_state);
    assert!(res.blend_unavailable.is_empty());
    assert_eq!(first_pick(&res.resolved.unwrap().0).witness, Some(preset));
}

#[test]
fn blend_edge_geometry_losses_aggregates_missing_features_and_unstated_inputs() {
    use super::super::blend_edge_geometry_losses;

    let state = cube(&FACES);
    let resolved_fillet = resolve_operation(&entity_fillet(&[3, 2, 4, 6]), &state)
        .resolved
        .unwrap()
        .0;
    assert!(blend_edge_geometry_losses(&[feature("ok", resolved_fillet)], &[]).is_none());

    // Native-only fillet emits no blend-edge-geometry-unavailable loss.
    let native_fillet = operation(
        "fillet",
        json!({
            "sets": [{"kind": "edges", "edges": picks(&[3, 2, 4, 6]), "section": {}, "hold": [null, null]}],
            "controls": controls()
        }),
    );
    assert!(blend_edge_geometry_losses(&[feature("nat", native_fillet)], &[]).is_none());

    // Aggregated loss across 10 features (exceeding NAMED_INSTANCES_PER_NOTE = 8).
    let mut features = Vec::new();
    let mut unavailable = Vec::new();
    for i in 0..10 {
        let feat = feature(&format!("f{i}"), entity_fillet(&[3, 2, 4, 6]));
        if i == 0 {
            unavailable.push(BlendUnavailable {
                feature: feat.id.clone(),
                at: after(&feat),
                reasons: vec!["a bounding face is not in the stored input state"],
            });
        }
        features.push(feat);
    }
    let note = blend_edge_geometry_losses(&features, &unavailable).expect("loss expected");
    assert_eq!(
        note.code,
        SldprtLossCode::DesignBlendEdgeGeometryUnavailable.kind()
    );
    assert!(note.message.contains("10 blend edges"));
    assert!(note.message.contains("10 features"));
    assert!(note.message.contains(
        "sldprt:model:feature#f0 (1 edge: a bounding face is not in the stored input state)"
    ));
    assert!(note.message.contains(
        "sldprt:model:feature#f1 (1 edge: the input state before the feature is not stated)"
    ));
    assert!(note.message.contains("and 2 more"));
}

#[test]
fn arc_bounded_fillet_and_chamfer_picks_bind_side_generator_and_witness() {
    use cadmpeg_ir::design::ids::{FeatureId, SketchEntityId};
    use cadmpeg_ir::design::names::{GenerationRole, Generator, NameKind, TopoName};
    use cadmpeg_ir::design::selection::PickTarget;
    use cadmpeg_ir::ids::FaceId;

    let mut state = cube(&FACES);
    let face = |name: &str| FaceId::mint(format!("synthetic:cube:face#{name}")).unwrap();
    let extrude_id = FeatureId::mint("synthetic:test:feature#boss").unwrap();
    let arc_id = SketchEntityId::mint("synthetic:test:sketch-entity#arc").unwrap();
    let line_id = SketchEntityId::mint("synthetic:test:sketch-entity#line").unwrap();
    let arc_face_name = TopoName::Generated {
        kind: NameKind::Face,
        feature: extrude_id.clone(),
        role: Some(GenerationRole::Side),
        generator: Some(Generator::SketchEntity(arc_id.clone())),
        index: None,
    };
    let line_face_name = TopoName::Generated {
        kind: NameKind::Face,
        feature: extrude_id.clone(),
        role: Some(GenerationRole::Side),
        generator: Some(Generator::SketchEntity(line_id)),
        index: None,
    };
    let top_face_name = TopoName::Generated {
        kind: NameKind::Face,
        feature: extrude_id.clone(),
        role: Some(GenerationRole::End),
        generator: None,
        index: Some(0),
    };
    let end_right_name = TopoName::Generated {
        kind: NameKind::Face,
        feature: extrude_id.clone(),
        role: Some(GenerationRole::Side),
        generator: None,
        index: Some(4),
    };
    let end_left_name = TopoName::Generated {
        kind: NameKind::Face,
        feature: extrude_id,
        role: Some(GenerationRole::Side),
        generator: None,
        index: Some(6),
    };
    for (face_id, topo_name) in [
        (face("front"), arc_face_name.clone()),
        (face("top"), top_face_name.clone()),
        (face("right"), end_right_name.clone()),
        (face("left"), end_left_name.clone()),
        (face("back"), line_face_name),
    ] {
        state
            .names
            .entry(EntityRef::Face(face_id))
            .or_insert_with(|| NameEntry {
                name: None,
                native: None,
            })
            .name = Some(topo_name);
    }

    let bounded = TopoName::Bounded {
        faces: [arc_face_name, top_face_name].into_iter().collect(),
        ends: [end_right_name, end_left_name].into_iter().collect(),
        index: None,
    };
    for mut op in [entity_fillet(&[3, 2, 4, 6]), entity_chamfer(&[3, 2, 4, 6])] {
        match &mut op {
            FeatureOperation::Fillet(fillet) => {
                let cadmpeg_ir::design::ops::dressup::FilletSet::Edges { edges, .. } =
                    &mut fillet.sets[0]
                else {
                    panic!("expected edge set");
                };
                let cadmpeg_ir::design::selection::Picks::Named(members) = &mut edges.picks else {
                    panic!("expected named picks");
                };
                let mut v = members.as_slice().to_vec();
                v[0].target = PickTarget::Entity(bounded.clone());
                *members = cadmpeg_ir::design::selection::Members::new(v).unwrap();
            }
            FeatureOperation::Chamfer(chamfer) => {
                let cadmpeg_ir::design::selection::Picks::Named(members) =
                    &mut chamfer.sets[0].edges.picks
                else {
                    panic!("expected named picks");
                };
                let mut v = members.as_slice().to_vec();
                v[0].target = PickTarget::Entity(bounded.clone());
                *members = cadmpeg_ir::design::selection::Members::new(v).unwrap();
            }
            _ => panic!("expected blend"),
        }
        let res = resolve_operation(&op, &state);
        assert!(res.blend_unavailable.is_empty());
        let pick = first_pick(&res.resolved.unwrap().0);
        assert_eq!(pick.target, PickTarget::Entity(bounded.clone()));
        assert!(pick.resolved.is_some());
        let witness = pick.witness.expect("blend edge witness");
        assert!(has_source_geometry(&witness));
        assert!(witness.point.is_some());
        assert!(witness.endpoints.is_some());
        let PickTarget::Entity(TopoName::Bounded { faces, .. }) = &pick.target else {
            panic!("expected bounded target");
        };
        assert!(faces.iter().any(|face| matches!(
            face,
            TopoName::Generated {
                generator: Some(Generator::SketchEntity(id)),
                ..
            } if id == &arc_id
        )));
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

/// The unit cube after `broken` replaces the surface of its left face.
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

/// What the states before and after a break corner of `corners`, whose
/// operation states no shape, settle: the operation, and what is missing.
fn settled(corners: &Value, after: &HeldState) -> (Option<Value>, Option<&'static str>) {
    settled_from(corners, Some(after), None)
}

/// [`settled`] where the file stores the state `after` directly after the
/// feature, or none, and holds the current state `current`.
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
        definition: &ProductDefinitionId::mint("sldprt:model:product-definition#root").unwrap(),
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
    between.settle(None, &[]);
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
fn a_break_corner_that_leaves_no_broken_face_stays_unproven() {
    let (operation, missing) = settled(&picks(&[3, 4]), &cube(&FACES));
    assert_eq!(operation, None);
    assert!(missing.unwrap().contains("round"));
}
