// SPDX-License-Identifier: Apache-2.0

use super::super::*;
use crate::pmdc::{PmDcListMetadata, PmDcReference};
use crate::test_support::sketch_curves::{open_cubic_bytes, open_cubic_entities};
use crate::test_support::truncation::assert_exact_frame;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::ops::sketch::{Operand, PlanarCurve, SketchRelation};
use cadmpeg_test_support::ids::mint;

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

/// Asserts the projection of the cubic that the third of `entities` holds,
/// bound to the points at ordinals 3 and 4.
#[track_caller]
pub(super) fn assert_cubic_projects(entities: &[PmDcSketchEntity], case: &str) {
    let sources = index(entities);
    let curve = resolved_curve(&entities[2], &sources).expect(case);
    assert_eq!(curve.degree(), 3);
    assert!(!curve.periodic());
    assert!(curve.weights().is_none());
    assert_eq!(curve.knots().as_slice(), &[0., 0., 0., 0., 1., 1., 1., 1.]);
    assert_eq!(curve.control_points()[1].get(), Point2::new(0.0, 2.0));
    let geometry = crate::sketch::read_geometry(&entities[2], &sources).expect("neutral curve");
    let Some(PlanarCurve::Nurbs(curve)) = &geometry.planar else {
        panic!("neutral NURBS");
    };
    assert_eq!(curve.control_points()[1].get(), Point2::new(0.0, 20.0));
    assert_eq!(
        crate::sketch::entity_endpoint_refs(&entities[2], &sources),
        vec![
            "inventor:pmdc:sketch-entity#generated-3".to_owned(),
            "inventor:pmdc:sketch-entity#generated-4".to_owned(),
        ]
    );
    assert!(crate::sketch::curve::native_losses(entities).is_empty());
    let wire = json::to_value(&entities[2]).expect("spline wire");
    assert_eq!(
        json::from_value::<PmDcSketchEntity>(wire).expect("restored spline"),
        entities[2]
    );
}

#[test]
fn endpoint_bound_open_cubic_projects_its_exact_arrays_and_units() {
    assert_cubic_projects(&open_cubic_entities(), "open cubic");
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
fn open_cubic_payload_refuses_every_truncation_and_suffix() {
    assert_exact_frame(&open_cubic_bytes(), |bytes| {
        crate::test_support::test_fixtures::parse(bytes, |ctx, source| {
            parse(ctx, source, 23).is_err()
        })
    });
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

#[test]
fn spline_midpoint_retains_its_native_locus_and_ordered_operands() {
    let entities = open_cubic_entities();
    let sources = index(&entities);
    let sketch = mint::<cadmpeg_ir::design::ids::SketchId>("inventor:design:sketch#generated-2");
    let reads = entities
        .iter()
        .map(|source| crate::sketch::read::ReadEntity {
            id: crate::sketch::entity_id(source).expect("entity"),
            sketch: sketch.clone(),
            curve: crate::sketch::read_geometry(source, &sources).expect("geometry"),
            construction: false,
            native_ref: Some(source.id()),
            endpoint_refs: Vec::new(),
        })
        .collect::<Vec<_>>();
    let by_record = entities
        .iter()
        .zip(&reads)
        .map(|(source, read)| {
            (
                (
                    source.identity.segment_token.as_str(),
                    source.identity.record_ordinal,
                ),
                read,
            )
        })
        .collect();
    let constraint = crate::test_support::sketch_curves::spline_midpoint();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .unwrap();
    let projected = crate::sketch::project_constraint(
        &ctx,
        &constraint,
        &by_record,
        &HashMap::new(),
        &std::collections::HashSet::new(),
    )
    .unwrap()
    .unwrap();
    let design = crate::sketch::read::design_constraint(
        &projected.relation,
        &reads,
        &std::collections::BTreeMap::new(),
        &std::collections::BTreeMap::new(),
    );
    let SketchRelation::Native { kind, operands, .. } = &design.design.relation else {
        panic!("native midpoint")
    };
    assert_eq!(kind.as_str(), "inventor:midpoint");
    assert_eq!(
        operands,
        &[
            Operand::Entity(reads[2].id.clone()),
            Operand::Entity(reads[0].id.clone())
        ]
    );
    let inventory = crate::sketch::SketchInventory {
        projection_links: Vec::new(),
        edge_items: Vec::new(),
        selector_sources: Vec::new(),
        sketches: Vec::new(),
        entities,
        transforms: Vec::new(),
        directions: Vec::new(),
        constraints: vec![constraint],
        text_members: Vec::new(),
        issues: Vec::new(),
    };
    let losses = crate::sketch::curve::relation_losses(&inventory);
    assert_eq!(losses.len(), 1);
    let loss = &losses[0];
    assert_eq!(loss.code.namespace(), "inventor");
    assert_eq!(
        loss.code.local_code(),
        crate::loss::InventorLossCode::SketchMidpointCurveNative.code()
    );
    assert!(loss.message.contains("curve locus semantics"));
}
