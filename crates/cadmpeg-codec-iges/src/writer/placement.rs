// SPDX-License-Identifier: Apache-2.0
//! Body transforms stated in the geometry that each body owns. The decoder
//! reads a Directory transformation back onto a body only from a Type 186, so
//! the writer places every other transformed body into its points, curves,
//! parameter curves and surfaces (CADIR §3.4).

use super::degrade::{face_users, naming, Unwritten};
use super::{
    curve_reference_span, edge_span, flatten_curve, is_decoder_free_geometry_body,
    reduced_constructions, rigid_placement, solved_curve, spline_pcurve,
    topology_edge_explicit_tolerance, PcurveOrientationContext, TopologyIndex, UseDirection,
};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::value_unwritable;
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::geometry::placement::composed;
use cadmpeg_ir::geometry::placement::image::{
    curve_image, solved_surface_image, surface_image, Linear, ParameterMap, UvMap,
};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::body_placement::{
    placed_records, stretch_tolerances, BodyCopies, SharedRecord,
};
use cadmpeg_ir::topology::reversal::reverse_uses;
use cadmpeg_ir::topology::{
    Body, BodyKind, IncreasingParameterInterval, LoopBoundary, ParameterInterval, PcurveUse, Sense,
};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FinitePoint2;
use cadmpeg_ir::CadIr;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

fn placed_transform(body: &Body) -> Option<Transform> {
    let transform = body
        .transform
        .filter(|transform| *transform != Transform::identity())?;
    let kept = body.kind == BodyKind::Solid
        && !is_decoder_free_geometry_body(body)
        && rigid_placement(transform).is_some();
    (!kept).then_some(transform)
}

pub(super) fn separated_bodies<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
) -> Result<Cow<'ir, CadIr>, Unwritten> {
    let copies = BodyCopies::plan(&ir.geometry, "iges:writer", placed_transform).map_err(
        |SharedRecord { kind, id, body }| {
            naming(&id)(CodecError::NotImplemented(format!(
                "IGES writer places the transform of body {body} into its geometry, and {kind} \
                 {id} is shared with a body under another transform"
            )))
        },
    )?;
    let Some(copies) = copies else {
        return Ok(Cow::Borrowed(ir));
    };
    let mut separated = ir.clone();
    copies.make(ctx, &mut separated.geometry)?;
    Ok(Cow::Owned(separated))
}

pub(super) fn dissimilar_supports(ir: &CadIr) -> BTreeSet<String> {
    let dissimilar = placed_records(&ir.geometry, |body| {
        placed_transform(body).filter(|transform| Linear::of(*transform).similarity().is_none())
    });
    if dissimilar.is_empty() {
        return BTreeSet::new();
    }
    ir.geometry
        .surfaces
        .iter()
        .filter(|surface| {
            dissimilar.contains_key(surface.id.as_str())
                && matches!(
                    surface.geometry.solved(),
                    Some(
                        SolvedSurfaceGeometry::Cylinder(_)
                            | SolvedSurfaceGeometry::Cone(_)
                            | SolvedSurfaceGeometry::Sphere(_)
                            | SolvedSurfaceGeometry::Torus(_)
                    )
                )
        })
        .map(|surface| surface.id.as_str().to_owned())
        .collect()
}

