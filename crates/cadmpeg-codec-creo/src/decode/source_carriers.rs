// SPDX-License-Identifier: Apache-2.0
//! Source-unit geometry retained for analyses during IR construction.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{
    pcurve::Pcurve, Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, EdgeId, SurfaceId};
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::scalar::IncreasingParameterInterval;
use cadmpeg_ir::scalar::PositiveReal;
use cadmpeg_ir::topology::parallel;
use cadmpeg_ir::topology::{Body, Coedge, Edge, EdgeCarrier, Face, Point, Vertex};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::{AnnotationBuilder, Exactness, SourceObjectAssociation};

use super::analytic::pcurves::NamedSurfaces;
use super::feature_record::FeatureRecord;
use super::operation::Operation;
use super::parameter::Parameter;
use super::section::Section;
use super::sketch_ids::sketch_feature_id;
use super::sketch_transfer::constraints::reconcile_constraint_parameter_reference;
use cadmpeg_core::decode::exactly_one;

/// The stored record that a carrier comes from.
const EPS_CARRIER_AGREEMENT: f64 = 1.0e-9;
/// The sine of the angle at which the cosine is within
/// `EPS_CARRIER_AGREEMENT` of one.
const CARRIER_PARALLEL_SINE: f64 = 4.472_135_953_881_545_5e-5;

fn point_scale(a: cadmpeg_ir::math::Point3, b: cadmpeg_ir::math::Point3) -> f64 {
    [a.x, a.y, a.z, b.x, b.y, b.z]
        .into_iter()
        .map(f64::abs)
        .fold(1.0, f64::max)
}

fn axis_dot(a: cadmpeg_ir::scalar::UnitVector3, b: cadmpeg_ir::scalar::UnitVector3) -> f64 {
    let [ax, ay, az] = <[f64; 3]>::from(*a.as_raw());
    let [bx, by, bz] = <[f64; 3]>::from(*b.as_raw());
    ax * bx + ay * by + az * bz
}

fn close_point(a: cadmpeg_ir::math::Point3, b: cadmpeg_ir::math::Point3) -> bool {
    let scale = point_scale(a, b);
    (a.x - b.x).abs() <= EPS_CARRIER_AGREEMENT * scale
        && (a.y - b.y).abs() <= EPS_CARRIER_AGREEMENT * scale
        && (a.z - b.z).abs() <= EPS_CARRIER_AGREEMENT * scale
}

fn close_dir(a: cadmpeg_ir::scalar::UnitVector3, b: cadmpeg_ir::scalar::UnitVector3) -> bool {
    axis_dot(a, b).abs() >= 1.0 - EPS_CARRIER_AGREEMENT
}

fn close_len(a: f64, b: f64) -> bool {
    (a - b).abs() <= EPS_CARRIER_AGREEMENT * a.abs().max(b.abs()).max(1.0)
}

fn axial_offset_and_radial_distance(
    origin: cadmpeg_ir::math::Point3,
    axis: cadmpeg_ir::scalar::UnitVector3,
    point: cadmpeg_ir::math::Point3,
) -> (f64, f64) {
    let [ax, ay, az] = <[f64; 3]>::from(*axis.as_raw());
    let [dx, dy, dz] = [point.x - origin.x, point.y - origin.y, point.z - origin.z];
    let along = dx * ax + dy * ay + dz * az;
    let [px, py, pz] = [dx - along * ax, dy - along * ay, dz - along * az];
    (along, (px * px + py * py + pz * pz).sqrt())
}

fn surface_geometries_agree(first: &SurfaceGeometry, second: &SurfaceGeometry) -> bool {
    match (first, second) {
        (
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(a)),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(b)),
        ) => parallel::planes(
            (*a.origin(), *a.frame().axis()),
            (*b.origin(), *b.frame().axis()),
            CARRIER_PARALLEL_SINE,
        )
        .is_some_and(|(_, distance)| {
            distance.abs() <= EPS_CARRIER_AGREEMENT * point_scale(*a.origin(), *b.origin())
        }),
        (
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(a)),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(b)),
        ) => {
            close_len(a.radius().get(), b.radius().get())
                && parallel::lines(
                    (*a.origin(), *a.frame().axis()),
                    (*b.origin(), *b.frame().axis()),
                    CARRIER_PARALLEL_SINE,
                )
                .is_some_and(|(_, radial)| {
                    radial <= EPS_CARRIER_AGREEMENT * point_scale(*a.origin(), *b.origin())
                })
        }
        (
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(a)),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(b)),
        ) => {
            let dot = axis_dot(*a.frame().axis(), *b.frame().axis());
            if dot.abs() < 1.0 - EPS_CARRIER_AGREEMENT {
                return false;
            }
            if !close_len(a.ratio().get(), b.ratio().get()) {
                return false;
            }
            let (along, radial) = axial_offset_and_radial_distance(
                a.origin().get(),
                *a.frame().axis(),
                b.origin().get(),
            );
            let scale = point_scale(a.origin().get(), b.origin().get());
            let angle = b.half_angle().get() * dot.signum();
            let radius = a.radius().get() + along * a.half_angle().get().tan();
            // The two nappes are one surface, so the axis can point into either.
            radial <= EPS_CARRIER_AGREEMENT * scale
                && [1.0, -1.0].into_iter().any(|nappe| {
                    close_len(a.half_angle().get(), nappe * angle)
                        && close_len(radius, nappe * b.radius().get())
                })
        }
        (
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(a)),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(b)),
        ) => {
            close_point(a.center().get(), b.center().get())
                && close_len(a.radius().get(), b.radius().get())
        }
        (
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(a)),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(b)),
        ) => {
            close_point(a.center().get(), b.center().get())
                && close_dir(*a.frame().axis(), *b.frame().axis())
                && close_len(a.major_radius().get(), b.major_radius().get())
                && close_len(a.minor_radius().get(), b.minor_radius().get())
        }
        _ => first == second,
    }
}

#[derive(Clone, Copy)]
pub(super) struct CarrierRecord<'a> {
    pub(super) section: &'a str,
    pub(super) offset: usize,
    pub(super) tag: &'static str,
    pub(super) object: std::fmt::Arguments<'a>,
}

impl CarrierRecord<'_> {
    fn annotated(
        self,
        annotations: &mut AnnotationBuilder,
        id: impl Into<cadmpeg_ir::annotations::AnnotationKey>,
        unknown: bool,
    ) -> Result<SourceObjectAssociation, CodecError> {
        super::native::annotate(
            annotations,
            id,
            self.section,
            cadmpeg_core::decode::u64_from_index(self.offset),
            self.tag,
            if unknown {
                Exactness::Unknown
            } else {
                Exactness::Derived
            },
        )?;
        crate::identity::source_object(self.object)
    }
}

pub(super) struct ResolvedSection {
    pub(super) coordinates: BTreeMap<u32, [Option<f64>; 2]>,
    pub(super) points: BTreeMap<u32, [f64; 2]>,
}

pub(super) type ResolvedSectionMap = BTreeMap<(usize, u32), ResolvedSection>;

/// Whether a body exists before a sweep.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PriorBody {
    Absent,
    /// Only stored-geometry records without a place in the history can have made one, and their
    /// greater identifiers place them after the sweep by assumption.
    AssumedAbsent,
    Present,
}

fn cached_index_position<T, K: Ord>(
    cache: &RefCell<Option<(usize, BTreeMap<K, usize>)>>,
    items: &[T],
    key_of: impl Fn(&T) -> K,
    target: &K,
) -> Option<usize> {
    let mut cache = cache.borrow_mut();
    if cache.as_ref().is_none_or(|(len, _)| *len != items.len()) {
        let mut index = BTreeMap::new();
        for (i, item) in items.iter().enumerate() {
            index.entry(key_of(item)).or_insert(i);
        }
        *cache = Some((items.len(), index));
    }
    cache.as_ref()?.1.get(target).copied()
}

#[derive(Default)]
pub(super) struct SourceUnitCarriers {
    procedural_index: cadmpeg_ir::brep::procedural::ProceduralIndex,
    length_scale_mm: Option<PositiveReal>,
    surfaces: BTreeMap<SurfaceId, SurfaceGeometry>,
    surface_indices: BTreeMap<SurfaceId, usize>,
    row_surface_tags: BTreeMap<SurfaceId, &'static str>,
    topology_bound_planes: BTreeSet<SurfaceId>,
    prototype_planes: BTreeSet<SurfaceId>,
    topology_bound_cylinders: BTreeMap<SurfaceId, bool>,
    curves: BTreeMap<CurveId, CurveGeometry>,
    fallback_curve_indices: RefCell<Option<(usize, BTreeMap<CurveId, usize>)>>,
    fallback_surface_indices: RefCell<Option<(usize, BTreeMap<SurfaceId, usize>)>>,
    fallback_procedural_surface_indices:
        RefCell<Option<(usize, BTreeMap<cadmpeg_ir::ids::ProceduralSurfaceId, usize>)>>,
    edge_parameter_ranges: BTreeMap<EdgeId, [f64; 2]>,
    sections: Vec<Section>,
    parameters: Vec<Parameter>,
    features: Vec<FeatureRecord>,
    body_prefix: (usize, bool),
    lowest_stored_geometry: Option<u32>,
    resolved_sections: std::cell::OnceCell<std::rc::Rc<ResolvedSectionMap>>,
    definition_counts: std::cell::OnceCell<BTreeMap<u32, usize>>,
    resolved_section_radii: BTreeMap<(usize, u32), BTreeMap<u32, f64>>,
    resolved_trim_vertex_coordinates: BTreeMap<(usize, u32), BTreeMap<u32, [f64; 2]>>,
    nonvisible_plane_frames:
        RefCell<Option<BTreeMap<u32, super::surfaces::prototypes::PrototypeLocalFrame>>>,
    warned_round_features: RefCell<BTreeSet<u32>>,
    pending_losses: RefCell<Vec<cadmpeg_ir::report::loss::LossNote>>,
}

pub(super) fn resolved_points_in_cache<'a>(
    sections: Option<&'a ResolvedSectionMap>,
    ctx: &DecodeContext<'_>,
    definition: &crate::feature::definitions::FeatureDefinition,
) -> Result<std::borrow::Cow<'a, BTreeMap<u32, [f64; 2]>>, CodecError> {
    if let Some(section) =
        sections.and_then(|sections| sections.get(&(definition.offset, definition.identity.id())))
    {
        return Ok(std::borrow::Cow::Borrowed(&section.points));
    }
    Ok(std::borrow::Cow::Owned(
        super::sketch::coordinates::resolved_section_points(ctx, definition)?,
    ))
}

