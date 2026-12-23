// SPDX-License-Identifier: Apache-2.0

use crate::test_support::smbh_blocks_fixture::{
    generated_curve_block, generated_pcurve_block, generated_rational_pcurve_block,
    generated_surface_block,
};
use crate::test_support::smbh_geometry_fixture::{
    synthetic_geometry_smbh, synthetic_geometry_smbh_with_points,
};
use crate::test_support::smbh_records::{
    insert_before_history, point_at_added_record, push_entity_head, push_generated_plane,
    solved_records, token_offsets, EDGE_CURVE,
};
use crate::test_support::smbh_surfaces_fixture::append_generated_float_array;
use crate::test_support::tokens_fixture::{
    push_native_enum, push_u8_string, renamed_generated_subtype, t_dbl, t_end, t_ident, t_long,
    t_pos, t_u16_string, t_vec,
};

/// Vertex points with edge 10 running from the start to the end of
/// [`generated_curve_block`].
const GENERATED_CURVE_ENDS: [[f64; 3]; 3] = [[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [0.0, 1.0, 0.0]];

/// Vertex points with edge 10 running from the start to the end of the
/// solved curve the analytic offset record caches.
const ANALYTIC_OFFSET_CACHE_ENDS: [[f64; 3]; 3] =
    [[0.25, 0.5, 0.75], [1.5, 0.0, 1.0], [0.0, 1.0, 0.0]];

/// The offset of the solved curve cache, the last `nubs` block of `bytes`.
fn solved_cache(bytes: &[u8]) -> usize {
    bytes
        .windows(b"\x0d\x04nubs".len())
        .rposition(|window| window == b"\x0d\x04nubs")
        .expect("generated solved curve cache")
}

/// `bytes` with an intcurve record, whose fields `body` writes, as the curve of
/// edge 10.
fn with_edge_curve(mut bytes: Vec<u8>, body: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
    point_at_added_record(&mut bytes, EDGE_CURVE);
    let mut curve = Vec::new();
    push_entity_head(&mut curve, "intcurve", "curve");
    body(&mut curve);
    t_end(&mut curve);
    insert_before_history(&mut bytes, curve);
    bytes
}

/// [`with_edge_curve`] with one `subtype` scope, whose fields `body` writes.
fn with_edge_intcurve(bytes: Vec<u8>, subtype: &str, body: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
    with_edge_curve(bytes, |curve| {
        curve.push(0x0f);
        t_ident(curve, subtype);
        body(curve);
        curve.push(0x10);
    })
}

pub(crate) fn synthetic_geometry_with_procedural_curve_smbh() -> Vec<u8> {
    with_edge_intcurve(synthetic_geometry_smbh(), "surf_surf_int_cur", |curve| {
        curve.extend_from_slice(&generated_curve_block());
        t_dbl(curve, 0.0005);
    })
}

pub(crate) fn synthetic_geometry_with_helix_curve_smbh() -> Vec<u8> {
    with_edge_intcurve(
        synthetic_geometry_smbh_with_points(GENERATED_CURVE_ENDS),
        "helix_int_cur",
        |curve| {
            curve.push(0x0a);
            t_dbl(curve, 0.0);
            curve.push(0x0a);
            t_dbl(curve, std::f64::consts::TAU);
            t_pos(curve, [1.0, 2.0, 3.0]);
            t_pos(curve, [2.0, 0.0, 0.0]);
            t_pos(curve, [0.0, 2.0, 0.0]);
            t_pos(curve, [0.0, 0.0, 4.0]);
            t_dbl(curve, 0.25);
            t_vec(curve, [0.0, 0.0, 1.0]);
            curve.extend_from_slice(&generated_curve_block());
            t_dbl(curve, 0.0005);
        },
    )
}

pub(crate) fn synthetic_geometry_with_cacheless_helix_curve_smbh() -> Vec<u8> {
    let mut bytes = synthetic_geometry_with_helix_curve_smbh();
    let records = solved_records(&bytes);
    let helix = records.iter().find(|record| record.index == 19).unwrap();
    let block = generated_curve_block();
    let relative = bytes[helix.offset..helix.offset + helix.len]
        .windows(block.len())
        .position(|window| window == block)
        .unwrap();
    let cache = helix.offset + relative;
    bytes.drain(cache..cache + block.len() + 9);
    bytes
}

pub(crate) fn synthetic_geometry_with_law_curve_smbh() -> Vec<u8> {
    with_edge_intcurve(
        synthetic_geometry_smbh_with_points(GENERATED_CURVE_ENDS),
        "law_int_cur",
        |curve| {
            curve.extend_from_slice(&generated_curve_block());
            t_dbl(curve, 0.0005);
            for origin in [[0.0, 0.0, 0.0], [0.0, 0.0, 1.0]] {
                push_generated_plane(curve, origin);
            }
            curve.extend_from_slice(&generated_pcurve_block());
            curve.extend_from_slice(&generated_pcurve_block());
            t_dbl(curve, -1.0);
            t_dbl(curve, 2.0);
            for values in [&[0.25][..], &[][..], &[][..]] {
                append_generated_float_array(curve, values);
            }
            t_long(curve, 0);
            push_u8_string(curve, "primary_law");
            t_long(curve, 1);
            push_u8_string(curve, "EDGE");
            curve.extend_from_slice(&generated_curve_block());
            t_dbl(curve, -0.5);
            t_dbl(curve, 1.5);
            t_long(curve, 2);
            push_u8_string(curve, "null_law");
            push_u8_string(curve, "null_law");
        },
    )
}

/// Append a vector-serialized `TRANS` law variable: the operator string, four
/// `0x14` vectors, a `0x06` scale, and three bare boolean flags.
fn append_transform_vec_variable(bytes: &mut Vec<u8>) {
    push_u8_string(bytes, "TRANS");
    for vector in [
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, 0.0],
    ] {
        t_vec(bytes, vector);
    }
    t_dbl(bytes, 0.1);
    bytes.push(0x0b); // false
    bytes.push(0x0b); // false
    bytes.push(0x0a); // true
}