pub(super) fn placed_bodies<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
) -> Result<(Cow<'ir, CadIr>, Vec<LossNote>), Unwritten> {
    let separated = separated_bodies(ctx, ir)?;
    if separated
        .geometry
        .bodies
        .iter()
        .all(|body| placed_transform(body).is_none())
    {
        return Ok((separated, Vec::new()));
    }
    let source = match &separated {
        Cow::Borrowed(ir) => Cow::Borrowed(*ir),
        Cow::Owned(separated) => {
            let mut source = CadIr::empty();
            source.tolerances = separated.tolerances;
            source.geometry = separated.geometry.clone();
            Cow::Owned(source)
        }
    };
    let ir = source.as_ref();
    let moved = placed_records(&ir.geometry, placed_transform);
    let mut placed = separated.into_owned();
    let moved_by = |id: &str| {
        moved
            .get(id)
            .map(|&(transform, body)| (transform, body.as_str()))
    };
    let index = TopologyIndex::new(ir);
    if let Some(body) = ir.geometry.bodies.iter().map(|body| &body.id).find(|body| {
        moved_by(body.as_str()).is_some_and(|(transform, _)| Linear::of(transform).singular())
    }) {
        return Err(naming(body.as_str())(CodecError::NotImplemented(format!(
            "IGES writer places the transform of body {body} into its geometry, and the \
             transform is singular, so the geometry has no image of its dimension"
        ))));
    }
    let failure = |record: &str, body: &str, reason: String| {
        let faces = face_users(ir, record);
        Unwritten::of(
            CodecError::NotImplemented(format!(
                "IGES writer places the transform of body {body} into its geometry, and {reason}"
            )),
            if faces.is_empty() {
                BTreeSet::from([body.to_owned()])
            } else {
                faces
            },
        )
    };
    let mut losses = Vec::new();
    let mut reduced = [BTreeSet::new(), BTreeSet::new()];

    let composite = |geometry: &CurveGeometry| {
        matches!(
            geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Composite { .. })
        )
    };
    let mut curve_maps = BTreeMap::<String, (ParameterMap, &str)>::new();
    for curve in &mut placed.geometry.curves {
        let Some((transform, body)) = moved_by(curve.id.as_str()) else {
            continue;
        };
        if composite(&curve.geometry) {
            continue;
        }
        let (geometry, map, construction) =
            curve_image(&curve.geometry, transform).map_err(|reason| {
                failure(
                    curve.id.as_str(),
                    body,
                    format!("curve {} {reason}", curve.id),
                )
            })?;
        if let Some(range) = curve.parameter_range {
            curve.parameter_range = Some(
                IncreasingParameterInterval::new(map.interval(range.endpoints())).ok_or_else(
                    || {
                        failure(
                            curve.id.as_str(),
                            body,
                            format!("curve {} has no placed range", curve.id),
                        )
                    },
                )?,
            );
        }
        curve.geometry = geometry;
        if let Some(construction) = construction {
            reduced[1].insert(construction);
        }
        curve_maps.insert(curve.id.as_str().to_owned(), (map, body));
    }
    let mut pending = placed
        .geometry
        .curves
        .iter()
        .enumerate()
        .filter(|(_, curve)| composite(&curve.geometry) && moved.contains_key(curve.id.as_str()))
        .map(|(position, _)| position)
        .collect::<Vec<_>>();
    while let Some(&first) = pending.first() {
        let mut waiting = Vec::new();
        for &position in &pending {
            let curve = &placed.geometry.curves[position];
            let body = moved[curve.id.as_str()].1.as_str();
            let CurveGeometry::Solved(SolvedCurveGeometry::Composite { segments, .. }) =
                &curve.geometry
            else {
                continue;
            };
            if segments
                .iter()
                .any(|segment| !curve_maps.contains_key(segment.curve.as_str()))
            {
                waiting.push(position);
                continue;
            }
            let map = composite_map(ctx, &index, segments, &curve_maps).map_err(|reason| {
                failure(
                    curve.id.as_str(),
                    body,
                    format!("composite curve {} {reason}", curve.id),
                )
            })?;
            let range = curve
                .parameter_range
                .map(|range| {
                    IncreasingParameterInterval::new(map.interval(range.endpoints())).ok_or_else(
                        || {
                            failure(
                                curve.id.as_str(),
                                body,
                                format!("curve {} has no placed range", curve.id),
                            )
                        },
                    )
                })
                .transpose()?;
            let id = curve.id.as_str().to_owned();
            placed.geometry.curves[position].parameter_range = range;
            curve_maps.insert(id, (map, body));
        }
        if waiting.len() == pending.len() {
            let curve = &placed.geometry.curves[first];
            let body = moved[curve.id.as_str()].1.as_str();
            return Err(failure(
                curve.id.as_str(),
                body,
                format!(
                    "composite curve {} has a child that the writer does not place",
                    curve.id
                ),
            ));
        }
        pending = waiting;
    }
    for point in &mut placed.geometry.points {
        let Some((transform, body)) = moved_by(point.id.as_str()) else {
            continue;
        };
        let position = transform
            .apply_point(point.position().get())
            .ok_or_else(|| {
                failure(
                    point.id.as_str(),
                    body,
                    format!("point {} leaves the finite range", point.id),
                )
            })?;
        point.set_position(position);
    }
    for edge in &mut placed.geometry.edges {
        let (Some(curve), Some(range)) = (edge.curve(), edge.param_range()) else {
            continue;
        };
        let Some((map, body)) = curve_maps.get(curve.as_str()) else {
            continue;
        };
        let range = ParameterInterval::new(map.interval(range.get())).map_err(|_| {
            failure(
                edge.id.as_str(),
                body,
                format!("edge {} has no placed range", edge.id),
            )
        })?;
        edge.set_param_range(Some(range));
    }
    for coedge in &mut placed.geometry.coedges {
        let Some(use_curve) = &coedge.use_curve else {
            continue;
        };
        let Some((map, body)) = curve_maps.get(use_curve.curve.as_str()) else {
            continue;
        };
        let range = ParameterInterval::new(map.interval(use_curve.parameter_range.endpoints()))
            .map_err(|_| {
                failure(
                    coedge.id.as_str(),
                    body,
                    format!("coedge {} has no placed range", coedge.id),
                )
            })?;
        if let Some(use_curve) = &mut coedge.use_curve {
            use_curve.parameter_range = range;
        }
    }

    losses.extend(value_unwritable(
        "IGES",
        "drops the tolerance of these records, which the body transform scales out of the finite \
         range",
        stretch_tolerances(&mut placed.geometry, |id| {
            moved_by(id).map(|(transform, _)| transform)
        }),
    ));

    let mut surface_maps = BTreeMap::new();
    for surface in &mut placed.geometry.surfaces {
        let Some((transform, body)) = moved_by(surface.id.as_str()) else {
            continue;
        };
        let (geometry, map, construction) =
            surface_image(&surface.geometry, transform).map_err(|reason| {
                failure(
                    surface.id.as_str(),
                    body,
                    format!("surface {} {reason}", surface.id),
                )
            })?;
        surface.geometry = geometry;
        if let Some(construction) = construction {
            reduced[0].insert(construction);
        }
        surface_maps.insert(surface.id.as_str().to_owned(), (map, transform, body));
    }
    let constructions = placed
        .geometry
        .curves
        .iter()
        .filter_map(|curve| match &curve.geometry {
            CurveGeometry::Procedural { construction, .. } => Some(construction.as_str()),
            CurveGeometry::Solved(_) => None,
        })
        .chain(
            placed
                .geometry
                .surfaces
                .iter()
                .filter_map(|surface| match &surface.geometry {
                    SurfaceGeometry::Procedural { construction, .. } => Some(construction.as_str()),
                    SurfaceGeometry::Solved(_) => None,
                }),
        )
        .map(str::to_owned)
        .collect::<BTreeSet<_>>();
    let [surfaces, curves] = &mut reduced;
    losses.extend(reduced_constructions(
        [
            ("procedural surface", &*surfaces),
            ("procedural curve", &*curves),
        ],
        "stated by the solved forms that the transforms of their bodies place",
    ));
    surfaces.retain(|construction| !constructions.contains(construction));
    curves.retain(|construction| !constructions.contains(construction));
    placed
        .geometry
        .procedural_curves
        .retain(|procedural| !curves.contains(procedural.id.as_str()));
    placed
        .geometry
        .procedural_surfaces
        .retain(|procedural| !surfaces.contains(procedural.id.as_str()));

    let mut reflected_loops = BTreeMap::new();
    let mut pcurve_maps = BTreeMap::<String, (UvMap, &str)>::new();
    for face in &mut placed.geometry.faces {
        if !moved.contains_key(face.id.as_str()) {
            continue;
        }
        let Some(&(map, transform, body)) = surface_maps.get(face.surface.as_str()) else {
            continue;
        };
        let reflected = Linear::of(transform).reflects();
        if reflected != (map.determinant() < 0.0) {
            face.sense = face.sense.reversed();
        }
        for loop_ in face
            .loops
            .stated()
            .filter_map(|id| index.loops.get(id.as_str()).copied())
        {
            if reflected {
                reflected_loops.insert(loop_.id.as_str(), body);
            }
            for pcurve in loop_pcurves(&index, loop_) {
                if let Some((other, _)) = pcurve_maps.insert(pcurve.to_owned(), (map, body)) {
                    if other != map {
                        return Err(failure(
                            pcurve,
                            body,
                            format!("pcurve {pcurve} has two placed images"),
                        ));
                    }
                }
            }
        }
    }
    let against = against_edge_chains(ctx, &index, &reflected_loops)?;
    let unparametric = |use_: &mut PcurveUse| {
        if pcurve_maps
            .get(use_.pcurve.as_str())
            .is_some_and(|(map, _)| !map.is_diagonal())
        {
            use_.isoparametric = None;
        }
    };
    let unstated = |use_: &PcurveUse| {
        let range = index
            .pcurves
            .get(use_.pcurve.as_str())
            .copied()
            .and_then(Pcurve::parameter_range)
            .ok_or_else(|| format!("uses pcurve {} with no parameter range", use_.pcurve))?;
        DirectedParameterRange::new(range.get())
            .map(Some)
            .map_err(|error| error.to_string())
    };
    for loop_ in &mut placed.geometry.loops {
        loop_.boundary.vertex_pcurves_mut().for_each(unparametric);
        if let Some(&body) = reflected_loops.get(loop_.id.as_str()) {
            loop_.boundary.reverse(unstated).map_err(|reason| {
                let id = loop_.id.as_str();
                failure(id, body, format!("reflected loop {id} {reason}"))
            })?;
        }
    }
    for coedge in &mut placed.geometry.coedges {
        coedge.pcurves.iter_mut().for_each(unparametric);
        let Some(&body) = reflected_loops.get(coedge.owner_loop.as_str()) else {
            continue;
        };
        coedge.sense = coedge.sense.reversed();
        if against.contains(coedge.id.as_str()) {
            reverse_uses(&mut coedge.pcurves, unstated).map_err(|reason| {
                let id = coedge.id.as_str();
                failure(id, body, format!("reflected coedge {id} {reason}"))
            })?;
        }
    }
    for pcurve in &mut placed.geometry.pcurves {
        let Some(&(map, body)) = pcurve_maps.get(pcurve.id.as_str()) else {
            continue;
        };
        if map == UvMap::IDENTITY {
            continue;
        }
        *pcurve = mapped_pcurve(pcurve, map).map_err(|reason| {
            failure(
                pcurve.id.as_str(),
                body,
                format!("pcurve {} {reason}", pcurve.id),
            )
        })?;
    }
    for body in &mut placed.geometry.bodies {
        if moved.contains_key(body.id.as_str()) {
            body.transform = None;
        }
    }
    Ok((Cow::Owned(placed), losses))
}

