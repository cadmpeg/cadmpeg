// SPDX-License-Identifier: Apache-2.0
//! Fillet set records that a parameter-owned `Fillet` scope names in its prefix.

use super::fixed_parameters::DesignFixedFilletParameters;
use super::full_round::DesignFullRoundList;
use crate::records::topology::fillet::{DesignFilletMidpoint, DesignFilletRadiusLaw};
use serde::{Deserialize, Serialize};

cadmpeg_core::named_optional_field!(
    deserialize_curvature_continuity,
    bool,
    "curvature_continuity"
);
cadmpeg_core::named_optional_field!(deserialize_tangent_chain, bool, "tangent_chain");
cadmpeg_core::named_optional_field!(
    deserialize_weight_owner,
    u32,
    "tangency_weight_owner_record_index"
);

/// Operation data of a `Fillet` scope: fixed scalar lanes, or the fillet sets or the
/// full rounds of its prefix.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct DesignFilletScope {
    pub(crate) fixed: Option<DesignFixedFilletParameters>,
    pub(crate) sets: Option<DesignFilletSetList>,
    pub(crate) full_rounds: Option<DesignFullRoundList>,
}

impl DesignFilletScope {
    /// The payload of one decoded `Fillet` scope; a set list takes precedence
    /// over fixed scalar lanes.
    pub(crate) fn admit(
        fixed: Option<DesignFixedFilletParameters>,
        sets: Option<DesignFilletSetList>,
    ) -> Self {
        match sets {
            Some(sets) => Self {
                sets: Some(sets),
                ..Self::default()
            },
            None => Self {
                fixed,
                ..Self::default()
            },
        }
    }

    /// The payload of a `Fillet` scope whose prefix names full rounds.
    pub(crate) fn full_rounds(list: DesignFullRoundList) -> Self {
        Self {
            full_rounds: Some(list),
            ..Self::default()
        }
    }
}

/// Ordered fillet sets named by the prefix of a `Fillet` scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "DesignFilletSetListWire")]
pub(crate) struct DesignFilletSetList {
    /// Byte run between the set list and the edge-group list.
    pub(crate) form: DesignFilletSetListForm,
    /// Rolling-ball corner flag, the first byte of the flag run.
    pub(crate) rolling_ball_corner: bool,
    /// Fillet sets in prefix order.
    pub(crate) sets: Vec<DesignFilletSet>,
}

impl DesignFilletSetList {
    pub(crate) fn projects_short_sets(&self, groups: impl IntoIterator<Item = u32>) -> bool {
        self.sets.iter().any(DesignFilletSet::is_short_constant)
            && self.supports_set_law_projection()
            && groups
                .into_iter()
                .all(|group| self.sets.iter().any(|set| set.group_record_index == group))
    }

    pub(crate) fn supports_set_law_projection(&self) -> bool {
        match self.sets.as_slice() {
            [] => false,
            [set] => {
                matches!(
                    set.law,
                    DesignFilletSetLaw::Asymmetric { .. } | DesignFilletSetLaw::Variable { .. }
                ) || set.is_short_constant()
            }
            sets => sets.iter().all(|set| {
                matches!(set.law, DesignFilletSetLaw::Chordal { .. }) || set.is_short_constant()
            }),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DesignFilletSetListWire {
    form: DesignFilletSetListForm,
    rolling_ball_corner: bool,
    sets: Vec<DesignFilletSet>,
}

impl TryFrom<DesignFilletSetListWire> for DesignFilletSetList {
    type Error = &'static str;

    fn try_from(wire: DesignFilletSetListWire) -> Result<Self, Self::Error> {
        if wire.sets.is_empty() {
            return Err("a fillet set list names at least one set");
        }
        if !wire.sets.iter().all(DesignFilletSet::options_match_law)
            || (wire.sets.len() != 1 && wire.sets.iter().any(DesignFilletSet::has_implicit_ordinal))
        {
            return Err("a fillet set list has incompatible law options");
        }
        Ok(Self {
            form: wire.form,
            rolling_ball_corner: wire.rolling_ball_corner,
            sets: wire.sets,
        })
    }
}

/// Byte run between the set list and the edge-group list of a `Fillet` scope prefix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DesignFilletSetListForm {
    /// The rolling-ball byte, `00 01`, and nine padding bytes.
    Current,
    /// `01 01` and nine padding bytes.
    Compact,
}

/// One fillet set record: an edge group, its radius law owner, and its tangency-weight owner.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignFilletSet {
    /// Indexed record of the set.
    pub(crate) record_index: u32,
    /// Byte offset of the set's indexed header.
    pub(crate) byte_offset: u64,
    /// Frame length up to the next indexed header.
    pub(crate) frame_length: u64,
    /// Construction-operand group of the scope that this set treats.
    pub(crate) group_record_index: u32,
    /// Parameter owner of the set's radius law.
    pub(crate) law: DesignFilletSetLaw,
    /// Parameter owner of the set's `TangencyWeight`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_weight_owner"
    )]
    pub(crate) tangency_weight_owner_record_index: Option<u32>,
    /// Edge-set tangent-chain flag.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_tangent_chain"
    )]
    pub(crate) tangent_chain: Option<bool>,
    /// Curvature-continuity flag of the current form.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_curvature_continuity"
    )]
    pub(crate) curvature_continuity: Option<bool>,
}

