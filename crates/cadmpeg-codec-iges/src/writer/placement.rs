// SPDX-License-Identifier: Apache-2.0
//! Body transforms stated in the geometry that each body owns. The decoder
//! reads a Directory transformation back onto a body only from a Type 186, so
//! the writer places every other transformed body into its points, curves,
//! parameter curves and surfaces (CADIR §3.4).

use super::degrade::{face_users, named, naming, Unwritten};
use super::records::required;
use super::{
    coedge_edge, coedge_orientation, curve_reference_span, edge_carrier, edge_span, flatten_curve,
    is_decoder_free_geometry_body, reduced_constructions, rigid_placement, solved_curve,
    spline_pcurve, TopologyIndex, NAMED_CARRIERS,
};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NamedCount;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::ListedExportLoss;
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::geometry::placement::composed;
use cadmpeg_ir::geometry::placement::image::{
    curve_image, solved_surface_image, surface_image, Linear, ParameterMap, UvMap,
};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::queries::body_placement::{
    placed_records, stretch_tolerances, BodyCopies, SharedRecord,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::DirectedParameterRange;
use cadmpeg_ir::scalar::FinitePoint2;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::{IncreasingParameterInterval, ParameterInterval};
use cadmpeg_ir::topology::reversal::reverse_uses;
use cadmpeg_ir::topology::{Body, BodyKind, PcurveUse, Sense};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn placed_transform(body: &Body) -> Option<Transform> {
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
    let ir = separated.as_ref();
    let moved = placed_records(&ir.geometry, placed_transform)
        .into_iter()
        .map(|(id, (transform, body))| (id.to_owned(), (transform, body.as_str().to_owned())))
        .collect::<BTreeMap<_, _>>();
    if moved.is_empty() {
        return Ok((separated, Vec::new()));
    }
    let moved_by = |id: &str| {
        moved
            .get(id)
            .map(|(transform, body)| (*transform, body.as_str()))
    };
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
    let index = TopologyIndex::new(ir);
    let mut reduced = [BTreeSet::new(), BTreeSet::new()];
    let mut reduced_bodies = BTreeSet::new();

    let placed_range = |curve: &Curve, map: &ParameterMap, body: &str| {
        curve
            .parameter_range
            .map(|range| {
                IncreasingParameterInterval::new(map.interval(range.endpoints())).ok_or_else(|| {
                    failure(
                        curve.id.as_str(),
                        body,
                        format!("curve {} has no placed range", curve.id),
                    )
                })
            })
            .transpose()
    };
    let mut curves = Vec::new();
    let mut curve_maps = BTreeMap::<&str, (ParameterMap, &str)>::new();
    let mut pending = Vec::new();
    for (position, curve) in ir.geometry.curves.iter().enumerate() {
        let Some((transform, body)) = moved_by(curve.id.as_str()) else {
            continue;
        };
        if let CurveGeometry::Solved(SolvedCurveGeometry::Composite { segments, .. }) =
            &curve.geometry
        {
            pending.push((position, curve, segments, body));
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
        let range = placed_range(curve, &map, body)?;
        curves.push((position, Some(geometry), range));
        if let Some(construction) = construction {
            reduced[1].insert(construction);
            reduced_bodies.insert(body);
        }
        curve_maps.insert(curve.id.as_str(), (map, body));
    }
    while let Some(&(_, first, _, body)) = pending.first() {
        let before = pending.len();
        let mut waiting = Vec::new();
        for composite in pending {
            let (position, curve, segments, body) = composite;
            if segments
                .iter()
                .any(|segment| !curve_maps.contains_key(segment.curve.as_str()))
            {
                waiting.push(composite);
                continue;
            }
            let map = composite_map(ctx, &index, segments, &curve_maps).map_err(|reason| {
                failure(
                    curve.id.as_str(),
                    body,
                    format!("composite curve {} {reason}", curve.id),
                )
            })?;
            curves.push((position, None, placed_range(curve, &map, body)?));
            curve_maps.insert(curve.id.as_str(), (map, body));
        }
        if waiting.len() == before {
            return Err(failure(
                first.id.as_str(),
                body,
                format!(
                    "composite curve {} has a child that the writer does not place",
                    first.id
                ),
            ));
        }
        pending = waiting;
    }
    let mut points = Vec::new();
    for (position, point) in ir.geometry.points.iter().enumerate() {
        let Some((transform, body)) = moved_by(point.id.as_str()) else {
            continue;
        };
        let image = transform
            .apply_point(point.position().get())
            .ok_or_else(|| {
                failure(
                    point.id.as_str(),
                    body,
                    format!("point {} leaves the finite range", point.id),
                )
            })?;
        points.push((position, image));
    }
    let mut edges = Vec::new();
    for (position, edge) in ir.geometry.edges.iter().enumerate() {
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
        edges.push((position, range));
    }
    let mut use_curves = Vec::new();
    for (position, coedge) in ir.geometry.coedges.iter().enumerate() {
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
        use_curves.push((position, range));
    }

    let mut surfaces = Vec::new();
    let mut surface_maps = BTreeMap::new();
    for (position, surface) in ir.geometry.surfaces.iter().enumerate() {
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
        surfaces.push((position, geometry));
        if let Some(construction) = construction {
            reduced[0].insert(construction);
            reduced_bodies.insert(body);
        }
        surface_maps.insert(surface.id.as_str(), (map, transform, body));
    }

    let mut turned_faces = Vec::new();
    let mut reflected_loops = BTreeMap::new();
    let mut pcurve_maps = BTreeMap::<&str, (UvMap, &str)>::new();
    for (position, face) in ir.geometry.faces.iter().enumerate() {
        if !moved.contains_key(face.id.as_str()) {
            continue;
        }
        let Some(&(map, transform, body)) = surface_maps.get(face.surface.as_str()) else {
            continue;
        };
        if turns_sense(transform, map) {
            turned_faces.push(position);
        }
        for loop_ in face
            .loops
            .stated()
            .filter_map(|id| index.records.loops(id.as_str()))
        {
            if Linear::of(transform).reflects() {
                reflected_loops.insert(loop_.id.as_str(), body);
            }
            for pcurve in index.loop_pcurves(loop_).map(|pcurve| pcurve.id.as_str()) {
                if let Some((other, _)) = pcurve_maps.insert(pcurve, (map, body)) {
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
    let unstated = |use_: &PcurveUse| {
        let range = index
            .records
            .pcurves(use_.pcurve.as_str())
            .and_then(Pcurve::parameter_range)
            .ok_or_else(|| format!("uses pcurve {} with no parameter range", use_.pcurve))?;
        DirectedParameterRange::new(range.get())
            .map(Some)
            .map_err(|error| error.to_string())
    };
    let mut boundaries = Vec::new();
    for (position, loop_) in ir.geometry.loops.iter().enumerate() {
        if let Some(&body) = reflected_loops.get(loop_.id.as_str()) {
            let mut boundary = loop_.boundary.clone();
            boundary.reverse(unstated).map_err(|reason| {
                let id = loop_.id.as_str();
                failure(id, body, format!("reflected loop {id} {reason}"))
            })?;
            boundaries.push((position, boundary));
        }
    }
    let mut turned_coedges = Vec::new();
    for (position, coedge) in ir.geometry.coedges.iter().enumerate() {
        let Some(&body) = reflected_loops.get(coedge.owner_loop.as_str()) else {
            continue;
        };
        let mut uses = coedge.pcurves.clone();
        if against.contains(coedge.id.as_str()) {
            reverse_uses(&mut uses, unstated).map_err(|reason| {
                let id = coedge.id.as_str();
                failure(id, body, format!("reflected coedge {id} {reason}"))
            })?;
        }
        turned_coedges.push((position, uses));
    }
    let mut pcurves = Vec::new();
    for (position, pcurve) in ir.geometry.pcurves.iter().enumerate() {
        let Some(&(map, body)) = pcurve_maps.get(pcurve.id.as_str()) else {
            continue;
        };
        if map == UvMap::IDENTITY {
            continue;
        }
        let image = mapped_pcurve(pcurve, map).map_err(|reason| {
            failure(
                pcurve.id.as_str(),
                body,
                format!("pcurve {} {reason}", pcurve.id),
            )
        })?;
        pcurves.push((position, image));
    }
    let slanted = pcurve_maps
        .into_iter()
        .filter(|(_, (map, _))| !map.is_diagonal())
        .map(|(pcurve, _)| pcurve.to_owned())
        .collect::<BTreeSet<_>>();

    let mut placed = separated.into_owned();
    let geometry = &mut placed.geometry;
    for (position, image, range) in curves {
        let curve = &mut geometry.curves[position];
        curve.parameter_range = range;
        if let Some(image) = image {
            curve.geometry = image;
        }
    }
    for (position, image) in points {
        geometry.points[position].set_position(image);
    }
    for (position, range) in edges {
        geometry.edges[position].set_param_range(Some(range));
    }
    for (position, range) in use_curves {
        if let Some(use_curve) = &mut geometry.coedges[position].use_curve {
            use_curve.parameter_range = range;
        }
    }
    for (position, image) in surfaces {
        geometry.surfaces[position].geometry = image;
    }
    for position in turned_faces {
        let face = &mut geometry.faces[position];
        face.sense = face.sense.reversed();
    }
    for (position, boundary) in boundaries {
        geometry.loops[position].boundary = boundary;
    }
    for (position, uses) in turned_coedges {
        let coedge = &mut geometry.coedges[position];
        coedge.sense = coedge.sense.reversed();
        coedge.pcurves = uses;
    }
    for (position, image) in pcurves {
        geometry.pcurves[position] = image;
    }
    let unparametric = |use_: &mut PcurveUse| {
        if slanted.contains(use_.pcurve.as_str()) {
            use_.isoparametric = None;
        }
    };
    for loop_ in &mut geometry.loops {
        loop_.boundary.vertex_pcurves_mut().for_each(unparametric);
    }
    for coedge in &mut geometry.coedges {
        coedge.pcurves.iter_mut().for_each(unparametric);
    }
    for body in &mut geometry.bodies {
        if moved.contains_key(body.id.as_str()) {
            body.transform = None;
        }
    }

    let mut losses = ListedExportLoss::ValueUnwritable.note(
        "IGES",
        "drops the tolerance of these records, which the body transform scales out of the finite \
         range",
        stretch_tolerances(geometry, |id| moved_by(id).map(|(transform, _)| transform)),
    )
    .into_iter()
    .collect::<Vec<_>>();
    let [reduced_surfaces, reduced_curves] = &mut reduced;
    losses.extend(reduced_constructions(
        [
            ("procedural surface", &*reduced_surfaces),
            ("procedural curve", &*reduced_curves),
        ],
        &format!(
            "stated by the solved forms that the transforms of these bodies place: {}",
            NamedCount::showing(NAMED_CARRIERS).with(&reduced_bodies)
        ),
    ));
    for curve in &geometry.curves {
        if let Some(kept) = curve.geometry.procedural_construction() {
            reduced_curves.remove(kept.as_str());
        }
    }
    for surface in &geometry.surfaces {
        if let Some(kept) = surface.geometry.procedural_construction() {
            reduced_surfaces.remove(kept.as_str());
        }
    }
    geometry
        .procedural_curves
        .retain(|procedural| !reduced_curves.contains(procedural.id.as_str()));
    geometry
        .procedural_surfaces
        .retain(|procedural| !reduced_surfaces.contains(procedural.id.as_str()));
    Ok((Cow::Owned(placed), losses))
}

/// Whether a face under `transform`, whose support takes its parameters
/// through `map`, is on the other side of the placed support.
fn turns_sense(transform: Transform, map: UvMap) -> bool {
    Linear::of(transform).reflects() != (map.determinant() < 0.0)
}

/// The support of a face as [`placed_bodies`] states it: its geometry, the map
/// of its parameters, and whether the sense of the face turns.
pub(super) fn placed_support(
    surface: &Surface,
    transform: Option<Transform>,
) -> (Cow<'_, SurfaceGeometry>, UvMap, bool) {
    transform
        .and_then(|transform| {
            let (geometry, map, _) = surface_image(&surface.geometry, transform).ok()?;
            Some((Cow::Owned(geometry), map, turns_sense(transform, map)))
        })
        .unwrap_or((Cow::Borrowed(&surface.geometry), UvMap::IDENTITY, false))
}

fn against_edge_chains<'a>(
    ctx: &DecodeContext<'_>,
    index: &'a TopologyIndex<'a>,
    loops: &BTreeMap<&str, &str>,
) -> Result<BTreeSet<&'a str>, Unwritten> {
    let mut against = BTreeSet::new();
    if loops.is_empty() {
        return Ok(against);
    }
    for coedge in index.ir.geometry.coedges.iter().filter(|coedge| {
        loops.contains_key(coedge.owner_loop.as_str())
            && coedge.sense == Sense::Reversed
            && !coedge.pcurves.is_empty()
    }) {
        let orientation = named(coedge.id.as_str(), || {
            let user = || format!("coedge {}", coedge.id);
            let loop_ = required(
                |id| index.records.loops(id),
                "loop",
                &coedge.owner_loop,
                user(),
            )?;
            let face = required(|id| index.records.faces(id), "face", &loop_.face, user())?;
            let surface = required(
                |id| index.records.surfaces(id),
                "surface",
                &face.surface,
                user(),
            )?;
            let edge = coedge_edge(index, coedge)?;
            let (.., geometry) = edge_carrier(index, edge)?;
            let span = edge_span(ctx, index, index.curve_lookup(), edge, &geometry)?;
            let context = coedge_orientation(ctx, index, (face, surface), (coedge, edge), &span);
            Ok(context.orientation(&coedge.pcurves)?)
        })?;
        if orientation == Sense::Reversed {
            against.insert(coedge.id.as_str());
        }
    }
    Ok(against)
}

fn composite_map(
    ctx: &DecodeContext<'_>,
    index: &TopologyIndex<'_>,
    segments: &[cadmpeg_ir::geometry::CompositeCurveSegment],
    maps: &BTreeMap<&str, (ParameterMap, &str)>,
) -> Result<ParameterMap, String> {
    let lookup = index.curve_lookup();
    let mut breaks = vec![[0.0, 0.0]];
    for segment in segments {
        let child = index
            .records
            .curves(segment.curve.as_str())
            .ok_or_else(|| format!("references missing child {}", segment.curve))?;
        let geometry = solved_curve(child)
            .and_then(flatten_curve)
            .map_err(|error| error.to_string())?;
        let span = curve_reference_span(ctx, index.ir, lookup, &segment.curve, &geometry)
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
