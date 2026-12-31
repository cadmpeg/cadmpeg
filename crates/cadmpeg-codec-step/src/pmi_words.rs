// SPDX-License-Identifier: Apache-2.0
//! The words of AP242 for the typed words of tolerances, datums and
//! dimensions, which the reader and the writer share.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::parameter::Deviations;
use cadmpeg_ir::design::parameter::FitStandard;
use cadmpeg_ir::pmi::modifiers::{DatumModifier, DefinedAreaUnit, ToleranceModifier};
use cadmpeg_ir::pmi::zones::ToleranceZoneForm;
use cadmpeg_ir::pmi::{
    DatumTargetForm, DimensionModifier, GeometricToleranceKind, PmiQuantity, PmiValue,
};
use cadmpeg_ir::products::{AngularGeneral, GeneralTolerance, LinearGeneral, LinearGeneralClass};
use cadmpeg_ir::scalar::{FiniteReal, Length, PositiveLength};

/// AP242 geometric tolerance entity names, neutral kinds, and whether the
/// entity is a subtype of `GEOMETRIC_TOLERANCE_WITH_DATUM_REFERENCE`.
const TOLERANCES: &[(&str, GeometricToleranceKind, bool)] = {
    use GeometricToleranceKind as K;
    &[
        ("STRAIGHTNESS_TOLERANCE", K::Straightness, false),
        ("FLATNESS_TOLERANCE", K::Flatness, false),
        ("ROUNDNESS_TOLERANCE", K::Roundness, false),
        ("CYLINDRICITY_TOLERANCE", K::Cylindricity, false),
        ("COAXIALITY_TOLERANCE", K::Coaxiality, true),
        ("LINE_PROFILE_TOLERANCE", K::LineProfile, false),
        ("SURFACE_PROFILE_TOLERANCE", K::SurfaceProfile, false),
        ("ANGULARITY_TOLERANCE", K::Angularity, true),
        ("PERPENDICULARITY_TOLERANCE", K::Perpendicularity, true),
        ("PARALLELISM_TOLERANCE", K::Parallelism, true),
        ("POSITION_TOLERANCE", K::Position, false),
        ("CONCENTRICITY_TOLERANCE", K::Concentricity, true),
        ("SYMMETRY_TOLERANCE", K::Symmetry, true),
        ("CIRCULAR_RUNOUT_TOLERANCE", K::CircularRunout, true),
        ("TOTAL_RUNOUT_TOLERANCE", K::TotalRunout, true),
    ]
};

pub(crate) fn tolerance_kind(name: &str) -> Option<GeometricToleranceKind> {
    TOLERANCES
        .iter()
        .find(|(entity, _, _)| *entity == name)
        .map(|(_, kind, _)| kind.clone())
}

pub(crate) fn tolerance_entity(kind: &GeometricToleranceKind) -> Option<&'static str> {
    TOLERANCES
        .iter()
        .find(|(_, candidate, _)| candidate == kind)
        .map(|(entity, _, _)| *entity)
}

pub(crate) fn tolerance_needs_datums(kind: &GeometricToleranceKind) -> bool {
    TOLERANCES
        .iter()
        .any(|(_, candidate, needs_datums)| candidate == kind && *needs_datums)
}

