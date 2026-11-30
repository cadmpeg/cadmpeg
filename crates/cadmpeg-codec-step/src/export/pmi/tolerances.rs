// SPDX-License-Identifier: Apache-2.0
//! Geometric tolerances and their zones.

use cadmpeg_ir::pmi::zones::{ToleranceProjection, ToleranceZone, ToleranceZoneForm};
use cadmpeg_ir::pmi::{
    GeometricToleranceKind, PmiAnnotation, PmiDefinition, PmiMagnitude, PmiQuantity, PmiTarget,
    PmiValue,
};

use super::{measures, Writer};
use crate::loss::StepLossCode;
use crate::writer::{refs, string, Ref};

impl<'a> Writer<'_, 'a> {
    pub(super) fn tolerance(&mut self, annotation: &'a PmiAnnotation) {
        let PmiDefinition::GeometricTolerance {
            tolerance,
            magnitude,
            defined_unit,
            defined_area_unit,
            defined_area_second_unit,
            datum_system,
            modifiers,
            displacement,
            maximum_upper,
            zones,
            ..
        } = &annotation.definition
        else {
            return;
        };
        let Some(entity) = tolerance_entity(tolerance) else {
            let why = "STEP has no entity for the characteristic of a tolerance";
            return self.charges.not_written(annotation, why);
        };
        let Some(enumerators) = measures::tolerance_modifiers(modifiers) else {
            let why = "STEP has no name for a modifier of a tolerance";
            return self.charges.not_written(annotation, why);
        };
        let area = match defined_area_unit.as_deref().map(measures::area_unit) {
            Some(None) => {
                let why = "STEP has no name for the unit area of a tolerance";
                return self.charges.not_written(annotation, why);
            }
            Some(area) => area,
            None => None,
        };
        if area.is_none() && defined_area_second_unit.is_some() {
            let why = "a tolerance has a second unit and no unit area";
            return self.charges.not_written(annotation, why);
        }
        let system = datum_system
            .as_ref()
            .map(|system| self.records.get(system.as_str()).copied());
        if system == Some(None) {
            let why = "a tolerance names a datum system that was not written";
            return self.charges.not_written(annotation, why);
        }
        let Some(target) = self.tolerance_target(annotation, modifiers) else {
            return;
        };
        let measure = self.optional_measure(magnitude.map(PmiMagnitude::get));
        let name = string(Self::name(annotation));
        let stated = format!("{name},'',{measure},{target}");
        let mut parts = Vec::new();
        if area.is_some() || defined_unit.is_some() {
            let unit = self.optional_measure(*defined_unit);
            parts.push(format!("GEOMETRIC_TOLERANCE_WITH_DEFINED_UNIT({unit})"));
        }
        if let Some(area) = area {
            let second = self.optional_measure(*defined_area_second_unit);
            parts.push(format!(
                "GEOMETRIC_TOLERANCE_WITH_DEFINED_AREA_UNIT({area},{second})"
            ));
        }
        if let Some(Some(system)) = system {
            parts.push(format!(
                "GEOMETRIC_TOLERANCE_WITH_DATUM_REFERENCE(({system}))"
            ));
        }
        if !enumerators.is_empty() {
            parts.push(format!(
                "GEOMETRIC_TOLERANCE_WITH_MODIFIERS(({}))",
                enumerators.join(",")
            ));
        }
        if let Some(displacement) = displacement {
            let value = self.b.emit_pmi_measure(PmiValue::from_parts(
                displacement.magnitude(),
                PmiQuantity::Length,
            ));
            parts.push(format!("UNEQUALLY_DISPOSED_GEOMETRIC_TOLERANCE({value})"));
        }
        if let Some(maximum) = maximum_upper {
            let value = self.b.emit_pmi_measure(PmiValue::from_parts(
                maximum.magnitude(),
                PmiQuantity::Length,
            ));
            parts.push(format!(
                "GEOMETRIC_TOLERANCE_WITH_MAXIMUM_TOLERANCE({value})"
            ));
        }
        let reference = if parts.is_empty() {
            self.b.emitter.emit(entity, &stated)
        } else {
            parts.extend([
                format!("GEOMETRIC_TOLERANCE({stated})"),
                format!("{entity}()"),
            ]);
            parts.sort();
            self.b
                .emitter
                .emit_raw("GEOMETRIC_TOLERANCE", &format!("({})", parts.join(" ")))
        };
        self.records.insert(annotation.id.as_str(), reference);
        let shape = self.shape_of(&annotation.targets);
        for zone in zones {
            self.zone(annotation, zone, reference, shape);
        }
    }

    fn optional_measure(&mut self, value: Option<PmiValue>) -> String {
        match value {
            Some(value) => self.b.emit_pmi_measure(value).to_string(),
            None => "$".to_owned(),
        }
    }

    /// `toleranced_shape_aspect`, or `None` where nothing in the file can
    /// stand for it.
    fn tolerance_target(
        &mut self,
        annotation: &'a PmiAnnotation,
        modifiers: &[String],
    ) -> Option<Ref> {
        if modifiers
            .iter()
            .any(|modifier| measures::is_all_around(modifier))
        {
            let side = self.side(&annotation.targets).apart();
            if side.parts.len() < 2 {
                self.b.loss(
                    StepLossCode::PmiAllAroundComponentsUnresolved,
                    format!(
                        "all-around tolerance '{}' has fewer than two distinct writable geometric components",
                        annotation.id
                    ),
                );
                let why = "an all-around tolerance needs two items";
                self.charges.not_written(annotation, why);
                return None;
            }
            self.charge_side(annotation, &side);
            return Some(self.all_around(&side));
        }
        if let [target] = &annotation.targets[..] {
            let (whole, why) = match &target.entity {
                PmiTarget::Annotation { annotation } => (
                    self.records.get(annotation.as_str()).copied(),
                    "a tolerance is of a dimension that was not written",
                ),
                PmiTarget::Product { product } if target.path.is_none() => (
                    self.b.definition_shapes.get(product.as_str()).copied(),
                    "a tolerance is of a product that was not written",
                ),
                _ => return Some(self.target_aspect(annotation)),
            };
            if whole.is_none() {
                self.charges.not_written(annotation, why);
            }
            return whole;
        }
        Some(self.target_aspect(annotation))
    }

    fn zone(
        &mut self,
        annotation: &'a PmiAnnotation,
        zone: &'a ToleranceZone,
        tolerance: Ref,
        shape: Ref,
    ) {
        let name = match &zone.form {
            ToleranceZoneForm::CylindricalOrCircular => "cylindrical or circular",
            ToleranceZoneForm::Spherical => "spherical",
            ToleranceZoneForm::Other(name) => name.as_str(),
        };
        if name.trim().is_empty() {
            return self
                .charges
                .reduced(annotation, "a tolerance zone whose form has no name");
        }
        let form = self.b.emitter.emit("TOLERANCE_ZONE_FORM", &string(name));
        let zone_ref = self.b.emitter.emit(
            "TOLERANCE_ZONE",
            &format!("'','',{shape},.F.,({tolerance}),{form}"),
        );
        for projection in &zone.projections {
            if !self.projection(projection, zone_ref) {
                self.charges.reduced(
                    annotation,
                    "a projected zone whose boundary or end has no item in the file",
                );
            }
        }
    }

    /// Writes a projection whose boundaries and end all have items.
    fn projection(&mut self, projection: &'a ToleranceProjection, zone: Ref) -> bool {
        let boundaries = projection
            .boundaries
            .chunks(1)
            .map(|boundary| self.side(boundary))
            .collect::<Vec<_>>();
        let end = self.side(&projection.end);
        let mut sides = boundaries.iter().chain([&end]);
        if sides.any(|side| side.parts.is_empty() || !side.complete) {
            return false;
        }
        let boundaries = boundaries
            .iter()
            .map(|side| self.semantic_aspect(side))
            .collect::<Vec<_>>();
        let end = self.semantic_aspect(&end);
        let length = self.b.emit_pmi_measure(PmiValue::from_parts(
            projection.length.magnitude(),
            PmiQuantity::Length,
        ));
        let parameters = format!("{zone},{},{end},{length}", refs(&boundaries));
        match projection.offset {
            Some(offset) => {
                let offset = self.b.emit_pmi_measure(PmiValue::from_parts(
                    offset.magnitude(),
                    PmiQuantity::Length,
                ));
                self.b.emitter.emit(
                    "PROJECTED_ZONE_DEFINITION_WITH_OFFSET",
                    &format!("{parameters},{offset}"),
                )
            }
            None => self
                .b
                .emitter
                .emit("PROJECTED_ZONE_DEFINITION", &parameters),
        };
        true
    }

    /// Joins a lower segment of a composite tolerance to its upper segment.
    pub(super) fn composite(&mut self, annotation: &'a PmiAnnotation) {
        let PmiDefinition::GeometricTolerance {
            composite_of: Some(upper),
            ..
        } = &annotation.definition
        else {
            return;
        };
        let Some(lower) = self.records.get(annotation.id.as_str()).copied() else {
            return;
        };
        match self.records.get(upper.as_str()).copied() {
            Some(upper) => {
                self.b.emitter.emit(
                    "GEOMETRIC_TOLERANCE_RELATIONSHIP",
                    &format!("'composite','',{upper},{lower}"),
                );
            }
            None => self
                .charges
                .reduced(annotation, "the upper segment that it belongs to"),
        }
    }
}

