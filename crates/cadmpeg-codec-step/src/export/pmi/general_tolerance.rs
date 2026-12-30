// SPDX-License-Identifier: Apache-2.0
//! Product-scoped general tolerance rules for AP242 Edition 2 and Edition 3.

use std::collections::BTreeSet;

use cadmpeg_ir::design::parameter::Deviations;
use cadmpeg_ir::pmi::{PmiAnnotation, PmiDimension, PmiDimensionKind, PmiQuantity, PmiValue};
use cadmpeg_ir::products::{AngularGeneral, GeneralTolerance, LinearGeneral};

use super::Writer;
use crate::pmi_words;
use crate::writer::{refs, string, Ref};
use crate::StepSchema;

/// Whether `schema` legally carries product-scoped general tolerance rules
/// and dimension inheritance without flattening them to explicit limits.
pub(super) const fn supports_general_tolerance_rule(schema: StepSchema) -> bool {
    matches!(
        schema,
        StepSchema::Ap242Edition2 | StepSchema::Ap242Edition3
    )
}

/// The owning context definition outcome for a dimension's `Tolerance::General`.
pub(super) enum GeneralScope<'a> {
    None,
    One(&'a str),
    Several(Vec<&'a str>),
}

impl<'a> Writer<'_, 'a> {
    /// Emits each written product definition's `GeneralTolerance` as a
    /// `PROPERTY_DEFINITION('general tolerance', '', <shape>)` linked to a
    /// `REPRESENTATION` containing `COMPOUND_REPRESENTATION_ITEM` rule entries.
    pub(super) fn emit_general_tolerances(&mut self) {
        if !supports_general_tolerance_rule(self.b.schema) {
            return;
        }
        let definitions = self.b.ir.model.product_definitions.as_slice();
        for definition in definitions {
            let Some(general) = &definition.general_tolerance else {
                continue;
            };
            let id = definition.id.as_str();
            let Some(shape) = self.b.definition_shapes.get(id).copied() else {
                continue;
            };
            self.emit_general_tolerance_for(id, shape, general);
        }
    }

    pub(super) fn emit_general_tolerance_for(
        &mut self,
        definition_id: &'a str,
        shape: Ref,
        general: &GeneralTolerance,
    ) {
        if !self.general_written.insert(definition_id) {
            return;
        }
        let mut rule_items = Vec::new();
        if let Some(linear) = &general.linear {
            let item = match linear {
                LinearGeneral::Uniform(deviations) => self.emit_uniform_rule(
                    pmi_words::LINEAR_UNIFORM,
                    deviations,
                    PmiQuantity::Length,
                ),
                LinearGeneral::Iso2768(class) => {
                    let code = pmi_words::iso2768_class_code(*class);
                    let cls = self.b.emitter.emit(
                        "DESCRIPTIVE_REPRESENTATION_ITEM",
                        &format!("{},{}", string(pmi_words::ISO_2768_CLASS), string(code)),
                    );
                    self.b.emitter.emit(
                        "COMPOUND_REPRESENTATION_ITEM",
                        &format!(
                            "{},SET_REPRESENTATION_ITEM(({cls}))",
                            string(pmi_words::LINEAR_ISO_2768)
                        ),
                    )
                }
                LinearGeneral::ByDecimals(entries) => self.emit_by_decimals_rule(
                    pmi_words::LINEAR_BY_DECIMALS,
                    entries,
                    PmiQuantity::Length,
                ),
            };
            rule_items.push(item);
        }
        if let Some(angular) = &general.angular {
            let item = match angular {
                AngularGeneral::Uniform(deviations) => self.emit_uniform_rule(
                    pmi_words::ANGULAR_UNIFORM,
                    deviations,
                    PmiQuantity::Angle,
                ),
                AngularGeneral::ByDecimals(entries) => self.emit_by_decimals_rule(
                    pmi_words::ANGULAR_BY_DECIMALS,
                    entries,
                    PmiQuantity::Angle,
                ),
            };
            rule_items.push(item);
        }
        if rule_items.is_empty() {
            return;
        }
        let name = string(pmi_words::GENERAL_TOLERANCE);
        let property = self
            .b
            .emitter
            .emit("PROPERTY_DEFINITION", &format!("{name},'',{shape}"));
        let representation = self.b.emitter.emit(
            "REPRESENTATION",
            &format!("{name},{},{}", refs(&rule_items), self.context),
        );
        self.b.emitter.emit(
            "PROPERTY_DEFINITION_REPRESENTATION",
            &format!("{property},{representation}"),
        );
        let base = *self.general_property.get_or_insert_with(|| {
            self.b
                .emitter
                .emit("GENERAL_PROPERTY", &format!("'',{name},$"))
        });
        self.b.emitter.emit(
            "GENERAL_PROPERTY_ASSOCIATION",
            &format!("'',$,{base},{property}"),
        );
    }

    fn emit_uniform_rule(
        &mut self,
        rule_name: &str,
        deviations: &Deviations,
        quantity: PmiQuantity,
    ) -> Ref {
        let lower = self.b.emit_pmi_measure_item(
            PmiValue::from_parts(deviations.lower, quantity),
            pmi_words::GENERAL_TOLERANCE_LOWER,
            &[],
        );
        let upper = self.b.emit_pmi_measure_item(
            PmiValue::from_parts(deviations.upper, quantity),
            pmi_words::GENERAL_TOLERANCE_UPPER,
            &[],
        );
        self.b.emitter.emit(
            "COMPOUND_REPRESENTATION_ITEM",
            &format!(
                "{},SET_REPRESENTATION_ITEM(({lower},{upper}))",
                string(rule_name)
            ),
        )
    }

    fn emit_by_decimals_rule(
        &mut self,
        rule_name: &str,
        entries: &std::collections::BTreeMap<u8, Deviations>,
        quantity: PmiQuantity,
    ) -> Ref {
        let mut rows = Vec::with_capacity(entries.len());
        for (&decimals, deviations) in entries {
            let dec = self.b.emitter.emit(
                "INTEGER_REPRESENTATION_ITEM",
                &format!(
                    "{},{decimals}",
                    string(pmi_words::GENERAL_TOLERANCE_DECIMALS_ITEM)
                ),
            );
            let lower = self.b.emit_pmi_measure_item(
                PmiValue::from_parts(deviations.lower, quantity),
                pmi_words::GENERAL_TOLERANCE_LOWER,
                &[],
            );
            let upper = self.b.emit_pmi_measure_item(
                PmiValue::from_parts(deviations.upper, quantity),
                pmi_words::GENERAL_TOLERANCE_UPPER,
                &[],
            );
            let row = self.b.emitter.emit(
                "COMPOUND_REPRESENTATION_ITEM",
                &format!(
                    "{},SET_REPRESENTATION_ITEM(({dec},{lower},{upper}))",
                    string(pmi_words::GENERAL_TOLERANCE_ENTRY)
                ),
            );
            rows.push(row);
        }
        self.b.emitter.emit(
            "COMPOUND_REPRESENTATION_ITEM",
            &format!(
                "{},SET_REPRESENTATION_ITEM({})",
                string(rule_name),
                refs(&rows)
            ),
        )
    }

    /// Emits the decimal-place lookup key of a `by_decimals` general-tolerance
    /// dimension as a property of `characteristic`.
    pub(super) fn emit_dimension_decimals(&mut self, characteristic: Ref, decimals: u8) {
        let name = string(pmi_words::GENERAL_TOLERANCE_DECIMALS);
        let property = self.b.emitter.emit(
            "PROPERTY_DEFINITION",
            &format!("{name},'',{characteristic}"),
        );
        let item = self.b.emitter.emit(
            "INTEGER_REPRESENTATION_ITEM",
            &format!(
                "{},{decimals}",
                string(pmi_words::GENERAL_TOLERANCE_DECIMALS_ITEM)
            ),
        );
        let representation = self.b.emitter.emit(
            "REPRESENTATION",
            &format!("{name},({item}),{}", self.context),
        );
        self.b.emitter.emit(
            "PROPERTY_DEFINITION_REPRESENTATION",
            &format!("{property},{representation}"),
        );
    }

    /// Determines the owning context definition(s) of `dimension`, reporting
    /// `None` if unowned, `One` if uniquely scoped, or `Several` if ambiguous.
    pub(super) fn general_scope(
        &self,
        annotation: &'a PmiAnnotation,
        dimension: &PmiDimension,
    ) -> GeneralScope<'a> {
        let path = match &dimension.dimension {
            PmiDimensionKind::CurveLength { path } => path.as_slice(),
            _ => &[],
        };
        let mut defs = BTreeSet::new();
        for target in annotation.targets.iter().chain(path) {
            let Some(def) = self.contexts.of_target(target) else {
                return GeneralScope::None;
            };
            defs.insert(def);
        }
        let mut iter = defs.into_iter();
        match (iter.next(), iter.next()) {
            (None, _) => GeneralScope::None,
            (Some(one), None) => GeneralScope::One(one),
            (Some(first), Some(second)) => {
                let mut all = Vec::with_capacity(2 + iter.len());
                all.push(first);
                all.push(second);
                all.extend(iter);
                GeneralScope::Several(all)
            }
        }
    }

    /// Whether `general` uses `by_decimals` for `quantity`.
    pub(super) fn uses_by_decimals(general: &GeneralTolerance, quantity: PmiQuantity) -> bool {
        match quantity {
            PmiQuantity::Length => matches!(general.linear, Some(LinearGeneral::ByDecimals(_))),
            PmiQuantity::Angle => matches!(general.angular, Some(AngularGeneral::ByDecimals(_))),
            PmiQuantity::Ratio | PmiQuantity::Area => false,
        }
    }
}
