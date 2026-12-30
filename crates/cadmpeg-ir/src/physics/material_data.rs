// SPDX-License-Identifier: Apache-2.0
//! Engineering data of a physical material: properties with their conditions,
//! statistical bases, and sources.
//!
//! Densities are kilograms per cubic millimetre and thicknesses millimetres,
//! as elsewhere in the model; every other quantity is in SI units.

#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::scalar::{FiniteReal, NonNegativeLength, NonNegativeReal, PositiveReal};

/// The engineering data that a source keeps for a material.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New, Default)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct MaterialData {
    /// Designation of the material.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_designation"
    )]
    pub designation: Option<String>,
    /// Family of the material.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_family"
    )]
    pub family: Option<MaterialFamily>,
    /// Description.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_description"
    )]
    pub description: Option<String>,
    /// Other designations of the same material.
    pub other_designations: Vec<String>,
    /// Designations of similar materials.
    pub similar_to: Vec<String>,
    /// Sources that the properties cite.
    pub sources: Vec<MaterialSource>,
    /// Properties. Several entries of one kind hold under different
    /// conditions or on different bases.
    pub properties: Vec<MaterialProperty>,
}

/// A family of materials.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum MaterialFamily {
    /// Wood.
    Wood,
    /// A polymer.
    Polymer,
    /// A glass.
    Glass,
    /// A metal.
    Metal,
    /// Another family.
    Other,
}

/// A source of material data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct MaterialSource {
    /// Key of the source within the material.
    pub key: String,
    /// Title.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_title"
    )]
    pub title: Option<String>,
    /// Kind of the source.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_kind"
    )]
    pub kind: Option<MaterialSourceKind>,
    /// License of the data.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_license"
    )]
    pub license: Option<String>,
    /// Citation or address.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_reference"
    )]
    pub reference: Option<String>,
}

/// The kind of a source of material data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum MaterialSourceKind {
    /// Supplied by the user.
    UserSupplied,
    /// A measurement.
    Measurement,
    /// A published reference.
    PublicReference,
    /// Values for illustration only.
    Illustrative,
}

/// One property of a material, with the conditions it holds under.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct MaterialProperty {
    /// The property.
    pub value: MaterialValue,
    /// The conditions.
    pub conditions: MaterialConditions,
    /// The statistical basis of the value.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_basis"
    )]
    pub basis: Option<MaterialBasis>,
    /// Key of the cited source.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_source"
    )]
    pub source: Option<String>,
}

