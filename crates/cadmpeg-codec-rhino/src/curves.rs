// SPDX-License-Identifier: Apache-2.0
//! Bounded Rhino point and simple-curve payload decoding.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::decoded_curve::keeps_circle;
use crate::decoded_curve::{DecodedCurve, LeafSource};
use crate::geometry_error::error;
use crate::geometry_error::GeometryError;
use crate::loss::Diagnostics;
use crate::nurbs_join::arc_nurbs;
use crate::nurbs_join::arc_over;
use crate::nurbs_join::exact_nurbs;
use crate::nurbs_join::remap_nurbs_domain;
use crate::nurbs_join::Circle;
use std::f64::consts::TAU;
use std::ops::Range;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::{nurbs::NurbsCurve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::OrthonormalFrame3;
use cadmpeg_ir::scalar::{FiniteReal, FiniteVector, PositiveLength, PositiveReal};

use crate::chunks::{ArchiveVersion, BoundedReader, FramingError};
use crate::class_wrapper::next_class_wrapper;
use crate::settings::{bbox, interval, plane, MillimeterScale, Point3 as NativePoint3};
use crate::wire::{vector, Uuid};

pub(crate) mod curve_on_surface;

const EPS_CURVE_POSITION: f64 = 1.0e-8;
const EPS_CURVE_DEGENERATE: f64 = 1.0e-10;

// resource-cap: MAX_CURVE_DEPTH = 2
const MAX_CURVE_DEPTH: usize = 32;
const CIRCLE_TOLERANCE: f64 = EPS_CURVE_DEGENERATE;
pub(crate) const COINCIDENCE_ABSOLUTE_TOLERANCE: f64 = 2.328_306_436_538_696_3e-10;
const COINCIDENCE_RELATIVE_TOLERANCE: f64 = 2.273_736_754_432_320_6e-13;

const POINT: Uuid = Uuid::from_canonical([
    0xc3, 0x10, 0x1a, 0x1d, 0xf1, 0x57, 0x11, 0xd3, 0xbf, 0xe7, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
]);
const POINT_CLOUD: Uuid = Uuid::from_canonical([
    0x24, 0x88, 0xf3, 0x47, 0xf8, 0xfa, 0x11, 0xd3, 0xbf, 0xec, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
]);
const CURVE_PROXY: Uuid = Uuid::from_canonical([
    0x4e, 0xd7, 0xd4, 0xd9, 0xe9, 0x47, 0x11, 0xd3, 0xbf, 0xe5, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
]);
const CURVE_ON_SURFACE: Uuid = Uuid::from_canonical([
    0x4e, 0xd7, 0xd4, 0xd8, 0xe9, 0x47, 0x11, 0xd3, 0xbf, 0xe5, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
]);
const LINE: Uuid = Uuid::from_canonical([
    0x4e, 0xd7, 0xd4, 0xdb, 0xe9, 0x47, 0x11, 0xd3, 0xbf, 0xe5, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
]);
const ARC: Uuid = Uuid::from_canonical([
    0xcf, 0x33, 0xbe, 0x2a, 0x09, 0xb4, 0x11, 0xd4, 0xbf, 0xfb, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
]);
const POLYLINE: Uuid = Uuid::from_canonical([
    0x4e, 0xd7, 0xd4, 0xe6, 0xe9, 0x47, 0x11, 0xd3, 0xbf, 0xe5, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
]);
pub(crate) const POLYCURVE: Uuid = Uuid::from_canonical([
    0x4e, 0xd7, 0xd4, 0xe0, 0xe9, 0x47, 0x11, 0xd3, 0xbf, 0xe5, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
]);
const POLYCURVE_LEGACY: Uuid = Uuid::from_canonical([
    0xef, 0x63, 0x83, 0x17, 0x15, 0x4b, 0x11, 0xd4, 0x80, 0x00, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
]);
const NURBS_CURVE: Uuid = crate::surfaces::NURBS_CURVE;
const NURBS_CURVE_TL: Uuid = Uuid::from_canonical([
    0x5e, 0xaf, 0x11, 0x19, 0x0b, 0x51, 0x11, 0xd4, 0xbf, 0xfe, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
]);
const NURBS_CURVE_LEGACY: Uuid = Uuid::from_canonical([
    0x76, 0xa7, 0x09, 0xd5, 0x15, 0x50, 0x11, 0xd4, 0x80, 0x00, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
]);
const NURBS_SURFACE: Uuid = crate::surfaces::NURBS_SURFACE;
const NURBS_SURFACE_TL: Uuid = crate::surfaces::NURBS_SURFACE_TL;
const NURBS_SURFACE_LEGACY: Uuid = crate::surfaces::NURBS_SURFACE_LEGACY;
const PLANE_SURFACE: Uuid = crate::surfaces::PLANE_SURFACE;
const CLIPPING_PLANE_SURFACE: Uuid = crate::surfaces::CLIPPING_PLANE_SURFACE;
const REV_SURFACE: Uuid = crate::surfaces::REV_SURFACE;
const REV_SURFACE_LEGACY: Uuid = crate::surfaces::REV_SURFACE_LEGACY;
const SUM_SURFACE: Uuid = crate::surfaces::SUM_SURFACE;
const SUM_SURFACE_LEGACY: Uuid = crate::surfaces::SUM_SURFACE_LEGACY;

#[derive(Debug, Clone)]
pub(crate) enum DecodedGeometry {
    Point {
        position: FinitePoint3,
    },
    PointCloud(PointCloud),
    Curve {
        curve: DecodedCurve,
    },
    Surface {
        surface: crate::surfaces::DecodedSurface,
        warnings: Diagnostics,
    },
}

#[derive(Debug, Clone)]
pub(crate) struct PointCloud {
    pub(crate) points: Vec<FinitePoint3>,
    pub(crate) has_channels: bool,
    pub(crate) warnings: Diagnostics,
}

pub(crate) fn supported_class(uuid: Uuid) -> bool {
    matches!(
        uuid,
        POINT
            | POINT_CLOUD
            | CURVE_ON_SURFACE
            | LINE
            | ARC
            | POLYLINE
            | POLYCURVE
            | POLYCURVE_LEGACY
            | NURBS_CURVE
            | NURBS_CURVE_TL
            | NURBS_CURVE_LEGACY
            | NURBS_SURFACE
            | NURBS_SURFACE_TL
            | NURBS_SURFACE_LEGACY
            | PLANE_SURFACE
            | CLIPPING_PLANE_SURFACE
            | REV_SURFACE
            | REV_SURFACE_LEGACY
            | SUM_SURFACE
            | SUM_SURFACE_LEGACY
    )
}

pub(crate) fn curve_class(uuid: Uuid) -> bool {
    matches!(
        uuid,
        CURVE_PROXY
            | CURVE_ON_SURFACE
            | LINE
            | ARC
            | POLYLINE
            | POLYCURVE
            | POLYCURVE_LEGACY
            | NURBS_CURVE
            | NURBS_CURVE_TL
            | NURBS_CURVE_LEGACY
    )
}

pub(crate) fn surface_class(uuid: Uuid) -> bool {
    matches!(
        uuid,
        NURBS_SURFACE
            | NURBS_SURFACE_TL
            | NURBS_SURFACE_LEGACY
            | PLANE_SURFACE
            | CLIPPING_PLANE_SURFACE
            | REV_SURFACE
            | REV_SURFACE_LEGACY
            | SUM_SURFACE
            | SUM_SURFACE_LEGACY
    )
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum CurveSpace {
    Model(MillimeterScale),
    Parameter2d,
}

impl CurveSpace {
    fn scale(self) -> MillimeterScale {
        match self {
            Self::Model(scale) => scale,
            Self::Parameter2d => MillimeterScale::IDENTITY,
        }
    }
}

pub(crate) fn decode(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    class_uuid: Uuid,
    range: Range<usize>,
    space: CurveSpace,
    archive: ArchiveVersion,
) -> Result<DecodedGeometry, GeometryError> {
    decode_inner(ctx, data, class_uuid, range, space, archive, 0)
}

pub(crate) fn decode_inner(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    class_uuid: Uuid,
    range: Range<usize>,
    space: CurveSpace,
    archive: ArchiveVersion,
    depth: usize,
) -> Result<DecodedGeometry, GeometryError> {
    let scale = space.scale();
    let is_2d = matches!(space, CurveSpace::Parameter2d);
    let _depth_guard = ctx.enter_nested(if is_2d {
        "Rhino C2 curve tree"
    } else {
        "Rhino curve tree"
    })?;
    if depth > MAX_CURVE_DEPTH {
        return Err(GeometryError::undecoded(
            range.start,
            if is_2d {
                "C2 curve recursion limit exceeded"
            } else {
                "curve recursion limit exceeded"
            },
        ));
    }
    if !is_2d && class_uuid == CURVE_ON_SURFACE {
        let next_depth = depth
            .checked_add(1)
            .ok_or_else(|| error(range.start, "curve recursion depth overflow"))?;
        let construction =
            crate::curves::curve_on_surface::decode(ctx, data, range, scale, archive, next_depth)?;
        let Some(mut curve) = construction.model_curve else {
            return Err(GeometryError::unsupported(
                construction.source_range.start,
                "curve-on-surface has no stored model-space carrier",
            ));
        };
        curve.warnings_mut().prepend(construction.warnings);
        return Ok(DecodedGeometry::Curve { curve });
    }
    if !is_2d
        && matches!(
            class_uuid,
            NURBS_SURFACE
                | NURBS_SURFACE_TL
                | NURBS_SURFACE_LEGACY
                | PLANE_SURFACE
                | CLIPPING_PLANE_SURFACE
                | REV_SURFACE
                | REV_SURFACE_LEGACY
                | SUM_SURFACE
                | SUM_SURFACE_LEGACY
        )
    {
        let (surface, warnings) = crate::surfaces::decode(
            data,
            class_uuid,
            range,
            scale,
            archive,
            depth,
            &|reader, depth| decode_embedded_curve(ctx, data, reader, space, archive, depth),
        )?;
        return Ok(DecodedGeometry::Surface { surface, warnings });
    }
    let expected_dim = is_2d.then_some(2);
    let mut reader = BoundedReader::new(data, range.start, range.end)?;
    let result = match class_uuid {
        POINT if !is_2d => {
            let position = read_point(&mut reader, scale)?;
            DecodedGeometry::Point { position }
        }
        POINT_CLOUD if !is_2d => DecodedGeometry::PointCloud(read_cloud(&mut reader, scale)?),
        LINE => DecodedGeometry::Curve {
            curve: DecodedCurve::leaf(
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(read_line(
                    &mut reader,
                    scale,
                    expected_dim,
                )?)),
                Diagnostics::new(),
            ),
        },
        ARC => {
            let curve = read_arc(&mut reader, scale, expected_dim, is_2d)?;
            DecodedGeometry::Curve { curve }
        }
        POLYLINE => DecodedGeometry::Curve {
            curve: DecodedCurve::leaf(
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(read_polyline(
                    &mut reader,
                    scale,
                    expected_dim,
                )?)),
                Diagnostics::new(),
            ),
        },
        POLYCURVE | POLYCURVE_LEGACY => {
            let curve = read_polycurve(ctx, data, &mut reader, space, archive, depth)?;
            DecodedGeometry::Curve { curve }
        }
        NURBS_CURVE | NURBS_CURVE_TL | NURBS_CURVE_LEGACY => DecodedGeometry::Curve {
            curve: DecodedCurve::leaf(
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(if is_2d {
                    crate::surfaces::read_nurbs_curve_2d(&mut reader)?
                } else {
                    crate::surfaces::read_nurbs_curve(&mut reader, scale)?
                })),
                Diagnostics::new(),
            ),
        },
        _ => {
            return Err(GeometryError::unsupported(
                range.start,
                if is_2d {
                    "unsupported Rhino C2 curve class"
                } else {
                    "unsupported Rhino geometry class"
                },
            ));
        }
    };
    reader.skip_remaining()?;
    Ok(result)
}