trait CarrierGeometry: Clone {
    fn scale_solved(
        &mut self,
        ctx: &DecodeContext<'_>,
        scale: PositiveReal,
    ) -> Result<(), CodecError>;
}

impl CarrierGeometry for SurfaceGeometry {
    fn scale_solved(
        &mut self,
        ctx: &DecodeContext<'_>,
        scale: PositiveReal,
    ) -> Result<(), CodecError> {
        match self {
            Self::Solved(solved) => {
                crate::decode::build::units::scale_solved_geometry(ctx, solved, scale)
            }
            Self::Procedural { .. } => Ok(()),
        }
    }
}

impl CarrierGeometry for CurveGeometry {
    fn scale_solved(
        &mut self,
        ctx: &DecodeContext<'_>,
        scale: PositiveReal,
    ) -> Result<(), CodecError> {
        match self {
            Self::Solved(solved) => {
                crate::decode::build::units::scale_solved_geometry(ctx, solved, scale)
            }
            Self::Procedural { .. } => Ok(()),
        }
    }
}

impl SourceUnitCarriers {
    pub(super) fn new(length_scale_mm: Option<PositiveReal>) -> Self {
        Self {
            procedural_index: cadmpeg_ir::brep::procedural::ProceduralIndex::default(),
            length_scale_mm: length_scale_mm.filter(|scale| scale.get() != 1.0),
            surfaces: BTreeMap::new(),
            surface_indices: BTreeMap::new(),
            row_surface_tags: BTreeMap::new(),
            topology_bound_planes: BTreeSet::new(),
            prototype_planes: BTreeSet::new(),
            topology_bound_cylinders: BTreeMap::new(),
            curves: BTreeMap::new(),
            fallback_curve_indices: RefCell::new(None),
            fallback_surface_indices: RefCell::new(None),
            fallback_procedural_surface_indices: RefCell::new(None),
            edge_parameter_ranges: BTreeMap::new(),
            sections: Vec::new(),
            parameters: Vec::new(),
            features: Vec::new(),
            body_prefix: (0, false),
            lowest_stored_geometry: None,
            resolved_sections: std::cell::OnceCell::new(),
            definition_counts: std::cell::OnceCell::new(),
            resolved_section_radii: BTreeMap::new(),
            resolved_trim_vertex_coordinates: BTreeMap::new(),
            nonvisible_plane_frames: RefCell::new(None),
            warned_round_features: RefCell::new(BTreeSet::new()),
            pending_losses: RefCell::new(Vec::new()),
        }
    }

    pub(super) fn push_loss(&self, note: cadmpeg_ir::report::loss::LossNote) {
        self.pending_losses.borrow_mut().push(note);
    }

    pub(super) fn push_round_radius_assumed(&self, feature_id: u32, message: String) {
        if self.warned_round_features.borrow_mut().insert(feature_id) {
            self.push_loss(
                crate::loss::CreoLossCode::FeatureRoundRadiusAssumed
                    .note(message)
                    .with_entity(crate::identity::text(
                        &crate::identity::MODEL_FEATURE,
                        feature_id,
                    )),
            );
        }
    }

    pub(super) fn take_losses(&self) -> Vec<cadmpeg_ir::report::loss::LossNote> {
        std::mem::take(&mut *self.pending_losses.borrow_mut())
    }

    pub(super) fn nonvisible_plane_frame(
        &self,
        ctx: &DecodeContext<'_>,
        scan: &crate::container::ContainerScan<'_>,
        surface_id: u32,
    ) -> Result<Option<super::surfaces::prototypes::PrototypeLocalFrame>, CodecError> {
        let mut cache = self.nonvisible_plane_frames.borrow_mut();
        if cache.is_none() {
            let mut losses = Vec::new();
            let frames = super::surfaces::prototypes::first_instance_nonvisible_plane_frames(
                ctx,
                scan,
                &mut losses,
            )?;
            self.pending_losses.borrow_mut().extend(losses);
            *cache = Some(frames);
        }
        Ok(cache
            .as_ref()
            .and_then(|frames| frames.get(&surface_id).copied()))
    }

    /// A distance between source-unit positions, in millimetres.
    pub(super) fn millimetres(&self, distance: f64) -> f64 {
        self.length_scale_mm
            .map_or(distance, |scale| distance * scale.get())
    }

    fn scale_product_translation(
        &self,
        transform: Option<&mut Transform>,
    ) -> Result<(), CodecError> {
        if let (Some(scale), Some(transform)) = (self.length_scale_mm, transform) {
            *transform = transform.scaled_translation(scale).ok_or_else(|| {
                CodecError::malformed(
                    "Creo product transform translation cannot be represented in millimeters",
                )
            })?;
        }
        Ok(())
    }

    pub(super) fn admit_body(&self, ir: &mut CadIr, mut body: Body) -> Result<(), CodecError> {
        self.scale_product_translation(body.transform.as_mut())?;
        ir.geometry.bodies.push(body);
        Ok(())
    }

    pub(super) fn admit_occurrence(
        &self,
        ir: &mut CadIr,
        mut occurrence: Occurrence,
    ) -> Result<(), CodecError> {
        self.scale_product_translation(occurrence.transform.as_mut())?;
        ir.model.occurrences.push(occurrence);
        Ok(())
    }

    pub(super) fn admit_feature(&mut self, mut feature: FeatureRecord) {
        let (operation, dropped) = Operation::read(feature.operation, self.length_scale_mm);
        for field in dropped {
            self.push_loss(
                crate::loss::CreoLossCode::GeometryLengthScaleOverflow.note(format!(
                    "Feature {} {field} overflows millimetres under the model length scale and was dropped",
                    feature.id
                )).with_entity(feature.id.as_str()),
            );
        }
        feature.operation = operation;
        if feature.operation == Operation::StoredGeometry {
            let id = crate::identity::numbered_identity(feature.id.as_str(), "creo:model:feature#")
                .unwrap_or(0);
            self.lowest_stored_geometry = Some(
                self.lowest_stored_geometry
                    .map_or(id, |lowest| lowest.min(id)),
            );
        }
        self.features.push(feature);
    }

    pub(super) fn features(&self) -> &[FeatureRecord] {
        &self.features
    }

    pub(super) fn features_mut(&mut self) -> &mut [FeatureRecord] {
        self.body_prefix = (0, false);
        &mut self.features
    }

    /// Whether a body exists before the sweep `feature_id`, which follows every admitted feature.
    pub(super) fn prior_body(&self, feature_id: u32) -> PriorBody {
        if self.placed_body() {
            return PriorBody::Present;
        }
        match self.lowest_stored_geometry {
            None => PriorBody::Absent,
            Some(lowest) if lowest > feature_id => PriorBody::AssumedAbsent,
            Some(_) => PriorBody::Present,
        }
    }

    fn placed_body(&self) -> bool {
        let (checked, found) = self.body_prefix;
        found
            || super::feature_history::draft::preceding_features_establish_body(
                &self.features[checked..],
            )
    }

    pub(super) fn apply_feature_outputs(
        &mut self,
        start: usize,
        outputs: Vec<Option<Vec<cadmpeg_ir::ids::BodyId>>>,
    ) {
        if start < self.body_prefix.0 {
            self.body_prefix = (0, false);
        }
        for (feature, outputs) in self.features[start..].iter_mut().zip(outputs) {
            if let Some(outputs) = outputs {
                feature.outputs = outputs;
            }
        }
        self.body_prefix = (self.features.len(), self.placed_body());
    }

    pub(super) fn feature_ids(&self) -> BTreeSet<FeatureId> {
        let sketches = self
            .sections
            .iter()
            .filter_map(|section| sketch_feature_id(&section.id));
        self.features
            .iter()
            .map(|feature| feature.id.clone())
            .chain(sketches)
            .collect()
    }

    pub(super) fn record_ids(&self) -> BTreeSet<String> {
        let sections = self.sections.iter().flat_map(|section| {
            std::iter::once(section.id.as_str())
                .chain(section.curves.iter().map(|curve| curve.stored.id.as_str()))
                .chain(
                    section
                        .relations
                        .iter()
                        .map(|relation| relation.id.as_str()),
                )
        });
        self.parameters
            .iter()
            .map(|parameter| parameter.id.as_str())
            .chain(sections)
            .map(str::to_owned)
            .chain(self.feature_ids().iter().map(|id| id.as_str().to_owned()))
            .collect()
    }

    pub(super) fn admit_parameter(&mut self, mut parameter: Parameter) {
        parameter = match Parameter::read(parameter.clone(), self.length_scale_mm) {
            Ok(parameter) => parameter,
            Err(overflow) => {
                self.push_loss(
                    crate::loss::CreoLossCode::GeometryLengthScaleOverflow
                        .note(format!(
                            "Parameter {} length overflows millimetres ({}) and was dropped",
                            parameter.id,
                            overflow.reason()
                        ))
                        .with_entity(parameter.id.as_str()),
                );
                parameter.reading = None;
                parameter
            }
        };
        self.parameters.push(parameter);
    }

    pub(super) fn parameters(&self) -> &[Parameter] {
        &self.parameters
    }

    pub(super) fn length_scale_mm(&self) -> Option<PositiveReal> {
        self.length_scale_mm
    }

    pub(super) fn init_resolved_sections(&self, sections: ResolvedSectionMap) {
        let already_set = self
            .resolved_sections
            .set(std::rc::Rc::new(sections))
            .is_err();
        debug_assert!(!already_set, "resolved sections initialized twice");
    }

    pub(super) fn resolved_sections(&self) -> Option<std::rc::Rc<ResolvedSectionMap>> {
        self.resolved_sections.get().map(std::rc::Rc::clone)
    }

    pub(super) fn definition_counts(
        &self,
        scan: &crate::container::ContainerScan,
    ) -> &BTreeMap<u32, usize> {
        self.definition_counts
            .get_or_init(|| super::sketch_ids::definition_id_counts(scan))
    }

    pub(super) fn resolved_section(
        &self,
        offset: usize,
        definition_id: u32,
    ) -> Option<&ResolvedSection> {
        self.resolved_sections
            .get()
            .and_then(|sections| sections.get(&(offset, definition_id)))
    }

