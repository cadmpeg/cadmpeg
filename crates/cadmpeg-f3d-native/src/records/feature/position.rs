#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::assembly::DesignAssemblyOperandPath;
use super::scope::DesignParameterScope;
use crate::bytes::reference_fields::{read_reference_fields, ReferenceFields};
use crate::layout::{
    captured_position_matrix as matrix, captured_position_prefix as prefix,
    captured_position_row as row, captured_position_suffix as suffix, captured_position_v4 as v4,
};
use crate::records::identity::Located;
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_ir::scalar::FiniteReal;
use serde::{Deserialize, Serialize};

cadmpeg_core::named_optional_field!(deserialize_position_prefix, DesignCapturedPrefix, "prefix");
cadmpeg_core::named_optional_field!(
    deserialize_operation_base_version,
    u32,
    "operation_base_version"
);
cadmpeg_core::named_optional_field!(
    deserialize_position_matrix,
    Located<[FiniteReal; 16]>,
    "matrix"
);
cadmpeg_core::named_optional_field!(deserialize_position_path_index, usize, "path_index");
cadmpeg_core::named_optional_field!(
    deserialize_position_occurrence,
    cadmpeg_ir::ids::OccurrenceId,
    "occurrence"
);

/// The version of the Position class in the type table of the segment. It
/// selects the layout of the record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, cadmpeg_derive::WireCode)]
#[serde(try_from = "u32", into = "u32")]
#[wire(
    repr = u32,
    start = 4,
    error = "a captured Position has class version 4, 5, or 6"
)]
pub enum DesignPositionVersion {
    V4,
    V5,
    V6,
}

pub fn suffix_zero_counts(operation_base: Option<u32>) -> &'static [usize] {
    const LONG: usize = suffix::ZERO_TAIL_VALUE.len();
    if operation_base == Some(1) {
        &[1, LONG]
    } else {
        &[LONG]
    }
}

impl DesignPositionVersion {
    fn suffix_len(self, zeros: usize) -> Option<usize> {
        const V4_BASE: usize = suffix::ZERO_TAIL - suffix::IDENTITY_LENGTH;
        const V5_BASE: usize = suffix::ZERO_TAIL;
        let base = match self {
            Self::V4 => V4_BASE,
            Self::V5 | Self::V6 => V5_BASE,
        };
        base.checked_add(zeros)
    }
}

/// A joint that a captured Position lists before its rows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignCapturedJoint {
    pub references: [ReferenceFields<String, String>; 2],
    pub selector: u32,
    pub freedoms: Vec<DesignCapturedFreedom>,
}

/// One stored freedom of a captured joint. Its fields keep the stored order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignCapturedFreedom {
    pub leading_word: u32,
    pub leading_value: FiniteReal,
    pub reference: ReferenceFields<String, String>,
    pub reference_word: u32,
    pub code: u32,
    pub value: FiniteReal,
    pub trailing_byte: u8,
}

impl DesignCapturedJoint {
    fn encoded_len(&self) -> Option<usize> {
        let mut length = 8_usize;
        for reference in &self.references {
            length = length.checked_add(reference_len(reference)?)?;
        }
        for freedom in &self.freedoms {
            length = length
                .checked_add(reference_len(&freedom.reference)?)?
                .checked_add(FREEDOM_FIXED_LEN)?;
        }
        Some(length)
    }
}

pub const FREEDOM_FIXED_LEN: usize = 4 + 8 + 4 + 4 + 8 + 1;

fn reference_len(reference: &ReferenceFields<String, String>) -> Option<usize> {
    if *reference == read_reference_fields(&[0], 0).fields.into_owned() {
        return Some(1);
    }
    reference.encoded().map(|bytes| bytes.len())
}

/// The prefix of a captured Position before its row count.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignCapturedPrefix {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flag: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub joints: Vec<DesignCapturedJoint>,
}

