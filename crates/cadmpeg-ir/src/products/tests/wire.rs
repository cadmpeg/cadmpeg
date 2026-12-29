// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;

use crate::design::feature::{Driver, Feature};
use crate::products::{ProductDefinition, ProductDefinitionKind};
use crate::provenance::ExternalDocument;

fn reads_back<T: DeserializeOwned + Serialize>(wire: &Value) -> T {
    let value: T = json::from_value(wire.clone()).unwrap();
    assert_eq!(&json::to_value(&value).unwrap(), wire);
    value
}

fn refused<T: DeserializeOwned + std::fmt::Debug>(wire: Value, named: &str) {
    let text = wire.to_string();
    let error = json::from_value::<T>(wire).unwrap_err();
    assert!(error.to_string().contains(named), "{text}: {error}");
}

fn path(occurrence: &str) -> Value {
    json!([{"occurrence": {"kind": "occurrence", "value": occurrence}}])
}

fn definition() -> Value {
    json!({
        "id": "test:model:product#root",
        "kind": "assembly",
        "source_name": "root",
        "title": "Root",
        "bom_properties": {},
        "generated_from": {
            "definition": "test:model:product#factory",
            "configuration": {"kind": "named", "value": "Default"}
        },
        "storage": {"kind": "file", "document": {"document_id": "uid-1"}},
        "bodies": ["test:model:body#0"],
        "occurrences": ["test:model:occurrence#0"],
        "instance_bodies": [{
            "occurrence": path("test:model:occurrence#0"),
            "bodies": ["test:model:body#1"]
        }],
        "representations": [{
            "name": "Simplified",
            "content": {
                "kind": "members",
                "unlisted": {"kind": "exclude"},
                "members": [
                    {"path": path("test:model:occurrence#0"), "action": {"kind": "include"}},
                    {"path": path("test:model:occurrence#0"), "action": {"kind": "detail", "value": "bounding_box"}}
                ]
            }
        }],
        "default_representation": {"kind": "named", "value": "Simplified"},
        "units": {"length": "mm", "angle": "deg"},
        "active": false
    })
}

#[test]
fn a_definition_reads_back_with_every_field_stated() {
    let read: ProductDefinition = reads_back(&definition());
    assert_eq!(read.kind, Some(ProductDefinitionKind::Assembly));
    assert!(read.is_root());
    let minimal = json!({
        "id": "test:model:product#part",
        "bom_properties": {},
        "storage": {"kind": "embedded"},
        "bodies": [],
        "occurrences": [],
        "instance_bodies": []
    });
    let read: ProductDefinition = reads_back(&minimal);
    assert_eq!(read.kind, None);
    assert!(!read.is_root());
}

#[test]
fn an_external_document_keeps_every_identity_and_no_blank_one() {
    assert_eq!(ExternalDocument::path("  "), ExternalDocument::default());
    assert_eq!(
        ExternalDocument::document_id(""),
        ExternalDocument::default()
    );
    assert_eq!(
        ExternalDocument::document_id("x").with_object(""),
        ExternalDocument::document_id("x")
    );
    let full = json!({
        "path": "a.prt", "document_id": "id", "version": "v2", "stamp": "s", "object": "o"
    });
    reads_back::<ExternalDocument>(&full);
    for key in ["path", "document_id", "version", "stamp", "object"] {
        let mut wire = full.clone();
        wire[key] = Value::Null;
        refused::<ExternalDocument>(wire.clone(), key);
        wire[key] = json!(" ");
        refused::<ExternalDocument>(wire, "blank");
    }
}

#[test]
fn a_generated_member_reads_back_without_its_factory_or_its_row() {
    let mut wire = definition();
    for key in ["definition", "configuration"] {
        let mut one = wire.clone();
        one["generated_from"].as_object_mut().unwrap().remove(key);
        reads_back::<ProductDefinition>(&one);
        one["generated_from"][key] = Value::Null;
        refused::<ProductDefinition>(one, key);
    }
    wire["generated_from"] = json!({});
    reads_back::<ProductDefinition>(&wire);
}

#[test]
fn a_feature_reads_back_driven_by() {
    let wire = json!({
        "id": "test:design:feature#cut",
        "definition": {
            "operation": {
                "kind": "unresolved",
                "value": {"family": "extrude", "native_options": {}, "source_settings": {}}
            }
        },
        "driven_by": {"kind": "feature", "value": "test:design:feature#hole"}
    });
    let read: Feature = reads_back(&wire);
    assert_eq!(
        read.driven_by,
        Some(Driver::Feature(
            "test:design:feature#hole".to_owned().try_into().unwrap()
        ))
    );
    let mut omitted = wire.clone();
    omitted.as_object_mut().unwrap().remove("driven_by");
    assert_eq!(reads_back::<Feature>(&omitted).driven_by, None);
    let mut null = wire;
    null["driven_by"] = Value::Null;
    refused::<Feature>(null, "driven_by");
}
