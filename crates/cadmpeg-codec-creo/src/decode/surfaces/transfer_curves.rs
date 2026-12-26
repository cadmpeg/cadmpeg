// SPDX-License-Identifier: Apache-2.0
//! Transfer of carrier intersection curves and NURBS boundary curves.

use std::collections::BTreeSet;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{
    nurbs::{NurbsCurve, NurbsPoleGrid, NurbsSurface, SurfaceParameterAxis},
    parallel, Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::{AnnotationBuilder, Exactness, SourceObjectAssociation};

use crate::container::ContainerScan;

use super::super::native::annotate;
use crate::decode::analytic::carriers::placed_carriers;
use crate::decode::analytic::edges::nonperiodic_nurbs_endpoint_points;
use crate::decode::analytic::equations::{CarrierEquation, CylinderEquation, SphereEquation};
use crate::decode::analytic::pcurves::{
    canonicalized_pcurve_endpoints, ModelSurfaceIndex, ModelSurfacePositions, NamedSurfaces,
};
use crate::decode::analytic::stored_samples::EPS_STORED_SAMPLE;
use crate::decode::analytic::vertices::{
    finite_model_point, model_points_agree, solve_topological_vertices, SolvedTopologicalVertices,
};
use crate::decode::source_carriers::SourceUnitCarriers;
use crate::plane::PlaneEquation;
use crate::uniqueness::exactly_one;

use super::intersection_resolve::curve_contains_points;
use super::intersection_resolve::{
    fc14_held_coordinate, multi_component_intersection_candidates, resolve_curve_candidates,
    select_fc14_axis_coordinate_candidate,
};
use super::intersections::carrier_intersection_curve;
use super::nurbs_boundaries::{
    cubic_extrusion_plane_generator_curve, nurbs_plane_boundary_curve,
    shared_extrusion_generator_curve,
};

pub(in super::super) fn analytic_curve_branches(
    geometry: &CurveGeometry,
    tag: &'static str,
) -> super::intersection_candidates::FixedCandidates<(CurveGeometry, &'static str)> {
    let opposite =
        if let CurveGeometry::Solved(SolvedCurveGeometry::Hyperbola(hyperbola_curve)) = geometry {
            Some((
                CurveGeometry::Solved(SolvedCurveGeometry::Hyperbola(
                    hyperbola_curve.opposite_branch(),
                )),
                tag,
            ))
        } else {
            None
        };
    std::iter::once((geometry.clone(), tag))
        .chain(opposite)
        .collect()
}

fn line_passes_within(geometry: &CurveGeometry, points: [[f64; 3]; 2], distance: f64) -> bool {
    let CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) = geometry else {
        return false;
    };
    let origin = line.origin().get();
    let direction = *line.direction().as_raw();
    points.map(Point3::from).into_iter().all(|point| {
        let along = point.vector_from(origin).dot(direction);
        point.distance(origin.translated(direction, along)) <= distance
    })
}

/// `spread` is the larger spread of the stored images of the two endpoints,
/// where only the stated accuracy places an endpoint.
fn resolve_carrier_intersection_curve(
    first: CarrierEquation,
    second: CarrierEquation,
    points: Option<[[f64; 3]; 2]>,
    spread: Option<f64>,
    allow_unresolved_endpoint_witness: bool,
) -> std::option::Option<(cadmpeg_ir::geometry::CurveGeometry, &'static str)> {
    let (geometry, tag) = carrier_intersection_curve(first, second)?;
    let candidates = analytic_curve_branches(&geometry, tag);
    let selected = match points {
        Some(points) => exactly_one(
            candidates
                .iter()
                .enumerate()
                .filter(|(_, (geometry, _))| curve_contains_points(geometry, points))
                .map(|(index, _)| index),
        ),
        None => (candidates.len() == 1).then_some(0),
    };
    let selected = selected.or_else(|| {
        (tag == "plane_intersection_line"
            && (points.is_none()
                || allow_unresolved_endpoint_witness
                || points
                    .zip(spread)
                    .is_some_and(|(points, spread)| line_passes_within(&geometry, points, spread))))
        .then_some(())
        .filter(|()| candidates.len() == 1)
        .map(|()| 0)
    });
    selected.and_then(|index| candidates.into_iter().nth(index))
}

/// Sine of the angle between two plane normals within which they are parallel.
const EPS_COPLANAR_NORMAL_SINE: f64 = 1.0e-9;
const EPS_COPLANAR_OFFSET: f64 = 1.0e-9;

fn coplanar_face_edge_line(
    faces: [PlaneEquation; 2],
    points: [[f64; 3]; 2],
    mapped_paths: &[[[f64; 3]; 2]],
) -> Option<CurveGeometry> {
    one_plane(faces).then_some(())?;
    let [Some(start), Some(end)] = points.map(finite_model_point) else {
        return None;
    };
    (!model_points_agree(start, end)).then_some(())?;
    mapped_paths
        .iter()
        .any(|path| path_maps_onto_once(*path, start, end))
        .then_some(())?;
    let direction = crate::vecmath::normalize(std::array::from_fn(|axis| {
        points[1][axis] - points[0][axis]
    }))?;
    cadmpeg_ir::geometry::analytic::LineCurve::try_new(
        cadmpeg_ir::math::Point3::from(points[0]),
        cadmpeg_ir::math::Vector3::from(direction),
    )
    .ok()
    .map(|line| CurveGeometry::Solved(SolvedCurveGeometry::Line(line)))
}

const EPS_SHARED_CYLINDER_AXIS_CROSS_SQUARED: f64 = 1.0e-18;
const EPS_SHARED_CYLINDER_AGREEMENT: f64 = 1.0e-9;
const EPS_GENERATOR_PATH_PARAMETER: f64 = 1.0e-9;

fn one_cylinder([first, second]: [CylinderEquation; 2]) -> bool {
    let (Some(first_axis), Some(second_axis)) = (
        crate::vecmath::normalize(first.axis),
        crate::vecmath::normalize(second.axis),
    ) else {
        return false;
    };
    let axis_cross = <[f64; 3]>::from(
        cadmpeg_ir::math::Vector3::from(first_axis)
            .cross(cadmpeg_ir::math::Vector3::from(second_axis)),
    );
    if crate::vecmath::dot(axis_cross, axis_cross) > EPS_SHARED_CYLINDER_AXIS_CROSS_SQUARED {
        return false;
    }
    let scale = first
        .origin
        .into_iter()
        .chain(second.origin)
        .chain([first.radius, second.radius])
        .map(f64::abs)
        .fold(1.0, f64::max);
    (first.radius - second.radius).abs() <= EPS_SHARED_CYLINDER_AGREEMENT * scale
        && axis_line_distance(first.origin, first_axis, second.origin)
            <= EPS_SHARED_CYLINDER_AGREEMENT * scale
}

fn axis_line_distance(origin: [f64; 3], axis: [f64; 3], point: [f64; 3]) -> f64 {
    let offset: [f64; 3] = std::array::from_fn(|index| point[index] - origin[index]);
    let along = crate::vecmath::dot(offset, axis);
    let radial: [f64; 3] = std::array::from_fn(|index| offset[index] - along * axis[index]);
    crate::vecmath::dot(radial, radial).sqrt()
}

fn shared_cylinder_generator_line(
    faces: [CylinderEquation; 2],
    points: [[f64; 3]; 2],
    paths_supplied: bool,
    generator_paths: &[[[f64; 3]; 2]],
) -> Option<CurveGeometry> {
    one_cylinder(faces).then_some(())?;
    let [cylinder, _] = faces;
    let axis = crate::vecmath::normalize(cylinder.axis)?;
    let [Some(start), Some(end)] = points.map(finite_model_point) else {
        return None;
    };
    (!model_points_agree(start, end)).then_some(())?;
    let scale = points
        .into_iter()
        .flatten()
        .chain(cylinder.origin)
        .chain([cylinder.radius])
        .map(f64::abs)
        .fold(1.0, f64::max);
    points
        .iter()
        .all(|point| {
            (axis_line_distance(cylinder.origin, axis, *point) - cylinder.radius).abs()
                <= EPS_SHARED_CYLINDER_AGREEMENT * scale
        })
        .then_some(())?;
    let displacement: [f64; 3] = std::array::from_fn(|index| points[1][index] - points[0][index]);
    let off_axis = <[f64; 3]>::from(
        cadmpeg_ir::math::Vector3::from(displacement).cross(cadmpeg_ir::math::Vector3::from(axis)),
    );
    (crate::vecmath::dot(off_axis, off_axis).sqrt() <= EPS_SHARED_CYLINDER_AGREEMENT * scale)
        .then_some(())?;
    if paths_supplied
        && !generator_paths
            .iter()
            .any(|path| path_maps_onto_once(*path, start, end))
    {
        return None;
    }
    let direction = crate::vecmath::normalize(displacement)?;
    cadmpeg_ir::geometry::analytic::LineCurve::try_new(
        cadmpeg_ir::math::Point3::from(points[0]),
        cadmpeg_ir::math::Vector3::from(direction),
    )
    .ok()
    .map(|line| CurveGeometry::Solved(SolvedCurveGeometry::Line(line)))
}

fn same_sphere(first: SphereEquation, second: SphereEquation) -> bool {
    let scale = first
        .center
        .into_iter()
        .chain(second.center)
        .chain([first.radius, second.radius])
        .map(f64::abs)
        .fold(1.0, f64::max);
    (first.radius - second.radius).abs() <= EPS_SHARED_CYLINDER_AGREEMENT * scale
        && first
            .center
            .into_iter()
            .zip(second.center)
            .all(|(first, second)| (first - second).abs() <= EPS_SHARED_CYLINDER_AGREEMENT * scale)
}

fn shared_sphere_seam_circle(
    scan: &ContainerScan,
    curves: &[Curve],
    source_carriers: &SourceUnitCarriers,
    rows: &[crate::curve::CurveTopologyRow],
    row: &crate::curve::CurveTopologyRow,
    points: [[f64; 3]; 2],
) -> Option<CurveGeometry> {
    let pair = |faces: [Option<std::num::NonZeroU32>; 2]| {
        let mut ids: Vec<u32> = faces
            .into_iter()
            .flatten()
            .map(std::num::NonZero::get)
            .collect();
        ids.sort_unstable();
        ids
    };
    let target = pair(row.faces);
    let mut found: Option<CurveGeometry> = None;
    for sibling in rows {
        if sibling.id == row.id || pair(sibling.faces) != target {
            continue;
        }
        let (namespace, _) = scan.curves.curve_namespace(sibling.id);
        let Ok(id) = crate::identity::compose_checked::<CurveId>(namespace, sibling.id) else {
            continue;
        };
        let Some(curve) = curves.iter().find(|curve| curve.id == id) else {
            continue;
        };
        let geometry = source_carriers.curve_geometry(curve);
        let CurveGeometry::Solved(SolvedCurveGeometry::Circle(_)) = geometry else {
            continue;
        };
        if !curve_contains_points(geometry, points) {
            continue;
        }
        if found.as_ref().is_some_and(|existing| existing != geometry) {
            return None;
        }
        found = Some(geometry.clone());
    }
    found
}

