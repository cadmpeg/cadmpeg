// SPDX-License-Identifier: Apache-2.0

use super::recover_profile_inputs;
use crate::carchive::reader::Reader;
use crate::records::{FeatureInputName, ObjectId};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;

fn cstring(bytes: &mut Vec<u8>, text: &str) {
    bytes.extend([0xff, 0xfe, 0xff, u8::try_from(text.len()).unwrap()]);
    for unit in text.encode_utf16() {
        bytes.extend(unit.to_le_bytes());
    }
}

fn feature_input(reference: u16) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend(0x8001_u16.to_le_bytes());
    cstring(&mut bytes, "Revolve1");
    bytes.extend([0; 8]);
    bytes.extend(34_u32.to_le_bytes());
    bytes.extend([0; 4]);
    cstring(&mut bytes, "");
    bytes.extend([0; 6]);
    bytes.extend(1_u16.to_le_bytes());
    bytes.extend(reference.to_le_bytes());
    bytes
}

#[test]
fn a_stopped_walk_keeps_proven_profile_references_and_its_reader_state() {
    for (reference, expected) in [
        (7, vec![("Revolve1".into(), "Sketch1".into())]),
        (8, vec![]),
    ] {
        let bytes = feature_input(reference);
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
        let mut reader = Reader::new(
            &ctx,
            &bytes,
            1,
            HashMap::from([(1, "moNodeName_c".into())]),
            10,
            Some(16000),
        );
        reader.objs.insert(7, "moProfileFeature_c".into());
        reader.positions.insert(7, 1000);
        reader.names.insert(1000, "Sketch1".into());
        let name = FeatureInputName {
            id: "name".into(),
            parent: "lane".into(),
            ordinal: 0,
            offset: 0,
            value: "Revolve1".into(),
            object_id: ObjectId::from_value(34),
        };
        recover_profile_inputs(&mut reader, std::slice::from_ref(&name)).unwrap();
        recover_profile_inputs(&mut reader, &[name]).unwrap();
        assert_eq!(reader.profile_inputs, expected);
        assert_eq!(reader.p, 1);
        assert_eq!(reader.counter, 10);
        assert_eq!(reader.names.len(), 1);
    }
}

#[test]
fn a_helix_block_names_its_sketch_input() {
    let mut bytes = vec![0; 6];
    bytes.extend(1_u16.to_le_bytes());
    bytes.extend(7_u16.to_le_bytes());
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 10, Some(16000));
    reader.objs.insert(7, "moProfileFeature_c".into());
    reader.positions.insert(7, 1000);
    reader.names.insert(1000, "Sketch1".into());
    reader.names.insert(0, "Coil".into());
    reader.open.push(("moHelix_c".into(), 0));
    crate::carchive::rules::feature::block_inputs(&mut reader, "moHelix_c").unwrap();
    assert_eq!(
        reader.profile_inputs,
        vec![("Coil".into(), "Sketch1".into())]
    );
}

#[test]
fn profile_recovery_uses_a_separate_reader_after_a_depth_stop() {
    use crate::carchive::reader::Stop;
    use cadmpeg_core::decode::ResourceLimits;

    let bytes = feature_input(7);
    let policy = DecodePolicy {
        limits: ResourceLimits {
            max_recursion_depth: 1,
            ..ResourceLimits::desktop()
        },
    };
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let mut reader = Reader::new(
        &ctx,
        &bytes,
        0,
        HashMap::from([(1, "moNodeName_c".into())]),
        10,
        Some(16000),
    );
    reader.objs.insert(7, "moProfileFeature_c".into());
    reader.positions.insert(7, 1000);
    reader.names.insert(1000, "Sketch1".into());
    let guard = ctx.enter_nested_limit("test archive nesting").unwrap();
    assert_eq!(reader.ptr(None), Err(Stop::DepthLimit));
    drop(guard);
    let name = FeatureInputName {
        id: "name".into(),
        parent: "lane".into(),
        ordinal: 0,
        offset: 0,
        value: "Revolve1".into(),
        object_id: ObjectId::from_value(34),
    };
    recover_profile_inputs(&mut reader, &[name]).unwrap();
    assert_eq!(
        reader.profile_inputs,
        [("Revolve1".into(), "Sketch1".into())]
    );
    assert_eq!(reader.ptr(None), Err(Stop::DepthLimit));
    assert!(ctx.resource_refusal().is_none());
}

#[test]
fn profile_recovery_propagates_its_own_depth_stop() {
    use crate::carchive::reader::Stop;
    let bytes = feature_input(7);
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let mut reader = Reader::new(
        &ctx,
        &bytes,
        0,
        HashMap::from([(1, "moNodeName_c".into())]),
        10,
        Some(16000),
    );
    reader.profile_inputs.push(("Kept".into(), "Sketch".into()));
    let mut guards = Vec::new();
    while ctx.nesting_headroom() > 0 {
        guards.push(
            ctx.enter_nested_limit("test profile recovery nesting")
                .unwrap(),
        );
    }
    let name = FeatureInputName {
        id: "name".into(),
        parent: "lane".into(),
        ordinal: 0,
        offset: 0,
        value: "Revolve1".into(),
        object_id: ObjectId::from_value(34),
    };
    assert_eq!(
        recover_profile_inputs(&mut reader, &[name]),
        Err(Stop::DepthLimit)
    );
    assert_eq!(reader.profile_inputs, [("Kept".into(), "Sketch".into())]);
    assert!(ctx.resource_refusal().is_none());
}
