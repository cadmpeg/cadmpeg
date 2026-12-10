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
            parse_dimension_length_mm(parameters.get("D4")?)?;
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
        let Some((origin, mut axis, radius, fitted_rise)) =
            fit_helix_polyline(ctx, points, revolutions, clockwise)?
        else {
            continue;
        };
        let flip_axis = fitted_rise * rise.get() < 0.0;
        if flip_axis {
            axis = Vector3::new(-axis.x, -axis.y, -axis.z);
        }
        let (Some(first), Some(last)) = (points.first(), points.last()) else {
            continue;
        };
        let displacement = Vector3::new(last.x - first.x, last.y - first.y, last.z - first.z);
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
                clockwise: clockwise ^ flip_axis ^ (pitch.get() < 0.0),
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

pub(super) fn fit_helix_polyline(
    ctx: &DecodeContext<'_>,
    points: &[Point3],
    revolutions: cadmpeg_ir::scalar::PositiveReal,
    clockwise: bool,
) -> Result<Option<(Point3, Vector3, f64, f64)>, CodecError> {
    if points.len() < 6 {
        return Ok(None);
    }
    let revolutions = revolutions.get();
    let mut parameters = ctx.alloc_filled(points.len(), 0.0, "fit SLDPRT helix parameters")?;
    for (index, pair) in points.windows(2).enumerate() {
        let delta = Vector3::new(
            pair[1].x - pair[0].x,
            pair[1].y - pair[0].y,
            pair[1].z - pair[0].z,
        );
        parameters[index + 1] = parameters[index] + delta.norm();
    }
    Ok((|| {
        let total = *parameters.last()?;
        if !total.is_finite() || total <= 0.0 {
            return None;
        }
        let angle = std::f64::consts::TAU * revolutions * if clockwise { -1.0 } else { 1.0 };
        let mut normal = [[0.0; 4]; 4];
        let mut rhs = [[0.0; 3]; 4];
        for (point, distance) in points.iter().zip(parameters) {
            let t = distance / total;
            let row = [1.0, t, (angle * t).cos(), (angle * t).sin()];
            for i in 0..4 {
                for j in 0..4 {
                    normal[i][j] += row[i] * row[j];
                }
                rhs[i][0] += row[i] * point.x;
                rhs[i][1] += row[i] * point.y;
                rhs[i][2] += row[i] * point.z;
            }
        }
        let x = solve_four(normal, rhs)?;
        let cosine = Vector3::new(x[2][0], x[2][1], x[2][2]);
        let sine = Vector3::new(x[3][0], x[3][1], x[3][2]);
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
        let radial_cosine = subtract_axis(cosine, axis);
        let radial_sine = subtract_axis(sine, axis);
        let radius_estimate = (radial_cosine.norm() + radial_sine.norm()) * 0.5;
        if !radius_estimate.is_finite() || radius_estimate <= 0.0 {
            return None;
        }
        let mut max_error = 0.0f64;
        for (point, distance) in
            points
                .iter()
                .zip(
                    std::iter::once(0.0).chain(points.windows(2).scan(0.0, |sum, pair| {
                        let delta = Vector3::new(
                            pair[1].x - pair[0].x,
                            pair[1].y - pair[0].y,
                            pair[1].z - pair[0].z,
                        );
                        *sum += delta.norm();
                        Some(*sum)
                    })),
                )
        {
            let t = distance / total;
            let row = [1.0, t, (angle * t).cos(), (angle * t).sin()];
            for (coordinate, actual) in [point.x, point.y, point.z].into_iter().enumerate() {
                let fitted = (0..4).map(|i| row[i] * x[i][coordinate]).sum::<f64>();
                max_error = max_error.max((fitted - actual).abs());
            }
        }
        if max_error > radius_estimate * HELIX_MAX_RELATIVE_RESIDUAL {
            return None;
        }
        let (origin, radius) = fit_circle_on_axis(points, axis)?;
        let displacement = Vector3::new(
            points.last()?.x - points[0].x,
            points.last()?.y - points[0].y,
            points.last()?.z - points[0].z,
        );
        Some((origin, axis, radius, displacement.dot(axis)))
    })())
}

fn fit_circle_on_axis(points: &[Point3], axis: Vector3) -> Option<(Point3, f64)> {
    let helper = if axis.x.abs() <= axis.y.abs() && axis.x.abs() <= axis.z.abs() {
        Vector3::new(1.0, 0.0, 0.0)
    } else if axis.y.abs() <= axis.z.abs() {
        Vector3::new(0.0, 1.0, 0.0)
    } else {
        Vector3::new(0.0, 0.0, 1.0)
    };
    let mut u = axis.cross(helper);
    let u_length = u.norm();
    u = Vector3::new(u.x / u_length, u.y / u_length, u.z / u_length);
    let v = axis.cross(u);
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
    let solution = solve_three(normal, rhs)?;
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

fn solve_three(mut matrix: [[f64; 3]; 3], mut rhs: [f64; 3]) -> Option<[f64; 3]> {
    for column in 0..3 {
        let pivot = (column..3).max_by(|left, right| {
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
        rhs[column] /= scale;
        for row in 0..3 {
            if row == column {
                continue;
            }
            let factor = matrix[row][column];
            let pivot_row = matrix[column];
            for (target, pivot) in matrix[row].iter_mut().zip(pivot_row).skip(column) {
                *target -= factor * pivot;
            }
            rhs[row] -= factor * rhs[column];
        }
    }
    Some(rhs)
}

fn subtract_axis(vector: Vector3, axis: Vector3) -> Vector3 {
    let axial = vector.dot(axis);
    Vector3::new(
        vector.x - axial * axis.x,
        vector.y - axial * axis.y,
        vector.z - axial * axis.z,
    )
}

fn solve_four(mut matrix: [[f64; 4]; 4], mut rhs: [[f64; 3]; 4]) -> Option<[[f64; 3]; 4]> {
    for column in 0..4 {
        let pivot = (column..4).max_by(|left, right| {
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
        for row in 0..4 {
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