    pub(super) fn resolved_section_points<'a>(
        &'a self,
        ctx: &DecodeContext<'_>,
        definition: &crate::feature::definitions::FeatureDefinition,
    ) -> Result<std::borrow::Cow<'a, BTreeMap<u32, [f64; 2]>>, CodecError> {
        resolved_points_in_cache(
            self.resolved_sections.get().map(std::rc::Rc::as_ref),
            ctx,
            definition,
        )
    }

    pub(super) fn resolved_section_radii(
        &self,
        offset: usize,
        definition_id: u32,
    ) -> Option<&BTreeMap<u32, f64>> {
        self.resolved_section_radii.get(&(offset, definition_id))
    }

    pub(super) fn record_resolved_section_radii(
        &mut self,
        offset: usize,
        definition_id: u32,
        radii: BTreeMap<u32, f64>,
    ) {
        self.resolved_section_radii
            .entry((offset, definition_id))
            .or_insert(radii);
    }

    pub(super) fn resolved_trim_vertex_coordinates(
        &self,
        offset: usize,
        definition_id: u32,
    ) -> Option<&BTreeMap<u32, [f64; 2]>> {
        self.resolved_trim_vertex_coordinates
            .get(&(offset, definition_id))
    }

    pub(super) fn record_resolved_trim_vertex_coordinates(
        &mut self,
        offset: usize,
        definition_id: u32,
        coordinates: BTreeMap<u32, [f64; 2]>,
    ) {
        self.resolved_trim_vertex_coordinates
            .entry((offset, definition_id))
            .or_insert(coordinates);
    }

    pub(super) fn admit_section(&mut self, section: Section) {
        self.sections.push(section);
    }

    pub(super) fn sections(&self) -> &[Section] {
        &self.sections
    }

    pub(super) fn section(&self, id: &SketchId) -> Option<&Section> {
        exactly_one(self.sections.iter().filter(|section| section.id == *id))
    }

    pub(super) fn admit_relations(&mut self) {
        let stated = self
            .parameters
            .iter()
            .map(|parameter| parameter.id.clone())
            .collect::<BTreeSet<_>>();
        for section in &mut self.sections {
            section.relations.retain_mut(|relation| {
                reconcile_constraint_parameter_reference(&mut relation.kind, &stated)
                    && relation.kind.is_stated()
            });
        }
    }

    pub(super) fn mark_topology_bound_plane(&mut self, id: SurfaceId) {
        self.topology_bound_planes.insert(id);
    }

    pub(super) fn is_topology_bound_plane(&self, id: &SurfaceId) -> bool {
        self.topology_bound_planes.contains(id)
    }

    pub(super) fn topology_bound_plane_ids(&self) -> impl Iterator<Item = u32> + '_ {
        visible_surface_ids(&self.topology_bound_planes)
    }

    pub(super) fn mark_prototype_plane(&mut self, id: SurfaceId) {
        self.prototype_planes.insert(id);
    }

    pub(super) fn prototype_plane_ids(&self) -> impl Iterator<Item = u32> + '_ {
        visible_surface_ids(&self.prototype_planes)
    }

    pub(super) fn mark_topology_bound_cylinder(&mut self, id: SurfaceId, reversed: bool) {
        self.topology_bound_cylinders.insert(id, reversed);
    }

    pub(super) fn topology_bound_cylinder_sense(&self, id: &SurfaceId) -> Option<bool> {
        self.topology_bound_cylinders.get(id).copied()
    }

    fn scale_and_store_carrier<Id: Ord, G: CarrierGeometry>(
        scale_mm: Option<PositiveReal>,
        map: &mut BTreeMap<Id, G>,
        id: Id,
        geometry: &mut G,
        ctx: &DecodeContext<'_>,
    ) -> Result<(), CodecError> {
        let source_geometry = geometry.clone();
        if let Some(scale) = scale_mm {
            geometry.scale_solved(ctx, scale)?;
        }
        map.insert(id, source_geometry);
        Ok(())
    }

    pub(super) fn admit_surface(
        &mut self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        mut surface: Surface,
    ) -> Result<(), CodecError> {
        ctx.charge_entities(1, "admit Creo model surfaces")?;
        let source_id =
            SurfaceId::mint(surface.id.as_str().to_owned()).map_err(CodecError::malformed)?;
        Self::scale_and_store_carrier(
            self.length_scale_mm,
            &mut self.surfaces,
            source_id.clone(),
            &mut surface.geometry,
            ctx,
        )?;
        let index = ir.geometry.surfaces.len();
        ir.geometry.surfaces.push(surface);
        self.surface_indices.insert(source_id, index);
        Ok(())
    }

    /// Admits the carrier of a stored surface row. Returns false and changes
    /// nothing when the unit holds a surface of this identity.
    pub(super) fn admit_row_surface(
        &mut self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        annotations: &mut AnnotationBuilder,
        id: SurfaceId,
        geometry: SurfaceGeometry,
        record: CarrierRecord<'_>,
    ) -> Result<bool, CodecError> {
        if let Some(existing) = self.surfaces.get(&id).cloned() {
            let existing_unknown = matches!(
                existing,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
            );
            let incoming_unknown = matches!(
                geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
            );
            if !existing_unknown
                && !incoming_unknown
                && !surface_geometries_agree(&existing, &geometry)
            {
                let existing_tag = self
                    .row_surface_tags
                    .get(&id)
                    .copied()
                    .unwrap_or("earlier_pass");
                if existing_tag == "first_instance_surface_prototype"
                    && record.tag != "first_instance_surface_prototype"
                {
                    let surface_index = self
                        .surface_indices
                        .get(&id)
                        .copied()
                        .filter(|&index| {
                            ir.geometry
                                .surfaces
                                .get(index)
                                .is_some_and(|surface| surface.id == id)
                        })
                        .or_else(|| ir.geometry.surfaces.iter().position(|s| s.id == id));
                    if let Some(index) = surface_index {
                        let source_object = record.annotated(annotations, &id, false)?;
                        let surface = &mut ir.geometry.surfaces[index];
                        surface.source_object = Some(source_object);
                        self.replace_surface_geometry(ctx, surface, geometry, record.tag)?;
                        self.push_loss(
                            crate::loss::CreoLossCode::SurfaceCarrierConflict
                                .note(format!(
                                "Surface {id} replaced {existing_tag} with disagreeing {} carrier",
                                record.tag
                            ))
                                .with_entity(id.as_str()),
                        );
                        return Ok(true);
                    }
                }
                self.push_loss(
                    crate::loss::CreoLossCode::SurfaceCarrierConflict
                        .note(format!(
                            "Surface {id} kept {existing_tag} over disagreeing {} carrier",
                            record.tag
                        ))
                        .with_entity(id.as_str()),
                );
            }
            return Ok(false);
        }
        let unknown = matches!(
            geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
        );
        let surface = Surface {
            source_object: Some(record.annotated(annotations, &id, unknown)?),
            ..Surface::new(id.clone(), geometry)
        };
        self.row_surface_tags.insert(id, record.tag);
        self.admit_surface(ctx, ir, surface)?;
        Ok(true)
    }

    /// Admits the carrier of a stored curve row, as [`Self::admit_row_surface`]
    /// does for a surface.
    pub(super) fn admit_row_curve(
        &mut self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        annotations: &mut AnnotationBuilder,
        id: CurveId,
        geometry: CurveGeometry,
        record: CarrierRecord<'_>,
    ) -> Result<bool, CodecError> {
        if self.holds_curve(&id) {
            return Ok(false);
        }
        let unknown = matches!(
            geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. })
        );
        let curve = Curve {
            source_object: Some(record.annotated(annotations, &id, unknown)?),
            ..Curve::new(id, geometry)
        };
        self.admit_curve(ctx, ir, curve)?;
        Ok(true)
    }

    /// Gives a stored curve row the carrier that its boundary proves: at
    /// `position` where the model holds the curve, else as a new curve.
    pub(super) fn settle_row_curve(
        &mut self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        annotations: &mut AnnotationBuilder,
        position: Option<usize>,
        (id, geometry, range): (CurveId, CurveGeometry, Option<IncreasingParameterInterval>),
        record: CarrierRecord<'_>,
    ) -> Result<(), CodecError> {
        let source_object = record.annotated(annotations, &id, false)?;
        if let Some(position) = position {
            let curve = &mut ir.geometry.curves[position];
            curve.parameter_range = range.or(curve.parameter_range);
            return self.replace_curve_geometry(ctx, curve, geometry);
        }
        let curve = Curve {
            parameter_range: range,
            source_object: Some(source_object),
            ..Curve::new(id, geometry)
        };
        self.admit_curve(ctx, ir, curve)
    }

    pub(super) fn holds_surface(&self, id: &SurfaceId) -> bool {
        self.surfaces.contains_key(id)
    }

    pub(super) fn holds_curve(&self, id: &CurveId) -> bool {
        self.curves.contains_key(id)
    }

    pub(super) fn replace_surface_geometry(
        &mut self,
        ctx: &DecodeContext<'_>,
        surface: &mut Surface,
        mut geometry: SurfaceGeometry,
        tag: &'static str,
    ) -> Result<(), CodecError> {
        let source_id =
            SurfaceId::mint(surface.id.as_str().to_owned()).map_err(CodecError::malformed)?;
        self.topology_bound_planes.remove(&source_id);
        self.prototype_planes.remove(&source_id);
        self.topology_bound_cylinders.remove(&source_id);
        Self::scale_and_store_carrier(
            self.length_scale_mm,
            &mut self.surfaces,
            source_id.clone(),
            &mut geometry,
            ctx,
        )?;
        self.row_surface_tags.insert(source_id, tag);
        surface.geometry = geometry;
        Ok(())
    }

    pub(super) fn admit_curve(
        &mut self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        mut curve: Curve,
    ) -> Result<(), CodecError> {
        ctx.charge_entities(1, "admit Creo model curves")?;
        let source_id =
            CurveId::mint(curve.id.as_str().to_owned()).map_err(CodecError::malformed)?;
        Self::scale_and_store_carrier(
            self.length_scale_mm,
            &mut self.curves,
            source_id,
            &mut curve.geometry,
            ctx,
        )?;
        ir.geometry.curves.push(curve);
        Ok(())
    }

    pub(super) fn curve_geometry<'a>(&'a self, curve: &'a Curve) -> &'a CurveGeometry {
        self.curves.get(&curve.id).unwrap_or(&curve.geometry)
    }

    pub(super) fn replace_curve_geometry(
        &mut self,
        ctx: &DecodeContext<'_>,
        curve: &mut Curve,
        mut geometry: CurveGeometry,
    ) -> Result<(), CodecError> {
        let source_id =
            CurveId::mint(curve.id.as_str().to_owned()).map_err(CodecError::malformed)?;
        Self::scale_and_store_carrier(
            self.length_scale_mm,
            &mut self.curves,
            source_id,
            &mut geometry,
            ctx,
        )?;
        curve.geometry = geometry;
        Ok(())
    }

    pub(super) fn admit_point(
        &mut self,
        ir: &mut CadIr,
        mut point: Point,
    ) -> Result<(), CodecError> {
        if let Some(scale) = self.length_scale_mm {
            let position = point
                .position()
                .scaled(scale)
                .ok_or_else(|| CodecError::malformed("Creo scaled model point must be finite"))?;
            point.set_position(position);
        }
        ir.geometry.points.push(point);
        Ok(())
    }

    fn scale_tolerance(
        &self,
        tolerance: &mut Option<cadmpeg_ir::scalar::PositiveLength>,
        owner: impl std::fmt::Display,
    ) {
        if let (Some(scale), Some(current)) = (self.length_scale_mm, tolerance.as_mut()) {
            if crate::decode::build::units::scale_checked(current, scale).is_err() {
                *tolerance = None;
                self.push_loss(
                    crate::loss::CreoLossCode::GeometryLengthScaleOverflow.note(format!(
                        "{owner} tolerance overflows millimetres under the model length scale and was dropped"
                    )),
                );
            }
        }
    }

    pub(super) fn admit_vertex(&self, ir: &mut CadIr, mut vertex: Vertex) {
        let id = vertex.id.clone();
        self.scale_tolerance(&mut vertex.tolerance, format_args!("Vertex {id}"));
        ir.geometry.vertices.push(vertex);
    }

    /// Widens the tolerance of an admitted vertex to `gap`, in the source
    /// length unit.
    pub(super) fn widen_vertex(&self, vertex: &mut Vertex, gap: f64) {
        let mut widened = cadmpeg_ir::scalar::PositiveLength::new(gap);
        let id = vertex.id.clone();
        self.scale_tolerance(&mut widened, format_args!("Vertex {id} widened"));
        if let Some(widened) = widened {
            if vertex
                .tolerance
                .is_none_or(|stated| stated.get() < widened.get())
            {
                vertex.tolerance = Some(widened);
            }
        }
    }

    pub(super) fn admit_face(&self, ir: &mut CadIr, mut face: Face) {
        let id = face.id.clone();
        self.scale_tolerance(&mut face.tolerance, format_args!("Face {id}"));
        ir.geometry.faces.push(face);
    }

    pub(super) fn curve_geometry_by_id<'a>(
        &'a self,
        ir: &'a CadIr,
        curve_id: &CurveId,
    ) -> Option<&'a CurveGeometry> {
        if let Some(geometry) = self.curves.get(curve_id) {
            return Some(geometry);
        }
        let position = cached_index_position(
            &self.fallback_curve_indices,
            &ir.geometry.curves,
            |curve| curve.id.clone(),
            curve_id,
        )?;
        ir.geometry
            .curves
            .get(position)
            .map(|curve| &curve.geometry)
    }

    pub(super) fn surface_by_id<'a>(
        &'a self,
        ir: &'a CadIr,
        surface_id: &SurfaceId,
    ) -> Option<&'a Surface> {
        let position = cached_index_position(
            &self.fallback_surface_indices,
            &ir.geometry.surfaces,
            |surface| surface.id.clone(),
            surface_id,
        )?;
        ir.geometry.surfaces.get(position)
    }

    pub(super) fn procedural_surface_by_id<'a>(
        &'a self,
        ir: &'a CadIr,
        procedural_id: &cadmpeg_ir::ids::ProceduralSurfaceId,
    ) -> Option<&'a cadmpeg_ir::geometry::ProceduralSurface> {
        let position = cached_index_position(
            &self.fallback_procedural_surface_indices,
            &ir.geometry.procedural_surfaces,
            |procedural| procedural.id.clone(),
            procedural_id,
        )?;
        ir.geometry.procedural_surfaces.get(position)
    }

    pub(super) fn admit_edge(
        &mut self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        mut edge: Edge,
    ) -> Result<(), CodecError> {
        let id = edge.id.clone();
        self.scale_tolerance(&mut edge.tolerance, format_args!("Edge {id}"));
        let source_range = edge
            .param_range()
            .map(cadmpeg_ir::scalar::FiniteVector::get);
        if let (Some(scale), EdgeCarrier::Bounded(curve_id, interval)) =
            (self.length_scale_mm, &mut edge.carrier)
        {
            let parameter_scale = self
                .curve_geometry_by_id(ir, curve_id)
                .and_then(CurveGeometry::solved)
                .map(|geometry| {
                    crate::decode::build::units::curve_parameter_scale(ctx, geometry, scale)
                })
                .transpose()?
                .flatten();
            if let Some(parameter_scale) = parameter_scale {
                *interval = interval.scaled(parameter_scale).ok_or_else(|| {
                    CodecError::malformed("edge param_range must be finite and ordered")
                })?;
            }
        }
        if let Some(source_range) = source_range {
            if let Some(existing) = self.edge_parameter_ranges.get_mut(&edge.id) {
                *existing = source_range;
            } else {
                let id =
                    EdgeId::mint(edge.id.as_str().to_owned()).map_err(CodecError::malformed)?;
                self.edge_parameter_ranges.insert(id, source_range);
            }
        }
        ir.geometry.edges.push(edge);
        Ok(())
    }

    pub(super) fn source_edge_parameter_range(&self, edge: &Edge) -> Option<[f64; 2]> {
        self.edge_parameter_ranges
            .get(&edge.id)
            .copied()
            .or_else(|| {
                edge.param_range()
                    .map(cadmpeg_ir::scalar::FiniteVector::get)
            })
    }

    pub(super) fn admit_coedge(
        &self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        mut coedge: Coedge,
    ) -> Result<(), CodecError> {
        if let (Some(scale), Some(use_curve)) = (self.length_scale_mm, &mut coedge.use_curve) {
            let parameter_scale = self
                .curve_geometry_by_id(ir, &use_curve.curve)
                .and_then(CurveGeometry::solved)
                .map(|geometry| {
                    crate::decode::build::units::curve_parameter_scale(ctx, geometry, scale)
                })
                .transpose()?
                .flatten();
            if let Some(parameter_scale) = parameter_scale {
                use_curve.parameter_range = use_curve
                    .parameter_range
                    .scaled(parameter_scale)
                    .ok_or_else(|| {
                        CodecError::malformed("parameter_range must be finite and ordered")
                    })?;
            }
        }
        ir.geometry.coedges.push(coedge);
        Ok(())
    }

    /// Admits a pcurve on the surface `surface_id`, or answers `false` and leaves
    /// it out where a coordinate has no finite value in millimetres.
    pub(super) fn admit_pcurve(
        &self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        pcurve: Pcurve,
        surface_id: &SurfaceId,
    ) -> Result<bool, CodecError> {
        let surface_pos = cached_index_position(
            &self.fallback_surface_indices,
            &ir.geometry.surfaces,
            |surface| surface.id.clone(),
            surface_id,
        )
        .ok_or_else(|| CodecError::malformed("Creo pcurve has no owning surface"))?;
        self.admit_pcurve_at(ctx, ir, pcurve, surface_pos)
    }

    /// [`Self::admit_pcurve`] with the positions of the model surfaces.
    pub(super) fn admit_pcurve_indexed(
        &self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        pcurve: Pcurve,
        surface_id: &SurfaceId,
        surfaces: &crate::uniqueness::ExactIdPositions,
    ) -> Result<bool, CodecError> {
        let surface_pos = surfaces
            .first(surface_id.as_str())
            .ok_or_else(|| CodecError::malformed("Creo pcurve has no owning surface"))?;
        self.admit_pcurve_at(ctx, ir, pcurve, surface_pos)
    }

    fn admit_pcurve_at(
        &self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        mut pcurve: Pcurve,
        surface_pos: usize,
    ) -> Result<bool, CodecError> {
        let scales = {
            let surface = ir
                .geometry
                .surfaces
                .get(surface_pos)
                .ok_or_else(|| CodecError::malformed("Creo pcurve has no owning surface"))?;
            self.length_scale_mm
                .map(|scale| {
                    crate::decode::build::units::surface_geometry_parameter_scales(
                        ctx, ir, surface, self, scale,
                    )
                })
                .transpose()?
                .flatten()
        };
        if let Some(scales) = scales {
            let Ok(geometry) = pcurve.geometry.scaled_coordinates_owned(ctx, scales)? else {
                return Ok(false);
            };
            pcurve.geometry = geometry;
        }
        ir.geometry.pcurves.push(pcurve);
        Ok(true)
    }

    pub(super) fn admit_procedural<
        P: cadmpeg_ir::brep::procedural::ProceduralConstruction
            + crate::decode::build::units::ScaledProceduralGeometry,
    >(
        &mut self,
        ir: &mut CadIr,
        owner: &<P::Carrier as cadmpeg_ir::brep::procedural::ProceduralCarrier>::Id,
        mut procedural: P,
    ) -> Result<(), CodecError> {
        if let Some(scale) = self.length_scale_mm {
            crate::decode::build::units::scale_procedural_geometry(&mut procedural, scale)?;
        }
        self.procedural_index
            .add(&mut ir.geometry, owner, procedural)?
            .map_err(CodecError::malformed)
    }

    #[cfg(test)]
    pub(super) fn record_surface(&mut self, surface: &Surface) {
        self.surfaces
            .insert(surface.id.clone(), surface.geometry.clone());
    }

    pub(super) fn surface_geometry<'a>(&'a self, surface: &'a Surface) -> &'a SurfaceGeometry {
        match self.surfaces.get(&surface.id) {
            Some(geometry) => geometry,
            None => &surface.geometry,
        }
    }

    /// The stored geometry of the visible surface `number`.
    pub(super) fn visible_surface<'a>(
        &'a self,
        ir: &'a CadIr,
        number: u32,
    ) -> Option<NamedSurfaces<&'a SurfaceGeometry>> {
        let surfaces = &ir.geometry.surfaces;
        let found = NamedSurfaces::find(surfaces, "creo:visibgeom:surface#", number)?;
        Some(found.map(|position| self.surface_geometry(&surfaces[position])))
    }

    /// The stored geometry of the surface under the visible face `number`.
    pub(super) fn visible_face_surface<'a>(
        &'a self,
        ir: &'a CadIr,
        number: u32,
    ) -> Option<&'a SurfaceGeometry> {
        let face = visible_face(ir, number)?;
        let surfaces = ir.geometry.surfaces.iter();
        let surface = exactly_one(surfaces.filter(|surface| surface.id == face.surface))?;
        Some(self.surface_geometry(surface))
    }

    /// The stored geometry of the only visible curve `number`.
    pub(super) fn visible_curve<'a>(
        &'a self,
        ir: &'a CadIr,
        number: u32,
    ) -> Option<&'a CurveGeometry> {
        let curve = exactly_one(ir.geometry.curves.iter().filter(|curve| {
            crate::identity::matches_numbered_identity(
                curve.id.as_str(),
                "creo:visibgeom:curve#",
                number,
            )
        }))?;
        Some(self.curve_geometry(curve))
    }
}

