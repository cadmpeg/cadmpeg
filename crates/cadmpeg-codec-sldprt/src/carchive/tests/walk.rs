//! The object walk: pointers, class declarations, dispatch, parameter
//! objects, class maps and snapshots.

use super::super::reader::{Reader, Stop};
use super::super::Status;
use super::{cstring, known, put_cstring, stream, walk_with, walk_with_known};
use crate::test_support::carchive::{
    config_object_stream, declaration, inline_declaration, integer_parameter_body, name_body,
    named_feature_object, put_f64s, put_u32, reader_over, real_parameter_body,
    resolved_features_stream, toleranced_and_integer_parameters_stream, AFTER_NAMED_OBJECT,
    NODE_NAME,
};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceLimits};
use std::collections::{BTreeMap, HashMap};

#[test]
fn a_named_object_reaches_the_end_of_the_stream() {
    let mut object = vec![0x01, 0x80];
    object.extend(name_body());
    let bytes = stream(2, &object);
    let walk = walk_with(&bytes, &DecodePolicy::desktop());
    assert_eq!(walk.status, Status::End);
    assert_eq!(walk.tops, 1);
    assert_eq!(walk.trace.len(), 1);
    assert_eq!(&*walk.trace[0].class, NODE_NAME);
}

#[test]
fn null_and_short_pointers_open_no_object() {
    let bytes = stream(2, &[0, 0, 1, 0]);
    let walk = walk_with(&bytes, &DecodePolicy::desktop());
    assert_eq!(walk.status, Status::End);
    assert_eq!(walk.tops, 2);
    assert_eq!(walk.trace.len(), 0);
}

#[test]
fn a_long_tag_resolves_a_known_class() {
    let mut object = vec![0xff, 0x7f];
    object.extend_from_slice(&0x8000_0001_u32.to_le_bytes());
    object.extend(name_body());
    let bytes = stream(2, &object);
    let walk = walk_with(&bytes, &DecodePolicy::desktop());
    assert_eq!(walk.status, Status::End);
    assert_eq!(walk.tops, 1);
    assert_eq!(&*walk.trace[0].class, NODE_NAME);
}

#[test]
fn an_inline_declaration_names_its_class() {
    let mut object = vec![0xff, 0xff, 0, 0];
    object.extend_from_slice(&u16::try_from(NODE_NAME.len()).unwrap().to_le_bytes());
    object.extend_from_slice(NODE_NAME.as_bytes());
    object.extend(name_body());
    let bytes = stream(2, &object);
    let walk = walk_with(&bytes, &DecodePolicy::desktop());
    assert_eq!(walk.status, Status::End);
    assert_eq!(walk.tops, 1);
    assert_eq!(&*walk.trace[0].class, NODE_NAME);
}

#[test]
fn a_stopped_walk_lists_the_objects_open_at_the_stop() {
    let mut object = vec![0x01, 0x80];
    put_cstring(&mut object, "A");
    let unknown_at = 6 + object.len();
    object.extend_from_slice(&[0xff, 0xff, 0, 0]);
    object.extend_from_slice(&3_u16.to_le_bytes());
    object.extend_from_slice(b"xyz");
    let bytes = stream(2, &object);
    let walk = walk_with(&bytes, &DecodePolicy::desktop());
    assert!(matches!(walk.status, Status::Stop(Stop::Unknown(_))));
    assert_eq!(walk.open_at_stop, [unknown_at]);
}

#[test]
fn an_unknown_inline_class_stops_the_walk() {
    let mut object = vec![0xff, 0xff, 0, 0];
    object.extend_from_slice(&3_u16.to_le_bytes());
    object.extend_from_slice(b"xyz");
    let bytes = stream(2, &object);
    let walk = walk_with(&bytes, &DecodePolicy::desktop());
    assert!(matches!(walk.status, Status::Stop(Stop::Unknown(ref class)) if &**class == "xyz"));
    assert_eq!(
        walk.stop_description().as_deref(),
        Some("an object of class xyz at offset 6: no rule for class xyz")
    );
}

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
fn the_context_depth_limit_stops_nesting() {
    let mut object = vec![0x01, 0x80];
    object.extend(name_body());
    let bytes = stream(2, &object);
    let policy = DecodePolicy {
        limits: ResourceLimits {
            max_recursion_depth: 0,
            ..ResourceLimits::desktop()
        },
    };
    let walk = walk_with(&bytes, &policy);
    assert!(matches!(walk.status, Status::Stop(Stop::DepthLimit)));
}

#[test]
fn the_parameter_classes_dispatch_and_unknown_classes_do_not() {
    for class in [
        "moLengthParameter_c",
        "moAngleParameter_c",
        "moScalerParameter_c",
        "moIntegerParameter_c",
    ] {
        assert!(super::super::rules::rule(class).is_some(), "{class}");
    }
    assert!(super::super::rules::rule("noSuchClass_c").is_none());
}

#[test]
fn walk_version_prefers_the_declaration_then_the_offset_then_the_storage_name() {
    use super::super::walk_version;
    assert_eq!(
        walk_version(Some("15000"), &[], Some("10000")),
        Some(15_000)
    );
    let mut config = vec![0; 26];
    config[22..26].copy_from_slice(&12_000_u32.to_le_bytes());
    assert_eq!(walk_version(None, &config, Some("10000")), Some(12_000));
    config[22..26].copy_from_slice(&5_000_u32.to_le_bytes());
    assert_eq!(walk_version(None, &config, Some("10000")), Some(10_000));
    assert_eq!(walk_version(None, &config, None), None);
    assert_eq!(walk_version(Some("not a version"), &config, None), None);
}

#[test]
fn short_reads_stop_at_the_end_and_slices_clip() {
    let bytes = [1_u8, 2, 3];
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
    assert_eq!(reader.u32(), Err(Stop::End(0)));
    assert!(matches!(reader.cstring(), Err(Stop::Bad(_))));
    assert_eq!(reader.slice(1, 9), &bytes[1..]);
    assert_eq!(reader.byte(3), Err(Stop::End(3)));
}

#[test]
fn a_pointer_that_names_the_wrong_class_is_refused() {
    let mut bytes = vec![0x01, 0x80];
    bytes.extend(name_body());
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let known = known()
        .into_iter()
        .map(|(index, name)| (index, std::sync::Arc::<str>::from(name)))
        .collect::<HashMap<_, _>>();
    let mut reader = Reader::new(&ctx, &bytes, 0, known, 2, None);
    assert!(matches!(
        reader.ptr(Some(&["Other_c"])),
        Err(Stop::Bad(ref message)) if message.contains("Other_c")
    ));
    let mut reader = Reader::new(&ctx, &[0, 0], 0, HashMap::new(), 0, None);
    assert!(matches!(reader.obj(None), Err(Stop::Bad(_))));
}

/// A pointer that fills no object names the bytes the pointer starts at, for the six-byte long
/// back-reference as for the one-word forms.
#[test]
fn a_pointer_that_fills_no_object_names_the_pointer_position() {
    for bytes in [
        vec![0xff, 0x7f, 0x05, 0x00, 0x00, 0x00],
        vec![0x05, 0x00],
        vec![0x00, 0x00],
    ] {
        let arena = DecodeArena::new();
        let (ctx, _root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop())
            .expect("context");
        let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
        assert!(
            matches!(
                reader.obj(None),
                Err(Stop::Bad(ref message)) if message.ends_with("at +0")
            ),
            "{bytes:?}"
        );
    }
}