const TOLERANCE_MODIFIERS: &[(&str, ToleranceModifier)] = &[
    ("ANY_CROSS_SECTION", ToleranceModifier::AnyCrossSection),
    (
        "ASSOCIATED_LEAST_SQUARE_FEATURE",
        ToleranceModifier::AssociatedLeastSquareFeature,
    ),
    (
        "ASSOCIATED_MAXIMUM_INSCRIBED_FEATURE",
        ToleranceModifier::AssociatedMaximumInscribedFeature,
    ),
    (
        "ASSOCIATED_MINIMUM_INSCRIBED_FEATURE",
        ToleranceModifier::AssociatedMinimumInscribedFeature,
    ),
    (
        "ASSOCIATED_MINMAX_FEATURE",
        ToleranceModifier::AssociatedMinmaxFeature,
    ),
    (
        "ASSOCIATED_TANGENT_FEATURE",
        ToleranceModifier::AssociatedTangentFeature,
    ),
    ("CIRCLE_A", ToleranceModifier::CircleA),
    ("COMMON_ZONE", ToleranceModifier::CommonZone),
    ("CONTINUOUS_FEATURES", ToleranceModifier::ContinuousFeatures),
    ("DERIVED_FEATURE", ToleranceModifier::DerivedFeature),
    ("EACH_ELEMENT", ToleranceModifier::EachElement),
    ("EACH_RADIAL_ELEMENT", ToleranceModifier::EachRadialElement),
    ("FREE_STATE", ToleranceModifier::FreeState),
    ("INDIVIDUALLY", ToleranceModifier::Individually),
    (
        "LEAST_MATERIAL_REQUIREMENT",
        ToleranceModifier::LeastMaterialRequirement,
    ),
    ("LINE_ELEMENT", ToleranceModifier::LineElement),
    ("MAJOR_DIAMETER", ToleranceModifier::MajorDiameter),
    (
        "MAXIMUM_MATERIAL_REQUIREMENT",
        ToleranceModifier::MaximumMaterialRequirement,
    ),
    ("MINOR_DIAMETER", ToleranceModifier::MinorDiameter),
    ("NOT_CONVEX", ToleranceModifier::NotConvex),
    ("OFFSET_ZONE", ToleranceModifier::OffsetZone),
    ("PEAK_HEIGHT", ToleranceModifier::PeakHeight),
    ("PITCH_DIAMETER", ToleranceModifier::PitchDiameter),
    (
        "RECIPROCITY_REQUIREMENT",
        ToleranceModifier::ReciprocityRequirement,
    ),
    (
        "REFERENCE_LEAST_SQUARE_FEATURE_WITH_EXTERNAL_MATERIAL_CONSTRAINT",
        ToleranceModifier::ReferenceLeastSquareFeatureWithExternalMaterialConstraint,
    ),
    (
        "REFERENCE_LEAST_SQUARE_FEATURE_WITH_INTERNAL_MATERIAL_CONSTRAINT",
        ToleranceModifier::ReferenceLeastSquareFeatureWithInternalMaterialConstraint,
    ),
    (
        "REFERENCE_LEAST_SQUARE_FEATURE_WITHOUT_CONSTRAINT",
        ToleranceModifier::ReferenceLeastSquareFeatureWithoutConstraint,
    ),
    (
        "REFERENCE_MAXIMUM_INSCRIBED_FEATURE",
        ToleranceModifier::ReferenceMaximumInscribedFeature,
    ),
    (
        "REFERENCE_MINIMAX_FEATURE_WITH_EXTERNAL_MATERIAL_CONSTRAINT",
        ToleranceModifier::ReferenceMinimaxFeatureWithExternalMaterialConstraint,
    ),
    (
        "REFERENCE_MINIMAX_FEATURE_WITH_INTERNAL_MATERIAL_CONSTRAINT",
        ToleranceModifier::ReferenceMinimaxFeatureWithInternalMaterialConstraint,
    ),
    (
        "REFERENCE_MINIMAX_FEATURE_WITHOUT_CONSTRAINT",
        ToleranceModifier::ReferenceMinimaxFeatureWithoutConstraint,
    ),
    (
        "REFERENCE_MINIMUM_CIRCUMSCRIBED_FEATURE",
        ToleranceModifier::ReferenceMinimumCircumscribedFeature,
    ),
    (
        "SEPARATE_REQUIREMENT",
        ToleranceModifier::SeparateRequirement,
    ),
    ("SEPARATE_ZONES", ToleranceModifier::SeparateZones),
    ("STANDARD_DEVIATION", ToleranceModifier::StandardDeviation),
    (
        "STATISTICAL_TOLERANCE",
        ToleranceModifier::StatisticalTolerance,
    ),
    ("STOCK", ToleranceModifier::Stock),
    ("TANGENT_PLANE", ToleranceModifier::TangentPlane),
    (
        "TOTAL_RANGE_DEVIATIONS",
        ToleranceModifier::TotalRangeDeviations,
    ),
    ("UNITED_FEATURE", ToleranceModifier::UnitedFeature),
    (
        "UNSPECIFIED_ANGULAR_TOLERANCE_ZONE_OFFSET",
        ToleranceModifier::UnspecifiedAngularToleranceZoneOffset,
    ),
    (
        "UNSPECIFIED_LINEAR_TOLERANCE_ZONE_OFFSET",
        ToleranceModifier::UnspecifiedLinearToleranceZoneOffset,
    ),
    ("VALLEY_DEPTH", ToleranceModifier::ValleyDepth),
    ("VARIABLE_ANGLE", ToleranceModifier::VariableAngle),
];

