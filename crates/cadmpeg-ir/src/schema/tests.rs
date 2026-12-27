// SPDX-License-Identifier: Apache-2.0

use crate::products::{ProductDefinition, ProductDefinitionKind};

#[test]
fn borrowed_reference_walk_refuses_at_the_depth_limit() {
    use crate::schema::EntitySchema;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
    use cadmpeg_core::CodecError;
    let entity = ProductDefinition {
        id: "test:model:product#owner".try_into().unwrap(),
        kind: Some(ProductDefinitionKind::Part),
        source_name: Some("test:model:name#not-a-reference".into()),
        label: None,
        description: None,
        part_number: None,
        title: None,
        bom_properties: std::collections::BTreeMap::new(),
        generated_from: None,
        bodies: vec!["test:model:body#target".try_into().unwrap()],
        native_ref: None,
        storage: crate::products::Storage::Embedded,
        occurrences: Vec::new(),
        instance_bodies: Vec::new(),
        representations: None,
        default_representation: None,
        units: None,
        general_tolerance: None,
        unstated: None,
        active: None,
    };
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_recursion_depth = 0;
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let error = entity.visit_references(&ctx, &mut |_| Ok(())).unwrap_err();
    let CodecError::ResourceLimit(limit) = error else {
        panic!("borrowed walk refusal must remain a resource error");
    };
    assert_eq!(limit.dimension, ResourceDimension::RecursionDepth);
    assert!(
        matches!(ctx.finish_session(), Err(CodecError::ResourceLimit(original)) if original == limit)
    );
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut seen = 0;
    entity
        .visit_references(&ctx, &mut |target| {
            assert_eq!(target, "test:model:body#target");
            seen += 1;
            Ok(())
        })
        .unwrap();
    assert_eq!(seen, 1);
}

#[test]
fn borrowed_reference_walk_preserves_a_callback_resource_refusal() {
    use crate::schema::EntitySchema;
    use cadmpeg_core::decode::{ResourceDimension, ResourceLimit};
    use cadmpeg_core::CodecError;
    let entity = crate::topology::Vertex {
        id: "test:model:vertex#owner".try_into().unwrap(),
        point: "test:model:point#target".try_into().unwrap(),
        tolerance: None,
    };
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let limit = ResourceLimit::allocation_failed(
        ResourceDimension::RetainedBytes,
        4096,
        64,
        "borrowed reference callback",
    );
    let error = entity
        .visit_references(&ctx, &mut |_| Err(CodecError::ResourceLimit(limit)))
        .unwrap_err();
    assert!(matches!(error, CodecError::ResourceLimit(original) if original == limit));
}
