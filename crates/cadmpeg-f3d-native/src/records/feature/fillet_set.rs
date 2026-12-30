// SPDX-License-Identifier: Apache-2.0
//! Fillet set records that a parameter-owned `Fillet` scope names in its prefix.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::fixed_parameters::DesignFixedFilletParameters;
use super::full_round::DesignFullRoundList;
use crate::layout::fillet_set_compact_constant as compact;
use crate::layout::fillet_set_constant_version_3 as version_3;
use crate::layout::fillet_set_constant_version_6 as version_6;
use crate::layout::fillet_set_constant_version_7 as version_7;
use crate::layout::fillet_set_short_constant as short;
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
pub struct DesignFilletScope {
    pub fixed: Option<DesignFixedFilletParameters>,
    pub sets: Option<DesignFilletSetList>,
    pub full_rounds: Option<DesignFullRoundList>,
}

impl DesignFilletScope {
    pub fn admit(
        fixed: Option<DesignFixedFilletParameters>,
        sets: Option<DesignFilletSetList>,
    ) -> Self {
        match sets {
            Some(sets) => Self {
                fixed: fixed.filter(|_| sets.treating_sets().is_empty()),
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
    pub fn full_rounds(list: DesignFullRoundList) -> Self {
        Self {
            full_rounds: Some(list),
            ..Self::default()
        }
    }
}

/// Ordered fillet sets named by the prefix of a `Fillet` scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "DesignFilletSetListWire")]
pub struct DesignFilletSetList {
    /// Byte run between the set list and the edge-group list.
    pub form: DesignFilletSetListForm,
    /// Rolling-ball corner flag, the first byte of the flag run.
    pub rolling_ball_corner: bool,
    /// Fillet sets in prefix order.
    pub sets: Vec<DesignFilletSet>,
}

impl DesignFilletSetList {
    /// The sets that state the treatment of the scope: none when a set other
    /// than a short constant set names no `TangencyWeight` owner. The scope is
    /// then treated as one without a set list.
    pub fn treating_sets(&self) -> &[DesignFilletSet] {
        let is_open =
            |set: &DesignFilletSet| set.is_unweighted_constant() && !set.is_short_constant();
        if self.sets.iter().any(is_open) {
            &[]
        } else {
            &self.sets
        }
    }

    pub fn projects_short_sets(&self, groups: impl IntoIterator<Item = u32>) -> bool {
        self.treating_sets()
            .iter()
            .any(DesignFilletSet::is_short_constant)
            && self.supports_set_law_projection()
            && groups
                .into_iter()
                .all(|group| self.sets.iter().any(|set| set.group_record_index == group))
    }

    pub fn supports_set_law_projection(&self) -> bool {
        match self.sets.as_slice() {
            [] => false,
            [set] => {
                matches!(
                    set.law,
                    DesignFilletSetLaw::Asymmetric { .. } | DesignFilletSetLaw::Variable { .. }
                ) || set.is_unweighted_constant()
            }
            sets => sets.iter().all(|set| {
                matches!(set.law, DesignFilletSetLaw::Chordal { .. })
                    || set.is_unweighted_constant()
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
pub enum DesignFilletSetListForm {
    /// The rolling-ball byte, `00 01`, and nine padding bytes.
    Current,
    /// The rolling-ball byte, a flag byte, and nine padding bytes.
    Compact,
}

/// One fillet set record: an edge group, its radius law owner, and its tangency-weight owner.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignFilletSet {
    /// Indexed record of the set.
    pub record_index: u32,
    /// Byte offset of the set's indexed header.
    pub byte_offset: u64,
    /// Frame length up to the next indexed header.
    pub frame_length: u64,
    /// Construction-operand group of the scope that this set treats.
    pub group_record_index: u32,
    /// Parameter owner of the set's radius law.
    pub law: DesignFilletSetLaw,
    /// Parameter owner of the set's `TangencyWeight`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_weight_owner"
    )]
    pub tangency_weight_owner_record_index: Option<u32>,
    /// Edge-set tangent-chain flag.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_tangent_chain"
    )]
    pub tangent_chain: Option<bool>,
    /// Curvature-continuity flag of the current form.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_curvature_continuity"
    )]
    pub curvature_continuity: Option<bool>,
}

/// The layout of a constant fillet set in a type version before the current
/// form. Offsets are relative to the indexed header of the set and hold for
/// references without an inline type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EarlierConstantLayout {
    pub version: u32,
    pub tangent_chain: usize,
    pub edge_group: usize,
    pub radius_owner: usize,
    /// Whether four unset bytes follow the `Radius` owner reference and end
    /// the set.
    pub unset_fields: bool,
    /// Whether the set names a `TangencyWeight` owner.
    pub weight: bool,
}

impl EarlierConstantLayout {
    pub const FORM_MARKER: usize = compact::FORM_MARKER;

    /// The compact constant form.
    pub const COMPACT: Self = Self::new(
        9,
        compact::FLAG,
        compact::EDGE_GROUP_REFERENCE,
        compact::RADIUS_OWNER_REFERENCE,
        [true, true],
    );

