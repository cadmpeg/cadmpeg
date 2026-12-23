// SPDX-License-Identifier: Apache-2.0
//! Bounded intersections of cylinders and parallel-axis cones.

pub(super) mod bounded;

use cadmpeg_core::{decode::DecodeContext, CodecError};
use cadmpeg_ir::geometry::{
    analytic::CylinderSurface,
    nurbs::NurbsCurve,
    pcurve::{PcurveGeometry, PolarNurbsPole, PolarPcurveNurbs},
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::{Point2, Point3};

use crate::curve::TwoChartPcurveSamples;
use crate::decode::analytic::vertices::{finite_model_point, model_points_agree};
use crate::vecmath::{add, cross, dot, normalize, scale};

const EPS_AXIS: f64 = 1.0e-9;
const EPS_POSITION: f64 = 1.0e-9;
const EPS_PARAMETER: f64 = 1.0e-10;
const EPS_CYLINDER_AXIS_PARALLEL_SQUARED: f64 = 1.0e-12;
const EPS_STORED_SAMPLE: f64 = 1.0e-5;

type Homogeneous = [f64; 4];

fn subtract(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}

fn split(points: [Homogeneous; 5], t: f64) -> ([Homogeneous; 5], [Homogeneous; 5]) {
    let mut level = points;
    let mut left = [[0.0; 4]; 5];
    let mut right = [[0.0; 4]; 5];
    left[0] = level[0];
    right[4] = level[4];
    for depth in 1..5 {
        for index in 0..5 - depth {
            level[index] = std::array::from_fn(|axis| {
                (1.0 - t).mul_add(level[index][axis], t * level[index + 1][axis])
            });
        }
        left[depth] = level[0];
        right[4 - depth] = level[4 - depth];
    }
    (left, right)
}

fn bernstein(power: [f64; 5]) -> [f64; 5] {
    let [constant, linear, quadratic, cubic, quartic] = power;
    [
        constant,
        constant + linear / 4.0,
        constant + linear / 2.0 + quadratic / 6.0,
        constant + 3.0 * linear / 4.0 + quadratic / 2.0 + cubic / 4.0,
        constant + linear + quadratic + cubic + quartic,
    ]
}

fn agrees(first: [f64; 3], second: [f64; 3]) -> bool {
    finite_model_point(first)
        .zip(finite_model_point(second))
        .is_some_and(|(a, b)| model_points_agree(a, b))
}

fn branch_sign(values: impl Iterator<Item = f64>, tolerance: f64) -> Option<f64> {
    let mut sign = None;
    for value in values {
        if value.abs() <= tolerance {
            continue;
        }
        let candidate = value.signum();
        if sign.is_some_and(|previous| previous != candidate) {
            return None;
        }
        sign = Some(candidate);
    }
    sign
}

fn bounded_curve(
    first: &CylinderSurface,
    second: &CylinderSurface,
    samples: &[[f64; 3]],
    endpoints: [[f64; 3]; 2],
) -> Option<NurbsCurve> {
    if samples.len() < 3 {
        return None;
    }
    let (small, large) = if first.radius().get() < second.radius().get() {
        (first, second)
    } else {
        (second, first)
    };
    let r = small.radius().get();
    let big_r = large.radius().get();
    let difference = big_r - r;
    (difference > 0.0).then_some(())?;
    let axis: [f64; 3] = (*small.frame().axis().as_raw()).into();
    let transverse: [f64; 3] = (*large.frame().axis().as_raw()).into();
    (dot(axis, transverse).abs() <= EPS_AXIS).then_some(())?;
    let small_origin: [f64; 3] = small.origin().get().into();
    let big_origin: [f64; 3] = large.origin().get().into();
    let displacement = subtract(small_origin, big_origin);
    let mut normal = normalize(<[f64; 3]>::from(
        cadmpeg_ir::math::Vector3::from(axis).cross(cadmpeg_ir::math::Vector3::from(transverse)),
    ))?;
    let signed_offset = dot(displacement, normal);
    if signed_offset < 0.0 {
        normal = scale(normal, -1.0);
    }
    let offset = signed_offset.abs();
    let tolerance = EPS_POSITION * big_r.max(offset).max(1.0);
    ((offset - difference).abs() <= tolerance).then_some(())?;
    let base = add(big_origin, scale(transverse, dot(displacement, transverse)));
    let axial_sign = branch_sign(
        samples.iter().map(|p| dot(subtract(*p, base), axis)),
        tolerance,
    )?;
    let transverse_sign = branch_sign(
        samples.iter().map(|p| dot(subtract(*p, base), transverse)),
        tolerance,
    )?;
    let axis = scale(axis, axial_sign);
    let transverse = scale(transverse, transverse_sign);
    let parameter = |point: [f64; 3]| {
        let local = subtract(point, base);
        let cosine = (dot(local, normal) - offset) / r;
        let sine = dot(local, transverse) / r;
        ((-1.0 - EPS_AXIS..=1.0 + EPS_AXIS).contains(&cosine) && sine >= -EPS_AXIS).then_some(())?;
        let denominator = 1.0 + cosine;
        (denominator > EPS_PARAMETER).then_some(())?;
        let t = sine.max(0.0) / denominator;
        let q = difference.sqrt() * t / ((big_r + difference * t * t).sqrt() + big_r.sqrt());
        (q.is_finite() && (0.0..1.0).contains(&q)).then_some(q)
    };
    let first_q = parameter(*samples.first()?)?;
    let last_q = parameter(*samples.last()?)?;
    ((last_q - first_q).abs() > EPS_PARAMETER).then_some(())?;
    let increasing = last_q > first_q;
    let mut previous = first_q;
    for point in samples.iter().skip(1) {
        let next = parameter(*point)?;
        if (increasing && next <= previous + EPS_PARAMETER)
            || (!increasing && next >= previous - EPS_PARAMETER)
        {
            return None;
        }
        previous = next;
    }
    let sample_ends = [*samples.first()?, *samples.last()?];
    let reverse = match [
        agrees(sample_ends[0], endpoints[0]) && agrees(sample_ends[1], endpoints[1]),
        agrees(sample_ends[0], endpoints[1]) && agrees(sample_ends[1], endpoints[0]),
    ] {
        [true, false] => !increasing,
        [false, true] => increasing,
        _ => return None,
    };
    let q0 = first_q.min(last_q);
    let q1 = first_q.max(last_q);
    let k = (big_r / difference).sqrt();
    for point in samples {
        let q = parameter(*point)?;
        let q2 = q * q;
        let denominator = 1.0 + (4.0 * k * k - 2.0) * q2 + q2 * q2;
        let cosine = (1.0 - (2.0 + 4.0 * k * k) * q2 + q2 * q2) / denominator;
        let sine = 4.0 * k * q * (1.0 - q2) / denominator;
        let along = 4.0 * big_r * (r / difference).sqrt() * q * (1.0 + q2) / denominator;
        let expected = add(
            add(base, scale(normal, offset + r * cosine)),
            add(scale(transverse, r * sine), scale(axis, along)),
        );
        agrees(*point, expected).then_some(())?;
    }
    let denominator = [1.0, 0.0, 4.0 * k * k - 2.0, 0.0, 1.0];
    let cosine = [1.0, 0.0, -2.0 - 4.0 * k * k, 0.0, 1.0];
    let sine = [0.0, 4.0 * k, 0.0, -4.0 * k, 0.0];
    let axial = [
        0.0,
        4.0 * big_r * (r / difference).sqrt(),
        0.0,
        4.0 * big_r * (r / difference).sqrt(),
        0.0,
    ];
    let weight = bernstein(denominator);
    let coordinates: [[f64; 5]; 3] = std::array::from_fn(|component| {
        bernstein(std::array::from_fn(|i| {
            base[component] * denominator[i]
                + normal[component] * (offset * denominator[i] + r * cosine[i])
                + transverse[component] * r * sine[i]
                + axis[component] * axial[i]
        }))
    });
    let controls: [Homogeneous; 5] = std::array::from_fn(|i| {
        [
            coordinates[0][i],
            coordinates[1][i],
            coordinates[2][i],
            weight[i],
        ]
    });
    let (_, right) = split(controls, q0);
    let (mut interval, _) = split(right, (q1 - q0) / (1.0 - q0));
    if reverse {
        interval.reverse();
    }
    let mut poles = Vec::new();
    let mut weights = Vec::new();
    for [x, y, z, w] in interval {
        (w.is_finite() && w > 0.0).then_some(())?;
        poles.push(Point3::new(x / w, y / w, z / w));
        weights.push(w);
    }
    NurbsCurve::from_lanes(
        4,
        vec![0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0],
        poles,
        Some(weights),
        false,
    )
    .ok()
}

fn equal_cylinder_curve(
    first: &CylinderSurface,
    second: &CylinderSurface,
    samples: &[[f64; 3]],
    endpoints: [[f64; 3]; 2],
) -> Option<NurbsCurve> {
    (samples.len() >= 3).then_some(())?;
    let radius = first.radius().get();
    let tolerance = EPS_POSITION * radius.max(1.0);
    ((radius - second.radius().get()).abs() <= tolerance).then_some(())?;
    let first_axis: [f64; 3] = (*first.frame().axis().as_raw()).into();
    let second_axis: [f64; 3] = (*second.frame().axis().as_raw()).into();
    let axis_dot = dot(first_axis, second_axis);
    let denominator = 1.0 - axis_dot * axis_dot;
    (denominator > EPS_AXIS).then_some(())?;
    let normal = normalize(<[f64; 3]>::from(
        cadmpeg_ir::math::Vector3::from(first_axis)
            .cross(cadmpeg_ir::math::Vector3::from(second_axis)),
    ))?;
    let first_origin: [f64; 3] = first.origin().get().into();
    let second_origin: [f64; 3] = second.origin().get().into();
    let displacement = subtract(second_origin, first_origin);
    (dot(displacement, normal).abs() <= tolerance).then_some(())?;
    let along_first =
        (dot(displacement, first_axis) - axis_dot * dot(displacement, second_axis)) / denominator;
    let center = add(first_origin, scale(first_axis, along_first));
    let local = |point: [f64; 3]| {
        let displacement = subtract(point, center);
        [
            dot(displacement, first_axis),
            dot(displacement, second_axis),
            dot(displacement, normal),
        ]
    };
    let branch = branch_sign(
        samples.iter().map(|point| {
            let [first, second, _] = local(*point);
            first * second
        }),
        tolerance * tolerance,
    )?;
    let radial_scale = (1.0 + branch * axis_dot) / denominator.sqrt();
    let mut angles = samples.iter().map(|point| {
        let [first, second, normal] = local(*point);
        let radial = first / radial_scale;
        ((second - branch * first).abs() <= tolerance
            && (radial.hypot(normal) - radius).abs() <= tolerance)
            .then_some(normal.atan2(radial))
    });
    let start = angles.next()??;
    let mut previous = start;
    let mut sweep = 0.0;
    let mut direction = None;
    for angle in angles {
        let angle = angle?;
        let step = (angle - previous + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU)
            - std::f64::consts::PI;
        (step.abs() > EPS_PARAMETER).then_some(())?;
        if direction.is_some_and(|sign| sign != step.signum()) {
            return None;
        }
        direction = Some(step.signum());
        sweep += step;
        previous = angle;
    }
    (sweep.abs() < std::f64::consts::PI - EPS_PARAMETER).then_some(())?;
    let sample_endpoints = [*samples.first()?, *samples.last()?];
    let (start, sweep) = match [
        agrees(sample_endpoints[0], endpoints[0]) && agrees(sample_endpoints[1], endpoints[1]),
        agrees(sample_endpoints[0], endpoints[1]) && agrees(sample_endpoints[1], endpoints[0]),
    ] {
        [true, false] => (start, sweep),
        [false, true] => (start + sweep, -sweep),
        _ => return None,
    };
    let radial = scale(
        add(first_axis, scale(second_axis, branch)),
        1.0 / denominator.sqrt(),
    );
    let point = |angle: f64, weight: f64| {
        add(
            center,
            scale(
                add(scale(radial, angle.cos()), scale(normal, angle.sin())),
                radius / weight,
            ),
        )
    };
    let weight = (sweep / 2.0).cos();
    (weight > 0.0).then_some(())?;
    let poles = [
        point(start, 1.0),
        point(start + sweep / 2.0, weight),
        point(start + sweep, 1.0),
    ]
    .map(|[x, y, z]| Point3::new(x, y, z));
    NurbsCurve::from_lanes(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        poles.to_vec(),
        Some(vec![1.0, weight, 1.0]),
        false,
    )
    .ok()
}

pub(super) fn projected_pcurve(
    surface: &SurfaceGeometry,
    geometry: &CurveGeometry,
) -> Option<PcurveGeometry> {
    let (origin, axis, reference): ([f64; 3], [f64; 3], [f64; 3]) = match surface {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) => (
            cylinder.origin().get().into(),
            (*cylinder.frame().axis().as_raw()).into(),
            (*cylinder.frame().reference().as_raw()).into(),
        ),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone))
            if (cone.ratio().get() - 1.0).abs() <= EPS_POSITION =>
        {
            (
                cone.origin().get().into(),
                (*cone.frame().axis().as_raw()).into(),
                (*cone.frame().reference().as_raw()).into(),
            )
        }
        _ => return None,
    };
    let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)) = geometry else {
        return None;
    };
    let transverse = <[f64; 3]>::from(
        cadmpeg_ir::math::Vector3::from(axis).cross(cadmpeg_ir::math::Vector3::from(reference)),
    );
    let poles: Vec<_> = curve
        .control_points()
        .into_iter()
        .map(|point| {
            let relative = subtract(point.get().into(), origin);
            PolarNurbsPole {
                radial: Point2::new(dot(relative, reference), dot(relative, transverse)),
                axial: dot(relative, axis),
            }
        })
        .collect();
    let weights: Vec<_> = match curve.weights() {
        Some(weights) => weights
            .into_iter()
            .map(cadmpeg_ir::scalar::NonZeroReal::get)
            .collect(),
        None => vec![1.0; poles.len()],
    };
    weights.iter().all(|weight| *weight > 0.0).then_some(())?;
    let has_negative_radial = poles.iter().any(|pole| pole.radial.v < 0.0);
    let has_positive_radial = poles.iter().any(|pole| pole.radial.v > 0.0);
    for pole in &poles {
        if pole.radial.v == 0.0
            && pole.radial.u <= 0.0
            && has_negative_radial
            && has_positive_radial
        {
            return None;
        }
    }
    let crosses_negative_radial_axis =
        |first: &PolarNurbsPole<Point2, f64>, second: &PolarNurbsPole<Point2, f64>| {
            let (lower, upper) = if first.radial.v < 0.0 && second.radial.v > 0.0 {
                (first, second)
            } else if second.radial.v < 0.0 && first.radial.v > 0.0 {
                (second, first)
            } else {
                return false;
            };
            let denominator = upper.radial.v - lower.radial.v;
            let fraction = -lower.radial.v / denominator;
            let crossing = (upper.radial.u - lower.radial.u).mul_add(fraction, lower.radial.u);
            !denominator.is_finite() || !crossing.is_finite() || crossing <= 0.0
        };
    let mut adjacent = poles.windows(2).peekable();
    if adjacent.any(|pair| crosses_negative_radial_axis(&pair[0], &pair[1])) {
        return None;
    }
    if curve.periodic() && poles.len() > 1 {
        let first = &poles[0];
        let last = &poles[poles.len() - 1];
        if crosses_negative_radial_axis(last, first) {
            return None;
        }
    }
    // A pole on the negative radial axis keeps the angle branch of the
    // non-zero poles so atan2 stays continuous up to +pi or down to -pi.
    let zero_radial_sign = if has_negative_radial && !has_positive_radial {
        -0.0
    } else {
        0.0
    };
    let poles: Vec<_> = poles
        .into_iter()
        .map(|pole| PolarNurbsPole {
            radial: if pole.radial.v == 0.0 && pole.radial.u <= 0.0 {
                Point2::new(pole.radial.u, zero_radial_sign)
            } else {
                pole.radial
            },
            axial: pole.axial,
        })
        .collect();
    let nurbs = PolarPcurveNurbs::from_lanes(
        curve.degree(),
        curve.knots().as_slice().to_vec(),
        poles,
        Some(weights),
        curve.periodic(),
    )
    .ok()?;
    Some(PcurveGeometry::PolarNurbs { nurbs })
}

