// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, BTreeSet};

use crate::design::decode::components::StreamComponents;
use cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrence;

fn asset(stream: &str) -> Option<String> {
    let entry = cadmpeg_core::text::percent_decoded(stream.strip_prefix("f3d:")?)?;
    let (segment, _) = entry.rsplit_once('/')?;
    Some(segment.rsplit_once('/')?.0.to_owned())
}

/// The component records of each asset that an assembly places: its root
/// component and the components of its occurrences.
pub(super) struct PlacedComponents(BTreeSet<(String, u64)>);

impl PlacedComponents {
    pub(super) fn new(
        components: &BTreeMap<String, StreamComponents>,
        occurrences: &[DesignComponentOccurrence],
    ) -> Self {
        let mut placed = BTreeMap::<&str, BTreeSet<u64>>::new();
        for occurrence in occurrences {
            if let Some(stream) = cadmpeg_f3d_native::ids::native_stream(&occurrence.id) {
                let records = placed.entry(stream).or_default();
                records.insert(occurrence.component_record_index);
            }
        }
        let mut resolved = BTreeSet::new();
        for (scope, components) in components {
            let Some(asset) = asset(scope) else { continue };
            let records = placed.get(scope.as_str()).into_iter().flatten();
            resolved.extend(
                records
                    .chain(&components.root_component)
                    .filter(|record| components.roots.contains_key(record))
                    .map(|record| (asset.clone(), *record)),
            );
        }
        Self(resolved)
    }

    /// Whether an ACT link of `stream` tracks a placed component, or the
    /// document entity.
    pub(super) fn resolves(&self, stream: &str, tracked: u32) -> bool {
        tracked == 3
            || asset(stream).is_some_and(|asset| self.0.contains(&(asset, u64::from(tracked))))
    }
}