fn loop_pcurves<'ir>(
    index: &TopologyIndex<'ir>,
    loop_: &'ir cadmpeg_ir::topology::Loop,
) -> Vec<&'ir str> {
    match &loop_.boundary {
        LoopBoundary::Vertex { pcurves, .. } => {
            pcurves.iter().map(|use_| use_.pcurve.as_str()).collect()
        }
        LoopBoundary::Ring(ring) => ring
            .coedges()
            .iter()
            .filter_map(|id| index.coedges.get(id.as_str()).copied())
            .flat_map(|coedge| coedge.pcurves.iter())
            .chain(
                ring.vertex_uses()
                    .iter()
                    .flat_map(|use_| use_.pcurves.iter()),
            )
            .map(|use_| use_.pcurve.as_str())
            .collect(),
    }
}

fn against_edge_chains<'a>(
    ctx: &DecodeContext<'_>,
    index: &'a TopologyIndex<'a>,
    loops: &BTreeMap<&str, &str>,
) -> Result<BTreeSet<String>, Unwritten> {
    let mut against = BTreeSet::new();
    if loops.is_empty() {
        return Ok(against);
    }
    for coedge in index.ir.geometry.coedges.iter().filter(|coedge| {
        loops.contains_key(coedge.owner_loop.as_str())
            && coedge.sense == Sense::Reversed
            && !coedge.pcurves.is_empty()
    }) {
        let missing = || {
            naming(coedge.id.as_str())(CodecError::malformed(format_args!(
                "IGES reflected coedge {} references a missing record",
                coedge.id
            )))
        };
        let surface = index
            .loops
            .get(coedge.owner_loop.as_str())
            .and_then(|loop_| index.faces.get(loop_.face.as_str()))
            .and_then(|face| index.surfaces.get(face.surface.as_str()))
            .copied()
            .ok_or_else(missing)?;
        let edge = index
            .edges
            .get(coedge.edge.as_str())
            .copied()
            .ok_or_else(missing)?;
        let curve = edge
            .curve()
            .and_then(|curve| index.curves.get(curve.as_str()))
            .copied()
            .ok_or_else(missing)?;
        let orientation = solved_curve(curve)
            .and_then(flatten_curve)
            .and_then(|geometry| edge_span(ctx, index, edge, &geometry))
            .and_then(|span| {
                PcurveOrientationContext {
                    ctx,
                    index,
                    surface: &surface.geometry,
                    natural_start: span.start,
                    natural_end: span.end,
                    direction: UseDirection::traversed(coedge.sense),
                    tolerance: topology_edge_explicit_tolerance(index, edge),
                    owner: coedge.id.as_str(),
                    coedge: Some(coedge),
                }
                .orientation(&coedge.pcurves)
            })
            .map_err(naming(coedge.id.as_str()))?;
        if orientation == Sense::Reversed {
            against.insert(coedge.id.as_str().to_owned());
        }
    }
    Ok(against)
}

