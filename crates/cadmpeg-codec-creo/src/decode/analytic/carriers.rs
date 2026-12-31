// SPDX-License-Identifier: Apache-2.0
//! Placed carriers, topology-bound plane transfer, and face orientations.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::container::SectionRole;
use crate::feature::schema::SchemaClass;

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, SurfaceId, UnknownId};
use cadmpeg_ir::math::period::nearest_turn;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::numeric::planar::encloses;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::transform::Turn;
use cadmpeg_ir::{AnnotationBuilder, Exactness};

use crate::container::ContainerScan;
use crate::decode::source_carriers::{CarrierRecord, SourceUnitCarriers};
use crate::legacy_geometry::LegacySurfaceNamespace;
use crate::topology::HalfEdgeId;
use crate::vecmath::{dot, normalize, unit_length};

use super::super::native::annotate;
use super::super::sketch_transfer::recipe::FeatureSchemaClasses;
use super::super::surfaces::NativeSurfaceNamespaces;

use super::equations::{
    CarrierEquation, ConeEquation, CylinderEquation, SphereEquation, TorusEquation,
};
use super::pcurves::{ModelSurfaceIndex, NamedSurfaces};
use super::planes::{
    agreed_plane, agreed_topology_bound_plane, analytic_boundary_line, analytic_curve_plane,
    placed_planes, topology_bound_plane, BoundaryLine,
};
use super::stored_samples::EPS_STORED_SAMPLE;
use super::vertices::{solve_topological_vertices, VisibleModelCurves};
use crate::curve::ChartPaths;
use crate::plane::PlaneEquation;
use crate::uniqueness::UniqueById;
use cadmpeg_core::decode::exactly_one;

const EPS_AGREE: f64 = 1.0e-9;
const EPS_NEAR_ZERO: f64 = 1.0e-12;
const EPS_TWIN_CONSTANT: f64 = 1.0e-9;

/// Whether the boundary of a face denies its stored plane. A boundary point can come from the
/// stored samples of a neighbor face, so it has their precision.
pub(super) fn stored_plane_contradicts_boundary(
    stored: PlaneEquation,
    points: &[[f64; 3]],
    curve_planes: &[PlaneEquation],
    lines: &[BoundaryLine],
) -> bool {
    let Some(normal) = normalize(stored.normal) else {
        return true;
    };
    let off_plane = |point: [f64; 3], tolerance: f64| {
        let scale = point
            .into_iter()
            .chain(stored.origin)
            .map(f64::abs)
            .fold(1.0, f64::max);
        let height = dot(
            normal,
            std::array::from_fn(|axis| point[axis] - stored.origin[axis]),
        );
        height.is_nan() || height.abs() > tolerance * scale
    };
    points
        .iter()
        .any(|point| off_plane(*point, EPS_STORED_SAMPLE))
        || curve_planes
            .iter()
            .any(|plane| agreed_plane(&[stored, *plane]).is_none())
        || lines.iter().any(|line| {
            off_plane(line.origin, EPS_AGREE) || dot(line.direction, normal).abs() > EPS_AGREE
        })
}

pub(in crate::decode) type CachedTopologicalVertices = BTreeMap<u32, [f64; 3]>;

