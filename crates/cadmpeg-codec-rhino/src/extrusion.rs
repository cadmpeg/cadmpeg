// SPDX-License-Identifier: Apache-2.0
//! Bounded `ON_Extrusion` parsing and exact profile-plane construction.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::loss::Diagnostics;
use std::ops::Range;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_ir::eval::nurbs_curve_point_at_with_basis;
use cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain;
use cadmpeg_ir::geometry::{
    nurbs::{NurbsCurve, NurbsPoles3, NurbsSurface},
    CurveGeometry, SolvedCurveGeometry,
};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::FiniteVector3;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::transform::Turn;

use crate::chunks::{
    chunk_at, finish_anonymous_direct_chunk, open_versioned_anonymous, ArchiveVersion,
    BoundedReader, Chunk,
};
use crate::class_wrapper::{userdata_records, UserdataDescriptor, UserdataSource};
use crate::curves::{decode_embedded_curve, points_coincident, scale_decoded_curve, CurveSpace};
use crate::decoded_curve::DecodedCurve;
use crate::geometry_error::error;
use crate::geometry_error::GeometryError;
use crate::nurbs_join::exact_nurbs;
use crate::settings::{interval, point, vector, MillimeterScale};
use crate::wire::{increasing_interval, Uuid};

const EPS_EXTRUSION_POSITION: f64 = 1.0e-8;

pub(crate) const ON_EXTRUSION: Uuid = Uuid::from_canonical([
    0x36, 0xf5, 0x31, 0x75, 0x72, 0xb8, 0x4d, 0x47, 0xbf, 0x1f, 0xb4, 0xe6, 0xfc, 0x24, 0xf4, 0xb9,
]);
const ANONYMOUS: u32 = 0x4000_8000;
const ON_V5_EXTRUSION_DISPLAY_MESH_CACHE: Uuid = Uuid::from_canonical([
    0xa8, 0x13, 0x0a, 0x3e, 0xe4, 0xf3, 0x4c, 0xb0, 0xbb, 0x8a, 0xf1, 0x0a, 0x47, 0x39, 0x12, 0xd0,
]);
/// The square root of the machine epsilon, by which openNURBS accepts the
/// length of an up vector and its angle to the path.
const UNIT_TOLERANCE: f64 = 1.490_116_119_385e-8;
const MITER_Z_MINIMUM: f64 = 1.0 / 64.0;
/// The V range of a side surface. A CADIR extrusion has its directrix along U
/// and moves it by its whole direction over one unit of V.
pub(crate) const PATH_RANGE: [f64; 2] = [0.0, 1.0];

#[derive(Debug, Clone)]
pub(crate) struct ExtrusionBoundary {
    pub(crate) start_curve: DecodedCurve,
    pub(crate) start_nurbs: NurbsCurve,
    pub(crate) end_nurbs: NurbsCurve,
    pub(crate) start_pcurve: CapPcurve,
    pub(crate) end_pcurve: CapPcurve,
    pub(crate) lateral: NurbsSurface,
    /// Where the profile starts and closes, on the first and the last cap.
    pub(crate) seam: [FinitePoint3; 2],
}