/// Build the version-stamped `law_int_cur` subtype span (opening `0x0f` through
/// the `0x10` terminator): a `04 <20900> 15 <0>` version prefix, solved cache,
/// two `null_surface` and two `nullbs` carriers, bare-`0b` unbounded interval
/// bounds, three empty discontinuity arrays, and primary/additional formulas —
/// the primary carrying a vector-form `TRANS`, the additional list the fixed
/// four-slot `[null_law, null_law, raw-law, TRANS-wrapped]` shape.
pub(crate) fn stamped_law_curve_subtype(primary_name: &str, raw_name: &str) -> Vec<u8> {
    let mut c = Vec::new();
    c.push(0x0f);
    t_ident(&mut c, "law_int_cur");
    t_long(&mut c, 20900);
    push_native_enum(&mut c, 0);
    c.extend_from_slice(&generated_curve_block());
    t_dbl(&mut c, 0.0005);
    t_ident(&mut c, "null_surface");
    t_ident(&mut c, "null_surface");
    t_ident(&mut c, "nullbs");
    t_ident(&mut c, "nullbs");
    c.push(0x0b);
    c.push(0x0b);
    for _ in 0..3 {
        append_generated_float_array(&mut c, &[]);
    }
    t_long(&mut c, 0);
    t_u16_string(&mut c, primary_name);
    t_long(&mut c, 1);
    append_transform_vec_variable(&mut c);
    t_long(&mut c, 4);
    push_u8_string(&mut c, "null_law");
    push_u8_string(&mut c, "null_law");
    t_u16_string(&mut c, raw_name);
    t_long(&mut c, 0);
    push_u8_string(&mut c, "TRANS(VEC(X,X2,X3),TRANS1)");
    t_long(&mut c, 1);
    append_transform_vec_variable(&mut c);
    c.push(0x10);
    c
}

pub(crate) fn synthetic_geometry_with_stamped_law_curve_smbh(subtype: &[u8]) -> Vec<u8> {
    with_edge_curve(synthetic_geometry_smbh(), |curve| {
        curve.extend_from_slice(subtype);
    })
}

