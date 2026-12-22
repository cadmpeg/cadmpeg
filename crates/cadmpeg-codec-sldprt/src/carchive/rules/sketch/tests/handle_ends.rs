//! Where the handle blocks and tails of a sketch's references, planes, chains and relations end.

use super::{context_frame_tail, declaration, handle_pair_block, read_temp_axis, temp_axis};
use crate::carchive::reader::{Reader, Stop, V};
use crate::carchive::rules::feature::M12345;
use crate::test_support::carchive::{put_empty_cstring, put_f64s, put_u32};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;

/// Runs `check` on a reader over `bytes` of a file of `version`.
fn with_version<T>(bytes: &[u8], version: u32, check: impl FnOnce(&mut Reader<'_>) -> T) -> T {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    check(&mut Reader::new(
        &ctx,
        bytes,
        0,
        HashMap::new(),
        0,
        Some(version),
    ))
}

/// A component sketch entity handle's tail through its version and twelve zero bytes: a u32, u16
/// `0`, a null context component, sixteen zero bytes and an identifier, three i32 `-12345`, u32
/// `0`, the version 16000 and the zero bytes.
fn handle_block() -> Vec<u8> {
    let mut bytes = vec![5, 0, 0, 0, 0, 0, 0, 0];
    bytes.extend([0; 4]);
    put_u32(&mut bytes, 0x0f18);
    bytes.extend([0; 12]);
    bytes.extend(M12345);
    bytes.extend([0; 4]);
    put_u32(&mut bytes, 16000);
    bytes.extend([0; 12]);
    bytes
}

/// A declared `moPointBackedUpData_c` at the origin.
fn backed_point() -> Vec<u8> {
    let mut bytes = declaration("moPointBackedUpData_c");
    put_f64s(&mut bytes, &[0.0; 3]);
    bytes
}

#[test]
fn backed_up_geometry_after_a_handle_block_is_no_point_in_a_framed_block() {
    let mut bytes = handle_block();
    bytes.extend([0xff; 4]);
    bytes.extend([0; 2]);
    let geometry = bytes.len();
    bytes.extend(backed_point());
    bytes.extend([0; 10]);
    put_empty_cstring(&mut bytes);
    let end = bytes.len();
    bytes.extend(declaration("moCompFace_c"));
    with_version(&bytes, 16000, |r| {
        r.st.core.framed = true;
        super::super::cseh_tail(r, false).expect("the tail reads");
        assert!(r.p > geometry && r.p <= end, "{}", r.p);
        assert_eq!(r.counter, 2);
    });
}

#[test]
fn an_end_target_vertex_keeps_its_eight_zero_bytes_out_of_its_point() {
    let mut bytes = handle_block();
    bytes.extend([0xff; 4]);
    bytes.extend([0; 8]);
    let point = bytes.len();
    put_f64s(&mut bytes, &[0.7225, -0.6, 0.0]);
    bytes.extend([0; 28]);
    bytes.extend(declaration("moProfileFeature_c"));
    for (target, end) in [(true, point - 4), (false, point + 16)] {
        with_version(&bytes, 16000, |r| {
            r.st.core.framed = true;
            r.st.end_target = target;
            super::super::cseh_tail(r, false).expect("the tail reads");
            assert_eq!(r.p, end, "end target {target}");
        });
    }
}

#[test]
fn a_plane_geometry_point_can_follow_the_twelve_zero_bytes_of_a_handle_block() {
    let mut bytes = handle_block();
    let point = bytes.len();
    put_f64s(&mut bytes, &[0.02, 0.0147, 0.0386, 0.5, 0.5]);
    bytes.extend([0; 24]);
    bytes.extend(declaration("moRefPlaneCoincidentGeom_c"));
    with_version(&bytes, 13000, |r| {
        r.st.sk.set_mirror(true);
        super::super::cseh_tail(r, false).expect("the tail reads");
        assert_eq!(r.p, point);
    });
}

