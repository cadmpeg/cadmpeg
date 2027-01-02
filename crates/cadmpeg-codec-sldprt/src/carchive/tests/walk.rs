//! The object walk: resource limits, overflow guards, snapshots, ambiguity
//! and short reads.

use super::super::reader::{Ptr, Reader, Stop};
use super::super::Status;
use super::{known, stream, walk_with, walk_with_known};
use crate::test_support::carchive::read_with;
use crate::test_support::carchive::{declaration, inline_declaration, name_body, NODE_NAME};
use crate::test_support::cstring;
use crate::test_support::recursion_depth_policy;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::{BTreeMap, HashMap};

#[test]
fn a_counter_wrap_is_refused() {
    let mut object = vec![0x01, 0x80];
    object.extend(name_body());
    let bytes = stream(u32::MAX, &object);
    let walk = walk_with(&bytes, &DecodePolicy::desktop());
    assert!(
        matches!(walk.status, Status::Stop(Stop::Bad(ref message)) if message.contains("counter"))
    );
}

#[test]
fn short_reads_stop_at_the_end_and_slices_clip() {
    let bytes = [1_u8, 2, 3];
    read_with(&bytes, None, |reader| {
        assert_eq!(reader.u32(), Err(Stop::End(0)));
        assert!(matches!(reader.cstring(), Err(Stop::Bad(_))));
        assert_eq!(reader.slice(1, 9), &bytes[1..]);
        assert_eq!(reader.byte(3), Err(Stop::End(3)));
    });
}

#[test]
fn a_declared_blob_size_above_the_expansion_allowance_is_refused() {
    use std::io::Write;
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(b"x").expect("encode");
    let compressed = encoder.finish().expect("finish");
    let mut bytes = vec![0];
    let b = 24_usize.checked_add(compressed.len()).expect("length");
    bytes.extend_from_slice(&u32::try_from(b + 5).expect("a fits u32").to_le_bytes());
    bytes.push(0);
    bytes.extend_from_slice(&u32::try_from(b).expect("b fits u32").to_le_bytes());
    bytes.extend_from_slice(&[0; 16]);
    bytes.extend_from_slice(&3_000_000_000_u32.to_le_bytes());
    bytes.extend_from_slice(
        &u32::try_from(compressed.len())
            .expect("cl fits u32")
            .to_le_bytes(),
    );
    bytes.extend_from_slice(&compressed);
    read_with(&bytes, None, |reader| {
        assert!(matches!(
            super::super::rules::sketch::blob(reader),
            Err(Stop::Refused(_))
        ));
    });
}

#[test]
fn a_restored_snapshot_rolls_back_the_map_counter_and_records() {
    let mut object = vec![0xff, 0xff, 0, 0];
    object.extend_from_slice(
        &u16::try_from(NODE_NAME.len())
            .expect("name fits u16")
            .to_le_bytes(),
    );
    object.extend_from_slice(NODE_NAME.as_bytes());
    object.extend(name_body());
    read_with(&object, None, |reader| {
        let snapshot = reader.snapshot();
        assert!(reader.ptr(None).expect("inline declaration").is_obj());
        assert_ne!(reader.counter, 0);
        assert!(
            reader.ends.is_empty(),
            "only a profile-family object records its end"
        );
        reader
            .open
            .push((std::sync::Arc::from("moProfileFeature_c"), 0));
        reader.ends.insert(0, reader.p);
        reader
            .profile_bodies
            .push(super::super::reader::ProfileBody {
                stream: 4,
                owner: 0,
            });
        reader.restore(snapshot);
        assert!(reader.open.is_empty());
        assert!(reader.ends.is_empty());
        assert!(reader.profile_bodies.is_empty());
        assert_eq!(reader.counter, 0);
        assert_eq!(reader.p, 0);
        assert_eq!(reader.known.len(), 0);
        assert_eq!(reader.objs.len(), 0);
        assert_eq!(reader.parameters.len(), 0);
        assert_eq!(reader.trace.len(), 0);
    });
}

