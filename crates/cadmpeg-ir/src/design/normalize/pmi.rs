// SPDX-License-Identifier: Apache-2.0
//! The tolerance and PMI spellings of §8.
//!
//! A `DimensionModifier::Other` or
//! `ToleranceZoneForm::Other` whose text is one of its type's own names,
//! compared without regard to ASCII case, is that name's arm.

use std::collections::BTreeSet;

use crate::document::Model;
use crate::pmi::zones::ToleranceZoneForm;
use crate::pmi::{dimension_kind_named, DimensionModifier, PmiDefinition, PmiDimensionKind};

/// Puts every PMI dimension's tolerance and modifiers, and every tolerance
/// zone's form, into its one spelling.
pub(super) fn normalize_model(model: &mut Model) {
    for annotation in &mut model.pmi {
        match &mut annotation.definition {
            PmiDefinition::Dimension(dimension) => {
                normalize_modifiers(&mut dimension.modifiers);
                normalize_dimension_kind(&mut dimension.dimension);
            }
            PmiDefinition::GeometricTolerance { zones, .. } => {
                for zone in zones {
                    normalize_zone_form(&mut zone.form);
                }
            }
            PmiDefinition::Datum { .. }
            | PmiDefinition::DatumSystem { .. }
            | PmiDefinition::DatumTarget { .. }
            | PmiDefinition::Presentation(_) => {}
        }
    }
}

/// Replaces each `Other` modifier that names an arm by that arm. The
/// modifiers are a set, so a replaced modifier the set already holds is one
/// member.
fn normalize_modifiers(modifiers: &mut BTreeSet<DimensionModifier>) {
    if !modifiers
        .iter()
        .any(|modifier| matches!(modifier, DimensionModifier::Other(text) if modifier_named(text.as_str()).is_some()))
    {
        return;
    }
    *modifiers = std::mem::take(modifiers)
        .into_iter()
        .map(|modifier| match modifier {
            DimensionModifier::Other(text) => {
                modifier_named(text.as_str()).unwrap_or(DimensionModifier::Other(text))
            }
            arm @ (DimensionModifier::Reference
            | DimensionModifier::Statistical
            | DimensionModifier::ControlledRadius) => arm,
        })
        .collect();
}

/// The modifier arm a text names: `Reference`, which STEP names
/// `auxiliary`, `Statistical`, or `ControlledRadius`.
fn modifier_named(text: &str) -> Option<DimensionModifier> {
    [
        ("reference", DimensionModifier::Reference),
        ("auxiliary", DimensionModifier::Reference),
        ("statistical", DimensionModifier::Statistical),
        ("controlled radius", DimensionModifier::ControlledRadius),
    ]
    .into_iter()
    .find_map(|(name, arm)| text.eq_ignore_ascii_case(name).then_some(arm))
}

fn normalize_dimension_kind(kind: &mut PmiDimensionKind) {
    let PmiDimensionKind::Other(text) = kind else {
        return;
    };
    if let Some(named) = dimension_kind_named(text.as_str()) {
        *kind = named;
    }
}

fn normalize_zone_form(form: &mut ToleranceZoneForm) {
    let ToleranceZoneForm::Other(text) = form else {
        return;
    };
    if text.eq_ignore_ascii_case("cylindrical or circular") {
        *form = ToleranceZoneForm::CylindricalOrCircular;
    } else if text.eq_ignore_ascii_case("spherical") {
        *form = ToleranceZoneForm::Spherical;
    }
}
