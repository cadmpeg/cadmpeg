// SPDX-License-Identifier: Apache-2.0
//! The curve and surface records that the text and the binary form of a shape
//! set store in one order.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};

use super::record_source::RecordSource;
use super::{
    extend_periodic_knots, periodic_knot_padding, NestedCurve, NestedCurve2d, NestedSurface,
    NurbsCurve2d, TextCurve, TextCurve2d, TextSurface, MAX_GEOMETRY_NESTING_DEPTH,
};

fn within_nesting<S: RecordSource>(_: &S, depth: usize, family: &str) -> Result<(), CodecError> {
    if depth > MAX_GEOMETRY_NESTING_DEPTH {
        return Err(CodecError::malformed(format_args!(
            "{} {family} nesting exceeds {MAX_GEOMETRY_NESTING_DEPTH}",
            S::FORM
        )));
    }
    Ok(())
}

fn next_depth(depth: usize) -> Result<usize, CodecError> {
    depth
        .checked_add(1)
        .ok_or_else(|| CodecError::Malformed("geometry nesting depth overflows".into()))
}

const KEPT_PCURVE_KNOTS: usize = 2_000_000;

fn unknown_family<S: RecordSource>(
    _: &S,
    family: &str,
    kind: u64,
    table_index: usize,
) -> CodecError {
    CodecError::NotImplemented(format!(
        "{} {family} family {kind} at table index {table_index}",
        S::FORM
    ))
}

pub(super) fn increasing_range(
    label: &str,
    range: [FiniteReal; 2],
) -> Result<[FiniteReal; 2], CodecError> {
    if range[0] > range[1] {
        return Err(CodecError::malformed(format_args!(
            "{label} parameter range is reversed"
        )));
    }
    Ok(range)
}

fn read_direction(
    source: &mut impl RecordSource,
    label: &str,
) -> Result<FiniteVector3, CodecError> {
    let direction = source.vector3(label)?;
    if direction.get().norm() == 0.0 {
        return Err(CodecError::malformed(format_args!("{label} is zero")));
    }
    Ok(direction)
}

pub(super) fn read_real_pair(
    source: &mut impl RecordSource,
    label: &str,
) -> Result<[FiniteReal; 2], CodecError> {
    Ok([source.real(label)?, source.real(label)?])
}

pub(super) fn read_range(
    source: &mut impl RecordSource,
    label: &str,
) -> Result<[FiniteReal; 2], CodecError> {
    increasing_range(label, read_real_pair(source, label)?)
}

fn nested<T, N>(admit: fn(T) -> Result<N, String>, record: T) -> Result<N, CodecError> {
    admit(record).map_err(CodecError::Malformed)
}

pub(super) fn read_curve2d(
    source: &mut impl RecordSource,
    depth: usize,
    table_index: usize,
) -> Result<TextCurve2d, CodecError> {
    within_nesting(source, depth, "parameter-curve")?;
    Ok(match source.family_code("2D curve type")? {
        1 => TextCurve2d::Line {
            origin: source.point2("2D line origin")?,
            direction: source.point2("2D line direction")?,
        },
        2 => TextCurve2d::Circle {
            center: source.point2("2D circle center")?,
            x_axis: source.point2("2D circle x axis")?,
            y_axis: source.point2("2D circle y axis")?,
            radius: source.real("2D circle radius")?,
        },
        3 => TextCurve2d::Ellipse {
            center: source.point2("2D ellipse center")?,
            x_axis: source.point2("2D ellipse x axis")?,
            y_axis: source.point2("2D ellipse y axis")?,
            major_radius: source.real("2D ellipse major radius")?,
            minor_radius: source.real("2D ellipse minor radius")?,
        },
        4 => TextCurve2d::Parabola {
            vertex: source.point2("2D parabola vertex")?,
            x_axis: source.point2("2D parabola x axis")?,
            y_axis: source.point2("2D parabola y axis")?,
            focal_distance: source.real("2D parabola focal distance")?,
        },
        5 => TextCurve2d::Hyperbola {
            center: source.point2("2D hyperbola center")?,
            x_axis: source.point2("2D hyperbola x axis")?,
            y_axis: source.point2("2D hyperbola y axis")?,
            major_radius: source.real("2D hyperbola major radius")?,
            minor_radius: source.real("2D hyperbola minor radius")?,
        },
        kind @ (6 | 7) => {
            let spline = if kind == 6 {
                read_bezier(source, 2, |source| source.point2("2D Bezier pole"))?
            } else {
                read_bspline(source, 2, parameter_curve_knot_bound, |source| {
                    source.point2("2D B-spline pole")
                })?
            };
            TextCurve2d::Nurbs(NurbsCurve2d {
                degree: spline.degree,
                knots: spline.knots,
                control_points: spline.poles,
                weights: spline.weights,
                periodic: spline.periodic,
            })
        }
        8 => TextCurve2d::Trimmed {
            parameter_range: read_range(source, "trimmed 2D curve")?,
            basis: nested(
                NestedCurve2d::try_new,
                read_curve2d(source, next_depth(depth)?, table_index)?,
            )?,
        },
        9 => TextCurve2d::Offset {
            distance: source.real("offset 2D curve distance")?,
            basis: nested(
                NestedCurve2d::try_new,
                read_curve2d(source, next_depth(depth)?, table_index)?,
            )?,
        },
        other => return Err(unknown_family(source, "2D curve", other, table_index)),
    })
}

