// SPDX-License-Identifier: Apache-2.0
//! Standard carrier curves, pcurves, and analytic geometry.

use cadmpeg_core::decode::u64_from_index;
use cadmpeg_ir::document::procedural::ProceduralAdmission;
use cadmpeg_ir::eval::arc_chart::ArcChart;

pub(super) mod arc_bounds;
pub(super) mod cylindrical_arcs;
pub(super) mod display_samples;
pub(super) mod sphere_lunes;

use super::{
    annotate, cgm_source, circle_parameter_range_from_surface_branch, face_surface, ordered_range,
    point_on_nurbs_surface, rational_pcurve_arc, standard_id,
    standard_native_support_endpoint_pair, unit_vector, unwrap_angle, AnnotationBuilder, Body,
    BodyId, BodyKind, CadIr, CodecError, Curve, CurveGeometry, CurveId, DecodeContext,
    DirectedParameterRange, Exactness, FamilyEntityAdmission, FinitePoint3, FiniteVector3, HashMap,
    IntcurveSupportContext, IntcurveSupportSide, NurbsCurve, OrthonormalFrame3, PcurveGeometry,
    Point, Point2, Point3, PositiveLength, ProceduralCurve, ProceduralCurveDefinition,
    ProceduralCurveId, ProceduralSurface, ProceduralSurfaceId, Region, RegionId, Shell, ShellId,
    SolvedCurveGeometry, SolvedSurfaceGeometry, StandardEdgeSupport, SupportPcurve, Surface,
    SurfaceGeometry, SurfaceId, UnitVector3, UnknownId, Vector3, ANALYTIC_CURVE_ENDPOINT_TOLERANCE,
    CYLINDER_CYLINDER_CONIC_TOLERANCE, CYLINDER_PLANE_CONIC_TOLERANCE,
    EPS_STANDARD_DECODE_COARSE_GEOMETRY, EPS_STANDARD_DECODE_GEOMETRY,
    SPHERE_CENTER_COINCIDENCE_TOLERANCE, SPHERE_SECTION_ENDPOINT_TOLERANCE,
    STANDARD_FACE_BOUNDS_TOLERANCE, SUPPORT_AGREEMENT_TOLERANCE,
};

const EDGE_ENDPOINT_EVALUATION_RESOLUTION: f64 = 5.684_341_886_080_802e-14;

fn endpoint_magnitude(points: &[Point3]) -> f64 {
    points
        .iter()
        .flat_map(|point| [point.x.abs(), point.y.abs(), point.z.abs()])
        .fold(0.0, f64::max)
}

fn measured_curve_end(
    ctx: &DecodeContext<'_>,
    geometry: &CurveGeometry,
    parameter: f64,
) -> Result<Option<Point3>, CodecError> {
    match cadmpeg_ir::eval::decode::outer_refusal(cadmpeg_ir::eval::decode::curve_point(
        ctx, geometry, parameter,
    ))? {
        Ok(point) => Ok(Some(point.get())),
        Err(failure) => Ok(failure.non_finite()?),
    }
}

/// The largest vertex miss that an edge states as its tolerance.
const EDGE_TOLERANCE_LIMIT_MM: f64 = 0.1;

/// The ranged edges whose curve ends miss their vertices, and by how much.
fn edge_curve_misses(ctx: &DecodeContext<'_>, ir: &CadIr) -> Result<Vec<(usize, f64)>, CodecError> {
    let mut misses = Vec::new();
    let mut vertex_by_id: HashMap<_, _, cadmpeg_ir::index::FastBuildHasher> =
        HashMap::with_capacity_and_hasher(
            ir.geometry.vertices.len(),
            cadmpeg_ir::index::FastBuildHasher::default(),
        );
    for vertex in &ir.geometry.vertices {
        vertex_by_id.entry(&vertex.id).or_insert(vertex);
    }
    let mut point_by_id: HashMap<_, _, cadmpeg_ir::index::FastBuildHasher> =
        HashMap::with_capacity_and_hasher(
            ir.geometry.points.len(),
            cadmpeg_ir::index::FastBuildHasher::default(),
        );
    for point in &ir.geometry.points {
        point_by_id.entry(&point.id).or_insert(point);
    }
    let mut curve_by_id: HashMap<_, _, cadmpeg_ir::index::FastBuildHasher> =
        HashMap::with_capacity_and_hasher(
            ir.geometry.curves.len(),
            cadmpeg_ir::index::FastBuildHasher::default(),
        );
    for curve in &ir.geometry.curves {
        curve_by_id.entry(&curve.id).or_insert(curve);
    }
    let mut procedure_by_id: HashMap<_, _, cadmpeg_ir::index::FastBuildHasher> =
        HashMap::with_capacity_and_hasher(
            ir.geometry.procedural_curves.len(),
            cadmpeg_ir::index::FastBuildHasher::default(),
        );
    for procedure in &ir.geometry.procedural_curves {
        procedure_by_id.entry(&procedure.id).or_insert(procedure);
    }
    for (index, edge) in ir.geometry.edges.iter().enumerate() {
        let (Some(curve_id), Some(ends), Some(range)) =
            (edge.curve(), edge.ends.as_ref(), edge.param_range())
        else {
            continue;
        };
        let Some(start_vertex) = vertex_by_id.get(&ends.start) else {
            continue;
        };
        let Some(end_vertex) = vertex_by_id.get(&ends.end) else {
            continue;
        };
        let Some(start_point) = point_by_id.get(&start_vertex.point) else {
            continue;
        };
        let Some(end_point) = point_by_id.get(&end_vertex.point) else {
            continue;
        };
        let start = start_point.position().get();
        let end = end_point.position().get();
        let start_tol = start_vertex.tolerance.map(PositiveLength::get);
        let end_tol = end_vertex.tolerance.map(PositiveLength::get);
        let Some(curve) = curve_by_id.get(curve_id) else {
            continue;
        };
        let [start_t, end_t] = range.get();
        let (Some(at_start), Some(at_end)) = (
            measured_curve_end(ctx, &curve.geometry, start_t)?,
            measured_curve_end(ctx, &curve.geometry, end_t)?,
        ) else {
            continue;
        };
        let linear = ir.tolerances.linear;
        let edge_tol = edge.tolerance.map(PositiveLength::get);
        let fit = match &curve.geometry {
            CurveGeometry::Procedural { construction, .. } => procedure_by_id
                .get(construction)
                .and_then(|procedure| procedure.cache_fit_tolerance())
                .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get),
            CurveGeometry::Solved(_) => None,
        };
        let in_force = [edge_tol, start_tol, end_tol]
            .into_iter()
            .flatten()
            .fold(linear.get(), f64::max);
        let magnitude = endpoint_magnitude(&[at_start, at_end, start, end]);
        let coincidence =
            in_force + fit.unwrap_or(0.0) + EDGE_ENDPOINT_EVALUATION_RESOLUTION * magnitude;
        let bound = coincidence.max(cadmpeg_ir::units::binding_allowance(
            linear,
            &[edge_tol, start_tol, end_tol, fit],
        ));
        let miss = at_start.distance(start).max(at_end.distance(end));
        if !miss.is_finite() || miss > bound {
            misses.push((index, miss));
        }
    }
    Ok(misses)
}

