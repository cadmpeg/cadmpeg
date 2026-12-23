// SPDX-License-Identifier: Apache-2.0

use super::{
    asset, cut_links, float, floats, identifier, point32, quoted, real, real32, Constant, Emitter,
    Integers, Names, Reals, FLOATS, POINTS,
};

#[test]
fn reals_read_back_to_their_value() {
    for value in [
        0.0,
        -0.0,
        1.0,
        0.1,
        1.0 / 3.0,
        1e-300,
        6.02e23,
        -2.5e-7,
        123_456.789,
    ] {
        let text = real(value);
        assert_eq!(
            text.parse::<f64>().unwrap().to_bits(),
            value.to_bits(),
            "{text}"
        );
    }
    assert_eq!(real(f64::INFINITY), "inf");
    assert_eq!(real(f64::NEG_INFINITY), "-inf");
    assert_eq!(real(f64::NAN), "nan");
    assert_eq!(real32(f32::INFINITY), "inf");
    assert_eq!(float(f64::NEG_INFINITY), "-inf");
    assert_eq!(float(0.1), "0.1");
    assert_eq!(real32(0.1), "0.1");
    assert_eq!(real32(1e-7), "1e-7");
}

#[test]
fn strings_escape_quotes_backslashes_and_controls() {
    assert_eq!(quoted("a\"b\\c\nd\u{1}"), "\"a\\\"b\\\\c\\nd\\x01\"");
}

#[test]
fn asset_paths_choose_their_delimiter() {
    assert_eq!(asset("a.usd"), "@a.usd@");
    assert_eq!(asset("a@b.usd"), "@@@a@b.usd@@@");
}

#[test]
fn names_are_identifiers_and_unique() {
    assert_eq!(identifier("Part 1"), "Part_1");
    assert_eq!(identifier("1st"), "_1st");
    assert_eq!(identifier(""), "_");
    let mut names = Names::default();
    names.reserve("Body");
    assert_eq!(names.unique("Body"), "Body_1");
    assert_eq!(names.unique("Body"), "Body_2");
}

#[test]
fn a_suffix_taken_between_calls_is_skipped() {
    let mut names = Names::default();
    assert_eq!(names.unique("Body"), "Body");
    assert_eq!(names.unique("Body_2"), "Body_2");
    assert_eq!(names.unique("Body"), "Body_1");
    assert_eq!(names.unique("Body"), "Body_3");
    names.reserve("Body_4");
    assert_eq!(names.unique("Body"), "Body_5");
    assert_eq!(names.unique("Body_1"), "Body_1_1");
}

#[test]
fn long_arrays_wrap() {
    let mut emitter = Emitter::default();
    let items: Vec<String> = (0..10).map(|item| item.to_string()).collect();
    emitter.array("int[] a", &items, "");
    assert_eq!(
        emitter.finish().text,
        "int[] a = [\n    0, 1, 2, 3, 4, 5, 6, 7,\n    8, 9\n]\n"
    );
}

/// A named prim one of whose points is past the binary32 range is left out
/// with its child prims and its path recorded; its siblings stay. An
/// attribute whose value is past the binary32 range is left out and its
/// prim stays.
#[test]
fn a_prim_with_a_point_past_the_binary32_range_is_left_out() {
    let prim = |emitter: &mut Emitter, name: &str, line: &str| {
        emitter.name_next(name);
        emitter.line(&format!("def Xform {}", quoted(name)));
        emitter.open();
        emitter.line(line);
    };
    let mut emitter = Emitter::default();
    prim(&mut emitter, "A", "double a = 1");
    prim(
        &mut emitter,
        "B",
        &format!("point3f[] points = [{}]", point32(&[1e300, 0.0, 0.0])),
    );
    prim(&mut emitter, "Inner", "double i = 2");
    emitter.line(&format!("float j = {}", float(1e39)));
    emitter.close();
    emitter.close();
    prim(&mut emitter, "C", &format!("double c = {}", real(1.0)));
    emitter.line(&format!("float k = {} (", float(-1e39)));
    emitter.line("    doc = \"k\"");
    emitter.line(")");
    emitter.line(&format!("color3f l = {}", floats(&[1.0, 0.5, 0.25])));
    emitter.close();
    emitter.close();
    emitter.line(&format!("float d = {}", float(f64::MAX)));
    let finished = emitter.finish();
    assert_eq!(
        finished.text,
        "def Xform \"A\"\n{\n    double a = 1\n    def Xform \"C\"\n    {\n        double c = 1\n        color3f l = (1, 0.5, 0.25)\n    }\n}\n"
    );
    assert_eq!(finished.prims, ["/A/B"]);
    assert_eq!(finished.values, ["/A/C.k", "d"]);
}

