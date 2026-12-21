use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_ir::transform::Transform;

use super::{
    extrude_operation_at, fixed_guid_end, marked_record_reference, TYPE_GUID_OWNER,
    TYPE_GUID_PLACEMENT, TYPE_GUID_SUPPORT_FACE,
};
use crate::bytes::{typed_local_reference, TYPED_LOCAL_REFERENCE_LEN};
use crate::layout::prefixed_cylinder_header as prefixed;
use crate::layout::shifted_cylinder_primitive_352_frame as compact;
use crate::layout::shifted_cylinder_primitive_502_frame as expanded;
use crate::layout::typed_cylinder_prefix as typed;
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::primitives::{DesignCylinderBodies, DesignCylinderConstruction};
use crate::records::feature::scope::DesignParameterScope;
use crate::records::identity::Located;
use crate::records::sketch_placement::SketchPlacementMatrix;

const TYPE_GUID_CYLINDER_RESULT: &str = "92112554-B316-46D1-8AFD-C49D91252558";
const TYPE_GUID_CYLINDER_TAIL: &str = "D26351F0-5940-4D23-AA20-2C35475A6D9E";
const TYPED_ROLES: [&str; 5] = [
    TYPE_GUID_SUPPORT_FACE,
    TYPE_GUID_PLACEMENT,
    TYPE_GUID_OWNER,
    TYPE_GUID_OWNER,
    TYPE_GUID_CYLINDER_RESULT,
];

/// The face selection, support placement, two parameter owners and result.
const CYLINDER_MEMBERS: usize = 5;
const MARKED_REFERENCE_LEN: usize = 11;
const LEADING_WORD_LEN: usize = 4;
/// The GUID count, 36 code units and three zero bytes before the reference
/// count.
const GUID_TO_REFERENCE_COUNT: usize = expanded::REFERENCE_COUNT - expanded::GUID_CODE_UNIT_COUNT;

#[cfg(test)]
mod tests;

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

    let operation = expanded::OPERATION + prefix_shift;
    let first = expanded::FIRST_REFERENCE + prefix_shift;
    if window.get(expanded::REFERENCE_GAP + prefix_shift) != Some(&0)
        || window.get(first..first + 2)? != [1, 1]
        || window.get(first + 6..first + 11)? != [0; 5]
    {
        return None;
    }
    let mut prefix_references = [View::u32_le_at(window, first + 2)?, 0, 0, 0];
    for (slot, offset) in prefix_references[1..].iter_mut().zip([
        expanded::SECOND_REFERENCE,
        expanded::THIRD_REFERENCE,
        expanded::FOURTH_REFERENCE,
    ]) {
        *slot = marked_record_reference(window, offset + prefix_shift)?;
    }
    let placement_record_index = prefix_references[3];
    let members: Vec<u32> = scope.reference_members().values().copied().collect();
    let run = cylinder_run(&members, prefix_references)?;
    if placement_record_index == 0 {
        return None;
    }

    let compact_form = match window.get(expanded::ZERO_BEFORE_MATRIX + prefix_shift)? {
        0 => false,
        1 => true,
        _ => return None,
    };
    let guid = reference_count.checked_sub(GUID_TO_REFERENCE_COUNT)?;
    let (body_runs, local_frame) = if compact_form {
        if prefix_shift == 0
            || members.len() != CYLINDER_MEMBERS
            || reference_count != compact::REFERENCE_COUNT + prefix_shift
        {
            return None;
        }
        (compact::COMPACT_TAIL_COUNT + prefix_shift, None)
    } else {
        let matrix = expanded::MATRIX + prefix_shift;
        let matrix_end = expanded::ZERO_RUN_8_AFTER_MATRIX + prefix_shift;
        (
            matrix_end,
            Some(read_rigid_frame(frame, matrix, matrix_end)?),
        )
    };
    if View::u32_le_at(window, reference_count)? != u32::try_from(members.len()).ok()?
        || fixed_guid_end(window, guid)? != reference_count.checked_sub(3)?
        || window.get(reference_count - 3..reference_count)? != [0; 3]
    {
        return None;
    }
    let bodies = read_bodies(window.get(body_runs..guid)?)?;
    let outside = members[..run]
        .iter()
        .chain(&members[run + CYLINDER_MEMBERS..]);
    if bodies
        .target_group
        .is_some_and(|group| !outside.into_iter().any(|member| *member == group))
    {
        return None;
    }
    Some(ExtendedCylinderPrologue {
        operation: extrude_operation_at(window, operation)?,
        operation_offset: start + operation,
        construction: DesignCylinderConstruction {
            placement_record_index,
            bodies,
            local_frame,
        },
    })
}

