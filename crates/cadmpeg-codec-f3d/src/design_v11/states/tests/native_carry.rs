// SPDX-License-Identifier: Apache-2.0
//! Admission of native carriers with their stored evaluation.

use super::*;

#[test]
fn a_late_native_conflict_discards_its_staged_carriers_and_keeps_the_accepted_prefix() {
    let design = design(&["a", "b", "c", "d"], "d", Vec::new());
    let unknown = |name: &str, byte| {
        UnknownRecord::retained(
            UnknownId::mint(format!("f3d:brep:spline#{name}")).expect("identity grammar"),
            0,
            vec![byte],
            Vec::new(),
        )
    };
    let prefix = unknown("0", 0);
    let staged = unknown(&format!("1{}", "x".repeat(256)), 1);
    let conflicting_id = UnknownId::mint("f3d:brep:spline#2").expect("identity grammar");
    let conflicting = UnknownRecord::unavailable(
        conflicting_id.clone(),
        0,
        1,
        cadmpeg_ir::hash::sha256_hex(&[2]),
        Vec::new(),
    );
    let state = |unknowns: Vec<UnknownRecord>| {
        let surfaces = unknowns
            .iter()
            .enumerate()
            .map(|(index, unknown)| {
                Surface::new(
                    SurfaceId::mint(format!("f3d:brep:entity#s{index}")).expect("identity grammar"),
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                        record: Some(unknown.id().clone()),
                    }),
                )
            })
            .collect();
        StateRecords {
            projected_ends: 0,
            records: Topology {
                surfaces,
                ..Topology::default()
            },
            unknowns,
            notes: Vec::new(),
            helix_axes_assumed: 0,
            sequence: 0,
        }
    };
    let staged_text = u64::try_from(
        cadmpeg_core::json!({"id": staged.id().as_str(), "links": staged.links()})
            .to_string()
            .len(),
    )
    .expect("text length");
    let mut policy = DecodePolicy::default();
    policy.limits.max_retained_bytes = staged_text - 1;
    assert!(attach_bound(std::slice::from_ref(&prefix)).expect("prefix bound") < staged_text);
    let mut fidelity = no_fidelity();
    crate::test_support::with_decode_context(|ctx| {
        fidelity
            .attach_native_unknown_records(
                &mut CadIr::empty(),
                "f3d",
                vec![UnknownRecord::retained(
                    conflicting.id().clone(),
                    0,
                    vec![9],
                    Vec::new(),
                )],
                ctx,
            )
            .expect("the document's conflicting carrier");
    });
    let outcome = run_under(
        &policy,
        &design,
        vec![
            bound(0, 1, None),
            bound(0, 2, Some(1)),
            bound(0, 3, Some(2)),
            bound(0, 4, Some(3)),
        ],
        &[Stored {
            name: "BREP.x",
            states: &[1, 2, 3, 4],
        }],
        &[Ok(read(
            4,
            Topology::default(),
            vec![
                (want(3, &[]), Ok(state(vec![prefix.clone()]))),
                (
                    want(2, &[]),
                    Ok(state(vec![prefix.clone(), staged, conflicting.clone()])),
                ),
                (want(1, &[]), Ok(records(Topology::default()))),
            ],
        ))],
        &[Consumed::default()],
        &fidelity,
    );
    assert!(!outcome.refused);
    let [c] = outcome.evaluations.as_slice() else {
        panic!("one accepted evaluation: {:#?}", outcome.evaluations);
    };
    assert_eq!(c.of, after("c"));
    assert_eq!(content(c).0, &StateBase::Current(design.scope.at.clone()));
    assert_eq!(outcome.carried, [prefix]);
    let [loss] = outcome.losses.as_slice() else {
        panic!("one suffix omission: {:#?}", outcome.losses);
    };
    assert_eq!(loss.code, F3dLossCode::HistoryStateUnread.kind());
    assert!(loss.message.contains(&format!(
        "the states after features {}, {} are not stated: its native record {} differs from the document's record",
        feature_id("a"),
        feature_id("b"),
        conflicting.id()
    )));
    assert!(!loss.message.contains(feature_id("c").as_str()));
    crate::test_support::with_decode_policy(&policy, |ctx| {
        fidelity
            .attach_native_unknown_records(&mut CadIr::empty(), "f3d", outcome.carried, ctx)
            .expect("the accepted carrier prefix fits its actual attachment cost");
        assert_eq!(ctx.resource_refusal(), None);
    });
}