/// The walk that types lane scalars reads `value_at`, the offset of the
/// parameter's value, and the parameter's class. Each parameter class carries
/// it at the same offset: tag, name object, named-object header, u16 `0`.
#[test]
fn every_parameter_class_reports_the_class_and_value_offset() {
    let known = BTreeMap::from([
        (4, "moNodeName_c".to_owned()),
        (7, "moLengthParameter_c".to_owned()),
    ]);
    for (class, value, expected) in [
        ("moLengthParameter_c", 0.025_f64.to_le_bytes(), 0.025),
        ("moAngleParameter_c", 0.5_f64.to_le_bytes(), 0.5),
        ("moScalerParameter_c", (-2.0_f64).to_le_bytes(), -2.0),
    ] {
        let mut known = known.clone();
        known.insert(7, class.to_owned());
        let mut object = vec![0x07, 0x80];
        object.extend(real_parameter_body(value));
        let bytes = stream(7, &object);
        let walk = walk_with_known(&bytes, &known, 17000);
        assert_eq!(walk.status, Status::End, "{class}");
        assert_eq!(walk.parameters.len(), 1, "{class}");
        let parameter = &walk.parameters[0];
        assert_eq!(&*parameter.class, class);
        assert_eq!(parameter.value_at, 38, "{class}");
        assert_eq!(parameter.value, expected, "{class}");
        assert_eq!(parameter.object_id, Some(1), "{class}");
    }

    let mut known = known;
    known.insert(7, "moIntegerParameter_c".to_owned());
    let mut object = vec![0x07, 0x80];
    object.extend(integer_parameter_body(42));
    let bytes = stream(7, &object);
    let walk = walk_with_known(&bytes, &known, 17000);
    assert_eq!(walk.status, Status::End);
    assert_eq!(&*walk.parameters[0].class, "moIntegerParameter_c");
    assert_eq!(walk.parameters[0].value_at, 38);
    assert_eq!(walk.parameters[0].value, 42.0);
    assert_eq!(walk.parameters[0].object_id, Some(1));
}

/// A parameter's identifier follows the trailer's zero byte and tolerance
/// pointer: after the `moDimTolerance_c` body when the parameter has a
/// tolerance, and after an integer parameter's four-byte value.
#[test]
fn a_parameter_holds_its_identifier_after_its_tolerance() {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let resolved = toleranced_and_integer_parameters_stream(41, 42);
    let count = crate::archive::resolved_count(&resolved).expect("the leading count");
    let map = crate::archive::class_index_map(&config_object_stream(), count, &resolved, &ctx)
        .expect("the class walk succeeds")
        .expect("the map reconciles with the leading count");
    let walk = super::super::walk_configuration(&ctx, &map, &resolved, Some(17_000), &[])
        .expect("the walk succeeds")
        .expect("the stream opens with its count");
    assert_eq!(walk.status, Status::End);
    let read = walk
        .parameters
        .iter()
        .map(|parameter| (&*parameter.class, parameter.object_id))
        .collect::<Vec<_>>();
    assert_eq!(
        read,
        [
            ("moIntegerParameter_c", Some(41)),
            ("moLengthParameter_c", Some(42))
        ]
    );
}

/// A counted string that declares more UTF-16 units than the stream carries
/// stops the walk, so the parameter is not recorded.
#[test]
fn a_truncated_counted_string_stops_the_parameter_walk() {
    let known = BTreeMap::from([
        (7, "AngleDim_c".to_owned()),
        (8, "moLengthParameter_c".to_owned()),
    ]);
    let mut object = vec![0x07, 0x80];
    object.extend_from_slice(&[0; 4]);
    object.extend_from_slice(&[0x08, 0x80]);
    object.extend_from_slice(&[0; 2]);
    object.extend_from_slice(&[0; 16]);
    object.extend_from_slice(&name_body());
    object.extend_from_slice(&[0; 2]);
    object.extend_from_slice(&0.025_f64.to_le_bytes());
    object.extend_from_slice(&[0; 23]);
    for _ in 0..4 {
        object.extend_from_slice(&name_body());
    }
    object.extend_from_slice(&[0; 262]);
    object.extend_from_slice(&name_body());
    object.extend_from_slice(&[0; 40]);

    let mut complete = object.clone();
    complete.extend_from_slice(&name_body());
    let walk = walk_with_known(&stream(7, &complete), &known, 17000);
    assert_eq!(walk.status, Status::End);
    assert_eq!(walk.parameters.len(), 1);

    object.extend_from_slice(&[0xff, 0xfe, 0xff, 0x02, b'A', 0x00]);
    let walk = walk_with_known(&stream(7, &object), &known, 17000);
    assert!(matches!(walk.status, Status::Stop(Stop::End(_))));
    assert!(walk.parameters.is_empty());
}

#[test]
fn a_walk_that_meets_an_unknown_class_stops() {
    let known = BTreeMap::from([
        (4, "moNodeName_c".to_owned()),
        (7, "moLengthParameter_c".to_owned()),
    ]);
    let mut object = vec![0x07, 0x80];
    object.extend(real_parameter_body(0.025_f64.to_le_bytes()));
    object.extend_from_slice(&[0xff, 0xff, 0, 0]);
    object.extend_from_slice(&3_u16.to_le_bytes());
    object.extend_from_slice(b"xyz");
    let bytes = stream(7, &object);
    let walk = walk_with_known(&bytes, &known, 17000);
    assert!(matches!(
        walk.status,
        Status::Stop(Stop::Unknown(ref class)) if &**class == "xyz"
    ));
}

#[test]
fn a_reconciled_configuration_map_types_the_parameter_object() {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let resolved = resolved_features_stream();
    let count = crate::archive::resolved_count(&resolved).expect("the leading count");
    let map = crate::archive::class_index_map(&config_object_stream(), count, &resolved, &ctx)
        .expect("the class walk succeeds")
        .expect("the map reconciles with the leading count");
    let walk = super::super::walk_configuration(&ctx, &map, &resolved, Some(17_000), &[])
        .expect("the walk succeeds")
        .expect("the stream opens with its count");
    assert_eq!(walk.status, Status::End);
    assert_eq!(walk.parameters.len(), 1);
    assert_eq!(&*walk.parameters[0].class, "moLengthParameter_c");
    assert_eq!(walk.parameters[0].value_at, 38);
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
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
    assert!(matches!(
        super::super::rules::sketch::blob(&mut reader),
        Err(Stop::Refused(_))
    ));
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
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&object, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &object, 0, HashMap::new(), 0, None);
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
}

#[test]
fn the_identity_rules_read_their_bodies() {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");

    let cstring = [0xff, 0xfe, 0xff, 0x01, b'A', 0];
    let mut reader = reader_over(&ctx, &cstring);
    assert_eq!(
        super::super::rules::idrep::cstringhandle(&mut reader),
        Ok(super::super::reader::V::Str("A".to_owned()))
    );

    let mut fr = Vec::new();
    fr.extend_from_slice(&[0, 0]);
    fr.extend_from_slice(&7_u32.to_le_bytes());
    fr.extend_from_slice(&11_u32.to_le_bytes());
    let mut reader = reader_over(&ctx, &fr);
    let value = super::super::rules::idrep::fr(&mut reader).expect("frame identity");
    assert_eq!(value.get("fid").as_int(), Some(7));
    assert_eq!(value.get("ts").as_int(), Some(11));
}

#[test]
fn the_sketch_handle_rule_reads_its_slot() {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut body = Vec::new();
    body.extend_from_slice(&3_u16.to_le_bytes());
    body.extend_from_slice(&u32::MAX.to_le_bytes());
    body.extend_from_slice(&0_u32.to_le_bytes());
    let mut reader = reader_over(&ctx, &body);
    assert_eq!(
        super::super::rules::sketch::handle(&mut reader),
        Ok(super::super::reader::V::Int(3))
    );
}

/// A class map that ends at the count of the `ResolvedFeatures` stream and
/// places `moThing_c` one index above `moFirst_c`, closer than a declaration
/// allows, is unconfirmed. One that ends at another count gives no map.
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

/// Runs the rule that dispatch selects for `class` over `body`, and returns the result and the
/// number of bytes read.
fn run_class_rule(
    class: &str,
    body: &[u8],
) -> (super::super::reader::Res<super::super::reader::V>, usize) {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let rule = super::super::rules::rule(class).expect("the class has a rule");
    let mut reader = reader_over(&ctx, body);
    let result = rule(&mut reader);
    (result, reader.p)
}

/// A handle body: the u16 slot, the second word and the u32.
fn handle_body(slot: u16, second: u32, third: u32) -> Vec<u8> {
    let mut body = slot.to_le_bytes().to_vec();
    body.extend_from_slice(&second.to_le_bytes());
    body.extend_from_slice(&third.to_le_bytes());
    body
}

const SKETCH_HANDLE_CLASSES: [&str; 6] = [
    "sgPointHandle",
    "sgLineHandle",
    "sgArcHandle",
    "sgEllipseHandle",
    "sgSplineHandle",
    "sgTextHandle",
];