pub(crate) fn synthetic_geometry_with_vector_offset_curve_smbh() -> Vec<u8> {
    with_edge_intcurve(synthetic_geometry_smbh(), "offset_int_cur", |curve| {
        curve.push(0x0b);
        curve.extend_from_slice(&generated_curve_block());
        t_dbl(curve, -2.0);
        t_dbl(curve, 5.0);
        t_vec(curve, [0.5, -1.0, 2.0]);
        push_u8_string(curve, "source");
        t_long(curve, 7);
        push_u8_string(curve, "offset");
        t_long(curve, 9);
        curve.extend_from_slice(&generated_curve_block());
        t_dbl(curve, 0.0008);
    })
}

pub(crate) fn synthetic_geometry_with_subset_curve_smbh() -> Vec<u8> {
    with_edge_intcurve(
        synthetic_geometry_smbh_with_points(GENERATED_CURVE_ENDS),
        "subset_int_cur",
        |curve| {
            curve.extend_from_slice(&generated_curve_block());
            t_dbl(curve, -1.5);
            t_dbl(curve, 3.5);
            curve.extend_from_slice(&generated_curve_block());
            t_dbl(curve, 0.0006);
        },
    )
}

pub(crate) fn synthetic_geometry_with_exact_curve_smbh() -> Vec<u8> {
    with_edge_intcurve(
        synthetic_geometry_smbh_with_points(GENERATED_CURVE_ENDS),
        "exact_int_cur",
        |curve| {
            curve.extend_from_slice(&generated_curve_block());
            t_dbl(curve, 0.0004);
        },
    )
}

pub(crate) fn synthetic_geometry_with_consistent_exact_curve_smbh() -> Vec<u8> {
    let mut bytes = synthetic_geometry_with_exact_curve_smbh();
    let records = solved_records(&bytes);
    let position = token_offsets(&bytes, &records[17], 0x13)[0];
    let mut endpoint = Vec::new();
    t_pos(&mut endpoint, [2.0, 0.0, 0.0]);
    bytes.splice(position..position + endpoint.len(), endpoint);
    bytes
}

pub(crate) fn synthetic_geometry_with_decoy_curve_sense_smbh() -> Vec<u8> {
    let mut bytes = synthetic_geometry_with_consistent_exact_curve_smbh();
    let marker = b"\x0f\x0d\x0dexact_int_cur";
    let subtype = bytes
        .windows(marker.len())
        .position(|window| window == marker)
        .expect("generated exact intcurve subtype");
    bytes.splice(subtype..subtype, [0x0a, 0x0b]);
    bytes
}

pub(crate) fn synthetic_geometry_with_compound_curve_smbh() -> Vec<u8> {
    with_edge_intcurve(
        synthetic_geometry_smbh_with_points(GENERATED_CURVE_ENDS),
        "comp_int_cur",
        |curve| {
            t_long(curve, 3);
            for value in [0.0, 0.5, 1.0] {
                t_dbl(curve, value);
            }
            t_long(curve, 2);
            t_dbl(curve, -2.0);
            t_dbl(curve, 4.0);
            curve.push(0x0b);
            curve.extend_from_slice(&generated_curve_block());
            curve.extend_from_slice(&generated_curve_block());
            curve.extend_from_slice(&generated_curve_block());
            t_dbl(curve, 0.0003);
        },
    )
}

pub(crate) fn synthetic_geometry_with_two_sided_offset_curve_smbh() -> Vec<u8> {
    with_edge_intcurve(synthetic_geometry_smbh(), "off_int_cur", |curve| {
        for name in ["null_surface", "null_surface", "nullbs", "nullbs"] {
            t_ident(curve, name);
        }
        t_dbl(curve, -1.0);
        t_dbl(curve, 2.0);
        t_long(curve, 2);
        t_dbl(curve, 0.25);
        t_dbl(curve, 0.75);
        t_long(curve, 0);
        t_long(curve, 1);
        t_dbl(curve, 0.5);
        curve.push(0x0a);
        t_dbl(curve, -0.2);
        t_dbl(curve, 0.4);
        curve.extend_from_slice(&generated_curve_block());
        t_dbl(curve, 0.0002);
    })
}

