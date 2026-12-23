// SPDX-License-Identifier: Apache-2.0
//! Source-unit geometry retained for analyses during IR construction.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{
    pcurve::Pcurve, Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, Surface,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, EdgeId, SurfaceId};
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::scalar::PositiveReal;
use cadmpeg_ir::topology::{Body, Coedge, Edge, EdgeCarrier, Face, Point, Vertex};
use cadmpeg_ir::transform::Transform;

use super::feature_record::FeatureRecord;
use super::operation::Operation;
use super::parameter::Parameter;
use super::section::Section;
use super::sketch_ids::sketch_feature_id;
use super::sketch_transfer::constraints::reconcile_constraint_parameter_reference;
use super::uniqueness::exactly_one;

#[derive(Default)]
pub(super) struct SourceUnitCarriers {
    procedural_index: cadmpeg_ir::document::procedural::ProceduralIndex,
    length_scale_mm: Option<PositiveReal>,
    surfaces: BTreeMap<SurfaceId, SurfaceGeometry>,
    topology_bound_planes: BTreeSet<SurfaceId>,
    topology_bound_cylinders: BTreeMap<SurfaceId, bool>,
    curves: BTreeMap<CurveId, CurveGeometry>,
    edge_parameter_ranges: BTreeMap<EdgeId, [f64; 2]>,
    sections: Vec<Section>,
    parameters: Vec<Parameter>,
    features: Vec<FeatureRecord>,
    body_prefix: (usize, bool),
}

impl SourceUnitCarriers {
    pub(super) fn new(length_scale_mm: Option<PositiveReal>) -> Self {
        Self {
            procedural_index: cadmpeg_ir::document::procedural::ProceduralIndex::default(),
            length_scale_mm: length_scale_mm.filter(|scale| scale.get() != 1.0),
            surfaces: BTreeMap::new(),
            topology_bound_planes: BTreeSet::new(),
            topology_bound_cylinders: BTreeMap::new(),
            curves: BTreeMap::new(),
            edge_parameter_ranges: BTreeMap::new(),
            sections: Vec::new(),
            parameters: Vec::new(),
            features: Vec::new(),
            body_prefix: (0, false),
        }
    }

    fn scale_product_translation(&self, transform: &mut Transform) -> Result<(), CodecError> {
        if let Some(scale) = self.length_scale_mm {
            *transform = transform.scaled_translation(scale).ok_or_else(|| {
                CodecError::NotImplemented(
                    "Creo product transform translation cannot be represented in millimeters"
                        .into(),
                )
            })?;
        }
        Ok(())
    }

    pub(super) fn admit_body(&self, ir: &mut CadIr, mut body: Body) -> Result<(), CodecError> {
        if let Some(transform) = body.transform.as_mut() {
            self.scale_product_translation(transform)?;
        }
        ir.geometry.bodies.push(body);
        Ok(())
    }

    pub(super) fn admit_occurrence(
        &self,
        ir: &mut CadIr,
        mut occurrence: Occurrence,
    ) -> Result<(), CodecError> {
        if let Some(transform) = occurrence.transform.as_mut() {
            self.scale_product_translation(transform)?;
        }
        ir.model.occurrences.push(occurrence);
        Ok(())
    }

    /// Adds the next feature of the file, whose operation is in the unit of
    /// the file.
    pub(super) fn admit_feature(&mut self, mut feature: FeatureRecord) -> Result<(), CodecError> {
        feature.operation = Operation::read(feature.operation, self.length_scale_mm)
            .map_err(Self::unrepresentable_length)?;
        self.features.push(feature);
        Ok(())
    }

    /// The features of the file, in their order.
    pub(super) fn features(&self) -> &[FeatureRecord] {
        &self.features
    }

    pub(super) fn features_mut(&mut self) -> &mut [FeatureRecord] {
        self.body_prefix = (0, false);
        &mut self.features
    }

    pub(super) fn prior_body(&self) -> bool {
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
        self.body_prefix = (self.features.len(), self.prior_body());
    }

    /// The features of the records, and the sketch feature of each section.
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

    /// The identities of the records.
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

    pub(super) fn admit_parameter(&mut self, parameter: Parameter) -> Result<(), CodecError> {
        let parameter = Parameter::read(parameter, self.length_scale_mm)?;
        self.parameters.push(parameter);
        Ok(())
    }

    /// The parameters of the file, in the order of their records.
    pub(super) fn parameters(&self) -> &[Parameter] {
        &self.parameters
    }

    fn unrepresentable_length(error: CodecError) -> CodecError {
        match error {
            CodecError::Malformed(message) => CodecError::NotImplemented(message),
            other => other,
        }
    }

    /// The file's length unit in millimetres, absent when it is the millimetre.
    pub(super) fn length_scale_mm(&self) -> Option<PositiveReal> {
        self.length_scale_mm
    }

    pub(super) fn admit_section(&mut self, section: Section) {
        self.sections.push(section);
    }

    /// The sections of the file, in the order of their records.
    pub(super) fn sections(&self) -> &[Section] {
        &self.sections
    }

    /// The section with an id, when the file states one.
    pub(super) fn section(&self, id: &SketchId) -> Option<&Section> {
        exactly_one(self.sections.iter().filter(|section| section.id == *id))
    }

    /// Ends the read of the sections' relations: a relation keeps only a
    /// parameter the file states.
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

    pub(super) fn mark_topology_bound_cylinder(&mut self, id: SurfaceId, reversed: bool) {
        self.topology_bound_cylinders.insert(id, reversed);
    }

    pub(super) fn topology_bound_cylinder_sense(&self, id: &SurfaceId) -> Option<bool> {
        self.topology_bound_cylinders.get(id).copied()
    }

