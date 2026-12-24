// SPDX-License-Identifier: Apache-2.0
//! The joint record of a version-3 `Assemble` scope at another index than the
//! one before the scope.

use std::collections::HashMap;

use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_core::CodecError;

use super::{parse, valid_alignment, version, TYPE_GUID};
use crate::bytes::{take_reference, typed_local_reference_target};
use crate::design::assembly::AS_BUILT_SCOPE_TYPE_GUID;
use crate::design::decode::joint_motion::JOINT_TYPE_GUID;
use crate::design::decode::meta::StreamTypes;
use crate::design::decode::scopes::assembly_operand_paths::exact_assembly_operand_paths;
use crate::design::decode::scopes::shared_frames::marked_record_reference;
use crate::ids::native_stream;
use crate::metastream::IndexedRecordOffsets;
use crate::records::feature::assembly::{
    DesignAssemblyAlignment, DesignAssemblyAlignmentForm, DesignAssemblyOperandPath,
    DesignAssemblyOperandQualifier,
};
use crate::records::feature::assembly_features::DesignComponentOccurrence;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::identity::Located;
use crate::records::mesh::DesignOccurrenceKey;
use crate::records::parameters::DesignParameterOwner;

/// The version of the joint record whose connector lists are read.
pub(super) const JOINT_VERSION: u32 = 5;
const FREEDOM_SLOTS: usize = 6;
/// The bytes of a freedom lane after its self-reference.
const LANE_AFTER_SELF_REFERENCE: usize = 40;
const FRAME_MATRIX_LEN: usize = 128;

/// The joint records of a stream that joint scopes claim, each with its scope,
/// or `None` where several scopes claim it.
pub(in crate::design::decode::scopes) type JointClaims = HashMap<u32, Option<u32>>;

/// The claims of a stream. An `Assemble` or `As-built` scope claims each joint
/// record that it references and the joint record at the index before it.
pub(in crate::design::decode::scopes) fn joint_claims(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    types: &StreamTypes<'_>,
) -> JointClaims {
    let mut claims = JointClaims::new();
    let scopes = types
        .iter()
        .filter(|(_, (guid, _))| {
            guid.eq_ignore_ascii_case(TYPE_GUID)
                || guid.eq_ignore_ascii_case(AS_BUILT_SCOPE_TYPE_GUID)
        })
        .filter_map(|(entity, _)| u32::try_from(*entity).ok());
    for scope in scopes {
        let mut claim = |joint: u32| {
            if is_joint(types, joint) {
                claims
                    .entry(joint)
                    .and_modify(|held| {
                        if *held != Some(scope) {
                            *held = None;
                        }
                    })
                    .or_insert(Some(scope));
            }
        };
        if let Some(previous) = scope.checked_sub(1) {
            claim(previous);
        }
        for &start in records.offsets(scope) {
            let end = records.next_offset(start + 1).unwrap_or(bytes.len());
            let Some(record) = bytes.get(start..end) else {
                continue;
            };
            for at in memchr::memchr_iter(1, record) {
                if let Some(joint) = marked_record_reference(record, at)
                    .or_else(|| typed_local_reference_target(record, at))
                {
                    claim(joint);
                }
            }
        }
    }
    claims
}

fn is_joint(types: &StreamTypes<'_>, record: u32) -> bool {
    types
        .get(&u64::from(record))
        .is_some_and(|(guid, _)| guid.eq_ignore_ascii_case(JOINT_TYPE_GUID))
}

/// The stream of a scope, with the parameter owners and the local occurrences
/// of the design.
pub(in crate::design::decode::scopes) struct Sources<'a> {
    pub(in crate::design::decode::scopes) bytes: &'a [u8],
    pub(in crate::design::decode::scopes) records: &'a IndexedRecordOffsets,
    pub(in crate::design::decode::scopes) types: &'a StreamTypes<'a>,
    pub(in crate::design::decode::scopes) owners: &'a [DesignParameterOwner],
    pub(in crate::design::decode::scopes) occurrences: &'a [DesignComponentOccurrence],
}