pub(crate) fn synthetic_geometry_with_embedded_offset_supports_smbh() -> Vec<u8> {
    with_edge_intcurve(synthetic_geometry_smbh(), "off_int_cur", |curve| {
        for _ in 0..2 {
            t_ident(curve, "spline");
            curve.extend_from_slice(&generated_surface_block());
        }
        curve.extend_from_slice(&generated_pcurve_block());
        curve.extend_from_slice(&generated_rational_pcurve_block());
        t_dbl(curve, 0.0);
        t_dbl(curve, 1.0);
        for _ in 0..3 {
            t_long(curve, 0);
        }
        curve.push(0x0b);
        t_dbl(curve, -0.1);
        t_dbl(curve, 0.3);
        curve.extend_from_slice(&generated_curve_block());
        t_dbl(curve, 0.0001);
    })
}

pub(crate) fn synthetic_geometry_with_analytic_offset_supports_smbh() -> Vec<u8> {
    with_edge_intcurve(
        synthetic_geometry_smbh_with_points(ANALYTIC_OFFSET_CACHE_ENDS),
        "off_int_cur",
        |curve| {
            t_ident(curve, "cone");
            t_pos(curve, [1.0, 2.0, 3.0]);
            t_vec(curve, [0.0, 0.0, 1.0]);
            t_vec(curve, [1.0, 0.0, 0.0]);
            t_dbl(curve, 0.4);
            curve.extend_from_slice(&[0x0b; 2]);
            t_dbl(curve, -0.5);
            t_dbl(curve, 3.0_f64.sqrt() / 2.0);
            t_dbl(curve, 1.25);
            curve.extend_from_slice(&[0x0b; 5]);
            t_ident(curve, "torus");
            t_pos(curve, [-1.0, 0.5, 2.0]);
            t_vec(curve, [0.0, 1.0, 0.0]);
            t_dbl(curve, 2.5);
            t_dbl(curve, -0.75);
            t_vec(curve, [1.0, 0.0, 0.0]);
            curve.extend_from_slice(&[0x0b; 5]);
            curve.extend_from_slice(&generated_pcurve_block());
            curve.extend_from_slice(&generated_pcurve_block());
            t_dbl(curve, 0.0);
            t_dbl(curve, 1.0);
            for _ in 0..3 {
                t_long(curve, 0);
            }
            curve.push(0x0b);
            t_dbl(curve, -0.15);
            t_dbl(curve, 0.25);
            curve.extend_from_slice(&generated_curve_block());
            t_dbl(curve, 0.0001);
        },
    )
}

pub(crate) fn synthetic_geometry_with_surface_intersection_smbh() -> Vec<u8> {
    let mut bytes = renamed_generated_subtype(
        synthetic_geometry_with_analytic_offset_supports_smbh(),
        "off_int_cur",
        "int_int_cur",
    );
    let solved = solved_cache(&bytes);
    bytes[solved - 19] = 0x0a;
    bytes.drain(solved - 18..solved);
    bytes
}

pub(crate) fn synthetic_geometry_with_projection_smbh() -> Vec<u8> {
    let mut bytes = renamed_generated_subtype(
        synthetic_geometry_with_analytic_offset_supports_smbh(),
        "off_int_cur",
        "proj_int_cur",
    );
    let solved = solved_cache(&bytes);
    bytes[solved - 19] = 0x0a;
    let mut tail = generated_curve_block();
    tail.push(0x0a);
    t_dbl(&mut tail, -2.0);
    t_dbl(&mut tail, 3.0);
    push_u8_string(&mut tail, "surf2");
    bytes.splice(solved - 18..solved, tail);
    bytes
}

pub(crate) fn synthetic_geometry_with_early_close_projection_smbh() -> Vec<u8> {
    let mut bytes = synthetic_geometry_with_projection_smbh();
    let solved = solved_cache(&bytes);
    let source = bytes[..solved]
        .windows(b"\x0d\x04nubs".len())
        .rposition(|window| window == b"\x0d\x04nubs")
        .expect("generated projection source curve");
    let source_end = source + generated_curve_block().len();
    bytes.splice(source_end..solved, [0x0a, 0x10]);
    let solved = solved_cache(&bytes);
    let fit_end = solved + generated_curve_block().len() + 9;
    assert_eq!(bytes[fit_end], 0x10);
    bytes.remove(fit_end);
    bytes
}

