// SPDX-License-Identifier: Apache-2.0
//! Placed carriers, topology-bound plane transfer, and face orientations.

use crate::container::SectionRole;
use crate::feature::schema::SchemaClass;

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, SurfaceId, UnknownId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::{AnnotationBuilder, Exactness, SourceObjectAssociation};

use crate::container::ContainerScan;
use crate::decode::source_carriers::SourceUnitCarriers;
use crate::legacy_geometry::LegacySurfaceNamespace;
use crate::topology::HalfEdgeId;
use crate::vecmath::{dot, normalize, unit_length};

use super::super::native::annotate;
use super::super::sketch_transfer::recipe::FeatureSchemaClasses;
use super::super::surfaces::NativeSurfaceNamespaces;

use super::super::uniqueness::{exactly_one, ExactIdPositions, UniqueById};
use super::equations::{
    CarrierEquation, ConeEquation, CylinderEquation, PlaneEquation, SphereEquation, TorusEquation,
};
use super::pcurves::{ModelSurfaceIndex, NamedSurfaces};
use super::planes::{
    agreed_plane, agreed_topology_bound_plane, analytic_boundary_line, analytic_curve_plane,
    placed_planes, topology_bound_plane,
};
use super::vertices::{solved_topological_vertices, VisibleModelCurves};

const EPS_AGREE: f64 = 1.0e-9;
const EPS_NEAR_ZERO: f64 = 1.0e-12;
const EPS_TWIN_CONSTANT: f64 = 1.0e-9;

fn existing_plane_agrees_with_topology(
    geometry: &SurfaceGeometry,
    topology: PlaneEquation,
) -> Option<bool> {
    match geometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)) => {
            let origin = plane_surface.origin().get();
            let normal = plane_surface.frame().axis().as_raw();
            Some(
                agreed_plane(&[
                    PlaneEquation {
                        origin: [origin.x, origin.y, origin.z],
                        normal: [normal.x, normal.y, normal.z],
                    },
                    topology,
                ])
                .is_some(),
            )
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. }) => None,
        _ => Some(false),
    }
}

pub(in crate::decode) fn transfer_topology_bound_planes(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    nurbs_endpoint_witnesses: &BTreeSet<CurveId>,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<usize, cadmpeg_core::CodecError> {
    let carriers = placed_carriers(ctx, scan, ir, source_carriers)?;
    let solved_vertices = solved_topological_vertices(
        ctx,
        scan,
        ir,
        &carriers,
        nurbs_endpoint_witnesses,
        source_carriers,
    )?;
    let vertex_faces =
        crate::topology::vertex_incident_faces(&scan.topology.vertices, &scan.topology.half_edges);
    let unique_rows = crate::identity::uniquely_identified_rows(&scan.surfaces.rows, |row| row.id);
    let mut unique_curve_ids = BTreeSet::new();
    for row in crate::identity::uniquely_identified_rows(&scan.curves.topology_rows, |row| row.id) {
        unique_curve_ids.insert(row.id);
    }
    let mut face_points = topology_bound_face_points(&solved_vertices, &vertex_faces);
    let mut face_loops = BTreeMap::<_, Vec<_>>::new();
    for lp in &scan.topology.loops {
        face_loops.entry(lp.face_id()).or_default().push(lp);
    }
    let model_curves = VisibleModelCurves::new(&ir.geometry.curves);
    let mut visible_surfaces = BTreeMap::<u32, Vec<usize>>::new();
    for (index, surface) in ir.geometry.surfaces.iter().enumerate() {
        if let Some(face_id) =
            crate::identity::numbered_identity(surface.id.as_str(), "creo:visibgeom:surface#")
        {
            visible_surfaces.entry(face_id).or_default().push(index);
        }
    }
    let mut transferred = 0;
    for row in unique_rows
        .into_iter()
        .filter(|row| row.kind == crate::surface::SurfaceKind::Plane)
    {
        let id = crate::identity::compose_checked::<SurfaceId>(
            &crate::identity::VISIBGEOM_SURFACE,
            row.id,
        )?;
        let points = face_points.remove(&row.id).unwrap_or_default();
        let mut boundary_curves = Vec::new();
        for half_edge in face_loops
            .get(&std::num::NonZeroU32::new(row.id))
            .into_iter()
            .flatten()
            .flat_map(|lp| lp.half_edges().iter())
        {
            if unique_curve_ids.contains(&half_edge.curve_id) {
                if let Some(curve) = model_curves.unique(&ir.geometry.curves, half_edge.curve_id) {
                    boundary_curves.push(source_carriers.curve_geometry(curve));
                }
            }
        }
        let mut curve_planes = Vec::new();
        for geometry in &boundary_curves {
            if let Some(plane) = analytic_curve_plane(geometry) {
                curve_planes.push(plane);
            }
        }
        let lines = boundary_curves
            .iter()
            .filter_map(|geometry| analytic_boundary_line(geometry));
        let Some(plane) = agreed_topology_bound_plane(points, curve_planes, lines) else {
            continue;
        };
        let existing = visible_surfaces.get(&row.id).map_or(&[][..], Vec::as_slice);
        let existing_count = existing.len();
        if existing_count != 0 {
            let conflict = existing_count != 1
                || existing_plane_agrees_with_topology(
                    source_carriers.surface_geometry(&ir.geometry.surfaces[existing[0]]),
                    plane,
                ) == Some(false);
            if !conflict {
                continue;
            }
            source_carriers.remove_surface(&id);
            for &index in existing {
                ir.geometry.surfaces[index].geometry =
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                        record: geometry_section_record(scan, row.offset)?,
                    });
            }
            annotate(
                annotations,
                &id,
                "VisibGeom",
                cadmpeg_core::decode::u64_from_index(row.offset),
                if existing_count == 1 {
                    "conflicting_topology_plane_carrier"
                } else {
                    "duplicate_topology_plane_carrier"
                },
                Exactness::Unknown,
            )?;
            continue;
        }
        let normal = Vector3::from(plane.normal);
        let Ok(plane_surface) = cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::from(plane.origin),
            normal,
            cadmpeg_ir::geometry::derive_reference_direction(normal),
        ) else {
            continue;
        };
        source_carriers.mark_topology_bound_plane(id.clone());
        annotate(
            annotations,
            &id,
            "VisibGeom",
            cadmpeg_core::decode::u64_from_index(row.offset),
            "plane_topology_boundary",
            Exactness::Derived,
        )?;
        ctx.charge_entities(1, "admit Creo model surfaces")?;
        source_carriers.admit_surface(
            ctx,
            ir,
            Surface {
                id,
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)),
                source_object: Some(SourceObjectAssociation {
                    geometry_role: None,
                    format: cadmpeg_ir::codec_id!("creo"),
                    object_id: crate::identity::source_object_id_checked(format_args!(
                        "VisibGeom:{}",
                        row.id
                    ))?,
                    instance_path: Vec::new(),
                }),
            },
        )?;
        transferred += 1;
    }
    Ok(transferred)
}