/// Keeps the edges whose curve misses a stored vertex.
///
/// Such an edge states a small miss as its tolerance. With a larger miss it
/// keeps the curve without a parameter range.
pub(super) fn state_edge_curve_misses<Storage: cadmpeg_ir::annotations::AnnotationStorage>(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<Storage>,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<(), CodecError> {
    let misses = edge_curve_misses(ctx, ir)?;
    if misses.is_empty() {
        return Ok(());
    }
    let mut widened = 0;
    let mut largest = 0.0_f64;
    for &(index, miss) in &misses {
        let edge = &mut ir.geometry.edges[index];
        largest = largest.max(miss);
        let tolerance = PositiveLength::new(miss).filter(|_| miss <= EDGE_TOLERANCE_LIMIT_MM);
        if tolerance.is_some() {
            edge.tolerance = tolerance;
            annotations.derived(&edge.id, "tolerance")?;
            widened += 1;
        } else {
            edge.carrier = cadmpeg_ir::topology::EdgeCarrier::new(edge.curve().cloned(), None)
                .map_err(CodecError::malformed)?;
            annotations.field_exactness(&edge.id, "carrier.param_range", Exactness::ByteExact)?;
        }
    }
    refusal.push_edge_curve_misses_vertex(widened, misses.len() - widened, largest);
    Ok(())
}

pub(super) fn attach_free_vertices(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    admission: &mut FamilyEntityAdmission<'_, '_>,
) -> Result<(), cadmpeg_core::CodecError> {
    if ir.geometry.vertices.is_empty() {
        return Ok(());
    }
    let body_id = BodyId::compose(
        &cadmpeg_ir::identity_namespace!("catia", "standard", "body"),
        cadmpeg_ir::identity_key!("unbound-points"),
    );
    let region_id = RegionId::compose(
        &cadmpeg_ir::identity_namespace!("catia", "standard", "region"),
        cadmpeg_ir::identity_key!("unbound-points"),
    );
    let shell_id = ShellId::compose(
        &cadmpeg_ir::identity_namespace!("catia", "standard", "shell"),
        cadmpeg_ir::identity_key!("unbound-points"),
    );
    admission.charge()?;
    let mut free_vertices = Vec::new();
    for vertex in &ir.geometry.vertices {
        let id = vertex.id.clone();
        free_vertices.push(id);
    }
    if free_vertices.is_empty() {
        return Err(cadmpeg_core::CodecError::malformed(
            cadmpeg_ir::members::BodySelectionError::Empty,
        ));
    }
    let shell = Shell::with_members(
        shell_id.clone(),
        region_id.clone(),
        Vec::new(),
        free_vertices,
    );
    for key in [
        cadmpeg_ir::annotations::AnnotationKey::from(&body_id),
        cadmpeg_ir::annotations::AnnotationKey::from(&region_id),
        cadmpeg_ir::annotations::AnnotationKey::from(&shell_id),
    ] {
        annotate(
            annotations,
            &key,
            "MainDataStream+SurfacicReps",
            None,
            "unbound_point_owner",
            Exactness::Inferred,
        )?;
    }
    admission.charge()?;
    let body_id_copy = body_id.clone();
    ir.geometry.bodies.push(Body {
        id: body_id_copy,
        kind: BodyKind::Wire,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    admission.charge()?;
    let region_shells = vec![shell_id];
    ir.geometry
        .regions
        .push(Region::new(region_id, body_id, region_shells));
    ir.geometry.shells.push(shell);
    Ok(())
}

/// Count the circular and elliptic edges that hold no interval between two
/// distinct endpoints.
pub(super) fn unresolved_conic_branches(ir: &CadIr) -> u64 {
    let conics = ir
        .geometry
        .curves
        .iter()
        .filter(|curve| {
            matches!(
                &curve.geometry,
                CurveGeometry::Solved(
                    SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_)
                ) | CurveGeometry::Procedural {
                    cache: Some(SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_)),
                    ..
                }
            )
        })
        .map(|curve| &curve.id)
        .collect::<std::collections::HashSet<_>>();
    let edges = ir
        .geometry
        .edges
        .iter()
        .filter(|edge| {
            edge.param_range().is_none()
                && edge.curve().is_some_and(|curve| conics.contains(curve))
                && edge
                    .ends
                    .as_ref()
                    .is_some_and(|ends| ends.start != ends.end)
        })
        .count();
    u64_from_index(edges)
}

pub(super) fn standard_pcurve_geometry(
    ctx: &DecodeContext<'_>,
    surface: &SurfaceGeometry,
    support: &crate::families::standard::records::StandardCurveSupport,
    (start, end): (Point3, Point3),
    witness: Option<FinitePoint3>,
    edge_curve: Option<&CurveGeometry>,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<(PcurveGeometry, [f64; 2])>, cadmpeg_core::CodecError> {
    if matches!(
        edge_curve,
        Some(CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. }))
    ) {
        return Ok(None);
    }
    let Some(start_uv) = analytic_surface_uv(surface, start) else {
        return Ok(None);
    };
    let Some(end_uv) = analytic_surface_uv(surface, end) else {
        return Ok(None);
    };
    if !point_on_surface(ctx, start, surface)? || !point_on_surface(ctx, end, surface)? {
        return Ok(None);
    }
    let mut uv = [start_uv, end_uv];
    if let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone_surface)) = surface {
        let origin = cone_surface.origin().get();
        let axis = cone_surface.frame().axis().as_raw();
        let radius = cone_surface.radius().get();
        let half_angle = cone_surface.half_angle().get();
        let tangent = half_angle.tan();
        if tangent.is_finite() && tangent != 0.0 {
            let apex_offset = -radius / tangent;
            if apex_offset.is_finite() {
                let apex = Point3::new(
                    origin.x + apex_offset * axis.x,
                    origin.y + apex_offset * axis.y,
                    origin.z + apex_offset * axis.z,
                );
                if start.distance_squared(apex) <= EPS_STANDARD_DECODE_COARSE_GEOMETRY {
                    uv[0].u = uv[1].u;
                }
                if end.distance_squared(apex) <= EPS_STANDARD_DECODE_COARSE_GEOMETRY {
                    uv[1].u = uv[0].u;
                }
            }
        }
    }
    if let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere_surface)) = surface {
        snap_sphere_pole_azimuths(sphere_surface, start, end, &mut uv);
    }
    let reference_uv = uv[0];
    unwrap_standard_uv(surface, &mut uv[1], reference_uv);

    if let (
        crate::families::standard::records::StandardCurveGeometry::Circle { center, radius },
        Some(witness),
    ) = (&support.geometry, witness)
    {
        if let Some(end) = witnessed_surface_circle_end(
            ctx,
            surface,
            center.get(),
            radius.get(),
            uv,
            witness.get(),
        )? {
            uv[1] = end;
        }
    }

    if let (
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)),
        crate::families::standard::records::StandardCurveGeometry::Circle { center, radius },
    ) = (surface, &support.geometry)
    {
        const CIRCLE_TOLERANCE: f64 = 2e-3;

        let center = center.get();
        let radius = radius.get();
        let normal = plane_surface.frame().axis().as_raw();
        let contained_carrier = point_on_surface(ctx, center, surface)?
            && (start.distance(center) - radius).abs() <= CIRCLE_TOLERANCE
            && (end.distance(center) - radius).abs() <= CIRCLE_TOLERANCE
            && edge_curve.is_none_or(|curve| {
                matches!(curve, CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve))
                                if {
                                    let axis = circle_curve.frame().axis().as_raw();
                let curve_radius = circle_curve.radius().get();
                                    axis.cross(*normal).norm() <= CIRCLE_TOLERANCE
                                    && (curve_radius - radius).abs() <= CIRCLE_TOLERANCE
                                })
            });
        if !contained_carrier {
            return Ok(None);
        }
        let Some(center_uv) = analytic_surface_uv(surface, center) else {
            return Ok(None);
        };
        let (range, reversed) = if start == end {
            let angle = (uv[0].v - center_uv.v).atan2(uv[0].u - center_uv.u);
            ([angle, angle + std::f64::consts::TAU], false)
        } else {
            let range = uv.map(|point| (point.v - center_uv.v).atan2(point.u - center_uv.u));
            let short_end = unwrap_angle(range[1], range[0]);
            let end = witness
                .and_then(|point| analytic_surface_uv(surface, point.get()))
                .and_then(|point| {
                    let angle = (point.v - center_uv.v).atan2(point.u - center_uv.u);
                    witness_arc_end(range[0], short_end, angle)
                })
                .unwrap_or(short_end);
            (
                ordered_range([range[0], end]),
                witness.is_some() && end < range[0],
            )
        };
        let Some(mut geometry) = rational_pcurve_arc(
            [center_uv.u, center_uv.v],
            radius,
            range,
            refusal,
            "standard arc pcurve derived from its support",
        ) else {
            return Ok(None);
        };
        if reversed {
            let Some(reoriented) = crate::nurbs::reverse_pcurve_geometry(
                &geometry,
                range,
                refusal,
                "standard arc pcurve derived from its support",
            ) else {
                return Ok(None);
            };
            geometry = reoriented;
        }
        return Ok(Some((geometry, range)));
    }

    let direction = Point2::new(uv[1].u - uv[0].u, uv[1].v - uv[0].v);
    let midpoint_uv = Point2::new(uv[0].u + 0.5 * direction.u, uv[0].v + 0.5 * direction.v);
    let Some(midpoint) =
        cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::surface_point(ctx, surface, midpoint_uv.u, midpoint_uv.v),
        )?)?
    else {
        return Ok(None);
    };
    if let (
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(_)),
        Some(CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle))),
    ) = (surface, edge_curve)
    {
        let normal = *circle.frame().axis().as_raw();
        let offset = midpoint.vector_from(circle.center().get());
        if normal.dot(offset).abs() > SUPPORT_AGREEMENT_TOLERANCE {
            refusal.push_pcurve_circle_plane_mismatch(support.pos);
            return Ok(None);
        }
    }
    let on_curve = match &support.geometry {
        crate::families::standard::records::StandardCurveGeometry::Line => {
            let chord = end.vector_from(start);
            let offset = midpoint.vector_from(start);
            let Some(chord) = FiniteVector3::new(chord) else {
                return Ok(None);
            };
            let Some(direction) = chord.unit_nonzero() else {
                return Ok(None);
            };
            direction.cross(offset).norm() <= STANDARD_FACE_BOUNDS_TOLERANCE
        }
        crate::families::standard::records::StandardCurveGeometry::Circle { center, radius } => {
            (midpoint.distance_squared(center.get()).sqrt() - radius.get()).abs() <= 2e-3
        }
        crate::families::standard::records::StandardCurveGeometry::Bspline => match edge_curve {
            Some(CurveGeometry::Solved(SolvedCurveGeometry::Line(line_curve))) => {
                let origin = line_curve.origin().get();
                let direction = *line_curve.direction().as_raw();
                let offset = midpoint.vector_from(origin);
                direction.cross(offset).norm() <= STANDARD_FACE_BOUNDS_TOLERANCE
            }
            _ => false,
        },
    };
    let Ok(line) = cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(uv[0], direction) else {
        return Ok(None);
    };
    Ok(on_curve.then_some((PcurveGeometry::Line(line), [0.0, 1.0])))
}

pub(super) fn witness_arc_end(start: f64, short_end: f64, witness: f64) -> Option<f64> {
    let delta = short_end - start;
    if delta == 0.0 {
        return None;
    }
    let long_end = short_end - delta.signum() * std::f64::consts::TAU;
    let contains = |end: f64| {
        (-2..=2).any(|turn| {
            let witness = witness + f64::from(turn) * std::f64::consts::TAU;
            witness > start.min(end) && witness < start.max(end)
        })
    };
    match (contains(short_end), contains(long_end)) {
        (true, false) => Some(short_end),
        (false, true) => Some(long_end),
        _ => None,
    }
}

pub(super) fn witnessed_surface_circle_end(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    surface: &SurfaceGeometry,
    center: Point3,
    radius: f64,
    uv: [Point2; 2],
    witness: Point3,
) -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
    let Some(witness_uv) = analytic_surface_uv(surface, witness) else {
        return Ok(None);
    };
    let lanes: &[usize] = match surface {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(_)) => &[0],
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(_)) => &[0],
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(_)) => &[0],
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(_)) => &[0, 1],
        _ => return Ok(None),
    };
    let mut selected_candidate = None;
    for lane in lanes {
        let mut candidate = uv[1];
        let (start, short_end, witness) = if *lane == 0 {
            (uv[0].u, uv[1].u, witness_uv.u)
        } else {
            (uv[0].v, uv[1].v, witness_uv.v)
        };
        let Some(selected) = witness_arc_end(start, short_end, witness) else {
            continue;
        };
        if *lane == 0 {
            candidate.u = selected;
        } else {
            candidate.v = selected;
        }
        let Some(midpoint) = cadmpeg_ir::eval::finite_or_refusal(
            cadmpeg_ir::eval::decode::outer_refusal(cadmpeg_ir::eval::decode::surface_point(
                ctx,
                surface,
                0.5 * (uv[0].u + candidate.u),
                0.5 * (uv[0].v + candidate.v),
            ))?,
        )?
        else {
            continue;
        };
        if (midpoint.distance_squared(center).sqrt() - radius).abs() <= 2e-3 {
            if selected_candidate.is_some() {
                return Ok(None);
            }
            selected_candidate = Some(candidate);
        }
    }
    Ok(selected_candidate)
}

pub(super) fn analytic_surface_uv(surface: &SurfaceGeometry, point: Point3) -> Option<Point2> {
    match surface {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)) => {
            let origin = plane_surface.origin().get();
            let normal = plane_surface.frame().axis().as_raw();
            let u_axis = plane_surface.frame().reference().as_raw();
            let offset = point.vector_from(origin);
            let v_axis = (*normal).cross(*u_axis);
            Some(Point2::new(offset.dot(*u_axis), offset.dot(v_axis)))
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) => {
            let origin = cylinder_surface.origin().get();
            let axis = cylinder_surface.frame().axis().as_raw();
            let ref_direction = cylinder_surface.frame().reference().as_raw();
            let offset = point.vector_from(origin);
            let tangent = (*axis).cross(*ref_direction);
            Some(Point2::new(
                offset.dot(tangent).atan2(offset.dot(*ref_direction)),
                offset.dot(*axis),
            ))
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone_surface)) => {
            let origin = cone_surface.origin().get();
            let axis = cone_surface.frame().axis().as_raw();
            let ref_direction = cone_surface.frame().reference().as_raw();
            let ratio = cone_surface.ratio().get();
            let offset = point.vector_from(origin);
            let tangent = (*axis).cross(*ref_direction);
            Some(Point2::new(
                (offset.dot(tangent) / ratio).atan2(offset.dot(*ref_direction)),
                offset.dot(*axis),
            ))
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere_surface)) => {
            let center = sphere_surface.center().get();
            let axis = sphere_surface.frame().axis().as_raw();
            let ref_direction = sphere_surface.frame().reference().as_raw();
            let radius = sphere_surface.radius().get();
            let offset = point.vector_from(center);
            let tangent = (*axis).cross(*ref_direction);
            Some(Point2::new(
                offset.dot(tangent).atan2(offset.dot(*ref_direction)),
                (offset.dot(*axis) / radius).clamp(-1.0, 1.0).asin(),
            ))
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus_surface)) => {
            let center = torus_surface.center().get();
            let axis = torus_surface.frame().axis().as_raw();
            let ref_direction = torus_surface.frame().reference().as_raw();
            let major_radius = torus_surface.major_radius().get();
            let offset = point.vector_from(center);
            let tangent = (*axis).cross(*ref_direction);
            let u = offset.dot(tangent).atan2(offset.dot(*ref_direction));
            let radial = Vector3::new(
                u.cos() * ref_direction.x + u.sin() * tangent.x,
                u.cos() * ref_direction.y + u.sin() * tangent.y,
                u.cos() * ref_direction.z + u.sin() * tangent.z,
            );
            Some(Point2::new(
                u,
                offset.dot(*axis).atan2(offset.dot(radial) - major_radius),
            ))
        }
        _ => None,
    }
}

pub(super) fn unwrap_standard_uv(surface: &SurfaceGeometry, value: &mut Point2, reference: Point2) {
    match surface {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(_)) => {
            value.u = unwrap_angle(value.u, reference.u);
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(_)) => {
            value.u = unwrap_angle(value.u, reference.u);
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(_)) => {
            value.u = unwrap_angle(value.u, reference.u);
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(_)) => {
            value.u = unwrap_angle(value.u, reference.u);
            value.v = unwrap_angle(value.v, reference.v);
        }
        _ => {}
    }
}

pub(super) const STANDARD_SURFACE_POINT_TOLERANCE: f64 = 1e-3;

