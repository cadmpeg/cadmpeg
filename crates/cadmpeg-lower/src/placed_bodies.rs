// SPDX-License-Identifier: Apache-2.0
//! Bodies whose placement a writer states in their geometry.
//!
//! A format whose placement holds no scale, no reflection or no shear gets the
//! image of the body without a placement. A mesh of a body lies in the
//! coordinates of the definition that owns the body (CADIR §8), so it stays as
//! it is.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::geometry::pcurve::{
    LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata, PlacedPcurve,
};
use cadmpeg_ir::geometry::placement::image::{
    curve_image, surface_image, Linear, ParameterMap, UvMap,
};
use cadmpeg_ir::geometry::placement::placed_pcurve;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    CompositeCurveSegments, CurveGeometry, ProceduralSurface, RecordBounds, SolvedCurveGeometry,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::math::{Point2, Vector3};
use cadmpeg_ir::queries::body_placement::{stretch_tolerances, BodyCopies};
use cadmpeg_ir::queries::body_reach::{composite_cycles, BodyIndex, UsedRecord};
use cadmpeg_ir::queries::carrier_use::{drop_unused_carriers, reach_bodies, Carrier};
use cadmpeg_ir::scalar::DirectedParameterRange;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::{
    DirectionAboveEpsilon, FinitePoint3, FiniteVector, FiniteVector3, UnitVector3,
};
use cadmpeg_ir::scalar::{IncreasingParameterInterval, ParameterInterval};
use cadmpeg_ir::topology::owners::loops_from_faces;
use cadmpeg_ir::topology::reversal::reverse_uses;
use cadmpeg_ir::topology::{PcurveUse, Sense};
use cadmpeg_ir::transform::{Transform, Transform2};
use cadmpeg_ir::CadIr;

use crate::solved_form_pcurves::{redrawn_pcurves, ReboundOwner, RedrawnPcurves};

/// A document of which some bodies are replaced by their images.
pub struct PlacedBodies<'ir> {
    /// The document. A body with an image has no placement.
    pub document: Cow<'ir, CadIr>,
    /// The bodies without an exact image, which keep their placement, each
    /// with the reason.
    pub kept: Vec<(BodyId, String)>,
    /// The records that lost their tolerance, because its image leaves the
    /// finite range.
    pub untoleranced: Vec<String>,
    /// The constructions that were reduced to the image of their solved form.
    pub reduced: BTreeSet<String>,
}

/// `ir` with each body of `placements` replaced by its image under the
/// transform. `writer` starts the identities of the copies that bodies under
/// different placements need of a shared record.
///
/// # Errors
///
/// Returns the refusals of the reference walk and of the evaluation, and
/// refuses an interval whose image is not finite.
pub fn placed_bodies<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
    writer: &str,
    mut placements: BTreeMap<BodyId, Transform>,
) -> Result<PlacedBodies<'ir>, CodecError> {
    let mut kept = Vec::new();
    let unchanged = |kept| PlacedBodies {
        document: Cow::Borrowed(ir),
        kept,
        untoleranced: Vec::new(),
        reduced: BTreeSet::new(),
    };
    let copies = loop {
        if placements.is_empty() {
            return Ok(unchanged(kept));
        }
        match BodyCopies::plan(&ir.geometry, writer, |body| {
            placements.get(&body.id).copied()
        }) {
            Ok(copies) => break copies,
            Err(shared) => {
                let reason = format!(
                    "it shares {} '{}' with a body under another placement",
                    shared.kind, shared.id
                );
                let users = users_of(&ir.geometry, &shared.id);
                let before = placements.len();
                for body in users {
                    if placements.remove(&body).is_some() {
                        kept.push((body, reason.clone()));
                    }
                }
                if placements.len() == before {
                    return Err(CodecError::NotImplemented(format!(
                        "no body is found that shares {} '{}'",
                        shared.kind, shared.id
                    )));
                }
            }
        }
    };
    let mut placed = ir.clone();
    if let Some(copies) = copies {
        copies.make(ctx, &mut placed.geometry)?;
    }

    let mut images = BTreeMap::new();
    let redrawn = drawn_on_solved_forms(ctx, &placed, &placements)?;
    {
        let records = Records::new(&placed, &redrawn);
        let bodies: Vec<_> = placed
            .geometry
            .bodies
            .iter()
            .filter_map(|body| Some((&body.id, *placements.get(&body.id)?)))
            .collect();
        for (body, transform) in bodies {
            match records.image(body, transform) {
                Ok(image) => {
                    images.insert(body.clone(), image);
                }
                Err(reason) => kept.push((body.clone(), reason)),
            }
        }
        // Reject bodies whose procedural-construction carriers collide under
        // different transforms (variant bodies already hold cloned carriers).
        let mut seen_carriers: HashMap<String, (BodyId, Transform)> = HashMap::new();
        let mut conflicting = BTreeSet::new();
        for (body, image) in &images {
            let transform = placements[body];
            let ids = image
                .curves
                .keys()
                .chain(image.surfaces.keys())
                .chain(image.procedural_surfaces.keys());
            for id in ids {
                match seen_carriers.get(id) {
                    Some((other, other_t)) if *other != *body && *other_t != transform => {
                        conflicting.insert((body.clone(), id.clone()));
                    }
                    None => {
                        seen_carriers.insert(id.clone(), (body.clone(), transform));
                    }
                    _ => {}
                }
            }
        }
        for (body, carrier) in conflicting {
            if images.remove(&body).is_some() {
                let reason =
                    format!("it shares carrier '{carrier}' with a body under another placement");
                kept.push((body, reason));
            }
        }
        for (body, carrier) in records.named_by_other_bodies(ctx, &images)? {
            images.remove(&body);
            let reason = format!("the construction of another body names '{carrier}'");
            kept.push((body, reason));
        }
    }
    if images.is_empty() {
        return Ok(unchanged(kept));
    }
    let image = images.into_values().fold(Image::default(), Image::with);
    let (untoleranced, reduced) = image.apply(ctx, &mut placed)?;
    Ok(PlacedBodies {
        document: Cow::Owned(placed),
        kept,
        untoleranced,
        reduced,
    })
}