#[test]
fn a_context_plane_tail_can_hold_a_second_frame() {
    let (one, _) = context_frame_tail(3, 2, &[1, 0]);
    // The first frame ends at its scale; the second replaces the three zero bytes after it.
    let scale_end = 31 + 1 + 15 + 1 + 4 * 8;
    for flag in [0_u8, 1] {
        let mut bytes = one[..scale_end].to_vec();
        bytes.extend([0, 1, 0, flag]);
        put_f64s(&mut bytes, &vec![0.5; if flag == 1 { 12 } else { 3 }]);
        put_f64s(&mut bytes, &[1.0]);
        bytes.push(0);
        bytes.extend(&one[scale_end + 3..]);
        let next = bytes.len() - declaration("moCompFace_c").len();
        with_version(&bytes, 17000, |r| {
            assert_eq!(super::super::context_frame_tail_end(r, 0), Some(next));
        });
    }
}

#[test]
fn a_context_plane_trailer_ends_with_a_small_word() {
    for (word, ends) in [(2_u16, true), (8, true), (9, false)] {
        let (bytes, next) = context_frame_tail(3, 2, &word.to_le_bytes());
        with_version(&bytes, 17000, |r| {
            assert_eq!(
                super::super::context_frame_tail_end(r, 0),
                ends.then_some(next),
                "{word}"
            );
        });
    }
}

#[test]
fn a_component_chain_in_an_in_context_plane_takes_its_map_indices() {
    // The fields before the box: u16 `0`, u16 `1`, `middle`, then the handle block of the box.
    let plane = |middle: &[u8]| {
        let mut bytes = declaration("moUnitComponent_c");
        bytes.extend([2, 0, 0, 0]);
        bytes.extend([0; 39]);
        bytes.extend([0xff; 16]);
        bytes.extend([0; 20]);
        put_u32(&mut bytes, 0x71);
        put_u32(&mut bytes, 0x6a4a);
        bytes.extend([0, 0, 1, 0]);
        bytes.extend(middle);
        bytes.extend([0; 6]);
        bytes.extend(M12345);
        bytes.extend([0; 4]);
        put_u32(&mut bytes, 17000);
        bytes.extend([0; 12]);
        put_f64s(&mut bytes, &[-1.0, 1.0, 1.0, -1.0]);
        put_f64s(&mut bytes, &[0.0, 0.0, 0.0, 0.0, 0.0, 1.0]);
        bytes.push(0);
        put_f64s(&mut bytes, &[0.0, 0.0, 0.0, 1.0]);
        bytes.extend([0; 64]);
        bytes.extend(declaration("moCompFace_c"));
        bytes
    };
    let count = |bytes: &[u8]| {
        with_version(bytes, 17000, |r| {
            // Only the map count is asserted: the plane's tail has tests of its own.
            super::super::comprefplane(r).ok();
            r.counter
        })
    };
    let bare = count(&plane(&[0; 24]));
    let chain = count(&plane(&declaration("moContextChainComponent_c")));
    assert_eq!(chain, bare + 2);
}

/// A converted face's reference in a sketch external entity: the face, `lead` zero bytes, `run`,
/// the parameter box, three u32, seven zero bytes and a name.
fn extent_face(run: &[u8]) -> Vec<u8> {
    let mut bytes = declaration("moCompFace_c");
    bytes.extend([0; 24]);
    bytes.extend(run);
    put_f64s(&mut bytes, &[-1.0, 1.0, 1.0, -1.0]);
    for word in [0, 0x37cb, 0x0f93] {
        put_u32(&mut bytes, word);
    }
    bytes.extend([0; 7]);
    put_empty_cstring(&mut bytes);
    bytes
}

