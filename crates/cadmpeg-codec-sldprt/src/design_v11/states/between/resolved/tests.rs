// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::annotations::FieldName;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::{
    Evaluation, EvaluationStatus, HeldState, StateBase, StateContent, StateDelta,
};
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::EvaluationId;
use cadmpeg_ir::design::ids::{ConfigurationId, FeatureId};
use cadmpeg_ir::design::names::NameEntry;
use cadmpeg_ir::design::refs::{EntityRef, Evaluated, Member, Position};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::Exactness;
use serde_json::Value;

use super::super::{Between, End, Held, Reader, Resolved};
use super::resolved;
use crate::design_v11::names::{native, Names, Persistent};

/// The list of the side face `local` of one feature.
fn list(local: u32) -> Vec<u32> {
    vec![74, 9, 100, 0, local]
}

/// A cube whose faces `faces` carry the lists of their locals.
fn cube(faces: &[(&str, u32)]) -> HeldState {
    let records = cadmpeg_ir::examples::unit_cube().unwrap().geometry;
    let names = records
        .faces
        .iter()
        .filter_map(|face| {
            let name = face.id.as_str().rsplit('#').next()?;
            let (_, local) = faces.iter().find(|(face, _)| *face == name)?;
            let entry = NameEntry {
                name: None,
                native: Some(native(&list(*local))),
            };
            Some((EntityRef::Face(face.id.clone()), entry))
        })
        .collect::<BTreeMap<_, _>>();
    HeldState { records, names }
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
    let (operation, derived) = resolved(operation, state)?;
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

#[test]
fn a_list_that_two_faces_carry_names_neither() {
    let state = cube(&[("front", 3), ("back", 3)]);
    assert_eq!(one(&dome(&[3]), &state), None);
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
        ("thread", json!({"face": one(), "spec": {}}), 1),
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

fn feature(name: &str, operation: FeatureOperation) -> Feature {
    Feature {
        unstated: None,
        id: FeatureId::mint(format!("sldprt:model:feature#{name}")).unwrap(),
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

fn after(feature: &Feature) -> Evaluated {
    Evaluated::State(Position::After(Member::Feature(feature.id.clone())))
}

/// What the state after the first of `features` resolves, as the evaluation
/// of a site whose latest state has the base `base` and the status `status`.
fn read(features: &[Feature], base: StateBase, status: EvaluationStatus) -> Vec<Resolved> {
    let records = HashMap::new();
    let persistent = Persistent {
        faces: &[],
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
    };
    let end = End {
        configuration: None,
        base,
        status,
        held: Held::Empty,
    };
    reader.resolved(&end, &features[0].id, &cube(&FACES))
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
                derived: vec![FieldName::from_static("definition")],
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
    let records = super::Records::new(&state);
    let list = list(4).into_iter().map(i64::from).collect::<Vec<_>>();
    assert!(matches!(records.entity(&[&list]), Some(EntityRef::Face(_))));
    let ambiguous = cube(&[("top", 4), ("bottom", 4)]);
    assert!(super::Records::new(&ambiguous).entity(&[&list]).is_none());
}
