// SPDX-License-Identifier: Apache-2.0

use super::smbh_curves_fixture::synthetic_geometry_with_procedural_curve_smbh;
use super::tokens_fixture::{
    push_native_enum, t_dbl, t_end, t_ident, t_long, t_pos, t_ref, t_subident, t_vec,
};
use crate::test_support::smbh_records::solved_records;

/// The construction of the variable blend that is the first procedural surface
/// of `ir`.
#[track_caller]
pub(crate) fn variable_blend_construction(
    ir: &cadmpeg_ir::CadIr,
) -> cadmpeg_ir::geometry::variable_blends::VariableBlendConstruction {
    let cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::VariableBlend(
        definition_payload,
    ) = ir.geometry.procedural_surfaces[0].definition()
    else {
        panic!("expected variable blend")
    };
    definition_payload.construction().to_raw()
}

pub(crate) fn revolution_intersection(
    name: &str,
    referenced: bool,
    side: usize,
    has_pcurve: bool,
) -> Vec<u8> {
    let mut definition = vec![0x0f];
    t_ident(&mut definition, name);
    if name != "exact_spl_sur" {
        definition.extend(line_block(
            [[13.0, 0.0, 7.0], [13.0, 0.0, 11.0]],
            [7.0, 11.0],
        ));
        t_pos(&mut definition, [0.0, 0.0, 0.0]);
        t_vec(&mut definition, [0.0, 0.0, 1.0]);
    }
    definition.extend(revolution_cache());
    t_dbl(&mut definition, 0.0);
    definition.push(0x10);
    intersection(&definition, [7.0, 11.0], referenced, side, has_pcurve, None)
}

/// The intersection of [`revolution_intersection`] on a cacheless helix
/// surface. The path turns about the Z axis with radius 13 and pitch 12, and
/// the profile line runs along the axis, so `S(u, t) = C(t) + u Z`. The curve
/// is that surface at `t = pi / 6` for `u` from 6 to 10.
pub(crate) fn helix_intersection(circular: bool, referenced: bool, side: usize) -> Vec<u8> {
    helix_intersection_over(circular, referenced, side, None)
}

/// [`helix_intersection`] with the stored parameter `interval`.
pub(crate) fn helix_intersection_over(
    circular: bool,
    referenced: bool,
    side: usize,
    interval: Option<[f64; 2]>,
) -> Vec<u8> {
    let mut definition = vec![0x0f];
    t_ident(
        &mut definition,
        if circular {
            "helix_spl_circ"
        } else {
            "helix_spl_line"
        },
    );
    for value in [0.0, 20.0, 0.0, std::f64::consts::TAU] {
        t_dbl(&mut definition, value);
    }
    if circular {
        t_dbl(&mut definition, 0.0);
    }
    t_dbl(&mut definition, 0.0);
    t_dbl(&mut definition, std::f64::consts::TAU);
    for position in [
        [0.0, 0.0, 0.0],
        [13.0, 0.0, 0.0],
        [0.0, 13.0, 0.0],
        [0.0, 0.0, 12.0],
    ] {
        t_pos(&mut definition, position);
    }
    t_dbl(&mut definition, 0.0);
    t_vec(&mut definition, [0.0, 0.0, 1.0]);
    for sentinel in ["null_surface", "null_surface", "nullbs", "nullbs"] {
        t_ident(&mut definition, sentinel);
    }
    if circular {
        t_dbl(&mut definition, 0.5);
    } else {
        t_pos(&mut definition, [0.0, 0.0, 1.0]);
    }
    definition.push(0x10);
    intersection(&definition, [6.0, 10.0], referenced, side, true, interval)
}

