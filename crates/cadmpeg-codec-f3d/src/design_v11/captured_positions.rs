// SPDX-License-Identifier: Apache-2.0
//! The stored rows of a captured Position in the v11 design layer.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{u64_from_index, DecodeContext, ResourceDimension, ResourceLimit};
use cadmpeg_f3d_native::records::feature::assembly::DesignAssemblyOperandPath;
use cadmpeg_f3d_native::records::feature::position::{
    DesignCapturedPosition, DesignCapturedPositions,
};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::{CodecName, NativeNameValue};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::{
    Anchor, OccurrencePath, PathStep, Picked, SetSelection, StepRef,
};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::report::loss::LossNote;

use super::grounded::Targets;
use crate::loss::F3dLossCode;

/// The captured rows of one feature.
pub(super) struct Captured<'a> {
    pub(super) feature: FeatureId,
    pub(super) component: ProductDefinitionId,
    pub(super) scope: &'a DesignParameterScope,
    pub(super) positions: &'a DesignCapturedPositions,
    /// The operation has no other loss.
    pub(super) silent: bool,
}

/// States the captured rows of each feature as native options. Each feature gets
/// its rows together with the paths of its bound occurrences. Then a feature that
/// the budget refused gets its rows alone. The other paths come last.
pub(super) fn state(
    ctx: &DecodeContext<'_>,
    captured: &[Captured<'_>],
    targets: &Targets<'_>,
    features: &mut [Feature],
    losses: &mut Vec<LossNote>,
) {
    let read = captured
        .iter()
        .map(|captured| {
            let paths = captured.positions.paths.iter();
            let paths = paths.map(|operand| captured.path(targets, operand));
            (captured.positions, paths.collect())
        })
        .collect::<Vec<_>>();
    let mut stated = captured
        .iter()
        .zip(admitted(ctx, &read))
        .map(|(captured, rows)| (&captured.feature, (captured, rows)))
        .collect::<BTreeMap<_, _>>();
    for feature in features {
        let Some((captured, rows)) = stated.remove(&feature.id) else {
            continue;
        };
        let refused = rows.is_err();
        let (options, stated) = match rows {
            Ok(paths) => {
                let (options, counts) = options(captured.positions, paths);
                (options, stated_counts(&counts))
            }
            Err(limit) => (
                NativeOptions::new(),
                format!(
                    "does not state its {} captured rows, because the {} budget cannot hold them, and ",
                    captured.positions.rows.len(),
                    limit.dimension.as_str()
                ),
            ),
        };
        if refused || captured.silent {
            losses.push(
                F3dLossCode::FeatureNativeValueOmitted
                    .note(format!(
                        "feature {}: {}.",
                        feature.id,
                        captured.omitted(&stated)
                    ))
                    .with_entity(feature.id.as_str()),
            );
        }
        if let FeatureOperation::Native { native_options, .. }
        | FeatureOperation::Unresolved { native_options, .. } = &mut feature.definition.operation
        {
            for (key, option) in options {
                native_options.entry(key).or_insert(option);
            }
        }
    }
}

impl Captured<'_> {
    fn path(
        &self,
        targets: &Targets<'_>,
        operand: &DesignAssemblyOperandPath,
    ) -> Option<OccurrencePath> {
        if !operand.occurrence_lists().is_empty() {
            return None;
        }
        let keys = operand
            .occurrence_guids()
            .iter()
            .map(|key| key.value.as_str().to_ascii_lowercase())
            .collect::<Vec<_>>();
        targets.path(
            &self.component,
            cadmpeg_f3d_native::ids::native_stream(&self.scope.id)?,
            &keys,
        )
    }

    fn omitted(&self, stated: &str) -> String {
        let prefix = self.positions.prefix.as_ref().map_or_else(
            || "the unread bytes before the row".to_owned(),
            |prefix| format!("the {} joints that the scope lists", prefix.joints.len()),
        );
        format!(
            "the design operation {stated}states neither the flags of the scope and its rows, {prefix}, nor its {} referenced records",
            self.scope.reference_members().len()
        )
    }
}