/// The value of a material property, in SI units. A per-axis value names the
/// material axes that it refers to.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum MaterialValue {
    /// Mass per unit volume.
    Density {
        /// Density in kilograms per cubic millimetre.
        density: PositiveReal,
    },
    /// Linear elasticity.
    Elasticity {
        /// The elastic constants.
        model: ElasticModel,
    },
    /// Ultimate tensile strength.
    TensileStrength {
        /// Stress in pascals.
        pressure: PositiveReal,
    },
    /// Ultimate compressive strength.
    CompressiveStrength {
        /// Stress in pascals.
        pressure: PositiveReal,
    },
    /// Yield strength.
    YieldStrength {
        /// Stress in pascals.
        pressure: PositiveReal,
    },
    /// Ultimate shear strength.
    ShearStrength {
        /// Stress in pascals.
        pressure: PositiveReal,
    },
    /// Thermal conductivity.
    ThermalConductivity {
        /// The axes.
        axes: MaterialAxes,
        /// Conductivity along each axis, in watts per metre kelvin.
        conductivity: [PositiveReal; 3],
    },
    /// Linear thermal expansion.
    ThermalExpansion {
        /// The axes.
        axes: MaterialAxes,
        /// Coefficient along each axis, per kelvin.
        expansion: [FiniteReal; 3],
    },
    /// Specific heat capacity.
    SpecificHeat {
        /// Heat capacity in joules per kilogram kelvin.
        heat: PositiveReal,
    },
    /// Elongation at break.
    BreakElongation {
        /// Strain as a ratio.
        strain: NonNegativeReal,
    },
    /// Stress under the proof load of a fastener.
    ProofStress {
        /// Stress in pascals.
        pressure: PositiveReal,
    },
    /// Hardness.
    Hardness {
        /// The scale.
        scale: HardnessScale,
        /// The hardness number.
        number: PositiveReal,
    },
    /// Heat deflection temperature.
    HeatDeflection {
        /// Temperature in kelvins.
        temperature: PositiveReal,
        /// Load in pascals.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_load"
        )]
        load: Option<PositiveReal>,
    },
    /// Flexural strength.
    FlexuralStrength {
        /// Stress in pascals.
        pressure: PositiveReal,
    },
    /// Flexural modulus.
    FlexuralModulus {
        /// Stress in pascals.
        pressure: PositiveReal,
    },
    /// Tensile modulus.
    TensileModulus {
        /// Stress in pascals.
        pressure: PositiveReal,
    },
    /// Compressive yield strength.
    CompressiveYieldStrength {
        /// Stress in pascals.
        pressure: PositiveReal,
    },
    /// Ultimate bearing strength.
    BearingUltimateStrength {
        /// Stress in pascals.
        pressure: PositiveReal,
        /// Edge distance divided by the hole's diameter.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_edge_distance_ratio"
        )]
        edge_distance_ratio: Option<PositiveReal>,
    },
    /// Bearing yield strength.
    BearingYieldStrength {
        /// Stress in pascals.
        pressure: PositiveReal,
        /// Edge distance divided by the hole's diameter.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_edge_distance_ratio"
        )]
        edge_distance_ratio: Option<PositiveReal>,
    },
    /// Modulus in compression.
    CompressionModulus {
        /// Stress in pascals.
        pressure: PositiveReal,
    },
    /// Shear modulus.
    ShearModulus {
        /// Stress in pascals.
        pressure: PositiveReal,
    },
}

/// The constants of linear elasticity.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum ElasticModel {
    /// The same in every direction.
    Isotropic {
        /// Young's modulus in pascals.
        young_modulus: PositiveReal,
        /// Poisson's ratio.
        poisson_ratio: FiniteReal,
    },
    /// Symmetric about three axes.
    Orthotropic {
        /// The axes.
        axes: MaterialAxes,
        /// Young's moduli E1, E2, and E3 in pascals.
        young_moduli: [PositiveReal; 3],
        /// Shear moduli G12, G23, and G31 in pascals.
        shear_moduli: [PositiveReal; 3],
        /// Poisson's ratios ν12, ν23, and ν31.
        poisson_ratios: [FiniteReal; 3],
    },
}

/// The axes that a direction-dependent property refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum MaterialAxes {
    /// The material's axes 1, 2, and 3.
    Principal,
    /// Along the grain, radial, and tangential to the growth rings.
    WoodGrain,
}

/// A hardness scale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum HardnessScale {
    /// Brinell.
    Brinell,
    /// Vickers.
    Vickers,
    /// Rockwell B.
    RockwellB,
    /// Rockwell C.
    RockwellC,
    /// Shore A.
    ShoreA,
    /// Shore D.
    ShoreD,
}

/// The statistical basis of a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum MaterialBasis {
    /// A minimum.
    Minimum,
    /// A typical value.
    Typical,
    /// A nominal value.
    Nominal,
    /// A characteristic value.
    Characteristic,
    /// At least 99 % of the population exceeds it with 95 % confidence.
    ABasis,
    /// At least 90 % of the population exceeds it with 95 % confidence.
    BBasis,
    /// A maximum.
    Maximum,
}

/// Whether a query temperature falls inside a property's declared applicability
/// condition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TemperatureApplicability {
    /// The query temperature satisfies the declared temperature point or range.
    InRange,
    /// The query temperature falls outside the declared temperature point or range.
    OutOfRange,
    /// No valid temperature condition is stated, or the query temperature is not finite.
    Unresolved,
}