/// The parameter-space curves of the bodies of `placements`, drawn in the
/// parameters of the solved forms that have the images of their surfaces.
fn drawn_on_solved_forms(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    placements: &BTreeMap<BodyId, Transform>,
) -> Result<RedrawnPcurves, CodecError> {
    let index = BodyIndex::new(&ir.geometry);
    let used: HashSet<&str> = placements
        .keys()
        .flat_map(|body| index.reach(UsedRecord::Body(body)))
        .collect();
    redrawn_pcurves(EvaluationAdmission::Write(ctx), ir, |surface, _| {
        used.contains(surface.id.as_str())
    })
    .map_err(CodecError::from)
}

fn users_of(geometry: &Topology, record: &str) -> Vec<BodyId> {
    let index = BodyIndex::new(geometry);
    geometry
        .bodies
        .iter()
        .filter(|body| index.reach(UsedRecord::Body(&body.id)).contains(record))
        .map(|body| body.id.clone())
        .collect()
}

fn composite_segments(geometry: &CurveGeometry) -> Option<&CompositeCurveSegments> {
    match geometry {
        CurveGeometry::Solved(SolvedCurveGeometry::Composite { segments, .. }) => Some(segments),
        _ => None,
    }
}

struct Records<'a> {
    ir: &'a CadIr,
    index: BodyIndex<'a>,
    curves: BTreeMap<&'a str, &'a CurveGeometry>,
    /// The composite curves whose segments lead back to them.
    looped: BTreeSet<&'a str>,
    surfaces: BTreeMap<&'a str, &'a SurfaceGeometry>,
    procedural_surfaces: BTreeMap<&'a str, &'a ProceduralSurface>,
    /// Each parameter-space curve, `None` where the solved form of its surface
    /// has none.
    pcurves: HashMap<&'a str, Option<&'a Pcurve>>,
    rebound: HashMap<(ReboundOwner, usize, &'a str), &'a cadmpeg_ir::ids::PcurveId>,
    removed: HashSet<(ReboundOwner, usize, &'a str)>,
}

impl<'a> Records<'a> {
    fn new(ir: &'a CadIr, redrawn: &'a RedrawnPcurves) -> Self {
        let geometry = &ir.geometry;
        Self {
            ir,
            index: BodyIndex::new(geometry),
            curves: (geometry.curves.iter())
                .map(|curve| (curve.id.as_str(), &curve.geometry))
                .collect(),
            looped: (composite_cycles(&geometry.curves).into_iter())
                .flatten()
                .collect(),
            surfaces: (geometry.surfaces.iter())
                .map(|surface| (surface.id.as_str(), &surface.geometry))
                .collect(),
            procedural_surfaces: (geometry.procedural_surfaces.iter())
                .map(|surface| (surface.id.as_str(), surface))
                .collect(),
            pcurves: (geometry.pcurves.iter())
                .chain(&redrawn.curves)
                .map(|pcurve| (pcurve.id.as_str(), Some(pcurve)))
                .chain(redrawn.undrawn.iter().map(|id| (id.as_str(), None)))
                .collect(),
            rebound: redrawn
                .rebound
                .iter()
                .map(|r| ((r.owner.clone(), r.index, r.from.as_str()), &r.to))
                .collect(),
            removed: redrawn
                .removed_uses
                .iter()
                .map(|(owner, index, from)| (owner.clone(), *index, from.as_str()))
                .collect(),
        }
    }

    fn resolve_use<'s>(
        &self,
        image: &mut Image,
        owner: impl FnOnce() -> ReboundOwner,
        index: usize,
        use_: &'s PcurveUse,
    ) -> Result<&'s str, String>
    where
        'a: 's,
    {
        if self.rebound.is_empty() && self.removed.is_empty() {
            return Ok(use_.pcurve.as_str());
        }
        let owner = owner();
        let from = use_.pcurve.as_str();
        if self.removed.contains(&(owner.clone(), index, from)) {
            return Err(format!(
                "pcurve '{from}' has no image in the parameters of its surface"
            ));
        }
        if let Some(&to) = self.rebound.get(&(owner.clone(), index, from)) {
            image
                .rebound
                .insert((owner, index, from.to_owned()), to.clone());
            if let Some(Some(pcurve)) = self.pcurves.get(to.as_str()) {
                image
                    .rebound_pcurves
                    .entry(to.as_str().to_owned())
                    .or_insert_with(|| (*pcurve).clone());
            }
            return Ok(to.as_str());
        }
        Ok(from)
    }

    /// Place a single curve into `image`, returning its affine parameter scale.
    /// Already-placed curves are reused so construction-only directrices are
    /// never transformed twice.
    fn place_curve(
        &self,
        image: &mut Image,
        id: &str,
        transform: Transform,
    ) -> Result<f64, String> {
        if let Some((_, scale)) = image.curves.get(id) {
            return Ok(*scale);
        }
        let geometry = self
            .curves
            .get(id)
            .ok_or_else(|| format!("curve '{id}' is not in the document"))?;
        // The walk of the segments below would not end.
        if self.looped.contains(id) {
            return Err(format!("composite curve '{id}' leads back to itself"));
        }
        if let Some(segments) = composite_segments(geometry) {
            let mut scale = None;
            for segment in segments {
                let piece_scale = self.place_curve(image, segment.curve.as_str(), transform)?;
                match scale {
                    None => scale = Some(piece_scale),
                    Some(known) if known != piece_scale => {
                        return Err(format!(
                            "the pieces of composite curve '{id}' scale their parameters differently"
                        ));
                    }
                    Some(_) => {}
                }
            }
            let scale = scale.unwrap_or(1.0);
            image.curves.insert(id.to_owned(), (None, scale));
            image.transforms.entry(id.to_owned()).or_insert(transform);
            return Ok(scale);
        }
        let (placed_geometry, map, construction) =
            curve_image(geometry, transform).map_err(|reason| format!("curve '{id}' {reason}"))?;
        let ParameterMap::Affine { scale, shift } = map else {
            return Err(format!("curve '{id}' has no linear map of its parameter"));
        };
        if shift != 0.0 {
            return Err(format!("curve '{id}' moves the start of its parameter"));
        }
        image.released.extend(construction);
        image
            .curves
            .insert(id.to_owned(), (Some(placed_geometry), scale));
        image.transforms.entry(id.to_owned()).or_insert(transform);
        Ok(scale)
    }

    /// Place a single surface into `image`, placing its procedural construction
    /// directly when it carries no solved form and its construction has an
    /// exact image under `transform`.
    fn place_surface(
        &self,
        image: &mut Image,
        id: &str,
        transform: Transform,
        charts: &mut HashMap<String, UvMap>,
        visiting: &mut HashSet<String>,
    ) -> Result<UvMap, String> {
        if let Some(chart) = charts.get(id) {
            return Ok(*chart);
        }
        let geometry = self
            .surfaces
            .get(id)
            .ok_or_else(|| format!("surface '{id}' is not in the document"))?;
        match surface_image(geometry, transform) {
            Ok((placed_geometry, map, construction)) => {
                image.released.extend(construction);
                image.surfaces.insert(id.to_owned(), placed_geometry);
                image.transforms.entry(id.to_owned()).or_insert(transform);
                charts.insert(id.to_owned(), map);
                Ok(map)
            }
            Err(reason) => {
                let SurfaceGeometry::Procedural {
                    construction,
                    cache: None,
                } = geometry
                else {
                    return Err(format!("surface '{id}' {reason}"));
                };
                if !visiting.insert(id.to_owned()) {
                    return Err(format!("surface '{id}' has a cyclic construction"));
                }
                let result = self.place_procedural_surface(
                    image,
                    id,
                    construction.as_str(),
                    transform,
                    charts,
                    visiting,
                );
                visiting.remove(id);
                let map = result?;
                image.transforms.entry(id.to_owned()).or_insert(transform);
                charts.insert(id.to_owned(), map);
                Ok(map)
            }
        }
    }

    fn place_procedural_surface(
        &self,
        image: &mut Image,
        surface_id: &str,
        construction_id: &str,
        transform: Transform,
        charts: &mut HashMap<String, UvMap>,
        visiting: &mut HashSet<String>,
    ) -> Result<UvMap, String> {
        let proc_surf = self
            .procedural_surfaces
            .get(construction_id)
            .copied()
            .ok_or_else(|| {
                format!(
                    "surface '{surface_id}' names missing procedural construction '{construction_id}'"
                )
            })?;
        let linear = Linear::of(transform);
        let reflected = linear.reflects();
        let scale_factor = linear.similarity().ok_or_else(|| {
            format!("surface '{surface_id}' is under a transform that is not a similarity")
        })?;
        let placed_axis = |axis: UnitVector3| -> Result<UnitVector3, String> {
            let raw = linear.apply(*axis.as_raw());
            let oriented = if reflected {
                Vector3::new(-raw.x, -raw.y, -raw.z)
            } else {
                raw
            };
            UnitVector3::normalized(oriented)
                .ok_or_else(|| format!("surface '{surface_id}' has a degenerate placed axis"))
        };
        let scale_bounds = |bounds: Option<RecordBounds>, su: f64, sv: f64| {
            bounds.and_then(|bounds| {
                let [u0, v0, u1, v1] = bounds.get();
                RecordBounds::try_new([
                    u0.map(|v| v * su),
                    v0.map(|v| v * sv),
                    u1.map(|v| v * su),
                    v1.map(|v| v * sv),
                ])
                .ok()
            })
        };
        let (new_def, new_bounds, chart) = match proc_surf.definition() {
            ProceduralSurfaceDefinition::LinearSweep(payload) => {
                let d_scale = self.place_curve(image, payload.directrix().as_str(), transform)?;
                let raw_dir = linear.apply(payload.direction().finite().get());
                let dir = DirectionAboveEpsilon::new(raw_dir).ok_or_else(|| {
                    format!("surface '{surface_id}' has a degenerate placed sweep direction")
                })?;
                let mut updated = payload.clone();
                updated.set_direction(dir);
                let bounds = if d_scale == 1.0 {
                    proc_surf.record_bounds()
                } else {
                    scale_bounds(proc_surf.record_bounds(), d_scale, 1.0)
                };
                (
                    ProceduralSurfaceDefinition::LinearSweep(updated),
                    bounds,
                    UvMap::scaled(d_scale, 1.0),
                )
            }
            ProceduralSurfaceDefinition::Extrusion(payload) => {
                let d_scale = self.place_curve(image, payload.directrix().as_str(), transform)?;
                let raw_dir = linear.apply(payload.direction().get());
                let dir = FiniteVector3::new(raw_dir).ok_or_else(|| {
                    format!("surface '{surface_id}' has a non-finite placed extrusion direction")
                })?;
                let mut updated = payload.clone();
                updated.set_direction(dir);
                if let Some(pos) = updated.native_position() {
                    let placed_pos = transform.apply_point(pos.get()).ok_or_else(|| {
                        format!("surface '{surface_id}' has a non-finite placed extrusion position")
                    })?;
                    updated.set_native_position(Some(placed_pos));
                }
                let (u_scale, bounds) = if d_scale == 1.0 {
                    (1.0, proc_surf.record_bounds())
                } else if let Some(pi) = updated.parameter_interval() {
                    let scaled =
                        IncreasingParameterInterval::new(pi.endpoints().map(|end| end * d_scale))
                            .ok_or_else(|| {
                            format!(
                                "surface '{surface_id}' has a non-finite placed extrusion interval"
                            )
                        })?;
                    updated.set_parameter_interval(Some(scaled));
                    if proc_surf.directrix_carrier_interval().is_some() {
                        (1.0, proc_surf.record_bounds())
                    } else {
                        (d_scale, proc_surf.record_bounds())
                    }
                } else {
                    (d_scale, proc_surf.record_bounds())
                };
                (
                    ProceduralSurfaceDefinition::Extrusion(updated),
                    bounds,
                    UvMap::scaled(u_scale, 1.0),
                )
            }
            ProceduralSurfaceDefinition::AxisRevolution(payload) => {
                let d_scale = self.place_curve(image, payload.directrix().as_str(), transform)?;
                let origin = transform
                    .apply_point(payload.axis_origin().get())
                    .ok_or_else(|| {
                        format!("surface '{surface_id}' has a non-finite placed revolution origin")
                    })?;
                let axis = placed_axis(payload.axis_direction())?;
                let mut updated = payload.clone();
                updated.set_axis_origin(origin);
                updated.set_axis_direction(axis);
                let bounds = if d_scale == 1.0 {
                    proc_surf.record_bounds()
                } else {
                    scale_bounds(proc_surf.record_bounds(), 1.0, d_scale)
                };
                (
                    ProceduralSurfaceDefinition::AxisRevolution(updated),
                    bounds,
                    UvMap::scaled(1.0, d_scale),
                )
            }
            ProceduralSurfaceDefinition::Revolution(payload) => {
                let d_scale = self.place_curve(image, payload.directrix().as_str(), transform)?;
                let origin = transform
                    .apply_point(payload.axis_origin().get())
                    .ok_or_else(|| {
                        format!("surface '{surface_id}' has a non-finite placed revolution origin")
                    })?;
                let axis = placed_axis(payload.axis_direction())?;
                let mut updated = payload.clone();
                updated.set_axis_origin(origin);
                updated.set_axis_direction(axis);
                let d_param_scale = if d_scale == 1.0 {
                    1.0
                } else if let Some(pi) = updated.parameter_interval() {
                    let scaled =
                        IncreasingParameterInterval::new(pi.endpoints().map(|end| end * d_scale))
                            .ok_or_else(|| {
                            format!(
                            "surface '{surface_id}' has a non-finite placed revolution interval"
                        )
                        })?;
                    updated.set_parameter_interval(Some(scaled));
                    if proc_surf.directrix_carrier_interval().is_some() {
                        1.0
                    } else {
                        d_scale
                    }
                } else {
                    d_scale
                };
                let chart = if *updated.transposed() {
                    UvMap::scaled(1.0, d_param_scale)
                } else {
                    UvMap::scaled(d_param_scale, 1.0)
                };
                (
                    ProceduralSurfaceDefinition::Revolution(updated),
                    proc_surf.record_bounds(),
                    chart,
                )
            }
            ProceduralSurfaceDefinition::Offset(payload) => {
                let support_chart = self.place_surface(
                    image,
                    payload.support().as_str(),
                    transform,
                    charts,
                    visiting,
                )?;
                let flip = reflected != (support_chart.determinant() < 0.0);
                let raw_dist = payload.distance().get() * scale_factor;
                let dist =
                    FiniteReal::new(if flip { -raw_dist } else { raw_dist }).ok_or_else(|| {
                        format!("surface '{surface_id}' has a non-finite placed offset distance")
                    })?;
                let mut updated = payload.clone();
                updated.set_distance(dist);
                (
                    ProceduralSurfaceDefinition::Offset(updated),
                    proc_surf.record_bounds(),
                    support_chart,
                )
            }
            ProceduralSurfaceDefinition::ParallelOffset(payload) => {
                let support_chart = self.place_surface(
                    image,
                    payload.support().as_str(),
                    transform,
                    charts,
                    visiting,
                )?;
                let flip = reflected != (support_chart.determinant() < 0.0);
                let raw_dist = payload.distance().get() * scale_factor;
                let dist =
                    FiniteReal::new(if flip { -raw_dist } else { raw_dist }).ok_or_else(|| {
                        format!("surface '{surface_id}' has a non-finite placed offset distance")
                    })?;
                let mut updated = payload.clone();
                updated.set_distance(dist);
                (
                    ProceduralSurfaceDefinition::ParallelOffset(updated),
                    proc_surf.record_bounds(),
                    support_chart,
                )
            }
            ProceduralSurfaceDefinition::Subset(payload) => {
                let support_chart = self.place_surface(
                    image,
                    payload.support().as_str(),
                    transform,
                    charts,
                    visiting,
                )?;
                let Some([su, sv]) = support_chart.diagonal_scales() else {
                    return Err(format!(
                        "surface '{surface_id}' is a subset over a non-diagonal parameter map"
                    ));
                };
                let scale_range = |range: DirectedParameterRange, factor: f64| {
                    let [a, b] = range.endpoints();
                    DirectedParameterRange::new([a * factor, b * factor]).map_err(|_| {
                        format!("surface '{surface_id}' has a degenerate placed subset range")
                    })
                };
                let [u_range, v_range] = payload.parameter_ranges();
                let new_u = scale_range(u_range, su)?;
                let new_v = scale_range(v_range, sv)?;
                let old_u_agrees = payload
                    .u_sense()
                    .unwrap_or(u_range.endpoints()[1] >= u_range.endpoints()[0]);
                let old_v_agrees = payload
                    .v_sense()
                    .unwrap_or(v_range.endpoints()[1] >= v_range.endpoints()[0]);
                let new_u_sense = (su < 0.0).then_some(!old_u_agrees).or(*payload.u_sense());
                let new_v_sense = (sv < 0.0).then_some(!old_v_agrees).or(*payload.v_sense());
                let updated =
                    cadmpeg_ir::geometry::surface_payloads::SubsetSurfaceConstruction::from_parts(
                        payload.support().clone(),
                        [new_u, new_v],
                        new_u_sense,
                        new_v_sense,
                        payload.legacy_cache(),
                    );
                (
                    ProceduralSurfaceDefinition::Subset(updated),
                    proc_surf.record_bounds(),
                    UvMap::scaled(su.abs(), sv.abs()),
                )
            }
            _ => {
                return Err(format!(
                    "surface '{surface_id}' is a procedural carrier with no solved form"
                ));
            }
        };
        image.procedural_surfaces.insert(
            construction_id.to_owned(),
            ProceduralSurface::new(proc_surf.id.clone(), new_def, new_bounds),
        );
        Ok(chart)
    }

    /// The image of every record that `body` uses, or what has none.
    fn image(&self, body: &'a BodyId, transform: Transform) -> Result<Image, String> {
        let used = self.index.reach(UsedRecord::Body(body));
        let geometry = &self.ir.geometry;
        let reflected = Linear::of(transform).reflects();
        let mut image = Image {
            bodies: HashSet::from([body.as_str().to_owned()]),
            transforms: used
                .iter()
                .map(|id| ((*id).to_owned(), transform))
                .collect(),
            ..Image::default()
        };
        if let Some(subd) = (geometry.subds.iter()).find(|subd| used.contains(subd.id.as_str())) {
            return Err(format!("it holds the subdivision surface '{}'", subd.id));
        }
        for point in &geometry.points {
            if used.contains(point.id.as_str()) {
                let position = transform
                    .apply_point(point.position().get())
                    .ok_or_else(|| format!("point '{}' leaves the finite range", point.id))?;
                image.points.insert(point.id.as_str().to_owned(), position);
            }
        }
        let (mut composites, curves): (Vec<_>, Vec<_>) = (self.curves.iter())
            .filter(|(id, _)| used.contains(*id))
            .partition(|(_, geometry)| composite_segments(geometry).is_some());
        for (id, geometry) in curves {
            let (geometry, map, construction) = curve_image(geometry, transform)
                .map_err(|reason| format!("curve '{id}' {reason}"))?;
            let ParameterMap::Affine { scale, shift } = map else {
                return Err(format!("curve '{id}' has no linear map of its parameter"));
            };
            if shift != 0.0 {
                return Err(format!("curve '{id}' moves the start of its parameter"));
            }
            image.released.extend(construction);
            image
                .curves
                .insert((*id).to_owned(), (Some(geometry), scale));
        }
        while !composites.is_empty() {
            let waiting = composites.len();
            let mut unread = Vec::new();
            for (id, geometry) in composites {
                let scales: Option<Vec<f64>> = composite_segments(geometry)
                    .into_iter()
                    .flat_map(|segments| segments.iter())
                    .map(|segment| Some(image.curves.get(segment.curve.as_str())?.1))
                    .collect();
                let Some(scales) = scales else {
                    unread.push((id, geometry));
                    continue;
                };
                let scale = scales.first().copied().unwrap_or(1.0);
                if scales.iter().any(|other| *other != scale) {
                    return Err(format!(
                        "the pieces of composite curve '{id}' scale their parameters differently"
                    ));
                }
                image.curves.insert((*id).to_owned(), (None, scale));
            }
            if unread.len() == waiting {
                return Err(format!(
                    "composite curve '{}' has a piece without an image",
                    unread[0].0
                ));
            }
            composites = unread;
        }
        let mut charts = HashMap::new();
        let mut visiting = HashSet::new();
        for id in self.surfaces.keys() {
            if !used.contains(*id) {
                continue;
            }
            self.place_surface(&mut image, id, transform, &mut charts, &mut visiting)?;
        }
        let mut face_charts = HashMap::default();
        for face in &geometry.faces {
            if !used.contains(face.id.as_str()) {
                continue;
            }
            let chart = charts
                .get(face.surface.as_str())
                .copied()
                .ok_or_else(|| format!("face '{}' names no surface", face.id))?;
            if reflected != (chart.determinant() < 0.0) {
                image.turned.insert(face.id.as_str().to_owned());
            }
            face_charts.insert(&face.id, chart);
        }
        let loops = loops_from_faces(&face_charts, &geometry.loops);
        if reflected {
            image
                .turned
                .extend(loops.keys().map(|id| id.as_str().to_owned()));
        }
        let edges: HashMap<_, _> = (geometry.edges.iter())
            .filter(|edge| used.contains(edge.id.as_str()))
            .map(|edge| {
                let scale = edge
                    .curve()
                    .and_then(|curve| image.curves.get(curve.as_str()))
                    .map_or(1.0, |(_, scale)| *scale);
                let range = edge.param_range().map(FiniteVector::get);
                (edge.id.as_str(), (scale, range))
            })
            .collect();
        for coedge in &geometry.coedges {
            let Some(chart) = loops.get(&coedge.owner_loop) else {
                continue;
            };
            let (scale, range) = (edges.get(coedge.edge.as_str()).copied()).unwrap_or((1.0, None));
            for (index, use_) in coedge.pcurves.iter().enumerate() {
                let id = self.resolve_use(
                    &mut image,
                    || ReboundOwner::Coedge(coedge.id.clone()),
                    index,
                    use_,
                )?;
                image.take_pcurve(&self.pcurves, id, use_, *chart, scale, range)?;
            }
        }
        for loop_ in &geometry.loops {
            let Some(chart) = loops.get(&loop_.id) else {
                continue;
            };
            for (index, use_) in loop_.vertex_pcurves().enumerate() {
                let id = self.resolve_use(
                    &mut image,
                    || ReboundOwner::Loop(loop_.id.clone()),
                    index,
                    use_,
                )?;
                image.take_pcurve(&self.pcurves, id, use_, *chart, 1.0, None)?;
            }
        }
        Ok(image)
    }

    /// The bodies of `images` with a carrier that a construction of a body
    /// without an image names, and that carrier.
    fn named_by_other_bodies(
        &self,
        ctx: &DecodeContext<'_>,
        images: &BTreeMap<BodyId, Image>,
    ) -> Result<Vec<(BodyId, String)>, CodecError> {
        let geometry = &self.ir.geometry;
        let bodies = geometry.bodies.iter().map(|body| &body.id);
        let mut others = bodies.filter(|id| !images.contains_key(id)).peekable();
        if others.peek().is_none() {
            return Ok(Vec::new());
        }
        let named = reach_bodies(ctx, &self.index, geometry, others)?;
        Ok(images
            .iter()
            .filter_map(|(body, image)| {
                let carrier = (image.curves.keys())
                    .chain(image.surfaces.keys())
                    .chain(image.procedural_surfaces.keys())
                    .filter(|id| named.contains(id.as_str()))
                    .min()?;
                Some((body.clone(), carrier.clone()))
            })
            .collect())
    }
}

