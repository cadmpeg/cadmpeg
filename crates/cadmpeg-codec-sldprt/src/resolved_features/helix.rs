//! Helix polyline fitting and the linear solvers it uses.

use crate::parasolid::control_vertices::ConstructionCurve;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::{power_of_two_bound, scale_power_of_two, Point3, Vector3};
use std::collections::HashMap;

/// A helix fitted to the one control-vertex stream owned by its record.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Fit {
    pub(crate) origin: Point3,
    pub(crate) axis: Vector3,
    pub(crate) first: Point3,
    pub(crate) radius: cadmpeg_ir::scalar::PositiveLength,
    /// The signed advance per turn along `axis`.
    pub(crate) pitch: cadmpeg_ir::scalar::NonZeroLength,
    pub(crate) start_angle: cadmpeg_ir::scalar::Angle,
    /// The turn sense about the direction in which the fitted curve advances.
    pub(crate) clockwise: bool,
    /// The signed half-angle of the cone the curve lies on, positive where the
    /// radius grows along the direction in which the curve advances. `None` for
    /// a cylindrical helix.
    pub(crate) taper: Option<cadmpeg_ir::scalar::Angle>,
}

/// Fit the native-axis helices whose owning lane holds one control stream.
pub(crate) fn fitted(
    ctx: &DecodeContext<'_>,
    histories: &[crate::records::FeatureHistory],
    lanes: &[crate::records::FeatureInputLane],
) -> Result<HashMap<String, Fit>, CodecError> {
    use crate::classification::{classify, FeatureClass};
    use crate::history::literals::{
        parse_angle_rad, parse_dimension_length_mm, parse_length_mm, parse_point3_mm,
        parse_positive_length_mm, parse_vector3, valid_direction,
    };
    use crate::resolved_features::scalars::{FeatureObjectNames, FeatureObjectStarts};

    if !histories
        .iter()
        .flat_map(|history| &history.features)
        .any(|record| classify(record) == Some(FeatureClass::Helix))
    {
        return Ok(HashMap::new());
    }
    let lane_objects = lanes
        .iter()
        .map(|lane| {
            let names = FeatureObjectNames::new(&lane.names);
            let starts = FeatureObjectStarts::new(histories, &names);
            (lane, names, starts)
        })
        .collect::<Vec<_>>();
    let mut fitted = HashMap::new();
    for record in histories
        .iter()
        .flat_map(|history| &history.features)
        .filter(|record| classify(record) == Some(FeatureClass::Helix))
    {
        let parameters = &record.parameters;
        let explicit = (|| {
            parse_point3_mm(record.properties.get("AxisOrigin")?)?;
            valid_direction(parse_vector3(record.properties.get("AxisDirection")?)?)
                .then_some(())?;
            parse_positive_length_mm(parameters.get("Radius")?)?;
            cadmpeg_ir::scalar::NonZeroLength::try_from(parse_length_mm(parameters.get("Pitch")?)?)
                .ok()?;
            cadmpeg_ir::scalar::PositiveReal::new(
                parameters.get("Revolutions")?.trim().parse().ok()?,
            )?;
            if let Some(angle) = parameters.get("StartAngle") {
                parse_angle_rad(angle)?;
            }
            Some(())
        })()
        .is_some();
        if explicit {
            continue;
        }
        let Some((rise, revolutions, start_angle)) = (|| {
            let rise = parse_dimension_length_mm(parameters.get("D3")?)?;
            let turns =
                cadmpeg_ir::scalar::PositiveReal::new(parameters.get("D5")?.trim().parse().ok()?)?;
            let angle = parse_angle_rad(parameters.get("D7")?)?;
            Some((rise, turns, angle))
        })() else {
            continue;
        };
        let clockwise = record
            .properties
            .get("Clockwise")
            .is_some_and(|value| matches!(value.as_str(), "1" | "true" | "True"));
        let stated_taper = parameters
            .get("D6")
            .and_then(|value| parse_angle_rad(value))
            .filter(|angle| angle.get() > 0.0);
        let mut meshes = Vec::new();
        for (lane, names, starts) in &lane_objects {
            let Some(name) = names.of(record) else {
                continue;
            };
            let end = starts.end(name.offset, lane.native_payload.len());
            let Some(object) = usize::try_from(name.offset)
                .ok()
                .and_then(|start| lane.native_payload.get(start..end))
            else {
                continue;
            };
            for stream in crate::parasolid::extract_streams_with_offsets(object, ctx)?.streams {
                if let Some(curve) = crate::parasolid::control_vertices::construction_curve(
                    ctx,
                    &stream.payload,
                    &stream.header,
                )? {
                    meshes.push(fit_points(ctx, curve)?);
                }
            }
        }
        let [points] = meshes.as_slice() else {
            continue;
        };
        let (Some(first), Some(last)) = (points.first(), points.last()) else {
            continue;
        };
        let displacement = Vector3::new(last.x - first.x, last.y - first.y, last.z - first.z);
        let (origin, axis, radius, clockwise, taper) = match stated_taper {
            Some(stated) => {
                let Some(cone) =
                    fit_conical_polyline(ctx, points, revolutions, stated, rise.get())?
                else {
                    continue;
                };
                (
                    cone.origin,
                    cone.axis,
                    cone.radius,
                    cone.clockwise,
                    Some(cone.taper),
                )
            }
            None => {
                let Some((origin, mut axis, radius, fitted_rise)) =
                    fit_helix_polyline(ctx, points, revolutions, clockwise)?
                else {
                    continue;
                };
                let flip_axis = fitted_rise * rise.get() < 0.0;
                if flip_axis {
                    axis = Vector3::new(-axis.x, -axis.y, -axis.z);
                }
                let advance = displacement.dot(axis) / revolutions.get();
                (
                    origin,
                    axis,
                    radius,
                    clockwise ^ flip_axis ^ (advance < 0.0),
                    None,
                )
            }
        };
        let length = cadmpeg_ir::scalar::Length::new(displacement.dot(axis) / revolutions.get())
            .ok_or_else(|| {
                CodecError::Malformed("SolidWorks projected length must be finite".into())
            })?;
        let Ok(pitch) = cadmpeg_ir::scalar::NonZeroLength::try_from(length) else {
            continue;
        };
        let radius = cadmpeg_ir::scalar::PositiveLength::new(radius).ok_or_else(|| {
            CodecError::Malformed("SolidWorks projected length must be finite".into())
        })?;
        fitted.insert(
            record.id.clone(),
            Fit {
                origin,
                axis,
                first: *first,
                radius,
                pitch,
                start_angle,
                clockwise,
                taper,
            },
        );
    }
    Ok(fitted)
}

