//! Helix polyline fitting.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use crate::parasolid::control_vertices::construction_curve;
use crate::resolved_features::sweeps::paths::same_point;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::numeric::planar::circle;
use cadmpeg_ir::numeric::solve::solve_dense;
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};
use std::collections::HashMap;

/// The largest pivot at which the normal equations of a fit are singular.
const SINGULAR_PIVOT: f64 = 1.0e-14;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Fit {
    pub(crate) origin: Point3,
    pub(crate) axis: Vector3,
    pub(crate) first: Point3,
    pub(crate) radius: cadmpeg_ir::scalar::PositiveLength,
    pub(crate) pitch: cadmpeg_ir::scalar::NonZeroLength,
    pub(crate) start_angle: cadmpeg_ir::scalar::Angle,
    pub(crate) clockwise: bool,
    pub(crate) taper: Option<cadmpeg_ir::scalar::Angle>,
}

pub(crate) fn fitted(
    ctx: &DecodeContext<'_>,
    histories: &[crate::records::FeatureHistory],
    lanes: &[crate::records::FeatureInputLane],
    votes: &crate::resolved_features::stream_votes::StreamVotes,
) -> Result<HashMap<String, Fit>, CodecError> {
    use crate::classification::FeatureClass;
    use crate::history::literals::{
        parse_angle_rad, parse_dimension_display_length, parse_length_mm, parse_point3_mm,
        parse_positive_length_mm, parse_vector3, valid_direction,
    };
    use crate::records::classify;
    use crate::resolved_features::scalars::FeatureObjects;

    if !histories
        .iter()
        .flat_map(|history| &history.features)
        .any(|record| classify(record) == Some(FeatureClass::Helix))
    {
        return Ok(HashMap::new());
    }
    let lane_objects = lanes
        .iter()
        .map(|lane| (lane, FeatureObjects::new(histories, lane)))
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
            let turns =
                cadmpeg_ir::scalar::PositiveReal::new(parameters.get("D5")?.trim().parse().ok()?)?;
            // A helix of a pitch and turns shows no height: its height is the pitch times
            // the turns, and gives the sense of the axis alone.
            let rise = parameters.get("D3").or_else(|| {
                let cylinder = !parameters.contains_key("D6");
                parameters.get("D4").filter(|_| cylinder)
            });
            let rise = parse_dimension_display_length(rise?)?;
            let angle = parse_angle_rad(parameters.get("D7")?)?;
            Some((rise, turns, angle))
        })() else {
            continue;
        };
        let clockwise = record
            .properties
            .get("Clockwise")
            .is_some_and(|value| matches!(value.as_str(), "1" | "true" | "True"));
        let stated_taper = if let Some(value) = parameters.get("D6") {
            let Some(angle) = parse_angle_rad(value).filter(|angle| angle.get() > 0.0) else {
                continue;
            };
            Some(angle)
        } else {
            None
        };
        let mut meshes = Vec::new();
        for (lane, objects) in &lane_objects {
            let Some(span) = objects.span(record) else {
                continue;
            };
            let object = &lane.native_payload[span];
            for stream in crate::parasolid::extract_streams_with_offsets(object, ctx)?.streams {
                if let Some(curve) = construction_curve(&stream.payload)? {
                    meshes.push((*lane, curve.sample(ctx, SAMPLES_PER_SPAN)?));
                }
            }
        }
        // The curve of the stream of the active configuration decides.
        if meshes.iter().any(|(lane, _)| votes.is_active(lane)) {
            meshes.retain(|(lane, _)| votes.is_active(lane));
        }
        let Some((_, points)) = meshes.first() else {
            continue;
        };
        let same_mesh = |other: &Vec<Point3>| {
            other.len() == points.len()
                && other
                    .iter()
                    .zip(points)
                    .all(|(&other, &point)| same_point(other, point))
        };
        if !meshes.iter().skip(1).all(|(_, other)| same_mesh(other)) {
            continue;
        }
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