/// Transfer cylinder carriers proved by the analytic boundary curves of a
/// topology face that has no surface row.
pub(in crate::decode) fn transfer_topology_bound_cylinders(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    nurbs_endpoint_witnesses: &BTreeSet<CurveId>,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<usize, cadmpeg_core::CodecError> {
    let carriers = placed_carriers(ctx, scan, ir, source_carriers)?;
    let solved_vertices = solved_topological_vertices(
        ctx,
        scan,
        ir,
        &carriers,
        nurbs_endpoint_witnesses,
        source_carriers,
    )?;
    let model_curves = VisibleModelCurves::new(&ir.geometry.curves);
    let mut face_loops = BTreeMap::<u32, Vec<_>>::new();
    for lp in &scan.topology.loops {
        if let Some(face_id) = lp.face_id() {
            face_loops.entry(face_id.get()).or_default().push(lp);
        }
    }
    let mut existing_any = BTreeSet::new();
    let mut existing_visible = BTreeMap::<u32, Vec<usize>>::new();
    for (index, surface) in ir.geometry.surfaces.iter().enumerate() {
        for prefix in [
            "creo:visibgeom:surface#",
            "creo:novisgeom:surface#",
            "creo:actdatums:surface#",
        ] {
            if let Some(id) = crate::identity::numbered_identity(surface.id.as_str(), prefix) {
                existing_any.insert(id);
                if prefix == "creo:visibgeom:surface#" {
                    existing_visible.entry(id).or_default().push(index);
                }
            }
        }
    }
    let incidence: BTreeMap<HalfEdgeId, _> = scan
        .topology
        .half_edge_vertex_incidence
        .iter()
        .map(|binding| (binding.half_edge, binding))
        .collect();
    let edge_vertices =
        crate::topology::edge_start_vertex_pairs(&scan.topology.half_edge_vertex_incidence);
    let mut transferred = 0;
    for (face_id, loops) in face_loops {
        let existing_indices = existing_visible
            .get(&face_id)
            .map_or(&[][..], Vec::as_slice);
        let replace_unknown = match existing_indices {
            [] => false,
            [index] => matches!(
                source_carriers.surface_geometry(&ir.geometry.surfaces[*index]),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
            ),
            _ => continue,
        };
        if existing_any.contains(&face_id) && !replace_unknown {
            continue;
        }
        let mut boundary = BTreeMap::new();
        let mut complete = true;
        for half_edge in loops.iter().flat_map(|lp| lp.half_edges().iter()) {
            if boundary.contains_key(&half_edge.curve_id) {
                continue;
            }
            let Some(curve) = model_curves.unique(&ir.geometry.curves, half_edge.curve_id) else {
                complete = false;
                break;
            };
            boundary.insert(half_edge.curve_id, source_carriers.curve_geometry(curve));
        }
        if !complete || boundary.len() < 3 {
            continue;
        }
        let Some(frame) = topology_bound_cylinder_frame(
            scan,
            face_id,
            &boundary,
            &solved_vertices,
            &edge_vertices,
        ) else {
            continue;
        };
        let TopologyBoundCylinderFrame {
            origin,
            axis,
            reference,
            radius,
        } = frame;
        let Ok(cylinder) = cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
            Point3::from(origin),
            Vector3::from(axis),
            Vector3::from(reference),
            radius,
        ) else {
            continue;
        };
        let geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder));
        let id = crate::identity::compose_checked::<SurfaceId>(
            &crate::identity::VISIBGEOM_SURFACE,
            face_id,
        )?;
        let reversed = if replace_unknown {
            let Some(row) =
                crate::identity::uniquely_identified_rows(&scan.surfaces.rows, |row| row.id)
                    .into_iter()
                    .find(|row| row.id == face_id)
            else {
                continue;
            };
            source_carriers.replace_surface_geometry(
                ctx,
                &mut ir.geometry.surfaces[existing_indices[0]],
                geometry,
            )?;
            row.reversed
        } else {
            let Some(reversed) = topology_bound_cylinder_reversed(
                face_id,
                &loops,
                &geometry,
                scan,
                &boundary,
                &solved_vertices,
                &incidence,
            ) else {
                continue;
            };
            ctx.charge_entities(1, "admit Creo model surfaces")?;
            source_carriers.admit_surface(
                ctx,
                ir,
                Surface {
                    id: id.clone(),
                    geometry,
                    source_object: Some(SourceObjectAssociation {
                        geometry_role: None,
                        format: cadmpeg_ir::codec_id!("creo"),
                        object_id: crate::identity::source_object_id_checked(format_args!(
                            "VisibGeom:{face_id}"
                        ))?,
                        instance_path: Vec::new(),
                    }),
                },
            )?;
            reversed
        };
        source_carriers.mark_topology_bound_cylinder(id.clone(), reversed);
        annotate(
            annotations,
            &id,
            "VisibGeom",
            0,
            "cylinder_topology_boundary",
            Exactness::Derived,
        )?;
        transferred += 1;
    }
    Ok(transferred)
}

fn rotate_about_axis(vector: [f64; 3], axis: [f64; 3], angle: f64) -> [f64; 3] {
    let cosine = angle.cos();
    let sine = angle.sin();
    let cross = <[f64; 3]>::from(Vector3::from(axis).cross(Vector3::from(vector)));
    let axial = dot(axis, vector);
    std::array::from_fn(|index| {
        vector[index] * cosine + cross[index] * sine + axis[index] * axial * (1.0 - cosine)
    })
}

#[derive(Clone, Copy)]
struct TopologyBoundCylinderFrame {
    origin: [f64; 3],
    axis: [f64; 3],
    reference: [f64; 3],
    radius: f64,
}