/// Points taken on the stated curve in each knot span before the circular fit.
const SAMPLES_PER_SPAN: u32 = 8;

/// The points the circular fit reads: points on the stated curve, since its
/// control vertices need not lie on it, or the control vertices where the
/// stream states no valid knot vector.
fn fit_points(
    ctx: &DecodeContext<'_>,
    curve: ConstructionCurve,
) -> Result<Vec<Point3>, CodecError> {
    Ok(match curve.sample(ctx, SAMPLES_PER_SPAN)? {
        Some(points) => points,
        None => curve.vertices,
    })
}

// Mesh coordinates are an approximation of the analytic helix. This fixed
// relative bound is the decoder's promotion policy, not a value inferred from
// the mesh spacing.
const HELIX_MAX_RELATIVE_RESIDUAL: f64 = 5.0e-4;

/// The linear model of a helix in the chord-length fraction `t` of its points:
/// a constant, a term in `t`, and the cosine and sine of the stated sweep.
struct LinearModel {
    coefficients: [[f64; 3]; 4],
    axis: Vector3,
    radius_estimate: f64,
    sweep: f64,
    total: f64,
    parameters: Vec<f64>,
}

/// Fit the linear model and take its axis, the normalized cross product of the
/// cosine and sine vectors. `None` for a degenerate or non-finite model.
fn linear_model(
    ctx: &DecodeContext<'_>,
    points: &[Point3],
    revolutions: cadmpeg_ir::scalar::PositiveReal,
    clockwise: bool,
) -> Result<Option<LinearModel>, CodecError> {
    if points.len() < 6 {
        return Ok(None);
    }
    let mut parameters = ctx.alloc_filled(points.len(), 0.0, "fit SLDPRT helix parameters")?;
    for (index, pair) in points.windows(2).enumerate() {
        let delta = Vector3::new(
            pair[1].x - pair[0].x,
            pair[1].y - pair[0].y,
            pair[1].z - pair[0].z,
        );
        parameters[index + 1] = parameters[index] + delta.norm();
    }
    let sweep = std::f64::consts::TAU * revolutions.get() * if clockwise { -1.0 } else { 1.0 };
    Ok((|| {
        let total = *parameters.last()?;
        if !total.is_finite() || total <= 0.0 {
            return None;
        }
        let mut normal = [[0.0; 4]; 4];
        let mut rhs = [[0.0; 3]; 4];
        for (point, distance) in points.iter().zip(&parameters) {
            let t = distance / total;
            let row = [1.0, t, (sweep * t).cos(), (sweep * t).sin()];
            for i in 0..4 {
                for j in 0..4 {
                    normal[i][j] += row[i] * row[j];
                }
                rhs[i][0] += row[i] * point.x;
                rhs[i][1] += row[i] * point.y;
                rhs[i][2] += row[i] * point.z;
            }
        }
        let coefficients = solve_linear(normal, rhs)?;
        let cosine = Vector3::new(coefficients[2][0], coefficients[2][1], coefficients[2][2]);
        let sine = Vector3::new(coefficients[3][0], coefficients[3][1], coefficients[3][2]);
        let mut axis = cosine.cross(sine);
        let axis_length = axis.norm();
        if !axis_length.is_finite() || axis_length <= 0.0 {
            return None;
        }
        axis = Vector3::new(
            axis.x / axis_length,
            axis.y / axis_length,
            axis.z / axis_length,
        );
        let radius_estimate =
            (subtract_axis(cosine, axis).norm() + subtract_axis(sine, axis).norm()) * 0.5;
        if !radius_estimate.is_finite() || radius_estimate <= 0.0 {
            return None;
        }
        Some(LinearModel {
            coefficients,
            axis,
            radius_estimate,
            sweep,
            total,
            parameters: parameters.clone(),
        })
    })())
}

pub(super) fn fit_helix_polyline(
    ctx: &DecodeContext<'_>,
    points: &[Point3],
    revolutions: cadmpeg_ir::scalar::PositiveReal,
    clockwise: bool,
) -> Result<Option<(Point3, Vector3, f64, f64)>, CodecError> {
    let Some(model) = linear_model(ctx, points, revolutions, clockwise)? else {
        return Ok(None);
    };
    Ok((|| {
        let mut max_error = 0.0f64;
        for (point, distance) in points.iter().zip(&model.parameters) {
            let t = distance / model.total;
            let row = [1.0, t, (model.sweep * t).cos(), (model.sweep * t).sin()];
            for (coordinate, actual) in [point.x, point.y, point.z].into_iter().enumerate() {
                let fitted = (0..4)
                    .map(|i| row[i] * model.coefficients[i][coordinate])
                    .sum::<f64>();
                max_error = max_error.max((fitted - actual).abs());
            }
        }
        if max_error > model.radius_estimate * HELIX_MAX_RELATIVE_RESIDUAL {
            return None;
        }
        let (origin, radius) = fit_circle_on_axis(points, model.axis)?;
        let displacement = Vector3::new(
            points.last()?.x - points[0].x,
            points.last()?.y - points[0].y,
            points.last()?.z - points[0].z,
        );
        Some((origin, model.axis, radius, displacement.dot(model.axis)))
    })())
}