#[derive(Debug, Clone)]
pub(crate) struct CapPcurve {
    pub(crate) degree: u32,
    pub(crate) knots: Vec<f64>,
    pub(crate) control_points: Vec<Point2>,
    pub(crate) weights: Option<Vec<f64>>,
    pub(crate) periodic: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct DecodedExtrusion {
    pub(crate) boundaries: Vec<ExtrusionBoundary>,
    /// The translation from the start profile to the end profile. Unequal miters
    /// turn the profiles apart, and no translation joins them.
    pub(crate) direction: Option<Vector3>,
    pub(crate) cap_origins: [Point3; 2],
    pub(crate) cap_normals: [UnitVector3; 2],
    pub(crate) cap_u_axes: [UnitVector3; 2],
    pub(crate) caps: [bool; 2],
    pub(crate) meshes: Vec<crate::mesh::DecodedMesh>,
    pub(crate) warnings: Diagnostics,
}

struct ProfileFrame {
    origin: Point3,
    xaxis: Vector3,
    yaxis: Vector3,
    zaxis: Vector3,
    miter: Option<UnitVector3>,
}

pub(crate) fn supported_class(uuid: Uuid) -> bool {
    uuid == ON_EXTRUSION
}

#[derive(Clone, Copy)]
pub(crate) struct ExtrusionFormat {
    pub(crate) archive: ArchiveVersion,
    pub(crate) writer_version: Option<i64>,
    pub(crate) scale: MillimeterScale,
}

pub(crate) fn decode(
    expand: crate::mesh::MeshExpand<'_>,
    data: &[u8],
    range: Range<usize>,
    format: ExtrusionFormat,
    userdata: &[UserdataDescriptor],
    mesh_budget: &mut crate::mesh::MeshBudget,
) -> Result<DecodedExtrusion, GeometryError> {
    let ExtrusionFormat {
        archive,
        writer_version,
        scale,
    } = format;
    let (outer, mut reader, (major, minor)) = open_versioned_anonymous(
        data,
        range.start,
        range.end,
        archive,
        "invalid extrusion anonymous framing",
    )?;
    let version_offset = outer.body().start;
    if major != 1 || minor < 0 {
        return Err(GeometryError::unsupported(
            version_offset,
            "unsupported extrusion anonymous version",
        ));
    }

    let profile_start = reader.position();
    let mut profile = decode_embedded_curve(
        expand.ctx(),
        data,
        &mut reader,
        CurveSpace::Parameter2d,
        archive,
        1,
    )?;
    scale_decoded_curve(expand.ctx(), &mut profile, scale, profile_start)?;
    let profile_range = profile_start..reader.position();
    let path_from_offset = reader.position();
    let path_from = crate::settings::scaled_point(point(&mut reader)?.0.get(), scale)
        .map_err(|unscaled| {
            unscaled.charge(error(path_from_offset, "scaled extrusion path is invalid"))
        })?
        .get();
    let path_to_offset = reader.position();
    let path_to = crate::settings::scaled_point(point(&mut reader)?.0.get(), scale)
        .map_err(|unscaled| {
            unscaled.charge(error(path_to_offset, "scaled extrusion path is invalid"))
        })?
        .get();
    let trim_offset = reader.position();
    let trim = increasing_interval(
        interval(&mut reader)?.0,
        trim_offset,
        "extrusion path trim is invalid",
    )?;
    if trim[0] < 0.0 || trim[1] > 1.0 {
        return Err(error(
            reader.position(),
            "extrusion path trim is outside the line interval",
        ));
    }
    let up = crate::wire::vector(vector(&mut reader)?.0.get());
    let miter_present = [
        reader.bool_with_writer_version(writer_version)?,
        reader.bool_with_writer_version(writer_version)?,
    ];
    let miter_normals = [
        crate::wire::vector(vector(&mut reader)?.0.get()),
        crate::wire::vector(vector(&mut reader)?.0.get()),
    ];
    increasing_interval(
        interval(&mut reader)?.0,
        reader.position(),
        "extrusion path domain is invalid",
    )?;
    reader.bool_with_writer_version(writer_version)?;
    let profile_count = if minor >= 1 { reader.i32()? } else { 1 };
    if profile_count <= 0 {
        return Err(error(
            reader.position(),
            "extrusion profile count is invalid",
        ));
    }

    let raw_caps = if minor >= 2 {
        [
            reader.bool_with_writer_version(writer_version)?,
            reader.bool_with_writer_version(writer_version)?,
        ]
    } else {
        [false, false]
    };
    let mut warnings = Diagnostics::new();
    let mut payload_children = vec![profile_range];
    let meshes = if minor >= 3 {
        let cache_start = reader.position();
        let cache_range = chunk_at(data, cache_start, reader.end(), archive, false)
            .ok()
            .map(|chunk| chunk.range());
        if let Some(range) = cache_range {
            payload_children.push(range);
        }
        let parsed = read_mesh_cache(
            expand,
            data,
            &mut reader,
            ExtrusionFormat {
                archive,
                writer_version,
                scale,
            },
            mesh_budget,
            &mut warnings,
        );
        let meshes = warnings.optional(
            parsed,
            crate::loss::RhinoLossCode::BrepMeshCacheDegraded,
            "extrusion mesh cache dropped",
        )?;
        if meshes.is_none() {
            reader.skip(reader.remaining())?;
        }
        meshes
    } else {
        let parsed = read_v5_mesh_cache(
            expand,
            data,
            ExtrusionFormat {
                archive,
                writer_version,
                scale,
            },
            userdata,
            mesh_budget,
            &mut warnings,
        );
        warnings.optional(
            parsed,
            crate::loss::RhinoLossCode::BrepMeshCacheDegraded,
            "V5 extrusion mesh cache dropped",
        )?
    }
    .unwrap_or_default();
    for mesh in &meshes {
        warnings.extend(mesh.warnings.iter().cloned());
    }
    reader.skip_remaining()?;
    crate::chunks::warn_checksum(
        data,
        &outer,
        &payload_children,
        "extrusion payload",
        &mut warnings,
    )?;

    let path_delta = path_to.vector_from(path_from);
    let path_length = path_delta.norm();
    if !path_length.is_finite() || path_length <= 0.0 {
        return Err(error(
            version_offset,
            "extrusion path is not finite and distinct",
        ));
    }
    let tangent = path_delta.scale(1.0 / path_length);
    require_unit(up, version_offset, "extrusion up vector")?;
    if up.dot(tangent).abs() > UNIT_TOLERANCE {
        return Err(error(
            version_offset,
            "extrusion up vector is not perpendicular to path",
        ));
    }
    let active_miters = [
        active_miter(miter_present[0], miter_normals[0]),
        active_miter(miter_present[1], miter_normals[1]),
    ];

    let source_boundaries = split_profiles(
        profile,
        usize::try_from(profile_count)
            .map_err(|_| GeometryError::unpositioned("geometry count exceeds address space"))?,
        version_offset,
    )?;
    let xaxis = normalize(
        up.cross(tangent),
        version_offset,
        "extrusion profile X axis",
    )?;
    let cap_origins = [
        path_from.translated(path_delta, trim[0]),
        path_from.translated(path_delta, trim[1]),
    ];
    let direction =
        (active_miters[0] == active_miters[1]).then(|| cap_origins[1].vector_from(cap_origins[0]));
    let mut boundaries = Vec::new();
    let mut orientations = Vec::new();
    for source in source_boundaries {
        let exact = exact_nurbs(&source, version_offset)?;
        warnings.append_prefixed(exact.warnings, format_args!("extrusion profile"));
        let source_nurbs = exact.curve;
        orientations.push(exact_orientation(
            expand.ctx(),
            &source_nurbs,
            version_offset,
        )?);
        require_profile_plane(&source_nurbs, version_offset)?;
        let start_nurbs = transform_nurbs(
            &source_nurbs,
            &ProfileFrame {
                origin: cap_origins[0],
                xaxis: xaxis.into(),
                yaxis: up,
                zaxis: tangent,
                miter: active_miters[0],
            },
            version_offset,
        )?;
        let end_nurbs = transform_nurbs(
            &source_nurbs,
            &ProfileFrame {
                origin: cap_origins[1],
                xaxis: xaxis.into(),
                yaxis: up,
                zaxis: tangent,
                miter: active_miters[1],
            },
            version_offset,
        )?;
        let mut start_warnings = Diagnostics::new();
        source.append_warnings(expand.ctx(), &mut start_warnings, None::<&str>)?;
        let start_curve = DecodedCurve::leaf(
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(start_nurbs.clone())),
            start_warnings,
        );
        let start_frame = cap_frame(xaxis.into(), up, tangent, active_miters[0], version_offset)?;
        let end_frame = cap_frame(xaxis.into(), up, tangent, active_miters[1], version_offset)?;
        let start_pcurve = cap_pcurve(&start_nurbs, cap_origins[0], start_frame, version_offset)?;
        let end_pcurve = cap_pcurve(&end_nurbs, cap_origins[1], end_frame, version_offset)?;
        let lateral = NurbsSurface::ruled(&start_nurbs, &end_nurbs, PATH_RANGE)
            .map_err(|error| GeometryError::malformed(version_offset, error.to_string()))?;
        let seam = [
            curve_start(expand.ctx(), &start_nurbs, version_offset)?,
            curve_start(expand.ctx(), &end_nurbs, version_offset)?,
        ];
        boundaries.push(ExtrusionBoundary {
            start_curve,
            start_nurbs,
            end_nurbs,
            start_pcurve,
            end_pcurve,
            lateral,
            seam,
        });
    }
    if (orientations.len() > 1
        && (orientations.first() != Some(&1)
            || orientations.iter().skip(1).any(|value| *value != -1)))
        || (orientations.len() == 1 && !matches!(orientations[0], 0 | 1))
    {
        return Err(error(
            version_offset,
            "extrusion profile orientations are invalid",
        ));
    }
    let all_closed = orientations.iter().all(|orientation| *orientation != 0);
    let caps = if minor >= 2 {
        raw_caps
    } else if all_closed {
        [true, true]
    } else {
        [false, false]
    };
    if (caps[0] || caps[1]) && !all_closed {
        return Err(error(
            version_offset,
            "capped extrusion requires closed profile boundaries",
        ));
    }
    let cap_frames = [
        cap_frame(xaxis.into(), up, tangent, active_miters[0], version_offset)?,
        cap_frame(xaxis.into(), up, tangent, active_miters[1], version_offset)?,
    ];
    Ok(DecodedExtrusion {
        boundaries,
        direction,
        cap_origins,
        cap_normals: [cap_frames[0].1, cap_frames[1].1],
        cap_u_axes: [cap_frames[0].0, cap_frames[1].0],
        caps,
        meshes,
        warnings,
    })
}

fn split_profiles(
    profile: DecodedCurve,
    profile_count: usize,
    offset: usize,
) -> Result<Vec<DecodedCurve>, GeometryError> {
    if profile_count == 1 {
        return Ok(vec![profile]);
    }
    let DecodedCurve::Compound { children, .. } = profile else {
        return Err(error(
            offset,
            "multiple extrusion profiles require an exact polycurve",
        ));
    };
    if children.len() != profile_count {
        return Err(error(offset, "extrusion profile count mismatch"));
    }
    let mut profiles = Vec::new();
    profiles.extend(children.into_iter().map(|(_, child)| child));
    Ok(profiles)
}

fn exact_orientation(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    curve: &NurbsCurve,
    offset: usize,
) -> Result<i8, GeometryError> {
    if curve.pole_count() < 2 || curve.degree() == 0 {
        return Err(error(offset, "extrusion profile closure is degenerate"));
    }
    if profile_off_plane(curve) {
        return Err(error(offset, "extrusion profile is not in the XY plane"));
    }
    let domain = nurbs_curve_parameter_domain(curve)
        .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints)
        .ok_or_else(|| error(offset, "extrusion profile parameter domain is invalid"))?;
    let degree = usize::try_from(curve.degree())
        .map_err(|_| error(offset, "extrusion profile degree is too large"))?;
    let basis_count = degree
        .checked_add(1)
        .ok_or_else(|| error(offset, "extrusion profile degree is too large"))?;
    let mut basis = ctx.alloc_filled(basis_count, 0.0, "Rhino extrusion profile basis")?;
    let start = evaluate_profile_point(ctx, curve, domain[0], offset, &mut basis)?;
    let end = evaluate_profile_point(ctx, curve, domain[1], offset, &mut basis)?;
    let sample_parameter = |start: f64, end: f64, fraction: f64, ordinary: f64| {
        if ordinary.is_finite() {
            Ok(ordinary)
        } else {
            cadmpeg_ir::scalar::interpolate(start, end, fraction)
                .map(cadmpeg_ir::scalar::FiniteReal::get)
                .ok_or_else(|| error(offset, "extrusion profile parameter domain is invalid"))
        }
    };
    if !source_periodic(curve) {
        if !points_coincident(start, end) {
            return Ok(0);
        }
        let span = domain[1] - domain[0];
        let one_third = evaluate_profile_point(
            ctx,
            curve,
            sample_parameter(domain[0], domain[1], 1.0 / 3.0, domain[0] + span / 3.0)?,
            offset,
            &mut basis,
        )?;
        let two_thirds = evaluate_profile_point(
            ctx,
            curve,
            sample_parameter(
                domain[0],
                domain[1],
                2.0 / 3.0,
                domain[0] + 2.0 * span / 3.0,
            )?,
            offset,
            &mut basis,
        )?;
        if points_coincident(start, one_third)
            || points_coincident(start, two_thirds)
            || points_coincident(end, one_third)
            || points_coincident(end, two_thirds)
        {
            return Ok(0);
        }
    }

    let span_count = curve
        .knots()
        .windows(2)
        .filter(|pair| pair[0] < pair[1] && pair[1] > domain[0] && pair[0] < domain[1])
        .count();
    if span_count == 0 {
        return Err(error(offset, "extrusion profile has no nonempty spans"));
    }
    let mut samples_per_span = degree;
    if samples_per_span <= 1 {
        samples_per_span = 1;
    } else if samples_per_span < 4 {
        samples_per_span = 4;
        while span_count.checked_mul(samples_per_span).ok_or_else(|| {
            error(
                offset,
                "extrusion profile orientation sample count overflow",
            )
        })? < 17
        {
            samples_per_span = samples_per_span.checked_mul(2).ok_or_else(|| {
                error(
                    offset,
                    "extrusion profile orientation sample count overflow",
                )
            })?;
        }
    }

    let mut previous = end;
    let mut twice_area = 0.0;
    for pair in curve.knots().windows(2) {
        let span_start = pair[0].max(domain[0]);
        let span_end = pair[1].min(domain[1]);
        if span_start >= span_end {
            continue;
        }
        for sample in 0..samples_per_span {
            let fraction = cadmpeg_core::convert::f64_from_index(sample)
                .ok_or_else(|| error(offset, "geometry index exceeds exact float range"))?
                / cadmpeg_core::convert::f64_from_index(samples_per_span)
                    .ok_or_else(|| error(offset, "geometry index exceeds exact float range"))?;
            let parameter = sample_parameter(
                span_start,
                span_end,
                fraction,
                span_start + fraction * (span_end - span_start),
            )?;
            let current = evaluate_profile_point(ctx, curve, parameter, offset, &mut basis)?;
            twice_area += (previous.x - current.x) * (previous.y + current.y);
            previous = current;
        }
    }
    let final_point = evaluate_profile_point(ctx, curve, domain[1], offset, &mut basis)?;
    twice_area += (previous.x - final_point.x) * (previous.y + final_point.y);
    if !twice_area.is_finite() {
        return Err(error(offset, "extrusion profile orientation is invalid"));
    }
    Ok(if twice_area > 0.0 {
        1
    } else if twice_area < 0.0 {
        -1
    } else {
        0
    })
}

