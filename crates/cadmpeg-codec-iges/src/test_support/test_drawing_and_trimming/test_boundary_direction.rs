// SPDX-License-Identifier: Apache-2.0
//! Type 144 boundary byte fixtures with stated traversal directions.

use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};

/// A Type 144 face on the plane `z = 0` with the outer boundary `outer`
/// (model curve) and `outer_pcurve` and the inner boundary `inner`, which
/// serves as both its model and its parameter curve.
pub(crate) fn trimmed_plane_with_outer_and_inner(
    outer: &str,
    outer_pcurve: &str,
    inner: &str,
    trimmed_parameters: &str,
) -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(108, 0, "PLANE", "00010000", "108,0,0,1,0,0,0,0,0,0;"),
        OwnedTestEntity::new(106, 63, "OUTMODEL", "00010000", outer),
        OwnedTestEntity::new(106, 63, "OUTPCURV", "00010500", outer_pcurve),
        OwnedTestEntity::new(142, 0, "OUTBOUND", "00010000", "142,0,1,5,3,3;"),
        OwnedTestEntity::new(106, 63, "INMODEL", "00010000", inner),
        OwnedTestEntity::new(106, 63, "INPCURVE", "00010500", inner),
        OwnedTestEntity::new(142, 0, "INBOUND", "00010000", "142,0,1,11,9,3;"),
        OwnedTestEntity::new(144, 0, "ANNULUS", "00000000", trimmed_parameters),
    ])
}

/// A Type 144 face with an explicit outer boundary on the bilinear NURBS
/// patch `S(u, v) = (u, v, 0)` over `[0, 1]²`. `boundary` is the Type 106
/// model curve and also the parameter curve, which the Type 142 entity uses
/// when `with_pcurve` holds.
pub(crate) fn trimmed_nurbs_patch_file(boundary: &str, with_pcurve: bool) -> Vec<u8> {
    let (pcurve, preference) = if with_pcurve { (5, 3) } else { (0, 1) };
    owned_test_file(&[
        OwnedTestEntity::new(
            128,
            0,
            "SURFACE",
            "00010000",
            "128,1,1,1,1,0,0,1,0,0,0,0,1,1,0,0,1,1,1,1,1,1,0,0,0,1,0,0,0,1,0,1,1,0,0,1,0,1;",
        ),
        OwnedTestEntity::new(106, 63, "MODEL", "00010000", boundary),
        OwnedTestEntity::new(106, 63, "PCURVE", "00010500", boundary),
        OwnedTestEntity::new(
            142,
            0,
            "ONSURF",
            "00010000",
            format!("142,0,1,{pcurve},3,{preference};"),
        ),
        OwnedTestEntity::new(144, 0, "TRIMMED", "00000000", "144,1,1,0,7;"),
    ])
}

/// The boundaries of a band on the ring patch `S(u, v) = (P(u), v)` over
/// `[0, 3] × [0, 1]`, where `P` runs the triangle `(1, 0)`, `(−1/2, 1)`,
/// `(−1/2, −1)` at `u = 0, 1, 2` and closes at `u = 3`. The surface is
/// directory entry 1. The ring `v = 0` toward greater `u` is entry 7, and
/// the ring `v = 1` toward smaller `u` is entry 13. Where `bounded`, the
/// rings are Type 141 records, and otherwise Type 142 records. The upper
/// Type 142 states no parameter curve where `upper_pcurve` does not hold.
fn ring_band_entities(bounded: bool, upper_pcurve: bool) -> Vec<OwnedTestEntity> {
    let boundary = |model: u32, pcurve: u32| {
        if bounded {
            (141, format!("141,1,2,1,1,{model},1,1,{pcurve};"))
        } else if pcurve == 0 {
            (142, format!("142,0,1,0,{model},1;"))
        } else {
            (142, format!("142,0,1,{pcurve},{model},2;"))
        }
    };
    let (lower_type, lower) = boundary(3, 5);
    let (upper_type, upper) = boundary(9, if upper_pcurve { 11 } else { 0 });
    vec![
        OwnedTestEntity::new(
            128,
            0,
            "RING",
            "00010000",
            concat!(
                "128,3,1,1,1,1,0,1,0,0,0,0,1,2,3,3,0,0,1,1,1,1,1,1,1,1,1,1,",
                "1,0,0,-0.5,1,0,-0.5,-1,0,1,0,0,1,0,1,-0.5,1,1,-0.5,-1,1,1,0,1,",
                "0,3,0,1;"
            ),
        ),
        OwnedTestEntity::new(
            106,
            12,
            "LOWMODEL",
            "00010000",
            "106,2,4,1,0,0,-0.5,1,0,-0.5,-1,0,1,0,0;",
        ),
        OwnedTestEntity::new(110, 0, "LOWPCURV", "00010500", "110,0,0,0,3,0,0;"),
        OwnedTestEntity::new(lower_type, 0, "LOWBOUND", "00010000", lower),
        OwnedTestEntity::new(
            106,
            12,
            "UPMODEL",
            "00010000",
            "106,2,4,1,0,1,-0.5,-1,1,-0.5,1,1,1,0,1;",
        ),
        OwnedTestEntity::new(110, 0, "UPPCURV", "00010500", "110,3,1,0,0,1,0;"),
        OwnedTestEntity::new(upper_type, 0, "UPBOUND", "00010000", upper),
    ]
}

/// The band of [`ring_band_entities`] with the face record `face` at
/// directory entry 15: a Type 143 face where `bounded`, and otherwise a
/// Type 144 face.
pub(crate) fn ring_band_file(face: &str, bounded: bool, upper_pcurve: bool) -> Vec<u8> {
    let mut entities = ring_band_entities(bounded, upper_pcurve);
    entities.push(OwnedTestEntity::new(
        if bounded { 143 } else { 144 },
        0,
        "BAND",
        "00000000",
        face,
    ));
    owned_test_file(&entities)
}

/// The Type 144 band of [`ring_band_entities`] with the lower ring as its
/// outer boundary, and as inner boundaries the upper ring and a square hole
/// at directory entry 17 that states no parameter curve. The hole runs
/// through `S(u, v)` at `u` in `[0.4, 0.6]` and `v` in `[0.4, 0.6]`. Where
/// `closed` does not hold, the hole stops at its fourth corner.
pub(crate) fn ring_band_with_bare_hole_file(closed: bool) -> Vec<u8> {
    let corners = "0.4,0.4,0.4,0.1,0.6,0.4,0.1,0.6,0.6,0.4,0.4,0.6";
    let hole = if closed {
        format!("106,2,5,{corners},0.4,0.4,0.4;")
    } else {
        format!("106,2,4,{corners};")
    };
    let mut entities = ring_band_entities(false, true);
    entities.extend([
        OwnedTestEntity::new(106, 12, "HOLEMODL", "00010000", hole),
        OwnedTestEntity::new(142, 0, "HOLEBND", "00010000", "142,0,1,0,15,1;"),
        OwnedTestEntity::new(144, 0, "BAND", "00000000", "144,1,1,2,7,13,17;"),
    ]);
    owned_test_file(&entities)
}
