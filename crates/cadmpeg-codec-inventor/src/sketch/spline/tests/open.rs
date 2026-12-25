// SPDX-License-Identifier: Apache-2.0

use super::super::*;
use crate::pmdc::{PmDcListMetadata, PmDcReference};
use crate::test_support::sketch_curves::open_cubic_entities;

pub(super) fn index(
    entities: &[PmDcSketchEntity],
) -> HashMap<(&str, u32), Option<&PmDcSketchEntity>> {
    cadmpeg_core::decode::unique_index(entities.iter().map(|entity| {
        (
            (
                entity.identity.segment_token.as_str(),
                entity.identity.record_ordinal,
            ),
            entity,
        )
    }))
}

pub(super) fn mutate_spline(
    entities: &mut [PmDcSketchEntity],
    change: impl FnOnce(&mut SplineRecord),
) {
    entities[2].edit(|payload| {
        let PmDcSketchEntityKind::Spline { data } = &mut payload.kind else {
            panic!("synthetic spline");
        };
        change(data);
    });
}

#[test]
fn every_open_cubic_control_is_checked() {
    let changes: &[fn(&mut SplineRecord)] = &[
        |s| s.state = 1,
        |s| {
            s.tail = SplineTail::Gate {
                present: 0,
                zero: 0,
                lists: Vec::new(),
            }
        },
        |s| s.handles[6] = 1,
        |s| s.curve_state = 6,
        |s| s.secondary_present = 0,
        |s| s.secondary_prefix = 1,
        |s| s.secondary_state = 1,
        |s| s.auxiliary_values[2] = 1,
        |s| s.terminal_values[0] = 0,
        |s| s.terminal_values[8] = 1,
        |s| s.primary.form = 1,
        |s| s.primary.degree = 2,
        |s| s.primary.tolerance = FiniteReal::ZERO,
        |s| s.primary.pole_tolerance = FiniteReal::ZERO,
        |s| s.primary.values[1] = 0,
        |s| s.primary.weights.push(FiniteReal::ONE),
        |s| s.primary.weight_value = 1,
        |s| s.primary.knot_value = 7,
        |s| s.primary.pole_value = 4,
        |s| s.primary.terminal_value = FiniteReal::ONE,
        |s| s.primary.interval[0] = FiniteReal::ONE,
        |s| s.primary.knots[0] = FiniteReal::ONE.negated(),
        |s| s.primary.knots[4] = FiniteReal::ZERO,
        |s| {
            s.primary.poles.pop();
        },
        |s| s.primary.poles[3] = s.primary.poles[0],
        |s| {
            s.point_values = PmDcU32List::new(2, Some(PmDcListMetadata::U32([2, 0])), vec![1, 0])
                .expect("point values");
        },
        |s| {
            s.point_values = PmDcU32List::new(2, Some(PmDcListMetadata::U32([2, 1])), vec![0, 1])
                .expect("point metadata");
        },
        |s| {
            s.points = PmDcReferenceList::new(
                2,
                Some(PmDcListMetadata::U32([2, 1])),
                vec![PmDcReference::from_packed(4), PmDcReference::from_packed(5)],
            )
            .expect("point metadata");
        },
        |s| {
            s.points = PmDcReferenceList::new(
                2,
                Some(PmDcListMetadata::U32([3, 0])),
                vec![
                    PmDcReference::from_packed(4),
                    PmDcReference::from_packed(5),
                    PmDcReference::from_packed(4),
                ],
            )
            .expect("point count");
        },
        |s| {
            s.auxiliary[0] = PmDcReferenceList::new(
                2,
                Some(PmDcListMetadata::U32([1, 0])),
                vec![PmDcReference::from_packed(4)],
            )
            .expect("auxiliary");
        },
    ];
    for (number, change) in changes.iter().enumerate() {
        let mut entities = open_cubic_entities();
        mutate_spline(&mut entities, |data| {
            change(data);
            data.secondary = data.primary.clone();
        });
        assert!(
            resolved_curve(&entities[2], &index(&entities)).is_none(),
            "control {number}"
        );
        assert!(crate::sketch::entity_endpoint_refs(&entities[2], &index(&entities)).is_empty());
        let losses = crate::sketch::curve::native_losses(&entities);
        assert_eq!(losses.len(), 1, "control {number}");
        assert_eq!(
            losses[0].code.local_code(),
            crate::loss::InventorLossCode::SketchSplineCurveNative.code()
        );
    }
    let mut entities = open_cubic_entities();
    mutate_spline(&mut entities, |s| s.secondary.poles[1][0] = FiniteReal::ONE);
    assert!(resolved_curve(&entities[2], &index(&entities)).is_none());
}

