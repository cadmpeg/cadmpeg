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
pub struct DesignFormEvidence {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub direct_references: Vec<NativeId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reference_runs: Vec<Vec<NativeId>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lists: Vec<DesignFormList>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub positions: Vec<DesignFormPosition>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub orders: Vec<DesignFormOrderClaim>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cardinalities: Vec<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub closures: Vec<DesignFormClosure>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resources: Vec<DesignFormResource>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resource_states: Vec<DesignFormResourceState>,
    pub references: Vec<DesignFormReference>,
    pub observations: Vec<DesignFormObservation>,
    pub associations: Vec<DesignFormAssociation>,
    pub membership: DesignFormMembership,
}

impl DesignFormEvidence {
    pub fn valid(&self) -> bool {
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
                    u32::try_from(value.members.len()).is_ok_and(|len| len <= count)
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
pub struct DesignFormList {
    pub source: Vec<NativeId>,
    pub role: DesignFormListRole,
    pub declared_count: u32,
    pub members: Vec<DesignFormListMember>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesignFormListRole {
    CageObjects,
    TrackingSelection,
    TrackingSelectionFixedAssumed,
    CageCatalog,
    CageCatalogCompanions,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignFormListMember {
    pub ordinal: u32,
    pub reference: NativeId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignFormPosition {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_path"
    )]
    pub source: Option<Vec<NativeId>>,
    pub observation: usize,
    pub ordinal: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignFormOrderClaim {
    pub order: DesignFormKnownOrder,
    pub members: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignFormClosure {
    pub members: Vec<usize>,
    pub order: DesignFormKnownOrder,
    pub certainty: DesignFormKnownOrder,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignFormResourceState {
    pub resource: DesignFormResource,
    pub availability: DesignFormAvailability,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignFormReference {
    pub source: NativeId,
    pub role: DesignFormReferenceRole,
    pub ordinal: u32,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_group"
    )]
    pub group: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_guid"
    )]
    pub inline_type_guid: Option<String>,
    pub target: DesignFormTarget,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_resource"
    )]
    pub resource: Option<DesignFormResource>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesignFormReferenceRole {
    Body,
    TrackingOwner,
    TrackingMember,
    TrackingMemberFixedAssumed,
    SerializerSurface,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum DesignFormTarget {
    Null,
    Unreadable,
    Unvisited,
    Local(NativeId),
    Segment(DesignFormSegment),
    Document(DesignFormDocument),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignFormSegment {
    pub target: u64,
    pub segment: u32,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_asset_guid"
    )]
    pub asset_guid: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignFormDocument {
    pub target: u64,
    pub segment: u32,
    pub asset_guid: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_type_guid"
    )]
    pub target_type_guid: Option<String>,
    pub link_name: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_version"
    )]
    pub version: Option<DesignFormVersion>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignFormVersion {
    pub key: String,
    pub urn: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignFormResource {
    pub source: NativeId,
    pub entry: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignFormAssociation {
    pub cage: SubdId,
    pub resource: DesignFormResource,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignFormObservation {
    pub paths: Vec<Vec<NativeId>>,
    pub binding: DesignFormBinding,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum DesignFormBinding {
    Decoded(DesignFormDecoded),
    Undecoded(DesignFormUndecoded),
    Unresolved,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignFormDecoded {
    pub cage: SubdId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_resource"
    )]
    pub resource: Option<DesignFormResource>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignFormUndecoded {
    pub resource: DesignFormResource,
    pub availability: DesignFormAvailability,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesignFormAvailability {
    ActiveUndecoded,
    Inactive,
    Unknown,
    Ambiguous,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum DesignFormMembership {
    Complete(DesignFormComplete),
    Partial(DesignFormPartial),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignFormComplete {
    pub members: Vec<usize>,
    pub order: DesignFormKnownOrder,
    pub certainty: DesignFormKnownOrder,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignFormPartial {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_cardinality"
    )]
    pub cardinality: Option<u32>,
    pub order: DesignFormOrder,
    pub members: Vec<DesignFormMember>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignFormMember {
    pub observation: usize,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_ordinal"
    )]
    pub ordinal: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesignFormKnownOrder {
    Source,
    Assumed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesignFormOrder {
    Source,
    Assumed,
    Unknown,
}