fn source_periodic(curve: &NurbsCurve) -> bool {
    if !curve.periodic() || curve.degree() <= 1 {
        return false;
    }
    let Ok(degree) = usize::try_from(curve.degree()) else {
        return false;
    };
    let control_points = curve.pole_rows().raw_points();
    control_points.len() >= degree
        && control_points[..degree]
            .iter()
            .rev()
            .zip(control_points.iter().rev())
            .all(|(left, right)| points_coincident(*left, *right))
}

fn curve_start(
    ctx: &DecodeContext<'_>,
    curve: &NurbsCurve,
    offset: usize,
) -> Result<FinitePoint3, GeometryError> {
    let domain = nurbs_curve_parameter_domain(curve)
        .ok_or_else(|| error(offset, "extrusion profile parameter domain is invalid"))?;
    cadmpeg_ir::eval::decode::nurbs_curve_point_at(ctx, curve, domain.endpoints()[0])
        .map_err(|failure| profile_evaluation_error(failure, offset))
}

fn profile_evaluation_error(
    failure: cadmpeg_ir::eval::EvaluationFailure<Point3>,
    offset: usize,
) -> GeometryError {
    match failure {
        cadmpeg_ir::eval::EvaluationFailure::ResourceLimit(limit) => {
            GeometryError::Codec(limit.into())
        }
        cadmpeg_ir::eval::EvaluationFailure::NoValue
        | cadmpeg_ir::eval::EvaluationFailure::NonFinite(_)
        | cadmpeg_ir::eval::EvaluationFailure::WorkExhausted => {
            error(offset, "extrusion profile cannot be evaluated")
        }
    }
}

fn evaluate_profile_point(
    ctx: &DecodeContext<'_>,
    curve: &NurbsCurve,
    parameter: f64,
    offset: usize,
    basis: &mut [f64],
) -> Result<Point3, GeometryError> {
    nurbs_curve_point_at_with_basis(ctx, curve, parameter, basis)
        .map(cadmpeg_ir::scalar::FinitePoint3::get)
        .map_err(|failure| profile_evaluation_error(failure, offset))
}

fn require_profile_plane(curve: &NurbsCurve, offset: usize) -> Result<(), GeometryError> {
    if profile_off_plane(curve) {
        return Err(error(offset, "extrusion profile is not in the XY plane"));
    }
    Ok(())
}

fn profile_off_plane(curve: &NurbsCurve) -> bool {
    match curve.pole_rows() {
        NurbsPoles3::Polynomial { points } => points.iter().any(|point| point.get().z != 0.0),
        NurbsPoles3::Rational { points } => points.iter().any(|pole| pole.point.get().z != 0.0),
    }
}

fn transform_nurbs(
    curve: &NurbsCurve,
    frame: &ProfileFrame,
    offset: usize,
) -> Result<NurbsCurve, GeometryError> {
    let mut curve = curve.clone();
    curve.try_map_control_points(|_, point| {
        let transformed = transform_local(
            point.get(),
            frame.origin,
            frame.xaxis,
            frame.yaxis,
            frame.zaxis,
            frame.miter,
            offset,
        )?;
        FinitePoint3::new(transformed).ok_or_else(|| {
            GeometryError::malformed(offset, "control_points contains a non-finite point")
        })
    })?;
    Ok(curve)
}

fn transform_local(
    point: Point3,
    origin: Point3,
    xaxis: Vector3,
    yaxis: Vector3,
    zaxis: Vector3,
    miter: Option<UnitVector3>,
    offset: usize,
) -> Result<Point3, GeometryError> {
    if point.z != 0.0 {
        return Err(error(
            offset,
            "extrusion profile pole is outside the XY plane",
        ));
    }
    let local = mitered_local(Vector3::new(point.x, point.y, 0.0), miter, offset)?;
    Ok(origin.translated(local_to_world_vector(local, xaxis, yaxis, zaxis), 1.0))
}

fn cap_frame(
    xaxis: Vector3,
    yaxis: Vector3,
    zaxis: Vector3,
    miter: Option<UnitVector3>,
    offset: usize,
) -> Result<(UnitVector3, UnitVector3), GeometryError> {
    let local_x = mitered_local(Vector3::new(1.0, 0.0, 0.0), miter, offset)?;
    let local_y = mitered_local(Vector3::new(0.0, 1.0, 0.0), miter, offset)?;
    let world_x = local_to_world_vector(local_x, xaxis, yaxis, zaxis);
    let world_y = local_to_world_vector(local_y, xaxis, yaxis, zaxis);
    let u = normalize(world_x, offset, "extrusion cap U axis")?;
    let normal = normalize(world_x.cross(world_y), offset, "extrusion cap normal")?;
    Ok((u, normal))
}

fn cap_pcurve(
    curve: &NurbsCurve,
    origin: Point3,
    frame: (UnitVector3, UnitVector3),
    offset: usize,
) -> Result<CapPcurve, GeometryError> {
    let (u_axis, normal) = (Vector3::from(frame.0), Vector3::from(frame.1));
    let mut points = Vec::new();
    for index in 0..curve.pole_count() {
        let point = curve
            .pole_rows()
            .point_at(index)
            .ok_or_else(|| GeometryError::malformed(offset, "extrusion cap boundary has no pole"))?
            .get();
        if point.vector_from(origin).dot(normal).abs() > EPS_EXTRUSION_POSITION {
            return Err(error(offset, "extrusion cap boundary is not planar"));
        }
        let [u, v] = crate::surfaces::plane_parameters(point, origin, normal, u_axis);
        points.push(Point2::new(u, v));
    }
    let mut knots = Vec::new();
    knots.extend_from_slice(curve.knots());
    let weights = match curve.pole_rows() {
        NurbsPoles3::Polynomial { .. } => None,
        NurbsPoles3::Rational { points } => {
            let mut weights = Vec::new();
            weights.extend(points.iter().map(|pole| pole.weight.get()));
            Some(weights)
        }
    };
    Ok(CapPcurve {
        degree: curve.degree(),
        knots,
        control_points: points,
        weights,
        periodic: curve.periodic(),
    })
}