/// The conditions a property holds under. A condition that is absent is not
/// stated.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New, Default)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct MaterialConditions {
    /// Temperature in kelvins.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_temperature"
    )]
    pub temperature: Option<PositiveReal>,
    /// Least and greatest temperature in kelvins over which the property
    /// applies. Absent when both bounds are `None`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_temperature_range"
    )]
    pub temperature_range: Option<[Option<PositiveReal>; 2]>,
    /// Mass of water divided by the dry mass.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_moisture"
    )]
    pub moisture: Option<NonNegativeReal>,
    /// Strain rate per second.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_strain_rate"
    )]
    pub strain_rate: Option<NonNegativeReal>,
    /// Treatment or temper.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_state"
    )]
    pub state: Option<String>,
    /// Test method.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_method"
    )]
    pub method: Option<String>,
    /// Direction of the load or of the measurement.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_direction"
    )]
    pub direction: Option<MaterialDirection>,
    /// Form of the product.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_product_form"
    )]
    pub product_form: Option<ProductForm>,
    /// Least and greatest thickness.
    pub thickness: [Option<NonNegativeLength>; 2],
}

const TEMPERATURE_POINT_RELATIVE_TOLERANCE: f64 = 1.0e-9;

impl MaterialConditions {
    /// Checks whether `query_kelvin` falls within this condition's declared
    /// `temperature_range` (preferred when present) or exact `temperature`.
    /// Returns [`TemperatureApplicability::Unresolved`] when no valid
    /// temperature condition is stated or the range is reversed.
    #[must_use]
    pub fn temperature_applicability(&self, query_kelvin: f64) -> TemperatureApplicability {
        if !query_kelvin.is_finite() {
            return TemperatureApplicability::Unresolved;
        }
        match self.temperature_range.unwrap_or([None, None]) {
            [Some(low), Some(high)] => {
                if low.get() > high.get() {
                    TemperatureApplicability::Unresolved
                } else if query_kelvin >= low.get() && query_kelvin <= high.get() {
                    TemperatureApplicability::InRange
                } else {
                    TemperatureApplicability::OutOfRange
                }
            }
            [Some(low), None] => {
                if query_kelvin >= low.get() {
                    TemperatureApplicability::InRange
                } else {
                    TemperatureApplicability::OutOfRange
                }
            }
            [None, Some(high)] => {
                if query_kelvin <= high.get() {
                    TemperatureApplicability::InRange
                } else {
                    TemperatureApplicability::OutOfRange
                }
            }
            [None, None] => match self.temperature {
                Some(point) => {
                    let tol = TEMPERATURE_POINT_RELATIVE_TOLERANCE * point.get().max(1.0);
                    if (query_kelvin - point.get()).abs() <= tol {
                        TemperatureApplicability::InRange
                    } else {
                        TemperatureApplicability::OutOfRange
                    }
                }
                None => TemperatureApplicability::Unresolved,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{MaterialConditions, TemperatureApplicability};
    use crate::scalar::PositiveReal;
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn temperature_range_omits_when_empty_and_round_trips() {
        let empty = MaterialConditions::default();
        let wire = json::to_value(&empty).expect("serialize empty conditions");
        assert!(wire.get("temperature_range").is_none());
        assert_eq!(
            json::from_value::<MaterialConditions>(wire).expect("deserialize empty"),
            empty
        );

        let ranged = MaterialConditions {
            temperature_range: Some([PositiveReal::new(293.15), PositiveReal::new(353.15)]),
            ..MaterialConditions::default()
        };
        let wire = json::to_value(&ranged).expect("serialize ranged conditions");
        assert_eq!(
            wire["temperature_range"],
            cadmpeg_core::json!([293.15, 353.15])
        );
        assert_eq!(
            json::from_value::<MaterialConditions>(wire).expect("deserialize ranged"),
            ranged
        );
    }

    #[test]
    fn temperature_applicability_distinguishes_in_out_and_unresolved() {
        let c_to_k = |c: f64| c + 273.15;
        let unresolved = MaterialConditions::default();
        assert_eq!(
            unresolved.temperature_applicability(c_to_k(70.0)),
            TemperatureApplicability::Unresolved
        );

        let wide = MaterialConditions {
            temperature_range: Some([
                PositiveReal::new(c_to_k(20.0)),
                PositiveReal::new(c_to_k(80.0)),
            ]),
            ..MaterialConditions::default()
        };
        assert_eq!(
            wide.temperature_applicability(c_to_k(20.0)),
            TemperatureApplicability::InRange
        );
        assert_eq!(
            wide.temperature_applicability(c_to_k(70.0)),
            TemperatureApplicability::InRange
        );
        assert_eq!(
            wide.temperature_applicability(c_to_k(80.0)),
            TemperatureApplicability::InRange
        );
        assert_eq!(
            wide.temperature_applicability(c_to_k(90.0)),
            TemperatureApplicability::OutOfRange
        );

        let narrow = MaterialConditions {
            temperature_range: Some([
                PositiveReal::new(c_to_k(20.0)),
                PositiveReal::new(c_to_k(60.0)),
            ]),
            ..MaterialConditions::default()
        };
        assert_eq!(
            narrow.temperature_applicability(c_to_k(70.0)),
            TemperatureApplicability::OutOfRange
        );

        let reversed = MaterialConditions {
            temperature_range: Some([
                PositiveReal::new(c_to_k(80.0)),
                PositiveReal::new(c_to_k(20.0)),
            ]),
            ..MaterialConditions::default()
        };
        assert_eq!(
            reversed.temperature_applicability(c_to_k(50.0)),
            TemperatureApplicability::Unresolved
        );
    }
}

/// A direction in a material.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum MaterialDirection {
    /// Axis 1.
    Axis1,
    /// Axis 2.
    Axis2,
    /// Axis 3.
    Axis3,
    /// Along the grain or the rolling direction.
    Longitudinal,
    /// Radial to the growth rings.
    Radial,
    /// Tangential to the growth rings.
    Tangential,
    /// In the plane of the layers.
    Xy,
    /// In a plane normal to the layers.
    Xz,
    /// Normal to the layers.
    Z,
    /// Across the rolling direction, in the width.
    LongTransverse,
    /// Across the rolling direction, in the thickness.
    ShortTransverse,
}

/// The form of a product.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum ProductForm {
    /// Sheet.
    Sheet,
    /// Plate.
    Plate,
    /// Bar.
    Bar,
    /// Wire.
    Wire,
    /// Tube.
    Tube,
    /// Extrusion.
    Extrusion,
    /// Die forging.
    Forging,
    /// Hand forging.
    HandForging,
    /// Casting.
    Casting,
}

cadmpeg_core::named_optional_field!(deserialize_basis<T>, T, "basis");
cadmpeg_core::named_optional_field!(deserialize_description<T>, T, "description");
cadmpeg_core::named_optional_field!(deserialize_designation<T>, T, "designation");
cadmpeg_core::named_optional_field!(deserialize_direction<T>, T, "direction");
cadmpeg_core::named_optional_field!(deserialize_edge_distance_ratio<T>, T, "edge_distance_ratio");
cadmpeg_core::named_optional_field!(deserialize_family<T>, T, "family");
cadmpeg_core::named_optional_field!(deserialize_kind<T>, T, "kind");
cadmpeg_core::named_optional_field!(deserialize_license<T>, T, "license");
cadmpeg_core::named_optional_field!(deserialize_load<T>, T, "load");
cadmpeg_core::named_optional_field!(deserialize_method<T>, T, "method");
cadmpeg_core::named_optional_field!(deserialize_moisture<T>, T, "moisture");
cadmpeg_core::named_optional_field!(deserialize_product_form<T>, T, "product_form");
cadmpeg_core::named_optional_field!(deserialize_reference<T>, T, "reference");
cadmpeg_core::named_optional_field!(deserialize_source<T>, T, "source");
cadmpeg_core::named_optional_field!(deserialize_state<T>, T, "state");
cadmpeg_core::named_optional_field!(deserialize_strain_rate<T>, T, "strain_rate");
cadmpeg_core::named_optional_field!(deserialize_temperature<T>, T, "temperature");
cadmpeg_core::named_optional_field!(deserialize_temperature_range<T>, T, "temperature_range");
cadmpeg_core::named_optional_field!(deserialize_title<T>, T, "title");