fn path_maps_onto_once(
    path: [[f64; 3]; 2],
    start: cadmpeg_ir::units::FinitePoint3,
    end: cadmpeg_ir::units::FinitePoint3,
) -> bool {
    let [Some(first_point), Some(second_point)] = path.map(finite_model_point) else {
        return false;
    };
    let forward = model_points_agree(first_point, start) && model_points_agree(second_point, end);
    let reverse = model_points_agree(first_point, end) && model_points_agree(second_point, start);
    forward != reverse
}

struct MappedFacePaths {
    supplied: bool,
    paths: Vec<[[f64; 3]; 2]>,
}

fn mapped_face_paths(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    model_surfaces: &ModelSurfaceIndex<'_>,
    source_carriers: &SourceUnitCarriers,
    row: &crate::curve::CurveTopologyRow,
    admits: impl Fn(&SolvedSurfaceGeometry, &[[f64; 2]]) -> bool,
) -> Result<MappedFacePaths, CodecError> {
    let curves = &scan.curves;
    let sampled = curves.stores_interior_samples(row.id);
    let endpoint_records = curves
        .pcurves
        .iter()
        .map(|pcurve| {
            (
                pcurve.curve_id,
                pcurve.faces,
                pcurve.face_0_endpoints,
                pcurve.face_1_endpoints,
            )
        })
        .chain(curves.bound_prototype_pcurves.iter().map(|pcurve| {
            (
                pcurve.curve_id,
                pcurve.faces,
                pcurve.face_0_endpoints,
                pcurve.face_1_endpoints,
            )
        }));
    let mut chart_paths = Vec::<(std::num::NonZeroU32, Vec<[f64; 2]>)>::new();
    for (_, faces, face_0_endpoints, face_1_endpoints) in
        endpoint_records.filter(|(curve_id, ..)| *curve_id == row.id && !sampled)
    {
        let endpoint_sets =
            canonicalized_pcurve_endpoints(scan, faces, face_0_endpoints, face_1_endpoints);
        for (face, endpoints) in faces.into_iter().zip(endpoint_sets) {
            chart_paths.extend(face.map(|face| (face, endpoints.to_vec())));
        }
    }
    for pcurve in &curves.two_chart_pcurves {
        if pcurve.curve_id != row.id {
            continue;
        }
        for (side, face) in pcurve.faces.into_iter().enumerate() {
            let samples = || pcurve.samples.iter().map(|sample| sample[side]).collect();
            chart_paths.extend(std::num::NonZeroU32::new(face).map(|face| (face, samples())));
        }
    }
    chart_paths.retain(|(face, _)| row.faces.contains(&Some(*face)));
    let mut paths = Vec::new();
    for (face, samples) in &chart_paths {
        let [first, .., last] = samples.as_slice() else {
            continue;
        };
        let Some(surface) = model_surfaces.unique(face.get()) else {
            continue;
        };
        let geometry = source_carriers.surface_geometry(surface);
        if !matches!(geometry, SurfaceGeometry::Solved(solved) if admits(solved, samples)) {
            continue;
        }
        let mut mapped = [[0.0; 3]; 2];
        let mut complete = true;
        for (slot, uv) in mapped.iter_mut().zip([first, last]) {
            match cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                cadmpeg_ir::eval::decode::surface_point(ctx, geometry, uv[0], uv[1]),
            )?)? {
                Some(point) => *slot = [point.x, point.y, point.z],
                None => complete = false,
            }
        }
        if complete {
            paths.push(mapped);
        }
    }
    Ok(MappedFacePaths {
        supplied: !chart_paths.is_empty(),
        paths,
    })
}

fn is_cylinder_generator_path(surface: &SolvedSurfaceGeometry, path: &[[f64; 2]]) -> bool {
    matches!(surface, SolvedSurfaceGeometry::Cylinder(_))
        && path.first().is_some_and(|first| {
            path.iter().all(|sample| {
                (sample[0] - first[0]).abs()
                    <= EPS_GENERATOR_PATH_PARAMETER * sample[0].abs().max(first[0].abs()).max(1.0)
            })
        })
}

fn is_straight_plane_path(surface: &SolvedSurfaceGeometry, path: &[[f64; 2]]) -> bool {
    let (SolvedSurfaceGeometry::Plane(_), [first, inner @ .., last]) = (surface, path) else {
        return false;
    };
    let chord = [last[0] - first[0], last[1] - first[1]];
    let length = chord[0].hypot(chord[1]);
    let scale = path
        .iter()
        .flatten()
        .map(|value| value.abs())
        .fold(1.0, f64::max);
    inner.iter().all(|sample| {
        let offset = [sample[0] - first[0], sample[1] - first[1]];
        (chord[0] * offset[1] - chord[1] * offset[0]).abs()
            <= EPS_GENERATOR_PATH_PARAMETER * scale * length
    })
}

enum SharedCarrier {
    Plane([PlaneEquation; 2]),
    Cylinder([CylinderEquation; 2]),
}

fn one_plane([first, second]: [PlaneEquation; 2]) -> bool {
    let Some((_, offset)) = first
        .directed()
        .zip(second.directed())
        .and_then(|(first, second)| parallel::planes(first, second, EPS_COPLANAR_NORMAL_SINE))
    else {
        return false;
    };
    let scale = first
        .origin
        .into_iter()
        .chain(second.origin)
        .map(f64::abs)
        .fold(1.0, f64::max);
    offset.abs() <= EPS_COPLANAR_OFFSET * scale
}

fn model_curve_ids(ir: &CadIr) -> BTreeSet<CurveId> {
    ir.geometry
        .curves
        .iter()
        .map(|curve| curve.id.clone())
        .collect()
}