/// A helix on a cone, fitted to points on its stated curve.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ConeFit {
    /// On the axis, in the plane of the first point.
    pub(super) origin: Point3,
    /// The axis direction along which the displacement from the first to the
    /// last point has the sign of the stated rise.
    pub(super) axis: Vector3,
    /// The distance of the first point from the axis.
    pub(super) radius: f64,
    /// The turn sense about the direction in which the curve advances.
    pub(super) clockwise: bool,
    /// The signed half-angle of the cone, positive where the radius grows
    /// along the direction in which the curve advances.
    pub(super) taper: cadmpeg_ir::scalar::Angle,
}

/// Gauss-Newton iterations that refine one cone hypothesis.
const CONE_ITERATIONS: usize = 40;
/// The finite-difference step of the refinement, relative to the seed radius.
const CONE_STEP: f64 = 1.0e-6;

/// Fit the helix whose radius is `radius + height * tan(stated)` about an axis
/// to `points`, the stated half-angle being known. The linear model of the
/// cylindrical fit seeds the axis. Each sign of the slope is refined by least
/// squares of the radial distance to the cone; the points are accepted where
/// exactly one sign meets the bound of the cylindrical fit and the points sweep
/// the stated number of revolutions about the axis.
pub(super) fn fit_conical_polyline(
    ctx: &DecodeContext<'_>,
    points: &[Point3],
    revolutions: cadmpeg_ir::scalar::PositiveReal,
    stated: cadmpeg_ir::scalar::Angle,
    rise: f64,
) -> Result<Option<ConeFit>, CodecError> {
    let Some(model) = linear_model(ctx, points, revolutions, false)? else {
        return Ok(None);
    };
    Ok((|| {
        let magnitude = stated.get().abs();
        if magnitude >= std::f64::consts::FRAC_PI_2 || magnitude == 0.0 {
            return None;
        }
        let (first, last) = (points.first()?, points.last()?);
        let displacement = Vector3::new(last.x - first.x, last.y - first.y, last.z - first.z);
        let mut axis = model.axis;
        let advance = displacement.dot(axis) * rise;
        if advance == 0.0 || !advance.is_finite() {
            return None;
        }
        if advance < 0.0 {
            axis = Vector3::new(-axis.x, -axis.y, -axis.z);
        }
        let (centre, radius) = fit_circle_on_axis(points, axis)?;
        let advancing = displacement.dot(axis).signum();
        let mut accepted = None;
        for growth in [1.0, -1.0] {
            let Some(cone) = refine_cone(points, axis, centre, radius, growth * magnitude.tan())
            else {
                continue;
            };
            if cone.max_error > cone.mean_radius * HELIX_MAX_RELATIVE_RESIDUAL {
                continue;
            }
            let sweep = sweep_about(points, &cone)?;
            let stated_sweep = std::f64::consts::TAU * revolutions.get();
            if (sweep.abs() - stated_sweep).abs() > stated_sweep * HELIX_MAX_RELATIVE_RESIDUAL {
                continue;
            }
            if accepted.is_some() {
                return None;
            }
            accepted = Some((growth, sweep, cone));
        }
        let (growth, sweep, cone) = accepted?;
        Some(ConeFit {
            origin: cone.origin,
            axis: cone.axis,
            radius: cone.radius,
            clockwise: sweep * advancing < 0.0,
            taper: cadmpeg_ir::scalar::Angle::new(growth * advancing * magnitude)?,
        })
    })())
}

struct RefinedCone {
    axis: Vector3,
    origin: Point3,
    radius: f64,
    max_error: f64,
    mean_radius: f64,
}

/// The radial residuals of `points` against the cone `x` selects: `x[0..2]` tilt
/// the seed axis along its frame, `x[2..4]` shift the seed centre along it, and
/// `x[4]` is the radius at the plane of the first point.
fn cone_residuals(
    points: &[Point3],
    seed: Vector3,
    frame: (Vector3, Vector3),
    centre: Point3,
    slope: f64,
    x: [f64; 5],
) -> Option<(Vec<f64>, Vector3, Point3)> {
    let (u, v) = frame;
    let axis = Vector3::new(
        seed.x + x[0] * u.x + x[1] * v.x,
        seed.y + x[0] * u.y + x[1] * v.y,
        seed.z + x[0] * u.z + x[1] * v.z,
    )
    .unit()?;
    let origin = Point3::new(
        centre.x + x[2] * u.x + x[3] * v.x,
        centre.y + x[2] * u.y + x[3] * v.y,
        centre.z + x[2] * u.z + x[3] * v.z,
    );
    let first_height = points.first()?.vector_from(origin).dot(axis);
    let residuals = points
        .iter()
        .map(|point| {
            let offset = point.vector_from(origin);
            let height = offset.dot(axis);
            subtract_axis(offset, axis).norm() - (x[4] + slope * (height - first_height))
        })
        .collect::<Vec<_>>();
    residuals
        .iter()
        .all(|value| value.is_finite())
        .then_some((residuals, axis, origin))
}

