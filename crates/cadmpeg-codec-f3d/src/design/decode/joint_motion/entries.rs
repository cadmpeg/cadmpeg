// SPDX-License-Identifier: Apache-2.0
//! The parents and freedom entries of a registered motion record, read by its
//! member grammar.

use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_core::text::NonBlankString;

use super::{FreedomEntry, JOINT_TYPE_GUID};
use crate::bytes::{lp_ascii_filtered_view, take_reference, Reference};
use crate::layout::assembly_motion_suffix as suffix;
use crate::layout::assembly_motion_v2_state as v2_state;
use crate::records::feature::joint_motion::{DesignJointActivation, DesignJointFreedomWord};
use crate::records::identity::Located;

/// The slots of a motion record, in stored order: the rotations about and the
/// translations along the joint's local x, y, and z axes.
const SLOT_CODES: [&[u32]; 6] = [&[0, 3], &[1, 4], &[2, 5], &[6], &[7], &[8]];
/// The property type whose value is a reference. Any other value is eight bytes.
const REFERENCE_PROPERTY: &str = "StrongRefMetaType";
/// The bytes of a reference that carries a context token: the presence byte,
/// the u64 target, byte `1`, the u64 token, byte `0`, the LP-ASCII type GUID,
/// and byte `0`.
const CONTEXT_REFERENCE_LEN: usize = 60;

/// The kind bytes of the base level of a version-3 record.
const BASE_LEVEL_KINDS: [u8; 2] = [2, 3];

/// A motion record's joint, freedom entries, and state.
pub(super) struct RegisteredMotion {
    /// The one parent of the joint type in the record's own segment, or the
    /// joint of the base level where no parent is a joint.
    pub(super) joint: Option<u32>,
    /// Whether no parent is a joint of the record's own document.
    pub(super) unparented: bool,
    /// Whether the joint that the record names is in another document.
    pub(super) external: bool,
    pub(super) entries: Vec<FreedomEntry>,
    /// The state that the record stores beside its slots.
    pub(super) activation: Option<DesignJointActivation>,
    /// Whether a record of version 2 or 3 stores a state that is not read.
    pub(super) state_unread: bool,
}

/// The joint that a base level names.
enum BaseJoint {
    Local(u32),
    External,
}

/// Read the motion record of type version `version` in `start..end`. `types`
/// gives the registered type of an entity. `None` when a member does not
/// follow the grammar.
pub(super) fn registered_motion<'t>(
    bytes: &[u8],
    start: usize,
    end: usize,
    version: u32,
    types: impl Fn(u64) -> Option<&'t str>,
) -> Option<RegisteredMotion> {
    let record = bytes.get(..end)?;
    let mut view = View::over_retained(record);
    view.seek(start)?;
    let tag = usize::try_from(view.u32_le()?).ok()?;
    view.skip(tag.checked_add(8)?)?;
    let name = usize::try_from(view.u32_le()?).ok()?;
    view.skip(name)?;

    let mut joints = Vec::new();
    let mut external = false;
    match view.u8()? {
        0 => {}
        1 => {
            for _ in 0..view.u32_le()? {
                let parent = skip_reference(record, &mut view)?;
                external |= parent.names_external_joint();
                if let Some(target) = parent.local {
                    if types(target).is_some_and(|guid| guid.eq_ignore_ascii_case(JOINT_TYPE_GUID))
                    {
                        joints.push(u32::try_from(target).ok()?);
                    }
                }
                view.skip(4)?;
            }
        }
        _ => return None,
    }
    skip_properties(record, &mut view)?;
    // Version 2 stores the joint ordinal before the child references.
    if version == 2 {
        view.skip(4)?;
    }
    for _ in 0..view.u32_le()? {
        skip_reference(record, &mut view)?;
    }
    let before_slots = view;
    view.skip(if version == 2 { v2_state::LEN } else { 4 })?;

    let mut entries = Vec::new();
    for codes in SLOT_CODES {
        match view.u32_le()? {
            0 => {}
            1 => entries.push(freedom_entry(&mut view, codes)?),
            _ => return None,
        }
    }
    let joint = match joints.as_slice() {
        [joint] => Some(*joint),
        [] if external => None,
        [] => match base_level_joint(record, view, version, &types) {
            Some(BaseJoint::Local(joint)) => Some(joint),
            Some(BaseJoint::External) => {
                external = true;
                None
            }
            None => None,
        },
        _ => None,
    };
    let activation = match version {
        2 => activation(
            &before_slots,
            v2_state::SUPPRESSED,
            v2_state::LIGHT_BULB,
            &entries,
        ),
        3 => activation(&view, suffix::SUPPRESSED, suffix::LIGHT_BULB, &entries),
        _ => None,
    };
    Some(RegisteredMotion {
        joint,
        unparented: joints.is_empty(),
        external,
        entries,
        activation,
        state_unread: matches!(version, 2 | 3) && activation.is_none(),
    })
}