/// An intersection whose support `side` is the spline subtype `definition`,
/// with a linear pcurve from `u[0]` to `u[1]` at `v = pi / 6` and the stored
/// parameter `interval`, or none.
fn intersection(
    definition: &[u8],
    pcurve_u: [f64; 2],
    referenced: bool,
    side: usize,
    has_pcurve: bool,
    interval: Option<[f64; 2]>,
) -> Vec<u8> {
    let mut bytes = synthetic_geometry_with_procedural_curve_smbh();
    let records = solved_records(&bytes);
    let old = records
        .iter()
        .find(|record| record.head() == "intcurve")
        .unwrap();
    let mut curve = Vec::new();
    t_subident(&mut curve, "intcurve");
    t_ident(&mut curve, "curve");
    t_ref(&mut curve, -1);
    t_long(&mut curve, -1);
    t_ref(&mut curve, -1);
    curve.push(0x0f);
    t_ident(&mut curve, "int_int_cur");
    t_long(&mut curve, 23917);
    push_native_enum(&mut curve, 0);
    curve.extend(line_block(
        [
            [13.0 * angle().cos(), 13.0 * angle().sin(), 7.0],
            [13.0 * angle().cos(), 13.0 * angle().sin(), 11.0],
        ],
        [0.0, 1.0],
    ));
    t_dbl(&mut curve, 0.0);
    let mut scope = 0..0;
    for slot in 0..2 {
        if slot != side {
            t_ident(&mut curve, "null_surface");
            continue;
        }
        t_ident(&mut curve, "spline");
        curve.push(0x0b);
        scope = curve.len()..curve.len() + definition.len();
        curve.extend_from_slice(definition);
        curve.extend([0x0b; 4]);
    }
    for slot in 0..2 {
        if slot == side && has_pcurve {
            t_ident(&mut curve, "nubs");
            t_long(&mut curve, 1);
            push_native_enum(&mut curve, 0);
            t_long(&mut curve, 2);
            for parameter in [0.0, 1.0] {
                t_dbl(&mut curve, parameter);
                t_long(&mut curve, 1);
            }
            for u in pcurve_u {
                t_dbl(&mut curve, u);
                t_dbl(&mut curve, angle());
            }
        } else {
            t_ident(&mut curve, "nullbs");
        }
    }
    match interval {
        None => curve.extend([0x0b; 2]),
        Some(bounds) => {
            for bound in bounds {
                curve.push(0x0a);
                t_dbl(&mut curve, bound);
            }
        }
    }
    for _ in 0..4 {
        t_long(&mut curve, 0);
    }
    curve.push(0x10);
    t_end(&mut curve);
    if referenced {
        let target = curve[scope.clone()].to_vec();
        let mut reference = vec![0x0f];
        t_ident(&mut reference, "ref");
        t_long(&mut reference, 1);
        reference.push(0x10);
        curve.splice(scope, reference);
        let mut support = Vec::new();
        t_subident(&mut support, "spline");
        t_ident(&mut support, "surface");
        t_ref(&mut support, -1);
        t_long(&mut support, -1);
        t_ref(&mut support, -1);
        support.extend(target);
        t_end(&mut support);
        bytes.splice(
            old.offset..old.offset + old.len,
            curve.into_iter().chain(support),
        );
    } else {
        bytes.splice(old.offset..old.offset + old.len, curve);
    }
    bytes
}

fn angle() -> f64 {
    std::f64::consts::FRAC_PI_6
}

fn line_block(points: [[f64; 3]; 2], domain: [f64; 2]) -> Vec<u8> {
    let mut bytes = Vec::new();
    t_ident(&mut bytes, "nubs");
    t_long(&mut bytes, 1);
    push_native_enum(&mut bytes, 0);
    t_long(&mut bytes, 2);
    for parameter in domain {
        t_dbl(&mut bytes, parameter);
        t_long(&mut bytes, 1);
    }
    for point in points {
        for value in point {
            t_dbl(&mut bytes, value);
        }
    }
    bytes
}

fn revolution_cache() -> Vec<u8> {
    let mut bytes = Vec::new();
    t_ident(&mut bytes, "nurbs");
    t_long(&mut bytes, 1);
    t_long(&mut bytes, 2);
    for _ in 0..4 {
        push_native_enum(&mut bytes, 0);
    }
    t_long(&mut bytes, 2);
    t_long(&mut bytes, 2);
    for (domain, multiplicity) in [([7.0, 11.0], 1), ([0.0, std::f64::consts::FRAC_PI_2], 2)] {
        for parameter in domain {
            t_dbl(&mut bytes, parameter);
            t_long(&mut bytes, multiplicity);
        }
    }
    for (x, y, weight) in [
        (13.0, 0.0, 1.0),
        (13.0, 13.0, std::f64::consts::FRAC_1_SQRT_2),
        (0.0, 13.0, 1.0),
    ] {
        for z in [7.0, 11.0] {
            for value in [x, y, z, weight] {
                t_dbl(&mut bytes, value);
            }
        }
    }
    bytes
}