#[test]
fn a_handle_accepts_minus_one_minus_two_and_a_small_index_with_zero() {
    use super::super::reader::V;
    for class in SKETCH_HANDLE_CLASSES {
        for (second, third) in [
            (u32::MAX, 0),
            (u32::MAX, 9),
            (0xffff_fffe, 0),
            (0xffff_fffe, 5),
            (0, 0),
            (7, 0),
            (4095, 0),
        ] {
            let body = handle_body(0x1234, second, third);
            assert_eq!(
                run_class_rule(class, &body),
                (Ok(V::Int(0x1234)), 10),
                "{class} {second:#x} {third}"
            );
        }
    }
}

#[test]
fn a_handle_refuses_a_second_word_that_is_none_of_the_accepted_forms() {
    use super::super::reader::Stop;
    for class in SKETCH_HANDLE_CLASSES {
        for (second, third) in [(4096, 0), (0x8000_0000, 0), (7, 1), (4095, 0xffff_ffff)] {
            let body = handle_body(3, second, third);
            assert_eq!(
                run_class_rule(class, &body).0,
                Err(Stop::Bad("handle -1".to_owned())),
                "{class} {second:#x} {third}"
            );
        }
    }
}

#[test]
fn a_handle_shorter_than_ten_bytes_stops_at_the_end() {
    use super::super::reader::Stop;
    for class in SKETCH_HANDLE_CLASSES {
        let body = handle_body(3, u32::MAX, 0);
        for len in [0, 1, 2, 5, 9] {
            let (result, _) = run_class_rule(class, &body[..len]);
            assert!(matches!(result, Err(Stop::End(_))), "{class} {len}");
        }
    }
}

#[test]
fn an_entity_handle_reads_its_slot_two_words_and_a_zero_u16() {
    use super::super::reader::{Stop, V};
    let mut body = 9_u16.to_le_bytes().to_vec();
    body.extend_from_slice(&0x1111_2222_u32.to_le_bytes());
    body.extend_from_slice(&0x3333_4444_u32.to_le_bytes());
    body.extend_from_slice(&[0, 0]);
    assert_eq!(run_class_rule("sgEntHandle", &body), (Ok(V::Int(9)), 12));

    let mut nonzero = body.clone();
    nonzero[10] = 1;
    assert!(matches!(
        run_class_rule("sgEntHandle", &nonzero).0,
        Err(Stop::Bad(_))
    ));
    assert!(run_class_rule("sgEntHandle", &body[..11]).0.is_err());
}

/// A slot handle body: a handle's ten bytes, then the twelve-byte cell.
fn slot_handle_body(cell_tail: [u8; 8]) -> Vec<u8> {
    slot_handle_with_first_cell(u32::MAX, 0xabcd, cell_tail)
}

/// A slot handle body whose handle bytes are the slot `5`, `first` and `third`.
fn slot_handle_with_first_cell(first: u32, third: u32, cell_tail: [u8; 8]) -> Vec<u8> {
    let mut body = handle_body(5, first, third);
    body.extend_from_slice(&2_u16.to_le_bytes());
    body.extend_from_slice(&6_u16.to_le_bytes());
    body.extend_from_slice(&cell_tail);
    body
}

#[test]
fn a_slot_handle_reads_its_handle_and_the_second_cell() {
    use super::super::reader::V;
    let body = slot_handle_body([0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0]);
    assert_eq!(
        run_class_rule("sgSlotHandle", &body),
        (Ok(V::List(vec![V::Int(5), V::Int(2), V::Int(6)])), 22)
    );
}

#[test]
fn a_slot_handle_refuses_a_cell_without_minus_one_and_zero() {
    use super::super::reader::Stop;
    for tail in [
        [0xff, 0xff, 0xff, 0xfe, 0, 0, 0, 0],
        [0xff, 0xff, 0xff, 0xff, 1, 0, 0, 0],
        [0; 8],
    ] {
        let body = slot_handle_body(tail);
        assert!(
            matches!(run_class_rule("sgSlotHandle", &body).0, Err(Stop::Bad(_))),
            "{tail:?}"
        );
    }

    let whole = slot_handle_body([0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0]);
    assert!(run_class_rule("sgSlotHandle", &whole[..21]).0.is_err());
}

#[test]
fn a_slot_handle_reads_a_polygon_placeholder_in_its_first_cell() {
    use super::super::reader::V;
    let body =
        slot_handle_with_first_cell(0xffff_fffe, 0xabcd, [0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0]);
    assert_eq!(
        run_class_rule("sgSlotHandle", &body),
        (Ok(V::List(vec![V::Int(5), V::Int(2), V::Int(6)])), 22)
    );
}

#[test]
fn a_slot_handle_reads_a_small_index_and_zero_in_its_first_cell() {
    use super::super::reader::V;
    let body = slot_handle_with_first_cell(3, 0, [0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0]);
    assert_eq!(
        run_class_rule("sgSlotHandle", &body),
        (Ok(V::List(vec![V::Int(5), V::Int(2), V::Int(6)])), 22)
    );
}

#[test]
fn a_slot_handle_refuses_a_first_cell_no_handle_form_admits() {
    use super::super::reader::Stop;
    for (first, third) in [(3, 0xabcd), (4096, 0), (0xffff_fffd, 0)] {
        let body = slot_handle_with_first_cell(first, third, [0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0]);
        assert!(
            matches!(run_class_rule("sgSlotHandle", &body).0, Err(Stop::Bad(_))),
            "{first:#x} {third:#x}"
        );
    }
}

#[test]
fn dispatch_maps_the_sketch_handle_classes_and_no_other_sg_handle_name() {
    for class in SKETCH_HANDLE_CLASSES
        .into_iter()
        .chain(["sgEntHandle", "sgSlotHandle"])
    {
        assert!(super::super::rules::rule(class).is_some(), "{class}");
    }
    for class in ["sgCircleHandle", "sgHandle", "sgPointHandle_c"] {
        assert!(super::super::rules::rule(class).is_none(), "{class}");
    }
}

#[test]
fn the_reference_rule_reads_an_empty_hop_list() {
    const MARKER: [u8; 16] = [
        0x7d, 0xc3, 0x94, 0x25, 0xad, 0x49, 0xb2, 0x54, 0x7d, 0xc3, 0x94, 0x25, 0xad, 0x49, 0xb2,
        0x54,
    ];
    let mut body = Vec::new();
    body.extend_from_slice(&1_u32.to_le_bytes());
    body.extend_from_slice(&0_u32.to_le_bytes());
    body.extend_from_slice(&0_u32.to_le_bytes());
    body.extend_from_slice(&0_u32.to_le_bytes());
    body.extend_from_slice(&1_u32.to_le_bytes());
    body.extend_from_slice(&MARKER);
    body.extend_from_slice(&0_u16.to_le_bytes());
    body.extend_from_slice(&[0; 8]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = reader_over(&ctx, &body);
    let value = super::super::rules::refs::ref_(&mut reader).expect("empty reference");
    assert_eq!(value.get("cnt").as_int(), Some(0));
}

#[test]
fn a_walk_reads_several_inline_class_families() {
    let mut object = inline_declaration(NODE_NAME);
    object.extend(name_body());
    object.extend(inline_declaration("moCStringHandle_c"));
    object.extend_from_slice(&[0xff, 0xfe, 0xff, 0x01, b'A', 0]);
    object.extend(inline_declaration("sgLineHandle"));
    object.extend_from_slice(&1_u16.to_le_bytes());
    object.extend_from_slice(&u32::MAX.to_le_bytes());
    object.extend_from_slice(&0_u32.to_le_bytes());
    let bytes = stream(2, &object);
    let walk = walk_with(&bytes, &DecodePolicy::desktop());
    assert_eq!(walk.status, Status::End);
    assert_eq!(walk.tops, 3);
    assert_eq!(
        walk.trace
            .iter()
            .map(|trace| &*trace.class)
            .collect::<Vec<_>>(),
        [NODE_NAME, "moCStringHandle_c", "sgLineHandle"]
    );
}

/// A region with a null handle list, 30 zero bytes and `count` more bytes.
fn region_bytes(count: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0, 0];
    bytes.extend_from_slice(&[0; 30]);
    bytes.extend_from_slice(count);
    bytes
}