fn topology_bound_cylinder_frame(
    scan: &ContainerScan,
    face_id: u32,
    boundary: &BTreeMap<u32, &CurveGeometry>,
    solved_vertices: &BTreeMap<u32, [f64; 3]>,
    edge_vertices: &BTreeMap<u32, [std::num::NonZeroU32; 2]>,
) -> Option<TopologyBoundCylinderFrame> {
    let mut circles = Vec::new();
    let mut lines = Vec::new();
    for (&curve_id, geometry) in boundary {
        match geometry {
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) => {
                let center = circle.center().get();
                circles.push((
                    [center.x, center.y, center.z],
                    unit_length(*circle.frame().axis()),
                    circle.radius().get(),
                ));
            }
            CurveGeometry::Solved(SolvedCurveGeometry::Line(_)) => {
                lines.push((curve_id, analytic_boundary_line(geometry)?));
            }
            _ => return None,
        }
    }
    if circles.len() < 2 || lines.is_empty() {
        return None;
    }
    let (center0, base_axis, radius) = circles[0];
    if !radius.is_finite() || radius <= EPS_NEAR_ZERO {
        return None;
    }
    let scale = center0
        .into_iter()
        .chain(base_axis)
        .map(f64::abs)
        .fold(radius.max(1.0), f64::max);
    for &(center, axis, circle_radius) in &circles {
        (dot(axis, base_axis).abs() >= 1.0 - EPS_AGREE).then_some(())?;
        ((circle_radius - radius).abs() <= EPS_AGREE * scale).then_some(())?;
        let offset: [f64; 3] = std::array::from_fn(|index| center[index] - center0[index]);
        let axial = dot(offset, base_axis);
        let transverse: [f64; 3] =
            std::array::from_fn(|index| offset[index] - axial * base_axis[index]);
        (dot(transverse, transverse).sqrt() <= EPS_AGREE * scale).then_some(())?;
    }
    circles
        .iter()
        .any(|(center, _, _)| {
            let offset: [f64; 3] = std::array::from_fn(|index| center[index] - center0[index]);
            dot(offset, base_axis).abs() > EPS_AGREE * scale
        })
        .then_some(())?;
    for &(_, line) in &lines {
        (dot(line.direction, base_axis).abs() >= 1.0 - EPS_AGREE).then_some(())?;
        let offset: [f64; 3] = std::array::from_fn(|index| line.origin[index] - center0[index]);
        let axial = dot(offset, base_axis);
        let transverse: [f64; 3] =
            std::array::from_fn(|index| offset[index] - axial * base_axis[index]);
        let distance = dot(transverse, transverse).sqrt();
        ((distance - radius).abs() <= EPS_AGREE * scale).then_some(())?;
    }
    let mut chart: Option<TopologyBoundCylinderFrame> = None;
    for &(curve_id, _) in &lines {
        let paths: Vec<_> = scan
            .curves
            .pcurves
            .iter()
            .filter(|path| {
                path.curve_id == curve_id
                    && path
                        .faces
                        .iter()
                        .flatten()
                        .any(|face| face.get() == face_id)
            })
            .collect();
        for path in paths {
            let side = path
                .faces
                .iter()
                .position(|face| face.map(std::num::NonZero::get) == Some(face_id))?;
            let endpoints = if side == 0 {
                path.face_0_endpoints
            } else {
                path.face_1_endpoints
            };
            let [first, second] = endpoints;
            let parameter_scale = first[0]
                .abs()
                .max(second[0].abs())
                .max(first[1].abs())
                .max(second[1].abs())
                .max(1.0);
            ((first[0] - second[0]).abs() <= EPS_AGREE * parameter_scale).then_some(())?;
            ((first[1] - second[1]).abs() > EPS_AGREE * parameter_scale).then_some(())?;
            let reversed_directions =
                crate::identity::uniquely_identified_rows(&scan.curves.topology_rows, |row| row.id)
                    .into_iter()
                    .find(|row| row.id == curve_id)
                    .is_some_and(|row| row.directions == [0xf6, 0x01]);
            let [start_vertex, end_vertex] = *edge_vertices.get(&curve_id)?;
            let [start_vertex, end_vertex] = if reversed_directions {
                [end_vertex, start_vertex]
            } else {
                [start_vertex, end_vertex]
            };
            let start = *solved_vertices.get(&start_vertex.get())?;
            let end = *solved_vertices.get(&end_vertex.get())?;
            let displacement: [f64; 3] = std::array::from_fn(|index| end[index] - start[index]);
            let delta_axis = dot(displacement, base_axis);
            let delta_v = second[1] - first[1];
            (delta_axis.abs() > EPS_AGREE * scale).then_some(())?;
            let axis = if delta_axis * delta_v > 0.0 {
                base_axis
            } else {
                base_axis.map(|value| -value)
            };
            let offset: [f64; 3] = std::array::from_fn(|index| start[index] - center0[index]);
            let axial = dot(offset, axis);
            let radial_vector: [f64; 3] =
                std::array::from_fn(|index| offset[index] - axial * axis[index]);
            let radial = normalize(radial_vector)?;
            let reference = rotate_about_axis(radial, axis, -first[0]);
            let reference = normalize(reference)?;
            let origin: [f64; 3] =
                std::array::from_fn(|index| center0[index] + axis[index] * (axial - first[1]));
            let candidate = TopologyBoundCylinderFrame {
                origin,
                axis,
                reference,
                radius,
            };
            if let Some(previous) = chart {
                let agree = |left: [f64; 3], right: [f64; 3]| {
                    (0..3).all(|index| (left[index] - right[index]).abs() <= EPS_AGREE * scale)
                };
                (agree(candidate.origin, previous.origin)
                    && agree(candidate.axis, previous.axis)
                    && agree(candidate.reference, previous.reference))
                .then_some(())?;
            } else {
                chart = Some(candidate);
            }
            let transverse = <[f64; 3]>::from(Vector3::from(axis).cross(Vector3::from(reference)));
            let predicted: [f64; 3] = std::array::from_fn(|index| {
                reference[index] * first[0].cos() + transverse[index] * first[0].sin()
            });
            let residual = dot(radial, predicted);
            ((residual - 1.0).abs() <= EPS_AGREE).then_some(())?;
            let start_v = dot(
                std::array::from_fn(|index| start[index] - origin[index]),
                axis,
            );
            let end_v = dot(
                std::array::from_fn(|index| end[index] - origin[index]),
                axis,
            );
            ((start_v - first[1]).abs() <= EPS_AGREE * scale
                && (end_v - second[1]).abs() <= EPS_AGREE * scale)
                .then_some(())?;
        }
    }
    chart
}

fn uv_agrees(first: [f64; 2], second: [f64; 2]) -> bool {
    let scale = first[0]
        .abs()
        .max(second[0].abs())
        .max(first[1].abs())
        .max(second[1].abs())
        .max(1.0);
    let mut delta = first[0] - second[0];
    delta -= (delta / std::f64::consts::TAU).round() * std::f64::consts::TAU;
    delta.abs() <= 1.0e-5 * scale && (first[1] - second[1]).abs() <= 1.0e-5 * scale
}