#[derive(Clone, Copy)]
struct CylinderFrame {
    origin: [f64; 3],
    axis: [f64; 3],
    reference: [f64; 3],
    transverse: [f64; 3],
    radius: f64,
}

impl CylinderFrame {
    fn of(cylinder: &CylinderSurface) -> Self {
        let origin: [f64; 3] = cylinder.origin().get().into();
        let axis: [f64; 3] = (*cylinder.frame().axis().as_raw()).into();
        let reference: [f64; 3] = (*cylinder.frame().reference().as_raw()).into();
        let transverse = <[f64; 3]>::from(
            cadmpeg_ir::math::Vector3::from(axis).cross(cadmpeg_ir::math::Vector3::from(reference)),
        );
        Self {
            origin,
            axis,
            reference,
            transverse,
            radius: cylinder.radius().get(),
        }
    }
}

struct IntersectionBranch {
    parameter: CylinderFrame,
    other: CylinderFrame,
    a: [f64; 3],
    a_norm_squared: f64,
    sign: f64,
}

impl IntersectionBranch {
    fn point_and_tangent(&self, theta: f64) -> Option<([f64; 3], [f64; 3])> {
        let (sin, cos) = theta.sin_cos();
        let radial = add(
            scale(self.parameter.reference, cos),
            scale(self.parameter.transverse, sin),
        );
        let base = add(self.parameter.origin, scale(radial, self.parameter.radius));
        let radial_derivative = add(
            scale(self.parameter.reference, -sin),
            scale(self.parameter.transverse, cos),
        );
        let base_derivative = scale(radial_derivative, self.parameter.radius);
        let displacement = subtract(base, self.other.origin);
        let axial_displacement = dot(displacement, self.other.axis);
        let planar: [f64; 3] = std::array::from_fn(|index| {
            displacement[index] - axial_displacement * self.other.axis[index]
        });
        let linear = dot(planar, self.a);
        let constant = dot(planar, planar) - self.other.radius * self.other.radius;
        let discriminant = linear * linear - self.a_norm_squared * constant;
        if discriminant <= 0.0 || !discriminant.is_finite() {
            return None;
        }
        let root = discriminant.sqrt();
        let axial = (-linear + self.sign * root) / self.a_norm_squared;
        let point = add(base, scale(self.parameter.axis, axial));
        let derivative_axial_other = dot(base_derivative, self.other.axis);
        let planar_derivative: [f64; 3] = std::array::from_fn(|index| {
            base_derivative[index] - derivative_axial_other * self.other.axis[index]
        });
        let linear_derivative = dot(planar_derivative, self.a);
        let constant_derivative = 2.0 * dot(planar, planar_derivative);
        let discriminant_derivative =
            2.0 * linear * linear_derivative - self.a_norm_squared * constant_derivative;
        let axial_derivative = (-linear_derivative
            + self.sign * discriminant_derivative / (2.0 * root))
            / self.a_norm_squared;
        let tangent = add(
            base_derivative,
            scale(self.parameter.axis, axial_derivative),
        );
        Some((point, tangent))
    }
}