/// A point that binary32 rounds is counted in its prim, and the count goes
/// with the prim when the prim is left out.
#[test]
fn rounded_points_are_counted_with_their_prim() {
    let mut emitter = Emitter::default();
    for (name, x) in [("Kept", 0.1), ("Gone", 1e300)] {
        emitter.name_next(name);
        emitter.line(&format!("def Mesh {}", quoted(name)));
        emitter.open();
        emitter.rounded_point();
        emitter.line(&format!("point3f[] points = [{}]", point32(&[x, 0.0, 0.0])));
        emitter.close();
    }
    let finished = emitter.finish();
    assert_eq!(finished.rounded, 1);
    assert_eq!(finished.prims, ["/Gone"]);
}

/// A link to a prim left out loses that target; a joint that names one is
/// left out, and so are the links that name the joint.
#[test]
fn links_to_a_prim_left_out_are_cut() {
    let text = "def Xform \"Rig\"\n{\n    def Mesh \"Base\"\n    {\n    }\n    \
                def PhysicsRevoluteJoint \"Hinge\"\n    {\n        \
                rel physics:body0 = </Rig/Base>\n        rel physics:body1 = </Rig/Arm>\n    }\n    \
                def Xform \"User\"\n    {\n        \
                rel a = [</Rig/Base>, </Rig/Arm/Child>]\n        \
                rel b = </Rig/Hinge> (\n            doc = \"b\"\n        )\n        \
                float c.connect = </Rig/Arm.outputs:x>\n        \
                string d = \"</Rig/Arm>\"\n    }\n}\n";
    let cut = cut_links(text.to_owned(), &["/Rig/Arm".to_owned()]);
    assert_eq!(
        cut.text,
        "def Xform \"Rig\"\n{\n    def Mesh \"Base\"\n    {\n    }\n    \
         def Xform \"User\"\n    {\n        rel a = [</Rig/Base>]\n        \
         string d = \"</Rig/Arm>\"\n    }\n}\n"
    );
    assert_eq!(cut.needing, ["/Rig/Hinge"]);
    assert_eq!(
        cut.links,
        [
            "/Rig/User.a </Rig/Arm/Child>",
            "/Rig/User.b </Rig/Hinge>",
            "/Rig/User.c.connect </Rig/Arm.outputs:x>",
        ]
    );
}

/// A prim whose references or inherits reach a prim left out needs it: it
/// is left out with its child prims, and so is a prim that composes it. A
/// binding to it loses its target, and a prim that composes a kept prim
/// stays.
#[test]
fn a_prim_composing_a_prim_left_out_is_left_out() {
    let text = "def Scope \"Prototypes\"\n{\n    def Mesh \"Kept\"\n    {\n    }\n}\n\
                def Xform \"Occurrence\" (\n    prepend references = </Prototypes/Gone>\n)\n\
                {\n    def Xform \"Child\"\n    {\n    }\n}\n\
                def Xform \"Inheritor\" (\n    inherits = </Occurrence>\n)\n{\n}\n\
                def Xform \"Other\" (\n    prepend references = </Prototypes/Kept>\n)\n{\n}\n\
                def Xform \"Binder\"\n{\n    rel material:binding = </Occurrence/Child>\n}\n";
    let cut = cut_links(text.to_owned(), &["/Prototypes/Gone".to_owned()]);
    assert_eq!(
        cut.text,
        "def Scope \"Prototypes\"\n{\n    def Mesh \"Kept\"\n    {\n    }\n}\n\
         def Xform \"Other\" (\n    prepend references = </Prototypes/Kept>\n)\n{\n}\n\
         def Xform \"Binder\"\n{\n}\n"
    );
    assert_eq!(cut.needing, ["/Occurrence", "/Inheritor"]);
    assert_eq!(cut.links, ["/Binder.material:binding </Occurrence/Child>"]);
}