#[test]
fn a_configuration_map_that_only_matches_the_count_is_unconfirmed() {
    let tag = |index: u16| (0x8000 | index).to_le_bytes();
    let opening = [0x11, 0x22, 0x33, 0x44, 0x55, 0x66];
    let mut config = declaration("moPart_c");
    config.extend([0, 0]);
    config.extend(declaration("moNodeName_c"));
    config.extend([0xff, 0xfe, 0xff, 0x01, b'A', 0]);
    config.extend(tag(4));
    config.extend([0xff, 0xfe, 0xff, 0x01, b'B', 0]);
    config.extend(declaration("moFirst_c"));
    config.extend(declaration("moThing_c"));
    config.extend(opening);
    for _ in 0..2 {
        config.extend(tag(8));
        config.extend(opening);
    }
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let map = |count: u32| {
        super::super::configuration_map(&ctx, &config, &count.to_le_bytes(), Some(17_000))
            .expect("the class walk succeeds")
            .expect("the stream opens with its count")
            .map
    };
    let (matched, confirmed) = map(12).expect("a map that matches the count");
    assert!(!confirmed);
    let index = |class: &str| {
        matched
            .classes
            .iter()
            .find_map(|(index, name)| (name == class).then_some(*index))
    };
    assert_eq!([index("moFirst_c"), index("moThing_c")], [Some(7), Some(8)]);
    assert_eq!(map(13).err(), Some(12));
}

const TAGGED_INDEX: u16 = 9;

const START_COUNTER: u32 = 31;

fn jump_reader<'b>(ctx: &'b DecodeContext<'b>, bytes: &'b [u8]) -> Reader<'b> {
    let known = HashMap::from([(
        u32::from(TAGGED_INDEX),
        std::sync::Arc::<str>::from("mxTagged_c"),
    )]);
    Reader::new(ctx, bytes, 0, known, START_COUNTER, None)
}

fn tagged_word() -> [u8; 2] {
    (0x8000 | TAGGED_INDEX).to_le_bytes()
}

#[test]
fn a_jump_over_bytes_without_an_object_leaves_the_map_certain() {
    let bytes = [0x3f; 16];
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = jump_reader(&ctx, &bytes);
    reader.jump(bytes.len()).expect("the jump moves");
    assert_eq!((reader.jumped, reader.counter), (false, START_COUNTER));
}

