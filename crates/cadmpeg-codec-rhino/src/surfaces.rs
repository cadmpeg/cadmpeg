// SPDX-License-Identifier: Apache-2.0
//! Bounded Rhino NURBS and plane-surface payload decoding.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::TAU;
use std::ops::Range;

use cadmpeg_ir::eval::arc_chart::{ArcChart, CoordinateArcs};
use cadmpeg_ir::geometry::{
    nurbs::{
        arc::RationalArc, KnotVector, NurbsCurve, NurbsPoleGrid, NurbsPoles3, NurbsSurface,
        NurbsSurfaceAxis,
    },
    SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::{FiniteReal, NonZeroReal};
use cadmpeg_ir::scalar::{OrthonormalFrame3, UnitVector3};

use crate::chunks::{open_long_chunk, warn_checksum, ArchiveVersion, BoundedReader};
use crate::decoded_curve::DecodedCurve;
use crate::geometry_error::error;
use crate::geometry_error::GeometryError;
use crate::loss::Diagnostics;
use crate::nurbs_join::exact_nurbs;
use crate::settings::{
    bbox, interval, plane, point, vector as native_vector, MillimeterScale, Plane,
};
use crate::wire::{increasing_interval, open_uuid_list, vector, Uuid};

const EPS_SURFACE_DEGENERATE: f64 = 1.0e-10;

pub(crate) const NURBS_CURVE: Uuid = Uuid::from_canonical([
    0x4e, 0xd7, 0xd4, 0xdd, 0xe9, 0x47, 0x11, 0xd3, 0xbf, 0xe5, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
]);
pub(crate) const NURBS_SURFACE: Uuid = Uuid::from_canonical([
    0x4e, 0xd7, 0xd4, 0xde, 0xe9, 0x47, 0x11, 0xd3, 0xbf, 0xe5, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
]);
pub(crate) const NURBS_SURFACE_TL: Uuid = Uuid::from_canonical([
    0x47, 0x60, 0xc8, 0x17, 0x0b, 0xe3, 0x11, 0xd4, 0xbf, 0xfe, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
]);
pub(crate) const NURBS_SURFACE_LEGACY: Uuid = Uuid::from_canonical([
    0xfa, 0x4f, 0xd4, 0xb5, 0x16, 0x13, 0x11, 0xd4, 0x80, 0x00, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
]);
pub(crate) const PLANE_SURFACE: Uuid = Uuid::from_canonical([
    0x4e, 0xd7, 0xd4, 0xdf, 0xe9, 0x47, 0x11, 0xd3, 0xbf, 0xe5, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
]);
pub(crate) const CLIPPING_PLANE_SURFACE: Uuid = Uuid::from_canonical([
    0xdb, 0xc5, 0xa5, 0x84, 0xce, 0x3f, 0x41, 0x70, 0x98, 0xa8, 0x49, 0x70, 0x69, 0xca, 0x5c, 0x36,
]);
pub(crate) const REV_SURFACE: Uuid = Uuid::from_canonical([
    0xa1, 0x62, 0x20, 0xd3, 0x16, 0x3b, 0x11, 0xd4, 0x80, 0x00, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
]);
pub(crate) const REV_SURFACE_LEGACY: Uuid = Uuid::from_canonical([
    0x0a, 0x84, 0x01, 0xb6, 0x4d, 0x34, 0x4b, 0x99, 0x86, 0x15, 0x1b, 0x4e, 0x72, 0x3d, 0xc4, 0xe5,
]);
pub(crate) const SUM_SURFACE: Uuid = Uuid::from_canonical([
    0xc4, 0xcd, 0x53, 0x59, 0x44, 0x6d, 0x46, 0x90, 0x9f, 0xf5, 0x29, 0x05, 0x97, 0x32, 0x47, 0x2b,
]);

pub(crate) const SUM_SURFACE_LEGACY: Uuid = Uuid::from_canonical([
    0x66, 0x5f, 0x63, 0x31, 0x2a, 0x66, 0x4c, 0xce, 0x81, 0xd0, 0xb5, 0xee, 0xbd, 0x9b, 0x54, 0x17,
]);

#[derive(Debug, Clone)]
pub(crate) enum TypedSurface {
    Plane {
        plane: cadmpeg_ir::geometry::analytic::PlaneSurface,
        parameterization: PlaneParameterization,
    },
    Nurbs(NurbsSurface),
}

impl TypedSurface {
    pub(crate) fn plane_parameterization(&self) -> Option<PlaneParameterization> {
        match self {
            Self::Plane {
                parameterization, ..
            } => Some(*parameterization),
            Self::Nurbs(_) => None,
        }
    }

    pub(crate) fn into_geometry(self) -> SurfaceGeometry {
        match self {
            Self::Plane { plane, .. } => {
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane))
            }
            Self::Nurbs(nurbs) => SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum DecodedSurface {
    Typed {
        geometry: TypedSurface,
        derived: bool,
    },
    Procedural {
        geometry: NurbsSurface,
        definition: DecodedProceduralSurface,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PlaneParameterization {
    u_domain: [f64; 2],
    v_domain: [f64; 2],
    u_extents: [f64; 2],
    v_extents: [f64; 2],
}

impl PlaneParameterization {
    pub(crate) fn axes(&self) -> [(&'static str, [f64; 2], [f64; 2]); 2] {
        [
            ("u", self.u_domain, self.u_extents),
            ("v", self.v_domain, self.v_extents),
        ]
    }

    pub(crate) fn map_point(self, point: Point2) -> Point2 {
        Point2::new(
            map_parameter(point.u, self.u_domain, self.u_extents),
            map_parameter(point.v, self.v_domain, self.v_extents),
        )
    }
}

#[derive(Debug, Clone)]
pub(crate) enum DecodedProceduralSurface {
    Revolution {
        children: Box<[DecodedCurve; 1]>,
        axis_origin: FinitePoint3,
        axis_direction: UnitVector3,
        turn: RationalArc,
        transposed: bool,
    },
    Sum {
        children: Box<[DecodedCurve; 2]>,
        basepoint: Vector3,
    },
}

impl DecodedProceduralSurface {
    pub(crate) fn children(&self) -> &[DecodedCurve] {
        match self {
            Self::Revolution { children, .. } => &**children,
            Self::Sum { children, .. } => &**children,
        }
    }

    pub(crate) fn chart(&self) -> ArcChart {
        let turn = CoordinateArcs::default();
        match self {
            Self::Revolution {
                children,
                transposed,
                ..
            } => {
                let [profile] = &**children;
                if *transposed {
                    ArcChart::new(profile.arcs(), turn)
                } else {
                    ArcChart::new(turn, profile.arcs())
                }
            }
            Self::Sum { children, .. } => {
                let [first, second] = &**children;
                ArcChart::new(first.arcs(), second.arcs())
            }
        }
    }

    pub(crate) fn into_definition<E>(
        self,
        mut commit_child: impl FnMut(
            usize,
            &'static str,
            DecodedCurve,
        ) -> Result<cadmpeg_ir::ids::CurveId, E>,
        reject_payload: impl FnOnce(cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError) -> E,
    ) -> Result<cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition, E> {
        use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;

        Ok(match self {
            Self::Revolution {
                children,
                axis_origin,
                axis_direction,
                turn,
                transposed,
            } => {
                let [directrix] = *children;
                let directrix = commit_child(0, "directrix", directrix)?;
                let [angles, parameters] = [turn.range(), turn.domain()];
                ProceduralSurfaceDefinition::Revolution(
                    cadmpeg_ir::geometry::surface_payloads::RevolutionSurfaceConstruction::try_new(
                        directrix,
                        (axis_origin, axis_direction),
                        angles,
                        (parameters != angles).then_some(parameters),
                        None,
                        !transposed,
                        None,
                    )
                    .map_err(reject_payload)?,
                )
            }
            Self::Sum {
                children,
                basepoint,
            } => {
                let [first, second] = *children;
                let first = commit_child(0, "first", first)?;
                let second = commit_child(1, "second", second)?;
                ProceduralSurfaceDefinition::Sum(
                    cadmpeg_ir::geometry::surface_payloads::SumSurfaceConstruction::try_new(
                        first, second, basepoint, None,
                    )
                    .map_err(reject_payload)?,
                )
            }
        })
    }
}

pub(crate) fn plane_parameters(
    point: Point3,
    origin: Point3,
    normal: Vector3,
    u_axis: Vector3,
) -> [f64; 2] {
    let delta = point.vector_from(origin);
    [delta.dot(u_axis), delta.dot(normal.cross(u_axis))]
}

pub(crate) fn decode(
    data: &[u8],
    class: Uuid,
    range: Range<usize>,
    scale: MillimeterScale,
    archive: ArchiveVersion,
    depth: usize,
    embedded: &dyn Fn(&mut BoundedReader<'_>, usize) -> Result<DecodedCurve, GeometryError>,
) -> Result<(DecodedSurface, Diagnostics), GeometryError> {
    let mut warnings = Diagnostics::new();
    let mut reader = BoundedReader::new(data, range.start, range.end)?;
    let result = if matches!(
        class,
        NURBS_SURFACE | NURBS_SURFACE_TL | NURBS_SURFACE_LEGACY
    ) {
        DecodedSurface::Typed {
            geometry: TypedSurface::Nurbs(read_nurbs_surface(&mut reader, scale)?),
            derived: true,
        }
    } else if class == PLANE_SURFACE {
        let geometry = read_plane_surface_with_parameterization(&mut reader, scale)?;
        DecodedSurface::Typed {
            geometry,
            derived: scale != MillimeterScale::IDENTITY,
        }
    } else if class == CLIPPING_PLANE_SURFACE {
        read_clipping_plane_surface(data, &mut reader, scale, archive, &mut warnings)?
    } else if matches!(class, REV_SURFACE | REV_SURFACE_LEGACY) {
        read_revolution(&mut reader, scale, depth, embedded)?
    } else if matches!(class, SUM_SURFACE | SUM_SURFACE_LEGACY) {
        read_sum(&mut reader, scale, depth, embedded)?
    } else {
        return Err(GeometryError::unsupported(
            range.start,
            "unsupported Rhino surface class",
        ));
    };
    reader.skip_remaining()?;
    Ok((result, warnings))
}

fn read_clipping_plane_surface(
    data: &[u8],
    reader: &mut BoundedReader<'_>,
    scale: MillimeterScale,
    archive: ArchiveVersion,
    warnings: &mut Diagnostics,
) -> Result<DecodedSurface, GeometryError> {
    const ANONYMOUS: u32 = 0x4000_8000;
    let (outer, mut payload) = open_long_chunk(
        data,
        reader.position(),
        reader.end(),
        archive,
        ANONYMOUS,
        "invalid clipping-plane outer chunk",
    )?;
    let version = (payload.i32()?, payload.i32()?);
    if version.0 != 1 || version.1 < 0 {
        return Err(GeometryError::unsupported(
            outer.body().start,
            "unsupported clipping-plane surface version",
        ));
    }
    let (plane_chunk, mut plane_reader) = open_long_chunk(
        data,
        payload.position(),
        payload.end(),
        archive,
        ANONYMOUS,
        "invalid clipping-plane carrier chunk",
    )?;
    let geometry = read_plane_surface_with_parameterization(&mut plane_reader, scale)?;
    plane_reader.skip_remaining()?;
    warn_checksum(data, &plane_chunk, &[], "clipping-plane carrier", warnings)?;
    payload.advance_past(&plane_chunk)?;
    let clipping_plane_range = read_clipping_plane(data, &mut payload, archive, warnings)?;
    payload.skip_remaining()?;
    warn_checksum(
        data,
        &outer,
        &[plane_chunk.range(), clipping_plane_range],
        "clipping-plane surface",
        warnings,
    )?;
    reader.advance_past(&outer)?;
    Ok(DecodedSurface::Typed {
        geometry,
        derived: scale != MillimeterScale::IDENTITY,
    })
}

fn read_clipping_plane(
    data: &[u8],
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    warnings: &mut Diagnostics,
) -> Result<Range<usize>, GeometryError> {
    const ANONYMOUS: u32 = 0x4000_8000;
    let (chunk, mut payload) = open_long_chunk(
        data,
        reader.position(),
        reader.end(),
        archive,
        ANONYMOUS,
        "invalid clipping-plane chunk",
    )?;
    if payload.i32()? != 1 {
        return Err(GeometryError::unsupported(
            chunk.body().start,
            "unsupported clipping-plane major version",
        ));
    }
    let minor = payload.i32()?;
    if minor < 0 {
        return Err(GeometryError::unsupported(
            chunk.body().start,
            "unsupported clipping-plane minor version",
        ));
    }
    let _first_viewport = Uuid::from_wire(payload.array()?);
    let _plane_id = Uuid::from_wire(payload.array()?);
    let native_plane = plane(&mut payload)?;
    validate_plane(native_plane, payload.position())?;
    let _enabled = payload.bool()?;
    let uuid_list_range = if minor != 0 {
        let (chunk, mut list, count) =
            open_uuid_list(&mut payload, archive, "clipping viewport list")?;
        let skip_bytes = count
            .checked_mul(16)
            .ok_or_else(|| error(list.position(), "clipping viewport list size overflow"))?;
        list.skip(skip_bytes)?;
        list.skip_remaining()?;
        warn_checksum(data, &chunk, &[], "clipping viewport list", warnings)?;
        payload.advance_past(&chunk)?;
        Some(chunk.range())
    } else {
        None
    };
    if minor >= 2 {
        let depth_offset = payload.position();
        let depth = payload.f64()?;
        if !depth.is_finite() {
            return Err(error(depth_offset, "invalid clipping depth"));
        }
    }
    if minor >= 4 {
        payload.bool()?;
    }
    if minor >= 5 {
        read_clipping_participation(&mut payload)?;
    }
    payload.skip_remaining()?;
    warn_checksum(
        data,
        &chunk,
        uuid_list_range.as_slice(),
        "clipping plane",
        warnings,
    )?;
    reader.advance_past(&chunk)?;
    Ok(chunk.range())
}

fn read_clipping_participation(reader: &mut BoundedReader<'_>) -> Result<(), GeometryError> {
    let mut item_offset = reader.position();
    let mut item = reader.u8()?;
    if item == 10 {
        let count = crate::wire::element_count(reader, 16)?;
        let skip_bytes = count
            .checked_mul(16)
            .ok_or_else(|| error(reader.position(), "clipping participation size overflow"))?;
        reader.skip(skip_bytes)?;
        item_offset = reader.position();
        item = reader.u8()?;
    }
    if item == 11 {
        let count = crate::wire::element_count(reader, 4)?;
        let skip_bytes = count
            .checked_mul(4)
            .ok_or_else(|| error(reader.position(), "clipping participation size overflow"))?;
        reader.skip(skip_bytes)?;
        item_offset = reader.position();
        item = reader.u8()?;
    }
    if item == 12 {
        reader.bool()?;
        item_offset = reader.position();
        item = reader.u8()?;
    }
    if item == 13 {
        reader.bool()?;
        item_offset = reader.position();
        item = reader.u8()?;
    }
    if item >= 14 {
        return Ok(());
    }
    if item != 0 {
        return Err(error(
            item_offset,
            "clipping participation item is invalid or out of order",
        ));
    }
    Ok(())
}

fn read_revolution(
    reader: &mut BoundedReader<'_>,
    scale: MillimeterScale,
    depth: usize,
    embedded: &dyn Fn(&mut BoundedReader<'_>, usize) -> Result<DecodedCurve, GeometryError>,
) -> Result<DecodedSurface, GeometryError> {
    let version_offset = reader.position();
    let version = reader.u8()?;
    let major = version >> 4;
    if !(major == 1 || major == 2) {
        return Err(GeometryError::unsupported(
            version_offset,
            "unsupported revolution-surface version",
        ));
    }
    let from =
        crate::settings::scaled_point(point(reader)?.0.get(), scale).map_err(|unscaled| {
            unscaled.charge(error(
                reader.position(),
                "scaled revolution axis is invalid",
            ))
        })?;
    let to = crate::settings::scaled_point(point(reader)?.0.get(), scale)
        .map_err(|unscaled| {
            unscaled.charge(error(
                reader.position(),
                "scaled revolution axis is invalid",
            ))
        })?
        .get();
    let angular_interval =
        increasing_interval(interval(reader)?.0, reader.position(), "revolution angle")?.get();
    if angular_interval[1] - angular_interval[0] > TAU + EPS_SURFACE_DEGENERATE {
        return Err(error(
            reader.position(),
            "revolution angle span exceeds one turn",
        ));
    }
    let parameter_interval = if major >= 2 {
        increasing_interval(
            interval(reader)?.0,
            reader.position(),
            "revolution parameter interval",
        )?
        .get()
    } else {
        angular_interval
    };
    bbox(reader)?;
    let transposed = match reader.i32()? {
        0 => false,
        1 => true,
        _ => {
            return Err(error(
                reader.position(),
                "revolution transpose flag is invalid",
            ))
        }
    };
    if reader.u8()? != 1 {
        return Err(error(
            reader.position(),
            "revolution profile presence flag is invalid",
        ));
    }
    let axis_delta = Vector3::new(to.x - from.x, to.y - from.y, to.z - from.z);
    let axis_length = axis_delta.norm();
    if !axis_length.is_finite() || axis_length <= 0.0 {
        return Err(error(reader.position(), "revolution axis is invalid"));
    }
    let (axis_direction, _) = UnitVector3::normalized_with_length(axis_delta).ok_or_else(|| {
        error(
            reader.position(),
            "revolution axis_origin and axis_direction must be finite, with unit axis_direction",
        )
    })?;
    let turn = RationalArc::circular(angular_interval, parameter_interval)
        .ok_or_else(|| error(reader.position(), "revolution intervals are invalid"))?;
    let next_depth = depth
        .checked_add(1)
        .ok_or_else(|| error(version_offset, "surface recursion depth overflow"))?;
    let mut child = embedded(reader, next_depth)?;
    let profile = child_nurbs(&mut child, version_offset)?;
    let geometry = revolution_nurbs(
        &profile,
        from.get(),
        axis_direction,
        turn,
        transposed,
        version_offset,
    )?;
    reader.skip_remaining()?;
    Ok(DecodedSurface::Procedural {
        geometry,
        definition: DecodedProceduralSurface::Revolution {
            children: Box::new([child]),
            axis_origin: from,
            axis_direction,
            turn,
            transposed,
        },
    })
}

fn child_nurbs(child: &mut DecodedCurve, offset: usize) -> Result<NurbsCurve, GeometryError> {
    let mut exact = exact_nurbs(child, offset)?;
    child.warnings_mut().append(&mut exact.warnings);
    Ok(exact.curve)
}

fn read_sum(
    reader: &mut BoundedReader<'_>,
    scale: MillimeterScale,
    depth: usize,
    embedded: &dyn Fn(&mut BoundedReader<'_>, usize) -> Result<DecodedCurve, GeometryError>,
) -> Result<DecodedSurface, GeometryError> {
    let version_offset = reader.position();
    if reader.u8()? >> 4 != 1 {
        return Err(GeometryError::unsupported(
            version_offset,
            "unsupported sum-surface version",
        ));
    }
    let native = native_vector(reader)?;
    let offset = Vector3::new(
        crate::settings::scaled_coordinate(native.0[0], scale)
            .map_err(|unscaled| {
                unscaled.charge(error(reader.position(), "scaled sum basepoint is invalid"))
            })?
            .get(),
        crate::settings::scaled_coordinate(native.0[1], scale)
            .map_err(|unscaled| {
                unscaled.charge(error(reader.position(), "scaled sum basepoint is invalid"))
            })?
            .get(),
        crate::settings::scaled_coordinate(native.0[2], scale)
            .map_err(|unscaled| {
                unscaled.charge(error(reader.position(), "scaled sum basepoint is invalid"))
            })?
            .get(),
    );
    bbox(reader)?;
    let next_depth = depth
        .checked_add(1)
        .ok_or_else(|| error(version_offset, "surface recursion depth overflow"))?;
    let mut first = embedded(reader, next_depth)?;
    let mut second = embedded(reader, next_depth)?;
    let first_nurbs = child_nurbs(&mut first, version_offset)?;
    let second_nurbs = child_nurbs(&mut second, version_offset)?;
    // The record adds its base vector to the two curves, and the neutral
    // construction subtracts its base point.
    let basepoint = Vector3::new(-offset.x, -offset.y, -offset.z);
    let geometry = NurbsSurface::sum(&first_nurbs, &second_nurbs, basepoint)
        .map_err(|error| GeometryError::malformed(version_offset, error.to_string()))?;
    reader.skip_remaining()?;
    Ok(DecodedSurface::Procedural {
        geometry,
        definition: DecodedProceduralSurface::Sum {
            children: Box::new([first, second]),
            basepoint,
        },
    })
}

fn revolution_nurbs(
    profile: &NurbsCurve,
    axis_origin: Point3,
    axis: UnitVector3,
    turn: RationalArc,
    transposed: bool,
    offset: usize,
) -> Result<NurbsSurface, GeometryError> {
    let mut surface = NurbsSurface::revolved(profile, axis_origin, axis, turn, false)
        .map_err(|error| GeometryError::malformed(offset, error.to_string()))?;
    if !transposed {
        surface.transpose_parameter_axes();
    }
    Ok(surface)
}

pub(crate) fn read_nurbs_curve(
    reader: &mut BoundedReader<'_>,
    scale: MillimeterScale,
) -> Result<NurbsCurve, GeometryError> {
    read_nurbs_curve_inner(reader, scale, None)
}

pub(crate) fn read_nurbs_curve_2d(
    reader: &mut BoundedReader<'_>,
) -> Result<NurbsCurve, GeometryError> {
    read_nurbs_curve_inner(reader, MillimeterScale::IDENTITY, Some(2))
}

fn read_nurbs_curve_inner(
    reader: &mut BoundedReader<'_>,
    scale: MillimeterScale,
    expected_dimension: Option<i32>,
) -> Result<NurbsCurve, GeometryError> {
    let version_offset = reader.position();
    let version = reader.u8()?;
    let major = version >> 4;
    let minor = version & 0x0f;
    if major != 1 {
        return Err(GeometryError::unsupported(
            version_offset,
            "unsupported NURBS curve version",
        ));
    }
    let dimension = reader.i32()?;
    let rational = reader.i32()?;
    let order = checked_positive(reader.i32()?, reader.position(), "curve order")?;
    let cv_count = checked_positive(reader.i32()?, reader.position(), "curve CV count")?;
    reader.i32()?;
    reader.i32()?;
    reader.skip(48)?;
    if expected_dimension.is_some_and(|expected| dimension != expected)
        || !(2..=3).contains(&dimension)
        || !(rational == 0 || rational == 1)
        || cv_count < order
    {
        return Err(error(reader.position(), "invalid NURBS curve header"));
    }
    let knots = read_checked_knots(reader, order, cv_count, "NURBS curve")?;
    let pole_stride = dimension
        .checked_add(rational)
        .and_then(|components| usize::try_from(components).ok())
        .and_then(|components| components.checked_mul(8))
        .ok_or_else(|| GeometryError::unpositioned("geometry count exceeds address space"))?;
    let stored_cv_count = crate::wire::element_count(reader, pole_stride)?;
    if stored_cv_count != cv_count {
        return Err(error(reader.position(), "NURBS curve CV count mismatch"));
    }
    let poles = read_poles(reader, stored_cv_count, rational != 0, dimension, scale)?;
    if minor >= 1 {
        reader.bool()?;
    }
    reader.skip_remaining()?;
    nurbs_curve(order, &knots, poles, reader.position())
}

pub(crate) fn nurbs_curve(
    order: usize,
    knots: &[FiniteReal],
    (control_points, weights): Poles,
    offset: usize,
) -> Result<NurbsCurve, GeometryError> {
    let cv_count = control_points.len();
    let periodic = periodic_knots_checked(knots, order, cv_count);
    let full_knots = reconstruct_checked_knots(knots, order, cv_count)?;
    let poles = NurbsPoles3::from_checked_lanes(control_points, weights)
        .map_err(|error| GeometryError::malformed(offset, error.to_string()))?;
    let degree = order
        .checked_sub(1)
        .and_then(|value| u32::try_from(value).ok())
        .ok_or_else(|| error(offset, "NURBS order overflow"))?;
    NurbsCurve::new(degree, full_knots, poles, periodic)
        .map_err(|error| GeometryError::malformed(offset, error.to_string()))
}

pub(crate) fn read_nurbs_surface(
    reader: &mut BoundedReader<'_>,
    scale: MillimeterScale,
) -> Result<NurbsSurface, GeometryError> {
    let surface = read_nurbs_surface_prefix(reader, scale)?;
    reader.skip_remaining()?;
    Ok(surface)
}

pub(crate) fn read_nurbs_surface_prefix(
    reader: &mut BoundedReader<'_>,
    scale: MillimeterScale,
) -> Result<NurbsSurface, GeometryError> {
    let version_offset = reader.position();
    let version = reader.u8()?;
    if version >> 4 != 1 {
        return Err(GeometryError::unsupported(
            version_offset,
            "unsupported NURBS surface version",
        ));
    }
    let dimension = reader.i32()?;
    let rational = reader.i32()?;
    let u_order = checked_positive(reader.i32()?, reader.position(), "surface U order")?;
    let v_order = checked_positive(reader.i32()?, reader.position(), "surface V order")?;
    let u_count = checked_positive(reader.i32()?, reader.position(), "surface U CV count")?;
    let v_count = checked_positive(reader.i32()?, reader.position(), "surface V CV count")?;
    reader.i32()?;
    reader.i32()?;
    reader.skip(48)?;
    if !(2..=3).contains(&dimension)
        || !(rational == 0 || rational == 1)
        || u_count < u_order
        || v_count < v_order
    {
        return Err(error(reader.position(), "invalid NURBS surface header"));
    }
    let u_knots = read_checked_knots(reader, u_order, u_count, "surface U")?;
    let v_knots = read_checked_knots(reader, v_order, v_count, "surface V")?;
    let pole_stride = dimension
        .checked_add(rational)
        .and_then(|components| usize::try_from(components).ok())
        .and_then(|components| components.checked_mul(8))
        .ok_or_else(|| GeometryError::unpositioned("geometry count exceeds address space"))?;
    let stored_cv_count = crate::wire::element_count(reader, pole_stride)?;
    let expected_cv_count = u_count
        .checked_mul(v_count)
        .ok_or_else(|| error(reader.position(), "surface CV count overflow"))?;
    if stored_cv_count != expected_cv_count {
        return Err(error(reader.position(), "NURBS surface CV count mismatch"));
    }
    let poles = read_poles(reader, stored_cv_count, rational != 0, dimension, scale)?;
    nurbs_surface(
        [u_order, v_order],
        [u_count, v_count],
        [&u_knots, &v_knots],
        poles,
        reader.position(),
    )
}

/// The rows of `row_len` values that `values` holds one after the other.
fn copy_rows<T: Copy>(values: &[T], row_len: usize) -> Result<Vec<Vec<T>>, GeometryError> {
    if row_len == 0 || !values.len().is_multiple_of(row_len) {
        return Err(GeometryError::unpositioned(
            "Rhino surface grid has inconsistent rows",
        ));
    }
    Ok(values.chunks(row_len).map(<[T]>::to_vec).collect())
}

pub(crate) fn nurbs_surface(
    [u_order, v_order]: [usize; 2],
    [u_count, v_count]: [usize; 2],
    [u_knots, v_knots]: [&[FiniteReal]; 2],
    (control_points, weights): Poles,
    offset: usize,
) -> Result<NurbsSurface, GeometryError> {
    let u_periodic = periodic_knots_checked(u_knots, u_order, u_count);
    let v_periodic = periodic_knots_checked(v_knots, v_order, v_count);
    let u_knots = reconstruct_checked_knots(u_knots, u_order, u_count)?;
    let v_knots = reconstruct_checked_knots(v_knots, v_order, v_count)?;
    let row_len = v_count;
    let point_rows = copy_rows(&control_points, row_len)?;
    let weight_rows = weights
        .as_deref()
        .map(|values| copy_rows(values, row_len))
        .transpose()?;
    let poles = NurbsPoleGrid::from_checked_lanes(point_rows, weight_rows)
        .map_err(|error| GeometryError::malformed(offset, error.to_string()))?;
    let u_degree = u_order
        .checked_sub(1)
        .and_then(|value| u32::try_from(value).ok())
        .ok_or_else(|| error(offset, "surface U order overflow"))?;
    let v_degree = v_order
        .checked_sub(1)
        .and_then(|value| u32::try_from(value).ok())
        .ok_or_else(|| error(offset, "surface V order overflow"))?;
    NurbsSurface::new(
        NurbsSurfaceAxis::new(u_degree, u_knots, u_periodic),
        NurbsSurfaceAxis::new(v_degree, v_knots, v_periodic),
        poles,
        false,
    )
    .map_err(|error| GeometryError::malformed(offset, error.to_string()))
}

fn read_plane_surface_with_parameterization(
    reader: &mut BoundedReader<'_>,
    scale: MillimeterScale,
) -> Result<TypedSurface, GeometryError> {
    let version_offset = reader.position();
    let version = reader.u8()?;
    if version >> 4 != 1 {
        return Err(GeometryError::unsupported(
            version_offset,
            "unsupported plane-surface version",
        ));
    }
    let native_plane = plane(reader)?;
    let frame = validate_plane(native_plane, reader.position())?;
    let domain =
        increasing_interval(interval(reader)?.0, reader.position(), "plane U domain")?.get();
    let v_domain =
        increasing_interval(interval(reader)?.0, reader.position(), "plane V domain")?.get();
    let (u_extents, v_extents) = if version & 0x0f == 1 {
        (
            increasing_interval(interval(reader)?.0, reader.position(), "plane U extents")?.get(),
            increasing_interval(interval(reader)?.0, reader.position(), "plane V extents")?.get(),
        )
    } else {
        (domain, v_domain)
    };
    let geometry = TypedSurface::Plane {
        plane: cadmpeg_ir::geometry::analytic::PlaneSurface::new(
            crate::settings::scaled_point(native_plane.origin.get(), scale).map_err(
                |unscaled| {
                    unscaled.charge(error(reader.position(), "scaled plane origin is invalid"))
                },
            )?,
            frame,
        ),
        parameterization: PlaneParameterization {
            u_domain: domain,
            v_domain,
            u_extents,
            v_extents,
        },
    };
    reader.skip_remaining()?;
    Ok(geometry)
}

fn map_parameter(value: f64, domain: [f64; 2], extents: [f64; 2]) -> f64 {
    if value == domain[0] {
        return extents[0];
    }
    if value == domain[1] {
        return extents[1];
    }
    let width = domain[1] - domain[0];
    let offset = value - domain[0];
    let fraction = if width.is_finite() && offset.is_finite() {
        offset / width
    } else {
        (0.5 * value - 0.5 * domain[0]) / (0.5 * domain[1] - 0.5 * domain[0])
    };
    let mapped = (1.0 - fraction) * extents[0] + fraction * extents[1];
    if mapped.is_finite() {
        mapped
    } else {
        let fallback = (extents[1] - extents[0]).mul_add(fraction, extents[0]);
        if fallback.is_finite() {
            return fallback;
        }
        if let (Some(source), Some(target), Some(parameter)) = (
            cadmpeg_ir::scalar::IncreasingParameterInterval::new(domain),
            cadmpeg_ir::scalar::IncreasingParameterInterval::new(extents),
            FiniteReal::new(value),
        ) {
            if let Ok(mapped) = target.map_from(source, parameter, false) {
                return mapped.get();
            }
        }
        fallback
    }
}

fn read_knots(
    reader: &mut BoundedReader<'_>,
    count: usize,
) -> Result<Vec<FiniteReal>, GeometryError> {
    let mut knots = Vec::new();
    for _ in 0..count {
        let knot_offset = reader.position();
        let value = reader.f64()?;
        let Some(value) = FiniteReal::new(value) else {
            return Err(error(knot_offset, "NURBS knots are invalid"));
        };
        if knots.last().is_some_and(|last| value < *last) {
            return Err(error(knot_offset, "NURBS knots are invalid"));
        }
        knots.push(value);
    }
    Ok(knots)
}

type Poles = (Vec<FinitePoint3>, Option<Vec<NonZeroReal>>);

pub(crate) fn stored_poles(
    values: &[Vec<FiniteReal>],
    dimension: i32,
    rational: bool,
    scale: MillimeterScale,
    offset: usize,
) -> Result<Poles, GeometryError> {
    let mut points = Vec::new();
    let mut weights = rational.then(Vec::new);
    for value in values {
        let ([x, y, z], weight) = match (dimension, rational, value.as_slice()) {
            (2, false, &[x, y]) => ([x, y, FiniteReal::ZERO], None),
            (2, true, &[x, y, weight]) => ([x, y, FiniteReal::ZERO], Some(weight)),
            (3, false, &[x, y, z]) => ([x, y, z], None),
            (3, true, &[x, y, z, weight]) => ([x, y, z], Some(weight)),
            _ => {
                return Err(error(
                    offset,
                    format!("NURBS poles have {dimension} coordinates"),
                ))
            }
        };
        let weight = weight
            .map(|weight| {
                NonZeroReal::new(weight.get())
                    .ok_or_else(|| error(offset, "NURBS weight is invalid"))
            })
            .transpose()?;
        points.push(
            unweighted_pole([x, y, z], weight, scale)
                .ok_or_else(|| error(offset, "scaled NURBS pole is invalid"))?,
        );
        if let (Some(weights), Some(weight)) = (&mut weights, weight) {
            weights.push(weight);
        }
    }
    Ok((points, weights))
}

fn unweighted_pole(
    pole: [FiniteReal; 3],
    weight: Option<NonZeroReal>,
    scale: MillimeterScale,
) -> Option<FinitePoint3> {
    let weight = weight.map_or(FiniteReal::ONE, FiniteReal::from);
    let coordinate = |value| cadmpeg_ir::scalar::multiply_divide(value, scale.real(), weight);
    Some(FinitePoint3::from_coordinates(
        coordinate(pole[0])?,
        coordinate(pole[1])?,
        coordinate(pole[2])?,
    ))
}

fn read_poles(
    reader: &mut BoundedReader<'_>,
    count: usize,
    rational: bool,
    dimension: i32,
    scale: MillimeterScale,
) -> Result<Poles, GeometryError> {
    let mut points = Vec::new();
    let mut weights = if rational { Some(Vec::new()) } else { None };
    for _ in 0..count {
        let pole_offset = reader.position();
        let x = reader.f64()?;
        let y = reader.f64()?;
        let z = if dimension == 3 { reader.f64()? } else { 0.0 };
        let weight = weights
            .as_mut()
            .map(|target| reader.f64().map(|weight| (target, weight)))
            .transpose()?;
        let [Some(x), Some(y), Some(z)] = [x, y, z].map(FiniteReal::new) else {
            return Err(error(pole_offset, "NURBS pole is not finite"));
        };
        let weight = if let Some((target, weight)) = weight {
            let Some(weight) = NonZeroReal::new(weight) else {
                return Err(error(reader.position(), "NURBS weight is invalid"));
            };
            target.push(weight);
            Some(weight)
        } else {
            None
        };
        points.push(
            unweighted_pole([x, y, z], weight, scale)
                .ok_or_else(|| error(pole_offset, "scaled NURBS pole is invalid"))?,
        );
    }
    Ok((points, weights))
}

pub(crate) fn reconstruct_knots(
    knots: &[f64],
    order: usize,
    cv_count: usize,
) -> Result<Vec<f64>, GeometryError> {
    let [start, end] = reconstructed_endpoints(knots.len(), order, cv_count, |index| knots[index])?;
    Ok(reconstructed_knots(knots, [start.get(), end.get()]))
}

fn reconstruct_checked_knots(
    knots: &[FiniteReal],
    order: usize,
    cv_count: usize,
) -> Result<KnotVector, GeometryError> {
    let endpoints =
        reconstructed_endpoints(knots.len(), order, cv_count, |index| knots[index].get())?;
    KnotVector::from_finite_lanes(reconstructed_knots(knots, endpoints))
        .map_err(|_| GeometryError::unpositioned("NURBS reconstructed knots are invalid"))
}

fn reconstructed_knots<T: Copy>(knots: &[T], [start, end]: [T; 2]) -> Vec<T> {
    let mut output = Vec::new();
    output.push(start);
    output.extend_from_slice(knots);
    output.push(end);
    output
}

fn reconstructed_endpoints(
    knot_count: usize,
    order: usize,
    cv_count: usize,
    knot: impl Fn(usize) -> f64,
) -> Result<[FiniteReal; 2], GeometryError> {
    let m = order
        .checked_add(cv_count)
        .and_then(|value| value.checked_sub(2))
        .ok_or_else(|| GeometryError::unpositioned("NURBS knot arithmetic overflow"))?;
    if knot_count != m || order < 2 || cv_count < order {
        return Err(GeometryError::unpositioned(
            "NURBS knot reconstruction input is invalid",
        ));
    }
    let two_order_minus_two = order
        .checked_mul(2)
        .and_then(|value| value.checked_sub(2))
        .ok_or_else(|| GeometryError::unpositioned("NURBS knot arithmetic overflow"))?;
    let m_last = m
        .checked_sub(1)
        .ok_or_else(|| GeometryError::unpositioned("NURBS knot arithmetic overflow"))?;
    let mut start = knot(0);
    if order > 2 && cv_count >= two_order_minus_two && cv_count >= 6 {
        let order_minus_two = order
            .checked_sub(2)
            .ok_or_else(|| GeometryError::unpositioned("NURBS knot arithmetic overflow"))?;
        if knot(0) < knot(order_minus_two) {
            let cv_minus_order = cv_count
                .checked_sub(order)
                .ok_or_else(|| GeometryError::unpositioned("NURBS knot arithmetic overflow"))?;
            let cv_minus_order_plus_one = cv_minus_order
                .checked_add(1)
                .ok_or_else(|| GeometryError::unpositioned("NURBS knot arithmetic overflow"))?;
            start = knot(0) - (knot(cv_minus_order_plus_one) - knot(cv_minus_order));
        }
    }
    let mut end = knot(m_last);
    if order > 2 && cv_count >= two_order_minus_two && cv_count >= 6 {
        let cv_last = cv_count
            .checked_sub(1)
            .ok_or_else(|| GeometryError::unpositioned("NURBS knot arithmetic overflow"))?;
        if knot(cv_last) < knot(m_last) {
            let order_plus_one = order
                .checked_add(1)
                .ok_or_else(|| GeometryError::unpositioned("NURBS knot arithmetic overflow"))?;
            end = knot(m_last) + (knot(order_plus_one) - knot(order));
        }
    }
    let (Some(start), Some(end)) = (FiniteReal::new(start), FiniteReal::new(end)) else {
        return Err(GeometryError::unpositioned(
            "NURBS reconstructed knots are invalid",
        ));
    };
    if start.get() > knot(0) || end.get() < knot(m_last) {
        return Err(GeometryError::unpositioned(
            "NURBS reconstructed knots are invalid",
        ));
    }
    Ok([start, end])
}

pub(crate) fn periodic_knots(knots: &[f64], order: usize, cv_count: usize) -> bool {
    periodic_knots_by(knots, order, cv_count, |value| *value, true)
}

fn periodic_knots_checked(knots: &[FiniteReal], order: usize, cv_count: usize) -> bool {
    periodic_knots_by(knots, order, cv_count, |value| value.get(), false)
}

fn periodic_knots_by<T>(
    knots: &[T],
    order: usize,
    cv_count: usize,
    value: impl Fn(&T) -> f64,
    require_source_finite: bool,
) -> bool {
    periodic_knots_by_inner(knots, order, cv_count, value, require_source_finite).unwrap_or(false)
}

fn periodic_knots_by_inner<T>(
    knots: &[T],
    order: usize,
    cv_count: usize,
    value: impl Fn(&T) -> f64,
    require_source_finite: bool,
) -> Option<bool> {
    // This is ON_IsKnotVectorPeriodic over the stored, zero-based knot array.
    if order < 3 || cv_count < order {
        return Some(false);
    }
    if order <= 4 && cv_count < order.checked_add(2)? {
        return Some(false);
    }
    if order > 4 && cv_count < order.checked_mul(2)?.checked_sub(2)? {
        return Some(false);
    }
    let mut scale = 0.0_f64;
    for knot in knots {
        scale = scale.max(value(knot).abs());
    }
    if scale == 0.0 || !scale.is_finite() {
        return Some(false);
    }
    if require_source_finite {
        for knot in knots {
            if !value(knot).is_finite() {
                return Some(false);
            }
        }
    }
    let knot = |index: usize| Some(value(knots.get(index)?) / scale);
    let mut tolerance =
        (knot(order.checked_sub(1)?)? - knot(order.checked_sub(3)?)?).abs() * f64::EPSILON.sqrt();
    tolerance = tolerance.max(
        (knot(cv_count.checked_sub(1)?)? - knot(order.checked_sub(2)?)?).abs()
            * f64::EPSILON.sqrt(),
    );
    let mut paired = order.checked_sub(2)?.checked_mul(2)?;
    let mut index = 0_usize;
    let mut other = cv_count.checked_sub(order)?.checked_add(1)?;
    while paired > 0 {
        let next_index = index.checked_add(1)?;
        let next_other = other.checked_add(1)?;
        if ((knot(next_index)? - knot(index)?) + (knot(other)? - knot(next_other)?)).abs()
            > tolerance
        {
            return Some(false);
        }
        index = next_index;
        other = next_other;
        paired = paired.checked_sub(1)?;
    }
    Some(true)
}

fn read_checked_knots(
    reader: &mut BoundedReader<'_>,
    order: usize,
    cv_count: usize,
    label: &str,
) -> Result<Vec<FiniteReal>, GeometryError> {
    let stored_count = crate::wire::element_count(reader, 8)?;
    let expected_count = order
        .checked_add(cv_count)
        .and_then(|value| value.checked_sub(2))
        .ok_or_else(|| error(reader.position(), format!("{label} knot count overflow")))?;
    if stored_count != expected_count {
        return Err(error(
            reader.position(),
            format!("{label} knot count mismatch"),
        ));
    }
    let knots = read_knots(reader, stored_count)?;
    validate_stored_domain(&knots, order, cv_count, reader.position())?;
    Ok(knots)
}

pub(crate) fn validate_stored_domain(
    knots: &[FiniteReal],
    order: usize,
    cv_count: usize,
    offset: usize,
) -> Result<(), GeometryError> {
    let (Some(start), Some(end)) = (
        order.checked_sub(2).and_then(|index| knots.get(index)),
        cv_count.checked_sub(1).and_then(|index| knots.get(index)),
    ) else {
        return Err(error(offset, "NURBS native domain is invalid"));
    };
    if start < end {
        Ok(())
    } else {
        Err(error(offset, "NURBS native domain is not increasing"))
    }
}

fn checked_positive(value: i32, offset: usize, label: &str) -> Result<usize, GeometryError> {
    if value < 2 && label.ends_with("order") || value <= 0 {
        return Err(error(offset, label));
    }
    usize::try_from(value).map_err(|_| error(offset, label))
}

fn validate_plane(value: Plane, offset: usize) -> Result<OrthonormalFrame3, GeometryError> {
    let [x, y, z] = [value.xaxis, value.yaxis, value.zaxis].map(|axis| vector(axis.get()));
    cadmpeg_ir::transform::Transform::from_columns([x, y, z])
        .filter(|frame| frame.rigid_mirrored(2.0 * EPS_SURFACE_DEGENERATE) == Some(false))
        .and_then(|_| OrthonormalFrame3::new(z, x))
        .ok_or_else(|| error(offset, "plane frame is not orthonormal and right-handed"))
}

#[cfg(test)]
pub(crate) mod tests;
