// SPDX-License-Identifier: Apache-2.0
//! The stored rows of a captured Position in the v11 design layer.

use cadmpeg_core::decode::{u64_from_index, DecodeContext, ResourceLimit};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};

use crate::records::feature::position::DesignCapturedPositions;
use crate::records::feature::scope::DesignParameterScope;

/// What the native operation states of a captured Position.
pub(super) struct Stated {
    /// `None` when the budget refuses the rows.
    pub(super) options: Option<NativeOptions>,
    /// The stored values that the operation does not state.
    pub(super) omitted: String,
}

pub(super) fn state(
    ctx: &DecodeContext<'_>,
    scope: &DesignParameterScope,
    positions: &DesignCapturedPositions,
) -> Stated {
    let rows = positions.rows.len();
    let (options, stated) = match options(ctx, positions) {
        Ok(options) => (
            Some(options),
            format!("states the occurrences of its {rows} captured rows only as record numbers"),
        ),
        Err(limit) => (
            None,
            format!(
                "does not state its {rows} captured rows, because the {} budget cannot hold them",
                limit.dimension.as_str()
            ),
        ),
    };
    let prefix = positions.prefix.as_ref().map_or_else(
        || "the unread bytes before the row".to_owned(),
        |prefix| format!("the {} joints that the scope lists", prefix.joints.len()),
    );
    Stated {
        options,
        omitted: format!(
            "the design operation {stated}, and states neither the flags of the scope and its rows, {prefix}, nor its {} referenced records",
            scope.reference_members().len()
        ),
    }
}

/// Each captured row as an option of the native operation. No operation of
/// CADIR v11 states captured poses, so the operation stays native.
///
/// A `row:N` option is a list of the record number that row `N` selects, then
/// the list of its sixteen row-major matrix coefficients. The list holds only
/// the record number where the row omits its matrix. A refused budget leaves
/// every row out.
fn options(
    ctx: &DecodeContext<'_>,
    positions: &DesignCapturedPositions,
) -> Result<NativeOptions, ResourceLimit> {
    let bytes = positions
        .rows
        .iter()
        .map(|row| {
            let values = 3 + row.matrix.as_ref().map_or(0, |matrix| matrix.value.len());
            values * std::mem::size_of::<NativeOption>()
        })
        .sum::<usize>();
    ctx.admit_optional(
        u64_from_index(bytes),
        0,
        "state F3D captured-position options",
    )?;
    let codec = cadmpeg_ir::codec_id!("f3d");
    let mut options = NativeOptions::new();
    for (ordinal, row) in positions.rows.iter().enumerate() {
        let mut members = vec![NativeOption::Integer(Dimension::Literal(i64::from(
            row.target.value,
        )))];
        members.extend(row.matrix.as_ref().map(|matrix| {
            NativeOption::List(
                matrix
                    .value
                    .iter()
                    .map(|value| NativeOption::Real(Dimension::Literal(*value)))
                    .collect(),
            )
        }));
        if let Some(key) = CodecName::new(&codec, &format!("row:{ordinal}")) {
            options.insert(key, NativeOption::List(members));
        }
    }
    Ok(options)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::records::feature::position::{
        DesignCapturedPosition, DesignCapturedPrefix, DesignPositionVersion,
    };
    use crate::records::identity::Located;
    use cadmpeg_ir::scalar::FiniteReal;

    #[test]
    fn repeated_targets_and_an_omitted_matrix_stay_separate_rows() {
        let row = |matrix| DesignCapturedPosition {
            flag: false,
            target: Located {
                value: 700,
                offset: 0,
            },
            matrix,
            path_index: None,
            occurrence: None,
        };
        let coefficients = [
            0.0, -1.0, 0.0, 2.0, 1.0, 0.0, 0.0, -3.0, 0.0, 0.0, 1.0, 4.0, 0.0, 0.0, 0.0, 1.0,
        ]
        .map(|value| FiniteReal::new(value).unwrap());
        let positions = DesignCapturedPositions {
            class_version: DesignPositionVersion::V6,
            operation_base_version: None,
            prefix: Some(DesignCapturedPrefix::default()),
            rows: vec![
                row(Some(Located {
                    value: coefficients,
                    offset: 0,
                })),
                row(None),
            ],
            paths: Vec::new(),
        };
        let options =
            crate::test_support::with_decode_context(|ctx| options(ctx, &positions)).unwrap();
        let key = |name: &str| CodecName::new(&cadmpeg_ir::codec_id!("f3d"), name).unwrap();
        let target = NativeOption::Integer(Dimension::Literal(700));
        let matrix = coefficients
            .map(|value| NativeOption::Real(Dimension::Literal(value)))
            .to_vec();
        assert_eq!(options.len(), 2);
        assert_eq!(
            options[&key("row:0")],
            NativeOption::List(vec![target.clone(), NativeOption::List(matrix)])
        );
        assert_eq!(options[&key("row:1")], NativeOption::List(vec![target]));
        let mut policy = cadmpeg_core::decode::DecodePolicy::service();
        policy.limits.max_retained_bytes = 64;
        crate::test_support::with_decode_policy(&policy, |ctx| {
            let (_, scope, _) = crate::test_support::position::fixture(&[]);
            let stated = state(ctx, &scope, &positions);
            assert!(stated.options.is_none());
            assert!(stated
                .omitted
                .contains("does not state its 2 captured rows"));
            assert!(stated.omitted.contains("the 0 joints that the scope lists"));
            assert!(ctx.resource_refusal().is_none());
        });
    }
}
