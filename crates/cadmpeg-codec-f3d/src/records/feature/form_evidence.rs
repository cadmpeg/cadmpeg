// SPDX-License-Identifier: Apache-2.0
//! Source references and cage observations of a Form scope.

use cadmpeg_ir::ids::{NativeId, SubdId};
use serde::{Deserialize, Serialize};

cadmpeg_core::named_optional_field!(deserialize_group, u64, "group");
cadmpeg_core::named_optional_field!(deserialize_guid, String, "inline_type_guid");
cadmpeg_core::named_optional_field!(deserialize_resource, DesignFormResource, "resource");
cadmpeg_core::named_optional_field!(deserialize_cardinality, u32, "cardinality");
cadmpeg_core::named_optional_field!(deserialize_ordinal, u32, "ordinal");
cadmpeg_core::named_optional_field!(deserialize_asset_guid, String, "asset_guid");
cadmpeg_core::named_optional_field!(deserialize_type_guid, String, "target_type_guid");
cadmpeg_core::named_optional_field!(deserialize_version, DesignFormVersion, "version");
cadmpeg_core::named_optional_field!(deserialize_path, Vec<NativeId>, "source");

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignFormEvidence {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) direct_references: Vec<NativeId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) reference_runs: Vec<Vec<NativeId>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) lists: Vec<DesignFormList>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) positions: Vec<DesignFormPosition>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) orders: Vec<DesignFormOrderClaim>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) cardinalities: Vec<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) closures: Vec<DesignFormClosure>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) resources: Vec<DesignFormResource>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) resource_states: Vec<DesignFormResourceState>,
    pub(crate) references: Vec<DesignFormReference>,
    pub(crate) observations: Vec<DesignFormObservation>,
    pub(crate) associations: Vec<DesignFormAssociation>,
    pub(crate) membership: DesignFormMembership,
}

