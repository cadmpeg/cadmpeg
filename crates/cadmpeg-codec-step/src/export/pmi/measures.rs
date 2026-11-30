// SPDX-License-Identifier: Apache-2.0
//! Measures and the enumerated modifiers of tolerances and datum references.

use cadmpeg_ir::pmi::{PmiQuantity, PmiValue};

use crate::export::Builder;
use crate::writer::{refs, string, Emitter, Ref};

const SIMPLE: &[&str] = &[
    "free_state",
    "basic",
    "translation",
    "least_material_requirement",
    "maximum_material_requirement",
    "point",
    "line",
    "plane",
    "orientation",
    "any_cross_section",
    "any_longitudinal_section",
    "contacting_feature",
    "distance_variable",
    "degree_of_freedom_constraint_x",
    "degree_of_freedom_constraint_y",
    "degree_of_freedom_constraint_z",
    "degree_of_freedom_constraint_u",
    "degree_of_freedom_constraint_v",
    "degree_of_freedom_constraint_w",
    "minor_diameter",
    "major_diameter",
    "pitch_diameter",
];

const WITH_VALUE: &[&str] = &[
    "circular_or_cylindrical",
    "spherical",
    "distance",
    "projected",
];

const TOLERANCE_MODIFIERS: &[&str] = &[
    "any_cross_section",
    "associated_least_square_feature",
    "associated_maximum_inscribed_feature",
    "associated_minimum_inscribed_feature",
    "associated_minmax_feature",
    "associated_tangent_feature",
    "circle_a",
    "common_zone",
    "continuous_features",
    "derived_feature",
    "each_element",
    "each_radial_element",
    "free_state",
    "individually",
    "least_material_requirement",
    "line_element",
    "major_diameter",
    "maximum_material_requirement",
    "minor_diameter",
    "not_convex",
    "offset_zone",
    "peak_height",
    "pitch_diameter",
    "reciprocity_requirement",
    "reference_least_square_feature_with_external_material_constraint",
    "reference_least_square_feature_with_internal_material_constraint",
    "reference_least_square_feature_without_constraint",
    "reference_maximum_inscribed_feature",
    "reference_minimax_feature_with_external_material_constraint",
    "reference_minimax_feature_with_internal_material_constraint",
    "reference_minimax_feature_without_constraint",
    "reference_minimum_circumscribed_feature",
    "separate_requirement",
    "separate_zones",
    "standard_deviation",
    "statistical_tolerance",
    "stock",
    "tangent_plane",
    "total_range_deviations",
    "united_feature",
    "unspecified_angular_tolerance_zone_offset",
    "unspecified_linear_tolerance_zone_offset",
    "valley_depth",
    "variable_angle",
];

/// A modifier of a datum reference that STEP has a name for.
pub(super) enum DatumModifier {
    Simple(String),
    WithValue { kind: String, value: PmiValue },
}

impl DatumModifier {
    /// The modifiers, where STEP has a name for each.
    pub(super) fn all(source: &[String]) -> Option<Vec<Self>> {
        source.iter().map(|text| Self::named(text)).collect()
    }

    fn named(text: &str) -> Option<Self> {
        let text = text.to_ascii_lowercase();
        let Some((kind, value)) = text.split_once(':') else {
            return SIMPLE
                .contains(&text.as_str())
                .then_some(Self::Simple(text));
        };
        let value = PmiValue::new(value.parse::<f64>().ok()?, PmiQuantity::Length)?;
        WITH_VALUE.contains(&kind).then(|| Self::WithValue {
            kind: kind.to_owned(),
            value,
        })
    }
}

/// The enumerators of `modifiers`, where STEP has a name for each.
/// `all_around` is the kind of the toleranced aspect.
pub(super) fn tolerance_modifiers(modifiers: &[String]) -> Option<Vec<String>> {
    modifiers
        .iter()
        .filter(|modifier| !is_all_around(modifier))
        .map(|modifier| {
            let modifier = modifier.to_ascii_lowercase();
            TOLERANCE_MODIFIERS
                .contains(&modifier.as_str())
                .then(|| format!(".{}.", modifier.to_ascii_uppercase()))
        })
        .collect()
}

pub(super) fn is_all_around(modifier: &str) -> bool {
    modifier.eq_ignore_ascii_case("all_around")
}

/// The enumerator of a defined area unit.
pub(super) fn area_unit(unit: &str) -> Option<String> {
    let unit = unit.to_ascii_uppercase();
    matches!(
        unit.as_str(),
        "CIRCULAR" | "SQUARE" | "RECTANGULAR" | "CYLINDRICAL" | "SPHERICAL"
    )
    .then(|| format!(".{unit}."))
}

impl Builder<'_> {
    /// The optional modifier set of a datum reference.
    pub(super) fn emit_datum_modifiers(&mut self, modifiers: &[DatumModifier]) -> String {
        if modifiers.is_empty() {
            return "$".to_owned();
        }
        let modifiers = modifiers.iter().map(|modifier| match modifier {
            DatumModifier::Simple(modifier) => format!(".{}.", modifier.to_ascii_uppercase()),
            DatumModifier::WithValue { kind, value } => {
                let measure = self.emit_pmi_measure(*value);
                let modifier = self.emitter.emit(
                    "DATUM_REFERENCE_MODIFIER_WITH_VALUE",
                    &format!(".{}.,{measure}", kind.to_ascii_uppercase()),
                );
                modifier.to_string()
            }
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

    /// A named measure item with its qualifiers.
    pub(super) fn emit_pmi_measure_item(
        &mut self,
        value: PmiValue,
        name: &str,
        qualifiers: &[Ref],
    ) -> Ref {
        let (_, typed, unit) = self.pmi_measure_type(value.quantity);
        let measure = format!("{typed}({}),{unit}", Emitter::real(value.value.get()));
        let name = string(name);
        if qualifiers.is_empty() {
            return self
                .emitter
                .emit("MEASURE_REPRESENTATION_ITEM", &format!("{name},{measure}"));
        }
        self.emitter.emit_raw(
            "MEASURE_REPRESENTATION_ITEM",
            &format!(
                "(MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT({measure}) QUALIFIED_REPRESENTATION_ITEM({}) REPRESENTATION_ITEM({name}))",
                refs(qualifiers)
            ),
        )
    }
}