/// The rows without a component selection, and the rows whose selection has a
/// native step.
#[derive(Debug, Default, PartialEq, Eq)]
struct Counts {
    unresolved: usize,
    linked: usize,
}

fn stated_counts(counts: &Counts) -> String {
    [
        (counts.unresolved, "only as record numbers"),
        (
            counts.linked,
            "in part only as stored keys of a linked design",
        ),
    ]
    .into_iter()
    .filter(|(count, _)| *count != 0)
    .map(|(count, form)| format!("states the occurrences of {count} captured rows {form}, and "))
    .collect::<Vec<_>>()
    .concat()
}

fn path_bytes(path: &OccurrencePath) -> Option<u64> {
    let step_bytes = path.0.iter().try_fold(0_u64, |total, step| {
        let length = match &step.occurrence {
            StepRef::Occurrence(id) => id.as_str().len(),
            StepRef::Native(name) => match &name.value {
                NativeNameValue::Text(text) => text.as_str().len(),
                _ => 0,
            },
        };
        let step_size = std::mem::size_of::<PathStep>().checked_add(length)?;
        total.checked_add(u64_from_index(step_size))
    })?;
    u64_from_index(std::mem::size_of::<Picked>()).checked_add(step_bytes)
}

fn row_bytes(positions: &DesignCapturedPositions) -> Option<u64> {
    let option_size = u64_from_index(std::mem::size_of::<NativeOption>());
    positions.rows.iter().try_fold(0_u64, |total, row| {
        let matrix_len = row
            .matrix
            .as_ref()
            .map_or(0_usize, |matrix| matrix.value.len());
        let values = 8_usize.checked_add(matrix_len)?;
        let row_size = u64_from_index(values).checked_mul(option_size)?;
        total.checked_add(row_size)
    })
}

fn bytes_overflow() -> ResourceLimit {
    ResourceLimit::budget_exceeded(
        ResourceDimension::RetainedBytes,
        0,
        0,
        u64::MAX,
        "state F3D captured-position options",
    )
}

type Paths = Vec<Option<OccurrencePath>>;

/// The path of each row that the budget holds, or the refusal of the rows, for
/// each item of `read` with the paths of its path records.
fn admitted<'p>(
    ctx: &DecodeContext<'_>,
    read: &'p [(&DesignCapturedPositions, Paths)],
) -> Vec<Result<Paths, ResourceLimit>> {
    let admit = |bytes: Option<u64>| match bytes {
        Some(bytes) => ctx.admit_optional(bytes, 0, "state F3D captured-position options"),
        None => Err(bytes_overflow()),
    };
    let path_of = |paths: &'p [Option<OccurrencePath>], row: &DesignCapturedPosition| {
        row.path_index.and_then(|index| paths.get(index)?.as_ref())
    };
    let mut stated = read
        .iter()
        .map(|(positions, paths)| {
            let bound = positions
                .rows
                .iter()
                .map(|row| path_of(paths, row).filter(|_| row.occurrence.is_some()));
            let total_path_bytes = bound
                .clone()
                .flatten()
                .try_fold(0_u64, |total, path| total.checked_add(path_bytes(path)?));
            let total = row_bytes(positions).and_then(|rows| rows.checked_add(total_path_bytes?));
            admit(total)?;
            Ok(bound.map(Option::<&OccurrencePath>::cloned).collect())
        })
        .collect::<Vec<Result<Paths, ResourceLimit>>>();
    for ((positions, _), stated) in read.iter().zip(&mut stated) {
        if stated.is_err() {
            *stated = admit(row_bytes(positions)).map(|()| vec![None; positions.rows.len()]);
        }
    }
    for ((positions, paths), stated) in read.iter().zip(&mut stated) {
        let stated = stated.as_mut().into_iter().flatten();
        for (row, stated) in positions.rows.iter().zip(stated) {
            if stated.is_none() {
                *stated = path_of(paths, row)
                    .filter(|path| admit(path_bytes(path)).is_ok())
                    .cloned();
            }
        }
    }
    stated
}

