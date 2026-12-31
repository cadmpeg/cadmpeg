// SPDX-License-Identifier: Apache-2.0
//! Registration admission for construction tracking wrappers and carriers.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
use crate::metastream::MetaStream;
use cadmpeg_f3d_native::records::entity_header::SegmentTypeData;
use cadmpeg_f3d_native::records::references::DesignClassTag;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionTrackingPath;
use std::collections::HashSet;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Wrapper,
    Carrier,
    TrailingTransform,
}

pub(super) struct Registry {
    meta: Arc<MetaStream>,
    kinds: cadmpeg_f3d_native::history_records::fast_map::FastMap<usize, Kind>,
    entities: HashSet<(usize, u64)>,
}

use crate::design::registrations::{
    Registration, PLACEMENT_TRACKING_FLAG, TRACKING_CARRIER, TRACKING_WRAPPER,
};

const TYPES: [(Registration, Kind); 3] = [
    (TRACKING_WRAPPER, Kind::Wrapper),
    (TRACKING_CARRIER, Kind::Carrier),
    (PLACEMENT_TRACKING_FLAG, Kind::TrailingTransform),
];

fn registration(row: &SegmentTypeData) -> Option<Kind> {
    TYPES
        .into_iter()
        .find(|(reg, _)| reg.matches(row))
        .map(|(_, kind)| kind)
}

impl Registry {
    pub(super) fn new(meta: Arc<MetaStream>) -> Self {
        let mut kinds = cadmpeg_f3d_native::history_records::fast_map::FastMap::default();
        let mut entities = HashSet::new();
        for (ordinal, row) in meta.types.iter().enumerate() {
            let Some(kind) = registration(row) else {
                continue;
            };
            kinds.insert(ordinal, kind);
            entities.extend(row.entities.values().map(|entity| (ordinal, *entity)));
        }
        Self {
            meta,
            kinds,
            entities,
        }
    }

    fn header(&self, class: &DesignClassTag, entity: u32, offset: u64, kind: Kind) -> bool {
        let Some(ordinal) = class.dynamic_ordinal() else {
            return false;
        };
        self.kinds.get(&ordinal) == Some(&kind)
            && self.entities.contains(&(ordinal, u64::from(entity)))
            && self
                .meta
                .records
                .binary_search_by_key(&offset, |record| record.bulk_offset)
                .is_ok_and(|index| self.meta.records[index].entity_id == u64::from(entity))
    }

    pub(super) fn supports_transform(
        &self,
        transform: &cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandTransform,
    ) -> bool {
        if !self.header(
            &transform.class_tag,
            transform.record_index(),
            transform.byte_offset(),
            Kind::TrailingTransform,
        ) {
            return false;
        }
        let Ok(index) = self
            .meta
            .records
            .binary_search_by_key(&transform.byte_offset(), |record| record.bulk_offset)
        else {
            return false;
        };
        let Some(next) = index
            .checked_add(1_usize)
            .and_then(|next| self.meta.records.get(next))
        else {
            return false;
        };
        let Some(ordinal) = transform.following_class_tag.dynamic_ordinal() else {
            return false;
        };
        next.bulk_offset == transform.following_byte_offset()
            && next.entity_id == u64::from(transform.following_record_index())
            && self.meta.types.get(ordinal).is_some_and(|row| {
                row.entities
                    .values()
                    .any(|entity| *entity == next.entity_id)
            })
    }

    pub(super) fn supports(&self, path: &DesignConstructionTrackingPath) -> bool {
        self.header(
            &path.wrapper_class_tag,
            path.wrapper_record_index(),
            path.wrapper_byte_offset(),
            Kind::Wrapper,
        ) && self.header(
            &path.carrier_class_tag,
            path.carrier_record_index(),
            path.carrier_byte_offset(),
            Kind::Carrier,
        )
    }
}

#[cfg(test)]
mod tests;
