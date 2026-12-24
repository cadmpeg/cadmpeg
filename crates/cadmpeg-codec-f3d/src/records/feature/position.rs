use super::assembly::DesignAssemblyOperandPath;
use super::scope::DesignParameterScope;
use crate::bytes::reference_fields::{read_reference_fields, ReferenceFields};
use crate::layout::{
    captured_position_matrix as matrix, captured_position_prefix as prefix,
    captured_position_row as row, captured_position_suffix as suffix, captured_position_v4 as v4,
};
use crate::records::entity_header::OperationBaseVersion;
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u32", into = "u32")]
pub(crate) enum DesignPositionVersion {
    V4,
    V5,
    V6,
}

impl TryFrom<u32> for DesignPositionVersion {
    type Error = &'static str;

    fn try_from(version: u32) -> Result<Self, Self::Error> {
        match version {
            4 => Ok(Self::V4),
            5 => Ok(Self::V5),
            6 => Ok(Self::V6),
            _ => Err("a captured Position has class version 4, 5, or 6"),
        }
    }
}

impl From<DesignPositionVersion> for u32 {
    fn from(version: DesignPositionVersion) -> Self {
        match version {
            DesignPositionVersion::V4 => 4,
            DesignPositionVersion::V5 => 5,
            DesignPositionVersion::V6 => 6,
        }
    }
}

/// The numbers of zero bytes that can end the Position suffix, the more likely
/// first, by the version of the operation base type in the type table of the
/// segment.
pub(crate) fn suffix_zero_counts(operation_base: Option<u32>) -> &'static [usize] {
    const LONG: usize = suffix::ZERO_TAIL_VALUE.len();
    match operation_base
        .and_then(OperationBaseVersion::new)
        .map(|layout| layout.key_zeros)
    {
        Some(1) => &[1, LONG],
        _ => &[LONG],
    }
}

impl DesignPositionVersion {
    fn suffix_len(self, zeros: usize) -> usize {
        let word = match self {
            Self::V4 => 0,
            Self::V5 | Self::V6 => suffix::IDENTITY_LENGTH,
        };
        suffix::ZERO_TAIL - suffix::IDENTITY_LENGTH + word + zeros
    }
}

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
    if *reference == read_reference_fields(&[0], 0).fields.into_owned() {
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

impl DesignCapturedPrefix {
    /// The bytes from the indexed header to the first row.
    fn encoded_len(&self, version: DesignPositionVersion) -> Option<usize> {
        let word = prefix::JOINT_COUNT - prefix::ZERO_WORD;
        let words =
            usize::from(self.flag) + usize::from(matches!(version, DesignPositionVersion::V6));
        self.joints
            .iter()
            .try_fold(prefix::LEN - word + words * word, |length, joint| {
                Some(length + joint.encoded_len()?)
            })
    }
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
    pub(crate) class_version: DesignPositionVersion,
    /// The version of the operation base type; `None` when the type table does not
    /// have exactly one row for it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_operation_base_version"
    )]
    pub(crate) operation_base_version: Option<u32>,
    /// `None` when the bytes before the row count are unread.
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
                    let suffix = u64_from_index(self.class_version.suffix_len(*zeros));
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

rewrite_native_scalar!(DesignPositionVersion);
rewrite_native_scalar!(DesignCapturedPrefix);
rewrite_native_record!(DesignCapturedPosition, []; {flag, target, matrix, path_index, occurrence});
rewrite_native_record!(DesignCapturedPositions, []; {class_version, operation_base_version, prefix, rows, paths});
