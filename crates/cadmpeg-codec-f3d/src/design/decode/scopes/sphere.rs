#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::shared_frames::{
    exact_fixed_scalar, extrude_operation_at, marked_record_reference, rigid_transform_at,
};
use crate::layout::{
    marked_sphere_local_frame as marked_frame, sphere_compact_prefix as compact,
    sphere_shifted_prefix as shifted, sphere_typed_prefix as typed,
    unmarked_sphere_local_frame as unmarked_frame,
};
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::primitives::{
    DesignSphereLocalFrameAssumption, DesignSpherePrimitive,
};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::parameters::{DesignParameter, DesignParameterOwner};
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;
use cadmpeg_ir::scalar::PositiveReal;

pub(super) fn decode(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    owners: &[DesignParameterOwner],
    parameters: &[DesignParameter],
) -> Option<DesignSpherePrimitive> {
    if scope.kind() != DesignFeatureKind::SpherePrimitive {
        return None;
    }
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let end = usize::try_from(scope.paired_byte_offset()).ok()?;
    let frame = View::over_retained(bytes).child(start, end)?;
    let data = frame.window();
    let members: Vec<u32> = scope.reference_members().values().copied().collect();
    let suffix = members.get(members.len().checked_sub(3)?..)?;
    let mut forms = [
        (compact::OPERATION, compact::PLACEMENT, false, false),
        (shifted::OPERATION, shifted::PLACEMENT, false, false),
        (typed::OPERATION, typed::PLACEMENT, true, false),
        (
            const { typed::OPERATION - 1 },
            const { typed::PLACEMENT - 1 },
            true,
            true,
        ),
    ]
    .into_iter()
    .filter_map(|(operation_at, reference_at, is_typed, prefix_assumed)| {
        let operation = extrude_operation_at(data, operation_at)?;
        (data.get(operation_at.checked_add(4_usize)?) == Some(&1)).then_some(())?;
        let reference = |ordinal: usize| {
            if is_typed {
                let at = ordinal
                    .checked_mul(51_usize)
                    .and_then(|offset| reference_at.checked_add(offset))?;
                let (target, guid) = cadmpeg_f3d_native::bytes::typed_local_reference(data, at)?;
                let expected = [
                    "7B6C3C2D-4096-4E6D-B225-699E8C2D9355",
                    "D91D429C-1BB5-4640-B49F-69AF14F463E9",
                    "B556C40D-B680-4BD8-9623-028CD43307EC",
                ][ordinal];
                (guid == expected).then_some(target)
            } else {
                let at = ordinal
                    .checked_mul(11_usize)
                    .and_then(|offset| reference_at.checked_add(offset))?;
                marked_record_reference(data, at)
            }
        };
        let targets = [reference(0)?, reference(1)?, reference(2)?];
        let stride = if is_typed { 153_usize } else { 33_usize };
        let frame_at = reference_at.checked_add(stride)?;
        (targets == suffix
            && targets[0] != targets[1]
            && targets[0] != targets[2]
            && targets[1] != targets[2])
            .then_some((operation, operation_at, targets, frame_at, prefix_assumed))
    });
    let (
        operation,
        operation_at,
        [placement, diameter_record_index, _],
        frame_at,
        prefix_framing_assumed,
    ) = forms.next()?;
    if forms.next().is_some() {
        return None;
    }
    let marker = data
        .get(frame_at.checked_add(marked_frame::IDENTITY)?)
        .copied();
    let unmarked_at = frame_at.checked_add(unmarked_frame::MATRIX)?;
    let marked_at = frame_at.checked_add(marked_frame::MATRIX)?;
    let unmarked = rigid_transform_at(data, unmarked_at);
    let (transform, transform_at, local_frame_assumption) = if let Some(matrix) = unmarked {
        (
            matrix,
            Some(unmarked_at),
            (marker == Some(1)).then_some(DesignSphereLocalFrameAssumption::Framing),
        )
    } else if marker == Some(1) {
        (SketchPlacementMatrix::IDENTITY, None, None)
    } else {
        match rigid_transform_at(data, marked_at) {
            Some(matrix) => (
                matrix,
                Some(marked_at),
                (marker != Some(0)).then_some(DesignSphereLocalFrameAssumption::Framing),
            ),
            None => (
                SketchPlacementMatrix::IDENTITY,
                None,
                Some(DesignSphereLocalFrameAssumption::Identity),
            ),
        }
    };
    let stream = native_stream(&scope.id)?;
    let mut candidates = owners.iter().filter(|owner| {
        owner.record_index() == diameter_record_index && native_stream(owner.id()) == Some(stream)
    });
    let owner = candidates.next().filter(|_| candidates.next().is_none());
    let (value, diameter_offset, parameter_index, diameter_owner_assumed) = match owner {
        Some(owner) => (
            owner.evaluated_value().get(),
            owner.evaluated_value_offset(),
            Some(owner.parameter_record_index()),
            owner.scope_record_index() != scope.record_index || owner.local_ordinal() != 0,
        ),
        None => {
            let mut raw = records
                .frames(diameter_record_index)
                .filter_map(|(start, end)| {
                    crate::design::decode::parameters::parse_parameter_owner(
                        bytes.get(start..end)?,
                    )?
                    .into_record(stream, u64_from_index(start))
                });
            match (raw.next(), raw.next()) {
                (Some(owner), None) => (
                    owner.evaluated_value().get(),
                    owner.evaluated_value_offset(),
                    Some(owner.parameter_record_index()),
                    true,
                ),
                (None, None) => {
                    let scalar = exact_fixed_scalar(bytes, records, diameter_record_index)?;
                    (scalar.value.get(), scalar.value_offset, None, true)
                }
                _ => return None,
            }
        }
    };
    let diameter_source_assumed = parameter_index.is_none_or(|index| {
        let mut sources = parameters.iter().filter(|parameter| {
            parameter.record_index == index && native_stream(&parameter.id) == Some(stream)
        });
        match (sources.next(), sources.next()) {
            (Some(source), None) => source.owner_record_index() != Some(diameter_record_index),
            _ => true,
        }
    });
    Some(DesignSpherePrimitive {
        placement_record_index: Some(placement),
        prefix_framing_assumed,
        diameter_owner_assumed,
        diameter_source_assumed,
        support_transform: None,
        local_frame_assumption,
        transform,
        transform_offset: transform_at
            .and_then(|offset| start.checked_add(offset))
            .map(u64_from_index),
        diameter: PositiveReal::new(value)?,
        diameter_record_index,
        diameter_offset,
        operation,
        operation_offset: u64_from_index(start.checked_add(operation_at)?),
    })
}