#[test]
fn a_jump_counts_an_object_whose_body_opens_with_a_long_class_tag() {
    const HIGH: u32 = 0x9000;
    let mut bytes = tagged_word().to_vec();
    bytes.extend_from_slice(&[0xff, 0x7f]);
    bytes.extend_from_slice(&(0x8000_0000 | HIGH).to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let known = HashMap::from([
        (u32::from(TAGGED_INDEX), "mxTagged_c".into()),
        (HIGH, "mxHigh_c".into()),
    ]);
    let mut reader = Reader::new(&ctx, &bytes, 0, known, START_COUNTER, None);
    reader.jump(bytes.len()).expect("the jump moves");
    assert_eq!(reader.counter - START_COUNTER, 2);
}

/// The last bytes of the f64 read as a tag before the small word `bf 00`.
#[test]
fn a_jump_takes_the_bytes_of_a_stored_value_as_no_class_tag() {
    let count = |mantissa: [u8; 5]| {
        let mut bytes = mantissa.to_vec();
        bytes.extend_from_slice(&tagged_word());
        bytes.extend_from_slice(&[0xbf, 0, 0, 0]);
        let arena = DecodeArena::new();
        let (ctx, _root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop())
            .expect("context");
        let known = HashMap::from([(u32::from(TAGGED_INDEX), "mxTagged_c".into())]);
        let mut reader = Reader::new(&ctx, &bytes, 0, known, 0x100, None);
        reader.jump(bytes.len()).expect("the jump moves");
        reader.counter - 0x100
    };
    assert_eq!(count([0xe5, 0xa9, 0xf1, 0xd2, 0x4d]), 0);
    assert_eq!(count([0, 0x75, 0x4d, 0x6f, 0x4d]), 0);
    assert_eq!(count([0; 5]), 1, "a field word after a tag opens an object");
}

/// The top bytes of an f64 read as a tag before the zero f64 that follows it.
#[test]
fn a_jump_takes_the_top_bytes_of_a_value_beside_a_zero_as_no_class_tag() {
    const INDEX: u16 = 0x3f8d;
    let count = |before: [u8; 6]| {
        let mut bytes = vec![0; 8];
        bytes.extend_from_slice(&before);
        bytes.extend_from_slice(&(0x8000 | INDEX).to_le_bytes());
        bytes.extend_from_slice(&[0; 8]);
        let arena = DecodeArena::new();
        let (ctx, _root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop())
            .expect("context");
        let known = HashMap::from([(u32::from(INDEX), "mxTagged_c".into())]);
        let mut reader = Reader::new(&ctx, &bytes, 0, known, 0x4000, None);
        reader.jump(bytes.len()).expect("the jump moves");
        reader.counter - 0x4000
    };
    assert_eq!(count([0x19, 0x04, 0x56, 0x0e, 0x2d, 0xb2]), 0);
    assert_eq!(count([0; 6]), 1, "the bytes before the tag close no value");
}

/// The first bytes of a coordinate read as a tag before a number below the counter.
#[test]
fn a_jump_takes_the_bytes_of_a_coordinate_as_no_class_tag() {
    let count = |before: [u8; 8]| {
        let mut bytes = before.to_vec();
        bytes.extend_from_slice(&tagged_word());
        bytes.extend_from_slice(&[0x73, 0x0b, 0x21, 0x60, 0x0a, 0xc0]);
        let arena = DecodeArena::new();
        let (ctx, _root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop())
            .expect("context");
        let known = HashMap::from([(u32::from(TAGGED_INDEX), "mxTagged_c".into())]);
        let mut reader = Reader::new(&ctx, &bytes, 0, known, 0x1000, None);
        reader.jump(bytes.len()).expect("the jump moves");
        reader.counter - 0x1000
    };
    assert_eq!(count([0xb0, 0x31, 0x83, 0xe2, 0xa1, 0x81, 0xe4, 0xbf]), 0);
    assert_eq!(count([0; 8]), 1, "no coordinate stands beside the bytes");
}

/// `docs/formats/sldprt.md` §2.3: the body of a reference opens with a pointer to a component.
#[test]
fn a_jump_counts_a_reference_only_before_a_component() {
    const EARLIER: u16 = 0x13;
    let count = |class: &str| {
        let mut bytes = tagged_word().to_vec();
        bytes.extend_from_slice(&EARLIER.to_le_bytes());
        bytes.extend_from_slice(&[0; 4]);
        let arena = DecodeArena::new();
        let (ctx, _root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop())
            .expect("context");
        let known = HashMap::from([(u32::from(TAGGED_INDEX), "moPointRef_w".into())]);
        let mut reader = Reader::new(&ctx, &bytes, 0, known, START_COUNTER, None);
        reader.objs.insert(u32::from(EARLIER), class.into());
        reader.jump(bytes.len()).expect("the jump moves");
        reader.counter - START_COUNTER
    };
    assert_eq!(count("moCompVertex_c"), 1);
    assert_eq!(count(NODE_NAME), 0);
}

/// `docs/formats/sldprt.md` §2.3: a reuse names the profile feature whose sketch it takes.
#[test]
fn a_reused_profile_is_the_feature_that_the_object_pointer_names() {
    use crate::carchive::reader::{Ptr, V};
    const PROFILE: u32 = 7;
    read_with(&[0; 8], None, |reader| {
        reader.open.push(("moProfileFeature_c".into(), 3));
        reader.note_profile(&V::Str("Base".into()));
        reader.open.pop();
        reader.positions.insert(PROFILE, 3);
        for index in [PROFILE, PROFILE + 1] {
            let base = Ptr::Ref { index, class: None };
            reader.note_reused_profile(&V::Str("Reuse<2>".into()), &base);
        }
        let stated = [("Reuse<2>".to_owned(), "Base".to_owned())];
        assert_eq!(reader.reused_profiles, stated);
    });
}

#[test]
fn a_snapshot_restores_whether_the_walk_passed_over_objects() {
    let mut bytes = declaration("mxAhead_c");
    bytes.extend_from_slice(&tagged_word());
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = jump_reader(&ctx, &bytes);
    let snapshot = reader.snapshot();
    reader.jump(bytes.len()).expect("the jump moves");
    assert!(reader.jumped);
    reader.restore(snapshot);
    assert!(!reader.jumped, "a read that was undone passed no object");
}

const DECLARED_INDEX: u16 = 40;

#[test]
fn a_class_tag_that_two_declared_classes_state_the_body_opening_of_stops() {
    let mut rest = declaration(NODE_NAME);
    rest.extend(cstring("A"));
    rest.extend(declaration(NODE_NAME));
    rest.extend(cstring("A"));
    rest.extend_from_slice(&(0x8000 | (DECLARED_INDEX + 3)).to_le_bytes());
    rest.extend(cstring("A"));
    let bytes = stream(u32::from(DECLARED_INDEX), &rest);
    let walk = walk_with_known(&bytes, &known(), 17000);
    let description = walk.stop_description().expect("the walk stops");
    assert!(
        description.contains(&format!("unknown class index {}", DECLARED_INDEX + 3)),
        "{description}"
    );
}

/// A tag one index above its declaration states its class to the walk of a
/// lane, and no class to a walk that tests a candidate opening count (§2.2).
#[test]
fn a_walk_that_tests_a_candidate_opening_count_reads_no_such_class() {
    let mut bytes = vec![0_u8; crate::archive::COMPOUND_OPENING_LEN];
    bytes.extend(declaration(NODE_NAME));
    bytes.extend(cstring("A"));
    bytes.extend_from_slice(&(0x8000 | (DECLARED_INDEX + 1)).to_le_bytes());
    bytes.extend(cstring("A"));
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let count = u32::from(DECLARED_INDEX);
    let (lane, _) = super::super::read(
        &ctx,
        &known(),
        &bytes,
        super::super::Opening::compound(count),
        Some(17000),
        &[],
    );
    assert_eq!(lane.status, Status::End);
    assert_eq!(lane.counter, count + 4);
    assert_eq!(lane.layout_assumptions.len(), 1);
    let (probe, _) = super::super::read(
        &ctx,
        &known(),
        &bytes,
        super::super::Opening::probe(count),
        Some(17000),
        &[],
    );
    let description = probe.stop_description().expect("the probe stops");
    assert!(
        description.contains(&format!("unknown class index {}", DECLARED_INDEX + 1)),
        "{description}"
    );
}

#[test]
fn an_archive_depth_stop_leaves_the_context_available() {
    let bytes = stream(2, &[0x01, 0x80]);
    let policy = recursion_depth_policy(0);
    let arena = DecodeArena::new();
    let (ctx, _root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let opening = super::super::Opening::stated(&bytes).unwrap();
    let walk =
        super::super::walk_configuration(&ctx, &known(), &bytes, opening, None, &[]).unwrap();
    assert_eq!(walk.status, Status::Stop(Stop::DepthLimit));
    assert!(walk.stop_description().unwrap().contains("nesting limit"));
    assert!(ctx.resource_refusal().is_none());
    ctx.charge_entities(1, "read another archive").unwrap();
}

#[test]
fn a_macro_part_depth_stop_survives_restore_and_allows_another_stream() {
    let bytes = crate::test_support::carchive::macro_feature_depth_stream();
    let policy = recursion_depth_policy(2);
    let arena = DecodeArena::new();
    let (ctx, _root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let classes = BTreeMap::from([
        (4, NODE_NAME.to_owned()),
        (7, "moMacroFeature_c".to_owned()),
    ]);
    let opening = super::super::Opening::stated(&bytes).unwrap();
    let walk = super::super::walk_configuration(&ctx, &classes, &bytes, opening, Some(17000), &[])
        .unwrap();
    assert_eq!(walk.status, Status::Stop(Stop::DepthLimit));
    assert_eq!(walk.tops, 0);
    let counts = walk
        .macro_meshes
        .iter()
        .map(|mesh| (mesh.vertices.1, mesh.faces.1));
    assert_eq!(counts.collect::<Vec<_>>(), [(1, 1)]);
    assert_eq!(
        walk.trace
            .iter()
            .map(|entry| &*entry.class)
            .collect::<Vec<_>>(),
        ["moMacroFeature_c", NODE_NAME]
    );
    assert!(ctx.resource_refusal().is_none());
    let mut other = vec![0x01, 0x80];
    other.extend(name_body());
    let other = stream(2, &other);
    let opening = super::super::Opening::stated(&other).unwrap();
    let walk = super::super::walk_configuration(&ctx, &known(), &other, opening, Some(17000), &[])
        .unwrap();
    assert_eq!(walk.status, Status::End);
    assert_eq!(walk.tops, 1);
}

#[test]
fn class_map_recovery_propagates_a_depth_stop() {
    use cadmpeg_core::decode::ResourceDimension;
    let config = inline_declaration("moPart_c");
    let resolved = stream(2, &[]);
    let policy = recursion_depth_policy(0);
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&config, &arena, &policy).unwrap();
    let result = super::super::configuration_map(&ctx, &config, &resolved, Some(17000));
    let Err(cadmpeg_core::CodecError::ResourceLimit(limit)) = result else {
        panic!("class-map recovery must propagate the nesting stop");
    };
    assert_eq!(limit.dimension, ResourceDimension::RecursionDepth);
    assert!(ctx.resource_refusal().is_none());
}

#[test]
fn mate_prefix_recovery_propagates_a_depth_stop() {
    use cadmpeg_core::decode::ResourceDimension;
    let mut object = vec![1, 0x80];
    object.extend(name_body());
    let resolved = stream(2, &object);
    let policy = recursion_depth_policy(0);
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&resolved, &arena, &policy).unwrap();
    let result = super::super::walk_mates(&ctx, &known(), &resolved, &[], Some(17000));
    let Err(cadmpeg_core::CodecError::ResourceLimit(limit)) = result else {
        panic!("mate-prefix recovery must propagate the nesting stop");
    };
    assert_eq!(limit.dimension, ResourceDimension::RecursionDepth);
    assert!(ctx.resource_refusal().is_none());
}

/// The part holds every object of its stream, so a walk that stops before the end gives nothing.
#[test]
fn a_part_stream_that_the_walk_does_not_end_gives_no_objects() {
    use crate::test_support::carchive::config_object_stream;

    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let config = config_object_stream();
    for config in [&config[..], &config[..30], &[]] {
        let walk = super::super::walk_part(&ctx, config, Some(17_000)).unwrap();
        assert!(walk.is_none());
    }
}

#[test]
fn a_walk_keeps_the_references_to_objects_of_an_earlier_stream() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let bytes = stream(40, &[3, 0, 2, 0]);
    let start = stream(40, &[]).len();
    let opening = super::super::Opening::stated(&bytes).unwrap();
    let walk = super::super::walk_configuration(&ctx, &known(), &bytes, opening, Some(17_000), &[])
        .unwrap();
    assert_eq!(walk.top_references, [(start, 3), (start + 2, 2)]);
}

