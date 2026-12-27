// SPDX-License-Identifier: Apache-2.0
//! Admission and canonical ordering of borrowed metadata digest views.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, SourceAttribute};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::AttributeId;

use crate::writer::digests::LocalDigest;

fn metadata_document() -> CadIr {
    let mut ir = CadIr::empty();
    for (id, name) in [
        ("sldprt:test:attribute#20:4", "later"),
        ("sldprt:test:attribute#10:2", "earlier"),
        ("sldprt:test:attribute#10:3", "source_linear_unit_code"),
    ] {
        ir.model.attributes.push(SourceAttribute {
            id: AttributeId::mint(id).unwrap(),
            target: AttributeTarget::Document.into(),
            name: name.to_owned(),
            values: Vec::new(),
        });
    }
    ir
}

#[test]
fn metadata_digest_retains_only_the_digest() {
    let ir = metadata_document();
    let mut policy = DecodePolicy::service();
    policy.limits.max_retained_bytes = 64;
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    assert_eq!(
        LocalDigest::SwobjectsMetadataIdentity
            .of(&ctx, &ir)
            .unwrap()
            .len(),
        64
    );
    ctx.finish_session().unwrap();
}

#[test]
fn metadata_digest_preserves_recursion_refusal() {
    let ir = metadata_document();
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_recursion_depth = 0;
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let CodecError::ResourceLimit(limit) = LocalDigest::SwobjectsMetadataIdentity
        .of(&ctx, &ir)
        .unwrap_err()
    else {
        panic!("metadata digest must preserve refusal");
    };
    assert_eq!(limit.dimension, ResourceDimension::RecursionDepth);
    assert!(
        matches!(ctx.finish_session(), Err(CodecError::ResourceLimit(first)) if first == limit)
    );
}