pub(super) fn read_curve(
    source: &mut impl RecordSource,
    depth: usize,
    table_index: usize,
) -> Result<TextCurve, CodecError> {
    within_nesting(source, depth, "3D curve")?;
    Ok(match source.family_code("curve type")? {
        1 => TextCurve::Line {
            origin: source.point3("line origin")?,
            direction: source.vector3("line direction")?,
        },
        2 => {
            let (center, axis, ref_direction) = read_conic_frame(source)?;
            TextCurve::Circle {
                center,
                axis,
                ref_direction,
                radius: source.real("circle radius")?,
            }
        }
        3 => {
            let (center, axis, major_direction) = read_conic_frame(source)?;
            TextCurve::Ellipse {
                center,
                axis,
                major_direction,
                major_radius: source.real("ellipse major radius")?,
                minor_radius: source.real("ellipse minor radius")?,
            }
        }
        4 => {
            let (vertex, axis, major_direction) = read_conic_frame(source)?;
            TextCurve::Parabola {
                vertex,
                axis,
                major_direction,
                focal_distance: source.real("parabola focal distance")?,
            }
        }
        5 => {
            let (center, axis, major_direction) = read_conic_frame(source)?;
            TextCurve::Hyperbola {
                center,
                axis,
                major_direction,
                major_radius: source.real("hyperbola major radius")?,
                minor_radius: source.real("hyperbola minor radius")?,
            }
        }
        kind @ (6 | 7) => {
            let spline = if kind == 6 {
                read_bezier(source, 3, |source| source.point3("Bezier pole"))?
            } else {
                read_bspline(
                    source,
                    3,
                    |_, poles, degree| knot_vector_length(poles, degree),
                    |source| source.point3("B-spline pole"),
                )?
            };
            TextCurve::Nurbs(
                NurbsCurve::from_finite_lanes(
                    spline.degree,
                    spline.knots,
                    spline.poles,
                    spline.weights,
                    spline.periodic,
                )
                .map_err(CodecError::malformed)?,
            )
        }
        8 => TextCurve::Trimmed {
            parameter_range: read_range(source, "trimmed curve")?,
            basis: nested(
                NestedCurve::try_new,
                read_curve(source, next_depth(depth)?, table_index)?,
            )?,
        },
        9 => TextCurve::Offset {
            distance: source.real("offset curve distance")?,
            direction: read_direction(source, "offset curve direction")?,
            basis: nested(
                NestedCurve::try_new,
                read_curve(source, next_depth(depth)?, table_index)?,
            )?,
        },
        other => return Err(unknown_family(source, "3D curve", other, table_index)),
    })
}

fn read_conic_frame(
    source: &mut impl RecordSource,
) -> Result<(FinitePoint3, FiniteVector3, FiniteVector3), CodecError> {
    let frame = (
        source.point3("conic origin")?,
        source.vector3("conic axis")?,
        source.vector3("conic x direction")?,
    );
    source.vector3("conic y direction")?;
    Ok(frame)
}