pub(in super::super) fn transfer_carrier_intersection_curves(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    nurbs_endpoint_witnesses: &BTreeSet<CurveId>,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<BTreeSet<CurveId>, cadmpeg_core::CodecError> {
    let mut transferred = BTreeSet::new();
    let carriers = placed_carriers(ctx, scan, ir, source_carriers)?;
    let SolvedTopologicalVertices {
        points: solved_vertices,
        spreads,
        endpoint_evidence,
        ..
    } = solve_topological_vertices(
        ctx,
        scan,
        ir,
        &carriers,
        nurbs_endpoint_witnesses,
        source_carriers,
    )?;
    let edge_vertices =
        crate::topology::edge_vertex_pairs(&scan.topology.half_edge_vertex_incidence);
    let joined_topology_rows: Vec<_> = scan.curves.joined_topology_rows().cloned().collect();
    let mut shared_carrier_lines = std::collections::BTreeMap::new();
    {
        let model_surfaces = ModelSurfaceIndex::new(&ir.geometry.surfaces);
        for row in crate::identity::uniquely_identified_rows(&joined_topology_rows, |row| row.id) {
            let [Some(first_face), Some(second_face)] = row.faces else {
                continue;
            };
            let pair = (
                carriers.get(&first_face.get()).copied(),
                carriers.get(&second_face.get()).copied(),
            );
            let shared = match pair {
                (Some(CarrierEquation::Plane(first)), Some(CarrierEquation::Plane(second)))
                    if one_plane([first, second]) =>
                {
                    SharedCarrier::Plane([first, second])
                }
                (
                    Some(CarrierEquation::Cylinder(first)),
                    Some(CarrierEquation::Cylinder(second)),
                ) if one_cylinder([first, second]) => SharedCarrier::Cylinder([first, second]),
                _ => continue,
            };
            let Some(points) = edge_vertices.get(&row.id).and_then(|vertices| {
                Some([
                    *solved_vertices.get(&vertices[0].get())?,
                    *solved_vertices.get(&vertices[1].get())?,
                ])
            }) else {
                continue;
            };
            let line = match shared {
                SharedCarrier::Plane(faces) => {
                    let mapped = mapped_face_paths(
                        ctx,
                        scan,
                        &model_surfaces,
                        source_carriers,
                        row,
                        is_straight_plane_path,
                    )?;
                    coplanar_face_edge_line(faces, points, &mapped.paths)
                        .map(|line| (line, "coplanar_face_pcurve_line"))
                }
                SharedCarrier::Cylinder(faces) => {
                    let mapped = mapped_face_paths(
                        ctx,
                        scan,
                        &model_surfaces,
                        source_carriers,
                        row,
                        is_cylinder_generator_path,
                    )?;
                    shared_cylinder_generator_line(faces, points, mapped.supplied, &mapped.paths)
                        .map(|line| (line, "shared_cylinder_generator_line"))
                }
            };
            if let Some(line) = line {
                shared_carrier_lines.insert(row.id, line);
            }
        }
    }
    let mut curve_ids = model_curve_ids(ir);
    for row in crate::identity::uniquely_identified_rows(&joined_topology_rows, |row| row.id) {
        let [Some(first_face), Some(second_face)] = row.faces else {
            continue;
        };
        let (Some(first), Some(second)) = (
            carriers.get(&first_face.get()).copied(),
            carriers.get(&second_face.get()).copied(),
        ) else {
            continue;
        };
        let points = (|| {
            let vertices = edge_vertices.get(&row.id)?;
            let points = [
                *solved_vertices.get(&vertices[0].get())?,
                *solved_vertices.get(&vertices[1].get())?,
            ];
            Some(points)
        })();
        let spread = edge_vertices.get(&row.id).and_then(|vertices| {
            vertices
                .iter()
                .filter_map(|vertex| spreads.get(&vertex.get()).copied())
                .reduce(f64::max)
        });
        let (curve_namespace, section_name) = scan.curves.curve_namespace(row.id);
        let curve_id = crate::identity::compose_checked::<CurveId>(curve_namespace, row.id)?;
        let allow_unresolved_endpoint_witness = endpoint_evidence
            .get(&row.id)
            .is_some_and(|evidence| !evidence.complete)
            && !nurbs_endpoint_witnesses.contains(&curve_id);
        let resolved = resolve_carrier_intersection_curve(
            first,
            second,
            points,
            spread,
            allow_unresolved_endpoint_witness,
        )
        .or_else(|| {
            let candidates = multi_component_intersection_candidates(first, second);
            if points.is_some() {
                resolve_curve_candidates(candidates, points)
            } else {
                let held = fc14_held_coordinate(&scan.curves.fc_coordinates, row.id)?;
                select_fc14_axis_coordinate_candidate(candidates, held)
            }
        })
        .or_else(|| shared_carrier_lines.remove(&row.id))
        .or_else(|| {
            let points = points?;
            matches!(
                (first, second),
                (
                    CarrierEquation::Sphere(first),
                    CarrierEquation::Sphere(second)
                ) if same_sphere(first, second)
            )
            .then_some(())?;
            shared_sphere_seam_circle(
                scan,
                &ir.geometry.curves,
                source_carriers,
                &joined_topology_rows,
                row,
                points,
            )
            .map(|geometry| (geometry, "shared_sphere_seam_circle"))
        });
        let Some((geometry, tag)) = resolved else {
            continue;
        };
        let id = curve_id;
        if !curve_ids.insert(id.clone()) {
            continue;
        }
        annotate(
            annotations,
            &id,
            section_name,
            cadmpeg_core::decode::u64_from_index(row.offset),
            tag,
            Exactness::Derived,
        )?;
        ctx.charge_entities(1, "admit Creo model curves")?;
        source_carriers.admit_curve(
            ctx,
            ir,
            Curve {
                parameter_range: None,
                id: crate::identity::copy_checked_id(id.as_str())?,
                geometry,
                source_object: Some(SourceObjectAssociation {
                    geometry_role: None,
                    format: cadmpeg_ir::codec_id!("creo"),
                    object_id: cadmpeg_core::text::NonBlankString::new(format!(
                        "{section_name}:{}",
                        row.id
                    ))
                    .ok_or_else(|| {
                        cadmpeg_core::CodecError::malformed("source object_id must not be empty")
                    })?,
                    instance_path: Vec::new(),
                }),
            },
        )?;
        transferred.insert(id);
    }
    Ok(transferred)
}

pub(in super::super) struct TransferredNurbsBoundaryCurves {
    pub(in super::super) ids: BTreeSet<CurveId>,
    pub(in super::super) endpoint_witnesses: BTreeSet<CurveId>,
    pub(in super::super) extrusion_plane_count: usize,
    pub(in super::super) extrusion_plane_section_generator_count: usize,
    pub(in super::super) shared_extrusion_generator_count: usize,
}

#[derive(Clone, Copy)]
enum NurbsBoundaryKind {
    ExtrusionPlane,
    ExtrusionPlaneSectionGenerator,
    SharedExtrusionGenerator,
    SampledIsoline,
}

fn bspline_basis_at(
    ctx: &DecodeContext<'_>,
    knots: &[f64],
    degree: usize,
    parameter: f64,
) -> Result<Option<(usize, Vec<f64>)>, CodecError> {
    let Some(pole_count) = knots.len().checked_sub(degree + 1) else {
        return Ok(None);
    };
    if pole_count == 0 {
        return Ok(None);
    }
    let last_span = pole_count - 1;
    let span = if parameter >= knots[pole_count] {
        last_span
    } else {
        let Some(found) =
            (degree..pole_count).find(|&i| parameter >= knots[i] && parameter < knots[i + 1])
        else {
            return Ok(None);
        };
        found
    };
    let mut basis = ctx.alloc_filled(degree + 1, 0.0, "creo NURBS isoline basis")?;
    basis[0] = 1.0;
    let mut left = ctx.alloc_filled(degree + 1, 0.0, "creo NURBS isoline basis left")?;
    let mut right = ctx.alloc_filled(degree + 1, 0.0, "creo NURBS isoline basis right")?;
    for j in 1..=degree {
        left[j] = parameter - knots[span + 1 - j];
        right[j] = knots[span + j] - parameter;
        let mut saved = 0.0;
        for r in 0..j {
            let denom = right[r + 1] + left[j - r];
            if !denom.is_finite() || denom == 0.0 {
                return Ok(None);
            }
            let temp = basis[r] / denom;
            basis[r] = saved + right[r + 1] * temp;
            saved = left[j - r] * temp;
        }
        basis[j] = saved;
    }
    Ok(Some((span - degree, basis)))
}

fn nurbs_surface_isoline(
    ctx: &DecodeContext<'_>,
    nurbs: &NurbsSurface,
    fixed: SurfaceParameterAxis,
    at: f64,
) -> Result<Option<NurbsCurve>, CodecError> {
    const EPS_ISO_BORDER: f64 = 1.0e-7;
    let (fixed_knots, fixed_degree, free_knots, free_degree, free_periodic, free_count) =
        match fixed {
            SurfaceParameterAxis::U => {
                let Ok(deg) = usize::try_from(nurbs.u_degree()) else {
                    return Ok(None);
                };
                (
                    nurbs.u_knots(),
                    deg,
                    nurbs.v_knots(),
                    nurbs.v_degree(),
                    nurbs.v_periodic(),
                    nurbs.v_count(),
                )
            }
            SurfaceParameterAxis::V => {
                let Ok(deg) = usize::try_from(nurbs.v_degree()) else {
                    return Ok(None);
                };
                (
                    nurbs.v_knots(),
                    deg,
                    nurbs.u_knots(),
                    nurbs.u_degree(),
                    nurbs.u_periodic(),
                    nurbs.u_count(),
                )
            }
        };
    let Some((&lower, &upper)) = fixed_knots.first().zip(fixed_knots.last()) else {
        return Ok(None);
    };
    let span = upper - lower;
    if !at.is_finite() || !span.is_finite() || span <= 0.0 {
        return Ok(None);
    }
    let border_tol = EPS_ISO_BORDER * span.max(1.0);
    if (at - lower).abs() <= border_tol {
        return Ok(nurbs.clamped_border(fixed, false));
    }
    if (at - upper).abs() <= border_tol {
        return Ok(nurbs.clamped_border(fixed, true));
    }
    if at < lower || at > upper {
        return Ok(None);
    }
    let Some((start_index, basis)) = bspline_basis_at(ctx, fixed_knots, fixed_degree, at)? else {
        return Ok(None);
    };
    let mut poles = Vec::with_capacity(free_count);
    let mut weights = match nurbs.pole_grid() {
        NurbsPoleGrid::Polynomial { .. } => None,
        NurbsPoleGrid::Rational { .. } => Some(Vec::with_capacity(free_count)),
    };
    for free_idx in 0..free_count {
        match nurbs.pole_grid() {
            NurbsPoleGrid::Polynomial { rows } => {
                let mut acc = [0.0; 3];
                for (offset, &weight_b) in basis.iter().enumerate() {
                    let fixed_idx = start_index + offset;
                    let Some(pt) = (match fixed {
                        SurfaceParameterAxis::U => {
                            rows.get(fixed_idx).and_then(|r| r.get(free_idx))
                        }
                        SurfaceParameterAxis::V => {
                            rows.get(free_idx).and_then(|r| r.get(fixed_idx))
                        }
                    }) else {
                        return Ok(None);
                    };
                    let coords = pt.coordinates();
                    for c in 0..3 {
                        acc[c] += weight_b * coords[c].get();
                    }
                }
                poles.push(cadmpeg_ir::math::Point3::from(acc));
            }
            NurbsPoleGrid::Rational { rows } => {
                let mut acc = [0.0; 3];
                let mut w_acc = 0.0;
                for (offset, &weight_b) in basis.iter().enumerate() {
                    let fixed_idx = start_index + offset;
                    let Some(pole) = (match fixed {
                        SurfaceParameterAxis::U => {
                            rows.get(fixed_idx).and_then(|r| r.get(free_idx))
                        }
                        SurfaceParameterAxis::V => {
                            rows.get(free_idx).and_then(|r| r.get(fixed_idx))
                        }
                    }) else {
                        return Ok(None);
                    };
                    let w = pole.weight.get();
                    let bw = weight_b * w;
                    let coords = pole.point.coordinates();
                    for c in 0..3 {
                        acc[c] += bw * coords[c].get();
                    }
                    w_acc += bw;
                }
                if !w_acc.is_finite() || w_acc <= 0.0 {
                    return Ok(None);
                }
                poles.push(cadmpeg_ir::math::Point3::new(
                    acc[0] / w_acc,
                    acc[1] / w_acc,
                    acc[2] / w_acc,
                ));
                if let Some(w_vec) = &mut weights {
                    w_vec.push(w_acc);
                }
            }
        }
    }
    Ok(NurbsCurve::from_lanes(
        free_degree,
        free_knots.clone(),
        poles,
        weights,
        free_periodic,
    )
    .ok())
}

fn sampled_nurbs_isoline_curve(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    curve_id: u32,
    faces: [u32; 2],
    geometries: [&SurfaceGeometry; 2],
) -> Result<Option<CurveGeometry>, CodecError> {
    const EPS_ISO_CONST: f64 = 1.0e-7;
    let mut matching = scan
        .curves
        .two_chart_pcurves
        .iter()
        .filter(|record| record.curve_id == curve_id && record.samples.len() > 2);
    let Some(record) = matching.next() else {
        return Ok(None);
    };
    if matching.next().is_some() {
        return Ok(None);
    }
    let ordered_geometries = if record.faces == faces {
        geometries
    } else if record.faces == [faces[1], faces[0]] {
        [geometries[1], geometries[0]]
    } else {
        return Ok(None);
    };
    let mut side_candidates: [Option<(CurveGeometry, usize)>; 2] = [None, None];
    for nurbs_side in 0..2 {
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) =
            ordered_geometries[nurbs_side]
        else {
            continue;
        };
        let other_side = 1 - nurbs_side;
        let other_geometry = ordered_geometries[other_side];
        let mut side_selected: Option<(CurveGeometry, usize)> = None;
        for (fixed_axis, fixed_coord) in [
            (SurfaceParameterAxis::U, 0_usize),
            (SurfaceParameterAxis::V, 1_usize),
        ] {
            let free_coord = 1 - fixed_coord;
            let fixed_knots = match fixed_axis {
                SurfaceParameterAxis::U => nurbs.u_knots(),
                SurfaceParameterAxis::V => nurbs.v_knots(),
            };
            let Some((&k_min, &k_max)) = fixed_knots.first().zip(fixed_knots.last()) else {
                continue;
            };
            let span = (k_max - k_min).max(1.0);
            let mut sum_fixed = 0.0;
            let mut min_fixed = f64::INFINITY;
            let mut max_fixed = f64::NEG_INFINITY;
            let mut min_free = f64::INFINITY;
            let mut max_free = f64::NEG_INFINITY;
            for sample in &record.samples {
                let fval = sample[nurbs_side][fixed_coord];
                let rval = sample[nurbs_side][free_coord];
                sum_fixed += fval;
                min_fixed = min_fixed.min(fval);
                max_fixed = max_fixed.max(fval);
                min_free = min_free.min(rval);
                max_free = max_free.max(rval);
            }
            if !min_fixed.is_finite()
                || !max_fixed.is_finite()
                || (max_fixed - min_fixed) > EPS_ISO_CONST * span
                || !min_free.is_finite()
                || !max_free.is_finite()
                || (max_free - min_free) <= EPS_ISO_CONST
            {
                continue;
            }
            let Ok(sample_count) = u32::try_from(record.samples.len()) else {
                continue;
            };
            let fixed_at = sum_fixed / f64::from(sample_count);
            let Some(iso) = nurbs_surface_isoline(ctx, nurbs, fixed_axis, fixed_at)? else {
                continue;
            };
            let candidate = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(iso));
            let mut all_agree = true;
            for sample in &record.samples {
                let t = sample[nurbs_side][free_coord];
                let Some(iso_pt) =
                    cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                        cadmpeg_ir::eval::decode::curve_point(ctx, &candidate, t),
                    )?)?
                else {
                    all_agree = false;
                    break;
                };
                let [u_n, v_n] = sample[nurbs_side];
                let Some(nurbs_pt) =
                    cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                        cadmpeg_ir::eval::decode::surface_point(
                            ctx,
                            ordered_geometries[nurbs_side],
                            u_n,
                            v_n,
                        ),
                    )?)?
                else {
                    all_agree = false;
                    break;
                };
                let [u_o, v_o] = sample[other_side];
                let Some(other_pt) =
                    cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                        cadmpeg_ir::eval::decode::surface_point(ctx, other_geometry, u_o, v_o),
                    )?)?
                else {
                    all_agree = false;
                    break;
                };
                let p_iso = [iso_pt.x, iso_pt.y, iso_pt.z];
                if !crate::vecmath::points_agree_within(
                    p_iso,
                    [nurbs_pt.x, nurbs_pt.y, nurbs_pt.z],
                    EPS_STORED_SAMPLE,
                ) || !crate::vecmath::points_agree_within(
                    p_iso,
                    [other_pt.x, other_pt.y, other_pt.z],
                    EPS_STORED_SAMPLE,
                ) {
                    all_agree = false;
                    break;
                }
            }
            if all_agree {
                if side_selected.is_some() {
                    return Ok(None);
                }
                side_selected = Some((candidate, free_coord));
            }
        }
        side_candidates[nurbs_side] = side_selected;
    }
    match side_candidates {
        [Some((first, _)), None] => Ok(Some(first)),
        [None, Some((second, _))] => Ok(Some(second)),
        [Some((first, first_free)), Some((second, second_free))] => {
            for pair in record.samples.windows(2) {
                let t0 = 0.5 * (pair[0][0][first_free] + pair[1][0][first_free]);
                let t1 = 0.5 * (pair[0][1][second_free] + pair[1][1][second_free]);
                let Some(p0) =
                    cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                        cadmpeg_ir::eval::decode::curve_point(ctx, &first, t0),
                    )?)?
                else {
                    return Ok(None);
                };
                let Some(p1) =
                    cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                        cadmpeg_ir::eval::decode::curve_point(ctx, &second, t1),
                    )?)?
                else {
                    return Ok(None);
                };
                if !crate::vecmath::points_agree_within(
                    [p0.x, p0.y, p0.z],
                    [p1.x, p1.y, p1.z],
                    EPS_STORED_SAMPLE,
                ) {
                    return Ok(None);
                }
            }
            Ok(Some(first))
        }
        [None, None] => Ok(None),
    }
}