fn tolerance_entity(kind: &GeometricToleranceKind) -> Option<&'static str> {
    Some(match kind {
        GeometricToleranceKind::Straightness => "STRAIGHTNESS_TOLERANCE",
        GeometricToleranceKind::Flatness => "FLATNESS_TOLERANCE",
        GeometricToleranceKind::Roundness => "ROUNDNESS_TOLERANCE",
        GeometricToleranceKind::Cylindricity => "CYLINDRICITY_TOLERANCE",
        GeometricToleranceKind::Coaxiality => "COAXIALITY_TOLERANCE",
        GeometricToleranceKind::LineProfile => "LINE_PROFILE_TOLERANCE",
        GeometricToleranceKind::SurfaceProfile => "SURFACE_PROFILE_TOLERANCE",
        GeometricToleranceKind::Angularity => "ANGULARITY_TOLERANCE",
        GeometricToleranceKind::Perpendicularity => "PERPENDICULARITY_TOLERANCE",
        GeometricToleranceKind::Parallelism => "PARALLELISM_TOLERANCE",
        GeometricToleranceKind::Position => "POSITION_TOLERANCE",
        GeometricToleranceKind::Concentricity => "CONCENTRICITY_TOLERANCE",
        GeometricToleranceKind::Symmetry => "SYMMETRY_TOLERANCE",
        GeometricToleranceKind::CircularRunout => "CIRCULAR_RUNOUT_TOLERANCE",
        GeometricToleranceKind::TotalRunout => "TOTAL_RUNOUT_TOLERANCE",
        GeometricToleranceKind::Other(_) => return None,
    })
}