/// Index all visible faces by their numeric identity; repeated IDs map to `None`.
pub(super) fn visible_face_index(ir: &CadIr) -> BTreeMap<u32, Option<&Face>> {
    cadmpeg_core::decode::unique_btree_index(ir.geometry.faces.iter().filter_map(|face| {
        let number = crate::identity::numbered_identity(face.id.as_str(), "creo:visibgeom:face#")?;
        Some((number, face))
    }))
}

/// The only visible face `number`.
pub(super) fn visible_face(ir: &CadIr, number: u32) -> Option<&Face> {
    exactly_one(ir.geometry.faces.iter().filter(|face| {
        crate::identity::matches_numbered_identity(face.id.as_str(), "creo:visibgeom:face#", number)
    }))
}

fn visible_surface_ids(ids: &BTreeSet<SurfaceId>) -> impl Iterator<Item = u32> + '_ {
    ids.iter()
        .filter_map(|id| crate::identity::numbered_identity(id.as_str(), "creo:visibgeom:surface#"))
}

#[cfg(test)]
mod tests {
    use super::SourceUnitCarriers;
    use crate::decode::feature_record::FeatureRecord;
    use crate::decode::operation::Operation;
    use crate::decode::parameter::test_support::dimension;
    use crate::feature::definitions::DimensionValue;
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::geometry::helix::{HelixCurveConstruction, HelixFrame};
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::{
        Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry,
        SolvedSurfaceGeometry, Surface, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{CurveId, ProceduralCurveId, ProceduralSurfaceId, SurfaceId};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::products::Occurrence;
    use cadmpeg_ir::scalar::ParameterInterval;
    use cadmpeg_ir::scalar::{NonZeroLength, PositiveLength, PositiveReal};
    use cadmpeg_ir::topology::{
        Body, BodyKind, Coedge, CoedgeUseCurve, Edge, EdgeCarrier, Face, FaceLoops, Point, Sense,
        Vertex,
    };
    use cadmpeg_ir::transform::Transform;
    use cadmpeg_test_support::assembly::translation;
    use cadmpeg_test_support::ids::mint;

    #[test]
    fn a_carrier_conflict_names_the_surface_that_keeps_or_changes_its_carrier() {
        for first in ["plane_local_system", "first_instance_surface_prototype"] {
            let mut carriers = SourceUnitCarriers::default();
            let mut ir = CadIr::empty();
            let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
            for (height, tag) in [(0.0, first), (1.0, "protextrude_section_carrier")] {
                crate::decode::with_service_context(|ctx| {
                    carriers.admit_row_surface(
                        ctx,
                        &mut ir,
                        &mut annotations,
                        mint("creo:visibgeom:surface#7"),
                        SurfaceGeometry::Solved(crate::test_support::plane_geometry(
                            [0.0, 0.0, height],
                            [0.0, 0.0, 1.0],
                            [1.0, 0.0, 0.0],
                        )),
                        super::CarrierRecord {
                            section: "VisibGeom",
                            offset: 0,
                            tag,
                            object: format_args!("VisibGeom:7"),
                        },
                    )
                })
                .expect("carrier");
            }
            let losses = carriers.take_losses();
            assert_eq!(losses.len(), 1);
            assert_eq!(
                losses[0].code,
                crate::loss::CreoLossCode::SurfaceCarrierConflict.kind()
            );
            assert_eq!(
                losses[0].entity.as_deref(),
                Some("creo:visibgeom:surface#7")
            );
        }
    }

    fn record(id: &str, operation: Operation) -> FeatureRecord {
        FeatureRecord::new(
            cadmpeg_ir::design::ids::FeatureId::mint(format!("creo:test:feature#{id}"))
                .expect("identity grammar"),
            operation,
        )
    }

    fn at(x: f64, y: f64, z: f64) -> cadmpeg_ir::scalar::FinitePoint3 {
        cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(x, y, z)).expect("finite")
    }