const DATUM_MODIFIERS: &[(&str, DatumModifier)] = &[
    ("FREE_STATE", DatumModifier::FreeState),
    ("BASIC", DatumModifier::Basic),
    ("TRANSLATION", DatumModifier::Translation),
    (
        "LEAST_MATERIAL_REQUIREMENT",
        DatumModifier::LeastMaterialRequirement,
    ),
    (
        "MAXIMUM_MATERIAL_REQUIREMENT",
        DatumModifier::MaximumMaterialRequirement,
    ),
    ("POINT", DatumModifier::Point),
    ("LINE", DatumModifier::Line),
    ("PLANE", DatumModifier::Plane),
    ("ORIENTATION", DatumModifier::Orientation),
    ("ANY_CROSS_SECTION", DatumModifier::AnyCrossSection),
    (
        "ANY_LONGITUDINAL_SECTION",
        DatumModifier::AnyLongitudinalSection,
    ),
    ("CONTACTING_FEATURE", DatumModifier::ContactingFeature),
    ("DISTANCE_VARIABLE", DatumModifier::DistanceVariable),
    (
        "DEGREE_OF_FREEDOM_CONSTRAINT_X",
        DatumModifier::DegreeOfFreedomConstraintX,
    ),
    (
        "DEGREE_OF_FREEDOM_CONSTRAINT_Y",
        DatumModifier::DegreeOfFreedomConstraintY,
    ),
    (
        "DEGREE_OF_FREEDOM_CONSTRAINT_Z",
        DatumModifier::DegreeOfFreedomConstraintZ,
    ),
    (
        "DEGREE_OF_FREEDOM_CONSTRAINT_U",
        DatumModifier::DegreeOfFreedomConstraintU,
    ),
    (
        "DEGREE_OF_FREEDOM_CONSTRAINT_V",
        DatumModifier::DegreeOfFreedomConstraintV,
    ),
    (
        "DEGREE_OF_FREEDOM_CONSTRAINT_W",
        DatumModifier::DegreeOfFreedomConstraintW,
    ),
    ("MINOR_DIAMETER", DatumModifier::MinorDiameter),
    ("MAJOR_DIAMETER", DatumModifier::MajorDiameter),
    ("PITCH_DIAMETER", DatumModifier::PitchDiameter),
];

const AREA_UNITS: &[(&str, DefinedAreaUnit)] = &[
    ("CIRCULAR", DefinedAreaUnit::Circular),
    ("CYLINDRICAL", DefinedAreaUnit::Cylindrical),
    ("RECTANGULAR", DefinedAreaUnit::Rectangular),
    ("SPHERICAL", DefinedAreaUnit::Spherical),
    ("SQUARE", DefinedAreaUnit::Square),
];

const TARGET_FORMS: &[(&str, DatumTargetForm)] = &[
    ("point", DatumTargetForm::Point),
    ("line", DatumTargetForm::Line { length: None }),
    (
        "rectangle",
        DatumTargetForm::Rectangle {
            length: None,
            width: None,
        },
    ),
    ("circle", DatumTargetForm::Circle { diameter: None }),
    (
        "circular curve",
        DatumTargetForm::CircularCurve { diameter: None },
    ),
    ("area", DatumTargetForm::Area),
    ("curve", DatumTargetForm::Curve),
];

pub(crate) const THEORETICAL: &str = "theoretical";

fn arm<T: Clone>(table: &[(&str, T)], word: &str) -> Option<T> {
    let row = table
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(word));
    row.map(|(_, arm)| arm.clone())
}

fn enumerator<T: PartialEq>(table: &'static [(&str, T)], arm: &T) -> Option<&'static str> {
    let row = table.iter().find(|(_, typed)| typed == arm);
    row.map(|(name, _)| *name)
}

pub(crate) fn native(text: &str) -> Option<NativeName> {
    let text = NonBlankString::new(text)?;
    Some(NativeName::text(cadmpeg_ir::codec_id!("step"), text))
}

pub(crate) fn free_text(name: &NativeName, is_word: impl Fn(&str) -> bool) -> Option<&str> {
    let NativeNameValue::Text(text) = &name.value else {
        return None;
    };
    let own = name.codec.as_str() == "step";
    (own || !is_word(text.as_str())).then_some(text.as_str())
}

pub(crate) fn tolerance_modifier(word: &str) -> Option<ToleranceModifier> {
    arm(TOLERANCE_MODIFIERS, word).or_else(|| native(word).map(ToleranceModifier::Native))
}

pub(crate) fn tolerance_enumerator(modifier: &ToleranceModifier) -> Option<&'static str> {
    enumerator(TOLERANCE_MODIFIERS, modifier)
}

