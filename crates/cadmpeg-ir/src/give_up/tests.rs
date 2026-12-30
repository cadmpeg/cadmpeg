// SPDX-License-Identifier: Apache-2.0
//! The give-up of a record: the part it leaves, the records it drops, and
//! the records it states in a partial form.

use super::{release_lost, References};
use crate::arenas::Arena;
use crate::design::feature::FeatureOperation;
use crate::document::CadIr;
use crate::ids::{FaceId, Identity};
use crate::test_support::give_up::{
    after_extrude, delta, feature, holds, lose, native_name, projecting, run, run_annotated, seed,
    stored_state, CODEC,
};
use crate::NativeUnknownRecord;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use std::collections::{BTreeMap, BTreeSet};

mod lost_product_members;
mod release_lost_ids;

#[test]
fn a_stored_feature_whose_option_names_a_lost_record_states_its_operation_unread() {
    for map in ["native_options", "source_settings"] {
        let mut ir = CadIr::empty();
        let base = feature(
            "base",
            json!({"kind": "unresolved", "value": {"family": "extrude", "native_options": {}, "source_settings": {}}}),
        );
        let mut operation = json!({"kind": "stored", "value": {
            "bodies": [], "tessellations": [], "origin": {"kind": "base"},
            "native_options": {}, "source_settings": {}
        }});
        let kept = feature("kept", operation.clone());
        operation["value"][map] = json!({"test:seed": {"kind": "ordered_selection", "value": {
            "at": {"kind": "pinned", "value": {"kind": "after", "value": {"kind": "container", "value": "test:design:container#timeline"}}},
            "picks": {"kind": "named", "value": [{"target": {"kind": "datum", "value": {"feature": base.id.as_str()}}}]}
        }}});
        let mut lost = feature("lost", operation);
        ir.design.features = vec![base.clone(), kept.clone(), lost.clone()];
        let (outcome, _) = run(&mut ir, seed("design", "features", base.id.as_str()));
        assert!(outcome.dropped.is_empty());
        assert_eq!(
            outcome.marked,
            BTreeSet::from([lost.id.as_str().to_owned()])
        );
        lost.definition.operation = FeatureOperation::Native {
            kind: crate::codec_name!("cadir:unread"),
            marker: None,
            geometry: None,
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        };
        assert_eq!(ir.design.features, [kept, lost]);
    }
}

#[test]
fn a_stub_link_to_a_dropped_record_leaves_the_stub() {
    let mut ir = crate::examples::unit_cube().unwrap();
    let point = ir.geometry.points[0].id.clone();
    let vertex = ir.geometry.vertices[0].id.clone();
    let kept = ir.geometry.vertices[1].id.clone();
    let stub = NativeUnknownRecord {
        links: vec![
            Identity::new(vertex.as_str()).unwrap(),
            Identity::new(kept.as_str()).unwrap(),
        ],
        ..NativeUnknownRecord::new(crate::ids::UnknownId::mint("test:source:part#earlier").unwrap())
    };
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).expect("root");
    ir.set_native_unknowns(&ctx, CODEC, std::slice::from_ref(&stub))
        .unwrap();
    let (outcome, _) = run(&mut ir, seed("geometry", "points", point.as_str()));
    assert!(outcome.dropped.contains(vertex.as_str()));
    let earlier = ir
        .native_unknowns(CODEC)
        .unwrap()
        .into_iter()
        .find(|record| record.id == stub.id)
        .expect("the earlier stub stays");
    assert_eq!(earlier.links, [Identity::new(kept.as_str()).unwrap()]);
}

#[test]
fn an_id_another_arena_holds_keeps_the_records_that_name_it() {
    let mut ir = crate::examples::unit_cube().unwrap();
    let point = ir.geometry.points[0].id.clone();
    let record = crate::NativeRecord::new(
        Identity::new(point.as_str()).unwrap(),
        serde_json::Map::new(),
    )
    .unwrap();
    ir.native
        .namespace_any_mut(crate::design::names::CodecId::new("other").unwrap())
        .set_arena_records("restated", vec![record])
        .unwrap();
    let vertices = ir.geometry.vertices.clone();
    let (outcome, _) = run(&mut ir, seed("geometry", "points", point.as_str()));
    assert!(outcome.dropped.is_empty());
    assert!(outcome.marked.is_empty());
    assert_eq!(ir.geometry.vertices, vertices);
}