pub(crate) fn decode_embedded_curve(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    reader: &mut BoundedReader<'_>,
    space: CurveSpace,
    archive: ArchiveVersion,
    depth: usize,
) -> Result<DecodedCurve, GeometryError> {
    let is_2d = matches!(space, CurveSpace::Parameter2d);
    if depth > MAX_CURVE_DEPTH {
        return Err(GeometryError::undecoded(
            reader.position(),
            if is_2d {
                "plane-space curve recursion limit exceeded"
            } else {
                "curve recursion limit exceeded"
            },
        ));
    }
    let label = if is_2d {
        "embedded plane-space object"
    } else {
        "embedded surface child"
    };
    read_child_curve(
        data,
        reader,
        archive,
        label,
        |class| curve_class(class) && !matches!(class, CURVE_PROXY | CURVE_ON_SURFACE),
        |class, range| decode_inner(ctx, data, class, range, space, archive, depth),
    )
    .map(|(_, curve)| curve)
}

fn read_child_curve(
    data: &[u8],
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    label: &str,
    supported: impl FnOnce(Uuid) -> bool,
    decode_child: impl FnOnce(Uuid, Range<usize>) -> Result<DecodedGeometry, GeometryError>,
) -> Result<(usize, DecodedCurve), GeometryError> {
    let start = reader.position();
    let mut wrapper_warnings = Diagnostics::new();
    let class = next_class_wrapper(data, reader, archive, &mut wrapper_warnings)?;
    if !supported(class.class_uuid) {
        return Err(GeometryError::malformed(
            start,
            format!("{label} is not a supported curve"),
        ));
    }
    let decoded = decode_child(class.class_uuid, class.class_data_range)?;
    let DecodedGeometry::Curve { mut curve } = decoded else {
        return Err(GeometryError::malformed(
            start,
            format!("{label} is not a curve"),
        ));
    };
    curve.warnings_mut().prepend(wrapper_warnings);
    Ok((start, curve))
}

pub(crate) fn scale_decoded_curve(
    ctx: &DecodeContext<'_>,
    curve: &mut DecodedCurve,
    scale: MillimeterScale,
    offset: usize,
) -> Result<(), GeometryError> {
    match curve {
        DecodedCurve::Compound { children, .. } => {
            let _depth = ctx.enter_nested("Rhino plane-space curve scaling nesting")?;
            for (_, child) in children {
                scale_decoded_curve(ctx, child, scale, offset)?;
            }
            Ok(())
        }
        DecodedCurve::Leaf { geometry, .. } => match geometry {
            CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. }) => Err(
                GeometryError::malformed(offset, "plane-space curve has unknown geometry"),
            ),
            CurveGeometry::Solved(solved) => {
                *solved = solved.scaled(ctx, scale.positive())?.map_err(|_| {
                    GeometryError::malformed(offset, "scaled plane-space curve is invalid")
                })?;
                Ok(())
            }
            CurveGeometry::Procedural { .. } => Err(GeometryError::undecoded(
                offset,
                "unsupported plane-space analytic curve",
            )),
        },
    }
}

/// Moves each piece onto its interval of the polycurve, and states which pieces
/// moved.
pub(crate) fn fit_polycurve_pieces(
    children: &mut [(FiniteReal, DecodedCurve)],
    end: FiniteReal,
    offset: usize,
) -> Result<Vec<bool>, GeometryError> {
    let starts = children.iter().map(|(start, _)| *start).collect::<Vec<_>>();
    let mut moved = Vec::new();
    for (index, (_, child)) in children.iter_mut().enumerate() {
        let next_start = index
            .checked_add(1)
            .and_then(|next| starts.get(next))
            .copied()
            .unwrap_or(end);
        let target = crate::wire::increasing_interval(
            FiniteVector::from([starts[index], next_start]),
            offset,
            "polycurve segment domain is invalid",
        )?
        .finite_components();
        moved.push(fit_polycurve_piece(child, target, offset)?);
    }
    Ok(moved)
}

pub(crate) fn points_coincident(first: Point3, second: Point3) -> bool {
    [
        (first.x, second.x),
        (first.y, second.y),
        (first.z, second.z),
    ]
    .into_iter()
    .all(|(a, b)| {
        let difference = (a - b).abs();
        difference <= COINCIDENCE_ABSOLUTE_TOLERANCE
            || difference <= (a.abs() + b.abs()) * COINCIDENCE_RELATIVE_TOLERANCE
    })
}

