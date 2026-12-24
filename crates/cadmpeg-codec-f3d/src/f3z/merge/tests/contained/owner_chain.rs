// SPDX-License-Identifier: Apache-2.0
//! Own component paths whose owners come from their closing chain.

use std::collections::{BTreeMap, BTreeSet};

use super::{
    local_carrier, nested_retained, occurrence, owned, place_reference, placed_reference_edit,
    retained, translation, with_owned, ROLE,
};
use crate::loss::F3dLossCode;
use crate::records::xref::{XrefCurrentPose, XrefOwnedPose};
use crate::test_support::own_path_fixture::{own_path, own_pose};
use crate::xref::operation_pose::OperationPose;

const OWNER: &str = "f3d:Design/BulkStream.dat:design-component-occurrence#9222";

/// An own path of placement 8506 with `owners`, outermost first, in its
/// closing chain.
fn chained(record: u64, owners: &[u64], x_cm: f64) -> XrefOwnedPose {
    let chain = owners.iter().copied().chain([8506]).collect::<Vec<_>>();
    own_pose(record, ROLE, 8506, &chain, translation(x_cm, 4.0, 0.0))
}

/// The own-path pass of a document that merges no member.
fn place_without_members(
    ir: &mut cadmpeg_ir::CadIr,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    crate::xref_compose::own_path::place_with_rigid_groups(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        ir,
        &mut [],
        crate::xref_compose::operation_pose::Projection::default(),
        losses,
    )
    .unwrap();
}

fn x_of(transform: cadmpeg_ir::transform::Transform) -> f64 {
    transform.rows()[0][3]
}

#[test]
fn a_complete_present_chain_places_its_instance_and_another_chain_does_not() {
    // The instance is below owner 9222, which is below 9300. A world pose of
    // 200 mm is 195 mm below the owner at 5 mm.
    for (owners, x, loss) in [
        (&[9300, 9222][..], 195.0, F3dLossCode::XrefOwnedPose),
        (&[9222], 10.0, F3dLossCode::XrefOwnedPoseNative),
        (&[9222, 9300], 10.0, F3dLossCode::XrefOwnedPoseNative),
        (&[1, 9300, 9222], 10.0, F3dLossCode::XrefOwnedPoseNative),
    ] {
        let reference = with_owned(Vec::new(), vec![chained(11, owners, 20.0)]);
        let (transform, losses) = place_reference(reference);
        assert!((x_of(transform) - x).abs() < 1e-9, "{owners:?}");
        assert_eq!(losses, [loss.kind()], "{owners:?}");
    }
}

#[test]
fn a_superseded_chain_neither_disagrees_with_nor_blocks_another_component_path() {
    let superseded = || chained(12, &[9222], 21.0);
    let (transform, losses) = place_reference(with_owned(
        Vec::new(),
        vec![
            owned(11, &[9222], translation(20.0, 4.0, 0.0)),
            superseded(),
        ],
    ));
    assert!((x_of(transform) - 195.0).abs() < 1e-9);
    assert_eq!(
        losses,
        [
            F3dLossCode::XrefOwnedPose.kind(),
            F3dLossCode::XrefOwnedPoseNative.kind()
        ]
    );

    let (transform, losses) = place_reference(with_owned(
        vec![
            nested_retained(13, 496, translation(23.0, 4.0, 0.0)),
            nested_retained(14, 497, translation(17.0, 4.0, 0.0)),
        ],
        vec![superseded()],
    ));
    assert!((x_of(transform) - 195.0).abs() < 1e-9);
    assert_eq!(
        losses,
        [
            F3dLossCode::XrefOwnedPoseNative.kind(),
            F3dLossCode::XrefContainedPose.kind()
        ]
    );
}

#[test]
fn two_chains_of_one_placement_each_place_their_own_instance() {
    for merged in [false, true] {
        assert_two_chains_place_two_instances(merged);
    }
}