#[test]
fn the_schema_states_each_definition_a_partial_form_keys_on() {
    use super::restate::{
        family, EXPRESSION, NAME_ENTRY, NAME_TABLE, ORDERED_MEMBERS, PICKED, PROCEDURAL_CURVE,
        PROCEDURAL_SURFACE, UNORDERED_MEMBERS, UNORDERED_PICKS,
    };
    let schema: serde_json::Value = serde_json::from_str(crate::CADIR_JSON_SCHEMA).unwrap();
    let definitions = schema["$defs"]
        .as_object()
        .expect("the schema's definitions");
    for keyed in [
        PICKED,
        EXPRESSION,
        PROCEDURAL_CURVE,
        PROCEDURAL_SURFACE,
        NAME_ENTRY,
        UNORDERED_MEMBERS,
        ORDERED_MEMBERS,
        NAME_TABLE,
    ] {
        assert!(
            definitions.keys().any(|name| family(name) == keyed),
            "the CADIR schema has no definition of the family {keyed}"
        );
    }
    assert!(
        definitions.contains_key(UNORDERED_PICKS),
        "the CADIR schema has no definition {UNORDERED_PICKS}"
    );
}

#[test]
fn a_construction_goes_with_the_carrier_that_owns_it() {
    let mut ir = crate::examples::unit_cube().unwrap();
    let spine: crate::geometry::ProceduralCurve = json::from_value(json!({
        "id": "test:geometry:procedural-curve#spine",
        "definition": {"kind": "unknown"}
    }))
    .unwrap();
    let owner = ir.geometry.curves.last_mut().unwrap();
    let crate::geometry::CurveGeometry::Solved(solved) = owner.geometry.clone() else {
        panic!("the unit cube's curves are solved");
    };
    owner.geometry = crate::geometry::CurveGeometry::Procedural {
        construction: spine.id.clone(),
        cache: Some(solved),
    };
    let owner = owner.id.as_str().to_owned();
    ir.geometry.procedural_curves.push(spine.clone());
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).expect("root");
    let seeds = vec![seed("geometry", "curves", &owner)];
    let released =
        crate::give_up::drop_records_needing(&ctx, &mut ir, BTreeSet::new(), seeds, Vec::new())
            .unwrap();
    assert!(released.dropped.contains(spine.id.as_str()));
    assert!(ir.geometry.procedural_curves.is_empty());
    assert!(!json::to_value(&ir).unwrap().to_string().contains(&owner));
}

/// A carrier given up keeps its construction. It states no cache, and an
/// `Unknown` one where the construction states the fit of a cache (§3.3).
#[test]
fn a_given_up_carrier_keeps_its_construction_and_the_place_of_a_fitted_cache() {
    use crate::geometry::{CurveGeometry, SolvedCurveGeometry};

    for fit in [None, Some(0.5)] {
        let mut ir = crate::examples::unit_cube().unwrap();
        let mut spine: crate::geometry::ProceduralCurve = json::from_value(json!({
            "id": "test:geometry:procedural-curve#spine",
            "definition": {"kind": "unknown"}
        }))
        .unwrap();
        spine.set_cache_fit_tolerance(fit).unwrap();
        let owner = ir.geometry.curves.last_mut().unwrap();
        owner.attach(&spine).unwrap();
        assert!(owner.geometry.solved_cache().is_some());
        let owner = owner.id.clone();
        ir.geometry.procedural_curves.push(spine.clone());
        let (outcome, _) = run(&mut ir, seed("geometry", "curves", owner.as_str()));
        assert_eq!(outcome.marked, BTreeSet::from([owner.to_string()]));
        assert!(outcome.dropped.is_empty(), "{outcome:?}");
        assert_eq!(
            crate::arenas::records(&ir.geometry.curves, owner.as_str())[0].geometry,
            CurveGeometry::Procedural {
                construction: spine.id.clone(),
                cache: fit.map(|_| SolvedCurveGeometry::Unknown { record: None }),
            }
        );
        assert_eq!(ir.geometry.procedural_curves, [spine]);
    }
}

