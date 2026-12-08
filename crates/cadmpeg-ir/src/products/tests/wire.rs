// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;

use std::collections::BTreeMap;

use crate::design::feature::{Driver, Feature};
use crate::design::parameter::Deviations;
use crate::products::general_tolerance::{AngularGeneral, GeneralTolerance, LinearGeneral};
use crate::products::{
    ExternalDocument, MemberAction, Occurrence, ProductDefinition, ProductDefinitionKind,
    Representation, RepresentationContent, RepresentationRef, Storage,
};
use crate::scalar::FiniteReal;

/// The value reads, and writes back as the same JSON.
fn reads_back<T: DeserializeOwned + Serialize>(wire: &Value) -> T {
    let value: T = json::from_value(wire.clone()).unwrap();
    assert_eq!(&json::to_value(&value).unwrap(), wire);
    value
}

/// The value is refused, and the refusal names `named`.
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
fn an_unstated_definition_field_has_one_spelling() {
    for key in [
        "kind",
        "source_name",
        "title",
        "generated_from",
        "representations",
        "default_representation",
        "units",
        "active",
        "general_tolerance",
    ] {
        let mut wire = definition();
        wire[key] = Value::Null;
        refused::<ProductDefinition>(wire, key);
    }
    for key in [
        "storage",
        "bodies",
        "occurrences",
        "instance_bodies",
        "bom_properties",
    ] {
        let mut wire = definition();
        wire.as_object_mut().unwrap().remove(key);
        refused::<ProductDefinition>(wire, key);
    }
    let mut wire = definition();
    wire["zz_bogus"] = json!(1);
    refused::<ProductDefinition>(wire, "zz_bogus");
}

#[test]
fn a_general_tolerance_reads_back_as_sorted_pairs() {
    let wire = json!({
        "linear": {
            "kind": "by_decimals",
            "value": [
                [0, {"lower": -0.2, "upper": 0.05}],
                [2, {"lower": -0.1, "upper": 0.1}]
            ]
        },
        "angular": {"kind": "uniform", "value": {"lower": -0.01, "upper": 0.01}}
    });
    let read: GeneralTolerance = reads_back(&wire);
    let LinearGeneral::ByDecimals(entries) = read.linear.expect("linear") else {
        panic!("by decimals");
    };
    assert_eq!(entries.keys().copied().collect::<Vec<_>>(), vec![0, 2]);
    assert!(matches!(read.angular, Some(AngularGeneral::Uniform(_))));

    let mut definition = ProductDefinition::new(
        "test:model:product#part".try_into().expect("identity"),
        Storage::Embedded,
    );
    definition.general_tolerance = Some(GeneralTolerance {
        linear: Some(LinearGeneral::ByDecimals(BTreeMap::from([
            (
                2,
                Deviations {
                    lower: FiniteReal::new(-0.1).unwrap(),
                    upper: FiniteReal::new(0.1).unwrap(),
                },
            ),
            (
                0,
                Deviations {
                    lower: FiniteReal::new(-0.2).unwrap(),
                    upper: FiniteReal::new(0.05).unwrap(),
                },
            ),
        ]))),
        angular: Some(AngularGeneral::Uniform(Deviations {
            lower: FiniteReal::new(-0.01).unwrap(),
            upper: FiniteReal::new(0.01).unwrap(),
        })),
    });
    let written = json::to_value(&definition).unwrap();
    assert_eq!(written["general_tolerance"]["linear"]["value"][0][0], 0);
    assert_eq!(
        json::from_value::<ProductDefinition>(written.clone()).unwrap(),
        definition
    );
}