fn sampled_single_face_nurbs_isoline_curve(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    curve_id: u32,
    face_id: u32,
    geometry: &SurfaceGeometry,
) -> Result<Option<CurveGeometry>, CodecError> {
    const EPS_ISO_CONST: f64 = 1.0e-7;
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) = geometry else {
        return Ok(None);
    };
    let mut matching = scan
        .curves
        .two_chart_pcurves
        .iter()
        .filter(|record| record.curve_id == curve_id && record.samples.len() > 2);
    let Some(record) = matching.next() else {
        return Ok(None);
    };
    if matching.next().is_some() {
        return Ok(None);
    }
    let nurbs_side = if record.faces[0] == face_id && record.faces[1] == 0 {
        0
    } else if record.faces[1] == face_id && record.faces[0] == 0 {
        1
    } else {
        return Ok(None);
    };
    let mut selected: Option<CurveGeometry> = None;
    for (fixed_axis, fixed_coord) in [
        (SurfaceParameterAxis::U, 0_usize),
        (SurfaceParameterAxis::V, 1_usize),
    ] {
        let free_coord = 1 - fixed_coord;
        let fixed_knots = match fixed_axis {
            SurfaceParameterAxis::U => nurbs.u_knots(),
            SurfaceParameterAxis::V => nurbs.v_knots(),
        };
        let Some((&k_min, &k_max)) = fixed_knots.first().zip(fixed_knots.last()) else {
            continue;
        };
        let span = (k_max - k_min).max(1.0);
        let mut sum_fixed = 0.0;
        let mut min_fixed = f64::INFINITY;
        let mut max_fixed = f64::NEG_INFINITY;
        let mut min_free = f64::INFINITY;
        let mut max_free = f64::NEG_INFINITY;
        for sample in &record.samples {
            let fval = sample[nurbs_side][fixed_coord];
            let rval = sample[nurbs_side][free_coord];
            sum_fixed += fval;
            min_fixed = min_fixed.min(fval);
            max_fixed = max_fixed.max(fval);
            min_free = min_free.min(rval);
            max_free = max_free.max(rval);
        }
        if !min_fixed.is_finite()
            || !max_fixed.is_finite()
            || (max_fixed - min_fixed) > EPS_ISO_CONST * span
            || !min_free.is_finite()
            || !max_free.is_finite()
            || (max_free - min_free) <= EPS_ISO_CONST
        {
            continue;
        }
        let Ok(sample_count) = u32::try_from(record.samples.len()) else {
            continue;
        };
        let fixed_at = sum_fixed / f64::from(sample_count);
        let Some(iso) = nurbs_surface_isoline(ctx, nurbs, fixed_axis, fixed_at)? else {
            continue;
        };
        let candidate = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(iso));
        let mut all_agree = true;
        for sample in &record.samples {
            let t = sample[nurbs_side][free_coord];
            let Some(iso_pt) =
                cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                    cadmpeg_ir::eval::decode::curve_point(ctx, &candidate, t),
                )?)?
            else {
                all_agree = false;
                break;
            };
            let [u_n, v_n] = sample[nurbs_side];
            let Some(nurbs_pt) =
                cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                    cadmpeg_ir::eval::decode::surface_point(ctx, geometry, u_n, v_n),
                )?)?
            else {
                all_agree = false;
                break;
            };
            if !crate::vecmath::points_agree_within(
                [iso_pt.x, iso_pt.y, iso_pt.z],
                [nurbs_pt.x, nurbs_pt.y, nurbs_pt.z],
                EPS_STORED_SAMPLE,
            ) {
                all_agree = false;
                break;
            }
        }
        if all_agree {
            if selected.is_some() {
                return Ok(None);
            }
            selected = Some(candidate);
        }
    }
    Ok(selected)
}

fn endpoint_nurbs_isoline_curve(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    curve_id: u32,
    faces: [u32; 2],
    geometries: [&SurfaceGeometry; 2],
) -> Result<Option<CurveGeometry>, CodecError> {
    const EPS_ISO_CONST: f64 = 1.0e-7;
    const INTERIOR_STEPS: u32 = 8;
    if scan
        .curves
        .two_chart_pcurves
        .iter()
        .any(|record| record.curve_id == curve_id && record.samples.len() > 2)
    {
        return Ok(None);
    }
    let mut matching = scan
        .curves
        .pcurves
        .iter()
        .filter(|record| record.curve_id == curve_id);
    let Some(pcurve) = matching.next() else {
        return Ok(None);
    };
    if matching.next().is_some() {
        return Ok(None);
    }
    let Some(f0) = pcurve.faces[0].map(std::num::NonZeroU32::get) else {
        return Ok(None);
    };
    let Some(f1) = pcurve.faces[1].map(std::num::NonZeroU32::get) else {
        return Ok(None);
    };
    let (ordered_geometries, endpoints) = if [f0, f1] == faces {
        (
            geometries,
            [pcurve.face_0_endpoints, pcurve.face_1_endpoints],
        )
    } else if [f1, f0] == faces {
        (
            [geometries[1], geometries[0]],
            [pcurve.face_0_endpoints, pcurve.face_1_endpoints],
        )
    } else {
        return Ok(None);
    };

    let extract_side = |side: usize| -> Result<Option<(CurveGeometry, [f64; 2])>, CodecError> {
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) = ordered_geometries[side]
        else {
            return Ok(None);
        };
        let ep = endpoints[side];
        let mut found: Option<(CurveGeometry, [f64; 2])> = None;
        for (fixed_axis, fixed_coord) in [
            (SurfaceParameterAxis::U, 0_usize),
            (SurfaceParameterAxis::V, 1_usize),
        ] {
            let free_coord = 1 - fixed_coord;
            let fixed_knots = match fixed_axis {
                SurfaceParameterAxis::U => nurbs.u_knots(),
                SurfaceParameterAxis::V => nurbs.v_knots(),
            };
            let Some((&k_min, &k_max)) = fixed_knots.first().zip(fixed_knots.last()) else {
                continue;
            };
            let span = (k_max - k_min).max(1.0);
            let f_a = ep[0][fixed_coord];
            let f_b = ep[1][fixed_coord];
            let r_a = ep[0][free_coord];
            let r_b = ep[1][free_coord];
            if ![f_a, f_b, r_a, r_b].into_iter().all(f64::is_finite)
                || (f_a - f_b).abs() > EPS_ISO_CONST * span
                || (r_a - r_b).abs() <= EPS_ISO_CONST
            {
                continue;
            }
            let fixed_at = 0.5 * (f_a + f_b);
            let Some(iso) = nurbs_surface_isoline(ctx, nurbs, fixed_axis, fixed_at)? else {
                continue;
            };
            let candidate = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(iso));
            let mut end_ok = true;
            for (end_idx, t) in [r_a, r_b].into_iter().enumerate() {
                let Some(iso_pt) =
                    cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                        cadmpeg_ir::eval::decode::curve_point(ctx, &candidate, t),
                    )?)?
                else {
                    end_ok = false;
                    break;
                };
                let [u_n, v_n] = ep[end_idx];
                let Some(nurbs_pt) =
                    cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                        cadmpeg_ir::eval::decode::surface_point(
                            ctx,
                            ordered_geometries[side],
                            u_n,
                            v_n,
                        ),
                    )?)?
                else {
                    end_ok = false;
                    break;
                };
                let [u_o, v_o] = endpoints[1 - side][end_idx];
                let Some(other_pt) =
                    cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                        cadmpeg_ir::eval::decode::surface_point(
                            ctx,
                            ordered_geometries[1 - side],
                            u_o,
                            v_o,
                        ),
                    )?)?
                else {
                    end_ok = false;
                    break;
                };
                let p_iso = [iso_pt.x, iso_pt.y, iso_pt.z];
                if !crate::vecmath::points_agree_within(
                    p_iso,
                    [nurbs_pt.x, nurbs_pt.y, nurbs_pt.z],
                    EPS_STORED_SAMPLE,
                ) || !crate::vecmath::points_agree_within(
                    p_iso,
                    [other_pt.x, other_pt.y, other_pt.z],
                    EPS_STORED_SAMPLE,
                ) {
                    end_ok = false;
                    break;
                }
            }
            if end_ok {
                if found.is_some() {
                    return Ok(None);
                }
                found = Some((candidate, [r_a, r_b]));
            }
        }
        Ok(found)
    };

    let side0 = extract_side(0)?;
    let side1 = extract_side(1)?;
    match (side0, side1) {
        (Some((iso0, [a0, b0])), Some((iso1, [a1, b1]))) => {
            for step in 1..=INTERIOR_STEPS {
                let frac = f64::from(step) / f64::from(INTERIOR_STEPS + 1);
                let t0 = a0 + frac * (b0 - a0);
                let t1 = a1 + frac * (b1 - a1);
                let Some(p0) =
                    cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                        cadmpeg_ir::eval::decode::curve_point(ctx, &iso0, t0),
                    )?)?
                else {
                    return Ok(None);
                };
                let Some(p1) =
                    cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                        cadmpeg_ir::eval::decode::curve_point(ctx, &iso1, t1),
                    )?)?
                else {
                    return Ok(None);
                };
                if !crate::vecmath::points_agree_within(
                    [p0.x, p0.y, p0.z],
                    [p1.x, p1.y, p1.z],
                    EPS_STORED_SAMPLE,
                ) {
                    return Ok(None);
                }
            }
            Ok(Some(iso0))
        }
        (Some((iso, [a, b])), None) | (None, Some((iso, [a, b]))) => {
            let other_side = if matches!(
                ordered_geometries[0],
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
            ) && !matches!(
                ordered_geometries[1],
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
            ) {
                1
            } else if matches!(
                ordered_geometries[1],
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
            ) && !matches!(
                ordered_geometries[0],
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
            ) {
                0
            } else {
                return Ok(None);
            };
            let SurfaceGeometry::Solved(other_solved) = ordered_geometries[other_side] else {
                return Ok(None);
            };
            if !matches!(
                other_solved,
                SolvedSurfaceGeometry::Plane(_)
                    | SolvedSurfaceGeometry::Cylinder(_)
                    | SolvedSurfaceGeometry::Cone(_)
                    | SolvedSurfaceGeometry::Sphere(_)
                    | SolvedSurfaceGeometry::Torus(_)
            ) {
                return Ok(None);
            }
            for step in 1..=INTERIOR_STEPS {
                let frac = f64::from(step) / f64::from(INTERIOR_STEPS + 1);
                let t = a + frac * (b - a);
                let Some(pt) =
                    cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                        cadmpeg_ir::eval::decode::curve_point(ctx, &iso, t),
                    )?)?
                else {
                    return Ok(None);
                };
                let scale = pt.x.abs().max(pt.y.abs()).max(pt.z.abs()).max(1.0);
                let Some(dist) = other_solved.signed_distance(pt.get()) else {
                    return Ok(None);
                };
                if !dist.is_finite() || dist.abs() > EPS_STORED_SAMPLE * scale {
                    return Ok(None);
                }
            }
            Ok(Some(iso))
        }
        (None, None) => Ok(None),
    }
}