fn spline_states(bytes3: u8, bytes2: u8) -> (Design, Vec<Result<HistoryRead, String>>) {
    let design = design(&["a", "b", "c", "d"], "d", Vec::new());
    let spline = UnknownId::mint("f3d:brep:spline#5").expect("identity grammar");
    let state = |surface: &str, unknown: UnknownRecord| StateRecords {
        projected_ends: 0,
        records: Topology {
            surfaces: vec![Surface::new(
                SurfaceId::mint(format!("f3d:brep:entity#{surface}")).expect("identity grammar"),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                    record: Some(spline.clone()),
                }),
            )],
            ..Topology::default()
        },
        unknowns: vec![unknown],
        notes: Vec::new(),
        helix_axes_assumed: 0,
        sequence: 0,
    };
    let reads = vec![Ok(read(
        4,
        Topology::default(),
        vec![
            (
                want(3, &[]),
                Ok(state(
                    "s3",
                    UnknownRecord::retained(spline.clone(), 0, vec![bytes3], Vec::new()),
                )),
            ),
            (
                want(2, &[]),
                Ok(state(
                    "s2",
                    if bytes2 == bytes3 {
                        UnknownRecord::retained(spline.clone(), 0, vec![bytes2], Vec::new())
                    } else {
                        UnknownRecord::unavailable(
                            spline.clone(),
                            0,
                            1,
                            cadmpeg_ir::hash::sha256_hex(&[bytes2]),
                            Vec::new(),
                        )
                    },
                )),
            ),
            (want(1, &[]), Ok(records(Topology::default()))),
        ],
    ))];
    (design, reads)
}

#[test]
fn a_walk_takes_no_state_after_a_step_whose_native_record_the_evaluations_refuse() {
    let outcome = |bytes2, stopping| {
        let (design, reads) = spline_states(1, bytes2);
        run_stopping(
            stopping,
            &DecodePolicy::default(),
            &design,
            vec![
                bound(0, 1, None),
                bound(0, 2, Some(1)),
                bound(0, 3, Some(2)),
                bound(0, 4, Some(3)),
            ],
            &[Stored {
                name: "BREP.x",
                states: &[1, 2, 3, 4],
            }],
            &reads,
            &[Consumed::default()],
            &no_fidelity(),
        )
    };
    let stated = |outcome: Outcome| {
        (
            outcome.evaluations,
            outcome.carried,
            outcome.losses,
            outcome.refused,
        )
    };
    let (stopped, whole) = (outcome(2, true), outcome(2, false));
    assert_eq!((&stopped.steps, &whole.steps), (&vec![2], &vec![3]));
    let (stopped, whole) = (stated(stopped), stated(whole));
    assert_eq!(stopped.0.len(), 1);
    assert!(
        stopped
            .2
            .iter()
            .any(|loss| loss.message.contains("two states hold the native record")),
        "{:#?}",
        stopped.2
    );
    assert_eq!(stopped, whole);
    let (carried, whole) = (outcome(1, true), outcome(1, false));
    assert_eq!(carried.steps, [3]);
    assert_eq!(stated(carried), stated(whole));
}

#[test]
fn a_walk_takes_no_target_past_the_item_an_earlier_walk_shows_the_chain_stops_at() {
    let (_, x) = spline_states(1, 2);
    let design = design(&["a", "b", "c", "d", "e", "f", "g"], "g", Vec::new());
    let y = Ok(read(
        3,
        points(vec![point("y", 3.0)]),
        vec![
            (want(2, &[]), Ok(records(points(vec![point("y", 2.0)])))),
            (want(1, &[]), Ok(records(points(vec![point("y", 1.0)])))),
        ],
    ));
    let reads = vec![x.into_iter().next().expect("one read"), y];
    let outcome = |stopping| {
        run_stopping(
            stopping,
            &DecodePolicy::default(),
            &design,
            vec![
                bound(1, 1, None),
                bound(1, 2, Some(1)),
                bound(1, 3, Some(2)),
                bound(0, 1, None),
                bound(0, 2, Some(1)),
                bound(0, 3, Some(2)),
                bound(0, 4, Some(3)),
            ],
            &[
                Stored {
                    name: "BREP.x",
                    states: &[1, 2, 3, 4],
                },
                Stored {
                    name: "BREP.y",
                    states: &[1, 2, 3],
                },
            ],
            &reads,
            &[Consumed::default(), Consumed::default()],
            &no_fidelity(),
        )
    };
    let (stopped, whole) = (outcome(true), outcome(false));
    assert_eq!(stopped.steps, [2, 0]);
    assert!(whole.steps[1] > 0, "{:?}", whole.steps);
    assert_eq!(stopped.evaluations.len(), 1);
    assert_eq!(
        (
            stopped.evaluations,
            stopped.carried,
            stopped.losses,
            stopped.refused
        ),
        (
            whole.evaluations,
            whole.carried,
            whole.losses,
            whole.refused
        )
    );
}

