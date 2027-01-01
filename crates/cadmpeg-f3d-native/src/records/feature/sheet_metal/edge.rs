#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::DesignEdgeFlangeOperation;
use crate::layout::edge_flange_full_edge_wrapper as full_edge_wrapper;
use crate::layout::edge_flange_symmetric_wrapper as symmetric_wrapper;
use crate::layout::edge_flange_two_offset_wrapper as two_offset_wrapper;
use crate::layout::edge_flange_two_side_wrapper as two_side_wrapper;
use crate::records::identity::Located;
use cadmpeg_ir::scalar::PositiveReal;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Default)]
pub enum DesignEdgeFlangeScope {
    #[default]
    Unresolved,
    Legacy(DesignEdgeFlangeOperation),
    ReferenceFramed(DesignReferenceEdgeFlange),
}

impl From<Option<DesignEdgeFlangeOperation>> for DesignEdgeFlangeScope {
    fn from(value: Option<DesignEdgeFlangeOperation>) -> Self {
        value.map_or(Self::Unresolved, Self::Legacy)
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignReferenceEdgeFlange {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_bend_position"
    )]
    pub bend_position: Option<Located<u32>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_edge_count"
    )]
    pub edge_count: Option<Located<u32>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_height_datum"
    )]
    pub height_datum: Option<Located<u32>>,
    /// Whether the wall is built from the face opposite the picked edge's face.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_flipped"
    )]
    pub flipped: Option<Located<bool>>,
    /// Whether the corners between the walls of the scope are mitered.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_mitered"
    )]
    pub mitered: Option<Located<bool>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_radius_control"
    )]
    pub radius_control: Option<Located<PositiveReal>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_angle_owner"
    )]
    pub angle_owner: Option<Located<u32>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_height_owner"
    )]
    pub height_owner: Option<Located<u32>>,
    /// The owner of the offset from the object that bounds the height.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_height_offset_owner"
    )]
    pub height_offset_owner: Option<Located<u32>>,
    /// The group that holds the object that bounds the height.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_height_target_group"
    )]
    pub height_target_group: Option<Located<u32>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_settings"
    )]
    pub settings: Option<Located<u32>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_aggregate_group"
    )]
    pub aggregate_group: Option<Located<u32>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_result_count"
    )]
    pub result_count: Option<Located<u32>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edges: Vec<DesignReferenceFlangeEdge>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub results: Vec<DesignReferenceFlangeResult>,
}
cadmpeg_core::named_optional_field!(deserialize_bend_position, Located<u32>, "bend_position");
cadmpeg_core::named_optional_field!(deserialize_edge_count, Located<u32>, "edge_count");
cadmpeg_core::named_optional_field!(deserialize_height_datum, Located<u32>, "height_datum");
cadmpeg_core::named_optional_field!(
    deserialize_radius_control,
    Located<PositiveReal>,
    "radius_control"
);
cadmpeg_core::named_optional_field!(deserialize_angle_owner, Located<u32>, "angle_owner");
cadmpeg_core::named_optional_field!(deserialize_height_owner, Located<u32>, "height_owner");
cadmpeg_core::named_optional_field!(deserialize_flipped, Located<bool>, "flipped");
cadmpeg_core::named_optional_field!(deserialize_mitered, Located<bool>, "mitered");
cadmpeg_core::named_optional_field!(
    deserialize_height_offset_owner,
    Located<u32>,
    "height_offset_owner"
);
cadmpeg_core::named_optional_field!(
    deserialize_height_target_group,
    Located<u32>,
    "height_target_group"
);
cadmpeg_core::named_optional_field!(deserialize_settings, Located<u32>, "settings");
cadmpeg_core::named_optional_field!(deserialize_aggregate_group, Located<u32>, "aggregate_group");
cadmpeg_core::named_optional_field!(deserialize_result_count, Located<u32>, "result_count");

