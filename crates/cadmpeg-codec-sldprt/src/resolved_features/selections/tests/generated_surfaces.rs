//! Generated surface identity path admission.

use super::super::generated_surface_identities;
use crate::records::{FeatureInputClass, FeatureInputLane};
use crate::test_support::carchive::declaration;
use crate::test_support::records::feature_lane;
use crate::test_support::records::input_class;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

#[test]
fn generated_surface_identity_path_keeps_absent_source_component() {
    let class_name = "moWzdHoleSurfIdRep_c";
    let prefix = [0xc3, 0x80, 0xc5, 0x00];
    let mut payload = declaration(class_name);
    payload.extend([0, 0]);
    let offset = payload.len();
    payload.extend(prefix);
    payload.extend(89u32.to_le_bytes());
    payload.extend(1u32.to_le_bytes());
    payload.extend(0x85b5u16.to_le_bytes());
    payload.extend([0, 0]);
    payload.extend(prefix);
    payload.extend(u32::MAX.to_le_bytes());
    payload.extend(2u32.to_le_bytes());
    payload.extend(3u32.to_le_bytes());
    let lane = FeatureInputLane {
        classes: vec![input_class("class", "lane", 0, class_name)],
        ..feature_lane("lane", payload)
    };
    let identities = generated_surface_identities(&lane).unwrap();
    assert_eq!(identities.len(), 1);
    let identity = &identities[0];
    assert_eq!(identity.offset, u64::try_from(offset).unwrap());
    assert_eq!(identity.feature_source_id.value(), 89);
    assert_eq!(identity.local_identity, 0x85b5);
    assert_eq!(identity.components.len(), 2);
    assert_eq!(identity.components[0].instance, None);
    assert_eq!(identity.components[0].local_id, None);
    assert_eq!(identity.components[1].instance, Some(0x85b5));
    assert_eq!(
        &identity.components[1].type_signature[4..8],
        &u32::MAX.to_le_bytes()
    );
    assert_eq!(identity.components[1].local_id, Some(3));
}

#[test]
fn generated_surface_identity_duplicates_use_the_component_index() {
    let class_name = "moWzdHoleSurfIdRep_c";
    let prefix = [0xc3, 0x80, 0xc5, 0x00];
    let mut payload = declaration(class_name);
    payload.extend([0, 0]);
    let first = payload.len();
    for _ in 0..2 {
        for identity in 1u32..=3 {
            payload.extend(prefix);
            payload.extend(89u32.to_le_bytes());
            payload.extend(identity.to_le_bytes());
            payload.extend(3u32.to_le_bytes());
        }
    }
    let lane = FeatureInputLane {
        classes: vec![input_class("class", "lane", 0, class_name)],
        ..feature_lane("lane", payload)
    };
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let identities = generated_surface_identities(&lane).unwrap();
    assert_eq!(identities.len(), 3);
    for (index, identity) in identities.iter().enumerate() {
        assert_eq!(identity.offset, u64::try_from(first + index * 16).unwrap());
        assert_eq!(identity.feature_source_id.value(), 89);
        assert_eq!(identity.local_identity, 3);
        assert_eq!(identity.components.len(), 1);
        assert_eq!(identity.components[0].local_id, Some(3));
        assert_eq!(
            &identity.components[0].type_signature[8..12],
            &u32::try_from(index + 1).unwrap().to_le_bytes()
        );
    }
    assert!(ctx.resource_refusal().is_none());
}

#[test]
fn split_surface_queries_reuse_one_scoped_identity_parse() {
    use super::super::operation_surface_selection_candidates;
    use crate::classification::FeatureClass;

    let class_name = "moPLineSurfIdRep_c";
    let prefix = [0xc3, 0x80, 0xc5, 0x00];
    let mut payload = declaration(class_name);
    payload.extend([0, 0]);
    payload.extend(prefix);
    payload.extend(711u32.to_le_bytes());
    payload.extend(1u32.to_le_bytes());
    payload.extend(0x80a7u16.to_le_bytes());
    payload.extend([0, 0]);
    payload.extend(prefix);
    payload.extend(314u32.to_le_bytes());
    payload.extend(2u32.to_le_bytes());
    payload.extend(3u32.to_le_bytes());
    payload.resize(4096, 0x22);
    let lane = FeatureInputLane {
        classes: vec![
            input_class("surface-class", "lane", 0, class_name),
            FeatureInputClass {
                ordinal: 1,
                ..input_class("projection-class", "lane", 4096, "moPLineProjIdRep_c")
            },
        ],
        ..feature_lane("lane", payload)
    };
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut cache = None;
    for _ in 0..32 {
        let selections = operation_surface_selection_candidates(
            &ctx,
            FeatureClass::SplitFace,
            &lane,
            0,
            lane.native_payload.len(),
            Some(711),
            &mut cache,
        )
        .unwrap();
        assert_eq!(selections.len(), 1);
        assert_eq!(selections[0].1.len(), 2);
        assert_eq!(selections[0].1[1].local_id, Some(3));
    }
    assert!(ctx.resource_refusal().is_none());
}
