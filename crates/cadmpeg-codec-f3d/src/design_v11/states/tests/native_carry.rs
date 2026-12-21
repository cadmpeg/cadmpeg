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
            .map(|(index, unknown)| Surface {
                id: SurfaceId::mint(format!("f3d:brep:entity#s{index}")).expect("identity grammar"),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                    record: Some(unknown.id().clone()),
                }),
                source_object: None,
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
            dirty: None,
            prior: None,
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

/// A history whose states 3 and 2 hold the native record `spline` with
/// `bytes3` and `bytes2`, each referenced by a surface of its own, and
/// whose state 1 holds no record.
fn spline_states(bytes3: u8, bytes2: u8) -> (Design, Vec<Result<HistoryRead, String>>) {
    let design = design(&["a", "b", "c", "d"], "d", Vec::new());
    let spline = UnknownId::mint("f3d:brep:spline#5").expect("identity grammar");
    let state = |surface: &str, unknown: UnknownRecord| StateRecords {
        projected_ends: 0,
        records: Topology {
            surfaces: vec![Surface {
                id: SurfaceId::mint(format!("f3d:brep:entity#{surface}"))
                    .expect("identity grammar"),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                    record: Some(spline.clone()),
                }),
                source_object: None,
            }],
            ..Topology::default()
        },
        unknowns: vec![unknown],
        notes: Vec::new(),
        helix_axes_assumed: 0,
        sequence: 0,
        dirty: None,
        prior: None,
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
            surfaces: vec![Surface {
                id: SurfaceId::mint(format!("f3d:brep:entity#{surface}"))
                    .expect("identity grammar"),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                    record: Some(spline.clone()),
                }),
                source_object: None,
            }],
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
        dirty: None,
        prior: None,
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

#[test]
fn a_short_content_suffix_collision_falls_back_to_the_full_digest() {
    let design = design(&["a", "b"], "b", Vec::new());
    let spline = UnknownId::mint("f3d:brep:spline#5").expect("identity grammar");
    let digest = cadmpeg_ir::hash::sha256_hex(&[7]);
    let short_id =
        UnknownId::mint(format!("{spline}.s{}", &digest[..16])).expect("identity grammar");
    let full_id = UnknownId::mint(format!("{spline}.s{digest}")).expect("identity grammar");
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("a context");
    let mut fidelity = no_fidelity();
    fidelity
        .attach_native_unknown_records(
            &mut CadIr::empty(),
            "f3d",
            vec![
                UnknownRecord::retained(spline.clone(), 0, vec![1], Vec::new()),
                UnknownRecord::retained(short_id, 0, vec![2], Vec::new()),
            ],
            &ctx,
        )
        .expect("colliding retained records");
    let reads = vec![Ok(read(
        2,
        Topology::default(),
        vec![(
            want(1, &[]),
            Ok(StateRecords {
                projected_ends: 0,
                records: Topology {
                    surfaces: vec![Surface {
                        id: SurfaceId::mint("f3d:brep:entity#s1").expect("identity grammar"),
                        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                            record: Some(spline.clone()),
                        }),
                        source_object: None,
                    }],
                    ..Topology::default()
                },
                unknowns: vec![UnknownRecord::retained(spline, 0, vec![7], Vec::new())],
                notes: Vec::new(),
                helix_axes_assumed: 0,
                sequence: 0,
                dirty: None,
                prior: None,
            }),
        )],
    ))];
    let outcome = run_stopping(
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
    let design = design(&["a", "b"], "b", Vec::new());
    let spline = UnknownId::mint("f3d:brep:spline#5").expect("identity grammar");
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("a context");
    let mut fidelity = no_fidelity();
    fidelity
        .attach_native_unknown_records(
            &mut CadIr::empty(),
            "f3d",
            vec![UnknownRecord::retained(
                spline.clone(),
                0,
                vec![1],
                Vec::new(),
            )],
            &ctx,
        )
        .expect("document record");
    let reads = vec![Ok(read(
        2,
        Topology::default(),
        vec![(
            want(1, &[]),
            Ok(StateRecords {
                projected_ends: 0,
                records: Topology {
                    surfaces: vec![Surface {
                        id: SurfaceId::mint("f3d:brep:entity#s1").expect("identity grammar"),
                        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                            record: Some(spline.clone()),
                        }),
                        source_object: None,
                    }],
                    ..Topology::default()
                },
                unknowns: vec![UnknownRecord::retained(
                    spline,
                    0,
                    vec![7],
                    vec!["f3d:brep:missing#99".to_owned()],
                )],
                notes: Vec::new(),
                helix_axes_assumed: 0,
                sequence: 0,
                dirty: None,
                prior: None,
            }),
        )],
    ))];
    let outcome = run_stopping(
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
            Surface {
                id: SurfaceId::mint("f3d:model:surface#1").unwrap(),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                    record: Some(old_a.clone()),
                }),
                source_object: None,
            },
            Surface {
                id: SurfaceId::mint("f3d:model:surface#2").unwrap(),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Transformed(
                    PlacedSurface::try_new(
                        Box::new(SolvedSurfaceGeometry::Unknown {
                            record: Some(old_b.clone()),
                        }),
                        Transform::identity(),
                    )
                    .unwrap(),
                )),
                source_object: None,
            },
            Surface {
                id: SurfaceId::mint("f3d:model:surface#3").unwrap(),
                geometry: SurfaceGeometry::Procedural {
                    construction: ProceduralSurfaceId::mint("f3d:model:psurface#1").unwrap(),
                    cache: Some(SolvedSurfaceGeometry::Unknown {
                        record: Some(old_a.clone()),
                    }),
                },
                source_object: None,
            },
        ],
        curves: vec![
            Curve {
                id: CurveId::mint("f3d:model:curve#1").unwrap(),
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Unknown {
                    record: Some(old_b.clone()),
                }),
                parameter_range: None,
                source_object: None,
            },
            Curve {
                id: CurveId::mint("f3d:model:curve#2").unwrap(),
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Transformed(
                    PlacedCurve::try_new(
                        Box::new(SolvedCurveGeometry::Unknown {
                            record: Some(old_a.clone()),
                        }),
                        Transform::identity(),
                    )
                    .unwrap(),
                )),
                parameter_range: None,
                source_object: None,
            },
            Curve {
                id: CurveId::mint("f3d:model:curve#3").unwrap(),
                geometry: CurveGeometry::Procedural {
                    construction: ProceduralCurveId::mint("f3d:model:pcurve#1").unwrap(),
                    cache: Some(SolvedCurveGeometry::Unknown {
                        record: Some(old_b.clone()),
                    }),
                },
                parameter_range: None,
                source_object: None,
            },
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
    let mut rewrites = crate::history_records::fast_map::FastMap::default();
    rewrites.insert(old_a.as_str(), new_a.clone());
    rewrites.insert(old_b.as_str(), new_b.clone());
    super::super::rewrite_unknown_references(&mut actual, &rewrites).unwrap();
    assert_eq!(actual, expected);
}