#[derive(Default)]
struct Image {
    bodies: HashSet<String>,
    transforms: HashMap<String, Transform>,
    points: HashMap<String, FinitePoint3>,
    /// The image of each curve, `None` where its pieces state it, and the
    /// factor of its parameter.
    curves: HashMap<String, (Option<CurveGeometry>, f64)>,
    surfaces: HashMap<String, SurfaceGeometry>,
    procedural_surfaces: HashMap<String, ProceduralSurface>,
    pcurves: HashMap<String, PcurveImage>,
    rebound: HashMap<(ReboundOwner, usize, String), cadmpeg_ir::ids::PcurveId>,
    rebound_pcurves: HashMap<String, Pcurve>,
    /// The faces whose sense and the loops whose direction a reflection turns.
    turned: HashSet<String>,
    released: BTreeSet<String>,
}

struct PcurveImage {
    geometry: PcurveGeometry,
    chart: UvMap,
    scale: f64,
    /// The factor of the pcurve's own parameter.
    own_scale: f64,
    /// The interval of a use that states none, where the parameter of the
    /// pcurve no longer is that of its edge.
    range: Option<[f64; 2]>,
}

impl Image {
    fn take_pcurve(
        &mut self,
        pcurves: &HashMap<&str, Option<&Pcurve>>,
        id: &str,
        use_: &PcurveUse,
        chart: UvMap,
        scale: f64,
        edge_range: Option<[f64; 2]>,
    ) -> Result<(), String> {
        if let Some(known) = self.pcurves.get(id) {
            return if known.chart == chart && known.scale == scale {
                Ok(())
            } else {
                Err(format!("pcurve '{id}' has two images"))
            };
        }
        let no_image = || format!("pcurve '{id}' has no image in the parameters of its surface");
        let pcurve = pcurves
            .get(id)
            .ok_or_else(|| format!("pcurve '{id}' is not in the document"))?
            .ok_or_else(no_image)?;
        let ranges = [
            use_.parameter_range.map(DirectedParameterRange::endpoints),
            pcurve.parameter_range().map(FiniteVector::get),
            edge_range,
        ];
        let range = ranges.into_iter().flatten().next();
        let (geometry, own_scale) = match &pcurve.geometry {
            PcurveGeometry::Line(line) => {
                let direction = chart.apply(*line.direction().as_raw());
                let line = LinePcurve::try_new(
                    chart.apply(line.origin().get()),
                    Point2::new(direction.u / scale, direction.v / scale),
                )
                .map_err(|_| no_image())?;
                (PcurveGeometry::Line(line), scale)
            }
            geometry if chart == UvMap::IDENTITY => (geometry.clone(), 1.0),
            geometry => {
                let origin = chart.apply(Point2::new(0.0, 0.0));
                let u = chart.apply(Point2::new(1.0, 0.0));
                let v = chart.apply(Point2::new(0.0, 1.0));
                let map = Transform2::affine([[u.u, v.u, origin.u], [u.v, v.v, origin.v]])
                    .ok_or_else(no_image)?;
                let placed = match placed_pcurve(map, geometry) {
                    Some(placed) => placed,
                    None => PcurveGeometry::Transformed(
                        PlacedPcurve::try_new(Box::new(geometry.clone()), map)
                            .map_err(|_| no_image())?,
                    ),
                };
                (placed, 1.0)
            }
        };
        self.pcurves.insert(
            id.to_owned(),
            PcurveImage {
                geometry,
                chart,
                scale,
                own_scale,
                range: (own_scale != scale).then_some(range).flatten(),
            },
        );
        Ok(())
    }

