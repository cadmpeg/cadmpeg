// SPDX-License-Identifier: Apache-2.0
//! Synthetic MFC `CArchive` streams and a part that carries them.

use super::container::{make_block, outer_header};
use crate::carchive::reader::{Reader, Stop, V};
use crate::carchive::rules::favhandle::favhandle;
use crate::test_support::cstring;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;
use std::sync::Arc;

/// The value of the synthetic parameter object.
pub(crate) const PARAMETER_VALUE: f64 = 0.025;

/// The map count the synthetic `Config-0` stream ends at.
const CONFIGURATION_MAP_COUNT: u32 = 9;

/// A class declaration of schema 1: `ff ff`, schema, name length and name.
pub(crate) fn declaration(name: &str) -> Vec<u8> {
    declaration_with(name, 1, &[])
}

/// A class declaration of `schema` followed by `body`.
pub(crate) fn declaration_with(name: &str, schema: u16, body: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    super::put_class_declaration(&mut bytes, schema, name);
    bytes.extend(body);
    bytes
}

/// Writes the declaration of `name` over `bytes` at `offset`.
pub(crate) fn declare_at(bytes: &mut [u8], offset: usize, name: &str) {
    let declaration = declaration(name);
    bytes[offset..offset + declaration.len()].copy_from_slice(&declaration);
}

/// The in-context support of a face reference in a file of `swVersion` 9000: the u16 gap, the
/// two-sentinel face form of the handle block, twelve zero bytes, the face's box and a count of no
/// bodies.
pub(crate) fn face_support_9000() -> Vec<u8> {
    let mut bytes = vec![0, 0];
    bytes.extend([0; 4]);
    bytes.extend(0x65_u32.to_le_bytes());
    bytes.extend([0; 12]);
    bytes.extend([0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff]);
    bytes.extend([0; 4]);
    bytes.extend(9000_u32.to_le_bytes());
    bytes.extend([0; 12]);
    for value in [-1.0_f64, 1.0, 1.0, -1.0] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend(0_u32.to_le_bytes());
    bytes
}

fn tag(index: u16) -> [u8; 2] {
    (0x8000 | index).to_le_bytes()
}

/// The name object and named-object header of a parameter object, through the
/// u16 `0` that precedes its value.
pub(crate) fn parameter_prefix() -> Vec<u8> {
    let mut body = vec![0x04, 0x80, 0xff, 0xfe, 0xff, 0x01, b'A', 0x00];
    body.extend_from_slice(&[0; 4]);
    body.extend_from_slice(&[0, 0, 0, 0x40]);
    body.extend_from_slice(&[0xff; 4]);
    body.extend_from_slice(&[0; 4]);
    body.extend_from_slice(&[0xff, 0xfe, 0xff, 0x00]);
    body.extend_from_slice(&[0, 0]);
    body
}

/// The 35-byte trailer of a driving scalar with no tolerance and no
/// operands: a zero byte, a null tolerance pointer and the object identifier
/// `1`, then the operand count `0` and the role `0` (§2.3).
pub(crate) fn parameter_trailer() -> [u8; 35] {
    let mut trailer = [0u8; 35];
    trailer[3..7].copy_from_slice(&1_u32.to_le_bytes());
    trailer
}

/// A real parameter object body: the prefix, the f64 value, the trailer.
pub(crate) fn real_parameter_body(value: [u8; 8]) -> Vec<u8> {
    let mut body = parameter_prefix();
    body.extend_from_slice(&value);
    body.extend_from_slice(&parameter_trailer());
    body
}

/// An integer parameter object body: the prefix, the u32 value, the trailer.
pub(crate) fn integer_parameter_body(value: u32) -> Vec<u8> {
    let mut body = parameter_prefix();
    body.extend_from_slice(&value.to_le_bytes());
    body.extend_from_slice(&parameter_trailer());
    body
}