pub(super) fn read_surface(
    source: &mut impl RecordSource,
    depth: usize,
    table_index: usize,
) -> Result<TextSurface, CodecError> {
    within_nesting(source, depth, "surface")?;
    Ok(match source.family_code("surface type")? {
        kind @ 1..=5 => read_analytic_surface(
            source,
            u8::try_from(kind).map_err(|_| CodecError::malformed("surface kind overflow"))?,
        )?,
        6 => TextSurface::Extrusion {
            direction: read_direction(source, "extrusion direction")?,
            directrix: nested(
                NestedCurve::try_new,
                read_curve(source, next_depth(depth)?, table_index)?,
            )?,
        },
        7 => TextSurface::Revolution {
            axis_origin: source.point3("revolution axis origin")?,
            axis_direction: read_direction(source, "revolution axis direction")?,
            directrix: nested(
                NestedCurve::try_new,
                read_curve(source, next_depth(depth)?, table_index)?,
            )?,
        },
        8 => TextSurface::Nurbs(read_bezier_surface(source)?),
        9 => TextSurface::Nurbs(read_bspline_surface(source)?),
        10 => TextSurface::Trimmed {
            parameter_ranges: [
                read_range(source, "trimmed surface")?,
                read_range(source, "trimmed surface")?,
            ],
            basis: nested(
                NestedSurface::try_new,
                read_surface(source, next_depth(depth)?, table_index)?,
            )?,
        },
        11 => TextSurface::Offset {
            distance: source.real("offset surface distance")?,
            basis: nested(
                NestedSurface::try_new,
                read_surface(source, next_depth(depth)?, table_index)?,
            )?,
        },
        other => return Err(unknown_family(source, "surface", other, table_index)),
    })
}

fn read_analytic_surface(
    source: &mut impl RecordSource,
    kind: u8,
) -> Result<TextSurface, CodecError> {
    let origin = source.point3("surface origin")?;
    let axis = source.vector3("surface axis")?;
    let ref_direction = source.vector3("surface reference direction")?;
    let y_direction = source.vector3("surface y direction")?;
    let reversed = frame_v_reversed(axis.get(), ref_direction.get(), y_direction.get());
    Ok(match kind {
        1 => TextSurface::Plane {
            origin,
            axis,
            u_axis: ref_direction,
            v_reversed: reversed,
        },
        2 => TextSurface::Cylinder {
            origin,
            axis,
            ref_direction,
            radius: source.real("cylinder radius")?,
            u_reversed: reversed,
        },
        3 => TextSurface::Cone {
            origin,
            axis,
            ref_direction,
            radius: source.real("cone radius")?,
            half_angle: source.real("cone half angle")?,
            u_reversed: reversed,
        },
        4 => TextSurface::Sphere {
            center: origin,
            axis,
            ref_direction,
            radius: source.real("sphere radius")?,
            u_reversed: reversed,
        },
        _ => TextSurface::Torus {
            center: origin,
            axis,
            ref_direction,
            major_radius: source.real("torus major radius")?,
            minor_radius: source.real("torus minor radius")?,
            u_reversed: reversed,
        },
    })
}

fn frame_v_reversed(axis: Vector3, x_axis: Vector3, y_axis: Vector3) -> bool {
    let expected_y = Vector3::new(
        axis.y.mul_add(x_axis.z, -axis.z * x_axis.y),
        axis.z.mul_add(x_axis.x, -axis.x * x_axis.z),
        axis.x.mul_add(x_axis.y, -axis.y * x_axis.x),
    );
    expected_y.x.mul_add(
        y_axis.x,
        expected_y.y.mul_add(y_axis.y, expected_y.z * y_axis.z),
    ) < 0.0
}

struct SplineRecord<P> {
    degree: u32,
    knots: Vec<FiniteReal>,
    poles: Vec<P>,
    weights: Option<Vec<FiniteReal>>,
    periodic: bool,
}

fn read_bezier<S: RecordSource, P>(
    source: &mut S,
    reals: usize,
    pole: impl FnMut(&mut S) -> Result<P, CodecError>,
) -> Result<SplineRecord<P>, CodecError> {
    let rational = source.flag("Bezier rational flag")?;
    let degree = source.degree("Bezier degree")?;
    let pole_count = pole_count_of(degree)?;
    source.bounded("Bezier pole", pole_count, reals)?;
    let (poles, weights) = weighted_poles(source, pole_count, rational, pole)?;
    Ok(SplineRecord {
        degree,
        knots: clamped_bezier_knots(pole_count)?,
        poles,
        weights,
        periodic: false,
    })
}

