// SPDX-License-Identifier: Apache-2.0
//! Declared measures written as CAx-IF geometric validation properties: a
//! `PROPERTY_DEFINITION` named `geometric validation property` of a product
//! definition shape, or of a shape aspect that identifies bodies, linked to a
//! representation with the one measure item.

use cadmpeg_ir::declared_measures::{
    DeclaredMeasure, DeclaredQuantity, DeclaredTarget, MeasureBasis,
};
use cadmpeg_ir::scalar::FinitePoint3;

use super::Builder;
use crate::loss::{measure_not_written, StepLossCode};
use crate::writer::{string, Emitter, Ref};
use crate::StepSchema;

enum Validated {
    Shape(Ref),
    Aspect { shape: Ref, items: Vec<(Ref, Ref)> },
}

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

#[derive(Default, Clone, Debug)]
pub(super) struct EmittedPmiCounts {
    pub(super) annotations: usize,
    pub(super) locations: usize,
    pub(super) sizes: usize,
    pub(super) tolerances: usize,
    pub(super) composites: usize,
    /// Distinct datums established by datum features only (excluding datums
    /// established solely by datum targets).
    pub(super) datums: usize,
    pub(super) datum_targets: usize,
}

impl EmittedPmiCounts {
    fn items(&self) -> Vec<(&'static str, usize)> {
        let mut out = Vec::new();
        for (name, count) in [
            ("number of annotations", self.annotations),
            ("number of dimensional locations", self.locations),
            ("number of dimensional sizes", self.sizes),
            ("number of geometric tolerances", self.tolerances),
            ("number of composite tolerances", self.composites),
            ("number of datums", self.datums),
            ("number of datum targets", self.datum_targets),
        ] {
            if count > 0 {
                out.push((name, count));
            }
        }
        out
    }
}

impl Builder<'_> {
    pub(super) fn emit_child_count(&mut self, shape: Ref, context: Ref, count: usize) {
        if self.schema == StepSchema::Ap203Edition1 {
            return;
        }
        let item = self.emitter.emit(
            "INTEGER_REPRESENTATION_ITEM",
            &format!("'number of children',{count}"),
        );
        let representation = self
            .emitter
            .emit("REPRESENTATION", &format!("'',({item}),{context}"));
        let property = self.emitter.emit(
            "PROPERTY_DEFINITION",
            &format!("'geometric validation property','',{shape}"),
        );
        self.emitter.emit(
            "PROPERTY_DEFINITION_REPRESENTATION",
            &format!("{property},{representation}"),
        );
    }

    pub(super) fn emit_pmi_counts(&mut self, shape: Ref, context: Ref, counts: &EmittedPmiCounts) {
        if self.schema == StepSchema::Ap203Edition1 || !self.schema.supports_semantic_pmi() {
            return;
        }
        let entries = counts.items();
        if entries.is_empty() {
            return;
        }
        let mut items = Vec::with_capacity(entries.len());
        for (name, count) in entries {
            items.push(
                self.emitter
                    .emit("INTEGER_REPRESENTATION_ITEM", &format!("'{name}',{count}")),
            );
        }
        let list = items
            .into_iter()
            .map(|r| format!("{r}"))
            .collect::<Vec<_>>()
            .join(",");
        let representation = self
            .emitter
            .emit("REPRESENTATION", &format!("'',({list}),{context}"));
        let property = self.emitter.emit(
            "PROPERTY_DEFINITION",
            &format!("'pmi validation property','',{shape}"),
        );
        self.emitter.emit(
            "PROPERTY_DEFINITION_REPRESENTATION",
            &format!("{property},{representation}"),
        );
    }

    pub(super) fn emit_view_count(&mut self, shape: Ref, context: Ref, count: usize) {
        if self.schema == StepSchema::Ap203Edition1 || count == 0 {
            return;
        }
        let item = self.emitter.emit(
            "INTEGER_REPRESENTATION_ITEM",
            &format!("'number of views',{count}"),
        );
        let representation = self
            .emitter
            .emit("REPRESENTATION", &format!("'',({item}),{context}"));
        let property = self.emitter.emit(
            "PROPERTY_DEFINITION",
            &format!("'pmi validation property','',{shape}"),
        );
        self.emitter.emit(
            "PROPERTY_DEFINITION_REPRESENTATION",
            &format!("{property},{representation}"),
        );
    }

    pub(super) fn emit_validation_properties(&mut self, context: Ref) {
        let ir = self.ir;
        for measure in &ir.model.declared_measures {
            match self.emit_validation_property(measure, context) {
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
                Err(reason) => self.losses.push(measure_not_written(measure, reason)),
            }
        }
        self.emitter.write_for(None);
    }

    fn emit_validation_property(
        &mut self,
        measure: &DeclaredMeasure,
        context: Ref,
    ) -> Result<(), &'static str> {
        if self.schema == StepSchema::Ap203Edition1 {
            return Err("AP203 edition 1 has no geometric validation property");
        }
        if measure.quantity.is_count() {
            return Err(
                "control counts are computed from emitted records, not copied from the source",
            );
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
                    self.emit_item_usage(aspect, representation, &held);
                }
                aspect
            }
        };
        let item = self.emit_measure_item(&measure.quantity)?;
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
                    if self.body_item_refs.get(body.as_str())
                        != self.body_step_item_refs.get(body.as_str())
                    {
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
            DeclaredTarget::Occurrence { .. } => Err(
                "per-occurrence validation properties have no geometric validation property target",
            ),
            DeclaredTarget::State(_) => Err("its target is a state of the design"),
            DeclaredTarget::Unresolved => Err("its target does not resolve to bodies"),
        }
    }

    fn emit_measure_item(&mut self, quantity: &DeclaredQuantity) -> Result<Ref, &'static str> {
        let area = |builder: &mut Self, name: &str, value: f64| {
            let unit = builder.emit_power_unit(2);
            builder.emitter.emit(
                "MEASURE_REPRESENTATION_ITEM",
                &format!("'{name}',AREA_MEASURE({}),{unit}", Emitter::real(value)),
            )
        };
        Ok(match quantity {
            DeclaredQuantity::Volume { value } => {
                let unit = self.emit_power_unit(3);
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
            DeclaredQuantity::Count { .. } => {
                return Err(
                    "control counts are computed from emitted records, not copied from the source",
                );
            }
        })
    }

    fn validation_point(&mut self, name: &str, point: &FinitePoint3) -> Ref {
        let point = point.get();
        self.emitter
            .named_coordinates("CARTESIAN_POINT", name, [point.x, point.y, point.z])
    }
}
