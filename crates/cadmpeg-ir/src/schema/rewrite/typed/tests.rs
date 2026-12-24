// SPDX-License-Identifier: Apache-2.0
use super::{IdentityMap, RewriteIdentities, TextReplacements};
use crate::ids::PointId;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
use cadmpeg_core::CodecError;

#[test]
fn typed_rewrite_maps_repeated_identities_once() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let calls = std::cell::Cell::new(0);
    let mut map = IdentityMap::new(|source: &str| {
        calls.set(calls.get() + 1);
        Ok(format!(
            "test:occurrence:{}",
            source.strip_prefix("test:model:").unwrap()
        ))
    });
    let source = PointId::mint("test:model:point#one").unwrap();
    let rewritten = vec![source.clone(), source]
        .rewrite_identities(&ctx, &mut map)
        .unwrap();
    assert_eq!(calls.get(), 1);
    assert_eq!(rewritten[0].as_str(), "test:occurrence:point#one");
    assert_eq!(rewritten[0], rewritten[1]);
}

#[test]
fn typed_rewrite_preserves_refusal_before_sequence_recursion() {
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_recursion_depth = 0;
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut map = IdentityMap::new(|source: &str| Ok(source.to_owned()));
    let error = vec![PointId::mint("test:model:point#one").unwrap()]
        .rewrite_identities(&ctx, &mut map)
        .unwrap_err();
    let CodecError::ResourceLimit(limit) = error else {
        panic!("depth must refuse");
    };
    assert_eq!(limit.dimension, ResourceDimension::RecursionDepth);
    assert_eq!(limit.limit, 0);
    assert_eq!(limit.used, 0);
    assert_eq!(limit.additional, 1);
    drop(map);
    assert!(
        matches!(ctx.finish_session(), Err(CodecError::ResourceLimit(original)) if original == limit)
    );
}

#[test]
fn typed_text_rewrite_only_changes_owned_identity_text() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let replacements = std::collections::BTreeMap::from([(
        "test:model:point#one".to_owned(),
        "test:occurrence:point#one".to_owned(),
    )]);
    let replacements = TextReplacements::build(replacements.iter()).unwrap();
    let mut map = IdentityMap::new(|source: &str| Ok(source.to_owned()))
        .with_text_replacements(&replacements);
    let text = vec![
        "test:model:point#one".to_owned(),
        "test:model:point#external".to_owned(),
        "literal".to_owned(),
    ]
    .rewrite_identities(&ctx, &mut map)
    .unwrap();
    assert_eq!(
        text,
        [
            "test:occurrence:point#one",
            "test:model:point#external",
            "literal"
        ]
    );
    drop(map);
    ctx.finish_session().unwrap();
}

#[test]
fn typed_ordered_map_rewrite_accepts_keys_without_hashing() {
    #[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
    struct OrderedKey(u8);
    impl RewriteIdentities for OrderedKey {
        fn visit_identity_references(
            &self,
            ctx: &DecodeContext<'_>,
            visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
        ) -> Result<(), CodecError> {
            self.0.visit_identity_references(ctx, visitor)
        }
        fn rewrite_identities(
            self,
            ctx: &DecodeContext<'_>,
            map: &mut IdentityMap<'_>,
        ) -> Result<Self, CodecError> {
            self.0.rewrite_identities(ctx, map).map(Self)
        }
    }
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let source = std::collections::BTreeMap::from([(OrderedKey(2), 4_u8), (OrderedKey(1), 3)]);
    let mut map = IdentityMap::new(|source: &str| Ok(source.to_owned()));
    let rewritten = source.rewrite_identities(&ctx, &mut map).unwrap();
    assert_eq!(
        rewritten
            .into_iter()
            .map(|(key, value)| (key.0, value))
            .collect::<Vec<_>>(),
        [(1, 3), (2, 4)]
    );
    drop(map);
    ctx.finish_session().unwrap();
}

#[test]
fn typed_identity_rewrite_retains_its_grammar_proof_through_the_cache() {
    for source in ["a:b:c#one", "a:b:c#é:部"] {
        let mut policy = DecodePolicy::service();
        policy.limits.max_retained_bytes = 0;
        policy.limits.max_recursion_depth = 0;
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let calls = std::cell::Cell::new(0);
        let mut map = IdentityMap::new(|source: &str| {
            calls.set(calls.get() + 1);
            Ok(source.to_owned())
        });
        for _ in 0..2 {
            let identity = crate::ids::Identity::new(source).unwrap();
            assert_eq!(
                identity
                    .rewrite_identities(&ctx, &mut map)
                    .unwrap()
                    .as_str(),
                source
            );
        }
        assert_eq!(calls.get(), 1);
        assert!(map.targets.values().all(|target| target.as_str() == source));
        map.finish().unwrap();
        drop(map);
        ctx.finish_session().unwrap();
    }
}