fn refine_cone(
    points: &[Point3],
    seed: Vector3,
    centre: Point3,
    radius: f64,
    slope: f64,
) -> Option<RefinedCone> {
    let frame = perpendicular_frame(seed)?;
    let mut x = [0.0, 0.0, 0.0, 0.0, radius];
    let evaluate = |x: [f64; 5]| cone_residuals(points, seed, frame, centre, slope, x);
    let steps = [1.0, 1.0, radius, radius, radius].map(|scale| scale * CONE_STEP);
    for _ in 0..CONE_ITERATIONS {
        let (residuals, _, _) = evaluate(x)?;
        let mut columns = Vec::with_capacity(5);
        for (at, step) in steps.iter().enumerate() {
            let mut forward = x;
            forward[at] += step;
            let mut backward = x;
            backward[at] -= step;
            let (high, _, _) = evaluate(forward)?;
            let (low, _, _) = evaluate(backward)?;
            columns.push(
                high.iter()
                    .zip(&low)
                    .map(|(high, low)| (high - low) / (2.0 * step))
                    .collect::<Vec<_>>(),
            );
        }
        let mut normal = [[0.0; 5]; 5];
        let mut rhs = [[0.0; 1]; 5];
        for (row, residual) in residuals.iter().enumerate() {
            for i in 0..5 {
                rhs[i][0] -= columns[i][row] * residual;
                for j in 0..5 {
                    normal[i][j] += columns[i][row] * columns[j][row];
                }
            }
        }
        let step = solve_linear(normal, rhs)?;
        let mut settled = true;
        for i in 0..5 {
            x[i] += step[i][0];
            settled &= step[i][0].abs() <= steps[i] * CONE_STEP;
        }
        if settled {
            break;
        }
    }
    let (residuals, axis, origin) = evaluate(x)?;
    let first = points.first()?;
    let plane = first.vector_from(origin).dot(axis);
    let origin = Point3::new(
        origin.x + plane * axis.x,
        origin.y + plane * axis.y,
        origin.z + plane * axis.z,
    );
    let count = f64::from(u32::try_from(points.len()).ok()?);
    let mean_radius = points
        .iter()
        .map(|point| subtract_axis(point.vector_from(origin), axis).norm())
        .sum::<f64>()
        / count;
    (x[4] > 0.0 && mean_radius.is_finite() && mean_radius > 0.0).then_some(RefinedCone {
        axis,
        origin,
        radius: x[4],
        max_error: residuals.iter().fold(0.0_f64, |m, r| m.max(r.abs())),
        mean_radius,
    })
}

/// The signed angle the points sweep about the cone's axis, counted
/// counterclockwise about it. `None` where two successive points sweep half a
/// turn or more, which leaves the count ambiguous.
fn sweep_about(points: &[Point3], cone: &RefinedCone) -> Option<f64> {
    let (u, v) = perpendicular_frame(cone.axis)?;
    let mut previous: Option<f64> = None;
    let mut total = 0.0;
    for point in points {
        let offset = point.vector_from(cone.origin);
        let angle = offset.dot(v).atan2(offset.dot(u));
        if let Some(before) = previous {
            let mut delta = angle - before;
            if delta > std::f64::consts::PI {
                delta -= std::f64::consts::TAU;
            } else if delta < -std::f64::consts::PI {
                delta += std::f64::consts::TAU;
            }
            if delta.abs() >= std::f64::consts::FRAC_PI_2 {
                return None;
            }
            total += delta;
        }
        previous = Some(angle);
    }
    Some(total)
}

/// Two unit vectors that complete `axis` to a right-handed frame.
fn perpendicular_frame(axis: Vector3) -> Option<(Vector3, Vector3)> {
    let helper = if axis.x.abs() <= axis.y.abs() && axis.x.abs() <= axis.z.abs() {
        Vector3::new(1.0, 0.0, 0.0)
    } else if axis.y.abs() <= axis.z.abs() {
        Vector3::new(0.0, 1.0, 0.0)
    } else {
        Vector3::new(0.0, 0.0, 1.0)
    };
    let mut u = axis.cross(helper);
    let u_length = u.norm();
    if !u_length.is_finite() || u_length <= 0.0 {
        return None;
    }
    u = Vector3::new(u.x / u_length, u.y / u_length, u.z / u_length);
    let v = axis.cross(u);
    Some((u, v))
}

fn fit_circle_on_axis(points: &[Point3], axis: Vector3) -> Option<(Point3, f64)> {
    let (u, v) = perpendicular_frame(axis)?;
    let reference = points[0];
    let extent = points
        .iter()
        .map(|point| point.vector_from(reference).norm())
        .fold(0.0_f64, f64::max);
    // The normal equations mix the quadratic terms of the row with a constant
    // one, so the fitted coordinates are normalised before the solve. The scale
    // is the binade bound of the largest offset: it states an exponent alone, so
    // every significand reaches the solve unchanged and the normalisation cannot
    // move the answer. `power_of_two_bound` answers `None` for a zero or
    // non-finite extent, which is the degenerate span this refuses.
    let exponent = power_of_two_bound(extent)?;
    let mut normal = [[0.0; 3]; 3];
    let mut rhs = [0.0; 3];
    for point in points {
        let delta = Vector3::new(
            point.x - reference.x,
            point.y - reference.y,
            point.z - reference.z,
        );
        let x = scale_power_of_two(delta.dot(u), -exponent)?.get();
        let y = scale_power_of_two(delta.dot(v), -exponent)?.get();
        let row = [x, y, 1.0];
        let target = -(x * x + y * y);
        for i in 0..3 {
            rhs[i] += row[i] * target;
            for j in 0..3 {
                normal[i][j] += row[i] * row[j];
            }
        }
    }
    let solution = solve_linear(normal, rhs.map(|value| [value]))?.map(|row| row[0]);
    let center_u = -solution[0] * 0.5;
    let center_v = -solution[1] * 0.5;
    let radius_squared = center_u * center_u + center_v * center_v - solution[2];
    if !radius_squared.is_finite() || radius_squared <= 0.0 {
        return None;
    }
    let center_u = scale_power_of_two(center_u, exponent)?.get();
    let center_v = scale_power_of_two(center_v, exponent)?.get();
    let radius = scale_power_of_two(radius_squared.sqrt(), exponent)?.get();
    let origin = Point3::new(
        reference.x + center_u * u.x + center_v * v.x,
        reference.y + center_u * u.y + center_v * v.y,
        reference.z + center_u * u.z + center_v * v.z,
    );
    origin.is_finite().then_some((origin, radius))
}