    fn along_z() -> cadmpeg_ir::scalar::NonzeroVector3 {
        cadmpeg_ir::scalar::NonzeroVector3::new(Vector3::new(0.0, 0.0, 1.0)).expect("direction")
    }

    fn depth(value: f64) -> NonZeroLength {
        NonZeroLength::new(value).expect("nonzero length")
    }

    fn length(value: f64) -> PositiveLength {
        PositiveLength::new(value).expect("positive length")
    }

    fn operations(unit: f64) -> Vec<Operation> {
        use crate::decode::operation::{
            Chamfer, CoordinateFrame, Effect, Extrude, ExtrudeExtent, Faces, Helix, HelixAxis,
            Hole, HoleForm, HolePlacement, MirrorCopy, PlaneFrame, Profile, RevolutionAxis,
            Revolve, Round, Thicken, ThickenSide, Travel,
        };
        let turn = cadmpeg_ir::scalar::PositiveAngle::FULL_TURN;
        let extrude = |extent| {
            Operation::Extrude(Extrude {
                measured_from_section: false,
                profile: Profile::Unread,
                travel: Travel::Vector(along_z()),
                extent: Some(extent),
                effect: Effect::NewBody,
                solid: Some(cadmpeg_ir::design::options::BodyForm::Solid),
            })
        };
        let hole = |placement, form| {
            Operation::Hole(Hole {
                entry: None,
                placements: vec![placement],
                direction_from_axis: false,
                form,
                diameter: Some(length(unit)),
                depth: Some(depth(unit)),
                flat_bottom: true,
                extent: crate::decode::operation::HoleExtent::Stored,
            })
        };
        let helix = |axis| {
            Operation::Helix(Helix {
                axis,
                revolutions: PositiveReal::new(3.0).expect("positive"),
                start_angle: cadmpeg_ir::scalar::Angle::new(1.0).expect("finite"),
                clockwise: false,
            })
        };
        let x = Vector3::new(1.0, 0.0, 0.0);
        let y = Vector3::new(0.0, 1.0, 0.0);
        let z = Vector3::new(0.0, 0.0, 1.0);
        vec![
            Operation::DatumPlane(PlaneFrame::new(at(unit, 0.0, 0.0).get(), z, x)),
            Operation::CoordinateSystem(CoordinateFrame::new(at(unit, 0.0, 0.0).get(), x, y, z)),
            Operation::MirrorCopy(MirrorCopy {
                source: cadmpeg_ir::design::ids::FeatureId::mint("creo:test:feature#7".to_owned())
                    .expect("identity grammar"),
                plane_feature: None,
                plane: PlaneFrame::new(at(0.0, 0.0, unit).get(), z, x),
                profile: Profile::Unread,
            }),
            extrude(ExtrudeExtent::OneSided(depth(unit))),
            extrude(ExtrudeExtent::Symmetric(depth(unit))),
            extrude(ExtrudeExtent::TwoSided {
                first: depth(unit),
                second: depth(unit),
            }),
            Operation::Revolve(Revolve {
                profile: Profile::Unread,
                axis: Some(RevolutionAxis {
                    origin: at(unit, 0.0, 0.0),
                    direction: along_z(),
                }),
                angle: Some(crate::decode::operation::RevolveAngle::OneSided(turn)),
                effect: Effect::Cut,
                solid: None,
            }),
            hole(
                HolePlacement::Directed {
                    position: at(0.0, unit, 0.0),
                    direction: along_z(),
                },
                HoleForm::Counterbore {
                    diameter: Some(length(2.0 * unit)),
                    depth: Some(length(unit)),
                },
            ),
            hole(
                HolePlacement::Axis {
                    origin: at(0.0, 0.0, unit),
                    axis: along_z(),
                },
                HoleForm::Simple,
            ),
            Operation::Round(Round {
                edges: crate::decode::operation::Edges::Unread,
                radius: Some(length(unit)),
            }),
            Operation::Chamfer(Chamfer {
                edges: crate::decode::operation::Edges::Unread,
                size: Some(crate::decode::operation::ChamferSize::Distances(
                    length(unit),
                    length(unit),
                )),
                reference: Faces::Unread,
            }),
            Operation::Shell {
                removed: Faces::Unread,
                removed_from_reference: false,
                thickness: Some(length(unit)),
                side: Some(cadmpeg_ir::design::options::WallSide::Inside),
            },
            Operation::Thicken(Thicken {
                faces: Faces::Unread,
                offset: Some((length(unit), ThickenSide::Forward)),
            }),
            helix(HelixAxis::Placed {
                origin: at(unit, 0.0, 0.0),
                direction: along_z(),
                reference: cadmpeg_ir::scalar::NonzeroVector3::new(Vector3::new(1.0, 0.0, 0.0))
                    .expect("direction"),
                radius: length(unit),
                pitch: depth(unit),
            }),
            helix(HelixAxis::Native {
                radius: length(unit),
                rise: cadmpeg_ir::scalar::Length::new(unit).expect("finite"),
            }),
        ]
    }

    #[test]
    fn every_operation_length_is_in_millimeters_at_feature_admission() {
        let mut carriers = SourceUnitCarriers::new(PositiveReal::new(25.4));
        for (index, operation) in operations(2.0).into_iter().enumerate() {
            carriers.admit_feature(record(&index.to_string(), operation));
        }
        let admitted = carriers
            .features()
            .iter()
            .map(|feature| feature.operation.clone())
            .collect::<Vec<_>>();
        assert_eq!(admitted, operations(50.8));
    }