/// The joint that the base level of a record names. `view` stands after the
/// slots, and the base level ends the record.
fn base_level_joint<'t>(
    record: &[u8],
    mut view: View<'_>,
    version: u32,
    types: &impl Fn(u64) -> Option<&'t str>,
) -> Option<BaseJoint> {
    if !matches!(version, 2 | 3) {
        return None;
    }
    if version == 3 {
        view.skip(suffix::LEN)?;
    }
    // The occurrences of the path of the joint.
    for _ in 0..view.u32_le()? {
        skip_reference(record, &mut view)?;
    }
    // A version-3 record can store the members of version 2 alone.
    let mut kind = view;
    if version == 3 && BASE_LEVEL_KINDS.contains(&kind.u8()?) {
        view = kind;
        let values = usize::try_from(view.u32_le()?).ok()?;
        view.skip(values.checked_mul(4)?)?;
        // The cross-segment reference.
        skip_reference(record, &mut view)?;
    }
    // The component.
    skip_reference(record, &mut view)?;
    let named = skip_reference(record, &mut view)?;
    let joint = if named.names_external_joint() {
        BaseJoint::External
    } else {
        let target = named.local.filter(|target| {
            types(*target).is_some_and(|guid| guid.eq_ignore_ascii_case(JOINT_TYPE_GUID))
        })?;
        BaseJoint::Local(u32::try_from(target).ok()?)
    };
    if view.u8()? != 0 {
        return None;
    }
    skip_reference(record, &mut view)?;
    (view.position() == record.len()).then_some(joint)
}

/// The suppression and light-bulb bytes, each at its offset from the position
/// of `view`, with the lock of the entries.
fn activation(
    view: &View<'_>,
    suppressed: usize,
    light_bulb: usize,
    entries: &[FreedomEntry],
) -> Option<DesignJointActivation> {
    let flag = |at: usize| {
        let mut view = *view;
        let offset = view.position().checked_add(at)?;
        view.seek(offset)?;
        let value = match view.u8()? {
            0 => false,
            1 => true,
            _ => return None,
        };
        Some(Located {
            value,
            offset: u64_from_index(offset),
        })
    };
    let locked = entries.first().map(|entry| entry.locked);
    if entries
        .iter()
        .any(|entry| Some(entry.locked.value) != locked.map(|lock| lock.value))
    {
        return None;
    }
    Some(DesignJointActivation {
        locked,
        suppressed: flag(suppressed)?,
        light_bulb: flag(light_bulb)?,
    })
}

/// The entry at the cursor, whose code is one of `codes`.
fn freedom_entry(view: &mut View<'_>, codes: &[u32]) -> Option<FreedomEntry> {
    let lock_offset = u64_from_index(view.position());
    let locked = Located {
        value: match view.u8()? {
            0 => false,
            1 => true,
            _ => return None,
        },
        offset: lock_offset,
    };
    let units = usize::try_from(view.u32_le()?).ok()?;
    let expression = view
        .take(units.checked_mul(2)?)?
        .chunks_exact(2)
        .map(|unit| View::u16_le_at(unit, 0))
        .collect::<Option<Vec<_>>>()?;
    let expression = NonBlankString::new(String::from_utf16_lossy(&expression));
    let maximum = view.f64_le()?;
    let word = view.u32_le()?;
    let offset = u64_from_index(view.position());
    let code = view.u32_le()?;
    let value = view.f64_le()?;
    if !codes.contains(&code) || !maximum.is_finite() || !value.is_finite() {
        return None;
    }
    let unlimited = maximum.to_bits() == std::f64::consts::PI.to_bits();
    Some(FreedomEntry {
        code: Located {
            value: code,
            offset,
        },
        word: DesignJointFreedomWord {
            word,
            maximum: (!unlimited).then_some(maximum),
            value: (word != super::UNDRIVEN_WORD).then_some(value),
            expression,
        },
        locked,
    })
}

/// Move past the property block at the cursor.
pub(in crate::design::decode) fn skip_properties(record: &[u8], view: &mut View<'_>) -> Option<()> {
    match view.u8()? {
        0 => return Some(()),
        1 => {}
        _ => return None,
    }
    for _ in 0..view.u32_le()? {
        let (_, after_key) =
            lp_ascii_filtered_view(record, view.position(), 0..=256, u8::is_ascii_graphic)?;
        let (value_type, after_type) =
            lp_ascii_filtered_view(record, after_key, 0..=256, u8::is_ascii_graphic)?;
        view.seek(after_type)?;
        if value_type == REFERENCE_PROPERTY {
            skip_reference(record, view)?;
        } else {
            view.skip(8)?;
        }
    }
    Some(())
}

/// A reference that the cursor moved past.
pub(in crate::design::decode) struct SkippedReference<'a> {
    /// Its target, when that is a record of the same segment.
    pub(in crate::design::decode) local: Option<u64>,
    /// The type of its target, when that is a record of another document.
    external_type: Option<&'a str>,
}

impl SkippedReference<'_> {
    fn names_external_joint(&self) -> bool {
        self.external_type
            .is_some_and(|guid| guid.eq_ignore_ascii_case(JOINT_TYPE_GUID))
    }
}

/// Move past the reference at the cursor.
pub(in crate::design::decode) fn skip_reference<'a>(
    record: &'a [u8],
    view: &mut View<'_>,
) -> Option<SkippedReference<'a>> {
    let at = view.position();
    let context = record
        .get(at..)
        .filter(|rest| {
            rest.first() == Some(&1) && rest.get(9) == Some(&1) && rest.get(18) == Some(&0)
        })
        .and_then(|_| {
            lp_ascii_filtered_view(record, at + 19, 36..=36, |byte| {
                byte.is_ascii_hexdigit() || *byte == b'-'
            })
        });
    if let Some((guid, _)) = context {
        view.skip(CONTEXT_REFERENCE_LEN)?;
        return Some(SkippedReference {
            local: None,
            external_type: Some(guid),
        });
    }
    let mut cursor = at;
    let reference = take_reference(record, &mut cursor)?;
    view.seek(cursor)?;
    let external_type = match &reference {
        Reference::CrossDocument {
            inline_type_guid,
            target_type_guid,
            ..
        } => (*target_type_guid).or(*inline_type_guid),
        _ => None,
    };
    Some(SkippedReference {
        local: reference.local().map(|(target, _)| target),
        external_type,
    })
}

#[cfg(test)]
mod tests;