fn subtract_axis(vector: Vector3, axis: Vector3) -> Vector3 {
    let axial = vector.dot(axis);
    Vector3::new(
        vector.x - axial * axis.x,
        vector.y - axial * axis.y,
        vector.z - axial * axis.z,
    )
}

/// Gauss-Jordan elimination with partial pivoting for several right-hand sides.
fn solve_linear<const N: usize, const M: usize>(
    mut matrix: [[f64; N]; N],
    mut rhs: [[f64; M]; N],
) -> Option<[[f64; M]; N]> {
    for column in 0..N {
        let pivot = (column..N).max_by(|left, right| {
            matrix[*left][column]
                .abs()
                .total_cmp(&matrix[*right][column].abs())
        })?;
        if matrix[pivot][column].abs() <= 1.0e-14 {
            return None;
        }
        matrix.swap(column, pivot);
        rhs.swap(column, pivot);
        let scale = matrix[column][column];
        for value in &mut matrix[column][column..] {
            *value /= scale;
        }
        for value in &mut rhs[column] {
            *value /= scale;
        }
        for row in 0..N {
            if row == column {
                continue;
            }
            let factor = matrix[row][column];
            let pivot_row = matrix[column];
            for (target, pivot) in matrix[row].iter_mut().zip(pivot_row).skip(column) {
                *target -= factor * pivot;
            }
            let rhs_pivot = rhs[column];
            for (target, pivot) in rhs[row].iter_mut().zip(rhs_pivot) {
                *target -= factor * pivot;
            }
        }
    }
    Some(rhs)
}

#[cfg(test)]
mod tests {

    const EPS_COORD_E12: f64 = 1.0e-12;
    const EPS_COORD_E9: f64 = 1.0e-9;
    const EPS_COORD_E6: f64 = 1.0e-6;
    const EPS_RADIUS: f64 = 1.0e-9;
    const EPS_VALUE: f64 = 1.0e-9;

    fn revolutions(value: f64) -> cadmpeg_ir::scalar::PositiveReal {
        cadmpeg_ir::scalar::PositiveReal::new(value).expect("positive revolutions")
    }

    // Four points of the exact circle of radius 5 about `(-5, 0, 0)` in the
    // plane normal to `z`. Every coordinate, the centre and the radius are
    // representable in f64, and the frame the fit builds for this axis is the
    // exact pair `u = (0, 1, 0)`, `v = (-1, 0, 0)`, so the answer is reachable
    // bit for bit. The largest offset from `points[0]` is `sqrt(50)`: a
    // normalisation by that value divides every fitted coordinate by an
    // irrational scale and loses the last bit of each one before the solve.
    #[test]
    fn circle_fit_normalisation_keeps_an_exact_centre_and_radius() {
        use cadmpeg_ir::math::{Point3, Vector3};
        let points = [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(-5.0, -5.0, 0.0),
            Point3::new(-2.0, -4.0, 0.0),
            Point3::new(-1.0, 3.0, 0.0),
        ];
        let (origin, radius) =
            super::fit_circle_on_axis(&points, Vector3::new(0.0, 0.0, 1.0)).unwrap();
        assert_eq!(origin.x, -5.0);
        assert_eq!(origin.y, 0.0);
        assert_eq!(origin.z, 0.0);
        assert_eq!(radius, 5.0);
    }

    #[test]
    fn helix_fit_preserves_small_model_units() {
        const RELATIVE_ERROR: f64 = 1e-10;

        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &[],
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .unwrap();
        for scale in [1e-8, 1.0, 1e8] {
            let points = (0..=16)
                .map(|index| {
                    let t = f64::from(index) / 16.0;
                    let angle = std::f64::consts::TAU * t;
                    cadmpeg_ir::math::Point3::new(
                        scale * angle.cos(),
                        scale * angle.sin(),
                        scale * t,
                    )
                })
                .collect::<Vec<_>>();
            let (origin, axis, radius, rise) =
                super::fit_helix_polyline(&ctx, &points, revolutions(1.0), false)
                    .unwrap()
                    .unwrap();
            assert!(origin.x.abs() / scale <= RELATIVE_ERROR);
            assert!(origin.y.abs() / scale <= RELATIVE_ERROR);
            assert!((axis.z - 1.0).abs() <= RELATIVE_ERROR);
            assert!((radius / scale - 1.0).abs() <= RELATIVE_ERROR);
            assert!((rise / scale - 1.0).abs() <= RELATIVE_ERROR);
        }
    }

    #[test]
    fn helix_polyline_fit_recovers_axis_radius_and_rise() {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &[],
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .unwrap();
        let points = (0..=64)
            .map(|index| {
                let t = f64::from(index) / 64.0;
                let angle = std::f64::consts::FRAC_PI_2 * t;
                cadmpeg_ir::math::Point3::new(
                    10.0 + 3.5 * angle.cos(),
                    20.0 - 3.2 * t,
                    30.0 + 3.5 * angle.sin(),
                )
            })
            .collect::<Vec<_>>();
        let (origin, axis, radius, rise) =
            super::fit_helix_polyline(&ctx, &points, revolutions(0.25), false)
                .unwrap()
                .unwrap();
        assert!((origin.x - 10.0).abs() < EPS_COORD_E9);
        assert!((origin.y - 20.0).abs() < EPS_COORD_E9);
        assert!((origin.z - 30.0).abs() < EPS_COORD_E9);
        assert!(axis.x.abs() < EPS_COORD_E9);
        assert!((axis.y + 1.0).abs() < EPS_COORD_E12);
        assert!(axis.z.abs() < EPS_COORD_E9);
        assert!((radius - 3.5).abs() < EPS_RADIUS);
        assert!((rise - 3.2).abs() < EPS_VALUE);
    }