fn read_bspline<S: RecordSource, P: Clone>(
    source: &mut S,
    reals: usize,
    knot_bound: impl Fn(&S, usize, u32) -> Result<usize, CodecError>,
    pole: impl FnMut(&mut S) -> Result<P, CodecError>,
) -> Result<SplineRecord<P>, CodecError> {
    let rational = source.flag("B-spline rational flag")?;
    let periodic = source.flag("B-spline periodic flag")?;
    let degree = source.degree("B-spline degree")?;
    let pole_count = source.elements("B-spline pole count", reals, 0)?;
    let knot_count = source.elements("B-spline knot count", 1, 1)?;
    let (mut poles, mut weights) = weighted_poles(source, pole_count, rational, pole)?;
    let maximum = knot_bound(source, pole_count, degree)?;
    let knots = read_knots(source, knot_count, degree, maximum)?;
    let padding = if periodic {
        periodic_knot_padding(&knots, degree)?
    } else {
        0
    };
    let knots = periodic_to_full(knots, &mut poles, weights.as_mut(), padding)?;
    Ok(SplineRecord {
        degree,
        knots,
        poles,
        weights,
        periodic,
    })
}

fn read_bezier_surface(source: &mut impl RecordSource) -> Result<NurbsSurface, CodecError> {
    let u_rational = source.flag("Bezier u rational flag")?;
    let v_rational = source.flag("Bezier v rational flag")?;
    let u_degree = source.degree("Bezier u degree")?;
    let v_degree = source.degree("Bezier v degree")?;
    let u_count = pole_count_of(u_degree)?;
    let v_count = pole_count_of(v_degree)?;
    let (control_points, weights) =
        read_pole_grid(source, u_count, v_count, u_rational || v_rational)?;
    NurbsSurface::from_finite_lanes(
        NurbsSurfaceAxis::new(u_degree, clamped_bezier_knots(u_count)?, false),
        NurbsSurfaceAxis::new(v_degree, clamped_bezier_knots(v_count)?, false),
        NurbsSurfaceLanes::new(
            grid_rows(control_points, v_count)?,
            weights
                .map(|values| grid_rows(values, v_count))
                .transpose()?,
        ),
        false,
    )
    .map_err(CodecError::malformed)
}

fn read_bspline_surface(source: &mut impl RecordSource) -> Result<NurbsSurface, CodecError> {
    let u_rational = source.flag("B-spline u rational flag")?;
    let v_rational = source.flag("B-spline v rational flag")?;
    let u_periodic = source.flag("B-spline u periodic flag")?;
    let v_periodic = source.flag("B-spline v periodic flag")?;
    let u_degree = source.degree("B-spline u degree")?;
    let v_degree = source.degree("B-spline v degree")?;
    let u_count = source.elements("B-spline u pole count", 0, 0)?;
    let v_count = source.elements("B-spline v pole count", 0, 0)?;
    let u_knot_count = source.elements("B-spline u knot count", 1, 1)?;
    let v_knot_count = source.elements("B-spline v knot count", 1, 1)?;
    let (control_points, weights) =
        read_pole_grid(source, u_count, v_count, u_rational || v_rational)?;
    let u_maximum = knot_vector_length(u_count, u_degree)?;
    let u_knots = read_knots(source, u_knot_count, u_degree, u_maximum)?;
    let v_maximum = knot_vector_length(v_count, v_degree)?;
    let v_knots = read_knots(source, v_knot_count, v_degree, v_maximum)?;
    normalize_periodic_surface(
        [u_degree, v_degree],
        [u_knots, v_knots],
        [u_count, v_count],
        control_points,
        weights,
        [u_periodic, v_periodic],
    )
}

fn checked_grid_count(u_count: usize, v_count: usize, label: &str) -> Result<usize, CodecError> {
    if u_count == 0 || v_count == 0 {
        return Err(CodecError::malformed(format_args!(
            "{label} pole grid is empty"
        )));
    }
    u_count
        .checked_mul(v_count)
        .ok_or_else(|| CodecError::malformed(format_args!("{label} pole count overflows")))
}

type Poles<P> = (Vec<P>, Option<Vec<FiniteReal>>);

fn read_pole_grid(
    source: &mut impl RecordSource,
    u_count: usize,
    v_count: usize,
    rational: bool,
) -> Result<Poles<FinitePoint3>, CodecError> {
    let count = checked_grid_count(u_count, v_count, "surface")?;
    source.bounded("surface pole", count, 3)?;
    weighted_poles(source, count, rational, |source| {
        source.point3("surface pole")
    })
}