/// Whether `point` lies on `surface`. `false` when the membership of the
/// surface form is not known.
pub(super) fn point_on_surface(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    point: Point3,
    surface: &SurfaceGeometry,
) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
    let residual = match surface {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)) => {
            let origin = plane_surface.origin().get();
            let normal = plane_surface.frame().axis().as_raw();
            point.vector_from(origin).dot(*normal).abs()
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) => {
            let origin = cylinder_surface.origin().get();
            let axis = cylinder_surface.frame().axis().as_raw();
            let radius = cylinder_surface.radius().get();
            let axial = point.vector_from(origin).dot(*axis);
            let radial = (point.vector_from(origin) - axis.scale(axial)).norm();
            (radial - radius).abs()
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone_surface)) => {
            let origin = cone_surface.origin().get();
            let axis = cone_surface.frame().axis().as_raw();
            let radius = cone_surface.radius().get();
            let half_angle = cone_surface.half_angle().get();
            let axial = point.vector_from(origin).dot(*axis);
            let radial = (point.vector_from(origin) - axis.scale(axial)).norm();
            (radial - (radius + axial * half_angle.tan()).abs()).abs()
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere_surface)) => {
            let center = sphere_surface.center().get();
            let radius = sphere_surface.radius().get();
            (point.distance(center) - radius.abs()).abs()
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus_surface)) => {
            let center = torus_surface.center().get();
            let axis = torus_surface.frame().axis().as_raw();
            let major_radius = torus_surface.major_radius().get();
            let minor_radius = torus_surface.minor_radius().get();
            let axial = point.vector_from(center).dot(*axis);
            let radial = (point.vector_from(center) - axis.scale(axial)).norm();
            ((radial - major_radius).hypot(axial) - minor_radius.abs()).abs()
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)) => {
            return point_on_nurbs_surface(ctx, point, surface);
        }
        SurfaceGeometry::Solved(
            SolvedSurfaceGeometry::Polygonal(_)
            | SolvedSurfaceGeometry::Transformed(_)
            | SolvedSurfaceGeometry::Unknown { .. },
        )
        | SurfaceGeometry::Procedural { .. } => return Ok(false),
    };
    Ok(residual <= STANDARD_SURFACE_POINT_TOLERANCE)
}

pub(super) fn standard_spline_line(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &CadIr,
    bindings: &[(SurfaceId, bool, usize)],
    surface_indices: &HashMap<SurfaceId, usize>,
    support: &crate::families::standard::records::StandardCurveSupport,
    points: [usize; 2],
) -> Result<Option<(CurveGeometry, [f64; 2])>, cadmpeg_core::decode::ResourceLimit> {
    const TOLERANCE: f64 = 2e-3;

    let surfaces = support
        .faces
        .map(|face| face_surface(ir, bindings, surface_indices, face));
    let [Some(left), Some(right)] = surfaces else {
        return Ok(None);
    };
    let Some(start_point) = ir.geometry.points.get(points[0]) else {
        return Ok(None);
    };
    let start = start_point.position().get();
    let Some(end) = ir
        .geometry
        .points
        .get(points[1])
        .map(|point| point.position().get())
    else {
        return Ok(None);
    };
    let Some(direction) = FiniteVector3::new(end.vector_from(start)) else {
        return Ok(None);
    };
    let length = direction.x.hypot(direction.y).hypot(direction.z);
    if !length.is_finite() || length == 0.0 {
        return Ok(None);
    }
    let Some(direction) = direction.unit_nonzero() else {
        return Ok(None);
    };
    let follows_carrier_line = match (&left.geometry, &right.geometry) {
        (
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface_2)),
        ) => {
            let left_normal = *plane_surface.frame().axis();
            let right_normal = *plane_surface_2.frame().axis();
            left_normal
                .finite_cross(right_normal)
                .unit_nonzero()
                .is_some_and(|intersection| direction.cross(intersection).norm() <= TOLERANCE)
        }
        (
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(_)),
        ) if { support.faces[0] == support.faces[1] } => {
            let axis = cylinder_surface.frame().axis().as_raw();
            direction.cross(*axis).norm() <= TOLERANCE
        }
        (
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone_surface)),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(_)),
        ) if { support.faces[0] == support.faces[1] } => {
            let origin = cone_surface.origin().get();
            let axis = cone_surface.frame().axis().as_raw();
            let radius = cone_surface.radius().get();
            let half_angle = cone_surface.half_angle().get();
            let tangent = half_angle.tan();
            if !tangent.is_finite() || tangent == 0.0 {
                false
            } else {
                let apex = origin.translated(*axis, -radius / tangent);
                apex.vector_from(start).cross(direction).norm() <= TOLERANCE
            }
        }
        _ => false,
    };
    if !follows_carrier_line {
        return Ok(None);
    }
    if !point_on_surface(ctx, start, &left.geometry)?
        || !point_on_surface(ctx, start, &right.geometry)?
        || !point_on_surface(ctx, end, &left.geometry)?
        || !point_on_surface(ctx, end, &right.geometry)?
    {
        return Ok(None);
    }
    Ok(Some((
        CurveGeometry::Solved(SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::new(
                start_point.position(),
                match cadmpeg_ir::units::UnitVector3::new(direction) {
                    Some(value) => value,
                    None => return Ok(None),
                },
            ),
        )),
        [0.0, length],
    )))
}

pub(super) fn standard_spline_circle(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &CadIr,
    bindings: &[(SurfaceId, bool, usize)],
    surface_indices: &HashMap<SurfaceId, usize>,
    support: &crate::families::standard::records::StandardCurveSupport,
    points: [usize; 2],
) -> Result<Option<CurveGeometry>, cadmpeg_core::decode::ResourceLimit> {
    let surfaces = support
        .faces
        .map(|face| face_surface(ir, bindings, surface_indices, face));
    let [Some(left), Some(right)] = surfaces else {
        return Ok(None);
    };
    let (sphere_center, sphere_radius, plane_origin, plane_normal) =
        match (&left.geometry, &right.geometry) {
            (
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere_surface)),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)),
            ) => {
                let center = sphere_surface.center().get();
                let radius = sphere_surface.radius().abs();
                let origin = plane_surface.origin().get();
                let normal = plane_surface.frame().axis().as_raw();
                (center, radius, origin, *normal)
            }
            (
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface_2)),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere_surface_2)),
            ) => {
                let origin = plane_surface_2.origin();
                let normal = plane_surface_2.frame().axis().as_raw();
                let center = sphere_surface_2.center();
                let radius = sphere_surface_2.radius().abs();
                (*center, radius, *origin, *normal)
            }
            _ => return Ok(None),
        };
    let axis = plane_normal;
    let sphere_radius = sphere_radius.get();
    let signed_distance = sphere_center.vector_from(plane_origin).dot(axis);
    if !signed_distance.is_finite() {
        return Ok(None);
    }
    let section_radius_squared = sphere_radius * sphere_radius - signed_distance * signed_distance;
    if !section_radius_squared.is_finite()
        || section_radius_squared <= SPHERE_SECTION_ENDPOINT_TOLERANCE.powi(2)
    {
        return Ok(None);
    }
    let section_center = sphere_center.translated(axis, -signed_distance);
    let section_radius = section_radius_squared.sqrt();
    let Some(start) = ir
        .geometry
        .points
        .get(points[0])
        .map(|point| point.position().get())
    else {
        return Ok(None);
    };
    let Some(end) = ir
        .geometry
        .points
        .get(points[1])
        .map(|point| point.position().get())
    else {
        return Ok(None);
    };
    if !point_on_surface(ctx, start, &left.geometry)?
        || !point_on_surface(ctx, start, &right.geometry)?
        || !point_on_surface(ctx, end, &left.geometry)?
        || !point_on_surface(ctx, end, &right.geometry)?
        || (start.distance(section_center) - section_radius).abs()
            > SPHERE_SECTION_ENDPOINT_TOLERANCE
        || (end.distance(section_center) - section_radius).abs() > SPHERE_SECTION_ENDPOINT_TOLERANCE
    {
        return Ok(None);
    }
    let Ok(circle) = cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
        section_center,
        axis,
        cadmpeg_ir::geometry::derive_reference_direction(axis),
        section_radius,
    ) else {
        return Ok(None);
    };
    Ok(Some(CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        circle,
    ))))
}

pub(super) fn standard_spline_cylinder_plane(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &CadIr,
    bindings: &[(SurfaceId, bool, usize)],
    surface_indices: &HashMap<SurfaceId, usize>,
    support: &crate::families::standard::records::StandardCurveSupport,
    points: [usize; 2],
) -> Result<Option<CurveGeometry>, cadmpeg_core::decode::ResourceLimit> {
    let surfaces = support
        .faces
        .map(|face| face_surface(ir, bindings, surface_indices, face));
    let [Some(left), Some(right)] = surfaces else {
        return Ok(None);
    };
    let (cylinder_axis, cylinder_origin, cylinder_radius, plane_origin, plane_axis) =
        match (&left.geometry, &right.geometry) {
            (
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)),
            )
            | (
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)),
            ) => (
                *cylinder_surface.frame().axis().as_raw(),
                *cylinder_surface.origin(),
                cylinder_surface.radius(),
                *plane_surface.origin(),
                *plane_surface.frame().axis(),
            ),
            _ => return Ok(None),
        };
    let plane_normal = *plane_axis.as_raw();
    let axis_dot_normal = cylinder_axis.dot(plane_normal);
    if !axis_dot_normal.is_finite() || axis_dot_normal.abs() <= CYLINDER_PLANE_CONIC_TOLERANCE {
        return Ok(None);
    }
    let axis_parameter =
        -cylinder_origin.vector_from(plane_origin).dot(plane_normal) / axis_dot_normal;
    if !axis_parameter.is_finite() {
        return Ok(None);
    }
    let center = cylinder_origin.translated(cylinder_axis, axis_parameter);
    let Some(start) = ir
        .geometry
        .points
        .get(points[0])
        .map(|point| point.position().get())
    else {
        return Ok(None);
    };
    let Some(end) = ir
        .geometry
        .points
        .get(points[1])
        .map(|point| point.position().get())
    else {
        return Ok(None);
    };
    if !point_on_surface(ctx, start, &left.geometry)?
        || !point_on_surface(ctx, start, &right.geometry)?
        || !point_on_surface(ctx, end, &left.geometry)?
        || !point_on_surface(ctx, end, &right.geometry)?
    {
        return Ok(None);
    }
    let minor_vector = cylinder_axis.cross(plane_normal);
    let minor_norm = minor_vector.norm();
    if !minor_norm.is_finite() {
        return Ok(None);
    }
    if minor_norm <= CYLINDER_PLANE_CONIC_TOLERANCE {
        let Some(frame) = OrthonormalFrame3::from_units(
            plane_axis,
            match UnitVector3::new(cadmpeg_ir::geometry::derive_reference_direction(
                plane_normal,
            )) {
                Some(value) => value,
                None => return Ok(None),
            },
        ) else {
            return Ok(None);
        };
        return Ok(Some(CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            cadmpeg_ir::geometry::analytic::CircleCurve::new(
                match FinitePoint3::new(center) {
                    Some(value) => value,
                    None => return Ok(None),
                },
                frame,
                cylinder_radius,
            ),
        ))));
    }
    let minor_direction = minor_vector.scale(1.0 / minor_norm);
    let radial_normal =
        (plane_normal - cylinder_axis.scale(axis_dot_normal)).scale(1.0 / minor_norm);
    let major_unscaled = radial_normal - cylinder_axis.scale(minor_norm / axis_dot_normal);
    let major_norm = major_unscaled.norm();
    if !major_norm.is_finite() || major_norm <= 0.0 {
        return Ok(None);
    }
    let major_direction = major_unscaled.scale(1.0 / major_norm);
    let Some(major_radius) = PositiveLength::new(cylinder_radius.get() * major_norm) else {
        return Ok(None);
    };
    let endpoint_is_on_ellipse = |point: Point3| {
        let offset = point.vector_from(center);
        let major = offset.dot(major_direction) / major_radius.get();
        let minor = offset.dot(minor_direction) / cylinder_radius.get();
        let equation = major * major + minor * minor;
        equation.is_finite() && (equation - 1.0).abs() <= CYLINDER_PLANE_CONIC_TOLERANCE
    };
    if !endpoint_is_on_ellipse(start) || !endpoint_is_on_ellipse(end) {
        return Ok(None);
    }
    let Some(major_direction) = UnitVector3::new(major_direction) else {
        return Ok(None);
    };
    let Some(frame) = OrthonormalFrame3::from_units(plane_axis, major_direction) else {
        return Ok(None);
    };
    let Some(center) = FinitePoint3::new(center) else {
        return Ok(None);
    };
    let Ok(ellipse) = cadmpeg_ir::geometry::analytic::EllipseCurve::try_from_parts(
        center,
        frame,
        major_radius,
        cylinder_radius,
    ) else {
        return Ok(None);
    };
    Ok(Some(CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(
        ellipse,
    ))))
}