    #[test]
    fn helix_fit_does_not_snap_axis_to_mesh_residual() {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &[],
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .unwrap();
        let axis_x: f64 = 4.0e-5;
        let axis_y = -(1.0 - axis_x * axis_x).sqrt();
        let points = (0..=64)
            .map(|index| {
                let t = f64::from(index) / 64.0;
                let angle = std::f64::consts::FRAC_PI_2 * t;
                let mut point = cadmpeg_ir::math::Point3::new(
                    10.0 + axis_x * 3.2 * t - 3.5 * axis_y.abs() * angle.sin(),
                    20.0 + axis_y * 3.2 * t - 3.5 * axis_x * angle.sin(),
                    30.0 + 3.5 * angle.cos(),
                );
                if index == 32 {
                    point.x += 2.0e-5;
                }
                point
            })
            .collect::<Vec<_>>();
        let (_, axis, radius, _) =
            super::fit_helix_polyline(&ctx, &points, revolutions(0.25), false)
                .unwrap()
                .unwrap();
        assert!(axis.x > 3.0e-5 && axis.x < 5.0e-5, "{axis:?}");
        assert!(axis.y < -0.999_999_99, "{axis:?}");
        assert!(axis.z.abs() < EPS_COORD_E6, "{axis:?}");
        assert!((radius - 3.5).abs() < 1.0e-5);
    }

    fn context() -> (
        cadmpeg_core::decode::DecodeArena,
        cadmpeg_core::decode::DecodePolicy,
    ) {
        (
            cadmpeg_core::decode::DecodeArena::new(),
            cadmpeg_core::decode::DecodePolicy::service(),
        )
    }

    struct Cone {
        axis: cadmpeg_ir::math::Vector3,
        centre: cadmpeg_ir::math::Point3,
        radius: f64,
        growth: f64,
        pitch: f64,
        revolutions: u32,
        clockwise: bool,
    }

    impl Cone {
        fn new(growth: f64, revolutions: u32, clockwise: bool) -> Self {
            Self {
                axis: cadmpeg_ir::math::Vector3::new(1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0),
                centre: cadmpeg_ir::math::Point3::new(5.0, -3.0, 7.0),
                radius: 4.0,
                growth,
                pitch: 1.5,
                revolutions,
                clockwise,
            }
        }

        // Points of the helix `radius + growth * height` about the axis, from
        // the plane of the centre, with 24 points in each turn.
        fn points(&self) -> Vec<cadmpeg_ir::math::Point3> {
            use cadmpeg_ir::math::{Point3, Vector3};
            let helper = Vector3::new(0.0, 0.0, 1.0);
            let u = self.axis.cross(helper);
            let u = Vector3::new(u.x / u.norm(), u.y / u.norm(), u.z / u.norm());
            let v = self.axis.cross(u);
            let count = self.revolutions * 24;
            (0..=count)
                .map(|index| {
                    let t = f64::from(index) / f64::from(count);
                    let turns = f64::from(self.revolutions) * t;
                    let sign = if self.clockwise { -1.0 } else { 1.0 };
                    let angle = std::f64::consts::TAU * turns * sign;
                    let height = self.pitch * turns;
                    let radius = self.radius + self.growth * height;
                    Point3::new(
                        self.centre.x
                            + height * self.axis.x
                            + radius * (angle.cos() * u.x + angle.sin() * v.x),
                        self.centre.y
                            + height * self.axis.y
                            + radius * (angle.cos() * u.y + angle.sin() * v.y),
                        self.centre.z
                            + height * self.axis.z
                            + radius * (angle.cos() * u.z + angle.sin() * v.z),
                    )
                })
                .collect()
        }
    }

    fn angle(value: f64) -> cadmpeg_ir::scalar::Angle {
        cadmpeg_ir::scalar::Angle::new(value).expect("finite angle")
    }

    fn ten_degrees() -> cadmpeg_ir::scalar::Angle {
        angle(10.0_f64.to_radians())
    }

    #[test]
    fn a_conical_sample_gives_its_axis_start_radius_and_taper() {
        for (clockwise, outward) in [(false, true), (true, true), (false, false), (true, false)] {
            let growth = ten_degrees().get().tan() * if outward { 1.0 } else { -1.0 };
            let cone = Cone::new(growth, 3, clockwise);
            let (arena, policy) = context();
            let (ctx, _) =
                cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
            let fit = super::fit_conical_polyline(
                &ctx,
                &cone.points(),
                revolutions(3.0),
                ten_degrees(),
                1.0,
            )
            .unwrap()
            .expect("a cone fits");
            assert!((fit.axis.x - cone.axis.x).abs() < EPS_COORD_E9, "{fit:?}");
            assert!((fit.axis.y - cone.axis.y).abs() < EPS_COORD_E9, "{fit:?}");
            assert!((fit.axis.z - cone.axis.z).abs() < EPS_COORD_E9, "{fit:?}");
            assert!(
                (fit.origin.x - cone.centre.x).abs() < EPS_COORD_E6,
                "{fit:?}"
            );
            assert!(
                (fit.origin.y - cone.centre.y).abs() < EPS_COORD_E6,
                "{fit:?}"
            );
            assert!(
                (fit.origin.z - cone.centre.z).abs() < EPS_COORD_E6,
                "{fit:?}"
            );
            assert!((fit.radius - 4.0).abs() < EPS_COORD_E6, "{fit:?}");
            assert_eq!(fit.clockwise, clockwise);
            let expected = ten_degrees().get() * if outward { 1.0 } else { -1.0 };
            assert!((fit.taper.get() - expected).abs() < EPS_COORD_E9, "{fit:?}");
        }
    }

