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
        name: None,
        native: Some(NativeName::text(
            crate::codec_id!("test"),
            cadmpeg_core::text::NonBlankString::new(name).unwrap(),
        )),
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