pub(crate) fn datum_modifier(word: &str) -> Option<DatumModifier> {
    arm(DATUM_MODIFIERS, word).or_else(|| native(word).map(DatumModifier::Native))
}

pub(crate) fn datum_enumerator(modifier: &DatumModifier) -> Option<&'static str> {
    enumerator(DATUM_MODIFIERS, modifier)
}

pub(crate) fn limit_condition(word: &str) -> Option<&'static [&'static str]> {
    let conditions: [(&str, &[&str]); 3] = [
        (
            "MAXIMUM_MATERIAL_CONDITION",
            &["MAXIMUM_MATERIAL_REQUIREMENT"],
        ),
        ("LEAST_MATERIAL_CONDITION", &["LEAST_MATERIAL_REQUIREMENT"]),
        ("REGARDLESS_OF_FEATURE_SIZE", &[]),
    ];
    arm(&conditions, word)
}

/// The modifier that an enumerator of `datum_reference_modifier_type` names.
/// `None` is a value that the modifier cannot have. A modifier that AP242 does
/// not name is `Native`, which has no value.
pub(crate) fn valued_datum_modifier(word: &str, value: Option<PmiValue>) -> Option<DatumModifier> {
    let length = value.filter(|value| value.quantity == PmiQuantity::Length);
    let length = length.map(|value| value.value);
    let positive = length.and_then(|value| PositiveLength::new(value.get()));
    match word.to_ascii_uppercase().as_str() {
        "CIRCULAR_OR_CYLINDRICAL" => {
            positive.map(|diameter| DatumModifier::CircularOrCylindrical { diameter })
        }
        "DISTANCE" => length.map(|value| DatumModifier::Distance {
            distance: Length::from_assigned_real(value),
        }),
        "PROJECTED" => positive.map(|length| DatumModifier::Projected { length }),
        "SPHERICAL" => positive.map(|diameter| DatumModifier::Spherical { diameter }),
        _ => native(word).map(DatumModifier::Native),
    }
}

/// The enumerator and the value of a modifier that has a value, which ISO
/// 10303-47 `datum_reference_modifier_with_value` WR1 makes positive.
pub(crate) fn datum_value(modifier: &DatumModifier) -> Option<(&'static str, PmiValue)> {
    let (word, value) = match modifier {
        DatumModifier::CircularOrCylindrical { diameter } => {
            ("CIRCULAR_OR_CYLINDRICAL", diameter.get())
        }
        DatumModifier::Distance { distance } => ("DISTANCE", distance.get()),
        DatumModifier::Projected { length } => ("PROJECTED", length.get()),
        DatumModifier::Spherical { diameter } => ("SPHERICAL", diameter.get()),
        _ => return None,
    };
    let value = PositiveLength::new(value)?;
    Some((word, PmiValue::new(value.get(), PmiQuantity::Length)?))
}

pub(crate) fn area_unit(word: &str) -> Option<DefinedAreaUnit> {
    arm(AREA_UNITS, word).or_else(|| native(word).map(DefinedAreaUnit::Native))
}

pub(crate) fn area_enumerator(unit: &DefinedAreaUnit) -> Option<&'static str> {
    enumerator(AREA_UNITS, unit)
}

pub(crate) fn is_theoretical(text: &str) -> bool {
    text.trim().eq_ignore_ascii_case(THEORETICAL)
}

pub(crate) fn is_theoretical_modifier(modifier: &DimensionModifier) -> bool {
    match modifier {
        DimensionModifier::TheoreticallyExact => true,
        DimensionModifier::Native(name) => {
            free_text(name, is_theoretical).is_some_and(is_theoretical)
        }
        _ => false,
    }
}

fn typed_dimension_modifier(text: &str) -> Option<DimensionModifier> {
    Some(match text.trim().to_ascii_lowercase().as_str() {
        "reference" | "auxiliary" => DimensionModifier::Reference,
        "statistical" => DimensionModifier::Statistical,
        "controlled radius" => DimensionModifier::ControlledRadius,
        "envelope" | "envelope requirement" => DimensionModifier::Envelope,
        "independency" => DimensionModifier::Independency,
        _ => return None,
    })
}

pub(crate) fn dimension_modifier(text: &str) -> Option<DimensionModifier> {
    typed_dimension_modifier(text).or_else(|| native(text).map(DimensionModifier::Native))
}