/// Sample carrier for a general non-tangent cylinder-cylinder intersection.
///
/// The intersection is parameterized by the smaller cylinder's angle. Its
/// exact implicit points generate a dense clamped cubic B-spline which is
/// accepted only when every stored sample lies on it and its dense midpoints
/// stay on both cylinders within the projection tolerance.
fn general_cylinder_curve(
    ctx: &DecodeContext<'_>,
    first: &CylinderSurface,
    second: &CylinderSurface,
    samples: &[[f64; 3]],
    endpoints: [[f64; 3]; 2],
) -> Result<Option<NurbsCurve>, CodecError> {
    if samples.len() < 2 {
        return Ok(None);
    }
    let first_frame = CylinderFrame::of(first);
    let second_frame = CylinderFrame::of(second);
    let (parameter, other) = if first_frame.radius <= second_frame.radius {
        (first_frame, second_frame)
    } else {
        (second_frame, first_frame)
    };
    let equal_radius = (parameter.radius - other.radius).abs()
        <= EPS_POSITION * parameter.radius.max(other.radius).max(1.0);
    if let Some(curve) = general_cylinder_curve_on(ctx, parameter, other, samples, endpoints)? {
        return Ok(Some(curve));
    }
    if equal_radius {
        return general_cylinder_curve_on(ctx, other, parameter, samples, endpoints);
    }
    Ok(None)
}

fn general_cylinder_curve_on(
    ctx: &DecodeContext<'_>,
    parameter: CylinderFrame,
    other: CylinderFrame,
    samples: &[[f64; 3]],
    endpoints: [[f64; 3]; 2],
) -> Result<Option<NurbsCurve>, CodecError> {
    let axis_dot = dot(parameter.axis, other.axis);
    let a: [f64; 3] =
        std::array::from_fn(|index| parameter.axis[index] - axis_dot * other.axis[index]);
    let a_norm_squared = dot(a, a);
    if a_norm_squared <= EPS_CYLINDER_AXIS_PARALLEL_SQUARED || !a_norm_squared.is_finite() {
        return Ok(None);
    }
    let model_scale = samples
        .iter()
        .flatten()
        .chain(parameter.origin.iter())
        .chain(other.origin.iter())
        .chain([parameter.radius, other.radius].iter())
        .map(|value| value.abs())
        .fold(1.0, f64::max);
    let root_tolerance = 4.0 * EPS_POSITION * model_scale;
    let mut angles = Vec::with_capacity(samples.len());
    let mut previous: Option<f64> = None;
    for point in samples {
        if !point.iter().all(|value| value.is_finite()) {
            return Ok(None);
        }
        let relative = subtract(*point, parameter.origin);
        let raw = dot(relative, parameter.transverse).atan2(dot(relative, parameter.reference));
        let angle = match previous {
            None => raw,
            Some(previous) => {
                let mut step = (raw - previous).rem_euclid(std::f64::consts::TAU);
                if step > std::f64::consts::PI {
                    step -= std::f64::consts::TAU;
                }
                previous + step
            }
        };
        if !angle.is_finite() {
            return Ok(None);
        }
        angles.push(angle);
        previous = Some(angle);
    }
    let mut direction = 0.0;
    for pair in angles.windows(2) {
        let delta = pair[1] - pair[0];
        if delta.abs() <= EPS_PARAMETER {
            return Ok(None);
        }
        let sign = delta.signum();
        if direction != 0.0 && sign != direction {
            return Ok(None);
        }
        direction = sign;
    }
    let mut selected = None;
    for sign in [1.0, -1.0] {
        let branch = IntersectionBranch {
            parameter,
            other,
            a,
            a_norm_squared,
            sign,
        };
        let matches = angles.iter().zip(samples).all(|(angle, sample)| {
            let Some((point, _)) = branch.point_and_tangent(*angle) else {
                return false;
            };
            let axial_difference = dot(subtract(point, *sample), parameter.axis).abs();
            axial_difference.is_finite() && axial_difference <= root_tolerance
        });
        if matches {
            if selected.is_some() {
                return Ok(None);
            }
            selected = Some(branch);
        }
    }
    let Some(branch) = selected else {
        return Ok(None);
    };
    let Some(&last_sample) = samples.last() else {
        return Ok(None);
    };
    let forward = agrees(samples[0], endpoints[0]) && agrees(last_sample, endpoints[1]);
    let reversed = agrees(samples[0], endpoints[1]) && agrees(last_sample, endpoints[0]);
    let ordered_angles: Vec<f64> = match (forward, reversed) {
        (true, false) => angles.clone(),
        (false, true) => angles.iter().rev().copied().collect(),
        _ => return Ok(None),
    };
    let ordered_samples: Vec<[f64; 3]> = match (forward, reversed) {
        (true, false) => samples.to_vec(),
        (false, true) => samples.iter().rev().copied().collect(),
        _ => return Ok(None),
    };
    let start_angle = ordered_angles[0];
    let Some(&end_angle) = ordered_angles.last() else {
        return Ok(None);
    };
    let span = end_angle - start_angle;
    if !span.is_finite() || span.abs() <= EPS_PARAMETER {
        return Ok(None);
    }
    for intervals in [128usize, 256, 512] {
        let count = intervals + 1;
        let Ok(intervals_f64) = u32::try_from(intervals).map(f64::from) else {
            return Ok(None);
        };
        let mut points = ctx.alloc_filled(count, [0.0; 3], "Creo cylinder intersection points")?;
        let mut parameters =
            ctx.alloc_filled(count, 0.0, "Creo cylinder intersection parameters")?;
        let mut first_tangent = [0.0; 3];
        let mut last_tangent = [0.0; 3];
        let mut valid = true;
        for index in 0..count {
            let Some(index_f64) = u32::try_from(index).ok().map(f64::from) else {
                return Ok(None);
            };
            let t = index_f64 / intervals_f64;
            let theta = start_angle + span * t;
            let Some((point, tangent)) = branch.point_and_tangent(theta) else {
                valid = false;
                break;
            };
            if !point
                .iter()
                .chain(tangent.iter())
                .all(|value| value.is_finite())
            {
                valid = false;
                break;
            }
            points[index] = point;
            parameters[index] = t;
            if index == 0 {
                first_tangent = tangent;
            }
            if index == intervals {
                last_tangent = tangent;
            }
        }
        if !valid {
            return Ok(None);
        }
        let endpoint_derivatives = [scale(first_tangent, span), scale(last_tangent, span)];
        let Some(curve) = crate::decode::sweep::nurbs::interpolation_nurbs_curve(
            ctx,
            &points,
            &parameters,
            endpoint_derivatives,
        )?
        else {
            return Ok(None);
        };
        let solved = SolvedCurveGeometry::Nurbs(curve);
        let mut accepted = true;
        for (angle, sample) in ordered_angles.iter().zip(&ordered_samples) {
            let t = (angle - start_angle) / span;
            let Some(point) =
                cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                    cadmpeg_ir::eval::decode::curve_point_solved(ctx, &solved, t),
                )?)?
            else {
                accepted = false;
                break;
            };
            let point = point.get();
            if !agrees_within([point.x, point.y, point.z], *sample, EPS_STORED_SAMPLE) {
                accepted = false;
                break;
            }
        }
        if accepted {
            for index in 0..intervals {
                let Some(index_f64) = u32::try_from(index).ok().map(f64::from) else {
                    return Ok(None);
                };
                let t = (index_f64 + 0.5) / intervals_f64;
                let Some(point) =
                    cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                        cadmpeg_ir::eval::decode::curve_point_solved(ctx, &solved, t),
                    )?)?
                else {
                    accepted = false;
                    break;
                };
                let point = point.get();
                let point: [f64; 3] = [point.x, point.y, point.z];
                let local_scale = point.into_iter().map(f64::abs).fold(model_scale, f64::max);
                let tolerance = 0.1 * EPS_POSITION * local_scale;
                let on_cylinders = [&parameter, &other].into_iter().all(|cylinder| {
                    let relative = subtract(point, cylinder.origin);
                    let axial = dot(relative, cylinder.axis);
                    let radial = subtract(relative, scale(cylinder.axis, axial));
                    let distance = dot(radial, radial).sqrt();
                    distance.is_finite() && (distance - cylinder.radius).abs() <= tolerance
                });
                if !on_cylinders {
                    accepted = false;
                    break;
                }
            }
        }
        if accepted {
            let SolvedCurveGeometry::Nurbs(curve) = solved else {
                return Ok(None);
            };
            return Ok(Some(curve));
        }
    }
    Ok(None)
}