impl DesignFilletSet {
    pub(crate) fn is_short_constant(&self) -> bool {
        usize::try_from(self.frame_length) == Ok(crate::layout::fillet_set_short_constant::LEN)
            && matches!(self.law, DesignFilletSetLaw::Constant { .. })
    }

    /// Whether the frame length is that of the form and the law of the set.
    /// Only the current form stores the curvature-continuity flag.
    pub(crate) fn frame_length_matches_law(&self) -> bool {
        const ONE_OWNER: usize = 97;
        const TWO_OFFSETS: usize = 107;
        const VARIABLE: usize = 109;
        const MIDPOINT: usize = 22;
        let expected = match &self.law {
            DesignFilletSetLaw::Constant { .. } if self.is_short_constant() => {
                crate::layout::fillet_set_short_constant::LEN
            }
            DesignFilletSetLaw::Constant { .. } if self.curvature_continuity.is_none() => {
                crate::layout::fillet_set_compact_constant::LEN
            }
            DesignFilletSetLaw::Constant { .. } | DesignFilletSetLaw::Chordal { .. } => ONE_OWNER,
            DesignFilletSetLaw::Asymmetric { .. } if self.has_implicit_ordinal() => {
                crate::layout::fillet_set_asymmetric::LEN
            }
            DesignFilletSetLaw::Asymmetric { .. } => TWO_OFFSETS,
            DesignFilletSetLaw::Variable { middle, .. } => VARIABLE + MIDPOINT * middle.len(),
        };
        usize::try_from(self.frame_length) == Ok(expected)
    }

    pub(crate) fn options_match_law(&self) -> bool {
        if self.is_short_constant() {
            return self.tangency_weight_owner_record_index.is_none()
                && self.tangent_chain.is_none()
                && self.curvature_continuity.is_none();
        }
        if self.has_implicit_ordinal() {
            return self.tangent_chain.is_none() && self.curvature_continuity.is_none();
        }
        self.tangency_weight_owner_record_index.is_some() && self.tangent_chain.is_some()
    }

    /// Whether the set is of the two-offset form without a tangency weight,
    /// which stores no ordinal.
    pub(crate) fn has_implicit_ordinal(&self) -> bool {
        matches!(self.law, DesignFilletSetLaw::Asymmetric { .. })
            && self.tangency_weight_owner_record_index.is_none()
    }
}