fn options(positions: &DesignCapturedPositions, paths: Paths) -> (NativeOptions, Counts) {
    let codec = cadmpeg_ir::codec_id!("f3d");
    let mut options = NativeOptions::new();
    let mut counts = Counts::default();
    for (ordinal, (row, path)) in positions.rows.iter().zip(paths).enumerate() {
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
        if let Some(path) = path {
            let add_linked = usize::from(
                path.0
                    .iter()
                    .any(|step| matches!(step.occurrence, StepRef::Native(_))),
            );
            debug_assert!(counts.linked <= usize::MAX.abs_diff(add_linked));
            if let Some(next) = counts.linked.checked_add(add_linked) {
                counts.linked = next;
            }
            members.push(NativeOption::Selection(SetSelection::one(
                Anchor::Input,
                Picked::component(path),
            )));
        } else {
            debug_assert!(counts.unresolved < usize::MAX);
            if let Some(next) = counts.unresolved.checked_add(1_usize) {
                counts.unresolved = next;
            }
        }
        if let Some(key) = CodecName::new(&codec, &format!("row:{ordinal}")) {
            options.insert(key, NativeOption::List(members));
        }
    }
    (options, counts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_f3d_native::records::feature::position::{
        DesignCapturedPrefix, DesignPositionVersion,
    };
    use cadmpeg_f3d_native::records::identity::Located;
    use cadmpeg_ir::ids::OccurrenceId;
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
        let (options, counts) = options(&positions, vec![None, None]);
        assert_eq!(
            counts,
            Counts {
                unresolved: 2,
                linked: 0
            }
        );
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
            let stated = admitted(ctx, &[(&positions, Vec::new())]);
            assert_eq!(
                stated[0].as_ref().map_err(|limit| limit.dimension),
                Err(cadmpeg_core::decode::ResourceDimension::RetainedBytes)
            );
            assert!(ctx.resource_refusal().is_none());
        });
    }

    #[test]
    fn the_omitted_text_counts_unresolved_rows_and_rows_with_native_steps() {
        let row = |target| DesignCapturedPosition {
            flag: false,
            target: Located {
                value: target,
                offset: 0,
            },
            matrix: None,
            path_index: Some(0),
            occurrence: None,
        };
        let positions = DesignCapturedPositions {
            class_version: DesignPositionVersion::V6,
            operation_base_version: None,
            prefix: Some(DesignCapturedPrefix::default()),
            rows: vec![row(1), row(2), row(3)],
            paths: Vec::new(),
        };
        let name = cadmpeg_ir::design::names::NativeName::text(
            cadmpeg_ir::codec_id!("f3d"),
            cadmpeg_core::nonblank_literal!("inner"),
        );
        let native = PathStep::new(StepRef::Native(name));
        let linked = OccurrencePath(vec![native]);
        let (_, counts) = options(&positions, vec![None, None, Some(linked.clone())]);
        assert_eq!(
            counts,
            Counts {
                unresolved: 2,
                linked: 1
            }
        );
        let mut policy = cadmpeg_core::decode::DecodePolicy::service();
        let values = 3 * 8 * std::mem::size_of::<NativeOption>();
        policy.limits.max_retained_bytes =
            u64_from_index(values) + path_bytes(&linked).unwrap() - 1;
        crate::test_support::with_decode_policy(&policy, |ctx| {
            let paths = vec![Some(linked.clone())];
            let stated = admitted(ctx, &[(&positions, paths)]).remove(0).unwrap();
            assert_eq!(stated, [None, None, None]);
        });
        assert!(!stated_counts(&counts).is_empty());
        assert_eq!(stated_counts(&Counts::default()), "");
    }

    #[test]
    fn bound_rows_state_the_complete_occurrence_selection_and_count_only_unbound_rows() {
        let outer = OccurrenceId::mint("f3d:model:occurrence#outer").unwrap();
        let inner = OccurrenceId::mint("f3d:model:occurrence#inner").unwrap();
        let path = [outer, inner].into_iter().collect::<OccurrencePath>();
        let row = DesignCapturedPosition {
            flag: false,
            target: Located {
                value: 700,
                offset: 0,
            },
            matrix: None,
            path_index: Some(0),
            occurrence: None,
        };
        let mut positions = DesignCapturedPositions {
            class_version: DesignPositionVersion::V6,
            operation_base_version: None,
            prefix: Some(DesignCapturedPrefix::default()),
            rows: vec![row.clone(), row],
            paths: Vec::new(),
        };
        let key = |name: &str| CodecName::new(&cadmpeg_ir::codec_id!("f3d"), name).unwrap();
        let selected = NativeOption::Selection(SetSelection::one(
            Anchor::Input,
            Picked::component(path.clone()),
        ));
        for unresolved in 0..=2 {
            for (ordinal, row) in positions.rows.iter_mut().enumerate() {
                row.path_index = (ordinal >= unresolved).then_some(0);
            }
            let stated = crate::test_support::with_decode_context(|ctx| {
                let paths = vec![Some(path.clone())];
                admitted(ctx, &[(&positions, paths)]).remove(0).unwrap()
            });
            let (options, missing) = options(&positions, stated);
            assert_eq!(
                missing,
                Counts {
                    unresolved,
                    linked: 0
                }
            );
            for ordinal in 0..2 {
                let mut members = vec![NativeOption::Integer(Dimension::Literal(700))];
                if ordinal >= unresolved {
                    members.push(selected.clone());
                }
                assert_eq!(
                    options[&key(&format!("row:{ordinal}"))],
                    NativeOption::List(members)
                );
            }
        }
    }

    #[test]
    fn a_path_with_native_steps_takes_no_budget_of_a_later_feature() {
        let bound = OccurrenceId::mint("f3d:model:occurrence#bound").unwrap();
        let positions = |bound: Option<&OccurrenceId>| DesignCapturedPositions {
            class_version: DesignPositionVersion::V6,
            operation_base_version: None,
            prefix: Some(DesignCapturedPrefix::default()),
            rows: vec![DesignCapturedPosition {
                flag: false,
                target: Located {
                    value: 700,
                    offset: 0,
                },
                matrix: None,
                path_index: Some(0),
                occurrence: bound.cloned(),
            }],
            paths: Vec::new(),
        };
        let name = cadmpeg_ir::design::names::NativeName::text(
            cadmpeg_ir::codec_id!("f3d"),
            cadmpeg_core::nonblank_literal!("inner"),
        );
        let linked = OccurrencePath(vec![PathStep::new(StepRef::Native(name))]);
        let local = [bound.clone()].into_iter().collect::<OccurrencePath>();
        let (early, late) = (positions(None), positions(Some(&bound)));
        let paths = |path: &OccurrencePath| vec![Some(path.clone())];
        let check = |read: &[(&DesignCapturedPositions, Paths)], limit, expected: [_; 2]| {
            let mut policy = cadmpeg_core::decode::DecodePolicy::service();
            policy.limits.max_retained_bytes = limit;
            crate::test_support::with_decode_policy(&policy, |ctx| {
                let stated = admitted(ctx, read);
                let stated = stated
                    .iter()
                    .map(|rows| Some(rows.as_ref().ok()?[0].is_some()));
                assert_eq!(stated.collect::<Vec<_>>(), expected, "{limit}");
                assert!(ctx.resource_refusal().is_none());
            });
        };
        let rows = row_bytes(&early).unwrap();
        let (bound, native) = (path_bytes(&local).unwrap(), path_bytes(&linked).unwrap());
        assert!(native < bound && bound < rows);
        let read = [(&early, paths(&linked)), (&late, paths(&local))];
        check(&read, rows - 1, [None, None]);
        check(&read, 2 * rows - 1, [Some(true), None]);
        check(&read, 2 * rows, [Some(false), Some(false)]);
        check(&read, 2 * rows + bound, [Some(false), Some(true)]);
        check(
            &read,
            2 * rows + bound + native - 1,
            [Some(false), Some(true)],
        );
        check(&read, 2 * rows + bound + native, [Some(true), Some(true)]);
        let read = [(&late, paths(&local)), (&late, paths(&local))];
        check(&read, rows + bound - 1, [Some(false), None]);
        check(&read, 2 * rows + bound - 1, [Some(true), None]);
        check(&read, 2 * rows + bound, [Some(true), Some(false)]);
        check(&read, 2 * (rows + bound), [Some(true), Some(true)]);
    }
}