    #[test]
    fn a_negative_stated_rise_orients_the_axis_against_the_advance_and_keeps_the_taper_along_it() {
        let growth = ten_degrees().get().tan();
        let mut cone = Cone::new(growth, 3, false);
        cone.axis = cadmpeg_ir::math::Vector3::new(1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0);
        let points = cone.points();
        let (arena, policy) = context();
        let (ctx, _) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let fit = super::fit_conical_polyline(&ctx, &points, revolutions(3.0), ten_degrees(), -1.0)
            .unwrap()
            .expect("a cone fits");
        let advance = points.last().unwrap().vector_from(points[0]);
        assert!(fit.axis.dot(advance) < 0.0, "{fit:?}");
        assert!(!fit.clockwise, "{fit:?}");
        assert!((fit.taper.get() - ten_degrees().get()).abs() < EPS_COORD_E9);
    }

    #[test]
    fn a_conical_fit_refuses_points_the_stated_cone_does_not_hold() {
        let growth = ten_degrees().get().tan();
        let cone = Cone::new(growth, 3, false);
        let (arena, policy) = context();
        let (ctx, _) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let fit = |points: &[cadmpeg_ir::math::Point3], turns: f64, stated| {
            super::fit_conical_polyline(&ctx, points, revolutions(turns), stated, 1.0).unwrap()
        };
        let points = cone.points();
        assert!(fit(&points, 3.0, ten_degrees()).is_some());

        let mut noisy = points.clone();
        noisy[points.len() / 2].x += 0.1;
        assert!(fit(&noisy, 3.0, ten_degrees()).is_none());

        assert!(fit(&points[..points.len() / 2], 3.0, ten_degrees()).is_none());
        assert!(fit(&points, 2.0, ten_degrees()).is_none());
        assert!(fit(&points, 3.0, angle(20.0_f64.to_radians())).is_none());
        assert!(fit(&points[..5], 3.0, ten_degrees()).is_none());

        let cylinder = Cone::new(0.0, 3, false).points();
        assert!(fit(&cylinder, 3.0, ten_degrees()).is_none());
    }

    #[test]
    fn a_cylindrical_sample_keeps_the_cylindrical_fit() {
        let cylinder = Cone::new(0.0, 3, false);
        let (arena, policy) = context();
        let (ctx, _) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let (_, axis, radius, rise) =
            super::fit_helix_polyline(&ctx, &cylinder.points(), revolutions(3.0), false)
                .unwrap()
                .expect("a cylinder fits");
        assert!((axis.x - cylinder.axis.x).abs() < EPS_COORD_E9, "{axis:?}");
        assert!((radius - 4.0).abs() < EPS_COORD_E6, "{radius}");
        assert!((rise - 4.5).abs() < EPS_COORD_E6, "{rise}");
        let cone = Cone::new(ten_degrees().get().tan(), 3, false);
        assert!(
            super::fit_helix_polyline(&ctx, &cone.points(), revolutions(3.0), false)
                .unwrap()
                .is_none()
        );
    }

    // The cubic B-spline through points of a helix at uniform parameters, with
    // averaged interior knots: the curve follows the helix and its control
    // vertices do not.
    fn interpolating_helix_stream(points: usize) -> Vec<u8> {
        use std::f64::consts::TAU;
        let last = f64::from(u32::try_from(points - 1).unwrap());
        let parameters = (0..points)
            .map(|index| f64::from(u32::try_from(index).unwrap()) / last)
            .collect::<Vec<_>>();
        let helix = |t: f64| {
            [
                10.0 * (2.0 * TAU * t).cos(),
                10.0 * (2.0 * TAU * t).sin(),
                10.0 * t,
            ]
        };
        let mut knots = vec![0.0; 4];
        for index in 1..points - 3 {
            knots.push((parameters[index] + parameters[index + 1] + parameters[index + 2]) / 3.0);
        }
        knots.extend([1.0; 4]);
        let basis = |index: usize, t: f64| {
            let mut values = (0..4)
                .map(|offset| {
                    let k = index + offset;
                    let in_span = knots[k] <= t && t < knots[k + 1];
                    let closing = t == 1.0 && knots[k] < 1.0 && knots[k + 1] == 1.0;
                    f64::from(u8::from(in_span || closing))
                })
                .collect::<Vec<_>>();
            for degree in 1..4 {
                for offset in 0..4 - degree {
                    let k = index + offset;
                    let left = knots[k + degree] - knots[k];
                    let right = knots[k + degree + 1] - knots[k + 1];
                    let a = if left > 0.0 {
                        (t - knots[k]) / left * values[offset]
                    } else {
                        0.0
                    };
                    let b = if right > 0.0 {
                        (knots[k + degree + 1] - t) / right * values[offset + 1]
                    } else {
                        0.0
                    };
                    values[offset] = a + b;
                }
            }
            values[0]
        };
        let mut matrix = parameters
            .iter()
            .map(|&t| {
                let mut row = (0..points).map(|index| basis(index, t)).collect::<Vec<_>>();
                row.extend(helix(t));
                row
            })
            .collect::<Vec<_>>();
        for column in 0..points {
            let pivot = (column..points)
                .max_by(|&a, &b| matrix[a][column].abs().total_cmp(&matrix[b][column].abs()))
                .unwrap();
            matrix.swap(column, pivot);
            for row in 0..points {
                if row != column {
                    let factor = matrix[row][column] / matrix[column][column];
                    let source = matrix[column].clone();
                    for (target, value) in matrix[row].iter_mut().zip(source).skip(column) {
                        *target -= factor * value;
                    }
                }
            }
        }
        let vertices = (0..points)
            .map(|row| {
                let pivot = matrix[row][row];
                [
                    matrix[row][points] / pivot,
                    matrix[row][points + 1] / pivot,
                    matrix[row][points + 2] / pivot,
                ]
            })
            .collect::<Vec<_>>();
        let mut distinct = vec![0.0];
        distinct.extend(knots[4..knots.len() - 4].iter().copied());
        distinct.push(1.0);
        let mut multiplicities = vec![4];
        multiplicities.extend(vec![1; distinct.len() - 2]);
        multiplicities.push(4);
        crate::test_support::parasolid::construction_curve::stream_spline(
            &vertices,
            3,
            &multiplicities,
            &distinct,
        )
    }