/// A give-up removes the annotations of each record it removes: a
/// top-level record, and a record of a delta under its qualified key. The
/// annotations of a record it keeps, and a key that named no record before
/// it, stay (§3.2, §3.3).
#[test]
fn a_given_up_record_and_its_delta_records_take_their_annotations() {
    use crate::annotations::{AnnotationKey, StreamHandle};
    let (mut ir, shell, face, own) = stored_state();
    let evaluation = after_extrude(&ir).id.clone();
    let dangling = "test:design:face#missing";
    let qualified = [
        AnnotationKey::in_delta(&evaluation, &FaceId::mint(face.as_str()).unwrap()),
        AnnotationKey::in_delta(&evaluation, &FaceId::mint(own.as_str()).unwrap()),
    ];
    let stream = StreamHandle::new(crate::stream_name!("test:source"));
    let mut builder = crate::AnnotationBuilder::new();
    for key in [shell.as_str(), face.as_str(), evaluation.as_str(), dangling]
        .map(str::to_owned)
        .into_iter()
        .chain(qualified.iter().map(AnnotationKey::to_string))
    {
        builder.note(&key, &stream, 0, None);
        builder.exactness(&key, crate::provenance::Exactness::Inferred);
    }
    let (_, fidelity) = run_annotated(&mut ir, seed("geometry", "shells", &shell), builder.build());
    let annotations = &fidelity.annotations;
    assert!(!holds(&ir, &face) && !holds(&ir, &shell));
    assert!(delta(&ir).records.faces.is_empty());
    for gone in [&face, &shell]
        .map(String::as_str)
        .into_iter()
        .chain(qualified.iter().map(AnnotationKey::as_str))
    {
        assert!(!annotations.provenance.contains_key(gone), "{gone}");
        assert!(!annotations.exactness().contains_key(gone), "{gone}");
    }
    for kept in [evaluation.as_str(), dangling] {
        assert!(annotations.provenance.contains_key(kept), "{kept}");
        assert!(annotations.exactness().contains_key(kept), "{kept}");
    }
}

fn names_by_holder(
    ir: &CadIr,
    references: super::References,
) -> BTreeMap<(Arena, String), BTreeSet<String>> {
    let references = ir.references_from(references);
    let mut names: BTreeMap<(Arena, String), BTreeSet<String>> = BTreeMap::new();
    for (target, &index) in &references.ids {
        for slot in &references.named_by[index] {
            let holder = &references.holders[*slot];
            if holder.1 != *target {
                names
                    .entry(holder.clone())
                    .or_default()
                    .insert(target.clone());
            }
        }
    }
    names
}

fn projected_cube() -> CadIr {
    let mut ir = crate::examples::unit_cube().unwrap();
    let records = ["face", "edge", "point", "body"]
        .map(|kind| {
            crate::NativeRecord::new(
                Identity::new(format!("test:native:{kind}#1")).unwrap(),
                serde_json::Map::new(),
            )
            .unwrap()
        })
        .to_vec();
    ir.native
        .namespace_any_mut(crate::design::names::CodecId::new("test").unwrap())
        .set_arena_records("records", records)
        .unwrap();
    let face = projecting(&ir, "face", Some("test:native:face#1"));
    let named = projecting(&ir, "named", None);
    let cross = projecting(&ir, "cross", Some(named.id.as_str()));
    let point = projecting(&ir, "point", Some("test:native:point#1"));
    let edge = projecting(&ir, "edge", Some("test:native:edge#1"));
    let own = projecting(&ir, "own", Some("test:model:layer#own"));
    ir.model
        .presentation_layers
        .extend([face, named, cross, point, edge, own]);
    ir
}

