// SPDX-License-Identifier: Apache-2.0
//! Bounded intersections of cylinders and parallel-axis cones.

pub(super) mod bounded;

use cadmpeg_core::{decode::DecodeContext, CodecError};
use cadmpeg_ir::geometry::{
    analytic::{ConeSurface, CylinderSurface},
    nurbs::NurbsCurve,
    pcurve::PcurveGeometry,
    revolved::{RevolvedForm, RevolvedProfile},
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::Point3;

use crate::curve::TwoChartPcurveSamples;
use crate::decode::analytic::stored_samples::{paired_points, EPS_STORED_SAMPLE};
use crate::decode::analytic::vertices::{finite_model_point, model_points_agree};
use crate::decode::uniqueness::exactly_one;
use crate::vecmath::{add, dot, normalize, points_agree_within, scale};

use super::fitted_curve::fitted_spline;

const EPS_AXIS: f64 = 1.0e-9;
const EPS_POSITION: f64 = 1.0e-9;
const EPS_PARAMETER: f64 = 1.0e-10;
const EPS_CYLINDER_AXIS_PARALLEL_SQUARED: f64 = 1.0e-12;
/// Largest distance of a fitted spline from a surface, as a part of the size
/// of the model.
const EPS_FITTED_POINT: f64 = 1.0e-10;
const FIT_INTERVALS: [u32; 3] = [128, 256, 512];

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

/// The angles, each moved by whole turns to within half a turn of the one
/// before. `None` where they do not all turn the same way.
fn one_way_angles(mut angles: Vec<f64>) -> Option<Vec<f64>> {
    let mut direction = None;
    for index in 1..angles.len() {
        let mut step = (angles[index] - angles[index - 1]).rem_euclid(std::f64::consts::TAU);
        if step > std::f64::consts::PI {
            step -= std::f64::consts::TAU;
        }
        (step.abs() > EPS_PARAMETER).then_some(())?;
        (*direction.get_or_insert(step.signum()) == step.signum()).then_some(())?;
        angles[index] = angles[index - 1] + step;
    }
    Some(angles)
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
    let raw = samples.iter().map(|point| {
        let [first, second, normal] = local(*point);
        let radial = first / radial_scale;
        ((second - branch * first).abs() <= tolerance
            && (radial.hypot(normal) - radius).abs() <= tolerance)
            .then_some(normal.atan2(radial))
    });
    let angles = one_way_angles(raw.collect::<Option<Vec<_>>>()?)?;
    let start = *angles.first()?;
    let sweep = angles.last()? - start;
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

/// The image of a spline on a circular cylinder or cone, where the control
/// polygon proves that the angle is continuous.
pub(super) fn projected_pcurve(
    surface: &SurfaceGeometry,
    geometry: &CurveGeometry,
) -> Option<PcurveGeometry> {
    let (
        SurfaceGeometry::Solved(surface),
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
    ) = (surface, geometry)
    else {
        return None;
    };
    let form = RevolvedForm::of(surface)?;
    let circular = matches!(
        form.profile,
        RevolvedProfile::Ruled { ratio, .. } if (ratio - 1.0).abs() <= EPS_POSITION
    );
    let convex = curve
        .weights()
        .is_none_or(|weights| weights.into_iter().all(|weight| weight.get() > 0.0));
    if !(circular && convex) {
        return None;
    }
    let nurbs = form.spline_image(curve).ok()??;
    (!nurbs.meets_half_turn()).then_some(PcurveGeometry::PolarNurbs { nurbs })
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

/// The stored samples of an edge as angles about a cylinder, from the start of
/// the edge to its end.
struct AngularPath {
    angles: Vec<f64>,
    points: Vec<[f64; 3]>,
}

impl AngularPath {
    fn about(
        cylinder: &CylinderFrame,
        samples: &[[f64; 3]],
        endpoints: [[f64; 3]; 2],
    ) -> Option<Self> {
        let [first, .., last] = *samples else {
            return None;
        };
        let runs = |start, end| agrees(first, start) && agrees(last, end);
        let mut points = samples.to_vec();
        match (
            runs(endpoints[0], endpoints[1]),
            runs(endpoints[1], endpoints[0]),
        ) {
            (true, false) => {}
            (false, true) => points.reverse(),
            _ => return None,
        }
        let angles = points
            .iter()
            .map(|point| {
                let relative = subtract(*point, cylinder.origin);
                dot(relative, cylinder.transverse).atan2(dot(relative, cylinder.reference))
            })
            .collect();
        let angles = one_way_angles(angles)?;
        Some(Self { angles, points })
    }

    fn all(&self, mut holds: impl FnMut(f64, [f64; 3]) -> bool) -> bool {
        self.angles
            .iter()
            .zip(&self.points)
            .all(|(angle, point)| holds(*angle, *point))
    }

    /// A spline through the branch of an intersection that `point_and_tangent`
    /// gives for each angle, when it stays on both surfaces.
    fn fitted(
        &self,
        ctx: &DecodeContext<'_>,
        surfaces: [RevolvedForm; 2],
        model_scale: f64,
        point_and_tangent: impl Fn(f64) -> Option<([f64; 3], [f64; 3])>,
    ) -> Result<Option<NurbsCurve>, CodecError> {
        let (Some(&start), Some(&end)) = (self.angles.first(), self.angles.last()) else {
            return Ok(None);
        };
        let span = end - start;
        let samples: Vec<_> = self
            .angles
            .iter()
            .map(|angle| (angle - start) / span)
            .zip(self.points.iter().copied())
            .collect();
        fitted_spline(
            ctx,
            &FIT_INTERVALS,
            &samples,
            EPS_STORED_SAMPLE,
            |parameters, points| {
                let mut tangents = [[0.0; 3]; 2];
                for (parameter, point) in parameters.iter().zip(points) {
                    let Some((exact, tangent)) = point_and_tangent(start + span * parameter) else {
                        return Ok(None);
                    };
                    *point = exact;
                    if *parameter == 0.0 {
                        tangents[0] = tangent;
                    }
                    tangents[1] = tangent;
                }
                Ok(Some(tangents.map(|tangent| scale(tangent, span))))
            },
            |_, point| {
                let scale = point.into_iter().map(f64::abs).fold(model_scale, f64::max);
                Ok(surfaces.iter().all(|surface| {
                    surface
                        .signed_distance(point.into())
                        .is_some_and(|distance| distance.abs() <= EPS_FITTED_POINT * scale)
                }))
            },
        )
    }
}

/// The largest absolute value of the coordinates and radii of a model, and at
/// least one.
fn model_scale(points: &[[f64; 3]], origins: [[f64; 3]; 2], radii: [f64; 2]) -> f64 {
    points
        .iter()
        .chain(&origins)
        .flatten()
        .chain(&radii)
        .fold(1.0, |scale: f64, value| scale.max(value.abs()))
}

/// The curve in which two cylinders cross without contact along a line.
///
/// Its parameter is the angle about the smaller cylinder.
fn general_cylinder_curve(
    ctx: &DecodeContext<'_>,
    first: &CylinderSurface,
    second: &CylinderSurface,
    samples: &[[f64; 3]],
    endpoints: [[f64; 3]; 2],
) -> Result<Option<NurbsCurve>, CodecError> {
    let (parameter, other) = if first.radius().get() <= second.radius().get() {
        (first, second)
    } else {
        (second, first)
    };
    if let Some(curve) = general_cylinder_curve_on(ctx, parameter, other, samples, endpoints)? {
        return Ok(Some(curve));
    }
    let [small, large] = [parameter, other].map(|cylinder| cylinder.radius().get());
    if large - small <= EPS_POSITION * large.max(1.0) {
        return general_cylinder_curve_on(ctx, other, parameter, samples, endpoints);
    }
    Ok(None)
}

fn general_cylinder_curve_on(
    ctx: &DecodeContext<'_>,
    parameter: &CylinderSurface,
    other: &CylinderSurface,
    samples: &[[f64; 3]],
    endpoints: [[f64; 3]; 2],
) -> Result<Option<NurbsCurve>, CodecError> {
    let surfaces = [parameter.into(), other.into()];
    let [parameter, other] = [parameter, other].map(CylinderFrame::of);
    let axis_dot = dot(parameter.axis, other.axis);
    let a: [f64; 3] =
        std::array::from_fn(|index| parameter.axis[index] - axis_dot * other.axis[index]);
    let a_norm_squared = dot(a, a);
    if a_norm_squared <= EPS_CYLINDER_AXIS_PARALLEL_SQUARED || !a_norm_squared.is_finite() {
        return Ok(None);
    }
    let Some(path) = AngularPath::about(&parameter, samples, endpoints) else {
        return Ok(None);
    };
    let model_scale = model_scale(
        samples,
        [parameter.origin, other.origin],
        [parameter.radius, other.radius],
    );
    let root_tolerance = 4.0 * EPS_POSITION * model_scale;
    let branches = [1.0, -1.0].into_iter().map(|sign| IntersectionBranch {
        parameter,
        other,
        a,
        a_norm_squared,
        sign,
    });
    let Some(branch) = exactly_one(branches.filter(|branch| {
        path.all(|angle, sample| {
            branch.point_and_tangent(angle).is_some_and(|(point, _)| {
                dot(subtract(point, sample), parameter.axis).abs() <= root_tolerance
            })
        })
    })) else {
        return Ok(None);
    };
    path.fitted(ctx, surfaces, model_scale, |angle| {
        branch.point_and_tangent(angle)
    })
}

/// One of the curves in which a cylinder meets a cone with a parallel axis.
struct ConeBranch {
    cylinder: CylinderFrame,
    /// The displacement from the origin of the cone to the origin of the
    /// cylinder, across the axis and along the axis of the cylinder.
    radial_offset: [f64; 3],
    axial_offset: f64,
    /// Whether the axes run the same way.
    axis_sign: f64,
    radius: f64,
    slope: f64,
    /// Smallest distance from the axis of the cone with a direction there.
    least_distance: f64,
    sign: f64,
}

impl ConeBranch {
    fn point_and_tangent(&self, angle: f64) -> Option<([f64; 3], [f64; 3])> {
        let CylinderFrame {
            origin,
            axis,
            reference,
            transverse,
            radius,
        } = self.cylinder;
        let (sine, cosine) = angle.sin_cos();
        let radial = scale(
            add(scale(reference, cosine), scale(transverse, sine)),
            radius,
        );
        let radial_derivative = scale(
            add(scale(reference, -sine), scale(transverse, cosine)),
            radius,
        );
        let from_cone_axis = add(self.radial_offset, radial);
        let distance = dot(from_cone_axis, from_cone_axis).sqrt();
        (distance.is_finite() && distance > self.least_distance).then_some(())?;
        let axial = (self.sign * distance - self.radius) / self.slope;
        (self.radius + axial * self.slope > 0.0).then_some(())?;
        let axial_derivative =
            self.sign * dot(from_cone_axis, radial_derivative) / distance / self.slope;
        let height = self.axis_sign * axial - self.axial_offset;
        Some((
            add(add(origin, radial), scale(axis, height)),
            add(
                radial_derivative,
                scale(axis, self.axis_sign * axial_derivative),
            ),
        ))
    }
}

/// The curve in which a cylinder meets a circular cone with a parallel axis.
/// Its parameter is the angle about the cylinder.
fn parallel_axis_cone_curve(
    ctx: &DecodeContext<'_>,
    cylinder: &CylinderSurface,
    cone: &ConeSurface,
    samples: &[[f64; 3]],
    endpoints: [[f64; 3]; 2],
) -> Result<Option<NurbsCurve>, CodecError> {
    let surfaces = [cylinder.into(), cone.into()];
    let slope = cone.half_angle().get().tan();
    let circular = (cone.ratio().get() - 1.0).abs() <= EPS_POSITION;
    if !(circular && slope.is_finite() && slope.abs() > EPS_PARAMETER) {
        return Ok(None);
    }
    let cylinder = CylinderFrame::of(cylinder);
    let alignment = dot(cylinder.axis, (*cone.frame().axis().as_raw()).into());
    if (alignment.abs() - 1.0).abs() > EPS_AXIS {
        return Ok(None);
    }
    let Some(path) = AngularPath::about(&cylinder, samples, endpoints) else {
        return Ok(None);
    };
    let cone_origin: [f64; 3] = cone.origin().get().into();
    let displacement = subtract(cylinder.origin, cone_origin);
    let axial_offset = dot(displacement, cylinder.axis);
    let radius = cone.radius().get();
    let model_scale = model_scale(
        samples,
        [cylinder.origin, cone_origin],
        [cylinder.radius, radius],
    );
    let branches = [1.0, -1.0].into_iter().map(|sign| ConeBranch {
        cylinder,
        radial_offset: subtract(displacement, scale(cylinder.axis, axial_offset)),
        axial_offset,
        axis_sign: alignment.signum(),
        radius,
        slope,
        least_distance: EPS_PARAMETER * model_scale,
        sign,
    });
    let Some(branch) = exactly_one(branches.filter(|branch| {
        path.all(|angle, sample| {
            branch
                .point_and_tangent(angle)
                .is_some_and(|(point, _)| points_agree_within(point, sample, EPS_STORED_SAMPLE))
        })
    })) else {
        return Ok(None);
    };
    path.fitted(ctx, surfaces, model_scale, |angle| {
        branch.point_and_tangent(angle)
    })
}

/// The model points of the stored samples. `reconciled` gives the one point
/// for the points that the two charts give to the sample with this index.
fn mapped_samples(
    ctx: &DecodeContext<'_>,
    record: &TwoChartPcurveSamples,
    surfaces: [&SurfaceGeometry; 2],
    reconciled: impl Fn(usize, [[f64; 3]; 2]) -> Option<[f64; 3]>,
) -> Result<Option<Vec<[f64; 3]>>, CodecError> {
    let mut mapped = ctx.alloc_filled(
        record.samples.len(),
        [0.0; 3],
        "Creo paired cylinder samples",
    )?;
    for (index, (sample, target)) in record.samples.iter().zip(&mut mapped).enumerate() {
        let Some(point) =
            paired_points(ctx, surfaces, *sample)?.and_then(|pair| reconciled(index, pair))
        else {
            return Ok(None);
        };
        *target = point;
    }
    Ok(Some(mapped))
}

/// The curve in which two cylinders meet, or a cylinder and a cone with a
/// parallel axis, when it projects back onto both surfaces.
pub(super) fn carrier(
    ctx: &DecodeContext<'_>,
    record: &TwoChartPcurveSamples,
    surfaces: [&SurfaceGeometry; 2],
    endpoints: [[f64; 3]; 2],
) -> Result<Option<CurveGeometry>, CodecError> {
    let [SurfaceGeometry::Solved(first), SurfaceGeometry::Solved(second)] = surfaces else {
        return Ok(None);
    };
    let curve = match (first, second) {
        (SolvedSurfaceGeometry::Cylinder(first), SolvedSurfaceGeometry::Cylinder(second)) => {
            let last = record.samples.len().saturating_sub(1);
            let Some(samples) = mapped_samples(ctx, record, surfaces, |index, [first, second]| {
                if agrees(first, second) {
                    return Some(first);
                }
                // The solved vertex replaces a stored end on which the charts differ.
                let solved = endpoints
                    .into_iter()
                    .find(|end| agrees(first, *end) || agrees(second, *end));
                solved.filter(|_| index == 0 || index == last)
            })?
            else {
                return Ok(None);
            };
            match bounded_curve(first, second, &samples, endpoints)
                .or_else(|| equal_cylinder_curve(first, second, &samples, endpoints))
            {
                Some(curve) => Some(curve),
                None => general_cylinder_curve(ctx, first, second, &samples, endpoints)?,
            }
        }
        (SolvedSurfaceGeometry::Cylinder(cylinder), SolvedSurfaceGeometry::Cone(cone))
        | (SolvedSurfaceGeometry::Cone(cone), SolvedSurfaceGeometry::Cylinder(cylinder)) => {
            let on_cylinder = usize::from(matches!(second, SolvedSurfaceGeometry::Cylinder(_)));
            let Some(samples) = mapped_samples(ctx, record, surfaces, |_, pair| {
                points_agree_within(pair[0], pair[1], EPS_STORED_SAMPLE)
                    .then_some(pair[on_cylinder])
            })?
            else {
                return Ok(None);
            };
            parallel_axis_cone_curve(ctx, cylinder, cone, &samples, endpoints)?
        }
        _ => None,
    };
    let Some(curve) = curve else {
        return Ok(None);
    };
    let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve));
    let on_both = surfaces
        .iter()
        .all(|surface| projected_pcurve(surface, &geometry).is_some());
    Ok(on_both.then_some(geometry))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::math::Vector3;

    fn curve_at(geometry: &CurveGeometry, parameter: f64) -> Point3 {
        crate::decode::with_service_context(|ctx| {
            cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                cadmpeg_ir::eval::decode::curve_point(ctx, geometry, parameter),
            )?)
        })
        .expect("evaluate curve")
        .expect("finite point")
        .get()
    }

    /// The point of `surface` that `pcurve` names at `parameter`.
    fn mapped_at(surface: &SurfaceGeometry, pcurve: &PcurveGeometry, parameter: f64) -> Point3 {
        crate::decode::with_service_context(|ctx| {
            let uv = cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                cadmpeg_ir::eval::decode::pcurve_uv(ctx, pcurve, parameter),
            )?)?
            .expect("finite parameter")
            .get();
            cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                cadmpeg_ir::eval::decode::surface_point(ctx, surface, uv.u, uv.v),
            )?)
        })
        .expect("evaluate projection")
        .expect("finite point")
        .get()
    }

    /// Asserts that `geometry` runs between `ends` and that its projections onto
    /// both `cylinders` map back to it.
    #[track_caller]
    fn assert_traces_cylinders(
        geometry: &CurveGeometry,
        cylinders: [CylinderSurface; 2],
        ends: [[f64; 3]; 2],
        assert_on_intersection: impl Fn(Point3),
    ) {
        let surfaces = cylinders
            .map(|cylinder| SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)));
        let pcurves = surfaces
            .each_ref()
            .map(|surface| projected_pcurve(surface, geometry).expect("projection"));
        for parameter in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let point = curve_at(geometry, parameter);
            assert_on_intersection(point);
            for (surface, pcurve) in surfaces.iter().zip(&pcurves) {
                assert!(agrees(
                    point.into(),
                    mapped_at(surface, pcurve, parameter).into()
                ));
            }
            if parameter == 0.0 {
                assert!(agrees(point.into(), ends[0]));
            }
            if parameter == 1.0 {
                assert!(agrees(point.into(), ends[1]));
            }
        }
    }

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
            let point = curve_at(&geometry, parameter);
            let mapped = mapped_at(&surface, &pcurve, parameter);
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
                let point = curve_at(&geometry, parameter);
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
                assert_traces_cylinders(&geometry, [first, second], ends, |point| {
                    assert!((point.x * point.x + point.z * point.z - 1.0).abs() < 1.0e-10);
                    assert!((point.y - branch * point.x).abs() < 1.0e-10);
                });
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
                    assert_traces_cylinders(&geometry, [small, large], ends, |point| {
                        assert!(((point.x - 1.0).powi(2) + point.z.powi(2) - 1.0).abs() < 1.0e-10);
                        assert!((point.x.powi(2) + point.y.powi(2) - 4.0).abs() < 1.0e-10);
                    });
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
            assert_traces_cylinders(&geometry, [large, small], ordered, |_| {});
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
                    let point = curve_at(&geometry, parameter);
                    let projected = mapped_at(&surface, &pcurve, parameter);
                    assert!(agrees(point.into(), projected.into()));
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
                let point = curve_at(&geometry, 0.5);
                let projected = mapped_at(surface, &pcurve, 0.5);
                assert!(agrees(point.into(), projected.into()));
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
