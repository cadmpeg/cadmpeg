// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use crate::design::decode::components::StreamComponents;
use crate::records::feature::assembly_features::DesignComponentOccurrence;

fn asset(stream: &str) -> Option<String> {
    let entry = crate::ids::decode_identity_key_component(stream.strip_prefix("f3d:")?)?;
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
                            crate::ids::native_stream(&occurrence.id) == Some(scope.as_str())
                                && occurrence.component_record_index == *record
                        }))
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::decode::components::ComponentDefinition;
    use crate::records::mesh::DesignRelaxedGuidText;

    #[test]
    fn assembly_root_role_requires_a_decoded_reference() {
        let scope = crate::ids::native_scope("Asset/Design/BulkStream.dat");
        let act = crate::ids::native_scope("Asset/FusionACTSegmentType1/BulkStream.dat");
        let components = BTreeMap::from([(
            scope,
            StreamComponents {
                roots: BTreeMap::from([(
                    70,
                    ComponentDefinition {
                        root_entity: 4,
                        context_uuid: DesignRelaxedGuidText::try_from(
                            "00000000-0000-4000-8000-000000000000".to_owned(),
                        )
                        .unwrap(),
                        name: None,
                    },
                )]),
                root_component: Some(70),
                ..Default::default()
            },
        )]);
        assert!(resolved(&act, 70, &components, &[], true));
        assert!(!resolved(&act, 5, &components, &[], true));
        let other = crate::ids::native_scope("Other/FusionACTSegmentType1/BulkStream.dat");
        assert!(!resolved(&other, 70, &components, &[], true));
    }
}