pub(crate) fn is_dimension_note(text: &str) -> bool {
    is_theoretical(text) || typed_dimension_modifier(text).is_some()
}

/// The name of a `PROPERTY_DEFINITION` that states a note as text (CAx-IF AP242
/// PMI Recommended Practices 4.1 §7.4).
pub(crate) const SEMANTIC_TEXT: &str = "semantic text";

pub(crate) fn is_semantic_text(name: &str) -> bool {
    name.trim().eq_ignore_ascii_case(SEMANTIC_TEXT)
}

/// Whether `name` is the label that a source gives to a dimension, such as
/// `Oriented Linear Dimension.1`.
pub(crate) fn is_dimension_label(name: &str) -> bool {
    let numbered =
        |number: &str| !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit());
    let label = match name.rsplit_once('.') {
        Some((label, number)) if numbered(number.trim()) => label,
        _ => name,
    };
    let mut words = label.split_ascii_whitespace();
    let last = words.next_back();
    words.next().is_some() && last.is_some_and(|word| word.eq_ignore_ascii_case("dimension"))
}

/// ISO 10303's `cylindrical or circular` and `spherical`.
fn typed_zone_form(name: &str) -> Option<ToleranceZoneForm> {
    Some(match name.trim().to_ascii_lowercase().as_str() {
        "cylindrical or circular" => ToleranceZoneForm::CylindricalOrCircular,
        "spherical" => ToleranceZoneForm::Spherical,
        _ => return None,
    })
}

pub(crate) fn zone_form(name: &str) -> Option<ToleranceZoneForm> {
    typed_zone_form(name).or_else(|| native(name).map(ToleranceZoneForm::Native))
}

pub(crate) fn is_zone_form(name: &str) -> bool {
    typed_zone_form(name).is_some()
}

pub(crate) fn target_form(text: &str) -> Option<DatumTargetForm> {
    arm(TARGET_FORMS, text.trim()).or_else(|| native(text).map(DatumTargetForm::Native))
}

pub(crate) fn is_target_form(text: &str) -> bool {
    arm(TARGET_FORMS, text.trim()).is_some()
}

pub(crate) fn target_form_name(form: &DatumTargetForm) -> Option<&'static str> {
    let form = std::mem::discriminant(form);
    let mut rows = TARGET_FORMS.iter();
    let row = rows.find(|(_, typed)| std::mem::discriminant(typed) == form);
    row.map(|(name, _)| *name)
}

fn typed_fit_standard(source: &str) -> Option<FitStandard> {
    let compact = source
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect::<String>()
        .to_ascii_lowercase();
    match compact.as_str() {
        "iso286" => Some(FitStandard::Iso286),
        "ansib41" => Some(FitStandard::AnsiB41),
        _ => None,
    }
}

pub(crate) fn fit_standard(source: &str) -> Option<FitStandard> {
    typed_fit_standard(source).or_else(|| {
        let name = native(source.trim())?;
        Some(FitStandard::Native(Box::new(name)))
    })
}

pub(crate) fn is_fit_standard(source: &str) -> bool {
    typed_fit_standard(source).is_some()
}

/// The name of a `PROPERTY_DEFINITION` and the `DESCRIPTIVE_REPRESENTATION_ITEM`
/// dimensional note text used to carry product-scoped general tolerance rules
/// and dimension inheritance in AP242 Edition 2 and Edition 3.
pub(crate) const GENERAL_TOLERANCE: &str = "general tolerance";

/// The name of a `PROPERTY_DEFINITION` on a dimensional characteristic that
/// stores the lookup decimal-place key for a `by_decimals` general tolerance.
pub(crate) const GENERAL_TOLERANCE_DECIMALS: &str = "general tolerance decimals";

pub(crate) fn is_general_tolerance_property(name: &str) -> bool {
    let name = name.trim();
    name.eq_ignore_ascii_case(GENERAL_TOLERANCE)
        || name.eq_ignore_ascii_case(GENERAL_TOLERANCE_DECIMALS)
}

pub(crate) fn is_general_tolerance_note(text: &str) -> bool {
    text.trim().eq_ignore_ascii_case(GENERAL_TOLERANCE)
}