/// A `moDimTolerance_c` body (§2.3) with empty strings.
fn tolerance_body() -> Vec<u8> {
    let mut body = 1_u32.to_le_bytes().to_vec();
    body.extend_from_slice(&[0; 4]);
    for limit in [-0.000_1_f64, 0.000_1] {
        body.extend_from_slice(&limit.to_le_bytes());
    }
    body.push(1);
    body.extend_from_slice(&[0; 24]);
    body.extend(cstring(""));
    body.extend(cstring(""));
    body.push(0);
    body.extend_from_slice(&1_u32.to_le_bytes());
    body.push(1);
    body.extend_from_slice(&[0; 24 + 6]);
    for _ in 0..3 {
        body.extend(cstring(""));
    }
    body.extend_from_slice(&[0; 4]);
    body
}

/// The bytes after a parameter's value (§2.3): a zero byte, the tolerance
/// pointer (a `moDimTolerance_c` declared in place, or null), the object
/// identifier `id`, then the operand count `0` at identifier +24 and the role
/// `0` at identifier +26, 32 bytes from the identifier.
fn parameter_tail(id: u32, toleranced: bool) -> Vec<u8> {
    let mut tail = vec![0];
    if toleranced {
        tail.extend(declaration("moDimTolerance_c"));
        tail.extend(tolerance_body());
    } else {
        tail.extend_from_slice(&[0, 0]);
    }
    tail.extend_from_slice(&id.to_le_bytes());
    tail.extend_from_slice(&[0; 28]);
    tail
}

/// A `Config-0-ResolvedFeatures` payload for [`config_object_stream`]: a
/// `moIntegerParameter_c`, declared in place, whose identifier is `integer`,
/// and a `moLengthParameter_c` with a tolerance, whose identifier is
/// `toleranced`.
pub(crate) fn toleranced_and_integer_parameters_stream(integer: u32, toleranced: u32) -> Vec<u8> {
    let mut stream = CONFIGURATION_MAP_COUNT.to_le_bytes().to_vec();
    stream.extend_from_slice(&[0, 0]);
    stream.extend(declaration("moIntegerParameter_c"));
    stream.extend(parameter_prefix());
    stream.extend_from_slice(&7_u32.to_le_bytes());
    stream.extend(parameter_tail(integer, false));
    stream.extend_from_slice(&tag(7));
    stream.extend(parameter_prefix());
    stream.extend_from_slice(&PARAMETER_VALUE.to_le_bytes());
    stream.extend(parameter_tail(toleranced, true));
    stream
}

/// `moPart_c` and `moNodeName_c` declared, then one more name object whose
/// tag names `name_index`.
pub(crate) fn part_named_at(name_index: u16) -> Vec<u8> {
    let mut stream = declaration("moPart_c");
    stream.extend_from_slice(&[0, 0]);
    stream.extend(declaration("moNodeName_c"));
    stream.extend_from_slice(&[0xff, 0xfe, 0xff, 0x01, b'A', 0]);
    stream.extend_from_slice(&tag(name_index));
    stream.extend_from_slice(&[0xff, 0xfe, 0xff, 0x01, b'B', 0]);
    stream
}

/// `Contents/Config-0`: `moPart_c` and `moNodeName_c` take indices 2 and 4,
/// one name object takes 6, and `moLengthParameter_c` takes 7, so the map ends
/// at 9.
pub(crate) fn config_object_stream() -> Vec<u8> {
    config_object_stream_declaring("moLengthParameter_c")
}

/// [`config_object_stream`] with `class` in place of `moLengthParameter_c`
/// at index 7.
pub(crate) fn config_object_stream_declaring(class: &str) -> Vec<u8> {
    // The walk reads the `swVersion` fallback from offset 22.
    let mut stream = vec![0; 22];
    stream.extend_from_slice(&17_000_u32.to_le_bytes());
    stream.extend(part_named_at(4));
    stream.extend(declaration(class));
    stream
}

/// [`config_object_stream_declaring`] with one further declaration, so the
/// class-index scan of the stream ends above the map count its
/// `ResolvedFeatures` stream states.
pub(crate) fn config_object_stream_ending_early(class: &str) -> Vec<u8> {
    let mut stream = config_object_stream_declaring(class);
    stream.extend(declaration("moDimTolerance_c"));
    stream
}

/// A `Config-0-ResolvedFeatures` payload for [`config_object_stream_declaring`]
/// with `moPMarkRecord_c`: the map count, a u16, and a `moBaseBody_c` named
/// `feature` (its `moNodeName_c` header at class index 4) that holds one
/// record in its flag-1 form naming `mark`.
pub(crate) fn held_mark_record_stream(mark: u32, feature: &str) -> Vec<u8> {
    mark_record_stream(mark, feature, &tag(7))
}

