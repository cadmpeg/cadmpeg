// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::records::bodies::DesignBodyBinding;
use cadmpeg_f3d_native::records::entity_header::SegmentTypeData;

use crate::design::decode::component_bodies::{
    charge_type_index, ownership_type, roster_type, valid_owner,
};

pub(super) struct OwnerTypes<'a>(BTreeMap<&'a str, FastMap<u64, &'a SegmentTypeData>>);

impl<'a> OwnerTypes<'a> {
    pub(super) fn new(
        native: &'a cadmpeg_f3d_native::native::F3dNative,
        decode: &cadmpeg_core::decode::DecodeContext<'_>,
    ) -> Result<Self, cadmpeg_core::CodecError> {
        let mut rows = BTreeMap::<&str, Vec<&SegmentTypeData>>::new();
        for data in native
            .design_types
            .iter()
            .filter(|data| ownership_type(data) || roster_type(data))
        {
            if let Some(segment) = cadmpeg_f3d_native::ids::design_segment(data.id()) {
                rows.entry(segment).or_default().push(data);
            }
        }
        charge_type_index(
            decode,
            rows.values().flatten().copied(),
            "validate Fusion component ownership type index",
        )?;
        Ok(Self(
            rows.into_iter()
                .map(|(segment, rows)| (segment, crate::metastream::sole_types(rows)))
                .collect(),
        ))
    }

    pub(super) fn matches(&self, binding: &DesignBodyBinding) -> bool {
        let Some(owner) = &binding.component_owner else {
            return true;
        };
        if binding.component_owner_unresolved {
            return false;
        }
        let Some(segment) = cadmpeg_f3d_native::ids::design_segment(binding.id()) else {
            return false;
        };
        let registered = self.0.get(segment);
        let lookup = |entity| registered?.get(&entity).copied();
        valid_owner(owner, binding.entity_suffix, lookup)
    }
}