fn mitered_local(
    point: Vector3,
    normal: Option<UnitVector3>,
    offset: usize,
) -> Result<Vector3, GeometryError> {
    let Some(normal) = normal else {
        return Ok(point);
    };
    let normal: Vector3 = normal.into();
    if normal.x == 0.0 && normal.y == 0.0 {
        return Ok(point);
    }
    let direction = normalize(
        Vector3::new(-normal.y, normal.x, 0.0),
        offset,
        "extrusion miter rotation axis",
    )?;
    let axis: Vector3 = direction.into();
    let c = 1.0 - 1.0 / normal.z;
    let scaled = Vector3::new(
        (1.0 - c * axis.y * axis.y) * point.x + c * axis.x * axis.y * point.y,
        c * axis.x * axis.y * point.x + (1.0 - c * axis.x * axis.x) * point.y,
        point.z,
    );
    let angle = normal.x.portable_hypot(normal.y).portable_atan2(normal.z);
    Ok(Turn::new(direction, angle).vector(scaled))
}

fn read_mesh_cache(
    expand: crate::mesh::MeshExpand<'_>,
    data: &[u8],
    reader: &mut BoundedReader<'_>,
    format: ExtrusionFormat,
    mesh_budget: &mut crate::mesh::MeshBudget,
    warnings: &mut Diagnostics,
) -> Result<Vec<crate::mesh::DecodedMesh>, GeometryError> {
    let archive = format.archive;
    let cache = anonymous_chunk(reader, archive, "extrusion mesh cache")?;
    let mut cache_reader = BoundedReader::new(data, cache.body().start, cache.body().end)?;
    require_anonymous_version(&mut cache_reader, 1, 0, "extrusion mesh cache")?;
    let mut meshes = Vec::new();
    let mut cache_children = Vec::new();
    let mut index = 0_usize;
    loop {
        let parsed_item =
            (|| -> Result<Option<(usize, Option<crate::mesh::DecodedMesh>)>, GeometryError> {
                let marker_offset = cache_reader.position();
                match cache_reader.u8()? {
                    0 => return Ok(None),
                    1 => {}
                    _ => {
                        return Err(error(marker_offset, "invalid mesh-cache item marker"));
                    }
                }
                let item = anonymous_chunk(&mut cache_reader, archive, "mesh-cache item")?;
                cache_children.push(item.range());
                let mut item_reader = BoundedReader::new(data, item.body().start, item.body().end)?;
                require_anonymous_version(&mut item_reader, 1, 0, "mesh-cache item")?;
                item_reader.skip(16)?;
                let wrapper_start = item_reader.position();
                let wrapper = chunk_at(data, wrapper_start, item_reader.end(), archive, false)?;
                item_reader.advance_past(&wrapper)?;
                let id = crate::mesh::MeshId::ExtrusionCache(index);
                let mesh = cached_mesh(expand, data, &wrapper, format, id, mesh_budget, warnings)?;
                finish_anonymous_direct_chunk(
                    &mut cache_reader,
                    &item,
                    &item_reader,
                    std::slice::from_ref(&wrapper.range()),
                    "mesh-cache item",
                    warnings,
                )?;
                let next_index = index
                    .checked_add(1)
                    .ok_or_else(|| error(wrapper_start, "mesh-cache item count overflow"))?;
                Ok(Some((next_index, mesh)))
            })();
        match warnings.optional(
            parsed_item,
            crate::loss::RhinoLossCode::BrepMeshCacheDegraded,
            "extrusion mesh cache item dropped",
        )? {
            Some(Some((next_index, mesh))) => {
                meshes.extend(mesh);
                index = next_index;
            }
            Some(None) => break,
            None => {
                reader.advance_past(&cache)?;
                return Ok(meshes);
            }
        }
    }
    finish_anonymous_direct_chunk(
        reader,
        &cache,
        &cache_reader,
        &cache_children,
        "extrusion mesh cache",
        warnings,
    )?;
    Ok(meshes)
}

/// The mesh of one slot of a display mesh cache. A slot that does not read is
/// empty with a loss, and the slots after it stand.
fn cached_mesh(
    expand: crate::mesh::MeshExpand<'_>,
    data: &[u8],
    wrapper: &Chunk,
    format: ExtrusionFormat,
    id: crate::mesh::MeshId,
    mesh_budget: &mut crate::mesh::MeshBudget,
    warnings: &mut Diagnostics,
) -> Result<Option<crate::mesh::DecodedMesh>, GeometryError> {
    const LABEL: &str = "extrusion mesh cache slot";
    let slot = crate::brep::read_mesh_slot(data, wrapper, format.archive, LABEL, warnings)?;
    let Some(slot) = slot else {
        return Ok(None);
    };
    let parsed = crate::mesh::decode(
        expand,
        data,
        slot.mesh.class_data_range,
        format.archive,
        crate::mesh::MeshDecodeOptions {
            writer_version: format.writer_version,
            association: None,
            id,
            scale: format.scale,
            userdata: &slot.userdata,
        },
        mesh_budget,
    );
    warnings.optional(
        parsed,
        crate::loss::RhinoLossCode::BrepMeshCacheDegraded,
        format_args!("{LABEL} dropped"),
    )
}

fn read_v5_mesh_cache(
    expand: crate::mesh::MeshExpand<'_>,
    data: &[u8],
    format: ExtrusionFormat,
    userdata: &[UserdataDescriptor],
    mesh_budget: &mut crate::mesh::MeshBudget,
    warnings: &mut Diagnostics,
) -> Result<Vec<crate::mesh::DecodedMesh>, GeometryError> {
    if let Some(note) = crate::class_wrapper::repeated_userdata(
        userdata,
        ON_V5_EXTRUSION_DISPLAY_MESH_CACHE,
        UserdataSource::Any,
        "extrusion object",
        "first serialized record wins",
    ) {
        warnings.push_coded(
            crate::loss::RhinoLossCode::DuplicateRecordResolved,
            note.message,
        );
    }
    let Some(cache) = userdata_records(
        userdata,
        ON_V5_EXTRUSION_DISPLAY_MESH_CACHE,
        ON_V5_EXTRUSION_DISPLAY_MESH_CACHE,
        UserdataSource::Any,
    )
    .next() else {
        return Ok(Vec::new());
    };

    let mut offset = cache.payload_range.start;
    let mut meshes = Vec::new();
    for index in 0..3_usize {
        let parsed_wrapper = chunk_at(data, offset, cache.payload_range.end, format.archive, false);
        let Some(wrapper) = warnings.optional(
            parsed_wrapper,
            crate::loss::RhinoLossCode::BrepMeshCacheDegraded,
            "V5 extrusion mesh cache slot dropped",
        )?
        else {
            break;
        };
        if index < 2 {
            let id = crate::mesh::MeshId::V5ExtrusionCache(index);
            meshes.extend(cached_mesh(
                expand,
                data,
                &wrapper,
                format,
                id,
                mesh_budget,
                warnings,
            )?);
        }
        offset = wrapper.next_offset();
    }
    // `ON_V5ExtrusionDisplayMeshCache::Read` returns after its three
    // `ReadObject` calls. The enclosing anonymous-chunk end operation then
    // skips any later bounded suffix, so preserve that forward-compatible
    // boundary instead of rejecting the optional cache.
    Ok(meshes)
}

fn anonymous_chunk(
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    name: &str,
) -> Result<Chunk, GeometryError> {
    Ok(crate::chunks::anonymous_chunk(
        reader,
        archive,
        format!("expected anonymous {name} chunk"),
    )?)
}

fn require_anonymous_version(
    reader: &mut BoundedReader<'_>,
    major: i32,
    minor: i32,
    name: &str,
) -> Result<(), GeometryError> {
    let offset = reader.position();
    let actual_major = reader.i32()?;
    let actual_minor = reader.i32()?;
    if actual_major != major || actual_minor < minor {
        return Err(GeometryError::unsupported(
            offset,
            format!("unsupported {name} version"),
        ));
    }
    Ok(())
}

fn require_unit(value: Vector3, offset: usize, name: &str) -> Result<(), GeometryError> {
    let length = value.norm();
    if (length - 1.0).abs() <= UNIT_TOLERANCE {
        Ok(())
    } else {
        Err(error(offset, format!("{name} is not unit")))
    }
}

fn active_miter(present: bool, value: Vector3) -> Option<UnitVector3> {
    if !present {
        return None;
    }
    let unit = UnitVector3::normalized_nonzero(FiniteVector3::new(value)?)?;
    (Vector3::from(unit).z > MITER_Z_MINIMUM).then_some(unit)
}

