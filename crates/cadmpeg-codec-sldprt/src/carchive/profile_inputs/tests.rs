// SPDX-License-Identifier: Apache-2.0

use super::recover_profile_inputs;
use crate::carchive::reader::Reader;
use crate::records::{FeatureInputName, ObjectId};
use crate::test_support::carchive::read_with_classes;
use crate::test_support::put_cstring;
use crate::test_support::recursion_depth_policy;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_test_support::bytes::push_fields;
use std::collections::HashMap;

fn feature_input(reference: u16) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend(0x8001_u16.to_le_bytes());
    put_cstring(&mut bytes, "Revolve1");
    push_fields(&mut bytes, "00*8 u32:34 00*4");
    put_cstring(&mut bytes, "");
    bytes.extend([0; 6]);
    bytes.extend(1_u16.to_le_bytes());
    bytes.extend(reference.to_le_bytes());
    bytes
}

/// A reader at `pos` of `bytes` whose class map names only the object names.
fn node_name_reader<'a>(ctx: &'a DecodeContext<'a>, bytes: &'a [u8], pos: usize) -> Reader<'a> {
    Reader::new(
        ctx,
        bytes,
        pos,
        HashMap::from([(1, "moNodeName_c".into())]),
        10,
        Some(16000),
    )
}

/// The input name of the feature `Revolve1`, object 34.
fn revolve_name() -> FeatureInputName {
    FeatureInputName {
        id: "name".into(),
        parent: "lane".into(),
        ordinal: 0,
        offset: 0,
        value: "Revolve1".into(),
        object_id: ObjectId::from_value(34),
    }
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
        let mut reader = node_name_reader(&ctx, &bytes, 1);
        reader.objs.insert(7, "moProfileFeature_c".into());
        reader.positions.insert(7, 1000);
        reader.names.insert(1000, "Sketch1".into());
        let name = revolve_name();
        recover_profile_inputs(&mut reader, std::slice::from_ref(&name)).unwrap();
        recover_profile_inputs(&mut reader, &[name]).unwrap();
        assert_eq!(reader.profile_inputs, expected);
        assert_eq!(reader.p, 1);
        assert_eq!(reader.counter, 10);
        assert_eq!(reader.names.len(), 1);
    }
}

#[test]
fn the_block_of_a_helix_a_wall_or_a_surface_names_its_sketch_input() {
    let mut bytes = vec![0; 6];
    bytes.extend(1_u16.to_le_bytes());
    bytes.extend(7_u16.to_le_bytes());
    for class in [
        "moHelix_c",
        "moBossThin_c",
        "moCutThin_c",
        "moRevolutionThin_c",
        "moRevCutThin_c",
        "moExtruRefSurface_c",
        "moRevolvRefSurf_c",
    ] {
        read_with_classes(&bytes, HashMap::new(), 10, Some(16000), |reader| {
            reader.objs.insert(7, "moProfileFeature_c".into());
            reader.positions.insert(7, 1000);
            reader.names.insert(1000, "Sketch1".into());
            reader.names.insert(0, "Coil".into());
            reader.open.push((class.into(), 0));
            crate::carchive::rules::feature::block_inputs(reader, class).unwrap();
            assert_eq!(
                reader.profile_inputs,
                vec![("Coil".into(), "Sketch1".into())],
                "{class}"
            );
        });
    }
}

#[test]
fn profile_recovery_uses_a_separate_reader_after_a_depth_stop() {
    use crate::carchive::reader::Stop;

    let bytes = feature_input(7);
    let policy = recursion_depth_policy(1);
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let mut reader = node_name_reader(&ctx, &bytes, 0);
    reader.objs.insert(7, "moProfileFeature_c".into());
    reader.positions.insert(7, 1000);
    reader.names.insert(1000, "Sketch1".into());
    let guard = ctx.enter_nested_limit("test archive nesting").unwrap();
    assert_eq!(reader.ptr(None), Err(Stop::DepthLimit));
    drop(guard);
    let name = revolve_name();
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
    let mut reader = node_name_reader(&ctx, &bytes, 0);
    reader.profile_inputs.push(("Kept".into(), "Sketch".into()));
    let mut guards = Vec::new();
    while ctx.nesting_headroom() > 0 {
        guards.push(
            ctx.enter_nested_limit("test profile recovery nesting")
                .unwrap(),
        );
    }
    let name = revolve_name();
    assert_eq!(
        recover_profile_inputs(&mut reader, &[name]),
        Err(Stop::DepthLimit)
    );
    assert_eq!(reader.profile_inputs, [("Kept".into(), "Sketch".into())]);
    assert!(ctx.resource_refusal().is_none());
}
