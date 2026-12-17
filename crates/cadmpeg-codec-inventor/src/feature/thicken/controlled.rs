// SPDX-License-Identifier: Apache-2.0

use super::NativeReason;
use crate::design::ParameterValue;
use crate::feature::operation::{operands::FaceRead, Operation};
use crate::feature::{
    PmDcFeature, PmDcFeatureEnumFamily, PmDcFeatureProperty, PmDcFeaturePropertyKind,
    PmDcFeatureReferenceFamily,
};
use crate::pmdc::PmDcReference;
use cadmpeg_ir::scalar::Length;

pub(super) fn operation<'a>(
    source: &PmDcFeature,
    property: impl Fn(PmDcReference) -> Option<&'a PmDcFeatureProperty>,
    parameter: impl Fn(PmDcReference) -> Option<(&'a crate::design::PmDcParameter, &'a ParameterValue)>,
    dimension: impl Fn(PmDcReference) -> Option<&'a crate::feature::revolve::Dimension>,
) -> Result<Operation, NativeReason> {
    let slots = source.properties.references();
    let at = |slot: usize| property(slots[slot]).map(|p| &p.kind);
    let flag = |slot| match at(slot) {
        Some(PmDcFeaturePropertyKind::Boolean { value, .. }) => Ok(*value),
        _ => Err(NativeReason::Slot(slot)),
    };
    let negative = flag(2)?;
    let symmetric = flag(3)?;
    for slot in [4, 7, 10, 16, 17] {
        flag(slot)?;
    }
    for slot in [5, 8] {
        if slots[slot].index() != 0 {
            return Err(NativeReason::Slot(slot));
        }
    }
    let op = match at(1) {
        Some(PmDcFeaturePropertyKind::Enumeration {
            family: PmDcFeatureEnumFamily::PartOperation,
            type_value: 5,
            value: value @ (1 | 2 | 3 | 5),
        }) => *value,
        _ => return Err(NativeReason::Slot(1)),
    };
    for (slot, family, ty, value) in [
        (13, PmDcFeatureEnumFamily::ThickenControl13, 3, 3),
        (14, PmDcFeatureEnumFamily::ThickenControl14, 1, 0),
    ] {
        if !matches!(at(slot), Some(PmDcFeaturePropertyKind::Enumeration { family: f, type_value: t, value: v }) if *f == family && *t == ty && *v == value)
        {
            return Err(NativeReason::Slot(slot));
        }
    }
    let Some(PmDcFeaturePropertyKind::References {
        family: PmDcFeatureReferenceFamily::SelectionList,
        items,
    }) = at(0)
    else {
        return Err(NativeReason::Slot(0));
    };
    let [selection] = items.references() else {
        return Err(NativeReason::Slot(0));
    };
    let Some(PmDcFeaturePropertyKind::ThickenSelection {
        faces: _,
        parameter: selected,
    }) = property(*selection).map(|p| &p.kind)
    else {
        return Err(NativeReason::Slot(0));
    };
    let Some(PmDcFeaturePropertyKind::References {
        family: PmDcFeatureReferenceFamily::FeatureDimensions,
        items,
    }) = at(9)
    else {
        return Err(NativeReason::Slot(9));
    };
    let [dim] = items.references() else {
        return Err(NativeReason::Slot(9));
    };
    if dimension(*dim).is_none_or(|d| d.parameter.index() != selected.index()) {
        return Err(NativeReason::Slot(9));
    }
    let (_, ParameterValue::Length(distance)) =
        parameter(*selected).ok_or(NativeReason::Slot(9))?
    else {
        return Err(NativeReason::Slot(9));
    };
    let thickness = cadmpeg_ir::scalar::PositiveLength::try_from(*distance)
        .map_err(|_| NativeReason::Slot(9))?;
    let (_, ParameterValue::Real(_)) = parameter(slots[12]).ok_or(NativeReason::Slot(12))? else {
        return Err(NativeReason::Slot(12));
    };
    let faces = FaceRead::Native(property(slots[0]).ok_or(NativeReason::Slot(0))?.id());
    if op == 5 {
        if symmetric {
            return Err(NativeReason::Slot(3));
        }
        if !matches!(at(11), Some(PmDcFeaturePropertyKind::SurfaceBody { .. }))
            || slots[15].index() != 0
        {
            return Err(NativeReason::Slot(11));
        }
        return Ok(Operation::OffsetFaces {
            unread_controls: true,
            faces,
            distance: Length::new(if negative {
                -distance.get()
            } else {
                distance.get()
            })
            .ok_or(NativeReason::Slot(9))?,
        });
    }
    if slots[11].index() != 0 {
        return Err(NativeReason::Slot(11));
    }
    Ok(Operation::Thicken {
        faces,
        thickness,
        controls: Some((if symmetric { 2 } else { u16::from(negative) }, op)),
    })
}