fn surface_uv(geometry: &SurfaceGeometry, point: [f64; 3]) -> Option<[f64; 2]> {
    let uv = cadmpeg_ir::eval::analytic_surface_parameters(geometry, Point3::from(point))?.get();
    Some([uv.u, uv.v])
}

fn topology_bound_cylinder_reversed(
    face_id: u32,
    loops: &[&crate::topology::Loop],
    geometry: &SurfaceGeometry,
    scan: &ContainerScan,
    boundary: &BTreeMap<u32, &CurveGeometry>,
    solved_vertices: &BTreeMap<u32, [f64; 3]>,
    incidence: &BTreeMap<HalfEdgeId, &crate::topology::HalfEdgeVertexIncidence>,
) -> Option<bool> {
    let mut total_twice_area: f64 = 0.0;
    let mut scale = 1.0_f64;
    for lp in loops {
        let mut polygon: Vec<[f64; 2]> = Vec::new();
        for half_edge in lp.half_edges() {
            let binding = incidence.get(half_edge)?;
            let start = *solved_vertices.get(&binding.start_vertex_id.get())?;
            let end = *solved_vertices.get(&binding.end_vertex_id?.get())?;
            let start_uv = surface_uv(geometry, start)?;
            let end_uv = surface_uv(geometry, end)?;
            let paths: Vec<_> = scan
                .curves
                .two_chart_pcurves
                .iter()
                .filter(|path| path.curve_id == half_edge.curve_id && path.faces.contains(&face_id))
                .collect();
            let points = if let [path] = paths.as_slice() {
                let side = path.faces.iter().position(|face| *face == face_id)?;
                let samples: Vec<[f64; 2]> =
                    path.samples.iter().map(|sample| sample[side]).collect();
                let first = *samples.first()?;
                let last = *samples.last()?;
                let forward = uv_agrees(first, start_uv) && uv_agrees(last, end_uv);
                let reversed = uv_agrees(first, end_uv) && uv_agrees(last, start_uv);
                if forward {
                    samples
                } else if reversed {
                    samples.into_iter().rev().collect()
                } else {
                    return None;
                }
            } else {
                matches!(
                    boundary.get(&half_edge.curve_id)?,
                    CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
                )
                .then_some(())?;
                vec![start_uv, end_uv]
            };
            for mut point in points {
                if let Some(previous) = polygon.last() {
                    let mut delta = point[0] - previous[0];
                    delta -= (delta / std::f64::consts::TAU).round() * std::f64::consts::TAU;
                    point[0] = previous[0] + delta;
                }
                polygon.push(point);
            }
        }
        if polygon.len() < 3 {
            return None;
        }
        let mut twice_area: f64 = 0.0;
        for index in 0..polygon.len() {
            let [first_u, first_v] = polygon[index];
            let [second_u, second_v] = polygon[(index + 1) % polygon.len()];
            twice_area += first_u * second_v - second_u * first_v;
        }
        for value in polygon.iter().flatten() {
            scale = scale.max(value.abs());
        }
        total_twice_area += twice_area;
    }
    (total_twice_area.abs() > EPS_AGREE * scale * scale).then_some(total_twice_area > 0.0)
}

/// Solved vertex points of each face, in vertex-identifier order.
fn topology_bound_face_points(
    solved_vertices: &BTreeMap<u32, [f64; 3]>,
    vertex_faces: &BTreeMap<std::num::NonZeroU32, BTreeSet<u32>>,
) -> BTreeMap<u32, Vec<[f64; 3]>> {
    let mut points = BTreeMap::<u32, Vec<[f64; 3]>>::new();
    for (vertex_id, point) in solved_vertices {
        let Some(faces) =
            std::num::NonZeroU32::new(*vertex_id).and_then(|id| vertex_faces.get(&id))
        else {
            continue;
        };
        for face_id in faces {
            points.entry(*face_id).or_default().push(*point);
        }
    }
    points
}

/// Charges the surface carriers of the non-visible geometry namespace, whose
/// visibility no record of the document states.
pub(in crate::decode) fn report_non_visible_carriers(
    ir: &CadIr,
    transfer_losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    let prefix = LegacySurfaceNamespace::NonVisible.source_prefix();
    let count = ir
        .geometry
        .surfaces
        .iter()
        .filter_map(|surface| surface.source_object.as_ref())
        .filter(|source| {
            source.format == cadmpeg_ir::codec_id!("creo")
                && source.object_id.as_str().starts_with(prefix)
        })
        .count();
    if count > 0 {
        transfer_losses.push(
            crate::loss::CreoLossCode::NonVisibleCarrierVisibilityNotStated.note(format!(
                "{count} surface carrier(s) of the non-visible geometry namespace state their visibility only in their source object id"
            )),
        );
    }
}

pub(in crate::decode) fn retain_unresolved_surface_carriers(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<(), cadmpeg_core::CodecError> {
    let mut surface_ids = ExactIdPositions::new(
        ir.geometry
            .surfaces
            .iter()
            .map(|surface| surface.id.as_str()),
    );
    for (rows, namespace) in [
        (&scan.surfaces.rows, LegacySurfaceNamespace::Visible),
        (
            &scan.surfaces.nonvisible_rows,
            LegacySurfaceNamespace::NonVisible,
        ),
    ] {
        for row in crate::identity::uniquely_identified_rows(rows, |row| row.id) {
            let identity_namespace = match namespace {
                LegacySurfaceNamespace::Visible => &crate::identity::VISIBGEOM_SURFACE,
                LegacySurfaceNamespace::NonVisible => &crate::identity::NOVISGEOM_SURFACE,
            };
            let id = crate::identity::compose_checked::<SurfaceId>(identity_namespace, row.id)?;
            if surface_ids.contains(id.as_str()) {
                continue;
            }
            annotate(
                annotations,
                &id,
                if namespace.is_visible() {
                    "VisibGeom"
                } else {
                    "NovisGeom"
                },
                cadmpeg_core::decode::u64_from_index(row.offset),
                if namespace.is_visible() {
                    "unresolved_visible_surface_carrier"
                } else {
                    "unresolved_nonvisible_surface_carrier"
                },
                Exactness::Unknown,
            )?;
            ctx.charge_entities(1, "admit Creo model surfaces")?;
            surface_ids.admit(id.as_str(), ir.geometry.surfaces.len());
            source_carriers.admit_surface(
                ctx,
                ir,
                Surface {
                    id,
                    geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                        record: geometry_section_record(scan, row.offset)?,
                    }),
                    source_object: Some(SourceObjectAssociation {
                        geometry_role: None,
                        format: cadmpeg_ir::codec_id!("creo"),
                        object_id: crate::identity::source_object_id_checked(format_args!(
                            "{}{}",
                            namespace.source_prefix(),
                            row.id
                        ))?,
                        instance_path: Vec::new(),
                    }),
                },
            )?;
        }
    }
    let mut curve_ids =
        ExactIdPositions::new(ir.geometry.curves.iter().map(|curve| curve.id.as_str()));
    let joined_topology_rows: Vec<_> = scan.curves.joined_topology_rows().cloned().collect();
    for row in crate::identity::uniquely_identified_rows(&joined_topology_rows, |row| row.id) {
        let (curve_namespace, section_name) = scan.curves.curve_namespace(row.id);
        let id = crate::identity::compose_checked::<CurveId>(curve_namespace, row.id)?;
        if curve_ids.contains(id.as_str()) {
            continue;
        }
        annotate(
            annotations,
            &id,
            section_name,
            cadmpeg_core::decode::u64_from_index(row.offset),
            if section_name == "NovisGeom" {
                "unresolved_nonvisible_curve_carrier"
            } else {
                "unresolved_visible_curve_carrier"
            },
            Exactness::Unknown,
        )?;
        ctx.charge_entities(1, "admit Creo model curves")?;
        curve_ids.admit(id.as_str(), ir.geometry.curves.len());
        source_carriers.admit_curve(
            ctx,
            ir,
            Curve {
                parameter_range: None,
                id,
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Unknown {
                    record: geometry_section_record(scan, row.offset)?,
                }),
                source_object: Some(SourceObjectAssociation {
                    geometry_role: None,
                    format: cadmpeg_ir::codec_id!("creo"),
                    object_id: crate::identity::source_object_id_checked(format_args!(
                        "{section_name}:{}",
                        row.id
                    ))?,
                    instance_path: Vec::new(),
                }),
            },
        )?;
    }
    Ok(())
}