fn composite_map(
    ctx: &DecodeContext<'_>,
    index: &TopologyIndex<'_>,
    segments: &[cadmpeg_ir::geometry::CompositeCurveSegment],
    maps: &BTreeMap<String, (ParameterMap, &str)>,
) -> Result<ParameterMap, String> {
    let mut breaks = vec![[0.0, 0.0]];
    for segment in segments {
        let child = index
            .curves
            .get(segment.curve.as_str())
            .copied()
            .ok_or_else(|| format!("references missing child {}", segment.curve))?;
        let geometry = solved_curve(child)
            .and_then(flatten_curve)
            .map_err(|error| error.to_string())?;
        let span = curve_reference_span(ctx, index.ir, &segment.curve, &geometry)
            .map_err(|error| error.to_string())?;
        let [start, end] = span.range.finite_components().map(FiniteReal::get);
        let (map, _) = maps
            .get(segment.curve.as_str())
            .ok_or_else(|| format!("has unplaced child {}", segment.curve))?;
        let [placed_start, placed_end] = map.interval([start, end]);
        let [source, target] = breaks.last().copied().unwrap_or([0.0, 0.0]);
        breaks.push([
            source + (end - start),
            target + (placed_end - placed_start).abs(),
        ]);
    }
    Ok(ParameterMap::Piecewise(breaks))
}

