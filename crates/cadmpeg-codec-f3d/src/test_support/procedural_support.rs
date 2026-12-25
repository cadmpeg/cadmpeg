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
    intersection(
        &definition,
        &support_line(),
        [7.0, 11.0],
        referenced,
        side,
        has_pcurve,
        None,
    )
}

/// The profile of a [`helix_intersection`] support.
#[derive(Clone, Copy, Debug)]
pub(crate) enum HelixProfile {
    Line,
    Circle(CircularHelix),
}

/// The stored values that decide the chart of a `helix_spl_circ`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CircularHelix {
    pub(crate) angle: f64,
    pub(crate) radius: f64,
    pub(crate) apex_factor: f64,
    pub(crate) path_start: f64,
    pub(crate) left_handed: bool,
}

impl CircularHelix {
    /// A right-handed surface whose chart is settled.
    pub(crate) const SETTLED: Self = Self {
        angle: 0.0,
        radius: 0.5,
        apex_factor: 0.0,
        path_start: 0.0,
        left_handed: false,
    };
}

/// An intersection on a cacheless helix surface whose path turns about the Z
/// axis with radius 13 and pitch 12. The curve lies at `t = pi / 6`.
///
/// A line profile runs along the axis, so `S(u, t) = C(t) + u Z`, and the
/// curve has `u` from 6 to 10. On a circle profile the curve is the quarter
/// circle about `C(t)` from the point nearest the axis to the point farthest
/// along Z, with `u` from 0 to `pi / 2`.
pub(crate) fn helix_intersection(profile: HelixProfile, referenced: bool, side: usize) -> Vec<u8> {
    helix_intersection_over(profile, referenced, side, None)
}

/// [`helix_intersection`] with the stored parameter `interval`.
pub(crate) fn helix_intersection_over(
    profile: HelixProfile,
    referenced: bool,
    side: usize,
    interval: Option<[f64; 2]>,
) -> Vec<u8> {
    let (name, profile_range, path_start, apex_factor, minor) = match profile {
        HelixProfile::Line => ("helix_spl_line", [0.0, 20.0], 0.0, 0.0, 13.0),
        HelixProfile::Circle(circle) => (
            "helix_spl_circ",
            [-std::f64::consts::PI, std::f64::consts::PI],
            circle.path_start,
            circle.apex_factor,
            if circle.left_handed { -13.0 } else { 13.0 },
        ),
    };
    let path_range = [path_start, path_start + std::f64::consts::TAU];
    let mut definition = vec![0x0f];
    t_ident(&mut definition, name);
    for value in profile_range.into_iter().chain(path_range) {
        t_dbl(&mut definition, value);
    }
    if let HelixProfile::Circle(circle) = profile {
        t_dbl(&mut definition, circle.angle);
    }
    for value in path_range {
        t_dbl(&mut definition, value);
    }
    for position in [
        [0.0, 0.0, 0.0],
        [13.0, 0.0, 0.0],
        [0.0, minor, 0.0],
        [0.0, 0.0, 12.0],
    ] {
        t_pos(&mut definition, position);
    }
    t_dbl(&mut definition, apex_factor);
    t_vec(&mut definition, [0.0, 0.0, 1.0]);
    for sentinel in ["null_surface", "null_surface", "nullbs", "nullbs"] {
        t_ident(&mut definition, sentinel);
    }
    let (curve, pcurve_u) = match profile {
        HelixProfile::Line => {
            t_pos(&mut definition, [0.0, 0.0, 1.0]);
            (support_line(), [6.0, 10.0])
        }
        HelixProfile::Circle(circle) => {
            t_dbl(&mut definition, circle.radius);
            (
                quarter_arc(circle.left_handed),
                [0.0, std::f64::consts::FRAC_PI_2],
            )
        }
    };
    definition.push(0x10);
    intersection(
        &definition,
        &curve,
        pcurve_u,
        referenced,
        side,
        true,
        interval,
    )
}

/// The solved curve of a line-profile or revolution support.
fn support_line() -> Vec<u8> {
    line_block(
        [
            [13.0 * angle().cos(), 13.0 * angle().sin(), 7.0],
            [13.0 * angle().cos(), 13.0 * angle().sin(), 11.0],
        ],
        [0.0, 1.0],
    )
}

/// The rational quarter circle of radius 0.5 about the path point `C(pi / 6)`
/// at height 1, from distance 12.5 at height 1 to distance 13 at height 1.5.
fn quarter_arc(left_handed: bool) -> Vec<u8> {
    let mut bytes = Vec::new();
    t_ident(&mut bytes, "nurbs");
    t_long(&mut bytes, 2);
    push_native_enum(&mut bytes, 0);
    t_long(&mut bytes, 2);
    for parameter in [0.0, 1.0] {
        t_dbl(&mut bytes, parameter);
        t_long(&mut bytes, 2);
    }
    let sine = if left_handed {
        -angle().sin()
    } else {
        angle().sin()
    };
    for (distance, height, weight) in [
        (12.5, 1.0, 1.0),
        (12.5, 1.5, std::f64::consts::FRAC_1_SQRT_2),
        (13.0, 1.5, 1.0),
    ] {
        for value in [distance * angle().cos(), distance * sine, height, weight] {
            t_dbl(&mut bytes, value);
        }
    }
    bytes
}

/// An intersection with the solved curve block `solved` whose support `side` is
/// the spline subtype `definition`, with a linear pcurve from `u[0]` to `u[1]`
/// at `v = pi / 6` and the stored parameter `interval`, or none.
fn intersection(
    definition: &[u8],
    solved: &[u8],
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
    curve.extend_from_slice(solved);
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
