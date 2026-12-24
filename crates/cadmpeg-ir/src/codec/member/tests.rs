// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
use cadmpeg_core::{json, nonblank_literal};
use serde_json::Value;

use super::rescoped;
use crate::annotations::{AnnotationBuilder, StreamHandle};
use crate::codec::{DecodeBody, Decoded};
use crate::design::names::{NameEntry, NativeName};
use crate::design::refs::EntityRef;
use crate::document::CadIr;
use crate::hash::digest::Sha256Digest;
use crate::ids::{BodyId, ProductDefinitionId, UnknownId};
use crate::report::decode::{DecodeTransfer, TransferOutcome};
use crate::source_fidelity::{RetainedSourceRecord, SourceFidelity};

const BODY: &str = "test:model:body#1";

/// The place of the identity `id` of a component with the key `part`.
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

/// A decode of `file` whose document names the body [`BODY`] `name`.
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
fn records_that_leave_take_their_names_and_source_metadata_along() {
    let mut decoded = decoded(b"file", "name");
    decoded.retain_records(&|id| id != BODY);
    assert!(decoded.ir.design.names.entries().is_empty());
    assert!(decoded.source_fidelity.annotations.provenance.is_empty());
    assert_eq!(decoded.source_fidelity.retained_records().len(), 1);
}