#[test]
fn differing_inline_historical_native_records_are_content_qualified_and_deduplicated() {
    let design = design(&["a", "b", "c", "d", "e"], "e", Vec::new());
    let spline = UnknownId::mint("f3d:brep:spline#5").expect("identity grammar");
    let state = |surface: &str, byte| StateRecords {
        projected_ends: 0,
        records: Topology {
            surfaces: vec![Surface::new(
                SurfaceId::mint(format!("f3d:brep:entity#{surface}")).expect("identity grammar"),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                    record: Some(spline.clone()),
                }),
            )],
            ..Topology::default()
        },
        unknowns: vec![UnknownRecord::retained(
            spline.clone(),
            0,
            vec![byte],
            Vec::new(),
        )],
        notes: Vec::new(),
        helix_axes_assumed: 0,
        sequence: 0,
    };
    let reads = vec![Ok(read(
        5,
        Topology::default(),
        vec![
            (want(4, &[]), Ok(state("s4", 1))),
            (want(3, &[]), Ok(state("s3", 2))),
            (want(2, &[]), Ok(state("s2", 2))),
            (want(1, &[]), Ok(records(Topology::default()))),
        ],
    ))];
    let outcome = run_stopping(
        true,
        &DecodePolicy::default(),
        &design,
        vec![
            bound(0, 1, None),
            bound(0, 2, Some(1)),
            bound(0, 3, Some(2)),
            bound(0, 4, Some(3)),
            bound(0, 5, Some(4)),
        ],
        &[Stored {
            name: "BREP.x",
            states: &[1, 2, 3, 4, 5],
        }],
        &reads,
        &[Consumed::default()],
        &no_fidelity(),
    );
    assert!(outcome.losses.is_empty(), "{:#?}", outcome.losses);
    assert_eq!(outcome.evaluations.len(), 4);
    let digest = cadmpeg_ir::hash::sha256_hex(&[2]);
    let qualified =
        UnknownId::mint(format!("{spline}.s{}", &digest[..16])).expect("identity grammar");
    assert_eq!(outcome.carried.len(), 2);
    assert_eq!(outcome.carried[0].id(), &spline);
    assert_eq!(outcome.carried[1].id(), &qualified);
    let (_, d_delta) = content(&outcome.evaluations[0]);
    assert_eq!(
        d_delta.records.surfaces[0].geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
            record: Some(spline),
        })
    );
    let (_, c_delta) = content(&outcome.evaluations[1]);
    assert_eq!(
        c_delta.records.surfaces[0].geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
            record: Some(qualified.clone()),
        })
    );
    let (_, b_delta) = content(&outcome.evaluations[2]);
    assert_eq!(
        b_delta.records.surfaces[0].geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
            record: Some(qualified),
        })
    );
}

fn carry_spline_surface(
    retained: Vec<UnknownRecord>,
    spline: UnknownId,
    links: Vec<String>,
) -> Outcome {
    let design = design(&["a", "b"], "b", Vec::new());
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("a context");
    let mut fidelity = no_fidelity();
    fidelity
        .attach_native_unknown_records(&mut CadIr::empty(), "f3d", retained, &ctx)
        .expect("document records");
    let reads = vec![Ok(read(
        2,
        Topology::default(),
        vec![(
            want(1, &[]),
            Ok(StateRecords {
                projected_ends: 0,
                records: Topology {
                    surfaces: vec![Surface::new(
                        SurfaceId::mint("f3d:brep:entity#s1").expect("identity grammar"),
                        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                            record: Some(spline.clone()),
                        }),
                    )],
                    ..Topology::default()
                },
                unknowns: vec![UnknownRecord::retained(spline, 0, vec![7], links)],
                notes: Vec::new(),
                helix_axes_assumed: 0,
                sequence: 0,
            }),
        )],
    ))];
    run_stopping(
        true,
        &policy,
        &design,
        vec![bound(0, 1, None), bound(0, 2, Some(1))],
        &[Stored {
            name: "BREP.x",
            states: &[1, 2],
        }],
        &reads,
        &[Consumed::default()],
        &fidelity,
    )
}