/// Places the two instances in the archive merge, or in a document that merges
/// no member.
fn assert_two_chains_place_two_instances(merged: bool) {
    const SECOND: &str = "f3d:Design/BulkStream.dat:design-component-occurrence#9400";
    let reference = with_owned(
        Vec::new(),
        vec![
            chained(11, &[9300, 9222], 20.0),
            chained(12, &[9300, 9400], 30.0),
        ],
    );
    let mut ir = placed_reference_edit(reference.clone(), 10.0, |ir, parents| {
        ir.model.occurrences.extend([
            occurrence("f3d:model:occurrence#second", Some(SECOND), 50.0),
            occurrence(
                "f3d:model:occurrence#second:xref-0-0",
                Some(reference.id.as_str()),
                10.0,
            ),
        ]);
        parents.extend(super::parented(&[
            (
                "f3d:model:occurrence#second",
                Some("f3d:model:occurrence#outer"),
            ),
            (
                "f3d:model:occurrence#second:xref-0-0",
                Some("f3d:model:occurrence#second"),
            ),
        ]));
    })
    .0;
    crate::test_support::native_fixture::update_f3d_native(&mut ir, |native| {
        native
            .design_component_occurrences
            .push(local_carrier(SECOND, 9400));
    });
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut losses = Vec::new();
    if merged {
        let table = crate::xref::XrefTable {
            references: vec![reference],
            ..Default::default()
        };
        let mut protected = BTreeSet::new();
        super::super::super::place_contained_poses_with_protected(
            &ctx,
            &mut ir,
            &table,
            &mut losses,
            &mut protected,
            super::super::super::ContainedPass::Ordered,
            None,
        )
        .unwrap();
        assert_eq!(protected.len(), 2);
    } else {
        place_without_members(&mut ir, &mut losses);
    }
    let x = |id: &str| {
        let row = ir
            .model
            .occurrences
            .iter()
            .find(|row| row.id.as_str() == id);
        x_of(row.unwrap().transform.unwrap())
    };
    assert!((x("f3d:model:occurrence#owner:xref-0-0") - 195.0).abs() < 1e-9);
    assert!((x("f3d:model:occurrence#second:xref-0-0") - 250.0).abs() < 1e-9);
    let codes = losses.iter().map(|loss| &loss.code).collect::<Vec<_>>();
    assert_eq!(codes, [&F3dLossCode::XrefOwnedPose.kind()]);
}

#[test]
fn a_document_without_members_takes_own_poses_and_leaves_contained_poses() {
    let reference = with_owned(
        vec![retained(13, 496, &[9222], translation(33.0, 4.0, 0.0))],
        vec![chained(11, &[9300, 9222], 20.0)],
    );
    let mut ir = placed_reference_edit(with_owned(Vec::new(), Vec::new()), 10.0, |_, _| {}).0;
    crate::test_support::native_fixture::update_f3d_native(&mut ir, |native| {
        native.xref_references = vec![reference];
    });
    let mut losses = Vec::new();
    place_without_members(&mut ir, &mut losses);
    assert!((x_of(ir.model.occurrences[3].transform.unwrap()) - 195.0).abs() < 1e-9);
    let codes = losses.iter().map(|loss| &loss.code).collect::<Vec<_>>();
    assert_eq!(codes, [&F3dLossCode::XrefOwnedPose.kind()]);
}

#[test]
fn a_document_without_members_selects_among_its_own_poses_as_the_merge_does() {
    let own =
        |record: u64, owners: &[u64], x_cm: f64| owned(record, owners, translation(x_cm, 4.0, 0.0));
    let placed = F3dLossCode::XrefOwnedPose;
    let native = F3dLossCode::XrefOwnedPoseNative;
    let disagrees = F3dLossCode::XrefOwnedPoseDisagrees;
    for (poses, x, codes) in [
        (vec![own(11, &[9222], 20.0)], 195.0, vec![placed.kind()]),
        (
            vec![own(11, &[9222], 20.0), own(12, &[9222], 21.0)],
            10.0,
            vec![disagrees.kind()],
        ),
        (
            vec![own(11, &[9222], 21.0), chained(12, &[9300, 9222], 20.0)],
            195.0,
            vec![placed.kind()],
        ),
        (vec![chained(11, &[9222], 20.0)], 10.0, vec![native.kind()]),
    ] {
        let mut ir = placed_reference_edit(with_owned(Vec::new(), Vec::new()), 10.0, |_, _| {}).0;
        crate::test_support::native_fixture::update_f3d_native(&mut ir, |native| {
            native.xref_references = vec![with_owned(Vec::new(), poses)];
        });
        let mut losses = Vec::new();
        place_without_members(&mut ir, &mut losses);
        assert!((x_of(ir.model.occurrences[3].transform.unwrap()) - x).abs() < 1e-9);
        let found = losses.into_iter().map(|loss| loss.code).collect::<Vec<_>>();
        assert_eq!(found, codes);
    }
}