    fn with(mut self, other: Self) -> Self {
        self.bodies.extend(other.bodies);
        self.transforms.extend(other.transforms);
        self.points.extend(other.points);
        self.curves.extend(other.curves);
        self.surfaces.extend(other.surfaces);
        self.procedural_surfaces.extend(other.procedural_surfaces);
        self.pcurves.extend(other.pcurves);
        self.rebound.extend(other.rebound);
        self.rebound_pcurves.extend(other.rebound_pcurves);
        self.turned.extend(other.turned);
        self.released.extend(other.released);
        self
    }

    fn turn(&self, sense: &mut Sense, record: &str) {
        if self.turned.contains(record) {
            *sense = sense.reversed();
        }
    }

    fn scale_of(&self, curve: Option<&str>) -> f64 {
        curve
            .and_then(|curve| self.curves.get(curve))
            .map_or(1.0, |(_, scale)| *scale)
    }

    fn restate_use(&self, use_: &mut PcurveUse) {
        let Some(image) = self.pcurves.get(use_.pcurve.as_str()) else {
            return;
        };
        if !image.chart.is_diagonal() {
            use_.isoparametric = None;
        }
        let stated = use_.parameter_range.map(DirectedParameterRange::endpoints);
        use_.parameter_range = stated
            .map(|range| range.map(|end| end * image.own_scale))
            .or(image.range)
            .and_then(|range| DirectedParameterRange::new(range).ok());
    }

