// SPDX-License-Identifier: Apache-2.0
//! Declared measures written as CAx-IF geometric validation properties: a
//! `PROPERTY_DEFINITION` named `geometric validation property` of a product
//! definition shape, or of a shape aspect that identifies bodies, linked to a
//! representation with the one measure item.

use cadmpeg_ir::declared_measures::{
    DeclaredMeasure, DeclaredQuantity, DeclaredTarget, MeasureBasis,
};
use cadmpeg_ir::units::FinitePoint3;

use super::Builder;
use crate::loss::StepLossCode;
use crate::writer::{refs, string, Emitter, Ref};

/// The derived units of the written measures, in the writer's millimetres.
#[derive(Default)]
struct MeasureUnits {
    area: Option<Ref>,
    volume: Option<Ref>,
}

impl Builder<'_> {
    /// Writes each declared measure that has a CAx-IF validation property
    /// form, and charges a loss for each other one.
    pub(super) fn emit_validation_properties(&mut self, context: Ref) {
        let ir = self.ir;
        let mut units = MeasureUnits::default();
        for measure in &ir.model.declared_measures {
            if let Err(reason) = self.emit_validation_property(measure, context, &mut units) {
                self.loss(
                    StepLossCode::DeclaredMeasureNotWritten,
                    format!(
                        "declared measure '{}' is not written as a geometric validation \
                         property: {reason}",
                        measure.id
                    ),
                );
            }
        }
        self.emitter.write_for(None);
    }

    fn emit_validation_property(
        &mut self,
        measure: &DeclaredMeasure,
        context: Ref,
        units: &mut MeasureUnits,
    ) -> Result<(), &'static str> {
        if measure.basis != Some(MeasureBasis::Validation) {
            return Err("its basis is not a validation value");
        }
        let definition = self.validated_shape(&measure.target)?;
        self.emitter.write_for(Some(measure.id.as_str()));
        let item = self.emit_measure_item(&measure.quantity, units);
        let representation = self
            .emitter
            .emit("REPRESENTATION", &format!("'',({item}),{context}"));
        let property = self.emitter.emit(
            "PROPERTY_DEFINITION",
            &format!(
                "'geometric validation property',{},{definition}",
                string(measure.label.as_deref().unwrap_or_default())
            ),
        );
        self.emitter.emit(
            "PROPERTY_DEFINITION_REPRESENTATION",
            &format!("{property},{representation}"),
        );
        Ok(())
    }

    /// The definition a validation property of `target` names: the shape of
    /// a written product definition, or a shape aspect of the one written
    /// product whose shape representation holds the target bodies, each
    /// written unplaced, so that its items are its own roots.
    fn validated_shape(&mut self, target: &DeclaredTarget) -> Result<Ref, &'static str> {
        match target {
            DeclaredTarget::Definition { definition } => self
                .definition_shapes
                .get(definition.as_str())
                .copied()
                .ok_or("its product definition is not written"),
            DeclaredTarget::Bodies { bodies } => {
                let ir = self.ir;
                let mut owners = ir
                    .model
                    .product_definitions
                    .iter()
                    .filter(|product| bodies.iter().any(|body| product.bodies.contains(body)));
                let (Some(owner), None) = (owners.next(), owners.next()) else {
                    return Err("its bodies are not the bodies of one product definition");
                };
                if !bodies.iter().all(|body| owner.bodies.contains(body)) {
                    return Err("its bodies are not the bodies of one product definition");
                }
                let shape = self
                    .definition_shapes
                    .get(owner.id.as_str())
                    .copied()
                    .ok_or("its product definition is not written")?;
                let representation = self
                    .shape_representations
                    .get(&shape)
                    .copied()
                    .ok_or("its product definition has no written shape representation")?;
                let mut items = Vec::new();
                for body in bodies {
                    let placed = self
                        .bodies
                        .get(body.as_str())
                        .and_then(|body| body.transform)
                        .is_some_and(|transform| !super::is_identity(&transform.rows()));
                    if placed {
                        return Err("a target body is written in a placement");
                    }
                    let written = self
                        .body_item_refs
                        .get(body.as_str())
                        .filter(|written| !written.is_empty())
                        .ok_or("a target body is not written")?;
                    items.extend(written.iter().copied());
                }
                let aspect = self
                    .emitter
                    .emit("SHAPE_ASPECT", &format!("'','',{shape},.F."));
                self.emitter.emit(
                    "GEOMETRIC_ITEM_SPECIFIC_USAGE",
                    &format!("'','',{aspect},{representation},{}", refs(&items)),
                );
                Ok(aspect)
            }
            DeclaredTarget::State(_) => Err("its target is a state of the design"),
            DeclaredTarget::Unresolved => Err("its target does not resolve to bodies"),
        }
    }

    fn emit_measure_item(&mut self, quantity: &DeclaredQuantity, units: &mut MeasureUnits) -> Ref {
        let mut area = |builder: &mut Self, name: &str, value: f64| {
            let unit = builder.measure_unit(&mut units.area, 2);
            builder.emitter.emit(
                "MEASURE_REPRESENTATION_ITEM",
                &format!("'{name}',AREA_MEASURE({}),{unit}", Emitter::real(value)),
            )
        };
        match quantity {
            DeclaredQuantity::Volume { value } => {
                let unit = self.measure_unit(&mut units.volume, 3);
                self.emitter.emit(
                    "MEASURE_REPRESENTATION_ITEM",
                    &format!(
                        "'volume measure',VOLUME_MEASURE({}),{unit}",
                        Emitter::real(value.get())
                    ),
                )
            }
            DeclaredQuantity::SolidArea { value } => {
                area(self, "surface area measure", value.get())
            }
            DeclaredQuantity::WettedArea { value } => {
                area(self, "wetted area measure", value.get())
            }
            DeclaredQuantity::SheetArea { value } => {
                area(self, "independent surface area measure", value.get())
            }
            DeclaredQuantity::SolidCentroid { value } => {
                self.validation_point("centre point", value)
            }
            DeclaredQuantity::SheetCentroid { value } => {
                self.validation_point("surface centre point", value)
            }
        }
    }

    fn validation_point(&mut self, name: &str, point: &FinitePoint3) -> Ref {
        let point = point.get();
        self.emitter.emit(
            "CARTESIAN_POINT",
            &format!(
                "'{name}',({},{},{})",
                Emitter::real(point.x),
                Emitter::real(point.y),
                Emitter::real(point.z)
            ),
        )
    }

    /// The derived unit of the writer's millimetre at `exponent`, written
    /// once.
    fn measure_unit(&mut self, slot: &mut Option<Ref>, exponent: u8) -> Ref {
        if let Some(unit) = *slot {
            return unit;
        }
        let length = self.emit_length_unit();
        let element = self
            .emitter
            .emit("DERIVED_UNIT_ELEMENT", &format!("{length},{exponent}."));
        let unit = self.emitter.emit("DERIVED_UNIT", &format!("({element})"));
        *slot = Some(unit);
        unit
    }
}
