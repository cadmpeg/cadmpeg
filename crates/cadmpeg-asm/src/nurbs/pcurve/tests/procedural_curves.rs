// SPDX-License-Identifier: Apache-2.0

use crate::kernel_header::RefWidth;
use crate::nurbs::pcurve::tests::push_f64;
use crate::nurbs::pcurve::tests::push_ident;
use crate::nurbs::pcurve::tests::surface_block;
use crate::nurbs::reader::NUBS_MARKER;
use crate::nurbs::toks::lex_test_span;
use crate::test_support::carrier::put_int;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::math::Vector3;

#[test]
fn decodes_current_cacheless_helix_record() {
    let hex = "0e08696e7463757276650d0563757276650cffffffff04ffffffff0cffffffff0b0f0d0d68656c69785f696e745f637572043c5a00000a067701e4b803dd04400a0605738860695607401338aee5545e6a7e3cbfab714dc0c45b3c13b8e608728f9dbf14930e205da081e83ffbd1d341709ad73f000000000000000014fbd1d341709ad73f930e205da081e8bf00000000000000001400000000000000000000000000000000cdccccccccccf43f0600000000000000001400000000000000000000000000000000000000000000f03f0d0c6e756c6c5f737572666163650d0c6e756c6c5f737572666163650d066e756c6c62730d066e756c6c6273100b0b11";
    let bytes = hex
        .as_bytes()
        .chunks_exact(2)
        .map(|digits| u8::from_str_radix(std::str::from_utf8(digits).unwrap(), 16).unwrap())
        .collect::<Vec<_>>();

    let [record]: [_; 1] = crate::test_support::sab::frame(&bytes, 0, bytes.len(), RefWidth::Four)
        .expect("valid complete helix record")
        .try_into()
        .expect("one helix record");
    let definition = crate::nurbs::proc_curve::helix_definition(&record.tokens)
        .expect("current cache-less helix definition");
    let crate::nurbs::proc_curve::HelixDefinition {
        angle_range,
        pitch,
        apex_factor,
        axis,
        ..
    } = definition;
    assert!(angle_range[0] < angle_range[1]);
    assert_eq!(pitch, Vector3::new(0.0, 0.0, 13.0));
    assert_eq!(apex_factor, 0.0);
    assert_eq!(axis, Vector3::new(0.0, 0.0, 1.0));
}

/// A form-2 `par_int_cur` over the block of [`surface_block`], restricted to the
/// line from `first` to `second` in its parameter plane.
fn form_two_par_int_cur(int_width: RefWidth, first: [f64; 2], second: [f64; 2]) -> Vec<u8> {
    let mut bytes = vec![0x0f];
    push_ident(&mut bytes, "par_int_cur");
    put_int(&mut bytes, int_width, 0x04, 1);
    put_int(&mut bytes, int_width, 0x15, 2);
    for bound in [0.0, 1.0] {
        bytes.push(0x0a);
        push_f64(&mut bytes, bound);
    }
    put_int(&mut bytes, int_width, 0x15, 0);
    push_ident(&mut bytes, "spline");
    bytes.extend_from_slice(&[0x0b, 0x0f]);
    push_ident(&mut bytes, "exact_spl_sur");
    bytes.extend_from_slice(&surface_block(int_width));
    bytes.push(0x10);
    bytes.extend_from_slice(&[0x0b; 4]);
    push_ident(&mut bytes, "null_surface");
    bytes.extend_from_slice(NUBS_MARKER);
    put_int(&mut bytes, int_width, 0x04, 1);
    put_int(&mut bytes, int_width, 0x15, 0);
    put_int(&mut bytes, int_width, 0x04, 2);
    for knot in [0.0, 1.0] {
        push_f64(&mut bytes, knot);
        put_int(&mut bytes, int_width, 0x04, 1);
    }
    for component in [first, second].concat() {
        push_f64(&mut bytes, component);
    }
    push_ident(&mut bytes, "nullbs");
    put_int(&mut bytes, int_width, 0x04, 0);
    bytes.push(0x10);
    bytes
}

#[test]
fn a_form_two_par_int_cur_decodes_as_its_support_isoline() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let isoline = |first, second| {
            let bytes = form_two_par_int_cur(int_width, first, second);
            let tokens = lex_test_span(&bytes, int_width).expect("framed parametric curve");
            crate::nurbs::proc_curve::par_int_cur_isoline(&ctx, &tokens, None)
                .transpose()
                .expect("decode the support isoline")
        };
        // The poles of the support lie at x = 0, 1 in the first row and at
        // x = 2, 3 in the second, in centimetres.
        let curve = isoline([1.0, 0.0], [1.0, 1.0]).expect("form-2 isoline");
        assert_eq!(curve.degree(), 1);
        assert_eq!(curve.knots().as_slice(), [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(
            curve.control_points(),
            [Point3::new(10.0, 0.0, 0.0), Point3::new(30.0, 0.0, 0.0)]
        );

        // A pcurve that crosses the support holds neither parameter fixed, so no
        // NURBS curve reproduces it and the form is refused.
        assert!(isoline([0.0, 0.0], [1.0, 1.0]).is_none());
        // A pcurve running only part of the support's domain would need a trim.
        assert!(isoline([1.0, 0.0], [1.0, 0.5]).is_none());
    }
}