fn cube_with_model_records() -> CadIr {
    use crate::attributes::{AttributeTarget, SourceAttribute};

    let mut ir = projected_cube();
    let layer = projecting(&ir, "0", Some("test:native:body#1"));
    ir.model.presentation_layers.push(layer);
    ir.model.attributes.push(SourceAttribute::new(
        crate::ids::AttributeId::mint("test:model:attribute#1").unwrap(),
        AttributeTarget::Face(ir.geometry.faces[0].id.clone()).into(),
        "Property".into(),
    ));
    let face = ir.geometry.faces[0].id.as_str().to_owned();
    ir.model.presentation_layers.push(
        cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
            "id": "test:model:layer#1",
            "name": "Layer",
            "items": [{"entity": {"kind": "face", "face": face}}],
            "native_ref": "test:native:face#1",
        }))
        .unwrap(),
    );
    if ir.model.product_definitions.is_empty() {
        crate::examples::add_document_root(&mut ir);
    }
    let definition = ir.model.product_definitions[0].id.as_str().to_owned();
    ir.model.point_clouds.push(
        cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
            "id": "test:model:point-cloud#1",
            "definition": definition,
            "positions": [[0.0, 0.0, 0.0]],
            "normals": [],
            "colors": [],
            "channels": [],
        }))
        .unwrap(),
    );
    let drawing = |id: &str, definition| {
        cadmpeg_core::serde_erase::json::from_value::<crate::drawings::Drawing>(
            cadmpeg_core::json!({
                "id": id,
                "definition": definition,
                "assets": [],
                "native_options": {},
                "source_settings": {},
                "native_ref": "test:native:body#1",
            }),
        )
        .unwrap()
    };
    ir.model.drawings.extend([
        drawing(
            "test:model:drawing#page",
            cadmpeg_core::json!({
                "kind": "sheet",
                "items": [{"drawing": "test:model:drawing#view"}]
            }),
        ),
        drawing(
            "test:model:drawing#parent",
            cadmpeg_core::json!({"kind": "view", "shows": [], "edge_classes": {}, "curves": []}),
        ),
        drawing(
            "test:model:drawing#view",
            cadmpeg_core::json!({
                "kind": "view",
                "shows": [],
                "edge_classes": {},
                "curves": [],
                "derivation": {"kind": "projected", "of": "test:model:drawing#parent"}
            }),
        ),
    ]);
    ir
}

/// The typed walk of a record names each id that the walk of its JSON,
/// typed by the CADIR schema, names, other than the record's own, and no
/// other (§3.3).
#[test]
fn the_typed_walk_names_what_the_schema_walk_names() {
    use super::{NativeLinks, References, Walk};

    assert_eq!(Walk::of("geometry", "faces"), Walk::Typed);
    assert_eq!(Walk::of("model", "product_definitions"), Walk::Typed);
    assert_eq!(Walk::of("model", "colliders"), Walk::Typed);
    assert_eq!(Walk::of("model", "pmi"), Walk::Json);

    let mut pointless = crate::examples::unit_cube().unwrap();
    let point = pointless.geometry.points.remove(0).id;
    let (stored, _, _, _) = stored_state();
    let documents = vec![
        ("projected cube", projected_cube(), None),
        ("cube with model records", cube_with_model_records(), None),
        (
            "cube without a point",
            pointless,
            Some(point.as_str().to_owned()),
        ),
        (
            "directed subd sum",
            crate::examples::directed_subd_sum().unwrap(),
            None,
        ),
        ("design", crate::test_support::design::document(), None),
        ("stored state", stored, None),
        (
            "cyclic model",
            crate::test_support::evaluation_cycles::cyclic_model().0,
            None,
        ),
        (
            "doubling model",
            crate::test_support::evaluation_work::doubling_model(3).0,
            None,
        ),
    ];
    for (label, mut ir, lost) in documents {
        ir.finalize();
        let walk = |mut references: References| {
            if let Some(lost) = &lost {
                references.name(lost);
            }
            names_by_holder(&ir, references)
        };
        let typed = walk(References::new(NativeLinks::Unread));
        let schema = walk(References::json_walk(NativeLinks::Unread));
        assert!(!typed.is_empty(), "{label}");
        assert_eq!(typed, schema, "{label}");
    }

    let model = names_by_holder(
        &cube_with_model_records(),
        References::new(NativeLinks::Unread),
    );
    let holder = |field: &'static str, id: &str| {
        model[&(Arena::home("model", field).unwrap(), id.to_owned())].clone()
    };
    let cube = projected_cube();
    assert_eq!(
        holder("presentation_layers", "test:model:layer#0"),
        BTreeSet::from([
            cube.geometry.bodies[0].id.as_str().to_owned(),
            "test:native:body#1".to_owned()
        ])
    );
    assert_eq!(
        holder("attributes", "test:model:attribute#1"),
        BTreeSet::from([cube.geometry.faces[0].id.as_str().to_owned()])
    );
    let records = cube_with_model_records();
    let names = |field: &'static str, id: &str| {
        model
            .get(&(Arena::home("model", field).unwrap(), id.to_owned()))
            .cloned()
            .unwrap_or_default()
    };
    assert!(
        names("presentation_layers", "test:model:layer#1")
            .contains(cube.geometry.faces[0].id.as_str()),
        "{model:?}"
    );
    assert!(
        names("point_clouds", "test:model:point-cloud#1")
            .contains(records.model.product_definitions[0].id.as_str()),
        "{model:?}"
    );
    assert!(
        names("drawings", "test:model:drawing#view").contains("test:model:drawing#parent"),
        "{model:?}"
    );
    assert!(
        names("drawings", "test:model:drawing#page").contains("test:model:drawing#view"),
        "{model:?}"
    );

    let body = cube.geometry.bodies[0].id.as_str();
    for (name, target) in [
        ("face", "test:native:face#1"),
        ("cross", "test:model:layer#named"),
        ("point", "test:native:point#1"),
    ] {
        assert_eq!(
            holder("presentation_layers", &format!("test:model:layer#{name}")),
            BTreeSet::from([body.to_owned(), target.to_owned()])
        );
    }
}