pub(in crate::decode) fn transfer_topology_bound_planes(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    nurbs_endpoint_witnesses: &BTreeSet<CurveId>,
    carrier_state: &PlacedCarrierState<'_>,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<(usize, Option<CachedTopologicalVertices>), cadmpeg_core::CodecError> {
    let carriers = carrier_state.carriers(ctx, scan, ir, source_carriers)?;
    let solved_vertices = solve_topological_vertices(
        ctx,
        scan,
        ir,
        &carriers,
        nurbs_endpoint_witnesses,
        source_carriers,
    )?
    .points;
    let mut changed = false;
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
    let mut transferred = 0_usize;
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
        let curve_planes = boundary_curves
            .iter()
            .filter_map(|geometry| analytic_curve_plane(geometry))
            .collect::<Vec<_>>();
        let lines = boundary_curves
            .iter()
            .filter_map(|geometry| analytic_boundary_line(geometry))
            .collect::<Vec<_>>();
        let Some(plane) = agreed_topology_bound_plane(
            points.iter().copied(),
            curve_planes.iter().copied(),
            lines.iter().copied(),
        ) else {
            continue;
        };
        let existing = visible_surfaces.get(&row.id).map_or(&[][..], Vec::as_slice);
        let existing_count = existing.len();
        if existing_count != 0 {
            let conflict = existing_count != 1
                || match source_carriers.surface_geometry(&ir.geometry.surfaces[existing[0]]) {
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(stored)) => {
                        stored_plane_contradicts_boundary(
                            PlaneEquation::of(stored),
                            &points,
                            &curve_planes,
                            &lines,
                        )
                    }
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. }) => false,
                    _ => true,
                };
            if !conflict {
                continue;
            }
            changed = true;
            let tag = if existing_count == 1 {
                "conflicting_topology_plane_carrier"
            } else {
                "duplicate_topology_plane_carrier"
            };
            for &index in existing {
                source_carriers.replace_surface_geometry(
                    ctx,
                    &mut ir.geometry.surfaces[index],
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                        record: geometry_section_record(scan, row.offset)?,
                    }),
                    tag,
                )?;
            }
            annotate(
                annotations,
                &id,
                "VisibGeom",
                cadmpeg_core::decode::u64_from_index(row.offset),
                tag,
                Exactness::Unknown,
            )?;
            continue;
        }
        let normal = Vector3::from(plane.normal);
        let Ok(plane_surface) = cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::from(plane.origin),
            normal,
            cadmpeg_ir::scalar::reference::derive_reference_direction(normal),
        ) else {
            continue;
        };
        source_carriers.mark_topology_bound_plane(id.clone());
        changed = true;
        source_carriers.admit_row_surface(
            ctx,
            ir,
            annotations,
            id,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)),
            CarrierRecord {
                section: "VisibGeom",
                offset: row.offset,
                tag: "plane_topology_boundary",
                object: format_args!("VisibGeom:{}", row.id),
            },
        )?;
        transferred = transferred.checked_add(1_usize).ok_or_else(|| {
            cadmpeg_core::CodecError::malformed("Creo transferred surface count overflow")
        })?;
    }
    Ok((transferred, (!changed).then_some(solved_vertices)))
}

pub(in crate::decode) enum TopologicalVertexSource<'a, 's> {
    Solve {
        carrier_state: &'a PlacedCarrierState<'s>,
        nurbs_endpoint_witnesses: &'a BTreeSet<CurveId>,
    },
    Cached(CachedTopologicalVertices),
}

pub(in crate::decode) fn transfer_topology_bound_cylinders(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    vertices: TopologicalVertexSource<'_, '_>,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<usize, cadmpeg_core::CodecError> {
    let solved_vertices = match vertices {
        TopologicalVertexSource::Cached(cached) => cached,
        TopologicalVertexSource::Solve {
            carrier_state,
            nurbs_endpoint_witnesses,
        } => {
            let carriers = carrier_state.carriers(ctx, scan, ir, source_carriers)?;
            solve_topological_vertices(
                ctx,
                scan,
                ir,
                &carriers,
                nurbs_endpoint_witnesses,
                source_carriers,
            )?
            .points
        }
    };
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
    let chart_paths = ChartPaths::new(&scan.curves.two_chart_pcurves);
    let unique_rows = crate::uniqueness::UniqueById::new(&scan.surfaces.rows, |row| row.id);
    let mut transferred = 0_usize;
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
            let Some(row) = unique_rows.get(face_id) else {
                continue;
            };
            source_carriers.replace_surface_geometry(
                ctx,
                &mut ir.geometry.surfaces[existing_indices[0]],
                geometry,
                "topology_bound_cylinder",
            )?;
            annotate(
                annotations,
                &id,
                "VisibGeom",
                0,
                "cylinder_topology_boundary",
                Exactness::Derived,
            )?;
            row.reversed
        } else {
            let Some(reversed) = topology_bound_cylinder_reversed(
                face_id,
                &loops,
                &geometry,
                &chart_paths,
                &boundary,
                &solved_vertices,
                &incidence,
            ) else {
                continue;
            };
            if !source_carriers.admit_row_surface(
                ctx,
                ir,
                annotations,
                id.clone(),
                geometry,
                CarrierRecord {
                    section: "VisibGeom",
                    offset: 0,
                    tag: "cylinder_topology_boundary",
                    object: format_args!("VisibGeom:{face_id}"),
                },
            )? {
                continue;
            }
            reversed
        };
        source_carriers.mark_topology_bound_cylinder(id, reversed);
        transferred = transferred.checked_add(1_usize).ok_or_else(|| {
            cadmpeg_core::CodecError::malformed("Creo transferred surface count overflow")
        })?;
    }
    Ok(transferred)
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
            let turn = Turn::new(UnitVector3::normalized(Vector3::from(axis))?, -first[0]);
            let reference = normalize(turn.vector(Vector3::from(radial)).into())?;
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
            let transverse = crate::vecmath::cross(axis, reference);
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
    let axial_scale = first[1].abs().max(second[1].abs()).max(1.0);
    let delta = nearest_turn(first[0] - second[0], 0.0, std::f64::consts::TAU);
    delta.abs() <= 1.0e-5 && (first[1] - second[1]).abs() <= 1.0e-5 * axial_scale
}