fn region_end(bytes: &[u8], version: Option<u32>) -> usize {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, version);
    super::super::rules::sketch::region(&mut reader).expect("region");
    reader.p
}

#[test]
fn a_region_below_11000_leaves_its_zero_bytes_to_the_tail_marker() {
    let mut bytes = region_bytes(&[0; 6]);
    bytes.extend_from_slice(&[3, 0, 0, 0, 1]);
    assert_eq!(region_end(&bytes, Some(10000)), 2);
}

#[test]
fn a_region_from_11000_writes_two_u32_for_its_chain_count() {
    let mut bytes = region_bytes(&[0; 8]);
    bytes.extend_from_slice(&[3, 0, 0, 0, 1]);
    assert_eq!(region_end(&bytes, Some(11000)), 2 + 30 + 8);
}

#[test]
fn a_region_below_11000_without_the_marker_keeps_two_u32() {
    let mut bytes = region_bytes(&[0; 8]);
    bytes.extend_from_slice(&[3, 0, 0, 0, 1]);
    assert_eq!(region_end(&bytes, Some(5000)), 2 + 30 + 8);
}

fn with_reader<T>(bytes: &[u8], f: impl FnOnce(&mut Reader<'_>) -> T) -> T {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(10000));
    f(&mut reader)
}

#[test]
fn a_chooser_list_ends_after_two_zero_bytes_or_before_an_object() {
    let mut zeros = vec![0, 0];
    zeros.extend_from_slice(&[0xff, 0xff, 1, 0]);
    let mut object = vec![0xff, 0xff, 1, 0];
    object.extend_from_slice(&7_u16.to_le_bytes());
    object.extend_from_slice(b"moFoo_c");
    let other = vec![9, 0, 0, 0];
    let end = |bytes: &[u8]| {
        with_reader(bytes, |r| {
            super::super::rules::feature::chooser_end(r, "chooser").map(|()| r.p)
        })
    };
    assert_eq!(end(&zeros).expect("zeros"), 2);
    assert_eq!(end(&object).expect("object"), 0);
    assert!(end(&other).is_err());
}
#[test]
fn a_vertex_block_ends_after_22_zero_bytes_or_18_before_a_name() {
    let mut long = vec![0; 22];
    long.extend_from_slice(&[0xff, 0xfe, 0xff]);
    let mut short = vec![0; 18];
    short.extend_from_slice(&[0xff, 0xfe, 0xff]);
    assert_eq!(
        with_reader(&long, |r| super::super::rules::sketch::vertex_block_tail(
            r, 0
        )),
        Some(22)
    );
    assert_eq!(
        with_reader(&short, |r| super::super::rules::sketch::vertex_block_tail(
            r, 0
        )),
        Some(18)
    );
    assert_eq!(
        with_reader(
            &[0; 18],
            |r| super::super::rules::sketch::vertex_block_tail(r, 0)
        ),
        None
    );
}
#[test]
fn a_sketch_head_takes_a_second_word_of_one() {
    let mut bytes = 5_u32.to_le_bytes().to_vec();
    bytes.extend_from_slice(&[1, 0, 2, 0, 0, 0]);
    bytes.extend_from_slice(&7_u32.to_le_bytes());
    let (head, end) = with_reader(&bytes, |r| {
        let head = super::super::rules::sketch::sketch_head(r).expect("head");
        (head, r.p)
    });
    assert_eq!(head, (5, 7));
    assert_eq!(end, 14);
}

#[test]
fn a_sketch_head_refuses_a_second_word_above_one() {
    let mut bytes = 5_u32.to_le_bytes().to_vec();
    bytes.extend_from_slice(&[5, 0, 2, 0, 0, 0]);
    bytes.extend_from_slice(&7_u32.to_le_bytes());
    assert!(with_reader(&bytes, super::super::rules::sketch::sketch_head).is_err());
}

#[test]
fn a_sketch_head_refuses_a_non_zero_third_word() {
    let mut bytes = 5_u32.to_le_bytes().to_vec();
    bytes.extend_from_slice(&[0, 0, 2, 0, 1, 0]);
    bytes.extend_from_slice(&7_u32.to_le_bytes());
    assert!(with_reader(&bytes, super::super::rules::sketch::sketch_head).is_err());
}
#[test]
fn the_offset_chain_lead_is_skipped_before_a_chain_count() {
    let mut bytes = vec![0; 14];
    bytes.extend_from_slice(&7_u32.to_le_bytes());
    let end = with_reader(&bytes, |r| {
        super::super::rules::sketch::skip_offset_chain_lead(r);
        r.p
    });
    assert_eq!(end, 14);
}

#[test]
fn the_offset_chain_lead_is_kept_when_no_chain_count_follows() {
    let bytes = vec![0; 18];
    let end = with_reader(&bytes, |r| {
        super::super::rules::sketch::skip_offset_chain_lead(r);
        r.p
    });
    assert_eq!(end, 0);
}

/// A face-support block with two i32 -12345: the gap, `lead` zero bytes, a u32, `frame`, the
/// pair, four zero bytes, the version, `tail` zero bytes, four f64 and a body count of zero.
fn pair_face_support(lead: usize, frame: [u8; 12], version: u32, tail: usize) -> Vec<u8> {
    let mut bytes = vec![0; 2 + lead];
    put_u32(&mut bytes, 101);
    bytes.extend_from_slice(&frame);
    bytes.extend_from_slice(&super::super::rules::feature::M12345[..8]);
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, version);
    bytes.resize(bytes.len() + tail, 0);
    for value in [-1.0_f64, 1.0, 1.0, 0.5] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    put_u32(&mut bytes, 0);
    bytes
}

const FF_FRAME: [u8; 12] = [0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0];

/// Whether `support` reads the face support at the start of `bytes` in a file of `version`, and
/// where it stops.
fn read_support(bytes: &[u8], version: Option<u32>) -> (bool, usize) {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, version);
    let read = super::super::rules::sketch::support(&mut reader, 1).is_ok();
    (read, reader.p)
}

#[test]
fn a_face_support_block_with_two_i32_12345_reads_to_its_bodies() {
    for frame in [FF_FRAME, [0; 12]] {
        for tail in [8, 12] {
            let bytes = pair_face_support(8, frame, 10_000, tail);
            assert_eq!(read_support(&bytes, None), (true, bytes.len()));
        }
    }
}

#[test]
fn a_face_support_block_with_two_i32_12345_needs_a_version_word() {
    let bytes = pair_face_support(8, FF_FRAME, 7, 8);
    assert!(!read_support(&bytes, None).0);
}

#[test]
fn a_face_support_block_below_10000_has_four_lead_zero_bytes() {
    for (frame, version) in [(FF_FRAME, 4400), (FF_FRAME, 9000), ([0; 12], 9000)] {
        let bytes = pair_face_support(4, frame, version, 8);
        assert_eq!(
            read_support(&bytes, Some(9000)),
            (true, bytes.len()),
            "{version}"
        );
    }
}

#[test]
fn a_face_support_block_with_four_lead_zero_bytes_from_10000_or_another_frame_is_refused() {
    let mut frame = FF_FRAME;
    frame[4] = 0xfe;
    for (frame, file_version) in [(FF_FRAME, 10_000), (frame, 9000)] {
        let bytes = pair_face_support(4, frame, 9000, 8);
        assert!(
            !read_support(&bytes, Some(file_version)).0,
            "{file_version}"
        );
    }
}

#[test]
fn a_handle_block_with_twelve_zero_bytes_after_its_version_ends_before_the_next_word() {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut bytes = vec![0; 4];
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&[0, 0]);
    let start = bytes.len();
    bytes.extend_from_slice(&[0; 20]);
    bytes.extend_from_slice(&super::super::rules::feature::M12345[..8]);
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 10_000);
    bytes.extend_from_slice(&[0; 12]);
    put_u32(&mut bytes, 1);
    let mut reader = reader_over(&ctx, &bytes);
    super::super::rules::sketch::cseh_tail(&mut reader, false).expect("short handle block");
    assert_eq!(reader.p, start + 48);
}

/// An old-form context component holding a `moNodeName_c` object in place.
fn old_context_component(word: u16) -> Vec<u8> {
    let mut entity = 0x8001_u16.to_le_bytes().to_vec();
    entity.extend(name_body());
    crate::test_support::carchive::old_context_component(word, 0, &entity)
}

