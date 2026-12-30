use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_f3d_native::bytes::zeros_in;
use cadmpeg_f3d_native::bytes::{empty_prologue_end, marked_references};
use cadmpeg_ir::transform::Transform;

use super::{
    extrude_operation_at, fixed_guid_end, marked_record_reference, TYPE_GUID_OWNER,
    TYPE_GUID_PLACEMENT, TYPE_GUID_SUPPORT_FACE,
};
use crate::layout::shifted_cylinder_primitive_352_frame as compact;
use crate::layout::shifted_cylinder_primitive_502_frame as expanded;
use crate::layout::typed_cylinder_prefix as typed;
use cadmpeg_f3d_native::bytes::{
    take_matrix_rows, typed_local_reference, TYPED_LOCAL_REFERENCE_LEN,
};
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::primitives::{
    DesignCylinderBodies, DesignCylinderConstruction,
};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;

const TYPE_GUID_CYLINDER_RESULT: &str = "92112554-B316-46D1-8AFD-C49D91252558";
const TYPE_GUID_CYLINDER_TAIL: &str = "D26351F0-5940-4D23-AA20-2C35475A6D9E";
const TYPED_ROLES: [&str; 5] = [
    TYPE_GUID_SUPPORT_FACE,
    TYPE_GUID_PLACEMENT,
    TYPE_GUID_OWNER,
    TYPE_GUID_OWNER,
    TYPE_GUID_CYLINDER_RESULT,
];

const CYLINDER_MEMBERS: usize = 5;
const LEADING_WORD_LEN: usize = 4;
/// The GUID count, 36 code units and three zero bytes before the reference
/// count.
const GUID_TO_REFERENCE_COUNT: usize = expanded::REFERENCE_COUNT - expanded::GUID_CODE_UNIT_COUNT;

pub(super) struct ExtendedCylinderPrologue {
    pub(super) operation: DesignExtrudeOperation,
    pub(super) operation_offset: usize,
    pub(super) construction: DesignCylinderConstruction,
}

pub(super) fn read_extended_prologue(
    bytes: &[u8],
    scope: &DesignParameterScope,
    start: usize,
) -> Option<ExtendedCylinderPrologue> {
    let frame = View::over_retained(bytes)
        .child(start, usize::try_from(scope.paired_byte_offset()).ok()?)?;
    if scope.reference_count_offset() == u64_from_index(start.checked_add(typed::REFERENCE_COUNT)?)
    {
        return read_typed_prologue(frame, scope);
    }
    let window = frame.window();
    let prefix_shift = header_shift(window)?;
    let reference_count = usize::try_from(
        scope
            .reference_count_offset()
            .checked_sub(u64_from_index(start))?,
    )
    .ok()?;

    let operation = expanded::OPERATION.checked_add(prefix_shift)?;
    let first = expanded::FIRST_REFERENCE.checked_add(prefix_shift)?;
    let first_end = first.checked_add(2_usize)?;
    let pad_start = first.checked_add(6_usize)?;
    let pad_end = first.checked_add(11_usize)?;
    if window.get(expanded::REFERENCE_GAP.checked_add(prefix_shift)?) != Some(&0)
        || window.get(first..first_end)? != [1, 1]
        || window.get(pad_start..pad_end)? != [0; 5]
    {
        return None;
    }
    let mut prefix_references = [
        View::u32_le_at(window, first.checked_add(2_usize)?)?,
        0,
        0,
        0,
    ];
    for (slot, offset) in prefix_references[1..].iter_mut().zip([
        expanded::SECOND_REFERENCE,
        expanded::THIRD_REFERENCE,
        expanded::FOURTH_REFERENCE,
    ]) {
        *slot = marked_record_reference(window, offset.checked_add(prefix_shift)?)?;
    }
    let placement_record_index = prefix_references[3];
    let members: Vec<u32> = scope.reference_members().values().copied().collect();
    let run = cylinder_run(&members, prefix_references)?;
    if placement_record_index == 0 {
        return None;
    }

    let compact_form = match window.get(expanded::ZERO_BEFORE_MATRIX.checked_add(prefix_shift)?)? {
        0 => false,
        1 => true,
        _ => return None,
    };
    let guid = reference_count.checked_sub(GUID_TO_REFERENCE_COUNT)?;
    let (body_runs, local_frame) = if compact_form {
        if prefix_shift == 0
            || members.len() != CYLINDER_MEMBERS
            || Some(reference_count) != compact::REFERENCE_COUNT.checked_add(prefix_shift)
        {
            return None;
        }
        (compact::COMPACT_TAIL_COUNT.checked_add(prefix_shift)?, None)
    } else {
        let matrix = expanded::MATRIX.checked_add(prefix_shift)?;
        let matrix_end = expanded::ZERO_RUN_8_AFTER_MATRIX.checked_add(prefix_shift)?;
        (
            matrix_end,
            Some(read_rigid_frame(frame, matrix, matrix_end)?),
        )
    };
    let ref_pad = reference_count.checked_sub(3_usize)?;
    if View::u32_le_at(window, reference_count)? != u32::try_from(members.len()).ok()?
        || fixed_guid_end(window, guid)? != ref_pad
        || window.get(ref_pad..reference_count)? != [0; 3]
    {
        return None;
    }
    let run_end = run.checked_add(CYLINDER_MEMBERS)?;
    let outside = [members.get(..run)?, members.get(run_end..)?].concat();
    let bodies = read_bodies(window.get(body_runs..guid)?).filter(|bodies| {
        bodies
            .target_group
            .is_none_or(|group| outside.contains(&group))
    });
    Some(ExtendedCylinderPrologue {
        operation: extrude_operation_at(window, operation)?,
        operation_offset: start.checked_add(operation)?,
        construction: DesignCylinderConstruction {
            placement_record_index,
            bodies,
            local_frame,
        },
    })
}