type Releases = Vec<(String, BTreeSet<String>, BTreeSet<String>, Vec<String>)>;

fn release_shell(references: super::References) -> (serde_json::Value, Releases) {
    let (mut ir, shell, _, _) = stored_state();
    let native = "test:native:body#lost".to_owned();
    ir.geometry.shells.retain(|kept| kept.id.as_str() != shell);
    let layer = projecting(&ir, "lost", Some(&native));
    ir.model.presentation_layers.push(layer);
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).expect("root");
    let mut released = Vec::new();
    super::release_lost(
        &ctx,
        &mut ir,
        &[shell, native].map(super::GivenUp::unnamed),
        references,
        &mut released,
    )
    .expect("the release runs");
    let releases = released
        .into_iter()
        .map(|(id, release)| {
            let stated = release.stated();
            (id, release.dropped, release.marked, stated)
        })
        .collect();
    (json::to_value(&ir).unwrap(), releases)
}

/// The release of lost ids by the typed walk drops, marks, and restates
/// the records that the release by the schema walk does, transitively and
/// in the delta of a stored state (§3.3).
#[test]
fn a_release_by_the_typed_walk_drops_and_marks_what_the_schema_walk_does() {
    use super::{NativeLinks, References};

    let (typed_ir, typed) = release_shell(References::new(NativeLinks::Unread));
    let (schema_ir, schema) = release_shell(References::json_walk(NativeLinks::Unread));

    let (cube, shell, _, _) = stored_state();
    let faces: BTreeSet<String> = cube
        .geometry
        .faces
        .iter()
        .filter(|face| face.shell.as_str() == shell)
        .map(|face| face.id.as_str().to_owned())
        .collect();
    let loops: BTreeSet<String> = cube
        .geometry
        .loops
        .iter()
        .filter(|kept| faces.contains(kept.face.as_str()))
        .map(|kept| kept.id.as_str().to_owned())
        .collect();
    let [(_, dropped, _, stated), (_, _, marked, _)] = typed.as_slice() else {
        panic!("one release of each lost id: {typed:?}");
    };
    assert!(
        !faces.is_empty() && dropped.is_superset(&faces),
        "{typed:?}"
    );
    assert!(
        !loops.is_empty() && dropped.is_superset(&loops),
        "{typed:?}"
    );
    assert!(!stated.is_empty(), "{typed:?}");
    assert!(marked.contains("test:model:layer#lost"), "{typed:?}");

    assert_eq!(typed, schema);
    assert_eq!(typed_ir, schema_ir);
}