    #[test]
    fn feature_length_overflow_drops_value_and_charges_loss() {
        let mut carriers = SourceUnitCarriers::new(PositiveReal::new(25.4));
        carriers.admit_feature(record(
            "1",
            Operation::Round(crate::decode::operation::Round {
                edges: crate::decode::operation::Edges::Unread,
                radius: Some(length(f64::MAX)),
            }),
        ));
        assert_eq!(carriers.features().len(), 1);
        assert!(matches!(
            carriers.features()[0].operation,
            Operation::Round(crate::decode::operation::Round { radius: None, .. })
        ));
        let losses = carriers.take_losses();
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            crate::loss::CreoLossCode::GeometryLengthScaleOverflow.kind()
        );
    }

    #[test]
    fn tolerance_overflow_drops_tolerance_and_charges_loss() {
        let carriers = SourceUnitCarriers::new(PositiveReal::new(25.4));
        let mut tolerance = Some(length(f64::MAX));
        carriers.scale_tolerance(&mut tolerance, "vertex");
        assert_eq!(tolerance, None);
        let losses = carriers.take_losses();
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            crate::loss::CreoLossCode::GeometryLengthScaleOverflow.kind()
        );
    }

    #[test]
    fn surface_geometries_agree_ignores_station_offsets_and_cone_rounding() {
        let plane = |x: f64, z: f64| {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    cadmpeg_ir::math::Point3::new(x, 0.0, z),
                    cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                    cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                )
                .expect("plane"),
            ))
        };
        assert!(super::surface_geometries_agree(
            &plane(0.0, 5.0),
            &plane(42.0, 5.0)
        ));
        assert!(!super::surface_geometries_agree(
            &plane(0.0, 5.0),
            &plane(0.0, 6.0)
        ));
        let cylinder = |z: f64, r: f64| {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                    cadmpeg_ir::math::Point3::new(1.0, 2.0, z),
                    cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                    cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                    r,
                )
                .expect("cylinder"),
            ))
        };
        assert!(super::surface_geometries_agree(
            &cylinder(0.0, 3.0),
            &cylinder(10.0, 3.0)
        ));
        assert!(!super::surface_geometries_agree(
            &cylinder(0.0, 3.0),
            &cylinder(0.0, 4.0)
        ));
        let cone_along = |axis: f64, z: f64, radius: f64, half_angle: f64| {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
                cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
                    cadmpeg_ir::math::Point3::new(0.0, 0.0, z),
                    cadmpeg_ir::math::Vector3::new(0.0, 0.0, axis),
                    cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                    radius,
                    1.0,
                    half_angle,
                )
                .expect("cone"),
            ))
        };
        let cone = |z, radius, half_angle| cone_along(1.0, z, radius, half_angle);
        assert!(super::surface_geometries_agree(
            &cone(0.0, 2.0, 0.5),
            &cone(0.0, 2.0 + 1.0e-15, 0.5 + 1.0e-15)
        ));
        assert!(super::surface_geometries_agree(
            &cone(0.0, 2.0, 0.5),
            &cone(4.0, 2.0 + 4.0 * 0.5_f64.tan(), 0.5)
        ));
        assert!(!super::surface_geometries_agree(
            &cone(0.0, 2.0, 0.5),
            &cone(0.0, 3.0, 0.5)
        ));
        assert!(super::surface_geometries_agree(
            &cone(3.0, 0.0, 0.5),
            &cone_along(-1.0, 3.0, 0.0, 0.5)
        ));
        assert!(!super::surface_geometries_agree(
            &cone(0.0, 2.0, 0.5),
            &cone_along(-1.0, 0.0, 2.0, 0.5)
        ));
    }

    #[test]
    fn nonvisible_plane_frame_drains_refusal_loss_into_carriers() {
        let mut novis_geom = b"srf_array\0\xf8\x01".to_vec();
        novis_geom.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0, 0x0f, 0xe3]);
        novis_geom.extend_from_slice(b"crv_array\0\xf3\xf8\0");
        let mut scan = crate::container::scan_bytes_ok(crate::test_support::build_prt(
            "nonvis-loss",
            &[("NovisGeom", novis_geom)],
        ));
        scan.framing.layout = crate::container::Layout::Nd;
        let section = scan
            .framing
            .sections
            .iter()
            .find(|section| section.name() == "NovisGeom")
            .expect("NovisGeom section");
        let section_offset = section.offset();
        let payload = scan
            .framing
            .data
            .get(section.offset()..section.end())
            .expect("NovisGeom payload");
        let (local_row, end) = crate::surface::counted_row_bounds(payload)
            .into_iter()
            .next()
            .expect("counted row");
        assert!(local_row.offset + 1 < end);
        let row_offset = section_offset + local_row.offset;
        let record_offset = row_offset + 1;
        if !scan
            .surfaces
            .nonvisible_rows
            .iter()
            .any(|row| row.id == 7 && row.offset == row_offset)
        {
            let mut row = crate::test_support::surface_row(
                7,
                crate::surface::SurfaceKind::Plane,
                4,
                row_offset,
            );
            row.offset = row_offset;
            scan.surfaces.nonvisible_rows.push(row);
        }
        scan.surfaces
            .nonvisible_prototype_records
            .push(crate::surface::SurfacePrototypeRecord {
                family: crate::surface::SurfacePrototypeFamily::Plane,
                offset: record_offset,
                parameters: vec![crate::surface::SurfaceNamedParameter {
                    name: "local_sys".to_owned(),
                    value: crate::surface::SurfaceNamedValue::Opaque(Vec::new()),
                    body: vec![
                        0xf9, 4, 3, 0x0f, 0x18, 0xe6, 0x0f, 0x18, 0x10, 0x18, 0x2f, 0, 0, 0x2f, 8,
                        0, 0x2f, 0x10, 0, 0x18,
                    ],
                    value_offset: record_offset,
                    offset: record_offset,
                }],
            });
        let carriers = SourceUnitCarriers::default();
        let frame = crate::decode::with_service_context(|ctx| {
            carriers.nonvisible_plane_frame(ctx, &scan, 7)
        })
        .expect("nonvisible plane frame lookup");
        assert!(frame.is_none());
        let losses = carriers.take_losses();
        assert!(
            losses.iter().any(|loss| {
                loss.code == crate::loss::CreoLossCode::PrototypeLocalSystemUnresolved.kind()
            }),
            "expected PrototypeLocalSystemUnresolved, got {:?}",
            losses.iter().map(|l| &l.code).collect::<Vec<_>>()
        );
    }

    #[test]
    fn parameter_length_overflow_drops_value_and_keeps_good_parameter() {
        let mut carriers = SourceUnitCarriers::new(PositiveReal::new(1000.0));
        carriers.admit_parameter(dimension(1, DimensionValue::Resolved(1.0e306)));
        carriers.admit_parameter(dimension(2, DimensionValue::Resolved(0.05)));
        assert_eq!(carriers.parameters().len(), 2);
        assert_eq!(carriers.parameters()[0].reading, None);
        assert!(carriers.parameters()[1].reading.is_some());
        let losses = carriers.take_losses();
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            crate::loss::CreoLossCode::GeometryLengthScaleOverflow.kind()
        );
    }

    #[test]
    fn positional_torus_frame_replaces_disagreeing_prototype_and_charges_loss() {
        let torus_at = |x: f64| {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
                cadmpeg_ir::geometry::analytic::TorusSurface::try_new(
                    cadmpeg_ir::math::Point3::new(x, 0.0, 0.0),
                    cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                    cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                    10.0,
                    2.0,
                )
                .expect("torus"),
            ))
        };
        let id = mint::<SurfaceId>("creo:visibgeom:surface#7");
        let mut ir = CadIr::empty();
        let mut annotations = cadmpeg_ir::AnnotationBuilder::default();
        let mut carriers = SourceUnitCarriers::default();
        crate::decode::with_service_context(|ctx| {
            assert!(carriers
                .admit_row_surface(
                    ctx,
                    &mut ir,
                    &mut annotations,
                    id.clone(),
                    torus_at(0.0),
                    super::CarrierRecord {
                        section: "VisibGeom",
                        offset: 0,
                        tag: "first_instance_surface_prototype",
                        object: format_args!("VisibGeom:7"),
                    },
                )
                .expect("prototype admitted"));
            assert!(carriers
                .admit_row_surface(
                    ctx,
                    &mut ir,
                    &mut annotations,
                    id.clone(),
                    torus_at(5.0),
                    super::CarrierRecord {
                        section: "VisibGeom",
                        offset: 1,
                        tag: "positional_torus_frame",
                        object: format_args!("VisibGeom:7"),
                    },
                )
                .expect("positional torus replaces prototype"));
        });
        assert_eq!(ir.geometry.surfaces.len(), 1);
        assert_eq!(ir.geometry.surfaces[0].geometry, torus_at(5.0));
        let losses = carriers.take_losses();
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            crate::loss::CreoLossCode::SurfaceCarrierConflict.kind()
        );
    }

    fn source_occurrence(transform: Transform) -> Occurrence {
        Occurrence::new(
            mint::<cadmpeg_ir::ids::OccurrenceId>("creo:test:occurrence#0"),
            mint::<cadmpeg_ir::ids::ProductDefinitionId>("creo:test:product#0"),
            Some(transform),
        )
    }

    #[test]
    fn product_transform_translations_are_in_millimeters_at_admission() {
        let mut ir = CadIr::empty();
        let carriers = SourceUnitCarriers::new(PositiveReal::new(25.4));
        {
            carriers.admit_body(
                &mut ir,
                Body {
                    transform: Some(translation(1.0, 0.0, 0.0)),
                    ..Body::new(
                        mint::<cadmpeg_ir::ids::BodyId>("creo:test:body#0"),
                        BodyKind::Solid,
                    )
                },
            )
        }
        .expect("body admission");
        { carriers.admit_occurrence(&mut ir, source_occurrence(translation(2.0, 0.0, 0.0))) }
            .expect("occurrence admission");
        assert_eq!(
            ir.geometry.bodies[0]
                .transform
                .expect("body transform")
                .affine_rows()[0][3],
            25.4
        );
        assert_eq!(
            ir.model.occurrences[0]
                .transform
                .expect("occurrence transform")
                .affine_rows()[0][3],
            50.8
        );
    }

    #[test]
    fn product_transform_translation_overflow_refuses_before_admission() {
        let mut ir = CadIr::empty();
        let carriers = SourceUnitCarriers::new(PositiveReal::new(1000.0));
        let error = {
            carriers.admit_occurrence(&mut ir, source_occurrence(translation(f64::MAX, 0.0, 0.0)))
        }
        .expect_err("a non-finite translation has no transform");
        assert!(matches!(error, CodecError::Malformed(_)), "{error}");
        assert!(
            error.to_string().contains("transform translation"),
            "{error}"
        );
        assert!(ir.model.occurrences.is_empty());
    }

    #[test]
    fn scaled_cylinder_radius_overflow_refuses_unrepresentable_ir() {
        let geometry = cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            f64::MAX,
        )
        .expect("finite source cylinder");
        let surface = Surface::new(
            mint::<SurfaceId>("creo:visibgeom:surface#1"),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(geometry)),
        );
        let mut ir = CadIr::empty();
        let mut source_carriers = SourceUnitCarriers::new(PositiveReal::new(25.4));
        let error = crate::decode::with_service_context(|ctx| {
            source_carriers.admit_surface(ctx, &mut ir, surface)
        })
        .expect_err("millimeter radius cannot be represented");
        assert!(matches!(error, CodecError::Malformed(_)), "{error}");
        assert!(ir.geometry.surfaces.is_empty());
    }

    #[test]
    fn scaled_line_origin_overflow_refuses_unrepresentable_ir() {
        let geometry = cadmpeg_ir::geometry::analytic::LineCurve::try_new(
            Point3::new(f64::MAX, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("finite source line");
        let curve = Curve::new(
            mint::<CurveId>("creo:visibgeom:curve#1"),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(geometry)),
        );
        let mut ir = CadIr::empty();
        let mut source_carriers = SourceUnitCarriers::new(PositiveReal::new(25.4));
        let error = crate::decode::with_service_context(|ctx| {
            source_carriers.admit_curve(ctx, &mut ir, curve)
        })
        .expect_err("millimeter origin cannot be represented");
        assert!(matches!(error, CodecError::Malformed(_)), "{error}");
        assert!(ir.geometry.curves.is_empty());
    }

    #[test]
    fn extrusion_construction_direction_is_in_millimeters_at_attachment() {
        let surface_id = mint::<SurfaceId>("creo:visibgeom:surface#1");
        let surface = Surface::new(
            surface_id.clone(),
            SurfaceGeometry::Solved(crate::test_support::plane_geometry(
                [0.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                [1.0, 0.0, 0.0],
            )),
        );
        let mut ir = CadIr::empty();
        let scale = PositiveReal::new(25.4).expect("inch scale");
        let mut source_carriers = SourceUnitCarriers::new(Some(scale));
        crate::decode::with_service_context(|ctx| {
            source_carriers.admit_surface(ctx, &mut ir, surface)
        })
        .expect("surface admission");
        let procedural = ProceduralSurface::new(
            mint::<ProceduralSurfaceId>("creo:visibgeom:extrusion#1"),
            ProceduralSurfaceDefinition::Extrusion(
                cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction::try_new(
                    mint::<CurveId>("creo:visibgeom:curve#1"),
                    None,
                    Vector3::new(0.0, 0.0, 1.0),
                    None,
                    None,
                )
                .expect("valid extrusion fixture"),
            ),
            None,
        );
        source_carriers
            .admit_procedural(&mut ir, &surface_id, procedural)
            .expect("procedural attachment");
        let ProceduralSurfaceDefinition::Extrusion(construction) =
            ir.geometry.procedural_surfaces[0].definition()
        else {
            panic!("procedural construction changed family");
        };
        assert_eq!(construction.direction().get(), Vector3::new(0.0, 0.0, 25.4));
        let ProceduralSurfaceDefinition::Extrusion(construction) =
            ir.geometry.procedural_surfaces[0].definition()
        else {
            panic!("procedural construction changed family");
        };
        assert_eq!(construction.direction().get(), Vector3::new(0.0, 0.0, 25.4));
    }

    #[test]
    fn procedural_surface_without_owner_is_malformed_at_attachment() {
        let mut ir = CadIr::empty();
        let mut source_carriers = SourceUnitCarriers::new(PositiveReal::new(25.4));
        let error = (source_carriers.admit_procedural(
            &mut ir,
            &mint::<SurfaceId>("creo:visibgeom:surface#1"),
            ProceduralSurface::new(
                mint::<ProceduralSurfaceId>("creo:visibgeom:extrusion#1"),
                ProceduralSurfaceDefinition::Extrusion(
                    cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction::try_new(
                        mint::<CurveId>("creo:visibgeom:curve#1"),
                        None,
                        Vector3::new(0.0, 0.0, 1.0),
                        None,
                        None,
                    )
                    .expect("valid extrusion fixture"),
                ),
                None,
            ),
        ))
        .expect_err("missing owner must refuse attachment");
        assert!(matches!(error, CodecError::Malformed(_)), "{error}");
        assert!(ir.geometry.procedural_surfaces.is_empty());
    }

    #[test]
    fn helix_construction_lengths_are_in_millimeters_at_attachment() {
        let curve_id = mint::<CurveId>("creo:depdb:curve#1");
        let mut ir = CadIr::empty();
        let mut source_carriers = SourceUnitCarriers::new(PositiveReal::new(25.4));
        crate::decode::with_service_context(|ctx| {
            source_carriers.admit_curve(
                ctx,
                &mut ir,
                Curve::new(
                    curve_id.clone(),
                    CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
                ),
            )
        })
        .expect("curve admission");
        source_carriers
            .admit_procedural(
                &mut ir,
                &curve_id,
                ProceduralCurve::new(
                    mint::<ProceduralCurveId>("creo:depdb:helix#1"),
                    ProceduralCurveDefinition::Helix(
                        HelixCurveConstruction::try_new(
                            [0.0, 1.0],
                            HelixFrame {
                                center: Point3::new(1.0, 0.0, 0.0),
                                major: Vector3::new(1.0, 0.0, 0.0),
                                minor: Vector3::new(0.0, 1.0, 0.0),
                                pitch: Vector3::new(0.0, 0.0, 1.0),
                                axis: Vector3::new(0.0, 0.0, 1.0),
                            },
                            0.0,
                            None,
                        )
                        .expect("valid helix"),
                    ),
                ),
            )
            .expect("helix attachment");
        let ProceduralCurveDefinition::Helix(helix) = ir.geometry.procedural_curves[0].definition()
        else {
            panic!("helix construction changed family");
        };
        assert_eq!(helix.center().get(), Point3::new(25.4, 0.0, 0.0));
        assert_eq!(helix.pitch().get(), Vector3::new(0.0, 0.0, 25.4));
    }

    #[test]
    fn topological_point_is_in_millimeters_at_admission() {
        let mut ir = CadIr::empty();
        let mut source_carriers = SourceUnitCarriers::new(PositiveReal::new(25.4));
        let point = Point::new(
            mint::<cadmpeg_ir::ids::PointId>("creo:visibgeom:point#1"),
            cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(1.0, 0.0, 0.0))
                .expect("finite source point"),
            None,
        );
        source_carriers
            .admit_point(&mut ir, point)
            .expect("point admission");
        assert_eq!(
            ir.geometry.points[0].position().get(),
            Point3::new(25.4, 0.0, 0.0)
        );
    }

    #[test]
    fn bounded_line_edge_range_is_in_millimeters_at_admission() {
        let mut ir = CadIr::empty();
        let mut source_carriers = SourceUnitCarriers::new(PositiveReal::new(25.4));
        let curve_id = mint::<CurveId>("creo:visibgeom:curve#1");
        crate::decode::with_service_context(|ctx| {
            source_carriers.admit_curve(
                ctx,
                &mut ir,
                Curve::new(
                    curve_id.clone(),
                    CurveGeometry::Solved(SolvedCurveGeometry::Line(
                        cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                            Point3::new(0.0, 0.0, 0.0),
                            Vector3::new(1.0, 0.0, 0.0),
                        )
                        .expect("source line"),
                    )),
                ),
            )
        })
        .expect("curve admission");
        let vertex = mint::<cadmpeg_ir::ids::VertexId>("creo:visibgeom:vertex#1");
        let edge = Edge {
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(vertex.clone(), vertex)),
            tolerance: cadmpeg_ir::scalar::PositiveLength::new(0.1),
            ..Edge::new(
                mint::<cadmpeg_ir::ids::EdgeId>("creo:visibgeom:edge#1"),
                EdgeCarrier::new(Some(curve_id), Some([0.0, 2.0])).expect("bounded line"),
            )
        };
        crate::decode::with_service_context(|ctx| source_carriers.admit_edge(ctx, &mut ir, edge))
            .expect("edge admission");
        assert_eq!(
            ir.geometry.edges[0]
                .param_range()
                .map(cadmpeg_ir::scalar::FiniteVector::get),
            Some([0.0, 50.8])
        );
        assert_eq!(
            source_carriers.source_edge_parameter_range(&ir.geometry.edges[0]),
            Some([0.0, 2.0])
        );
        assert_eq!(
            ir.geometry.edges[0]
                .tolerance
                .map(cadmpeg_ir::scalar::PositiveLength::get),
            Some(2.54)
        );
    }

    fn source_line_for_range_tests() -> (CadIr, SourceUnitCarriers, CurveId) {
        let mut ir = CadIr::empty();
        let mut source_carriers = SourceUnitCarriers::new(PositiveReal::new(25.4));
        let curve_id = mint::<CurveId>("creo:visibgeom:curve#1");
        crate::decode::with_service_context(|ctx| {
            source_carriers.admit_curve(
                ctx,
                &mut ir,
                Curve::new(
                    curve_id.clone(),
                    CurveGeometry::Solved(SolvedCurveGeometry::Line(
                        cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                            Point3::new(0.0, 0.0, 0.0),
                            Vector3::new(1.0, 0.0, 0.0),
                        )
                        .expect("source line"),
                    )),
                ),
            )
        })
        .expect("curve admission");
        (ir, source_carriers, curve_id)
    }

    #[test]
    fn bounded_line_edge_range_overflow_refuses_at_admission() {
        let (mut ir, mut source_carriers, curve_id) = source_line_for_range_tests();
        let vertex = mint::<cadmpeg_ir::ids::VertexId>("creo:visibgeom:vertex#1");
        let error = crate::decode::with_service_context(|ctx| {
            source_carriers.admit_edge(
                ctx,
                &mut ir,
                Edge {
                    ends: Some(cadmpeg_ir::topology::EdgeEnds::new(vertex.clone(), vertex)),
                    ..Edge::new(
                        mint::<cadmpeg_ir::ids::EdgeId>("creo:visibgeom:edge#1"),
                        EdgeCarrier::new(Some(curve_id), Some([0.0, f64::MAX]))
                            .expect("finite source range"),
                    )
                },
            )
        })
        .expect_err("millimeter range overflows");
        assert!(matches!(error, CodecError::Malformed(_)), "{error}");
        assert!(ir.geometry.edges.is_empty());
    }

    #[test]
    fn coedge_line_use_range_overflow_refuses_at_admission() {
        crate::decode::with_service_context(|ctx| {
            let (mut ir, source_carriers, curve_id) = source_line_for_range_tests();
            let coedge_id = mint::<cadmpeg_ir::ids::CoedgeId>("creo:visibgeom:coedge#1");
            let error = source_carriers
                .admit_coedge(
                    ctx,
                    &mut ir,
                    Coedge {
                        use_curve: Some(CoedgeUseCurve {
                            curve: curve_id,
                            parameter_range: ParameterInterval::try_from([0.0, f64::MAX])
                                .expect("finite source interval"),
                        }),
                        ..Coedge::new(
                            coedge_id.clone(),
                            mint::<cadmpeg_ir::ids::LoopId>("creo:visibgeom:loop#1"),
                            mint::<cadmpeg_ir::ids::EdgeId>("creo:visibgeom:edge#1"),
                            coedge_id,
                            Sense::Forward,
                        )
                    },
                )
                .expect_err("millimeter use range overflows");
            assert!(matches!(error, CodecError::Malformed(_)), "{error}");
            assert!(ir.geometry.coedges.is_empty());
        });
    }

    #[test]
    fn a_source_distance_is_stated_in_millimetres() {
        let inch = SourceUnitCarriers::new(PositiveReal::new(25.4));
        assert!((inch.millimetres(0.5) - 12.7).abs() <= 1.0e-12);
        let millimetre = SourceUnitCarriers::new(PositiveReal::new(1.0));
        assert!((millimetre.millimetres(0.5) - 0.5).abs() <= 1.0e-12);
        assert!((SourceUnitCarriers::default().millimetres(0.5) - 0.5).abs() <= 1.0e-12);
    }

    #[test]
    fn vertex_face_tolerances_and_coedge_line_range_are_in_millimeters_at_admission() {
        crate::decode::with_service_context(|ctx| {
            let mut ir = CadIr::empty();
            let mut source_carriers = SourceUnitCarriers::new(PositiveReal::new(25.4));
            let curve_id = mint::<CurveId>("creo:visibgeom:curve#1");
            crate::decode::with_service_context(|ctx| {
                source_carriers.admit_curve(
                    ctx,
                    &mut ir,
                    Curve::new(
                        curve_id.clone(),
                        CurveGeometry::Solved(SolvedCurveGeometry::Line(
                            cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                                Point3::new(0.0, 0.0, 0.0),
                                Vector3::new(1.0, 0.0, 0.0),
                            )
                            .expect("source line"),
                        )),
                    ),
                )
            })
            .expect("curve admission");
            source_carriers.admit_vertex(
                &mut ir,
                Vertex {
                    tolerance: cadmpeg_ir::scalar::PositiveLength::new(0.5),
                    ..Vertex::new(
                        mint::<cadmpeg_ir::ids::VertexId>("creo:visibgeom:vertex#1"),
                        mint::<cadmpeg_ir::ids::PointId>("creo:visibgeom:point#1"),
                    )
                },
            );
            source_carriers.admit_face(
                &mut ir,
                Face {
                    tolerance: cadmpeg_ir::scalar::PositiveLength::new(0.25),
                    ..Face::new(
                        mint::<cadmpeg_ir::ids::FaceId>("creo:visibgeom:face#1"),
                        mint::<cadmpeg_ir::ids::ShellId>("creo:visibgeom:shell#1"),
                        mint::<SurfaceId>("creo:visibgeom:surface#1"),
                        Sense::Forward,
                        FaceLoops::unspecified(Vec::new()),
                    )
                },
            );
            let coedge_id = mint::<cadmpeg_ir::ids::CoedgeId>("creo:visibgeom:coedge#1");
            source_carriers
                .admit_coedge(
                    ctx,
                    &mut ir,
                    Coedge {
                        use_curve: Some(CoedgeUseCurve {
                            curve: curve_id,
                            parameter_range: ParameterInterval::try_from([1.0, 2.0])
                                .expect("bounded source interval"),
                        }),
                        ..Coedge::new(
                            coedge_id.clone(),
                            mint::<cadmpeg_ir::ids::LoopId>("creo:visibgeom:loop#1"),
                            mint::<cadmpeg_ir::ids::EdgeId>("creo:visibgeom:edge#1"),
                            coedge_id,
                            Sense::Forward,
                        )
                    },
                )
                .expect("coedge admission");
            assert_eq!(
                ir.geometry.vertices[0]
                    .tolerance
                    .map(cadmpeg_ir::scalar::PositiveLength::get),
                Some(12.7)
            );
            assert_eq!(
                ir.geometry.faces[0]
                    .tolerance
                    .map(cadmpeg_ir::scalar::PositiveLength::get),
                Some(6.35)
            );
            assert_eq!(
                ir.geometry.coedges[0]
                    .use_curve
                    .as_ref()
                    .map(|use_curve| use_curve.parameter_range.endpoints()),
                Some([25.4, 50.8])
            );
        });
    }

    #[test]
    fn topology_tolerance_overflow_refuses_at_admission() {
        {
            let mut ir = CadIr::empty();
            let source_carriers = SourceUnitCarriers::new(PositiveReal::new(25.4));
            source_carriers.admit_vertex(
                &mut ir,
                Vertex {
                    tolerance: cadmpeg_ir::scalar::PositiveLength::new(f64::MAX),
                    ..Vertex::new(
                        mint::<cadmpeg_ir::ids::VertexId>("creo:visibgeom:vertex#1"),
                        mint::<cadmpeg_ir::ids::PointId>("creo:visibgeom:point#1"),
                    )
                },
            );
            assert_eq!(ir.geometry.vertices.len(), 1);
            assert_eq!(ir.geometry.vertices[0].tolerance, None);
            let losses = source_carriers.take_losses();
            assert_eq!(losses.len(), 1);
            assert_eq!(
                losses[0].code,
                crate::loss::CreoLossCode::GeometryLengthScaleOverflow.kind()
            );
        };
    }

    fn surface_one_line_pcurve(
        origin: [f64; 2],
        direction: [f64; 2],
    ) -> cadmpeg_ir::geometry::pcurve::Pcurve {
        cadmpeg_ir::geometry::pcurve::Pcurve {
            id: mint::<cadmpeg_ir::ids::PcurveId>("creo:visibgeom:pcurve#1"),
            geometry: cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(
                cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                    cadmpeg_ir::math::Point2::new(origin[0], origin[1]),
                    cadmpeg_ir::math::Point2::new(direction[0], direction[1]),
                )
                .expect("finite source pcurve"),
            ),
            metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::general(None, None, None),
        }
    }

    #[track_caller]
    fn admit_inch_plane_pcurve(origin: [f64; 2], direction: [f64; 2]) -> (CadIr, bool) {
        let mut ir = CadIr::empty();
        let mut source_carriers = SourceUnitCarriers::new(PositiveReal::new(25.4));
        let surface = crate::test_support::xy_plane_surface(1);
        let surface_id = surface.id.clone();
        crate::decode::with_service_context(|ctx| {
            source_carriers.admit_surface(ctx, &mut ir, surface)
        })
        .expect("surface admission");
        let result = crate::decode::with_service_context(|ctx| {
            source_carriers.admit_pcurve(
                ctx,
                &mut ir,
                surface_one_line_pcurve(origin, direction),
                &surface_id,
            )
        })
        .expect("a pcurve with an owning surface");
        (ir, result)
    }

    #[test]
    fn plane_pcurve_coordinates_are_in_millimeters_at_admission() {
        let (ir, result) = admit_inch_plane_pcurve([1.0, 2.0], [1.0, 0.0]);
        assert!(result);
        let cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(line) =
            &ir.geometry.pcurves[0].geometry
        else {
            panic!("pcurve changed family");
        };
        assert_eq!(
            line.origin().get(),
            cadmpeg_ir::math::Point2::new(25.4, 50.8)
        );
    }

    #[test]
    fn pcurve_without_owning_surface_is_malformed_at_admission() {
        crate::decode::with_service_context(|ctx| {
            let mut ir = CadIr::empty();
            let source_carriers = SourceUnitCarriers::new(PositiveReal::new(25.4));
            let error = source_carriers
                .admit_pcurve(
                    ctx,
                    &mut ir,
                    surface_one_line_pcurve([1.0, 2.0], [1.0, 0.0]),
                    &mint::<SurfaceId>("creo:visibgeom:surface#1"),
                )
                .expect_err("pcurve has no owning surface");
            assert!(matches!(error, CodecError::Malformed(_)), "{error}");
            assert!(ir.geometry.pcurves.is_empty());
        });
    }

    #[test]
    fn plane_pcurve_with_an_overflowing_coordinate_is_left_out() {
        let (ir, result) = admit_inch_plane_pcurve([f64::MAX, 0.0], [0.0, 1.0]);
        assert!(!result);
        assert!(ir.geometry.pcurves.is_empty());
    }

    #[test]
    fn admit_pcurve_caches_fallback_surface_index() {
        crate::decode::with_service_context(|ctx| {
            let mut ir = CadIr::empty();
            let surface_id = mint::<SurfaceId>("creo:visibgeom:surface#1");
            ir.geometry.surfaces.push(Surface::new(
                surface_id.clone(),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                    cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                        Point3::new(0.0, 0.0, 0.0),
                        Vector3::new(0.0, 0.0, 1.0),
                        Vector3::new(1.0, 0.0, 0.0),
                    )
                    .expect("plane"),
                )),
            ));
            let source_carriers = SourceUnitCarriers::new(PositiveReal::new(25.4));
            assert!(source_carriers.fallback_surface_indices.borrow().is_none());
            let _ = source_carriers
                .admit_pcurve(
                    ctx,
                    &mut ir,
                    surface_one_line_pcurve([1.0, 2.0], [1.0, 0.0]),
                    &surface_id,
                )
                .expect("admit pcurve");
            assert!(
                source_carriers.fallback_surface_indices.borrow().is_some(),
                "expected admit_pcurve to populate cached fallback_surface_indices"
            );
        });
    }
}
