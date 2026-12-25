// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use crate::design::decode::components::StreamComponents;
use cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrence;

fn asset(stream: &str) -> Option<String> {
    let entry =
        cadmpeg_f3d_native::ids::decode_identity_key_component(stream.strip_prefix("f3d:")?)?;
    let (segment, _) = entry.rsplit_once('/')?;
    Some(segment.rsplit_once('/')?.0.to_owned())
}

pub(super) fn resolved(
    stream: &str,
    tracked: u32,
    components: &BTreeMap<String, StreamComponents>,
    occurrences: &[DesignComponentOccurrence],
    has_assembly: bool,
) -> bool {
    if !has_assembly || tracked == 3 {
        return true;
    }
    let Some(owner) = asset(stream) else {
        return false;
    };
    components.iter().any(|(scope, components)| {
        asset(scope).as_ref() == Some(&owner)
            && components.roots.keys().any(|record| {
                *record == u64::from(tracked)
                    && (components.root_component == Some(*record)
                        || occurrences.iter().any(|occurrence| {
                            cadmpeg_f3d_native::ids::native_stream(&occurrence.id)
                                == Some(scope.as_str())
                                && occurrence.component_record_index == *record
                        }))
            })
    })
}