/// The handle block of a face's box: `values` i32 `-12345`, u32 `0`, the version and zero bytes.
fn face_run(values: usize) -> Vec<u8> {
    let mut bytes = M12345[..4 * values].to_vec();
    bytes.extend([0; 4]);
    put_u32(&mut bytes, 11000);
    bytes.extend(vec![0; if values == 3 { 12 } else { 8 }]);
    bytes
}

#[test]
fn a_converted_face_reads_its_box_and_name_after_two_or_three_handle_values() {
    for values in [2, 3] {
        let bytes = extent_face(&face_run(values));
        let at = declaration("moCompFace_c").len();
        with_version(&bytes, 13000, |r| {
            r.p = at;
            let (box_at, words) = super::super::extent_face_box(r, at).expect("the box");
            assert_eq!(words, box_at + 32);
            assert_eq!(r.pf64(box_at), Ok(-1.0), "{values}");
        });
    }
    let mut short = face_run(3);
    short.pop();
    short.push(1);
    with_version(&extent_face(&short), 13000, |r| {
        assert_eq!(super::super::extent_face_box(r, 0), None);
    });
}

#[test]
fn a_chain_counts_pairs_before_its_zero_bytes() {
    let chain = |pairs: u32, zeros: usize| {
        let mut bytes = vec![0; 2 + 2];
        for word in [1, 0, 6, 1, 0, 0] {
            put_u32(&mut bytes, word);
        }
        put_empty_cstring(&mut bytes);
        bytes.extend([0; 2]);
        put_u32(&mut bytes, 1);
        put_u32(&mut bytes, pairs);
        for index in 0..pairs {
            put_u32(&mut bytes, index + 1);
            put_u32(&mut bytes, 4);
        }
        bytes.extend(vec![0; zeros]);
        put_u32(&mut bytes, 1);
        bytes
    };
    for pairs in [0, 1, 2] {
        let bytes = chain(pairs, 12);
        with_version(&bytes, 13000, |r| {
            super::super::chain(r).expect("the chain reads");
            assert_eq!(r.p, bytes.len(), "{pairs}");
        });
    }
    with_version(&chain(2, 4), 13000, |r| {
        assert!(matches!(super::super::chain(r), Err(Stop::Bad(_))));
    });
}

#[test]
fn a_temporary_axis_of_version_12000_can_hold_twenty_zero_bytes_after_its_address() {
    let bytes = temp_axis(&handle_pair_block(0x1130, 20), 7);
    assert_eq!(read_temp_axis(&bytes, 12000), Ok(bytes.len()));
    let bytes = temp_axis(&handle_pair_block(0x1130, 16), 7);
    assert_eq!(read_temp_axis(&bytes, 12000), Ok(bytes.len()));
}

#[test]
fn a_surface_operand_parameter_can_have_a_zero_low_word() {
    let small = f64::from_bits(0x3ca8_0000_0000_0000);
    let operand = |second: f64, after: &[u8]| {
        let mut bytes = Vec::new();
        put_f64s(&mut bytes, &[0.368, second]);
        bytes.extend(after);
        bytes
    };
    let rest = [&[0_u8; 6][..], &[0xff; 8]].concat();
    with_version(&operand(small, &rest), 13000, |r| {
        let value = super::super::dimentityhelp(r).expect("the parameters read");
        assert_eq!(value, V::List(vec![V::from(0.368), V::from(small)]));
        assert_eq!(r.p, 20);
    });
    // One parameter and u32 `0`.
    let mut one = Vec::new();
    put_f64s(&mut one, &[0.368]);
    one.extend([0; 6]);
    one.extend([0xff; 8]);
    with_version(&one, 13000, |r| {
        assert_eq!(super::super::dimentityhelp(r), Ok(V::from(0.368)));
        assert_eq!(r.p, 12);
    });
}