impl DesignFormEvidence {
    pub(crate) fn valid(&self) -> bool {
        fn selected<'a>(
            observations: &[DesignFormObservation],
            indices: impl Iterator<Item = &'a usize>,
            complete: bool,
        ) -> bool {
            let mut seen = std::collections::HashSet::new();
            indices.into_iter().all(|&index| {
                seen.insert(index)
                    && observations.get(index).is_some_and(|observation| {
                        !complete || matches!(observation.binding, DesignFormBinding::Decoded(_))
                    })
            })
        }
        let membership = match &self.membership {
            DesignFormMembership::Complete(value) => {
                selected(&self.observations, value.members.iter(), true)
            }
            DesignFormMembership::Partial(value) => {
                let ordinals_fit = value.members.iter().all(|member| {
                    member
                        .ordinal
                        .is_none_or(|ordinal| value.cardinality.is_none_or(|count| ordinal < count))
                });
                let mut ordinals = std::collections::HashSet::new();
                let distinct_ordinals = value
                    .members
                    .iter()
                    .filter_map(|member| member.ordinal)
                    .all(|ordinal| ordinals.insert(ordinal));
                let count_fits = value.cardinality.is_none_or(|count| {
                    value.members.len() <= usize::try_from(count).unwrap_or(usize::MAX)
                });
                ordinals_fit
                    && distinct_ordinals
                    && count_fits
                    && selected(
                        &self.observations,
                        value.members.iter().map(|member| &member.observation),
                        false,
                    )
            }
        };
        membership
            && self.positions.iter().all(|position| {
                position.observation < self.observations.len()
                    && position.source.as_ref().is_none_or(|path| !path.is_empty())
            })
            && self.orders.iter().all(|order| {
                order
                    .members
                    .iter()
                    .all(|&index| index < self.observations.len())
            })
            && self.closures.iter().all(|closure| {
                closure
                    .members
                    .iter()
                    .all(|&index| index < self.observations.len())
            })
            && self.lists.iter().all(|list| {
                !list.source.is_empty()
                    && list
                        .members
                        .iter()
                        .all(|member| member.ordinal < list.declared_count)
            })
            && self.reference_runs.iter().all(|run| !run.is_empty())
            && self
                .observations
                .iter()
                .all(|observation| observation.paths.iter().all(|path| !path.is_empty()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignFormList {
    pub(crate) source: Vec<NativeId>,
    pub(crate) role: DesignFormListRole,
    pub(crate) declared_count: u32,
    pub(crate) members: Vec<DesignFormListMember>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DesignFormListRole {
    CageObjects,
    TrackingSelection,
    TrackingSelectionFixedAssumed,
    CageCatalog,
    CageCatalogCompanions,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignFormListMember {
    pub(crate) ordinal: u32,
    pub(crate) reference: NativeId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignFormPosition {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_path"
    )]
    pub(crate) source: Option<Vec<NativeId>>,
    pub(crate) observation: usize,
    pub(crate) ordinal: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignFormOrderClaim {
    pub(crate) order: DesignFormKnownOrder,
    pub(crate) members: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignFormClosure {
    pub(crate) members: Vec<usize>,
    pub(crate) order: DesignFormKnownOrder,
    pub(crate) certainty: DesignFormKnownOrder,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignFormResourceState {
    pub(crate) resource: DesignFormResource,
    pub(crate) availability: DesignFormAvailability,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignFormReference {
    pub(crate) source: NativeId,
    pub(crate) role: DesignFormReferenceRole,
    pub(crate) ordinal: u32,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_group"
    )]
    pub(crate) group: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_guid"
    )]
    pub(crate) inline_type_guid: Option<String>,
    pub(crate) target: DesignFormTarget,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_resource"
    )]
    pub(crate) resource: Option<DesignFormResource>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DesignFormReferenceRole {
    Body,
    TrackingOwner,
    TrackingMember,
    TrackingMemberFixedAssumed,
    SerializerSurface,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub(crate) enum DesignFormTarget {
    Null,
    Unreadable,
    Unvisited,
    Local(NativeId),
    Segment(DesignFormSegment),
    Document(DesignFormDocument),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignFormSegment {
    pub(crate) target: u64,
    pub(crate) segment: u32,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_asset_guid"
    )]
    pub(crate) asset_guid: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignFormDocument {
    pub(crate) target: u64,
    pub(crate) segment: u32,
    pub(crate) asset_guid: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_type_guid"
    )]
    pub(crate) target_type_guid: Option<String>,
    pub(crate) link_name: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_version"
    )]
    pub(crate) version: Option<DesignFormVersion>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignFormVersion {
    pub(crate) key: String,
    pub(crate) urn: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignFormResource {
    pub(crate) source: NativeId,
    pub(crate) entry: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignFormAssociation {
    pub(crate) cage: SubdId,
    pub(crate) resource: DesignFormResource,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignFormObservation {
    pub(crate) paths: Vec<Vec<NativeId>>,
    pub(crate) binding: DesignFormBinding,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub(crate) enum DesignFormBinding {
    Decoded(DesignFormDecoded),
    Undecoded(DesignFormUndecoded),
    Unresolved,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignFormDecoded {
    pub(crate) cage: SubdId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_resource"
    )]
    pub(crate) resource: Option<DesignFormResource>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignFormUndecoded {
    pub(crate) resource: DesignFormResource,
    pub(crate) availability: DesignFormAvailability,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DesignFormAvailability {
    ActiveUndecoded,
    Inactive,
    Unknown,
    Ambiguous,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub(crate) enum DesignFormMembership {
    Complete(DesignFormComplete),
    Partial(DesignFormPartial),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignFormComplete {
    pub(crate) members: Vec<usize>,
    pub(crate) order: DesignFormKnownOrder,
    pub(crate) certainty: DesignFormKnownOrder,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignFormPartial {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_cardinality"
    )]
    pub(crate) cardinality: Option<u32>,
    pub(crate) order: DesignFormOrder,
    pub(crate) members: Vec<DesignFormMember>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignFormMember {
    pub(crate) observation: usize,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_ordinal"
    )]
    pub(crate) ordinal: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DesignFormKnownOrder {
    Source,
    Assumed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DesignFormOrder {
    Source,
    Assumed,
    Unknown,
}

rewrite_native_scalar!(DesignFormReferenceRole);
rewrite_native_scalar!(DesignFormListRole);
rewrite_native_record!(DesignFormList, []; {source, role, declared_count, members});
rewrite_native_record!(DesignFormListMember, []; {ordinal, reference});
rewrite_native_record!(DesignFormPosition, []; {source, observation, ordinal});
rewrite_native_record!(DesignFormOrderClaim, []; {order, members});
rewrite_native_record!(DesignFormClosure, []; {members, order, certainty});
rewrite_native_record!(DesignFormResourceState, []; {resource, availability});
rewrite_native_scalar!(DesignFormAvailability);
rewrite_native_scalar!(DesignFormKnownOrder);
rewrite_native_scalar!(DesignFormOrder);
rewrite_native_record!(DesignFormEvidence, []; {direct_references, reference_runs, lists, positions, orders, cardinalities, closures, resources, resource_states, references, observations, associations, membership});
rewrite_native_record!(DesignFormReference, []; {source, role, ordinal, group, inline_type_guid, target, resource});
rewrite_native_record!(DesignFormSegment, []; {target, segment, asset_guid});
rewrite_native_record!(DesignFormDocument, []; {target, segment, asset_guid, target_type_guid, link_name, version});
rewrite_native_record!(DesignFormVersion, []; {key, urn});
rewrite_native_record!(DesignFormResource, []; {source, entry});
rewrite_native_record!(DesignFormAssociation, []; {cage, resource});
rewrite_native_record!(DesignFormObservation, []; {paths, binding});
rewrite_native_record!(DesignFormDecoded, []; {cage, resource});
rewrite_native_record!(DesignFormUndecoded, []; {resource, availability});
rewrite_native_record!(DesignFormComplete, []; {members, order, certainty});
rewrite_native_record!(DesignFormPartial, []; {cardinality, order, members});
rewrite_native_record!(DesignFormMember, []; {observation, ordinal});
rewrite_native_enum!(DesignFormTarget, []; {Null, Unreadable, Unvisited, Local(id), Segment(segment), Document(document)}; native target_value);
rewrite_native_enum!(DesignFormBinding, []; {Decoded(decoded), Undecoded(undecoded), Unresolved}; native binding_value);
rewrite_native_enum!(DesignFormMembership, []; {Complete(complete), Partial(partial)});

fn target_value(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    value: &mut serde_json::Value,
    map: &mut cadmpeg_ir::schema::rewrite::typed::IdentityMap<'_>,
) -> Result<(), cadmpeg_core::CodecError> {
    use cadmpeg_ir::schema::rewrite::typed::RewriteIdentities;
    if value.get("kind").and_then(serde_json::Value::as_str) == Some("local") {
        if let Some(value) = value.get_mut("value") {
            NativeId::rewrite_native_value(ctx, value, map)?;
        }
    }
    Ok(())
}

fn binding_value(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    value: &mut serde_json::Value,
    map: &mut cadmpeg_ir::schema::rewrite::typed::IdentityMap<'_>,
) -> Result<(), cadmpeg_core::CodecError> {
    use cadmpeg_ir::schema::rewrite::typed::RewriteIdentities;
    let kind = value
        .get("kind")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    if let Some(value) = value.get_mut("value") {
        match kind.as_deref() {
            Some("decoded") => DesignFormDecoded::rewrite_native_value(ctx, value, map)?,
            Some("undecoded") => DesignFormUndecoded::rewrite_native_value(ctx, value, map)?,
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incomplete_observations_cannot_be_a_complete_membership() {
        let mut evidence = DesignFormEvidence {
            direct_references: Vec::new(),
            reference_runs: Vec::new(),
            lists: Vec::new(),
            positions: Vec::new(),
            orders: Vec::new(),
            cardinalities: Vec::new(),
            closures: Vec::new(),
            resources: Vec::new(),
            resource_states: Vec::new(),
            references: Vec::new(),
            observations: vec![DesignFormObservation {
                paths: Vec::new(),
                binding: DesignFormBinding::Unresolved,
            }],
            associations: Vec::new(),
            membership: DesignFormMembership::Partial(DesignFormPartial {
                cardinality: Some(1),
                order: DesignFormOrder::Unknown,
                members: vec![DesignFormMember {
                    observation: 0,
                    ordinal: None,
                }],
            }),
        };
        assert!(evidence.valid());
        evidence.membership = DesignFormMembership::Complete(DesignFormComplete {
            members: vec![0],
            order: DesignFormKnownOrder::Source,
            certainty: DesignFormKnownOrder::Source,
        });
        assert!(!evidence.valid());
        evidence.membership = DesignFormMembership::Partial(DesignFormPartial {
            cardinality: Some(1),
            order: DesignFormOrder::Unknown,
            members: vec![DesignFormMember {
                observation: 1,
                ordinal: None,
            }],
        });
        assert!(!evidence.valid());
    }
}