const SAMPLES_PER_SPAN: u32 = 8;

const HELIX_MAX_RELATIVE_RESIDUAL: f64 = 5.0e-4;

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
    let mut cumulative = 0.0;
    for (pair, slot) in points.windows(2).zip(&mut parameters[1..]) {
        let delta = Vector3::new(
            pair[1].x - pair[0].x,
            pair[1].y - pair[0].y,
            pair[1].z - pair[0].z,
        );
        cumulative += delta.norm();
        *slot = cumulative;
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
        solve_dense(&mut normal, &mut rhs, SINGULAR_PIVOT)?;
        let [_, _, cosine, sine] = rhs.map(|row| Vector3::new(row[0], row[1], row[2]));
        let (axis, _) = UnitVector3::normalized_with_length(cosine.cross(sine))?;
        let radius_estimate =
            (axis.perpendicular_part(cosine).norm() + axis.perpendicular_part(sine).norm()) * 0.5;
        if !radius_estimate.is_finite() || radius_estimate <= 0.0 {
            return None;
        }
        Some(LinearModel {
            coefficients: rhs,
            axis: *axis.as_raw(),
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

#[derive(Debug, Clone, PartialEq)]
pub(super) struct ConeFit {
    pub(super) origin: Point3,
    pub(super) axis: Vector3,
    pub(super) radius: f64,
    pub(super) clockwise: bool,
    pub(super) taper: cadmpeg_ir::scalar::Angle,
}

const CONE_ITERATIONS: usize = 40;
const CONE_STEP: f64 = 1.0e-6;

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
            let Some((sweep, _)) =
                axial_sweep(points, cone.origin, cone.axis, std::f64::consts::FRAC_PI_2)
            else {
                continue;
            };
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
            axis: *cone.axis.as_raw(),
            radius: cone.radius,
            clockwise: sweep * advancing < 0.0,
            taper: cadmpeg_ir::scalar::Angle::new(growth * advancing * magnitude)?,
        })
    })())
}

struct RefinedCone {
    axis: UnitVector3,
    origin: Point3,
    radius: f64,
    max_error: f64,
    mean_radius: f64,
}