pub(crate) fn synthetic_geometry_with_three_surface_intersection_smbh() -> Vec<u8> {
    let mut bytes = renamed_generated_subtype(
        synthetic_geometry_with_analytic_offset_supports_smbh(),
        "off_int_cur",
        "sss_int_cur",
    );
    let solved = solved_cache(&bytes);
    let mut third = Vec::new();
    t_long(&mut third, 7);
    t_ident(&mut third, "sphere");
    t_pos(&mut third, [0.5, 1.0, -2.0]);
    t_dbl(&mut third, -1.25);
    t_vec(&mut third, [1.0, 0.0, 0.0]);
    t_vec(&mut third, [0.0, 0.0, 1.0]);
    third.extend_from_slice(&[0x0b; 5]);
    third.extend_from_slice(&generated_rational_pcurve_block());
    bytes.splice(solved - 19..solved, third);
    bytes
}

pub(crate) fn synthetic_geometry_with_surface_curve_smbh(name: &str) -> Vec<u8> {
    let mut bytes = renamed_generated_subtype(
        synthetic_geometry_with_surface_intersection_smbh(),
        "int_int_cur",
        name,
    );
    let solved = solved_cache(&bytes);
    bytes.remove(solved - 1);
    bytes
}

pub(crate) fn synthetic_geometry_with_silhouette_smbh(
    name: &str,
    draft_factor: Option<f64>,
) -> Vec<u8> {
    let mut bytes = renamed_generated_subtype(
        synthetic_geometry_with_surface_intersection_smbh(),
        "int_int_cur",
        name,
    );
    let solved = solved_cache(&bytes);
    let mut tail = Vec::new();
    t_ident(&mut tail, "sphere");
    t_pos(&mut tail, [0.0, 0.0, 0.0]);
    t_dbl(&mut tail, 1.5);
    t_vec(&mut tail, [1.0, 0.0, 0.0]);
    t_vec(&mut tail, [0.0, 0.0, 1.0]);
    tail.extend_from_slice(&[0x0b; 5]);
    t_vec(&mut tail, [0.0, -2.0, 0.0]);
    if let Some(draft_factor) = draft_factor {
        t_dbl(&mut tail, draft_factor);
    }
    bytes.splice(solved - 1..solved, tail);
    bytes
}

pub(crate) fn synthetic_geometry_with_surface_offset_smbh() -> Vec<u8> {
    let mut bytes = renamed_generated_subtype(
        synthetic_geometry_with_analytic_offset_supports_smbh(),
        "off_int_cur",
        "off_surf_int_cur",
    );
    let solved = solved_cache(&bytes);
    let mut tail = vec![0x0a];
    for value in [-1.0, 2.0, -3.0, 4.0] {
        t_dbl(&mut tail, value);
    }
    tail.extend_from_slice(&generated_curve_block());
    t_dbl(&mut tail, -0.5);
    t_dbl(&mut tail, 1.5);
    t_dbl(&mut tail, -0.25);
    t_dbl(&mut tail, 0.75);
    t_dbl(&mut tail, 1.25);
    bytes.splice(solved - 19..solved, tail);
    bytes
}

pub(crate) fn synthetic_geometry_with_spring_smbh() -> Vec<u8> {
    let mut bytes = renamed_generated_subtype(
        synthetic_geometry_with_surface_intersection_smbh(),
        "int_int_cur",
        "spring_int_cur",
    );
    let solved = solved_cache(&bytes);
    let mut direction = Vec::new();
    push_native_enum(&mut direction, -3);
    bytes.splice(solved..solved, direction);
    bytes
}