fn weighted_poles<S: RecordSource, P>(
    source: &mut S,
    count: usize,
    rational: bool,
    mut pole: impl FnMut(&mut S) -> Result<P, CodecError>,
) -> Result<Poles<P>, CodecError> {
    let mut poles = Vec::new();
    let mut weights = rational.then(Vec::new);
    for _ in 0..count {
        poles.push(pole(source)?);
        if let Some(weights) = &mut weights {
            weights.push(source.real("pole weight")?);
        }
    }
    Ok((poles, weights))
}

pub(super) fn read_knots(
    source: &mut impl RecordSource,
    count: usize,
    degree: u32,
    maximum: usize,
) -> Result<Vec<FiniteReal>, CodecError> {
    let max_multiplicity = u64::from(degree)
        .checked_add(1)
        .ok_or_else(|| CodecError::Malformed("B-spline degree overflows".into()))?;
    let mut knots = Vec::new();
    for _ in 0..count {
        let (knot, multiplicity) = source.knot()?;
        if !u64::try_from(multiplicity).is_ok_and(|m| m <= max_multiplicity) {
            return Err(CodecError::Malformed(
                "B-spline knot multiplicity limit exceeded".into(),
            ));
        }
        if knots
            .len()
            .checked_add(multiplicity)
            .is_none_or(|length| length > maximum)
        {
            return Err(CodecError::malformed(format_args!(
                "B-spline knot multiplicities exceed {maximum}"
            )));
        }
        knots.extend(std::iter::repeat_with(|| knot).take(multiplicity));
    }
    Ok(knots)
}

fn knot_vector_length(poles: usize, degree: u32) -> Result<usize, CodecError> {
    usize::try_from(degree)
        .ok()
        .and_then(|degree| poles.checked_add(degree)?.checked_add(1))
        .ok_or_else(|| CodecError::Malformed("B-spline knot vector length overflows".into()))
}

fn parameter_curve_knot_bound<S: RecordSource>(
    _: &S,
    poles: usize,
    degree: u32,
) -> Result<usize, CodecError> {
    Ok(knot_vector_length(poles, degree)?.max(KEPT_PCURVE_KNOTS))
}

fn extend_knots(knots: &[FiniteReal], padding: usize) -> Result<Vec<FiniteReal>, CodecError> {
    extend_periodic_knots(knots, padding).ok_or_else(|| {
        CodecError::malformed("periodic B-spline extension has no finite knot vector")
    })
}

pub(super) fn normalize_periodic_knots(
    knots: Vec<FiniteReal>,
    degree: u32,
    periodic: bool,
) -> Result<(Vec<FiniteReal>, usize), CodecError> {
    if !periodic {
        return Ok((knots, 0));
    }
    let padding = periodic_knot_padding(&knots, degree)?;
    let normalized = extend_knots(&knots, padding)?;
    Ok((normalized, padding))
}

pub(super) fn periodic_to_full<T: Clone, W: Clone>(
    knots: Vec<FiniteReal>,
    control_points: &mut Vec<T>,
    weights: Option<&mut Vec<W>>,
    padding: usize,
) -> Result<Vec<FiniteReal>, CodecError> {
    if padding == 0 {
        return Ok(knots);
    }
    let normalized = extend_knots(&knots, padding)?;
    if control_points.len() < padding {
        return Err(CodecError::Malformed(
            "periodic B-spline has insufficient poles".into(),
        ));
    }
    control_points.extend_from_within(..padding);
    if let Some(weights) = weights {
        if weights.len() < padding {
            return Err(CodecError::Malformed(
                "periodic B-spline has insufficient weights".into(),
            ));
        }
        weights.extend_from_within(..padding);
    }
    Ok(normalized)
}