pub(in crate::decode) fn placed_carriers(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &SourceUnitCarriers,
) -> Result<BTreeMap<u32, CarrierEquation>, cadmpeg_core::CodecError> {
    let mut carriers = BTreeMap::new();
    let namespaces = NativeSurfaceNamespaces::new(scan);
    let model_surfaces = ModelSurfaceIndex::new(&ir.geometry.surfaces);
    for (id, plane) in placed_planes(scan)? {
        carriers.insert(id, CarrierEquation::Plane(plane));
    }
    let rows = scan
        .surfaces
        .rows
        .iter()
        .chain(&scan.surfaces.nonvisible_rows);
    let mut row_ids = BTreeSet::new();
    let mut row_counts = BTreeMap::<u32, usize>::new();
    for row in rows {
        row_ids.insert(row.id);
        match row_counts.entry(row.id) {
            std::collections::btree_map::Entry::Occupied(mut entry) => *entry.get_mut() += 1,
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(1);
            }
        }
    }
    let schema_classes = FeatureSchemaClasses::new(scan);
    for (namespace_rows, parameters) in [
        (&scan.surfaces.rows, &scan.surfaces.parameters),
        (
            &scan.surfaces.nonvisible_rows,
            &scan.surfaces.nonvisible_parameters,
        ),
    ] {
        let parameters = UniqueById::new(parameters, |record| record.surface_id);
        for row in namespace_rows
            .iter()
            .filter(|row| row_counts.get(&row.id) == Some(&1))
        {
            let model_surface = model_surfaces.named(namespaces.prefix(row.id), row.id);
            if let Some(carrier) = positional_cylinder_carrier(
                ctx,
                &schema_classes,
                row,
                &parameters,
                model_surface.and_then(NamedSurfaces::unique),
                source_carriers,
            )? {
                carriers.insert(row.id, carrier);
                continue;
            }
            let surface = match model_surface {
                None => continue,
                Some(NamedSurfaces::Unique(surface)) => surface,
                Some(NamedSurfaces::Duplicate) => {
                    carriers.remove(&row.id);
                    continue;
                }
            };
            if let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)) =
                source_carriers.surface_geometry(surface)
            {
                let origin = plane_surface.origin().get();
                let normal = plane_surface.frame().axis().as_raw();
                let plane = PlaneEquation {
                    origin: [origin.x, origin.y, origin.z],
                    normal: [normal.x, normal.y, normal.z],
                };
                let agreed = match carriers.get(&row.id) {
                    Some(CarrierEquation::Plane(existing)) => agreed_plane(&[*existing, plane]),
                    Some(_) => None,
                    None => Some(plane),
                };
                if let Some(plane) = agreed {
                    carriers.insert(row.id, CarrierEquation::Plane(plane));
                } else {
                    carriers.remove(&row.id);
                }
            } else if let Some(carrier) = surface_carrier(source_carriers.surface_geometry(surface))
            {
                carriers.insert(row.id, carrier);
            }
        }
    }
    for plane in &scan.planes.datum_boundary_planes {
        if namespaces.active_plane(plane.row.id).is_none() {
            continue;
        }
        if let Some(carrier) = model_surfaces
            .named(namespaces.prefix(plane.row.id), plane.row.id)
            .and_then(NamedSurfaces::unique)
            .and_then(|surface| surface_carrier(source_carriers.surface_geometry(surface)))
        {
            carriers.insert(plane.row.id, carrier);
        }
    }
    for datum in &scan.planes.datum_cylinders {
        let Some(surface) = model_surfaces
            .named(namespaces.prefix(datum.id), datum.id)
            .and_then(NamedSurfaces::unique)
        else {
            carriers.remove(&datum.id);
            continue;
        };
        if let Some(carrier) = surface_carrier(source_carriers.surface_geometry(surface)) {
            carriers.insert(datum.id, carrier);
        } else {
            carriers.remove(&datum.id);
        }
    }
    let mut model_surfaces_by_id = BTreeMap::<u32, Vec<&Surface>>::new();
    for surface in &ir.geometry.surfaces {
        let Some(id) = surface
            .id
            .as_str()
            .strip_prefix("creo:visibgeom:surface#")
            .or_else(|| surface.id.as_str().strip_prefix("creo:novisgeom:surface#"))
            .and_then(|id| id.parse().ok())
        else {
            continue;
        };
        let surfaces = match model_surfaces_by_id.entry(id) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => entry.insert(Vec::new()),
        };
        surfaces.push(surface);
    }
    for (id, model_surfaces) in model_surfaces_by_id {
        if row_ids.contains(&id) {
            continue;
        }
        let Some(surface) = exactly_one(model_surfaces.into_iter()) else {
            carriers.remove(&id);
            continue;
        };
        if let Some(carrier) = surface_carrier(source_carriers.surface_geometry(surface)) {
            carriers.insert(id, carrier);
        }
    }
    Ok(carriers)
}

