// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{ArenaClass, DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
use cadmpeg_core::{json, nonblank_literal, CodecError};
use serde_json::Value;

use super::rescoped;
use crate::annotations::{AnnotationBuilder, StreamHandle};
use crate::codec::loss::DecodeLossCode;
use crate::codec::{DecodeBody, Decoded};
use crate::design::names::{NameEntry, NativeName};
use crate::design::refs::EntityRef;
use crate::document::CadIr;
use crate::hash::digest::Sha256Digest;
use crate::ids::{BodyId, ProductDefinitionId, UnknownId};
use crate::report::decode::{DecodeTransfer, TransferOutcome};
use crate::report::loss::LossNote;
use crate::source_fidelity::{RetainedSourceRecord, SourceFidelity};
use crate::unknown::part::{Cause, DecodeParts, Part};
use crate::{SourceProvenance, StreamName};

const BODY: &str = "test:model:body#1";

fn in_part(id: &str) -> Option<String> {
    id.strip_prefix("test:")
        .map(|rest| format!("test:part@{rest}"))
}

fn with_ctx<T>(check: impl FnOnce(&DecodeContext<'_>) -> T) -> T {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    check(&ctx)
}

fn decoded(file: &[u8], name: &str) -> Decoded {
    let mut ir = CadIr::empty();
    let entry = NameEntry {
        native: Some(NativeName::text(
            crate::codec_id!("test"),
            cadmpeg_core::text::NonBlankString::new(name).unwrap(),
        )),
        ..NameEntry::new()
    };
    ir.design.names =
        BTreeMap::from([(EntityRef::Body(BodyId::mint(BODY).unwrap()), entry)]).into();
    let mut annotations = AnnotationBuilder::new();
    annotations.note(
        BODY,
        &StreamHandle::new(crate::stream_name!("model")),
        3,
        None,
    );
    let mut source_fidelity =
        SourceFidelity::with_annotations(annotations.build(), Sha256Digest::digest(file));
    source_fidelity
        .insert_retained_record(
            UnknownId::mint("test:model:record#7").unwrap(),
            RetainedSourceRecord::whole("model", vec![7]),
        )
        .unwrap();
    source_fidelity.codec_digests.insert(
        nonblank_literal!("tables"),
        Sha256Digest::digest(name.as_bytes()),
    );
    let mut body = DecodeBody::new(DecodeTransfer::at(DecodeDepth::Design, true));
    body.transfer_ledger.record(
        "7",
        TransferOutcome::Emitted {
            target: BODY.to_owned(),
        },
    );
    Decoded {
        ir,
        body,
        source_fidelity,
    }
}

#[test]
fn a_text_of_the_source_is_no_identity() {
    let record = json!({
        "name": BODY,
        "label": {"test:model:face#1": ["test:model:face#2", "plain", "test:codec-name"]},
        "body": BODY,
    });
    let moved: Value = with_ctx(|ctx| rescoped(ctx, &record, &in_part)).unwrap();
    assert_eq!(
        moved,
        json!({
            "name": BODY,
            "label": {
                "test:part@model:face#1": ["test:part@model:face#2", "plain", "test:codec-name"]
            },
            "body": "test:part@model:body#1",
        })
    );
}

#[test]
fn a_component_brings_its_names_its_source_metadata_and_its_ledger() {
    let file = ProductDefinitionId::mint("test:model:definition#part").unwrap();
    let mut host = decoded(b"host", "left");
    let component = with_ctx(|ctx| {
        decoded(b"component", "right").rescoped(ctx, &in_part, &|name| Some(format!("part@{name}")))
    })
    .unwrap();
    let body = component
        .append_to(&mut host.ir, &mut host.source_fidelity, Some(&file))
        .unwrap();

    let names: Vec<_> = host
        .ir
        .design
        .names
        .entries()
        .keys()
        .map(EntityRef::id)
        .collect();
    assert_eq!(names, [BODY, "test:part@model:body#1"]);
    let fidelity = &host.source_fidelity;
    let streams: Vec<_> = fidelity
        .annotations
        .provenance
        .iter()
        .map(|(key, provenance)| (key.owner(), provenance.stream()))
        .collect();
    assert_eq!(
        streams,
        [(BODY, "model"), ("test:part@model:body#1", "part@model"),]
    );
    let retained = fidelity
        .retained_record("test:part@model:record#7")
        .unwrap();
    assert_eq!(retained.stream(), "part@model");
    assert_eq!(fidelity.decode_digest, Sha256Digest::digest(b"host"));
    assert_eq!(
        fidelity.file_digests,
        BTreeMap::from([(file, Sha256Digest::digest(b"component"))])
    );
    assert_eq!(
        fidelity.codec_digests,
        BTreeMap::from([(nonblank_literal!("tables"), Sha256Digest::digest(b"left"))])
    );
    let targets: Vec<_> = body
        .transfer_ledger
        .entries
        .iter()
        .map(|entry| entry.target())
        .collect();
    assert_eq!(targets, [Some("test:part@model:body#1")]);
}

#[test]
fn the_losses_of_a_component_name_its_records_and_its_streams() {
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(b"damaged", &arena, &DecodePolicy::default()).unwrap();
    let mut component = decoded(b"component", "right");
    let part = || Part::new("test", "record", root, [ArenaClass::Model]);
    for part in [part(), part().in_stream(crate::stream_name!("model"))] {
        let error = CodecError::malformed("damaged");
        let given_up = ctx.give_up_part(part, Cause::Unreadable, error).unwrap();
        let loss = given_up
            .commit(&ctx, &mut component.ir, &mut component.source_fidelity)
            .unwrap();
        component.body.losses.push(loss);
    }
    let table = "a table of stream=\"model\" offset=3";
    let place = SourceProvenance::in_stream("test", crate::stream_name!("model"), 3);
    component.body.losses.push(
        DecodeLossCode::NormalizeIncomplete
            .note(table)
            .with_provenance(place)
            .with_entity(BODY),
    );
    let component = component
        .rescoped(&ctx, &in_part, &|name| Some(format!("part@{name}")))
        .unwrap();

    let [in_root, in_model, plain] = component.body.losses.as_slice() else {
        panic!("three losses: {:?}", component.body.losses);
    };
    for (loss, stream) in [(in_root, "part@"), (in_model, "part@model")] {
        let (_, record) = loss.message.split_once(" record=").unwrap();
        let (record, _) = record.split_once(": ").unwrap();
        assert!(record.starts_with("test:part@"), "{record}");
        let retained = component.source_fidelity.retained_record(record).unwrap();
        assert_eq!(retained.stream(), stream);
        let field = format!(" stream={stream:?} offset=0 ");
        assert!(loss.message.contains(&field), "{}", loss.message);
        assert_eq!(stream_of(loss), Some(stream));
    }
    assert_eq!(plain.message, table);
    assert_eq!(stream_of(plain), Some("part@model"));
    assert_eq!(plain.entity.as_deref(), Some("test:part@model:body#1"));
}

fn stream_of(loss: &LossNote) -> Option<&str> {
    let provenance = loss.provenance.as_ref()?;
    provenance.source_stream().map(StreamName::as_str)
}

#[test]
fn records_that_leave_take_their_names_and_source_metadata_along() {
    let mut decoded = decoded(b"file", "name");
    decoded.retain_records(&|id| id != BODY);
    assert!(decoded.ir.design.names.entries().is_empty());
    assert!(decoded.source_fidelity.annotations.provenance.is_empty());
    assert_eq!(decoded.source_fidelity.retained_records().len(), 1);
}

#[test]
fn free_text_fields_outside_source_text_list_keep_identity_shaped_text() {
    let mut doc = decoded(b"component", "part");
    let scope = ProductDefinitionId::mint("test:model:definition#root").unwrap();
    let cfg_id = crate::design::ids::ConfigurationId::mint("test:model:config#1").unwrap();
    doc.ir
        .design
        .configurations
        .push(crate::design::configuration::DesignConfiguration {
            comment: Some(BODY.to_owned()),
            ..crate::design::configuration::DesignConfiguration::new(
                cfg_id,
                scope.clone(),
                crate::design::configuration::Overrides::default(),
            )
        });
    let param_id = crate::design::ids::ParameterId::mint("test:model:parameter#1").unwrap();
    let definition = crate::design::parameter::ParameterDefinition::Expression(
        crate::design::expr::Expression::Source {
            dialect: crate::design::expr::ExpressionDialect::Fusion,
            tokens: vec![crate::design::expr::ExpressionToken::Text(BODY.to_owned())],
            unplaced: Vec::new(),
        },
    );
    doc.ir
        .design
        .parameters
        .push(crate::design::parameter::DesignParameter {
            comment: Some(BODY.to_owned()),
            native_options: std::collections::BTreeMap::from([(
                crate::codec_name!("test:opt"),
                crate::design::options::NativeOption::text(BODY),
            )]),
            ..crate::design::parameter::DesignParameter::new(param_id, scope, definition)
        });
    let rescoped = with_ctx(|ctx| doc.rescoped(ctx, &in_part, &|_| None)).unwrap();
    assert_eq!(
        rescoped.ir.design.configurations[0].comment.as_deref(),
        Some(BODY)
    );
    assert_eq!(
        rescoped.ir.design.parameters[0].comment.as_deref(),
        Some(BODY)
    );
    assert_eq!(
        rescoped.ir.design.parameters[0]
            .native_options
            .get(&crate::codec_name!("test:opt")),
        Some(&crate::design::options::NativeOption::text(BODY))
    );
    match &rescoped.ir.design.parameters[0].definition {
        crate::design::parameter::ParameterDefinition::Expression(
            crate::design::expr::Expression::Source { tokens, .. },
        ) => {
            assert_eq!(
                tokens.as_slice(),
                &[crate::design::expr::ExpressionToken::Text(BODY.to_owned())]
            );
        }
        other => panic!("unexpected definition: {other:?}"),
    }
}

#[test]
fn publication_witness_body_rescopes_edge_ends_and_skin_surface_path() {
    let mut doc = decoded(b"component", "part");
    let pub_value = json!({
        "id": "test:model:publication#1",
        "scope": "test:model:definition#root",
        "name": "edge_and_skin",
        "target": {
            "target": { "kind": "native", "value": {} },
            "witness": {
                "curves": [],
                "body": {
                    "bodies": [],
                    "regions": [],
                    "shells": [],
                    "faces": [],
                    "loops": [],
                    "coedges": [],
                    "edges": [{
                        "id": "test:model:edge#0",
                        "carrier": {},
                        "ends": {
                            "start": "test:model:vertex#0",
                            "end": "test:model:vertex#1"
                        }
                    }],
                    "vertices": [],
                    "points": [],
                    "surfaces": [],
                    "curves": [],
                    "subds": [],
                    "pcurves": [],
                    "procedural_surfaces": [{
                        "id": "test:model:procedural-surface#0",
                        "definition": {
                            "kind": "skin",
                            "construction": {
                                "surface_boolean": 0,
                                "surface_normal": 0,
                                "surface_direction": 0,
                                "count": 0,
                                "parameter": 0.0,
                                "layout": {
                                    "kind": "profiles",
                                    "profiles": [],
                                    "path": "test:model:curve#0",
                                    "tail": [0, 0]
                                },
                                "direction": { "x": 0.0, "y": 0.0, "z": 1.0 },
                                "trailing_parameter": 0.0,
                                "formula": { "kind": "null" },
                                "parameter_curve": "test:model:curve#1",
                                "discontinuities": [[], [], [], [], [], []],
                                "discontinuity_flag": false
                            }
                        }
                    }],
                    "procedural_curves": []
                }
            }
        }
    });
    let publication: crate::design::configuration::Publication =
        cadmpeg_core::serde_erase::json::from_value(pub_value).unwrap();
    doc.ir.design.publications.push(publication);

    let rescoped = with_ctx(|ctx| doc.rescoped(ctx, &in_part, &|_| None)).unwrap();
    let body = rescoped.ir.design.publications[0]
        .target
        .as_ref()
        .unwrap()
        .witness
        .as_ref()
        .unwrap()
        .body
        .as_ref()
        .unwrap();
    let ends = body.edges[0].ends.as_ref().unwrap();
    assert_eq!(ends.start.as_str(), "test:part@model:vertex#0");
    assert_eq!(ends.end.as_str(), "test:part@model:vertex#1");
    let skin_json =
        cadmpeg_core::serde_erase::json::to_value(body.procedural_surfaces[0].definition())
            .unwrap();
    assert_eq!(
        skin_json["construction"]["layout"]["path"].as_str(),
        Some("test:part@model:curve#0")
    );
    assert_eq!(
        skin_json["construction"]["parameter_curve"].as_str(),
        Some("test:part@model:curve#1")
    );

    // Free-text fields sharing the same key names keep identity-shaped text.
    let ext = crate::products::ExternalDocument {
        path: Some(cadmpeg_core::text::NonBlankString::new(BODY).unwrap()),
        ..crate::products::ExternalDocument::new()
    };
    let ext_moved =
        with_ctx(|ctx| super::rescoped_def(ctx, &ext, "ExternalDocument", &in_part)).unwrap();
    assert_eq!(
        ext_moved
            .path
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        Some(BODY)
    );

    let schema = crate::give_up::restate::Schema::cadir().unwrap();
    let mut range_json = json!({ "start": BODY, "end": BODY });
    with_ctx(|ctx| schema.rescope_def(ctx, "SpreadsheetRange", &mut range_json, &in_part)).unwrap();
    assert_eq!(range_json, json!({ "start": BODY, "end": BODY }));
}

#[test]
fn schema_free_text_fields_under_design_and_process_are_covered() {
    use std::collections::BTreeSet;

    fn unwrap_option<'a>(
        mut schema: &'a Value,
        defs: &'a serde_json::Map<String, Value>,
    ) -> (Option<&'a str>, &'a Value) {
        let mut seen = BTreeSet::new();
        let mut last_name = None;
        loop {
            if let Some(target) = schema.get("$ref").and_then(Value::as_str) {
                if let Some(name) = target.rsplit('/').next() {
                    if let Some(def) = defs.get(name) {
                        if !seen.insert(name) {
                            return (last_name, schema);
                        }
                        last_name = Some(name);
                        schema = def;
                        continue;
                    }
                }
            }
            if let Some(any_of) = schema.get("anyOf").and_then(Value::as_array) {
                let non_null: Vec<_> = any_of
                    .iter()
                    .filter(|item| item.get("type").and_then(Value::as_str) != Some("null"))
                    .collect();
                if let [single] = non_null.as_slice() {
                    schema = single;
                    continue;
                }
            }
            return (last_name, schema);
        }
    }

    let schema_json: Value = serde_json::from_str(crate::CADIR_JSON_SCHEMA).unwrap();
    let defs = schema_json["$defs"].as_object().expect("$defs object");
    let schema = crate::give_up::restate::Schema::cadir().unwrap();

    // Every arena of Design and Process has a schema entry (except NameTable, rescoped explicitly).
    for home in ["design", "process"] {
        let props = schema_json["properties"][home]
            .get("$ref")
            .and_then(Value::as_str)
            .and_then(|link| link.strip_prefix("#/$defs/"))
            .and_then(|name| defs.get(name))
            .and_then(|def| def.get("properties"))
            .and_then(Value::as_object)
            .expect("home properties");
        for field in props.keys() {
            if home == "design" && field == "names" {
                continue;
            }
            assert!(
                schema.holds(home, field),
                "missing schema entry for {home}.{field}"
            );
        }
    }

    // Transitive $ref resolution distinguishes Identity from free-text under identical key names.
    for (def_name, variant_idx, field, expected_identity) in [
        ("EdgeEnds", None, "start", true),
        ("EdgeEnds", None, "end", true),
        ("SkinSurfaceLayout", Some(0), "path", true),
        ("RevisionSkinEntry", None, "path", true),
        ("CompoundLoftScale", None, "path", true),
        ("ExternalDocument", None, "path", false),
        ("SpreadsheetRange", None, "start", false),
        ("SpreadsheetRange", None, "end", false),
    ] {
        let owner = match variant_idx {
            Some(idx) => &defs[def_name]["oneOf"][idx],
            None => &defs[def_name],
        };
        let (target_name, _) = unwrap_option(&owner["properties"][field], defs);
        assert_eq!(
            target_name == Some("Identity"),
            expected_identity,
            "{def_name}.{field} resolved to {target_name:?}"
        );
    }

    let curve_id = "test:model:curve#7";
    let mut revision_skin = json!({
        "scalars": [0.0, 0.0, 0.0, 0.0, 0.0],
        "members": [],
        "path": curve_id,
        "path_endpoints": null,
        "auxiliaries": [],
        "flag": false,
        "vector": { "x": 0.0, "y": 0.0, "z": 1.0 },
        "scalar": 0.0
    });
    with_ctx(|ctx| schema.rescope_def(ctx, "RevisionSkinEntry", &mut revision_skin, &in_part))
        .unwrap();
    assert_eq!(
        revision_skin["path"].as_str(),
        Some("test:part@model:curve#7")
    );

    let mut compound_loft = json!({
        "members": [],
        "path": curve_id,
        "auxiliaries": [],
        "tail": [0, 0]
    });
    with_ctx(|ctx| schema.rescope_def(ctx, "CompoundLoftScale", &mut compound_loft, &in_part))
        .unwrap();
    assert_eq!(
        compound_loft["path"].as_str(),
        Some("test:part@model:curve#7")
    );
}