fn extrusion_plane_boundary_curve(
    nurbs: &NurbsSurface,
    surface_id: u32,
    plane: PlaneEquation,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Option<(CurveGeometry, NurbsBoundaryKind)> {
    if let Some(geometry) = nurbs_plane_boundary_curve(nurbs, plane) {
        return Some((geometry, NurbsBoundaryKind::ExtrusionPlane));
    }
    cubic_extrusion_plane_generator_curve(nurbs, surface_id, plane, losses)
        .map(|geometry| (geometry, NurbsBoundaryKind::ExtrusionPlaneSectionGenerator))
}

pub(in super::super) fn transfer_nurbs_boundary_curves(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<TransferredNurbsBoundaryCurves, CodecError> {
    let mut result = TransferredNurbsBoundaryCurves {
        ids: BTreeSet::new(),
        endpoint_witnesses: BTreeSet::new(),
        extrusion_plane_count: 0,
        extrusion_plane_section_generator_count: 0,
        shared_extrusion_generator_count: 0,
    };
    let surface_positions = ModelSurfacePositions::new(&ir.geometry.surfaces);
    let joined_topology_rows: Vec<_> = scan.curves.joined_topology_rows().cloned().collect();
    let mut curve_ids = model_curve_ids(ir);
    for row in crate::identity::uniquely_identified_rows(&joined_topology_rows, |row| row.id) {
        let geometry = |surface_id| {
            surface_positions
                .named("creo:visibgeom:surface#", surface_id)
                .and_then(NamedSurfaces::unique)
                .map(|position| source_carriers.surface_geometry(&ir.geometry.surfaces[position]))
        };
        let resolved = match row.faces {
            [Some(only_face), None] | [None, Some(only_face)] => {
                let Some(only_row) =
                    crate::surface::unique_surface_row(&scan.surfaces.rows, only_face.get())
                else {
                    continue;
                };
                let Some(only_geometry) = geometry(only_row.id) else {
                    continue;
                };
                sampled_single_face_nurbs_isoline_curve(
                    ctx,
                    scan,
                    row.id,
                    only_row.id,
                    only_geometry,
                )?
                .map(|geometry| (geometry, NurbsBoundaryKind::SampledIsoline))
            }
            [Some(first_face), Some(second_face)] => {
                let Some(first) =
                    crate::surface::unique_surface_row(&scan.surfaces.rows, first_face.get())
                else {
                    continue;
                };
                let Some(second) =
                    crate::surface::unique_surface_row(&scan.surfaces.rows, second_face.get())
                else {
                    continue;
                };
                let Some(first_geometry) = geometry(first.id) else {
                    continue;
                };
                let Some(second_geometry) = geometry(second.id) else {
                    continue;
                };
                let resolved = match (first.kind, second.kind, first_geometry, second_geometry) {
                    (
                        crate::surface::SurfaceKind::Extrusion(_),
                        crate::surface::SurfaceKind::Plane,
                        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)),
                        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)),
                    ) => {
                        let origin = plane_surface.origin().get();
                        let normal = plane_surface.frame().axis().as_raw();
                        let plane = PlaneEquation {
                            origin: [origin.x, origin.y, origin.z],
                            normal: [normal.x, normal.y, normal.z],
                        };
                        extrusion_plane_boundary_curve(nurbs, first.id, plane, losses)
                    }
                    (
                        crate::surface::SurfaceKind::Plane,
                        crate::surface::SurfaceKind::Extrusion(_),
                        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface_2)),
                        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)),
                    ) => {
                        let origin = plane_surface_2.origin();
                        let normal = plane_surface_2.frame().axis().as_raw();
                        let plane = PlaneEquation {
                            origin: [origin.x, origin.y, origin.z],
                            normal: [normal.x, normal.y, normal.z],
                        };
                        extrusion_plane_boundary_curve(nurbs, second.id, plane, losses)
                    }
                    (
                        crate::surface::SurfaceKind::Extrusion(_),
                        crate::surface::SurfaceKind::Extrusion(_),
                        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(first_nurbs)),
                        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(second_nurbs)),
                    ) => shared_extrusion_generator_curve(first_nurbs, second_nurbs)
                        .map(|geometry| (geometry, NurbsBoundaryKind::SharedExtrusionGenerator)),
                    _ => None,
                };
                let untrimmed_resolved = match resolved {
                    Some((geometry, kind)) => {
                        let mut keep = true;
                        if let Some(boundary_endpoints) =
                            nonperiodic_nurbs_endpoint_points(ctx, &geometry)?
                        {
                            let model_surfaces = ModelSurfaceIndex::new(&ir.geometry.surfaces);
                            let mapped = mapped_face_paths(
                                ctx,
                                scan,
                                &model_surfaces,
                                source_carriers,
                                row,
                                |_, _| true,
                            )?;
                            if mapped.supplied {
                                let agrees = |a: [f64; 3], b: [f64; 3]| {
                                    finite_model_point(a)
                                        .zip(finite_model_point(b))
                                        .is_some_and(|(a, b)| {
                                            crate::vecmath::points_agree_within(
                                                a.get().into(),
                                                b.get().into(),
                                                EPS_STORED_SAMPLE,
                                            )
                                        })
                                };
                                let matches_endpoints = |path: [[f64; 3]; 2]| {
                                    (agrees(path[0], boundary_endpoints[0])
                                        && agrees(path[1], boundary_endpoints[1]))
                                        || (agrees(path[0], boundary_endpoints[1])
                                            && agrees(path[1], boundary_endpoints[0]))
                                };
                                if mapped.paths.is_empty()
                                    || !mapped.paths.into_iter().all(matches_endpoints)
                                {
                                    keep = false;
                                }
                            }
                        }
                        keep.then_some((geometry, kind))
                    }
                    None => None,
                };
                match untrimmed_resolved {
                    Some(found) => Some(found),
                    None => {
                        let sampled = sampled_nurbs_isoline_curve(
                            ctx,
                            scan,
                            row.id,
                            [first.id, second.id],
                            [first_geometry, second_geometry],
                        )?;
                        let iso = match sampled {
                            Some(found) => Some(found),
                            None => endpoint_nurbs_isoline_curve(
                                ctx,
                                scan,
                                row.id,
                                [first.id, second.id],
                                [first_geometry, second_geometry],
                            )?,
                        };
                        iso.map(|geometry| (geometry, NurbsBoundaryKind::SampledIsoline))
                    }
                }
            }
            [None, None] => continue,
        };
        let Some((geometry, kind)) = resolved else {
            continue;
        };
        let (curve_namespace, section_name) = scan.curves.curve_namespace(row.id);
        let id = crate::identity::compose_checked::<CurveId>(curve_namespace, row.id)?;
        if !curve_ids.insert(id.clone()) {
            continue;
        }
        annotate(
            annotations,
            &id,
            section_name,
            cadmpeg_core::decode::u64_from_index(row.offset),
            match kind {
                NurbsBoundaryKind::ExtrusionPlane => "extrusion_plane_nurbs_boundary",
                NurbsBoundaryKind::ExtrusionPlaneSectionGenerator => {
                    "extrusion_plane_nurbs_section_generator"
                }
                NurbsBoundaryKind::SharedExtrusionGenerator => "shared_extrusion_nurbs_generator",
                NurbsBoundaryKind::SampledIsoline => "sampled_nurbs_isoline",
            },
            Exactness::Derived,
        )?;
        ctx.charge_entities(1, "admit Creo model curves")?;
        source_carriers.admit_curve(
            ctx,
            ir,
            Curve {
                parameter_range: None,
                id: crate::identity::copy_checked_id(id.as_str())?,
                geometry,
                source_object: Some(SourceObjectAssociation {
                    geometry_role: None,
                    format: cadmpeg_ir::codec_id!("creo"),
                    object_id: cadmpeg_core::text::NonBlankString::new(format!(
                        "{section_name}:{}",
                        row.id
                    ))
                    .ok_or_else(|| {
                        cadmpeg_core::CodecError::malformed("source object_id must not be empty")
                    })?,
                    instance_path: Vec::new(),
                }),
            },
        )?;
        if matches!(kind, NurbsBoundaryKind::SampledIsoline) {
            cadmpeg_ir::report::loss::withdraw(
                losses,
                &crate::loss::CreoLossCode::SampledPcurveCarrierUnresolved.kind(),
                row.id,
            );
        }
        result
            .ids
            .insert(crate::identity::copy_checked_id(id.as_str())?);
        if !matches!(kind, NurbsBoundaryKind::SampledIsoline) {
            result.endpoint_witnesses.insert(id);
        }
        match kind {
            NurbsBoundaryKind::ExtrusionPlane => result.extrusion_plane_count += 1,
            NurbsBoundaryKind::ExtrusionPlaneSectionGenerator => {
                result.extrusion_plane_section_generator_count += 1;
            }
            NurbsBoundaryKind::SharedExtrusionGenerator => {
                result.shared_extrusion_generator_count += 1;
            }
            NurbsBoundaryKind::SampledIsoline => {}
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::resolve_carrier_intersection_curve;
    use crate::test_support::{cylinder_geometry, model_surface, plane_geometry};
    use std::collections::BTreeSet;

    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::geometry::{
        nurbs::NurbsSurface, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
        SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{CurveId, SurfaceId};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::AnnotationBuilder;

    use super::transfer_carrier_intersection_curves;
    use super::transfer_nurbs_boundary_curves;
    use crate::decode::analytic::equations::CarrierEquation;
    use crate::decode::analytic::pcurves::ModelSurfaceIndex;
    use crate::decode::source_carriers::SourceUnitCarriers;
    use crate::plane::PlaneEquation;
    use crate::topology::{HalfEdge, HalfEdgeId, HalfEdgeVertexIncidence};
    use crate::{container, curve, surface};

    #[test]
    fn coplanar_face_edge_line_needs_a_face_path_onto_both_solved_endpoints() {
        let plane = |origin, normal| PlaneEquation { origin, normal };
        let faces = [
            plane([0.0, 0.0, 2.0], [0.0, 0.0, 1.0]),
            plane([5.0, 1.0, 2.0], [0.0, 0.0, -1.0]),
        ];
        let points = [[1.0, 0.0, 2.0], [1.0, 3.0, 2.0]];
        let missing = [[1.0, 0.0, 2.0], [1.25, 3.0, 2.0]];
        for path in [points, [points[1], points[0]]] {
            let Some(CurveGeometry::Solved(SolvedCurveGeometry::Line(line))) =
                super::coplanar_face_edge_line(faces, points, &[missing, path])
            else {
                panic!("line through the solved endpoints");
            };
            let origin = line.origin().get();
            let direction = *line.direction().as_raw();
            assert_eq!([origin.x, origin.y, origin.z], points[0]);
            assert_eq!([direction.x, direction.y, direction.z], [0.0, 1.0, 0.0]);
        }
        assert!(super::coplanar_face_edge_line(faces, points, &[missing]).is_none());
        assert!(super::coplanar_face_edge_line(
            faces,
            [points[0], points[0]],
            &[[points[0], points[0]]]
        )
        .is_none());
        let offset = [faces[0], plane([0.0, 0.0, 3.0], [0.0, 0.0, 1.0])];
        assert!(super::coplanar_face_edge_line(offset, points, &[points]).is_none());
        let crossing = [faces[0], plane([1.0, 0.0, 0.0], [1.0, 0.0, 0.0])];
        assert!(super::coplanar_face_edge_line(crossing, points, &[points]).is_none());
    }

    #[test]
    fn a_sampled_edge_states_no_planar_chord() {
        let mut scan = crate::test_support::empty_container_scan();
        scan.curves.pcurves = vec![curve::PcurveEndpoints {
            curve_id: 10,
            faces: [1, 2].map(std::num::NonZeroU32::new),
            face_0_endpoints: [[0.0, 0.0], [2.0, 0.0]],
            face_1_endpoints: [[0.0, 0.0], [2.0, 0.0]],
            offset: 0,
        }];
        let row = curve::CurveTopologyRow {
            id: 10,
            type_byte: 1,
            feature_id: 0,
            directions: [0x01, 0xf6],
            faces: [1, 2].map(std::num::NonZeroU32::new),
            next_edges: [10, 10],
            offset: 0,
        };
        let surfaces = [1, 2].map(|id| {
            model_surface(
                id,
                crate::test_support::plane_geometry(
                    [0.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0],
                    [1.0, 0.0, 0.0],
                ),
            )
        });
        let paths = |scan: &crate::container::ContainerScan<'_>| {
            crate::decode::with_service_context(|ctx| {
                super::mapped_face_paths(
                    ctx,
                    scan,
                    &ModelSurfaceIndex::new(&surfaces),
                    &SourceUnitCarriers::default(),
                    &row,
                    super::is_straight_plane_path,
                )
            })
            .expect("bounded chart evaluation")
            .paths
        };
        assert_eq!(paths(&scan).len(), 2);
        scan.curves.two_chart_pcurves = vec![curve::TwoChartPcurveSamples {
            curve_id: 10,
            faces: [1, 2],
            samples: vec![[[0.0, 0.0]; 2], [[1.0, 1.0]; 2], [[2.0, 0.0]; 2]],
            offset: 0,
        }];
        assert!(paths(&scan).is_empty());
    }

    #[test]
    fn shared_cylinder_generator_line_needs_one_generator_and_agreeing_paths() {
        use crate::decode::analytic::equations::CylinderEquation;

        let cylinder = |origin, radius| CylinderEquation {
            origin,
            axis: [0.0, 0.0, 1.0],
            ref_direction: [1.0, 0.0, 0.0],
            radius,
        };
        let faces = [
            cylinder([0.0, 0.0, 0.0], 2.0),
            cylinder([0.0, 0.0, 5.0], 2.0),
        ];
        let points = [[2.0, 0.0, 0.0], [2.0, 0.0, 6.0]];
        for paths in [Vec::new(), vec![points], vec![[points[1], points[0]]]] {
            let Some(CurveGeometry::Solved(SolvedCurveGeometry::Line(line))) =
                super::shared_cylinder_generator_line(faces, points, !paths.is_empty(), &paths)
            else {
                panic!("generator through the solved endpoints");
            };
            let origin = line.origin().get();
            let direction = *line.direction().as_raw();
            assert_eq!([origin.x, origin.y, origin.z], points[0]);
            assert_eq!([direction.x, direction.y, direction.z], [0.0, 0.0, 1.0]);
        }
        let mismatch = [[0.0, 2.0, 0.0], [0.0, 2.0, 6.0]];
        assert!(super::shared_cylinder_generator_line(faces, points, true, &[mismatch]).is_none());
        let skew = [[2.0, 0.0, 0.0], [0.0, 2.0, 6.0]];
        assert!(super::shared_cylinder_generator_line(faces, skew, true, &[skew]).is_none());
        let outside = [[2.5, 0.0, 0.0], [2.5, 0.0, 6.0]];
        assert!(super::shared_cylinder_generator_line(faces, outside, true, &[outside]).is_none());
        for other in [
            cylinder([0.0, 0.0, 0.0], 3.0),
            cylinder([1.0, 0.0, 0.0], 2.0),
        ] {
            assert!(super::shared_cylinder_generator_line(
                [faces[0], other],
                points,
                true,
                &[points]
            )
            .is_none());
        }
    }

    #[test]
    fn shared_sphere_seam_circle_requires_one_agreeing_sibling_circle() {
        use cadmpeg_ir::geometry::Curve;

        let mut scan = crate::test_support::empty_container_scan();
        let face = |id| std::num::NonZeroU32::new(id).expect("nonzero face");
        let row = |id, faces| curve::CurveTopologyRow {
            id,
            type_byte: 1,
            feature_id: 1,
            directions: [1, 1],
            faces,
            next_edges: [0, 0],
            offset: 0,
        };
        let curve = |id: u32, circle: bool| {
            let geometry = if circle {
                CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                    cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                        Point3::new(0.0, 0.0, 0.0),
                        Vector3::new(0.0, 0.0, 1.0),
                        Vector3::new(1.0, 0.0, 0.0),
                        2.0,
                    )
                    .expect("circle fixture"),
                ))
            } else {
                CurveGeometry::Solved(SolvedCurveGeometry::Line(
                    cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                        Point3::new(0.0, 0.0, 0.0),
                        Vector3::new(1.0, 0.0, 0.0),
                    )
                    .expect("line fixture"),
                ))
            };
            Curve {
                parameter_range: None,
                id: crate::identity::compose_checked::<CurveId>(
                    &crate::identity::VISIBGEOM_CURVE,
                    id,
                )
                .expect("curve id"),
                geometry,
                source_object: None,
            }
        };
        let rows = [
            row(10, [Some(face(1)), Some(face(2))]),
            row(11, [Some(face(2)), Some(face(1))]),
            row(12, [Some(face(1)), Some(face(3))]),
        ];
        scan.curves.topology_rows.extend(rows.iter().cloned());
        let curves = [curve(10, true), curve(12, true)];
        let points = [[2.0, 0.0, 0.0], [0.0, 2.0, 0.0]];
        let geometry = super::shared_sphere_seam_circle(
            &scan,
            &curves,
            &SourceUnitCarriers::default(),
            &rows,
            &rows[1],
            points,
        )
        .expect("one sibling circle through both endpoints");
        assert!(matches!(
            geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(_))
        ));
        let off_circle = [[2.0, 0.0, 0.0], [0.0, 0.0, 2.0]];
        assert!(super::shared_sphere_seam_circle(
            &scan,
            &curves,
            &SourceUnitCarriers::default(),
            &rows,
            &rows[1],
            off_circle
        )
        .is_none());
        let line_only = [curve(10, false), curve(12, true)];
        assert!(super::shared_sphere_seam_circle(
            &scan,
            &line_only,
            &SourceUnitCarriers::default(),
            &rows,
            &rows[1],
            points
        )
        .is_none());
    }

    #[test]
    fn cylinder_generator_paths_keep_constant_u_chart_paths() {
        const EPS_GENERATOR_PATH_TEST: f64 = 1e-12;

        let tau = std::f64::consts::TAU;
        let mut scan = crate::test_support::empty_container_scan();
        scan.curves.two_chart_pcurves = vec![
            curve::TwoChartPcurveSamples {
                curve_id: 10,
                faces: [1, 2],
                samples: vec![[[0.0, 0.0], [tau, 0.0]], [[0.0, 6.0], [tau, 6.0]]],
                offset: 0,
            },
            curve::TwoChartPcurveSamples {
                curve_id: 10,
                faces: [1, 2],
                samples: vec![[[0.0, 0.0], [tau, 0.0]], [[1.0, 6.0], [tau, 6.0]]],
                offset: 1,
            },
        ];
        let row = curve::CurveTopologyRow {
            id: 10,
            type_byte: 1,
            feature_id: 0,
            directions: [0x01, 0xf6],
            faces: [std::num::NonZeroU32::new(1), std::num::NonZeroU32::new(2)],
            next_edges: [10, 10],
            offset: 0,
        };
        let mut ir = CadIr::empty();
        ir.geometry.surfaces.extend([1, 2].map(|id| {
            model_surface(
                id,
                cylinder_geometry([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 2.0),
            )
        }));
        let mapped = crate::decode::with_service_context(|ctx| {
            super::mapped_face_paths(
                ctx,
                &scan,
                &crate::decode::analytic::pcurves::ModelSurfaceIndex::new(&ir.geometry.surfaces),
                &crate::decode::source_carriers::SourceUnitCarriers::default(),
                &row,
                super::is_cylinder_generator_path,
            )
        })
        .expect("bounded chart evaluation");
        assert!(mapped.supplied);
        assert_eq!(mapped.paths.len(), 3);
        for path in mapped.paths {
            for (point, height) in path.into_iter().zip([0.0, 6.0]) {
                for (actual, expected) in point.into_iter().zip([2.0, 0.0, height]) {
                    assert!((actual - expected).abs() <= EPS_GENERATOR_PATH_TEST);
                }
            }
        }
    }

    #[test]
    fn plane_paths_keep_straight_chart_paths() {
        let mut scan = crate::test_support::empty_container_scan();
        let samples = |middle| {
            let point = |uv| [uv, uv];
            vec![point([0.0, 0.0]), point(middle), point([4.0, 2.0])]
        };
        scan.curves.two_chart_pcurves = [[2.0, 1.0], [2.0, 1.5]]
            .into_iter()
            .map(|middle| curve::TwoChartPcurveSamples {
                curve_id: 10,
                faces: [1, 3],
                samples: samples(middle),
                offset: 0,
            })
            .collect();
        let row = curve::CurveTopologyRow {
            id: 10,
            type_byte: 1,
            feature_id: 0,
            directions: [0x01, 0xf6],
            faces: [std::num::NonZeroU32::new(1), std::num::NonZeroU32::new(2)],
            next_edges: [10, 10],
            offset: 0,
        };
        let mut ir = CadIr::empty();
        ir.geometry
            .surfaces
            .push(crate::test_support::xy_plane_surface(1));
        let mapped = crate::decode::with_service_context(|ctx| {
            super::mapped_face_paths(
                ctx,
                &scan,
                &ModelSurfaceIndex::new(&ir.geometry.surfaces),
                &SourceUnitCarriers::default(),
                &row,
                super::is_straight_plane_path,
            )
        })
        .expect("bounded chart evaluation");
        assert_eq!(mapped.paths, [[[0.0, 0.0, 0.0], [4.0, 2.0, 0.0]]]);
    }

    #[test]
    fn carrier_intersection_rejects_solved_endpoints_off_candidate() {
        let first = CarrierEquation::Plane(PlaneEquation {
            origin: [0.0, 0.0, 0.0],
            normal: [0.0, 1.0, 0.0],
        });
        let second = CarrierEquation::Plane(PlaneEquation {
            origin: [0.0, 0.0, 0.0],
            normal: [0.0, 0.0, 1.0],
        });
        let off_candidate = [[0.0, 0.0, 1.0], [1.0, 0.0, 1.0]];

        assert!(resolve_carrier_intersection_curve(
            first,
            second,
            Some(off_candidate),
            None,
            false
        )
        .is_none());
        assert!(
            resolve_carrier_intersection_curve(first, second, Some(off_candidate), None, true)
                .is_some()
        );
        assert!(resolve_carrier_intersection_curve(first, second, None, None, false).is_some());
    }

    #[test]
    fn plane_intersection_survives_inconsistent_endpoint_witness() {
        let mut scan = crate::test_support::empty_container_scan();
        scan.surfaces.rows = [1_u32, 2, 3]
            .into_iter()
            .map(|id| surface::SurfaceRow {
                id,
                kind: surface::SurfaceKind::Plane,
                feature_id: 0,
                reversed: false,
                boundary_type: crate::surface::BoundaryType::Code00,
                next_surface: 0,
                offset: 0,
            })
            .collect();
        scan.curves.topology_rows = vec![curve::CurveTopologyRow {
            id: 10,
            type_byte: 0,
            feature_id: 0,
            directions: [0x01, 0xf6],
            faces: [std::num::NonZeroU32::new(1), std::num::NonZeroU32::new(2)],
            next_edges: [10, 10],
            offset: 0,
        }];
        scan.curves.pcurves = vec![curve::PcurveEndpoints {
            curve_id: 10,
            faces: [1, 3].map(std::num::NonZeroU32::new),
            face_0_endpoints: [[0.0, 1.0], [1.0, 1.0]],
            face_1_endpoints: [[0.0, 0.0], [1.0, 0.0]],
            offset: 0,
        }];
        scan.topology.half_edges = vec![
            HalfEdge {
                id: HalfEdgeId {
                    curve_id: 10,
                    side: crate::topology::Side::Zero,
                },
                face_id: std::num::NonZeroU32::new(1),
                next: None,
            },
            HalfEdge {
                id: HalfEdgeId {
                    curve_id: 10,
                    side: crate::topology::Side::One,
                },
                face_id: std::num::NonZeroU32::new(2),
                next: None,
            },
        ];
        scan.topology.vertices = vec![
            crate::topology::TopologicalVertex::new_for_test(
                1,
                vec![HalfEdgeId {
                    curve_id: 10,
                    side: crate::topology::Side::Zero,
                }],
            )
            .expect("valid vertex fixture"),
            crate::topology::TopologicalVertex::new_for_test(
                2,
                vec![HalfEdgeId {
                    curve_id: 10,
                    side: crate::topology::Side::One,
                }],
            )
            .expect("valid vertex fixture"),
        ];
        scan.topology.half_edge_vertex_incidence = vec![
            HalfEdgeVertexIncidence {
                half_edge: HalfEdgeId {
                    curve_id: 10,
                    side: crate::topology::Side::Zero,
                },
                start_vertex_id: std::num::NonZeroU32::new(1).expect("one-based vertex fixture"),
                end_vertex_id: std::num::NonZeroU32::new(2),
            },
            HalfEdgeVertexIncidence {
                half_edge: HalfEdgeId {
                    curve_id: 10,
                    side: crate::topology::Side::One,
                },
                start_vertex_id: std::num::NonZeroU32::new(2).expect("one-based vertex fixture"),
                end_vertex_id: std::num::NonZeroU32::new(1),
            },
        ];

        let mut ir = CadIr::empty();
        ir.geometry.surfaces.extend([
            model_surface(
                1,
                plane_geometry([0.0, 2.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]),
            ),
            model_surface(
                2,
                plane_geometry([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
            ),
            Surface {
                id: SurfaceId::mint("creo:visibgeom:surface#3".to_string())
                    .expect("identity grammar"),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
                source_object: None,
            },
        ]);

        let transferred = crate::decode::with_service_context(|ctx| {
            transfer_carrier_intersection_curves(
                ctx,
                &scan,
                &mut ir,
                &mut AnnotationBuilder::new(),
                &BTreeSet::new(),
                &mut crate::decode::source_carriers::SourceUnitCarriers::default(),
            )
        })
        .expect("valid source object identity");
        assert_eq!(
            transferred,
            BTreeSet::from([
                CurveId::mint("creo:visibgeom:curve#10".to_string()).expect("identity grammar")
            ])
        );
        assert!(matches!(ir
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id
            == CurveId::mint("creo:visibgeom:curve#10".to_string()).expect("identity grammar"))
        .map(|curve| &curve.geometry), Some(CurveGeometry::Solved(SolvedCurveGeometry::Line(line_curve)))
            if {
                let origin = line_curve.origin().get();
                let direction = *line_curve.direction().as_raw();
                origin.x == 0.0
                    && origin.y == 2.0
                    && origin.z == 0.0
                    && direction.x == 1.0
                    && direction.y == 0.0
                    && direction.z == 0.0
            }));
    }

    fn nurbs_boundary_fixture(
        duplicate_extrusion: bool,
    ) -> (container::ContainerScan<'static>, CadIr) {
        let mut scan = crate::test_support::empty_container_scan();
        scan.surfaces.rows = vec![
            surface::SurfaceRow {
                id: 1,
                kind: surface::SurfaceKind::Extrusion(crate::surface::ExtrusionVariant::Linear),
                feature_id: 0,
                reversed: false,
                boundary_type: crate::surface::BoundaryType::Code00,
                next_surface: 0,
                offset: 0,
            },
            surface::SurfaceRow {
                id: 2,
                kind: surface::SurfaceKind::Plane,
                feature_id: 0,
                reversed: false,
                boundary_type: crate::surface::BoundaryType::Code00,
                next_surface: 0,
                offset: 0,
            },
        ];
        scan.curves.topology_rows = vec![curve::CurveTopologyRow {
            id: 10,
            type_byte: 0,
            feature_id: 0,
            directions: [0; 2],
            faces: [std::num::NonZeroU32::new(1), std::num::NonZeroU32::new(2)],
            next_edges: [10, 10],
            offset: 0,
        }];

        let extrusion = Surface {
            id: SurfaceId::mint("creo:visibgeom:surface#1".to_string()).expect("identity grammar"),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
                NurbsSurface::from_lanes(
                    cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                        1,
                        vec![0.0, 0.0, 1.0, 1.0],
                        false,
                    ),
                    cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                        1,
                        vec![0.0, 0.0, 1.0, 1.0],
                        false,
                    ),
                    cadmpeg_ir::geometry::nurbs::NurbsSurfaceLanes::new(
                        vec![
                            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                            vec![Point3::new(1.0, 0.0, 1.0), Point3::new(1.0, 1.0, 1.0)],
                        ],
                        None,
                    ),
                    false,
                )
                .expect("valid test surface"),
            )),
            source_object: None,
        };
        let plane = model_surface(
            2,
            plane_geometry([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        );
        let mut ir = CadIr::empty();
        ir.geometry.surfaces.push(extrusion.clone());
        if duplicate_extrusion {
            ir.geometry.surfaces.push(extrusion);
        }
        ir.geometry.surfaces.push(plane);
        (scan, ir)
    }

    #[test]
    fn nurbs_boundary_rejects_duplicate_model_surface_ids() {
        let (scan, mut ir) = nurbs_boundary_fixture(true);
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[0], &arena, &DecodePolicy::default())
            .expect("test decode context");

        let result = transfer_nurbs_boundary_curves(
            &ctx,
            &scan,
            &mut ir,
            &mut AnnotationBuilder::new(),
            &mut Vec::new(),
            &mut crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
        .expect("transfer should not fail");

        assert!(result.ids.is_empty());
        assert!(ir.geometry.curves.is_empty());
    }

    #[test]
    fn supplied_cylinder_generator_paths_must_map_onto_both_endpoints() {
        use crate::decode::analytic::equations::CylinderEquation;

        let cylinder = |origin, radius| CylinderEquation {
            origin,
            axis: [0.0, 0.0, 1.0],
            ref_direction: [1.0, 0.0, 0.0],
            radius,
        };
        let faces = [
            cylinder([0.0, 0.0, 0.0], 2.0),
            cylinder([0.0, 0.0, 5.0], 2.0),
        ];
        let points = [[2.0, 0.0, 0.0], [2.0, 0.0, 6.0]];
        assert!(super::shared_cylinder_generator_line(faces, points, false, &[]).is_some());
        assert!(super::shared_cylinder_generator_line(faces, points, true, &[]).is_none());

        let mut scan = crate::test_support::empty_container_scan();
        scan.curves.two_chart_pcurves = vec![curve::TwoChartPcurveSamples {
            curve_id: 10,
            faces: [1, 2],
            samples: vec![[[0.0, 0.0], [0.0, 0.0]], [[1.0, 6.0], [0.5, 6.0]]],
            offset: 0,
        }];
        let row = curve::CurveTopologyRow {
            id: 10,
            type_byte: 1,
            feature_id: 0,
            directions: [0x01, 0xf6],
            faces: [std::num::NonZeroU32::new(1), std::num::NonZeroU32::new(2)],
            next_edges: [10, 10],
            offset: 0,
        };
        let mapped = crate::decode::with_service_context(|ctx| {
            super::mapped_face_paths(
                ctx,
                &scan,
                &ModelSurfaceIndex::new(&[]),
                &SourceUnitCarriers::default(),
                &row,
                super::is_cylinder_generator_path,
            )
        })
        .expect("bounded chart evaluation");
        assert!(mapped.supplied);
        assert!(mapped.paths.is_empty());
    }

    #[test]
    fn shared_sphere_seam_circle_compares_and_returns_source_units() {
        use cadmpeg_ir::geometry::Curve;
        use cadmpeg_ir::scalar::PositiveReal;

        let scan = crate::test_support::empty_container_scan();
        let face = |id| std::num::NonZeroU32::new(id).expect("nonzero face");
        let row = |id, faces| curve::CurveTopologyRow {
            id,
            type_byte: 1,
            feature_id: 1,
            directions: [1, 1],
            faces,
            next_edges: [0, 0],
            offset: 0,
        };
        let rows = [
            row(10, [Some(face(1)), Some(face(2))]),
            row(11, [Some(face(2)), Some(face(1))]),
        ];
        let source_curve = Curve {
            parameter_range: None,
            id: crate::identity::compose_checked::<CurveId>(&crate::identity::VISIBGEOM_CURVE, 10)
                .expect("curve id"),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    2.0,
                )
                .expect("circle fixture"),
            )),
            source_object: None,
        };
        let mut carriers = SourceUnitCarriers::new(PositiveReal::new(25.4));
        let mut ir = CadIr::empty();
        crate::decode::with_service_context(|ctx| carriers.admit_curve(ctx, &mut ir, source_curve))
            .expect("admit source curve");
        let points = [[2.0, 0.0, 0.0], [0.0, 2.0, 0.0]];
        let geometry = super::shared_sphere_seam_circle(
            &scan,
            &ir.geometry.curves,
            &carriers,
            &rows,
            &rows[1],
            points,
        )
        .expect("source-unit sibling circle through both endpoints");
        let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) = geometry else {
            panic!("circle geometry");
        };
        assert!((circle.radius().get() - 2.0).abs() <= 1.0e-12);
    }

    #[test]
    fn trimmed_extrusion_boundary_pcurve_does_not_emit_untrimmed_nurbs_witness() {
        let frame =
            crate::surface::PositionalFrame::new([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
                .expect("frame");
        let directrix = crate::legacy_geometry::LegacyHermiteSpline {
            points: vec![[0.0, 0.0, 0.0], [10.0, 2.0, 0.0]],
            tangents: vec![[10.0, 6.0, 0.0], [10.0, -2.0, 0.0]],
            params: vec![0.0, 1.0],
        };
        let nurbs = crate::decode::sweep::nurbs::legacy_tabulated_cylinder_nurbs_surface(
            frame,
            &directrix,
            [0.0, 5.0],
        )
        .expect("extrusion NURBS");
        let run = |us: &[f64], losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>| {
            let mut scan = crate::test_support::empty_container_scan();
            scan.surfaces.rows.push(crate::test_support::surface_row(
                10,
                crate::surface::SurfaceKind::Extrusion(
                    crate::surface::ExtrusionVariant::TabulatedCylinder,
                ),
                1,
                0,
            ));
            scan.surfaces.rows.push(crate::test_support::surface_row(
                11,
                crate::surface::SurfaceKind::Plane,
                1,
                0,
            ));
            scan.curves.topology_rows.push(curve::CurveTopologyRow {
                id: 20,
                type_byte: 1,
                feature_id: 1,
                directions: [0x01, 0xf6],
                faces: [std::num::NonZeroU32::new(10), std::num::NonZeroU32::new(11)],
                next_edges: [20, 20],
                offset: 0,
            });
            let samples = us
                .iter()
                .map(|&u| {
                    let p = cadmpeg_ir::eval::decode::nurbs_surface_point(
                        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                        &nurbs,
                        u,
                        0.0,
                    )
                    .expect("sample")
                    .get();
                    [[u, 0.0], [p.x, p.y]]
                })
                .collect();
            scan.curves
                .two_chart_pcurves
                .push(curve::TwoChartPcurveSamples {
                    curve_id: 20,
                    faces: [10, 11],
                    samples,
                    offset: 0,
                });
            let mut ir = CadIr::empty();
            ir.geometry.surfaces.push(model_surface(
                10,
                SolvedSurfaceGeometry::Nurbs(nurbs.clone()),
            ));
            ir.geometry.surfaces.push(model_surface(
                11,
                plane_geometry([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
            ));
            let mut annotations = AnnotationBuilder::new();
            let mut carriers = SourceUnitCarriers::default();
            crate::decode::with_service_context(|ctx| {
                super::transfer_nurbs_boundary_curves(
                    ctx,
                    &scan,
                    &mut ir,
                    &mut annotations,
                    losses,
                    &mut carriers,
                )
            })
            .expect("transfer nurbs boundary curves")
        };

        let mut losses = Vec::new();
        let trimmed = run(&[0.2, 0.8], &mut losses);
        assert!(trimmed.ids.is_empty());
        assert!(trimmed.endpoint_witnesses.is_empty());

        let full = run(&[0.0, 1.0], &mut losses);
        assert_eq!(full.ids.len(), 1);
        assert_eq!(full.endpoint_witnesses.len(), 1);

        let mut sampled_losses = vec![crate::decode::analytic::pcurves::sampled_path_loss(20, 11)];
        let multi = run(&[0.2, 0.5, 0.8], &mut sampled_losses);
        assert_eq!(multi.ids.len(), 1);
        assert!(multi.endpoint_witnesses.is_empty());
        assert!(sampled_losses.is_empty());
    }

    #[test]
    fn nurbs_isolines_admit_dual_nurbs_single_face_and_two_sample_analytic_cases() {
        let make_patch = |z_offset: f64, y_shift: f64| {
            NurbsSurface::from_lanes(
                cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                    2,
                    vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                    false,
                ),
                cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                    false,
                ),
                cadmpeg_ir::geometry::nurbs::NurbsSurfaceLanes::new(
                    vec![
                        vec![
                            Point3::new(0.0, 0.0, z_offset),
                            Point3::new(0.0, y_shift, z_offset + 1.0),
                        ],
                        vec![
                            Point3::new(1.0, 0.5, z_offset),
                            Point3::new(1.0, 0.5 + y_shift, z_offset + 1.0),
                        ],
                        vec![
                            Point3::new(2.0, 0.0, z_offset),
                            Point3::new(2.0, y_shift, z_offset + 1.0),
                        ],
                    ],
                    None,
                ),
                false,
            )
            .expect("quadratic NURBS patch")
        };

        // 1. Dual-NURBS agreeing isoline along v=0 on patch_a and v=0 on patch_b.
        let patch_a = make_patch(0.0, 0.0);
        let patch_b = make_patch(0.0, 0.5);
        let mut scan = crate::test_support::empty_container_scan();
        scan.surfaces.rows.push(crate::test_support::surface_row(
            10,
            crate::surface::SurfaceKind::Spline,
            1,
            0,
        ));
        scan.surfaces.rows.push(crate::test_support::surface_row(
            11,
            crate::surface::SurfaceKind::Spline,
            1,
            0,
        ));
        scan.curves.topology_rows.push(curve::CurveTopologyRow {
            id: 30,
            type_byte: 0,
            feature_id: 1,
            directions: [0x01, 0xf6],
            faces: [std::num::NonZeroU32::new(10), std::num::NonZeroU32::new(11)],
            next_edges: [30, 30],
            offset: 0,
        });
        scan.curves
            .two_chart_pcurves
            .push(curve::TwoChartPcurveSamples {
                curve_id: 30,
                faces: [10, 11],
                samples: vec![
                    [[0.0, 0.0], [0.0, 0.0]],
                    [[0.5, 0.0], [0.5, 0.0]],
                    [[1.0, 0.0], [1.0, 0.0]],
                ],
                offset: 0,
            });
        // 2. Single-face open-boundary NURBS isoline on face 10 (face1 = None).
        scan.curves.topology_rows.push(curve::CurveTopologyRow {
            id: 31,
            type_byte: 0,
            feature_id: 1,
            directions: [0x01, 0xf6],
            faces: [std::num::NonZeroU32::new(10), None],
            next_edges: [31, 0],
            offset: 10,
        });
        scan.curves
            .two_chart_pcurves
            .push(curve::TwoChartPcurveSamples {
                curve_id: 31,
                faces: [10, 0],
                samples: vec![
                    [[0.0, 1.0], [0.0, 0.0]],
                    [[0.5, 1.0], [0.0, 0.0]],
                    [[1.0, 1.0], [0.0, 0.0]],
                ],
                offset: 10,
            });
        // 3. Two-sample NURBS isoline verified against an incident plane z=0.
        scan.surfaces.rows.push(crate::test_support::surface_row(
            12,
            crate::surface::SurfaceKind::Plane,
            1,
            0,
        ));
        scan.curves.topology_rows.push(curve::CurveTopologyRow {
            id: 32,
            type_byte: 0,
            feature_id: 1,
            directions: [0x01, 0xf6],
            faces: [std::num::NonZeroU32::new(10), std::num::NonZeroU32::new(12)],
            next_edges: [32, 32],
            offset: 20,
        });
        scan.curves.pcurves.push(curve::PcurveEndpoints {
            curve_id: 32,
            faces: [std::num::NonZeroU32::new(10), std::num::NonZeroU32::new(12)],
            face_0_endpoints: [[0.0, 0.0], [1.0, 0.0]],
            face_1_endpoints: [[0.0, 0.0], [2.0, 0.0]],
            offset: 20,
        });
        let mut ir = CadIr::empty();
        ir.geometry
            .surfaces
            .push(model_surface(10, SolvedSurfaceGeometry::Nurbs(patch_a)));
        ir.geometry
            .surfaces
            .push(model_surface(11, SolvedSurfaceGeometry::Nurbs(patch_b)));
        ir.geometry.surfaces.push(model_surface(
            12,
            plane_geometry([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        ));
        let mut annotations = AnnotationBuilder::new();
        let mut losses = Vec::new();
        let mut carriers = SourceUnitCarriers::default();
        let transferred = crate::decode::with_service_context(|ctx| {
            super::transfer_nurbs_boundary_curves(
                ctx,
                &scan,
                &mut ir,
                &mut annotations,
                &mut losses,
                &mut carriers,
            )
        })
        .expect("transfer nurbs isolines");
        assert_eq!(transferred.ids.len(), 3);
    }

    #[test]
    fn a_plane_intersection_line_passes_within_the_spread_of_a_stated_endpoint() {
        let plane = |normal| {
            CarrierEquation::Plane(PlaneEquation {
                origin: [0.0; 3],
                normal,
            })
        };
        let resolved = |spread| {
            resolve_carrier_intersection_curve(
                plane([0.0, 1.0, 0.0]),
                plane([0.0, 0.0, 1.0]),
                Some([[0.0; 3], [8.0, 0.25, 0.0]]),
                spread,
                false,
            )
        };
        assert!(resolved(None).is_none());
        assert!(resolved(Some(0.249)).is_none());
        assert!(matches!(
            resolved(Some(0.25)),
            Some((CurveGeometry::Solved(SolvedCurveGeometry::Line(_)), _))
        ));
    }
}