#[test]
fn a_chain_places_no_instance_whose_owners_are_not_all_known() {
    // Owner 9300 has no record, so the chain of the instance is not known to be
    // [9222, 8506].
    for (merged, known) in [(true, true), (true, false), (false, true), (false, false)] {
        let chain = if known { &[9300, 9222][..] } else { &[9222] };
        let reference = with_owned(Vec::new(), vec![chained(11, chain, 20.0)]);
        let mut ir = placed_reference_edit(with_owned(Vec::new(), Vec::new()), 10.0, |_, _| {}).0;
        crate::test_support::native_fixture::update_f3d_native(&mut ir, |native| {
            native.xref_references = vec![reference.clone()];
            if !known {
                native
                    .design_component_occurrences
                    .retain(|carrier| carrier.record_index != 9300);
            }
        });
        let mut losses = Vec::new();
        if merged {
            super::super::super::place_contained_poses_with_protected(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                &mut ir,
                &crate::xref::XrefTable {
                    references: vec![reference],
                    ..Default::default()
                },
                &mut losses,
                &mut BTreeSet::new(),
                super::super::super::ContainedPass::Ordered,
                None,
            )
            .unwrap();
        } else {
            place_without_members(&mut ir, &mut losses);
        }
        let (x, loss) = if known {
            (195.0, F3dLossCode::XrefOwnedPose)
        } else {
            (10.0, F3dLossCode::XrefOwnedPoseNative)
        };
        assert!((x_of(ir.model.occurrences[3].transform.unwrap()) - x).abs() < 1e-9);
        let codes = losses.iter().map(|loss| &loss.code).collect::<Vec<_>>();
        assert_eq!(codes, [&loss.kind()], "{merged} {known}");
    }
}

#[test]
fn a_chain_places_the_instance_whose_owners_are_all_known_alone() {
    // Both instances list the owner 9222. Owner 9300 of the first one has no
    // record.
    const SECOND: &str = "f3d:model:occurrence#second:xref-0-0";
    let reference = with_owned(Vec::new(), vec![chained(11, &[9222], 20.0)]);
    let mut ir = placed_reference_edit(with_owned(Vec::new(), Vec::new()), 10.0, |ir, parents| {
        ir.model.occurrences.extend([
            occurrence("f3d:model:occurrence#second", Some(OWNER), 50.0),
            occurrence(SECOND, Some(reference.id.as_str()), 10.0),
        ]);
        parents.extend(super::parented(&[
            (
                "f3d:model:occurrence#second",
                Some("f3d:model:occurrence#root"),
            ),
            (SECOND, Some("f3d:model:occurrence#second")),
        ]));
    })
    .0;
    crate::test_support::native_fixture::update_f3d_native(&mut ir, |native| {
        native.xref_references = vec![reference.clone()];
        native
            .design_component_occurrences
            .retain(|carrier| carrier.record_index != 9300);
    });
    super::super::super::place_contained_poses_with_protected(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &mut ir,
        &crate::xref::XrefTable {
            references: vec![reference],
            ..Default::default()
        },
        &mut Vec::new(),
        &mut BTreeSet::new(),
        super::super::super::ContainedPass::Ordered,
        None,
    )
    .unwrap();
    let x = |id: &str| {
        let mut rows = ir.model.occurrences.iter();
        x_of(
            rows.find(|row| row.id.as_str() == id)
                .unwrap()
                .transform
                .unwrap(),
        )
    };
    assert!((x("f3d:model:occurrence#owner:xref-0-0") - 10.0).abs() < 1e-9);
    assert!((x(SECOND) - 150.0).abs() < 1e-9);
}

