// SPDX-License-Identifier: Apache-2.0
//! What a design stores about a rip and about a corner closure.

use crate::records::feature::scope::DesignParameterScope;
use crate::records::identity::Located;
use cadmpeg_ir::scalar::FiniteReal;
use serde::{Deserialize, Serialize};

/// A rip. Without a cut it removes the wall under the picked face.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignRipOperation {
    pub(crate) face_group: Located<u32>,
    pub(crate) body_group: Located<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_cut"
    )]
    pub(crate) cut: Option<DesignRipCut>,
}

/// The cut of a rip between two points of the picked face.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignRipCut {
    pub(crate) gap_owner: Located<u32>,
    pub(crate) points: [DesignRipPoint; 2],
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignRipPoint {
    /// The reference of the scope to the point-data record.
    pub(crate) record: Located<u32>,
    /// The record that selects the vertex or the edge of the point.
    pub(crate) selection: u32,
    /// The point in centimetres, its offset included.
    pub(crate) position: Located<[FiniteReal; 3]>,
    /// The owner of the offset along the picked edge. A vertex has none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_offset_owner"
    )]
    pub(crate) offset_owner: Option<Located<u32>>,
}

/// A corner closure, which closes the corner between two walls.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignCornerClosureOperation {
    /// The first word after the extension.
    pub(crate) alignment: u32,
    pub(crate) bend_transition: u32,
    pub(crate) closure_type: u32,
    pub(crate) settings: Located<u32>,
    /// The two bytes after the settings reference.
    pub(crate) controls: [bool; 2],
    /// The owner of the gap that replaces the gap of the rule.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_gap_owner"
    )]
    pub(crate) gap_owner: Option<Located<u32>>,
    pub(crate) dominant_group: Located<u32>,
    pub(crate) submissive_group: Located<u32>,
    /// The corner relief that replaces the relief of the rule.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_relief"
    )]
    pub(crate) relief: Option<DesignCornerRelief>,
}

/// The corner relief of one corner closure.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignCornerRelief {
    pub(crate) record_index: u32,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_size_owner"
    )]
    pub(crate) size_owner: Option<Located<u32>>,
    /// The word before the shape.
    pub(crate) control: u32,
    pub(crate) shape: u32,
}

cadmpeg_core::named_optional_field!(deserialize_cut, DesignRipCut, "cut");
cadmpeg_core::named_optional_field!(deserialize_offset_owner, Located<u32>, "offset_owner");
cadmpeg_core::named_optional_field!(deserialize_gap_owner, Located<u32>, "gap_owner");
cadmpeg_core::named_optional_field!(deserialize_relief, DesignCornerRelief, "relief");
cadmpeg_core::named_optional_field!(deserialize_size_owner, Located<u32>, "size_owner");

rewrite_native_scalar!(DesignRipOperation);
rewrite_native_scalar!(DesignCornerClosureOperation);

/// Whether the reference table of `scope` names each of `records`.
fn names_each(scope: &DesignParameterScope, records: impl IntoIterator<Item = u32>) -> bool {
    records.into_iter().all(|record| {
        scope
            .reference_members()
            .values()
            .any(|member| *member == record)
    })
}

impl DesignRipOperation {
    pub(crate) fn valid_for_scope(&self, scope: &DesignParameterScope) -> bool {
        let cut = self.cut.iter().flat_map(|cut| {
            let points = cut.points.iter().flat_map(|point| {
                [point.record.value, point.selection]
                    .into_iter()
                    .chain(point.offset_owner.as_ref().map(|owner| owner.value))
            });
            points.chain([cut.gap_owner.value])
        });
        names_each(
            scope,
            cut.chain([self.face_group.value, self.body_group.value]),
        )
    }
}

impl DesignCornerClosureOperation {
    pub(crate) fn valid_for_scope(&self, scope: &DesignParameterScope) -> bool {
        let relief = self.relief.iter().flat_map(|relief| {
            let size = relief.size_owner.as_ref().map(|owner| owner.value);
            size.into_iter().chain([relief.record_index])
        });
        names_each(
            scope,
            relief
                .chain(self.gap_owner.as_ref().map(|owner| owner.value))
                .chain([
                    self.settings.value,
                    self.dominant_group.value,
                    self.submissive_group.value,
                ]),
        )
    }
}