/// [`held_mark_record_stream`] whose record the stream declares in place, so
/// the configuration's class map names the class at no index.
pub(crate) fn declared_held_mark_record_stream(mark: u32, feature: &str) -> Vec<u8> {
    mark_record_stream(mark, feature, &declaration("moPMarkRecord_c"))
}

fn mark_record_stream(mark: u32, feature: &str, opening: &[u8]) -> Vec<u8> {
    let mut stream = CONFIGURATION_MAP_COUNT.to_le_bytes().to_vec();
    stream.extend_from_slice(&[0, 0]);
    stream.extend(declaration("moBaseBody_c"));
    stream.extend_from_slice(&tag(4));
    stream.extend(cstring(feature));
    stream.extend_from_slice(&[0; 8]);
    stream.extend_from_slice(&42_u32.to_le_bytes());
    stream.extend_from_slice(&[0; 4]);
    stream.extend(cstring(""));
    stream.extend_from_slice(&[0; 8 + 12 + 35]);
    stream.extend(cstring(""));
    stream.extend_from_slice(&[0x00, 0xff, 0xff, 0x00, 0x00]);
    stream.extend_from_slice(&[0; 49]);
    stream.extend_from_slice(&[0x02, 0x00]);
    stream.extend_from_slice(&[0; 8 + 4]);
    stream.extend_from_slice(&[0; 32]);
    stream.extend_from_slice(&[0x01, 0x00]);
    stream.extend_from_slice(opening);
    for word in [mark, 1, 0] {
        stream.extend_from_slice(&word.to_le_bytes());
    }
    stream.extend_from_slice(&[0; 8]);
    for word in [20_u32, 0, 20] {
        stream.extend_from_slice(&word.to_le_bytes());
    }
    stream.extend_from_slice(&[0; 16]);
    stream
}

/// The `Config-0-ResolvedFeatures` payload: the map count, a u16, and one
/// `moLengthParameter_c` object whose value is [`PARAMETER_VALUE`].
pub(crate) fn resolved_features_stream() -> Vec<u8> {
    let mut stream = CONFIGURATION_MAP_COUNT.to_le_bytes().to_vec();
    stream.extend_from_slice(&[0, 0]);
    stream.extend_from_slice(&tag(7));
    stream.extend(real_parameter_body(PARAMETER_VALUE.to_le_bytes()));
    stream
}

/// The same payload with an unknown inline class after the parameter object,
/// which stops the walk.
pub(crate) fn stopped_resolved_features_stream() -> Vec<u8> {
    let mut stream = resolved_features_stream();
    stream.extend_from_slice(&[0xff, 0xff, 0, 0]);
    stream.extend_from_slice(&3_u16.to_le_bytes());
    stream.extend_from_slice(b"xyz");
    stream
}

/// A part whose `Config-0` stream is [`config_object_stream`] and whose
/// `Config-0-ResolvedFeatures` stream is `resolved`.
pub(crate) fn sldprt_with_resolved_features(resolved: &[u8]) -> Vec<u8> {
    let mut file = outer_header();
    file.extend_from_slice(&make_block(
        0x20,
        "Contents/Config-0",
        &config_object_stream(),
    ));
    file.extend_from_slice(&make_block(
        0x21,
        "Contents/Config-0-ResolvedFeatures",
        resolved,
    ));
    file
}

/// A part with [`config_object_stream`] and the `Config-0-ResolvedFeatures`
/// stream `resolved`. With `version`, its envelope declares that `swVersion`;
/// without one, the file states no `swVersion`.
pub(crate) fn sldprt_with_version(resolved: &[u8], version: Option<u32>) -> Vec<u8> {
    let mut config = config_object_stream();
    let mut file = outer_header();
    if let Some(version) = version {
        file.extend_from_slice(&make_block(
            0x43,
            "Contents/SolidWorks",
            format!("<swSolidWorks swVersion=\"{version}\"/>").as_bytes(),
        ));
    } else {
        // No `swVersion` fallback in the configuration stream either.
        config[22..26].fill(0);
    }
    file.extend_from_slice(&make_block(0x20, "Contents/Config-0", &config));
    file.extend_from_slice(&make_block(
        0x21,
        "Contents/Config-0-ResolvedFeatures",
        resolved,
    ));
    file
}