fn surface_uv(geometry: &SurfaceGeometry, point: [f64; 3]) -> Option<[f64; 2]> {
    let uv = cadmpeg_ir::eval::analytic_surface_parameters(geometry, Point3::from(point))?.get();
    Some([uv.u, uv.v])
}

fn topology_bound_cylinder_reversed(
    face_id: u32,
    loops: &[&crate::topology::Loop],
    geometry: &SurfaceGeometry,
    chart_paths: &ChartPaths<'_>,
    boundary: &BTreeMap<u32, &CurveGeometry>,
    solved_vertices: &BTreeMap<u32, [f64; 3]>,
    incidence: &BTreeMap<HalfEdgeId, &crate::topology::HalfEdgeVertexIncidence>,
) -> Option<bool> {
    let mut total_twice_area: f64 = 0.0;
    let mut scale = 1.0_f64;
    for lp in loops {
        let mut polygon: Vec<[f64; 2]> = Vec::new();
        for half_edge in lp.half_edges() {
            let [start, end] = incidence.get(half_edge)?.ends(solved_vertices)?;
            let start_uv = surface_uv(geometry, start)?;
            let end_uv = surface_uv(geometry, end)?;
            let path = exactly_one(
                chart_paths
                    .of(half_edge.curve_id)
                    .iter()
                    .filter(|path| path.faces.contains(&face_id)),
            );
            let points = if let Some(path) = path {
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
                    point[0] = nearest_turn(point[0], previous[0], std::f64::consts::TAU);
                }
                polygon.push(point);
            }
        }
        if polygon.len() < 3 {
            return None;
        }
        let mut twice_area: f64 = 0.0;
        for (&[first_u, first_v], &[second_u, second_v]) in polygon
            .iter()
            .zip(polygon.iter().skip(1).chain(polygon.first()))
        {
            twice_area += first_u * second_v - second_u * first_v;
        }
        for value in polygon.iter().flatten() {
            scale = scale.max(value.abs());
        }
        total_twice_area += twice_area;
    }
    (total_twice_area.abs() > EPS_AGREE * scale * scale).then_some(total_twice_area > 0.0)
}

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
                "{count} surface carrier(s) of the non-visible geometry namespace state their visibility only in their source object id, which starts with {prefix}"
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
    let nonvisible_parameters = UniqueById::new(&scan.surfaces.nonvisible_parameters, |record| {
        record.surface_id
    });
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
            if source_carriers.holds_surface(&id) {
                continue;
            }
            let stored_cylinder = (!namespace.is_visible()
                && row.kind == crate::surface::SurfaceKind::Cylinder)
                .then(|| {
                    nonvisible_parameters
                        .get(row.id)?
                        .positional_cylinder_frame()
                })
                .flatten()
                .filter(|frame| frame.parameter_bounds().is_some());
            let (geometry, tag) = if let Some(frame) = stored_cylinder {
                (
                    SolvedSurfaceGeometry::Cylinder(frame.carrier()),
                    "stored_nonvisible_cylinder",
                )
            } else {
                (
                    SolvedSurfaceGeometry::Unknown {
                        record: geometry_section_record(scan, row.offset)?,
                    },
                    if namespace.is_visible() {
                        "unresolved_visible_surface_carrier"
                    } else {
                        "unresolved_nonvisible_surface_carrier"
                    },
                )
            };
            source_carriers.admit_row_surface(
                ctx,
                ir,
                annotations,
                id,
                SurfaceGeometry::Solved(geometry),
                CarrierRecord {
                    section: if namespace.is_visible() {
                        "VisibGeom"
                    } else {
                        "NovisGeom"
                    },
                    offset: row.offset,
                    tag,
                    object: format_args!("{}{}", namespace.source_prefix(), row.id),
                },
            )?;
        }
    }
    let joined_topology_rows: Vec<_> = scan.curves.joined_topology_rows().cloned().collect();
    for row in crate::identity::uniquely_identified_rows(&joined_topology_rows, |row| row.id) {
        let vis = scan.curves.visibility(row.id);
        let section_name = vis.section;
        let id = crate::identity::compose_checked::<CurveId>(vis.curve, row.id)?;
        if source_carriers.holds_curve(&id) {
            continue;
        }

        source_carriers.admit_row_curve(
            ctx,
            ir,
            annotations,
            id,
            CurveGeometry::Solved(SolvedCurveGeometry::Unknown {
                record: geometry_section_record(scan, row.offset)?,
            }),
            CarrierRecord {
                section: section_name,
                offset: row.offset,
                tag: if section_name == "NovisGeom" {
                    "unresolved_nonvisible_curve_carrier"
                } else {
                    "unresolved_visible_curve_carrier"
                },
                object: format_args!("{section_name}:{}", row.id),
            },
        )?;
    }
    Ok(())
}

