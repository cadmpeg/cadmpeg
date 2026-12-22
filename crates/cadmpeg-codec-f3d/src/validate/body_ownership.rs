// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use crate::records::bodies::DesignBodyBinding;
use crate::records::entity_header::SegmentTypeData;

pub(super) struct OwnerTypes<'a> {
    registered: TypeIndex<'a>,
    joined: TypeIndex<'a>,
}

type TypeIndex<'a> = BTreeMap<(&'a str, u64), Option<&'a SegmentTypeData>>;

fn type_index<'a>(
    native: &'a crate::native::F3dNative,
    decode: &cadmpeg_core::decode::DecodeContext<'_>,
    selected: impl Fn(&SegmentTypeData) -> bool,
) -> Result<TypeIndex<'a>, cadmpeg_core::CodecError> {
    let mut registered = TypeIndex::new();
    for data in native.design_types.iter().filter(|data| selected(data)) {
        let Some(segment) = crate::ids::design_segment(data.id()) else {
            continue;
        };
        for entity in data.entities.values() {
            if !registered.contains_key(&(segment, *entity)) {
                decode.retain_bytes(
                    cadmpeg_core::decode::u64_from_index(std::mem::size_of::<(
                        (&str, u64),
                        Option<&SegmentTypeData>,
                    )>()),
                    "validate Fusion component ownership type index",
                )?;
            }
            registered
                .entry((segment, *entity))
                .and_modify(|entry| *entry = None)
                .or_insert(Some(data));
        }
    }
    Ok(registered)
}

impl<'a> OwnerTypes<'a> {
    pub(super) fn new(
        native: &'a crate::native::F3dNative,
        decode: &cadmpeg_core::decode::DecodeContext<'_>,
    ) -> Result<Self, cadmpeg_core::CodecError> {
        use crate::design::decode::component_bodies::{ownership_type, roster_type};
        let through_roster = native.design_body_bindings.iter().any(|binding| {
            binding
                .component_owner
                .as_ref()
                .is_some_and(|owner| owner.roster.is_some())
        });
        Ok(Self {
            registered: type_index(native, decode, ownership_type)?,
            joined: type_index(native, decode, |data| through_roster && roster_type(data))?,
        })
    }

    pub(super) fn matches(&self, binding: &DesignBodyBinding) -> bool {
        let Some(owner) = &binding.component_owner else {
            return true;
        };
        if binding.component_owner_unresolved {
            return false;
        }
        let Some(segment) = crate::ids::design_segment(binding.id()) else {
            return false;
        };
        let lookup = |entity| {
            self.registered
                .get(&(segment, entity))
                .or_else(|| self.joined.get(&(segment, entity)))
                .copied()
                .flatten()
        };
        crate::design::decode::component_bodies::valid_owner(owner, binding.entity_suffix, lookup)
    }
}