pub(super) fn normalize_periodic_surface(
    degrees: [u32; 2],
    knots: [Vec<FiniteReal>; 2],
    counts: [usize; 2],
    control_points: Vec<FinitePoint3>,
    weights: Option<Vec<FiniteReal>>,
    periodic: [bool; 2],
) -> Result<NurbsSurface, CodecError> {
    let [u_source_knots, v_source_knots] = knots;
    let (u_knots, u_padding) = normalize_periodic_knots(u_source_knots, degrees[0], periodic[0])?;
    let (v_knots, v_padding) = normalize_periodic_knots(v_source_knots, degrees[1], periodic[1])?;
    let [old_u, old_v] = counts;
    let source_count = checked_grid_count(old_u, old_v, "B-spline")?;
    if control_points.len() != source_count
        || weights
            .as_ref()
            .is_some_and(|values| values.len() != source_count)
    {
        return Err(CodecError::Malformed(
            "B-spline pole grid cardinality mismatch".into(),
        ));
    }
    let new_u = old_u
        .checked_add(u_padding)
        .ok_or_else(|| CodecError::Malformed("periodic B-spline u pole limit exceeded".into()))?;
    let new_v = old_v
        .checked_add(v_padding)
        .ok_or_else(|| CodecError::Malformed("periodic B-spline v pole limit exceeded".into()))?;
    let padded = u_padding != 0 || v_padding != 0;
    if padded {
        new_u
            .checked_mul(new_v)
            .filter(|count| *count <= 2_000_000)
            .ok_or_else(|| CodecError::Malformed("periodic B-spline pole limit exceeded".into()))?;
    }
    let (control_points, weights) = if padded {
        let old_points = &control_points;
        let old_weights = weights.as_deref();
        let mut points = Vec::new();
        let mut weights = (old_weights.is_some()).then(Vec::new);
        for u in 0..new_u {
            let u_source = u.checked_rem(old_u).ok_or_else(|| {
                CodecError::Malformed("periodic B-spline u pole grid is empty".into())
            })?;
            let row_offset = u_source.checked_mul(old_v).ok_or_else(|| {
                CodecError::Malformed("periodic B-spline pole limit exceeded".into())
            })?;
            for v in 0..new_v {
                let v_source = v.checked_rem(old_v).ok_or_else(|| {
                    CodecError::Malformed("periodic B-spline v pole grid is empty".into())
                })?;
                let source = row_offset.checked_add(v_source).ok_or_else(|| {
                    CodecError::Malformed("periodic B-spline pole limit exceeded".into())
                })?;
                let point = old_points.get(source).ok_or_else(|| {
                    CodecError::Malformed("B-spline pole grid cardinality mismatch".into())
                })?;
                points.push(*point);
                if let (Some(source_weights), Some(target_weights)) = (old_weights, &mut weights) {
                    let weight = source_weights.get(source).ok_or_else(|| {
                        CodecError::Malformed("B-spline pole grid cardinality mismatch".into())
                    })?;
                    target_weights.push(*weight);
                }
            }
        }
        (points, weights)
    } else {
        (control_points, weights)
    };
    let v_count = u32::try_from(new_v)
        .map_err(|_| CodecError::Malformed("periodic B-spline v pole count exceeds u32".into()))?;
    NurbsSurface::from_finite_lanes(
        NurbsSurfaceAxis::new(degrees[0], u_knots, periodic[0]),
        NurbsSurfaceAxis::new(degrees[1], v_knots, periodic[1]),
        NurbsSurfaceLanes::new(
            grid_rows(
                control_points,
                usize::try_from(v_count).map_err(|_| {
                    CodecError::Malformed(
                        "periodic B-spline v pole count exceeds address space".into(),
                    )
                })?,
            )?,
            weights
                .map(|values| {
                    grid_rows(
                        values,
                        usize::try_from(v_count).map_err(|_| {
                            CodecError::Malformed(
                                "periodic B-spline v pole count exceeds address space".into(),
                            )
                        })?,
                    )
                })
                .transpose()?,
        ),
        false,
    )
    .map_err(|error| CodecError::Malformed(error.to_string()))
}

fn pole_count_of(degree: u32) -> Result<usize, CodecError> {
    usize::try_from(degree)
        .ok()
        .and_then(|degree| degree.checked_add(1))
        .ok_or_else(|| CodecError::malformed("Bezier degree overflows"))
}

fn clamped_bezier_knots(poles: usize) -> Result<Vec<FiniteReal>, CodecError> {
    poles
        .checked_mul(2)
        .ok_or_else(|| CodecError::malformed("Bezier knot count overflows"))?;
    let mut knots = Vec::new();
    knots.extend(std::iter::repeat_with(|| FiniteReal::ZERO).take(poles));
    knots.extend(std::iter::repeat_with(|| FiniteReal::ONE).take(poles));
    Ok(knots)
}

fn grid_rows<T>(values: Vec<T>, width: usize) -> Result<Vec<Vec<T>>, CodecError> {
    if width == 0 || !values.len().is_multiple_of(width) {
        return Err(CodecError::malformed(
            "surface grid dimensions do not match pole count",
        ));
    }
    let mut rows = Vec::new();
    let mut values = values.into_iter();
    while values.len() != 0 {
        let mut row = Vec::new();
        row.extend(values.by_ref().take(width));
        rows.push(row);
    }
    Ok(rows)
}