pub(super) fn resolve_placed_surfaces(ir: &CadIr) -> Cow<'_, CadIr> {
    let resolved = ir
        .geometry
        .surfaces
        .iter()
        .enumerate()
        .filter_map(|(index, surface)| match &surface.geometry {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Transformed(placed))
            | SurfaceGeometry::Procedural {
                cache: Some(SolvedSurfaceGeometry::Transformed(placed)),
                ..
            } => restated_placed_surface(placed.basis(), *placed.transform())
                .ok()
                .map(|solved| (index, solved)),
            _ => None,
        })
        .collect::<Vec<_>>();
    if resolved.is_empty() {
        return Cow::Borrowed(ir);
    }
    let mut owned = ir.clone();
    for (index, solved) in resolved {
        match &mut owned.geometry.surfaces[index].geometry {
            SurfaceGeometry::Procedural { cache, .. } => *cache = Some(solved),
            SurfaceGeometry::Solved(geometry) => *geometry = solved,
        }
    }
    Cow::Owned(owned)
}

pub(super) fn restated_placed_surface(
    basis: &SolvedSurfaceGeometry,
    transform: Transform,
) -> Result<SolvedSurfaceGeometry, &'static str> {
    let composed = composed(std::iter::once(&transform).chain(basis.placements()))
        .ok_or("is under a placement that composes to a non-finite transform")?;
    if Linear::of(composed).singular() {
        return Err("is under a singular transform");
    }
    match solved_surface_image(basis.unplaced(), composed) {
        Ok((solved, map)) if map == UvMap::IDENTITY => Ok(solved),
        _ => Err("is under a placement that changes the parameters of its basis"),
    }
}

fn mapped_pcurve(pcurve: &Pcurve, map: UvMap) -> Result<Pcurve, String> {
    if pcurve.uv_offset().is_some() {
        return Err("states a support chart offset".to_owned());
    }
    let range = pcurve
        .parameter_range()
        .ok_or("states no parameter range")?;
    let mut nurbs = spline_pcurve(pcurve, range)
        .map_err(|error| error.to_string())?
        .into_owned();
    nurbs.try_map_control_points_in_place(|point| {
        FinitePoint2::new(map.apply(point.get()))
            .ok_or_else(|| "has a non-finite placed control point".to_owned())
    })?;
    Ok(Pcurve {
        id: pcurve.id.clone(),
        geometry: PcurveGeometry::Nurbs { nurbs },
        metadata: PcurveMetadata::general(None, Some(range), None),
    })
}

#[cfg(test)]
mod tests;