/// A part whose `Config-0` stream also declares a sketch and a sketch
/// entity class, so it holds a config-objects lane beside the
/// `Config-0-ResolvedFeatures` lane.
pub(crate) fn sldprt_with_sketch_config_objects() -> Vec<u8> {
    let mut config = config_object_stream_declaring("sgSketch");
    config.extend(declaration("sgPointHandle"));
    let mut file = outer_header();
    file.extend_from_slice(&make_block(0x20, "Contents/Config-0", &config));
    file.extend_from_slice(&make_block(
        0x21,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_features_stream(),
    ));
    file
}

/// A part whose `Config-0` class map types its lane scalar's archive class.
pub(crate) fn sldprt_with_archive_parameter() -> Vec<u8> {
    sldprt_with_resolved_features(&resolved_features_stream())
}

/// A part whose archive walk stops at an unknown inline class.
pub(crate) fn sldprt_with_stopped_archive_walk() -> Vec<u8> {
    sldprt_with_resolved_features(&stopped_resolved_features_stream())
}

/// How a compound-file stream writes one parameter object: after a class
/// declared in place, or after the tag of a map index.
#[derive(Clone, Copy)]
pub(crate) enum Written {
    Declared(&'static str),
    Tagged(u16),
}

/// A `Config-0-ResolvedFeatures` stream that opens as in a compound-file
/// part, a u16 and then the first object, and holds `objects`: each written
/// as given, with an integer parameter body when its flag is set and a real
/// parameter body otherwise.
pub(crate) fn compound_parameters(objects: &[(Written, bool)]) -> Vec<u8> {
    let mut stream = vec![0, 0];
    for (written, integer) in objects {
        match written {
            Written::Declared(class) => stream.extend(declaration(class)),
            Written::Tagged(index) => stream.extend_from_slice(&tag(*index)),
        }
        if *integer {
            stream.extend(integer_parameter_body(7));
        } else {
            stream.extend(real_parameter_body(PARAMETER_VALUE.to_le_bytes()));
        }
    }
    stream
}

/// The class name of the named-object name node.
pub(crate) const NODE_NAME: &str = "moNodeName_c";

/// A `moNodeName_c` body: the framed UTF-16 name `A`.
pub(crate) fn name_body() -> Vec<u8> {
    vec![0xff, 0xfe, 0xff, 0x01, b'A', 0x00]
}

/// An inline class declaration of schema 0.
pub(crate) fn inline_declaration(name: &str) -> Vec<u8> {
    declaration_with(name, 0, &[])
}

/// Runs `read` on a reader at the start of `bytes`, a file of `version`, with an
/// empty class map.
pub(crate) fn read_with<T>(
    bytes: &[u8],
    version: Option<u32>,
    read: impl FnOnce(&mut Reader<'_>) -> T,
) -> T {
    read_with_classes(bytes, HashMap::new(), 0, version, read)
}

/// What `read` returns for `body`, which it reads to its end. The file states no
/// version.
#[track_caller]
pub(crate) fn read_whole<T>(body: &[u8], read: impl FnOnce(&mut Reader<'_>) -> T) -> T {
    let (value, end) = read_with(body, None, |reader| (read(reader), reader.p));
    assert_eq!(end, body.len());
    value
}

/// [`read_with`] with the class map `known` and the map counter at `counter`.
pub(crate) fn read_with_classes<T>(
    bytes: &[u8],
    known: HashMap<u32, Arc<str>>,
    counter: u32,
    version: Option<u32>,
    read: impl FnOnce(&mut Reader<'_>) -> T,
) -> T {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, known, counter, version);
    read(&mut reader)
}

/// A reader at the start of `bytes` with an empty class map and no version.
pub(crate) fn reader_over<'a>(
    ctx: &'a cadmpeg_core::decode::DecodeContext<'a>,
    bytes: &'a [u8],
) -> crate::carchive::reader::Reader<'a> {
    crate::carchive::reader::Reader::new(ctx, bytes, 0, std::collections::HashMap::new(), 0, None)
}

/// A compressed body (spec §2.3) of `payload`, packed at `level`: a zero byte, u32 `a` = `b` + 5,
/// a zero byte, u32 `b`, `tag`, the length of `payload`, the length of the stream, the stream and
/// `trailing` zero bytes. `b` counts the bytes from `tag` to the end.
pub(crate) fn compressed_body(
    payload: &[u8],
    level: flate2::Compression,
    tag: [u8; 16],
    trailing: usize,
) -> Vec<u8> {
    use std::io::Write;
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), level);
    encoder.write_all(payload).expect("encode");
    let compressed = encoder.finish().expect("finish");
    let b = 24 + compressed.len() + trailing;
    let mut body = vec![0];
    put_u32(&mut body, u32::try_from(b + 5).expect("a fits u32"));
    body.push(0);
    put_u32(&mut body, u32::try_from(b).expect("b fits u32"));
    body.extend_from_slice(&tag);
    put_u32(
        &mut body,
        u32::try_from(payload.len()).expect("payload fits u32"),
    );
    put_u32(
        &mut body,
        u32::try_from(compressed.len()).expect("cl fits u32"),
    );
    body.extend_from_slice(&compressed);
    body.resize(body.len() + trailing, 0);
    body
}