pub(super) fn standard_spline_intersecting_cylinders(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &CadIr,
    bindings: &[(SurfaceId, bool, usize)],
    surface_indices: &HashMap<SurfaceId, usize>,
    support: &crate::families::standard::records::StandardCurveSupport,
    points: [usize; 2],
) -> Result<Option<CurveGeometry>, cadmpeg_core::decode::ResourceLimit> {
    let surfaces = support
        .faces
        .map(|face| face_surface(ir, bindings, surface_indices, face));
    let [Some(left), Some(right)] = surfaces else {
        return Ok(None);
    };
    let (first_axis, first_origin, first_radius, second_axis, second_origin, second_radius) =
        match (&left.geometry, &right.geometry) {
            (
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface_2)),
            ) => {
                let origin = cylinder_surface.origin().get();
                let axis = cylinder_surface.frame().axis().as_raw();
                let radius = cylinder_surface.radius().get();
                let second_origin = cylinder_surface_2.origin();
                let second_axis = cylinder_surface_2.frame().axis().as_raw();
                let second_radius = cylinder_surface_2.radius().get();
                (
                    *axis,
                    origin,
                    radius,
                    *second_axis,
                    *second_origin,
                    second_radius,
                )
            }
            _ => return Ok(None),
        };
    if (first_radius - second_radius).abs() > CYLINDER_CYLINDER_CONIC_TOLERANCE {
        return Ok(None);
    }
    let axis_dot = first_axis.dot(second_axis);
    if !axis_dot.is_finite() {
        return Ok(None);
    }
    let denominator = 1.0 - axis_dot * axis_dot;
    if !denominator.is_finite() || denominator <= 0.0 {
        return Ok(None);
    }
    let axis_offset = second_origin.vector_from(first_origin);
    let first_parameter =
        (axis_offset.dot(first_axis) - axis_dot * axis_offset.dot(second_axis)) / denominator;
    let second_parameter = axis_dot * first_parameter - axis_offset.dot(second_axis);
    if !first_parameter.is_finite() || !second_parameter.is_finite() {
        return Ok(None);
    }
    let first_center = first_origin.translated(first_axis, first_parameter);
    let second_center = second_origin.translated(second_axis, second_parameter);
    if first_center.distance(second_center) > CYLINDER_CYLINDER_CONIC_TOLERANCE {
        return Ok(None);
    }
    let center = Point3::new(
        (first_center.x + second_center.x) * 0.5,
        (first_center.y + second_center.y) * 0.5,
        (first_center.z + second_center.z) * 0.5,
    );
    let Some(start) = ir
        .geometry
        .points
        .get(points[0])
        .map(|point| point.position().get())
    else {
        return Ok(None);
    };
    let Some(end) = ir
        .geometry
        .points
        .get(points[1])
        .map(|point| point.position().get())
    else {
        return Ok(None);
    };
    if !point_on_surface(ctx, start, &left.geometry)?
        || !point_on_surface(ctx, start, &right.geometry)?
        || !point_on_surface(ctx, end, &left.geometry)?
        || !point_on_surface(ctx, end, &right.geometry)?
    {
        return Ok(None);
    }
    let Some(minor_direction) = unit_vector(first_axis.cross(second_axis)) else {
        return Ok(None);
    };
    let radius = (first_radius + second_radius) * 0.5;
    let Some(radius) = cadmpeg_ir::scalar::PositiveLength::new(radius) else {
        return Ok(None);
    };
    let Some(center) = FinitePoint3::new(center) else {
        return Ok(None);
    };
    let mut branches = [
        (first_axis - second_axis, first_axis + second_axis),
        (first_axis + second_axis, first_axis - second_axis),
    ]
    .into_iter()
    .filter_map(|(axis, major_direction)| {
        let axis = unit_vector(axis)?;
        let major_direction = unit_vector(major_direction)?;
        let major_axial = major_direction.as_raw().dot(first_axis);
        let major_scale = (1.0 - major_axial * major_axial).sqrt();
        let major_radius = PositiveLength::new(radius.get() / major_scale)?;
        let endpoint_is_on_branch = |point: Point3| {
            let offset = point.vector_from(center.get());
            let major = offset.dot(*major_direction.as_raw()) / major_radius.get();
            let minor = offset.dot(*minor_direction.as_raw()) / radius.get();
            let equation = major * major + minor * minor;
            offset.dot(*axis.as_raw()).abs() <= CYLINDER_CYLINDER_CONIC_TOLERANCE
                && equation.is_finite()
                && (equation - 1.0).abs() <= CYLINDER_CYLINDER_CONIC_TOLERANCE
        };
        let frame = OrthonormalFrame3::from_units(axis, major_direction)?;
        (endpoint_is_on_branch(start) && endpoint_is_on_branch(end)).then_some(
            CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(
                cadmpeg_ir::geometry::analytic::EllipseCurve::try_from_parts(
                    center,
                    frame,
                    major_radius,
                    radius,
                )
                .ok()?,
            )),
        )
    });
    let Some(geometry) = branches.next() else {
        return Ok(None);
    };
    Ok(branches.next().is_none().then_some(geometry))
}

pub(super) fn standard_native_support_witness(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    native: &StandardEdgeSupport,
) -> Result<Option<Point3>, cadmpeg_core::decode::ResourceLimit> {
    let parameter = 0.5 * (native.parameter_range[0] + native.parameter_range[1]);
    let lift = |side: usize| -> Result<Option<Point3>, cadmpeg_core::decode::ResourceLimit> {
        let crate::families::b5::transfer::ResolvedPcurveSurface::Geometry(surface) =
            &native.carriers[side]
        else {
            return Ok(None);
        };
        let Some(uv) =
            cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                cadmpeg_ir::eval::decode::pcurve_uv(ctx, &native.pcurves[side], parameter),
            )?)?
        else {
            return Ok(None);
        };
        let uv = native.charts[side].point(uv.get());
        Ok(
            cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                cadmpeg_ir::eval::decode::surface_point(ctx, surface, uv.u, uv.v),
            )?)?
            .map(cadmpeg_ir::units::FinitePoint3::get),
        )
    };
    let Some(first) = lift(0)? else {
        return Ok(None);
    };
    let Some(second) = lift(1)? else {
        return Ok(None);
    };
    Ok((first.distance_squared(second).sqrt() <= SUPPORT_AGREEMENT_TOLERANCE).then_some(first))
}

pub(super) fn standard_analytic_curve_angle(
    geometry: &CurveGeometry,
    point: Point3,
) -> Option<f64> {
    let (center, first, second, first_radius, second_radius) = match geometry {
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)) => {
            let center = circle_curve.center().get();
            let axis = circle_curve.frame().axis().as_raw();
            let ref_direction = circle_curve.frame().reference().as_raw();
            let radius = circle_curve.radius().get();
            (
                center,
                *ref_direction,
                axis.cross(*ref_direction),
                radius,
                radius,
            )
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse_curve)) => {
            let center = ellipse_curve.center().get();
            let axis = ellipse_curve.frame().axis().as_raw();
            let major_direction = ellipse_curve.frame().reference().as_raw();
            let major_radius = ellipse_curve.major_radius().get();
            let minor_radius = ellipse_curve.minor_radius().get();
            (
                center,
                *major_direction,
                axis.cross(*major_direction),
                major_radius,
                minor_radius,
            )
        }
        _ => return None,
    };
    let offset = point.vector_from(center);
    let first_component = offset.dot(first) / first_radius;
    let second_component = offset.dot(second) / second_radius;
    let residual = first_component * first_component + second_component * second_component - 1.0;
    (residual.is_finite() && residual.abs() <= ANALYTIC_CURVE_ENDPOINT_TOLERANCE)
        .then(|| second_component.atan2(first_component))
}

pub(super) fn standard_analytic_curve_parameter_range(
    geometry: &CurveGeometry,
    start: Point3,
    end: Point3,
    witness: Option<Point3>,
) -> Option<[f64; 2]> {
    let start_angle = standard_analytic_curve_angle(geometry, start)?;
    let end_angle = standard_analytic_curve_angle(geometry, end)?;
    // A short chord does not establish a closed edge. The same source vertex does.
    if start == end {
        if let Some(witness) = witness {
            standard_analytic_curve_angle(geometry, witness)?;
        }
        return Some([0.0, std::f64::consts::TAU]);
    }
    let start = start_angle;
    let short_end = unwrap_angle(end_angle, start);
    let end = witness.map_or(Some(short_end), |witness| {
        witness_arc_end(
            start,
            short_end,
            standard_analytic_curve_angle(geometry, witness)?,
        )
    })?;
    crate::nurbs::canonical_periodic_range([start, end])
}

pub(super) fn standard_oriented_analytic_curve_parameter_range(
    geometry: &mut CurveGeometry,
    start: Point3,
    end: Point3,
    witness: Point3,
) -> Option<[f64; 2]> {
    if let Some(range) =
        standard_analytic_curve_parameter_range(geometry, start, end, Some(witness))
    {
        return Some(range);
    }
    let original = match geometry {
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) => {
            let original = *circle;
            circle.reverse_parameterization();
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(original))
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse)) => {
            let original = *ellipse;
            ellipse.reverse_parameterization();
            CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(original))
        }
        _ => return None,
    };
    let range = standard_analytic_curve_parameter_range(geometry, start, end, Some(witness));
    if range.is_none() {
        *geometry = original;
    }
    range
}