fn normalize(value: Vector3, offset: usize, name: &str) -> Result<UnitVector3, GeometryError> {
    FiniteVector3::new(value)
        .and_then(UnitVector3::normalized_nonzero)
        .ok_or_else(|| error(offset, format!("{name} is invalid")))
}

fn local_to_world_vector(
    local: Vector3,
    xaxis: Vector3,
    yaxis: Vector3,
    zaxis: Vector3,
) -> Vector3 {
    Vector3::new(
        xaxis.x * local.x + yaxis.x * local.y + zaxis.x * local.z,
        xaxis.y * local.x + yaxis.y * local.y + zaxis.y * local.z,
        xaxis.z * local.x + yaxis.z * local.y + zaxis.z * local.z,
    )
}

#[cfg(test)]
pub(crate) mod tests {
    const EPS_MITER_DIRECTION: f64 = 1.0e-12;

    use super::{
        active_miter, cap_frame, exact_orientation, mitered_local, read_v5_mesh_cache,
        ExtrusionFormat, ANONYMOUS, ON_V5_EXTRUSION_DISPLAY_MESH_CACHE,
    };
    use crate::chunks::ArchiveVersion;
    use crate::class_wrapper::UserdataDescriptor;
    use crate::curves::COINCIDENCE_ABSOLUTE_TOLERANCE;
    use crate::decoded_curve::DecodedCurve;
    use crate::geometry_error::GeometryError;
    use crate::layout::anonymous_version_prefix as anon_ver;
    use crate::layout::long_chunk_header_wide as long_wide;
    use crate::layout::uuid_wire_form as uuid_wire;
    use crate::loss::Diagnostics;
    use crate::settings::MillimeterScale;
    use crate::test_support::class_userdata;
    use crate::test_support::test_dump::{
        crc_chunk, crc_chunk_excluding, long_chunk, push_f64, push_i32,
    };

    use cadmpeg_ir::geometry::{nurbs::NurbsCurve, CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::math::{Point3, Vector3};

    const CHUNKS: ArchiveVersion = ArchiveVersion::V5;

    fn decode(
        data: &[u8],
        range: std::ops::Range<usize>,
        archive: ArchiveVersion,
        writer_version: Option<i64>,
        scale: MillimeterScale,
        mesh_budget: &mut crate::mesh::MeshBudget,
    ) -> Result<super::DecodedExtrusion, GeometryError> {
        crate::decode::with_expand_bytes(data, |expand| {
            super::decode(
                expand,
                data,
                range,
                ExtrusionFormat {
                    archive,
                    writer_version,
                    scale,
                },
                &[],
                mesh_budget,
            )
        })
    }

    fn decode_v5_whole(
        bytes: &[u8],
        mesh_budget: &mut crate::mesh::MeshBudget,
    ) -> Result<super::DecodedExtrusion, GeometryError> {
        decode(
            bytes,
            0..bytes.len(),
            ArchiveVersion::V5,
            None,
            MillimeterScale::IDENTITY,
            mesh_budget,
        )
    }

    /// Reads `bytes` as the payload of one version 5 mesh cache userdata record.
    fn read_cache_userdata(bytes: &[u8]) -> Result<Vec<crate::mesh::DecodedMesh>, GeometryError> {
        let descriptor = UserdataDescriptor::Known(class_userdata(
            0..bytes.len(),
            ON_V5_EXTRUSION_DISPLAY_MESH_CACHE,
            ON_V5_EXTRUSION_DISPLAY_MESH_CACHE,
            None,
        ));
        crate::decode::with_expand_bytes(bytes, |expand| {
            read_v5_mesh_cache(
                expand,
                bytes,
                ExtrusionFormat {
                    archive: ArchiveVersion::V5,
                    writer_version: None,
                    scale: MillimeterScale::IDENTITY,
                },
                std::slice::from_ref(&descriptor),
                &mut crate::mesh::MeshBudget::new(),
                &mut Diagnostics::new(),
            )
        })
    }

    fn polyline_wrapper(clockwise: bool, closed: bool) -> Vec<u8> {
        let mut points = vec![
            [0.0, 0.0, 0.0],
            [2.0, 0.0, 0.0],
            [2.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ];
        if closed {
            points.push(points[0]);
        }
        if clockwise {
            points.reverse();
        }
        let point_count = points.len();
        let mut payload = vec![0x10];
        push_i32(
            &mut payload,
            i32::try_from(point_count).expect("fixture value fits i32"),
        );
        for point in points {
            for value in point {
                push_f64(&mut payload, value);
            }
        }
        push_i32(
            &mut payload,
            i32::try_from(point_count).expect("fixture value fits i32"),
        );
        for value in 0..point_count {
            push_f64(
                &mut payload,
                f64::from(u32::try_from(value).expect("required invariant")),
            );
        }
        push_i32(&mut payload, 2);
        let wire_uuid = [
            0xe6, 0xd4, 0xd7, 0x4e, 0x47, 0xe9, 0xd3, 0x11, 0xbf, 0xe5, 0x00, 0x10, 0x83, 0x01,
            0x22, 0xf0,
        ];
        let mut class_body = crc_chunk(CHUNKS, 0x0002_fffb, &wire_uuid);
        class_body.extend(crc_chunk(CHUNKS, 0x0002_fffc, &payload));
        class_body.extend(0x8002_7fff_u32.to_le_bytes());
        class_body.extend(0_i64.to_le_bytes());
        long_chunk(CHUNKS, 0x0002_7ffa, &class_body)
    }

    fn polycurve_wrapper() -> Vec<u8> {
        let children = [polyline_wrapper(false, true), polyline_wrapper(true, true)];
        let mut payload = vec![0x10];
        push_i32(&mut payload, 2);
        push_i32(&mut payload, 0);
        push_i32(&mut payload, 0);
        payload.extend([0_u8; 48]);
        push_i32(&mut payload, 3);
        for value in [0.0, 1.0, 2.0] {
            push_f64(&mut payload, value);
        }
        payload.extend(children.concat());
        let wire_uuid = [
            0xe0, 0xd4, 0xd7, 0x4e, 0x47, 0xe9, 0xd3, 0x11, 0xbf, 0xe5, 0x00, 0x10, 0x83, 0x01,
            0x22, 0xf0,
        ];
        let mut class_body = crc_chunk(CHUNKS, 0x0002_fffb, &wire_uuid);
        class_body.extend(crc_chunk(CHUNKS, 0x0002_fffc, &payload));
        class_body.extend(0x8002_7fff_u32.to_le_bytes());
        class_body.extend(0_i64.to_le_bytes());
        long_chunk(CHUNKS, 0x0002_7ffa, &class_body)
    }

    fn payload(minor: i32, caps: [bool; 2], cache: Option<Vec<u8>>) -> Vec<u8> {
        payload_with_profile(minor, caps, cache, polyline_wrapper(false, true))
    }

    pub(crate) fn payload_with_profile(
        minor: i32,
        caps: [bool; 2],
        cache: Option<Vec<u8>>,
        profile: Vec<u8>,
    ) -> Vec<u8> {
        payload_with_frame(minor, caps, cache, profile, &Frame::default())
    }

    pub(crate) fn capped_payload_with_up(up: [f64; 3]) -> Vec<u8> {
        capped_payload_with_frame(&Frame {
            up,
            ..Frame::default()
        })
    }

    pub(crate) fn capped_payload_with_frame(frame: &Frame) -> Vec<u8> {
        payload_with_frame(3, [true, true], None, polyline_wrapper(false, true), frame)
    }

    pub(crate) struct Frame {
        pub(crate) up: [f64; 3],
        pub(crate) end_miter: Option<[f64; 3]>,
        pub(crate) transposed: bool,
    }

    impl Default for Frame {
        fn default() -> Self {
            Self {
                up: [0.0, 1.0, 0.0],
                end_miter: None,
                transposed: false,
            }
        }
    }

    fn payload_with_frame(
        minor: i32,
        caps: [bool; 2],
        cache: Option<Vec<u8>>,
        profile: Vec<u8>,
        frame: &Frame,
    ) -> Vec<u8> {
        let mut body = Vec::new();
        push_i32(&mut body, 1);
        push_i32(&mut body, minor);
        let profile_range = body.len()..body.len() + profile.len();
        body.extend(profile);
        for value in [10.0, 20.0, 30.0, 10.0, 20.0, 40.0] {
            push_f64(&mut body, value);
        }
        for value in [0.25, 0.75] {
            push_f64(&mut body, value);
        }
        for value in frame.up {
            push_f64(&mut body, value);
        }
        body.extend([0, u8::from(frame.end_miter.is_some())]);
        for value in [[0.0; 3], frame.end_miter.unwrap_or_default()].concat() {
            push_f64(&mut body, value);
        }
        for value in [4.0, 9.0] {
            push_f64(&mut body, value);
        }
        body.push(u8::from(frame.transposed));
        if minor >= 1 {
            push_i32(&mut body, 1);
        }
        if minor >= 2 {
            body.push(u8::from(caps[0]));
            body.push(u8::from(caps[1]));
        }
        let mut children = vec![profile_range];
        if minor >= 3 {
            let cache = cache.unwrap_or_else(empty_mesh_cache);
            children.push(body.len()..body.len() + cache.len());
            body.extend(cache);
        }
        crc_chunk_excluding(CHUNKS, ANONYMOUS, &body, &children)
    }

    pub(crate) fn archive_payload(
        minor: i32,
        caps: [bool; 2],
        with_hole: bool,
        mesh_cache: bool,
    ) -> Vec<u8> {
        let profile = if with_hole {
            polycurve_wrapper()
        } else {
            polyline_wrapper(false, true)
        };
        let cache = (minor >= 3).then(|| {
            if mesh_cache {
                one_mesh_cache()
            } else {
                empty_mesh_cache()
            }
        });
        let profile_len = profile.len();
        let mut payload = payload_with_profile(minor, caps, cache, profile);
        if with_hole {
            let cap_bytes = usize::from(minor >= 2) * 2;
            let cache_bytes = if minor >= 3 {
                if mesh_cache {
                    one_mesh_cache().len()
                } else {
                    empty_mesh_cache().len()
                }
            } else {
                0
            };
            let count = payload.len() - 4 - cap_bytes - cache_bytes - 4;
            payload[count..count + 4].copy_from_slice(&2_i32.to_le_bytes());
            let body = &payload[12..payload.len() - 4];
            #[allow(clippy::single_range_in_vec_init)]
            let mut children = vec![8..8 + profile_len];
            if cache_bytes != 0 {
                children.push(body.len() - cache_bytes..body.len());
            }
            payload = crc_chunk_excluding(CHUNKS, ANONYMOUS, body, &children);
        }
        payload
    }

    fn empty_mesh_cache() -> Vec<u8> {
        let mut body = Vec::new();
        push_i32(&mut body, 1);
        push_i32(&mut body, 0);
        body.push(0);
        crc_chunk(CHUNKS, ANONYMOUS, &body)
    }

    fn one_mesh_wrapper() -> Vec<u8> {
        let mut mesh = vec![0x30];
        push_i32(&mut mesh, 1);
        push_i32(&mut mesh, 0);
        for _ in 0..8 {
            push_f64(&mut mesh, 0.0);
        }
        for _ in 0..2 {
            push_f64(&mut mesh, 1.0);
        }
        for _ in 0..16 {
            mesh.extend(0.0_f32.to_le_bytes());
        }
        push_i32(&mut mesh, 0);
        mesh.extend([0, 0, 0, 0, 0]);
        push_i32(&mut mesh, 1);
        let vertex = [0_u8; 12];
        mesh.extend((u32::try_from(vertex.len()).expect("fixture value fits u32")).to_le_bytes());
        mesh.extend(crc32fast::hash(&vertex).to_le_bytes());
        mesh.push(0);
        mesh.extend(vertex);
        for _ in 0..4 {
            mesh.extend(0_u32.to_le_bytes());
        }
        let mesh_uuid = [
            0xe4, 0xd4, 0xd7, 0x4e, 0x47, 0xe9, 0xd3, 0x11, 0xbf, 0xe5, 0x00, 0x10, 0x83, 0x01,
            0x22, 0xf0,
        ];
        let mut class_body = crc_chunk(CHUNKS, 0x0002_fffb, &mesh_uuid);
        class_body.extend(crc_chunk(CHUNKS, 0x0002_fffc, &mesh));
        class_body.extend(0x8002_7fff_u32.to_le_bytes());
        class_body.extend(0_i64.to_le_bytes());
        long_chunk(CHUNKS, 0x0002_7ffa, &class_body)
    }

    fn one_mesh_cache() -> Vec<u8> {
        let wrapper = one_mesh_wrapper();
        let wrapper_len = wrapper.len();
        let mut item = Vec::new();
        push_i32(&mut item, 1);
        push_i32(&mut item, 0);
        item.extend([7; uuid_wire::LEN]);
        item.extend(wrapper);
        let wrapper_range =
            anon_ver::LEN + uuid_wire::LEN..anon_ver::LEN + uuid_wire::LEN + wrapper_len;
        let item = crc_chunk_excluding(CHUNKS, ANONYMOUS, &item, &[wrapper_range]);
        let item_len = item.len();
        let mut cache = Vec::new();
        push_i32(&mut cache, 1);
        push_i32(&mut cache, 0);
        cache.push(1);
        cache.extend(item);
        cache.push(0);
        #[allow(clippy::single_range_in_vec_init)]
        let wrapped = crc_chunk_excluding(CHUNKS, ANONYMOUS, &cache, &[9..9 + item_len]);
        wrapped
    }

    fn null_object_wrapper() -> Vec<u8> {
        let uuid = crc_chunk(CHUNKS, 0x0002_fffb, &[0; 16]);
        long_chunk(CHUNKS, 0x0002_7ffa, &uuid)
    }

    fn decoded_polygon(clockwise: bool, closed: bool) -> DecodedCurve {
        let mut points = vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(2.0, 0.0, 0.0),
            Point3::new(2.0, 1.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
        ];
        if closed {
            points.push(points[0]);
        }
        if clockwise {
            points.reverse();
        }
        let count = points.len();
        DecodedCurve::leaf(
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                NurbsCurve::from_lanes(
                    1,
                    (0..count + 2)
                        .map(|value| {
                            cadmpeg_core::convert::f64_from_index(value)
                                .expect("fixture index is exactly representable")
                        })
                        .collect::<Vec<f64>>(),
                    points,
                    None,
                    false,
                )
                .expect("valid polygon curve"),
            )),
            Diagnostics::new(),
        )
    }