fn agrees_within(first: [f64; 3], second: [f64; 3], tolerance: f64) -> bool {
    let scale = first
        .iter()
        .chain(second.iter())
        .map(|value| value.abs())
        .fold(1.0, f64::max);
    first
        .iter()
        .zip(second)
        .all(|(first, second)| (first - second).abs() <= tolerance * scale)
}

fn parallel_axis_cone_carrier(
    ctx: &DecodeContext<'_>,
    record: &TwoChartPcurveSamples,
    surfaces: [&SurfaceGeometry; 2],
    endpoints: [[f64; 3]; 2],
) -> Result<Option<CurveGeometry>, CodecError> {
    let (cylinder, cone, cylinder_index) = match surfaces {
        [SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)), SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone))] => {
            (cylinder, cone, 0)
        }
        [SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone)), SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder))] => {
            (cylinder, cone, 1)
        }
        _ => return Ok(None),
    };
    let ratio = cone.ratio().get();
    if !ratio.is_finite() || (ratio - 1.0).abs() > EPS_POSITION {
        return Ok(None);
    }
    let slope = cone.half_angle().get().tan();
    if !slope.is_finite() || slope.abs() <= EPS_PARAMETER {
        return Ok(None);
    }
    let Some(axis_c) = normalize((*cylinder.frame().axis().as_raw()).into()) else {
        return Ok(None);
    };
    let Some(axis_k) = normalize((*cone.frame().axis().as_raw()).into()) else {
        return Ok(None);
    };
    let alignment = dot(axis_c, axis_k);
    if (alignment.abs() - 1.0).abs() > EPS_AXIS {
        return Ok(None);
    }
    let axis_sign = alignment.signum();
    let reference_c: [f64; 3] = (*cylinder.frame().reference().as_raw()).into();
    let transverse_c = cross(axis_c, reference_c);
    let radius_c = cylinder.radius().get();
    let origin_c: [f64; 3] = cylinder.origin().get().into();
    let origin_k: [f64; 3] = cone.origin().get().into();
    let radius_k = cone.radius().get();
    let displacement = subtract(origin_c, origin_k);
    let axial_offset = dot(displacement, axis_c);
    let radial_offset =
        std::array::from_fn::<_, 3, _>(|index| displacement[index] - axial_offset * axis_c[index]);
    if record.samples.len() < 2 {
        return Ok(None);
    }
    let mut mapped = ctx.alloc_filled(
        record.samples.len(),
        [0.0; 3],
        "Creo paired cylinder-cone samples",
    )?;
    for (sample, point) in record.samples.iter().zip(&mut mapped) {
        let mut values = [[0.0; 3]; 2];
        for index in 0..2 {
            let Some(value) = cadmpeg_ir::eval::finite_or_refusal(
                cadmpeg_ir::eval::decode::outer_refusal(cadmpeg_ir::eval::decode::surface_point(
                    ctx,
                    surfaces[index],
                    sample[index][0],
                    sample[index][1],
                ))?,
            )?
            else {
                return Ok(None);
            };
            values[index] = value.get().into();
        }
        if !agrees_within(
            values[cylinder_index],
            values[1 - cylinder_index],
            EPS_STORED_SAMPLE,
        ) {
            return Ok(None);
        }
        *point = values[cylinder_index];
    }
    let model_scale = mapped
        .iter()
        .chain([origin_c, origin_k].iter())
        .map(|point| point.iter().map(|value| value.abs()).fold(0.0, f64::max))
        .chain([radius_c, radius_k, cone.radius().get()].map(f64::abs))
        .fold(1.0, f64::max);
    let mut angles = Vec::with_capacity(mapped.len());
    let mut previous: Option<f64> = None;
    for point in &mapped {
        if !point.iter().all(|value| value.is_finite()) {
            return Ok(None);
        }
        let relative = subtract(*point, origin_c);
        let raw = dot(relative, transverse_c).atan2(dot(relative, reference_c));
        let angle = match previous {
            None => raw,
            Some(previous) => {
                let mut step = (raw - previous).rem_euclid(std::f64::consts::TAU);
                if step > std::f64::consts::PI {
                    step -= std::f64::consts::TAU;
                }
                previous + step
            }
        };
        if !angle.is_finite() {
            return Ok(None);
        }
        angles.push(angle);
        previous = Some(angle);
    }
    let mut direction = 0.0;
    for pair in angles.windows(2) {
        let delta = pair[1] - pair[0];
        if delta.abs() <= EPS_PARAMETER {
            return Ok(None);
        }
        let sign = delta.signum();
        if direction != 0.0 && sign != direction {
            return Ok(None);
        }
        direction = sign;
    }
    let branch_point = |angle: f64, sigma: f64| -> Option<[f64; 3]> {
        let cosine = angle.cos();
        let sine = angle.sin();
        let radial_direction = std::array::from_fn::<_, 3, _>(|index| {
            cosine * reference_c[index] + sine * transverse_c[index]
        });
        let radial_perp = std::array::from_fn::<_, 3, _>(|index| {
            radial_offset[index] + radius_c * radial_direction[index]
        });
        let distance = dot(radial_perp, radial_perp).sqrt();
        if !distance.is_finite() || distance <= EPS_PARAMETER * model_scale {
            return None;
        }
        let axial = (sigma * distance - radius_k) / slope;
        (radius_k + axial * slope > 0.0).then_some(())?;
        let height = axis_sign * axial - axial_offset;
        if !height.is_finite() {
            return None;
        }
        Some(add(
            add(origin_c, scale(radial_direction, radius_c)),
            scale(axis_c, height),
        ))
    };
    let mut selected = None;
    for sigma in [1.0, -1.0] {
        let matches = angles.iter().zip(&mapped).all(|(angle, sample)| {
            branch_point(*angle, sigma)
                .is_some_and(|point| agrees_within(point, *sample, EPS_STORED_SAMPLE))
        });
        if matches {
            if selected.is_some() {
                return Ok(None);
            }
            selected = Some(sigma);
        }
    }
    let Some(sigma) = selected else {
        return Ok(None);
    };
    let first_sample = mapped[0];
    let Some(&last_sample) = mapped.last() else {
        return Ok(None);
    };
    let forward = agrees(first_sample, endpoints[0]) && agrees(last_sample, endpoints[1]);
    let reversed = agrees(first_sample, endpoints[1]) && agrees(last_sample, endpoints[0]);
    let (ordered_angles, ordered_samples): (Vec<f64>, Vec<[f64; 3]>) = match (forward, reversed) {
        (true, false) => (angles.clone(), mapped.clone()),
        (false, true) => (
            angles.iter().rev().copied().collect(),
            mapped.iter().rev().copied().collect(),
        ),
        _ => return Ok(None),
    };
    let start_angle = ordered_angles[0];
    let Some(&end_angle) = ordered_angles.last() else {
        return Ok(None);
    };
    let span = end_angle - start_angle;
    if !span.is_finite() || span.abs() <= EPS_PARAMETER {
        return Ok(None);
    }
    let point_and_tangent = |angle: f64| -> Option<([f64; 3], [f64; 3])> {
        let cosine = angle.cos();
        let sine = angle.sin();
        let radial_direction = std::array::from_fn::<_, 3, _>(|index| {
            cosine * reference_c[index] + sine * transverse_c[index]
        });
        let radial_derivative = std::array::from_fn::<_, 3, _>(|index| {
            -sine * reference_c[index] + cosine * transverse_c[index]
        });
        let radial_perp = std::array::from_fn::<_, 3, _>(|index| {
            radial_offset[index] + radius_c * radial_direction[index]
        });
        let distance = dot(radial_perp, radial_perp).sqrt();
        if !distance.is_finite() || distance <= EPS_PARAMETER * model_scale {
            return None;
        }
        let distance_derivative = dot(radial_perp, scale(radial_derivative, radius_c)) / distance;
        let axial = (sigma * distance - radius_k) / slope;
        (radius_k + axial * slope > 0.0).then_some(())?;
        let axial_derivative = sigma * distance_derivative / slope;
        let height = axis_sign * axial - axial_offset;
        let height_derivative = axis_sign * axial_derivative;
        let point = add(
            add(origin_c, scale(radial_direction, radius_c)),
            scale(axis_c, height),
        );
        let tangent = add(
            scale(radial_derivative, radius_c),
            scale(axis_c, height_derivative),
        );
        point
            .iter()
            .chain(tangent.iter())
            .all(|value| value.is_finite())
            .then_some((point, tangent))
    };
    for intervals in [128usize, 256, 512] {
        let count = intervals + 1;
        let Ok(intervals_f64) = u32::try_from(intervals).map(f64::from) else {
            return Ok(None);
        };
        let mut points =
            ctx.alloc_filled(count, [0.0; 3], "Creo cylinder-cone intersection points")?;
        let mut parameters =
            ctx.alloc_filled(count, 0.0, "Creo cylinder-cone intersection parameters")?;
        let mut first_tangent = [0.0; 3];
        let mut last_tangent = [0.0; 3];
        let mut valid = true;
        for index in 0..count {
            let Some(index_f64) = u32::try_from(index).ok().map(f64::from) else {
                return Ok(None);
            };
            let t = index_f64 / intervals_f64;
            let angle = start_angle + span * t;
            let Some((point, tangent)) = point_and_tangent(angle) else {
                valid = false;
                break;
            };
            points[index] = point;
            parameters[index] = t;
            if index == 0 {
                first_tangent = tangent;
            }
            if index == intervals {
                last_tangent = tangent;
            }
        }
        if !valid {
            return Ok(None);
        }
        let endpoint_derivatives = [scale(first_tangent, span), scale(last_tangent, span)];
        let Some(curve) = crate::decode::sweep::nurbs::interpolation_nurbs_curve(
            ctx,
            &points,
            &parameters,
            endpoint_derivatives,
        )?
        else {
            return Ok(None);
        };
        let solved = SolvedCurveGeometry::Nurbs(curve);
        let mut accepted = true;
        for (angle, sample) in ordered_angles.iter().zip(&ordered_samples) {
            let t = (angle - start_angle) / span;
            let Some(point) =
                cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                    cadmpeg_ir::eval::decode::curve_point_solved(ctx, &solved, t),
                )?)?
            else {
                accepted = false;
                break;
            };
            let point = point.get();
            if !agrees_within([point.x, point.y, point.z], *sample, EPS_STORED_SAMPLE) {
                accepted = false;
                break;
            }
        }
        if accepted {
            for index in 0..intervals {
                let Some(index_f64) = u32::try_from(index).ok().map(f64::from) else {
                    return Ok(None);
                };
                let t = (index_f64 + 0.5) / intervals_f64;
                let Some(point) =
                    cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                        cadmpeg_ir::eval::decode::curve_point_solved(ctx, &solved, t),
                    )?)?
                else {
                    accepted = false;
                    break;
                };
                let point = point.get();
                let point: [f64; 3] = [point.x, point.y, point.z];
                let local_scale = point.into_iter().map(f64::abs).fold(model_scale, f64::max);
                let tolerance = 0.1 * EPS_POSITION * local_scale;
                let relative_c = subtract(point, origin_c);
                let axial_c = dot(relative_c, axis_c);
                let radial_c = std::array::from_fn::<_, 3, _>(|index| {
                    relative_c[index] - axial_c * axis_c[index]
                });
                let on_cylinder = (dot(radial_c, radial_c).sqrt() - radius_c).abs() <= tolerance;
                let relative_k = subtract(point, origin_k);
                let axial_k = dot(relative_k, axis_k);
                let radial_k = std::array::from_fn::<_, 3, _>(|index| {
                    relative_k[index] - axial_k * axis_k[index]
                });
                let on_cone = (dot(radial_k, radial_k).sqrt() - (radius_k + axial_k * slope)).abs()
                    <= tolerance;
                if !on_cylinder || !on_cone {
                    accepted = false;
                    break;
                }
            }
        }
        if accepted {
            let SolvedCurveGeometry::Nurbs(curve) = solved else {
                return Ok(None);
            };
            let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve));
            if surfaces
                .iter()
                .any(|surface| projected_pcurve(surface, &geometry).is_none())
            {
                return Ok(None);
            }
            return Ok(Some(geometry));
        }
    }
    Ok(None)
}