#[test]
fn a_chain_that_places_its_occurrence_at_the_document_root_is_not_native() {
    // The chain's pose is x = 200 mm. An occurrence at another pose does not
    // take it, and neither does one that the chain is known not to name.
    for merged in [false, true] {
        for (stored, superseded, native) in [
            (200.0, false, false),
            (10.0, false, true),
            (200.0, true, true),
        ] {
            let mut reference = with_owned(Vec::new(), vec![chained(11, &[9222], 20.0)]);
            reference.owned_poses[0].superseded = superseded;
            let mut ir =
                placed_reference_edit(with_owned(Vec::new(), Vec::new()), stored, |ir, parents| {
                    parents[3].1 = None;
                    if stored > 100.0 {
                        ir.model.occurrences[3].transform = Some(
                            crate::design::components::neutral_transform(translation(
                                20.0, 4.0, 0.0,
                            ))
                            .unwrap(),
                        );
                    }
                })
                .0;
            crate::test_support::native_fixture::update_f3d_native(&mut ir, |f3d| {
                f3d.xref_references = vec![reference.clone()];
            });
            let before = ir.model.occurrences.clone();
            let mut losses = Vec::new();
            if merged {
                super::super::super::place_contained_poses_with_protected(
                    &cadmpeg_core::decode::test_support::service_decode_context(),
                    &mut ir,
                    &crate::xref::XrefTable {
                        references: vec![reference],
                        ..Default::default()
                    },
                    &mut losses,
                    &mut BTreeSet::new(),
                    super::super::super::ContainedPass::Ordered,
                    None,
                )
                .unwrap();
            } else {
                place_without_members(&mut ir, &mut losses);
            }
            assert_eq!(ir.model.occurrences, before);
            let found = losses
                .iter()
                .any(|loss| loss.code == F3dLossCode::XrefOwnedPoseNative.kind());
            assert_eq!(found, native, "merged {merged} superseded {superseded}");
        }
    }
}

#[test]
fn a_chained_pose_is_placed_below_the_operation_pose_of_its_owner() {
    let chain = with_owned(Vec::new(), vec![chained(11, &[9300, 9222], 20.0)]);
    let listed = with_owned(
        Vec::new(),
        vec![owned(11, &[9222], translation(20.0, 4.0, 0.0))],
    );
    assert!(!super::super::super::places_before_operation_tables(&chain));
    assert!(super::super::super::places_before_operation_tables(&listed));

    // The table of owner 9222 states 80 mm; its placement states 5 mm.
    let table = BTreeMap::from([(
        OWNER.to_owned(),
        OperationPose {
            matrix: translation(8.0, 0.0, 0.0),
            frame: Vec::new(),
            carrier: 20,
            source_root_record_index: 3,
            outer_record_index: None,
            path_record_indices: vec![9222],
            path_ordinal: None,
            table_version: Some(1),
            overruled: false,
        },
    )]);
    let mut ir = placed_reference_edit(with_owned(Vec::new(), Vec::new()), 10.0, |_, _| {}).0;
    crate::test_support::native_fixture::update_f3d_native(&mut ir, |native| {
        native.xref_references = vec![chain.clone()];
    });
    let table_of_paths = crate::xref::XrefTable {
        references: vec![chain],
        ..Default::default()
    };
    let token = cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    super::super::super::project_operation_poses_around(
        &ctx,
        token,
        &mut ir,
        (&table, &BTreeMap::new()),
        &mut BTreeSet::new(),
        &mut Vec::new(),
        |ir, protected, losses| {
            super::super::super::place_contained_poses_with_protected(
                &ctx,
                ir,
                &table_of_paths,
                losses,
                protected,
                super::super::super::ContainedPass::Ordered,
                None,
            )
        },
    )
    .unwrap();
    assert!((x_of(ir.model.occurrences[2].transform.unwrap()) - 80.0).abs() < 1e-9);
    assert!((x_of(ir.model.occurrences[3].transform.unwrap()) - 120.0).abs() < 1e-9);
}