pub(in crate::decode) struct PlacedCarrierState<'a> {
    namespaces: NativeSurfaceNamespaces<'a>,
    placed_planes: BTreeMap<u32, PlaneEquation>,
    row_ids: BTreeMap<u32, Option<()>>,
    schema_classes: FeatureSchemaClasses<'a>,
    visible_parameters: UniqueById<'a, crate::surface::SurfaceParameterRecord>,
    nonvisible_parameters: UniqueById<'a, crate::surface::SurfaceParameterRecord>,
}

impl<'a> PlacedCarrierState<'a> {
    pub(in crate::decode) fn new(
        scan: &'a ContainerScan,
    ) -> Result<Self, cadmpeg_core::CodecError> {
        let rows = scan
            .surfaces
            .rows
            .iter()
            .chain(&scan.surfaces.nonvisible_rows);
        Ok(Self {
            namespaces: NativeSurfaceNamespaces::new(scan),
            placed_planes: placed_planes(scan)?,
            row_ids: cadmpeg_core::decode::unique_btree_index(rows.map(|row| (row.id, ()))),
            schema_classes: FeatureSchemaClasses::new(scan),
            visible_parameters: UniqueById::new(&scan.surfaces.parameters, |r| r.surface_id),
            nonvisible_parameters: UniqueById::new(&scan.surfaces.nonvisible_parameters, |r| {
                r.surface_id
            }),
        })
    }