pub(crate) fn synthetic_geometry_with_null_support_spring_smbh() -> Vec<u8> {
    with_edge_intcurve(synthetic_geometry_smbh(), "spring_int_cur", |curve| {
        t_ident(curve, "null_surface");
        for value in [-2.0, 3.0, -4.0, 5.0] {
            t_dbl(curve, value);
        }
        t_ident(curve, "null_surface");
        for value in [-6.0, 7.0, -8.0, 9.0] {
            t_dbl(curve, value);
        }
        t_ident(curve, "nullbs");
        t_dbl(curve, -10.0);
        t_dbl(curve, 11.0);
        t_ident(curve, "nullbs");
        t_dbl(curve, -1.0);
        t_dbl(curve, 2.0);
        t_long(curve, 1);
        t_dbl(curve, 0.25);
        t_long(curve, 0);
        t_long(curve, 2);
        t_dbl(curve, 0.5);
        t_dbl(curve, 0.75);
        curve.push(0x0a);
        push_native_enum(curve, 4);
        curve.extend_from_slice(&generated_curve_block());
        t_dbl(curve, 0.0004);
    })
}

/// The cache form `0` head of the shared cache-first intcurve context: the
/// enum, the solved curve cache, and its fit tolerance.
pub(crate) fn push_solved_cache_first_head(curve: &mut Vec<u8>) {
    push_native_enum(curve, 0);
    curve.extend_from_slice(&generated_curve_block());
    t_dbl(curve, 0.0004);
}

/// Splice one cache-first intcurve record built by `head` and `tail` into the
/// synthetic geometry stream and point edge 10 at it.
pub(crate) fn synthetic_geometry_with_cache_first_curve_smbh(
    subtype: &str,
    head: fn(&mut Vec<u8>),
    tail: impl FnOnce(&mut Vec<u8>),
) -> Vec<u8> {
    with_edge_intcurve(synthetic_geometry_smbh(), subtype, |curve| {
        t_long(curve, 23100);
        head(curve);
        t_ident(curve, "null_surface");
        t_ident(curve, "null_surface");
        t_ident(curve, "nullbs");
        t_ident(curve, "nullbs");
        curve.push(0x0a);
        t_dbl(curve, -1.0);
        curve.push(0x0a);
        t_dbl(curve, 2.0);
        t_long(curve, 0);
        t_long(curve, 0);
        t_long(curve, 0);
        t_long(curve, 7);
        tail(curve);
    })
}

pub(crate) fn synthetic_geometry_with_deformable_curve_smbh(mode: i64) -> Vec<u8> {
    synthetic_geometry_with_cache_first_curve_smbh(
        "defm_int_cur",
        push_solved_cache_first_head,
        |curve| {
            curve.extend_from_slice(&generated_curve_block());
            curve.push(0x0a);
            t_dbl(curve, 0.0);
            curve.push(0x0a);
            t_dbl(curve, 1.0);
            t_long(curve, mode);
            match mode {
                8 => {
                    for vector in [
                        [1.0, 2.0, 3.0],
                        [4.0, 5.0, 6.0],
                        [7.0, 8.0, 9.0],
                        [10.0, 11.0, 12.0],
                    ] {
                        t_vec(curve, vector);
                    }
                    t_long(curve, 2);
                    for value in [-1.0, 0.25, 2.0, 3.5] {
                        t_dbl(curve, value);
                    }
                }
                3 => {
                    for vector in [
                        [1.0, 2.0, 3.0],
                        [4.0, 5.0, 6.0],
                        [7.0, 8.0, 9.0],
                        [10.0, 11.0, 12.0],
                    ] {
                        t_vec(curve, vector);
                    }
                    t_dbl(curve, 0.5);
                    curve.extend_from_slice(&[0x0a, 0x0b, 0x0a]);
                    t_pos(curve, [13.0, 14.0, 15.0]);
                    for vector in [[16.0, 17.0, 18.0], [19.0, 20.0, 21.0]] {
                        t_vec(curve, vector);
                    }
                    t_dbl(curve, 1.5);
                    curve.extend_from_slice(&[0x0b, 0x0a]);
                    for value in [2.5, 3.5, 4.5] {
                        t_dbl(curve, value);
                    }
                    curve.extend_from_slice(&[0x0a, 0x0b, 0x0a, 0x0b, 0x0a]);
                    t_dbl(curve, 5.5);
                    t_long(curve, 6);
                }
                // The tail is mode-specific. A mode outside this set states no
                // tail, and the decode assertion in the calling test then fails.
                _ => {}
            }
        },
    )
}