pub(crate) const ISO_2768_CLASS: &str = "iso 2768 class";
pub(crate) const LINEAR_UNIFORM: &str = "linear uniform";
pub(crate) const LINEAR_ISO_2768: &str = "linear iso 2768";
pub(crate) const LINEAR_BY_DECIMALS: &str = "linear by decimals";
pub(crate) const ANGULAR_UNIFORM: &str = "angular uniform";
pub(crate) const ANGULAR_BY_DECIMALS: &str = "angular by decimals";
pub(crate) const GENERAL_TOLERANCE_ENTRY: &str = "entry";
pub(crate) const GENERAL_TOLERANCE_DECIMALS_ITEM: &str = "decimals";
pub(crate) const GENERAL_TOLERANCE_LOWER: &str = "lower deviation";
pub(crate) const GENERAL_TOLERANCE_UPPER: &str = "upper deviation";

pub(crate) fn iso2768_class_code(class: LinearGeneralClass) -> &'static str {
    match class {
        LinearGeneralClass::Fine => "f",
        LinearGeneralClass::Medium => "m",
        LinearGeneralClass::Coarse => "c",
        LinearGeneralClass::VeryCoarse => "v",
    }
}

pub(crate) fn iso2768_class_from_code(code: &str) -> Option<LinearGeneralClass> {
    match code.trim().to_ascii_lowercase().as_str() {
        "f" | "fine" => Some(LinearGeneralClass::Fine),
        "m" | "medium" => Some(LinearGeneralClass::Medium),
        "c" | "coarse" => Some(LinearGeneralClass::Coarse),
        "v" | "very coarse" | "very_coarse" => Some(LinearGeneralClass::VeryCoarse),
        _ => None,
    }
}

/// ISO 2768-1 table 1 nominal ranges and symmetric deviations, in millimetres.
const ISO_2768_RANGES: [[f64; 2]; 8] = [
    [0.5, 3.0],
    [3.0, 6.0],
    [6.0, 30.0],
    [30.0, 120.0],
    [120.0, 400.0],
    [400.0, 1000.0],
    [1000.0, 2000.0],
    [2000.0, 4000.0],
];

const ISO_2768_DEVIATIONS: [(LinearGeneralClass, [f64; 8]); 4] = [
    (
        LinearGeneralClass::Fine,
        [0.05, 0.05, 0.1, 0.15, 0.2, 0.3, 0.5, 0.0],
    ),
    (
        LinearGeneralClass::Medium,
        [0.1, 0.1, 0.2, 0.3, 0.5, 0.8, 1.2, 2.0],
    ),
    (
        LinearGeneralClass::Coarse,
        [0.2, 0.3, 0.5, 0.8, 1.2, 2.0, 3.0, 4.0],
    ),
    (
        LinearGeneralClass::VeryCoarse,
        [0.0, 0.5, 1.0, 1.5, 2.5, 4.0, 6.0, 8.0],
    ),
];

/// Resolves the symmetric ISO 2768-1 table 1 deviation for `size` (in mm).
/// Returns `None` for out-of-range sizes or empty table cells.
pub(crate) fn iso2768_deviations(class: LinearGeneralClass, size: f64) -> Option<Deviations> {
    let abs = size.abs();
    let index = ISO_2768_RANGES
        .iter()
        .position(|[above, up_to]| abs > *above && abs <= *up_to)?;
    let (_, row) = ISO_2768_DEVIATIONS
        .iter()
        .find(|(candidate, _)| *candidate == class)?;
    let half = row[index];
    if half <= 0.0 {
        return None;
    }
    Some(Deviations {
        lower: FiniteReal::new(-half)?,
        upper: FiniteReal::new(half)?,
    })
}

/// Resolves the deviations implied by `general` for a dimension of `quantity`,
/// optional lookup `decimals`, and optional nominal value `size`.
pub(crate) fn resolve_general_deviations(
    general: &GeneralTolerance,
    quantity: PmiQuantity,
    decimals: Option<u8>,
    size: Option<f64>,
) -> Option<Deviations> {
    match quantity {
        PmiQuantity::Length => match general.linear.as_ref()? {
            LinearGeneral::Iso2768(class) => iso2768_deviations(*class, size?),
            LinearGeneral::ByDecimals(entries) => entries.get(&decimals?).cloned(),
            LinearGeneral::Uniform(deviations) => Some(deviations.clone()),
        },
        PmiQuantity::Angle => match general.angular.as_ref()? {
            AngularGeneral::ByDecimals(entries) => entries.get(&decimals?).cloned(),
            AngularGeneral::Uniform(deviations) => Some(deviations.clone()),
        },
        PmiQuantity::Ratio | PmiQuantity::Area => None,
    }
}
