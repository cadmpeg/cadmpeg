// SPDX-License-Identifier: Apache-2.0
//! Bodies whose scale or reflection the writer states in their geometry.
//!
//! A `mapped_item` states a rigid placement by two frames, and a scale or a
//! reflection by a `cartesian_transformation_operator_3d` (ISO 10303-43). Open
//! CASCADE drops the reflection of such an operator, and ignores or inverts its
//! scale. A body under a similarity that is not a rigid motion is therefore
//! written as its image and without a placement, which every reader and every
//! schema holds. A body with a carrier that has no exact image keeps its
//! placement. A mesh of a body lies in the coordinates of the definition that
//! owns the body (CADIR §8), so it stays as it is.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::solved_form_pcurves::{redrawn_pcurves, RedrawnPcurves};
use cadmpeg_ir::codec::write::value_unwritable;
use cadmpeg_ir::declared_measures::DeclaredTarget;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::geometry::carrier_use::{drop_unused_carriers, reach_named_carriers, Carrier};
use cadmpeg_ir::geometry::pcurve::{
    LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata, PlacedPcurve,
};
use cadmpeg_ir::geometry::placement::image::{
    curve_image, surface_image, Linear, ParameterMap, UvMap,
};
use cadmpeg_ir::geometry::placement::placed_pcurve;
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::geometry::{
    CompositeCurveSegments, CurveGeometry, SolvedCurveGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::body_placement::{stretch_tolerances, BodyCopies};
use cadmpeg_ir::topology::body_reach::{BodyIndex, UsedRecord};
use cadmpeg_ir::topology::reversal::reverse_uses;
use cadmpeg_ir::topology::{
    Body, IncreasingParameterInterval, ParameterInterval, PcurveUse, Sense,
};
use cadmpeg_ir::transform::{Transform, Transform2};
use cadmpeg_ir::units::{FinitePoint3, FiniteVector};
use cadmpeg_ir::CadIr;

use crate::export::validation_properties::not_written;
use crate::loss::StepLossCode;
use crate::options::StepSchema;

/// The placement of `body` where it is a similarity that no two frames state.
fn stated_in_geometry(body: &Body) -> Option<Transform> {
    body.transform.filter(|transform| {
        !transform.is_proper_rigid() && Linear::of(*transform).similarity().is_some()
    })
}

/// `ir` with each body under a scale or a reflection replaced by its image,
/// and the losses of that.
pub(super) fn placed_bodies<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
    schema: StepSchema,
) -> Result<(Cow<'ir, CadIr>, Vec<LossNote>), CodecError> {
    let mut placements: HashMap<BodyId, Transform> = ir
        .geometry
        .bodies
        .iter()
        .filter_map(|body| Some((body.id.clone(), stated_in_geometry(body)?)))
        .collect();
    let mut losses = Vec::new();
    let mut keep = |body: &BodyId, reason: &str| {
        if !schema.supports_operator_3d() {
            return;
        }
        losses.push(StepLossCode::PlacementOperator.note(format!(
            "body '{body}' keeps its scale or reflection as a transformation operator, because \
             {reason}"
        )));
    };
    let copies = loop {
        if placements.is_empty() {
            return Ok((Cow::Borrowed(ir), losses));
        }
        match BodyCopies::plan(&ir.geometry, "step:writer", |body| {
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
                        keep(&body, &reason);
                    }
                }
                if placements.len() == before {
                    return Err(CodecError::NotImplemented(format!(
                        "STEP writer does not find the bodies that share {} '{}'",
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
                Err(reason) => keep(body, &reason),
            }
        }
        for (body, carrier) in records.named_by_other_bodies(ctx, &images)? {
            keep(
                &body,
                &format!("the construction of another body names '{carrier}'"),
            );
            images.remove(&body);
        }
    }
    if images.is_empty() {
        return Ok((Cow::Borrowed(ir), losses));
    }
    let image = images.into_values().fold(Image::default(), Image::with);
    losses.extend(image.apply(ctx, &mut placed)?);
    Ok((Cow::Owned(placed), losses))
}

/// The parameter-space curves of the bodies of `placements`, drawn in the
/// parameters of the solved forms that have the images of their surfaces.
fn drawn_on_solved_forms(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    placements: &HashMap<BodyId, Transform>,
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
    surfaces: BTreeMap<&'a str, &'a SurfaceGeometry>,
    /// Each parameter-space curve, `None` where the solved form of its surface
    /// has none.
    pcurves: HashMap<&'a str, Option<&'a Pcurve>>,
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
            surfaces: (geometry.surfaces.iter())
                .map(|surface| (surface.id.as_str(), &surface.geometry))
                .collect(),
            pcurves: (geometry.pcurves.iter())
                .chain(&redrawn.curves)
                .map(|pcurve| (pcurve.id.as_str(), Some(pcurve)))
                .chain(redrawn.undrawn.iter().map(|id| (id.as_str(), None)))
                .collect(),
        }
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
        for (id, geometry) in &self.surfaces {
            if !used.contains(*id) {
                continue;
            }
            let (geometry, map, construction) = surface_image(geometry, transform)
                .map_err(|reason| format!("surface '{id}' {reason}"))?;
            image.released.extend(construction);
            image.surfaces.insert((*id).to_owned(), geometry);
            charts.insert(*id, map);
        }
        let mut loops = HashMap::new();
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
            for id in face.loops.stated() {
                loops.insert(id.as_str(), chart);
            }
        }
        if reflected {
            image.turned.extend(loops.keys().map(|id| (*id).to_owned()));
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
            let Some(chart) = loops.get(coedge.owner_loop.as_str()) else {
                continue;
            };
            let (scale, range) = (edges.get(coedge.edge.as_str()).copied()).unwrap_or((1.0, None));
            for use_ in &coedge.pcurves {
                image.take_pcurve(&self.pcurves, use_, *chart, scale, range)?;
            }
        }
        for loop_ in &geometry.loops {
            let Some(chart) = loops.get(loop_.id.as_str()) else {
                continue;
            };
            for use_ in loop_.vertex_pcurves() {
                image.take_pcurve(&self.pcurves, use_, *chart, 1.0, None)?;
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
        let mut named = cadmpeg_ir::topology::body_reach::ReachedIds::default();
        for body in &self.ir.geometry.bodies {
            if !images.contains_key(&body.id) {
                named.extend(self.index.reach(UsedRecord::Body(&body.id)));
            }
        }
        if named.is_empty() {
            return Ok(Vec::new());
        }
        reach_named_carriers(ctx, &self.ir.geometry, &mut named)?;
        Ok(images
            .iter()
            .filter_map(|(body, image)| {
                let carrier = (image.curves.keys())
                    .chain(image.surfaces.keys())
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
    pcurves: HashMap<String, PcurveImage>,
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
        use_: &PcurveUse,
        chart: UvMap,
        scale: f64,
        edge_range: Option<[f64; 2]>,
    ) -> Result<(), String> {
        let id = use_.pcurve.as_str();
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
        self.pcurves.extend(other.pcurves);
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
    ) -> Result<Vec<LossNote>, CodecError> {
        let out_of_range = |kind: &str, id: &str| {
            CodecError::NotImplemented(format!(
                "STEP writer places the scale of a body into its geometry, and the interval of \
                 {kind} '{id}' leaves the finite range"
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
            for use_ in loop_.boundary.vertex_pcurves_mut() {
                self.restate_use(use_);
            }
            if self.turned.contains(loop_.id.as_str()) {
                let Ok(()) = loop_.boundary.reverse(stated);
            }
        }
        for coedge in &mut geometry.coedges {
            for use_ in &mut coedge.pcurves {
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
        let unscaled = stretch_tolerances(geometry, |id| self.transforms.get(id).copied());
        let mut losses = Vec::new();
        ir.model.declared_measures.retain(|measure| {
            let own = !matches!(&measure.target, DeclaredTarget::Bodies { bodies }
                if bodies.iter().any(|body| self.bodies.contains(body.as_str())));
            if !own {
                losses.push(StepLossCode::DeclaredMeasureNotWritten.note(not_written(
                    measure,
                    "a target body is written as its image under a scale or a reflection",
                )));
            }
            own
        });
        losses.extend(value_unwritable(
            "STEP",
            "drops the tolerance of these records, which the scale of their body moves out of the \
             finite range",
            unscaled,
        ));
        if !self.released.is_empty() {
            drop_unused_carriers(ctx, ir, &[], |carrier| {
                self.released.contains(match carrier {
                    Carrier::ProceduralSurface(surface) => surface.id.as_str(),
                    Carrier::ProceduralCurve(curve) => curve.id.as_str(),
                    Carrier::Surface(_) | Carrier::Curve(_) => return false,
                })
            })?;
            losses.push(StepLossCode::ProceduralReducedToCarrier.note(format!(
                "{} procedural definition(s) of bodies under a scale or a reflection were reduced \
                 to their placed solved carriers: {}",
                self.released.len(),
                self.released
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }
        Ok(losses)
    }
}

#[cfg(test)]
mod tests;
