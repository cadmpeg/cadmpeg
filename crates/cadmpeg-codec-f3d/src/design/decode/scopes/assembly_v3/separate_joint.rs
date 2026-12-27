// SPDX-License-Identifier: Apache-2.0
//! The joint record of a version-3 `Assemble` scope at another index than the
//! one before the scope.

use std::collections::HashMap;

use cadmpeg_core::collections::insert_consistent;
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::CodecError;

use super::{parse, valid_alignment, version, TYPE_GUID};
use crate::design::assembly::AS_BUILT_SCOPE_TYPE_GUID;
use crate::design::decode::joint_motion::JOINT_TYPE_GUID;
use crate::design::decode::meta::StreamTypes;
use crate::design::decode::scopes::as_built_joint_code::{
    after_parents, connector, filled_slots, flag,
};
use crate::design::decode::scopes::assembly_operand_paths::exact_assembly_operand_paths;
use crate::design::decode::scopes::shared_frames::marked_record_reference;
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_f3d_native::bytes::typed_local_reference_target;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::assembly::{
    DesignAssemblyAlignment, DesignAssemblyAlignmentForm, DesignAssemblyOperandPath,
    DesignAssemblyOperandQualifier,
};
use cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrence;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_f3d_native::records::mesh::DesignOccurrenceKey;
use cadmpeg_f3d_native::records::parameters::DesignParameterOwner;

pub(super) const JOINT_VERSION: u32 = 5;

pub(in crate::design::decode::scopes) type JointClaims = HashMap<u32, Option<u32>>;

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
        .filter_map(|(entity, _)| u32::try_from(entity).ok());
    for scope in scopes {
        let mut claim = |joint: u32| {
            if is_joint(types, joint) {
                insert_consistent(&mut claims, joint, scope);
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
        .get(u64::from(record))
        .is_some_and(|(guid, _)| guid.eq_ignore_ascii_case(JOINT_TYPE_GUID))
}

pub(in crate::design::decode::scopes) struct Sources<'a> {
    pub(in crate::design::decode::scopes) bytes: &'a [u8],
    pub(in crate::design::decode::scopes) records: &'a IndexedRecordOffsets,
    pub(in crate::design::decode::scopes) types: &'a StreamTypes<'a>,
    pub(in crate::design::decode::scopes) owners: &'a [DesignParameterOwner],
    pub(in crate::design::decode::scopes) occurrences: &'a [DesignComponentOccurrence],
}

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
    let Some(paths) = exact_assembly_operand_paths(bytes, records, scope, types) else {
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
        eprintln!("TMPBIND scope {} joint {}", scope.id, grammar.joint);
        *alignment = bound;
    }
    Ok(())
}

fn names_paths(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    types: &StreamTypes<'_>,
    joint: u32,
    paths: &[DesignAssemblyOperandPath; 2],
    names: impl Fn(u32, &str) -> bool,
) -> Option<()> {
    let (guid, version) = types.get(u64::from(joint))?;
    if !guid.eq_ignore_ascii_case(JOINT_TYPE_GUID)
        || version != JOINT_VERSION
        || paths.iter().all(DesignAssemblyOperandPath::is_root)
    {
        return None;
    }
    if records.offsets(joint).len() != 1 {
        return None;
    }
    let (record, mut view) = after_parents(bytes, records, joint)?;
    if flag(&mut view)? && view.u32_le()? != 0 {
        return None;
    }
    if !filled_slots(record, &mut view)?
        .into_iter()
        .all(|named| named == Some(u64::from(joint)))
    {
        return None;
    }
    view.skip(2 * size_of::<u32>())?;
    if flag(&mut view)? || usize::try_from(view.u32_le()?).ok()? != paths.len() {
        return None;
    }
    for path in paths {
        let keys: &[Located<DesignOccurrenceKey>] = if path.is_root() {
            &[]
        } else {
            path.occurrence_guids()
        };
        let named = connector(record, &mut view)?;
        let same = |(record, key): (&Option<u64>, &Located<DesignOccurrenceKey>)| {
            record
                .and_then(|record| u32::try_from(record).ok())
                .is_some_and(|record| names(record, key.value.as_str()))
        };
        if named.len() != keys.len() || !named.iter().zip(keys).all(same) {
            return None;
        }
    }
    Some(())
}

#[cfg(test)]
mod tests;