fn read_context_component(bytes: &[u8], version: u32) -> (bool, usize) {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let known = HashMap::from([(1, std::sync::Arc::<str>::from(NODE_NAME))]);
    let mut reader = Reader::new(&ctx, bytes, 0, known, 2, Some(version));
    let read = super::super::rules::ctx::contextcomp(&mut reader).is_ok();
    (read, reader.p)
}

#[test]
fn a_context_component_below_11000_reads_a_word_and_the_entity_object_in_place() {
    let bytes = old_context_component(71);
    assert_eq!(read_context_component(&bytes, 10_000), (true, bytes.len()));
}

#[test]
fn a_context_component_from_11000_refuses_a_word_other_than_four_and_five() {
    let bytes = old_context_component(71);
    assert!(!read_context_component(&bytes, 17_000).0);
}

/// A walk of `bytes` as a file of `swVersion` `version`.
fn walk_version(bytes: &[u8], version: u32) -> crate::carchive::Walk {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    crate::carchive::walk(&ctx, &known(), bytes, Some(version), &[])
        .expect("the stream holds a count")
}

/// A stream of one declared folder object whose block has the layout of a
/// file before `swVersion` 10000 when `before_10000`, and of one from
/// 10000 otherwise, then a null pointer.
fn folder_stream(before_10000: bool) -> Vec<u8> {
    const FOLDER: &str = "moDocsFolder_c";
    let mut object = vec![0xff, 0xff, 0, 0];
    object.extend_from_slice(&u16::try_from(FOLDER.len()).unwrap().to_le_bytes());
    object.extend_from_slice(FOLDER.as_bytes());
    let mut named = named_feature_object(!before_10000, !before_10000);
    named.truncate(named.len() - AFTER_NAMED_OBJECT.len());
    object.extend(named);
    object.extend_from_slice(&[0, 0]);
    stream(2, &object)
}

#[test]
fn a_folder_of_a_file_before_10000_walks_to_the_end_of_the_stream() {
    let walk = walk_version(&folder_stream(true), 9000);
    assert_eq!(walk.status, Status::End);
    assert_eq!(walk.tops, 2);
    let classes: Vec<&str> = walk.trace.iter().map(|trace| &*trace.class).collect();
    assert_eq!(classes, ["moDocsFolder_c", NODE_NAME]);
}

#[test]
fn a_folder_of_a_file_from_10000_walks_to_the_end_of_the_stream() {
    let walk = walk_version(&folder_stream(false), 10000);
    assert_eq!(walk.status, Status::End);
    assert_eq!(walk.tops, 2);
}

#[test]
fn a_folder_without_a_header_string_selects_a_60_byte_tail_before_a_name_object() {
    let mut bytes = folder_stream(true);
    bytes.truncate(bytes.len() - 2);
    bytes.extend([0x01, 0x80]);
    bytes.extend(name_body());
    let walk = walk_version(&bytes, 10000);
    assert_eq!(walk.status, Status::End);
    assert_eq!(walk.tops, 2);
}

#[test]
fn a_refused_body_names_the_innermost_object_and_the_check() {
    let mut bytes = folder_stream(true);
    let name_tag = 6 + 6 + "moDocsFolder_c".len();
    bytes[name_tag..name_tag + 2].copy_from_slice(&0x8009_u16.to_le_bytes());
    let walk = walk_version(&bytes, 10000);
    let description = walk.stop_description().expect("the walk stopped");
    assert!(
        description.starts_with("an object of class moDocsFolder_c at offset 6: a rule refused it"),
        "{description}"
    );
    assert!(
        description.contains("unknown class index 9"),
        "{description}"
    );
}

#[test]
fn an_unresolved_class_tag_is_named_by_its_raw_word() {
    let bytes = stream(2, &[0x09, 0x80]);
    let walk = walk_with(&bytes, &DecodePolicy::desktop());
    assert_eq!(
        walk.stop_description().as_deref(),
        Some("an object of tag 0x8009 at offset 6: a rule refused it: unknown class index 9 at 6")
    );
}

/// A class declaration: `ff ff`, a schema u16, the name length and the name.
fn declaration_bytes(name: &str) -> Vec<u8> {
    let mut bytes = vec![0xff, 0xff, 0x01, 0x00];
    bytes.extend_from_slice(&u16::try_from(name.len()).unwrap().to_le_bytes());
    bytes.extend_from_slice(name.as_bytes());
    bytes
}

/// The map index of the class the jump tests tag, and the counter they start at.
const TAGGED_INDEX: u16 = 9;

const START_COUNTER: u32 = 31;

/// A reader at 0 of `bytes` that knows one class, `class`, at [`TAGGED_INDEX`], with the map counter at `counter`.
fn jump_reader_of<'b>(
    ctx: &'b DecodeContext<'b>,
    bytes: &'b [u8],
    counter: u32,
    class: &str,
) -> Reader<'b> {
    let known = HashMap::from([(u32::from(TAGGED_INDEX), std::sync::Arc::<str>::from(class))]);
    Reader::new(ctx, bytes, 0, known, counter, None)
}

/// A reader at 0 of `bytes` that knows one class, `mxTagged_c`, at [`TAGGED_INDEX`], with the map counter at `counter`.
fn jump_reader_at<'b>(ctx: &'b DecodeContext<'b>, bytes: &'b [u8], counter: u32) -> Reader<'b> {
    jump_reader_of(ctx, bytes, counter, "mxTagged_c")
}

/// A reader at 0 of `bytes` that knows one class, `mxTagged_c`, at [`TAGGED_INDEX`].
fn jump_reader<'b>(ctx: &'b DecodeContext<'b>, bytes: &'b [u8]) -> Reader<'b> {
    jump_reader_at(ctx, bytes, START_COUNTER)
}

/// The map counter after a jump over `bytes` from a reader whose counter starts at `counter` and whose class at
/// [`TAGGED_INDEX`] is `class`.
fn counter_after_jump_of(bytes: &[u8], counter: u32, class: &str) -> u32 {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = jump_reader_of(&ctx, bytes, counter, class);
    reader.jump(bytes.len()).expect("the jump counts");
    reader.counter
}

/// The map counter after a jump over `bytes` from a reader whose counter starts at `counter`.
fn counter_after_jump(bytes: &[u8], counter: u32) -> u32 {
    counter_after_jump_of(bytes, counter, "mxTagged_c")
}

/// A class tag of [`TAGGED_INDEX`], then `after`, then a null word and filler that no rule reads as a tag.
fn tag_then(after: &[u8]) -> Vec<u8> {
    let mut bytes = tagged_word().to_vec();
    bytes.extend_from_slice(after);
    bytes.extend_from_slice(&[0x00, 0x00, 0x11, 0x11]);
    bytes
}

/// The class tag word of [`TAGGED_INDEX`].
fn tagged_word() -> [u8; 2] {
    (0x8000 | TAGGED_INDEX).to_le_bytes()
}

