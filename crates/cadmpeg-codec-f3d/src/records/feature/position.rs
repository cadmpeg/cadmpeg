use super::assembly::DesignAssemblyOperandPath;
use super::scope::DesignParameterScope;
use crate::bytes::reference_fields::{ReadField, ReferenceFields};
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

/// A joint that a captured Position lists before its rows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignCapturedJoint {
    pub(crate) references: [ReferenceFields<String, String>; 2],
    pub(crate) selector: u32,
    pub(crate) freedoms: Vec<DesignCapturedFreedom>,
}

/// One stored freedom of a captured joint. Its fields keep the stored order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignCapturedFreedom {
    pub(crate) leading_word: u32,
    pub(crate) leading_value: FiniteReal,
    pub(crate) reference: ReferenceFields<String, String>,
    pub(crate) reference_word: u32,
    pub(crate) code: u32,
    pub(crate) value: FiniteReal,
    pub(crate) trailing_byte: u8,
}

impl DesignCapturedJoint {
    fn encoded_len(&self) -> Option<usize> {
        // The selector and the freedom count.
        let mut length = 4 + 4;
        for reference in &self.references {
            length += reference_len(reference)?;
        }
        for freedom in &self.freedoms {
            length += reference_len(&freedom.reference)? + FREEDOM_FIXED_LEN;
        }
        Some(length)
    }
}

/// The bytes of a freedom beside its reference: the leading word and value, two
/// words, the value, and the trailing byte.
pub(crate) const FREEDOM_FIXED_LEN: usize = 4 + 8 + 4 + 4 + 8 + 1;

fn reference_len(reference: &ReferenceFields<String, String>) -> Option<usize> {
    if reference.complete && reference.present == ReadField::Value(0) {
        return Some(1);
    }
    reference.encoded().map(|bytes| bytes.len())
}

/// The prefix of a captured Position before its row count.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignCapturedPrefix {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) flag: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) joints: Vec<DesignCapturedJoint>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignCapturedPosition {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) flag: bool,
    pub(crate) target: Located<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_position_matrix"
    )]
    pub(crate) matrix: Option<Located<[FiniteReal; 16]>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_position_path_index"
    )]
    pub(crate) path_index: Option<usize>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_position_occurrence"
    )]
    pub(crate) occurrence: Option<cadmpeg_ir::ids::OccurrenceId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignCapturedPositions {
    /// `None` when the bytes before the row count are not a joint list.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_position_prefix"
    )]
    pub(crate) prefix: Option<DesignCapturedPrefix>,
    pub(crate) rows: Vec<DesignCapturedPosition>,
    pub(crate) paths: Vec<DesignAssemblyOperandPath>,
}

impl DesignCapturedPositions {
    pub(crate) fn valid_for_scope(&self, scope: &DesignParameterScope) -> bool {
        if scope.kind_name() != "Position" {
            return false;
        }
        let Some(start) = self.rows_start(scope) else {
            return false;
        };
        // Every reference of one scope has the same spelling.
        [11, crate::bytes::TYPED_LOCAL_REFERENCE_LEN]
            .into_iter()
            .any(|reference| {
                self.rows_end(start, reference).is_some_and(|end| {
                    [suffix::LEN, suffix::LEN - suffix::IDENTITY_LENGTH]
                        .into_iter()
                        .any(|length| {
                            end.checked_add(u64_from_index(length))
                                == Some(scope.reference_count_offset())
                        })
                })
            })
            && self.paths_valid(scope)
    }

    /// The offset of the first row, or of the suffix when there is no row.
    fn rows_start(&self, scope: &DesignParameterScope) -> Option<u64> {
        let Some(first) = self.rows.first() else {
            // Without a row, only the suffix places the end of the prefix.
            return [suffix::LEN, suffix::LEN - suffix::IDENTITY_LENGTH]
                .into_iter()
                .filter_map(|length| {
                    scope
                        .reference_count_offset()
                        .checked_sub(u64_from_index(length))
                })
                .find(|start| self.start_admitted(scope, *start));
        };
        first
            .target
            .offset
            .checked_sub(u64_from_index(row::TARGET))
            .filter(|start| self.start_admitted(scope, *start))
    }

    fn start_admitted(&self, scope: &DesignParameterScope, start: u64) -> bool {
        let Some(relative) = start.checked_sub(scope.byte_offset()) else {
            return false;
        };
        let Some(stored) = &self.prefix else {
            return relative == u64_from_index(v4::ROW)
                && scope.byte_offset().checked_add(u64_from_index(v4::LEN))
                    == Some(scope.reference_count_offset())
                && matches!(self.rows.as_slice(), [position]
                    if position.matrix.is_some() && position.target.value != 0);
        };
        let Some(joints) = stored
            .joints
            .iter()
            .try_fold(0, |length, joint| Some(length + joint.encoded_len()?))
        else {
            return false;
        };
        let long = u64_from_index(prefix::LEN + joints);
        let word = u64_from_index(prefix::JOINT_COUNT - prefix::ZERO_WORD);
        relative == long || (!stored.flag && relative == long - word)
    }

    /// The end of the rows when each row reference spans `reference` bytes.
    fn rows_end(&self, start: u64, reference: usize) -> Option<u64> {
        let fixed = row::LEN - 11 + reference;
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
        let mut next_path = 0;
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
                    next_path += 1;
                }
            }
        }
        next_path == self.paths.len()
    }
}

rewrite_native_scalar!(DesignCapturedPrefix);
rewrite_native_record!(DesignCapturedPosition, []; {flag, target, matrix, path_index, occurrence});
rewrite_native_record!(DesignCapturedPositions, []; {prefix, rows, paths});