/// A cut prim is named once, at its outermost cut ancestor, in text order.
#[test]
fn needing_prims_are_named_at_their_outermost_cut_prim() {
    let text = "def Xform \"A\" (\n    inherits = </B>\n)\n{\n}\n\
                def Xform \"B\" (\n    inherits = </C/Child>\n)\n{\n}\n\
                def Xform \"C\" (\n    inherits = </Gone>\n)\n{\n    \
                def Xform \"Child\" (\n        inherits = </Gone>\n    )\n    {\n    }\n}\n\
                def Xform \"D\" (\n    inherits = </C>\n)\n{\n}\n\
                def Xform \"E\" (\n    inherits = </Gone-by>\n)\n{\n}\n";
    let cut = cut_links(text.to_owned(), &["/Gone".to_owned()]);
    assert_eq!(cut.needing, ["/A", "/B", "/C", "/D"]);
    assert_eq!(
        cut.text,
        "def Xform \"E\" (\n    inherits = </Gone-by>\n)\n{\n}\n"
    );
}

/// With no prim left out, every link, joint and composition arc stays.
#[test]
fn with_no_prim_left_out_the_text_stays() {
    let text = "def Xform \"Rig\"\n{\n    def PhysicsRevoluteJoint \"Hinge\"\n    {\n        \
                rel physics:body0 = </Rig/Base>\n    }\n}\n\
                def Xform \"Occurrence\" (\n    prepend references = </Rig>\n)\n{\n}\n";
    let cut = cut_links(text.to_owned(), &[]);
    assert_eq!(cut.text, text);
    assert!(cut.needing.is_empty());
    assert!(cut.links.is_empty());
}

#[test]
fn numeric_chunks_keep_line_breaks_separators_and_order() {
    let count = super::FORMAT_WINDOW * super::VALUES_PER_CHUNK;
    let items: Vec<u32> = (0..=u32::try_from(count).unwrap()).collect();
    let texts: Vec<_> = items.iter().map(u32::to_string).collect();
    for end in [count, count + 1] {
        let mut expected = Emitter::default();
        let mut actual = Emitter::default();
        expected.array("int[] indices", &texts[..end], " (");
        actual.values("int[] indices", &items[..end], " (", &super::Integers);
        assert_eq!(actual.finish().text, expected.finish().text);
    }
}

#[test]
fn a_point_past_range_in_a_later_chunk_removes_its_prim() {
    let mut points = vec![[0.0; 3]; super::FORMAT_WINDOW * super::VALUES_PER_CHUNK];
    points[super::VALUES_PER_CHUNK][2] = f64::MAX;
    let mut emitter = Emitter::default();
    emitter.name_next("Mesh");
    emitter.line("def Mesh \"Mesh\"");
    emitter.open();
    emitter.values("point3f[] points", &points, "", &super::POINTS);
    emitter.close();
    let finished = emitter.finish();
    assert!(finished.text.is_empty());
    assert_eq!(finished.prims, ["/Mesh"]);
}