    pub(super) fn admit_surface(
        &mut self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        mut surface: Surface,
    ) -> Result<(), CodecError> {
        let source_id =
            SurfaceId::mint(surface.id.as_str().to_owned()).map_err(CodecError::malformed)?;
        let source_geometry = surface.geometry.clone();
        if let (Some(scale), SurfaceGeometry::Solved(geometry)) =
            (self.length_scale_mm, &mut surface.geometry)
        {
            crate::decode::build::units::scale_surface_geometry(ctx, geometry, scale).map_err(
                |error| match error {
                    CodecError::Malformed(message) => CodecError::NotImplemented(message),
                    other => other,
                },
            )?;
        }
        self.surfaces.insert(source_id, source_geometry);
        ir.geometry.surfaces.push(surface);
        Ok(())
    }

    pub(super) fn replace_surface_geometry(
        &mut self,
        ctx: &DecodeContext<'_>,
        surface: &mut Surface,
        mut geometry: SurfaceGeometry,
    ) -> Result<(), CodecError> {
        let source_id =
            SurfaceId::mint(surface.id.as_str().to_owned()).map_err(CodecError::malformed)?;
        let source_geometry = geometry.clone();
        self.topology_bound_planes.remove(&source_id);
        self.topology_bound_cylinders.remove(&source_id);
        if let (Some(scale), SurfaceGeometry::Solved(solved)) =
            (self.length_scale_mm, &mut geometry)
        {
            crate::decode::build::units::scale_surface_geometry(ctx, solved, scale).map_err(
                |error| match error {
                    CodecError::Malformed(message) => CodecError::NotImplemented(message),
                    other => other,
                },
            )?;
        }
        self.surfaces.insert(source_id, source_geometry);
        surface.geometry = geometry;
        Ok(())
    }

    pub(super) fn admit_curve(
        &mut self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        mut curve: Curve,
    ) -> Result<(), CodecError> {
        let source_id =
            CurveId::mint(curve.id.as_str().to_owned()).map_err(CodecError::malformed)?;
        let source_geometry = curve.geometry.clone();
        if let (Some(scale), CurveGeometry::Solved(geometry)) =
            (self.length_scale_mm, &mut curve.geometry)
        {
            crate::decode::build::units::scale_curve_geometry(ctx, geometry, scale).map_err(
                |error| match error {
                    CodecError::Malformed(message) => CodecError::NotImplemented(message),
                    other => other,
                },
            )?;
        }
        self.curves.insert(source_id, source_geometry);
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
        let source_geometry = geometry.clone();
        if let (Some(scale), CurveGeometry::Solved(solved)) = (self.length_scale_mm, &mut geometry)
        {
            crate::decode::build::units::scale_curve_geometry(ctx, solved, scale).map_err(
                |error| match error {
                    CodecError::Malformed(message) => CodecError::NotImplemented(message),
                    other => other,
                },
            )?;
        }
        self.curves.insert(source_id, source_geometry);
        curve.geometry = geometry;
        Ok(())
    }

    pub(super) fn admit_point(
        &mut self,
        ir: &mut CadIr,
        mut point: Point,
    ) -> Result<(), CodecError> {
        if let Some(scale) = self.length_scale_mm {
            let position = point.position().scaled(scale).ok_or_else(|| {
                CodecError::NotImplemented("Creo scaled model point must be finite".into())
            })?;
            point.set_position(position);
        }
        ir.geometry.points.push(point);
        Ok(())
    }

    fn scale_tolerance(
        &self,
        tolerance: &mut Option<cadmpeg_ir::scalar::PositiveLength>,
    ) -> Result<(), CodecError> {
        if let (Some(scale), Some(current)) = (self.length_scale_mm, tolerance) {
            *current = cadmpeg_ir::scalar::PositiveLength::new(current.get() * scale.get())
                .ok_or_else(|| {
                    CodecError::NotImplemented(
                        "scaled topology tolerance must be positive and finite".into(),
                    )
                })?;
        }
        Ok(())
    }

    pub(super) fn admit_vertex(
        &self,
        ir: &mut CadIr,
        mut vertex: Vertex,
    ) -> Result<(), CodecError> {
        self.scale_tolerance(&mut vertex.tolerance)?;
        ir.geometry.vertices.push(vertex);
        Ok(())
    }

    pub(super) fn admit_face(&self, ir: &mut CadIr, mut face: Face) -> Result<(), CodecError> {
        self.scale_tolerance(&mut face.tolerance)?;
        ir.geometry.faces.push(face);
        Ok(())
    }