fn cylinder_run(members: &[u32], prefix_references: [u32; 4]) -> Option<usize> {
    let last = members.len().checked_sub(CYLINDER_MEMBERS)?;
    [0_usize, last].into_iter().find(|run| {
        run.checked_add(1_usize)
            .zip(run.checked_add(CYLINDER_MEMBERS))
            .and_then(|(from, to)| members.get(from..to))
            .is_some_and(|named| named.iter().rev().eq(prefix_references.iter()))
    })
}

pub(super) fn read_bodies(bytes: &[u8]) -> Option<DesignCylinderBodies> {
    [0, LEADING_WORD_LEN]
        .into_iter()
        .filter(|lead| zeros_in(bytes, 0..*lead))
        .find_map(|lead| {
            let mut view = View::over_retained(bytes);
            view.seek(lead)?;
            let created = counted_references(&mut view)?;
            let consumed = counted_references(&mut view)?;
            let targets = counted_references(&mut view)?;
            if view.position() != bytes.len() || targets.len() > 1 {
                return None;
            }
            Some(DesignCylinderBodies {
                created,
                consumed,
                target_group: targets.first().copied(),
            })
        })
}

fn counted_references(view: &mut View<'_>) -> Option<Vec<u32>> {
    marked_references(view).filter(|references| !references.contains(&0))
}

/// How far the fields after the prologue of `window` lie past those of the expanded form.
fn header_shift(window: &[u8]) -> Option<usize> {
    let form_marker = empty_prologue_end(window, 0)?;
    (window.get(form_marker) == Some(&1)).then(|| form_marker.checked_sub(expanded::FORM_MARKER))?
}

fn read_rigid_frame(
    frame: View<'_>,
    matrix: usize,
    matrix_end: usize,
) -> Option<Located<SketchPlacementMatrix>> {
    let offset = frame.start().checked_add(matrix)?;
    let mut matrix_view = frame.child(offset, frame.start().checked_add(matrix_end)?)?;
    let rows = take_matrix_rows(&mut matrix_view)?;
    let [row_x, row_y, row_z, _] = rows;
    if !Transform::affine([row_x, row_y, row_z])?.is_proper_rigid() {
        return None;
    }
    Some(Located {
        value: rows.try_into().ok()?,
        offset: u64_from_index(offset),
    })
}

fn read_typed_prologue(
    frame: View<'_>,
    scope: &DesignParameterScope,
) -> Option<ExtendedCylinderPrologue> {
    let window = frame.window();
    if header_shift(window)? != 0 {
        return None;
    }
    let mut members = scope.reference_members().values().copied();
    if members.len() != TYPED_ROLES.len()
        || window.get(typed::NESTED_MARKER) != Some(&1)
        || window.get(typed::MATRIX_FLAG) != Some(&0)
        || View::u32_le_at(window, typed::ONE_COUNT)? != 1
        || window.get(typed::ZERO_RUN_8..typed::GUID_CODE_UNIT_COUNT)? != [0; 8]
        || fixed_guid_end(window, typed::GUID_CODE_UNIT_COUNT)? != typed::ZERO_RUN_3
        || window.get(typed::ZERO_RUN_3..typed::REFERENCE_COUNT)? != [0; 3]
        || View::u32_le_at(window, typed::REFERENCE_COUNT)?
            != u32::try_from(TYPED_ROLES.len()).ok()?
    {
        return None;
    }
    let roles = members.clone().zip(TYPED_ROLES);
    for (ordinal, pair) in roles.clone().enumerate() {
        let at = ordinal
            .checked_mul(TYPED_LOCAL_REFERENCE_LEN)
            .and_then(|offset| typed::LEN.checked_add(offset))?;
        if pair.0 == 0 || typed_local_reference(window, at) != Some(pair) {
            return None;
        }
    }
    for (ordinal, pair) in roles.rev().take(4).enumerate() {
        let at = ordinal
            .checked_mul(TYPED_LOCAL_REFERENCE_LEN)
            .and_then(|offset| typed::TYPED_REFERENCES.checked_add(offset))?;
        if typed_local_reference(window, at) != Some(pair) {
            return None;
        }
    }
    let (reference, guid) = typed_local_reference(window, typed::TAIL_REFERENCE)?;
    if reference == 0 || !guid.eq_ignore_ascii_case(TYPE_GUID_CYLINDER_TAIL) {
        return None;
    }
    Some(ExtendedCylinderPrologue {
        operation: extrude_operation_at(window, expanded::OPERATION)?,
        operation_offset: frame.start().checked_add(expanded::OPERATION)?,
        construction: DesignCylinderConstruction {
            placement_record_index: members.nth(1)?,
            bodies: Some(DesignCylinderBodies {
                created: vec![reference],
                consumed: Vec::new(),
                target_group: None,
            }),
            local_frame: Some(read_rigid_frame(frame, typed::MATRIX, typed::ONE_COUNT)?),
        },
    })
}

#[cfg(test)]
mod tests;