#[test]
fn a_two_plane_mirror_pattern_identity_hop_walks_with_one_own_word() {
    use crate::classification::{native_object_class, NativeClassKind};

    assert_eq!(
        native_object_class("moMirPatternSurfIdRep2_c"),
        NativeClassKind::Auxiliary
    );
    assert!(super::super::rules::rule("moMirPatternSurfIdRep2_c").is_some());
    let mut bytes = Vec::new();
    bytes.extend(declaration("moMirPatternSurfIdRep2_c"));
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes.extend(declaration("moFR_c"));
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes.extend_from_slice(&1_u32.to_le_bytes()); // fid
    bytes.extend_from_slice(&2_u32.to_le_bytes()); // ts
    bytes.extend(declaration("moSurfaceIdRep_c"));
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes.extend_from_slice(&(0x8000_u16 | 4).to_le_bytes()); // moFR_c class tag
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    bytes.extend_from_slice(&0x1122_3344_u32.to_le_bytes()); // one own word
    let framed = stream(2, &bytes);
    let walk = walk_with_known(&framed, &known(), 17_000);
    assert_eq!(walk.status, Status::End, "{:?}", walk.stop_description());
}

#[test]
fn a_reference_to_an_object_of_the_earlier_stream_names_its_string() {
    const CLASS: &str = "moCStringHandle_c";
    let text = "Base.SLDPRT";
    let mut object = vec![0xff, 0xff, 0x01, 0x00];
    object.extend(u16::try_from(CLASS.len()).unwrap().to_le_bytes());
    object.extend(CLASS.as_bytes());
    object.extend([0xff, 0xfe, 0xff, u8::try_from(text.len()).unwrap()]);
    object.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    let arena = DecodeArena::new();
    let policy = DecodePolicy::desktop();
    let (ctx, _root) = DecodeContext::from_root_bytes(&object, &arena, &policy).unwrap();
    let mut earlier = Reader::new(&ctx, &object, 0, HashMap::new(), 7, Some(17_000));
    earlier.ptr(Some(&[CLASS])).unwrap();
    let strings = earlier.strings_by_index();
    assert_eq!(strings, BTreeMap::from([(8, text.to_owned())]));

    let mut later = Reader::new(&ctx, &[], 0, HashMap::new(), 9, Some(17_000));
    let pointer = |index| Ptr::Ref { index, class: None };
    assert_eq!(later.pointed_string(&pointer(8)), None);
    later.carry_strings(&strings);
    assert_eq!(later.pointed_string(&pointer(8)).as_deref(), Some(text));
    assert_eq!(later.pointed_string(&pointer(7)), None);
}