#[test]
fn a_short_content_suffix_collision_falls_back_to_the_full_digest() {
    let spline = UnknownId::mint("f3d:brep:spline#5").expect("identity grammar");
    let digest = cadmpeg_ir::hash::sha256_hex(&[7]);
    let short_id =
        UnknownId::mint(format!("{spline}.s{}", &digest[..16])).expect("identity grammar");
    let full_id = UnknownId::mint(format!("{spline}.s{digest}")).expect("identity grammar");
    let outcome = carry_spline_surface(
        vec![
            UnknownRecord::retained(spline.clone(), 0, vec![1], Vec::new()),
            UnknownRecord::retained(short_id, 0, vec![2], Vec::new()),
        ],
        spline,
        Vec::new(),
    );
    assert!(outcome.losses.is_empty(), "{:#?}", outcome.losses);
    assert_eq!(outcome.carried.len(), 1);
    assert_eq!(outcome.carried[0].id(), &full_id);
    let (_, delta) = content(&outcome.evaluations[0]);
    assert_eq!(
        delta.records.surfaces[0].geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
            record: Some(full_id),
        })
    );
}

#[test]
fn a_disambiguated_historical_record_with_a_missing_link_ends_the_states() {
    let spline = UnknownId::mint("f3d:brep:spline#5").expect("identity grammar");
    let outcome = carry_spline_surface(
        vec![UnknownRecord::retained(
            spline.clone(),
            0,
            vec![1],
            Vec::new(),
        )],
        spline,
        vec!["f3d:brep:missing#99".to_owned()],
    );
    assert!(outcome.evaluations.is_empty());
    assert!(outcome.carried.is_empty());
    assert!(
        outcome
            .losses
            .iter()
            .any(|loss| loss.message.contains("f3d:brep:missing#99")),
        "{:#?}",
        outcome.losses
    );
}

#[test]
fn rewrite_unknown_references_matches_identity_rewrite() {
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::{
        Curve, CurveGeometry, PlacedCurve, PlacedSurface, ProceduralCurve, ProceduralSurface,
        SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{CurveId, ProceduralCurveId, ProceduralSurfaceId, SurfaceId, UnknownId};
    use cadmpeg_ir::schema::rewrite::typed::{IdentityMap, RewriteIdentities};
    use cadmpeg_ir::transform::Transform;

    let old_a = UnknownId::mint("f3d:model:unknown#a").unwrap();
    let old_b = UnknownId::mint("f3d:model:unknown#b").unwrap();
    let new_a = UnknownId::mint("f3d:model:unknown#a.s0123456789abcdef").unwrap();
    let new_b = UnknownId::mint("f3d:model:unknown#b.sfedcba9876543210").unwrap();

    let topo = Topology {
        surfaces: vec![
            Surface::new(
                SurfaceId::mint("f3d:model:surface#1").unwrap(),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                    record: Some(old_a.clone()),
                }),
            ),
            Surface::new(
                SurfaceId::mint("f3d:model:surface#2").unwrap(),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Transformed(
                    PlacedSurface::try_new(
                        Box::new(SolvedSurfaceGeometry::Unknown {
                            record: Some(old_b.clone()),
                        }),
                        Transform::identity(),
                    )
                    .unwrap(),
                )),
            ),
            Surface::new(
                SurfaceId::mint("f3d:model:surface#3").unwrap(),
                SurfaceGeometry::Procedural {
                    construction: ProceduralSurfaceId::mint("f3d:model:psurface#1").unwrap(),
                    cache: Some(SolvedSurfaceGeometry::Unknown {
                        record: Some(old_a.clone()),
                    }),
                },
            ),
        ],
        curves: vec![
            Curve::new(
                CurveId::mint("f3d:model:curve#1").unwrap(),
                CurveGeometry::Solved(SolvedCurveGeometry::Unknown {
                    record: Some(old_b.clone()),
                }),
            ),
            Curve::new(
                CurveId::mint("f3d:model:curve#2").unwrap(),
                CurveGeometry::Solved(SolvedCurveGeometry::Transformed(
                    PlacedCurve::try_new(
                        Box::new(SolvedCurveGeometry::Unknown {
                            record: Some(old_a.clone()),
                        }),
                        Transform::identity(),
                    )
                    .unwrap(),
                )),
            ),
            Curve::new(
                CurveId::mint("f3d:model:curve#3").unwrap(),
                CurveGeometry::Procedural {
                    construction: ProceduralCurveId::mint("f3d:model:pcurve#1").unwrap(),
                    cache: Some(SolvedCurveGeometry::Unknown {
                        record: Some(old_b.clone()),
                    }),
                },
            ),
        ],
        procedural_surfaces: vec![ProceduralSurface::new(
            ProceduralSurfaceId::mint("f3d:model:psurface#1").unwrap(),
            ProceduralSurfaceDefinition::Unknown {
                record: Some(old_a.clone()),
                cache: None,
            },
            None,
        )],
        procedural_curves: vec![ProceduralCurve::new(
            ProceduralCurveId::mint("f3d:model:pcurve#1").unwrap(),
            ProceduralCurveDefinition::Unknown {
                native_kind: None,
                record: Some(old_b.clone()),
                cache: None,
            },
        )],
        ..Topology::default()
    };

    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut map = IdentityMap::new(|id: &str| {
        Ok(if id == old_a.as_str() {
            new_a.as_str().to_owned()
        } else if id == old_b.as_str() {
            new_b.as_str().to_owned()
        } else {
            id.to_owned()
        })
    });
    let expected = topo.clone().rewrite_identities(&ctx, &mut map).unwrap();
    map.finish().unwrap();

    let mut actual = topo;
    let mut rewrites = cadmpeg_f3d_native::history_records::fast_map::FastMap::default();
    rewrites.insert(old_a.as_str(), new_a.clone());
    rewrites.insert(old_b.as_str(), new_b.clone());
    super::super::rewrite_unknown_references(&mut actual, &rewrites).unwrap();
    assert_eq!(actual, expected);
}