#[test]
fn storage_states_its_kind_and_the_root_has_no_source() {
    let embedded: Storage = reads_back(&json!({"kind": "embedded"}));
    assert_eq!(embedded, Storage::Embedded);
    let external: Storage = reads_back(&json!({
        "kind": "external", "path": "parts/widget.FCStd", "stamp": "2026", "object": "Body"
    }));
    assert_eq!(
        external,
        Storage::External(ExternalDocument {
            stamp: cadmpeg_core::text::NonBlankString::new("2026"),
            ..ExternalDocument::path("parts/widget.FCStd").with_object("Body")
        })
    );
    let empty: Storage = reads_back(&json!({"kind": "external"}));
    assert_eq!(empty, Storage::External(ExternalDocument::default()));
    let root: Storage = reads_back(&json!({"kind": "file", "document": {}}));
    assert!(matches!(root, Storage::File { source: None, .. }));

    refused::<Storage>(json!({"kind": "embedded", "value": null}), "value");
    refused::<Storage>(json!({"kind": "embedded", "document": {}}), "document");
    refused::<Storage>(json!({"kind": "file"}), "document");
    refused::<Storage>(
        json!({"kind": "file", "document": {}, "source": null}),
        "source",
    );
    refused::<Storage>(json!({"kind": "external", "path": ""}), "blank");
    refused::<Storage>(json!({"kind": "external", "path": null}), "path");
    refused::<Storage>(json!({"kind": "external", "zz_bogus": 1}), "zz_bogus");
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
fn an_occurrence_names_its_prototype_and_states_only_what_the_source_does() {
    let full = json!({
        "id": "test:model:occurrence#0",
        "prototype": "test:model:product#part",
        "transform": [[1.0, 0.0, 0.0, 5.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]],
        "suppressed": false,
        "visible": true,
        "representation": {"kind": "named", "value": "Simplified"},
        "overrides": [{
            "path": path("test:model:occurrence#1"),
            "visible": false,
            "representation": {"kind": "full"}
        }],
        "name": "Part<1>",
        "native_ref": "test:native:occurrence#0"
    });
    reads_back::<Occurrence>(&full);
    let mut keyed = full.clone();
    keyed["native_ref"] = "Part<1>".into();
    refused::<Occurrence>(keyed, "identity");
    let minimal = json!({
        "id": "test:model:occurrence#0",
        "prototype": "test:model:product#part",
        "overrides": []
    });
    let read: Occurrence = reads_back(&minimal);
    assert_eq!(read.transform, None);
    assert_eq!(read.representation, None);
    for key in [
        "transform",
        "suppressed",
        "visible",
        "representation",
        "name",
        "native_ref",
    ] {
        let mut wire = full.clone();
        wire[key] = Value::Null;
        refused::<Occurrence>(wire, key);
    }
    for key in ["parent", "ordinal", "linked_prototype", "scale", "link"] {
        let mut wire = full.clone();
        wire[key] = json!(0);
        refused::<Occurrence>(wire, key);
    }
    let mut wire = full;
    wire["prototype"] = json!({"kind": "local", "definition": "test:model:product#part"});
    refused::<Occurrence>(wire, "invalid type");
}

#[test]
fn a_tag_only_arm_refuses_a_value() {
    reads_back::<RepresentationRef>(&json!({"kind": "full"}));
    refused::<RepresentationRef>(json!({"kind": "full", "value": null}), "value");
    for kind in ["include", "exclude"] {
        reads_back::<MemberAction>(&json!({"kind": kind}));
        refused::<MemberAction>(json!({"kind": kind, "value": null}), "value");
    }
    reads_back::<MemberAction>(&json!({"kind": "substitute", "value": "Light"}));
    reads_back::<MemberAction>(&json!({
        "kind": "replace_by", "value": [path("test:model:occurrence#2")]
    }));
    reads_back::<MemberAction>(&json!({"kind": "native", "value": "creo:simprep_status:9"}));
    refused::<MemberAction>(json!({"kind": "substitute", "value": " "}), "blank");
    let representation = json!({
        "name": "Bodies",
        "content": {
            "kind": "listed",
            "bodies": ["test:model:body#0"],
            "features": ["test:design:feature#plane"],
            "occurrences": ["test:model:occurrence#0"]
        }
    });
    reads_back::<Representation>(&representation);
    reads_back::<RepresentationContent>(&json!({
        "kind": "document", "document_id": "uid-2"
    }));
    for key in ["content", "native_ref"] {
        let mut wire = representation.clone();
        wire[key] = Value::Null;
        refused::<Representation>(wire, key);
    }
}

#[test]
fn a_definition_without_the_optional_members_reads_back_without_them() {
    let mut wire = definition();
    for key in [
        "generated_from",
        "representations",
        "default_representation",
        "active",
    ] {
        wire.as_object_mut().unwrap().remove(key);
    }
    let read: ProductDefinition = reads_back(&wire);
    assert_eq!(read.generated_from, None);
    assert_eq!(read.representations, None);
    assert_eq!(read.default_representation, None);
    assert_eq!(read.active, None);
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