    /// A helix record with the given positional dimensions whose lane holds
    /// the two-turn construction curve of rise 10 and radius 10 after its
    /// name record.
    fn helix_with(dimensions: &[(&str, &str)]) -> (Vec<u8>, crate::records::FeatureHistory) {
        let mut payload = vec![0; 16];
        payload.extend(interpolating_helix_stream(65));
        let record = crate::records::Feature {
            id: "coil".into(),
            parent: "history".into(),
            xml_tag: "Feature".into(),
            tree_parent: None,
            source_id: crate::records::FeatureSource::from_value(9),
            ordinal: 9,
            name: "Coil".into(),
            kind: "Helix/Spiral".into(),
            input_class: Some("moHelix_c".into()),
            suppressed: false,
            parameters: dimensions
                .iter()
                .map(|(name, value)| {
                    (
                        cadmpeg_core::text::NonBlankString::new(*name).unwrap(),
                        (*value).to_owned(),
                    )
                })
                .collect(),
            dimension_properties: std::collections::BTreeMap::new(),
            properties: std::collections::BTreeMap::new(),
            text: None,
            content: Vec::new(),
        };
        let history = crate::records::FeatureHistory {
            id: "history".into(),
            part_name: None,
            properties: std::collections::BTreeMap::new(),
            content: Vec::new(),
            configurations: Vec::new(),
            features: vec![record],
        };
        (payload, history)
    }

    fn lane_of(payload: Vec<u8>) -> crate::records::FeatureInputLane {
        crate::records::FeatureInputLane {
            id: "lane#1".into(),
            configuration: None,
            native_payload: payload.into(),
            classes: Vec::new(),
            names: vec![crate::records::FeatureInputName {
                id: "name:coil".into(),
                parent: "lane#1".into(),
                ordinal: 0,
                offset: 0,
                object_id: crate::records::ObjectId::from_value(9),
                value: "Coil".into(),
            }],
            scalars: Vec::new(),
            relation_bindings: Vec::new(),
            relation_instances: Vec::new(),
            body_selections: Vec::new(),
            edge_selections: Vec::new(),
            surface_selections: Vec::new(),
            generated_surface_identities: Vec::new(),
            references: Vec::new(),
            sketch_entities: Vec::new(),
        }
    }

    #[test]
    fn a_record_without_d4_is_fitted_from_its_construction_curve() {
        for dimensions in [
            &[("D3", "10"), ("D5", "2"), ("D7", "0°")][..],
            &[("D3", "10"), ("Lead", "5"), ("D5", "2"), ("D7", "0°")][..],
        ] {
            let (payload, history) = helix_with(dimensions);
            let arena = cadmpeg_core::decode::DecodeArena::new();
            let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
                &payload,
                &arena,
                &cadmpeg_core::decode::DecodePolicy::service(),
            )
            .unwrap();
            let lanes = [lane_of(payload.clone())];
            let fits = super::fitted(&ctx, std::slice::from_ref(&history), &lanes).unwrap();
            let fit = fits.get("coil").expect("the curve fits without D4");
            assert!(
                (fit.radius.get() - 10.0).abs() < 1.0e-2,
                "{}",
                fit.radius.get()
            );
            assert!(
                (fit.axis.z.abs() - 1.0).abs() < EPS_COORD_E6,
                "{:?}",
                fit.axis
            );
            assert!(
                (fit.pitch.get().abs() - 5.0).abs() < 1.0e-2,
                "{}",
                fit.pitch.get()
            );
        }
    }

    #[test]
    fn a_fit_of_points_on_the_curve_succeeds_where_one_of_its_control_vertices_fails() {
        let bytes = interpolating_helix_stream(65);
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &bytes,
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .unwrap();
        let header = crate::parasolid::stream_header(&bytes).unwrap().unwrap();
        let curve = crate::parasolid::control_vertices::construction_curve(&ctx, &bytes, &header)
            .unwrap()
            .expect("construction curve");
        let controls = curve.vertices.clone();
        let sampled = super::fit_points(&ctx, curve).unwrap();
        assert!(
            super::fit_helix_polyline(&ctx, &controls, revolutions(2.0), false)
                .unwrap()
                .is_none()
        );
        let (_, axis, radius, rise) =
            super::fit_helix_polyline(&ctx, &sampled, revolutions(2.0), false)
                .unwrap()
                .expect("points on the curve fit");
        assert!(
            axis.x.abs() < EPS_COORD_E6 && axis.y.abs() < EPS_COORD_E6,
            "{axis:?}"
        );
        assert!((axis.z - 1.0).abs() < EPS_COORD_E6, "{axis:?}");
        assert!((radius - 10.0).abs() < 1.0e-2, "{radius}");
        assert!((rise - 10.0).abs() < 1.0e-6, "{rise}");
    }

    #[test]
    fn control_vertices_stand_in_where_the_stream_states_no_valid_knots() {
        let mut bytes = interpolating_helix_stream(65);
        let header = crate::parasolid::stream_header(&bytes).unwrap().unwrap();
        let marker = bytes
            .windows(3)
            .position(|window| window == [0, 127, 255])
            .unwrap();
        let multiplicity = marker + 3 + 6;
        bytes[multiplicity..multiplicity + 2].copy_from_slice(&9_u16.to_be_bytes());
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &bytes,
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .unwrap();
        let curve = crate::parasolid::control_vertices::construction_curve(&ctx, &bytes, &header)
            .unwrap()
            .expect("construction curve");
        let controls = curve.vertices.clone();
        assert_eq!(super::fit_points(&ctx, curve).unwrap(), controls);
    }
}
