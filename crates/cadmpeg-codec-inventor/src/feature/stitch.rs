// SPDX-License-Identifier: Apache-2.0
//! Stitch Surface features
//! ([spec §13.12](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/inventor.md#1312-stitch-surface)).
//!
//! Slot 0 of the six-slot record is the object collection of the surface-body
//! wrappers that the stitch joins, and slot 2 is the wrapper of the result.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_ir::native::bytes::NativeBytes;
use cadmpeg_ir::scalar::{Length, PositiveLength};

use super::{
    PmDcFeature, PmDcFeatureProperty, PmDcFeaturePropertyKind, PmDcFeatureReferenceFamily,
    ProjectionIndex,
};
use crate::label::ClassId;
use crate::units::MM_PER_CM;

pub(super) const CLASS_ID: ClassId = ClassId(NativeBytes::new([
    0x60, 0x8b, 0xa3, 0x9e, 0xd6, 0x11, 0x74, 0x73, 0x27, 0x99, 0x43, 0xad, 0x7f, 0xbe, 0x0b, 0x63,
]));

pub(crate) const TAG: &str = "stitch";

pub(super) const RESULT_SLOT: usize = 2;

const SLOT_COUNT: usize = 6;

pub(crate) const CONTROL_SLOTS: [usize; 2] = [3, 5];

const TOLERANCE_SLOT: usize = 4;

pub(crate) fn millimetres(parameter: &crate::design::PmDcParameter) -> Option<Length> {
    Length::new(parameter.model_value.get() * MM_PER_CM)
}

pub(crate) fn operation<'a>(
    source: &PmDcFeature,
    property: impl Fn(u32) -> Option<&'a PmDcFeatureProperty>,
    length: impl Fn(u32) -> Option<Length>,
) -> Result<(&'a PmDcFeatureProperty, super::operation::Operation), &'static str> {
    let slots = source.properties.references();
    if slots.len() != SLOT_COUNT {
        return Err("the property vector differs from the six-slot form");
    }
    if slots[1].index() != 0 {
        return Err("slot 1 is not null");
    }
    let slot = |slot: usize| property(slots[slot].index());
    let body = |reference: u32| {
        property(reference)
            .filter(|body| matches!(body.kind, PmDcFeaturePropertyKind::SurfaceBody { .. }))
    };
    let wrappers = match slot(0).map(|property| &property.kind) {
        Some(PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::ObjectCollection,
            items,
        }) => items
            .references()
            .iter()
            .map(|reference| Some(body(reference.index())?.id()))
            .collect::<Option<Vec<_>>>(),
        _ => None,
    }
    .filter(|wrappers| {
        let mut distinct = std::collections::HashSet::new();
        !wrappers.is_empty() && wrappers.iter().all(|wrapper| distinct.insert(wrapper))
    })
    .ok_or("slot 0 is not an object collection of distinct surface bodies")?;
    if !CONTROL_SLOTS.into_iter().all(|control| {
        matches!(
            slot(control).map(|property| &property.kind),
            Some(PmDcFeaturePropertyKind::Boolean { .. })
        )
    }) {
        return Err("slots 3 and 5 are not Booleans");
    }
    let result = body(slots[RESULT_SLOT].index()).ok_or(super::NO_RESULT)?;
    let gap_tolerance = length(slots[TOLERANCE_SLOT].index())
        .and_then(|length| PositiveLength::try_from(length).ok())
        .ok_or("slot 4 is not a positive tolerance")?;
    let operation = super::operation::Operation::Stitch {
        bodies: match wrappers.as_slice() {
            [one] => super::maps::BodyOperand::one(one.clone()),
            _ => super::maps::BodyOperand::set(wrappers),
        },
        gap: Some(gap_tolerance),
    };
    Ok((result, operation))
}

pub(super) fn project(
    ctx: &DecodeContext<'_>,
    source: &PmDcFeature,
    index: &ProjectionIndex<'_>,
) -> super::Admitted {
    let token = source.identity.segment_token.as_str();
    let (wrapper, operation) = operation(
        source,
        |reference| super::resolve_property(token, reference, index),
        |reference| super::raw_length_reference(token, reference, index),
    )?;
    let result = cadmpeg_core::text::NonBlankString::new(wrapper.id())
        .and_then(|body| super::charged_result(ctx, &source.identity, vec![body], wrapper.id()));
    super::noted_result(ctx, source, index, result, operation).ok_or(super::NO_RESULT)
}

pub(crate) fn losses(projected: usize) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    if projected == 0 {
        return Vec::new();
    }
    vec![crate::loss::InventorLossCode::FeatureStitchControlsNative.note(format!(
        "Typed {projected} Stitch Surface feature(s) as knits of their operand collection; the two Boolean controls remain in native feature-property records, and the length role, the centimetre unit, and the tolerance meaning of slot 4 are assumed from its position."
    ))]
}

#[cfg(test)]
mod tests;