impl DesignCapturedPrefix {
    fn encoded_len(&self, version: DesignPositionVersion) -> Option<usize> {
        const WORD: usize = prefix::JOINT_COUNT - prefix::ZERO_WORD;
        const BASE: usize = prefix::LEN - WORD;
        let words = usize::from(self.flag)
            .checked_add(usize::from(matches!(version, DesignPositionVersion::V6)))?;
        let init = words
            .checked_mul(WORD)
            .and_then(|extra| BASE.checked_add(extra))?;
        self.joints.iter().try_fold(init, |length, joint| {
            length.checked_add(joint.encoded_len()?)
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignCapturedPosition {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flag: bool,
    pub target: Located<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_position_matrix"
    )]
    pub matrix: Option<Located<[FiniteReal; 16]>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_position_path_index"
    )]
    pub path_index: Option<usize>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_position_occurrence"
    )]
    pub occurrence: Option<cadmpeg_ir::ids::OccurrenceId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignCapturedPositions {
    pub class_version: DesignPositionVersion,
    /// The version of the operation base type; `None` when the type table does not
    /// have exactly one row for it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_operation_base_version"
    )]
    pub operation_base_version: Option<u32>,
    /// `None` when the bytes before the row count are unread.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_position_prefix"
    )]
    pub prefix: Option<DesignCapturedPrefix>,
    pub rows: Vec<DesignCapturedPosition>,
    pub paths: Vec<DesignAssemblyOperandPath>,
}

impl DesignCapturedPositions {
    pub fn valid_for_scope(&self, scope: &DesignParameterScope) -> bool {
        if scope.kind_name() != "Position" {
            return false;
        }
        let Some(start) = self
            .prefix_len(scope)
            .and_then(|length| scope.byte_offset().checked_add(u64_from_index(length)))
        else {
            return false;
        };
        let ends_at_count = |rows_end: u64| {
            suffix_zero_counts(self.operation_base_version)
                .iter()
                .any(|zeros| {
                    let Some(suffix_len) = self.class_version.suffix_len(*zeros) else {
                        return false;
                    };
                    let suffix = u64_from_index(suffix_len);
                    rows_end.checked_add(suffix) == Some(scope.reference_count_offset())
                })
        };
        // The decoder reads the row references of a scope in one spelling (DR-4471).
        [11, crate::bytes::TYPED_LOCAL_REFERENCE_LEN]
            .into_iter()
            .any(|reference| self.rows_end(start, reference).is_some_and(ends_at_count))
            && self.paths_valid(scope)
    }

    fn prefix_len(&self, scope: &DesignParameterScope) -> Option<usize> {
        if let Some(prefix) = &self.prefix {
            return prefix.encoded_len(self.class_version);
        }
        let fixed = matches!(self.class_version, DesignPositionVersion::V4)
            && scope.byte_offset().checked_add(u64_from_index(v4::LEN))
                == Some(scope.reference_count_offset())
            && matches!(self.rows.as_slice(), [position]
                if position.matrix.is_some() && position.target.value != 0);
        fixed.then_some(v4::ROW)
    }

    fn rows_end(&self, start: u64, reference: usize) -> Option<u64> {
        const BASE: usize = row::LEN - 11;
        let fixed = BASE.checked_add(reference)?;
        self.rows.iter().try_fold(start, |at, position| {
            let matrix_at = at.checked_add(u64_from_index(fixed))?;
            (at.checked_add(u64_from_index(row::TARGET)) == Some(position.target.offset)
                && position
                    .matrix
                    .as_ref()
                    .is_none_or(|matrix| matrix.offset == matrix_at))
            .then_some(())?;
            matrix_at.checked_add(u64_from_index(
                position.matrix.as_ref().map_or(0, |_| matrix::LEN),
            ))
        })
    }

    fn paths_valid(&self, scope: &DesignParameterScope) -> bool {
        let mut next_path = 0_usize;
        let mut targets = std::collections::BTreeSet::new();
        for position in &self.rows {
            if position.occurrence.is_some() && position.path_index.is_none() {
                return false;
            }
            if let Some(index) = position.path_index {
                let Some(path) = self.paths.get(index) else {
                    return false;
                };
                if index > next_path || path.link().locator_record_index != position.target.value {
                    return false;
                }
                if index == next_path {
                    if path.link().locator_reference_offset != position.target.offset
                        || !targets.insert(position.target.value)
                        || scope
                            .paired_byte_offset()
                            .checked_add(u64_from_index(
                                crate::layout::indexed_design_record_header::LEN,
                            ))
                            .is_none_or(|minimum| path.link().locator_byte_offset < minimum)
                        || !path.admitted_by_type()
                    {
                        return false;
                    }
                    let Some(advanced) = next_path.checked_add(1) else {
                        return false;
                    };
                    next_path = advanced;
                }
            }
        }
        next_path == self.paths.len()
    }
}