#[test]
fn typed_rewrite_skips_identity_free_point_grids() {
    let rows = (0..4096)
        .map(|_| vec![crate::units::FinitePoint3::ZERO; 4])
        .collect::<Vec<_>>();
    let outer = rows.as_ptr();
    let inner = rows[0].as_ptr();
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_retained_bytes = 0;
    policy.limits.max_recursion_depth = 0;
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut map = IdentityMap::new(|_| panic!("no identity fields"));
    let rows = rows.rewrite_identities(&ctx, &mut map).unwrap();
    assert_eq!(rows.as_ptr(), outer);
    assert_eq!(rows[0].as_ptr(), inner);
    assert_eq!(rows.len(), 4096);
    assert!(rows
        .iter()
        .flatten()
        .all(|point| *point == crate::units::FinitePoint3::ZERO));
    map.finish().unwrap();
    drop(map);
    ctx.finish_session().unwrap();
}

#[test]
fn typed_hash_index_qualifies_thousands_of_long_identities_and_rejects_collisions() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let prefix = "x".repeat(128);
    let mut map = IdentityMap::new(|source: &str| {
        Ok(format!(
            "test:qualified:point#{}",
            source.rsplit('#').next().unwrap()
        ))
    });
    for index in 0..4096 {
        let source = format!("test:model:point#{prefix}{index:04}");
        let expected = format!("test:qualified:point#{prefix}{index:04}");
        assert_eq!(map.identity(&source).unwrap(), expected);
        assert_eq!(map.identity(&source).unwrap(), expected);
    }
    assert!(
        matches!(map.identity(&format!("test:other:point#{prefix}0000")), Err(CodecError::Malformed(message)) if message.contains("collides"))
    );
    assert!(
        matches!(map.finish(), Err(CodecError::Malformed(message)) if message.contains("collides"))
    );
    drop(map);
    ctx.finish_session().unwrap();
}

#[test]
fn a_callback_resource_refusal_fuses_later_identity_and_text_rewrites() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let limit = cadmpeg_core::decode::ResourceLimit::allocation_failed(
        ResourceDimension::RetainedBytes,
        4096,
        64,
        "test identity callback",
    );
    let replacements = std::collections::BTreeMap::from([(
        "test:model:point#one".to_owned(),
        "test:occurrence:point#one".to_owned(),
    )]);
    let replacements = TextReplacements::build(replacements.iter()).unwrap();
    let calls = std::cell::Cell::new(0);
    let mut map = IdentityMap::new(|_: &str| {
        calls.set(calls.get() + 1);
        Err(CodecError::ResourceLimit(limit))
    })
    .with_text_replacements(&replacements);
    assert!(matches!(
        PointId::mint("test:model:point#one")
            .unwrap()
            .rewrite_identities(&ctx, &mut map),
        Err(CodecError::ResourceLimit(first)) if first == limit
    ));
    assert!(matches!(
        PointId::mint("test:model:point#two")
            .unwrap()
            .rewrite_identities(&ctx, &mut map),
        Err(CodecError::ResourceLimit(first)) if first == limit
    ));
    assert_eq!(calls.get(), 1);
    assert!(matches!(
        "ordinary text".to_owned().rewrite_identities(&ctx, &mut map),
        Err(CodecError::ResourceLimit(first)) if first == limit
    ));
    assert!(matches!(map.finish(), Err(CodecError::ResourceLimit(first)) if first == limit));
}

#[test]
fn typed_rewrite_reuses_owned_sequence_storage() {
    let mut values = (0..4096)
        .map(|index| PointId::mint(format!("test:model:point#{index:04}")).unwrap())
        .collect::<Vec<_>>();
    values.try_reserve(128).unwrap();
    let pointer = values.as_ptr();
    let capacity = values.capacity();
    assert!(capacity > values.len());
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut map = IdentityMap::new(|source: &str| Ok(source.to_owned()));
    let values = values.rewrite_identities(&ctx, &mut map).unwrap();
    assert_eq!(values.len(), 4096);
    assert_eq!(values.as_ptr(), pointer);
    assert_eq!(values.capacity(), capacity);
    for (index, value) in values.iter().enumerate() {
        assert_eq!(value.as_str(), format!("test:model:point#{index:04}"));
    }
    map.finish().unwrap();
}

struct Node {
    id: PointId,
    children: Vec<Option<Box<Node>>>,
}
rewrite_record_identity!(Node, []; {id, children});