#[test]
fn a_jump_gives_declarations_and_tagged_objects_in_the_skipped_bytes_their_indices() {
    let mut bytes = vec![0x11; 3];
    bytes.extend(declaration_bytes("mxSkipped_c"));
    bytes.extend_from_slice(&tagged_word());
    bytes.extend_from_slice(&[0x02, 0x00]);
    bytes.extend_from_slice(&tagged_word());
    bytes.extend_from_slice(&tagged_word());
    bytes.extend_from_slice(&[0x00, 0x00]);
    bytes.extend_from_slice(&[0x07; 4]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = jump_reader(&ctx, &bytes);
    reader.jump(bytes.len()).expect("the jump counts");
    assert_eq!(reader.p, bytes.len());
    // The declaration takes two indices, and each of the three tags that a small number or a tag follows takes one.
    assert_eq!(reader.counter, START_COUNTER + 5);
    assert_eq!(
        reader.known.get(&START_COUNTER).map(|class| &**class),
        Some("mxSkipped_c")
    );
    for (offset, class) in [
        (1, "mxSkipped_c"),
        (2, "mxTagged_c"),
        (3, "mxTagged_c"),
        (4, "mxTagged_c"),
    ] {
        assert_eq!(
            reader
                .objs
                .get(&(START_COUNTER + offset))
                .map(|class| &**class),
            Some(class)
        );
    }
}

#[test]
fn a_jump_does_not_count_a_tag_that_data_follows_or_a_tag_of_an_unknown_class() {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&tagged_word());
    bytes.extend_from_slice(&[0x34, 0x12]);
    bytes.extend_from_slice(&(0x8000 | (TAGGED_INDEX + 1)).to_le_bytes());
    bytes.extend_from_slice(&[0x01, 0x00]);
    bytes.extend_from_slice(&[0x00; 4]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = jump_reader(&ctx, &bytes);
    reader.jump(bytes.len()).expect("the jump moves");
    assert_eq!(reader.counter, START_COUNTER);
    assert!(reader.objs.is_empty());
}

#[test]
fn a_jump_does_not_count_a_declaration_that_the_span_cuts_or_whose_name_is_not_an_identifier() {
    let mut cut = declaration_bytes("mxCut_c");
    cut.extend_from_slice(&[0, 0]);
    let mut odd = vec![0xff, 0xff, 0x01, 0x00, 0x03, 0x00];
    odd.extend_from_slice(b"a-c");
    odd.extend_from_slice(&[0, 0]);
    let arena = DecodeArena::new();
    for (bytes, to) in [(&cut, cut.len() - 3), (&odd, odd.len())] {
        let (ctx, _root) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop())
            .expect("context");
        let mut reader = jump_reader(&ctx, bytes);
        reader.jump(to).expect("the jump moves");
        assert_eq!(reader.p, to);
        assert_eq!(reader.counter, START_COUNTER);
        assert_eq!(reader.known.len(), 1);
    }
}

/// A speculative read that a rule undoes leaves no record that the walk passed over bytes.
#[test]
fn a_snapshot_restores_whether_the_walk_passed_over_bytes() {
    let mut bytes = declaration_bytes("mxAhead_c");
    bytes.extend_from_slice(&tagged_word());
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = jump_reader(&ctx, &bytes);
    let snapshot = reader.snapshot();
    reader.jump(bytes.len()).expect("the jump moves");
    assert!(reader.jumped);
    reader.restore(snapshot);
    assert!(!reader.jumped, "a read that was undone passed over nothing");
}

#[test]
fn a_jump_that_passes_over_bytes_records_that_the_walk_passed_them_over() {
    let mut bytes = declaration_bytes("mxAhead_c");
    bytes.extend_from_slice(&tagged_word());
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = jump_reader(&ctx, &bytes);
    assert!(!reader.jumped);
    reader.jump(bytes.len()).expect("the jump moves");
    assert!(reader.jumped, "the walk passed over bytes it did not read");

    let mut reader = jump_reader(&ctx, &bytes);
    reader.p = 4;
    reader.jump(4).expect("the jump stays");
    assert!(
        !reader.jumped,
        "a jump to the read position passes over nothing"
    );
}