#[test]
fn validation_reads_the_owners_from_the_closing_chain() {
    let reference = with_owned(Vec::new(), vec![chained(11, &[9300, 9222], 20.0)]);
    assert!(crate::xref::owned_poses_match(&reference));
    let mut other_owners = reference.clone();
    other_owners.owned_poses[0].owner_record_indices = vec![9222];
    assert!(!crate::xref::owned_poses_match(&other_owners));

    // The same record is not a current pose, which names no owner.
    let as_current = |chain: &[u64]| {
        let mut reference = with_owned(Vec::new(), Vec::new());
        let rows = translation(20.0, 4.0, 0.0);
        reference.current_pose = Some(XrefCurrentPose {
            carrier_record_index: 11,
            frame_bytes: own_path(11, ROLE, 8506, chain, rows).into(),
            transform: Some(rows.try_into().unwrap()),
            superseded: false,
        });
        reference
    };
    assert!(crate::xref::current_pose_matches(&as_current(&[8506])));
    assert!(!crate::xref::current_pose_matches(&as_current(&[
        9222, 8506
    ])));
}

#[test]
fn validation_checks_the_superseded_mark_against_the_record() {
    let owner = |target| {
        Some(crate::records::xref::XrefLocalOwner {
            target,
            type_guid: None,
        })
    };
    let marked = |owned_poses: Vec<XrefOwnedPose>| {
        let mut reference = with_owned(Vec::new(), owned_poses);
        reference.placement_source.as_mut().unwrap().owner = owner(52);
        reference.owned_poses[0].superseded = true;
        reference
    };
    let first = || chained(11, &[9222], 20.0);
    assert!(crate::xref::owned_poses_match(&marked(vec![
        first(),
        chained(12, &[9300, 9222], 21.0)
    ])));
    // Two poses of one chain have one mark.
    assert!(!crate::xref::owned_poses_match(&marked(vec![
        first(),
        chained(12, &[9222], 21.0)
    ])));
    // A placement without an owner decides no chain.
    let mut without_owner = marked(vec![first()]);
    without_owner.placement_source.as_mut().unwrap().owner = None;
    assert!(!crate::xref::owned_poses_match(&without_owner));

    let current = |chain: &[u64]| {
        let mut reference = with_owned(Vec::new(), Vec::new());
        reference.placement_source.as_mut().unwrap().owner = owner(52);
        let rows = translation(20.0, 4.0, 0.0);
        reference.current_pose = Some(XrefCurrentPose {
            carrier_record_index: 11,
            frame_bytes: own_path(11, ROLE, 8506, chain, rows).into(),
            transform: Some(rows.try_into().unwrap()),
            superseded: true,
        });
        reference
    };
    assert!(crate::xref::current_pose_matches(&current(&[8506])));
    assert!(!crate::xref::current_pose_matches(&current(&[8506, 9222])));
}