pub(super) fn standard_oriented_native_support_pcurves(
    ctx: &DecodeContext<'_>,
    native: &StandardEdgeSupport,
    points: &[Point],
    endpoint_pair: [usize; 2],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<[PcurveGeometry; 2]>, cadmpeg_core::CodecError> {
    let copy_native = || -> Result<[PcurveGeometry; 2], cadmpeg_core::CodecError> {
        Ok([native.pcurves[0].clone(), native.pcurves[1].clone()])
    };
    let Some(native_pair) =
        standard_native_support_endpoint_pair(ctx, native, points, endpoint_pair)?
    else {
        return Ok(Some(copy_native()?));
    };
    if native_pair == endpoint_pair {
        return Ok(Some(copy_native()?));
    }
    let first_label = format!(
            "standard native edge-support pcurve 0 of the edge between points {} and {}, reversed onto its edge",
            endpoint_pair[0], endpoint_pair[1]
        );
    let Some(first) = crate::nurbs::reverse_pcurve_geometry(
        &native.pcurves[0],
        native.parameter_range,
        refusal,
        &first_label,
    ) else {
        return Ok(None);
    };
    let second_label = format!(
            "standard native edge-support pcurve 1 of the edge between points {} and {}, reversed onto its edge",
            endpoint_pair[0], endpoint_pair[1]
        );
    let Some(second) = crate::nurbs::reverse_pcurve_geometry(
        &native.pcurves[1],
        native.parameter_range,
        refusal,
        &second_label,
    ) else {
        return Ok(None);
    };
    Ok(Some([first, second]))
}

pub(super) struct BuildStandardEdgeCurveInputs<'a, 'entities, 'budget, Storage> {
    pub(super) ir: &'a mut CadIr,
    pub(super) annotations: &'a mut AnnotationBuilder<Storage>,
    pub(super) bindings: &'a [(SurfaceId, bool, usize)],
    pub(super) surface_indices: &'a HashMap<SurfaceId, usize>,
    pub(super) brep: &'a [u8],
    pub(super) face_bounds: &'a [Option<crate::families::standard::records::StandardFaceBounds>],
    pub(super) support: &'a crate::families::standard::records::StandardCurveSupport,
    pub(super) points: [usize; 2],
    pub(super) native_support: Option<&'a StandardEdgeSupport>,
    pub(super) limit_curve: Option<(&'a NurbsCurve, [f64; 2])>,
    pub(super) refusal: &'a mut crate::nurbs::LaneRefusals,
    pub(super) admission: &'a mut FamilyEntityAdmission<'entities, 'budget>,
}

/// One physical edge's carrier and interval.
pub(super) struct StandardEdgeCurve {
    pub(super) curve: Option<CurveId>,
    pub(super) param_range: Option<[f64; 2]>,
    /// The stored display samples selected the interval.
    pub(super) sampled: bool,
}

impl StandardEdgeCurve {
    const ABSENT: Self = Self {
        curve: None,
        param_range: None,
        sampled: false,
    };
}

pub(super) struct DeferredConicFallback {
    pub(super) curve_id: CurveId,
    pub(super) ellipse: cadmpeg_ir::geometry::analytic::EllipseCurve,
    pub(super) range: [f64; 2],
    pub(super) source_pos: usize,
    pub(super) gap: f64,
}

#[cfg(test)]
pub(super) fn build_standard_edge_curve(
    ctx: &DecodeContext<'_>,
    inputs: BuildStandardEdgeCurveInputs<
        '_,
        '_,
        '_,
        impl cadmpeg_ir::annotations::AnnotationStorage,
    >,
) -> Result<(Option<CurveId>, Option<[f64; 2]>), cadmpeg_core::CodecError> {
    let mut procedures = ProceduralAdmission::new(&inputs.ir.geometry);
    build_standard_edge_curve_with_deferred(ctx, inputs, &mut procedures, None, None)
        .map(|built| (built.curve, built.param_range))
}

pub(super) fn build_standard_edge_curve_with_deferred(
    ctx: &DecodeContext<'_>,
    inputs: BuildStandardEdgeCurveInputs<
        '_,
        '_,
        '_,
        impl cadmpeg_ir::annotations::AnnotationStorage,
    >,
    procedures: &mut ProceduralAdmission,
    samples: Option<&[Point3]>,
    deferred_conic: Option<&mut Option<DeferredConicFallback>>,
) -> Result<StandardEdgeCurve, cadmpeg_core::CodecError> {
    let BuildStandardEdgeCurveInputs {
        ir,
        annotations,
        bindings,
        surface_indices,
        brep,
        face_bounds,
        support,
        points,
        native_support,
        limit_curve,
        refusal,
        admission,
    } = inputs;

    let (mut geometry, mut param_range) = match &support.geometry {
        crate::families::standard::records::StandardCurveGeometry::Line => {
            let start_point = &ir.geometry.points[points[0]];
            let start = start_point.position().get();
            let end = ir.geometry.points[points[1]].position().get();
            let delta = Vector3::new(end.x - start.x, end.y - start.y, end.z - start.z);
            let length = delta.x.hypot(delta.y).hypot(delta.z);
            if !length.is_finite() || length == 0.0 {
                return Ok(StandardEdgeCurve::ABSENT);
            }
            let Some(direction) = cadmpeg_ir::units::UnitVector3::new(Vector3::new(
                delta.x / length,
                delta.y / length,
                delta.z / length,
            )) else {
                return Ok(StandardEdgeCurve::ABSENT);
            };
            (
                CurveGeometry::Solved(SolvedCurveGeometry::Line(
                    cadmpeg_ir::geometry::analytic::LineCurve::new(
                        start_point.position(),
                        direction,
                    ),
                )),
                Some([0.0, length]),
            )
        }
        crate::families::standard::records::StandardCurveGeometry::Circle { center, radius } => {
            let admitted_center = *center;
            let admitted_radius = *radius;
            let center = admitted_center.get();
            let radius = admitted_radius.get();
            let start = ir.geometry.points[points[0]].position().get();
            let end = ir.geometry.points[points[1]].position().get();
            let mut axes = support
                .faces
                .iter()
                .filter_map(|face| face_surface(ir, bindings, surface_indices, *face))
                .filter_map(|surface| {
                    standard_circle_axis_from_carrier(center, radius, &surface.geometry)
                })
                .collect::<Vec<_>>();
            for axis in native_support.into_iter().flat_map(|native| {
                native.carriers.iter().filter_map(|carrier| {
                    let crate::families::b5::transfer::ResolvedPcurveSurface::Geometry(surface) =
                        carrier
                    else {
                        return None;
                    };
                    standard_circle_axis_from_carrier(center, radius, surface)
                })
            }) {
                axes.push(axis);
            }
            if axes.is_empty() {
                if let Some(axis) = circle_axis_from_endpoints(center, radius, start, end) {
                    axes.push(axis);
                }
            }
            let axis = axes.first().copied();
            let conflicting_axes = axis.is_some_and(|axis| {
                axes.iter()
                    .skip(1)
                    .any(|other| axis.as_raw().dot(*other.as_raw()).abs() < 0.9999)
            });
            match axis.filter(|_| !conflicting_axes) {
                Some(axis) if points[0] == points[1] => {
                    match full_circle_frame(center, radius, axis, start) {
                        Some(frame) => (
                            CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                                cadmpeg_ir::geometry::analytic::CircleCurve::new(
                                    admitted_center,
                                    frame,
                                    admitted_radius,
                                ),
                            )),
                            Some([0.0, std::f64::consts::TAU]),
                        ),
                        None => (
                            CurveGeometry::Solved(SolvedCurveGeometry::Unknown {
                                record: Some(
                                    UnknownId::mint("catia:payload:unknown#brep-stream".to_owned())
                                        .map_err(cadmpeg_core::CodecError::malformed)?,
                                ),
                            }),
                            None,
                        ),
                    }
                }
                Some(axis) => {
                    let mut selected = native_support
                        .is_none()
                        .then(|| {
                            arc_bounds::bounded_circle_branch(
                                center,
                                radius,
                                axis,
                                [start, end],
                                &arc_bounds::support_bounds(face_bounds, support),
                            )
                        })
                        .flatten();
                    let mut ambiguous = false;
                    if selected.is_none() {
                        for candidate_axis in [axis, axis.reversed()] {
                            let reference = cadmpeg_ir::geometry::derive_reference_direction(
                                *candidate_axis.as_raw(),
                            );
                            let mut range = standard_circle_param_range(
                                ctx,
                                StandardCircleParamRangeInputs {
                                    ir,
                                    bindings,
                                    surface_indices,
                                    brep,
                                    support,
                                    center,
                                    radius,
                                    axis: *candidate_axis.as_raw(),
                                    ref_direction: reference,
                                    start,
                                    end,
                                    refusal,
                                },
                            )?;
                            if range.is_none() {
                                if let Some(native) = native_support {
                                    range = native_support_circle_param_range(
                                        ctx,
                                        native,
                                        center,
                                        radius,
                                        *candidate_axis.as_raw(),
                                        reference,
                                        [start, end],
                                    )?;
                                }
                            }
                            if let Some(range) =
                                range.and_then(crate::nurbs::canonical_periodic_range)
                            {
                                if selected.is_some() {
                                    ambiguous = true;
                                } else {
                                    selected = Some((candidate_axis, reference, range));
                                }
                            }
                        }
                    }
                    let (axis, ref_direction, param_range) = if ambiguous {
                        (
                            axis,
                            cadmpeg_ir::geometry::derive_reference_direction(*axis.as_raw()),
                            None,
                        )
                    } else {
                        selected.map_or_else(
                            || {
                                (
                                    axis,
                                    cadmpeg_ir::geometry::derive_reference_direction(
                                        *axis.as_raw(),
                                    ),
                                    None,
                                )
                            },
                            |(axis, reference, range)| (axis, reference, Some(range)),
                        )
                    };
                    let Some(ref_direction) = UnitVector3::new(ref_direction) else {
                        return Ok(StandardEdgeCurve::ABSENT);
                    };
                    let Some(frame) = OrthonormalFrame3::from_units(axis, ref_direction) else {
                        return Ok(StandardEdgeCurve::ABSENT);
                    };
                    (
                        CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                            cadmpeg_ir::geometry::analytic::CircleCurve::new(
                                admitted_center,
                                frame,
                                admitted_radius,
                            ),
                        )),
                        param_range,
                    )
                }
                None => {
                    let meridian = if axes.is_empty() {
                        let surface = |face| {
                            face_surface(ir, bindings, surface_indices, face)
                                .map(|surface| &surface.geometry)
                        };
                        sphere_lunes::common_meridian(
                            (admitted_center, admitted_radius),
                            support.faces.map(surface),
                            &arc_bounds::support_bounds(face_bounds, support),
                            [start, end],
                        )
                    } else {
                        None
                    };
                    match meridian {
                        Some(circle) => {
                            refusal.push_sphere_meridian_inferred(support.pos);
                            (
                                CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)),
                                Some([0.0, std::f64::consts::PI]),
                            )
                        }
                        None => (
                            CurveGeometry::Solved(SolvedCurveGeometry::Unknown {
                                record: Some(
                                    UnknownId::mint("catia:payload:unknown#brep-stream".to_owned())
                                        .map_err(cadmpeg_core::CodecError::malformed)?,
                                ),
                            }),
                            None,
                        ),
                    }
                }
            }
        }
        crate::families::standard::records::StandardCurveGeometry::Bspline => {
            if let Some((limit_curve, parameter_range)) = limit_curve {
                (
                    CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(limit_curve.clone())),
                    Some(parameter_range),
                )
            } else {
                match standard_spline_line(ctx, ir, bindings, surface_indices, support, points)? {
                    Some((geometry, range)) => (geometry, Some(range)),
                    None => {
                        match standard_spline_circle(
                            ctx,
                            ir,
                            bindings,
                            surface_indices,
                            support,
                            points,
                        )? {
                            Some(geometry) => (geometry, None),
                            None => match standard_spline_cylinder_plane(
                                ctx,
                                ir,
                                bindings,
                                surface_indices,
                                support,
                                points,
                            )? {
                                Some(geometry) => (geometry, None),
                                None => match standard_spline_intersecting_cylinders(
                                    ctx,
                                    ir,
                                    bindings,
                                    surface_indices,
                                    support,
                                    points,
                                )? {
                                    Some(geometry) => (geometry, None),
                                    None => (
                                        CurveGeometry::Solved(SolvedCurveGeometry::Unknown {
                                            record: Some(
                                                UnknownId::mint(
                                                    "catia:payload:unknown#brep-stream".to_owned(),
                                                )
                                                .map_err(cadmpeg_core::CodecError::malformed)?,
                                            ),
                                        }),
                                        None,
                                    ),
                                },
                            },
                        }
                    }
                }
            }
        }
    };
    let mut sampled = false;
    if let Some((conic, range)) = samples.and_then(|samples| {
        display_samples::sampled_conic_branch(
            &geometry,
            points.map(|point| ir.geometry.points[point].position().get()),
            samples,
        )
    }) {
        geometry = conic;
        param_range = Some(range);
        sampled = true;
    }
    if param_range.is_none()
        && matches!(
            geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_))
        )
    {
        let endpoints = [
            ir.geometry.points[points[0]].position().get(),
            ir.geometry.points[points[1]].position().get(),
        ];
        let witness = match native_support {
            Some(native) => standard_native_support_witness(ctx, native)?,
            None => None,
        };
        if let Some(witness) = witness {
            param_range = standard_oriented_analytic_curve_parameter_range(
                &mut geometry,
                endpoints[0],
                endpoints[1],
                witness,
            );
        }
    }
    if param_range.is_none() {
        if let CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse)) = geometry {
            if let Some((ellipse, range)) = arc_bounds::bounded_ellipse_branch(
                ellipse,
                points.map(|point| ir.geometry.points[point].position().get()),
                &arc_bounds::support_bounds(face_bounds, support),
            ) {
                geometry = CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse));
                param_range = Some(range);
            }
        }
    }
    if param_range.is_none() {
        if let CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse)) = geometry {
            let mut selected = None;
            let mut conflicting = false;
            for &face in &support.faces {
                let Some(surface) = face_surface(ir, bindings, surface_indices, face) else {
                    continue;
                };
                let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) =
                    &surface.geometry
                else {
                    continue;
                };
                let Some(witness) = bindings.get(face).and_then(|binding| {
                    crate::families::standard::records::standard_face_witness(brep, binding.2)
                }) else {
                    continue;
                };
                let Some(candidate) = arc_bounds::witnessed_cylinder_ellipse_branch(
                    ellipse,
                    cylinder,
                    points.map(|point| ir.geometry.points[point].position().get()),
                    witness.get(),
                    &arc_bounds::support_bounds(face_bounds, support),
                ) else {
                    continue;
                };
                if selected.is_some_and(|prior| prior != candidate) {
                    conflicting = true;
                }
                selected = Some(candidate);
            }
            let mut pending_conic: Option<(
                cadmpeg_ir::geometry::analytic::EllipseCurve,
                [f64; 2],
                f64,
            )> = None;
            if let Some((ellipse, range, gap)) = selected.filter(|_| !conflicting) {
                if gap > 0.0 && deferred_conic.is_some() {
                    pending_conic = Some((ellipse, range, gap));
                } else {
                    if gap > 0.0 {
                        refusal.push_conic_branch_bounds_inferred(support.pos, gap);
                    }
                    geometry = CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse));
                    param_range = Some(range);
                }
            }
            if let (Some(slot), Some((ellipse, range, gap))) = (deferred_conic, pending_conic) {
                let id = standard_id("curve", format_args!("{}", support.pos), CurveId::mint)?;
                *slot = Some(DeferredConicFallback {
                    curve_id: id,
                    ellipse,
                    range,
                    source_pos: support.pos,
                    gap,
                });
            }
        }
    }
    let oriented_native_support_pcurves = if matches!(
        &support.geometry,
        crate::families::standard::records::StandardCurveGeometry::Bspline
    ) {
        match native_support {
            Some(native) => {
                match standard_oriented_native_support_pcurves(
                    ctx,
                    native,
                    &ir.geometry.points,
                    points,
                    refusal,
                )? {
                    Some(pcurves) => Some(pcurves),
                    None => return Ok(StandardEdgeCurve::ABSENT),
                }
            }
            None => None,
        }
    } else {
        None
    };
    let id = standard_id("curve", format_args!("{}", support.pos), CurveId::mint)?;
    annotate(
        annotations,
        &id,
        "MainDataStream+SurfacicReps",
        u64_from_index(support.pos),
        "curve_support_60",
        match (&support.geometry, &geometry) {
            (_, CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. })) => Exactness::Unknown,
            (crate::families::standard::records::StandardCurveGeometry::Bspline, _) => {
                Exactness::Derived
            }
            _ => Exactness::ByteExact,
        },
    )?;
    let derived_fields: &[&str] = match (&support.geometry, &geometry) {
        (_, CurveGeometry::Solved(SolvedCurveGeometry::Line(_))) => &["origin", "direction"],
        (
            crate::families::standard::records::StandardCurveGeometry::Bspline,
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(_)),
        ) => &["center", "axis", "ref_direction", "radius"],
        (
            crate::families::standard::records::StandardCurveGeometry::Bspline,
            CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(_)),
        ) => &[
            "center",
            "axis",
            "major_direction",
            "major_radius",
            "minor_radius",
        ],
        (
            crate::families::standard::records::StandardCurveGeometry::Circle { .. },
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(_)),
        ) => &["axis"],
        _ => &[],
    };
    let geometry_is_unknown = matches!(
        &geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. })
    );
    admission.charge()?;
    let curve_index = ir.geometry.curves.len();
    ir.geometry.curves.push(Curve {
        parameter_range: None,
        id: id.clone(),
        geometry,
        source_object: Some(cgm_source("edge-support", support.tag)?),
    });
    if matches!(
        &support.geometry,
        crate::families::standard::records::StandardCurveGeometry::Bspline
    ) {
        let sides = if let Some(native) = native_support {
            let Some(mut pcurves) = oriented_native_support_pcurves else {
                return Ok(StandardEdgeCurve::ABSENT);
            };
            let first_surface = ensure_native_edge_support_surface(
                ir,
                annotations,
                native.surface_object_ids[0],
                &native.carriers[0],
                admission,
            )?;
            let second_surface = ensure_native_edge_support_surface(
                ir,
                annotations,
                native.surface_object_ids[1],
                &native.carriers[1],
                admission,
            )?;
            for ((surface, pcurve), chart) in [&first_surface, &second_surface]
                .into_iter()
                .zip(&mut pcurves)
                .zip(&native.charts)
            {
                if !draw_on_surface(ctx, ir, surface, chart, pcurve, native.parameter_range)? {
                    return Ok(StandardEdgeCurve::ABSENT);
                }
            }
            let [first_pcurve, second_pcurve] = pcurves;
            [
                IntcurveSupportSide {
                    surface: Some(first_surface),
                    pcurve: Some(SupportPcurve::new(
                        first_pcurve,
                        DirectedParameterRange::new(native.parameter_range).ok(),
                    )),
                },
                IntcurveSupportSide {
                    surface: Some(second_surface),
                    pcurve: Some(SupportPcurve::new(
                        second_pcurve,
                        DirectedParameterRange::new(native.parameter_range).ok(),
                    )),
                },
            ]
        } else {
            let side = |face| -> Result<IntcurveSupportSide, CodecError> {
                let surface = match bindings.get(face) {
                    Some((id, _, _)) if surface_indices.contains_key(id) => Some(id.clone()),
                    _ => None,
                };
                Ok(IntcurveSupportSide {
                    surface,
                    pcurve: None,
                })
            };
            [side(support.faces[0])?, side(support.faces[1])?]
        };
        // Arc recovery and sphere charts read a circular section as a solved carrier.
        let circular = matches!(
            ir.geometry.curves[curve_index].geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(_))
        );
        if sides.iter().all(|side| side.surface.is_some())
            && (native_support.is_some() || (!circular && sides[0].surface != sides[1].surface))
        {
            let curve_parameter_range = param_range.or_else(|| {
                geometry_is_unknown
                    .then(|| native_support.map_or([0.0, 1.0], |native| native.parameter_range))
            });
            if let Some(curve_parameter_range) = curve_parameter_range {
                let procedural_id = standard_id(
                    "intersection",
                    format_args!("{}", support.pos),
                    ProceduralCurveId::mint,
                )?;
                annotate(
                    annotations,
                    &procedural_id,
                    "MainDataStream+SurfacicReps",
                    u64_from_index(support.pos),
                    "standard_surface_intersection",
                    Exactness::Derived,
                )?;
                annotations.derived(&procedural_id, "definition")?;
                let Ok(context) = IntcurveSupportContext::without_discontinuities(
                    sides,
                    ordered_range(curve_parameter_range),
                ) else {
                    return Ok(StandardEdgeCurve::ABSENT);
                };
                admission.charge()?;
                let procedural = ProceduralCurve::new(
                    procedural_id,
                    ProceduralCurveDefinition::Intersection {
                        context,
                        asm: None,
                        cache: None,
                    },
                );
                let _attached = procedures.add_curve(&mut ir.geometry, &id, procedural)?;
                param_range = Some(curve_parameter_range);
            }
        }
    }
    let prefix = match ir.geometry.curves[curve_index].geometry {
        CurveGeometry::Procedural { .. } => {
            annotations.derived(&id, "geometry.value.construction")?;
            "geometry.value.cache"
        }
        CurveGeometry::Solved(_) => "geometry.value",
    };
    for field in derived_fields {
        annotations.derived(&id, &format!("{prefix}.{field}"))?;
    }
    Ok(StandardEdgeCurve {
        curve: Some(id),
        param_range,
        sampled,
    })
}

