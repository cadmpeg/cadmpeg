// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;
use std::collections::BTreeSet;

use cadmpeg_core::json;

use super::DesignScope;
use crate::design::read;
use crate::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use crate::products::{ExternalDocument, Occurrence, ProductDefinition, Storage};
use cadmpeg_core::decode::ResourceLimits;

fn scope() -> DesignScope {
    json::from_value(json!({
        "definition": "test:design:definition#part",
        "roots": [], "active_arrangements": [], "occurrences": {}, "current": [],
        "unproduced": []
    }))
    .unwrap()
}

#[test]
fn unproduced_writes_the_empty_array_and_requires_the_key() {
    let scope = scope();
    assert!(scope.unproduced.is_empty());
    let mut json = json::to_value(&scope).unwrap();
    assert_eq!(json["unproduced"], json!([]));
    let back: DesignScope = read::from_str(&json.to_string(), &ResourceLimits::desktop()).unwrap();
    assert_eq!(back, scope);
    json.as_object_mut().unwrap().remove("unproduced");
    assert!(read::from_str::<DesignScope>(&json.to_string(), &ResourceLimits::desktop()).is_err());
}

#[test]
fn unproduced_round_trips_as_a_sorted_distinct_set() {
    let mut scope = scope();
    scope.unproduced = BTreeSet::from([
        BodyId::mint("test:design:body#b").unwrap(),
        BodyId::mint("test:design:body#a").unwrap(),
    ]);
    let json = json::to_value(&scope).unwrap();
    assert_eq!(
        json["unproduced"],
        json!(["test:design:body#a", "test:design:body#b"])
    );
    let back: DesignScope = read::from_str(&json.to_string(), &ResourceLimits::desktop()).unwrap();
    assert_eq!(back, scope);
    assert_eq!(json::to_value(back).unwrap(), json);
}

#[test]
fn unproduced_refuses_null_duplicates_invalid_ids_and_unknown_fields() {
    for value in [
        json!(null),
        json!(["test:design:body#a", "test:design:body#a"]),
        json!(["invalid"]),
    ] {
        let mut json = json::to_value(scope()).unwrap();
        json["unproduced"] = value;
        assert!(
            read::from_str::<DesignScope>(&json.to_string(), &ResourceLimits::desktop()).is_err()
        );
    }
    let mut json = json::to_value(scope()).unwrap();
    json["extra"] = json!([]);
    assert!(read::from_str::<DesignScope>(&json.to_string(), &ResourceLimits::desktop()).is_err());
}

#[test]
fn unproduced_participates_in_the_document_content_digest_and_census() {
    let mut document = crate::CadIr::empty();
    document.design.scopes.push(scope());
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let empty = crate::hash::canonical_json_sha256(&ctx, &document).unwrap();
    document.design.scopes[0]
        .unproduced
        .insert(BodyId::mint("test:design:body#a").unwrap());
    assert_ne!(
        crate::hash::canonical_json_sha256(&ctx, &document).unwrap(),
        empty
    );
    let back = crate::CadIr::from_json(&document.to_canonical_json().unwrap()).unwrap();
    assert_eq!(back.design.scopes, document.design.scopes);
    assert_eq!(back.census()["design.scopes"], 1);
    assert_eq!(
        crate::hash::canonical_json_sha256(&ctx, &back).unwrap(),
        crate::hash::canonical_json_sha256(&ctx, &document).unwrap()
    );
}

/// A document with one scope for each of `definitions`, in that order, of
/// which the first field tells whether the definition is a root definition
/// and the second whether an occurrence places it.
fn document(definitions: &[(bool, bool)]) -> crate::CadIr {
    let mut document = crate::CadIr::empty();
    for (at, (root, placed)) in definitions.iter().enumerate() {
        let id = ProductDefinitionId::mint(format!("test:design:definition#{at}")).unwrap();
        let storage = if *root {
            Storage::File {
                document: ExternalDocument::default(),
                source: None,
            }
        } else {
            Storage::Embedded
        };
        document
            .model
            .product_definitions
            .push(ProductDefinition::new(id.clone(), storage));
        if *placed {
            document.model.occurrences.push(Occurrence::new(
                OccurrenceId::mint(format!("test:design:occurrence#{at}")).unwrap(),
                id.clone(),
                None,
            ));
        }
        document.design.scopes.push(DesignScope {
            definition: id,
            ..scope()
        });
    }
    document
}

fn root_scope(definitions: &[(bool, bool)]) -> Option<usize> {
    let document = document(definitions);
    let root = document.root_scope()?;
    document
        .design
        .scopes
        .iter()
        .position(|scope| scope.definition == root.definition)
}

#[test]
fn the_root_scope_is_the_one_scope_or_that_of_the_root_definition() {
    assert_eq!(root_scope(&[]), None);
    assert_eq!(root_scope(&[(false, true)]), Some(0));
    assert_eq!(root_scope(&[(false, true), (true, false)]), Some(1));
    assert_eq!(root_scope(&[(false, false), (true, false)]), Some(1));
    assert_eq!(root_scope(&[(false, true), (false, false)]), Some(1));
    assert_eq!(root_scope(&[(true, true), (false, false)]), Some(1));
    assert_eq!(root_scope(&[(false, true), (true, true)]), Some(1));
    assert_eq!(root_scope(&[(false, true), (false, true)]), None);
}