/// Appends a little-endian u32.
pub(crate) fn put_u32(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

/// Appends little-endian f64 values.
pub(crate) fn put_f64s(bytes: &mut Vec<u8>, values: &[f64]) {
    for value in values {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
}

/// Appends an empty `CString`.
pub(crate) fn put_empty_cstring(bytes: &mut Vec<u8>) {
    bytes.extend_from_slice(&[0xff, 0xfe, 0xff, 0]);
}

/// Bytes after a named feature object that a read of the object must not
/// consume.
pub(crate) const AFTER_NAMED_OBJECT: [u8; 4] = [0xaa; 4];

/// A named feature object with no children (§2.3): the name object `A`
/// (the class tag `0x8001`), the named-object header with its closing empty
/// `CString` when `header_string`, the feature-object block, and a block tail
/// that holds the u32 at +60 when `tail_u32_60`, then
/// [`AFTER_NAMED_OBJECT`].
pub(crate) fn named_feature_object(header_string: bool, tail_u32_60: bool) -> Vec<u8> {
    let mut bytes = vec![0x01, 0x80, 0xff, 0xfe, 0xff, 0x01, b'A', 0x00];
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&[0; 2]);
    bytes.extend_from_slice(&[0, 0x40]);
    bytes.extend_from_slice(&77_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    if header_string {
        bytes.extend_from_slice(&[0xff, 0xfe, 0xff, 0x00]);
    }
    bytes.extend_from_slice(&[0; 8]);
    bytes.extend_from_slice(&[0; 12]);
    bytes.extend_from_slice(&[0; 35]);
    bytes.extend_from_slice(&[0xff, 0xfe, 0xff, 0x00]);
    bytes.extend_from_slice(&[0, 0xff, 0xff, 0, 0, 1]);
    bytes.extend_from_slice(&[0xff; 8]);
    bytes.extend_from_slice(&[0, 0, 0x80, 0xbf]);
    bytes.extend_from_slice(&[0; 24]);
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&[0; 8]);
    bytes.extend_from_slice(&[2, 0]);
    bytes.extend_from_slice(&[0; 4]);
    if tail_u32_60 {
        bytes.extend_from_slice(&[0; 4]);
    }
    bytes.extend_from_slice(&AFTER_NAMED_OBJECT);
    bytes
}

pub(crate) fn compact_mirror_plane_tail() -> Vec<u8> {
    let mut bytes = 0_u16.to_le_bytes().to_vec();
    bytes.extend(2_u32.to_le_bytes());
    bytes.extend(1_u16.to_le_bytes());
    bytes.extend(0_u16.to_le_bytes());
    bytes.extend(71_u32.to_le_bytes());
    bytes.extend([0; 16]);
    for _ in 0..2 {
        bytes.extend((-12345_i32).to_le_bytes());
    }
    bytes.extend([0; 16]);
    for value in [-2.0_f64, 2.0, -3.0, 3.0, 0.25, 0.5, 0.75, 0.0, 0.0, 1.0] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.push(1);
    for value in [
        1.0_f64, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.25, 0.5, 0.75, 1.0,
    ] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend([0; 21]);
    bytes
}

pub(crate) fn compact_mirror_plane_component() -> Vec<u8> {
    let mut bytes = declaration("moUnitComponent_c");
    bytes.extend(2_u16.to_le_bytes());
    bytes.extend([0; 41]);
    bytes.extend(101_u32.to_le_bytes());
    bytes.extend(303_u32.to_le_bytes());
    bytes.extend(compact_mirror_plane_tail());
    bytes
}

pub(crate) fn chooser_with_unheld_reference() -> Vec<u8> {
    use crate::layout::identity_reference_header as header;
    let mut body = vec![0; header::LEN];
    body[header::FORM..header::FORM + 4].copy_from_slice(&header::FORM_VALUE.to_le_bytes());
    body[header::MARKER..header::MARKER + header::MARKER_VALUE.len()]
        .copy_from_slice(&header::MARKER_VALUE);
    let mut bytes = 1_u16.to_le_bytes().to_vec();
    bytes.extend((0x8000_u16 | 0x012c).to_le_bytes());
    bytes.extend(body);
    bytes.extend([0; 8]);
    bytes.extend([0, 0, 1, 0]);
    bytes
}

/// `zeros` zero bytes, the turn block with `reverse` at +2 and `word` at +5,
/// and a declared `suObList`.
pub(crate) fn revolve_mark(zeros: usize, reverse: u8, word: u32) -> Vec<u8> {
    let mut bytes = vec![0; zeros];
    bytes.extend([0, 0, reverse, 0, 0]);
    bytes.extend(word.to_le_bytes());
    bytes.extend(declaration("suObList"));
    bytes.extend([0, 0]);
    bytes
}

/// A handle block's version `version`, twenty zero bytes, the seven f64 of an
/// axis tail (a value, a point and a direction) and its zero byte, with the
/// offset of the first f64.
pub(crate) fn axis_tail(version: u32) -> (Vec<u8>, usize) {
    let mut bytes = version.to_le_bytes().to_vec();
    bytes.extend([0; 20]);
    let start = bytes.len();
    for value in [0.005, 0.0375, 0.0025, 0.0, 0.0, -1.0, 0.0] {
        bytes.extend(f64::to_le_bytes(value));
    }
    bytes.push(0);
    bytes.extend([0xaa; 4]);
    (bytes, start)
}

pub(crate) fn counted_profile_chains(count: u32, actual: usize) -> Vec<u8> {
    let mut bytes = count.to_le_bytes().to_vec();
    bytes.extend(count.to_le_bytes());
    for index in 0..actual {
        if index == 0 {
            bytes.extend(declaration("moSketchChain_c"));
        } else {
            bytes.extend(0x8000_u16.to_le_bytes());
        }
        bytes.extend([0; 2 + 2 + 6 * 4]);
        bytes.extend([0xff, 0xfe, 0xff, 0]);
        bytes.extend([0; 2 + 4 + 20]);
    }
    bytes.extend(3_u32.to_le_bytes());
    bytes.push(1);
    bytes.extend([0; 4 + 2 + 4]);
    bytes.extend(100_000_u32.to_le_bytes());
    bytes.extend([0; 2 + 2 + 2]);
    bytes
}

/// A `moContextChainComponent_c` body of a file below `swVersion` 11000 that holds its referenced
/// entity in place: u16 `2`, null pointers, u16 `0`, the word `word`, u32 `1`, a zero flag word, the
/// identifier twice, a version, the 25-byte lead with `flag` after its u32 `1` and four zero bytes,
/// and the bytes of `entity`.
pub(crate) fn old_context_component(word: u16, flag: u32, entity: &[u8]) -> Vec<u8> {
    let mut bytes = 2_u16.to_le_bytes().to_vec();
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&word.to_le_bytes());
    for value in [1, 0, 101, 101, 10_000, 0, 1, 0, flag] {
        put_u32(&mut bytes, value);
    }
    bytes.extend_from_slice(&[0; 9]);
    bytes.extend_from_slice(entity);
    bytes
}

