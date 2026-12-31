// SPDX-License-Identifier: Apache-2.0
//! Typed STEP-native records for source declarations not held in neutral IR.

use cadmpeg_ir::ids::Identity;
use serde::{Deserialize, Serialize};

pub(crate) const LENGTH_UNITS_ARENA: &str = "length_units";
pub(crate) const LOCALLY_REFINED_SPLINES_ARENA: &str = "locally_refined_splines";
pub(crate) const MANUFACTURING_OPERATIONS_ARENA: &str = "manufacturing_operations";
pub(crate) const TASK_METHOD_GRAPHS_ARENA: &str = "task_method_graphs";
pub(crate) const DESIGN_RECIPES_ARENA: &str = "design_recipes";
pub(crate) const CONFIGURATION_CONTROL_ARENA: &str = "configuration_control";
pub(crate) const KINEMATICS_ARENA: &str = "kinematics";
pub(crate) const HARNESS_ARENA: &str = "harness";
pub(crate) const ADDITIVE_MANUFACTURING_ARENA: &str = "additive_manufacturing";
pub(crate) const LAMINATE_ARENA: &str = "laminate";

/// Resolution status of a STEP length-unit declaration or document fallback.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StepLengthUnitStatus {
    /// One length unit or agreeing scale was declared and resolved.
    Declared,
    /// No length unit was declared; millimetre default was assumed.
    Unspecified,
    /// At least one declared length unit could not be resolved.
    Unresolved,
    /// Multiple declared length units disagree on scale.
    Conflicting,
}

/// One STEP `LENGTH_UNIT` entity declaration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum StepLengthUnitDecl {
    /// An `SI_UNIT` length declaration (prefix is `None` for `$`).
    Si {
        /// STEP instance name (`#id`).
        source_entity: String,
        /// SI unit enumerator (e.g. `METRE`).
        unit: String,
        /// Optional SI prefix enumerator (e.g. `MILLI`), or `None` for `$`.
        prefix: Option<String>,
        /// Effective conversion factor to millimetres.
        factor_to_mm: f64,
    },
    /// A `CONVERSION_BASED_UNIT` length declaration with its conversion chain.
    ConversionBased {
        /// STEP instance name (`#id`).
        source_entity: String,
        /// Declared unit name string (e.g. `inch`).
        name: String,
        /// Conversion factor relative to `reference_unit`.
        conversion_factor: f64,
        /// Referenced length unit in the conversion factor record.
        reference_unit: Box<StepLengthUnitDecl>,
        /// Effective conversion factor to millimetres.
        factor_to_mm: f64,
    },
    /// An unresolvable or unsupported `LENGTH_UNIT` entity.
    Unresolved {
        /// STEP instance name (`#id`).
        source_entity: String,
        /// Why the unit did not resolve.
        reason: String,
        /// Declared conversion-based name, when present.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// Declared SI unit enumerator, when present.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unit: Option<String>,
        /// Declared SI prefix enumerator, when present.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prefix: Option<String>,
        /// Finite conversion factor value, when present.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        conversion_factor: Option<f64>,
        /// Referenced unit declaration, when present.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reference_unit: Option<Box<StepLengthUnitDecl>>,
    },
}

cadmpeg_core::named_optional_field!(deserialize_factor_to_mm, f64, "factor_to_mm");
cadmpeg_core::named_optional_field!(deserialize_assumed_default, String, "assumed_default");
cadmpeg_core::named_optional_field!(deserialize_declared, StepLengthUnitDecl, "declared");
cadmpeg_core::named_optional_field!(deserialize_reason, String, "reason");

/// Length units declared by one `GLOBAL_UNIT_ASSIGNED_CONTEXT`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepContextLengthUnit {
    /// STEP instance name (`#id`) of the context.
    pub(crate) context_entity: String,
    /// Resolution status of this context's length units.
    pub(crate) status: StepLengthUnitStatus,
    /// Resolved factor to millimetres when unique across this context's units.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_factor_to_mm"
    )]
    pub(crate) factor_to_mm: Option<f64>,
    /// Length-unit entities referenced by this context.
    pub(crate) units: Vec<StepLengthUnitDecl>,
}

/// Document-level STEP length-unit declaration and fallback summary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepLengthUnitRecord {
    /// Stable record identity (`step:file:length-unit#document`).
    pub(crate) id: Identity,
    /// Overall document length-unit resolution status.
    pub(crate) status: StepLengthUnitStatus,
    /// Default unit assumed when coordinates remain unscaled (`millimeter`), if any.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_assumed_default"
    )]
    pub(crate) assumed_default: Option<String>,
    /// Effective factor to millimetres applied to unscoped/document coordinates.
    pub(crate) factor_to_mm: f64,
    /// Declared unit when `status` is `declared`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_declared"
    )]
    pub(crate) declared: Option<StepLengthUnitDecl>,
    /// Failure or conflict summary when `status` is `unresolved` or `conflicting`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_reason"
    )]
    pub(crate) reason: Option<String>,
    /// Per-context length-unit declarations, sorted by context entity id.
    pub(crate) contexts: Vec<StepContextLengthUnit>,
    /// Unscoped `LENGTH_UNIT` entities examined when no context declared one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) unscoped_units: Vec<StepLengthUnitDecl>,
}

impl StepLengthUnitRecord {
    pub(crate) fn is_si_millimetre(&self) -> bool {
        fn unit_is_si_mm(decl: &StepLengthUnitDecl) -> bool {
            matches!(
                decl,
                StepLengthUnitDecl::Si {
                    unit,
                    prefix: Some(prefix),
                    ..
                } if unit == "METRE" && prefix == "MILLI"
            )
        }

        self.status == StepLengthUnitStatus::Declared
            && self.declared.as_ref().is_some_and(unit_is_si_mm)
            && self
                .contexts
                .iter()
                .flat_map(|context| context.units.iter())
                .all(unit_is_si_mm)
            && self.unscoped_units.iter().all(unit_is_si_mm)
    }
}
