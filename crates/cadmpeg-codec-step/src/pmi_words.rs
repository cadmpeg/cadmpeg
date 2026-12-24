// SPDX-License-Identifier: Apache-2.0
//! The words of AP242 for the typed words of tolerances, datums and
//! dimensions, which the reader and the writer share.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::pmi::modifiers::{DatumModifier, DefinedAreaUnit, ToleranceModifier};
use cadmpeg_ir::pmi::zones::ToleranceZoneForm;
use cadmpeg_ir::pmi::{DatumTargetForm, DimensionModifier, FitStandard, PmiQuantity, PmiValue};
use cadmpeg_ir::scalar::{Length, PositiveLength};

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

/// The note that a dimension is theoretically exact.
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

/// STEP's own name `text`.
pub(crate) fn native(text: &str) -> Option<NativeName> {
    let text = NonBlankString::new(text)?;
    Some(NativeName::text(cadmpeg_ir::codec_id!("step"), text))
}

/// The text of `name` for an attribute that takes free text. Another codec's
/// text that is a word of STEP there would read back as that word.
pub(crate) fn free_text(name: &NativeName, is_word: impl Fn(&str) -> bool) -> Option<&str> {
    let NativeNameValue::Text(text) = &name.value else {
        return None;
    };
    let own = name.codec.as_str() == "step";
    (own || !is_word(text.as_str())).then_some(text.as_str())
}

/// The modifier that an enumerator names.
pub(crate) fn tolerance_modifier(word: &str) -> Option<ToleranceModifier> {
    arm(TOLERANCE_MODIFIERS, word).or_else(|| native(word).map(ToleranceModifier::Native))
}

pub(crate) fn tolerance_enumerator(modifier: &ToleranceModifier) -> Option<&'static str> {
    enumerator(TOLERANCE_MODIFIERS, modifier)
}

/// The modifier that an enumerator of `simple_datum_reference_modifier` names.
pub(crate) fn datum_modifier(word: &str) -> Option<DatumModifier> {
    arm(DATUM_MODIFIERS, word).or_else(|| native(word).map(DatumModifier::Native))
}

pub(crate) fn datum_enumerator(modifier: &DatumModifier) -> Option<&'static str> {
    enumerator(DATUM_MODIFIERS, modifier)
}

/// The enumerator of a datum reference or tolerance modifier that states the
/// `limit_condition` `word`, which has none regardless of feature size. The
/// outer `None` is another word.
pub(crate) fn limit_condition(word: &str) -> Option<Option<&'static str>> {
    let conditions = [
        (
            "MAXIMUM_MATERIAL_CONDITION",
            Some("MAXIMUM_MATERIAL_REQUIREMENT"),
        ),
        (
            "LEAST_MATERIAL_CONDITION",
            Some("LEAST_MATERIAL_REQUIREMENT"),
        ),
        ("REGARDLESS_OF_FEATURE_SIZE", None),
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

/// Whether the note of `modifier` is [`THEORETICAL`].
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

/// The modifier that a dimensional note or qualifier states.
pub(crate) fn dimension_modifier(text: &str) -> Option<DimensionModifier> {
    typed_dimension_modifier(text).or_else(|| native(text).map(DimensionModifier::Native))
}

/// Whether a dimensional note has a meaning of its own.
pub(crate) fn is_dimension_note(text: &str) -> bool {
    is_theoretical(text) || typed_dimension_modifier(text).is_some()
}

/// ISO 10303's `cylindrical or circular` and `spherical`.
fn typed_zone_form(name: &str) -> Option<ToleranceZoneForm> {
    Some(match name.trim().to_ascii_lowercase().as_str() {
        "cylindrical or circular" => ToleranceZoneForm::CylindricalOrCircular,
        "spherical" => ToleranceZoneForm::Spherical,
        _ => return None,
    })
}

/// The form that the name of a `TOLERANCE_ZONE_FORM` states.
pub(crate) fn zone_form(name: &str) -> Option<ToleranceZoneForm> {
    typed_zone_form(name).or_else(|| native(name).map(ToleranceZoneForm::Native))
}

pub(crate) fn is_zone_form(name: &str) -> bool {
    typed_zone_form(name).is_some()
}

/// The form that the description of a datum target names, without its sizes.
pub(crate) fn target_form(text: &str) -> Option<DatumTargetForm> {
    arm(TARGET_FORMS, text.trim()).or_else(|| native(text).map(DatumTargetForm::Native))
}

pub(crate) fn is_target_form(text: &str) -> bool {
    arm(TARGET_FORMS, text.trim()).is_some()
}

/// The description that names the form of `form`.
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

/// The standard that the source of a `LIMITS_AND_FITS` names.
pub(crate) fn fit_standard(source: &str) -> Option<FitStandard> {
    typed_fit_standard(source).or_else(|| {
        let name = native(source.trim())?;
        Some(FitStandard::Native(Box::new(name)))
    })
}

pub(crate) fn is_fit_standard(source: &str) -> bool {
    typed_fit_standard(source).is_some()
}
