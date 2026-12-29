// SPDX-License-Identifier: Apache-2.0
//! Geometric tolerances and their zones.

use cadmpeg_ir::pmi::modifiers::ToleranceModifier;
use cadmpeg_ir::pmi::zones::{ToleranceProjection, ToleranceZone, ToleranceZoneForm};
use cadmpeg_ir::pmi::{
    GeometricToleranceKind, PmiAnnotation, PmiDefinition, PmiQuantity, PmiTarget, PmiValue,
};

use super::{measures, Writer, DATUM_FEATURE, SHAPE_ASPECT};
use crate::loss::StepLossCode;
use crate::pmi_words;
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
        let area = defined_area_unit
            .as_ref()
            .map(|unit| (unit, pmi_words::area_enumerator(unit)));
        if matches!(area, Some((_, None))) {
            let why = "STEP has no name for the unit area of a tolerance";
            return self.charges.not_written(annotation, why);
        }
        let system = match datum_system {
            Some(system) => {
                let Some(record) = self.records.get(system.as_str()).copied() else {
                    self.b.loss(
                        StepLossCode::PmiAnnotationNotWritten,
                        format!(
                            "PMI annotation '{}' was not written to STEP; a tolerance names a datum system that was not written: '{system}'",
                            annotation.id
                        ),
                    );
                    return;
                };
                let system_shape = self.shapes.get(system.as_str()).copied();
                Some((system, record, system_shape))
            }
            None => None,
        };
        if needs_datums(tolerance) && system.is_none() {
            let why = "STEP requires a datum system, which a tolerance does not state";
            return self.charges.not_written(annotation, why);
        }
        let (target, shape) = match self.tolerance_target(annotation, modifiers) {
            Ok(target) => target,
            Err(Some(why)) => return self.charges.not_written(annotation, why),
            Err(None) => return,
        };
        let system = match system {
            Some((system_id, _, Some(system_shape))) if system_shape != shape => {
                let target_desc = annotation
                    .targets
                    .iter()
                    .map(super::aspects::describe_target)
                    .collect::<Vec<_>>()
                    .join("; ");
                let tol_scope = self.definition_label(shape).unwrap_or("unstated");
                let ds_scope = self.definition_label(system_shape).unwrap_or("unstated");
                self.b.loss(
                    StepLossCode::PmiAnnotationNotWritten,
                    format!(
                        "PMI annotation '{}' was not written to STEP; its datum system '{system_id}' belongs to definition '{ds_scope}' while its target(s) [{target_desc}] belong to definition '{tol_scope}'",
                        annotation.id
                    ),
                );
                return;
            }
            Some((_, record, _)) => Some(record),
            None => None,
        };
        let measure = match magnitude {
            Some(magnitude) => self.b.emit_pmi_measure(magnitude.get()).to_string(),
            None => "$".to_owned(),
        };
        let name = string(Self::name(annotation));
        let stated = format!("{name},'',{measure},{target}");
        let mut parts = Vec::new();
        if defined_unit.is_some_and(|unit| unit.value.get() <= 0.0) {
            self.charges
                .reduced(annotation, "its defined unit, which is not positive");
        }
        let defined_unit = defined_unit.filter(|unit| unit.value.get() > 0.0);
        let area = area.zip(defined_unit).filter(|((area, _), unit)| {
            let second = *defined_area_second_unit;
            measures::admits(area, *unit, second)
                && second.is_none_or(|second| second.value.get() > 0.0)
        });
        if let Some(unit) = defined_unit {
            let unit = self.b.emit_pmi_measure(unit);
            parts.push(format!("GEOMETRIC_TOLERANCE_WITH_DEFINED_UNIT({unit})"));
        }
        if let Some(((_, Some(area)), _)) = area {
            let second = match defined_area_second_unit {
                Some(second) => self.b.emit_pmi_measure(*second).to_string(),
                None => "$".to_owned(),
            };
            parts.push(format!(
                "GEOMETRIC_TOLERANCE_WITH_DEFINED_AREA_UNIT(.{area}.,{second})"
            ));
        } else if defined_area_unit.is_some() || defined_area_second_unit.is_some() {
            self.charges.reduced(
                annotation,
                "its unit area, whose sizes are not those that STEP requires",
            );
        }
        if let Some(system) = system {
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
        self.record(annotation, reference, shape);
        self.record_shapes.insert(annotation.id.as_str(), shape);
        self.emitted_counts.entry(shape.0).or_default().tolerances += 1;
        for zone in zones {
            self.zone(annotation, zone, reference, shape);
        }
    }

    fn tolerance_target(
        &mut self,
        annotation: &'a PmiAnnotation,
        modifiers: &[ToleranceModifier],
    ) -> Result<(Ref, Ref), Option<&'static str>> {
        let around = modifiers.contains(&ToleranceModifier::AllAround);
        if let ([target], false) = (&annotation.targets[..], around) {
            match &target.entity {
                PmiTarget::Annotation { annotation } => {
                    let id = annotation.as_str();
                    let whole = self.records.get(id).copied();
                    return whole
                        .zip(self.shapes.get(id).copied())
                        .ok_or(Some("a tolerance is of a dimension that was not written"));
                }
                PmiTarget::Product { product } if target.current().is_some() => {
                    let whole = self.b.definition_shapes.get(product.as_str()).copied();
                    return whole
                        .map(|shape| (shape, shape))
                        .ok_or(Some("a tolerance is of a product that was not written"));
                }
                _ => {}
            }
        }
        let side = self.target_side_or_report(annotation).ok_or(None)?;
        if !around {
            return Ok((self.target_aspect(annotation, &side), side.shape));
        }
        let side = side.apart();
        if side.named() || side.parts.len() < 2 {
            self.b.loss(
                StepLossCode::PmiAllAroundComponentsUnresolved,
                format!(
                    "all-around tolerance '{}' has fewer than two distinct writable geometric components",
                    annotation.id
                ),
            );
            return Err(Some("an all-around tolerance needs two items"));
        }
        self.charge_side(annotation, &side);
        Ok((self.all_around(&side), side.shape))
    }

    fn zone(
        &mut self,
        annotation: &'a PmiAnnotation,
        zone: &'a ToleranceZone,
        tolerance: Ref,
        shape: Ref,
    ) {
        let name = match &zone.form {
            ToleranceZoneForm::CylindricalOrCircular => Some("cylindrical or circular"),
            ToleranceZoneForm::Spherical => Some("spherical"),
            ToleranceZoneForm::Native(name) => pmi_words::free_text(name, pmi_words::is_zone_form),
        };
        let Some(name) = name else {
            return self.charges.reduced(
                annotation,
                "a tolerance zone whose form STEP has no name for",
            );
        };
        let form = self.b.emitter.emit("TOLERANCE_ZONE_FORM", &string(name));
        let zone_ref = self.b.emitter.emit(
            "TOLERANCE_ZONE",
            &format!("'','',{shape},.F.,({tolerance}),{form}"),
        );
        for projection in &zone.projections {
            if !self.projection(annotation, projection, zone_ref, shape) {
                self.charges.reduced(
                    annotation,
                    "a projected zone whose boundary or end has no item in the file",
                );
            }
        }
    }

    fn projection(
        &mut self,
        annotation: &'a PmiAnnotation,
        projection: &'a ToleranceProjection,
        zone: Ref,
        shape: Ref,
    ) -> bool {
        let boundaries = projection
            .boundaries
            .chunks(1)
            .map(|boundary| self.side_of_shape(boundary, shape))
            .collect::<Vec<_>>();
        let end = self.side_of_shape(&projection.end, shape);
        let mut sides = boundaries.iter().chain([&end]);
        if sides.any(|side| side.parts.is_empty() || !side.complete) {
            return false;
        }
        for side in boundaries.iter().chain([&end]) {
            self.charge_named(annotation, side);
        }
        let boundaries = boundaries
            .iter()
            .map(|side| self.aspect(side, &[DATUM_FEATURE, SHAPE_ASPECT]))
            .collect::<Vec<_>>();
        let end = self.aspect(&end, &[DATUM_FEATURE, SHAPE_ASPECT]);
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
            Some(upper_ref) => {
                self.b.emitter.emit(
                    "GEOMETRIC_TOLERANCE_RELATIONSHIP",
                    &format!("'composite','',{upper_ref},{lower}"),
                );
                if let Some(&shape) = self.record_shapes.get(upper.as_str()) {
                    self.composite_uppers
                        .entry(shape.0)
                        .or_default()
                        .insert(upper_ref.0);
                }
            }
            None => self
                .charges
                .reduced(annotation, "the upper segment that it belongs to"),
        }
    }
}

fn needs_datums(kind: &GeometricToleranceKind) -> bool {
    match kind {
        GeometricToleranceKind::Coaxiality
        | GeometricToleranceKind::Angularity
        | GeometricToleranceKind::Perpendicularity
        | GeometricToleranceKind::Parallelism
        | GeometricToleranceKind::Concentricity
        | GeometricToleranceKind::Symmetry
        | GeometricToleranceKind::CircularRunout
        | GeometricToleranceKind::TotalRunout => true,
        GeometricToleranceKind::Straightness
        | GeometricToleranceKind::Flatness
        | GeometricToleranceKind::Roundness
        | GeometricToleranceKind::Cylindricity
        | GeometricToleranceKind::LineProfile
        | GeometricToleranceKind::SurfaceProfile
        | GeometricToleranceKind::Position
        | GeometricToleranceKind::Native(_) => false,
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
        GeometricToleranceKind::Native(_) => return None,
    })
}