/// Occurrence 9300 places component 51 in the root component 50, and
/// occurrence 9222 places component 52, which holds the placement, in 51.
#[test]
fn the_mark_follows_the_owners_of_a_path_as_far_as_the_path_lists_them() {
    use crate::design::decode::components::{ComponentDefinition, StreamComponents};

    const STREAM: &str = "f3d:Design/BulkStream.dat";
    let definition = |root_entity: u64| ComponentDefinition {
        root_entity,
        context_uuid: format!("00000000-0000-4000-8000-{root_entity:012}")
            .try_into()
            .unwrap(),
        name: None,
    };
    let components = BTreeMap::from([(
        STREAM.to_owned(),
        StreamComponents {
            roots: BTreeMap::from([
                (1, definition(50)),
                (2, definition(51)),
                (3, definition(52)),
            ]),
            root_component: Some(1),
            ..Default::default()
        },
    )]);
    let mut outer = local_carrier(
        "f3d:Design/BulkStream.dat:design-component-occurrence#9300",
        9300,
    );
    outer.component_record_index = 2;
    outer.owner_entity = 50;
    let mut inner = local_carrier(OWNER, 9222);
    inner.component_record_index = 3;
    inner.owner_entity = 51;
    let mut unbound = local_carrier(
        "f3d:Design/BulkStream.dat:design-component-occurrence#9400",
        9400,
    );
    unbound.component_record_index = 4;
    let mut sourced = local_carrier(
        "f3d:Design/BulkStream.dat:design-component-occurrence#9500",
        9500,
    );
    sourced.component_record_index = 2;
    sourced.owner_entity = 52;
    let sourced = sourced
        .with_source_record(std::num::NonZeroU64::new(90).unwrap())
        .unwrap();
    let sourced_inner = inner
        .clone()
        .with_source_record(std::num::NonZeroU64::new(90).unwrap())
        .unwrap();
    let carriers = [outer, inner, unbound, sourced];
    let mut sources = crate::design::components::LocalComponentSources {
        hidden_bodies: None,
        scopes: &[],
        occurrences: &carriers,
        paths: &[],
        components: &components,
        body_bindings: &[],
        bodies: None,
        limits: cadmpeg_core::decode::ResourceLimits::default(),
    };
    let instance = [occurrence("f3d:model:occurrence#inner", Some(OWNER), 0.0)];
    let listed = |owners: &[u64]| owned(11, owners, translation(20.0, 4.0, 0.0));
    for (pose, superseded, assumed) in [
        // A path with three or more elements lists its owners innermost first
        // and can omit outer ones.
        (listed(&[9222]), false, false),
        (listed(&[9222, 9300]), false, false),
        (listed(&[9300]), true, false),
        (chained(11, &[9300, 9222], 20.0), false, false),
        (chained(11, &[9222], 20.0), true, false),
        // No decoded occurrence has record 7.
        (chained(11, &[7, 9222], 20.0), false, false),
        // The component that occurrence 9400 places is not known.
        (chained(11, &[9300, 9400], 20.0), false, false),
        // Occurrence 9500 is a fixed frame with a source reference.
        (chained(11, &[9500, 9222], 20.0), false, true),
        (listed(&[9500]), false, true),
    ] {
        for (local, superseded, assumed) in
            [(&instance[..], superseded, assumed), (&[], false, false)]
        {
            let mut reference = with_owned(Vec::new(), vec![pose.clone()]);
            let source = reference.placement_source.as_mut().unwrap();
            STREAM.clone_into(&mut source.stream);
            source.owner = Some(crate::records::xref::XrefLocalOwner {
                target: 52,
                type_guid: None,
            });
            let mut references = [reference];
            let mut losses = Vec::new();
            crate::xref_compose::superseded::mark(&mut references, &sources, local, &mut losses);
            assert_eq!(losses.len(), usize::from(assumed));
            assert!(losses
                .iter()
                .all(|loss| loss.code
                    == crate::loss::F3dLossCode::LocalOccurrenceCarrierAssumed.kind()));
            assert_eq!(
                references[0].owned_poses[0].superseded, superseded,
                "{:?}",
                pose.owner_record_indices
            );
        }
    }

    // A chain that leaves the containers of an owner that only a fixed frame
    // with a source reference places is superseded by assumption.
    let [outer, ..] = &carriers;
    let sourced_owner = [outer.clone(), sourced_inner];
    sources.occurrences = &sourced_owner;
    let mut reference = with_owned(Vec::new(), vec![listed(&[9300])]);
    let source = reference.placement_source.as_mut().unwrap();
    STREAM.clone_into(&mut source.stream);
    source.owner = Some(crate::records::xref::XrefLocalOwner {
        target: 52,
        type_guid: None,
    });
    let mut references = [reference];
    let mut losses = Vec::new();
    crate::xref_compose::superseded::mark(&mut references, &sources, &instance, &mut losses);
    assert!(references[0].owned_poses[0].superseded);
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}")
    };
    assert_eq!(
        loss.code,
        crate::loss::F3dLossCode::LocalOccurrenceCarrierAssumed.kind()
    );
    assert!(loss.message.contains("assumed to be superseded"));
}