/// Reads the object at the start of `bytes` with `read` as a file of
/// `version`, with `moNodeName_c` at class index 1; returns the result and
/// the offset the read ended at.
pub(crate) fn read_object(
    bytes: &[u8],
    version: Option<u32>,
    read: impl FnOnce(&mut Reader<'_>) -> Result<V, Stop>,
) -> (Result<V, Stop>, usize) {
    let known = HashMap::from([(1, Arc::<str>::from("moNodeName_c"))]);
    read_with_classes(bytes, known, 2, version, |reader| {
        let result = read(reader);
        (result, reader.p)
    })
}

/// The class map with `moNodeName_c` at index 4 and a display class at index 6.
fn display_known() -> HashMap<u32, Arc<str>> {
    HashMap::from([
        (4, Arc::from("moNodeName_c")),
        (6, Arc::from("moDisplayRadialDim_c")),
    ])
}

/// Runs `read` on a reader over `bytes` that holds a display class, at the depth of a display object inside a bend.
pub(crate) fn with_display_reader<T>(bytes: &[u8], read: impl FnOnce(&mut Reader<'_>) -> T) -> T {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, display_known(), 0, None);
    reader.depth = 2;
    read(&mut reader)
}

/// A display object of the flange: its class tag, the lead (sixteen zero bytes and the marks), the rest of the 151
/// bytes before the identifier count, a count of `0`, 261 bytes, an empty `CString`, 132 bytes and two null pointers.
pub(crate) fn flange_display() -> Vec<u8> {
    let mut bytes = vec![0x06, 0x80];
    let mut head = vec![0_u8; 151];
    head[16..25].copy_from_slice(&[0xff, 0xff, 0, 0, 3, 0xff, 0xff, 0xff, 0xff]);
    bytes.extend(head);
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend([0; 261]);
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    bytes.extend([0; 132]);
    bytes.extend([0; 4]);
    bytes
}

/// The body of a favourite handle up to the block that precedes its flag word, `block` bytes long: 206 bytes, four
/// empty `CString` values, 92 bytes, two empty values, 12 bytes and an empty value.
pub(crate) fn favourite_handle_head(block: usize) -> Vec<u8> {
    let empty = [0xff, 0xfe, 0xff, 0x00];
    let mut bytes = vec![0_u8; 206];
    for _ in 0..4 {
        bytes.extend(empty);
    }
    bytes.extend([0; 92]);
    bytes.extend(empty);
    bytes.extend(empty);
    bytes.extend([0; 12]);
    bytes.extend(empty);
    bytes.extend(vec![0_u8; block]);
    bytes
}

/// The position after the favourite handle `bytes` of a file of `version`, read with a sketch open when `in_sketch`.
pub(crate) fn favourite_handle_end_in(
    bytes: &[u8],
    version: u32,
    in_sketch: bool,
) -> Result<usize, Stop> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, display_known(), 0, Some(version));
    reader.depth = 3;
    if in_sketch {
        reader.open.push((Arc::from("sgSketch"), 0));
    }
    favhandle(&mut reader).map(|_| reader.p)
}