/// Writes one prim whose attributes hold `reals` under each format.
fn formats(emitter: &mut Emitter, reals: &[f64]) {
    let triples: Vec<[f64; 3]> = reals
        .chunks_exact(3)
        .map(|chunk| [chunk[0], chunk[1], chunk[2]])
        .collect();
    let integers: Vec<u32> = reals
        .iter()
        .map(|value| u32::try_from(value.to_bits() % (1 << 31)).unwrap())
        .collect();
    let pairs: Vec<[u32; 2]> = integers
        .chunks_exact(2)
        .map(|chunk| [chunk[0], chunk[1]])
        .collect();
    emitter.line("#usda 1.0");
    emitter.line("def Xform \"A\"");
    emitter.open();
    emitter.values("double[] reals", reals, "", &Reals);
    emitter.values("double3[] tuples", &triples, "", &Reals);
    emitter.values("point3f[] points", &triples, "", &POINTS);
    emitter.values("normal3f[] normals", &triples, " (", &FLOATS);
    emitter.line("    interpolation = \"vertex\"");
    emitter.line(")");
    emitter.values("uint[] integers", &integers, "", &Integers);
    emitter.values("int2[] pairs", &pairs, "", &Integers);
    emitter.values("int[] counts", &pairs, "", &Constant(3));
    emitter.close();
}

/// The name and typed value of each attribute of the one prim of `layer`.
fn typed_attributes(
    layer: &crate::text::syntax::Layer,
) -> Vec<(String, crate::text::value::Typed)> {
    use crate::text::syntax::{AttributeField, AttributeValue, PropertySpec};
    layer.prims[0]
        .body
        .properties
        .iter()
        .map(|property| {
            let PropertySpec::Attribute(attribute) = property else {
                panic!("{property:?}");
            };
            let AttributeField::Default(AttributeValue::Value(value)) = &attribute.field else {
                panic!("{attribute:?}");
            };
            let typed = crate::text::value::typed(value, &attribute.type_name, attribute.array)
                .expect("typed");
            (attribute.name.clone(), typed)
        })
        .collect()
}

#[test]
fn held_numbers_type_as_the_text_written_for_them() {
    let mut reals = vec![
        0.0,
        -0.0,
        1.0,
        -3.0,
        0.1,
        1.0 / 3.0,
        1e-5,
        9.999e-6,
        1e15,
        999_999_999_999_999.0,
        -2.5e-7,
        123_456.789,
        16_777_217.0,
        3.4e38,
        1e-40,
    ];
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    while reals.len() < 3000 {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let exponent = (state >> 52) % 160;
        let value = f64::from_bits((state & 0x800f_ffff_ffff_ffff) | ((exponent + 943) << 52));
        reals.push(value);
    }
    let mut text = Emitter::default();
    formats(&mut text, &reals);
    let text = text.finish();
    assert!(text.stored.is_empty());
    let mut holding = Emitter::holding();
    formats(&mut holding, &reals);
    let held = holding.finish();
    assert_eq!(held.stored.len(), 7);
    assert!(held.text.len() * 50 < text.text.len());
    let (from_text, from_held) = crate::test_support::with_context(text.text.as_bytes(), |ctx| {
        let from_text =
            crate::text::grammar::parse_layer(ctx, text.text.as_bytes()).expect("parse");
        let from_held =
            crate::text::grammar::parse_written_layer(ctx, held.text.as_bytes(), held.stored)
                .expect("parse");
        (from_text, from_held)
    });
    assert_eq!(typed_attributes(&from_held), typed_attributes(&from_text));
}

#[test]
fn an_array_with_a_value_past_range_is_written_as_text() {
    let mut holding = Emitter::holding();
    holding.name_next("Mesh");
    holding.line("def Mesh \"Mesh\"");
    holding.open();
    holding.values("point3f[] points", &[[0.0, 0.0, f64::MAX]], "", &POINTS);
    holding.values("double[] reals", &[f64::NAN], "", &Reals);
    holding.close();
    let finished = holding.finish();
    assert!(finished.stored.is_empty());
    assert_eq!(finished.prims, ["/Mesh"]);
}

#[test]
fn prepared_arrays_take_their_parent_indentation_and_held_indices() {
    let properties = |out: &mut Emitter| {
        out.values("int[] counts", &[0; 19], "", &Constant(3));
        out.values("int[] indices", &[4, 5, 6], "", &Integers);
    };
    for holding in [false, true] {
        let write = |prepare| {
            let mut layer = if holding {
                Emitter::holding()
            } else {
                Emitter::default()
            };
            layer.open();
            properties(&mut layer);
            layer.open();
            if prepare {
                layer.append(Emitter::properties(holding, properties).unwrap());
            } else {
                properties(&mut layer);
            }
            layer.close();
            layer.close();
            layer.finish()
        };
        let (direct, prepared) = (write(false), write(true));
        assert_eq!(direct.text, prepared.text);
        assert_eq!(direct.stored.len(), prepared.stored.len());
    }
}