/// Qualify the connectors of `alignment` with the operand paths of `scope`,
/// and state the joint record, where that record stands at another index than
/// the one before the scope, names the occurrences of both paths, and is
/// claimed by `scope` alone.
pub(in crate::design::decode::scopes) fn bind<'c>(
    sources: &Sources<'_>,
    scope: &DesignParameterScope,
    alignment: &mut DesignAssemblyAlignment,
    claims: impl FnOnce() -> &'c JointClaims,
) -> Result<(), CodecError> {
    let Sources {
        bytes,
        records,
        types,
        owners,
        occurrences,
    } = *sources;
    let unbound = alignment.paths_place_occurrences
        || matches!(
            alignment.form,
            Some(DesignAssemblyAlignmentForm::Frames { .. })
        );
    if !unbound || version(scope, types) != Some(3) {
        return Ok(());
    }
    let Some(grammar) = parse(bytes, scope, types) else {
        return Ok(());
    };
    if grammar.joint.checked_add(1) == Some(scope.record_index) || !grammar.paths_name_operands(3) {
        return Ok(());
    }
    let Some(paths) = exact_assembly_operand_paths(bytes, records, scope, types)? else {
        return Ok(());
    };
    let stream = native_stream(&scope.id);
    let names = |record: u32, key: &str| {
        occurrences.iter().any(|occurrence| {
            occurrence.record_index == record
                && native_stream(&occurrence.id) == stream
                && occurrence
                    .occurrence_guid
                    .as_str()
                    .eq_ignore_ascii_case(key)
        })
    };
    if names_paths(bytes, records, types, grammar.joint, &paths, names).is_none()
        || claims().get(&grammar.joint) != Some(&Some(scope.record_index))
    {
        return Ok(());
    }
    let mut bound = alignment.clone();
    bound.form = Some(DesignAssemblyAlignmentForm::qualified(
        grammar.frames,
        paths.map(|path| DesignAssemblyOperandQualifier::OccurrencePath { path }),
    ));
    bound.joint_reference = scope
        .byte_offset()
        .checked_add(u64_from_index(grammar.locator_offsets[1] + grammar.stride))
        .map(|offset| Located {
            value: grammar.joint,
            offset,
        });
    if bound.joint_reference.is_some() && valid_alignment(scope, &bound, types, owners) {
        *alignment = bound;
    }
    Ok(())
}

/// Read the joint record `joint` as far as its two connectors, and hold when
/// the occurrence list of each one is that of the operand path in its place:
/// one occurrence for each key, in order, and none for a root path. At least
/// one list names an occurrence.
fn names_paths(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    types: &StreamTypes<'_>,
    joint: u32,
    paths: &[DesignAssemblyOperandPath; 2],
    names: impl Fn(u32, &str) -> bool,
) -> Option<()> {
    let (guid, version) = types.get(&u64::from(joint))?;
    if !guid.eq_ignore_ascii_case(JOINT_TYPE_GUID)
        || *version != JOINT_VERSION
        || paths.iter().all(DesignAssemblyOperandPath::is_root)
    {
        return None;
    }
    let &[start] = records.offsets(joint) else {
        return None;
    };
    let record = bytes.get(..records.next_offset(start + 1).unwrap_or(bytes.len()))?;
    let mut view = View::over_retained(record);
    view.seek(start)?;
    view.skip(crate::layout::indexed_design_record_header::LEN)?;
    if view.take(8)? != [0; 8] {
        return None;
    }
    if flag(&mut view)? {
        for _ in 0..view.u32_le()? {
            reference(record, &mut view)?;
            view.skip(size_of::<u32>())?;
        }
    }
    if flag(&mut view)? && view.u32_le()? != 0 {
        return None;
    }
    for _ in 0..FREEDOM_SLOTS {
        match view.u32_le()? {
            0 => {}
            1 => {
                if reference(record, &mut view)? != joint {
                    return None;
                }
                view.skip(LANE_AFTER_SELF_REFERENCE)?;
            }
            _ => return None,
        }
    }
    // The kind code and one more u32.
    view.skip(2 * size_of::<u32>())?;
    if view.u8()? != 0 || usize::try_from(view.u32_le()?).ok()? != paths.len() {
        return None;
    }
    for path in paths {
        if !flag(&mut view)? {
            view.skip(FRAME_MATRIX_LEN)?;
        }
        let keys: &[Located<DesignOccurrenceKey>] = if path.is_root() {
            &[]
        } else {
            path.occurrence_guids()
        };
        if usize::try_from(view.u32_le()?).ok()? != keys.len() {
            return None;
        }
        for key in keys {
            if !names(reference(record, &mut view)?, key.value.as_str()) {
                return None;
            }
        }
        reference(record, &mut view)?;
    }
    Some(())
}

/// The target of the same-segment reference at the cursor.
fn reference(record: &[u8], view: &mut View<'_>) -> Option<u32> {
    let mut at = view.position();
    let (target, _) = take_reference(record, &mut at)?.local()?;
    view.seek(at)?;
    u32::try_from(target).ok()
}

fn flag(view: &mut View<'_>) -> Option<bool> {
    match view.u8()? {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}