fn visit_chain(levels: usize, max_recursion_depth: u64) -> Result<Vec<String>, CodecError> {
    let mut node = None;
    for level in (0..levels).rev() {
        node = Some(Node {
            id: PointId::mint(format!("test:model:point#{level}")).unwrap(),
            children: vec![node.map(Box::new)],
        });
    }
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_recursion_depth = max_recursion_depth;
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut seen = Vec::new();
    node.unwrap()
        .visit_identity_references(&ctx, &mut |identity| {
            seen.push(identity.to_owned());
            Ok(())
        })
        .map(|()| seen)
}

#[test]
fn typed_reference_walk_charges_one_depth_level_per_record() {
    assert_eq!(visit_chain(3, 3).unwrap().len(), 3);
    let Err(CodecError::ResourceLimit(limit)) = visit_chain(3, 2) else {
        panic!("a third record level must refuse at depth two");
    };
    assert_eq!(limit.dimension, ResourceDimension::RecursionDepth);
    assert_eq!(limit.limit, 2);
}

#[test]
fn merge_detects_cross_worker_collisions() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let rename = |source: &str| {
        Ok(match source {
            "test:model:point#a" => "test:model:point#c".to_owned(),
            other => other.to_owned(),
        })
    };
    let point = |name: &str| PointId::mint(format!("test:model:point#{name}")).unwrap();
    let worker = |points: Vec<PointId>| {
        let mut map = IdentityMap::new(rename);
        points.rewrite_identities(&ctx, &mut map).unwrap();
        map.into_replacements().unwrap()
    };

    let mut merged = IdentityMap::new(rename);
    vec![point("a"), point("b")]
        .rewrite_identities(&ctx, &mut merged)
        .unwrap();
    assert!(merged.merge(worker(vec![point("b"), point("d")])));
    assert!(!merged.merge(worker(vec![point("c"), point("e")])));
    assert_eq!(
        merged.identity("test:model:point#e").unwrap(),
        "test:model:point#e"
    );
    let Err(CodecError::Malformed(message)) = merged.identity("test:model:point#c") else {
        panic!("a second source of one target must refuse");
    };
    assert_eq!(
        message,
        "identity test:model:point#c collides at rewritten identity test:model:point#c"
    );

    let mut refused = IdentityMap::new(rename);
    assert!(vec![point("a"), point("c")]
        .rewrite_identities(&ctx, &mut refused)
        .is_err());
    assert!(refused.into_replacements().is_none());
}

#[test]
fn bijective_prefix_validates_prefix_rewrites_and_falls_back() {
    assert!(IdentityMap::bijective_prefix("f3d", "sub/", |s| Ok(s.to_owned())).is_none());
    assert!(IdentityMap::bijective_prefix("F3D:", "sub/", |s| Ok(s.to_owned())).is_none());
    assert!(IdentityMap::bijective_prefix("f3d:", "", |s| Ok(s.to_owned())).is_none());
    assert!(IdentityMap::bijective_prefix("f3d:", "a:b/", |s| Ok(s.to_owned())).is_none());
    assert!(IdentityMap::bijective_prefix("f3d:", "a#b/", |s| Ok(s.to_owned())).is_none());
    assert!(IdentityMap::bijective_prefix("f3d:", "a b/", |s| Ok(s.to_owned())).is_none());

    let fallback_calls = std::cell::Cell::new(0_usize);
    let mut map = IdentityMap::bijective_prefix("f3d:", "brep/ns/", |source: &str| {
        fallback_calls.set(fallback_calls.get() + 1);
        Ok(format!("f3d:fallback:{}", source.replace(':', "_")))
    })
    .expect("valid bijective prefix");

    assert_eq!(
        map.identity("f3d:model:face#1").unwrap(),
        "f3d:brep/ns/model:face#1"
    );
    assert_eq!(
        map.identity_value("f3d:model:edge#2").unwrap().as_str(),
        "f3d:brep/ns/model:edge#2"
    );
    assert_eq!(fallback_calls.get(), 0);

    // Source without format_prefix uses fallback and checked collision tracking.
    assert_eq!(
        map.identity("other:model:face#1").unwrap(),
        "f3d:fallback:other_model_face#1"
    );
    assert_eq!(fallback_calls.get(), 1);
    map.finish().unwrap();

    // Invalid suffix after format_prefix is still refused.
    assert!(map.identity("f3d:bad").is_err());
    assert!(map.finish().is_err());
}