#[test]
fn chunked_depth_aware_emitter_byte_identical() {
    let payload: Vec<[f64; 3]> = (0..1024)
        .map(|i| [f64::from(i) * 0.1, f64::from(i) * 0.2, 1.5])
        .collect();
    let indices: Vec<u32> = (0..3072).collect();
    let write_props = |out: &mut Emitter, include_past_range: bool| {
        out.values("int[] faceVertexIndices", &indices, "", &Integers);
        out.values("point3f[] points", &payload, "", &POINTS);
        if include_past_range {
            out.values("float3[] bad", &[[f64::MAX, 0.0, 0.0]], "", &FLOATS);
        }
    };

    for holding in [false, true] {
        for emit_depth in [1_usize, 2, 3] {
            for prep_depth in [0_usize, 1, 2, 3] {
                let mut direct = if holding {
                    Emitter::holding()
                } else {
                    Emitter::default()
                };
                for _ in 0..emit_depth {
                    direct.open();
                }
                write_props(&mut direct, false);
                for _ in 0..emit_depth {
                    direct.close();
                }
                let direct_finished = direct.finish();

                let mut chunked = if holding {
                    Emitter::holding()
                } else {
                    Emitter::default()
                };
                for _ in 0..emit_depth {
                    chunked.open();
                }
                let props = Emitter::properties_at_depth(prep_depth, holding, |out| {
                    write_props(out, false);
                })
                .expect("finite properties");
                chunked.append(props);
                for _ in 0..emit_depth {
                    chunked.close();
                }
                let chunked_finished = chunked.finish();

                assert_eq!(
                    chunked_finished.text, direct_finished.text,
                    "mismatch for holding={holding}, emit_depth={emit_depth}, prep_depth={prep_depth}"
                );
                assert_eq!(chunked_finished.stored.len(), direct_finished.stored.len());
                assert_eq!(chunked_finished.rounded, direct_finished.rounded);
            }
        }

        assert!(Emitter::properties_at_depth(2, holding, |out| {
            write_props(out, true);
        })
        .is_none());
    }

    // Exercise multi-chunk flush (> 8 MiB) and past-range prim truncation across chunk boundary.
    let mut big = Emitter::default();
    let big_line = "x".repeat(64 * 1024);
    for _ in 0..140 {
        big.line(&big_line);
    }
    big.name_next("BadPrim");
    big.line("def Mesh \"BadPrim\"");
    big.open();
    for _ in 0..140 {
        big.line(&big_line);
    }
    big.values("point3f[] points", &[[0.0, 0.0, f64::MAX]], "", &POINTS);
    big.close();
    let big_finished = big.finish();
    assert_eq!(big_finished.prims, ["/BadPrim"]);
    assert!(!big_finished.text.contains("BadPrim"));
    assert_eq!(big_finished.text.matches(&big_line).count(), 140);
}

#[derive(Debug, Default)]
struct MemorySpool {
    bytes: std::cell::RefCell<Vec<u8>>,
    restarts: std::cell::Cell<usize>,
}

impl cadmpeg_core::decode::Spool for MemorySpool {
    fn restart(&self) {
        self.bytes.borrow_mut().clear();
        self.restarts.set(self.restarts.get() + 1);
    }

    fn append(&self, bytes: &[u8]) {
        self.bytes.borrow_mut().extend_from_slice(bytes);
    }
}

