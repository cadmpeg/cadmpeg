// SPDX-License-Identifier: Apache-2.0
//! Measures and the enumerated modifiers of tolerances and datum references.

use cadmpeg_ir::pmi::modifiers::{DatumModifier, DefinedAreaUnit, ToleranceModifier};
use cadmpeg_ir::pmi::{PmiQuantity, PmiValue};

use crate::export::Builder;
use crate::pmi_words;
use crate::writer::{refs, string, Emitter, Ref};

/// The enumerators of `modifiers`, where STEP has one for each.
/// `AllAround` is the kind of the toleranced aspect.
pub(super) fn tolerance_modifiers(modifiers: &[ToleranceModifier]) -> Option<Vec<String>> {
    modifiers
        .iter()
        .filter(|modifier| !matches!(modifier, ToleranceModifier::AllAround))
        .map(|modifier| {
            let word = pmi_words::tolerance_enumerator(modifier)?;
            Some(format!(".{word}."))
        })
        .collect()
}

/// Whether STEP can state `modifier`.
pub(super) fn states_datum_modifier(modifier: &DatumModifier) -> bool {
    pmi_words::datum_enumerator(modifier).is_some() || pmi_words::datum_value(modifier).is_some()
}

/// Whether ISO 10303-47 `geometric_tolerance_with_defined_area_unit` WR1 to
/// WR4 admit the sizes of `unit`.
pub(super) fn admits(unit: &DefinedAreaUnit, size: PmiValue, second: Option<PmiValue>) -> bool {
    let second = second.map(|second| second.quantity);
    match unit {
        DefinedAreaUnit::Circular | DefinedAreaUnit::Square => second.is_none(),
        DefinedAreaUnit::Rectangular => {
            size.quantity == PmiQuantity::Length && second == Some(PmiQuantity::Length)
        }
        DefinedAreaUnit::Cylindrical => {
            size.quantity == PmiQuantity::Length && second == Some(PmiQuantity::Angle)
        }
        DefinedAreaUnit::Spherical => {
            size.quantity == PmiQuantity::Angle && second == Some(PmiQuantity::Angle)
        }
        DefinedAreaUnit::Native(_) => false,
    }
}

impl Builder<'_> {
    /// The optional modifier set of a datum reference.
    pub(super) fn emit_datum_modifiers(&mut self, modifiers: &[DatumModifier]) -> String {
        if modifiers.is_empty() {
            return "$".to_owned();
        }
        let modifiers = modifiers.iter().filter_map(|modifier| {
            if let Some(word) = pmi_words::datum_enumerator(modifier) {
                return Some(format!("SIMPLE_DATUM_REFERENCE_MODIFIER(.{word}.)"));
            }
            let (word, value) = pmi_words::datum_value(modifier)?;
            let measure = self.emit_pmi_measure(value);
            let modifier = self.emitter.emit(
                "DATUM_REFERENCE_MODIFIER_WITH_VALUE",
                &format!(".{word}.,{measure}"),
            );
            Some(modifier.to_string())
        });
        format!("({})", modifiers.collect::<Vec<_>>().join(","))
    }

    /// The entity, the measure type and the unit of a value.
    fn pmi_measure_type(&mut self, quantity: PmiQuantity) -> (&'static str, &'static str, Ref) {
        match quantity {
            PmiQuantity::Length => (
                "LENGTH_MEASURE_WITH_UNIT",
                "LENGTH_MEASURE",
                self.emit_length_unit(),
            ),
            PmiQuantity::Angle => (
                "PLANE_ANGLE_MEASURE_WITH_UNIT",
                "PLANE_ANGLE_MEASURE",
                self.emit_angle_unit(),
            ),
            PmiQuantity::Ratio => ("MEASURE_WITH_UNIT", "RATIO_MEASURE", self.emit_ratio_unit()),
            PmiQuantity::Area => {
                let length = self.emit_length_unit();
                let element = self
                    .emitter
                    .emit("DERIVED_UNIT_ELEMENT", &format!("{length},2."));
                let unit = self.emitter.emit("DERIVED_UNIT", &format!("({element})"));
                ("MEASURE_WITH_UNIT", "AREA_MEASURE", unit)
            }
        }
    }

    pub(super) fn emit_pmi_measure(&mut self, value: PmiValue) -> Ref {
        let (entity, typed, unit) = self.pmi_measure_type(value.quantity);
        self.emitter.emit(
            entity,
            &format!("{typed}({}),{unit}", Emitter::real(value.value.get())),
        )
    }

    /// A named measure item with its qualifiers, which is the measure that a
    /// rule of ISO 10303-47 looks for also.
    pub(super) fn emit_pmi_measure_item(
        &mut self,
        value: PmiValue,
        name: &str,
        qualifiers: &[Ref],
    ) -> Ref {
        let (entity, typed, unit) = self.pmi_measure_type(value.quantity);
        let measure = format!("{typed}({}),{unit}", Emitter::real(value.value.get()));
        let mut parts = vec![
            "MEASURE_REPRESENTATION_ITEM()".to_owned(),
            format!("MEASURE_WITH_UNIT({measure})"),
            format!("REPRESENTATION_ITEM({})", string(name)),
        ];
        if entity != "MEASURE_WITH_UNIT" {
            parts.push(format!("{entity}()"));
        }
        if !qualifiers.is_empty() {
            parts.push(format!(
                "QUALIFIED_REPRESENTATION_ITEM({})",
                refs(qualifiers)
            ));
        }
        parts.sort();
        self.emitter.emit_raw(
            "MEASURE_REPRESENTATION_ITEM",
            &format!("({})", parts.join(" ")),
        )
    }
}