#[test]
fn a_jump_to_or_before_the_read_position_counts_nothing() {
    let mut bytes = declaration_bytes("mxBack_c");
    bytes.extend_from_slice(&tagged_word());
    bytes.extend_from_slice(&[0x01, 0x00]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = jump_reader(&ctx, &bytes);
    reader.p = bytes.len();
    reader.jump(bytes.len()).expect("the jump stays");
    reader.jump(0).expect("the jump moves back");
    assert_eq!(reader.p, 0);
    assert_eq!(reader.counter, START_COUNTER);
}

#[test]
fn a_declared_class_of_a_skipped_span_names_the_tags_that_follow_the_jump() {
    let mut bytes = declaration_bytes("mxDeclared_c");
    let after = bytes.len();
    // The declaration took indices START_COUNTER and START_COUNTER + 1; a later tag of the class is
    // a pointer to an object of the declared class.
    let tag = (0x8000 | u16::try_from(START_COUNTER).unwrap()).to_le_bytes();
    bytes.extend_from_slice(&tag);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = jump_reader(&ctx, &bytes);
    reader.jump(after).expect("the jump counts");
    assert_eq!(reader.counter, START_COUNTER + 2);
    let Err(Stop::Unknown(class)) = reader.ptr(None) else {
        panic!("the declared class has no rule");
    };
    assert_eq!(&*class, "mxDeclared_c");
    assert_eq!(reader.counter, START_COUNTER + 3);
}

#[test]
fn a_jump_does_not_count_a_tag_that_a_word_naming_no_class_follows() {
    // A word with bit 15 set that names a class the map lacks cannot follow the tag of an object: the pair is data.
    let unknown = (0x8000_u16 | 0x2000).to_le_bytes();
    assert_eq!(
        counter_after_jump(&tag_then(&unknown), START_COUNTER),
        START_COUNTER
    );
    // The tag of a class the map holds does follow it: a nested object, and the object it opens.
    assert_eq!(
        counter_after_jump(&tag_then(&tagged_word()), START_COUNTER),
        START_COUNTER + 2
    );
}

#[test]
fn a_jump_counts_a_tag_that_a_string_or_a_declaration_follows() {
    assert_eq!(
        counter_after_jump(&tag_then(&[0xff, 0xfe, 0xff, 0x00]), START_COUNTER),
        START_COUNTER + 1
    );
    // The declaration takes two indices and the tag one.
    let mut declared = tagged_word().to_vec();
    declared.extend(declaration_bytes("mxNested_c"));
    declared.extend_from_slice(&[0x11; 4]);
    assert_eq!(
        counter_after_jump(&declared, START_COUNTER),
        START_COUNTER + 3
    );
    // A head that is no declaration (its name is not an identifier) leaves the tag as data.
    let mut odd = tagged_word().to_vec();
    odd.extend_from_slice(&[0xff, 0xff, 0x01, 0x00, 0x03, 0x00]);
    odd.extend_from_slice(b"a-c");
    odd.extend_from_slice(&[0x11; 4]);
    assert_eq!(counter_after_jump(&odd, START_COUNTER), START_COUNTER);
}

#[test]
fn a_jump_counts_a_tag_that_a_back_reference_or_a_field_follows_and_not_a_larger_word() {
    let word = |value: u16| tag_then(&value.to_le_bytes());
    let counter = 0x400;
    // A word below the counter names an object that exists.
    assert_eq!(counter_after_jump(&word(0x0200), counter), counter + 1);
    assert_eq!(counter_after_jump(&word(0x03ff), counter), counter + 1);
    // A word of the counter or above, up to the data floor, names no object.
    assert_eq!(counter_after_jump(&word(0x0400), counter), counter);
    assert_eq!(counter_after_jump(&word(0x0b80), counter), counter);
    // A word below 0x100 is a count, a flag or a null pointer, and opens an object whatever the counter.
    assert_eq!(counter_after_jump(&word(0x0000), 0x20), 0x21);
    assert_eq!(counter_after_jump(&word(0x00ff), 0x20), 0x21);
    assert_eq!(counter_after_jump(&word(0x0100), 0x20), 0x20);
}

#[test]
fn a_jump_counts_the_tag_of_a_mark_record_whatever_number_its_mark_is() {
    let mark = |value: u16| tag_then(&value.to_le_bytes());
    let counter = 0x200;
    // The mark is a partition mark number, not an object index: it can be above the counter.
    assert_eq!(
        counter_after_jump_of(&mark(0x0235), counter, "moPMarkRecord_c"),
        counter + 1
    );
    assert_eq!(
        counter_after_jump_of(&mark(0x0b80), counter, "moPMarkRecord_c"),
        counter + 1
    );
    // A word with bit 15 set that names no class is data after the tag of any class.
    let unknown = (0x8000_u16 | 0x2000).to_le_bytes();
    assert_eq!(
        counter_after_jump_of(&tag_then(&unknown), counter, "moPMarkRecord_c"),
        counter
    );
    // The same word follows the tag of another class only below the counter.
    assert_eq!(
        counter_after_jump_of(&mark(0x0235), counter, "mxTagged_c"),
        counter
    );
}

#[test]
fn a_tagged_object_takes_one_index_whatever_word_follows_its_tag() {
    let mut bytes = tagged_word().to_vec();
    bytes.extend_from_slice(&0x0b80_u16.to_le_bytes());
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = jump_reader(&ctx, &bytes);
    reader.take_tagged_object().expect("the tag names a class");
    assert_eq!(reader.p, 2);
    assert_eq!(reader.counter, START_COUNTER + 1);
    assert_eq!(
        reader.objs.get(&START_COUNTER).map(|class| &**class),
        Some("mxTagged_c")
    );
    // The word that follows is no class tag: nothing is counted and the reader stays.
    assert!(reader.take_tagged_object().is_err());
    assert_eq!(reader.p, 2);
    assert_eq!(reader.counter, START_COUNTER + 1);
}

/// A `moFavoriteFolder_c` or `moMaterialFolder_c` with no tail: the next
/// object's pointer follows the folder's name block at once, as in files of
/// `swVersion` 9000.
#[test]
fn a_folder_with_no_tail_walks_on_to_the_next_object() {
    for folder in ["moFavoriteFolder_c", "moMaterialFolder_c"] {
        folder_with_no_tail_walks_on(folder);
    }
}

fn folder_with_no_tail_walks_on(folder: &str) {
    let mut object = vec![0xff, 0xff, 0, 0];
    object.extend_from_slice(&u16::try_from(folder.len()).unwrap().to_le_bytes());
    object.extend_from_slice(folder.as_bytes());
    let mut named = named_feature_object(false, false);
    named.truncate(named.len() - AFTER_NAMED_OBJECT.len());
    object.extend(named);
    object.extend([0x01, 0x80]);
    object.extend(name_body());
    let walk = walk_version(&stream(2, &object), 9000);
    assert_eq!(walk.status, Status::End);
    assert_eq!(walk.tops, 2);
    let classes: Vec<&str> = walk.trace.iter().map(|trace| &*trace.class).collect();
    assert_eq!(classes, [folder, NODE_NAME, NODE_NAME]);
}

/// A favourites folder whose u16 item count is zero, then the next object.
fn favourite_folder_with_no_items() -> Vec<u8> {
    const FOLDER: &str = "moFavoriteFolder_c";
    let mut object = vec![0xff, 0xff, 0, 0];
    object.extend_from_slice(&u16::try_from(FOLDER.len()).unwrap().to_le_bytes());
    object.extend_from_slice(FOLDER.as_bytes());
    let mut named = named_feature_object(false, false);
    named.truncate(named.len() - AFTER_NAMED_OBJECT.len());
    object.extend(named);
    object.extend([0, 0, 0x01, 0x80]);
    object.extend(name_body());
    stream(2, &object)
}

/// A favourites folder of a file below `swVersion` 8000 writes a u16 count,
/// zero included, and that many item objects; from 8000 a count is at
/// least one.
#[test]
fn a_favourite_folder_reads_an_item_count_of_zero_only_below_8000() {
    let bytes = favourite_folder_with_no_items();
    let walk = walk_version(&bytes, 7999);
    assert_eq!(walk.status, Status::End);
    assert_eq!(walk.tops, 2);
    assert_ne!(walk_version(&bytes, 8000).status, Status::End);
}

/// A declared `moRefPlane_c` with no inputs: its named block, a body head
/// with one empty body group, and the plane's own bytes, with `lead` zero
/// bytes at +68 and `tail` after the u32 at +136.
fn reference_plane_object(lead: usize, tail: usize) -> Vec<u8> {
    const PLANE: &str = "moRefPlane_c";
    let mut object = vec![0xff, 0xff, 0, 0];
    object.extend_from_slice(&u16::try_from(PLANE.len()).unwrap().to_le_bytes());
    object.extend_from_slice(PLANE.as_bytes());
    let mut named = named_feature_object(false, false);
    named.truncate(named.len() - AFTER_NAMED_OBJECT.len());
    object.extend(named);
    object.extend_from_slice(&[0; 12]);
    for word in [0_u32, 0, 0, 1] {
        put_u32(&mut object, word);
    }
    object.extend_from_slice(&[0; 2]);
    object.extend_from_slice(&[0; 6]);
    put_u32(&mut object, 0);
    object.extend(vec![0; lead]);
    put_f64s(&mut object, &[1.0, 2.0, 3.0]);
    put_u32(&mut object, 0);
    object.extend(vec![0; tail]);
    object
}

/// The plane object of [`reference_plane_object`] as the one object of a
/// stream.
fn reference_plane(lead: usize, tail: usize) -> Vec<u8> {
    stream(2, &reference_plane_object(lead, tail))
}

/// A `moCompRefPlane_c` whose component is written in place and whose feature
/// number is `-1`: the component, the number and its time stamp, the plane
/// written in place with `lead` and `tail` zero bytes, and `data` as the
/// object its data pointer names.
fn in_place_plane(lead: usize, tail: usize, data: &[u8]) -> Vec<u8> {
    const PLANE: &str = "moCompRefPlane_c";
    const COMPONENT: &str = "moUnitComponent_c";
    let mut object = vec![0xff, 0xff, 0, 0];
    object.extend_from_slice(&u16::try_from(PLANE.len()).unwrap().to_le_bytes());
    object.extend_from_slice(PLANE.as_bytes());
    object.extend_from_slice(&[0xff, 0xff, 0, 0]);
    object.extend_from_slice(&u16::try_from(COMPONENT.len()).unwrap().to_le_bytes());
    object.extend_from_slice(COMPONENT.as_bytes());
    // The part root word, the flags word and the component's 39 bytes.
    object.extend_from_slice(&2_u16.to_le_bytes());
    object.extend_from_slice(&0_u16.to_le_bytes());
    object.extend_from_slice(&[0; 39]);
    put_u32(&mut object, u32::MAX);
    put_u32(&mut object, 0);
    object.extend(reference_plane_object(lead, tail));
    object.extend_from_slice(data);
    stream(2, &object)
}

/// A reference plane of a file below `swVersion` 5800 writes 40 zero bytes
/// before its three f64 and four after its u32; a file from 5800 to 6999
/// writes six after the u32, and a file from 7000 writes 44 before its three
/// f64 and six after the u32.
#[test]
fn a_reference_plane_tail_follows_the_version_of_its_file() {
    for (lead, tail, version) in [
        (40, 4, 5000),
        (40, 4, 5799),
        (40, 6, 5800),
        (40, 6, 6000),
        (44, 6, 7000),
    ] {
        let walk = walk_version(&reference_plane(lead, tail), version);
        assert_eq!(walk.status, Status::End, "{lead}/{tail}/{version}");
        assert_eq!(walk.tops, 1, "{lead}/{tail}/{version}");
    }
    assert_ne!(
        walk_version(&reference_plane(40, 4), 7000).status,
        Status::End
    );
    assert_ne!(
        walk_version(&reference_plane(40, 6), 7000).status,
        Status::End
    );
    assert_ne!(
        walk_version(&reference_plane(40, 4), 6000).status,
        Status::End
    );
}

/// A plane whose feature number is `-1` reads its plane-data object behind the
/// zero bytes of its version: four below `swVersion` 5800, six from 5800.
#[test]
fn an_in_place_plane_reads_the_data_object_behind_its_zero_bytes() {
    let mut data = vec![0xff, 0xff, 0, 0];
    data.extend_from_slice(&u16::try_from(NODE_NAME.len()).unwrap().to_le_bytes());
    data.extend_from_slice(NODE_NAME.as_bytes());
    data.extend(name_body());
    for (tail, version) in [(4, 5000), (6, 5800), (6, 6000)] {
        let bytes = in_place_plane(40, tail, &data);
        let walk = walk_version(&bytes, version);
        assert_eq!(walk.status, Status::End, "{tail}/{version}");
        let classes: Vec<&str> = walk.trace.iter().map(|trace| &*trace.class).collect();
        assert_eq!(
            classes.first(),
            Some(&"moCompRefPlane_c"),
            "{tail}/{version}"
        );
        assert_eq!(classes.last(), Some(&NODE_NAME), "{tail}/{version}");
    }
}

#[test]
fn pattern_seeds_name_map_indices_through_positions() {
    let lists = [super::super::reader::PatternSeedList {
        at: 100,
        seeds: vec![Some(7), Some(8), Some(9), None],
        parameters: Vec::new(),
        axis: Some(([0.0; 7], 1)),
        body_sources: None,
        axis_line: false,
        axis_reference: None,
        axis_entity: None,
        body_carrier: None,
        mirror_plane: None,
        reverse: None,
        other_sources: true,
    }];
    let positions = HashMap::from([(7, 20), (8, 30)]);
    let names = HashMap::from([(100, "Pattern".into()), (20, "Seed".into())]);
    let named = super::super::pattern_seeds(&lists, &positions, &names);
    assert_eq!(named.len(), 1);
    assert_eq!(named[0].at, 100);
    assert_eq!(named[0].pattern.as_deref(), Some("Pattern"));
    assert_eq!(named[0].seeds, vec![Some("Seed".into()), None, None, None]);
    assert_eq!(named[0].axis, lists[0].axis);
    assert!(named[0].other_sources);
    assert!(named[0].parameters.is_empty());
    let unnamed = super::super::pattern_seeds(&lists, &positions, &HashMap::new());
    assert_eq!(unnamed[0].pattern, None);
    assert_eq!(unnamed[0].seeds, vec![None; 4]);
}

/// A stream of a declared `moFavoriteHandle_c` whose second group of strings is followed by
/// `tail`, then a named object.
fn favourite_handle_stream(tail: &[u8]) -> Vec<u8> {
    let empty = [0xff, 0xfe, 0xff, 0x00];
    let mut object = inline_declaration("moFavoriteHandle_c");
    let mut head = vec![0_u8; 206];
    head[4..8].copy_from_slice(&[0xff; 4]);
    object.extend(head);
    for _ in 0..4 {
        object.extend(empty);
    }
    object.extend([0; 92]);
    object.extend(empty);
    object.extend(empty);
    object.extend_from_slice(tail);
    object.extend([0x01, 0x80]);
    object.extend(name_body());
    stream(3, &object)
}

/// The bytes after the second group of strings of a favourite handle of an earlier file: i32 `-1`,
/// the flag word and its 46-byte tail.
fn early_favourite_tail() -> Vec<u8> {
    let mut tail = vec![0xff; 4];
    tail.extend(0x200_u32.to_le_bytes());
    tail.extend([0; 46]);
    tail
}

#[test]
fn a_favourite_handle_before_9000_writes_its_flag_word_after_i32_minus_one() {
    let walk = walk_with_known(
        &favourite_handle_stream(&early_favourite_tail()),
        &known(),
        8000,
    );
    assert_eq!(walk.status, Status::End);
    let classes: Vec<&str> = walk.trace.iter().map(|t| &*t.class).collect();
    assert_eq!(classes, ["moFavoriteHandle_c", NODE_NAME]);
}

#[test]
fn a_favourite_handle_flag_word_after_its_second_strings_needs_an_earlier_file_and_minus_one() {
    let walk = walk_with_known(
        &favourite_handle_stream(&early_favourite_tail()),
        &known(),
        9000,
    );
    assert!(matches!(walk.status, Status::Stop(_)));
}

#[test]
fn a_favourite_handle_before_9000_without_minus_one_stops() {
    let mut tail = early_favourite_tail();
    tail[..4].fill(0);
    let walk = walk_with_known(&favourite_handle_stream(&tail), &known(), 8000);
    let description = walk.stop_description().expect("the walk stops");
    assert!(description.contains("favourite handle -1"), "{description}");
}

/// The map index the declaration of the passing tests takes, and the count the
/// stream opens with.
const DECLARED_INDEX: u16 = 40;

/// A stream that declares one `moNodeName_c` object and then tags an object of
/// it `deficit` indices above the index its declaration took.
fn name_declared_below_its_tag(deficit: u16) -> Vec<u8> {
    let mut rest = declaration_bytes(NODE_NAME);
    rest.extend(cstring("A"));
    rest.extend_from_slice(&(0x8000 | (DECLARED_INDEX + deficit)).to_le_bytes());
    rest.extend(cstring("A"));
    stream(u32::from(DECLARED_INDEX), &rest)
}

#[test]
fn a_class_tag_above_its_declaration_index_names_the_class_and_moves_the_counter() {
    let walk = walk_with_known(&name_declared_below_its_tag(1), &known(), 17000);
    assert_eq!(walk.status, Status::End);
    let classes: Vec<&str> = walk.trace.iter().map(|trace| &*trace.class).collect();
    assert_eq!(classes, [NODE_NAME, NODE_NAME]);
    // The tag states the index after its declaration, so the class takes 41 and
    // every index from 41 moves up by one; the tag's object then takes 43.
    assert_eq!(walk.counter, 44);
    assert_eq!(walk.layout_assumptions.len(), 1);
    assert!(
        walk.layout_assumptions[0].contains("passed 1 object"),
        "{:?}",
        walk.layout_assumptions
    );
}

#[test]
fn a_class_tag_of_its_own_index_takes_the_next_index_without_an_assumption() {
    let walk = walk_with_known(&name_declared_below_its_tag(0), &known(), 17000);
    assert_eq!(walk.status, Status::End);
    assert_eq!(walk.counter, 43);
    assert!(walk.layout_assumptions.is_empty());
}

#[test]
fn a_class_tag_more_than_four_indices_above_its_declaration_stops() {
    let walk = walk_with_known(&name_declared_below_its_tag(5), &known(), 17000);
    let description = walk.stop_description().expect("the walk stops");
    assert!(
        description.contains(&format!("unknown class index {}", DECLARED_INDEX + 5)),
        "{description}"
    );
}

#[test]
fn a_class_tag_that_two_declared_classes_state_the_body_opening_of_stops() {
    let mut rest = declaration_bytes(NODE_NAME);
    rest.extend(cstring("A"));
    rest.extend(declaration_bytes(NODE_NAME));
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
    bytes.extend(declaration_bytes(NODE_NAME));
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
    let policy = DecodePolicy {
        limits: ResourceLimits {
            max_recursion_depth: 0,
            ..ResourceLimits::desktop()
        },
    };
    let arena = DecodeArena::new();
    let (ctx, _root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let walk = super::super::walk_configuration(&ctx, &known(), &bytes, None, &[])
        .unwrap()
        .unwrap();
    assert_eq!(walk.status, Status::Stop(Stop::DepthLimit));
    assert!(walk.stop_description().unwrap().contains("nesting limit"));
    assert!(ctx.resource_refusal().is_none());
    ctx.charge_entities(1, "read another archive").unwrap();
}

#[test]
fn a_macro_part_depth_stop_survives_restore_and_allows_another_stream() {
    let bytes = crate::test_support::carchive::macro_feature_depth_stream();
    let policy = DecodePolicy {
        limits: ResourceLimits {
            max_recursion_depth: 2,
            ..ResourceLimits::desktop()
        },
    };
    let arena = DecodeArena::new();
    let (ctx, _root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let classes = BTreeMap::from([
        (4, NODE_NAME.to_owned()),
        (7, "moMacroFeature_c".to_owned()),
    ]);
    let walk = super::super::walk(&ctx, &classes, &bytes, Some(17000), &[]).unwrap();
    assert_eq!(walk.status, Status::Stop(Stop::DepthLimit));
    assert_eq!(walk.tops, 0);
    assert_eq!(walk.macro_meshes, [(1, 1)]);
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
    let walk = super::super::walk(&ctx, &known(), &other, Some(17000), &[]).unwrap();
    assert_eq!(walk.status, Status::End);
    assert_eq!(walk.tops, 1);
}

#[test]
fn class_map_recovery_propagates_a_depth_stop() {
    use cadmpeg_core::decode::{ResourceDimension, ResourceLimits};
    let config = inline_declaration("moPart_c");
    let resolved = stream(2, &[]);
    let policy = DecodePolicy {
        limits: ResourceLimits {
            max_recursion_depth: 0,
            ..ResourceLimits::desktop()
        },
    };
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
    use cadmpeg_core::decode::{ResourceDimension, ResourceLimits};
    let mut object = vec![1, 0x80];
    object.extend(name_body());
    let resolved = stream(2, &object);
    let policy = DecodePolicy {
        limits: ResourceLimits {
            max_recursion_depth: 0,
            ..ResourceLimits::desktop()
        },
    };
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&resolved, &arena, &policy).unwrap();
    let result = super::super::walk_mates(&ctx, &known(), &resolved, &[], Some(17000));
    let Err(cadmpeg_core::CodecError::ResourceLimit(limit)) = result else {
        panic!("mate-prefix recovery must propagate the nesting stop");
    };
    assert_eq!(limit.dimension, ResourceDimension::RecursionDepth);
    assert!(ctx.resource_refusal().is_none());
}
