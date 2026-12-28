// SPDX-License-Identifier: Apache-2.0
//! Builders that the tests of `give_up` in
//! cadmpeg-ir and cadmpeg-check share.

use crate::arenas::{Arena, Seed};
use crate::design::feature::Feature;
use crate::document::CadIr;
use crate::give_up::{give_up, release_lost, take, References, Released};
use crate::report::loss::LossNote;
use crate::source_fidelity::SourceFidelity;
use crate::test_support::bare_feature;
use crate::topology::FaceLoops;
use crate::unknown::part::record_unreadable_kind;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use std::collections::{BTreeMap, BTreeSet};

pub const CODEC: &str = "test";

#[derive(Debug, Default)]
pub struct Outcome {
    pub stub: String,
    pub path: String,
    pub dropped: BTreeSet<String>,
    pub marked: BTreeSet<String>,
    pub states: BTreeMap<String, (BTreeSet<String>, BTreeSet<String>)>,
    pub tail: String,
}

pub fn seed(home: &str, field: &str, id: &str) -> Seed {
    Seed {
        arena: Arena::home(home, field).expect("a registered arena"),
        id: id.to_owned(),
    }
}

pub fn run(ir: &mut CadIr, seed: Seed) -> (Outcome, SourceFidelity) {
    run_annotated(ir, seed, crate::Annotations::default())
}

pub fn run_annotated(
    ir: &mut CadIr,
    seed: Seed,
    annotations: crate::Annotations,
) -> (Outcome, SourceFidelity) {
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).expect("root");
    let mut fidelity = SourceFidelity::for_root(root);
    fidelity.annotations = annotations;
    let mut outcome = Outcome::default();
    let given_up = seed.id.clone();
    let losses = give_up(
        &ctx,
        ir,
        &mut fidelity,
        CODEC,
        vec![seed],
        |_, released, retained| {
            outcome = Outcome {
                stub: retained.stub.clone(),
                path: released.path.clone(),
                dropped: released.dropped.clone(),
                marked: released.marked.clone(),
                states: states(released),
                tail: released.tail(&given_up),
            };
            LossNote::new(record_unreadable_kind(), released.tail(&given_up))
        },
    )
    .expect("the give-up commits");
    assert_eq!(losses.len(), 1);
    (outcome, fidelity)
}

pub fn lose(ir: &mut CadIr, seed: &Seed) -> Outcome {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).expect("root");
    ir.finalize();
    let mut lost = crate::give_up::GivenUp::unnamed(seed.id.clone());
    lost.state = seed.arena.is_evaluations();
    if lost.state {
        let record =
            json::to_value(crate::give_up::records(&ir.design.evaluations, &seed.id)).unwrap();
        crate::give_up::named(&record, &mut lost.named);
    }
    assert_eq!(take(ir, &seed.arena, &seed.id), 1);
    let lost = [lost];
    let mut released = Vec::new();
    release_lost(&ctx, ir, &lost, References::default(), &mut released).expect("the release runs");
    let (_, mut released) = released.remove(0);
    let tail = released.tail(&seed.id);
    released.dropped.remove(&seed.id);
    Outcome {
        tail,
        states: states(&released),
        dropped: released.dropped,
        marked: released.marked,
        ..Outcome::default()
    }
}

pub fn states(released: &Released) -> BTreeMap<String, (BTreeSet<String>, BTreeSet<String>)> {
    released
        .states
        .values()
        .map(|state| {
            let changed = (state.dropped.clone(), state.marked.clone());
            (state.path.clone(), changed)
        })
        .collect()
}

pub fn gone(ir: &CadIr, seed: &str, outcome: &Outcome) -> BTreeSet<String> {
    outcome
        .dropped
        .iter()
        .chain([&seed.to_owned()])
        .filter(|id| !holds(ir, id))
        .cloned()
        .collect()
}

pub fn holds(ir: &CadIr, id: &str) -> bool {
    ir.references_from(References::default())
        .ids
        .contains_key(id)
}

pub fn feature(name: &str, operation: serde_json::Value) -> Feature {
    bare_feature(
        crate::design::ids::FeatureId::mint(format!("test:design:feature#{name}")).unwrap(),
        json::from_value(operation).unwrap(),
    )
}

pub fn native_name(text: &str) -> serde_json::Value {
    json!({"codec": "test", "value": {"kind": "text", "value": text}})
}

pub fn stored_state() -> (CadIr, String, String, String) {
    use crate::design::refs::RecordRef;
    let mut ir = crate::test_support::design::document();
    let face = ir.geometry.faces[0].clone();
    let shell = face.shell.clone();
    let own = crate::topology::Face {
        id: crate::ids::FaceId::mint("test:design:face#delta").unwrap(),
        loops: FaceLoops::PartialUnspecified { loops: Vec::new() },
        ..face.clone()
    };
    let delta = &mut ir.design.evaluations[0]
        .content
        .as_mut()
        .expect("the fixture stores the state")
        .delta;
    delta.records.faces = vec![face.clone(), own.clone()];
    delta.removed = vec![RecordRef::Shell(shell.clone())];
    ir.finalize();
    (
        ir,
        shell.as_str().to_owned(),
        face.id.as_str().to_owned(),
        own.id.as_str().to_owned(),
    )
}

pub fn after_extrude(ir: &CadIr) -> &crate::design::evaluation::Evaluation {
    ir.design
        .evaluations
        .iter()
        .find(|evaluation| evaluation.id.as_str() == "test:design:evaluation#after-extrude")
        .expect("the evaluation stays")
}

pub fn delta(ir: &CadIr) -> &crate::design::evaluation::StateDelta {
    &after_extrude(ir)
        .content
        .as_ref()
        .expect("the evaluation keeps its stored state")
        .delta
}

pub fn projecting(
    ir: &CadIr,
    name: &str,
    native_ref: Option<&str>,
) -> crate::presentation::PresentationLayer {
    let mut layer = cadmpeg_core::json!({
        "id": format!("test:model:layer#{name}"),
        "name": name,
        "items": [{"entity": {"kind": "body", "body": ir.geometry.bodies[0].id.as_str()}}],
    });
    if let Some(native_ref) = native_ref {
        layer["native_ref"] = native_ref.into();
    }
    cadmpeg_core::serde_erase::json::from_value(layer).unwrap()
}