/// Move `pcurve`, drawn on the construction of its support, to the spline
/// parameters when the record `surface` has no construction. Returns `false`
/// when the curve has no finite image.
fn draw_on_surface(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    surface: &SurfaceId,
    chart: &ArcChart,
    pcurve: &mut PcurveGeometry,
    range: [f64; 2],
) -> Result<bool, cadmpeg_core::CodecError> {
    let PcurveGeometry::Nurbs { nurbs } = &*pcurve else {
        return Ok(true);
    };
    let constructed = || {
        ir.geometry
            .surfaces
            .iter()
            .find(|record| record.id == *surface)
            .is_some_and(|record| record.geometry.procedural_construction().is_some())
    };
    if chart.is_identity() || constructed() {
        return Ok(true);
    }
    let Some(nurbs) = chart.restate(ctx, nurbs.clone(), range)? else {
        return Ok(false);
    };
    *pcurve = PcurveGeometry::Nurbs { nurbs };
    Ok(true)
}

pub(super) fn ensure_native_edge_support_surface(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    surface_object_id: u32,
    carrier: &crate::families::b5::transfer::ResolvedPcurveSurface,
    admission: &mut FamilyEntityAdmission<'_, '_>,
) -> Result<SurfaceId, cadmpeg_core::CodecError> {
    let source = cgm_source("surface", surface_object_id)?;
    let mut source_match = None::<&SurfaceId>;
    let mut source_ambiguous = false;
    for surface in &ir.geometry.surfaces {
        if surface.source_object.as_ref() == Some(&source) {
            if source_match.is_some_and(|id| id != &surface.id) {
                source_ambiguous = true;
            } else {
                source_match = Some(&surface.id);
            }
        }
    }
    let source_matches_empty = source_match.is_none();
    if !source_ambiguous {
        if let Some(surface_id) = source_match {
            return Ok(surface_id.clone());
        }
    }
    if let crate::families::b5::transfer::ResolvedPcurveSurface::Geometry(geometry) = carrier {
        let mut geometry_match = None::<&SurfaceId>;
        let mut geometry_ambiguous = false;
        for surface in &ir.geometry.surfaces {
            if surface.geometry == *geometry {
                if geometry_match.is_some_and(|id| id != &surface.id) {
                    geometry_ambiguous = true;
                } else {
                    geometry_match = Some(&surface.id);
                }
            }
        }
        if source_matches_empty && !geometry_ambiguous {
            if let Some(surface_id) = geometry_match {
                return Ok(surface_id.clone());
            }
        }
    }
    let id = crate::resource::compose_u32_id(
        &cadmpeg_ir::identity_namespace!("catia", "standard", "edge-support-surface"),
        surface_object_id,
        SurfaceId::mint,
    )?;
    admission.charge()?;
    let (geometry, procedural_id) = match carrier {
        crate::families::b5::transfer::ResolvedPcurveSurface::Geometry(geometry) => {
            let copy = geometry.clone();
            (copy, None)
        }
        crate::families::b5::transfer::ResolvedPcurveSurface::RollingBall { .. } => {
            let procedural_id = crate::resource::compose_u32_id(
                &cadmpeg_ir::identity_namespace!("catia", "standard", "edge-support-definition"),
                surface_object_id,
                ProceduralSurfaceId::mint,
            )?;
            (
                SurfaceGeometry::Procedural {
                    construction: procedural_id.clone(),
                    cache: None,
                },
                Some(procedural_id),
            )
        }
    };
    annotate(
        annotations,
        &id,
        "CATPart",
        None,
        "native_edge_support_surface",
        Exactness::ByteExact,
    )?;
    ir.geometry.surfaces.push(Surface {
        id: id.clone(),
        geometry,
        source_object: Some(source),
    });
    if let (
        Some(procedural_id),
        crate::families::b5::transfer::ResolvedPcurveSurface::RollingBall {
            carrier_object_id,
            definition,
        },
    ) = (procedural_id, carrier)
    {
        annotate(
            annotations,
            &procedural_id,
            "object_stream_a8_03_32",
            None,
            format_args!(
                "support_surface:{surface_object_id:08x}:result_carrier:{carrier_object_id:08x}"
            ),
            Exactness::ByteExact,
        )?;
        admission.charge()?;
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            procedural_id,
            crate::families::b5::transfer::surfaces::copy_rolling_ball_definition(definition)?,
            None,
        ));
    }
    Ok(id)
}

pub(super) struct StandardCircleParamRangeInputs<'a> {
    pub(super) ir: &'a CadIr,
    pub(super) bindings: &'a [(SurfaceId, bool, usize)],
    pub(super) surface_indices: &'a HashMap<SurfaceId, usize>,
    pub(super) brep: &'a [u8],
    pub(super) support: &'a crate::families::standard::records::StandardCurveSupport,
    pub(super) center: Point3,
    pub(super) radius: f64,
    pub(super) axis: Vector3,
    pub(super) ref_direction: Vector3,
    pub(super) start: Point3,
    pub(super) end: Point3,
    pub(super) refusal: &'a mut crate::nurbs::LaneRefusals,
}

pub(super) fn standard_circle_param_range(
    ctx: &DecodeContext<'_>,
    inputs: StandardCircleParamRangeInputs<'_>,
) -> Result<Option<[f64; 2]>, cadmpeg_core::CodecError> {
    let StandardCircleParamRangeInputs {
        ir,
        bindings,
        surface_indices,
        brep,
        support,
        center,
        radius,
        axis,
        ref_direction,
        start,
        end,
        refusal,
    } = inputs;

    let mut selected: Option<[f64; 2]> = None;
    for face in &support.faces {
        let Some(surface) = face_surface(ir, bindings, surface_indices, *face) else {
            continue;
        };
        let Some(binding) = bindings.get(*face) else {
            continue;
        };
        let Some(witness) =
            crate::families::standard::records::standard_face_witness(brep, binding.2)
        else {
            continue;
        };
        let Some((PcurveGeometry::Line(line_pcurve), _)) = standard_pcurve_geometry(
            ctx,
            &surface.geometry,
            support,
            (start, end),
            Some(witness),
            None,
            refusal,
        )?
        else {
            continue;
        };
        let Some(range) = circle_parameter_range_from_surface_branch(
            ctx,
            crate::assemble::CircleParameterRangeFromSurfaceBranchInputs {
                surface: &surface.geometry,
                center,
                radius,
                axis,
                ref_direction,
                start,
                end,
                pcurve_origin: *line_pcurve.origin(),
                pcurve_direction: (*line_pcurve.direction()).into(),
            },
        )?
        else {
            continue;
        };
        if let Some(first) = selected {
            if (range[0] - first[0]).abs() > EPS_STANDARD_DECODE_GEOMETRY
                || (range[1] - first[1]).abs() > EPS_STANDARD_DECODE_GEOMETRY
            {
                return Ok(None);
            }
        } else {
            selected = Some(range);
        }
    }
    Ok(selected)
}