fn positional_cylinder_carrier(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    schema_classes: &FeatureSchemaClasses,
    row: &crate::surface::SurfaceRow,
    parameters: &UniqueById<crate::surface::SurfaceParameterRecord>,
    model_surface: Option<&Surface>,
    source_carriers: &SourceUnitCarriers,
) -> Result<Option<CarrierEquation>, cadmpeg_core::CodecError> {
    if row.kind != crate::surface::SurfaceKind::Cylinder {
        return Ok(None);
    }
    let Some(record) = parameters.get(row.id) else {
        return Ok(None);
    };
    let inline = record.has_inline_non_plane_envelope()
        || record.has_inline_non_plane_local_system_suffix(ctx)?
        || record.selector_corner_interval_cylinder_frame().is_some();
    let round = schema_classes.get(row.feature_id) == Some(SchemaClass::Round);
    if round && !inline {
        return Ok(None);
    }
    if round && inline {
        if let Some(surface) = model_surface {
            if let Some(carrier) = surface_carrier(source_carriers.surface_geometry(surface)) {
                return Ok(Some(carrier));
            }
        }
    }
    let Some(frame) = record.positional_cylinder_frame() else {
        return Ok(None);
    };
    Ok(Some(CarrierEquation::Cylinder(CylinderEquation {
        origin: frame.frame().origin(),
        axis: frame.frame().axis(),
        ref_direction: frame.frame().ref_direction(),
        radius: frame.radius().get(),
    })))
}

pub(in crate::decode) fn surface_carrier(geometry: &SurfaceGeometry) -> Option<CarrierEquation> {
    match geometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)) => {
            let origin = plane_surface.origin().get();
            let normal = plane_surface.frame().axis().as_raw();
            Some(CarrierEquation::Plane(PlaneEquation {
                origin: [origin.x, origin.y, origin.z],
                normal: [normal.x, normal.y, normal.z],
            }))
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) => {
            let origin = cylinder_surface.origin().get();
            let axis = cylinder_surface.frame().axis().as_raw();
            let ref_direction = cylinder_surface.frame().reference().as_raw();
            let radius = cylinder_surface.radius().get();
            Some(CarrierEquation::Cylinder(CylinderEquation {
                origin: [origin.x, origin.y, origin.z],
                axis: [axis.x, axis.y, axis.z],
                ref_direction: [ref_direction.x, ref_direction.y, ref_direction.z],
                radius,
            }))
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere_surface)) => {
            let center = sphere_surface.center().get();
            let ref_direction = sphere_surface.frame().reference().as_raw();
            let radius = sphere_surface.radius().get();
            Some(CarrierEquation::Sphere(SphereEquation {
                center: [center.x, center.y, center.z],
                ref_direction: [ref_direction.x, ref_direction.y, ref_direction.z],
                radius,
            }))
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone_surface)) => {
            let origin = cone_surface.origin().get();
            let axis = cone_surface.frame().axis().as_raw();
            let ref_direction = cone_surface.frame().reference().as_raw();
            let radius = cone_surface.radius().get();
            let ratio = cone_surface.ratio().get();
            let half_angle = cone_surface.half_angle().get();
            Some(CarrierEquation::Cone(ConeEquation::new(
                [origin.x, origin.y, origin.z],
                [axis.x, axis.y, axis.z],
                [ref_direction.x, ref_direction.y, ref_direction.z],
                radius,
                ratio,
                half_angle,
            )?))
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus_surface)) => {
            let center = torus_surface.center().get();
            let axis = torus_surface.frame().axis().as_raw();
            let ref_direction = torus_surface.frame().reference().as_raw();
            let major_radius = torus_surface.major_radius().get();
            let minor_radius = torus_surface.minor_radius().get();
            Some(CarrierEquation::Torus(TorusEquation {
                center: [center.x, center.y, center.z],
                axis: [axis.x, axis.y, axis.z],
                ref_direction: [ref_direction.x, ref_direction.y, ref_direction.z],
                major_radius,
                minor_radius,
            }))
        }
        _ => None,
    }
}

pub(in crate::decode) fn geometry_section_record(
    scan: &ContainerScan,
    offset: usize,
) -> Result<Option<UnknownId>, cadmpeg_core::CodecError> {
    let Some(section) = scan
        .framing
        .sections
        .iter()
        .filter(|section| section.role() == SectionRole::PsbGeometry)
        .find(|section| section.contains(offset))
    else {
        return Ok(None);
    };
    let Some(namespace) = crate::identity::section_namespace(section.name()) else {
        return Ok(None);
    };
    crate::identity::compose_checked(&namespace, section.offset()).map(Some)
}

#[cfg(test)]
mod tests;

fn projected_loop_polygon(
    lp: &crate::topology::Loop,
    plane: PlaneEquation,
    incidence: &BTreeMap<HalfEdgeId, &crate::topology::HalfEdgeVertexIncidence>,
    solved_vertices: &BTreeMap<u32, [f64; 3]>,
) -> Option<Vec<[f64; 2]>> {
    let dropped_axis = (0..3).max_by(|left, right| {
        plane.normal[*left]
            .abs()
            .total_cmp(&plane.normal[*right].abs())
    })?;
    let mut polygon = Vec::new();
    for half_edge in lp.half_edges() {
        let point = incidence
            .get(half_edge)
            .and_then(|binding| solved_vertices.get(&binding.start_vertex_id.get()))?;
        polygon.push(match dropped_axis {
            0 => [point[1], point[2]],
            1 => [point[0], point[2]],
            _ => [point[0], point[1]],
        });
    }
    valid_parameter_polygon(&polygon).then_some(polygon)
}

pub(in crate::decode) fn polygon_strictly_contains(polygon: &[[f64; 2]], point: [f64; 2]) -> bool {
    use cadmpeg_ir::math::{
        planar::{orientation, point_segment_distance},
        Point2,
    };
    use cadmpeg_ir::units::FinitePoint2;
    use std::cmp::Ordering;
    if polygon.len() < 3 {
        return false;
    }
    let point = Point2::new(point[0], point[1]);
    let finite_point = FinitePoint2::new(point);
    let mut inside = false;
    for index in 0..polygon.len() {
        let first = polygon[index];
        let second = polygon[(index + 1) % polygon.len()];
        let first = Point2::new(first[0], first[1]);
        let second = Point2::new(second[0], second[1]);
        let length = (second.u - first.u).hypot(second.v - first.v);
        // A point or edge end that is not finite has no distance to measure.
        let on_edge = match [
            finite_point,
            FinitePoint2::new(first),
            FinitePoint2::new(second),
        ] {
            [Some(point), Some(first), Some(second)] => {
                point_segment_distance(point, first, second) <= EPS_AGREE * length
            }
            _ => false,
        };
        if on_edge {
            return false;
        }
        if (first.v > point.v) != (second.v > point.v) {
            let side = if second.v > first.v {
                Ordering::Greater
            } else {
                Ordering::Less
            };
            if orientation(first, second, point) == Some(side) {
                inside = !inside;
            }
        }
    }
    inside
}