fn cone_residuals(
    points: &[Point3],
    seed: UnitVector3,
    frame: (Vector3, Vector3),
    centre: Point3,
    slope: f64,
    x: [f64; 5],
) -> Option<(Vec<f64>, UnitVector3, Point3)> {
    let (u, v) = frame;
    let raw_seed = *seed.as_raw();
    let axis = UnitVector3::normalized(Vector3::new(
        raw_seed.x + x[0] * u.x + x[1] * v.x,
        raw_seed.y + x[0] * u.y + x[1] * v.y,
        raw_seed.z + x[0] * u.z + x[1] * v.z,
    ))?;
    let origin = Point3::new(
        centre.x + x[2] * u.x + x[3] * v.x,
        centre.y + x[2] * u.y + x[3] * v.y,
        centre.z + x[2] * u.z + x[3] * v.z,
    );
    let first_height = points.first()?.vector_from(origin).dot(*axis.as_raw());
    let residuals = points
        .iter()
        .map(|point| {
            let offset = point.vector_from(origin);
            let height = offset.dot(*axis.as_raw());
            axis.perpendicular_part(offset).norm() - (x[4] + slope * (height - first_height))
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
    let seed = UnitVector3::normalized(seed)?;
    let [u, v] = seed.derived_basis().map(Vector3::from);
    let frame = (u, v);
    let mut x = [0.0, 0.0, 0.0, 0.0, radius];
    let evaluate = |x: [f64; 5]| cone_residuals(points, seed, frame, centre, slope, x);
    let steps = [1.0, 1.0, radius, radius, radius].map(|scale| scale * CONE_STEP);
    for _ in 0..CONE_ITERATIONS {
        let (residuals, _, _) = evaluate(x)?;
        let mut columns = Vec::new();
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
        solve_dense(&mut normal, &mut rhs, SINGULAR_PIVOT)?;
        let step = rhs;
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
    let raw_axis = *axis.as_raw();
    let plane = first.vector_from(origin).dot(raw_axis);
    let origin = Point3::new(
        origin.x + plane * raw_axis.x,
        origin.y + plane * raw_axis.y,
        origin.z + plane * raw_axis.z,
    );
    let count = f64::from(u32::try_from(points.len()).ok()?);
    let mean_radius = points
        .iter()
        .map(|point| axis.perpendicular_part(point.vector_from(origin)).norm())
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

/// The pole rows of `surface` that run along v, or along u.
pub(crate) fn pole_lines(surface: &NurbsSurface, along_v: bool) -> Option<Vec<Vec<Point3>>> {
    let (u, v) = (surface.u_count(), surface.v_count());
    let (across, along) = if along_v { (u, v) } else { (v, u) };
    let pole = |at, step| {
        let pole = if along_v {
            surface.pole(at, step)
        } else {
            surface.pole(step, at)
        };
        pole.map(FinitePoint3::get)
    };
    (0..across)
        .map(|at| (0..along).map(|step| pole(at, step)).collect())
        .collect()
}

/// Signed unwrapped angular turn and axial advance of `points` about
/// `(origin, axis)`, counted counterclockwise about `axis`. Returns `None`
/// when fewer than two points are given, any point lies on the axis, or two
/// successive points turn by at least `max_step`.
pub(crate) fn axial_sweep(
    points: &[Point3],
    origin: Point3,
    axis: UnitVector3,
    max_step: f64,
) -> Option<(f64, f64)> {
    let [first, .., last] = points else {
        return None;
    };
    if !max_step.is_finite() || max_step <= 0.0 {
        return None;
    }
    let radial = |point: &Point3| axis.perpendicular_part(point.vector_from(origin)).unit();
    let mut previous = radial(first)?;
    let mut turn = 0.0;
    for point in &points[1..] {
        let current = radial(point)?;
        let step = axis
            .as_raw()
            .dot(previous.cross(current))
            .atan2(previous.dot(current));
        if !step.is_finite() || step.abs() >= max_step {
            return None;
        }
        turn += step;
        previous = current;
    }
    let advance = last.vector_from(*first).dot(*axis.as_raw());
    (turn.is_finite() && advance.is_finite()).then_some((turn, advance))
}

fn fit_circle_on_axis(points: &[Point3], axis: Vector3) -> Option<(Point3, f64)> {
    let axis = UnitVector3::normalized(axis)?;
    let [u, v] = axis.derived_basis().map(Vector3::from);
    let reference = *points.first()?;
    let planar = points
        .iter()
        .map(|point| {
            let offset = point.vector_from(reference);
            Point2::new(offset.dot(u), offset.dot(v))
        })
        .collect::<Vec<_>>();
    let (center, radius) = circle::fitted(&planar)?;
    let center = center.get();
    let origin = Point3::new(
        reference.x + center.u * u.x + center.v * v.x,
        reference.y + center.u * u.y + center.v * v.y,
        reference.z + center.u * u.z + center.v * v.z,
    );
    origin.is_finite().then_some((origin, radius))
}

#[cfg(test)]
mod tests {
    use crate::parasolid::control_vertices::ConstructionCurve;

    const EPS_COORD_E9: f64 = 1.0e-9;
    const EPS_COORD_E6: f64 = 1.0e-6;

    fn revolutions(value: f64) -> cadmpeg_ir::scalar::PositiveReal {
        cadmpeg_ir::scalar::PositiveReal::new(value).expect("positive revolutions")
    }

    #[test]
    fn axial_sweep_measures_turns_and_rejects_degenerate_or_aliased_steps() {
        use cadmpeg_ir::math::Point3;
        use cadmpeg_ir::scalar::UnitVector3;

        let origin = Point3::new(1.0, -2.0, 3.0);
        let axis = UnitVector3::Z_AXIS;
        let points: Vec<Point3> = (0_u8..=24)
            .map(|step| {
                let angle = f64::from(step) * std::f64::consts::TAU / 12.0;
                Point3::new(
                    origin.x + 3.0 * angle.cos(),
                    origin.y + 3.0 * angle.sin(),
                    origin.z + 0.5 * f64::from(step),
                )
            })
            .collect();
        let (turn, advance) =
            super::axial_sweep(&points, origin, axis, std::f64::consts::FRAC_PI_2).unwrap();
        assert!((turn - 2.0 * std::f64::consts::TAU).abs() < EPS_COORD_E9);
        assert!((advance - 12.0).abs() < EPS_COORD_E9);

        let on_axis = [origin, Point3::new(1.0, -2.0, 5.0)];
        assert_eq!(
            super::axial_sweep(&on_axis, origin, axis, std::f64::consts::FRAC_PI_2),
            None
        );
        let aliased = [
            Point3::new(origin.x + 2.0, origin.y, origin.z),
            Point3::new(origin.x, origin.y + 2.0, origin.z + 1.0),
        ];
        assert_eq!(
            super::axial_sweep(&aliased, origin, axis, std::f64::consts::FRAC_PI_2),
            None
        );
    }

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
    fn circle_fit_normalizes_non_unit_axis() {
        use cadmpeg_ir::math::{Point3, Vector3};
        let points = [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(-5.0, -5.0, 0.0),
            Point3::new(-2.0, -4.0, 0.0),
            Point3::new(-1.0, 3.0, 0.0),
        ];
        let (origin, radius) =
            super::fit_circle_on_axis(&points, Vector3::new(0.0, 0.0, 2.0)).unwrap();
        assert!((origin.x + 5.0).abs() < EPS_COORD_E9, "got {origin:?}");
        assert!(origin.y.abs() < EPS_COORD_E9, "got {origin:?}");
        assert!(origin.z.abs() < EPS_COORD_E9, "got {origin:?}");
        assert!((radius - 5.0).abs() < EPS_COORD_E9, "got {radius}");
    }

    #[test]
    fn helix_fit_preserves_small_model_units() {
        const RELATIVE_ERROR: f64 = 1e-10;

        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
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
    fn helix_fit_does_not_snap_axis_to_mesh_residual() {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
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

    fn interpolating_helix_stream(points: usize, shift: f64) -> Vec<u8> {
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
                    matrix[row][points] / pivot + shift,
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

    fn helix_with(
        dimensions: &[(&str, &str)],
        shift: f64,
    ) -> (Vec<u8>, crate::records::FeatureHistory) {
        let mut payload = vec![0; 16];
        payload.extend(interpolating_helix_stream(65, shift));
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

    /// A stated taper that is negative or not an angle is not an absent taper.
    #[test]
    fn a_negative_or_unreadable_taper_leaves_the_helix_unfitted() {
        for dimensions in [
            &[("D3", "10"), ("D5", "2"), ("D6", "-0.01°"), ("D7", "0°")][..],
            &[("D3", "10"), ("D5", "2"), ("D6", "nope"), ("D7", "0°")][..],
        ] {
            let (payload, history) = helix_with(dimensions, 0.0);
            let arena = cadmpeg_core::decode::DecodeArena::new();
            let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
                &payload,
                &arena,
                &cadmpeg_core::decode::DecodePolicy::service(),
            )
            .unwrap();
            let lanes = [lane_of(payload.clone())];
            let read = super::fitted(
                &ctx,
                std::slice::from_ref(&history),
                &lanes,
                &crate::resolved_features::stream_votes::StreamVotes::default(),
            )
            .unwrap();
            assert!(!read.contains_key("coil"), "{dimensions:?} produced a fit");
        }
    }

    /// A helix of a pitch and turns shows no height.
    #[test]
    fn a_record_without_a_height_is_fitted_with_its_pitch_and_turns() {
        for (dimensions, fits) in [
            (&[("D4", "5"), ("D5", "2"), ("D7", "0°")][..], true),
            (
                &[("D4", "5"), ("D5", "2"), ("D6", "3°"), ("D7", "0°")][..],
                false,
            ),
            (&[("D5", "2"), ("D7", "0°")][..], false),
        ] {
            let (payload, history) = helix_with(dimensions, 0.0);
            let arena = cadmpeg_core::decode::DecodeArena::new();
            let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
                &payload,
                &arena,
                &cadmpeg_core::decode::DecodePolicy::service(),
            )
            .unwrap();
            let lanes = [lane_of(payload.clone())];
            let read = super::fitted(
                &ctx,
                std::slice::from_ref(&history),
                &lanes,
                &crate::resolved_features::stream_votes::StreamVotes::default(),
            )
            .unwrap();
            let radius = read.get("coil").map(|fit| fit.radius.get());
            assert_eq!(
                radius.is_some_and(|radius| (radius - 10.0).abs() < 1.0e-2),
                fits
            );
        }
    }

    /// A second lane that stores the same helix is the same fit, not a second one.
    #[test]
    fn two_lanes_that_store_one_helix_keep_its_fit() {
        let (payload, history) = helix_with(&[("D4", "5"), ("D5", "2"), ("D7", "0°")], 0.0);
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &payload,
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .unwrap();
        let lanes = [lane_of(payload.clone()), lane_of(payload.clone())];
        let read = super::fitted(
            &ctx,
            std::slice::from_ref(&history),
            &lanes,
            &crate::resolved_features::stream_votes::StreamVotes::default(),
        )
        .unwrap();
        let radius = read.get("coil").map(|fit| fit.radius.get());
        assert!(
            radius.is_some_and(|radius| (radius - 10.0).abs() < 1.0e-2),
            "{radius:?}"
        );
    }

    /// Two lanes can store one helix with coordinates that differ in the last digit.
    #[test]
    fn two_lanes_whose_helices_differ_in_the_last_digit_keep_its_fit() {
        let dimensions = &[("D4", "5"), ("D5", "2"), ("D7", "0°")];
        let (first, history) = helix_with(dimensions, 0.0);
        let (second, _) = helix_with(dimensions, 1.0e-11);
        assert_ne!(first, second);
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &first,
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .unwrap();
        let lanes = [lane_of(first.clone()), lane_of(second)];
        let read = super::fitted(
            &ctx,
            std::slice::from_ref(&history),
            &lanes,
            &crate::resolved_features::stream_votes::StreamVotes::default(),
        )
        .unwrap();
        assert!(read.contains_key("coil"));
    }

    #[test]
    fn a_fit_of_points_on_the_curve_succeeds_where_one_of_its_control_vertices_fails() {
        let bytes = interpolating_helix_stream(65, 0.0);
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &bytes,
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .unwrap();
        let curve = super::construction_curve(&bytes)
            .unwrap()
            .expect("construction curve");
        let ConstructionCurve::Spline(spline) = &curve else {
            panic!("the stream states the knots");
        };
        let controls = spline.pole_rows().raw_points();
        let sampled = curve.sample(&ctx, super::SAMPLES_PER_SPAN).unwrap();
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
        let mut bytes = interpolating_helix_stream(65, 0.0);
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
        let curve = super::construction_curve(&bytes)
            .unwrap()
            .expect("construction curve");
        let ConstructionCurve::Vertices(controls) = &curve else {
            panic!("the stream states no valid knots");
        };
        let controls = controls.clone();
        assert_eq!(
            curve.sample(&ctx, super::SAMPLES_PER_SPAN).unwrap(),
            controls
        );
    }
}