#[test]
fn a_key_tail_reaches_every_identity_and_no_text() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let tail = crate::ids::IdentityKeyTail::try_new("@site/1").unwrap();
    let mut map = IdentityMap::key_tail(&tail);
    let ids = vec![
        PointId::mint("test:model:point#a").unwrap(),
        PointId::mint("other:model:point#b").unwrap(),
        PointId::mint("test:model:point#a").unwrap(),
    ];

    let rewritten = ids.rewrite_identities(&ctx, &mut map).unwrap();

    assert_eq!(
        rewritten.iter().map(PointId::as_str).collect::<Vec<_>>(),
        [
            "test:model:point#a@site/1",
            "other:model:point#b@site/1",
            "test:model:point#a@site/1",
        ]
    );
    assert_eq!(
        "test:model:point#a"
            .to_owned()
            .rewrite_identities(&ctx, &mut map)
            .unwrap(),
        "test:model:point#a"
    );
    map.finish().unwrap();
}

#[test]
fn bijective_prefix_apply_identity_matches_admit_text_for_short_and_long_ids() {
    let ctx_arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &ctx_arena, &policy)
        .expect("context");

    let short = crate::ids::Identity::try_from_str("f3d:model:face#42").expect("short identity");
    let long_key = "k".repeat(220);
    let long_text = format!("f3d:model:face#{long_key}");
    let long = crate::ids::Identity::try_from_str(&long_text).expect("long identity");
    let other = crate::ids::Identity::try_from_str("other:model:edge#9").expect("other identity");

    assert_eq!(
        short,
        crate::ids::Identity::new("f3d:model:face#42").unwrap()
    );
    assert_eq!(long, crate::ids::Identity::new(&long_text).unwrap());
    assert_eq!(
        crate::ids::Identity::try_from_str("f3d:bad"),
        crate::ids::Identity::new("f3d:bad")
    );

    let fallback_calls = std::cell::Cell::new(0_usize);
    let mut map = IdentityMap::bijective_prefix("f3d:", "brep/ns/", |source: &str| {
        fallback_calls.set(fallback_calls.get() + 1);
        Ok(format!("f3d:fallback:{}", source.replace(':', "_")))
    })
    .expect("valid bijective prefix");

    let rewritten_short = short.clone().rewrite_identities(&ctx, &mut map).unwrap();
    assert_eq!(rewritten_short.as_str(), "f3d:brep/ns/model:face#42");
    assert_eq!(rewritten_short, map.identity_value(short.as_str()).unwrap());

    let rewritten_long = long.clone().rewrite_identities(&ctx, &mut map).unwrap();
    assert_eq!(
        rewritten_long.as_str(),
        format!("f3d:brep/ns/model:face#{long_key}")
    );
    assert_eq!(rewritten_long, map.identity_value(long.as_str()).unwrap());
    assert_eq!(fallback_calls.get(), 0);

    let rewritten_other = other.rewrite_identities(&ctx, &mut map).unwrap();
    assert_eq!(rewritten_other.as_str(), "f3d:fallback:other_model_edge#9");
    assert_eq!(fallback_calls.get(), 1);
    assert_eq!(
        map.rewrite_namespace_prefix("f3d:asm"),
        Some("f3d:brep/ns/asm".to_owned())
    );
    assert_eq!(map.rewrite_namespace_prefix("other:asm"), None);
    let plain = IdentityMap::new(|source: &str| Ok(source.to_owned()));
    assert_eq!(plain.rewrite_namespace_prefix("f3d:asm"), None);
    map.finish().unwrap();
}

#[test]
fn bijective_cache_handles_same_arc_and_distinct_arc_identical_text() {
    let mut map = IdentityMap::bijective_prefix("test:", "p_", |s| Ok(s.to_owned()))
        .expect("valid bijective prefix");
    let first = crate::ids::Identity::admit_text("test:model:face#1".to_owned()).expect("valid id");
    let same_arc = first.clone();
    let distinct_arc =
        crate::ids::Identity::admit_text("test:model:face#1".to_owned()).expect("valid id");
    assert!(!std::ptr::eq(first.as_str(), distinct_arc.as_str()));

    let out1 = map.rewrite_known_identity(&first).expect("first rewrite");
    let out2 = map
        .rewrite_known_identity(&same_arc)
        .expect("cached same-arc rewrite");
    let out3 = map
        .rewrite_known_identity(&distinct_arc)
        .expect("distinct-arc rewrite");
    let out4 = map
        .rewrite_known_identity(&distinct_arc)
        .expect("cached distinct-arc rewrite");

    assert_eq!(out1.as_str(), "test:p_model:face#1");
    assert_eq!(out1, out2);
    assert_eq!(out1, out3);
    assert_eq!(out3, out4);
    assert!(std::ptr::eq(out1.as_str(), out2.as_str()));
    assert!(std::ptr::eq(out3.as_str(), out4.as_str()));
    assert_eq!(map.bijective_cache.len(), 2);
}
