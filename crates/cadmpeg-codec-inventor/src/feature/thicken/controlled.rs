// SPDX-License-Identifier: Apache-2.0

use super::NativeReason;
use crate::design::ParameterValue;
use crate::feature::operation::{operands::FaceRead, Operation};
use crate::feature::{PmDcFeature, PmDcFeatureProperty, PmDcFeaturePropertyKind};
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
    let op = property(slots[1])
        .and_then(PmDcFeatureProperty::part_operation)
        .filter(|value| matches!(value, 1 | 2 | 3 | 5))
        .ok_or(NativeReason::Slot(1))?;
    let selected = super::selected_length(source, &property, &parameter, dimension)?;
    super::validate_face_collection(&property, selected.faces)?;
    let thickness = selected.distance;
    let (raw_control, control) = parameter(slots[12]).ok_or(NativeReason::Slot(12))?;
    if !matches!(control, ParameterValue::Real(value) if *value == raw_control.model_value) {
        return Err(NativeReason::Slot(12));
    }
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
                -thickness.get()
            } else {
                thickness.get()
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
        controls: Some((Some(if symmetric { 2 } else { u16::from(negative) }), op)),
    })
}