pub(super) fn native_support_circle_param_range(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    support: &StandardEdgeSupport,
    center: Point3,
    radius: f64,
    axis: Vector3,
    ref_direction: Vector3,
    endpoints: [Point3; 2],
) -> Result<Option<[f64; 2]>, cadmpeg_core::decode::ResourceLimit> {
    let [start, end] = endpoints;

    (|| -> Option<Result<[f64; 2], cadmpeg_core::decode::ResourceLimit>> {
        const GEOMETRY_TOLERANCE: f64 = 2e-3;

        let parameters = [
            support.parameter_range[0],
            0.5 * (support.parameter_range[0] + support.parameter_range[1]),
            support.parameter_range[1],
        ];
        let lift = |side: usize| {
            let crate::families::b5::transfer::ResolvedPcurveSurface::Geometry(surface) =
                &support.carriers[side]
            else {
                return None;
            };
            let carrier_axis = standard_circle_axis_from_carrier(center, radius, surface)?;
            (carrier_axis.as_raw().dot(axis) >= 0.9999).then_some(())?;
            // A non-finite lift is measured as a finite one is.
            support.lifted(ctx, side, parameters).transpose()
        };
        let [first_start, first_middle, first_end] = match lift(0)? {
            Ok(points) => points,
            Err(limit) => return Some(Err(limit)),
        };
        let [second_start, second_middle, second_end] = match lift(1)? {
            Ok(points) => points,
            Err(limit) => return Some(Err(limit)),
        };
        let first = [first_start?, first_middle?, first_end?];
        let second = [second_start?, second_middle?, second_end?];
        if first
            .iter()
            .zip(&second)
            .any(|(left, right)| left.distance_squared(*right).sqrt() > SUPPORT_AGREEMENT_TOLERANCE)
        {
            return None;
        }
        let endpoint_error = |left: Point3, right: Point3| left.distance_squared(right).sqrt();
        let source_forward = endpoint_error(first[0], start) <= GEOMETRY_TOLERANCE
            && endpoint_error(first[2], end) <= GEOMETRY_TOLERANCE;
        let source_reversed = endpoint_error(first[0], end) <= GEOMETRY_TOLERANCE
            && endpoint_error(first[2], start) <= GEOMETRY_TOLERANCE;
        if source_forward == source_reversed {
            return None;
        }
        let witness = first[1];
        let transverse = axis.cross(ref_direction);
        let angle = |point: Point3| {
            let radial = point.vector_from(center);
            let axial = radial.dot(axis);
            let radial_length = radial.norm();
            (axial.abs() <= GEOMETRY_TOLERANCE
                && (radial_length - radius).abs() <= GEOMETRY_TOLERANCE)
                .then(|| radial.dot(transverse).atan2(radial.dot(ref_direction)))
        };
        let start_angle = angle(start)?;
        let end_angle = unwrap_angle(angle(end)?, start_angle);
        let witness_angle = angle(witness)?;
        let selected_end = witness_arc_end(start_angle, end_angle, witness_angle)?;
        Some(Ok([start_angle, selected_end]))
    })()
    .transpose()
}

pub(super) fn attach_standard_circles(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    bindings: &[(SurfaceId, bool, usize)],
    supports: &[crate::families::standard::records::StandardCurveSupport],
    admission: &mut FamilyEntityAdmission<'_, '_>,
) -> Result<(), cadmpeg_core::CodecError> {
    let mut surface_indices = HashMap::new();
    for (index, surface) in ir.geometry.surfaces.iter().enumerate() {
        surface_indices.insert(surface.id.clone(), index);
    }
    for support in supports {
        let crate::families::standard::records::StandardCurveGeometry::Circle { center, radius } =
            support.geometry
        else {
            continue;
        };
        let admitted_center = center;
        let admitted_radius = radius;
        let center = center.get();
        let radius = radius.get();
        let axes = support
            .faces
            .iter()
            .filter_map(|face| bindings.get(*face))
            .filter_map(|(surface_id, _, _)| {
                surface_indices
                    .get(surface_id)
                    .and_then(|&index| ir.geometry.surfaces.get(index))
            })
            .filter_map(|surface| {
                standard_circle_axis_from_carrier(center, radius, &surface.geometry)
            })
            .collect::<Vec<_>>();
        let Some(axis) = axes.first().copied() else {
            continue;
        };
        if axes
            .iter()
            .skip(1)
            .any(|other| axis.as_raw().dot(*other.as_raw()).abs() < 0.9999)
        {
            continue;
        }
        let index = ir.geometry.curves.len();
        let id = standard_id("circle", format_args!("{index}"), CurveId::mint)?;
        let Some(ref_direction) = UnitVector3::new(
            cadmpeg_ir::geometry::derive_reference_direction(*axis.as_raw()),
        ) else {
            continue;
        };
        let Some(frame) = OrthonormalFrame3::from_units(axis, ref_direction) else {
            continue;
        };
        let payload = cadmpeg_ir::geometry::analytic::CircleCurve::new(
            admitted_center,
            frame,
            admitted_radius,
        );
        annotate(
            annotations,
            &id,
            "MainDataStream+SurfacicReps",
            u64_from_index(support.pos),
            "curve_support_60_circle",
            Exactness::ByteExact,
        )?;
        annotations.derived(&id, "geometry.value.axis")?;
        admission.charge()?;
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id,
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(payload)),
            source_object: Some(cgm_source("edge-support", support.tag)?),
        });
    }
    Ok(())
}

pub(super) fn circle_axis_from_endpoints(
    center: Point3,
    radius: f64,
    start: Point3,
    end: Point3,
) -> Option<UnitVector3> {
    let start_radius = start.vector_from(center);
    let end_radius = end.vector_from(center);
    let start_length = start_radius.norm();
    let end_length = end_radius.norm();
    if (start_length - radius).abs() > 1e-3 || (end_length - radius).abs() > 1e-3 {
        return None;
    }
    let normal = start_radius.cross(end_radius);
    (normal.norm() > EPS_STANDARD_DECODE_COARSE_GEOMETRY * start_length * end_length)
        .then(|| unit_vector(normal))
        .flatten()
}

pub(super) fn full_circle_frame(
    center: Point3,
    radius: f64,
    axis: UnitVector3,
    start: Point3,
) -> Option<OrthonormalFrame3> {
    const TOLERANCE: f64 = 2e-3;

    if !radius.is_finite() || radius <= 0.0 {
        return None;
    }
    let axis = axis.recharted_by_largest_component();
    let radial = start.vector_from(center);
    let radial_length = radial.norm();
    if !radial_length.is_finite() || (radial_length - radius).abs() > TOLERANCE {
        return None;
    }
    let ref_direction = unit_vector(radial)?;
    (axis.as_raw().dot(*ref_direction.as_raw()).abs() <= TOLERANCE)
        .then(|| OrthonormalFrame3::from_units(axis, ref_direction))
        .flatten()
}

pub(super) fn standard_circle_axis_from_carrier(
    center: Point3,
    circle_radius: f64,
    surface: &SurfaceGeometry,
) -> Option<UnitVector3> {
    if let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere_surface)) = surface {
        let sphere_center = sphere_surface.center();
        let sphere_radius = sphere_surface.radius().get();
        let center_distance = center.distance(*sphere_center);
        if center_distance <= SPHERE_CENTER_COINCIDENCE_TOLERANCE
            && close_length(circle_radius, sphere_radius)
        {
            return None;
        }
    }
    circle_axis_from_carrier(center, circle_radius, surface)
}

pub(super) fn circle_axis_from_carrier(
    center: Point3,
    circle_radius: f64,
    surface: &SurfaceGeometry,
) -> Option<UnitVector3> {
    match surface {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)) => {
            let origin = plane_surface.origin().get();
            let normal = plane_surface.frame().axis().as_raw();
            close_coordinate_incidence(center.vector_from(origin).dot(*normal), &[center, origin])
                .then_some(*plane_surface.frame().axis())
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) => {
            let origin = cylinder_surface.origin().get();
            let axis = cylinder_surface.frame().axis().as_raw();
            let radius = cylinder_surface.radius().get();
            let offset = center.vector_from(origin);
            let axial = offset.dot(*axis);
            let radial = offset - (*axis).scale(axial);
            (close_coordinate_incidence(radial.norm(), &[center, origin])
                && close_length(circle_radius, radius))
            .then_some(*cylinder_surface.frame().axis())
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone_surface)) => {
            let origin = cone_surface.origin().get();
            let axis = cone_surface.frame().axis().as_raw();
            let radius = cone_surface.radius().get();
            let half_angle = cone_surface.half_angle().get();
            let offset = center.vector_from(origin);
            let axial = offset.dot(*axis);
            let radial = offset - (*axis).scale(axial);
            let section_radius = (radius + axial * half_angle.tan()).abs();
            (close_coordinate_incidence(radial.norm(), &[center, origin])
                && close_length(circle_radius, section_radius))
            .then_some(*cone_surface.frame().axis())
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere_surface)) => {
            let sphere_center = sphere_surface.center();
            let sphere_radius = sphere_surface.radius().get();
            FiniteVector3::new(center.vector_from(*sphere_center)).and_then(|offset| {
                let distance = offset.x.hypot(offset.y).hypot(offset.z);
                (distance.is_finite()
                    && distance != 0.0
                    && close_squared_lengths(distance.hypot(circle_radius), sphere_radius))
                .then(|| UnitVector3::normalized_nonzero(offset))
                .flatten()
            })
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus_surface)) => {
            let torus_center = torus_surface.center();
            let axis = torus_surface.frame().axis().as_raw();
            let major_radius = torus_surface.major_radius().get();
            let minor_radius = torus_surface.minor_radius().get();
            let offset = center.vector_from(*torus_center);
            let axial = offset.dot(*axis);
            let radial = offset - (*axis).scale(axial);
            let radial_distance = radial.norm();
            if close_coordinate_incidence(axial, &[center, *torus_center])
                && close_length(radial_distance, major_radius)
                && close_length(circle_radius, minor_radius)
            {
                unit_vector((*axis).cross(radial))
            } else if close_coordinate_incidence(radial_distance, &[center, *torus_center])
                && close_squared_lengths((circle_radius - major_radius).hypot(axial), minor_radius)
            {
                Some(*torus_surface.frame().axis())
            } else {
                None
            }
        }
        SurfaceGeometry::Solved(
            SolvedSurfaceGeometry::Nurbs(_)
            | SolvedSurfaceGeometry::Polygonal(_)
            | SolvedSurfaceGeometry::Transformed(_)
            | SolvedSurfaceGeometry::Unknown { .. },
        )
        | SurfaceGeometry::Procedural { .. } => None,
    }
}

fn close_coordinate_incidence(residual: f64, points: &[Point3]) -> bool {
    const BASE_LENGTH_TOLERANCE: f64 = 1.0e-5;
    const BINARY32_COORDINATE_ULPS: f64 = 4.0;
    if !residual.is_finite() {
        return false;
    }
    let scale = points.iter().fold(1.0_f64, |acc, point| {
        acc.max(point.x.abs()).max(point.y.abs()).max(point.z.abs())
    });
    let tolerance =
        BASE_LENGTH_TOLERANCE.max(BINARY32_COORDINATE_ULPS * f64::from(f32::EPSILON) * scale);
    residual.abs() <= tolerance
}

pub(super) fn close_length(left: f64, right: f64) -> bool {
    left.is_finite()
        && right.is_finite()
        && (left - right).abs() <= 1e-5 * (1.0 + left.abs().max(right.abs()))
}