    fn decoded_quadratic_circle(clockwise: bool) -> DecodedCurve {
        let radius = 2.0;
        let mut points = vec![
            Point3::new(radius, 0.0, 0.0),
            Point3::new(radius, radius, 0.0),
            Point3::new(0.0, radius, 0.0),
            Point3::new(-radius, radius, 0.0),
            Point3::new(-radius, 0.0, 0.0),
            Point3::new(-radius, -radius, 0.0),
            Point3::new(0.0, -radius, 0.0),
            Point3::new(radius, -radius, 0.0),
            Point3::new(radius, COINCIDENCE_ABSOLUTE_TOLERANCE / 2.0, 0.0),
        ];
        let mut weights = vec![
            1.0,
            std::f64::consts::FRAC_1_SQRT_2,
            1.0,
            std::f64::consts::FRAC_1_SQRT_2,
            1.0,
            std::f64::consts::FRAC_1_SQRT_2,
            1.0,
            std::f64::consts::FRAC_1_SQRT_2,
            1.0,
        ];
        if clockwise {
            points.reverse();
            weights.reverse();
        }
        DecodedCurve::leaf(
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                NurbsCurve::from_lanes(
                    2,
                    vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0],
                    points,
                    Some(weights),
                    false,
                )
                .expect("valid circle curve"),
            )),
            Diagnostics::new(),
        )
    }

    #[test]
    fn anonymous_versions_1_0_through_1_3_apply_exact_gates_and_defaults() {
        for minor in 0..=3 {
            let bytes = payload(minor, [true, false], None);
            let decoded = decode_v5_whole(&bytes, &mut crate::mesh::MeshBudget::new())
                .expect("required invariant");
            assert_eq!(decoded.boundaries.len(), 1);
            assert_eq!(
                decoded.boundaries[0].lateral.v_knots().as_slice(),
                vec![0.0, 0.0, 1.0, 1.0]
            );
            assert_eq!(
                decoded.caps,
                if minor < 2 {
                    [true, true]
                } else {
                    [true, false]
                }
            );
            assert!(decoded.meshes.is_empty());
            assert!(decoded.warnings.is_empty());
        }
    }

    #[test]
    fn nil_profile_is_rejected_before_extrusion_transfer() {
        let bytes = payload_with_profile(2, [false, false], None, null_object_wrapper());
        let error = decode_v5_whole(&bytes, &mut crate::mesh::MeshBudget::new())
            .expect_err("nil profile wrapper");
        assert!(
            matches!(
                error,
                crate::geometry_error::GeometryError::Malformed(
                    crate::chunks::FramingError::Structural { ref message, .. }
                ) if message.contains("not a supported curve")
            ),
            "{error:?}"
        );
    }

    #[test]
    fn profile_frame_uses_trim_start_up_cross_path_and_scales_once() {
        let bytes = payload(2, [false, false], None);
        let decoded = decode(
            &bytes,
            0..bytes.len(),
            ArchiveVersion::V5,
            None,
            crate::test_support::millimeter_scale(25.4),
            &mut crate::mesh::MeshBudget::new(),
        )
        .expect("required invariant");
        assert_eq!(decoded.cap_origins[0], Point3::new(254.0, 508.0, 825.5));
        assert_eq!(decoded.cap_origins[1], Point3::new(254.0, 508.0, 952.5));
        let first = decoded.boundaries[0].start_nurbs.control_points()[1];
        assert_eq!(first, Point3::new(304.8, 508.0, 825.5));
        assert_eq!(decoded.direction, Some(Vector3::new(0.0, 0.0, 127.0)));
    }

    #[test]
    fn single_open_profile_is_exact_when_uncapped_and_rejected_when_capped() {
        let open = polyline_wrapper(false, false);
        let legacy = payload_with_profile(0, [false, false], None, open.clone());
        let decoded = decode_v5_whole(&legacy, &mut crate::mesh::MeshBudget::new())
            .expect("required invariant");
        assert_eq!(decoded.caps, [false, false]);
        assert_eq!(decoded.boundaries.len(), 1);
        let capped = payload_with_profile(2, [true, false], None, open);
        let error = decode_v5_whole(&capped, &mut crate::mesh::MeshBudget::new())
            .expect_err("capped open profile");
        assert!(
            matches!(
                error,
                crate::geometry_error::GeometryError::Malformed(
                    crate::chunks::FramingError::Structural { ref message, .. }
                ) if message.contains("requires closed profile")
            ),
            "{error:?}"
        );
    }

    fn decoded_orientation(
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        curve: &DecodedCurve,
        offset: usize,
    ) -> Result<i8, crate::geometry_error::GeometryError> {
        let curve = crate::nurbs_join::exact_nurbs(curve, offset)?.curve;
        exact_orientation(ctx, &curve, offset)
    }

    #[test]
    fn orientation_supports_polygon_rational_and_open_profiles() {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::default();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)
            .expect("test context input fits the default profile");
        assert_eq!(
            decoded_orientation(&ctx, &decoded_polygon(false, true), 0)
                .expect("required invariant"),
            1
        );
        assert_eq!(
            decoded_orientation(&ctx, &decoded_polygon(true, true), 0).expect("required invariant"),
            -1
        );
        assert_eq!(
            decoded_orientation(&ctx, &decoded_polygon(false, false), 0)
                .expect("required invariant"),
            0
        );
        assert_eq!(
            decoded_orientation(&ctx, &decoded_quadratic_circle(false), 0)
                .expect("required invariant"),
            1
        );
        assert_eq!(
            decoded_orientation(&ctx, &decoded_quadratic_circle(true), 0)
                .expect("required invariant"),
            -1
        );
        let mut off_plane = decoded_polygon(false, true);
        let crate::decoded_curve::DecodedCurve::Leaf {
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
            ..
        } = &mut off_plane
        else {
            panic!("unexpected branch")
        };
        curve
            .try_map_control_points(|index, point| {
                let mut point = point.get();
                if index == 1 {
                    point.z = 1.0;
                }
                cadmpeg_ir::scalar::FinitePoint3::new(point).ok_or_else(|| {
                    cadmpeg_ir::geometry::nurbs::NurbsError::Structure(
                        "control_points contains a non-finite point".into(),
                    )
                })
            })
            .expect("valid test curve edit");
        let error = decoded_orientation(&ctx, &off_plane, 0).expect_err("off-plane profile");
        assert!(
            matches!(
                error,
                crate::geometry_error::GeometryError::Malformed(
                    crate::chunks::FramingError::Structural { ref message, .. }
                ) if message.contains("not in the XY plane")
            ),
            "{error:?}"
        );
    }

    #[test]
    fn orientation_keeps_finite_samples_across_a_wide_profile_domain() {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::default();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)
            .expect("test context input fits the default profile");
        let mut profile = decoded_polygon(false, true);
        let DecodedCurve::Leaf {
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
            ..
        } = &mut profile
        else {
            panic!("polygon NURBS fixture");
        };
        curve
            .edit_knots(|knots| {
                knots.copy_from_slice(&[
                    -f64::MAX,
                    -f64::MAX,
                    -f64::MAX * 0.5,
                    0.0,
                    f64::MAX * 0.5,
                    f64::MAX,
                    f64::MAX,
                ]);
            })
            .expect("wide polygon knot interval");
        assert_eq!(
            decoded_orientation(&ctx, &profile, 0).expect("finite orientation"),
            1
        );
    }

    #[test]
    fn strict_flags_trim_domains_and_later_minor_versions_are_accepted() {
        let valid = payload(2, [false, false], None);
        let body_start = long_wide::LEN;
        let profile_len = polyline_wrapper(false, true).len();
        let common = body_start + anon_ver::LEN + profile_len;
        let trim_start = common + 48;
        let up_start = trim_start + 16;
        let miter_flags = up_start + 24;
        let path_domain = miter_flags + 2 + 48;
        let mut cases = Vec::new();
        let mut noncanonical_bool = valid.clone();
        noncanonical_bool[miter_flags] = 2;
        assert!(decode_v5_whole(&noncanonical_bool, &mut crate::mesh::MeshBudget::new()).is_ok());
        let mut bad_trim = valid.clone();
        bad_trim[trim_start..trim_start + 8].copy_from_slice(&(-0.1_f64).to_le_bytes());
        cases.push((bad_trim, "path trim"));
        let mut bad_domain = valid.clone();
        bad_domain[path_domain + 8..path_domain + 16].copy_from_slice(&4.0_f64.to_le_bytes());
        cases.push((bad_domain, "path domain"));
        for (bytes, cause) in cases {
            let error =
                decode_v5_whole(&bytes, &mut crate::mesh::MeshBudget::new()).expect_err(cause);
            assert!(
                matches!(
                    error,
                    crate::geometry_error::GeometryError::Malformed(
                        crate::chunks::FramingError::Structural { ref message, .. }
                    ) if message.contains(cause)
                ),
                "{cause}: {error:?}"
            );
        }
        let mut future = payload(3, [false, false], Some(one_mesh_cache()));
        future[body_start + anon_ver::MINOR..body_start + anon_ver::LEN]
            .copy_from_slice(&4_i32.to_le_bytes());
        assert!(decode_v5_whole(&future, &mut crate::mesh::MeshBudget::new()).is_ok());
    }

    #[test]
    fn optional_mesh_cache_over_document_budget_is_dropped() {
        let bytes = payload(3, [false, false], Some(one_mesh_cache()));
        let decoded = decode_v5_whole(&bytes, &mut crate::mesh::MeshBudget::with_limit(0))
            .expect("the extrusion survives without its optional cache");
        assert!(decoded.meshes.is_empty());
        assert!(decoded.warnings.messages().any(|message| message
            .contains("document mesh buffer budget exceeded (MAX_DOCUMENT_BUFFER_OUTPUT)")));
    }

    #[test]
    fn active_miter_unitizes_and_applies_only_above_the_z_threshold() {
        assert_eq!(
            active_miter(true, Vector3::new(0.0, 1.2, 1.6)).map(Vector3::from),
            Some(Vector3::new(0.0, 0.6, 0.8))
        );
        assert_eq!(active_miter(true, Vector3::new(1.0, 0.0, 0.01)), None);
        assert_eq!(active_miter(true, Vector3::new(0.0, 0.0, 0.0)), None);
        assert!(mitered_local(
            Vector3::new(1.0, 0.0, 0.0),
            active_miter(true, Vector3::new(0.0, 1.2, 1.6)),
            0
        )
        .is_ok());
        let plain = cap_frame(
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            None,
            0,
        )
        .expect("required invariant");
        let mitered = cap_frame(
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            active_miter(true, Vector3::new(0.0, 1.2, 1.6)),
            0,
        )
        .expect("required invariant");
        assert_eq!(Vector3::from(plain.1), Vector3::new(0.0, 0.0, 1.0));
        let mitered_normal: Vector3 = mitered.1.into();
        assert!((mitered_normal.y - 0.6).abs() < EPS_MITER_DIRECTION);
        assert!((mitered_normal.z - 0.8).abs() < EPS_MITER_DIRECTION);
    }

    #[test]
    fn malformed_mesh_cache_is_dropped_without_losing_analytic_geometry() {
        let malformed = crc_chunk(CHUNKS, ANONYMOUS, &[1, 0, 0, 0, 0, 0, 0, 0, 2]);
        let bytes = payload(3, [false, false], Some(malformed));
        let decoded = decode_v5_whole(&bytes, &mut crate::mesh::MeshBudget::new())
            .expect("required invariant");
        assert_eq!(decoded.boundaries.len(), 1);
        assert!(decoded.meshes.is_empty());
        assert_eq!(decoded.warnings.len(), 1);
    }

    #[test]
    fn valid_mesh_cache_item_reuses_bounded_mesh_decoder() {
        let bytes = payload(3, [false, false], Some(one_mesh_cache()));
        let decoded = decode_v5_whole(&bytes, &mut crate::mesh::MeshBudget::new())
            .expect("required invariant");
        assert_eq!(decoded.boundaries.len(), 1);
        assert_eq!(decoded.meshes.len(), 1);
        assert!(decoded.warnings.is_empty());
    }

    #[test]
    fn v5_mesh_cache_skips_a_bounded_suffix_after_three_slots() {
        let mut bytes = one_mesh_wrapper();
        bytes.extend(null_object_wrapper());
        bytes.extend(null_object_wrapper());
        bytes.extend([0xa5, 0x5a]);
        let result = read_cache_userdata(&bytes).expect("V5 mesh cache suffix");
        assert_eq!(result.len(), 1);
    }

    const SMALL_MITER_TILT: f64 = 1.0e-8;
    #[test]
    fn numerical_seventh_miter_preserves_a_shallow_plane_tilt() {
        let normal = super::active_miter(true, Vector3::new(SMALL_MITER_TILT, 0.0, 1.0)).unwrap();
        let point = super::mitered_local(Vector3::new(1.0e8, 0.0, 0.0), Some(normal), 0).unwrap();
        assert!((point.z + 1.0).abs() <= 8.0 * f64::EPSILON);
        assert!(Vector3::from(normal).dot(point).abs() <= 8.0 * f64::EPSILON);
    }

    #[test]
    fn an_up_vector_within_the_unit_tolerance_of_open_nurbs_is_accepted() {
        for up in [[0.0, 1.0 + 1.0e-9, 0.0], [0.0, 1.0, 1.0e-9]] {
            let bytes = capped_payload_with_up(up);
            decode_v5_whole(&bytes, &mut crate::mesh::MeshBudget::new())
                .unwrap_or_else(|error| panic!("{up:?}: {error}"));
        }
    }

    #[test]
    fn a_damaged_slot_of_a_mesh_cache_leaves_the_other_slot() {
        let mut damaged = one_mesh_wrapper();
        let version = damaged
            .windows(5)
            .position(|bytes| bytes == [0x30, 1, 0, 0, 0])
            .expect("mesh version");
        damaged[version] = 0x70;
        let good = one_mesh_wrapper();
        let item = |wrapper: &[u8]| {
            let mut item = Vec::new();
            push_i32(&mut item, 1);
            push_i32(&mut item, 0);
            item.extend([7; uuid_wire::LEN]);
            let start = item.len();
            item.extend(wrapper);
            let wrapped = start..item.len();
            crc_chunk_excluding(CHUNKS, ANONYMOUS, &item, std::slice::from_ref(&wrapped))
        };
        let mut cache = Vec::new();
        push_i32(&mut cache, 1);
        push_i32(&mut cache, 0);
        let mut items = Vec::new();
        for wrapper in [&damaged, &good] {
            cache.push(1);
            let start = cache.len();
            cache.extend(item(wrapper));
            items.push(start..cache.len());
        }
        cache.push(0);
        let cache = crc_chunk_excluding(CHUNKS, ANONYMOUS, &cache, &items);
        let current = payload(3, [false, false], Some(cache));
        let decoded = decode_v5_whole(&current, &mut crate::mesh::MeshBudget::new())
            .expect("the extrusion survives a damaged mesh slot");
        assert_eq!(decoded.meshes.len(), 1);
        assert!(decoded.warnings.iter().any(|warning| {
            warning.code == Some(crate::loss::RhinoLossCode::BrepMeshCacheDegraded)
        }));

        let slots = [damaged, good, null_object_wrapper()].concat();
        let meshes = read_cache_userdata(&slots).expect("the V5 cache survives a damaged slot");
        assert_eq!(meshes.len(), 1);
    }

    #[test]
    fn mesh_cache_framing_error_on_second_slot_keeps_first_slot() {
        let good = one_mesh_wrapper();
        let item = |wrapper: &[u8]| {
            let mut item = Vec::new();
            push_i32(&mut item, 1);
            push_i32(&mut item, 0);
            item.extend([7; uuid_wire::LEN]);
            let start = item.len();
            item.extend(wrapper);
            let wrapped = start..item.len();
            crc_chunk_excluding(CHUNKS, ANONYMOUS, &item, std::slice::from_ref(&wrapped))
        };
        let mut cache = Vec::new();
        push_i32(&mut cache, 1);
        push_i32(&mut cache, 0);
        let mut items = Vec::new();
        cache.push(1);
        let first_start = cache.len();
        cache.extend(item(&good));
        items.push(first_start..cache.len());
        // Invalid marker in slot 2 causes a framing error after slot 1 decoded cleanly.
        cache.push(9);
        let cache = crc_chunk_excluding(CHUNKS, ANONYMOUS, &cache, &items);
        let current = payload(3, [false, false], Some(cache));
        let decoded = decode_v5_whole(&current, &mut crate::mesh::MeshBudget::new())
            .expect("the extrusion survives a framing error in slot 2");
        assert_eq!(
            decoded.meshes.len(),
            1,
            "expected valid slot 1 mesh to survive framing error in slot 2"
        );
        assert!(
            decoded.warnings.iter().any(|warning| {
                warning.code == Some(crate::loss::RhinoLossCode::BrepMeshCacheDegraded)
            }),
            "{:?}",
            decoded.warnings
        );
    }

    #[test]
    fn polycurve_extrusion_keeps_child_curve_warnings() {
        let mut child = polyline_wrapper(false, true);
        let child_uuid = [
            0xe6, 0xd4, 0xd7, 0x4e, 0x47, 0xe9, 0xd3, 0x11, 0xbf, 0xe5, 0x00, 0x10, 0x83, 0x01,
            0x22, 0xf0,
        ];
        let pos = child
            .windows(child_uuid.len())
            .position(|window| window == child_uuid)
            .expect("child polyline class UUID");
        child[pos + child_uuid.len()] ^= 1;

        let mut payload = vec![0x10];
        push_i32(&mut payload, 1);
        push_i32(&mut payload, 0);
        push_i32(&mut payload, 0);
        payload.extend([0_u8; 48]);
        push_i32(&mut payload, 2);
        for value in [0.0, 1.0] {
            push_f64(&mut payload, value);
        }
        payload.extend(child);
        let poly_uuid = [
            0xe0, 0xd4, 0xd7, 0x4e, 0x47, 0xe9, 0xd3, 0x11, 0xbf, 0xe5, 0x00, 0x10, 0x83, 0x01,
            0x22, 0xf0,
        ];
        let mut class_body = crc_chunk(CHUNKS, 0x0002_fffb, &poly_uuid);
        class_body.extend(crc_chunk(CHUNKS, 0x0002_fffc, &payload));
        class_body.extend(0x8002_7fff_u32.to_le_bytes());
        class_body.extend(0_i64.to_le_bytes());
        let poly_wrapper = long_chunk(CHUNKS, 0x0002_7ffa, &class_body);

        let bytes = payload_with_profile(3, [false, false], None, poly_wrapper);
        let decoded = decode_v5_whole(&bytes, &mut crate::mesh::MeshBudget::new())
            .expect("polycurve extrusion decodes");
        assert!(
            decoded.boundaries[0]
                .start_curve
                .warnings()
                .iter()
                .any(|w| w.code == Some(crate::loss::RhinoLossCode::IntegrityFailure)),
            "expected child wrapper CRC warning to be preserved: {:?}",
            decoded.boundaries[0].start_curve.warnings()
        );
    }
}