    pub const ALL: [Self; 5] = [
        Self::new(
            3,
            version_3::FLAG,
            version_3::EDGE_GROUP_REFERENCE,
            version_3::RADIUS_OWNER_REFERENCE,
            [false, false],
        ),
        Self::new(
            4,
            short::FLAG,
            short::EDGE_GROUP_REFERENCE,
            short::RADIUS_OWNER_REFERENCE,
            [true, false],
        ),
        Self::new(
            6,
            version_6::FLAG,
            version_6::EDGE_GROUP_REFERENCE,
            version_6::RADIUS_OWNER_REFERENCE,
            [true, true],
        ),
        Self::new(
            7,
            version_7::FLAG,
            version_7::EDGE_GROUP_REFERENCE,
            version_7::RADIUS_OWNER_REFERENCE,
            [true, true],
        ),
        Self::COMPACT,
    ];

    const fn new(
        version: u32,
        tangent_chain: usize,
        edge_group: usize,
        radius_owner: usize,
        [unset_fields, weight]: [bool; 2],
    ) -> Self {
        Self {
            version,
            tangent_chain,
            edge_group,
            radius_owner,
            unset_fields,
            weight,
        }
    }

    pub fn of_version(version: u32) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|layout| layout.version == version)
    }

    /// The frame length when `typed` references carry an inline type.
    pub fn frame_length(&self, typed: usize) -> Option<usize> {
        const REFERENCE: usize = crate::bytes::PLAIN_LOCAL_REFERENCE_LEN;
        const INLINE_TYPE: usize = crate::bytes::TYPED_LOCAL_REFERENCE_LEN - REFERENCE;
        const WORD: usize = 4;
        let refs = 1_usize
            .checked_add(usize::from(self.weight))?
            .checked_mul(REFERENCE)?;
        let words = 2_usize
            .checked_mul(usize::from(self.unset_fields))?
            .checked_add(1)?
            .checked_mul(WORD)?;
        let inline = INLINE_TYPE.checked_mul(typed)?;
        self.radius_owner
            .checked_add(refs)?
            .checked_add(words)?
            .checked_add(inline)
    }
}

impl DesignFilletSet {
    /// Type version of a set record in the current form.
    pub const CURRENT_FORM_VERSION: u32 = 10;

    /// Whether the set is a constant set that names no `TangencyWeight` owner.
    pub fn is_unweighted_constant(&self) -> bool {
        matches!(self.law, DesignFilletSetLaw::Constant { .. })
            && self.tangency_weight_owner_record_index.is_none()
    }

    /// Whether the set has the short constant form, which states no tangent
    /// chain.
    pub fn is_short_constant(&self) -> bool {
        self.is_unweighted_constant() && self.tangent_chain.is_none()
    }

    pub fn frame_length_matches_law(&self) -> bool {
        const ONE_OWNER: usize = 97;
        const TWO_OFFSETS: usize = 107;
        const VARIABLE: usize = 109;
        const MIDPOINT: usize = 22;
        let length = usize::try_from(self.frame_length).ok();
        let expected = match &self.law {
            DesignFilletSetLaw::Constant { .. } if self.curvature_continuity.is_none() => {
                let weight = self.tangency_weight_owner_record_index.is_some();
                let max_typed = if weight { 3_usize } else { 2_usize };
                return EarlierConstantLayout::ALL
                    .iter()
                    .filter(|layout| layout.weight == weight)
                    .any(|layout| {
                        (0..=max_typed).any(|typed| {
                            layout
                                .frame_length(typed)
                                .is_some_and(|expected| length == Some(expected))
                        })
                    });
            }
            _ if self.curvature_continuity.is_none() && !self.has_implicit_ordinal() => {
                return false
            }
            DesignFilletSetLaw::Constant { .. } | DesignFilletSetLaw::Chordal { .. } => ONE_OWNER,
            DesignFilletSetLaw::Asymmetric { .. } if self.has_implicit_ordinal() => {
                crate::layout::fillet_set_asymmetric::LEN
            }
            DesignFilletSetLaw::Asymmetric { .. } => TWO_OFFSETS,
            DesignFilletSetLaw::Variable { middle, .. } => {
                let Some(expected) = middle
                    .len()
                    .checked_mul(MIDPOINT)
                    .and_then(|extra| VARIABLE.checked_add(extra))
                else {
                    return false;
                };
                expected
            }
        };
        length == Some(expected)
    }

    pub fn options_match_law(&self) -> bool {
        if self.is_unweighted_constant() {
            return self.curvature_continuity.is_none();
        }
        if self.has_implicit_ordinal() {
            return self.tangent_chain.is_none() && self.curvature_continuity.is_none();
        }
        self.tangency_weight_owner_record_index.is_some() && self.tangent_chain.is_some()
    }

    pub fn has_implicit_ordinal(&self) -> bool {
        matches!(self.law, DesignFilletSetLaw::Asymmetric { .. })
            && self.tangency_weight_owner_record_index.is_none()
    }
}

/// Parameter owner that carries a fillet set's radius law.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DesignFilletSetLaw {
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
pub struct DesignFilletMidpointOwners {
    pub radius_owner_record_index: u32,
    pub position_owner_record_index: u32,
}

impl DesignFilletSetLaw {
    pub fn owner_roles(&self) -> impl Iterator<Item = (u32, &'static str)> + '_ {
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

    pub fn radius_law(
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