pub(crate) fn macro_feature_depth_stream() -> Vec<u8> {
    let mut bytes = CONFIGURATION_MAP_COUNT.to_le_bytes().to_vec();
    bytes.extend([0, 0]);
    bytes.extend(tag(7));
    let mut head = named_feature_object(false, true);
    head.truncate(head.len() - AFTER_NAMED_OBJECT.len());
    head[..2].copy_from_slice(&tag(4));
    bytes.extend(head);
    bytes.extend([0; 4]);
    bytes.extend([0; 60]);
    for _ in 0..12 {
        put_empty_cstring(&mut bytes);
    }
    bytes.extend([0; 4 + 9 * 8 + 4 + 4 + 3 * 8 + 8]);
    for stride in [24, 12] {
        put_u32(&mut bytes, 1);
        put_u32(&mut bytes, 1);
        put_u32(&mut bytes, 3);
        bytes.extend(vec![0; stride]);
    }
    put_u32(&mut bytes, 1);
    bytes.extend(cstring("icon"));
    bytes.extend([0; 6]);
    bytes.extend(1_u16.to_le_bytes());
    bytes.extend(inline_declaration("moFavoriteFolder_c"));
    bytes.extend(tag(4));
    bytes.extend(name_body());
    bytes.extend(tag(4));
    bytes.extend(name_body());
    bytes
}