// Preserve the squared-residual tolerance without forming unbounded squares.
pub(super) fn close_squared_lengths(left: f64, right: f64) -> bool {
    if !left.is_finite() || !right.is_finite() {
        return false;
    }
    let scale = left.abs().max(right.abs()).max(1.0);
    let left = left / scale;
    let right = right / scale;
    (left - right).abs() * (left + right).abs()
        <= 2e-5 * ((1.0 / scale).powi(2) + left.abs().max(right.abs()).powi(2))
}

pub(super) fn attach_standard_lines(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    bindings: &[(SurfaceId, bool, usize)],
    supports: &[crate::families::standard::records::StandardCurveSupport],
    admission: &mut FamilyEntityAdmission<'_, '_>,
) -> Result<(), cadmpeg_core::CodecError> {
    let mut surface_indices = HashMap::new();
    for (index, surface) in ir.geometry.surfaces.iter().enumerate() {
        surface_indices.insert(surface.id.clone(), index);
    }
    for support in supports {
        if !matches!(
            support.geometry,
            crate::families::standard::records::StandardCurveGeometry::Line
        ) {
            continue;
        }
        let Some((origin_a, normal_a)) =
            plane_for_face(ir, bindings, &surface_indices, support.faces[0])
        else {
            continue;
        };
        let Some((origin_b, normal_b)) =
            plane_for_face(ir, bindings, &surface_indices, support.faces[1])
        else {
            continue;
        };
        let Some((origin, direction)) =
            plane_intersection_line(origin_a, normal_a, origin_b, normal_b)
        else {
            continue;
        };
        let index = ir.geometry.curves.len();
        let id = standard_id("line", format_args!("{index}"), CurveId::mint)?;
        let Ok(payload) = cadmpeg_ir::geometry::analytic::LineCurve::try_new(origin, direction)
        else {
            continue;
        };
        annotate(
            annotations,
            &id,
            "MainDataStream+SurfacicReps",
            u64_from_index(support.pos),
            "curve_support_60_line",
            Exactness::ByteExact,
        )?;
        annotations.derived(&id, "geometry.value.origin")?;
        annotations.derived(&id, "geometry.value.direction")?;
        admission.charge()?;
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id,
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(payload)),
            source_object: Some(cgm_source("edge-support", support.tag)?),
        });
    }
    Ok(())
}

pub(super) fn plane_intersection_line(
    origin_a: Point3,
    normal_a: Vector3,
    origin_b: Point3,
    normal_b: Vector3,
) -> Option<(Point3, Vector3)> {
    let direction = normal_a.cross(normal_b);
    let direction_length = direction.x.hypot(direction.y).hypot(direction.z);
    if !direction_length.is_finite() || direction_length == 0.0 {
        return None;
    }
    let direction = direction.scale(1.0 / direction_length);
    let d_a = normal_a.dot(Vector3::new(origin_a.x, origin_a.y, origin_a.z));
    let d_b = normal_b.dot(Vector3::new(origin_b.x, origin_b.y, origin_b.z));
    let numerator = Vector3::new(
        d_a * normal_b.x - d_b * normal_a.x,
        d_a * normal_b.y - d_b * normal_a.y,
        d_a * normal_b.z - d_b * normal_a.z,
    );
    let scaled_origin = numerator.cross(direction);
    let origin = Point3::new(
        scaled_origin.x / direction_length,
        scaled_origin.y / direction_length,
        scaled_origin.z / direction_length,
    );
    origin.is_finite().then_some((origin, direction))
}

pub(super) fn plane_for_face(
    ir: &CadIr,
    bindings: &[(SurfaceId, bool, usize)],
    surface_indices: &HashMap<SurfaceId, usize>,
    face: usize,
) -> Option<(cadmpeg_ir::math::Point3, Vector3)> {
    let (surface_id, _, _) = bindings.get(face)?;
    let surface = ir
        .geometry
        .surfaces
        .get(*surface_indices.get(surface_id)?)?;
    match &surface.geometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)) => {
            let origin = plane_surface.origin().get();
            let normal = plane_surface.frame().axis().as_raw();
            Some((origin, *normal))
        }
        _ => None,
    }
}

fn snap_sphere_pole_azimuths(
    sphere_surface: &cadmpeg_ir::geometry::analytic::SphereSurface,
    start: Point3,
    end: Point3,
    uv: &mut [Point2; 2],
) {
    let center = sphere_surface.center().get();
    let axis = *sphere_surface.frame().axis().as_raw();
    let radius = sphere_surface.radius().get();
    let poles = [
        center.translated(axis, radius),
        center.translated(axis, -radius),
    ];
    let pole_tol = radius.abs() * EPS_STANDARD_DECODE_COARSE_GEOMETRY;
    let is_start_pole = poles.iter().any(|pole| start.distance(*pole) <= pole_tol);
    let is_end_pole = poles.iter().any(|pole| end.distance(*pole) <= pole_tol);
    if is_start_pole && !is_end_pole {
        uv[0].u = uv[1].u;
    } else if is_end_pole && !is_start_pole {
        uv[1].u = uv[0].u;
    }
}

#[cfg(test)]
mod incidence_tests {
    use super::circle_axis_from_carrier;
    use cadmpeg_ir::geometry::analytic::PlaneSurface;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::units::FinitePoint3;
    use cadmpeg_ir::units::OrthonormalFrame3;

    #[test]
    fn circle_axis_admits_binary32_coordinate_roundoff_far_from_origin() {
        const AXIS_TOLERANCE: f64 = 1.0e-12;
        let plane = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(PlaneSurface::new(
            FinitePoint3::new(Point3::new(1500.0, 2000.0, 500.0)).expect("plane origin"),
            OrthonormalFrame3::IDENTITY,
        )));
        let center_rounded = Point3::new(1500.0, 2000.0, 500.0 + 1.0e-4);
        let axis = circle_axis_from_carrier(center_rounded, 12.0, &plane)
            .expect("binary32 roundoff should remain incident");
        assert!((axis.as_raw().z - 1.0).abs() < AXIS_TOLERANCE);

        let center_far = Point3::new(1500.0, 2000.0, 500.1);
        assert!(circle_axis_from_carrier(center_far, 12.0, &plane).is_none());
    }

    #[test]
    fn sphere_pole_azimuth_snaps_only_actual_pole_endpoints() {
        use cadmpeg_ir::geometry::analytic::SphereSurface;
        use cadmpeg_ir::math::Point2;
        use cadmpeg_ir::math::Vector3;

        let sphere = SphereSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0e-2,
        )
        .expect("small sphere");
        let north_pole = Point3::new(0.0, 0.0, 1.0e-2);
        let nonsingular = Point3::new(1.0e-2 * 0.5_f64.cos(), 0.0, 1.0e-2 * 0.5_f64.sin());
        let mut uv_pole_start = [Point2::new(1.23, 1.57), Point2::new(0.45, 0.5)];
        super::snap_sphere_pole_azimuths(&sphere, north_pole, nonsingular, &mut uv_pole_start);
        assert!((uv_pole_start[0].u - 0.45).abs() < 1.0e-12);
        assert!((uv_pole_start[1].u - 0.45).abs() < 1.0e-12);

        // Nonsingular points near the pole (0.5 deg away on radius 1e-2: distance ~8.7e-5 > 1e-8)
        // must keep their distinct azimuths instead of snapping.
        let near_pole = Point3::new(1.0e-2 * 0.01_f64, 0.0, 1.0e-2 * (1.0 - 0.00005));
        let mut uv_nonsingular = [Point2::new(0.0, 1.56), Point2::new(1.1, 0.5)];
        super::snap_sphere_pole_azimuths(&sphere, near_pole, nonsingular, &mut uv_nonsingular);
        assert!((uv_nonsingular[0].u - 0.0).abs() < 1.0e-12);
        assert!((uv_nonsingular[1].u - 1.1).abs() < 1.0e-12);
    }
}

#[cfg(test)]
mod edge_curve_miss_tests {
    use super::{attach_free_vertices, state_edge_curve_misses};
    use crate::families::FamilyEntityAdmission;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::geometry::analytic::LineCurve;
    use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::ids::{CurveId, EdgeId, PointId, VertexId};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::topology::{Edge, EdgeCarrier, EdgeEnds, Point, Vertex};
    use cadmpeg_ir::units::FinitePoint3;
    use cadmpeg_ir::AnnotationBuilder;

    fn line_edge_ir(end: Point3) -> CadIr {
        let mut ir = CadIr::empty();
        let start_point = PointId::mint("catia:test:point#start").expect("point id");
        let end_point = PointId::mint("catia:test:point#end").expect("point id");
        let start_vertex = VertexId::mint("catia:test:vertex#start").expect("vertex id");
        let end_vertex = VertexId::mint("catia:test:vertex#end").expect("vertex id");
        let curve = CurveId::mint("catia:test:curve#line").expect("curve id");
        let edge = EdgeId::mint("catia:test:edge#line").expect("edge id");
        ir.geometry.points.push(Point::new(
            start_point.clone(),
            FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).expect("start"),
            None,
        ));
        ir.geometry.points.push(Point::new(
            end_point.clone(),
            FinitePoint3::new(end).expect("end"),
            None,
        ));
        ir.geometry.vertices.push(Vertex {
            id: start_vertex.clone(),
            point: start_point,
            tolerance: None,
        });
        ir.geometry.vertices.push(Vertex {
            id: end_vertex.clone(),
            point: end_point,
            tolerance: None,
        });
        ir.geometry.curves.push(Curve {
            id: curve.clone(),
            parameter_range: None,
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
                LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0))
                    .expect("line"),
            )),
            source_object: None,
        });
        ir.geometry.edges.push(Edge {
            id: edge,
            ends: Some(EdgeEnds::new(start_vertex, end_vertex)),
            carrier: EdgeCarrier::new(Some(curve), Some([0.0, 1.0])).expect("range"),
            tolerance: None,
        });
        ir
    }

    fn decode_context<'a>(arena: &'a DecodeArena, policy: &'a DecodePolicy) -> DecodeContext<'a> {
        DecodeContext::from_root_bytes(&[0], arena, policy)
            .expect("fixture fits the input limit")
            .0
    }

    /// The edge of a line that ends at `end`, after its misses are stated, and
    /// the number of losses.
    fn stated_edge(end: Point3) -> (Edge, usize) {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let ctx = decode_context(&arena, &policy);
        let mut ir = line_edge_ir(end);
        let mut annotations = AnnotationBuilder::new();
        let mut refusal = crate::nurbs::LaneRefusals::new();
        state_edge_curve_misses(&ctx, &mut ir, &mut annotations, &mut refusal).expect("evaluate");
        (ir.geometry.edges.remove(0), refusal.note_count())
    }

    #[test]
    fn an_edge_on_its_vertices_states_no_tolerance() {
        let (edge, losses) = stated_edge(Point3::new(1.0, 0.0, 0.0));
        assert_eq!((edge.tolerance, losses), (None, 0));
        assert!(edge.param_range().is_some());
    }

    #[test]
    fn a_small_vertex_miss_becomes_the_edge_tolerance() {
        let (edge, losses) = stated_edge(Point3::new(1.02, 0.0, 0.0));
        let tolerance = edge.tolerance.expect("edge tolerance").get();
        assert!((tolerance - 0.02).abs() < 1e-12);
        assert!(edge.param_range().is_some());
        assert_eq!(losses, 1);
    }

    #[test]
    fn a_large_vertex_miss_keeps_the_curve_without_a_range() {
        let (edge, losses) = stated_edge(Point3::new(3.0, 0.0, 0.0));
        assert!(edge.curve().is_some());
        assert_eq!((edge.param_range(), edge.tolerance), (None, None));
        assert_eq!(losses, 1);
    }

    #[test]
    fn attach_free_vertices_emits_the_unbound_points_body() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let ctx = decode_context(&arena, &policy);
        let mut ir = line_edge_ir(Point3::new(1.0, 0.0, 0.0));
        let mut annotations = AnnotationBuilder::new();
        let mut admission = FamilyEntityAdmission::new(&ctx);
        attach_free_vertices(&mut ir, &mut annotations, &mut admission).expect("attach");
        let [body] = ir.geometry.bodies.as_slice() else {
            panic!("one unbound-points body");
        };
        assert_eq!(body.kind, cadmpeg_ir::topology::BodyKind::Wire);
        assert!(body.id.as_str().contains("unbound-points"));
        assert_eq!(ir.geometry.shells[0].free_vertices().count(), 2);
    }
}