fn segments_intersect(first: [[f64; 2]; 2], second: [[f64; 2]; 2]) -> bool {
    use cadmpeg_ir::math::Point2;
    let points = [first[0], first[1], second[0], second[1]];
    let scale = (0..points.len())
        .flat_map(|first| {
            (first + 1..points.len()).map(move |second| {
                (points[first][0] - points[second][0]).hypot(points[first][1] - points[second][1])
            })
        })
        .fold(0.0_f64, f64::max);
    let [a, b, c, d] = points.map(|point| Point2::new(point[0], point[1]));
    cadmpeg_ir::math::planar::segments_intersect(a, b, c, d, EPS_AGREE * scale)
}

pub(in crate::decode) fn polygon_strictly_contains_polygon(
    outer: &[[f64; 2]],
    inner: &[[f64; 2]],
) -> bool {
    inner
        .iter()
        .copied()
        .all(|point| polygon_strictly_contains(outer, point))
        && (0..inner.len()).all(|index| {
            let inner_edge = [inner[index], inner[(index + 1) % inner.len()]];
            (0..outer.len()).all(|outer_index| {
                let outer_edge = [outer[outer_index], outer[(outer_index + 1) % outer.len()]];
                !segments_intersect(inner_edge, outer_edge)
            })
        })
}

pub(in crate::decode) fn valid_parameter_polygon(polygon: &[[f64; 2]]) -> bool {
    let Some(origin) = polygon.first() else {
        return false;
    };
    if polygon.len() < 3 || polygon.iter().flatten().any(|value| !value.is_finite()) {
        return false;
    }
    let scale = polygon
        .iter()
        .flat_map(|point| (0..2).map(|axis| (point[axis] - origin[axis]).abs()))
        .fold(0.0_f64, f64::max);
    if scale == 0.0 || !scale.is_finite() {
        return false;
    }
    let mut local = Vec::new();
    for point in polygon {
        local.push(cadmpeg_ir::math::Point2::new(
            (point[0] - origin[0]) / scale,
            (point[1] - origin[1]) / scale,
        ));
    }
    cadmpeg_ir::math::planar::polygon_area_twice(&local)
        .is_some_and(|area| area.get().abs() > EPS_NEAR_ZERO)
}

fn ordered_contained_face_loops<'a>(
    mut loops: Vec<&'a crate::topology::Loop>,
    polygons: &[Vec<[f64; 2]>],
) -> Option<Vec<&'a crate::topology::Loop>> {
    if loops.len() < 2 || loops.len() != polygons.len() {
        return None;
    }
    for polygon in polygons {
        if !valid_parameter_polygon(polygon) {
            return None;
        }
    }
    let mut outer = None;
    for index in polygons
        .iter()
        .enumerate()
        .filter(|(candidate, polygon)| {
            polygons.iter().enumerate().all(|(index, inner)| {
                index == *candidate || polygon_strictly_contains_polygon(polygon, inner)
            })
        })
        .map(|(index, _)| index)
    {
        if outer.replace(index).is_some() {
            return None;
        }
    }
    let outer = outer?;
    let selected = loops.remove(outer);
    loops.insert(0, selected);
    Some(loops)
}

pub(in crate::decode) fn ordered_planar_face_loops<'a>(
    loops: Vec<&'a crate::topology::Loop>,
    plane: PlaneEquation,
    incidence: &BTreeMap<HalfEdgeId, &crate::topology::HalfEdgeVertexIncidence>,
    solved_vertices: &BTreeMap<u32, [f64; 3]>,
) -> Option<Vec<&'a crate::topology::Loop>> {
    if loops.len() == 1 {
        return Some(loops);
    }
    let mut polygons = Vec::new();
    for lp in &loops {
        let polygon = projected_loop_polygon(lp, plane, incidence, solved_vertices)?;
        polygons.push(polygon);
    }
    ordered_contained_face_loops(loops, &polygons)
}

pub(in crate::decode) fn ordered_parameter_face_loops<'a>(
    loops: Vec<&'a crate::topology::Loop>,
    polygons: &[Vec<[f64; 2]>],
) -> Option<Vec<&'a crate::topology::Loop>> {
    if loops.len() == 1 {
        return Some(loops);
    }
    ordered_contained_face_loops(loops, polygons)
}

fn face_boundary_plane(
    loops: &[&crate::topology::Loop],
    incidence: &BTreeMap<HalfEdgeId, &crate::topology::HalfEdgeVertexIncidence>,
    solved_vertices: &BTreeMap<u32, [f64; 3]>,
) -> Option<PlaneEquation> {
    topology_bound_plane(loops.iter().flat_map(|lp| {
        lp.half_edges()
            .iter()
            .filter_map(|half_edge| incidence.get(half_edge))
            .filter_map(|binding| solved_vertices.get(&binding.start_vertex_id.get()).copied())
    }))
}

pub(in crate::decode) fn ordered_face_loops<'a>(
    loops: &[&'a crate::topology::Loop],
    plane: Option<PlaneEquation>,
    incidence: &BTreeMap<HalfEdgeId, &crate::topology::HalfEdgeVertexIncidence>,
    solved_vertices: &BTreeMap<u32, [f64; 3]>,
) -> Option<Vec<&'a crate::topology::Loop>> {
    let mut ordered_input = Vec::new();
    ordered_input.extend_from_slice(loops);
    let plane = match plane {
        Some(plane) => Some(plane),
        None => face_boundary_plane(&ordered_input, incidence, solved_vertices),
    };
    if let Some(plane) = plane {
        ordered_planar_face_loops(ordered_input, plane, incidence, solved_vertices)
    } else {
        (ordered_input.len() == 1).then_some(ordered_input)
    }
}