pub(crate) fn polycurve_transitions(
    ctx: &DecodeContext<'_>,
    children: &[(FiniteReal, DecodedCurve)],
    scale: MillimeterScale,
) -> Result<Vec<cadmpeg_ir::geometry::CompositeCurveTransition>, GeometryError> {
    use cadmpeg_ir::geometry::CompositeCurveTransition;

    let file_units = |point: Point3| {
        Point3::new(
            point.x / scale.value(),
            point.y / scale.value(),
            point.z / scale.value(),
        )
    };
    let ends = children
        .iter()
        .map(|(_, child)| Ok(piece_ends(ctx, child)?.map(|ends| ends.map(file_units))))
        .collect::<Result<Vec<_>, GeometryError>>()?;
    Ok(ends
        .iter()
        .enumerate()
        .map(|(index, current)| {
            let next = index
                .checked_add(1)
                .and_then(|next| ends.get(next))
                .or_else(|| ends.first())
                .copied()
                .flatten();
            if matches!((current, next), (Some([_, end]), Some([start, _])) if points_coincident(*end, start)) {
                CompositeCurveTransition::Continuous
            } else {
                CompositeCurveTransition::Discontinuous
            }
        })
        .collect())
}

pub(crate) fn piece_ends(
    ctx: &DecodeContext<'_>,
    piece: &DecodedCurve,
) -> Result<Option<[Point3; 2]>, GeometryError> {
    let _nested = ctx.enter_nested("Rhino polycurve piece ends")?;
    let geometry = match piece {
        DecodedCurve::Compound { children, .. } => {
            let (Some((_, first)), Some((_, last))) = (children.first(), children.last()) else {
                return Ok(None);
            };
            return Ok(piece_ends(ctx, first)?
                .zip(piece_ends(ctx, last)?)
                .map(|([start, _], [_, end])| [start, end]));
        }
        DecodedCurve::Leaf { geometry, .. } => geometry,
    };
    let domain = match geometry {
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) => {
            match cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain(nurbs) {
                Some(domain) => domain.endpoints(),
                None => return Ok(None),
            }
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(_)) => [0.0, TAU],
        _ => return Ok(None),
    };
    let point = |parameter| -> Result<Option<Point3>, CodecError> {
        match cadmpeg_ir::eval::decode::curve_point(ctx, geometry, parameter) {
            Ok(point) => Ok(Some(point.get())),
            Err(cadmpeg_ir::eval::EvaluationFailure::ResourceLimit(limit)) => Err(limit.into()),
            Err(_) => Ok(None),
        }
    };
    Ok(point(domain[0])?.zip(point(domain[1])?).map(Into::into))
}

fn fit_polycurve_piece(
    piece: &mut DecodedCurve,
    target: [FiniteReal; 2],
    offset: usize,
) -> Result<bool, GeometryError> {
    let replacement = match piece {
        DecodedCurve::Compound {
            children,
            end_parameter,
            ..
        } => {
            let Some(first) = children.first().map(|(start, _)| start.get()) else {
                return Ok(false);
            };
            let last = end_parameter.get();
            if [first, last] == target.map(FiniteReal::get) {
                return Ok(false);
            }
            let map = |parameter: f64| {
                if parameter == first {
                    Some(target[0])
                } else if parameter == last {
                    Some(target[1])
                } else {
                    cadmpeg_ir::scalar::parameter_fraction(parameter, first, last).and_then(
                        |fraction| {
                            cadmpeg_ir::scalar::interpolate(
                                target[0].get(),
                                target[1].get(),
                                fraction.get(),
                            )
                        },
                    )
                }
            };
            for (start, _) in children.iter_mut() {
                *start = map(start.get())
                    .ok_or_else(|| error(offset, "polycurve parameter remap overflowed"))?;
            }
            *end_parameter = target[1];
            return Ok(true);
        }
        DecodedCurve::Leaf {
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)),
            ..
        } => {
            let degree = usize::try_from(nurbs.degree())
                .map_err(|_| error(offset, "curve degree is too large"))?;
            let domain = [
                nurbs.knots().get(degree).copied(),
                nurbs.knots().get(nurbs.pole_count()).copied(),
            ];
            if domain == target.map(|value| Some(value.get())) {
                return Ok(false);
            }
            remap_nurbs_domain(nurbs.clone(), target, offset)?
        }
        DecodedCurve::Leaf { geometry, .. }
            if keeps_circle(geometry, target.map(FiniteReal::get)) =>
        {
            return Ok(false);
        }
        DecodedCurve::Leaf { .. } => {
            match crate::loss::admit_non_resource(exact_nurbs(piece, offset))? {
                Ok(exact) => remap_nurbs_domain(exact.curve, target, offset)?,
                Err(_) => return Ok(false),
            }
        }
    };
    if let DecodedCurve::Leaf {
        geometry, source, ..
    } = piece
    {
        *geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(replacement));
        if let LeafSource::Arc(arc) = source {
            *source = arc
                .over(target.map(FiniteReal::get))
                .map_or(LeafSource::Joined, LeafSource::Arc);
        }
    }
    Ok(true)
}

fn read_polycurve_segments(
    data: &[u8],
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    label: &str,
    mut decode_child: impl FnMut(usize, Uuid, Range<usize>) -> Result<DecodedGeometry, GeometryError>,
) -> Result<(Vec<(FiniteReal, DecodedCurve)>, FiniteReal), GeometryError> {
    let version_offset = reader.position();
    let version = reader.u8()?;
    if version >> 4 != 1 {
        return Err(GeometryError::unsupported(
            version_offset,
            format!("unsupported {label} payload version"),
        ));
    }
    let segment_count = crate::wire::element_count(reader, 1)?;
    if segment_count == 0 {
        return Err(GeometryError::malformed(
            reader.position(),
            format!("{label} has no segments"),
        ));
    }
    reader.i32()?;
    reader.i32()?;
    reader.skip(48)?;
    let (parameters, end_parameter) = read_polycurve_parameters(reader, segment_count, label)?;
    let mut children = Vec::new();
    for parameter in parameters {
        let start = reader.position();
        let mut wrapper_warnings = Diagnostics::new();
        let class = next_class_wrapper(data, reader, archive, &mut wrapper_warnings)?;
        let child = decode_child(start, class.class_uuid, class.class_data_range)?;
        let DecodedGeometry::Curve { mut curve } = child else {
            return Err(GeometryError::malformed(
                start,
                format!("{label} child is not a curve"),
            ));
        };
        curve.warnings_mut().prepend(wrapper_warnings);
        children.push((parameter, curve));
    }
    Ok((children, end_parameter))
}

fn read_point(
    reader: &mut BoundedReader<'_>,
    scale: MillimeterScale,
) -> Result<FinitePoint3, GeometryError> {
    let version_offset = reader.position();
    let version = reader.u8()?;
    require_major(version, version_offset)?;
    let point_offset = reader.position();
    let point = native_point(reader)?;
    crate::settings::scaled_point(point.0.get(), scale).map_err(|unscaled| {
        unscaled.charge(error(point_offset, "scaled point coordinate is invalid"))
    })
}

fn read_cloud(
    reader: &mut BoundedReader<'_>,
    scale: MillimeterScale,
) -> Result<PointCloud, GeometryError> {
    let version_offset = reader.position();
    let version = reader.u8()?;
    require_major(version, version_offset)?;
    let minor = version & 0x0f;
    let point_count = crate::wire::element_count(reader, 24)?;
    let mut points = Vec::new();
    for _ in 0..point_count {
        let point_offset = reader.position();
        let point = native_point(reader)?;
        points.push(
            crate::settings::scaled_point(point.0.get(), scale).map_err(|unscaled| {
                unscaled.charge(error(point_offset, "scaled point coordinate is invalid"))
            })?,
        );
    }
    plane(reader)?;
    bbox(reader)?;
    reader.i32()?;
    let mut warnings = Diagnostics::new();
    let mut has_channels = false;
    if minor >= 1 {
        let normal_count = crate::wire::element_count(reader, 24)?;
        if normal_count != 0 && normal_count != point_count {
            warnings.push_coded(
                crate::loss::RhinoLossCode::RedundantFieldRepaired,
                format_args!("redundant point-cloud normal count mismatch; channel dropped"),
            );
        }
        for _ in 0..normal_count {
            crate::settings::vector(reader)?;
        }
        let color_count = crate::wire::element_count(reader, 4)?;
        has_channels = normal_count != 0 || color_count != 0;
        for _ in 0..color_count {
            reader.take(4)?;
        }
        if color_count != 0 && color_count != point_count {
            warnings.push_coded(
                crate::loss::RhinoLossCode::RedundantFieldRepaired,
                format_args!("redundant point-cloud color count mismatch; channel dropped"),
            );
        }
    }
    if minor >= 2 {
        let value_count = crate::wire::element_count(reader, 8)?;
        has_channels |= value_count != 0;
        for _ in 0..value_count {
            crate::wire::read_finite(reader, "point-cloud value")?;
        }
        if value_count != 0 && value_count != point_count {
            warnings.push_coded(
                crate::loss::RhinoLossCode::RedundantFieldRepaired,
                format_args!("redundant point-cloud scalar count mismatch; channel dropped"),
            );
        }
    }
    if point_count == 0 {
        return Err(error(
            reader.position(),
            "point-cloud point count is invalid",
        ));
    }
    reader.skip_remaining()?;
    Ok(PointCloud {
        points,
        has_channels,
        warnings,
    })
}

