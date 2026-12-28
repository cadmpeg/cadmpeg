// SPDX-License-Identifier: Apache-2.0
//! The stored rows of a captured Position in the v11 design layer.

use cadmpeg_core::decode::{u64_from_index, DecodeContext, ResourceLimit};
use cadmpeg_f3d_native::records::feature::assembly::DesignAssemblyOperandPath;
use cadmpeg_f3d_native::records::feature::position::{
    DesignCapturedPosition, DesignCapturedPositions,
};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::{CodecName, NativeNameValue};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::{
    Anchor, OccurrencePath, PathStep, Picked, SetSelection, StepRef,
};

pub(super) struct Stated {
    pub(super) options: Option<NativeOptions>,
    pub(super) omitted: String,
}

pub(super) fn state(
    ctx: &DecodeContext<'_>,
    scope: &DesignParameterScope,
    positions: &DesignCapturedPositions,
    path_of: impl Fn(&DesignAssemblyOperandPath) -> Option<OccurrencePath>,
) -> Stated {
    let rows = positions.rows.len();
    let path_of = |row: &DesignCapturedPosition| path_of(positions.paths.get(row.path_index?)?);
    let (options, stated) = match options(ctx, positions, path_of) {
        Ok((options, counts)) => (Some(options), stated_counts(&counts)),
        Err(limit) => (
            None,
            format!(
                "does not state its {rows} captured rows, because the {} budget cannot hold them, and ",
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
            "the design operation {stated}states neither the flags of the scope and its rows, {prefix}, nor its {} referenced records",
            scope.reference_members().len()
        ),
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

fn path_bytes(path: &OccurrencePath) -> u64 {
    let steps = path.0.iter().map(|step| {
        let length = match &step.occurrence {
            StepRef::Occurrence(id) => id.as_str().len(),
            StepRef::Native(name) => match &name.value {
                NativeNameValue::Text(text) => text.as_str().len(),
                _ => 0,
            },
        };
        u64_from_index(std::mem::size_of::<PathStep>() + length)
    });
    u64_from_index(std::mem::size_of::<Picked>()) + steps.sum::<u64>()
}

fn options(
    ctx: &DecodeContext<'_>,
    positions: &DesignCapturedPositions,
    path_of: impl Fn(&DesignCapturedPosition) -> Option<OccurrencePath>,
) -> Result<(NativeOptions, Counts), ResourceLimit> {
    let bytes = positions
        .rows
        .iter()
        .map(|row| {
            let values = 8 + row.matrix.as_ref().map_or(0, |matrix| matrix.value.len());
            u64_from_index(values) * u64_from_index(std::mem::size_of::<NativeOption>())
        })
        .sum::<u64>();
    ctx.admit_optional(bytes, 0, "state F3D captured-position options")?;
    let codec = cadmpeg_ir::codec_id!("f3d");
    let mut options = NativeOptions::new();
    let mut counts = Counts::default();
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
        let path = path_of(row).filter(|path| {
            ctx.admit_optional(path_bytes(path), 0, "state F3D captured-position path")
                .is_ok()
        });
        if let Some(path) = path {
            counts.linked += usize::from(
                path.0
                    .iter()
                    .any(|step| matches!(step.occurrence, StepRef::Native(_))),
            );
            members.push(NativeOption::Selection(SetSelection::one(
                Anchor::Input,
                Picked::component(path),
            )));
        } else {
            counts.unresolved += 1;
        }
        if let Some(key) = CodecName::new(&codec, &format!("row:{ordinal}")) {
            options.insert(key, NativeOption::List(members));
        }
    }
    Ok((options, counts))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_f3d_native::records::feature::position::{
        DesignCapturedPosition, DesignCapturedPrefix, DesignPositionVersion,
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
        let (options, counts) =
            crate::test_support::with_decode_context(|ctx| options(ctx, &positions, |_| None))
                .unwrap();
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
            let (_, scope, _) = crate::test_support::position::fixture(&[]);
            let stated = state(ctx, &scope, &positions, |_| None);
            assert!(stated.options.is_none());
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
            path_index: None,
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
        let (_, counts) = crate::test_support::with_decode_context(|ctx| {
            options(ctx, &positions, |row| {
                (row.target.value == 3).then(|| linked.clone())
            })
        })
        .unwrap();
        assert_eq!(
            counts,
            Counts {
                unresolved: 2,
                linked: 1
            }
        );
        let mut policy = cadmpeg_core::decode::DecodePolicy::service();
        let values = 3 * 8 * std::mem::size_of::<NativeOption>();
        policy.limits.max_retained_bytes = u64_from_index(values) + path_bytes(&linked) - 1;
        crate::test_support::with_decode_policy(&policy, |ctx| {
            let (options, counts) = options(ctx, &positions, |_| Some(linked.clone())).unwrap();
            assert_eq!((options.len(), counts.unresolved), (3, 3));
        });
        let stated = stated_counts(&counts);
        assert!(stated.contains("2 captured rows only as record numbers"));
        assert!(stated.contains("1 captured rows in part only as stored keys"));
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
            let (options, missing) = crate::test_support::with_decode_context(|ctx| {
                options(ctx, &positions, |row| row.path_index.map(|_| path.clone()))
            })
            .unwrap();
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
}