pub(in crate::decode) fn native_face_orientations(scan: &ContainerScan) -> BTreeMap<u32, bool> {
    let mut source_ids = BTreeSet::new();
    for row in scan
        .surfaces
        .rows
        .iter()
        .chain(&scan.surfaces.nonvisible_rows)
    {
        source_ids.insert(row.id);
    }
    let rows = UniqueById::new(
        scan.surfaces
            .rows
            .iter()
            .chain(&scan.surfaces.nonvisible_rows),
        |row| row.id,
    );
    let mut orientations = BTreeMap::new();
    for id in source_ids {
        if let Some(row) = rows.get(id) {
            orientations.insert(id, row.reversed);
        }
    }
    for datum in &scan.planes.datum_cylinders {
        orientations.insert(datum.id, datum.reversed);
    }
    for plane in &scan.planes.datum_boundary_planes {
        if plane.admitted(
            &scan.planes.datum_boundary_planes,
            &scan.surfaces.rows,
            &scan.surfaces.nonvisible_rows,
            &scan.planes.datum_cylinders,
        ) {
            orientations.insert(plane.row.id, plane.row.reversed);
        }
    }
    for (twin, partner) in periodic_twin_partners(scan) {
        if let Some(&reversed) = orientations.get(&partner) {
            orientations.insert(twin, reversed);
        }
    }
    orientations
}

pub(in crate::decode) fn periodic_twin_partners(scan: &ContainerScan) -> BTreeMap<u32, u32> {
    let visible_rows = UniqueById::new(scan.surfaces.rows.iter(), |row| row.id);
    let mut known_ids = BTreeSet::new();
    for row in scan
        .surfaces
        .rows
        .iter()
        .chain(&scan.surfaces.nonvisible_rows)
        .chain(&scan.surfaces.cross_section_rows)
    {
        known_ids.insert(row.id);
    }
    for datum in &scan.planes.datum_cylinders {
        known_ids.insert(datum.id);
    }
    for plane in &scan.planes.datum_boundary_planes {
        known_ids.insert(plane.row.id);
    }
    let mut missing = BTreeSet::new();
    for row in &scan.curves.topology_rows {
        for face in row.faces.into_iter().flatten() {
            if !known_ids.contains(&face.get()) {
                missing.insert(face.get());
            }
        }
    }
    if missing.is_empty() {
        return BTreeMap::new();
    }
    let constant_first = |curve_id: u32, face_id: u32| -> Option<bool> {
        let charts: Vec<_> = scan
            .curves
            .two_chart_pcurves
            .iter()
            .filter(|path| path.curve_id == curve_id)
            .collect();
        if let [path] = charts.as_slice() {
            let side = path.faces.iter().position(|face| *face == face_id)?;
            let values = path.samples.iter().map(|sample| sample[side][0]);
            let mut low = f64::INFINITY;
            let mut high = f64::NEG_INFINITY;
            for value in values {
                if !value.is_finite() {
                    return Some(false);
                }
                low = low.min(value);
                high = high.max(value);
            }
            return Some(high - low <= EPS_TWIN_CONSTANT * high.abs().max(low.abs()).max(1.0));
        }
        let endpoints: Vec<_> = scan
            .curves
            .pcurves
            .iter()
            .filter(|path| path.curve_id == curve_id)
            .collect();
        let [path] = endpoints.as_slice() else {
            return None;
        };
        let face = path
            .faces
            .iter()
            .position(|face| face.map(std::num::NonZero::get) == Some(face_id))?;
        let values = if face == 0 {
            path.face_0_endpoints
        } else {
            path.face_1_endpoints
        };
        let scale = values
            .iter()
            .map(|endpoint| endpoint[0].abs())
            .fold(1.0, f64::max);
        Some((values[0][0] - values[1][0]).abs() <= EPS_TWIN_CONSTANT * scale)
    };
    let mut candidates = BTreeMap::<u32, BTreeSet<u32>>::new();
    for row in crate::identity::uniquely_identified_rows(&scan.curves.topology_rows, |row| row.id) {
        if !matches!(row.type_byte, 1 | 8) {
            continue;
        }
        let [Some(first), Some(second)] = row.faces else {
            continue;
        };
        let (twin, partner) = if missing.contains(&first.get()) && !missing.contains(&second.get())
        {
            (first.get(), second.get())
        } else if missing.contains(&second.get()) && !missing.contains(&first.get()) {
            (second.get(), first.get())
        } else {
            continue;
        };
        let Some(partner_row) = visible_rows.get(partner) else {
            continue;
        };
        if !matches!(
            partner_row.kind,
            crate::surface::SurfaceKind::Cylinder
                | crate::surface::SurfaceKind::Cone
                | crate::surface::SurfaceKind::TorusOrSphere
        ) {
            continue;
        }
        if constant_first(row.id, twin) != Some(true) {
            continue;
        }
        candidates.entry(twin).or_default().insert(partner);
    }
    candidates
        .into_iter()
        .filter_map(|(twin, partners)| {
            let mut partners = partners.into_iter();
            let partner = partners.next()?;
            partners.next().is_none().then_some((twin, partner))
        })
        .collect()
}

#[cfg(test)]
mod namespace_tests {
    use super::native_face_orientations;

    #[test]
    fn periodic_twin_partner_follows_a_constant_u_seam() {
        let mut scan = crate::test_support::empty_container_scan();
        scan.surfaces.rows.push(crate::surface::SurfaceRow {
            id: 2,
            kind: crate::surface::SurfaceKind::Cylinder,
            feature_id: 1,
            reversed: false,
            boundary_type: crate::surface::BoundaryType::Code00,
            next_surface: 0,
            offset: 0,
        });
        scan.curves
            .topology_rows
            .push(crate::curve::CurveTopologyRow {
                id: 10,
                type_byte: 1,
                feature_id: 1,
                directions: [1, 0xf6],
                faces: [std::num::NonZeroU32::new(1), std::num::NonZeroU32::new(2)],
                next_edges: [0, 0],
                offset: 0,
            });
        scan.curves
            .two_chart_pcurves
            .push(crate::curve::TwoChartPcurveSamples {
                curve_id: 10,
                faces: [1, 2],
                samples: vec![[[0.5, 0.0], [0.5, 1.0]], [[0.5, 2.0], [0.5, 3.0]]],
                offset: 0,
            });
        assert_eq!(
            super::periodic_twin_partners(&scan).get(&1).copied(),
            Some(2)
        );
    }

    #[test]
    fn native_face_orientations_reads_nonvisible_rows() {
        let mut scan = crate::test_support::empty_container_scan();
        scan.surfaces
            .nonvisible_rows
            .push(crate::surface::SurfaceRow {
                id: 17,
                kind: crate::surface::SurfaceKind::Plane,
                feature_id: 1,
                reversed: true,
                boundary_type: crate::surface::BoundaryType::Code00,
                next_surface: 0,
                offset: 0,
            });

        let orientations = { native_face_orientations(&scan) };

        assert_eq!(orientations.get(&17), Some(&true));
    }
}