#[test]
fn live_stream_matches_contiguous_output_and_tracks_holds_prims() {
    use cadmpeg_ir::hash::digest::Sha256Digest;

    let header = "#usda 1.0\n(\n    defaultPrim = \"Root\"\n)\n\n";
    let line = "a".repeat(64 * 1024);

    let mut direct = Emitter::default();
    direct.begin_layer(header);
    direct.name_next("Root");
    direct.line("def Xform \"Root\"");
    direct.open();
    for _ in 0..160 {
        direct.line(&line);
    }
    direct.close();
    let expected = direct.finish();

    let spool = MemorySpool::default();
    let mut streamed = Emitter::default();
    let mut state = super::StreamState::new(&spool, header.len());
    streamed.begin_layer(header);
    streamed.name_next("Root");
    streamed.line("def Xform \"Root\"");
    streamed.open();
    for i in 0..160 {
        streamed.line(&line);
        if i == 135 {
            streamed.drain_to_stream(&mut state, true);
        }
    }
    streamed.close();
    streamed.drain_to_stream(&mut state, true);
    let chunked = streamed.into_chunks();
    assert!(!chunked.stream_rollback);
    assert!(!state.is_aborted());
    for chunk in chunked.chunks {
        state.flush_chunk(chunk);
    }
    let (digest, holds_prims) = state.finish();
    assert!(holds_prims);
    let got = String::from_utf8(spool.bytes.borrow().clone()).expect("utf8");
    assert_eq!(got, expected.text);
    assert_eq!(digest, Sha256Digest::digest(got.as_bytes()));

    // Header-only stream reports `holds_prims == false`.
    let empty_spool = MemorySpool::default();
    let mut empty = Emitter::default();
    let mut empty_state = super::StreamState::new(&empty_spool, header.len());
    empty.begin_layer(header);
    empty.drain_to_stream(&mut empty_state, true);
    empty.line("   ");
    let empty_chunks = empty.into_chunks();
    for chunk in empty_chunks.chunks {
        empty_state.flush_chunk(chunk);
    }
    let (_, empty_holds) = empty_state.finish();
    assert!(!empty_holds);
}

#[test]
fn live_stream_aborts_on_rollback_past_drained_bytes_and_on_physx_marker() {
    let header = "#usda 1.0\n\n";
    let line = "b".repeat(64 * 1024);

    // A prim whose earlier chunk is already drained latches rollback and abort.
    let spool = MemorySpool::default();
    let mut em = Emitter::default();
    let mut state = super::StreamState::new(&spool, header.len());
    em.begin_layer(header);
    em.name_next("BigBad");
    em.line("def Mesh \"BigBad\"");
    em.open();
    for _ in 0..140 {
        em.line(&line);
    }
    em.drain_to_stream(&mut state, true);
    assert!(em.drained_len > 0);
    em.values("point3f[] points", &[[0.0, 0.0, f64::MAX]], "", &POINTS);
    em.close();
    em.drain_to_stream(&mut state, true);
    let chunked = em.into_chunks();
    assert!(chunked.stream_rollback);
    assert!(state.is_aborted());
    assert_eq!(chunked.meta.prims, ["/BigBad"]);

    // A prim already marked past-range is held back until close, then aborts cleanly.
    let spool2 = MemorySpool::default();
    let mut em2 = Emitter::default();
    let mut state2 = super::StreamState::new(&spool2, header.len());
    em2.begin_layer(header);
    em2.name_next("EarlyBad");
    em2.line("def Mesh \"EarlyBad\"");
    em2.open();
    em2.values("point3f[] points", &[[0.0, 0.0, f64::MAX]], "", &POINTS);
    for _ in 0..140 {
        em2.line(&line);
    }
    em2.drain_to_stream(&mut state2, true);
    assert_eq!(em2.drained_len, 0);
    em2.close();
    em2.drain_to_stream(&mut state2, true);
    assert!(state2.is_aborted());
    assert!(!em2.stream_rollback);

    // Any PhysX placeholder aborts live streaming immediately.
    let spool3 = MemorySpool::default();
    let mut em3 = Emitter::default();
    let mut state3 = super::StreamState::new(&spool3, header.len());
    em3.begin_layer(header);
    em3.line(&format!(
        "rel target = <{}occurrence:o{}>",
        super::super::physx::MARK,
        super::super::physx::MARK
    ));
    em3.drain_to_stream(&mut state3, true);
    assert!(state3.is_aborted());
}