    pub(super) fn admit_edge(
        &mut self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        mut edge: Edge,
    ) -> Result<(), CodecError> {
        self.scale_tolerance(&mut edge.tolerance)?;
        let source_range = edge.param_range().map(cadmpeg_ir::units::FiniteVector::get);
        if let (Some(scale), EdgeCarrier::Bounded(curve_id, interval)) =
            (self.length_scale_mm, &mut edge.carrier)
        {
            let curve = self.curves.get(curve_id).or_else(|| {
                ir.geometry
                    .curves
                    .iter()
                    .find(|curve| curve.id == *curve_id)
                    .map(|curve| &curve.geometry)
            });
            let parameter_scale = curve
                .and_then(CurveGeometry::solved)
                .map(|geometry| {
                    crate::decode::build::units::curve_parameter_scale(ctx, geometry, scale)
                })
                .transpose()?
                .flatten();
            if let Some(parameter_scale) = parameter_scale {
                *interval = interval.scaled(parameter_scale).ok_or_else(|| {
                    CodecError::NotImplemented("edge param_range must be finite and ordered".into())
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
            .or_else(|| edge.param_range().map(cadmpeg_ir::units::FiniteVector::get))
    }

    pub(super) fn admit_coedge(
        &self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        mut coedge: Coedge,
    ) -> Result<(), CodecError> {
        if let (Some(scale), Some(use_curve)) = (self.length_scale_mm, &mut coedge.use_curve) {
            let curve = self.curves.get(&use_curve.curve).or_else(|| {
                ir.geometry
                    .curves
                    .iter()
                    .find(|curve| curve.id == use_curve.curve)
                    .map(|curve| &curve.geometry)
            });
            let parameter_scale = curve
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
                        CodecError::NotImplemented(
                            "parameter_range must be finite and ordered".into(),
                        )
                    })?;
            }
        }
        ir.geometry.coedges.push(coedge);
        Ok(())
    }

    pub(super) fn admit_pcurve(
        &self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        pcurve: Pcurve,
        surface_id: &SurfaceId,
    ) -> Result<(), CodecError> {
        self.admit_pcurve_indexed(
            ctx,
            ir,
            pcurve,
            surface_id,
            &crate::decode::uniqueness::ExactIdPositions::new(
                ir.geometry
                    .surfaces
                    .iter()
                    .map(|surface| surface.id.as_str()),
            ),
        )
    }

    pub(super) fn admit_pcurve_indexed(
        &self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        pcurve: Pcurve,
        surface_id: &SurfaceId,
        surfaces: &crate::decode::uniqueness::ExactIdPositions,
    ) -> Result<(), CodecError> {
        let scales = {
            let surface = surfaces
                .first(surface_id.as_str())
                .and_then(|position| ir.geometry.surfaces.get(position))
                .ok_or_else(|| CodecError::malformed("Creo pcurve has no owning surface"))?;
            self.length_scale_mm
                .and_then(|scale| {
                    self.surface_geometry(surface).solved().map(|geometry| {
                        crate::decode::build::units::surface_parameter_scales(
                            ctx,
                            geometry,
                            scale.get(),
                        )
                    })
                })
                .transpose()?
        };
        Self::push_pcurve(ctx, ir, pcurve, scales)
    }

    pub(super) fn admit_pcurve_with_source_surface(
        &self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        pcurve: Pcurve,
        source_surface: &SurfaceGeometry,
    ) -> Result<(), CodecError> {
        let scales = self
            .length_scale_mm
            .and_then(|scale| {
                source_surface.solved().map(|geometry| {
                    crate::decode::build::units::surface_parameter_scales(
                        ctx,
                        geometry,
                        scale.get(),
                    )
                })
            })
            .transpose()?;
        Self::push_pcurve(ctx, ir, pcurve, scales)
    }

    fn push_pcurve(
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        mut pcurve: Pcurve,
        scales: Option<[f64; 2]>,
    ) -> Result<(), CodecError> {
        if let Some(scales) = scales {
            pcurve.geometry = pcurve.geometry.scaled_coordinates_owned(ctx, scales)?
                .map_err(|_refusal| {
                    CodecError::NotImplemented(format!(
                        "Creo pcurve cannot be represented after unit normalization with scales {scales:?}"
                    ))
                })?;
        }
        ir.geometry.pcurves.push(pcurve);
        Ok(())
    }

    pub(super) fn admit_procedural_surface(
        &mut self,
        ir: &mut CadIr,
        owner: &SurfaceId,
        mut procedural: ProceduralSurface,
    ) -> Result<(), CodecError> {
        if let Some(scale) = self.length_scale_mm {
            crate::decode::build::units::scale_procedural_surface(&mut procedural, scale)?;
        }

        self.procedural_index
            .add_surface(&mut ir.geometry, owner, procedural)?
            .map_err(CodecError::malformed)
    }

    pub(super) fn admit_procedural_curve(
        &mut self,
        ir: &mut CadIr,
        owner: &CurveId,
        mut procedural: ProceduralCurve,
    ) -> Result<(), CodecError> {
        if let Some(scale) = self.length_scale_mm {
            crate::decode::build::units::scale_procedural_curve(&mut procedural, scale)?;
        }

        self.procedural_index
            .add_curve(&mut ir.geometry, owner, procedural)?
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

    pub(super) fn remove_surface(&mut self, id: &SurfaceId) {
        self.topology_bound_planes.remove(id);
        self.topology_bound_cylinders.remove(id);
        self.surfaces.remove(id);
    }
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
    use cadmpeg_ir::scalar::{NonZeroLength, PositiveLength, PositiveReal};
    use cadmpeg_ir::topology::{
        Body, BodyKind, Coedge, CoedgeUseCurve, Edge, EdgeCarrier, Face, FaceLoops,
        ParameterInterval, Point, Sense, Vertex,
    };
    use cadmpeg_ir::transform::Transform;

    #[test]
    fn replacement_curve_records_source_geometry() {
        let mut curve = Curve {
            parameter_range: None,
            id: CurveId::mint("creo:test:replacement-curve#1").expect("identity grammar"),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
            source_object: None,
        };
        let geometry = curve.geometry.clone();
        let mut carriers = SourceUnitCarriers::default();
        crate::decode::with_service_context(|ctx| {
            carriers.replace_curve_geometry(ctx, &mut curve, geometry.clone())
        })
        .expect("replace the curve geometry");
        assert_eq!(carriers.curve_geometry(&curve), &geometry);
    }

    #[test]
    fn replacement_curve_records_source_geometry_with_unknown_record() {
        let id = CurveId::mint("creo:test:replacement-curve#1")
            .expect("valid test setup or admitted service result");
        let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Unknown {
            record: Some(
                cadmpeg_ir::ids::UnknownId::mint("creo:test:unknown#1")
                    .expect("valid test setup or admitted service result"),
            ),
        });
        let mut curve = Curve {
            parameter_range: None,
            id,
            geometry: geometry.clone(),
            source_object: None,
        };
        let mut carriers = SourceUnitCarriers::default();
        crate::decode::with_service_context(|ctx| {
            carriers.replace_curve_geometry(ctx, &mut curve, geometry.clone())
        })
        .expect("valid test setup or admitted service result");
        assert_eq!(carriers.curve_geometry(&curve), &geometry);
    }

    #[test]
    fn replacement_surface_records_source_geometry() {
        let mut surface = Surface {
            id: SurfaceId::mint("creo:test:replacement-surface#1").expect("identity grammar"),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
            source_object: None,
        };
        let geometry = surface.geometry.clone();
        let mut carriers = SourceUnitCarriers::default();
        crate::decode::with_service_context(|ctx| {
            carriers.replace_surface_geometry(ctx, &mut surface, geometry.clone())
        })
        .expect("replace the surface geometry");
        assert_eq!(carriers.surface_geometry(&surface), &geometry);
    }

    #[test]
    fn replacement_surface_records_source_geometry_with_unknown_record() {
        let id = SurfaceId::mint("creo:test:replacement-surface#1")
            .expect("valid test setup or admitted service result");
        let geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
            record: Some(
                cadmpeg_ir::ids::UnknownId::mint("creo:test:unknown#1")
                    .expect("valid test setup or admitted service result"),
            ),
        });
        let mut surface = Surface {
            id,
            geometry: geometry.clone(),
            source_object: None,
        };
        let mut carriers = SourceUnitCarriers::default();
        crate::decode::with_service_context(|ctx| {
            carriers.replace_surface_geometry(ctx, &mut surface, geometry.clone())
        })
        .expect("valid test setup or admitted service result");
        assert_eq!(carriers.surface_geometry(&surface), &geometry);
    }

    #[test]
    fn source_curve_admission_pushes_curve_and_records_source_geometry() {
        let curve = Curve {
            parameter_range: None,
            id: CurveId::mint("creo:test:source-curve#1").expect("identity grammar"),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
            source_object: None,
        };
        let mut ir = CadIr::empty();
        let mut carriers = SourceUnitCarriers::default();
        crate::decode::with_service_context(|ctx| {
            carriers.admit_curve(ctx, &mut ir, curve.clone())
        })
        .expect("admit the curve");
        assert_eq!(ir.geometry.curves, vec![curve]);
        assert_eq!(
            carriers.curve_geometry(&ir.geometry.curves[0]),
            &ir.geometry.curves[0].geometry
        );
    }

    #[test]
    fn source_curve_admission_records_source_geometry_with_unknown_record() {
        let id = CurveId::mint("creo:test:source-curve#1")
            .expect("valid test setup or admitted service result");
        let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Unknown {
            record: Some(
                cadmpeg_ir::ids::UnknownId::mint("creo:test:unknown#1")
                    .expect("valid test setup or admitted service result"),
            ),
        });
        let curve = Curve {
            parameter_range: None,
            id,
            geometry: geometry.clone(),
            source_object: None,
        };
        let mut carriers = SourceUnitCarriers::default();
        let mut ir = CadIr::empty();
        crate::decode::with_service_context(|ctx| {
            carriers.admit_curve(ctx, &mut ir, curve.clone())
        })
        .expect("valid test setup or admitted service result");
        assert_eq!(carriers.curve_geometry(&ir.geometry.curves[0]), &geometry);
    }

    #[test]
    fn source_surface_admission_pushes_surface_and_records_source_geometry() {
        let surface = Surface {
            id: SurfaceId::mint("creo:test:source-surface#1").expect("identity grammar"),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
            source_object: None,
        };
        let mut ir = CadIr::empty();
        let mut carriers = SourceUnitCarriers::default();
        crate::decode::with_service_context(|ctx| {
            carriers.admit_surface(ctx, &mut ir, surface.clone())
        })
        .expect("admit the surface");
        assert_eq!(ir.geometry.surfaces, vec![surface]);
        assert_eq!(
            carriers.surface_geometry(&ir.geometry.surfaces[0]),
            &ir.geometry.surfaces[0].geometry
        );
    }

    #[test]
    fn source_surface_admission_records_source_geometry_with_unknown_record() {
        let id = SurfaceId::mint("creo:test:source-surface#1")
            .expect("valid test setup or admitted service result");
        let geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
            record: Some(
                cadmpeg_ir::ids::UnknownId::mint("creo:test:unknown#1")
                    .expect("valid test setup or admitted service result"),
            ),
        });
        let surface = Surface {
            id,
            geometry: geometry.clone(),
            source_object: None,
        };
        let mut carriers = SourceUnitCarriers::default();
        let mut ir = CadIr::empty();
        crate::decode::with_service_context(|ctx| {
            carriers.admit_surface(ctx, &mut ir, surface.clone())
        })
        .expect("valid test setup or admitted service result");
        assert_eq!(
            carriers.surface_geometry(&ir.geometry.surfaces[0]),
            &geometry
        );
    }

    fn admission_pcurve() -> cadmpeg_ir::geometry::pcurve::Pcurve {
        cadmpeg_ir::geometry::pcurve::Pcurve {
            id: cadmpeg_ir::ids::PcurveId::mint("creo:test:pcurve#0").expect("identity grammar"),
            geometry: cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(
                cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                    cadmpeg_ir::math::Point2::new(0.0, 0.0),
                    cadmpeg_ir::math::Point2::new(1.0, 0.0),
                )
                .expect("source pcurve"),
            ),
            metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::general(None, None, None),
        }
    }

    fn record(id: &str, operation: Operation) -> FeatureRecord {
        FeatureRecord::new(
            cadmpeg_ir::design::ids::FeatureId::mint(format!("creo:test:feature#{id}"))
                .expect("identity grammar"),
            operation,
        )
    }

    fn at(x: f64, y: f64, z: f64) -> cadmpeg_ir::units::FinitePoint3 {
        cadmpeg_ir::units::FinitePoint3::new(Point3::new(x, y, z)).expect("finite")
    }

    fn along_z() -> cadmpeg_ir::units::NonzeroVector3 {
        cadmpeg_ir::units::NonzeroVector3::new(Vector3::new(0.0, 0.0, 1.0)).expect("direction")
    }

    fn depth(value: f64) -> NonZeroLength {
        NonZeroLength::new(value).expect("nonzero length")
    }

    fn length(value: f64) -> PositiveLength {
        PositiveLength::new(value).expect("positive length")
    }

    /// One operation of every family that states a length, each a multiple of
    /// `unit`.
    fn operations(unit: f64) -> Vec<Operation> {
        use crate::decode::operation::{
            Chamfer, CoordinateFrame, Effect, Extrude, ExtrudeExtent, Faces, Helix, HelixAxis,
            Hole, HoleForm, HolePlacement, PlaneFrame, Profile, RevolutionAxis, Revolve, Round,
            Thicken, ThickenSide, Travel,
        };
        let turn = cadmpeg_ir::scalar::PositiveAngle::FULL_TURN;
        let extrude = |extent| {
            Operation::Extrude(Extrude {
                measured_from_section: false,
                profile: Profile::Unread,
                travel: Travel::Vector(along_z()),
                extent: Some(extent),
                effect: Effect::NewBody,
                solid: Some(true),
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
                angle: Some(turn),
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
                distance: Some(length(unit)),
                distance_from_dimension: false,
            }),
            Operation::Shell {
                removed: Faces::Unread,
                removed_from_reference: false,
                thickness: Some(length(unit)),
                side: Some(cadmpeg_ir::design::options::WallSide::Inside),
            },
            Operation::Chamfer(Chamfer {
                edges: crate::decode::operation::Edges::Unread,
                distance: Some(length(unit)),
                distance_from_dimension: true,
            }),
            Operation::Thicken(Thicken {
                faces: Faces::Unread,
                offset: Some((length(unit), ThickenSide::Forward)),
            }),
            helix(HelixAxis::Placed {
                origin: at(unit, 0.0, 0.0),
                direction: along_z(),
                reference: cadmpeg_ir::units::NonzeroVector3::new(Vector3::new(1.0, 0.0, 0.0))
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
            carriers
                .admit_feature(record(&index.to_string(), operation))
                .expect("feature admission");
        }
        let admitted = carriers
            .features()
            .iter()
            .map(|feature| feature.operation.clone())
            .collect::<Vec<_>>();
        assert_eq!(admitted, operations(50.8));
    }

    #[test]
    fn feature_length_overflow_refuses_before_admission() {
        let mut carriers = SourceUnitCarriers::new(PositiveReal::new(25.4));
        let error = carriers
            .admit_feature(record(
                "1",
                Operation::Round(crate::decode::operation::Round {
                    edges: crate::decode::operation::Edges::Unread,
                    radius: Some(length(f64::MAX)),
                }),
            ))
            .expect_err("millimeter radius cannot be represented");
        assert!(matches!(error, CodecError::NotImplemented(_)), "{error}");
        assert!(carriers.features().is_empty());
    }

    #[test]
    fn parameter_length_overflow_refuses_before_admission() {
        let mut carriers = SourceUnitCarriers::new(PositiveReal::new(25.4));
        let error = carriers
            .admit_parameter(dimension(1, DimensionValue::Resolved(f64::MAX)))
            .expect_err("millimeter parameter cannot be represented");
        assert!(matches!(error, CodecError::NotImplemented(_)), "{error}");
        assert!(carriers.parameters().is_empty());
    }

    fn translated_product_transform(x: f64) -> Transform {
        Transform::affine([
            [1.0, 0.0, 0.0, x],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .expect("finite source translation")
    }

    fn source_occurrence(transform: Transform) -> Occurrence {
        Occurrence {
            id: cadmpeg_ir::ids::OccurrenceId::mint("creo:test:occurrence#0")
                .expect("identity grammar"),
            prototype: cadmpeg_ir::ids::ProductDefinitionId::mint("creo:test:product#0")
                .expect("identity grammar"),
            transform: Some(transform),
            suppressed: None,
            visible: None,
            excluded_from_bom: None,
            representation: None,
            overrides: Vec::new(),
            name: None,
            native_ref: None,
        }
    }

    #[test]
    fn product_transform_translations_are_in_millimeters_at_admission() {
        let mut ir = CadIr::empty();
        let carriers = SourceUnitCarriers::new(PositiveReal::new(25.4));
        {
            carriers.admit_body(
                &mut ir,
                Body {
                    id: cadmpeg_ir::ids::BodyId::mint("creo:test:body#0")
                        .expect("identity grammar"),
                    kind: BodyKind::Solid,
                    transform: Some(translated_product_transform(1.0)),
                    name: None,
                    color: None,
                    visible: None,
                    unstated: None,
                },
            )
        }
        .expect("body admission");
        {
            carriers.admit_occurrence(
                &mut ir,
                source_occurrence(translated_product_transform(2.0)),
            )
        }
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
            carriers.admit_occurrence(
                &mut ir,
                source_occurrence(translated_product_transform(f64::MAX)),
            )
        }
        .expect_err("a non-finite translation has no transform");
        assert!(matches!(error, CodecError::NotImplemented(_)), "{error}");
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
        let surface = Surface {
            id: SurfaceId::mint("creo:visibgeom:surface#1").expect("identity grammar"),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(geometry)),
            source_object: None,
        };
        let mut ir = CadIr::empty();
        let mut source_carriers = SourceUnitCarriers::new(PositiveReal::new(25.4));
        let error = crate::decode::with_service_context(|ctx| {
            source_carriers.admit_surface(ctx, &mut ir, surface)
        })
        .expect_err("millimeter radius cannot be represented");
        assert!(matches!(error, CodecError::NotImplemented(_)), "{error}");
        assert!(ir.geometry.surfaces.is_empty());
    }

    #[test]
    fn scaled_line_origin_overflow_refuses_unrepresentable_ir() {
        let geometry = cadmpeg_ir::geometry::analytic::LineCurve::try_new(
            Point3::new(f64::MAX, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("finite source line");
        let curve = Curve {
            parameter_range: None,
            id: CurveId::mint("creo:visibgeom:curve#1").expect("identity grammar"),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(geometry)),
            source_object: None,
        };
        let mut ir = CadIr::empty();
        let mut source_carriers = SourceUnitCarriers::new(PositiveReal::new(25.4));
        let error = crate::decode::with_service_context(|ctx| {
            source_carriers.admit_curve(ctx, &mut ir, curve)
        })
        .expect_err("millimeter origin cannot be represented");
        assert!(matches!(error, CodecError::NotImplemented(_)), "{error}");
        assert!(ir.geometry.curves.is_empty());
    }

    #[test]
    fn extrusion_construction_direction_is_in_millimeters_at_attachment() {
        let surface_id = SurfaceId::mint("creo:visibgeom:surface#1").expect("identity grammar");
        let surface = Surface {
            id: surface_id.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .expect("valid plane fixture"),
            )),
            source_object: None,
        };
        let mut ir = CadIr::empty();
        let scale = PositiveReal::new(25.4).expect("inch scale");
        let mut source_carriers = SourceUnitCarriers::new(Some(scale));
        crate::decode::with_service_context(|ctx| {
            source_carriers.admit_surface(ctx, &mut ir, surface)
        })
        .expect("surface admission");
        let procedural = ProceduralSurface::new(
            ProceduralSurfaceId::mint("creo:visibgeom:extrusion#1").expect("identity grammar"),
            ProceduralSurfaceDefinition::Extrusion(
                cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction::try_new(
                    CurveId::mint("creo:visibgeom:curve#1").expect("identity grammar"),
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
            .admit_procedural_surface(&mut ir, &surface_id, procedural)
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
        let error = (source_carriers.admit_procedural_surface(
            &mut ir,
            &SurfaceId::mint("creo:visibgeom:surface#1").expect("identity grammar"),
            ProceduralSurface::new(
                ProceduralSurfaceId::mint("creo:visibgeom:extrusion#1").expect("identity grammar"),
                ProceduralSurfaceDefinition::Extrusion(
                    cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction::try_new(
                        CurveId::mint("creo:visibgeom:curve#1").expect("identity grammar"),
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
    fn procedural_surface_attachment_stores_construction() {
        let owner = SurfaceId::mint("creo:visibgeom:surface#1")
            .expect("valid test setup or admitted service result");
        let procedural = ProceduralSurface::new(
            ProceduralSurfaceId::mint("creo:visibgeom:construction#1")
                .expect("valid test setup or admitted service result"),
            ProceduralSurfaceDefinition::Unknown {
                record: None,
                cache: None,
            },
            None,
        );
        let mut ir = CadIr::empty();
        ir.geometry.surfaces.push(Surface {
            id: owner.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
            source_object: None,
        });
        SourceUnitCarriers::default()
            .admit_procedural_surface(&mut ir, &owner, procedural)
            .expect("valid test setup or admitted service result");
        assert_eq!(ir.geometry.procedural_surfaces.len(), 1);
    }

    #[test]
    fn procedural_curve_attachment_stores_construction() {
        let owner = CurveId::mint("creo:visibgeom:curve#1")
            .expect("valid test setup or admitted service result");
        let procedural = ProceduralCurve::new(
            ProceduralCurveId::mint("creo:visibgeom:construction#1")
                .expect("valid test setup or admitted service result"),
            ProceduralCurveDefinition::Exact { cache: None },
        );
        let mut ir = CadIr::empty();
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: owner.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
            source_object: None,
        });
        SourceUnitCarriers::default()
            .admit_procedural_curve(&mut ir, &owner, procedural)
            .expect("valid test setup or admitted service result");
        assert_eq!(ir.geometry.procedural_curves.len(), 1);
    }

    #[test]
    fn helix_construction_lengths_are_in_millimeters_at_attachment() {
        let curve_id = CurveId::mint("creo:depdb:curve#1").expect("identity grammar");
        let mut ir = CadIr::empty();
        let mut source_carriers = SourceUnitCarriers::new(PositiveReal::new(25.4));
        crate::decode::with_service_context(|ctx| {
            source_carriers.admit_curve(
                ctx,
                &mut ir,
                Curve {
                    parameter_range: None,
                    id: curve_id.clone(),
                    geometry: CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
                    source_object: None,
                },
            )
        })
        .expect("curve admission");
        source_carriers
            .admit_procedural_curve(
                &mut ir,
                &curve_id,
                ProceduralCurve::new(
                    ProceduralCurveId::mint("creo:depdb:helix#1").expect("identity grammar"),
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
            cadmpeg_ir::ids::PointId::mint("creo:visibgeom:point#1").expect("identity grammar"),
            cadmpeg_ir::units::FinitePoint3::new(Point3::new(1.0, 0.0, 0.0))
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
        let curve_id = CurveId::mint("creo:visibgeom:curve#1").expect("identity grammar");
        crate::decode::with_service_context(|ctx| {
            source_carriers.admit_curve(
                ctx,
                &mut ir,
                Curve {
                    parameter_range: None,
                    id: curve_id.clone(),
                    geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
                        cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                            Point3::new(0.0, 0.0, 0.0),
                            Vector3::new(1.0, 0.0, 0.0),
                        )
                        .expect("source line"),
                    )),
                    source_object: None,
                },
            )
        })
        .expect("curve admission");
        let vertex =
            cadmpeg_ir::ids::VertexId::mint("creo:visibgeom:vertex#1").expect("identity grammar");
        let edge = Edge {
            id: cadmpeg_ir::ids::EdgeId::mint("creo:visibgeom:edge#1").expect("identity grammar"),
            carrier: EdgeCarrier::new(Some(curve_id), Some([0.0, 2.0])).expect("bounded line"),
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(vertex.clone(), vertex)),
            tolerance: cadmpeg_ir::scalar::PositiveLength::new(0.1),
        };
        crate::decode::with_service_context(|ctx| source_carriers.admit_edge(ctx, &mut ir, edge))
            .expect("edge admission");
        assert_eq!(
            ir.geometry.edges[0]
                .param_range()
                .map(cadmpeg_ir::units::FiniteVector::get),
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
        let curve_id = CurveId::mint("creo:visibgeom:curve#1").expect("identity grammar");
        crate::decode::with_service_context(|ctx| {
            source_carriers.admit_curve(
                ctx,
                &mut ir,
                Curve {
                    parameter_range: None,
                    id: curve_id.clone(),
                    geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
                        cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                            Point3::new(0.0, 0.0, 0.0),
                            Vector3::new(1.0, 0.0, 0.0),
                        )
                        .expect("source line"),
                    )),
                    source_object: None,
                },
            )
        })
        .expect("curve admission");
        (ir, source_carriers, curve_id)
    }

    #[test]
    fn bounded_line_edge_range_overflow_refuses_at_admission() {
        let (mut ir, mut source_carriers, curve_id) = source_line_for_range_tests();
        let vertex =
            cadmpeg_ir::ids::VertexId::mint("creo:visibgeom:vertex#1").expect("identity grammar");
        let error = crate::decode::with_service_context(|ctx| {
            source_carriers.admit_edge(
                ctx,
                &mut ir,
                Edge {
                    id: cadmpeg_ir::ids::EdgeId::mint("creo:visibgeom:edge#1")
                        .expect("identity grammar"),
                    carrier: EdgeCarrier::new(Some(curve_id), Some([0.0, f64::MAX]))
                        .expect("finite source range"),
                    ends: Some(cadmpeg_ir::topology::EdgeEnds::new(vertex.clone(), vertex)),
                    tolerance: None,
                },
            )
        })
        .expect_err("millimeter range overflows");
        assert!(matches!(error, CodecError::NotImplemented(_)), "{error}");
        assert!(ir.geometry.edges.is_empty());
    }

    #[test]
    fn coedge_line_use_range_overflow_refuses_at_admission() {
        crate::decode::with_service_context(|ctx| {
            let (mut ir, source_carriers, curve_id) = source_line_for_range_tests();
            let coedge_id = cadmpeg_ir::ids::CoedgeId::mint("creo:visibgeom:coedge#1")
                .expect("identity grammar");
            let error = source_carriers
                .admit_coedge(
                    ctx,
                    &mut ir,
                    Coedge {
                        id: coedge_id.clone(),
                        owner_loop: cadmpeg_ir::ids::LoopId::mint("creo:visibgeom:loop#1")
                            .expect("identity grammar"),
                        edge: cadmpeg_ir::ids::EdgeId::mint("creo:visibgeom:edge#1")
                            .expect("identity grammar"),
                        radial_next: coedge_id,
                        sense: Sense::Forward,
                        pcurves: Vec::new(),
                        use_curve: Some(CoedgeUseCurve {
                            curve: curve_id,
                            parameter_range: ParameterInterval::try_from([0.0, f64::MAX])
                                .expect("finite source interval"),
                        }),
                    },
                )
                .expect_err("millimeter use range overflows");
            assert!(matches!(error, CodecError::NotImplemented(_)), "{error}");
            assert!(ir.geometry.coedges.is_empty());
        });
    }

    #[test]
    fn vertex_face_tolerances_and_coedge_line_range_are_in_millimeters_at_admission() {
        crate::decode::with_service_context(|ctx| {
            let mut ir = CadIr::empty();
            let mut source_carriers = SourceUnitCarriers::new(PositiveReal::new(25.4));
            let curve_id = CurveId::mint("creo:visibgeom:curve#1").expect("identity grammar");
            crate::decode::with_service_context(|ctx| {
                source_carriers.admit_curve(
                    ctx,
                    &mut ir,
                    Curve {
                        parameter_range: None,
                        id: curve_id.clone(),
                        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
                            cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                                Point3::new(0.0, 0.0, 0.0),
                                Vector3::new(1.0, 0.0, 0.0),
                            )
                            .expect("source line"),
                        )),
                        source_object: None,
                    },
                )
            })
            .expect("curve admission");
            source_carriers
                .admit_vertex(
                    &mut ir,
                    Vertex {
                        id: cadmpeg_ir::ids::VertexId::mint("creo:visibgeom:vertex#1")
                            .expect("identity grammar"),
                        point: cadmpeg_ir::ids::PointId::mint("creo:visibgeom:point#1")
                            .expect("identity grammar"),
                        tolerance: cadmpeg_ir::scalar::PositiveLength::new(0.5),
                    },
                )
                .expect("vertex admission");
            source_carriers
                .admit_face(
                    &mut ir,
                    Face {
                        id: cadmpeg_ir::ids::FaceId::mint("creo:visibgeom:face#1")
                            .expect("identity grammar"),
                        shell: cadmpeg_ir::ids::ShellId::mint("creo:visibgeom:shell#1")
                            .expect("identity grammar"),
                        surface: SurfaceId::mint("creo:visibgeom:surface#1")
                            .expect("identity grammar"),
                        sense: Sense::Forward,
                        loops: FaceLoops::unspecified(Vec::new()),
                        name: None,
                        color: None,
                        tolerance: cadmpeg_ir::scalar::PositiveLength::new(0.25),
                    },
                )
                .expect("face admission");
            let coedge_id = cadmpeg_ir::ids::CoedgeId::mint("creo:visibgeom:coedge#1")
                .expect("identity grammar");
            source_carriers
                .admit_coedge(
                    ctx,
                    &mut ir,
                    Coedge {
                        id: coedge_id.clone(),
                        owner_loop: cadmpeg_ir::ids::LoopId::mint("creo:visibgeom:loop#1")
                            .expect("identity grammar"),
                        edge: cadmpeg_ir::ids::EdgeId::mint("creo:visibgeom:edge#1")
                            .expect("identity grammar"),
                        radial_next: coedge_id,
                        sense: Sense::Forward,
                        pcurves: Vec::new(),
                        use_curve: Some(CoedgeUseCurve {
                            curve: curve_id,
                            parameter_range: ParameterInterval::try_from([1.0, 2.0])
                                .expect("bounded source interval"),
                        }),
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
            let error = source_carriers
                .admit_vertex(
                    &mut ir,
                    Vertex {
                        id: cadmpeg_ir::ids::VertexId::mint("creo:visibgeom:vertex#1")
                            .expect("identity grammar"),
                        point: cadmpeg_ir::ids::PointId::mint("creo:visibgeom:point#1")
                            .expect("identity grammar"),
                        tolerance: cadmpeg_ir::scalar::PositiveLength::new(f64::MAX),
                    },
                )
                .expect_err("millimeter tolerance cannot be represented");
            assert!(matches!(error, CodecError::NotImplemented(_)), "{error}");
            assert!(ir.geometry.vertices.is_empty());
        };
    }

    #[test]
    fn plane_pcurve_coordinates_are_in_millimeters_at_admission() {
        crate::decode::with_service_context(|ctx| {
            let mut ir = CadIr::empty();
            let mut source_carriers = SourceUnitCarriers::new(PositiveReal::new(25.4));
            let surface_id = SurfaceId::mint("creo:visibgeom:surface#1").expect("identity grammar");
            crate::decode::with_service_context(|ctx| {
                source_carriers.admit_surface(
                    ctx,
                    &mut ir,
                    Surface {
                        id: surface_id.clone(),
                        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                                Point3::new(0.0, 0.0, 0.0),
                                Vector3::new(0.0, 0.0, 1.0),
                                Vector3::new(1.0, 0.0, 0.0),
                            )
                            .expect("source plane"),
                        )),
                        source_object: None,
                    },
                )
            })
            .expect("surface admission");
            source_carriers
                .admit_pcurve(
                    ctx,
                    &mut ir,
                    cadmpeg_ir::geometry::pcurve::Pcurve {
                        id: cadmpeg_ir::ids::PcurveId::mint("creo:visibgeom:pcurve#1")
                            .expect("identity grammar"),
                        geometry: cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(
                            cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                                cadmpeg_ir::math::Point2::new(1.0, 2.0),
                                cadmpeg_ir::math::Point2::new(1.0, 0.0),
                            )
                            .expect("source pcurve"),
                        ),
                        metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::general(
                            None, None, None,
                        ),
                    },
                    &surface_id,
                )
                .expect("pcurve admission");
            let cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(line) =
                &ir.geometry.pcurves[0].geometry
            else {
                panic!("pcurve changed family");
            };
            assert_eq!(
                line.origin().get(),
                cadmpeg_ir::math::Point2::new(25.4, 50.8)
            );
        });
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
                    cadmpeg_ir::geometry::pcurve::Pcurve {
                        id: cadmpeg_ir::ids::PcurveId::mint("creo:visibgeom:pcurve#1")
                            .expect("identity grammar"),
                        geometry: cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(
                            cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                                cadmpeg_ir::math::Point2::new(1.0, 2.0),
                                cadmpeg_ir::math::Point2::new(1.0, 0.0),
                            )
                            .expect("source pcurve"),
                        ),
                        metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::general(
                            None, None, None,
                        ),
                    },
                    &SurfaceId::mint("creo:visibgeom:surface#1").expect("identity grammar"),
                )
                .expect_err("pcurve has no owning surface");
            assert!(matches!(error, CodecError::Malformed(_)), "{error}");
            assert!(ir.geometry.pcurves.is_empty());
        });
    }

    #[test]
    fn plane_pcurve_coordinate_overflow_refuses_at_admission() {
        crate::decode::with_service_context(|ctx| {
            let mut ir = CadIr::empty();
            let mut source_carriers = SourceUnitCarriers::new(PositiveReal::new(25.4));
            let surface_id = SurfaceId::mint("creo:visibgeom:surface#1").expect("identity grammar");
            crate::decode::with_service_context(|ctx| {
                source_carriers.admit_surface(
                    ctx,
                    &mut ir,
                    Surface {
                        id: surface_id.clone(),
                        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                                Point3::new(0.0, 0.0, 0.0),
                                Vector3::new(0.0, 0.0, 1.0),
                                Vector3::new(1.0, 0.0, 0.0),
                            )
                            .expect("source plane"),
                        )),
                        source_object: None,
                    },
                )
            })
            .expect("surface admission");
            let error = source_carriers
                .admit_pcurve(
                    ctx,
                    &mut ir,
                    cadmpeg_ir::geometry::pcurve::Pcurve {
                        id: cadmpeg_ir::ids::PcurveId::mint("creo:visibgeom:pcurve#1")
                            .expect("identity grammar"),
                        geometry: cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(
                            cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                                cadmpeg_ir::math::Point2::new(f64::MAX, 0.0),
                                cadmpeg_ir::math::Point2::new(0.0, 1.0),
                            )
                            .expect("finite source pcurve"),
                        ),
                        metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::general(
                            None, None, None,
                        ),
                    },
                    &surface_id,
                )
                .expect_err("scaled pcurve coordinate overflows");
            assert!(matches!(error, CodecError::NotImplemented(_)), "{error}");
            assert!(ir.geometry.pcurves.is_empty());
        });
    }

    mod pcurve_work;
}
