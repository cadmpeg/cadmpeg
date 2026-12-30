// SPDX-License-Identifier: Apache-2.0
//! The joint record of a version-3 `Assemble` scope at another index than the
//! one before the scope.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashMap;

use cadmpeg_core::collections::insert_consistent;
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_ir::report::loss::LossNote;

use super::{valid_alignment, version, ScopeGrammar, TYPE_GUID};
use crate::design::assembly::AS_BUILT_SCOPE_TYPE_GUID;
use crate::design::decode::joint_motion::JOINT_TYPE_GUID;
use crate::design::decode::meta::StreamTypes;
use crate::design::decode::scopes::as_built_joint_code::{
    after_properties, connector, filled_slots, flag,
};
use crate::design::decode::scopes::assembly_operand_paths::exact_assembly_operand_paths;
use crate::design::decode::scopes::shared_frames::marked_record_reference;
use crate::loss::F3dLossCode;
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

/// The scope that owns each joint record, or `None` for a joint of two scopes.
/// `stated` gives the joint that the record grammar of a scope names. A scope
/// without one claims the joint before it, and an `Assemble` scope also every
/// joint that its bytes can refer to.
pub(in crate::design::decode::scopes) fn joint_claims(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    types: &StreamTypes<'_>,
    stated: impl Fn(u32, usize) -> Option<u32>,
) -> JointClaims {
    let mut claims = JointClaims::new();
    for (entity, (guid, _)) in types {
        let as_built = guid.eq_ignore_ascii_case(AS_BUILT_SCOPE_TYPE_GUID);
        if !as_built && !guid.eq_ignore_ascii_case(TYPE_GUID) {
            continue;
        }
        let Ok(scope) = u32::try_from(entity) else {
            continue;
        };
        let mut claim = |joint: u32| {
            let admitted = is_joint(types, joint);
            if admitted {
                insert_consistent(&mut claims, joint, scope);
            }
            admitted
        };
        let offsets = records.offsets(scope);
        if let Some(joint) = offsets.iter().find_map(|&at| stated(scope, at)) {
            claim(joint);
            continue;
        }
        if scope.checked_sub(1).is_some_and(&mut claim) && as_built {
            continue;
        }
        for &start in offsets {
            let Some(next) = start.checked_add(1) else {
                continue;
            };
            let end = records.next_offset(next).unwrap_or(bytes.len());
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
    grammar: Option<&ScopeGrammar>,
    claims: impl FnOnce() -> &'c JointClaims,
) -> Option<LossNote> {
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
    let grammar = grammar.filter(|grammar| {
        unbound
            && version(scope, types) == Some(3)
            && !grammar.names_adjacent_joint(scope)
            && grammar.paths_name_operands(3)
    })?;
    let paths = exact_assembly_operand_paths(bytes, records, scope, types, Some(grammar))?;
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
    names_paths(bytes, records, types, grammar.joint, &paths, names)?;
    let claims = claims();
    if *claims.get(&grammar.joint)? != Some(scope.record_index) {
        return claimed_twice(claims, grammar.joint, scope.record_index);
    }
    let mut bound = alignment.clone();
    bound.form = Some(DesignAssemblyAlignmentForm::qualified(
        grammar.frames.clone(),
        paths.map(|path| DesignAssemblyOperandQualifier::OccurrencePath { path }),
    ));
    bound.joint_reference = Some(Located {
        value: grammar.joint,
        offset: scope.byte_offset().checked_add(u64_from_index(
            grammar.locator_offsets[1].checked_add(grammar.stride)?,
        ))?,
    });
    if valid_alignment(scope, &bound, types, owners) {
        *alignment = bound;
    }
    None
}

fn claimed_twice(claims: &JointClaims, joint: u32, scope: u32) -> Option<LossNote> {
    claims.get(&joint)?.is_none().then(|| {
        F3dLossCode::AssemblyJointClaimedTwice.note(format!(
            "Design Assemble scope {scope} names joint record {joint}, and another assembly scope names it too; the occurrence paths of the joint are not assigned to the scope."
        ))
    })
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
    let (record, mut view) = after_properties(bytes, records, joint)?;
    if !filled_slots(record, &mut view)?
        .into_iter()
        .all(|named| named == Some(u64::from(joint)))
    {
        return None;
    }
    view.skip(2_usize.checked_mul(size_of::<u32>())?)?;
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