/// Parameter owner that carries a fillet set's radius law.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum DesignFilletSetLaw {
    /// Owner of a `Radius` parameter.
    Constant {
        /// Radius parameter owner record.
        radius_owner_record_index: u32,
    },
    /// Owner of a `ChordLen` parameter.
    Chordal {
        /// Chord-length parameter owner record.
        chord_length_owner_record_index: u32,
    },
    /// Two support-face offsets with a separate owner for each side.
    Asymmetric {
        /// First offset owner record.
        offset_one_owner_record_index: u32,
        /// Second offset owner record.
        offset_two_owner_record_index: u32,
        /// Whether the set reverses the support face of each offset.
        reversed: bool,
    },
    /// Endpoint and midpoint owners in native order.
    Variable {
        /// Start radius owner record.
        start_radius_owner_record_index: u32,
        /// End radius owner record.
        end_radius_owner_record_index: u32,
        /// Paired midpoint owners in set-list order.
        middle: Vec<DesignFilletMidpointOwners>,
    },
}

/// Owners at one common ordinal in the midpoint radius and position lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignFilletMidpointOwners {
    pub(crate) radius_owner_record_index: u32,
    pub(crate) position_owner_record_index: u32,
}

impl DesignFilletSetLaw {
    /// Each owner of the law with the source kind of its parameter.
    pub(crate) fn owner_roles(&self) -> impl Iterator<Item = (u32, &'static str)> + '_ {
        let (fixed, middle) = match self {
            Self::Constant {
                radius_owner_record_index,
            } => (
                [Some((*radius_owner_record_index, "Radius")), None],
                &[][..],
            ),
            Self::Chordal {
                chord_length_owner_record_index,
            } => (
                [Some((*chord_length_owner_record_index, "ChordLen")), None],
                &[][..],
            ),
            Self::Asymmetric {
                offset_one_owner_record_index,
                offset_two_owner_record_index,
                reversed: _,
            } => (
                [
                    Some((*offset_one_owner_record_index, "EdgeOffset1")),
                    Some((*offset_two_owner_record_index, "EdgeOffset2")),
                ],
                &[][..],
            ),
            Self::Variable {
                start_radius_owner_record_index,
                end_radius_owner_record_index,
                middle,
            } => (
                [
                    Some((*start_radius_owner_record_index, "StartRadius")),
                    Some((*end_radius_owner_record_index, "EndRadius")),
                ],
                middle.as_slice(),
            ),
        };
        fixed
            .into_iter()
            .flatten()
            .chain(middle.iter().flat_map(|station| {
                [
                    (station.radius_owner_record_index, "MidRadius"),
                    (station.position_owner_record_index, "MidParams"),
                ]
            }))
    }

    /// The radius law of the parameters that the owners of this law own, where
    /// `parameter` gives the parameter record of an owner record.
    pub(crate) fn radius_law(
        &self,
        parameter: impl Fn(u32) -> Option<u32>,
    ) -> Option<DesignFilletRadiusLaw> {
        Some(match self {
            Self::Constant {
                radius_owner_record_index,
            } => DesignFilletRadiusLaw::Constant {
                radius_parameter_record_index: parameter(*radius_owner_record_index)?,
            },
            Self::Chordal {
                chord_length_owner_record_index,
            } => DesignFilletRadiusLaw::Chordal {
                chord_length_parameter_record_index: parameter(*chord_length_owner_record_index)?,
            },
            Self::Asymmetric {
                offset_one_owner_record_index,
                offset_two_owner_record_index,
                reversed: _,
            } => DesignFilletRadiusLaw::Asymmetric {
                offset_one_parameter_record_index: parameter(*offset_one_owner_record_index)?,
                offset_two_parameter_record_index: parameter(*offset_two_owner_record_index)?,
            },
            Self::Variable {
                start_radius_owner_record_index,
                end_radius_owner_record_index,
                middle,
            } => DesignFilletRadiusLaw::Variable {
                start_radius_parameter_record_index: parameter(*start_radius_owner_record_index)?,
                end_radius_parameter_record_index: parameter(*end_radius_owner_record_index)?,
                middle: middle
                    .iter()
                    .map(|station| {
                        Some(DesignFilletMidpoint {
                            radius_parameter_record_index: parameter(
                                station.radius_owner_record_index,
                            )?,
                            parameter_record_index: parameter(station.position_owner_record_index)?,
                        })
                    })
                    .collect::<Option<_>>()?,
            },
        })
    }
}

mod identity_rewrite;