#[test]
fn an_edge_circle_can_follow_its_parameter_range_after_the_handle_block() {
    let mut bytes = declaration("moCompEdge_c");
    bytes.extend(super::unit_component(11000));
    let edge_end = bytes.len();
    bytes.extend([0; 60]);
    put_u32(&mut bytes, 1);
    bytes.extend([0; 4]);
    put_u32(&mut bytes, 0x41fe);
    bytes.extend([0; 12]);
    bytes.extend(M12345);
    bytes.extend([0; 4]);
    put_u32(&mut bytes, 11000);
    bytes.extend([0; 12]);
    put_f64s(&mut bytes, &[0.25, 0.25]);
    bytes.push(0);
    bytes.extend([0xff; 8]);
    bytes.extend([0; 6]);
    put_f64s(&mut bytes, &[0.05, -0.0117, 0.024, 0.0, 0.0, -1.0, 0.003]);
    put_u32(&mut bytes, 1);
    bytes.extend([0; 2]);
    let end = bytes.len();
    bytes.extend(declaration("moSingleFaceRef_w"));
    // The reference's class names its form.
    let object = [declaration("moCircleRef_w"), bytes].concat();
    let lead = declaration("moCircleRef_w").len();
    with_version(&object, 11000, |r| {
        r.ptr(None).expect("the circle reads");
        assert_eq!(r.p, lead + end, "the edge ends at {}", lead + edge_end);
    });
}

/// A parabola record: a line record up to its curve type, curve type `1`, the rest of the first
/// point index, the second index, two i32 `-2`, two f64, `close` and the u16, u32 and u32 that
/// end a curve record.
fn parabola(close: &[u8]) -> Vec<u8> {
    let mut bytes = super::line_bytes(8, [2, 3]);
    bytes.truncate(bytes.len() - 12);
    bytes.extend([1, 0, 0, 0]);
    put_u32(&mut bytes, 4);
    bytes.extend([0xfe, 0xff, 0xff, 0xff, 0xfe, 0xff, 0xff, 0xff]);
    put_f64s(&mut bytes, &[0.1, 0.2]);
    bytes.extend(close);
    bytes.extend([0; 2]);
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 9);
    bytes
}

#[test]
fn a_parabola_closes_with_u16_one_before_the_words_of_every_curve() {
    let bytes = parabola(&[1, 0]);
    assert_eq!(super::read_line(&bytes, 11000), Ok(bytes.len()));
    assert!(matches!(
        super::read_line(&parabola(&[2, 0]), 11000),
        Err(Stop::Bad(_))
    ));
}

#[test]
fn a_spatial_sketch_can_write_58_bytes_before_its_first_curve() {
    let curves = |prefix: usize| {
        // No point record: the head and the u32 after the records.
        let mut bytes = vec![0; 18];
        bytes.extend(vec![0; prefix - 12]);
        bytes.extend([2, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0]);
        bytes.extend(super::line_bytes(8, [0, 0]));
        bytes.extend([0; 30]);
        bytes.extend([1, 0, 0, 0x80]);
        bytes
    };
    let read = |bytes: &[u8], spatial: bool| {
        with_version(bytes, 11000, |r| {
            r.st.sk.set_three_d(spatial);
            // The stream holds no dimension, so the read stops at the first one it counts.
            assert!(super::super::sketch(r).is_err());
            r.p
        })
    };
    let bytes = curves(58);
    assert_eq!(read(&bytes, true), bytes.len() - 2);
    assert!(read(&bytes, false) < bytes.len() - 2);
}

#[test]
fn sixteen_or_fourteen_zero_bytes_close_a_list_that_ends_with_a_parabola() {
    for (zeros, closes) in [(16, true), (14, true), (12, false)] {
        let mut bytes = vec![0; zeros];
        // One dimension by its class tag.
        bytes.extend([1, 0, 0, 0x80]);
        with_version(&bytes, 17000, |r| {
            let last = [V::map([("parabola", V::List(Vec::new()))])];
            let trailer = super::super::list_trailer(r, &last);
            assert_eq!(trailer.ok(), closes.then_some(zeros), "{zeros}");
        });
    }
}