    fn apply(
        mut self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
    ) -> Result<(Vec<String>, BTreeSet<String>), CodecError> {
        let out_of_range = |kind: &str, id: &str| {
            CodecError::NotImplemented(format!(
                "the image of a body under its placement moves the interval of \
                 {kind} '{id}' out of the finite range"
            ))
        };
        let geometry = &mut ir.geometry;
        for point in &mut geometry.points {
            if let Some(position) = self.points.get(point.id.as_str()) {
                point.set_position(*position);
            }
        }
        for curve in &mut geometry.curves {
            let Some((image, scale)) = self.curves.get_mut(curve.id.as_str()) else {
                continue;
            };
            if let Some(image) = image.take() {
                curve.geometry = image;
            }
            if let Some(range) = curve.parameter_range {
                let range = range.endpoints().map(|end| end * *scale);
                curve.parameter_range = Some(
                    IncreasingParameterInterval::new(range)
                        .ok_or_else(|| out_of_range("curve", curve.id.as_str()))?,
                );
            }
        }
        for surface in &mut geometry.surfaces {
            if let Some(image) = self.surfaces.remove(surface.id.as_str()) {
                surface.geometry = image;
            }
        }
        for procedural in &mut geometry.procedural_surfaces {
            if let Some(image) = self.procedural_surfaces.remove(procedural.id.as_str()) {
                *procedural = image;
            }
        }
        for edge in &mut geometry.edges {
            let scale = self.scale_of(edge.curve().map(cadmpeg_ir::ids::CurveId::as_str));
            if let Some(range) = edge.param_range().filter(|_| scale != 1.0) {
                let range = ParameterInterval::new(range.get().map(|end| end * scale))
                    .map_err(|_| out_of_range("edge", edge.id.as_str()))?;
                edge.set_param_range(Some(range));
            }
        }
        for face in &mut geometry.faces {
            self.turn(&mut face.sense, face.id.as_str());
        }
        let stated = |_: &PcurveUse| Ok::<_, std::convert::Infallible>(None);
        for loop_ in &mut geometry.loops {
            let owner = (!self.rebound.is_empty()).then(|| ReboundOwner::Loop(loop_.id.clone()));
            for (index, use_) in loop_.boundary.vertex_pcurves_mut().enumerate() {
                if let Some(owner) = &owner {
                    if let Some(to) =
                        self.rebound
                            .get(&(owner.clone(), index, use_.pcurve.as_str().to_owned()))
                    {
                        use_.pcurve = to.clone();
                    }
                }
                self.restate_use(use_);
            }
            if self.turned.contains(loop_.id.as_str()) {
                let Ok(()) = loop_.boundary.reverse(stated);
            }
        }
        for coedge in &mut geometry.coedges {
            let owner = (!self.rebound.is_empty()).then(|| ReboundOwner::Coedge(coedge.id.clone()));
            for (index, use_) in coedge.pcurves.iter_mut().enumerate() {
                if let Some(owner) = &owner {
                    if let Some(to) =
                        self.rebound
                            .get(&(owner.clone(), index, use_.pcurve.as_str().to_owned()))
                    {
                        use_.pcurve = to.clone();
                    }
                }
                self.restate_use(use_);
            }
            if self.turned.contains(coedge.owner_loop.as_str()) {
                coedge.sense = coedge.sense.reversed();
                let Ok(()) = reverse_uses(&mut coedge.pcurves, stated);
            }
            if let Some(use_curve) = &mut coedge.use_curve {
                let scale = self.scale_of(Some(use_curve.curve.as_str()));
                let range = use_curve.parameter_range.endpoints().map(|end| end * scale);
                use_curve.parameter_range = ParameterInterval::new(range)
                    .map_err(|_| out_of_range("coedge", coedge.id.as_str()))?;
            }
        }
        if !self.rebound_pcurves.is_empty() {
            let existing: HashSet<String> = geometry
                .pcurves
                .iter()
                .map(|p| p.id.as_str().to_owned())
                .collect();
            let mut extra: Vec<_> = self
                .rebound_pcurves
                .into_values()
                .filter(|p| !existing.contains(p.id.as_str()))
                .collect();
            extra.sort_by(|left, right| left.id.cmp(&right.id));
            geometry.pcurves.extend(extra);
        }
        for pcurve in &mut geometry.pcurves {
            if let Some(image) = self.pcurves.remove(pcurve.id.as_str()) {
                let range = pcurve.parameter_range().and_then(|range| {
                    FiniteVector::new(range.get().map(|end| end * image.own_scale))
                });
                pcurve.metadata = PcurveMetadata::general(pcurve.wrapper_reversed(), range, None);
                pcurve.geometry = image.geometry;
            }
        }
        for body in &mut geometry.bodies {
            if self.bodies.contains(body.id.as_str()) {
                body.transform = None;
            }
        }
        let untoleranced = stretch_tolerances(geometry, |id| self.transforms.get(id).copied());
        if !self.released.is_empty() {
            drop_unused_carriers(ctx, ir, &[], |carrier| {
                self.released.contains(match carrier {
                    Carrier::ProceduralSurface(surface) => surface.id.as_str(),
                    Carrier::ProceduralCurve(curve) => curve.id.as_str(),
                    Carrier::Surface(_) | Carrier::Curve(_) => return false,
                })
            })?;
        }
        Ok((untoleranced, self.released))
    }
}

#[cfg(test)]
mod tests;
