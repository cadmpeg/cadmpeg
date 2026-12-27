// SPDX-License-Identifier: Apache-2.0
//! The release of ids a decode or a read gave up before they reached the
//! document (§3.3).

use std::collections::BTreeSet;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;

use super::{native_name, release_lost, References, CODEC};
use crate::ids::Identity;
use crate::NativeUnknownRecord;

#[test]
fn a_given_up_id_the_document_holds_releases_nothing() {
    let mut ir = crate::examples::unit_cube().unwrap();
    ir.finalize();
    let before = json::to_value(&ir).unwrap();
    let vertex = ir.geometry.vertices[0].id.as_str().to_owned();
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).expect("root");
    let mut released = Vec::new();
    release_lost(
        &ctx,
        &mut ir,
        &[crate::give_up::GivenUp::unnamed(vertex.clone())],
        References::default(),
        &mut released,
    )
    .expect("the release runs");
    assert_eq!(released.len(), 1);
    let (id, release) = &released[0];
    assert_eq!(id, &vertex);
    assert!(release.dropped.is_empty());
    assert!(release.marked.is_empty());
    assert!(release.states.is_empty());
    assert_eq!(json::to_value(&ir).unwrap(), before);
}

#[test]
fn a_given_up_id_no_record_names_releases_its_name_and_its_links() {
    let mut ir = crate::examples::unit_cube().unwrap();
    let lost = "test:geometry:face#lost";
    let kept = ir.geometry.vertices[0].id.clone();
    ir.design.names = json::from_value(json!([
        [{"kind": "face", "value": lost}, {"native": native_name("Lost")}]
    ]))
    .unwrap();
    let stub = NativeUnknownRecord {
        links: vec![
            Identity::new(lost).unwrap(),
            Identity::new(kept.as_str()).unwrap(),
        ],
        ..NativeUnknownRecord::new(crate::ids::UnknownId::mint("test:source:part#earlier").unwrap())
    };
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).expect("root");
    ir.set_native_unknowns(&ctx, CODEC, std::slice::from_ref(&stub))
        .unwrap();
    ir.finalize();
    let geometry = json::to_value(&ir.geometry).unwrap();
    let mut released = Vec::new();
    release_lost(
        &ctx,
        &mut ir,
        &[crate::give_up::GivenUp::unnamed(lost.to_owned())],
        References::default(),
        &mut released,
    )
    .expect("the release runs");
    let (id, release) = &released[0];
    assert_eq!(id, lost);
    assert_eq!(release.dropped, BTreeSet::from([lost.to_owned()]));
    assert!(release.marked.is_empty());
    assert!(release.states.is_empty());
    assert_eq!(json::to_value(&ir.geometry).unwrap(), geometry);
    assert!(ir.design.names.entries().is_empty());
    let stubs = ir.native_unknowns(CODEC).unwrap();
    assert_eq!(stubs[0].links, [Identity::new(kept.as_str()).unwrap()]);
}

#[test]
fn the_document_counts_the_copies_of_each_id_as_its_references_do() {
    let mut ir = crate::examples::unit_cube().unwrap();
    let native = "test:native:held#1";
    let record =
        crate::NativeRecord::new(Identity::new(native).unwrap(), serde_json::Map::new()).unwrap();
    ir.native
        .namespace_any_mut(crate::design::names::CodecId::new("test").unwrap())
        .set_arena_records("restated", vec![record])
        .unwrap();
    ir.finalize();
    let references = ir.references_from(References::default());
    assert!(!references.ids.is_empty());
    for (id, &index) in &references.ids {
        assert_eq!(ir.copies_of(id), references.held[index], "{id}");
    }
    assert_eq!(ir.copies_of(native), 1);
    assert_eq!(ir.copies_of("test:native:absent#1"), 0);
}