#[test]
fn open_cubic_requires_exact_ordered_endpoint_joins() {
    for mode in [0, 1, 2, 3, 4, 6, 7, 8, 9, 10, 11, 12] {
        let mut entities = open_cubic_entities();
        match mode {
            0 => entities[0].edit(|payload| {
                payload.sketch = PmDcReference::from_packed(9);
            }),
            1 => entities[0].identity.segment_token = cadmpeg_ir::identity_key!("other"),
            2 => {
                entities[0].identity.type_id =
                    crate::record_identity::RecordTypeId::from_bytes(TYPE);
            }
            3 => {
                entities.remove(0);
            }
            4 => entities.swap(0, 1),
            6 => entities[2].edit(|payload| payload.save_version_major = 25),
            7 => entities[2].edit(|payload| {
                payload.sketch = PmDcReference::from_packed(0);
            }),
            8 => entities[0].edit(|payload| payload.save_version_major = 25),
            9 => entities.push(entities[0].clone()),
            10 => mutate_spline(&mut entities, |data| {
                data.points = PmDcReferenceList::new(
                    2,
                    Some(PmDcListMetadata::U32([2, 0])),
                    vec![PmDcReference::from_packed(0), PmDcReference::from_packed(5)],
                )
                .expect("null endpoint");
            }),
            11 => {
                entities[2].identity.type_id =
                    crate::record_identity::RecordTypeId::from_bytes(crate::sketch::POINT_TYPE);
            }
            _ => mutate_spline(&mut entities, |data| {
                data.points = PmDcReferenceList::new(
                    2,
                    Some(PmDcListMetadata::U32([2, 0])),
                    vec![PmDcReference::from_packed(5), PmDcReference::from_packed(4)],
                )
                .expect("reversed endpoints");
            }),
        }
        if mode == 4 {
            entities[0].edit(|payload| {
                let PmDcSketchEntityKind::Point { position, .. } = &mut payload.kind else {
                    panic!("point");
                };
                position[0] = FiniteReal::ZERO;
            });
        }
        let spline = entities
            .iter()
            .find(|entity| matches!(entity.kind, PmDcSketchEntityKind::Spline { .. }))
            .expect("spline");
        assert!(
            resolved_curve(spline, &index(&entities)).is_none(),
            "join {mode}"
        );
        let retained =
            crate::sketch::read_geometry(spline, &index(&entities)).expect("native spline");
        assert!(retained.planar.is_none());
        assert!(retained.native_kind.is_some());
        assert_eq!(crate::sketch::curve::native_losses(&entities).len(), 1);
    }
}

#[test]
fn open_cubic_preserves_multi_span_arrays_and_a_nonzero_domain() {
    for pole_count in [4, 5, 8] {
        let entities =
            crate::test_support::sketch_curves::open_cubic_entities_with(pole_count, 3.0);
        let curve = resolved_curve(&entities[2], &index(&entities)).expect("open multi-span cubic");
        assert_eq!(
            curve.control_points().len(),
            usize::try_from(pole_count).expect("pole count")
        );
        assert_eq!(curve.knots().as_slice().first(), Some(&3.0));
        assert_eq!(curve.knots().as_slice().last(), Some(&4.0));
        assert!(!curve.periodic());
        assert_eq!(
            curve.control_points().first().expect("first pole").get(),
            Point2::new(0.0, 0.0)
        );
        assert_eq!(
            curve.control_points().last().expect("last pole").get(),
            Point2::new(2.0, 0.0)
        );
    }
}

#[test]
fn open_cubic_endpoint_knots_have_exactly_four_repeats() {
    for at_start in [true, false] {
        let mut entities = crate::test_support::sketch_curves::open_cubic_entities_with(5, 0.0);
        mutate_spline(&mut entities, |data| {
            data.primary.knots[4] = if at_start {
                FiniteReal::ZERO
            } else {
                FiniteReal::ONE
            };
            data.secondary = data.primary.clone();
        });
        assert!(resolved_curve(&entities[2], &index(&entities)).is_none());
        let loss = crate::sketch::curve::native_losses(&entities);
        assert_eq!(loss.len(), 1);
        assert_eq!(
            loss[0].code.local_code(),
            crate::loss::InventorLossCode::SketchSplineCurveNative.code()
        );
    }
}