fn read_line(
    reader: &mut BoundedReader<'_>,
    scale: MillimeterScale,
    expected_dimension: Option<i32>,
) -> Result<NurbsCurve, GeometryError> {
    let version_offset = reader.position();
    let version = reader.u8()?;
    require_major(version, version_offset)?;
    let from_offset = reader.position();
    let from = crate::settings::scaled_point(native_point(reader)?.0.get(), scale)
        .map_err(|unscaled| {
            unscaled.charge(error(from_offset, "scaled line coordinate is invalid"))
        })?
        .get();
    let to_offset = reader.position();
    let to = crate::settings::scaled_point(native_point(reader)?.0.get(), scale)
        .map_err(|unscaled| unscaled.charge(error(to_offset, "scaled line coordinate is invalid")))?
        .get();
    let domain_offset = reader.position();
    let domain = interval(reader)?.0;
    let dimension = reader.i32()?;
    if expected_dimension.is_some_and(|expected| dimension != expected)
        || !(dimension == 2 || dimension == 3)
        || from == to
    {
        return Err(error(reader.position(), "invalid bounded line"));
    }
    let domain =
        crate::wire::increasing_interval(domain, domain_offset, "invalid bounded line")?.get();
    cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
        1,
        vec![domain[0], domain[0], domain[1], domain[1]],
        vec![from, to],
        None,
        false,
    )
    .map_err(|error| GeometryError::malformed(reader.position(), error.to_string()))
}

fn read_polyline(
    reader: &mut BoundedReader<'_>,
    scale: MillimeterScale,
    expected_dimension: Option<i32>,
) -> Result<NurbsCurve, GeometryError> {
    let version_offset = reader.position();
    let version = reader.u8()?;
    require_major(version, version_offset)?;
    let point_count = crate::wire::element_count(reader, 24)?;
    if point_count < 2 {
        return Err(error(
            reader.position(),
            "polyline needs at least two points",
        ));
    }
    let mut points = Vec::new();
    for _ in 0..point_count {
        let point_offset = reader.position();
        let point = native_point(reader)?;
        points.push(
            crate::settings::scaled_point(point.0.get(), scale).map_err(|unscaled| {
                unscaled.charge(error(point_offset, "scaled polyline coordinate is invalid"))
            })?,
        );
    }
    let parameter_count = crate::wire::element_count(reader, 8)?;
    if parameter_count != point_count {
        return Err(error(
            reader.position(),
            "polyline parameter count mismatch",
        ));
    }
    let mut parameters = Vec::new();
    for _ in 0..parameter_count {
        let value_offset = reader.position();
        let value = crate::wire::read_finite(reader, "polyline parameter")?;
        if parameters
            .last()
            .is_some_and(|previous: &FiniteReal| value.get() <= previous.get())
        {
            return Err(error(
                value_offset,
                "polyline parameters are not increasing",
            ));
        }
        parameters.push(value);
    }
    let dimension = reader.i32()?;
    if expected_dimension.is_some_and(|expected| dimension != expected)
        || dimension != 2 && dimension != 3
    {
        return Err(error(reader.position(), "polyline dimension is invalid"));
    }
    let last_index = point_count
        .checked_sub(1)
        .ok_or_else(|| error(reader.position(), "polyline needs at least two points"))?;
    let mut knots = Vec::new();
    knots.push(parameters[0]);
    knots.push(parameters[0]);
    knots.extend_from_slice(&parameters[1..last_index]);
    knots.push(parameters[last_index]);
    knots.push(parameters[last_index]);
    let knots = cadmpeg_ir::geometry::nurbs::KnotVector::from_finite_lanes(knots)
        .map_err(|error| GeometryError::malformed(reader.position(), error.to_string()))?;
    NurbsCurve::from_checked_lanes(1, knots, points, None, false)
        .map_err(|error| GeometryError::malformed(reader.position(), error.to_string()))
}

fn read_arc(
    reader: &mut BoundedReader<'_>,
    scale: MillimeterScale,
    expected_dimension: Option<i32>,
    force_nurbs: bool,
) -> Result<DecodedCurve, GeometryError> {
    let version_offset = reader.position();
    let version = reader.u8()?;
    require_major(version, version_offset)?;
    let mut warnings = Diagnostics::new();
    let circle = read_circle(reader, scale, &mut warnings)?;
    let angle = interval(reader)?.0;
    let domain = interval(reader)?.0;
    let dimension = reader.i32()?;
    if expected_dimension.is_some_and(|expected| dimension != expected) {
        return Err(error(reader.position(), "arc dimension is invalid"));
    }
    if dimension != 2 && dimension != 3 {
        warnings.push(format_args!(
            "arc dimension {dimension} normalized to native 3D"
        ));
    }
    let domain = crate::wire::increasing_interval(
        domain,
        reader.position(),
        "arc interval is not increasing",
    )?
    .get();
    let angle = crate::wire::increasing_interval(
        angle,
        reader.position(),
        "arc interval is not increasing",
    )?
    .get();
    let delta = angle[1] - angle[0];
    if delta <= 0.0 || delta > TAU + EPS_CURVE_DEGENERATE {
        return Err(error(reader.position(), "arc angle span is invalid"));
    }
    let arc = arc_over(angle, domain, reader.position())?;
    let geometry = if !force_nurbs && canonical_circle(&circle, angle, domain, delta) {
        SolvedCurveGeometry::Circle(cadmpeg_ir::geometry::analytic::CircleCurve::new(
            circle.center,
            OrthonormalFrame3::new(circle.axis, circle.xaxis).ok_or_else(|| {
                error(
                    reader.position(),
                    "CircleCurve.axis/ref_direction must form an orthonormal frame",
                )
            })?,
            circle.radius,
        ))
    } else {
        SolvedCurveGeometry::Nurbs(arc_nurbs(&circle, arc, reader.position())?)
    };
    Ok(DecodedCurve::Leaf {
        geometry: CurveGeometry::Solved(geometry),
        source: LeafSource::Arc(arc),
        warnings,
    })
}