pub(super) fn carrier(
    ctx: &DecodeContext<'_>,
    record: &TwoChartPcurveSamples,
    surfaces: [&SurfaceGeometry; 2],
    endpoints: [[f64; 3]; 2],
) -> Result<Option<CurveGeometry>, CodecError> {
    if !matches!(
        surfaces,
        [
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(_)),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(_))
        ]
    ) {
        return parallel_axis_cone_carrier(ctx, record, surfaces, endpoints);
    }
    let [SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(first)), SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(second))] =
        surfaces
    else {
        return Ok(None);
    };
    let mut mapped = ctx.alloc_filled(
        record.samples.len(),
        [0.0; 3],
        "Creo paired cylinder samples",
    )?;
    for (sample_index, (sample, point)) in record.samples.iter().zip(&mut mapped).enumerate() {
        let mut values = [[0.0; 3]; 2];
        for index in 0..2 {
            let Some(value) = cadmpeg_ir::eval::finite_or_refusal(
                cadmpeg_ir::eval::decode::outer_refusal(cadmpeg_ir::eval::decode::surface_point(
                    ctx,
                    surfaces[index],
                    sample[index][0],
                    sample[index][1],
                ))?,
            )?
            else {
                return Ok(None);
            };
            values[index] = value.get().into();
        }
        if !agrees(values[0], values[1]) {
            let at_endpoint = sample_index == 0 || sample_index + 1 == record.samples.len();
            let endpoint = at_endpoint.then(|| {
                endpoints
                    .into_iter()
                    .find(|endpoint| agrees(values[0], *endpoint) || agrees(values[1], *endpoint))
            });
            let Some(Some(endpoint)) = endpoint else {
                return Ok(None);
            };
            *point = endpoint;
            continue;
        }
        *point = values[0];
    }
    let curve = match bounded_curve(first, second, &mapped, endpoints)
        .or_else(|| equal_cylinder_curve(first, second, &mapped, endpoints))
    {
        Some(curve) => curve,
        None => {
            let Some(curve) = general_cylinder_curve(ctx, first, second, &mapped, endpoints)?
            else {
                return Ok(None);
            };
            curve
        }
    };
    let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve));
    if surfaces
        .iter()
        .any(|surface| projected_pcurve(surface, &geometry).is_none())
    {
        return Ok(None);
    }
    Ok(Some(geometry))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::geometry::analytic::ConeSurface;
    use cadmpeg_ir::math::Vector3;

    #[test]
    fn projected_cylinder_pcurve_crosses_zero_angle_without_a_seam() {
        let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.0,
            )
            .expect("cylinder"),
        ));
        let curve = NurbsCurve::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![
                Point3::new(1.0, -1.0e-14, 0.0),
                Point3::new(1.0, 1.0, 0.0),
                Point3::new(-1.0e-15, 1.0, 0.0),
            ],
            Some(vec![1.0, std::f64::consts::FRAC_1_SQRT_2, 1.0]),
            false,
        )
        .expect("near-quarter circle");
        let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve));
        let pcurve = projected_pcurve(&surface, &geometry).expect("continuous angle chart");
        for parameter in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let (point, mapped) = crate::decode::with_service_context(|ctx| {
                let point =
                    cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                        cadmpeg_ir::eval::decode::curve_point(ctx, &geometry, parameter),
                    )?)?
                    .expect("point")
                    .get();
                let uv =
                    cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                        cadmpeg_ir::eval::decode::pcurve_uv(ctx, &pcurve, parameter),
                    )?)?
                    .expect("uv")
                    .get();
                let mapped =
                    cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                        cadmpeg_ir::eval::decode::surface_point(ctx, &surface, uv.u, uv.v),
                    )?)?
                    .expect("mapped point")
                    .get();
                Ok::<_, CodecError>((point, mapped))
            })
            .expect("evaluate pcurve");
            assert!((point.vector_from(mapped)).norm() < 1.0e-12);
        }
        let negative_weight = NurbsCurve::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![
                Point3::new(1.0, -0.1, 0.0),
                Point3::new(1.0, 0.5, 0.0),
                Point3::new(0.0, 1.0, 0.0),
            ],
            Some(vec![1.0, -0.5, 1.0]),
            false,
        )
        .expect("curve with negative weight");
        let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(negative_weight));
        assert!(projected_pcurve(&surface, &geometry).is_none());
        let seam_crossing = NurbsCurve::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![
                Point3::new(-1.0, -1.0, 0.0),
                Point3::new(-2.0, 0.5, 0.0),
                Point3::new(-1.0, 1.0, 0.0),
            ],
            Some(vec![1.0, 1.0, 1.0]),
            false,
        )
        .expect("seam-crossing curve");
        let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(seam_crossing));
        assert!(projected_pcurve(&surface, &geometry).is_none());
    }

    #[test]
    fn projected_cylinder_pcurve_allows_long_spans_that_do_not_cross_the_seam() {
        let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.0,
            )
            .expect("cylinder"),
        ));
        let curve = NurbsCurve::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 3.0, 3.0],
            vec![
                Point3::new(-5.0, 1.0, 0.0),
                Point3::new(-4.0, 1.0, 0.0),
                Point3::new(1.0, 1.0, 0.0),
                Point3::new(1.0, -1.0, 0.0),
                Point3::new(0.0, -1.0, 0.0),
            ],
            Some(vec![1.0; 5]),
            false,
        )
        .expect("long-span curve");
        let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve));
        assert!(projected_pcurve(&surface, &geometry).is_some());
    }

    #[test]
    fn equal_oblique_cylinders_retain_both_sampled_ellipse_branches() {
        let sine = 3.0_f64.sqrt() / 2.0;
        let first = CylinderSurface::try_new(
            Point3::new(-7.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            1.0,
        )
        .expect("first cylinder");
        let second = CylinderSurface::try_new(
            Point3::new(2.5, 5.0 * sine, 0.0),
            Vector3::new(0.5, sine, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            1.0,
        )
        .expect("second cylinder");
        for branch in [-1.0, 1.0] {
            let radial = [(1.0 + branch * 0.5) / sine, branch, 0.0];
            let point = |angle: f64| {
                [
                    radial[0] * angle.cos(),
                    radial[1] * angle.cos(),
                    angle.sin(),
                ]
            };
            let samples = [
                point(0.0),
                point(std::f64::consts::FRAC_PI_4),
                point(std::f64::consts::FRAC_PI_2),
            ];
            let curve = equal_cylinder_curve(&first, &second, &samples, [samples[0], samples[2]])
                .expect("oblique ellipse");
            let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve));
            for parameter in [0.0, 0.25, 0.5, 0.75, 1.0] {
                let point = crate::decode::with_service_context(|ctx| {
                    cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                        cadmpeg_ir::eval::decode::curve_point(ctx, &geometry, parameter),
                    )?)
                })
                .expect("evaluate curve")
                .expect("finite point")
                .get();
                let first_radius = point.y.hypot(point.z);
                let second_transverse = -sine * point.x + 0.5 * point.y;
                let second_radius = second_transverse.hypot(point.z);
                assert!((first_radius - 1.0).abs() < 1.0e-10);
                assert!((second_radius - 1.0).abs() < 1.0e-10);
                if parameter == 0.0 {
                    assert!(agrees(point.into(), samples[0]));
                }
                if parameter == 1.0 {
                    assert!(agrees(point.into(), samples[2]));
                }
            }
        }
    }

    #[test]
    fn equal_cylinder_intersection_follows_the_sampled_ellipse() {
        let first = CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            1.0,
        )
        .expect("first cylinder");
        let second = CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            1.0,
        )
        .expect("second cylinder");
        for branch in [-1.0, 1.0] {
            let point = |angle: f64| [angle.cos(), branch * angle.cos(), angle.sin()];
            let samples = [
                point(0.0),
                point(std::f64::consts::FRAC_PI_4),
                point(std::f64::consts::FRAC_PI_2),
            ];
            for reverse in [false, true] {
                let ends = if reverse {
                    [samples[2], samples[0]]
                } else {
                    [samples[0], samples[2]]
                };
                let curve = equal_cylinder_curve(&first, &second, &samples, ends).expect("ellipse");
                let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve));
                let surfaces = [first, second].map(|cylinder| {
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder))
                });
                let pcurves = surfaces
                    .each_ref()
                    .map(|surface| projected_pcurve(surface, &geometry).expect("projection"));
                for parameter in [0.0, 0.25, 0.5, 0.75, 1.0] {
                    let point = crate::decode::with_service_context(|ctx| {
                        cadmpeg_ir::eval::finite_or_refusal(
                            cadmpeg_ir::eval::decode::outer_refusal(
                                cadmpeg_ir::eval::decode::curve_point(ctx, &geometry, parameter),
                            )?,
                        )
                    })
                    .expect("evaluate curve")
                    .expect("finite point")
                    .get();
                    assert!((point.x * point.x + point.z * point.z - 1.0).abs() < 1.0e-10);
                    assert!((point.y - branch * point.x).abs() < 1.0e-10);
                    for (surface, pcurve) in surfaces.iter().zip(&pcurves) {
                        let mapped = crate::decode::with_service_context(|ctx| {
                            let uv = cadmpeg_ir::eval::finite_or_refusal(
                                cadmpeg_ir::eval::decode::outer_refusal(
                                    cadmpeg_ir::eval::decode::pcurve_uv(ctx, pcurve, parameter),
                                )?,
                            )?
                            .expect("parameter")
                            .get();
                            cadmpeg_ir::eval::finite_or_refusal(
                                cadmpeg_ir::eval::decode::outer_refusal(
                                    cadmpeg_ir::eval::decode::surface_point(
                                        ctx, surface, uv.u, uv.v,
                                    ),
                                )?,
                            )
                        })
                        .expect("evaluate projection")
                        .expect("finite point")
                        .get();
                        assert!(agrees(point.into(), mapped.into()));
                    }
                    if parameter == 0.0 {
                        assert!(agrees(point.into(), ends[0]));
                    }
                    if parameter == 1.0 {
                        assert!(agrees(point.into(), ends[1]));
                    }
                }
            }
            let mut inconsistent = samples;
            inconsistent[1][1] *= -1.0;
            assert!(
                equal_cylinder_curve(&first, &second, &inconsistent, [samples[0], samples[2]])
                    .is_none()
            );
            let nonmonotone = [samples[0], samples[2], samples[1], samples[2]];
            assert!(
                equal_cylinder_curve(&first, &second, &nonmonotone, [samples[0], samples[2]])
                    .is_none()
            );
            assert!(
                equal_cylinder_curve(&first, &second, &samples, [samples[0], samples[1]]).is_none()
            );
        }
    }

    #[test]
    fn equal_cylinder_intersection_requires_equal_radii_and_crossing_axes() {
        let cylinder = |origin, axis, radius| {
            CylinderSurface::try_new(origin, axis, Vector3::new(0.0, 0.0, 1.0), radius)
                .expect("cylinder")
        };
        let first = cylinder(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0), 1.0);
        let second_axis = Vector3::new(0.0, 1.0, 0.0);
        let diagonal = std::f64::consts::FRAC_1_SQRT_2;
        let samples = [
            [1.0, 1.0, 0.0],
            [diagonal, diagonal, diagonal],
            [0.0, 0.0, 1.0],
        ];
        let ends = [samples[0], samples[2]];
        let wrong_radius = cylinder(Point3::new(0.0, 0.0, 0.0), second_axis, 2.0);
        let skew_axes = cylinder(Point3::new(0.0, 0.0, 0.25), second_axis, 1.0);
        let parallel = cylinder(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0), 1.0);
        assert!(equal_cylinder_curve(&first, &wrong_radius, &samples, ends).is_none());
        assert!(equal_cylinder_curve(&first, &skew_axes, &samples, ends).is_none());
        assert!(equal_cylinder_curve(&first, &parallel, &samples, ends).is_none());
    }

    #[test]
    fn tangent_cylinder_branch_is_exact_and_follows_endpoints() {
        let small = CylinderSurface::try_new(
            Point3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .expect("small cylinder");
        let large = CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
        )
        .expect("large cylinder");
        for axial_sign in [-1.0, 1.0] {
            for transverse_sign in [-1.0, 1.0] {
                let point = |angle: f64| {
                    let x = 1.0 + angle.cos();
                    [
                        x,
                        axial_sign * (4.0 - x * x).sqrt(),
                        transverse_sign * angle.sin(),
                    ]
                };
                let samples = [
                    point(0.0),
                    point(std::f64::consts::FRAC_PI_4),
                    point(std::f64::consts::FRAC_PI_2),
                ];
                for reverse in [false, true] {
                    let ends = if reverse {
                        [samples[2], samples[0]]
                    } else {
                        [samples[0], samples[2]]
                    };
                    let curve =
                        bounded_curve(&small, &large, &samples, ends).expect("bounded curve");
                    let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve));
                    let surfaces = [small, large].map(|cylinder| {
                        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder))
                    });
                    let projections = surfaces.each_ref().map(|surface| {
                        projected_pcurve(surface, &geometry).expect("polar projection")
                    });
                    for t in [0.0, 0.25, 0.5, 0.75, 1.0] {
                        let evaluated = crate::decode::with_service_context(|ctx| {
                            cadmpeg_ir::eval::finite_or_refusal(
                                cadmpeg_ir::eval::decode::outer_refusal(
                                    cadmpeg_ir::eval::decode::curve_point(ctx, &geometry, t),
                                )?,
                            )
                        })
                        .expect("evaluate")
                        .expect("point")
                        .get();
                        assert!(
                            ((evaluated.x - 1.0).powi(2) + evaluated.z.powi(2) - 1.0).abs()
                                < 1.0e-10
                        );
                        assert!((evaluated.x.powi(2) + evaluated.y.powi(2) - 4.0).abs() < 1.0e-10);
                        for (surface, pcurve) in surfaces.iter().zip(&projections) {
                            let projected = crate::decode::with_service_context(|ctx| {
                                let uv = cadmpeg_ir::eval::finite_or_refusal(
                                    cadmpeg_ir::eval::decode::outer_refusal(
                                        cadmpeg_ir::eval::decode::pcurve_uv(ctx, pcurve, t),
                                    )?,
                                )?
                                .expect("finite parameter")
                                .get();
                                cadmpeg_ir::eval::finite_or_refusal(
                                    cadmpeg_ir::eval::decode::outer_refusal(
                                        cadmpeg_ir::eval::decode::surface_point(
                                            ctx, surface, uv.u, uv.v,
                                        ),
                                    )?,
                                )
                            })
                            .expect("evaluate projection")
                            .expect("point")
                            .get();
                            assert!(agrees(evaluated.into(), projected.into()));
                        }
                        if t == 0.0 {
                            assert!(agrees(evaluated.into(), ends[0]));
                        }
                        if t == 1.0 {
                            assert!(agrees(evaluated.into(), ends[1]));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn offset_perpendicular_cylinder_carrier_follows_samples_and_projects_through_seam() {
        let large = CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            10.0,
        )
        .expect("large cylinder");
        let small = CylinderSurface::try_new(
            Point3::new(2.5, 8.0, -1.5),
            Vector3::new(0.0, -1.0, 0.0),
            Vector3::new(-1.0, 0.0, 0.0),
            1.2,
        )
        .expect("small cylinder");
        let slice = (0..24)
            .map(|index| {
                let u = std::f64::consts::PI * (1.0 - f64::from(index) / 23.0);
                let x = 2.5 - 1.2 * u.cos();
                let z = -1.5 - 1.2 * u.sin();
                let y = -(100.0 - x * x).sqrt();
                [[y.atan2(x), z], [u, 8.0 - y]]
            })
            .collect::<Vec<_>>();
        let points = |sample: &[[f64; 2]; 2]| {
            let [u, v] = sample[0];
            [10.0 * u.cos(), 10.0 * u.sin(), v]
        };
        let endpoints = [
            points(slice.first().expect("first sample")),
            points(slice.last().expect("last sample")),
        ];
        let surfaces = [large, small]
            .map(|cylinder| SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)));
        for reverse in [false, true] {
            let record = TwoChartPcurveSamples {
                curve_id: 77,
                faces: [10, 11],
                samples: slice.clone(),
                offset: 0,
            };
            let ordered = if reverse {
                [endpoints[1], endpoints[0]]
            } else {
                endpoints
            };
            let geometry = crate::decode::with_service_context(|ctx| {
                carrier(ctx, &record, [&surfaces[0], &surfaces[1]], ordered)
            })
            .expect("carrier evaluation")
            .expect("general cylinder intersection carrier");
            let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_)) = &geometry else {
                panic!("expected a NURBS intersection carrier");
            };
            let pcurves = surfaces
                .each_ref()
                .map(|surface| projected_pcurve(surface, &geometry).expect("polar projection"));
            for parameter in [0.0, 0.25, 0.5, 0.75, 1.0] {
                let (point, mapped) = crate::decode::with_service_context(|ctx| {
                    let point = cadmpeg_ir::eval::finite_or_refusal(
                        cadmpeg_ir::eval::decode::outer_refusal(
                            cadmpeg_ir::eval::decode::curve_point(ctx, &geometry, parameter),
                        )?,
                    )?
                    .expect("curve point")
                    .get();
                    let mut mapped = [[0.0; 3]; 2];
                    for (index, pcurve) in pcurves.iter().enumerate() {
                        let uv = cadmpeg_ir::eval::finite_or_refusal(
                            cadmpeg_ir::eval::decode::outer_refusal(
                                cadmpeg_ir::eval::decode::pcurve_uv(ctx, pcurve, parameter),
                            )?,
                        )?
                        .expect("pcurve parameter")
                        .get();
                        let surface_point = cadmpeg_ir::eval::finite_or_refusal(
                            cadmpeg_ir::eval::decode::outer_refusal(
                                cadmpeg_ir::eval::decode::surface_point(
                                    ctx,
                                    &surfaces[index],
                                    uv.u,
                                    uv.v,
                                ),
                            )?,
                        )?
                        .expect("surface point")
                        .get();
                        mapped[index] = [surface_point.x, surface_point.y, surface_point.z];
                    }
                    Ok::<_, cadmpeg_core::CodecError>(([point.x, point.y, point.z], mapped))
                })
                .expect("evaluate carrier and projections");
                for surface in mapped {
                    assert!(agrees(point, surface));
                }
                if parameter == 0.0 {
                    assert!(agrees(point, ordered[0]));
                }
                if parameter == 1.0 {
                    assert!(agrees(point, ordered[1]));
                }
            }
        }
    }

    #[test]
    fn rejects_cylinder_pairs_and_samples_without_the_required_branch() {
        let cylinder = |origin, axis, radius| {
            CylinderSurface::try_new(origin, axis, Vector3::new(1.0, 0.0, 0.0), radius)
                .expect("cylinder")
        };
        let small = cylinder(Point3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0), 1.0);
        let large = cylinder(Point3::new(0.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 1.0), 2.0);
        let point = |angle: f64| {
            let x = 1.0 + angle.cos();
            [x, (4.0 - x * x).sqrt(), angle.sin()]
        };
        let samples = [
            point(0.0),
            point(std::f64::consts::FRAC_PI_4),
            point(std::f64::consts::FRAC_PI_2),
        ];
        let ends = [samples[0], samples[2]];
        let parallel = cylinder(Point3::new(0.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0), 2.0);
        let separated = cylinder(
            Point3::new(-0.5, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            2.0,
        );
        assert!(bounded_curve(&small, &parallel, &samples, ends).is_none());
        assert!(bounded_curve(&small, &separated, &samples, ends).is_none());
        let mut wrong_branch = samples;
        wrong_branch[1][1] *= -1.0;
        assert!(bounded_curve(&small, &large, &wrong_branch, ends).is_none());
        let nonmonotone = [samples[0], samples[2], samples[1], samples[2]];
        assert!(bounded_curve(&small, &large, &nonmonotone, ends).is_none());
        assert!(bounded_curve(&small, &large, &samples, [samples[0], samples[1]]).is_none());
    }

    struct SkewCylinderFixture {
        cylinders: [CylinderSurface; 2],
        samples: Vec<[[f64; 2]; 2]>,
        points: Vec<[f64; 3]>,
    }

    fn skew_equal_cylinder_samples() -> SkewCylinderFixture {
        let first = CylinderSurface::try_new(
            Point3::new(2.5, 10.0, -1.5),
            Vector3::new(0.0, -1.0, 0.0),
            Vector3::new(0.0, 0.0, -1.0),
            1.5,
        )
        .expect("first cylinder");
        let second = CylinderSurface::try_new(
            Point3::new(1.3, 4.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.5,
        )
        .expect("second cylinder");
        let half_angle = 0.8_f64.acos();
        let mut samples = Vec::new();
        let mut points = Vec::new();
        for index in 0..9_u32 {
            let theta = -half_angle + 2.0 * half_angle * f64::from(index) / 8.0;
            let x = 1.3 + 1.5 * theta.cos();
            let y = 4.0 + 1.5 * theta.sin();
            let z = -1.5 - (2.25 - (x - 2.5) * (x - 2.5)).sqrt();
            points.push([x, y, z]);
            let first_u = (x - 2.5).atan2(-(z + 1.5));
            let first_v = 10.0 - y;
            samples.push([[first_u, first_v], [theta, z]]);
        }
        SkewCylinderFixture {
            cylinders: [first, second],
            samples,
            points,
        }
    }

    #[test]
    fn equal_radius_skew_cylinders_retry_the_second_angle_parameter() {
        let SkewCylinderFixture {
            cylinders,
            samples,
            points,
        } = skew_equal_cylinder_samples();
        let surfaces = cylinders
            .map(|cylinder| SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)));
        let endpoints = [points[0], points[8]];
        let record = TwoChartPcurveSamples {
            curve_id: 77,
            faces: [10, 11],
            samples,
            offset: 0,
        };
        let geometry = crate::decode::with_service_context(|ctx| {
            carrier(ctx, &record, [&surfaces[0], &surfaces[1]], endpoints)
        })
        .expect("carrier evaluation")
        .expect("equal-radius skew cylinder intersection carrier");
        assert!(matches!(
            geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_))
        ));
    }

    #[test]
    fn paired_cylinder_carrier_uses_solved_endpoints_for_endpoint_chart_mismatch() {
        let SkewCylinderFixture {
            cylinders,
            mut samples,
            points,
        } = skew_equal_cylinder_samples();
        let surfaces = cylinders
            .map(|cylinder| SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)));
        let endpoints = [points[0], points[8]];
        samples[0][0][1] += 1.0e-4;
        let record = TwoChartPcurveSamples {
            curve_id: 77,
            faces: [10, 11],
            samples: samples.clone(),
            offset: 0,
        };
        let admitted = crate::decode::with_service_context(|ctx| {
            carrier(ctx, &record, [&surfaces[0], &surfaces[1]], endpoints)
        })
        .expect("carrier evaluation")
        .expect("endpoint mismatch reconciled by solved endpoint");
        assert!(matches!(
            admitted,
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_))
        ));
        samples[4][0][1] += 1.0e-4;
        let interior_record = TwoChartPcurveSamples { samples, ..record };
        assert!(crate::decode::with_service_context(|ctx| {
            carrier(
                ctx,
                &interior_record,
                [&surfaces[0], &surfaces[1]],
                endpoints,
            )
        })
        .expect("carrier evaluation")
        .is_none());
    }

    #[test]
    fn cylinder_projection_scales_axial_coordinates_with_the_model() {
        for scale in [1.0, 25.4] {
            let small = CylinderSurface::try_new(
                Point3::new(scale, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                scale,
            )
            .expect("small cylinder");
            let large = CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                2.0 * scale,
            )
            .expect("large cylinder");
            let point = |angle: f64| {
                let x = 1.0 + angle.cos();
                [scale * x, scale * (4.0 - x * x).sqrt(), scale * angle.sin()]
            };
            let samples = [
                point(0.0),
                point(std::f64::consts::FRAC_PI_4),
                point(std::f64::consts::FRAC_PI_2),
            ];
            let curve = bounded_curve(&small, &large, &samples, [samples[0], samples[2]])
                .expect("bounded curve");
            let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve));
            for cylinder in [small, large] {
                let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder));
                let pcurve = projected_pcurve(&surface, &geometry).expect("polar projection");
                for parameter in [0.0, 0.5, 1.0] {
                    let (point, projected) = crate::decode::with_service_context(|ctx| {
                        let point = cadmpeg_ir::eval::finite_or_refusal(
                            cadmpeg_ir::eval::decode::outer_refusal(
                                cadmpeg_ir::eval::decode::curve_point(ctx, &geometry, parameter),
                            )?,
                        )?
                        .expect("curve point");
                        let uv = cadmpeg_ir::eval::finite_or_refusal(
                            cadmpeg_ir::eval::decode::outer_refusal(
                                cadmpeg_ir::eval::decode::pcurve_uv(ctx, &pcurve, parameter),
                            )?,
                        )?
                        .expect("surface parameter")
                        .get();
                        let projected = cadmpeg_ir::eval::finite_or_refusal(
                            cadmpeg_ir::eval::decode::outer_refusal(
                                cadmpeg_ir::eval::decode::surface_point(ctx, &surface, uv.u, uv.v),
                            )?,
                        )?
                        .expect("surface point");
                        Ok::<_, cadmpeg_core::decode::ResourceLimit>((point, projected))
                    })
                    .expect("evaluate curve and pcurve");
                    assert!(agrees(point.get().into(), projected.get().into()));
                }
            }
        }
    }

    #[test]
    fn parallel_axis_cylinder_cone_carrier_projects_both_charts() {
        let cylinder = CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .expect("cylinder");
        let cone = ConeSurface::try_new(
            Point3::new(2.0, 0.0, -2.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(0.0, 1.0, 0.0),
            0.0,
            1.0,
            std::f64::consts::FRAC_PI_4,
        )
        .expect("cone");
        let cylinder_surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder));
        let cone_surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone));
        let point = |theta: f64| {
            let cosine = theta.cos();
            let sine = theta.sin();
            let distance = (5.0 - 4.0 * cosine).sqrt();
            let height = distance - 2.0;
            let cone_u = (2.0 - cosine).atan2(sine);
            (
                [cosine, sine, height],
                [[theta, height], [cone_u, distance]],
            )
        };
        let samples = [point(0.4), point(0.5), point(0.6)];
        let mut record = TwoChartPcurveSamples {
            curve_id: 7,
            faces: [1, 2],
            samples: samples.iter().map(|(_, uv)| *uv).collect(),
            offset: 0,
        };
        let endpoints = [samples[0].0, samples[2].0];
        let mut swapped = record.clone();
        for sample in &mut swapped.samples {
            sample.swap(0, 1);
        }
        for (surfaces, current) in [
            ([&cylinder_surface, &cone_surface], &record),
            ([&cone_surface, &cylinder_surface], &swapped),
        ] {
            let geometry = crate::decode::with_service_context(|ctx| {
                carrier(ctx, current, surfaces, endpoints)
            })
            .expect("build cylinder-cone carrier")
            .expect("cylinder-cone carrier");
            assert!(matches!(
                geometry,
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_))
            ));
            for surface in surfaces {
                let pcurve = projected_pcurve(surface, &geometry).expect("projected pcurve");
                let (point, projected) = crate::decode::with_service_context(|ctx| {
                    let point = cadmpeg_ir::eval::finite_or_refusal(
                        cadmpeg_ir::eval::decode::outer_refusal(
                            cadmpeg_ir::eval::decode::curve_point(ctx, &geometry, 0.5),
                        )?,
                    )?
                    .expect("curve point");
                    let uv = cadmpeg_ir::eval::finite_or_refusal(
                        cadmpeg_ir::eval::decode::outer_refusal(
                            cadmpeg_ir::eval::decode::pcurve_uv(ctx, &pcurve, 0.5),
                        )?,
                    )?
                    .expect("pcurve parameter");
                    let projected = cadmpeg_ir::eval::finite_or_refusal(
                        cadmpeg_ir::eval::decode::outer_refusal(
                            cadmpeg_ir::eval::decode::surface_point(ctx, surface, uv.u, uv.v),
                        )?,
                    )?
                    .expect("surface point");
                    Ok::<_, cadmpeg_core::decode::ResourceLimit>((point, projected))
                })
                .expect("evaluate curve and pcurve");
                assert!(agrees(point.get().into(), projected.get().into()));
            }
        }
        record.samples[1][1][1] += 5.0e-7;
        assert!(crate::decode::with_service_context(|ctx| carrier(
            ctx,
            &record,
            [&cylinder_surface, &cone_surface],
            endpoints
        ))
        .expect("build rounded carrier")
        .is_some());
        record.samples[1][0][0] += 0.01;
        assert!(crate::decode::with_service_context(|ctx| carrier(
            ctx,
            &record,
            [&cylinder_surface, &cone_surface],
            endpoints
        ))
        .expect("reject disagreement")
        .is_none());
    }

    #[test]
    fn parallel_axis_cylinder_cone_negative_nappe_is_rejected() {
        let cylinder = CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .expect("cylinder");
        let cone = ConeSurface::try_new(
            Point3::new(2.0, 0.0, -2.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(0.0, 1.0, 0.0),
            0.0,
            1.0,
            std::f64::consts::FRAC_PI_4,
        )
        .expect("cone");
        let cylinder_surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder));
        let cone_surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone));
        let point = |theta: f64| {
            let cosine = theta.cos();
            let sine = theta.sin();
            let distance = (5.0 - 4.0 * cosine).sqrt();
            let height = -2.0 - distance;
            let cone_u = (2.0 - cosine).atan2(sine);
            (
                [cosine, sine, height],
                [[theta, height], [cone_u, -distance]],
            )
        };
        let samples = [point(0.4), point(0.5), point(0.6)];
        let record = TwoChartPcurveSamples {
            curve_id: 7,
            faces: [1, 2],
            samples: samples.iter().map(|(_, uv)| *uv).collect(),
            offset: 0,
        };
        let endpoints = [samples[0].0, samples[2].0];
        assert!(crate::decode::with_service_context(|ctx| carrier(
            ctx,
            &record,
            [&cylinder_surface, &cone_surface],
            endpoints
        ))
        .expect("build negative-nappe carrier")
        .is_none());
    }
}