/// The index of the first of the five cylinder members in the ordered table:
/// the four prefix references name the last four of them in reverse order,
/// and the run opens or closes the table.
fn cylinder_run(members: &[u32], prefix_references: [u32; 4]) -> Option<usize> {
    let last = members.len().checked_sub(CYLINDER_MEMBERS)?;
    [0, last].into_iter().find(|run| {
        members
            .get(run + 1..run + CYLINDER_MEMBERS)
            .is_some_and(|named| named.iter().rev().eq(prefix_references.iter()))
    })
}

/// The three counted reference runs that fill `bytes`: the created bodies, the
/// consumed bodies and the target body group. A zero u32 can precede them.
fn read_bodies(bytes: &[u8]) -> Option<DesignCylinderBodies> {
    [0, LEADING_WORD_LEN]
        .into_iter()
        .filter(|lead| {
            bytes
                .get(..*lead)
                .is_some_and(|word| word.iter().all(|byte| *byte == 0))
        })
        .find_map(|lead| {
            let mut at = lead;
            let created = counted_references(bytes, &mut at)?;
            let consumed = counted_references(bytes, &mut at)?;
            let targets = counted_references(bytes, &mut at)?;
            if at != bytes.len() || targets.len() > 1 {
                return None;
            }
            Some(DesignCylinderBodies {
                created,
                consumed,
                target_group: targets.first().copied(),
            })
        })
}

fn counted_references(bytes: &[u8], at: &mut usize) -> Option<Vec<u32>> {
    let count = View::u32_le_at(bytes, *at)?;
    *at += 4;
    let mut references = Vec::new();
    for _ in 0..count {
        references.push(marked_record_reference(bytes, *at).filter(|target| *target != 0)?);
        *at += MARKED_REFERENCE_LEN;
    }
    Some(references)
}

/// Whether the `CylinderPrimitive` scope frame `window` states a join.
pub(in crate::design::decode) fn states_join(window: &[u8]) -> bool {
    header_shift(window).and_then(|shift| extrude_operation_at(window, expanded::OPERATION + shift))
        == Some(DesignExtrudeOperation::Join)
}

/// The bytes by which the header moves the fields of the shifted form.
fn header_shift(window: &[u8]) -> Option<usize> {
    if shifted_header(window).is_some() {
        return Some(0);
    }
    (window.get(prefixed::ZERO_PREFIX..prefixed::PREFIX_WORD)? == [0; 9]
        && View::u32_le_at(window, prefixed::PREFIX_WORD)? == 1
        && window.get(prefixed::ZERO_FLAG) == Some(&0)
        && window.get(prefixed::FORM_MARKER) == Some(&1))
    .then_some(prefixed::LEN - expanded::OPERATION)
}

fn shifted_header(window: &[u8]) -> Option<()> {
    (window.get(expanded::ZERO_RUN_10..expanded::FORM_MARKER)? == [0; 10]
        && window.get(expanded::FORM_MARKER) == Some(&1))
    .then_some(())
}

fn read_rigid_frame(
    frame: View<'_>,
    matrix: usize,
    matrix_end: usize,
) -> Option<Located<SketchPlacementMatrix>> {
    let offset = frame.start().checked_add(matrix)?;
    let mut matrix_view = frame.child(offset, frame.start().checked_add(matrix_end)?)?;
    let mut rows = [[0.0; 4]; 4];
    for value in rows.iter_mut().flatten() {
        *value = matrix_view.f64_le()?;
    }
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
    shifted_header(window)?;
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
        if pair.0 == 0
            || typed_local_reference(window, typed::LEN + ordinal * TYPED_LOCAL_REFERENCE_LEN)
                != Some(pair)
        {
            return None;
        }
    }
    for (ordinal, pair) in roles.rev().take(4).enumerate() {
        if typed_local_reference(
            window,
            typed::TYPED_REFERENCES + ordinal * TYPED_LOCAL_REFERENCE_LEN,
        ) != Some(pair)
        {
            return None;
        }
    }
    let (reference, guid) = typed_local_reference(window, typed::TAIL_REFERENCE)?;
    if reference == 0 || guid != TYPE_GUID_CYLINDER_TAIL {
        return None;
    }
    Some(ExtendedCylinderPrologue {
        operation: extrude_operation_at(window, expanded::OPERATION)?,
        operation_offset: frame.start() + expanded::OPERATION,
        construction: DesignCylinderConstruction {
            placement_record_index: members.nth(1)?,
            bodies: DesignCylinderBodies {
                created: vec![reference],
                consumed: Vec::new(),
                target_group: None,
            },
            local_frame: Some(read_rigid_frame(frame, typed::MATRIX, typed::ONE_COUNT)?),
        },
    })
}