fn read_circle(
    reader: &mut BoundedReader<'_>,
    scale: MillimeterScale,
    warnings: &mut Diagnostics,
) -> Result<Circle, GeometryError> {
    let plane_offset = reader.position();
    let native = plane(reader)?;
    let radius_offset = reader.position();
    let radius = reader.f64()?;
    let zero = native_point(reader)?;
    let half_pi = native_point(reader)?;
    let at_pi = native_point(reader)?;
    let radius = PositiveReal::new(radius)
        .ok_or_else(|| error(radius_offset, "circle radius is invalid"))?;
    let scaled_radius = PositiveLength::new(radius.get() * scale.value())
        .ok_or_else(|| error(radius_offset, "circle radius is invalid"))?;
    let xaxis = vector(native.xaxis.get());
    let yaxis = vector(native.yaxis.get());
    let axis = vector(native.zaxis.get());
    let center = crate::settings::scaled_point(native.origin.get(), scale).map_err(|unscaled| {
        unscaled.charge(error(plane_offset, "scaled circle center is invalid"))
    })?;
    let norm_x = xaxis.norm();
    let norm_y = yaxis.norm();
    let norm_axis = axis.norm();
    if !(norm_x.is_finite()
        && norm_y.is_finite()
        && norm_axis.is_finite()
        && (norm_x - 1.0).abs() < CIRCLE_TOLERANCE
        && (norm_y - 1.0).abs() < CIRCLE_TOLERANCE
        && (norm_axis - 1.0).abs() < CIRCLE_TOLERANCE
        && xaxis.dot(yaxis).abs() < CIRCLE_TOLERANCE
        && xaxis.dot(axis).abs() < CIRCLE_TOLERANCE
        && yaxis.dot(axis).abs() < CIRCLE_TOLERANCE
        && crate::wire::close_vector(xaxis.cross(yaxis), axis, CIRCLE_TOLERANCE))
    {
        return Err(error(reader.position(), "circle plane axes are invalid"));
    }
    if !(close_native_point(
        zero.0.get(),
        native.origin.get(),
        native.xaxis.get(),
        radius.get(),
    ) && close_native_point(
        half_pi.0.get(),
        native.origin.get(),
        native.yaxis.get(),
        radius.get(),
    ) && close_native_point(
        at_pi.0.get(),
        native.origin.get(),
        negate(native.xaxis.get()),
        radius.get(),
    )) {
        warnings.push_coded(
            crate::loss::RhinoLossCode::RedundantFieldRepaired,
            "circle cached points disagree with plane and radius; kept plane and radius",
        );
    }
    Ok(Circle {
        center,
        axis,
        xaxis,
        yaxis,
        radius: scaled_radius,
    })
}

fn read_polycurve(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    reader: &mut BoundedReader<'_>,
    space: CurveSpace,
    archive: ArchiveVersion,
    depth: usize,
) -> Result<DecodedCurve, GeometryError> {
    let is_2d = matches!(space, CurveSpace::Parameter2d);
    let label = if is_2d { "C2 polycurve" } else { "polycurve" };
    let (children, end_parameter) =
        read_polycurve_segments(data, reader, archive, label, |start, class, range| {
            if !is_2d && (!supported_class(class) || matches!(class, POINT | POINT_CLOUD)) {
                return Err(GeometryError::malformed(
                    start,
                    "polycurve child is not a curve",
                ));
            }
            let next_depth = depth
                .checked_add(1)
                .ok_or_else(|| error(start, "curve recursion depth overflow"))?;
            decode_inner(ctx, data, class, range, space, archive, next_depth)
        })?;
    Ok(DecodedCurve::Compound {
        children,
        end_parameter,
        scale: space.scale(),
        warnings: Diagnostics::new(),
    })
}

pub(crate) fn consume_legacy_polycurve(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    reader: &mut BoundedReader<'_>,
    space: CurveSpace,
    archive: ArchiveVersion,
) -> Result<Range<usize>, GeometryError> {
    let start = reader.position();
    // discarded-value: the payload is consumed for the byte range the caller returns; the decoded curve has no reader
    let _ = read_polycurve(ctx, data, reader, space, archive, 0)?;
    Ok(start..reader.position())
}

fn read_polycurve_parameters(
    reader: &mut BoundedReader<'_>,
    segment_count: usize,
    label: &str,
) -> Result<(Vec<FiniteReal>, FiniteReal), GeometryError> {
    let parameter_count = crate::wire::element_count(reader, 8)?;
    if parameter_count.checked_sub(1) != Some(segment_count) {
        return Err(GeometryError::malformed(
            reader.position(),
            format!("{label} parameter count mismatch"),
        ));
    }
    let mut parameters = Vec::new();
    for _ in 0..segment_count {
        let param_offset = reader.position();
        let value = reader.f64()?;
        parameters.push(checked_polycurve_parameter(
            parameters.last().copied(),
            value,
            param_offset,
            label,
        )?);
    }
    let end_offset = reader.position();
    let value = reader.f64()?;
    let end_parameter =
        checked_polycurve_parameter(parameters.last().copied(), value, end_offset, label)?;
    Ok((parameters, end_parameter))
}

fn checked_polycurve_parameter(
    previous: Option<FiniteReal>,
    value: f64,
    offset: usize,
    label: &str,
) -> Result<FiniteReal, GeometryError> {
    FiniteReal::new(value)
        .filter(|value| previous.is_none_or(|previous| value.get() > previous.get()))
        .ok_or_else(|| GeometryError::malformed(offset, format!("{label} parameters are invalid")))
}

fn canonical_circle(circle: &Circle, angle: [f64; 2], domain: [f64; 2], delta: f64) -> bool {
    (delta - TAU).abs() < CIRCLE_TOLERANCE
        && angle[0].abs() < CIRCLE_TOLERANCE
        && (domain[0]).abs() < CIRCLE_TOLERANCE
        && (domain[1] - TAU).abs() < CIRCLE_TOLERANCE
        && (circle.xaxis.norm() - 1.0).abs() < CIRCLE_TOLERANCE
}

fn native_point(reader: &mut BoundedReader<'_>) -> Result<NativePoint3, FramingError> {
    crate::settings::point(reader)
}

fn require_major(version: u8, offset: usize) -> Result<(), GeometryError> {
    if version >> 4 == 1 {
        Ok(())
    } else {
        Err(GeometryError::unsupported(
            offset,
            "unsupported simple-geometry payload version",
        ))
    }
}

fn negate(value: [f64; 3]) -> [f64; 3] {
    [-value[0], -value[1], -value[2]]
}

fn close_native_point(point: [f64; 3], origin: [f64; 3], direction: [f64; 3], radius: f64) -> bool {
    let expected = [
        origin[0] + direction[0] * radius,
        origin[1] + direction[1] * radius,
        origin[2] + direction[2] * radius,
    ];
    let scale = origin
        .into_iter()
        .map(f64::abs)
        .fold(radius.abs().max(1.0), f64::max);
    let tolerance = EPS_CURVE_POSITION.max(scale * COINCIDENCE_RELATIVE_TOLERANCE);
    point
        .iter()
        .zip(expected)
        .all(|(actual, expected)| (*actual - expected).abs() <= tolerance)
}