impl DesignReferenceEdgeFlange {
    pub fn valid_for_scope(&self, scope: &super::super::scope::DesignParameterScope) -> bool {
        let within = |offset, width| scope.holds_field(offset, width);
        [
            self.bend_position.as_ref(),
            self.edge_count.as_ref(),
            self.height_datum.as_ref(),
            self.result_count.as_ref(),
        ]
        .into_iter()
        .flatten()
        .all(|field| within(field.offset, 4))
            && self
                .radius_control
                .as_ref()
                .is_none_or(|field| within(field.offset, 8))
            && self.edge_count.as_ref().is_none_or(|count| {
                usize::try_from(count.value).ok() == Some(self.edges.len()) && count.value != 0
            })
            && self
                .result_count
                .as_ref()
                .is_none_or(|count| usize::try_from(count.value).ok() == Some(self.results.len()))
            && [self.flipped.as_ref(), self.mitered.as_ref()]
                .into_iter()
                .flatten()
                .all(|field| within(field.offset, 1))
            && self.height_offset_owner.is_some() == self.height_target_group.is_some()
            && [
                self.angle_owner.as_ref(),
                self.height_owner.as_ref(),
                self.height_offset_owner.as_ref(),
                self.height_target_group.as_ref(),
                self.settings.as_ref(),
                self.aggregate_group.as_ref(),
            ]
            .into_iter()
            .flatten()
            .all(|field| scope.holds_reference(field))
            && self.edges.iter().all(|edge| {
                [edge.wrapper.as_ref(), edge.group.as_ref()]
                    .into_iter()
                    .flatten()
                    .all(|field| scope.holds_reference(field))
                    && [
                        edge.first_owner.as_ref(),
                        edge.second_owner.as_ref(),
                        edge.first_boundary.as_ref(),
                        edge.second_boundary.as_ref(),
                    ]
                    .into_iter()
                    .flatten()
                    .all(|field| scope.names_record(field.value))
                    && (edge.wrapper_member_count.is_none() || edge.span().is_some())
            })
            && self.results.iter().enumerate().all(|(ordinal, result)| {
                result
                    .record
                    .as_ref()
                    .is_none_or(|field| within(field.offset, 11))
                    && result.trailer.as_ref().is_none_or(|field| {
                        within(field.offset, 4)
                            && field.value
                                == u32::from(
                                    ordinal
                                        .checked_add(1)
                                        .is_some_and(|next| next < self.results.len()),
                                )
                    })
            })
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignReferenceFlangeEdge {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_wrapper"
    )]
    pub wrapper: Option<Located<u32>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_group"
    )]
    pub group: Option<Located<u32>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_wrapper_member_count"
    )]
    pub wrapper_member_count: Option<Located<u32>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_first_owner"
    )]
    pub first_owner: Option<Located<u32>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_second_owner"
    )]
    pub second_owner: Option<Located<u32>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_first_boundary"
    )]
    pub first_boundary: Option<Located<u32>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_second_boundary"
    )]
    pub second_boundary: Option<Located<u32>>,
}

/// The part of its edge that a wall of a flange takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesignFlangeEdgeSpan {
    FullEdge,
    /// The owner of the distance from the middle of the edge to each side.
    Symmetric(u32),
    /// The owners of the distances from the middle of the edge to the side at
    /// its start and to the side at its end.
    TwoSides([u32; 2]),
    /// Two boundaries with their offsets.
    Bounded,
}

impl DesignReferenceFlangeEdge {
    /// The part of the edge that its wrapper states. `None` where no wrapper
    /// is read, or where its references are not those of its member count.
    pub fn span(&self) -> Option<DesignFlangeEdgeSpan> {
        let count = self.wrapper_member_count.as_ref()?.value;
        if count == two_offset_wrapper::MEMBER_COUNT_VALUE {
            return Some(DesignFlangeEdgeSpan::Bounded);
        }
        if self.first_boundary.is_some() || self.second_boundary.is_some() {
            return None;
        }
        match (count, self.first_owner.as_ref(), self.second_owner.as_ref()) {
            (full_edge_wrapper::MEMBER_COUNT_VALUE, None, None) => {
                Some(DesignFlangeEdgeSpan::FullEdge)
            }
            (symmetric_wrapper::MEMBER_COUNT_VALUE, Some(owner), None) => {
                Some(DesignFlangeEdgeSpan::Symmetric(owner.value))
            }
            (two_side_wrapper::MEMBER_COUNT_VALUE, Some(first), Some(second)) => {
                Some(DesignFlangeEdgeSpan::TwoSides([first.value, second.value]))
            }
            _ => None,
        }
    }
}
cadmpeg_core::named_optional_field!(deserialize_wrapper, Located<u32>, "wrapper");
cadmpeg_core::named_optional_field!(deserialize_group, Located<u32>, "group");
cadmpeg_core::named_optional_field!(
    deserialize_wrapper_member_count,
    Located<u32>,
    "wrapper_member_count"
);
cadmpeg_core::named_optional_field!(deserialize_first_owner, Located<u32>, "first_owner");
cadmpeg_core::named_optional_field!(deserialize_second_owner, Located<u32>, "second_owner");
cadmpeg_core::named_optional_field!(deserialize_first_boundary, Located<u32>, "first_boundary");
cadmpeg_core::named_optional_field!(deserialize_second_boundary, Located<u32>, "second_boundary");

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignReferenceFlangeResult {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_record"
    )]
    pub record: Option<Located<u32>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_trailer"
    )]
    pub trailer: Option<Located<u32>>,
}
cadmpeg_core::named_optional_field!(deserialize_record, Located<u32>, "record");
cadmpeg_core::named_optional_field!(deserialize_trailer, Located<u32>, "trailer");

#[cfg(test)]
mod tests;