#[test]
fn deferred_carry_does_not_reuse_single_history_cache_across_two_histories() {
    use super::super::memo::{
        ChangeRef, DeferredChange, StoredChange, StoredTargetMeta, StoredWalk, StoredWalkSteps,
        WalkArena,
    };
    use super::super::steps::CompactChangeDelta;
    use std::sync::Arc;

    let unknown_b = UnknownId::mint("f3d:native:unknown#hist_b").unwrap();
    let record_b = UnknownRecord::retained(unknown_b.clone(), 0, vec![9], Vec::new());
    let mut delta = CompactChangeDelta::from_state_delta(StateDelta {
        records: Topology {
            surfaces: vec![Surface::new(
                SurfaceId::mint("f3d:brep:entity#s_shared").unwrap(),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                    record: Some(unknown_b.clone()),
                }),
            )],
            ..Topology::default()
        },
        ..StateDelta::default()
    });
    // Cached scan from history A alone, which does not hold `unknown_b`.
    delta.referenced = Some(Box::new([]));

    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let trace = ctx.record_trace(|| ()).1;
    let ledger = cadmpeg_asm::history::MemoryLedger::unlimited();
    let outcome = Ok(StoredWalkSteps {
        read: crate::history::stored_states::Read {
            head: 1,
            head_consumed: BTreeMap::new(),
            head_unnamed: BTreeSet::new(),
            head_working: BTreeSet::new(),
            head_key_lost: BTreeSet::new(),
            head_unread: None,
        },
        first: StoredTargetMeta::default(),
        unnamed: false,
        changes: vec![StoredChange::Stepped {
            delta: Some(Arc::new(delta)),
            target: StoredTargetMeta::default(),
        }],
        stops_at: None,
        stops_chain: false,
    });
    let reservation = ledger.reserve_mandatory(0);
    let mut arena = WalkArena::new();
    let walk_id = arena
        .insert(StoredWalk {
            outcome,
            state_work_used: 0,
            rev_work_used: 0,
            trace,
            reservation,
        })
        .unwrap();
    let change_refs = [DeferredChange::Arena(ChangeRef {
        walk: walk_id,
        change: 0,
    })];
    let global = Topology::default();
    let mut held = cadmpeg_f3d_native::history_records::fast_map::FastMap::default();
    held.insert(unknown_b.as_str(), &record_b);

    // Single source reuses the cached empty list.
    let single =
        super::super::collect_deferred_refs(&ctx, &arena, &change_refs, 1, &global, &held).unwrap();
    assert!(single.is_empty());

    // Two sources must NOT reuse history A's single-history cache.
    let multi =
        super::super::collect_deferred_refs(&ctx, &arena, &change_refs, 2, &global, &held).unwrap();
    assert_eq!(multi.len(), 1);
    assert!(multi.contains(unknown_b.as_str()));
}