#[cfg(test)]
mod tests {
    #[test]
    fn numerical_audit_join_preserves_independently_scaled_rational_segments() {
        use cadmpeg_ir::geometry::SolvedCurveGeometry;
        let first = NurbsCurve::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![
                Point3::new(-2.0, 0.0, 0.0),
                Point3::new(-1.0, 0.0, 0.0),
                Point3::new(0.0, 0.0, 0.0),
            ],
            Some(vec![2.0; 3]),
            false,
        )
        .unwrap();
        let second = NurbsCurve::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(0.0, 1.0, 0.0),
                Point3::new(1.0, 1.0, 0.0),
            ],
            Some(vec![1.0; 3]),
            false,
        )
        .unwrap();
        let joined = crate::nurbs_join::join_nurbs_segments(&[first, second], 0).unwrap();
        let actual = cadmpeg_ir::eval::decode::curve_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &SolvedCurveGeometry::Nurbs(joined.curve),
            1.5,
        )
        .unwrap();
        assert_eq!(actual, Point3::new(0.25, 0.75, 0.0));
    }

    #[test]
    fn numerical_audit_remap_and_join_keep_large_finite_values() {
        let curve = NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0e-200, 1.0e-200],
            vec![Point3::new(f64::MAX, 0.0, 0.0); 2],
            None,
            false,
        )
        .unwrap();
        let remapped = crate::nurbs_join::remap_nurbs_domain(
            curve,
            [FiniteReal::ZERO, FiniteReal::new(1.0e200).unwrap()],
            0,
        )
        .unwrap();
        assert_eq!(remapped.knots().as_slice(), &[0.0, 0.0, 1.0e200, 1.0e200]);
        let joined =
            crate::nurbs_join::join_nurbs_segments(&[remapped.clone(), remapped], 0).unwrap();
        assert!(joined
            .curve
            .control_points()
            .iter()
            .all(|point| point.x == f64::MAX));
    }

    use super::{canonical_circle, scale_decoded_curve, LINE, MAX_CURVE_DEPTH};
    use crate::chunks::{ArchiveVersion, BoundedReader};
    use crate::decoded_curve::DecodedCurve;
    use crate::geometry_error::GeometryError;
    use crate::loss::Diagnostics;
    use crate::nurbs_join::{exact_nurbs, join_nurbs_segments, Circle};
    use crate::settings::MillimeterScale;

    use cadmpeg_ir::geometry::analytic::CircleCurve;
    use cadmpeg_ir::geometry::{nurbs::NurbsCurve, CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::math::portable::Portable;
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::FinitePoint3;
    use cadmpeg_ir::scalar::OrthonormalFrame3;
    use cadmpeg_ir::scalar::{FiniteReal, PositiveLength};

    const EPS_EXACT_ARC: f64 = 1.0e-12;

    fn with_test_context<R>(f: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> R) -> R {
        cadmpeg_core::decode::test_support::with_decode_context(
            &[0],
            &cadmpeg_core::decode::DecodePolicy::service(),
            f,
        )
    }

    #[test]
    fn long_polycurve_segment_decomposes_in_linear_time() {
        let spans = 1_usize << 14;
        let end = f64::from(u32::try_from(spans).expect("small count"));
        let mut knots = vec![0.0; 4];
        knots.extend((1..spans).map(|knot| f64::from(u32::try_from(knot).expect("small"))));
        knots.extend([end; 4]);
        let points = (0..spans + 3)
            .map(|index| {
                let x = f64::from(u32::try_from(index).expect("small"));
                Point3::new(x, (x * 0.5).sin(), 0.0)
            })
            .collect();
        let curve = NurbsCurve::from_lanes(3, knots, points, None, false).expect("cubic segment");
        let joined = join_nurbs_segments(std::slice::from_ref(&curve), 0)
            .expect("join one long segment")
            .curve;
        assert_eq!(joined.control_points().len(), 3 * spans + 1);
        assert_eq!(joined.control_points()[0], curve.control_points()[0]);
        assert_eq!(
            joined.control_points().last(),
            curve.control_points().last()
        );
        assert!(joined.knots()[4..joined.knots().len() - 4]
            .chunks(3)
            .all(|run| run.iter().all(|knot| *knot == run[0])));
    }

    #[test]
    fn polycurve_join_over_the_degree_cap_fails_the_curve() {
        let degree = crate::nurbs_join::MAX_JOIN_DEGREE + 1;
        let mut knots = vec![0.0; degree + 1];
        knots.extend(vec![1.0; degree + 1]);
        let points = (0..=degree)
            .map(|index| Point3::new(f64::from(u32::try_from(index).expect("small")), 0.0, 0.0))
            .collect();
        let curve = NurbsCurve::from_lanes(
            u32::try_from(degree).expect("small degree"),
            knots,
            points,
            None,
            false,
        )
        .expect("high-degree segment");
        let Err(GeometryError::Malformed(error)) = join_nurbs_segments(&[curve], 0) else {
            panic!("a degree above the cap fails the join");
        };
        assert!(error.to_string().contains("MAX_JOIN_DEGREE"), "{error}");
    }

    #[test]
    fn polycurve_join_over_the_elevated_pole_cap_fails_before_elevation() {
        let degree = crate::nurbs_join::MAX_JOIN_DEGREE;
        let mut knots = vec![0.0; degree + 1];
        knots.extend(vec![1.0; degree + 1]);
        let high = NurbsCurve::from_lanes(
            u32::try_from(degree).expect("small degree"),
            knots,
            vec![Point3::new(0.0, 0.0, 0.0); degree + 1],
            None,
            false,
        )
        .expect("high-degree segment");
        let spans = crate::nurbs_join::MAX_JOIN_ELEVATED_POLES / degree;
        let mut knots = vec![1.0];
        knots.extend((0..=spans).map(|knot| 1.0 + f64::from(u32::try_from(knot).expect("small"))));
        knots.push(knots[knots.len() - 1]);
        let polyline = NurbsCurve::from_lanes(
            1,
            knots,
            (0..=spans)
                .map(|index| Point3::new(f64::from(u32::try_from(index).expect("small")), 0.0, 0.0))
                .collect(),
            None,
            false,
        )
        .expect("many-span segment");
        let Err(GeometryError::Malformed(error)) = join_nurbs_segments(&[high, polyline], 0) else {
            panic!("elevated poles above the cap fail the join");
        };
        assert!(
            error.to_string().contains("MAX_JOIN_ELEVATED_POLES"),
            "{error}"
        );
    }

    fn read_cloud(
        reader: &mut BoundedReader<'_>,
        scale: MillimeterScale,
    ) -> Result<super::PointCloud, GeometryError> {
        super::read_cloud(reader, scale)
    }

    fn read_polycurve(
        data: &[u8],
        reader: &mut BoundedReader<'_>,
        scale: MillimeterScale,
        archive: ArchiveVersion,
        depth: usize,
    ) -> Result<DecodedCurve, GeometryError> {
        with_test_context(|ctx| {
            super::read_polycurve(
                ctx,
                data,
                reader,
                super::CurveSpace::Model(scale),
                archive,
                depth,
            )
        })
    }

    fn mismatched_point_cloud_payload() -> Vec<u8> {
        let mut payload = vec![0x12];
        payload.extend(2_i32.to_le_bytes());
        for point in [[0.0_f64, 0.0, 0.0], [1.0, 1.0, 1.0]] {
            payload.extend(point.into_iter().flat_map(f64::to_le_bytes));
        }
        payload.extend(
            [
                0.0_f64, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0,
            ]
            .into_iter()
            .flat_map(f64::to_le_bytes),
        );
        payload.extend([0.0_f64; 6].into_iter().flat_map(f64::to_le_bytes));
        payload.extend(0_i32.to_le_bytes());
        payload.extend(1_i32.to_le_bytes());
        payload.extend([0.0_f64, 0.0, 1.0].into_iter().flat_map(f64::to_le_bytes));
        payload.extend(1_i32.to_le_bytes());
        payload.extend([0_u8; 4]);
        payload.extend(1_i32.to_le_bytes());
        payload.extend(0.5_f64.to_le_bytes());
        payload
    }

    #[test]
    fn point_cloud_channel_repairs_carry_the_redundant_field_code() {
        let payload = mismatched_point_cloud_payload();
        let mut reader = BoundedReader::new(&payload, 0, payload.len()).expect("reader");
        let cloud = read_cloud(&mut reader, MillimeterScale::IDENTITY).expect("point cloud");
        assert_eq!(cloud.warnings.len(), 3);
        for (diagnostic, channel) in cloud.warnings.iter().zip(["normal", "color", "scalar"]) {
            assert_eq!(
                diagnostic.code,
                Some(crate::loss::RhinoLossCode::RedundantFieldRepaired)
            );
            assert!(
                diagnostic.message.contains(channel),
                "{}: {}",
                channel,
                diagnostic.message
            );
        }
    }

    #[test]
    fn stored_count_above_legacy_limit_is_bounded_by_payload() {
        let item_count = 65_537_usize;
        let mut bytes = (i32::try_from(item_count).expect("fixture value fits i32"))
            .to_le_bytes()
            .to_vec();
        bytes.resize(4 + item_count, 0);
        let mut reader = BoundedReader::new(&bytes, 0, bytes.len()).expect("reader");
        assert_eq!(
            crate::wire::element_count(&mut reader, 1).expect("payload-bounded count"),
            item_count
        );
    }

    #[test]
    fn curve_depth_gates_fail_one_curve_without_fusing_the_session() {
        for gate in 0..4 {
            with_test_context(|ctx| {
                let mut reader = BoundedReader::new(&[], 0, 0).expect("empty reader");
                let depth = MAX_CURVE_DEPTH + 1;
                let error = match gate {
                    0 => super::decode_inner(
                        ctx,
                        &[],
                        LINE,
                        0..0,
                        super::CurveSpace::Model(MillimeterScale::IDENTITY),
                        ArchiveVersion::V8,
                        depth,
                    )
                    .expect_err("depth"),
                    1 => super::decode_inner(
                        ctx,
                        &[],
                        LINE,
                        0..0,
                        super::CurveSpace::Parameter2d,
                        ArchiveVersion::V8,
                        depth,
                    )
                    .expect_err("depth"),
                    2 => super::decode_embedded_curve(
                        ctx,
                        &[],
                        &mut reader,
                        super::CurveSpace::Model(MillimeterScale::IDENTITY),
                        ArchiveVersion::V8,
                        depth,
                    )
                    .expect_err("depth"),
                    _ => super::decode_embedded_curve(
                        ctx,
                        &[],
                        &mut reader,
                        super::CurveSpace::Parameter2d,
                        ArchiveVersion::V8,
                        depth,
                    )
                    .expect_err("depth"),
                };
                assert!(
                    matches!(error, GeometryError::Malformed(_)),
                    "depth must fail the one curve: {error}"
                );
                assert!(error.to_string().contains("recursion limit exceeded"));
                assert_eq!(ctx.resource_refusal(), None);
            });
        }
    }
    use std::f64::consts::{PI, TAU};

    fn unit_circle() -> Circle {
        Circle {
            center: FinitePoint3::new(Point3::new(2.0, -1.0, 3.0)).expect("finite center"),
            axis: Vector3::new(0.0, 0.0, 1.0),
            xaxis: Vector3::new(1.0, 0.0, 0.0),
            yaxis: Vector3::new(0.0, 1.0, 0.0),
            radius: PositiveLength::new(4.0).expect("positive radius"),
        }
    }

    #[test]
    fn source_circle_keeps_checked_center_and_radius() {
        let values = [
            1.0_f64, 2.0, 3.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, -3.0,
            2.0, 3.0, 2.0, 3.0, 1.0, 4.0, 3.0, -1.0, 2.0, 3.0,
        ];
        let mut bytes = values
            .into_iter()
            .flat_map(f64::to_le_bytes)
            .collect::<Vec<_>>();
        let mut reader = BoundedReader::new(&bytes, 0, bytes.len()).expect("circle reader");
        let mut warnings = Diagnostics::new();
        let circle = super::read_circle(
            &mut reader,
            crate::test_support::millimeter_scale(2.0),
            &mut warnings,
        )
        .expect("valid circle");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(circle.center.get(), Point3::new(2.0, 4.0, 6.0));
        assert_eq!(circle.radius.get(), 4.0);

        bytes[128..136].copy_from_slice(&0.0_f64.to_le_bytes());
        let mut reader = BoundedReader::new(&bytes, 0, bytes.len()).expect("circle reader");
        let error = super::read_circle(&mut reader, MillimeterScale::IDENTITY, &mut warnings)
            .expect_err("zero circle radius");
        assert!(error.to_string().contains("circle radius is invalid"));
    }

    #[test]
    fn stale_cached_circle_points_do_not_refuse_circle() {
        let mut bytes = crate::test_support::test_dump::circle_payload();
        // Shift cached zero-angle point X from 1.0 to 2.0 (version 1 + plane 128 + radius 8).
        bytes[137..145].copy_from_slice(&2.0_f64.to_le_bytes());
        let mut reader = BoundedReader::new(&bytes, 0, bytes.len()).expect("arc reader");
        let curve = super::read_arc(&mut reader, MillimeterScale::IDENTITY, None, false)
            .expect("stale cached circle point must not refuse the arc");
        assert!(
            curve
                .warnings()
                .iter()
                .any(|w| w.code == Some(crate::loss::RhinoLossCode::RedundantFieldRepaired)),
            "expected RedundantFieldRepaired, got {:?}",
            curve.warnings()
        );
    }

    #[test]
    fn large_origin_circle_with_ulp_rounding_has_no_loss() {
        let mut bytes = crate::test_support::test_dump::circle_payload();
        let origin = 1.0e8_f64;
        // Origin X at 1..9; plane is 128 bytes (1..129), radius at 129..137;
        // cached points start at 137 (zero), 161 (half_pi), 185 (at_pi).
        bytes[1..9].copy_from_slice(&origin.to_le_bytes());
        bytes[137..145].copy_from_slice(&(origin + 1.0 + 2.0e-8).to_le_bytes());
        bytes[161..169].copy_from_slice(&origin.to_le_bytes());
        bytes[185..193].copy_from_slice(&(origin - 1.0).to_le_bytes());
        let mut reader = BoundedReader::new(&bytes, 0, bytes.len()).expect("arc reader");
        let curve = super::read_arc(&mut reader, MillimeterScale::IDENTITY, None, false)
            .expect("large-origin circle with ULP rounding must decode");
        assert!(
            curve.warnings().is_empty(),
            "unexpected warnings: {:?}",
            curve.warnings()
        );
    }

    fn circle_point(circle: &Circle, angle: f64) -> Point3 {
        let radius = circle.radius.get();
        circle.center.get()
            + circle.xaxis.scale(radius * angle.portable_cos())
            + circle.yaxis.scale(radius * angle.portable_sin())
    }

    fn arc_nurbs(
        circle: &Circle,
        angle: [f64; 2],
        domain: [f64; 2],
    ) -> Result<NurbsCurve, GeometryError> {
        crate::nurbs_join::arc_nurbs(circle, crate::nurbs_join::arc_over(angle, domain, 0)?, 0)
    }

    #[test]
    fn arc_nurbs_preserves_endpoints_midpoint_and_weights() {
        let circle = unit_circle();
        let arc = arc_nurbs(&circle, [0.0, PI], [10.0, 20.0]).expect("valid arc");
        assert_eq!(arc.degree(), 2);
        assert_eq!(
            arc.pole_rows().raw_points().first(),
            Some(&circle_point(&circle, 0.0))
        );
        assert_eq!(
            arc.pole_rows().raw_points().last(),
            Some(&circle_point(&circle, PI))
        );
        assert_eq!(
            arc.weights().expect("rational arc")[1].get(),
            2.0_f64.sqrt() / 2.0
        );
        let midpoint = circle_point(&circle, PI / 2.0);
        let pole = arc.control_points()[2];
        let weight = arc.weights().expect("rational arc")[2].get();
        assert!((pole.x * weight - midpoint.x).abs() < EPS_EXACT_ARC);
        assert!((pole.y * weight - midpoint.y).abs() < EPS_EXACT_ARC);
    }

    #[test]
    fn arc_nurbs_maps_a_wide_finite_parameter_domain() {
        let arc = arc_nurbs(&unit_circle(), [0.0, PI], [-f64::MAX, f64::MAX])
            .expect("wide arc domain has finite knots");
        let knots = arc.knots().as_slice();
        assert_eq!(knots.first(), Some(&-f64::MAX));
        assert!(knots.contains(&0.0));
        assert_eq!(knots.last(), Some(&f64::MAX));
    }

    #[test]
    fn full_canonical_circle_is_analytic_but_shifted_circle_is_rational() {
        let circle = unit_circle();
        assert!(canonical_circle(&circle, [0.0, TAU], [0.0, TAU], TAU));
        let rounded = Circle {
            xaxis: Vector3::new(1.0 - f64::EPSILON, 0.0, 0.0),
            ..circle
        };
        assert!(canonical_circle(&rounded, [0.0, TAU], [0.0, TAU], TAU));
        assert!(!canonical_circle(
            &circle,
            [0.25, 0.25 + TAU],
            [0.0, TAU],
            TAU
        ));
        assert!(!canonical_circle(&circle, [0.0, TAU], [2.0, 4.0], TAU));
    }

    #[test]
    fn arc_spans_never_exceed_quarter_turn() {
        let circle = unit_circle();
        let arc = arc_nurbs(&circle, [0.0, 3.0 * PI], [0.0, 3.0]).expect("valid arc");
        assert_eq!(arc.control_points().len(), 2 * 6 + 1);
        assert_eq!(arc.knots().len(), arc.control_points().len() + 3);
    }

    #[test]
    fn plane_space_curve_scaling_preserves_depth_refusals() {
        let original = NurbsCurve::from_lanes(
            1,
            vec![0., 0., 1., 1.],
            vec![Point3::new(1., 2., 3.); 2],
            None,
            false,
        )
        .expect("curve");
        let leaf = || {
            DecodedCurve::leaf(
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(original.clone())),
                Diagnostics::new(),
            )
        };
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let mut policy = cadmpeg_core::decode::DecodePolicy::service();
        policy.limits.max_recursion_depth = 0;
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)
            .expect("root");
        let mut decoded = DecodedCurve::Compound {
            children: vec![(FiniteReal::ZERO, leaf())],
            end_parameter: FiniteReal::ONE,
            scale: MillimeterScale::IDENTITY,
            warnings: Diagnostics::new(),
        };
        let Err(GeometryError::Codec(cadmpeg_core::CodecError::ResourceLimit(limit))) =
            scale_decoded_curve(
                &ctx,
                &mut decoded,
                crate::test_support::millimeter_scale(2.),
                17,
            )
        else {
            panic!("session depth refusal must escape");
        };
        assert_eq!(
            limit.dimension,
            cadmpeg_core::decode::ResourceDimension::RecursionDepth
        );
        let DecodedCurve::Compound { children, .. } = decoded else {
            panic!("compound retained");
        };
        assert_eq!(
            children[0].1.reported_geometry(),
            &CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(original))
        );
        assert!(
            matches!(ctx.finish_session(), Err(cadmpeg_core::CodecError::ResourceLimit(sticky)) if sticky == limit)
        );
    }

    #[test]
    fn plane_space_nurbs_scaling_rejects_coordinate_overflow() {
        let curve = NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point3::new(2.0, 0.0, 0.0), Point3::new(3.0, 0.0, 0.0)],
            None,
            false,
        )
        .expect("valid test curve");
        let mut decoded = DecodedCurve::leaf(
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
            Diagnostics::new(),
        );
        let error = scale_decoded_curve(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &mut decoded,
            crate::test_support::millimeter_scale(f64::MAX),
            17,
        )
        .expect_err("scaling overflow must reject the NURBS curve");
        assert!(error
            .to_string()
            .contains("scaled plane-space curve is invalid"));
        let DecodedCurve::Leaf {
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
            ..
        } = decoded
        else {
            panic!("test retains the NURBS curve carrier");
        };
        assert_eq!(curve.control_points()[0], Point3::new(2.0, 0.0, 0.0));
    }

    #[track_caller]
    fn doubled(geometry: SolvedCurveGeometry, expectation: &str) -> CurveGeometry {
        let mut decoded = DecodedCurve::leaf(CurveGeometry::Solved(geometry), Diagnostics::new());
        scale_decoded_curve(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &mut decoded,
            crate::test_support::millimeter_scale(2.0),
            17,
        )
        .expect(expectation);
        let DecodedCurve::Leaf { geometry, .. } = decoded else {
            panic!("a leaf stays a leaf");
        };
        geometry
    }

    #[test]
    fn plane_space_circle_scaling_keeps_admitted_center_and_frame() {
        let center = FinitePoint3::new(Point3::new(1.0, 2.0, 3.0)).expect("finite center");
        let circle = CircleCurve::new(
            center,
            OrthonormalFrame3::IDENTITY,
            PositiveLength::new(2.0).expect("positive radius"),
        );
        let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) =
            doubled(SolvedCurveGeometry::Circle(circle), "scaled circle")
        else {
            panic!("circle remains solved");
        };
        assert_eq!(circle.center().get(), Point3::new(2.0, 4.0, 6.0));
        assert_eq!(circle.radius().get(), 4.0);
        assert_eq!(*circle.frame(), OrthonormalFrame3::IDENTITY);
    }

    #[test]
    fn cadir_rejects_future_polycurve_major_for_typed_admission() {
        let bytes = [0x20];
        let mut reader = BoundedReader::new(&bytes, 0, bytes.len()).expect("bounded");
        let result = read_polycurve(
            &bytes,
            &mut reader,
            MillimeterScale::IDENTITY,
            ArchiveVersion::V5,
            0,
        );
        assert!(matches!(
            result,
            Err(GeometryError::UnsupportedVersion { .. })
        ));
    }

    #[test]
    fn analytic_full_circle_converts_to_exact_quadratic_nurbs() {
        let circle = unit_circle();
        let decoded = DecodedCurve::leaf(
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                    circle.center.get(),
                    circle.axis,
                    circle.xaxis,
                    circle.radius.get(),
                )
                .unwrap(),
            )),
            Diagnostics::new(),
        );
        let nurbs = exact_nurbs(&decoded, 0).expect("required invariant").curve;
        assert_eq!(nurbs.degree(), 2);
        assert_eq!(nurbs.control_points().len(), 9);
        assert_eq!(nurbs.knots().len(), 12);
        assert_eq!(nurbs.knots()[0], 0.0);
        assert_eq!(*nurbs.knots().last().expect("nonempty knots"), TAU);
        assert_eq!(
            nurbs.weights().expect("rational circle")[1].get(),
            2.0_f64.sqrt() / 2.0
        );
    }

    #[test]
    fn recursive_compound_conversion_preserves_parent_domain_when_exact() {
        let line = |start: f64, end: f64| {
            DecodedCurve::leaf(
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                    NurbsCurve::from_lanes(
                        1,
                        vec![start, start, end, end],
                        vec![Point3::new(start, 0.0, 0.0), Point3::new(end, 0.0, 0.0)],
                        None,
                        false,
                    )
                    .expect("valid test line"),
                )),
                Diagnostics::new(),
            )
        };
        let finite = |value: f64| FiniteReal::new(value).expect("finite parameter");
        let nested = DecodedCurve::Compound {
            children: vec![(finite(2.0), line(0.0, 1.0)), (finite(3.0), line(0.0, 1.0))],
            end_parameter: finite(5.0),
            scale: MillimeterScale::IDENTITY,
            warnings: Diagnostics::new(),
        };
        let converted = exact_nurbs(&nested, 0).expect("required invariant").curve;
        assert_eq!(converted.knots().as_slice(), vec![2.0, 2.0, 3.0, 5.0, 5.0]);
        assert_eq!(converted.control_points().len(), 3);
    }

    #[test]
    fn segments_that_meet_exactly_report_no_join_gap() {
        let line = |from: Point3, to: Point3, weights: Option<Vec<f64>>| {
            NurbsCurve::from_lanes(1, vec![0.0, 0.0, 1.0, 1.0], vec![from, to], weights, false)
                .expect("valid test line")
        };
        for step in 0..100 {
            let x = 0.1 + 0.37 * f64::from(step);
            let first = Point3::new(x, 0.3 * x, 0.0);
            let second = Point3::new(x, 7.1 * x, 0.0);
            let joined = join_nurbs_segments(
                &[
                    line(Point3::new(0.0, 0.0, 0.0), first, Some(vec![1.0, 0.7])),
                    line(first, second, None),
                    line(second, Point3::new(1.0, 2.0, 3.0), None),
                ],
                0,
            )
            .expect("join");
            assert_eq!(joined.warnings.len(), 0, "{x}");
        }
    }

    #[test]
    fn join_elevates_degree_and_midpoints_a_gap() {
        let line = NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
            None,
            false,
        )
        .expect("valid test line");
        let quadratic = NurbsCurve::from_lanes(
            2,
            vec![5.0, 5.0, 5.0, 7.0, 7.0, 7.0],
            vec![
                Point3::new(3.0, 0.0, 0.0),
                Point3::new(4.0, 1.0, 0.0),
                Point3::new(5.0, 0.0, 0.0),
            ],
            None,
            false,
        )
        .expect("valid test quadratic");
        let joined = join_nurbs_segments(&[line, quadratic], 0).expect("join");
        assert_eq!(joined.curve.degree(), 2);
        assert_eq!(
            joined.curve.knots().as_slice(),
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 3.0, 3.0, 3.0]
        );
        assert_eq!(joined.curve.control_points().len(), 5);
        assert_eq!(joined.curve.control_points()[2], Point3::new(2.0, 0.0, 0.0));
        assert_eq!(joined.warnings.len(), 1);
        assert!(joined.warnings[0].contains("gap 2"));
    }

    #[test]
    fn polyline_nonfinite_parameter_reports_error_at_first_byte() {
        let mut bytes = crate::test_support::test_archive::polyline_payload(
            &[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]],
            &[0.0, f64::NAN],
        );
        let expected_offset = 1 + 4 + 2 * 24 + 4 + 8;
        assert_eq!(
            bytes[expected_offset..expected_offset + 8],
            f64::NAN.to_le_bytes()
        );
        let error = super::decode(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &bytes,
            super::POLYLINE,
            0..bytes.len(),
            super::CurveSpace::Model(MillimeterScale::IDENTITY),
            ArchiveVersion::V8,
        )
        .expect_err("non-finite polyline parameter must fail");
        assert!(
            matches!(
                error,
                GeometryError::Malformed(crate::chunks::FramingError::Structural { offset, .. })
                    if offset == expected_offset
            ),
            "expected Structural error at offset {expected_offset}, got {error:?}"
        );
        bytes.clear();
    }
}