    pub(in crate::decode) fn carriers(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        scan: &ContainerScan,
        ir: &CadIr,
        source_carriers: &SourceUnitCarriers,
    ) -> Result<BTreeMap<u32, CarrierEquation>, cadmpeg_core::CodecError> {
        let mut carriers = BTreeMap::new();
        let namespaces = &self.namespaces;
        let model_surfaces = ModelSurfaceIndex::new(&ir.geometry.surfaces);
        for (&id, &plane) in &self.placed_planes {
            carriers.insert(id, CarrierEquation::Plane(plane));
        }
        let row_ids = &self.row_ids;
        let schema_classes = &self.schema_classes;
        for (namespace_rows, parameters) in [
            (&scan.surfaces.rows, &self.visible_parameters),
            (&scan.surfaces.nonvisible_rows, &self.nonvisible_parameters),
        ] {
            for row in namespace_rows
                .iter()
                .filter(|row| row_ids.get(&row.id) == Some(&Some(())))
            {
                let model_surface = model_surfaces.named(namespaces.prefix(row.id), row.id);
                if let Some(carrier) = positional_cylinder_carrier(
                    ctx,
                    schema_classes,
                    row,
                    parameters,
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
                    let plane = PlaneEquation::of(plane_surface);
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
                } else if let Some(carrier) =
                    surface_carrier(source_carriers.surface_geometry(surface))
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
        let model_surfaces_by_id = cadmpeg_core::decode::unique_btree_index(
            ir.geometry.surfaces.iter().filter_map(|surface| {
                let id = surface
                    .id
                    .as_str()
                    .strip_prefix("creo:visibgeom:surface#")
                    .or_else(|| surface.id.as_str().strip_prefix("creo:novisgeom:surface#"))
                    .and_then(|id| id.parse().ok())?;
                Some((id, surface))
            }),
        );
        for (id, surface) in model_surfaces_by_id {
            if row_ids.contains_key(&id) {
                continue;
            }
            let Some(surface) = surface else {
                carriers.remove(&id);
                continue;
            };
            if let Some(carrier) = surface_carrier(source_carriers.surface_geometry(surface)) {
                carriers.insert(id, carrier);
            }
        }
        Ok(carriers)
    }
}

pub(in crate::decode) fn placed_carriers(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &SourceUnitCarriers,
) -> Result<BTreeMap<u32, CarrierEquation>, cadmpeg_core::CodecError> {
    PlacedCarrierState::new(scan)?.carriers(ctx, scan, ir, source_carriers)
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
            Some(CarrierEquation::Plane(PlaneEquation::of(plane_surface)))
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
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::numeric::planar::{point_segment_distance, ray_crosses};
    use cadmpeg_ir::scalar::FinitePoint2;
    if polygon.len() < 3 {
        return false;
    }
    let point = Point2::new(point[0], point[1]);
    let finite_point = FinitePoint2::new(point);
    let mut inside = false;
    for (&first, &second) in polygon
        .iter()
        .zip(polygon.iter().skip(1).chain(polygon.first()))
    {
        let first = Point2::new(first[0], first[1]);
        let second = Point2::new(second[0], second[1]);
        let length = (second.u - first.u).hypot(second.v - first.v);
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
        inside ^= ray_crosses(point, first, second);
    }
    inside
}

fn segments_intersect(first: [[f64; 2]; 2], second: [[f64; 2]; 2]) -> bool {
    use cadmpeg_ir::math::Point2;
    let points = [first[0], first[1], second[0], second[1]];
    let mut scale = 0.0_f64;
    let mut rest = points.as_slice();
    while let Some((first, tail)) = rest.split_first() {
        for second in tail {
            scale = scale.max((first[0] - second[0]).hypot(first[1] - second[1]));
        }
        rest = tail;
    }
    let [a, b, c, d] = points.map(|point| Point2::new(point[0], point[1]));
    cadmpeg_ir::numeric::planar::segments_intersect(a, b, c, d, EPS_AGREE * scale)
}

pub(in crate::decode) fn polygon_strictly_contains_polygon(
    outer: &[[f64; 2]],
    inner: &[[f64; 2]],
) -> bool {
    let near = outer_edges_near(outer, inner);
    inner
        .first()
        .is_none_or(|corner| encloses(outer.iter().copied(), *corner))
        && inner
            .iter()
            .copied()
            // No outer edge near the inner polygon leaves all its points on one side.
            .take(if near.is_empty() { 1 } else { usize::MAX })
            .all(|point| polygon_strictly_contains(outer, point))
        && inner
            .iter()
            .copied()
            .zip(inner.iter().copied().skip(1).chain(inner.first().copied()))
            .all(|(inner_start, inner_end)| {
                let inner_edge = [inner_start, inner_end];
                near.iter()
                    .all(|outer_edge| !segments_intersect(inner_edge, *outer_edge))
            })
}

/// The edges of `outer` whose box comes within the contact tolerances of the
/// box of `inner`. Every edge is near when a coordinate is not finite.
fn outer_edges_near(outer: &[[f64; 2]], inner: &[[f64; 2]]) -> Vec<[[f64; 2]; 2]> {
    let span = |points: &[[f64; 2]], axis: usize| {
        points.iter().map(|point| point[axis]).fold(
            [f64::INFINITY, f64::NEG_INFINITY],
            |[lower, upper], value| [lower.min(value), upper.max(value)],
        )
    };
    let finite = outer
        .iter()
        .chain(inner)
        .flatten()
        .all(|value| value.is_finite());
    let bounds = [span(inner, 0), span(inner, 1)];
    let reach: f64 = (0..2)
        .flat_map(|axis| [span(outer, axis), bounds[axis]])
        .map(|[lower, upper]| upper - lower)
        .sum();
    let margin = 2.0 * EPS_AGREE * reach;
    outer
        .iter()
        .copied()
        .zip(outer.iter().copied().skip(1).chain(outer.first().copied()))
        .map(|(start, end)| [start, end])
        .filter(|edge| {
            !finite
                || (0..2).all(|axis| {
                    let [lower, upper] = span(edge, axis);
                    lower <= bounds[axis][1] + margin && upper >= bounds[axis][0] - margin
                })
        })
        .collect()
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
    cadmpeg_ir::numeric::planar::polygon_area_twice(&local)
        .is_some_and(|area| area.get().abs() > EPS_NEAR_ZERO)
}

/// The loop that contains all others, where no other loop contains one: the
/// boundary of one region.
pub(in crate::decode) fn enclosing_loop(
    count: usize,
    contains: impl Fn(usize, usize) -> bool,
) -> Option<usize> {
    let nesting = cadmpeg_ir::design::regions::nesting::Nesting::new(count, contains);
    let outer = nesting.outermost()?;
    (nesting.deepest() <= 1 && nesting.inside(outer).len().checked_add(1_usize) == Some(count))
        .then_some(outer)
}

/// Moves each polygon by the whole periods that place it in another one, if it
/// lies in one: a loop beside the seam and the loop around it can state their
/// parameters on different turns.
pub(in crate::decode) fn place_on_containing_turn(
    polygons: &mut [Vec<[f64; 2]>],
    periods: [Option<f64>; 2],
) {
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::numeric::planar::{bounds, find_periodic_lift};
    if periods == [None; 2] || polygons.len() < 2 || polygons.iter().any(Vec::is_empty) {
        return;
    }
    let extent = |polygon: &[[f64; 2]]| {
        let [lower, upper] = bounds(polygon);
        (upper[0] - lower[0]) * (upper[1] - lower[1])
    };
    let mut order: Vec<_> = (0..polygons.len()).collect();
    order.sort_by(|first, second| extent(&polygons[*second]).total_cmp(&extent(&polygons[*first])));
    let mut scratch = Vec::new();
    for (rank, &index) in order.iter().enumerate().skip(1) {
        let first = polygons[index][0];
        let mut accepted = false;
        for &outer in &order[..rank] {
            let [low, high] = bounds(&polygons[outer]);
            let span = [Point2::from(low), Point2::from(high)];
            let candidate = &polygons[index];
            let target = &polygons[outer];
            match find_periodic_lift(span, Point2::from(first), periods, |lifted| {
                let shift = [lifted.u - first[0], lifted.v - first[1]];
                scratch.clear();
                scratch.extend(candidate.iter().map(|p| [p[0] + shift[0], p[1] + shift[1]]));
                polygon_strictly_contains_polygon(target, &scratch)
            }) {
                Ok(Some(_)) => {
                    accepted = true;
                    break;
                }
                Ok(None) => {}
                Err(_) => return,
            }
        }
        if accepted {
            std::mem::swap(&mut polygons[index], &mut scratch);
        }
    }
}

/// Whether a loop polygon is simple within the contact tolerance of its size.
fn simple_loop(polygon: &[[f64; 2]]) -> bool {
    use cadmpeg_ir::math::Point2;
    let scale = polygon
        .iter()
        .flatten()
        .map(|value| value.abs())
        .fold(1.0, f64::max);
    let corners = polygon
        .iter()
        .map(|&point| Point2::from(point))
        .collect::<Vec<_>>();
    cadmpeg_ir::numeric::planar::polygon_is_simple(&corners, EPS_AGREE * scale)
}

fn ordered_contained_face_loops<'a>(
    mut loops: Vec<&'a crate::topology::Loop>,
    polygons: &[Vec<[f64; 2]>],
) -> Option<Vec<&'a crate::topology::Loop>> {
    if loops.len() < 2 || loops.len() != polygons.len() {
        return None;
    }
    for polygon in polygons {
        if !valid_parameter_polygon(polygon) || !simple_loop(polygon) {
            return None;
        }
    }
    let outer = enclosing_loop(polygons.len(), |outer, inner| {
        polygon_strictly_contains_polygon(&polygons[outer], &polygons[inner])
    })?;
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
    let datums = UniqueById::new(&scan.planes.datum_cylinders, |datum| datum.id);
    for datum in &scan.planes.datum_cylinders {
        if datums.get(datum.id).is_some() {
            orientations.insert(datum.id, datum.reversed);
        }
    }
    for plane in &scan.planes.datum_boundary_planes {
        if plane.admitted {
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
    let chart_paths = ChartPaths::new(&scan.curves.two_chart_pcurves);
    let constant_first = |curve_id: u32, face_id: u32| -> Option<bool> {
        if let [path] = chart_paths.of(curve_id) {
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
            let partners = partners.into_iter();
            cadmpeg_core::decode::exactly_one(partners).map(|partner| (twin, partner))
        })
        .collect()
}
