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
use crate::StepSchema;

/// What a validation property names.
enum Validated {
    /// A product definition shape.
    Shape(Ref),
    /// A shape aspect of `shape` to write, identifying each item of the
    /// representation that holds it.
    Aspect { shape: Ref, items: Vec<(Ref, Ref)> },
}

/// The distinct items of `items` grouped by the representation that holds
/// them, in first-seen order: the items one usage of an aspect identifies in
/// each representation.
fn held_items(items: Vec<(Ref, Ref)>) -> Vec<(Ref, Vec<Ref>)> {
    let mut held = Vec::<(Ref, Vec<Ref>)>::new();
    for (representation, item) in items {
        match held
            .iter_mut()
            .find(|(holding, _)| *holding == representation)
        {
            Some((_, group)) if !group.contains(&item) => group.push(item),
            Some(_) => {}
            None => held.push((representation, vec![item])),
        }
    }
    held
}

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
            match self.emit_validation_property(measure, context, &mut units) {
                Ok(()) => {
                    if let Some(precision) = measure.precision {
                        self.loss(
                            StepLossCode::DeclaredMeasurePrecisionOmitted,
                            format!(
                                "the precision {} of declared measure '{}' has no geometric \
                                 validation property form and is not written",
                                precision.get(),
                                measure.id
                            ),
                        );
                    }
                }
                Err(reason) => self.loss(
                    StepLossCode::DeclaredMeasureNotWritten,
                    format!(
                        "declared measure '{}' is not written as a geometric validation \
                         property: {reason}",
                        measure.id
                    ),
                ),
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
        if self.schema == StepSchema::Ap203Edition1 {
            return Err("AP203 edition 1 has no geometric validation property");
        }
        if measure.basis != Some(MeasureBasis::Validation) {
            return Err("its basis is not a validation value");
        }
        let target = self.validated_target(&measure.target)?;
        self.emitter.write_for(Some(measure.id.as_str()));
        let definition = match target {
            Validated::Shape(shape) => shape,
            Validated::Aspect { shape, items } => {
                let aspect = self
                    .emitter
                    .emit("SHAPE_ASPECT", &format!("'','',{shape},.F."));
                let groups = if self.schema.supports_semantic_pmi() {
                    held_items(items)
                } else {
                    items
                        .into_iter()
                        .map(|(representation, item)| (representation, vec![item]))
                        .collect()
                };
                for (representation, held) in groups {
                    match held[..] {
                        [item] => self.emitter.emit(
                            "GEOMETRIC_ITEM_SPECIFIC_USAGE",
                            &format!("'','',{aspect},{representation},{item}"),
                        ),
                        _ => self.emitter.emit(
                            "ITEM_IDENTIFIED_REPRESENTATION_USAGE",
                            &format!(
                                "'','',{aspect},{representation},SET_REPRESENTATION_ITEM({})",
                                refs(&held)
                            ),
                        ),
                    };
                }
                aspect
            }
        };
        let item = self.emit_measure_item(&measure.quantity, units);
        let representation = self
            .emitter
            .emit("REPRESENTATION", &format!("'',({item}),{context}"));
        let description = measure
            .label
            .as_deref()
            .map_or_else(|| "$".to_owned(), string);
        let property = self.emitter.emit(
            "PROPERTY_DEFINITION",
            &format!("'geometric validation property',{description},{definition}"),
        );
        self.emitter.emit(
            "PROPERTY_DEFINITION_REPRESENTATION",
            &format!("{property},{representation}"),
        );
        Ok(())
    }

    /// What a validation property of `target` names: the shape of a written
    /// product definition, or a shape aspect of the shape of the one written
    /// product definition whose shape representation, or a representation
    /// related to it, holds the items of the target bodies, each written
    /// without a placement.
    fn validated_target(&self, target: &DeclaredTarget) -> Result<Validated, &'static str> {
        match target {
            DeclaredTarget::Definition { definition } => {
                if let Some(shape) = self.definition_shapes.get(definition.as_str()) {
                    return Ok(Validated::Shape(*shape));
                }
                let definitions = &self.ir.model.product_definitions;
                let document = !self.states_structure
                    && definitions.len() == 1
                    && definitions[0].id == *definition;
                document
                    .then_some(self.default_product_definition_shape)
                    .flatten()
                    .map(Validated::Shape)
                    .ok_or("its product definition is not written")
            }
            DeclaredTarget::Bodies { bodies } if bodies.is_empty() => {
                Err("its target does not resolve to bodies")
            }
            DeclaredTarget::Bodies { bodies } => {
                let shape = if self.states_structure {
                    let ir = self.ir;
                    let mut owners =
                        ir.model.product_definitions.iter().filter(|product| {
                            bodies.iter().any(|body| product.bodies.contains(body))
                        });
                    let (Some(owner), None) = (owners.next(), owners.next()) else {
                        return Err("its bodies are not the bodies of one product definition");
                    };
                    if !bodies.iter().all(|body| owner.bodies.contains(body)) {
                        return Err("its bodies are not the bodies of one product definition");
                    }
                    self.definition_shapes
                        .get(owner.id.as_str())
                        .copied()
                        .ok_or("its product definition is not written")?
                } else {
                    self.default_product_definition_shape
                        .ok_or("the document's product definition is not written")?
                };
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
                        .is_some_and(|transform| {
                            !super::is_identity(&transform.rows())
                                && transform.proper_rigid_frame().is_some()
                        });
                    if placed {
                        return Err("a target body is written in a placement");
                    }
                    let written = self
                        .body_item_refs
                        .get(body.as_str())
                        .into_iter()
                        .flatten()
                        .filter(|item| !self.region_recovery_items.contains(item))
                        .collect::<Vec<_>>();
                    if written.is_empty() {
                        return Err("a target body is not written");
                    }
                    for item in written {
                        match self.item_representations.get(item) {
                            Some((holding, of_shape)) if *of_shape == representation => {
                                items.push((*holding, *item));
                            }
                            _ => {
                                return Err("a target body's items are not in its definition's shape representation");
                            }
                        }
                    }
                }
                Ok(Validated::Aspect { shape, items })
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
